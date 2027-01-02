use super::*;
use crate::repo::{self, Listed};
use crypto::Ours;

fn key() -> Signer {
    Signer::from_seed::<Ours>(&[7; 64]).unwrap()
}

fn v(major: u32, minor: u32, patch: u32) -> Version {
    Version { major, minor, patch }
}

fn index() -> Index {
    let listed = |name: &str, version| Listed { name: String::from(name), version, size: 10, sha256: [1; 32], needs: Vec::new() };
    Index { repository: String::from("test"), sequence: 3, expires: 2_000_000_000, packages: alloc::vec![listed("hello", v(2, 0, 0)), listed("base", v(1, 0, 0))] }
}

fn details() -> Details {
    Details {
        repository: String::from("test"),
        index: [0xab; 32],
        packages: alloc::vec![
            Described {
                name: String::from("hello"),
                version: v(2, 0, 0),
                category: Some(String::from("accessories")),
                summary: String::from("Says hello"),
                description: alloc::vec![String::from("A window that says hello."), String::from("Über — ünïcödé is fine.")],
                uses: alloc::vec!["files.look", "windows"],
                carries: alloc::vec!["menu", "shared"],
            },
            Described { name: String::from("base"), version: v(1, 0, 0), category: None, summary: String::from("The base"), description: Vec::new(), uses: Vec::new(), carries: Vec::new() },
        ],
    }
}

#[test]
fn round_trip_and_signature() {
    let bytes = build::<Ours>(&details(), &key(), &[0; 32]);
    let trusted = [key().public::<Ours>()];
    assert_eq!(open::<Ours>(&bytes, &trusted, Policy::RequireHybrid), Ok(details()));
    assert_eq!(Details::parse(&details().text()), Ok(details()));
    // Another key.
    let other = Signer::from_seed::<Ours>(&[8; 64]).unwrap().public::<Ours>();
    assert_eq!(open::<Ours>(&bytes, &[other], Policy::RequireHybrid), Err(Refusal::Signature(Refused::UntrustedKey)));
    // A byte changed anywhere in the text.
    let text = details().text().len();
    for at in (0..text).step_by(7) {
        let mut changed = bytes.clone();
        changed[at] ^= 0x01;
        assert_eq!(open::<Ours>(&changed, &trusted, Policy::RequireHybrid), Err(Refusal::Signature(Refused::Forged)), "byte {at}");
    }
    // An index's signature is no details': the same text signed as an
    // index.
    let mut as_index = details().text().into_bytes();
    let block = signature::sign::<Ours>(repo::CONTEXT, &as_index, &key(), &[0; 32]);
    as_index.extend_from_slice(&block);
    assert_eq!(open::<Ours>(&as_index, &trusted, Policy::RequireHybrid), Err(Refusal::Signature(Refused::Forged)));
    assert_eq!(open::<Ours>(&alloc::vec![0; DETAILS_MAX + 1], &trusted, Policy::RequireHybrid), Err(Refusal::TooBig));
}

#[test]
fn bound_to_one_index() {
    let index = index();
    let d = details();
    assert_eq!(d.describes(&index, &[0xab; 32]), Ok(()));
    assert_eq!(d.describes(&index, &[0xac; 32]), Err(Refusal::NotThisIndex), "another index's digest");
    let mut other = index.clone();
    other.repository = String::from("other");
    assert_eq!(d.describes(&other, &[0xab; 32]), Err(Refusal::NotThisIndex), "another repository");
    let mut older = index.clone();
    older.packages[0].version = v(1, 0, 0);
    assert_eq!(d.describes(&older, &[0xab; 32]), Err(Refusal::NotListed), "another version");
    let mut fewer = index;
    fewer.packages.remove(1);
    assert_eq!(d.describes(&fewer, &[0xab; 32]), Err(Refusal::NotListed), "a package not listed");
    assert_eq!(d.find("hello").map(|h| h.category()), Some("accessories"));
    assert_eq!(d.find("base").map(|b| b.category()), Some("other"));
    assert!(d.find("nope").is_none());
}

#[test]
fn categories() {
    let mut d = details();
    d.packages[0].category = Some(String::from("weather"));
    let read = Details::parse(&d.text()).unwrap();
    assert_eq!(read.packages[0].category(), "other", "a word not known is other");
    assert_eq!(read.text(), d.text(), "and written back as it was");
    for word in CATEGORIES {
        d.packages[0].category = Some(String::from(word));
        assert_eq!(Details::parse(&d.text()).unwrap().packages[0].category(), word);
    }
}

#[test]
fn strict_text() {
    let good = details().text();
    let bad = [
        good.replace("TheTaaJ details 1", "TheTaaJ details 2"),
        good.replace("repository test", "repository Test"),
        good.replace("index abab", "index ABAB"),
        good.replace("index abab", "index ab"),
        good.replace("package hello 2.0.0", "package hello 2.0"),
        good.replace("package base", "package hello"),
        good.replace("category accessories", "category Accessories"),
        good.replace("category accessories", "category "),
        good.replace("category accessories", "category accessoriesaccessories"),
        good.replace("summary Says hello\n", ""),
        good.replace("summary Says hello\n", "summary Says hello\nsummary again\n"),
        good.replace("summary Says hello", "summary  Says hello"),
        good.replace("summary Says hello", "summary Says hello "),
        good.replace("summary Says hello", "summary Says\thello"),
        good.replace("summary Says hello", "summary Says \u{202e}olleh"),
        good.replace("summary Says hello", "summary Says \u{2067}hello"),
        good.replace("summary Says hello", "summary \u{feff}Says hello"),
        good.replace("summary Says hello", "summary Says\u{200b}hello"),
        good.replace("summary Says hello", "summary Says\u{85}hello"),
        good.replace("summary Says hello", &alloc::format!("summary {}", "x".repeat(SUMMARY_MAX + 1))),
        good.replace("description A window", &alloc::format!("description {}", "y".repeat(LINE_MAX))),
        good.replace("uses files.look\nuses windows\n", "uses windows\nuses files.look\n"),
        good.replace("uses files.look\nuses windows\n", "uses windows\nuses windows\n"),
        good.replace("uses files.look", "uses mnt"),
        good.replace("uses files.look", "uses software.admin"),
        good.replace("uses files.look\n", "uses files.look\ndescription late\n"),
        good.replace("category accessories\nsummary Says hello\n", "summary Says hello\ncategory accessories\n"),
        good.replace("summary Says hello\n", "description first\nsummary Says hello\n"),
        good.replace("package base 1.0.0\n", "package base 1.0.0\nextra line\n"),
        good.replace("package base 1.0.0\n", "package base 1.0.0\n\n"),
        good.replace("\nindex", "\nsequence 3\nindex"),
        alloc::format!("{}category x\n", good.lines().take(3).map(|l| alloc::format!("{l}\n")).collect::<String>()),
        good.trim_end().to_string(),
        good.replace('\n', "\r\n"),
    ];
    for (n, text) in bad.iter().enumerate() {
        assert!(Details::parse(text).is_err(), "case {n}: {text}");
    }
    // A last package without its summary.
    assert!(Details::parse(&good.replace("summary The base\n", "")).is_err());
    // A description of exactly LINE_MAX, and no packages at all, are fine.
    assert!(Details::parse(&good.replace("description A window that says hello.", &alloc::format!("description A{}", "y".repeat(LINE_MAX - 1)))).is_ok());
    assert_eq!(Details::parse("TheTaaJ details 1\nrepository test\nindex 0000000000000000000000000000000000000000000000000000000000000000\n").map(|d| d.packages.len()), Ok(0));
}

#[test]
fn limits() {
    let mut d = details();
    d.packages[0].description = (0..DESCRIPTION_LINES).map(|n| alloc::format!("line {n}")).collect();
    assert!(Details::parse(&d.text()).is_ok());
    d.packages[0].description.push(String::from("one more"));
    assert_eq!(Details::parse(&d.text()).err().map(|_| ()), Some(()));
    // All of one package's text at most TEXT_MAX.
    d.packages[0].description = (0..DESCRIPTION_LINES).map(|_| "z".repeat(LINE_MAX)).collect();
    assert_eq!(Details::parse(&d.text()), Err(Refusal::TooBig));
    // Every name ALLOWED at once is at most USES_MAX.
    let mut all = details();
    all.packages[0].uses = crate::packaged::ALLOWED.to_vec();
    assert_eq!(Details::parse(&all.text()).map(|d| d.packages[0].uses.len()), Ok(crate::packaged::ALLOWED.len()));
}

#[test]
fn what_may_be_shown() {
    assert!(text_ok("Plain words, and ünïcödé", 100));
    assert!(text_ok("日本語のテキスト", 100));
    for bad in ["", " lead", "trail ", "tab\there", "nl\nhere", "\u{7f}", "\u{9b}", "\u{202a}", "\u{202e}", "\u{2066}", "\u{2069}", "\u{200e}", "\u{200f}", "\u{61c}", "\u{feff}", "\u{2028}", "\u{2060}"] {
        assert!(!text_ok(bad, 100), "{bad:?}");
    }
    assert!(!text_ok("too long", 7));
    // The review's second round: more that hides, fills or has no look.
    for bad in ["soft\u{ad}hyphen", "cgj\u{34f}", "\u{115f}", "\u{1160}", "\u{17b4}", "\u{180e}", "\u{3164}", "braille\u{2800}blank", "\u{ffa0}", "vs\u{fe0f}", "tag\u{e0041}", "\u{e000}", "\u{f8ff}", "\u{f0000}", "\u{10ffff}", "\u{fdd0}", "\u{fffe}", "\u{1fffe}", "\u{fff9}"] {
        assert!(!text_ok(bad, 100), "{bad:?}");
    }
    // Combining marks: a letter's few are fine, a smear is not.
    assert!(text_ok("e\u{301}\u{302}\u{303}\u{304}", 100));
    assert!(!text_ok("e\u{301}\u{302}\u{303}\u{304}\u{305}", 100));
    assert!(text_ok("e\u{301}\u{302}\u{303}\u{304}x\u{301}", 100), "a run ends at a letter");
    assert!(text_ok("👍 ok €", 100));
}

#[test]
fn what_a_package_carries() {
    assert_eq!(carries(["bin/hello", "bin/hello.manifest"]), Vec::<&str>::new());
    assert_eq!(carries(["bin/x", "apps/x.entry", "share/x/data", "lib/libx.so", "firmware/x.bin", "include/x.h", "lib"]), alloc::vec!["firmware", "libraries", "menu", "shared"]);
    assert_eq!(carries(["share", "etc/x.conf"]), alloc::vec!["shared"]);
    // Every kind has words, in order; a word not a kind is refused.
    assert!(KINDS.windows(2).all(|pair| pair[0].0 < pair[1].0));
    assert!(KINDS.iter().all(|(word, words)| kind(word) == Some((word, words)) && !words.is_empty()));
    assert_eq!(kind("everything"), None);
    let good = details().text();
    assert!(Details::parse(&good.replace("carries menu\n", "carries everything\n")).is_err());
    assert!(Details::parse(&good.replace("carries menu\ncarries shared\n", "carries shared\ncarries menu\n")).is_err(), "not sorted");
    assert!(Details::parse(&good.replace("carries shared\n", "carries menu\n")).is_err(), "twice");
    assert!(Details::parse(&good.replace("carries menu\n", "").replace("uses windows\n", "uses windows\ncarries menu\n").replace("carries shared\n", "")).is_ok());
    assert!(Details::parse(&good.replace("uses files.look\nuses windows\ncarries menu\n", "carries menu\nuses files.look\nuses windows\n")).is_err(), "carries before uses");
}

#[test]
fn signed_by_the_index_key_alone() {
    let index = index();
    let trusted = [key().public::<Ours>(), Signer::from_seed::<Ours>(&[8; 64]).unwrap().public::<Ours>()];
    let bytes = build::<Ours>(&details(), &key(), &[0; 32]);
    assert_eq!(of::<Ours>(&bytes, &trusted, Policy::RequireHybrid, &index, &[0xab; 32], &trusted[0]), Ok(details()));
    // Another key trusted for the system's packages signed the index.
    assert_eq!(of::<Ours>(&bytes, &trusted, Policy::RequireHybrid, &index, &[0xab; 32], &trusted[1]), Err(Refusal::OtherKey));
    assert_eq!(of::<Ours>(&bytes, &trusted, Policy::RequireHybrid, &index, &[0xac; 32], &trusted[0]), Err(Refusal::NotThisIndex));
    assert_eq!(open_signed::<Ours>(&bytes, &trusted, Policy::RequireHybrid).map(|(_, signer)| signer), Ok(trusted[0].clone()));
}

#[test]
fn messages() {
    use alloc::string::ToString;
    assert_eq!(Refusal::TooBig.to_string(), "larger than the details may be");
    assert_eq!(Refusal::Format("x").to_string(), "not the details: x");
    assert_eq!(Refusal::NotThisIndex.to_string(), "the details of another index");
    assert_eq!(Refusal::NotListed.to_string(), "they describe a package the index does not list");
    assert_eq!(Refusal::OtherKey.to_string(), "signed by another key than the index");
    assert_eq!(Refusal::Signature(Refused::UntrustedKey).to_string(), "signed by a key not trusted");
}

/// xorshift64*: the fuzz test's own, so that a failure is the same run
/// again.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Random and mutated files - the network's, hostile: never a panic,
/// and whatever is read writes back byte for byte.
#[test]
fn fuzz() {
    let mut random = Random(0x9e37_79b9_7f4a_7c15);
    let seeds = [details().text(), Details { repository: String::from("r"), index: [0; 32], packages: Vec::new() }.text()];
    let pieces = ["package ", "category ", "summary ", "description ", "uses ", "carries ", "menu", "shared", "windows", "net", "files", "\n", " ", "1.0.0", "\u{202e}", "\u{e9}", "x", "0", "TheTaaJ details 1"];
    let mut taken = 0;
    for round in 0..20_000 {
        let mut bytes = seeds[round % seeds.len()].clone().into_bytes();
        for _ in 0..1 + random.below(4) {
            match random.below(5) {
                0 if !bytes.is_empty() => {
                    let at = random.below(bytes.len());
                    bytes[at] = random.next() as u8;
                }
                1 if !bytes.is_empty() => {
                    let at = random.below(bytes.len());
                    bytes.remove(at);
                }
                2 => {
                    let at = random.below(bytes.len() + 1);
                    let piece = pieces[random.below(pieces.len())].as_bytes();
                    bytes.splice(at..at, piece.iter().copied());
                }
                3 if bytes.len() > 2 => {
                    let from = random.below(bytes.len());
                    let to = from + random.below(bytes.len() - from);
                    bytes.drain(from..to);
                }
                _ => bytes.extend((0..random.below(8)).map(|_| random.next() as u8)),
            }
        }
        let Ok(text) = core::str::from_utf8(&bytes) else { continue };
        if let Ok(read) = Details::parse(text) {
            taken += 1;
            assert_eq!(read.text(), text, "round {round}: read, but not written back the same");
            for described in &read.packages {
                assert!(text_ok(&described.summary, SUMMARY_MAX));
                assert!(described.uses.iter().all(|name| crate::grants::words(name).is_some()));
            }
        }
    }
    assert!(taken > 100, "the fuzz test took almost nothing: {taken}");
}
