//! Restore: a backup (or one file or folder of it) written into a
//! directory, through a sink that cannot leave it; and over the
//! original, keeping what was there.
//!
//! A repository may be damaged, or made by someone who wants to hurt the
//! machine that restores it (design, "Restore"). So:
//! - every object is checked (its MAC, its id) before a byte of it is
//!   used, and every name is one name (format::valid_name) - paths are
//!   only ever the restore's directory and checked names;
//! - files are made where nothing is (the sink's `create`), never opened
//!   through something there;
//! - symbolic links are made last, after every file and directory, so
//!   no write goes through one the restore made; no mode, owner, time or
//!   attribute is set on a link (set by path, it would land on what the
//!   link names: design review, finding 16);
//! - a file's size is not trusted: what is written is its chunks, and if
//!   they do not add up to the size, the file is reported damaged;
//! - trees are walked at most DEPTH_MAX deep, and at most the entries
//!   the snapshot says it has (and a margin): a tree shared under many
//!   names cannot make a restore run for ever (finding 17);
//! - a hard link is made only to a file already restored with the same
//!   content; otherwise the bytes are written again (finding 12).

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::format::{self, Content, Entry, Id, Kind, Snapshot, Tree, What};
use crate::repo::Repository;
use crate::{join, Env, Error, Sink, Target};

/// How deep a restore goes: TaajFS's deepest path (64 names).
pub const DEPTH_MAX: usize = 64;
/// Entries a walk may visit past what the snapshot counts.
const ENTRY_MARGIN: u64 = 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub path: String,
    pub what: String,
}

#[derive(Debug, Default)]
pub struct Report {
    pub files: u64,
    pub directories: u64,
    pub links: u64,
    pub bytes: u64,
    /// Everything not restored exactly as it was backed up: the first
    /// FAILURES_KEPT.
    pub failures: Vec<Failure>,
    /// And how many more.
    pub failures_more: u64,
}

pub struct Options {
    /// Set owners and groups (the administrator's restore).
    pub owners: bool,
}

/// What a walk visits, at most: the snapshot's own count of its files,
/// directories and links, and a margin.
pub fn budget(snapshot: &Snapshot) -> u64 {
    let c = &snapshot.counts;
    c.files.saturating_add(c.directories).saturating_add(c.links).saturating_add(ENTRY_MARGIN)
}

/// What `path` (names from the backup's top, "" for all of it) names in
/// the backup: None for the top itself (its tree), or the entry.
pub fn find<T: Target>(repo: &mut Repository<T>, root: &Id, path: &str) -> Result<(Option<Entry>, Option<Id>), Error> {
    let names: Vec<&str> = path.split('/').filter(|n| !n.is_empty()).collect();
    let mut tree_id = *root;
    let mut found: Option<Entry> = None;
    for (i, name) in names.iter().enumerate() {
        let tree = repo.load_tree(&tree_id)?;
        let Some(entry) = tree.entries.into_iter().find(|e| e.name == *name) else {
            return Err(Error::Refused(format!("{path}: not in this backup")));
        };
        match &entry.what {
            What::Directory { tree } => tree_id = *tree,
            _ if i + 1 < names.len() => return Err(Error::Refused(format!("{path}: {name} is not a directory in this backup"))),
            _ => {}
        }
        found = Some(entry);
    }
    let tree = match &found {
        None => Some(tree_id),
        Some(Entry { what: What::Directory { tree }, .. }) => Some(*tree),
        Some(_) => None,
    };
    Ok((found, tree))
}

/// The most chunk ids `chunk_ids` gathers (32 MiB of them: a file of
/// about a TiB at the chunker's sizes). Restore and verify never gather
/// them: `each_chunk` holds one list at a time.
pub const CHUNK_IDS_MAX: usize = 1 << 20;

/// A file's chunk ids, in order, its lists opened - at most
/// CHUNK_IDS_MAX (a hostile backup's lists, each naming the same
/// 131,072, would otherwise ask for terabytes: code review 1, finding 5).
pub fn chunk_ids<T: Target>(repo: &mut Repository<T>, content: &Content) -> Result<Vec<Id>, Error> {
    let mut ids = Vec::new();
    each_chunk(repo, content, &mut |_, id| {
        if ids.len() >= CHUNK_IDS_MAX {
            return Err(Error::Refused(format!("a file of more than {CHUNK_IDS_MAX} chunks")));
        }
        ids.push(*id);
        Ok(true)
    })?;
    Ok(ids)
}

/// `each` for every chunk id of a file, in order, until it says false:
/// one list held at a time.
pub fn each_chunk<T: Target>(repo: &mut Repository<T>, content: &Content, each: &mut dyn FnMut(&mut Repository<T>, &Id) -> Result<bool, Error>) -> Result<(), Error> {
    match content {
        Content::Direct(ids) => {
            for id in ids {
                if !each(repo, id)? {
                    break;
                }
            }
        }
        Content::Lists(lists) => {
            for list in lists {
                for id in repo.load_list(list)? {
                    if !each(repo, &id)? {
                        return Ok(());
                    }
                }
            }
        }
    }
    Ok(())
}

/// The most failures a restore keeps, said one by one; the rest counted.
pub const FAILURES_KEPT: usize = 1000;

struct Restorer<'a, T: Target, S: Sink> {
    repo: &'a mut Repository<T>,
    env: &'a mut dyn Env,
    sink: &'a mut S,
    options: &'a Options,
    report: Report,
    budget: u64,
    /// Symbolic links, made last: (target, path).
    links: Vec<(String, String)>,
    /// Directories' metadata, set last, deepest first.
    directories: Vec<(String, Entry)>,
    /// Link groups: the first path restored, and its content.
    groups: BTreeMap<u64, (String, u64, Content)>,
}

impl<T: Target, S: Sink> Restorer<'_, T, S> {
    fn fail(&mut self, path: &str, what: String) {
        if self.report.failures.len() < FAILURES_KEPT {
            self.report.failures.push(Failure { path: String::from(path), what });
        } else {
            self.report.failures_more += 1;
        }
    }

    fn spend(&mut self) -> Result<(), Error> {
        if self.budget == 0 {
            return Err(Error::Damaged { what: String::from("the backup's trees"), damage: format::Damage::Range });
        }
        self.budget -= 1;
        self.repo.refresh_lock(self.env)
    }

    /// The tree's entries restored into `path`, which exists.
    fn tree(&mut self, id: &Id, path: &str, depth: usize) -> Result<(), Error> {
        if depth > DEPTH_MAX {
            self.fail(path, format!("not restored: deeper than {DEPTH_MAX} directories"));
            return Ok(());
        }
        let tree: Tree = match self.repo.load_tree(id) {
            Ok(tree) => tree,
            // A damaged tree: what is under it cannot be known. Said, and on.
            Err(Error::Damaged { what, damage }) => {
                self.fail(path, format!("not restored: its directory's record ({what}) is {}", damage.describe()));
                return Ok(());
            }
            Err(Error::Target { path: object, error }) => {
                self.fail(path, format!("not restored: its directory's record {object} could not be read ({})", error.message));
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        for entry in tree.entries {
            let here = join(path, &entry.name);
            self.entry(entry, &here, depth)?;
        }
        Ok(())
    }

    fn entry(&mut self, entry: Entry, path: &str, depth: usize) -> Result<(), Error> {
        self.spend()?;
        match &entry.what {
            What::Directory { tree } => {
                let tree = *tree;
                if let Err(said) = self.sink.make_dir(path) {
                    // Not made (a name the target refuses, one that differs
                    // only in case on FAT...): nothing under it either.
                    self.fail(path, format!("not restored: the directory could not be made ({said}), nor anything in it"));
                    return Ok(());
                }
                self.report.directories += 1;
                self.tree(&tree, path, depth + 1)?;
                self.directories.push((String::from(path), entry));
            }
            What::Symlink { target } => {
                self.links.push((target.clone(), String::from(path)));
            }
            What::File { size, content } => {
                let (size, content) = (*size, content.clone());
                if let Some(group) = entry.link_group {
                    if let Some((first, first_size, first_content)) = self.groups.get(&group).cloned() {
                        if first_size == size && first_content == content && self.sink.hard_link(&first, path).is_ok() {
                            self.report.files += 1;
                            return Ok(());
                        }
                        // A store without hard links (FAT), or a group
                        // whose members differ: the bytes written again.
                    }
                }
                if self.file(path, size, &content)? {
                    self.metadata(path, &entry);
                    if let Some(group) = entry.link_group {
                        self.groups.entry(group).or_insert((String::from(path), size, content));
                    }
                }
            }
        }
        Ok(())
    }

    /// A file written: true if it was made (complete or not).
    fn file(&mut self, path: &str, size: u64, content: &Content) -> Result<bool, Error> {
        if let Err(said) = self.sink.create(path) {
            self.fail(path, format!("not restored: it could not be made ({said})"));
            return Ok(false);
        }
        // Chunk by chunk, one list of them held at a time; stopped at the
        // first that cannot be had, or that goes past the size the
        // backup says (code review 1, finding 5).
        let mut offset = 0u64;
        let mut stopped: Option<String> = None;
        let sink = &mut *self.sink;
        let env = &mut *self.env;
        let walked = each_chunk(self.repo, content, &mut |repo, id| {
            let chunk = match repo.load(Kind::Chunk, id) {
                Ok(chunk) => chunk,
                Err(error) if !matches!(error, Error::Damaged { .. } | Error::Target { .. }) => return Err(error),
                Err(error) => {
                    stopped = Some(format!("restored only its first {offset} of {size} bytes: {}", error.describe()));
                    return Ok(false);
                }
            };
            if offset.saturating_add(chunk.len() as u64) > size {
                stopped = Some(format!("damaged: its chunks hold more than the {size} bytes the backup says; the first {offset} restored"));
                return Ok(false);
            }
            // A chunk of zeros is a hole where the store keeps them: not
            // written, the file made long enough at the end.
            if chunk.iter().any(|&b| b != 0) {
                if let Err(said) = sink.write(offset, &chunk) {
                    stopped = Some(format!("restored only its first {offset} of {size} bytes: {said}"));
                    return Ok(false);
                }
            }
            offset += chunk.len() as u64;
            repo.refresh_lock(env)?;
            Ok(true)
        });
        match walked {
            Ok(()) => {}
            Err(error) if !matches!(error, Error::Damaged { .. } | Error::Target { .. }) => return Err(error),
            Err(error) => stopped = Some(format!("restored only its first {offset} of {size} bytes: the list of its chunks is damaged ({})", error.describe())),
        }
        if let Some(why) = stopped {
            let _ = self.sink.finish(offset);
            self.fail(path, why);
            return Ok(true);
        }
        if let Err(said) = self.sink.finish(offset) {
            self.fail(path, format!("not completed: {said}"));
            return Ok(true);
        }
        if offset != size {
            self.fail(path, format!("damaged: its chunks hold {offset} bytes, the backup says {size}"));
        }
        self.report.files += 1;
        self.report.bytes += offset;
        Ok(true)
    }

    /// A file's or a directory's attributes, owner, mode and time (never
    /// a link's). The mode after the attributes and owner, as a mode
    /// without write would stop them; the time last.
    fn metadata(&mut self, path: &str, entry: &Entry) {
        for attribute in &entry.attributes {
            if let Err(said) = self.sink.set_attribute(path, attribute) {
                self.fail(path, format!("its attribute {} not restored: {said}", attribute.name));
            }
        }
        if self.options.owners {
            if let Err(said) = self.sink.set_owner(path, entry.owner, entry.group) {
                self.fail(path, format!("its owner not restored: {said}"));
            }
        }
        if let Err(said) = self.sink.set_mode(path, entry.mode) {
            self.fail(path, format!("its mode not restored: {said}"));
        }
        if entry.modified != 0 {
            if let Err(said) = self.sink.set_modified(path, entry.modified) {
                self.fail(path, format!("its time not restored: {said}"));
            }
        }
    }

    /// The links, then the directories' metadata, deepest first.
    fn finish(&mut self) {
        for (target, path) in core::mem::take(&mut self.links) {
            match self.sink.symlink(&target, &path) {
                Ok(()) => self.report.links += 1,
                Err(said) => self.fail(&path, format!("the symbolic link (to {target}) not restored: {said}")),
            }
        }
        let mut directories = core::mem::take(&mut self.directories);
        directories.reverse();
        for (path, entry) in directories {
            self.metadata(&path, &entry);
        }
    }
}

/// `path` of the snapshot (all of it for "") restored into `into` (a
/// path of the sink: "" for its directory). A directory in the backup
/// is restored as `into` itself when `path` is "", and as `into/NAME`
/// otherwise; a file as `into/NAME`. `into` must exist. Failures of
/// single files are in the report; an error stops it all.
pub fn restore<T: Target, S: Sink>(repo: &mut Repository<T>, env: &mut dyn Env, snapshot: &Snapshot, path: &str, sink: &mut S, into: &str, options: &Options) -> Result<Report, Error> {
    let (entry, tree) = find(repo, &snapshot.tree, path)?;
    let mut restorer = Restorer { repo, env, sink, options, report: Report::default(), budget: budget(snapshot), links: Vec::new(), directories: Vec::new(), groups: BTreeMap::new() };
    match (entry, tree) {
        (None, Some(tree)) => restorer.tree(&tree, into, 0)?,
        (Some(entry), _) => {
            let here = join(into, &entry.name.clone());
            restorer.entry(entry, &here, 0)?;
        }
        (None, None) => unreachable!("the top is a tree"),
    }
    restorer.finish();
    Ok(restorer.report)
}

/// What a restore over the original did.
#[derive(Debug, Default)]
pub struct OverReport {
    pub restore: Report,
    /// Where what was there before is kept.
    pub kept: String,
    /// The names swapped in.
    pub swapped: Vec<String>,
}

/// The whole backup restored over the directory the sink is confined to
/// (its original place), keeping what was there:
/// 1. each top-level entry of the backup is restored under a staging
///    name beside it, `.backup-restore-TAG-N` - the same depth as its
///    final place, so nothing deepest is pushed past the limit (finding 3);
/// 2. if any failed, it stops there: nothing swapped, the staging names
///    left to look at;
/// 3. else, for each, what has its name now is moved into
///    `.before-restore-TAG/`, and the staged one renamed into its place.
/// Nothing is deleted. Only the top level is swapped: a file deeper that
/// the backup does not have goes with its directory into
/// `.before-restore-TAG/`; one at the top that the backup does not have
/// stays. `tag` must make both names new (the caller's time and random).
pub fn restore_over<T: Target, S: Sink>(repo: &mut Repository<T>, env: &mut dyn Env, snapshot: &Snapshot, sink: &mut S, tag: &str, options: &Options) -> Result<OverReport, Error> {
    let kept = format!(".before-restore-{tag}");
    let staging = |n: usize| format!(".backup-restore-{tag}-{n}");
    let top = repo.load_tree(&snapshot.tree)?;
    if sink.exists(&kept) || top.entries.iter().any(|e| e.name == kept || e.name.starts_with(&format!(".backup-restore-{tag}"))) {
        return Err(Error::Refused(String::from("the names for staging are in use: try again")));
    }
    let mut restorer = Restorer { repo, env, sink, options, report: Report::default(), budget: budget(snapshot), links: Vec::new(), directories: Vec::new(), groups: BTreeMap::new() };
    let mut staged = Vec::new();
    for (n, entry) in top.entries.into_iter().enumerate() {
        let name = entry.name.clone();
        let place = staging(n);
        if restorer.sink.exists(&place) {
            return Err(Error::Refused(String::from("the names for staging are in use: try again")));
        }
        restorer.entry(entry, &place, 0)?;
        staged.push((place, name));
    }
    restorer.finish();
    let Restorer { sink, report, .. } = restorer;
    let mut over = OverReport { restore: report, kept: kept.clone(), swapped: Vec::new() };
    if !over.restore.failures.is_empty() {
        return Ok(over);
    }
    sink.make_dir(&kept).map_err(|said| Error::Refused(format!("{kept} could not be made: {said}; the restored files are in .backup-restore-{tag}-*")))?;
    for (place, name) in staged {
        if !sink.exists(&place) {
            continue;
        }
        if sink.exists(&name) {
            sink.rename(&name, &join(&kept, &name)).map_err(|said| Error::Refused(format!("{name} could not be moved aside ({said}): stopped; swapped so far: {:?}; the rest are in .backup-restore-{tag}-*", over.swapped)))?;
        }
        // Checked again just before: a program that made the name in
        // between would have its file replaced (RENAME replaces).
        if sink.exists(&name) {
            return Err(Error::Refused(format!("{name} was made again while the restore worked: stopped; its restored copy is {place}")));
        }
        sink.rename(&place, &name).map_err(|said| Error::Refused(format!("{place} could not be renamed to {name} ({said}): stopped")))?;
        over.swapped.push(name);
    }
    Ok(over)
}
