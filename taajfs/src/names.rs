//! The names map as a tree (version 13): the paths of each numbered
//! file (J112), kept by directory instead of whole, in a B+tree
//! (`btree`) of the names map's file.
//!
//! Version 11 kept a list of (number, path), written whole whenever a
//! numbered file was made, renamed or removed; and renaming a directory
//! rewrote the path of every file under it. Here each directory that
//! holds a numbered file, or holds one that does, has a number of its
//! own -
//! the root is 1 - and a record is never longer than one name:
//!
//!   'f' number dir name  -> number   file `number` is called `name` in `dir`
//!   'd' dir name         -> parent   directory `dir` is `name` in `parent`
//!   'p' parent name      -> dir      the same, found from its name
//!   'n'                  -> next     the next directory's number
//!
//! (numbers big end first, so a file's names, or a directory's, are
//! next to each other.) Renaming a directory changes its two records,
//! whatever is under it. A directory's records go when it is removed;
//! one renamed over an empty one takes its place.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use alloc::collections::BTreeMap;

use crate::btree::{Nodes, Record, Tree, NAMES_KIND};
use crate::format::Names;

/// The root directory's number.
const ROOT: u32 = 1;
/// The deepest a path may be, as the volume allows: past this, a chain
/// of directories is a loop.
const DEPTH_MAX: usize = 64;

fn file_key(number: u32, dir: u32, name: &str) -> Vec<u8> {
    let mut key = Vec::with_capacity(9 + name.len());
    key.push(b'f');
    key.extend_from_slice(&number.to_be_bytes());
    key.extend_from_slice(&dir.to_be_bytes());
    key.extend_from_slice(name.as_bytes());
    key
}

fn tagged(tag: u8, number: u32, name: &str) -> Vec<u8> {
    let mut key = Vec::with_capacity(5 + name.len());
    key.push(tag);
    key.extend_from_slice(&number.to_be_bytes());
    key.extend_from_slice(name.as_bytes());
    key
}

/// The path split into its directory and its last name ("" for the
/// root's).
fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

fn number_at(key: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(key[at..at + 4].try_into().expect("4 bytes"))
}

/// The names map as a tree.
#[derive(Debug, Clone)]
pub struct NameTree {
    pub tree: Tree,
}

impl NameTree {
    /// An empty one: no directory but the root.
    pub fn new() -> NameTree {
        let mut tree = Tree::new("names", NAMES_KIND);
        // In memory: nothing is read.
        let _ = tree.insert(&mut crate::btree::Whole(&[]), (alloc::vec![b'n'], ROOT + 1));
        NameTree { tree }
    }

    /// One holding what a list (version 11) holds.
    pub fn from_names(names: &Names) -> NameTree {
        let mut tree = NameTree::new();
        let mut nodes = crate::btree::Whole(&[]);
        for (number, path) in &names.entries {
            let _ = tree.insert(&mut nodes, *number, path);
        }
        tree
    }

    /// The tree whose header is `block`.
    pub fn parse_header(block: &[u8]) -> Result<NameTree, String> {
        let tree = Tree::parse_header(block)?;
        if tree.kind != NAMES_KIND {
            return Err("a tree, but not of the names map".into());
        }
        Ok(NameTree { tree })
    }

    /// The records whose keys start with `prefix`.
    fn with_prefix<N: Nodes>(&mut self, nodes: &mut N, prefix: &[u8]) -> Result<Vec<Record>, N::Error> {
        let mut to = prefix.to_vec();
        to.resize(prefix.len() + 256, 0xff);
        let mut found = self.tree.range(nodes, Some(prefix), Some(&to))?;
        found.retain(|(key, _)| key.starts_with(prefix));
        Ok(found)
    }

    /// The one value of the record keyed `key`, if there is one.
    fn value<N: Nodes>(&mut self, nodes: &mut N, key: &[u8]) -> Result<Option<u32>, N::Error> {
        let found = self.tree.range(nodes, Some(key), Some(key))?;
        match found.as_slice() {
            [] => Ok(None),
            [(_, value)] => Ok(Some(*value)),
            _ => Err(nodes.corrupt(format!("the names map has {} records of one key", found.len()))),
        }
    }

    /// The number of the directory `path` ("" the root): None if it has
    /// none, or given one now (`make`), with every directory above it.
    fn dir<N: Nodes>(&mut self, nodes: &mut N, path: &str, make: bool) -> Result<Option<u32>, N::Error> {
        let mut here = ROOT;
        for name in path.split('/').filter(|n| !n.is_empty()) {
            let key = tagged(b'p', here, name);
            here = match self.value(nodes, &key)? {
                Some(dir) => dir,
                None if !make => return Ok(None),
                None => {
                    let next = self.value(nodes, b"n")?.ok_or_else(|| nodes.corrupt("the names map has no next number".into()))?;
                    let after = next.checked_add(1).ok_or_else(|| nodes.corrupt("the names map's numbers are used up".into()))?;
                    self.tree.remove(nodes, &(alloc::vec![b'n'], next))?;
                    self.tree.insert(nodes, (alloc::vec![b'n'], after))?;
                    self.tree.insert(nodes, (key, next))?;
                    self.tree.insert(nodes, (tagged(b'd', next, name), here))?;
                    next
                }
            };
        }
        Ok(Some(here))
    }

    /// The path of directory `dir`, from the root ("" for the root).
    fn dir_path<N: Nodes>(&mut self, nodes: &mut N, mut dir: u32) -> Result<String, N::Error> {
        let mut names = Vec::new();
        while dir != ROOT {
            if names.len() > DEPTH_MAX {
                return Err(nodes.corrupt(format!("the names map's directories go round in a loop at {dir}")));
            }
            let found = self.with_prefix(nodes, &tagged(b'd', dir, ""))?;
            let [(key, parent)] = found.as_slice() else {
                return Err(nodes.corrupt(format!("the names map has {} records of directory {dir}", found.len())));
            };
            names.push(String::from_utf8_lossy(&key[5..]).into_owned());
            dir = *parent;
        }
        names.reverse();
        Ok(names.join("/"))
    }

    /// Adds the name `path` of file `number`; false if it was there.
    pub fn insert<N: Nodes>(&mut self, nodes: &mut N, number: u32, path: &str) -> Result<bool, N::Error> {
        let (dir, name) = split(path);
        let dir = self.dir(nodes, dir, true)?.expect("made");
        self.tree.insert(nodes, (file_key(number, dir, name), number))
    }

    /// Takes the name `path` of file `number` out; whether it was there.
    pub fn remove<N: Nodes>(&mut self, nodes: &mut N, number: u32, path: &str) -> Result<bool, N::Error> {
        let (dir, name) = split(path);
        let Some(dir) = self.dir(nodes, dir, false)? else { return Ok(false) };
        self.tree.remove(nodes, &(file_key(number, dir, name), number))
    }

    /// The paths of file `number`, in order.
    pub fn paths<N: Nodes>(&mut self, nodes: &mut N, number: u32) -> Result<Vec<String>, N::Error> {
        let mut paths = Vec::new();
        let mut prefix = alloc::vec![b'f'];
        prefix.extend_from_slice(&number.to_be_bytes());
        for (key, _) in self.with_prefix(nodes, &prefix)? {
            if key.len() < 9 {
                return Err(nodes.corrupt(format!("a name of file {number} of {} bytes", key.len())));
            }
            let dir = self.dir_path(nodes, number_at(&key, 5))?;
            let name = String::from_utf8_lossy(&key[9..]);
            paths.push(if dir.is_empty() { name.into_owned() } else { format!("{dir}/{name}") });
        }
        paths.sort();
        Ok(paths)
    }

    /// A rename: the name `from` of file `number` is `to`. Whether it
    /// was a name the map has.
    pub fn moved_file<N: Nodes>(&mut self, nodes: &mut N, number: u32, from: &str, to: &str) -> Result<bool, N::Error> {
        if !self.remove(nodes, number, from)? {
            return Ok(false);
        }
        self.insert(nodes, number, to)?;
        Ok(true)
    }

    /// A rename of the directory `from` to `to`: its two records, and
    /// nothing under it. Whether the map has it. A directory at `to`
    /// - empty, or the rename would be refused - gives way.
    pub fn moved_dir<N: Nodes>(&mut self, nodes: &mut N, from: &str, to: &str) -> Result<bool, N::Error> {
        let Some(dir) = self.dir(nodes, from, false)? else { return Ok(false) };
        if self.dir(nodes, to, false)?.is_some_and(|there| there != dir) {
            self.dir_removed(nodes, to)?;
        }
        let (old_parent, old_name) = split(from);
        let old_parent = self.dir(nodes, old_parent, false)?.ok_or_else(|| nodes.corrupt(format!("the names map has {from} but not what holds it")))?;
        self.tree.remove(nodes, &(tagged(b'p', old_parent, old_name), dir))?;
        self.tree.remove(nodes, &(tagged(b'd', dir, old_name), old_parent))?;
        let (new_parent, new_name) = split(to);
        let new_parent = self.dir(nodes, new_parent, true)?.expect("made");
        self.tree.insert(nodes, (tagged(b'p', new_parent, new_name), dir))?;
        self.tree.insert(nodes, (tagged(b'd', dir, new_name), new_parent))?;
        Ok(true)
    }

    /// The directory `path` is gone (it was empty): its records go too.
    /// Whether it had any.
    pub fn dir_removed<N: Nodes>(&mut self, nodes: &mut N, path: &str) -> Result<bool, N::Error> {
        let Some(dir) = self.dir(nodes, path, false)? else { return Ok(false) };
        if dir == ROOT {
            return Ok(false);
        }
        let (parent, name) = split(path);
        let parent = self.dir(nodes, parent, false)?.ok_or_else(|| nodes.corrupt(format!("the names map has {path} but not what holds it")))?;
        self.tree.remove(nodes, &(tagged(b'p', parent, name), dir))?;
        self.tree.remove(nodes, &(tagged(b'd', dir, name), parent))?;
        Ok(true)
    }

    /// Every name, as a list has them, the tree and its records checked:
    /// each directory found both ways, every file's directory a chain to
    /// the root, no number past the next. What `check` reads it by.
    pub fn check_all<N: Nodes>(&mut self, nodes: &mut N) -> Result<Names, N::Error> {
        let records = self.tree.check_all(nodes)?;
        let mut dirs: BTreeMap<u32, (u32, String)> = BTreeMap::new();
        let mut by_name: BTreeMap<(u32, String), u32> = BTreeMap::new();
        let mut files: Vec<(u32, u32, String)> = Vec::new();
        let mut next = None;
        let text = |bytes: &[u8]| core::str::from_utf8(bytes).map(String::from);
        for (key, value) in &records {
            let bad = || format!("a record {key:?} that the names map cannot have");
            match (key.first(), key.len()) {
                (Some(b'n'), 1) => next = Some(*value),
                (Some(b'd'), 6..) => {
                    let name = text(&key[5..]).map_err(|_| nodes.corrupt(bad()))?;
                    dirs.insert(number_at(key, 1), (*value, name));
                }
                (Some(b'p'), 6..) => {
                    let name = text(&key[5..]).map_err(|_| nodes.corrupt(bad()))?;
                    if by_name.insert((number_at(key, 1), name), *value).is_some() {
                        return Err(nodes.corrupt(bad()));
                    }
                }
                (Some(b'f'), 10..) => {
                    let name = text(&key[9..]).map_err(|_| nodes.corrupt(bad()))?;
                    if number_at(key, 1) != *value || name.contains('/') {
                        return Err(nodes.corrupt(bad()));
                    }
                    files.push((*value, number_at(key, 5), name));
                }
                _ => return Err(nodes.corrupt(bad())),
            }
        }
        let next = next.ok_or_else(|| nodes.corrupt("the names map has no next number".into()))?;
        if dirs.len() != by_name.len() || dirs.iter().any(|(dir, (parent, name))| by_name.get(&(*parent, name.clone())) != Some(dir)) {
            return Err(nodes.corrupt("the names map's directories are not the same found by number and by name".into()));
        }
        if dirs.keys().any(|&dir| dir <= ROOT || dir >= next) {
            return Err(nodes.corrupt(format!("the names map has a directory numbered outside 2 to {next}")));
        }
        let path_of = |mut dir: u32| -> Option<String> {
            let mut names = Vec::new();
            while dir != ROOT {
                let (parent, name) = dirs.get(&dir)?;
                names.push(name.as_str());
                dir = *parent;
                if names.len() > DEPTH_MAX {
                    return None;
                }
            }
            names.reverse();
            Some(names.join("/"))
        };
        let mut names = Names::default();
        for (number, dir, name) in files {
            let dir = path_of(dir).ok_or_else(|| nodes.corrupt(format!("file {number}'s directory {dir} does not lead to the root")))?;
            names.insert(number, &if dir.is_empty() { name } else { format!("{dir}/{name}") });
        }
        Ok(names)
    }
}

impl Default for NameTree {
    fn default() -> NameTree {
        NameTree::new()
    }
}

/// The names map's file read whole, either layout (a list, versions 11
/// and 12; a tree, 13): its names, checked.
pub fn read_names(bytes: &[u8]) -> Result<Names, String> {
    if !crate::btree::is_tree(bytes) {
        return Names::parse(bytes);
    }
    let mut whole = crate::btree::Whole(bytes);
    let mut tree = NameTree::parse_header(bytes.get(..crate::format::BLOCK_SIZE).ok_or("its header is cut short")?)?;
    tree.check_all(&mut whole)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::btree::Whole;
    use crate::format::{empty_block, Block};

    /// The tree written out and read back whole, as a check reads it.
    fn written(tree: &mut NameTree) -> Vec<u8> {
        let mut blocks: Vec<Block> = alloc::vec![empty_block(); tree.tree.node_count() as usize];
        for (number, block) in tree.tree.written() {
            blocks[number as usize] = block;
        }
        blocks.iter().flat_map(|b| b.iter().copied()).collect()
    }

    #[test]
    fn names_kept_by_directory_read_back_as_paths() {
        let mut tree = NameTree::new();
        let n = &mut Whole(&[]);
        assert!(tree.insert(n, 7, "mail/old/a").unwrap());
        assert!(tree.insert(n, 7, "b").unwrap());
        assert!(tree.insert(n, 9, "mail/c").unwrap());
        assert!(!tree.insert(n, 9, "mail/c").unwrap());
        assert_eq!(tree.paths(n, 7).unwrap(), ["b", "mail/old/a"]);
        // A directory renamed: its two records, and every path under it.
        assert!(tree.moved_dir(n, "mail", "post/box").unwrap());
        assert_eq!(tree.paths(n, 7).unwrap(), ["b", "post/box/old/a"]);
        assert_eq!(tree.paths(n, 9).unwrap(), ["post/box/c"]);
        assert!(!tree.moved_dir(n, "none", "x").unwrap());
        assert!(tree.moved_file(n, 9, "post/box/c", "c2").unwrap());
        assert!(!tree.moved_file(n, 9, "post/box/c", "c3").unwrap());
        assert!(tree.remove(n, 7, "post/box/old/a").unwrap() && !tree.remove(n, 7, "nowhere/a").unwrap());
        assert!(tree.dir_removed(n, "post/box/old").unwrap() && !tree.dir_removed(n, "post/box/old").unwrap());
        let mut expected = Names::default();
        expected.insert(7, "b");
        expected.insert(9, "c2");
        assert_eq!(read_names(&written(&mut tree)).unwrap(), expected);
    }

    #[test]
    fn a_path_as_deep_and_long_as_the_volume_allows_reads_back() {
        let mut tree = NameTree::new();
        let n = &mut Whole(&[]);
        // 16 directories and the file, each name as long as one can be.
        let long: Vec<String> = (0..17).map(|i| format!("{i:02}{}", "d".repeat(crate::format::LONG_NAME_MAX - 2))).collect();
        let path = long.join("/");
        tree.insert(n, 3, &path).unwrap();
        assert_eq!(tree.paths(n, 3).unwrap(), [path.clone()]);
        assert_eq!(read_names(&written(&mut tree)).unwrap().entries, [(3, path)]);
    }

    #[test]
    fn a_directory_renamed_over_an_empty_one_takes_its_place() {
        let mut tree = NameTree::new();
        let n = &mut Whole(&[]);
        tree.insert(n, 1, "a/x").unwrap();
        tree.insert(n, 2, "b/y").unwrap();
        tree.remove(n, 2, "b/y").unwrap();
        // b is empty now, and a is renamed over it.
        assert!(tree.moved_dir(n, "a", "b").unwrap());
        assert_eq!(tree.paths(n, 1).unwrap(), ["b/x"]);
        assert_eq!(read_names(&written(&mut tree)).unwrap().entries, [(1, String::from("b/x"))]);
    }

    #[test]
    fn a_list_becomes_a_tree_with_the_same_names() {
        let mut list = Names::default();
        for i in 1..300u32 {
            list.insert(i, &format!("d{}/e{}/f{i}", i % 7, i % 3));
        }
        let mut tree = NameTree::from_names(&list);
        assert_eq!(read_names(&written(&mut tree)).unwrap(), list);
        assert_eq!(read_names(&list.to_bytes()).unwrap(), list);
    }

    #[test]
    fn a_names_tree_that_is_not_one_is_refused_and_says_why() {
        let bad = |records: &[(&[u8], u32)]| -> String {
            let mut tree = NameTree::new();
            for (key, value) in records {
                tree.tree.insert(&mut Whole(&[]), (key.to_vec(), *value)).unwrap();
            }
            read_names(&written(&mut tree)).unwrap_err()
        };
        assert!(bad(&[(b"x", 1)]).contains("cannot have"));
        // A directory by number with no record by name.
        assert!(bad(&[(b"d\0\0\0\x02a", 1)]).contains("not the same"));
        // Both ways, but numbered past the next number (2).
        assert!(bad(&[(b"d\0\0\0\x05a", 1), (b"p\0\0\0\x01a", 5)]).contains("outside"));
        // A file in a directory the map does not have.
        assert!(bad(&[(b"f\0\0\0\x07\0\0\0\x09a", 7)]).contains("does not lead"));
        // A file's record whose number is not its value.
        assert!(bad(&[(b"f\0\0\0\x07\0\0\0\x01a", 8)]).contains("cannot have"));
        let mut tree = NameTree::new();
        tree.tree.remove(&mut Whole(&[]), &(alloc::vec![b'n'], 2)).unwrap();
        assert!(read_names(&written(&mut tree)).unwrap_err().contains("no next number"));
        let mut index = crate::btree::Tree::new("rating", crate::format::attribute_type::INT32);
        let mut blocks = alloc::vec![empty_block(); 2];
        for (number, block) in index.written() {
            blocks[number as usize] = block;
        }
        assert!(NameTree::parse_header(&blocks[0]).unwrap_err().contains("not of the names map"));
    }

    #[test]
    fn a_names_tree_damaged_under_a_change_refuses_the_change_and_says_why() {
        // A tree with "a/x" (file 7; directory a is 2), then one record
        // changed as a bad disk would; what each lookup through it says.
        let n = &mut Whole(&[]);
        let made = || {
            let mut tree = NameTree::new();
            tree.insert(&mut Whole(&[]), 7, "a/x").unwrap();
            tree
        };
        let a = tagged(b'p', ROOT, "a");
        let up = tagged(b'd', 2, "a");
        // Two numbers for one name: a new name under it is refused.
        let mut tree = made();
        tree.tree.insert(n, (a.clone(), 3)).unwrap();
        assert!(tree.insert(n, 8, "a/y").unwrap_err().contains("2 records of one key"));
        // Directory a's way up leads to itself: a loop, not a hang.
        let mut tree = made();
        tree.tree.remove(n, &(up.clone(), ROOT)).unwrap();
        tree.tree.insert(n, (up.clone(), 2)).unwrap();
        assert!(tree.paths(n, 7).unwrap_err().contains("go round in a loop at 2"));
        // No way up at all.
        let mut tree = made();
        tree.tree.remove(n, &(up, ROOT)).unwrap();
        assert!(tree.paths(n, 7).unwrap_err().contains("0 records of directory 2"));
        // A file's record too short to hold its directory.
        let mut tree = made();
        tree.tree.insert(n, (b"f\0\0\0\x07".to_vec(), 7)).unwrap();
        assert!(tree.paths(n, 7).unwrap_err().contains("a name of file 7 of 5 bytes"));
        // The default is a new, empty map.
        assert_eq!(NameTree::default().paths(n, 7).unwrap(), Vec::<String>::new());
    }
}
