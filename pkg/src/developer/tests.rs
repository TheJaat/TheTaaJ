use super::*;
use crate::signature::{Refused, SEED, SEED_HYBRID};
use alloc::string::ToString;
use alloc::vec;
use crypto::Ours;

fn classic(byte: u8) -> Signer {
    Signer::from_seed::<Ours>(&[byte; SEED]).unwrap()
}

fn hybrid(byte: u8) -> Signer {
    Signer::from_seed::<Ours>(&[byte; SEED_HYBRID]).unwrap()
}

fn program(name: &str, body: &[u8], uses: &[(&'static str, &'static str)]) -> UserProgram {
    UserProgram { program: Program { name: name.to_string(), size: body.len() as u64, sha256: crypto::sha2::sha256(body) }, uses: uses.to_vec() }
}

fn list(user: &str) -> UserPrograms {
    UserPrograms::new(
        user,
        vec![
            program("hello", b"hello's code", &[("files", "files"), ("tmp", "tmp")]),
            program("count", b"count's code", &[("files", "files.look")]),
            program("quiet", b"quiet's code", &[]),
        ],
    )
    .unwrap()
}

#[test]
fn a_users_list_opens_with_their_key_and_gives_each_program_its_names() {
    for key in [classic(1), hybrid(2)] {
        let bytes = build::<Ours>(&list("bob"), &key, &[9; 32]);
        let opened = open::<Ours>(&bytes, "bob", &key.public::<Ours>(), Policy::AcceptClassic).unwrap();
        assert_eq!(opened, list("bob"));
        assert_eq!(opened.check("hello", 12, &crypto::sha2::sha256(b"hello's code")), Ok(&[("files", "files"), ("tmp", "tmp")][..]));
        assert_eq!(opened.check("count", 12, &crypto::sha2::sha256(b"count's code")), Ok(&[("files", "files.look")][..]));
        assert_eq!(opened.check("quiet", 12, &crypto::sha2::sha256(b"quiet's code")), Ok(&[][..]));
        assert_eq!(opened.check("hello", 12, &crypto::sha2::sha256(b"hello's c0de")), Err(Verdict::Changed));
        assert_eq!(opened.check("hello", 13, &[0; 32]), Err(Verdict::OtherSize));
        assert_eq!(opened.check("mnt", 12, &[0; 32]), Err(Verdict::NotListed));
    }
    assert!(list("bob").text().starts_with("TheTaaJ user programs 1 bob\nprogram count 12 "));
    assert!(list("bob").text().contains(" files,tmp\n") && list("bob").text().contains(" files=files.look\n") && list("bob").text().ends_with(" -\n"));
}

#[test]
fn the_ring_signs_the_same_block_as_a_signer_given_the_digest() {
    // devsign signs through keyd's SignBlock: the digest and context are
    // what `build` signs, so the block is the same for the same key.
    let key = classic(1);
    let block = signature::sign_digest::<Ours>(CONTEXT, &digest::<Ours>(&list("bob")), &key, &[0; 32]);
    let mut bytes = list("bob").text().into_bytes();
    bytes.extend_from_slice(&block);
    assert_eq!(bytes, build::<Ours>(&list("bob"), &key, &[0; 32]));
}

#[test]
fn another_users_list_another_key_or_a_system_list_is_refused() {
    let key = hybrid(2);
    let bob = build::<Ours>(&list("bob"), &key, &[9; 32]);
    // Bob's list in ann's home, even were ann's key the same.
    assert_eq!(open::<Ours>(&bob, "ann", &key.public::<Ours>(), Policy::AcceptClassic), Err(Refusal::Format("another user's list")));
    assert_eq!(open::<Ours>(&bob, "bob", &hybrid(3).public::<Ours>(), Policy::AcceptClassic), Err(Refusal::Signature(Refused::UntrustedKey)));
    let mut changed = bob.clone();
    let at = changed.iter().position(|&b| b == b'\n').unwrap() + 20;
    changed[at] ^= 1;
    assert_eq!(open::<Ours>(&changed, "bob", &key.public::<Ours>(), Policy::AcceptClassic), Err(Refusal::Signature(Refused::Forged)));
    // A system list, signed with the same key, is not a user's list ...
    let system = programs::Programs::new(vec![list("bob").programs[0].program.clone()]).unwrap();
    let system_signed = programs::build::<Ours>(&system, &key, &[9; 32]);
    assert!(open::<Ours>(&system_signed, "bob", &key.public::<Ours>(), Policy::AcceptClassic).is_err());
    // ... nor a user's list a system one: /bin/signed made with a developer key.
    assert!(programs::open::<Ours>(&bob, &[key.public::<Ours>()], Policy::AcceptClassic).is_err());
    // A user's text signed with the system context.
    let mut wrong_context = list("bob").text().into_bytes();
    let block = signature::sign::<Ours>(programs::CONTEXT, &wrong_context, &key, &[9; 32]);
    wrong_context.extend_from_slice(&block);
    assert_eq!(open::<Ours>(&wrong_context, "bob", &key.public::<Ours>(), Policy::AcceptClassic), Err(Refusal::Signature(Refused::Forged)));
    // Ed25519 alone, where the policy wants both halves.
    let old = classic(1);
    let classic_signed = build::<Ours>(&list("bob"), &old, &[9; 32]);
    assert_eq!(open::<Ours>(&classic_signed, "bob", &old.public::<Ours>(), Policy::RequireHybrid), Err(Refusal::Signature(Refused::ClassicOnly)));
    assert_eq!(open::<Ours>(&vec![0; programs::LIST_MAX + 1], "bob", &old.public::<Ours>(), Policy::AcceptClassic), Err(Refusal::TooBig));
}

#[test]
fn a_name_that_administers_is_never_in_a_list() {
    for (given, from) in [("mnt", "mnt"), ("files", "mnt"), ("keyring.admin", "keyring.admin"), ("packages", "packages"), ("net", "net.admin"), ("files", "init.services")] {
        assert!(uses(&[(given, from)]).is_err(), "{given} from {from}");
        assert!(UserPrograms::new("bob", vec![UserProgram { program: list("bob").programs[0].program.clone(), uses: vec![] }]).is_some());
    }
    assert_eq!(uses(&[("files", "files"), ("mnt", "mnt.look")]), Err("mnt"));
    assert_eq!(uses(&[("files", "files"), ("files", "files.look")]), Err("files"), "a name twice");
    assert_eq!(uses(&[("files", "files.look"), ("tmp", "tmp.look"), ("windows", "windows")]), Ok(vec![("files", "files.look"), ("tmp", "tmp.look"), ("windows", "windows")]));
    let h = "0".repeat(64);
    for bad in [
        alloc::format!("TheTaaJ user programs 1 bob\nprogram x 9 {h} mnt\n"),
        alloc::format!("TheTaaJ user programs 1 bob\nprogram x 9 {h} files=mnt\n"),
        alloc::format!("TheTaaJ user programs 1 bob\nprogram x 9 {h} files,files\n"),
        alloc::format!("TheTaaJ user programs 1 bob\nprogram x 9 {h} files=files\n"), // two spellings of one list
        alloc::format!("TheTaaJ user programs 1 bob\nprogram x 9 {h} files=files.look=x\n"),
        alloc::format!("TheTaaJ user programs 1 bob\nprogram x 9 {h} \n"),
        alloc::format!("TheTaaJ user programs 1 bob\nprogram x 9 {h} ,\n"),
    ] {
        assert!(UserPrograms::parse(&bad).is_err(), "{bad:?}");
    }
}

#[test]
fn a_list_not_this_format_is_refused() {
    let h = "0".repeat(64);
    for bad in [
        String::new(),
        "TheTaaJ user programs 1 bob".to_string(),          // last line not ended
        "TheTaaJ user programs 1\n".to_string(),            // no user
        "TheTaaJ user programs 1 \n".to_string(),
        "TheTaaJ user programs 1 Bob\n".to_string(),        // not a user's name
        "TheTaaJ user programs 1 bob ann\n".to_string(),
        "TheTaaJ user programs 1 ../x\n".to_string(),
        "TheTaaJ programs 1\n".to_string(),                 // a system list
        alloc::format!("TheTaaJ user programs 1 bob\nprogram ls 9 {h}\n"), // no names
        alloc::format!("TheTaaJ user programs 1 bob\nprogram ls 9 {h} -\nprogram cat 9 {h} -\n"),
        alloc::format!("TheTaaJ user programs 1 bob\nprogram ls 9 {h} -\nprogram ls 9 {h} -\n"),
        alloc::format!("TheTaaJ user programs 1 bob\nprogram signed 9 {h} -\n"),
        alloc::format!("TheTaaJ user programs 1 bob\nprogram ../ls 9 {h} -\n"),
        alloc::format!("TheTaaJ user programs 1 bob\nprogram ls 09 {h} -\n"),
        alloc::format!("TheTaaJ user programs 1 bob\n\nprogram ls 9 {h} -\n"),
        alloc::format!("TheTaaJ user programs 1 bob\nprogram ls 9 {h} - extra\n"),
    ] {
        assert!(UserPrograms::parse(&bad).is_err(), "{bad:?}");
    }
    assert_eq!(UserPrograms::parse("TheTaaJ user programs 1 bob\n"), Ok(UserPrograms { user: "bob".to_string(), programs: vec![] }));
    let made = list("ann-2");
    assert_eq!(UserPrograms::parse(&made.text()), Ok(made));
}

#[test]
fn new_refuses_what_parse_would() {
    assert!(UserPrograms::new("Bob", vec![]).is_none());
    assert!(UserPrograms::new("1bob", vec![]).is_none() && UserPrograms::new("-bob", vec![]).is_none() && UserPrograms::new("", vec![]).is_none());
    assert!(UserPrograms::new("_build", vec![]).is_some() && UserPrograms::new("a-1_b", vec![]).is_some(), "as users::valid_name");
    assert!(UserPrograms::new(&"b".repeat(USER_MAX + 1), vec![]).is_none());
    assert!(UserPrograms::new(&"b".repeat(USER_MAX), vec![]).is_some());
    assert!(UserPrograms::new("bob", vec![program("a", b"1", &[]), program("a", b"2", &[])]).is_none());
    assert!(UserPrograms::new("bob", vec![program("a/b", b"1", &[])]).is_none());
    assert!(UserPrograms::new("bob", vec![program("signed", b"1", &[])]).is_none());
    assert!(UserPrograms::new("bob", vec![program("a", b"1", &[("mnt", "mnt")])]).is_none());
}

#[test]
fn the_allowed_names_are_sorted_and_administer_nothing() {
    assert!(ALLOWED.windows(2).all(|pair| pair[0] < pair[1]), "sorted, for the binary search");
    for name in ALLOWED {
        assert_eq!(allowed(name), Some(name));
        assert!(!name.contains("admin") && !name.starts_with("mnt") && !name.starts_with("install") && name != "packages" && name != "settings.change");
    }
    assert_eq!(allowed("init.services"), None);
}

#[test]
fn the_grantable_names_are_allowed_and_extra_and_administer_nothing() {
    assert!(GRANTABLE.windows(2).all(|pair| pair[0] < pair[1]), "sorted, for the binary search");
    let mut both: Vec<&str> = ALLOWED.iter().chain(EXTRA.iter()).copied().collect();
    both.sort_unstable();
    assert_eq!(both, GRANTABLE, "ALLOWED and EXTRA, nothing else");
    for name in GRANTABLE {
        assert_eq!(grantable(name), Some(name));
        assert!(!name.contains("admin") && !name.starts_with("mnt") && !name.starts_with("install") && name != "packages" && name != "settings.change" && name != "system");
    }
    for name in EXTRA {
        assert_eq!(allowed(name), None, "{name}: not given without an administrator's set");
    }
    for name in ["keyring.admin", "bluetooth.admin", "settings.change", "settings.admin", "mnt", "packages", ""] {
        assert_eq!(grantable(name), None, "{name}");
    }
}

#[test]
fn a_list_may_name_an_extra_name_and_parse_reads_it_back() {
    let h = "0".repeat(64);
    let text = alloc::format!("TheTaaJ user programs 1 bob\nprogram x 9 {h} files,keyring,settings\n");
    let list = UserPrograms::parse(&text).unwrap();
    assert_eq!(list.programs[0].uses, vec![("files", "files"), ("keyring", "keyring"), ("settings", "settings")]);
    assert_eq!(list.text(), text);
    assert_eq!(uses(&[("bt", "bluetooth")]), Err("bt"), "the program's own name for it is one of the set too");
    assert_eq!(uses(&[("bluetooth", "bluetooth")]), Ok(vec![("bluetooth", "bluetooth")]));
}

#[test]
fn an_administrator_s_set_is_read_strictly() {
    assert_eq!(names(b"files\ntmp\n"), Ok(vec!["files", "tmp"]));
    assert_eq!(names(b"# bob's\n\n  keyring  \nfiles.look\r\nnet"), Ok(vec!["files.look", "keyring", "net"]), "comments, blanks, spaces, CRLF, no last newline");
    assert_eq!(names(b""), Ok(vec![]), "an empty set: no names");
    assert_eq!(names(b"# nothing\n"), Ok(vec![]));
    assert_eq!(names(b"files\nmnt\n"), Err(String::from("\"mnt\" is no name a user's program may be given")));
    assert_eq!(names(b"keyring.admin\n"), Err(String::from("\"keyring.admin\" is no name a user's program may be given")));
    assert_eq!(names(b"files\nfiles\n"), Err(String::from("\"files\" twice")));
    assert_eq!(names(b"files tmp\n"), Err(String::from("\"files tmp\" is no name a user's program may be given")), "a name a line");
    assert!(names(&[0xff, b'\n']).is_err());
    let long = "# ".repeat(NAMES_MAX / 2 + 1);
    assert!(names(long.as_bytes()).is_err());
    let at_most = "#".repeat(NAMES_MAX);
    assert_eq!(names(at_most.as_bytes()), Ok(vec![]));
}

#[test]
fn a_program_s_names_are_cut_to_its_user_s_set_by_what_the_session_holds() {
    let uses = [("files", "files.look"), ("tmp", "tmp"), ("keyring", "keyring")];
    assert_eq!(cut(&uses, &ALLOWED), (vec![("files", "files.look"), ("tmp", "tmp")], vec!["keyring"]), "no set: ALLOWED");
    assert_eq!(cut(&uses, &["files.look", "keyring"]), (vec![("files", "files.look"), ("keyring", "keyring")], vec!["tmp"]));
    assert_eq!(cut(&uses, &["files"]), (vec![], vec!["files.look", "tmp", "keyring"]), "files is not files.look: the second half counts");
    assert_eq!(cut(&uses, &[]), (vec![], vec!["files.look", "tmp", "keyring"]));
    assert_eq!(cut(&[], &ALLOWED), (vec![], vec![]));
}

/// A user's list names at most PROGRAMS_MAX programs, as a system list:
/// one more is neither made nor read.
#[test]
fn a_users_list_names_at_most_its_most_programs() {
    let h = "0".repeat(64);
    let mut text = String::from("TheTaaJ user programs 1 bob\n");
    for n in 0..programs::PROGRAMS_MAX {
        text.push_str(&alloc::format!("program p{n:05} 9 {h} -\n"));
    }
    let most = UserPrograms::parse(&text).unwrap();
    assert_eq!(most.programs.len(), programs::PROGRAMS_MAX);
    assert_eq!(UserPrograms::parse(&most.text()), Ok(most.clone()));
    text.push_str(&alloc::format!("program p{:05} 9 {h} -\n", programs::PROGRAMS_MAX));
    assert_eq!(UserPrograms::parse(&text), Err(Refusal::TooBig));
    let mut over = most.programs.clone();
    over.push(program("zz", b"one more", &[]));
    assert_eq!(UserPrograms::new("bob", over), None);
}
