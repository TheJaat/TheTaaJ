//! backup - backups of files into a repository on any disk, and restores
//! from them (K303, backup-1). The design and the format:
//! docs/design/backup.md; the repository and the walks: the `backup`
//! crate, tested on the host. This program is what joins them to the
//! file service.
//!
//! ```text
//! backup init REPO                              a new repository, in a new or empty directory
//! backup run REPO [SOURCE] [--exclude PAT]... [--no-default-excludes] [--if-older HOURS]
//!                                               a backup of SOURCE (default $HOME)
//! backup list REPO                              the backups, oldest first
//! backup ls REPO BACKUP [PATH]                  what one holds
//! backup restore REPO BACKUP [PATH] --to DIR    into DIR, new or empty
//! backup restore REPO BACKUP --over DIR [--yes] over DIR, where it came from; what was there kept
//! backup compare REPO BACKUP DIR [PATH]         a backup (or PATH in it) against DIR
//! backup verify REPO [BACKUP] [--repair]        every object read and checked
//! backup prune REPO --keep-last N --keep-daily N --keep-weekly N --keep-monthly N [--dry-run]
//! backup forget REPO BACKUP                     one backup taken out
//! backup unlock REPO                            every lock removed (nothing may be using it)
//! ```
//!
//! BACKUP is 4 or more hex digits of a backup's id, or `latest`. The
//! password: `--password-file FILE` (its first line), or standard input
//! (`backup ... < FILE`); typed at the keyboard it would be shown and kept
//! in the system log (as `keyring unlock` says), so the keyboard is
//! refused.
//!
//! An administrator's backup of the system volume reads a TaajFS snapshot
//! of it (a writable clone, at /.clones/bkp-...), so every file is as it
//! was at one moment; anyone else's reads the live files, each looked at
//! before and after it is read.
//!
//! Exit status: 0 done; 1 failed (nothing made, or a restore with files
//! not restored exactly, or verify finding damage); 2 not asked right;
//! 3 a backup made, but with files that could not be backed up.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use backup::compare::{self, compare};
use backup::format::{hex, Argon, Attribute, Snapshot, What, ARGON_DEFAULT};
use backup::glob::Pattern;
use backup::prune::{self, Keep};
use backup::repo::{Holder, LockKind, Repository};
use backup::restore::{self, restore, restore_over};
use backup::run::{run, Options};
use backup::verify::verify;
use backup::{Env, Error, Meta, Said, Sink, Source, SourceKind, Target, TargetError, TargetErrorKind};
use fileserver::protocol::{open, Status};
use taaj::files::{File, FileError, Files, Kind};
use taaj::{eprintln, println};

taaj::program!(main);

// ---- the target: a directory through the file service ------------------

struct FilesTarget<'a> {
    files: &'a Files,
    root: String,
    /// The files written since the last `sync`, still open: each synced
    /// through its own handle before the batch is renamed into place.
    /// The file service answers a write before it is on the disk, and a
    /// commit that fails is told only to a sync of that file - a sync
    /// of the directory would not hear of it, and an empty or short
    /// object would be renamed in as good (code review 1, finding 3).
    written: Vec<File>,
}

/// How many written files are held open before they are synced anyway.
/// (A file service opens 768 at most, for every program: code review 2,
/// finding 3.)
const HELD_MAX: usize = 32;

impl FilesTarget<'_> {
    fn sync_written(&mut self) -> Result<(), TargetError> {
        for file in self.written.drain(..) {
            file.sync().map_err(target_error)?;
        }
        Ok(())
    }
}

fn said(error: FileError) -> String {
    String::from(error.describe())
}

fn target_error(error: FileError) -> TargetError {
    let kind = match error {
        FileError::Refused(Status::NotFound) => TargetErrorKind::NotFound,
        FileError::Refused(Status::Exists) => TargetErrorKind::Exists,
        FileError::Refused(Status::Full) => TargetErrorKind::Full,
        FileError::Refused(Status::ReadOnly | Status::NotPermitted) => TargetErrorKind::ReadOnly,
        _ => TargetErrorKind::Other,
    };
    TargetError::new(kind, error.describe())
}

impl FilesTarget<'_> {
    fn path(&self, path: &str) -> String {
        if path.is_empty() {
            self.root.clone()
        } else {
            format!("{}/{path}", self.root)
        }
    }
}

impl Target for FilesTarget<'_> {
    fn read(&mut self, path: &str, max: usize) -> Result<Vec<u8>, TargetError> {
        let path = self.path(path);
        let (_, size) = self.files.stat(&path).map_err(target_error)?;
        if size as usize > max {
            return Err(TargetError::new(TargetErrorKind::Other, "larger than any file of a repository"));
        }
        let mut out = Vec::with_capacity(size as usize);
        self.files
            .read(&path, |piece| {
                if out.len() + piece.len() <= max {
                    out.extend_from_slice(piece);
                }
            })
            .map_err(target_error)?;
        Ok(out)
    }
    fn write_new(&mut self, path: &str, data: &[u8]) -> Result<(), TargetError> {
        let file = self.files.open(&self.path(path), open::READ | open::WRITE | open::CREATE | open::EXCLUSIVE | open::NOFOLLOW).map_err(target_error)?;
        if file.write_at(0, data).map_err(target_error)? != data.len() as u64 {
            return Err(TargetError::new(TargetErrorKind::Other, "written short"));
        }
        self.written.push(file);
        if self.written.len() >= HELD_MAX {
            self.sync_written()?;
        }
        Ok(())
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), TargetError> {
        self.files.rename(&self.path(from), &self.path(to)).map_err(target_error)
    }
    fn remove(&mut self, path: &str) -> Result<(), TargetError> {
        self.files.remove(&self.path(path)).map_err(target_error)
    }
    fn list(&mut self, directory: &str) -> Result<Vec<String>, TargetError> {
        let mut names = Vec::new();
        self.files.list(&self.path(directory), |name, _, _| names.push(String::from(name))).map_err(target_error)?;
        Ok(names)
    }
    fn make_dir(&mut self, path: &str) -> Result<(), TargetError> {
        self.files.make_directory(&self.path(path)).map_err(target_error)
    }
    fn sync(&mut self) -> Result<(), TargetError> {
        self.sync_written()?;
        self.files.sync(&self.root).map_err(target_error)
    }
    fn free(&mut self) -> Option<u64> {
        self.files.space(&self.root).ok().map(|space| space.available * u64::from(space.block_size))
    }
}

// ---- the source: files read through the file service -------------------

struct FilesSource<'a> {
    files: &'a Files,
    /// In a clone nothing changes: a file not found, or a path refused,
    /// is the run's failure, not a file deleted meanwhile (design
    /// review, 7).
    strict: bool,
    fatal: Option<String>,
}

impl FilesSource<'_> {
    fn check(&mut self, path: &str, error: FileError) -> Said {
        if self.strict && matches!(error, FileError::Refused(Status::NotFound | Status::BadName)) && self.fatal.is_none() {
            self.fatal = Some(format!("{path}: {} (in the snapshot, where nothing changes)", error.describe()));
        }
        said(error)
    }
}

impl Source for FilesSource<'_> {
    fn list(&mut self, directory: &str) -> Result<Vec<String>, Said> {
        let mut names = Vec::new();
        match self.files.list(directory, |name, _, _| names.push(String::from(name))) {
            Ok(_) => Ok(names),
            Err(error) => Err(self.check(directory, error)),
        }
    }
    fn meta(&mut self, path: &str) -> Result<Meta, Said> {
        let m = self.files.metadata(path, false).map_err(|error| self.check(path, error))?;
        let kind = match m.kind {
            Kind::File => SourceKind::File,
            Kind::Directory => SourceKind::Directory,
            Kind::Symlink => SourceKind::Symlink,
            _ => SourceKind::Other,
        };
        Ok(Meta { kind, size: m.size, mode: m.meta.mode, owner: m.meta.owner, group: m.meta.group, modified: m.modified, changed: m.meta.changed, file: m.file, links: m.meta.links })
    }
    fn read(&mut self, path: &str, each: &mut dyn FnMut(&[u8])) -> Result<u64, Said> {
        self.files.read(path, |piece| each(piece)).map_err(|error| self.check(path, error))
    }
    fn read_link(&mut self, path: &str) -> Result<String, Said> {
        self.files.read_link(path).map_err(|error| self.check(path, error))
    }
    fn attributes(&mut self, path: &str) -> Result<Vec<Attribute>, Said> {
        let list = match self.files.attributes(path) {
            Ok(list) => list,
            Err(FileError::Refused(Status::NotSupported)) => return Ok(Vec::new()),
            Err(error) => return Err(said(error)),
        };
        let mut out = Vec::new();
        for info in list {
            let (kind, value) = self.files.read_attribute(path, &info.name).map_err(said)?;
            out.push(Attribute { name: info.name, kind, value });
        }
        Ok(out)
    }
}

// ---- the sink: a directory, through a channel confined to it ----------

struct FilesSink {
    /// The directory, opened: its channel is all `files` reaches.
    _directory: File,
    files: Files,
    held: Option<File>,
}

impl FilesSink {
    fn new(files: &Files, directory: &str) -> Result<FilesSink, FileError> {
        let opened = files.open(directory, open::READ | open::WRITE | open::DIRECTORY)?;
        let confined = Files::confined(opened.channel());
        Ok(FilesSink { _directory: opened, files: confined, held: None })
    }
}

impl Sink for FilesSink {
    fn make_dir(&mut self, path: &str) -> Result<(), Said> {
        self.files.make_directory(path).map_err(said)
    }
    fn create(&mut self, path: &str) -> Result<(), Said> {
        let file = self.files.open(path, open::READ | open::WRITE | open::CREATE | open::EXCLUSIVE | open::NOFOLLOW).map_err(said)?;
        self.held = Some(file);
        Ok(())
    }
    fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), Said> {
        let file = self.held.as_ref().ok_or_else(|| String::from("no file open"))?;
        file.write_at(offset, data).map(|_| ()).map_err(said)
    }
    fn finish(&mut self, size: u64) -> Result<(), Said> {
        let file = self.held.take().ok_or_else(|| String::from("no file open"))?;
        // Only if it must grow (zeros at the end: a hole where kept) -
        // a truncate to its size would be a request for nothing.
        if file.size().map_err(said)? != size {
            file.truncate(size).map_err(said)?;
        }
        // On the disk before it is counted restored: a write the service
        // took but could not commit is told only here (as FilesTarget's).
        file.sync().map_err(said)
    }
    fn hard_link(&mut self, existing: &str, path: &str) -> Result<(), Said> {
        self.files.link(existing, path).map_err(said)
    }
    fn symlink(&mut self, target: &str, path: &str) -> Result<(), Said> {
        self.files.symlink(target, path).map_err(said)
    }
    fn set_mode(&mut self, path: &str, mode: u32) -> Result<(), Said> {
        self.files.set_mode(path, mode).map_err(said)
    }
    fn set_owner(&mut self, path: &str, owner: u32, group: u32) -> Result<(), Said> {
        self.files.set_owner(path, owner, group).map_err(said)
    }
    fn set_modified(&mut self, path: &str, modified: u64) -> Result<(), Said> {
        self.files.set_times(path, None, Some(modified)).map_err(said)
    }
    fn set_attribute(&mut self, path: &str, attribute: &Attribute) -> Result<(), Said> {
        self.files.write_attribute(path, &attribute.name, attribute.kind, &attribute.value).map_err(said)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Said> {
        self.files.rename(from, to).map_err(said)
    }
    fn remove_dir(&mut self, path: &str) -> Result<(), Said> {
        self.files.remove(path).map_err(said)
    }
    fn exists(&mut self, path: &str) -> bool {
        self.files.lstat(path).is_ok()
    }
    fn list(&mut self, path: &str) -> Result<Vec<String>, Said> {
        let mut names = Vec::new();
        self.files.list(path, |name, _, _| names.push(String::from(name))).map_err(said)?;
        Ok(names)
    }
}

// ---- the rest ---------------------------------------------------------------

struct TaajEnv;

impl Env for TaajEnv {
    fn now(&mut self) -> u64 {
        taaj::realtime_ns()
    }
    fn random(&mut self, out: &mut [u8]) {
        taaj::random(out).expect("the kernel's random generator");
    }
}

/// This boot's token: made once per boot in /tmp (memory: each boot
/// starts without it), read by every backup after. Made by the first
/// to create the file (CREATE|EXCLUSIVE: only one can), which writes it
/// at once; another that finds it still empty waits a little and reads
/// again. Without one, "": a holder without a token never takes another
/// lock as stale, nor is its own taken so (`Lock::stale`; code review
/// 1, finding 1 - "no-boot-token" was a token like any other, and two
/// backups started together could each take the other's lock as
/// stale).
fn boot_token(files: &Files) -> String {
    const PATH: &str = "/tmp/backup-boot";
    let valid = |text: &str| text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit());
    for _ in 0..50 {
        let mut text = String::new();
        match files.read(PATH, |piece| text.push_str(core::str::from_utf8(piece).unwrap_or(""))) {
            Ok(_) if valid(&text) => return text,
            Ok(_) => taaj::sleep(1),
            Err(FileError::Refused(Status::NotFound)) => {
                let mut bytes = [0u8; 16];
                TaajEnv.random(&mut bytes);
                let token = hex(&bytes);
                if let Ok(file) = files.open(PATH, open::WRITE | open::CREATE | open::EXCLUSIVE) {
                    if file.write_at(0, token.as_bytes()).is_ok() {
                        return token;
                    }
                    return String::new();
                }
            }
            Err(_) => return String::new(),
        }
    }
    String::new()
}

/// When this boot began, by the clock: the time now less the time since
/// boot (0 with no clock). A lock last written before it is of an
/// earlier boot (`Lock::stale`).
fn boot_began() -> u64 {
    let now = taaj::realtime_ns();
    if now == 0 {
        return 0;
    }
    now.saturating_sub(taaj::monotonic_ns())
}

fn machine(files: &Files) -> String {
    let mut name = String::new();
    let _ = files.read("/etc/hostname", |piece| name.push_str(core::str::from_utf8(piece).unwrap_or("")));
    let name = name.trim();
    if name.is_empty() {
        String::from("taaj")
    } else {
        String::from(name)
    }
}

fn environment(name: &str) -> Option<String> {
    let prefix = format!("{name}=");
    taaj::command_line().environment.iter().find_map(|entry| entry.strip_prefix(&prefix).filter(|v| !v.is_empty()).map(String::from))
}

fn holder(files: &Files, op: &str) -> Holder {
    Holder { machine: machine(files), pid: taaj::process_id(), boot: boot_token(files), op: String::from(op), since: boot_began() }
}

/// The password: the first line of `file`, or of standard input.
fn password(files: &Files, file: Option<&str>) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    match file {
        Some(file) => {
            files.read(file, |piece| bytes.extend_from_slice(piece)).map_err(|e| format!("{file}: {}", e.describe()))?;
        }
        None => {
            if taaj::input_is_keyboard() {
                return Err(String::from("typed here, the password would be shown and kept in the system log: give --password-file FILE, or `< FILE`"));
            }
            let mut input = taaj::input();
            if !input.is_given() {
                return Err(String::from("no password: give --password-file FILE, or `< FILE`"));
            }
            let mut buffer = [0u8; 1024];
            loop {
                let n = input.read(&mut buffer);
                if n == 0 || bytes.len() > 4096 {
                    break;
                }
                bytes.extend_from_slice(&buffer[..n]);
                if bytes.contains(&b'\n') {
                    break;
                }
            }
            crypto::ct::wipe(&mut buffer);
        }
    }
    let end = bytes.iter().position(|&b| b == b'\n' || b == b'\r').unwrap_or(bytes.len());
    let mut line = bytes[..end].to_vec();
    crypto::ct::wipe(&mut bytes);
    if line.is_empty() || line.len() > 1024 {
        crypto::ct::wipe(&mut line);
        return Err(String::from("a password is 1 to 1024 bytes"));
    }
    Ok(line)
}

/// `seconds` since 1970 as a UTC date and time (Hinnant's reckoning).
fn date(nanoseconds: u64) -> String {
    let seconds = nanoseconds / 1_000_000_000;
    let days = seconds / 86_400;
    let second = seconds % 86_400;
    let z = days + 719_468;
    let era = z / 146_097;
    let of_era = z - era * 146_097;
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let day_of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let m = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * m + 2) / 5 + 1;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}", second / 3600, second / 60 % 60, second % 60)
}

fn size(bytes: u64) -> String {
    match bytes {
        b if b >= 10 << 30 => format!("{} GiB", b >> 30),
        b if b >= 10 << 20 => format!("{} MiB", b >> 20),
        b if b >= 10 << 10 => format!("{} KiB", b >> 10),
        b => format!("{b} bytes"),
    }
}

fn fail(error: &Error) -> i64 {
    match error {
        Error::Full { .. } => eprintln!("backup: {}: this backup is not made; the earlier ones are intact. Free space on it, or prune.", error.describe()),
        _ => eprintln!("backup: {}", error.describe()),
    }
    1
}

fn usage() -> i64 {
    eprintln!("usage: backup init|run|list|ls|restore|compare|verify|prune|forget|unlock REPO ... [--password-file FILE]   (see `backup help`)");
    2
}

/// The arguments: words, and the options taken out.
struct Words {
    words: Vec<String>,
    flags: Vec<String>,
    values: Vec<(String, String)>,
}

impl Words {
    fn parse(arguments: Vec<String>) -> Words {
        const VALUED: &[&str] = &["--password-file", "--exclude", "--to", "--keep-last", "--keep-daily", "--keep-weekly", "--keep-monthly", "--if-older", "--argon-memory", "--over"];
        let mut out = Words { words: Vec::new(), flags: Vec::new(), values: Vec::new() };
        let mut it = arguments.into_iter();
        while let Some(word) = it.next() {
            if VALUED.contains(&word.as_str()) {
                let value = it.next().unwrap_or_default();
                out.values.push((word, value));
            } else if word.starts_with("--") {
                out.flags.push(word);
            } else {
                out.words.push(word);
            }
        }
        out
    }
    fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }
    fn value(&self, name: &str) -> Option<&str> {
        self.values.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }
    fn number(&self, name: &str) -> Result<u32, String> {
        match self.value(name) {
            None => Ok(0),
            Some(v) => v.parse().map_err(|_| format!("{name}: not a number: {v}")),
        }
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let Some(files) = taaj::file_service() else {
        eprintln!("backup: started without the file service");
        return 2;
    };
    let words = Words::parse(arguments);
    let known = ["--yes", "--no-default-excludes", "--repair", "--dry-run", "--quick"];
    if let Some(bad) = words.flags.iter().find(|f| !known.contains(&f.as_str())) {
        eprintln!("backup: {bad}: not an option");
        return usage();
    }
    let Some(command) = words.words.first().cloned() else { return usage() };
    if command == "help" {
        println!("{}", HELP);
        return 0;
    }
    let Some(repository) = words.words.get(1).cloned() else { return usage() };
    let repository = files.resolve(&repository);
    let repository = format!("/{repository}");
    let rest: Vec<String> = words.words[2..].to_vec();
    let mut env = TaajEnv;

    if command == "init" {
        return init(&files, &repository, &words, &mut env);
    }
    if command == "run" {
        if let Some(hours) = words.value("--if-older") {
            // The hook for timed runs (no timers yet: docs/design/
            // backup.md, section 10): a stick not plugged in is not an
            // error, nothing to do.
            if hours.parse::<u64>().is_err() {
                eprintln!("backup: --if-older: hours, a number");
                return 2;
            }
            if files.stat(&format!("{repository}/config")).is_err() {
                println!("backup: {repository} is not here (the disk not plugged in?): nothing done");
                return 0;
            }
        }
    }
    let password = match password(&files, words.value("--password-file")) {
        Ok(p) => p,
        Err(why) => {
            eprintln!("backup: {why}");
            return 2;
        }
    };
    let target = FilesTarget { files: &files, root: repository.clone(), written: Vec::new() };
    let opened = Repository::open(target, &password);
    let mut password = password;
    crypto::ct::wipe(&mut password);
    let mut repo = match opened {
        Ok(repo) => repo,
        Err(error) => return fail(&error),
    };
    let result = match command.as_str() {
        "run" => command_run(&files, &mut repo, &mut env, &repository, &words, &rest),
        "list" => command_list(&mut repo),
        "ls" => command_ls(&mut repo, &rest),
        "restore" => command_restore(&files, &mut repo, &mut env, &words, &rest),
        "compare" => command_compare(&files, &mut repo, &mut env, &words, &rest),
        "verify" => command_verify(&files, &mut repo, &mut env, &words, &rest),
        "prune" => command_prune(&files, &mut repo, &mut env, &words),
        "forget" => command_forget(&files, &mut repo, &mut env, &rest),
        "unlock" => repo.remove_locks().map(|n| {
            println!("backup: {n} locks removed");
            0
        }),
        _ => return usage(),
    };
    repo.unlock();
    match result {
        Ok(code) => code,
        Err(error) => fail(&error),
    }
}

const HELP: &str = "backup init REPO                              a new repository, in a new or empty directory
backup run REPO [SOURCE] [--exclude PAT]... [--no-default-excludes] [--if-older HOURS]
backup list REPO                              the backups, oldest first
backup ls REPO BACKUP [PATH]                  what one holds
backup restore REPO BACKUP [PATH] --to DIR    into DIR, new or empty
backup restore REPO BACKUP --over DIR [--yes] over DIR, where it came from; what was there kept in DIR/.before-restore-*
backup compare REPO BACKUP DIR [PATH]         a backup (or PATH in it) against DIR
backup verify REPO [BACKUP] [--repair]        every object read and checked
backup prune REPO --keep-last N --keep-daily N --keep-weekly N --keep-monthly N [--dry-run]
backup forget REPO BACKUP                     one backup taken out
backup unlock REPO                            every lock removed (nothing may be using it)
The password: --password-file FILE, or standard input (< FILE). BACKUP: 4+ hex digits of its id, or latest.";

fn init(files: &Files, repository: &str, words: &Words, env: &mut TaajEnv) -> i64 {
    match files.make_directory(repository) {
        Ok(()) | Err(FileError::Refused(Status::Exists)) => {}
        Err(error) => {
            eprintln!("backup: {repository}: {}", error.describe());
            return 1;
        }
    }
    let mut password = match password(files, words.value("--password-file")) {
        Ok(p) => p,
        Err(why) => {
            eprintln!("backup: {why}");
            return 2;
        }
    };
    let mut argon = ARGON_DEFAULT;
    if let Some(memory) = words.value("--argon-memory") {
        match memory.parse::<u32>() {
            // Not less than 8 MiB: a key file cheaper than that is a
            // password easily guessed (code review 1, finding 18).
            Ok(kib) if (8192..=backup::format::ARGON2_MEMORY_MAX).contains(&kib) => argon = Argon { memory: kib, ..argon },
            _ => {
                eprintln!("backup: --argon-memory: KiB, 8192 to 262144");
                return 2;
            }
        }
    }
    let made = Repository::init(FilesTarget { files, root: String::from(repository), written: Vec::new() }, env, &password, argon, "TheTaaJ backup 1 (backup-1)");
    crypto::ct::wipe(&mut password);
    match made {
        Ok(repo) => {
            println!("backup: a repository made at {repository} (id {}). Keep its password: nothing else opens it, and it is all a new machine needs.", hex(&repo.id));
            0
        }
        Err(error) => fail(&error),
    }
}

/// What to back up: the path given, or $HOME; from the root.
fn source_path(files: &Files, rest: &[String]) -> Result<String, String> {
    let given = match rest.first() {
        Some(source) => source.clone(),
        None => environment("HOME").ok_or_else(|| String::from("name what to back up (no $HOME here)"))?,
    };
    Ok(format!("/{}", files.resolve(&given)))
}

fn command_run(files: &Files, repo: &mut Repository<FilesTarget>, env: &mut TaajEnv, repository: &str, words: &Words, rest: &[String]) -> Result<i64, Error> {
    let source = source_path(files, rest).map_err(Error::Refused)?;
    const HOUR: u64 = 3600 * 1_000_000_000;
    let now = taaj::realtime_ns();
    let (good, _) = repo.snapshots()?;
    let newest = good.iter().filter(|(_, s)| s.source == source).map(|(_, s)| s.started).max().unwrap_or(0);
    // A clock set back (a flat clock battery) would make this backup the
    // oldest of all: `prune --keep-last` would forget it first, and
    // `latest` would not be it (code review 1, finding 7).
    if now == 0 || newest > now.saturating_add(HOUR / 60) {
        let (id, _) = good.iter().filter(|(_, s)| s.source == source).max_by_key(|(_, s)| s.started).expect("newest is one's");
        return Err(Error::Refused(format!(
            "the clock says {} UTC, before this source's newest backup {} ({} UTC): if the clock is wrong, set it (`date`) - every backup made now would be taken as the oldest; if that backup's time is wrong (made while the clock was), `backup forget {}` and run again",
            date(now),
            &hex(id)[..12],
            date(newest),
            &hex(id)[..12]
        )));
    }
    if let Some(hours) = words.value("--if-older") {
        let hours: u64 = hours.parse().unwrap_or(0);
        let age = now - newest;
        if newest != 0 && age > 7 * 24 * HOUR {
            println!("backup: WARNING: the newest backup of {source} is {} days old", age / (24 * HOUR));
        }
        if newest != 0 && age < hours.saturating_mul(HOUR) {
            println!("backup: the newest backup of {source} is {} hours old: nothing done", age / HOUR);
            return Ok(0);
        }
    }
    let mut notes = Vec::new();
    repo.lock(env, LockKind::Exclusive, holder(files, "run"), &mut notes)?;
    for note in &notes {
        println!("backup: {note}");
    }
    let removed = repo.clean_temporary()?;
    if removed > 0 {
        println!("backup: {removed} unfinished files of a run that was cut off removed");
    }
    let mut patterns = Vec::new();
    for (key, value) in &words.values {
        if key == "--exclude" {
            patterns.push(Pattern::new(value).ok_or_else(|| Error::Refused(format!("--exclude {value}: not a pattern")))?);
        }
    }
    let relative = |path: &str| -> Option<String> {
        let (path, source) = (path.trim_end_matches('/'), source.trim_end_matches('/'));
        if source.is_empty() {
            return Some(String::from(path.trim_start_matches('/'))).filter(|p| !p.is_empty());
        }
        path.strip_prefix(source).and_then(|rest| rest.strip_prefix('/')).map(String::from)
    };
    // What is left out whatever is asked: other file services' mounts
    // under the source, the repository itself, other clones.
    let mut skip: Vec<(String, String)> = Vec::new();
    for mount in files.mounts() {
        if let Some(path) = relative(&format!("/{}", mount.at)) {
            skip.push((path, String::from("another file service")));
        }
    }
    for known in ["mnt", "tmp", "dev", "proc", "efi", "system"] {
        if let Some(path) = relative(&format!("/{known}")) {
            if files.mount_of(known).is_some() && !skip.iter().any(|(p, _)| *p == path) {
                skip.push((path, String::from("another file service")));
            }
        }
    }
    if let Some(path) = relative(repository) {
        skip.push((path, String::from("the repository itself")));
    }
    if let Some(path) = relative("/.clones") {
        skip.push((path, String::from("clones")));
    }
    // A parent: the newest backup of this source, to skip unchanged files.
    let parent = good.iter().filter(|(_, s)| s.source == source).max_by_key(|(_, s)| s.started).map(|(id, _)| *id);
    // The administrator's run on the system volume: a snapshot, a clone.
    let on_system = files.mount_of(source.trim_start_matches('/')).is_none();
    let mut run_id = [0u8; 3];
    env.random(&mut run_id);
    // 48 bits of the repository's id: another repository's leftovers
    // are never taken for this one's (code review 1, finding 18).
    let prefix = format!("bkp-{}", &hex(&repo.id)[..12]);
    let clone_name = format!("{prefix}{}", hex(&run_id));
    let mut clone = None;
    if on_system {
        // Leftovers of this repository's runs that were cut off (its lock
        // is held now, so none of them is alive).
        if let Ok(list) = files.clones("/") {
            for name in list.iter().filter(|n| n.starts_with(&prefix)) {
                let _ = files.clone_delete("/", name);
            }
        }
        if let Ok(list) = files.snapshots("/") {
            for name in list.iter().filter(|n| n.starts_with(&prefix)) {
                let _ = files.snapshot_delete("/", name);
            }
        }
        match files.snapshot_take("/", &clone_name).and_then(|()| files.clone_make("/", &clone_name, &clone_name)) {
            Ok(()) => clone = Some(clone_name.clone()),
            Err(_) => {
                let _ = files.snapshot_delete("/", &clone_name);
            }
        }
    }
    let root = match &clone {
        Some(name) => format!("/.clones/{name}{}", if source == "/" { "" } else { source.as_str() }),
        None => source.clone(),
    };
    println!("backup: {} {source} into {repository}", if clone.is_some() { "a snapshot of" } else { "the live files of" });
    let user = environment("USER").unwrap_or_else(|| String::from(if clone.is_some() { "admin" } else { "" }));
    let options = Options {
        root,
        shown: source.clone(),
        patterns,
        default_excludes: !words.flag("--no-default-excludes"),
        skip,
        consistent: clone.is_some(),
        parent,
        machine: machine(files),
        user,
    };
    let mut source_files = FilesSource { files, strict: clone.is_some(), fatal: None };
    let mut shown_at = 0u64;
    let started = taaj::monotonic_ns();
    let result = run(repo, env, &mut source_files, &options, &mut |progress| {
        let now = taaj::monotonic_ns();
        if now.saturating_sub(shown_at) > 5_000_000_000 {
            shown_at = now;
            println!("backup: {} files, {} so far ({})", progress.counts.files, size(progress.counts.bytes), progress.path);
        }
    });
    if let Some(name) = &clone {
        let _ = files.clone_delete("/", name);
        let _ = files.snapshot_delete("/", name);
    }
    let report = result?;
    if let Some(fatal) = source_files.fatal {
        let _ = repo.forget(&report.snapshot);
        return Err(Error::Refused(format!("the backup failed: {fatal}")));
    }
    let seconds = (taaj::monotonic_ns() - started) / 1_000_000_000;
    let c = &report.counts;
    println!(
        "backup: {} made: {} files, {} directories, {} links, {}; {} new in {} objects; {} files unchanged since the last; {seconds} s",
        &hex(&report.snapshot)[..12],
        c.files,
        c.directories,
        c.links,
        size(c.bytes),
        size(c.new_bytes),
        c.new_objects,
        report.unchanged
    );
    for problem in report.failed.iter().chain(&report.torn).chain(&report.skipped).take(50) {
        println!("backup:   {}: {}", problem.path, problem.what);
    }
    if !report.failed.is_empty() {
        println!("backup: NOT COMPLETE: {} files or directories could not be backed up (listed above, and kept in the backup's record)", report.failed.len());
        return Ok(3);
    }
    if !report.torn.is_empty() {
        println!("backup: {} files changed while they were read: kept as last read, perhaps torn", report.torn.len());
        return Ok(3);
    }
    Ok(0)
}

fn command_list(repo: &mut Repository<FilesTarget>) -> Result<i64, Error> {
    let (good, bad) = repo.snapshots()?;
    for (id, s) in &good {
        let problems = s.problems.iter().filter(|p| !p.what.starts_with("skipped")).count();
        println!(
            "  {}  {} UTC  {}  {} files, {}  {}{}",
            &hex(id)[..12],
            date(s.started),
            s.source,
            s.counts.files,
            size(s.counts.bytes),
            if s.consistent { "consistent" } else { "live" },
            if problems > 0 { format!("  {problems} problems") } else { String::new() }
        );
    }
    for (id, error) in &bad {
        println!("  {}  CANNOT BE READ: {}", &hex(id)[..12], error.describe());
    }
    println!("backup: {} backups", good.len());
    Ok(if bad.is_empty() { 0 } else { 1 })
}

fn snapshot(repo: &mut Repository<FilesTarget>, name: Option<&String>) -> Result<([u8; 32], Snapshot), Error> {
    let name = name.ok_or_else(|| Error::Refused(String::from("name a backup (its id's first digits, or latest)")))?;
    let id = repo.find_snapshot(name)?;
    Ok((id, repo.load_snapshot(&id)?))
}

fn command_ls(repo: &mut Repository<FilesTarget>, rest: &[String]) -> Result<i64, Error> {
    let (_, s) = snapshot(repo, rest.first())?;
    let path = rest.get(1).map(String::as_str).unwrap_or("");
    let (entry, tree) = restore::find(repo, &s.tree, path)?;
    let entries = match (entry, tree) {
        (_, Some(tree)) => repo.load_tree(&tree)?.entries,
        (Some(entry), None) => alloc::vec![entry],
        (None, None) => Vec::new(),
    };
    for e in entries {
        let what = match &e.what {
            What::File { size: n, .. } => format!("{:>10}", size(*n)),
            What::Directory { .. } => format!("{:>10}", "dir"),
            What::Symlink { target } => format!("{:>10}", format!("-> {target}")),
        };
        println!("  {:04o} {:>5} {what}  {} {}{}", e.mode, e.owner, date(e.modified), e.name, if e.torn { "  (changed while read)" } else { "" });
    }
    Ok(0)
}

fn shared_lock(files: &Files, repo: &mut Repository<FilesTarget>, env: &mut TaajEnv, op: &str) -> Result<(), Error> {
    let mut notes = Vec::new();
    repo.lock(env, LockKind::Shared, holder(files, op), &mut notes)?;
    for note in notes {
        println!("backup: {note}");
    }
    Ok(())
}

fn print_failures(r: &restore::Report) {
    for f in r.failures.iter().take(30) {
        println!("backup:   {}: {}", f.path, f.what);
    }
    let more = (r.failures.len() as u64).saturating_sub(30) + r.failures_more;
    if more > 0 {
        println!("backup:   and {more} more");
    }
}

/// How many entries a restore did not restore exactly.
fn failed(r: &restore::Report) -> u64 {
    r.failures.len() as u64 + r.failures_more
}

fn command_restore(files: &Files, repo: &mut Repository<FilesTarget>, env: &mut TaajEnv, words: &Words, rest: &[String]) -> Result<i64, Error> {
    shared_lock(files, repo, env, "restore")?;
    let (id, s) = snapshot(repo, rest.first())?;
    let path = rest.get(1).cloned().unwrap_or_default();
    // Only the administrator sets owners: anyone else's CHOWN is refused.
    let owners = environment("USER").is_none() || environment("USER").as_deref() == Some("admin");
    let options = restore::Options { owners };
    if let Some(over) = words.value("--over") {
        if !path.is_empty() || words.value("--to").is_some() {
            return Err(Error::Refused(String::from("--over restores a whole backup over where it came from: no PATH, no --to")));
        }
        // The place is typed by the person, and must be where the backup
        // came from: a backup's own word for it is never enough (a
        // hostile or mislabelled one could say /etc, or "/home/ann/..";
        // code review 1, finding 6).
        let place = format!("/{}", files.resolve(over));
        if place != s.source || format!("/{}", files.resolve(&s.source)) != s.source {
            return Err(Error::Refused(format!("--over {over}: this backup is of {}: name that place, exactly", s.source)));
        }
        if place == "/" {
            return Err(Error::Refused(String::from("--over of / would rename the running system's directories: restore --to a directory, then move what you need")));
        }
        if !words.flag("--yes") {
            // The answer is typed: never taken from a file or a pipe
            // (the password's, perhaps), which cannot mean it.
            if !taaj::input_is_keyboard() {
                return Err(Error::Refused(String::from("--over asks first, at the keyboard: with no one to ask, say --yes")));
            }
            println!("backup: restore {} over {}: what is there now is moved into {}/.before-restore-*. Type yes:", &hex(&id)[..12], s.source, s.source);
            let mut answer = [0u8; 16];
            let n = taaj::input().read(&mut answer);
            if answer[..n].trim_ascii() != b"yes" {
                println!("backup: not restored");
                return Ok(1);
            }
        }
        let mut sink = FilesSink::new(files, &s.source).map_err(|e| Error::Refused(format!("{}: {}", s.source, e.describe())))?;
        let mut tag = [0u8; 4];
        env.random(&mut tag);
        let tag = format!("{}-{}", taaj::realtime_ns() / 1_000_000_000, hex(&tag));
        let over = restore_over(repo, env, &s, &mut sink, &tag, &options)?;
        let r = &over.restore;
        if failed(r) > 0 {
            print_failures(r);
            println!("backup: NOTHING SWAPPED: {} entries could not be restored exactly; the restored copies are in {}/.backup-restore-{tag}-*", failed(r), s.source);
            return Ok(1);
        }
        println!("backup: {} restored over {}: {} files, {}; what was there is in {}/{}", &hex(&id)[..12], s.source, r.files, size(r.bytes), s.source, over.kept);
        return Ok(0);
    }
    let Some(to) = words.value("--to") else {
        return Err(Error::Refused(String::from("say where: --to DIR (a new or empty directory), or --over")));
    };
    match files.make_directory(to) {
        Ok(()) => {}
        Err(FileError::Refused(Status::Exists)) => {
            let mut any = false;
            let _ = files.list(to, |_, _, _| any = true);
            if any {
                return Err(Error::Refused(format!("{to}: not empty: restore into a new or empty directory (or --over)")));
            }
        }
        Err(error) => return Err(Error::Refused(format!("{to}: {}", error.describe()))),
    }
    let mut sink = FilesSink::new(files, to).map_err(|e| Error::Refused(format!("{to}: {}", e.describe())))?;
    let r = restore(repo, env, &s, &path, &mut sink, "", &options)?;
    if let Err(error) = files.sync(to) {
        println!("backup: {to}: not synced: {}", error.describe());
    }
    print_failures(&r);
    println!("backup: restored {} files, {} directories, {} links, {} into {to}{}", r.files, r.directories, r.links, size(r.bytes), if failed(&r) == 0 { String::new() } else { format!("; {} NOT RESTORED EXACTLY (above)", failed(&r)) });
    Ok(if failed(&r) == 0 { 0 } else { 1 })
}

fn command_compare(files: &Files, repo: &mut Repository<FilesTarget>, env: &mut TaajEnv, words: &Words, rest: &[String]) -> Result<i64, Error> {
    shared_lock(files, repo, env, "compare")?;
    let (_, s) = snapshot(repo, rest.first())?;
    let Some(dir) = rest.get(1) else { return Err(Error::Refused(String::from("compare with what: a directory"))) };
    let path = rest.get(2).cloned().unwrap_or_default();
    let dir = format!("/{}", files.resolve(dir));
    let modes = files.space(&dir).map(|space| space.name_max >= 255).unwrap_or(true) && !words.flag("--quick");
    let mut source = FilesSource { files, strict: false, fatal: None };
    let report = compare(repo, env, &s, &path, &mut source, &dir, &compare::Options { modes, times: true })?;
    for (path, what) in report.differences.iter().take(50) {
        println!("backup:   {path}: {what}");
    }
    if report.differences.is_empty() {
        println!("backup: {dir} is the same as the backup: {} entries", report.same);
        Ok(0)
    } else {
        println!("backup: {} differences ({} entries the same)", report.differences.len(), report.same);
        Ok(1)
    }
}

fn command_verify(files: &Files, repo: &mut Repository<FilesTarget>, env: &mut TaajEnv, words: &Words, rest: &[String]) -> Result<i64, Error> {
    let repair = words.flag("--repair");
    if repair {
        let mut notes = Vec::new();
        repo.lock(env, LockKind::Exclusive, holder(files, "verify --repair"), &mut notes)?;
    } else {
        shared_lock(files, repo, env, "verify")?;
    }
    let which = match rest.first() {
        Some(name) => Some(repo.find_snapshot(name)?),
        None => None,
    };
    let r = verify(repo, env, which, !words.flag("--quick"), repair)?;
    for (object, why) in &r.bad {
        println!("backup:   DAMAGED {object}: {why}");
    }
    for (snapshot, why) in &r.bad_snapshots {
        println!("backup:   THE BACKUP {snapshot}: {why}");
    }
    for (snapshot, path, why) in &r.broken {
        println!("backup:   in {snapshot}: {path}: {why}");
    }
    if r.broken_more > 0 {
        println!("backup:   and {} more files", r.broken_more);
    }
    if r.moved > 0 {
        println!("backup: {} damaged objects moved into damaged/: the next run stores them again", r.moved);
    }
    if r.clean() {
        println!("backup: verified: {} backups, {} directories, {} chunks ({}), every MAC and id right", r.snapshots, r.trees, r.chunks, size(r.bytes));
        Ok(0)
    } else {
        println!("backup: VERIFY FAILED: {} damaged objects, {} unreadable backups", r.bad.len(), r.bad_snapshots.len());
        Ok(1)
    }
}

fn command_prune(files: &Files, repo: &mut Repository<FilesTarget>, env: &mut TaajEnv, words: &Words) -> Result<i64, Error> {
    let keep = Keep {
        last: words.number("--keep-last").map_err(Error::Refused)?,
        daily: words.number("--keep-daily").map_err(Error::Refused)?,
        weekly: words.number("--keep-weekly").map_err(Error::Refused)?,
        monthly: words.number("--keep-monthly").map_err(Error::Refused)?,
    };
    let dry = words.flag("--dry-run");
    if !dry {
        let mut notes = Vec::new();
        repo.lock(env, LockKind::Exclusive, holder(files, "prune"), &mut notes)?;
        for note in notes {
            println!("backup: {note}");
        }
    }
    let r = prune::prune(repo, env, keep, dry)?;
    for id in &r.forgotten {
        println!("backup:   {} {}", if dry { "would forget" } else { "forgot" }, &hex(id)[..12]);
    }
    if dry {
        println!("backup: would keep {}, forget {}; {} objects unused now", r.kept.len(), r.forgotten.len(), r.unused_before);
    } else {
        println!("backup: pruned: {} kept, {} forgotten, {} objects removed", r.kept.len(), r.forgotten.len(), r.removed);
    }
    Ok(0)
}

fn command_forget(files: &Files, repo: &mut Repository<FilesTarget>, env: &mut TaajEnv, rest: &[String]) -> Result<i64, Error> {
    let mut notes = Vec::new();
    repo.lock(env, LockKind::Exclusive, holder(files, "forget"), &mut notes)?;
    let name = rest.first().ok_or_else(|| Error::Refused(String::from("forget which backup?")))?;
    // A backup that cannot be read is found by its name alone.
    let id = repo.find_snapshot(name)?;
    repo.forget(&id)?;
    println!("backup: {} forgotten (its chunks go at the next prune)", &hex(&id)[..12]);
    Ok(0)
}
