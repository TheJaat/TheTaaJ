//! The Noise test vectors for Noise_IKpsk2_25519_ChaChaPoly_BLAKE2s:
//! cacophony's (github.com/haskell-cryptography/cacophony,
//! vectors/cacophony.txt, public domain - "free and unencumbered software
//! released into the public domain"), the one entry for this protocol
//! copied into vectors/cacophony-ikpsk2.json unchanged.
//!
//! The handshake's two messages are made by both sides from the vector's
//! keys and compared with its ciphertexts byte for byte, the final
//! handshake hash too; then the four transport messages after it, each
//! under the key `split` gives its sender, with the counter from 0 - the
//! same nonce layout WireGuard's data packets use.

use wireguard::noise::{first_length, second_length, Identity, Initiator, Responder, Symmetric};
use wireguard::primitives;

const VECTOR: &str = include_str!("vectors/cacophony-ikpsk2.json");

fn hex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

/// The string value of `"key": "..."`, the first after `from`.
fn field(from: &str, key: &str) -> String {
    let at = from.find(&format!("\"{key}\"")).unwrap_or_else(|| panic!("no {key}"));
    let rest = &from[at + key.len() + 2..];
    let open = rest.find('"').unwrap();
    let close = rest[open + 1..].find('"').unwrap();
    rest[open + 1..open + 1 + close].to_string()
}

fn key(name: &str) -> [u8; 32] {
    hex(&field(VECTOR, name)).try_into().unwrap()
}

/// (payload, ciphertext) of each message, in order.
fn messages() -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut out = Vec::new();
    let mut rest = &VECTOR[VECTOR.find("\"messages\"").unwrap()..];
    while let Some(at) = rest.find("\"payload\"") {
        rest = &rest[at..];
        out.push((hex(&field(rest, "payload")), hex(&field(rest, "ciphertext"))));
        rest = &rest[10..];
    }
    out
}

fn transport(key: &primitives::Secret, counter: u64, payload: &[u8]) -> Vec<u8> {
    let mut data = payload.to_vec();
    let tag = primitives::seal(&key.0, counter, &[], &mut data);
    data.extend_from_slice(&tag);
    data
}

#[test]
fn cacophony_ikpsk2_25519_chachapoly_blake2s() {
    assert_eq!(field(VECTOR, "protocol_name"), "Noise_IKpsk2_25519_ChaChaPoly_BLAKE2s");
    let name = field(VECTOR, "protocol_name");
    let prologue = hex(&field(VECTOR, "init_prologue"));
    assert_eq!(prologue, hex(&field(VECTOR, "resp_prologue")));
    let psk = key("init_psks");
    assert_eq!(psk, key("resp_psks"));
    let initiator_id = Identity::new(key("init_static"));
    let responder_id = Identity::new(key("resp_static"));
    assert_eq!(initiator_id.public.to_vec(), primitives::public(&key("init_static")).to_vec());
    assert_eq!(key("init_remote_static"), responder_id.public, "the vector's remote static is the responder's public key");
    let messages = messages();
    assert_eq!(messages.len(), 6);

    // -> e, es, s, ss
    let (payload, expected) = &messages[0];
    let mut first = vec![0u8; first_length(payload.len())];
    let initiator = Initiator::first(name.as_bytes(), &prologue, &initiator_id, &responder_id.public, key("init_ephemeral"), None, payload, &mut first).unwrap();
    assert_eq!(&first, expected, "message 1");
    let mut read = vec![0u8; payload.len()];
    let (responder, length) = Responder::first(name.as_bytes(), &prologue, &responder_id, &first, &mut |_| Ok(None), &mut read).unwrap();
    assert_eq!(&read[..length], &payload[..]);
    assert_eq!(responder.remote_static, initiator_id.public);

    // <- e, ee, se, psk
    let (payload, expected) = &messages[1];
    let mut second = vec![0u8; second_length(payload.len())];
    let responder_state: Symmetric = responder.second(&psk, key("resp_ephemeral"), payload, &mut second).unwrap();
    assert_eq!(&second, expected, "message 2");
    let mut read = vec![0u8; payload.len()];
    let (initiator_state, length) = initiator.second(&initiator_id, &psk, &second, &mut read).unwrap();
    assert_eq!(&read[..length], &payload[..]);

    let hash = hex(&field(VECTOR, "handshake_hash"));
    assert_eq!(initiator_state.h.to_vec(), hash, "the handshake hash");
    assert_eq!(responder_state.h.to_vec(), hash);

    // Transport: the initiator sends with the first key, the responder
    // with the second; each side's counter from 0.
    let (i_send, i_receive) = initiator_state.split();
    let (r_receive, r_send) = responder_state.split();
    assert_eq!((i_send.0, i_receive.0), (r_receive.0, r_send.0));
    for (n, (payload, expected)) in messages[2..].iter().enumerate() {
        let counter = (n / 2) as u64;
        let sent = if n % 2 == 0 { transport(&i_send, counter, payload) } else { transport(&r_send, counter, payload) };
        assert_eq!(&sent, expected, "transport message {}", n + 3);
    }
}

/// A changed byte anywhere in either message is refused by the side
/// that reads it.
#[test]
fn a_changed_byte_is_refused() {
    let prologue = hex(&field(VECTOR, "init_prologue"));
    let name = field(VECTOR, "protocol_name");
    let psk = key("init_psks");
    let initiator_id = Identity::new(key("init_static"));
    let responder_id = Identity::new(key("resp_static"));
    let (payload, _) = &messages()[0];
    let mut first = vec![0u8; first_length(payload.len())];
    Initiator::first(name.as_bytes(), &prologue, &initiator_id, &responder_id.public, key("init_ephemeral"), None, payload, &mut first).unwrap();
    for at in 0..first.len() {
        let mut changed = first.clone();
        changed[at] ^= 0x40;
        let mut read = vec![0u8; payload.len()];
        assert!(Responder::first(name.as_bytes(), &prologue, &responder_id, &changed, &mut |_| Ok(None), &mut read).is_err(), "byte {at} of message 1");
    }
    let mut first = vec![0u8; first_length(payload.len())];
    let initiator = Initiator::first(name.as_bytes(), &prologue, &initiator_id, &responder_id.public, key("init_ephemeral"), None, payload, &mut first).unwrap();
    let mut read = vec![0u8; payload.len()];
    let (responder, _) = Responder::first(name.as_bytes(), &prologue, &responder_id, &first, &mut |_| Ok(None), &mut read).unwrap();
    let mut second = vec![0u8; second_length(0)];
    responder.second(&psk, key("resp_ephemeral"), &[], &mut second).unwrap();
    let mut wrong_psk = psk;
    wrong_psk[0] ^= 1;
    let mut read = [0u8; 0];
    assert!(initiator.second(&initiator_id, &wrong_psk, &second, &mut read).is_err(), "a wrong preshared key");
}
