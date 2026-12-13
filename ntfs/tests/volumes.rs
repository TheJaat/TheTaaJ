//! The ntfs crate against volumes Linux's NTFS tools make: mkntfs makes
//! them, ntfs-3g (through FUSE, no root needed) fills them - small, big,
//! empty and sparse files, compressed ones, a deep tree, 3000 names in
//! one directory (an index of more than one level), hard links, ntfs-3g's
//! own links, Windows' symbolic links and a junction (their reparse data
//! written through ntfs-3g), a file with so many streams that its
//! attributes need an attribute list - with clusters of 512 bytes, 4 KiB
//! and 64 KiB. Each volume is read back whole and compared with what was
//! put there. Then what must be refused or said: a hibernated Windows, a
//! log with changes not made, a dirty volume, an encrypted file, a torn
//! record; and thousands of random flips, which give errors, never a
//! panic.
//!
//! Without the tools, or FUSE, each test says so and passes:
//! `tools/ntfs-check.sh` says the same.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{symlink, FileExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use ntfs::{Error, Kind, MemDevice, Ntfs};

fn tool(name: &str) -> Option<PathBuf> {
    ["/usr/sbin", "/sbin", "/usr/bin", "/bin"].iter().map(|d| Path::new(d).join(name)).find(|p| p.exists())
}

fn have_tools() -> bool {
    let ok = ["mkntfs", "ntfs-3g", "fusermount", "ntfsinfo", "python3"].iter().all(|t| tool(t).is_some()) && Path::new("/dev/fuse").exists();
    if !ok {
        eprintln!("skipped: mkntfs, ntfs-3g, ntfsinfo, python3 or FUSE is not here (sudo apt install ntfs-3g fuse3 python3): not tested");
    }
    ok
}

/// What the test put on a volume.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Thing {
    Dir,
    File(Vec<u8>),
    Link(Vec<u8>),
    Reparse,
}

type Model = BTreeMap<String, Thing>;

fn bytes(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(37).wrapping_add(seed) ^ (i >> 10) as u8).collect()
}

/// An extended attribute set through ntfs-3g, from Python (no setfattr
/// is needed): how ntfs-3g is told a file's attributes, reparse data and
/// streams.
fn setxattr(path: &Path, name: &str, value: &[u8]) -> bool {
    let hex: String = value.iter().map(|b| format!("{b:02x}")).collect();
    Command::new(tool("python3").unwrap())
        .args(["-c", "import os,sys; os.setxattr(sys.argv[1], sys.argv[2], bytes.fromhex(sys.argv[3]))"])
        .arg(path)
        .arg(name)
        .arg(hex)
        .status()
        .is_ok_and(|s| s.success())
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
}

/// A symbolic link's reparse data (IO_REPARSE_TAG_SYMLINK), relative or
/// not.
fn symlink_reparse(target: &str, relative: bool) -> Vec<u8> {
    let name = utf16(target);
    let mut data = Vec::new();
    for v in [0u16, name.len() as u16, name.len() as u16, name.len() as u16] {
        data.extend(v.to_le_bytes());
    }
    data.extend(u32::from(relative).to_le_bytes());
    data.extend(&name);
    data.extend(&name);
    let mut out = 0xA000_000Cu32.to_le_bytes().to_vec();
    out.extend((data.len() as u16).to_le_bytes());
    out.extend([0, 0]);
    out.extend(data);
    out
}

/// A junction's (IO_REPARSE_TAG_MOUNT_POINT): always absolute.
fn junction_reparse(target: &str) -> Vec<u8> {
    let name = utf16(target);
    let mut data = Vec::new();
    for v in [0u16, name.len() as u16, name.len() as u16 + 2, name.len() as u16] {
        data.extend(v.to_le_bytes());
    }
    data.extend(&name);
    data.extend([0, 0]);
    data.extend(&name);
    data.extend([0, 0]);
    let mut out = 0xA000_0003u32.to_le_bytes().to_vec();
    out.extend((data.len() as u16).to_le_bytes());
    out.extend([0, 0]);
    out.extend(data);
    out
}

/// A volume of `mib` MiB, made by mkntfs with `args`, filled by `fill`
/// through ntfs-3g, unmounted: its bytes, and its image's path (for
/// ntfsinfo), which the caller removes.
fn make(name: &str, args: &[&str], mib: u64, fill: &mut dyn FnMut(&Path)) -> (Vec<u8>, PathBuf) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = Command::new(tool("fusermount").unwrap()).arg("-u").arg(dir.join("m")).output();
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("m")).unwrap();
    let image = dir.join("v.img");
    fs::File::create(&image).unwrap().set_len(mib << 20).unwrap();
    let made = Command::new(tool("mkntfs").unwrap()).args(["-F", "-Q", "-q", "-L", "taaj ntfs"]).args(args).arg(&image).output().unwrap();
    assert!(made.status.success(), "{name}: mkntfs {args:?}: {}", String::from_utf8_lossy(&made.stderr));
    let mounted = Command::new(tool("ntfs-3g").unwrap()).arg(&image).arg(dir.join("m")).args(["-o", "compression"]).status().unwrap();
    assert!(mounted.success(), "{name}: ntfs-3g");
    fill(&dir.join("m"));
    // Tried for five seconds: "busy" for a moment on a busy host (as writes.rs).
    let gone = (0..50).any(|_| {
        let done = Command::new(tool("fusermount").unwrap()).arg("-u").arg(dir.join("m")).status().unwrap().success();
        if !done {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        done
    });
    assert!(gone, "{name}: fusermount -u");
    (fs::read(&image).unwrap(), image)
}

fn done(image: &Path) {
    fs::remove_dir_all(image.parent().unwrap()).unwrap();
}

/// Everything the test puts on a full volume, into `model`.
fn fill_full(root: &Path, model: &mut Model, compress: bool) {
    let mut file = |path: &str, data: Vec<u8>| {
        fs::write(root.join(path), &data).unwrap();
        model.insert(path.into(), Thing::File(data));
    };
    file("small.txt", b"hello from the host\n".to_vec());
    file("empty", Vec::new());
    file("big.bin", bytes(700_000, 1));
    file("dé jà vu 😀", b"unicode\n".to_vec());
    let mut deep = String::from("deep");
    fs::create_dir(root.join(&deep)).unwrap();
    model.insert(deep.clone(), Thing::Dir);
    for level in 0..20 {
        deep = format!("{deep}/level {level}");
        fs::create_dir(root.join(&deep)).unwrap();
        model.insert(deep.clone(), Thing::Dir);
    }
    let bottom = format!("{deep}/bottom");
    fs::write(root.join(&bottom), b"the bottom\n").unwrap();
    model.insert(bottom, Thing::File(b"the bottom\n".to_vec()));
    fs::create_dir(root.join("many")).unwrap();
    model.insert("many".into(), Thing::Dir);
    for n in 0..3000 {
        let path = format!("many/name number {n:04}");
        let data = format!("{n}\n").into_bytes();
        fs::write(root.join(&path), &data).unwrap();
        model.insert(path, Thing::File(data));
    }
    // A sparse file: a hole, bytes, a hole to the end.
    let sparse = fs::File::create(root.join("sparse")).unwrap();
    sparse.set_len(3_000_000).unwrap();
    sparse.write_all_at(b"in the middle", 1_500_000).unwrap();
    drop(sparse);
    let mut data = vec![0u8; 3_000_000];
    data[1_500_000..1_500_013].copy_from_slice(b"in the middle");
    model.insert("sparse".into(), Thing::File(data));
    // A hard link: the same file twice.
    fs::hard_link(root.join("small.txt"), root.join("hard link")).unwrap();
    model.insert("hard link".into(), Thing::File(b"hello from the host\n".to_vec()));
    // ntfs-3g's own (Interix) links: relative, a plain link; absolute,
    // not one.
    symlink("small.txt", root.join("link")).unwrap();
    model.insert("link".into(), Thing::Link(b"small.txt".to_vec()));
    symlink("/somewhere/absolute", root.join("absolute link")).unwrap();
    model.insert("absolute link".into(), Thing::Reparse);
    // Windows' symbolic links: relative (with a backslash), absolute; a
    // junction.
    fs::write(root.join("windows link"), b"").unwrap();
    assert!(setxattr(&root.join("windows link"), "system.ntfs_reparse_data", &symlink_reparse("deep\\level 0", true)));
    model.insert("windows link".into(), Thing::Link(b"deep/level 0".to_vec()));
    fs::write(root.join("windows absolute"), b"").unwrap();
    assert!(setxattr(&root.join("windows absolute"), "system.ntfs_reparse_data", &symlink_reparse("\\??\\C:\\Windows", false)));
    model.insert("windows absolute".into(), Thing::Reparse);
    fs::create_dir(root.join("junction")).unwrap();
    assert!(setxattr(&root.join("junction"), "system.ntfs_reparse_data", &junction_reparse("\\??\\C:\\Users")));
    model.insert("junction".into(), Thing::Reparse);
    // So many streams that its attributes spill into other records.
    let streams = root.join("streams.txt");
    fs::write(&streams, b"the main stream\n").unwrap();
    for n in 0..60 {
        assert!(setxattr(&streams, &format!("user.stream {n:02} with a long name to take room"), &bytes(40, n as u8)));
    }
    model.insert("streams.txt".into(), Thing::File(b"the main stream\n".to_vec()));
    // A time to 100 ns.
    let time = std::time::UNIX_EPOCH + std::time::Duration::new(1_700_000_000, 123_456_700);
    fs::File::options().write(true).open(root.join("small.txt")).unwrap().set_modified(time).unwrap();
    // Compressed, where the clusters allow it (4 KiB at most).
    if compress {
        fs::create_dir(root.join("packed")).unwrap();
        model.insert("packed".into(), Thing::Dir);
        assert!(setxattr(&root.join("packed"), "system.ntfs_attrib_be", &0x800u32.to_be_bytes()));
        let text: Vec<u8> = (0..20_000).flat_map(|n| format!("line {n} of a file that compresses well\n").into_bytes()).collect();
        let mut file = |path: &str, data: Vec<u8>| {
            fs::write(root.join(path), &data).unwrap();
            model.insert(path.into(), Thing::File(data));
        };
        file("packed/text", text);
        file("packed/noise", bytes(150_000, 9).iter().enumerate().map(|(i, b)| b ^ (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect());
        file("packed/small", b"tiny".to_vec());
        let gappy = fs::File::create(root.join("packed/sparse")).unwrap();
        gappy.set_len(400_000).unwrap();
        gappy.write_all_at(&vec![b'z'; 70_000], 200_000).unwrap();
        drop(gappy);
        let mut data = vec![0u8; 400_000];
        data[200_000..270_000].fill(b'z');
        model.insert("packed/sparse".into(), Thing::File(data));
    }
}

fn read_tree(v: &mut Ntfs<MemDevice>) -> Model {
    let mut out = Model::new();
    let mut todo = vec![(ntfs::ROOT, String::new())];
    while let Some((record, path)) = todo.pop() {
        for entry in v.list(record).unwrap() {
            let key = if path.is_empty() { entry.name.clone() } else { format!("{path}/{}", entry.name) };
            let thing = match entry.kind {
                Kind::Directory => {
                    todo.push((entry.record, key.clone()));
                    Thing::Dir
                }
                Kind::File => {
                    let size = v.stat(entry.record).unwrap().size as usize;
                    let mut data = vec![0xEE; size];
                    let mut at = 0;
                    while at < size {
                        let n = v.read(entry.record, at as u64, &mut data[at..(at + 9_999).min(size)]).unwrap();
                        assert!(n > 0, "{key}");
                        at += n;
                    }
                    Thing::File(data)
                }
                Kind::Symlink => Thing::Link(v.read_link(entry.record).unwrap()),
                Kind::Reparse => Thing::Reparse,
            };
            out.insert(key, thing);
        }
    }
    out
}

fn ntfsinfo(image: &Path, path: &str) -> String {
    let out = Command::new(tool("ntfsinfo").unwrap()).arg("-F").arg(path).arg(image).output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn volumes_ntfs_3g_fills_read_back_as_what_was_put_there() {
    if !have_tools() {
        return;
    }
    for (name, args, compress) in [("4k", &[][..], true), ("512", &["-c", "512", "-s", "512"][..], true), ("64k", &["-c", "65536"][..], false)] {
        let mut model = Model::new();
        let (image, path) = make(&format!("full-{name}"), args, 40, &mut |root| fill_full(root, &mut model, compress));
        // What the tools say the volume has, to be sure it is tested.
        assert!(ntfsinfo(&path, "streams.txt").contains("$ATTRIBUTE_LIST"), "{name}: streams.txt has no attribute list");
        if compress {
            assert!(ntfsinfo(&path, "packed/text").contains("COMPRESSED"), "{name}: packed/text is not compressed");
        }
        done(&path);
        let mut v = Ntfs::mount(MemDevice(image)).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(v.label(), "taaj ntfs");
        assert_eq!(v.version(), (3, 1));
        assert!(!v.dirty());
        let got = read_tree(&mut v);
        for (key, thing) in &model {
            let found = got.get(key);
            if found != Some(thing) {
                let what = match (found, thing) {
                    (Some(Thing::File(a)), Thing::File(b)) => format!("{} bytes, not {}; first difference at {:?}", a.len(), b.len(), a.iter().zip(b).position(|(x, y)| x != y)),
                    (other, _) => format!("{:?}", other.map(|t| match t {
                        Thing::File(d) => format!("a file of {}", d.len()),
                        t => format!("{t:?}"),
                    })),
                };
                panic!("{name}: {key}: {what}");
            }
        }
        assert_eq!(got.len(), model.len(), "{name}: names not put there: {:?}", got.keys().filter(|k| !model.contains_key(*k)).collect::<Vec<_>>());
        // Lookups through the index: every 7th of the 3000, and in other
        // letters.
        for n in (0..3000).step_by(7).chain([2999]) {
            let path = format!("many/name number {n:04}");
            let record = v.lookup(&path).unwrap_or_else(|e| panic!("{name}: {path}: {e}"));
            let mut out = [0u8; 8];
            let k = v.read(record, 0, &mut out).unwrap();
            assert_eq!(&out[..k], format!("{n}\n").as_bytes());
        }
        assert_eq!(v.lookup("MANY/NAME NUMBER 0042"), v.lookup("many/name number 0042"), "{name}: names in any case, by $UpCase");
        assert_eq!(v.lookup("many/name number 3000"), Err(Error::NotFound));
        assert_eq!(v.lookup("small.txt/x"), Err(Error::NotDirectory));
        assert_eq!(v.lookup("link/x"), Err(Error::NotDirectory), "a link is not followed");
        // Links, hard and other; times; compressed and sparse.
        let small = v.stat_path("small.txt").unwrap();
        assert_eq!(small.links, 2);
        assert_eq!(v.lookup("hard link"), Ok(small.record));
        assert_eq!(small.modified, 1_700_000_000_123_456_700, "{name}: a time to 100 ns");
        assert!(v.stat_path("sparse").unwrap().sparse, "{name}");
        if compress {
            assert!(v.stat_path("packed/text").unwrap().compressed, "{name}");
        }
        let junction = v.lookup("junction").unwrap();
        assert_eq!(v.read(junction, 0, &mut [0; 4]), Err(Error::Unsupported("a reparse point that is not a plain link")));
        assert_eq!(v.read_link(junction), Err(Error::Unsupported("a reparse point that is not a plain link")));
        assert_eq!(v.read_link(small.record), Err(Error::NotLink));
        let many = v.lookup("many").unwrap();
        assert_eq!(v.read(many, 0, &mut [0; 4]), Err(Error::IsDirectory));
        assert_eq!(v.list(small.record), Err(Error::NotDirectory));
        let free = v.free_clusters().unwrap();
        assert!(free > 0 && free < v.clusters());
    }
}

/// A small volume: a file, a compressed one, a directory of 200.
fn small_volume(name: &str, extra: &mut dyn FnMut(&Path)) -> (Vec<u8>, PathBuf) {
    make(name, &[], 8, &mut |root| {
        fs::write(root.join("file"), bytes(20_000, 3)).unwrap();
        fs::create_dir(root.join("dir")).unwrap();
        for n in 0..200 {
            fs::write(root.join(format!("dir/{n:03}")), b"x").unwrap();
        }
        fs::create_dir(root.join("packed")).unwrap();
        setxattr(&root.join("packed"), "system.ntfs_attrib_be", &0x800u32.to_be_bytes());
        fs::write(root.join("packed/text"), b"compress me ".repeat(5000)).unwrap();
        symlink("file", root.join("link")).unwrap();
        extra(root);
    })
}

/// The record `number`'s bytes in `image` (in the MFT's first run, as it
/// is on a small volume) changed by `change`, its update sequence kept:
/// by hand, not by the crate.
fn patch_record(image: &mut [u8], number: u64, change: &mut dyn FnMut(&mut [u8])) {
    let sector = u64::from(u16::from_le_bytes([image[11], image[12]]));
    let cluster = sector * u64::from(image[13]);
    let mft = u64::from_le_bytes(image[0x30..0x38].try_into().unwrap()) * cluster;
    let at = (mft + number * 1024) as usize;
    let record = &mut image[at..at + 1024];
    let usa = usize::from(u16::from_le_bytes([record[4], record[5]]));
    for i in 0..2 {
        let end = i * 512 + 510;
        let (a, b) = (record[usa + 2 + 2 * i], record[usa + 3 + 2 * i]);
        record[end] = a;
        record[end + 1] = b;
    }
    change(record);
    for i in 0..2 {
        let end = i * 512 + 510;
        record[usa + 2 + 2 * i] = record[end];
        record[usa + 3 + 2 * i] = record[end + 1];
        record[end] = record[usa];
        record[end + 1] = record[usa + 1];
    }
}

/// The value of the first resident attribute of `kind` in a record.
fn attribute_value(record: &mut [u8], kind: u32) -> &mut [u8] {
    let mut at = usize::from(u16::from_le_bytes([record[0x14], record[0x15]]));
    loop {
        let t = u32::from_le_bytes(record[at..at + 4].try_into().unwrap());
        assert_ne!(t, 0xFFFF_FFFF, "no attribute {kind:#x}");
        let length = u32::from_le_bytes(record[at + 4..at + 8].try_into().unwrap()) as usize;
        if t == kind {
            let value_length = u32::from_le_bytes(record[at + 0x10..at + 0x14].try_into().unwrap()) as usize;
            let value_at = usize::from(u16::from_le_bytes([record[at + 0x14], record[at + 0x15]]));
            return &mut record[at + value_at..at + value_at + value_length];
        }
        at += length;
    }
}

fn record_number(image: &Path, path: &str) -> u64 {
    let info = ntfsinfo(image, path);
    let line = info.lines().find(|l| l.starts_with("Dumping Inode")).unwrap();
    line.split_whitespace().nth(2).unwrap().parse().unwrap()
}

/// A restart page for $LogFile, in use or clean, with its update
/// sequence: what Windows leaves when it stops without its log emptied.
fn restart_page(clean: bool) -> Vec<u8> {
    let mut page = vec![0u8; 4096];
    page[..4].copy_from_slice(b"RSTR");
    page[4..6].copy_from_slice(&0x1Eu16.to_le_bytes());
    page[6..8].copy_from_slice(&9u16.to_le_bytes());
    page[0x10..0x14].copy_from_slice(&4096u32.to_le_bytes());
    page[0x14..0x18].copy_from_slice(&4096u32.to_le_bytes());
    page[0x18..0x1A].copy_from_slice(&0x30u16.to_le_bytes());
    page[0x1A..0x1C].copy_from_slice(&1u16.to_le_bytes());
    page[0x1C..0x1E].copy_from_slice(&1u16.to_le_bytes());
    let area = 0x30;
    page[area + 8..area + 10].copy_from_slice(&1u16.to_le_bytes());
    page[area + 0xA..area + 0xC].copy_from_slice(&0xFFFFu16.to_le_bytes());
    page[area + 0xC..area + 0xE].copy_from_slice(&0u16.to_le_bytes());
    page[area + 0xE..area + 0x10].copy_from_slice(&if clean { 2u16 } else { 0u16 }.to_le_bytes());
    page[0x1E..0x20].copy_from_slice(&5u16.to_le_bytes());
    for i in 0..8 {
        let end = i * 512 + 510;
        page[0x20 + 2 * i] = page[end];
        page[0x21 + 2 * i] = page[end + 1];
        page[end..end + 2].copy_from_slice(&5u16.to_le_bytes());
    }
    page
}

#[test]
fn what_must_be_refused_or_said_is() {
    if !have_tools() {
        return;
    }
    // Hibernated: hiberfil.sys says "hibr". Woken: "wake" - read.
    let (image, path) = small_volume("hibernated", &mut |root| fs::write(root.join("hiberfil.sys"), b"hibr and the rest").unwrap());
    done(&path);
    assert_eq!(Ntfs::mount(MemDevice(image)).err(), Some(Error::Hibernated));
    let (image, path) = small_volume("woken", &mut |root| fs::write(root.join("hiberfil.sys"), b"wake and the rest").unwrap());
    done(&path);
    assert!(Ntfs::mount(MemDevice(image)).is_ok());
    // The rest on one volume.
    let (image, path) = small_volume("refused", &mut |_| {});
    let file = record_number(&path, "file");
    let verbose = Command::new(tool("ntfsinfo").unwrap()).args(["-v", "-F", "$LogFile"]).arg(&path).output().unwrap();
    let info = String::from_utf8_lossy(&verbose.stdout).into_owned();
    let log_lcn = {
        let mut words = info.lines().skip_while(|l| !l.contains("Runlist:")).nth(1).unwrap().split_whitespace();
        u64::from_str_radix(words.nth(1).unwrap().trim_start_matches("0x"), 16).unwrap()
    };
    done(&path);
    assert!(Ntfs::mount(MemDevice(image.clone())).is_ok());
    // A log in use and not clean: refused. Clean: read.
    for (clean, wanted) in [(false, Some(Error::Unclean)), (true, None)] {
        let mut bad = image.clone();
        let at = (log_lcn * 4096) as usize;
        bad[at..at + 4096].copy_from_slice(&restart_page(clean));
        assert_eq!(Ntfs::mount(MemDevice(bad)).err(), wanted);
    }
    // Dirty: read, and said.
    let mut bad = image.clone();
    patch_record(&mut bad, 3, &mut |r| attribute_value(r, 0x70)[10] |= 1);
    let v = Ntfs::mount(MemDevice(bad)).unwrap();
    assert!(v.dirty());
    // Encrypted: listed, not read.
    let mut bad = image.clone();
    patch_record(&mut bad, file, &mut |r| attribute_value(r, 0x10)[0x21] |= 0x40);
    let mut v = Ntfs::mount(MemDevice(bad)).unwrap();
    assert!(v.list(ntfs::ROOT).unwrap().iter().any(|e| e.name == "file"));
    assert!(v.stat(file).unwrap().encrypted);
    assert_eq!(v.read(file, 0, &mut [0; 4]), Err(Error::Unsupported("an encrypted file")));
    // A record whose second half was not written: torn, at its place.
    let mut bad = image.clone();
    let sector = 512u64;
    let mft = u64::from_le_bytes(bad[0x30..0x38].try_into().unwrap()) * sector * u64::from(bad[13]);
    let at = (mft + file * 1024 + 1022) as usize;
    bad[at] ^= 0xFF;
    let mut v = Ntfs::mount(MemDevice(bad)).unwrap();
    assert_eq!(v.stat(file).err(), Some(Error::Torn("a record", mft + file * 1024)));
}

#[test]
fn random_damage_gives_errors_never_a_panic() {
    if !have_tools() {
        return;
    }
    let (image, path) = small_volume("fuzz", &mut |_| {});
    done(&path);
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let mut errors = 0;
    for _ in 0..2000 {
        let mut bad = image.clone();
        for _ in 0..(1 + next() % 4) {
            // Mostly where the metadata is: the boot sector, $MFT (a
            // quarter of the way in on mkntfs's volumes), the rest.
            let at = match next() % 4 {
                0 => (next() % 8192) as usize,
                1 | 2 => (bad.len() / 4 + (next() % 300_000) as usize).min(bad.len() - 1),
                _ => (next() % bad.len() as u64) as usize,
            };
            bad[at] ^= 1 << (next() % 8);
        }
        let Ok(mut v) = Ntfs::mount(MemDevice(bad)) else {
            errors += 1;
            continue;
        };
        let mut todo = vec![ntfs::ROOT];
        let mut budget = 1000;
        while let Some(record) = todo.pop() {
            let Ok(entries) = v.list(record) else {
                errors += 1;
                continue;
            };
            for entry in entries {
                budget -= 1;
                if budget == 0 {
                    break;
                }
                match entry.kind {
                    Kind::Directory => todo.push(entry.record),
                    Kind::Symlink => drop(v.read_link(entry.record)),
                    _ => drop(v.read(entry.record, 0, &mut [0u8; 70_000])),
                }
            }
            if budget == 0 {
                break;
            }
        }
        let _ = v.lookup("dir/150");
        let _ = v.free_clusters();
    }
    assert!(errors > 0, "no damage was found at all");
}
