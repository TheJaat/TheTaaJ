//! ntfstool - the ntfs crate on the host, for tools/ntfs-check.sh and by
//! hand:
//!
//!   ntfstool IMAGE tree         every path: "d PATH", "f PATH SIZE",
//!                               "l PATH TARGET" or "r PATH" (a reparse
//!                               point that is not a plain link)
//!   ntfstool IMAGE cat PATH     a file's bytes
//!   ntfstool IMAGE stat PATH    links, size, modified (ns), compressed,
//!                               sparse
//!   ntfstool IMAGE label        the volume's label
//!   ntfstool IMAGE free         free clusters, then the cluster size

use std::io::Write;

use ntfs::{Device, DeviceError, Kind, Ntfs};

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
    eprintln!("ntfstool: {what}");
    std::process::exit(1);
}

fn walk(volume: &mut Ntfs<Image>, record: u64, path: &str, out: &mut Vec<String>) {
    let entries = volume.list(record).unwrap_or_else(|e| fail(format!("{path}: {e}")));
    for entry in entries {
        let full = if path.is_empty() { entry.name.clone() } else { format!("{path}/{}", entry.name) };
        match entry.kind {
            Kind::Directory => {
                out.push(format!("d {full}"));
                walk(volume, entry.record, &full, out);
            }
            Kind::File => {
                let stat = volume.stat(entry.record).unwrap_or_else(|e| fail(format!("{full}: {e}")));
                out.push(format!("f {full} {}", stat.size));
            }
            Kind::Symlink => {
                let target = volume.read_link(entry.record).unwrap_or_else(|e| fail(format!("{full}: {e}")));
                out.push(format!("l {full} {}", String::from_utf8_lossy(&target)));
            }
            Kind::Reparse => out.push(format!("r {full}")),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        fail("usage: ntfstool IMAGE tree|cat PATH|stat PATH|label|free");
    }
    let file = std::fs::File::open(&args[1]).unwrap_or_else(|e| fail(format!("{}: {e}", args[1])));
    let size = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut volume = Ntfs::mount(Image(file, size)).unwrap_or_else(|e| fail(e));
    let path = args.get(3).map(String::as_str).unwrap_or("");
    match args[2].as_str() {
        "tree" => {
            let mut out = Vec::new();
            walk(&mut volume, ntfs::ROOT, "", &mut out);
            for line in out {
                println!("{line}");
            }
        }
        "cat" => {
            let record = volume.lookup(path).unwrap_or_else(|e| fail(format!("{path}: {e}")));
            let mut stdout = std::io::stdout().lock();
            let mut buffer = vec![0u8; 1 << 16];
            let mut at = 0;
            loop {
                let n = volume.read(record, at, &mut buffer).unwrap_or_else(|e| fail(format!("{path}: {e}")));
                if n == 0 {
                    break;
                }
                stdout.write_all(&buffer[..n]).unwrap_or_else(|e| fail(e));
                at += n as u64;
            }
        }
        "stat" => {
            let s = volume.stat_path(path).unwrap_or_else(|e| fail(format!("{path}: {e}")));
            println!("{} {} {} {} {}", s.links, s.size, s.modified, s.compressed, s.sparse);
        }
        "label" => println!("{}", volume.label()),
        "free" => {
            let free = volume.free_clusters().unwrap_or_else(|e| fail(e));
            println!("{free} {}", volume.cluster_size());
        }
        other => fail(format!("{other}: tree, cat, stat, label or free")),
    }
}
