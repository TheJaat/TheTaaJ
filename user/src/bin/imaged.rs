//! imaged - prepared images for programs that name an interpreter or
//! shared libraries (K216, docs/shared-libraries.md §3a).
//!
//! Startup handles, from init:
//!   0  "imaged"'s requests (receive only)
//!   1  its registry, on which only "packages" is: /system, read-only,
//!      where the shared libraries are (`/system/lib`)
//!   2  "build-code"'s requests (receive only, k261-macros-2): the
//!      channel LoadFile is served on - the shell gives its other end
//!      only to programs whose manifest says `uses build-code` (rustc)
//!   3  the kernel's linker handle, if init had one (shlib-8): what
//!      marks a library image linked for a running process, which the
//!      kernel's PROCESS_MAP_IMAGE alone maps - imaged is its only holder
//!
//! Since protocol version 2 (shlib-8), also Load: a library for a
//! running process (dlopen), linked against the images the process
//! hands over (link.rs's `link_late`), from /system/lib only, sealed
//! and marked.
//!
//! Since version 4 (k261-macros-2, the user's option A for Rust
//! proc-macros), also LoadFile: a library that is no signed package's -
//! a file the asker hands over, such as a proc-macro cargo has just built
//! - linked as Load links one, its needs from /system/lib only. Served
//! only on "build-code": asked on "imaged", it is refused here, whatever
//! the asker's libc does. Such an image is said on the log as unsigned.
//!
//! libc's posix_spawn asks it only for a dynamic program: Prepare
//! (idl/imaged.idl), with the program's sealed file object, read-only,
//! and a channel for the answer - the one imaged is asked on is every
//! asker's. What is done is plan.rs's, tested on the host: a static
//! program is NOT_DYNAMIC; one that names an interpreter and needs
//! nothing of it gets the trivial image - a sealed copy, its PT_INTERP
//! header made PT_NULL - which init starts as any file. The rest is
//! linked ahead of time (link.rs, shlib-2) with its libraries from
//! /system/lib, if its float ABI is this system's: one image, a static
//! position-independent program the kernel places and relocates as any
//! other. What cannot be linked is REFUSED, and why.
//!
//! Restart and upgrade (K216 step 7, docs/shared-libraries.md §7):
//!   - it is a service like the others: init starts it again when it
//!     ends, on the same "imaged" channel, so requests sent meanwhile
//!     wait there for the next imaged; libc asks once more if its own
//!     request went down with the old one (libc/src/imaged.rs, `Gone`),
//!     and a static program never asks at all;
//!   - an image is kept under its libraries' signed hashes, so a library
//!     upgraded is never in an image started after it, and the images
//!     of the old one are put out when their program is next started
//!     (cache.rs, `stale`); a program running keeps the old pages, which
//!     the kernel holds, until it ends;
//!   - what it keeps is a cache: when the machine's memory runs low (the
//!     kernel's pressure handle, K86) it lets every kept image and
//!     library go, and keeps nothing new while it stays low - each made
//!     again on demand.
//!
//! Big files are paged (j29-paged-2): a library in /system/lib past one
//! MAP (fileserver's PAGED_MIN, 4 MiB) is mapped from a clean paged
//! object packages makes of it (MAP_PAGED, read from the package as it
//! was checked) - and a program past it could be composed from the file
//! object it was handed, but is not (`PAGE_BIG_PROGRAMS`, k261-rest-1: a
//! late library is linked against the running program's images, and
//! such an image, which cannot be mapped, would be read whole for each
//! one - `read_image` does that for one with a big library's pages).
//! Their read-only segments are left
//! out of what the linker copies (link.rs's `link_paged`): imaged reads
//! only headers, symbols and relocations, and the image is composed of
//! the files' pages there (share.rs's `File`, a mixed object in the kernel), each
//! read only when the program first touches it. Pages a relocation
//! writes are the image's own, as before; smaller files as before.
//!
//! It holds its requests, and /system to read: no other files, no other
//! service. What it reads is what it is handed, mapped read-only, and
//! the signed packages' libraries; what it hands back is sealed before
//! it goes, so the asker can never write the image init starts, nor
//! imaged change it afterwards.

#![no_std]
#![no_main]

extern crate alloc;

// A file of its own, beside this one: the AArch64 build takes only
// user/src/bin/*.rs (USER_A64_BINS), so imaged is one file there too.
#[path = "imaged/plan.rs"]
mod plan;
#[path = "imaged/link.rs"]
mod link;
#[path = "imaged/cache.rs"]
mod cache;
#[path = "imaged/share.rs"]
mod share;

use cache::{Cache, Hash};
use crypto::sha2::Sha256;
use plan::Plan;
use protocols::imaged::{Image, Load, LoadFile, Prepare, Prepared, Request, Reserve, Version, VERSION};
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use fileserver::protocol::{MAP_PAGED, PAGED_MIN};
use taaj::files::Files;
use taaj::services::Services;
use taaj::{println, Handle};

/// Whether a program past PAGED_MIN is composed from its own file
/// (j29-paged-2). Off (k261-rest-1): see `image`. Turned on, such an
/// image is never marked as imaged's (`share::markable`), so no library
/// can be loaded into it later - MEMORY_READ reads only marked mixed
/// images, and the program's file is the asker's, its pager perhaps too.
const PAGE_BIG_PROGRAMS: bool = false;

taaj::program!(main);

/// The longest reason sent (idl/imaged.idl: at most 256 bytes).
const REASON_MAX: usize = 256;
/// Room for any message, and any number of handles, a channel can
/// carry: a message too big for the buffer would stay first in the
/// queue, and every asker after it would wait behind it for good.
const MESSAGE_MAX: usize = abi::MESSAGE_MAX as usize;
const HANDLES_MAX: usize = abi::MESSAGE_HANDLES_MAX as usize;
/// The images kept (cache.rs): at most this many, and this many bytes of
/// them. libc.so's image of a small program is about 1.2 MiB: 32 MiB
/// keep some 25 programs ready.
const CACHE_IMAGES: usize = 32;
const CACHE_BYTES: u64 = 32 << 20;
/// The attribute of a file in /system that says its SHA-256, as its
/// package was signed with it - if packagefs gives it (cache.rs). Then
/// a library is not read to know whether a kept image still holds it.
const SIGNED_HASH: &str = "taaj:sha256";
/// The libraries kept, checked, for the next link (System::checked).
const LIBRARY_BYTES: usize = 8 << 20;
/// The paged libraries kept (j29-paged-2): not counted in LIBRARY_BYTES,
/// at most this many, the oldest out first.
const PAGED_KEPT: usize = 8;
/// The rights of the handles to an image imaged hands out: every one
/// but WRITE. A composed image's handle has no WRITE (MEMORY_COMPOSE:
/// it is sealed), and a duplicate cannot ask for more than its handle
/// has - asking for all of them, as before spawn-5, would be refused,
/// and no image kept. A sealed copy is written by nobody either.
const IMAGE_RIGHTS: u32 = abi::rights::ALL & !abi::rights::WRITE;

/// The rights to ask for a copy of `image`'s handle with: IMAGE_RIGHTS,
/// less any its handle lacks. An image composed of a paged library's
/// pages (j29-paged-2) has only what packages' handle to the library had
/// (READ, DUPLICATE, TRANSFER: MEMORY_COMPOSE gives no right a source
/// lacked), and a copy asking for more is refused - the image was then
/// never kept.
fn image_rights(image: Handle) -> u32 {
    IMAGE_RIGHTS & taaj::rights_of(image)
}
/// The zeroes images are composed of where they have nothing else
/// (spawn-5): the gaps between a library's segments, up to its alignment
/// - 64 KiB on AArch64.
const ZERO_BYTES: u64 = 64 << 10;

// link.rs is built alone for its tests, without abi: its copy of the
// relocation's number must be the kernel's.
const _: () = assert!(link::R_TAAJ_IMAGE_BASE == abi::image::R_TAAJ_IMAGE_BASE);

fn close(handles: &[Handle]) {
    for &handle in handles {
        let _ = taaj::close(handle);
    }
}

/// Answers on `to`, with the image if there is one (moved, not copied).
fn answer(to: Handle, status: u32, reason: &str, image: Option<Handle>) {
    let mut out = [0u8; 4 + REASON_MAX];
    let Some(length) = (Prepared { status, reason }).encode(&mut out) else { return };
    let given: &[Handle] = match &image {
        Some(image) => core::slice::from_ref(image),
        None => &[],
    };
    if taaj::send(to, &out[..length], given).is_err() {
        // The asker gave up (its 200 ms passed): the image goes with it.
        close(given);
    }
}

/// The trivial image of the program in `file` (`bytes`, mapped): a new
/// memory object, the same bytes with the PT_INTERP header PT_NULL,
/// sealed. None if memory for it cannot be had.
fn trivial_image(bytes: &[u8], interp_at: usize) -> Option<Handle> {
    sealed(bytes, |copy| plan::make_image(copy, interp_at))
}

/// `bytes` in a new memory object, changed by `change`, sealed.
fn sealed(bytes: &[u8], change: impl FnOnce(&mut [u8])) -> Option<Handle> {
    sealed_filled(bytes.len(), |copy| {
        copy.copy_from_slice(bytes);
        change(copy);
    })
}

/// A new memory object of `length` bytes, written by `fill` where it is
/// mapped (zeroes until then), sealed - with no copy of them anywhere
/// else (loader-safe-1's review: an image's own pages go straight in).
fn sealed_filled(length: usize, fill: impl FnOnce(&mut [u8])) -> Option<Handle> {
    let image = taaj::memory_create(length.max(1) as u64).ok()?;
    let Ok(address) = taaj::memory_map(image, true) else {
        close(&[image]);
        return None;
    };
    // SAFETY: the mapping is the object's, at least `length` bytes,
    // writable, and unmapped before the seal below.
    let copy = unsafe { core::slice::from_raw_parts_mut(address, length) };
    fill(copy);
    let _ = taaj::memory_unmap(address);
    // Sealed (J58): nobody - init, the asker, imaged - writes it again.
    if taaj::memory_seal(image).is_err() {
        close(&[image]);
        return None;
    }
    Some(image)
}

/// `bytes` in a new sealed memory object, and that mapped read-only:
/// the handle, and where. None if memory for it cannot be had.
fn sealed_and_mapped(bytes: &[u8]) -> Option<(Handle, *const u8)> {
    let object = sealed(bytes, |_| {})?;
    match taaj::memory_map(object, false) {
        Ok(at) => Some((object, at)),
        Err(_) => {
            close(&[object]);
            None
        }
    }
}

/// A big library (j29-paged-2): the file at `path` in /system, past one
/// MAP, as the clean paged object packages makes of it (MAP_PAGED),
/// mapped read-only - its pages read only where they are read. None if
/// it is not that big, or packages will not: it is read as before.
fn paged_library(packages: &Files, name: &str, path: &str, hash: Hash) -> Option<Kept> {
    let (_, size) = packages.stat(path).ok()?;
    if size <= PAGED_MIN {
        return None;
    }
    // One byte more than STAT said: a file grown meanwhile says so.
    let (object, got) = packages.map(path, 0, size + 1, MAP_PAGED).ok()?;
    let length = usize::try_from(size).ok().filter(|_| got == size);
    let Some((length, at)) = length.and_then(|length| Some((length, taaj::memory_map(object, false).ok()?))) else {
        close(&[object]);
        return None;
    };
    Some(Kept { hash, object, at, length, paged: true, name: String::from(name) })
}

/// A library checked against its signed hash, kept (System::checked):
/// in a sealed memory object of its own (spawn-5), read through a
/// read-only mapping of it - the bytes linked - and whose pages the
/// images linked with it are composed of, shared, not copied
/// (share.rs). Unmapped and closed when the last holder lets it go: an
/// image composed of its pages keeps them (the kernel holds the object).
struct Kept {
    hash: Hash,
    object: Handle,
    at: *const u8,
    length: usize,
    /// A clean paged object of the library's file (j29-paged-2), not a
    /// copy: its mapping fills a page only where it is read, and it is
    /// not counted against LIBRARY_BYTES - its pages are given back by
    /// the kernel when memory runs low, and read again if touched.
    paged: bool,
    /// Its name in /system/lib.
    name: String,
}

impl Kept {
    /// What it counts against LIBRARY_BYTES: a paged one nothing.
    fn counted(&self) -> usize {
        if self.paged { 0 } else { self.length }
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: a read-only mapping of a sealed object, `length` bytes,
        // unmapped only when this is dropped.
        unsafe { core::slice::from_raw_parts(self.at, self.length) }
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        let _ = taaj::memory_unmap(self.at as *mut u8);
        close(&[self.object]);
    }
}

/// A library read from /system/lib, and the hash its package was
/// signed with, if packagefs says it - then its bytes were checked
/// against it, and they are kept (`kept`; `bytes` then empty).
struct Library {
    name: String,
    bytes: Vec<u8>,
    kept: Option<Rc<Kept>>,
    signed: Option<Hash>,
}

impl Library {
    /// Whether it is read from a paged object (j29-paged-2).
    fn paged(&self) -> bool {
        self.kept.as_ref().is_some_and(|kept| kept.paged)
    }

    fn bytes(&self) -> &[u8] {
        match &self.kept {
            Some(kept) => kept.bytes(),
            None => &self.bytes,
        }
    }
}

fn sha256(parts: &[&[u8]]) -> Hash {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
    }
    hash.finish()
}

/// What imaged keeps from one request to the next.
struct State {
    system: System,
    /// The images made, for the next start of the same program.
    images: Cache<Handle>,
    /// ZERO_BYTES of zeroes, sealed, made at the first image that needs
    /// them (spawn-5).
    zero: Option<Handle>,
    /// The kernel's linker handle (shlib-8): None if init gave none, and
    /// then nothing is loaded later.
    linker: Option<Handle>,
    /// The kernel's memory-pressure signal (K86; K216 step 7): ready
    /// while the machine's memory runs low. None if the kernel gave none:
    /// then the cache is only bounded, as before.
    pressure: Option<Handle>,
    /// When the signal was last seen ready (monotonic ns; 0: never), for
    /// `short`.
    low_at: core::cell::Cell<u64>,
    /// Prepares refused for a program file an asker pages itself or did
    /// not seal (clean-pager-1), or that could not be copied in time or
    /// at all (loader-safe-1): said at most once a second.
    forged: plan::Quiet,
    /// Every other refusal (loader-safe-1): said at most REFUSALS_SAID
    /// times a second - any asker can be refused as fast as it asks.
    refusals: plan::Quiet,
}

/// The refusals said a second beside the forged Prepares (`State::
/// refusals`): enough for every refusal a person or a build meets, not a
/// log filled by a loop.
const REFUSALS_SAID: u32 = 8;

/// /system, where the libraries are; None if init gave none.
struct System {
    packages: Option<Files>,
    /// Libraries read and checked against their signed hash, by it: a
    /// new program linked with libc.so neither reads it again (1.1 MB
    /// through the file protocol) nor hashes it again (3.2 ms on the
    /// host). Oldest out first past LIBRARY_BYTES. Each in a sealed
    /// object, which images share (Kept).
    checked: Vec<Rc<Kept>>,
    /// Whether a library read now may be kept in `checked`: not while
    /// memory runs low (set before each request). The one read is still
    /// sealed and shared by the image made of it - its pages are then
    /// the image's alone, not a copy - only not kept after.
    keep: bool,
}

impl System {
    /// What /system says library `name`'s SHA-256 is: the hash its
    /// package was signed with (packagefs's "taaj:sha256"). None if it
    /// does not say - and then no image of it is kept: knowing the hash
    /// otherwise means reading and hashing the library at every start,
    /// which costs more than linking it again (the journal's numbers).
    fn signed_hash(&self, name: &str) -> Option<Hash> {
        let (_, value) = self.packages.as_ref()?.read_attribute(&alloc::format!("lib/{name}"), SIGNED_HASH).ok()?;
        value.try_into().ok()
    }

    /// Library `name`, from /system/lib: if its package says its hash,
    /// checked against it - or taken from those checked before.
    fn read_library(&mut self, name: &str) -> Result<Library, String> {
        // A name, never a path: a library is looked for in /system/lib
        // only, whatever the program says.
        if name.contains('/') || name.is_empty() || name.starts_with('.') {
            return Err(alloc::format!("it names a library by a path ({name}): only names in /system/lib are linked"));
        }
        let signed = self.signed_hash(name);
        if let Some(hash) = signed {
            if let Some(kept) = self.checked.iter().find(|kept| kept.hash == hash) {
                return Ok(Library { name: String::from(name), bytes: Vec::new(), kept: Some(Rc::clone(kept)), signed });
            }
        }
        let packages = self.packages.as_ref().ok_or("imaged has no /system to find its libraries in")?;
        // A big library (j29-paged-2): paged, if packages will. Its bytes
        // are not hashed here - that would read them all: packages reads
        // a held file only from its package as it checked it, signature
        // and every file's hash (fileserver's packages::Holds).
        if let Some(hash) = signed {
            if let Some(kept) = paged_library(packages, name, &alloc::format!("lib/{name}"), hash) {
                let kept = Rc::new(kept);
                // Not counted against LIBRARY_BYTES, so put out otherwise:
                // a paged library of another hash is of an older version
                // (its images go when next asked for, cache.rs), and at
                // most PAGED_KEPT are kept.
                self.checked.retain(|other| !(other.paged && other.name == name));
                let mut extra = (self.checked.iter().filter(|other| other.paged).count() + 1).saturating_sub(PAGED_KEPT);
                self.checked.retain(|other| {
                    let out = extra > 0 && other.paged;
                    extra -= usize::from(out);
                    !out
                });
                if self.keep {
                    self.checked.push(Rc::clone(&kept));
                }
                return Ok(Library { name: String::from(name), bytes: Vec::new(), kept: Some(kept), signed });
            }
        }
        let mut bytes = Vec::new();
        if packages.read(&alloc::format!("lib/{name}"), |piece| bytes.extend_from_slice(piece)).is_err() {
            return Err(alloc::format!("its library {name} is not in /system/lib"));
        }
        if let Some(hash) = signed {
            // The bytes read must be those signed: a package changed on
            // the disk since packagefs checked it is not linked.
            if sha256(&[&bytes]) != hash {
                return Err(alloc::format!("its library {name} is not what its package was signed with"));
            }
            if bytes.len() <= LIBRARY_BYTES {
                // Put out, its mapping stays while a Library of this
                // request still holds it (Rc).
                while self.checked.iter().map(|kept| kept.counted()).sum::<usize>() + bytes.len() > LIBRARY_BYTES {
                    self.checked.remove(0);
                }
                if let Some((object, at)) = sealed_and_mapped(&bytes) {
                    let kept = Rc::new(Kept { hash, object, at, length: bytes.len(), paged: false, name: String::from(name) });
                    if self.keep {
                        self.checked.push(Rc::clone(&kept));
                    }
                    return Ok(Library { name: String::from(name), bytes: Vec::new(), kept: Some(kept), signed });
                }
            }
        }
        Ok(Library { name: String::from(name), bytes, kept: None, signed })
    }

    /// Library `name` and the libraries it needs, and theirs, that the
    /// process does not have (`has`), read from /system/lib: each once,
    /// in the order first named (shlib-8, Load). `unsigned`, if given, is
    /// library `name` itself, handed over (LoadFile, k261-macros-2): then
    /// only what it needs is read.
    fn late_libraries(&mut self, name: &str, mut unsigned: Option<Library>, has: impl Fn(&str) -> bool) -> Result<Vec<Library>, String> {
        let mut found: Vec<Library> = Vec::new();
        let mut wanted = alloc::vec![String::from(name)];
        while let Some(name) = wanted.first().cloned() {
            wanted.remove(0);
            if found.iter().any(|have| have.name == name) || has(&name) {
                continue;
            }
            if found.len() >= link::LIBRARIES_MAX {
                return Err(alloc::format!("more than {} libraries", link::LIBRARIES_MAX));
            }
            let library = match unsigned.take() {
                Some(library) => library,
                None => self.read_library(&name)?,
            };
            wanted.extend(link::needed(&library.name, library.bytes(), false)?);
            found.push(library);
        }
        Ok(found)
    }

    /// Whether /system/lib may have a library `name` (k261-macros-2: an
    /// unsigned one may not take its name): only "not found" says no - a
    /// file service that does not answer is taken as yes. With no
    /// /system, none.
    fn in_lib(&self, name: &str) -> bool {
        let Some(packages) = self.packages.as_ref() else { return false };
        !matches!(packages.stat(&alloc::format!("lib/{name}")), Err(taaj::files::FileError::Refused(taaj::files::Status::NotFound)))
    }

    /// The libraries `bytes` needs, and theirs, read from /system/lib:
    /// each once, in the order they were first named.
    fn libraries(&mut self, path: &str, bytes: &[u8]) -> Result<Vec<Library>, String> {
        let mut found: Vec<Library> = Vec::new();
        let mut wanted = link::needed(path, bytes, true)?;
        while let Some(name) = wanted.first().cloned() {
            wanted.remove(0);
            if found.iter().any(|have| have.name == name) {
                continue;
            }
            if found.len() >= link::LIBRARIES_MAX {
                return Err(alloc::format!("more than {} libraries", link::LIBRARIES_MAX));
            }
            let library = self.read_library(&name)?;
            wanted.extend(link::needed(&library.name, library.bytes(), false)?);
            found.push(library);
        }
        Ok(found)
    }
}

impl State {
    /// Whether the machine's memory runs low now (the kernel's signal,
    /// looked at without waiting) - or did within SHORT_LASTS_NS. The
    /// signal has no hysteresis: the kernel's own reclaim, or a cache
    /// giving back, ends it within a tick, and a big copy asked for just
    /// then would go ahead into a machine at its low line (seen in
    /// loader-safe-test's pressure step: the signal over when the ask
    /// came, a moment after memuser saw it).
    fn short(&self) -> bool {
        let now = taaj::monotonic_ns();
        if self.pressure.is_some_and(|pressure| matches!(taaj::poll(&[pressure]), Ok(Some(_)))) {
            self.low_at.set(now);
            return true;
        }
        let low_at = self.low_at.get();
        low_at != 0 && now.saturating_sub(low_at) < SHORT_LASTS_NS
    }

    /// Whether anything is kept that could be given back.
    fn keeps(&self) -> bool {
        self.images.held().0 > 0 || !self.system.checked.is_empty() || self.zero.is_some()
    }

    /// Memory runs low: every image and library kept let go (K216 step
    /// 7). Each is a cache: made again on demand. What programs started
    /// from them map stays theirs - the kernel holds those pages - so
    /// only what nobody else holds goes back to the machine.
    fn give_back(&mut self) {
        // Woken by the signal: low now, whatever the next look says.
        self.low_at.set(taaj::monotonic_ns());
        let (images, image_bytes) = self.images.held();
        let libraries = self.system.checked.len();
        let library_bytes: usize = self.system.checked.iter().map(|kept| kept.counted()).sum();
        close(&self.images.clear());
        // Each Kept unmaps and closes its object when the last holder
        // lets it go: here, as no request is being served.
        self.system.checked.clear();
        if let Some(zero) = self.zero.take() {
            close(&[zero]);
        }
        println!(
            "[imaged] memory runs low: {images} kept images ({} KiB) and {libraries} libraries ({} KiB) let go, made again when next asked for ({} images let go so far)",
            image_bytes >> 10,
            library_bytes >> 10,
            self.images.dropped
        );
    }

    /// The image of the program in `bytes`: one kept from an earlier
    /// start, if the program and every library it was linked with are
    /// what they were; else linked now, sealed, and kept if every
    /// library's package says its hash. A handle of the asker's own,
    /// and what to say on the log.
    ///
    /// `copy` is imaged's copy of the file (loader-safe-1), let go of as
    /// soon as the link is done - before the image is composed - so that
    /// it and the image's own pages are never all held at once. WORKING
    /// is said through `progress` before the link, which is the long part.
    fn image(&mut self, path: &str, copy: Copied, file: Handle, progress: &mut Progress) -> Result<(Handle, String), String> {
        let started = taaj::monotonic_ns();
        let mut copy = Some(copy);
        let bytes: &[u8] = copy.as_deref().unwrap_or(&[]);
        // Memory running low: nothing made now is kept (K216 step 7) -
        // neither the image nor a library read for it. The image is
        // still made, and composed of the library's pages, as always.
        let keep = !self.short();
        self.system.keep = keep;
        // The program's key: hashed only when there is something kept to
        // look for, or something to keep - never for nothing.
        let key = || sha256(&[link::VERSION.as_bytes(), bytes]);
        // A big program (j29-paged-2): its read-only pages composed from
        // its file, not read here - so not hashed either, and its image
        // neither looked for nor kept. Not now (k261-rest-1): that image
        // is a mixed object, which cannot be mapped, and a library loaded
        // later (dlopen; rustc's proc-macros) is linked against the
        // running program's images (`images_of`): a mixed one is read
        // whole into imaged's memory - for rustc 135 MB, read through
        // the pager again at every proc-macro. So a big program is read
        // and composed whole, as before j29-paged-2, and its image kept;
        // big libraries are still paged (their images read on a late
        // load, `read_image`).
        let program_paged = PAGE_BIG_PROGRAMS && bytes.len() as u64 > PAGED_MIN;
        let mut program = None;
        if self.images.held().0 > 0 && !program_paged {
            let hash = key();
            program = Some(hash);
            let system = &self.system;
            if let Some(&image) = self.images.find(&hash, |name| system.signed_hash(name)) {
                let mine = taaj::duplicate(image, image_rights(image)).map_err(|_| String::from("no handle for the image now"))?;
                let (count, held) = self.images.held();
                return Ok((
                    mine,
                    alloc::format!(
                        "[imaged] /{path} from its kept image, in {} us ({count} kept, {} KiB; {} taken, {} made)",
                        (taaj::monotonic_ns() - started) / 1000,
                        held >> 10,
                        self.images.hits,
                        self.images.misses
                    ),
                ));
            }
            // Not found: any image of this program kept is of a library
            // since upgraded or removed, and can never be taken again -
            // put out now, not left to the least recently used (cache.rs).
            let system = &self.system;
            let stale = self.images.stale(&hash, |name| system.signed_hash(name));
            if !stale.is_empty() {
                println!("[imaged] /{path}: {} kept image(s) of it put out - a library in it was upgraded or removed", stale.len());
            }
            close(&stale);
        }
        let found = self.system.libraries(path, bytes)?;
        let find = |name: &str| found.iter().find(|have| have.name == name).map(|have| have.bytes());
        let paged = |object: Option<&str>| match object {
            None => program_paged,
            Some(name) => found.iter().any(|have| have.name == name && have.paged()),
        };
        let paged_link = program_paged || found.iter().any(Library::paged);
        if progress.say(taaj::monotonic_ns(), true).is_err() {
            return Err(String::from("its asker has gone"));
        }
        let image = link::link_paged(path, bytes, find, plan::float_abi_refusal, paged, taaj::page_size())?;
        // Kept only if every library's package says its hash (and then
        // the bytes linked were checked against it, read_library).
        let signed: Option<Vec<(String, Hash)>> = found.iter().map(|library| library.signed.map(|hash| (library.name.clone(), hash))).collect();
        // The key it is kept by, hashed now if it is to be kept: the copy
        // goes next. Only a paged link keeps it, through the composing:
        // if that cannot be done, the program is linked again whole from
        // it (below); let go of as soon as the composing is done.
        let program = match program {
            Some(hash) => Some(hash),
            None if signed.is_some() && !program_paged && keep => Some(key()),
            None => None,
        };
        if !paged_link {
            copy = None;
        }
        let bytes: &[u8] = copy.as_deref().unwrap_or(&[]);
        // Of the library's pages where they are still its own (spawn-5);
        // a plain sealed copy if that cannot be done.
        let (image, (handle, own_bytes, shared)) = match self.composed(&image, &found, Some(file)) {
            Some(made) => (image, made),
            // Paged, but not composed (j29-paged-2): its bytes have zeroes
            // where the files' pages were to be - linked again whole.
            None if paged_link => {
                let find = |name: &str| found.iter().find(|have| have.name == name).map(|have| have.bytes());
                if progress.say(taaj::monotonic_ns(), true).is_err() {
                    return Err(String::from("its asker has gone"));
                }
                let image = link::link(path, bytes, find, plan::float_abi_refusal)?;
                let made = match self.composed(&image, &found, None) {
                    Some(made) => made,
                    None => (sealed(&image.bytes, |_| {}).ok_or("no memory for the image now")?, image.bytes.len() as u64, String::new()),
                };
                (image, made)
            }
            None => {
                let made = (sealed(&image.bytes, |_| {}).ok_or("no memory for the image now")?, image.bytes.len() as u64, String::new());
                (image, made)
            }
        };
        drop(copy);
        let line = alloc::format!(
            "[imaged] linked /{path} with {} ahead of time: {} bytes, {} relocations for the kernel, in {} us{shared}{}",
            image.libraries.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", "),
            image.bytes.len(),
            image.relocations,
            (taaj::monotonic_ns() - started) / 1000,
            if signed.is_some() && !program_paged { ", kept" } else { "" }
        );
        let Some(signed) = signed.filter(|_| !program_paged) else { return Ok((handle, line)) };
        // Memory runs low: the image is the asker's alone, not kept.
        if !keep {
            return Ok((handle, alloc::format!("{line} (not kept: memory runs low)")));
        }
        // The asker gets a handle of its own; without one, the image
        // goes to it and is not kept.
        let Ok(mine) = taaj::duplicate(handle, image_rights(handle)) else {
            return Ok((handle, line));
        };
        let Some(program) = program else { return Ok((mine, line)) };
        // Counted by its own pages: the library's are held once, however
        // many images share them.
        close(&self.images.insert(program, signed, own_bytes, handle));
        Ok((mine, line))
    }

    /// `image` as a sealed object composed of its own pages, the kept
    /// libraries' pages that are the same, and zeroes (share.rs,
    /// MEMORY_COMPOSE): the handle, the bytes of its own, and what to
    /// add to the log line. None if it could not be made - the caller
    /// then seals a copy of it all, as before.
    ///
    /// The pages the linker left out (j29-paged-2, `from_files`) are
    /// their files' - the program's `program`, a paged library's object -
    /// and a paged library's pages are never compared (that would read
    /// them).
    fn composed(&mut self, image: &link::Image, found: &[Library], program: Option<Handle>) -> Option<(Handle, u64, String)> {
        let page = taaj::page_size();
        // The image's libraries, in its order, with the bytes of those
        // kept in a sealed object.
        let kept: Vec<Option<&Kept>> = image
            .libraries
            .iter()
            .map(|(name, _)| found.iter().find(|have| have.name == *name).and_then(|have| have.kept.as_deref()))
            .collect();
        let files: Vec<Option<&[u8]>> = kept.iter().map(|k| k.filter(|k| !k.paged).map(Kept::bytes)).collect();
        let mut pages = share::pages(&image.bytes, &image.from_libraries, &files, page);
        share::mark_files(&mut pages, &image.from_files, page);
        let zero_pages = (ZERO_BYTES / page).max(1);
        let (runs, own) = share::runs(&pages, zero_pages);
        let from_libraries = pages.iter().filter(|p| matches!(p, share::Page::Library { .. })).count();
        let from_files = pages.iter().filter(|p| matches!(p, share::Page::File { .. })).count();
        if from_libraries + from_files == 0 || runs.len() > 1024 {
            return None;
        }
        if runs.iter().any(|run| run.0 == share::Source::Zero) && self.zero.is_none() {
            self.zero = Some(sealed(&alloc::vec![0u8; (zero_pages * page) as usize], |_| {})?);
        }
        // Its own pages, in the order they come, in an object of their own:
        // written straight into it, never gathered in a copy first
        // (loader-safe-1's review: for rustc that copy was 130 MB more).
        let fill = |mine: &mut [u8]| {
            let mut to = 0usize;
            for (n, p) in pages.iter().enumerate() {
                if *p == share::Page::Own {
                    let start = n * page as usize;
                    let end = (start + page as usize).min(image.bytes.len());
                    mine[to..to + (end - start)].copy_from_slice(&image.bytes[start..end]);
                    to += page as usize;
                }
            }
        };
        let own_object = if own > 0 { Some(sealed_filled((own * page) as usize, fill)?) } else { None };
        let pieces: Option<Vec<(Handle, u64, u64)>> = runs
            .iter()
            .map(|&(source, first, count)| {
                let object = match source {
                    share::Source::Own => own_object?,
                    share::Source::Zero => self.zero?,
                    share::Source::Library(n) => kept.get(n).copied().flatten()?.object,
                    share::Source::File(0) => program?,
                    share::Source::File(n) => kept.get(n - 1).copied().flatten().filter(|k| k.paged)?.object,
                };
                Some((object, first, count))
            })
            .collect();
        let composed = pieces.ok_or(abi::Error::InvalidArgument).and_then(|pieces| taaj::memory_compose(&pieces));
        // The composed object holds its own pages: this handle is not
        // needed any more.
        if let Some(own_object) = own_object {
            close(&[own_object]);
        }
        // Memory runs low: the zeroes are not kept either (K216 step 7) -
        // kept, they would wake imaged at once to give them back.
        if !self.system.keep {
            if let Some(zero) = self.zero.take() {
                close(&[zero]);
            }
        }
        let handle = composed.ok()?;
        let mut line = alloc::format!(", {from_libraries} of {} pages the libraries' own, {own} its own", pages.len());
        if from_files > 0 {
            line.push_str(&alloc::format!(", {from_files} paged from their files"));
            // A mixed object (k261-rest-1): marked as imaged's, so that
            // MEMORY_READ reads it when a library is loaded into its
            // program later - and reads no mixed object anyone else made.
            // Unmarked (no linker handle), such a load is refused. Never
            // marked with pages of the program's own file, which the asker
            // handed in (`share::markable`): MEMORY_READ would wait on
            // whatever pager that file has.
            if !share::markable(&runs) {
                line.push_str(", not marked: pages of the program's own file (no library can be loaded into it later)");
            } else if !self.linker.is_some_and(|linker| taaj::memory_mark_linked(linker, handle).is_ok()) {
                line.push_str(", not marked (no library can be loaded into it later)");
            }
        }
        Some((handle, own * page, line))
    }
}

fn prepare(request: &Prepare, file: Handle, to: Handle, counts: &mut [u64; 3], state: &mut State) {
    // Prepare is the same in versions 1, 2, 3, 4 and 5 - 5's asker takes
    // WORKING answers (loader-safe-1).
    if !(1..=VERSION).contains(&request.version) || request.flags != 0 {
        answer(to, plan::NOT_NOW, plan::UNKNOWN_VERSION, None);
        return;
    }
    // Copied into imaged's own memory, never mapped (loader-safe-1): a
    // touch of a mapping of a file service's paged object waits for as
    // long as its disk does - a disk that stopped answering held every
    // program start behind it - and a page its service cannot read (a
    // bad block, a crafted disk) ends whoever touches it (K294). Each
    // piece of the copy waits at most `plan::copy_deadline` - a stall,
    // not the whole copy: a slow disk that keeps going is waited for,
    // the asker told WORKING meanwhile - and a page that cannot be had
    // is an error of the copy, not imaged's end. Only a pager that is a
    // file service's is read (MEMORY_READ's deadline, like
    // TRUSTED_PAGER, clean-pager-1): anything else a pager gives - a
    // swap object, say, the asker its pager - is WrongType at once,
    // before any page is asked for. What is parsed and linked is the
    // copy, which nobody else can write.
    //
    // Only if it is sealed (clean-pager-1's review), asked before the
    // copy: the copy is then the file as it stays, which a big program's
    // pages composed from the file itself (j29-paged-2) agree with.
    // Every starter hands it READ | TRANSFER, sealed (taaj::images);
    // MEMORY_SEAL is the kernel's one way to ask - Ok through any handle
    // for an object already sealed, AccessDenied without WRITE for one
    // that is not. (A handle with WRITE seals the asker's own object, if
    // nothing maps it writable - sealed then, as Prepare needs.) An
    // object paged by a program is said as that, sealed or not.
    //
    // Its headers first (loader-safe-1's review): a file that is not a
    // dynamic program imaged would link is answered from them, never
    // read whole; and while memory runs low a big one is not read at
    // all (NOT_NOW) - a copy of rustc is 135 MB.
    let started = taaj::monotonic_ns();
    let mut progress = Progress::new(to, request.version, started);
    let path = request.path;
    let bytes = match program_copy(file, &mut progress, state.short()) {
        Ok(Early::Copy(bytes)) => bytes,
        Ok(Early::Plan(Plan::NotDynamic)) => {
            counts[0] += 1;
            answer(to, plan::NOT_DYNAMIC, "", None);
            return;
        }
        Ok(Early::Plan(Plan::Refused(why))) => {
            counts[2] += 1;
            refuse(&mut state.refusals, to, &alloc::format!("/{path}"), why);
            return;
        }
        Ok(Early::Plan(_)) | Err(Copy::AskerGone) => return,
        Err(Copy::NoMemory) => {
            answer(to, plan::NOT_NOW, "no memory to read the program's file now", None);
            return;
        }
        Err(Copy::Short) => {
            answer(to, plan::NOT_NOW, "memory runs low: a big program's file is not read now", None);
            return;
        }
        Err(why) => {
            let why = why.prepare_reason();
            // Answered every time; said at most once a second - an asker
            // may send these as fast as it likes.
            counts[2] += 1;
            answer(to, plan::REFUSED, why, None);
            if let Some(unsaid) = state.forged.say(taaj::monotonic_ns()) {
                let more = if unsaid > 0 { alloc::format!(" ({unsaid} more such refusals not said in the second before)") } else { String::new() };
                println!("[imaged] refused /{path}: {why} (in {} ms){more}", (taaj::monotonic_ns() - started) / 1_000_000);
            }
            return;
        }
    };
    match plan::plan(&bytes) {
        Plan::NotDynamic => {
            counts[0] += 1;
            answer(to, plan::NOT_DYNAMIC, "", None);
        }
        Plan::Image { interp_at } => match trivial_image(&bytes, interp_at) {
            Some(image) => {
                counts[1] += 1;
                println!("[imaged] prepared /{path}: its interpreter is not needed; started without it ({} so far)", counts[1]);
                answer(to, plan::IMAGE, "", Some(image));
            }
            None => answer(to, plan::NOT_NOW, "no memory for the image now", None),
        },
        // Room for its image asked of the kernel first, as a big copy's
        // was (`Copied`): the link takes it page by page as it writes,
        // and a machine out of memory ends a program that waits for one
        // (loader-safe-1's review: imaged, and fs, linking rustc on 512
        // MiB) - refused now instead, NOT_NOW.
        Plan::Link if !room_for_image(bytes.len()) => answer(to, plan::NOT_NOW, "no memory to link it now", None),
        Plan::Link => match state.image(path, bytes, file, &mut progress) {
            Ok((handle, line)) => {
                counts[1] += 1;
                println!("{line}");
                answer(to, plan::IMAGE, "", Some(handle));
            }
            Err(why) => {
                counts[2] += 1;
                refuse(&mut state.refusals, to, &alloc::format!("/{path}"), &why);
            }
        },
        Plan::Refused(why) => {
            counts[2] += 1;
            refuse(&mut state.refusals, to, &alloc::format!("/{path}"), why);
        }
    }
}

/// What Prepare's file gave before any work on it: its copy, whole, or
/// already the answer, from its headers.
enum Early {
    Copy(Copied),
    Plan(Plan),
}

/// The file a Prepare handed over (`file`), checked sealed, then its
/// headers read (`plan::digest`): a file that is no dynamic program
/// imaged would link is answered from them (`Early::Plan`, NotDynamic
/// or Refused); else - unless memory runs low (`short`) and it is big -
/// copied whole.
fn program_copy(file: Handle, progress: &mut Progress, short: bool) -> Result<Early, Copy> {
    let size = taaj::memory_size(file).map_err(|_| Copy::Unreadable)?;
    if size == 0 || size > abi::PROGRAM_IMAGE_MAX {
        return Err(Copy::TooBig);
    }
    if taaj::memory_seal(file).is_err() {
        let mut first = [0u8; 1];
        let now = taaj::monotonic_ns();
        return Err(match taaj::memory_read_until(file, 0, &mut first, plan::copy_deadline(now)) {
            Err(taaj::Error::WrongType) => Copy::PagedByAProgram,
            _ => Copy::Unsealed,
        });
    }
    if size > plan::HEAD_BYTES {
        let head = copy_vec(file, plan::HEAD_BYTES, plan::HEAD_BYTES, progress)?;
        let digest = plan::digest(&head, size, |offset, out| read_into(file, offset, out, progress))?;
        if let Some(early) = digest.map(|digest| plan::plan(&digest)).filter(|early| matches!(early, Plan::NotDynamic | Plan::Refused(_))) {
            return Ok(Early::Plan(early));
        }
        if short && size > SHORT_MOST {
            return Err(Copy::Short);
        }
        // The rest after the head, which is not read again.
        let mut bytes = Copied::new(usize::try_from(size).map_err(|_| Copy::TooBig)?)?;
        let from = head.len();
        bytes[..from].copy_from_slice(&head);
        drop(head);
        read_into(file, from as u64, &mut bytes[from..], progress)?;
        return Ok(Early::Copy(bytes));
    }
    copy_of(file, size, abi::PROGRAM_IMAGE_MAX, progress).map(Early::Copy)
}

/// Whether memory for the image of a program of `length` bytes can be
/// had now: for a big one (past SHORT_MOST), a memory object that size
/// made - its pages had at once, or OutOfMemory - and let go of; a small
/// one is not asked. A guess, not a reservation: the pages go back at
/// once, and another program may take them before the link does - the
/// link can still meet a machine out of memory. It catches the common
/// case (a machine that has nowhere near the room), not a race.
fn room_for_image(length: usize) -> bool {
    if length as u64 <= SHORT_MOST {
        return true;
    }
    match taaj::memory_create(length as u64) {
        Ok(room) => {
            close(&[room]);
            true
        }
        Err(_) => false,
    }
}

/// How long `short` goes on saying so after the signal was last seen.
const SHORT_LASTS_NS: u64 = 2_000_000_000;

/// While memory runs low, no program file bigger than this is copied
/// (loader-safe-1's review): its copy, and its image, would take what the
/// machine is short of. A small one still is - the shell's tools.
const SHORT_MOST: u64 = 4 << 20;

/// Why a copy of an object an asker handed over was not made.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Copy {
    /// Its size could not be had, or past what imaged takes.
    TooBig,
    /// No memory for the copy now.
    NoMemory,
    /// Memory runs low, and it is big: not read now.
    Short,
    /// Some page of it comes from a pager that is no file service's
    /// (WrongType): the asker's own, perhaps - never waited on.
    PagedByAProgram,
    /// Its pager did not bring a page in time (TimedOut): its disk has
    /// stopped answering, or crawls.
    TimedOut,
    /// Its pager cannot give a page (BadAddress: a bad block, a crafted
    /// disk, K294; or the pager gone and none came).
    Lost,
    /// Not sealed (Prepare's file only).
    Unsealed,
    /// Its copy went on past COPY_MOST_NS (loader-safe-1's second
    /// review): one asker at a time, and the others wait.
    TooLong,
    /// Its copy crawled: under COPY_PACE_BYTES between two WORKINGs,
    /// after COPY_PACE_AFTER_NS.
    TooSlow,
    /// The asker has gone (its end of the answer's channel closed, seen
    /// when WORKING was sent): nobody to answer.
    AskerGone,
    /// Anything else: not memory, no READ, a device's.
    Unreadable,
}

impl Copy {
    /// What Prepare answers for it.
    fn prepare_reason(self) -> &'static str {
        match self {
            Copy::PagedByAProgram => "the program's file is paged by a program, not a file service",
            Copy::Unsealed => "the program's file is not sealed: it could change while imaged reads it",
            Copy::TimedOut => "the program's file did not come from its disk in time: the disk stopped answering",
            Copy::TooLong => "the program's file took more than a minute to read from its disk: imaged serves one start at a time, and others wait",
            Copy::TooSlow => "the program's file came from its disk at under 0.5 MiB a second: too slow to read while other starts wait",
            Copy::Lost => "a page of the program's file could not be read from its disk (a bad block, or a damaged disk)",
            Copy::TooBig => "the program's file is empty, or bigger than a program may be",
            Copy::NoMemory | Copy::Short | Copy::AskerGone | Copy::Unreadable => "the program's file could not be read",
        }
    }
}

/// WORKING for one request (loader-safe-1, `plan::WORKING`): said on its
/// answer's channel `to` as the work gets on - only if the asker's
/// version takes it, at most every WORKING_EVERY_NS (`plan::
/// working_due`).
struct Progress {
    to: Handle,
    takes: bool,
    /// When the request was taken.
    started: u64,
    /// When WORKING was last due (said, if the asker takes it).
    said: u64,
    /// Bytes copied since then.
    since_said: u64,
}

impl Progress {
    fn new(to: Handle, version: u16, started: u64) -> Progress {
        Progress { to, takes: version >= plan::WORKING_VERSION, started, said: started, since_said: 0 }
    }

    /// Before the next piece of a copy, at `now`: ended (TooLong,
    /// TooSlow) if it has gone on too long or crawls (`plan::copy_over`,
    /// loader-safe-1's second review); else WORKING if due.
    fn copying(&mut self, now: u64) -> Result<(), Copy> {
        let due = plan::working_due(self.said, now, false);
        match plan::copy_over(self.started, now, self.since_said, due) {
            Some(plan::Slow::TooLong) => Err(Copy::TooLong),
            Some(plan::Slow::TooSlow) => Err(Copy::TooSlow),
            None => self.say(now, false),
        }
    }

    /// `n` more bytes copied.
    fn copied(&mut self, n: usize) {
        self.since_said = self.since_said.saturating_add(n as u64);
    }

    /// WORKING now, if it is due at `now` (`before_long`: a link is
    /// next, which says nothing until it is done). Err(AskerGone) if
    /// the asker's end of the channel is closed - the work is for
    /// nobody; a full channel is not an error (the asker has WORKINGs
    /// enough to read).
    fn say(&mut self, now: u64, before_long: bool) -> Result<(), Copy> {
        if !plan::working_due(self.said, now, before_long) {
            return Ok(());
        }
        // Due: the pace counted afresh from here, said or not.
        self.said = now;
        self.since_said = 0;
        if !self.takes {
            return Ok(());
        }
        let mut out = [0u8; 8];
        let Some(length) = (Prepared { status: plan::WORKING, reason: "" }).encode(&mut out) else { return Ok(()) };
        match taaj::send(self.to, &out[..length], &[]) {
            Err(taaj::Error::PeerClosed) => Err(Copy::AskerGone),
            _ => Ok(()),
        }
    }
}

/// `size` bytes of `object`, handed over by an asker, copied into a
/// memory object of imaged's own (`Copied`, `read_into`): never mapped,
/// so neither a disk that stopped answering nor a page that cannot be
/// had reaches imaged as a fault - each is an error here. Plain memory,
/// a file service's paged object (or an alias of one); nothing else. At
/// most `most` bytes, and never an empty file.
fn copy_of(object: Handle, size: u64, most: u64, progress: &mut Progress) -> Result<Copied, Copy> {
    if size == 0 || size > most {
        return Err(Copy::TooBig);
    }
    let mut bytes = Copied::new(usize::try_from(size).map_err(|_| Copy::TooBig)?)?;
    read_into(object, 0, &mut bytes, progress)?;
    Ok(bytes)
}

/// `copy_of` into imaged's heap: for what is small (a head) or kept as
/// bytes (an unsigned library, a `Library`'s).
fn copy_vec(object: Handle, size: u64, most: u64, progress: &mut Progress) -> Result<Vec<u8>, Copy> {
    if size == 0 || size > most {
        return Err(Copy::TooBig);
    }
    let length = usize::try_from(size).map_err(|_| Copy::TooBig)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(length).map_err(|_| Copy::NoMemory)?;
    bytes.resize(length, 0);
    read_into(object, 0, &mut bytes, progress)?;
    Ok(bytes)
}

/// A copy imaged made of what an asker handed over, in a memory object
/// of imaged's own (loader-safe-1's review): its pages are had when it
/// is made - none to be had, and the copy is refused (NOT_NOW) - never
/// one by one as they are first written, which a machine out of memory
/// answers by ending the program (imaged, and fs with it, linking rustc
/// on a 512 MiB machine). Read and written where it is mapped; unmapped
/// and let go of when dropped.
struct Copied {
    object: Handle,
    at: *mut u8,
    length: usize,
}

impl Copied {
    fn new(length: usize) -> Result<Copied, Copy> {
        let object = taaj::memory_create(length.max(1) as u64).map_err(|_| Copy::NoMemory)?;
        match taaj::memory_map(object, true) {
            Ok(at) => Ok(Copied { object, at, length }),
            Err(_) => {
                close(&[object]);
                Err(Copy::NoMemory)
            }
        }
    }
}

impl core::ops::Deref for Copied {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        // SAFETY: a writable mapping of at least `length` bytes of an
        // object only this holds, unmapped only when this is dropped.
        unsafe { core::slice::from_raw_parts(self.at, self.length) }
    }
}

impl core::ops::DerefMut for Copied {
    fn deref_mut(&mut self) -> &mut [u8] {
        // SAFETY: as `deref`; `&mut self` makes this the only view.
        unsafe { core::slice::from_raw_parts_mut(self.at, self.length) }
    }
}

impl Drop for Copied {
    fn drop(&mut self) {
        let _ = taaj::memory_unmap(self.at);
        close(&[self.object]);
    }
}

/// `out.len()` bytes of `object` from `offset`, by MEMORY_READ with a
/// deadline (loader-safe-1), MEMORY_COPY_MAX at a time, each piece's
/// deadline `plan::copy_deadline` from when it is asked: a stall ends
/// the copy (TimedOut), a disk that keeps going does not; WORKING said
/// meanwhile (`progress`). On an error, what was read before it is in
/// `out` and the rest is not: the caller throws it all away.
fn read_into(object: Handle, offset: u64, out: &mut [u8], progress: &mut Progress) -> Result<(), Copy> {
    let mut at = 0usize;
    while at < out.len() {
        let n = (out.len() - at).min(abi::MEMORY_COPY_MAX as usize);
        let now = taaj::monotonic_ns();
        progress.copying(now)?;
        taaj::memory_read_until(object, offset + at as u64, &mut out[at..at + n], plan::copy_deadline(now)).map_err(|error| match error {
            taaj::Error::WrongType => Copy::PagedByAProgram,
            taaj::Error::TimedOut => Copy::TimedOut,
            taaj::Error::BadAddress => Copy::Lost,
            taaj::Error::OutOfMemory => Copy::NoMemory,
            _ => Copy::Unreadable,
        })?;
        progress.copied(n);
        at += n;
    }
    Ok(())
}

/// The most images a process has (the kernel's limit).
const IMAGES_MAX: usize = abi::image::IMAGES_MAX;

/// Answers REFUSED, with `why` cut to the protocol's 256 bytes, and says
/// so on the log - a few lines a second at most (`quiet`, loader-safe-1:
/// any asker can be refused as fast as it asks).
fn refuse(quiet: &mut plan::Quiet, to: Handle, what: &str, why: &str) {
    if let Some(unsaid) = quiet.say(taaj::monotonic_ns()) {
        let more = if unsaid > 0 { alloc::format!(" ({unsaid} more refusals not said in the second before)") } else { String::new() };
        println!("[imaged] refused {what}: {why}{more}");
    }
    let mut cut = why.len().min(REASON_MAX);
    while !why.is_char_boundary(cut) {
        cut -= 1;
    }
    answer(to, plan::REFUSED, &why[..cut], None);
}

/// A process's image for Load: mapped read-only, or - an image composed
/// of a big library's file pages (a mixed object, j29-paged-2), which
/// cannot be mapped - read into imaged's memory (`copy`, k261-rest-1).
/// Unmapped and closed when dropped.
struct Mapped {
    handle: Handle,
    at: *const u8,
    length: usize,
    copy: Option<Copied>,
    index: u8,
    global: bool,
}

impl Mapped {
    fn bytes(&self) -> &[u8] {
        if let Some(copy) = &self.copy {
            return copy;
        }
        // SAFETY: a read-only mapping of `length` bytes, unmapped only
        // when this is dropped.
        unsafe { core::slice::from_raw_parts(self.at, self.length) }
    }
}

impl Drop for Mapped {
    fn drop(&mut self) {
        if self.copy.is_none() {
            let _ = taaj::memory_unmap(self.at as *mut u8);
        }
        close(&[self.handle]);
    }
}

/// The most imaged reads into its memory for one Load (k261-rest-1):
/// images that cannot be mapped, all of them together - the program and
/// the libraries it was linked with, a big library's file pages among
/// them. One budget for the Load, not one an image: a Load carries up
/// to IMAGES_MAX images.
const READ_LOAD_MAX: u64 = 256 << 20;

/// An image that cannot be mapped (RESIDENT refused it), read whole, or
/// why not. Only a mixed object imaged composed and marked (its file
/// pages a signed library's, from packages), or a file service's paged
/// object, can be read (MEMORY_READ with a deadline: AccessDenied for a
/// mixed object anyone else made, WrongType for any other paged object):
/// never a pager the asker runs, and a stall of its disk never waited
/// on past `plan::copy_deadline` (loader-safe-1) - a page that cannot be
/// had is an error here, not imaged's end. At most `budget` bytes, taken
/// from it; then one byte is read - READ, and whose the object is,
/// checked - before anything is allocated.
fn read_image(handle: Handle, size: u64, budget: &mut u64, progress: &mut Progress) -> Result<Copied, &'static str> {
    if size == 0 || size > *budget {
        return Err("images bigger in all than imaged reads for one load, or memory short now");
    }
    let mut first = [0u8; 1];
    match taaj::memory_read_until(handle, 0, &mut first, plan::copy_deadline(taaj::monotonic_ns())) {
        Ok(()) => {}
        Err(taaj::Error::AccessDenied) | Err(taaj::Error::WrongType) => {
            return Err("an image imaged did not make, or one another program pages");
        }
        Err(taaj::Error::TimedOut) => return Err("an image whose pages did not come from their disk in time"),
        Err(taaj::Error::BadAddress) => return Err("an image a page of which could not be read from its disk (a bad block, or a damaged disk)"),
        Err(_) => return Err("an image that could not be read"),
    }
    *budget -= size;
    copy_of(handle, size, size, progress).map_err(|why| match why {
        Copy::NoMemory => "no memory to read an image now",
        Copy::TimedOut => "an image whose pages did not come from their disk in time",
        Copy::TooLong | Copy::TooSlow => "an image too slow to read from its disk (more than a minute, or under 0.5 MiB a second)",
        Copy::Lost => "an image a page of which could not be read from its disk (a bad block, or a damaged disk)",
        Copy::AskerGone => "its asker has gone",
        _ => "an image that could not be read",
    })
}

/// The asker's images, as Load said they come: `count` Image messages
/// already waiting on `images` (they were sent before the request, so
/// none is waited for). Each mapped read-only, only if no page of it
/// comes from a pager (RESIDENT, k261-rest-1: no touch waits on a
/// program the asker runs, nor on a disk) and it is sealed (loader-
/// safe-1) - or else, one imaged composed of a library's file pages,
/// read (`read_image`), WORKING said meanwhile (`progress`), unless
/// memory is `short`; their numbers distinct.
fn images_of(images: Handle, count: usize, short: bool, progress: &mut Progress) -> Result<Vec<Mapped>, &'static str> {
    let mut mapped: Vec<Mapped> = Vec::new();
    let mut budget = if short { 0 } else { READ_LOAD_MAX };
    let mut message = [0u8; 16];
    for _ in 0..count {
        let mut given = [0 as Handle; HANDLES_MAX];
        let (n, handles) = taaj::receive_until(images, &mut message, &mut given, taaj::ticks()).map_err(|_| "fewer images than it said")?;
        let image = match Request::decode(&message[..n]) {
            Some(Request::Image(image)) if handles == Image::HANDLES => image,
            _ => {
                close(&given[..handles]);
                return Err("something other than its images on its images' channel");
            }
        };
        let handle = given[0];
        let Ok(size) = taaj::memory_size(handle) else {
            close(&[handle]);
            return Err("an image that could not be read");
        };
        let (at, copy) = match taaj::memory_map_resident(handle) {
            // Only if sealed (loader-safe-1), as Prepare's file: plain
            // memory the asker can still write would change while it is
            // read - a race, and undefined behaviour of a `&[u8]`. Every
            // image a process has is sealed (PROCESS_IMAGE).
            Ok(at) if taaj::memory_seal(handle).is_ok() => (at, None),
            Ok(at) => {
                let _ = taaj::memory_unmap(at as *mut u8);
                close(&[handle]);
                return Err("an image that is not sealed: it could change while imaged reads it");
            }
            Err(_) => match read_image(handle, size, &mut budget, progress) {
                Ok(copy) => (core::ptr::null(), Some(copy)),
                Err(why) => {
                    close(&[handle]);
                    return Err(why);
                }
            },
        };
        let entry = Mapped { handle, at, length: size as usize, copy, index: image.index, global: image.global != 0 };
        if usize::from(image.index) >= IMAGES_MAX || mapped.iter().any(|m| m.index == image.index) {
            return Err("images numbered wrongly");
        }
        mapped.push(entry);
    }
    Ok(mapped)
}

/// The asker's thread-local reserve (shlib-9, a Load of version 3): one
/// Reserve, after its images on the same channel. A range from the
/// thread pointer that makes sense (low below high, at most 64 KiB), or
/// why not.
fn reserve_of(images: Handle) -> Result<(i64, i64), &'static str> {
    let mut message = [0u8; 32];
    let mut given = [0 as Handle; HANDLES_MAX];
    let (n, handles) = taaj::receive_until(images, &mut message, &mut given, taaj::ticks()).map_err(|_| "no thread-local reserve after its images")?;
    match Request::decode(&message[..n]) {
        Some(Request::Reserve(Reserve { low, high })) if handles == Reserve::HANDLES && low <= high && high - low <= 1 << 16 => Ok((low, high)),
        _ => {
            close(&given[..handles]);
            Err("a thread-local reserve that makes no sense")
        }
    }
}

/// An unsigned library handed over (LoadFile, k261-macros-2), copied:
/// the asker keeps a handle to the object and could change it while
/// imaged reads it. As Prepare's program file (loader-safe-1): by
/// MEMORY_READ with a deadline (`read_into`), never mapped - no pager
/// but a file service's, no stall of its disk waited on past the
/// deadline, and a page that cannot be had an error, not imaged's end.
/// Or why not.
fn unsigned_bytes(library: Handle, progress: &mut Progress) -> Result<Vec<u8>, &'static str> {
    let size = taaj::memory_size(library).map_err(|_| "a library file that could not be read")?;
    copy_vec(library, size, plan::UNSIGNED_MAX, progress).map_err(|why| match why {
        Copy::TooBig => "an unsigned library empty, or bigger than imaged takes (128 MiB)",
        Copy::PagedByAProgram => "a library file paged by a program, not a file service",
        Copy::TimedOut => "a library file that did not come from its disk in time: the disk stopped answering",
        Copy::TooLong | Copy::TooSlow => "a library file too slow to read from its disk (more than a minute, or under 0.5 MiB a second)",
        Copy::Lost => "a library file a page of which could not be read from its disk (a bad block, or a damaged disk)",
        Copy::NoMemory | Copy::Short => "no memory to read the library file now",
        Copy::AskerGone => "its asker has gone",
        Copy::Unsealed | Copy::Unreadable => "a library file that could not be read",
    })
}

/// Load (shlib-8): the library `request.name` linked for the asker,
/// against its images, sealed and marked - or why not.
fn load(request: &Load, to: Handle, images: Handle, state: &mut State) {
    // Version 5 (loader-safe-1) is 3's, its asker taking WORKING.
    if !matches!(request.version, 2 | 3 | plan::WORKING_VERSION) || request.flags & !1 != 0 {
        answer(to, plan::NOT_NOW, plan::UNKNOWN_VERSION, None);
        return;
    }
    load_late(request.name, request.version, request.count, to, images, None, state);
}

/// LoadFile (k261-macros-2): the unsigned library in `library`, named
/// `request.name`, linked for the asker as Load links one - asked on
/// "build-code" only (`main` refuses it on "imaged").
fn load_file(request: &LoadFile, to: Handle, images: Handle, library: Handle, state: &mut State) {
    // Version 5 (loader-safe-1) is 4's, its asker taking WORKING.
    if !matches!(request.version, 4 | plan::WORKING_VERSION) || request.flags & !1 != 0 {
        answer(to, plan::NOT_NOW, plan::UNKNOWN_VERSION, None);
        return;
    }
    load_late(request.name, request.version, request.count, to, images, Some(library), state);
}

/// Load and LoadFile's work: library `name` (from /system/lib, or the
/// unsigned file `unsigned`) linked against the asker's `count` images.
fn load_late(name: &str, version: u16, count: u8, to: Handle, images: Handle, unsigned: Option<Handle>, state: &mut State) {
    let what = match unsigned {
        Some(_) => alloc::format!("loading the unsigned {name} later"),
        None => alloc::format!("loading {name} later"),
    };
    let Some(linker) = state.linker else {
        answer(to, plan::NOT_NOW, "imaged has no linker handle: no library can be loaded later", None);
        return;
    };
    let count = usize::from(count);
    if count == 0 || count > IMAGES_MAX {
        return refuse(&mut state.refusals, to, &what, "no images, or more than a process has");
    }
    let started = taaj::monotonic_ns();
    let mut progress = Progress::new(to, version, started);
    let mapped = match images_of(images, count, state.short(), &mut progress) {
        Ok(mapped) => mapped,
        Err(why) => return refuse(&mut state.refusals, to, &what, why),
    };
    // Version 3 (and LoadFile's 4, and 5 for either): room for the
    // library's thread-locals (shlib-9).
    let reserve = match version {
        3..=5 => match reserve_of(images) {
            Ok(reserve) => Some(reserve),
            Err(why) => return refuse(&mut state.refusals, to, &what, why),
        },
        _ => None,
    };
    let held: Result<Vec<link::Held>, String> = mapped.iter().map(|m| link::Held::read(u32::from(m.index), m.global || m.index == 0, m.bytes())).collect();
    let held = match held {
        Ok(held) => link::Images(held),
        Err(why) => return refuse(&mut state.refusals, to, &what, &why),
    };
    state.system.keep = !state.short();
    // An unsigned library (k261-macros-2): copied, and never under a
    // signed library's name or one the process has.
    let unsigned = match unsigned {
        None => None,
        Some(library) => {
            let bytes = match unsigned_bytes(library, &mut progress) {
                Ok(bytes) => bytes,
                Err(why) => return refuse(&mut state.refusals, to, &what, why),
            };
            if let Some(why) = plan::unsigned_refusal(name, bytes.len() as u64, link::Process::has(&held, name), state.system.in_lib(name)) {
                return refuse(&mut state.refusals, to, &what, why);
            }
            Some(Library { name: String::from(name), bytes, kept: None, signed: None })
        }
    };
    let is_unsigned = unsigned.is_some();
    let found = match state.system.late_libraries(name, unsigned, |library| link::Process::has(&held, library)) {
        Ok(found) => found,
        Err(why) => return refuse(&mut state.refusals, to, &what, &why),
    };
    if progress.say(taaj::monotonic_ns(), true).is_err() {
        return;
    }
    let image = match link::link_late(name, &held, reserve, |library| found.iter().find(|have| have.name == library).map(|have| have.bytes()), plan::float_abi_refusal) {
        Ok(image) => image,
        Err(why) => return refuse(&mut state.refusals, to, &what, &why),
    };
    // Sealed, then marked: the mark is only ever on what can no longer
    // change. The asker's handle has no WRITE.
    let Some(sealed_image) = sealed(&image.bytes, |_| {}) else {
        answer(to, plan::NOT_NOW, "no memory for the image now", None);
        return;
    };
    if taaj::memory_mark_linked(linker, sealed_image).is_err() {
        close(&[sealed_image]);
        answer(to, plan::NOT_NOW, "the kernel would not mark the image", None);
        return;
    }
    let theirs = taaj::duplicate(sealed_image, IMAGE_RIGHTS);
    close(&[sealed_image]);
    let Ok(theirs) = theirs else {
        answer(to, plan::NOT_NOW, "no handle for the image now", None);
        return;
    };
    println!(
        "[imaged] linked {}{name} for a running process, against its {count} images, with [{}]: {} bytes, {} relocations ({} into its other images), in {} us",
        if is_unsigned { "the unsigned file " } else { "" },
        image.libraries.iter().skip(1).map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", "),
        image.bytes.len(),
        image.relative + image.foreign,
        image.foreign,
        (taaj::monotonic_ns() - started) / 1000
    );
    answer(to, plan::IMAGE, "", Some(theirs));
}

fn main() -> i64 {
    let Some(requests) = taaj::startup_handle(0) else {
        println!("[imaged] started without its channel");
        return 1;
    };
    // /system, for the libraries: without it, programs that need one are
    // refused, and the rest served as before.
    let packages = taaj::startup_handle(1).and_then(|names| Services::new(names).lookup("packages").ok()).map(Files::new);
    println!(
        "[imaged] ready: static programs start as they are; dynamic ones are linked ahead of time with /system/lib's libraries{} (K216)",
        if packages.is_some() { "" } else { " - but there is no /system: they are refused" }
    );
    // "build-code"'s requests (k261-macros-2): LoadFile, here only.
    let code = taaj::startup_handle(2);
    let linker = taaj::startup_handle(3);
    // Any program may wait on the pressure signal (K86): no grant.
    let pressure = taaj::memory_pressure().ok();
    let mut state = State {
        system: System { packages, checked: Vec::new(), keep: true },
        images: Cache::new(CACHE_IMAGES, CACHE_BYTES),
        zero: None,
        linker,
        pressure,
        low_at: core::cell::Cell::new(0),
        forged: plan::Quiet::new(),
        refusals: plan::Quiet::with_burst(REFUSALS_SAID),
    };
    // Not dynamic, imaged, refused.
    let mut counts = [0u64; 3];
    let mut message = alloc::vec![0u8; MESSAGE_MAX];
    loop {
        // While something is kept, the machine running short of memory
        // wakes imaged as a request does, and it gives back (K216 step
        // 7). With nothing kept it waits for requests alone: the signal
        // stays ready while memory is low, and waiting on it then would
        // wake at once, again and again, with nothing to give.
        // And "build-code"'s channel beside "imaged"'s (k261-macros-2).
        let pressure = state.pressure.filter(|_| state.keeps());
        let waited: Vec<Handle> = [Some(requests), code, pressure].into_iter().flatten().collect();
        let mut from = requests;
        if waited.len() > 1 {
            match taaj::object_wait(&waited) {
                Ok(ready) if Some(waited[ready]) == pressure => {
                    state.give_back();
                    continue;
                }
                Ok(ready) => {
                    from = waited[ready];
                    // A request: memory may have run low meanwhile too,
                    // and a stream of requests must not keep it waiting.
                    if pressure.is_some() && state.short() {
                        state.give_back();
                    }
                }
                Err(_) => return 2,
            }
        }
        let on_code = Some(from) == code;
        let mut handles = [0 as Handle; HANDLES_MAX];
        let Ok((n, count)) = taaj::receive(from, &mut message, &mut handles) else { return 2 };
        let given = &handles[..count];
        match Request::decode(&message[..n]) {
            Some(Request::Version(Version { .. })) if count == Version::HANDLES => {
                let mut out = [0u8; 3];
                out[1..].copy_from_slice(&VERSION.to_le_bytes());
                let _ = taaj::send(given[0], &out, &[]);
            }
            Some(Request::Prepare(request)) if count == Prepare::HANDLES => prepare(&request, given[0], given[1], &mut counts, &mut state),
            Some(Request::Load(request)) if count == Load::HANDLES => load(&request, given[0], given[1], &mut state),
            // An unsigned library (k261-macros-2): only for those given
            // "build-code" - the shell's choice, by the manifest - never
            // on "imaged", which every program that starts programs has.
            Some(Request::LoadFile(request)) if count == LoadFile::HANDLES && on_code => load_file(&request, given[0], given[1], given[2], &mut state),
            Some(Request::LoadFile(request)) if count == LoadFile::HANDLES => refuse(
                &mut state.refusals,
                given[0],
                &alloc::format!("loading the unsigned {} later", request.name),
                "only a program given build-code (its manifest says `uses build-code`) may load a library that is not in /system/lib",
            ),
            // Not a request of this protocol, or not its handles: what
            // came is let go of, and nothing answered.
            _ => {}
        }
        close(given);
    }
}
