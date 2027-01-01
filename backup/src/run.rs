//! A backup run: a source's tree walked, each file cut into chunks and
//! stored, each directory a tree, and last the snapshot that names them
//! (the commit point, `Repository::save_snapshot`).
//!
//! Nothing is missed silently. A file that cannot be read, a directory
//! that cannot be listed, a file that kept changing while it was read:
//! each is a problem, written into the backup and counted in the report,
//! and the program's exit status says the backup is not complete. What
//! is excluded - by a pattern, by default, or because it is another file
//! service or the repository itself - is written into the backup too.
//!
//! Reading the live tree (a user's backup, or a volume that keeps no
//! snapshots), each file is looked at before and after it is read: if
//! its size, times or number changed, it is read again, up to three
//! times; then the last copy is kept, marked torn.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::chunker::Chunker;
use crate::format::{self, Attribute, Content, Counts, Entry, Id, Kind, Problem, Snapshot, Tree, What};
use crate::glob::{Pattern, CACHEDIR_SIGNATURE, CACHEDIR_TAG, CACHE_NAME};
use crate::repo::Repository;
use crate::{join, Env, Error, Meta, Source, SourceKind, Target};

/// How deep a tree may go (a path of 256 names is far past what the
/// file protocol's paths hold).
pub const DEPTH_MAX: usize = 64;

/// The most attributes an entry holds (the format's count is a u16).
pub const ATTRIBUTES_MAX: usize = 4096;
/// How many times a file that changes while it is read is read.
pub const READS_MAX: usize = 3;

pub struct Options {
    /// The source's directory to back up, as the source names it (for an
    /// administrator's run, inside the clone).
    pub root: String,
    /// What the backup says it is of ("/home/ann").
    pub shown: String,
    pub patterns: Vec<Pattern>,
    /// `.cache` and CACHEDIR.TAG directories left out.
    pub default_excludes: bool,
    /// Paths from the root (names joined by "/", no leading "/") left
    /// out whatever the patterns say - other file services' mounts, the
    /// repository - each with why, for the record.
    pub skip: Vec<(String, String)>,
    /// Read from a TaajFS snapshot.
    pub consistent: bool,
    /// Compare against this backup: files unchanged since (size, times,
    /// number - all known) are not read again.
    pub parent: Option<Id>,
    pub machine: String,
    pub user: String,
}

/// What a run did.
#[derive(Debug, Default)]
pub struct Report {
    pub snapshot: Id,
    pub counts: Counts,
    /// Files and directories that could not be backed up.
    pub failed: Vec<Problem>,
    /// Files kept as they were at the last of three reads, changing.
    pub torn: Vec<Problem>,
    /// Sockets and the like: nothing to keep.
    pub skipped: Vec<Problem>,
    /// Files not read because the parent backup had them unchanged.
    pub unchanged: u64,
    /// The directories left out as caches by default (`.cache`, or a
    /// CACHEDIR.TAG in them), each by its path from the source: kept in
    /// the snapshot's excluded list (the first EXCLUDED_NAMED), so that
    /// what was not backed up is never a surprise.
    pub caches: Vec<String>,
}

/// How many cache directories a snapshot names one by one.
pub const EXCLUDED_NAMED: usize = 1000;

/// What the walk says as it goes: the path of each file, and the
/// counts so far.
pub struct Progress<'a> {
    pub path: &'a str,
    pub counts: &'a Counts,
}

enum Fail {
    /// The repository failed: the run stops.
    Repository(Error),
    /// This entry could not be backed up: a problem, and on.
    Source(String),
}

impl From<Error> for Fail {
    fn from(error: Error) -> Fail {
        Fail::Repository(error)
    }
}

struct Walk<'a, T: Target, S: Source> {
    repo: &'a mut Repository<T>,
    env: &'a mut dyn Env,
    source: &'a mut S,
    options: &'a Options,
    gear: [u64; 256],
    counts: Counts,
    report: Report,
    progress: &'a mut dyn FnMut(&Progress),
    /// The link groups seen: a file's number, to the group written.
    groups: BTreeMap<u64, u64>,
}

impl<T: Target, S: Source> Drop for Walk<'_, T, S> {
    fn drop(&mut self) {
        crypto::ct::wipe_words(&mut self.gear);
    }
}

/// A backup of `options.root`. The repository must be locked
/// exclusively by the caller.
pub fn run<T: Target, S: Source>(repo: &mut Repository<T>, env: &mut dyn Env, source: &mut S, options: &Options, progress: &mut dyn FnMut(&Progress)) -> Result<Report, Error> {
    let started = env.now();
    let gear = repo.keys().gear;
    let before = (repo.new_bytes, repo.new_objects);
    let root_meta = source.meta(&options.root).map_err(|said| Error::Refused(format!("{}: {said}", options.shown)))?;
    if root_meta.kind != SourceKind::Directory {
        return Err(Error::Refused(format!("{}: not a directory", options.shown)));
    }
    let parent_tree = match options.parent {
        Some(id) => repo.load_snapshot(&id).ok().and_then(|parent| repo.load_tree(&parent.tree).ok()),
        None => None,
    };
    let mut walk = Walk { repo, env, source, options, gear, counts: Counts::default(), report: Report::default(), progress, groups: BTreeMap::new() };
    let root = options.root.clone();
    let tree = match walk.directory(&root, &mut Vec::new(), parent_tree.as_ref()) {
        Ok(tree) => tree,
        Err(Fail::Repository(error)) => {
            walk.repo.drop_pending();
            return Err(error);
        }
        Err(Fail::Source(said)) => {
            walk.repo.drop_pending();
            return Err(Error::Refused(format!("{}: {said}", options.shown)));
        }
    };
    let mut counts = core::mem::take(&mut walk.counts);
    let mut report = core::mem::take(&mut walk.report);
    drop(walk);
    let mut problems: Vec<Problem> = report.failed.iter().chain(&report.torn).chain(&report.skipped).cloned().collect();
    if problems.len() > format::PROBLEMS_KEPT {
        let more = problems.len() - (format::PROBLEMS_KEPT - 1);
        problems.truncate(format::PROBLEMS_KEPT - 1);
        problems.push(Problem { path: String::new(), what: format!("and {more} more problems") });
    }
    let mut excluded: Vec<String> = options.patterns.iter().map(|p| p.text.clone()).collect();
    if options.default_excludes {
        excluded.push(format!("{CACHE_NAME} (by default)"));
        excluded.push(format!("directories with a {CACHEDIR_TAG} (by default)"));
    }
    for (path, why) in &options.skip {
        excluded.push(format!("/{path} ({why})"));
    }
    for path in report.caches.iter().take(EXCLUDED_NAMED) {
        excluded.push(format!("/{path} (a cache, by default)"));
    }
    if report.caches.len() > EXCLUDED_NAMED {
        excluded.push(format!("and {} more caches", report.caches.len() - EXCLUDED_NAMED));
    }
    // The format counts them in a u16 (code review 1, finding 12).
    excluded.truncate(u16::MAX as usize);
    let mut snapshot = Snapshot {
        started,
        finished: 0,
        tree: tree,
        source: options.shown.clone(),
        machine: options.machine.clone(),
        user: options.user.clone(),
        consistent: options.consistent,
        counts: Counts::default(),
        problems,
        excluded,
        parent: options.parent,
    };
    // The snapshot's own bytes are counted in the next; what its objects
    // took is known once they are flushed (they are, first thing in
    // save_snapshot, and nothing more is stored after).
    counts.new_bytes = repo.new_bytes - before.0;
    counts.new_objects = repo.new_objects - before.1;
    snapshot.counts = counts.clone();
    snapshot.finished = env.now();
    let id = match repo.save_snapshot(env, &snapshot) {
        Ok(id) => id,
        Err(error) => {
            repo.drop_pending();
            return Err(error);
        }
    };
    report.snapshot = id;
    report.counts = counts;
    Ok(report)
}

fn same(a: &Meta, b: &Meta) -> bool {
    a.size == b.size && a.modified == b.modified && a.changed == b.changed && a.file == b.file && a.kind == b.kind
}

impl<T: Target, S: Source> Walk<'_, T, S> {
    fn problem(list: &mut Vec<Problem>, path: &str, what: String) {
        list.push(Problem { path: String::from(path), what });
    }

    /// The path from the root, as patterns and the skip list see it.
    fn relative(names: &[String]) -> String {
        names.join("/")
    }

    /// Whether the directory is a cache (its CACHEDIR.TAG says so).
    fn tagged_cache(&mut self, path: &str, names: &[String]) -> bool {
        if !names.iter().any(|n| n == CACHEDIR_TAG) {
            return false;
        }
        let mut head = Vec::new();
        let tag = join(path, CACHEDIR_TAG);
        let _ = self.source.read(&tag, &mut |piece| {
            if head.len() < CACHEDIR_SIGNATURE.len() {
                head.extend_from_slice(&piece[..piece.len().min(CACHEDIR_SIGNATURE.len() - head.len())]);
            }
        });
        head == CACHEDIR_SIGNATURE
    }

    /// A directory's tree, stored: its id.
    fn directory(&mut self, path: &str, names_here: &mut Vec<String>, parent: Option<&Tree>) -> Result<Id, Fail> {
        if names_here.len() > DEPTH_MAX {
            return Err(Fail::Source(format!("deeper than {DEPTH_MAX} directories")));
        }
        let mut names = self.source.list(path).map_err(Fail::Source)?;
        names.sort_unstable_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
        names.dedup();
        let mut tree = Tree::default();
        for name in names {
            let here = join(path, &name);
            if !format::valid_name(&name) {
                Self::problem(&mut self.report.failed, &here, String::from("failed: a name no backup can hold"));
                continue;
            }
            names_here.push(name.clone());
            let result = self.entry(&here, names_here, &name, parent);
            names_here.pop();
            match result {
                Ok(Some(entry)) => tree.entries.push(entry),
                Ok(None) => {}
                Err(Fail::Source(said)) => Self::problem(&mut self.report.failed, &here, format!("failed: {said}")),
                Err(Fail::Repository(error)) => return Err(Fail::Repository(error)),
            }
        }
        let plain = format::encode_tree(&tree);
        if plain.len() > format::PLAIN_MAX {
            return Err(Fail::Source(String::from("a directory with too many entries for one tree (16 MiB)")));
        }
        self.counts.directories += 1;
        Ok(self.repo.store(self.env, Kind::Tree, &plain)?)
    }

    /// One entry of a directory, or None if it is left out.
    fn entry(&mut self, path: &str, names: &mut Vec<String>, name: &str, parent: Option<&Tree>) -> Result<Option<Entry>, Fail> {
        let relative = Self::relative(names);
        if let Some((_, _)) = self.options.skip.iter().find(|(skip, _)| *skip == relative) {
            return Ok(None);
        }
        let borrowed: Vec<&str> = names.iter().map(String::as_str).collect();
        if self.options.patterns.iter().any(|pattern| pattern.matches(&borrowed)) {
            return Ok(None);
        }
        let meta = self.source.meta(path).map_err(Fail::Source)?;
        // The parent's entries are in byte order: found by halves, not
        // one by one (code review 1, finding 14).
        let old = parent.and_then(|tree| tree.entries.binary_search_by(|e| e.name.as_bytes().cmp(name.as_bytes())).ok().map(|i| &tree.entries[i]));
        let what = match meta.kind {
            SourceKind::Directory => {
                // Never the source's top: `entry` is only ever asked of
                // what is inside it (the top is `directory`'s), so a
                // backup of ~/.cache itself holds it.
                if self.options.default_excludes && name == CACHE_NAME {
                    self.report.caches.push(relative);
                    return Ok(None);
                }
                if self.options.default_excludes {
                    // Listed twice (here and in `directory`): only for
                    // directories that hold a CACHEDIR.TAG, which is rare.
                    let inside = self.source.list(path).unwrap_or_default();
                    if self.tagged_cache(path, &inside) {
                        self.report.caches.push(relative);
                        return Ok(None);
                    }
                }
                let old_tree = match old.map(|e| &e.what) {
                    Some(What::Directory { tree }) => self.repo.load_tree(tree).ok(),
                    _ => None,
                };
                What::Directory { tree: self.directory(path, names, old_tree.as_ref())? }
            }
            SourceKind::Symlink => {
                let target = self.source.read_link(path).map_err(Fail::Source)?;
                if target.is_empty() || target.len() > format::LINK_TARGET_MAX || target.contains('\0') {
                    return Err(Fail::Source(String::from("a symbolic link whose target no backup can hold")));
                }
                self.counts.links += 1;
                What::Symlink { target }
            }
            SourceKind::File => return self.file(path, meta, name, old).map(Some),
            SourceKind::Other => {
                Self::problem(&mut self.report.skipped, path, String::from("skipped: a socket or a device, with nothing in it to keep"));
                return Ok(None);
            }
        };
        // A link's own attributes are not asked: the request follows it
        // (to its target, or to nothing - the first boot test's
        // "attributes could not be read" on every link), and a restore
        // never sets anything on a link.
        let attributes = if matches!(what, What::Symlink { .. }) { Vec::new() } else { self.attributes(path) };
        Ok(Some(Entry {
            name: String::from(name),
            mode: meta.mode & 0o7777,
            owner: meta.owner,
            group: meta.group,
            modified: meta.modified,
            changed: meta.changed,
            file: meta.file,
            torn: false,
            link_group: None,
            attributes,
            what,
        }))
    }

    fn attributes(&mut self, path: &str) -> Vec<Attribute> {
        match self.source.attributes(path) {
            Ok(list) => {
                // What a backup cannot hold is said, never dropped in
                // silence (code review 1, findings 12 and 13).
                let mut kept = Vec::new();
                for a in list {
                    if a.name.is_empty() || a.name.len() > format::NAME_MAX || a.name.contains('\0') || a.value.len() > format::ATTRIBUTE_MAX || kept.len() >= ATTRIBUTES_MAX {
                        Self::problem(&mut self.report.failed, path, format!("failed: its attribute {:?} is more than a backup holds (names of 1 to 255 bytes, values to 64 KiB, {ATTRIBUTES_MAX} of them); its bytes are kept", a.name));
                    } else {
                        kept.push(a);
                    }
                }
                kept
            }
            Err(said) => {
                Self::problem(&mut self.report.failed, path, format!("failed: its attributes could not be read ({said}); its bytes are kept"));
                Vec::new()
            }
        }
    }

    /// A file's entry: read and stored, or its content taken from the
    /// parent backup if it has not changed since.
    fn file(&mut self, path: &str, mut meta: Meta, name: &str, old: Option<&Entry>) -> Result<Entry, Fail> {
        let attributes = self.attributes(path);
        let mut reused = None;
        if let Some(Entry { what: What::File { size, content }, modified, changed, file, torn: false, .. }) = old {
            if *size == meta.size && *modified == meta.modified && *changed == meta.changed && *file == meta.file && meta.modified != 0 && meta.changed != 0 && self.all_there(content)? {
                reused = Some(content.clone());
            }
        }
        let (content, size, torn) = match reused {
            Some(content) => {
                self.report.unchanged += 1;
                (content, meta.size, false)
            }
            None => {
                let mut attempt = 0;
                loop {
                    attempt += 1;
                    let (ids, size) = self.read_chunks(path)?;
                    let after = self.source.meta(path).map_err(Fail::Source)?;
                    let steady = same(&meta, &after) && size == after.size;
                    meta = after;
                    if steady || attempt == READS_MAX {
                        if !steady {
                            Self::problem(&mut self.report.torn, path, String::from("changed during the backup: kept as the last of three reads found it, perhaps torn"));
                        }
                        break (self.content(ids)?, size, !steady);
                    }
                }
            }
        };
        let link_group = if meta.links > 1 && meta.file != 0 {
            let next = self.groups.len() as u64 + 1;
            Some(*self.groups.entry(meta.file).or_insert(next))
        } else {
            None
        };
        self.counts.files += 1;
        self.counts.bytes += size;
        (self.progress)(&Progress { path, counts: &self.counts });
        self.repo.refresh_lock(self.env)?;
        Ok(Entry {
            name: String::from(name),
            mode: meta.mode & 0o7777,
            owner: meta.owner,
            group: meta.group,
            modified: meta.modified,
            changed: meta.changed,
            file: meta.file,
            torn,
            link_group,
            attributes,
            what: What::File { size, content },
        })
    }

    /// Whether every object a file's content names is in the repository.
    fn all_there(&mut self, content: &Content) -> Result<bool, Fail> {
        match content {
            Content::Direct(ids) => {
                for id in ids {
                    if !self.repo.has(id)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Content::Lists(lists) => {
                for list in lists {
                    if !self.repo.has(list)? {
                        return Ok(false);
                    }
                    let Ok(ids) = self.repo.load_list(list) else { return Ok(false) };
                    for id in &ids {
                        if !self.repo.has(id)? {
                            return Ok(false);
                        }
                    }
                }
                Ok(true)
            }
        }
    }

    /// The file read once: its chunks stored, their ids, and how many
    /// bytes it had.
    fn read_chunks(&mut self, path: &str) -> Result<(Vec<Id>, u64), Fail> {
        let mut chunker = Chunker::new(&self.gear, self.repo.config.chunk_min, self.repo.config.mask_bits, self.repo.config.chunk_max);
        let mut ids: Vec<Id> = Vec::new();
        let mut failed: Option<Error> = None;
        let repo = &mut *self.repo;
        let env = &mut *self.env;
        let mut store = |chunk: &[u8]| -> Result<(), Error> {
            ids.push(repo.store(env, Kind::Chunk, chunk)?);
            Ok(())
        };
        let read = self.source.read(path, &mut |piece| {
            if failed.is_none() {
                if let Err(error) = chunker.feed(piece, &mut store) {
                    failed = Some(error);
                }
            }
        });
        if failed.is_none() {
            if let Err(error) = chunker.finish(&mut store) {
                failed = Some(error);
            }
        }
        if let Some(error) = failed {
            return Err(Fail::Repository(error));
        }
        let size = read.map_err(Fail::Source)?;
        Ok((ids, size))
    }

    /// The content of a file with these chunks: the ids themselves, or
    /// lists of them for a file of more than DIRECT_IDS_MAX chunks.
    fn content(&mut self, ids: Vec<Id>) -> Result<Content, Fail> {
        if ids.len() <= format::DIRECT_IDS_MAX {
            return Ok(Content::Direct(ids));
        }
        let mut lists = Vec::new();
        for piece in ids.chunks(format::LIST_IDS_MAX) {
            lists.push(self.repo.store(self.env, Kind::List, &format::encode_list(piece))?);
        }
        Ok(Content::Lists(lists))
    }
}
