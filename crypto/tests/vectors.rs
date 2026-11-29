//! Every algorithm against its vectors (tests/vectors/, made by
//! tools/vectors.py): the standards' examples (rfc.txt), Wycheproof's
//! cases (wycheproof-*.txt) and OpenSSL's answers for more inputs
//! (host-*.txt). A Wycheproof case is "valid" (must pass), "invalid"
//! (must be refused) or "acceptable" (either, but if computed, right).

use crypto::aes::Aes;
use crypto::argon2::{argon2id, Params};
use crypto::blake2::{blake2b, blake2s};
use crypto::gcm::AesGcm;
use crypto::hkdf::hkdf;
use crypto::hmac::Hmac;
use crypto::sha2::{sha256, sha512, Sha256, Sha512};
use crypto::{chacha20poly1305, ed25519, x25519, Error};

fn hex(field: &str) -> Vec<u8> {
    if field == "-" {
        return Vec::new();
    }
    (0..field.len()).step_by(2).map(|i| u8::from_str_radix(&field[i..i + 2], 16).expect("hex")).collect()
}

fn lines(file: &str) -> Vec<Vec<&str>> {
    file.lines().filter(|line| !line.is_empty()).map(|line| line.split(' ').collect()).collect()
}

fn array<const N: usize>(bytes: &[u8]) -> Option<[u8; N]> {
    bytes.try_into().ok()
}

const RFC: &str = include_str!("vectors/rfc.txt");

/// What each kind of line in rfc.txt and host-*.txt checks.
fn check(fields: &[&str]) {
    let f = |i: usize| hex(fields[i]);
    match fields[0] {
        "sha256" => assert_eq!(sha256(&f(1)).to_vec(), f(2), "sha256 of {}", fields[1]),
        "sha512" => assert_eq!(sha512(&f(1)).to_vec(), f(2), "sha512 of {}", fields[1]),
        "blake2b" => {
            let mut out = [0u8; 64];
            blake2b(&mut out, &[], &f(1)).unwrap();
            assert_eq!(out.to_vec(), f(2));
        }
        "blake2s" => {
            let mut out = [0u8; 32];
            blake2s(&mut out, &[], &f(1)).unwrap();
            assert_eq!(out.to_vec(), f(2));
        }
        "hmac-sha256" => assert_eq!(crypto::hmac::hmac_sha256(&f(1), &f(2)).to_vec(), f(3)),
        "hmac-sha512" => assert_eq!(crypto::hmac::hmac_sha512(&f(1), &f(2)).to_vec(), f(3)),
        "hkdf-sha256" | "hkdf-sha512" => {
            let want = f(4);
            let mut okm = vec![0u8; want.len()];
            if fields[0] == "hkdf-sha256" {
                hkdf::<Sha256>(&f(2), &f(1), &f(3), &mut okm).unwrap();
            } else {
                hkdf::<Sha512>(&f(2), &f(1), &f(3), &mut okm).unwrap();
            }
            assert_eq!(okm, want);
        }
        "aes" => {
            let mut block = array::<16>(&f(2)).unwrap();
            Aes::new(&f(1)).unwrap().encrypt(&mut block);
            assert_eq!(block.to_vec(), f(3), "AES with key {}", fields[1]);
        }
        "chacha20-poly1305" => {
            let (key, nonce) = (array(&f(1)).unwrap(), array(&f(2)).unwrap());
            let mut data = f(4);
            let tag = chacha20poly1305::seal(&key, &nonce, &f(3), &mut data);
            assert_eq!((data.clone(), tag.to_vec()), (f(5), f(6)), "seal");
            chacha20poly1305::open(&key, &nonce, &f(3), &mut data, &tag).unwrap();
            assert_eq!(data, f(4), "open");
        }
        "aes-gcm" => {
            let gcm = AesGcm::new(&f(1)).unwrap();
            let mut data = f(4);
            let tag = gcm.seal(&f(2), &f(3), &mut data).unwrap();
            assert_eq!((data.clone(), tag.to_vec()), (f(5), f(6)), "seal");
            gcm.open(&f(2), &f(3), &mut data, &tag).unwrap();
            assert_eq!(data, f(4), "open");
        }
        "x25519" if fields.len() == 4 => {
            assert_eq!(x25519::x25519(&array(&f(1)).unwrap(), &array(&f(2)).unwrap()).to_vec(), f(3));
        }
        "x25519" => {
            // Host: a's secret and public, b's public, the shared secret.
            let (a, b_public) = (array(&f(1)).unwrap(), array(&f(3)).unwrap());
            assert_eq!(x25519::public(&a).to_vec(), f(2));
            assert_eq!(x25519::shared(&a, &b_public).unwrap().to_vec(), f(4));
        }
        "x25519-base" => assert_eq!(x25519::public(&array(&f(1)).unwrap()).to_vec(), f(2)),
        "ed25519" => {
            let (seed, public) = (array(&f(1)).unwrap(), array(&f(2)).unwrap());
            assert_eq!(ed25519::public(&seed), public, "the public key");
            let signature = ed25519::sign(&seed, &f(3));
            assert_eq!(signature.to_vec(), f(4), "the signature");
            assert_eq!(ed25519::verify(&public, &f(3), &signature), Ok(()));
            let mut changed = f(3);
            changed.push(0);
            assert_eq!(ed25519::verify(&public, &changed, &signature), Err(Error::Forged));
        }
        "argon2id" => {
            let params = Params { passes: fields[1].parse().unwrap(), memory: fields[2].parse().unwrap(), lanes: fields[3].parse().unwrap() };
            let want = f(8);
            let mut tag = vec![0u8; want.len()];
            argon2id(params, &f(4), &f(5), &f(6), &f(7), &mut tag).unwrap();
            assert_eq!(tag, want, "argon2id {params:?}");
        }
        other => panic!("no check for {other}"),
    }
}

#[test]
fn the_standards_examples() {
    let all = lines(RFC);
    for fields in &all {
        check(fields);
    }
    assert_eq!(all.len(), 22);
}

#[test]
fn openssl_agrees() {
    for file in [
        include_str!("vectors/host-sha2.txt"),
        include_str!("vectors/host-blake2.txt"),
        include_str!("vectors/host-hmac-hkdf.txt"),
        include_str!("vectors/host-aead.txt"),
        include_str!("vectors/host-25519.txt"),
        include_str!("vectors/host-argon2id.txt"),
    ] {
        for fields in lines(file) {
            if fields[0] == "b" || fields[0] == "s" {
                let (key, data, want) = (hex(fields[2]), hex(fields[3]), hex(fields[4]));
                let mut out = vec![0u8; fields[1].parse().unwrap()];
                if fields[0] == "b" { blake2b(&mut out, &key, &data) } else { blake2s(&mut out, &key, &data) }.unwrap();
                assert_eq!(out, want, "blake2{} {} bytes, key {}", fields[0], fields[1], fields[2]);
            } else {
                check(&fields);
            }
        }
    }
}

/// The counts of each result, so a test that checks nothing is seen.
fn tally(results: &[(String, bool)]) {
    let failed: Vec<&String> = results.iter().filter(|(_, ok)| !ok).map(|(what, _)| what).collect();
    assert!(failed.is_empty(), "{} of {} cases wrong, the first: {:?}", failed.len(), results.len(), &failed[..failed.len().min(5)]);
}

#[test]
fn wycheproof_hmac() {
    for (file, sha512) in [(include_str!("vectors/wycheproof-hmac-sha256.txt"), false), (include_str!("vectors/wycheproof-hmac-sha512.txt"), true)] {
        let mut results = Vec::new();
        for fields in lines(file) {
            let (tag_bits, key, msg, tag, result) = (fields[0].parse::<usize>().unwrap(), hex(fields[1]), hex(fields[2]), hex(fields[3]), fields[4]);
            // The tag to check: the test's, cut to the group's size.
            let verified = if tag.len() * 8 != tag_bits {
                false
            } else if sha512 {
                let mut mac = Hmac::<Sha512>::new(&key);
                mac.update(&msg);
                mac.verify(&tag)
            } else {
                let mut mac = Hmac::<Sha256>::new(&key);
                mac.update(&msg);
                mac.verify(&tag)
            };
            results.push((format!("{} {result}", fields[3]), verified == (result == "valid")));
        }
        tally(&results);
    }
}

#[test]
fn wycheproof_hkdf() {
    for (file, sha512) in [(include_str!("vectors/wycheproof-hkdf-sha256.txt"), false), (include_str!("vectors/wycheproof-hkdf-sha512.txt"), true)] {
        let mut results = Vec::new();
        for fields in lines(file) {
            let (ikm, salt, info, size, okm, result) = (hex(fields[0]), hex(fields[1]), hex(fields[2]), fields[3].parse::<usize>().unwrap(), hex(fields[4]), fields[5]);
            let mut out = vec![0u8; size];
            let made = if sha512 { hkdf::<Sha512>(&salt, &ikm, &info, &mut out) } else { hkdf::<Sha256>(&salt, &ikm, &info, &mut out) };
            let ok = match result {
                "valid" => made.is_ok() && out == okm,
                _ => made.is_err(),
            };
            results.push((format!("size {size} {result}"), ok));
        }
        tally(&results);
    }
}

#[test]
fn wycheproof_aeads() {
    for (file, aes) in [(include_str!("vectors/wycheproof-chacha20-poly1305.txt"), false), (include_str!("vectors/wycheproof-aes-gcm.txt"), true)] {
        let mut results = Vec::new();
        for fields in lines(file) {
            let (key, iv, aad, msg, ct, tag, result) = (hex(fields[0]), hex(fields[1]), hex(fields[2]), hex(fields[3]), hex(fields[4]), hex(fields[5]), fields[6]);
            // Sealing the message must give the case's ciphertext and
            // tag when it is valid; opening the ciphertext must give the
            // message back when valid, and be refused when invalid.
            let (sealed, opened) = if aes {
                match (AesGcm::new(&key), array::<16>(&tag)) {
                    (Ok(gcm), Some(tag)) => {
                        let mut data = msg.clone();
                        let sealed = gcm.seal(&iv, &aad, &mut data).map(|t| (data, t.to_vec()));
                        let mut back = ct.clone();
                        (sealed.ok(), gcm.open(&iv, &aad, &mut back, &tag).map(|()| back))
                    }
                    _ => (None, Err(Error::Length)),
                }
            } else {
                match (array::<32>(&key), array::<12>(&iv), array::<16>(&tag)) {
                    (Some(key), Some(nonce), Some(tag)) => {
                        let mut data = msg.clone();
                        let t = chacha20poly1305::seal(&key, &nonce, &aad, &mut data);
                        let mut back = ct.clone();
                        (Some((data, t.to_vec())), chacha20poly1305::open(&key, &nonce, &aad, &mut back, &tag).map(|()| back))
                    }
                    _ => (None, Err(Error::Length)),
                }
            };
            let ok = match result {
                "valid" => sealed == Some((ct.clone(), tag.clone())) && opened == Ok(msg.clone()),
                _ => opened.is_err(),
            };
            results.push((format!("{} {} {result}", fields[0], fields[1]), ok));
        }
        tally(&results);
    }
}

#[test]
fn wycheproof_x25519() {
    let mut results = Vec::new();
    let mut zero_refused = 0;
    for fields in lines(include_str!("vectors/wycheproof-x25519.txt")) {
        let (public, private, shared, result) = (array::<32>(&hex(fields[0])).unwrap(), array::<32>(&hex(fields[1])).unwrap(), hex(fields[2]), fields[3]);
        // The RFC's function gives every case's answer, valid or only
        // acceptable; `shared` refuses the all-zero ones.
        let mine = x25519::x25519(&private, &public);
        let mut ok = mine.to_vec() == shared && result != "invalid";
        if shared.iter().all(|&b| b == 0) {
            ok &= x25519::shared(&private, &public) == Err(Error::BadKey);
            zero_refused += 1;
        }
        results.push((format!("{} {result} {}", fields[0], fields[4]), ok));
    }
    tally(&results);
    assert!(zero_refused > 0);
}

#[test]
fn wycheproof_ed25519() {
    let mut results = Vec::new();
    for fields in lines(include_str!("vectors/wycheproof-ed25519.txt")) {
        let (public, message, signature, result) = (array::<32>(&hex(fields[0])).unwrap(), hex(fields[1]), hex(fields[2]), fields[3]);
        let verified = match array::<64>(&signature) {
            Some(signature) => ed25519::verify(&public, &message, &signature).is_ok(),
            None => false,
        };
        let ok = match result {
            "valid" => verified,
            "invalid" => !verified,
            _ => true,
        };
        results.push((format!("{} {result} {}", fields[2], fields[4]), ok));
    }
    tally(&results);
}

#[test]
fn pieces_at_a_time_are_the_same() {
    let data: Vec<u8> = (0..1000u32).map(|i| (i * 7 + 3) as u8).collect();
    for split in [0, 1, 63, 64, 65, 127, 128, 129, 500] {
        let mut a = Sha256::new();
        a.update(&data[..split]);
        a.update(&data[split..]);
        assert_eq!(a.finish(), sha256(&data));
        let mut b = Sha512::new();
        b.update(&data[..split]);
        b.update(&data[split..]);
        assert_eq!(b.finish(), sha512(&data));
        let mut c = crypto::blake2::Blake2b::new(64, b"key").unwrap();
        c.update(&data[..split]);
        c.update(&data[split..]);
        let (mut one, mut two) = ([0u8; 64], [0u8; 64]);
        c.finish_into(&mut one);
        blake2b(&mut two, b"key", &data).unwrap();
        assert_eq!(one, two);
        let mut p = crypto::poly1305::Poly1305::new(&[9; 32]);
        p.update(&data[..split]);
        p.update(&data[split..]);
        assert_eq!(p.finish(), crypto::poly1305::poly1305(&[9; 32], &data));
    }
}

#[test]
fn refusals() {
    assert!(Aes::new(&[0; 15]).is_err());
    assert_eq!(AesGcm::new(&[0; 16]).unwrap().seal(&[], &[], &mut []), Err(Error::Length));
    assert!(crypto::blake2::Blake2b::new(0, &[]).is_err());
    assert!(crypto::blake2::Blake2s::new(33, &[]).is_err());
    assert!(crypto::blake2::Blake2s::new(32, &[0; 33]).is_err());
    let mut too_long = vec![0u8; 255 * 32 + 1];
    assert_eq!(hkdf::<Sha256>(&[], b"ikm", &[], &mut too_long), Err(Error::Length));
    let small = Params { passes: 1, memory: 7, lanes: 1 };
    assert_eq!(argon2id(small, b"pw", b"saltsalt", &[], &[], &mut [0; 32]), Err(Error::Parameters));
    // A forged tag leaves the data as it came.
    let mut data = *b"secret";
    let tag = chacha20poly1305::seal(&[1; 32], &[2; 12], b"", &mut data);
    let sealed = data;
    let mut bad = tag;
    bad[0] ^= 1;
    assert_eq!(chacha20poly1305::open(&[1; 32], &[2; 12], b"", &mut data, &bad), Err(Error::Forged));
    assert_eq!(data, sealed);
}
