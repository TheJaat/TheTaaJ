//! Pools (fs-pool-1, docs/design/taajfs-pools.md part 2): one volume on
//! several devices - mirrors, stripes, and stripes of mirrors.
//!
//! A pool is a `BlockDevice`. The volume above it is the volume of one
//! device, with its tree, its copy-on-write and its two superblock slots;
//! it names blocks by logical number, and the pool maps each to a place
//! on its members by arithmetic over fixed groups:
//!
//! ```text
//!  logical:  [ 0 1 ][ group 0: first0 .. first0 + K0*C0 )[ group 1 .. )[ ... ]
//!             slots
//!
//!  in group g:  r      = L - first_g
//!               unit   = r / S_g
//!               column = unit % K_g
//!               offset = start_g + (unit / K_g) * S_g + r % S_g
//!               -> block `offset` of every side of `column`
//! ```
//!
//! Each member's blocks 0 and 1 are its own slot blocks: the volume's
//! superblock in the first sector, the same on every member, and this
//! member's label after it (`Label`): who it is, its place, and the
//! pool's configuration - its groups, its members with their states, and
//! the lineage of epochs that tells a split brain. A change of members
//! commits in the same write as the tree it goes with.
//!
//! The commit across devices (part 2, "A commit across devices"): the
//! volume flushes, writes its superblock, and flushes again, as on one
//! device; the pool does each step on every member it writes, and goes on
//! only while every column of every ONLINE group keeps a good side. A
//! member that fails is not touched again in the mount, and is FAULTED in
//! the next commit's labels; a commit the pool fails ends the mount.
//!
//! Mount (part 2, "Mount"): `Pool::assemble` reads every device's slots,
//! finds the highest generation that landed (G) and the one it was built
//! on (P_G), and offers those two to the volume as its slots 0 and 1. The
//! volume chooses as on one device, and tells the pool which generation
//! it mounted (`BlockDevice::mounted`); the pool then judges the members
//! by that generation's configuration - split brain, degraded, enough to
//! read - and writes that slot to every current member that lacks it (the
//! slot rule) before it takes any write.
//!
//! Reads go to one side by a rotation; a checked read that does not match
//! goes on to the other sides, and says which gave other bytes, so that
//! the volume - which alone knows whether the pointer is the current
//! one - writes the good bytes back to them (`read_checked_heal`,
//! `mend_sides`). The pool never writes a side on its own decision.
//!
//! What this module does not do yet (phase 2b): the scrub and resilver
//! walks, replace, attach, detach, offline, online, `pool add`, and a
//! volume made a pool. Their states are in the format and in the choice
//! of sides already: RESILVERING members are written and read last,
//! OUTGOING ones are written and read, JOINING ones are written.

use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::device::{BlockDevice, DeviceError, Heal, Refusal, Sides};
use crate::format::{
    block_check, empty_block, get_u32, get_u64, put_u32, put_u64, Block, Superblock, BLOCK_SIZE, FEATURE_POOL, FEATURE_VOLUME_ID, FIRST_DATA, MAX_BLOCKS26,
    SUPER_A, SUPER_B, VERSION_BIG, VOLUME_ID_SIZE,
};

// ---- the label -------------------------------------------------------

/// A label's magic: "TFPL".
pub const LABEL_MAGIC: u32 = u32::from_le_bytes(*b"TFPL");
/// The label version this code reads and writes. Another is invalid: a
/// new one comes with a new feature bit, so older code refuses the pool by
/// its features first.
pub const LABEL_VERSION: u32 = 1;
/// Where the label starts in a slot block: after the superblock's sector.
pub const LABEL_AT: usize = 512;
const GENERATION_AT: usize = LABEL_AT + 8;
const PREVIOUS_AT: usize = LABEL_AT + 16;
const POOL_ID_AT: usize = LABEL_AT + 24;
const MEMBER_ID_AT: usize = LABEL_AT + 40;
const PLACE_AT: usize = LABEL_AT + 56;
const LINEAGE_AT: usize = LABEL_AT + 64;
const COUNTS_AT: usize = LABEL_AT + 192;
/// The groups' records, always at full size from here.
pub const GROUPS_AT: usize = 712;
/// The members' records, always at full size from here.
pub const MEMBERS_AT: usize = 1480;
/// Where the label's CRC32 is: over bytes 512..4092.
pub const LABEL_CRC_AT: usize = 4092;
/// The most groups a pool lists.
pub const MAX_GROUPS: usize = 16;
/// The most members a pool lists.
pub const MAX_MEMBERS: usize = 64;
/// Epochs a label keeps, newest first.
pub const LINEAGE: usize = 8;
const GROUP_SIZE: usize = 48;
const MEMBER_SIZE: usize = 40;
const EPOCH_SIZE: usize = 16;
/// A member's id, as the pool's (the volume id).
pub const ID_SIZE: usize = VOLUME_ID_SIZE;

/// Where a member made for a pool starts its data: block 256 (1 MiB,
/// aligned for every disk). A volume made a pool starts at 2 (phase 2b).
pub const START: u64 = 256;
/// The stripe unit by default: 64 blocks (256 KiB), as READ_RUN_MAX.
pub const UNIT: u32 = 64;
/// The largest stripe unit: 4096 blocks (16 MiB).
pub const UNIT_MAX: u32 = 4096;
/// A mirror's sides read in turn by 1 MiB region (part 2, "Which side").
const REGION: u64 = 256;

const _: () = assert!(LINEAGE_AT + LINEAGE * EPOCH_SIZE == COUNTS_AT);
const _: () = assert!(COUNTS_AT + 8 == GROUPS_AT);
const _: () = assert!(GROUPS_AT + MAX_GROUPS * GROUP_SIZE == MEMBERS_AT);
const _: () = assert!(MEMBERS_AT + MAX_MEMBERS * MEMBER_SIZE <= LABEL_CRC_AT);
const _: () = assert!(LABEL_CRC_AT + 4 == BLOCK_SIZE);

/// A member's state, as its record in the label says it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberState {
    /// Current: written and read.
    Online = 1,
    /// Written, read only through a check and only after the current
    /// sides, never a mend's source: being rebuilt.
    Resilvering = 2,
    /// An I/O error: neither written nor read.
    Faulted = 3,
    /// Not found at a mount.
    Missing = 4,
    /// Taken out by the user.
    Offline = 5,
    /// Being replaced: written and read until its replacement is ONLINE.
    Outgoing = 6,
    /// A member of an EMPTY group: written, holding no data yet.
    Joining = 7,
}

impl MemberState {
    fn from_byte(byte: u8) -> Option<MemberState> {
        Some(match byte {
            1 => MemberState::Online,
            2 => MemberState::Resilvering,
            3 => MemberState::Faulted,
            4 => MemberState::Missing,
            5 => MemberState::Offline,
            6 => MemberState::Outgoing,
            7 => MemberState::Joining,
            _ => return None,
        })
    }

    /// Whether a commit writes it: ONLINE, RESILVERING, OUTGOING, JOINING.
    pub fn written(self) -> bool {
        matches!(self, MemberState::Online | MemberState::Resilvering | MemberState::Outgoing | MemberState::Joining)
    }

    /// Whether it counts as a good side of its column: ONLINE or OUTGOING.
    pub fn good(self) -> bool {
        matches!(self, MemberState::Online | MemberState::Outgoing)
    }

    pub fn name(self) -> &'static str {
        match self {
            MemberState::Online => "ONLINE",
            MemberState::Resilvering => "RESILVERING",
            MemberState::Faulted => "FAULTED",
            MemberState::Missing => "MISSING",
            MemberState::Offline => "OFFLINE",
            MemberState::Outgoing => "OUTGOING",
            MemberState::Joining => "JOINING",
        }
    }
}

/// A group's state: derived from the superblock's size in the same slot
/// block, never switched (part 2, "Adding room").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupState {
    Empty = 1,
    Online = 2,
}

/// A group: K columns of C blocks each, every column a mirror of its
/// sides, laid out from logical block `first`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Group {
    /// Its first logical block: 2 plus K x C of every group before it.
    pub first: u64,
    /// C: each column's blocks.
    pub column_blocks: u64,
    /// Where each member's data begins.
    pub start: u64,
    /// S: the stripe unit, in blocks.
    pub unit: u32,
    /// K: its columns.
    pub columns: u16,
    /// n: the sides each column was made with (the members listed are what
    /// counts).
    pub sides: u16,
    pub state: GroupState,
}

impl Group {
    /// K x C: its logical blocks (checked when the label was read or the
    /// group made).
    pub fn size(&self) -> u64 {
        u64::from(self.columns) * self.column_blocks
    }

    /// The logical block just past it.
    pub fn end(&self) -> u64 {
        self.first + self.size()
    }
}

/// A member's record in the label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemberEntry {
    pub id: [u8; ID_SIZE],
    /// The generation its state began at (for FAULTED and MISSING: the
    /// first commit made without it).
    pub since: u64,
    /// The member's blocks.
    pub blocks: u64,
    pub group: u16,
    pub column: u16,
    pub side: u16,
    pub state: MemberState,
}

/// An epoch of the lineage: a random id, and the generation of its first
/// commit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Epoch {
    pub id: [u8; 8],
    pub start: u64,
}

/// The label's configuration: what every slot block of one commit holds
/// the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub groups: Vec<Group>,
    pub members: Vec<MemberEntry>,
    /// Newest first; at most LINEAGE.
    pub lineage: Vec<Epoch>,
}

impl Config {
    /// The index of the member with `id`.
    pub fn member(&self, id: &[u8; ID_SIZE]) -> Option<usize> {
        self.members.iter().position(|m| &m.id == id)
    }

    /// The members a commit writes, by id.
    fn written_set(&self) -> BTreeSet<[u8; ID_SIZE]> {
        self.members.iter().filter(|m| m.state.written()).map(|m| m.id).collect()
    }

    /// The logical blocks of the volume over the groups that are ONLINE:
    /// 2 plus their K x C.
    pub fn online_blocks(&self) -> u64 {
        FIRST_DATA + self.groups.iter().filter(|g| g.state == GroupState::Online).map(Group::size).sum::<u64>()
    }

    /// The epoch `id` in the lineage: its index, newest first.
    fn epoch(&self, id: &[u8; 8]) -> Option<usize> {
        self.lineage.iter().position(|e| &e.id == id)
    }
}

/// A member's label: the slot block's bytes from 512 on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    /// The superblock's, in the same block.
    pub generation: u64,
    /// The generation this commit was built on: the mounted one for a
    /// mount's first commit, else the commit before it in the mount; 0 for
    /// the first slot `mkpool` writes.
    pub previous: u64,
    /// The volume id of the superblock in the same block.
    pub pool: [u8; ID_SIZE],
    /// This member's id.
    pub member: [u8; ID_SIZE],
    pub config: Config,
}

impl Label {
    /// This member's own record.
    pub fn own(&self) -> &MemberEntry {
        let at = self.config.member(&self.member).expect("a parsed label lists its own member");
        &self.config.members[at]
    }

    /// The epoch this label was written in: the newest of its lineage.
    pub fn epoch(&self) -> Epoch {
        self.config.lineage[0]
    }

    /// The label written into `block[512..]` - every byte of it, the
    /// spare ones zero, its CRC32 at the end. The configuration must be
    /// one `Label::parse` takes (every writer builds it from one).
    pub fn put(&self, block: &mut Block) {
        let bytes = &mut block[LABEL_AT..];
        bytes.fill(0);
        let own = *self.own();
        put_u32(block, LABEL_AT, LABEL_MAGIC);
        put_u32(block, LABEL_AT + 4, LABEL_VERSION);
        put_u64(block, GENERATION_AT, self.generation);
        put_u64(block, PREVIOUS_AT, self.previous);
        block[POOL_ID_AT..POOL_ID_AT + ID_SIZE].copy_from_slice(&self.pool);
        block[MEMBER_ID_AT..MEMBER_ID_AT + ID_SIZE].copy_from_slice(&self.member);
        put_u16(block, PLACE_AT, own.group);
        put_u16(block, PLACE_AT + 2, own.column);
        put_u16(block, PLACE_AT + 4, own.side);
        for (n, epoch) in self.config.lineage.iter().enumerate() {
            let at = LINEAGE_AT + n * EPOCH_SIZE;
            block[at..at + 8].copy_from_slice(&epoch.id);
            put_u64(block, at + 8, epoch.start);
        }
        put_u32(block, COUNTS_AT, self.config.groups.len() as u32);
        put_u32(block, COUNTS_AT + 4, self.config.members.len() as u32);
        for (n, group) in self.config.groups.iter().enumerate() {
            let at = GROUPS_AT + n * GROUP_SIZE;
            put_u64(block, at, group.first);
            put_u64(block, at + 8, group.column_blocks);
            put_u64(block, at + 16, group.start);
            put_u32(block, at + 24, group.unit);
            put_u16(block, at + 28, group.columns);
            put_u16(block, at + 30, group.sides);
            block[at + 32] = group.state as u8;
        }
        for (n, member) in self.config.members.iter().enumerate() {
            let at = MEMBERS_AT + n * MEMBER_SIZE;
            block[at..at + ID_SIZE].copy_from_slice(&member.id);
            put_u64(block, at + 16, member.since);
            put_u64(block, at + 24, member.blocks);
            put_u16(block, at + 32, member.group);
            put_u16(block, at + 34, member.column);
            put_u16(block, at + 36, member.side);
            block[at + 38] = member.state as u8;
        }
        let crc = block_check(&block[LABEL_AT..LABEL_CRC_AT]);
        put_u32(block, LABEL_CRC_AT, crc);
    }

    /// The label of a slot block whose superblock (its first sector) is
    /// `sb`, if it holds by every rule of part 2: its magic, version and
    /// CRC; its generation and pool id the superblock's; its groups laid
    /// out one after another, each state the one the superblock's size
    /// derives; its members each in a place of their own, inside the
    /// groups, big enough, JOINING exactly in an EMPTY group; the label's
    /// own member listed as it says; the lineage packed, newest first; and
    /// every spare byte and entry past a count zero. Else why not.
    pub fn parse(block: &Block, sb: &Superblock) -> Result<Label, &'static str> {
        if get_u32(block, LABEL_AT) != LABEL_MAGIC {
            return Err("no label");
        }
        if get_u32(block, LABEL_AT + 4) != LABEL_VERSION {
            return Err("a label version this code does not know");
        }
        if get_u32(block, LABEL_CRC_AT) != block_check(&block[LABEL_AT..LABEL_CRC_AT]) {
            return Err("the label's checksum does not match");
        }
        let generation = get_u64(block, GENERATION_AT);
        let previous = get_u64(block, PREVIOUS_AT);
        if generation != sb.generation {
            return Err("the label's generation is not the superblock's");
        }
        if previous >= generation {
            return Err("the label's previous generation is not below its own");
        }
        let pool: [u8; ID_SIZE] = block[POOL_ID_AT..POOL_ID_AT + ID_SIZE].try_into().expect("16 bytes");
        if sb.volume_id() != Some(pool) {
            return Err("the label's pool id is not the superblock's volume id");
        }
        let member: [u8; ID_SIZE] = block[MEMBER_ID_AT..MEMBER_ID_AT + ID_SIZE].try_into().expect("16 bytes");
        let place = (get_u16(block, PLACE_AT), get_u16(block, PLACE_AT + 2), get_u16(block, PLACE_AT + 4));
        if get_u16(block, PLACE_AT + 6) != 0 {
            return Err("a spare byte of the label is not zero");
        }
        // The lineage: packed newest first, ids not zero, starts going
        // down, at most the label's generation; zero past the last.
        let mut lineage = Vec::new();
        let mut ended = false;
        for n in 0..LINEAGE {
            let at = LINEAGE_AT + n * EPOCH_SIZE;
            let id: [u8; 8] = block[at..at + 8].try_into().expect("8 bytes");
            let start = get_u64(block, at + 8);
            if id == [0; 8] {
                if start != 0 {
                    return Err("an epoch with no id");
                }
                ended = true;
                continue;
            }
            if ended {
                return Err("the lineage is not packed");
            }
            if start == 0 || start > generation || lineage.last().is_some_and(|e: &Epoch| e.start <= start) {
                return Err("the lineage's epochs are not in order");
            }
            if lineage.iter().any(|e: &Epoch| e.id == id) {
                return Err("an epoch listed twice");
            }
            lineage.push(Epoch { id, start });
        }
        if lineage.is_empty() {
            return Err("no epoch in the lineage");
        }
        let group_count = get_u32(block, COUNTS_AT) as usize;
        let member_count = get_u32(block, COUNTS_AT + 4) as usize;
        if !(1..=MAX_GROUPS).contains(&group_count) || !(1..=MAX_MEMBERS).contains(&member_count) {
            return Err("a group or member count out of range");
        }
        let total = sb.total_blocks;
        let mut groups = Vec::with_capacity(group_count);
        let mut first = FIRST_DATA;
        let mut ends_at_total = false;
        for n in 0..MAX_GROUPS {
            let at = GROUPS_AT + n * GROUP_SIZE;
            let bytes = &block[at..at + GROUP_SIZE];
            if n >= group_count {
                if bytes.iter().any(|&b| b != 0) {
                    return Err("a group record past the count is not zero");
                }
                continue;
            }
            let group = Group {
                first: get_u64(block, at),
                column_blocks: get_u64(block, at + 8),
                start: get_u64(block, at + 16),
                unit: get_u32(block, at + 24),
                columns: get_u16(block, at + 28),
                sides: get_u16(block, at + 30),
                state: match block[at + 32] {
                    1 => GroupState::Empty,
                    2 => GroupState::Online,
                    _ => return Err("a group state that is not EMPTY or ONLINE"),
                },
            };
            if block[at + 33] != 0 {
                return Err("a parity group (not built)");
            }
            if bytes[34..].iter().any(|&b| b != 0) {
                return Err("a spare byte of a group is not zero");
            }
            if group.first != first {
                return Err("a group does not follow the one before it");
            }
            if group.columns == 0 || group.sides == 0 || group.column_blocks == 0 || group.start < FIRST_DATA {
                return Err("a group with no columns, sides or blocks");
            }
            if !group.unit.is_power_of_two() || group.unit > UNIT_MAX {
                return Err("a stripe unit that is not a power of two up to 4096");
            }
            if group.columns >= 2 && !group.column_blocks.is_multiple_of(u64::from(group.unit)) {
                return Err("a striped group's columns are not whole stripe units");
            }
            let end = u64::from(group.columns).checked_mul(group.column_blocks).and_then(|size| first.checked_add(size)).filter(|&end| end <= MAX_BLOCKS26);
            let Some(end) = end else {
                return Err("a group past the largest volume");
            };
            let derived = if end <= total { GroupState::Online } else { GroupState::Empty };
            if group.state != derived {
                return Err("a group's state is not the one the superblock's size gives");
            }
            if end == total {
                ends_at_total = true;
            }
            if group.state == GroupState::Empty && n + 1 != group_count {
                return Err("an EMPTY group that is not the last");
            }
            groups.push(group);
            first = end;
        }
        if !ends_at_total {
            return Err("the volume's size is not the end of a group");
        }
        let mut members: Vec<MemberEntry> = Vec::with_capacity(member_count);
        for n in 0..MAX_MEMBERS {
            let at = MEMBERS_AT + n * MEMBER_SIZE;
            let bytes = &block[at..at + MEMBER_SIZE];
            if n >= member_count {
                if bytes.iter().any(|&b| b != 0) {
                    return Err("a member record past the count is not zero");
                }
                continue;
            }
            let entry = MemberEntry {
                id: bytes[..ID_SIZE].try_into().expect("16 bytes"),
                since: get_u64(block, at + 16),
                blocks: get_u64(block, at + 24),
                group: get_u16(block, at + 32),
                column: get_u16(block, at + 34),
                side: get_u16(block, at + 36),
                state: MemberState::from_byte(block[at + 38]).ok_or("a member state not known")?,
            };
            if bytes[39] != 0 {
                return Err("a spare byte of a member is not zero");
            }
            if entry.id == [0; ID_SIZE] {
                return Err("a member with no id");
            }
            if entry.since > generation {
                return Err("a member's state began after the label's generation");
            }
            let Some(group) = groups.get(usize::from(entry.group)) else {
                return Err("a member of a group not listed");
            };
            if entry.column >= group.columns {
                return Err("a member of a column its group does not have");
            }
            if group.start.checked_add(group.column_blocks).is_none_or(|need| entry.blocks < need) {
                return Err("a member smaller than its group's columns");
            }
            if (entry.state == MemberState::Joining) != (group.state == GroupState::Empty) {
                return Err("a member's JOINING mark does not agree with its group's state");
            }
            if members.iter().any(|m| m.id == entry.id) {
                return Err("a member listed twice");
            }
            if members.iter().any(|m| (m.group, m.column, m.side) == (entry.group, entry.column, entry.side)) {
                return Err("two members in one place");
            }
            members.push(entry);
        }
        for (g, group) in groups.iter().enumerate() {
            for column in 0..group.columns {
                if !members.iter().any(|m| usize::from(m.group) == g && m.column == column) {
                    return Err("a column with no member listed");
                }
            }
        }
        if bytes_zero(&block[MEMBERS_AT + MAX_MEMBERS * MEMBER_SIZE..LABEL_CRC_AT]).is_err() {
            return Err("a spare byte of the label is not zero");
        }
        let config = Config { groups, members, lineage };
        let Some(own) = config.member(&member) else {
            return Err("the label's own member is not listed");
        };
        let own = config.members[own];
        if (own.group, own.column, own.side) != place {
            return Err("the label's own place is not its member's");
        }
        Ok(Label { generation, previous, pool, member, config })
    }
}

fn bytes_zero(bytes: &[u8]) -> Result<(), ()> {
    if bytes.iter().all(|&b| b == 0) {
        Ok(())
    } else {
        Err(())
    }
}

fn get_u16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn put_u16(bytes: &mut [u8], at: usize, value: u16) {
    bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

/// A pool's slot block, valid (part 2, "A slot is valid only if"): its
/// superblock valid, of version 26 with FEATURE_POOL, and its label whole
/// and agreeing with it. A torn block - the first sector new, a later one
/// not - is invalid as a whole.
pub fn parse_slot(block: &Block) -> Option<(Superblock, Label)> {
    if !Superblock::block_is_valid(block) {
        return None;
    }
    let sb = Superblock::parse(block);
    if sb.version < VERSION_BIG || sb.features() & FEATURE_POOL == 0 {
        return None;
    }
    let label = Label::parse(block, &sb).ok()?;
    Some((sb, label))
}

/// A member's id or a pool's, in hex: how a refusal names it.
pub fn id_text(id: &[u8]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

// ---- the pool --------------------------------------------------------

/// What `Pool::assemble` and `Pool::create` are told.
#[derive(Clone, Copy)]
pub struct Options {
    /// Mount even if an ONLINE or OUTGOING member is not found (part 2,
    /// mount step 7): its first commit marks the member MISSING. Never on
    /// its own: a cable left loose is not a dead disk.
    pub degraded: bool,
    /// The pool to assemble, if the devices hold more than one.
    pub pool: Option<[u8; ID_SIZE]>,
    /// Random bytes, for a new epoch's id.
    pub random: fn(&mut [u8]),
}

/// What a pool answers before the volume has said which generation it
/// mounted (part 2, mount step 10): no write, a mend included.
pub const NOT_MOUNTED: DeviceError = DeviceError::new("the pool takes no write before the volume has mounted it");
/// What a read answers for a block no side may give before the mount has
/// chosen (part 2, mount step 2): the volume takes it as a checksum
/// mismatch (`volume::sealed_error`), so that it may fall back.
pub const NO_SIDE: DeviceError = DeviceError::new("no side of the pool may give this block");
/// A column with no good side left: what a write, a flush or a commit
/// answers then, and every flush and slot write after it in the mount.
pub const NO_GOOD_SIDE: DeviceError = DeviceError::new("a column of the pool has no good side left: the commit failed, and the mount is over");
/// A request the volume never makes, refused (a slot block among other
/// writes or after unflushed ones, a generation used before, another
/// pool's superblock): the mount ends.
pub const NOT_A_COMMIT: DeviceError = DeviceError::new("a slot write out of the commit's order: refused, and the mount is over");
const NOT_WHOLE: DeviceError = DeviceError::new("a buffer that is not a whole number of blocks");
const OUTSIDE: DeviceError = DeviceError::new("a block outside the pool's groups");
const OFFSET_OVERFLOW: DeviceError = DeviceError::new("a block's place on its member does not fit 64 bits");
const NO_SHRINK: DeviceError = DeviceError::new("a pool is not made smaller");
const NO_GROW: DeviceError = DeviceError::new("a pool grows only by a group of its own");

/// A valid slot found on a device at assembly.
struct Seen {
    block: alloc::boxed::Box<Block>,
    sb: Superblock,
    label: Label,
}

/// A device of the pool: one found at assembly with a valid slot carrying
/// the pool's id.
struct Member<M> {
    device: M,
    /// Its member id: the one its newer valid slot names.
    id: [u8; ID_SIZE],
    slots: [Option<Seen>; 2],
    /// A write, flush or slot write to it failed in this mount: never
    /// written or read again until the pool is assembled again.
    failed: bool,
    /// Written since its last flush (or durable write).
    dirty: bool,
    counts: Counts,
}

impl<M> Member<M> {
    /// Its newest valid slot.
    fn newest(&self) -> &Seen {
        match &self.slots {
            [Some(a), Some(b)] => {
                if b.sb.generation > a.sb.generation {
                    b
                } else {
                    a
                }
            }
            [Some(a), None] | [None, Some(a)] => a,
            [None, None] => unreachable!("a member is a device with a valid slot"),
        }
    }
}

/// What a member has done since the pool was assembled (`Pool::status`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub reads: u64,
    pub writes: u64,
    /// Blocks it gave that did not match their check.
    pub checksum: u64,
    /// Blocks written to it with a matching side's bytes.
    pub mends: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Assembled; the volume has not said which generation it mounted.
    Assembled,
    Mounted,
    /// A commit failed: no flush and no slot write until assembled again.
    Ended(DeviceError),
}

/// What a member is to the I/O now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// Present, not failed, ONLINE or OUTGOING in the configuration being
    /// written: written, read, a good side.
    Good,
    /// Written, read after the good sides and only through a check.
    Resilvering,
    /// Written, never read.
    Joining,
    /// Not touched.
    None,
}

/// A slot block written (step 3), waiting for the flush that ends the
/// commit (step 4).
struct SlotWrite {
    index: usize,
    generation: u64,
    config: Config,
    block: alloc::boxed::Box<Block>,
    /// The configuration's members it was written to.
    wrote: Vec<usize>,
}

/// A piece of a logical run inside one stripe unit, one region and one
/// group: its column, its place on each side, its length.
#[derive(Debug, Clone, Copy)]
struct Piece {
    group: usize,
    column: u16,
    offset: u64,
    blocks: u64,
}

/// One volume on several devices: see the module.
pub struct Pool<M: BlockDevice> {
    members: Vec<Member<M>>,
    pool: [u8; ID_SIZE],
    options: Options,
    phase: Phase,
    /// The highest generation of any valid slot carrying the pool id on
    /// any device, raised to every generation written or tried since.
    floor: u64,
    /// The configuration: G's until the mount, then M's, then each
    /// acknowledged commit's.
    config: Config,
    /// The generation `config` is of (0: a pool being made).
    committed: u64,
    /// For each of the configuration's members, the device that is it.
    device_of: Vec<Option<usize>>,
    /// For each of the configuration's members, the state the next commit
    /// gives it (mount step 8), where it changes.
    pending: Vec<Option<MemberState>>,
    roles: Vec<Role>,
    /// The slots offered to the volume: the superblock's bytes of G at
    /// G's index and of P_G at the other, the label left out.
    offered: [Option<alloc::boxed::Box<Block>>; 2],
    /// G and P_G, found at assembly.
    newest: u64,
    before: Option<u64>,
    /// Before the mount: per group and column, the configuration's members
    /// a checked read may take a block from, and those a plain one may.
    early_checked: Vec<Vec<Vec<usize>>>,
    early_plain: Vec<Vec<Vec<usize>>>,
    slot: Option<SlotWrite>,
    /// The volume's blocks, as the step rules count groups ONLINE.
    grown: u64,
    /// What assembly and the mount found worth saying: devices ignored,
    /// members missing.
    notes: Vec<String>,
}

fn bit(member: usize) -> Sides {
    1 << member
}

impl<M: BlockDevice> Pool<M> {
    // ---- assembly -----------------------------------------------------

    /// The pool on `devices` (part 2, mount steps 1 and 2): every device
    /// whose slots hold a valid pool slot, grouped by pool id; the
    /// highest generation that landed (G), the one it was built on (P_G),
    /// and which members may give blocks before the volume chooses. A
    /// device with no valid pool slot is not the pool's, and is left out.
    /// Refused: no device of the pool, devices of several pools and none
    /// chosen, two devices with one member id, two valid slots of one
    /// generation that differ. Nothing is written.
    pub fn assemble(devices: Vec<M>, options: Options) -> Result<Pool<M>, String> {
        let mut found: Vec<Member<M>> = Vec::new();
        let mut others = 0;
        for mut device in devices {
            let mut slots = [None, None];
            let mut unread = None;
            for (index, number) in [SUPER_A, SUPER_B].into_iter().enumerate() {
                let mut block = empty_block();
                if let Err(error) = device.read_block(number, &mut block) {
                    unread = Some((number, error));
                    continue;
                }
                if let Some((sb, label)) = parse_slot(&block) {
                    slots[index] = Some(Seen { block: alloc::boxed::Box::new(block), sb, label });
                }
            }
            if slots.iter().all(Option::is_none) {
                others += 1;
                continue;
            }
            // A slot block of a member that does not read: its generation
            // unknown, so the floor may miss it and a commit take its
            // number again. Refused; leaving the device out mounts the
            // pool without it.
            if let Some((number, error)) = unread {
                let id = slots.iter().flatten().next().map(|s| s.label.member).unwrap_or_default();
                return Err(format!("member {}: its slot block {number} cannot be read ({error}): refused (leave the device out to assemble without it)", id_text(&id)));
            }
            let member = Member { device, id: [0; ID_SIZE], slots, failed: false, dirty: false, counts: Counts::default() };
            found.push(member);
        }
        let pools: BTreeSet<[u8; ID_SIZE]> = found.iter().map(|m| m.newest().label.pool).collect();
        let pool = match (options.pool, pools.len()) {
            (Some(chosen), _) if pools.contains(&chosen) => chosen,
            (Some(chosen), _) => return Err(format!("no device given is a member of pool {}", id_text(&chosen))),
            (None, 1) => *pools.first().expect("one pool"),
            (None, 0) => return Err(String::from("no device given is a member of a pool")),
            (None, _) => return Err(format!("the devices are members of {} pools: {}; say which", pools.len(), pools.iter().map(|p| id_text(p)).collect::<Vec<_>>().join(", "))),
        };
        // Only this pool's slots: an older slot of a device reused from
        // another pool is none of its business (not compared, no floor).
        // A device whose newest slot is another pool's has left this one
        // (reused, its other slot not yet written over): none of it.
        for member in &mut found {
            let theirs = member.newest().label.pool != pool;
            for slot in &mut member.slots {
                if theirs || slot.as_ref().is_some_and(|s| s.label.pool != pool) {
                    *slot = None;
                }
            }
        }
        found.retain(|m| m.slots.iter().any(Option::is_some));
        // Every valid slot of the pool raises the floor: JOINING and
        // former members' too, a slot dropped just below, and a device
        // left out further down.
        let floor = found.iter().flat_map(|m| m.slots.iter().flatten()).map(|s| s.sb.generation).max().unwrap_or(0);
        for member in &mut found {
            member.id = member.newest().label.member;
            // A slot naming another member (blocks copied by hand): none
            // of this device's.
            let id = member.id;
            for slot in &mut member.slots {
                if slot.as_ref().is_some_and(|s| s.label.member != id) {
                    *slot = None;
                }
            }
        }
        for (a, one) in found.iter().enumerate() {
            if let Some(b) = found[a + 1..].iter().position(|other| other.id == one.id) {
                return Err(format!("devices {a} and {} both say they are member {} (a disk copied block for block?): refused", a + 1 + b, id_text(&one.id)));
            }
        }
        let mut notes = Vec::new();
        let mut kept = Vec::with_capacity(found.len());
        for mut member in found {
            // A device smaller than its label says (a disk swapped for a
            // smaller one, an image cut short, a dying disk that reports
            // less): left out, as if absent - never met as write errors
            // past its end - and the rules for an absent member apply.
            let listed = member.newest().label.own().blocks;
            if let Some(blocks) = member.device.blocks().filter(|&b| b < listed) {
                notes.push(format!("member {} holds {blocks} blocks, but its label says {listed}: left out, as if absent", id_text(&member.id)));
                continue;
            }
            kept.push(member);
        }
        let found = kept;
        if others > 0 {
            notes.push(format!("{others} device(s) given hold no slot of a pool, and are left out"));
        }
        // Two valid slots of one generation that differ: damage, or - if
        // their lineages differ - a split brain. A JOINING member's slots
        // are not compared: commit A is done again by the next `pool add`.
        // Nor a slot that says its member is being rebuilt (RESILVERING,
        // `rebuilding`): never an acknowledged state on its own - a commit
        // is acknowledged only once a good side of every column holds its
        // slot, and a good member's slot of it then outlives it until a
        // higher one is acknowledged. One only such slots hold is a commit
        // that did not land (its number maybe taken again by the pool
        // without it, its blocks maybe written over on the good sides):
        // not compared, not G, never offered; it still raises the floor.
        // (Among them the slot of the commit that brought a member back,
        // or found it stale: that commit's writes only, never a tree.)
        let compared: Vec<(usize, &Seen)> = found.iter().enumerate().flat_map(|(d, m)| m.slots.iter().flatten().map(move |s| (d, s))).filter(|(_, s)| s.label.own().state != MemberState::Joining && !rebuilding(s)).collect();
        let same = |one: &Seen, other: &Seen| one.block[..LABEL_AT] == other.block[..LABEL_AT] && one.label.config == other.label.config && one.label.previous == other.label.previous;
        for (n, &(d, one)) in compared.iter().enumerate() {
            for &(e, other) in &compared[n + 1..] {
                if one.sb.generation != other.sb.generation {
                    continue;
                }
                if !same(one, other) {
                    let (a, b) = (id_text(&found[d].id), id_text(&found[e].id));
                    let what = if one.label.config.lineage != other.label.config.lineage { "a split brain: each was changed apart from the other" } else { "damage" };
                    return Err(format!("members {a} and {b} hold different slots of generation {}: {what}; refused (`pool import --only` chooses a side)", one.sb.generation));
                }
            }
        }
        // G: the highest generation that landed - not one held only by
        // members its previous generation's configuration does not list
        // as written (JOINING, or new in that commit), which is handled as
        // a commit that did not land.
        let mut generations: Vec<u64> = compared.iter().map(|(_, s)| s.sb.generation).collect();
        generations.sort_unstable();
        generations.dedup();
        let mut newest = None;
        for &g in generations.iter().rev() {
            let holders: Vec<&Seen> = compared.iter().filter(|(_, s)| s.sb.generation == g).map(|(_, s)| *s).collect();
            let previous = holders[0].label.previous;
            if previous == 0 {
                newest = Some(g);
                break;
            }
            let landed = match compared.iter().find(|(_, s)| s.sb.generation == previous) {
                Some(&(_, before)) => holders.iter().any(|h| {
                    before.label.config.member(&h.label.member).is_some_and(|i| matches!(before.label.config.members[i].state, MemberState::Online | MemberState::Resilvering | MemberState::Outgoing))
                }),
                // No copy of P_G anywhere: the next commit's slot write
                // tore on every member that held it (the slot it goes to is
                // P_G's). Told by G's own labels: a holder whose state in G
                // did not change in G (`since` below G) was written in P_G
                // too, in a good state; one new in G (JOINING) was not, and
                // a holder being rebuilt is no holder (above).
                None => holders.iter().any(|h| {
                    let own = h.label.own();
                    matches!(own.state, MemberState::Online | MemberState::Outgoing) && own.since < g
                }),
            };
            if landed {
                newest = Some(g);
                break;
            }
        }
        let Some(newest) = newest else {
            return Err(format!("no member of pool {} holds a slot of a commit that landed", id_text(&pool)));
        };
        // The copies offered: from members G's configuration lists as
        // ONLINE, OUTGOING or RESILVERING and that are in a written state
        // (not JOINING) in their own newest label.
        let g_config = compared.iter().find(|(_, s)| s.sb.generation == newest).expect("G is held").1.label.config.clone();
        // Not one whose newest slot says it is being rebuilt: it has taken
        // writes over its older trees since, so an older slot of its own
        // is no copy to give (a member brought back never holds G or P_G
        // as a good slot of its own).
        let source = |m: &Member<M>| {
            let newest = m.newest();
            let own = newest.label.own().state;
            own.written() && own != MemberState::Joining && !rebuilding(newest) && g_config.member(&m.id).is_some_and(|i| matches!(g_config.members[i].state, MemberState::Online | MemberState::Outgoing | MemberState::Resilvering))
        };
        // Only slots kept above: none that says it is being rebuilt.
        let offers = |generation: u64| -> Vec<(usize, &Seen)> {
            compared
                .iter()
                .filter(|&&(d, s)| s.sb.generation == generation && source(&found[d]))
                .map(|&(d, s)| (found[d].slots.iter().position(|o| o.as_ref().is_some_and(|o| core::ptr::eq(o, s))).expect("a slot of its member"), s))
                .collect()
        };
        let mut offered: [Option<alloc::boxed::Box<Block>>; 2] = [None, None];
        let mut g_index = None;
        for (index, _) in offers(newest) {
            if g_index.is_some_and(|at| at != index) {
                return Err(format!("generation {newest} is in slot A on some members and slot B on others: damage; refused"));
            }
            g_index = Some(index);
        }
        let Some(&(g_index, g_seen)) = offers(newest).first() else {
            return Err(format!("no member that may give it holds generation {newest} of pool {}", id_text(&pool)));
        };
        offered[g_index] = Some(superblock_only(&g_seen.block));
        let before = g_seen.label.previous;
        let before = (before != 0).then_some(before);
        if let Some(p) = before {
            if let Some((index, seen)) = offers(p).into_iter().find(|&(index, _)| index != g_index) {
                offered[index] = Some(superblock_only(&seen.block));
            }
        }
        let mut pool = Pool {
            members: found,
            pool,
            options,
            phase: Phase::Assembled,
            floor,
            config: g_config,
            committed: newest,
            device_of: Vec::new(),
            pending: Vec::new(),
            roles: Vec::new(),
            offered,
            newest,
            before,
            early_checked: Vec::new(),
            early_plain: Vec::new(),
            slot: None,
            grown: 0,
            notes,
        };
        pool.grown = pool.config.online_blocks();
        pool.map_devices();
        pool.early_sides();
        // Mount step 6 said before the volume reads: a column of an ONLINE
        // group no member here may give blocks from cannot be read at
        // all (a member ONLINE or OUTGOING in the configuration, present
        // and current, is in a written state in its own newest label, so
        // is among these).
        for (g, group) in pool.config.groups.iter().enumerate() {
            if group.state != GroupState::Online {
                continue;
            }
            if let Some(column) = pool.early_checked[g].iter().position(Vec::is_empty) {
                return Err(format!("group {g}, column {column} has no current member to read from: not enough of the pool is here to mount it"));
            }
        }
        Ok(pool)
    }

    /// For each of the configuration's members, the device that is it.
    fn map_devices(&mut self) {
        self.device_of = self.config.members.iter().map(|entry| self.members.iter().position(|m| m.id == entry.id)).collect();
        self.pending = vec![None; self.config.members.len()];
        self.refresh_roles();
    }

    /// The sides reads take before the mount (step 2): through G's groups,
    /// checked reads from members in a written state in their own newest
    /// label (a JOINING one only if its group is ONLINE in G), plain ones -
    /// a block whose check is 0 - only from members G's configuration
    /// lists as ONLINE or OUTGOING, that say so themselves, and that hold
    /// G or P_G. (Narrower than "written in G's or P_G's": a
    /// block with no check is told from garbage by nothing, so neither a
    /// side being rebuilt nor one G marks FAULTED - failed in G's step 1,
    /// so maybe without G's blocks - gives it: never less safe.)
    fn early_sides(&mut self) {
        let shape = |config: &Config| config.groups.iter().map(|g| vec![Vec::new(); usize::from(g.columns)]).collect::<Vec<Vec<Vec<usize>>>>();
        let (mut checked, mut plain) = (shape(&self.config), shape(&self.config));
        for (i, entry) in self.config.members.iter().enumerate() {
            let Some(d) = self.device_of[i] else { continue };
            let newest = self.members[d].newest();
            let own = newest.label.own().state;
            let group = self.config.groups[usize::from(entry.group)];
            if own.written() && (own != MemberState::Joining || group.state == GroupState::Online) {
                checked[usize::from(entry.group)][usize::from(entry.column)].push(i);
            }
            let good_in = |config: &Config| config.member(&entry.id).is_some_and(|k| config.members[k].state.good());
            let holds = newest.sb.generation == self.newest || Some(newest.sb.generation) == self.before;
            if own.good() && holds && good_in(&self.config) {
                plain[usize::from(entry.group)][usize::from(entry.column)].push(i);
            }
        }
        self.early_checked = checked;
        self.early_plain = plain;
    }

    // ---- making a pool ------------------------------------------------

    /// A new pool on `devices` (`tfstool mkpool`), nothing written yet:
    /// one group of `columns` columns, each a mirror of `sides` of the
    /// devices (column k is devices k x sides to k x sides + sides - 1),
    /// with stripe unit `unit`, each column as long as the smallest
    /// device's room after START (rounded down to whole units when
    /// striped), cut so the volume is at most `most` blocks if given. Its
    /// members ONLINE; the pool id and the member ids given. The volume is
    /// then made on it (`volume::format_pool`), whose two slot writes are
    /// the pool's first commit, which begins its first epoch.
    #[allow(clippy::too_many_arguments)]
    pub fn create(devices: Vec<M>, columns: u16, sides: u16, unit: u32, most: Option<u64>, pool: [u8; ID_SIZE], ids: &[[u8; ID_SIZE]], options: Options) -> Result<Pool<M>, String> {
        if columns == 0 || sides == 0 || devices.len() != usize::from(columns) * usize::from(sides) || ids.len() != devices.len() {
            return Err(String::from("a pool is made of columns of the same number of sides, a device and an id each"));
        }
        if devices.len() > MAX_MEMBERS {
            return Err(format!("a pool lists at most {MAX_MEMBERS} members"));
        }
        if !unit.is_power_of_two() || unit > UNIT_MAX {
            return Err(format!("the stripe unit is a power of two from 1 to {UNIT_MAX} blocks"));
        }
        if pool == [0; ID_SIZE] || ids.iter().any(|id| id == &[0; ID_SIZE]) || ids.iter().enumerate().any(|(n, id)| ids[..n].contains(id)) {
            return Err(String::from("the pool and each member need an id of their own, not zero"));
        }
        let mut found = Vec::new();
        let mut least = u64::MAX;
        for (n, mut device) in devices.into_iter().enumerate() {
            let blocks = device.blocks().ok_or_else(|| format!("device {n} cannot say how many blocks it holds"))?;
            least = least.min(blocks);
            found.push((device, blocks));
        }
        let mut column_blocks = least.checked_sub(START).filter(|&c| c > 0).ok_or_else(|| format!("each device needs more than {START} blocks"))?;
        let k = u64::from(columns);
        if let Some(most) = most {
            column_blocks = column_blocks.min(most.saturating_sub(FIRST_DATA) / k);
        }
        if columns >= 2 {
            column_blocks -= column_blocks % u64::from(unit);
        }
        let total = column_blocks.checked_mul(k).and_then(|size| size.checked_add(FIRST_DATA)).filter(|&t| t <= MAX_BLOCKS26);
        let Some(total) = total.filter(|&t| t >= 8 && column_blocks > 0) else {
            return Err(String::from("the devices are too small for a volume of 8 blocks, or the volume would pass 8 EiB"));
        };
        let group = Group { first: FIRST_DATA, column_blocks, start: START, unit, columns, sides, state: GroupState::Online };
        let members: Vec<MemberEntry> = found
            .iter()
            .enumerate()
            .map(|(n, (_, blocks))| MemberEntry { id: ids[n], since: 0, blocks: *blocks, group: 0, column: (n / usize::from(sides)) as u16, side: (n % usize::from(sides)) as u16, state: MemberState::Online })
            .collect();
        let config = Config { groups: vec![group], members, lineage: Vec::new() };
        let members = found
            .into_iter()
            .enumerate()
            .map(|(n, (device, _))| Member { device, id: ids[n], slots: [None, None], failed: false, dirty: false, counts: Counts::default() })
            .collect();
        let mut made = Pool {
            members,
            pool,
            options,
            phase: Phase::Mounted,
            floor: 0,
            config,
            committed: 0,
            device_of: Vec::new(),
            pending: Vec::new(),
            roles: Vec::new(),
            offered: [None, None],
            newest: 0,
            before: None,
            early_checked: Vec::new(),
            early_plain: Vec::new(),
            slot: None,
            grown: total,
            notes: Vec::new(),
        };
        made.map_devices();
        Ok(made)
    }

    /// The volume's size on these devices: 2 plus K x C of every ONLINE
    /// group (`blocks`).
    pub fn total(&self) -> u64 {
        self.config.online_blocks()
    }

    /// The pool's id: its volume's.
    pub fn id(&self) -> [u8; ID_SIZE] {
        self.pool
    }

    /// The configuration as it stands: G's before the mount, M's after,
    /// then each acknowledged commit's.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// What assembly and the mount reported: devices ignored, members
    /// missing.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// The devices, handed back (a test's look at what landed).
    pub fn into_devices(self) -> Vec<M> {
        self.members.into_iter().map(|m| m.device).collect()
    }

    /// The device of the configuration's member `id`, if present.
    pub fn device_mut(&mut self, id: &[u8; ID_SIZE]) -> Option<&mut M> {
        self.members.iter_mut().find(|m| &m.id == id).map(|m| &mut m.device)
    }

    /// The pool in words (`pool status`): its groups, and each member with
    /// its place, state, whether it is here and what it has done.
    pub fn status(&self) -> String {
        let mut out = format!("pool {}: generation {}, {} blocks\n", id_text(&self.pool), self.committed, self.total());
        if let Phase::Ended(error) = self.phase {
            out.push_str(&format!("  a commit failed ({error}): assemble it again\n"));
        }
        for (g, group) in self.config.groups.iter().enumerate() {
            let shape = match (group.columns, group.sides) {
                (1, 1) => String::from("one device"),
                (1, n) => format!("a mirror of {n}"),
                (k, 1) => format!("a stripe of {k}, unit {}", group.unit),
                (k, n) => format!("a stripe of {k} mirrors of {n}, unit {}", group.unit),
            };
            let state = if group.state == GroupState::Online { "ONLINE" } else { "EMPTY" };
            out.push_str(&format!("  group {g}: {shape}, {state}, blocks {} to {}\n", group.first, group.end() - 1));
            for (i, entry) in self.config.members.iter().enumerate().filter(|(_, e)| usize::from(e.group) == g) {
                let state = self.now_state(i);
                let here = match self.device_of[i] {
                    None => String::from("not here"),
                    Some(d) if self.members[d].failed => String::from("failed in this mount"),
                    Some(d) => {
                        let c = self.members[d].counts;
                        format!("{} reads, {} writes, {} checksum, {} mended", c.reads, c.writes, c.checksum, c.mends)
                    }
                };
                out.push_str(&format!("    column {} side {}: member {} {} (since {}): {here}\n", entry.column, entry.side, id_text(&entry.id), state.name(), entry.since));
            }
        }
        for note in &self.notes {
            out.push_str(&format!("  {note}\n"));
        }
        out
    }

    // ---- the members' roles -----------------------------------------

    fn failed(&self, i: usize) -> bool {
        self.device_of[i].is_some_and(|d| self.members[d].failed)
    }

    /// Member `i`'s state in the configuration being written: the next
    /// commit's.
    fn now_state(&self, i: usize) -> MemberState {
        let state = self.pending[i].unwrap_or(self.config.members[i].state);
        if self.failed(i) && state.written() && state != MemberState::Joining {
            MemberState::Faulted
        } else {
            state
        }
    }

    fn refresh_roles(&mut self) {
        self.roles = (0..self.config.members.len())
            .map(|i| {
                if self.device_of[i].is_none() || self.failed(i) {
                    return Role::None;
                }
                match self.now_state(i) {
                    MemberState::Online | MemberState::Outgoing => Role::Good,
                    MemberState::Resilvering => Role::Resilvering,
                    MemberState::Joining => Role::Joining,
                    _ => Role::None,
                }
            })
            .collect();
    }

    /// Whether a group counts as ONLINE for the step rules: in the
    /// configuration, or from the moment the volume grew over it.
    fn counted_online(&self, group: &Group) -> bool {
        group.state == GroupState::Online || group.end() <= self.grown
    }

    /// The configuration's members in group `g`, column `column`, in order.
    fn column(&self, g: usize, column: u16) -> impl Iterator<Item = usize> + '_ {
        self.config.members.iter().enumerate().filter(move |(_, e)| usize::from(e.group) == g && e.column == column).map(|(i, _)| i)
    }

    /// The step rules (part 2, steps 2 and 4): every column of every
    /// group counted ONLINE has a good side for which `ok` holds - and
    /// every member of a group becoming ONLINE with this commit is not
    /// failed (a `pool add`'s commit B).
    fn whole(&self, ok: impl Fn(usize) -> bool) -> bool {
        for (g, group) in self.config.groups.iter().enumerate() {
            if !self.counted_online(group) {
                continue;
            }
            if group.state == GroupState::Empty && self.column_all(g).any(|i| self.failed(i)) {
                return false;
            }
            for column in 0..group.columns {
                if !self.column(g, column).any(|i| self.roles[i] == Role::Good && ok(i)) {
                    return false;
                }
            }
        }
        true
    }

    fn column_all(&self, g: usize) -> impl Iterator<Item = usize> + '_ {
        self.config.members.iter().enumerate().filter(move |(_, e)| usize::from(e.group) == g).map(|(i, _)| i)
    }

    /// The mount over: `error` from now on, for every flush and slot write.
    fn end(&mut self, error: DeviceError) -> DeviceError {
        if !matches!(self.phase, Phase::Ended(_)) {
            self.phase = Phase::Ended(error);
        }
        error
    }

    /// Member `i`'s device failed: never touched again in this mount.
    fn fail(&mut self, i: usize) {
        if let Some(d) = self.device_of[i] {
            self.members[d].failed = true;
            self.members[d].dirty = false;
        }
        self.refresh_roles();
    }

    // ---- where a block is ---------------------------------------------

    /// Where logical block `logical` is, and how many blocks from it lie
    /// one after another on each side (at most `most`): to the end of its
    /// stripe unit, its 1 MiB region and its group.
    fn locate(&self, logical: u64, most: u64) -> Result<Piece, DeviceError> {
        let at = self.config.groups.partition_point(|g| g.first <= logical);
        let group_index = at.checked_sub(1).ok_or(OUTSIDE)?;
        let group = &self.config.groups[group_index];
        let r = logical - group.first;
        if r >= group.size() {
            return Err(OUTSIDE);
        }
        let region_left = REGION - logical % REGION;
        let (column, within, left) = if group.columns == 1 {
            (0, r, group.column_blocks - r)
        } else {
            let unit = u64::from(group.unit);
            let n = r / unit;
            let k = u64::from(group.columns);
            ((n % k) as u16, (n / k) * unit + r % unit, unit - r % unit)
        };
        let offset = group.start.checked_add(within).ok_or(OFFSET_OVERFLOW)?;
        Ok(Piece { group: group_index, column, offset, blocks: left.min(region_left).min(most).max(1) })
    }

    /// The order a read of `piece` at `logical` tries the sides: the one
    /// the rotation chooses among the good ones, then the other good ones
    /// in member order, then - for a checked read - the ones being
    /// rebuilt. Before the mount, step 2's sides, the rotation's first.
    fn read_order(&self, piece: &Piece, logical: u64, checked: bool) -> Vec<usize> {
        let (first, rest): (Vec<usize>, Vec<usize>) = if self.phase == Phase::Assembled {
            let early = if checked { &self.early_checked } else { &self.early_plain };
            (early[piece.group][usize::from(piece.column)].clone(), Vec::new())
        } else {
            let good: Vec<usize> = self.column(piece.group, piece.column).filter(|&i| self.roles[i] == Role::Good).collect();
            let rebuilt = if checked { self.column(piece.group, piece.column).filter(|&i| self.roles[i] == Role::Resilvering).collect() } else { Vec::new() };
            (good, rebuilt)
        };
        let mut order = Vec::with_capacity(first.len() + rest.len());
        if !first.is_empty() {
            let chosen = ((logical / REGION) % first.len() as u64) as usize;
            order.push(first[chosen]);
            order.extend(first.iter().enumerate().filter(|&(n, _)| n != chosen).map(|(_, &i)| i));
        }
        order.extend(rest);
        order
    }

    fn device(&mut self, i: usize) -> &mut Member<M> {
        let d = self.device_of[i].expect("a side read or written is present");
        &mut self.members[d]
    }

    /// Blocks from `first` on, plain (no check): from the rotation's
    /// side, the next on an I/O error. The slots: the ones offered.
    fn read_plain(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        if !buffer.len().is_multiple_of(BLOCK_SIZE) {
            return Err(NOT_WHOLE);
        }
        let count = (buffer.len() / BLOCK_SIZE) as u64;
        let mut at = 0;
        while at < count {
            let logical = first.checked_add(at).ok_or(OUTSIDE)?;
            let bytes = &mut buffer[at as usize * BLOCK_SIZE..];
            if logical < FIRST_DATA {
                match &self.offered[logical as usize] {
                    Some(block) => bytes[..BLOCK_SIZE].copy_from_slice(&block[..]),
                    None => bytes[..BLOCK_SIZE].fill(0),
                }
                at += 1;
                continue;
            }
            let piece = self.locate(logical, count - at)?;
            let part = &mut bytes[..piece.blocks as usize * BLOCK_SIZE];
            // No side at all: before the mount, as a mismatch (step 2);
            // after, a device error.
            let mut error = if self.phase == Phase::Assembled { NO_SIDE } else { NO_GOOD_SIDE };
            let mut done = false;
            for i in self.read_order(&piece, logical, false) {
                let member = self.device(i);
                member.counts.reads += piece.blocks;
                match member.device.read_blocks(piece.offset, part) {
                    Ok(()) => {
                        done = true;
                        break;
                    }
                    Err(e) => error = e,
                }
            }
            if !done {
                return Err(error);
            }
            at += piece.blocks;
        }
        Ok(())
    }

    /// Block `logical` through its check (part 2, "Checked reads"): each
    /// side in `read_order` until one matches. The sides that gave other
    /// bytes or an error before it, unless the one that matched is being
    /// rebuilt (its bytes are never another side's source). No match: a
    /// device error if a side gave one (a disk gone for a moment is not
    /// damage), else a mismatch - as for a block no side may give before
    /// the mount (step 2).
    fn read_checked(&mut self, logical: u64, buffer: &mut Block, check: u32) -> Result<Heal, DeviceError> {
        if logical < FIRST_DATA {
            self.read_plain(logical, &mut buffer[..])?;
            return Ok(Heal { matched: block_check(buffer) == check, sides: 0 });
        }
        let piece = self.locate(logical, 1)?;
        let mut sides = 0;
        let order = self.read_order(&piece, logical, true);
        // No side after the mount: a device error, never "damage".
        let mut error = (order.is_empty() && self.phase != Phase::Assembled).then_some(NO_GOOD_SIDE);
        for i in order {
            let rebuilt = self.roles[i] == Role::Resilvering;
            let member = self.device(i);
            member.counts.reads += 1;
            match member.device.read_block(piece.offset, buffer) {
                Ok(()) if block_check(buffer) == check => return Ok(Heal { matched: true, sides: if rebuilt { 0 } else { sides } }),
                Ok(()) => member.counts.checksum += 1,
                Err(e) => {
                    error.get_or_insert(e);
                }
            }
            if !rebuilt {
                sides |= bit(i);
            }
        }
        match error {
            Some(error) => Err(error),
            None => Ok(Heal { matched: false, sides: 0 }),
        }
    }

    // ---- writes ---------------------------------------------------------

    /// May the pool write now: mounted, and no commit failed.
    fn writable(&self) -> Result<(), DeviceError> {
        match self.phase {
            Phase::Assembled => Err(NOT_MOUNTED),
            Phase::Ended(error) => Err(error),
            Phase::Mounted => Ok(()),
        }
    }

    /// Runs of logical blocks written (part 2, "The pool's answer to a
    /// write"): each to every written side of its column, merged into one
    /// run on each member where they fall one after another. Ok when, for
    /// every column written, a good side took them all; a side whose write
    /// failed is failed for the mount. With `durable` (a cache's write
    /// with its flush, `write_runs_durable`), the members written get
    /// durable writes and every other written member holding unflushed
    /// writes is flushed, and step 2's rule holds before the answer. A
    /// slot block (0 or 1) is the commit's step 3 (`write_slot`).
    fn write_runs_of(&mut self, runs: &[(u64, &[&Block])], durable: bool) -> Result<(), DeviceError> {
        self.writable()?;
        let slots: Vec<(u64, &Block)> = runs.iter().flat_map(|&(first, blocks)| blocks.iter().enumerate().map(move |(n, b)| (first.saturating_add(n as u64), *b))).filter(|&(n, _)| n < FIRST_DATA).collect();
        let data_blocks: usize = runs.iter().map(|(first, blocks)| blocks.len().saturating_sub(FIRST_DATA.saturating_sub(*first) as usize)).sum();
        type Slots<'a> = Vec<(u64, &'a Block)>;
        let (superblocks, blanks): (Slots, Slots) = slots.into_iter().partition(|&(_, block)| parse_superblock(block).is_some());
        // Nothing between a slot write and the flush that ends its commit;
        // a slot block alone, after the tree's flush; and a slot block that
        // is no superblock - a volume being made blanks its other slot -
        // only while the pool is being made: over a committed slot it
        // would break the slot rule.
        let out_of_order = self.slot.is_some() && (data_blocks > 0 || self.committed != 0)
            || superblocks.len() > 1
            || (!superblocks.is_empty() && data_blocks > 0)
            || (!blanks.is_empty() && self.committed != 0);
        if out_of_order {
            return Err(self.end(NOT_A_COMMIT));
        }
        if let Some(&(index, block)) = superblocks.first() {
            if !blanks.is_empty() {
                // Written, as given with no label, and flushed: the
                // commit's step 1 for them.
                let unlabelled: Vec<(u64, &[&Block])> = blanks.iter().map(|(index, block)| (*index, core::slice::from_ref(block))).collect();
                self.write_runs_of(&unlabelled, true)?;
            }
            return self.write_slot(index as usize, block, durable);
        }
        let mut per: Vec<Vec<(u64, Vec<&Block>)>> = vec![Vec::new(); self.config.members.len()];
        let mut columns: Vec<(usize, u16)> = Vec::new();
        for &(index, block) in &blanks {
            for i in 0..self.config.members.len() {
                if self.roles[i] != Role::None {
                    push_run(&mut per[i], index, block);
                }
            }
        }
        for &(first, blocks) in runs {
            let mut n = 0u64;
            while (n as usize) < blocks.len() {
                let logical = first.checked_add(n).ok_or(OUTSIDE)?;
                if logical < FIRST_DATA {
                    n += 1;
                    continue;
                }
                let piece = self.locate(logical, blocks.len() as u64 - n)?;
                if !columns.contains(&(piece.group, piece.column)) {
                    columns.push((piece.group, piece.column));
                }
                for i in self.column(piece.group, piece.column).collect::<Vec<_>>() {
                    if self.roles[i] == Role::None {
                        continue;
                    }
                    for (k, block) in blocks[n as usize..(n + piece.blocks) as usize].iter().enumerate() {
                        push_run(&mut per[i], piece.offset + k as u64, block);
                    }
                }
                n += piece.blocks;
            }
        }
        let mut error = None;
        for (i, member_runs) in per.iter().enumerate() {
            if member_runs.is_empty() || self.roles[i] == Role::None {
                continue;
            }
            let views: Vec<(u64, &[&Block])> = member_runs.iter().map(|(first, blocks)| (*first, &blocks[..])).collect();
            let member = self.device(i);
            member.counts.writes += views.iter().map(|(_, b)| b.len() as u64).sum::<u64>();
            match member.device.write_block_runs(&views, durable) {
                Ok(()) => member.dirty = !durable,
                Err(e) => {
                    error.get_or_insert(e);
                    self.fail(i);
                }
            }
        }
        if durable {
            if let Some(e) = self.flush_dirty() {
                error.get_or_insert(e);
            }
        }
        let error = error.unwrap_or(NO_GOOD_SIDE);
        let taken = columns.iter().all(|&(g, column)| self.column(g, column).any(|i| self.roles[i] == Role::Good));
        if !taken || (durable && !self.whole(|_| true)) {
            return Err(self.end(error));
        }
        Ok(())
    }

    /// Every written member holding unflushed writes flushed; one whose
    /// flush fails is failed. The first error.
    fn flush_dirty(&mut self) -> Option<DeviceError> {
        let mut error = None;
        for i in 0..self.config.members.len() {
            if self.roles[i] == Role::None {
                continue;
            }
            let member = self.device(i);
            if !member.dirty {
                continue;
            }
            match member.device.flush() {
                Ok(()) => member.dirty = false,
                Err(e) => {
                    error.get_or_insert(e);
                    self.fail(i);
                }
            }
        }
        error
    }

    /// The configuration the commit of `generation` writes, its volume
    /// `total` blocks: the one committed, each member's state as it is now
    /// (failed ones FAULTED, the mount's changes), `since` this commit for
    /// each that changed; each group's state derived from the size, its
    /// JOINING members ONLINE once it is; and a new epoch if the members
    /// written differ from the commit before.
    fn next_config(&self, generation: u64, total: u64) -> Config {
        let mut next = self.config.clone();
        for i in 0..next.members.len() {
            let state = self.now_state(i);
            if state != next.members[i].state || self.committed == 0 {
                next.members[i].state = state;
                next.members[i].since = generation;
            }
        }
        for g in 0..next.groups.len() {
            let online = next.groups[g].end() <= total;
            next.groups[g].state = if online { GroupState::Online } else { GroupState::Empty };
            if online {
                for member in next.members.iter_mut().filter(|m| usize::from(m.group) == g && m.state == MemberState::Joining) {
                    member.state = MemberState::Online;
                    member.since = generation;
                }
            }
        }
        let before = if self.committed == 0 { BTreeSet::new() } else { self.config.written_set() };
        if next.written_set() != before {
            let mut id = [0u8; 8];
            let mut tries = 0u32;
            while id == [0; 8] || next.lineage.iter().any(|e| e.id == id) {
                (self.options.random)(&mut id);
                tries += 1;
                if tries > 64 {
                    // A source that gives the same bytes again and again:
                    // a fresh id from the generation and a count, never 0
                    // and never one kept (the loop ends: 8 ids at most).
                    id = (generation ^ u64::from(tries).rotate_left(32)).to_le_bytes();
                    id[7] |= 0x80;
                }
            }
            // Its start: one past the commit it is built on, not this
            // commit's own number - the floor may have put that higher,
            // and a slot of a generation between (a member left out that
            // holds a commit the pool here never got) must be judged as
            // after the branch, not before it (step 5).
            next.lineage.insert(0, Epoch { id, start: self.committed + 1 });
            next.lineage.truncate(LINEAGE);
        }
        next
    }

    /// The commit's step 3 (part 2): the volume's superblock `block`
    /// written to slot `index` of every written member that is not
    /// FAULTED and not failed, each with its label and the configuration
    /// this commit writes. Only after step 1 flushed every member (none
    /// holds an unflushed write: else refused, a bug), only for a
    /// generation above every one seen or tried, only for this pool's
    /// volume. With `durable`, step 4 at once.
    fn write_slot(&mut self, index: usize, block: &Block, durable: bool) -> Result<(), DeviceError> {
        let sb = parse_superblock(block).expect("a superblock");
        let ours = sb.version >= VERSION_BIG && sb.features() & (FEATURE_POOL | FEATURE_VOLUME_ID) == FEATURE_POOL | FEATURE_VOLUME_ID && sb.volume_id() == Some(self.pool);
        let unflushed = (0..self.config.members.len()).any(|i| self.roles[i] != Role::None && self.device_of[i].is_some_and(|d| self.members[d].dirty));
        // Its size the end of a group, not less than the groups ONLINE
        // (a pool is never made smaller) and not past what the volume grew
        // its device to (`grow_own`).
        let size = self.config.groups.iter().any(|g| g.end() == sb.total_blocks) && sb.total_blocks >= self.config.online_blocks() && sb.total_blocks <= self.grown.max(self.config.online_blocks());
        if !ours || !size || sb.generation <= self.floor || unflushed || self.slot.is_some() {
            return Err(self.end(NOT_A_COMMIT));
        }
        self.floor = sb.generation;
        if !self.whole(|_| true) {
            return Err(self.end(NO_GOOD_SIDE));
        }
        let config = self.next_config(sb.generation, sb.total_blocks);
        let mut base = superblock_only(block);
        let mut wrote = Vec::new();
        let mut error = None;
        for i in 0..config.members.len() {
            if self.roles[i] == Role::None || !config.members[i].state.written() {
                continue;
            }
            let label = Label { generation: sb.generation, previous: self.committed, pool: self.pool, member: config.members[i].id, config: config.clone() };
            label.put(&mut base);
            let member = self.device(i);
            member.counts.writes += 1;
            let views: [(u64, &[&Block]); 1] = [(index as u64, &[&*base])];
            match member.device.write_block_runs(&views, durable) {
                Ok(()) => {
                    member.dirty = !durable;
                    wrote.push(i);
                }
                Err(e) => {
                    error.get_or_insert(e);
                    self.fail(i);
                }
            }
        }
        base[LABEL_AT..].fill(0);
        self.slot = Some(SlotWrite { index, generation: sb.generation, config, block: base, wrote });
        if durable {
            return self.end_commit(error);
        }
        let landed = self.slot.as_ref().map(|s| s.wrote.clone()).unwrap_or_default();
        if !self.whole(|i| landed.contains(&i)) {
            return Err(self.end(error.unwrap_or(NO_GOOD_SIDE)));
        }
        Ok(())
    }

    /// The commit's step 4: the members its slot went to flushed (unless
    /// written durably), then the rule - every column keeps a good side
    /// whose slot write and flush succeeded - and the commit acknowledged:
    /// its configuration is the pool's from now on.
    fn end_commit(&mut self, error: Option<DeviceError>) -> Result<(), DeviceError> {
        let mut error = error;
        if let Some(e) = self.flush_dirty() {
            error.get_or_insert(e);
        }
        let slot = self.slot.take().expect("a slot written");
        let landed: Vec<usize> = slot.wrote.iter().copied().filter(|&i| !self.failed(i)).collect();
        if !self.whole(|i| landed.contains(&i)) {
            return Err(self.end(error.unwrap_or(NO_GOOD_SIDE)));
        }
        // Acknowledged. Members failed in it stay failed: FAULTED in the
        // next commit's labels.
        self.config = slot.config;
        self.committed = slot.generation;
        self.pending = vec![None; self.config.members.len()];
        self.offered[slot.index] = Some(slot.block);
        self.refresh_roles();
        Ok(())
    }

    /// Block `logical`'s good bytes written to `sides` (`mend_sides`):
    /// each must be a good side of its column now; one whose write fails is
    /// failed for the mount.
    fn mend(&mut self, logical: u64, buffer: &Block, sides: Sides) -> Result<(), DeviceError> {
        if self.phase != Phase::Mounted || self.slot.is_some() {
            return Err(NOT_MOUNTED);
        }
        let piece = self.locate(logical, 1)?;
        let mut error = None;
        for i in self.column(piece.group, piece.column).collect::<Vec<_>>() {
            if sides & bit(i) == 0 || self.roles[i] != Role::Good {
                continue;
            }
            let member = self.device(i);
            match member.device.write_block(piece.offset, buffer) {
                Ok(()) => {
                    member.dirty = true;
                    member.counts.mends += 1;
                }
                Err(e) => {
                    error.get_or_insert(e);
                    self.fail(i);
                }
            }
        }
        error.map_or(Ok(()), Err)
    }

    // ---- the mount ------------------------------------------------------

    /// Mount steps 3 to 10 for generation `generation`, which the volume
    /// mounted: see `BlockDevice::mounted`.
    fn mount(&mut self, generation: u64) -> Result<(), Refusal> {
        if self.phase != Phase::Assembled {
            return Err(Refusal::Refused(String::from("the pool was told twice which generation was mounted")));
        }
        if generation != self.newest && Some(generation) != self.before {
            return Err(Refusal::Refused(format!("generation {generation} was not offered (G {}, P_G {:?})", self.newest, self.before)));
        }
        // M's slot index: where assembly offered it. The configuration
        // is that of a slot of M there: every such slot of a good member
        // holds the same (assembly refused two that differ; slots that say
        // they are being rebuilt it set aside).
        let index = (0..2)
            .find(|&n| self.offered[n].as_ref().is_some_and(|b| Superblock::parse(&b[..LABEL_AT]).generation == generation))
            .ok_or_else(|| Refusal::Refused(format!("generation {generation} was not offered")))?;
        let label = self
            .members
            .iter()
            .find_map(|m| m.slots[index].as_ref().filter(|s| s.sb.generation == generation && s.label.own().state != MemberState::Joining && !rebuilding(s)))
            .ok_or_else(|| Refusal::Refused(format!("no slot of generation {generation} to take the configuration from")))?
            .label
            .clone();
        let config = label.config.clone();
        let previous = label.previous;
        self.config = config.clone();
        self.committed = generation;
        self.map_devices();
        // Step 4: each member listed, present and current (holding M, P,
        // or a generation above P: one a mount passed over), present and
        // stale, or absent. Step 5: split brain, by the lineage.
        let mut refused = Vec::new();
        let mut unplaced = vec![false; config.members.len()];
        let mut current = vec![false; config.members.len()];
        for (i, entry) in config.members.iter().enumerate() {
            let Some(d) = self.device_of[i] else { continue };
            let member = &self.members[d];
            // (By its slots other than RESILVERING ones: a slot that says
            // it is being rebuilt - the commit that made it stale or
            // brought it back landed on it alone - holds no tree.)
            current[i] = member.slots.iter().flatten().filter(|s| !rebuilding(s)).any(|s| s.sb.generation >= previous);
            if !(entry.state.written() || entry.state == MemberState::Missing) {
                continue;
            }
            // A member M lists in a written state is judged by its newest
            // slot that is M or at or below P - never a passed-over one,
            // whose label may name an epoch M's lineage never got. One M
            // lists as MISSING, by its newest slot: M's world went on
            // without it, so a slot of its above P is no slot passed over
            // by a mount of that world but a commit made apart - a sibling
            // of a commit of M's world, built on the same generation
            // (taajfs-pools.md, mount step 4).
            //
            // Except a slot that says it is being rebuilt (`rebuilding`):
            // never a state on its own, so no world went on with it - such
            // as the commit that brought the member back, landed on it
            // alone, whether the pool then stayed at M or went on without
            // it; the member is judged by its slot before.
            let passed_over = |s: &&Seen| s.sb.generation == generation || s.sb.generation <= previous;
            let judged = if entry.state.written() {
                // (None such: both its slots passed over - a disk that
                // said a flush held when it did not. Current by step 4,
                // and nothing of a world of its own to judge.)
                match member.slots.iter().flatten().filter(|s| !rebuilding(s)).filter(passed_over).max_by_key(|s| s.sb.generation) {
                    Some(judged) => judged,
                    None => continue,
                }
            } else {
                // (Its only slot that one: it holds nothing of another
                // world to judge.)
                match member.slots.iter().flatten().filter(|s| !rebuilding(s)).max_by_key(|s| s.sb.generation) {
                    Some(judged) => judged,
                    None => continue,
                }
            };
            match judge(&judged.label, &config) {
                Verdict::Fine => {}
                Verdict::Diverged => refused.push(format!("member {} (its generation {} was written where the pool did not go, or was passed over by a mount that fell back)", id_text(&entry.id), judged.sb.generation)),
                Verdict::Unplaced => {
                    unplaced[i] = true;
                    current[i] = false;
                    self.notes.push(format!("member {} is older than the pool's lineage: left untouched, as if absent (`pool online --discard` takes it back as a new disk)", id_text(&entry.id)));
                }
            }
        }
        // Devices the configuration does not list: added by a commit that
        // did not land (they name themselves JOINING or RESILVERING), or
        // former members - ignored - or a side that went on alone: refused.
        for member in &self.members {
            if config.member(&member.id).is_some() {
                continue;
            }
            let newest = member.newest();
            let own = newest.label.own().state;
            if matches!(own, MemberState::Joining | MemberState::Resilvering) {
                self.notes.push(format!("device {}, added by a commit that did not land, is ignored", id_text(&member.id)));
                continue;
            }
            match judge(&newest.label, &config) {
                Verdict::Diverged => refused.push(format!("device {} (no longer a member, but its generation {} was written where the pool did not go)", id_text(&member.id), newest.sb.generation)),
                _ => self.notes.push(format!("device {}, a former member, is ignored", id_text(&member.id))),
            }
        }
        if !refused.is_empty() {
            return Err(Refusal::Refused(format!("a split brain: {} - changed apart from the pool as generation {generation} has it; refused (`pool import --only` chooses a side)", refused.join("; "))));
        }
        // Step 6: enough to read.
        for (g, group) in config.groups.iter().enumerate() {
            if group.state != GroupState::Online {
                continue;
            }
            for column in 0..group.columns {
                let readable = self.column(g, column).any(|i| self.device_of[i].is_some() && current[i] && !unplaced[i] && config.members[i].state.good());
                if !readable {
                    return Err(Refusal::Refused(format!("group {g}, column {column} has no current member to read from: not enough of the pool is here to mount it")));
                }
            }
        }
        // Step 7: degraded.
        let absent: Vec<usize> = (0..config.members.len()).filter(|&i| config.members[i].state.good() && (self.device_of[i].is_none() || unplaced[i])).collect();
        if !absent.is_empty() {
            let names = absent.iter().map(|&i| id_text(&config.members[i].id)).collect::<Vec<_>>().join(", ");
            if !self.options.degraded {
                return Err(Refusal::Refused(format!("member(s) {names} not found: mount the pool degraded to go on without them")));
            }
            self.notes.push(format!("mounted degraded: member(s) {names} not found, MISSING from the first commit"));
        }
        // Step 8: what the first commit makes of each.
        for (i, entry) in config.members.iter().enumerate() {
            let here = self.device_of[i].is_some() && !unplaced[i];
            self.pending[i] = match entry.state {
                MemberState::Online | MemberState::Outgoing | MemberState::Resilvering if !here => Some(MemberState::Missing),
                MemberState::Online | MemberState::Outgoing if !current[i] => Some(MemberState::Resilvering),
                MemberState::Missing if here => Some(MemberState::Resilvering),
                _ => None,
            };
            if unplaced[i] {
                // Untouched: no role until `pool online --discard`.
                self.device_of[i] = None;
            }
        }
        self.grown = self.offered_superblock(index).map_or(config.online_blocks(), |sb| sb.total_blocks);
        self.refresh_roles();
        // Step 10: the slot rule restored before any write - M's slot block
        // to every current member (and every one RESILVERING in M) whose
        // slot `index` does not hold M - and flushed.
        let base = self.offered[index].clone().ok_or_else(|| Refusal::Refused(format!("generation {generation} was not offered")))?;
        let mut error = None;
        let mut restored = Vec::new();
        for (i, entry) in config.members.iter().enumerate() {
            let Some(d) = self.device_of[i] else { continue };
            let wanted = (matches!(entry.state, MemberState::Online | MemberState::Outgoing | MemberState::Joining) && current[i]) || entry.state == MemberState::Resilvering;
            // (M's own slot: a slot of M's number with other bytes is one
            // set aside, and is written over.)
            let holds = self.members[d].slots[index].as_ref().is_some_and(|s| s.sb.generation == generation && s.block[..LABEL_AT] == base[..LABEL_AT] && s.label.config == config);
            if !wanted || holds {
                continue;
            }
            let mut block = base.clone();
            let label = Label { generation, previous, pool: self.pool, member: entry.id, config: config.clone() };
            label.put(&mut block);
            let member = &mut self.members[d];
            member.counts.writes += 1;
            match member.device.write_block(index as u64, &block) {
                Ok(()) => restored.push((i, Seen { sb: Superblock::parse(&block[..LABEL_AT]), block, label })),
                Err(e) => {
                    error.get_or_insert(e);
                    self.fail(i);
                }
            }
        }
        for (i, seen) in restored {
            let member = self.device(i);
            match member.device.flush() {
                // What it holds now, as assembly would have read it.
                Ok(()) => member.slots[index] = Some(seen),
                Err(e) => {
                    error.get_or_insert(e);
                    self.fail(i);
                }
            }
        }
        if !self.whole(|_| true) {
            let error = error.unwrap_or(NO_GOOD_SIDE);
            self.end(error);
            return Err(Refusal::Device(error));
        }
        self.phase = Phase::Mounted;
        Ok(())
    }

    fn offered_superblock(&self, index: usize) -> Option<Superblock> {
        self.offered[index].as_deref().map(|block| Superblock::parse(&block[..]))
    }
}

/// `bytes` as the blocks it holds: refused unless a whole number of them.
fn as_blocks(bytes: &[u8]) -> Result<Vec<&Block>, DeviceError> {
    let (blocks, tail) = bytes.as_chunks::<BLOCK_SIZE>();
    if !tail.is_empty() {
        return Err(NOT_WHOLE);
    }
    Ok(blocks.iter().collect())
}

/// A run of blocks for one member, `block` added at `offset`: onto the
/// last run if it follows it.
fn push_run<'a>(runs: &mut Vec<(u64, Vec<&'a Block>)>, offset: u64, block: &'a Block) {
    if let Some((first, blocks)) = runs.last_mut() {
        if *first + blocks.len() as u64 == offset && blocks.len() < 64 {
            blocks.push(block);
            return;
        }
    }
    runs.push((offset, vec![block]));
}

/// `block` with its label left out: the superblock's sector, then zeros.
fn superblock_only(block: &Block) -> alloc::boxed::Box<Block> {
    let mut only = alloc::boxed::Box::new(empty_block());
    only[..LABEL_AT].copy_from_slice(&block[..LABEL_AT]);
    only
}

/// The superblock in `block`, if it is a valid one.
fn parse_superblock(block: &Block) -> Option<Superblock> {
    Superblock::block_is_valid(&block[..LABEL_AT]).then(|| Superblock::parse(&block[..LABEL_AT]))
}

/// Whether `slot` says its member is being rebuilt (RESILVERING): a side
/// that is no source, so the slot is never a state on its own. Such a
/// slot is not compared, not G and never offered (assembly, step 2),
/// does not make its member current (mount step 4), and is not judged
/// for a split brain (step 5: a world cannot have gone on with it
/// alone); it raises the floor.
fn rebuilding(slot: &Seen) -> bool {
    slot.label.own().state == MemberState::Resilvering
}

/// How a member's newest label stands against a configuration's lineage
/// (part 2, mount step 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// Written in an epoch the lineage knows, before the next one began.
    Fine,
    /// Older than every epoch kept, and of none of them: cannot be placed.
    Unplaced,
    /// Written where the pool did not go: refused, named.
    Diverged,
}

fn judge(label: &Label, config: &Config) -> Verdict {
    let epoch = label.epoch();
    match config.epoch(&epoch.id) {
        Some(0) => Verdict::Fine,
        Some(n) if label.generation >= config.lineage[n - 1].start => Verdict::Diverged,
        Some(_) => Verdict::Fine,
        None if label.generation >= config.lineage[config.lineage.len() - 1].start => Verdict::Diverged,
        None => Verdict::Unplaced,
    }
}

impl<M: BlockDevice> BlockDevice for Pool<M> {
    fn read_block(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        self.read_plain(number, &mut buffer[..])
    }

    fn write_block(&mut self, number: u64, buffer: &Block) -> Result<(), DeviceError> {
        self.write_runs_of(&[(number, &[buffer])], false)
    }

    /// Every written member holding unflushed writes flushed (step 1), and
    /// step 2's rule; or, after a slot write, step 4.
    fn flush(&mut self) -> Result<(), DeviceError> {
        self.writable()?;
        if self.slot.is_some() {
            return self.end_commit(None);
        }
        let error = self.flush_dirty();
        if !self.whole(|_| true) {
            return Err(self.end(error.unwrap_or(NO_GOOD_SIDE)));
        }
        Ok(())
    }

    fn read_checked_block(&mut self, number: u64, buffer: &mut Block, check: u32) -> Result<bool, DeviceError> {
        Ok(self.read_checked(number, buffer, check)?.matched)
    }

    fn read_checked_heal(&mut self, number: u64, buffer: &mut Block, check: u32) -> Result<Heal, DeviceError> {
        self.read_checked(number, buffer, check)
    }

    fn mend_sides(&mut self, number: u64, buffer: &Block, sides: Sides) -> Result<(), DeviceError> {
        self.mend(number, buffer, sides)
    }

    fn read_blocks(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        self.read_plain(first, buffer)
    }

    /// The run from the sides the rotation chooses, the next on an I/O
    /// error; a block that does not match is not looked for elsewhere
    /// here: its place is returned, and the volume reads it again by
    /// itself through `read_checked_heal` (part 2, the data path), which
    /// counts it against the side that gave it. Before the mount, block
    /// by block from the sides step 2 gives checked reads; after it too
    /// when a piece of the run reads from no good side.
    fn read_checked_blocks(&mut self, first: u64, buffer: &mut [u8], checks: &[u32]) -> Result<Option<usize>, DeviceError> {
        // (An I/O error on every good side: block by block, so that a
        // side being rebuilt may still give what matches.)
        if self.phase != Phase::Assembled && self.read_plain(first, buffer).is_ok() {
            return Ok(crate::device::first_mismatch(buffer, checks));
        }
        let (blocks, tail) = buffer.as_chunks_mut::<BLOCK_SIZE>();
        if !tail.is_empty() || blocks.len() != checks.len() {
            return Err(NOT_WHOLE);
        }
        let mut bad = None;
        for (n, (block, &check)) in blocks.iter_mut().zip(checks).enumerate() {
            let number = first.checked_add(n as u64).ok_or(OUTSIDE)?;
            if check == 0 {
                self.read_plain(number, &mut block[..])?;
            } else if !self.read_checked(number, block, check)?.matched {
                bad.get_or_insert(n);
            }
        }
        Ok(bad)
    }

    fn write_blocks(&mut self, first: u64, buffer: &[u8]) -> Result<(), DeviceError> {
        let blocks: Vec<&Block> = as_blocks(buffer)?;
        self.write_runs_of(&[(first, &blocks)], false)
    }

    fn write_runs(&mut self, runs: &[(u64, &[u8])]) -> Result<(), DeviceError> {
        let blocks = runs.iter().map(|&(first, bytes)| Ok((first, as_blocks(bytes)?))).collect::<Result<Vec<(u64, Vec<&Block>)>, DeviceError>>()?;
        let views: Vec<(u64, &[&Block])> = blocks.iter().map(|(first, b)| (*first, &b[..])).collect();
        self.write_runs_of(&views, false)
    }

    fn write_runs_durable(&mut self, runs: &[(u64, &[u8])]) -> Result<(), DeviceError> {
        let blocks = runs.iter().map(|&(first, bytes)| Ok((first, as_blocks(bytes)?))).collect::<Result<Vec<(u64, Vec<&Block>)>, DeviceError>>()?;
        let views: Vec<(u64, &[&Block])> = blocks.iter().map(|(first, b)| (*first, &b[..])).collect();
        self.write_durable(&views)
    }

    fn write_block_runs(&mut self, runs: &[(u64, &[&Block])], durable: bool) -> Result<(), DeviceError> {
        if durable {
            self.write_durable(runs)
        } else {
            self.write_runs_of(runs, false)
        }
    }

    /// Each logical run split into stripe units, sent to every written
    /// side of each column it lands on as runs on that member, merged
    /// (part 2, TRIM). A hint: a member's error is said, nothing failed.
    fn discard(&mut self, first: u64, count: u64) -> Result<(), DeviceError> {
        self.writable()?;
        // Nothing between a slot write and the flush that ends its commit.
        if self.slot.is_some() {
            return Err(self.end(NOT_A_COMMIT));
        }
        let mut per: Vec<Vec<(u64, u64)>> = vec![Vec::new(); self.config.members.len()];
        let end = first.checked_add(count).ok_or(OUTSIDE)?;
        let mut at = first.max(FIRST_DATA);
        while at < end {
            let piece = self.locate(at, end - at)?;
            for i in self.column(piece.group, piece.column).collect::<Vec<_>>() {
                if self.roles[i] == Role::None {
                    continue;
                }
                match per[i].last_mut() {
                    Some((start, length)) if *start + *length == piece.offset => *length += piece.blocks,
                    _ => per[i].push((piece.offset, piece.blocks)),
                }
            }
            at += piece.blocks;
        }
        let mut error = None;
        for (i, runs) in per.into_iter().enumerate() {
            if runs.is_empty() {
                continue;
            }
            let member = self.device(i);
            if !member.device.discards() {
                continue;
            }
            for (start, length) in runs {
                if let Err(e) = member.device.discard(start, length) {
                    error.get_or_insert(e);
                }
            }
        }
        error.map_or(Ok(()), Err)
    }

    fn discards(&mut self) -> bool {
        let written: Vec<usize> = (0..self.config.members.len()).filter(|&i| self.roles[i] != Role::None).collect();
        written.into_iter().any(|i| self.device(i).device.discards())
    }

    /// 2 plus K x C of every ONLINE group: an EMPTY one is never counted.
    fn blocks(&mut self) -> Option<u64> {
        Some(self.config.online_blocks())
    }

    /// The side the region's rotation chooses (a scrub's other sides are
    /// `scrub_block`'s, phase 2b).
    fn read_medium(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        self.read_plain(number, &mut buffer[..])
    }

    fn is_pool(&self) -> bool {
        true
    }

    fn generation_floor(&self) -> u64 {
        self.floor
    }

    /// Refused, the pool takes no write from then on.
    fn mounted(&mut self, generation: u64) -> Result<(), Refusal> {
        // Told again what it was told (a repair opens the volume once a
        // round): nothing to do. Another generation once mounted: refused,
        // the mount it has going on.
        if self.phase != Phase::Assembled {
            return match self.phase {
                Phase::Mounted if generation == self.committed => Ok(()),
                Phase::Ended(error) => Err(Refusal::Device(error)),
                _ => Err(Refusal::Refused(format!("the pool is mounted at generation {}, not {generation}", self.committed))),
            };
        }
        let result = self.mount(generation);
        if result.is_err() {
            self.end(NOT_MOUNTED);
        }
        result
    }

    /// Refused: a pool is made smaller only by removing its last group (a
    /// later step).
    fn shrink_own(&mut self, total: u64) -> Result<(), DeviceError> {
        if total == self.config.online_blocks() {
            Ok(())
        } else {
            Err(NO_SHRINK)
        }
    }

    /// Only over groups the pool has (commit B of `pool add`, phase 2b):
    /// from here the step rules count a group it reaches as ONLINE.
    fn grow_own(&mut self, total: u64) -> Result<(), DeviceError> {
        let reach = self.config.groups.iter().map(Group::end).find(|&end| end == total);
        if reach.is_none() || total < self.config.online_blocks() {
            return Err(NO_GROW);
        }
        self.grown = self.grown.max(total);
        Ok(())
    }
}

impl<M: BlockDevice> Pool<M> {
    /// A durable write (part 2, "Durable runs"): a flush of every written
    /// member - those the runs carry blocks for get them as durable
    /// writes, every other one holding unflushed writes is flushed - and
    /// the rule of step 2, or, for a slot block, step 4.
    fn write_durable(&mut self, runs: &[(u64, &[&Block])]) -> Result<(), DeviceError> {
        self.write_runs_of(runs, true)
    }
}

#[cfg(test)]
mod tests;
