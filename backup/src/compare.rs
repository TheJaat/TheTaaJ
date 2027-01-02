//! compare: a backup against a tree of files - every name, kind, byte,
//! mode, link target, attribute, and which names are one file (hard
//! links). What a person runs to see what changed since a backup, and
//! what the boot test runs to prove a restore exact.

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::format::{Entry, Id, Kind, Snapshot, What};
use crate::repo::Repository;
use crate::restore::{budget, chunk_ids, find, DEPTH_MAX};
use crate::{join, Env, Error, Source, SourceKind, Target};

#[derive(Debug, Default)]
pub struct Report {
    pub same: u64,
    /// Each difference: the path, and what differs.
    pub differences: Vec<(String, String)>,
}

pub struct Options {
    /// Compare modes (not on FAT, which keeps none).
    pub modes: bool,
    /// Compare modified times.
    pub times: bool,
}

struct Comparer<'a, T: Target, S: Source> {
    repo: &'a mut Repository<T>,
    env: &'a mut dyn Env,
    source: &'a mut S,
    options: &'a Options,
    report: Report,
    budget: u64,
    /// Link group to the file number its first member has in the tree.
    groups: BTreeMap<u64, u64>,
}

impl<T: Target, S: Source> Comparer<'_, T, S> {
    fn differ(&mut self, path: &str, what: String) {
        self.report.differences.push((String::from(path), what));
    }

    fn tree(&mut self, id: &Id, path: &str, depth: usize) -> Result<(), Error> {
        if depth > DEPTH_MAX {
            self.differ(path, String::from("too deep to compare"));
            return Ok(());
        }
        let tree = self.repo.load_tree(id)?;
        let mut there = match self.source.list(path) {
            Ok(names) => names,
            Err(said) => {
                self.differ(path, format!("cannot be listed: {said}"));
                return Ok(());
            }
        };
        there.sort();
        for entry in tree.entries {
            if self.budget == 0 {
                return Err(Error::Damaged { what: String::from("the backup's trees"), damage: crate::Damage::Range });
            }
            self.budget -= 1;
            there.retain(|n| *n != entry.name);
            let here = join(path, &entry.name);
            self.entry(entry, &here, depth)?;
        }
        for extra in there {
            self.differ(&join(path, &extra), String::from("not in the backup"));
        }
        Ok(())
    }

    fn entry(&mut self, entry: Entry, path: &str, depth: usize) -> Result<(), Error> {
        let meta = match self.source.meta(path) {
            Ok(meta) => meta,
            Err(_) => {
                self.differ(path, String::from("in the backup, not here"));
                return Ok(());
            }
        };
        let kind_ok = matches!((&entry.what, meta.kind), (What::File { .. }, SourceKind::File) | (What::Directory { .. }, SourceKind::Directory) | (What::Symlink { .. }, SourceKind::Symlink));
        if !kind_ok {
            self.differ(path, String::from("a different kind of thing here"));
            return Ok(());
        }
        let mut same = true;
        match &entry.what {
            What::Directory { tree } => {
                let tree = *tree;
                self.tree(&tree, path, depth + 1)?;
            }
            What::Symlink { target } => match self.source.read_link(path) {
                Ok(here) if here == *target => {}
                _ => {
                    self.differ(path, format!("links elsewhere (the backup: {target})"));
                    same = false;
                }
            },
            What::File { size, content } => {
                if meta.size != *size {
                    self.differ(path, format!("{} bytes here, {size} in the backup", meta.size));
                    same = false;
                } else if !self.bytes_same(path, content)? {
                    self.differ(path, String::from("different bytes"));
                    same = false;
                }
                if let Some(group) = entry.link_group {
                    match self.groups.get(&group) {
                        Some(file) if *file != meta.file || meta.file == 0 => {
                            self.differ(path, String::from("no longer one file with its other names"));
                            same = false;
                        }
                        Some(_) => {}
                        None => {
                            self.groups.insert(group, meta.file);
                        }
                    }
                }
            }
        }
        if self.options.modes && !matches!(entry.what, What::Symlink { .. }) && meta.mode & 0o7777 != entry.mode {
            self.differ(path, format!("mode {:o} here, {:o} in the backup", meta.mode & 0o7777, entry.mode));
            same = false;
        }
        if self.options.times && !matches!(entry.what, What::Symlink { .. } | What::Directory { .. }) && entry.modified != 0 && meta.modified != entry.modified {
            self.differ(path, String::from("modified at another time"));
            same = false;
        }
        if !matches!(entry.what, What::Symlink { .. }) {
            let mut here = self.source.attributes(path).unwrap_or_default();
            here.sort_by(|a, b| a.name.cmp(&b.name));
            let mut backed = entry.attributes.clone();
            backed.sort_by(|a, b| a.name.cmp(&b.name));
            if here != backed {
                self.differ(path, String::from("other attributes"));
                same = false;
            }
        }
        if same {
            self.report.same += 1;
        }
        Ok(())
    }

    /// Whether the file's bytes are its chunks', streamed: one chunk
    /// held at a time.
    fn bytes_same(&mut self, path: &str, content: &crate::format::Content) -> Result<bool, Error> {
        let ids = chunk_ids(self.repo, content)?;
        let mut next = 0;
        let mut held: Vec<u8> = Vec::new();
        let mut at = 0;
        let mut same = true;
        let mut failed: Option<Error> = None;
        let repo = &mut *self.repo;
        let read = self.source.read(path, &mut |mut piece| {
            while same && failed.is_none() && !piece.is_empty() {
                if at == held.len() {
                    let Some(id) = ids.get(next) else {
                        same = false;
                        return;
                    };
                    next += 1;
                    match repo.load(Kind::Chunk, id) {
                        Ok(chunk) => held = chunk,
                        Err(error) => {
                            failed = Some(error);
                            return;
                        }
                    }
                    at = 0;
                }
                let n = piece.len().min(held.len() - at);
                if piece[..n] != held[at..at + n] {
                    same = false;
                }
                at += n;
                piece = &piece[n..];
            }
        });
        if let Some(error) = failed {
            return Err(error);
        }
        self.repo.refresh_lock(self.env)?;
        Ok(read.is_ok() && same && at == held.len() && next == ids.len())
    }
}

/// `path` of the backup (all of it for "") against the source's `dir`.
pub fn compare<T: Target, S: Source>(repo: &mut Repository<T>, env: &mut dyn Env, snapshot: &Snapshot, path: &str, source: &mut S, dir: &str, options: &Options) -> Result<Report, Error> {
    let (entry, tree) = find(repo, &snapshot.tree, path)?;
    let mut comparer = Comparer { repo, env, source, options, report: Report::default(), budget: budget(snapshot), groups: BTreeMap::new() };
    match (entry, tree) {
        (None, Some(tree)) => comparer.tree(&tree, dir, 0)?,
        (Some(entry), _) => comparer.entry(entry, dir, 0)?,
        (None, None) => unreachable!("the top is a tree"),
    }
    Ok(comparer.report)
}
