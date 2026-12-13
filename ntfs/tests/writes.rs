//! The ntfs crate's writes (ntfs-2) against Linux's NTFS tools: mkntfs
//! makes a volume and ntfs-3g (FUSE, no root needed) fills it; this crate
//! changes the files - in place, grown, shrunk, resident and not, one
//! moved out of its record and one back in - and then ntfs-3g mounts the
//! volume and reads every file as the change left it, ntfsfix -n finds it
//! whole, and ntfsinfo counts the free clusters the sizes say. A cut at
//! every write of an operation leaves a volume ntfs-3g mounts and reads,
//! marked dirty. What is not written is refused, and nothing changes.
//!
//! Without the tools, or FUSE, each test says so and passes.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use ntfs::{Device, DeviceError, Error, MemDevice, Ntfs};

fn tool(name: &str) -> Option<PathBuf> {
    ["/usr/sbin", "/sbin", "/usr/bin", "/bin"].iter().map(|d| Path::new(d).join(name)).find(|p| p.exists())
}

fn have_tools() -> bool {
    let ok = ["mkntfs", "ntfs-3g", "fusermount", "ntfsinfo", "ntfsfix"].iter().all(|t| tool(t).is_some()) && Path::new("/dev/fuse").exists();
    if !ok {
        eprintln!("skipped: mkntfs, ntfs-3g, ntfsinfo, ntfsfix or FUSE is not here (sudo apt install ntfs-3g fuse3): not tested");
    }
    ok
}

fn bytes(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(29).wrapping_add(seed) ^ (i >> 10) as u8).collect()
}

/// A test's directory, emptied (and anything mounted in it let go).
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = Command::new(tool("fusermount").unwrap()).arg("-u").arg(dir.join("m")).output();
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("m")).unwrap();
    dir
}

/// ntfs-3g's mount at `dir`/m let go - again, while it is still busy
/// just after a mount or a write.
fn unmount(dir: &Path) {
    for _ in 0..50 {
        let out = Command::new(tool("fusermount").unwrap()).arg("-u").arg(dir.join("m")).output().unwrap();
        if out.status.success() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("fusermount -u {}: still busy", dir.display());
}

/// A volume made by mkntfs with `args`, filled through ntfs-3g.
fn make(dir: &Path, args: &[&str], mib: u64, fill: &dyn Fn(&Path)) -> Vec<u8> {
    let image = dir.join("v.img");
    fs::File::create(&image).unwrap().set_len(mib << 20).unwrap();
    let made = Command::new(tool("mkntfs").unwrap()).args(["-F", "-Q", "-q"]).args(args).arg(&image).output().unwrap();
    assert!(made.status.success(), "mkntfs {args:?}: {}", String::from_utf8_lossy(&made.stderr));
    let mounted = Command::new(tool("ntfs-3g").unwrap()).arg(&image).arg(dir.join("m")).args(["-o", "compression"]).status().unwrap();
    assert!(mounted.success(), "ntfs-3g");
    fill(&dir.join("m"));
    unmount(dir);
    fs::read(&image).unwrap()
}

/// What ntfs-3g reads of `paths` on `image` (mounted read-only): each
/// file's bytes, or the error.
fn ntfs3g_reads(dir: &Path, image: &[u8], paths: &[&str]) -> BTreeMap<String, Result<Vec<u8>, String>> {
    let path = dir.join("check.img");
    fs::write(&path, image).unwrap();
    let mounted = Command::new(tool("ntfs-3g").unwrap()).arg(&path).arg(dir.join("m")).args(["-o", "ro"]).output().unwrap();
    assert!(mounted.status.success(), "ntfs-3g does not mount it: {}", String::from_utf8_lossy(&mounted.stderr));
    let out = paths.iter().map(|p| (p.to_string(), fs::read(dir.join("m").join(p)).map_err(|e| e.to_string()))).collect();
    unmount(dir);
    out
}

/// ntfsfix -n's verdict, and ntfsinfo's free clusters.
fn ntfsfix_and_free(dir: &Path, image: &[u8]) -> (bool, String, u64) {
    let path = dir.join("check.img");
    fs::write(&path, image).unwrap();
    let fix = Command::new(tool("ntfsfix").unwrap()).arg("-n").arg(&path).output().unwrap();
    let info = Command::new(tool("ntfsinfo").unwrap()).arg("-m").arg(&path).output().unwrap();
    let text = String::from_utf8_lossy(&info.stdout).into_owned();
    let free = text.lines().find_map(|l| l.trim().strip_prefix("Free Clusters:")).and_then(|v| v.split_whitespace().next()?.parse().ok()).expect("ntfsinfo's free clusters");
    (fix.status.success(), String::from_utf8_lossy(&fix.stdout).into_owned(), free)
}

fn fill_files(root: &Path) {
    fs::write(root.join("small.txt"), b"hello from ntfs-3g\n").unwrap();
    fs::write(root.join("tiny"), b"12345").unwrap();
    fs::write(root.join("mid.bin"), bytes(30_000, 1)).unwrap();
    fs::write(root.join("big.bin"), bytes(300_000, 2)).unwrap();
    fs::write(root.join("tozero.bin"), bytes(50_000, 3)).unwrap();
    fs::create_dir(root.join("dir")).unwrap();
    fs::write(root.join("dir/inner.txt"), b"inside").unwrap();
    fs::hard_link(root.join("small.txt"), root.join("dir/hard link")).unwrap();
    // Many names: the root's index has blocks, and so has this one's.
    fs::create_dir(root.join("many")).unwrap();
    for n in 0..400 {
        fs::write(root.join(format!("many/name number {n:03}")), format!("{n}")).unwrap();
    }
}

const PATHS: [&str; 9] = ["small.txt", "tiny", "mid.bin", "big.bin", "tozero.bin", "dir/inner.txt", "dir/hard link", "many/name number 250", "many/name number 399"];

/// The files as `fill_files` made them.
fn model() -> BTreeMap<String, Vec<u8>> {
    let mut m = BTreeMap::new();
    m.insert("small.txt".into(), b"hello from ntfs-3g\n".to_vec());
    m.insert("tiny".into(), b"12345".to_vec());
    m.insert("mid.bin".into(), bytes(30_000, 1));
    m.insert("big.bin".into(), bytes(300_000, 2));
    m.insert("tozero.bin".into(), bytes(50_000, 3));
    m.insert("dir/inner.txt".into(), b"inside".to_vec());
    m.insert("dir/hard link".into(), b"hello from ntfs-3g\n".to_vec());
    m.insert("many/name number 250".into(), b"250".to_vec());
    m.insert("many/name number 399".into(), b"399".to_vec());
    m
}

/// Ours writes `data` at `offset` of `path`, and the model with it.
fn write(v: &mut Ntfs<MemDevice>, m: &mut BTreeMap<String, Vec<u8>>, path: &str, offset: usize, data: &[u8]) {
    let n = v.lookup(path).unwrap();
    v.write(n, offset as u64, data).unwrap_or_else(|e| panic!("{path}: {e}"));
    let f = m.get_mut(path).unwrap();
    if f.len() < offset + data.len() {
        f.resize(offset + data.len(), 0);
    }
    f[offset..offset + data.len()].copy_from_slice(data);
}

fn truncate(v: &mut Ntfs<MemDevice>, m: &mut BTreeMap<String, Vec<u8>>, path: &str, length: usize) {
    let n = v.lookup(path).unwrap();
    v.truncate(n, length as u64).unwrap_or_else(|e| panic!("{path}: {e}"));
    m.get_mut(path).unwrap().resize(length, 0);
}

/// Clusters a non-resident file of `size` takes (a resident one none).
fn clusters(size: usize, cluster: usize, resident: bool) -> u64 {
    if resident {
        0
    } else {
        size.div_ceil(cluster) as u64
    }
}

#[test]
fn what_ours_writes_ntfs_3g_reads() {
    if !have_tools() {
        return;
    }
    for (name, args, cluster) in [("w-4k", &["-c", "4096"][..], 4096usize), ("w-512", &["-c", "512"][..], 512)] {
        let dir = scratch(name);
        let image = make(&dir, args, 16, &fill_files);
        let (_, _, free_before) = ntfsfix_and_free(&dir, &image);
        let mut m = model();
        let mut v = Ntfs::mount(MemDevice(image)).unwrap();
        v.set_clock(|| 1_765_432_100_000_000_000);
        assert_eq!(v.read_only_because(), None);
        // In place: resident and not, no size change.
        write(&mut v, &mut m, "small.txt", 6, b"FROM");
        write(&mut v, &mut m, "big.bin", 100_000, &bytes(5000, 9));
        write(&mut v, &mut m, "many/name number 250", 0, b"two");
        // Grown in its record (resident still).
        write(&mut v, &mut m, "tiny", 5, &bytes(295, 4));
        // Out of its record: resident to non-resident, the gap zeros.
        write(&mut v, &mut m, "dir/inner.txt", 1990, b"0123456789");
        // Grown: new clusters, and a write past the initialized end.
        truncate(&mut v, &mut m, "big.bin", 450_000);
        write(&mut v, &mut m, "big.bin", 700_000, b"the end");
        // Shrunk; to nothing (back in its record, its clusters freed).
        truncate(&mut v, &mut m, "mid.bin", 100);
        truncate(&mut v, &mut m, "tozero.bin", 0);
        v.flush().unwrap();
        // The hard link is small.txt itself.
        let small = m["small.txt"].clone();
        m.insert("dir/hard link".into(), small);
        // Read back by ours, before the image leaves.
        for (path, want) in &m {
            let n = v.lookup(path).unwrap();
            let mut got = vec![0u8; want.len() + 10];
            let k = v.read(n, 0, &mut got).unwrap();
            assert!(k == want.len() && &got[..k] == &want[..], "{name}: ours reads {path} wrong");
        }
        let image = v.into_device().0;
        let again = Ntfs::mount(MemDevice(image.clone())).unwrap();
        assert!(!again.dirty(), "{name}: left dirty");
        // ntfs-3g reads each file as ours left it.
        for (path, got) in ntfs3g_reads(&dir, &image, &PATHS) {
            let got = got.unwrap_or_else(|e| panic!("{name}: ntfs-3g cannot read {path}: {e}"));
            assert!(got == m[&path], "{name}: ntfs-3g reads {path} as {} bytes, not {}", got.len(), m[&path].len());
        }
        // Whole, by ntfsfix; the free clusters are what the sizes say.
        let (ok, said, free_after) = ntfsfix_and_free(&dir, &image);
        assert!(ok, "{name}: ntfsfix -n: {said}");
        let before = model();
        let mut change: i64 = 0;
        for (path, resident_before, resident_after) in [("dir/inner.txt", true, false), ("big.bin", false, false), ("mid.bin", false, false), ("tozero.bin", false, true)] {
            change += clusters(m[path].len(), cluster, resident_after) as i64 - clusters(before[path].len(), cluster, resident_before) as i64;
        }
        assert_eq!(free_after as i64, free_before as i64 - change, "{name}: $Bitmap");
        fs::remove_dir_all(&dir).unwrap();
    }
}

/// The names ntfs-3g lists in `paths`' directories, each directory's
/// sorted.
fn ntfs3g_lists(dir: &Path, image: &[u8], dirs: &[&str]) -> BTreeMap<String, Vec<String>> {
    let path = dir.join("check.img");
    fs::write(&path, image).unwrap();
    let mounted = Command::new(tool("ntfs-3g").unwrap()).arg(&path).arg(dir.join("m")).args(["-o", "ro"]).output().unwrap();
    assert!(mounted.status.success(), "ntfs-3g does not mount it: {}", String::from_utf8_lossy(&mounted.stderr));
    let out = dirs
        .iter()
        .map(|d| {
            let mut names: Vec<String> = fs::read_dir(dir.join("m").join(d)).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            (d.to_string(), names)
        })
        .collect();
    unmount(dir);
    out
}

#[test]
fn files_ours_makes_and_removes_ntfs_3g_sees() {
    if !have_tools() {
        return;
    }
    let dir = scratch("w-make");
    let image = make(&dir, &["-c", "4096"], 16, &fill_files);
    let (_, _, free_before) = ntfsfix_and_free(&dir, &image);
    let mut v = Ntfs::mount(MemDevice(image)).unwrap();
    v.set_clock(|| 1_765_432_100_000_000_000);
    let root = v.lookup("").unwrap();
    let sub = v.lookup("dir").unwrap();
    let many = v.lookup("many").unwrap();
    // In a small index (dir's: its root only), in the root's (blocks),
    // and in a deep one; in an order that is not the index's.
    let made = [(sub, "zebra"), (sub, "Apple"), (sub, "new.txt"), (root, "fresh"), (many, "name number 2005"), (many, "aaa first"), (root, "dé jà vu")];
    for (parent, name) in made {
        let n = v.create(parent, name).unwrap_or_else(|e| panic!("{name}: {e}"));
        v.write(n, 0, name.as_bytes()).unwrap();
    }
    let new = v.lookup("dir/new.txt").unwrap();
    v.write(new, 0, &bytes(5000, 7)).unwrap();
    // A name there in other letters; one Windows cannot have.
    assert_eq!(v.create(sub, "INNER.TXT"), Err(Error::Exists));
    assert_eq!(v.create(sub, "a:b"), Err(Error::Name));
    // Removed: from the root's blocks, a deep index, a small one.
    v.remove(root, "tozero.bin").unwrap();
    v.remove(many, "name number 100").unwrap();
    v.remove(sub, "inner.txt").unwrap();
    // A hard link: that name only (small.txt stays); a directory: refused.
    v.remove(sub, "hard link").unwrap();
    assert_eq!(v.stat_path("small.txt").unwrap().links, 1);
    assert_eq!(v.remove(root, "dir"), Err(Error::IsDirectory));
    v.flush().unwrap();
    let image = v.into_device().0;
    let lists = ntfs3g_lists(&dir, &image, &["", "dir", "many"]);
    assert_eq!(lists["dir"], ["Apple", "new.txt", "zebra"]);
    assert!(lists[""].contains(&"fresh".to_string()) && lists[""].contains(&"dé jà vu".to_string()) && !lists[""].contains(&"tozero.bin".to_string()));
    assert_eq!(lists["many"].len(), 400 + 2 - 1);
    assert!(lists["many"].contains(&"aaa first".to_string()) && !lists["many"].contains(&"name number 100".to_string()));
    let reads = ntfs3g_reads(&dir, &image, &["dir/new.txt", "dir/zebra", "fresh", "many/name number 2005", "dé jà vu", "small.txt"]);
    assert_eq!(reads["dir/new.txt"].as_ref().unwrap(), &bytes(5000, 7));
    assert_eq!(reads["dir/zebra"].as_ref().unwrap(), b"zebra");
    assert_eq!(reads["many/name number 2005"].as_ref().unwrap(), b"name number 2005");
    assert_eq!(reads["dé jà vu"].as_ref().unwrap(), "dé jà vu".as_bytes());
    let (ok, said, free_after) = ntfsfix_and_free(&dir, &image);
    assert!(ok, "ntfsfix -n: {said}");
    // new.txt's 2 clusters taken, tozero.bin's 13 freed.
    assert_eq!(free_after as i64, free_before as i64 - 2 + 13, "$Bitmap");
    // ntfs-3g writes on after: new files take records and clusters of
    // their own (ours were marked used), and ours reads it all.
    let path = dir.join("after.img");
    fs::write(&path, &image).unwrap();
    assert!(Command::new(tool("ntfs-3g").unwrap()).arg(&path).arg(dir.join("m")).status().unwrap().success());
    for n in 0..30 {
        fs::write(dir.join("m").join(format!("dir/theirs {n}")), bytes(9000, n as u8)).unwrap();
    }
    fs::write(dir.join("m/dir/new.txt"), b"rewritten by ntfs-3g").unwrap();
    unmount(&dir);
    let mut v = Ntfs::mount(MemDevice(fs::read(&path).unwrap())).unwrap();
    for (path, want) in [("dir/zebra", b"zebra".to_vec()), ("fresh", b"fresh".to_vec()), ("dir/new.txt", b"rewritten by ntfs-3g".to_vec()), ("dir/theirs 29", bytes(9000, 29))] {
        let n = v.lookup(path).unwrap();
        let mut got = vec![0u8; want.len() + 1];
        assert_eq!(v.read(n, 0, &mut got).unwrap(), want.len(), "{path}");
        assert_eq!(&got[..want.len()], &want[..], "{path}");
    }
    fs::remove_dir_all(&dir).unwrap();
}

/// A device that takes only the first `allowed` writes: a cut after them.
struct Cut {
    bytes: Vec<u8>,
    allowed: usize,
    writes: usize,
}

impl Device for Cut {
    fn size(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read(&mut self, offset: u64, out: &mut [u8]) -> Result<(), DeviceError> {
        MemDevice(Vec::new()).read(0, &mut [])?;
        out.copy_from_slice(&self.bytes[offset as usize..offset as usize + out.len()]);
        Ok(())
    }
    fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), DeviceError> {
        self.writes += 1;
        if self.writes > self.allowed {
            return Ok(());
        }
        self.bytes[offset as usize..offset as usize + data.len()].copy_from_slice(data);
        Ok(())
    }
}

#[test]
fn a_cut_at_any_write_leaves_a_volume_ntfs_3g_mounts() {
    if !have_tools() {
        return;
    }
    let dir = scratch("w-cut");
    let image = make(&dir, &["-c", "4096"], 16, &fill_files);
    // Each operation: what it is, done on a mounted volume.
    type Op = fn(&mut Ntfs<Cut>) -> Result<(), Error>;
    let ops: [(&str, Op); 6] = [
        ("make", |v| {
            let parent = v.lookup("dir")?;
            let n = v.create(parent, "made")?;
            v.write(n, 0, b"made here")
        }),
        ("remove", |v| {
            let parent = v.lookup("many")?;
            v.remove(parent, "name number 007")
        }),
        ("grow", |v| {
            let n = v.lookup("big.bin")?;
            v.write(n, 600_000, b"past the end")
        }),
        ("out of the record", |v| {
            let n = v.lookup("dir/inner.txt")?;
            v.write(n, 3000, b"x")
        }),
        ("shrink", |v| {
            let n = v.lookup("mid.bin")?;
            v.truncate(n, 10)
        }),
        ("to nothing", |v| {
            let n = v.lookup("tozero.bin")?;
            v.truncate(n, 0)
        }),
    ];
    for (what, op) in ops {
        // How many writes the whole of it takes.
        let mut whole = Ntfs::mount(Cut { bytes: image.clone(), allowed: usize::MAX, writes: 0 }).unwrap();
        op(&mut whole).unwrap();
        whole.flush().unwrap();
        let total = whole.into_device().writes;
        assert!(total >= 2, "{what}: {total} writes");
        for allowed in 0..=total {
            let mut v = Ntfs::mount(Cut { bytes: image.clone(), allowed, writes: 0 }).unwrap();
            let _ = op(&mut v);
            let _ = v.flush();
            let cut = v.into_device().bytes;
            // Ours mounts it, to be written again.
            let ours = Ntfs::mount(MemDevice(cut.clone())).unwrap_or_else(|e| panic!("{what}, cut after {allowed} of {total}: ours: {e}"));
            assert_eq!(ours.read_only_because(), None, "{what}, cut after {allowed} of {total}");
            // ntfsfix finds it whole.
            let (ok, said, _) = ntfsfix_and_free(&dir, &cut);
            assert!(ok, "{what}, cut after {allowed} of {total}: ntfsfix -n: {said}");
            // ntfs-3g mounts it, and reads every file.
            for (path, got) in ntfs3g_reads(&dir, &cut, &PATHS) {
                assert!(got.is_ok(), "{what}, cut after {allowed} of {total}: ntfs-3g cannot read {path}: {:?}", got);
            }
        }
    }
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn what_is_not_written_is_refused_and_nothing_changes() {
    if !have_tools() {
        return;
    }
    let dir = scratch("w-refused");
    let image = make(&dir, &["-c", "4096"], 16, &|root: &Path| {
        fill_files(root);
        // Compressed (ntfs-3g compresses what it makes in a directory
        // marked so) and sparse.
        fs::create_dir(root.join("packed")).unwrap();
        let set = Command::new("setfattr").args(["-n", "system.ntfs_attrib_be", "-v", "0x00000800"]).arg(root.join("packed")).status();
        if set.is_ok_and(|s| s.success()) {
            fs::write(root.join("packed/file"), vec![b'a'; 100_000]).unwrap();
        }
        let sparse = fs::File::create(root.join("sparse")).unwrap();
        sparse.set_len(1_000_000).unwrap();
        use std::os::unix::fs::FileExt;
        sparse.write_all_at(b"x", 500_000).unwrap();
    });
    let mut v = Ntfs::mount(MemDevice(image.clone())).unwrap();
    let sparse = v.lookup("sparse").unwrap();
    assert_eq!(v.write(sparse, 0, b"y"), Err(Error::NotWritten("a sparse file")));
    if let Ok(packed) = v.lookup("packed/file") {
        assert_eq!(v.write(packed, 0, b"y"), Err(Error::NotWritten("a compressed file")));
    }
    let directory = v.lookup("dir").unwrap();
    assert_eq!(v.write(directory, 0, b"y"), Err(Error::IsDirectory));
    assert_eq!(v.write(9, 0, b"y"), Err(Error::NotWritten("the system's files")));
    assert!(v.into_device().0 == image, "a refusal wrote");
    // A volume marked dirty (by ntfs-3g's own tool): read, and nothing
    // written.
    let path = dir.join("dirty.img");
    fs::write(&path, &image).unwrap();
    let marked = Command::new("python3").args(["-I", "-c", MARK_DIRTY]).arg(&path).status().unwrap();
    assert!(marked.success());
    let left_dirty = fs::read(&path).unwrap();
    let mut v = Ntfs::mount(MemDevice(left_dirty.clone())).unwrap();
    let small = v.lookup("small.txt").unwrap();
    assert!(v.read_only_because().is_some());
    assert!(matches!(v.write(small, 0, b"J"), Err(Error::ReadOnly(_))));
    assert!(v.into_device().0 == left_dirty);
    fs::remove_dir_all(&dir).unwrap();
}

/// Sets $Volume's dirty flag in both its copies ($MFT's and $MFTMirr's
/// record 3), its update sequence kept: the volume as Windows leaves one
/// that wants chkdsk.
const MARK_DIRTY: &str = r#"
import struct, sys
path = sys.argv[1]
d = bytearray(open(path, "rb").read())
name = "$Volume".encode("utf-16-le")
done = 0
at = d.find(b"FILE")
while at >= 0:
    rec = d[at:at + 1024]
    if name in rec:
        a = struct.unpack_from("<H", rec, 0x14)[0]
        while struct.unpack_from("<I", rec, a)[0] != 0xFFFFFFFF:
            if struct.unpack_from("<I", rec, a)[0] == 0x70:
                v = a + struct.unpack_from("<H", rec, a + 0x14)[0] + 10
                d[at + v] |= 1
                done += 1
            a += struct.unpack_from("<I", rec, a + 4)[0]
    at = d.find(b"FILE", at + 1024)
assert done == 2, done
open(path, "wb").write(d)
"#;
