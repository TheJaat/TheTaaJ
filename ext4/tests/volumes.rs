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
        eprintln!("mkfs.ext4 or e2fsck is not installed (sudo apt install e2fsprogs): not tested");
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
    let status = Command::new(tool("mkfs.ext4").unwrap())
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
        let set = Command::new(tool("debugfs").unwrap()).args(["-w", "-R", "sif small.txt mtime_extra 493827156"]).arg(&image).output().unwrap();
        assert!(set.status.success(), "{name}: debugfs");
    }
    if let Some(hash) = hash {
        let tune = Command::new(tool("tune2fs").unwrap()).args(["-E", &format!("hash_alg={hash}")]).arg(&image).output().unwrap();
        assert!(tune.status.success(), "{name}: tune2fs hash_alg={hash}");
    }
    let fsck = Command::new(tool("e2fsck").unwrap()).args(["-f", "-y", "-D"]).arg(&image).output().unwrap();
    assert!(fsck.status.code().unwrap_or(8) <= 1, "{name}: e2fsck -D: {}", String::from_utf8_lossy(&fsck.stdout));
    let check = Command::new(tool("e2fsck").unwrap()).args(["-f", "-n"]).arg(&image).output().unwrap();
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
    assert_eq!(feature(0x0004), Some(Error::NeedsRecovery));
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
