//! `tfstool dump`: print what is actually on disk.
//!
//! Deliberately independent of `Volume`. It walks the raw blocks - with
//! `taajfs::check`'s walker, which believes nothing it has not checked -
//! and reports what it finds, damage included, instead of refusing to
//! mount. A bug in `Volume` then shows up as a disagreement between the
//! dump and `ls`, rather than being reproduced identically by both.
//!
//! For a volume without directories, the output matches the C tool's
//! `dump` line for line, so the two can be compared with `diff`. A
//! directory in a directory is shown indented under its name. Every
//! layout is read, version 1 to 8; what version 8 adds - checks, owners
//! and modes, holes, symbolic links - is printed after what the older
//! layouts print, on the same lines, so what scripts look for (` stamp
//! N`, the closing count) is where it always was.

use std::io::{self, Write};

use crate::device::BlockDevice;
use crate::format::{empty_block, get_u32, wide, CommitRecord, Meta, Superblock, MAGIC, RECORD_MAGIC2, SUPER_A, SUPER_B, TYPE_SOCKET, TYPE_SYMLINK, VERSION};
use taajfs::check::{read_map, Event, Kind, Walker};

/// A directory's or a file's version-8 metadata, as a dump shows it.
fn meta_text(meta: &Meta) -> String {
    format!("  mode {:04o}  owner {}:{}", meta.mode, meta.owner, meta.group)
}

/// Writes the report to `out` - stdout in the tool, a Vec<u8> in tests.
/// Returns whether the volume is healthy: it mounts, and nothing in it
/// is damaged (a block that is not what was written, a loop, a block
/// that is not what its parent says it is) or at risk (a block in use
/// that the free map says is free).
///
/// `W: Write` is the same idea as `BlockDevice`: anything that accepts
/// bytes will do.
pub fn dump<D: BlockDevice, W: Write>(device: &mut D, out: &mut W) -> io::Result<bool> {
    let mut block = empty_block();

    writeln!(out, "superblocks:")?;
    for (slot, letter) in [(SUPER_A, 'A'), (SUPER_B, 'B')] {
        device.read_block(slot, &mut block).map_err(io::Error::other)?;
        let sb = Superblock::parse(&block);
        // Version 8's 36 more bytes count too.
        let valid = Superblock::block_is_valid(&block);

        write!(out, "  slot {letter}: {}", if valid { "valid  " } else { "INVALID" })?;
        if sb.magic == MAGIC {
            write!(out, "  generation {:<6} root block {:<6} total {}", sb.generation, sb.root_dir, sb.total_blocks)?;
            if !valid {
                write!(out, "   (checksum {:08x}, computed {:08x})", sb.checksum, sb.compute_checksum())?;
            }
        }
        writeln!(out)?;
        // A system disk's user slots (K109): where the slot block this
        // superblock names is - as it says, before any key checks it.
        if let Some(binding) = valid.then(|| taajfs::seal::user_slot_binding(&block)).flatten() {
            writeln!(
                out,
                "          user slot block at {} (places {} and {}), generation {}",
                binding.place(),
                binding.places[0],
                binding.places[1],
                binding.generation
            )?;
        }
    }

    // The live slot as a mount takes it, as fsck does (taajfs::check::
    // slots): the newer valid one only if its commit's record holds
    // (version 22, j115-3), the older one if not. Not the newer by
    // generation alone: a power cut in the middle of a commit leaves its
    // superblock on the disk before its tree (one flush, written in block
    // order), and that volume is whole - mounted from the slot before.
    // And not one whose root or free map a mount cannot read, if the
    // other reads (taajfs-fallback-1).
    let Ok((slots, live_index, fallen_back)) = taajfs::check::slots_why(device) else {
        writeln!(out, "\nno valid superblock - the volume is unmountable")?;
        return Ok(false);
    };
    let (letter, live) = (slots[live_index].letter, slots[live_index].sb.expect("the live slot is valid"));
    writeln!(out, "\nlive: slot {letter}, generation {}", live.generation)?;
    let other = &slots[1 - live_index];
    if let Some(why) = fallen_back {
        writeln!(out, "fell back: {why}")?;
    } else if let Some(sb) = other.sb.filter(|sb| sb.generation > live.generation) {
        writeln!(
            out,
            "passed over: slot {}, generation {}: its commit's record does not hold (cut short by a power cut, or a block it wrote damaged since)",
            other.letter, sb.generation
        )?;
    }

    if live.version != VERSION {
        let holds = match live.version {
            2 => "directories",
            3 => "directories and big files",
            4 => "directories, big files and change stamps",
            5 => "directories, big files, change stamps and names of up to 64 bytes",
            6 => "directories, big files, change stamps, long names and file times",
            7 => "directories, big files, change stamps, long names, file times and a free map",
            8 => "directories, big files, change stamps, long names, file times, a free map, checksums, owners and modes, and symbolic links",
            9 => "directories, big files, change stamps, long names, file times, a free map, checksums, owners and modes, symbolic links, and hard links",
            10 => "directories, big files, change stamps, long names, file times, a free map, checksums, owners and modes, symbolic links, hard links, and attributes",
            11..=14 => "directories, big files, change stamps, long names, file times, a free map, checksums, owners and modes, symbolic links, hard links, attributes, and indexes of them",
            15 => "directories, big files, change stamps, long names, file times, a free map, checksums, owners and modes, symbolic links, hard links, attributes, indexes of them, and snapshots",
            16 => "directories, big files, change stamps, long names, file times, a free map, checksums, owners and modes, symbolic links, hard links, attributes, indexes of them, snapshots, and a copy of every metadata block",
            19 => "directories, big files, change stamps, names of up to 255 bytes, file times, a free map of two levels, checksums, owners and modes, symbolic links, hard links, attributes, indexes of them, snapshots, and - if its features say so - a copy of every metadata block, quotas, compressed files and small files in their inodes",
            18 => "directories, big files, change stamps, names of up to 255 bytes, file times, a free map of two levels, checksums, owners and modes, symbolic links, hard links, attributes, indexes of them, snapshots, and - if its features say so - a copy of every metadata block, quotas and compressed files",
            17 => "directories, big files, change stamps, names of up to 255 bytes, file times, a free map of two levels, checksums, owners and modes, symbolic links, hard links, attributes, indexes of them, snapshots, and a copy of every metadata block if its features say so",
            20 => "directories, big files, change stamps, names of up to 255 bytes, file times, a free map of two levels, checksums, owners and modes, symbolic links, hard links, attributes, indexes of them, snapshots, and - if its features say so - a copy of every metadata block, quotas, compressed files, small files in their inodes and a volume id",
            21 => "directories, big files, change stamps, names of up to 255 bytes, file times, a free map of two levels, checksums, owners and modes, symbolic links, hard links, attributes, indexes of them, snapshots, and - if its features say so - a copy of every metadata block, quotas, compressed files, small files in their inodes, a volume id and every block encrypted",
            22 => "directories, big files, change stamps, names of up to 255 bytes, file times, a free map of two levels, checksums, owners and modes, symbolic links, hard links, attributes, indexes of them, snapshots, and - if its features say so - a copy of every metadata block, quotas, compressed files, small files in their inodes, a volume id, every block encrypted and a record of each commit",
            23 => "directories, big files, change stamps, names of up to 255 bytes, file times, a free map of two levels, checksums, owners and modes, symbolic links, hard links, attributes of files and of directories, indexes of them, snapshots, and - if its features say so - a copy of every metadata block, quotas, compressed files, small files in their inodes, a volume id, every block encrypted and a record of each commit",
            24 | 25 => "directories, big files, change stamps, names of up to 255 bytes, file times, a free map of two levels, checksums, owners and modes, symbolic links, hard links, attributes of files and of directories (values of up to 64 KiB), indexes of them, snapshots, and - if its features say so - a copy of every metadata block, quotas, compressed files, small files in their inodes, a volume id, every block encrypted and a record of each commit",
            _ => "directories, big files of up to four levels of index, change stamps, names of up to 255 bytes, file times, a free map of two levels (a radix tree, JAMA, past about 10.6 TiB), checksums, owners and modes, symbolic links, hard links, sockets, attributes of files and of directories (values of up to 64 KiB), indexes of them, snapshots, block numbers past 2^32 and a generation of 64 bits, and - if its features say so - a copy of every metadata block, quotas, compressed files, small files in their inodes, a volume id and a record of each commit",
        };
        writeln!(out, "format version {}: may hold {holds}", live.version)?;
        if live.version >= taajfs::format::VERSION_LIMITS {
            let mut said = Vec::new();
            if live.copies() {
                said.push("copies of the metadata");
            }
            if live.features() & taajfs::format::FEATURE_QUOTAS != 0 {
                said.push("quotas");
            }
            if live.features() & taajfs::format::FEATURE_COMPRESSION != 0 {
                said.push("compressed files");
            }
            if live.features() & taajfs::format::FEATURE_INLINE != 0 {
                said.push("small files in their inodes");
            }
            if live.features() & taajfs::format::FEATURE_VOLUME_ID != 0 {
                said.push("a volume id");
            }
            if live.features() & taajfs::format::FEATURE_ENCRYPTED != 0 {
                said.push("encrypted (K184: every block sealed under the volume's key)");
            }
            if live.features() & taajfs::format::FEATURE_USER_SLOTS != 0 {
                said.push("user slots (K109: users' passwords open the key)");
            }
            if live.features() & taajfs::format::FEATURE_USER_KEYS != 0 {
                said.push("users' own keys (K184: a file sealed with its owner's key)");
            }
            if live.features() & taajfs::format::FEATURE_RECORD != 0 {
                said.push("a commit record (j115-3: a slot is taken only if its commit landed whole)");
            }
            let said = if said.is_empty() { "none".to_string() } else { said.join(", ") };
            writeln!(out, "features: {said}")?;
        }
    }

    // The volume's id (version 20, volid-1): its own for life.
    if let Some(id) = live.volume_id() {
        writeln!(out, "volume id: {}", volume_id_text(&id))?;
    }

    // The live commit's record (version 22): its layout - TFC2 when it
    // lists a block past u32 (version 26) - and how many blocks.
    if let Some((number, _)) = live.record() {
        let mut block = empty_block();
        let read = device.read_block(number, &mut block).ok().and_then(|()| CommitRecord::parse(&block, live.version));
        match read {
            Some(record) => {
                let layout = if get_u32(&block, 0) == RECORD_MAGIC2 { "TFC2" } else { "TFCR" };
                writeln!(out, "commit record: block {number}, {layout}, {} blocks listed", record.blocks.len())?;
            }
            None => writeln!(out, "commit record: block {number}, not a whole record")?,
        }
    }

    writeln!(out, "\ntree:")?;
    let mut walker = Walker::new(device, live);
    // The printing happens inside the walk; its first failure to write
    // is kept, and returned after.
    let mut failed: Option<io::Error> = None;
    let whole = walker.walk((live.root_dir, live.root_check), &mut |event| {
        if failed.is_none() {
            if let Err(error) = print(out, event) {
                failed = Some(error);
            }
        }
    });
    if let Some(error) = failed {
        return Err(error);
    }
    let mut healthy = whole && walker.problems.iter().all(|p| matches!(p.kind, Kind::Size(_)));
    if !whole {
        writeln!(out, "\nthe tree cannot be read from its root - the volume is unmountable")?;
        return Ok(false);
    }

    // Version 7: the free map is reachable too, from the superblock -
    // and is held to what the tree reaches.
    let mut map_blocks = 0u64;
    if live.free_map() != 0 {
        match read_map(device_of(&mut walker), &live) {
            Ok(map) => {
                match map.radix {
                    // A JAMA map (version 26, fs-pool-1): a tree, its
                    // leaves where the volume holds anything.
                    Some(radix) => writeln!(
                        out,
                        "\nfree map: JAMA, root at block {} (level {}), {} nodes below it, {} of {} leaves (the rest holes)",
                        live.free_map(),
                        radix.height,
                        radix.nodes,
                        radix.leaves,
                        radix.of
                    )?,
                    None => {
                        let chunks = map.blocks.len() - 1;
                        writeln!(
                            out,
                            "\nfree map: index at block {}, {chunks} chunks{}",
                            live.free_map(),
                            if map.eight { " (version 8's layout)" } else { "" }
                        )?;
                    }
                }
                map_blocks = map.blocks.len() as u64;
                let (unmarked, lost) = map.against(&walker);
                for n in unmarked {
                    writeln!(out, "  [FREE MAP] block {n} is in use, and the map says it is free")?;
                    healthy = false;
                }
                if lost > 0 && healthy {
                    writeln!(out, "  {lost} blocks marked used that nothing reaches (lost: tfstool fsck --repair frees them)")?;
                }
            }
            Err(why) => writeln!(out, "\nfree map: {why} - a mount walks the tree instead")?,
        }
    }
    // Plus the two superblocks, and the map.
    let reachable = walker.reached_count().saturating_add(2).saturating_add(map_blocks);
    if walker.directories > 0 {
        write!(out, "\n{} directories, ", walker.directories)?;
    } else {
        writeln!(out)?;
    }
    if walker.links > 0 {
        write!(out, "{} files, {} symbolic links, ", walker.files, walker.links)?;
    } else {
        write!(out, "{} files, ", walker.files)?;
    }
    writeln!(
        out,
        "{reachable} blocks reachable, {} of {} free",
        live.total_blocks.saturating_sub(reachable),
        live.total_blocks
    )?;
    let damaged = walker.problems.iter().filter(|p| !matches!(p.kind, Kind::Size(_))).count();
    if damaged > 0 {
        writeln!(out, "DAMAGED: {damaged} problems above (tfstool fsck says them all; --repair mends what it can)")?;
    } else if live.version >= 8 {
        writeln!(out, "checks: {} blocks read through their pointers' checks, all as written", walker.checked)?;
    }
    Ok(healthy)
}

/// The walker's device again, for reading the map after the walk.
fn device_of<'a, D: BlockDevice>(walker: &'a mut Walker<'_, D>) -> &'a mut D {
    walker.device()
}

/// A directory's attribute block (version 23), as a file's is shown -
/// past u32 (version 26), named by a pointer in a JAF9 or JAH9 block.
fn dir_attributes_text(dir: &taajfs::format::DirMeta, nine: &str) -> String {
    match dir.attributes.0 {
        0 => String::new(),
        number if wide(number) => format!("  attributes in {number} ({nine})"),
        number => format!("  attributes in {number}"),
    }
}

/// One thing the walk met, as a line (or two) of the dump.
fn print<W: Write>(out: &mut W, event: Event) -> io::Result<()> {
    match event {
        Event::HashIndex { depth, block, used, buckets, meta } => {
            let pad = "  ".repeat(depth);
            let meta = meta.map_or(String::new(), |dir| format!("{}  modified {}{}", meta_text(&dir.meta), dir.modified, dir_attributes_text(&dir, "JAH9")));
            writeln!(out, "{pad}  hashed dir block {block}: {used} of {buckets} buckets used{meta}")
        }
        Event::DirBlock { depth, block, dir, first } => {
            let pad = "  ".repeat(depth);
            let meta = match dir.meta {
                Some(meta) if first => format!("{}  modified {}{}", meta_text(&meta.meta), meta.modified, dir_attributes_text(&meta, "JAF9")),
                _ => String::new(),
            };
            writeln!(out, "{pad}  dir block {block}: {} entries, next {}{meta}", dir.count, dir.next)
        }
        Event::Directory { depth, entry } if depth == 0 && entry.is_named(taajfs::format::TABLE_NAME) => {
            writeln!(out, "    (the inode table: the files with more than one name)/")
        }
        Event::Directory { depth, entry } if depth == 0 && entry.is_named(taajfs::format::SNAPSHOTS_DIR) => {
            writeln!(out, "    (the snapshots: trees kept read only, each walked after the live one)/")
        }
        Event::Directory { depth, entry } => writeln!(out, "{}    {}/", "  ".repeat(depth), entry.name_lossy()),
        Event::Linked { depth, entry } => writeln!(out, "{}    {:<20} file {} of the inode table", "  ".repeat(depth), entry.name_lossy(), entry.inode),
        Event::File { depth, entry, inode, holes } => {
            let pad = "  ".repeat(depth);
            writeln!(
                out,
                "{pad}    {:<20} inode {:<5} size {:<7} blocks {}{}{}{}{}{}{}{}{}{}{}",
                entry.name_lossy(),
                entry.inode,
                entry.size,
                inode.block_count,
                // Only a stamped inode says more than the C tool's dump,
                // which knows none.
                match (inode.is_timed(), inode.is_stamped()) {
                    (true, _) => format!("  stamp {}  time {}", inode.stamp, inode.time),
                    (false, true) => format!("  stamp {}", inode.stamp),
                    _ => String::new(),
                },
                if inode.is_v8() { meta_text(&inode.meta) } else { String::new() },
                if holes > 0 { format!("  holes {holes}") } else { String::new() },
                if inode.is_v8() && inode.links > 1 { format!("  links {}", inode.links) } else { String::new() },
                match inode.attributes.0 {
                    0 => String::new(),
                    // Past u32 (version 26): a JAI9 names it.
                    number if wide(number) => format!("  attributes in {number} (JAI9)"),
                    number => format!("  attributes in {number}"),
                },
                // Three levels of index or four (version 26).
                if inode.is_v8() && inode.inline.is_none() && inode.depth > 2 { format!("  levels {}", inode.depth) } else { String::new() },
                if inode.is_v8() && inode.kind == TYPE_SYMLINK {
                    format!("  -> {}", String::from_utf8_lossy(&inode.target))
                } else {
                    String::new()
                },
                // A socket's node (version 25, unix-named-1): a name and
                // nothing else; its listener lives in the file service.
                if inode.kind == TYPE_SOCKET { "  socket" } else { "" },
                // A file in its inode (version 19): no blocks, its bytes there.
                if inode.inline.is_some() { "  (inline)" } else { "" },
                if inode.is_valid() { "" } else { "   [BAD INODE MAGIC]" }
            )
        }
        Event::Problem { depth, problem } => {
            let pad = "  ".repeat(depth);
            match problem.kind {
                Kind::Size(_) => writeln!(out, "{pad}    [MISMATCH] {}", problem.what),
                _ => writeln!(out, "{pad}    [DAMAGED] {}: {}", if problem.path.is_empty() { "the root" } else { &problem.path }, problem.what),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::MemDevice;
    use crate::format::{DirBlock, TYPE_DIR};
    use crate::volume::{format, format8, Volume};

    fn dump_text(device: &mut MemDevice) -> String {
        let mut out = Vec::new();
        dump(device, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn dump_says_version_26_and_its_commit_record() {
        let mut device = MemDevice::new(2048);
        crate::volume::format26(&mut device, 2048).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.put("f", b"x").unwrap();
        let record = v.superblock().record().unwrap().0;
        let mut device = v.into_device();
        let text = dump_text(&mut device);
        assert!(text.contains("format version 26: may hold") && text.contains("block numbers past 2^32"), "{text}");
        // Its blocks all below 2^32: a TFCR.
        assert!(text.contains(&format!("commit record: block {record}, TFCR, ")), "{text}");
        assert!(!text.contains("DAMAGED"), "{text}");
    }

    #[test]
    fn dump_matches_the_c_tool_layout() {
        // The same steps as the C tool's `mkfs` + `put hello.txt`
        // (create, then write), so the text must match the C dump.
        let mut device = MemDevice::new(4096);
        format(&mut device, 4096).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.create("hello.txt").unwrap();
        v.write_at("hello.txt", 0, b"hi\n").unwrap();
        let mut device = v.into_device();

        let expected = "\
superblocks:
  slot A: valid    generation 3      root block 6      total 4096
  slot B: valid    generation 2      root block 4      total 4096

live: slot A, generation 3

tree:
  dir block 6: 1 entries, next 0
    hello.txt            inode 5     size 3       blocks 1

1 files, 5 blocks reachable, 4091 of 4096 free
";
        assert_eq!(dump_text(&mut device), expected);
    }

    #[test]
    fn dump_shows_directories_indented() {
        let mut device = MemDevice::new(64);
        format(&mut device, 64).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.put("top", b"t").unwrap();
        v.make_directory("docs").unwrap();
        v.make_directory("docs/notes").unwrap();
        v.put("docs/notes/today", b"deep").unwrap();
        let mut device = v.into_device();

        let text = dump_text(&mut device);
        let lines: Vec<&str> = text.lines().collect();
        let tree = lines.iter().position(|l| *l == "tree:").unwrap();
        assert!(text.contains("format version 2: may hold directories"), "{text}");
        assert!(lines[tree + 1].starts_with("  dir block "), "{text}");
        assert!(lines[tree + 2].starts_with("    top "), "{text}");
        assert_eq!(lines[tree + 3], "    docs/", "{text}");
        assert!(lines[tree + 4].starts_with("    dir block "), "{text}");
        assert_eq!(lines[tree + 5], "      notes/", "{text}");
        assert!(lines[tree + 6].starts_with("      dir block "), "{text}");
        assert!(lines[tree + 7].starts_with("        today "), "{text}");
        // Blocks: 3 directory blocks, 2 inodes, 2 of data, 2 superblocks.
        assert!(text.ends_with("\n2 directories, 2 files, 9 blocks reachable, 55 of 64 free\n"), "{text}");
        // What the dump counts as free is what the volume does.
        let v = Volume::mount(device).unwrap();
        assert_eq!(v.free_blocks(), 55);
    }

    #[test]
    fn dump_refuses_to_go_round_a_loop() {
        let mut device = MemDevice::new(64);
        format(&mut device, 64).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.make_directory("d").unwrap();
        let inside = v.lookup("d").unwrap().inode;
        let root = v.superblock().root_dir;
        let mut device = v.into_device();
        let back = crate::format::DirEntry::new("back", root, 0, TYPE_DIR);
        device.blocks[inside as usize] = DirBlock::new(vec![back], 0).to_block();

        // A mount takes the older slot (taajfs-fallback-1), and so does
        // the dump, saying why.
        let mut both = MemDevice { blocks: device.blocks.clone(), writes_left: None };
        let mut out = Vec::new();
        assert!(dump(&mut both, &mut out).unwrap(), "the older tree is healthy");
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("fell back: slot ") && text.contains("is reached twice"), "{text}");
        // The looping slot alone: walked once round, and said.
        let newest = (0..2).max_by_key(|&s| crate::format::Superblock::parse(&device.blocks[s]).generation).unwrap();
        device.blocks[1 - newest] = crate::format::empty_block();
        let mut out = Vec::new();
        assert!(!dump(&mut device, &mut out).unwrap(), "not healthy");
        assert!(String::from_utf8(out).unwrap().contains("is reached twice"));
    }

    /// A commit cut short by a power cut (MaK-WSL's 473-474): the newer
    /// slot's superblock on the disk, a block its record lists not. The
    /// volume is whole from the slot before - dump takes that one, as a
    /// mount and fsck do, says which it passed over, and finds the tree
    /// whole; it took the newer by generation alone and said "damaged".
    #[test]
    fn a_slot_whose_record_does_not_hold_is_passed_over() {
        let mut device = MemDevice::new(4096);
        format(&mut device, 4096).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.allow_free_map().unwrap();
        v.allow_checksums().unwrap();
        v.allow_records().unwrap();
        v.put("second", b"2").unwrap();
        v.put("third", b"3").unwrap();
        let newest = v.superblock().generation;
        let record = v.superblock().record().unwrap().0;
        let mut device = v.into_device();
        let (victim, _) = crate::format::CommitRecord::parse(&device.blocks[record as usize], crate::format::VERSION_NEWEST).unwrap().blocks[0];
        device.blocks[victim as usize][100] ^= 1;

        let mut out = Vec::new();
        assert!(dump(&mut device, &mut out).unwrap(), "dump says the volume is damaged");
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains(&format!("generation {}\n", newest - 1)) && text.contains("\nlive: slot "), "{text}");
        assert!(!text.contains(&format!("generation {newest}\n")), "the newer slot taken: {text}");
        assert!(text.contains(&format!("generation {newest}: its commit's record does not hold")), "{text}");
        assert!(text.contains("a commit record"), "{text}");
        assert!(text.contains("second") && !text.contains("third"), "{text}");
    }

    #[test]
    fn dump_reports_a_damaged_superblock() {
        let mut device = MemDevice::new(64);
        format(&mut device, 64).unwrap();
        device.blocks[0][20] ^= 1; // flip a bit in slot A's root pointer

        let text = dump_text(&mut device);
        assert!(text.contains("slot A: INVALID"));
        assert!(text.contains("no valid superblock"));
    }

    fn clock() -> u64 {
        1_700_000_000_000_000_000
    }

    /// A version-8 volume with every kind of thing in it.
    fn version_8() -> MemDevice {
        let mut device = MemDevice::new(4096);
        format(&mut device, 4096).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.set_clock(clock);
        v.put("before", b"written at version 1").unwrap();
        v.allow_checksums().unwrap();
        v.put("small", b"small").unwrap();
        v.put("big", &vec![7u8; 400 * 4096]).unwrap();
        v.make_directory("d").unwrap();
        v.set_mode("d", 0o750).unwrap();
        v.create("d/holes").unwrap();
        v.write_at("d/holes", 50 * 4096, b"end").unwrap();
        v.symlink("link", b"d/holes").unwrap();
        v.make_directory("h").unwrap();
        for n in 0..300 {
            v.put(&format!("h/n{n}"), b"x").unwrap();
        }
        v.into_device()
    }

    #[test]
    fn a_version_8_volume_dumps_clean() {
        let mut device = version_8();
        let mut out = Vec::new();
        assert!(dump(&mut device, &mut out).unwrap(), "{}", String::from_utf8_lossy(&out));
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("format version 8: may hold"), "{text}");
        assert!(text.contains("(version 8's layout)"), "{text}");
        assert!(text.contains("hashed dir block "), "{text}");
        assert!(text.contains("  -> d/holes"), "{text}");
        assert!(text.contains("  holes 50"), "{text}");
        assert!(text.contains("mode 0750"), "a directory's metadata: {text}");
        assert!(text.lines().any(|l| l.contains(" small ") && l.contains(" stamp ") && l.contains("mode 0644  owner 0:0")), "{text}");
        assert!(text.contains("checks: "), "{text}");
        assert!(!text.contains("[DAMAGED]"), "{text}");
        // What scripts count: the stamped inodes (every file of 8 but
        // the one written at 1).
        assert!(text.lines().filter(|l| l.contains(" stamp ")).count() >= 303);
        // And the free count is the volume's.
        let line = text.lines().find(|l| l.contains(" blocks reachable, ")).unwrap();
        let free: u64 = line.rsplit(" of ").nth(1).unwrap().rsplit(", ").next().unwrap().parse().unwrap();
        let v = Volume::mount(device).unwrap();
        assert_eq!(v.free_blocks(), free, "{line}");
    }

    #[test]
    fn a_socket_node_dumps_as_one() {
        let mut device = MemDevice::new(512);
        format(&mut device, 512).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.make_directory("run").unwrap();
        v.make_socket("run/s", 0o640).unwrap();
        v.put("run/f", b"bytes").unwrap();
        let mut device = v.into_device();
        let mut out = Vec::new();
        assert!(dump(&mut device, &mut out).unwrap(), "{}", String::from_utf8_lossy(&out));
        let text = String::from_utf8(out).unwrap();
        let line = text.lines().find(|l| l.trim_start().starts_with("s ")).unwrap_or_else(|| panic!("{text}"));
        assert!(line.contains("size 0") && line.contains("mode 0640") && line.ends_with("  socket"), "{line}");
        let file = text.lines().find(|l| l.trim_start().starts_with("f ")).unwrap();
        assert!(!file.contains("socket"), "{file}");
        assert!(!text.contains("[DAMAGED]"), "{text}");
    }

    #[test]
    fn a_damaged_version_8_volume_dumps_damaged() {
        let mut v = Volume::mount(version_8()).unwrap();
        let small = v.lookup("small").unwrap().inode;
        let mut device = v.into_device();
        device.blocks[small as usize][9] ^= 1;
        let mut out = Vec::new();
        assert!(!dump(&mut device, &mut out).unwrap(), "not healthy");
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("[DAMAGED] small: its inode: block"), "{text}");
        assert!(text.contains("not what was written"), "{text}");
        assert!(text.contains("DAMAGED: 1 problems"), "{text}");
    }

    #[test]
    fn a_volume_made_as_version_8_dumps() {
        let mut device = MemDevice::new(512);
        format8(&mut device, 512).unwrap();
        let mut out = Vec::new();
        assert!(dump(&mut device, &mut out).unwrap());
        let text = String::from_utf8(out).unwrap();
        assert!(text.contains("dir block 2: 0 entries, next 0  mode 0755  owner 0:0  modified 0"), "{text}");
    }

    #[test]
    fn a_big_files_index_blocks_are_counted() {
        // Version 3: a file past what an inode names, through index
        // blocks - which count as reachable, so the free count is the
        // volume's (the C tool's dump knows no big files).
        let mut device = MemDevice::new(4096);
        format(&mut device, 4096).unwrap();
        let mut v = Volume::mount(device).unwrap();
        v.put("big", &vec![5u8; 2100 * 4096]).unwrap();
        let free = v.free_blocks();
        let mut device = v.into_device();
        let text = dump_text(&mut device);
        assert!(text.ends_with(&format!("{} of 4096 free\n", free)), "{text}");
    }
}

/// A volume id as a UUID is written: 8-4-4-4-12 hex digits (volid-1).
pub fn volume_id_text(id: &[u8; 16]) -> String {
    let hex: String = id.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}
