//! The journal (jbd2), replayed in memory (ext4-2): a volume Linux did
//! not unmount cleanly - `needs_recovery` - is read as it will be once
//! its journal is replayed, without writing to it.
//!
//! The journal is a file (inode 8, usually) of blocks in a ring. Its first
//! block is its superblock: where the ring is (`s_first`, `s_maxlen`),
//! where its oldest transaction not yet written home starts (`s_start`,
//! 0 for "nothing"), and that transaction's number (`s_sequence`). Each
//! transaction is
//!
//! - descriptor blocks, each a list of tags - a home block number, and
//!   flags - each followed in the ring by the block's new bytes;
//! - revoke blocks: home blocks whose older copies in the journal must
//!   not be written (the block was freed, and may be another file's now);
//! - a commit block. A transaction without one never happened.
//!
//! Every block the journal writes starts with its magic number, its type
//! and its transaction's number; a data block that starts with the magic
//! is kept with that word zeroed and its tag's ESCAPE flag set.
//!
//! As jbd2's recovery does, three passes from `s_start`:
//!
//! 1. **scan**: find the transactions that are whole - each block's
//!    number the next expected, its checksums right, ending in a commit.
//!    The first that is not ends the journal;
//! 2. **revoke**: gather each revoked block with the newest transaction
//!    that revoked it;
//! 3. **replay**: each tagged block, in order, into the overlay - unless
//!    a transaction as new as its own or newer revoked it.
//!
//! What comes of it is not written: it is the overlay, block number to
//! bytes, that the volume's reads look in first. A replay that would hold
//! more than `OVERLAY_MOST` is refused, as is every number in the journal
//! that points outside it or the volume.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use crate::{crc32c, Device, Error, Ext4};

/// The most the overlay holds: a journal whose replay is more is refused.
pub const OVERLAY_MOST: u64 = 64 << 20;

const MAGIC: u32 = 0xC03B_3998;
const DESCRIPTOR: u32 = 1;
const COMMIT: u32 = 2;
const SUPERBLOCK_V1: u32 = 3;
const SUPERBLOCK_V2: u32 = 4;
const REVOKE: u32 = 5;

/// s_feature_incompat.
const REVOKE_FEATURE: u32 = 0x1;
const BIT64: u32 = 0x2;
const ASYNC_COMMIT: u32 = 0x4;
const CSUM_V2: u32 = 0x8;
const CSUM_V3: u32 = 0x10;
const FAST_COMMIT: u32 = 0x20;
const KNOWN: u32 = REVOKE_FEATURE | BIT64 | ASYNC_COMMIT | CSUM_V2 | CSUM_V3 | FAST_COMMIT;

/// A tag's flags.
const ESCAPE: u32 = 0x1;
const SAME_UUID: u32 = 0x2;
const LAST_TAG: u32 = 0x8;

/// The 12 bytes each journal block but data starts with.
const HEADER: usize = 12;

fn be32(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// What a replay gives: the blocks, and how many transactions they came
/// from.
#[derive(Debug, Default)]
pub(crate) struct Replay {
    pub(crate) blocks: BTreeMap<u64, Vec<u8>>,
    pub(crate) transactions: u32,
}

/// A tag: the home block, its flags, its data checksum.
#[derive(Clone, Copy)]
struct Tag {
    block: u64,
    flags: u32,
    checksum: u32,
}

/// The journal as its superblock describes it.
struct Journal {
    inode: crate::Inode,
    block_size: usize,
    /// The ring: blocks first..last (exclusive) of the journal file.
    first: u64,
    last: u64,
    start: u64,
    sequence: u32,
    incompat: u32,
    /// The checksum seed (csum v2 or v3), or None.
    seed: Option<u32>,
}

impl Journal {
    fn wide(&self) -> bool {
        self.incompat & BIT64 != 0
    }

    /// The bytes of a tag, as jbd2's journal_tag_bytes.
    fn tag_bytes(&self) -> usize {
        if self.incompat & CSUM_V3 != 0 {
            return 16;
        }
        let size = 12 + if self.incompat & CSUM_V2 != 0 { 2 } else { 0 };
        if self.wide() {
            size
        } else {
            size - 4
        }
    }

    /// The checksum at a descriptor or revoke block's end (v2, v3).
    fn tail(&self) -> usize {
        if self.seed.is_some() {
            4
        } else {
            0
        }
    }

    /// The ring's next block after `at`.
    fn next(&self, at: u64) -> u64 {
        if at + 1 >= self.last {
            self.first
        } else {
            at + 1
        }
    }

    /// Whether a block's checksum - over all of it, the 4 bytes at
    /// `field` counted as zero - is what those bytes say.
    fn sealed(&self, block: &[u8], field: usize) -> bool {
        let Some(seed) = self.seed else { return true };
        let mut copy = block.to_vec();
        copy[field..field + 4].fill(0);
        crc32c(seed, &copy) == be32(block, field)
    }

    /// A descriptor's tags, as far as its last.
    fn tags(&self, block: &[u8]) -> Vec<Tag> {
        let bytes = self.tag_bytes();
        let end = self.block_size - self.tail();
        let mut tags = Vec::new();
        let mut at = HEADER;
        while at + bytes <= end {
            let low = u64::from(be32(block, at));
            let (flags, high, checksum) = if self.incompat & CSUM_V3 != 0 {
                (be32(block, at + 4), be32(block, at + 8), be32(block, at + 12))
            } else {
                let flags = u32::from(u16::from_be_bytes([block[at + 6], block[at + 7]]));
                let high = if self.wide() { be32(block, at + 8) } else { 0 };
                (flags, high, u32::from(u16::from_be_bytes([block[at + 4], block[at + 5]])))
            };
            let high = if self.wide() { u64::from(high) } else { 0 };
            tags.push(Tag { block: low | high << 32, flags, checksum });
            at += bytes;
            if flags & SAME_UUID == 0 {
                at += 16;
            }
            if flags & LAST_TAG != 0 {
                break;
            }
        }
        tags
    }

    /// Whether a data block is what its tag's checksum says (v2, v3).
    fn data_sealed(&self, tag: &Tag, sequence: u32, data: &[u8]) -> bool {
        let Some(seed) = self.seed else { return true };
        let sum = crc32c(crc32c(seed, &sequence.to_be_bytes()), data);
        if self.incompat & CSUM_V3 != 0 {
            sum == tag.checksum
        } else {
            sum as u16 == tag.checksum as u16
        }
    }
}

/// Whether transaction `a` is after `b`, numbers wrapping round.
fn after(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) > 0
}

impl<D: Device> Ext4<D> {
    /// The journal's replay: what it would write, by block, kept here.
    pub(crate) fn replay(&mut self, journal_inode: u32, most: u64) -> Result<Replay, Error> {
        let Some(journal) = self.journal(journal_inode)? else {
            return Ok(Replay::default());
        };
        // 1. Scan: how far the whole transactions go.
        let end = self.scan(&journal)?;
        let transactions = end.wrapping_sub(journal.sequence);
        // 2. Revoke, 3. replay.
        let mut revoked: BTreeMap<u64, u32> = BTreeMap::new();
        let mut replay = Replay { blocks: BTreeMap::new(), transactions };
        for pass in [Pass::Revoke, Pass::Replay] {
            self.walk(&journal, end, pass, most, &mut revoked, &mut replay)?;
        }
        Ok(replay)
    }

    /// Block `n` of the journal file.
    fn journal_block(&mut self, journal: &Journal, n: u64) -> Result<Vec<u8>, Error> {
        let at = self.map(&journal.inode, n)?.ok_or(Error::Journal("a hole in the journal's file"))?;
        self.read_block(at)
    }

    /// The journal's superblock, checked; None if nothing is to be
    /// replayed (s_start 0).
    fn journal(&mut self, number: u32) -> Result<Option<Journal>, Error> {
        if number == 0 || number > self.inodes {
            return Err(Error::Journal("the superblock names no journal inode"));
        }
        let inode = self.inode(number)?;
        if inode.kind() != crate::Kind::File {
            return Err(Error::Journal("the journal's inode is not a file"));
        }
        let block_size = 1usize << self.block_shift;
        let file_blocks = inode.size() >> self.block_shift;
        let mut journal = Journal { inode, block_size, first: 0, last: 0, start: 0, sequence: 0, incompat: 0, seed: None };
        let sb = self.journal_block(&journal, 0)?;
        if be32(&sb, 0) != MAGIC {
            return Err(Error::Journal("no magic number in the journal's superblock"));
        }
        let version = be32(&sb, 4);
        if version != SUPERBLOCK_V1 && version != SUPERBLOCK_V2 {
            return Err(Error::Journal("the journal's superblock is of no version jbd2 has"));
        }
        if be32(&sb, 0xC) as usize != block_size {
            return Err(Error::Journal("the journal's blocks are not the volume's size"));
        }
        let last = u64::from(be32(&sb, 0x10));
        let first = u64::from(be32(&sb, 0x14));
        if first == 0 || first >= last || last > file_blocks {
            return Err(Error::Journal("the journal's ring is not inside its file"));
        }
        if version == SUPERBLOCK_V2 {
            let incompat = be32(&sb, 0x28);
            if incompat & !KNOWN != 0 {
                return Err(Error::Journal("the journal has a feature jbd2 does not know"));
            }
            if incompat & FAST_COMMIT != 0 {
                return Err(Error::Unsupported("fast_commit (a journal's fast commits are not replayed here)"));
            }
            if incompat & (CSUM_V2 | CSUM_V3) != 0 {
                if sb[0x50] != 4 {
                    return Err(Error::Journal("the journal's checksums are not CRC32C"));
                }
                let mut copy = sb.clone();
                copy[0xFC..0x100].fill(0);
                if crc32c(!0, &copy[..1024]) != be32(&sb, 0xFC) {
                    return Err(Error::Journal("the journal's superblock is not what its checksum says"));
                }
                journal.seed = Some(crc32c(!0, &sb[0x30..0x40]));
            }
            journal.incompat = incompat;
        }
        let start = u64::from(be32(&sb, 0x1C));
        if start == 0 {
            return Ok(None);
        }
        if start < first || start >= last {
            return Err(Error::Journal("the journal's start is outside its ring"));
        }
        journal.first = first;
        journal.last = last;
        journal.start = start;
        journal.sequence = be32(&sb, 0x18);
        Ok(Some(journal))
    }

    /// Pass 1: the number after the last whole transaction.
    fn scan(&mut self, journal: &Journal) -> Result<u32, Error> {
        let mut at = journal.start;
        let mut sequence = journal.sequence;
        // However damaged, no more than the ring's blocks are walked.
        let mut left = journal.last - journal.first;
        let mut whole = sequence;
        while left > 0 {
            let block = self.journal_block(journal, at)?;
            left -= 1;
            if be32(&block, 0) != MAGIC || be32(&block, 8) != sequence {
                break;
            }
            match be32(&block, 4) {
                DESCRIPTOR => {
                    if !journal.sealed(&block, journal.block_size - 4) {
                        break;
                    }
                    let count = journal.tags(&block).len() as u64;
                    if count >= left {
                        break;
                    }
                    left -= count;
                    for _ in 0..=count {
                        at = journal.next(at);
                    }
                    continue;
                }
                COMMIT => {
                    if journal.seed.is_some() && !journal.sealed(&block, 0x10) {
                        break;
                    }
                    sequence = sequence.wrapping_add(1);
                    whole = sequence;
                }
                REVOKE => {
                    if !journal.sealed(&block, journal.block_size - 4) {
                        break;
                    }
                }
                _ => break,
            }
            at = journal.next(at);
        }
        Ok(whole)
    }

    /// Passes 2 and 3, over the whole transactions.
    fn walk(&mut self, journal: &Journal, end: u32, pass: Pass, most: u64, revoked: &mut BTreeMap<u64, u32>, replay: &mut Replay) -> Result<(), Error> {
        let mut at = journal.start;
        let mut sequence = journal.sequence;
        let mut held = replay.blocks.len() as u64 * journal.block_size as u64;
        while sequence != end {
            let block = self.journal_block(journal, at)?;
            // (The scan has seen each of these blocks whole.)
            match be32(&block, 4) {
                DESCRIPTOR => {
                    for tag in journal.tags(&block) {
                        at = journal.next(at);
                        if pass != Pass::Replay {
                            continue;
                        }
                        if tag.block >= self.blocks {
                            return Err(Error::Journal("a journaled block is outside the volume"));
                        }
                        if revoked.get(&tag.block).is_some_and(|&by| !after(sequence, by)) {
                            continue;
                        }
                        let mut data = self.journal_block(journal, at)?;
                        if !journal.data_sealed(&tag, sequence, &data) {
                            // As jbd2: that block is not written; the rest are.
                            continue;
                        }
                        if tag.flags & ESCAPE != 0 {
                            data[..4].copy_from_slice(&MAGIC.to_be_bytes());
                        }
                        if replay.blocks.insert(tag.block, data).is_none() {
                            held += journal.block_size as u64;
                            if held > most {
                                return Err(Error::Journal("its replay would hold more than the overlay may (64 MiB)"));
                            }
                        }
                    }
                }
                COMMIT => sequence = sequence.wrapping_add(1),
                REVOKE if pass == Pass::Revoke => {
                    let size = if journal.wide() { 8 } else { 4 };
                    let count = be32(&block, HEADER) as usize;
                    if count < 16 || count > journal.block_size - journal.tail() {
                        return Err(Error::Journal("a revoke block's count is past its end"));
                    }
                    let mut place = 16;
                    while place + size <= count {
                        let home = if size == 8 {
                            u64::from(be32(&block, place)) << 32 | u64::from(be32(&block, place + 4))
                        } else {
                            u64::from(be32(&block, place))
                        };
                        let by = revoked.entry(home).or_insert(sequence);
                        if after(sequence, *by) {
                            *by = sequence;
                        }
                        place += size;
                    }
                }
                _ => {}
            }
            at = journal.next(at);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Revoke,
    Replay,
}
