//! Every algorithm against its vectors (tests/vectors/, made by
//! tools/vectors.py): the standards' examples (rfc.txt), Wycheproof's
//! cases (wycheproof-*.txt) and OpenSSL's answers for more inputs
//! (host-*.txt). A Wycheproof case is "valid" (must pass), "invalid"
//! (must be refused) or "acceptable" (either, but if computed, right).
//!
//! Each test runs for every suite (K177): ours, and with the `audited`
//! feature Monocypher and BearSSL, through the same `Suite` interface -
//! so both are held to the same cases.

use crypto::aes::Aes;
use crypto::argon2::Params;
use crypto::sha2::{sha256, sha512, Sha256, Sha512};
use crypto::{Error, Ours, Suite};

/// TAAJ_CRYPTO_HW=portable: the portable code, not the CPU's
/// instructions (K181, crate::hw) - so that `make` runs these tests both
/// ways. Called first by every test.
fn knob() {
    if std::env::var("TAAJ_CRYPTO_HW").as_deref() == Ok("portable") {
        crypto::hw::set_portable(true);
        assert_eq!(crypto::hw::features(), crypto::hw::Features::default());
    }
}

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

/// Runs `test` for each suite there is.
macro_rules! for_each_suite {
    ($test:ident) => {
        $test::<Ours>();
        #[cfg(feature = "audited")]
        $test::<crypto::Audited>();
        #[cfg(feature = "audited")]
        $test::<crypto::Chosen>();
    };
}

/// ML-KEM's and ML-DSA's: ours, and each build of mlkem-native and
/// mldsa-native this CPU can run (pq-avx2-1) - the baseline, and on
/// x86_64 with AVX2 the AVX2 build - each named, whichever `Audited`
/// would choose.
macro_rules! for_each_pq_build {
    ($test:ident) => {
        $test::<Ours>();
        #[cfg(feature = "audited")]
        {
            use crypto::audited::{avx2_usable, AuditedOn, AVX2, BASELINE};
            $test::<AuditedOn<BASELINE>>();
            $test::<crypto::Chosen>();
            if avx2_usable() {
                $test::<AuditedOn<AVX2>>();
            } else {
                eprintln!("{}: no AVX2 here, its build not run", stringify!($test));
            }
        }
    };
}

const RFC: &str = include_str!("vectors/rfc.txt");

/// What each kind of line in rfc.txt and host-*.txt checks.
fn check<S: Suite>(fields: &[&str]) {
    let f = |i: usize| hex(fields[i]);
    let who = S::NAME;
    match fields[0] {
        "sha256" => assert_eq!(S::sha256(&f(1)).to_vec(), f(2), "{who}: sha256 of {}", fields[1]),
        "sha512" => assert_eq!(S::sha512(&f(1)).to_vec(), f(2), "{who}: sha512 of {}", fields[1]),
        "blake2b" => {
            let mut out = [0u8; 64];
            S::blake2b(&mut out, &[], &f(1)).unwrap();
            assert_eq!(out.to_vec(), f(2), "{who}");
        }
        "blake2s" => {
            let mut out = [0u8; 32];
            S::blake2s(&mut out, &[], &f(1)).unwrap();
            assert_eq!(out.to_vec(), f(2), "{who}");
        }
        "hmac-sha256" => assert_eq!(S::hmac_sha256(&f(1), &f(2)).to_vec(), f(3), "{who}"),
        "hmac-sha512" => assert_eq!(S::hmac_sha512(&f(1), &f(2)).to_vec(), f(3), "{who}"),
        "hkdf-sha256" | "hkdf-sha512" => {
            let want = f(4);
            let mut okm = vec![0u8; want.len()];
            if fields[0] == "hkdf-sha256" {
                S::hkdf_sha256(&f(2), &f(1), &f(3), &mut okm).unwrap();
            } else {
                S::hkdf_sha512(&f(2), &f(1), &f(3), &mut okm).unwrap();
            }
            assert_eq!(okm, want, "{who}");
        }
        "aes" => {
            // One block: ours only (the suites have AES in GCM only).
            let mut block = array::<16>(&f(2)).unwrap();
            Aes::new(&f(1)).unwrap().encrypt(&mut block);
            assert_eq!(block.to_vec(), f(3), "AES with key {}", fields[1]);
        }
        "chacha20-poly1305" => {
            let (key, nonce) = (array(&f(1)).unwrap(), array(&f(2)).unwrap());
            let mut data = f(4);
            let tag = S::chacha20poly1305_seal(&key, &nonce, &f(3), &mut data);
            assert_eq!((data.clone(), tag.to_vec()), (f(5), f(6)), "{who}: seal");
            S::chacha20poly1305_open(&key, &nonce, &f(3), &mut data, &tag).unwrap();
            assert_eq!(data, f(4), "{who}: open");
        }
        "aes-gcm" => {
            let mut data = f(4);
            let tag = S::aes_gcm_seal(&f(1), &f(2), &f(3), &mut data).unwrap();
            assert_eq!((data.clone(), tag.to_vec()), (f(5), f(6)), "{who}: seal");
            S::aes_gcm_open(&f(1), &f(2), &f(3), &mut data, &tag).unwrap();
            assert_eq!(data, f(4), "{who}: open");
        }
        "x25519" if fields.len() == 4 => {
            assert_eq!(S::x25519(&array(&f(1)).unwrap(), &array(&f(2)).unwrap()).to_vec(), f(3), "{who}");
        }
        "x25519" => {
            // Host: a's secret and public, b's public, the shared secret.
            let (a, b_public) = (array(&f(1)).unwrap(), array(&f(3)).unwrap());
            assert_eq!(S::x25519_public(&a).to_vec(), f(2), "{who}");
            assert_eq!(S::x25519_shared(&a, &b_public).unwrap().to_vec(), f(4), "{who}");
        }
        "x25519-base" => assert_eq!(S::x25519_public(&array(&f(1)).unwrap()).to_vec(), f(2), "{who}"),
        "ed25519" => {
            let (seed, public) = (array(&f(1)).unwrap(), array(&f(2)).unwrap());
            assert_eq!(S::ed25519_public(&seed), public, "{who}: the public key");
            let signature = S::ed25519_sign(&seed, &f(3));
            assert_eq!(signature.to_vec(), f(4), "{who}: the signature");
            assert_eq!(S::ed25519_verify(&public, &f(3), &signature), Ok(()), "{who}");
            let mut changed = f(3);
            changed.push(0);
            assert_eq!(S::ed25519_verify(&public, &changed, &signature), Err(Error::Forged), "{who}");
        }
        "argon2id" => {
            let params = Params { passes: fields[1].parse().unwrap(), memory: fields[2].parse().unwrap(), lanes: fields[3].parse().unwrap() };
            let want = f(8);
            let mut tag = vec![0u8; want.len()];
            S::argon2id(params, &f(4), &f(5), &f(6), &f(7), &mut tag).unwrap();
            assert_eq!(tag, want, "{who}: argon2id {params:?}");
        }
        "b" | "s" => {
            let (key, data, want) = (f(2), f(3), f(4));
            let mut out = vec![0u8; fields[1].parse().unwrap()];
            let made = if fields[0] == "b" { S::blake2b(&mut out, &key, &data) } else { S::blake2s(&mut out, &key, &data) };
            made.unwrap();
            assert_eq!(out, want, "{who}: blake2{} {} bytes, key {}", fields[0], fields[1], fields[2]);
        }
        other => panic!("no check for {other}"),
    }
}

fn standards<S: Suite>() {
    let all = lines(RFC);
    for fields in &all {
        check::<S>(fields);
    }
    assert_eq!(all.len(), 22);
}

#[test]
fn the_standards_examples() {
    knob();
    for_each_suite!(standards);
}

fn openssl<S: Suite>() {
    for file in [
        include_str!("vectors/host-sha2.txt"),
        include_str!("vectors/host-blake2.txt"),
        include_str!("vectors/host-hmac-hkdf.txt"),
        include_str!("vectors/host-aead.txt"),
        include_str!("vectors/host-25519.txt"),
        include_str!("vectors/host-argon2id.txt"),
    ] {
        for fields in lines(file) {
            check::<S>(&fields);
        }
    }
}

#[test]
fn openssl_agrees() {
    knob();
    for_each_suite!(openssl);
}

/// BLAKE2's own known answers for BLAKE2s (k180-2): the BLAKE2 project's
/// testvectors/blake2s-kat.txt, made by its reference code - 256 cases,
/// each the 32-byte hash keyed with 00 01 .. 1f of the input 00 01 ..
/// of length 0 to 255. blake2s-kat.txt here has the length and the hash
/// a line (tools/vectors.py --blake2).
fn blake2s_kat<S: Suite>() {
    let key: Vec<u8> = (0..32).collect();
    let all = lines(include_str!("vectors/blake2s-kat.txt"));
    for (line, fields) in all.iter().enumerate() {
        let length: usize = fields[0].parse().unwrap();
        assert_eq!(length, line, "the lengths in order");
        let data: Vec<u8> = (0..length).map(|i| i as u8).collect();
        let mut out = [0u8; 32];
        S::blake2s(&mut out, &key, &data).unwrap();
        assert_eq!(out.to_vec(), hex(fields[1]), "{}: BLAKE2s KAT, {length} bytes", S::NAME);
    }
    assert_eq!(all.len(), 256);
}

#[test]
fn blake2s_known_answers() {
    knob();
    for_each_suite!(blake2s_kat);
}

/// RFC 7693's appendix E: `blake2s_selftest`. Each of four output
/// lengths and six input lengths, unkeyed and keyed, inputs and keys
/// from the RFC's generator; the 48 hashes go into one BLAKE2s-256,
/// which must be the RFC's `blake2s_res`.
fn rfc7693_selftest<S: Suite>() {
    const RESULT: [u8; 32] = [
        0x6A, 0x41, 0x1F, 0x08, 0xCE, 0x25, 0xAD, 0xCD, 0xFB, 0x02, 0xAB, 0xA6, 0x41, 0x45, 0x1C, 0xEC, 0x53, 0xC5, 0x98, 0xB2, 0x4F, 0x4F, 0xC7, 0x87, 0xFB, 0xDC,
        0x88, 0x79, 0x7F, 0x4C, 0x1D, 0xFE,
    ];
    // The RFC's selftest_seq: a Fibonacci-like generator, the top byte.
    fn sequence(length: usize, seed: u32) -> Vec<u8> {
        let (mut a, mut b) = (0xDEAD_4BADu32.wrapping_mul(seed), 1u32);
        (0..length)
            .map(|_| {
                let t = a.wrapping_add(b);
                (a, b) = (b, t);
                (t >> 24) as u8
            })
            .collect()
    }
    let mut all = Vec::new();
    for out_length in [16, 20, 28, 32] {
        for in_length in [0, 3, 64, 65, 255, 1024] {
            let data = sequence(in_length, in_length as u32);
            let mut md = vec![0u8; out_length];
            S::blake2s(&mut md, &[], &data).unwrap();
            all.extend_from_slice(&md);
            let key = sequence(out_length, out_length as u32);
            S::blake2s(&mut md, &key, &data).unwrap();
            all.extend_from_slice(&md);
        }
    }
    let mut result = [0u8; 32];
    S::blake2s(&mut result, &[], &all).unwrap();
    assert_eq!(result, RESULT, "{}: RFC 7693's self-test", S::NAME);
}

#[test]
fn rfc7693_self_test() {
    knob();
    for_each_suite!(rfc7693_selftest);
}

/// Every case wrong, or none: a list of the first few if any.
fn tally(who: &str, results: &[(String, bool)]) {
    assert!(!results.is_empty(), "{who}: no cases");
    let failed: Vec<&String> = results.iter().filter(|(_, ok)| !ok).map(|(what, _)| what).collect();
    assert!(failed.is_empty(), "{who}: {} of {} cases wrong, the first: {:?}", failed.len(), results.len(), &failed[..failed.len().min(5)]);
}

fn hmac<S: Suite>() {
    for (file, long) in [(include_str!("vectors/wycheproof-hmac-sha256.txt"), false), (include_str!("vectors/wycheproof-hmac-sha512.txt"), true)] {
        let mut results = Vec::new();
        for fields in lines(file) {
            let (tag_bits, key, msg, tag, result) = (fields[0].parse::<usize>().unwrap(), hex(fields[1]), hex(fields[2]), hex(fields[3]), fields[4]);
            // The tag must be the group's size and the first part of ours.
            let full = if long { S::hmac_sha512(&key, &msg).to_vec() } else { S::hmac_sha256(&key, &msg).to_vec() };
            let verified = tag.len() * 8 == tag_bits && full.starts_with(&tag);
            results.push((format!("{} {result}", fields[3]), verified == (result == "valid")));
        }
        tally(S::NAME, &results);
    }
}

#[test]
fn wycheproof_hmac() {
    knob();
    for_each_suite!(hmac);
}

fn hkdf<S: Suite>() {
    for (file, long) in [(include_str!("vectors/wycheproof-hkdf-sha256.txt"), false), (include_str!("vectors/wycheproof-hkdf-sha512.txt"), true)] {
        let mut results = Vec::new();
        for fields in lines(file) {
            let (ikm, salt, info, size, okm, result) = (hex(fields[0]), hex(fields[1]), hex(fields[2]), fields[3].parse::<usize>().unwrap(), hex(fields[4]), fields[5]);
            let mut out = vec![0u8; size];
            let made = if long { S::hkdf_sha512(&salt, &ikm, &info, &mut out) } else { S::hkdf_sha256(&salt, &ikm, &info, &mut out) };
            let ok = match result {
                "valid" => made.is_ok() && out == okm,
                _ => made.is_err(),
            };
            results.push((format!("size {size} {result}"), ok));
        }
        tally(S::NAME, &results);
    }
}

#[test]
fn wycheproof_hkdf() {
    knob();
    for_each_suite!(hkdf);
}

fn aeads<S: Suite>() {
    for (file, aes) in [(include_str!("vectors/wycheproof-chacha20-poly1305.txt"), false), (include_str!("vectors/wycheproof-aes-gcm.txt"), true)] {
        let mut results = Vec::new();
        for fields in lines(file) {
            let (key, iv, aad, msg, ct, tag, result) = (hex(fields[0]), hex(fields[1]), hex(fields[2]), hex(fields[3]), hex(fields[4]), hex(fields[5]), fields[6]);
            // Sealing the message must give the case's ciphertext and
            // tag when it is valid; opening the ciphertext must give the
            // message back when valid, and be refused when invalid.
            let (sealed, opened) = match array::<16>(&tag) {
                Some(tag) if aes => {
                    let mut data = msg.clone();
                    let sealed = S::aes_gcm_seal(&key, &iv, &aad, &mut data).map(|t| (data, t.to_vec()));
                    let mut back = ct.clone();
                    (sealed.ok(), S::aes_gcm_open(&key, &iv, &aad, &mut back, &tag).map(|()| back))
                }
                Some(tag) => match (array::<32>(&key), array::<12>(&iv)) {
                    (Some(key), Some(nonce)) => {
                        let mut data = msg.clone();
                        let t = S::chacha20poly1305_seal(&key, &nonce, &aad, &mut data);
                        let mut back = ct.clone();
                        (Some((data, t.to_vec())), S::chacha20poly1305_open(&key, &nonce, &aad, &mut back, &tag).map(|()| back))
                    }
                    _ => (None, Err(Error::Length)),
                },
                None => (None, Err(Error::Length)),
            };
            let ok = match result {
                "valid" => sealed == Some((ct.clone(), tag.clone())) && opened == Ok(msg.clone()),
                _ => opened.is_err(),
            };
            results.push((format!("{} {} {result}", fields[0], fields[1]), ok));
        }
        tally(S::NAME, &results);
    }
}

#[test]
fn wycheproof_aeads() {
    knob();
    for_each_suite!(aeads);
}

fn x25519<S: Suite>() {
    let mut results = Vec::new();
    let mut zero_refused = 0;
    for fields in lines(include_str!("vectors/wycheproof-x25519.txt")) {
        let (public, private, shared, result) = (array::<32>(&hex(fields[0])).unwrap(), array::<32>(&hex(fields[1])).unwrap(), hex(fields[2]), fields[3]);
        // The RFC's function gives every case's answer, valid or only
        // acceptable; `x25519_shared` refuses the all-zero ones.
        let mine = S::x25519(&private, &public);
        let mut ok = mine.to_vec() == shared && result != "invalid";
        if shared.iter().all(|&b| b == 0) {
            ok &= S::x25519_shared(&private, &public) == Err(Error::BadKey);
            zero_refused += 1;
        }
        results.push((format!("{} {result} {}", fields[0], fields[4]), ok));
    }
    tally(S::NAME, &results);
    assert!(zero_refused > 0);
}

#[test]
fn wycheproof_x25519() {
    knob();
    for_each_suite!(x25519);
}

/// Where a suite is known to differ from Wycheproof, by suite and
/// signature: each one written down, so a new one fails the test.
///
/// Monocypher accepts an R that encodes x = 0 with the sign bit set
/// ("negative zero", y = 1): Wycheproof's InvalidEncoding case says
/// refuse it, and ours does (ed25519.rs's decode, RFC 8032's 5.1.3).
/// The signature is still only a valid one's twin - nobody without the
/// key can make it - but a verifier that must accept exactly one
/// encoding of each signature cannot use Monocypher's as it is.
const ED25519_KNOWN: &[(&str, &str)] = &[(
    "audited",
    "0100000000000000000000000000000000000000000000000000000000000080c803ee1f2342aa96ff698a393d1ab5e66f3eda101d6d120b394c3fd32c117d0a",
)];

fn ed25519<S: Suite>() {
    let mut results = Vec::new();
    for fields in lines(include_str!("vectors/wycheproof-ed25519.txt")) {
        let (public, message, signature, result) = (array::<32>(&hex(fields[0])).unwrap(), hex(fields[1]), hex(fields[2]), fields[3]);
        let verified = match array::<64>(&signature) {
            Some(signature) => S::ed25519_verify(&public, &message, &signature).is_ok(),
            None => false,
        };
        let known = ED25519_KNOWN.contains(&(S::NAME, fields[2]));
        let ok = match result {
            "valid" => verified,
            "invalid" => !verified || known,
            _ => true,
        };
        results.push((format!("{} {result} {}", fields[2], fields[4]), ok));
        if known {
            assert!(verified, "{}: a known difference is gone - take it out of ED25519_KNOWN", S::NAME);
        }
    }
    tally(S::NAME, &results);
}

#[test]
fn wycheproof_ed25519() {
    knob();
    for_each_suite!(ed25519);
}

#[test]
fn pieces_at_a_time_are_the_same() {
    knob();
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
        crypto::blake2::blake2b(&mut two, b"key", &data).unwrap();
        assert_eq!(one, two);
        let mut d = crypto::blake2::Blake2s::new(32, b"key").unwrap();
        d.update(&data[..split]);
        d.update(&data[split..]);
        let (mut one, mut two) = ([0u8; 32], [0u8; 32]);
        d.finish_into(&mut one);
        crypto::blake2::blake2s(&mut two, b"key", &data).unwrap();
        assert_eq!(one, two);
        let mut p = crypto::poly1305::Poly1305::new(&[9; 32]);
        p.update(&data[..split]);
        p.update(&data[split..]);
        assert_eq!(p.finish(), crypto::poly1305::poly1305(&[9; 32], &data));
    }
}

fn refusals<S: Suite>() {
    let who = S::NAME;
    assert_eq!(S::aes_gcm_seal(&[0; 15], &[0; 12], &[], &mut []), Err(Error::Length), "{who}");
    assert_eq!(S::aes_gcm_seal(&[0; 16], &[], &[], &mut []), Err(Error::Length), "{who}");
    assert_eq!(S::blake2b(&mut [], &[], &[]), Err(Error::Length), "{who}");
    assert_eq!(S::blake2b(&mut [0; 65], &[], &[]), Err(Error::Length), "{who}");
    assert_eq!(S::blake2s(&mut [], &[], &[]), Err(Error::Length), "{who}");
    assert_eq!(S::blake2s(&mut [0; 33], &[], &[]), Err(Error::Length), "{who}");
    assert_eq!(S::blake2s(&mut [0; 32], &[0; 33], &[]), Err(Error::Length), "{who}");
    let mut too_long = vec![0u8; 255 * 32 + 1];
    assert_eq!(S::hkdf_sha256(&[], b"ikm", &[], &mut too_long), Err(Error::Length), "{who}");
    let small = Params { passes: 1, memory: 7, lanes: 1 };
    assert_eq!(S::argon2id(small, b"pw", b"saltsalt", &[], &[], &mut [0; 32]), Err(Error::Parameters), "{who}");
    // 4 TiB, more than any machine running the tests has: refused as
    // Memory, never an abort (k109-repair-1), and nothing in the tag.
    let huge = Params { passes: 1, memory: u32::MAX, lanes: 1 };
    let mut tag = [7u8; 32];
    assert_eq!(S::argon2id(huge, b"pw", b"saltsalt", &[], &[], &mut tag), Err(Error::Memory), "{who}");
    assert_eq!(tag, [7u8; 32], "{who}");
    // A forged tag leaves the data as it came, in both AEADs.
    let mut data = *b"secret";
    let tag = S::chacha20poly1305_seal(&[1; 32], &[2; 12], b"", &mut data);
    let sealed = data;
    let mut bad = tag;
    bad[0] ^= 1;
    assert_eq!(S::chacha20poly1305_open(&[1; 32], &[2; 12], b"", &mut data, &bad), Err(Error::Forged), "{who}");
    assert_eq!(data, sealed, "{who}: chacha20-poly1305 changed the data it refused");
    let tag = S::aes_gcm_seal(&[3; 16], &[4; 12], b"ad", &mut data).unwrap();
    let sealed = data;
    let mut bad = tag;
    bad[15] ^= 1;
    assert_eq!(S::aes_gcm_open(&[3; 16], &[4; 12], b"ad", &mut data, &bad), Err(Error::Forged), "{who}");
    assert_eq!(data, sealed, "{who}: AES-GCM changed the data it refused");
}

#[test]
fn both_refuse_the_same() {
    knob();
    for_each_suite!(refusals);
}

/// Wycheproof's signature cases: "key" lines, then the cases by that key.
/// `verify` checks one with the key's fields and the message's hash.
fn signature_cases<S: Suite>(file: &str, digest: crypto::rsa::Digest, verify: impl Fn(&[Vec<u8>], &[u8], &[u8]) -> bool) {
    let mut results = Vec::new();
    let mut key: Vec<Vec<u8>> = Vec::new();
    for fields in lines(file) {
        if fields[0] == "key" {
            key = fields[1..].iter().map(|field| hex(field)).collect();
            continue;
        }
        let (message, signature, result) = (hex(fields[1]), hex(fields[2]), fields[3]);
        let verified = verify(&key, &digest.hash(&message)[..digest.length()], &signature);
        let ok = match result {
            "valid" => verified,
            "invalid" => !verified,
            _ => true,
        };
        results.push((format!("{} {result}", fields[2]), ok));
    }
    tally(S::NAME, &results);
}

fn ecdsa_p256<S: Suite>() {
    signature_cases::<S>(include_str!("vectors/wycheproof-ecdsa-p256-sha256.txt"), crypto::rsa::Digest::Sha256, |key, hashed, signature| {
        let public = array::<64>(&[key[0].as_slice(), &key[1]].concat()).unwrap();
        S::ecdsa_p256_verify(&public, hashed, signature).is_ok()
    });
}

fn ecdsa_p384<S: Suite>() {
    signature_cases::<S>(include_str!("vectors/wycheproof-ecdsa-p384-sha384.txt"), crypto::rsa::Digest::Sha384, |key, hashed, signature| {
        let public = array::<96>(&[key[0].as_slice(), &key[1]].concat()).unwrap();
        S::ecdsa_p384_verify(&public, hashed, signature).is_ok()
    });
}

fn rsa_pkcs1<S: Suite>() {
    signature_cases::<S>(include_str!("vectors/wycheproof-rsa-pkcs1-2048-sha256.txt"), crypto::rsa::Digest::Sha256, |key, hashed, signature| {
        S::rsa_pkcs1_verify(&key[0], &key[1], crypto::rsa::Digest::Sha256, hashed, signature).is_ok()
    });
}

fn rsa_pss<S: Suite>() {
    signature_cases::<S>(include_str!("vectors/wycheproof-rsa-pss-2048-sha256.txt"), crypto::rsa::Digest::Sha256, |key, hashed, signature| {
        S::rsa_pss_verify(&key[0], &key[1], crypto::rsa::Digest::Sha256, hashed, signature).is_ok()
    });
}

#[test]
fn wycheproof_signatures() {
    knob();
    for_each_suite!(ecdsa_p256);
    for_each_suite!(ecdsa_p384);
    for_each_suite!(rsa_pkcs1);
    for_each_suite!(rsa_pss);
}

fn digest(name: &str) -> crypto::rsa::Digest {
    match name {
        "sha256" => crypto::rsa::Digest::Sha256,
        "sha384" => crypto::rsa::Digest::Sha384,
        "sha512" => crypto::rsa::Digest::Sha512,
        _ => panic!("{name}"),
    }
}

/// OpenSSL's signatures (host-rsa.txt, host-ecdsa-p256.txt): each checks,
/// and with any one bit of it changed, does not.
fn openssl_signatures<S: Suite>() {
    let mut key: Vec<Vec<u8>> = Vec::new();
    let mut count = 0;
    for file in [include_str!("vectors/host-rsa.txt"), include_str!("vectors/host-ecdsa-p256.txt"), include_str!("vectors/host-ecdsa-p384.txt")] {
        for fields in lines(file) {
            if fields[0] == "key" {
                key = fields[1..].iter().map(|field| hex(field)).collect();
                continue;
            }
            let digest = digest(fields[1]);
            let (message, signature) = (hex(fields[2]), hex(fields[3]));
            let hashed = &digest.hash(&message)[..digest.length()];
            let verify = |signature: &[u8]| match fields[0] {
                "pkcs1" => S::rsa_pkcs1_verify(&key[0], &key[1], digest, hashed, signature),
                "pss" => S::rsa_pss_verify(&key[0], &key[1], digest, hashed, signature),
                "ecdsa" if key[0].len() == 32 => S::ecdsa_p256_verify(&array::<64>(&[key[0].as_slice(), &key[1]].concat()).unwrap(), hashed, signature),
                "ecdsa" => S::ecdsa_p384_verify(&array::<96>(&[key[0].as_slice(), &key[1]].concat()).unwrap(), hashed, signature),
                other => panic!("{other}"),
            };
            assert_eq!(verify(&signature), Ok(()), "{}: {} {} by a {}-byte key", S::NAME, fields[0], fields[1], key[0].len());
            let bit = count * 37 % (signature.len() * 8);
            let mut changed = signature.clone();
            changed[bit / 8] ^= 1 << (bit % 8);
            assert!(verify(&changed).is_err(), "{}: {} with bit {bit} changed", S::NAME, fields[0]);
            // The message changed: another hash.
            let other = &digest.hash(&[&message[..], b"!"].concat())[..digest.length()];
            let refused = match fields[0] {
                "pkcs1" => S::rsa_pkcs1_verify(&key[0], &key[1], digest, other, &signature),
                "pss" => S::rsa_pss_verify(&key[0], &key[1], digest, other, &signature),
                _ if key[0].len() == 32 => S::ecdsa_p256_verify(&array::<64>(&[key[0].as_slice(), &key[1]].concat()).unwrap(), other, &signature),
                _ => S::ecdsa_p384_verify(&array::<96>(&[key[0].as_slice(), &key[1]].concat()).unwrap(), other, &signature),
            };
            assert!(refused.is_err());
            count += 1;
        }
    }
    // 4 RSA keys, 3 hashes, 2 messages, 2 paddings; for each curve 3
    // ECDSA keys, 3 hashes, 3 messages.
    assert_eq!(count, 4 * 3 * 2 * 2 + 2 * 3 * 3 * 3);
}

#[test]
fn openssl_signatures_check() {
    knob();
    for_each_suite!(openssl_signatures);
}

/// Signing (tls-3), for each suite: RFC 6979's A.2.5 signatures exactly;
/// OpenSSL's deterministic ones exactly (host-ecdsa-sign.txt); and every
/// message of Wycheproof's P-256 file signed and checked.
fn ecdsa_p256_signing<S: Suite>() {
    let key: [u8; 32] = hex("c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f6721").try_into().unwrap();
    let public: [u8; 64] = hex("60fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb67903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299").try_into().unwrap();
    for (name, message, rs) in [
        ("sha256", "sample", "efd48b2aacb6a8fd1140dd9cd45e81d69d2c877b56aaf991c34d0ea84eaf3716f7cb1c942d657c41d436c7a1b6e29f65f3e900dbb9aff4064dc4ab2f843acda8"),
        ("sha384", "test", "83910e8b48bb0c74244ebdf7f07a1c5413d61472bd941ef3920e623fbccebeb68ddbec54cf8cd5874883841d712142a56a8d0f218f5003cb0296b6b509619f2c"),
        ("sha512", "sample", "8496a60b5e9b47c825488827e0495b0e3fa109ec4568fd3f8d1097678eb97f002362ab1adbe2b8adf9cb9edab740ea6049c028114f2460f96554f61fae3302fe"),
    ] {
        let digest = digest(name);
        let hashed = &digest.hash(message.as_bytes())[..digest.length()];
        assert_eq!(S::ecdsa_p256_sign(&key, hashed, digest).map(|s| s.to_vec()), Ok(hex(rs)), "{}: RFC 6979 {name} {message}", S::NAME);
    }
    let mut count = 0;
    let mut private = [0u8; 32];
    for fields in lines(include_str!("vectors/host-ecdsa-sign.txt")) {
        if fields[0] == "key" {
            private = hex(fields[1]).try_into().unwrap();
            continue;
        }
        let digest = digest(fields[1]);
        let hashed = &digest.hash(&hex(fields[2]))[..digest.length()];
        let signature = S::ecdsa_p256_sign(&private, hashed, digest).unwrap();
        assert_eq!(signature.to_vec(), hex(fields[3]), "{}: OpenSSL's signature", S::NAME);
        let public = crypto::ecdsa::public_p256(&private).unwrap();
        assert_eq!(S::ecdsa_p256_verify(&public, hashed, &crypto::ecdsa::encode_der(&signature)), Ok(()));
        count += 1;
    }
    assert_eq!(count, 4 * 3 * 3);
    // Every message of Wycheproof's P-256 cases, signed with A.2.5's key:
    // each checks, by both suites' verifiers.
    let mut signed = 0;
    for fields in lines(include_str!("vectors/wycheproof-ecdsa-p256-sha256.txt")) {
        if fields[0] != "test" {
            continue;
        }
        let hashed = sha256(&hex(fields[1]));
        let der = crypto::ecdsa::encode_der(&S::ecdsa_p256_sign(&key, &hashed, crypto::rsa::Digest::Sha256).unwrap());
        assert_eq!(Ours::ecdsa_p256_verify(&public, &hashed, &der), Ok(()));
        #[cfg(feature = "audited")]
        assert_eq!(crypto::Audited::ecdsa_p256_verify(&public, &hashed, &der), Ok(()));
        signed += 1;
    }
    assert!(signed > 400);
}

#[test]
fn ecdsa_p256_signs_exactly() {
    knob();
    for_each_suite!(ecdsa_p256_signing);
}

/// ECDH on P-256 (p256-ecdh-1), for each suite: NIST CAVS's KAS ECC CDH
/// primitive cases, Wycheproof's ecdh_secp256r1_ecpoint cases, the
/// Bluetooth Core Specification's sample data, and the refusals.
fn p256_ecdh<S: Suite>() {
    let mut count = 0;
    for fields in lines(include_str!("vectors/nist-ecdh-p256.txt")) {
        let (secret, peer, shared) = (array::<32>(&hex(fields[0])).unwrap(), array::<64>(&hex(fields[1])).unwrap(), hex(fields[2]));
        assert_eq!(S::p256_ecdh(&secret, &peer).map(|z| z.to_vec()), Ok(shared), "{}: NIST case {count}", S::NAME);
        count += 1;
    }
    assert_eq!(count, 25);
    let mut results = Vec::new();
    for fields in lines(include_str!("vectors/wycheproof-ecdh-p256.txt")) {
        let secret = array::<32>(&hex(fields[0])).unwrap();
        let got = match fields[1] {
            "none" => None,
            peer => S::p256_ecdh(&secret, &array::<64>(&hex(peer)).unwrap()).ok(),
        };
        let ok = match fields[3] {
            "valid" => got.map(|z| z.to_vec()) == Some(hex(fields[2])),
            "invalid" => got.is_none(),
            _ => got.is_none_or(|z| z.to_vec() == hex(fields[2])),
        };
        results.push((format!("{} {}", fields[1], fields[3]), ok));
    }
    tally(S::NAME, &results);
    // The Bluetooth Core Specification's P-256 sample data (Vol 3, Part H,
    // Appendix D.1): the two private keys, their public keys, the DHKey.
    // Device A's key is the specification's debug key: an ordinary point
    // to the arithmetic (Bluetooth refuses it by policy, not here).
    let a = array::<32>(&hex("3f49f6d4a3c55f3874c9b3e3d2103f504aff607beb40b7995899b8a6cd3c1abd")).unwrap();
    let b = array::<32>(&hex("55188b3d32f6bb9a900afcfbeed4e72a59cb9ac2f19d7cfb6b4fdd49f47fc5fd")).unwrap();
    let a_public = array::<64>(&hex("20b003d2f297be2c5e2c83a7e9f9a5b9eff49111acf4fddbcc0301480e359de6dc809c49652aeb6d63329abf5a52155c766345c28fed3024741c8ed01589d28b")).unwrap();
    let b_public = array::<64>(&hex("1ea1f0f01faf1d9609592284f19e4c0047b58afd8615a69f559077b22faaa1904c55f33e429dad377356703a9ab85160472d1130e28e36765f89aff915b1214a")).unwrap();
    let dhkey = hex("ec0234a357c8ad05341010a60a397d9b99796b13b4f866f1868d34f373bfa698");
    let g = array::<64>(&crypto::p256::EcPoint::generator().to_bytes().unwrap()).unwrap();
    assert_eq!(S::p256_mul(&g, &a), Ok(a_public), "{}: A's public key", S::NAME);
    assert_eq!(S::p256_mul(&g, &b), Ok(b_public), "{}: B's public key", S::NAME);
    assert_eq!(S::p256_ecdh(&a, &b_public).map(|z| z.to_vec()), Ok(dhkey.clone()), "{}: DHKey from A", S::NAME);
    assert_eq!(S::p256_ecdh(&b, &a_public).map(|z| z.to_vec()), Ok(dhkey), "{}: DHKey from B, with the debug key as the point", S::NAME);
    // Refused: a point off the curve, all zeros (the identity has no x
    // and y), a coordinate of p; a secret of 0, n, or more.
    let mut off = b_public;
    off[63] ^= 1;
    let p = hex("ffffffff00000001000000000000000000000000ffffffffffffffffffffffff");
    let mut big_x = b_public;
    big_x[..32].copy_from_slice(&p);
    let n = array::<32>(&hex("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551")).unwrap();
    for (secret, peer, what) in [(a, off, "off the curve"), (a, [0; 64], "the identity's zeros"), (a, big_x, "x = p"), ([0; 32], b_public, "secret 0"), (n, b_public, "secret n"), ([0xff; 32], b_public, "secret above n")] {
        assert_eq!(S::p256_ecdh(&secret, &peer), Err(Error::BadKey), "{}: {what}", S::NAME);
    }
}

#[test]
fn p256_ecdh_as_the_standards_have_it() {
    knob();
    for_each_suite!(p256_ecdh);
}

/// SEC 1's point formats (p256-points-1): every Wycheproof ECDH case with
/// its public key as given - uncompressed, compressed, or broken - decoded
/// by `EcPoint::from_sec1`, then `ecdh`; the uncompressed ones through
/// `ecdh_uncompressed` too.
#[test]
fn p256_sec1_points_as_wycheproof_has_them() {
    knob();
    use crypto::p256::{ecdh, ecdh_uncompressed, EcPoint};
    let mut results = Vec::new();
    let mut compressed = 0;
    for fields in lines(include_str!("vectors/wycheproof-ecdh-p256-sec1.txt")) {
        let secret = array::<32>(&hex(fields[0])).unwrap();
        let public = if fields[1] == "-" { Vec::new() } else { hex(fields[1]) };
        let got = EcPoint::from_sec1(&public).and_then(|point| ecdh(&secret, &point.to_bytes()?));
        if let Ok(uncompressed) = <[u8; 65]>::try_from(public.as_slice()) {
            assert_eq!(ecdh_uncompressed(&secret, &uncompressed), got, "{}", fields[1]);
        }
        compressed += usize::from(public.len() == 33 && got.is_some());
        let ok = match fields[3] {
            "invalid" => got.is_none(),
            // "valid", and the "acceptable" compressed point, which we take.
            _ => got.map(|z| z.to_vec()) == Some(hex(fields[2])),
        };
        results.push((format!("{} {}", fields[1], fields[3]), ok));
    }
    tally("p256 sec1", &results);
    assert_eq!(compressed, 1, "the one compressed case Wycheproof calls acceptable");
}

/// Round trips: each of NIST's peer points, uncompressed and compressed
/// and back; the generator's compressed form as OpenSSL gives it; and the
/// refusals.
#[test]
fn p256_sec1_round_trips_and_refusals() {
    knob();
    use crypto::p256::{ecdh_uncompressed, EcPoint};
    let mut count = 0;
    for fields in lines(include_str!("vectors/nist-ecdh-p256.txt")) {
        let xy = hex(fields[1]);
        let point = EcPoint::from_bytes(&xy).unwrap();
        let long = point.to_uncompressed().unwrap();
        let short = point.to_compressed().unwrap();
        assert_eq!(long[0], 4);
        assert_eq!(&long[1..], &xy[..]);
        assert_eq!(short[0], 2 | (xy[63] & 1), "the prefix is y's low bit");
        assert_eq!(&short[1..], &xy[..32]);
        assert_eq!(EcPoint::from_sec1(&long).unwrap().to_bytes().unwrap().to_vec(), xy);
        assert_eq!(EcPoint::from_sec1(&short).unwrap().to_bytes().unwrap().to_vec(), xy, "y recovered from x");
        // The other prefix is the other point with this x: -P.
        let mut flipped = short;
        flipped[0] ^= 1;
        assert!(EcPoint::from_sec1(&flipped).unwrap().equal(&point.negate()));
        count += 1;
    }
    assert_eq!(count, 25);
    let g = EcPoint::generator();
    assert_eq!(g.to_compressed().unwrap().to_vec(), hex("036b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296"));
    assert!(EcPoint::generator().multiply(&crypto::p256::Scalar::reduce(&[0])).to_compressed().is_none(), "the identity has no encoding");

    let long = g.to_uncompressed().unwrap();
    let short = g.to_compressed().unwrap();
    let p = hex("ffffffff00000001000000000000000000000000ffffffffffffffffffffffff");
    let mut refused: Vec<(Vec<u8>, &str)> = vec![
        (vec![0], "the identity, 00"),
        (Vec::new(), "nothing"),
        (long[..64].to_vec(), "uncompressed, a byte short"),
        ([&long[..], &[0]].concat(), "uncompressed, a byte more"),
        (short[..32].to_vec(), "compressed, a byte short"),
        ([&short[..], &[0]].concat(), "compressed, a byte more"),
        (long[1..].to_vec(), "x || y with no prefix"),
    ];
    for prefix in [0u8, 1, 5, 6, 7, 0xff] {
        let mut l = long.to_vec();
        l[0] = prefix;
        refused.push((l, "uncompressed with a bad prefix"));
        let mut c = short.to_vec();
        c[0] = prefix;
        refused.push((c, "compressed with a bad prefix"));
    }
    let mut c = short.to_vec();
    c[0] = 4;
    refused.push((c, "33 bytes with 04"));
    let mut l = long.to_vec();
    l[0] = 2;
    refused.push((l, "65 bytes with 02"));
    let mut off = long.to_vec();
    off[64] ^= 1;
    refused.push((off, "uncompressed, off the curve"));
    let mut one = [0u8; 33];
    one[0] = 2;
    one[32] = 1;
    refused.push((one.to_vec(), "compressed x = 1, which has no point"));
    one[0] = 3;
    refused.push((one.to_vec(), "compressed x = 1, odd"));
    refused.push(([&[2u8][..], &p[..]].concat(), "compressed x = p"));
    refused.push(([&[4u8][..], &p[..], &long[33..]].concat(), "uncompressed x = p"));
    refused.push(([&[4u8][..], &long[1..33], &p[..]].concat(), "uncompressed y = p"));
    for (bytes, what) in &refused {
        assert!(EcPoint::from_sec1(bytes).is_none(), "{what}");
    }
    let secret = [7u8; 32];
    let mut bad = long;
    bad[0] = 2;
    assert_eq!(ecdh_uncompressed(&secret, &bad), None, "ecdh_uncompressed: only 04");
    assert!(ecdh_uncompressed(&secret, &long).is_some());
}

/// `p256::keypair`: draws until 1 to n - 1, the public key the ladder's
/// (and BearSSL's) secret * G; two pairs agree by ECDH; a source that
/// never gives a key is given up on after 32 draws.
#[test]
fn p256_keypair() {
    knob();
    use crypto::p256::{ecdh, keypair, EcPoint};
    let n = array::<32>(&hex("ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551")).unwrap();
    let good = array::<32>(&hex("c9afa9d845ba75166b5c215767b1d6934e50c3db36e89b127b8a622b120f6721")).unwrap();
    let mut draws = vec![[0u8; 32], n, [0xff; 32], good].into_iter();
    let mut calls = 0;
    let (key, public) = keypair(&mut || {
        calls += 1;
        draws.next().unwrap()
    })
    .unwrap();
    assert_eq!(calls, 4, "0, n and 2^256 - 1 refused, the fourth taken");
    assert_eq!(key.as_bytes(), &good);
    let g = EcPoint::generator().to_bytes().unwrap();
    assert_eq!(Ours::p256_mul(&g, &good), Ok(public), "ours: secret * G");
    #[cfg(feature = "audited")]
    assert_eq!(crypto::Audited::p256_mul(&g, &good), Ok(public), "BearSSL: secret * G");
    // RFC 6979 A.2.5's key: its public key as the RFC gives it.
    assert_eq!(
        public.to_vec(),
        hex("60fed4ba255a9d31c961eb74c6356d68c049b8923b61fa6ce669622e60f29fb67903fe1008b8bc99a41ae9e95628bc64f2f1b20c2d7e9f5177a3c294d4462299")
    );
    let mut seed = 1u8;
    let mut random = || {
        seed = seed.wrapping_mul(37).wrapping_add(11);
        core::array::from_fn(|i| seed.wrapping_add((i as u8).wrapping_mul(13)))
    };
    let (a, a_public) = keypair(&mut random).unwrap();
    let (b, b_public) = keypair(&mut random).unwrap();
    assert_eq!(ecdh(a.as_bytes(), &b_public), ecdh(b.as_bytes(), &a_public));
    assert!(ecdh(a.as_bytes(), &b_public).is_some());
    assert!(format!("{a:?}") == "SecretKey(..)", "Debug shows no key");
    let mut tries = 0;
    assert!(keypair(&mut || {
        tries += 1;
        [0; 32]
    })
    .is_none());
    assert_eq!(tries, 32);
}

/// `Suite::p256_ecdh_uncompressed` (tls-4), each suite: Wycheproof's
/// uncompressed points as `ecdh` has them; any prefix but 04 refused.
fn p256_ecdh_uncompressed_cases<S: Suite>() {
    let mut count = 0;
    for fields in lines(include_str!("vectors/wycheproof-ecdh-p256-sec1.txt")) {
        let Ok(peer) = <[u8; 65]>::try_from(hex(fields[1]).as_slice()) else { continue };
        let secret = array::<32>(&hex(fields[0])).unwrap();
        let got = S::p256_ecdh_uncompressed(&secret, &peer).ok().map(|z| z.to_vec());
        match fields[3] {
            "valid" => assert_eq!(got, Some(hex(fields[2])), "{}: {}", S::NAME, fields[1]),
            _ => assert_eq!(got, None, "{}: {}", S::NAME, fields[1]),
        }
        let mut other = peer;
        other[0] = 2;
        assert_eq!(S::p256_ecdh_uncompressed(&secret, &other), Err(Error::BadKey));
        count += 1;
    }
    assert_eq!(count, 346, "330 valid, 16 off the curve");
}

#[test]
fn p256_ecdh_uncompressed_as_tls_has_it() {
    knob();
    for_each_suite!(p256_ecdh_uncompressed_cases);
}

/// A field that is the bytes, or "#" and their SHA-256 (vectors.py
/// hashes long outputs that are not inputs).
fn same(field: &str, bytes: &[u8]) -> bool {
    match field.strip_prefix('#') {
        Some(digest) => hex(digest) == sha256(bytes),
        None => hex(field) == bytes,
    }
}

/// The 64-byte seed of `Suite::mlkem768_keypair`: d, then z.
fn seed(d: &str, z: &str) -> [u8; 64] {
    array(&[hex(d), hex(z)].concat()).unwrap()
}

/// ML-KEM-768 (mlkem-1), NIST's ACVP cases, each suite (mlkem-2: ours,
/// and mlkem-native): KeyGen from d and z; Encaps from ek and m; Decaps -
/// a valid ciphertext's key, and a modified one's implicit rejection key;
/// the input checks of ek (each suite's encapsulation refuses it) and of
/// dk (`DecapsulationKey::from_bytes`, the one check both use).
fn mlkem768_nist<S: Suite>() {
    use crypto::mlkem::{self, DecapsulationKey};
    for fields in lines(include_str!("vectors/nist-mlkem768-keygen.txt")) {
        let (dk, ek) = S::mlkem768_keypair(&seed(fields[0], fields[1]));
        assert_eq!(ek.to_vec(), hex(fields[2]), "{}", S::NAME);
        assert_eq!(dk.as_bytes().to_vec(), hex(fields[3]), "{}", S::NAME);
    }
    for fields in lines(include_str!("vectors/nist-mlkem768-encaps.txt")) {
        let (k, c) = S::mlkem768_encapsulate(&array(&hex(fields[0])).unwrap(), &array(&hex(fields[1])).unwrap()).unwrap();
        assert_eq!(c.to_vec(), hex(fields[2]), "{}", S::NAME);
        assert_eq!(k.to_vec(), hex(fields[3]), "{}", S::NAME);
    }
    let mut rejected = 0;
    for fields in lines(include_str!("vectors/nist-mlkem768-decaps.txt")) {
        let dk = DecapsulationKey::from_bytes(&array(&hex(fields[0])).unwrap()).unwrap();
        assert_eq!(S::mlkem768_decapsulate(&dk, &array(&hex(fields[1])).unwrap()).to_vec(), hex(fields[2]), "{}: {}", S::NAME, fields[3]);
        rejected += usize::from(fields[3] == "rejected");
    }
    assert_eq!(rejected, 5);
    for fields in lines(include_str!("vectors/nist-mlkem768-checks.txt")) {
        let passed = match fields[0] {
            "ek" => {
                let ek = array(&hex(fields[1])).unwrap();
                let by_suite = S::mlkem768_encapsulate(&ek, &[1; 32]).is_ok();
                assert_eq!(by_suite, mlkem::check_encapsulation_key(&ek));
                by_suite
            }
            _ => DecapsulationKey::from_bytes(&array(&hex(fields[1])).unwrap()).is_some(),
        };
        assert_eq!(passed, fields[2] == "valid", "{}: {} check", S::NAME, fields[0]);
    }
}

#[test]
fn mlkem768_nist_each_suite() {
    knob();
    for_each_pq_build!(mlkem768_nist);
}

/// Wycheproof's ML-KEM-768 cases, each suite: decapsulation from a seed
/// (random and bit-flipped ciphertexts among them, which must give the
/// implicit rejection key; and lengths that are wrong, which our
/// fixed-size arrays cannot even be given); encapsulation (keys with a
/// coefficient of q or more refused); key generation; and decapsulation
/// keys whose embedded hash or key is wrong, or that would pass a
/// comparison that skipped c1's or c2's last byte.
fn mlkem768_wycheproof<S: Suite>() {
    use crypto::mlkem::{self, DecapsulationKey};
    let mut counts = [0usize; 4];
    for fields in lines(include_str!("vectors/wycheproof-mlkem768.txt")) {
        let (seed, c) = (hex(fields[0]), hex(fields[2]));
        let (Some(seed), Some(c)) = (array::<64>(&seed), array::<{ mlkem::CT }>(&c)) else {
            assert_eq!(fields[4], "invalid", "a length mlkem cannot take, called valid");
            counts[0] += 1;
            continue;
        };
        let (dk, ek) = S::mlkem768_keypair(&seed);
        assert!(same(fields[1], &ek), "{}", S::NAME);
        assert_eq!(S::mlkem768_decapsulate(&dk, &c).to_vec(), hex(fields[3]), "{}", S::NAME);
        assert_eq!(fields[4], "valid");
        counts[1] += 1;
    }
    assert_eq!(counts[..2], [40, 161]);
    for fields in lines(include_str!("vectors/wycheproof-mlkem768-encaps.txt")) {
        let got = array(&hex(fields[1])).and_then(|ek| S::mlkem768_encapsulate(&ek, &array(&hex(fields[0])).unwrap()).ok());
        match fields[4] {
            "valid" => {
                let (k, c) = got.unwrap();
                assert!(same(fields[2], &c), "{}", S::NAME);
                assert_eq!(k.to_vec(), hex(fields[3]), "{}", S::NAME);
                counts[2] += 1;
            }
            _ => assert!(got.is_none(), "{}", S::NAME),
        }
    }
    assert_eq!(counts[2], 133);
    for fields in lines(include_str!("vectors/wycheproof-mlkem768-keygen.txt")) {
        let (dk, ek) = S::mlkem768_keypair(&array(&hex(fields[0])).unwrap());
        assert!(same(fields[1], &ek) && same(fields[2], dk.as_bytes()), "{}", S::NAME);
    }
    for fields in lines(include_str!("vectors/wycheproof-mlkem768-decaps.txt")) {
        let dk = array(&hex(fields[0])).and_then(|dk| DecapsulationKey::from_bytes(&dk));
        let c = array::<{ mlkem::CT }>(&hex(fields[1]));
        match (dk, c, fields[3]) {
            (Some(dk), Some(c), "valid") => assert_eq!(S::mlkem768_decapsulate(&dk, &c).to_vec(), hex(fields[2]), "{}", S::NAME),
            (dk, c, result) => {
                assert_eq!(result, "invalid");
                assert!(dk.is_none() || c.is_none());
                counts[3] += 1;
            }
        }
    }
    assert_eq!(counts[3], 6);
}

#[test]
fn mlkem768_wycheproof_each_suite() {
    knob();
    for_each_pq_build!(mlkem768_wycheproof);
}

/// SHA-3 and SHAKE against hashlib, at lengths around every rate.
#[test]
fn sha3_and_shake() {
    knob();
    use crypto::sha3;
    for fields in lines(include_str!("vectors/host-sha3.txt")) {
        let message = hex(fields[0]);
        assert_eq!(sha3::sha3_256(&[&message]).to_vec(), hex(fields[1]));
        assert_eq!(sha3::sha3_512(&[&message]).to_vec(), hex(fields[2]));
        let mut out = [0u8; 300];
        sha3::shake128(&[&message], &mut out);
        assert_eq!(out.to_vec(), hex(fields[3]));
        sha3::shake256(&[&message], &mut out);
        assert_eq!(out.to_vec(), hex(fields[4]));
    }
}

/// ML-KEM-768 through `Suite`, each suite (ours in both): NIST's
/// encapsulations, and each one decapsulated by a key pair's round trip.
fn mlkem768_through_the_suite<S: Suite>() {
    for fields in lines(include_str!("vectors/nist-mlkem768-encaps.txt")) {
        let ek = array(&hex(fields[0])).unwrap();
        let (k, c) = S::mlkem768_encapsulate(&ek, &array(&hex(fields[1])).unwrap()).unwrap();
        assert_eq!((k.to_vec(), c.to_vec()), (hex(fields[3]), hex(fields[2])));
    }
    let (dk, ek) = S::mlkem768_keypair(&[3; 64]);
    let (k, c) = S::mlkem768_encapsulate(&ek, &[4; 32]).unwrap();
    assert_eq!(S::mlkem768_decapsulate(&dk, &c), k);
    assert_eq!(S::mlkem768_encapsulate(&[0xFF; 1184], &[4; 32]), Err(Error::BadKey));
}

#[test]
fn mlkem768_each_suite() {
    knob();
    for_each_pq_build!(mlkem768_through_the_suite);
}

/// HashML-DSA's function, by vectors.py's name for it.
fn prehash(name: &str) -> crypto::mldsa::PreHash {
    use crypto::mldsa::PreHash::*;
    match name {
        "sha224" => Sha224,
        "sha256" => Sha256,
        "sha384" => Sha384,
        "sha512" => Sha512,
        "sha512_224" => Sha512_224,
        "sha512_256" => Sha512_256,
        "sha3_224" => Sha3_224,
        "sha3_256" => Sha3_256,
        "sha3_384" => Sha3_384,
        "sha3_512" => Sha3_512,
        "shake128" => Shake128,
        "shake256" => Shake256,
        _ => panic!("no hash {name}"),
    }
}

/// A vector's signing (mldsa-1): KIND DATA CONTEXT - pure (the suite's
/// own ML-DSA.Sign), prehash:HASH (HashML-DSA on a digest), internal
/// (Sign_internal on M') or mu (on μ). None: refused.
fn mldsa_sign<S: Suite>(key: &crypto::mldsa::SigningKey, kind: &str, data: &str, context: &str, rnd: &[u8; 32]) -> Option<[u8; crypto::mldsa::SIG]> {
    use crypto::mldsa;
    match kind {
        "pure" => S::mldsa65_sign(key, &hex(data), &hex(context), rnd).ok(),
        "internal" => Some(mldsa::sign_internal(key, &hex(data), rnd)),
        "mu" => Some(mldsa::sign_mu(key, &array(&hex(data)).unwrap(), rnd)),
        _ => mldsa::sign_prehashed(key, prehash(kind.strip_prefix("prehash:").unwrap()), &hex(data), &hex(context), rnd),
    }
}

fn mldsa_verify<S: Suite>(public: &[u8; crypto::mldsa::PK], kind: &str, data: &str, context: &str, signature: &[u8; crypto::mldsa::SIG]) -> bool {
    use crypto::mldsa;
    match kind {
        "pure" => S::mldsa65_verify(public, &hex(data), &hex(context), signature).is_ok(),
        "internal" => mldsa::verify_internal(public, &hex(data), signature),
        "mu" => mldsa::verify_mu(public, &array(&hex(data)).unwrap(), signature),
        _ => mldsa::verify_prehashed(public, prehash(kind.strip_prefix("prehash:").unwrap()), &hex(data), &hex(context), signature),
    }
}

/// ML-DSA-65 (mldsa-1), NIST's ACVP cases, each suite: KeyGen from ξ;
/// SigGen, deterministic and hedged, through each interface (the
/// external one with contexts, HashML-DSA with its twelve functions,
/// the internal one on M' and on μ); SigVer, with signatures whose z,
/// hints or commitment were changed, and changed messages.
fn mldsa65_nist<S: Suite>() {
    use crypto::mldsa::{SigningKey, SIG};
    for fields in lines(include_str!("vectors/nist-mldsa65-keygen.txt")) {
        let (key, public) = S::mldsa65_keypair(&array(&hex(fields[0])).unwrap());
        assert!(same(fields[1], &public) && same(fields[2], key.as_bytes()), "{}: keygen {}", S::NAME, fields[0]);
    }
    let mut kinds = std::collections::BTreeMap::new();
    for fields in lines(include_str!("vectors/nist-mldsa65-sign.txt")) {
        let key = SigningKey::from_bytes(&array(&hex(fields[0])).unwrap()).unwrap();
        let rnd = array(&hex(fields[4])).unwrap_or([0; 32]);
        let signature = mldsa_sign::<S>(&key, fields[1], fields[2], fields[3], &rnd).unwrap();
        assert!(same(fields[5], &signature), "{}: sign {} {}", S::NAME, fields[1], &fields[2][..fields[2].len().min(16)]);
        *kinds.entry(fields[1].split(':').next().unwrap()).or_insert(0) += 1;
    }
    assert_eq!(kinds.into_iter().collect::<Vec<_>>(), [("internal", 30), ("mu", 30), ("prehash", 30), ("pure", 30)]);
    let mut results = [0; 2];
    for fields in lines(include_str!("vectors/nist-mldsa65-verify.txt")) {
        let signature: [u8; SIG] = array(&hex(fields[4])).unwrap();
        let ok = mldsa_verify::<S>(&array(&hex(fields[0])).unwrap(), fields[1], fields[2], fields[3], &signature);
        assert_eq!(ok, fields[5] == "valid", "{}: verify {}", S::NAME, fields[1]);
        results[usize::from(ok)] += 1;
    }
    assert_eq!(results, [48, 12]);
}

#[test]
fn mldsa65_nist_each_suite() {
    knob();
    for_each_pq_build!(mldsa65_nist);
}

/// Wycheproof's ML-DSA-65 cases, each suite. Signing, from a signing key
/// or from a seed: contexts (empty, long, 255 bytes, and one too long,
/// refused), NIST's rejection-case and rejection-count cases on μ, keys
/// of the wrong length, and keys whose s1 or s2 is out of range (refused
/// by `SigningKey::from_bytes`). Verifying: z at and past its bound,
/// hint encodings out of order or too many, changed signatures, wrong
/// lengths of key or signature, and public keys of zeros.
fn mldsa65_wycheproof<S: Suite>() {
    use crypto::mldsa::{SigningKey, PK, SIG, SK};
    let (mut key, mut counts) = (None, [0usize; 4]);
    for fields in lines(include_str!("vectors/wycheproof-mldsa65-sign.txt")) {
        if fields[0] == "key" {
            let bytes = hex(fields[2]);
            key = match fields[1] {
                "sk" => array::<SK>(&bytes).map(|sk| SigningKey::from_bytes(&sk)),
                _ => array::<32>(&bytes).map(|seed| Some(S::mldsa65_keypair(&seed).0)),
            };
            continue;
        }
        let rnd = array(&hex(fields[3])).unwrap_or([0; 32]);
        let signature = match &key {
            Some(Some(key)) => mldsa_sign::<S>(key, fields[0], fields[1], fields[2], &rnd),
            _ => None,
        };
        match fields[5] {
            "valid" => {
                assert!(same(fields[4], &signature.expect("a valid case signs")), "{}: sign {}", S::NAME, fields[1]);
                counts[0] += 1;
            }
            _ => {
                assert!(signature.is_none(), "{}: an invalid case signed", S::NAME);
                counts[1] += 1;
            }
        }
    }
    let mut public = None;
    for fields in lines(include_str!("vectors/wycheproof-mldsa65-verify.txt")) {
        if fields[0] == "key" {
            public = array::<PK>(&hex(fields[2]));
            continue;
        }
        let ok = match (&public, array::<SIG>(&hex(fields[3]))) {
            (Some(public), Some(signature)) => mldsa_verify::<S>(public, fields[0], fields[1], fields[2], &signature),
            _ => false,
        };
        assert_eq!(ok, fields[4] == "valid", "{}: verify {}", S::NAME, &fields[3][..32.min(fields[3].len())]);
        counts[2 + usize::from(ok)] += 1;
    }
    assert_eq!(counts, [174, 9, 131, 79]);
}

#[test]
fn mldsa65_wycheproof_each_suite() {
    knob();
    for_each_pq_build!(mldsa65_wycheproof);
}

/// Each suite's ML-DSA-65 refuses what it must (mldsa-1): a flipped bit
/// anywhere in the signature, the public key or the message, and a
/// wrong context.
fn mldsa65_mutations<S: Suite>() {
    use crypto::mldsa::{PK, SIG};
    let (key, public) = S::mldsa65_keypair(&[42; 32]);
    let message = b"a package, signed".to_vec();
    let signature = S::mldsa65_sign(&key, &message, b"taaj-pkg", &[7; 32]).unwrap();
    assert_eq!(S::mldsa65_verify(&public, &message, b"taaj-pkg", &signature), Ok(()));
    assert_eq!(S::mldsa65_verify(&public, &message, b"taaj-pkh", &signature), Err(Error::Forged));
    assert_eq!(S::mldsa65_verify(&public, &message, b"", &signature), Err(Error::Forged));
    assert_eq!(S::mldsa65_sign(&key, &message, &[0; 256], &[7; 32]), Err(Error::Length));
    // Every byte of the signature (a bit of each), every 7th of the
    // public key, every bit of the message.
    for i in 0..SIG {
        let mut changed = signature;
        changed[i] ^= 1 << (i % 8);
        assert!(S::mldsa65_verify(&public, &message, b"taaj-pkg", &changed).is_err(), "{}: signature byte {i}", S::NAME);
    }
    for i in (0..PK).step_by(7) {
        let mut changed = public;
        changed[i] ^= 1 << (i % 8);
        assert!(S::mldsa65_verify(&changed, &message, b"taaj-pkg", &signature).is_err(), "{}: public key byte {i}", S::NAME);
    }
    for bit in 0..8 * message.len() {
        let mut changed = message.clone();
        changed[bit / 8] ^= 1 << (bit % 8);
        assert!(S::mldsa65_verify(&public, &changed, b"taaj-pkg", &signature).is_err(), "{}: message bit {bit}", S::NAME);
    }
}

#[test]
fn mldsa65_mutations_each_suite() {
    knob();
    for_each_pq_build!(mldsa65_mutations);
}

/// BLAKE2s-256 as a `Hash` (wireguard-1: WireGuard's HMAC and HKDF are
/// over it): RFC 7693's appendix B ("abc"), in two updates and cut
/// short; and HMAC-BLAKE2s as RFC 2104 builds it by hand (64-byte
/// blocks) against `hmac::<Blake2s>`.
#[test]
fn blake2s_as_a_hash() {
    use crypto::blake2::Blake2s;
    use crypto::Hash;
    let mut h = <Blake2s as Hash>::new();
    Hash::update(&mut h, b"a");
    Hash::update(&mut h, b"bc");
    let mut out = [0u8; 32];
    Hash::finish_into(h, &mut out);
    assert_eq!(out.to_vec(), hex("508c5e8c327c14e2e1a72ba34eeb452f37458b209ed63a294d999b4c86675982"));
    let mut short = [0u8; 16];
    let mut h = <Blake2s as Hash>::new();
    Hash::update(&mut h, b"abc");
    Hash::finish_into(h, &mut short);
    assert_eq!(short[..], out[..16]);
    let key = [0x0b; 20];
    let data = b"Hi There";
    let digest = |parts: &[&[u8]]| {
        let mut d = Blake2s::new(32, &[]).unwrap();
        for part in parts {
            d.update(part);
        }
        let mut out = [0u8; 32];
        d.finish_into(&mut out);
        out
    };
    let mut padded = [0u8; 64];
    padded[..20].copy_from_slice(&key);
    let ipad: Vec<u8> = padded.iter().map(|b| b ^ 0x36).collect();
    let opad: Vec<u8> = padded.iter().map(|b| b ^ 0x5c).collect();
    let inner = digest(&[&ipad, data]);
    let want = digest(&[&opad, &inner]);
    let mut got = [0u8; 32];
    crypto::hmac::hmac::<Blake2s>(&key, data, &mut got);
    assert_eq!(got, want);
}
