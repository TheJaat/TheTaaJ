//! An encrypted volume's device (K184, version 21): every block sealed
//! on its way to the disk and opened on its way back, under the
//! volume's key - docs/design/taajfs-encryption.md has the why.
//!
//! `Sealed` is a `BlockDevice` over the disk's, so the volume, its
//! cache, `check` and the scrub run on it unchanged: they see plaintext.
//! What it does:
//!
//! - **a block written** (2 up to the volume's last): a nonce drawn
//!   (16 bytes, random hashed with this mount's id and a count), a key
//!   made for that block alone - BLAKE2b keyed by the data key over the
//!   nonce - and the block sealed with ChaCha20-Poly1305 under it (a zero
//!   nonce: each key seals once), bound to the volume id, the block's
//!   number and the version. The nonce and the tag are the block's
//!   *seal*, kept in its leaf of the seal tree;
//! - **a block read**: opened with the seal its leaf holds. A tag that
//!   does not hold is `SEAL_FAILED`, which the volume reports as a
//!   checksum error - and, where version 16's copies are, reads the copy;
//! - **the seal tree**: leaves of 128 seals, nodes of 102 (seal, and
//!   which of the child's two places holds it), up to one root whose
//!   seal is in the superblock. It lives past the volume's last block,
//!   in a region whose every leaf and node has two places: a commit
//!   writes each changed one to the place the committed tree does not
//!   use, so nothing the last commit reaches is overwritten, and a cut at
//!   any write leaves it whole;
//! - **a superblock written** (blocks 0 and 1): first the seal tree's
//!   changed leaves and nodes, flushed; then the superblock with its
//!   crypto header (where the region is, the root's seal, this mount's
//!   id, the key slots), its root and free-map checks masked, and a MAC
//!   over it all. Read, a superblock whose MAC does not hold is read as
//!   nothing: the volume takes the other slot, or finds none.
//!
//! The cryptography is not here: `Crypto` is ChaCha20-Poly1305, keyed
//! BLAKE2b and a random source, given by whoever opens the volume - the
//! audited library on TheTaaJ (K177's rule for real secrets), either on
//! the host. So TaajFS keeps its rule: core and alloc, nothing else.
//!
//! Keys: the master key (32 random bytes, made by mkfs, never changed)
//! is kept wrapped in a key slot - sealed by keyd, or on the host by a
//! key file, under the key the slot names. Opening the volume asks the
//! caller to unwrap it (`open`'s `unwrap`); a wrong key is refused
//! before any block is read. The data key and the superblock key are
//! made from it.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use crate::device::{BlockDevice, DeviceError};
use crate::format::{
    block_check, empty_block, Block, Superblock, BLOCK_SIZE, FEATURE_ENCRYPTED, POINTER, SUPER8_SIZE, SUPER_SIZE, VERSION_ENCRYPTED,
    VOLUME_ID_AT, VOLUME_ID_SIZE,
};

/// The cryptography a sealed volume needs.
pub trait Crypto {
    /// ChaCha20-Poly1305 (RFC 8439) under `key` with a nonce of zeros:
    /// `data` encrypted in place; its tag.
    fn seal(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8]) -> [u8; 16];
    /// The same, opened: `data` decrypted in place if `tag` holds; false
    /// (and `data` not to be used) if not.
    fn open(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> bool;
    /// BLAKE2b of `data` keyed by `key` (none if empty), `out.len()`
    /// bytes (1 to 64).
    fn blake2b(&mut self, out: &mut [u8], key: &[u8], data: &[u8]);
    /// Random bytes, from the system's source.
    fn random(&mut self, out: &mut [u8]);
}

/// What a block that is not what was sealed there reads as: the
/// volume's checksum error (`volume::Error::Checksum`).
pub const SEAL_FAILED: &str = "a block is not what was sealed there";

/// The crypto header's version, and the algorithm: ChaCha20-Poly1305
/// with a BLAKE2b key per block.
const CRYPTO_VERSION: u8 = 1;
const ALGORITHM: u8 = 1;

/// The crypto header, in the superblock's sector after version 20's 92
/// bytes (the design's table).
const HEADER_AT: usize = 92;
const REGION_AT: usize = 96;
const LEAVES_AT: usize = 104;
const LEVELS_AT: usize = 112;
const ROOT_AT: usize = 128;
const MOUNT_AT: usize = 168;
const SLOTS_AT: usize = 184;
const MAC_AT: usize = 456;
const HEADER_END: usize = 488;

/// A key slot: the key's name (NUL-padded), then the wrapped master key.
pub const KEY_NAME_MAX: usize = 64;
/// The wrapped master key: keyd's sealed form (nonce 24, key 32, tag 16).
pub const WRAPPED_SIZE: usize = 72;
const SLOT_SIZE: usize = KEY_NAME_MAX + WRAPPED_SIZE;

/// Seals in a leaf (nonce and tag: 32 bytes each), children of a node
/// (nonce, tag, place, 7 spare: 40 bytes each).
pub const LEAF_SEALS: u32 = (BLOCK_SIZE / 32) as u32;
pub const NODE_CHILDREN: u32 = (BLOCK_SIZE / 40) as u32;
/// The most levels of nodes above the leaves (the header has room for
/// four counts): 102^4 leaves of 128 blocks, past any volume.
const MOST_LEVELS: usize = 4;

/// Where a block's seal comes from: the nonce and the tag, and (for a
/// leaf or node of the seal tree) which of its two places holds it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Seal {
    nonce: [u8; 16],
    tag: [u8; 16],
    place: u8,
}

impl Seal {
    /// All zeros: never written (since mkfs), so all zeros to read.
    fn written(&self) -> bool {
        self.nonce != [0; 16] || self.tag != [0; 16]
    }
}

/// Why a volume could not be opened sealed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenError {
    Device(DeviceError),
    /// No superblock of an encrypted volume (version 21 with
    /// FEATURE_ENCRYPTED) in either slot.
    NotEncrypted,
    /// Neither slot's key unwrapped the master key: the wrong key, or
    /// none for these names (`names` of the slots).
    WrongKey(Vec<String>),
    /// The master key unwrapped, but no superblock's MAC holds: changed.
    Damaged(&'static str),
}

impl From<DeviceError> for OpenError {
    fn from(error: DeviceError) -> OpenError {
        OpenError::Device(error)
    }
}

/// One leaf or node of the seal tree, as this mount has it.
struct Node {
    /// Its seals, in the clear.
    bytes: Block,
    /// Which of its places the committed tree uses: None if no commit
    /// has written it (its parent holds no seal for it).
    committed: Option<u8>,
    /// Changed since: to be written at the next commit.
    dirty: bool,
}

/// The shape of the seal tree for a volume of `total` blocks: how many
/// leaves, and nodes on each level above them (the last 1).
fn geometry(total: u32) -> (u32, Vec<u32>) {
    let leaves = total.div_ceil(LEAF_SEALS);
    let mut levels = Vec::new();
    let mut count = leaves;
    loop {
        count = count.div_ceil(NODE_CHILDREN);
        levels.push(count);
        if count == 1 {
            break;
        }
    }
    (leaves, levels)
}

/// The blocks the seal tree takes: two places for each leaf and node.
fn region_blocks(total: u32) -> u64 {
    let (leaves, levels) = geometry(total);
    2 * (u64::from(leaves) + levels.iter().map(|&n| u64::from(n)).sum::<u64>())
}

/// The biggest volume a device of `device_blocks` holds with its seal
/// tree after it, and the tree's blocks.
pub fn volume_blocks(device_blocks: u64) -> Option<(u32, u64)> {
    let mut total = u32::try_from(device_blocks.min(u64::from(u32::MAX))).ok()?;
    while total >= 8 {
        let region = region_blocks(total);
        if u64::from(total) + region <= device_blocks {
            return Some((total, region));
        }
        // Each step gives back at least the excess.
        let over = u64::from(total) + region - device_blocks;
        total = total.saturating_sub(u32::try_from(over).unwrap_or(u32::MAX).max(1));
    }
    None
}

pub struct Sealed<D: BlockDevice, C: Crypto> {
    inner: D,
    crypto: C,
    volume_id: [u8; VOLUME_ID_SIZE],
    data_key: [u8; 32],
    super_key: [u8; 32],
    /// The volume's blocks: the seal tree starts here.
    total: u32,
    leaves: u32,
    /// Nodes on each level above the leaves; the last is the root's (1).
    levels: Vec<u32>,
    /// The committed root's seal (all zeros: none yet).
    root: Seal,
    /// The leaves (level 0) and nodes read or changed, by (level, index).
    nodes: BTreeMap<(u8, u32), Node>,
    mount_id: [u8; 16],
    count: u64,
    /// The key slots, as the superblock keeps them.
    slots: [[u8; SLOT_SIZE]; 2],
    /// Whether discards reach the disk (TRIM on an encrypted volume is
    /// off unless asked for: it shows which blocks are free).
    discarding: bool,
}

/// The bytes a seal binds a block to, besides itself: the volume id,
/// the block's number, the version.
fn aad(volume_id: &[u8; VOLUME_ID_SIZE], number: u64) -> [u8; VOLUME_ID_SIZE + 12] {
    let mut out = [0u8; VOLUME_ID_SIZE + 12];
    out[..VOLUME_ID_SIZE].copy_from_slice(volume_id);
    out[VOLUME_ID_SIZE..VOLUME_ID_SIZE + 8].copy_from_slice(&number.to_le_bytes());
    out[VOLUME_ID_SIZE + 8..].copy_from_slice(&VERSION_ENCRYPTED.to_le_bytes());
    out
}

/// The number a leaf or node of the seal tree is sealed as: never a
/// block's (bit 63), its level, index and place in it.
fn tree_number(level: u8, index: u32, place: u8) -> u64 {
    1 << 63 | u64::from(level) << 48 | u64::from(index) << 1 | u64::from(place)
}

fn get_u32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"))
}

fn get_u64(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("8 bytes"))
}

impl<D: BlockDevice, C: Crypto> Sealed<D, C> {
    /// A new encrypted volume's device over `inner`, of `device_blocks`:
    /// the master key, the volume id, and the key slot (`key_name`, the
    /// master key `wrapped` under it). Then `volume::format_encrypted`
    /// writes the volume on it, of `blocks()` blocks.
    pub fn create(
        inner: D,
        mut crypto: C,
        device_blocks: u64,
        master: &[u8; 32],
        volume_id: [u8; VOLUME_ID_SIZE],
        key_name: &str,
        wrapped: &[u8; WRAPPED_SIZE],
    ) -> Result<Sealed<D, C>, OpenError> {
        if key_name.is_empty() || key_name.len() > KEY_NAME_MAX || key_name.contains('\0') {
            return Err(OpenError::Damaged("a key's name is 1 to 64 bytes, with no NUL"));
        }
        if volume_id == [0; VOLUME_ID_SIZE] {
            return Err(OpenError::Damaged("an encrypted volume needs a volume id"));
        }
        let (total, _) = volume_blocks(device_blocks).ok_or(OpenError::Damaged("too small a device for an encrypted volume"))?;
        let (leaves, levels) = geometry(total);
        let mut slots = [[0u8; SLOT_SIZE]; 2];
        slots[0][..key_name.len()].copy_from_slice(key_name.as_bytes());
        slots[0][KEY_NAME_MAX..].copy_from_slice(wrapped);
        let (data_key, super_key) = keys(&mut crypto, master, &volume_id);
        let mut sealed = Sealed {
            inner,
            crypto,
            volume_id,
            data_key,
            super_key,
            total,
            leaves,
            levels,
            root: Seal::default(),
            nodes: BTreeMap::new(),
            mount_id: [0; 16],
            count: 0,
            slots,
            discarding: false,
        };
        sealed.mount_id = sealed.new_mount_id(&[0; 16]);
        Ok(sealed)
    }

    /// An encrypted volume on `inner`, opened: `unwrap` is asked for the
    /// master key of each key slot (its key's name, the volume id the
    /// wrapping is bound to, the wrapped key), and
    /// the first it gives opens the volume. The superblock slot used is
    /// the newest whose MAC holds, as the volume picks it.
    pub fn open(inner: D, mut crypto: C, mut unwrap: impl FnMut(&str, &[u8; VOLUME_ID_SIZE], &[u8; WRAPPED_SIZE]) -> Option<[u8; 32]>) -> Result<Sealed<D, C>, OpenError> {
        let mut inner = inner;
        let mut blocks = [empty_block(), empty_block()];
        let mut encrypted = [false; 2];
        for (slot, block) in blocks.iter_mut().enumerate() {
            if inner.read_block(slot as u32, block).is_ok() && Superblock::block_is_valid(block) {
                let sb = Superblock::parse(block);
                encrypted[slot] = sb.version >= VERSION_ENCRYPTED && sb.features() & FEATURE_ENCRYPTED != 0 && block[HEADER_AT] == CRYPTO_VERSION && block[HEADER_AT + 1] == ALGORITHM;
            }
        }
        if !encrypted.contains(&true) {
            return Err(OpenError::NotEncrypted);
        }
        // The master key: from the first slot (of either superblock) whose
        // key unwraps it.
        let mut names = Vec::new();
        let mut master = None;
        'found: for (slot, block) in blocks.iter().enumerate().filter(|(s, _)| encrypted[*s]) {
            let _ = slot;
            for k in 0..2 {
                let at = SLOTS_AT + k * SLOT_SIZE;
                let name_bytes = &block[at..at + KEY_NAME_MAX];
                let length = name_bytes.iter().position(|&b| b == 0).unwrap_or(KEY_NAME_MAX);
                let Ok(name) = core::str::from_utf8(&name_bytes[..length]) else { continue };
                if name.is_empty() || names.iter().any(|n: &String| n == name) {
                    continue;
                }
                names.push(String::from(name));
                let wrapped: [u8; WRAPPED_SIZE] = block[at + KEY_NAME_MAX..at + SLOT_SIZE].try_into().expect("72 bytes");
                let volume_id: [u8; VOLUME_ID_SIZE] = block[VOLUME_ID_AT..VOLUME_ID_AT + VOLUME_ID_SIZE].try_into().expect("16 bytes");
                if let Some(key) = unwrap(name, &volume_id, &wrapped) {
                    master = Some(key);
                    break 'found;
                }
            }
        }
        let Some(master) = master else { return Err(OpenError::WrongKey(names)) };
        // The newest slot whose MAC holds under that key.
        let mut best: Option<(usize, Superblock)> = None;
        for slot in 0..2 {
            if !encrypted[slot] {
                continue;
            }
            let volume_id: [u8; VOLUME_ID_SIZE] = blocks[slot][VOLUME_ID_AT..VOLUME_ID_AT + VOLUME_ID_SIZE].try_into().expect("16 bytes");
            let (_, super_key) = keys(&mut crypto, &master, &volume_id);
            if !mac_holds(&mut crypto, &super_key, &blocks[slot]) {
                continue;
            }
            let sb = Superblock::parse(&blocks[slot]);
            if best.is_none_or(|(_, b)| sb.generation > b.generation) {
                best = Some((slot, sb));
            }
        }
        let Some((slot, sb)) = best else { return Err(OpenError::Damaged("no superblock's MAC holds under the key that opened it")) };
        let block = &blocks[slot];
        let volume_id = sb.volume_id;
        let (data_key, super_key) = keys(&mut crypto, &master, &volume_id);
        let total = sb.total_blocks;
        let (leaves, levels) = geometry(total);
        if get_u64(block, REGION_AT) != u64::from(total)
            || get_u64(block, LEAVES_AT) != u64::from(leaves)
            || (0..MOST_LEVELS).any(|k| get_u32(block, LEVELS_AT + 4 * k) != levels.get(k).copied().unwrap_or(0))
        {
            return Err(OpenError::Damaged("the seal tree's shape is not the volume's"));
        }
        let root = read_seal(&block[ROOT_AT..ROOT_AT + 40]);
        let mut slots = [[0u8; SLOT_SIZE]; 2];
        for (k, s) in slots.iter_mut().enumerate() {
            s.copy_from_slice(&block[SLOTS_AT + k * SLOT_SIZE..SLOTS_AT + (k + 1) * SLOT_SIZE]);
        }
        let last: [u8; 16] = block[MOUNT_AT..MOUNT_AT + 16].try_into().expect("16 bytes");
        let mut sealed = Sealed {
            inner,
            crypto,
            volume_id,
            data_key,
            super_key,
            total,
            leaves,
            levels,
            root,
            nodes: BTreeMap::new(),
            mount_id: [0; 16],
            count: 0,
            slots,
            discarding: false,
        };
        sealed.mount_id = sealed.new_mount_id(&last);
        Ok(sealed)
    }

    /// The volume's blocks (the seal tree is after them).
    pub fn blocks(&self) -> u32 {
        self.total
    }

    /// The names of the keys in the key slots.
    pub fn key_names(&self) -> Vec<String> {
        self.slots
            .iter()
            .filter_map(|s| {
                let length = s[..KEY_NAME_MAX].iter().position(|&b| b == 0).unwrap_or(KEY_NAME_MAX);
                (length > 0).then(|| String::from_utf8_lossy(&s[..length]).into_owned())
            })
            .collect()
    }

    /// Lets discards reach the disk (TRIM, off by default on an
    /// encrypted volume: the design's user decision).
    pub fn allow_discards(&mut self, on: bool) {
        self.discarding = on;
    }

    pub fn into_inner(self) -> D {
        self.inner
    }

    /// This mount's id: hashed from random bytes, never the last one's.
    fn new_mount_id(&mut self, last: &[u8; 16]) -> [u8; 16] {
        loop {
            let mut random = [0u8; 32];
            self.crypto.random(&mut random);
            let mut input = [0u8; 32 + 16 + 5];
            input[..32].copy_from_slice(&random);
            input[32..48].copy_from_slice(last);
            input[48..].copy_from_slice(b"mount");
            let mut id = [0u8; 16];
            self.crypto.blake2b(&mut id, &[], &input);
            if &id != last && id != [0; 16] {
                return id;
            }
        }
    }

    /// A nonce never used before: 32 random bytes hashed with this
    /// mount's id and a count of nonces in it - distinct even if the
    /// random source is not.
    fn nonce(&mut self) -> [u8; 16] {
        let mut random = [0u8; 32];
        self.crypto.random(&mut random);
        self.count += 1;
        let mut input = [0u8; 32 + 16 + 8];
        input[..32].copy_from_slice(&random);
        input[32..48].copy_from_slice(&self.mount_id);
        input[48..].copy_from_slice(&self.count.to_le_bytes());
        let mut nonce = [0u8; 16];
        self.crypto.blake2b(&mut nonce, &[], &input);
        nonce
    }

    /// The key that seals one block: made from its nonce.
    fn block_key(&mut self, nonce: &[u8; 16]) -> [u8; 32] {
        let mut input = [0u8; 12 + 16];
        input[..12].copy_from_slice(b"TaajFS block");
        input[12..].copy_from_slice(nonce);
        let mut key = [0u8; 32];
        let data_key = self.data_key;
        self.crypto.blake2b(&mut key, &data_key, &input);
        key
    }

    /// `block` sealed as `number`: in place; its seal.
    fn seal_block(&mut self, number: u64, block: &mut [u8]) -> Seal {
        let nonce = self.nonce();
        let key = self.block_key(&nonce);
        let tag = self.crypto.seal(&key, &aad(&self.volume_id, number), block);
        Seal { nonce, tag, place: 0 }
    }

    /// `block` opened as `number` with `seal`: in place; false if the tag
    /// does not hold.
    fn open_block(&mut self, number: u64, seal: &Seal, block: &mut [u8]) -> bool {
        let key = self.block_key(&seal.nonce);
        self.crypto.open(&key, &aad(&self.volume_id, number), block, &seal.tag)
    }

    /// Where a leaf (level 0) or node is: its two places.
    fn place_of(&self, level: u8, index: u32, place: u8) -> u32 {
        let mut base = u64::from(self.total);
        let mut counts = core::iter::once(self.leaves).chain(self.levels.iter().copied());
        for _ in 0..level {
            base += 2 * u64::from(counts.next().expect("a level"));
        }
        (base + 2 * u64::from(index) + u64::from(place)) as u32
    }

    /// The top level's number (the root's).
    fn top(&self) -> u8 {
        self.levels.len() as u8
    }

    /// The seal of leaf or node (`level`, `index`), from its parent (the
    /// root's, from the superblock).
    fn seal_of(&mut self, level: u8, index: u32) -> Result<Seal, DeviceError> {
        if level == self.top() {
            return Ok(self.root);
        }
        let parent = self.node(level + 1, index / NODE_CHILDREN)?;
        let at = (index % NODE_CHILDREN) as usize * 40;
        Ok(read_seal(&parent.bytes[at..at + 40]))
    }

    /// Leaf or node (`level`, `index`), read and opened if it is not
    /// held already.
    fn node(&mut self, level: u8, index: u32) -> Result<&mut Node, DeviceError> {
        if !self.nodes.contains_key(&(level, index)) {
            let seal = self.seal_of(level, index)?;
            let node = if seal.written() {
                let mut bytes = empty_block();
                let number = self.place_of(level, index, seal.place);
                self.inner.read_block(number, &mut bytes)?;
                if !self.open_block(tree_number(level, index, seal.place), &seal, &mut bytes) {
                    return Err(DeviceError::new(SEAL_FAILED));
                }
                Node { bytes, committed: Some(seal.place), dirty: false }
            } else {
                Node { bytes: empty_block(), committed: None, dirty: false }
            };
            self.nodes.insert((level, index), node);
        }
        Ok(self.nodes.get_mut(&(level, index)).expect("just put there"))
    }

    /// Block `number`'s seal.
    fn block_seal(&mut self, number: u32) -> Result<Seal, DeviceError> {
        let leaf = self.node(0, number / LEAF_SEALS)?;
        let at = (number % LEAF_SEALS) as usize * 32;
        Ok(read_seal(&leaf.bytes[at..at + 32]))
    }

    /// Block `number`'s seal changed to `seal`.
    fn set_block_seal(&mut self, number: u32, seal: &Seal) -> Result<(), DeviceError> {
        let leaf = self.node(0, number / LEAF_SEALS)?;
        let at = (number % LEAF_SEALS) as usize * 32;
        leaf.bytes[at..at + 16].copy_from_slice(&seal.nonce);
        leaf.bytes[at + 16..at + 32].copy_from_slice(&seal.tag);
        leaf.dirty = true;
        Ok(())
    }

    /// Whether `number` is a block of the volume, sealed (not a
    /// superblock, not the seal tree's).
    fn check_number(&self, number: u32) -> Result<(), DeviceError> {
        if number < 2 || number >= self.total {
            return Err(DeviceError::new("a block outside an encrypted volume's sealed blocks"));
        }
        Ok(())
    }

    /// Opens block `number` read from the disk into `buffer`.
    fn opened(&mut self, number: u32, buffer: &mut Block) -> Result<(), DeviceError> {
        let seal = self.block_seal(number)?;
        if !seal.written() {
            // Never written since mkfs: zeros, as a new disk's.
            buffer.fill(0);
            return Ok(());
        }
        if !self.open_block(u64::from(number), &seal, buffer) {
            return Err(DeviceError::new(SEAL_FAILED));
        }
        Ok(())
    }

    /// A superblock as read, for the volume: its MAC checked, its checks
    /// unmasked - or nothing (zeros) if it is not this volume's.
    fn superblock_read(&mut self, buffer: &mut Block) {
        let valid = Superblock::block_is_valid(buffer)
            && buffer[HEADER_AT] == CRYPTO_VERSION
            && buffer[VOLUME_ID_AT..VOLUME_ID_AT + VOLUME_ID_SIZE] == self.volume_id
            && mac_holds(&mut self.crypto, &self.super_key, buffer);
        if !valid {
            buffer.fill(0);
            return;
        }
        let generation = get_u32(buffer, 16);
        mask_checks(&mut self.crypto, &self.super_key, generation, buffer);
    }

    /// A commit's last step: the seal tree's changed leaves and nodes
    /// written (each to the place the committed tree does not use),
    /// flushed; then the superblock `block`, with the crypto header.
    fn superblock_write(&mut self, number: u32, block: &Block) -> Result<(), DeviceError> {
        let mut root = self.root;
        let mut written = Vec::new();
        for level in 0..=self.top() {
            let dirty: Vec<u32> = self.nodes.range((level, 0)..=(level, u32::MAX)).filter(|(_, n)| n.dirty).map(|(&(_, i), _)| i).collect();
            for index in dirty {
                let node = self.nodes.get(&(level, index)).expect("held");
                let place = match node.committed {
                    Some(p) => 1 - p,
                    None => 0,
                };
                let mut bytes = node.bytes.clone();
                let mut seal = self.seal_block(tree_number(level, index, place), &mut bytes);
                seal.place = place;
                let at = self.place_of(level, index, place);
                self.inner.write_block(at, &bytes)?;
                written.push((level, index, place));
                if level == self.top() {
                    root = seal;
                } else {
                    let parent = self.node(level + 1, index / NODE_CHILDREN)?;
                    let at = (index % NODE_CHILDREN) as usize * 40;
                    write_seal(&mut parent.bytes[at..at + 40], &seal);
                    parent.dirty = true;
                }
            }
        }
        self.inner.flush()?;
        let mut out = block.clone();
        out[HEADER_AT] = CRYPTO_VERSION;
        out[HEADER_AT + 1] = ALGORITHM;
        out[REGION_AT..REGION_AT + 8].copy_from_slice(&u64::from(self.total).to_le_bytes());
        out[LEAVES_AT..LEAVES_AT + 8].copy_from_slice(&u64::from(self.leaves).to_le_bytes());
        for k in 0..MOST_LEVELS {
            let count = self.levels.get(k).copied().unwrap_or(0);
            out[LEVELS_AT + 4 * k..LEVELS_AT + 4 * k + 4].copy_from_slice(&count.to_le_bytes());
        }
        write_seal(&mut out[ROOT_AT..ROOT_AT + 40], &root);
        out[MOUNT_AT..MOUNT_AT + 16].copy_from_slice(&self.mount_id);
        for (k, s) in self.slots.iter().enumerate() {
            out[SLOTS_AT + k * SLOT_SIZE..SLOTS_AT + (k + 1) * SLOT_SIZE].copy_from_slice(s);
        }
        let generation = get_u32(&out, 16);
        mask_checks(&mut self.crypto, &self.super_key, generation, &mut out);
        let mut mac = [0u8; 32];
        let super_key = self.super_key;
        self.crypto.blake2b(&mut mac, &super_key, &out[..MAC_AT]);
        out[MAC_AT..HEADER_END].copy_from_slice(&mac);
        self.inner.write_block(number, &out)?;
        // Committed once the volume's flush after it is done; a commit
        // that fails there is followed by the next, which writes these
        // places' alternatives again - the same rule as written now.
        for (level, index, place) in written {
            let node = self.nodes.get_mut(&(level, index)).expect("held");
            node.committed = Some(place);
            node.dirty = false;
        }
        self.root = root;
        Ok(())
    }
}

/// The data key and the superblock key, made from the master key.
fn keys<C: Crypto>(crypto: &mut C, master: &[u8; 32], volume_id: &[u8; VOLUME_ID_SIZE]) -> ([u8; 32], [u8; 32]) {
    let mut make = |label: &[u8]| {
        let mut input = Vec::with_capacity(label.len() + VOLUME_ID_SIZE);
        input.extend_from_slice(label);
        input.extend_from_slice(volume_id);
        let mut key = [0u8; 32];
        crypto.blake2b(&mut key, master, &input);
        key
    };
    (make(b"TaajFS data key"), make(b"TaajFS superblock key"))
}

/// Whether a superblock's MAC holds.
fn mac_holds<C: Crypto>(crypto: &mut C, super_key: &[u8; 32], block: &[u8]) -> bool {
    let mut mac = [0u8; 32];
    crypto.blake2b(&mut mac, super_key, &block[..MAC_AT]);
    // In constant time: nothing about a near miss is told.
    mac.iter().zip(&block[MAC_AT..HEADER_END]).fold(0u8, |d, (a, b)| d | (a ^ b)) == 0
}

/// The superblock's root and free-map checks (the CRC32s of those
/// blocks' plaintext) masked, or unmasked - the same XOR - with a key
/// stream of the superblock key and the generation; the extension's and
/// the volume id's CRC32s set again over the result.
fn mask_checks<C: Crypto>(crypto: &mut C, super_key: &[u8; 32], generation: u32, block: &mut [u8]) {
    let mut input = [0u8; 13 + 4];
    input[..13].copy_from_slice(b"TaajFS checks");
    input[13..].copy_from_slice(&generation.to_le_bytes());
    let mut stream = [0u8; 8];
    crypto.blake2b(&mut stream, super_key, &input);
    let root_at = SUPER_SIZE + 8;
    let map_at = SUPER_SIZE + POINTER + 8;
    for i in 0..4 {
        block[root_at + i] ^= stream[i];
        block[map_at + i] ^= stream[4 + i];
    }
    let check = block_check(&block[..SUPER8_SIZE - 4]);
    block[SUPER8_SIZE - 4..SUPER8_SIZE].copy_from_slice(&check.to_le_bytes());
    let check = block_check(&block[..VOLUME_ID_AT + VOLUME_ID_SIZE]);
    block[VOLUME_ID_AT + VOLUME_ID_SIZE..VOLUME_ID_AT + VOLUME_ID_SIZE + 4].copy_from_slice(&check.to_le_bytes());
}

fn read_seal(bytes: &[u8]) -> Seal {
    Seal {
        nonce: bytes[..16].try_into().expect("16 bytes"),
        tag: bytes[16..32].try_into().expect("16 bytes"),
        place: if bytes.len() > 32 { bytes[32] } else { 0 },
    }
}

fn write_seal(bytes: &mut [u8], seal: &Seal) {
    bytes[..16].copy_from_slice(&seal.nonce);
    bytes[16..32].copy_from_slice(&seal.tag);
    if bytes.len() > 32 {
        bytes[32] = seal.place;
    }
}

impl<D: BlockDevice, C: Crypto> BlockDevice for Sealed<D, C> {
    fn read_block(&mut self, number: u32, buffer: &mut Block) -> Result<(), DeviceError> {
        if number < 2 {
            self.inner.read_block(number, buffer)?;
            self.superblock_read(buffer);
            return Ok(());
        }
        self.check_number(number)?;
        self.inner.read_block(number, buffer)?;
        self.opened(number, buffer)
    }

    fn write_block(&mut self, number: u32, buffer: &Block) -> Result<(), DeviceError> {
        if number < 2 {
            if Superblock::block_is_valid(buffer) {
                return self.superblock_write(number, buffer);
            }
            // Not a superblock (mkfs's empty slot B): as it is.
            return self.inner.write_block(number, buffer);
        }
        self.check_number(number)?;
        let mut sealed = buffer.clone();
        let seal = self.seal_block(u64::from(number), &mut sealed);
        self.set_block_seal(number, &seal)?;
        self.inner.write_block(number, &sealed)
    }

    fn flush(&mut self) -> Result<(), DeviceError> {
        self.inner.flush()
    }

    fn read_blocks(&mut self, first: u32, buffer: &mut [u8]) -> Result<(), DeviceError> {
        let count = (buffer.len() / BLOCK_SIZE) as u32;
        if first < 2 || count == 0 {
            return self.read_blocks_one_by_one(first, buffer);
        }
        self.check_number(first)?;
        self.check_number(first + count - 1)?;
        self.inner.read_blocks(first, buffer)?;
        let mut block = empty_block();
        for (n, part) in buffer.chunks_exact_mut(BLOCK_SIZE).enumerate() {
            block.copy_from_slice(part);
            self.opened(first + n as u32, &mut block)?;
            part.copy_from_slice(&block);
        }
        Ok(())
    }

    fn write_blocks(&mut self, first: u32, buffer: &[u8]) -> Result<(), DeviceError> {
        let count = (buffer.len() / BLOCK_SIZE) as u32;
        if first < 2 || count == 0 {
            let mut block = empty_block();
            for (n, part) in buffer.chunks_exact(BLOCK_SIZE).enumerate() {
                block.copy_from_slice(part);
                self.write_block(first + n as u32, &block)?;
            }
            return Ok(());
        }
        self.check_number(first)?;
        self.check_number(first + count - 1)?;
        let mut sealed = buffer.to_vec();
        for (n, part) in sealed.chunks_exact_mut(BLOCK_SIZE).enumerate() {
            let seal = self.seal_block(u64::from(first + n as u32), part);
            self.set_block_seal(first + n as u32, &seal)?;
        }
        self.inner.write_blocks(first, &sealed)
    }

    fn write_runs(&mut self, runs: &[(u32, &[u8])]) -> Result<(), DeviceError> {
        for &(first, buffer) in runs {
            self.write_blocks(first, buffer)?;
        }
        Ok(())
    }

    fn cache_counts(&self) -> Option<(u64, u64)> {
        self.inner.cache_counts()
    }

    fn discard(&mut self, first: u32, count: u32) -> Result<(), DeviceError> {
        if !self.discarding || first < 2 || first.saturating_add(count) > self.total {
            return Ok(());
        }
        self.inner.discard(first, count)
    }

    fn discards(&mut self) -> bool {
        self.discarding && self.inner.discards()
    }

    fn blocks(&mut self) -> Option<u32> {
        // Not grown in place (the seal tree would have to move).
        Some(self.total)
    }

    fn read_medium(&mut self, number: u32, buffer: &mut Block) -> Result<(), DeviceError> {
        if number < 2 {
            self.inner.read_medium(number, buffer)?;
            self.superblock_read(buffer);
            return Ok(());
        }
        self.check_number(number)?;
        self.inner.read_medium(number, buffer)?;
        self.opened(number, buffer)
    }
}

impl<D: BlockDevice, C: Crypto> Sealed<D, C> {
    fn read_blocks_one_by_one(&mut self, first: u32, buffer: &mut [u8]) -> Result<(), DeviceError> {
        let mut block = empty_block();
        for (n, part) in buffer.chunks_exact_mut(BLOCK_SIZE).enumerate() {
            self.read_block(first + n as u32, &mut block)?;
            part.copy_from_slice(&block);
        }
        Ok(())
    }
}

impl<D: BlockDevice, C: Crypto> Sealed<D, C> {
    /// Whether block `number` has been written since mkfs (its seal is
    /// not all zeros): one never written reads as zeros, whatever the
    /// disk holds there.
    pub fn written(&mut self, number: u32) -> Result<bool, DeviceError> {
        self.check_number(number)?;
        Ok(self.block_seal(number)?.written())
    }
}
