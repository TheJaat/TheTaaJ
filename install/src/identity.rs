//! A disk as it was chosen (the design's "safety: the identity checked
//! before the first write"): its number, its size, its model and serial
//! number (block::IDENTITY; two disks of one model told apart), and a
//! BLAKE2b-256 of its first and last MiB - where its tables, boot
//! sectors and superblocks are. The engine reads all of it again as its
//! first act and writes nothing if anything differs: another stick in
//! the same port, or a disk written by something else since it was
//! chosen (mnt, or a second installer), is never erased on the strength
//! of a choice made about what was there before.

use alloc::string::String;

use crate::SECTOR;

/// The sectors hashed at each end: 1 MiB.
pub const HASHED: u64 = 2048;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    /// 1 to devices::TARGETS: which of init's names it is reached by.
    pub number: usize,
    pub sectors: u64,
    /// What its driver says it is ("" when it says nothing).
    pub model: String,
    /// Its serial number, as its driver says it ("" when it says none).
    pub serial: String,
    pub digest: [u8; 32],
}

/// Why an identity could not be taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unreadable(pub u64);

impl Identity {
    /// Disk `number` of `sectors`, read through `read` (false: the sector
    /// could not be read - then no identity, and nothing is written).
    pub fn take(number: usize, sectors: u64, model: &str, serial: &str, read: &mut dyn FnMut(u64, &mut [u8; SECTOR]) -> bool) -> Result<Identity, Unreadable> {
        let mut hash = crypto::blake2::Blake2b::new(32, b"TheTaaJ installer: a disk").expect("32 bytes, a short key");
        hash.update(&sectors.to_le_bytes());
        let mut sector = [0u8; SECTOR];
        let head = 0..sectors.min(HASHED);
        // The tail, not again where it meets the head (a small disk).
        let tail = sectors.saturating_sub(HASHED).max(head.end)..sectors;
        for lba in head.chain(tail) {
            if !read(lba, &mut sector) {
                return Err(Unreadable(lba));
            }
            hash.update(&sector);
        }
        let mut digest = [0u8; 32];
        hash.finish_into(&mut digest);
        Ok(Identity { number, sectors, model: String::from(model), serial: String::from(serial), digest })
    }

    /// Whether `now` is the same disk, unchanged.
    pub fn same(&self, now: &Identity) -> bool {
        self.number == now.number && self.sectors == now.sectors && self.model == now.model && self.serial == now.serial && crypto::ct::equal(&self.digest, &now.digest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use alloc::vec::Vec;

    fn of(number: usize, disk: &[[u8; SECTOR]], model: &str) -> Identity {
        Identity::take(number, disk.len() as u64, model, "S1", &mut |lba, out| match disk.get(lba as usize) {
            Some(s) => {
                *out = *s;
                true
            }
            None => false,
        })
        .unwrap()
    }

    #[test]
    fn a_disk_changed_anywhere_at_its_ends_is_another() {
        let disk = vec![[0u8; SECTOR]; 8192];
        let chosen = of(1, &disk, "QEMU NVMe Ctrl");
        assert!(chosen.same(&of(1, &disk, "QEMU NVMe Ctrl")));
        // Another number, model or size.
        assert!(!chosen.same(&of(2, &disk, "QEMU NVMe Ctrl")));
        assert!(!chosen.same(&of(1, &disk, "QEMU NVMe Ctrm")));
        assert!(!chosen.same(&of(1, &disk[..8191], "QEMU NVMe Ctrl")));
        // Another serial number: another disk of the same model.
        let mut other = chosen.clone();
        other.serial = String::from("S2");
        assert!(!chosen.same(&other));
        // A byte in the first MiB, or the last, changed: every place
        // tried at a stride.
        for lba in (0..HASHED).step_by(97).chain((8192 - HASHED..8192).step_by(89)) {
            let mut changed = disk.clone();
            changed[lba as usize][(lba % 512) as usize] = 1;
            assert!(!chosen.same(&of(1, &changed, "QEMU NVMe Ctrl")), "sector {lba}");
        }
        // In the middle: not looked at (the survey does not read it).
        let mut middle = disk.clone();
        middle[4096][0] = 1;
        assert!(chosen.same(&of(1, &middle, "QEMU NVMe Ctrl")));
    }

    #[test]
    fn a_small_disk_is_hashed_once_through_and_an_unreadable_one_gives_none() {
        let disk: Vec<[u8; SECTOR]> = (0..100u8).map(|n| [n; SECTOR]).collect();
        let mut reads = 0;
        let identity = Identity::take(1, 100, "", "", &mut |lba, out| {
            reads += 1;
            *out = disk[lba as usize];
            true
        });
        assert!(identity.is_ok());
        assert_eq!(reads, 100);
        assert_eq!(Identity::take(1, 4096, "", "", &mut |lba, _| lba < 10), Err(Unreadable(10)));
    }
}
