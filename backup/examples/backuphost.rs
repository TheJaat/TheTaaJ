//! backuphost: the crate on this host's files - a repository in a
//! directory, backups of a directory tree. For the host's check that
//! tools/backup-read.py (written from the format document alone) reads
//! what this crate writes, and for trying the format by hand.
//!
//!   backuphost init REPO PASSWORD_FILE
//!   backuphost run REPO PASSWORD_FILE DIR
//!   backuphost verify REPO PASSWORD_FILE

use std::fs;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;

use backup::format::{Argon, Attribute};
use backup::repo::{Holder, LockKind, Repository};
use backup::run::{run, Options};
use backup::verify::verify;
use backup::{Env, Meta, Said, Source, SourceKind, Target, TargetError, TargetErrorKind};

struct Dir(PathBuf);

fn te(e: std::io::Error) -> TargetError {
    let kind = match e.kind() {
        std::io::ErrorKind::NotFound => TargetErrorKind::NotFound,
        std::io::ErrorKind::AlreadyExists => TargetErrorKind::Exists,
        _ => TargetErrorKind::Other,
    };
    TargetError::new(kind, &e.to_string())
}

impl Target for Dir {
    fn read(&mut self, path: &str, max: usize) -> Result<Vec<u8>, TargetError> {
        let p = self.0.join(path);
        if fs::metadata(&p).map_err(te)?.len() as usize > max {
            return Err(TargetError::new(TargetErrorKind::Other, "too big"));
        }
        fs::read(p).map_err(te)
    }
    fn write_new(&mut self, path: &str, data: &[u8]) -> Result<(), TargetError> {
        use std::io::Write;
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(self.0.join(path)).map_err(te)?;
        f.write_all(data).map_err(te)
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), TargetError> {
        fs::rename(self.0.join(from), self.0.join(to)).map_err(te)
    }
    fn remove(&mut self, path: &str) -> Result<(), TargetError> {
        let p = self.0.join(path);
        if p.is_dir() { fs::remove_dir(p) } else { fs::remove_file(p) }.map_err(te)
    }
    fn list(&mut self, directory: &str) -> Result<Vec<String>, TargetError> {
        fs::read_dir(self.0.join(directory)).map_err(te)?.map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()).map_err(te)).collect()
    }
    fn make_dir(&mut self, path: &str) -> Result<(), TargetError> {
        fs::create_dir(self.0.join(path)).map_err(te)
    }
    fn sync(&mut self) -> Result<(), TargetError> {
        Ok(())
    }
    fn free(&mut self) -> Option<u64> {
        None
    }
}

struct Tree;

impl Source for Tree {
    fn list(&mut self, directory: &str) -> Result<Vec<String>, Said> {
        fs::read_dir(directory).map_err(|e| e.to_string())?.map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()).map_err(|e| e.to_string())).collect()
    }
    fn meta(&mut self, path: &str) -> Result<Meta, Said> {
        let m = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
        let kind = if m.is_file() {
            SourceKind::File
        } else if m.is_dir() {
            SourceKind::Directory
        } else if m.file_type().is_symlink() {
            SourceKind::Symlink
        } else {
            SourceKind::Other
        };
        let ns = |s: i64, n: i64| (s as u64) * 1_000_000_000 + n as u64;
        Ok(Meta { kind, size: m.len(), mode: m.permissions().mode() & 0o7777, owner: m.uid(), group: m.gid(), modified: ns(m.mtime(), m.mtime_nsec()), changed: ns(m.ctime(), m.ctime_nsec()), file: m.ino(), links: m.nlink() as u32 })
    }
    fn read(&mut self, path: &str, each: &mut dyn FnMut(&[u8])) -> Result<u64, Said> {
        let mut f = fs::File::open(path).map_err(|e| e.to_string())?;
        let mut buffer = vec![0u8; 1 << 20];
        let mut total = 0;
        loop {
            let n = f.read(&mut buffer).map_err(|e| e.to_string())?;
            if n == 0 {
                return Ok(total);
            }
            total += n as u64;
            each(&buffer[..n]);
        }
    }
    fn read_link(&mut self, path: &str) -> Result<String, Said> {
        Ok(fs::read_link(path).map_err(|e| e.to_string())?.to_string_lossy().into_owned())
    }
    fn attributes(&mut self, _path: &str) -> Result<Vec<Attribute>, Said> {
        Ok(Vec::new())
    }
}

struct HostEnv;

impl Env for HostEnv {
    fn now(&mut self) -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0)
    }
    fn random(&mut self, out: &mut [u8]) {
        fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(out)).expect("/dev/urandom");
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let password = fs::read(&args[3]).expect("the password file");
    let password = password.split(|&b| b == b'\n').next().unwrap().to_vec();
    let repo_dir = PathBuf::from(&args[2]);
    let mut env = HostEnv;
    match args[1].as_str() {
        "init" => {
            fs::create_dir_all(&repo_dir).unwrap();
            Repository::init(Dir(repo_dir), &mut env, &password, Argon { memory: 8192, passes: 1, lanes: 1 }, "backuphost").expect("init");
        }
        "run" => {
            let mut repo = Repository::open(Dir(repo_dir), &password).expect("open");
            let mut notes = vec![];
            repo.lock(&mut env, LockKind::Exclusive, Holder { machine: "host".into(), pid: std::process::id() as u64, boot: String::new(), op: "run".into(), since: 0 }, &mut notes).unwrap();
            let options = Options { root: args[4].clone(), shown: args[4].clone(), patterns: vec![], default_excludes: true, skip: vec![], consistent: false, parent: None, machine: "host".into(), user: "me".into() };
            let report = run(&mut repo, &mut env, &mut Tree, &options, &mut |_| {}).expect("run");
            println!("{} {} files", backup::format::hex(&report.snapshot), report.counts.files);
        }
        "verify" => {
            let mut repo = Repository::open(Dir(repo_dir), &password).expect("open");
            let r = verify(&mut repo, &mut env, None, true, false).unwrap();
            println!("clean: {}", r.clean());
        }
        _ => panic!("init, run or verify"),
    }
}
