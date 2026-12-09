//! discardcheck: a test of DISCARD (J117, TRIM) through each disk the
//! installer may use - "install.disk", "install.disk.2", "install.disk.3"
//! - whatever drives it (blk, ahci, nvme).
//!
//! For each: INFO says whether the disk takes discards. If it does,
//! sectors DISCARDED_FROM to DISCARDED_FROM + DISCARDED are discarded and
//! the wrong requests are refused (past the end, none, more than the
//! disk's most); the boot test then reads the image files from outside:
//! the discarded sectors zeros (QEMU with `discard=unmap` punches them
//! out of the file), every other byte as it was. If it does not, a
//! discard must be answered UNSUPPORTED.
//!
//!   with programs discardcheck        (its manifest: the three disks)
//!
//! Exit code 0 if every check held, else the line of the failed one.

#![no_std]
#![no_main]

use abi::block;
use taaj::disk::{Disk, DiskError};
use taaj::println;

taaj::program!(main);

const DISCARDED_FROM: u64 = 4096;
const DISCARDED: u32 = 2048;

fn main() -> i64 {
    let Some(services) = taaj::services() else {
        println!("[discardcheck] started without its names");
        return 1;
    };
    let mut disks = 0;
    for name in ["install.disk", "install.disk.2", "install.disk.3"] {
        let Ok(channel) = services.lookup(name) else { continue };
        disks += 1;
        let disk = Disk::new(channel);
        macro_rules! check {
            ($held:expr, $what:expr) => {
                if !$held {
                    println!("[discardcheck] {name}: FAILED: {}", $what);
                    return i64::from(line!());
                }
            };
        }
        let Ok((sectors, _)) = disk.info() else {
            println!("[discardcheck] {name}: FAILED: the driver does not answer");
            return i64::from(line!());
        };
        let refused = |result: Result<(), DiskError>, status: u8| matches!(result, Err(DiskError::Refused(s)) if s == status);
        match disk.discard_info() {
            Ok(Some((granularity, most))) => {
                check!(granularity >= 1 && most >= 1, "the limits make no sense");
                check!(sectors >= DISCARDED_FROM + u64::from(DISCARDED) + 1, "the disk is too small for the test");
                check!(disk.discard(DISCARDED_FROM, DISCARDED.min(most)).is_ok(), "the discard was not taken");
                check!(refused(disk.discard(sectors - 1, 2), block::OUT_OF_RANGE), "a discard past the end was not refused");
                check!(refused(disk.discard(0, 0), block::BAD_REQUEST), "a discard of nothing was not refused");
                if most < u32::MAX {
                    check!(refused(disk.discard(0, most + 1), block::BAD_REQUEST), "a discard of more than the most was not refused");
                }
                check!(disk.flush().is_ok(), "the flush after it failed");
                println!(
                    "[discardcheck] {name}: takes discards (granularity {granularity}, up to {most} sectors); {DISCARDED} sectors from {DISCARDED_FROM} discarded; the wrong ones refused"
                );
            }
            Ok(None) => {
                check!(refused(disk.discard(DISCARDED_FROM, 1), block::UNSUPPORTED), "a disk that takes none did not say UNSUPPORTED");
                println!("[discardcheck] {name}: takes no discards, and says so");
            }
            Err(_) => {
                println!("[discardcheck] {name}: FAILED: INFO was not answered");
                return i64::from(line!());
            }
        }
    }
    println!("[discardcheck] {disks} disk(s), every check held");
    0
}
