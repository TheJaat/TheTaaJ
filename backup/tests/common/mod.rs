//! The tests' target, file tree and environment.
//!
//! `MemTarget` is a disk that forgets: what is written goes into the
//! present state, and into a log, until a `sync` makes it durable. A
//! `crash` keeps the durable state and a random part of the log - any
//! subset of the operations since the last sync, in order, a write cut
//! short anywhere - which is at least as bad as a real store reordering
//! its writes. A failure can also be injected at the Nth operation, and
//! a disk made full after N bytes.

#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use backup::format::Attribute;
use backup::{Env, Meta, Said, Sink, Source, SourceKind, Target, TargetError, TargetErrorKind};

#[derive(Clone, Default, Debug)]
pub struct Disk {
    pub files: BTreeMap<String, Vec<u8>>,
    pub dirs: BTreeSet<String>,
}

#[derive(Clone, Debug)]
enum Op {
    Write(String, Vec<u8>),
    Rename(String, String),
    Remove(String),
    MakeDir(String),
}

#[derive(Default)]
pub struct State {
    pub now: Disk,
    pub durable: Disk,
    log: Vec<Op>,
    pub ops: usize,
    /// Fail the operation with this number (from 1), and every one after
    /// if `dead` (a power cut).
    pub fail_at: Option<usize>,
    pub dead_after_failure: bool,
    pub dead: bool,
    /// Bytes that may still be written before the disk is full.
    pub room: Option<usize>,
    pub read_only: bool,
}

#[derive(Clone, Default)]
pub struct MemTarget(pub Rc<RefCell<State>>);

fn parent(path: &str) -> &str {
    path.rfind('/').map_or("", |i| &path[..i])
}

impl Disk {
    fn apply(&mut self, op: &Op) -> bool {
        match op {
            Op::Write(path, data) => {
                if !self.dirs.contains(parent(path)) && !parent(path).is_empty() {
                    return false;
                }
                self.files.insert(path.clone(), data.clone());
            }
            Op::Rename(from, to) => {
                let Some(data) = self.files.remove(from) else { return false };
                self.files.insert(to.clone(), data);
            }
            Op::Remove(path) => {
                if self.files.remove(path).is_none() && !self.dirs.remove(path) {
                    return false;
                }
            }
            Op::MakeDir(path) => {
                self.dirs.insert(path.clone());
            }
        }
        true
    }
}

impl MemTarget {
    pub fn new() -> MemTarget {
        MemTarget::default()
    }

    pub fn state(&self) -> std::cell::RefMut<'_, State> {
        self.0.borrow_mut()
    }

    /// A new disk: what survived a power cut now.
    pub fn crash(&self, seed: u64) -> MemTarget {
        let state = self.0.borrow();
        let mut disk = state.durable.clone();
        let mut rng = Rng(seed | 1);
        for op in &state.log {
            match rng.below(3) {
                0 => {}
                1 => {
                    disk.apply(op);
                }
                _ => {
                    // A write cut short.
                    if let Op::Write(path, data) = op {
                        let n = rng.below(data.len() as u64 + 1) as usize;
                        disk.apply(&Op::Write(path.clone(), data[..n].to_vec()));
                    } else {
                        disk.apply(op);
                    }
                }
            }
        }
        MemTarget(Rc::new(RefCell::new(State { now: disk.clone(), durable: disk, ..State::default() })))
    }

    /// A copy, as it is now, with no failures set.
    pub fn copy(&self) -> MemTarget {
        let state = self.0.borrow();
        MemTarget(Rc::new(RefCell::new(State { now: state.now.clone(), durable: state.now.clone(), ..State::default() })))
    }

    fn step(&self) -> Result<(), TargetError> {
        let mut state = self.0.borrow_mut();
        if state.dead {
            return Err(TargetError::new(TargetErrorKind::Other, "the power is off"));
        }
        state.ops += 1;
        if state.fail_at == Some(state.ops) {
            if state.dead_after_failure {
                state.dead = true;
            }
            return Err(TargetError::new(TargetErrorKind::Other, "injected failure"));
        }
        Ok(())
    }

    fn change(&self, op: Op) -> Result<(), TargetError> {
        self.step()?;
        let mut state = self.0.borrow_mut();
        if state.read_only {
            return Err(TargetError::new(TargetErrorKind::ReadOnly, "read only"));
        }
        if !state.now.apply(&op) {
            return Err(TargetError::new(TargetErrorKind::NotFound, "not found"));
        }
        state.log.push(op);
        Ok(())
    }
}

impl Target for MemTarget {
    fn read(&mut self, path: &str, max: usize) -> Result<Vec<u8>, TargetError> {
        self.step()?;
        let state = self.0.borrow();
        match state.now.files.get(path) {
            Some(data) if data.len() > max => Err(TargetError::new(TargetErrorKind::Other, "too big")),
            Some(data) => Ok(data.clone()),
            None => Err(TargetError::new(TargetErrorKind::NotFound, "not found")),
        }
    }
    fn write_new(&mut self, path: &str, data: &[u8]) -> Result<(), TargetError> {
        {
            let mut state = self.0.borrow_mut();
            if let Some(room) = state.room {
                if data.len() > room {
                    state.room = Some(0);
                    drop(state);
                    // A part written, as a full disk leaves.
                    let _ = self.change(Op::Write(path.into(), data[..room.min(data.len())].to_vec()));
                    return Err(TargetError::new(TargetErrorKind::Full, "full"));
                }
                state.room = Some(room - data.len());
            }
        }
        if self.0.borrow().now.files.contains_key(path) {
            self.step()?;
            return Err(TargetError::new(TargetErrorKind::Exists, "exists"));
        }
        self.change(Op::Write(path.into(), data.to_vec()))
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), TargetError> {
        self.change(Op::Rename(from.into(), to.into()))
    }
    fn remove(&mut self, path: &str) -> Result<(), TargetError> {
        self.change(Op::Remove(path.into()))
    }
    fn list(&mut self, directory: &str) -> Result<Vec<String>, TargetError> {
        self.step()?;
        let state = self.0.borrow();
        if !directory.is_empty() && !state.now.dirs.contains(directory) {
            return Err(TargetError::new(TargetErrorKind::NotFound, "no directory"));
        }
        let names = state.now.files.keys().chain(state.now.dirs.iter()).filter(|p| parent(p) == directory && !p.is_empty()).map(|p| p[if directory.is_empty() { 0 } else { directory.len() + 1 }..].to_string()).collect();
        Ok(names)
    }
    fn make_dir(&mut self, path: &str) -> Result<(), TargetError> {
        if self.0.borrow().now.dirs.contains(path) {
            self.step()?;
            return Err(TargetError::new(TargetErrorKind::Exists, "exists"));
        }
        self.change(Op::MakeDir(path.into()))
    }
    fn sync(&mut self) -> Result<(), TargetError> {
        self.step()?;
        let mut state = self.0.borrow_mut();
        state.durable = state.now.clone();
        state.log.clear();
        Ok(())
    }
    fn free(&mut self) -> Option<u64> {
        self.0.borrow().room.map(|r| r as u64)
    }
}

pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub fn below(&mut self, n: u64) -> u64 {
        if n == 0 {
            0
        } else {
            self.next() % n
        }
    }
    pub fn fill(&mut self, out: &mut [u8]) {
        for b in out {
            *b = self.next() as u8;
        }
    }
}

pub struct TestEnv {
    pub time: u64,
    pub rng: Rng,
}

impl TestEnv {
    pub fn new(seed: u64) -> TestEnv {
        TestEnv { time: 1_767_225_600_000_000_000, rng: Rng(seed | 1) }
    }
}

impl Env for TestEnv {
    fn now(&mut self) -> u64 {
        self.time += 1_000_000;
        self.time
    }
    fn random(&mut self, out: &mut [u8]) {
        self.rng.fill(out);
    }
}

// ---- a file tree ------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    File(u64),
    Dir,
    Symlink(String),
    Socket,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub node: Node,
    pub mode: u32,
    pub owner: u32,
    pub group: u32,
    pub modified: u64,
    pub attributes: Vec<Attribute>,
}

/// Files, by path from the top ("" the top), with hard links: a file's
/// node names its contents by number.
#[derive(Clone, Debug, Default)]
pub struct MemFs {
    pub nodes: BTreeMap<String, Info>,
    pub contents: BTreeMap<u64, Vec<u8>>,
    pub changed: BTreeMap<u64, u64>,
    pub next: u64,
    /// The file held by the sink.
    held: Option<String>,
    /// Called with the path of each file read, before it is read: to
    /// change a file while it is backed up.
    pub reads: usize,
    pub change_while_read: Option<String>,
    pub refuse: BTreeSet<String>,
}

impl MemFs {
    pub fn new() -> MemFs {
        let mut fs = MemFs { next: 1, ..MemFs::default() };
        fs.nodes.insert(String::new(), Info { node: Node::Dir, mode: 0o755, owner: 1000, group: 1000, modified: 0, attributes: vec![] });
        fs
    }

    fn info(node: Node) -> Info {
        Info { node, mode: 0o644, owner: 1000, group: 1000, modified: 1_700_000_000_000_000_000, attributes: vec![] }
    }

    pub fn dir(&mut self, path: &str) {
        self.nodes.insert(path.into(), Info { mode: 0o755, ..Self::info(Node::Dir) });
    }

    pub fn file(&mut self, path: &str, data: &[u8]) -> u64 {
        let n = self.next;
        self.next += 1;
        self.contents.insert(n, data.to_vec());
        self.changed.insert(n, 1);
        self.nodes.insert(path.into(), Self::info(Node::File(n)));
        n
    }

    pub fn write(&mut self, path: &str, data: &[u8]) {
        let Node::File(n) = self.nodes[path].node else { panic!("not a file") };
        self.contents.insert(n, data.to_vec());
        *self.changed.get_mut(&n).unwrap() += 1;
        self.nodes.get_mut(path).unwrap().modified += 1;
    }

    pub fn link(&mut self, existing: &str, path: &str) {
        let info = self.nodes[existing].clone();
        self.nodes.insert(path.into(), info);
    }

    pub fn symlink(&mut self, path: &str, target: &str) {
        self.nodes.insert(path.into(), Info { mode: 0o777, ..Self::info(Node::Symlink(target.into())) });
    }

    fn links(&self, n: u64) -> u32 {
        self.nodes.values().filter(|i| i.node == Node::File(n)).count() as u32
    }

    /// Everything under `top` as (path from it, node kind, content, mode,
    /// time, attributes, link group as the first path with that file).
    pub fn describe(&self, top: &str) -> Vec<String> {
        let prefix = if top.is_empty() { String::new() } else { format!("{top}/") };
        let mut firsts: BTreeMap<u64, String> = BTreeMap::new();
        let mut out = vec![];
        for (path, info) in &self.nodes {
            let Some(rest) = path.strip_prefix(&prefix) else { continue };
            if path == top {
                continue;
            }
            let what = match &info.node {
                Node::File(n) => {
                    let first = firsts.entry(*n).or_insert(rest.to_string()).clone();
                    let linked = if self.links(*n) > 1 { format!(" linked-with={first}") } else { String::new() };
                    format!("file {} bytes hash={:x}{linked} mode={:o} time={}", self.contents[n].len(), fnv(&self.contents[n]), info.mode, info.modified)
                }
                Node::Dir => format!("dir mode={:o}", info.mode),
                Node::Symlink(t) => format!("link -> {t}"),
                Node::Socket => "socket".into(),
            };
            out.push(format!("{rest}: {what} attrs={:?}", info.attributes));
        }
        out
    }

    fn parent_is_dir(&self, path: &str) -> Result<(), Said> {
        // Each directory on the way must be one - never a link (the
        // guest's sink is confined: a link out is refused).
        let mut at = String::new();
        let names: Vec<&str> = path.split('/').collect();
        for name in &names[..names.len() - 1] {
            at = if at.is_empty() { name.to_string() } else { format!("{at}/{name}") };
            match self.nodes.get(&at).map(|i| &i.node) {
                Some(Node::Dir) => {}
                _ => return Err(format!("{at}: not a directory")),
            }
        }
        Ok(())
    }

    fn make(&mut self, path: &str, info: Info) -> Result<(), Said> {
        if path.is_empty() || path.starts_with('/') || path.split('/').any(|n| n.is_empty() || n == "." || n == "..") {
            return Err(format!("{path}: a bad path"));
        }
        self.parent_is_dir(path)?;
        if self.nodes.contains_key(path) {
            return Err(format!("{path}: exists"));
        }
        if self.refuse.contains(path) {
            return Err(format!("{path}: refused"));
        }
        self.nodes.insert(path.into(), info);
        Ok(())
    }

    fn get_mut(&mut self, path: &str) -> Result<&mut Info, Said> {
        self.parent_is_dir(path)?;
        self.nodes.get_mut(path).ok_or_else(|| format!("{path}: not found"))
    }
}

pub fn fnv(data: &[u8]) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    for b in data {
        h = (h ^ *b as u64).wrapping_mul(0x100000001b3);
    }
    h
}

fn key(path: &str) -> &str {
    path.trim_start_matches('/')
}

impl Source for MemFs {
    fn list(&mut self, directory: &str) -> Result<Vec<String>, Said> {
        let directory = key(directory);
        if self.refuse.contains(directory) {
            return Err("refused".into());
        }
        Ok(self.nodes.keys().filter(|p| !p.is_empty() && parent(p) == directory).map(|p| p[if directory.is_empty() { 0 } else { directory.len() + 1 }..].to_string()).collect())
    }
    fn meta(&mut self, path: &str) -> Result<Meta, Said> {
        let info = self.nodes.get(key(path)).ok_or("not found")?;
        let (kind, size, file, links, changed) = match &info.node {
            Node::File(n) => (SourceKind::File, self.contents[n].len() as u64, *n, self.links(*n), self.changed[n]),
            Node::Dir => (SourceKind::Directory, 0, 0, 1, 1),
            Node::Symlink(t) => (SourceKind::Symlink, t.len() as u64, 0, 1, 1),
            Node::Socket => (SourceKind::Other, 0, 0, 1, 1),
        };
        Ok(Meta { kind, size, mode: info.mode, owner: info.owner, group: info.group, modified: info.modified, changed, file, links })
    }
    fn read(&mut self, path: &str, each: &mut dyn FnMut(&[u8])) -> Result<u64, Said> {
        let path = key(path).to_string();
        if self.refuse.contains(&path) {
            return Err("refused".into());
        }
        self.reads += 1;
        let Some(Info { node: Node::File(n), .. }) = self.nodes.get(&path).cloned() else { return Err("not a file".into()) };
        let data = self.contents[&n].clone();
        for piece in data.chunks(100_000) {
            each(piece);
        }
        if self.change_while_read.as_deref() == Some(path.as_str()) {
            let mut changed = data.clone();
            changed.push(b'!');
            self.write(&path, &changed);
        }
        Ok(data.len() as u64)
    }
    fn read_link(&mut self, path: &str) -> Result<String, Said> {
        match &self.nodes.get(key(path)).ok_or("not found")?.node {
            Node::Symlink(t) => Ok(t.clone()),
            _ => Err("not a link".into()),
        }
    }
    fn attributes(&mut self, path: &str) -> Result<Vec<Attribute>, Said> {
        Ok(self.nodes.get(key(path)).ok_or("not found")?.attributes.clone())
    }
}

impl Sink for MemFs {
    fn make_dir(&mut self, path: &str) -> Result<(), Said> {
        self.make(path, Info { mode: 0o700, ..Self::info(Node::Dir) })
    }
    fn create(&mut self, path: &str) -> Result<(), Said> {
        let n = self.next;
        self.next += 1;
        self.make(path, Info { mode: 0o600, ..Self::info(Node::File(n)) })?;
        self.contents.insert(n, vec![]);
        self.changed.insert(n, 1);
        self.held = Some(path.into());
        Ok(())
    }
    fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), Said> {
        let path = self.held.clone().ok_or("no file held")?;
        let Node::File(n) = self.nodes[&path].node else { return Err("not a file".into()) };
        let content = self.contents.get_mut(&n).unwrap();
        let end = offset as usize + data.len();
        if content.len() < end {
            content.resize(end, 0);
        }
        content[offset as usize..end].copy_from_slice(data);
        Ok(())
    }
    fn finish(&mut self, size: u64) -> Result<(), Said> {
        let path = self.held.take().ok_or("no file held")?;
        let Node::File(n) = self.nodes[&path].node else { return Err("not a file".into()) };
        self.contents.get_mut(&n).unwrap().resize(size as usize, 0);
        Ok(())
    }
    fn hard_link(&mut self, existing: &str, path: &str) -> Result<(), Said> {
        let info = self.get_mut(existing)?.clone();
        if !matches!(info.node, Node::File(_)) {
            return Err("not a file".into());
        }
        self.make(path, info)
    }
    fn symlink(&mut self, target: &str, path: &str) -> Result<(), Said> {
        self.make(path, Info { mode: 0o777, ..Self::info(Node::Symlink(target.into())) })
    }
    fn set_mode(&mut self, path: &str, mode: u32) -> Result<(), Said> {
        let info = self.get_mut(path)?;
        if matches!(info.node, Node::Symlink(_)) {
            return Err("set on a link: it would follow it".into());
        }
        info.mode = mode;
        Ok(())
    }
    fn set_owner(&mut self, path: &str, owner: u32, group: u32) -> Result<(), Said> {
        let info = self.get_mut(path)?;
        info.owner = owner;
        info.group = group;
        Ok(())
    }
    fn set_modified(&mut self, path: &str, modified: u64) -> Result<(), Said> {
        self.get_mut(path)?.modified = modified;
        Ok(())
    }
    fn set_attribute(&mut self, path: &str, attribute: &Attribute) -> Result<(), Said> {
        let info = self.get_mut(path)?;
        info.attributes.retain(|a| a.name != attribute.name);
        info.attributes.push(attribute.clone());
        info.attributes.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(())
    }
    fn rename(&mut self, from: &str, to: &str) -> Result<(), Said> {
        self.parent_is_dir(to)?;
        let moved: Vec<String> = self.nodes.keys().filter(|p| *p == from || p.starts_with(&format!("{from}/"))).cloned().collect();
        if moved.is_empty() {
            return Err(format!("{from}: not found"));
        }
        for path in moved {
            let info = self.nodes.remove(&path).unwrap();
            self.nodes.insert(format!("{to}{}", &path[from.len()..]), info);
        }
        Ok(())
    }
    fn remove_dir(&mut self, path: &str) -> Result<(), Said> {
        self.nodes.remove(path).map(|_| ()).ok_or_else(|| "not found".into())
    }
    fn exists(&mut self, path: &str) -> bool {
        self.nodes.contains_key(path)
    }
    fn list(&mut self, path: &str) -> Result<Vec<String>, Said> {
        Source::list(self, path)
    }
}
