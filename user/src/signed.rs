//! Signed programs (K106), as the shell and init ask: is this program,
//! in this memory object, one a key the machine trusts signed? Only then
//! does it get its manifest's names.
//!
//! The answer is about the bytes that will run: the memory object the
//! program was read into, sealed first (so nothing - the file service
//! included - can change it after), then hashed. Never the file on the
//! disk, which could be another by the time it is started.
//!
//! Which programs are signed, and by what:
//!
//!   - `bin/NAME`: the signed list `/bin/signed` (pkg::programs), checked
//!     against the keys in `/packages/trusted` and `/packages/policy`, as
//!     packages are;
//!   - `system/...`, a package's program (J99, j99-system-1): by its
//!     package - the packages service shows only packages whose
//!     signatures it checked, read-only, and says of each file the hash
//!     it was signed with and its package's manifest (`taaj:grants`);
//!     the sealed image must have that hash - asked apart, by
//!     [`package`], whose names are never the shell's own manifests';
//!   - `home/USER/bin/NAME`, a program a user built (K106's rest,
//!     docs/design/developer-programs.md): the user's own list
//!     `home/USER/bin/signed`, checked against the one key an
//!     administrator trusts for that user, `/packages/developers/USER.pub`
//!     - asked apart, by [`developer`], and only in that user's session;
//!   - anything else (a file in the root, /tmp, /mnt, a path from here):
//!     not signed.
//!
//! A disk with no key trusted has nothing to check against: `Programs::
//! load` says so (`Trust::NoKeys`) and the caller only says it, as before
//! K106. That is no hole: whatever could write /bin could write a key
//! into /packages/trusted too. With a key, the list must be there and be
//! good: one missing, unsigned or changed leaves every /bin program
//! unsigned. A disk with a release certificate or a revoked list
//! (pkg::release) asks for trust: if no key is left of it, nothing in
//! /bin is signed - never "nothing to check".

use alloc::string::String;
use alloc::vec::Vec;

use crypto::Chosen;
use fileserver::protocol::{Kind, Status};
use pkg::active;
use pkg::developer;
use pkg::programs::{self, Verdict};
use pkg::publishers;
use pkg::release;
use pkg::signature::{Policy, PublicKey, PUBLIC, PUBLIC_HYBRID};

use crate::files::{FileError, Files};
use crate::Handle;

/// The keys trusted, and the policy in `packages/policy`, `root` "" or
/// "/" as `files` names the disk's root. A policy file that cannot be
/// read is taken as the strictest, never loosened by a failure.
///
/// The keys (pkg::release, the release key): each `.pub` file in
/// `packages/trusted` that is a public key of either kind (a development
/// build's own key), and each key a `.cert` file there carries, signed
/// by a root in `packages/roots` - less every key `packages/revoked`,
/// signed by a root, names. A root is never one of them: it certifies,
/// and signs for nothing else. A revoked list that is there and cannot
/// be read or does not check leaves no certified key. A certificate not
/// taken is said in the log, with why.
pub fn trusted(files: &Files, root: &str) -> (Vec<PublicKey>, Policy) {
    let (keys, policy, _) = trusted_and_asked(files, root, true);
    (keys, policy)
}

/// The release key's keys alone (J100's updater, `pkg system update`):
/// each key a `.cert` in `packages/trusted` carries, signed by a root in
/// `packages/roots`, less every key the revoked list names - never a
/// `.pub` there (a development build's key, or one an administrator
/// trusts for packages), never a developer's (`packages/developers`),
/// never a root. Empty on a disk with no certificate, or none left.
pub fn release_trusted(files: &Files, root: &str) -> (Vec<PublicKey>, Policy) {
    let (keys, policy, _) = trusted_and_asked(files, root, false);
    (keys, policy)
}

/// [`trusted`], and whether the disk asks for any trust at all: a key,
/// a certificate or a revoked list there. A disk that does, and of which
/// no key is left - each certificate refused, each key revoked - has
/// nothing its programs could be signed by, which is not a disk with
/// nothing to check (`Trust::NoKeys`).
fn trusted_and_asked(files: &Files, root: &str, direct_too: bool) -> (Vec<PublicKey>, Policy, bool) {
    let policy = policy(files, root);
    let directory = alloc::format!("{root}{}", active::TRUSTED);
    // The release key's alone: no direct key, so only certified ones.
    let direct = if direct_too { public_keys(files, &directory) } else { Vec::new() };
    let mut certificates: Vec<(String, Vec<u8>)> = Vec::new();
    let mut names = Vec::new();
    let _ = files.list(&directory, |name, kind, size| {
        if name.ends_with(release::CERTIFICATE_SUFFIX) {
            names.push((String::from(name), kind == Kind::File && usize::try_from(size).is_ok_and(|size| size <= release::CERTIFICATE_MAX)));
        }
    });
    names.sort();
    // Every certificate there counts, read or not: one too big, not a
    // file or not readable is one refused (no bytes: "not signed"), so
    // that a disk of broken certificates still asks for trust.
    for (name, small) in names {
        let bytes = if small { read_small(files, &alloc::format!("{directory}/{name}"), release::CERTIFICATE_MAX).unwrap_or_default() } else { Vec::new() };
        certificates.push((name, bytes));
    }
    let revoked = match read_small(files, &alloc::format!("{root}{}", release::REVOKED_LIST), release::REVOKED_MAX) {
        Ok(bytes) => Some(bytes),
        Err(_) if missing(files, &alloc::format!("{root}{}", release::REVOKED_LIST)) => None,
        // There, and not readable whole: a list that does not check.
        Err(_) => Some(Vec::new()),
    };
    if certificates.is_empty() && revoked.is_none() {
        let asked = !direct.is_empty();
        return (direct, policy, asked);
    }
    let roots = public_keys(files, &alloc::format!("{root}{}", release::ROOTS));
    let bytes: Vec<&[u8]> = certificates.iter().map(|(_, bytes)| bytes.as_slice()).collect();
    let found = release::trusted::<Chosen>(&direct, &roots, &bytes, revoked.as_deref(), policy);
    if let Some(why) = found.revoked_refused {
        crate::println!("[signed] /{}{} not taken ({why}): no certified key is trusted", root.trim_start_matches('/'), release::REVOKED_LIST);
    }
    for (at, why) in &found.refused {
        crate::println!("[signed] /{}/{} not taken: {why}", directory.trim_start_matches('/'), certificates[*at].0);
    }
    (found.keys, policy, true)
}

/// Each `.pub` file in `directory` that is a public key of either kind.
fn public_keys(files: &Files, directory: &str) -> Vec<PublicKey> {
    let mut names = Vec::new();
    let _ = files.list(directory, |name, kind, size| {
        let length = usize::try_from(size).unwrap_or(0);
        if kind == Kind::File && [PUBLIC, PUBLIC_HYBRID].contains(&length) && name.ends_with(".pub") {
            names.push(String::from(name));
        }
    });
    names.sort();
    let mut keys = Vec::new();
    for name in names {
        let mut key = Vec::new();
        if files.read(&alloc::format!("{directory}/{name}"), |bytes| key.extend_from_slice(bytes)).is_ok() {
            if let Some(key) = PublicKey::from_bytes(&key) {
                keys.push(key);
            }
        }
    }
    keys
}

/// Whether `path` is not there (and nothing else went wrong asking).
fn missing(files: &Files, path: &str) -> bool {
    matches!(files.stat(path), Err(FileError::Refused(Status::NotFound)))
}

/// The policy in `packages/policy`: the strictest if it cannot be read,
/// never loosened by a failure.
fn policy(files: &Files, root: &str) -> Policy {
    let mut text = Vec::new();
    match files.read(&alloc::format!("{root}{}", active::POLICY), |bytes| text.extend_from_slice(bytes)) {
        Ok(_) => active::policy(Some(&text)),
        Err(FileError::Refused(Status::NotFound)) => active::policy(None),
        Err(_) => Policy::RequireHybrid,
    }
}

/// A file of at most `most` bytes, whole; why not as words.
fn read_small(files: &Files, path: &str, most: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut too_long = false;
    let read = files.read(path, |piece| {
        if bytes.len() + piece.len() > most {
            too_long = true;
        } else {
            bytes.extend_from_slice(piece);
        }
    });
    match read {
        Ok(_) if too_long => Err(alloc::format!("/{path} is larger than it may be")),
        Ok(_) => Ok(bytes),
        Err(FileError::Refused(Status::NotFound)) => Err(alloc::format!("there is no /{path}")),
        Err(error) => Err(alloc::format!("/{path}: {}", error.describe())),
    }
}

/// Whose session `files` is: the home of the view the file service
/// keeps with the channel (K108: a user's session is given a view, bound
/// by the log-in), asked of the service (`Files::view_home`), so nothing
/// the session carries - an environment, a directory, a nested shell -
/// can change it. None for the whole disk (an administrator's, the
/// machine's), a service that does not tell, or no answer.
///
/// It counted the homes /home lists before (publishers-1's second
/// review): a whole disk with one user - the first, an administrator -
/// listed one home too, and was taken for that user's session.
pub fn session_user(files: &Files) -> Option<String> {
    let home = files.view_home().ok()??;
    home.strip_prefix("home/").filter(|name| developer::valid_user(name)).map(String::from)
}

/// What [`developer`] says of a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Developer {
    /// Not a program in a home's `bin`: for [`Trust::check`].
    NotHome,
    /// Signed by its user's trusted key, run in its user's session: these
    /// names, each in its user's set ([`developer_names`]: `ALLOWED`, or
    /// an administrator's from `GRANTABLE`) - the caller still cuts them
    /// to the session's.
    Signed(Vec<(&'static str, &'static str)>),
    /// In a home's `bin`, and not to be given names: why.
    Unsigned(String),
}

/// A program a user built (K106's rest): `path` from the disk's root (no
/// '/' in front, as the shell's `program_path` gives it), read into
/// `image`, `size` bytes, to run in the session of `session_user` (None:
/// no user's session - the machine's shell, init).
///
/// `home/USER/bin/NAME` is signed when, in this order: it runs in USER's
/// own session; an administrator trusts a key for USER
/// (`packages/developers/USER.pub`); the administrator's set for USER,
/// `packages/developers/USER.names`, is a set or not there; `home/USER/bin/signed` is signed by
/// that key, under the disk's policy, and is USER's; it names NAME with
/// this size and, once `image` is sealed, this SHA-256. Its names are
/// then those of its list's that are in USER's set ([`developer_names`]),
/// and the log says any cut. Anything else in
/// a home's `bin` is Unsigned, and anything not there NotHome. No key in
/// `packages/trusted` is asked: those sign for /bin and packages, never
/// for a user.
pub fn developer(files: &Files, root: &str, path: &str, image: Handle, size: u64, session_user: Option<&str>) -> Developer {
    let path = path.trim_start_matches('/');
    let Some((user, name)) = path.strip_prefix("home/").and_then(|rest| rest.split_once("/bin/")) else {
        return Developer::NotHome;
    };
    if user.contains('/') || name.contains('/') {
        return Developer::NotHome;
    }
    if !developer::valid_user(user) {
        return Developer::Unsigned(String::from("not in a user's home"));
    }
    if session_user != Some(user) {
        return Developer::Unsigned(alloc::format!("{user}'s own program, run outside {user}'s session"));
    }
    let key_path = alloc::format!("{root}{}/{user}.pub", developer::DEVELOPERS);
    let key = match read_small(files, &key_path, PUBLIC_HYBRID) {
        Ok(bytes) => match PublicKey::from_bytes(&bytes) {
            Some(key) => key,
            None => return Developer::Unsigned(alloc::format!("/{key_path} is not a public key")),
        },
        Err(_) => return Developer::Unsigned(alloc::format!("no developer key is trusted for {user}")),
    };
    let set = match developer_names(files, root, user) {
        Ok(set) => set,
        Err(why) => return Developer::Unsigned(why),
    };
    let list_path = alloc::format!("{root}home/{user}/{}", developer::LIST);
    let list = match read_small(files, &list_path, programs::LIST_MAX) {
        Ok(bytes) => match developer::open::<Chosen>(&bytes, user, &key, policy(files, root)) {
            Ok(list) => list,
            Err(why) => return Developer::Unsigned(alloc::format!("/{list_path}: {why}")),
        },
        Err(why) => return Developer::Unsigned(why),
    };
    match list.size_ok(name, size) {
        Verdict::Signed => {}
        verdict => return Developer::Unsigned(alloc::format!("{verdict}")),
    }
    if crate::memory_seal(image).is_err() {
        return Developer::Unsigned(String::from("its image could not be sealed, so it could change after the check"));
    }
    match digest(image, size) {
        Ok(digest) => match list.check(name, size, &digest) {
            Ok(uses) => {
                let (kept, dropped) = developer::cut(uses, &set);
                if !dropped.is_empty() {
                    crate::println!("[signed] {name}: not given {} - not in the names an administrator lets {user}'s programs have", dropped.join(", "));
                }
                Developer::Signed(kept)
            }
            Err(verdict) => Developer::Unsigned(alloc::format!("{verdict}")),
        },
        Err(why) => Developer::Unsigned(String::from(why)),
    }
}

/// The names `user`'s programs may be given (per-developer name sets,
/// K106's rest): the set an administrator wrote in
/// `packages/developers/USER.names` (pkg::developer::names: only names
/// from `GRANTABLE`, none that administers), or `ALLOWED` if there is no
/// such file. A file there that cannot be read or is not a set: why, and
/// the caller gives that user's programs no names - an administrator's
/// limit is never dropped by a failure.
pub fn developer_names(files: &Files, root: &str, user: &str) -> Result<Vec<&'static str>, String> {
    let path = alloc::format!("{root}{}/{user}{}", developer::DEVELOPERS, developer::NAMES_SUFFIX);
    match read_small(files, &path, developer::NAMES_MAX) {
        Ok(bytes) => developer::names(&bytes).map_err(|why| alloc::format!("/{}: {why}", path.trim_start_matches('/'))),
        Err(_) if missing(files, &path) => Ok(developer::ALLOWED.to_vec()),
        Err(why) => Err(why),
    }
}

/// The publishers taken now (publishers-1, docs/design/publishers.md),
/// as [`publishers`] read them.
#[derive(Clone, Debug, Default)]
pub struct Publishers {
    /// Each publisher whose key is taken: in the list, not expired, not
    /// revoked.
    pub taken: Vec<publishers::Publisher>,
    /// Each one in the list not taken, and why.
    pub not_taken: Vec<(publishers::Publisher, publishers::NotTaken)>,
    /// Why the list was not read, when it is there and could not be:
    /// then no publisher is taken.
    pub refused: Option<String>,
}

impl Publishers {
    /// Their keys, to check a package's signature against with the
    /// system's.
    pub fn keys(&self) -> Vec<PublicKey> {
        self.taken.iter().map(|publisher| publisher.key.clone()).collect()
    }

    /// The publisher taken whose key is `key`.
    pub fn by_key(&self, key: &PublicKey) -> Option<&publishers::Publisher> {
        self.taken.iter().find(|publisher| publisher.key == *key)
    }

    /// When the first of their keys stops being taken, if one does.
    pub fn deadline(&self) -> Option<u64> {
        self.taken.iter().filter_map(publishers::Publisher::deadline).min()
    }
}

/// Every key the system trusts for more than a publisher's apps: the
/// keys [`trusted`] gives, every root, every developer's key (K106's
/// rest) - and every `.pub` in packages/trusted even if revoked (a key
/// once the system's is never a publisher's).
pub fn system_keys(files: &Files, root: &str) -> Vec<PublicKey> {
    let (mut keys, _) = trusted(files, root);
    for directory in [active::TRUSTED, release::ROOTS, developer::DEVELOPERS] {
        keys.extend(public_keys(files, &alloc::format!("{root}{directory}")));
    }
    keys
}

/// The publishers' list `packages/publishers` read, `root` "" or "/",
/// each entry's key judged at `now` (seconds since 1970, the machine's
/// clock) by its expiry and by the root's revoked list. Never read by
/// [`trusted`] or [`release_trusted`]: a publisher's key signs
/// third-party packages and nothing else. No list: no publisher. A list
/// there that cannot be read or does not parse: none either, saying why
/// - never the entries that did read.
pub fn publishers(files: &Files, root: &str, now: u64) -> Publishers {
    let path = alloc::format!("{root}{}", publishers::LIST);
    let list = match read_small(files, &path, publishers::LIST_MAX) {
        Ok(bytes) => match publishers::List::parse::<Chosen>(&bytes) {
            Ok(list) => list,
            Err(bad) => return Publishers { refused: Some(alloc::format!("/{}: {bad}", publishers::LIST)), ..Publishers::default() },
        },
        Err(_) if missing(files, &path) => return Publishers::default(),
        Err(why) => return Publishers { refused: Some(why), ..Publishers::default() },
    };
    let policy = policy(files, root);
    let revoked_path = alloc::format!("{root}{}", release::REVOKED_LIST);
    let ids = match read_small(files, &revoked_path, release::REVOKED_MAX) {
        Ok(bytes) => release::open_revoked::<Chosen>(&bytes, &public_keys(files, &alloc::format!("{root}{}", release::ROOTS)), policy).ok(),
        Err(_) if missing(files, &revoked_path) => Some(Vec::new()),
        Err(_) => None,
    };
    let revoked = match &ids {
        Some(ids) if ids.is_empty() => publishers::Revoked::None,
        Some(ids) => publishers::Revoked::Ids(ids),
        None => publishers::Revoked::Unreadable,
    };
    // A publisher's key sharing a half with a key the system trusts for
    // more is never taken.
    let system = system_keys(files, root);
    let mut out = Publishers::default();
    for publisher in list.publishers {
        let why = if system.iter().any(|key| publishers::shares_half(key, &publisher.key)) {
            Err(publishers::NotTaken::SystemKey)
        } else {
            publisher.taken(now, &revoked)
        };
        match why {
            Ok(()) => out.taken.push(publisher),
            Err(why) => out.not_taken.push((publisher, why)),
        }
    }
    out
}

/// Whether `name` is the system's, as the disk `files` (root "" or "/")
/// shows it - a name no publisher's package may take (the design's rule
/// 5, with what the caller knows of the packages in use): why, if it is.
/// One of `pkg::publishers::RESERVED`; a shell built-in
/// (`lineedit::complete::BUILT_IN`, which the shell takes before any
/// file); a program a menu's optional entry names (gui::apps::OPTIONAL:
/// a publisher's `edit` would be listed as the system's editor);
/// anything in the root or /bin (the shell looks there first); a system
/// package installed in /bin (a record in var/packages). A name the disk
/// cannot be asked about is taken as the system's: never loosened by a
/// failure.
pub fn system_name(files: &Files, root: &str, name: &str) -> Option<String> {
    if publishers::reserved(name) {
        return Some(alloc::format!("\"{name}\" is one of the system's own names"));
    }
    if lineedit::complete::BUILT_IN.iter().any(|&(builtin, _)| builtin == name) {
        return Some(alloc::format!("\"{name}\" is a command of the shell's own"));
    }
    if gui::apps::OPTIONAL.iter().any(|&(_, text)| gui::apps::parse(text.as_bytes()).is_ok_and(|entry| entry.program == name)) {
        return Some(alloc::format!("\"{name}\" is a system program the menu lists when it is installed"));
    }
    for path in [alloc::format!("{root}{name}"), alloc::format!("{root}bin/{name}"), alloc::format!("{root}{}", pkg::system::record_path(name))] {
        match files.stat(&path) {
            Err(FileError::Refused(Status::NotFound)) => {}
            Ok(_) => return Some(alloc::format!("/{} is the system's", path.trim_start_matches('/'))),
            Err(error) => return Some(alloc::format!("/{}: {} - taken as the system's", path.trim_start_matches('/'), error.describe())),
        }
    }
    None
}

/// Whether `shown`, the name a publisher's menu entry gives, is one of
/// the system's entries' (gui::apps::BUILTIN, OPTIONAL) or programs',
/// case ignored: the menu keeps the first of two entries with one name,
/// and a publisher's "Editor" must never be the one.
fn system_entry_name(shown: &str) -> bool {
    gui::apps::BUILTIN.iter().chain(gui::apps::OPTIONAL).filter_map(|&(_, text)| gui::apps::parse(text.as_bytes()).ok()).any(|entry| {
        entry.name.trim().eq_ignore_ascii_case(shown.trim()) || entry.program.eq_ignore_ascii_case(shown.trim())
    })
}

/// The rules a publisher's package must meet (the design's rules 1 to
/// 5), but those about the other packages in use, which the caller
/// knows: its name in its publisher `publisher`'s namespace and its
/// paths in its own, files and directories only, no mode wider than
/// 0755 (`pkg::publishers::confine`); its manifest only `uses` lines,
/// each name one a package's program may have; its menu entry, `entry`
/// (the bytes of apps/NAME.entry, if it has one), starting its own
/// program under a name none of the system's entries has; its name none
/// of the system's ([`system_name`]). Why not, if not.
pub fn publisher_package(files: &Files, root: &str, index: &pkg::stream::Index, publisher: &str, entry: Option<&[u8]>) -> Result<(), String> {
    let name = index.header.name.as_str();
    publishers::confine(name, publisher, index.files.iter().map(|file| (file.kind, file.mode, file.path.as_str()))).map_err(|why| alloc::format!("{why}"))?;
    publishers::manifest_ok(&index.manifest).map_err(|why| alloc::format!("{why}"))?;
    if let Packaged::Unsigned(why) = package_names(&index.manifest) {
        return Err(why);
    }
    let entry_path = alloc::format!("apps/{name}.entry");
    if index.files.iter().any(|file| file.path == entry_path) {
        let shown = publishers::entry_ok(name, entry.unwrap_or_default()).map_err(|why| alloc::format!("{why}"))?;
        if let Some(shown) = shown.filter(|shown| system_entry_name(shown)) {
            return Err(alloc::format!("its menu entry's name \"{shown}\" is one of the system's entries'"));
        }
    }
    match system_name(files, root, name) {
        Some(why) => Err(alloc::format!("{why}: no publisher's package may take it")),
        None => Ok(()),
    }
}

/// The names a publisher's program is given by a starter whose files
/// are `files` (publishers-1): all of `uses` in a user's own session
/// ([`session_user`]: the view of one home, the rest read-only); outside
/// one - an administrator's or the machine's shell, whose `files` is
/// the whole disk to write - only pkg::publishers::OUTSIDE_USER's, none
/// that reaches the disk or starts programs. Whoever starts a program
/// from /system calls this on what [`package`] says is `Published`.
///
/// `door`: the starter gives `windows` through a door of the program's
/// own, marked a third party's (init's shell, gui::protocol::
/// PERMIT_THIRD_PARTY): its windows may not be the input method, which
/// sees and types the keys of whatever window has the focus - an
/// administrator's terminal too. Outside a user's session `windows` is
/// kept only then (publishers-1's third review).
pub fn published_names<'a>(files: &Files, uses: &[(&'a str, &'a str)], door: bool) -> Vec<(&'a str, &'a str)> {
    if session_user(files).is_some() {
        uses.to_vec()
    } else {
        let mut given = publishers::outside_user(uses);
        if door && uses.contains(&("windows", "windows")) {
            given.push(("windows", "windows"));
        }
        given
    }
}

/// What [`package`] says of a program.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Packaged {
    /// Not a file in /system: for [`developer`] and [`Trust::check`].
    NotPackage,
    /// The bytes its package signed: these names, from its package's
    /// manifest, each one a package's program may have
    /// (`pkg::packaged::ALLOWED`), with "swap" unless the manifest says
    /// `swap no` - the caller still cuts them to the session's.
    Signed(Vec<(&'static str, &'static str)>),
    /// In /system, and not to be given names: why.
    Unsigned(String),
    /// A publisher's package's program (publishers-1): these names, as
    /// `Signed`'s - and the starter cuts them first by its session
    /// ([`published_names`]). The publisher's name.
    Published(Vec<(&'static str, &'static str)>, String),
}

/// A program a package carries (J99): `path` from the root (with or
/// without the '/' in front: the shell's `program_path` gives it
/// without, libc's `start` too), read into `image`,
/// `size` bytes - the file's size, asked after the image was read.
///
/// Signed when, in this order: /system says the file's GRANTS (its
/// signed SHA-256 and its package's manifest, in one answer, so the two
/// are of one set of packages); the image, sealed here so nothing can
/// change it after, hashes to that SHA-256 over `size` bytes; and the
/// manifest reads, asking only for names a package's program may have.
/// Anything else in /system is Unsigned, with why, and gets no names:
/// never the shell's built-in manifest of a program of the same name -
/// a package's `greet` is not the system's `greet`.
///
/// Asked whether or not a key is trusted: /system shows only packages a
/// trusted key signed, so with none there is nothing there to start.
pub fn package(files: &Files, path: &str, image: Handle, size: u64) -> Packaged {
    package_with(grants_of(files, path), image, size)
}

/// What /system says of the program at `path` (as [`package`] takes
/// it): None if it is not in /system; else its GRANTS - the SHA-256 its
/// package signed and its package's manifest - or why it is to be
/// Unsigned. Read once for a start: libc's `posix_spawn` asks it before
/// the image (spawn-fast-1), to look for an image already checked
/// against that very SHA-256 (`taaj::images::Images::signed_lookup`).
pub fn grants_of(files: &Files, path: &str) -> Option<Result<([u8; 32], String), String>> {
    let path = path.trim_start_matches('/');
    if !pkg::packaged::in_system(path) {
        return None;
    }
    // Asked from the root ('/' put back): `files` may be a view moved to
    // another directory - libc's posix_spawn with addchdir, or a C
    // program's own current directory (j99-system-2) - where "system/..."
    // would name some other file. The shell's view is at the root.
    let value = match files.read_attribute(&alloc::format!("/{path}"), pkg::packaged::GRANTS) {
        Ok((_, value)) => value,
        Err(FileError::Refused(Status::NoAttribute)) => {
            return Some(Err(String::from("/system does not say what its package grants it (its manifest may be too long)")))
        }
        Err(error) => return Some(Err(alloc::format!("/system does not say what its package grants it: {}", error.describe()))),
    };
    Some(match pkg::packaged::grants(&value) {
        Some((signed, text)) => Ok((signed, String::from(text))),
        None => Err(String::from("/system's word on what its package grants it is not readable")),
    })
}

/// [`package`], with /system's word already asked ([`grants_of`]): the
/// image sealed, hashed and compared with the signed SHA-256, then the
/// manifest read.
pub fn package_with(grants: Option<Result<([u8; 32], String), String>>, image: Handle, size: u64) -> Packaged {
    let (signed, text) = match grants {
        None => return Packaged::NotPackage,
        Some(Err(why)) => return Packaged::Unsigned(why),
        Some(Ok(grants)) => grants,
    };
    if crate::memory_seal(image).is_err() {
        return Packaged::Unsigned(String::from("its image could not be sealed, so it could change after the check"));
    }
    match digest(image, size) {
        Ok(digest) if digest == signed => {}
        Ok(_) => return Packaged::Unsigned(String::from("its bytes are not the ones its package signed")),
        Err(why) => return Packaged::Unsigned(String::from(why)),
    }
    package_names(&text)
}

/// The names a package's program gets from its package's manifest
/// `text`, once its image is known to be the bytes the package signed:
/// by [`package_with`]'s hash, or because it is an object kept sealed
/// after that hash found it so, under the SHA-256 /system says now
/// (spawn-fast-1, `taaj::images::Images::signed_lookup`).
pub fn package_names(text: &str) -> Packaged {
    // A publisher's package (publishers-1): /system's GRANTS carries its
    // publisher's mark first, a line no manifest has.
    if let Some((publisher, manifest)) = publishers::published_by(text) {
        return match package_names(manifest) {
            Packaged::Signed(uses) if publishers::manifest_ok(manifest).is_ok() => Packaged::Published(uses, String::from(publisher)),
            Packaged::Signed(_) => Packaged::Unsigned(String::from("its publisher's manifest says more than uses lines")),
            // Marked twice, or anything else: never a publisher's under
            // a name it did not come with.
            Packaged::Published(..) => Packaged::Unsigned(String::from("its publisher's mark is there twice")),
            other => other,
        };
    }
    let names = match servicefile::manifest(text) {
        Ok(names) => names,
        Err(error) => return Packaged::Unsigned(alloc::format!("its package's manifest, line {}: {}", error.line, error.what)),
    };
    match pkg::packaged::uses(&names) {
        Ok(mut uses) => {
            if !uses.is_empty() && servicefile::swaps(text) && !uses.contains(&servicefile::SWAP_NAME) {
                uses.push(servicefile::SWAP_NAME);
            }
            Packaged::Signed(uses)
        }
        Err(name) => Packaged::Unsigned(alloc::format!("the manifest of its package asks for \"{name}\", which no program from a package is given")),
    }
}

/// A number that changes whenever anything `Trust::load` reads changes:
/// /bin/signed, the policy file, the revoked list, and each file in the
/// trusted directory and in the roots' (its name, size and change stamp
/// - a key or certificate added, removed or replaced).
/// A TaajFS stamp is the commit's generation, so it only grows, and a
/// file replaced under the same name has a new one. None when that
/// cannot be told - a file with no stamp (a store that keeps none), or a
/// request refused for a reason other than its absence: then the caller
/// loads again every time, never keeping an answer it cannot vouch for.
/// Taken before `load`, so a change between the two shows next time.
pub fn fingerprint(files: &Files, root: &str) -> Option<u64> {
    // FNV-1a, 64-bit: a change detector, not a defence - whoever can
    // change these files can change what they say, which `load` checks.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |bytes: &[u8]| {
        for &byte in bytes {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for path in [alloc::format!("{root}{}", programs::LIST), alloc::format!("{root}{}", active::POLICY), alloc::format!("{root}{}", release::REVOKED_LIST)] {
        match files.stat_stamped(&path) {
            Ok((_, _, 0)) => return None,
            Ok((_, size, stamp)) => {
                mix(&[1]);
                mix(&size.to_le_bytes());
                mix(&stamp.to_le_bytes());
            }
            Err(FileError::Refused(Status::NotFound)) => mix(&[0]),
            Err(_) => return None,
        }
    }
    // The trusted keys and certificates, then the roots (pkg::release).
    for directory in [alloc::format!("{root}{}", active::TRUSTED), alloc::format!("{root}{}", release::ROOTS)] {
        let mut names = Vec::new();
        match files.list(&directory, |name, _, _| names.push(String::from(name))) {
            Ok(_) => {}
            Err(FileError::Refused(Status::NotFound)) => {
                mix(&[2]);
                continue;
            }
            Err(_) => return None,
        }
        mix(&[3]);
        names.sort();
        for name in names {
            let (_, size, stamp) = files.stat_stamped(&alloc::format!("{directory}/{name}")).ok()?;
            if stamp == 0 {
                return None;
            }
            mix(name.as_bytes());
            mix(&[0]);
            mix(&size.to_le_bytes());
            mix(&stamp.to_le_bytes());
        }
    }
    Some(hash)
}

/// What the machine checks programs against.
pub enum Trust {
    /// No key is trusted: nothing can be checked.
    NoKeys,
    /// Keys are trusted, and the signed list is good.
    Listed(programs::Programs),
    /// Keys are trusted and the list is missing or not good: why. No
    /// /bin program is signed.
    NoList(String),
}

/// A program's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// Signed: by the list, or by its package (/system).
    Signed,
    /// Not signed, and why.
    Unsigned(String),
    /// No key is trusted: not checked.
    NotChecked,
}

impl Trust {
    /// Loaded from the disk `files` names, `root` "" or "/".
    pub fn load(files: &Files, root: &str) -> Trust {
        let (keys, policy, asked) = trusted_and_asked(files, root, true);
        if keys.is_empty() {
            // Certificates or a revoked list there, and no key left (the
            // release key revoked, say): nothing in /bin is signed. Never
            // NoKeys, which would check nothing at all.
            return if asked { Trust::NoList(String::from("no key is trusted: each certificate was refused or revoked")) } else { Trust::NoKeys };
        }
        let path = alloc::format!("{root}{}", programs::LIST);
        let mut bytes = Vec::new();
        let mut too_long = false;
        let read = files.read(&path, |piece| {
            if bytes.len() + piece.len() > programs::LIST_MAX {
                too_long = true;
            } else {
                bytes.extend_from_slice(piece);
            }
        });
        match read {
            Ok(_) if too_long => Trust::NoList(String::from("/bin/signed is larger than a list of programs may be")),
            Ok(_) => match programs::open::<Chosen>(&bytes, &keys, policy) {
                Ok(list) => Trust::Listed(list),
                Err(why) => Trust::NoList(alloc::format!("/bin/signed: {why}")),
            },
            Err(FileError::Refused(Status::NotFound)) => Trust::NoList(String::from("there is no /bin/signed")),
            Err(error) => Trust::NoList(alloc::format!("/bin/signed: {}", error.describe())),
        }
    }

    /// The program read from `path` (from the disk's root, no '/' in
    /// front, as the shell's `program_path` gives it) into `image`, a
    /// memory object of `size` bytes. `image` is sealed here, if it is
    /// not yet: a program that cannot be sealed is not signed - its
    /// bytes could change after the check.
    pub fn check(&self, path: &str, image: Handle, size: u64) -> Answer {
        let path = path.trim_start_matches('/');
        if matches!(self, Trust::NoKeys) {
            return Answer::NotChecked;
        }
        // A package's program is checked by `package`, which the shell
        // asks first; asked here, it is signed only in that its package
        // is (the packages service checked it) - its names never come
        // from here.
        if path.starts_with("system/") {
            return Answer::Signed;
        }
        let Some(name) = path.strip_prefix("bin/").filter(|name| !name.contains('/')) else {
            return Answer::Unsigned(String::from("only programs in /bin and /system are signed"));
        };
        let list = match self {
            Trust::Listed(list) => list,
            Trust::NoList(why) => return Answer::Unsigned(why.clone()),
            Trust::NoKeys => return Answer::NotChecked,
        };
        // The size first: a program of another size is not hashed.
        match list.size_ok(name, size) {
            Verdict::Signed => {}
            verdict => return Answer::Unsigned(alloc::format!("{verdict}")),
        }
        if crate::memory_seal(image).is_err() {
            return Answer::Unsigned(String::from("its image could not be sealed, so it could change after the check"));
        }
        match digest(image, size) {
            Ok(digest) => match list.check(name, size, &digest) {
                Verdict::Signed => Answer::Signed,
                verdict => Answer::Unsigned(alloc::format!("{verdict}")),
            },
            Err(why) => Answer::Unsigned(String::from(why)),
        }
    }
}

/// The SHA-256 of the first `size` bytes of the sealed object `image`.
fn digest(image: Handle, size: u64) -> Result<[u8; 32], &'static str> {
    let length = usize::try_from(size).map_err(|_| "too big to check")?;
    if crate::memory_size(image).map_or(true, |have| have < size) {
        return Err("its image is smaller than the program");
    }
    let at = crate::memory_map(image, false).map_err(|_| "its image could not be mapped to be checked")?;
    // SAFETY: a read-only mapping of at least `size` bytes (checked
    // above), of a sealed object nobody can write, unmapped below and
    // not used after.
    let bytes = unsafe { core::slice::from_raw_parts(at, length) };
    let digest = crypto::sha2::sha256(bytes);
    let _ = crate::memory_unmap(at);
    Ok(digest)
}
