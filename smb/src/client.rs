//! A session with one share (MS-SMB2 3.2): connected over a `Link`,
//! negotiated (3.1.1 alone), authenticated (SPNEGO and NTLMv2), the tree
//! connected; then one request at a time, each signed or encrypted, each
//! reply checked as the design's "Accepted in the replies" says. Any
//! reply out of place, a timeout or a broken connection takes the
//! session down for good: every later call fails at once (`Error::Down`).

use crate::keys::{kdf, Preauth, Sealer, Signer, C2S_LABEL, S2C_LABEL, SIGNING_LABEL};
use crate::wire::{self, command, flags, status, FileId, Header, Info, HEADER};
use crate::{ntlm, spnego, Error, Result};
use alloc::vec::Vec;

/// What the session runs over: a byte stream with deadlines, a clock,
/// and randomness. Deadlines and the clock are in milliseconds.
pub trait Link {
    /// All of `data` sent before `deadline` - or TimedOut, or Closed.
    fn send(&mut self, data: &[u8], deadline: u64) -> Result<()>;
    /// At least one byte into `out` before `deadline` - or TimedOut, or
    /// Closed (the other end closed).
    fn receive(&mut self, out: &mut [u8], deadline: u64) -> Result<usize>;
    fn now(&mut self) -> u64;
    /// The connection closed now: the session went down, and a server
    /// that lied or went silent keeps nothing of ours open. Nothing by
    /// default (the tests' links).
    fn close(&mut self) {}
    fn random(&mut self, out: &mut [u8]);
    /// The time as a FILETIME (100 ns since 1601), 0 if not known.
    fn filetime(&mut self) -> u64;
}

/// How long one exchange may take, the reply whole: under the 10 s a
/// client of the file protocol waits, so it hears an error, not nothing.
pub const EXCHANGE_MS: u64 = 8_000;
/// How long the connection's set-up may take, exchange by exchange.
pub const SETUP_MS: u64 = 10_000;
/// The whole set-up (NEGOTIATE, two SESSION_SETUPs, TREE_CONNECT) at
/// most: a server slow at each step still answers within it, or not at
/// all.
pub const SETUP_TOTAL_MS: u64 = 30_000;
/// An exchange over this long is slow; SLOW_MAX slow ones in a row take
/// the session down ("too slow").
pub const SLOW_MS: u64 = 4_000;
pub const SLOW_MAX: u32 = 3;
/// The least of a `limit` an exchange is begun with: one begun with a
/// few ms left would time out half-way and take the session down (its
/// reply still owed); refused instead, it leaves the session in step.
pub const EXCHANGE_MIN_MS: u64 = 500;
/// The most a read or write moves: what one credit covers.
pub const IO_MAX: u32 = 64 * 1024;
/// The most credits kept, and asked for.
pub const CREDITS_MAX: u32 = 512;
const CREDITS_ASK: u16 = 64;
/// Interim replies and notifications taken for one request, and credits
/// taken from interim replies.
pub const INTERIM_MAX: u32 = 16;
const INTERIM_CREDITS_MAX: u32 = 64;
/// A listing's caps.
pub const LIST_ENTRIES_MAX: usize = 65_536;
pub const LIST_BYTES_MAX: usize = 16 * 1024 * 1024;
const LIST_ASK: u32 = 64 * 1024;

const COMPRESSED: [u8; 4] = [0xfc, b'S', b'M', b'B'];

/// What a session is made with.
pub struct Options<'a> {
    /// The server as typed (its name goes in the tree's path and the
    /// NTLM target name).
    pub server: &'a str,
    pub share: &'a str,
    pub user: &'a str,
    pub domain: &'a str,
    pub password: &'a str,
    /// Whether a server that cannot encrypt is taken (`sign-only`).
    pub allow_unencrypted: bool,
    /// Our ciphers, in order of preference.
    pub ciphers: &'a [u16],
}

/// The ciphers offered by default: AES-256-GCM, then AES-128-GCM.
pub const CIPHERS: [u16; 2] = [wire::AES_256_GCM, wire::AES_128_GCM];

/// A session with a share, its tree connected.
pub struct Session<L: Link> {
    link: L,
    message_id: u64,
    credits: u32,
    session_id: u64,
    tree_id: u32,
    signer: Option<Signer>,
    sealer: Option<Sealer>,
    /// Whether every request is encrypted and every reply must be.
    encrypt: bool,
    down: Option<&'static str>,
    slow: u32,
    pub max_read: u32,
    pub max_write: u32,
    /// QUERY_DIRECTORY's OutputBufferLength: LIST_ASK within the
    /// server's MaxTransactSize.
    list_ask: u32,
    /// When the caller's request must be done by (ms, `Link::now`'s):
    /// every exchange inside it ends by then (`limit`). u64::MAX: none.
    budget: u64,
    /// Names left out of listings (`wire::query_directory_reply`).
    pub skipped: u64,
    /// The cipher and signing algorithm in use (wire's numbers; 0 for no
    /// cipher).
    pub cipher: u16,
    pub signing: u16,
    /// Whether the server asked for encryption (session or share).
    pub server_encrypts: bool,
}

/// What an exchange's reply is: its header and the whole message.
struct Reply {
    header: Header,
    message: Vec<u8>,
}

impl Reply {
    /// The reply's status as an error, unless SUCCESS (or `also`).
    fn ok(self, also: u32) -> Result<Reply> {
        if self.header.status == status::SUCCESS || (also != 0 && self.header.status == also) {
            return Ok(self);
        }
        wire::check_error(&self.message)?;
        Err(Error::Status(self.header.status))
    }
}

impl<L: Link> Session<L> {
    /// Connects over `link` (the TCP connection made): negotiate,
    /// authenticate, the tree. The password is used here and kept nowhere.
    pub fn connect(link: L, options: &Options) -> Result<Session<L>> {
        let mut session = Session {
            link,
            message_id: 0,
            credits: 1,
            session_id: 0,
            tree_id: 0,
            signer: None,
            sealer: None,
            encrypt: false,
            down: None,
            slow: 0,
            max_read: 0,
            max_write: 0,
            list_ask: LIST_ASK,
            budget: u64::MAX,
            skipped: 0,
            cipher: 0,
            signing: 0,
            server_encrypts: false,
        };
        // The whole set-up within SETUP_TOTAL_MS, however the server
        // spreads its answers over the four exchanges.
        session.limit(SETUP_TOTAL_MS);
        let made = session.set_up(options);
        session.unlimit();
        match made {
            Ok(()) => Ok(session),
            Err(error) => {
                // A session the server made is logged off, as a courtesy,
                // when it was refused here; a second at most.
                if session.session_id != 0 && session.signer.is_some() && session.down.is_none() {
                    session.limit(1000);
                    let _ = session.call(command::LOGOFF, wire::small_request(), false, SETUP_MS);
                }
                session.link.close();
                Err(error)
            }
        }
    }

    fn set_up(&mut self, options: &Options) -> Result<()> {
        // NEGOTIATE.
        let mut guid = [0u8; 16];
        self.link.random(&mut guid);
        let mut salt = [0u8; 32];
        self.link.random(&mut salt);
        let mut preauth = Preauth::new();
        let request = wire::negotiate_request(&guid, &salt, options.ciphers);
        let reply = self.raw(command::NEGOTIATE, request, Some(&mut preauth))?.ok(0)?;
        preauth.update(&reply.message);
        let negotiated = wire::negotiate_reply(&reply.message, options.ciphers)?;
        if negotiated.cipher == 0 && !options.allow_unencrypted {
            return Err(Error::Unsupported("offers no encryption (sign-only allows that)"));
        }
        if !spnego::offers_ntlmssp(&negotiated.security_blob)? {
            return Err(Error::Unsupported("does not offer NTLM authentication"));
        }
        self.list_ask = LIST_ASK.min(negotiated.max_transact);
        self.max_read = negotiated.max_read.min(IO_MAX);
        self.max_write = negotiated.max_write.min(IO_MAX);
        if self.max_read < 4096 || self.max_write < 4096 || self.list_ask < 4096 {
            return Err(Error::Malformed("MaxRead or MaxWrite under 4 KiB"));
        }
        self.cipher = negotiated.cipher;
        self.signing = negotiated.signing;

        // SESSION_SETUP, first: NTLM's NEGOTIATE.
        let ntlm_negotiate = ntlm::negotiate();
        let mut session_hash = preauth.clone();
        let reply = self.raw(command::SESSION_SETUP, wire::session_setup_request(&spnego::init(&ntlm_negotiate)), Some(&mut session_hash))?.ok(status::MORE_PROCESSING_REQUIRED)?;
        if reply.header.status != status::MORE_PROCESSING_REQUIRED {
            return Err(Error::Malformed("a session before authentication"));
        }
        if reply.header.session_id == 0 {
            return Err(Error::Malformed("no SessionId"));
        }
        self.session_id = reply.header.session_id;
        session_hash.update(&reply.message);
        let (_, blob) = wire::session_setup_reply(&reply.message)?;
        let response = spnego::parse_response(blob)?;
        if response.state == Some(spnego::REJECT) {
            return Err(Error::Unsupported("rejected NTLM authentication"));
        }
        let challenge_message = response.token.ok_or(Error::Malformed("no NTLM CHALLENGE"))?.to_vec();
        let challenge = ntlm::parse_challenge(&challenge_message)?;

        // SESSION_SETUP, second: AUTHENTICATE, and the mechListMIC.
        let mut client_challenge = [0u8; 8];
        self.link.random(&mut client_challenge);
        let now = self.link.filetime();
        let spn = alloc::format!("cifs/{}", options.server);
        let authenticated = ntlm::authenticate(&ntlm_negotiate, &challenge_message, &challenge, options.user, options.domain, options.password, &client_challenge, now, &spn)?;
        let mut client_key = ntlm::sign_key(&authenticated.session_key, true);
        let mech_types = spnego::mech_types();
        let mic = ntlm::signature(&client_key, 0, &mech_types);
        crypto::ct::wipe(&mut client_key);
        let blob = spnego::response(&authenticated.message, &mic);
        let reply = self.raw(command::SESSION_SETUP, wire::session_setup_request(&blob), Some(&mut session_hash))?;
        if wire::is_logon_refusal(reply.header.status) {
            self.session_id = 0;
            return Err(Error::LoggedOff(reply.header.status));
        }
        let reply = reply.ok(0)?;
        if reply.header.session_id != self.session_id {
            return Err(Error::Malformed("the SessionId changed"));
        }

        // The keys, from the hash before this last reply - which must be
        // signed with them before anything in it is believed.
        let context = session_hash.0;
        let session_key = &authenticated.session_key;
        let mut signing_key = kdf(session_key, SIGNING_LABEL, &context, 128);
        let signer = Signer::new(self.signing, &signing_key);
        crypto::ct::wipe(&mut signing_key);
        let signer = signer?;
        if reply.header.flags & flags::SIGNED == 0 {
            // Samba and Windows do not sign a guest's or anonymous
            // session's last reply. It is refused either way; its flags,
            // read unverified, only choose what the user is told.
            if wire::session_setup_reply(&reply.message).is_ok_and(|(session_flags, _)| session_flags & (wire::SESSION_FLAG_IS_GUEST | wire::SESSION_FLAG_IS_NULL) != 0) {
                return Err(Error::Unsupported("offered only a guest or anonymous session"));
            }
            return Err(Error::Forged);
        }
        if !signer.verify(&reply.message)? {
            return Err(Error::Forged);
        }
        self.signer = Some(signer);
        let (session_flags, blob) = wire::session_setup_reply(&reply.message)?;
        if session_flags & (wire::SESSION_FLAG_IS_GUEST | wire::SESSION_FLAG_IS_NULL) != 0 {
            return Err(Error::Unsupported("offered only a guest or anonymous session"));
        }
        if !blob.is_empty() {
            let response = spnego::parse_response(blob)?;
            if response.state.is_some_and(|state| state != spnego::ACCEPT_COMPLETED) {
                return Err(Error::Malformed("SPNEGO not completed"));
            }
            if let Some(mic) = response.mic {
                let mut server_key = ntlm::sign_key(session_key, false);
                let expected = ntlm::signature(&server_key, 0, &mech_types);
                crypto::ct::wipe(&mut server_key);
                if !crypto::ct::equal(&expected, mic) {
                    return Err(Error::Forged);
                }
            }
        }
        if self.cipher != 0 {
            let bits = if self.cipher == wire::AES_256_GCM { 256 } else { 128 };
            let mut ours = kdf(session_key, C2S_LABEL, &context, bits);
            let mut theirs = kdf(session_key, S2C_LABEL, &context, bits);
            let sealer = Sealer::new(&ours, &theirs, self.session_id);
            crypto::ct::wipe(&mut ours);
            crypto::ct::wipe(&mut theirs);
            self.sealer = Some(sealer?);
            // Encrypted whenever the server can: `sign-only` only lets a
            // server that cannot be taken.
            self.encrypt = true;
        }
        self.server_encrypts = session_flags & wire::SESSION_FLAG_ENCRYPT_DATA != 0;
        if self.server_encrypts && self.sealer.is_none() {
            return Err(Error::Malformed("encryption asked for with no cipher"));
        }

        // TREE_CONNECT.
        let path = alloc::format!("\\\\{}\\{}", options.server, options.share);
        let reply = self.call(command::TREE_CONNECT, wire::tree_connect_request(&path), false, SETUP_MS)?;
        let (share_type, share_flags, _access) = wire::tree_connect_reply(&reply.message)?;
        if share_type != wire::SHARE_TYPE_DISK {
            return Err(Error::Unsupported("shares no disk by that name (a printer or pipe)"));
        }
        if share_flags & wire::SHAREFLAG_ENCRYPT_DATA != 0 {
            if self.sealer.is_none() {
                return Err(Error::Malformed("encryption asked for with no cipher"));
            }
            self.server_encrypts = true;
        }
        self.tree_id = reply.header.tree_id();
        Ok(())
    }

    /// Why the session is down, if it is.
    pub fn down(&self) -> Option<&'static str> {
        self.down
    }

    pub fn encrypted(&self) -> bool {
        self.encrypt
    }

    /// One exchange before the session's keys exist (NEGOTIATE,
    /// SESSION_SETUP): nothing signed, nothing verified here; the request
    /// added to `preauth` if given.
    fn raw(&mut self, command: u16, body: Vec<u8>, preauth: Option<&mut Preauth>) -> Result<Reply> {
        let message = self.message(command, &body, false);
        if let Some(preauth) = preauth {
            preauth.update(&message);
        }
        self.run(command, message, false, SETUP_MS)
    }

    /// One exchange in the session: signed or encrypted, the reply
    /// checked; its status an error unless SUCCESS (`also`: one more
    /// status that is not).
    fn call(&mut self, command: u16, body: Vec<u8>, tree: bool, wait: u64) -> Result<Reply> {
        self.call_also(command, body, tree, wait, 0)
    }

    /// From now on, until `unlimit`, every exchange must be done within
    /// `ms` in all: one deadline for the caller's whole request, however
    /// many exchanges it takes (a file service's request must be answered
    /// before its client gives up, and the loop serves others). An
    /// exchange cut short by it takes the session down (its reply may
    /// still come); one not yet begun is refused with TimedOut, and the
    /// session stays up.
    pub fn limit(&mut self, ms: u64) {
        self.budget = self.link.now().saturating_add(ms);
    }

    pub fn unlimit(&mut self) {
        self.budget = u64::MAX;
    }

    /// Whether a `limit` is set.
    pub fn limited(&self) -> bool {
        self.budget != u64::MAX
    }

    /// Down, for `why`: the keys wiped and the connection closed.
    fn go_down(&mut self, why: &'static str) {
        if self.down.is_none() {
            self.down = Some(why);
        }
        self.signer = None;
        self.sealer = None;
        self.link.close();
    }

    fn call_also(&mut self, command: u16, body: Vec<u8>, tree: bool, wait: u64, also: u32) -> Result<Reply> {
        // Down first: its keys are dropped then, and the reason is what
        // the caller is to hear, not "no keys".
        if let Some(why) = self.down {
            return Err(Error::Down(why));
        }
        let mut message = self.message(command, &body, tree);
        let frame = if self.encrypt {
            self.sealer.as_mut().ok_or(Error::Down("no keys"))?.seal(&message)?
        } else {
            let signer = self.signer.as_ref().ok_or(Error::Down("no keys"))?;
            let flags_now = u32::from_le_bytes([message[16], message[17], message[18], message[19]]) | flags::SIGNED;
            message[16..20].copy_from_slice(&flags_now.to_le_bytes());
            let signature = signer.sign(&message)?;
            message[48..64].copy_from_slice(&signature);
            message
        };
        let reply = self.run(command, frame, true, wait)?;
        // The server ended the session or the tree (it expired, an
        // administrator closed it, the share went): every request after
        // would fail the same way - down, and said so.
        if matches!(reply.header.status, status::NETWORK_SESSION_EXPIRED | status::USER_SESSION_DELETED | status::NETWORK_NAME_DELETED) {
            self.go_down("the server ended the session");
        }
        reply.ok(also)
    }

    /// The request's message: the header (the next MessageId, a credit,
    /// the session's and tree's ids), then `body`.
    fn message(&mut self, command: u16, body: &[u8], tree: bool) -> Vec<u8> {
        let header = Header {
            credit_charge: 1,
            status: 0,
            command,
            credits: if self.credits < CREDITS_MAX / 2 { CREDITS_ASK } else { 1 },
            flags: 0,
            next_command: 0,
            message_id: self.message_id,
            async_or_tree: if tree { Header::sync_tree(self.tree_id) } else { 0 },
            session_id: self.session_id,
            signature: [0; 16],
        };
        let mut message = Vec::with_capacity(HEADER + body.len());
        header.encode(&mut message);
        message.extend_from_slice(body);
        message
    }

    /// Sends `frame` (the request with MessageId `self.message_id`) and
    /// reads until its final reply; takes the session down on any error
    /// but a status. `keyed`: the session's keys exist, so the reply must
    /// be signed or encrypted as the session is.
    fn run(&mut self, command: u16, frame: Vec<u8>, keyed: bool, wait: u64) -> Result<Reply> {
        if let Some(why) = self.down {
            return Err(Error::Down(why));
        }
        let started = self.link.now();
        // The caller's request has (all but) used its time: this exchange
        // is not begun. Nothing is in flight, so the session stays in step and
        // up - a slow but working server is not lost for one long listing.
        if self.budget.saturating_sub(started) < EXCHANGE_MIN_MS {
            return Err(Error::TimedOut);
        }
        let result = self.exchange(command, &frame, keyed, started.saturating_add(wait).min(self.budget));
        let took = self.link.now().saturating_sub(started);
        match &result {
            Ok(_) => {
                self.slow = if took > SLOW_MS { self.slow + 1 } else { 0 };
                if self.slow >= SLOW_MAX {
                    self.down = Some("too slow");
                }
            }
            Err(error) => self.down = Some(down_reason(error)),
        }
        if let Some(why) = self.down {
            self.go_down(why);
        }
        result
    }

    fn exchange(&mut self, command: u16, frame: &[u8], keyed: bool, deadline: u64) -> Result<Reply> {
        if self.credits == 0 {
            return Err(Error::Malformed("the server left no credits"));
        }
        let id = self.message_id;
        self.message_id += 1;
        self.credits -= 1;
        let mut out = Vec::with_capacity(4 + frame.len());
        out.extend_from_slice(&wire::frame_prefix(frame.len()));
        out.extend_from_slice(frame);
        self.link.send(&out, deadline)?;
        let (mut interim, mut interim_credits) = (0u32, 0u32);
        loop {
            let frame = self.receive_frame(deadline)?;
            let (message, sealed) = if frame.starts_with(&wire::TRANSFORM) {
                let sealer = self.sealer.as_ref().ok_or(Error::Malformed("an encrypted reply with no keys"))?;
                (sealer.open(&frame)?, true)
            } else if frame.starts_with(&COMPRESSED) {
                return Err(Error::Malformed("a compressed reply (never offered)"));
            } else {
                (frame, false)
            };
            let header = Header::decode(&message)?;
            if header.message_id == u64::MAX && header.command == command::OPLOCK_BREAK {
                // A notification we never asked for (no oplocks): counted,
                // dropped, nothing believed.
                interim += 1;
                if interim > INTERIM_MAX {
                    return Err(Error::Malformed("notifications without end"));
                }
                continue;
            }
            if header.message_id != id {
                return Err(Error::Malformed("a reply to another request"));
            }
            if header.command != command {
                return Err(Error::Malformed("a reply to another command"));
            }
            if header.status == status::PENDING && header.flags & flags::ASYNC_COMMAND == 0 {
                // An interim reply is async (MS-SMB2 3.3.4.2): a sync one
                // would be taken as final, and the real reply, later, put
                // the next exchange out of step.
                return Err(Error::Malformed("a PENDING reply that is not async"));
            }
            if header.status == status::PENDING {
                interim += 1;
                if interim > INTERIM_MAX {
                    return Err(Error::Malformed("interim replies without end"));
                }
                let credits = u32::from(header.credits).min(INTERIM_CREDITS_MAX - interim_credits);
                interim_credits += credits;
                self.credits = (self.credits + credits).min(CREDITS_MAX);
                continue;
            }
            // The server ended the session: it often says so plain (the
            // keys are gone on its side). Nothing of such a reply is
            // believed; the session is down either way, and this is why.
            if keyed && !sealed && header.flags & flags::SIGNED == 0 && matches!(header.status, status::USER_SESSION_DELETED | status::NETWORK_SESSION_EXPIRED) {
                return Err(Error::Down("the server ended the session"));
            }
            if keyed {
                if self.encrypt {
                    if !sealed {
                        return Err(Error::Malformed("a plain reply in an encrypted session"));
                    }
                    if header.session_id != self.session_id {
                        return Err(Error::Malformed("an encrypted reply for another session"));
                    }
                } else {
                    let signer = self.signer.as_ref().ok_or(Error::Down("no keys"))?;
                    if header.flags & flags::SIGNED == 0 || header.session_id != self.session_id {
                        return Err(Error::Malformed("an unsigned reply"));
                    }
                    if !signer.verify(&message)? {
                        return Err(Error::Forged);
                    }
                }
            } else if sealed {
                return Err(Error::Malformed("an encrypted reply before the session"));
            }
            self.credits = (self.credits + u32::from(header.credits)).min(CREDITS_MAX);
            // STOPPED_ON_SYMLINK and PATH_NOT_COVERED (a symbolic link or
            // junction, a DFS referral) are answers like any other: the
            // caller gets their status and follows nothing (`ok`), and
            // the session goes on - one link on a share is no reason to
            // lose the mount.
            return Ok(Reply { header, message });
        }
    }

    fn receive_exact(&mut self, out: &mut [u8], deadline: u64) -> Result<()> {
        let mut filled = 0;
        while filled < out.len() {
            let got = self.link.receive(&mut out[filled..], deadline)?;
            if got == 0 {
                return Err(Error::Closed);
            }
            filled += got;
        }
        Ok(())
    }

    fn receive_frame(&mut self, deadline: u64) -> Result<Vec<u8>> {
        let mut prefix = [0u8; 4];
        self.receive_exact(&mut prefix, deadline)?;
        let length = wire::frame_length(prefix).ok_or(Error::TooBig)?;
        if length < HEADER {
            return Err(Error::Malformed("a frame shorter than a header"));
        }
        let mut frame = alloc::vec![0u8; length];
        self.receive_exact(&mut frame, deadline)?;
        Ok(frame)
    }

    // -----------------------------------------------------------------
    // The file operations. Paths are in the share, '/' between parts.

    /// CREATE: the id and what the reply says of the file.
    pub fn open(&mut self, path: &str, access: u32, disposition: u32, options: u32) -> Result<(FileId, Info)> {
        let name = crate::name::smb_path(path)?;
        let attributes = if options & wire::FILE_DIRECTORY_FILE != 0 { 0 } else { wire::ATTRIBUTE_NORMAL };
        let reply = self.call(command::CREATE, wire::create_request(&name, access | wire::access::SYNCHRONIZE, attributes, disposition, options), true, EXCHANGE_MS)?;
        wire::create_reply(&reply.message)
    }

    pub fn close(&mut self, id: &FileId) -> Result<()> {
        let reply = self.call(command::CLOSE, wire::close_request(id), true, EXCHANGE_MS)?;
        wire::close_reply(&reply.message)
    }

    /// Up to `length` bytes (at most max_read) from `offset`; empty at
    /// the end.
    pub fn read(&mut self, id: &FileId, offset: u64, length: u32) -> Result<Vec<u8>> {
        let length = length.min(self.max_read);
        let reply = self.call_also(command::READ, wire::read_request(id, offset, length), true, EXCHANGE_MS, status::END_OF_FILE)?;
        if reply.header.status == status::END_OF_FILE {
            return Ok(Vec::new());
        }
        Ok(wire::read_reply(&reply.message, length)?.to_vec())
    }

    /// Writes `data` (at most max_write) at `offset`: the count written.
    pub fn write(&mut self, id: &FileId, offset: u64, data: &[u8]) -> Result<usize> {
        if data.len() > self.max_write as usize {
            return Err(Error::TooBig);
        }
        let reply = self.call(command::WRITE, wire::write_request(id, offset, data), true, EXCHANGE_MS)?;
        wire::write_reply(&reply.message, data.len())
    }

    pub fn flush(&mut self, id: &FileId) -> Result<()> {
        let reply = self.call(command::FLUSH, wire::flush_request(id), true, EXCHANGE_MS)?;
        wire::small_reply(&reply.message)
    }

    /// Every entry of the open directory `id` ("." and ".." left out), in
    /// the server's order, within the caps.
    pub fn list(&mut self, id: &FileId) -> Result<Vec<wire::Entry>> {
        let mut entries = Vec::new();
        let mut bytes = 0usize;
        let mut first = true;
        loop {
            let ask = self.list_ask;
            let reply = self.call_also(command::QUERY_DIRECTORY, wire::query_directory_request(id, first, ask), true, EXCHANGE_MS, status::NO_MORE_FILES)?;
            first = false;
            if reply.header.status == status::NO_MORE_FILES {
                return Ok(entries);
            }
            bytes += reply.message.len();
            self.skipped += wire::query_directory_reply(&reply.message, ask, &mut entries)? as u64;
            if entries.len() > LIST_ENTRIES_MAX || bytes > LIST_BYTES_MAX {
                return Err(Error::TooBig);
            }
        }
    }

    pub fn set_info(&mut self, id: &FileId, class: u8, data: &[u8]) -> Result<()> {
        let reply = self.call(command::SET_INFO, wire::set_info_request(id, class, data), true, EXCHANGE_MS)?;
        wire::set_info_reply(&reply.message)
    }

    /// Renames the open `id` to `to` (in the share), replacing what is
    /// there.
    pub fn rename(&mut self, id: &FileId, to: &str) -> Result<()> {
        let to = crate::name::smb_path(to)?;
        if to.is_empty() {
            return Err(Error::BadName);
        }
        self.set_info(id, wire::FILE_RENAME_INFORMATION, &wire::rename_information(&to, true))
    }

    pub fn truncate(&mut self, id: &FileId, length: u64) -> Result<()> {
        self.set_info(id, wire::FILE_END_OF_FILE_INFORMATION, &length.to_le_bytes())
    }

    pub fn echo(&mut self) -> Result<()> {
        let reply = self.call(command::ECHO, wire::small_request(), false, EXCHANGE_MS)?;
        wire::small_reply(&reply.message)
    }

    /// The tree and the session ended, as a courtesy: whatever the server
    /// answers, the session is down after.
    pub fn end(&mut self) {
        if self.down.is_none() {
            let _ = self.call(command::TREE_DISCONNECT, wire::small_request(), true, EXCHANGE_MS);
            let _ = self.call(command::LOGOFF, wire::small_request(), false, EXCHANGE_MS);
        }
        self.down = Some("unmounted");
        self.signer = None;
        self.sealer = None;
    }

    /// The link, to close it.
    pub fn link(&mut self) -> &mut L {
        &mut self.link
    }
}

fn down_reason(error: &Error) -> &'static str {
    match error {
        Error::Malformed(why) => why,
        Error::Forged => "a forged or corrupted reply",
        Error::Closed => "the server closed the connection",
        Error::TimedOut => "the server did not answer in time",
        Error::Down(why) => why,
        Error::TooBig => "a reply over this client's caps",
        Error::Status(_) | Error::LoggedOff(_) | Error::Unsupported(_) | Error::BadName => "refused",
    }
}

/// A Status error is the server's answer to one request; the session
/// goes on. Everything else took it down.
pub fn is_status(error: &Error) -> bool {
    matches!(error, Error::Status(_))
}

/// For messages: the cipher's and signing algorithm's names.
pub fn cipher_name(cipher: u16) -> &'static str {
    match cipher {
        wire::AES_128_GCM => "AES-128-GCM",
        wire::AES_256_GCM => "AES-256-GCM",
        0 => "none",
        _ => "?",
    }
}

pub fn signing_name(signing: u16) -> &'static str {
    match signing {
        wire::AES_GMAC => "AES-GMAC",
        wire::AES_CMAC => "AES-CMAC",
        _ => "?",
    }
}

