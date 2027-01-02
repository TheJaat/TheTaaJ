use super::*;
use crypto::Ours;

const SEED: [u8; 32] = [3; 32];

fn header() -> Header {
    Header {
        name: String::from("hello"),
        version: Version { major: 1, minor: 2, patch: 3 },
        summary: String::from("says hello"),
        needs: alloc::vec![Need { name: String::from("libc"), least: Some(Version { major: 0, minor: 1, patch: 0 }) }, Need { name: String::from("fonts"), least: None }],
    }
}

fn files() -> Vec<Entry<'static>> {
    alloc::vec![
        Entry { kind: Kind::Directory, mode: 0o755, path: "bin", bytes: b"" },
        Entry { kind: Kind::File, mode: 0o755, path: "bin/hello", bytes: b"\x7fELF and the rest" },
        Entry { kind: Kind::Link, mode: 0o777, path: "bin/hi", bytes: b"hello" },
        Entry { kind: Kind::File, mode: 0o644, path: "share/hello/greeting", bytes: b"hello, world\n" },
    ]
}

const CLASSIC: Policy = Policy::AcceptClassic;

/// The key these tests sign with: Ed25519 alone, as before pkgsig-pq-1
/// (the hybrid ones are below, and stream.rs's tests sign with one).
fn signer() -> Signer {
    Signer::from_seed::<Ours>(&SEED).unwrap()
}

fn public() -> PublicKey {
    signer().public::<Ours>()
}

#[test]
fn made_and_read_back() {
    let bytes = build::<Ours>(&header(), "uses net\n", &files(), &signer(), &[0; 32]).unwrap();
    let package = open::<Ours>(&bytes, &[public()], CLASSIC).unwrap();
    assert_eq!(package.header, header());
    assert_eq!(package.manifest, "uses net\n");
    assert_eq!(package.files, files());
    assert_eq!(package.signer, public());
    let empty = build::<Ours>(&Header { needs: Vec::new(), summary: String::new(), ..header() }, "", &[], &signer(), &[0; 32]).unwrap();
    assert!(open::<Ours>(&empty, &[public()], CLASSIC).unwrap().files.is_empty());
}

#[cfg(feature = "audited")]
#[test]
fn either_suite_reads_the_others() {
    let bytes = build::<Ours>(&header(), "", &files(), &signer(), &[0; 32]).unwrap();
    assert!(open::<crypto::Audited>(&bytes, &[public()], CLASSIC).is_ok());
    let bytes = build::<crypto::Audited>(&header(), "", &files(), &signer(), &[0; 32]).unwrap();
    assert!(open::<Ours>(&bytes, &[public()], CLASSIC).is_ok());
}

#[test]
fn every_byte_changed_is_refused() {
    let bytes = build::<Ours>(&header(), "uses net\n", &files(), &signer(), &[0; 32]).unwrap();
    for at in 0..bytes.len() {
        let mut changed = bytes.clone();
        changed[at] ^= 0x20;
        assert!(open::<Ours>(&changed, &[public()], CLASSIC).is_err(), "byte {at}");
    }
    assert_eq!(open::<Ours>(&bytes, &[PublicKey::Ed25519(Ours::ed25519_public(&[4; 32]))], CLASSIC), Err(Error::Signature(signature::Refused::UntrustedKey)));
    assert_eq!(open::<Ours>(&bytes[..bytes.len() - 1], &[public()], CLASSIC), Err(Error::Signature(signature::Refused::Unsigned)));
}

/// The signed bytes of a package with this header text, manifest and
/// table, and these bytes after it - not built by `build`, so that what
/// `build` would not make can be tried.
/// A file's line in a package's table: kind, mode, path, size, hash.
type Row<'a> = (u8, u16, &'a str, u64, [u8; 32]);

fn raw(header: &str, manifest: &[u8], table: &[Row], data: &[u8]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&(header.len() as u32).to_le_bytes());
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(&(manifest.len() as u32).to_le_bytes());
    out.extend_from_slice(manifest);
    out.extend_from_slice(&(table.len() as u32).to_le_bytes());
    for &(kind, mode, path, size, hash) in table {
        out.push(kind);
        out.extend_from_slice(&mode.to_le_bytes());
        out.extend_from_slice(&(path.len() as u16).to_le_bytes());
        out.extend_from_slice(path.as_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&hash);
    }
    out.extend_from_slice(data);
    out
}

fn read(bytes: &[u8]) -> Result<Package<'_>, Error> {
    parse::<Ours>(bytes, PublicKey::Ed25519([0; 32]))
}

const GOOD: &str = "package a\nversion 1.0.0\n";

#[test]
fn headers_refused() {
    for (text, why) in [
        ("version 1.0.0\n", "no package line"),
        ("package a\n", "no version line"),
        ("package a\nversion 1.0.0", "its last line is not ended"),
        ("package a\nversion 1.0\n", "a version that is not X.Y.Z"),
        ("package a\nversion 1.0.0\nversion 1.0.1\n", "a line twice, or a name or summary not allowed"),
        ("package A\nversion 1.0.0\n", "a line twice, or a name or summary not allowed"),
        ("package a\nversion 1.0.0\nlicence free\n", "a line this format does not have"),
        ("package a\nversion 1.0.0\n\n", "a line that is not \"key value\""),
        ("package a\nversion 1.0.0\nneeds a\n", "it needs itself"),
        ("package a\nversion 1.0.0\nneeds b\nneeds b 1.0.0\n", "a need's name not allowed, or twice"),
        ("package a\nversion 1.0.0\nneeds b 01.0.0\n", "a need's version that is not X.Y.Z"),
        ("package a\nversion 1.0.0\nsummary  padded\n", "a line twice, or a name or summary not allowed"),
        ("package a\r\nversion 1.0.0\n", "a line twice, or a name or summary not allowed"),
    ] {
        assert_eq!(read(&raw(text, b"", &[], b"")), Err(Error::Header(why)), "{text:?}");
    }
    assert!(read(&raw(GOOD, b"", &[], b"")).is_ok());
    let many: String = (0..=NEEDS_MAX).map(|n| alloc::format!("needs p{n}\n")).collect();
    assert_eq!(read(&raw(&alloc::format!("{GOOD}{many}"), b"", &[], b"")), Err(Error::TooBig));
    assert_eq!(read(&raw(GOOD, &[0xFF], &[], b"")), Err(Error::Manifest));
    assert_eq!(read(b"TAAJPKG2"), Err(Error::NotAPackage));
    assert_eq!(read(b"TAAJ"), Err(Error::NotAPackage));
}

#[test]
fn entries_refused() {
    let hash = |bytes: &[u8]| Ours::sha256(bytes);
    let bad = [
        (1, 0o644, "/abs", 1, hash(b"x"), &b"x"[..], Error::Entry),
        (1, 0o644, "a/../b", 1, hash(b"x"), b"x", Error::Entry),
        (1, 0o644, "./a", 1, hash(b"x"), b"x", Error::Entry),
        (1, 0o644, "a//b", 1, hash(b"x"), b"x", Error::Entry),
        (1, 0o644, "a/", 1, hash(b"x"), b"x", Error::Entry),
        (1, 0o644, "", 1, hash(b"x"), b"x", Error::Entry),
        (1, 0o644, "a\nb", 1, hash(b"x"), b"x", Error::Entry),
        (1, 0o10000, "a", 1, hash(b"x"), b"x", Error::Entry),
        (4, 0o644, "a", 1, hash(b"x"), b"x", Error::Entry),
        (2, 0o755, "d", 1, [0; 32], b"x", Error::Entry),
        (3, 0o777, "l", 0, hash(b""), b"", Error::Entry),
        (1, 0o644, "a", 1, hash(b"y"), b"x", Error::Hash),
        (1, 0o644, "a", 2, hash(b"x"), b"x", Error::Truncated),
        (1, 0o644, "a", 1, hash(b"x"), b"xy", Error::Truncated),
    ];
    for (kind, mode, path, size, hash, data, error) in bad {
        assert_eq!(read(&raw(GOOD, b"", &[(kind, mode, path, size, hash)], data)), Err(error), "{path:?} {kind}");
    }
    let long_name = "n".repeat(COMPONENT_MAX + 1);
    assert_eq!(read(&raw(GOOD, b"", &[(1, 0, &long_name, 0, hash(b""))], b"")), Err(Error::Entry));
    let long_path = ["n"; 129].join("/");
    assert_eq!(read(&raw(GOOD, b"", &[(1, 0, &long_path, 0, hash(b""))], b"")), Err(Error::Entry));
    let name64 = "n".repeat(COMPONENT_MAX);
    assert!(read(&raw(GOOD, b"", &[(1, 0, &name64, 0, hash(b""))], b"")).is_ok());
    // Where the records are, and a "var" that is not a directory.
    for path in ["var/packages", "var/packages/ls", "var"] {
        assert_eq!(read(&raw(GOOD, b"", &[(1, 0, path, 1, hash(b"x"))], b"x")), Err(Error::Entry), "{path}");
    }
    assert!(read(&raw(GOOD, b"", &[(2, 0o755, "var", 0, [0; 32]), (1, 0, "var/packagesx", 1, hash(b"x"))], b"x")).is_ok());
    assert_eq!(read(&raw(GOOD, b"", &[(2, 0o755, "var/packages", 0, [0; 32])], b"")), Err(Error::Entry));
    // Links whose targets are not text, or hold a zero.
    assert_eq!(read(&raw(GOOD, b"", &[(3, 0, "l", 2, hash(b"a\0"))], b"a\0")), Err(Error::Entry));
    assert_eq!(read(&raw(GOOD, b"", &[(3, 0, "l", 1, hash(&[0xFF]))], &[0xFF])), Err(Error::Entry));
    // Too many files.
    let mut too_many = raw(GOOD, b"", &[], b"");
    let at = too_many.len() - 4;
    too_many[at..].copy_from_slice(&(FILES_MAX as u32 + 1).to_le_bytes());
    assert_eq!(read(&too_many), Err(Error::TooBig));
}

#[test]
fn paths_that_clash() {
    let x = Ours::sha256(b"x");
    let cases: [(&[Row], &[u8]); 4] = [
        (&[(1, 0, "a", 1, x), (1, 0, "a", 1, x)], b"xx"),
        (&[(1, 0, "a", 1, x), (1, 0, "a/b", 1, x)], b"xx"),
        (&[(3, 0, "l", 1, x), (1, 0, "l/b/c", 1, x)], b"xx"),
        (&[(2, 0, "d", 0, [0; 32]), (1, 0, "d", 1, x)], b"x"),
    ];
    for (table, data) in cases {
        assert_eq!(read(&raw(GOOD, b"", table, data)), Err(Error::Clash), "{table:?}");
    }
    assert!(read(&raw(GOOD, b"", &[(2, 0, "d", 0, [0; 32]), (1, 0, "d/b", 1, x), (1, 0, "db", 1, x)], b"xx")).is_ok());
}

#[test]
fn what_build_will_not_make() {
    let dir_with_bytes = [Entry { kind: Kind::Directory, mode: 0o755, path: "d", bytes: b"x" }];
    assert_eq!(build::<Ours>(&header(), "", &dir_with_bytes, &signer(), &[0; 32]), Err(Error::Entry));
    let bad_name = Header { name: String::from("Hello"), ..header() };
    assert!(build::<Ours>(&bad_name, "", &[], &signer(), &[0; 32]).is_err());
    let long = "p".repeat(PATH_MAX + 1);
    let long_path = [Entry { kind: Kind::File, mode: 0, path: &long, bytes: b"" }];
    assert_eq!(build::<Ours>(&header(), "", &long_path, &signer(), &[0; 32]), Err(Error::Entry));
    assert_eq!(build::<Ours>(&header(), &"m".repeat(MANIFEST_MAX + 1), &[], &signer(), &[0; 32]), Err(Error::TooBig));
}

#[test]
fn versions() {
    assert_eq!(Version::parse("1.2.3"), Some(Version { major: 1, minor: 2, patch: 3 }));
    assert_eq!(Version::parse("0.0.0"), Some(Version { major: 0, minor: 0, patch: 0 }));
    for wrong in ["1.2", "1.2.3.4", "01.2.3", "1.2.-3", "1.2.a", "", "1..3", "1234567890.0.0", "+1.2.3"] {
        assert_eq!(Version::parse(wrong), None, "{wrong}");
    }
    assert!(Version::parse("1.10.0") > Version::parse("1.9.9"));
    assert!(Version::parse("2.0.0") > Version::parse("1.99.99"));
    assert_eq!(alloc::format!("{}", Version { major: 4, minor: 0, patch: 12 }), "4.0.12");
}

#[test]
fn names() {
    for good in ["a", "libc", "gtk+3", "x-1.2", "9p"] {
        assert!(valid_name(good), "{good}");
    }
    for bad in ["", "A", "-a", ".a", "a b", "a/b", &"a".repeat(NAME_MAX + 1)] {
        assert!(!valid_name(bad), "{bad}");
    }
}

#[test]
fn every_error_says_something() {
    use signature::Refused;
    for error in [
        Error::Signature(Refused::Unsigned), Error::Signature(Refused::Unknown), Error::Signature(Refused::UntrustedKey),
        Error::Signature(Refused::Forged), Error::NotAPackage, Error::Truncated, Error::TooBig, Error::Header("x"), Error::Manifest,
        Error::Entry, Error::Clash, Error::Hash,
    ] {
        assert!(!alloc::format!("{error}").is_empty());
    }
}

#[test]
fn packagefs_directory_is_kept_out() {
    for path in ["packages", "packages/active", "packages/trusted/k.pub"] {
        assert!(!valid_path(path), "{path}");
    }
    assert!(valid_path("packagesx") && valid_path("bin/packages") && valid_path("share/packages/x"));
}

#[test]
fn a_header_peeked() {
    let bytes = build::<Ours>(&header(), "", &files(), &signer(), &[0; 32]).unwrap();
    assert_eq!(peek_header(&bytes[..200]), Ok(header()));
    assert_eq!(peek_header(b"TAAJPKG0"), Err(Error::NotAPackage));
    assert_eq!(peek_header(&bytes[..12]), Err(Error::Truncated));
}

// ---- hybrid signatures (pkgsig-pq-1) ----

/// A hybrid key from a seed of `byte`s: its Ed25519 half's seed is 32 of
/// them.
fn hybrid(byte: u8) -> Signer {
    Signer::from_seed::<Ours>(&[byte; signature::SEED_HYBRID]).unwrap()
}

#[test]
fn a_hybrid_package() {
    let key = hybrid(6);
    let public = key.public::<Ours>();
    let bytes = build::<Ours>(&header(), "uses net\n", &files(), &key, &[1; 32]).unwrap();
    for policy in [Policy::AcceptClassic, Policy::RequireHybrid] {
        let package = open::<Ours>(&bytes, &[public.clone()], policy).unwrap();
        assert_eq!((package.header, package.files, package.signer), (header(), files(), public.clone()));
    }
    // Either half of its signature wrong: refused.
    let block = bytes.len() - signature::BLOCK_HYBRID;
    for at in [block, block + 2000, bytes.len() - 64, bytes.len() - 1] {
        let mut changed = bytes.clone();
        changed[at] ^= 0x04;
        assert_eq!(open::<Ours>(&changed, &[public.clone()], CLASSIC), Err(Error::Signature(signature::Refused::Forged)), "byte {at}");
    }
    // Not by another hybrid key, nor by its own Ed25519 half as a key.
    let half = PublicKey::Ed25519(Ours::ed25519_public(&[6; 32]));
    assert_eq!(open::<Ours>(&bytes, &[hybrid(7).public::<Ours>(), half], CLASSIC), Err(Error::Signature(signature::Refused::UntrustedKey)));
}

#[cfg(feature = "audited")]
#[test]
fn either_suite_reads_the_others_hybrid() {
    let public = hybrid(6).public::<Ours>();
    let bytes = build::<Ours>(&header(), "", &files(), &hybrid(6), &[1; 32]).unwrap();
    assert!(open::<crypto::Audited>(&bytes, &[public.clone()], Policy::RequireHybrid).is_ok());
    let audited = Signer::from_seed::<crypto::Audited>(&[6; 64]).unwrap();
    let bytes = build::<crypto::Audited>(&header(), "", &files(), &audited, &[1; 32]).unwrap();
    assert!(open::<Ours>(&bytes, &[public], Policy::RequireHybrid).is_ok());
}

#[test]
fn a_classic_package_under_each_policy() {
    let bytes = build::<Ours>(&header(), "", &files(), &signer(), &[0; 32]).unwrap();
    assert!(open::<Ours>(&bytes, &[public()], Policy::AcceptClassic).is_ok());
    assert_eq!(open::<Ours>(&bytes, &[public()], Policy::RequireHybrid), Err(Error::Signature(signature::Refused::ClassicOnly)));
    assert_eq!(
        alloc::format!("{}", Error::Signature(signature::Refused::ClassicOnly)),
        "signed with Ed25519 alone, and hybrid signatures are required"
    );
}

#[test]
fn a_hybrid_package_downgraded_is_refused() {
    let key = hybrid(6);
    let public = key.public::<Ours>();
    let half = PublicKey::Ed25519(Ours::ed25519_public(&[6; 32]));
    let bytes = build::<Ours>(&header(), "", &files(), &key, &[1; 32]).unwrap();
    let unsigned = &bytes[..bytes.len() - signature::BLOCK_HYBRID];
    // Its ML-DSA half stripped, the rest made a version 1 block.
    let mut stripped = unsigned.to_vec();
    let mut tail = bytes[bytes.len() - signature::BLOCK..].to_vec();
    tail[4] = signature::VERSION;
    tail[5] = signature::ED25519;
    tail[6..38].copy_from_slice(&half.id::<Ours>());
    stripped.extend_from_slice(&tail);
    // Signed afresh with the Ed25519 half alone: what someone who could
    // forge Ed25519 - or had stolen that half - would make.
    let mut resigned = unsigned.to_vec();
    resigned.extend_from_slice(&signature::sign::<Ours>(CONTEXT, unsigned, &Signer::from_seed::<Ours>(&[6; 32]).unwrap(), &[0; 32]));
    let refused = |bytes: &[u8], trusted: &[PublicKey]| open::<Ours>(bytes, trusted, CLASSIC).err();
    let refusal = |why| Some(Error::Signature(why));
    for down in [&stripped, &resigned] {
        // Even under the policy that takes Ed25519 alone: the key trusted
        // is hybrid.
        assert_eq!(refused(down, &[public.clone()]), refusal(signature::Refused::UntrustedKey));
        assert_eq!(refused(down, &[public.clone(), half.clone()]), refusal(signature::Refused::Downgraded));
        assert_eq!(open::<Ours>(down, &[public.clone()], Policy::RequireHybrid).err(), refusal(signature::Refused::ClassicOnly));
    }
    // The half trusted alone, the hybrid key not: the stripped half was
    // made over a version 2 message, and is no version 1 signature.
    assert_eq!(refused(&stripped, &[half.clone()]), refusal(signature::Refused::Forged));
    assert_eq!(
        alloc::format!("{}", Error::Signature(signature::Refused::Downgraded)),
        "signed with Ed25519 alone by a key trusted only as hybrid"
    );
}

#[test]
fn the_policy_file() {
    assert_eq!(active::policy(None), Policy::AcceptClassic);
    assert_eq!(active::policy(Some(b"classic\n")), Policy::AcceptClassic);
    assert_eq!(active::policy(Some(b"hybrid\n")), Policy::RequireHybrid);
    // Not understood: not loosened.
    for text in [&b""[..], b"Classic", b"classic hybrid", b"none"] {
        assert_eq!(active::policy(Some(text)), Policy::RequireHybrid, "{text:?}");
    }
}

#[test]
fn catalogues_only_of_the_packages_own_domain() {
    let file = Kind::File;
    assert!(catalogue_allowed("notes", "share/locale/de/LC_MESSAGES/notes.mo", file));
    assert!(catalogue_allowed("locale", "share/locale/de/LC_MESSAGES/taaj.mo", file));
    assert!(!catalogue_allowed("notes", "share/locale/fr/LC_MESSAGES/taaj.mo", file), "the system's words from another package");
    assert!(!catalogue_allowed("taaj", "share/locale/fr/LC_MESSAGES/taaj.mo", file), "a package named as the system's domain");
    assert!(!catalogue_allowed("notes", "share/locale/de/LC_MESSAGES/other.mo", file));
    assert!(catalogue_allowed("notes", "share/locale/de/LC_MESSAGES/README", file), "not a catalogue");
    assert!(catalogue_allowed("notes", "share/notes/taaj.mo", file) && catalogue_allowed("notes", "bin/notes", file));
    // Links at, under or above share/locale (the code review's finding 2).
    for path in ["share/locale/fr", "share/locale/fr/LC_MESSAGES", "share/locale", "share", "share/locale/fr/LC_MESSAGES/notes.mo"] {
        assert!(!catalogue_allowed("notes", path, Kind::Link), "a link at {path}");
    }
    assert!(catalogue_allowed("notes", "share/notes/fr", Kind::Link) && catalogue_allowed("notes", "share/localex", Kind::Link));
    assert!(catalogue_allowed("notes", "share/locale/fr", Kind::Directory));
}
