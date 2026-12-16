use super::*;
use crate::signature::{SEED, SEED_HYBRID};
use alloc::string::ToString;
use alloc::vec;
use crypto::Ours;

fn classic(byte: u8) -> Signer {
    Signer::from_seed::<Ours>(&[byte; SEED]).unwrap()
}

fn hybrid(byte: u8) -> Signer {
    Signer::from_seed::<Ours>(&[byte; SEED_HYBRID]).unwrap()
}

fn program(name: &str, body: &[u8]) -> Program {
    Program { name: name.to_string(), size: body.len() as u64, sha256: crypto::sha2::sha256(body) }
}

fn list() -> Programs {
    Programs::new(vec![program("pkg", b"pkg's code"), program("cat", b"cat's code"), program("ls", b"ls's code")]).unwrap()
}

#[test]
fn a_signed_list_opens_with_its_key_and_says_which_programs_are_signed() {
    for key in [classic(1), hybrid(2)] {
        let bytes = build::<Ours>(&list(), &key, &[9; 32]);
        let opened = open::<Ours>(&bytes, &[key.public::<Ours>()], Policy::AcceptClassic).unwrap();
        assert_eq!(opened, list());
        let names: Vec<&str> = opened.programs.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["cat", "ls", "pkg"], "sorted");
        assert_eq!(opened.check("cat", 10, &crypto::sha2::sha256(b"cat's code")), Verdict::Signed);
        assert_eq!(opened.check("cat", 10, &crypto::sha2::sha256(b"cat's c0de")), Verdict::Changed);
        assert_eq!(opened.check("cat", 11, &crypto::sha2::sha256(b"cat's code!")), Verdict::OtherSize);
        assert_eq!(opened.check("dog", 10, &[0; 32]), Verdict::NotListed);
        assert_eq!(opened.size_ok("ls", 9), Verdict::Signed);
        assert_eq!(opened.size_ok("ls", 8), Verdict::OtherSize);
    }
}

#[test]
fn a_list_signed_by_another_key_or_changed_or_unsigned_is_refused() {
    let key = hybrid(2);
    let trusted = [key.public::<Ours>()];
    let other = build::<Ours>(&list(), &hybrid(3), &[9; 32]);
    assert_eq!(open::<Ours>(&other, &trusted, Policy::AcceptClassic), Err(Refusal::Signature(Refused::UntrustedKey)));
    let mut changed = build::<Ours>(&list(), &key, &[9; 32]);
    let at = changed.iter().position(|&b| b == b'p').unwrap() + 30;
    changed[at] ^= 1;
    assert_eq!(open::<Ours>(&changed, &trusted, Policy::AcceptClassic), Err(Refusal::Signature(Refused::Forged)));
    assert_eq!(open::<Ours>(list().text().as_bytes(), &trusted, Policy::AcceptClassic), Err(Refusal::Signature(Refused::Unsigned)));
    // Ed25519 alone, where the policy wants both halves.
    let old = classic(1);
    let classic_signed = build::<Ours>(&list(), &old, &[9; 32]);
    assert_eq!(open::<Ours>(&classic_signed, &[old.public::<Ours>()], Policy::RequireHybrid), Err(Refusal::Signature(Refused::ClassicOnly)));
    // Another context: a repository index's signature is not a list's.
    let mut index_signed = list().text().into_bytes();
    let block = signature::sign::<Ours>(crate::repo::CONTEXT, &index_signed, &key, &[9; 32]);
    index_signed.extend_from_slice(&block);
    assert!(open::<Ours>(&index_signed, &trusted, Policy::AcceptClassic).is_err());
}

#[test]
fn a_list_not_this_format_is_refused() {
    let h = "0".repeat(64);
    for bad in [
        String::new(),
        "TheTaaJ programs 1".to_string(),                                        // last line not ended
        "TheTaaJ repository 1\n".to_string(),                                    // another magic
        alloc::format!("TheTaaJ programs 1\nprogram ls 9 {h}\nprogram cat 9 {h}\n"), // not sorted
        alloc::format!("TheTaaJ programs 1\nprogram ls 9 {h}\nprogram ls 9 {h}\n"),  // twice
        alloc::format!("TheTaaJ programs 1\nprogram ../x 9 {h}\n"),               // a path
        alloc::format!("TheTaaJ programs 1\nprogram .hidden 9 {h}\n"),
        alloc::format!("TheTaaJ programs 1\nprogram signed 9 {h}\n"),             // the list itself
        alloc::format!("TheTaaJ programs 1\nprogram ls 09 {h}\n"),                // a leading zero
        alloc::format!("TheTaaJ programs 1\nprogram ls 9 {}\n", "A".repeat(64)),  // upper case
        alloc::format!("TheTaaJ programs 1\nprogram ls 9 {h} extra\n"),
        alloc::format!("TheTaaJ programs 1\n\nprogram ls 9 {h}\n"),               // a blank line
    ] {
        assert!(Programs::parse(&bad).is_err(), "{bad:?}");
    }
    // An empty list is a list: nothing is signed.
    assert_eq!(Programs::parse("TheTaaJ programs 1\n"), Ok(Programs::default()));
    assert!(open::<Ours>(&vec![0; LIST_MAX + 1], &[], Policy::AcceptClassic) == Err(Refusal::TooBig));
}

#[test]
fn new_refuses_names_twice_and_names_not_allowed() {
    assert!(Programs::new(vec![program("ls", b"a"), program("ls", b"b")]).is_none());
    assert!(Programs::new(vec![program("a/b", b"a")]).is_none());
    assert!(Programs::new(vec![program("signed", b"a")]).is_none());
    assert!(Programs::new(vec![program(&"x".repeat(NAME_MAX + 1), b"a")]).is_none());
    assert!(Programs::new(vec![program("c++filt", b"a"), program("x86_64-ld", b"b"), program("Xvfb.1", b"c")]).is_some());
    // What new makes, parse reads back.
    let made = list();
    assert_eq!(Programs::parse(&made.text()), Ok(made));
}

#[test]
fn a_list_of_more_programs_than_allowed_is_too_big() {
    let h = "0".repeat(64);
    let mut text = String::from("TheTaaJ programs 1\n");
    for i in 0..PROGRAMS_MAX {
        text.push_str(&alloc::format!("program p{i:05} 9 {h}\n"));
    }
    assert_eq!(Programs::parse(&text).map(|list| list.programs.len()), Ok(PROGRAMS_MAX), "the most allowed");
    text.push_str(&alloc::format!("program p{PROGRAMS_MAX:05}x 9 {h}\n"));
    assert_eq!(Programs::parse(&text), Err(Refusal::TooBig));
}

#[test]
fn refusals_and_verdicts_say_what_they_are() {
    // What pkg prints (`pkg programs`, the loader's refusal): each its own words.
    assert_eq!(Refusal::Signature(Refused::Unsigned).to_string(), crate::Error::Signature(Refused::Unsigned).to_string());
    assert_eq!(Refusal::TooBig.to_string(), "larger than a list of programs may be");
    assert_eq!(Refusal::Format("a blank line").to_string(), "not a list of programs: a blank line");
    let said: Vec<String> = [Verdict::Signed, Verdict::NotListed, Verdict::OtherSize, Verdict::Changed].iter().map(|v| v.to_string()).collect();
    assert_eq!(said, ["signed", "not in the signed list", "not the size the signed list says", "changed since it was signed"]);
}
