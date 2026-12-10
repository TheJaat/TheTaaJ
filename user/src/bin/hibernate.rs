//! `hibernate`: hibernation's first step (K245) - an image of memory
//! written to the disk, sealed, and checked on the next boot. Resuming
//! from it is the next step (see the journal entry, power-3).
//!
//!   hibernate image PASSPHRASE   the kernel's snapshot of memory
//!                                (HIBERNATE_SNAPSHOT: every used page,
//!                                copied with nothing else running),
//!                                sealed and written to var/hibernate
//!   hibernate check PASSPHRASE   var/hibernate read back: its header,
//!                                every page's seal, the frames in order
//!
//! The image is sealed as K183's swap is - ChaCha20-Poly1305, the
//! audited library - but with a key made from the passphrase
//! (Argon2id, a fresh salt each image), since it must open again after
//! the power was off (devices::hibernate has the layout and the checks).
//!
//! **Only on a test disk** for now: this writes as much as the machine
//! has in use, and a disk without the file `hibernate-test` (the test
//! puts it there) is left alone - the user's own disk is never written.
//! The snapshot needs a single CPU (the others are not yet stopped for
//! it) and as much memory free as is used.

#![no_std]
#![no_main]

extern crate alloc;

use crypto::argon2::Params;
use crypto::{Audited, Suite};
use devices::hibernate::{self, Header, Sealer, HEADER, PAGE, RECORD};
use taaj::{eprintln, println};

taaj::program!(main);

const FILE: &str = "var/hibernate";
const MARK: &str = "hibernate-test";
/// Argon2id's cost: 8 MiB, one pass - a few seconds on QEMU without an
/// FPU; a real machine's would be more (and the loader's to match).
const MEMORY_KIB: u32 = 8 * 1024;
const PASSES: u32 = 1;
/// Records written at a time.
const BATCH: usize = 16;

struct Key([u8; 32]);

impl Sealer for Key {
    fn seal(&self, nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
        Audited::chacha20poly1305_seal(&self.0, nonce, aad, data)
    }
    fn open(&self, nonce: &[u8; 12], aad: &[u8], data: &mut [u8], tag: &[u8; 16]) -> bool {
        Audited::chacha20poly1305_open(&self.0, nonce, aad, data, tag).is_ok()
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        // SAFETY: a volatile write to our own array: the key not left
        // in memory once done.
        for b in self.0.iter_mut() {
            unsafe { core::ptr::write_volatile(b, 0) };
        }
    }
}

fn key(passphrase: &str, header: &Header) -> Option<Key> {
    let mut key = Key([0; 32]);
    let params = Params { passes: header.passes, memory: header.memory_kib, lanes: 1 };
    Audited::argon2id(params, passphrase.as_bytes(), &header.salt, &[], b"TheTaaJ hibernate", &mut key.0).ok()?;
    Some(key)
}

fn usage() -> i64 {
    eprintln!("usage: hibernate image PASSPHRASE | hibernate check PASSPHRASE | hibernate resume PASSPHRASE");
    2
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let (Some(what), Some(passphrase), None) = (arguments.first(), arguments.get(1), arguments.get(2)) else { return usage() };
    let Some(files) = taaj::file_service() else {
        eprintln!("hibernate: this program was not given the files");
        return 2;
    };
    if files.size(MARK).is_err() {
        eprintln!("hibernate: this is not a test disk (no {MARK} on it): nothing written - hibernation is tried on test disks only, for now");
        return 3;
    }
    match what.as_str() {
        "image" => image(&files, passphrase),
        "check" => check(&files, passphrase),
        "resume" => resume(&files, passphrase),
        _ => usage(),
    }
}

fn image(files: &taaj::files::Files, passphrase: &str) -> i64 {
    let Some(system) = taaj::services().and_then(|services| services.lookup("system.debug").ok()) else {
        eprintln!("hibernate: this program was not given the system's handle with DEBUG (system.debug)");
        return 2;
    };
    let started = taaj::monotonic_ns();
    let snapshot = match taaj::hibernate_snapshot(system) {
        // A later boot restored the image this call made: this program,
        // and every other, goes on from here (power-4).
        Ok(abi::hibernate::RESUMED) => {
            println!("hibernate: resumed - this machine is back where it was when the image was made");
            return restart_drivers();
        }
        Ok(handle) => handle,
        Err(abi::Error::AccessDenied) if taaj::system_info(system).is_ok_and(|i| i.cpus > 1) => {
            eprintln!("hibernate: more than one CPU runs - the snapshot needs one, until the others can be stopped for it");
            return 1;
        }
        Err(error) => {
            eprintln!("hibernate: the kernel made no snapshot ({error:?})");
            return 1;
        }
    };
    let took = (taaj::monotonic_ns() - started) / 1_000_000;
    let Ok(base) = taaj::memory_map(snapshot, false) else {
        eprintln!("hibernate: the snapshot cannot be mapped");
        return 1;
    };
    let pages = taaj::memory_size(snapshot).unwrap_or(0) / PAGE as u64;
    // SAFETY: the mapping is the snapshot's, `pages` pages, read-only.
    let words = unsafe { core::slice::from_raw_parts(base as *const u64, kernel64_header_words()) };
    let Some((frames, count, index, _)) = read_snapshot_header(words, pages) else {
        eprintln!("hibernate: the snapshot's header is not one");
        return 1;
    };
    let mut salt = [0u8; 16];
    if taaj::random(&mut salt).is_err() {
        eprintln!("hibernate: no random numbers for the salt");
        return 1;
    }
    let header = Header { salt, memory_kib: MEMORY_KIB, passes: PASSES, count, frames, source: hibernate::Source::Passphrase };
    let mut resume = [0u64; hibernate::RESUME_WORDS];
    resume.copy_from_slice(&words[6..6 + hibernate::RESUME_WORDS]);
    let Some(key) = key(passphrase, &header) else {
        eprintln!("hibernate: the key could not be made");
        return 1;
    };
    let _ = files.make_directory("var");
    if files.write(FILE, &header.encode_resume(&key, &resume)).is_err() {
        eprintln!("hibernate: cannot write /{FILE}");
        return 1;
    }
    let mut batch = alloc::vec![0u8; BATCH * RECORD];
    let mut at = HEADER as u64;
    let mut i = 0u64;
    while i < count {
        let n = (count - i).min(BATCH as u64) as usize;
        for (j, out) in batch.chunks_exact_mut(RECORD).take(n).enumerate() {
            let k = i + j as u64;
            let word = kernel64_header_words() + k as usize;
            // SAFETY: inside the snapshot's index and pages (its header
            // checked against its size).
            let (frame, page) = unsafe {
                let frame = *(base as *const u64).add(word);
                (frame, core::slice::from_raw_parts(base.add(((index + k) as usize) * PAGE), PAGE))
            };
            hibernate::seal_record(&header, k, frame, page, &key, out.try_into().unwrap());
        }
        if files.write_from(FILE, at, &batch[..n * RECORD]).is_err() {
            eprintln!("hibernate: writing /{FILE} failed at page {i}");
            return 1;
        }
        at += (n * RECORD) as u64;
        i += n as u64;
    }
    let _ = taaj::memory_unmap(base);
    let _ = taaj::close(snapshot);
    println!(
        "hibernate: {count} pages ({} MiB) of a {} MiB machine copied in {took} ms with nothing else running, sealed and written to /{FILE} ({} MiB)",
        count * PAGE as u64 >> 20,
        frames * PAGE as u64 >> 20,
        header.file_bytes() >> 20
    );
    0
}

/// The image's header read, its key made and checked, its length
/// checked: (header, key, the header's bytes), or the exit status.
fn open(files: &taaj::files::Files, passphrase: &str) -> Result<(Header, Key, alloc::vec::Vec<u8>), i64> {
    let mut first = alloc::vec::Vec::new();
    let _ = files.read_from(FILE, 0, |piece| first.extend_from_slice(piece));
    let Some(header) = Header::peek(&first) else {
        println!("hibernate: no image in /{FILE}");
        return Err(1);
    };
    // A keyring image (version 3, hibernate-key-1) is never opened with
    // a passphrase: no downgrade.
    if !header.opens_with(hibernate::Source::Passphrase) {
        println!("hibernate: /{FILE} is sealed with the keyring's key, not a passphrase - it opens only after login");
        return Err(1);
    }
    let Some(key) = key(passphrase, &header) else { return Err(1) };
    if !header.verify(&first, &key) {
        println!("hibernate: /{FILE}: the passphrase is not the image's, or its header was changed");
        return Err(1);
    }
    if files.size(FILE).ok() != Some(header.file_bytes()) {
        println!("hibernate: /{FILE}: {} bytes, not the {} its header says - cut short or added to", files.size(FILE).unwrap_or(0), header.file_bytes());
        return Err(1);
    }
    Ok((header, key, first))
}

/// Record `i` read whole into `record`; false (said) if it cannot be.
fn read_record(files: &taaj::files::Files, i: u64, record: &mut [u8; RECORD]) -> bool {
    let mut got = 0;
    while got < RECORD {
        let at = HEADER as u64 + i * RECORD as u64 + got as u64;
        let mut n = 0;
        let _ = files.read_from(FILE, at, |piece| {
            n = piece.len().min(RECORD - got);
            record[got..got + n].copy_from_slice(&piece[..n]);
        });
        if n == 0 {
            println!("hibernate: /{FILE}: page {i} could not be read");
            return false;
        }
        got += n;
    }
    true
}

fn check(files: &taaj::files::Files, passphrase: &str) -> i64 {
    let (header, key, _) = match open(files, passphrase) {
        Ok(opened) => opened,
        Err(status) => return status,
    };
    let mut record = [0u8; RECORD];
    let mut last = None;
    for i in 0..header.count {
        if !read_record(files, i, &mut record) {
            return 1;
        }
        match hibernate::open_record(i, &header, &mut record, &key, last) {
            Ok(frame) => last = Some(frame),
            Err(why) => {
                println!("hibernate: /{FILE}: page {i} fails its check ({why:?})");
                return 1;
            }
        }
    }
    println!("hibernate: /{FILE} holds a whole image - {} pages of a {} MiB machine, every page's seal checked", header.count, header.frames * PAGE as u64 >> 20);
    0
}

/// Resumes the machine from the image (power-4): opened and checked
/// page by page as `check` does, laid out in a memory object as the
/// kernel's snapshot was, and handed to HIBERNATE_RESTORE - which
/// replaces this boot's memory with it and does not come back. One CPU
/// only, as the image was made with.
fn resume(files: &taaj::files::Files, passphrase: &str) -> i64 {
    let Some(system) = taaj::services().and_then(|services| services.lookup("system.debug").ok()) else {
        eprintln!("hibernate: this program was not given the system's handle with DEBUG (system.debug)");
        return 2;
    };
    if taaj::system_info(system).is_ok_and(|i| i.cpus > 1) {
        println!("hibernate: more than one CPU runs - an image is resumed with one, as it was made: nothing done");
        return 1;
    }
    let (header, key, first) = match open(files, passphrase) {
        Ok(opened) => opened,
        Err(status) => return status,
    };
    let Some(resume) = header.resume(&first, &key) else {
        println!("hibernate: /{FILE}: the kernel's words in its header fail their check");
        return 1;
    };
    let words = kernel64_header_words() as u64;
    let count = header.count;
    let index = ((words + count) * 8).div_ceil(PAGE as u64);
    let pages = index + count;
    let Ok(memory) = taaj::memory_create(pages * PAGE as u64) else {
        println!("hibernate: no room for the image's {} MiB in memory", pages * PAGE as u64 >> 20);
        return 1;
    };
    let Ok(base) = taaj::memory_map(memory, true) else {
        println!("hibernate: the image's memory cannot be mapped");
        return 1;
    };
    let w = base.cast::<u64>();
    let head = [SNAPSHOT_MAGIC, SNAPSHOT_VERSION, header.frames, count, index, PAGE as u64];
    // SAFETY: the object is `pages` pages, mapped writable; the header
    // and index are its first `index` pages, the copies the rest.
    unsafe {
        for (i, word) in head.iter().chain(&resume).enumerate() {
            w.add(i).write(*word);
        }
    }
    let mut record = [0u8; RECORD];
    let mut last = None;
    for i in 0..count {
        if !read_record(files, i, &mut record) {
            return 1;
        }
        match hibernate::open_record(i, &header, &mut record, &key, last) {
            Ok(frame) => {
                last = Some(frame);
                // SAFETY: as above.
                unsafe {
                    w.add((words + i) as usize).write(frame);
                    core::ptr::copy_nonoverlapping(record[8..8 + PAGE].as_ptr(), base.add(((index + i) as usize) * PAGE), PAGE);
                }
            }
            Err(why) => {
                println!("hibernate: /{FILE}: page {i} fails its check ({why:?}): nothing restored");
                return 1;
            }
        }
    }
    // An image is resumed once: put aside before the kernel is asked
    // (a machine that resumed and went on must not be taken back to it
    // by the next boot), and back if the kernel says no.
    if files.rename(FILE, USED).is_err() {
        println!("hibernate: /{FILE} cannot be put aside: nothing restored");
        return 1;
    }
    println!("hibernate: {count} pages opened and checked; /{FILE} put aside as /{USED}; restoring");
    let refused = taaj::hibernate_restore(system, memory);
    let _ = files.rename(USED, FILE);
    println!("hibernate: the kernel did not restore the image ({refused:?}) - made by another kernel, or on a machine with other memory? /{FILE} is back");
    1
}

/// After a resume (power-5): the devices were set up again by the boot
/// that restored, their DMA stopped - init restarts their drivers and
/// what uses them ("resumed", on init.services).
fn restart_drivers() -> i64 {
    let Some(services) = taaj::services().and_then(|s| s.lookup("init.services").ok()) else {
        println!("hibernate: not given init.services - the drivers were not restarted");
        return 1;
    };
    let Ok((answer, theirs)) = taaj::channel_create() else { return 1 };
    let mut request = alloc::vec![abi::init::services::RESTART];
    request.extend_from_slice(b"resumed");
    if taaj::send(services, &request, &[theirs]).is_err() {
        println!("hibernate: init was not told of the resume");
        return 1;
    }
    // Each stop waits up to 2 s for its service to end: room for many.
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    match taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + 6000) {
        Ok((n, _)) if n > 0 && reply[0] == abi::init::services::OK => {
            println!("hibernate: {}", core::str::from_utf8(&reply[1..n]).unwrap_or("?"));
            0
        }
        _ => {
            println!("hibernate: init did not restart the drivers");
            1
        }
    }
}

/// The snapshot's header (kernel64::hibernate's: magic, version, frames,
/// copies, index pages, page size, then the six resume words) - read
/// here as words, the kernel's crate not being a user program's.
fn kernel64_header_words() -> usize {
    12
}
const SNAPSHOT_MAGIC: u64 = u64::from_le_bytes(*b"TAAJSNAP");
const SNAPSHOT_VERSION: u64 = 2;
/// Where a resumed image is put aside.
const USED: &str = "var/hibernate.used";

fn read_snapshot_header(w: &[u64], pages: u64) -> Option<(u64, u64, u64, u64)> {
    let (magic, version, frames, count, index, page) = (w[0], w[1], w[2], w[3], w[4], w[5]);
    let needed = ((kernel64_header_words() as u64 + count) * 8).div_ceil(page.max(1));
    (magic == SNAPSHOT_MAGIC && version == SNAPSHOT_VERSION && page == PAGE as u64 && index >= needed && index + count <= pages).then_some((frames, count, index, page))
}
