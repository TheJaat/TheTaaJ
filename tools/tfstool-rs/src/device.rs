//! Where the tool's blocks come from: an image file on the host.
//!
//! The `BlockDevice` trait and the in-memory test disk live in the
//! `taajfs` crate, with the format and the volume; this adds the one
//! device only a host has.

use std::fs::File;
use std::io::{self, ErrorKind, Read, Seek, SeekFrom, Write};

pub use taajfs::device::{BlockDevice, DeviceError, MemDevice};
use taajfs::format::{Block, BLOCK_SIZE};

/// A volume image on the host.
pub struct FileDevice {
    file: File,
    /// Where the volume starts in the file, in bytes: 0, or a TaajFS
    /// partition's start (an image made for a USB stick).
    start: u64,
    /// Its size in blocks, said by `blocks`: a pool's member's
    /// (`FileDevice::member`, fs-pool-1). None for every other image, as
    /// before: a volume's image says nothing of its own size.
    size: Option<u64>,
}

/// A block whose place in the file does not fit 64 bits.
const PAST_ANY_FILE: DeviceError = DeviceError::new("a block past what a file can hold");

impl FileDevice {
    /// Takes ownership of `file`. When the FileDevice is dropped, the
    /// file is closed with it - no `fclose` to forget on an error path.
    pub fn new(file: File) -> FileDevice {
        FileDevice { file, start: 0, size: None }
    }

    /// A pool's member (fs-pool-1): the whole file, its blocks counted by
    /// its length (whole blocks: a tail shorter than one is not used).
    pub fn member(file: File) -> io::Result<FileDevice> {
        let length = file.metadata()?.len();
        Ok(FileDevice { file, start: 0, size: Some(length / BLOCK_SIZE as u64) })
    }

    /// The volume in the file's TaajFS partition, if it has a partition
    /// table that lists one - an MBR partition of type 0x7F, or a GPT
    /// partition of TaajFS's type (`taajfs::partition`); else the whole
    /// file. The second value is the partition's first sector, if any.
    pub fn find(mut file: File) -> io::Result<(FileDevice, Option<u64>)> {
        const SECTOR: u64 = taajfs::partition::SECTOR as u64;
        let length = file.metadata()?.len();
        // A file shorter than a sector has no partition table: reading
        // sector 0 fails, and the volume is the whole file.
        let partition = taajfs::partition::find_volume(length / SECTOR, &mut |lba, out| {
            file.seek(SeekFrom::Start(lba * SECTOR)).is_ok() && file.read_exact(out).is_ok()
        });
        let start = partition.map_or(0, |(first, _)| first * taajfs::partition::SECTOR as u64);
        Ok((FileDevice { file, start, size: None }, partition.map(|(first, _)| first)))
    }

    /// Block `number`'s place in the file, in bytes: none past 64 bits
    /// (fs-pool-1: checked, never a place cut short).
    fn byte_offset(&self, number: u64) -> Result<u64, DeviceError> {
        number.checked_mul(BLOCK_SIZE as u64).and_then(|bytes| bytes.checked_add(self.start)).ok_or(PAST_ANY_FILE)
    }
}

/// An I/O error as the volume sees it: what failed, and the OS's code.
fn device_error(what: &'static str) -> impl Fn(io::Error) -> DeviceError {
    move |e| DeviceError { what, code: e.raw_os_error().map(i64::from) }
}

impl BlockDevice for FileDevice {
    /// Past the end of the file reads as zeros, as in the C tool: that
    /// is what an unwritten part of a fresh image looks like.
    fn read_block(&mut self, number: u64, buffer: &mut Block) -> Result<(), DeviceError> {
        let error = device_error("reading the image");
        self.file.seek(SeekFrom::Start(self.byte_offset(number)?)).map_err(&error)?;

        let mut filled = 0;
        while filled < BLOCK_SIZE {
            match self.file.read(&mut buffer[filled..]) {
                Ok(0) => break, // end of file
                Ok(n) => filled += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(error(e)),
            }
        }
        buffer[filled..].fill(0);
        Ok(())
    }

    fn write_block(&mut self, number: u64, buffer: &Block) -> Result<(), DeviceError> {
        let error = device_error("writing the image");
        self.file.seek(SeekFrom::Start(self.byte_offset(number)?)).map_err(&error)?;
        // `write_all` keeps writing until every byte is out or an error
        // occurs - a short write cannot slip through unnoticed.
        self.file.write_all(buffer).map_err(&error)
    }

    /// Nothing: the image is a file on the host, and what was written
    /// is in the host's hands once `write_all` returns - it survives
    /// this program ending, which is all an image being built needs.
    /// Making it survive the host losing power too (`sync_data`) would
    /// cost a host disk flush at every commit, thousands in a test run,
    /// for images that are thrown away.
    fn flush(&mut self) -> Result<(), DeviceError> {
        Ok(())
    }

    /// The blocks' space given back to the host's file system: a hole
    /// punched in the image (Linux's `fallocate`, PUNCH_HOLE with
    /// KEEP_SIZE: the file as long as before, the hole reading as
    /// zeros). Elsewhere, or where the host's file system cannot, an
    /// error - which the volume takes as "not done", nothing more.
    fn discard(&mut self, first: u64, count: u64) -> Result<(), DeviceError> {
        let offset = self.byte_offset(first)?;
        let length = count.checked_mul(BLOCK_SIZE as u64).ok_or(PAST_ANY_FILE)?;
        punch_hole(&self.file, offset, length).map_err(device_error("punching a hole in the image"))
    }

    /// A pool's member's size; for any other image none, the default.
    fn blocks(&mut self) -> Option<u64> {
        self.size
    }
}

#[cfg(target_os = "linux")]
fn punch_hole(file: &File, offset: u64, length: u64) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    // glibc's, declared here rather than through the libc crate: the
    // tool depends on nothing but our own crates.
    extern "C" {
        fn fallocate(fd: i32, mode: i32, offset: i64, len: i64) -> i32;
    }
    const FALLOC_FL_KEEP_SIZE: i32 = 0x01;
    const FALLOC_FL_PUNCH_HOLE: i32 = 0x02;
    let (Ok(offset), Ok(length)) = (i64::try_from(offset), i64::try_from(length)) else {
        return Err(io::Error::from(ErrorKind::InvalidInput));
    };
    // SAFETY: `fallocate` takes plain integers and touches no memory of
    // ours; the descriptor is `file`'s, open for writing, and stays open
    // for the call (`file` is borrowed).
    let result = unsafe { fallocate(file.as_raw_fd(), FALLOC_FL_PUNCH_HOLE | FALLOC_FL_KEEP_SIZE, offset, length) };
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[cfg(not(target_os = "linux"))]
fn punch_hole(_: &File, _: u64, _: u64) -> io::Result<()> {
    Err(io::Error::from(ErrorKind::Unsupported))
}
