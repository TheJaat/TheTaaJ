//! What the write tests share (ext4-3): Linux's own tools, run on images
//! - mkfs.ext4 -d to make them, e2fsck to check (and replay) them,
//! debugfs to read them as Linux's code does - and a device cut off
//! after so many writes.

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use ext4::{Device, DeviceError};

pub fn tool(name: &str) -> Option<PathBuf> {
    ["/usr/sbin", "/sbin", "/usr/bin", "/bin"].iter().map(|d| Path::new(d).join(name)).find(|p| p.exists())
}

pub fn have_tools() -> bool {
    let ok = ["mkfs.ext4", "e2fsck", "debugfs"].iter().all(|t| tool(t).is_some());
    if !ok {
        eprintln!("mkfs.ext4, e2fsck or debugfs is not installed (sudo apt install e2fsprogs): not tested");
    }
    ok
}

pub fn bytes(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed) ^ (i >> 11) as u8).collect()
}

/// A test's directory, emptied.
pub fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// A volume of `mib` MiB made by mkfs.ext4 with `args` from the tree
/// `fill` makes, checked clean by e2fsck.
pub fn make(dir: &Path, args: &[&str], mib: u32, fill: &dyn Fn(&Path)) -> Vec<u8> {
    let tree = dir.join("tree");
    let _ = fs::remove_dir_all(&tree);
    fs::create_dir_all(&tree).unwrap();
    fill(&tree);
    let image = dir.join("made.img");
    let _ = fs::remove_file(&image);
    let out = Command::new(tool("mkfs.ext4").unwrap()).args(["-q", "-F", "-E", "root_owner"]).args(args).arg("-d").arg(&tree).arg(&image).arg(format!("{mib}M")).output().unwrap();
    assert!(out.status.success(), "mkfs.ext4 {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    let (clean, said) = fsck(dir, &fs::read(&image).unwrap());
    assert!(clean, "mkfs.ext4 {args:?}: not clean: {said}");
    fs::remove_dir_all(&tree).unwrap();
    fs::read(&image).unwrap()
}

/// e2fsck -fn's verdict on `image`, and what it said.
pub fn fsck(dir: &Path, image: &[u8]) -> (bool, String) {
    let path = dir.join("check.img");
    fs::write(&path, image).unwrap();
    let out = Command::new(tool("e2fsck").unwrap()).args(["-f", "-n"]).arg(&path).output().unwrap();
    (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr))
}

/// `image` after e2fsck -fy (the journal replayed, anything wrong
/// mended): the image, and e2fsck's exit code.
pub fn fsck_fix(dir: &Path, image: &[u8]) -> (Vec<u8>, i32, String) {
    let path = dir.join("fix.img");
    fs::write(&path, image).unwrap();
    let out = Command::new(tool("e2fsck").unwrap()).args(["-f", "-y"]).arg(&path).output().unwrap();
    (fs::read(&path).unwrap(), out.status.code().unwrap_or(8), String::from_utf8_lossy(&out.stdout).into_owned())
}

/// debugfs (read only) with a script on stdin, on `image`: its output.
pub fn debugfs(dir: &Path, image: &[u8], script: &str) -> String {
    let path = dir.join("debugfs.img");
    fs::write(&path, image).unwrap();
    let mut child = Command::new(tool("debugfs").unwrap()).args(["-f", "-"]).arg(&path).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr)
}

/// The files at `paths` as debugfs reads them (None: not there).
pub fn dump(dir: &Path, image: &[u8], paths: &[&str]) -> BTreeMap<String, Option<Vec<u8>>> {
    let out = dir.join("dumped");
    let _ = fs::remove_dir_all(&out);
    fs::create_dir_all(&out).unwrap();
    let script: String = paths.iter().enumerate().map(|(n, p)| format!("dump \"{p}\" {}\n", out.join(n.to_string()).display())).collect();
    debugfs(dir, image, &script);
    let found = paths.iter().enumerate().map(|(n, p)| (p.to_string(), fs::read(out.join(n.to_string())).ok())).collect();
    fs::remove_dir_all(&out).unwrap();
    found
}

/// The names in directory `path` as debugfs lists them (not "." or
/// ".."), sorted.
pub fn names(dir: &Path, image: &[u8], path: &str) -> Vec<String> {
    let out = debugfs(dir, image, &format!("ls -p \"{path}\"\n"));
    let mut names: Vec<String> = out
        .lines()
        .filter_map(|l| {
            let parts: Vec<&str> = l.split('/').collect();
            (parts.len() >= 7 && parts[0].is_empty()).then(|| parts[5..parts.len() - 2].join("/"))
        })
        .filter(|n| n != "." && n != "..")
        .collect();
    names.sort();
    names
}

/// A device that takes only its first `allowed` writes: cut off after
/// them.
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
        let end = offset as usize + data.len();
        self.bytes.get_mut(offset as usize..end).ok_or(DeviceError("write past the end"))?.copy_from_slice(data);
        Ok(())
    }
}

/// `image` with its journal's checksums turned on (v3, and 64-bit tags),
/// as Linux's mount turns them on with metadata_csum: by debugfs's
/// `jo -c`.
pub fn journal_v3(dir: &Path, image: &[u8]) -> Vec<u8> {
    let path = dir.join("v3.img");
    fs::write(&path, image).unwrap();
    let mut child = Command::new(tool("debugfs").unwrap()).args(["-w", "-f", "-"]).arg(&path).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"jo -c\njc\n").unwrap();
    child.wait_with_output().unwrap();
    let out = Command::new(tool("dumpe2fs").unwrap()).arg("-h").arg(&path).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("journal_checksum_v3"), "debugfs jo -c did not turn the journal's checksums on");
    fs::read(&path).unwrap()
}
