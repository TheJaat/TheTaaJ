//! verify: every object every backup needs read and checked - its MAC,
//! its id, its length - and every file's chunks added up to its size.
//! What is damaged or missing is said with the files it breaks. With
//! `repair`, each damaged object is moved out of `data/` into `damaged/`
//! (never deleted), so that the next backup run, no longer finding it,
//! stores it again from the source (design review, finding 5).
//!
//! The walk that finds every id in use is also prune's mark step
//! (`used`): the same code, so what verify checks is what prune keeps.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::format::{hex, Content, Id, Kind, What};
use crate::repo::{object_path, Repository};
use crate::restore::{budget, each_chunk};
use crate::{join, Damage, Env, Error, Target};

pub const DAMAGED: &str = "damaged";

#[derive(Debug, Default)]
pub struct Report {
    pub snapshots: usize,
    pub trees: usize,
    pub chunks: usize,
    pub bytes: u64,
    /// Objects that are missing or damaged: the object, and why.
    pub bad: Vec<(String, String)>,
    /// Files those break: (backup's id, path, why). At most 100 kept.
    pub broken: Vec<(String, String, String)>,
    pub broken_more: usize,
    /// Snapshot files that cannot be read.
    pub bad_snapshots: Vec<(String, String)>,
    /// Objects moved to `damaged/`.
    pub moved: usize,
    /// Of `bad`, those whose own bytes are wrong - what `--repair` may
    /// move. Not a read that failed (a loose cable: the object may be
    /// good), nor a good object named as another kind (code review 1,
    /// finding 4).
    pub rotten: Vec<String>,
}

impl Report {
    pub fn clean(&self) -> bool {
        self.bad.is_empty() && self.broken.is_empty() && self.bad_snapshots.is_empty() && self.broken_more == 0
    }
}

/// Every id in use by the given snapshots: trees, lists and chunks - or
/// an error if any tree or list among them cannot be read (then nothing
/// may be deleted: an incomplete set would delete used chunks).
pub fn used<T: Target>(repo: &mut Repository<T>, env: &mut dyn Env, snapshots: &[Id]) -> Result<BTreeSet<Id>, Error> {
    let mut used = BTreeSet::new();
    for id in snapshots {
        let snapshot = repo.load_snapshot(id)?;
        let mut budget = budget(&snapshot);
        let mut stack = alloc::vec![snapshot.tree];
        while let Some(tree_id) = stack.pop() {
            if !used.insert(tree_id) {
                continue;
            }
            repo.refresh_lock(env)?;
            let tree = repo.load_tree(&tree_id)?;
            for entry in tree.entries {
                budget = budget.checked_sub(1).ok_or_else(|| Error::Damaged { what: format!("the backup {}", hex(id)), damage: crate::Damage::Range })?;
                match entry.what {
                    What::Directory { tree } => stack.push(tree),
                    What::File { content: Content::Direct(ids), .. } => used.extend(ids),
                    What::File { content: Content::Lists(lists), .. } => {
                        for list in lists {
                            if used.insert(list) {
                                used.extend(repo.load_list(&list)?);
                            }
                        }
                    }
                    What::Symlink { .. } => {}
                }
            }
        }
    }
    Ok(used)
}

/// Checks every object `which` (all when None) need. `read_data`: read
/// and check every chunk too (else trees and lists only).
pub fn verify<T: Target>(repo: &mut Repository<T>, env: &mut dyn Env, which: Option<Id>, read_data: bool, repair: bool) -> Result<Report, Error> {
    let mut report = Report::default();
    let ids = match which {
        Some(id) => alloc::vec![id],
        None => repo.snapshot_ids()?,
    };
    // Each object checked once: its plain length, or why it is bad.
    let mut checked: BTreeMap<Id, Result<u64, String>> = BTreeMap::new();
    for id in ids {
        let snapshot = match repo.load_snapshot(&id) {
            Ok(s) => s,
            Err(error) => {
                report.bad_snapshots.push((hex(&id), error.describe()));
                continue;
            }
        };
        report.snapshots += 1;
        let mut budget = budget(&snapshot);
        let mut stack: Vec<(Id, String)> = alloc::vec![(snapshot.tree, String::new())];
        let mut seen: BTreeSet<Id> = BTreeSet::new();
        let short: String = hex(&id)[..8].into();
        while let Some((tree_id, path)) = stack.pop() {
            if !seen.insert(tree_id) {
                continue;
            }
            repo.refresh_lock(env)?;
            let tree = match repo.load_tree(&tree_id) {
                Ok(tree) => {
                    report.trees += 1;
                    tree
                }
                Err(error) => {
                    note_bad(&mut report, &tree_id, &error);
                    broken(&mut report, &short, if path.is_empty() { "/" } else { &path }, "its directory's record is damaged or missing: nothing under it can be restored");
                    continue;
                }
            };
            for entry in tree.entries {
                if budget == 0 {
                    report.bad_snapshots.push((hex(&id), String::from("more entries than the backup says it has: damaged, or made to harm")));
                    stack.clear();
                    break;
                }
                budget -= 1;
                let here = format!("{path}/{}", entry.name);
                match entry.what {
                    What::Directory { tree } => stack.push((tree, here)),
                    What::Symlink { .. } => {}
                    What::File { size, content } => {
                        // One list of chunk ids held at a time, never all
                        // of them (code review 1, finding 5).
                        let mut total = 0u64;
                        let mut bad = false;
                        let mut list_bad = false;
                        let walked = each_chunk(repo, &content, &mut |repo, chunk| {
                            if !read_data {
                                return Ok(true);
                            }
                            let result = match checked.get(chunk) {
                                Some(result) => result.clone(),
                                None => {
                                    let result = match repo.load(Kind::Chunk, chunk) {
                                        Ok(plain) => {
                                            report.chunks += 1;
                                            report.bytes += plain.len() as u64;
                                            Ok(plain.len() as u64)
                                        }
                                        Err(error) => {
                                            note_bad(&mut report, chunk, &error);
                                            Err(error.describe())
                                        }
                                    };
                                    checked.insert(*chunk, result.clone());
                                    result
                                }
                            };
                            match result {
                                Ok(n) => total = total.saturating_add(n),
                                Err(_) => bad = true,
                            }
                            Ok(true)
                        });
                        if walked.is_err() {
                            if let Content::Lists(lists) = &content {
                                // Which list: the first that does not open.
                                for list in lists {
                                    if let Err(error) = repo.load_list(list) {
                                        note_bad(&mut report, list, &error);
                                        break;
                                    }
                                }
                            }
                            list_bad = true;
                        }
                        if list_bad {
                            broken(&mut report, &short, &here, "the list of its chunks is damaged or missing");
                        } else if !read_data {
                        } else if bad {
                            broken(&mut report, &short, &here, "a chunk of it is damaged or missing");
                        } else if total != size {
                            broken(&mut report, &short, &here, &format!("its chunks hold {total} bytes, the backup says {size}"));
                        }
                    }
                }
            }
        }
    }
    if repair {
        for path in report.rotten.clone() {
            // Only objects that are there and bad; missing ones have
            // nothing to move.
            let Some(name) = path.strip_prefix("data/").map(|rest| rest.replace('/', "")) else { continue };
            let _ = repo.target.make_dir(DAMAGED);
            if repo.target.rename(&path, &join(DAMAGED, &name)).is_ok() {
                report.moved += 1;
            }
        }
        repo.forget_known();
    }
    Ok(report)
}

fn note_bad(report: &mut Report, id: &Id, error: &Error) {
    let path = object_path(id);
    if !report.bad.iter().any(|(p, _)| *p == path) {
        if matches!(error, Error::Damaged { damage: Damage::Forged | Damage::Id | Damage::Compression | Damage::Length | Damage::Magic | Damage::Codec | Damage::Reserved, .. }) {
            report.rotten.push(path.clone());
        }
        report.bad.push((path, error.describe()));
    }
}

fn broken(report: &mut Report, snapshot: &str, path: &str, why: &str) {
    if report.broken.len() < 100 {
        report.broken.push((String::from(snapshot), String::from(path), String::from(why)));
    } else {
        report.broken_more += 1;
    }
}
