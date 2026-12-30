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
//! - **a volume made smaller** (shrink-2): the superblock of the new
//!   size comes after a whole new seal tree, written just after the new
//!   end - inside the old one, where nothing committed is - and its MAC'd
//!   header names that tree. The old size with the old tree, or the new
//!   size with the new: one superblock write switches the two.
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
use crate::volume::Volume;
use crate::format::{
    block_check, empty_block, fit32, Block, Superblock, BLOCK_SIZE, FEATURE_ENCRYPTED, FEATURE_USER_SLOTS, POINTER, SUPER8_SIZE, SUPER_SIZE,
    FEATURE_USER_KEYS, VERSION_ENCRYPTED, VOLUME_ID_AT, VOLUME_ID_SIZE,
};
use crate::slots::{self, Binding, Costs, Slot, SlotBlock, SLOTS_MAX, USERS_KEY_NAME};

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

/// What a block sealed with a user's key reads as while that key is not
/// loaded (K184): the volume's `Error::Locked`, never a seal failure - no
/// copy is read in its place and no scrub takes it for damage.
pub const KEY_ABSENT: &str = "a block is sealed with a user's key that is not loaded";

/// The crypto header's version, and the algorithm: ChaCha20-Poly1305
/// with a BLAKE2b key per block. Version 1 (tfs-crypt-2): one copy of
/// the seal tree. Version 2 (tfs-crypt-3): the byte after the algorithm
/// says how many copies of it there are - two, as mkfs makes it now.
const CRYPTO_VERSION: u8 = 2;
const CRYPTO_VERSIONS: [u8; 2] = [1, 2];
const ALGORITHM: u8 = 1;
/// Copies of every leaf and node of the seal tree (crypto version 2):
/// each in both copies' places, the copies a half of the region apart.
/// A piece whose seal does not hold is read from the other copy, and
/// written again from it (`scrub_seals`). Without them one damaged leaf
/// would lose 128 blocks, copies of them or not.
pub const SEAL_COPIES: u8 = 2;

/// The crypto header, in the superblock's sector after version 20's 92
/// bytes (the design's table).
const HEADER_AT: usize = 92;
const COPIES_AT: usize = HEADER_AT + 2;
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

/// The master key, kept while the volume is open on a volume with user
/// slots (K109): a new user's slot wraps it. Wiped when dropped.
struct Master([u8; 32]);

impl Drop for Master {
    fn drop(&mut self) {
        for byte in self.0.iter_mut() {
            // SAFETY: a valid, aligned, exclusive reference.
            unsafe { core::ptr::write_volatile(byte, 0) };
        }
        core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
    }
}

/// A volume's master key and its volume id, out of a volume with user
/// slots opened (`Sealed::volume_key`): what the file service keeps in
/// its hold, so that it opens the volume again when it is started again,
/// with no password (k109key-1, `Sealed::try_open_user_with_key`).
/// Wiped when dropped; no Debug, so never printed.
pub struct VolumeKey {
    volume_id: [u8; VOLUME_ID_SIZE],
    master: Master,
    /// The volume's superblock generation when the key was taken: a disk
    /// whose newest superblock is older is refused (k109key-2) - an image
    /// of this same disk copied earlier and written back.
    generation: u64,
}

impl VolumeKey {
    /// Its bytes, as kept: this version, the volume id, the master key,
    /// the generation (u32 LE). Version 2 since k109key-2 (1 had no
    /// generation, and is refused: the log-in is asked once).
    pub const SIZE: usize = 1 + VOLUME_ID_SIZE + 32 + 4;
    pub const VERSION: u8 = 2;

    /// The volume it opens.
    pub fn volume_id(&self) -> [u8; VOLUME_ID_SIZE] {
        self.volume_id
    }

    /// Its bytes, into `out` (the caller wipes them once sent).
    pub fn write(&self, out: &mut [u8; VolumeKey::SIZE]) {
        out[0] = VolumeKey::VERSION;
        out[1..1 + VOLUME_ID_SIZE].copy_from_slice(&self.volume_id);
        out[1 + VOLUME_ID_SIZE..1 + VOLUME_ID_SIZE + 32].copy_from_slice(&self.master.0);
        out[1 + VOLUME_ID_SIZE + 32..].copy_from_slice(&fit32(self.generation).to_le_bytes());
    }

    /// The generation it was taken at: the oldest state it opens.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The key in `bytes`, as `write` puts it: None if they are not
    /// that (another length, another version).
    pub fn read(bytes: &[u8]) -> Option<VolumeKey> {
        if bytes.len() != VolumeKey::SIZE || bytes[0] != VolumeKey::VERSION {
            return None;
        }
        let generation = u64::from(u32::from_le_bytes(bytes[1 + VOLUME_ID_SIZE + 32..].try_into().ok()?));
        let mut key = VolumeKey { volume_id: [0; VOLUME_ID_SIZE], master: Master([0; 32]), generation };
        key.volume_id.copy_from_slice(&bytes[1..1 + VOLUME_ID_SIZE]);
        key.master.0.copy_from_slice(&bytes[1 + VOLUME_ID_SIZE..1 + VOLUME_ID_SIZE + 32]);
        Some(key)
    }
}

/// A volume's user slots (K109, `slots.rs`), as this mount has them.
struct Users {
    master: Master,
    /// What the newest committed superblock names.
    binding: Binding,
    /// What the other superblock names (None if nothing readable). A
    /// new slot block is written only where neither names a copy: so
    /// only once both name `binding`, and the other place is free. A
    /// change made while the other superblock is behind waits one
    /// commit, which writes the superblock that catches it up (TheJat-WSL
    /// 174: else two slot changes in a row wrote over the copy the
    /// older superblock names, and a newest superblock gone bad left
    /// the disk refused instead of opened at the older state).
    other: Option<Binding>,
    /// The slots now: changed since the binding's copy if `dirty`.
    block: SlotBlock,
    dirty: bool,
}

/// The device's blocks past the seal tree a volume with user slots
/// takes: its slot block's two places.
const SLOT_PLACES: u64 = 2;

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
fn geometry(total: u64) -> (u32, Vec<u32>) {
    // A volume's blocks fit a u32 (`volume_blocks` caps them, and no
    // superblock says more), so its leaves do: far fewer.
    let leaves = u32::try_from(total.div_ceil(u64::from(LEAF_SEALS))).expect("a seal tree's leaves past u32");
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

/// The blocks one copy of the seal tree takes: two places for each leaf
/// and node.
fn copy_blocks(total: u64) -> u64 {
    let (leaves, levels) = geometry(total);
    2 * (u64::from(leaves) + levels.iter().map(|&n| u64::from(n)).sum::<u64>())
}

/// The biggest volume a device of `device_blocks` holds with its seal
/// tree after it, and the tree's blocks (its copies included).
pub fn volume_blocks(device_blocks: u64) -> Option<(u64, u64)> {
    volume_blocks_with(device_blocks, SEAL_COPIES, 0)
}

/// The same for a volume with user slots (K109): two blocks more after
/// the seal tree, the slot block's places.
pub fn volume_blocks_with_slots(device_blocks: u64) -> Option<(u64, u64)> {
    volume_blocks_with(device_blocks, SEAL_COPIES, SLOT_PLACES)
}

fn volume_blocks_with(device_blocks: u64, copies: u8, tail: u64) -> Option<(u64, u64)> {
    let mut total = device_blocks.min(u64::from(u32::MAX));
    while total >= 8 {
        let region = u64::from(copies) * copy_blocks(total);
        if total + region + tail <= device_blocks {
            return Some((total, region));
        }
        // Each step gives back at least the excess.
        let over = total + region + tail - device_blocks;
        total = total.saturating_sub(over.min(u64::from(u32::MAX)).max(1));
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
    total: u64,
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
    /// Copies of the seal tree: 1 on a volume of crypto version 1, else
    /// SEAL_COPIES.
    copies: u8,
    /// Pieces of the seal tree read from another copy than the first,
    /// and copies written again from a good one, since the mount.
    mended: SealCounts,
    /// The size the volume is being made (shrink-2's `shrink_own`,
    /// grow-crypt-1's `grow_own`): the superblock written next with it
    /// moves the seal tree - inside the old end for a smaller volume,
    /// past the old tree for a bigger one.
    resizing: Option<u64>,
    /// The user slots (K109), on a volume that has them.
    users: Option<Users>,
    /// Per-user keys (K184, FEATURE_USER_KEYS): whether each seal's nonce
    /// says which key sealed its block - its first byte 0 for the
    /// volume's data key, 1 for a user's, whose number is the next two.
    /// Set from the superblock, when one is read or written.
    user_keys_on: bool,
    /// The users' data keys loaded, by user number (`add_user_key`).
    user_keys: BTreeMap<u16, [u8; 32]>,
    /// Blocks to be sealed with a user's key when next written
    /// (`BlockDevice::key_block`, from the volume): taken by the write.
    keyed: BTreeMap<u64, u16>,
    /// The generation of the newest superblock opened or written: the
    /// floor a key kept for this volume carries (`VolumeKey`, k109key-2).
    generation: u64,
}

/// The seal tree's pieces read with their copies, and what was done
/// (`Sealed::scrub_seals`; the volume's scrub adds them to its own).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SealCounts {
    /// Pieces (leaves and nodes) read with all their copies.
    pub pieces: u64,
    /// Copies that were not what was sealed, written again from a good one.
    pub mended: u64,
    /// Pieces of which no copy is what was sealed: the blocks under them
    /// cannot be read.
    pub lost: u64,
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

/// The leaf that holds block `number`'s seal.
fn leaf_of(number: u64) -> Result<u32, DeviceError> {
    u32::try_from(number / u64::from(LEAF_SEALS)).map_err(|_| DeviceError::new("a block past what a seal tree reaches"))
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
        crypto: C,
        device_blocks: u64,
        master: &[u8; 32],
        volume_id: [u8; VOLUME_ID_SIZE],
        key_name: &str,
        wrapped: &[u8; WRAPPED_SIZE],
    ) -> Result<Sealed<D, C>, OpenError> {
        Sealed::create_with_copies(inner, crypto, device_blocks, master, volume_id, key_name, wrapped, SEAL_COPIES)
    }

    /// The same, with `copies` of the seal tree: 1 makes a volume as
    /// tfs-crypt-2 made them (crypto version 1), for the tests that such
    /// volumes still open and work.
    #[doc(hidden)]
    #[allow(clippy::too_many_arguments)]
    pub fn create_with_copies(
        inner: D,
        crypto: C,
        device_blocks: u64,
        master: &[u8; 32],
        volume_id: [u8; VOLUME_ID_SIZE],
        key_name: &str,
        wrapped: &[u8; WRAPPED_SIZE],
        copies: u8,
    ) -> Result<Sealed<D, C>, OpenError> {
        Sealed::create_sized(inner, crypto, device_blocks, master, volume_id, key_name, wrapped, copies, 0)
    }

    /// `create_with_copies`, the volume sized to leave `tail` blocks after
    /// the seal tree (a volume with user slots: its slot block's places).
    #[allow(clippy::too_many_arguments)]
    fn create_sized(
        inner: D,
        mut crypto: C,
        device_blocks: u64,
        master: &[u8; 32],
        volume_id: [u8; VOLUME_ID_SIZE],
        key_name: &str,
        wrapped: &[u8; WRAPPED_SIZE],
        copies: u8,
        tail: u64,
    ) -> Result<Sealed<D, C>, OpenError> {
        if !(1..=SEAL_COPIES).contains(&copies) {
            return Err(OpenError::Damaged("the seal tree's copies are 1 or 2"));
        }
        if key_name.is_empty() || key_name.len() > KEY_NAME_MAX || key_name.contains('\0') {
            return Err(OpenError::Damaged("a key's name is 1 to 64 bytes, with no NUL"));
        }
        if volume_id == [0; VOLUME_ID_SIZE] {
            return Err(OpenError::Damaged("an encrypted volume needs a volume id"));
        }
        let (total, _) = volume_blocks_with(device_blocks, copies, tail).ok_or(OpenError::Damaged("too small a device for an encrypted volume"))?;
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
            copies,
            mended: SealCounts::default(),
            resizing: None,
            user_keys_on: false,
            user_keys: BTreeMap::new(),
            keyed: BTreeMap::new(),
            generation: 0,
            users: None,
        };
        sealed.mount_id = sealed.new_mount_id(&[0; 16]);
        Ok(sealed)
    }

    /// An encrypted volume on `inner`, opened: `unwrap` is asked for the
    /// master key of each key slot (its key's name, the volume id the
    /// wrapping is bound to, the wrapped key), and
    /// the first it gives opens the volume. The superblock slot used is
    /// the newest whose MAC holds, as the volume picks it.
    pub fn open(inner: D, crypto: C, mut unwrap: impl FnMut(&str, &[u8; VOLUME_ID_SIZE], &[u8; WRAPPED_SIZE]) -> Option<[u8; 32]>) -> Result<Sealed<D, C>, OpenError> {
        let mut inner = inner;
        let (blocks, encrypted) = read_heads(&mut inner)?;
        if blocks.iter().zip(encrypted).any(|(block, e)| e && Superblock::parse(block).features() & FEATURE_USER_SLOTS != 0) {
            // Its key slot 1 is the users' binding, not a key's: opened
            // only by a user's password (`open_user`).
            return Err(OpenError::WrongKey(alloc::vec![String::from(USERS_KEY_NAME)]));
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
        let opened = Sealed::open_with_master(inner, crypto, &blocks, encrypted, &master).map_err(|(error, _)| error);
        let mut master = master;
        master.fill(0);
        opened
    }

    /// The rest of opening, once the master key is known: the newest
    /// superblock whose MAC holds under it, and the volume as it says.
    fn open_with_master(inner: D, mut crypto: C, blocks: &[Block; 2], encrypted: [bool; 2], master: &[u8; 32]) -> Result<Sealed<D, C>, (OpenError, D)> {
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
        let Some((slot, sb)) = best else { return Err((OpenError::Damaged("no superblock's MAC holds under the key that opened it"), inner)) };
        let block = &blocks[slot];
        let volume_id = sb.volume_id;
        let (data_key, super_key) = keys(&mut crypto, &master, &volume_id);
        let total = sb.total_blocks;
        let (leaves, levels) = geometry(total);
        if get_u64(block, REGION_AT) != total
            || get_u64(block, LEAVES_AT) != u64::from(leaves)
            || (0..MOST_LEVELS).any(|k| get_u32(block, LEVELS_AT + 4 * k) != levels.get(k).copied().unwrap_or(0))
        {
            return Err((OpenError::Damaged("the seal tree's shape is not the volume's"), inner));
        }
        let copies = if block[HEADER_AT] == 1 { 1 } else { block[COPIES_AT] };
        if !(1..=SEAL_COPIES).contains(&copies) {
            return Err((OpenError::Damaged("the seal tree's copies are not 1 or 2"), inner));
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
            copies,
            mended: SealCounts::default(),
            resizing: None,
            user_keys_on: false,
            user_keys: BTreeMap::new(),
            keyed: BTreeMap::new(),
            generation: 0,
            users: None,
        };
        sealed.mount_id = sealed.new_mount_id(&last);
        sealed.user_keys_on = sb.features() & FEATURE_USER_KEYS != 0;
        sealed.generation = sb.generation;
        Ok(sealed)
    }

    /// A new encrypted volume with user slots (K109) over `inner`: as
    /// `create`, but its master key is opened by a user's password, not
    /// a key. The first user's slot is `name`'s, the master key wrapped
    /// under `wrap_key` - Argon2id's output for their password with
    /// `costs` and `salt`, which the caller ran. The slot block's two
    /// places are the two blocks after the seal tree; the first commit
    /// writes it, then the superblock naming it.
    #[allow(clippy::too_many_arguments)]
    pub fn create_with_users(
        inner: D,
        mut crypto: C,
        device_blocks: u64,
        master: &[u8; 32],
        volume_id: [u8; VOLUME_ID_SIZE],
        name: &str,
        wrap_key: &[u8; 32],
        costs: Costs,
        salt: [u8; 16],
    ) -> Result<Sealed<D, C>, OpenError> {
        if !costs.bounded() {
            return Err(OpenError::Damaged("a slot's costs are out of bounds"));
        }
        if name.is_empty() {
            return Err(OpenError::Damaged("a user slot needs a name"));
        }
        if volume_id == [0; VOLUME_ID_SIZE] {
            return Err(OpenError::Damaged("an encrypted volume needs a volume id"));
        }
        let (total, region) = volume_blocks_with(device_blocks, SEAL_COPIES, SLOT_PLACES).ok_or(OpenError::Damaged("too small a device for an encrypted volume"))?;
        let tag = slots::tag(&mut crypto, &volume_id, name);
        let wrapped = slots::wrap(&mut crypto, wrap_key, &volume_id, &tag, master);
        let mut sealed = Sealed::create_sized(inner, crypto, device_blocks, master, volume_id, USERS_KEY_NAME, &[0; WRAPPED_SIZE], SEAL_COPIES, SLOT_PLACES)?;
        debug_assert_eq!(sealed.total, total);
        let first = total + region;
        sealed.users = Some(Users {
            master: Master(*master),
            // As if the committed copy were B: the first goes to A.
            binding: Binding { places: [first, first + 1], current: 1, generation: 0, hash: [0; 32] },
            other: None,
            block: SlotBlock { generation: 0, slots: alloc::vec![Slot { tag, costs, salt, wrapped }] },
            dirty: true,
        });
        Ok(sealed)
    }

    /// An encrypted volume with user slots (K109) opened by `name`'s
    /// password. `derive` is Argon2id over the password with a slot's
    /// costs and salt (the caller's: TaajFS has no Argon2id); it is run
    /// exactly once, whatever the name - for a name with no slot, with
    /// the costs of a slot chosen by the name's tag and a random salt
    /// (`dummy`'s only if there is none) - so the time does not tell
    /// which names have one.
    ///
    /// Before the key is known, only the slot block the newest
    /// superblock names is read: the copy at its current place, whose
    /// generation and BLAKE2b are the superblock's. Once the master key
    /// is open, the superblock chosen by its MAC must name that same
    /// copy, and the copy's own MAC must hold: else `Damaged` - the disk
    /// was changed (an older slot block put back, say).
    pub fn open_user(inner: D, crypto: C, name: &str, dummy: Costs, derive: impl FnMut(&Costs, &[u8; 16]) -> [u8; 32]) -> Result<Sealed<D, C>, OpenError> {
        Sealed::try_open_user(inner, crypto, name, dummy, derive).map_err(|(error, _)| error)
    }

    /// `open_user`, the device given back with the error: the file
    /// service asks again, at the next log-in, of the same disk (k109-2).
    pub fn try_open_user(inner: D, mut crypto: C, name: &str, dummy: Costs, mut derive: impl FnMut(&Costs, &[u8; 16]) -> [u8; 32]) -> Result<Sealed<D, C>, (OpenError, D)> {
        let mut inner = inner;
        let found = match read_slot_copy(&mut inner, &mut crypto) {
            Ok(found) => found,
            Err(error) => return Err((error, inner)),
        };
        let volume_id = found.volume_id;
        let block = &found.block;
        let tag = slots::tag(&mut crypto, &volume_id, name);
        let slot = match block.find(&tag) {
            Ok(Some(slot)) => *slot,
            out_of_bounds_or_none => {
                // No slot to try: the same one Argon2id run, for nothing -
                // at a real slot's costs, chosen by the tag (TheJat-WSL
                // 174): slots made at other costs (older ones, or
                // tfstool's) take another time, and a name with no slot
                // must take one of theirs. `dummy` only if that slot's
                // costs are out of bounds (then Damaged) or none is left.
                let mut salt = [0u8; 16];
                crypto.random(&mut salt);
                let costs = match block.slots.get(usize::from(tag[0]) % block.slots.len().max(1)) {
                    Some(slot) if slot.costs.bounded() => slot.costs,
                    _ => dummy,
                };
                let mut wasted = derive(&costs, &salt);
                wasted.fill(0);
                let error = match out_of_bounds_or_none {
                    Err(why) => OpenError::Damaged(why),
                    Ok(_) => OpenError::WrongKey(alloc::vec![String::from(USERS_KEY_NAME)]),
                };
                return Err((error, inner));
            }
        };
        let mut wrap_key = derive(&slot.costs, &slot.salt);
        let master = slots::unwrap(&mut crypto, &wrap_key, &volume_id, &slot);
        wrap_key.fill(0);
        let Some(master) = master.map(Master) else { return Err((OpenError::WrongKey(alloc::vec![String::from(USERS_KEY_NAME)]), inner)) };
        Sealed::open_user_with_master(inner, crypto, found, master, true)
    }

    /// An encrypted volume with user slots opened again with the master
    /// key it was opened with before (`volume_key`, k109key-1): no
    /// password and no Argon2id run. The file service, started again,
    /// opens the system disk so with the key it kept in its hold.
    ///
    /// Stricter than a password's open: the key must be this volume's
    /// (`WrongKey` for another disk's), the newest superblock must name
    /// the slot block read, and its MAC must hold under the key. No
    /// falling back to the older superblock (`try_open_user` does, for
    /// one rotten sector): a key that opens only an older state of the
    /// disk is refused (`Damaged`), and the caller asks for a password,
    /// whose open decides as always. The same for a whole image of the
    /// disk from before the key was kept (k109key-2): its MACs hold under
    /// the same master key, so the key carries the generation it was kept
    /// at, and a newest superblock older than that is refused.
    pub fn try_open_user_with_key(inner: D, mut crypto: C, key: &VolumeKey) -> Result<Sealed<D, C>, (OpenError, D)> {
        let mut inner = inner;
        let found = match read_slot_copy(&mut inner, &mut crypto) {
            Ok(found) => found,
            Err(error) => return Err((error, inner)),
        };
        if found.volume_id != key.volume_id {
            return Err((OpenError::WrongKey(alloc::vec![String::from(USERS_KEY_NAME)]), inner));
        }
        if found.used != found.newest {
            // Not read (the disk's error: the key is kept for the next
            // start), or not what the newest superblock names.
            let error = match found.unread {
                Some(error) => OpenError::Device(error),
                None => OpenError::Damaged("the newest superblock's slot block is not the one it names"),
            };
            return Err((error, inner));
        }
        // The newest superblock's MAC, under the key: else the open below
        // would take the older one, if its MAC held.
        let (mut data_key, mut super_key) = keys(&mut crypto, &key.master.0, &key.volume_id);
        let newest_holds = mac_holds(&mut crypto, &super_key, &found.blocks[found.newest]);
        data_key.fill(0);
        super_key.fill(0);
        if !newest_holds {
            return Err((OpenError::Damaged("the newest superblock's MAC does not hold under the key kept"), inner));
        }
        // An image of this disk from before the key was last kept, written
        // back: its MACs hold (the master key is the same), but it is not
        // the state the key was kept at. Only a password opens it.
        if Superblock::parse(&found.blocks[found.newest]).generation < key.generation {
            return Err((OpenError::Damaged("the disk is older than the key kept: an earlier copy of it"), inner));
        }
        Sealed::open_user_with_master(inner, crypto, found, Master(key.master.0), false)
    }

    /// The master key of a volume with user slots, opened, and its volume
    /// id: what the file service keeps in its hold (k109key-1). None on a
    /// volume without user slots.
    pub fn volume_key(&self) -> Option<VolumeKey> {
        let users = self.users.as_ref()?;
        Some(VolumeKey { volume_id: self.volume_id, master: Master(users.master.0), generation: self.generation })
    }

    /// The rest of a user's open, once the master key is known: the
    /// volume opened at the superblock its MAC chooses, which must name
    /// the slot block read (`found`), whose own MAC must hold. With
    /// `fallback`, a chosen superblock older than the one the slots came
    /// from is taken as below; without, refused.
    fn open_user_with_master(inner: D, crypto: C, found: SlotCopy, master: Master, fallback: bool) -> Result<Sealed<D, C>, (OpenError, D)> {
        let SlotCopy { blocks, encrypted, used, binding, block, copy, .. } = found;
        let mut sealed = Sealed::open_with_master(inner, crypto, &blocks, encrypted, &master.0)?;
        // The superblock its MAC chose must name the copy used, and that
        // copy's own MAC must hold.
        let chosen = Binding::from_bytes(sealed.slots[0][KEY_NAME_MAX..].try_into().expect("72 bytes"));
        let super_key = sealed.super_key;
        if !slots::mac_holds(&mut sealed.crypto, &super_key, &copy) {
            return Err((OpenError::Damaged("the user slot block is not the one the superblock names"), sealed.into_inner()));
        }
        if chosen == Some(binding) {
            // The other superblock's binding, unchecked: it is only
            // compared with this one, and a wrong one costs a commit,
            // never a copy.
            let other = binding_of(&blocks[1 - used]);
            sealed.users = Some(Users { master, binding, other, block, dirty: false });
            return Ok(sealed);
        }
        // The superblock the slots came from failed its MAC, and the
        // volume opened at the other (TheJat-WSL 177: one rotten sector
        // must not lock its users out). The master key is known now, so
        // no second Argon2id run: the copy the chosen superblock names is
        // checked as at any open (hash, generation, its own MAC), and must
        // be older than the one the slots came from. The slots kept are
        // the newer copy's - its own MAC holds, so the key's holder made
        // it - so that falling back never brings back a slot removed (or
        // a password changed) since; they are written again by the next
        // commits (dirty; `other` unknown, so first a catch-up).
        let Some(older) = chosen.filter(|_| fallback) else { return Err((OpenError::Damaged("the user slot block is not the one the superblock names"), sealed.into_inner())) };
        let mut older_copy = empty_block();
        let readable = u32::try_from(older.place()).is_ok_and(|place| sealed.inner.read_block(u64::from(place), &mut older_copy).is_ok());
        let sound = readable
            && slots::hash(&mut sealed.crypto, &older_copy) == older.hash
            && SlotBlock::parse(&older_copy).is_ok_and(|b| b.generation == older.generation)
            && slots::mac_holds(&mut sealed.crypto, &super_key, &older_copy)
            && older.generation < binding.generation;
        if !sound {
            return Err((OpenError::Damaged("the user slot block is not the one the superblock names"), sealed.into_inner()));
        }
        sealed.users = Some(Users { master, binding: older, other: None, block, dirty: true });
        Ok(sealed)
    }

    /// The user slot block checked (`check_user_slots`), and each copy's
    /// MAC under the volume's key too: None on a volume without user
    /// slots. A slot change not yet committed is not on the disk, and
    /// not checked.
    pub fn check_user_slots(&mut self) -> Option<SlotsReport> {
        self.users.as_ref()?;
        let super_key = self.super_key;
        check_slots(&mut self.inner, &mut self.crypto, Some(&super_key))
    }

    /// The user slot block written again at both its places (K109's
    /// repair, `tfstool fsck --repair`), from the slots this open holds -
    /// those of the copy the newest sound superblock names. Nothing is
    /// written now: the next commits write it, by the rule every slot
    /// change keeps (`write_slot_block`). If the other superblock names
    /// another copy than the newest (an older generation, a copy damaged
    /// since, a binding that does not read), the first commit only writes
    /// that superblock again, naming the newest's copy; the second writes
    /// a new copy at the place neither then names. If both name the same
    /// copy, one commit. Callers commit until `user_slots_pending` is
    /// false - at most twice. Afterwards both superblocks are this open's
    /// writing and both copies they name are sound.
    pub fn rewrite_user_slots(&mut self) -> Result<(), &'static str> {
        let users = self.users.as_mut().ok_or("the volume has no user slots")?;
        users.dirty = true;
        Ok(())
    }

    /// Whether the volume's master key is opened by users' passwords.
    pub fn has_user_slots(&self) -> bool {
        self.users.is_some()
    }

    /// Whether a slot change is still to be written: after a commit, one
    /// more is needed when the change waited for the other superblock
    /// to name the current slot block (`Users::other`). Callers commit
    /// until it is false - at most twice.
    pub fn user_slots_pending(&self) -> bool {
        self.users.as_ref().is_some_and(|users| users.dirty)
    }

    /// How many user slots are in use.
    pub fn user_slots(&self) -> usize {
        self.users.as_ref().map_or(0, |users| users.block.slots.len())
    }

    /// `name`'s slot, new or changed (a new password): the master key
    /// wrapped under `wrap_key`, Argon2id's for the password with
    /// `costs` and `salt`. Written by the next commit.
    pub fn set_user_slot(&mut self, name: &str, wrap_key: &[u8; 32], costs: Costs, salt: [u8; 16]) -> Result<(), &'static str> {
        if !costs.bounded() {
            return Err("a slot's costs are out of bounds");
        }
        if name.is_empty() {
            return Err("a user slot needs a name");
        }
        let volume_id = self.volume_id;
        let tag = slots::tag(&mut self.crypto, &volume_id, name);
        let users = self.users.as_mut().ok_or("the volume has no user slots")?;
        let at = users.block.slots.iter().position(|slot| slot.tag == tag);
        if at.is_none() && users.block.slots.len() >= SLOTS_MAX {
            return Err("every user slot is in use");
        }
        let master = users.master.0;
        let wrapped = slots::wrap(&mut self.crypto, wrap_key, &volume_id, &tag, &master);
        let users = self.users.as_mut().expect("checked");
        let slot = Slot { tag, costs, salt, wrapped };
        match at {
            Some(at) => users.block.slots[at] = slot,
            None => users.block.slots.push(slot),
        }
        users.dirty = true;
        Ok(())
    }

    /// `name`'s slot removed, at the next commit. Never the last: a
    /// volume no password opens is lost.
    pub fn remove_user_slot(&mut self, name: &str) -> Result<(), &'static str> {
        let volume_id = self.volume_id;
        let tag = slots::tag(&mut self.crypto, &volume_id, name);
        let users = self.users.as_mut().ok_or("the volume has no user slots")?;
        let at = users.block.slots.iter().position(|slot| slot.tag == tag).ok_or("no user slot by that name")?;
        if users.block.slots.len() < 2 {
            return Err("the last user slot is not removed: no password would open the volume");
        }
        users.block.slots.remove(at);
        users.dirty = true;
        Ok(())
    }

    /// The volume's blocks (the seal tree is after them).
    pub fn blocks(&self) -> u64 {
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

    /// A key slot given to the key `name`, the master key `wrapped` under
    /// it (rotation, `tfstool rekey`): the empty slot. Written by the next
    /// commit (`Volume::commit_superblock`); the slots already there are
    /// kept, so a cut before it leaves the old key working, and after it
    /// both.
    pub fn add_key(&mut self, name: &str, wrapped: &[u8; WRAPPED_SIZE]) -> Result<(), &'static str> {
        if name.is_empty() || name.len() > KEY_NAME_MAX || name.contains('\0') {
            return Err("a key's name is 1 to 64 bytes, with no NUL");
        }
        if self.key_names().iter().any(|n| n == name) {
            return Err("a key slot by that name already");
        }
        if self.users.is_some() {
            // Its slot 1 is the users' binding, and `open` refuses such
            // a volume: a key slot beside it would open nothing.
            return Err("a volume with user slots is opened by its users' passwords, not keys");
        }
        let Some(slot) = self.slots.iter_mut().find(|s| s[..KEY_NAME_MAX].iter().all(|&b| b == 0)) else {
            return Err("both key slots are in use: retire one first");
        };
        slot.fill(0);
        slot[..name.len()].copy_from_slice(name.as_bytes());
        slot[KEY_NAME_MAX..].copy_from_slice(wrapped);
        Ok(())
    }

    /// The key slot of `name` emptied (its key retired), at the next
    /// commit. Never the last: a volume no key opens is lost.
    pub fn remove_key(&mut self, name: &str) -> Result<(), &'static str> {
        if self.users.is_some() && name == USERS_KEY_NAME {
            return Err("the users' slot is not a key's: users are removed by their slots");
        }
        let names = self.key_names();
        if !names.iter().any(|n| n == name) {
            return Err("no key slot by that name");
        }
        if names.len() < 2 {
            return Err("the last key slot is not emptied: no key would open the volume");
        }
        for slot in self.slots.iter_mut() {
            let length = slot[..KEY_NAME_MAX].iter().position(|&b| b == 0).unwrap_or(KEY_NAME_MAX);
            if &slot[..length] == name.as_bytes() {
                slot.fill(0);
            }
        }
        Ok(())
    }

    /// The volume id every seal is bound to (a key slot's wrapping too).
    pub fn volume_id(&self) -> [u8; VOLUME_ID_SIZE] {
        self.volume_id
    }

    /// Lets discards reach the disk (TRIM, off by default on an
    /// encrypted volume: the design's user decision).
    pub fn allow_discards(&mut self, on: bool) {
        self.discarding = on;
    }

    pub fn into_inner(self) -> D {
        self.inner
    }

    /// The disk under the seal, to look at (the tests: what is on it).
    pub fn inner_ref(&self) -> &D {
        &self.inner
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
    fn nonce(&mut self, user: u16) -> [u8; 16] {
        let mut random = [0u8; 32];
        self.crypto.random(&mut random);
        self.count += 1;
        let mut input = [0u8; 32 + 16 + 8];
        input[..32].copy_from_slice(&random);
        input[32..48].copy_from_slice(&self.mount_id);
        input[48..].copy_from_slice(&self.count.to_le_bytes());
        let mut nonce = [0u8; 16];
        self.crypto.blake2b(&mut nonce, &[], &input);
        // Per-user keys: which key, in the nonce the leaf keeps (the rest,
        // 120 or 104 bits, as drawn).
        if self.user_keys_on {
            if user == 0 {
                nonce[0] = 0;
            } else {
                nonce[0] = 1;
                nonce[1..3].copy_from_slice(&user.to_le_bytes());
            }
        }
        nonce
    }

    /// Whose key a seal's nonce says sealed its block: 0 for the volume's.
    /// None: not a mark this code makes.
    fn nonce_user(&self, nonce: &[u8; 16]) -> Option<u16> {
        if !self.user_keys_on {
            return Some(0);
        }
        match nonce[0] {
            0 => Some(0),
            1 => Some(u16::from_le_bytes([nonce[1], nonce[2]])).filter(|&user| user != 0),
            _ => None,
        }
    }

    /// The key that seals one block: made from its nonce, keyed by the
    /// data key its nonce names - the volume's, or a user's (K184). Err:
    /// a user's that is not loaded (KEY_ABSENT), or a mark not known
    /// (SEAL_FAILED).
    fn block_key(&mut self, nonce: &[u8; 16]) -> Result<[u8; 32], DeviceError> {
        let data_key = match self.nonce_user(nonce) {
            Some(0) => self.data_key,
            Some(user) => *self.user_keys.get(&user).ok_or(DeviceError::new(KEY_ABSENT))?,
            None => return Err(DeviceError::new(SEAL_FAILED)),
        };
        let mut input = [0u8; 12 + 16];
        input[..12].copy_from_slice(b"TaajFS block");
        input[12..].copy_from_slice(nonce);
        let mut key = [0u8; 32];
        self.crypto.blake2b(&mut key, &data_key, &input);
        Ok(key)
    }

    /// `block` sealed as `number` with `user`'s key (0: the volume's): in
    /// place; its seal. A user's key not loaded seals with the volume's -
    /// the volume asked for a key it was never given, and losing the
    /// write would be worse; `key_block` refuses such hints first.
    fn seal_block(&mut self, number: u64, user: u16, block: &mut [u8]) -> Seal {
        let user = if user != 0 && self.user_keys_on && self.user_keys.contains_key(&user) { user } else { 0 };
        let nonce = self.nonce(user);
        let key = self.block_key(&nonce).expect("a key loaded or the volume's");
        let tag = self.crypto.seal(&key, &aad(&self.volume_id, number), block);
        Seal { nonce, tag, place: 0 }
    }

    /// `block` opened as `number` with `seal`: in place. Ok(false) if the
    /// tag does not hold; Err(KEY_ABSENT) if its user's key is not loaded.
    fn open_block(&mut self, number: u64, seal: &Seal, block: &mut [u8]) -> Result<bool, DeviceError> {
        let key = match self.block_key(&seal.nonce) {
            Ok(key) => key,
            Err(error) if error.what == KEY_ABSENT => return Err(error),
            Err(_) => return Ok(false),
        };
        Ok(self.crypto.open(&key, &aad(&self.volume_id, number), block, &seal.tag))
    }

    /// Per-user keys from the first block written (mkfs's, before the
    /// volume's first write: the superblock that says FEATURE_USER_KEYS
    /// comes after the root's block). Refused once anything is written:
    /// seals made before say nothing of keys.
    pub fn start_user_keys(&mut self) -> Result<(), &'static str> {
        if self.root.written() || !self.nodes.is_empty() {
            return Err("per-user keys are chosen when a volume is made");
        }
        self.user_keys_on = true;
        Ok(())
    }

    /// Whether this volume has per-user keys (FEATURE_USER_KEYS).
    pub fn has_user_keys(&self) -> bool {
        self.user_keys_on
    }

    /// `user`'s key loaded (K184): 32 bytes their key ring derived for this
    /// volume. Their blocks open from now on, and blocks the volume marks
    /// as theirs are sealed with it. The data key used is made from it,
    /// bound to the volume id and the user's number.
    pub fn add_user_key(&mut self, user: u16, key: &[u8; 32]) {
        let data_key = self.user_data_key(user, key);
        self.user_keys.insert(user, data_key);
    }

    /// The key `user`'s blocks are sealed with on this volume, from the
    /// key their ring gives (keyd's VolumeKey).
    fn user_data_key(&mut self, user: u16, key: &[u8; 32]) -> [u8; 32] {
        let mut input = [0u8; 20 + VOLUME_ID_SIZE + 2];
        input[..20].copy_from_slice(b"TaajFS user data key");
        input[20..20 + VOLUME_ID_SIZE].copy_from_slice(&self.volume_id);
        input[20 + VOLUME_ID_SIZE..].copy_from_slice(&user.to_le_bytes());
        let mut data_key = [0u8; 32];
        self.crypto.blake2b(&mut data_key, key, &input);
        data_key
    }

    /// Whether `key` is the one loaded for `user` (k184-3: a second
    /// session of theirs brings it again). Compared in constant time, and
    /// the copies wiped. None if none is loaded for them.
    pub fn user_key_matches(&mut self, user: u16, key: &[u8; 32]) -> Option<bool> {
        let mut loaded = *self.user_keys.get(&user)?;
        let mut offered = self.user_data_key(user, key);
        let differ = offered.iter().zip(loaded.iter()).fold(0u8, |d, (a, b)| d | (a ^ b));
        offered.fill(0);
        loaded.fill(0);
        Some(core::hint::black_box(differ) == 0)
    }

    /// `user`'s key let go: their blocks read as KEY_ABSENT from now on.
    /// Whoever caches opened blocks above this device forgets them too
    /// (`BlockDevice::forget_cached`). Whether it was loaded.
    pub fn remove_user_key(&mut self, user: u16) -> bool {
        match self.user_keys.remove(&user) {
            Some(mut key) => {
                key.fill(0);
                true
            }
            None => false,
        }
    }

    /// Whether `user`'s key is loaded.
    pub fn user_key_loaded(&self, user: u16) -> bool {
        self.user_keys.contains_key(&user)
    }

    /// Where a leaf (level 0) or node is: its two places, in each copy.
    fn place_of(&self, level: u8, index: u32, place: u8, copy: u8) -> u64 {
        let mut base = self.total + u64::from(copy) * copy_blocks(self.total);
        let mut counts = core::iter::once(self.leaves).chain(self.levels.iter().copied());
        for _ in 0..level {
            base += 2 * u64::from(counts.next().expect("a level"));
        }
        base + 2 * u64::from(index) + u64::from(place)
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
                let (bytes, _) = self.read_piece(level, index, &seal, false)?;
                let Some(bytes) = bytes else { return Err(DeviceError::new(SEAL_FAILED)) };
                Node { bytes, committed: Some(seal.place), dirty: false }
            } else {
                Node { bytes: empty_block(), committed: None, dirty: false }
            };
            self.nodes.insert((level, index), node);
        }
        Ok(self.nodes.get_mut(&(level, index)).expect("just put there"))
    }

    /// Leaf or node (`level`, `index`) as `seal` says it was committed:
    /// read from its first copy that opens - each copy holds the same
    /// sealed bytes - and the copies before it that did not written again
    /// from it. With `all`, every copy is read (the scrub), and any that
    /// does not hold is mended. Its bytes opened (None: no copy holds);
    /// what was found.
    fn read_piece(&mut self, level: u8, index: u32, seal: &Seal, all: bool) -> Result<(Option<Block>, SealCounts), DeviceError> {
        let number = tree_number(level, index, seal.place);
        let mut counts = SealCounts { pieces: 1, ..SealCounts::default() };
        let mut bad = Vec::new();
        let mut good: Option<(Block, Block)> = None;
        let mut last_error = None;
        let mut unreadable = 0;
        for copy in 0..self.copies {
            if good.is_some() && !all {
                break;
            }
            let at = self.place_of(level, index, seal.place, copy);
            let mut sealed = empty_block();
            if let Err(error) = self.inner.read_block(at, &mut sealed) {
                last_error = Some(error);
                unreadable += 1;
                continue;
            }
            let mut bytes = sealed.clone();
            if self.open_block(number, seal, &mut bytes).unwrap_or(false) {
                if good.is_none() {
                    good = Some((sealed, bytes));
                }
            } else {
                bad.push(at);
            }
        }
        let Some((sealed, bytes)) = good else {
            counts.lost = 1;
            // A copy unreadable by the disk and none that opens: for a
            // read, the disk's error - the unread one may be whole, so
            // this is not known to be damage (a mount passes a slot over
            // for damage only, taajfs-fallback-1). The scrub (`all`)
            // counts it lost and goes on, as it did, unless no copy was
            // read at all. Every copy read and none opening: the seal's.
            return match last_error {
                Some(error) if !all || unreadable == self.copies => Err(error),
                _ => Ok((None, counts)),
            };
        };
        // The same sealed bytes in every copy: the bad ones written again.
        // (What the committed tree reaches, unchanged: a cut here leaves
        // either what was there or what should be.)
        for at in bad {
            self.inner.write_block(at, &sealed)?;
            counts.mended += 1;
        }
        if !all {
            self.mended.mended += counts.mended;
        }
        Ok((Some(bytes), counts))
    }

    /// Every leaf and node of the committed seal tree read in all its
    /// copies, each copy that does not hold written again from one that
    /// does (J116's scrub, for the seal tree: the volume's scrub does it
    /// when it ends). Then flushed.
    pub fn scrub_seals(&mut self) -> Result<SealCounts, DeviceError> {
        let mut counts = SealCounts::default();
        let mut stack = Vec::new();
        if self.root.written() {
            stack.push((self.top(), 0u32, self.root));
        }
        while let Some((level, index, seal)) = stack.pop() {
            let (bytes, found) = self.read_piece(level, index, &seal, true)?;
            counts.pieces += found.pieces;
            counts.mended += found.mended;
            counts.lost += found.lost;
            let Some(bytes) = bytes else { continue };
            if level == 0 {
                continue;
            }
            for k in 0..NODE_CHILDREN {
                let child = read_seal(&bytes[k as usize * 40..k as usize * 40 + 40]);
                if child.written() {
                    stack.push((level - 1, index * NODE_CHILDREN + k, child));
                }
            }
        }
        if counts.mended > 0 {
            self.inner.flush()?;
        }
        Ok(counts)
    }

    /// Copies of the seal tree's pieces written again from a good one
    /// since the mount, as they were read (`mended`), and the copies the
    /// tree has.
    pub fn seal_copies(&self) -> (u8, u64) {
        (self.copies, self.mended.mended)
    }

    /// The places of every leaf and node of the committed seal tree, in
    /// each copy (for the tests: what to damage).
    #[doc(hidden)]
    pub fn committed_pieces(&mut self) -> Result<Vec<Vec<u64>>, DeviceError> {
        let mut out = Vec::new();
        let mut stack = Vec::new();
        if self.root.written() {
            stack.push((self.top(), 0u32, self.root));
        }
        while let Some((level, index, seal)) = stack.pop() {
            out.push((0..self.copies).map(|c| self.place_of(level, index, seal.place, c)).collect());
            if level == 0 {
                continue;
            }
            let (Some(bytes), _) = self.read_piece(level, index, &seal, false)? else { continue };
            for k in 0..NODE_CHILDREN {
                let child = read_seal(&bytes[k as usize * 40..k as usize * 40 + 40]);
                if child.written() {
                    stack.push((level - 1, index * NODE_CHILDREN + k, child));
                }
            }
        }
        Ok(out)
    }

    /// Block `number`'s seal.
    fn block_seal(&mut self, number: u64) -> Result<Seal, DeviceError> {
        let leaf = self.node(0, leaf_of(number)?)?;
        let at = (number % u64::from(LEAF_SEALS)) as usize * 32;
        Ok(read_seal(&leaf.bytes[at..at + 32]))
    }

    /// Block `number`'s seal changed to `seal`.
    fn set_block_seal(&mut self, number: u64, seal: &Seal) -> Result<(), DeviceError> {
        let leaf = self.node(0, leaf_of(number)?)?;
        let at = (number % u64::from(LEAF_SEALS)) as usize * 32;
        leaf.bytes[at..at + 16].copy_from_slice(&seal.nonce);
        leaf.bytes[at + 16..at + 32].copy_from_slice(&seal.tag);
        leaf.dirty = true;
        Ok(())
    }

    /// Whether `number` is a block of the volume, sealed (not a
    /// superblock, not the seal tree's).
    fn check_number(&self, number: u64) -> Result<(), DeviceError> {
        if number < 2 || number >= self.total {
            return Err(DeviceError::new("a block outside an encrypted volume's sealed blocks"));
        }
        Ok(())
    }

    /// Opens block `number` read from the disk into `buffer`.
    fn opened(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        let seal = self.block_seal(number)?;
        if !seal.written() {
            // Never written since mkfs: zeros, as a new disk's.
            buffer.fill(0);
            return Ok(());
        }
        if !self.open_block(number, &seal, buffer)? {
            return Err(DeviceError::new(SEAL_FAILED));
        }
        Ok(())
    }

    /// A superblock as read, for the volume: its MAC checked, its checks
    /// unmasked - or nothing (zeros) if it is not this volume's.
    fn superblock_read(&mut self, buffer: &mut Block) {
        let valid = Superblock::block_is_valid(buffer)
            && CRYPTO_VERSIONS.contains(&buffer[HEADER_AT])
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
    /// written, then the superblock `block` (`write_tree`). A superblock
    /// of the size the volume is being made (`shrink_own`, `grow_own`)
    /// moves the seal tree first (`write_moved_tree`); one of any other
    /// size than the tree's is refused.
    fn superblock_write(&mut self, number: u64, block: &Block) -> Result<(), DeviceError> {
        let sb = Superblock::parse(block);
        let written = if sb.total_blocks == self.total {
            self.write_tree(number, block)
        } else if self.resizing != Some(sb.total_blocks) {
            return Err(DeviceError::new("a superblock of another size than the seal tree's"));
        } else {
            self.write_moved_tree(number, block, sb.total_blocks)
        };
        if written.is_ok() {
            self.generation = self.generation.max(sb.generation);
        }
        written
    }

    /// The generation of the newest superblock this mount opened or wrote.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The most blocks the volume may be made smaller to (shrink-2): the
    /// seal tree for that size must fit between the new end and the old
    /// one, so that nothing the committed tree reaches - the volume's
    /// blocks below the new end, the old seal tree after the old - is
    /// written over before the switch. As if the device ended at the
    /// old end (`volume_blocks`).
    pub fn shrink_limit(&self) -> u64 {
        volume_blocks_with(self.total, self.copies, self.tail()).map_or(0, |(total, _)| total)
    }

    /// The device's blocks the volume and its seal tree take: the
    /// volume's, then the tree's (an image file's length after a
    /// shrink).
    pub fn device_end(&self) -> u64 {
        self.device_end_at(self.total)
    }

    /// The same for a volume of `total` blocks: how long a device (an
    /// image file) must be to hold it grown to that (grow-crypt-1).
    pub fn device_end_at(&self, total: u64) -> u64 {
        total + u64::from(self.copies) * copy_blocks(total) + self.tail()
    }

    /// The fewest blocks the volume may be grown to (grow-crypt-1): its
    /// seal tree for the new size is written before the switch, so it
    /// must lie past everything the committed tree reaches - the
    /// volume's blocks, the old seal tree and the slot block's places
    /// after it. The old tree's blocks are then the grown volume's, free.
    pub fn grow_least(&self) -> u64 {
        self.device_end().min(u64::from(u32::MAX))
    }

    /// The most blocks the volume may be grown to, if the device says
    /// how many it holds: the biggest volume whose seal tree fits after
    /// it there (`volume_blocks`). None if the device cannot say.
    pub fn grow_most(&mut self) -> Option<u64> {
        let device = self.inner.blocks()?;
        Some(volume_blocks_with(device, self.copies, self.tail()).map_or(0, |(total, _)| total))
    }

    /// The volume is being made `total` blocks, bigger (grow-crypt-1): the
    /// next superblock written with that size has a whole new seal tree
    /// after it (`write_moved_tree`). Refused below `grow_least`, and if
    /// the device has no room for that tree: its last block must read.
    pub fn grow_to(&mut self, total: u64) -> Result<(), DeviceError> {
        if total < self.grow_least() {
            return Err(DeviceError::new("too little bigger for the new seal tree to lie past the old one"));
        }
        // A volume's blocks are u32s (the format's): past that, refused
        // here, before the tree's size is worked out for it.
        if u32::try_from(total).is_err() {
            return Err(DeviceError::new("the seal tree would be past the device's addresses"));
        }
        let end = self.device_end_at(total);
        // Every place is a block number (u32): the tree's last too.
        let last = u32::try_from(end - 1).map_err(|_| DeviceError::new("the seal tree would be past the device's addresses"))?;
        if self.inner.blocks().is_some_and(|blocks| blocks < end) {
            return Err(DeviceError::new("the device has no room for the volume grown and its seal tree"));
        }
        let mut block = empty_block();
        self.inner.read_block(u64::from(last), &mut block)?;
        self.resizing = Some(total);
        Ok(())
    }

    /// The blocks past the seal tree: the slot block's two places on a
    /// volume with user slots, else none.
    fn tail(&self) -> u64 {
        if self.users.is_some() { SLOT_PLACES } else { 0 }
    }

    /// The volume is being made `total` blocks (shrink-2): the next
    /// superblock written with that size moves the seal tree to just
    /// after it. Refused past `shrink_limit`.
    pub fn shrink_to(&mut self, total: u64) -> Result<(), DeviceError> {
        if total < 8 || total > self.shrink_limit() {
            return Err(DeviceError::new("too little smaller for the seal tree to move inside the old end"));
        }
        self.resizing = Some(total);
        Ok(())
    }

    /// The superblock `block`, of a volume made `total` blocks: a whole
    /// new seal tree for it - the leaves of its blocks as they are, the
    /// seals past the new end dropped (a smaller volume) or none yet for
    /// the blocks added (a bigger one: their leaves start unwritten),
    /// every node made again - written to the region just after the new
    /// end, in all its copies, and flushed; then the superblock, whose
    /// crypto header names that tree (its shape, its root), under the
    /// MAC. The region lies where the committed tree reaches nothing -
    /// between the new end and the old one for a smaller volume
    /// (`shrink_limit`), past the old tree for a bigger one
    /// (`grow_least`): a cut before the superblock leaves the old size
    /// with the old tree, untouched; after it, the new size with the new.
    /// If it fails, the old tree is this mount's again, as it was.
    fn write_moved_tree(&mut self, number: u64, block: &Block, total: u64) -> Result<(), DeviceError> {
        let (leaves, levels) = geometry(total);
        let mut nodes = BTreeMap::new();
        for index in 0..leaves.min(self.leaves) {
            let leaf = self.node(0, index)?;
            if leaf.committed.is_none() && !leaf.dirty {
                // Never written: none of its blocks has a seal.
                continue;
            }
            let mut bytes = leaf.bytes.clone();
            let kept = (total - u64::from(index) * u64::from(LEAF_SEALS)).min(u64::from(LEAF_SEALS)) as usize;
            bytes[kept * 32..].fill(0);
            nodes.insert((0, index), Node { bytes, committed: None, dirty: true });
        }
        for (level, &count) in levels.iter().enumerate() {
            for index in 0..count {
                nodes.insert((level as u8 + 1, index), Node { bytes: empty_block(), committed: None, dirty: true });
            }
        }
        let old_total = core::mem::replace(&mut self.total, total);
        let old_leaves = core::mem::replace(&mut self.leaves, leaves);
        let old_levels = core::mem::replace(&mut self.levels, levels);
        let old_nodes = core::mem::replace(&mut self.nodes, nodes);
        let old_root = core::mem::take(&mut self.root);
        match self.write_tree(number, block) {
            Ok(()) => {
                self.resizing = None;
                Ok(())
            }
            Err(error) => {
                (self.total, self.leaves, self.levels, self.nodes, self.root) = (old_total, old_leaves, old_levels, old_nodes, old_root);
                Err(error)
            }
        }
    }

    /// The seal tree's changed leaves and nodes written (each to the
    /// place the committed tree does not use), flushed; then the
    /// superblock `block`, with the crypto header.
    fn write_tree(&mut self, number: u64, block: &Block) -> Result<(), DeviceError> {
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
                let mut seal = self.seal_block(tree_number(level, index, place), 0, &mut bytes);
                seal.place = place;
                for copy in 0..self.copies {
                    let at = self.place_of(level, index, place, copy);
                    self.inner.write_block(at, &bytes)?;
                }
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
        // The user slot block (K109): a changed one written to the place
        // the committed superblock does not name - or, if the seal tree
        // moved (a shrink), to the first place after it - before the
        // flush, so it is on the disk before the superblock naming it.
        let binding = self.write_slot_block()?;
        self.inner.flush()?;
        let mut out = block.clone();
        // A volume of crypto version 1 stays one: its region has room for
        // one copy of the tree.
        out[HEADER_AT] = if self.copies == 1 { 1 } else { CRYPTO_VERSION };
        out[HEADER_AT + 1] = ALGORITHM;
        out[COPIES_AT] = if self.copies == 1 { 0 } else { self.copies };
        out[REGION_AT..REGION_AT + 8].copy_from_slice(&self.total.to_le_bytes());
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
        if let Some(binding) = &binding {
            // Key slot 1 is the users': its 72 bytes name the slot block,
            // under the MAC. And the feature, whatever the volume said
            // (format_encrypted knows nothing of slots): the CRCs are set
            // again by mask_checks below.
            out[SLOTS_AT + KEY_NAME_MAX..SLOTS_AT + SLOT_SIZE].copy_from_slice(&binding.to_bytes());
            // The features word is in the base superblock, under its own
            // checksum: encoded again through `sealed`, which sets it.
            let mut sb = Superblock::parse(&out);
            sb.features_word |= FEATURE_USER_SLOTS;
            out[..SUPER_SIZE].copy_from_slice(&sb.sealed().to_bytes());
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
        if let (Some(users), Some(binding)) = (self.users.as_mut(), binding) {
            // The superblock not written now still names what was the
            // newest's.
            users.other = Some(users.binding);
            if binding != users.binding {
                users.binding = binding;
                users.block.generation = binding.generation;
                users.dirty = false;
            }
        }
        Ok(())
    }

    /// For the superblock about to be written: the binding it is to
    /// hold, the slot block written first if it changed or must move.
    /// None on a volume without user slots. Nothing here changes the
    /// committed binding: a superblock write that fails leaves it, and
    /// the next writes the same place again.
    fn write_slot_block(&mut self) -> Result<Option<Binding>, DeviceError> {
        let first = self.total + u64::from(self.copies) * copy_blocks(self.total);
        let Some(users) = self.users.as_ref() else { return Ok(None) };
        let committed = users.binding;
        let places = [first, first + 1];
        let moved = committed.places != places;
        if !users.dirty && !moved {
            return Ok(Some(committed));
        }
        // The change waits while the other superblock names another copy
        // than the newest: the place it would go to is that copy's. This
        // commit's superblock (the other one) names `committed`, so the
        // next can write it. Not before the first copy (generation 0:
        // nothing on the disk), nor for a move (the new places are named
        // by neither).
        if !moved && committed.generation != 0 && users.other != Some(committed) {
            return Ok(Some(committed));
        }
        // Moved: the new places are free (past the new seal tree: inside
        // the old volume after a shrink, past the old slot places after
        // a grow), and the first takes it. Else the place the committed
        // superblock does not name.
        let current = if moved { 0 } else { 1 - committed.current };
        let block = SlotBlock { generation: committed.generation + 1, slots: users.block.slots.clone() };
        let super_key = self.super_key;
        let bytes = block.to_block(&mut self.crypto, &super_key);
        let hash = slots::hash(&mut self.crypto, &bytes);
        let at = u32::try_from(places[usize::from(current)]).map_err(|_| DeviceError::new("the slot block's place is past the device's addresses"))?;
        self.inner.write_block(u64::from(at), &bytes)?;
        Ok(Some(Binding { places, current, generation: block.generation, hash }))
    }
}

/// The slot block a superblock names (K109), from its plaintext: where
/// its two places are and which is current. None on any other
/// superblock. What it says is checked only by opening the volume.
pub fn user_slot_binding(superblock: &[u8]) -> Option<Binding> {
    binding_of(superblock)
}

/// Whether `device` holds an encrypted volume opened by users' passwords
/// (K109): by its superblocks' plaintext, with no key and no Argon2id. A
/// file service at start: locked until a log-in, then `try_open_user`.
pub fn holds_user_slots<D: BlockDevice>(device: &mut D) -> bool {
    match read_heads(device) {
        Ok((blocks, encrypted)) => (0..2).any(|s| encrypted[s] && binding_of(&blocks[s]).is_some()),
        Err(_) => false,
    }
}

/// What `tfstool fsck` finds of a volume's user slot block (K109).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotsReport {
    /// What superblocks A and B name, as they say it (None: neither a
    /// user-slot superblock nor a binding that reads).
    pub bindings: [Option<Binding>; 2],
    /// Which superblock is the newest (by its generation): its copy is
    /// the one every log-in reads.
    pub newest: usize,
    /// The slots in the newest superblock's copy (0 if it does not read).
    pub slots: usize,
    /// Whether the copies' MACs were checked: only with the volume open.
    pub macs_checked: bool,
    /// Every problem, in words, each naming the superblock it is under.
    pub problems: Vec<String>,
    /// What was not checked, and why (not problems).
    pub notes: Vec<String>,
}

impl SlotsReport {
    pub fn is_clean(&self) -> bool {
        self.problems.is_empty()
    }
}

/// The user slot block of the volume on `device` checked with no key
/// (K109, `tfstool fsck`): None if no superblock is a user-slot one.
/// For each valid encrypted superblock: key slot 1 named `users` and
/// FEATURE_USER_SLOTS together; its binding reads; its two places are
/// the two blocks after its seal tree, on the device; the copy at the
/// current place has the BLAKE2b and generation the binding says, and
/// is a slot block (`slots::check_block`). Across the two: the older
/// superblock names the same copy or an older one at the other place
/// (what a cut during a slot change falls back to). Every superblock's
/// copy is checked, not only the newest's: the older one's is the
/// fallback (TheJat-WSL 177) - but not an older superblock from before a
/// resize (a note says so), whose copy may be cut off with the device.
/// The MACs need the key: `Sealed::check_user_slots`.
pub fn check_user_slots<D: BlockDevice, C: Crypto>(device: &mut D, crypto: &mut C) -> Option<SlotsReport> {
    check_slots(device, crypto, None)
}

fn check_slots<D: BlockDevice, C: Crypto>(device: &mut D, crypto: &mut C, super_key: Option<&[u8; 32]>) -> Option<SlotsReport> {
    let (blocks, encrypted) = read_heads(device).ok()?;
    let letter = |s: usize| if s == 0 { 'A' } else { 'B' };
    let named_users = |block: &[u8]| {
        let name = &block[SLOTS_AT..SLOTS_AT + KEY_NAME_MAX];
        let length = name.iter().position(|&b| b == 0).unwrap_or(KEY_NAME_MAX);
        &name[..length] == USERS_KEY_NAME.as_bytes()
    };
    let featured = |block: &[u8]| Superblock::parse(block).features() & FEATURE_USER_SLOTS != 0;
    let users: Vec<usize> = (0..2).filter(|&s| encrypted[s] && (named_users(&blocks[s]) || featured(&blocks[s]))).collect();
    if users.is_empty() {
        return None;
    }
    let mut problems = Vec::new();
    let mut notes = Vec::new();
    let device_blocks = device.blocks();
    let generation = |s: usize| Superblock::parse(&blocks[s]).generation;
    let newest = if users.len() == 2 { usize::from(generation(1) > generation(0)) } else { users[0] };
    let mut bindings = [None, None];
    let mut slots_in = [None, None];
    for s in 0..2 {
        if !encrypted[s] {
            continue;
        }
        let block = &blocks[s];
        let x = letter(s);
        match (named_users(block), featured(block)) {
            (true, true) => {}
            (false, false) => {
                problems.push(alloc::format!("superblock {x} names no slot block, but the other superblock does"));
                continue;
            }
            (true, false) => problems.push(alloc::format!("superblock {x}: its key slot 1 is the users', but it lacks the user-slots feature")),
            (false, true) => problems.push(alloc::format!("superblock {x}: it has the user-slots feature, but its key slot 1 is not the users'")),
        }
        let Some(binding) = Binding::from_bytes(block[SLOTS_AT + KEY_NAME_MAX..SLOTS_AT + SLOT_SIZE].try_into().expect("72 bytes")) else {
            problems.push(alloc::format!("superblock {x}: its binding of the slot block does not read (a current place past 1, one place twice, or spare bytes set)"));
            continue;
        };
        bindings[s] = Some(binding);
        let sb = Superblock::parse(block);
        let copies = if block[HEADER_AT] == 1 { 1 } else { block[COPIES_AT] };
        if (1..=SEAL_COPIES).contains(&copies) {
            let first = sb.total_blocks + u64::from(copies) * copy_blocks(sb.total_blocks);
            if binding.places != [first, first + 1] {
                problems.push(alloc::format!(
                    "superblock {x}: the slot block's places are {} and {}, not the two blocks after the seal tree ({first} and {})",
                    binding.places[0],
                    binding.places[1],
                    first + 1
                ));
            }
        }
        if s != newest && sb.total_blocks != Superblock::parse(&blocks[newest]).total_blocks {
            // From before a resize: its volume and seal tree are not the
            // device's now (a shrunk image is cut short past the new end),
            // so its copy is no fallback. The next commit replaces it.
            notes.push(alloc::format!("superblock {x} is from before a resize ({} blocks, now {}): its copy is not checked", sb.total_blocks, Superblock::parse(&blocks[newest]).total_blocks));
            continue;
        }
        let place = binding.place();
        if device_blocks.is_some_and(|n| place >= n) || u32::try_from(place).is_err() {
            problems.push(alloc::format!("superblock {x}: its slot block copy at {place} is past the device's end"));
            continue;
        }
        let mut copy = empty_block();
        if let Err(error) = device.read_block(place, &mut copy) {
            problems.push(alloc::format!("superblock {x}: its slot block copy at {place} does not read: {error}"));
            continue;
        }
        if slots::hash(crypto, &copy) != binding.hash {
            problems.push(alloc::format!("superblock {x}: the copy at {place} is not the one it names (its BLAKE2b differs)"));
            continue;
        }
        let (parsed, found) = slots::check_block(&copy);
        for why in found {
            problems.push(alloc::format!("superblock {x}: the copy at {place}: {why}"));
        }
        let Some(parsed) = parsed else { continue };
        if parsed.generation != binding.generation {
            problems.push(alloc::format!("superblock {x}: the copy at {place} is generation {}, not the {} it names", parsed.generation, binding.generation));
        }
        if let Some(key) = super_key {
            if !slots::mac_holds(crypto, key, &copy) {
                problems.push(alloc::format!("superblock {x}: the copy at {place}: its MAC does not hold under the volume's key"));
            }
        }
        slots_in[s] = Some(parsed.slots.len());
    }
    if let (Some(new), Some(old)) = (bindings[newest], bindings[1 - newest]) {
        let (n, o) = (letter(newest), letter(1 - newest));
        if new.places != old.places {
            // A resize between them: each names its own places, checked above.
        } else if old.generation > new.generation {
            problems.push(alloc::format!("superblock {o}, the older, names a newer slot block (generation {}) than {n} (generation {})", old.generation, new.generation));
        } else if old.generation == new.generation && old != new {
            problems.push(alloc::format!("superblocks {n} and {o} name generation {} differently", new.generation));
        } else if old.generation < new.generation && old.current == new.current {
            problems.push(alloc::format!("superblocks {n} and {o} name two generations at one place: the older's copy was written over"));
        }
    }
    Some(SlotsReport { bindings, newest, slots: slots_in[newest].unwrap_or(0), macs_checked: super_key.is_some(), problems, notes })
}

/// What a user's open reads before any key (`read_slot_copy`).
struct SlotCopy {
    blocks: [Block; 2],
    encrypted: [bool; 2],
    /// The newest encrypted superblock (by its generation, unchecked).
    newest: usize,
    /// The superblock whose slot block was read: the newest whose copy
    /// is what it names.
    used: usize,
    binding: Binding,
    block: SlotBlock,
    copy: Block,
    /// The newest superblock's volume id.
    volume_id: [u8; VOLUME_ID_SIZE],
    /// A copy named that could not be read (the disk's error), skipped
    /// for an older one: a key kept is not judged by it (k109key-2).
    unread: Option<DeviceError>,
}

/// Both superblocks, and the slot block the newest that can be read
/// names: the copy at its current place, whose generation and BLAKE2b
/// are the superblock's. `NotEncrypted` if neither names one; `Device`
/// if none was found and one could not be read; `Damaged` if no copy
/// named is what its superblock says.
fn read_slot_copy<D: BlockDevice, C: Crypto>(inner: &mut D, crypto: &mut C) -> Result<SlotCopy, OpenError> {
    let (blocks, encrypted) = read_heads(inner)?;
    // The newest superblock first (by its generation, which cannot be
    // checked yet: a changed one is found by its MAC later).
    let mut order: Vec<usize> = (0..2).filter(|&s| encrypted[s]).collect();
    order.sort_by_key(|&s| core::cmp::Reverse(Superblock::parse(&blocks[s]).generation));
    let mut unread = None;
    for &s in &order {
        let Some(binding) = binding_of(&blocks[s]) else { continue };
        let mut copy = empty_block();
        let Ok(place) = u32::try_from(binding.place()) else { continue };
        if let Err(error) = inner.read_block(u64::from(place), &mut copy) {
            unread = Some(error);
            continue;
        }
        if slots::hash(crypto, &copy) != binding.hash {
            continue;
        }
        match SlotBlock::parse(&copy) {
            Ok(block) if block.generation == binding.generation => {
                let volume_id: [u8; VOLUME_ID_SIZE] = blocks[order[0]][VOLUME_ID_AT..VOLUME_ID_AT + VOLUME_ID_SIZE].try_into().expect("16 bytes");
                return Ok(SlotCopy { newest: order[0], used: s, binding, block, copy, volume_id, blocks, encrypted, unread });
            }
            _ => continue,
        }
    }
    if order.iter().all(|&s| binding_of(&blocks[s]).is_none()) {
        return Err(OpenError::NotEncrypted);
    }
    if let Some(error) = unread {
        return Err(OpenError::Device(error));
    }
    Err(OpenError::Damaged("the user slot block is not the one the superblock names"))
}

/// Both superblocks read, and which are an encrypted volume's.
fn read_heads<D: BlockDevice>(inner: &mut D) -> Result<([Block; 2], [bool; 2]), OpenError> {
    let mut blocks = [empty_block(), empty_block()];
    let mut encrypted = [false; 2];
    for (slot, block) in blocks.iter_mut().enumerate() {
        if inner.read_block(slot as u64, block).is_ok() && Superblock::block_is_valid(block) {
            let sb = Superblock::parse(block);
            encrypted[slot] = sb.version >= VERSION_ENCRYPTED && sb.features() & FEATURE_ENCRYPTED != 0 && CRYPTO_VERSIONS.contains(&block[HEADER_AT]) && block[HEADER_AT + 1] == ALGORITHM;
        }
    }
    if !encrypted.contains(&true) {
        return Err(OpenError::NotEncrypted);
    }
    Ok((blocks, encrypted))
}

/// A superblock's binding of the user slot block: key slot 1 named
/// `users`, its 72 bytes the `Binding`. None on any other.
fn binding_of(block: &[u8]) -> Option<Binding> {
    let name = &block[SLOTS_AT..SLOTS_AT + KEY_NAME_MAX];
    let length = name.iter().position(|&b| b == 0).unwrap_or(KEY_NAME_MAX);
    if &name[..length] != USERS_KEY_NAME.as_bytes() || Superblock::parse(block).features() & FEATURE_USER_SLOTS == 0 {
        return None;
    }
    Binding::from_bytes(block[SLOTS_AT + KEY_NAME_MAX..SLOTS_AT + SLOT_SIZE].try_into().expect("72 bytes"))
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
    fn read_block(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        if number < 2 {
            self.inner.read_block(number, buffer)?;
            self.superblock_read(buffer);
            return Ok(());
        }
        self.check_number(number)?;
        self.inner.read_block(number, buffer)?;
        self.opened(number, buffer)
    }

    fn write_block(&mut self, number: u64, buffer: &Block) -> Result<(), DeviceError> {
        if number < 2 {
            if Superblock::block_is_valid(buffer) {
                return self.superblock_write(number, buffer);
            }
            // Not a superblock (mkfs's empty slot B): as it is.
            return self.inner.write_block(number, buffer);
        }
        self.check_number(number)?;
        let mut sealed = buffer.clone();
        let user = self.keyed.remove(&number).unwrap_or(0);
        let seal = self.seal_block(number, user, &mut sealed);
        self.set_block_seal(number, &seal)?;
        self.inner.write_block(number, &sealed)
    }

    fn flush(&mut self) -> Result<(), DeviceError> {
        self.inner.flush()
    }

    fn read_blocks(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        let count = (buffer.len() / BLOCK_SIZE) as u64;
        if first < 2 || count == 0 {
            return self.read_blocks_one_by_one(first, buffer);
        }
        self.check_number(first)?;
        self.check_number(first + count - 1)?;
        self.inner.read_blocks(first, buffer)?;
        let mut block = empty_block();
        for (n, part) in buffer.chunks_exact_mut(BLOCK_SIZE).enumerate() {
            block.copy_from_slice(part);
            self.opened(first + n as u64, &mut block)?;
            part.copy_from_slice(&block);
        }
        Ok(())
    }

    fn write_blocks(&mut self, first: u64, buffer: &[u8]) -> Result<(), DeviceError> {
        let count = (buffer.len() / BLOCK_SIZE) as u64;
        if first < 2 || count == 0 {
            let mut block = empty_block();
            for (n, part) in buffer.chunks_exact(BLOCK_SIZE).enumerate() {
                block.copy_from_slice(part);
                self.write_block(first + n as u64, &block)?;
            }
            return Ok(());
        }
        self.check_number(first)?;
        self.check_number(first + count - 1)?;
        let mut sealed = buffer.to_vec();
        for (n, part) in sealed.chunks_exact_mut(BLOCK_SIZE).enumerate() {
            let user = self.keyed.remove(&(first + n as u64)).unwrap_or(0);
            let seal = self.seal_block(first + n as u64, user, part);
            self.set_block_seal(first + n as u64, &seal)?;
        }
        self.inner.write_blocks(first, &sealed)
    }

    fn write_runs(&mut self, runs: &[(u64, &[u8])]) -> Result<(), DeviceError> {
        for &(first, buffer) in runs {
            self.write_blocks(first, buffer)?;
        }
        Ok(())
    }

    fn cache_counts(&self) -> Option<(u64, u64)> {
        self.inner.cache_counts()
    }

    fn cache_held(&self) -> usize {
        self.inner.cache_held()
    }

    fn cache_limit(&mut self, blocks: Option<usize>) -> usize {
        self.inner.cache_limit(blocks)
    }

    fn discard(&mut self, first: u64, count: u64) -> Result<(), DeviceError> {
        if !self.discarding || first < 2 || first.saturating_add(count) > self.total {
            return Ok(());
        }
        self.inner.discard(first, count)
    }

    fn discards(&mut self) -> bool {
        self.discarding && self.inner.discards()
    }

    /// Taken by the block's next write; a hint for a user whose key is
    /// not loaded, or on a volume without per-user keys, is not kept.
    fn key_block(&mut self, number: u64, user: u16) {
        if user == 0 || !self.user_keys_on || !self.user_keys.contains_key(&user) {
            self.keyed.remove(&number);
        } else {
            self.keyed.insert(number, user);
        }
    }

    fn user_key(&self, user: u16) -> Option<bool> {
        self.user_keys_on.then(|| self.user_keys.contains_key(&user))
    }

    fn load_user_key(&mut self, user: u16, key: &[u8; 32]) -> bool {
        if !self.user_keys_on || user == 0 {
            return false;
        }
        self.add_user_key(user, key);
        true
    }

    fn drop_user_key(&mut self, user: u16) -> bool {
        self.remove_user_key(user)
    }

    fn user_key_is(&mut self, user: u16, key: &[u8; 32]) -> Option<bool> {
        if !self.user_keys_on {
            return None;
        }
        self.user_key_matches(user, key)
    }

    fn blocks(&mut self) -> Option<u64> {
        // What the volume may grow to (grow-crypt-1): as far as the
        // device holds it with its seal tree after - if that is past
        // the old tree, else its own size.
        let least = self.grow_least();
        Some(self.grow_most().filter(|&most| most >= least).unwrap_or(self.total))
    }

    fn scrub_own(&mut self) -> Result<Option<(u64, u64, u64)>, DeviceError> {
        let counts = self.scrub_seals()?;
        Ok(Some((counts.pieces, counts.mended, counts.lost)))
    }

    fn shrinks_to(&mut self) -> Option<u64> {
        Some(self.shrink_limit())
    }

    fn shrink_own(&mut self, total: u64) -> Result<(), DeviceError> {
        self.shrink_to(total)
    }

    fn grows_from(&mut self) -> Option<u64> {
        Some(self.grow_least())
    }

    fn grow_own(&mut self, total: u64) -> Result<(), DeviceError> {
        self.grow_to(total)
    }

    fn rewrite_own_slots(&mut self) -> bool {
        self.rewrite_user_slots().is_ok()
    }

    fn own_slots_pending(&self) -> bool {
        self.user_slots_pending()
    }

    fn check_own_slots(&mut self) -> Option<SlotsReport> {
        self.check_user_slots()
    }

    fn read_medium(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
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
    fn read_blocks_one_by_one(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        let mut block = empty_block();
        for (n, part) in buffer.chunks_exact_mut(BLOCK_SIZE).enumerate() {
            self.read_block(first + n as u64, &mut block)?;
            part.copy_from_slice(&block);
        }
        Ok(())
    }
}

impl<D: BlockDevice, C: Crypto> Sealed<D, C> {
    /// Whether block `number` has been written since mkfs (its seal is
    /// not all zeros): one never written reads as zeros, whatever the
    /// disk holds there.
    pub fn written(&mut self, number: u64) -> Result<bool, DeviceError> {
        self.check_number(number)?;
        Ok(self.block_seal(number)?.written())
    }
}

/// What changes a volume's key slots: `Sealed`, or a device holding one.
pub trait KeySlots {
    fn add_key(&mut self, name: &str, wrapped: &[u8; WRAPPED_SIZE]) -> Result<(), &'static str>;
    fn remove_key(&mut self, name: &str) -> Result<(), &'static str>;
}

impl<D: BlockDevice, C: Crypto> KeySlots for Sealed<D, C> {
    fn add_key(&mut self, name: &str, wrapped: &[u8; WRAPPED_SIZE]) -> Result<(), &'static str> {
        Sealed::add_key(self, name, wrapped)
    }
    fn remove_key(&mut self, name: &str) -> Result<(), &'static str> {
        Sealed::remove_key(self, name)
    }
}

impl<D: BlockDevice + KeySlots> KeySlots for crate::cache::Cache<D> {
    fn add_key(&mut self, name: &str, wrapped: &[u8; WRAPPED_SIZE]) -> Result<(), &'static str> {
        self.device_mut().add_key(name, wrapped)
    }
    fn remove_key(&mut self, name: &str) -> Result<(), &'static str> {
        self.device_mut().remove_key(name)
    }
}

/// The volume's key changed (rotation): the master key, `wrapped` under
/// the new key `name`, put in the empty slot and committed; then the
/// slot of `retire` emptied, in two commits, so that neither superblock
/// keeps it. The data is not touched (the master key is the same).
///
/// A cut at any write leaves a slot that opens the volume: before the
/// first commit, the old key's; from it to the third, both keys' (each
/// superblock has one or the other, and opening tries every slot of
/// both); after, the new key's alone.
pub fn rekey<D: BlockDevice + KeySlots>(volume: &mut Volume<D>, retire: &str, name: &str, wrapped: &[u8; WRAPPED_SIZE]) -> Result<(), crate::volume::Error> {
    use crate::volume::Error;
    if retire == name {
        return Err(Error::Encrypted("the new key's name is the old one's: give it another"));
    }
    volume.device_mut().add_key(name, wrapped).map_err(Error::Encrypted)?;
    volume.commit_superblock()?;
    volume.device_mut().remove_key(retire).map_err(Error::Encrypted)?;
    volume.commit_superblock()?;
    volume.commit_superblock()
}

