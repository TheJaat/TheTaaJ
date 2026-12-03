//! pkgtool - packages on the host (J98, J100).
//!
//!   pkgtool key NAME
//!       a new signing key: NAME.seed (private, 0600) and NAME.pub
//!   pkgtool pack OUT --key SEED --name NAME --version X.Y.Z
//!                [--summary TEXT] [--needs NAME[:X.Y.Z]]... [--manifest FILE]
//!                [--file PATH=SOURCE[:MODE]]... [--dir PATH] [--link PATH=TARGET]
//!       one package, signed
//!   pkgtool programs DIRECTORY --key SEED --version X.Y.Z --bin BIN
//!                    [--manifests MANIFESTS] NAME...
//!       a package for each program: bin/NAME from BIN, mode 0755, and its
//!       manifest MANIFESTS/NAME.manifest if there is one - DIRECTORY/NAME.pkg
//!   pkgtool show PACKAGE --trust PUB...
//!       what is in it, once its signature checks
//!   pkgtool install IMAGE --trust PUB... PACKAGE...
//!       installed into a TaajFS image: each checked against the keys,
//!       what each needs there or among them, no file of another's or of
//!       no package's written over; a package there already replaced (its
//!       files that the new one has not, removed); each recorded in
//!       var/packages/NAME
//!   pkgtool installed IMAGE
//!       the packages an image has, and their versions
//!
//! Signed with the audited libraries (K177), as real secrets must be.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::process::ExitCode;

use crypto::{Audited, Suite};
use pkg::{Entry, Header, Kind, Need, Version};
use taajfs::format::TYPE_DIR;
use taajfs::volume::{Error as FsError, Volume};
use tfstool::device::FileDevice;

/// Where an image keeps what each package put there.
const RECORDS: &str = "var/packages";

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    match run(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("pkgtool: {message}");
            ExitCode::FAILURE
        }
    }
}

fn usage() -> String {
    String::from("usage: pkgtool key NAME | pack OUT --key SEED --name NAME --version X.Y.Z [...] | programs DIRECTORY --key SEED --version X.Y.Z --bin BIN [--manifests DIR] NAME... | show PACKAGE --trust PUB... | install IMAGE --trust PUB... PACKAGE... | installed IMAGE")
}

fn run(arguments: &[String]) -> Result<(), String> {
    let (command, rest) = arguments.split_first().ok_or_else(usage)?;
    match command.as_str() {
        "key" => match rest {
            [name] => make_key(name),
            _ => Err(usage()),
        },
        "pack" => pack(rest),
        "programs" => programs(rest),
        "show" => show(rest),
        "install" => install(rest),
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

fn read32(path: &str, what: &str) -> Result<[u8; 32], String> {
    let bytes = fs::read(path).map_err(|error| format!("{path}: {error}"))?;
    bytes.try_into().map_err(|_| format!("{path} is not {what}: 32 bytes"))
}

fn make_key(name: &str) -> Result<(), String> {
    let (seed_path, public_path) = (format!("{name}.seed"), format!("{name}.pub"));
    let mut seed = [0u8; 32];
    fs::File::open("/dev/urandom").and_then(|mut random| random.read_exact(&mut seed)).map_err(|error| format!("no random bytes: {error}"))?;
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&seed_path).map_err(|error| format!("{seed_path}: {error} (a key is never written over)"))?;
    std::io::Write::write_all(&mut file, &seed).map_err(|error| format!("{seed_path}: {error}"))?;
    fs::write(&public_path, Audited::ed25519_public(&seed)).map_err(|error| format!("{public_path}: {error}"))?;
    println!("pkgtool: {seed_path} (keep it to yourself) and {public_path}; its id {}", hex(&pkg::signature::key_id::<Audited>(&Audited::ed25519_public(&seed))));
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
    fn build(&self, seed: &[u8; 32]) -> Result<Vec<u8>, String> {
        let entries: Vec<Entry> = self.entries.iter().map(|(kind, mode, path, bytes)| Entry { kind: *kind, mode: *mode, path, bytes }).collect();
        pkg::build::<Audited>(&self.header, &self.manifest, &entries, seed).map_err(|error| format!("{}: {error}", self.header.name))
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
    let seed = read32(options.needed("key")?, "a private key")?;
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
    let bytes = Contents { header, manifest, entries }.build(&seed)?;
    fs::write(out, &bytes).map_err(|error| format!("{out}: {error}"))?;
    println!("pkgtool: {out}, {} bytes", bytes.len());
    Ok(())
}

fn programs(arguments: &[String]) -> Result<(), String> {
    let options = Options::parse(arguments, &["key", "version", "bin", "manifests"])?;
    let (directory, names) = options.words.split_first().ok_or_else(usage)?;
    let seed = read32(options.needed("key")?, "a private key")?;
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
        let bytes = Contents { header, manifest, entries }.build(&seed)?;
        let out = format!("{directory}/{name}.pkg");
        fs::write(&out, bytes).map_err(|error| format!("{out}: {error}"))?;
    }
    Ok(())
}

fn trusted(options: &Options) -> Result<Vec<[u8; 32]>, String> {
    options.all("trust").into_iter().map(|path| read32(path, "a public key")).collect()
}

fn show(arguments: &[String]) -> Result<(), String> {
    let options = Options::parse(arguments, &["trust"])?;
    let [path] = &options.words[..] else { return Err(usage()) };
    let bytes = fs::read(path).map_err(|error| format!("{path}: {error}"))?;
    let keys = trusted(&options)?;
    // Nothing in a package is read before its signature checks: without a
    // key, there is nothing to show.
    if keys.is_empty() {
        return Err(String::from("show: no key to check it with (--trust PUB)"));
    }
    let package = pkg::open::<Audited>(&bytes, &keys).map_err(|error| format!("{path}: {error}"))?;
    print!("{}", package.header.text());
    println!("signer {}", hex(&pkg::signature::key_id::<Audited>(&package.signer)));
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

/// What an image's record of a package says.
struct Record {
    version: Version,
    /// Each file and link it put there (not the directories: they may be
    /// shared).
    paths: Vec<String>,
}

fn open_image(image: &str) -> Result<Volume<FileDevice>, String> {
    let file = OpenOptions::new().read(true).write(true).open(image).map_err(|error| format!("{image}: {error}"))?;
    let (device, _) = FileDevice::find(file).map_err(|error| format!("{image}: {error}"))?;
    Volume::mount(device).map_err(|error| format!("{image}: {error}"))
}

fn records(volume: &mut Volume<FileDevice>) -> Result<BTreeMap<String, Record>, String> {
    let mut found = BTreeMap::new();
    let listed = match volume.list_in(RECORDS) {
        Ok(listed) => listed,
        Err(FsError::NotFound) => return Ok(found),
        Err(error) => return Err(format!("{RECORDS}: {error}")),
    };
    for file in listed {
        let data = volume.read_all(&file).map_err(|error| format!("{RECORDS}/{}: {error}", file.name))?;
        let text = String::from_utf8(data).map_err(|_| format!("{RECORDS}/{}: not text", file.name))?;
        // The header's lines, up to the signer's; then the files, up to
        // the manifest - whose lines are not read as anything.
        let not_a_record = || format!("{RECORDS}/{}: not a record", file.name);
        let header_end = text.find("\nsigner ").ok_or_else(not_a_record)? + 1;
        let header = Header::parse(&text[..header_end]).map_err(|error| format!("{RECORDS}/{}: {error}", file.name))?;
        let paths = text[header_end..]
            .lines()
            .skip(1)
            .take_while(|&line| line != "manifest")
            .filter_map(|line| line.strip_prefix("file ").or_else(|| line.strip_prefix("link ")))
            .map(String::from)
            .collect();
        found.insert(header.name, Record { version: header.version, paths });
    }
    Ok(found)
}

/// Every directory above `path`, then `path`, made if it is not there.
fn make_directories(volume: &mut Volume<FileDevice>, path: &str) -> Result<(), String> {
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

fn install(arguments: &[String]) -> Result<(), String> {
    let options = Options::parse(arguments, &["trust"])?;
    let (image, paths) = options.words.split_first().ok_or_else(usage)?;
    let keys = trusted(&options)?;
    if keys.is_empty() {
        return Err(String::from("install: no key to trust (--trust PUB)"));
    }
    let files: Vec<(String, Vec<u8>)> = paths.iter().map(|path| fs::read(path).map(|bytes| (path.clone(), bytes)).map_err(|error| format!("{path}: {error}"))).collect::<Result<_, _>>()?;
    let mut packages = Vec::new();
    for (path, bytes) in &files {
        packages.push(pkg::open::<Audited>(bytes, &keys).map_err(|error| format!("{path}: {error}"))?);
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

    // No file of another package's, or of none, written over.
    let mut owner: BTreeMap<&str, &str> = BTreeMap::new();
    for (name, record) in &installed {
        for path in &record.paths {
            owner.insert(path, name);
        }
    }
    let mut claimed: BTreeMap<&str, &str> = BTreeMap::new();
    for package in &packages {
        let name = package.header.name.as_str();
        for entry in package.files.iter().filter(|entry| entry.kind != Kind::Directory) {
            if let Some(other) = claimed.insert(entry.path, name) {
                return Err(format!("{} is in both {other} and {name}", entry.path));
            }
            match (volume.lookup(entry.path), owner.get(entry.path)) {
                (Err(FsError::NotFound), _) => {}
                (Ok(_), Some(&old)) if old == name => {}
                (Ok(_), Some(&old)) => return Err(format!("{} is {old}'s, not {name}'s", entry.path)),
                (Ok(_), None) => return Err(format!("{} is there already, and is no package's", entry.path)),
                (Err(error), _) => return Err(format!("{}: {error}", entry.path)),
            }
        }
    }

    // Put there: what a package there already had and this one has not
    // goes first; then its directories, files and links; then its record.
    for package in &packages {
        let name = &package.header.name;
        if let Some(old) = installed.get(name) {
            for path in &old.paths {
                if !package.files.iter().any(|entry| entry.path == path) {
                    match volume.delete(path) {
                        Ok(()) | Err(FsError::NotFound) => {}
                        Err(error) => return Err(format!("{path}: {error}")),
                    }
                }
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
        let mut record = package.header.text();
        record.push_str(&format!("signer {}\n", hex(&pkg::signature::key_id::<Audited>(&package.signer))));
        for entry in &package.files {
            let kind = match entry.kind {
                Kind::File => "file",
                Kind::Directory => "dir",
                Kind::Link => "link",
            };
            record.push_str(&format!("{kind} {}\n", entry.path));
        }
        record.push_str("manifest\n");
        record.push_str(package.manifest);
        make_directories(&mut volume, RECORDS)?;
        volume.put(&format!("{RECORDS}/{name}"), record.as_bytes()).map_err(|error| format!("{RECORDS}/{name}: {error}"))?;
    }
    println!("pkgtool: {} packages installed in {image}", packages.len());
    Ok(())
}
