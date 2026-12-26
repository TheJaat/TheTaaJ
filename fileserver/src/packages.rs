//! /system's files (J99, packagefs): the files of every package in use,
//! shown together under one tree, read-only, and never unpacked.
//!
//! A package stays one file on the disk. The `packages` service checks
//! each one in use (its signature, the `pkg` crate) and hands this store
//! a `Layer` for it: every file it has and where that file's bytes are
//! in the package. This store joins the layers into one tree - their
//! directories merged, everything else each layer's own - and reads a
//! file's bytes through a `Source`, from the package file, when asked.
//!
//! ```text
//!   system/packages/ls.pkg        bin/ls
//!   system/packages/libc.pkg      lib/libc.a, include/stdio.h, ...
//!                          =>  /system: bin/ls, lib/libc.a, include/...
//! ```
//!
//! Two layers may not both have one path, unless both make it a
//! directory; nor may one have a file where another has a directory
//! (`new` says which, and the service uses none of the set). A
//! directory no layer names but one of its files is in is there all the
//! same.
//!
//! Nothing here changes: every change is refused (ReadOnly), as /proc
//! refuses them. What is in use changes only by the service making a
//! new store from a new set of layers.
//!
//! Pure logic, tested here on the host; the service is
//! user/src/bin/packages.rs.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use crate::protocol::{FileMeta, Kind, Status};
use crate::{names, Attribute, Store};

/// The attribute every file in /system has (K216): the SHA-256 its
/// package was signed with, 32 bytes, RAW. imaged keeps the images it
/// links under the hashes of the libraries in them, and asks this rather
/// than read and hash a library at every start; the bytes it reads it
/// checks against it, once, when it links. Lowercase `taaj:`, the
/// house spelling of TheTaaJ's own attributes (TheJat-WSL's yes,
/// mailbox 19).
pub const SIGNED_HASH: &str = "taaj:sha256";

/// The attribute every file in /system has (J99, j99-system-1): what a
/// program in the file is given - its SHA-256 as signed (32 bytes), then
/// its package's manifest (K105's text, which the package's signature
/// covers; empty for none), RAW. The shell starts a package's program by
/// name from /system/bin and reads this, once, to know both together:
/// the hash its sealed image must have and the names it may get. One
/// attribute, not two, so that the two cannot come from two sets of
/// packages - a `pkg add` between two reads could pair one version's
/// hash with another's manifest; one answer is one store.
pub const GRANTS: &str = "taaj:grants";

/// The longest manifest GRANTS carries. Every manifest TheTaaJ has is a
/// few lines. A package may hold MANIFEST_MAX (16 KiB), but GRANTS must
/// stay small enough to be copied with the file (`cp` keeps attributes,
/// and a TaajFS file holds at most ATTRIBUTE_VALUE_MAX, under 4 KiB, of
/// them all together): a longer manifest gives its files no GRANTS, and
/// a program from it is started with no names - the shell says so.
pub const GRANTS_MANIFEST_MAX: usize = 2048;

/// A file of a layer: what it is, its mode, its path from the root of
/// the tree, and where its bytes are in its package - a link's bytes
/// are its target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayerFile {
    pub kind: Kind,
    pub mode: u16,
    pub path: String,
    pub offset: u64,
    pub size: u64,
    /// The SHA-256 its package was signed with; for a directory, zero.
    pub hash: [u8; 32],
}

/// One package's files.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    /// The package's name, for what `new` says.
    pub name: String,
    /// The package's manifest (K105's text, signed with it): what its
    /// programs are given, said by GRANTS.
    pub manifest: String,
    pub files: Vec<LayerFile>,
}

/// Where the bytes come from: the package files.
pub trait Source {
    /// Bytes of layer `layer`'s package from `offset`, into `out`; how
    /// many were read. Fewer than asked only at the package's end.
    fn read(&mut self, layer: usize, offset: u64, out: &mut [u8]) -> Result<usize, Status>;
}

/// Why a set of layers cannot be shown together: the path, and the two
/// packages that both have it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clash {
    pub path: String,
    pub first: String,
    pub second: String,
}

#[derive(Clone, Debug)]
struct Node {
    kind: Kind,
    mode: u16,
    /// The layer it came from: for a directory, the first that named it
    /// or a file in it.
    layer: usize,
    offset: u64,
    size: u64,
    hash: [u8; 32],
}

/// The tree, read-only.
pub struct PackageStore<S: Source> {
    /// Every path, without a '/' at either end; "" is the root.
    nodes: BTreeMap<String, Node>,
    /// Each directory's names, in name order.
    children: BTreeMap<String, Vec<String>>,
    names: Vec<String>,
    /// Each layer's manifest, by layer: what GRANTS says.
    manifests: Vec<String>,
    source: S,
    /// Every file's change stamp: one for the whole set, higher for
    /// each new set the service makes (STAT's "changed later").
    stamp: u64,
}

/// What `path` is above: "" for a name in the root.
fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(above, _)| above)
}

impl<S: Source> PackageStore<S> {
    /// The layers, joined; `stamp` is every file's change stamp.
    pub fn new(layers: &[Layer], source: S, stamp: u64) -> Result<PackageStore<S>, Clash> {
        let mut store = PackageStore {
            nodes: BTreeMap::new(),
            children: BTreeMap::new(),
            names: layers.iter().map(|layer| layer.name.clone()).collect(),
            manifests: layers.iter().map(|layer| layer.manifest.clone()).collect(),
            source,
            stamp,
        };
        store.nodes.insert(String::new(), Node { kind: Kind::Directory, mode: 0o755, layer: 0, offset: 0, size: 0, hash: [0; 32] });
        store.children.insert(String::new(), Vec::new());
        for (at, layer) in layers.iter().enumerate() {
            for file in &layer.files {
                let path: Vec<&str> = names(&file.path).collect();
                // The directories above it, made if no layer has yet.
                for depth in 1..path.len() {
                    store.add(&path[..depth].join("/"), Node { kind: Kind::Directory, mode: 0o755, layer: at, offset: 0, size: 0, hash: [0; 32] })?;
                }
                let node = Node { kind: file.kind, mode: file.mode, layer: at, offset: file.offset, size: file.size, hash: file.hash };
                store.add(&path.join("/"), node)?;
            }
        }
        for names in store.children.values_mut() {
            names.sort_unstable();
        }
        Ok(store)
    }

    /// `node` at `path`: a directory again is the same directory (the
    /// first mode named stays); anything else there already is a clash.
    fn add(&mut self, path: &str, node: Node) -> Result<(), Clash> {
        if let Some(there) = self.nodes.get(path) {
            if there.kind == Kind::Directory && node.kind == Kind::Directory {
                return Ok(());
            }
            return Err(Clash { path: String::from(path), first: self.names[there.layer].clone(), second: self.names[node.layer].clone() });
        }
        let name = path.rsplit_once('/').map_or(path, |(_, name)| name);
        self.children.get_mut(parent(path)).expect("its directory was added first").push(String::from(name));
        if node.kind == Kind::Directory {
            self.children.insert(String::from(path), Vec::new());
        }
        self.nodes.insert(String::from(path), node);
        Ok(())
    }

    /// The source, for the service: it may need to look at what it
    /// reads from.
    pub fn source(&mut self) -> &mut S {
        &mut self.source
    }

    /// The packages shown, by name, in the order they were given.
    pub fn packages(&self) -> &[String] {
        &self.names
    }

    /// How many files, directories and links there are, the root too.
    pub fn count(&self) -> usize {
        self.nodes.len()
    }

    fn find(&self, path: &str) -> Result<&Node, Status> {
        let key: Vec<&str> = names(path).collect();
        self.nodes.get(&key.join("/")).ok_or(Status::NotFound)
    }

    /// A change asked for at `path`: refused, saying why as the other
    /// stores would.
    fn refuse(&self, path: &str) -> Status {
        match self.find(path) {
            Ok(node) if node.kind == Kind::Directory => Status::IsDirectory,
            Ok(_) | Err(Status::NotFound) => Status::ReadOnly,
            Err(status) => status,
        }
    }

    /// Bytes of `node` from `offset` (within it) into `out`.
    fn read_node(&mut self, layer: usize, start: u64, size: u64, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        if offset >= size {
            return Ok(0);
        }
        let n = usize::try_from(size - offset).map_or(out.len(), |left| left.min(out.len()));
        let mut done = 0;
        while done < n {
            let got = self.source.read(layer, start + offset + done as u64, &mut out[done..n])?;
            if got == 0 {
                // The package is shorter than its index says: it was
                // changed after it was checked.
                return Err(Status::DiskError);
            }
            done += got;
        }
        Ok(n)
    }
}

impl<S: Source> Store for PackageStore<S> {
    fn list(&mut self, directory: &str, from: usize, each: &mut dyn FnMut(&str, Kind, u64) -> bool) -> Result<(), Status> {
        if self.find(directory)?.kind != Kind::Directory {
            return Err(Status::NotDirectory);
        }
        let key: Vec<&str> = names(directory).collect();
        let key = key.join("/");
        for name in self.children[&key].iter().skip(from) {
            let path = if key.is_empty() { name.clone() } else { alloc::format!("{key}/{name}") };
            let node = &self.nodes[&path];
            if !each(name, node.kind, node.size) {
                break;
            }
        }
        Ok(())
    }

    fn stat(&mut self, path: &str) -> Result<(Kind, u64), Status> {
        let node = self.find(path)?;
        Ok((node.kind, node.size))
    }

    /// A file's signed hash (SIGNED_HASH), and its hash with its
    /// package's manifest (GRANTS) if that is not too long; a directory
    /// has none, and a link has its target's only through its target.
    fn attributes(&mut self, path: &str) -> Result<Vec<Attribute>, Status> {
        use taajfs::format::attribute_type::RAW;
        let node = self.find(path)?;
        if node.kind != Kind::File {
            return Ok(Vec::new());
        }
        let mut attributes = alloc::vec![Attribute::new(SIGNED_HASH, RAW, &node.hash)];
        let manifest = self.manifests.get(node.layer).map_or("", String::as_str);
        if manifest.len() <= GRANTS_MANIFEST_MAX {
            let mut grants = Vec::with_capacity(32 + manifest.len());
            grants.extend_from_slice(&node.hash);
            grants.extend_from_slice(manifest.as_bytes());
            attributes.push(Attribute::new(GRANTS, RAW, &grants));
        }
        Ok(attributes)
    }

    fn read_only(&self) -> bool {
        true
    }

    fn stamp(&mut self, path: &str) -> Result<u64, Status> {
        Ok(if self.find(path)?.kind == Kind::Directory { 0 } else { self.stamp })
    }

    fn touch(&mut self, name: &str) -> Result<(), Status> {
        self.find(name)?;
        Err(Status::ReadOnly)
    }

    fn make_directory(&mut self, path: &str) -> Result<(), Status> {
        Err(match self.find(path) {
            Ok(_) => Status::Exists,
            Err(Status::NotFound) => Status::ReadOnly,
            Err(status) => status,
        })
    }

    fn metadata(&mut self, path: &str) -> Result<FileMeta, Status> {
        let node = self.find(path)?;
        Ok(FileMeta { mode: u32::from(node.mode), ..FileMeta::default_for(node.kind) })
    }

    fn read_link(&mut self, path: &str) -> Result<Vec<u8>, Status> {
        let node = self.find(path)?.clone();
        if node.kind != Kind::Symlink {
            return Err(Status::BadRequest);
        }
        let mut target = alloc::vec![0u8; node.size as usize];
        let n = self.read_node(node.layer, node.offset, node.size, 0, &mut target)?;
        target.truncate(n);
        Ok(target)
    }

    fn find_link(&mut self, path: &str, last: bool) -> Option<(usize, Vec<u8>)> {
        let parts: Vec<&str> = names(path).collect();
        for at in 1..=parts.len() {
            if at == parts.len() && !last {
                return None;
            }
            let prefix = parts[..at].join("/");
            match self.nodes.get(&prefix)?.kind {
                Kind::Symlink => return self.read_link(&prefix).ok().map(|target| (prefix.len(), target)),
                Kind::File => return None,
                Kind::Directory => {}
            }
        }
        None
    }

    fn read(&mut self, name: &str, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
        let node = self.find(name)?.clone();
        match node.kind {
            Kind::File => self.read_node(node.layer, node.offset, node.size, offset, out),
            Kind::Directory => Err(Status::IsDirectory),
            Kind::Symlink => Err(Status::Link),
        }
    }

    fn write(&mut self, name: &str, _offset: u64, _data: &[u8]) -> Result<u64, Status> {
        Err(self.refuse(name))
    }

    fn truncate(&mut self, name: &str, _length: u64) -> Result<(), Status> {
        Err(self.refuse(name))
    }

    fn remove(&mut self, name: &str) -> Result<(), Status> {
        self.find(name)?;
        Err(Status::ReadOnly)
    }

    fn rename(&mut self, from: &str, _to: &str) -> Result<(), Status> {
        self.find(from)?;
        Err(Status::ReadOnly)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{serve, Access};
    use crate::protocol::{self, Request, MESSAGE_MAX};

    /// The packages, in memory; each read counted.
    struct Memory {
        packages: Vec<Vec<u8>>,
        reads: usize,
    }

    impl Source for Memory {
        fn read(&mut self, layer: usize, offset: u64, out: &mut [u8]) -> Result<usize, Status> {
            self.reads += 1;
            let package = &self.packages[layer];
            let start = (offset as usize).min(package.len());
            // At most 5 bytes a read: the store must ask again.
            let n = out.len().min(package.len() - start).min(5);
            out[..n].copy_from_slice(&package[start..start + n]);
            Ok(n)
        }
    }

    fn file(kind: Kind, mode: u16, path: &str, offset: u64, size: u64) -> LayerFile {
        // Each file's hash, made of its path: what a test can check.
        let mut hash = [0u8; 32];
        for (at, byte) in path.bytes().enumerate() {
            hash[at % 32] ^= byte;
        }
        LayerFile { kind, mode, path: String::from(path), offset, size, hash }
    }

    /// Two packages: ls (bin/ls, a link bin/dir to it, its manual) and
    /// libc (lib/libc.a, include/stdio.h, its own bin directory, 0o700
    /// for the test).
    fn two() -> (Vec<Layer>, Memory) {
        let ls = b"HEADER..ELF-ls-bytes|ls|man: ls lists".to_vec();
        let libc = b"HEADER..archive!stdio".to_vec();
        let layers = alloc::vec![
            Layer {
                name: String::from("ls"),
                manifest: String::from("uses files from files.look\n"),
                files: alloc::vec![
                    file(Kind::File, 0o755, "bin/ls", 8, 12),
                    file(Kind::Symlink, 0o777, "bin/dir", 21, 2),
                    file(Kind::File, 0o644, "share/man/ls", 24, 13),
                ],
            },
            Layer {
                name: String::from("libc"),
                manifest: String::new(),
                files: alloc::vec![
                    file(Kind::Directory, 0o700, "bin", 0, 0),
                    file(Kind::Directory, 0o755, "lib", 0, 0),
                    file(Kind::File, 0o644, "lib/libc.a", 8, 8),
                    file(Kind::File, 0o644, "include/stdio.h", 16, 5),
                ],
            },
        ];
        (layers, Memory { packages: alloc::vec![ls, libc], reads: 0 })
    }

    fn listed(store: &mut PackageStore<Memory>, directory: &str) -> Vec<(String, Kind, u64)> {
        let mut seen = Vec::new();
        store
            .list(directory, 0, &mut |name, kind, size| {
                seen.push((String::from(name), kind, size));
                true
            })
            .unwrap();
        seen
    }

    fn read_all(store: &mut PackageStore<Memory>, path: &str) -> Vec<u8> {
        let mut out = [0u8; 64];
        let n = store.read(path, 0, &mut out).unwrap();
        out[..n].to_vec()
    }

    #[test]
    fn one_tree_of_both() {
        let (layers, memory) = two();
        let mut store = PackageStore::new(&layers, memory, 7).unwrap();
        let root: Vec<String> = listed(&mut store, "").into_iter().map(|(name, ..)| name).collect();
        assert_eq!(root, ["bin", "include", "lib", "share"]);
        // bin: ls's two, in a directory both have.
        assert_eq!(listed(&mut store, "bin"), [(String::from("dir"), Kind::Symlink, 2), (String::from("ls"), Kind::File, 12)]);
        assert_eq!(listed(&mut store, "/share/man/"), [(String::from("ls"), Kind::File, 13)]);
        assert_eq!(read_all(&mut store, "bin/ls"), b"ELF-ls-bytes");
        assert_eq!(read_all(&mut store, "lib/libc.a"), b"archive!");
        assert_eq!(read_all(&mut store, "include/stdio.h"), b"stdio");
        assert_eq!(store.stat("include"), Ok((Kind::Directory, 0)));
        assert_eq!(store.stat("lib/libc.a"), Ok((Kind::File, 8)));
        assert_eq!(store.stat("nothing"), Err(Status::NotFound));
        // The root, bin, share, share/man, lib, include, and five files.
        assert_eq!(store.count(), 11);
        assert_eq!(store.packages(), ["ls", "libc"]);
    }

    #[test]
    fn every_file_says_its_signed_hash() {
        let (layers, memory) = two();
        let mut store = PackageStore::new(&layers, memory, 7).unwrap();
        let hash = file(Kind::File, 0, "lib/libc.a", 0, 0).hash;
        assert_eq!(
            store.attributes("lib/libc.a"),
            Ok(alloc::vec![
                Attribute::new(SIGNED_HASH, taajfs::format::attribute_type::RAW, &hash),
                // No manifest: the hash alone.
                Attribute::new(GRANTS, taajfs::format::attribute_type::RAW, &hash),
            ])
        );
        assert_eq!(store.attributes("/bin/ls").unwrap()[0].value, file(Kind::File, 0, "bin/ls", 0, 0).hash);
        // A directory and a link have none; nothing, NotFound.
        assert_eq!(store.attributes("lib"), Ok(Vec::new()));
        assert_eq!(store.attributes("bin/dir"), Ok(Vec::new()));
        assert_eq!(store.attributes("nothing"), Err(Status::NotFound));
        // Nobody can give a file in /system another.
        assert!(store.set_attribute("lib/libc.a", Attribute::new(SIGNED_HASH, 0, &[0; 32])).is_err());
    }

    #[test]
    fn every_file_says_its_grants_with_its_hash() {
        use taajfs::format::attribute_type::RAW;
        let (mut layers, memory) = two();
        let mut store = PackageStore::new(&layers, memory, 7).unwrap();
        // ls's program: its own hash, then its package's manifest - one
        // value, so the two are always of one set (J99).
        let mut grants = file(Kind::File, 0, "bin/ls", 0, 0).hash.to_vec();
        grants.extend_from_slice(b"uses files from files.look\n");
        let got = store.attributes("bin/ls").unwrap();
        assert_eq!(got[1], Attribute::new(GRANTS, RAW, &grants));
        // Every file of the package, its manual too, with its own hash.
        let mut manual = file(Kind::File, 0, "share/man/ls", 0, 0).hash.to_vec();
        manual.extend_from_slice(b"uses files from files.look\n");
        assert_eq!(store.attributes("share/man/ls").unwrap()[1].value, manual);
        // None for a directory or a link.
        assert!(store.attributes("bin").unwrap().is_empty());
        assert!(store.attributes("bin/dir").unwrap().is_empty());
        assert!(store.set_attribute("bin/ls", Attribute::new(GRANTS, RAW, &[0; 32])).is_err());
        // What the shell reads it as (pkg::system).
        assert_eq!(GRANTS, pkg::packaged::GRANTS);
        assert_eq!(pkg::packaged::grants(&grants), Some((file(Kind::File, 0, "bin/ls", 0, 0).hash, "uses files from files.look\n")));
        // A manifest of GRANTS_MANIFEST_MAX is carried; one byte more is
        // not, and SIGNED_HASH stays.
        let (_, memory) = two();
        layers[0].manifest = "#".repeat(GRANTS_MANIFEST_MAX);
        let mut store = PackageStore::new(&layers, memory, 7).unwrap();
        assert_eq!(store.attributes("bin/ls").unwrap()[1].value.len(), 32 + GRANTS_MANIFEST_MAX);
        let (_, memory) = two();
        layers[0].manifest.push('#');
        let mut store = PackageStore::new(&layers, memory, 7).unwrap();
        let got = store.attributes("bin/ls").unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].name, SIGNED_HASH);
    }

    #[test]
    fn reads_from_an_offset_and_to_the_end() {
        let (layers, memory) = two();
        let mut store = PackageStore::new(&layers, memory, 7).unwrap();
        let mut out = [0u8; 4];
        assert_eq!(store.read("bin/ls", 4, &mut out), Ok(4));
        assert_eq!(&out, b"ls-b");
        // Never past the file into the next one's bytes.
        let mut out = [0u8; 64];
        assert_eq!(store.read("bin/ls", 10, &mut out), Ok(2));
        assert_eq!(&out[..2], b"es");
        assert_eq!(store.read("bin/ls", 12, &mut out), Ok(0));
        assert_eq!(store.read("bin/ls", u64::MAX, &mut out), Ok(0));
        assert_eq!(store.read("bin", 0, &mut out), Err(Status::IsDirectory));
        assert_eq!(store.read("bin/dir", 0, &mut out), Err(Status::Link));
        // 12 bytes, from a source that gives 5 at a time: asked 3 times.
        store.source().reads = 0;
        assert_eq!(store.read("bin/ls", 0, &mut out), Ok(12));
        assert_eq!(store.source().reads, 3);
    }

    #[test]
    fn modes_links_and_stamps() {
        let (layers, memory) = two();
        let mut store = PackageStore::new(&layers, memory, 7).unwrap();
        assert_eq!(store.metadata("bin/ls").unwrap().mode, 0o755);
        assert_eq!(store.metadata("share/man/ls").unwrap().mode, 0o644);
        // A directory both have: the first layer's (ls's, made for its
        // file: 0o755); one only implied: 0o755.
        assert_eq!(store.metadata("bin").unwrap().mode, 0o755);
        assert_eq!(store.metadata("include").unwrap().mode, 0o755);
        assert_eq!(store.read_link("bin/dir"), Ok(b"ls".to_vec()));
        assert_eq!(store.read_link("bin/ls"), Err(Status::BadRequest));
        assert_eq!(store.find_link("bin/dir/x", false), Some((7, b"ls".to_vec())));
        assert_eq!(store.find_link("bin/dir", false), None);
        assert_eq!(store.find_link("bin/dir", true), Some((7, b"ls".to_vec())));
        assert_eq!(store.find_link("bin/ls/x", true), None);
        assert_eq!(store.stamp("bin/ls"), Ok(7));
        assert_eq!(store.stamp("bin"), Ok(0));
    }

    #[test]
    fn nothing_changes() {
        let (layers, memory) = two();
        let mut store = PackageStore::new(&layers, memory, 7).unwrap();
        assert!(store.read_only());
        assert_eq!(store.write("bin/ls", 0, b"x"), Err(Status::ReadOnly));
        assert_eq!(store.write("new", 0, b"x"), Err(Status::ReadOnly));
        assert_eq!(store.write("bin", 0, b"x"), Err(Status::IsDirectory));
        assert_eq!(store.truncate("bin/ls", 0), Err(Status::ReadOnly));
        assert_eq!(store.remove("bin/ls"), Err(Status::ReadOnly));
        assert_eq!(store.remove("gone"), Err(Status::NotFound));
        assert_eq!(store.rename("bin/ls", "bin/l"), Err(Status::ReadOnly));
        assert_eq!(store.touch("bin/ls"), Err(Status::ReadOnly));
        assert_eq!(store.make_directory("bin"), Err(Status::Exists));
        assert_eq!(store.make_directory("new"), Err(Status::ReadOnly));
        assert_eq!(read_all(&mut store, "bin/ls"), b"ELF-ls-bytes", "still as it was");
    }

    #[test]
    fn clashes_are_refused() {
        let (mut layers, memory) = two();
        // libc has a bin/ls too.
        layers[1].files.push(file(Kind::File, 0o755, "bin/ls", 0, 1));
        let clash = PackageStore::new(&layers, memory, 1).err().unwrap();
        assert_eq!(clash, Clash { path: String::from("bin/ls"), first: String::from("ls"), second: String::from("libc") });
        // A file where the other has a directory, either way round.
        let (mut layers, memory) = two();
        layers[1].files.push(file(Kind::File, 0o644, "share", 0, 1));
        assert_eq!(PackageStore::new(&layers, memory, 1).err().unwrap().path, "share");
        let (mut layers, memory) = two();
        layers[1].files.push(file(Kind::File, 0o644, "bin/ls/inside", 0, 1));
        assert_eq!(PackageStore::new(&layers, memory, 1).err().unwrap().path, "bin/ls");
        // The same directory named by both: no clash.
        let (mut layers, memory) = two();
        layers[0].files.push(file(Kind::Directory, 0o755, "lib", 0, 0));
        assert!(PackageStore::new(&layers, memory, 1).is_ok());
        // None at all: an empty root.
        let mut empty = PackageStore::new(&[], Memory { packages: Vec::new(), reads: 0 }, 1).unwrap();
        assert!(listed(&mut empty, "").is_empty());
    }

    #[test]
    fn a_package_cut_short_is_an_error_not_a_hang() {
        let (layers, mut memory) = two();
        memory.packages[0].truncate(12);
        let mut store = PackageStore::new(&layers, memory, 1).unwrap();
        let mut out = [0u8; 64];
        assert_eq!(store.read("bin/ls", 0, &mut out), Err(Status::DiskError));
    }

    #[test]
    fn through_the_protocol() {
        let (layers, memory) = two();
        let mut store = PackageStore::new(&layers, memory, 7).unwrap();
        let ask = |store: &mut PackageStore<Memory>, op: u8, name: &str, number: u64, data: &[u8]| {
            let mut message = [0u8; MESSAGE_MAX];
            let length = Request { op, name, number, data }.encode(&mut message).unwrap();
            let mut reply = [0u8; MESSAGE_MAX];
            let n = serve(store, Access::ReadOnly, &message[..length], &mut reply);
            (Status::from_u8(reply[0]), reply[1..n].to_vec())
        };
        let (status, bytes) = ask(&mut store, protocol::READ, "bin/ls", 0, &[]);
        assert_eq!((status, bytes.as_slice()), (Status::Ok, &b"ELF-ls-bytes"[..]));
        assert_eq!(ask(&mut store, protocol::WRITE, "bin/ls", 0, b"x").0, Status::ReadOnly);
        assert_eq!(ask(&mut store, protocol::REMOVE, "bin/ls", 0, &[]).0, Status::ReadOnly);
        let (status, payload) = ask(&mut store, protocol::ACCESS, "", 0, &[]);
        assert_eq!((status, payload.as_slice()), (Status::Ok, &[1u8][..]));
        let (status, listing) = ask(&mut store, protocol::LIST, "", 0, &[]);
        assert_eq!(status, Status::Ok);
        assert!(listing.windows(3).any(|w| w == b"bin"), "the root lists bin");
    }
}
