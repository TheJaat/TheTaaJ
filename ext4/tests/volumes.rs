//! The ext4 crate against volumes Linux's own tools make: a tree of
//! files is made here, then put on volumes by mkfs.ext4 -d (no root
//! needed) with the features on and off - 64bit, metadata_csum,
//! inline_data, meta_bg, ext2's and ext3's indirect blocks, block sizes
//! of 1 and 4 KiB, the three directory hashes - and e2fsck -D gives every
//! big directory its hash index. Each volume is read back whole and
//! compared with the tree: every name, kind, size, byte, link target,
//! mode, owner and time; every name of the 5000 looked up through the
//! index. Then damage: a flipped byte where a checksum guards it is that
//! checksum's error, with its block; the features that must be refused
//! are; and thousands of random flips give errors, never a panic.
//!
//! Without e2fsprogs (mkfs.ext4, e2fsck), each test says so and passes:
//! `tools/ext4-check.sh` says the same.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use ext4::{Error, Ext4, Kind, MemDevice};

fn tool(name: &str) -> Option<PathBuf> {
    for dir in ["/usr/sbin", "/sbin", "/usr/bin", "/bin"] {
        let path = Path::new(dir).join(name);
        if path.exists() {
            return Some(path);
        }
    }
    None
}

fn have_tools() -> bool {
    let ok = tool("mkfs.ext4").is_some() && tool("e2fsck").is_some();
    if !ok {
        eprintln!("skipped: mkfs.ext4 or e2fsck is not here (sudo apt install e2fsprogs): not tested");
    }
    ok
}

/// A directory of the test's own, emptied.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn bytes(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed) ^ (i >> 11) as u8).collect()
}

/// The tree every volume holds: small and big files, an empty one, a
/// sparse one, names past ASCII, a deep tree, 5000 names in one
/// directory, fast and slow symbolic links, modes and times of its own.
fn make_tree(root: &Path) {
    fs::write(root.join("small.txt"), b"hello from the host\n").unwrap();
    fs::write(root.join("empty"), b"").unwrap();
    fs::write(root.join("big.bin"), bytes(700_000, 1)).unwrap();
    fs::write(root.join("tiny"), b"x").unwrap();
    fs::write(root.join("sixty bytes or so, a name with spaces"), bytes(59, 2)).unwrap();
    fs::write(root.join("dé jà vu 😀"), "unicode\n").unwrap();
    // Sparse: a hole, then bytes, then a hole to the end.
    let sparse = fs::File::create(root.join("sparse")).unwrap();
    sparse.set_len(2_000_000).unwrap();
    use std::os::unix::fs::FileExt;
    sparse.write_all_at(b"in the middle", 1_000_000).unwrap();
    drop(sparse);
    // Deep.
    let mut deep = root.join("deep");
    for level in 0..24 {
        deep = deep.join(format!("level{level}"));
    }
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("bottom"), b"the bottom\n").unwrap();
    // Many names: a hashed directory.
    let many = root.join("many");
    fs::create_dir(&many).unwrap();
    for n in 0..5000 {
        fs::write(many.join(format!("file number {n:05} with a longer name")), format!("{n}\n")).unwrap();
    }
    // Links: in the inode, and in a block.
    symlink("small.txt", root.join("fast link")).unwrap();
    let long: String = "a/very/long/target/that/needs/a/block/of/its/own/".repeat(3) + "end";
    symlink(&long, root.join("slow link")).unwrap();
    symlink("deep/level0", root.join("dir link")).unwrap();
    // Modes, and a time to the nanosecond.
    fs::set_permissions(root.join("tiny"), fs::Permissions::from_mode(0o751)).unwrap();
    fs::create_dir(root.join("private")).unwrap();
    fs::write(root.join("private/secret"), b"s").unwrap();
    fs::set_permissions(root.join("private"), fs::Permissions::from_mode(0o700)).unwrap();
    let time = std::time::UNIX_EPOCH + std::time::Duration::new(1_700_000_000, 123_456_789);
    fs::File::options().write(true).open(root.join("small.txt")).unwrap().set_modified(time).unwrap();
}

/// What a tree holds, from its path down: kind, size, bytes or target.
#[derive(Debug, PartialEq, Eq)]
enum Thing {
    Dir,
    File(Vec<u8>),
    Link(Vec<u8>),
}

fn host_tree(root: &Path) -> BTreeMap<String, Thing> {
    let mut out = BTreeMap::new();
    let mut todo = vec![PathBuf::new()];
    while let Some(rel) = todo.pop() {
        for entry in fs::read_dir(root.join(&rel)).unwrap() {
            let entry = entry.unwrap();
            let rel = rel.join(entry.file_name());
            let key = rel.to_string_lossy().into_owned();
            let kind = entry.file_type().unwrap();
            if kind.is_symlink() {
                use std::os::unix::ffi::OsStrExt;
                out.insert(key, Thing::Link(fs::read_link(root.join(&rel)).unwrap().as_os_str().as_bytes().to_vec()));
            } else if kind.is_dir() {
                out.insert(key, Thing::Dir);
                todo.push(rel);
            } else {
                out.insert(key, Thing::File(fs::read(root.join(&rel)).unwrap()));
            }
        }
    }
    out
}

fn volume_tree(v: &mut Ext4<MemDevice>) -> BTreeMap<String, Thing> {
    let mut out = BTreeMap::new();
    let mut todo = vec![(ext4::ROOT, String::new())];
    while let Some((inode, path)) = todo.pop() {
        for entry in v.list(inode).unwrap() {
            let key = if path.is_empty() { entry.name.clone() } else { format!("{path}/{}", entry.name) };
            match entry.kind {
                Kind::Directory => {
                    out.insert(key.clone(), Thing::Dir);
                    todo.push((entry.inode, key));
                }
                Kind::File => {
                    let size = v.stat(entry.inode).unwrap().size as usize;
                    let mut data = vec![0xEE; size];
                    // In pieces that do not line up with blocks.
                    let mut at = 0;
                    while at < size {
                        let n = v.read(entry.inode, at as u64, &mut data[at..(at + 7777).min(size)]).unwrap();
                        assert!(n > 0);
                        at += n;
                    }
                    out.insert(key, Thing::File(data));
                }
                Kind::Symlink => {
                    out.insert(key, Thing::Link(v.read_link(entry.inode).unwrap()));
                }
                Kind::Special => panic!("{key}: no special files were made"),
            }
        }
    }
    out
}

/// e2fsprogs' tool `name`, run without SOURCE_DATE_EPOCH: the Makefile
/// exports it (the commit's time, for builds made the same anywhere),
/// and mkfs.ext4 -d then gives the files that time instead of their own,
/// which the checks compare with the host's files (m4-all-1's first
/// test64: "ext4: tiny: time", journal NNN-m4-all-1).
fn e2fs(name: &str) -> Command {
    let mut command = Command::new(tool(name).unwrap());
    command.env_remove("SOURCE_DATE_EPOCH");
    command
}

/// A volume of `mib` MiB made from `tree` by mkfs.ext4 with `args`, its
/// big directories indexed by e2fsck -D, and checked clean by it.
fn make_volume(name: &str, tree: &Path, args: &[&str], mib: u32) -> Vec<u8> {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let image = dir.join(format!("{name}.img"));
    let _ = fs::remove_file(&image);
    // A hash other than mkfs's is tune2fs's to set (then e2fsck -D
    // indexes the directories with it).
    let hash = args.iter().find_map(|a| a.strip_prefix("hash_alg="));
    let args: Vec<&str> = args.iter().copied().filter(|a| !a.starts_with("hash_alg=")).collect();
    let status = e2fs("mkfs.ext4")
        .args(["-q", "-F", "-L", "taaj ext4", "-E", "root_owner"])
        .args(&args)
        .arg("-d")
        .arg(tree)
        .arg(&image)
        .arg(format!("{mib}M"))
        .status()
        .unwrap();
    assert!(status.success(), "{name}: mkfs.ext4 {args:?}");
    // mkfs.ext4 -d keeps times to the second; one to the nanosecond, set
    // by debugfs, where the inodes have room for it.
    if !args.contains(&"128") && tree.join("small.txt").exists() {
        let set = e2fs("debugfs").args(["-w", "-R", "sif small.txt mtime_extra 493827156"]).arg(&image).output().unwrap();
        assert!(set.status.success(), "{name}: debugfs");
    }
    if let Some(hash) = hash {
        let tune = e2fs("tune2fs").args(["-E", &format!("hash_alg={hash}")]).arg(&image).output().unwrap();
        assert!(tune.status.success(), "{name}: tune2fs hash_alg={hash}");
    }
    let fsck = e2fs("e2fsck").args(["-f", "-y", "-D"]).arg(&image).output().unwrap();
    assert!(fsck.status.code().unwrap_or(8) <= 1, "{name}: e2fsck -D: {}", String::from_utf8_lossy(&fsck.stdout));
    let check = e2fs("e2fsck").args(["-f", "-n"]).arg(&image).output().unwrap();
    assert!(check.status.success(), "{name}: not clean: {}", String::from_utf8_lossy(&check.stdout));
    let bytes = fs::read(&image).unwrap();
    fs::remove_file(&image).unwrap();
    bytes
}

/// The features each volume is made with (mkfs.ext4's own defaults are
/// ext4's: 64bit, metadata_csum, extents, flex_bg, dir_index, a journal).
/// With the volume's size in MiB: 5000 files of a block each, and
/// inodes for them.
const SHAPES: [(&str, &[&str], u32); 7] = [
    ("ext4", &["-b", "4096", "-N", "6000"], 32),
    ("ext4-1k-no-64bit-no-csum", &["-b", "1024", "-N", "6000", "-O", "^64bit,^metadata_csum,uninit_bg"], 12),
    ("ext4-inline", &["-b", "1024", "-N", "6000", "-O", "inline_data", "-I", "512"], 12),
    ("ext4-meta-bg-tea", &["-b", "1024", "-N", "6000", "-O", "meta_bg,^resize_inode", "hash_alg=tea"], 12),
    ("ext4-legacy-hash", &["-b", "2048", "-N", "6000", "hash_alg=legacy"], 20),
    ("ext3", &["-t", "ext3", "-b", "1024", "-N", "6000"], 12),
    ("ext2", &["-t", "ext2", "-b", "4096", "-I", "128", "-N", "6000"], 32),
];

#[test]
fn volumes_mkfs_makes_read_back_as_the_tree_they_were_made_from() {
    if !have_tools() {
        return;
    }
    let tree = scratch("tree");
    make_tree(&tree);
    let want = host_tree(&tree);
    for (name, args, mib) in SHAPES {
        let image = make_volume(name, &tree, args, mib);
        let mut v = Ext4::mount(MemDevice(image)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(v.label(), "taaj ext4");
        assert!(v.clean(), "{name}");
        assert_eq!(v.journaled(), name != "ext2", "{name}");
        let mut got = volume_tree(&mut v);
        assert_eq!(got.remove("lost+found"), Some(Thing::Dir), "{name}: mkfs's lost+found");
        assert_eq!(got.len(), want.len(), "{name}: {} names, not {}", got.len(), want.len());
        for (path, thing) in &want {
            let found = got.get(path);
            // mke2fs 1.47.2 itself, with inline_data, writes a sparse
            // file short: to just past its last data (debugfs says
            // 1000448 bytes as well). What it wrote must be the start.
            if name == "ext4-inline" && path == "sparse" {
                let (Some(Thing::File(short)), Thing::File(whole)) = (found, thing) else { panic!("{name}: sparse") };
                assert!(short.len() == 1_000_448 && whole.starts_with(short), "{name}: sparse: {} bytes", short.len());
                continue;
            }
            if found != Some(thing) {
                let what = match (found, thing) {
                    (Some(Thing::File(a)), Thing::File(b)) => {
                        let at = a.iter().zip(b).position(|(x, y)| x != y);
                        format!("{} bytes, not {}; first difference at {at:?}", a.len(), b.len())
                    }
                    (Some(Thing::Link(a)), Thing::Link(b)) => format!("-> {:?}, not {:?}", String::from_utf8_lossy(a), String::from_utf8_lossy(b)),
                    (found, _) => format!("{:?}", found.map(|t| matches!(t, Thing::Dir))),
                };
                panic!("{name}: {path}: {what}");
            }
        }
        // Every name of the 5000, found through the hash index - of the
        // hash the volume was made with.
        let many = v.lookup("many").unwrap();
        let hash = if name.ends_with("tea") { 2 } else if name.ends_with("legacy-hash") { 0 } else { 1 };
        assert_eq!(v.directory_hash(many), Ok(Some(hash)), "{name}: many is hashed");
        let private = v.lookup("private").unwrap();
        assert_eq!(v.directory_hash(private), Ok(None), "{name}: a small directory is not");
        for n in (0..5000).step_by(7).chain([4999]) {
            let path = format!("many/file number {n:05} with a longer name");
            let inode = v.lookup(&path).unwrap_or_else(|e| panic!("{name}: {path}: {e}"));
            let mut out = [0u8; 8];
            let k = v.read(inode, 0, &mut out).unwrap();
            assert_eq!(&out[..k], format!("{n}\n").as_bytes(), "{name}: {path}");
        }
        assert_eq!(v.lookup("many/no such name"), Err(Error::NotFound), "{name}");
        assert_eq!(v.list(many).unwrap().len(), 5000);
        // Modes, owners, times.
        for path in ["tiny", "private", "small.txt", "deep", "fast link", "many/file number 00042 with a longer name"] {
            let host = fs::symlink_metadata(tree.join(path)).unwrap();
            let s = v.stat_path(path).unwrap();
            assert_eq!(u32::from(s.mode), host.mode(), "{name}: {path}: mode");
            assert_eq!((s.owner, s.group), (host.uid(), host.gid()), "{name}: {path}: owner");
            assert_eq!(s.modified.seconds, host.mtime(), "{name}: {path}: time");
            // To the nanosecond only where debugfs set one (123456789,
            // shifted past the epoch bits) - and not in 128-byte inodes.
            let nanoseconds = if path == "small.txt" && name != "ext2" { 123_456_789 } else { 0 };
            assert_eq!(s.modified.nanoseconds, nanoseconds, "{name}: {path}: nanoseconds");
        }
        // What is not there, and paths through what is not a directory.
        assert_eq!(v.lookup("small.txt/x"), Err(Error::NotDirectory));
        assert_eq!(v.lookup("fast link/x"), Err(Error::NotDirectory), "a link is not followed");
        assert_eq!(v.lookup("missing/x"), Err(Error::NotFound));
        assert_eq!(v.lookup("deep/.."), Err(Error::Name));
        assert_eq!(v.read(many, 0, &mut [0; 4]), Err(Error::IsDirectory));
        let small = v.lookup("small.txt").unwrap();
        assert_eq!(v.read_link(small), Err(Error::NotLink));
        assert_eq!(v.list(small), Err(Error::NotDirectory));
        assert!(v.free_blocks() > 0 && v.free_blocks() < v.blocks());
        assert!(v.free_inodes() > 0);
    }
    fs::remove_dir_all(&tree).unwrap();
}

/// A small volume of every kind of file, metadata_csum on.
fn small_volume(name: &str, args: &[&str]) -> Vec<u8> {
    let tree = scratch(&format!("{name}-tree"));
    fs::write(tree.join("file"), bytes(20_000, 3)).unwrap();
    fs::create_dir(tree.join("dir")).unwrap();
    for n in 0..300 {
        fs::write(tree.join(format!("dir/{n:03}")), b"x").unwrap();
    }
    symlink("file", tree.join("link")).unwrap();
    let mut args = args.to_vec();
    args.extend(["-N", "512"]);
    let image = make_volume(name, &tree, &args, 2);
    fs::remove_dir_all(&tree).unwrap();
    image
}

/// The superblock's checksum, made again after a change to it.
fn reseal(image: &mut [u8]) {
    let sb = &mut image[1024..2048];
    let sum = ext4::crc32c(!0, &sb[..0x3FC]);
    sb[0x3FC..].copy_from_slice(&sum.to_le_bytes());
}

#[test]
fn what_must_be_refused_is_and_says_why() {
    if !have_tools() {
        return;
    }
    let image = small_volume("refused", &["-b", "1024"]);
    assert!(Ext4::mount(MemDevice(image.clone())).is_ok());
    let feature = |bit: u32| {
        let mut bad = image.clone();
        let incompat = u32::from_le_bytes(bad[1024 + 0x60..1024 + 0x64].try_into().unwrap()) | bit;
        bad[1024 + 0x60..1024 + 0x64].copy_from_slice(&incompat.to_le_bytes());
        reseal(&mut bad);
        Ext4::mount(MemDevice(bad)).err()
    };
    // needs_recovery with nothing in the journal: read, nothing replayed.
    let flagged = |bit: u32| {
        let mut bad = image.clone();
        let incompat = u32::from_le_bytes(bad[1024 + 0x60..1024 + 0x64].try_into().unwrap()) | bit;
        bad[1024 + 0x60..1024 + 0x64].copy_from_slice(&incompat.to_le_bytes());
        bad
    };
    let mut recover = flagged(0x0004);
    reseal(&mut recover);
    assert_eq!(Ext4::mount(MemDevice(recover)).unwrap().replayed(), Some(0));
    // ... but a journal on another device is not read.
    let mut external = flagged(0x0004);
    external[1024 + 0xE0..1024 + 0xE4].fill(0);
    external[1024 + 0xD0..1024 + 0xE0].copy_from_slice(&[0x42; 16]);
    reseal(&mut external);
    assert_eq!(Ext4::mount(MemDevice(external)).err(), Some(Error::ExternalJournal([0x42; 16])));
    assert_eq!(feature(0x0001), Some(Error::Unsupported("compression")));
    assert_eq!(feature(0x0008), Some(Error::Unsupported("journal_dev")));
    assert_eq!(feature(0x1000), Some(Error::Unsupported("dirdata")));
    assert_eq!(feature(0x10000), Some(Error::Unsupported("encrypt")));
    assert_eq!(feature(0x20000), Some(Error::Unsupported("casefold")));
    assert_eq!(feature(0x4000_0000), Some(Error::Unsupported("an incompatible feature no ext4 has")));
    // Not cleanly unmounted, but nothing to replay: read, and said.
    let mut unclean = image.clone();
    unclean[1024 + 0x3A] &= !1;
    reseal(&mut unclean);
    let v = Ext4::mount(MemDevice(unclean)).unwrap();
    assert!(!v.clean());
    // A superblock whose checksum fails.
    let mut bad = image.clone();
    bad[1024 + 0x78] ^= 1;
    assert_eq!(Ext4::mount(MemDevice(bad)).err(), Some(Error::Checksum("the superblock", 1)));
    // A device shorter than the volume says.
    assert_eq!(Ext4::mount(MemDevice(image[..image.len() / 2].to_vec())).err(), Some(Error::Corrupt("the volume is longer than its device")));
}

#[test]
fn a_checksum_that_fails_names_its_block() {
    if !have_tools() {
        return;
    }
    let image = small_volume("checksums", &["-b", "1024"]);
    let mut v = Ext4::mount(MemDevice(image.clone())).unwrap();
    let file = v.lookup("file").unwrap();
    let dir = v.lookup("dir").unwrap();
    assert!(v.checksummed());
    let block_size = v.block_size() as usize;
    // Each block of the volume, a byte flipped: whatever reads it says
    // which checksum failed, and where - or reads what it did before.
    let mut named = BTreeMap::new();
    let blocks = image.len() / block_size;
    for block in 1..blocks {
        let mut bad = image.clone();
        bad[block * block_size + 40] ^= 0x40;
        let results = match Ext4::mount(MemDevice(bad)) {
            Ok(mut v) => vec![v.stat(file).map(|_| ()), v.list(dir).map(|_| ()), v.lookup("dir/123").map(|_| ())],
            Err(error) => vec![Err(error)],
        };
        for result in results {
            if let Err(Error::Checksum(what, at)) = result {
                assert_eq!(at, block as u64, "{what}: the block named is the one changed");
                *named.entry(what).or_insert(0) += 1;
            }
        }
    }
    assert!(named.contains_key("an inode"), "{named:?}");
    assert!(named.contains_key("a directory block"), "{named:?}");
    assert!(named.contains_key("a group descriptor"), "{named:?}");
}

#[test]
fn random_damage_gives_errors_never_a_panic() {
    if !have_tools() {
        return;
    }
    for (name, args) in [("fuzz-csum", &["-b", "1024"][..]), ("fuzz-plain", &["-b", "1024", "-O", "^metadata_csum,^64bit"][..]), ("fuzz-ext2", &["-t", "ext2", "-b", "1024"][..])] {
        let image = small_volume(name, args);
        // The metadata: the first blocks (superblock, descriptors,
        // bitmaps, inode tables) and wherever the files' blocks are.
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut errors = 0;
        for _ in 0..1500 {
            let mut bad = image.clone();
            for _ in 0..(1 + next() % 4) {
                let at = if next() % 2 == 0 { (next() % 300_000) as usize } else { (next() % bad.len() as u64) as usize };
                bad[at] ^= 1 << (next() % 8);
            }
            let Ok(mut v) = Ext4::mount(MemDevice(bad)) else {
                errors += 1;
                continue;
            };
            // Everything, as far as it goes; every error is fine.
            let mut todo = vec![ext4::ROOT];
            let mut budget = 2000;
            while let Some(inode) = todo.pop() {
                let Ok(entries) = v.list(inode) else {
                    errors += 1;
                    continue;
                };
                for entry in entries {
                    budget -= 1;
                    if budget == 0 {
                        break;
                    }
                    match entry.kind {
                        Kind::Directory => todo.push(entry.inode),
                        Kind::Symlink => drop(v.read_link(entry.inode)),
                        _ => drop(v.read(entry.inode, 0, &mut [0u8; 30_000])),
                    }
                    let _ = v.stat(entry.inode);
                }
                if budget == 0 {
                    break;
                }
            }
            let _ = v.lookup("dir/150");
        }
        assert!(errors > 0, "{name}: no damage was found at all");
    }
}

// ---- unclean volumes: the journal replayed in memory (ext4-2) ----------

/// debugfs with a script on stdin, on `image`; its output.
fn debugfs(image: &Path, script: &str) -> String {
    use std::io::Write;
    let mut child = e2fs("debugfs")
        .args(["-w", "-f", "-"])
        .arg(image)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "debugfs: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

/// Whether this debugfs writes journal transactions (jo, jw, jc:
/// e2fsprogs 1.43 and later).
fn have_journal_writes() -> bool {
    static PROBED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PROBED.get_or_init(probe_journal_writes)
}

fn probe_journal_writes() -> bool {
    if !have_tools() || tool("debugfs").is_none() {
        return false;
    }
    let dir = scratch("jo-probe");
    let tree = dir.join("tree");
    fs::create_dir(&tree).unwrap();
    let image = dir.join("probe.img");
    fs::write(&image, make_volume("jo-probe", &tree, &["-b", "1024", "-N", "64"], 2)).unwrap();
    let ok = !debugfs(&image, "jo\njc\n").contains("Unknown request");
    if !ok {
        eprintln!("skipped: a debugfs with jo/jw/jc is not here (sudo apt install e2fsprogs, 1.46 or later): unclean volumes not tested");
    }
    fs::remove_dir_all(&dir).unwrap();
    ok
}

/// The blocks where two images differ.
fn changed(a: &[u8], b: &[u8], block: usize) -> Vec<u64> {
    (0..a.len() / block).filter(|&n| a[n * block..(n + 1) * block] != b[n * block..(n + 1) * block]).map(|n| n as u64).collect()
}

/// A jw command writing `blocks` as they are in `image`, their bytes
/// put in the file `data`.
fn journal_write(blocks: &[u64], image: &[u8], block: usize, data: &Path) -> String {
    let mut bytes = Vec::new();
    for &n in blocks {
        bytes.extend_from_slice(&image[n as usize * block..(n as usize + 1) * block]);
    }
    fs::write(data, bytes).unwrap();
    let list: Vec<String> = blocks.iter().map(u64::to_string).collect();
    format!("jw -b {} {}\n", list.join(","), data.display())
}

/// An unclean volume, as Linux leaves one pulled out mid-work: a small
/// volume (A) whose journal holds, not yet written home,
///
/// - transaction 1: A's changes to B1 (files written, removed, moved,
///   one whose first bytes are the journal's magic number);
/// - transaction 2: B1's changes to B2, and junk in a block no change
///   touches: the inode table's, of a file left alone (`junk_file`);
/// - transaction 3: that block revoked.
///
/// With B1 and B2 as debugfs made them (clean), and where the junk went.
struct Unclean {
    image: Vec<u8>,
    b1: Vec<u8>,
    b2: Vec<u8>,
    block: usize,
    junk_at: u64,
    junk_file: String,
}

fn unclean(name: &str, args: &[&str], mib: u32, open: &str) -> Unclean {
    let dir = scratch(name);
    let tree = dir.join("tree");
    fs::create_dir(&tree).unwrap();
    fs::write(tree.join("file"), bytes(20_000, 3)).unwrap();
    fs::create_dir(tree.join("dir")).unwrap();
    for n in 0..200 {
        fs::write(tree.join(format!("dir/{n:03}")), format!("{n}")).unwrap();
    }
    let mut args = args.to_vec();
    args.extend(["-N", "512"]);
    let a = make_volume(name, &tree, &args, mib);
    let block = 1024usize << u32::from_le_bytes(a[1024 + 0x18..1024 + 0x1C].try_into().unwrap());
    // B1 and B2, by debugfs on copies (written in place, not journaled).
    let host = |file: &str, content: &[u8]| {
        let path = dir.join(file);
        fs::write(&path, content).unwrap();
        path.display().to_string()
    };
    let mut magic = vec![0xC0, 0x3B, 0x39, 0x98];
    magic.extend(bytes(5000, 9));
    let stage1 = format!(
        "rm file\nwrite {} file\nwrite {} escaped\nmkdir newdir\ncd newdir\nwrite {} inner\ncd /\nsymlink newlink newdir/inner\nrm dir/007\n",
        host("new-file", &bytes(30_000, 5)),
        host("escaped", &magic),
        host("inner", b"inside the new directory\n"),
    );
    let stage2 = format!("write {} later\nmkdir newdir/sub\nrm dir/100\nrm escaped\nwrite {} escaped\n", host("later", &bytes(60_000, 7)), host("escaped2", &magic[..1500]));
    let image = dir.join("b.img");
    fs::write(&image, &a).unwrap();
    debugfs(&image, &stage1);
    let b1 = fs::read(&image).unwrap();
    debugfs(&image, &stage2);
    let b2 = fs::read(&image).unwrap();
    // The inode block of a file no change touches: junk in transaction
    // 2, revoked in 3.
    let touched: Vec<u64> = changed(&a, &b2, block);
    let (junk_file, junk_at) = (150..200)
        .map(|n| format!("dir/{n:03}"))
        .find_map(|file| {
            let imap = debugfs(&image, &format!("imap {file}\n"));
            let at: u64 = imap.split("located at block ").nth(1)?.split(',').next()?.trim().parse().ok()?;
            (!touched.contains(&at)).then_some((file, at))
        })
        .expect("an inode block no change touches");
    // A's journal, written with them.
    fs::write(&image, &a).unwrap();
    let one = changed(&a, &b1, block);
    let mut two = changed(&b1, &b2, block);
    let mut junked = b2.clone();
    junked[junk_at as usize * block..(junk_at as usize + 1) * block].fill(0xA5);
    two.push(junk_at);
    let script = format!(
        "jo {open}\n{}{}jw -r {junk_at} /dev/null\njc\n",
        journal_write(&one, &b1, block, &dir.join("t1")),
        journal_write(&two, &junked, block, &dir.join("t2")),
    );
    let out = debugfs(&image, &script);
    assert!(!out.contains("rror"), "{name}: {out}");
    let image_bytes = fs::read(&image).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    assert_ne!(u32::from_le_bytes(image_bytes[1024 + 0x60..1024 + 0x64].try_into().unwrap()) & 0x4, 0, "{name}: needs_recovery");
    // The journal is of the shape asked for: csum v3 or v2, 64 or 32-bit
    // tags.
    let (sb, _, _) = journal_blocks(&image_bytes, block).into_iter().find(|&(_, kind, _)| kind == 4).unwrap();
    let incompat = u32::from_be_bytes(image_bytes[sb + 0x28..sb + 0x2C].try_into().unwrap());
    let want = if open.contains("-v 3") { 0x10 } else if open.contains("-v 2") { 0x8 } else { 0 };
    assert_eq!(incompat & 0x18, want, "{name}: the journal's checksums");
    assert_eq!(incompat & 0x2 != 0, !args.contains(&"ext3"), "{name}: the journal's tags");
    Unclean { image: image_bytes, b1, b2, block, junk_at, junk_file }
}

/// What e2fsck makes of an image: its journal replayed (on a copy), then
/// checked with -fn; the image after.
fn e2fsck_replayed(name: &str, image: &[u8]) -> Vec<u8> {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-replayed.img"));
    fs::write(&path, image).unwrap();
    let replay = e2fs("e2fsck").args(["-E", "journal_only", "-y"]).arg(&path).output().unwrap();
    assert!(replay.status.code().unwrap_or(8) <= 1, "{name}: e2fsck journal_only: {}", String::from_utf8_lossy(&replay.stdout));
    let check = e2fs("e2fsck").args(["-f", "-n"]).arg(&path).output().unwrap();
    assert!(check.status.success(), "{name}: not clean after the replay: {}", String::from_utf8_lossy(&check.stdout));
    let bytes = fs::read(&path).unwrap();
    fs::remove_file(&path).unwrap();
    bytes
}

/// The blocks of the journal's file (inode 8), by debugfs.
fn journal_file(name: &str, image: &[u8]) -> Vec<u64> {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-blocks.img"));
    fs::write(&path, image).unwrap();
    let out = e2fs("debugfs").args(["-R", "blocks <8>"]).arg(&path).output().unwrap();
    fs::remove_file(&path).unwrap();
    let blocks: Vec<u64> = String::from_utf8_lossy(&out.stdout).split_whitespace().filter_map(|n| n.parse().ok()).collect();
    assert!(blocks.len() >= 1024, "{name}: the journal's blocks");
    blocks
}

/// The journal's blocks in an image: (offset, type, sequence) of each
/// block with jbd2's magic number.
fn journal_blocks(image: &[u8], block: usize) -> Vec<(usize, u32, u32)> {
    (0..image.len() / block)
        .map(|n| n * block)
        .filter(|&at| image[at..at + 4] == [0xC0, 0x3B, 0x39, 0x98])
        .map(|at| (at, u32::from_be_bytes(image[at + 4..at + 8].try_into().unwrap()), u32::from_be_bytes(image[at + 8..at + 12].try_into().unwrap())))
        .collect()
}

/// The shapes of journal: 64-bit tags with csum v3 at 4 KiB, csum v2 at
/// 1 KiB, and 32-bit tags with no checksums (ext3's).
const JOURNALS: [(&str, &[&str], u32, &str); 3] = [
    ("unclean-v3-4k", &["-b", "4096"], 8, "-c -v 3"),
    ("unclean-v2-1k", &["-b", "1024"], 4, "-c -v 2"),
    ("unclean-ext3", &["-t", "ext3", "-b", "1024", "-O", "^metadata_csum"], 4, ""),
];

#[test]
fn an_unclean_volume_is_read_as_its_journal_replayed_leaves_it() {
    if !have_journal_writes() {
        return;
    }
    for (name, args, mib, open) in JOURNALS {
        let u = unclean(name, args, mib, open);
        let want = volume_tree(&mut Ext4::mount(MemDevice(u.b2.clone())).unwrap());
        assert!(want.contains_key("later") && !want.contains_key("dir/007") && want.contains_key("newdir/sub"), "{name}");
        let mut v = Ext4::mount(MemDevice(u.image.clone())).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(v.replayed(), Some(3), "{name}");
        assert!(volume_tree(&mut v) == want, "{name}: not B2's tree");
        // A block whose first word is the journal's magic, escaped there.
        let escaped = v.lookup("escaped").unwrap();
        let mut first = [0u8; 4];
        v.read(escaped, 0, &mut first).unwrap();
        assert_eq!(first, [0xC0, 0x3B, 0x39, 0x98], "{name}");
        // Nothing was written: the device is the image as it was.
        assert!(v.into_device().0 == u.image, "{name}: the disk was written");
        // e2fsck's own replay, on a copy, reads the same - and its blocks
        // are B2's (but the superblock's and the journal's own).
        let replayed = e2fsck_replayed(name, &u.image);
        assert!(volume_tree(&mut Ext4::mount(MemDevice(replayed.clone())).unwrap()) == want, "{name}: e2fsck's replay differs");
        let journal = journal_file(name, &u.image);
        let differ: Vec<u64> = changed(&replayed, &u.b2, u.block).into_iter().filter(|n| !journal.contains(n)).collect();
        // (The superblock: e2fsck's replay clears needs_recovery.)
        assert!(differ.iter().all(|&n| n as usize * u.block <= 1024), "{name}: blocks not B2's: {differ:?}");
    }
}

#[test]
fn a_revoked_block_is_not_replayed() {
    if !have_journal_writes() {
        return;
    }
    let (name, args, mib, open) = JOURNALS[1];
    let u = unclean(&format!("{name}-revoke"), args, mib, open);
    // Replayed, the file's inode is as it was, not the junk transaction
    // 2 held.
    let mut v = Ext4::mount(MemDevice(u.image.clone())).unwrap();
    let inode = v.lookup(&u.junk_file).unwrap();
    assert!(v.stat(inode).is_ok());
    // The revoke block's record turned into another block's number: the
    // junk is replayed, and the root's inode is junk.
    let mut unrevoked = u.image.clone();
    let revoke = journal_blocks(&u.image, u.block).into_iter().find(|&(_, kind, _)| kind == 5).unwrap().0;
    let record = revoke + 16;
    let wide = u32::from_be_bytes(unrevoked[revoke + 12..revoke + 16].try_into().unwrap()) as usize >= 16 + 8;
    let at = if wide { record + 4 } else { record };
    assert_eq!(u32::from_be_bytes(unrevoked[at..at + 4].try_into().unwrap()) as u64, u.junk_at);
    unrevoked[at..at + 4].copy_from_slice(&(u.junk_at as u32 + 1).to_be_bytes());
    // (Its checksum made again: csum v2, the block's last 4 bytes.)
    let seed = journal_seed(&u.image, u.block);
    unrevoked[revoke + u.block - 4..revoke + u.block].fill(0);
    let sum = ext4::crc32c(seed, &unrevoked[revoke..revoke + u.block]);
    unrevoked[revoke + u.block - 4..revoke + u.block].copy_from_slice(&sum.to_be_bytes());
    let mut v = Ext4::mount(MemDevice(unrevoked)).unwrap();
    assert_eq!(v.replayed(), Some(3));
    assert!(matches!(v.stat(inode), Err(Error::Checksum(..)) | Err(Error::Corrupt(_))), "the junk, unrevoked, is the file's inode");
}

/// The journal's checksum seed: CRC32C of its superblock's UUID.
fn journal_seed(image: &[u8], block: usize) -> u32 {
    let (sb, _, _) = journal_blocks(image, block).into_iter().find(|&(_, kind, _)| kind == 4).unwrap();
    ext4::crc32c(!0, &image[sb + 0x30..sb + 0x40])
}

#[test]
fn a_damaged_commit_ends_the_replay_at_the_last_good_transaction() {
    if !have_journal_writes() {
        return;
    }
    for (name, args, mib, open) in JOURNALS {
        let u = unclean(&format!("{name}-commit"), args, mib, open);
        let commits: Vec<(usize, u32)> = journal_blocks(&u.image, u.block).into_iter().filter(|&(_, kind, _)| kind == 2).map(|(at, _, seq)| (at, seq)).collect();
        assert_eq!(commits.len(), 3, "{name}");
        let second = commits.iter().min_by_key(|c| c.1).unwrap().1 + 1;
        let (at, _) = *commits.iter().find(|c| c.1 == second).unwrap();
        let mut bad = u.image.clone();
        // With checksums, a byte the checksum covers; without, the magic.
        if open.is_empty() {
            bad[at] ^= 0xFF;
        } else {
            bad[at + 0x40] ^= 1;
        }
        let want = volume_tree(&mut Ext4::mount(MemDevice(u.b1.clone())).unwrap());
        let mut v = Ext4::mount(MemDevice(bad.clone())).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(v.replayed(), Some(1), "{name}");
        assert!(volume_tree(&mut v) == want, "{name}: not B1's tree");
        let replayed = e2fsck_replayed(&format!("{name}-commit"), &bad);
        assert!(volume_tree(&mut Ext4::mount(MemDevice(replayed)).unwrap()) == want, "{name}: e2fsck stopped elsewhere");
    }
}

#[test]
fn a_replay_bigger_than_the_overlay_may_hold_is_refused() {
    if !have_journal_writes() {
        return;
    }
    let (name, args, mib, open) = JOURNALS[1];
    let u = unclean(&format!("{name}-bound"), args, mib, open);
    assert_eq!(
        Ext4::mount_bounded(MemDevice(u.image.clone()), 8 * 1024).err(),
        Some(Error::Journal("its replay would hold more than the overlay may (64 MiB)"))
    );
    assert!(Ext4::mount_bounded(MemDevice(u.image), 64 << 20).is_ok());
}

#[test]
fn random_damage_to_a_journal_gives_errors_never_a_panic() {
    if !have_journal_writes() {
        return;
    }
    for (name, args, mib, open) in JOURNALS {
        let u = unclean(&format!("{name}-fuzz"), args, mib, open);
        let blocks = journal_blocks(&u.image, u.block);
        let first = blocks.iter().map(|b| b.0).min().unwrap();
        let last = blocks.iter().map(|b| b.0).max().unwrap() + u.block;
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let (mut read, mut refused) = (0, 0);
        for round in 0..400 {
            let mut bad = u.image.clone();
            for _ in 0..(1 + next() % 6) {
                // In the journal; now and then, a number of its
                // superblock's or a tag's, made big.
                let at = first + (next() % (last - first) as u64) as usize;
                if round % 4 == 0 {
                    bad[at & !3] = 0xFF;
                } else {
                    bad[at] ^= 1 << (next() % 8);
                }
            }
            match Ext4::mount(MemDevice(bad)) {
                Ok(mut v) => {
                    read += 1;
                    let mut todo = vec![ext4::ROOT];
                    let mut budget = 600;
                    while let Some(inode) = todo.pop() {
                        let Ok(entries) = v.list(inode) else { continue };
                        for entry in entries {
                            budget -= 1;
                            if budget == 0 {
                                break;
                            }
                            match entry.kind {
                                Kind::Directory => todo.push(entry.inode),
                                Kind::Symlink => drop(v.read_link(entry.inode)),
                                _ => drop(v.read(entry.inode, 0, &mut [0u8; 70_000])),
                            }
                        }
                        if budget == 0 {
                            break;
                        }
                    }
                }
                Err(_) => refused += 1,
            }
        }
        eprintln!("{name}: {read} read, {refused} refused");
        assert!(read > 0 && refused > 0, "{name}");
    }
}
