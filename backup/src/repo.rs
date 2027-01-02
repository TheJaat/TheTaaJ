//! A repository on its target: made, opened with a password, objects
//! stored and loaded, snapshots saved, listed and forgotten, locks taken.
//!
//! The one rule of writing (design, "Crash safety"): **nothing is put
//! where a reader or a later run trusts it until all its bytes are on the
//! disk.** An object is written under a temporary name (`.t-...`) in
//! the directory it belongs in, the target synced, and only then renamed
//! to its id; a later run takes any object it finds as whole, and reuses
//! it. A snapshot - the commit point of a backup - is written the same
//! way, after every object it names is renamed and synced. So an
//! interruption anywhere leaves temporary files and unnamed objects
//! (reused by the next run, or removed by prune), never a backup that
//! names what is not there.
//!
//! Why the temporary name is in the final directory, not in a `tmp/`
//! (design review, finding 1): FAT and exFAT rename across directories
//! by adding the new name first and removing the old one second
//! (fat/src/volume.rs), and mnt runs no fsck - so a power cut between
//! leaves two names on one cluster chain, and removing the temporary
//! name would free the object's clusters under it. Within a directory a
//! cut loses at most a name. And a temporary file is removed only if no
//! object has the name it was going to get (`clean_temporary`).

use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::format::{self, hex, parse_id, Config, Damage, Id, Keys, Kind, Snapshot, OBJECT_MAX};
use crate::{join, Env, Error, Target, TargetError, TargetErrorKind};

pub const CONFIG: &str = "config";
pub const KEYS: &str = "keys";
pub const DATA: &str = "data";
pub const SNAPSHOTS: &str = "snapshots";
pub const LOCKS: &str = "locks";
/// What a temporary file's name starts with.
pub const TEMPORARY: &str = ".t-";
pub const README: &str = "README.txt";
/// The most key files a password is tried against.
pub const KEY_FILES_TRIED: usize = 8;

/// Objects written under temporary names before the target is synced and they are
/// renamed into `data/`: at most this many bytes.
pub const BATCH_BYTES: usize = 64 << 20;

/// Every holder writes its lock again this often, and checks it is
/// still there (design review, finding 2).
pub const LOCK_REFRESH_NS: u64 = 5 * 60 * 1_000_000_000;

const README_TEXT: &str = "This directory is a backup repository made by TheTaaJ's `backup` program.\n\
Its format (version 1) is written out in full in TheTaaJ's source, docs/design/backup.md:\n\
content-addressed chunks, LZ4-compressed, encrypted with ChaCha20-Poly1305, the key wrapped\n\
under Argon2id of the password. Restore with `backup restore` on TheTaaJ, or with\n\
tools/backup-read.py on any machine with Python 3 and its `cryptography` package.\n\
Do not change anything here by hand.\n";

/// Whether a lock lets others read (restore, verify, compare) or holds
/// the repository alone (run, prune).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockKind {
    Shared,
    Exclusive,
}

/// Who is taking a lock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
    pub machine: String,
    pub pid: u64,
    /// This boot of this machine: a token no other boot has.
    pub boot: String,
    /// What for ("run", "prune", "restore"...).
    pub op: String,
    /// When this boot began (ns since 1970, by this machine's clock: the
    /// time now less the time since boot); 0 if not known. Not written
    /// in the lock: only what a holder compares others' locks with.
    pub since: u64,
}

/// A lock file, as read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lock {
    pub kind: LockKind,
    pub holder: Holder,
    pub time: u64,
}

impl Lock {
    fn encode(&self) -> String {
        format!(
            "kind={}\nop={}\nmachine={}\npid={}\ntime={}\nboot={}\n",
            match self.kind {
                LockKind::Shared => "shared",
                LockKind::Exclusive => "exclusive",
            },
            one_line(&self.holder.op),
            one_line(&self.holder.machine),
            self.holder.pid,
            self.time,
            one_line(&self.holder.boot)
        )
    }

    fn decode(bytes: &[u8]) -> Option<Lock> {
        let text = core::str::from_utf8(bytes).ok()?;
        let field = |key: &str| text.lines().find_map(|line| line.strip_prefix(key).and_then(|rest| rest.strip_prefix('=')));
        let kind = match field("kind")? {
            "shared" => LockKind::Shared,
            "exclusive" => LockKind::Exclusive,
            _ => return None,
        };
        Some(Lock {
            kind,
            holder: Holder { op: String::from(field("op")?), machine: String::from(field("machine")?), pid: field("pid")?.parse().ok()?, boot: String::from(field("boot")?), since: 0 },
            time: field("time")?.parse().ok()?,
        })
    }

    /// Whether this lock is surely left by a process that is gone:
    /// written by this machine in an earlier boot. Two proofs, each
    /// alone not enough (code review 1, finding 1):
    ///   - its boot token is not ours, and both are real tokens (a
    ///     holder that could not have one says "" and is never judged by
    ///     it, nor judges others: a token is a file in /tmp, which a
    ///     person can remove);
    ///   - it was last written (every LOCK_REFRESH_NS while held) before
    ///     this boot began, by this machine's clock - which a clock set
    ///     forward after the lock was written could fake alone.
    /// Nothing else is taken as stale by itself - not an old time on
    /// another machine, whose clock may be wrong, or a holder that slept
    /// (hibernation): those take `backup unlock` from a person (design
    /// review, finding 2).
    pub fn stale(&self, us: &Holder) -> bool {
        let token = |boot: &str| boot.len() == 32 && boot.bytes().all(|b| b.is_ascii_hexdigit());
        self.holder.machine == us.machine && token(&self.holder.boot) && token(&us.boot) && self.holder.boot != us.boot && us.since != 0 && self.time < us.since
    }

    pub fn describe(&self, name: &str) -> String {
        format!("locks/{name}: {} for `{}` by process {} on {}", if self.kind == LockKind::Exclusive { "held alone" } else { "shared" }, self.holder.op, self.holder.pid, self.holder.machine)
    }
}

fn one_line(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

/// A repository, opened.
pub struct Repository<T: Target> {
    pub target: T,
    pub id: [u8; 16],
    keys: Keys,
    pub config: Config,
    /// The ids in `data/`, once listed.
    known: Option<BTreeSet<Id>>,
    /// Objects in `tmp/`, waiting for a sync to be renamed into `data/`.
    pending: Vec<(String, Id)>,
    pending_ids: BTreeSet<Id>,
    pending_bytes: usize,
    /// Objects this process uses that it found in `data/` rather than
    /// wrote: looked for again before a snapshot naming them is saved
    /// (code review 1, finding 2).
    reused: BTreeSet<Id>,
    /// This repository's lock, if one is held: its name, its kind, what
    /// it said, and when it was written.
    lock: Option<(String, Lock)>,
    /// What `store` wrote since it was opened.
    pub new_bytes: u64,
    pub new_objects: u64,
}

/// `data/XX/REST` for an id.
pub fn object_path(id: &Id) -> String {
    let text = hex(id);
    format!("{DATA}/{}/{}", &text[..2], &text[2..])
}

pub fn snapshot_path(id: &Id) -> String {
    format!("{SNAPSHOTS}/{}", hex(id))
}

fn random_name(env: &mut dyn Env) -> String {
    let mut bytes = [0u8; 8];
    env.random(&mut bytes);
    hex(&bytes)
}

/// A target's error as the repository's, for `path`.
fn at(path: &str) -> impl FnOnce(TargetError) -> Error + '_ {
    move |error| Error::target(path, error)
}

/// `make_dir`, taking one that is there as made.
fn make_dir<T: Target>(target: &mut T, path: &str) -> Result<(), Error> {
    match target.make_dir(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind == TargetErrorKind::Exists => Ok(()),
        Err(error) => Err(Error::target(path, error)),
    }
}

/// The temporary name for `name` in `directory`: `.t-`, the first 20
/// characters of the name it will get, and 8 random hex digits.
fn temporary_for(env: &mut dyn Env, directory: &str, name: &str) -> String {
    let start: String = name.chars().take(20).collect();
    join(directory, &format!("{TEMPORARY}{start}-{}", &random_name(env)[..8]))
}

/// `name` in `directory` written whole - under a temporary name there
/// first, synced, then renamed. `name` has nothing yet, or holds the
/// same bytes (an object's id is its contents').
fn put_durably<T: Target>(target: &mut T, env: &mut dyn Env, directory: &str, name: &str, data: &[u8]) -> Result<(), Error> {
    let path = join(directory, name);
    let path = path.as_str();
    let temporary = temporary_for(env, directory, name);
    if let Err(error) = target.write_new(&temporary, data) {
        let _ = target.remove(&temporary);
        return Err(Error::target(&temporary, error));
    }
    target.sync().map_err(at(&temporary))?;
    rename_into_place(target, &temporary, path)?;
    target.sync().map_err(at(path))
}

/// `from` renamed to `to`; if the target will not rename onto a name that
/// is there (FAT's way), what is there is the same, and `from` goes.
fn rename_into_place<T: Target>(target: &mut T, from: &str, to: &str) -> Result<(), Error> {
    match target.rename(from, to) {
        Ok(()) => Ok(()),
        Err(error) if error.kind == TargetErrorKind::Exists => {
            let _ = target.remove(from);
            Ok(())
        }
        Err(error) => Err(Error::target(to, error)),
    }
}

impl<T: Target> Repository<T> {
    /// A new repository in the target's directory, which must be empty:
    /// its directories, a README, a key file for `password`, and last
    /// the config (what makes it a repository).
    pub fn init(mut target: T, env: &mut dyn Env, password: &[u8], argon: format::Argon, made_by: &str) -> Result<Repository<T>, Error> {
        match target.list("") {
            Ok(names) if names.is_empty() => {}
            Ok(names) if names.iter().any(|n| n == CONFIG) => return Err(Error::NotARepository(String::from("there is a repository here already"))),
            Ok(_) => return Err(Error::NotARepository(String::from("the directory is not empty: a repository is made in a new or empty directory"))),
            Err(error) => return Err(Error::target("", error)),
        }
        if password.is_empty() {
            return Err(Error::Refused(String::from("a password may not be empty")));
        }
        for directory in [KEYS, DATA, SNAPSHOTS, LOCKS] {
            make_dir(&mut target, directory)?;
        }
        for n in 0..=255u8 {
            make_dir(&mut target, &join(DATA, &hex(&[n])))?;
        }
        put_durably(&mut target, env, "", README, README_TEXT.as_bytes())?;
        let mut id = [0u8; 16];
        env.random(&mut id);
        let mut master = [0u8; 32];
        env.random(&mut master);
        let (mut salt, mut nonce) = ([0u8; 32], [0u8; 12]);
        env.random(&mut salt);
        env.random(&mut nonce);
        let key_file = format::make_key_file(&id, argon, password, &salt, &nonce, &master).map_err(crypto_error);
        let key_file = match key_file {
            Ok(file) => file,
            Err(error) => {
                crypto::ct::wipe(&mut master);
                return Err(error);
            }
        };
        let keys = Keys::derive(&master, &id);
        crypto::ct::wipe(&mut master);
        let key_name = random_name(env);
        put_durably(&mut target, env, KEYS, &key_name, &key_file)?;
        let config = Config::new(env.now(), made_by);
        let (_, body) = keys.seal(Kind::Config, &format::encode_config_body(&config));
        put_durably(&mut target, env, "", CONFIG, &format::encode_config(&id, &body))?;
        Ok(Repository::new(target, id, keys, config))
    }

    fn new(target: T, id: [u8; 16], keys: Keys, config: Config) -> Repository<T> {
        Repository { target, id, keys, config, known: None, pending: Vec::new(), pending_ids: BTreeSet::new(), pending_bytes: 0, reused: BTreeSet::new(), lock: None, new_bytes: 0, new_objects: 0 }
    }

    /// The repository in the target's directory, opened with `password`:
    /// each password key file tried until one opens.
    pub fn open(mut target: T, password: &[u8]) -> Result<Repository<T>, Error> {
        let config = match target.read(CONFIG, 4096) {
            Ok(bytes) => bytes,
            Err(error) if error.kind == TargetErrorKind::NotFound => return Err(Error::NotARepository(String::from("no backup repository here (no config file)"))),
            Err(error) => return Err(Error::target(CONFIG, error)),
        };
        let (id, body) = format::decode_config(&config).map_err(|damage| Error::Damaged { what: String::from(CONFIG), damage })?;
        let names = target.list(KEYS).map_err(at(KEYS))?;
        // A key file that cannot be read or is not one: another may open.
        // Say nothing yet: a wrong password says it all. The cheapest
        // tried first, and at most KEY_FILES_TRIED of them: a hostile
        // repository must not make opening it take hours (review, 20).
        let mut files = Vec::new();
        for name in names.iter().filter(|name| !name.starts_with(TEMPORARY)) {
            let Ok(bytes) = target.read(&join(KEYS, name), 4096) else { continue };
            let Ok(file) = format::decode_key_file(&bytes) else { continue };
            let format::KeyFile::Password { repository, argon, .. } = &file else { continue };
            if *repository != id {
                continue;
            }
            files.push((u64::from(argon.memory) * u64::from(argon.passes), file));
        }
        files.sort_by_key(|(cost, _)| *cost);
        let untried = files.len().saturating_sub(KEY_FILES_TRIED);
        files.truncate(KEY_FILES_TRIED);
        let mut tried = 0;
        for (_, file) in files {
            tried += 1;
            match format::open_key_file(&file, password) {
                Ok(mut master) => {
                    let keys = Keys::derive(&master, &id);
                    crypto::ct::wipe(&mut master);
                    let plain = keys.open(Kind::Config, body, None).map_err(|damage| Error::Damaged { what: String::from(CONFIG), damage })?;
                    let config = format::decode_config_body(&plain).map_err(|damage| Error::Damaged { what: String::from(CONFIG), damage })?;
                    return Ok(Repository::new(target, id, keys, config));
                }
                Err(crypto::Error::Forged) => {}
                Err(error) => return Err(crypto_error(error)),
            }
        }
        if tried == 0 {
            return Err(Error::NotARepository(String::from("no key file here opens with a password (keys/ is empty or damaged)")));
        }
        if untried > 0 {
            // Junk key files may be hiding the real one (code review 1,
            // finding 16): said, not taken as a wrong password.
            return Err(Error::Refused(format!("the password opens none of the {KEY_FILES_TRIED} cheapest key files; {untried} more were not tried (a repository holds few: remove the ones that are not yours from keys/)")));
        }
        Err(Error::WrongPassword)
    }

    pub fn keys(&self) -> &Keys {
        &self.keys
    }

    // ---- objects ----------------------------------------------------------

    /// The ids in `data/`, listed once: which objects a run need not
    /// store again. Names that are not an id are left alone.
    pub fn known(&mut self) -> Result<&BTreeSet<Id>, Error> {
        if self.known.is_none() {
            let mut known = BTreeSet::new();
            for n in 0..=255u8 {
                let prefix = hex(&[n]);
                let directory = join(DATA, &prefix);
                let names = match self.target.list(&directory) {
                    Ok(names) => names,
                    Err(error) if error.kind == TargetErrorKind::NotFound => continue,
                    Err(error) => return Err(Error::target(&directory, error)),
                };
                for name in names {
                    if let Some(id) = parse_id(&format!("{prefix}{name}")) {
                        known.insert(id);
                    }
                }
            }
            self.known = Some(known);
        }
        Ok(self.known.as_ref().expect("listed"))
    }

    /// The list of `data/` forgotten: listed again when next needed.
    pub fn forget_known(&mut self) {
        self.known = None;
    }

    /// Whether the object is in `data/` (or waiting to be).
    pub fn has(&mut self, id: &Id) -> Result<bool, Error> {
        if self.pending_ids.contains(id) {
            return Ok(true);
        }
        let there = self.known()?.contains(id);
        if there {
            self.reused.insert(*id);
        }
        Ok(there)
    }

    /// The object of `kind` with these bytes, stored unless it is there:
    /// its id. It is in `data/` only after the next `flush`.
    pub fn store(&mut self, env: &mut dyn Env, kind: Kind, plain: &[u8]) -> Result<Id, Error> {
        let id = self.keys.id(kind, plain);
        if self.has(&id)? {
            return Ok(id);
        }
        let (_, sealed) = self.keys.seal(kind, plain);
        let text = hex(&id);
        let directory = join(DATA, &text[..2]);
        let temporary = temporary_for(env, &directory, &text[2..]);
        if let Err(error) = self.target.write_new(&temporary, &sealed) {
            // Half a file, if any, is not left to take room.
            let _ = self.target.remove(&temporary);
            return Err(Error::target(&temporary, error));
        }
        self.pending.push((temporary, id));
        self.pending_ids.insert(id);
        self.pending_bytes += sealed.len();
        self.new_bytes += sealed.len() as u64;
        self.new_objects += 1;
        if self.pending_bytes >= BATCH_BYTES {
            self.flush()?;
        }
        Ok(id)
    }

    /// Every object waiting under its temporary name renamed to its id:
    /// the target synced first, so each is whole before it is where it
    /// is trusted.
    pub fn flush(&mut self) -> Result<(), Error> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let result = self.put_pending();
        if result.is_err() {
            // Which of them reached `data/` is not known: listed again
            // when next asked, so none is taken as there that is not.
            self.known = None;
            self.pending.clear();
        }
        self.pending_ids.clear();
        self.pending_bytes = 0;
        result
    }

    fn put_pending(&mut self) -> Result<(), Error> {
        self.target.sync().map_err(at(DATA))?;
        // Taken whole, not one `remove(0)` at a time: a batch of small
        // objects is hundreds of thousands (code review 1, finding 8).
        // On an error `flush` forgets the rest anyway; their temporaries
        // go at the next clean_temporary.
        for (temporary, id) in core::mem::take(&mut self.pending) {
            let path = object_path(&id);
            rename_into_place(&mut self.target, &temporary, &path)?;
            if let Some(known) = &mut self.known {
                known.insert(id);
            }
        }
        Ok(())
    }

    /// The objects still under temporary names removed (a run that
    /// failed: they take room, and nothing names them).
    pub fn drop_pending(&mut self) {
        for (temporary, _) in core::mem::take(&mut self.pending) {
            let _ = self.target.remove(&temporary);
        }
        self.pending_ids.clear();
        self.pending_bytes = 0;
    }

    /// An object's plain bytes, every check made.
    pub fn load(&mut self, kind: Kind, id: &Id) -> Result<Vec<u8>, Error> {
        let path = object_path(id);
        let bytes = self.target.read(&path, OBJECT_MAX).map_err(at(&path))?;
        self.keys.open(kind, &bytes, Some(id)).map_err(|damage| Error::Damaged { what: path, damage })
    }

    pub fn load_tree(&mut self, id: &Id) -> Result<format::Tree, Error> {
        let plain = self.load(Kind::Tree, id)?;
        format::decode_tree(&plain).map_err(|damage| Error::Damaged { what: object_path(id), damage })
    }

    pub fn load_list(&mut self, id: &Id) -> Result<Vec<Id>, Error> {
        let plain = self.load(Kind::List, id)?;
        format::decode_list(&plain).map_err(|damage| Error::Damaged { what: object_path(id), damage })
    }

    // ---- snapshots ----------------------------------------------------------

    /// The ids named in `snapshots/` (anything else there left alone), in
    /// no order.
    pub fn snapshot_ids(&mut self) -> Result<Vec<Id>, Error> {
        let names = self.target.list(SNAPSHOTS).map_err(at(SNAPSHOTS))?;
        Ok(names.iter().filter_map(|name| parse_id(name)).collect())
    }

    pub fn load_snapshot(&mut self, id: &Id) -> Result<Snapshot, Error> {
        let path = snapshot_path(id);
        let bytes = self.target.read(&path, OBJECT_MAX).map_err(at(&path))?;
        let plain = self.keys.open(Kind::Snapshot, &bytes, Some(id)).map_err(|damage| Error::Damaged { what: path.clone(), damage })?;
        format::decode_snapshot(&plain).map_err(|damage| Error::Damaged { what: path, damage })
    }

    /// Every snapshot, oldest first (by when it started, then id); those
    /// that cannot be read, apart.
    pub fn snapshots(&mut self) -> Result<(Vec<(Id, Snapshot)>, Vec<(Id, Error)>), Error> {
        let mut good = Vec::new();
        let mut bad = Vec::new();
        for id in self.snapshot_ids()? {
            match self.load_snapshot(&id) {
                Ok(snapshot) => good.push((id, snapshot)),
                Err(error) => bad.push((id, error)),
            }
        }
        good.sort_by(|a: &(Id, Snapshot), b: &(Id, Snapshot)| (a.1.started, a.0).cmp(&(b.1.started, b.0)));
        Ok((good, bad))
    }

    /// The commit point of a backup: every object it names put into
    /// `data/` and synced, then the snapshot written, synced, renamed
    /// into `snapshots/`, synced.
    pub fn save_snapshot(&mut self, env: &mut dyn Env, snapshot: &Snapshot) -> Result<Id, Error> {
        self.flush()?;
        self.check_lock()?;
        // What this run took as there, looked for again: a prune whose
        // lock was taken from it (`backup unlock`, or a lock wrongly
        // taken as stale) may have removed some since. A snapshot that
        // names a missing object is never written (code review 1,
        // finding 2).
        if !self.reused.is_empty() {
            self.forget_known();
            self.known()?;
            let known = self.known.as_ref().expect("listed just now");
            if let Some(gone) = self.reused.iter().find(|id| !known.contains(*id)) {
                return Err(Error::Locked(format!("{} was removed while this backup ran (a prune, while its lock was gone?): this backup is not saved - run it again", object_path(gone))));
            }
        }
        let encoded = format::encode_snapshot(snapshot);
        if encoded.len() > format::PLAIN_MAX {
            return Err(Error::Refused(String::from("the backup's record is larger than 16 MiB: too many problems or exclusions to keep")));
        }
        let (id, sealed) = self.keys.seal(Kind::Snapshot, &encoded);
        // The lock looked at again last thing before, and once after
        // (code review 2, finding 2): removed during the listing above, a
        // prune may have started and missed this snapshot.
        self.check_lock()?;
        put_durably(&mut self.target, env, SNAPSHOTS, &hex(&id), &sealed)?;
        if self.check_lock().is_err() {
            return Err(Error::Locked(format!("the backup {} is written, but this process's lock was removed while it was (`backup unlock`?): a prune may have removed what it uses - `backup verify` it", hex(&id))));
        }
        Ok(id)
    }

    /// A backup forgotten: its snapshot file removed. Its objects stay
    /// until a prune finds nothing uses them.
    pub fn forget(&mut self, id: &Id) -> Result<(), Error> {
        let path = snapshot_path(id);
        self.target.remove(&path).map_err(at(&path))
    }

    /// The snapshot whose id starts with `prefix` (hex, 4 digits at
    /// least), or "latest": the newest.
    pub fn find_snapshot(&mut self, prefix: &str) -> Result<Id, Error> {
        if prefix == "latest" {
            let (good, bad) = self.snapshots()?;
            // An unreadable backup may be the newest: `latest` would
            // quietly be an older one (code review 2, finding 4).
            if let Some((id, _)) = bad.first() {
                return Err(Error::Refused(format!("the backup {} cannot be read, and may be the newest: name the one you want by its id (`backup list`)", &hex(id)[..12])));
            }
            return good.last().map(|(id, _)| *id).ok_or_else(|| Error::Refused(String::from("there are no backups in this repository")));
        }
        if prefix.len() < 4 {
            return Err(Error::Refused(String::from("name a backup by 4 or more digits of its id (as `backup list` shows), or `latest`")));
        }
        let matches: Vec<Id> = self.snapshot_ids()?.into_iter().filter(|id| hex(id).starts_with(prefix)).collect();
        match matches[..] {
            [id] => Ok(id),
            [] => Err(Error::Refused(format!("no backup's id starts with {prefix}"))),
            _ => Err(Error::Refused(format!("more than one backup's id starts with {prefix}: give more digits"))),
        }
    }

    // ---- locks ----------------------------------------------------------------

    /// Every lock file: its name, and what it says (None: unreadable).
    pub fn locks(&mut self) -> Result<Vec<(String, Option<Lock>)>, Error> {
        let names = self.target.list(LOCKS).map_err(at(LOCKS))?;
        let mut locks = Vec::new();
        // A lock's temporary is not a lock: a lock is renamed into place
        // whole, or is not there (a temporary left by a cut-off process
        // goes in clean_temporary).
        for name in names.into_iter().filter(|name| !name.starts_with(TEMPORARY)) {
            let path = join(LOCKS, &name);
            let lock = self.target.read(&path, 4096).ok().and_then(|bytes| Lock::decode(&bytes));
            locks.push((name, lock));
        }
        Ok(locks)
    }

    /// The repository locked for `holder`. Exclusive: no other lock may
    /// be there; shared: no exclusive one. Stale locks (`Lock::stale`)
    /// are removed, and said in `notes`. A lock is written first and the
    /// others looked at after, so two processes at once never both go
    /// on. A shared lock that cannot be written (a read-only stick) is
    /// gone without: said in `notes`.
    pub fn lock(&mut self, env: &mut dyn Env, kind: LockKind, holder: Holder, notes: &mut Vec<String>) -> Result<(), Error> {
        let name = random_name(env);
        // As the lock file will say it: check_lock compares what it
        // reads back with this (code review 1, finding 17).
        let holder = Holder { machine: one_line(&holder.machine), op: one_line(&holder.op), boot: one_line(&holder.boot), ..holder };
        let lock = Lock { kind, holder, time: env.now() };
        // Written beside and renamed into place (put_durably), never in
        // place: a lock torn by a power cut could not be read, and one
        // that cannot be read is held as exclusive - every later run
        // would stop on it until `backup unlock` (found by the host
        // test a_backup_cut_off_anywhere_loses_nothing).
        if let Err(error) = put_durably(&mut self.target, env, LOCKS, &name, lock.encode().as_bytes()) {
            let _ = self.target.remove(&join(LOCKS, &name));
            let read_only = matches!(&error, Error::Target { error, .. } if error.kind == TargetErrorKind::ReadOnly);
            if kind == LockKind::Shared && read_only {
                notes.push(format!("the repository could not be locked for reading ({}): going on without", error.describe()));
                return Ok(());
            }
            return Err(error);
        }
        self.lock = Some((name.clone(), lock.clone()));
        let others = match self.locks() {
            Ok(others) => others,
            Err(error) => {
                self.unlock();
                return Err(error);
            }
        };
        for (other, said) in others {
            if other == name {
                continue;
            }
            let conflict = match &said {
                Some(found) if found.stale(&lock.holder) => {
                    let path = join(LOCKS, &other);
                    if self.target.remove(&path).is_ok() {
                        notes.push(format!("a stale lock removed: {}", found.describe(&other)));
                        continue;
                    }
                    true
                }
                Some(found) => kind == LockKind::Exclusive || found.kind == LockKind::Exclusive,
                // Unreadable: perhaps being written. Held as exclusive.
                None => true,
            };
            if conflict {
                self.unlock();
                let what = match said {
                    Some(found) => found.describe(&other),
                    None => format!("locks/{other}: a lock that cannot be read"),
                };
                return Err(Error::Locked(format!("the repository is in use: {what}. If nothing is using it (a machine that stopped), `backup unlock` removes the locks")));
            }
        }
        Ok(())
    }

    /// The lock written again with the time now, if it is older than
    /// LOCK_REFRESH_NS: a new file, then the old one removed, so there is
    /// never a moment without one.
    pub fn refresh_lock(&mut self, env: &mut dyn Env) -> Result<(), Error> {
        let now = env.now();
        let Some((name, lock)) = self.lock.clone() else { return Ok(()) };
        if now.saturating_sub(lock.time) < LOCK_REFRESH_NS && now >= lock.time {
            return Ok(());
        }
        self.check_lock()?;
        let fresh = Lock { time: now, ..lock };
        let new_name = random_name(env);
        put_durably(&mut self.target, env, LOCKS, &new_name, fresh.encode().as_bytes())?;
        self.lock = Some((new_name, fresh));
        let _ = self.target.remove(&join(LOCKS, &name));
        Ok(())
    }

    /// This process's lock is still there, as written: else someone has
    /// removed it (`backup unlock`) and another process may be at work
    /// - a prune that would delete what this run stores - so stop.
    pub fn check_lock(&mut self) -> Result<(), Error> {
        let Some((name, lock)) = &self.lock else { return Ok(()) };
        let path = join(LOCKS, name);
        match self.target.read(&path, 4096) {
            // `since` is not in the file: only what is, compared.
            Ok(bytes) if Lock::decode(&bytes).map(|read| Lock { holder: Holder { since: lock.holder.since, ..read.holder }, ..read }).as_ref() == Some(lock) => Ok(()),
            _ => {
                self.lock = None;
                Err(Error::Locked(format!("this process's lock ({path}) was removed while it worked: stopped, nothing more written")))
            }
        }
    }

    /// This process's lock removed.
    pub fn unlock(&mut self) {
        if let Some((name, _)) = self.lock.take() {
            let _ = self.target.remove(&join(LOCKS, &name));
            let _ = self.target.sync();
        }
    }

    pub fn holds_exclusive(&self) -> bool {
        matches!(&self.lock, Some((_, lock)) if lock.kind == LockKind::Exclusive)
    }

    /// Every lock removed (`backup unlock`): how many.
    pub fn remove_locks(&mut self) -> Result<usize, Error> {
        let mut removed = 0;
        // Every name in locks/, temporaries too: clean_temporary leaves
        // locks/ alone, as another process's lock may be on its way in.
        for name in self.target.list(LOCKS).map_err(at(LOCKS))? {
            let path = join(LOCKS, &name);
            self.target.remove(&path).map_err(at(&path))?;
            removed += 1;
        }
        Ok(removed)
    }

    /// Temporary files left by runs that were cut off, removed - only
    /// with the repository held alone, when nothing else can be writing
    /// them, and only one whose object (the name it was going to get) is
    /// not there: if it is, a cut rename on FAT may have left both names
    /// on one chain of clusters, and removing this one would free the
    /// object's (it is left, a few bytes lost). How many were removed.
    pub fn clean_temporary(&mut self) -> Result<usize, Error> {
        if !self.holds_exclusive() {
            return Ok(0);
        }
        let waiting: BTreeSet<String> = self.pending.iter().map(|(path, _)| path.clone()).collect();
        // Not locks/: a temporary there may be another process's lock on
        // its way into place (a reader may start at any time); those are
        // a few bytes each, removed by `backup unlock` (code review 1,
        // finding 9).
        let mut directories: Vec<String> = alloc::vec![String::new(), String::from(KEYS), String::from(SNAPSHOTS)];
        directories.extend((0..=255u8).map(|n| join(DATA, &hex(&[n]))));
        let mut removed = 0;
        for directory in directories {
            let names = match self.target.list(&directory) {
                Ok(names) => names,
                Err(error) if error.kind == TargetErrorKind::NotFound => continue,
                Err(error) => return Err(Error::target(&directory, error)),
            };
            for name in names.iter().filter(|name| name.starts_with(TEMPORARY)) {
                let path = join(&directory, name);
                let start = name[TEMPORARY.len()..].split('-').next().unwrap_or("");
                let finished = names.iter().any(|other| !other.starts_with(TEMPORARY) && !start.is_empty() && other.starts_with(start));
                if waiting.contains(&path) || finished {
                    continue;
                }
                self.target.remove(&path).map_err(at(&path))?;
                removed += 1;
            }
        }
        Ok(removed)
    }
}

impl<T: Target> Drop for Repository<T> {
    fn drop(&mut self) {
        self.unlock();
    }
}

pub(crate) fn crypto_error(error: crypto::Error) -> Error {
    match error {
        crypto::Error::Forged => Error::WrongPassword,
        crypto::Error::Parameters => Error::Damaged { what: String::from(KEYS), damage: Damage::Range },
        _ => Error::Crypto(String::from("the password's key could not be made (not enough memory for Argon2id?)")),
    }
}
