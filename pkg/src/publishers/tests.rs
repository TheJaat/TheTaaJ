use super::*;
use crate::signature::{Signer, SEED, SEED_HYBRID};
use alloc::vec;
use crypto::Ours;

fn key(byte: u8) -> PublicKey {
    Signer::from_seed::<Ours>(&[byte; SEED_HYBRID]).unwrap().public::<Ours>()
}

fn publisher(name: &str, byte: u8, expires: Option<u32>) -> Publisher {
    Publisher::new::<Ours>(name, key(byte), expires, "ann").unwrap()
}

fn list() -> List {
    let mut list = List::default();
    list.add(publisher("zeta", 3, None)).unwrap();
    list.add(publisher("acme", 1, parse_date("2028-01-01"))).unwrap();
    list.add(publisher("mid-co", 2, parse_date("2027-02-28"))).unwrap();
    list
}

#[test]
fn a_list_reads_back_as_it_was_written_and_in_name_order() {
    let list = list();
    let names: Vec<&str> = list.publishers.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["acme", "mid-co", "zeta"]);
    let text = list.text();
    assert!(text.starts_with("TheTaaJ publishers 1\npublisher acme id "));
    assert!(text.contains(" expires 2028-01-01 added-by ann key "));
    assert!(text.contains("publisher zeta id ") && text.contains(" expires never added-by ann key "));
    assert_eq!(List::parse::<Ours>(text.as_bytes()), Ok(list.clone()));
    // The empty list: the first line alone.
    assert_eq!(List::parse::<Ours>(b"TheTaaJ publishers 1\n"), Ok(List::default()));
    assert_eq!(List::default().text(), "TheTaaJ publishers 1\n");
    // The id is the key's, as docs/signatures.md says it.
    assert_eq!(list.find("acme").unwrap().id, key(1).id::<Ours>());
    assert_eq!(list.by_id(&key(2).id::<Ours>()).unwrap().name, "mid-co");
    assert!(list.find("nobody").is_none() && list.by_id(&[0; 32]).is_none());
}

#[test]
fn adding_and_removing() {
    let mut list = list();
    assert_eq!(list.add(publisher("acme", 9, None)), Err(Change::NameThere));
    assert_eq!(list.add(publisher("other", 1, None)), Err(Change::KeyThere));
    assert_eq!(list.remove("mid-co").map(|p| p.name), Ok(String::from("mid-co")));
    assert_eq!(list.remove("mid-co"), Err(Change::NotThere));
    let mut full = List::default();
    for n in 0..PUBLISHERS_MAX {
        // A key's bytes need not be a real key's to be a key here: only
        // its id is compared.
        let mut bytes = key(1).to_bytes();
        bytes[0] = n as u8;
        bytes[1] = (n >> 8) as u8;
        let p = Publisher::new::<Ours>(&alloc::format!("p{n:03}"), PublicKey::from_bytes(&bytes).unwrap(), None, "machine").unwrap();
        full.add(p).unwrap();
    }
    assert_eq!(full.add(publisher("zz", 200, None)), Err(Change::Full));
    // A full list reads back; one more line does not.
    let text = full.text();
    assert_eq!(List::parse::<Ours>(text.as_bytes()).map(|l| l.publishers.len()), Ok(PUBLISHERS_MAX));
    let one_more = alloc::format!("{text}{}\n", publisher("zz", 200, None).line());
    assert_eq!(List::parse::<Ours>(one_more.as_bytes()).unwrap_err().what, "more publishers than a list may hold");
    for change in [Change::NameThere, Change::KeyThere, Change::Full, Change::NotThere] {
        assert!(!alloc::format!("{change}").is_empty());
    }
}

#[test]
fn only_a_hybrid_key_and_allowed_names() {
    let classic = Signer::from_seed::<Ours>(&[1; SEED]).unwrap().public::<Ours>();
    assert!(Publisher::new::<Ours>("acme", classic.clone(), None, "ann").is_none(), "Ed25519 alone");
    assert!(Publisher::new::<Ours>("Acme", key(1), None, "ann").is_none());
    assert!(Publisher::new::<Ours>("acme", key(1), None, "Ann").is_none());
    for who in ["ann", "_svc", "machine", "taaj-sdk"] {
        assert!(valid_added_by(who), "{who}");
    }
    for who in ["", "Ann", "1ann", "ann bob", "a".repeat(33).as_str()] {
        assert!(!valid_added_by(who), "{who}");
    }
    for name in ["a", "acme", "acme-2", &"a".repeat(NAME_MAX)] {
        assert!(valid_name(name), "{name}");
    }
    for name in ["", "2acme", "-a", "a.b", "a+b", "a_b", "A", "acmé", &"a".repeat(NAME_MAX + 1)] {
        assert!(!valid_name(name), "{name}");
    }
    // A classic key written into a line by hand: refused.
    let line = publisher("acme", 1, None).line();
    let (front, _) = line.split_once(" key ").unwrap();
    let text = alloc::format!("{FIRST}\n{front} key {}\n", hex(&classic.to_bytes()));
    assert_eq!(List::parse::<Ours>(text.as_bytes()).unwrap_err().what, "a key that is not a hybrid public key in hex");
}

/// `line` in place of the list's first publisher's line: what parse says.
fn with_line(line: &str) -> Result<List, BadList> {
    List::parse::<Ours>(alloc::format!("{FIRST}\n{line}\n").as_bytes())
}

#[test]
fn every_fault_refuses_the_whole_list() {
    let good = publisher("acme", 1, parse_date("2028-01-01")).line();
    assert!(with_line(&good).is_ok());
    let id = hex(&key(1).id::<Ours>());
    let key_hex = hex(&key(1).to_bytes());
    let cases: Vec<(String, &str)> = vec![
        (good.replacen("publisher ", "publisher  ", 1), "not \"publisher NAME id ID expires DATE added-by WHO key KEY\""),
        (alloc::format!("{good} "), "not \"publisher NAME id ID expires DATE added-by WHO key KEY\""),
        (good.replacen("publisher", "Publisher", 1), "not \"publisher NAME id ID expires DATE added-by WHO key KEY\""),
        (good.replacen(" id ", " ID ", 1), "not \"publisher NAME id ID expires DATE added-by WHO key KEY\""),
        (alloc::format!("{good} extra"), "not \"publisher NAME id ID expires DATE added-by WHO key KEY\""),
        (good.replacen("acme", "ACME", 1), "a publisher's name not allowed"),
        (good.replacen(&key_hex, &key_hex.to_uppercase(), 1), "a key that is not a hybrid public key in hex"),
        (good.replacen(&key_hex, &key_hex[..key_hex.len() - 2], 1), "a key that is not a hybrid public key in hex"),
        (good.replacen(&id, &id.to_uppercase(), 1), "an id that is not 32 bytes in hex"),
        (good.replacen(&id, &id[..62], 1), "an id that is not 32 bytes in hex"),
        (good.replacen(&id, &hex(&key(2).id::<Ours>()), 1), "an id that is not its key's"),
        (good.replacen("2028-01-01", "2028-1-01", 1), "an expiry that is not never or a day YYYY-MM-DD"),
        (good.replacen("2028-01-01", "Never", 1), "an expiry that is not never or a day YYYY-MM-DD"),
        (good.replacen("2028-01-01", "2027-02-29", 1), "an expiry that is not never or a day YYYY-MM-DD"),
        (good.replacen("added-by ann", "added-by Ann", 1), "an added-by that is not a user, machine or taaj-sdk"),
    ];
    for (line, what) in cases {
        assert_eq!(with_line(&line).map_err(|bad| bad.what), Err(what), "{}", &line[..60.min(line.len())]);
        assert_eq!(with_line(&line).unwrap_err().line, 2);
    }
    // The file as a whole.
    let whole = |bytes: &[u8]| List::parse::<Ours>(bytes).map_err(|bad| (bad.line, bad.what));
    assert_eq!(whole(b"TheTaaJ publishers 1"), Err((0, "its last line is not ended")));
    assert_eq!(whole(b""), Err((0, "its last line is not ended")));
    assert_eq!(whole(b"\xff\n"), Err((0, "not text")));
    assert_eq!(whole(b"TheTaaJ publishers 2\n"), Err((1, "its first line is not \"TheTaaJ publishers 1\"")));
    assert_eq!(whole(b"TheTaaJ publishers 1\r\n"), Err((1, "its first line is not \"TheTaaJ publishers 1\"")));
    assert_eq!(whole(b"TheTaaJ publishers 1\n\n").map_err(|e| e.0), Err(2), "a blank line");
    assert_eq!(whole(alloc::format!("{FIRST}\n# a comment\n").as_bytes()).map_err(|e| e.0), Err(2));
    assert_eq!(whole(alloc::format!("{FIRST}\n{good}\r\n").as_bytes()).map_err(|e| e.0), Err(2), "\\r");
    assert_eq!(whole(&vec![b'a'; LIST_MAX + 1]), Err((0, "larger than a list of publishers may be")));
    // Order, twice, a key twice.
    let zeta = publisher("zeta", 2, None).line();
    assert!(whole(alloc::format!("{FIRST}\n{good}\n{zeta}\n").as_bytes()).is_ok());
    assert_eq!(whole(alloc::format!("{FIRST}\n{zeta}\n{good}\n").as_bytes()), Err((3, "names not sorted, or one twice")));
    assert_eq!(whole(alloc::format!("{FIRST}\n{good}\n{good}\n").as_bytes()), Err((3, "names not sorted, or one twice")));
    let same_key = publisher("beta", 1, None).line();
    assert_eq!(whole(alloc::format!("{FIRST}\n{good}\n{same_key}\n").as_bytes()), Err((3, "a key twice")));
    assert_eq!(alloc::format!("{}", BadList { line: 0, what: "x" }), "x");
    assert_eq!(alloc::format!("{}", BadList { line: 3, what: "x" }), "line 3: x");
}

#[test]
fn dates_are_real_days_one_spelling_each() {
    assert_eq!(parse_date("2000-01-01"), Some(10_957));
    assert_eq!(parse_date("1970-01-01"), None, "before 2000");
    assert_eq!(parse_date("1999-12-31"), None);
    assert_eq!(parse_date("2026-01-01").map(|d| u64::from(d) * 86_400), Some(CLOCK_FLOOR));
    assert_eq!(parse_date("9999-12-31"), Some(2_932_896));
    for (good, leap_day) in [("2000-02-29", true), ("2024-02-29", true), ("2100-02-28", false), ("2400-02-29", true)] {
        assert!(parse_date(good).is_some(), "{good} {leap_day}");
    }
    for bad in ["2100-02-29", "2027-02-29", "2027-04-31", "2027-13-01", "2027-00-10", "2027-01-00", "2027-01-32", "10000-01-01", "2027-1-1", "2027/01/01", "+027-01-01", "2027-01-0a", "２０２７-01-01", ""] {
        assert_eq!(parse_date(bad), None, "{bad}");
    }
    // Every day of the years round the leap rules reads back as written.
    for days in parse_date("2000-01-01").unwrap()..parse_date("2001-03-01").unwrap() {
        assert_eq!(parse_date(&date_text(days)), Some(days));
    }
    for days in parse_date("2099-12-01").unwrap()..parse_date("2100-03-05").unwrap() {
        assert_eq!(parse_date(&date_text(days)), Some(days));
    }
    assert_eq!(date_text(0), "1970-01-01");
    assert_eq!(day_of(CLOCK_FLOOR + 86_399), parse_date("2026-01-01").unwrap());
    assert_eq!(day_of(u64::MAX), u32::MAX);
}

#[test]
fn a_key_is_taken_until_the_day_it_expires_and_never_when_revoked() {
    let day = parse_date("2027-06-01").unwrap();
    let p = publisher("acme", 1, Some(day));
    let midnight = u64::from(day) * 86_400;
    assert_eq!(p.deadline(), Some(midnight));
    assert_eq!(p.taken(midnight - 1, &Revoked::None), Ok(()));
    assert_eq!(p.taken(midnight, &Revoked::None), Err(NotTaken::Expired(day)));
    assert_eq!(p.taken(u64::MAX, &Revoked::None), Err(NotTaken::Expired(day)));
    // The clock never set: a key with an expiry is not taken; one
    // without is.
    assert_eq!(p.taken(0, &Revoked::None), Err(NotTaken::ClockUnknown));
    assert_eq!(p.taken(CLOCK_FLOOR - 1, &Revoked::None), Err(NotTaken::ClockUnknown));
    let never = publisher("zeta", 2, None);
    assert_eq!(never.deadline(), None);
    assert_eq!(never.taken(0, &Revoked::None), Ok(()));
    assert_eq!(never.taken(u64::MAX, &Revoked::None), Ok(()));
    // Revoked by the root's list, or the list not checking: never taken.
    let mut ids = [key(2).id::<Ours>(), key(7).id::<Ours>()];
    ids.sort();
    assert_eq!(never.taken(midnight, &Revoked::Ids(&ids)), Err(NotTaken::Revoked));
    assert_eq!(p.taken(midnight - 1, &Revoked::Ids(&ids)), Ok(()));
    assert_eq!(never.taken(midnight, &Revoked::Unreadable), Err(NotTaken::RevokedListBad));
    for why in [NotTaken::SystemKey, NotTaken::Expired(day), NotTaken::ClockUnknown, NotTaken::Revoked, NotTaken::RevokedListBad] {
        assert!(!alloc::format!("{why}").is_empty());
    }
    assert!(alloc::format!("{}", NotTaken::Expired(day)).contains("2027-06-01"));
}

#[test]
fn a_publisher_s_package_stays_in_its_own_name() {
    let rows = |rows: &[(Kind, u16, &'static str)]| rows.to_vec();
    let good = rows(&[
        (Kind::Directory, 0o755, "bin"),
        (Kind::File, 0o755, "bin/hello"),
        (Kind::Directory, 0o755, "apps"),
        (Kind::File, 0o644, "apps/hello.entry"),
        (Kind::Directory, 0o755, "published"),
        (Kind::Directory, 0o755, "published/hello"),
        (Kind::Directory, 0o700, "published/hello/data"),
        (Kind::File, 0o600, "published/hello/data/words.txt"),
    ]);
    assert_eq!(confine("hello", "hello", good.clone()), Ok(()));
    assert_eq!(confine("hello", "hello", []), Ok(()));
    for (kind, path) in [
        (Kind::File, "lib/libc.so"),
        (Kind::Directory, "lib"),
        (Kind::File, "share/wallpapers/x.png"),
        (Kind::File, "firmware/bluetooth/x.bin"),
        (Kind::File, "bin/ls"),
        (Kind::File, "bin/hello2"),
        (Kind::File, "bin/hell"),
        (Kind::Directory, "bin/hello"),
        (Kind::File, "bin/hello/x"),
        (Kind::File, "apps/other.entry"),
        (Kind::File, "apps/hello"),
        (Kind::File, "apps/hello.entry.entry"),
        (Kind::Directory, "apps/hello.entry"),
        (Kind::File, "published"),
        (Kind::File, "published/hello"),
        (Kind::File, "published/other/x"),
        (Kind::Directory, "published/hello2"),
        (Kind::File, "published/hellox/y"),
        (Kind::File, "hello"),
        (Kind::File, "var/x"),
        (Kind::Directory, "include"),
    ] {
        assert_eq!(confine("hello", "hello", [(kind, 0o644, path)]), Err(Confined::Path(String::from(path))), "{path}");
    }
    assert_eq!(confine("hello", "hello", [(Kind::Link, 0o777, "bin/hello")]), Err(Confined::Link(String::from("bin/hello"))));
    for mode in [0o4755, 0o2755, 0o1755, 0o775, 0o757, 0o777, 0o7777] {
        assert_eq!(confine("hello", "hello", [(Kind::File, mode, "bin/hello")]), Err(Confined::Mode(String::from("bin/hello"))), "{mode:o}");
    }
    assert_eq!(confine("Hello", "hello", []), Err(Confined::Name));
    assert_eq!(confine("he.llo", "he", []), Err(Confined::Name));
    assert_eq!(confine("libc", "libc", []), Err(Confined::Reserved(String::from("libc"))));
    assert_eq!(confine("system-list", "system", []), Err(Confined::Reserved(String::from("system-list"))));
    assert!(RESERVED.windows(2).all(|pair| pair[0] < pair[1]), "binary_search needs it sorted");
    assert!(reserved(crate::system::LIST_PACKAGE));
    // Its publisher's namespace: the name, or the name and '-'.
    assert_eq!(confine("acme-notes", "acme", []), Ok(()));
    assert_eq!(confine("acme", "acme", []), Ok(()));
    for (name, publisher) in [("acmenotes", "acme"), ("acme-", "acme"), ("notes", "acme"), ("acm", "acme"), ("zeta-notes", "acme")] {
        assert_eq!(confine(name, publisher, []), Err(Confined::Namespace(String::from(publisher))), "{name}");
    }
    assert!(in_namespace("a-b-c", "a-b") && !in_namespace("a-bc", "a-b"));
    for refused in [Confined::Namespace("x".into()), Confined::Manifest, Confined::Name, Confined::Reserved("x".into()), Confined::Path("x".into()), Confined::Link("x".into()), Confined::Mode("x".into()), Confined::Entry] {
        assert!(!alloc::format!("{refused}").is_empty());
    }
}

#[test]
fn an_entry_must_start_its_own_program() {
    assert_eq!(entry_program(b"name Hello\nprogram hello\nicon app\n"), Some(("hello", Some("Hello"))));
    assert_eq!(entry_program(b"# c\n\n  program \t hello  \ncategory games\nterminal yes\n"), Some(("hello", None)));
    assert_eq!(entry_program(b"program\thello"), Some(("hello", None)));
    assert_eq!(entry_program(b"program hello\r\n"), Some(("hello", None)), "lines() takes \\r\\n");
    assert_eq!(entry_program(b"program hello\nnew-key x\n"), None, "a key not in the closed set");
    assert_eq!(entry_program(b"program hello\nname A\nname B\n"), None, "a key twice");
    assert_eq!(entry_program(b"program hello\nicon\n"), None, "an empty value");
    assert_eq!(entry_program(b"program h_llo\n"), None, "a program the display refuses");
    assert_eq!(entry_program("program h\u{e9}llo\n".as_bytes()), None);
    assert_eq!(entry_program(b"program aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n"), None, "33");
    assert_eq!(entry_program("program hello\nname H\u{e9}llo\n".as_bytes()), None, "a name not ASCII");
    assert_eq!(entry_program(b"program hello\nname aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n"), None, "a name of 33");
    assert_eq!(entry_program(b"name Hello\n"), None, "no program");
    assert_eq!(entry_program(b"program hello\nprogram mnt\n"), None, "twice");
    assert_eq!(entry_program(b"program\n"), None, "no value");
    assert_eq!(entry_program(b"program hello\nopen /bin/mnt\n"), None, "open");
    assert_eq!(entry_program(b"open /x\n"), None);
    assert_eq!(entry_program(b"program hello\x1b\n"), None, "control");
    assert_eq!(entry_program(b"program hel\rlo\n"), None, "a lone \\r");
    assert_eq!(entry_program(b"program \xff\n"), None, "not text");
    assert_eq!(entry_program(&[b' '; ENTRY_MAX + 1]), None, "too big");
    assert_eq!(entry_ok("hello", b"program hello\n"), Ok(None));
    assert_eq!(entry_ok("hello", b"program hello\nname Hi\n"), Ok(Some("Hi")));
    assert_eq!(entry_ok("hello", b"name Photos\nprogram mnt\n"), Err(Confined::Entry));
    assert_eq!(entry_ok("hello", b"program hello2\n"), Err(Confined::Entry));
}

/// The fuzz test (as gui::pack's): random lists, and good ones mutated -
/// bytes changed, lines dropped, doubled and swapped, cut anywhere,
/// bytes put in. `parse` never panics; whatever it takes writes back to
/// the same bytes, and every publisher it takes is whole.
#[test]
fn a_fuzzed_list_never_panics_and_what_is_taken_writes_back() {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let seeds = [list().text(), List::default().text(), {
        let mut one = List::default();
        one.add(publisher("a", 4, parse_date("2030-12-31"))).unwrap();
        one.text()
    }];
    let alphabet = b"TheTaaJ publishers 1\npublisher id expires added-by key never machine taaj-sdk 0123456789abcdef-ABCDEF \r\t\x00\xff\xc3\xa9";
    let rounds = if cfg!(debug_assertions) { 3_000 } else { 30_000 };
    let mut taken = 0;
    for round in 0..rounds {
        let base = &seeds[round % seeds.len()];
        let mut bytes: Vec<u8> = base.as_bytes().to_vec();
        match next() % 6 {
            0 => {
                for _ in 0..1 + next() % 4 {
                    let at = (next() as usize) % bytes.len();
                    bytes[at] = alphabet[(next() as usize) % alphabet.len()];
                }
            }
            1 | 2 => {
                let mut lines: Vec<Vec<u8>> = bytes.split(|&b| b == b'\n').map(<[u8]>::to_vec).collect();
                let (a, b) = ((next() as usize) % lines.len(), (next() as usize) % lines.len());
                match next() % 3 {
                    0 => drop(lines.remove(a)),
                    1 => lines.insert(a, lines[b].clone()),
                    _ => lines.swap(a, b),
                }
                bytes = lines.join(&b'\n');
            }
            3 => bytes.truncate((next() as usize) % (bytes.len() + 1)),
            4 => {
                let at = (next() as usize) % (bytes.len() + 1);
                let piece: Vec<u8> = (0..1 + next() % 12).map(|_| alphabet[(next() as usize) % alphabet.len()]).collect();
                bytes.splice(at..at, piece);
            }
            _ => bytes = (0..next() % 300).map(|_| alphabet[(next() as usize) % alphabet.len()]).collect(),
        }
        if let Ok(list) = List::parse::<Ours>(&bytes) {
            taken += 1;
            assert_eq!(list.text().as_bytes(), &bytes[..], "what is taken writes back the same");
            for p in &list.publishers {
                assert!(p.key.is_hybrid() && p.id == p.key.id::<Ours>() && valid_name(&p.name) && valid_added_by(&p.added_by));
            }
        }
        let _ = entry_program(&bytes);
    }
    // The mutations reached both sides.
    assert!(taken > rounds / 50 && taken < rounds, "{taken} of {rounds} taken");
}

#[test]
fn a_publisher_s_manifest_says_uses_alone() {
    assert_eq!(manifest_ok(""), Ok(()), "no names asked: an app that needs none");
    assert_eq!(manifest_ok("# hello\nuses windows\n\nuses files from files.look\nuses\tnet\n"), Ok(()));
    for bad in ["swap no reason\n", "fullscreen\n", "opens\n", "carries build-code\n", "usesx windows\n", "uses\n", "published-by acme\nuses windows\n"] {
        assert_eq!(manifest_ok(bad), Err(Confined::Manifest), "{bad}");
    }
    let long = "uses windows\n".repeat(MANIFEST_MAX / 13 + 1);
    assert_eq!(manifest_ok(&long), Err(Confined::Manifest));
    // The longest taken, marked with the longest publisher's name, still
    // fits what /system carries.
    let most = "#".repeat(MANIFEST_MAX);
    assert_eq!(manifest_ok(&most), Ok(()));
    assert_eq!(manifest_ok(&alloc::format!("{most}#")), Err(Confined::Manifest));
    assert_eq!(alloc::format!("{MARK}{}\n{most}", "a".repeat(NAME_MAX)).len(), GRANTS_MAX);
}

#[test]
fn the_mark_says_whose_and_is_no_manifest_line() {
    assert_eq!(published_by("published-by acme\nuses windows\n"), Some(("acme", "uses windows\n")));
    assert_eq!(published_by("published-by acme\n"), Some(("acme", "")));
    assert_eq!(published_by("uses windows\n"), None);
    assert_eq!(published_by("published-by acme"), None, "not ended");
    assert_eq!(published_by("published-by Acme\nuses x\n"), None);
    assert_eq!(published_by("published-by  acme\n"), None);
}

#[test]
fn outside_a_user_s_session_nothing_that_reaches_the_disk() {
    assert!(OUTSIDE_USER.windows(2).all(|pair| pair[0] < pair[1]));
    for name in OUTSIDE_USER {
        assert!(crate::packaged::allowed(name).is_some(), "{name}");
    }
    let uses = [("windows", "windows"), ("files", "files"), ("files", "files.look"), ("tmp", "tmp"), ("init", "init"), ("net", "net"), ("dev", "dev"), ("proc", "proc"), ("packages", "packages"), ("tmp", "files")];
    assert_eq!(outside_user(&uses), vec![("net", "net")]);
    assert_eq!(outside_user(&[]), vec![]);
}

#[test]
fn keys_sharing_a_half_are_told() {
    let classic = Signer::from_seed::<Ours>(&[1; SEED]).unwrap().public::<Ours>();
    let a = key(1);
    let b = key(2);
    assert!(shares_half(&a, &a) && !shares_half(&a, &b));
    // Hybrid seeds start with the Ed25519 seed: [1; 64] has [1; 32]'s
    // Ed25519 half, so it shares one with the classic key of [1; 32].
    assert!(shares_half(&a, &classic) && shares_half(&classic, &a));
    assert!(!shares_half(&b, &classic));
    // The system's Ed25519 half and an ML-DSA half of another key.
    let mut mixed = b.to_bytes();
    mixed[..32].copy_from_slice(&a.to_bytes()[..32]);
    let mixed = PublicKey::from_bytes(&mixed).unwrap();
    assert!(shares_half(&mixed, &a) && shares_half(&mixed, &b));
    let mut other_ml = a.to_bytes();
    other_ml[..32].copy_from_slice(&b.to_bytes()[..32]);
    assert!(shares_half(&PublicKey::from_bytes(&other_ml).unwrap(), &a));
}

/// Two publishers whose names overlap are never in one list; a
/// publisher whose namespace holds a reserved name is told.
#[test]
fn overlapping_names_are_refused() {
    assert!(overlaps("acme", "acme-notes") && overlaps("acme-notes", "acme") && overlaps("acme", "acme"));
    assert!(!overlaps("acme", "acmex") && !overlaps("acme", "zeta"));
    assert_eq!(reserved_within("rust"), Some("rust-late"));
    assert_eq!(reserved_within("libc"), Some("libc"));
    assert_eq!(reserved_within("acme"), None);
    assert_eq!(reserved_within("lib"), None, "libc is not lib-...");
}

/// RESERVED holds every package the Makefile makes with `pkgtool pack
/// --name NAME` (the /bin programs' packages are the disk's to say:
/// system_name reads /bin), but for the tests' own (probe, pcounter):
/// a system package's name no publisher may take.
#[test]
fn reserved_names_every_system_package() {
    let makefile = include_str!("../../../Makefile");
    let mut found = 0;
    for piece in makefile.split("--name ").skip(1) {
        let name: String = piece.chars().take_while(|c| c.is_ascii_alphanumeric() || "+-._".contains(*c)).collect();
        if name.is_empty() || ["probe", "pcounter"].contains(&name.as_str()) {
            continue;
        }
        found += 1;
        assert!(reserved(&name), "the Makefile makes a package {name} that RESERVED does not name");
    }
    assert!(found >= 8, "{found}");
    assert!(RESERVED.windows(2).all(|pair| pair[0] < pair[1]), "RESERVED is sorted");
}

#[test]
fn an_entry_s_shown_name_is_the_display_s() {
    assert_eq!(entry_shown(b"program pcounter\nname Package counter\n").as_deref(), Some("Package counter"));
    assert_eq!(entry_shown(b"open /x\nprogram view\n").as_deref(), Some("view"));
    assert_eq!(entry_shown(b"names x\nprogram p\n").as_deref(), Some("p"));
    assert_eq!(entry_shown(b"icon x\n"), None);
    assert_eq!(entry_shown(b"\xff"), None);
}
