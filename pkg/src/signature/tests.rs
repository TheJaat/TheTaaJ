//! The signature blocks (J98's version 1, pkgsig-pq-1's hybrid version
//! 2): what each takes and what each refuses.

use super::*;
use crypto::Ours;

const CONTEXT: &str = "TheTaaJ test 1";

fn classic() -> Signer {
    Signer::from_seed::<Ours>(&[7u8; SEED]).unwrap()
}

/// A hybrid key from a seed of `byte`s.
fn hybrid(byte: u8) -> Signer {
    Signer::from_seed::<Ours>(&[byte; SEED_HYBRID]).unwrap()
}

fn signed(key: &Signer) -> Vec<u8> {
    let mut signed = b"some bytes".to_vec();
    signed.extend_from_slice(&sign::<Ours>(CONTEXT, &signed, key, &[3; 32]));
    signed
}

/// The Ed25519 half of a hybrid key, as a key of its own.
fn ed25519_half(key: &Signer) -> PublicKey {
    match key.public::<Ours>() {
        PublicKey::Hybrid(public) => PublicKey::Ed25519(public.ed25519),
        PublicKey::Ed25519(_) => unreachable!(),
    }
}

#[test]
fn keys_from_their_files() {
    assert!(matches!(Signer::from_seed::<Ours>(&[1; 32]), Some(Signer::Ed25519 { .. })));
    assert!(matches!(Signer::from_seed::<Ours>(&[1; 64]), Some(Signer::Hybrid { .. })));
    for length in [0, 31, 33, 63, 65, 96] {
        assert!(Signer::from_seed::<Ours>(&alloc::vec![1; length]).is_none(), "a seed of {length}");
    }
    for key in [classic(), hybrid(9)] {
        let public = key.public::<Ours>();
        assert_eq!(PublicKey::from_bytes(&public.to_bytes()), Some(public.clone()));
        assert_eq!(public.to_bytes().len(), if public.is_hybrid() { PUBLIC_HYBRID } else { PUBLIC });
    }
    for length in [0, 31, 33, PUBLIC_HYBRID - 1, PUBLIC_HYBRID + 1] {
        assert!(PublicKey::from_bytes(&alloc::vec![1; length]).is_none(), "a public key of {length}");
    }
    // The same seed makes the same key, in either suite.
    #[cfg(feature = "audited")]
    assert_eq!(hybrid(9).public::<Ours>(), Signer::from_seed::<crypto::Audited>(&[9; 64]).unwrap().public::<crypto::Audited>());
}

#[test]
fn classic_signed_checked_and_refused() {
    let key = classic();
    let public = key.public::<Ours>();
    let signed = signed(&key);
    assert_eq!(signed.len(), 10 + BLOCK);
    let policy = Policy::AcceptClassic;
    assert_eq!(verify::<Ours>(CONTEXT, &signed, &[public.clone()], policy), Ok((&b"some bytes"[..], public.clone())));
    // Another kind of thing, the same bytes: not good for it.
    assert_eq!(verify::<Ours>("TheTaaJ other 1", &signed, &[public.clone()], policy), Err(Refused::Forged));
    // A key not trusted; none at all.
    assert_eq!(verify::<Ours>(CONTEXT, &signed, &[Signer::from_seed::<Ours>(&[8; 32]).unwrap().public::<Ours>()], policy), Err(Refused::UntrustedKey));
    assert_eq!(verify::<Ours>(CONTEXT, &signed, &[], policy), Err(Refused::UntrustedKey));
    // Every byte changed in turn.
    for at in 0..signed.len() {
        let mut changed = signed.clone();
        changed[at] ^= 1;
        assert!(verify::<Ours>(CONTEXT, &changed, &[public.clone()], policy).is_err(), "byte {at}");
    }
    assert_eq!(verify::<Ours>(CONTEXT, b"short", &[public.clone()], policy), Err(Refused::Unsigned));
    // A version or an algorithm not known, or the two mixed.
    for (version, algorithm) in [(3, 1), (1, 2), (2, 1), (0, 0)] {
        let mut unknown = signed.clone();
        let at = unknown.len() - BLOCK + 4;
        unknown[at] = version;
        unknown[at + 1] = algorithm;
        assert_eq!(verify::<Ours>(CONTEXT, &unknown, &[public.clone()], policy), Err(Refused::Unknown), "{version} {algorithm}");
    }
}

#[test]
fn hybrid_signed_and_checked() {
    let key = hybrid(9);
    let public = key.public::<Ours>();
    let signed = signed(&key);
    assert_eq!(signed.len(), 10 + BLOCK_HYBRID);
    let tail = &signed[signed.len() - BLOCK..];
    assert_eq!((tail[4], tail[5]), (VERSION_HYBRID, ED25519_MLDSA65));
    assert_eq!(&tail[6..38], &public.id::<Ours>());
    for policy in [Policy::AcceptClassic, Policy::RequireHybrid] {
        assert_eq!(verify::<Ours>(CONTEXT, &signed, &[public.clone()], policy), Ok((&b"some bytes"[..], public.clone())));
        // Among other keys, of both kinds.
        let trusted = [classic().public::<Ours>(), hybrid(10).public::<Ours>(), public.clone()];
        assert_eq!(verify::<Ours>(CONTEXT, &signed, &trusted, policy).map(|(_, key)| key), Ok(public.clone()));
    }
    // Another kind of thing: refused by both halves (ML-DSA's context and
    // the message are the kind's).
    assert_eq!(verify::<Ours>("TheTaaJ other 1", &signed, &[public.clone()], Policy::AcceptClassic), Err(Refused::Forged));
    // The other suite checks it, and makes the same deterministic block.
    #[cfg(feature = "audited")]
    {
        use crypto::Audited;
        assert!(verify::<Audited>(CONTEXT, &signed, &[public.clone()], Policy::RequireHybrid).is_ok());
        let audited = Signer::from_seed::<Audited>(&[9; 64]).unwrap();
        assert_eq!(sign::<Audited>(CONTEXT, b"some bytes", &audited, &[0; 32]), sign::<Ours>(CONTEXT, b"some bytes", &key, &[0; 32]));
    }
    // Hedged: another rnd, another ML-DSA signature, as good.
    let other = sign::<Ours>(CONTEXT, b"some bytes", &key, &[4; 32]);
    assert_ne!(other[..mldsa::SIG], signed[10..10 + mldsa::SIG]);
    assert_eq!(other[mldsa::SIG..], signed[10 + mldsa::SIG..], "Ed25519's half is deterministic");
}

#[test]
fn either_half_wrong_is_refused() {
    let key = hybrid(9);
    let public = key.public::<Ours>();
    let signed = signed(&key);
    let trusted = [public.clone()];
    let refused = |bytes: &[u8]| verify::<Ours>(CONTEXT, bytes, &trusted, Policy::AcceptClassic).map(|_| ());
    let ml = 10..10 + mldsa::SIG;
    let ed = signed.len() - 64..signed.len();
    // A bit of either signature.
    for at in [ml.start, ml.start + 1000, ml.end - 1, ed.start, ed.end - 1] {
        let mut changed = signed.clone();
        changed[at] ^= 0x10;
        assert_eq!(refused(&changed), Err(Refused::Forged), "byte {at}");
    }
    // Each half from another hybrid key's block over the same bytes: the
    // other half good, this one not.
    let other = self::signed(&hybrid(10));
    let mut ml_dsa_wrong = signed.clone();
    ml_dsa_wrong[ml.clone()].copy_from_slice(&other[ml.clone()]);
    assert_eq!(refused(&ml_dsa_wrong), Err(Refused::Forged));
    let mut ed25519_wrong = signed.clone();
    ed25519_wrong[ed.clone()].copy_from_slice(&other[ed.clone()]);
    assert_eq!(refused(&ed25519_wrong), Err(Refused::Forged));
    // Each half alone made over other bytes.
    let mut elsewhere = b"other bytes".to_vec();
    elsewhere.extend_from_slice(&sign::<Ours>(CONTEXT, &elsewhere, &key, &[3; 32]));
    let mut mixed = signed.clone();
    mixed[ml.clone()].copy_from_slice(&elsewhere[11..11 + mldsa::SIG]);
    assert_eq!(refused(&mixed), Err(Refused::Forged));
    // Bytes changed all along, the signed bytes and the block's alike
    // (every 97th: each check is an ML-DSA verification).
    for at in (0..signed.len()).step_by(97).chain(signed.len() - BLOCK..signed.len()) {
        let mut changed = signed.clone();
        changed[at] ^= 1;
        assert!(refused(&changed).is_err(), "byte {at}");
    }
}

#[test]
fn classic_only_under_each_policy() {
    let key = classic();
    let public = key.public::<Ours>();
    let signed = signed(&key);
    assert!(verify::<Ours>(CONTEXT, &signed, &[public.clone()], Policy::AcceptClassic).is_ok());
    assert_eq!(verify::<Ours>(CONTEXT, &signed, &[public.clone()], Policy::RequireHybrid), Err(Refused::ClassicOnly));
    // The default is to take it: nothing signed before keeps working.
    assert_eq!(Policy::default(), Policy::AcceptClassic);
}

/// A hybrid block made into a version 1 block: its ML-DSA half taken
/// off, its version and algorithm made 1, and its key id the Ed25519
/// half's - what someone who could forge Ed25519 but not ML-DSA would
/// try.
fn stripped(signed: &[u8], key: &Signer) -> Vec<u8> {
    let body = signed.len() - BLOCK_HYBRID;
    let mut out = signed[..body].to_vec();
    let mut tail = signed[signed.len() - BLOCK..].to_vec();
    tail[4] = VERSION;
    tail[5] = ED25519;
    tail[6..38].copy_from_slice(&ed25519_half(key).id::<Ours>());
    out.extend_from_slice(&tail);
    out
}

#[test]
fn a_stripped_ml_dsa_half_is_refused() {
    let key = hybrid(9);
    let public = key.public::<Ours>();
    let half = ed25519_half(&key);
    let down = stripped(&signed(&key), &key);
    for policy in [Policy::AcceptClassic, Policy::RequireHybrid] {
        let refused = |trusted: &[PublicKey]| verify::<Ours>(CONTEXT, &down, trusted, policy);
        let want = |otherwise: Refused| if policy == Policy::RequireHybrid { Refused::ClassicOnly } else { otherwise };
        // The key trusted is hybrid: its Ed25519 half is not a key trusted.
        assert_eq!(refused(&[public.clone()]), Err(want(Refused::UntrustedKey)));
        // Its Ed25519 half trusted too, alone: the hybrid key still says
        // both are needed.
        assert_eq!(refused(&[public.clone(), half.clone()]), Err(want(Refused::Downgraded)));
        assert_eq!(refused(&[half.clone(), public.clone()]), Err(want(Refused::Downgraded)));
    }
    // Only the Ed25519 half trusted, the hybrid key not at all: the
    // half's signature is over a version 2 message, never good for
    // version 1.
    assert_eq!(verify::<Ours>(CONTEXT, &down, &[half.clone()], Policy::AcceptClassic), Err(Refused::Forged));
    // The block cut to its last 102 bytes, still saying version 2: what
    // was the ML-DSA half is read as the signed bytes' end.
    let signed = signed(&key);
    let mut cut = signed[..10].to_vec();
    cut.extend_from_slice(&signed[signed.len() - BLOCK..]);
    assert!(verify::<Ours>(CONTEXT, &cut, &[public.clone()], Policy::AcceptClassic).is_err());
}

#[test]
fn a_key_id_collision_attempt() {
    let victim = hybrid(9);
    let public = victim.public::<Ours>();
    // One id over both halves: never the Ed25519 half's, and another
    // ML-DSA half with the same Ed25519 half is another key.
    let half = ed25519_half(&victim);
    assert_ne!(public.id::<Ours>(), half.id::<Ours>());
    let PublicKey::Hybrid(halves) = public.clone() else { unreachable!() };
    let attacker = hybrid(10);
    let PublicKey::Hybrid(attackers) = attacker.public::<Ours>() else { unreachable!() };
    let spliced = PublicKey::Hybrid(Box::new(HybridPublic { ed25519: halves.ed25519, mldsa: attackers.mldsa }));
    assert_ne!(spliced.id::<Ours>(), public.id::<Ours>());
    // The attacker's own block, given the victim's id: checked with the
    // victim's key, so both halves fail.
    let mut forged = signed(&attacker);
    let at = forged.len() - BLOCK + 6;
    forged[at..at + 32].copy_from_slice(&public.id::<Ours>());
    assert_eq!(verify::<Ours>(CONTEXT, &forged, &[public.clone()], Policy::AcceptClassic), Err(Refused::Forged));
    // The victim's id in a version 1 block, and an Ed25519 key's id in a
    // version 2 block: an id is looked for among keys of its block's
    // kind only.
    let mut classic_with_hybrid_id = signed(&classic());
    let at = classic_with_hybrid_id.len() - BLOCK + 6;
    classic_with_hybrid_id[at..at + 32].copy_from_slice(&public.id::<Ours>());
    assert_eq!(verify::<Ours>(CONTEXT, &classic_with_hybrid_id, &[public.clone()], Policy::AcceptClassic), Err(Refused::UntrustedKey));
    let classic_key = classic().public::<Ours>();
    let mut hybrid_with_classic_id = signed(&victim);
    let at = hybrid_with_classic_id.len() - BLOCK + 6;
    hybrid_with_classic_id[at..at + 32].copy_from_slice(&classic_key.id::<Ours>());
    assert_eq!(verify::<Ours>(CONTEXT, &hybrid_with_classic_id, &[classic_key, public.clone()], Policy::AcceptClassic), Err(Refused::UntrustedKey));
}

#[test]
fn signed_from_a_digest() {
    for key in [classic(), hybrid(9)] {
        assert_eq!(
            sign_digest::<Ours>(CONTEXT, &Ours::sha256(b"some bytes"), &key, &[3; 32]),
            sign::<Ours>(CONTEXT, b"some bytes", &key, &[3; 32])
        );
    }
    assert!(valid_context(CONTEXT) && valid_context(" ") && valid_context(&"x".repeat(CONTEXT_MAX)));
    for bad in ["", "tab\there", "nul\0", "\u{e9}t\u{e9}"] {
        assert!(!valid_context(bad), "{bad:?}");
    }
    assert!(!valid_context(&"x".repeat(CONTEXT_MAX + 1)));
}

#[test]
fn a_block_not_the_length_its_tail_says_is_refused() {
    // check_block is given the block alone (a streamed package, J99): one
    // with bytes before it, or cut short, is not a block.
    let digest = Ours::sha256(b"some bytes");
    for key in [classic(), hybrid(9)] {
        let trusted = [key.public::<Ours>()];
        let block = sign::<Ours>(CONTEXT, b"some bytes", &key, &[3; 32]);
        assert!(check_block::<Ours>(CONTEXT, &digest, &block, &trusted, Policy::AcceptClassic).is_ok());
        let longer = [&[0u8][..], &block].concat();
        assert_eq!(check_block::<Ours>(CONTEXT, &digest, &longer, &trusted, Policy::AcceptClassic), Err(Refused::Unsigned));
        if block.len() > BLOCK {
            let shorter = &block[1..];
            assert_eq!(check_block::<Ours>(CONTEXT, &digest, shorter, &trusted, Policy::AcceptClassic), Err(Refused::Unsigned));
        }
    }
}
