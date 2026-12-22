//! The server's side (K185; sshd-1): the transport, public-key
//! authentication and one session channel that runs a command - bytes
//! in and bytes out, as the client is. Whoever uses it gives it the host
//! key, 32 random bytes and the bytes that come; sends the bytes it has;
//! and answers its questions (`Server::question`):
//!
//!   - `Question::Login`: may this user log in with this key? Asked
//!     first when the client only asks whether a key would do, then
//!     again once it has signed with it - the signature already checked;
//!   - `Question::Run`: run this command for the user who logged in?
//!   - `Question::Terminal`: give the session a terminal of this kind
//!     and size (pty-req, sshd-3)? Asked before the command or shell;
//!   - `Question::Shell`: start the user's shell (the `shell` request)?
//!     As Run, with no command - on a terminal if one was given, else
//!     reading its input.
//!
//! The host key (`HostKey`) is a seed held here - sshd-2's personal
//! sshd, its key file - or a signer that holds the key elsewhere and
//! signs each exchange hash on request: the machine's sshd, whose key
//! keyd keeps (K185 step 7, T3; `keyring.host`). A signer that cannot
//! sign ends the key exchange with a disconnect (`Error::HostKeyFailed`).
//!
//! Nothing is decided here about who may do what: that is the caller's,
//! who knows the users and their authorized keys. Until a question is
//! answered nothing more of what came is read.
//!
//! The command's input comes from `take_input` (and `input_closed`
//! once the client sent EOF); its output goes to `write` and
//! `write_error`, and `exit` ends it: EOF, the exit status and the
//! channel's close follow the last of its output. The window both ways,
//! as the client's: no more is sent than the client has room for, and
//! the room the client has is given back as the caller takes input.
//!
//! A terminal's new size (window-change) is kept, the last one only, for
//! `take_resize`. A terminal's modes (pty-req's last field) are checked
//! for their form and otherwise not used (TheJat-WSL's T6, k185-design).
//!
//! What it speaks is the client's (lib.rs): the same key exchange
//! methods, the strict one against Terrapin, ciphers and host key type;
//! a new key exchange whenever the client asks; publickey with
//! ssh-ed25519. What it does not: asking for a new exchange itself;
//! other methods (password, keyboard-interactive); subsystems (sftp);
//! forwarding; signals and breaks; the client's environment (env, as
//! OpenSSH's default AcceptEnv); more than one channel.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::string::String;
use alloc::vec::Vec;

use crypto::{ct, Suite};

use crate::kex::{self, Cipher, Negotiated, KEXINIT, KEX_ECDH_INIT, KEX_ECDH_REPLY, NEWKEYS};
use crate::keys::{self, Identity};
use crate::packet::{Direction, Keys, Random};
use crate::wire::{self, Reader};
use crate::*;

/// SSH_MSG_USERAUTH_PK_OK (RFC 4252 7): the key would do; sign with it.
pub const USERAUTH_PK_OK: u8 = 60;

// Disconnection reasons and channel open failures (RFC 4250 4.2.2, 4.3).
pub const SERVICE_NOT_AVAILABLE: u32 = 7;
pub const NO_MORE_AUTH_METHODS_AVAILABLE: u32 = 14;
pub const ADMINISTRATIVELY_PROHIBITED: u32 = 1;
pub const UNKNOWN_CHANNEL_TYPE: u32 = 3;

/// How much of the command's output is sealed before the caller takes
/// what is ready (`take_output`): the rest waits unsealed in `pending`.
/// Sealing all the client's window at once (2 MiB from OpenSSH) put that
/// much ahead of anything else the server had to say - its answer to a
/// new key exchange came 2 MB late - and kept it in memory twice.
pub const AHEAD: usize = 64 * 1024;

/// Refused attempts to log in before the connection is ended: OpenSSH's
/// MaxAuthTries. A key only asked about and refused counts as one.
pub const AUTH_TRIES_MAX: u32 = 6;

/// What signs a key exchange for a host key kept somewhere else
/// (sshd-k7, T3): keyd, through `keyring.host`. The key never comes
/// here; only H goes out, and its signature comes back.
pub trait HostSigner: Send {
    /// The host key's Ed25519 public key. Asked at each exchange, just
    /// before `sign`: a signer that had to reach its key again may find
    /// another key, and the reply must name the key that signed.
    fn public(&mut self) -> Option<[u8; 32]>;
    /// The Ed25519 signature of `h`, the exchange hash (32 bytes for
    /// curve25519-sha256 and mlkem768x25519-sha256), or None if it could
    /// not be made: the exchange then ends, said to the client.
    fn sign(&mut self, h: &[u8]) -> Option<[u8; 64]>;
}

/// The host key: held here, or signing elsewhere.
pub enum HostKey {
    /// A key held in this process (sshd-2's `-h FILE`, the tests).
    Seed(Identity),
    /// A key kept by another program, asked to sign (the machine's sshd).
    Signer(Box<dyn HostSigner>),
}

impl From<Identity> for HostKey {
    fn from(identity: Identity) -> HostKey {
        HostKey::Seed(identity)
    }
}

impl HostKey {
    /// The public key: a seed's, or the signer's now.
    fn public(&mut self) -> Option<[u8; 32]> {
        match self {
            HostKey::Seed(identity) => Some(identity.public),
            HostKey::Signer(signer) => signer.public(),
        }
    }

    /// `h` signed by the key whose public key is `public`. A signer's
    /// signature is checked against it before it is sent: one made by
    /// another key (reached again in between), or not a signature at
    /// all, is None - a reply no client would take is not sent.
    fn sign<S: Suite>(&mut self, public: &[u8; 32], h: &[u8]) -> Option<[u8; 64]> {
        match self {
            HostKey::Seed(identity) => Some(S::ed25519_sign(&identity.seed, h)),
            HostKey::Signer(signer) => signer.sign(h).filter(|signature| S::ed25519_verify(public, h, signature).is_ok()),
        }
    }
}

pub struct ServerConfig {
    /// The host key, which signs each key exchange.
    pub host: HostKey,
    /// The seed of every random byte the connection uses.
    pub random: [u8; 32],
}

/// What the server waits for its caller to answer (`Server::answer`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    /// May `user` log in with `key`? `proof`: the client signed with
    /// it, and the signature is good - what it signed and the signature,
    /// for a caller that has someone else decide (sshd-4: logind checks
    /// them again itself); None: it only asks whether the key would do,
    /// and signs next if told yes.
    Login { user: String, key: [u8; 32], proof: Option<Proof> },
    /// Run `command` (bytes, as the client sent them) for the user who
    /// logged in?
    Run { command: Vec<u8> },
    /// A terminal for the session (pty-req): its kind (TERM, as the
    /// client sent it), its size in characters and in pixels (0: not
    /// given), as on the wire - the caller limits them - and its modes
    /// (RFC 4254 8), whose form was checked. No reply closes nothing: the
    /// client may go on without one.
    Terminal { term: String, columns: u32, rows: u32, width: u32, height: u32, modes: Vec<u8> },
    /// Start the user's shell (the `shell` request)? No: the channel is
    /// closed, as for a command refused.
    Shell,
}

/// A client's proof that it holds a key and asked, over this connection,
/// to log in with it (RFC 4252 7; TheJat-WSL's T8 b in k185-design):
/// `signed` is exactly the bytes the client signed - string(session id),
/// then the USERAUTH_REQUEST's payload up to its signature - and
/// `signature` the Ed25519 signature over them, already checked here.
/// Passed on whole so that a program that does not trust the one holding
/// the connection (logind, against sshd) can check every field and the
/// signature itself: `users::remote::check_proof` takes these bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proof {
    pub signed: Vec<u8>,
    pub signature: [u8; 64],
}

impl Question {
    /// Whether this is a Login whose key signed (not only asked about).
    pub fn signed(&self) -> bool {
        matches!(self, Question::Login { proof: Some(_), .. })
    }
}

/// The longest TERM taken (OpenSSH's own client sends at most 64 or so).
pub const TERM_MAX: usize = 256;
/// The most bytes of terminal modes taken (OpenSSH sends about 250).
pub const MODES_MAX: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Version,
    KexInit,
    /// The client's KEX_ECDH_INIT awaited.
    Ecdh,
    /// Our reply and NEWKEYS sent; the client's NEWKEYS awaited.
    NewKeys,
    Service,
    Auth,
    /// Logged in: global requests and the channel.
    Connected,
    Closed,
    Failed,
}

/// A key exchange after the first, which the client began.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rekey {
    None,
    /// Our KEXINIT sent, the client's KEX_ECDH_INIT awaited. Nothing but
    /// the exchange's own messages goes out (7.1): the rest is held.
    Ecdh,
    /// Our NEWKEYS sent, the client's awaited.
    NewKeys,
}

pub struct Server<S: Suite> {
    config: ServerConfig,
    state: State,
    error: Option<Error>,
    random: Random<S>,
    input: Vec<u8>,
    output: Vec<u8>,
    send: Direction<S>,
    receive: Direction<S>,
    client_version: String,
    client_init: Vec<u8>,
    server_init: Vec<u8>,
    negotiated: Option<Negotiated>,
    /// The client's keys, made with our reply, taken at its NEWKEYS.
    next_receive: Option<Keys>,
    session_id: Option<[u8; 32]>,
    rekey: Rekey,
    held: Vec<Vec<u8>>,
    rekeys: u32,
    stray: bool,
    skip_next: bool,
    question: Option<Question>,
    /// The user the client named first: it may not change (as OpenSSH).
    user: Option<String>,
    logged_in: bool,
    failures: u32,
    // The channel: whether it was opened, the client's number for it,
    // the room each side has, what is waiting.
    opened: bool,
    channel: u32,
    their_window: u32,
    their_max: u32,
    our_window: u32,
    asked_to_run: bool,
    /// Whether `exec` or `shell` wanted a reply.
    run_reply: bool,
    /// pty-req: asked (once, before the command or shell), whether it
    /// wanted a reply, whether it was given.
    terminal_asked: bool,
    terminal_reply: bool,
    terminal: bool,
    /// The last window-change not yet taken: columns, rows, width, height.
    resize: Option<(u32, u32, u32, u32)>,
    started: bool,
    input_data: Vec<u8>,
    input_closed: bool,
    /// Output waiting for room in the client's window, in order: the
    /// stream (0 output, 1 errors) and its bytes.
    pending: VecDeque<(u32, Vec<u8>)>,
    exit: Option<u32>,
    close_sent: bool,
    close_received: bool,
}

impl<S: Suite> Server<S> {
    /// A connection, its first bytes (our version and KEXINIT) ready.
    pub fn new(config: ServerConfig) -> Server<S> {
        let mut random = Random::new(config.random);
        let server_init = kex::server_kexinit(&random.array());
        let mut server = Server {
            config,
            state: State::Version,
            error: None,
            random,
            input: Vec::new(),
            output: Vec::new(),
            send: Direction::default(),
            receive: Direction::default(),
            client_version: String::new(),
            client_init: Vec::new(),
            server_init,
            negotiated: None,
            next_receive: None,
            session_id: None,
            rekey: Rekey::None,
            held: Vec::new(),
            rekeys: 0,
            stray: false,
            skip_next: false,
            question: None,
            user: None,
            logged_in: false,
            failures: 0,
            opened: false,
            channel: 0,
            their_window: 0,
            their_max: 0,
            our_window: WINDOW,
            asked_to_run: false,
            run_reply: false,
            terminal_asked: false,
            terminal_reply: false,
            terminal: false,
            resize: None,
            started: false,
            input_data: Vec::new(),
            input_closed: false,
            pending: VecDeque::new(),
            exit: None,
            close_sent: false,
            close_received: false,
        };
        server.output.extend_from_slice(VERSION.as_bytes());
        server.output.extend_from_slice(b"\r\n");
        let init = server.server_init.clone();
        server.packet(&init);
        server
    }

    /// What to send: what is ready, and up to `AHEAD` more bytes of the
    /// command's output. Called again once that is sent, and what came
    /// in between read first.
    pub fn take_output(&mut self) -> Vec<u8> {
        self.flush();
        core::mem::take(&mut self.output)
    }

    /// The client's version line, without its CR LF.
    pub fn client_version(&self) -> &str {
        &self.client_version
    }

    pub fn negotiated(&self) -> Option<Negotiated> {
        self.negotiated
    }

    /// What it waits for the caller to answer, if anything.
    pub fn question(&self) -> Option<&Question> {
        self.question.as_ref()
    }

    /// The answer to `question`, and what had come after it handled.
    /// No question: nothing happens.
    pub fn answer(&mut self, yes: bool) -> Result<(), Error> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        let Some(question) = self.question.take() else { return Ok(()) };
        let result = match question {
            Question::Login { key, proof, .. } => self.login(key, proof.is_some(), yes),
            Question::Run { .. } | Question::Shell => {
                self.run(yes);
                Ok(())
            }
            Question::Terminal { .. } => {
                self.terminal_answer(yes);
                Ok(())
            }
        };
        let result = result.and_then(|()| self.process());
        self.after(result)
    }

    /// Whether the session was given a terminal (pty-req answered yes).
    pub fn terminal(&self) -> bool {
        self.terminal
    }

    /// The terminal's last new size since the last call (window-change):
    /// columns, rows, width and height, as the client sent them. None:
    /// no change, or no terminal.
    pub fn take_resize(&mut self) -> Option<(u32, u32, u32, u32)> {
        self.resize.take()
    }

    /// The user who logged in.
    pub fn user(&self) -> Option<&str> {
        self.user.as_deref().filter(|_| self.logged_in)
    }

    /// How many key exchanges after the first were done.
    pub fn rekeys(&self) -> u32 {
        self.rekeys
    }

    /// The command's input that came; the client is given the room back.
    pub fn take_input(&mut self) -> Vec<u8> {
        let input = core::mem::take(&mut self.input_data);
        self.grant();
        input
    }

    /// The client sent EOF: no more input comes.
    pub fn input_closed(&self) -> bool {
        self.input_closed
    }

    /// The command's output, sent as the client's window allows.
    pub fn write(&mut self, data: &[u8]) {
        self.queue(0, data);
    }

    /// The command's errors (extended data, stream 1).
    pub fn write_error(&mut self, data: &[u8]) {
        self.queue(1, data);
    }

    /// Output not sent yet for want of room: a caller stops reading the
    /// command's output while this is large.
    pub fn pending(&self) -> usize {
        self.pending.iter().map(|(_, data)| data.len()).sum()
    }

    /// The command ended with `status`: after the last of its output,
    /// EOF, the status and the channel's close.
    pub fn exit(&mut self, status: u32) {
        if self.exit.is_none() {
            self.exit = Some(status);
            self.flush();
        }
    }

    /// The channel was closed by the client, or the connection ended: a
    /// command still running should be stopped.
    pub fn is_closed(&self) -> bool {
        self.close_received || matches!(self.state, State::Closed | State::Failed)
    }

    /// Nothing more to do: the channel closed both ways, or the
    /// connection ended.
    pub fn is_finished(&self) -> bool {
        (self.close_sent && self.close_received) || matches!(self.state, State::Closed | State::Failed)
    }

    pub fn error(&self) -> Option<&Error> {
        self.error.as_ref()
    }

    /// Tells the client the connection ends, and why.
    pub fn disconnect(&mut self, reason: u32, text: &str) {
        if self.state == State::Version || matches!(self.state, State::Closed | State::Failed) {
            self.state = State::Closed;
            return;
        }
        let mut out = alloc::vec![DISCONNECT];
        wire::u32(&mut out, reason);
        wire::string(&mut out, text.as_bytes());
        wire::string(&mut out, b"");
        // Never held: it ends a new exchange as well.
        self.send.seal(&out, &mut self.random, &mut self.output);
        self.state = State::Closed;
    }

    /// Bytes from the client. An error ends the connection (the client
    /// is told why, where it can be), and is given again for anything
    /// after. The client's DISCONNECT ends it without an error.
    pub fn receive(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        if matches!(self.state, State::Closed) {
            return Ok(());
        }
        self.input.extend_from_slice(bytes);
        let result = self.process();
        self.after(result)
    }

    fn after(&mut self, result: Result<(), Error>) -> Result<(), Error> {
        let Err(error) = result else { return Ok(()) };
        let (reason, text) = match &error {
            Error::Forged => (MAC_ERROR, "MAC error"),
            Error::NoCommon(_) | Error::BadShare => (KEY_EXCHANGE_FAILED, "key exchange failed"),
            Error::HostKeyFailed => (KEY_EXCHANGE_FAILED, "the host key could not sign"),
            Error::TooManyAttempts => (NO_MORE_AUTH_METHODS_AVAILABLE, "too many authentication failures"),
            Error::ServiceRefused => (SERVICE_NOT_AVAILABLE, "no such service"),
            _ => (PROTOCOL_ERROR, "protocol error"),
        };
        self.disconnect(reason, text);
        self.state = State::Failed;
        self.error = Some(error.clone());
        self.question = None;
        self.input.clear();
        Err(error)
    }

    fn strict(&self) -> bool {
        self.negotiated.is_some_and(|n| n.strict)
    }

    fn packet(&mut self, payload: &[u8]) {
        if self.rekey == Rekey::Ecdh && !exchanges(payload[0]) {
            self.held.push(payload.to_vec());
            return;
        }
        self.send.seal(payload, &mut self.random, &mut self.output);
    }

    fn process(&mut self) -> Result<(), Error> {
        loop {
            if self.question.is_some() {
                return Ok(());
            }
            match self.state {
                State::Version => {
                    let Some(end) = self.input.iter().position(|&b| b == b'\n') else {
                        if self.input.len() > VERSION_LINE_MAX {
                            return Err(Error::Version);
                        }
                        return Ok(());
                    };
                    let line: Vec<u8> = self.input.drain(..=end).collect();
                    let line = line.strip_suffix(b"\n").unwrap_or(&line);
                    let line = line.strip_suffix(b"\r").unwrap_or(line);
                    // The client's first line is its version (4.2): no
                    // lines before it, as a server may send.
                    if line.len() > VERSION_LINE_MAX || !(line.starts_with(b"SSH-2.0-") || line.starts_with(b"SSH-1.99-")) {
                        return Err(Error::Version);
                    }
                    self.client_version = String::from_utf8(line.to_vec()).map_err(|_| Error::Version)?;
                    self.state = State::KexInit;
                }
                State::Closed | State::Failed => return Ok(()),
                _ => {
                    let sequence = self.receive.sequence;
                    let Some((payload, used)) = self.receive.open(&self.input)? else {
                        return Ok(());
                    };
                    self.input.drain(..used);
                    let result = self.handle(&payload, sequence);
                    let mut payload = payload;
                    ct::wipe(&mut payload);
                    result?;
                }
            }
        }
    }

    fn in_first_exchange(&self) -> bool {
        self.session_id.is_none() || matches!(self.state, State::KexInit | State::Ecdh | State::NewKeys)
    }

    fn handle(&mut self, payload: &[u8], sequence: u32) -> Result<(), Error> {
        let kind = payload[0];
        let mut r = Reader::new(&payload[1..]);
        if self.skip_next {
            self.skip_next = false;
            return Ok(());
        }
        match kind {
            DISCONNECT => {
                self.state = State::Closed;
                return Ok(());
            }
            IGNORE | DEBUG | UNIMPLEMENTED if self.in_first_exchange() => {
                if self.strict() {
                    return Err(Error::Unexpected(kind));
                }
                self.stray = true;
                return if kind == UNIMPLEMENTED { Err(Error::Unimplemented) } else { Ok(()) };
            }
            IGNORE | DEBUG => return Ok(()),
            UNIMPLEMENTED => return Err(Error::Unimplemented),
            _ => {}
        }
        if !self.in_first_exchange() {
            match (self.rekey, kind) {
                (Rekey::None, KEXINIT) => return self.rekey_init(payload),
                (Rekey::Ecdh, KEX_ECDH_INIT) => {
                    self.exchange(&mut r)?;
                    self.rekey = Rekey::NewKeys;
                    for mut held in core::mem::take(&mut self.held) {
                        self.send.seal(&held, &mut self.random, &mut self.output);
                        ct::wipe(&mut held);
                    }
                    self.flush();
                    return Ok(());
                }
                (Rekey::NewKeys, NEWKEYS) => {
                    r.end()?;
                    self.take_receive_keys();
                    self.rekey = Rekey::None;
                    self.rekeys += 1;
                    return Ok(());
                }
                // Nothing else from the client between its KEXINIT and
                // its NEWKEYS (7.1).
                (Rekey::Ecdh | Rekey::NewKeys, _) => return Err(Error::Unexpected(kind)),
                _ => {}
            }
        }
        match (self.state, kind) {
            (State::KexInit, KEXINIT) => {
                let negotiated = kex::negotiate_server(payload)?;
                if negotiated.strict && self.stray {
                    return Err(Error::Unexpected(IGNORE));
                }
                self.agreed(negotiated, payload);
                self.state = State::Ecdh;
                Ok(())
            }
            (State::Ecdh, KEX_ECDH_INIT) => {
                self.exchange(&mut r)?;
                self.state = State::NewKeys;
                Ok(())
            }
            (State::NewKeys, NEWKEYS) => {
                r.end()?;
                self.take_receive_keys();
                self.state = State::Service;
                Ok(())
            }
            (_, _) if self.in_first_exchange() => Err(Error::Unexpected(kind)),
            (State::Service, SERVICE_REQUEST) => {
                if r.string()? != b"ssh-userauth" {
                    return Err(Error::ServiceRefused);
                }
                r.end()?;
                let mut out = alloc::vec![SERVICE_ACCEPT];
                wire::string(&mut out, b"ssh-userauth");
                self.packet(&out);
                self.state = State::Auth;
                Ok(())
            }
            (State::Auth, USERAUTH_REQUEST) => self.authenticate(payload),
            // After success, further requests are passed over (4252 5.1).
            (State::Connected, USERAUTH_REQUEST) => Ok(()),
            (State::Connected, GLOBAL_REQUEST) => {
                let _name = r.string()?;
                if r.boolean()? {
                    self.packet(&[REQUEST_FAILURE]);
                }
                Ok(())
            }
            (State::Connected, CHANNEL_OPEN) => self.open(&mut r),
            (State::Connected, CHANNEL_WINDOW_ADJUST..=CHANNEL_FAILURE) => {
                if !self.opened || self.close_received || r.u32()? != 0 {
                    return Err(Error::Unexpected(kind));
                }
                self.channel_message(kind, &mut r)
            }
            (_, DISCONNECT..=USERAUTH_REQUEST) | (_, USERAUTH_FAILURE..=CHANNEL_FAILURE) => Err(Error::Unexpected(kind)),
            _ => {
                let mut out = alloc::vec![UNIMPLEMENTED];
                wire::u32(&mut out, sequence);
                self.packet(&out);
                Ok(())
            }
        }
    }

    /// The client's KEXINIT agreed with: kept, and a guess passed over.
    fn agreed(&mut self, negotiated: Negotiated, payload: &[u8]) {
        self.negotiated = Some(negotiated);
        self.skip_next = negotiated.skip_guess;
        self.client_init = payload.to_vec();
    }

    /// The client's KEXINIT after the first exchange: ours again, with a
    /// new cookie. Strict or not stays the first exchange's.
    fn rekey_init(&mut self, payload: &[u8]) -> Result<(), Error> {
        let mut negotiated = kex::negotiate_server(payload)?;
        negotiated.strict = self.strict();
        self.server_init = kex::server_kexinit(&self.random.array());
        let init = self.server_init.clone();
        self.packet(&init);
        self.agreed(negotiated, payload);
        self.rekey = Rekey::Ecdh;
        Ok(())
    }

    /// The client's share: ours, H signed with the host key, then our
    /// NEWKEYS and our new keys; the client's kept for its NEWKEYS. The
    /// session id is the first exchange's H, for good (7.2).
    fn exchange(&mut self, r: &mut Reader) -> Result<(), Error> {
        let client_share = r.string()?;
        r.end()?;
        let negotiated = self.negotiated.expect("negotiated with KEXINIT");
        let mut x25519 = self.random.array::<32>();
        let mut mlkem = self.random.array::<32>();
        let shared = kex::server_share::<S>(negotiated.method, client_share, &x25519, &mlkem);
        ct::wipe(&mut x25519);
        ct::wipe(&mut mlkem);
        let (server_share, mut k) = shared?;
        // H covers the host key's blob, so the key is asked for first,
        // then H signed with it (a signer: checked to be that key's).
        let Some(public) = self.config.host.public() else {
            ct::wipe(&mut k);
            return Err(Error::HostKeyFailed);
        };
        let host_blob = keys::blob(&public);
        let h = kex::exchange_hash::<S>(self.client_version.as_bytes(), VERSION.as_bytes(), &self.client_init, &self.server_init, &host_blob, client_share, &server_share, &k);
        let Some(host_signature) = self.config.host.sign::<S>(&public, &h) else {
            ct::wipe(&mut k);
            return Err(Error::HostKeyFailed);
        };
        let session_id = *self.session_id.get_or_insert(h);
        let mut signature = Vec::new();
        wire::string(&mut signature, keys::ED25519.as_bytes());
        wire::string(&mut signature, &host_signature);
        let mut reply = alloc::vec![KEX_ECDH_REPLY];
        wire::string(&mut reply, &host_blob);
        wire::string(&mut reply, &server_share);
        wire::string(&mut reply, &signature);
        self.packet(&reply);
        let keys = |letters: [u8; 2], cipher: Cipher| {
            let mut iv = [0u8; 12];
            let mut key = [0u8; 64];
            kex::derive::<S>(&k, &h, letters[0], &session_id, &mut iv[..cipher.iv_length()]);
            kex::derive::<S>(&k, &h, letters[1], &session_id, &mut key[..cipher.key_length()]);
            let made = match cipher {
                Cipher::ChaCha => Keys::chacha(&key),
                Cipher::Gcm => Keys::Gcm { key: key[..32].try_into().expect("32 bytes"), iv },
            };
            ct::wipe(&mut key);
            ct::wipe(&mut iv);
            made
        };
        // A and C are the client's to us (`out`, as the client names
        // its own direction); B and D ours to it.
        let ours = keys(*b"BD", negotiated.into);
        self.next_receive = Some(keys(*b"AC", negotiated.out));
        ct::wipe(&mut k);
        self.packet(&[NEWKEYS]);
        self.send.keys = ours;
        if self.strict() {
            self.send.sequence = 0;
        }
        Ok(())
    }

    fn take_receive_keys(&mut self) {
        self.receive.keys = self.next_receive.take().expect("keys made with our reply");
        if self.strict() {
            self.receive.sequence = 0;
        }
    }

    /// USERAUTH_REQUEST (RFC 4252): publickey with an Ed25519 key, its
    /// signature checked here, the key's worth asked of the caller; any
    /// other method refused.
    fn authenticate(&mut self, payload: &[u8]) -> Result<(), Error> {
        let mut r = Reader::new(&payload[1..]);
        let user = r.string()?;
        let service = r.string()?;
        let method = r.string()?;
        let Ok(user) = core::str::from_utf8(user) else { return self.refuse() };
        match &self.user {
            Some(first) if first != user => return Err(Error::Unexpected(USERAUTH_REQUEST)),
            Some(_) => {}
            None => self.user = Some(String::from(user)),
        }
        if service != b"ssh-connection" {
            return Err(Error::ServiceRefused);
        }
        match method {
            // The client asking which methods there are: not an attempt.
            b"none" => {
                self.failure();
                Ok(())
            }
            b"publickey" => {
                let signed = r.boolean()?;
                let algorithm = r.string()?;
                let blob = r.string()?;
                let key = if algorithm == keys::ED25519.as_bytes() { keys::from_blob(blob) } else { None };
                let Some(key) = key else { return self.refuse() };
                let proof = if signed {
                    // The reader started after the message's kind.
                    let before = 1 + r.position();
                    let signature = r.string()?;
                    r.end()?;
                    // What the client signed (7): the session id, then
                    // the request up to its signature.
                    let mut data = Vec::new();
                    wire::string(&mut data, &self.session_id.expect("the exchange made it"));
                    data.extend_from_slice(&payload[..before]);
                    let mut s = Reader::new(signature);
                    let good = (s.string().ok() == Some(keys::ED25519.as_bytes()))
                        .then(|| s.fixed::<64>().ok())
                        .flatten()
                        .filter(|signature| s.end().is_ok() && S::ed25519_verify(&key, &data, signature).is_ok());
                    let Some(signature) = good else { return self.refuse() };
                    // Kept whole for the caller (sshd-4 hands it to
                    // logind): the bytes as signed, not rebuilt later.
                    Some(Proof { signed: data, signature })
                } else {
                    r.end()?;
                    None
                };
                self.question = Some(Question::Login { user: String::from(user), key, proof });
                Ok(())
            }
            _ => self.refuse(),
        }
    }

    /// The caller's answer about a key.
    fn login(&mut self, key: [u8; 32], signed: bool, yes: bool) -> Result<(), Error> {
        match (yes, signed) {
            (false, _) => self.refuse(),
            (true, false) => {
                let mut out = alloc::vec![USERAUTH_PK_OK];
                wire::string(&mut out, keys::ED25519.as_bytes());
                wire::string(&mut out, &keys::blob(&key));
                self.packet(&out);
                Ok(())
            }
            (true, true) => {
                self.packet(&[USERAUTH_SUCCESS]);
                self.logged_in = true;
                self.state = State::Connected;
                Ok(())
            }
        }
    }

    /// An attempt refused: counted, and the client told what may work.
    fn refuse(&mut self) -> Result<(), Error> {
        self.failures += 1;
        if self.failures >= AUTH_TRIES_MAX {
            return Err(Error::TooManyAttempts);
        }
        self.failure();
        Ok(())
    }

    fn failure(&mut self) {
        let mut out = alloc::vec![USERAUTH_FAILURE];
        wire::string(&mut out, b"publickey");
        wire::boolean(&mut out, false);
        self.packet(&out);
    }

    /// CHANNEL_OPEN: one session, the first; any other refused.
    fn open(&mut self, r: &mut Reader) -> Result<(), Error> {
        let kind = r.string()?;
        let theirs = r.u32()?;
        let window = r.u32()?;
        let max = r.u32()?;
        let refused = if kind != b"session" {
            Some((UNKNOWN_CHANNEL_TYPE, "only sessions"))
        } else if self.opened {
            Some((ADMINISTRATIVELY_PROHIBITED, "one session a connection"))
        } else {
            None
        };
        if let Some((reason, text)) = refused {
            let mut out = alloc::vec![CHANNEL_OPEN_FAILURE];
            wire::u32(&mut out, theirs);
            wire::u32(&mut out, reason);
            wire::string(&mut out, text.as_bytes());
            wire::string(&mut out, b"");
            self.packet(&out);
            return Ok(());
        }
        r.end()?;
        self.opened = true;
        self.channel = theirs;
        self.their_window = window;
        self.their_max = max.max(1);
        let mut out = alloc::vec![CHANNEL_OPEN_CONFIRMATION];
        wire::u32(&mut out, theirs);
        wire::u32(&mut out, 0);
        wire::u32(&mut out, WINDOW);
        wire::u32(&mut out, MAX_DATA);
        self.packet(&out);
        Ok(())
    }

    fn channel_message(&mut self, kind: u8, r: &mut Reader) -> Result<(), Error> {
        match kind {
            CHANNEL_WINDOW_ADJUST => {
                self.their_window = self.their_window.checked_add(r.u32()?).ok_or(Error::Window)?;
                self.flush();
            }
            CHANNEL_DATA | CHANNEL_EXTENDED_DATA => {
                let stream = if kind == CHANNEL_EXTENDED_DATA { Some(r.u32()?) } else { None };
                let data = r.string()?;
                if self.input_closed {
                    return Err(Error::Unexpected(kind));
                }
                if data.len() > self.our_window as usize || data.len() > MAX_DATA as usize {
                    return Err(Error::Window);
                }
                self.our_window -= data.len() as u32;
                // Extended data from a client means nothing to a command:
                // counted against the window, passed over.
                if stream.is_none() {
                    self.input_data.extend_from_slice(data);
                } else {
                    self.grant();
                }
            }
            CHANNEL_EOF => self.input_closed = true,
            CHANNEL_CLOSE => {
                self.close_received = true;
                self.pending.clear();
                if !self.close_sent {
                    self.close();
                }
            }
            CHANNEL_REQUEST => {
                let name = r.string()?;
                let want_reply = r.boolean()?;
                let fresh = !self.asked_to_run && !self.close_sent;
                if name == b"exec" && fresh {
                    let command = r.string()?.to_vec();
                    r.end()?;
                    self.asked_to_run = true;
                    self.run_reply = want_reply;
                    self.question = Some(Question::Run { command });
                } else if name == b"shell" && fresh {
                    r.end()?;
                    self.asked_to_run = true;
                    self.run_reply = want_reply;
                    self.question = Some(Question::Shell);
                } else if name == b"pty-req" && fresh && !self.terminal_asked {
                    self.terminal_asked = true;
                    match terminal_request(r) {
                        Some(question) => {
                            self.terminal_reply = want_reply;
                            self.question = Some(question);
                        }
                        // Not a terminal request's form: refused, as a
                        // terminal not given (the client goes on).
                        None => self.reply(want_reply, false),
                    }
                } else if name == b"window-change" && self.terminal && !self.close_sent {
                    let size = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
                    r.end()?;
                    self.resize = Some(size);
                    // RFC 4254 6.7: it wants no reply; one asked is given.
                    self.reply(want_reply, true);
                } else {
                    // env, signal, break, subsystem, a second exec, shell
                    // or pty-req, window-change with no terminal, ...
                    self.reply(want_reply, false);
                }
            }
            // We ask nothing that wants a reply.
            _ => return Err(Error::Unexpected(kind)),
        }
        Ok(())
    }

    /// CHANNEL_SUCCESS or CHANNEL_FAILURE, if the request wanted one.
    fn reply(&mut self, want_reply: bool, yes: bool) {
        if want_reply && !self.close_sent && !self.close_received {
            let mut out = alloc::vec![if yes { CHANNEL_SUCCESS } else { CHANNEL_FAILURE }];
            wire::u32(&mut out, self.channel);
            self.packet(&out);
        }
    }

    /// The caller's answer about a terminal: given or not, the session
    /// goes on (a client then runs without one, or ends itself).
    fn terminal_answer(&mut self, yes: bool) {
        self.terminal = yes && !self.close_sent && !self.close_received;
        let want_reply = self.terminal_reply;
        self.reply(want_reply, yes);
    }

    /// The caller's answer about the command: refused, the channel is
    /// closed too - a client that wanted no reply would wait on it.
    fn run(&mut self, yes: bool) {
        if self.close_received {
            return;
        }
        if self.run_reply {
            let mut out = alloc::vec![if yes { CHANNEL_SUCCESS } else { CHANNEL_FAILURE }];
            wire::u32(&mut out, self.channel);
            self.packet(&out);
        }
        if yes {
            self.started = true;
            self.flush();
        } else {
            self.close();
        }
    }

    fn close(&mut self) {
        let mut out = alloc::vec![CHANNEL_CLOSE];
        wire::u32(&mut out, self.channel);
        self.packet(&out);
        self.close_sent = true;
    }

    fn queue(&mut self, stream: u32, data: &[u8]) {
        if data.is_empty() || self.exit.is_some() || self.close_sent || self.close_received {
            return;
        }
        self.pending.push_back((stream, data.to_vec()));
        self.flush();
    }

    /// Output, as the client's window allows; then, once the command
    /// exited and all of it went, EOF, its status and the close.
    fn flush(&mut self) {
        // In a new exchange the output waits unsealed for the new keys.
        if !self.started || self.close_sent || self.close_received || !matches!(self.state, State::Connected) || self.rekey == Rekey::Ecdh {
            return;
        }
        while self.their_window > 0 && self.output.len() < AHEAD {
            let Some((stream, data)) = self.pending.front_mut() else { break };
            let stream = *stream;
            let n = data.len().min(self.their_window as usize).min(self.their_max.min(MAX_DATA) as usize);
            let mut out = alloc::vec![if stream == 0 { CHANNEL_DATA } else { CHANNEL_EXTENDED_DATA }];
            wire::u32(&mut out, self.channel);
            if stream != 0 {
                wire::u32(&mut out, stream);
            }
            wire::string(&mut out, &data[..n]);
            data.drain(..n);
            if data.is_empty() {
                self.pending.pop_front();
            }
            self.their_window -= n as u32;
            self.packet(&out);
        }
        if let (true, Some(status)) = (self.pending.is_empty(), self.exit) {
            let mut out = alloc::vec![CHANNEL_EOF];
            wire::u32(&mut out, self.channel);
            self.packet(&out);
            let mut out = alloc::vec![CHANNEL_REQUEST];
            wire::u32(&mut out, self.channel);
            wire::string(&mut out, b"exit-status");
            wire::boolean(&mut out, false);
            wire::u32(&mut out, status);
            self.packet(&out);
            self.close();
        }
    }

    /// Gives the client back the room the caller made by taking input,
    /// once that is at least half the window.
    fn grant(&mut self) {
        if !self.opened || self.close_sent || self.close_received {
            return;
        }
        let room = WINDOW.saturating_sub(self.input_data.len() as u32);
        if room > self.our_window && room - self.our_window >= WINDOW / 2 {
            let mut out = alloc::vec![CHANNEL_WINDOW_ADJUST];
            wire::u32(&mut out, self.channel);
            wire::u32(&mut out, room - self.our_window);
            self.packet(&out);
            self.our_window = room;
        }
    }
}

/// pty-req's fields after want-reply (RFC 4254 6.2): TERM, the size in
/// characters and pixels, the modes. None: not that form, a TERM not
/// UTF-8 or too long, or modes too long or not well formed (8: an
/// opcode and a uint32 each, 1 to 159; 0 ends them; 160 and up end what
/// can be read, as OpenSSH's own parser stops there).
fn terminal_request(r: &mut Reader) -> Option<Question> {
    let term = core::str::from_utf8(r.string().ok()?).ok()?;
    let (columns, rows, width, height) = (r.u32().ok()?, r.u32().ok()?, r.u32().ok()?, r.u32().ok()?);
    let modes = r.string().ok()?;
    r.end().ok()?;
    if term.len() > TERM_MAX || modes.len() > MODES_MAX || !modes_well_formed(modes) {
        return None;
    }
    Some(Question::Terminal { term: String::from(term), columns, rows, width, height, modes: modes.to_vec() })
}

/// Whether `modes` is RFC 4254 8's encoding: opcode, uint32 argument,
/// ..., then TTY_OP_END (0) - or nothing at all, which clients send for
/// "no modes".
fn modes_well_formed(modes: &[u8]) -> bool {
    let mut at = 0;
    while at < modes.len() {
        match modes[at] {
            0 => return true,
            1..=159 if at + 5 <= modes.len() => at += 5,
            160..=255 => return true,
            _ => return false,
        }
    }
    modes.is_empty()
}

/// An error as the server's side says it: lib.rs's `describe` speaks of
/// "the server" from the client's side.
pub fn describe(error: &Error) -> String {
    match error {
        Error::Version => String::from("not an SSH 2 client"),
        Error::Unimplemented => String::from("the client did not understand a message"),
        Error::Window => String::from("the client sent more than the window allows"),
        Error::BadShare => String::from("the client's key exchange share is not one"),
        Error::NoCommon(what) => alloc::format!("no {what} in common with the client"),
        other => other.describe(),
    }
}

#[cfg(test)]
mod tests;
