//! A directory's index changed as a B+ tree (ntfs-3): a name put in, its
//! node split when it is full (the root made a "large index" with blocks
//! when it no longer fits in its record); a name taken out, a node that
//! would be left empty filled from a sibling or merged with it, a name in
//! a node that leads down replaced by the name before it.
//!
//! Each change is planned whole in memory first - every node's new
//! entries, the blocks to take and to free, the directory's record with
//! its root, its $INDEX_ALLOCATION and its $I30 bitmap - and checked to
//! fit; only then is anything written, in this order:
//!
//! 1. clusters for a grown $INDEX_ALLOCATION (or block bitmap), marked
//!    in $Bitmap;
//! 2. new blocks (nothing points at them yet); a block bitmap in clusters
//!    of its own, with the new blocks' bits;
//! 3. the directory's record (the root, the allocation, the block bitmap
//!    with the new blocks' bits) and the blocks that changed, each after
//!    every node that gains what it loses (`order`): a name moved up goes
//!    in above first, a name moved down goes in below first;
//! 4. the bits of blocks no longer used, cleared.
//!
//! A cut between leaves names twice (one node already has what another
//! still holds) or a block taken that nothing points at - never a name
//! lost, never a block marked free that a node still names. chkdsk tidies
//! both; ntfs-3g mounts and reads either.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;

use crate::data::Run;
use crate::record::{fixup, Record};
use crate::write::{encode_runs, find_attribute, put16, put32, put64, splice, unfix};
use crate::{u16_at, u32_at, u64_at, Device, Error, Ntfs, AT_BITMAP, AT_INDEX_ALLOCATION, AT_INDEX_ROOT};

pub(crate) const I30: [u16; 4] = [b'$' as u16, b'I' as u16, b'3' as u16, b'0' as u16];
const ENTRY_NODE: u16 = 0x1;
const ENTRY_END: u16 = 0x2;
/// An index block's header: its update sequence array at 0x28; the node
/// header at 0x18.
const BLOCK_HEADER: usize = 0x18;
/// How deep a tree is walked: far past any real one.
const DEPTH_MAX: usize = 32;
/// The biggest block bitmap read: 8 million blocks, 32 GiB of index.
const BITMAP_MAX: u64 = 1 << 20;

/// An entry of a node: a name's file and key, or (no key) the node's
/// last; and the node below it, if any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ent {
    pub(crate) reference: u64,
    pub(crate) key: Vec<u8>,
    pub(crate) child: Option<u64>,
}

impl Ent {
    fn end(child: Option<u64>) -> Ent {
        Ent { reference: 0, key: Vec::new(), child }
    }

    fn is_end(&self) -> bool {
        self.key.is_empty()
    }

    fn length(&self) -> usize {
        ((16 + self.key.len() + 7) & !7) + if self.child.is_some() { 8 } else { 0 }
    }

    /// Its name's UTF-16, from its $FILE_NAME key.
    fn units(&self) -> Result<Vec<u16>, Error> {
        let k = &self.key;
        if k.len() < 0x42 || 0x42 + 2 * usize::from(k[0x40]) > k.len() {
            return Err(Error::Corrupt("an index entry's file name is not within it"));
        }
        Ok(k[0x42..0x42 + 2 * usize::from(k[0x40])].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect())
    }
}

fn encode(ents: &[Ent]) -> Vec<u8> {
    let mut out = Vec::new();
    for e in ents {
        let at = out.len();
        out.resize(at + e.length(), 0);
        put64(&mut out, at, e.reference);
        put16(&mut out, at + 8, e.length() as u16);
        put16(&mut out, at + 10, e.key.len() as u16);
        let flags = if e.is_end() { ENTRY_END } else { 0 } | if e.child.is_some() { ENTRY_NODE } else { 0 };
        put16(&mut out, at + 12, flags);
        out[at + 16..at + 16 + e.key.len()].copy_from_slice(&e.key);
        if let Some(vcn) = e.child {
            let end = at + e.length();
            put64(&mut out, end - 8, vcn);
        }
    }
    out
}

fn bytes_of(ents: &[Ent]) -> usize {
    ents.iter().map(Ent::length).sum()
}

/// The entries of the node whose header is at `header` in `b`.
fn parse(b: &[u8], header: usize) -> Result<Vec<Ent>, Error> {
    if header + 16 > b.len() {
        return Err(Error::Corrupt("an index node's header is past its end"));
    }
    let mut at = header + u32_at(b, header) as usize;
    let end = header + u32_at(b, header + 4) as usize;
    if end > b.len() {
        return Err(Error::Corrupt("an index node's entries are not within it"));
    }
    let mut out = Vec::new();
    loop {
        if at + 16 > end {
            return Err(Error::Corrupt("an index node has no last entry"));
        }
        let length = usize::from(u16_at(b, at + 8));
        let key_length = usize::from(u16_at(b, at + 10));
        let flags = u16_at(b, at + 12);
        if length < 16 || length % 8 != 0 || at + length > end || 16 + key_length > length {
            return Err(Error::Corrupt("an index entry's length is not one it can have"));
        }
        let child = if flags & ENTRY_NODE != 0 {
            if length < 24 {
                return Err(Error::Corrupt("an index entry has no room for the node below it"));
            }
            Some(u64_at(b, at + length - 8))
        } else {
            None
        };
        if flags & ENTRY_END != 0 {
            out.push(Ent::end(child));
            return Ok(out);
        }
        out.push(Ent { reference: u64_at(b, at), key: b[at + 16..at + 16 + key_length].to_vec(), child });
        at += length;
        if out.len() > b.len() / 16 {
            return Err(Error::Corrupt("an index node holds more entries than it has room for"));
        }
    }
}

/// What a directory's index is like: how deep (0, its root only), how
/// many blocks, how many names its root holds, and whether its block
/// bitmap is in its record (or in clusters of its own, a big directory's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shape {
    pub depth: usize,
    pub blocks: usize,
    pub root_names: usize,
    pub bitmap_in_record: bool,
}

/// A node: the root (in the directory's record) or a block by its VCN.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Node {
    Root,
    Block(u64),
}

/// A change to one directory's index, planned whole before anything is
/// written.
struct Plan {
    directory: u64,
    record: Record,
    /// Each node read or changed: its entries as they will be, and its
    /// depth (root 0).
    nodes: BTreeMap<Node, (Vec<Ent>, usize)>,
    /// The nodes changed: only these are written.
    dirty: BTreeSet<Node>,
    /// Blocks taken here (written first), and given back (freed last).
    new: BTreeSet<u64>,
    freed: BTreeSet<u64>,
    /// The allocation: its runs, its bytes, the block bitmap, and the
    /// clusters taken for it here.
    runs: Vec<Run>,
    allocated: u64,
    bitmap: Vec<u8>,
    clusters: Vec<(u64, u64)>,
    /// Whether the directory has an allocation yet.
    has_allocation: bool,
    /// The block bitmap's clusters and their bytes, if it is not in the
    /// record (a big directory's); and whether this plan moved it out.
    bitmap_runs: Option<Vec<Run>>,
    bitmap_allocated: u64,
    bitmap_moved: bool,
    /// Each node read: its entries as they are on the disk.
    old: BTreeMap<Node, Vec<Ent>>,
}

impl<D: Device> Ntfs<D> {
    fn vcn_shift(&self) -> u32 {
        if (1usize << self.cluster_shift) <= self.index_block_size {
            self.cluster_shift
        } else {
            9
        }
    }

    fn plan(&mut self, directory: u64) -> Result<Plan, Error> {
        let record = self.record(directory)?;
        if !record.directory {
            return Err(Error::NotDirectory);
        }
        if find_attribute(&record.bytes, crate::AT_ATTRIBUTE_LIST, &[]).is_some() {
            return Err(Error::NotWritten("a directory whose attributes are in more than one record"));
        }
        let (runs, allocated, has_allocation) = match find_attribute(&record.bytes, AT_INDEX_ALLOCATION, &I30) {
            Some((at, _)) => {
                if record.bytes[at + 8] == 0 {
                    return Err(Error::Corrupt("a directory's index allocation is in its record"));
                }
                if u64_at(&record.bytes, at + 0x10) != 0 {
                    return Err(Error::NotWritten("a directory index in more than one record"));
                }
                (self.data_runs(&record, AT_INDEX_ALLOCATION, &I30)?, u64_at(&record.bytes, at + 0x30), true)
            }
            None => (Vec::new(), 0, false),
        };
        let (bitmap, bitmap_runs, bitmap_allocated) = match find_attribute(&record.bytes, AT_BITMAP, &I30) {
            Some((at, _)) if record.bytes[at + 8] == 0 => {
                let value = at + usize::from(u16_at(&record.bytes, at + 0x14));
                (record.bytes[value..value + u32_at(&record.bytes, at + 0x10) as usize].to_vec(), None, 0)
            }
            Some((at, _)) => {
                // In clusters of its own (a big directory's).
                if u64_at(&record.bytes, at + 0x10) != 0 {
                    return Err(Error::NotWritten("a directory block bitmap in more than one record"));
                }
                let (allocated, size, initialized) = (u64_at(&record.bytes, at + 0x28), u64_at(&record.bytes, at + 0x30), u64_at(&record.bytes, at + 0x38));
                if size > BITMAP_MAX || initialized > size || size > allocated {
                    return Err(Error::Corrupt("a directory's block bitmap is not a size it can be"));
                }
                let runs = self.data_runs(&record, AT_BITMAP, &I30)?;
                let mut bits = vec![0u8; size as usize];
                self.read_runs(&runs, 0, &mut bits[..initialized as usize])?;
                (bits, Some(runs), allocated)
            }
            None if has_allocation => return Err(Error::Corrupt("a directory has blocks but no block bitmap")),
            None => (Vec::new(), None, 0),
        };
        Ok(Plan {
            directory,
            record,
            nodes: BTreeMap::new(),
            dirty: BTreeSet::new(),
            new: BTreeSet::new(),
            freed: BTreeSet::new(),
            runs,
            allocated,
            bitmap,
            clusters: Vec::new(),
            has_allocation,
            bitmap_runs,
            bitmap_allocated,
            bitmap_moved: false,
            old: BTreeMap::new(),
        })
    }

    /// A node's entries: as planned, or as on the disk.
    fn entries(&mut self, plan: &mut Plan, node: Node, depth: usize) -> Result<Vec<Ent>, Error> {
        if let Some((ents, _)) = plan.nodes.get(&node) {
            return Ok(ents.clone());
        }
        let ents = match node {
            Node::Root => {
                let (at, _) = find_attribute(&plan.record.bytes, AT_INDEX_ROOT, &I30).ok_or(Error::Corrupt("a directory has no index root"))?;
                let value = at + usize::from(u16_at(&plan.record.bytes, at + 0x14));
                parse(&plan.record.bytes, value + 0x10)?
            }
            Node::Block(vcn) => {
                let mut block = vec![0u8; self.index_block_size];
                let place = self.read_runs(&plan.runs, vcn << self.vcn_shift(), &mut block)?;
                if &block[..4] != b"INDX" || fixup(&mut block).is_err() {
                    return Err(Error::Torn("an index block", place));
                }
                if u64_at(&block, 0x10) != vcn {
                    return Err(Error::Corrupt("an index block is not where its index says"));
                }
                parse(&block, BLOCK_HEADER)?
            }
        };
        plan.nodes.insert(node, (ents.clone(), depth));
        plan.old.insert(node, ents.clone());
        Ok(ents)
    }

    fn set(plan: &mut Plan, node: Node, ents: Vec<Ent>, depth: usize) {
        plan.nodes.insert(node, (ents, depth));
        plan.dirty.insert(node);
    }

    /// Where `key` falls in `ents`: the first entry after it (or the
    /// last), comparing names as NTFS orders them.
    fn position(&self, ents: &[Ent], units: &[u16]) -> Result<usize, Error> {
        let upper: Vec<u16> = units.iter().map(|&u| self.up(u)).collect();
        for (i, e) in ents.iter().enumerate() {
            if e.is_end() {
                return Ok(i);
            }
            let theirs = e.units()?;
            let their_upper: Vec<u16> = theirs.iter().map(|&u| self.up(u)).collect();
            if upper.cmp(&their_upper).then_with(|| units.cmp(&theirs[..])) == Ordering::Less {
                return Ok(i);
            }
        }
        Err(Error::Corrupt("an index node has no last entry"))
    }

    /// A block free in the plan: a bit clear in the bitmap, the
    /// allocation grown by a block (or a cluster) if there is none.
    fn take_block(&mut self, plan: &mut Plan) -> Result<u64, Error> {
        let shift = self.vcn_shift();
        let per_block = (self.index_block_size >> shift) as u64;
        let blocks = plan.allocated / self.index_block_size as u64;
        let free = (0..blocks).find(|&b| plan.bitmap.get((b / 8) as usize).is_some_and(|byte| byte & (1 << (b % 8)) == 0) && !plan.new.contains(&(b * per_block)));
        let block = match free {
            Some(b) => b,
            None => {
                // One more block's worth of clusters (a cluster at least).
                let cluster = 1u64 << self.cluster_shift;
                let bytes = (self.index_block_size as u64).max(cluster);
                let near = plan.runs.last().and_then(|r| r.lcn.map(|l| l + r.length)).unwrap_or(0);
                let pieces = self.take_clusters(plan, bytes / cluster, near)?;
                let mut vcn = plan.runs.last().map_or(0, |r| r.vcn + r.length);
                for (lcn, n) in pieces {
                    match plan.runs.last_mut() {
                        Some(last) if last.lcn.is_some_and(|l| l + last.length == lcn) => last.length += n,
                        _ => plan.runs.push(Run { vcn, length: n, lcn: Some(lcn) }),
                    }
                    vcn += n;
                }
                plan.allocated += bytes;
                blocks
            }
        };
        let byte = (block / 8) as usize;
        if plan.bitmap.len() <= byte {
            plan.bitmap.resize((byte + 8) & !7, 0);
        }
        plan.bitmap[byte] |= 1 << (block % 8);
        let vcn = block * per_block;
        plan.new.insert(vcn);
        Ok(vcn)
    }

    /// `count` clusters free on the disk and not yet taken by this plan:
    /// taken (marked when the plan is written), near `near` if they can be.
    fn take_clusters(&mut self, plan: &mut Plan, count: u64, near: u64) -> Result<Vec<(u64, u64)>, Error> {
        let taken: Vec<(u64, u64)> = plan.clusters.clone();
        let pieces = self.find_free(count + taken.iter().map(|t| t.1).sum::<u64>(), near)?;
        let mut want = count;
        let mut out = Vec::new();
        for (lcn, length) in pieces {
            // The piece less what this plan has taken already (free on the
            // disk still: they are marked when it is written).
            let mut parts = vec![(lcn, lcn + length)];
            for &(l, k) in &taken {
                parts = parts.into_iter().flat_map(|(a, b)| [(a, b.min(l)), (a.max(l + k), b)]).filter(|(a, b)| a < b).collect();
            }
            for (a, b) in parts {
                if want == 0 {
                    break;
                }
                let n = (b - a).min(want);
                out.push((a, n));
                plan.clusters.push((a, n));
                want -= n;
            }
        }
        if want > 0 {
            return Err(Error::Full);
        }
        Ok(out)
    }

    /// A block bitmap not in the record: clusters enough for its bytes.
    fn bitmap_clusters(&mut self, plan: &mut Plan) -> Result<(), Error> {
        let Some(runs) = plan.bitmap_runs.as_ref() else { return Ok(()) };
        let cluster = 1u64 << self.cluster_shift;
        let need = (((plan.bitmap.len() + 7) & !7).max(8)) as u64;
        let mut runs = runs.clone();
        while plan.bitmap_allocated < need {
            let near = runs.last().and_then(|r| r.lcn.map(|l| l + r.length)).unwrap_or(0);
            let vcn = runs.last().map_or(0, |r| r.vcn + r.length);
            for (lcn, n) in self.take_clusters(plan, 1, near)? {
                match runs.last_mut() {
                    Some(last) if last.lcn.is_some_and(|l| l + last.length == lcn) => last.length += n,
                    _ => runs.push(Run { vcn, length: n, lcn: Some(lcn) }),
                }
                plan.bitmap_allocated += n * cluster;
            }
        }
        plan.bitmap_runs = Some(runs);
        Ok(())
    }

    /// The directory's record as the plan has it (`compose`); its block
    /// bitmap moved out of the record into clusters of its own if only
    /// that makes it fit. None if nothing does.
    fn fit(&mut self, plan: &mut Plan, root: &[Ent], touch: Option<u64>) -> Result<Option<Vec<u8>>, Error> {
        self.bitmap_clusters(plan)?;
        if let Some(bytes) = self.compose(plan, root, touch) {
            return Ok(Some(bytes));
        }
        if plan.bitmap_runs.is_some() || !(plan.has_allocation || !plan.new.is_empty()) {
            return Ok(None);
        }
        let clusters = plan.clusters.len();
        plan.bitmap_runs = Some(Vec::new());
        plan.bitmap_allocated = 0;
        let out = match self.bitmap_clusters(plan) {
            Ok(()) => self.compose(plan, root, touch),
            Err(Error::Full) => None,
            Err(e) => return Err(e),
        };
        if out.is_none() {
            // As it was: in the record.
            plan.clusters.truncate(clusters);
            plan.bitmap_runs = None;
            plan.bitmap_allocated = 0;
        } else {
            plan.bitmap_moved = true;
        }
        Ok(out)
    }

    fn give_block(&self, plan: &mut Plan, vcn: u64) {
        let per_block = (self.index_block_size >> self.vcn_shift()) as u64;
        plan.freed.insert(vcn);
        plan.nodes.remove(&Node::Block(vcn));
        plan.dirty.remove(&Node::Block(vcn));
        let block = vcn / per_block;
        if let Some(byte) = plan.bitmap.get_mut((block / 8) as usize) {
            *byte &= !(1 << (block % 8));
        }
    }

    /// The most a block's entries may take.
    fn block_room(&self) -> usize {
        let count = self.index_block_size / 512 + 1;
        self.index_block_size - ((0x28 + 2 * count + 7) & !7)
    }

    // ---- putting a name in ---------------------------------------------------

    /// Puts an entry for `reference` with the $FILE_NAME `key` into
    /// directory `directory`'s index.
    pub(crate) fn index_insert(&mut self, directory: u64, reference: u64, key: &[u8], touch: Option<u64>) -> Result<(), Error> {
        let mut plan = self.plan(directory)?;
        let new = Ent { reference, key: key.to_vec(), child: None };
        let units = new.units()?;
        // Down to the leaf it falls in, minding the way.
        let mut path: Vec<(Node, usize)> = Vec::new();
        let mut node = Node::Root;
        for depth in 0..=DEPTH_MAX {
            let ents = self.entries(&mut plan, node, depth)?;
            let i = self.position(&ents, &units)?;
            path.push((node, i));
            match ents[i].child {
                Some(vcn) => node = Node::Block(vcn),
                None => break,
            }
            if depth == DEPTH_MAX {
                return Err(Error::Corrupt("a directory's index is deeper than any"));
            }
        }
        // Up again: each node given its entry, split while it is full.
        let mut carry = new;
        while let Some((node, i)) = path.pop() {
            let depth = path.len();
            let mut ents = self.entries(&mut plan, node, depth)?;
            ents.insert(i, carry);
            match node {
                Node::Root => {
                    if self.fit(&mut plan, &ents, touch)?.is_some() {
                        Self::set(&mut plan, Node::Root, ents, 0);
                    } else {
                        // The root's entries into a block of their own;
                        // the root, its last entry only, leading to it.
                        let vcn = self.take_block(&mut plan)?;
                        if bytes_of(&ents) > self.block_room() {
                            return Err(Error::NotWritten("a directory root too full to move into a block"));
                        }
                        // Everything below is one level deeper now.
                        for (_, (_, d)) in plan.nodes.iter_mut() {
                            *d += 1;
                        }
                        Self::set(&mut plan, Node::Block(vcn), ents, 1);
                        Self::set(&mut plan, Node::Root, vec![Ent::end(Some(vcn))], 0);
                    }
                    break;
                }
                Node::Block(vcn) => {
                    if bytes_of(&ents) <= self.block_room() {
                        Self::set(&mut plan, node, ents, depth);
                        break;
                    }
                    // Split at the middle by bytes: the middle entry goes
                    // up, leading to the left half; the right half to a new
                    // block, which the parent's entry now leads to.
                    let real = ents.len() - 1;
                    if real < 3 {
                        return Err(Error::NotWritten("an index block too full to split"));
                    }
                    // The middle: where the bytes before it reach half, one
                    // name at least on each side.
                    let total = bytes_of(&ents);
                    let mut sum = ents[0].length();
                    let mut m = 1;
                    while m < real - 1 && (sum + ents[m].length()) * 2 < total {
                        sum += ents[m].length();
                        m += 1;
                    }
                    let right_vcn = self.take_block(&mut plan)?;
                    let mut left: Vec<Ent> = ents[..m].to_vec();
                    left.push(Ent::end(ents[m].child));
                    let mut middle = ents[m].clone();
                    middle.child = Some(vcn);
                    let right: Vec<Ent> = ents[m + 1..].to_vec();
                    if bytes_of(&left) > self.block_room() || bytes_of(&right) > self.block_room() {
                        return Err(Error::NotWritten("an index block whose halves would not fit"));
                    }
                    Self::set(&mut plan, node, left, depth);
                    Self::set(&mut plan, Node::Block(right_vcn), right, depth);
                    // The parent's entry that led here now leads right.
                    let (parent, pi) = *path.last().ok_or(Error::Corrupt("an index block with no parent"))?;
                    let mut pents = self.entries(&mut plan, parent, depth - 1)?;
                    pents[pi].child = Some(right_vcn);
                    Self::set(&mut plan, parent, pents, depth - 1);
                    carry = middle;
                }
            }
        }
        self.carry_out(plan, touch)
    }

    // ---- taking a name out ---------------------------------------------------

    /// Takes the entry for record `number` with the name `key_name`
    /// ($FILE_NAME from byte 0x40) out of directory `directory`'s index.
    pub(crate) fn index_remove(&mut self, directory: u64, number: u64, key_name: &[u8], touch: Option<u64>) -> Result<(), Error> {
        let mut plan = self.plan(directory)?;
        let probe = {
            let mut k = vec![0u8; 0x40];
            k.extend_from_slice(key_name);
            Ent { reference: 0, key: k, child: None }
        };
        let units = probe.units()?;
        // Down to it: the entry itself, or the node it would be below.
        let mut path: Vec<(Node, usize)> = Vec::new();
        let mut node = Node::Root;
        let found = loop {
            let depth = path.len();
            if depth > DEPTH_MAX {
                return Err(Error::Corrupt("a directory's index is deeper than any"));
            }
            let ents = self.entries(&mut plan, node, depth)?;
            let here = ents.iter().position(|e| !e.is_end() && crate::record_of(e.reference) == number && e.key.len() >= 0x40 + key_name.len() && &e.key[0x40..0x40 + key_name.len()] == key_name);
            if let Some(i) = here {
                path.push((node, i));
                break true;
            }
            let i = self.position(&ents, &units)?;
            path.push((node, i));
            match ents[i].child {
                Some(vcn) => node = Node::Block(vcn),
                None => break false,
            }
        };
        if !found {
            return Err(Error::Corrupt("a file's name is not in its directory's index"));
        }
        let (node, i) = *path.last().expect("found");
        let depth = path.len() - 1;
        let mut ents = self.entries(&mut plan, node, depth)?;
        if let Some(child) = ents[i].child {
            // In a node that leads down: the name before it (the last in
            // the subtree to its left) takes its place.
            let mut down = Node::Block(child);
            loop {
                let d = path.len();
                let sub = self.entries(&mut plan, down, d)?;
                let last = sub.len() - 1;
                path.push((down, if sub[last].child.is_some() { last } else { last.saturating_sub(1) }));
                match sub[last].child {
                    Some(vcn) => down = Node::Block(vcn),
                    None => break,
                }
                if path.len() > DEPTH_MAX {
                    return Err(Error::Corrupt("a directory's index is deeper than any"));
                }
            }
            let (leaf, li) = *path.last().expect("a leaf");
            let leaf_depth = path.len() - 1;
            let leaf_ents = self.entries(&mut plan, leaf, leaf_depth)?;
            if leaf_ents[li].is_end() {
                return Err(Error::Corrupt("an index node below another holds no name"));
            }
            let before = leaf_ents[li].clone();
            ents[i] = Ent { reference: before.reference, key: before.key, child: Some(child) };
            self.must_fit(node, &ents)?;
            Self::set(&mut plan, node, ents, depth);
            self.remove_in_leaf(&mut plan, &path)?;
        } else {
            self.remove_in_leaf(&mut plan, &path)?;
        }
        self.shrink(&mut plan, touch)?;
        self.carry_out(plan, touch)
    }

    /// A root left leading to one block and holding no name of its own:
    /// the block's entries taken up into the root, if they fit in the
    /// record, and the block given back - the tree a level less deep.
    /// Written as any plan is: the record (the root with the names) before
    /// the block's bit is cleared, so a cut leaves a block that nothing
    /// points at, never a name lost.
    fn shrink(&mut self, plan: &mut Plan, touch: Option<u64>) -> Result<(), Error> {
        let root = self.entries(plan, Node::Root, 0)?;
        let [only] = &root[..] else { return Ok(()) };
        let Some(vcn) = only.child else { return Ok(()) };
        let below = self.entries(plan, Node::Block(vcn), 1)?;
        if self.compose(plan, &below, touch).is_none() {
            return Ok(());
        }
        self.give_block(plan, vcn);
        for (_, (_, d)) in plan.nodes.iter_mut() {
            *d = d.saturating_sub(1);
        }
        Self::set(plan, Node::Root, below, 0);
        Ok(())
    }

    fn must_fit(&self, node: Node, ents: &[Ent]) -> Result<(), Error> {
        match node {
            Node::Block(_) if bytes_of(ents) > self.block_room() => Err(Error::NotWritten("an index node with no room for the name that would move up")),
            _ => Ok(()),
        }
    }

    /// The entry at the end of `path` (in a leaf) taken out; a node left
    /// with no names mended (`mend`).
    fn remove_in_leaf(&mut self, plan: &mut Plan, path: &[(Node, usize)]) -> Result<(), Error> {
        let (leaf, li) = *path.last().expect("a leaf");
        let depth = path.len() - 1;
        let mut ents = self.entries(plan, leaf, depth)?;
        ents.remove(li);
        let empty = ents.len() == 1;
        Self::set(plan, leaf, ents, depth);
        if empty && leaf != Node::Root {
            self.mend(plan, path)?;
        }
        Ok(())
    }

    /// The node at the end of `path`, a block left with no names (its
    /// last entry only, perhaps leading down): a name lent it by a
    /// neighbour through their parent's entry between them, or it merged
    /// into the neighbour - and then the parent mended in turn, if that
    /// left it with none. Leaves and inner nodes alike; every leaf stays
    /// as deep as every other.
    fn mend(&mut self, plan: &mut Plan, path: &[(Node, usize)]) -> Result<(), Error> {
        let depth = path.len() - 1;
        let (node, _) = path[depth];
        let Node::Block(vcn) = node else { return Ok(()) };
        let ents = self.entries(plan, node, depth)?;
        let below = ents[0].child;
        let (parent, pi) = path[depth - 1];
        let mut pents = self.entries(plan, parent, depth - 1)?;
        if pents.len() == 1 {
            // Its parent's only way down (the root's: no other node has no
            // names): the parent leads to what it led to.
            if parent != Node::Root {
                return Err(Error::Corrupt("an index node with no names above another"));
            }
            self.give_block(plan, vcn);
            Self::set(plan, Node::Root, vec![Ent::end(below)], 0);
            return Ok(());
        }
        let right = pi + 1 < pents.len();
        let k = if right { pi } else { pi - 1 };
        let sibling_vcn = if right { pents[pi + 1].child } else { pents[k].child }.ok_or(Error::Corrupt("an index node's neighbour leads nowhere"))?;
        let mut sib = self.entries(plan, Node::Block(sibling_vcn), depth)?;
        let real = sib.len() - 1;
        if real == 0 {
            return Err(Error::Corrupt("an index node's neighbour holds no names"));
        }
        let sib_end = sib[real].child;
        if real >= 2 {
            // Borrow: the parent's entry between them comes down; the
            // neighbour's nearest name goes up in its place.
            let (new_node, lent) = if right {
                let lent = sib.remove(0);
                let down = Ent { reference: pents[k].reference, key: pents[k].key.clone(), child: below };
                (vec![down, Ent::end(lent.child)], lent)
            } else {
                let lent = sib.remove(real - 1);
                let last = sib.len() - 1;
                sib[last].child = lent.child;
                let down = Ent { reference: pents[k].reference, key: pents[k].key.clone(), child: sib_end };
                (vec![down, Ent::end(below)], lent)
            };
            pents[k] = Ent { reference: lent.reference, key: lent.key, child: pents[k].child };
            self.must_fit(parent, &pents)?;
            Self::set(plan, node, new_node, depth);
            Self::set(plan, Node::Block(sibling_vcn), sib, depth);
            Self::set(plan, parent, pents, depth - 1);
            return Ok(());
        }
        // Merge: the neighbour's one name and the parent's entry between
        // them in the neighbour; this node given back.
        let merged = if right {
            let down = Ent { reference: pents[k].reference, key: pents[k].key.clone(), child: below };
            vec![down, sib[0].clone(), Ent::end(sib_end)]
        } else {
            let down = Ent { reference: pents[k].reference, key: pents[k].key.clone(), child: sib_end };
            vec![sib[0].clone(), down, Ent::end(below)]
        };
        pents.remove(k);
        if !right {
            // The entry that led here leads to the neighbour now.
            pents[k].child = Some(sibling_vcn);
        }
        Self::set(plan, Node::Block(sibling_vcn), merged, depth);
        self.give_block(plan, vcn);
        let parent_empty = pents.len() == 1;
        Self::set(plan, parent, pents, depth - 1);
        if parent_empty && parent != Node::Root {
            self.mend(plan, &path[..depth])?;
        }
        Ok(())
    }

    /// Checks directory `number`'s index as a B+ tree: names in order
    /// (as NTFS orders them), every leaf as deep as every other, no block
    /// reached twice, each block's bit set in the block bitmap. Its depth
    /// and blocks.
    pub fn check_directory(&mut self, number: u64) -> Result<(usize, usize), Error> {
        let mut plan = self.plan(number)?;
        let mut leaves = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut last: Option<Vec<u16>> = None;
        self.check_node(&mut plan, Node::Root, 0, &mut leaves, &mut seen, &mut last)?;
        if leaves.len() > 1 {
            return Err(Error::Corrupt("a directory's leaves are not all as deep"));
        }
        let per_block = (self.index_block_size >> self.vcn_shift()) as u64;
        for &vcn in &seen {
            let block = vcn / per_block;
            if plan.bitmap.get((block / 8) as usize).is_none_or(|b| b & (1 << (block % 8)) == 0) {
                return Err(Error::Corrupt("a block in a directory's index is not marked in its bitmap"));
            }
        }
        Ok((leaves.into_iter().next().unwrap_or(0), seen.len()))
    }

    fn check_node(&mut self, plan: &mut Plan, node: Node, depth: usize, leaves: &mut BTreeSet<usize>, seen: &mut BTreeSet<u64>, last: &mut Option<Vec<u16>>) -> Result<(), Error> {
        if depth > DEPTH_MAX {
            return Err(Error::Corrupt("a directory's index is deeper than any"));
        }
        let ents = self.entries(plan, node, depth)?;
        let inner = ents[0].child.is_some();
        if ents.iter().any(|e| e.child.is_some() != inner) {
            return Err(Error::Corrupt("an index node both leads down and does not"));
        }
        if node != Node::Root && ents.len() < 2 {
            return Err(Error::Corrupt("an index block holds no names"));
        }
        if !inner {
            leaves.insert(depth);
        }
        for e in &ents {
            if let Some(vcn) = e.child {
                if !seen.insert(vcn) {
                    return Err(Error::Corrupt("a directory's index reaches one block twice"));
                }
                self.check_node(plan, Node::Block(vcn), depth + 1, leaves, seen, last)?;
            }
            if !e.is_end() {
                let units = e.units()?;
                if let Some(before) = last.as_ref() {
                    let up = |u: &[u16]| -> Vec<u16> { u.iter().map(|&x| self.up(x)).collect() };
                    if up(before).cmp(&up(&units)).then_with(|| before.as_slice().cmp(units.as_slice())) != Ordering::Less {
                        return Err(Error::Corrupt("a directory's names are not in order"));
                    }
                }
                *last = Some(units);
            }
        }
        Ok(())
    }

    // ---- writing a plan ------------------------------------------------------

    /// The directory's record with `root` as its index root, the plan's
    /// allocation and block bitmap, and (if `touch`) its times; None if
    /// it would not fit.
    fn compose(&self, plan: &Plan, root: &[Ent], touch: Option<u64>) -> Option<Vec<u8>> {
        let mut b = plan.record.bytes.clone();
        let large = root.iter().any(|e| e.child.is_some());
        // The root.
        let (at, length) = find_attribute(&b, AT_INDEX_ROOT, &I30)?;
        let value_at = usize::from(u16_at(&b, at + 0x14));
        let mut attr = b[at..at + value_at + 0x20].to_vec();
        let entries = encode(root);
        let header = value_at;
        put32(&mut attr, header + 0x10, 0x10);
        put32(&mut attr, header + 0x14, (0x10 + entries.len()) as u32);
        put32(&mut attr, header + 0x18, (0x10 + entries.len()) as u32);
        attr.truncate(header + 0x20);
        attr[header + 0x1C] = u8::from(large);
        attr.extend_from_slice(&entries);
        attr.resize((attr.len() + 7) & !7, 0);
        put32(&mut attr, 0x10, (0x20 + entries.len()) as u32);
        let total = attr.len() as u32;
        put32(&mut attr, 4, total);
        splice(&mut b, at, length, &attr)?;
        if plan.has_allocation || !plan.new.is_empty() {
            // The allocation: its runs and sizes.
            let next_id = u16_at(&b, 0x28);
            let (alloc_at, alloc_len, alloc_id) = match find_attribute(&b, AT_INDEX_ALLOCATION, &I30) {
                Some((a, l)) => (a, l, u16_at(&b, a + 0xE)),
                None => (insertion_point(&b, AT_INDEX_ALLOCATION), 0, next_id),
            };
            let alloc = named_non_resident(AT_INDEX_ALLOCATION, &I30, alloc_id, &plan.runs, plan.allocated, plan.allocated);
            splice(&mut b, alloc_at, alloc_len, &alloc)?;
            let next_id = if alloc_len == 0 { next_id + 1 } else { next_id };
            let (bitmap_at, bitmap_len, bitmap_id) = match find_attribute(&b, AT_BITMAP, &I30) {
                Some((a, l)) => (a, l, u16_at(&b, a + 0xE)),
                None => (insertion_point(&b, AT_BITMAP), 0, next_id),
            };
            let mut bits = plan.bitmap.clone();
            bits.resize(((bits.len() + 7) & !7).max(8), 0);
            let bitmap = match &plan.bitmap_runs {
                None => named_resident(AT_BITMAP, &I30, bitmap_id, &bits),
                Some(runs) => named_non_resident(AT_BITMAP, &I30, bitmap_id, runs, plan.bitmap_allocated, bits.len() as u64),
            };
            splice(&mut b, bitmap_at, bitmap_len, &bitmap)?;
            let next_id = if bitmap_len == 0 { next_id + 1 } else { next_id };
            put16(&mut b, 0x28, next_id);
        }
        if let Some(now) = touch {
            if let Some((si, _)) = find_attribute(&b, crate::AT_STANDARD_INFORMATION, &[]) {
                let value = si + usize::from(u16_at(&b, si + 0x14));
                put64(&mut b, value + 0x08, now);
                put64(&mut b, value + 0x10, now);
                put64(&mut b, value + 0x18, now);
            }
        }
        Some(b)
    }

    /// The order the changed nodes are written in: each after every node
    /// that gains what it loses - a name, or the way down to a block - so
    /// that at no cut is a name in no node the index reaches. A name moved
    /// up (a split, a name before another taken up) goes in above before
    /// it goes out below: the top first. A name moved down (a borrow, a
    /// merge) goes in below before it goes out above: the bottom first.
    /// What a block given back held is lost with the way down to it; what
    /// a new block holds is gained with the way down to it. Among nodes
    /// free to go, the top first. An order that cannot be had is refused,
    /// before anything is written.
    fn order(&self, plan: &Plan) -> Result<Vec<Node>, Error> {
        #[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
        enum Token {
            Name(u64, Vec<u8>),
            Down(u64),
        }
        fn tokens(ents: &[Ent], out: &mut BTreeSet<Token>) {
            for e in ents {
                if !e.is_end() {
                    out.insert(Token::Name(crate::record_of(e.reference), e.key.get(0x40..).unwrap_or(&[]).to_vec()));
                }
                if let Some(vcn) = e.child {
                    out.insert(Token::Down(vcn));
                }
            }
        }
        // What blocks given back held (and blocks given back below them);
        // what new blocks hold (and new blocks below them).
        fn below(plan: &Plan, ents: &[Ent], new: bool, out: &mut BTreeSet<Token>, depth: usize) {
            if depth > DEPTH_MAX {
                return;
            }
            for vcn in ents.iter().filter_map(|e| e.child) {
                let inner = if new {
                    plan.new.contains(&vcn).then(|| plan.nodes.get(&Node::Block(vcn)).map(|(e, _)| e)).flatten()
                } else {
                    plan.freed.contains(&vcn).then(|| plan.old.get(&Node::Block(vcn))).flatten()
                };
                if let Some(inner) = inner {
                    tokens(inner, out);
                    below(plan, inner, new, out, depth + 1);
                }
            }
        }
        let written: Vec<(usize, Node)> = plan.nodes.iter().filter(|(n, _)| plan.dirty.contains(n) && !matches!(n, Node::Block(v) if plan.new.contains(v))).map(|(n, (_, d))| (*d, *n)).collect();
        let mut gains = Vec::new();
        let mut losses = Vec::new();
        for &(_, node) in &written {
            let old = plan.old.get(&node).ok_or(Error::Corrupt("an index node changed that was not read"))?;
            let new = &plan.nodes[&node].0;
            let (mut was, mut will) = (BTreeSet::new(), BTreeSet::new());
            tokens(old, &mut was);
            below(plan, old, false, &mut was, 0);
            tokens(new, &mut will);
            below(plan, new, true, &mut will, 0);
            gains.push(will.difference(&was).cloned().collect::<BTreeSet<Token>>());
            losses.push(was.difference(&will).cloned().collect::<BTreeSet<Token>>());
        }
        // Kahn's: the top first among those free to go.
        let n = written.len();
        let after: Vec<Vec<usize>> = (0..n).map(|x| (0..n).filter(|&y| y != x && !gains[y].is_disjoint(&losses[x])).collect()).collect();
        let mut done = vec![false; n];
        let mut out = Vec::new();
        for _ in 0..n {
            let next = (0..n).filter(|&x| !done[x] && after[x].iter().all(|&y| done[y])).min_by_key(|&x| written[x]);
            let Some(x) = next else {
                return Err(Error::NotWritten("an index change with no order safe against a cut"));
            };
            done[x] = true;
            out.push(written[x].1);
        }
        Ok(out)
    }

    /// Writes the plan, in the order that a cut leaves names twice at
    /// worst, never lost (`order`).
    fn carry_out(&mut self, mut plan: Plan, touch: Option<u64>) -> Result<(), Error> {
        let root = plan.nodes.get(&Node::Root).map(|(ents, _)| ents.clone()).ok_or(Error::Corrupt("a directory's index root was not read"))?;
        let bytes = self.fit(&mut plan, &root, touch)?.ok_or(Error::NotWritten("a directory record with no room for its index root"))?;
        let per_block = (self.index_block_size >> self.vcn_shift()) as u64;
        let order = self.order(&plan)?;
        // The record carries the bits of new blocks and a grown allocation:
        // it goes before anything leads to them.
        let root_dirty = plan.dirty.contains(&Node::Root);
        if root_dirty && (!plan.new.is_empty() || !plan.clusters.is_empty()) && order.first() != Some(&Node::Root) {
            return Err(Error::NotWritten("an index change with no order safe against a cut"));
        }
        // 1. Clusters for the allocation.
        for &(lcn, n) in &plan.clusters {
            self.mark(lcn, n, true)?;
        }
        self.device.flush()?;
        // 2. New blocks.
        for &vcn in &plan.new {
            if let Some((ents, _)) = plan.nodes.get(&Node::Block(vcn)) {
                self.write_block(&plan.runs, vcn, ents, None)?;
            }
        }
        self.device.flush()?;
        // 2b. A block bitmap in clusters of its own: the new blocks' bits
        // (freed ones still set), before the record leads to them.
        let outside = plan.bitmap_runs.is_some() && (plan.bitmap_moved || !plan.new.is_empty() || !plan.freed.is_empty());
        if outside {
            let mut bits = plan.bitmap.clone();
            for &vcn in &plan.freed {
                let block = vcn / per_block;
                if let Some(byte) = bits.get_mut((block / 8) as usize) {
                    *byte |= 1 << (block % 8);
                }
            }
            self.write_bitmap(&plan, &bits)?;
            self.device.flush()?;
        }
        // 3. The record (root, allocation, bitmap with freed bits still
        // set) and the changed blocks, in their order; the record first if
        // its root did not change.
        let mut record = plan.record.clone();
        record.bytes = bytes;
        for &vcn in &plan.freed {
            set_bit(&mut record.bytes, vcn / per_block, true);
        }
        if !root_dirty {
            self.write_record(&mut record)?;
            self.device.flush()?;
        }
        for node in order {
            match node {
                Node::Root => self.write_record(&mut record)?,
                Node::Block(vcn) => {
                    let (ents, _) = &plan.nodes[&Node::Block(vcn)];
                    self.write_block(&plan.runs, vcn, ents, Some(()))?;
                }
            }
            self.device.flush()?;
        }
        // 4. The bits of blocks given back.
        if !plan.freed.is_empty() {
            self.device.flush()?;
            if plan.bitmap_runs.is_some() {
                let bits = plan.bitmap.clone();
                self.write_bitmap(&plan, &bits)?;
            } else {
                let mut record = self.record(plan.directory)?;
                for &vcn in &plan.freed {
                    set_bit(&mut record.bytes, vcn / per_block, false);
                }
                self.write_record(&mut record)?;
            }
        }
        Ok(())
    }

    /// A block bitmap in clusters of its own written: `bits`, to a
    /// multiple of 8 bytes as the record's sizes say.
    fn write_bitmap(&mut self, plan: &Plan, bits: &[u8]) -> Result<(), Error> {
        let runs = plan.bitmap_runs.as_ref().ok_or(Error::Corrupt("a block bitmap with no clusters"))?;
        let mut bytes = bits.to_vec();
        bytes.resize(((bytes.len() + 7) & !7).max(8), 0);
        self.write_runs(runs, 0, &bytes)
    }

    /// What directory `number`'s index is like (`check_directory` first).
    pub fn directory_shape(&mut self, number: u64) -> Result<Shape, Error> {
        let (depth, blocks) = self.check_directory(number)?;
        let mut plan = self.plan(number)?;
        let root = self.entries(&mut plan, Node::Root, 0)?;
        Ok(Shape { depth, blocks, root_names: root.len() - 1, bitmap_in_record: plan.bitmap_runs.is_none() })
    }

    /// An index block written: `ents`, its header made (or, if `old`,
    /// its update sequence number moved on from the one on the disk).
    fn write_block(&mut self, runs: &[Run], vcn: u64, ents: &[Ent], old: Option<()>) -> Result<(), Error> {
        let size = self.index_block_size;
        let at = vcn << self.vcn_shift();
        let mut block = vec![0u8; size];
        let count = size / 512 + 1;
        block[..4].copy_from_slice(b"INDX");
        put16(&mut block, 4, 0x28);
        put16(&mut block, 6, count as u16);
        put64(&mut block, 0x10, vcn);
        if old.is_some() {
            let mut before = vec![0u8; size];
            self.read_runs(runs, at, &mut before)?;
            if &before[..4] == b"INDX" {
                block[0x28..0x2A].copy_from_slice(&before[0x28..0x2A]);
                block[8..0x10].copy_from_slice(&before[8..0x10]);
            }
        }
        let first = (0x28 + 2 * count + 7) & !7;
        let entries = encode(ents);
        if first + entries.len() > size {
            return Err(Error::NotWritten("an index block's entries would not fit"));
        }
        put32(&mut block, BLOCK_HEADER, (first - BLOCK_HEADER) as u32);
        put32(&mut block, BLOCK_HEADER + 4, (first - BLOCK_HEADER + entries.len()) as u32);
        put32(&mut block, BLOCK_HEADER + 8, (size - BLOCK_HEADER) as u32);
        block[BLOCK_HEADER + 12] = u8::from(ents.iter().any(|e| e.child.is_some()));
        block[first..first + entries.len()].copy_from_slice(&entries);
        unfix(&mut block)?;
        self.write_runs(runs, at, &block)
    }
}

/// Sets or clears block `n`'s bit in the $I30 bitmap of a record.
fn set_bit(b: &mut [u8], n: u64, on: bool) {
    if let Some((at, _)) = find_attribute(b, AT_BITMAP, &I30).filter(|&(at, _)| b[at + 8] == 0) {
        let value = at + usize::from(u16_at(b, at + 0x14));
        let length = u32_at(b, at + 0x10) as usize;
        let byte = (n / 8) as usize;
        if byte < length {
            if on {
                b[value + byte] |= 1 << (n % 8);
            } else {
                b[value + byte] &= !(1 << (n % 8));
            }
        }
    }
}

/// Where an attribute of type `kind` goes among a record's: before the
/// first of a higher type.
fn insertion_point(b: &[u8], kind: u32) -> usize {
    let mut at = usize::from(u16_at(b, 0x14));
    loop {
        let k = u32_at(b, at);
        if k == 0xFFFF_FFFF || k > kind {
            return at;
        }
        at += u32_at(b, at + 4) as usize;
    }
}

fn named_resident(kind: u32, name: &[u16], id: u16, value: &[u8]) -> Vec<u8> {
    let name_at = 0x18;
    let value_at = (name_at + 2 * name.len() + 7) & !7;
    let mut a = vec![0u8; (value_at + value.len() + 7) & !7];
    put32(&mut a, 0, kind);
    let total = a.len() as u32;
    put32(&mut a, 4, total);
    a[9] = name.len() as u8;
    put16(&mut a, 0xA, name_at as u16);
    put16(&mut a, 0xE, id);
    put32(&mut a, 0x10, value.len() as u32);
    put16(&mut a, 0x14, value_at as u16);
    for (i, u) in name.iter().enumerate() {
        put16(&mut a, name_at + 2 * i, *u);
    }
    a[value_at..value_at + value.len()].copy_from_slice(value);
    a
}

fn named_non_resident(kind: u32, name: &[u16], id: u16, runs: &[Run], allocated: u64, size: u64) -> Vec<u8> {
    let name_at = 0x40;
    let pairs_at = (name_at + 2 * name.len() + 7) & !7;
    let pairs = encode_runs(runs);
    let mut a = vec![0u8; (pairs_at + pairs.len() + 7) & !7];
    put32(&mut a, 0, kind);
    let total = a.len() as u32;
    put32(&mut a, 4, total);
    a[8] = 1;
    a[9] = name.len() as u8;
    put16(&mut a, 0xA, name_at as u16);
    put16(&mut a, 0xE, id);
    let last = runs.last().map_or(0, |r| r.vcn + r.length);
    put64(&mut a, 0x18, last.wrapping_sub(1));
    put16(&mut a, 0x20, pairs_at as u16);
    put64(&mut a, 0x28, allocated);
    put64(&mut a, 0x30, size);
    put64(&mut a, 0x38, size);
    for (i, u) in name.iter().enumerate() {
        put16(&mut a, name_at + 2 * i, *u);
    }
    a[pairs_at..pairs_at + pairs.len()].copy_from_slice(&pairs);
    a
}
