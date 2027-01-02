//! JAMA: version 26's free map past MAX_BLOCKS17 (fs-pool-1,
//! docs/design/taajfs-pools.md, Part 1): a radix tree of bitmap leaves,
//! with holes and counts.
//!
//! A leaf is a JAM8 chunk, cut where JAM8 cuts them (`map8_range`): leaf
//! 0 holds the bits of the first INLINE8_BITS blocks in the first bytes
//! of its block, the rest zero; leaf k >= 1 the 32,768 blocks after
//! those of leaf k - 1. So a leaf is a `Bitmap` page, the same memory in
//! use and on the disk. Above the leaves, nodes:
//!
//! ```text
//!  node:  [ "JAMA" ][ level u16 | count u16 ][ newest time u64 (the root's; 0 below) ][ used u64 ][ spare u64 (0) ]
//!         [ child 0: pointer (12) + used (u64) ] ... [ child count - 1 ] [ zeros to the end ]
//! ```
//!
//! A node of level 1 names leaves; of level k, nodes of level k - 1; 203
//! children of 20 bytes after the 32-byte header, and the last 4 bytes
//! zero. The superblock's free-map pointer names the root; its level is
//! the tree's height. A child of block 0 and check 0 is a hole: nothing
//! below it is used. Each child says how many blocks below it are used,
//! and a node's own `used` is their sum: the root's is the volume's.
//!
//! One form, and a map in any other is not believed (mount walks the
//! tree instead, 10.9): a node's count is the geometry's (`slots`); a
//! subtree with nothing used is always a hole, never a node or a leaf of
//! zeros; the slots past the count, the spare word and the last 4 bytes
//! are zero, and so is a node's time below the root; the root's level is
//! the least that reaches the volume's leaves (`height`); each child's
//! `used` is its node's own, or its leaf's set bits.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::bitmap::Bitmap;
use crate::format::{empty_block, get_pointer, get_u32, get_u64, put_pointer, put_u32, put_u64, Block, BLOCK_SIZE, FIRST_DATA, INLINE8_BITS, MAP_BITS, POINTER, SUPER_A, SUPER_B, VERSION_BIG};

/// A block's number and its CRC32.
pub type Ptr = (u64, u32);

/// A JAMA node's magic: "JAMA".
pub const MAP_MAGICA: u32 = u32::from_le_bytes(*b"JAMA");
/// Bytes before a node's first child.
pub const NODE_HEADER: usize = 32;
/// A child: its pointer, then the blocks used below it (u64).
pub const CHILD: usize = POINTER + 8;
/// The children a node holds.
pub const FANOUT: usize = 203;
const _: () = assert!(NODE_HEADER + FANOUT * CHILD == BLOCK_SIZE - 4, "a node's last 4 bytes are free");

/// Where the header's words are.
const LEVEL_AT: usize = 4;
const COUNT_AT: usize = 6;
const NEWEST_AT: usize = 8;
const USED_AT: usize = 16;
const SPARE_AT: usize = 24;

/// How many leaves a JAMA map of a volume of `total` blocks has: leaf 0,
/// and one for each MAP_BITS blocks after INLINE8_BITS.
pub fn leaves(total: u64) -> u64 {
    1 + total.saturating_sub(INLINE8_BITS as u64).div_ceil(MAP_BITS as u64)
}

/// How many leaves are under a node of `level`: 203^level (or more than
/// any volume has).
pub fn span(level: u16) -> u64 {
    (FANOUT as u64).saturating_pow(u32::from(level))
}

/// The root's level for a map of `leaves` leaves: the least that
/// reaches them all, at least 1. 2^51 blocks are 5 levels.
pub fn height(leaves: u64) -> u16 {
    let mut level = 1;
    while span(level) < leaves {
        level += 1;
    }
    level
}

/// How many nodes of `level` a map of `leaves` leaves has.
pub fn nodes_at(level: u16, leaves: u64) -> u64 {
    leaves.div_ceil(span(level))
}

/// The child slots node `index` of `level` has in a map of `leaves`
/// leaves: 203, but for the rightmost of its level, which has those
/// its leaves need. 0 for a node past the map.
pub fn slots(level: u16, index: u64, leaves: u64) -> usize {
    let first = index.saturating_mul(span(level));
    if first >= leaves {
        return 0;
    }
    let below = (leaves - first).min(span(level));
    usize::try_from(below.div_ceil(span(level - 1))).expect("at most FANOUT")
}

/// The blocks of the volume leaf `leaf` covers: its first, and how many
/// (the last leaf's go past the end of the volume; those bits are 0).
pub fn leaf_range(leaf: u64) -> (u64, u64) {
    crate::format::map8_range(leaf)
}

/// A node, as its block holds it: `children` has `count` entries, each
/// a pointer (a hole: (0, 0)) and the blocks used below it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub level: u16,
    pub newest: u64,
    pub used: u64,
    pub children: Vec<(Ptr, u64)>,
}

impl Node {
    /// The node's block.
    pub fn to_block(&self) -> Block {
        let mut block = empty_block();
        put_u32(&mut block, 0, MAP_MAGICA);
        block[LEVEL_AT..LEVEL_AT + 2].copy_from_slice(&self.level.to_le_bytes());
        let count = u16::try_from(self.children.len()).expect("at most FANOUT children");
        block[COUNT_AT..COUNT_AT + 2].copy_from_slice(&count.to_le_bytes());
        put_u64(&mut block, NEWEST_AT, self.newest);
        put_u64(&mut block, USED_AT, self.used);
        for (i, &((number, check), used)) in self.children.iter().enumerate() {
            let at = NODE_HEADER + i * CHILD;
            if number != 0 {
                put_pointer(&mut block, at, number, check);
            }
            put_u64(&mut block, at + POINTER, used);
        }
        block
    }

    /// A node read from `block`, as far as it holds together by itself:
    /// the magic, a level of 1 or more, 1 to 203 children, the spare
    /// word, the slots past the count and the last 4 bytes zero, each
    /// hole with nothing used and each other child with something, and
    /// the children's `used` adding up to the node's. (Whether it is in
    /// the right place, of the right count, is the tree's to check.)
    pub fn parse(block: &Block) -> Result<Node, &'static str> {
        if get_u32(block, 0) != MAP_MAGICA {
            return Err("a node is not one");
        }
        let level = u16::from_le_bytes([block[LEVEL_AT], block[LEVEL_AT + 1]]);
        let count = usize::from(u16::from_le_bytes([block[COUNT_AT], block[COUNT_AT + 1]]));
        if level == 0 || count == 0 || count > FANOUT {
            return Err("a node's level or count is not one");
        }
        if get_u64(block, SPARE_AT) != 0 || block[NODE_HEADER + count * CHILD..].iter().any(|&b| b != 0) {
            return Err("a node has bytes past its children");
        }
        let mut children = Vec::with_capacity(count);
        let mut sum = 0u64;
        for i in 0..count {
            let at = NODE_HEADER + i * CHILD;
            let (number, check) = get_pointer(block, at, VERSION_BIG).ok_or("a node's pointer is not one")?;
            let used = get_u64(block, at + POINTER);
            match number {
                0 if check != 0 || used != 0 => return Err("a hole with something under it"),
                0 => {}
                _ if used == 0 => return Err("a subtree with nothing used is not a hole"),
                _ => {}
            }
            sum = sum.checked_add(used).ok_or("a node's counts do not add up")?;
            children.push(((number, check), used));
        }
        let used = get_u64(block, USED_AT);
        if sum != used {
            return Err("a node's counts do not add up");
        }
        Ok(Node { level, newest: get_u64(block, NEWEST_AT), used, children })
    }
}

/// A JAMA map read from the disk, as far as the volume keeps it: its
/// height, its time, its leaves that are not holes (each its block and
/// check, and its bits - the same memory as the map's page) and its
/// nodes below the root (level, index), each its block and check and the
/// blocks used below it.
#[derive(Debug, Clone)]
pub struct Tree {
    pub height: u16,
    pub newest: u64,
    pub leaves: BTreeMap<u64, (Ptr, Arc<Block>)>,
    pub nodes: BTreeMap<(u16, u64), (Ptr, u64)>,
}

impl Tree {
    /// Every block of the map but its root: nodes, then leaves.
    pub fn blocks(&self) -> impl Iterator<Item = Ptr> + '_ {
        self.nodes.values().map(|&(pointer, _)| pointer).chain(self.leaves.values().map(|&(pointer, _)| pointer))
    }
}

/// The most blocks a commit of a JAMA map writes, on a volume of
/// `leaves` leaves of which `present` are not holes: each of those, two
/// more (the map's own new blocks may land where nothing was used), at
/// each level between them and the root a node over each - as many as
/// the level has, if fewer - and the root (`Volume::reserve`). Leaves
/// far apart have a node each at every level.
pub fn worst(present: u64, leaves: u64) -> u64 {
    let present = present.saturating_add(2);
    let nodes = (1..height(leaves)).map(|level| present.min(nodes_at(level, leaves))).fold(0u64, u64::saturating_add);
    present.saturating_add(nodes).saturating_add(1)
}

/// Whether any leaf under node `index` of `level` is not a hole in
/// `used` (a page is there only if a block of it is in use).
pub(crate) fn subtree_used(used: &Bitmap, level: u16, index: u64, leaves: u64) -> bool {
    let first = index.saturating_mul(span(level));
    used.next_page(first).is_some_and(|page| page < first.saturating_add(span(level)).min(leaves))
}

// The test build's switch: JAMA written on a volume of version 26 of
// any size, so every test and crash model that runs on a small volume
// can run on it (docs/design/taajfs-pools.md). Each thread has its own,
// as tests run in threads.
#[cfg(test)]
std::thread_local! {
    static ALWAYS: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

/// The test build: whether every map of version 26 is written as JAMA
/// (see above).
#[cfg(test)]
pub fn always() -> bool {
    ALWAYS.get()
}

/// The test build: sets the switch (see above), and gives back what it
/// was.
#[cfg(test)]
pub fn set_always(on: bool) -> bool {
    ALWAYS.replace(on)
}

/// How many leaves are read in one go: a bound on the blocks held at
/// once beside the map's own pages.
const LEAVES_A_READ: usize = 1024;

/// Blocks read through their pointers, checked, in order: what `read`
/// is given to read a map with.
pub(crate) type ReadBlocks<'a, E> = dyn FnMut(&[Ptr]) -> Result<Vec<Block>, E> + 'a;

/// Reads the JAMA map whose root is `root` (its block read already,
/// `block`), on a volume of `total` blocks, into `map` (a Bitmap of
/// `total` blocks, every block free): each level's nodes below the root,
/// then the leaves, each level read with `read` (blocks through their
/// pointers, checked, in order). Every
/// rule of the one form is held to, and those of 10.9: every block of it
/// inside the volume, and no two the same; no bit past the end set; the
/// superblocks and its own blocks marked. Anything else is `bad(why)`,
/// and the map is not believed.
pub(crate) fn read<E>(root: Ptr, block: &Block, total: u64, map: &mut Bitmap, read: &mut ReadBlocks<'_, E>, bad: &dyn Fn(&'static str) -> E) -> Result<Tree, E> {
    let leaves = leaves(total);
    let height = height(leaves);
    let mut own = BTreeSet::new();
    let mut claim = |number: u64| -> Result<(), E> {
        if !(FIRST_DATA..total).contains(&number) {
            return Err(bad("a block of it is outside the volume"));
        }
        if !own.insert(number) {
            return Err(bad("a block of it is named twice"));
        }
        Ok(())
    };
    claim(root.0)?;
    let top = Node::parse(block).map_err(bad)?;
    if top.level != height || top.children.len() != slots(height, 0, leaves) {
        return Err(bad("its root is not the one a volume this size has"));
    }
    let newest = top.newest;
    let mut tree = Tree { height, newest, leaves: BTreeMap::new(), nodes: BTreeMap::new() };
    // A level's nodes, by index, and the children each names.
    let mut level_nodes: Vec<(u64, Node)> = alloc::vec![(0, top)];
    for level in (1..=height).rev() {
        // The children that are not holes: index, pointer, used.
        let mut children = Vec::new();
        for (index, node) in &level_nodes {
            for (i, &(pointer, used)) in node.children.iter().enumerate() {
                if pointer.0 != 0 {
                    claim(pointer.0)?;
                    children.push((index * FANOUT as u64 + i as u64, pointer, used));
                }
            }
        }
        level_nodes = Vec::new();
        for batch in children.chunks(LEAVES_A_READ) {
            let pointers: Vec<Ptr> = batch.iter().map(|&(_, pointer, _)| pointer).collect();
            let blocks = read(&pointers)?;
            if blocks.len() != batch.len() {
                return Err(bad("a block of it did not read"));
            }
            for (&(index, pointer, used), block) in batch.iter().zip(blocks) {
                if level > 1 {
                    let node = Node::parse(&block).map_err(bad)?;
                    if node.level != level - 1 || node.children.len() != slots(level - 1, index, leaves) || node.newest != 0 || node.used != used {
                        return Err(bad("a node is not the one its place has"));
                    }
                    tree.nodes.insert((level - 1, index), (pointer, used));
                    level_nodes.push((index, node));
                } else {
                    map.set_page(index, Arc::new(block)).map_err(|()| bad("a leaf marks a block past the end"))?;
                    if map.page_used(index) != used {
                        return Err(bad("a leaf's count is not its bits"));
                    }
                    tree.leaves.insert(index, (pointer, map.page(index).clone()));
                }
            }
        }
    }
    if [SUPER_A, SUPER_B].into_iter().chain(own.iter().copied()).any(|n| map.get(n) != Some(true)) {
        return Err(bad("it does not mark the superblocks and its own blocks"));
    }
    Ok(tree)
}

/// The most nodes a JAMA map of `leaves` leaves has, the root and
/// every level below it: what `named` reads at most.
pub fn most_nodes(leaves: u64) -> u64 {
    (1..=height(leaves)).map(|level| nodes_at(level, leaves)).fold(0u64, u64::saturating_add)
}

/// The blocks a JAMA map whose root is `root` names, as far as they can
/// be read (`read`: one block, None if it does not): its root, nodes and
/// leaves inside the volume, each once - for a map that was not
/// believed, whose blocks stay out of use until the next commit writes
/// a map.
///
/// Nothing in it is believed, and nothing is checked through a CRC, so
/// the walk keeps to the geometry of a volume of `total` blocks: a node
/// is followed only where the map's one form puts one - the root at the
/// height, each child a level lower, at its place under its parent, no
/// more children than the place has - and each block is read once:
/// one read a place at most, `most_nodes` in all, however its blocks
/// name each other (a map that names one node from many places, or a
/// node itself, costs one read of it). A node out of its place, or one
/// that does not parse, names nothing: what is below it is no map a
/// volume of this size writes.
pub fn named(root: u64, total: u64, read: &mut dyn FnMut(u64) -> Option<Block>) -> Vec<u64> {
    let inside = |number: u64| (FIRST_DATA..total).contains(&number);
    let leaves = leaves(total);
    let mut named = BTreeSet::new();
    if !inside(root) {
        return Vec::new();
    }
    named.insert(root);
    // (One read a place at most, by the places' own count; the cap
    // holds the walk to it whatever comes.)
    let most = most_nodes(leaves);
    let mut reads = 0u64;
    // Nodes to read: the block, its level and its index on that level.
    let mut to_visit = alloc::vec![(root, height(leaves), 0u64)];
    while let Some((number, level, index)) = to_visit.pop() {
        if reads == most {
            break;
        }
        reads += 1;
        let Some(node) = read(number).and_then(|block| Node::parse(&block).ok()) else { continue };
        if node.level != level || node.children.len() > slots(level, index, leaves) {
            continue;
        }
        for (i, &((child, _), _)) in node.children.iter().enumerate() {
            if inside(child) && named.insert(child) && level > 1 {
                to_visit.push((child, level - 1, index * FANOUT as u64 + i as u64));
            }
        }
    }
    named.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::{MAX_BLOCKS17, MAX_BLOCKS26};

    #[test]
    fn the_geometry_is_the_designs() {
        assert_eq!(MAP_MAGICA, 0x414D_414A);
        assert_eq!(leaves(1), 1);
        assert_eq!(leaves(INLINE8_BITS as u64), 1);
        assert_eq!(leaves(INLINE8_BITS as u64 + 1), 2);
        // JAM9's chunks at its limit, and the index's own bits: 87,297.
        assert_eq!(leaves(MAX_BLOCKS17), 1 + 256 * 341);
        assert_eq!((height(1), height(203), height(204), height(203 * 203 + 1)), (1, 1, 2, 3));
        // 2^51 blocks: about 2^36 leaves, 5 levels.
        assert_eq!(height(leaves(MAX_BLOCKS26)), 5);
        assert_eq!(height(leaves(MAX_BLOCKS17)), 3);
        // The rightmost node of a level counts what its leaves need.
        let n = 203 * 203 + 5;
        assert_eq!((slots(2, 0, n), slots(2, 1, n), slots(2, 2, n)), (203, 1, 0));
        assert_eq!((slots(1, 203, n), slots(1, 204, n), nodes_at(1, n)), (5, 0, 204));
        assert_eq!(slots(3, 0, n), 2);
        assert_eq!(leaf_range(0), (0, INLINE8_BITS as u64));
        assert_eq!(leaf_range(1), (INLINE8_BITS as u64, MAP_BITS as u64));
    }

    #[test]
    fn a_map_not_believed_is_walked_once_a_place_whatever_it_names() {
        // A volume of 2^36 blocks: 3 levels. A crafted root names one
        // node from every slot; that node, of the root's level, names
        // itself and the root from all of its; another, of the right
        // level, names a node of the same level below it, over and over.
        let total = 1u64 << 36;
        let leaves = leaves(total);
        let top = height(leaves);
        assert_eq!(top, 3);
        let node = |level: u16, children: Vec<(Ptr, u64)>| {
            let used = children.iter().map(|c| c.1).sum();
            Node { level, newest: 0, used, children }.to_block()
        };
        let mut blocks: BTreeMap<u64, Block> = BTreeMap::new();
        let slots_at = |level, index| slots(level, index, leaves);
        blocks.insert(100, node(top, (0..slots_at(top, 0)).map(|_| ((200, 1), 1)).collect()));
        blocks.insert(200, node(top - 1, (0..FANOUT).map(|i| (if i % 2 == 0 { (200, 1) } else { (100, 1) }, 1)).collect()));
        let reads = core::cell::Cell::new(0u64);
        let named = named(100, total, &mut |number| {
            reads.set(reads.get() + 1);
            blocks.get(&number).copied()
        });
        assert_eq!(named, [100, 200]);
        assert_eq!(reads.get(), 2, "each read once");
        // A chain of nodes each a level too high: followed no further than
        // the first out of its place.
        let mut chain: BTreeMap<u64, Block> = BTreeMap::new();
        chain.insert(100, node(top, alloc::vec![((101, 1), 1)]));
        for at in 101..5000u64 {
            chain.insert(at, node(top, alloc::vec![((at + 1, 1), 1)]));
        }
        reads.set(0);
        let named = super::named(100, total, &mut |number| {
            reads.set(reads.get() + 1);
            chain.get(&number).copied()
        });
        assert_eq!((named, reads.get()), (alloc::vec![100, 101], 2));
        // The cap: at most one read a place of the geometry.
        assert_eq!(most_nodes(leaves), 1 + nodes_at(top - 1, leaves) + nodes_at(1, leaves));
    }

    #[test]
    fn a_node_reads_back_and_any_other_form_is_refused() {
        let node = Node { level: 2, newest: 7, used: 30, children: alloc::vec![((9, 0xAB), 10), ((0, 0), 0), ((1 << 40, 5), 20)] };
        let block = node.to_block();
        assert_eq!(Node::parse(&block), Ok(node.clone()));
        assert_eq!(get_u32(&block, BLOCK_SIZE - 4), 0);
        let broken = |change: &dyn Fn(&mut Block)| {
            let mut bad = block;
            change(&mut bad);
            Node::parse(&bad)
        };
        assert!(broken(&|b| b.fill(0)).is_err(), "a node of zeros");
        assert!(broken(&|b| b[COUNT_AT] = 0).is_err(), "no children");
        assert!(broken(&|b| b[COUNT_AT] = 204).is_err(), "too many");
        assert!(broken(&|b| b[LEVEL_AT] = 0).is_err(), "level 0");
        assert!(broken(&|b| b[BLOCK_SIZE - 1] = 1).is_err(), "the last 4 bytes");
        assert!(broken(&|b| b[NODE_HEADER + 3 * CHILD] = 1).is_err(), "a slot past the count");
        assert!(broken(&|b| b[SPARE_AT] = 1).is_err(), "the spare word");
        assert!(broken(&|b| put_u64(b, USED_AT, 31)).is_err(), "a used that disagrees");
        assert!(broken(&|b| put_u64(b, NODE_HEADER + CHILD + POINTER, 1)).is_err(), "a hole with blocks used");
        assert!(broken(&|b| put_u32(b, NODE_HEADER + CHILD + 8, 1)).is_err(), "a hole with a check");
        assert!(broken(&|b| {
            put_u64(b, NODE_HEADER + POINTER, 0);
            put_u64(b, USED_AT, 20);
        })
        .is_err(), "a child with nothing used");
    }
}
