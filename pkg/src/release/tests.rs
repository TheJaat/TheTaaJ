use super::*;
use crate::signature::{SEED, SEED_HYBRID};
use alloc::vec;
use crypto::Ours;

fn classic(byte: u8) -> Signer {
    Signer::from_seed::<Ours>(&[byte; SEED]).unwrap()
}

fn hybrid(byte: u8) -> Signer {
    Signer::from_seed::<Ours>(&[byte; SEED_HYBRID]).unwrap()
}

fn public(key: &Signer) -> PublicKey {
    key.public::<Ours>()
}

#[test]
fn a_certificate_opens_with_its_root_and_carries_the_intermediate() {
    for (root, intermediate) in [(hybrid(1), hybrid(2)), (classic(3), classic(4)), (hybrid(5), classic(6))] {
        let bytes = certify::<Ours>("2027.1", &public(&intermediate), &root, &[9; 32]).unwrap();
        let (certificate, by) = open_certificate::<Ours>(&bytes, &[public(&root)], Policy::AcceptClassic).unwrap();
        assert_eq!(certificate, Certificate { line: "2027.1".into(), key: public(&intermediate) });
        assert_eq!(by, public(&root));
        // Its text read back is the text it was made from.
        assert_eq!(Certificate::parse(&certificate.text()).unwrap(), certificate);
    }
}

#[test]
fn a_certificate_by_another_key_or_changed_is_refused() {
    let root = hybrid(1);
    let bytes = certify::<Ours>("main", &public(&hybrid(2)), &root, &[9; 32]).unwrap();
    assert_eq!(open_certificate::<Ours>(&bytes, &[public(&hybrid(7))], Policy::AcceptClassic), Err(Refusal::Signature(Refused::UntrustedKey)));
    // The intermediate's own key is no root: a key cannot certify itself.
    let own = certify::<Ours>("main", &public(&hybrid(2)), &hybrid(2), &[9; 32]).unwrap();
    assert!(open_certificate::<Ours>(&own, &[public(&root)], Policy::AcceptClassic).is_err());
    // One byte of the key changed: forged.
    let mut changed = bytes.clone();
    let at = "TheTaaJ key 1\nline main\nkey ".len();
    changed[at] = if changed[at] == b'0' { b'1' } else { b'0' };
    assert_eq!(open_certificate::<Ours>(&changed, &[public(&root)], Policy::AcceptClassic), Err(Refusal::Signature(Refused::Forged)));
    // A programs list's context is not a certificate's, whatever its bytes.
    let text = Certificate { line: "main".into(), key: public(&hybrid(2)) }.text().into_bytes();
    let mut other = text.clone();
    other.extend_from_slice(&signature::sign::<Ours>(crate::programs::CONTEXT, &text, &root, &[9; 32]));
    assert_eq!(open_certificate::<Ours>(&other, &[public(&root)], Policy::AcceptClassic), Err(Refusal::Signature(Refused::Forged)));
    // A classic root under a hybrid policy.
    let by_classic = certify::<Ours>("main", &public(&hybrid(2)), &classic(3), &[9; 32]).unwrap();
    assert_eq!(open_certificate::<Ours>(&by_classic, &[public(&classic(3))], Policy::RequireHybrid), Err(Refusal::Signature(Refused::ClassicOnly)));
    // Too big.
    assert_eq!(open_certificate::<Ours>(&vec![0; CERTIFICATE_MAX + 1], &[public(&root)], Policy::AcceptClassic), Err(Refusal::TooBig));
}

#[test]
fn a_certificate_s_text_is_read_strictly() {
    let key = hex(&public(&classic(4)).to_bytes());
    assert!(Certificate::parse(&alloc::format!("TheTaaJ key 1\nline main\nkey {key}\n")).is_ok());
    for bad in [
        alloc::format!("TheTaaJ key 1\nline main\nkey {key}"),
        alloc::format!("TheTaaJ key 2\nline main\nkey {key}\n"),
        alloc::format!("TheTaaJ key 1\nline Main\nkey {key}\n"),
        alloc::format!("TheTaaJ key 1\nline \nkey {key}\n"),
        alloc::format!("TheTaaJ key 1\nline main\nkey {}\n", key.to_uppercase()),
        alloc::format!("TheTaaJ key 1\nline main\nkey {}\n", &key[..62]),
        alloc::format!("TheTaaJ key 1\nline main\nkey {key}0\n"), // a digit more: odd, not a key and a half byte
        alloc::format!("TheTaaJ key 1\nkey {key}\nline main\n"),
        alloc::format!("TheTaaJ key 1\nline main\nkey {key}\nline other\n"),
    ] {
        assert!(Certificate::parse(&bad).is_err(), "{bad:?}");
    }
    assert!(certify::<Ours>("-dash", &public(&classic(4)), &classic(3), &[9; 32]).is_none());
    assert!(certify::<Ours>(&"a".repeat(LINE_MAX + 1), &public(&classic(4)), &classic(3), &[9; 32]).is_none());
    assert!(valid_line(&"a".repeat(LINE_MAX)));
}

#[test]
fn trusted_keys_are_the_direct_ones_and_the_certified_ones_never_a_root() {
    let (root, line1, line2, dev) = (hybrid(1), hybrid(2), hybrid(3), hybrid(4));
    let c1 = certify::<Ours>("2027.1", &public(&line1), &root, &[9; 32]).unwrap();
    let c2 = certify::<Ours>("2027.2", &public(&line2), &root, &[9; 32]).unwrap();
    let got = trusted::<Ours>(&[public(&dev)], &[public(&root)], &[&c1, &c2], None, Policy::RequireHybrid);
    assert_eq!(got.keys, vec![public(&dev), public(&line1), public(&line2)]);
    assert!(got.refused.is_empty() && got.revoked_refused.is_none());
    assert!(!got.keys.contains(&public(&root)), "a root certifies; it signs for nobody");
    // No roots: no certificate taken, each said why.
    let none = trusted::<Ours>(&[], &[], &[&c1], None, Policy::RequireHybrid);
    assert!(none.keys.is_empty());
    assert_eq!(none.refused, vec![(0, Refusal::Signature(Refused::UntrustedKey))]);
    // The same certificate twice gives the key once.
    let twice = trusted::<Ours>(&[], &[public(&root)], &[&c1, &c1], None, Policy::RequireHybrid);
    assert_eq!(twice.keys, vec![public(&line1)]);
}

#[test]
fn a_revoked_list_takes_keys_and_roots_away() {
    let (root, line1, line2, dev) = (hybrid(1), hybrid(2), hybrid(3), classic(4));
    let c1 = certify::<Ours>("2027.1", &public(&line1), &root, &[9; 32]).unwrap();
    let c2 = certify::<Ours>("2027.2", &public(&line2), &root, &[9; 32]).unwrap();
    let revoked = revoke::<Ours>(&[public(&line1).id::<Ours>()], &root, &[9; 32]).unwrap();
    let got = trusted::<Ours>(&[public(&dev)], &[public(&root)], &[&c1, &c2], Some(&revoked), Policy::AcceptClassic);
    assert_eq!(got.keys, vec![public(&dev), public(&line2)]);
    assert_eq!(got.refused, vec![(0, Refusal::Revoked)]);
    // A direct key it names goes too.
    let dev_revoked = revoke::<Ours>(&[public(&dev).id::<Ours>()], &root, &[9; 32]).unwrap();
    let got = trusted::<Ours>(&[public(&dev)], &[public(&root)], &[&c1], Some(&dev_revoked), Policy::AcceptClassic);
    assert_eq!(got.keys, vec![public(&line1)]);
    // A root it names certifies nothing; another root still does.
    let root2 = hybrid(5);
    let c3 = certify::<Ours>("2028.1", &public(&line2), &root2, &[9; 32]).unwrap();
    let root_revoked = revoke::<Ours>(&[public(&root).id::<Ours>()], &root2, &[9; 32]).unwrap();
    let got = trusted::<Ours>(&[], &[public(&root), public(&root2)], &[&c1, &c3], Some(&root_revoked), Policy::AcceptClassic);
    assert_eq!(got.keys, vec![public(&line2)]);
    assert_eq!(got.refused, vec![(0, Refusal::Revoked)]);
}

#[test]
fn a_revoked_list_that_does_not_check_leaves_no_certified_key() {
    let (root, line1, dev) = (hybrid(1), hybrid(2), classic(4));
    let c1 = certify::<Ours>("2027.1", &public(&line1), &root, &[9; 32]).unwrap();
    // Signed by the intermediate, not a root: not a revoked list at all.
    let by_line = revoke::<Ours>(&[], &line1, &[9; 32]).unwrap();
    let got = trusted::<Ours>(&[public(&dev)], &[public(&root)], &[&c1], Some(&by_line), Policy::AcceptClassic);
    assert_eq!(got.keys, vec![public(&dev)], "the development key stays; no certificate is taken");
    assert_eq!(got.revoked_refused, Some(Refusal::Signature(Refused::UntrustedKey)));
    assert_eq!(got.refused, vec![(0, Refusal::Signature(Refused::UntrustedKey))]);
    // An empty list by the root: nothing revoked.
    let empty = revoke::<Ours>(&[], &root, &[9; 32]).unwrap();
    let got = trusted::<Ours>(&[], &[public(&root)], &[&c1], Some(&empty), Policy::AcceptClassic);
    assert_eq!(got.keys, vec![public(&line1)]);
}

#[test]
fn a_revoked_list_s_text_is_read_strictly() {
    let (a, b) = ([1u8; 32], [2u8; 32]);
    let root = classic(3);
    let bytes = revoke::<Ours>(&[b, a, b], &root, &[9; 32]).unwrap();
    assert_eq!(open_revoked::<Ours>(&bytes, &[public(&root)], Policy::AcceptClassic), Ok(vec![a, b]), "sorted, once each");
    let line = |id: &[u8; 32]| alloc::format!("key {}\n", hex(id));
    assert!(parse_revoked(&alloc::format!("TheTaaJ revoked keys 1\n{}{}", line(&a), line(&b))).is_ok());
    assert!(parse_revoked("TheTaaJ revoked keys 1\n").is_ok());
    for bad in [
        alloc::format!("TheTaaJ revoked keys 1\n{}{}", line(&b), line(&a)),
        alloc::format!("TheTaaJ revoked keys 1\n{}{}", line(&a), line(&a)),
        alloc::format!("TheTaaJ revoked keys 2\n{}", line(&a)),
        alloc::format!("TheTaaJ revoked keys 1\nkey {}\n", &hex(&a)[..62]),
        alloc::format!("TheTaaJ revoked keys 1\nkey {}0\n", hex(&a)),
        String::from("TheTaaJ revoked keys 1"),
    ] {
        assert!(parse_revoked(&bad).is_err(), "{bad:?}");
    }
    let many: Vec<[u8; 32]> = (0..=REVOKED_KEYS_MAX as u32).map(|n| { let mut id = [0u8; 32]; id[..4].copy_from_slice(&n.to_be_bytes()); id }).collect();
    assert!(revoke::<Ours>(&many, &root, &[9; 32]).is_none());
    assert!(revoke::<Ours>(&many[..REVOKED_KEYS_MAX], &root, &[9; 32]).is_some());
}

/// Each refusal says why in words (pkg prints them as they are).
#[test]
fn a_refusal_says_why() {
    assert_eq!(Refusal::TooBig.to_string(), "larger than it may be");
    assert_eq!(Refusal::Format("not text").to_string(), "not in its format: not text");
    assert_eq!(Refusal::Revoked.to_string(), "its key is revoked");
    let signature = Refusal::Signature(Refused::UntrustedKey).to_string();
    assert_eq!(signature, crate::Error::Signature(Refused::UntrustedKey).to_string());
    assert!(!signature.is_empty());
}

/// A revoked list names at most REVOKED_KEYS_MAX keys: one more is
/// neither made nor read.
#[test]
fn a_revoked_list_names_at_most_its_most_keys() {
    let id = |n: usize| {
        let mut id = [0u8; 32];
        id[..8].copy_from_slice(&(n as u64).to_be_bytes());
        id
    };
    let root = hybrid(1);
    let most: Vec<[u8; 32]> = (0..REVOKED_KEYS_MAX).map(id).collect();
    let bytes = revoke::<Ours>(&most, &root, &[9; 32]).unwrap();
    assert_eq!(open_revoked::<Ours>(&bytes, &[public(&root)], Policy::AcceptClassic).unwrap(), most);
    // The same id twice is one key.
    let mut twice = most.clone();
    twice.push(id(0));
    let once = revoke::<Ours>(&twice, &root, &[9; 32]).unwrap();
    assert_eq!(open_revoked::<Ours>(&once, &[public(&root)], Policy::AcceptClassic).unwrap(), most);
    let mut over = most.clone();
    over.push(id(REVOKED_KEYS_MAX));
    assert_eq!(revoke::<Ours>(&over, &root, &[9; 32]), None);
    let mut text = alloc::format!("{REVOKED}\n");
    for id in &over {
        text.push_str(&alloc::format!("key {}\n", hex(id)));
    }
    assert_eq!(parse_revoked(&text), Err(Refusal::TooBig));
    // A list longer than REVOKED_MAX bytes is refused before its
    // signature is looked at (a good signature after it changes nothing).
    let mut long = vec![b'k'; REVOKED_MAX + 1 - bytes.len()];
    long.extend_from_slice(&bytes);
    assert_eq!(open_revoked::<Ours>(&long, &[public(&root)], Policy::AcceptClassic), Err(Refusal::TooBig));
    // At REVOKED_MAX bytes it is read, and refused by its signature.
    assert!(matches!(open_revoked::<Ours>(&long[1..], &[public(&root)], Policy::AcceptClassic), Err(Refusal::Signature(_))));
}
