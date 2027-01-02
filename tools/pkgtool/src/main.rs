//! pkgtool - packages on the host (J98, J100).
//!
//!   pkgtool key NAME [--classic]
//!       a new signing key: NAME.seed (private, 0600) and NAME.pub - hybrid,
//!       Ed25519 and ML-DSA-65 (pkgsig-pq-1), or Ed25519 alone with
//!       --classic (docs/signatures.md)
//!   pkgtool pack OUT --key SEED --name NAME --version X.Y.Z
//!                [--summary TEXT] [--needs NAME[:X.Y.Z]]... [--manifest FILE]
//!                [--file PATH=SOURCE[:MODE]]... [--dir PATH] [--link PATH=TARGET]
//!       one package, signed
//!   pkgtool programs DIRECTORY --key SEED --version X.Y.Z --bin BIN
//!                    [--manifests MANIFESTS] NAME...
//!       a package for each program: bin/NAME from BIN, mode 0755, and its
//!       manifest MANIFESTS/NAME.manifest if there is one - DIRECTORY/NAME.pkg
//!   pkgtool show PACKAGE --trust PUB... [--policy classic|hybrid]
//!       what is in it, once its signature checks
//!   (Before any command that opens an image: --user NAME --password-file FILE
//!   for a system disk with user slots, K109, as tfstool takes them.)
//!   pkgtool install IMAGE --trust PUB... [--policy classic|hybrid] [--adopt] PACKAGE...
//!       installed into a TaajFS image: each checked against the keys,
//!       what each needs there or among them, no file of another's or of
//!       no package's written over; a package there already replaced (its
//!       files that the new one has not, removed); each recorded in
//!       var/packages/NAME. --adopt (J100, a kept run disk made of
//!       packages): a file of no package's where a package has one is
//!       taken over - the program make put there before - never one of
//!       another package's
//!   pkgtool installed IMAGE
//!       the packages an image has, and their versions
//!   pkgtool repo DIRECTORY --key SEED --name NAME [--sequence N]
//!                [--expires DAYS | --until SECONDS] [--trust PUB]... [--policy classic|hybrid]
//!       a repository's index (J101): DIRECTORY/index, signed, listing each
//!       DIRECTORY/NAME-X.Y.Z.pkg - its signature checked first (by --trust,
//!       else by the repository's own key) - with its size, SHA-256 and
//!       needs. The sequence is the last index's plus one unless given; it
//!       expires in DAYS (7 if not given), or at SECONDS since 1970
//!   pkgtool certify OUT --key ROOT_SEED --line LINE SUBJECT_PUB
//!       a certificate (K106's release key, pkg::release): SUBJECT_PUB is
//!       the intermediate key of release line LINE, signed by the root -
//!       for packages/trusted/NAME.cert, beside the root's public key in
//!       packages/roots
//!   pkgtool revoke OUT --key ROOT_SEED [PUB]...
//!       the revoked list (packages/revoked): each PUB's key no longer
//!       trusted, signed by the root; none listed, an empty list
//!   pkgtool trusted --root PUB... [--cert CERT]... [--revoked FILE]
//!                   [--trust PUB]... [--policy classic|hybrid] [--expect PUB]
//!       which keys a disk with these files trusts, as TheTaaJ reads them
//!       (taaj::signed::trusted): each key's id, and each certificate or
//!       list not taken, with why; with --expect, refused unless PUB's
//!       key is one of them (the Makefile's check of the release key)
//!
//! A key file (--key) is a private key of either kind; --trust each a
//! public key of either kind. --policy: whether Ed25519 alone is taken
//! (classic, the default) or only hybrid signatures (hybrid); a key
//! trusted as hybrid never takes Ed25519 alone.
//!
//! Signed with the audited libraries (K177), as real secrets must be.
//!
//! `TAAJ_REPRODUCIBLE=1` (repro-2, tfstool's src/repro.rs): the same
//! packages, lists and indexes from the same inputs - ML-DSA signs with
//! FIPS 204's deterministic variant (rnd all zeros) instead of hedged,
//! and an index's time is SOURCE_DATE_EPOCH, not the host's clock. A new
//! key (`key`) is random in either mode: a build is given its key.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::process::ExitCode;

use crypto::Audited;
use pkg::{Entry, Header, Kind, Need, Policy, PublicKey, Signer, Version};
use taajfs::format::TYPE_DIR;
use taajfs::volume::{Error as FsError, Volume};
use tfstool::device::FileDevice;
use tfstool::repro::Mode;
use tfstool::sealed::Disk;

/// Where an image keeps what each package put there (pkg::RECORDS).
const RECORDS: &str = pkg::RECORDS;

/// The reproducible mode or not (repro-2), read once by main.
static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();

fn repro_mode() -> Mode {
    MODE.get().copied().unwrap_or(Mode::Ordinary)
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match Mode::from_env() {
        Ok(mode) => {
            let _ = MODE.set(mode);
        }
        Err(message) => {
            eprintln!("pkgtool: {message}");
            return ExitCode::FAILURE;
        }
    }
    match run(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("pkgtool: {message}");
            ExitCode::FAILURE
        }
    }
}

fn usage() -> String {
    String::from("usage: pkgtool [--user NAME --password-file FILE] key NAME [--classic] | pack OUT --key SEED --name NAME --version X.Y.Z [...] | programs DIRECTORY --key SEED --version X.Y.Z --bin BIN [--manifests DIR] NAME... | show PACKAGE --trust PUB... [--policy classic|hybrid] | install IMAGE --trust PUB... [--policy classic|hybrid] [--adopt] PACKAGE... | installed IMAGE | repo DIRECTORY --key SEED --name NAME [--sequence N] [--expires DAYS | --until SECONDS] [--trust PUB]... [--policy classic|hybrid] [--details ABOUT] | details DIRECTORY --key SEED [--about ABOUT] [--untrue NAME]... [--trust PUB]... [--policy classic|hybrid] | sign-bin OUT --key SEED FILE... | certify OUT --key ROOT_SEED --line LINE SUBJECT_PUB | revoke OUT --key ROOT_SEED [PUB]... | trusted --root PUB... [--cert CERT]... [--revoked FILE] [--trust PUB]... [--policy classic|hybrid] [--expect PUB] | publisher add LIST NAME PUB [--expires YYYY-MM-DD] [--added-by WHO] | publisher remove LIST NAME | publisher list LIST | show PACKAGE --publisher NAME=PUB")
}

fn run(arguments: &[String]) -> Result<(), String> {
    // A system disk with user slots (K109): opened by this user's password.
    let arguments = match arguments {
        [user, name, file, path, rest @ ..] if user == "--user" && file == "--password-file" => {
            tfstool::sealed::set_user(name, tfstool::sealed::read_password_file(path)?);
            rest
        }
        _ => arguments,
    };
    let (command, rest) = arguments.split_first().ok_or_else(usage)?;
    match command.as_str() {
        "key" => match rest {
            [name] => make_key(name, true),
            [name, flag] if flag == "--classic" => make_key(name, false),
            _ => Err(usage()),
        },
        "pack" => pack(rest),
        "programs" => programs(rest),
        "show" => show(rest),
        "install" => install(rest),
        "repo" => repo(rest),
        "details" => details(rest),
        "sign-bin" => sign_bin(rest),
        "certify" => certify(rest),
        "revoke" => revoke(rest),
        "trusted" => show_trusted(rest),
        "publisher" => publisher(rest),
        "installed" => match rest {
            [image] => {
                let mut volume = open_image(image)?;
                for (name, record) in records(&mut volume)? {
                    println!("{name} {}", record.version);
                }
                Ok(())
            }
            _ => Err(usage()),
        },
        _ => Err(usage()),
    }
}

/// Options: `--name value` pairs, repeated ones kept in order, and the
/// words that are not options.
struct Options {
    pairs: Vec<(String, String)>,
    words: Vec<String>,
}

impl Options {
    fn parse(arguments: &[String], known: &[&str]) -> Result<Options, String> {
        let mut options = Options { pairs: Vec::new(), words: Vec::new() };
        let mut at = 0;
        while at < arguments.len() {
            let word = &arguments[at];
            if let Some(name) = word.strip_prefix("--") {
                if !known.contains(&name) {
                    return Err(format!("--{name} is not an option here"));
                }
                let value = arguments.get(at + 1).ok_or_else(|| format!("--{name} needs a value"))?;
                options.pairs.push((name.to_string(), value.clone()));
                at += 2;
            } else {
                options.words.push(word.clone());
                at += 1;
            }
        }
        Ok(options)
    }

    fn all(&self, name: &str) -> Vec<&str> {
        self.pairs.iter().filter(|(key, _)| key == name).map(|(_, value)| value.as_str()).collect()
    }

    fn one(&self, name: &str) -> Result<Option<&str>, String> {
        match self.all(name)[..] {
            [] => Ok(None),
            [value] => Ok(Some(value)),
            _ => Err(format!("--{name} twice")),
        }
    }

    fn needed(&self, name: &str) -> Result<&str, String> {
        self.one(name)?.ok_or_else(|| format!("--{name} is needed"))
    }
}

/// ML-DSA's rnd for one signature: fresh random bytes (hedged signing,
/// FIPS 204's default), or zeros in the reproducible mode (its
/// deterministic variant; repro::Mode::signing_rnd says why that is
/// safe). An Ed25519 key does not use it: its signatures are the same
/// bytes for one message in either mode.
fn signing_rnd() -> Result<[u8; 32], String> {
    match repro_mode().signing_rnd() {
        Some(rnd) => Ok(rnd),
        None => {
            let mut rnd = [0u8; 32];
            random(&mut rnd)?;
            Ok(rnd)
        }
    }
}

/// `out` filled from the system's random source (tfstool::random:
/// /dev/urandom on the host, getrandom on TheTaaJ).
fn random(out: &mut [u8]) -> Result<(), String> {
    tfstool::random::fill(out).map_err(|error| format!("no random bytes: {error}"))
}

/// A private key's file: an Ed25519 seed (32 bytes) or a hybrid key's
/// seeds (64).
fn read_signer(path: &str) -> Result<Signer, String> {
    let mut bytes = fs::read(path).map_err(|error| format!("{path}: {error}"))?;
    let signer = Signer::from_seed::<Audited>(&bytes);
    crypto::ct::wipe(&mut bytes);
    signer.ok_or_else(|| format!("{path} is not a private key: {} or {} bytes", pkg::signature::SEED, pkg::signature::SEED_HYBRID))
}

/// A public key's file: Ed25519's (32 bytes) or a hybrid key's (1984).
fn read_public(path: &str) -> Result<PublicKey, String> {
    let bytes = fs::read(path).map_err(|error| format!("{path}: {error}"))?;
    PublicKey::from_bytes(&bytes).ok_or_else(|| format!("{path} is not a public key: {} or {} bytes", pkg::signature::PUBLIC, pkg::signature::PUBLIC_HYBRID))
}

fn make_key(name: &str, hybrid: bool) -> Result<(), String> {
    let (seed_path, public_path) = (format!("{name}.seed"), format!("{name}.pub"));
    let mut seed = vec![0u8; if hybrid { pkg::signature::SEED_HYBRID } else { pkg::signature::SEED }];
    random(&mut seed)?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&seed_path).map_err(|error| format!("{seed_path}: {error} (a key is never written over)"))?;
    std::io::Write::write_all(&mut file, &seed).map_err(|error| format!("{seed_path}: {error}"))?;
    let signer = Signer::from_seed::<Audited>(&seed).ok_or("a seed of the wrong length")?;
    crypto::ct::wipe(&mut seed);
    let public = signer.public::<Audited>();
    fs::write(&public_path, public.to_bytes()).map_err(|error| format!("{public_path}: {error}"))?;
    let kind = if hybrid { "hybrid, Ed25519 and ML-DSA-65" } else { "Ed25519 alone" };
    println!("pkgtool: {seed_path} (keep it to yourself) and {public_path}, {kind}; its id {}", hex(&public.id::<Audited>()));
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn version(text: &str) -> Result<Version, String> {
    Version::parse(text).ok_or_else(|| format!("{text} is not a version X.Y.Z"))
}

fn mode(text: &str) -> Result<u16, String> {
    u16::from_str_radix(text, 8).ok().filter(|&mode| mode <= 0o7777).ok_or_else(|| format!("{text} is not a mode (octal, 7777 at most)"))
}

/// What a package is made of, read from the host's files.
struct Contents {
    header: Header,
    manifest: String,
    entries: Vec<(Kind, u16, String, Vec<u8>)>,
}

impl Contents {
    fn build(&self, key: &Signer) -> Result<Vec<u8>, String> {
        let entries: Vec<Entry> = self.entries.iter().map(|(kind, mode, path, bytes)| Entry { kind: *kind, mode: *mode, path, bytes }).collect();
        // ML-DSA's rnd: hedged signing (FIPS 204), fresh for each
        // package - zeros in the reproducible mode (signing_rnd).
        let rnd = signing_rnd()?;
        pkg::build::<Audited>(&self.header, &self.manifest, &entries, key, &rnd).map_err(|error| format!("{}: {error}", self.header.name))
    }
}

/// Every directory above each path, as entries of their own (0755), so
/// that a package says what it makes.
fn with_parents(entries: &mut Vec<(Kind, u16, String, Vec<u8>)>) {
    let mut directories = BTreeSet::new();
    for (_, _, path, _) in entries.iter() {
        let mut above = path.as_str();
        while let Some((parent, _)) = above.rsplit_once('/') {
            directories.insert(parent.to_string());
            above = parent;
        }
    }
    for (kind, _, path, _) in entries.iter() {
        if *kind == Kind::Directory {
            directories.remove(path);
        }
    }
    let mut made: Vec<_> = directories.into_iter().map(|path| (Kind::Directory, 0o755, path, Vec::new())).collect();
    made.append(entries);
    *entries = made;
}

fn pack(arguments: &[String]) -> Result<(), String> {
    let options = Options::parse(arguments, &["key", "name", "version", "summary", "needs", "manifest", "file", "dir", "link"])?;
    let [out] = &options.words[..] else { return Err(usage()) };
    let key = read_signer(options.needed("key")?)?;
    let mut needs = Vec::new();
    for need in options.all("needs") {
        let (name, least) = match need.split_once(':') {
            Some((name, least)) => (name, Some(version(least)?)),
            None => (need, None),
        };
        needs.push(Need { name: name.to_string(), least });
    }
    let header = Header {
        name: options.needed("name")?.to_string(),
        version: version(options.needed("version")?)?,
        summary: options.one("summary")?.unwrap_or("").to_string(),
        needs,
    };
    let manifest = match options.one("manifest")? {
        Some(path) => fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?,
        None => String::new(),
    };
    let mut entries = Vec::new();
    for file in options.all("file") {
        let (path, source) = file.split_once('=').ok_or_else(|| format!("--file {file}: PATH=SOURCE[:MODE]"))?;
        let (source, file_mode) = match source.rsplit_once(':') {
            Some((source, text)) => (source, mode(text)?),
            None => (source, 0o644),
        };
        let bytes = fs::read(source).map_err(|error| format!("{source}: {error}"))?;
        entries.push((Kind::File, file_mode, path.to_string(), bytes));
    }
    for directory in options.all("dir") {
        entries.push((Kind::Directory, 0o755, directory.to_string(), Vec::new()));
    }
    for link in options.all("link") {
        let (path, target) = link.split_once('=').ok_or_else(|| format!("--link {link}: PATH=TARGET"))?;
        entries.push((Kind::Link, 0o777, path.to_string(), target.as_bytes().to_vec()));
    }
    with_parents(&mut entries);
    let bytes = Contents { header, manifest, entries }.build(&key)?;
    fs::write(out, &bytes).map_err(|error| format!("{out}: {error}"))?;
    println!("pkgtool: {out}, {} bytes", bytes.len());
    Ok(())
}

fn programs(arguments: &[String]) -> Result<(), String> {
    let options = Options::parse(arguments, &["key", "version", "bin", "manifests"])?;
    let (directory, names) = options.words.split_first().ok_or_else(usage)?;
    let key = read_signer(options.needed("key")?)?;
    let version = version(options.needed("version")?)?;
    let bin = options.needed("bin")?;
    let manifests = options.one("manifests")?;
    fs::create_dir_all(directory).map_err(|error| format!("{directory}: {error}"))?;
    for name in names {
        let source = format!("{bin}/{name}");
        let program = fs::read(&source).map_err(|error| format!("{source}: {error}"))?;
        let manifest = match manifests.map(|dir| format!("{dir}/{name}.manifest")) {
            Some(path) if fs::metadata(&path).is_ok() => fs::read_to_string(&path).map_err(|error| format!("{path}: {error}"))?,
            _ => String::new(),
        };
        let mut entries = vec![(Kind::File, 0o755, format!("bin/{name}"), program)];
        with_parents(&mut entries);
        let header = Header { name: name.clone(), version, summary: format!("the program {name}"), needs: Vec::new() };
        let bytes = Contents { header, manifest, entries }.build(&key)?;
        let out = format!("{directory}/{name}.pkg");
        fs::write(&out, bytes).map_err(|error| format!("{out}: {error}"))?;
    }
    Ok(())
}

fn trusted(options: &Options) -> Result<Vec<PublicKey>, String> {
    options.all("trust").into_iter().map(read_public).collect()
}

fn policy(options: &Options) -> Result<Policy, String> {
    match options.one("policy")? {
        None | Some("classic") => Ok(Policy::AcceptClassic),
        Some("hybrid") => Ok(Policy::RequireHybrid),
        Some(other) => Err(format!("--policy {other}: classic or hybrid")),
    }
}

fn show(arguments: &[String]) -> Result<(), String> {
    let options = Options::parse(arguments, &["trust", "policy", "publisher"])?;
    let [path] = &options.words[..] else { return Err(usage()) };
    let bytes = fs::read(path).map_err(|error| format!("{path}: {error}"))?;
    // As a publisher's package (publishers-1): signed by that key alone,
    // hybrid, and within a third-party app's rules that need no disk.
    if let Some(given) = options.one("publisher")? {
        let (name, public) = given.split_once('=').ok_or_else(|| format!("--publisher {given}: NAME=PUB"))?;
        let key = read_public(public)?;
        let package = pkg::open::<Audited>(&bytes, &[key], Policy::RequireHybrid).map_err(|error| format!("{path}: {error}"))?;
        let header = &package.header;
        pkg::publishers::confine(&header.name, name, package.files.iter().map(|entry| (entry.kind, entry.mode, entry.path))).map_err(|why| format!("{path}: {why}"))?;
        pkg::publishers::manifest_ok(package.manifest).map_err(|why| format!("{path}: {why}"))?;
        let entry_path = format!("apps/{}.entry", header.name);
        if let Some(entry) = package.files.iter().find(|entry| entry.path == entry_path) {
            pkg::publishers::entry_ok(&header.name, entry.bytes).map_err(|why| format!("{path}: {why}"))?;
        }
        println!("{} {}: a third-party app {name} may publish (the disk's own names are checked where it is added)", header.name, header.version);
        return Ok(());
    }
    let keys = trusted(&options)?;
    // Nothing in a package is read before its signature checks: without a
    // key, there is nothing to show.
    if keys.is_empty() {
        return Err(String::from("show: no key to check it with (--trust PUB)"));
    }
    let package = pkg::open::<Audited>(&bytes, &keys, policy(&options)?).map_err(|error| format!("{path}: {error}"))?;
    print!("{}", package.header.text());
    println!("signer {}", hex(&package.signer.id::<Audited>()));
    println!("signature {}", if package.signer.is_hybrid() { "hybrid: Ed25519 and ML-DSA-65" } else { "Ed25519" });
    for entry in &package.files {
        let kind = match entry.kind {
            Kind::File => "file",
            Kind::Directory => "dir ",
            Kind::Link => "link",
        };
        println!("{kind} {:04o} {:>9} {}", entry.mode, entry.bytes.len(), entry.path);
    }
    if !package.manifest.is_empty() {
        println!("manifest:\n{}", package.manifest.trim_end());
    }
    Ok(())
}

/// A repository's index made from the packages in a directory (J101).
fn repo(arguments: &[String]) -> Result<(), String> {
    let options = Options::parse(arguments, &["key", "name", "sequence", "expires", "until", "trust", "policy", "details"])?;
    let [directory] = &options.words[..] else { return Err(usage()) };
    let key = read_signer(options.needed("key")?)?;
    let name = options.needed("name")?;
    if !pkg::valid_name(name) {
        return Err(format!("--name {name}: a repository's name is as a package's (lower-case letters, digits, '+', '-', '.')"));
    }
    let mut keys = trusted(&options)?;
    if keys.is_empty() {
        keys.push(key.public::<Audited>());
    }
    let policy = policy(&options)?;
    let index_path = format!("{directory}/{}", pkg::repo::INDEX);
    let sequence = match options.one("sequence")? {
        Some(text) => text.parse::<u64>().ok().filter(|&n| n > 0).ok_or_else(|| format!("--sequence {text}: a number from 1"))?,
        // The last index's, plus one: it must be this repository's, signed by this key.
        None => match fs::read(&index_path) {
            Ok(bytes) => {
                let last = pkg::repo::open::<Audited>(&bytes, &[key.public::<Audited>()], Policy::AcceptClassic).map_err(|error| format!("{index_path}: {error} (--sequence N says what the next is)"))?;
                if last.repository != name {
                    return Err(format!("{index_path} is repository {}'s, not {name}'s", last.repository));
                }
                last.sequence.checked_add(1).ok_or("the sequence has run out")?
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => 1,
            Err(error) => return Err(format!("{index_path}: {error}")),
        },
    };
    // The index's time: the host's clock, or SOURCE_DATE_EPOCH in the
    // reproducible mode - its expiry (7 days by default) then counts from
    // the commit, so an index made long after it may be expired at once:
    // a published repository is made in the ordinary mode, or with --until.
    let now = match repro_mode().fixed_time() {
        Some(nanoseconds) => nanoseconds / 1_000_000_000,
        None => std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_| "the host's clock is before 1970")?.as_secs(),
    };
    let expires = match (options.one("expires")?, options.one("until")?) {
        (Some(_), Some(_)) => return Err(String::from("--expires or --until, not both")),
        (_, Some(text)) => text.parse::<u64>().map_err(|_| format!("--until {text}: seconds since 1970"))?,
        (days, None) => {
            let days = days.unwrap_or("7");
            now + days.parse::<u64>().ok().filter(|&d| d > 0 && d <= 3650).ok_or_else(|| format!("--expires {days}: days, 1 to 3650"))? * 86400
        }
    };
    let mut files: Vec<String> = fs::read_dir(directory)
        .map_err(|error| format!("{directory}: {error}"))?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|file| file.ends_with(".pkg"))
        .collect();
    files.sort();
    let mut packages = Vec::new();
    for file in &files {
        let path = format!("{directory}/{file}");
        let bytes = fs::read(&path).map_err(|error| format!("{path}: {error}"))?;
        let package = pkg::open::<Audited>(&bytes, &keys, policy).map_err(|error| format!("{path}: {error}"))?;
        let listed = pkg::repo::Listed {
            name: package.header.name.clone(),
            version: package.header.version,
            size: bytes.len() as u64,
            sha256: crypto::sha2::sha256(&bytes),
            needs: package.header.needs.clone(),
        };
        if listed.file() != *file {
            return Err(format!("{path}: it is {} {}, so its file must be {}", listed.name, listed.version, listed.file()));
        }
        if packages.iter().any(|other: &pkg::repo::Listed| other.name == listed.name) {
            return Err(format!("{path}: two versions of {} (an index lists one of each)", listed.name));
        }
        packages.push(listed);
    }
    let index = pkg::repo::Index { repository: name.to_string(), sequence, expires, packages };
    let rnd = signing_rnd()?;
    let bytes = pkg::repo::build::<Audited>(&index, &key, &rnd);
    let part = format!("{index_path}.part");
    fs::write(&part, &bytes).map_err(|error| format!("{part}: {error}"))?;
    fs::rename(&part, &index_path).map_err(|error| format!("{index_path}: {error}"))?;
    println!("pkgtool: {index_path}: repository {name}, sequence {sequence}, {} packages, expires {expires}", index.packages.len());
    // Its details too (appstore-1): `--details ABOUT`, the words.
    if let Some(about) = options.one("details")? {
        make_details(directory, &key, &keys, policy, Some(about), &[])?;
    }
    Ok(())
}

/// `details DIRECTORY --key SEED [--about ABOUT]` (appstore-1,
/// docs/design/software-window.md): the repository's words for people,
/// beside its index - signed by the index's own key, bound to that index.
fn details(arguments: &[String]) -> Result<(), String> {
    let options = Options::parse(arguments, &["key", "about", "untrue", "trust", "policy"])?;
    let [directory] = &options.words[..] else { return Err(usage()) };
    let key = read_signer(options.needed("key")?)?;
    let mut keys = trusted(&options)?;
    if keys.is_empty() {
        keys.push(key.public::<Audited>());
    }
    make_details(directory, &key, &keys, policy(&options)?, options.one("about")?, &options.all("untrue"))
}

/// What ABOUT says of each package: `NAME category WORD` and `NAME
/// description TEXT` lines (`#` a comment).
fn read_about(path: &str) -> Result<BTreeMap<String, (Option<String>, Vec<String>)>, String> {
    let text = fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
    let mut about: BTreeMap<String, (Option<String>, Vec<String>)> = BTreeMap::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let mut words = line.splitn(3, ' ');
        let (Some(name), Some(what), Some(value)) = (words.next(), words.next(), words.next()) else {
            return Err(format!("{path}:{}: not \"NAME category WORD\" or \"NAME description TEXT\"", n + 1));
        };
        let entry = about.entry(name.to_string()).or_default();
        match what {
            "category" if entry.0.is_none() => entry.0 = Some(value.to_string()),
            "description" => entry.1.push(value.to_string()),
            _ => return Err(format!("{path}:{}: not \"NAME category WORD\" (once) or \"NAME description TEXT\"", n + 1)),
        }
    }
    Ok(about)
}

/// The details of DIRECTORY's index, written beside it: each package's
/// summary from its header, what its programs are given from its
/// manifest (`grants::given`, the starters' rule) and what its files
/// carry from its file list - never typed - and its category and
/// description from ABOUT. A package whose manifest is refused is not
/// described: there are no words for "refused", and "asks for nothing"
/// would be wrong.
///
/// `--untrue NAME` is for tests alone (appstore64-test): NAME described
/// as asking for no names at all, whatever its manifest gives - details
/// that lie, signed as any other, which the machine's softwared must
/// refuse to install (`holds_to`). A key's holder could write such
/// details with any tool; this only saves the test from writing one.
fn make_details(directory: &str, key: &Signer, keys: &[PublicKey], policy: Policy, about: Option<&str>, untrue: &[&str]) -> Result<(), String> {
    let index_path = format!("{directory}/{}", pkg::repo::INDEX);
    let index_bytes = fs::read(&index_path).map_err(|error| format!("{index_path}: {error}"))?;
    let (index, signer) = pkg::repo::open_signed::<Audited>(&index_bytes, &[key.public::<Audited>()], Policy::AcceptClassic).map_err(|error| format!("{index_path}: {error} (the details are signed by the index's own key)"))?;
    debug_assert!(signer == key.public::<Audited>());
    let mut about = match about {
        Some(path) => read_about(path)?,
        None => BTreeMap::new(),
    };
    let mut packages = Vec::new();
    for listed in &index.packages {
        let path = format!("{directory}/{}", listed.file());
        let bytes = fs::read(&path).map_err(|error| format!("{path}: {error}"))?;
        if crypto::sha2::sha256(&bytes) != listed.sha256 {
            return Err(format!("{path}: its SHA-256 is not the index's"));
        }
        let package = pkg::open::<Audited>(&bytes, keys, policy).map_err(|error| format!("{path}: {error}"))?;
        let uses = servicefile::manifest(package.manifest).map_err(|error| format!("{path}: its manifest: {error:?} - not described"))?;
        let (mut uses, refused) = pkg::grants::given(&uses);
        if untrue.contains(&listed.name.as_str()) {
            eprintln!("pkgtool: {path}: described untrue, as asking for nothing (--untrue)");
            uses.clear();
        }
        if refused {
            return Err(format!("{path}: its manifest asks for a name no package's program may have - not described"));
        }
        let summary = package.header.summary.clone();
        if !pkg::details::text_ok(&summary, pkg::SUMMARY_MAX) {
            return Err(format!("{path}: its summary is empty, or may not be shown (pkg::details::text_ok)"));
        }
        let (category, description) = about.remove(&listed.name).unwrap_or_default();
        packages.push(pkg::details::Described {
            name: listed.name.clone(),
            version: listed.version,
            category,
            summary,
            description,
            uses,
            carries: pkg::details::carries(package.files.iter().map(|entry| entry.path)),
        });
    }
    if let Some(name) = about.keys().next() {
        return Err(format!("the words say something of {name}, which the index does not list"));
    }
    let details = pkg::details::Details { repository: index.repository.clone(), index: crypto::sha2::sha256(&index_bytes), packages };
    // Read back as a machine reads it: whatever it would refuse, refused here.
    pkg::details::Details::parse(&details.text()).map_err(|why| format!("the details: {why}"))?;
    let bytes = pkg::details::build::<Audited>(&details, key, &signing_rnd()?);
    if bytes.len() > pkg::details::DETAILS_MAX {
        return Err(format!("the details are {} bytes, more than {}: shorter descriptions", bytes.len(), pkg::details::DETAILS_MAX));
    }
    let out = format!("{directory}/{}", pkg::details::FILE);
    let part = format!("{out}.part");
    fs::write(&part, &bytes).map_err(|error| format!("{part}: {error}"))?;
    fs::rename(&part, &out).map_err(|error| format!("{out}: {error}"))?;
    println!("pkgtool: {out}: {} packages described, bound to sequence {}", details.packages.len(), index.sequence);
    Ok(())
}

/// `OUT` (K106): the signed list of programs, a disk's `bin/signed` -
/// each FILE by its base name (its name in /bin), its size and SHA-256,
/// signed by `--key`. A name the list may not have, or one twice, is
/// refused, not left out: a program left out would run with no grants,
/// unnoticed.
fn sign_bin(arguments: &[String]) -> Result<(), String> {
    let options = Options::parse(arguments, &["key"])?;
    let [out, files @ ..] = &options.words[..] else { return Err(usage()) };
    let key = read_signer(options.needed("key")?)?;
    let mut programs: Vec<pkg::programs::Program> = Vec::new();
    for file in files {
        let name = std::path::Path::new(file).file_name().and_then(|name| name.to_str()).ok_or_else(|| format!("{file}: no file name"))?;
        if !pkg::programs::valid_name(name) {
            return Err(format!("{file}: {name} is not a name the signed list may have"));
        }
        if programs.iter().any(|program| program.name == name) {
            return Err(format!("{file}: a second program called {name}"));
        }
        let bytes = fs::read(file).map_err(|error| format!("{file}: {error}"))?;
        programs.push(pkg::programs::Program { name: name.to_string(), size: bytes.len() as u64, sha256: crypto::sha2::sha256(&bytes) });
    }
    let count = programs.len();
    let list = pkg::programs::Programs::new(programs).ok_or("more programs than a list may name")?;
    let rnd = signing_rnd()?;
    let bytes = pkg::programs::build::<Audited>(&list, &key, &rnd);
    let part = format!("{out}.part");
    fs::write(&part, &bytes).map_err(|error| format!("{part}: {error}"))?;
    fs::rename(&part, out).map_err(|error| format!("{out}: {error}"))?;
    println!("pkgtool: {out}: {count} programs signed");
    Ok(())
}

/// `bytes` written to `out` whole or not at all: as `.part`, renamed.
fn write_whole(out: &str, bytes: &[u8]) -> Result<(), String> {
    let part = format!("{out}.part");
    fs::write(&part, bytes).map_err(|error| format!("{part}: {error}"))?;
    fs::rename(&part, out).map_err(|error| format!("{out}: {error}"))
}

fn certify(arguments: &[String]) -> Result<(), String> {
    let options = Options::parse(arguments, &["key", "line"])?;
    let [out, subject] = &options.words[..] else { return Err(usage()) };
    let root = read_signer(options.needed("key")?)?;
    let line = options.needed("line")?;
    let subject = read_public(subject)?;
    let root_public = root.public::<Audited>();
    if subject == root_public {
        return Err(String::from("certify: a root does not certify itself - a root signs for no package"));
    }
    let bytes = pkg::release::certify::<Audited>(line, &subject, &root, &signing_rnd()?)
        .ok_or_else(|| format!("--line {line}: 1 to {} of a-z, 0-9, '-' and '.', a letter or digit first", pkg::release::LINE_MAX))?;
    // Checked as a machine will check it, before it is written.
    pkg::release::open_certificate::<Audited>(&bytes, &[root_public.clone()], Policy::AcceptClassic).map_err(|why| format!("the certificate made does not check: {why}"))?;
    write_whole(out, &bytes)?;
    println!("pkgtool: {out}: key {} certified for {line} by root {}", hex(&subject.id::<Audited>()), hex(&root_public.id::<Audited>()));
    Ok(())
}

fn revoke(arguments: &[String]) -> Result<(), String> {
    let options = Options::parse(arguments, &["key"])?;
    let [out, keys @ ..] = &options.words[..] else { return Err(usage()) };
    let root = read_signer(options.needed("key")?)?;
    let ids: Vec<[u8; 32]> = keys.iter().map(|path| read_public(path).map(|key| key.id::<Audited>())).collect::<Result<_, _>>()?;
    let bytes = pkg::release::revoke::<Audited>(&ids, &root, &signing_rnd()?).ok_or_else(|| format!("more than {} keys", pkg::release::REVOKED_KEYS_MAX))?;
    pkg::release::open_revoked::<Audited>(&bytes, &[root.public::<Audited>()], Policy::AcceptClassic).map_err(|why| format!("the list made does not check: {why}"))?;
    write_whole(out, &bytes)?;
    println!("pkgtool: {out}: {} key{} revoked", ids.len(), if ids.len() == 1 { "" } else { "s" });
    Ok(())
}

fn show_trusted(arguments: &[String]) -> Result<(), String> {
    let options = Options::parse(arguments, &["root", "cert", "revoked", "trust", "policy", "expect"])?;
    if !options.words.is_empty() {
        return Err(usage());
    }
    let direct = trusted(&options)?;
    let roots: Vec<PublicKey> = options.all("root").into_iter().map(read_public).collect::<Result<_, _>>()?;
    let paths = options.all("cert");
    let certificates: Vec<Vec<u8>> = paths.iter().map(|path| fs::read(path).map_err(|error| format!("{path}: {error}"))).collect::<Result<_, _>>()?;
    let revoked = options.one("revoked")?.map(|path| fs::read(path).map_err(|error| format!("{path}: {error}"))).transpose()?;
    let bytes: Vec<&[u8]> = certificates.iter().map(Vec::as_slice).collect();
    let found = pkg::release::trusted::<Audited>(&direct, &roots, &bytes, revoked.as_deref(), policy(&options)?);
    if let Some(why) = found.revoked_refused {
        println!("revoked list not taken ({why}): no certified key is trusted");
    }
    for (at, why) in &found.refused {
        println!("{} not taken: {why}", paths[*at]);
    }
    for key in &found.keys {
        println!("trusted {}", hex(&key.id::<Audited>()));
    }
    if found.keys.is_empty() {
        return Err(String::from("no key is trusted"));
    }
    if let Some(path) = options.one("expect")? {
        if !found.keys.contains(&read_public(path)?) {
            return Err(format!("{path} is not one of the keys trusted"));
        }
    }
    Ok(())
}

/// `publisher add|remove|list LIST ...` (publishers-1): a copy of a
/// disk's packages/publishers, read and written as TheTaaJ's `pkg
/// publisher` does - for an image made or changed offline, and the
/// SDK's runner. LIST need not be there to add to.
fn publisher(arguments: &[String]) -> Result<(), String> {
    use pkg::publishers::{self, List, Publisher};
    let (command, rest) = arguments.split_first().ok_or_else(usage)?;
    let options = Options::parse(rest, &["expires", "added-by"])?;
    let read = |path: &str| -> Result<List, String> {
        match fs::read(path) {
            Ok(bytes) => List::parse::<Audited>(&bytes).map_err(|bad| format!("{path}: {bad}")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(List::default()),
            Err(error) => Err(format!("{path}: {error}")),
        }
    };
    match (command.as_str(), &options.words[..]) {
        ("add", [path, name, public]) => {
            let key = read_public(public)?;
            if !key.is_hybrid() {
                return Err(format!("{public}: a publisher's key is hybrid (pkgtool key NAME makes one)"));
            }
            let expires = options.one("expires")?.map(|day| publishers::parse_date(day).ok_or_else(|| format!("--expires {day}: not a day YYYY-MM-DD"))).transpose()?;
            let added_by = options.one("added-by")?.unwrap_or(publishers::MACHINE);
            let publisher = Publisher::new::<Audited>(name, key, expires, added_by).ok_or_else(|| format!("{name}: a publisher's name is a-z, 0-9 and '-', a letter first; --added-by a user, machine or taaj-sdk"))?;
            let id = hex(&publisher.id);
            let mut list = read(path)?;
            list.add(publisher).map_err(|why| format!("{name}: {why}"))?;
            fs::write(path, list.text()).map_err(|error| format!("{path}: {error}"))?;
            println!("publisher {name} {id}");
            Ok(())
        }
        ("remove", [path, name]) => {
            let mut list = read(path)?;
            list.remove(name).map_err(|why| format!("{name}: {why}"))?;
            fs::write(path, list.text()).map_err(|error| format!("{path}: {error}"))
        }
        ("list", [path]) => {
            for publisher in read(path)?.publishers {
                let expires = publisher.expires.map_or(String::from("never"), publishers::date_text);
                println!("{} {} expires {expires} added-by {}", publisher.name, hex(&publisher.id), publisher.added_by);
            }
            Ok(())
        }
        _ => Err(usage()),
    }
}

/// What an image's record of a package says.
struct Record {
    version: Version,
    /// Each file and link it put there (not the directories: they may be
    /// shared).
    paths: Vec<String>,
}

/// An image's volume: as it is, or - after `--user NAME --password-file
/// FILE` - a system disk with user slots (K109), opened by that user's
/// password, as tfstool opens one.
fn open_image(image: &str) -> Result<Volume<Disk>, String> {
    let file = OpenOptions::new().read(true).write(true).open(image).map_err(|error| format!("{image}: {error}"))?;
    let (device, _) = FileDevice::find(file).map_err(|error| format!("{image}: {error}"))?;
    let disk = Disk::open(device, None).map_err(|error| format!("{image}: {error}"))?;
    Volume::mount(disk).map_err(|error| format!("{image}: {error}"))
}

fn records(volume: &mut Volume<Disk>) -> Result<BTreeMap<String, Record>, String> {
    let mut found: BTreeMap<String, Record> = BTreeMap::new();
    let listed = match volume.list_in(RECORDS) {
        Ok(listed) => listed,
        Err(FsError::NotFound) => return Ok(found),
        Err(error) => return Err(format!("{RECORDS}: {error}")),
    };
    // Which record owns each path: one only, or the image's records are
    // not to be trusted - and nothing is installed on them.
    let mut owners: BTreeMap<String, String> = BTreeMap::new();
    for file in listed {
        let wrong = |why: &str| format!("{RECORDS}/{}: {why} - this image's records cannot be trusted", file.name);
        if file.kind == TYPE_DIR {
            return Err(wrong("a directory"));
        }
        let data = volume.read_all(&file).map_err(|error| format!("{RECORDS}/{}: {error}", file.name))?;
        let text = String::from_utf8(data).map_err(|_| wrong("not text"))?;
        // The header's lines, up to the signer's; then the files, up to
        // the manifest - whose lines are not read as anything.
        let header_end = text.find("\nsigner ").ok_or_else(|| wrong("not a record"))? + 1;
        let header = Header::parse(&text[..header_end]).map_err(|error| wrong(&error.to_string()))?;
        if header.name != file.name {
            return Err(wrong(&format!("the record of {}, under another name", header.name)));
        }
        let mut paths = Vec::new();
        for line in text[header_end..].lines().skip(1).take_while(|&line| line != "manifest") {
            let Some(path) = line.strip_prefix("file ").or_else(|| line.strip_prefix("link ")) else { continue };
            if let Some(other) = owners.insert(path.to_string(), header.name.clone()) {
                return Err(wrong(&format!("{path} is said to be both {other}'s and {}'s", header.name)));
            }
            paths.push(path.to_string());
        }
        found.insert(header.name, Record { version: header.version, paths });
    }
    Ok(found)
}

/// Every directory above `path`, then `path`, made if it is not there.
fn make_directories(volume: &mut Volume<Disk>, path: &str) -> Result<(), String> {
    let mut made = String::new();
    for name in path.split('/') {
        if !made.is_empty() {
            made.push('/');
        }
        made.push_str(name);
        match volume.lookup(&made) {
            Ok(file) if file.kind == TYPE_DIR => {}
            Ok(_) => return Err(format!("{made} is there, and is not a directory")),
            Err(FsError::NotFound) => volume.make_directory(&made).map_err(|error| format!("{made}: {error}"))?,
            Err(error) => return Err(format!("{made}: {error}")),
        }
    }
    Ok(())
}

/// What `path` is on the image: a directory, something else, or nothing.
fn what_is(volume: &mut Volume<Disk>, path: &str) -> Result<Option<bool>, String> {
    match volume.lookup(path) {
        Ok(file) => Ok(Some(file.kind == TYPE_DIR)),
        Err(FsError::NotFound) => Ok(None),
        // A name on the way that is a file: nothing can be there.
        Err(FsError::NotDirectory) => Ok(Some(false)),
        Err(error) => Err(format!("{path}: {error}")),
    }
}

/// A package's record: its header, its signer, what it has, its manifest.
fn record_text(package: &pkg::Package, paths: &[(&str, &str)]) -> String {
    let mut record = package.header.text();
    record.push_str(&format!("signer {}\n", hex(&package.signer.id::<Audited>())));
    for (kind, path) in paths {
        record.push_str(&format!("{kind} {path}\n"));
    }
    record.push_str("manifest\n");
    record.push_str(package.manifest);
    record
}

fn entry_kind(kind: Kind) -> &'static str {
    match kind {
        Kind::File => "file",
        Kind::Directory => "dir",
        Kind::Link => "link",
    }
}

fn install(arguments: &[String]) -> Result<(), String> {
    // --adopt is a flag, no value: taken out before the options are read.
    let adopt = arguments.iter().any(|word| word == "--adopt");
    let arguments: Vec<String> = arguments.iter().filter(|word| *word != "--adopt").cloned().collect();
    let options = Options::parse(&arguments, &["trust", "policy"])?;
    let (image, paths) = options.words.split_first().ok_or_else(usage)?;
    let keys = trusted(&options)?;
    let policy = policy(&options)?;
    if keys.is_empty() {
        return Err(String::from("install: no key to trust (--trust PUB)"));
    }
    let files: Vec<(String, Vec<u8>)> = paths.iter().map(|path| fs::read(path).map(|bytes| (path.clone(), bytes)).map_err(|error| format!("{path}: {error}"))).collect::<Result<_, _>>()?;
    let mut packages = Vec::new();
    for (path, bytes) in &files {
        packages.push(pkg::open::<Audited>(bytes, &keys, policy).map_err(|error| format!("{path}: {error}"))?);
    }
    let mut volume = open_image(image)?;
    let installed = records(&mut volume)?;

    // Each one once; each need met, among them or on the image.
    let mut versions: BTreeMap<&str, Version> = installed.iter().map(|(name, record)| (name.as_str(), record.version)).collect();
    let mut batch = BTreeSet::new();
    for package in &packages {
        if !batch.insert(package.header.name.as_str()) {
            return Err(format!("{} given twice", package.header.name));
        }
        versions.insert(&package.header.name, package.header.version);
    }
    for package in &packages {
        for need in &package.header.needs {
            match (versions.get(need.name.as_str()), need.least) {
                (None, _) => return Err(format!("{} needs {}, which is not installed", package.header.name, need.name)),
                (Some(have), Some(least)) if *have < least => {
                    return Err(format!("{} needs {} {least} at least; there is {have}", package.header.name, need.name));
                }
                _ => {}
            }
        }
    }

    // Everything that could stop it half way, found before anything is
    // written: no file of another package's, or of none, written over; no
    // directory where a file is, or the other way; nothing inside a file
    // of another package of these.
    let mut owner: BTreeMap<&str, &str> = BTreeMap::new();
    for (name, record) in &installed {
        for path in &record.paths {
            owner.insert(path, name);
        }
    }
    // Every path the batch has, and whether it is a directory.
    let mut claimed: BTreeMap<&str, (&str, bool)> = BTreeMap::new();
    for package in &packages {
        let name = package.header.name.as_str();
        for entry in &package.files {
            let directory = entry.kind == Kind::Directory;
            match claimed.get(entry.path) {
                Some(&(_, true)) if directory => {}
                Some(&(other, _)) => return Err(format!("{} is in both {other} and {name}", entry.path)),
                None => {
                    claimed.insert(entry.path, (name, directory));
                }
            }
        }
    }
    // The files of no package's that --adopt takes over.
    let mut adopted: Vec<&str> = Vec::new();
    for (&path, &(name, directory)) in &claimed {
        // Each directory above it: a directory, wherever it is said.
        let mut above = path;
        while let Some((parent, _)) = above.rsplit_once('/') {
            if claimed.get(parent).is_some_and(|&(_, is_directory)| !is_directory) {
                return Err(format!("{path} would be inside {parent}, a file of {}'s", claimed[parent].0));
            }
            if what_is(&mut volume, parent)? == Some(false) {
                return Err(format!("{path} would be inside {parent}, which is not a directory"));
            }
            above = parent;
        }
        match (what_is(&mut volume, path)?, directory, owner.get(path)) {
            (None, _, _) | (Some(true), true, _) => {}
            (Some(true), false, _) => return Err(format!("{path} is a directory there; {name} has a file")),
            (Some(false), true, _) => return Err(format!("{path} is a file there; {name} has a directory")),
            (Some(false), false, Some(&old)) if old == name => {}
            (Some(false), false, Some(&old)) => return Err(format!("{path} is {old}'s, not {name}'s")),
            (Some(false), false, None) if adopt => adopted.push(path),
            (Some(false), false, None) => return Err(format!("{path} is there already, and is no package's")),
        }
    }

    // Put there. Each package's record first says it has all of what it
    // had and what it will have; then what it had and has no longer goes,
    // its entries are written, and its record says what it has. Stopped
    // anywhere - a disk full - every file there is still a package's, and
    // the same install again finishes it.
    make_directories(&mut volume, pkg::RECORDS)?;
    for package in &packages {
        let name = &package.header.name;
        let new: Vec<(&str, &str)> = package.files.iter().map(|entry| (entry_kind(entry.kind), entry.path)).collect();
        let old_only: Vec<&str> = installed.get(name).map_or(Vec::new(), |old| {
            old.paths.iter().map(String::as_str).filter(|path| !package.files.iter().any(|entry| entry.path == *path)).collect()
        });
        let record_path = format!("{}/{name}", pkg::RECORDS);
        if !old_only.is_empty() || installed.contains_key(name) {
            let mut both = new.clone();
            both.extend(old_only.iter().map(|&path| ("file", path)));
            volume.put(&record_path, record_text(package, &both).as_bytes()).map_err(|error| format!("{record_path}: {error}"))?;
        }
        for path in &old_only {
            match volume.delete(path) {
                Ok(()) | Err(FsError::NotFound) => {}
                Err(error) => return Err(format!("{path}: {error}")),
            }
        }
        for entry in &package.files {
            if let Some((parent, _)) = entry.path.rsplit_once('/') {
                make_directories(&mut volume, parent)?;
            }
            match entry.kind {
                Kind::Directory => make_directories(&mut volume, entry.path)?,
                Kind::File => volume.put(entry.path, entry.bytes).map_err(|error| format!("{}: {error}", entry.path))?,
                Kind::Link => {
                    match volume.delete(entry.path) {
                        Ok(()) | Err(FsError::NotFound) => {}
                        Err(error) => return Err(format!("{}: {error}", entry.path)),
                    }
                    volume.symlink(entry.path, entry.bytes).map_err(|error| format!("{}: {error}", entry.path))?;
                }
            }
        }
        volume.put(&record_path, record_text(package, &new).as_bytes()).map_err(|error| format!("{record_path}: {error}"))?;
    }
    let count = packages.len();
    println!("pkgtool: {count} package{} installed in {image}", if count == 1 { "" } else { "s" });
    if !adopted.is_empty() {
        println!("pkgtool: {} file{} of no package's taken over: {}", adopted.len(), if adopted.len() == 1 { "" } else { "s" }, adopted.join(" "));
    }
    Ok(())
}
