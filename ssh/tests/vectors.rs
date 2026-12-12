//! Known answers made by tests/make-vectors.py from the documents with
//! Python's `cryptography`, no code shared with this crate: curve25519-
//! sha256's shares, K and the exchange hash H (RFC 8731, RFC 4253 8), the
//! host key's signature on H, the six keys (7.2, past one hash's length),
//! a chacha20-poly1305@openssh.com packet and two aes256-gcm@openssh.com
//! ones - in both suites.

use std::collections::HashMap;

use crypto::{Ours, Suite};
use ssh::kex::{self, Ephemeral, Method};
use ssh::keys;
use ssh::packet::{Direction, Keys};

fn vectors() -> HashMap<String, Vec<u8>> {
    include_str!("vectors.txt")
        .lines()
        .map(|line| {
            let (name, hex) = line.split_once(' ').unwrap();
            let bytes = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect();
            (name.to_string(), bytes)
        })
        .collect()
}

fn array<const N: usize>(bytes: &[u8]) -> [u8; N] {
    bytes[..N].try_into().unwrap()
}

fn curve25519<S: Suite>() {
    let v = vectors();
    let ephemeral = Ephemeral::new::<S>(Method::Curve25519, array(&v["client_secret"]), &[0; 64]);
    assert_eq!(ephemeral.share(), v["q_c"], "{}", S::NAME);
    let k = ephemeral.shared::<S>(&v["q_s"]).unwrap();
    assert_eq!(k, v["k"], "{}: K as an mpint", S::NAME);
    let h = kex::exchange_hash::<S>(&v["client_version"], &v["server_version"], &v["client_init"], &v["server_init"], &v["host_blob"], &v["q_c"], &v["q_s"], &k);
    assert_eq!(h.to_vec(), v["h"], "{}: H", S::NAME);
    let host = keys::from_blob(&v["host_blob"]).unwrap();
    let signature = &v["signature"];
    assert_eq!(&signature[..19], b"\0\0\0\x0bssh-ed25519\0\0\0\x40");
    S::ed25519_verify(&host, &h, &array(&signature[19..])).unwrap();
    for letter in *b"ABCDEF" {
        for length in [12, 32, 64, 100] {
            let mut key = vec![0u8; length];
            kex::derive::<S>(&k, &h, letter, &h, &mut key);
            assert_eq!(key[..], v[&format!("key_{}", letter as char)][..length], "{}: key {}, {length} bytes", S::NAME, letter as char);
        }
    }
    // A later exchange's keys: the session id is the first H.
    let mut later = [0u8; 64];
    kex::derive::<S>(&k, &h, b'C', &array(&v["earlier_session_id"]), &mut later);
    assert_eq!(later.to_vec(), v["key_C_later"], "{}: the session id, not H", S::NAME);
    // Zero from X25519 (a point of small order) is refused.
    assert_eq!(ephemeral.shared::<S>(&[0; 32]), Err(ssh::Error::BadShare));
    assert_eq!(ephemeral.shared::<S>(&[9; 31]), Err(ssh::Error::BadShare));
}

fn packets<S: Suite>() {
    let v = vectors();
    let mut chacha = Direction::<S>::default();
    chacha.keys = Keys::chacha(&array(&v["key_C"]));
    chacha.sequence = u32::from_be_bytes(array(&v["chacha_sequence"]));
    let wire = &v["chacha_packet"];
    assert_eq!(chacha.open(wire), Ok(Some((v["chacha_payload"].clone(), wire.len()))), "{}: ChaCha20-Poly1305", S::NAME);

    let mut gcm = Direction::<S>::default();
    gcm.keys = Keys::Gcm { key: array(&v["key_D"]), iv: array(&v["key_B"]) };
    let wire = &v["gcm_packets"];
    let (first, used) = gcm.open(wire).unwrap().unwrap();
    assert_eq!(first, v["gcm_payload_0"], "{}: AES-256-GCM", S::NAME);
    assert_eq!(gcm.open(&wire[used..]), Ok(Some((v["gcm_payload_1"].clone(), wire.len() - used))), "{}: the IV counted on", S::NAME);
}

#[test]
fn curve25519_sha256() {
    curve25519::<Ours>();
    #[cfg(feature = "audited")]
    curve25519::<crypto::Audited>();
}

#[test]
fn ciphers() {
    packets::<Ours>();
    #[cfg(feature = "audited")]
    packets::<crypto::Audited>();
}
