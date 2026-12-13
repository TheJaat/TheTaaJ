//! An index as a B+tree (version 12): its records - key and file number,
//! as `format::Index` holds them - in nodes of one block each, and the
//! nodes the blocks of the index's file, numbered from 0 as the file's
//! blocks are. A change reads the nodes on its way down and writes again
//! only the ones it changed, each where it was in the file: the file's
//! other blocks stay as they are, as any write to a file leaves the
//! blocks it does not touch (copy-on-write, as everything else). So a
//! change to an index of a million files writes a few blocks of it, not
//! the whole index (version 11 wrote it whole).
//!
//! Node 0 is the header:
//!
//!   [ "JIXT" ][ type ][ root ][ height u16 ][ name length u16 ]
//!   [ records u64 ][ nodes u32 ][ first free u32 ][ name ... ]
//!
//! Every other node is a leaf, an inner node or free:
//!
//!   [ kind u8 ][ 0 ][ count u16 ] then
//!   leaf:  count records - key length u16, key, file number u32
//!   inner: child u32, then count times: key length u16, key, number,
//!          child - the records of child i are at least separator i-1
//!          and less than separator i
//!   free:  the next free node (0: none)
//!
//! Records are ordered by key, then number, and none is there twice. A
//! node that falls under a quarter full is joined with a neighbour, or
//! takes records from it; a node freed goes on the free list, and is
//! given out again before the file grows. Little-endian, as the volume.
//!
//! Nothing here reads or writes the disk: a `Nodes` gives the nodes
//! asked for, and `written` hands back the ones to write.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::format::{attribute_type, empty_block, indexable, valid_attribute_name, Block, BLOCK_SIZE, INDEX_KEY_MAX};

/// The start of an index file that is a tree, "JIXT".
pub const MAGIC_TREE: u32 = u32::from_be_bytes(*b"JIXT");

/// The type a tree of the names map says it holds (version 13,
/// `names`): "NAMS", which no attribute is.
pub const NAMES_KIND: u32 = u32::from_be_bytes(*b"NAMS");
/// The longest key of the names map: a tag, two numbers and a name.
pub const NAMES_KEY_MAX: usize = 1 + 4 + 4 + crate::format::LONG_NAME_MAX;

/// Whether a key of `length` bytes is one a tree of `kind` holds: a
/// number's as long as its value, text's at most INDEX_KEY_MAX, the
/// names map's from 1 to NAMES_KEY_MAX.
fn key_fits(kind: u32, length: usize) -> bool {
    if kind == NAMES_KIND {
        return (1..=NAMES_KEY_MAX).contains(&length);
    }
    attribute_type::length(kind).map_or(length <= INDEX_KEY_MAX, |wanted| length == wanted)
}

/// A record: an attribute's key and the number of its file.
pub type Record = (Vec<u8>, u32);

const LEAF: u8 = 1;
const INNER: u8 = 2;
const FREE: u8 = 3;
/// Where a node's records start.
const NODE_HEAD: usize = 4;
/// Where the header's name starts.
const HEADER_NAME: usize = 32;
/// A node is joined or refilled below this many bytes.
const LOW: usize = BLOCK_SIZE / 4;
/// The most levels a tree may say it has: a million records need four.
pub const MAX_HEIGHT: u16 = 16;

/// Where nodes come from: the blocks of an index's file.
pub trait Nodes {
    type Error;
    /// Node `number`'s block.
    fn node(&mut self, number: u32) -> Result<Block, Self::Error>;
    /// The error for a tree that is not one.
    fn corrupt(&self, why: String) -> Self::Error;
}

/// The nodes of an index file read whole: what the check and repair
/// read, and the tests.
pub struct Whole<'a>(pub &'a [u8]);

impl Nodes for Whole<'_> {
    type Error = String;

    fn node(&mut self, number: u32) -> Result<Block, String> {
        let start = number as usize * BLOCK_SIZE;
        let bytes = self.0.get(start..start + BLOCK_SIZE).ok_or_else(|| format!("node {number} is past the end of the file"))?;
        let mut block = empty_block();
        block.copy_from_slice(bytes);
        Ok(block)
    }

    fn corrupt(&self, why: String) -> String {
        why
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Node {
    Leaf(Vec<Record>),
    Inner { children: Vec<u32>, keys: Vec<Record> },
    Free(u32),
}

fn record_bytes(record: &Record) -> usize {
    2 + record.0.len() + 4
}

impl Node {
    /// How many bytes it takes in its block.
    fn bytes(&self) -> usize {
        match self {
            Node::Leaf(records) => NODE_HEAD + records.iter().map(record_bytes).sum::<usize>(),
            Node::Inner { keys, .. } => NODE_HEAD + 4 + keys.iter().map(|k| record_bytes(k) + 4).sum::<usize>(),
            Node::Free(_) => NODE_HEAD + 4,
        }
    }

    fn to_block(&self) -> Block {
        let mut block = empty_block();
        let mut at = NODE_HEAD;
        let mut put = |block: &mut Block, bytes: &[u8]| {
            block[at..at + bytes.len()].copy_from_slice(bytes);
            at += bytes.len();
        };
        let record = |block: &mut Block, put: &mut dyn FnMut(&mut Block, &[u8]), (key, number): &Record| {
            put(block, &(key.len() as u16).to_le_bytes());
            put(block, key);
            put(block, &number.to_le_bytes());
        };
        let (kind, count) = match self {
            Node::Leaf(records) => {
                for r in records {
                    record(&mut block, &mut put, r);
                }
                (LEAF, records.len())
            }
            Node::Inner { children, keys } => {
                put(&mut block, &children[0].to_le_bytes());
                for (k, child) in keys.iter().zip(&children[1..]) {
                    record(&mut block, &mut put, k);
                    put(&mut block, &child.to_le_bytes());
                }
                (INNER, keys.len())
            }
            Node::Free(next) => {
                put(&mut block, &next.to_le_bytes());
                (FREE, 0)
            }
        };
        block[0] = kind;
        block[2..4].copy_from_slice(&(count as u16).to_le_bytes());
        block
    }

    /// A node's block read back: refused if it is not one, if a key is
    /// not one an index of `kind` can have, or if its records are out of
    /// order.
    fn parse(number: u32, block: &Block, kind: u32) -> Result<Node, String> {
        let count = u16::from_le_bytes([block[2], block[3]]) as usize;
        let mut at = NODE_HEAD;
        let u32_at = |at: &mut usize| -> Result<u32, String> {
            let bytes = block.get(*at..*at + 4).ok_or_else(|| format!("node {number} runs past its block"))?;
            *at += 4;
            Ok(u32::from_le_bytes(bytes.try_into().expect("4 bytes")))
        };
        let record = |at: &mut usize| -> Result<Record, String> {
            let length = block.get(*at..*at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).ok_or_else(|| format!("node {number} runs past its block"))?;
            *at += 2;
            let key = block.get(*at..*at + length).ok_or_else(|| format!("node {number} runs past its block"))?.to_vec();
            *at += length;
            let file = u32_at(at)?;
            let fits = key_fits(kind, length);
            if !fits || file == 0 {
                return Err(format!("node {number} has a record of {length} bytes, file {file}, which an index of its type cannot hold"));
            }
            Ok((key, file))
        };
        let ordered = |records: &[Record]| records.windows(2).all(|w| w[0] < w[1]);
        match block[0] {
            LEAF => {
                let mut records = Vec::with_capacity(count);
                for _ in 0..count {
                    records.push(record(&mut at)?);
                }
                if !ordered(&records) {
                    return Err(format!("node {number}'s records are out of order"));
                }
                Ok(Node::Leaf(records))
            }
            INNER => {
                if count == 0 {
                    return Err(format!("inner node {number} has no keys"));
                }
                let mut children = Vec::with_capacity(count + 1);
                let mut keys = Vec::with_capacity(count);
                children.push(u32_at(&mut at)?);
                for _ in 0..count {
                    keys.push(record(&mut at)?);
                    children.push(u32_at(&mut at)?);
                }
                if !ordered(&keys) {
                    return Err(format!("node {number}'s keys are out of order"));
                }
                Ok(Node::Inner { children, keys })
            }
            FREE => Ok(Node::Free(u32_at(&mut at)?)),
            other => Err(format!("node {number} is of kind {other}, which no node is")),
        }
    }
}

/// Splits `items` where the bytes before and after are nearest even,
/// leaving at least one on each side.
fn halves<T>(items: &[T], size: impl Fn(&T) -> usize) -> usize {
    let total: usize = items.iter().map(&size).sum();
    let mut before = 0;
    for (at, item) in items.iter().enumerate() {
        if at > 0 && before * 2 >= total {
            return at.min(items.len() - 1);
        }
        before += size(item);
    }
    items.len() - 1
}

/// An index as a tree: its header, and the nodes read or changed so far.
#[derive(Debug, Clone)]
pub struct Tree {
    pub name: String,
    pub kind: u32,
    root: u32,
    height: u16,
    count: u64,
    nodes: u32,
    free: u32,
    loaded: BTreeMap<u32, Node>,
    dirty: BTreeSet<u32>,
}

impl Tree {
    /// A new, empty index of the attribute `name` of type `kind`: a
    /// header and one empty leaf.
    pub fn new(name: &str, kind: u32) -> Tree {
        let mut tree = Tree { name: String::from(name), kind, root: 1, height: 0, count: 0, nodes: 2, free: 0, loaded: BTreeMap::new(), dirty: BTreeSet::new() };
        tree.loaded.insert(1, Node::Leaf(Vec::new()));
        tree.dirty.insert(0);
        tree.dirty.insert(1);
        tree
    }

    /// A new tree holding `records` (an index written as a tree for the
    /// first time, or made again).
    pub fn from_records(name: &str, kind: u32, records: impl IntoIterator<Item = Record>) -> Tree {
        let mut tree = Tree::new(name, kind);
        let mut store = Whole(&[]);
        for record in records {
            // Every node is in memory: nothing is read.
            let _ = tree.insert(&mut store, record);
        }
        tree
    }

    /// The tree whose header is node 0 of `nodes`.
    pub fn open<N: Nodes>(nodes: &mut N) -> Result<Tree, N::Error> {
        let block = nodes.node(0)?;
        Tree::parse_header(&block).map_err(|why| nodes.corrupt(why))
    }

    /// The header read back: refused if it is not one.
    pub fn parse_header(block: &[u8]) -> Result<Tree, String> {
        let u32_at = |at: usize| u32::from_le_bytes(block[at..at + 4].try_into().expect("4 bytes"));
        if block.len() < BLOCK_SIZE || u32_at(0) != MAGIC_TREE {
            return Err("not an index tree".into());
        }
        let kind = u32_at(4);
        if !indexable(kind) && kind != NAMES_KIND {
            return Err(format!("an index of type {kind:#x}, which is not indexed"));
        }
        let root = u32_at(8);
        let height = u16::from_le_bytes([block[12], block[13]]);
        let length = u16::from_le_bytes([block[14], block[15]]) as usize;
        let count = u64::from_le_bytes(block[16..24].try_into().expect("8 bytes"));
        let nodes = u32_at(24);
        let free = u32_at(28);
        let name = block.get(HEADER_NAME..HEADER_NAME + length).ok_or("its attribute's name runs past its header")?;
        let name = core::str::from_utf8(name).map_err(|_| String::from("its attribute's name is not UTF-8"))?;
        if !valid_attribute_name(name) {
            return Err("its attribute's name is not one".into());
        }
        if height > MAX_HEIGHT || nodes < 2 || root == 0 || root >= nodes || free >= nodes {
            return Err(format!("a header that cannot be: root {root}, height {height}, {nodes} nodes, free {free}"));
        }
        Ok(Tree { name: String::from(name), kind, root, height, count, nodes, free, loaded: BTreeMap::new(), dirty: BTreeSet::new() })
    }

    fn header_block(&self) -> Block {
        let mut block = empty_block();
        block[0..4].copy_from_slice(&MAGIC_TREE.to_le_bytes());
        block[4..8].copy_from_slice(&self.kind.to_le_bytes());
        block[8..12].copy_from_slice(&self.root.to_le_bytes());
        block[12..14].copy_from_slice(&self.height.to_le_bytes());
        block[14..16].copy_from_slice(&(self.name.len() as u16).to_le_bytes());
        block[16..24].copy_from_slice(&self.count.to_le_bytes());
        block[24..28].copy_from_slice(&self.nodes.to_le_bytes());
        block[28..32].copy_from_slice(&self.free.to_le_bytes());
        block[HEADER_NAME..HEADER_NAME + self.name.len()].copy_from_slice(self.name.as_bytes());
        block
    }

    /// How many records it holds.
    pub fn len(&self) -> u64 {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// How many nodes its file has, the header's too: the file is this
    /// many blocks long.
    pub fn node_count(&self) -> u32 {
        self.nodes
    }

    /// The nodes changed since it was opened (or last written), and the
    /// header, each as the block to write at its place in the file:
    /// ordered by number. None are changed after.
    pub fn written(&mut self) -> Vec<(u32, Block)> {
        let dirty = core::mem::take(&mut self.dirty);
        if dirty.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(dirty.len() + 1);
        out.push((0, self.header_block()));
        for number in dirty {
            if number != 0 {
                out.push((number, self.loaded[&number].to_block()));
            }
        }
        out
    }

    /// Whether anything is to be written.
    pub fn changed(&self) -> bool {
        !self.dirty.is_empty()
    }

    fn load<N: Nodes>(&mut self, nodes: &mut N, number: u32) -> Result<(), N::Error> {
        if self.loaded.contains_key(&number) {
            return Ok(());
        }
        if number == 0 || number >= self.nodes {
            return Err(nodes.corrupt(format!("a node {number}, past the tree's {} nodes", self.nodes)));
        }
        let block = nodes.node(number)?;
        let node = Node::parse(number, &block, self.kind).map_err(|why| nodes.corrupt(why))?;
        self.loaded.insert(number, node);
        Ok(())
    }

    fn get<N: Nodes>(&mut self, nodes: &mut N, number: u32) -> Result<&Node, N::Error> {
        self.load(nodes, number)?;
        Ok(&self.loaded[&number])
    }

    fn put(&mut self, number: u32, node: Node) {
        self.loaded.insert(number, node);
        self.dirty.insert(number);
        self.dirty.insert(0);
    }

    /// A node to put something new in: one off the free list, or one
    /// more at the end of the file.
    fn take_node<N: Nodes>(&mut self, nodes: &mut N) -> Result<u32, N::Error> {
        if self.free == 0 {
            let number = self.nodes;
            self.nodes = self.nodes.checked_add(1).ok_or_else(|| nodes.corrupt("an index of 2^32 nodes".into()))?;
            return Ok(number);
        }
        let number = self.free;
        match self.get(nodes, number)? {
            Node::Free(next) => {
                self.free = *next;
                Ok(number)
            }
            _ => Err(nodes.corrupt(format!("the free list names node {number}, which is in use"))),
        }
    }

    fn give_node(&mut self, number: u32) {
        self.put(number, Node::Free(self.free));
        self.free = number;
    }

    fn expect_height<N: Nodes>(&self, nodes: &N, level: u16) -> Result<(), N::Error> {
        if level > self.height {
            return Err(nodes.corrupt(format!("an inner node below the tree's height of {}", self.height)));
        }
        Ok(())
    }

    /// Puts `record` in; false if it was there.
    pub fn insert<N: Nodes>(&mut self, nodes: &mut N, record: Record) -> Result<bool, N::Error> {
        let root = self.root;
        let (inserted, split) = self.insert_into(nodes, root, 0, record)?;
        if let Some((key, right)) = split {
            let new_root = self.take_node(nodes)?;
            self.put(new_root, Node::Inner { children: alloc::vec![root, right], keys: alloc::vec![key] });
            self.root = new_root;
            self.height += 1;
        }
        if inserted {
            self.count += 1;
            self.dirty.insert(0);
        }
        Ok(inserted)
    }

    /// Into the subtree at `number`, `level` levels down from the root:
    /// whether it went in, and the new node to its right if it split,
    /// with the first record under it.
    #[allow(clippy::type_complexity)]
    fn insert_into<N: Nodes>(&mut self, nodes: &mut N, number: u32, level: u16, record: Record) -> Result<(bool, Option<(Record, u32)>), N::Error> {
        let node = self.get(nodes, number)?.clone();
        let is_leaf = level == self.height;
        match node {
            Node::Leaf(mut records) if is_leaf => {
                let Err(at) = records.binary_search(&record) else { return Ok((false, None)) };
                records.insert(at, record);
                let node = Node::Leaf(records);
                if node.bytes() <= BLOCK_SIZE {
                    self.put(number, node);
                    return Ok((true, None));
                }
                let Node::Leaf(mut left) = node else { unreachable!() };
                let mid = halves(&left, record_bytes);
                let right = left.split_off(mid);
                let first = right[0].clone();
                let new = self.take_node(nodes)?;
                self.put(number, Node::Leaf(left));
                self.put(new, Node::Leaf(right));
                Ok((true, Some((first, new))))
            }
            Node::Inner { mut children, mut keys } if !is_leaf => {
                self.expect_height(nodes, level + 1)?;
                let at = keys.partition_point(|k| *k <= record);
                let (inserted, split) = self.insert_into(nodes, children[at], level + 1, record)?;
                let Some((key, right)) = split else { return Ok((inserted, None)) };
                keys.insert(at, key);
                children.insert(at + 1, right);
                let node = Node::Inner { children, keys };
                if node.bytes() <= BLOCK_SIZE {
                    self.put(number, node);
                    return Ok((inserted, None));
                }
                let Node::Inner { mut children, mut keys } = node else { unreachable!() };
                let mid = halves(&keys, |k| record_bytes(k) + 4).max(1).min(keys.len() - 1);
                let right_keys = keys.split_off(mid + 1);
                let up = keys.pop().expect("a key at mid");
                let right_children = children.split_off(mid + 1);
                let new = self.take_node(nodes)?;
                self.put(number, Node::Inner { children, keys });
                self.put(new, Node::Inner { children: right_children, keys: right_keys });
                Ok((inserted, Some((up, new))))
            }
            _ => Err(nodes.corrupt(format!("node {number} is not what its place in the tree says"))),
        }
    }

    /// Takes `record` out; whether it was there.
    pub fn remove<N: Nodes>(&mut self, nodes: &mut N, record: &Record) -> Result<bool, N::Error> {
        let root = self.root;
        let removed = self.remove_from(nodes, root, 0, record)?;
        if removed {
            self.count = self.count.saturating_sub(1);
            self.dirty.insert(0);
        }
        // A root with one child left gives way to it.
        while self.height > 0 {
            let Node::Inner { children, keys } = self.get(nodes, self.root)?.clone() else { break };
            if !keys.is_empty() {
                break;
            }
            let old = self.root;
            self.root = children[0];
            self.height -= 1;
            self.give_node(old);
        }
        Ok(removed)
    }

    fn remove_from<N: Nodes>(&mut self, nodes: &mut N, number: u32, level: u16, record: &Record) -> Result<bool, N::Error> {
        let node = self.get(nodes, number)?.clone();
        let is_leaf = level == self.height;
        match node {
            Node::Leaf(mut records) if is_leaf => {
                let Ok(at) = records.binary_search(record) else { return Ok(false) };
                records.remove(at);
                self.put(number, Node::Leaf(records));
                Ok(true)
            }
            Node::Inner { children, keys } if !is_leaf => {
                self.expect_height(nodes, level + 1)?;
                let at = keys.partition_point(|k| k <= record);
                let removed = self.remove_from(nodes, children[at], level + 1, record)?;
                if removed && self.get(nodes, children[at])?.bytes() < LOW {
                    self.refill(nodes, number, at)?;
                }
                Ok(removed)
            }
            _ => Err(nodes.corrupt(format!("node {number} is not what its place in the tree says"))),
        }
    }

    /// Child `at` of the inner node `parent` has fallen under a quarter
    /// full: joined with a neighbour if both fit one node, else the two
    /// share their records evenly.
    fn refill<N: Nodes>(&mut self, nodes: &mut N, parent: u32, at: usize) -> Result<(), N::Error> {
        let Node::Inner { mut children, mut keys } = self.get(nodes, parent)?.clone() else { unreachable!() };
        let left_at = if at > 0 { at - 1 } else { at };
        let (left, right) = (children[left_at], children[left_at + 1]);
        let left_node = self.get(nodes, left)?.clone();
        let right_node = self.get(nodes, right)?.clone();
        match (left_node, right_node) {
            (Node::Leaf(mut a), Node::Leaf(b)) => {
                a.extend(b);
                if Node::Leaf(a.clone()).bytes() <= BLOCK_SIZE {
                    self.put(left, Node::Leaf(a));
                    self.give_node(right);
                    keys.remove(left_at);
                    children.remove(left_at + 1);
                } else {
                    let mid = halves(&a, record_bytes);
                    let b = a.split_off(mid);
                    keys[left_at] = b[0].clone();
                    self.put(left, Node::Leaf(a));
                    self.put(right, Node::Leaf(b));
                }
            }
            (Node::Inner { children: mut ac, keys: mut ak }, Node::Inner { children: bc, keys: bk }) => {
                ak.push(keys[left_at].clone());
                ak.extend(bk);
                ac.extend(bc);
                let joined = Node::Inner { children: ac, keys: ak };
                if joined.bytes() <= BLOCK_SIZE {
                    self.put(left, joined);
                    self.give_node(right);
                    keys.remove(left_at);
                    children.remove(left_at + 1);
                } else {
                    let Node::Inner { children: mut ac, keys: mut ak } = joined else { unreachable!() };
                    let mid = halves(&ak, |k| record_bytes(k) + 4).max(1).min(ak.len() - 2);
                    let bk = ak.split_off(mid + 1);
                    let up = ak.pop().expect("a key at mid");
                    let bc = ac.split_off(mid + 1);
                    keys[left_at] = up;
                    self.put(left, Node::Inner { children: ac, keys: ak });
                    self.put(right, Node::Inner { children: bc, keys: bk });
                }
            }
            _ => return Err(nodes.corrupt(format!("node {parent}'s children are not all of one level"))),
        }
        self.put(parent, Node::Inner { children, keys });
        Ok(())
    }

    /// The records whose keys are from `from` to `to`, both included
    /// (None: no bound), in order. Only the nodes that can hold them are
    /// read.
    pub fn range<N: Nodes>(&mut self, nodes: &mut N, from: Option<&[u8]>, to: Option<&[u8]>) -> Result<Vec<Record>, N::Error> {
        let mut found = Vec::new();
        // Walked with a list, not by a function calling itself: the
        // height bounds it, but a list is as simple.
        let mut to_visit = alloc::vec![(self.root, 0u16)];
        while let Some((number, level)) = to_visit.pop() {
            match self.get(nodes, number)?.clone() {
                Node::Leaf(records) if level == self.height => {
                    found.extend(records.into_iter().filter(|(k, _)| from.is_none_or(|f| k.as_slice() >= f) && to.is_none_or(|t| k.as_slice() <= t)));
                }
                Node::Inner { children, keys } if level < self.height => {
                    // Pushed last first, so they are visited in order.
                    for at in (0..children.len()).rev() {
                        let below = at == children.len() - 1 || from.is_none_or(|f| keys[at].0.as_slice() >= f);
                        let above = at == 0 || to.is_none_or(|t| keys[at - 1].0.as_slice() <= t);
                        if below && above {
                            to_visit.push((children[at], level + 1));
                        }
                    }
                }
                _ => return Err(nodes.corrupt(format!("node {number} is not what its place in the tree says"))),
            }
        }
        Ok(found)
    }

    /// Every record, checked as a tree: each node reached once, every
    /// leaf as deep, each record in its place and the count right; the
    /// free list free; and no node neither in the tree nor free. What
    /// `check` reads an index tree by.
    pub fn check_all<N: Nodes>(&mut self, nodes: &mut N) -> Result<Vec<Record>, N::Error> {
        let mut seen = BTreeSet::new();
        let mut found: Vec<Record> = Vec::new();
        // (node, level, lowest record allowed, record it must be under)
        let mut to_visit: Vec<(u32, u16, Option<Record>, Option<Record>)> = alloc::vec![(self.root, 0, None, None)];
        while let Some((number, level, low, high)) = to_visit.pop() {
            if !seen.insert(number) {
                return Err(nodes.corrupt(format!("node {number} is reached twice")));
            }
            let inside = |r: &Record| low.as_ref().is_none_or(|l| r >= l) && high.as_ref().is_none_or(|h| r < h);
            match self.get(nodes, number)?.clone() {
                Node::Leaf(records) if level == self.height => {
                    if !records.iter().all(inside) {
                        return Err(nodes.corrupt(format!("leaf {number} has a record outside its parent's bounds")));
                    }
                    if found.last().zip(records.first()).is_some_and(|(a, b)| a >= b) {
                        return Err(nodes.corrupt(format!("leaf {number}'s records are out of order with the one before")));
                    }
                    found.extend(records);
                }
                Node::Inner { children, keys } if level < self.height => {
                    if !keys.iter().all(inside) {
                        return Err(nodes.corrupt(format!("node {number} has a key outside its parent's bounds")));
                    }
                    for at in (0..children.len()).rev() {
                        let lo = if at == 0 { low.clone() } else { Some(keys[at - 1].clone()) };
                        let hi = if at == keys.len() { high.clone() } else { Some(keys[at].clone()) };
                        to_visit.push((children[at], level + 1, lo, hi));
                    }
                }
                _ => return Err(nodes.corrupt(format!("node {number} is not what its place in the tree says"))),
            }
        }
        if found.len() as u64 != self.count {
            return Err(nodes.corrupt(format!("the header says {} records, and the tree has {}", self.count, found.len())));
        }
        let mut next = self.free;
        while next != 0 {
            if !seen.insert(next) {
                return Err(nodes.corrupt(format!("free node {next} is in the tree, or on the free list twice")));
            }
            match self.get(nodes, next)? {
                Node::Free(after) => next = *after,
                _ => return Err(nodes.corrupt(format!("the free list names node {next}, which is not free"))),
            }
        }
        if seen.len() as u32 != self.nodes - 1 {
            return Err(nodes.corrupt(format!("{} of the tree's {} nodes are neither in it nor free", self.nodes - 1 - seen.len() as u32, self.nodes - 1)));
        }
        Ok(found)
    }
}

/// Whether an index file's bytes are a tree (version 12), not a list.
pub fn is_tree(bytes: &[u8]) -> bool {
    bytes.get(0..4).is_some_and(|m| u32::from_le_bytes(m.try_into().expect("4 bytes")) == MAGIC_TREE)
}

/// An index file read whole, either layout: its records checked (a
/// tree's as `check_all` checks them).
pub fn read_index(bytes: &[u8]) -> Result<crate::format::Index, String> {
    if !is_tree(bytes) {
        return crate::format::Index::parse(bytes);
    }
    let mut whole = Whole(bytes);
    let mut tree = Tree::open(&mut whole)?;
    let records = tree.check_all(&mut whole)?;
    Ok(crate::format::Index { name: tree.name, kind: tree.kind, records })
}

/// Only which attribute an index file of either layout is of, and its
/// type (repair, which makes its records again).
pub fn read_index_header(bytes: &[u8]) -> Result<(String, u32), String> {
    let index = if is_tree(bytes) {
        let tree = Tree::parse_header(bytes.get(..BLOCK_SIZE).ok_or("its header is cut short")?)?;
        return Ok((tree.name, tree.kind));
    } else {
        crate::format::Index::parse_header(bytes)?
    };
    Ok((index.name, index.kind))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::attribute_type::{INT32, STRING};
    use std::collections::BTreeSet as Set;

    /// A file of nodes in memory: what `written` gives, put back.
    #[derive(Default)]
    struct File(Vec<Block>);

    impl File {
        fn take(&mut self, tree: &mut Tree) {
            for (number, block) in tree.written() {
                let n = number as usize;
                if self.0.len() <= n {
                    self.0.resize(n + 1, empty_block());
                }
                self.0[n] = block;
            }
            self.0.truncate(tree.node_count() as usize);
        }
        fn bytes(&self) -> Vec<u8> {
            self.0.iter().flat_map(|b| b.iter().copied()).collect()
        }
    }

    impl Nodes for File {
        type Error = String;
        fn node(&mut self, number: u32) -> Result<Block, String> {
            self.0.get(number as usize).copied().ok_or_else(|| format!("no node {number}"))
        }
        fn corrupt(&self, why: String) -> String {
            why
        }
    }

    fn int(n: i32) -> Vec<u8> {
        crate::format::index_key(INT32, &n.to_le_bytes()).unwrap()
    }

    /// A small random number generator, the same every run.
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    #[test]
    fn records_put_in_and_taken_out_at_random_are_what_a_set_says() {
        let mut rng = Rng(0x7a51);
        let mut tree = Tree::new("rating", INT32);
        let mut file = File::default();
        let mut model = Set::new();
        for round in 0..20_000 {
            let record = (int((rng.next() % 3000) as i32 - 1500), (rng.next() % 50 + 1) as u32);
            if rng.next() % 3 == 0 {
                assert_eq!(tree.remove(&mut file, &record).unwrap(), model.remove(&record));
            } else {
                assert_eq!(tree.insert(&mut file, record.clone()).unwrap(), model.insert(record));
            }
            // Written and opened again now and then, as a commit does:
            // what was written is all it reads.
            if round % 997 == 0 {
                file.take(&mut tree);
                tree = Tree::open(&mut file).unwrap();
                let all = tree.check_all(&mut file).unwrap();
                assert_eq!(all, model.iter().cloned().collect::<Vec<_>>());
            }
        }
        file.take(&mut tree);
        let mut tree = Tree::open(&mut Whole(&file.bytes())).unwrap();
        assert_eq!(tree.check_all(&mut Whole(&file.bytes())).unwrap(), model.iter().cloned().collect::<Vec<_>>());
        assert!(tree.height > 0, "20000 changes made more than one leaf");
        let (from, to) = (int(-10), int(10));
        let want: Vec<Record> = model.iter().filter(|(k, _)| *k >= from && *k <= to).cloned().collect();
        assert_eq!(tree.range(&mut Whole(&file.bytes()), Some(&from), Some(&to)).unwrap(), want);
    }

    #[test]
    fn long_text_keys_split_and_join_inner_nodes_too() {
        let mut rng = Rng(99);
        let mut tree = Tree::new("subject", STRING);
        let mut file = File::default();
        let mut model = Set::new();
        let key = |n: u64| {
            let mut k = format!("{n:08}").into_bytes();
            k.resize(200, b'x');
            k
        };
        for n in 0..3000u64 {
            let record = (key(rng.next() % 100_000), (n % 7 + 1) as u32);
            assert_eq!(tree.insert(&mut file, record.clone()).unwrap(), model.insert(record));
        }
        assert!(tree.height >= 2, "200-byte keys: about 19 to a leaf, so inner nodes split too");
        file.take(&mut tree);
        let mut tree = Tree::open(&mut file).unwrap();
        let grown = tree.node_count();
        // Most taken out again: nodes join, and go on the free list.
        let all: Vec<Record> = model.iter().cloned().collect();
        for record in all.iter().skip(1).step_by(1).take(2900) {
            assert!(tree.remove(&mut file, record).unwrap());
            model.remove(record);
        }
        file.take(&mut tree);
        let mut tree = Tree::open(&mut file).unwrap();
        assert_eq!(tree.check_all(&mut file).unwrap(), model.iter().cloned().collect::<Vec<_>>());
        assert!(tree.free != 0, "joined nodes are free");
        // New records take the free nodes before the file grows.
        for n in 0..2000u64 {
            let record = (key(200_000 + n), 1);
            tree.insert(&mut file, record.clone()).unwrap();
            model.insert(record);
        }
        file.take(&mut tree);
        assert!(tree.node_count() <= grown, "free nodes given out again: {} after {grown}", tree.node_count());
        let mut tree = Tree::open(&mut file).unwrap();
        assert_eq!(tree.check_all(&mut file).unwrap(), model.iter().cloned().collect::<Vec<_>>());
    }

    #[test]
    fn a_change_writes_only_the_nodes_it_changed() {
        let records = (0..5000).map(|n| (int(n), 1));
        let mut tree = Tree::from_records("rating", INT32, records);
        let mut file = File::default();
        file.take(&mut tree);
        assert!(tree.node_count() > 20);
        let mut tree = Tree::open(&mut file).unwrap();
        tree.insert(&mut file, (int(2500), 2)).unwrap();
        let written = tree.written();
        assert_eq!(written.len(), 2, "the header and one leaf: {:?}", written.iter().map(|w| w.0).collect::<Vec<_>>());
        assert!(tree.written().is_empty() && !tree.changed());
        assert!(!tree.insert(&mut file, (int(1), 1)).unwrap() && !tree.changed(), "a record there already changes nothing");
    }

    #[test]
    fn emptied_it_is_one_leaf_again() {
        let mut tree = Tree::from_records("rating", INT32, (0..3000).map(|n| (int(n), 1)));
        let mut file = File::default();
        file.take(&mut tree);
        for n in 0..3000 {
            assert!(tree.remove(&mut file, &(int(n), 1)).unwrap());
        }
        assert!(tree.is_empty() && tree.height == 0);
        assert!(!tree.remove(&mut file, &(int(0), 1)).unwrap());
        file.take(&mut tree);
        let mut tree = Tree::open(&mut file).unwrap();
        assert_eq!(tree.check_all(&mut file).unwrap(), Vec::new());
        assert_eq!(tree.range(&mut file, None, None).unwrap(), Vec::new());
    }

    #[test]
    fn a_tree_that_is_not_one_is_refused_and_says_why() {
        let mut tree = Tree::from_records("rating", INT32, (0..2000).map(|n| (int(n), 1)));
        let mut file = File::default();
        file.take(&mut tree);
        let good = file.bytes();
        assert!(is_tree(&good) && !is_tree(b"JIX1") && !is_tree(b""));
        let refused = |bytes: &[u8]| -> String {
            let mut whole = Whole(bytes);
            match Tree::open(&mut whole) {
                Err(why) => why,
                Ok(mut tree) => tree.check_all(&mut whole).unwrap_err(),
            }
        };
        let mut bad = good.clone();
        bad[4..8].copy_from_slice(&attribute_type::RAW.to_le_bytes());
        assert!(refused(&bad).contains("not indexed"));
        let mut bad = good.clone();
        bad[16..24].copy_from_slice(&7u64.to_le_bytes());
        assert!(refused(&bad).contains("the header says 7 records"));
        let mut bad = good.clone();
        bad[24..28].copy_from_slice(&(tree.node_count() + 1).to_le_bytes());
        assert!(refused(&bad).contains("past the end") || refused(&bad).contains("neither in it nor free"));
        // A leaf's two records swapped.
        let leaf = (1..tree.node_count()).find(|&n| good[n as usize * BLOCK_SIZE] == LEAF).unwrap() as usize * BLOCK_SIZE;
        let mut bad = good.clone();
        let one = 2 + 4 + 4;
        let (a, b) = (leaf + NODE_HEAD, leaf + NODE_HEAD + one);
        let first: Vec<u8> = bad[a..a + one].to_vec();
        bad.copy_within(b..b + one, a);
        bad[b..b + one].copy_from_slice(&first);
        assert!(refused(&bad).contains("out of order"));
        // A key of the wrong size for an int32.
        let mut bad = good.clone();
        bad[leaf + NODE_HEAD] = 3;
        assert!(refused(&bad).contains("cannot hold") || refused(&bad).contains("out of order"));
        let mut bad = good.clone();
        bad[leaf] = 9;
        assert!(refused(&bad).contains("of kind 9"));
        let mut bad = good.clone();
        bad[0] = b'X';
        assert_eq!(refused(&bad), "not an index tree");
    }

    #[test]
    fn a_tree_whose_nodes_are_put_together_wrongly_is_refused_and_says_where() {
        let mut tree = Tree::from_records("rating", INT32, (0..2000).map(|n| (int(n), 1)));
        let mut file = File::default();
        file.take(&mut tree);
        let good = file.bytes();
        let header = Tree::parse_header(&good[..BLOCK_SIZE]).unwrap();
        assert!(header.height >= 1, "a tree of inner nodes and leaves");
        let root = header.root as usize;
        let block_of = |bytes: &[u8], n: usize| -> Block { bytes[n * BLOCK_SIZE..(n + 1) * BLOCK_SIZE].try_into().unwrap() };
        let node_of = |bytes: &[u8], n: usize| Node::parse(n as u32, &block_of(bytes, n), INT32).unwrap();
        let Node::Inner { children, keys } = node_of(&good, root) else { panic!("the root is inner") };
        let refused = |bytes: &[u8]| -> String {
            let mut whole = Whole(bytes);
            match Tree::open(&mut whole) {
                Err(why) => why,
                Ok(mut tree) => tree.check_all(&mut whole).unwrap_err(),
            }
        };
        // The root written again as `node`.
        let with_root = |node: Node| {
            let mut bad = good.clone();
            bad[root * BLOCK_SIZE..(root + 1) * BLOCK_SIZE].copy_from_slice(&node.to_block());
            bad
        };
        let header_with = |at: usize, bytes: &[u8]| {
            let mut bad = good.clone();
            bad[at..at + bytes.len()].copy_from_slice(bytes);
            bad
        };
        // The header: a name of none; a root of 0.
        assert_eq!(refused(&header_with(14, &0u16.to_le_bytes())), "its attribute's name is not one");
        assert!(refused(&header_with(8, &0u32.to_le_bytes())).starts_with("a header that cannot be: root 0"));
        // A height one more than the tree's: its leaves are not at the
        // level its inner nodes say.
        let taller = header_with(12, &(header.height + 1).to_le_bytes());
        assert!(refused(&taller).contains("is not what its place in the tree says"), "{}", refused(&taller));
        // The root: no keys; keys out of order; a child twice; a child
        // past the tree's nodes; the root its own child; two children
        // swapped (their records outside the bounds the keys set).
        let mut no_keys = with_root(Node::Inner { children: children.clone(), keys: keys.clone() });
        no_keys[root * BLOCK_SIZE + 2..root * BLOCK_SIZE + 4].copy_from_slice(&0u16.to_le_bytes());
        assert_eq!(refused(&no_keys), format!("inner node {root} has no keys"));
        let mut swapped_keys = keys.clone();
        swapped_keys.swap(0, 1);
        assert_eq!(refused(&with_root(Node::Inner { children: children.clone(), keys: swapped_keys })), format!("node {root}'s keys are out of order"));
        let mut twice = children.clone();
        twice[1] = twice[0];
        assert_eq!(refused(&with_root(Node::Inner { children: twice, keys: keys.clone() })), format!("node {} is reached twice", children[0]));
        let mut past = children.clone();
        past[0] = header.nodes + 5;
        assert!(refused(&with_root(Node::Inner { children: past, keys: keys.clone() })).contains(&format!("a node {}, past the tree's", header.nodes + 5)));
        let mut itself = children.clone();
        itself[0] = root as u32;
        assert!(refused(&with_root(Node::Inner { children: itself, keys: keys.clone() })).contains("reached twice"));
        let mut crossed = children.clone();
        crossed.swap(0, 1);
        let why = refused(&with_root(Node::Inner { children: crossed, keys: keys.clone() }));
        assert!(why.contains("outside its parent's bounds"), "{why}");
        // The free list naming a node in the tree.
        let why = refused(&header_with(28, &children[0].to_le_bytes()));
        assert!(why.contains(&format!("free node {} is in the tree", children[0])), "{why}");
        // A node made free while the root still names it.
        let mut bad = good.clone();
        let leaf = children[0] as usize;
        bad[leaf * BLOCK_SIZE..(leaf + 1) * BLOCK_SIZE].copy_from_slice(&Node::Free(0).to_block());
        assert!(refused(&bad).contains(&format!("node {leaf} is not what its place in the tree says")));
        assert_eq!(Node::Free(0).bytes(), NODE_HEAD + 4);
        assert_eq!(tree.len(), 2000);
    }
}
