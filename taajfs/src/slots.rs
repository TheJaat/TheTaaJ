//! The system disk's user key slots (K109, docs/design/disk-encryption.md):
//! an encrypted volume whose master key each user's password opens.
//!
//! A volume with FEATURE_USER_SLOTS keeps, besides its superblocks, a
//! *slot block*: one 4096-byte block in the clear (it is read before any
//! key is known), past the seal tree, in two places. It holds up to
//! SLOTS_MAX slots, one a user:
//!
//! - a **tag**: BLAKE2b-128 keyed by the volume id over "TaajFS user" and
//!   the name. It finds a name's slot, and no name is on the disk;
//! - Argon2id's **costs** and **salt**, for the password;
//! - the **master key wrapped** under what Argon2id makes of the
//!   password: a random nonce of 24, a key made from it, ChaCha20-
//!   Poly1305 bound to the volume id and the tag (`wrap`).
//!
//! **The superblock names the current copy** (`Binding`, in key slot 1's
//! 72 bytes, under its MAC): its two places, which of them is current,
//! its generation and its BLAKE2b-256. Before the unlock only that copy
//! is read - the other is never tried - so one Argon2id run answers
//! every log-in, known name or not; and an older copy put back is not
//! the superblock's, found before Argon2id and, once the key is open, by
//! the superblock's MAC, which changes with every commit. The block's own
//! MAC (keyed by the superblock key) is a second check.
//!
//! The password's Argon2id is not here: TaajFS keeps to core and alloc,
//! and its caller runs it (`Sealed::open_user`'s `derive`).

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use crate::format::{empty_block, Block, BLOCK_SIZE, VOLUME_ID_SIZE};
use crate::seal::{Crypto, WRAPPED_SIZE};

/// The most slots, users, a slot block holds.
pub const SLOTS_MAX: usize = 32;
/// Key slot 1's name in the superblock on a volume with user slots: its
/// 72 bytes are then the `Binding`.
pub const USERS_KEY_NAME: &str = "users";

const MAGIC: &[u8; 8] = b"TaajSlot";
const VERSION: u32 = 1;
const COUNT_AT: usize = 20;
const HEADER: usize = 24;
const SLOT: usize = 124;
const TAG_AT: usize = 0;
const COSTS_AT: usize = 16;
const SALT_AT: usize = 28;
const WRAPPED_AT: usize = 44;
/// Where the slot block's MAC is: after the 32 slots.
pub const MAC_AT: usize = HEADER + SLOTS_MAX * SLOT;
const MAC_END: usize = MAC_AT + 32;

/// Argon2id's costs for one slot. Bounded on read (TheJat-WSL's review,
/// point 1): the slot block is used before anything can check it, so a
/// changed one must not choose costs that run fs out of memory or hang
/// it at every start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Costs {
    pub passes: u32,
    /// KiB.
    pub memory: u32,
    pub lanes: u32,
}

/// A new slot's costs, and the dummy's (TheJat-WSL's point 8): users-3's
/// for a new password (64 MiB, 3 passes, one lane), so a slot and
/// `/etc/users` cost a guesser the same. tfstool and the file service
/// both make slots with them.
pub const NEW_COSTS: Costs = Costs { passes: 3, memory: 64 * 1024, lanes: 1 };

impl Costs {
    pub const PASSES_MIN: u32 = 1;
    pub const PASSES_MAX: u32 = 16;
    pub const MEMORY_MIN: u32 = 8 * 1024;
    pub const MEMORY_MAX: u32 = 256 * 1024;

    /// Within the bounds: passes 1 to 16, memory 8 to 256 MiB, one lane
    /// (as the keyring crate's).
    pub fn bounded(&self) -> bool {
        (Self::PASSES_MIN..=Self::PASSES_MAX).contains(&self.passes) && (Self::MEMORY_MIN..=Self::MEMORY_MAX).contains(&self.memory) && self.lanes == 1
    }
}

/// One user's slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub tag: [u8; 16],
    pub costs: Costs,
    pub salt: [u8; 16],
    pub wrapped: [u8; WRAPPED_SIZE],
}

/// The slot block, as read or to be written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotBlock {
    pub generation: u64,
    pub slots: Vec<Slot>,
}

/// What a slot block that cannot be read is.
pub const NOT_SLOTS: &str = "not a slot block";

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().expect("4 bytes"))
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("8 bytes"))
}

impl SlotBlock {
    /// A slot block's bytes read: its magic, version and count. Every
    /// slot is kept as it is, its costs bounded or not: `find` is what
    /// refuses a slot out of bounds.
    pub fn parse(block: &[u8]) -> Result<SlotBlock, &'static str> {
        if block.len() != BLOCK_SIZE || &block[..8] != MAGIC || u32_at(block, 8) != VERSION {
            return Err(NOT_SLOTS);
        }
        let count = u32_at(block, COUNT_AT) as usize;
        if count > SLOTS_MAX {
            return Err("a slot block says more slots than it holds");
        }
        let slots = (0..count)
            .map(|k| {
                let s = &block[HEADER + k * SLOT..HEADER + (k + 1) * SLOT];
                Slot {
                    tag: s[TAG_AT..TAG_AT + 16].try_into().expect("16 bytes"),
                    costs: Costs { passes: u32_at(s, COSTS_AT), memory: u32_at(s, COSTS_AT + 4), lanes: u32_at(s, COSTS_AT + 8) },
                    salt: s[SALT_AT..SALT_AT + 16].try_into().expect("16 bytes"),
                    wrapped: s[WRAPPED_AT..WRAPPED_AT + WRAPPED_SIZE].try_into().expect("72 bytes"),
                }
            })
            .collect();
        Ok(SlotBlock { generation: u64_at(block, 12), slots })
    }

    /// Its bytes, with its MAC under `super_key`. Slots past the count
    /// are zeros.
    pub fn to_block<C: Crypto>(&self, crypto: &mut C, super_key: &[u8; 32]) -> Block {
        assert!(self.slots.len() <= SLOTS_MAX, "at most {SLOTS_MAX} slots");
        let mut block = empty_block();
        block[..8].copy_from_slice(MAGIC);
        block[8..12].copy_from_slice(&VERSION.to_le_bytes());
        block[12..20].copy_from_slice(&self.generation.to_le_bytes());
        block[COUNT_AT..COUNT_AT + 4].copy_from_slice(&(self.slots.len() as u32).to_le_bytes());
        for (k, slot) in self.slots.iter().enumerate() {
            let s = &mut block[HEADER + k * SLOT..HEADER + (k + 1) * SLOT];
            s[TAG_AT..TAG_AT + 16].copy_from_slice(&slot.tag);
            s[COSTS_AT..COSTS_AT + 4].copy_from_slice(&slot.costs.passes.to_le_bytes());
            s[COSTS_AT + 4..COSTS_AT + 8].copy_from_slice(&slot.costs.memory.to_le_bytes());
            s[COSTS_AT + 8..COSTS_AT + 12].copy_from_slice(&slot.costs.lanes.to_le_bytes());
            s[SALT_AT..SALT_AT + 16].copy_from_slice(&slot.salt);
            s[WRAPPED_AT..WRAPPED_AT + WRAPPED_SIZE].copy_from_slice(&slot.wrapped);
        }
        let mut mac = [0u8; 32];
        crypto.blake2b(&mut mac, super_key, &block[..MAC_AT]);
        block[MAC_AT..MAC_END].copy_from_slice(&mac);
        block
    }

    /// The slot with `tag`. `Err` if it is there with costs out of
    /// bounds: the block was changed, and it is not to be used.
    pub fn find(&self, tag: &[u8; 16]) -> Result<Option<&Slot>, &'static str> {
        match self.slots.iter().find(|slot| &slot.tag == tag) {
            Some(slot) if !slot.costs.bounded() => Err("a slot's costs are out of bounds: the slot block looks changed"),
            found => Ok(found),
        }
    }
}

/// Whether a slot block's own MAC holds under `super_key`, in constant
/// time.
pub fn mac_holds<C: Crypto>(crypto: &mut C, super_key: &[u8; 32], block: &[u8]) -> bool {
    let mut mac = [0u8; 32];
    crypto.blake2b(&mut mac, super_key, &block[..MAC_AT]);
    mac.iter().zip(&block[MAC_AT..MAC_END]).fold(0u8, |d, (a, b)| d | (a ^ b)) == 0
}

/// A whole block's BLAKE2b-256, unkeyed: what the superblock binds.
pub fn hash<C: Crypto>(crypto: &mut C, block: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    crypto.blake2b(&mut out, &[], block);
    out
}

/// A name's tag: BLAKE2b-128 keyed by the volume id over "TaajFS user"
/// and the name.
pub fn tag<C: Crypto>(crypto: &mut C, volume_id: &[u8; VOLUME_ID_SIZE], name: &str) -> [u8; 16] {
    let mut input = Vec::with_capacity(11 + name.len());
    input.extend_from_slice(b"TaajFS user");
    input.extend_from_slice(name.as_bytes());
    let mut out = [0u8; 16];
    crypto.blake2b(&mut out, volume_id, &input);
    out
}

fn wrap_aad(volume_id: &[u8; VOLUME_ID_SIZE], tag: &[u8; 16]) -> [u8; VOLUME_ID_SIZE + 16 + 16] {
    let mut aad = [0u8; VOLUME_ID_SIZE + 32];
    aad[..16].copy_from_slice(b"TaajFS user slot");
    aad[16..16 + VOLUME_ID_SIZE].copy_from_slice(volume_id);
    aad[16 + VOLUME_ID_SIZE..].copy_from_slice(tag);
    aad
}

fn nonce_key<C: Crypto>(crypto: &mut C, wrap_key: &[u8; 32], nonce: &[u8]) -> [u8; 32] {
    let mut key = [0u8; 32];
    crypto.blake2b(&mut key, wrap_key, nonce);
    key
}

/// The master key wrapped under `wrap_key` (Argon2id's output for the
/// password): a random nonce of 24, a key for it alone (BLAKE2b keyed by
/// `wrap_key`), ChaCha20-Poly1305 with a zero nonce, bound to the volume
/// id and the slot's tag - keyd's sealed form, so a slot cannot be moved
/// to another volume or name.
pub fn wrap<C: Crypto>(crypto: &mut C, wrap_key: &[u8; 32], volume_id: &[u8; VOLUME_ID_SIZE], tag: &[u8; 16], master: &[u8; 32]) -> [u8; WRAPPED_SIZE] {
    let mut out = [0u8; WRAPPED_SIZE];
    crypto.random(&mut out[..24]);
    let key = nonce_key(crypto, wrap_key, &out[..24]);
    out[24..56].copy_from_slice(master);
    let sealed = crypto.seal(&key, &wrap_aad(volume_id, tag), &mut out[24..56]);
    out[56..].copy_from_slice(&sealed);
    out
}

/// The master key from a slot, if `wrap_key` is the one it was wrapped
/// under.
pub fn unwrap<C: Crypto>(crypto: &mut C, wrap_key: &[u8; 32], volume_id: &[u8; VOLUME_ID_SIZE], slot: &Slot) -> Option<[u8; 32]> {
    let key = nonce_key(crypto, wrap_key, &slot.wrapped[..24]);
    let mut master: [u8; 32] = slot.wrapped[24..56].try_into().expect("32 bytes");
    let sealed: [u8; 16] = slot.wrapped[56..].try_into().expect("16 bytes");
    if crypto.open(&key, &wrap_aad(volume_id, &slot.tag), &mut master, &sealed) {
        Some(master)
    } else {
        master.fill(0);
        None
    }
}

/// A slot block's bytes checked for what can be checked with no key
/// (`tfstool fsck`, K109): its header (`parse`), at least one slot (none
/// would open the volume), each slot's costs within bounds, no tag
/// twice, and zeros from the last slot to the MAC (as `to_block` writes
/// them). Its MAC is the key's, and `mac_holds` checks it. The block as
/// read, if its header is one, and every problem found, in words.
pub fn check_block(block: &[u8]) -> (Option<SlotBlock>, Vec<String>) {
    let parsed = match SlotBlock::parse(block) {
        Ok(parsed) => parsed,
        Err(why) => return (None, alloc::vec![String::from(why)]),
    };
    let mut problems = Vec::new();
    if parsed.slots.is_empty() {
        problems.push(String::from("it holds no slot: no password opens the volume"));
    }
    for (k, slot) in parsed.slots.iter().enumerate() {
        if !slot.costs.bounded() {
            let Costs { passes, memory, lanes } = slot.costs;
            problems.push(format!("slot {k}'s Argon2id costs are out of bounds ({passes} passes, {memory} KiB, {lanes} lanes): no log-in runs them"));
        }
        if let Some(first) = parsed.slots[..k].iter().position(|other| other.tag == slot.tag) {
            problems.push(format!("slots {first} and {k} have one tag: the second is never found"));
        }
    }
    let end = HEADER + parsed.slots.len() * SLOT;
    if block[end..MAC_AT].iter().any(|&b| b != 0) {
        problems.push(format!("bytes past its {} slots are not zeros", parsed.slots.len()));
    }
    (Some(parsed), problems)
}

/// Which slot block the superblock names, in key slot 1's 72 bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    /// The two places, A and B.
    pub places: [u64; 2],
    /// Which holds the current copy (0 or 1).
    pub current: u8,
    pub generation: u64,
    pub hash: [u8; 32],
}

impl Binding {
    pub fn to_bytes(&self) -> [u8; WRAPPED_SIZE] {
        let mut out = [0u8; WRAPPED_SIZE];
        out[..8].copy_from_slice(&self.places[0].to_le_bytes());
        out[8..16].copy_from_slice(&self.places[1].to_le_bytes());
        out[16..24].copy_from_slice(&self.generation.to_le_bytes());
        out[24..56].copy_from_slice(&self.hash);
        out[56] = self.current;
        out
    }

    pub fn from_bytes(bytes: &[u8; WRAPPED_SIZE]) -> Option<Binding> {
        let binding = Binding {
            places: [u64_at(bytes, 0), u64_at(bytes, 8)],
            generation: u64_at(bytes, 16),
            hash: bytes[24..56].try_into().expect("32 bytes"),
            current: bytes[56],
        };
        (binding.current < 2 && binding.places[0] != binding.places[1] && bytes[57..].iter().all(|&b| b == 0)).then_some(binding)
    }

    /// Where the current copy is.
    pub fn place(&self) -> u64 {
        self.places[usize::from(self.current)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in cryptography for the format's tests: not secure, but
    /// each part depends on every byte it is given (the real one is in
    /// tests/sealed.rs and tests/slots.rs).
    struct Toy(u8);

    fn mix(seed: &[u8], data: &[u8], out: &mut [u8]) {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for &b in seed.iter().chain(data) {
            h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
        }
        for (k, o) in out.iter_mut().enumerate() {
            h = (h ^ k as u64).wrapping_mul(0x100_0000_01b3);
            *o = (h >> 24) as u8;
        }
    }

    impl Crypto for Toy {
        fn seal(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
            let mut stream = alloc::vec![0u8; data.len()];
            mix(key, b"stream", &mut stream);
            for (d, s) in data.iter_mut().zip(&stream) {
                *d ^= s;
            }
            let mut tag = [0u8; 16];
            mix(key, &[aad, &*data].concat(), &mut tag);
            tag
        }
        fn open(&mut self, key: &[u8; 32], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> bool {
            let mut want = [0u8; 16];
            mix(key, &[aad, &*data].concat(), &mut want);
            let mut stream = alloc::vec![0u8; data.len()];
            mix(key, b"stream", &mut stream);
            for (d, s) in data.iter_mut().zip(&stream) {
                *d ^= s;
            }
            &want == tag
        }
        fn blake2b(&mut self, out: &mut [u8], key: &[u8], data: &[u8]) {
            mix(key, data, out);
        }
        fn random(&mut self, out: &mut [u8]) {
            for o in out {
                self.0 = self.0.wrapping_mul(13).wrapping_add(7);
                *o = self.0;
            }
        }
    }

    const ID: [u8; 16] = *b"slots-volume-id!";
    const NEW: Costs = Costs { passes: 3, memory: 64 * 1024, lanes: 1 };

    fn slot(crypto: &mut Toy, name: &str, password_key: &[u8; 32], master: &[u8; 32]) -> Slot {
        let tag = tag(crypto, &ID, name);
        Slot { tag, costs: NEW, salt: [9; 16], wrapped: wrap(crypto, password_key, &ID, &tag, master) }
    }

    #[test]
    fn a_slot_block_is_read_back_as_written_and_its_mac_holds() {
        let mut c = Toy(1);
        let master = [5; 32];
        let block = SlotBlock { generation: 7, slots: alloc::vec![slot(&mut c, "ann", &[1; 32], &master), slot(&mut c, "bob", &[2; 32], &master)] };
        let bytes = block.to_block(&mut c, &[3; 32]);
        assert_eq!(SlotBlock::parse(&bytes), Ok(block.clone()));
        assert!(mac_holds(&mut c, &[3; 32], &bytes));
        assert!(!mac_holds(&mut c, &[4; 32], &bytes), "another superblock key");
        for at in [0, 12, COUNT_AT, HEADER, HEADER + SLOT - 1, MAC_AT - 1, MAC_AT, MAC_END - 1] {
            let mut changed = bytes;
            changed[at] ^= 1;
            assert!(!mac_holds(&mut c, &[3; 32], &changed), "byte {at} changed");
        }
        // Past the MAC: not covered, and not used.
        let mut tail = bytes;
        tail[MAC_END] ^= 1;
        assert_eq!(SlotBlock::parse(&tail), Ok(block));
    }

    #[test]
    fn a_block_that_is_not_slots_is_refused() {
        let mut c = Toy(1);
        let good = SlotBlock { generation: 1, slots: Vec::new() }.to_block(&mut c, &[3; 32]);
        assert_eq!(SlotBlock::parse(&empty_block()), Err(NOT_SLOTS));
        assert_eq!(SlotBlock::parse(&good[..100]), Err(NOT_SLOTS));
        let mut version = good;
        version[8] = 2;
        assert_eq!(SlotBlock::parse(&version), Err(NOT_SLOTS));
        let mut count = good;
        count[COUNT_AT] = SLOTS_MAX as u8 + 1;
        assert!(SlotBlock::parse(&count).is_err());
        let mut full = good;
        full[COUNT_AT] = SLOTS_MAX as u8;
        assert_eq!(SlotBlock::parse(&full).unwrap().slots.len(), SLOTS_MAX);
    }

    #[test]
    fn costs_out_of_bounds_are_refused_at_their_slot() {
        assert!(NEW.bounded());
        let edges = [
            (Costs { passes: 1, memory: 8 * 1024, lanes: 1 }, true),
            (Costs { passes: 16, memory: 256 * 1024, lanes: 1 }, true),
            (Costs { passes: 0, ..NEW }, false),
            (Costs { passes: 17, ..NEW }, false),
            (Costs { passes: u32::MAX, ..NEW }, false),
            (Costs { memory: 8 * 1024 - 1, ..NEW }, false),
            (Costs { memory: 256 * 1024 + 1, ..NEW }, false),
            (Costs { memory: 4 * 1024 * 1024, ..NEW }, false),
            (Costs { lanes: 0, ..NEW }, false),
            (Costs { lanes: 2, ..NEW }, false),
            (Costs { lanes: 255, ..NEW }, false),
        ];
        let mut c = Toy(2);
        for (costs, ok) in edges {
            assert_eq!(costs.bounded(), ok, "{costs:?}");
            let mut s = slot(&mut c, "ann", &[1; 32], &[5; 32]);
            s.costs = costs;
            let block = SlotBlock { generation: 1, slots: alloc::vec![s] };
            // Read back from the bytes, as fs reads it.
            let read = SlotBlock::parse(&block.to_block(&mut c, &[3; 32])).unwrap();
            let found = read.find(&s.tag);
            assert_eq!(found.is_ok(), ok, "{costs:?}");
            if ok {
                assert_eq!(found.unwrap(), Some(&s));
            }
        }
    }

    #[test]
    fn a_name_finds_its_own_slot_and_an_unknown_name_none() {
        let mut c = Toy(3);
        let master = [5; 32];
        let block = SlotBlock { generation: 1, slots: alloc::vec![slot(&mut c, "ann", &[1; 32], &master), slot(&mut c, "bob", &[2; 32], &master)] };
        let ann = tag(&mut c, &ID, "ann");
        assert_eq!(block.find(&ann).unwrap().map(|s| s.tag), Some(ann));
        for other in ["Ann", "an", "anne", "", "carl"] {
            assert_eq!(block.find(&tag(&mut c, &ID, other)), Ok(None), "{other:?}");
        }
        // The tag is the volume's: the same name elsewhere is another.
        assert_ne!(tag(&mut c, &ID, "ann"), tag(&mut c, b"another-volume!!", "ann"));
    }

    #[test]
    fn a_slot_opens_with_its_key_only_and_only_where_it_was_made() {
        let mut c = Toy(4);
        let master = [5; 32];
        let s = slot(&mut c, "ann", &[1; 32], &master);
        assert_eq!(unwrap(&mut c, &[1; 32], &ID, &s), Some(master));
        assert_eq!(unwrap(&mut c, &[2; 32], &ID, &s), None, "another password's key");
        assert_eq!(unwrap(&mut c, &[1; 32], b"another-volume!!", &s), None, "another volume");
        let moved = Slot { tag: tag(&mut c, &ID, "bob"), ..s };
        assert_eq!(unwrap(&mut c, &[1; 32], &ID, &moved), None, "moved to another name");
        for at in 0..WRAPPED_SIZE {
            let mut changed = s;
            changed.wrapped[at] ^= 0x80;
            assert_eq!(unwrap(&mut c, &[1; 32], &ID, &changed), None, "wrapped byte {at} changed");
        }
        // Two wrappings of one key differ (a nonce each).
        let again = slot(&mut c, "ann", &[1; 32], &master);
        assert_ne!(s.wrapped, again.wrapped);
    }

    #[test]
    fn fscks_block_check_finds_what_can_be_found_with_no_key() {
        let mut c = Toy(5);
        let master = [5; 32];
        let good = SlotBlock { generation: 4, slots: alloc::vec![slot(&mut c, "ann", &[1; 32], &master), slot(&mut c, "bob", &[2; 32], &master)] };
        let bytes = good.to_block(&mut c, &[3; 32]);
        assert_eq!(check_block(&bytes), (Some(good.clone()), Vec::new()));
        // A full block is sound too.
        let full = SlotBlock { generation: 1, slots: (0..SLOTS_MAX).map(|k| slot(&mut c, &alloc::format!("u{k}"), &[1; 32], &master)).collect() };
        assert_eq!(check_block(&full.to_block(&mut c, &[3; 32])).1, Vec::<String>::new());
        // Not one: the header's words, nothing else.
        assert_eq!(check_block(&empty_block()), (None, alloc::vec![String::from(NOT_SLOTS)]));
        // Empty.
        let (_, found) = check_block(&SlotBlock { generation: 4, slots: Vec::new() }.to_block(&mut c, &[3; 32]));
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("no slot"), "{found:?}");
        // Costs out of bounds, a tag twice: each slot named.
        let mut changed = good.clone();
        changed.slots[0].costs.lanes = 4;
        changed.slots.push(changed.slots[1]);
        let (_, found) = check_block(&changed.to_block(&mut c, &[3; 32]));
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].starts_with("slot 0's Argon2id costs are out of bounds (3 passes, 65536 KiB, 4 lanes)"), "{found:?}");
        assert_eq!(found[1], "slots 1 and 2 have one tag: the second is never found");
        // A byte set in the first unused slot, and in the last byte before
        // the MAC; none past the MAC (not covered, not used).
        for at in [HEADER + 2 * SLOT, MAC_AT - 1] {
            let mut set = bytes;
            set[at] = 1;
            assert_eq!(check_block(&set).1, alloc::vec![String::from("bytes past its 2 slots are not zeros")], "byte {at}");
        }
        let mut set = bytes;
        set[MAC_END] = 1;
        assert!(check_block(&set).1.is_empty());
        // The last used slot's last byte is a slot's, not spare.
        let mut set = bytes;
        set[HEADER + 2 * SLOT - 1] ^= 1;
        assert!(check_block(&set).1.is_empty());
    }

    #[test]
    fn a_binding_is_read_back_and_a_bad_one_refused() {
        let binding = Binding { places: [100, 101], current: 1, generation: 9, hash: [6; 32] };
        let bytes = binding.to_bytes();
        assert_eq!(Binding::from_bytes(&bytes), Some(binding));
        assert_eq!(binding.place(), 101);
        let mut current = bytes;
        current[56] = 2;
        assert_eq!(Binding::from_bytes(&current), None);
        let mut same = bytes;
        same[8..16].copy_from_slice(&100u64.to_le_bytes());
        assert_eq!(Binding::from_bytes(&same), None, "both places one");
        let mut spare = bytes;
        spare[71] = 1;
        assert_eq!(Binding::from_bytes(&spare), None, "the spare bytes are zeros");
    }
}
