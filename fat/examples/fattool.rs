//! fattool - the fat crate on an image file, for tools/fat-check.sh.
//!
//!   fattool IMAGE format SECTORS [12|16|32]   a new volume
//!   fattool IMAGE tree                        every path: "d PATH" or
//!                                             "f PATH SIZE", in order
//!   fattool IMAGE cat PATH                    a file's bytes
//!   fattool IMAGE put PATH FILE               a file, all of it
//!   fattool IMAGE write PATH OFFSET FILE      part of one
//!   fattool IMAGE truncate PATH LENGTH
//!   fattool IMAGE mkdir PATH
//!   fattool IMAGE rm PATH
//!   fattool IMAGE mv FROM TO
//!   fattool IMAGE free                        free clusters
//!   fattool IMAGE kind                        12, 16 or 32
//!   fattool IMAGE exfat tree|label|free       an exFAT volume (J119), read
//!   fattool IMAGE exfat cat PATH              only: its paths, label, free
//!                                             clusters, a file's bytes
//!
//! IMAGE@SECTOR is a volume from that sector of the image (a partition).

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::process::exit;

use fat::{DeviceError, ExFat, Kind, Sectors, Volume, SECTOR};

struct Image {
    file: File,
    start: u64,
    sectors: u64,
}

impl Sectors for Image {
    fn sectors(&self) -> u64 {
        self.sectors
    }

    fn read(&mut self, first: u64, buffer: &mut [u8]) -> Result<(), DeviceError> {
        self.file.seek(SeekFrom::Start((self.start + first) * SECTOR as u64)).map_err(|_| DeviceError::new("seek"))?;
        self.file.read_exact(buffer).map_err(|_| DeviceError::new("read"))
    }

    fn write(&mut self, first: u64, buffer: &[u8]) -> Result<(), DeviceError> {
        self.file.seek(SeekFrom::Start((self.start + first) * SECTOR as u64)).map_err(|_| DeviceError::new("seek"))?;
        self.file.write_all(buffer).map_err(|_| DeviceError::new("write"))
    }

    fn flush(&mut self) -> Result<(), DeviceError> {
        self.file.sync_data().map_err(|_| DeviceError::new("sync"))
    }
}

fn fail(what: impl std::fmt::Display) -> ! {
    eprintln!("fattool: {what}");
    exit(1)
}

fn tree(volume: &mut Volume<Image>, path: &str, out: &mut Vec<String>) {
    let mut entries = volume.list(path).unwrap_or_else(|e| fail(format!("{path}: {e}")));
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    for entry in entries {
        let full = if path.is_empty() { entry.name.clone() } else { format!("{path}/{}", entry.name) };
        if entry.directory {
            out.push(format!("d {full}"));
            tree(volume, &full, out);
        } else {
            out.push(format!("f {full} {}", entry.size));
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        fail("usage: fattool IMAGE[@SECTOR] COMMAND [ARGUMENT...]");
    }
    let (path, start) = match args[1].split_once('@') {
        Some((path, sector)) => (path, sector.parse().unwrap_or_else(|_| fail("a sector number after @"))),
        None => (args[1].as_str(), 0u64),
    };
    let file = OpenOptions::new().read(true).write(true).open(path).unwrap_or_else(|e| fail(format!("{path}: {e}")));
    let length = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut image = Image { file, start, sectors: (length / SECTOR as u64).saturating_sub(start) };
    let arg = |n: usize| args.get(n).map(String::as_str).unwrap_or_else(|| fail("too few arguments"));
    if arg(2) == "format" {
        image.sectors = arg(3).parse().unwrap_or_else(|_| fail("a number of sectors"));
        // An image file as long as the volume (a partition's is the disk's).
        let end = (image.start + image.sectors) * SECTOR as u64;
        if length < end {
            image.file.set_len(end).unwrap_or_else(|e| fail(format!("{path}: {e}")));
        }
        let kind = match args.get(4).map(String::as_str) {
            Some("12") => Some(Kind::Fat12),
            Some("16") => Some(Kind::Fat16),
            Some("32") => Some(Kind::Fat32),
            None => None,
            Some(other) => fail(format!("no FAT{other}")),
        };
        let made = fat::format(&mut image, kind, 0x2A2A_2A2A, "TAAJ").unwrap_or_else(|e| fail(e));
        println!("{made:?}");
        return;
    }
    if arg(2) == "exfat" {
        exfat(ExFat::mount(image).unwrap_or_else(|e| fail(e)), &args[3..]);
        return;
    }
    let mut volume = Volume::mount(image).unwrap_or_else(|e| fail(e));
    volume.set_clock(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0));
    let local = |name: &str| std::fs::read(name).unwrap_or_else(|e| fail(format!("{name}: {e}")));
    let result = match arg(2) {
        "tree" => {
            let mut out = Vec::new();
            tree(&mut volume, "", &mut out);
            for line in out {
                println!("{line}");
            }
            Ok(())
        }
        "cat" => {
            let size = volume.find(arg(3)).unwrap_or_else(|e| fail(format!("{}: {e}", arg(3)))).size;
            let mut bytes = vec![0u8; size as usize];
            volume.read(arg(3), 0, &mut bytes).map(|n| {
                std::io::stdout().write_all(&bytes[..n]).unwrap();
            })
        }
        // A file there is emptied first; one not there is made by the
        // write alone, so a write refused leaves no name.
        "put" => match volume.find(arg(3)) {
            Ok(_) => volume.truncate(arg(3), 0).and_then(|()| volume.write(arg(3), 0, &local(arg(4))).map(drop)),
            Err(_) => volume.write(arg(3), 0, &local(arg(4))).map(drop),
        },
        "write" => volume.write(arg(3), arg(4).parse().unwrap_or_else(|_| fail("an offset")), &local(arg(5))).map(drop),
        "truncate" => volume.truncate(arg(3), arg(4).parse().unwrap_or_else(|_| fail("a length"))),
        "mkdir" => volume.make_directory(arg(3)),
        "rm" => volume.remove(arg(3)),
        "mv" => volume.rename(arg(3), arg(4)),
        "free" => volume.free_clusters().map(|n| println!("{n}")),
        "kind" => {
            println!("{}", match volume.kind() {
                Kind::Fat12 => 12,
                Kind::Fat16 => 16,
                Kind::Fat32 => 32,
            });
            Ok(())
        }
        other => fail(format!("no command {other}")),
    };
    if let Err(error) = result {
        fail(error);
    }
}

/// An exFAT volume's commands: the same output as FAT's.
fn exfat(mut volume: ExFat<Image>, args: &[String]) {
    fn tree(volume: &mut ExFat<Image>, path: &str) {
        let mut entries = volume.list(path).unwrap_or_else(|e| fail(format!("{path}: {e}")));
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        for entry in entries {
            let full = if path.is_empty() { entry.name.clone() } else { format!("{path}/{}", entry.name) };
            if entry.directory {
                println!("d {full}");
                tree(volume, &full);
            } else {
                println!("f {full} {}", entry.size);
            }
        }
    }
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["tree"] => tree(&mut volume, ""),
        ["label"] => println!("{}", volume.label()),
        ["free"] => println!("{}", volume.free_clusters().unwrap_or_else(|e| fail(e))),
        ["cat", path] => {
            let entry = volume.find(path).unwrap_or_else(|e| fail(format!("{path}: {e}")));
            let mut bytes = vec![0u8; entry.size as usize];
            let n = volume.read_entry(&entry, 0, &mut bytes).unwrap_or_else(|e| fail(format!("{path}: {e}")));
            std::io::stdout().write_all(&bytes[..n]).unwrap();
        }
        _ => fail("exfat: tree, label, free or cat PATH"),
    }
}
