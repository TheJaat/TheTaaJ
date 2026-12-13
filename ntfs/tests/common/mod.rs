//! What the write tests share: Linux's NTFS tools, run on images.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use ntfs::{Device, DeviceError, MemDevice};

pub fn tool(name: &str) -> Option<PathBuf> {
    ["/usr/sbin", "/sbin", "/usr/bin", "/bin"].iter().map(|d| Path::new(d).join(name)).find(|p| p.exists())
}

pub fn have_tools() -> bool {
    let ok = ["mkntfs", "ntfs-3g", "fusermount", "ntfsinfo", "ntfsfix"].iter().all(|t| tool(t).is_some()) && Path::new("/dev/fuse").exists();
    if !ok {
        eprintln!("skipped: mkntfs, ntfs-3g, ntfsinfo, ntfsfix or FUSE is not here (sudo apt install ntfs-3g fuse3): not tested");
    }
    ok
}

pub fn bytes(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(29).wrapping_add(seed) ^ (i >> 10) as u8).collect()
}

/// A test's directory, emptied (and anything mounted in it let go).
pub fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = Command::new(tool("fusermount").unwrap()).arg("-u").arg(dir.join("m")).output();
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("m")).unwrap();
    dir
}

/// ntfs-3g's mount at `dir`/m let go - again, while it is still busy.
pub fn unmount(dir: &Path) {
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
pub fn make(dir: &Path, args: &[&str], mib: u64, fill: &dyn Fn(&Path)) -> Vec<u8> {
    let image = dir.join("v.img");
    fs::File::create(&image).unwrap().set_len(mib << 20).unwrap();
    let made = Command::new(tool("mkntfs").unwrap()).args(["-F", "-Q", "-q"]).args(args).arg(&image).output().unwrap();
    assert!(made.status.success(), "mkntfs {args:?}: {}", String::from_utf8_lossy(&made.stderr));
    let mounted = Command::new(tool("ntfs-3g").unwrap()).arg(&image).arg(dir.join("m")).status().unwrap();
    assert!(mounted.success(), "ntfs-3g");
    fill(&dir.join("m"));
    unmount(dir);
    fs::read(&image).unwrap()
}

/// ntfs-3g, mounted read-only on `image`: `look` run on its root; the
/// mount's error, if it does not mount.
pub fn with_ntfs3g<T>(dir: &Path, image: &[u8], look: &mut dyn FnMut(&Path) -> T) -> Result<T, String> {
    let path = dir.join("check.img");
    fs::write(&path, image).unwrap();
    let mounted = Command::new(tool("ntfs-3g").unwrap()).arg(&path).arg(dir.join("m")).args(["-o", "ro"]).output().unwrap();
    if !mounted.status.success() {
        return Err(String::from_utf8_lossy(&mounted.stderr).into_owned());
    }
    let out = look(&dir.join("m"));
    unmount(dir);
    Ok(out)
}

/// The names ntfs-3g lists in `directory`, sorted; or its error.
pub fn listed(root: &Path, directory: &str) -> Result<Vec<String>, String> {
    let mut names: Vec<String> = fs::read_dir(root.join(directory)).map_err(|e| e.to_string())?.map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    Ok(names)
}

/// ntfsfix -n's verdict and what it said, and ntfsinfo's free clusters.
pub fn ntfsfix_and_free(dir: &Path, image: &[u8]) -> (bool, String, u64) {
    let path = dir.join("check.img");
    fs::write(&path, image).unwrap();
    let fix = Command::new(tool("ntfsfix").unwrap()).arg("-n").arg(&path).output().unwrap();
    let info = Command::new(tool("ntfsinfo").unwrap()).arg("-m").arg(&path).output().unwrap();
    let text = String::from_utf8_lossy(&info.stdout).into_owned();
    let free = text.lines().find_map(|l| l.trim().strip_prefix("Free Clusters:")).and_then(|v| v.split_whitespace().next()?.parse().ok()).unwrap_or(0);
    (fix.status.success(), String::from_utf8_lossy(&fix.stdout).into_owned(), free)
}

/// A device that takes only the first `allowed` writes: a cut after them.
pub struct Cut {
    pub bytes: Vec<u8>,
    pub allowed: usize,
    pub writes: usize,
}

impl Device for Cut {
    fn size(&self) -> u64 {
        self.bytes.len() as u64
    }
    fn read(&mut self, offset: u64, out: &mut [u8]) -> Result<(), DeviceError> {
        let end = offset as usize + out.len();
        out.copy_from_slice(self.bytes.get(offset as usize..end).ok_or(DeviceError("read past the end"))?);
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

/// A list of names, as a map of their contents (for comparisons).
pub fn set_of(names: &[String]) -> BTreeMap<String, ()> {
    names.iter().map(|n| (n.clone(), ())).collect()
}

pub fn mem(bytes: Vec<u8>) -> MemDevice {
    MemDevice(bytes)
}
