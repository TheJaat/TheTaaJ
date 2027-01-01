//! The client against a server made here from the crate's own pieces
//! (packet.rs, kex.rs): every method and cipher, the channel's windows
//! both ways, the strict key exchange, the refusals - and packets cut,
//! changed and made up, which must end the connection with an error,
//! never a panic. That the pieces mean what OpenSSH means by them is
//! tests/vectors.rs's (values made by tests/make-vectors.py, which
//! shares no code with this crate) and tests/openssh.rs's (sshd itself).

use super::*;
use crypto::mlkem::{CT, EK};
use crypto::Ours;
use kex::Method;

const HOST_SEED: [u8; 32] = [0x11; 32];
const USER_SEED: [u8; 32] = [0x22; 32];

fn identity() -> keys::Identity {
    keys::Identity { seed: USER_SEED, public: Ours::ed25519_public(&USER_SEED), comment: String::from("test") }
}

fn client(command: &str, seed: u8) -> Client<Ours> {
    Client::new(Config { user: String::from("taaj"), command: String::from(command), identity: identity().into(), random: [seed; 32], host_keys: String::from(kex::HOST_KEYS) })
}

/// How the made-up server behaves in its key exchange.
#[derive(Clone)]
struct Options {
    methods: &'static str,
    ciphers: &'static str,
    strict: bool,
    /// Sends IGNORE before its KEXINIT.
    stray: bool,
    /// Resets its sequence numbers after NEWKEYS even when not strict
    /// (or not when strict): out of step with the client.
    wrong_reset: bool,
    /// Signs something other than H.
    bad_signature: bool,
    /// Sends an ECDSA host key (and its good signature) though its
    /// KEXINIT offers only ssh-ed25519 (ssh-ecdsa-1).
    other_host_key_type: bool,
    /// Lines before its version line.
    preamble: &'static str,
    /// Changes its share (S_REPLY): on the way, after it is signed; or,
    /// with `change_signed`, before it is hashed and signed, its own K
    /// kept (ssh-pq-tests-1).
    change_share: Option<fn(&mut Vec<u8>)>,
    change_signed: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { methods: "mlkem768x25519-sha256,curve25519-sha256", ciphers: "chacha20-poly1305@openssh.com,aes256-gcm@openssh.com", strict: true, stray: false, wrong_reset: false, bad_signature: false, other_host_key_type: false, preamble: "", change_share: None, change_signed: false }
    }
}

struct Server {
    options: Options,
    send: Direction<Ours>,
    receive: Direction<Ours>,
    random: Random<Ours>,
    input: Vec<u8>,
    output: Vec<u8>,
    client_version: Vec<u8>,
    server_init: Vec<u8>,
    client_init: Vec<u8>,
    session_id: [u8; 32],
    strict: bool,
    /// What it signs the exchange with (`HOST_SEED`; changed to test a
    /// host key that changes in a later exchange).
    host_seed: [u8; 32],
}

const SERVER_VERSION: &str = "SSH-2.0-Made_up_for_tests";

impl Server {
    fn new(options: Options) -> Server {
        let mut server = Server {
            options,
            send: Direction::default(),
            receive: Direction::default(),
            random: Random::new([0x33; 32]),
            input: Vec::new(),
            output: Vec::new(),
            client_version: Vec::new(),
            server_init: Vec::new(),
            client_init: Vec::new(),
            session_id: [0; 32],
            strict: false,
            host_seed: HOST_SEED,
        };
        server.output.extend_from_slice(server.options.preamble.as_bytes());
        server.output.extend_from_slice(SERVER_VERSION.as_bytes());
        server.output.extend_from_slice(b"\r\n");
        if server.options.stray {
            server.packet(&[IGNORE, 0, 0, 0, 0]);
        }
        let init = server.kexinit(0x44, server.options.strict);
        server.packet(&init);
        server.server_init = init;
        server
    }

    /// Its KEXINIT, the cookie `cookie`'s bytes; the strict marker only
    /// if `strict`.
    fn kexinit(&self, cookie: u8, strict: bool) -> Vec<u8> {
        let mut init = alloc::vec![KEXINIT];
        init.extend_from_slice(&[cookie; 16]);
        let methods = if strict { alloc::format!("{},{}", self.options.methods, kex::STRICT_SERVER) } else { String::from(self.options.methods) };
        for list in [methods.as_str(), "ssh-ed25519", self.options.ciphers, self.options.ciphers, "hmac-sha2-256-etm@openssh.com", "hmac-sha2-256-etm@openssh.com", "none", "none", "", ""] {
            wire::string(&mut init, list.as_bytes());
        }
        wire::boolean(&mut init, false);
        wire::u32(&mut init, 0);
        init
    }

    fn packet(&mut self, payload: &[u8]) {
        self.send.seal(payload, &mut self.random, &mut self.output);
    }

    /// A KEXINIT after the first, as sshd sends one at its RekeyLimit: a
    /// new cookie, the same lists - but no strict marker, which OpenSSH
    /// sends in its first KEXINIT only. Strict or not stays the first's.
    fn rekey(&mut self) {
        let init = self.kexinit(0x45, false);
        self.packet(&init);
        self.server_init = init;
    }

    /// The client's packets that have come whole.
    fn packets(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        self.input.extend_from_slice(bytes);
        if self.client_version.is_empty() {
            let end = self.input.windows(2).position(|w| w == b"\r\n").expect("the client's version line");
            self.client_version = self.input[..end].to_vec();
            self.input.drain(..end + 2);
        }
        let mut out = Vec::new();
        while let Some((payload, used)) = self.receive.open(&self.input).expect("the client's packets open") {
            self.input.drain(..used);
            out.push(payload);
        }
        out
    }

    /// The key exchange's reply to the client's init.
    fn reply(&mut self, client_init: &[u8], ecdh_init: &[u8]) -> (Keys, Keys) {
        self.client_init = client_init.to_vec();
        let ours = kex::negotiate(client_init).expect("we agree");
        let _ = ours;
        let mut r = Reader::new(&ecdh_init[1..]);
        let share = r.string().unwrap().to_vec();
        let x25519_secret = [0x55u8; 32];
        let x25519_public = Ours::x25519_public(&x25519_secret);
        // The method: the client's first the server has.
        let method = wire::choose("mlkem768x25519-sha256,curve25519-sha256,curve25519-sha256@libssh.org", self.options.methods).unwrap();
        let (server_share, k) = if method == kex::MLKEM768X25519 {
            assert_eq!(share.len(), EK + 32);
            let ek: &[u8; EK] = share[..EK].try_into().unwrap();
            let (k_pq, ct) = Ours::mlkem768_encapsulate(ek, &[0x66; 32]).unwrap();
            let k_cl = Ours::x25519_shared(&x25519_secret, share[EK..].try_into().unwrap()).unwrap();
            let mut both = k_pq.to_vec();
            both.extend_from_slice(&k_cl);
            let mut k = Vec::new();
            wire::string(&mut k, &Ours::sha256(&both));
            let mut s = ct.to_vec();
            s.extend_from_slice(&x25519_public);
            (s, k)
        } else {
            assert_eq!(share.len(), 32);
            let k_cl = Ours::x25519_shared(&x25519_secret, share[..].try_into().unwrap()).unwrap();
            let mut k = Vec::new();
            wire::mpint(&mut k, &k_cl);
            (x25519_public.to_vec(), k)
        };
        let mut server_share = server_share;
        let (change_share, change_signed) = (self.options.change_share, self.options.change_signed);
        let change = |share: &mut Vec<u8>, signed: bool| {
            if let Some(change) = change_share.filter(|_| change_signed == signed) {
                change(share);
            }
        };
        change(&mut server_share, true);
        let host_public = Ours::ed25519_public(&self.host_seed);
        let ecdsa_host = keys::P256Identity::new([0x21; 32], String::new()).expect("a P-256 key");
        let ecdsa_public = keys::PublicKey::P256(ecdsa_host.public);
        let host_blob = if self.options.other_host_key_type { ecdsa_public.blob() } else { keys::blob(&host_public) };
        let h = kex::exchange_hash::<Ours>(&self.client_version, SERVER_VERSION.as_bytes(), client_init, &self.server_init, &host_blob, &share, &server_share, &k);
        // The first exchange's H is the session id, for good (4253 7.2).
        if self.session_id == [0; 32] {
            self.session_id = h;
        }
        let session_id = self.session_id;
        let mut signed = h;
        if self.options.bad_signature {
            signed[0] ^= 1;
        }
        let blob = if self.options.other_host_key_type {
            let raw = keys::Signing::from(ecdsa_host).sign::<Ours>(&ecdsa_public, &signed).expect("signed");
            ecdsa_public.signature_blob(&raw)
        } else {
            let signature = Ours::ed25519_sign(&self.host_seed, &signed);
            let mut blob = Vec::new();
            wire::string(&mut blob, b"ssh-ed25519");
            wire::string(&mut blob, &signature);
            blob
        };
        change(&mut server_share, false);
        let mut reply = alloc::vec![KEX_ECDH_REPLY];
        wire::string(&mut reply, &host_blob);
        wire::string(&mut reply, &server_share);
        wire::string(&mut reply, &blob);
        self.packet(&reply);
        self.packet(&[NEWKEYS]);
        // The client's choices of cipher, per direction.
        let cipher = wire::choose("chacha20-poly1305@openssh.com,aes256-gcm@openssh.com", self.options.ciphers).unwrap();
        let cipher = if cipher == kex::CHACHA { Cipher::ChaCha } else { Cipher::Gcm };
        let make = |letters: [u8; 2]| {
            let mut iv = [0u8; 12];
            let mut key = [0u8; 64];
            kex::derive::<Ours>(&k, &h, letters[0], &session_id, &mut iv[..cipher.iv_length()]);
            kex::derive::<Ours>(&k, &h, letters[1], &session_id, &mut key[..cipher.key_length()]);
            match cipher {
                Cipher::ChaCha => Keys::chacha(&key),
                Cipher::Gcm => Keys::Gcm { key: key[..32].try_into().unwrap(), iv },
            }
        };
        self.strict = self.options.strict;
        (make(*b"BD"), make(*b"AC"))
    }

    fn newkeys_out(&mut self, keys: Keys) {
        self.send.keys = keys;
        if self.strict != self.options.wrong_reset {
            self.send.sequence = 0;
        }
    }

    fn newkeys_in(&mut self, keys: Keys) {
        self.receive.keys = keys;
        if self.strict != self.options.wrong_reset {
            self.receive.sequence = 0;
        }
    }

    fn take(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.output)
    }
}

/// Runs the exchange to the client's USERAUTH_REQUEST, which the server
/// checks as sshd would; returns both, the request read.
fn connect(options: Options, command: &str) -> Result<(Client<Ours>, Server), Error> {
    let mut client = client(command, 1);
    let mut server = Server::new(options);
    // Version and KEXINIT each way; the client's ECDH_INIT.
    client.receive(&server.take())?;
    let packets = server.packets(&client.take_output());
    assert_eq!(packets.len(), 2, "KEXINIT and KEX_ECDH_INIT");
    assert_eq!(packets[1][0], KEX_ECDH_INIT);
    let (out, into) = server.reply(&packets[0], &packets[1]);
    server.newkeys_out(out);
    client.receive(&server.take())?;
    assert_eq!(client.host_key(), Some(PublicKey::Ed25519(Ours::ed25519_public(&HOST_SEED))));
    assert!(client.take_output().is_empty(), "nothing sent before the host key is trusted");
    client.trust_host_key()?;
    let bytes = client.take_output();
    // NEWKEYS in the old keys, then SERVICE_REQUEST in the new.
    let packets = server.packets(&bytes[..0]);
    assert!(packets.is_empty());
    server.input.extend_from_slice(&bytes);
    let (newkeys, used) = server.receive.open(&server.input).unwrap().unwrap();
    assert_eq!(newkeys, [NEWKEYS]);
    server.input.drain(..used);
    server.newkeys_in(into);
    let packets = server.packets(&[]);
    assert_eq!(packets.len(), 1);
    assert_eq!(&packets[0][..], &[&[SERVICE_REQUEST][..], &[0, 0, 0, 12], b"ssh-userauth"].concat()[..]);
    let mut accept = alloc::vec![SERVICE_ACCEPT];
    wire::string(&mut accept, b"ssh-userauth");
    server.packet(&accept);
    client.receive(&server.take())?;
    let packets = server.packets(&client.take_output());
    assert_eq!(packets.len(), 1);
    check_auth(&server.session_id, &packets[0]);
    Ok((client, server))
}

/// The request as sshd checks it (RFC 4252 7): the fields, and the
/// signature on the session id and them.
fn check_auth(session_id: &[u8; 32], request: &[u8]) {
    let mut r = Reader::new(request);
    assert_eq!(r.byte().unwrap(), USERAUTH_REQUEST);
    assert_eq!(r.string().unwrap(), b"taaj");
    assert_eq!(r.string().unwrap(), b"ssh-connection");
    assert_eq!(r.string().unwrap(), b"publickey");
    assert!(r.boolean().unwrap());
    assert_eq!(r.string().unwrap(), b"ssh-ed25519");
    let public = keys::from_blob(r.string().unwrap()).unwrap();
    let signed_part = request.len() - r.rest().len();
    let mut r = Reader::new(&request[signed_part..]);
    let mut s = Reader::new(r.string().unwrap());
    assert_eq!(s.string().unwrap(), b"ssh-ed25519");
    let signature: [u8; 64] = s.fixed().unwrap();
    let mut signed = Vec::new();
    wire::string(&mut signed, session_id);
    signed.extend_from_slice(&request[..signed_part]);
    Ours::ed25519_verify(&public, &signed, &signature).expect("the request's signature");
}

fn channel_message(kind: u8, fields: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut out = alloc::vec![kind];
    fields(&mut out);
    out
}

/// After authentication: success, the channel opened with `window` and
/// `max`, and the exec request checked.
fn open(client: &mut Client<Ours>, server: &mut Server, window: u32, max: u32) {
    server.packet(&[USERAUTH_SUCCESS]);
    client.receive(&server.take()).unwrap();
    let packets = server.packets(&client.take_output());
    let mut r = Reader::new(&packets[0]);
    assert_eq!(r.byte().unwrap(), CHANNEL_OPEN);
    assert_eq!(r.string().unwrap(), b"session");
    assert_eq!((r.u32().unwrap(), r.u32().unwrap(), r.u32().unwrap()), (0, WINDOW, MAX_DATA));
    server.packet(&channel_message(CHANNEL_OPEN_CONFIRMATION, |m| {
        for value in [0, 9, window, max] {
            wire::u32(m, value);
        }
    }));
    client.receive(&server.take()).unwrap();
    let packets = server.packets(&client.take_output());
    let mut r = Reader::new(&packets[0]);
    assert_eq!(r.byte().unwrap(), CHANNEL_REQUEST);
    assert_eq!(r.u32().unwrap(), 9);
    assert_eq!(r.string().unwrap(), b"exec");
    assert!(r.boolean().unwrap());
    assert_eq!(r.string().unwrap(), b"echo hello");
    server.packet(&channel_message(CHANNEL_SUCCESS, |m| wire::u32(m, 0)));
}

fn data(kind: u8, bytes: &[u8]) -> Vec<u8> {
    channel_message(kind, |m| {
        wire::u32(m, 0);
        if kind == CHANNEL_EXTENDED_DATA {
            wire::u32(m, 1);
        }
        wire::string(m, bytes);
    })
}

#[test]
fn a_command_runs_with_every_method_and_cipher() {
    for methods in ["mlkem768x25519-sha256", "curve25519-sha256", "curve25519-sha256@libssh.org"] {
        for ciphers in ["chacha20-poly1305@openssh.com", "aes256-gcm@openssh.com"] {
            for strict in [true, false] {
                let options = Options { methods, ciphers, strict, ..Options::default() };
                let (mut client, mut server) = connect(options, "echo hello").unwrap_or_else(|e| panic!("{methods} {ciphers}: {e:?}"));
                let n = client.negotiated().unwrap();
                assert_eq!((n.method == Method::MlKem768X25519, n.out.name(), n.strict), (methods.starts_with("mlkem"), ciphers, strict));
                open(&mut client, &mut server, 1 << 20, 1 << 15);
                server.packet(&data(CHANNEL_DATA, b"hello\n"));
                server.packet(&data(CHANNEL_EXTENDED_DATA, b"to stderr"));
                server.packet(&channel_message(CHANNEL_REQUEST, |m| {
                    wire::u32(m, 0);
                    wire::string(m, b"exit-status");
                    wire::boolean(m, false);
                    wire::u32(m, 3);
                }));
                server.packet(&channel_message(CHANNEL_EOF, |m| wire::u32(m, 0)));
                server.packet(&channel_message(CHANNEL_CLOSE, |m| wire::u32(m, 0)));
                client.close_input();
                client.receive(&server.take()).unwrap();
                assert!(client.is_finished());
                assert_eq!(client.take_stdout(), b"hello\n");
                assert_eq!(client.take_stderr(), b"to stderr");
                assert_eq!(client.exit(), Some(&Exit::Status(3)));
                let packets = server.packets(&client.take_output());
                let kinds: Vec<u8> = packets.iter().map(|p| p[0]).collect();
                assert_eq!(kinds, [CHANNEL_EOF, CHANNEL_CLOSE]);
            }
        }
    }
}

#[test]
fn input_waits_for_the_servers_window() {
    let (mut client, mut server) = connect(Options::default(), "echo hello").unwrap();
    client.write(&[b'x'; 25]);
    assert_eq!(client.pending_input(), 25, "nothing goes before the server's window");
    client.close_input();
    open(&mut client, &mut server, 10, 4);
    client.receive(&server.take()).unwrap();
    let packets = server.packets(&client.take_output());
    let sizes: Vec<usize> = packets.iter().map(|p| Reader::new(&p[5..]).string().unwrap().len()).collect();
    assert_eq!(sizes, [4, 4, 2], "no more than the window, no piece over the largest");
    server.packet(&channel_message(CHANNEL_WINDOW_ADJUST, |m| {
        wire::u32(m, 0);
        wire::u32(m, 100);
    }));
    client.receive(&server.take()).unwrap();
    let packets = server.packets(&client.take_output());
    let kinds: Vec<u8> = packets.iter().map(|p| p[0]).collect();
    assert_eq!(kinds, [CHANNEL_DATA, CHANNEL_DATA, CHANNEL_DATA, CHANNEL_DATA, CHANNEL_EOF], "the other 15, 4 at most at a time");
    // A window past 2^32 - 1 is the server's mistake.
    server.packet(&channel_message(CHANNEL_WINDOW_ADJUST, |m| {
        wire::u32(m, 0);
        wire::u32(m, u32::MAX);
    }));
    assert_eq!(client.receive(&server.take()), Err(Error::Window));
}

#[test]
fn output_is_held_to_our_window() {
    let (mut client, mut server) = connect(Options::default(), "echo hello").unwrap();
    open(&mut client, &mut server, 1 << 20, 1 << 15);
    client.receive(&server.take()).unwrap();
    let piece = [7u8; MAX_DATA as usize];
    for _ in 0..WINDOW / MAX_DATA {
        server.packet(&data(CHANNEL_DATA, &piece));
    }
    client.receive(&server.take()).unwrap();
    assert!(client.take_output().is_empty(), "no room given back before the output is taken");
    // Taken: the room comes back.
    assert_eq!(client.take_stdout().len(), WINDOW as usize);
    let packets = server.packets(&client.take_output());
    let mut r = Reader::new(&packets[0]);
    assert_eq!((r.byte().unwrap(), r.u32().unwrap(), r.u32().unwrap()), (CHANNEL_WINDOW_ADJUST, 9, WINDOW));
    for _ in 0..WINDOW / MAX_DATA {
        server.packet(&data(CHANNEL_DATA, &piece));
    }
    server.packet(&data(CHANNEL_EXTENDED_DATA, b"!"));
    assert_eq!(client.receive(&server.take()), Err(Error::Window));
}

#[test]
fn a_piece_larger_than_we_take_is_refused() {
    let (mut client, mut server) = connect(Options::default(), "echo hello").unwrap();
    open(&mut client, &mut server, 1 << 20, 1 << 15);
    server.packet(&data(CHANNEL_DATA, &[0; MAX_DATA as usize + 1]));
    assert_eq!(client.receive(&server.take()), Err(Error::Window));
}

#[test]
fn refusals_end_it() {
    let (mut client, mut server) = connect(Options::default(), "echo hello").unwrap();
    server.packet(&channel_message(USERAUTH_FAILURE, |m| {
        wire::string(m, b"publickey,password");
        wire::boolean(m, false);
    }));
    assert_eq!(client.receive(&server.take()), Err(Error::Refused(String::from("publickey,password"))));
    // Told why, and the same error for anything more.
    let packets = server.packets(&client.take_output());
    assert_eq!(packets[0][0], DISCONNECT);
    assert_eq!(client.receive(b"more"), Err(Error::Refused(String::from("publickey,password"))));

    let (mut client, mut server) = connect(Options::default(), "echo hello").unwrap();
    server.packet(&[USERAUTH_SUCCESS]);
    server.packet(&channel_message(CHANNEL_OPEN_FAILURE, |m| {
        wire::u32(m, 0);
        wire::u32(m, 1);
        wire::string(m, b"prohibited");
        wire::string(m, b"");
    }));
    assert_eq!(client.receive(&server.take()), Err(Error::ChannelRefused { reason: 1, text: String::from("prohibited") }));

    let (mut client, mut server) = connect(Options::default(), "echo hello").unwrap();
    open(&mut client, &mut server, 100, 100);
    // CHANNEL_SUCCESS taken back, unsent.
    server.output.clear();
    server.send.sequence -= 1;
    server.packet(&channel_message(CHANNEL_FAILURE, |m| wire::u32(m, 0)));
    assert_eq!(client.receive(&server.take()), Err(Error::ExecRefused));

    let (mut client, mut server) = connect(Options::default(), "echo hello").unwrap();
    server.packet(&channel_message(DISCONNECT, |m| {
        wire::u32(m, 2);
        wire::string(m, b"go away");
        wire::string(m, b"");
    }));
    assert_eq!(client.receive(&server.take()), Err(Error::Disconnected { reason: 2, text: String::from("go away") }));
    assert!(client.take_output().is_empty(), "no DISCONNECT back for the server's own");
}

#[test]
fn a_bad_host_signature_is_refused() {
    let error = connect(Options { bad_signature: true, ..Options::default() }, "echo hello").err();
    assert_eq!(error, Some(Error::BadSignature));
}

/// The first exchange, the server's hybrid share changed by `change` -
/// on the way, or (`signed`) before the server hashed and signed it:
/// the client's error, and the reason of the DISCONNECT it sent back.
fn a_changed_reply(change: fn(&mut Vec<u8>), signed: bool) -> (Error, u32) {
    let mut client = client("x", 1);
    let mut server = Server::new(Options { change_share: Some(change), change_signed: signed, ..Options::default() });
    client.receive(&server.take()).unwrap();
    let packets = server.packets(&client.take_output());
    server.reply(&packets[0], &packets[1]);
    let error = client.receive(&server.take()).expect_err("the reply refused");
    assert_eq!(client.host_key(), None, "no host key to trust");
    let packets = server.packets(&client.take_output());
    assert_eq!(packets.len(), 1, "DISCONNECT alone");
    assert_eq!(packets[0][0], DISCONNECT);
    assert_eq!(client.receive(b"more"), Err(error.clone()));
    (error, Reader::new(&packets[0][1..]).u32().unwrap())
}

/// ssh-pq-tests-1: an S_REPLY of mlkem768x25519-sha256 that is not
/// one (a byte short, a byte long, empty, an X25519 key of zero or of a
/// low-order point) ends the exchange, the server told why.
#[test]
fn a_hybrid_reply_that_is_not_one_is_refused() {
    let changes: [fn(&mut Vec<u8>); 5] = [
        |share| {
            share.pop();
        },
        |share| share.push(0),
        |share| share.clear(),
        |share| {
            let at = share.len() - 32;
            share[at..].fill(0);
        },
        |share| {
            let at = share.len() - 32;
            share[at..].fill(0);
            share[at] = 1;
        },
    ];
    for (at, change) in changes.into_iter().enumerate() {
        for signed in [false, true] {
            assert_eq!(a_changed_reply(change, signed), (Error::BadShare, KEY_EXCHANGE_FAILED), "change {at}, signed {signed}");
        }
    }
}

/// A changed ML-KEM ciphertext: the client's implicit rejection makes
/// another K, never an error, so the host key's signature is not on
/// the client's H. On the way, H differs in the share too; changed
/// before signing, the share in H is the client's and K alone differs.
#[test]
fn a_changed_ciphertext_is_refused() {
    let changes: [fn(&mut Vec<u8>); 2] = [|share| share[0] ^= 1, |share| share[CT / 2] ^= 0x80];
    for change in changes {
        for signed in [false, true] {
            assert_eq!(a_changed_reply(change, signed), (Error::BadSignature, KEY_EXCHANGE_FAILED), "signed {signed}");
        }
    }
}

#[test]
fn a_host_key_of_another_type_than_agreed_is_refused() {
    // ssh-ecdsa-1: the agreed type is ssh-ed25519 (all the server
    // offered); an ECDSA key, though well signed, is not what was agreed
    // (RFC 4253 7.1).
    let error = connect(Options { other_host_key_type: true, ..Options::default() }, "echo hello").err();
    assert_eq!(error, Some(Error::BadHostKey));
}

#[test]
fn strict_kex_refuses_a_stray_and_resets_the_numbers() {
    // A stray IGNORE before KEXINIT: taken from a server that is not
    // strict, refused from one that is.
    assert!(connect(Options { stray: true, strict: false, ..Options::default() }, "x").is_ok());
    assert_eq!(connect(Options { stray: true, strict: true, ..Options::default() }, "x").err(), Some(Error::Unexpected(IGNORE)));
    // Out of step on the reset: the client's numbers no longer match.
    for strict in [true, false] {
        let result = std::panic::catch_unwind(|| connect(Options { strict, wrong_reset: true, ..Options::default() }, "x"));
        assert!(matches!(result, Err(_) | Ok(Err(Error::Forged)) | Ok(Err(Error::Malformed))), "strict {strict}");
    }
}

#[test]
fn rekeying_unknown_and_out_of_place_messages() {
    let (mut client, mut server) = connect(Options::default(), "echo hello").unwrap();
    open(&mut client, &mut server, 100, 100);
    client.receive(&server.take()).unwrap();
    // An unknown number: UNIMPLEMENTED with its sequence number.
    let sequence = server.send.sequence;
    server.packet(&[200, 1, 2, 3]);
    client.receive(&server.take()).unwrap();
    let packets = server.packets(&client.take_output());
    let mut r = Reader::new(&packets[0]);
    assert_eq!((r.byte().unwrap(), r.u32().unwrap()), (UNIMPLEMENTED, sequence));
    // A global request wanting a reply is refused.
    server.packet(&channel_message(GLOBAL_REQUEST, |m| {
        wire::string(m, b"keepalive@openssh.com");
        wire::boolean(m, true);
    }));
    client.receive(&server.take()).unwrap();
    assert_eq!(server.packets(&client.take_output())[0], [REQUEST_FAILURE]);
    // A channel request it does not know, wanting a reply: CHANNEL_FAILURE.
    server.packet(&channel_message(CHANNEL_REQUEST, |m| {
        wire::u32(m, 0);
        wire::string(m, b"keepalive@openssh.com");
        wire::boolean(m, true);
    }));
    client.receive(&server.take()).unwrap();
    assert_eq!(server.packets(&client.take_output())[0][0], CHANNEL_FAILURE);
    // Another channel than ours.
    let (mut other, mut other_server) = connect(Options::default(), "echo hello").unwrap();
    open(&mut other, &mut other_server, 100, 100);
    other_server.packet(&channel_message(CHANNEL_EOF, |m| wire::u32(m, 1)));
    assert_eq!(other.receive(&other_server.take()), Err(Error::Malformed));
    // A KEXINIT now: a new exchange begins - our KEXINIT and share.
    server.rekey();
    client.receive(&server.take()).unwrap();
    let packets = server.packets(&client.take_output());
    assert_eq!((packets.len(), packets[0][0], packets[1][0]), (2, KEXINIT, KEX_ECDH_INIT));
}

/// A later exchange the server begins, to its reply: our KEXINIT and
/// share come back, nothing else.
fn rekey_begun(client: &mut Client<Ours>, server: &mut Server) -> (Keys, Keys) {
    server.rekey();
    client.receive(&server.take()).unwrap();
    let packets = server.packets(&client.take_output());
    let kinds: Vec<u8> = packets.iter().map(|p| p[0]).collect();
    assert_eq!(kinds, [KEXINIT, KEX_ECDH_INIT]);
    assert_ne!(packets[0], server.client_init, "a new KEXINIT, its own cookie");
    server.reply(&packets[0], &packets[1])
}

/// The reply taken: the client's NEWKEYS in the old keys, then what it
/// sent after, opened in the new.
fn rekey_finished(client: &mut Client<Ours>, server: &mut Server, keys: (Keys, Keys)) -> Vec<Vec<u8>> {
    let (out, into) = keys;
    server.newkeys_out(out);
    client.receive(&server.take()).unwrap();
    server.input.extend_from_slice(&client.take_output());
    let (newkeys, used) = server.receive.open(&server.input).unwrap().unwrap();
    assert_eq!(newkeys, [NEWKEYS]);
    server.input.drain(..used);
    server.newkeys_in(into);
    server.packets(&[])
}

#[test]
fn a_new_exchange_when_the_server_asks_with_every_method_and_cipher() {
    for methods in ["mlkem768x25519-sha256", "curve25519-sha256"] {
        for ciphers in ["chacha20-poly1305@openssh.com", "aes256-gcm@openssh.com"] {
            for strict in [true, false] {
                let options = Options { methods, ciphers, strict, ..Options::default() };
                let (mut client, mut server) = connect(options, "echo hello").unwrap();
                open(&mut client, &mut server, 1 << 20, 1 << 15);
                server.packet(&data(CHANNEL_DATA, b"before "));
                client.receive(&server.take()).unwrap();
                for round in 0..2 {
                    let keys = rekey_begun(&mut client, &mut server);
                    // Typed in the middle: held until our NEWKEYS.
                    client.write(b"typed");
                    if round == 1 {
                        client.close_input();
                    }
                    assert!(client.take_output().is_empty(), "nothing but the exchange before NEWKEYS");
                    let after = rekey_finished(&mut client, &mut server, keys);
                    let kinds: Vec<u8> = after.iter().map(|p| p[0]).collect();
                    assert_eq!(kinds, if round == 1 { &[CHANNEL_DATA, CHANNEL_EOF][..] } else { &[CHANNEL_DATA][..] }, "{methods} {ciphers} {strict}");
                    assert!(after[0].ends_with(b"typed"));
                    server.packet(&data(CHANNEL_DATA, b"after "));
                    client.receive(&server.take()).unwrap();
                    assert_eq!(client.rekeys(), round + 1);
                }
                assert_eq!(client.take_stdout(), b"before after after ");
                assert!(client.is_running());
                assert_eq!(client.negotiated().unwrap().strict, strict, "strict from the first exchange");
            }
        }
    }
}

#[test]
fn a_new_exchange_signed_by_another_host_key_ends_it() {
    let (mut client, mut server) = session();
    server.host_seed = [0x12; 32];
    let _keys = rekey_begun(&mut client, &mut server);
    assert_eq!(client.receive(&server.take()), Err(Error::HostKeyChanged));
    let packets = server.packets(&client.take_output());
    let kinds: Vec<u8> = packets.iter().map(|p| p[0]).collect();
    assert_eq!(kinds, [DISCONNECT], "told why, in the old keys - no NEWKEYS");
}

#[test]
fn nothing_but_the_exchange_from_the_server_in_the_middle_of_one() {
    let (mut client, mut server) = session();
    server.rekey();
    client.receive(&server.take()).unwrap();
    let _ = server.packets(&client.take_output());
    // Data where the reply should be.
    server.packet(&data(CHANNEL_DATA, b"too soon"));
    assert_eq!(client.receive(&server.take()), Err(Error::Unexpected(CHANNEL_DATA)));
    let (mut client, mut server) = session();
    server.rekey();
    client.receive(&server.take()).unwrap();
    let _ = server.packets(&client.take_output());
    server.rekey();
    assert_eq!(client.receive(&server.take()), Err(Error::Unexpected(KEXINIT)));
}

#[test]
fn version_lines() {
    let mut options = Options { preamble: "Welcome\r\nto the test\r\n", ..Options::default() };
    assert!(connect(options.clone(), "x").is_ok());
    options.preamble = "SSH-1.5-old\r\n";
    assert_eq!(connect(options.clone(), "x").err(), Some(Error::Version));
    let long = "x".repeat(300);
    let mut c = client("x", 1);
    assert_eq!(c.receive(long.as_bytes()), Err(Error::Version));
    let mut c = client("x", 1);
    assert_eq!(c.receive(&b"hi\n".repeat(LINES_BEFORE_MAX + 1)), Err(Error::Version));
    // A byte at a time is the same as all at once.
    let mut c = client("x", 1);
    let server = Server::new(Options::default());
    for byte in &server.output {
        c.receive(&[*byte]).unwrap();
    }
    assert_eq!(c.server_version(), SERVER_VERSION);
    let mut s = Server::new(Options::default());
    assert_eq!(s.packets(&c.take_output()).len(), 2, "KEXINIT and KEX_ECDH_INIT");
}

/// A connection with the command running, its output not yet sent.
fn session() -> (Client<Ours>, Server) {
    let (mut client, mut server) = connect(Options::default(), "echo hello").unwrap();
    open(&mut client, &mut server, 1000, 100);
    client.receive(&server.take()).unwrap();
    let _ = server.packets(&client.take_output());
    (client, server)
}

/// A small, seeded generator for the made-up packets.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn rounds() -> u64 {
    std::env::var("SSH_FUZZ_ROUNDS").ok().and_then(|v| v.parse().ok()).unwrap_or(300)
}

/// The server's bytes to a whole session, changed at random - a bit
/// flipped, a byte put in or taken out, the stream cut - and given in
/// pieces of random sizes: the client ends with an error or goes on,
/// never panics, and once it has failed it stays failed.
#[test]
fn changed_streams_end_with_an_error_never_a_panic() {
    // The server's side of a session: its beginning in the clear, and a
    // tail sealed with the keys every `session()` comes to (the same
    // random seeds, so the same keys).
    let recorded = Server::new(Options::default()).take();
    let (_, mut server) = session();
    server.packet(&data(CHANNEL_DATA, b"hello\n"));
    server.packet(&channel_message(CHANNEL_CLOSE, |m| wire::u32(m, 0)));
    let tail = server.take();
    let mut rng = Rng(0x5EED);
    for round in 0..rounds() {
        // The plain beginning (version, KEXINIT) and an encrypted tail.
        let mut stream = if round % 2 == 0 { recorded.clone() } else { tail.clone() };
        for _ in 0..1 + rng.below(3) {
            match rng.below(4) {
                0 if !stream.is_empty() => {
                    let at = rng.below(stream.len());
                    stream[at] ^= 1 << rng.below(8);
                }
                1 => {
                    let at = rng.below(stream.len() + 1);
                    stream.insert(at, rng.next() as u8);
                }
                2 if !stream.is_empty() => {
                    let at = rng.below(stream.len());
                    stream.remove(at);
                }
                _ => {
                    let at = rng.below(stream.len() + 1);
                    stream.truncate(at);
                }
            }
        }
        let mut c = if round % 2 == 0 { client_for_fuzz(round) } else { session().0 };
        let mut failed = false;
        let mut at = 0;
        while at < stream.len() {
            let n = 1 + rng.below(64);
            let piece = &stream[at..(at + n).min(stream.len())];
            at += n;
            let result = c.receive(piece);
            if failed {
                assert!(result.is_err(), "round {round}: an error does not go away");
            }
            failed |= result.is_err();
        }
    }
    // Made-up messages, well sealed, of every number and random fields,
    // at each stage of the connection.
    for round in 0..rounds() {
        let (mut c, mut s) = if round % 2 == 0 { connect(Options::default(), "echo hello").unwrap() } else { session() };
        for _ in 0..8 {
            let mut payload = alloc::vec![rng.below(256) as u8];
            for _ in 0..rng.below(40) {
                payload.push(match rng.below(3) {
                    0 => 0,
                    1 => 0xff,
                    _ => rng.next() as u8,
                });
            }
            s.packet(&payload);
        }
        let _ = c.receive(&s.take());
        let _ = c.take_stdout();
    }
}

fn client_for_fuzz(round: u64) -> Client<Ours> {
    client("echo hello", round as u8)
}

#[test]
fn keys_are_read_as_ssh_keygen_wrote_them() {
    let text = include_str!("../tests/id_ed25519");
    let public = include_str!("../tests/id_ed25519.pub");
    let identity = keys::private_key::<Ours>(text).unwrap();
    assert_eq!(identity.comment, "ssh-1 test key");
    assert!(public.starts_with(&keys::public_line(&identity.public)), "{public}");
    assert_eq!(keys::private_key::<Ours>(include_str!("../tests/id_ed25519_passphrase")).err(), Some(KeyError::Encrypted));
    assert_eq!(keys::private_key::<Ours>("hello").err(), Some(KeyError::NotAKey));
    // A bit changed anywhere in the base64: refused or still the same key
    // (a change in the padding's high bits, say), never a panic.
    let inner: Vec<&str> = text.lines().collect();
    for line in 1..inner.len() - 1 {
        for column in 0..inner[line].len() {
            let mut lines: Vec<String> = inner.iter().map(|l| String::from(*l)).collect();
            let mut bytes = lines[line].clone().into_bytes();
            bytes[column] = if bytes[column] == b'A' { b'B' } else { b'A' };
            lines[line] = String::from_utf8(bytes).unwrap();
            if let Ok(changed) = keys::private_key::<Ours>(&lines.join("\n")) {
                assert_eq!(changed.public, identity.public);
            }
        }
    }
}

#[test]
fn every_error_says_what_it_is() {
    let errors = [
        Error::Malformed,
        Error::Forged,
        Error::Version,
        Error::NoCommon("cipher"),
        Error::BadShare,
        Error::BadHostKey,
        Error::BadSignature,
        Error::Unexpected(7),
        Error::Disconnected { reason: 2, text: String::from("bye") },
        Error::Unimplemented,
        Error::Refused(String::from("publickey")),
        Error::ChannelRefused { reason: 1, text: String::from("no") },
        Error::ExecRefused,
        Error::Window,
        Error::HostKeyChanged,
        Error::Ended,
        Error::KeyFailed,
    ];
    let said: std::collections::HashSet<String> = errors.iter().map(Error::describe).collect();
    assert_eq!(said.len(), errors.len());
    for error in [KeyError::NotAKey, KeyError::Encrypted, KeyError::NotEd25519, KeyError::OtherType, KeyError::Damaged] {
        assert!(!error.describe().is_empty());
    }
    // ssh-keygen -l's form: SHA256: and 43 base64 characters.
    let fingerprint = keys::fingerprint(&[7; 32]);
    assert!(fingerprint.starts_with("SHA256:") && fingerprint.len() == 7 + 43, "{fingerprint}");
    assert!(format!("{:?}", identity()).contains("public"));
    assert!(!format!("{:?}", identity()).contains("seed"), "the seed is not shown");
}

#[test]
fn a_signal_and_a_banner() {
    let (mut client, mut server) = connect(Options::default(), "echo hello").unwrap();
    server.packet(&channel_message(USERAUTH_BANNER, |m| {
        wire::string(m, b"Authorized use only\n");
        wire::string(m, b"");
    }));
    client.receive(&server.take()).unwrap();
    assert_eq!(client.take_banner(), "Authorized use only\n");
    open(&mut client, &mut server, 100, 100);
    server.packet(&channel_message(CHANNEL_REQUEST, |m| {
        wire::u32(m, 0);
        wire::string(m, b"exit-signal");
        wire::boolean(m, false);
        wire::string(m, b"TERM");
        wire::boolean(m, false);
        wire::string(m, b"");
        wire::string(m, b"");
    }));
    server.packet(&channel_message(CHANNEL_CLOSE, |m| wire::u32(m, 0)));
    client.receive(&server.take()).unwrap();
    assert_eq!(client.exit(), Some(&Exit::Signal(String::from("TERM"))));
    assert!(client.is_finished() && client.error().is_none());
    // Ending it ourselves: DISCONNECT, and Ended after.
    client.disconnect(BY_APPLICATION, "done");
    assert_eq!(server.packets(&client.take_output()).last().unwrap()[0], DISCONNECT);
    assert_eq!(client.receive(&[]), Err(Error::Ended));
    assert_eq!(client.trust_host_key(), Err(Error::Ended));
}
