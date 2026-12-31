//! The TaajFS on-disk format.
//!
//! This mirrors `shared/os/tfs.h` byte for byte. The C side gets its
//! layout from struct definitions and trusts the compiler to lay them
//! out the way the disk expects. Here every field is read and written at
//! an explicit offset, in little-endian order. It is more typing, and in
//! exchange the layout is written down instead of implied - and the code
//! is correct on a big-endian machine too, which the C version is not.
//!
//! Nothing in this file touches a device. It only converts between
//! bytes and values, which is what makes it easy to test.

use alloc::string::String;
use alloc::vec::Vec;

/// "JAFS" when read as bytes on disk.
pub const MAGIC: u32 = 0x5346_414A;
/// Version 1: files, in one directory. What the C implementation
/// reads and writes, and what a new volume is.
pub const VERSION: u32 = 1;
/// Version 2: there may be directories in directories. A volume becomes
/// this when its first directory is made, and stays it. The number is
/// what keeps a version-1 implementation away: it would take a
/// directory's blocks for a file's, and write over them.
pub const VERSION_DIRECTORIES: u32 = 2;
/// Version 3: a file may be bigger than an inode's 1020 blocks reach
/// (see `Inode`), and there may be directories. A volume becomes this
/// before its first such file is written, and stays it. As with
/// version 2, the number is what keeps older code away: it would read
/// the numbers of index blocks as the file's data.
pub const VERSION_BIG_FILES: u32 = 3;
/// Version 4: a file's inode may carry a change stamp (see `Inode`),
/// and there may be big files and directories. A volume becomes this
/// before the first stamped inode is written - which is the first
/// change made by code that knows it - and stays it. Older code would
/// take a stamped inode for a damaged one.
pub const VERSION_STAMPS: u32 = 4;
/// Version 5: a name may be longer than a slot's 28 bytes - up to
/// OLD_LONG_NAME_MAX, in a second slot (see `DirEntry`) - and there may be
/// stamps, big files and directories. A volume becomes this before the
/// first long name is written, and stays it. Older code would take the
/// second slot for an entry of its own, a file whose inode number is
/// four letters of the name.
pub const VERSION_LONG_NAMES: u32 = 5;
/// Version 6: a file's inode may carry the time it last changed, as
/// well as its stamp (a timed inode, see `Inode`), and there may be
/// everything before. A volume becomes this before the first timed
/// inode is written, and stays it. Older code would take a timed inode
/// for a damaged one.
///
/// (Volumes bigger than 256 MiB, up to MAX_BLOCKS, came with this
/// version's code too, but need no number of their own: code that
/// knows only 65536 blocks refuses the superblock of a bigger volume -
/// `is_valid` - so it can never mount one and write over it.)
pub const VERSION_TIMES: u32 = 6;
/// Version 7, TaajFS's seventh format (J72-J75):
///   - the volume keeps its free map on the disk (J73), written with
///     each commit, so mounting reads the map instead of walking the
///     whole tree. The superblock's first reserved word says where it is
///     (`Superblock::free_map`); see `MAP_MAGIC` for its blocks;
///   - a big directory is hashed (J72): a name is found in one bucket,
///     not by reading the directory from its start (`HASH_MAGIC`).
/// Older code would not know the map's blocks are in use, and write
/// over them; it would take a hashed directory's index for a damaged
/// directory block.
pub const VERSION_FREE_MAP: u32 = 7;
/// Version 8, TaajFS's eighth format (J74-J76, half of J77; TheTaaJ
/// taajfs-8):
///   - every pointer carries the CRC32 of the block it points to (J74),
///     checked when that block is read: a disk that returns wrong bytes
///     is an error, never wrong data (`Pointer`);
///   - block numbers on the disk are 64 bits, a file's size too (J75);
///     the volume may be up to MAX_BLOCKS8, a file far past 4 GiB;
///   - a file keeps an owner, a group, permission bits and the time it
///     last changed and was last read (J76) - a directory too, in the
///     header of its first block;
///   - a symbolic link is an inode of TYPE_SYMLINK, its target inside.
/// Its blocks have magics of their own ("JAF8", "JAI8", "JAH8", "JAM8"),
/// and a volume is raised to it in place, as to every version: blocks
/// of the older layouts stay, read as they were, until a change writes
/// them again. Older code would take a version-8 block for a damaged
/// one; the superblock's version keeps it away.
pub const VERSION_CHECKSUMS: u32 = 8;
/// Version 9 (J109): a file may have more than one name - hard links.
/// A file with two or more names keeps its inode in the volume's inode
/// table (a hidden directory in the root, TABLE_NAME, whose entries are
/// named by number), and each of its names is an entry of TYPE_LINKED
/// holding that number. A file with one name is as before. Older code
/// would take a linked entry's number for the block of an inode, and
/// the table for a directory of the user's.
pub const VERSION_LINKS: u32 = 9;
/// Version 10 (J111): a file or symbolic link may carry attributes -
/// small named, typed values kept with it (`MAIL:from`, `rating`). A
/// version-8 inode's last eight bytes, spare until now, name the
/// file's attribute block (`Attributes`, "JAA8") and its CRC32; 0 is
/// none. Older code would not know the block is in use, and give it to
/// another file.
pub const VERSION_ATTRIBUTES: u32 = 10;
/// Version 11 (J112): attributes may be indexed, and a directory asked
/// a query the indexes answer. The indexes and the map of the names of
/// the files in them are files in a hidden directory of the root
/// (INDEX_DIR); a file in an index has a number in the inode table even
/// with one name. Older code would take that directory for one of the
/// user's, and change attributes, names and files without keeping the
/// indexes true.
pub const VERSION_INDEXES: u32 = 11;
/// Version 12 (index trees): an index file may be a B+tree of its own
/// blocks (`btree`), which a change writes a few blocks of, not whole.
/// Older code would take one for a damaged list. A list still reads,
/// and is written as a tree the next time it changes.
pub const VERSION_INDEX_TREES: u32 = 12;
/// Version 13 (names tree): the names map may be a B+tree too
/// (`names`), its paths kept a directory at a time, so a rename of a
/// directory changes two records, not the path of every file under it.
/// Older code would take it for a damaged list. A list still reads, and
/// is written as a tree the next time it changes.
pub const VERSION_NAME_TREES: u32 = 13;
/// Version 14 (own indexes): an index may hold a file's own name, size
/// or time (`query::built_in_kind`), and then every regular file is
/// numbered, and every write, truncation and rename keeps it true.
/// Older code would keep only attributes' indexes, and leave these
/// wrong. Raised only when the first such index is made: a volume with
/// attributes' indexes alone stays 13.
pub const VERSION_OWN_INDEXES: u32 = 14;
/// Version 15 (snapshots, J114): a tree may be kept, read only, as a
/// snapshot - a directory of a hidden directory of the root
/// (SNAPSHOTS_DIR) that is a root directory itself, sharing every block
/// it did not change with the live tree. A block is free only when
/// neither the live tree nor a snapshot reaches it. Older code would
/// free a block a snapshot still reaches the first time the live tree
/// stopped reaching it.
pub const VERSION_SNAPSHOTS: u32 = 15;
/// Version 16 (copies, J116): every metadata block - a directory's, an
/// inode, a file's index and attribute blocks, the free map's - has a
/// copy at `copy_of` its number, written with it. A block that is not
/// what its pointer's check says is read from its copy instead, and a
/// check of the volume mends either from the other. Data blocks have
/// none. Older code would give the copies out as free blocks.
pub const VERSION_COPIES: u32 = 16;
/// Version 17 (bigger limits, J118):
///   - a name may be up to LONG_NAME_MAX (255) bytes: an entry of a
///     version-8 directory block takes up to five slots, the first's 40
///     bytes of name and then 60 in each slot after (`DirEntry`). Older
///     code reads only 24 bytes of a second slot, and takes a third for
///     an entry of its own;
///   - the free map may have a second level (`MAP_MAGIC9`), so a volume
///     may be up to MAX_BLOCKS17, about 10.6 TiB;
///   - the superblock's second reserved word is a word of features
///     (`Superblock::features`): copies of the metadata (version 16's)
///     are one, kept or not - a volume of 17 has them only if it says so.
///     Older code takes the word for nothing.
pub const VERSION_LIMITS: u32 = 17;
/// Version 18 (J117): features of the features word older code does not
/// know - quotas (`FEATURE_QUOTAS`): a limit per owner, in blocks and
/// files, with what each owner uses, kept in a hidden file of the root
/// (QUOTAS_FILE) and brought up to date by every commit. A volume of 17
/// saying one of them is not valid; code of 17 refuses the volume by
/// its version first.
pub const VERSION_QUOTAS: u32 = 18;
/// Version 19 (inline-1, J115's plan item 3): a small file's bytes kept
/// in its inode (`FEATURE_INLINE`), as ext4's inline_data. Code of 18
/// would read such a file as holes; it refuses the volume by its version.
pub const VERSION_INLINE: u32 = 19;
/// Version 20 (volid-1): a volume id (`FEATURE_VOLUME_ID`), 16 random
/// bytes in the superblock after version 8's extension, with a CRC32 of
/// its own: the volume's for life, whichever disk or partition holds it.
pub const VERSION_VOLUME_ID: u32 = 20;
/// Version 21 (K184, tfs-crypt-2): an encrypted volume
/// (`FEATURE_ENCRYPTED`): every block but the superblocks sealed with
/// ChaCha20-Poly1305 under a key of its own, the seals kept in a tree
/// past the volume's last block and that tree's root in the superblock,
/// whose fields after version 20's are the crypto header (`seal.rs`,
/// docs/design/taajfs-encryption.md). Code of 20 would read ciphertext
/// as the tree; it refuses the volume by its version.
pub const VERSION_ENCRYPTED: u32 = 21;
/// Version 22 (J115, j115-3): a commit may carry a record of what it
/// wrote (`FEATURE_RECORD`, `CommitRecord`), so its superblock goes to
/// the disk with its tree, not after a flush: a slot whose record does
/// not hold is not mounted. Code of 21 would trust such a slot's tree
/// before all of it landed; it refuses the volume by its version.
pub const VERSION_RECORD: u32 = 22;
/// Version 23 (J111, taajfs-attrs-2): a directory may carry attributes
/// as a file does. The last eight bytes of a version-8 directory's first
/// block - its JAF8 block, or its JAH8 hashed index - were never written
/// (63 slots of 64 bytes after a 56-byte header end at 4088; an index's
/// 256 buckets at 3128), and now name the directory's attribute block
/// and its CRC32 (`DIR8_ATTRIBUTES_AT`); 0 is none. Code of 22 would not
/// know that block is in use, and give it to another file; it refuses
/// the volume by its version. Raised only when a directory is first
/// given an attribute: a volume whose files alone have them stays 22.
pub const VERSION_DIR_ATTRIBUTES: u32 = 23;
/// Version 24 (J111, taajfs-attrs-2): an attribute list - a file's or a
/// directory's - may take more than one block, for values of up to
/// ATTRIBUTE_VALUE_MAX (64 KiB less a byte) where version 10 held 4079
/// bytes. Its first block is "JAA9" (`MAGIC_BIG_ATTRIBUTES`): the list's
/// count and length, and pointers to up to ATTRIBUTE_MORE_MAX blocks
/// that go on with it. Code of 23 would take it for a damaged attribute
/// block, and would not know its other blocks are in use; it refuses the
/// volume by its version. Raised only when a list first needs it: a list
/// that fits one block is still written as "JAA8".
pub const VERSION_BIG_ATTRIBUTES: u32 = 24;
/// Version 25 (unix-named-1): a socket's node (TYPE_SOCKET), which
/// `bind` of an AF_UNIX socket makes - written only then, so a volume
/// that never had one stays as it was. Code of 22 would take such an
/// entry for a file and its node for an empty one; it refuses the volume
/// by its version. (23 and 24 were kept for other branches' raises:
/// taajfs-attrs-2's VERSION_DIR_ATTRIBUTES and VERSION_BIG_ATTRIBUTES,
/// merged beside it in stack-night-2, so code of 25 reads both and
/// `Superblock::is_valid` no longer refuses them. The number waits on
/// the format owner's yes.)
pub const VERSION_SOCKETS: u32 = 25;
/// Version 26 (fs-pool-1, docs/design/taajfs-pools.md part 1): block
/// numbers of 64 bits everywhere the volume writes one, so a volume may
/// pass what a u32 numbers (16 TiB) and a file what two levels of index
/// reach (148 GiB):
///   - the superblock's root, free map and block count are the u64s of
///     version 8's extension; the u32 words at 12, 20 and 24 keep their
///     low halves (`Superblock::parse`);
///   - the generation is a u64: its high word at byte 504, with a CRC32
///     of its two words at 508 (`GENERATION_HIGH_AT`);
///   - any pointer may name a block past u32 (`get_pointer`);
///   - a file's, a directory's or a hashed directory's attribute block
///     past u32 is named by a 12-byte pointer, in layouts of their own
///     (`MAGIC_INODE9`, `MAGIC_DIR9`, `HASH_MAGIC9`), written only for
///     such a block: a volume below 16 TiB never holds one;
///   - a commit's record listing a block past u32 is a TFC2
///     (`RECORD_MAGIC2`);
///   - a file may have three or four levels of index (MAX_FILE_SIZE26).
///
/// Code of 25 would cut every such number to 32 bits; it refuses the
/// volume by its version. Raised only when needed (`Volume::allow_big`):
/// a file that needs three levels, a generation near 2^32, a grow past
/// MAX_BLOCKS17, or mkfs asked for it. Never on an encrypted volume,
/// whose superblock's MAC covers bytes 0..456 only and whose seals keep
/// u32 generations (`seal.rs`).
pub const VERSION_BIG: u32 = 26;
/// The newest version this code reads and writes.
pub const VERSION_NEWEST: u32 = VERSION_BIG;
/// A version-17 feature (`Superblock::features`): every metadata block
/// has its copy, as on every volume of version 16.
pub const FEATURE_COPIES: u32 = 1;
/// A version-18 feature: quotas (J117), kept in QUOTAS_FILE.
pub const FEATURE_QUOTAS: u32 = 2;
/// A version-18 feature: compressed clusters (J117) in files that ask
/// for them (COMPRESS_ATTRIBUTE).
pub const FEATURE_COMPRESSION: u32 = 4;
/// The features this code knows: a volume saying any other is refused.
pub const FEATURES_KNOWN: u32 = FEATURE_COPIES | FEATURE_QUOTAS | FEATURE_COMPRESSION | FEATURE_INLINE | FEATURE_VOLUME_ID | FEATURE_ENCRYPTED | FEATURE_USER_SLOTS | FEATURE_USER_KEYS | FEATURE_RECORD | FEATURE_POOL;
/// A version-26 feature (fs-pool-1, docs/design/taajfs-pools.md part 2):
/// the volume is a pool's, on several devices, and each slot block holds
/// a member's label after the superblock's sector (`pool.rs`). Only with
/// FEATURE_VOLUME_ID (the pool's id), never with FEATURE_RECORD,
/// FEATURE_COPIES or FEATURE_ENCRYPTED. Code of 26 that does not know it
/// refuses the volume by its features; this code refuses a member's
/// superblock mounted on its own, as a plain volume.
pub const FEATURE_POOL: u32 = 512;
/// A version-22 feature (j115-3): this superblock's commit has a record
/// (`CommitRecord`) at the pointer after the crypto header
/// (`RECORD_AT`). The slot is mounted only if every block the record
/// lists holds what it says. (128 is K184's FEATURE_USER_KEYS.)
pub const FEATURE_RECORD: u32 = 256;
/// A version-21 feature: the volume is encrypted (K184). It needs a
/// volume id, which every seal is bound to.
pub const FEATURE_ENCRYPTED: u32 = 32;
/// A version-21 feature (K109, k109-1): an encrypted volume whose master
/// key each user's password opens, from a slot block past the seal tree
/// (`slots.rs`, docs/design/disk-encryption.md). Only with
/// FEATURE_ENCRYPTED. Code that knows no such feature refuses the volume.
pub const FEATURE_USER_SLOTS: u32 = 64;
/// A version-21 feature (K184, k184-2): per-user keys. A file's data is
/// sealed with its owner's key where its inode names one (`Meta::key`,
/// the two bytes after its mode), and each block's seal says which key
/// sealed it (`seal.rs`). Only with FEATURE_ENCRYPTED, and only from
/// mkfs: a volume made without it has seals that say nothing of keys.
pub const FEATURE_USER_KEYS: u32 = 128;
/// A version-20 feature: the superblock holds a volume id (volid-1).
pub const FEATURE_VOLUME_ID: u32 = 16;
/// A version-19 feature: files of at most INLINE_MAX bytes kept in their
/// inode (inline-1).
pub const FEATURE_INLINE: u32 = 8;

/// The features a volume of `version` may say.
pub const fn features_of(version: u32) -> u32 {
    if version >= VERSION_BIG {
        FEATURES_KNOWN
    } else if version >= VERSION_RECORD {
        // (Pools are of 26 only: a slot of 22 to 25 saying one is invalid.)
        FEATURES_KNOWN & !FEATURE_POOL
    } else if version >= VERSION_ENCRYPTED {
        FEATURES_KNOWN & !FEATURE_RECORD & !FEATURE_POOL
    } else if version >= VERSION_VOLUME_ID {
        FEATURES_KNOWN & !FEATURE_ENCRYPTED & !FEATURE_USER_SLOTS & !FEATURE_USER_KEYS & !FEATURE_RECORD & !FEATURE_POOL
    } else if version >= VERSION_INLINE {
        FEATURE_COPIES | FEATURE_QUOTAS | FEATURE_COMPRESSION | FEATURE_INLINE
    } else if version >= VERSION_QUOTAS {
        FEATURE_COPIES | FEATURE_QUOTAS | FEATURE_COMPRESSION
    } else if version >= VERSION_LIMITS {
        FEATURE_COPIES
    } else {
        0
    }
}
pub const BLOCK_SIZE: usize = 4096;
/// The name field of a slot. A name shorter than this has a NUL after
/// it there and takes one slot; one this long or longer takes two.
pub const NAME_MAX: usize = 28;
/// The longest name before version 17: the 28 bytes of the first slot
/// and 36 of a second (protocol::COMPONENT_MAX, the file service's own
/// limit, is the same).
pub const OLD_LONG_NAME_MAX: usize = NAME_MAX + MORE_NAME;
/// The longest name (version 17): POSIX's NAME_MAX on Linux and the BSDs,
/// in up to DIR8_NAME_SLOTS version-8 slots.
pub const LONG_NAME_MAX: usize = 255;
/// The name bytes a second slot holds: all of it but the type field.
pub const MORE_NAME: usize = 36;
/// The most blocks a volume may have: 4 GiB. Until version 6's code it
/// was 65536, 256 MiB. Block numbers are u32 and could go further; the
/// free map (one byte a block, in memory) and a file's 32-bit size are
/// what this keeps sensible.
pub const MAX_BLOCKS: u64 = 1 << 20;
/// What the code before it allowed: a superblock saying more is refused
/// there (see VERSION_TIMES).
pub const OLD_MAX_BLOCKS: u64 = 65536;

pub const SUPER_A: u64 = 0;
pub const SUPER_B: u64 = 1;
pub const FIRST_DATA: u64 = 2;

pub const TYPE_FILE: u32 = 1;
/// A directory inside a directory. Its entry's `inode` is not an inode
/// but the first block of its own chain of directory blocks, and its
/// `size` is 0. Only on a volume of VERSION_DIRECTORIES.
pub const TYPE_DIR: u32 = 2;
/// The second slot of a long name: 36 more bytes of the name, then this
/// as its type. It follows its entry's slot, in the same block.
pub const TYPE_MORE: u32 = 3;
/// A symbolic link (version 8): its inode holds the path it points to,
/// `size` bytes of it, where a file's inode holds block pointers.
pub const TYPE_SYMLINK: u32 = 4;
/// One of a file's names, when it has more than one (version 9, J109):
/// its `inode` is not a block but the file's number in the inode table
/// (TABLE_NAME), where the entry with that number - its name the number
/// in hex - points to the inode as any file's entry does. Its `size` is
/// not kept: the table's entry has it. Never 0.
pub const TYPE_LINKED: u32 = 5;
/// A socket's node (version 25, unix-named-1): an inode of this kind with
/// no bytes and no blocks - its owner, group and mode alone, as a file's.
/// What it names is a listener the file service keeps in memory: the
/// node only says the name is taken, and by a socket.
pub const TYPE_SOCKET: u32 = 6;
/// The inode table's name in the root (version 9): a directory of the
/// files that have more than one name, each entry named by its number
/// in hex. A name nothing else may have (the DEL byte first, which no
/// path may hold) and that no listing shows.
pub const TABLE_NAME: &str = "\x7finodes";

/// A number's name in the inode table.
pub fn table_name(number: u32) -> String {
    alloc::format!("{number:x}")
}

// ---- version 8: pointers, checksums, metadata -------------------------

/// The CRC32 a version-8 pointer carries of the block it points to (the
/// one partition.rs already has: CRC-32/ISO-HDLC, zlib's).
///
/// The same function as `partition::crc32`, sixteen bytes at a time
/// through sixteen tables ("slicing by 16") instead of a bit at a time:
/// every block read through a version-8 pointer is checked, and every
/// block written is summed, so this is on the path of every read and
/// write - partition.rs sums a few sectors once, at boot. A byte at a
/// time through one table, it was most of TaajFS's own time for a small
/// file (journal entry 492, smallfiles-1: 25 of a cached lookup's 28 us
/// on the host); sixteen at a time it is about four times faster (eight
/// at a time, three), and the same sums.
///
/// On an x86-64 CPU with PCLMULQDQ (asked once, by `cpuid`) the sum is
/// folded sixteen bytes at a time by carry-less multiplication instead
/// (taajfs-crc-1, K212): the same sums again - `clmul`'s tests compare
/// the two ways over every length to 600 bytes and every alignment. On
/// an AArch64 CPU with the CRC32 instructions (asked once, from
/// ID_AA64ISAR0_EL1) it is summed eight bytes an instruction (crc32x-1):
/// the host cannot run those, so `block_check_agrees` is run on
/// TheTaaJ (fsbench, in fsbench64-test's AArch64 boots). Not on a
/// soft-float x86-64 target (x86_64-unknown-none, which rustc64-test
/// compiles taajfs for): there SSE is off, and rustc refuses to turn it
/// on for one function - the tables do it all.
pub fn block_check(block: &[u8]) -> u32 {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    if let Some(sum) = clmul::block_check(block) {
        return sum;
    }
    #[cfg(target_arch = "aarch64")]
    if let Some(sum) = crc32x::block_check(block) {
        return sum;
    }
    block_check_tables(block)
}

/// Which way `block_check` sums on this CPU: "PCLMULQDQ", "crc32x", or
/// "tables".
pub fn block_check_way() -> &'static str {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    if clmul::available() {
        return "PCLMULQDQ";
    }
    #[cfg(target_arch = "aarch64")]
    if crc32x::available() {
        return "crc32x";
    }
    "tables"
}

/// Whether `block_check` gives the tables' sum for every length from 0
/// to 600 bytes, at every alignment from 0 to 15, of bytes that look
/// random: Err((length, start)) of the first that does not. For a
/// program to run on a CPU the host tests cannot (crc32x-1: fsbench on
/// AArch64); the host's own tests do the same for x86-64.
pub fn block_check_agrees() -> Result<(), (usize, usize)> {
    let mut data = [0u8; 616];
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    for byte in data.iter_mut() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *byte = x as u8;
    }
    for start in 0..16 {
        for length in 0..=600 {
            let piece = &data[start..start + length];
            if block_check(piece) != block_check_tables(piece) {
                return Err((length, start));
            }
        }
    }
    Ok(())
}

/// `block_check` through the tables alone, on every CPU.
pub fn block_check_tables(block: &[u8]) -> u32 {
    !crc_tables(0xFFFF_FFFF, block)
}

/// The tables' step: `crc` is the running sum, not yet inverted - as
/// `clmul` leaves it for the bytes after its last sixteen.
fn crc_tables(mut crc: u32, block: &[u8]) -> u32 {
    let mut sixteens = block.chunks_exact(16);
    for b in &mut sixteens {
        let low = crc ^ u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let t = &CRC_TABLES;
        crc = t[15][(low & 0xFF) as usize]
            ^ t[14][((low >> 8) & 0xFF) as usize]
            ^ t[13][((low >> 16) & 0xFF) as usize]
            ^ t[12][(low >> 24) as usize]
            ^ t[11][b[4] as usize]
            ^ t[10][b[5] as usize]
            ^ t[9][b[6] as usize]
            ^ t[8][b[7] as usize]
            ^ t[7][b[8] as usize]
            ^ t[6][b[9] as usize]
            ^ t[5][b[10] as usize]
            ^ t[4][b[11] as usize]
            ^ t[3][b[12] as usize]
            ^ t[2][b[13] as usize]
            ^ t[1][b[14] as usize]
            ^ t[0][b[15] as usize];
    }
    for &byte in sixteens.remainder() {
        crc = CRC_TABLES[0][((crc ^ u32::from(byte)) & 0xFF) as usize] ^ (crc >> 8);
    }
    crc
}

/// CRC-32 (the reflected 0x04C11DB7) by carry-less multiplication: the
/// folding of Intel's "Fast CRC Computation for Generic Polynomials
/// Using PCLMULQDQ" (2009), with its constants for this polynomial -
/// four 16-byte lanes folded 64 bytes at a time, then one, then a
/// Barrett reduction to 32 bits. Needs only PCLMULQDQ and SSE2 (every
/// x86-64 has SSE2, and TheTaaJ's programs are built with it) - built
/// only where the target has SSE2 on, so never on a soft-float one.
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod clmul {
    use core::arch::x86_64::{
        __m128i, _mm_and_si128, _mm_clmulepi64_si128, _mm_cvtsi128_si32, _mm_cvtsi32_si128, _mm_loadu_si128,
        _mm_set_epi64x, _mm_setr_epi32, _mm_srli_si128, _mm_xor_si128,
    };
    use core::sync::atomic::{AtomicU8, Ordering};

    /// What `cpuid` said: 0 not asked yet, 1 PCLMULQDQ, 2 none. Two
    /// threads asking at once both ask and both store the same answer.
    static FOUND: AtomicU8 = AtomicU8::new(0);

    pub(super) fn available() -> bool {
        // Miri has no CPUID or system registers: the plain sum there
        // (j78-cache-2, so the cache's and the device's tests run under it).
        if cfg!(miri) {
            return false;
        }
        match FOUND.load(Ordering::Relaxed) {
            1 => true,
            2 => false,
            _ => {
                // Leaf 1, ECX bit 1: PCLMULQDQ.
                let yes = core::arch::x86_64::__cpuid(1).ecx & (1 << 1) != 0;
                FOUND.store(if yes { 1 } else { 2 }, Ordering::Relaxed);
                yes
            }
        }
    }

    /// The sum of `block`, or None if this CPU cannot, or `block` is too
    /// short to be worth it (under 64 bytes: the tables are as quick).
    pub(super) fn block_check(block: &[u8]) -> Option<u32> {
        if block.len() < 64 || !available() {
            return None;
        }
        let whole = block.len() & !15;
        // SAFETY: `available` saw PCLMULQDQ in `cpuid`, and SSE2 is in
        // every x86-64; `whole` is at least 64 and a multiple of 16, as
        // `fold` needs.
        let crc = unsafe { fold(0xFFFF_FFFF, &block[..whole]) };
        Some(!super::crc_tables(crc, &block[whole..]))
    }

    /// k1, k2 (64 bytes on), k3, k4 (16 on), k5 (4 on): x^n mod P for
    /// the folding distances, reflected and shifted as Intel's paper
    /// gives them; then P and Barrett's mu.
    const K1: i64 = 0x01_5444_2BD4;
    const K2: i64 = 0x01_C6E4_1596;
    const K3: i64 = 0x01_7519_97D0;
    const K4: i64 = 0x00_CCAA_009E;
    const K5: i64 = 0x01_63CD_6124;
    const P: i64 = 0x01_DB71_0641;
    const MU: i64 = 0x01_F701_1641;

    /// The running sum `crc` (not inverted) carried over `bytes`.
    ///
    /// # Safety
    ///
    /// The CPU must have PCLMULQDQ; `bytes.len()` must be a multiple of
    /// 16 and at least 64.
    #[target_feature(enable = "pclmulqdq,sse2")]
    unsafe fn fold(crc: u32, bytes: &[u8]) -> u32 {
        debug_assert!(bytes.len() >= 64 && bytes.len() % 16 == 0);
        // Sixteen bytes from `bytes` at `at`: in bounds, as each caller
        // below checks against the length first.
        let load = |at: usize| -> __m128i {
            let lane: &[u8; 16] = bytes[at..at + 16].try_into().unwrap();
            // SAFETY: `lane` is 16 readable bytes; an unaligned load.
            unsafe { _mm_loadu_si128(lane.as_ptr().cast()) }
        };
        let mut x1 = _mm_xor_si128(load(0), _mm_cvtsi32_si128(crc as i32));
        let mut x2 = load(16);
        let mut x3 = load(32);
        let mut x4 = load(48);
        let mut at = 64;

        // Four lanes, each folded 64 bytes on.
        let k1k2 = _mm_set_epi64x(K2, K1);
        while bytes.len() - at >= 64 {
            let f = |x: __m128i, next: __m128i| {
                _mm_xor_si128(
                    _mm_xor_si128(_mm_clmulepi64_si128(x, k1k2, 0x00), _mm_clmulepi64_si128(x, k1k2, 0x11)),
                    next,
                )
            };
            x1 = f(x1, load(at));
            x2 = f(x2, load(at + 16));
            x3 = f(x3, load(at + 32));
            x4 = f(x4, load(at + 48));
            at += 64;
        }

        // The four into one, then the rest sixteen at a time.
        let k3k4 = _mm_set_epi64x(K4, K3);
        let f16 = |x: __m128i, next: __m128i| {
            _mm_xor_si128(
                _mm_xor_si128(_mm_clmulepi64_si128(x, k3k4, 0x00), _mm_clmulepi64_si128(x, k3k4, 0x11)),
                next,
            )
        };
        x1 = f16(x1, x2);
        x1 = f16(x1, x3);
        x1 = f16(x1, x4);
        while bytes.len() - at >= 16 {
            x1 = f16(x1, load(at));
            at += 16;
        }

        // 128 bits to 64.
        let low32 = _mm_setr_epi32(!0, 0, !0, 0);
        let x2 = _mm_clmulepi64_si128(x1, k3k4, 0x10);
        x1 = _mm_xor_si128(_mm_srli_si128(x1, 8), x2);
        let k5 = _mm_set_epi64x(0, K5);
        let x2 = _mm_srli_si128(x1, 4);
        x1 = _mm_xor_si128(_mm_clmulepi64_si128(_mm_and_si128(x1, low32), k5, 0x00), x2);

        // Barrett: 64 bits to the 32 of the sum.
        let poly = _mm_set_epi64x(MU, P);
        let mut x2 = _mm_and_si128(x1, low32);
        x2 = _mm_clmulepi64_si128(x2, poly, 0x10);
        x2 = _mm_and_si128(x2, low32);
        x2 = _mm_clmulepi64_si128(x2, poly, 0x00);
        x1 = _mm_xor_si128(x1, x2);
        _mm_cvtsi128_si32(_mm_srli_si128(x1, 4)) as u32
    }

    #[cfg(test)]
    mod tests {
        use super::super::{block_check, block_check_tables, crc_tables};

        /// Bytes that look random, the same every run (xorshift).
        fn bytes(n: usize, seed: u64) -> alloc::vec::Vec<u8> {
            let mut x = seed | 1;
            (0..n)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    x as u8
                })
                .collect()
        }

        #[test]
        fn the_fold_gives_the_tables_sums_at_every_length_and_alignment() {
            if !super::available() {
                std::println!("no PCLMULQDQ on this CPU: the fold not checked");
                return;
            }
            let data = bytes(600 + 16, 7);
            for start in 0..16 {
                for len in 0..=600 {
                    let piece = &data[start..start + len];
                    assert_eq!(block_check(piece), block_check_tables(piece), "{len} bytes from {start}");
                }
            }
            for len in [4096 - 4, 4096, 4096 + 13, 65536, 65536 + 63] {
                let piece = bytes(len, len as u64);
                assert_eq!(block_check(&piece), block_check_tables(&piece), "{len} bytes");
            }
        }

        #[test]
        fn the_fold_carries_a_running_sum() {
            if !super::available() {
                return;
            }
            let data = bytes(256, 3);
            for crc in [0, 0xFFFF_FFFF, 0x1234_5678, 0x8000_0001] {
                // SAFETY: available() said yes; 256 is a multiple of 16.
                let folded = unsafe { super::fold(crc, &data) };
                assert_eq!(folded, crc_tables(crc, &data), "from {crc:#x}");
            }
        }

        #[test]
        fn the_known_sums_both_ways() {
            let mut long = [0u8; 100];
            long[..9].copy_from_slice(b"123456789");
            for check in [block_check, block_check_tables] {
                assert_eq!(check(b"123456789"), 0xCBF4_3926);
                assert_eq!(check(&[0u8; 4096]), crate::partition::crc32(&[0u8; 4096]));
                assert_eq!(check(&long), crate::partition::crc32(&long));
            }
        }

        #[test]
        fn the_self_test_passes_and_names_the_way() {
            assert_eq!(super::super::block_check_agrees(), Ok(()));
            let way = super::super::block_check_way();
            assert_eq!(way, if super::available() { "PCLMULQDQ" } else { "tables" });
        }
    }
}

/// CRC-32 (the reflected 0x04C11DB7) by AArch64's CRC32 instructions,
/// optional in ARMv8.0 and required from ARMv8.1 (crc32x-1): CRC32X
/// sums eight bytes, CRC32B one - the same polynomial as the tables,
/// with no inversion of its own.
#[cfg(target_arch = "aarch64")]
mod crc32x {
    use core::arch::aarch64::{__crc32b, __crc32d};
    use core::sync::atomic::{AtomicU8, Ordering};

    /// What ID_AA64ISAR0_EL1 said: 0 not asked yet, 1 CRC32, 2 none.
    /// Two threads asking at once both ask and both store the same.
    static FOUND: AtomicU8 = AtomicU8::new(0);

    pub(super) fn available() -> bool {
        // Miri has no CPUID or system registers: the plain sum there
        // (j78-cache-2, so the cache's and the device's tests run under it).
        if cfg!(miri) {
            return false;
        }
        match FOUND.load(Ordering::Relaxed) {
            1 => true,
            2 => false,
            _ => {
                let isar0: u64;
                // SAFETY: a read of ID_AA64ISAR0_EL1 into a register,
                // touching no memory, stack or flags. At EL0 it traps,
                // and the kernel answers it - TheTaaJ's (id-regs-1:
                // the fields a program may act on, at the lowest any
                // CPU has) as Linux's does - and goes on at the next
                // instruction.
                unsafe {
                    core::arch::asm!("mrs {}, ID_AA64ISAR0_EL1", out(reg) isar0, options(nomem, nostack, preserves_flags));
                }
                // CRC32, bits 16 to 19: 1 or more, the instructions are there.
                let yes = (isar0 >> 16) & 0xF >= 1;
                FOUND.store(if yes { 1 } else { 2 }, Ordering::Relaxed);
                yes
            }
        }
    }

    /// The sum of `block`, or None if this CPU cannot.
    pub(super) fn block_check(block: &[u8]) -> Option<u32> {
        if !available() {
            return None;
        }
        // SAFETY: `available` saw the CRC32 instructions in
        // ID_AA64ISAR0_EL1.
        Some(!unsafe { sum(0xFFFF_FFFF, block) })
    }

    /// The running sum `crc` (not inverted) carried over `bytes`.
    ///
    /// # Safety
    ///
    /// The CPU must have the CRC32 instructions.
    #[target_feature(enable = "crc")]
    unsafe fn sum(mut crc: u32, bytes: &[u8]) -> u32 {
        let mut eights = bytes.chunks_exact(8);
        for eight in &mut eights {
            let word = u64::from_le_bytes([eight[0], eight[1], eight[2], eight[3], eight[4], eight[5], eight[6], eight[7]]);
            crc = __crc32d(crc, word);
        }
        for &byte in eights.remainder() {
            crc = __crc32b(crc, byte);
        }
        crc
    }
}

/// The tables, worked out by the compiler (16 KiB). `CRC_TABLES[0][b]`
/// is the CRC of the byte b; `CRC_TABLES[k][b]`, of b followed by k zero
/// bytes - what b contributes from k bytes further back, so that sixteen
/// bytes are looked up at once and their parts added (XORed).
const CRC_TABLES: [[u32; 256]; 16] = {
    let mut tables = [[0u32; 256]; 16];
    let mut i = 0;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
            bit += 1;
        }
        tables[0][i] = crc;
        i += 1;
    }
    let mut k = 1;
    while k < 16 {
        let mut i = 0;
        while i < 256 {
            let previous = tables[k - 1][i];
            tables[k][i] = (previous >> 8) ^ tables[0][(previous & 0xFF) as usize];
            i += 1;
        }
        k += 1;
    }
    tables
};

/// A version-8 pointer on the disk: the block's number (u64), then the
/// CRC32 of what is in it.
pub const POINTER: usize = 12;

/// Reads a pointer at `at` of a block of a volume of `version`: the
/// block and its check. Below version 26 a number past u32 is damage, as
/// it always was (None): no volume of those versions reaches one. From
/// 26 any u64 is a pointer, and whether it is inside the volume is the
/// reader's check, as for any pointer.
pub fn get_pointer(bytes: &[u8], at: usize, version: u32) -> Option<(u64, u32)> {
    let number = get_u64(bytes, at);
    if version < VERSION_BIG {
        u32::try_from(number).ok()?;
    }
    Some((from_disk(number), get_u32(bytes, at + 8)))
}

pub fn put_pointer(bytes: &mut [u8], at: usize, number: u64, check: u32) {
    put_u64(bytes, at, to_disk(number));
    put_u32(bytes, at + 8, check);
}

/// A block number or a generation for a field the format keeps as u32
/// (an attribute block's pointer in JAI8, JAF8 and JAH8, a TFCR record,
/// the layouts before version 8, the superblock's old 36 bytes below
/// version 26). Each writer of such a field chooses it only for a number
/// that fits - a wider layout otherwise (`wide`), or a volume below 26,
/// which no number past u32 reaches (`max_blocks`, `get_pointer`, a
/// commit's generation limit) - so one that does not is a bug, and stops
/// here rather than being cut to its low 32 bits.
pub fn fit32(number: u64) -> u32 {
    u32::try_from(number).expect("a block number or generation past u32, for a 32-bit field of the format")
}

/// Whether block `number` needs a 64-bit field on the disk (version 26):
/// it is past u32 there. Where a layout keeps a u32 (JAI8, JAF8, JAH8,
/// TFCR), such a number takes the wider layout instead.
pub fn wide(number: u64) -> bool {
    to_disk(number) > u64::from(u32::MAX)
}

/// The first block number that is `wide`: 2^32 (the test build's window
/// may move it, `HighWindow`). A block that must stay narrow is given
/// out below it (`Volume`'s symbolic links of 4013 to 4016 bytes).
pub fn wide_from() -> u64 {
    #[cfg(test)]
    if let Some(window) = HIGH_WINDOW.get() {
        return window.from;
    }
    1 << 32
}

// ---- block numbers as the disk holds them ---------------------------
//
// The disk holds a block's number as the volume does: `to_disk` and
// `from_disk` give it back unchanged. The test build alone may set a
// window (`HighWindow`): every block from `from` on is written on the
// disk as a number past u32 - at `to` and up - and read back to the
// volume's own number. So a small volume in memory, with its free map in
// range (JAM8, JAM9: this step has no JAMA), writes every pointer,
// attribute block, record and superblock field past u32 that version 26
// may hold, and each is read back through the same parsers a big volume
// uses (docs/design/taajfs-pools.md, part 5's test 2). Only the bytes on
// the disk differ from a volume without the window; the device's own
// numbers do not. Each thread has its own, as tests run in threads.

/// The test build's window of block numbers (see above): blocks at
/// `from` and up are written on the disk at `to + (number - from)`.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HighWindow {
    pub from: u64,
    pub to: u64,
}

#[cfg(test)]
std::thread_local! {
    static HIGH_WINDOW: core::cell::Cell<Option<HighWindow>> = const { core::cell::Cell::new(None) };
}

/// The test build: sets this thread's window (None: none), and gives
/// back the one before.
#[cfg(test)]
pub fn set_high_window(window: Option<HighWindow>) -> Option<HighWindow> {
    if let Some(w) = window {
        assert!(w.from >= FIRST_DATA && w.to > u64::from(u32::MAX) && w.to >= w.from, "a window past u32, above the superblocks");
    }
    HIGH_WINDOW.replace(window)
}

/// Block `number` as the disk holds it (see above).
#[inline]
pub fn to_disk(number: u64) -> u64 {
    #[cfg(test)]
    if let Some(w) = HIGH_WINDOW.get() {
        if number >= w.from {
            // (u64::MAX, the number of no block, stays past every volume.)
            return number.saturating_add(w.to - w.from);
        }
    }
    number
}

/// A number the disk holds as the volume's block number (see above). In
/// the test build's window, a number in the gap below `to` is none the
/// volume has: u64::MAX, past the end of every volume.
#[inline]
pub fn from_disk(number: u64) -> u64 {
    #[cfg(test)]
    if let Some(w) = HIGH_WINDOW.get() {
        if number >= w.to {
            return number - (w.to - w.from);
        }
        if number >= w.from {
            return u64::MAX;
        }
    }
    number
}

pub fn get_u64(bytes: &[u8], at: usize) -> u64 {
    u64::from(get_u32(bytes, at)) | u64::from(get_u32(bytes, at + 4)) << 32
}

pub fn put_u64(bytes: &mut [u8], at: usize, value: u64) {
    put_u32(bytes, at, value as u32);
    put_u32(bytes, at + 4, (value >> 32) as u32);
}

/// Who a file or a directory belongs to, what may be done with it, and
/// when it last changed in itself and was last read (version 8, J76).
/// Kept, not enforced: what enforces them waits for users on TheTaaJ
/// (K108). The time its contents last changed is the inode's `time`, or
/// a directory's `modified`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Meta {
    pub owner: u32,
    pub group: u32,
    /// The permission bits, as `chmod` takes them (0o7777 at most).
    pub mode: u16,
    /// When its metadata or contents last changed (`ctime`).
    pub changed: u64,
    /// When it was last read (`atime`): kept only if the volume is told
    /// to (it costs a write for every read); else 0.
    pub accessed: u64,
    /// Whose key seals the file's data (K184, FEATURE_USER_KEYS): a user's
    /// number, 0 for none - the volume's own key. In the two bytes after
    /// the mode, which were 0 before: every older file has none. A
    /// directory's is what files and directories made in it take.
    pub key: u16,
}

/// The modes a file and a directory get when nothing said otherwise.
pub const MODE_FILE: u16 = 0o644;
pub const MODE_DIR: u16 = 0o755;
/// A symbolic link's mode: as Linux, every bit - what it points to
/// decides.
pub const MODE_SYMLINK: u16 = 0o777;

impl Meta {
    pub const fn new(mode: u16) -> Meta {
        Meta { owner: 0, group: 0, mode, changed: 0, accessed: 0, key: 0 }
    }

    /// At `at`: owner, group, mode (u16), key (u16, K184; spare and 0
    /// before), the two times.
    fn parse(bytes: &[u8], at: usize) -> Meta {
        Meta {
            owner: get_u32(bytes, at),
            group: get_u32(bytes, at + 4),
            mode: (get_u32(bytes, at + 8) & 0xFFFF) as u16,
            changed: get_u64(bytes, at + 12),
            accessed: get_u64(bytes, at + 20),
            key: (get_u32(bytes, at + 8) >> 16) as u16,
        }
    }

    fn write(&self, bytes: &mut [u8], at: usize) {
        put_u32(bytes, at, self.owner);
        put_u32(bytes, at + 4, self.group);
        put_u32(bytes, at + 8, u32::from(self.mode) | u32::from(self.key) << 16);
        put_u64(bytes, at + 12, self.changed);
        put_u64(bytes, at + 20, self.accessed);
    }
}

/// Meta's bytes on the disk.
const META_SIZE: usize = 28;

/// A version-8 directory block's magic, "JAF8".
pub const MAGIC_DIR8: u32 = 0x3846_414A;
/// Its header: magic, slot count, the next block (a pointer), then the
/// directory's own metadata and the time it last changed (only the
/// first block's are read).
pub const DIR8_HEADER: usize = 4 + 4 + POINTER + META_SIZE + 8;
/// Its slots: 40 bytes of name, the inode (a pointer), the size (u64),
/// the type.
pub const DIR8_ENTRY_SIZE: usize = 64;
pub const NAME8: usize = 40;
/// The name bytes a version-8 slot after the first holds: all of it but
/// the type field (version 17; version 8 wrote 24 there, NUL padded -
/// the same bytes).
pub const MORE_NAME8: usize = DIR8_ENTRY_SIZE - 4;
/// The most slots one version-8 entry takes: 40 + 4 * 60 >= 255.
pub const DIR8_NAME_SLOTS: usize = 1 + (LONG_NAME_MAX - NAME8).div_ceil(MORE_NAME8);
/// 63 slots fit in one block.
pub const DIR8_ENTRIES: usize = (BLOCK_SIZE - DIR8_HEADER) / DIR8_ENTRY_SIZE;
/// A version-8 directory's first block whose attribute block is past
/// u32 (version 26), "JAF9": a JAF8 block with 62 slots, and the
/// attribute block named by a pointer in its last 12 bytes
/// (`DIR9_ATTRIBUTES_AT`). Only a first block with such an attribute
/// block is written so; the blocks after it, which carry none, stay
/// JAF8, and a directory whose attribute block is below 2^32 keeps JAF8.
pub const MAGIC_DIR9: u32 = 0x3946_414A;
/// Its slots: 56 + 62 x 64 = 4024 bytes, before the pointer.
pub const DIR9_ENTRIES: usize = DIR8_ENTRIES - 1;
/// A version-8 inode's magic, "JAI8".
pub const MAGIC_INODE8: u32 = 0x3849_414A;
/// A version-8 inode whose attribute block is past u32 (version 26),
/// "JAI9": JAI8's header with the attribute block named by a pointer at
/// 72..84 (`INODE9_HEADER`), then the same 334 pointers, or at most
/// INLINE_MAX9 bytes of an inline file or a symbolic link's target. Only
/// an inode with such an attribute block is written so.
pub const MAGIC_INODE9: u32 = 0x3949_414A;
/// Its header: magic, type (u32 each), size, stamp, time, block count
/// (u64 each, from 8), the metadata (at 40), the link count and the
/// depth (u16 each, at 68), the attribute block and its check (u32
/// each, at 72; version 10, before it spare and 0); then pointers - or
/// a symbolic link's target.
pub const INODE8_HEADER: usize = 40 + META_SIZE + 4 + 8;
/// Where a version-8 inode names its attribute block (version 10).
pub const INODE8_ATTRIBUTES_AT: usize = 72;
/// 334 pointers fit after it.
pub const INODE8_POINTERS: usize = (BLOCK_SIZE - INODE8_HEADER) / POINTER;
/// JAI9's header (version 26): JAI8's, its attribute block a pointer.
pub const INODE9_HEADER: usize = INODE8_ATTRIBUTES_AT + POINTER;
/// Still 334 pointers after it: 4012 / 12.
const _: () = assert!((BLOCK_SIZE - INODE9_HEADER) / POINTER == INODE8_POINTERS);
/// What JAI9 keeps of an inline file or a symbolic link's target: 4012
/// bytes, four fewer than JAI8. A symbolic link longer than this keeps
/// JAI8, so its attribute block is given out below 2^32; an inline file
/// longer than this whose attribute block is past u32 moves its bytes to
/// a block.
pub const INLINE_MAX9: usize = BLOCK_SIZE - INODE9_HEADER;
/// The longest symbolic link: what fits after the header.
pub const SYMLINK_MAX: usize = BLOCK_SIZE - INODE8_HEADER;
/// The most bytes a file keeps in its inode (version 19, inline-1): the
/// room after the header, where a bigger file's pointers go and a
/// symbolic link's target - 4016 bytes.
pub const INLINE_MAX: usize = BLOCK_SIZE - INODE8_HEADER;
/// The depth an inline file's inode says (its high byte): no pointers,
/// no blocks - its bytes after the header. No other inode has a depth
/// past 4 (past 2 below version 26).
pub const INLINE_DEPTH: u16 = 0xFF00;
/// A version-8 index block: nothing but pointers, 341 of them. Its
/// parent's pointer checks it.
pub const INDEX8_POINTERS: usize = BLOCK_SIZE / POINTER;
/// The biggest version-8 file: two levels of index blocks under the
/// inode's pointers - 334 * 341 * 341 blocks, about 145 GiB. A volume
/// is smaller (MAX_BLOCKS8), and is the limit first. In u64 (K175): the
/// product does not fit a 32-bit usize.
pub const MAX_FILE_SIZE8: u64 = INODE8_POINTERS as u64 * INDEX8_POINTERS as u64 * INDEX8_POINTERS as u64 * BLOCK_SIZE as u64;
/// The biggest version-26 file: four levels of index blocks - 334 x 341^4
/// blocks, about 16.4 PiB. A size past it is TooBig, though the field
/// could say more.
pub const MAX_FILE_SIZE26: u64 = INODE8_POINTERS as u64 * (INDEX8_POINTERS as u64).pow(4) * BLOCK_SIZE as u64;

/// The most levels of index a version-8 inode of a volume of `version`
/// has: 2, and from version 26 4. More is damage.
pub const fn max_depth(version: u32) -> u16 {
    if version >= VERSION_BIG { 4 } else { 2 }
}
/// A version-8 hashed directory's index, "JAH8": magic, bucket count,
/// a spare word, the directory's metadata and time (as a first block's,
/// at the same place), then each bucket's first block as a pointer.
pub const HASH_MAGIC8: u32 = 0x3848_414A;
/// A JAH8 index whose directory's attribute block is past u32 (version
/// 26), "JAH9": the attribute block named by a pointer in its last 12
/// bytes (`DIR9_ATTRIBUTES_AT`; its 256 buckets end at 3128).
pub const HASH_MAGIC9: u32 = 0x3948_414A;
pub const HASH8_HEADER: usize = DIR8_HEADER;
pub const HASH8_BUCKETS_MAX: usize = 256;
const _: () = assert!(HASH8_HEADER + POINTER * HASH8_BUCKETS_MAX <= BLOCK_SIZE);
/// Where a version-8 first block (directory or hash index) keeps the
/// directory's metadata and time.
pub const DIR8_META_AT: usize = 4 + 4 + POINTER;
pub const DIR8_MODIFIED_AT: usize = DIR8_META_AT + META_SIZE;

/// Where a version-8 directory's first block names its attribute block
/// (version 23): its block number and CRC32, u32 each; (0, 0) is none.
/// The block's last eight bytes, which no layout before wrote: a JAF8
/// block's slots end at 4088, a JAH8 index's buckets at 3128.
pub const DIR8_ATTRIBUTES_AT: usize = BLOCK_SIZE - 8;
const _: () = assert!(DIR8_HEADER + DIR8_ENTRIES * DIR8_ENTRY_SIZE <= DIR8_ATTRIBUTES_AT);
const _: () = assert!(HASH8_HEADER + POINTER * HASH8_BUCKETS_MAX <= DIR8_ATTRIBUTES_AT);
/// Where a JAF9 block or a JAH9 index (version 26) names the directory's
/// attribute block: a pointer, the block's last 12 bytes.
pub const DIR9_ATTRIBUTES_AT: usize = BLOCK_SIZE - POINTER;
const _: () = assert!(DIR8_HEADER + DIR9_ENTRIES * DIR8_ENTRY_SIZE <= DIR9_ATTRIBUTES_AT);
const _: () = assert!(HASH8_HEADER + POINTER * HASH8_BUCKETS_MAX <= DIR9_ATTRIBUTES_AT);

/// What a version-8 directory keeps of itself in its first block: its
/// metadata, the time its contents last changed, and (version 23) its
/// attribute block. Kept together because every new copy of a first
/// block - a name added, a hashed directory's bucket written, chmod, a
/// repair, an upgrade, a block moved by a shrink - is written from what
/// the old one said: so whatever keeps a directory's owner and times
/// keeps its attributes too, with no code of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirMeta {
    pub meta: Meta,
    pub modified: u64,
    /// Version 23: the directory's attribute block and its check; (0, 0)
    /// when it has none.
    pub attributes: (u64, u32),
}

impl DirMeta {
    /// A directory's metadata with no attributes.
    pub const fn new(meta: Meta, modified: u64) -> DirMeta {
        DirMeta { meta, modified, attributes: (0, 0) }
    }
}

/// A directory's metadata, as the header of its first block keeps it
/// (version 8), and its attribute block (version 23; zeros before): None
/// from an older block, and from a JAF9 or JAH9 one on a volume below
/// version 26.
pub fn dir_meta(block: &Block, version: u32) -> Option<DirMeta> {
    let attributes = match get_u32(block, 0) {
        MAGIC_DIR8 | HASH_MAGIC8 => (from_disk(u64::from(get_u32(block, DIR8_ATTRIBUTES_AT))), get_u32(block, DIR8_ATTRIBUTES_AT + 4)),
        // (A number the volume cannot have: past its end, which the
        // reader of the attributes finds.)
        MAGIC_DIR9 | HASH_MAGIC9 if version >= VERSION_BIG => get_pointer(block, DIR9_ATTRIBUTES_AT, version).unwrap_or((u64::MAX, 0)),
        _ => return None,
    };
    Some(DirMeta { meta: Meta::parse(block, DIR8_META_AT), modified: get_u64(block, DIR8_MODIFIED_AT), attributes })
}

/// Whether a directory block's magic is a first block's or a bucket's of
/// version 8: JAF8, or JAF9 on a volume of version 26.
pub fn is_dir8(magic: u32, version: u32) -> bool {
    magic == MAGIC_DIR8 || (magic == MAGIC_DIR9 && version >= VERSION_BIG)
}

/// Whether a block's magic is a version-8 hashed index: JAH8, or JAH9 on
/// a volume of version 26.
pub fn is_hash8(magic: u32, version: u32) -> bool {
    magic == HASH_MAGIC8 || (magic == HASH_MAGIC9 && version >= VERSION_BIG)
}

/// Whether `dir`'s metadata can go into the version-8 first block
/// `block` as it is (`put_dir_meta`): always for an index, and for a
/// directory block unless its attribute block is past u32 (JAF9) and
/// its slots are more than JAF9's 62 - then the directory is written
/// again, its last entry moved to a next block.
pub fn dir_meta_fits(block: &Block, dir: &DirMeta) -> bool {
    let magic = get_u32(block, 0);
    let directory = magic == MAGIC_DIR8 || magic == MAGIC_DIR9;
    !directory || !wide(dir.attributes.0) || get_u32(block, 4) as usize <= DIR9_ENTRIES
}

/// Writes a directory's metadata into a version-8 first block, its
/// attribute block with it: into a JAF8 or JAH8 block as a u32 if it is
/// below 2^32, else (version 26) by a pointer, and the block made JAF9 or
/// JAH9 - and back, as its attribute block moves. The block must hold it
/// (`dir_meta_fits`).
pub fn put_dir_meta(block: &mut Block, dir: &DirMeta) {
    let magic = get_u32(block, 0);
    let index = magic == HASH_MAGIC8 || magic == HASH_MAGIC9;
    assert!(index || magic == MAGIC_DIR8 || magic == MAGIC_DIR9, "a directory's metadata put into a block that is no first block");
    assert!(dir_meta_fits(block, dir), "a JAF9 block of more than DIR9_ENTRIES slots");
    dir.meta.write(block, DIR8_META_AT);
    put_u64(block, DIR8_MODIFIED_AT, dir.modified);
    // The last 12 bytes are JAF9's and JAH9's attribute field; JAF8's and
    // JAH8's are the last 8 - before them, in a JAF8 block of 63 slots,
    // the last slot's type. What neither layout's slots use is cleared,
    // so a block written again in the other keeps no word of the first.
    let free_from = if index || get_u32(block, 4) as usize <= DIR9_ENTRIES { DIR9_ATTRIBUTES_AT } else { DIR8_ATTRIBUTES_AT };
    block[free_from..].fill(0);
    let (number, check) = dir.attributes;
    if wide(number) {
        put_u32(block, 0, if index { HASH_MAGIC9 } else { MAGIC_DIR9 });
        put_pointer(block, DIR9_ATTRIBUTES_AT, number, check);
    } else {
        put_u32(block, 0, if index { HASH_MAGIC8 } else { MAGIC_DIR8 });
        put_u32(block, DIR8_ATTRIBUTES_AT, fit32(to_disk(number)));
        put_u32(block, DIR8_ATTRIBUTES_AT + 4, check);
    }
}

/// The free map's index on a version-8 volume, "JAM8": magic, chunk
/// count, the newest time (u64), then each chunk as a pointer, then
/// chunk 0's bits in what is left.
pub const MAP_MAGIC8: u32 = 0x384D_414A;
pub const MAP8_CHUNKS_MAX: usize = 256;
pub const MAP8_HEADER: usize = 16 + POINTER * MAP8_CHUNKS_MAX;
pub const INLINE8_BITS: usize = (BLOCK_SIZE - MAP8_HEADER) * 8;
/// The most blocks a version-8 volume has: what its free map holds,
/// with the index's own bits - about 32 GiB. (Past that a map needs a
/// second level of index: version 17's, `MAP_MAGIC9`.)
pub const MAX_BLOCKS8: u64 = (INLINE8_BITS + MAP8_CHUNKS_MAX * MAP_BITS) as u64;

/// The free map's index with a second level (version 17), "JAM9": as
/// "JAM8", but each of its pointers names a group block - nothing but
/// pointers, MAP9_GROUP of them, to chunks - instead of a chunk. Only a
/// map of more than MAP8_CHUNKS_MAX chunks is written so: a smaller one
/// is "JAM8", whatever the version.
///
/// ```text
///  index:  [ "JAM9" ][ chunks ][ newest ][ 256 pointers to groups ][ bits of blocks 0.. ]
///  group:  [ 341 pointers to chunks                                                   ]
/// ```
pub const MAP_MAGIC9: u32 = 0x394D_414A;
/// The chunks a group block names.
pub const MAP9_GROUP: usize = INDEX8_POINTERS;
/// The most blocks a version-17 volume has: what a map of two levels
/// holds - about 10.6 TiB, under what a u32 block number reaches.
pub const MAX_BLOCKS17: u64 = (INLINE8_BITS + MAP8_CHUNKS_MAX * MAP9_GROUP * MAP_BITS) as u64;

/// How many group blocks a version-8 map of `chunks` chunks has: none
/// for one of MAP8_CHUNKS_MAX or fewer (its index names them), else one
/// for each MAP9_GROUP.
pub const fn map9_groups(chunks: usize) -> usize {
    if chunks <= MAP8_CHUNKS_MAX { 0 } else { chunks.div_ceil(MAP9_GROUP) }
}

/// The most blocks a version-26 volume has (`MAX_BLOCKS26`): 2^51, 8
/// EiB. The byte just past its end is at 2^63, so every offset in it is
/// one an `i64` file offset reaches (`pread`, `lseek`). A slot of version
/// 26 may say up to this many (`Superblock::is_valid`).
pub const MAX_BLOCKS26: u64 = 1 << 51;

/// The most blocks this code makes, grows or mounts a volume of
/// `version` to: what its free map reaches - version 26's, JAMA
/// (`jama`), MAX_BLOCKS26. A slot that says more is not mounted
/// (`Volume::mount`), nor checked: no map, Bitmap or walk is sized by
/// a number the disk says past it.
pub const fn max_blocks(version: u32) -> u64 {
    if version >= VERSION_BIG {
        MAX_BLOCKS26
    } else if version >= VERSION_LIMITS {
        MAX_BLOCKS17
    } else if version >= VERSION_CHECKSUMS {
        MAX_BLOCKS8
    } else {
        MAX_BLOCKS
    }
}

/// How many chunks after the index a version-8 map of `total_blocks`
/// has.
pub const fn map8_chunks(total_blocks: u64) -> usize {
    let total = total_blocks;
    if total <= INLINE8_BITS as u64 { 0 } else { chunk_count((total - INLINE8_BITS as u64).div_ceil(MAP_BITS as u64)) }
}

/// A count of map chunks as a `usize`: one past what `usize` holds is
/// `usize::MAX`, more than any map may have, never a wrapped count.
const fn chunk_count(chunks: u64) -> usize {
    if chunks > usize::MAX as u64 { usize::MAX } else { chunks as usize }
}

/// The first block chunk `chunk` of a version-8 map covers, and how
/// many (chunk 0: the index's own bits).
pub fn map8_range(chunk: u64) -> (u64, u64) {
    let (inline, bits) = (INLINE8_BITS as u64, MAP_BITS as u64);
    if chunk == 0 { (0, inline) } else { ((chunk - 1).saturating_mul(bits).saturating_add(inline), bits) }
}

pub const DIR_HEADER: usize = 16;
pub const DIR_ENTRY_SIZE: usize = 40;
/// 102 entries fit in one directory block.
pub const DIR_ENTRIES: usize = (BLOCK_SIZE - DIR_HEADER) / DIR_ENTRY_SIZE;

pub const INODE_HEADER: usize = 16;
/// 1020 block pointers fit in one inode block.
pub const INODE_BLOCKS: usize = (BLOCK_SIZE - INODE_HEADER) / 4;
/// The most a file reaches with its blocks named in the inode itself:
/// just under 4 MB. Anything bigger is a big file (version 3).
pub const DIRECT_MAX: usize = INODE_BLOCKS * BLOCK_SIZE;
/// A stamped inode's magic, "JAFT" when read as bytes on disk.
pub const MAGIC_STAMPED: u32 = 0x5446_414A;
/// A stamped inode's header: the four fields, then the stamp, u64.
pub const STAMPED_HEADER: usize = 24;
/// 1018 block pointers fit after it.
pub const STAMPED_BLOCKS: usize = (BLOCK_SIZE - STAMPED_HEADER) / 4;
/// The most a stamped inode reaches with its own block list.
pub const STAMPED_DIRECT_MAX: usize = STAMPED_BLOCKS * BLOCK_SIZE;
/// A timed inode's magic, "JAFU" when read as bytes on disk.
pub const MAGIC_TIMED: u32 = 0x5546_414A;
/// A timed inode's header: the four fields, the stamp, then the time,
/// u64 each.
pub const TIMED_HEADER: usize = 32;
/// 1016 block pointers fit after it.
pub const TIMED_BLOCKS: usize = (BLOCK_SIZE - TIMED_HEADER) / 4;
/// 1024 block numbers fit in one index block.
pub const INDEX_BLOCKS: usize = BLOCK_SIZE / 4;
/// The biggest file: what a timed inode's index blocks reach, 1016 *
/// 1024 blocks - just under 4 GiB, so that the 32-bit size can say it
/// (the other layouts reach a little further; this is the least). On a
/// volume smaller than that, the volume is the limit.
pub const MAX_FILE_SIZE: usize = TIMED_BLOCKS * INDEX_BLOCKS * BLOCK_SIZE;

/// One block, as it sits on disk.
pub type Block = [u8; BLOCK_SIZE];

/// A zeroed block. A function rather than a constant so every caller
/// gets its own fresh 4 KB, never a shared one.
pub fn empty_block() -> Block {
    [0u8; BLOCK_SIZE]
}

/// Reads the little-endian u32 at byte offset `at`.
///
/// `bytes[at..at + 4]` is a slice - a view into the buffer, not a copy.
/// `try_into()` turns it into a fixed `[u8; 4]`, which can only fail if
/// the slice is not exactly 4 long; it always is, so `expect` documents
/// that rather than handling a case that cannot happen.
pub fn get_u32(bytes: &[u8], at: usize) -> u32 {
    let field: [u8; 4] = bytes[at..at + 4].try_into().expect("a 4-byte slice");
    u32::from_le_bytes(field)
}

/// Writes `value` as a little-endian u32 at byte offset `at`.
///
/// `&mut [u8]` is a mutable borrow: this function may change the buffer
/// but does not own it, and while it runs nothing else can touch it.
pub fn put_u32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

// ---- the superblock -------------------------------------------------

/// Size of the superblock on disk. It must stay inside one 512-byte
/// sector - that is what makes a commit atomic (see `tfs.h`).
pub const SUPER_SIZE: usize = 36;
const CHECKSUM_AT: usize = 32;

/// The root of the whole volume. Two copies live in blocks 0 and 1;
/// the valid one with the higher generation is the live one.
///
/// `derive` asks the compiler to write some code for us:
///   Debug        - `{:?}` printing, for tests and error messages
///   Clone, Copy  - it is plain data, so copying it is cheap and implicit
///   PartialEq, Eq - `==`, so tests can compare whole superblocks
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Superblock {
    pub magic: u32,
    pub version: u32,
    pub block_size: u32,
    pub total_blocks: u64,
    pub generation: u64,
    pub root_dir: u64,
    /// The two words after the root (bytes 24 and 28), covered by the
    /// checksum - so each is kept exactly as read, or a volume with
    /// anything here would fail to verify. The first is the free map's
    /// index from version 7 (`free_map`), the second the features word
    /// from version 17 (`features`); unused before.
    pub map_word: u64,
    pub features_word: u32,
    pub checksum: u32,
    /// Version 8: the CRC32 of the root's first block and of the free
    /// map's index (their pointers' checks), after the old 36 bytes with
    /// the numbers again as u64 and a CRC32 over all of it
    /// (SUPER8_SIZE). 0 below version 8.
    pub root_check: u32,
    pub map_check: u32,
    /// Version 20 (volid-1): the volume's id, if its features say it has
    /// one; all zeros if not.
    pub volume_id: [u8; VOLUME_ID_SIZE],
    /// Version 22 (j115-3): the commit's record (`CommitRecord`), as a
    /// pointer, if its features say it has one (`FEATURE_RECORD`); 0, 0
    /// if not.
    pub record: (u64, u32),
}

/// A version-8 superblock's bytes: the old 36, then the root and the
/// map as pointers, the block count (u64), and the CRC32 of the 68
/// before it. Still inside one 512-byte sector.
pub const SUPER8_SIZE: usize = SUPER_SIZE + 2 * POINTER + 8 + 4;
/// Where a version-20 superblock keeps its volume id (FEATURE_VOLUME_ID):
/// right after version 8's extension, at byte 72, 16 bytes; then a CRC32
/// of the 88 bytes before it, at 88. 92 bytes in all, inside one sector.
pub const VOLUME_ID_AT: usize = SUPER8_SIZE;
pub const VOLUME_ID_SIZE: usize = 16;
pub const SUPER20_SIZE: usize = VOLUME_ID_AT + VOLUME_ID_SIZE + 4;
/// Where a version-22 superblock keeps its commit's record (j115-3): a
/// pointer (12 bytes) after where an encrypted volume keeps its crypto
/// header (92..488, `seal.rs`; such a volume keeps no records, but the
/// two never share a byte), then a CRC32 of the generation and the
/// pointer (`record_crc`) - all in the first sector, which a disk
/// writes whole or not at all. A plain volume leaves 92..488 zero.
pub const RECORD_AT: usize = 488;
pub const SUPER22_SIZE: usize = RECORD_AT + POINTER + 4;
/// Where a version-26 superblock keeps its generation's high 32 bits
/// (the low ones are the u32 at 16): after version 22's record, at 504;
/// then at 508 a CRC32 of the two words (`generation_crc`), as
/// `record_crc` checks the record's pointer - all inside the first
/// sector, which a disk writes whole or not at all. An encrypted
/// volume's crypto header (92..488) never shares a byte with them, and
/// no such volume is of version 26.
pub const GENERATION_HIGH_AT: usize = SUPER22_SIZE;
pub const SUPER26_SIZE: usize = GENERATION_HIGH_AT + 4 + 4;
const _: () = assert!(SUPER26_SIZE <= 512);

/// The CRC32 a version-26 slot keeps after its generation's high word:
/// of the generation's low word (bytes 16..20) and its high one.
pub(crate) fn generation_crc(block: &[u8]) -> u32 {
    let mut bytes = [0u8; 8];
    bytes[..4].copy_from_slice(&block[16..20]);
    bytes[4..].copy_from_slice(&block[GENERATION_HIGH_AT..GENERATION_HIGH_AT + 4]);
    block_check(&bytes)
}

/// The CRC32 a version-22 slot keeps after its record's pointer: of the
/// slot's generation (bytes 16..20) and the pointer.
fn record_crc(block: &[u8]) -> u32 {
    let mut bytes = [0u8; 4 + POINTER];
    bytes[..4].copy_from_slice(&block[16..20]);
    bytes[4..].copy_from_slice(&block[RECORD_AT..RECORD_AT + POINTER]);
    block_check(&bytes)
}

/// What a commit wrote (version 22, j115-3): every block of the tree and
/// the free map that the commit wrote and its map still uses, each with
/// the CRC32 of what was written there. Its superblock points to it, so
/// the superblock can go to the disk together with the tree instead of
/// after a flush: a slot is mounted only if every block listed holds
/// what the record says, and otherwise the other slot is - whose tree no
/// commit since has overwritten.
///
/// ```text
///  TFCR: [ magic ][ generation u32 ][ count ][ (block u32, check) x count ... ][ CRC32 of all before, at 4092 ]
///  TFC2: [ magic ][ generation u64 ][ count ][ (block u64, check) x count ... ][ CRC32 of all before, at 4092 ]
/// ```
///
/// A record whose blocks are all below 2^32 is a TFCR, as before version
/// 26; one that lists a block past u32 (version 26) a TFC2, which holds
/// RECORD_MAX2 of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitRecord {
    /// The superblock's generation it was written for: a TFCR keeps its
    /// low 32 bits only (`is_for`).
    pub generation: u64,
    pub blocks: Vec<(u64, u32)>,
}

/// "TFCR".
pub const RECORD_MAGIC: u32 = 0x5243_4654;
/// The most blocks one record lists: a commit that wrote more puts its
/// superblock after a flush, as before version 22, with an empty record.
pub const RECORD_MAX: usize = (BLOCK_SIZE - 16) / 8;
/// "TFC2" (version 26): a record of 64-bit block numbers.
pub const RECORD_MAGIC2: u32 = 0x3243_4654;
/// Where a TFC2's entries start: after its magic, generation (u64) and
/// count.
const RECORD2_HEADER: usize = 16;
/// The most blocks a TFC2 lists: 12 bytes each, before its CRC32.
pub const RECORD_MAX2: usize = (BLOCK_SIZE - 4 - RECORD2_HEADER) / 12;
const _: () = assert!(RECORD_MAX2 == 339);

impl CommitRecord {
    /// Whether `blocks` fit one record: TFCR's RECORD_MAX of them, or
    /// TFC2's RECORD_MAX2 if one is past u32.
    pub fn fits(blocks: &[(u64, u32)]) -> bool {
        blocks.len() <= if blocks.iter().any(|&(number, _)| wide(number)) { RECORD_MAX2 } else { RECORD_MAX }
    }

    /// Whether the record was written for the superblock of `generation`:
    /// a TFC2 says it whole; a TFCR its low 32 bits, compared with that
    /// generation's (version 26: a record is believed only through the
    /// pointer whose CRC32 names it, so this is a cross-check, not what
    /// binds the two).
    pub fn is_for(&self, generation: u64) -> bool {
        self.generation == generation || (self.generation <= u64::from(u32::MAX) && self.generation == generation & u64::from(u32::MAX) && !self.is_wide())
    }

    /// Whether it is written as a TFC2: it lists a block past u32.
    fn is_wide(&self) -> bool {
        self.blocks.iter().any(|&(number, _)| wide(number))
    }

    /// The record as a block: a TFC2 if it lists a block past u32, else a
    /// TFCR. A TFCR keeps the generation's low 32 bits (version 26's
    /// generation may be past u32; below 26 none is).
    pub fn to_block(&self) -> Block {
        assert!(Self::fits(&self.blocks), "a record of more blocks than its layout holds");
        let mut block = empty_block();
        if self.is_wide() {
            put_u32(&mut block, 0, RECORD_MAGIC2);
            put_u64(&mut block, 4, self.generation);
            put_u32(&mut block, 12, self.blocks.len() as u32);
            for (n, &(number, check)) in self.blocks.iter().enumerate() {
                put_pointer(&mut block, RECORD2_HEADER + 12 * n, number, check);
            }
        } else {
            put_u32(&mut block, 0, RECORD_MAGIC);
            put_u32(&mut block, 4, self.generation as u32);
            put_u32(&mut block, 8, self.blocks.len() as u32);
            for (n, &(number, check)) in self.blocks.iter().enumerate() {
                put_u32(&mut block, 12 + 8 * n, fit32(to_disk(number)));
                put_u32(&mut block, 16 + 8 * n, check);
            }
        }
        let check = block_check(&block[..BLOCK_SIZE - 4]);
        put_u32(&mut block, BLOCK_SIZE - 4, check);
        block
    }

    /// The record a block of a volume of `version` holds, if it is a
    /// whole one: a TFCR, or from version 26 a TFC2. A TFCR's generation
    /// is its u32 (see `is_for`).
    pub fn parse(block: &Block, version: u32) -> Option<CommitRecord> {
        if get_u32(block, BLOCK_SIZE - 4) != block_check(&block[..BLOCK_SIZE - 4]) {
            return None;
        }
        match get_u32(block, 0) {
            RECORD_MAGIC => {
                let count = get_u32(block, 8) as usize;
                if count > RECORD_MAX {
                    return None;
                }
                let blocks = (0..count).map(|n| (from_disk(u64::from(get_u32(block, 12 + 8 * n))), get_u32(block, 16 + 8 * n))).collect();
                Some(CommitRecord { generation: u64::from(get_u32(block, 4)), blocks })
            }
            RECORD_MAGIC2 if version >= VERSION_BIG => {
                let count = get_u32(block, 12) as usize;
                if count > RECORD_MAX2 {
                    return None;
                }
                let blocks: Vec<(u64, u32)> = (0..count).map(|n| get_pointer(block, RECORD2_HEADER + 12 * n, version)).collect::<Option<_>>()?;
                // One form: a TFC2 lists a block past u32 (else it is
                // written as a TFCR), so `is_for` knows it by its blocks.
                if !blocks.iter().any(|&(number, _)| wide(number)) {
                    return None;
                }
                Some(CommitRecord { generation: get_u64(block, 4), blocks })
            }
            _ => None,
        }
    }
}

impl Superblock {
    /// A new superblock, already sealed with its checksum.
    pub fn new(total_blocks: u64, generation: u64, root_dir: u64) -> Superblock {
        Superblock {
            magic: MAGIC,
            version: VERSION,
            block_size: BLOCK_SIZE as u32,
            total_blocks, // shorthand for `total_blocks: total_blocks`
            generation,
            root_dir,
            map_word: 0,
            features_word: 0,
            root_check: 0,
            map_check: 0,
            checksum: 0,
            volume_id: [0; VOLUME_ID_SIZE],
            record: (0, 0),
        }
        .sealed()
    }

    /// The same superblock with its checksum recomputed. Takes `self` by
    /// value and returns a new one: the type is `Copy`, so this is cheap,
    /// and it reads naturally at the end of a chain of changes.
    pub fn sealed(mut self) -> Superblock {
        self.checksum = self.compute_checksum();
        self
    }

    /// Decodes a superblock from the start of a block.
    ///
    /// Panics if `bytes` is shorter than `SUPER_SIZE`. Callers always
    /// pass a whole block, so a short slice is a bug in the caller, and
    /// a panic is the right response to a bug.
    ///
    /// From version 26 the block count, the root and the free map are
    /// the u64s of version 8's extension, and the generation's high word
    /// is at GENERATION_HIGH_AT; the u32 words keep only their low
    /// halves. Below 26 the u32 words are the numbers, and whatever is at
    /// 504 is no part of the slot.
    pub fn parse(bytes: &[u8]) -> Superblock {
        let version = get_u32(bytes, 4);
        let (root_check, map_check) = if version >= VERSION_CHECKSUMS && bytes.len() >= SUPER8_SIZE {
            (get_u32(bytes, SUPER_SIZE + 8), get_u32(bytes, SUPER_SIZE + POINTER + 8))
        } else {
            (0, 0)
        };
        let big = version >= VERSION_BIG && bytes.len() >= SUPER26_SIZE;
        let (total_blocks, generation, root_dir, map_word) = if big {
            (
                get_u64(bytes, SUPER_SIZE + 2 * POINTER),
                u64::from(get_u32(bytes, 16)) | u64::from(get_u32(bytes, GENERATION_HIGH_AT)) << 32,
                from_disk(get_u64(bytes, SUPER_SIZE)),
                from_disk(get_u64(bytes, SUPER_SIZE + POINTER)),
            )
        } else {
            (u64::from(get_u32(bytes, 12)), u64::from(get_u32(bytes, 16)), from_disk(u64::from(get_u32(bytes, 20))), from_disk(u64::from(get_u32(bytes, 24))))
        };
        Superblock {
            magic: get_u32(bytes, 0),
            version,
            block_size: get_u32(bytes, 8),
            total_blocks,
            generation,
            root_dir,
            map_word,
            features_word: get_u32(bytes, 28),
            checksum: get_u32(bytes, CHECKSUM_AT),
            root_check,
            map_check,
            volume_id: match bytes.get(VOLUME_ID_AT..VOLUME_ID_AT + VOLUME_ID_SIZE) {
                Some(id) if version >= VERSION_VOLUME_ID && get_u32(bytes, 28) & FEATURE_VOLUME_ID != 0 => id.try_into().expect("16 bytes"),
                _ => [0; VOLUME_ID_SIZE],
            },
            record: match bytes.len() >= SUPER22_SIZE && version >= VERSION_RECORD && get_u32(bytes, 28) & FEATURE_RECORD != 0 {
                true => get_pointer(bytes, RECORD_AT, version).unwrap_or((0, 0)),
                false => (0, 0),
            },
        }
    }

    /// The commit's record (version 22), if it has one: its pointer.
    pub fn record(&self) -> Option<(u64, u32)> {
        (self.features() & FEATURE_RECORD != 0).then_some(self.record)
    }

    /// The volume's id (version 20), if it has one.
    pub fn volume_id(&self) -> Option<[u8; VOLUME_ID_SIZE]> {
        (self.features() & FEATURE_VOLUME_ID != 0).then_some(self.volume_id)
    }

    /// Version 8's 36 bytes more (see SUPER8_SIZE): the numbers whole,
    /// as u64s - from version 26 the only place they are whole.
    fn extension(&self) -> [u8; SUPER8_SIZE] {
        let mut bytes = [0u8; SUPER8_SIZE];
        bytes[..SUPER_SIZE].copy_from_slice(&self.to_bytes());
        put_pointer(&mut bytes, SUPER_SIZE, self.root_dir, self.root_check);
        put_pointer(&mut bytes, SUPER_SIZE + POINTER, self.free_map(), self.map_check);
        put_u64(&mut bytes, SUPER_SIZE + 2 * POINTER, self.total_blocks);
        let check = block_check(&bytes[..SUPER8_SIZE - 4]);
        put_u32(&mut bytes, SUPER8_SIZE - 4, check);
        bytes
    }

    /// Whether a version-8 block's extension agrees with the old 36
    /// bytes and with its own CRC32: each u64 equal to its u32 word, or
    /// from version 26 (`big`) its low half equal to it - the old
    /// checksum still covers something of each number.
    fn extension_holds(block: &[u8], big: bool) -> bool {
        let agrees = |wide: u64, word: u32| if big { wide as u32 == word } else { wide == u64::from(word) };
        block.len() >= SUPER8_SIZE
            && get_u32(block, SUPER8_SIZE - 4) == block_check(&block[..SUPER8_SIZE - 4])
            && agrees(get_u64(block, SUPER_SIZE), get_u32(block, 20))
            && agrees(get_u64(block, SUPER_SIZE + POINTER), get_u32(block, 24))
            && agrees(get_u64(block, SUPER_SIZE + 2 * POINTER), get_u32(block, 12))
    }

    /// The checks a slot's block passes before it is trusted: the old
    /// ones (`is_valid`), version 8's extension, and version 26's
    /// generation word with its CRC32.
    pub fn block_is_valid(block: &[u8]) -> bool {
        let sb = Superblock::parse(block);
        let big = sb.version >= VERSION_BIG;
        sb.is_valid()
            && (sb.version < VERSION_CHECKSUMS || Self::extension_holds(block, big))
            && (!big || (block.len() >= SUPER26_SIZE && get_u32(block, GENERATION_HIGH_AT + 4) == generation_crc(block)))
            && (sb.volume_id().is_none()
                || (block.len() >= SUPER20_SIZE && get_u32(block, VOLUME_ID_AT + VOLUME_ID_SIZE) == block_check(&block[..VOLUME_ID_AT + VOLUME_ID_SIZE])))
            // The record's pointer, checked on its own, and never block
            // 0: a slot whose pointer is not what was written is not
            // trusted (the record itself is checked at mount).
            && (sb.record().is_none()
                || (block.len() >= SUPER22_SIZE
                    && get_u64(block, RECORD_AT) != 0
                    && get_pointer(block, RECORD_AT, sb.version).is_some()
                    && get_u32(block, RECORD_AT + POINTER) == record_crc(block)))
    }

    /// Encodes the superblock's old 36 bytes exactly as they go on disk.
    /// From version 26 the u32 words hold the low halves of the numbers
    /// (the extension and GENERATION_HIGH_AT hold them whole); below,
    /// the numbers themselves, which fit.
    pub fn to_bytes(&self) -> [u8; SUPER_SIZE] {
        let mut bytes = [0u8; SUPER_SIZE];
        // (Cut to their low halves on purpose, at version 26 only.)
        let word = |number: u64| if self.version >= VERSION_BIG { number as u32 } else { fit32(number) };
        put_u32(&mut bytes, 0, self.magic);
        put_u32(&mut bytes, 4, self.version);
        put_u32(&mut bytes, 8, self.block_size);
        put_u32(&mut bytes, 12, word(self.total_blocks));
        put_u32(&mut bytes, 16, word(self.generation));
        put_u32(&mut bytes, 20, word(to_disk(self.root_dir)));
        put_u32(&mut bytes, 24, word(to_disk(self.map_word)));
        put_u32(&mut bytes, 28, self.features_word);
        put_u32(&mut bytes, CHECKSUM_AT, self.checksum);
        bytes
    }

    /// A whole block holding this superblock, the rest zero.
    pub fn to_block(&self) -> Block {
        let mut block = empty_block();
        if self.version >= VERSION_CHECKSUMS {
            block[..SUPER8_SIZE].copy_from_slice(&self.extension());
            // The volume id (version 20), checked on its own: a slot whose
            // id is not what was written is not trusted.
            if let Some(id) = self.volume_id() {
                block[VOLUME_ID_AT..VOLUME_ID_AT + VOLUME_ID_SIZE].copy_from_slice(&id);
                let check = block_check(&block[..VOLUME_ID_AT + VOLUME_ID_SIZE]);
                put_u32(&mut block, VOLUME_ID_AT + VOLUME_ID_SIZE, check);
            }
            // The record (version 22), after where an encrypted volume's
            // device puts its header.
            if let Some((number, check)) = self.record() {
                put_pointer(&mut block, RECORD_AT, number, check);
                let crc = record_crc(&block);
                put_u32(&mut block, RECORD_AT + POINTER, crc);
            }
            // The generation's high word (version 26), checked with its
            // low one: a slot whose generation is not what was written is
            // not trusted.
            if self.version >= VERSION_BIG {
                put_u32(&mut block, GENERATION_HIGH_AT, (self.generation >> 32) as u32);
                let crc = generation_crc(&block);
                put_u32(&mut block, GENERATION_HIGH_AT + 4, crc);
            }
        } else {
            block[..SUPER_SIZE].copy_from_slice(&self.to_bytes());
        }
        block
    }

    /// The same checksum as `TfsChecksum` in tfscore.c: add each byte,
    /// then rotate left by one, skipping the checksum field itself.
    ///
    /// In C, `unsigned` arithmetic silently wraps on overflow. In Rust,
    /// `+` on a u32 that overflows is treated as a bug and panics in
    /// debug builds. Wrapping is what we want here, so we have to say so
    /// with `wrapping_add` - the intent is visible in the code.
    pub fn compute_checksum(&self) -> u32 {
        let bytes = self.to_bytes();
        let mut sum: u32 = 0;

        for (i, &byte) in bytes.iter().enumerate() {
            if (CHECKSUM_AT..CHECKSUM_AT + 4).contains(&i) {
                continue;
            }
            sum = sum.wrapping_add(u32::from(byte));
            sum = sum.rotate_left(1);
        }
        sum
    }

    /// Where the free map's index is (version 7), or 0: none.
    pub fn free_map(&self) -> u64 {
        if self.version >= VERSION_FREE_MAP {
            self.map_word
        } else {
            0
        }
    }

    /// The features word (version 17): the second reserved word, which
    /// older versions do not read. 0 below 17.
    pub fn features(&self) -> u32 {
        if self.version >= VERSION_LIMITS { self.features_word } else { 0 }
    }

    /// Whether every metadata block has its copy: on every volume of
    /// version 16, and on one of 17 or later that says so.
    pub fn copies(&self) -> bool {
        self.version == VERSION_COPIES || self.features() & FEATURE_COPIES != 0
    }

    /// The same checks `TfsMount` applies before trusting a slot. From
    /// version 26 the block count (the extension's) may be up to
    /// MAX_BLOCKS26: the slot is the volume's, whatever this code then
    /// mounts (`max_blocks`), so that the newest one is always the one
    /// chosen. Version 26 is never encrypted: the MAC covers bytes 0..456
    /// only, so the generation's high word would not be authenticated.
    pub fn is_valid(&self) -> bool {
        let most = if self.version >= VERSION_BIG { MAX_BLOCKS26 } else { max_blocks(self.version) };
        self.magic == MAGIC
            && (VERSION..=VERSION_NEWEST).contains(&self.version)
            && self.block_size == BLOCK_SIZE as u32
            && self.total_blocks != 0
            && self.total_blocks <= most
            && self.features() & !features_of(self.version) == 0
            && (self.version < VERSION_BIG || self.features() & FEATURE_ENCRYPTED == 0)
            // Every seal is bound to the volume id (K184).
            && (self.features() & FEATURE_ENCRYPTED == 0 || self.features() & FEATURE_VOLUME_ID != 0)
            // User slots (K109) open an encrypted volume's key: on a
            // plain one they would mean nothing, so the pair is damage.
            && (self.features() & FEATURE_USER_SLOTS == 0 || self.features() & FEATURE_ENCRYPTED != 0)
            // So do user keys (K184): seals are what carry them.
            && (self.features() & FEATURE_USER_KEYS == 0 || self.features() & FEATURE_ENCRYPTED != 0)
            // A pool (fs-pool-1) is named by its volume id, and keeps no
            // records, no copies and no seals (taajfs-pools.md part 2).
            && (self.features() & FEATURE_POOL == 0 || self.features() & (FEATURE_VOLUME_ID | FEATURE_RECORD | FEATURE_COPIES | FEATURE_ENCRYPTED) == FEATURE_VOLUME_ID)
            && self.checksum == self.compute_checksum()
    }
}

// ---- the free map (version 7) ---------------------------------------

/// The free map's index block starts with this: "JAFM".
///
/// ```text
///  index:  [ "JAFM" ][ chunks ][ newest time (u64) ][ 32 chunk numbers ][ bits of blocks 0.. ]
///  chunk:  [ bits of the next MAP_BITS blocks                                              ]
///  bits:   bit n % 8 of byte n / 8, 1 if block n is in use
/// ```
///
/// The first INLINE_BITS blocks' bits are in the index itself - a whole
/// volume of up to about 123 MiB - and each chunk after it covers
/// MAP_BITS more: at most 32 of them reach TaajFS's largest volume. The
/// map is written copy-on-write like everything else: every commit
/// writes a new index (the changes nearly always fall in its bits, as
/// blocks are given out lowest first), and to new blocks the chunks
/// that changed; the rest are shared with the map before. So a commit
/// on a small volume writes one block more than before version 7, not
/// two. The map counts its own blocks as in use. The newest time any
/// inode holds is kept there too: mounting learnt it from the walk,
/// which the map replaces.
pub const MAP_MAGIC: u32 = 0x4D46_414A;
/// The most chunks after the index's own bits.
pub const MAP_CHUNKS_MAX: usize = 32;
/// Bytes before the index's bits: magic, chunks, time, chunk numbers.
pub const MAP_HEADER: usize = 16 + 4 * MAP_CHUNKS_MAX;
/// Blocks whose bits are in the index itself.
pub const INLINE_BITS: usize = (BLOCK_SIZE - MAP_HEADER) * 8;
/// Blocks one chunk after the index covers.
pub const MAP_BITS: usize = BLOCK_SIZE * 8;

/// How many chunks after the index a volume of `total_blocks` has.
pub const fn map_chunks(total_blocks: u64) -> usize {
    chunk_count(total_blocks.saturating_sub(INLINE_BITS as u64).div_ceil(MAP_BITS as u64))
}

// The largest volume's map fits the index's chunk numbers.
const _: () = assert!(map_chunks(MAX_BLOCKS) <= MAP_CHUNKS_MAX);

/// The first block chunk `chunk` covers (0 is the index's own bits),
/// and how many it covers.
pub fn map_range(chunk: u64) -> (u64, u64) {
    let (inline, bits) = (INLINE_BITS as u64, MAP_BITS as u64);
    match chunk {
        0 => (0, inline),
        _ => ((chunk - 1).saturating_mul(bits).saturating_add(inline), bits),
    }
}

// ---- hashed directories (version 7) ---------------------------------

/// A hashed directory's first block starts with this: "JAFH" (a plain
/// directory block starts with MAGIC, "JAFS").
///
/// ```text
///  index:   [ "JAFH" ][ buckets ][ 0 ][ 0 ][ bucket 0's first block ][ bucket 1's ] ...
///  bucket:  a chain of ordinary directory blocks (`DirBlock`), or 0 if
///           no name falls in it
/// ```
///
/// A name is in bucket `name_hash(name) % buckets`: a lookup reads the
/// index and that bucket, and a change writes a new copy of the bucket
/// and of the index, not of the whole directory (J72).
///
/// How many buckets follows the directory's size: as few as keep every
/// bucket to one block - from HASH_BUCKETS_MIN, doubled (each name moved
/// once) whenever a bucket would need a second, up to HASH_BUCKETS_MAX,
/// past which buckets grow chains. So buckets stay between a quarter and
/// a half full: listing reads about twice the blocks a chain would, not
/// a fixed 256 mostly empty ones (which the 1 MiB cache could not hold
/// for a directory of 2000 names, and listing it took a second).
pub const HASH_MAGIC: u32 = 0x4846_414A;
/// The fewest and the most buckets: powers of two.
pub const HASH_BUCKETS_MIN: usize = 16;
pub const HASH_BUCKETS_MAX: usize = 512;
/// Bytes before the bucket numbers.
pub const HASH_HEADER: usize = 16;
/// A directory is hashed once it would need more blocks than this as a
/// plain chain, on a volume of version 7: smaller ones are read whole in
/// a block or four, faster than through an index.
pub const HASH_FROM_BLOCKS: usize = 4;

/// The bucket hash of a name: FNV-1a, 32 bits, over its bytes. Fixed:
/// it decides where names are on the disk.
pub fn name_hash(name: &[u8]) -> u32 {
    let mut hash: u32 = 0x811C_9DC5;
    for &byte in name {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// Which of `buckets` buckets (a power of two) `name` is in.
pub fn bucket_of(name: &[u8], buckets: usize) -> usize {
    name_hash(name) as usize & (buckets - 1)
}

/// Whether `buckets` is a count a hashed directory may have.
pub fn valid_buckets(buckets: usize) -> bool {
    buckets.is_power_of_two() && (HASH_BUCKETS_MIN..=HASH_BUCKETS_MAX).contains(&buckets)
}

const _: () = assert!(HASH_HEADER + 4 * HASH_BUCKETS_MAX <= BLOCK_SIZE);

// ---- directory entries and blocks -----------------------------------

/// One name in a directory. On disk, a slot of 40 bytes: 28 bytes of
/// name, then inode, size, type. A name of 28 bytes or more (version 5)
/// goes on in a second slot right after: 36 more bytes of the name, NUL
/// padded, and the type TYPE_MORE.
///
/// ```text
///  slot:   [ name 0..28            ][ inode ][ size ][ type 1|2 ]
///  second: [ name 28..64                              ][ type 3  ]
/// ```
///
/// A version-8 slot is 64 bytes: 40 of name, then the inode's pointer,
/// the size, the type. A name of 40 bytes or more goes on in the slots
/// after it, each 60 bytes of name and TYPE_MORE: one of them up to 64
/// bytes (version 8, which wrote 24 there), up to four of them, 255
/// bytes, from version 17.
///
/// ```text
///  slot8:  [ name 0..40      ][ inode, check ][ size ][ type ]
///  more:   [ name 40..100                         ][ type 3 ]   (up to four)
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DirEntry {
    /// NUL-padded. Not a `String`: on disk it is just bytes, and
    /// keeping it as bytes means a name round-trips exactly, even one
    /// that is not valid UTF-8.
    pub name: [u8; LONG_NAME_MAX],
    /// Block holding this file's inode. 0 marks an unused slot.
    pub inode: u64,
    /// The CRC32 of that block, from a version-8 slot; 0 from an older
    /// one (nothing to check against).
    pub check: u32,
    pub size: u64,
    /// `type` is a reserved word in Rust, so the field is `kind`.
    pub kind: u32,
}

impl DirEntry {
    /// A new entry. The caller has already checked that `name` fits
    /// (`Volume` does, in `check_name`), so a too-long name here is a
    /// bug and is cut rather than overrunning anything.
    pub fn new(name: &str, inode: u64, size: u64, kind: u32) -> DirEntry {
        let mut field = [0u8; LONG_NAME_MAX];
        let bytes = name.as_bytes();
        let len = bytes.len().min(LONG_NAME_MAX);
        field[..len].copy_from_slice(&bytes[..len]);
        DirEntry {
            name: field,
            inode,
            check: 0,
            size,
            kind,
        }
    }

    /// The same entry, with its inode's check (version 8).
    pub fn checked(self, check: u32) -> DirEntry {
        DirEntry { check, ..self }
    }

    /// An unused slot's entry: all zeros.
    pub const UNUSED: DirEntry = DirEntry { name: [0; LONG_NAME_MAX], inode: 0, check: 0, size: 0, kind: 0 };

    /// A version-8 slot's entry (see DIR8_ENTRY_SIZE), of a volume of
    /// `version`; the bytes of the slots after it are added by
    /// `DirBlock`.
    pub fn parse8(bytes: &[u8], version: u32) -> DirEntry {
        let mut entry = DirEntry::UNUSED;
        entry.fill8(bytes, version);
        entry
    }

    /// The same, into an entry of `UNUSED`'s zeros where it is kept
    /// (j115-8: a block's entries, parsed aside, were copied in one by
    /// one, 280 bytes each).
    fn fill8(&mut self, bytes: &[u8], version: u32) {
        self.name[..NAME8].copy_from_slice(&bytes[..NAME8]);
        (self.inode, self.check) = get_pointer(bytes, NAME8, version).unwrap_or((0, 0));
        self.size = get_u64(bytes, NAME8 + POINTER);
        self.kind = get_u32(bytes, DIR8_ENTRY_SIZE - 4);
    }

    /// Writes the entry's version-8 slots: `bytes` is room for
    /// `slots8()` of them.
    pub fn write8(&self, bytes: &mut [u8]) {
        bytes[..NAME8].copy_from_slice(&self.name[..NAME8]);
        put_pointer(bytes, NAME8, self.inode, self.check);
        put_u64(bytes, NAME8 + POINTER, self.size);
        put_u32(bytes, DIR8_ENTRY_SIZE - 4, self.kind);
        for slot in 1..self.slots8() {
            let more = &mut bytes[slot * DIR8_ENTRY_SIZE..(slot + 1) * DIR8_ENTRY_SIZE];
            let from = NAME8 + (slot - 1) * MORE_NAME8;
            let to = (from + MORE_NAME8).min(LONG_NAME_MAX);
            more[..MORE_NAME8].fill(0);
            more[..to - from].copy_from_slice(&self.name[from..to]);
            put_u32(more, DIR8_ENTRY_SIZE - 4, TYPE_MORE);
        }
    }

    /// How many version-8 slots it takes: 1 for a name shorter than 40
    /// bytes (a NUL after it in the slot); else 1 and a slot for each 60
    /// bytes after the 40 - at least one, which for a name of 40 holds
    /// only its end.
    pub fn slots8(&self) -> usize {
        match self.name_bytes().len() {
            short if short < NAME8 => 1,
            long => 1 + (long - NAME8).div_ceil(MORE_NAME8).max(1),
        }
    }

    /// One slot's entry; a second slot's bytes are added by `DirBlock`.
    pub fn parse(bytes: &[u8]) -> DirEntry {
        let mut name = [0u8; LONG_NAME_MAX];
        name[..NAME_MAX].copy_from_slice(&bytes[..NAME_MAX]);
        DirEntry {
            name,
            inode: u64::from(get_u32(bytes, 28)),
            check: 0,
            size: u64::from(get_u32(bytes, 32)),
            kind: get_u32(bytes, 36),
        }
    }

    /// Writes the entry's slots: `bytes` is room for `slots()` of them.
    pub fn write_to(&self, bytes: &mut [u8]) {
        bytes[..NAME_MAX].copy_from_slice(&self.name[..NAME_MAX]);
        put_u32(bytes, 28, fit32(self.inode));
        put_u32(bytes, 32, self.size as u32);
        put_u32(bytes, 36, self.kind);
        if self.slots() == 2 {
            let more = &mut bytes[DIR_ENTRY_SIZE..2 * DIR_ENTRY_SIZE];
            more[..MORE_NAME].copy_from_slice(&self.name[NAME_MAX..OLD_LONG_NAME_MAX]);
            put_u32(more, MORE_NAME, TYPE_MORE);
        }
    }

    /// How many slots it takes on disk: 2 for a name that does not fit
    /// the first slot with a NUL after it.
    pub fn slots(&self) -> usize {
        if self.name_bytes().len() >= NAME_MAX { 2 } else { 1 }
    }

    /// The name up to its first NUL, as raw bytes.
    pub fn name_bytes(&self) -> &[u8] {
        let end = self.name.iter().position(|&b| b == 0).unwrap_or(LONG_NAME_MAX);
        &self.name[..end]
    }

    /// The name for display. Invalid UTF-8 shows as U+FFFD rather than
    /// failing - a dump must never refuse to print what is on disk.
    pub fn name_lossy(&self) -> String {
        String::from_utf8_lossy(self.name_bytes()).into_owned()
    }

    /// Whether this entry is called `name`. Equivalent to `NameEqual`.
    pub fn is_named(&self, name: &str) -> bool {
        self.name_bytes() == name.as_bytes()
    }
}

/// One block of a directory. A directory is a chain of these, linked
/// through `next`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirBlock {
    pub magic: u32,
    /// The count of slots, as stored. Kept separately from
    /// `entries.len()` so a dump can report a corrupt count instead of
    /// hiding it.
    pub count: u32,
    /// 0 = this is the last block of the directory.
    pub next: u64,
    /// Version 8: the next block's CRC32, and - the first block's only -
    /// the directory's metadata and the time it last changed.
    pub next_check: u32,
    /// (Version 23: and its attribute block, with the metadata.)
    pub meta: Option<DirMeta>,
    /// The entries in the first `min(count, DIR_ENTRIES)` slots - a
    /// long name's two slots one entry - including unused ones (inode
    /// 0), which callers skip.
    pub entries: Vec<DirEntry>,
}

impl DirBlock {
    pub fn new(entries: Vec<DirEntry>, next: u64) -> DirBlock {
        DirBlock {
            magic: MAGIC,
            count: entries.iter().map(DirEntry::slots).sum::<usize>() as u32,
            next,
            next_check: 0,
            meta: None,
            entries,
        }
    }

    /// A version-8 block: the next one's check too, and - for a first
    /// block - the directory's metadata.
    pub fn new8(entries: Vec<DirEntry>, next: u64, next_check: u32, meta: Option<DirMeta>) -> DirBlock {
        DirBlock {
            magic: MAGIC_DIR8,
            count: entries.iter().map(DirEntry::slots8).sum::<usize>() as u32,
            next,
            next_check,
            meta,
            entries,
        }
    }

    /// How many slots a block of this layout has.
    pub fn capacity(magic: u32) -> usize {
        match magic {
            MAGIC_DIR8 => DIR8_ENTRIES,
            MAGIC_DIR9 => DIR9_ENTRIES,
            _ => DIR_ENTRIES,
        }
    }

    /// How many slots a version-8 block holds whose metadata is `meta`:
    /// 62 for a first block whose attribute block is past u32 (JAF9),
    /// else 63.
    pub fn capacity8(meta: Option<&DirMeta>) -> usize {
        if meta.is_some_and(|dir| wide(dir.attributes.0)) { DIR9_ENTRIES } else { DIR8_ENTRIES }
    }

    /// A directory block of a volume of `version`. A JAF9 first block
    /// (version 26) reads as a version-8 one (`MAGIC_DIR8`), its
    /// attribute block in its metadata; on a volume below 26 it is no
    /// directory block (its magic kept, which no reader takes).
    pub fn parse(block: &Block, version: u32) -> DirBlock {
        if is_dir8(get_u32(block, 0), version) {
            return Self::parse8(block, version);
        }
        let count = get_u32(block, 4);
        let usable = (count as usize).min(DIR_ENTRIES);

        let slot = |i: usize| &block[DIR_HEADER + i * DIR_ENTRY_SIZE..DIR_HEADER + (i + 1) * DIR_ENTRY_SIZE];
        let is_more = |i: usize| i < usable && get_u32(slot(i), MORE_NAME) == TYPE_MORE;
        let mut entries = Vec::with_capacity(usable);
        let mut i = 0;
        while i < usable {
            if is_more(i) {
                // A second slot with no first before it: nothing a
                // volume writes, so nothing to trust - an unused slot.
                entries.push(DirEntry::parse(&[0u8; DIR_ENTRY_SIZE]));
                i += 1;
                continue;
            }
            let mut entry = DirEntry::parse(slot(i));
            if is_more(i + 1) {
                entry.name[NAME_MAX..OLD_LONG_NAME_MAX].copy_from_slice(&slot(i + 1)[..MORE_NAME]);
                i += 1;
            }
            entries.push(entry);
            i += 1;
        }

        DirBlock {
            magic: get_u32(block, 0),
            count,
            next: u64::from(get_u32(block, 8)),
            next_check: 0,
            meta: None,
            entries,
        }
    }

    fn parse8(block: &Block, version: u32) -> DirBlock {
        let count = get_u32(block, 4);
        let usable = (count as usize).min(Self::capacity(get_u32(block, 0)));
        let slot = |i: usize| &block[DIR8_HEADER + i * DIR8_ENTRY_SIZE..DIR8_HEADER + (i + 1) * DIR8_ENTRY_SIZE];
        let is_more = |i: usize| i < usable && get_u32(slot(i), DIR8_ENTRY_SIZE - 4) == TYPE_MORE;
        let mut entries = Vec::with_capacity(usable);
        let mut i = 0;
        while i < usable {
            if is_more(i) {
                entries.push(DirEntry::UNUSED);
                i += 1;
                continue;
            }
            // Parsed where it is kept, its name finished there (j115-8:
            // an entry is 280 bytes, and one parsed aside was copied in).
            entries.push(DirEntry::UNUSED);
            let entry = entries.last_mut().expect("the entry just pushed");
            entry.fill8(slot(i), version);
            // The slots after it that go on with its name: each 60 bytes
            // of it (a version-8 one 24, NUL padded), up to 255 bytes.
            let mut more = 0;
            while more + 1 < DIR8_NAME_SLOTS && is_more(i + 1) {
                let from = NAME8 + more * MORE_NAME8;
                let to = (from + MORE_NAME8).min(LONG_NAME_MAX);
                entry.name[from..to].copy_from_slice(&slot(i + 1)[..to - from]);
                more += 1;
                i += 1;
            }
            i += 1;
        }
        // A pointer past what a volume reaches: no next block, and the
        // volume finds the chain cut short.
        let (next, next_check) = get_pointer(block, 8, version).unwrap_or((u64::from(u32::MAX), 0));
        DirBlock { magic: MAGIC_DIR8, count, next, next_check, meta: dir_meta(block, version), entries }
    }

    /// Encodes the block. Panics if there are more entries than fit:
    /// `Volume` splits directories into chunks of `DIR_ENTRIES`, so
    /// overfilling is a bug, not a condition to handle.
    pub fn to_block(&self) -> Block {
        if self.magic == MAGIC_DIR8 {
            return self.to_block8();
        }
        let slots: usize = self.entries.iter().map(DirEntry::slots).sum();
        assert!(slots <= DIR_ENTRIES, "directory block overfilled");

        let mut block = empty_block();
        put_u32(&mut block, 0, self.magic);
        put_u32(&mut block, 4, self.count);
        put_u32(&mut block, 8, fit32(self.next));
        let mut at = DIR_HEADER;
        for entry in &self.entries {
            let length = entry.slots() * DIR_ENTRY_SIZE;
            entry.write_to(&mut block[at..at + length]);
            at += length;
        }
        block
    }

    /// A JAF8 block, or a JAF9 one (version 26) for a first block whose
    /// attribute block is past u32: then 62 slots at most
    /// (`capacity8`).
    fn to_block8(&self) -> Block {
        let slots: usize = self.entries.iter().map(DirEntry::slots8).sum();
        assert!(slots <= Self::capacity8(self.meta.as_ref()), "directory block overfilled");
        let mut block = empty_block();
        put_u32(&mut block, 0, MAGIC_DIR8);
        put_u32(&mut block, 4, slots as u32);
        put_pointer(&mut block, 8, self.next, self.next_check);
        if let Some(meta) = &self.meta {
            put_dir_meta(&mut block, meta);
        }
        let mut at = DIR8_HEADER;
        for entry in &self.entries {
            let length = entry.slots8() * DIR8_ENTRY_SIZE;
            entry.write8(&mut block[at..at + length]);
            at += length;
        }
        block
    }
}

// ---- inodes ---------------------------------------------------------

/// A file: its size, and the blocks holding its data, in order.
///
/// Up to INODE_BLOCKS blocks, the inode names them itself. A bigger
/// file (only on a version-3 volume) is told apart by its block count,
/// which is then more than INODE_BLOCKS: its slots name index blocks
/// instead, each holding the numbers of the next INDEX_BLOCKS of its
/// data blocks, the last one only as many as are left. So a small file
/// is laid out exactly as before, and a big one costs one block in
/// 1025 more.
///
/// A stamped inode (magic MAGIC_STAMPED, version 4) also says when the
/// file last changed: the generation of the commit that made the change
/// live. Generations only grow, on TheTaaJ and in the host's tools
/// alike, so of two files the one with the higher stamp was changed
/// later - which is what `make` asks. Its header is 8 bytes longer, so
/// it names STAMPED_BLOCKS blocks itself, two fewer. An inode written
/// before version 4 keeps its layout and has stamp 0: older than
/// anything changed since.
///
/// A timed inode (magic MAGIC_TIMED, version 6) carries a stamp and,
/// after it, the time of the change: nanoseconds since 1 January 1970,
/// UTC, as the clock of whoever wrote it said - TheTaaJ's or the host
/// tool's. That is what `ls -l` and `stat` show. Order still comes from
/// the stamp; and the volume never writes a time older than one it
/// already holds (see `Volume`), so times order changes too. Its header
/// is 32 bytes: TIMED_BLOCKS slots, four fewer than the oldest layout.
///
/// A version-8 inode (MAGIC_INODE8) is different throughout: its size
/// and block count are u64, it keeps the metadata (`meta`), each of its
/// pointers carries its block's CRC32 (`checks`), and how many levels
/// of index blocks its pointers lead through is said outright
/// (`depth`: 0 data, 1 index blocks, 2 index blocks of index blocks,
/// INDEX8_POINTERS pointers each). A symbolic link's inode holds its
/// target (`target`) where a file's holds pointers. A pointer to block 0
/// (a superblock, never a file's) is a hole: the bytes there are zeros,
/// written nowhere - and an index pointer of 0, every block under it -
/// so a file may be far bigger than the blocks it uses (J75).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inode {
    pub magic: u32,
    pub size: u64,
    pub kind: u32,
    /// The block count as stored, kept for the same reason as
    /// `DirBlock::count`.
    pub block_count: u64,
    /// Only the slots in use: `block_count` data blocks for a small
    /// file, or `block_count.div_ceil(INDEX_BLOCKS)` index blocks for a
    /// big one (`is_big`).
    ///
    /// The C struct always carries all 1020 slots. Keeping just the
    /// used ones means `blocks.len()` *is* the count when writing, so
    /// the two can never disagree - and the slots past the end, which C
    /// could leave holding stale numbers, simply do not exist.
    pub blocks: Vec<u64>,
    /// When it last changed (see above); 0 for an unstamped inode.
    pub stamp: u64,
    /// The time of that change, in nanoseconds since 1970; 0 for an
    /// inode that is not timed.
    pub time: u64,
    /// Version 8: each block's CRC32, beside `blocks`; empty below.
    pub checks: Vec<u32>,
    /// Version 8: the levels of index blocks under the pointers.
    pub depth: u16,
    /// Version 8: who owns it, its mode, when it changed and was read.
    pub meta: Meta,
    /// Version 8: how many names it has - 1, but for a file of version
    /// 9's inode table, which has two or more.
    pub links: u16,
    /// A symbolic link's target (version 8); empty for anything else.
    pub target: Vec<u8>,
    /// Version 10: the file's attribute block and its check; (0, 0)
    /// when it has no attributes.
    pub attributes: (u64, u32),
    /// A file's bytes, kept in the inode (version 19, inline-1): at most
    /// INLINE_MAX of them, and no blocks. None: its bytes are in blocks.
    pub inline: Option<Vec<u8>>,
}

impl Inode {
    /// What the file is charged against its owner's quota (version 18,
    /// J117): its owner, and blocks - its inode, its attribute blocks
    /// (`attribute_blocks`, which the caller read: one, or up to 17 for a
    /// big list of version 24 - counted, or values of 64 KiB on many
    /// small files would be room no quota sees), and its length in
    /// blocks (a hole counted as a block; index blocks, 1 in 341, not) -
    /// and one file. A symbolic link: its inode and attributes.
    ///
    /// An inline file (version 19) uses no data block: its inode alone.
    pub fn charge(&self, attribute_blocks: u64) -> (u32, u64) {
        let data = if self.kind == TYPE_SYMLINK || self.inline.is_some() { 0 } else { self.size.div_ceil(BLOCK_SIZE as u64) };
        let attributes = if self.attributes.0 == 0 { 0 } else { attribute_blocks.max(1) };
        (self.meta.owner, 1 + attributes + data)
    }

    /// An unstamped inode, as before version 4.
    pub fn new(size: u64, kind: u32, blocks: Vec<u64>) -> Inode {
        Inode {
            magic: MAGIC,
            size,
            kind,
            block_count: blocks.len() as u64,
            blocks,
            stamp: 0,
            time: 0,
            checks: Vec::new(),
            depth: 0,
            meta: Meta::new(MODE_FILE),
            links: 1,
            target: Vec::new(),
            attributes: (0, 0),
            inline: None,
        }
    }

    /// A big file's inode: `block_count` data blocks, named by the index
    /// blocks `index`.
    pub fn big(size: u64, kind: u32, block_count: u64, index: Vec<u64>) -> Inode {
        Inode { block_count, blocks: index, ..Inode::new(size, kind, Vec::new()) }
    }

    /// A version-8 inode: `block_count` data blocks under `pointers`
    /// (each with its check), through `depth` levels of index blocks.
    pub fn new8(size: u64, kind: u32, block_count: u64, depth: u16, pointers: Vec<(u64, u32)>, meta: Meta, stamp: u64, time: u64) -> Inode {
        Inode {
            magic: MAGIC_INODE8,
            size,
            kind,
            block_count,
            blocks: pointers.iter().map(|p| p.0).collect(),
            checks: pointers.iter().map(|p| p.1).collect(),
            stamp,
            time,
            depth,
            meta,
            links: 1,
            target: Vec::new(),
            attributes: (0, 0),
            inline: None,
        }
    }

    /// A version-8 symbolic link to `target` (at most SYMLINK_MAX).
    pub fn symlink(target: &[u8], meta: Meta, stamp: u64, time: u64) -> Inode {
        Inode { target: target.to_vec(), ..Inode::new8(target.len() as u64, TYPE_SYMLINK, 0, 0, Vec::new(), meta, stamp, time) }
    }

    /// Whether it is a version-8 inode.
    pub fn is_v8(&self) -> bool {
        self.magic == MAGIC_INODE8
    }

    /// The same inode, stamped. Its blocks must fit a stamped inode: a
    /// small file of more than STAMPED_BLOCKS is a big one when stamped.
    pub fn stamped(self, stamp: u64) -> Inode {
        Inode { magic: MAGIC_STAMPED, stamp, time: 0, ..self }
    }

    /// The same inode, stamped and timed. Its blocks must fit a timed
    /// inode: more than TIMED_BLOCKS make it a big one.
    pub fn timed(self, stamp: u64, time: u64) -> Inode {
        Inode { magic: MAGIC_TIMED, stamp, time, ..self }
    }

    /// Whether it carries a stamp (and has a longer header): a stamped
    /// inode or a timed one.
    pub fn is_stamped(&self) -> bool {
        self.magic == MAGIC_STAMPED || self.magic == MAGIC_TIMED || self.magic == MAGIC_INODE8
    }

    /// Whether it carries a time.
    pub fn is_timed(&self) -> bool {
        self.magic == MAGIC_TIMED || self.magic == MAGIC_INODE8
    }

    /// Whether it is an inode at all: any of the four magics.
    pub fn is_valid(&self) -> bool {
        self.magic == MAGIC || self.magic == MAGIC_STAMPED || self.magic == MAGIC_TIMED || self.magic == MAGIC_INODE8
    }

    /// How many block numbers it holds itself.
    pub fn slots(&self) -> usize {
        Self::slots_for(self.magic)
    }

    pub fn slots_for(magic: u32) -> usize {
        match magic {
            MAGIC_INODE8 => INODE8_POINTERS,
            MAGIC_TIMED => TIMED_BLOCKS,
            MAGIC_STAMPED => STAMPED_BLOCKS,
            _ => INODE_BLOCKS,
        }
    }

    fn header_for(magic: u32) -> usize {
        match magic {
            MAGIC_INODE8 => INODE8_HEADER,
            MAGIC_TIMED => TIMED_HEADER,
            MAGIC_STAMPED => STAMPED_HEADER,
            _ => INODE_HEADER,
        }
    }

    fn header(&self) -> usize {
        Self::header_for(self.magic)
    }

    /// Whether the slots name index blocks, not data blocks.
    pub fn is_big(&self) -> bool {
        if self.is_v8() {
            return self.depth > 0;
        }
        self.block_count as usize > self.slots()
    }

    /// How many pointers a version-8 inode of `block_count` blocks at
    /// `depth` holds itself. (A depth past 4 is damage, counted as 4.)
    pub fn pointers8(block_count: u64, depth: u16) -> usize {
        let under = (INDEX8_POINTERS as u64).pow(u32::from(depth.min(4)));
        usize::try_from(block_count.div_ceil(under)).unwrap_or(usize::MAX)
    }

    /// The data blocks a version-8 inode reaches through `depth` levels
    /// of index: 334 x 341^depth (a depth past 4 counted as 4).
    pub fn reach8(depth: u16) -> u64 {
        INODE8_POINTERS as u64 * (INDEX8_POINTERS as u64).pow(u32::from(depth.min(4)))
    }

    /// The header of a version-8 inode written with attribute block
    /// `attributes`: JAI8's, or JAI9's (version 26) for one past u32.
    pub fn header8(attributes: u64) -> usize {
        if wide(attributes) { INODE9_HEADER } else { INODE8_HEADER }
    }

    /// The most bytes of an inline file or a symbolic link's target a
    /// version-8 inode with attribute block `attributes` holds: 4016 in
    /// JAI8, 4012 in JAI9.
    pub fn room8(attributes: u64) -> usize {
        BLOCK_SIZE - Self::header8(attributes)
    }

    /// A JAI8 inode, or a JAI9 one (version 26), whose header is the
    /// same but for the attribute block: a u32 and its check at 72, or a
    /// pointer at 72..84 - and so its pointers or bytes from there.
    fn parse8(block: &Block, version: u32) -> Inode {
        let nine = get_u32(block, 0) == MAGIC_INODE9;
        let header = if nine { INODE9_HEADER } else { INODE8_HEADER };
        let kind = get_u32(block, 4);
        let size = get_u64(block, 8);
        let block_count = get_u64(block, 32);
        let depth = (get_u32(block, 68) >> 16) as u16;
        let links = (get_u32(block, 68) & 0xFFFF) as u16;
        let meta = Meta::parse(block, 40);
        let mut inode = Inode::new8(size, kind, block_count, depth, Vec::new(), meta, get_u64(block, 16), get_u64(block, 24));
        inode.links = links;
        inode.attributes = match nine {
            // (A number past what a volume reaches: past its end, which
            // the reader of the attributes finds.)
            true => get_pointer(block, INODE8_ATTRIBUTES_AT, version).unwrap_or((u64::MAX, 0)),
            false => (from_disk(u64::from(get_u32(block, INODE8_ATTRIBUTES_AT))), get_u32(block, INODE8_ATTRIBUTES_AT + 4)),
        };
        let room = BLOCK_SIZE - header;
        if kind == TYPE_SYMLINK {
            let length = usize::try_from(size).unwrap_or(usize::MAX).min(room);
            inode.target = block[header..header + length].to_vec();
            return inode;
        }
        // An inline file (version 19): its bytes, as many as the room
        // holds - a size past it is damage `check` finds.
        if depth == INLINE_DEPTH {
            let length = usize::try_from(size).unwrap_or(usize::MAX).min(room);
            inode.inline = Some(block[header..header + length].to_vec());
            return inode;
        }
        // Damage - a count its pointers cannot reach, a depth past what
        // the version allows - reads as many pointers as fit, and the
        // volume finds the rest missing.
        let usable = Self::pointers8(block_count, depth.min(max_depth(version))).min(INODE8_POINTERS);
        for i in 0..usable {
            let (number, check) = get_pointer(block, header + i * POINTER, version).unwrap_or((u64::from(u32::MAX), 0));
            inode.blocks.push(number);
            inode.checks.push(check);
        }
        inode
    }

    /// A JAI8 inode, or a JAI9 one (version 26) if its attribute block
    /// is past u32: then 4012 bytes of target or inline file at most
    /// (`room8`) - the volume keeps a longer one in JAI8, or out of its
    /// inode. Depth up to 4: the volume asks for more than 2 only at
    /// version 26.
    fn to_block8(&self) -> Block {
        let nine = wide(self.attributes.0);
        let header = Self::header8(self.attributes.0);
        let mut block = empty_block();
        put_u32(&mut block, 0, if nine { MAGIC_INODE9 } else { MAGIC_INODE8 });
        put_u32(&mut block, 4, self.kind);
        put_u64(&mut block, 8, self.size);
        put_u64(&mut block, 16, self.stamp);
        put_u64(&mut block, 24, self.time);
        put_u64(&mut block, 32, self.block_count);
        self.meta.write(&mut block, 40);
        put_u32(&mut block, 68, u32::from(self.depth) << 16 | u32::from(self.links));
        if nine {
            put_pointer(&mut block, INODE8_ATTRIBUTES_AT, self.attributes.0, self.attributes.1);
        } else {
            put_u32(&mut block, INODE8_ATTRIBUTES_AT, fit32(to_disk(self.attributes.0)));
            put_u32(&mut block, INODE8_ATTRIBUTES_AT + 4, self.attributes.1);
        }
        let room = BLOCK_SIZE - header;
        if self.kind == TYPE_SYMLINK {
            assert!(self.target.len() <= room, "a symbolic link's target too long for its inode");
            block[header..header + self.target.len()].copy_from_slice(&self.target);
            return block;
        }
        if let Some(data) = &self.inline {
            assert!(data.len() <= room && self.blocks.is_empty() && self.block_count == 0, "an inline file overfilled");
            put_u32(&mut block, 68, u32::from(INLINE_DEPTH) << 16 | u32::from(self.links));
            block[header..header + data.len()].copy_from_slice(data);
            return block;
        }
        assert!(self.depth <= 4, "an inode deeper than four levels");
        assert!(self.blocks.len() <= INODE8_POINTERS && self.checks.len() == self.blocks.len(), "inode overfilled");
        assert_eq!(self.blocks.len(), Self::pointers8(self.block_count, self.depth), "pointers miscounted");
        for (i, (&number, &check)) in self.blocks.iter().zip(&self.checks).enumerate() {
            put_pointer(&mut block, header + i * POINTER, number, check);
        }
        block
    }

    /// An inode of a volume of `version`. A JAI9 (version 26) reads as a
    /// version-8 one (`MAGIC_INODE8`), its attribute block in it; on a
    /// volume below 26 it is no inode (`is_valid` says so).
    pub fn parse(block: &Block, version: u32) -> Inode {
        let magic = get_u32(block, 0);
        if magic == MAGIC_INODE8 || (magic == MAGIC_INODE9 && version >= VERSION_BIG) {
            return Self::parse8(block, version);
        }
        let slots = Self::slots_for(magic);
        let block_count = u64::from(get_u32(block, 12));
        let usable = if block_count as usize > slots {
            // A count past what its index blocks reach is damage; the
            // slots that exist are read, and the volume finds the rest
            // missing.
            (block_count as usize).div_ceil(INDEX_BLOCKS).min(slots)
        } else {
            block_count as usize
        };
        let u64_at = |at: usize| u64::from(get_u32(block, at)) | u64::from(get_u32(block, at + 4)) << 32;
        let header = Self::header_for(magic);
        let stamp = if magic == MAGIC_STAMPED || magic == MAGIC_TIMED { u64_at(16) } else { 0 };
        let time = if magic == MAGIC_TIMED { u64_at(24) } else { 0 };
        let blocks = (0..usable)
            .map(|i| u64::from(get_u32(block, header + i * 4)))
            .collect();

        Inode { magic, stamp, time, ..Inode::big(u64::from(get_u32(block, 4)), get_u32(block, 8), block_count, blocks) }
    }

    /// Encodes the inode. For a small file `block_count` is written
    /// from `blocks.len()`, so changing the list is enough - there is no
    /// count to forget. A big file's count is its own (`Inode::big`).
    pub fn to_block(&self) -> Block {
        if self.is_v8() {
            return self.to_block8();
        }
        assert!(self.blocks.len() <= self.slots(), "inode overfilled");
        let count = if self.is_big() {
            assert_eq!(self.blocks.len(), (self.block_count as usize).div_ceil(INDEX_BLOCKS), "index blocks miscounted");
            self.block_count as u32
        } else {
            self.blocks.len() as u32
        };

        let mut block = empty_block();
        put_u32(&mut block, 0, self.magic);
        put_u32(&mut block, 4, self.size as u32);
        put_u32(&mut block, 8, self.kind);
        put_u32(&mut block, 12, count);
        if self.is_stamped() {
            put_u32(&mut block, 16, self.stamp as u32);
            put_u32(&mut block, 20, (self.stamp >> 32) as u32);
        }
        if self.is_timed() {
            put_u32(&mut block, 24, self.time as u32);
            put_u32(&mut block, 28, (self.time >> 32) as u32);
        }
        let header = self.header();
        for (i, &number) in self.blocks.iter().enumerate() {
            put_u32(&mut block, header + i * 4, fit32(number));
        }
        block
    }
}

/// A walk down a version-8 file's index (fs-pool-1): its index blocks,
/// the runs of data pointers each holds, and the holes - one index
/// block at a time, depth first, so its memory is the depth's few
/// blocks of pointers, never a list of the whole file (a sparse file of
/// 50 TiB would be some 200 GiB of one). The data blocks under a hole
/// in the index are one `Hole`, however many.
///
/// Its user reads each index block `next` names (`Piece::Index`), its
/// own way, and gives back its first `entries` pointers (`enter`)
/// before the next call. The inode is taken as its fields say: its
/// user checks first that its depth, count and pointers agree.
pub struct IndexWalk {
    count: u64,
    /// Index blocks entered and not yet done, the deepest last.
    frames: Vec<IndexFrame>,
    /// The index block named last, to be entered: its height and the
    /// first data block under it.
    named: Option<(u32, u64)>,
}

struct IndexFrame {
    pointers: Vec<(u64, u32)>,
    next: usize,
    /// 0: data pointers; above, pointers to index blocks of the height
    /// below.
    height: u32,
    /// The data block the first pointer starts at.
    first: u64,
}

/// What an IndexWalk meets next.
#[derive(Debug, PartialEq, Eq)]
pub enum Piece {
    /// An index block, to be read and entered with its first `entries`
    /// pointers (those past them are not the file's).
    Index { pointer: (u64, u32), entries: usize },
    /// Data pointers, holes among them (0), the first for data block
    /// `first`.
    Data { first: u64, pointers: Vec<(u64, u32)> },
    /// `count` data blocks from `first` under a hole of the index.
    Hole { first: u64, count: u64 },
}

impl IndexWalk {
    pub fn new(inode: &Inode) -> IndexWalk {
        let pointers = inode.blocks.iter().copied().zip(inode.checks.iter().copied().chain(core::iter::repeat(0))).collect();
        IndexWalk { count: inode.block_count, frames: alloc::vec![IndexFrame { pointers, next: 0, height: u32::from(inode.depth), first: 0 }], named: None }
    }

    /// The pointers of the index block `next` named last.
    pub fn enter(&mut self, pointers: Vec<(u64, u32)>) {
        let (height, first) = self.named.take().expect("an index block named");
        self.frames.push(IndexFrame { pointers, next: 0, height, first });
    }
}

impl Iterator for IndexWalk {
    type Item = Piece;

    /// The next piece of the file, in order; None after the last.
    fn next(&mut self) -> Option<Piece> {
        assert!(self.named.is_none(), "an index block named and not entered");
        let per = INDEX8_POINTERS as u64;
        loop {
            let frame = self.frames.last_mut()?;
            if frame.height == 0 {
                let frame = self.frames.pop().expect("there");
                return Some(Piece::Data { first: frame.first, pointers: frame.pointers });
            }
            let Some(&pointer) = frame.pointers.get(frame.next) else {
                self.frames.pop();
                continue;
            };
            let span = per.pow(frame.height);
            let first = frame.first + frame.next as u64 * span;
            frame.next += 1;
            let left = self.count.saturating_sub(first);
            if left == 0 {
                continue;
            }
            if pointer.0 == 0 {
                return Some(Piece::Hole { first, count: left.min(span) });
            }
            let below = per.pow(frame.height - 1);
            let entries = left.div_ceil(below).min(per) as usize;
            self.named = Some((frame.height - 1, first));
            return Some(Piece::Index { pointer, entries });
        }
    }

}

// ---- attributes (version 10) ---------------------------------------

/// An attribute block's magic, "JAA8".
pub const MAGIC_ATTRIBUTES: u32 = 0x3841_414A;
/// Its header: the magic and how many attributes (u32 each).
pub const ATTRIBUTES_HEADER: usize = 8;
/// Each attribute: its type (u32), the lengths of its name and value
/// (u16 each), then the name's bytes and the value's, unpadded.
pub const ATTRIBUTE_HEAD: usize = 8;
/// The bytes a list in one block ("JAA8") may take, heads included:
/// everything after the header. Also what the heads and names of any
/// list may take together (`attributes_fit`): only values go past it, so
/// a list's names - what ATTRS answers - are never more than one block
/// held before version 24.
pub const ATTRIBUTES_ROOM: usize = BLOCK_SIZE - ATTRIBUTES_HEADER;
/// The longest name, in bytes of UTF-8.
pub const ATTRIBUTE_NAME_MAX: usize = 255;
/// The longest value in one block: one attribute with a name of one
/// byte, alone (version 10's limit for every value).
pub const ATTRIBUTE_VALUE_MAX8: usize = ATTRIBUTES_ROOM - ATTRIBUTE_HEAD - 1;
/// The longest value (version 24): what a head's 16-bit length says.
pub const ATTRIBUTE_VALUE_MAX: usize = u16::MAX as usize;

/// A big attribute list's first block's magic, "JAA9" (version 24).
pub const MAGIC_BIG_ATTRIBUTES: u32 = 0x3941_414A;
/// Its header: the magic, how many attributes, the length of the list's
/// bytes (heads, names and values, as a JAA8 block has them after its
/// header) and how many more blocks hold them (u32 each).
pub const BIG_ATTRIBUTES_HEADER: usize = 16;
/// The most blocks after the first: the list's bytes go on in them, the
/// whole of each, in order. Their pointers follow the header, room for
/// all of them whatever the count.
pub const ATTRIBUTE_MORE_MAX: usize = 16;
/// Where the list's bytes start in the first block.
pub const BIG_ATTRIBUTES_FIRST: usize = BIG_ATTRIBUTES_HEADER + POINTER * ATTRIBUTE_MORE_MAX;
/// The bytes a list may take in all (version 24): 3888 in its first
/// block and 4096 in each of 16 more - 69424, room for the longest
/// value and its name, with more beside it.
pub const ATTRIBUTES_ROOM_BIG: usize = BLOCK_SIZE - BIG_ATTRIBUTES_FIRST + ATTRIBUTE_MORE_MAX * BLOCK_SIZE;
const _: () = assert!(ATTRIBUTE_HEAD + ATTRIBUTE_NAME_MAX + ATTRIBUTE_VALUE_MAX <= ATTRIBUTES_ROOM_BIG);

/// What an attribute's value is, said as four letters - the values
/// Haiku's BFS gives the same types, so that a value read from one
/// says what it is on the other. Numbers are little-endian.
pub mod attribute_type {
    /// Text, UTF-8, without a NUL.
    pub const STRING: u32 = u32::from_be_bytes(*b"CSTR");
    /// A signed 32-bit number.
    pub const INT32: u32 = u32::from_be_bytes(*b"LONG");
    /// A signed 64-bit number.
    pub const INT64: u32 = u32::from_be_bytes(*b"LLNG");
    /// A 64-bit IEEE 754 number.
    pub const DOUBLE: u32 = u32::from_be_bytes(*b"DBLE");
    /// One byte: 0 or 1.
    pub const BOOL: u32 = u32::from_be_bytes(*b"BOOL");
    /// A time: seconds since 1970, a signed 64-bit number.
    pub const TIME: u32 = u32::from_be_bytes(*b"TIME");
    /// Bytes, nothing said about them. What `setxattr` writes.
    pub const RAW: u32 = u32::from_be_bytes(*b"RAWT");

    /// The names programs give the types (`attr set -t`, `index make
    /// -t`), and the types they are.
    pub const NAMES: [(&str, u32); 7] = [
        ("string", STRING),
        ("int32", INT32),
        ("int64", INT64),
        ("double", DOUBLE),
        ("bool", BOOL),
        ("time", TIME),
        ("raw", RAW),
    ];

    /// The type a name says: None if it says none.
    pub fn named(name: &str) -> Option<u32> {
        NAMES.iter().find(|(n, _)| *n == name).map(|(_, kind)| *kind)
    }

    /// A type's name: ours, or its four letters if it is another's.
    pub fn name_of(kind: u32) -> alloc::string::String {
        match NAMES.iter().find(|(_, k)| *k == kind) {
            Some((name, _)) => alloc::string::String::from(*name),
            None => kind.to_be_bytes().iter().map(|&b| if b.is_ascii_graphic() { b as char } else { '?' }).collect(),
        }
    }

    /// The value's length a type wants: None for any.
    pub fn length(kind: u32) -> Option<usize> {
        match kind {
            INT32 => Some(4),
            INT64 | DOUBLE | TIME => Some(8),
            BOOL => Some(1),
            _ => None,
        }
    }
}

/// One attribute of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    pub name: String,
    pub kind: u32,
    pub value: Vec<u8>,
}

impl Attribute {
    pub fn new(name: &str, kind: u32, value: &[u8]) -> Attribute {
        Attribute { name: String::from(name), kind, value: value.to_vec() }
    }

    /// The bytes it takes in its block.
    pub fn room(&self) -> usize {
        ATTRIBUTE_HEAD + self.name.len() + self.value.len()
    }
}

/// Whether `name` may name an attribute: 1 to ATTRIBUTE_NAME_MAX bytes,
/// no NUL.
pub fn valid_attribute_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= ATTRIBUTE_NAME_MAX && !name.contains('\0')
}

/// Whether a value of `kind` may be `length` bytes long.
pub fn valid_attribute_value(kind: u32, length: usize) -> bool {
    length <= ATTRIBUTE_VALUE_MAX && attribute_type::length(kind).is_none_or(|wanted| wanted == length)
}

/// Whether `list` may be kept (version 24's limits): its heads and names
/// in ATTRIBUTES_ROOM, as one block held them, and all of it in
/// ATTRIBUTES_ROOM_BIG. (Each value's own limit is the caller's:
/// `valid_attribute_value`.)
pub fn attributes_fit(list: &[Attribute]) -> bool {
    list.iter().map(|a| ATTRIBUTE_HEAD + a.name.len()).sum::<usize>() <= ATTRIBUTES_ROOM
        && list.iter().map(Attribute::room).sum::<usize>() <= ATTRIBUTES_ROOM_BIG
}

/// A list's bytes as a block keeps them after its header: for each
/// attribute its type (u32), the lengths of its name and value (u16
/// each), the name, the value.
pub fn attributes_bytes(list: &[Attribute]) -> Vec<u8> {
    let mut out = Vec::with_capacity(list.iter().map(Attribute::room).sum());
    for attribute in list {
        out.extend_from_slice(&attribute.kind.to_le_bytes());
        out.extend_from_slice(&(attribute.name.len() as u32 | (attribute.value.len() as u32) << 16).to_le_bytes());
        out.extend_from_slice(attribute.name.as_bytes());
        out.extend_from_slice(&attribute.value);
    }
    out
}

/// The block holding `list` - sorted by name, one of each - or None if
/// it does not fit one block (a "JAA8").
pub fn attributes_block(list: &[Attribute]) -> Option<Block> {
    if list.iter().map(Attribute::room).sum::<usize>() > ATTRIBUTES_ROOM {
        return None;
    }
    let mut block = empty_block();
    put_u32(&mut block, 0, MAGIC_ATTRIBUTES);
    put_u32(&mut block, 4, list.len() as u32);
    let bytes = attributes_bytes(list);
    block[ATTRIBUTES_HEADER..ATTRIBUTES_HEADER + bytes.len()].copy_from_slice(&bytes);
    Some(block)
}

/// A list too big for one block, as version 24 keeps it: its first
/// block's header and bytes, and the blocks that go on with it - each
/// whole, the last padded with zeros. The first's pointers to the others
/// are the caller's to fill in (`put_big_attributes_more`), once they
/// are written. None if it does not fit (`attributes_fit`).
pub fn big_attributes_blocks(list: &[Attribute]) -> Option<(Block, Vec<Block>)> {
    if !attributes_fit(list) {
        return None;
    }
    let bytes = attributes_bytes(list);
    let here = bytes.len().min(BLOCK_SIZE - BIG_ATTRIBUTES_FIRST);
    let mut more = Vec::new();
    for piece in bytes[here..].chunks(BLOCK_SIZE) {
        let mut block = empty_block();
        block[..piece.len()].copy_from_slice(piece);
        more.push(block);
    }
    let mut first = empty_block();
    put_u32(&mut first, 0, MAGIC_BIG_ATTRIBUTES);
    put_u32(&mut first, 4, list.len() as u32);
    put_u32(&mut first, 8, bytes.len() as u32);
    put_u32(&mut first, 12, more.len() as u32);
    first[BIG_ATTRIBUTES_FIRST..BIG_ATTRIBUTES_FIRST + here].copy_from_slice(&bytes[..here]);
    Some((first, more))
}

/// Writes into a JAA9 first block the pointers to the blocks after it.
pub fn put_big_attributes_more(first: &mut Block, more: &[(u64, u32)]) {
    for (at, &(number, check)) in more.iter().enumerate() {
        put_pointer(first, BIG_ATTRIBUTES_HEADER + POINTER * at, number, check);
    }
}

/// A JAA9 first block's pointers to the blocks after it, or what is
/// wrong with its header: a count of them past ATTRIBUTE_MORE_MAX, or
/// not the count its length needs (a list that fits one block is never
/// a JAA9, so there is at least one), or a pointer past what a volume
/// reaches. None if the block is not a JAA9.
pub fn big_attributes_more(first: &Block, version: u32) -> Option<Result<Vec<(u64, u32)>, String>> {
    if get_u32(first, 0) != MAGIC_BIG_ATTRIBUTES {
        return None;
    }
    let length = get_u32(first, 8) as usize;
    let more = get_u32(first, 12) as usize;
    let here = BLOCK_SIZE - BIG_ATTRIBUTES_FIRST;
    let wanted = length.saturating_sub(here).div_ceil(BLOCK_SIZE);
    if more > ATTRIBUTE_MORE_MAX || length > ATTRIBUTES_ROOM_BIG || more != wanted || more == 0 {
        return Some(Err(alloc::format!("a big attribute list of {length} bytes in {more} more blocks")));
    }
    let mut pointers = Vec::with_capacity(more);
    for at in 0..more {
        match get_pointer(first, BIG_ATTRIBUTES_HEADER + POINTER * at, version) {
            Some((number, check)) if number != 0 => pointers.push((number, check)),
            _ => return Some(Err(String::from("a big attribute list's pointer is no block"))),
        }
    }
    Some(Ok(pointers))
}

/// The attributes of a big list (version 24), from its first block and
/// those its pointers name, in order: or what is wrong with them.
pub fn parse_big_attributes(first: &Block, more: &[Block], version: u32) -> Result<Vec<Attribute>, String> {
    let wanted = big_attributes_more(first, version).ok_or_else(|| String::from("not a big attribute block"))??.len();
    if more.len() != wanted {
        return Err(alloc::format!("a big attribute list of {wanted} more blocks given {}", more.len()));
    }
    let length = get_u32(first, 8) as usize;
    let mut bytes = Vec::with_capacity(BLOCK_SIZE * (1 + more.len()));
    bytes.extend_from_slice(&first[BIG_ATTRIBUTES_FIRST..]);
    for block in more {
        bytes.extend_from_slice(&block[..]);
    }
    let (list, used) = parse_attribute_bytes(&bytes[..length], get_u32(first, 4) as usize)?;
    if used != length {
        return Err(alloc::format!("its attributes take {used} of its {length} bytes"));
    }
    Ok(list)
}

/// The attributes an attribute block holds, or what is wrong with it:
/// another magic, a length past the block, a name that is not one, two
/// of one name or out of order.
pub fn parse_attributes(block: &Block) -> Result<Vec<Attribute>, String> {
    if get_u32(block, 0) != MAGIC_ATTRIBUTES {
        return Err(String::from("not an attribute block"));
    }
    Ok(parse_attribute_bytes(&block[ATTRIBUTES_HEADER..], get_u32(block, 4) as usize)?.0)
}

/// `count` attributes from `bytes` (a list's, after its header), and how
/// many bytes they took.
fn parse_attribute_bytes(bytes: &[u8], count: usize) -> Result<(Vec<Attribute>, usize), String> {
    let mut list: Vec<Attribute> = Vec::new();
    let mut at = 0;
    for _ in 0..count {
        if at + ATTRIBUTE_HEAD > bytes.len() {
            return Err(String::from("its attributes run past the block"));
        }
        let kind = get_u32(bytes, at);
        let lengths = get_u32(bytes, at + 4);
        let (name_length, value_length) = ((lengths & 0xFFFF) as usize, (lengths >> 16) as usize);
        at += ATTRIBUTE_HEAD;
        if at + name_length + value_length > bytes.len() {
            return Err(String::from("its attributes run past the block"));
        }
        let name = core::str::from_utf8(&bytes[at..at + name_length]).map_err(|_| String::from("an attribute's name is not UTF-8"))?;
        if !valid_attribute_name(name) {
            return Err(String::from("an attribute's name is not one"));
        }
        if list.last().is_some_and(|last| last.name.as_str() >= name) {
            return Err(String::from("its attributes are not in order, or one is there twice"));
        }
        at += name_length;
        list.push(Attribute { name: String::from(name), kind, value: bytes[at..at + value_length].to_vec() });
        at += value_length;
    }
    Ok((list, at))
}

// ---- indexes (version 11, J112) --------------------------------------
//
// An index lists, for one attribute name, every file that has an
// attribute of that name and of the index's type, ordered by value: a
// query reads the part of it its values fall in, and never walks the
// tree. A file in an index is known by a number that does not change
// when it is renamed or moved - its number in the inode table (J109),
// which it is given, with one name, when it is first indexed. The
// names map says the paths each number has.
//
// Both are files in a hidden directory of the root, INDEX_DIR: the
// names map is NAMES_FILE, and each index a file named by a number in
// hex. They are rewritten whole by the commit that changes them, as
// any file is.

/// The hidden directory in the root that holds the indexes (version
/// 11): DEL first, as the inode table's name, so no path names it.
pub const INDEX_DIR: &str = "\x7findexes";
/// The names map's name in INDEX_DIR.
pub const NAMES_FILE: &str = "names";
/// Where the copy of metadata block `number` is, on a volume of version
/// 16 of `total` blocks: half the data area further on, wrapping - far
/// from it, so one damaged stretch of the disk does not take both. Never
/// `number` itself (a volume has at least two data blocks).
pub fn copy_of(total: u64, number: u64) -> u64 {
    let span = total.saturating_sub(FIRST_DATA).max(2);
    FIRST_DATA + (number.saturating_sub(FIRST_DATA) % span + span / 2) % span
}

/// The hidden directory in the root that holds the snapshots (version
/// 15), each under its own name: the root directory of the tree it
/// keeps, as the live root was when it was taken, less this directory
/// itself - so a snapshot holds no snapshots, and deleting one frees
/// what only it reached.
pub const SNAPSHOTS_DIR: &str = "\x7fsnapshots";

/// Whether `name`, in the root, is one of the volume's own hidden
/// directories - the inode table, the indexes, the snapshots - not a
/// user's.
pub fn hidden_in_root(name: &str) -> bool {
    name == TABLE_NAME || name == INDEX_DIR || name == SNAPSHOTS_DIR || name == QUOTAS_FILE || name == WIPE_OWED_FILE || name == RESEAL_OWED_FILE
}

/// The record that a wipe of the free space is owed (k184-rest-4,
/// `Volume::delete_wiped`): an empty file in the root, made in the same
/// commit as a key file's removal and removed once the wipe is done. A
/// mount that finds it wipes first (`Volume::wipe_owed`). Hidden as the
/// other names; older code sees a file of its own name and nothing else.
pub const WIPE_OWED_FILE: &str = "\x7fwipe-owed";

/// The record of homes whose files are being sealed with their user's
/// key (K184, k184-wipe-1: `Volume::reseal_begin`): one entry for each,
/// the user's number (u16) and the path's length (u16) and bytes, made in
/// the same commit as the home's own key and taken out once every file
/// under it is sealed so. A home the record names is not done, though
/// its key is its user's, and its walk is begun again at their next
/// log-in. Hidden as the other names; older code sees a file of its own
/// name and nothing else.
pub const RESEAL_OWED_FILE: &str = "\x7freseal-owed";

/// The quotas' file in the root (version 18, J117): DEL first, as the
/// other hidden names.
pub const QUOTAS_FILE: &str = "\x7fquotas";
/// Its start, "JQT1": then the count of owners (u32), then for each, in
/// order of owner, QUOTA_RECORD bytes - the owner (u32), a spare word,
/// the limits in blocks and in files (u64 each, 0 for none), and what the
/// owner uses, in blocks and in files (u64 each).
pub const MAGIC_QUOTAS: u32 = u32::from_be_bytes(*b"JQT1");
pub const QUOTA_RECORD: usize = 40;

// ---- compression (version 18, J117) ---------------------------------

/// A file with an attribute of this name (any type, any value) has its
/// data compressed as it is written: each cluster of CLUSTER_BLOCKS
/// blocks that LZ4 makes at least a block smaller.
pub const COMPRESS_ATTRIBUTE: &str = "taaj:compress";
/// The blocks of a file compressed together: 32 KiB.
pub const CLUSTER_BLOCKS: usize = 8;
/// A compressed cluster of `n` slots kept in `m` blocks (m < n): its
/// first `m` pointers name the blocks of its stream, the others are
/// markers - no block, and a check of COMPRESSED_MARK | m, which no
/// hole (0, 0) is. Older code would read a marker as a hole; the
/// feature bit keeps it from the volume.
pub const COMPRESSED_MARK: u32 = 0xC1D5_0000;
/// The start of a compressed cluster's stream, "JLZ1"; then the bytes of
/// LZ4 that follow (u32) and the bytes they make (u32).
pub const MAGIC_COMPRESSED: u32 = u32::from_be_bytes(*b"JLZ1");
pub const COMPRESSED_HEADER: usize = 12;

/// The marker for a cluster kept in `m` blocks.
pub const fn marker(m: usize) -> (u64, u32) {
    (0, COMPRESSED_MARK | m as u32)
}

/// How many blocks a cluster's stream takes, if `pointer` is a marker.
pub fn marker_of(pointer: (u64, u32)) -> Option<usize> {
    let m = (pointer.1 & 0xFFFF) as usize;
    (pointer.0 == 0 && pointer.1 & 0xFFFF_0000 == COMPRESSED_MARK && (1..CLUSTER_BLOCKS).contains(&m)).then_some(m)
}

/// A cluster's `data` (`slots` blocks of it) as the blocks of a
/// compressed stream - its zeros at the end left out, the header first -
/// if that takes fewer blocks than `slots`; else None.
pub fn cluster_packed(data: &[u8], slots: usize) -> Option<Vec<u8>> {
    let size = data.iter().rposition(|&b| b != 0).map_or(0, |p| p + 1);
    let packed = crate::lz4::compress(&data[..size]);
    let blocks = (COMPRESSED_HEADER + packed.len()).div_ceil(BLOCK_SIZE);
    if blocks >= slots {
        return None;
    }
    let mut raw = alloc::vec![0u8; blocks * BLOCK_SIZE];
    put_u32(&mut raw, 0, MAGIC_COMPRESSED);
    put_u32(&mut raw, 4, packed.len() as u32);
    put_u32(&mut raw, 8, size as u32);
    raw[COMPRESSED_HEADER..COMPRESSED_HEADER + packed.len()].copy_from_slice(&packed);
    Some(raw)
}

/// What a compressed stream - `raw`, its blocks - makes, for a cluster of
/// `slots` blocks; or why it is not one.
pub fn cluster_stream(raw: &[u8], slots: usize) -> Result<Vec<u8>, String> {
    if raw.len() < COMPRESSED_HEADER || get_u32(raw, 0) != MAGIC_COMPRESSED {
        return Err(String::from("a compressed cluster's first block is not its start"));
    }
    let (packed, size) = (get_u32(raw, 4) as usize, get_u32(raw, 8) as usize);
    if size > slots * BLOCK_SIZE || packed > raw.len() - COMPRESSED_HEADER || (COMPRESSED_HEADER + packed).div_ceil(BLOCK_SIZE) != raw.len() / BLOCK_SIZE {
        return Err(alloc::format!("a compressed cluster says {packed} bytes making {size}, in {} blocks of {slots}", raw.len() / BLOCK_SIZE));
    }
    crate::lz4::decompress(&raw[COMPRESSED_HEADER..COMPRESSED_HEADER + packed], size).ok_or_else(|| String::from("a compressed cluster's stream is not LZ4"))
}

/// One owner's quota: its limits (0: none) and what it uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Quota {
    pub block_limit: u64,
    pub file_limit: u64,
    pub blocks: u64,
    pub files: u64,
}

impl Quota {
    /// Whether it uses more than a limit allows.
    pub fn over(&self) -> bool {
        (self.block_limit != 0 && self.blocks > self.block_limit) || (self.file_limit != 0 && self.files > self.file_limit)
    }
}

/// The quotas' file's bytes.
pub fn quotas_to_bytes(quotas: &alloc::collections::BTreeMap<u32, Quota>) -> Vec<u8> {
    let mut bytes = alloc::vec![0u8; 8 + QUOTA_RECORD * quotas.len()];
    put_u32(&mut bytes, 0, MAGIC_QUOTAS);
    put_u32(&mut bytes, 4, quotas.len() as u32);
    for (i, (&owner, quota)) in quotas.iter().enumerate() {
        let at = 8 + QUOTA_RECORD * i;
        put_u32(&mut bytes, at, owner);
        put_u64(&mut bytes, at + 8, quota.block_limit);
        put_u64(&mut bytes, at + 16, quota.file_limit);
        put_u64(&mut bytes, at + 24, quota.blocks);
        put_u64(&mut bytes, at + 32, quota.files);
    }
    bytes
}

/// The quotas a file of `bytes` holds; None if it is not one - the
/// wrong start or length, owners out of order.
pub fn quotas_from_bytes(bytes: &[u8]) -> Option<alloc::collections::BTreeMap<u32, Quota>> {
    if bytes.len() < 8 || get_u32(bytes, 0) != MAGIC_QUOTAS {
        return None;
    }
    let count = get_u32(bytes, 4) as usize;
    if bytes.len() != 8 + QUOTA_RECORD * count {
        return None;
    }
    let mut quotas = alloc::collections::BTreeMap::new();
    let mut last = None;
    for i in 0..count {
        let at = 8 + QUOTA_RECORD * i;
        let owner = get_u32(bytes, at);
        if last.is_some_and(|last| owner <= last) {
            return None;
        }
        last = Some(owner);
        let quota = Quota {
            block_limit: get_u64(bytes, at + 8),
            file_limit: get_u64(bytes, at + 16),
            blocks: get_u64(bytes, at + 24),
            files: get_u64(bytes, at + 32),
        };
        quotas.insert(owner, quota);
    }
    Some(quotas)
}
/// The start of an index file, "JIX1".
pub const MAGIC_INDEX: u32 = u32::from_be_bytes(*b"JIX1");
/// The start of the names map, "JNM1".
pub const MAGIC_NAMES: u32 = u32::from_be_bytes(*b"JNM1");
/// The most bytes of a text value an index keeps: a longer one is
/// indexed by its first INDEX_KEY_MAX bytes (and a query checks the
/// whole value of each file the index gives it).
pub const INDEX_KEY_MAX: usize = 255;

/// An index file's name in INDEX_DIR.
pub fn index_file_name(number: u32) -> String {
    alloc::format!("{number:x}")
}

/// Whether attributes of `kind` can be indexed: every type but RAW,
/// whose bytes have no order.
pub fn indexable(kind: u32) -> bool {
    use attribute_type::*;
    matches!(kind, STRING | INT32 | INT64 | DOUBLE | BOOL | TIME)
}

/// A value of `kind` as an index orders it: bytes that compare as the
/// values do. A number's sign bit is flipped and it is written big
/// end first; a double's bits are turned so that negative ones come
/// first, in order; text is its bytes, at most INDEX_KEY_MAX of them.
/// None for a type that is not indexed, or a value of the wrong size.
pub fn index_key(kind: u32, value: &[u8]) -> Option<Vec<u8>> {
    use attribute_type::*;
    if !indexable(kind) || !valid_attribute_value(kind, value.len()) {
        return None;
    }
    Some(match kind {
        INT32 => (i32::from_le_bytes(value.try_into().ok()?) as u32 ^ 0x8000_0000).to_be_bytes().to_vec(),
        INT64 | TIME => (i64::from_le_bytes(value.try_into().ok()?) as u64 ^ (1 << 63)).to_be_bytes().to_vec(),
        DOUBLE => double_key(f64::from_le_bytes(value.try_into().ok()?)).to_vec(),
        BOOL => alloc::vec![value[0]],
        _ => value[..value.len().min(INDEX_KEY_MAX)].to_vec(),
    })
}

/// A double's key: its bits, the sign flipped for a positive one and
/// every bit for a negative one, so that the bytes order as the values.
pub fn double_key(value: f64) -> [u8; 8] {
    let bits = value.to_bits();
    let turned = if bits >> 63 == 1 { !bits } else { bits | (1 << 63) };
    turned.to_be_bytes()
}

/// One index: the attribute it is of, the type, and a record - key and
/// file number - for each file that has it, ordered by key, then number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    pub name: String,
    pub kind: u32,
    pub records: Vec<(Vec<u8>, u32)>,
}

impl Index {
    pub fn new(name: &str, kind: u32) -> Index {
        Index { name: String::from(name), kind, records: Vec::new() }
    }

    /// Puts the record (key, number) in its place; false if it was
    /// there.
    pub fn insert(&mut self, key: Vec<u8>, number: u32) -> bool {
        let record = (key, number);
        match self.records.binary_search(&record) {
            Ok(_) => false,
            Err(at) => {
                self.records.insert(at, record);
                true
            }
        }
    }

    /// Takes the record (key, number) out; whether it was there.
    pub fn remove(&mut self, key: &[u8], number: u32) -> bool {
        match self.records.binary_search_by(|(k, n)| (k.as_slice(), *n).cmp(&(key, number))) {
            Ok(at) => {
                self.records.remove(at);
                true
            }
            Err(_) => false,
        }
    }

    /// Takes every record of file `number` out; whether there was one.
    pub fn remove_number(&mut self, number: u32) -> bool {
        let before = self.records.len();
        self.records.retain(|(_, n)| *n != number);
        self.records.len() != before
    }

    /// The numbers of the records whose keys are from `from` to `to`,
    /// both included (None: no bound).
    pub fn range<'a>(&'a self, from: Option<&[u8]>, to: Option<&'a [u8]>) -> impl Iterator<Item = u32> + 'a {
        let start = match from {
            Some(from) => self.records.partition_point(|(k, _)| k.as_slice() < from),
            None => 0,
        };
        self.records[start..].iter().take_while(move |(k, _)| to.is_none_or(|to| k.as_slice() <= to)).map(|(_, n)| *n)
    }

    /// The file's bytes: magic, type, name length (u16) and name,
    /// record count (u32), then each record - key length (u16), key,
    /// number (u32). Little-endian, as the rest of the volume.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(14 + self.name.len() + self.records.len() * 16);
        out.extend_from_slice(&MAGIC_INDEX.to_le_bytes());
        out.extend_from_slice(&self.kind.to_le_bytes());
        out.extend_from_slice(&(self.name.len() as u16).to_le_bytes());
        out.extend_from_slice(self.name.as_bytes());
        out.extend_from_slice(&(self.records.len() as u32).to_le_bytes());
        for (key, number) in &self.records {
            out.extend_from_slice(&(key.len() as u16).to_le_bytes());
            out.extend_from_slice(key);
            out.extend_from_slice(&number.to_le_bytes());
        }
        out
    }

    /// An index file read back: refused if it is not one, if a key is
    /// not one its type can have, or if its records are out of order.
    pub fn parse(bytes: &[u8]) -> Result<Index, String> {
        let (mut index, mut at) = Index::header(bytes)?;
        let kind = index.kind;
        let count = at.u32()? as usize;
        let mut records: Vec<(Vec<u8>, u32)> = Vec::with_capacity(count.min(bytes.len() / 6));
        for _ in 0..count {
            let length = at.u16()? as usize;
            let key = at.take(length)?.to_vec();
            let number = at.u32()?;
            // A number's key is as long as its value; text's, at most
            // INDEX_KEY_MAX.
            let fits = attribute_type::length(kind).map_or(length <= INDEX_KEY_MAX, |wanted| length == wanted);
            if !fits || number == 0 {
                return Err(alloc::format!("a record of {length} bytes, file {number}, which an index of its type cannot hold"));
            }
            if records.last().is_some_and(|last| *last >= (key.clone(), number)) {
                return Err("its records are out of order".into());
            }
            records.push((key, number));
        }
        if at.at != bytes.len() {
            return Err(alloc::format!("{} bytes after its last record", bytes.len() - at.at));
        }
        index.records = records;
        Ok(index)
    }

    /// Only which attribute an index file is of, and its type: its
    /// records not read (repair, which makes them again).
    pub fn parse_header(bytes: &[u8]) -> Result<Index, String> {
        Index::header(bytes).map(|(index, _)| index)
    }

    fn header(bytes: &[u8]) -> Result<(Index, Reader<'_>), String> {
        let mut at = Reader { bytes, at: 0 };
        if at.u32()? != MAGIC_INDEX {
            return Err("not an index".into());
        }
        let kind = at.u32()?;
        if !indexable(kind) {
            return Err(alloc::format!("an index of type {kind:#x}, which is not indexed"));
        }
        let length = at.u16()? as usize;
        let name = core::str::from_utf8(at.take(length)?).map_err(|_| String::from("its attribute's name is not UTF-8"))?;
        if !valid_attribute_name(name) {
            return Err("its attribute's name is not one".into());
        }
        Ok((Index::new(name, kind), at))
    }
}

/// The names map: for each indexed or linked file, by number, its
/// paths from the root ("a/b", no '/' first), ordered by number, then
/// path.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Names {
    pub entries: Vec<(u32, String)>,
}

impl Names {
    /// Adds a name; false if it was there.
    pub fn insert(&mut self, number: u32, path: &str) -> bool {
        let entry = (number, String::from(path));
        match self.entries.binary_search(&entry) {
            Ok(_) => false,
            Err(at) => {
                self.entries.insert(at, entry);
                true
            }
        }
    }

    /// Takes a name out; whether it was there.
    pub fn remove(&mut self, number: u32, path: &str) -> bool {
        match self.entries.binary_search_by(|(n, p)| (*n, p.as_str()).cmp(&(number, path))) {
            Ok(at) => {
                self.entries.remove(at);
                true
            }
            Err(_) => false,
        }
    }

    /// The paths of file `number`.
    pub fn paths(&self, number: u32) -> impl Iterator<Item = &str> + '_ {
        let start = self.entries.partition_point(|(n, _)| *n < number);
        self.entries[start..].iter().take_while(move |(n, _)| *n == number).map(|(_, p)| p.as_str())
    }

    /// A rename: the path `from`, and every path under it if it is a
    /// directory's, is `to` instead. Whether any was.
    pub fn moved(&mut self, from: &str, to: &str) -> bool {
        let under = alloc::format!("{from}/");
        let mut changed = false;
        for (_, path) in self.entries.iter_mut() {
            if path == from {
                *path = String::from(to);
                changed = true;
            } else if let Some(rest) = path.strip_prefix(&under) {
                *path = alloc::format!("{to}/{rest}");
                changed = true;
            }
        }
        if changed {
            self.entries.sort();
        }
        changed
    }

    /// The bytes of the file: magic, count (u32), then each name -
    /// number (u32), path length (u16), path.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + self.entries.len() * 24);
        out.extend_from_slice(&MAGIC_NAMES.to_le_bytes());
        out.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        for (number, path) in &self.entries {
            out.extend_from_slice(&number.to_le_bytes());
            out.extend_from_slice(&(path.len() as u16).to_le_bytes());
            out.extend_from_slice(path.as_bytes());
        }
        out
    }

    /// The names map read back: refused if it is not one or its names
    /// are out of order.
    pub fn parse(bytes: &[u8]) -> Result<Names, String> {
        let mut at = Reader { bytes, at: 0 };
        if at.u32()? != MAGIC_NAMES {
            return Err("not a names map".into());
        }
        let count = at.u32()? as usize;
        let mut entries: Vec<(u32, String)> = Vec::with_capacity(count.min(bytes.len() / 6));
        for _ in 0..count {
            let number = at.u32()?;
            let length = at.u16()? as usize;
            let path = core::str::from_utf8(at.take(length)?).map_err(|_| String::from("a path that is not UTF-8"))?;
            if number == 0 || path.is_empty() || path.starts_with('/') {
                return Err(alloc::format!("a name {path:?} for file {number}, which cannot be"));
            }
            let entry = (number, String::from(path));
            if entries.last().is_some_and(|last| *last >= entry) {
                return Err("its names are out of order".into());
            }
            entries.push(entry);
        }
        if at.at != bytes.len() {
            return Err(alloc::format!("{} bytes after its last name", bytes.len() - at.at));
        }
        Ok(Names { entries })
    }
}

/// Bytes read in order, each read refused past the end.
struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(length).filter(|&end| end <= self.bytes.len()).ok_or_else(|| String::from("it ends early"))?;
        let taken = &self.bytes[self.at..end];
        self.at = end;
        Ok(taken)
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().expect("2 bytes")))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().expect("4 bytes")))
    }
}

// ---- tests ----------------------------------------------------------
//
// `cargo test` compiles this module and runs every `#[test]` function.
// `#[cfg(test)]` means none of it is in the normal build.

#[cfg(test)]
mod tests {
    use super::*;

    /// Slot A of a volume made by the C tool: `tfstool mkfs img 4096`.
    /// These are the real bytes from disk, so if the Rust and C
    /// implementations ever disagree, these tests fail.
    const C_FRESH_SUPER: [u8; SUPER_SIZE] = [
        0x4a, 0x41, 0x46, 0x53, // magic "JAFS"
        0x01, 0x00, 0x00, 0x00, // version 1
        0x00, 0x10, 0x00, 0x00, // block size 4096
        0x00, 0x10, 0x00, 0x00, // total blocks 4096
        0x01, 0x00, 0x00, 0x00, // generation 1
        0x02, 0x00, 0x00, 0x00, // root directory in block 2
        0x00, 0x00, 0x00, 0x00, // reserved
        0x00, 0x00, 0x00, 0x00, // reserved
        0x86, 0x20, 0x81, 0x78, // checksum
    ];

    #[test]
    fn layout_constants_match_tfs_h() {
        assert_eq!(DIR_ENTRIES, 102);
        assert_eq!(INODE_BLOCKS, 1020);
        assert_eq!(DIRECT_MAX, 1020 * 4096);
        assert_eq!(MAX_FILE_SIZE, 1016 * 1024 * 4096);
        assert!(MAX_FILE_SIZE <= u32::MAX as usize, "a file's size is 32 bits");
        assert_eq!(MAX_BLOCKS as usize * BLOCK_SIZE, 4 << 30);
    }

    #[test]
    fn a_timed_inode_round_trips_with_stamp_and_time() {
        let inode = Inode::new(9000, TYPE_FILE, vec![10, 11, 12]).timed(0x1_0000_0007, 0x1880_0000_0000_0042);
        let block = inode.to_block();

        assert_eq!(&block[0..4], b"JAFU");
        assert_eq!(&block[16..24], &[7, 0, 0, 0, 1, 0, 0, 0]);
        assert_eq!(&block[24..32], &[0x42, 0, 0, 0, 0, 0, 0x80, 0x18]);
        assert_eq!(&block[32..36], &[10, 0, 0, 0]);
        let back = Inode::parse(&block, crate::format::VERSION_NEWEST);
        assert_eq!(back, inode);
        assert!(back.is_valid() && back.is_stamped() && back.is_timed() && !back.is_big());
        assert_eq!((TIMED_BLOCKS, back.slots()), (1016, 1016));
        let big = Inode::big(0, TYPE_FILE, TIMED_BLOCKS as u64 + 1, vec![40]).timed(3, 4);
        assert!(Inode::parse(&big.to_block(), crate::format::VERSION_NEWEST).is_big());
    }

    #[test]
    fn a_superblock_of_a_volume_over_256_mib_is_new_codes_only() {
        let sb = Superblock::new(OLD_MAX_BLOCKS + 1, 1, FIRST_DATA);
        assert!(sb.is_valid(), "this code mounts it");
        assert!(sb.total_blocks > OLD_MAX_BLOCKS, "older code, checking against 65536, does not");
        assert!(!Superblock::new(MAX_BLOCKS + 1, 1, FIRST_DATA).is_valid());
        let mut newest = Superblock::new(4096, 1, FIRST_DATA);
        newest.version = VERSION_NEWEST;
        assert!(newest.sealed().is_valid());
        newest.version = VERSION_NEWEST + 1;
        assert!(!newest.sealed().is_valid(), "a version this code does not know");
        // 23 and 24 (taajfs-attrs-2) are this code's too, beside 25
        // (unix-named-1): stack-night-2 merged both.
        for known in [VERSION_DIR_ATTRIBUTES, VERSION_BIG_ATTRIBUTES, VERSION_SOCKETS] {
            newest.version = known;
            assert!(newest.sealed().is_valid(), "version {known}: this code's");
        }
    }

    #[test]
    fn parses_a_superblock_written_by_the_c_tool() {
        let sb = Superblock::parse(&C_FRESH_SUPER);

        assert_eq!(sb.magic, MAGIC);
        assert_eq!(sb.total_blocks, 4096);
        assert_eq!(sb.generation, 1);
        assert_eq!(sb.root_dir, FIRST_DATA);
        assert!(sb.is_valid());
    }

    #[test]
    fn writes_the_same_superblock_bytes_as_the_c_tool() {
        assert_eq!(
            Superblock::new(4096, 1, FIRST_DATA).to_bytes(),
            C_FRESH_SUPER
        );
    }

    #[test]
    fn checksum_matches_the_c_tool_after_a_commit() {
        // Slot B after one `put`: generation 2, root moved to block 4.
        assert_eq!(Superblock::new(4096, 2, 4).checksum, 0x7882_4086);
    }

    #[test]
    fn any_damaged_superblock_byte_is_detected() {
        // Each step of the checksum is reversible (add, then rotate), so
        // changing any single byte must change the result. This checks
        // that claim for every byte rather than trusting it.
        for i in 0..SUPER_SIZE {
            let mut damaged = C_FRESH_SUPER;
            damaged[i] ^= 0xFF;
            assert!(
                !Superblock::parse(&damaged).is_valid(),
                "damage to byte {i} went unnoticed"
            );
        }
    }

    #[test]
    fn an_all_zero_slot_is_invalid() {
        // What mkfs leaves in slot B on a fresh volume.
        assert!(!Superblock::parse(&empty_block()).is_valid());
    }

    #[test]
    fn directory_block_round_trips() {
        let dir = DirBlock::new(
            vec![
                DirEntry::new("hello.txt", 5, 3, TYPE_FILE),
                DirEntry::new("b", 9, 0, TYPE_FILE),
            ],
            7,
        );
        let back = DirBlock::parse(&dir.to_block(), crate::format::VERSION_NEWEST);

        assert_eq!(back, dir);
        assert!(back.entries[0].is_named("hello.txt"));
        assert!(!back.entries[0].is_named("hello"));
        assert_eq!(back.entries[1].name_lossy(), "b");
    }

    #[test]
    fn directory_entry_layout_matches_tfs_h() {
        let mut bytes = [0u8; DIR_ENTRY_SIZE];
        DirEntry::new("ab", 5, 3, TYPE_FILE).write_to(&mut bytes);

        assert_eq!(&bytes[..3], b"ab\0");
        assert_eq!(&bytes[28..40], &[5, 0, 0, 0, 3, 0, 0, 0, 1, 0, 0, 0]);
    }

    #[test]
    fn inode_round_trips_and_ignores_stale_slots() {
        let inode = Inode::new(5000, TYPE_FILE, vec![10, 11]);
        let mut block = inode.to_block();

        // Garbage past block_count - what the old C TfsCreate could leave.
        put_u32(&mut block, INODE_HEADER + 2 * 4, 0xDEAD);

        assert_eq!(Inode::parse(&block, crate::format::VERSION_NEWEST), inode);
    }

    #[test]
    fn a_stamped_inode_round_trips_with_its_longer_header() {
        let inode = Inode::new(9000, TYPE_FILE, vec![10, 11, 12]).stamped(0x1_0000_0007);
        let block = inode.to_block();

        assert_eq!(&block[0..4], b"JAFT");
        assert_eq!(&block[16..24], &[7, 0, 0, 0, 1, 0, 0, 0]);
        assert_eq!(&block[24..28], &[10, 0, 0, 0]);
        let back = Inode::parse(&block, crate::format::VERSION_NEWEST);
        assert_eq!(back, inode);
        assert!(back.is_valid() && back.is_stamped() && !back.is_big());
        assert_eq!(STAMPED_BLOCKS, 1018);
    }

    #[test]
    fn an_unstamped_inode_reads_as_stamp_zero_and_keeps_its_slots() {
        let inode = Inode::new(0, TYPE_FILE, (1..=INODE_BLOCKS as u64).collect());
        let back = Inode::parse(&inode.to_block(), crate::format::VERSION_NEWEST);

        assert_eq!((back.stamp, back.slots(), back.is_big()), (0, INODE_BLOCKS, false));
        assert_eq!(back.blocks.len(), INODE_BLOCKS);
    }

    #[test]
    fn a_stamped_inode_past_its_slots_is_a_big_one() {
        let inode = Inode::big(0, TYPE_FILE, STAMPED_BLOCKS as u64 + 1, vec![40]).stamped(3);
        let back = Inode::parse(&inode.to_block(), crate::format::VERSION_NEWEST);

        assert!(back.is_big());
        assert_eq!(back.blocks, [40]);
    }

    #[test]
    fn a_long_name_takes_a_second_slot() {
        let long = "a-name-longer-than-twenty-seven-bytes-up-to-sixty-four.c";
        let full = "x".repeat(OLD_LONG_NAME_MAX);
        let entries = vec![
            DirEntry::new("short", 5, 1, TYPE_FILE),
            DirEntry::new(long, 6, 2, TYPE_FILE),
            DirEntry::new(&"y".repeat(NAME_MAX), 7, 0, TYPE_DIR),
            DirEntry::new(&full, 8, 3, TYPE_FILE),
            DirEntry::new(&"z".repeat(NAME_MAX - 1), 9, 4, TYPE_FILE),
        ];
        assert_eq!(entries.iter().map(DirEntry::slots).collect::<Vec<_>>(), [1, 2, 2, 2, 1]);
        let dir = DirBlock::new(entries.clone(), 0);
        assert_eq!(dir.count, 8, "slots, not entries");
        let block = dir.to_block();
        let second = DIR_HEADER + 2 * DIR_ENTRY_SIZE;
        assert_eq!(&block[second..second + 4], &long.as_bytes()[NAME_MAX..NAME_MAX + 4]);
        assert_eq!(get_u32(&block, second + MORE_NAME), TYPE_MORE);
        let back = DirBlock::parse(&block, crate::format::VERSION_NEWEST);
        assert_eq!(back.entries, entries);
        assert_eq!(back.entries[1].name_lossy(), long);
        assert!(back.entries[3].is_named(&full));
        assert!(!back.entries[3].is_named(&full[..NAME_MAX]), "the first slot alone is not the name");
    }

    #[test]
    fn names_of_up_to_255_bytes_take_up_to_five_version_8_slots() {
        let lengths = [39, 40, 64, 100, 101, 160, 161, 220, 221, LONG_NAME_MAX];
        let entries: Vec<DirEntry> = lengths.iter().enumerate().map(|(i, &n)| DirEntry::new(&"abcdefghij".repeat(26)[..n], i as u64 + 5, n as u64, TYPE_FILE)).collect();
        assert_eq!(entries.iter().map(DirEntry::slots8).collect::<Vec<_>>(), [1, 2, 2, 2, 3, 3, 4, 4, 5, 5]);
        assert_eq!(DIR8_NAME_SLOTS, 5);
        let dir = DirBlock::new8(entries.clone(), 0, 0, None);
        assert_eq!(dir.count, 31);
        let back = DirBlock::parse(&dir.to_block(), crate::format::VERSION_NEWEST);
        assert_eq!(back.entries, entries);
        assert_eq!(back.entries[9].name_bytes().len(), LONG_NAME_MAX);
        // Twelve names of 255 bytes fill a block of 63 slots.
        assert_eq!(DIR8_ENTRIES / DIR8_NAME_SLOTS, 12);
    }

    /// Each entry is parsed where the block's list keeps it (j115-8):
    /// a short name after a long one, or an unused slot after either,
    /// carries nothing of the entry before it.
    #[test]
    fn a_version_8_entry_parsed_in_place_holds_nothing_of_the_one_before() {
        let long = "L".repeat(LONG_NAME_MAX);
        let mut entries = Vec::new();
        for (i, n) in [LONG_NAME_MAX, 3, 100, 39, 0, 41, 1].into_iter().enumerate() {
            entries.push(match n {
                0 => DirEntry::UNUSED,
                n => DirEntry::new(&long[..n], i as u64 + 7, 1000 + i as u64, TYPE_FILE).checked(0x5000 + i as u32),
            });
        }
        let back = DirBlock::parse(&DirBlock::new8(entries.clone(), 0, 0, None).to_block(), crate::format::VERSION_NEWEST);
        assert_eq!(back.entries, entries);
        assert_eq!(back.entries[1].name, DirEntry::new("LLL", 0, 0, 0).name);
        assert_eq!(back.entries[4], DirEntry::UNUSED);
    }

    #[test]
    fn a_name_of_up_to_64_bytes_is_written_as_version_8_wrote_it() {
        // Version 8 put 24 bytes of name in the second slot, NUL padded:
        // the same bytes, so a volume below 17 reads what this writes.
        let name = "x".repeat(OLD_LONG_NAME_MAX);
        let block = DirBlock::new8(vec![DirEntry::new(&name, 9, 1, TYPE_FILE)], 0, 0, None).to_block();
        let second = &block[DIR8_HEADER + DIR8_ENTRY_SIZE..DIR8_HEADER + 2 * DIR8_ENTRY_SIZE];
        assert_eq!(&second[..OLD_LONG_NAME_MAX - NAME8], &name.as_bytes()[NAME8..]);
        assert!(second[OLD_LONG_NAME_MAX - NAME8..MORE_NAME8].iter().all(|&b| b == 0));
        assert_eq!(get_u32(second, MORE_NAME8), TYPE_MORE);
    }

    #[test]
    fn the_features_word_is_read_from_version_17_on() {
        let mut sb = Superblock::new(4096, 1, 2);
        sb.features_word = FEATURE_COPIES;
        for (version, copies) in [(15, false), (16, true), (17, true)] {
            assert_eq!(Superblock { version, ..sb }.copies(), copies, "version {version}");
        }
        assert!(!Superblock { version: 17, features_word: 0, ..sb }.copies());
        // A feature not known: refused, from 17 on only.
        let unknown = Superblock { version: 17, features_word: 4, ..sb }.sealed();
        assert!(!unknown.is_valid());
        assert!(Superblock { version: 16, ..unknown }.sealed().is_valid());
        assert_eq!(max_blocks(17), MAX_BLOCKS17);
        assert_eq!(MAX_BLOCKS17 * BLOCK_SIZE as u64 >> 30, 10912, "about 10.6 TiB");
        assert_eq!((map9_groups(MAP8_CHUNKS_MAX), map9_groups(MAP8_CHUNKS_MAX + 1)), (0, 1));
        assert_eq!(map9_groups(map8_chunks(MAX_BLOCKS17)), MAP8_CHUNKS_MAX);
    }

    #[test]
    fn user_slots_are_known_from_version_21_and_only_on_an_encrypted_volume() {
        // (The newest version an encrypted volume may be: 26 is never
        // encrypted.)
        let sb = Superblock { version: VERSION_SOCKETS, ..Superblock::new(4096, 1, 2) };
        let with = |features: u32| Superblock { features_word: features, ..sb }.sealed();
        let encrypted = FEATURE_ENCRYPTED | FEATURE_VOLUME_ID;
        assert!(with(encrypted | FEATURE_USER_SLOTS).is_valid());
        assert!(!Superblock { version: VERSION_BIG, ..with(encrypted) }.sealed().is_valid(), "version 26 is never encrypted");
        assert!(!with(FEATURE_USER_SLOTS).is_valid(), "user slots on a plain volume");
        assert!(!with(FEATURE_VOLUME_ID | FEATURE_USER_SLOTS).is_valid());
        // Version 20 knows neither encryption nor user slots.
        assert!(!Superblock { version: 20, ..with(FEATURE_VOLUME_ID | FEATURE_USER_SLOTS) }.sealed().is_valid());
        assert_eq!(features_of(20) & FEATURE_USER_SLOTS, 0);
        assert_ne!(features_of(21) & FEATURE_USER_SLOTS, 0);
    }

    #[test]
    fn short_names_are_laid_out_as_before() {
        let entries: Vec<DirEntry> = (0..DIR_ENTRIES as u32).map(|n| DirEntry::new(&format!("f{n}"), u64::from(n) + 3, u64::from(n), TYPE_FILE)).collect();
        let block = DirBlock::new(entries, 0).to_block();
        for n in 0..DIR_ENTRIES {
            let at = DIR_HEADER + n * DIR_ENTRY_SIZE;
            let name = format!("f{n}");
            assert_eq!(&block[at..at + name.len() + 1], format!("{name}\0").as_bytes());
            assert_eq!(get_u32(&block, at + 28), n as u32 + 3);
        }
    }

    #[test]
    fn a_second_slot_alone_is_an_unused_one() {
        let mut block = DirBlock::new(vec![DirEntry::new("a", 5, 0, TYPE_FILE), DirEntry::new("b", 6, 0, TYPE_FILE)], 0).to_block();
        put_u32(&mut block, DIR_HEADER + MORE_NAME, TYPE_MORE);
        let dir = DirBlock::parse(&block, crate::format::VERSION_NEWEST);
        assert_eq!(dir.entries.len(), 2);
        assert_eq!(dir.entries[0].inode, 0);
        assert!(dir.entries[1].is_named("b"));
    }

    #[test]
    fn a_corrupt_count_is_clamped_not_trusted() {
        let mut block = DirBlock::new(vec![], 0).to_block();
        put_u32(&mut block, 4, 1_000_000);

        let dir = DirBlock::parse(&block, crate::format::VERSION_NEWEST);
        assert_eq!(dir.count, 1_000_000);
        assert_eq!(dir.entries.len(), DIR_ENTRIES);
    }

    // ---- version 8 ----

    #[test]
    fn a_version_8_superblock_round_trips_and_is_checked() {
        let mut sb = Superblock::new(5000, 9, 77);
        sb.version = VERSION_CHECKSUMS;
        sb.map_word = 88;
        sb.root_check = 0xDEAD_BEEF;
        sb.map_check = 0x1234_5678;
        let sb = sb.sealed();
        let block = sb.to_block();
        assert!(Superblock::block_is_valid(&block));
        assert_eq!(Superblock::parse(&block), sb);
        assert_eq!(get_u64(&block, SUPER_SIZE), 77, "the root again, as u64");
        // A flipped bit anywhere in the 72 bytes: refused.
        for at in [SUPER_SIZE + 2, SUPER_SIZE + 9, SUPER8_SIZE - 5, SUPER8_SIZE - 1] {
            let mut bad = block;
            bad[at] ^= 1;
            assert!(!Superblock::block_is_valid(&bad), "byte {at}");
        }
        // The u64 copies must agree with the old fields.
        let mut lying = block;
        put_u64(&mut lying, SUPER_SIZE + 2 * POINTER, 6000);
        let check = block_check(&lying[..SUPER8_SIZE - 4]);
        put_u32(&mut lying, SUPER8_SIZE - 4, check);
        assert!(!Superblock::block_is_valid(&lying));
        // Bigger than version 7 allowed, up to MAX_BLOCKS8.
        let mut big = Superblock::new(MAX_BLOCKS8, 1, 2);
        big.version = VERSION_CHECKSUMS;
        assert!(Superblock::block_is_valid(&big.sealed().to_block()));
        big.version = VERSION_FREE_MAP;
        assert!(!big.sealed().is_valid(), "past MAX_BLOCKS at version 7");
    }

    #[test]
    fn a_version_8_directory_block_round_trips() {
        let long = "a-name-of-sixty-four-bytes-long-enough-for-two-slots-here-12345";
        let entries = vec![
            DirEntry::new("short", 10, 5_000_000_000, TYPE_FILE).checked(0xAAAA_0001),
            DirEntry::new(long, 11, 0, TYPE_DIR).checked(0xAAAA_0002),
            DirEntry::new(&"x".repeat(39), 12, 1, TYPE_SYMLINK).checked(3),
            DirEntry::new(&"y".repeat(40), 13, 2, TYPE_FILE).checked(4),
        ];
        let meta = Meta { owner: 1000, group: 100, mode: 0o750, changed: 123, accessed: 0, key: 1001 };
        let dir = DirBlock::new8(entries.clone(), 99, 0xBEEF, Some(DirMeta { meta, modified: 456, attributes: (77, 0xA77A) }));
        assert_eq!(dir.count, 1 + 2 + 1 + 2);
        let block = dir.to_block();
        let back = DirBlock::parse(&block, crate::format::VERSION_NEWEST);
        assert_eq!(back.entries, entries);
        let kept = Some(DirMeta { meta, modified: 456, attributes: (77, 0xA77A) });
        assert_eq!((back.next, back.next_check, back.meta), (99, 0xBEEF, kept));
        assert_eq!(dir_meta(&block, crate::format::VERSION_NEWEST), kept);
        // (Version 23: the attribute block in the block's last 8 bytes.)
        assert_eq!((get_u32(&block, DIR8_ATTRIBUTES_AT), get_u32(&block, BLOCK_SIZE - 4)), (77, 0xA77A));
        // Full: 63 short names fit, one more does not.
        let full: Vec<DirEntry> = (0..DIR8_ENTRIES as u32).map(|n| DirEntry::new(&format!("f{n}"), u64::from(n) + 3, 0, TYPE_FILE)).collect();
        let block = DirBlock::new8(full.clone(), 0, 0, None).to_block();
        assert_eq!(DirBlock::parse(&block, crate::format::VERSION_NEWEST).entries, full);
        assert_eq!(DirBlock::capacity(MAGIC_DIR8), 63);
    }

    #[test]
    fn a_version_8_inode_round_trips() {
        let meta = Meta { owner: 7, group: 8, mode: 0o600, changed: 9, accessed: 10, key: 65535 };
        // Direct, one level of index, two levels.
        for (count, depth) in [(5u64, 0u16), (INODE8_POINTERS as u64 + 1, 1), (INODE8_POINTERS as u64 * INDEX8_POINTERS as u64 + 1, 2)] {
            let pointers: Vec<(u64, u32)> = (0..Inode::pointers8(count, depth) as u32).map(|n| (100 + u64::from(n), 0x5000 + n)).collect();
            let inode = Inode::new8(count * 4096, TYPE_FILE, count, depth, pointers, meta, 11, 12);
            let back = Inode::parse(&inode.to_block(), crate::format::VERSION_NEWEST);
            assert_eq!(back, inode, "{count} blocks at depth {depth}");
            assert_eq!(back.is_big(), depth > 0);
        }
        // A size past 4 GiB.
        let big = Inode::new8(6 << 30, TYPE_FILE, 0, 0, Vec::new(), meta, 1, 2);
        assert_eq!(Inode::parse(&big.to_block(), crate::format::VERSION_NEWEST).size, 6 << 30);
        // A symbolic link: its target inside.
        let link = Inode::symlink(b"../somewhere/else", Meta::new(MODE_SYMLINK), 3, 4);
        let back = Inode::parse(&link.to_block(), crate::format::VERSION_NEWEST);
        assert_eq!((back.kind, back.target.as_slice(), back.size), (TYPE_SYMLINK, &b"../somewhere/else"[..], 17));
        assert!(back.is_valid() && back.is_timed() && back.is_stamped());
    }

    #[test]
    fn the_block_check_is_partitions_crc32() {
        assert_eq!(block_check(b"123456789"), 0xCBF4_3926);
        let block: Vec<u8> = (0..BLOCK_SIZE).map(|i| (i * 7 + i / 13) as u8).collect();
        assert_eq!(block_check(&block), crate::partition::crc32(&block));
        assert_eq!(block_check(&empty_block()), crate::partition::crc32(&empty_block()));
    }

    /// Sixteen bytes at a time (smallfiles-1) gives the same sum as a bit
    /// at a time for every length - the tail of fewer than sixteen bytes
    /// included - and wherever the bytes start.
    #[test]
    fn the_block_check_is_the_same_at_every_length_and_start() {
        let bytes: Vec<u8> = (0..300u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        for start in 0..9 {
            for end in start..bytes.len() {
                assert_eq!(block_check(&bytes[start..end]), crate::partition::crc32(&bytes[start..end]), "bytes {start}..{end}");
            }
        }
        assert_eq!(block_check(&[]), 0);
    }

    #[test]
    fn pointers_and_the_map_of_version_8() {
        let mut bytes = [0u8; 24];
        put_pointer(&mut bytes, 4, 0xFFFF_FFF0, 0x0BAD_F00D);
        assert_eq!(get_pointer(&bytes, 4, VERSION_SOCKETS), Some((0xFFFF_FFF0, 0x0BAD_F00D)));
        put_u64(&mut bytes, 4, 1 << 40);
        assert_eq!(get_pointer(&bytes, 4, VERSION_SOCKETS), None, "past u32 below version 26: no volume there reaches it");
        assert_eq!(get_pointer(&bytes, 4, VERSION_BIG), Some((1 << 40, 0x0BAD_F00D)), "any u64 from version 26 on");
        put_u64(&mut bytes, 4, u64::MAX);
        assert_eq!(get_pointer(&bytes, 4, VERSION_BIG), Some((u64::MAX, 0x0BAD_F00D)), "past the volume's end is the reader's check");
        assert_eq!(map8_chunks(INLINE8_BITS as u64), 0);
        assert_eq!(map8_chunks(INLINE8_BITS as u64 + 1), 1);
        assert_eq!(map8_chunks(MAX_BLOCKS8), MAP8_CHUNKS_MAX);
        assert_eq!(map8_range(2), ((INLINE8_BITS + MAP_BITS) as u64, MAP_BITS as u64));
        // About 32 GiB.
        assert_eq!(MAX_BLOCKS8 * BLOCK_SIZE as u64 >> 30, 32);
    }

    #[test]
    fn attributes_round_trip_in_one_block() {
        let list = vec![
            Attribute::new("MAIL:from", attribute_type::STRING, b"alice"),
            Attribute::new("empty", attribute_type::RAW, b""),
            Attribute::new("rating", attribute_type::INT32, &4i32.to_le_bytes()),
        ];
        let block = attributes_block(&list).unwrap();
        assert_eq!(get_u32(&block, 0), MAGIC_ATTRIBUTES);
        assert_eq!(parse_attributes(&block).unwrap(), list);
        assert_eq!(parse_attributes(&attributes_block(&[]).unwrap()).unwrap(), vec![]);
    }

    #[test]
    fn attributes_that_do_not_fit_are_refused_and_the_largest_fits() {
        let one = vec![Attribute::new("x", attribute_type::RAW, &[7u8; ATTRIBUTE_VALUE_MAX8])];
        assert_eq!(parse_attributes(&attributes_block(&one).unwrap()).unwrap(), one);
        let over = vec![Attribute::new("xy", attribute_type::RAW, &[7u8; ATTRIBUTE_VALUE_MAX8])];
        assert!(attributes_block(&over).is_none());
        assert!(attributes_fit(&over), "a big list holds it (version 24)");
    }

    /// Bytes in which no block repeats another.
    fn unrepeating(len: usize, seed: u32) -> Vec<u8> {
        let mut x = seed.wrapping_mul(2_654_435_761) | 1;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                x as u8
            })
            .collect()
    }

    /// A big list's blocks, the first naming the others as blocks 100 on.
    fn big_list(list: &[Attribute]) -> (Block, Vec<Block>, Vec<(u64, u32)>) {
        let (mut first, more) = big_attributes_blocks(list).unwrap();
        let pointers: Vec<(u64, u32)> = (0..more.len()).map(|i| (100 + i as u64, block_check(&more[i]))).collect();
        put_big_attributes_more(&mut first, &pointers);
        (first, more, pointers)
    }

    #[test]
    fn a_big_list_round_trips_across_its_blocks_at_each_boundary() {
        let here = BLOCK_SIZE - BIG_ATTRIBUTES_FIRST;
        assert_eq!(here, 3888);
        assert_eq!(ATTRIBUTES_ROOM_BIG, 3888 + 16 * 4096);
        // One attribute, a name of a byte: the list is 9 bytes and its
        // value. Either side of the first more block being full, and the
        // longest value.
        let full = here + BLOCK_SIZE - ATTRIBUTE_HEAD - 1;
        for (len, more) in [(ATTRIBUTE_VALUE_MAX8 + 1, 1), (full, 1), (full + 1, 2), (ATTRIBUTE_VALUE_MAX, 16)] {
            let list = &[Attribute::new("x", attribute_type::RAW, &unrepeating(len, len as u32))][..];
            assert!(attributes_block(list).is_none(), "{len}");
            let (first, blocks, pointers) = big_list(list);
            assert_eq!(blocks.len(), more, "{len}");
            assert_eq!(get_u32(&first, 0), MAGIC_BIG_ATTRIBUTES);
            assert_eq!(big_attributes_more(&first, crate::format::VERSION_NEWEST).unwrap().unwrap(), pointers);
            assert_eq!(parse_big_attributes(&first, &blocks, crate::format::VERSION_NEWEST).unwrap(), list, "{len}");
            // Its more blocks in another order: not the list.
            if blocks.len() > 1 {
                let mut swapped = blocks.clone();
                swapped.swap(0, 1);
                assert_ne!(parse_big_attributes(&first, &swapped, crate::format::VERSION_NEWEST).ok().as_deref(), Some(list), "{len}");
            }
        }
        // Several attributes, one straddling the first block's end.
        let list = vec![
            Attribute::new("a", attribute_type::STRING, &unrepeating(3000, 1)),
            Attribute::new("b", attribute_type::INT32, &7i32.to_le_bytes()),
            Attribute::new("c", attribute_type::RAW, &unrepeating(9000, 2)),
        ];
        let (first, blocks, _) = big_list(&list);
        assert_eq!(parse_big_attributes(&first, &blocks, crate::format::VERSION_NEWEST).unwrap(), list);
        // All the room: two values of 69424 bytes in all.
        let rest = ATTRIBUTES_ROOM_BIG - (ATTRIBUTE_HEAD + 1 + ATTRIBUTE_VALUE_MAX) - ATTRIBUTE_HEAD - 1;
        let mut list = vec![Attribute::new("x", attribute_type::RAW, &unrepeating(ATTRIBUTE_VALUE_MAX, 3)), Attribute::new("y", attribute_type::RAW, &unrepeating(rest, 4))];
        let (first, blocks, _) = big_list(&list);
        assert_eq!(blocks.len(), ATTRIBUTE_MORE_MAX);
        assert_eq!(parse_big_attributes(&first, &blocks, crate::format::VERSION_NEWEST).unwrap(), list);
        list[1].value.push(0);
        assert!(!attributes_fit(&list));
        assert!(big_attributes_blocks(&list).is_none());
        // Names past one block's room, however short the values.
        let names: Vec<Attribute> = (0..16u8).map(|i| Attribute::new(&alloc::format!("{i:0>255}"), attribute_type::RAW, b"")).collect();
        assert!(!attributes_fit(&names));
        assert!(attributes_fit(&names[..15]));
    }

    #[test]
    fn a_damaged_big_list_is_refused() {
        let list = vec![Attribute::new("x", attribute_type::RAW, &unrepeating(10_000, 5))];
        let (first, blocks, _) = big_list(&list);
        assert!(big_attributes_more(&attributes_block(&[]).unwrap(), crate::format::VERSION_NEWEST).is_none(), "a JAA8 is no big list");
        assert!(parse_big_attributes(&first, &blocks[..1], crate::format::VERSION_NEWEST).is_err(), "a block short");
        let mut count = first;
        put_u32(&mut count, 12, 3);
        assert!(big_attributes_more(&count, crate::format::VERSION_NEWEST).unwrap().is_err(), "more blocks than its length needs");
        let mut many = first;
        put_u32(&mut many, 12, ATTRIBUTE_MORE_MAX as u32 + 1);
        put_u32(&mut many, 8, ATTRIBUTES_ROOM_BIG as u32 + BLOCK_SIZE as u32);
        assert!(big_attributes_more(&many, crate::format::VERSION_NEWEST).unwrap().is_err());
        let mut small = first;
        put_u32(&mut small, 8, (BLOCK_SIZE - BIG_ATTRIBUTES_FIRST) as u32);
        assert!(big_attributes_more(&small, crate::format::VERSION_NEWEST).unwrap().is_err(), "a list one block holds");
        let mut short = first;
        put_u32(&mut short, 8, 10_000);
        assert!(parse_big_attributes(&short, &blocks, crate::format::VERSION_NEWEST).is_err(), "a length its attribute runs past");
        let mut none = first;
        put_pointer(&mut none, BIG_ATTRIBUTES_HEADER, 0, 0);
        assert!(big_attributes_more(&none, crate::format::VERSION_NEWEST).unwrap().is_err(), "a pointer to no block");
        let mut counted = first;
        put_u32(&mut counted, 4, 2);
        assert!(parse_big_attributes(&counted, &blocks, crate::format::VERSION_NEWEST).is_err(), "two attributes said, one there");
        assert!(parse_attributes(&first).is_err(), "a big list is not read as one block");
    }

    #[test]
    fn a_damaged_attribute_block_is_refused() {
        let list = vec![Attribute::new("a", attribute_type::RAW, b"1"), Attribute::new("b", attribute_type::RAW, b"2")];
        let good = attributes_block(&list).unwrap();
        let mut other = good;
        put_u32(&mut other, 0, MAGIC_INODE8);
        assert!(parse_attributes(&other).is_err());
        let mut long = good;
        put_u32(&mut long, ATTRIBUTES_HEADER + 4, 1 | 0xFFFF << 16);
        assert!(parse_attributes(&long).is_err());
        let mut twice = good;
        twice[ATTRIBUTES_HEADER + ATTRIBUTE_HEAD + 1 + 1 + ATTRIBUTE_HEAD] = b'a';
        assert!(parse_attributes(&twice).is_err(), "two of one name");
        let mut nul = good;
        nul[ATTRIBUTES_HEADER + ATTRIBUTE_HEAD] = 0;
        assert!(parse_attributes(&nul).is_err());
    }

    #[test]
    fn names_and_values_are_checked_against_their_types() {
        assert!(valid_attribute_name("Audio:artist"));
        assert!(!valid_attribute_name(""));
        assert!(!valid_attribute_name("a\0b"));
        assert!(!valid_attribute_name(&"n".repeat(ATTRIBUTE_NAME_MAX + 1)));
        assert!(valid_attribute_value(attribute_type::INT32, 4));
        assert!(!valid_attribute_value(attribute_type::INT32, 8));
        assert!(valid_attribute_value(attribute_type::STRING, 100));
        assert!(!valid_attribute_value(attribute_type::RAW, ATTRIBUTE_VALUE_MAX + 1));
        assert_eq!(attribute_type::STRING.to_be_bytes(), *b"CSTR");
    }

    #[test]
    fn a_version_8_inode_keeps_its_attribute_block() {
        let mut inode = Inode::new8(10, TYPE_FILE, 1, 0, vec![(9, 0x1234)], Meta::new(MODE_FILE), 1, 2);
        inode.attributes = (77, 0xABCD);
        let block = inode.to_block();
        assert_eq!(get_u32(&block, INODE8_ATTRIBUTES_AT), 77);
        assert_eq!(Inode::parse(&block, crate::format::VERSION_NEWEST), inode);
        let mut link = Inode::symlink(b"target", Meta::new(MODE_SYMLINK), 3, 4);
        link.attributes = (5, 6);
        assert_eq!(Inode::parse(&link.to_block(), crate::format::VERSION_NEWEST), link);
    }

    #[test]
    fn an_index_or_names_map_that_is_not_one_is_refused_and_says_why() {
        use attribute_type::*;
        let mut index = Index::new("rating", INT32);
        index.insert(index_key(INT32, &5i32.to_le_bytes()).unwrap(), 7);
        index.insert(index_key(INT32, &9i32.to_le_bytes()).unwrap(), 3);
        let good = index.to_bytes();
        assert_eq!(Index::parse(&good), Ok(index.clone()));
        let refused = |bytes: &[u8], why: &str| {
            let error = Index::parse(bytes).unwrap_err();
            assert!(error.contains(why), "{error}");
        };
        let mut bad = good.clone();
        bad[0] ^= 1;
        refused(&bad, "not an index");
        let mut bad = good.clone();
        bad[4..8].copy_from_slice(&RAW.to_le_bytes());
        refused(&bad, "not indexed");
        let mut bad = good.clone();
        bad[10] = 0;
        refused(&bad, "name is not one");
        let mut bad = good.clone();
        bad.push(0);
        refused(&bad, "1 bytes after");
        // A key as long as no INT32's is, and a record of file 0.
        let header = 4 + 4 + 2 + 6 + 4;
        let mut bad = good.clone();
        bad[header..header + 2].copy_from_slice(&3u16.to_le_bytes());
        assert!(Index::parse(&bad).is_err());
        let mut bad = good.clone();
        bad[header + 2 + 4..header + 2 + 4 + 4].copy_from_slice(&0u32.to_le_bytes());
        refused(&bad, "cannot hold");
        // The two records swapped.
        let (first, second) = (header..header + 10, header + 10..header + 20);
        let mut bad = good.clone();
        bad[first.clone()].copy_from_slice(&good[second.clone()]);
        bad[second].copy_from_slice(&good[first]);
        refused(&bad, "out of order");
        assert_eq!(Index::parse_header(&good).map(|i| (i.name, i.kind)), Ok((String::from("rating"), INT32)));

        let mut names = Names::default();
        names.insert(3, "a/b");
        names.insert(7, "c");
        let good = names.to_bytes();
        assert_eq!(Names::parse(&good), Ok(names));
        let refused = |bytes: &[u8], why: &str| {
            let error = Names::parse(bytes).unwrap_err();
            assert!(error.contains(why), "{error}");
        };
        let mut bad = good.clone();
        bad[0] ^= 1;
        refused(&bad, "not a names map");
        let mut bad = good.clone();
        bad.extend_from_slice(b"xy");
        refused(&bad, "2 bytes after");
        let mut bad = good.clone();
        bad[8..12].copy_from_slice(&0u32.to_le_bytes());
        refused(&bad, "cannot be");
        let mut bad = good.clone();
        bad[8..12].copy_from_slice(&9u32.to_le_bytes());
        refused(&bad, "out of order");
    }

    #[test]
    fn a_type_is_named_and_a_name_is_a_type() {
        use attribute_type::*;
        for (name, kind) in NAMES {
            assert_eq!((named(name), name_of(kind)), (Some(kind), String::from(name)));
        }
        assert_eq!(named("no such type"), None);
        assert_eq!(name_of(u32::from_be_bytes(*b"AB\x01C")), "AB?C");
        assert_eq!(index_key(BOOL, &[1]), Some(alloc::vec![1]));
    }

    // ---- version 26 (fs-pool-1) ---------------------------------------

    /// The test switch (`HighWindow`), for as long as this lives.
    struct Window(Option<HighWindow>);

    impl Drop for Window {
        fn drop(&mut self) {
            set_high_window(self.0.take());
        }
    }

    fn window(from: u64, to: u64) -> Window {
        Window(set_high_window(Some(HighWindow { from, to })))
    }

    #[test]
    fn a_record_past_u32_is_a_tfc2_and_one_below_stays_a_tfcr() {
        let _window = window(1000, 1 << 40);
        let narrow = CommitRecord { generation: (1 << 32) + 9, blocks: vec![(10, 1), (999, 2)] };
        let block = narrow.to_block();
        assert_eq!(get_u32(&block, 0), RECORD_MAGIC);
        let read = CommitRecord::parse(&block, VERSION_BIG).unwrap();
        assert_eq!(read.blocks, narrow.blocks);
        // A TFCR keeps the generation's low word: believed for it alone.
        assert!(read.is_for((1 << 32) + 9) && read.is_for(9) && !read.is_for(10));
        let wide = CommitRecord { generation: (1 << 32) + 9, blocks: vec![(10, 1), (1000, 2), (1500, 3)] };
        let block = wide.to_block();
        assert_eq!(get_u32(&block, 0), RECORD_MAGIC2);
        assert_eq!(get_u64(&block, RECORD2_HEADER + 12), 1 << 40, "on the disk past u32");
        let read = CommitRecord::parse(&block, VERSION_BIG).unwrap();
        assert_eq!(read.blocks, wide.blocks);
        assert!(read.is_for((1 << 32) + 9) && !read.is_for(9), "a TFC2 compared whole");
        assert!(CommitRecord::parse(&block, VERSION_SOCKETS).is_none(), "no TFC2 below 26");
        // Its CRC covers it.
        let mut bad = block;
        bad[RECORD2_HEADER + 3] ^= 1;
        assert!(CommitRecord::parse(&bad, VERSION_BIG).is_none());
        // A TFC2 of blocks all below u32 is in no form a writer makes.
        let mut narrow2 = empty_block();
        put_u32(&mut narrow2, 0, RECORD_MAGIC2);
        put_u64(&mut narrow2, 4, 9);
        put_u32(&mut narrow2, 12, 1);
        put_pointer(&mut narrow2, RECORD2_HEADER, 10, 1);
        let crc = block_check(&narrow2[..BLOCK_SIZE - 4]);
        put_u32(&mut narrow2, BLOCK_SIZE - 4, crc);
        assert!(CommitRecord::parse(&narrow2, VERSION_BIG).is_none());
        // What fits each: 510 narrow, 339 wide.
        assert!(CommitRecord::fits(&vec![(1000, 0); RECORD_MAX2]) && !CommitRecord::fits(&vec![(1000, 0); RECORD_MAX2 + 1]));
        assert!(CommitRecord::fits(&vec![(999, 0); RECORD_MAX]) && !CommitRecord::fits(&vec![(999, 0); RECORD_MAX + 1]));
        let full = CommitRecord { generation: 1, blocks: (0..RECORD_MAX2 as u64).map(|n| (1000 + n, n as u32)).collect() };
        assert_eq!(CommitRecord::parse(&full.to_block(), VERSION_BIG).unwrap().blocks, full.blocks);
    }

    #[test]
    fn an_inode_whose_attribute_block_is_past_u32_is_a_jai9() {
        let _window = window(1000, (1 << 32) + 5);
        let meta = Meta::new(MODE_FILE);
        let pointers: Vec<(u64, u32)> = (0..INODE8_POINTERS as u64).map(|n| (2000 + n, n as u32)).collect();
        for (attributes, magic) in [((999, 7), MAGIC_INODE8), ((1000, 7), MAGIC_INODE9)] {
            for depth in 0..=4u16 {
                let count = if depth == 0 { INODE8_POINTERS as u64 } else { Inode::reach8(depth - 1) + 1 };
                let pointers = pointers[..Inode::pointers8(count, depth)].to_vec();
                let inode = Inode { attributes, ..Inode::new8(count * 4096, TYPE_FILE, count, depth, pointers.clone(), meta, 3, 4) };
                let block = inode.to_block();
                assert_eq!(get_u32(&block, 0), magic);
                let read = Inode::parse(&block, VERSION_BIG);
                assert!(read.is_valid() && read.is_v8());
                assert_eq!((read.attributes, read.depth, read.block_count), (attributes, depth, count));
                assert_eq!(read.blocks, pointers.iter().map(|p| p.0).collect::<Vec<u64>>());
                // Levels three and four, and JAI9, are no inode's below 26.
                let below = Inode::parse(&block, VERSION_SOCKETS);
                if magic == MAGIC_INODE9 {
                    assert!(!below.is_valid());
                } else if depth > max_depth(VERSION_SOCKETS) {
                    // Kept as it says, for the readers to refuse as damage.
                    assert_eq!(below.depth, depth);
                }
            }
        }
        // A link's target and an inline file: 4012 bytes in a JAI9.
        let link = Inode { attributes: (1000, 1), target: vec![b'x'; INLINE_MAX9], ..Inode::new8(INLINE_MAX9 as u64, TYPE_SYMLINK, 0, 0, Vec::new(), meta, 0, 0) };
        let read = Inode::parse(&link.to_block(), VERSION_BIG);
        assert_eq!((read.target.len(), read.attributes), (INLINE_MAX9, (1000, 1)));
        assert_eq!(Inode::room8(1000), INLINE_MAX9);
        assert_eq!(Inode::room8(999), INLINE_MAX);
    }

    #[test]
    fn a_directory_whose_attribute_block_is_past_u32_is_a_jaf9_of_62_slots() {
        let _window = window(1000, 1 << 48);
        let dir = DirMeta { attributes: (1234, 9), ..DirMeta::new(Meta::new(MODE_DIR), 5) };
        let entries: Vec<DirEntry> = (0..DIR9_ENTRIES).map(|i| DirEntry::new(&format!("f{i}"), 2000 + i as u64, 0, TYPE_FILE)).collect();
        let block = DirBlock::new8(entries.clone(), 1500, 4, Some(dir)).to_block();
        assert_eq!(get_u32(&block, 0), MAGIC_DIR9);
        let read = DirBlock::parse(&block, VERSION_BIG);
        assert_eq!(read.magic, MAGIC_DIR8, "read as a version-8 block");
        assert_eq!(read.entries.iter().filter(|e| e.inode != 0).count(), DIR9_ENTRIES);
        assert_eq!((read.next, read.meta.unwrap().attributes), (1500, (1234, 9)));
        assert_eq!(dir_meta(&block, VERSION_BIG).unwrap().attributes, (1234, 9));
        assert_ne!(DirBlock::parse(&block, VERSION_SOCKETS).magic, MAGIC_DIR8, "no directory block below 26");
        assert_eq!(DirBlock::capacity8(Some(&dir)), DIR9_ENTRIES);
        assert_eq!(DirBlock::capacity8(Some(&DirMeta { attributes: (999, 9), ..dir })), DIR8_ENTRIES);
        // Its 63rd slot is no room of a JAF9's.
        let mut full = entries;
        full.push(DirEntry::new("one-more", 3000, 0, TYPE_FILE));
        assert!(!dir_meta_fits(&DirBlock::new8(full, 0, 0, Some(DirMeta { attributes: (999, 9), ..dir })).to_block(), &dir));
        // A hashed directory's index: JAH9.
        let mut index = empty_block();
        put_u32(&mut index, 0, HASH_MAGIC8);
        put_u32(&mut index, 4, 256);
        put_dir_meta(&mut index, &dir);
        assert_eq!(get_u32(&index, 0), HASH_MAGIC9);
        assert_eq!(dir_meta(&index, VERSION_BIG).unwrap().attributes, (1234, 9));
        assert!(is_hash8(HASH_MAGIC9, VERSION_BIG) && !is_hash8(HASH_MAGIC9, VERSION_SOCKETS));
    }
}
