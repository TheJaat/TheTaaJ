//! SSH 2 (K185; ssh-1): a client - the transport (RFC 4253), public-key
//! authentication (RFC 4252) and one session channel that runs a command
//! (RFC 4254) - and the server's side of the same (sshd-1, server.rs),
//! as bytes in and bytes out, as the `tls` crate is: no
//! channels, no clock, no randomness of its own. Whoever uses it gives
//! it 32 random bytes to start with and the bytes that come, sends the
//! bytes it has, and decides whether the server's host key is the one
//! it should be (`Client::host_key`, then `trust_host_key`). So all of
//! it runs on the host - against OpenSSH's sshd where there is one - and
//! on the machine over `taaj::net`'s TCP (user/src/bin/ssh.rs).
//!
//! What it speaks:
//!
//!   - **key exchange**: mlkem768x25519-sha256 (ML-KEM-768 and X25519,
//!     OpenSSH 9.9's default) and curve25519-sha256, in that order; the
//!     strict key exchange against Terrapin (kex.rs); a new exchange
//!     whenever the server asks for one (RFC 4253 9: `Rekey`), the same
//!     host key required;
//!   - **ciphers**: chacha20-poly1305@openssh.com and
//!     aes256-gcm@openssh.com (packet.rs);
//!   - **host keys**: ssh-ed25519 and ecdsa-sha2-nistp256 (RFC 5656;
//!     ssh-ecdsa-1), in that order;
//!   - **authentication**: publickey with an ssh-ed25519 or an
//!     ecdsa-sha2-nistp256 key - held here, or kept by keyd and signing
//!     there (`keys::Signing`);
//!   - **a session channel**: `exec` of one command, its output and
//!     its errors, its exit status, with the window both ways: the
//!     server sends no more than this side has room for (the room comes
//!     back as the caller takes the output), and this side no more than
//!     the server's.
//!
//! What it does not: terminals (pty-req) and shells;
//! forwarding of agents, ports or X11; RSA and other curves, keys under a
//! passphrase; passwords and keyboard-interactive; asking for a new key
//! exchange itself (the server asks: OpenSSH's RekeyLimit); more than one
//! channel. The cryptography is a `crypto::Suite`'s.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod kex;
pub mod keys;
pub mod packet;
pub mod server;
pub mod wire;

use alloc::string::String;
use alloc::vec::Vec;

use crypto::{ct, Suite};
use kex::{Cipher, Ephemeral, Negotiated, KEXINIT, KEX_ECDH_INIT, KEX_ECDH_REPLY, NEWKEYS};
use keys::{PublicKey, Signing};
use packet::{Direction, Keys, Random};
use wire::Reader;

pub use keys::{Known, KeyError};
pub use server::{HostKey, HostSigner, Proof, Question, Server, ServerConfig};
/// The signer of a key kept elsewhere, host's or user's (ssh-ecdsa-1).
pub use keys::Signer;

/// The terminal's name this client is to give another machine (pty-req's
/// TERM, term-taaj-1), once it asks for a terminal - it does not yet (see
/// above): xterm-256color, not TheTaaJ's own `taaj`. The far machine
/// reads the name from its own terminfo, which will not have `taaj`, and
/// TheTaaJ's terminal does xterm-256color's sequences (all but a few it
/// draws plainly: dim, blink, line-drawing characters).
pub const REMOTE_TERM: &str = "xterm-256color";

// Message numbers (RFC 4250 4.1).
pub const DISCONNECT: u8 = 1;
pub const IGNORE: u8 = 2;
pub const UNIMPLEMENTED: u8 = 3;
pub const DEBUG: u8 = 4;
pub const SERVICE_REQUEST: u8 = 5;
pub const SERVICE_ACCEPT: u8 = 6;
pub const EXT_INFO: u8 = 7;
pub const USERAUTH_REQUEST: u8 = 50;
pub const USERAUTH_FAILURE: u8 = 51;
pub const USERAUTH_SUCCESS: u8 = 52;
pub const USERAUTH_BANNER: u8 = 53;
pub const GLOBAL_REQUEST: u8 = 80;
pub const REQUEST_FAILURE: u8 = 82;
pub const CHANNEL_OPEN: u8 = 90;
pub const CHANNEL_OPEN_CONFIRMATION: u8 = 91;
pub const CHANNEL_OPEN_FAILURE: u8 = 92;
pub const CHANNEL_WINDOW_ADJUST: u8 = 93;
pub const CHANNEL_DATA: u8 = 94;
pub const CHANNEL_EXTENDED_DATA: u8 = 95;
pub const CHANNEL_EOF: u8 = 96;
pub const CHANNEL_CLOSE: u8 = 97;
pub const CHANNEL_REQUEST: u8 = 98;
pub const CHANNEL_SUCCESS: u8 = 99;
pub const CHANNEL_FAILURE: u8 = 100;

// Disconnection reasons (RFC 4250 4.2.2).
pub const PROTOCOL_ERROR: u32 = 2;
pub const KEY_EXCHANGE_FAILED: u32 = 3;
pub const MAC_ERROR: u32 = 5;
pub const HOST_KEY_NOT_VERIFIABLE: u32 = 9;
pub const BY_APPLICATION: u32 = 11;

/// What this side says it is (4.2): no spaces or minus signs after "2.0-".
pub const VERSION: &str = "SSH-2.0-TheTaaJ_1";

/// The room this side gives the server's output, and the largest piece
/// of it in one packet: OpenSSH's own (2 MiB and 32 KiB).
pub const WINDOW: u32 = 2 * 1024 * 1024;
pub const MAX_DATA: u32 = 32 * 1024;

/// The longest version line (4.2), and how many lines may come before it.
const VERSION_LINE_MAX: usize = 255;
const LINES_BEFORE_MAX: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// A field, a length or padding that does not fit.
    Malformed,
    /// A packet whose tag does not match: changed on the way.
    Forged,
    /// The server's first line is not "SSH-2.0-...".
    Version,
    /// No method in common, of the kind named.
    NoCommon(&'static str),
    /// The server's key exchange share is not one.
    BadShare,
    /// The host key is not one of the type agreed (Ed25519 or ECDSA
    /// P-256), or not a key at all.
    BadHostKey,
    /// The host key's signature on the exchange is wrong.
    BadSignature,
    /// A message out of place (in the strict key exchange: any but its own).
    Unexpected(u8),
    /// The server ended it.
    Disconnected { reason: u32, text: String },
    /// The server did not understand a message of ours.
    Unimplemented,
    /// The server took none of our ways to authenticate; it can use these.
    Refused(String),
    /// The server would not open the channel.
    ChannelRefused { reason: u32, text: String },
    /// The server would not run the command.
    ExecRefused,
    /// More data than the window had room for.
    Window,
    /// In a later key exchange, the server signed with another host key
    /// than the one trusted at the first.
    HostKeyChanged,
    /// This side ended it (`Client::disconnect`).
    Ended,
    /// To a server: too many refused attempts to log in.
    TooManyAttempts,
    /// To a server: a service other than ssh-userauth asked for.
    ServiceRefused,
    /// To a server: its host key's signer could not sign the exchange
    /// (sshd-k7: keyd stopped, or its key gone).
    HostKeyFailed,
    /// Our own key could not sign (ssh-ecdsa-1: kept by keyd, which
    /// refused or stopped).
    KeyFailed,
}

impl Error {
    pub fn describe(&self) -> String {
        use alloc::format;
        match self {
            Error::Malformed => String::from("a malformed packet"),
            Error::Forged => String::from("a packet that failed its integrity check: changed on the way"),
            Error::Version => String::from("not an SSH 2 server"),
            Error::NoCommon(what) => format!("no {what} in common with the server"),
            Error::BadShare => String::from("the server's key exchange share is not one"),
            Error::BadHostKey => String::from("the server's host key is not a key of the type agreed (ssh-ed25519 or ecdsa-sha2-nistp256)"),
            Error::BadSignature => String::from("the host key's signature on the exchange is wrong"),
            Error::Unexpected(kind) => format!("message {kind} out of place"),
            Error::Disconnected { reason, text } => format!("the server disconnected: {text} (reason {reason})"),
            Error::Unimplemented => String::from("the server did not understand a message"),
            Error::Refused(methods) => format!("the server refused the key (it takes: {methods})"),
            Error::ChannelRefused { reason, text } => format!("the server would not open a session: {text} (reason {reason})"),
            Error::ExecRefused => String::from("the server would not run the command"),
            Error::Window => String::from("the server sent more than the window allows"),
            Error::HostKeyChanged => String::from("the server's host key changed in a new key exchange"),
            Error::Ended => String::from("ended"),
            Error::TooManyAttempts => String::from("too many refused attempts to log in"),
            Error::ServiceRefused => String::from("a service other than ssh-userauth asked for"),
            Error::HostKeyFailed => String::from("the host key could not sign the key exchange"),
            Error::KeyFailed => String::from("our key could not sign the request to log in"),
        }
    }
}

/// Whether a message of kind `kind` may go out between our KEXINIT and
/// our NEWKEYS in a later exchange (RFC 4253 7.1): the transport's own
/// (DISCONNECT, IGNORE, UNIMPLEMENTED, DEBUG) and the exchange's.
fn exchanges(kind: u8) -> bool {
    matches!(kind, DISCONNECT..=DEBUG | KEXINIT | NEWKEYS | 30..=49)
}

/// How the command ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Exit {
    Status(u32),
    Signal(String),
}

pub struct Config {
    pub user: String,
    pub command: String,
    /// Our key: a key file's (`keys::any_private_key`, then `.into()`),
    /// or one kept by keyd (`Signing::Signer`).
    pub identity: Signing,
    /// The seed of every random byte the connection uses.
    pub random: [u8; 32],
    /// The host key types asked for, in order: `kex::host_key_order` of
    /// the types known_hosts holds for the host (`keys::known_types`;
    /// ssh-ecdsa-1), or `kex::HOST_KEYS`. Names this ssh does not know
    /// are dropped; none left is HOST_KEYS.
    pub host_keys: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Version,
    KexInit,
    Reply,
    /// The host key checked against the exchange; waiting for the
    /// caller to say it is the right one.
    Trust,
    NewKeys,
    Service,
    Auth,
    Open,
    Exec,
    Running,
    Closed,
    Failed,
}

/// A key exchange after the first, which the server began (RFC 4253 9):
/// where it is. The connection's own `State` stays as it was meanwhile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rekey {
    None,
    /// Our KEXINIT and share sent, the server's reply awaited. Nothing
    /// but the exchange's own messages goes out (7.1): the rest is held.
    Reply,
    /// Our NEWKEYS sent, the server's awaited.
    NewKeys,
}

pub struct Client<S: Suite> {
    config: Config,
    state: State,
    error: Option<Error>,
    random: Random<S>,
    input: Vec<u8>,
    output: Vec<u8>,
    send: Direction<S>,
    receive: Direction<S>,
    lines_before: usize,
    server_version: String,
    client_init: Vec<u8>,
    server_init: Vec<u8>,
    negotiated: Option<Negotiated>,
    ephemeral: Option<Ephemeral>,
    next_keys: Option<(Keys, Keys)>,
    session_id: Option<[u8; 32]>,
    host_key: Option<PublicKey>,
    rekey: Rekey,
    /// What was to go out while `Rekey::Reply`, in order, for the new keys.
    held: Vec<Vec<u8>>,
    /// Exchanges after the first, done.
    rekeys: u32,
    stray: bool,
    skip_next: bool,
    banner: String,
    // The channel: theirs, the room each side has, what is waiting.
    channel: u32,
    their_window: u32,
    their_max: u32,
    our_window: u32,
    stdin: Vec<u8>,
    stdin_closed: bool,
    eof_sent: bool,
    eof_received: bool,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    exit: Option<Exit>,
}

impl<S: Suite> Client<S> {
    /// A connection, its first bytes (our version and KEXINIT) ready to send.
    pub fn new(config: Config) -> Client<S> {
        let mut config = config;
        // The asked types this ssh knows, each once, in the asked order.
        let mut asked: Vec<&str> = Vec::new();
        for name in config.host_keys.split(',') {
            if kex::HOST_KEYS.split(',').any(|ours| ours == name) && !asked.contains(&name) {
                asked.push(name);
            }
        }
        config.host_keys = if asked.is_empty() { String::from(kex::HOST_KEYS) } else { asked.join(",") };
        let mut random = Random::new(config.random);
        let client_init = kex::kexinit_with(&random.array(), &config.host_keys);
        let mut client = Client {
            config,
            state: State::Version,
            error: None,
            random,
            input: Vec::new(),
            output: Vec::new(),
            send: Direction::default(),
            receive: Direction::default(),
            lines_before: 0,
            server_version: String::new(),
            client_init,
            server_init: Vec::new(),
            negotiated: None,
            ephemeral: None,
            next_keys: None,
            session_id: None,
            host_key: None,
            rekey: Rekey::None,
            held: Vec::new(),
            rekeys: 0,
            stray: false,
            skip_next: false,
            banner: String::new(),
            channel: 0,
            their_window: 0,
            their_max: 0,
            our_window: WINDOW,
            stdin: Vec::new(),
            stdin_closed: false,
            eof_sent: false,
            eof_received: false,
            stdout: Vec::new(),
            stderr: Vec::new(),
            exit: None,
        };
        client.output.extend_from_slice(VERSION.as_bytes());
        client.output.extend_from_slice(b"\r\n");
        let init = client.client_init.clone();
        client.packet(&init);
        client
    }

    pub fn take_output(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.output)
    }

    /// The server's host key, once its signature on the exchange is
    /// checked; until `trust_host_key` nothing more is sent or read.
    pub fn host_key(&self) -> Option<PublicKey> {
        if self.state == State::Trust {
            self.host_key
        } else {
            None
        }
    }

    /// Goes on with the host key `host_key` gave.
    pub fn trust_host_key(&mut self) -> Result<(), Error> {
        if self.state != State::Trust {
            return Err(self.error.clone().unwrap_or(Error::Unexpected(NEWKEYS)));
        }
        self.packet(&[NEWKEYS]);
        let (out, into) = self.next_keys.take().expect("keys made with the reply");
        self.send.keys = out;
        if self.strict() {
            self.send.sequence = 0;
        }
        self.next_keys = Some((Keys::Plain, into));
        self.state = State::NewKeys;
        self.receive(&[])
    }

    /// Ends it, telling the server why.
    pub fn disconnect(&mut self, reason: u32, text: &str) {
        if !matches!(self.state, State::Version | State::Failed) {
            let mut out = alloc::vec![DISCONNECT];
            wire::u32(&mut out, reason);
            wire::string(&mut out, text.as_bytes());
            wire::string(&mut out, b"");
            self.packet(&out);
        }
        self.state = State::Failed;
        self.error.get_or_insert(Error::Ended);
    }

    pub fn server_version(&self) -> &str {
        &self.server_version
    }

    pub fn negotiated(&self) -> Option<Negotiated> {
        self.negotiated
    }

    /// The server's banner (USERAUTH_BANNER), as far as it came.
    pub fn take_banner(&mut self) -> String {
        core::mem::take(&mut self.banner)
    }

    /// The command runs.
    /// How many key exchanges after the first were done: one each time
    /// the server asked (its RekeyLimit).
    pub fn rekeys(&self) -> u32 {
        self.rekeys
    }

    pub fn is_running(&self) -> bool {
        matches!(self.state, State::Running | State::Closed)
    }

    /// The channel is closed both ways: nothing more will come.
    pub fn is_finished(&self) -> bool {
        self.state == State::Closed
    }

    pub fn exit(&self) -> Option<&Exit> {
        self.exit.as_ref()
    }

    pub fn error(&self) -> Option<&Error> {
        self.error.as_ref()
    }

    /// The command's output so far; taking it gives the server room for more.
    pub fn take_stdout(&mut self) -> Vec<u8> {
        let out = core::mem::take(&mut self.stdout);
        self.grant();
        out
    }

    pub fn take_stderr(&mut self) -> Vec<u8> {
        let out = core::mem::take(&mut self.stderr);
        self.grant();
        out
    }

    /// For the command's input: sent as the server's window allows.
    pub fn write(&mut self, data: &[u8]) {
        self.stdin.extend_from_slice(data);
        self.flush();
    }

    /// Input written and not yet sent: what waits for the server's
    /// window. A caller reading from somewhere stops reading while this
    /// is large (git-ssh-1), as the server is not taking it.
    pub fn pending_input(&self) -> usize {
        self.stdin.len()
    }

    /// No more input: EOF once what was written is sent.
    pub fn close_input(&mut self) {
        self.stdin_closed = true;
        self.flush();
    }

    /// Bytes from the server. An error ends the connection (the server
    /// is told why, where it can be), and is given again for anything
    /// after.
    pub fn receive(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        self.input.extend_from_slice(bytes);
        match self.process() {
            Ok(()) => Ok(()),
            Err(error) => {
                let (reason, text) = match &error {
                    Error::Disconnected { .. } => (0, ""),
                    Error::Forged => (MAC_ERROR, "MAC error"),
                    Error::NoCommon(_) | Error::BadShare | Error::BadHostKey | Error::BadSignature => (KEY_EXCHANGE_FAILED, "key exchange failed"),
                    Error::Refused(_) | Error::ChannelRefused { .. } | Error::ExecRefused => (BY_APPLICATION, "done"),
                    // Our own key could not sign (keyd refused or went):
                    // not the server's fault.
                    Error::KeyFailed => (BY_APPLICATION, "our key could not sign"),
                    _ => (PROTOCOL_ERROR, "protocol error"),
                };
                if reason != 0 {
                    self.disconnect(reason, text);
                }
                self.state = State::Failed;
                self.error = Some(error.clone());
                self.input.clear();
                Err(error)
            }
        }
    }

    fn strict(&self) -> bool {
        self.negotiated.is_some_and(|n| n.strict)
    }

    fn packet(&mut self, payload: &[u8]) {
        if self.rekey == Rekey::Reply && !exchanges(payload[0]) {
            self.held.push(payload.to_vec());
            return;
        }
        self.send.seal(payload, &mut self.random, &mut self.output);
    }

    fn process(&mut self) -> Result<(), Error> {
        loop {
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
                    if line.len() > VERSION_LINE_MAX {
                        return Err(Error::Version);
                    }
                    if line.starts_with(b"SSH-") {
                        if !(line.starts_with(b"SSH-2.0-") || line.starts_with(b"SSH-1.99-")) {
                            return Err(Error::Version);
                        }
                        self.server_version = String::from_utf8(line.to_vec()).map_err(|_| Error::Version)?;
                        self.state = State::KexInit;
                    } else {
                        // Lines before the version (4.2) are passed over.
                        self.lines_before += 1;
                        if self.lines_before > LINES_BEFORE_MAX {
                            return Err(Error::Version);
                        }
                    }
                }
                State::Trust | State::Failed => return Ok(()),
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

    /// In the first key exchange: the strict one takes nothing else.
    fn in_first_exchange(&self) -> bool {
        self.session_id.is_none() || matches!(self.state, State::KexInit | State::Reply | State::Trust | State::NewKeys)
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
                let reason = r.u32()?;
                let text = String::from_utf8_lossy(r.string()?).into_owned();
                return Err(Error::Disconnected { reason, text });
            }
            IGNORE | DEBUG | UNIMPLEMENTED if self.in_first_exchange() => {
                if self.strict() {
                    return Err(Error::Unexpected(kind));
                }
                // Before the server's KEXINIT strictness is not known
                // yet: remembered, and refused if it turns out strict.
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
                (Rekey::Reply, KEX_ECDH_REPLY) => return self.rekey_reply(&mut r),
                (Rekey::NewKeys, NEWKEYS) => {
                    r.end()?;
                    let (_, into) = self.next_keys.take().expect("keys made with the reply");
                    self.receive.keys = into;
                    if self.strict() {
                        self.receive.sequence = 0;
                    }
                    self.rekey = Rekey::None;
                    self.rekeys += 1;
                    return Ok(());
                }
                // Nothing else from the server between its KEXINIT and
                // its NEWKEYS (7.1).
                (Rekey::Reply | Rekey::NewKeys, _) => return Err(Error::Unexpected(kind)),
                _ => {}
            }
        }
        match (self.state, kind) {
            (State::KexInit, KEXINIT) => self.kexinit(payload),
            (State::Reply, KEX_ECDH_REPLY) => self.reply(&mut r),
            (State::NewKeys, NEWKEYS) => {
                r.end()?;
                let (_, into) = self.next_keys.take().expect("keys made with the reply");
                self.receive.keys = into;
                if self.strict() {
                    self.receive.sequence = 0;
                }
                let mut out = alloc::vec![SERVICE_REQUEST];
                wire::string(&mut out, b"ssh-userauth");
                self.packet(&out);
                self.state = State::Service;
                Ok(())
            }
            (_, _) if self.in_first_exchange() => Err(Error::Unexpected(kind)),
            (State::Service | State::Auth, EXT_INFO) => Ok(()),
            (State::Service, SERVICE_ACCEPT) => {
                if r.string()? != b"ssh-userauth" {
                    return Err(Error::Malformed);
                }
                self.authenticate()?;
                self.state = State::Auth;
                Ok(())
            }
            (State::Auth, USERAUTH_BANNER) => {
                self.banner.push_str(&String::from_utf8_lossy(r.string()?));
                Ok(())
            }
            (State::Auth, USERAUTH_FAILURE) => Err(Error::Refused(String::from(r.names()?))),
            (State::Auth, USERAUTH_SUCCESS) => {
                let mut out = alloc::vec![CHANNEL_OPEN];
                wire::string(&mut out, b"session");
                wire::u32(&mut out, 0);
                wire::u32(&mut out, WINDOW);
                wire::u32(&mut out, MAX_DATA);
                self.packet(&out);
                self.state = State::Open;
                Ok(())
            }
            (_, GLOBAL_REQUEST) => {
                let _name = r.string()?;
                if r.boolean()? {
                    self.packet(&[REQUEST_FAILURE]);
                }
                Ok(())
            }
            (State::Open, CHANNEL_OPEN_CONFIRMATION) => {
                if r.u32()? != 0 {
                    return Err(Error::Malformed);
                }
                self.channel = r.u32()?;
                self.their_window = r.u32()?;
                self.their_max = r.u32()?;
                let mut out = alloc::vec![CHANNEL_REQUEST];
                wire::u32(&mut out, self.channel);
                wire::string(&mut out, b"exec");
                wire::boolean(&mut out, true);
                wire::string(&mut out, self.config.command.as_bytes());
                self.packet(&out);
                self.state = State::Exec;
                Ok(())
            }
            (State::Open, CHANNEL_OPEN_FAILURE) => {
                if r.u32()? != 0 {
                    return Err(Error::Malformed);
                }
                let reason = r.u32()?;
                let text = String::from_utf8_lossy(r.string()?).into_owned();
                Err(Error::ChannelRefused { reason, text })
            }
            (State::Exec | State::Running, CHANNEL_WINDOW_ADJUST..=CHANNEL_FAILURE) => {
                if r.u32()? != 0 {
                    return Err(Error::Malformed);
                }
                self.channel_message(kind, &mut r)
            }
            (State::Closed, _) => Ok(()),
            (_, DISCONNECT..=USERAUTH_REQUEST) | (_, USERAUTH_FAILURE..=CHANNEL_FAILURE) => Err(Error::Unexpected(kind)),
            _ => {
                let mut out = alloc::vec![UNIMPLEMENTED];
                wire::u32(&mut out, sequence);
                self.packet(&out);
                Ok(())
            }
        }
    }

    fn kexinit(&mut self, payload: &[u8]) -> Result<(), Error> {
        let negotiated = kex::negotiate_with(payload, &self.config.host_keys)?;
        if negotiated.strict && self.stray {
            return Err(Error::Unexpected(IGNORE));
        }
        self.share(negotiated, payload);
        self.state = State::Reply;
        Ok(())
    }

    /// The server's KEXINIT after the first exchange: ours again, with a
    /// new cookie, then our share.
    fn rekey_init(&mut self, payload: &[u8]) -> Result<(), Error> {
        let mut negotiated = kex::negotiate_with(payload, &self.config.host_keys)?;
        // Strict or not is the first exchange's to say (OpenSSH's
        // PROTOCOL): the marker means nothing in a later KEXINIT.
        negotiated.strict = self.strict();
        self.client_init = kex::kexinit_with(&self.random.array(), &self.config.host_keys);
        let init = self.client_init.clone();
        self.packet(&init);
        self.share(negotiated, payload);
        self.rekey = Rekey::Reply;
        Ok(())
    }

    /// `negotiated` from the server's KEXINIT `payload`, kept; our share
    /// of the exchange sent.
    fn share(&mut self, negotiated: Negotiated, payload: &[u8]) {
        self.negotiated = Some(negotiated);
        self.skip_next = negotiated.skip_guess;
        self.server_init = payload.to_vec();
        let mut x25519 = self.random.array::<32>();
        let mut mlkem = self.random.array::<64>();
        let ephemeral = Ephemeral::new::<S>(negotiated.method, x25519, &mlkem);
        ct::wipe(&mut x25519);
        ct::wipe(&mut mlkem);
        let mut out = alloc::vec![KEX_ECDH_INIT];
        wire::string(&mut out, &ephemeral.share());
        self.ephemeral = Some(ephemeral);
        self.packet(&out);
    }

    fn reply(&mut self, r: &mut Reader) -> Result<(), Error> {
        let host_key = self.exchange(r)?;
        self.host_key = Some(host_key);
        self.state = State::Trust;
        Ok(())
    }

    /// The server's reply in a later exchange: the host key must be the
    /// one trusted at the first - nobody is asked again. Our NEWKEYS, then
    /// what was held, in the new keys.
    fn rekey_reply(&mut self, r: &mut Reader) -> Result<(), Error> {
        let host_key = self.exchange(r)?;
        if self.host_key != Some(host_key) {
            self.next_keys = None;
            return Err(Error::HostKeyChanged);
        }
        self.packet(&[NEWKEYS]);
        let (out, into) = self.next_keys.take().expect("keys made with the reply");
        self.send.keys = out;
        if self.strict() {
            self.send.sequence = 0;
        }
        self.next_keys = Some((Keys::Plain, into));
        self.rekey = Rekey::NewKeys;
        for mut payload in core::mem::take(&mut self.held) {
            self.send.seal(&payload, &mut self.random, &mut self.output);
            ct::wipe(&mut payload);
        }
        Ok(())
    }

    /// The exchange's reply checked - the host key's signature on H - and
    /// the next keys made (`next_keys`), the session id kept from the
    /// first; the host key.
    fn exchange(&mut self, r: &mut Reader) -> Result<PublicKey, Error> {
        let host_blob = r.string()?;
        let server_share = r.string()?;
        let signature = r.string()?;
        r.end()?;
        let negotiated = self.negotiated.expect("negotiated with KEXINIT");
        // The key must be of the type agreed (RFC 4253 7.1), not merely
        // one this side also knows.
        let host_key = PublicKey::from_blob(host_blob).filter(|key| key.algorithm() == negotiated.host_key).ok_or(Error::BadHostKey)?;
        let ephemeral = self.ephemeral.take().expect("made with our KEXINIT's answer");
        let mut k = ephemeral.shared::<S>(server_share)?;
        let client_share = ephemeral.share();
        drop(ephemeral);
        let h = kex::exchange_hash::<S>(VERSION.as_bytes(), self.server_version.as_bytes(), &self.client_init, &self.server_init, host_blob, &client_share, server_share, &k);
        // RFC 5656 6.2.1: an ECDSA host key signs H with SHA-256, as
        // its name says; Ed25519 signs H itself.
        let verified = host_key.read_signature(signature).is_some_and(|signature| host_key.verify::<S>(&h, &signature));
        if !verified {
            ct::wipe(&mut k);
            return Err(Error::BadSignature);
        }
        let session_id = *self.session_id.get_or_insert(h);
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
        self.next_keys = Some((keys(*b"AC", negotiated.out), keys(*b"BD", negotiated.into)));
        ct::wipe(&mut k);
        Ok(host_key)
    }

    /// publickey with our key (Ed25519 or ECDSA P-256), signed at once
    /// (no query first). KeyFailed if a key kept elsewhere cannot be
    /// reached or does not sign: a signature checked against its public
    /// key first (`Signing::sign`).
    fn authenticate(&mut self) -> Result<(), Error> {
        let session_id = self.session_id.expect("the exchange made it");
        let public = self.config.identity.public().ok_or(Error::KeyFailed)?;
        let mut request = alloc::vec![USERAUTH_REQUEST];
        wire::string(&mut request, self.config.user.as_bytes());
        wire::string(&mut request, b"ssh-connection");
        wire::string(&mut request, b"publickey");
        wire::boolean(&mut request, true);
        wire::string(&mut request, public.algorithm().as_bytes());
        wire::string(&mut request, &public.blob());
        let mut signed = Vec::new();
        wire::string(&mut signed, &session_id);
        signed.extend_from_slice(&request);
        let signature = self.config.identity.sign::<S>(&public, &signed).ok_or(Error::KeyFailed)?;
        wire::string(&mut request, &public.signature_blob(&signature));
        self.packet(&request);
        Ok(())
    }

    fn channel_message(&mut self, kind: u8, r: &mut Reader) -> Result<(), Error> {
        match kind {
            CHANNEL_SUCCESS if self.state == State::Exec => {
                self.state = State::Running;
                self.flush();
            }
            CHANNEL_FAILURE if self.state == State::Exec => return Err(Error::ExecRefused),
            CHANNEL_WINDOW_ADJUST => {
                self.their_window = self.their_window.checked_add(r.u32()?).ok_or(Error::Window)?;
                self.flush();
            }
            CHANNEL_DATA | CHANNEL_EXTENDED_DATA => {
                let stream = if kind == CHANNEL_EXTENDED_DATA { r.u32()? } else { 0 };
                let data = r.string()?;
                if data.len() > self.our_window as usize || data.len() > MAX_DATA as usize {
                    return Err(Error::Window);
                }
                self.our_window -= data.len() as u32;
                match stream {
                    0 => self.stdout.extend_from_slice(data),
                    1 => self.stderr.extend_from_slice(data),
                    _ => {}
                }
            }
            CHANNEL_EOF => self.eof_received = true,
            CHANNEL_CLOSE => {
                let mut out = alloc::vec![CHANNEL_CLOSE];
                wire::u32(&mut out, self.channel);
                self.packet(&out);
                self.state = State::Closed;
            }
            CHANNEL_REQUEST => {
                let name = r.string()?;
                let want_reply = r.boolean()?;
                match name {
                    b"exit-status" => self.exit = Some(Exit::Status(r.u32()?)),
                    b"exit-signal" => self.exit = Some(Exit::Signal(String::from_utf8_lossy(r.string()?).into_owned())),
                    _ if want_reply => {
                        let mut out = alloc::vec![CHANNEL_FAILURE];
                        wire::u32(&mut out, self.channel);
                        self.packet(&out);
                    }
                    _ => {}
                }
            }
            _ => return Err(Error::Unexpected(kind)),
        }
        Ok(())
    }

    /// Input, as the server's window allows; EOF after the last of it.
    fn flush(&mut self) {
        if self.state != State::Running {
            return;
        }
        while !self.stdin.is_empty() && self.their_window > 0 {
            let n = self.stdin.len().min(self.their_window as usize).min(self.their_max.min(MAX_DATA) as usize).max(1);
            let mut out = alloc::vec![CHANNEL_DATA];
            wire::u32(&mut out, self.channel);
            wire::string(&mut out, &self.stdin[..n]);
            self.packet(&out);
            self.stdin.drain(..n);
            self.their_window -= n as u32;
        }
        if self.stdin.is_empty() && self.stdin_closed && !self.eof_sent {
            let mut out = alloc::vec![CHANNEL_EOF];
            wire::u32(&mut out, self.channel);
            self.packet(&out);
            self.eof_sent = true;
        }
    }

    /// Gives the server back the room the caller has made by taking
    /// output, once that is at least half the window.
    fn grant(&mut self) {
        if !matches!(self.state, State::Exec | State::Running) {
            return;
        }
        let room = WINDOW.saturating_sub((self.stdout.len() + self.stderr.len()) as u32);
        if room > self.our_window && room - self.our_window >= WINDOW / 2 {
            let mut out = alloc::vec![CHANNEL_WINDOW_ADJUST];
            wire::u32(&mut out, self.channel);
            wire::u32(&mut out, room - self.our_window);
            self.packet(&out);
            self.our_window = room;
        }
    }
}

#[cfg(test)]
mod tests;
