//! SSH's readers of what a server sends (ssh/, ssh-1): the client from
//! its first byte (version lines, the packets in the clear, KEXINIT),
//! a sealed packet's reader under each cipher, and the files it reads -
//! a private key, known_hosts.
#![no_main]
use crypto::Suite;
fuzz::fuzz_target!(|data: &[u8]| {
    let identity = ssh::keys::Identity { seed: [1; 32], public: crypto::Ours::ed25519_public(&[1; 32]), comment: String::new() };
    let config = ssh::Config { user: String::from("taaj"), command: String::from("true"), identity, random: [2; 32] };
    let mut client = ssh::Client::<crypto::Ours>::new(config);
    for piece in data.chunks(97) {
        if client.receive(piece).is_err() {
            break;
        }
    }
    let _ = ssh::kex::negotiate(data);
    for keys in [ssh::packet::Keys::chacha(&[3; 64]), ssh::packet::Keys::Gcm { key: [4; 32], iv: [5; 12] }] {
        let mut direction = ssh::packet::Direction::<crypto::Ours>::default();
        direction.keys = keys;
        let _ = direction.open(data);
    }
    if let Ok(text) = core::str::from_utf8(data) {
        let _ = ssh::keys::private_key::<crypto::Ours>(text);
        let _ = ssh::keys::known(text, "10.0.2.2", 2222, &[6; 32]);
    }
});
