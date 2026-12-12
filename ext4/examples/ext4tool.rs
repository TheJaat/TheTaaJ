//! ext4tool - the ext4 crate on the host, for tools/ext4-check.sh and by
//! hand:
//!
//!   ext4tool IMAGE tree         every path: "d PATH", "f PATH SIZE",
//!                               "l PATH TARGET" or "s PATH" (special)
//!   ext4tool IMAGE cat PATH     a file's bytes
//!   ext4tool IMAGE stat PATH    mode (octal), owner, group, size, links,
//!                               modified (seconds.nanoseconds)
//!   ext4tool IMAGE label        the volume's label
//!   ext4tool IMAGE free         free blocks, then the block size

use std::io::Write;

use ext4::{Device, DeviceError, Ext4, Kind};

/// The image, read where it lies.
struct Image(std::fs::File, u64);

impl Device for Image {
    fn size(&self) -> u64 {
        self.1
    }

    fn read(&mut self, offset: u64, out: &mut [u8]) -> Result<(), DeviceError> {
        use std::os::unix::fs::FileExt;
        self.0.read_exact_at(out, offset).map_err(|_| DeviceError("cannot read the image"))
    }
}

fn fail(what: impl std::fmt::Display) -> ! {
    eprintln!("ext4tool: {what}");
    std::process::exit(1);
}

fn walk(volume: &mut Ext4<Image>, inode: u32, path: &str, out: &mut Vec<String>) {
    let mut entries = volume.list(inode).unwrap_or_else(|e| fail(format!("{path}: {e}")));
    entries.sort_by(|a, b| a.bytes.cmp(&b.bytes));
    for entry in entries {
        let full = if path.is_empty() { entry.name.clone() } else { format!("{path}/{}", entry.name) };
        match entry.kind {
            Kind::Directory => {
                out.push(format!("d {full}"));
                walk(volume, entry.inode, &full, out);
            }
            Kind::File => {
                let stat = volume.stat(entry.inode).unwrap_or_else(|e| fail(format!("{full}: {e}")));
                out.push(format!("f {full} {}", stat.size));
            }
            Kind::Symlink => {
                let target = volume.read_link(entry.inode).unwrap_or_else(|e| fail(format!("{full}: {e}")));
                out.push(format!("l {full} {}", String::from_utf8_lossy(&target)));
            }
            Kind::Special => out.push(format!("s {full}")),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        fail("usage: ext4tool IMAGE tree|cat PATH|stat PATH|label|free|replayed");
    }
    let file = std::fs::File::open(&args[1]).unwrap_or_else(|e| fail(format!("{}: {e}", args[1])));
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut volume = Ext4::mount(Image(file, size)).unwrap_or_else(|e| fail(e));
    let path = args.get(3).map(String::as_str).unwrap_or("");
    match args[2].as_str() {
        "tree" => {
            let mut out = Vec::new();
            walk(&mut volume, ext4::ROOT, "", &mut out);
            for line in out {
                println!("{line}");
            }
        }
        "cat" => {
            let inode = volume.lookup(path).unwrap_or_else(|e| fail(format!("{path}: {e}")));
            let mut stdout = std::io::stdout().lock();
            let mut buffer = vec![0u8; 1 << 16];
            let mut at = 0;
            loop {
                let n = volume.read(inode, at, &mut buffer).unwrap_or_else(|e| fail(format!("{path}: {e}")));
                if n == 0 {
                    break;
                }
                stdout.write_all(&buffer[..n]).unwrap_or_else(|e| fail(e));
                at += n as u64;
            }
        }
        "stat" => {
            let s = volume.stat_path(path).unwrap_or_else(|e| fail(format!("{path}: {e}")));
            println!("{:o} {} {} {} {} {}.{:09}", s.mode & 0o7777, s.owner, s.group, s.size, s.links, s.modified.seconds, s.modified.nanoseconds);
        }
        "label" => println!("{}", volume.label()),
        "free" => println!("{} {}", volume.free_blocks(), volume.block_size()),
        // How many journal transactions the mount replayed in memory, or
        // "clean" (ext4-2).
        "replayed" => match volume.replayed() {
            Some(n) => println!("{n}"),
            None => println!("clean"),
        },
        other => fail(format!("{other}: tree, cat, stat, label, free or replayed")),
    }
}
