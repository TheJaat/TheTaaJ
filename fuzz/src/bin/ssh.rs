//! SSH's readers of what a server sends (ssh/, ssh-1): the client from
//! its first byte (version lines, the packets in the clear, KEXINIT),
//! a sealed packet's reader under each cipher, and the files it reads -
//! a private key, known_hosts; and (ssh-ecdsa-1) the key and signature
//! blobs of both types, and a P-256 key file. And of what a client sends (sshd-1),
//! which anyone may send before logging in: the server from its first
//! byte, and after a good version line - the client's KEXINIT and its
//! share of the exchange (an ML-KEM key of its choosing).
#![no_main]
use crypto::Suite;
fuzz::fuzz_target!(|data: &[u8]| {
    let identity = ssh::keys::Identity { seed: [1; 32], public: crypto::Ours::ed25519_public(&[1; 32]), comment: String::new() };
    let config = ssh::Config { user: String::from("taaj"), command: String::from("true"), identity: identity.into(), random: [2; 32], host_keys: String::from(ssh::kex::HOST_KEYS) };
    let mut client = ssh::Client::<crypto::Ours>::new(config);
    for piece in data.chunks(97) {
        if client.receive(piece).is_err() {
            break;
        }
    }
    let _ = ssh::kex::negotiate(data);
    let _ = ssh::kex::negotiate_server(data, ssh::kex::HOST_KEYS);
    // A key blob, and a signature blob read against each type of key.
    let _ = ssh::keys::PublicKey::from_blob(data);
    let _ = ssh::keys::PublicKey::from_raw(data);
    for key in [ssh::keys::PublicKey::Ed25519([6; 32]), ssh::keys::PublicKey::P256([4; 65])] {
        if let Some(raw) = key.read_signature(data) {
            assert_eq!(key.read_signature(&key.signature_blob(&raw)), Some(raw), "what reads, written again, reads the same");
        }
    }
    for start in [&b""[..], b"SSH-2.0-fuzz\r\n"] {
        let host = ssh::keys::Identity { seed: [7; 32], public: crypto::Ours::ed25519_public(&[7; 32]), comment: String::new() };
        let p256 = ssh::keys::P256Identity::new([9; 32], String::new()).expect("in range");
        let mut server = ssh::Server::<crypto::Ours>::new(ssh::ServerConfig { hosts: vec![host.into(), p256.into()], random: [8; 32] });
        let _ = server.receive(start);
        for piece in data.chunks(89) {
            if server.receive(piece).is_err() || server.question().is_some() {
                break;
            }
        }
    }
    for keys in [ssh::packet::Keys::chacha(&[3; 64]), ssh::packet::Keys::Gcm { key: [4; 32], iv: [5; 12] }] {
        let mut direction = ssh::packet::Direction::<crypto::Ours>::default();
        direction.keys = keys;
        let _ = direction.open(data);
    }
    if let Ok(text) = core::str::from_utf8(data) {
        let _ = ssh::keys::any_private_key::<crypto::Ours>(text);
        let _ = ssh::keys::known(text, "10.0.2.2", 2222, &ssh::keys::PublicKey::Ed25519([6; 32]));
    }
});
