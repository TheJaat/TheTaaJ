//! mkiso - a directory as a bootable ISO 9660 image (J24). See lib.rs.
//!
//!   mkiso -o OUT [-V VOLUME] [-b BIOS_IMAGE] [-e EFI_IMAGE]
//!         [--mbr MBR_FILE [--append N TYPE FILE]...] DIR
//!
//!   -b  the BIOS boot image's path in DIR (no emulation, 4 sectors)
//!   -e  the UEFI boot image's path in DIR (a FAT image)
//!   --mbr     a hybrid image: this MBR, partition 1 the ISO from 32 KiB
//!   --append  partition N (2-4) of type TYPE (0xEF, say) holding FILE,
//!             after the ISO, from a 1 MiB boundary
//!
//!   --disk-id N  a hybrid image's MBR disk signature (not 0)
//!
//! SOURCE_DATE_EPOCH, if set, is every date written; else none is.
//! A hybrid image's disk signature is random (TheTaaJ K78: the USB
//! stick driver tells the system's stick from the others by it), unless
//! --disk-id gives it or SOURCE_DATE_EPOCH asks for a reproducible
//! image - then it comes from the image's bytes.

use std::path::Path;
use std::process::ExitCode;

use mkiso::{disk_id, number, random_id};

fn usage() -> ExitCode {
    eprintln!("usage: mkiso -o OUT [-V VOLUME] [-b BIOS_IMAGE] [-e EFI_IMAGE] [--mbr MBR [--append N TYPE FILE]... [--disk-id N]] DIR");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut options = mkiso::Options { volume: String::from("THETAAJ"), ..Default::default() };
    let (mut out, mut dir) = (None, None);
    let mut at = 0;
    let read = |path: &str| std::fs::read(path).map_err(|e| format!("{path}: {e}"));
    while at < args.len() {
        let rest = args.len() - at - 1;
        match args[at].as_str() {
            "-o" if rest >= 1 => out = Some(args[at + 1].clone()),
            "-V" if rest >= 1 => options.volume = args[at + 1].to_ascii_uppercase(),
            "-b" if rest >= 1 => options.bios = Some(args[at + 1].clone()),
            "-e" if rest >= 1 => options.efi = Some(args[at + 1].clone()),
            "--disk-id" if rest >= 1 => match disk_id(&args[at + 1]) {
                Some(id) => options.disk_id = Some(id),
                None => return usage(),
            },
            "--mbr" if rest >= 1 => match read(&args[at + 1]) {
                Ok(bytes) => options.mbr = Some(bytes),
                Err(why) => {
                    eprintln!("mkiso: {why}");
                    return ExitCode::FAILURE;
                }
            },
            "--append" if rest >= 3 => {
                let (Some(n), Some(kind)) = (number(&args[at + 1]), number(&args[at + 2])) else { return usage() };
                let (Ok(n), Ok(kind)) = (u8::try_from(n), u8::try_from(kind)) else { return usage() };
                match read(&args[at + 3]) {
                    Ok(bytes) => options.append.push((n, kind, bytes)),
                    Err(why) => {
                        eprintln!("mkiso: {why}");
                        return ExitCode::FAILURE;
                    }
                }
                at += 4;
                continue;
            }
            word if !word.starts_with('-') && dir.is_none() => {
                dir = Some(word.to_string());
                at += 1;
                continue;
            }
            _ => return usage(),
        }
        at += 2;
    }
    let (Some(out), Some(dir)) = (out, dir) else { return usage() };
    if options.disk_id.is_none() && std::env::var_os("SOURCE_DATE_EPOCH").is_none() {
        options.disk_id = Some(random_id());
    }
    if let Ok(epoch) = std::env::var("SOURCE_DATE_EPOCH") {
        match epoch.parse() {
            Ok(seconds) => options.time = Some(seconds),
            Err(_) => {
                eprintln!("mkiso: SOURCE_DATE_EPOCH is not a number of seconds");
                return ExitCode::from(2);
            }
        }
    }
    let made = mkiso::read_tree(Path::new(&dir)).and_then(|tree| mkiso::make(&tree, &options)).and_then(|image| mkiso::write(Path::new(&out), &image));
    match made {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mkiso: {error}");
            ExitCode::FAILURE
        }
    }
}
