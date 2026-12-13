//! Names past 64 bytes (J118's protocol version 2: 255) on the stores of
//! other systems' volumes - FAT, exFAT, ext4, NTFS - through `serve`, as
//! programs ask: of 64, 65, 200 and 255 bytes, and of 255 bytes of
//! three-byte characters (85 euro signs). FAT, exFAT and NTFS hold names
//! of 255 UTF-16 units, which can be longer than that in UTF-8 (255 é,
//! 510 bytes): a request cannot name one (NameTooLong), and a listing
//! leaves it out.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use std::path::Path;
use std::process::Command;

use crate::protocol::{self, Request, Status, MESSAGE_MAX};
use crate::{serve, Access, ExFatStore, Ext4Store, FatStore, NtfsStore, Store};

fn ask(store: &mut impl Store, op: u8, name: &str, data: &[u8]) -> (Status, Vec<u8>) {
    let mut message = [0u8; MESSAGE_MAX];
    let length = Request { op, name, number: 0, data }.encode(&mut message).expect("fits");
    let mut reply = [0u8; MESSAGE_MAX];
    let n = serve(store, Access::ReadWrite, &message[..length], &mut reply);
    (Status::from_u8(reply[0]), reply[1..n].to_vec())
}

fn listed(store: &mut impl Store, directory: &str) -> Vec<String> {
    let (status, listing) = ask(store, protocol::LIST, directory, &[]);
    assert_eq!(status, Status::Ok, "{directory}");
    protocol::entries(&listing).map(|(name, _, _)| String::from(name)).collect()
}

/// The names: 64, 65, 200 and 255 bytes of ASCII; 255 bytes of euro
/// signs (85 UTF-16 units).
fn names() -> [String; 5] {
    ["a".repeat(64), "b".repeat(65), "c".repeat(200), "d".repeat(255), "€".repeat(85)]
}

/// 255 UTF-16 units, 510 bytes: a FAT, exFAT or NTFS name, too long for
/// a request.
fn widest() -> String {
    "é".repeat(255)
}

/// Each name written, listed, read, moved into a directory and removed,
/// through the protocol.
fn written_and_read(store: &mut impl Store, what: &str) {
    assert_eq!(ask(store, protocol::MKDIR, "d", &[]).0, Status::Ok, "{what}");
    for name in names() {
        assert_eq!(name.len().max(255), 255);
        assert_eq!(ask(store, protocol::WRITE, &name, name.as_bytes()).0, Status::Ok, "{what}: {}", name.len());
        assert!(listed(store, "").contains(&name), "{what}: {} listed", name.len());
        assert_eq!(ask(store, protocol::READ, &name, &[]), (Status::Ok, name.clone().into_bytes()), "{what}");
        let moved = format!("d/{name}");
        assert_eq!(ask(store, protocol::RENAME, &name, moved.as_bytes()).0, Status::Ok, "{what}: {}", name.len());
        assert_eq!(ask(store, protocol::READ, &moved, &[]).1, name.as_bytes(), "{what}");
        assert_eq!(ask(store, protocol::REMOVE, &moved, &[]).0, Status::Ok, "{what}");
    }
    assert!(listed(store, "d").is_empty(), "{what}");
    assert_eq!(ask(store, protocol::WRITE, &widest(), b"x").0, Status::NameTooLong, "{what}");
    assert_eq!(ask(store, protocol::RENAME, "d", widest().as_bytes()).0, Status::NameTooLong, "{what}");
}

#[test]
fn fat_long_names() {
    let mut disk = fat::MemDisk::new(40_000);
    fat::format(&mut disk, Some(fat::Kind::Fat16), 1, "").unwrap();
    let mut store = FatStore::mount(disk).unwrap();
    written_and_read(&mut store, "FAT");
    // A name of 255 é, made on the volume as Windows could: not listed,
    // the rest are.
    let mut volume = fat::Volume::mount(store.into_device()).unwrap();
    volume.write(&widest(), 0, b"wide").unwrap();
    volume.write("next", 0, b"next").unwrap();
    let mut store = FatStore::mount(volume.into_device()).unwrap();
    assert_eq!(listed(&mut store, ""), ["d", "next"]);
}

#[test]
fn exfat_long_names() {
    let image = fat::exfat::make::Builder::new(9, 1, 400).image(&[]);
    let mut disk = fat::MemDisk::new(image.len() as u64 / 512);
    disk.bytes.copy_from_slice(&image);
    let mut store = ExFatStore::mount(disk, true).unwrap();
    written_and_read(&mut store, "exFAT");
    let mut volume = fat::ExFat::mount(store.into_device()).unwrap();
    volume.write(&widest(), 0, b"wide").unwrap();
    volume.write("next", 0, b"next").unwrap();
    volume.flush().unwrap();
    let mut store = ExFatStore::mount(volume.into_device(), true).unwrap();
    assert_eq!(listed(&mut store, ""), ["d", "next"]);
}

fn tool(name: &str) -> Option<std::path::PathBuf> {
    ["/usr/sbin", "/sbin", "/usr/bin"].iter().map(|d| Path::new(d).join(name)).find(|p| p.exists())
}

fn scratch(what: &str) -> std::path::PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("target/long-names-{what}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The names as files whose bytes are their names, in `root`.
fn put_names(root: &Path) {
    for name in names() {
        std::fs::write(root.join(&name), name.as_bytes()).unwrap();
    }
}

/// Each name listed and read through the protocol, on a read-only store.
fn read(store: &mut impl Store, what: &str) {
    let all = listed(store, "");
    for name in names() {
        assert!(all.contains(&name), "{what}: {} not listed", name.len());
        assert_eq!(ask(store, protocol::READ, &name, &[]), (Status::Ok, name.clone().into_bytes()), "{what}: {}", name.len());
        assert_eq!(ask(store, protocol::STAT, &name, &[]).0, Status::Ok, "{what}");
    }
    assert_eq!(ask(store, protocol::READ, &"e".repeat(256), &[]).0, Status::NameTooLong, "{what}");
}

#[test]
#[cfg_attr(miri, ignore)] // the host's mkfs.ext4: not under Miri
fn ext4_long_names() {
    let Some(mkfs) = tool("mkfs.ext4") else {
        std::eprintln!("skipped: mkfs.ext4 is not here (sudo apt install e2fsprogs): not tested");
        return;
    };
    let dir = scratch("ext4");
    std::fs::create_dir(dir.join("tree")).unwrap();
    put_names(&dir.join("tree"));
    let image = dir.join("v.img");
    assert!(Command::new(mkfs).args(["-q", "-F", "-d"]).arg(dir.join("tree")).arg(&image).arg("4M").status().unwrap().success());
    let bytes = std::fs::read(&image).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    read(&mut Ext4Store::mount(ext4::MemDevice(bytes), false).unwrap(), "ext4");
}

#[test]
#[cfg_attr(miri, ignore)] // the host's mkntfs and FUSE: not under Miri
fn ntfs_long_names() {
    if ["mkntfs", "ntfs-3g", "fusermount"].iter().any(|t| tool(t).is_none()) || !Path::new("/dev/fuse").exists() {
        std::eprintln!("skipped: mkntfs, ntfs-3g or FUSE is not here (sudo apt install ntfs-3g fuse3): not tested");
        return;
    }
    let dir = scratch("ntfs");
    let m = dir.join("m");
    std::fs::create_dir(&m).unwrap();
    let image = dir.join("v.img");
    std::fs::File::create(&image).unwrap().set_len(8 << 20).unwrap();
    assert!(Command::new(tool("mkntfs").unwrap()).args(["-F", "-Q", "-q"]).arg(&image).status().unwrap().success());
    assert!(Command::new(tool("ntfs-3g").unwrap()).arg(&image).arg(&m).status().unwrap().success());
    put_names(&m);
    unmount(&m);
    let bytes = std::fs::read(&image).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    read(&mut NtfsStore::mount(ntfs::MemDevice(bytes), false).unwrap(), "NTFS");
}

/// Unmounts what ntfs-3g mounted at `m`. Tried for five seconds: on a busy
/// host something may still look at the new mount (a desktop's indexer),
/// and it is "busy" for a moment (night-b19's second full run).
pub(crate) fn unmount(m: &std::path::Path) {
    let tool = ["/usr/sbin", "/sbin", "/usr/bin"].iter().map(|d| std::path::Path::new(d).join("fusermount")).find(|p| p.exists()).unwrap();
    for _ in 0..50 {
        if std::process::Command::new(&tool).arg("-u").arg(m).status().unwrap().success() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("fusermount -u {}: still busy", m.display());
}
