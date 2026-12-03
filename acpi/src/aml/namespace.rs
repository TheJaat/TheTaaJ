//! ACPI's namespace: the tree of named objects the tables declare.
//!
//! Every object has a four-character name (a "segment": `_SB_`, `PCI0`,
//! `_PRT`) under a parent; the root is `\`. A path is written as AML
//! writes it: perhaps `\` (from the root) or some `^` (up from the
//! current scope), then one or more segments.
//!
//! The nodes live in one vector and are named by their index, so that
//! an object can point at another (a field at its region, a reference
//! at what it refers to) without the borrow checker's say. A node a
//! method made for itself (a `Name` inside a method) is taken out of
//! its parent when the method returns; its slot is not reused, so a
//! reference to it that outlives it (a firmware bug) finds a dead node,
//! not someone else's.

use alloc::string::String;
use alloc::vec::Vec;

use super::value::Object;
use super::{Error, Result};

/// One name: four characters, `_` padded (`_SB_`).
pub type Seg = [u8; 4];

/// The root's index.
pub const ROOT: usize = 0;

/// A name as AML writes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Path {
    /// Begins at the root (`\`).
    pub absolute: bool,
    /// How many `^` (up from the current scope) it begins with.
    pub up: u8,
    /// The segments; none for the null name.
    pub segs: Vec<Seg>,
}

impl Path {
    /// The null name: what a target is when nothing is to be stored.
    pub fn is_null(&self) -> bool {
        !self.absolute && self.up == 0 && self.segs.is_empty()
    }

    /// One segment, no prefix: the only kind ACPI's search rule applies
    /// to (looked for in the scope, then in each scope above it).
    fn searchable(&self) -> bool {
        !self.absolute && self.up == 0 && self.segs.len() == 1
    }

    /// Parses `"\\_SB.PCI0._PRT"`, `"^FOO"`, `"_S5"`: for callers that
    /// name objects in text (tests, `power`). Segments shorter than four
    /// characters are padded with `_`, as ASL does.
    pub fn parse(text: &str) -> Option<Path> {
        let mut rest = text.as_bytes();
        let absolute = rest.first() == Some(&b'\\');
        if absolute {
            rest = &rest[1..];
        }
        let mut up = 0;
        while rest.first() == Some(&b'^') {
            up += 1;
            rest = &rest[1..];
        }
        let mut segs = Vec::new();
        if !rest.is_empty() {
            for part in rest.split(|&b| b == b'.') {
                if part.is_empty() || part.len() > 4 || !lead_char(part[0]) || !part.iter().all(|&b| name_char(b)) {
                    return None;
                }
                let mut seg = *b"____";
                seg[..part.len()].copy_from_slice(part);
                segs.push(seg);
            }
        }
        Some(Path { absolute, up, segs })
    }
}

/// A character that may begin a segment.
pub fn lead_char(b: u8) -> bool {
    b.is_ascii_uppercase() || b == b'_'
}

/// A character that may be in a segment.
pub fn name_char(b: u8) -> bool {
    lead_char(b) || b.is_ascii_digit()
}

/// A named object.
pub struct Node {
    pub name: Seg,
    pub parent: usize,
    pub children: Vec<usize>,
    pub object: Object,
    /// False once a method's temporary object is gone.
    pub live: bool,
}

/// The tree.
pub struct Namespace {
    nodes: Vec<Node>,
}

/// More objects than any firmware declares (a big laptop's tables make
/// a few thousand): a table that declares more is broken, or hostile.
pub const MAX_NODES: usize = 100_000;

impl Namespace {
    /// The root, and the scopes ACPI says are always there.
    pub fn new() -> Namespace {
        let mut ns = Namespace {
            nodes: alloc::vec![Node { name: *b"\\___", parent: ROOT, children: Vec::new(), object: Object::Scope, live: true }],
        };
        for name in [b"_GPE", b"_PR_", b"_SB_", b"_SI_", b"_TZ_"] {
            ns.add(ROOT, *name, Object::Scope).expect("a new namespace has room");
        }
        ns
    }

    pub fn node(&self, n: usize) -> &Node {
        &self.nodes[n]
    }

    pub fn node_mut(&mut self, n: usize) -> &mut Node {
        &mut self.nodes[n]
    }

    /// `parent`'s child called `name`, if it has a live one.
    pub fn child(&self, parent: usize, name: Seg) -> Option<usize> {
        self.nodes[parent].children.iter().copied().find(|&c| self.nodes[c].name == name && self.nodes[c].live)
    }

    /// A new node under `parent`. Its name must not be taken.
    pub fn add(&mut self, parent: usize, name: Seg, object: Object) -> Result<usize> {
        if self.child(parent, name).is_some() {
            return Err(Error::new("a name declared twice"));
        }
        if self.nodes.len() >= MAX_NODES {
            return Err(Error::new("more named objects than any firmware has"));
        }
        let n = self.nodes.len();
        self.nodes.push(Node { name, parent, children: Vec::new(), object, live: true });
        self.nodes[parent].children.push(n);
        Ok(n)
    }

    /// Takes a method's temporary object out of the tree, with what is
    /// under it (iteratively: the tree may be deep).
    pub fn remove(&mut self, n: usize) {
        let parent = self.nodes[n].parent;
        self.nodes[parent].children.retain(|&c| c != n);
        let mut gone = alloc::vec![n];
        while let Some(at) = gone.pop() {
            self.nodes[at].live = false;
            // What it held (a buffer, a package) is freed now; the slot stays.
            self.nodes[at].object = Object::Scope;
            gone.extend(core::mem::take(&mut self.nodes[at].children));
        }
    }

    /// The node `path` names, seen from `scope`, by ACPI's rules: a
    /// path with a prefix or more than one segment is followed exactly;
    /// a single segment is looked for in `scope`, then in each scope
    /// above it up to the root.
    pub fn resolve(&self, scope: usize, path: &Path) -> Option<usize> {
        if path.searchable() {
            let mut at = scope;
            loop {
                if let Some(found) = self.child(at, path.segs[0]) {
                    return Some(found);
                }
                if at == ROOT {
                    return None;
                }
                at = self.nodes[at].parent;
            }
        }
        let mut at = self.start(scope, path)?;
        for &seg in &path.segs {
            at = self.child(at, seg)?;
        }
        Some(at)
    }

    /// Where a path's segments are followed from: the root, or `scope`
    /// moved up once for each `^`.
    fn start(&self, scope: usize, path: &Path) -> Option<usize> {
        if path.absolute {
            return Some(ROOT);
        }
        let mut at = scope;
        for _ in 0..path.up {
            if at == ROOT {
                return None;
            }
            at = self.nodes[at].parent;
        }
        Some(at)
    }

    /// Where a new object named `path` goes: the parent, which must be
    /// there, and the last segment. Never searched: a declaration names
    /// its place exactly.
    pub fn place(&self, scope: usize, path: &Path) -> Result<(usize, Seg)> {
        let (&last, before) = path.segs.split_last().ok_or(Error::new("an object declared with no name"))?;
        let mut at = self.start(scope, path).ok_or(Error::new("a name with more ^ than scopes above it"))?;
        for &seg in before {
            at = self.child(at, seg).ok_or_else(|| Error::named("declared in a scope that is not there", seg))?;
        }
        Ok((at, last))
    }

    /// The full path of `n`, as `\_SB_.PCI0.LNKA`: for messages.
    pub fn path_of(&self, n: usize) -> String {
        if n == ROOT {
            return String::from("\\");
        }
        let mut segs = Vec::new();
        let mut at = n;
        while at != ROOT {
            segs.push(self.nodes[at].name);
            at = self.nodes[at].parent;
        }
        let mut text = String::new();
        for (i, seg) in segs.iter().rev().enumerate() {
            text.push(if i == 0 { '\\' } else { '.' });
            text.extend(seg.iter().map(|&b| b as char));
        }
        text
    }

    /// The node's live children, in the order they were declared.
    pub fn children(&self, n: usize) -> impl Iterator<Item = usize> + '_ {
        self.nodes[n].children.iter().copied().filter(|&c| self.nodes[c].live)
    }

    /// How many nodes have ever been made: a count for messages.
    pub fn count(&self) -> usize {
        self.nodes.len()
    }
}

impl Default for Namespace {
    fn default() -> Self {
        Self::new()
    }
}
