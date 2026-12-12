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
    let mut child = Command::new(tool("debugfs").unwrap()).env("DEBUGFS_PAGER", "__none__").args(["-f", "-"]).arg(&path).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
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
            // (Empty entries - inode 0, index blocks too - are listed.)
            (parts.len() >= 7 && parts[0].is_empty() && parts[1] != "0").then(|| parts[5..parts.len() - 2].join("/"))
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
    let mut child = Command::new(tool("debugfs").unwrap()).env("DEBUGFS_PAGER", "__none__").args(["-w", "-f", "-"]).arg(&path).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    child.stdin.take().unwrap().write_all(b"jo -c\njc\n").unwrap();
    child.wait_with_output().unwrap();
    let out = Command::new(tool("dumpe2fs").unwrap()).arg("-h").arg(&path).output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("journal_checksum_v3"), "debugfs jo -c did not turn the journal's checksums on");
    fs::read(&path).unwrap()
}

/// `image` with its big directories hashed (indexed) by e2fsck -fyD.
pub fn index(dir: &Path, image: &[u8]) -> Vec<u8> {
    let (fixed, code, said) = fsck_fix_with(dir, image, "-fyD");
    assert!(code <= 1, "e2fsck -fyD: {said}");
    fixed
}

pub fn fsck_fix_with(dir: &Path, image: &[u8], flags: &str) -> (Vec<u8>, i32, String) {
    let path = dir.join("fix.img");
    fs::write(&path, image).unwrap();
    let out = Command::new(tool("e2fsck").unwrap()).arg(flags).arg(&path).output().unwrap();
    (fs::read(&path).unwrap(), out.status.code().unwrap_or(8), String::from_utf8_lossy(&out.stdout).into_owned())
}

/// What a tree holds: each path, a directory's as None, a file's bytes,
/// a link count with each.
pub type Tree = BTreeMap<String, (u16, Option<Vec<u8>>)>;

/// debugfs (read only) with a script on stdin, on the image at `path`.
fn debugfs_on(path: &Path, script: &str) -> String {
    // The script from a file: a long one on a pipe loses output.
    let file = path.with_extension("script");
    fs::write(&file, script).unwrap();
    let out = Command::new(tool("debugfs").unwrap()).env("DEBUGFS_PAGER", "__none__").arg("-f").arg(&file).arg(path).output().unwrap();
    fs::remove_file(&file).unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// The whole tree under the root as debugfs reads it (lost+found left
/// out): names by ls, links by stat, bytes by dump - each a script of
/// many commands.
pub fn theirs(dir: &Path, image: &[u8]) -> Tree {
    let path = dir.join("theirs.img");
    fs::write(&path, image).unwrap();
    // (path, inode, a directory, a symbolic link)
    let mut found: Vec<(String, u32, bool, bool)> = Vec::new();
    let mut todo = vec![String::new()];
    while let Some(at) = todo.pop() {
        let out = debugfs_on(&path, &format!("ls -p \"/{at}\"\n"));
        for line in out.lines() {
            let parts: Vec<&str> = line.split('/').collect();
            if parts.len() < 7 || !parts[0].is_empty() {
                continue;
            }
            let name = parts[5..parts.len() - 2].join("/");
            // (An empty entry - inode 0 - is listed too.)
            if name == "." || name == ".." || parts[1] == "0" || (at.is_empty() && name == "lost+found") {
                continue;
            }
            let full = if at.is_empty() { name } else { format!("{at}/{name}") };
            let directory = parts[2].starts_with("04");
            if directory {
                todo.push(full.clone());
            }
            found.push((full, parts[1].parse().unwrap(), directory, parts[2].starts_with("12")));
        }
    }
    // Links: one stat each, in order.
    let script: String = found.iter().map(|f| format!("stat <{}>\n", f.1)).collect();
    let out = debugfs_on(&path, &script);
    let links: Vec<u16> = out.match_indices("Links: ").map(|(i, _)| out[i + 7..].split_whitespace().next().unwrap().parse().unwrap()).collect();
    // A fast link's target, from its stat (dump reads no block of it).
    let fast: Vec<Option<Vec<u8>>> = out
        .split("debugfs: stat <")
        .skip(1)
        .map(|chunk| {
            let line = chunk.lines().find(|l| l.starts_with("Fast link dest: \""))?;
            let quoted = &line["Fast link dest: \"".len()..];
            Some(quoted[..quoted.rfind('"')?].as_bytes().to_vec())
        })
        .collect();
    assert_eq!(links.len(), found.len(), "debugfs stat: {}", &out[out.len().saturating_sub(3000)..]);
    let dumped = dir.join("dumped");
    let _ = fs::remove_dir_all(&dumped);
    fs::create_dir_all(&dumped).unwrap();
    let script: String = found.iter().enumerate().filter(|(n, f)| !f.2 && fast.get(*n).is_none_or(Option::is_none)).map(|(n, f)| format!("dump <{}> {}\n", f.1, dumped.join(n.to_string()).display())).collect();
    debugfs_on(&path, &script);
    let mut tree = Tree::new();
    for (n, (full, _, directory, _)) in found.into_iter().enumerate() {
        let bytes = if directory {
            None
        } else if let Some(Some(target)) = fast.get(n) {
            Some(target.clone())
        } else {
            Some(fs::read(dumped.join(n.to_string())).unwrap_or_else(|_| panic!("debugfs dump {full}")))
        };
        tree.insert(full, (links[n], bytes));
    }
    fs::remove_dir_all(&dumped).unwrap();
    fs::remove_file(&path).unwrap();
    tree
}

/// The same tree as ours reads it.
pub fn ours_tree(image: Vec<u8>) -> Tree {
    let mut v = ext4::Ext4::mount(ext4::MemDevice(image)).unwrap();
    let mut tree = Tree::new();
    let mut todo = vec![(String::new(), ext4::ROOT)];
    while let Some((at, number)) = todo.pop() {
        for e in v.list(number).unwrap() {
            if at.is_empty() && e.name == "lost+found" {
                continue;
            }
            let path = if at.is_empty() { e.name.clone() } else { format!("{at}/{}", e.name) };
            let stat = v.stat(e.inode).unwrap();
            if stat.kind == ext4::Kind::Directory {
                tree.insert(path.clone(), (stat.links, None));
                todo.push((path, e.inode));
            } else if stat.kind == ext4::Kind::Symlink {
                tree.insert(path, (stat.links, Some(v.read_link(e.inode).unwrap())));
            } else {
                let mut out = vec![0u8; stat.size as usize];
                v.read(e.inode, 0, &mut out).unwrap();
                tree.insert(path, (stat.links, Some(out)));
            }
        }
    }
    tree
}

/// What dumpe2fs -h says of `image`'s features, block size and journal,
/// printed into the test's log (cargo test -- --nocapture shows it);
/// for `name` "default" (mkfs.ext4 with this host's own defaults), also
/// checked to be what Linux disks are made with today.
pub fn features(dir: &Path, name: &str, image: &[u8]) -> String {
    let path = dir.join("features.img");
    fs::write(&path, image).unwrap();
    let out = Command::new(tool("dumpe2fs").unwrap()).arg("-h").arg(&path).output().unwrap();
    fs::remove_file(&path).unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let wanted = ["Filesystem features:", "Block size:", "Inode size:", "Journal features:", "Journal checksum type:"];
    let said: String = text.lines().filter(|l| wanted.iter().any(|w| l.starts_with(w))).map(|l| format!("  {l}\n")).collect();
    println!("{name}: dumpe2fs -h\n{said}");
    if name == "default" || name == "csum-64bit" {
        let line = text.lines().find(|l| l.starts_with("Filesystem features:")).unwrap_or("");
        for feature in ["has_journal", "extent", "64bit", "flex_bg", "metadata_csum", "dir_index", "huge_file", "dir_nlink", "extra_isize", "sparse_super", "large_file", "filetype"] {
            assert!(line.split_whitespace().any(|f| f == feature), "{name}: mkfs.ext4 made no {feature}: {said}");
        }
        assert!(text.lines().any(|l| l.starts_with("Block size:") && l.ends_with(" 4096")), "{name}: not 4 KiB blocks: {said}");
    }
    said
}
