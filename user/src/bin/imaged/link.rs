//! Linking ahead of time (K216, shlib-2): a program and the shared
//! libraries it needs, made into one image the kernel starts as it
//! starts a static program.
//!
//! What the kernel's loader takes (kernel64/src/elf.rs) is the target:
//! - a position-independent program (ET_DYN) with only RELATIVE
//!   relocations, which the loader writes itself as it places the
//!   program at random;
//! - or a fixed one (ET_EXEC), with nothing to relocate.
//!
//! So everything a dynamic linker would do at each start is done here,
//! once:
//! - the libraries are found, the program's DT_NEEDED first and then
//!   theirs, breadth first, each once;
//! - each is placed after the last, 64 KiB apart, so that no two share a
//!   page of any size (K205);
//! - every symbol a relocation names is looked up in the ELF order: the
//!   program, then the libraries in the order they were found;
//! - every relocation becomes "the image's address plus this", or, for a
//!   fixed program, the value itself, written into the image.
//!
//! Thread-local storage is one block, as in a static program: every
//! object's part in it (shlib-3), its offsets written as constants. A
//! library loaded later (`link_late`) gets its part in the static reserve
//! libc keeps in every thread (shlib-9), and may name a thread-local of
//! a library loaded before it (k261-macros-1): every object's place from
//! the thread pointer is written in the image's objects' table
//! (`PF_TAAJ_FROM_THREAD`), so a late library's offsets are constants
//! too. No DTV, no lazily allocated blocks: see `PF_TAAJ_FROM_THREAD`.
//!
//! Refused, with the reason, rather than linked wrongly:
//! - copy relocations;
//! - IFUNCs;
//! - text relocations;
//! - REL or RELR tables;
//! - a library's DT_PREINIT_ARRAY (only a program may have one);
//! - a symbol found nowhere;
//! - a library of the other float ABI (`float_check`, the caller's).
//!
//! Pure: no system calls, so it is tested on the host
//! (`make libc-test`), against programs and libraries the host's clang
//! and lld build for TheTaaJ's targets.

extern crate alloc;

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

/// libc's run-time symbol reader (shlib-7): its tests here read a real
/// image with it, as dlsym and dladdr do.
#[cfg(test)]
#[path = "../../../../libc/src/symbols.rs"]
mod symbols;

const ET_EXEC: u16 = 2;
const ET_DYN: u16 = 3;
pub const EM_X86_64: u16 = 62;
pub const EM_AARCH64: u16 = 183;

const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
/// An image's .dynamic: DT_RELA, DT_RELASZ, DT_RELAENT and DT_NULL, 16
/// bytes each, before the relocation table they name.
const DYNAMIC_ENTRIES: u64 = 4 * 16;
const PT_TLS: u32 = 7;
const PT_GNU_STACK: u32 = 0x6474_e551;
const PT_GNU_RELRO: u32 = 0x6474_e552;
#[cfg(test)]
const PT_GNU_EH_FRAME: u32 = 0x6474_e550;
/// TheTaaJ's own headers (shlib-4), in the OS-specific range: where the
/// image's constructors and destructors are, the program's and every
/// library's, in the order they run - for libc's start
/// (libc/c/dynamic_start.c), which runs these instead of the program's
/// own arrays when they are there. Each is an array of addresses, at
/// p_vaddr, p_memsz bytes; the kernel moves p_vaddr with the image.
pub const PT_TAAJ_INIT_ARRAY: u32 = 0x6000_7a01;
pub const PT_TAAJ_FINI_ARRAY: u32 = 0x6000_7a02;
/// The image's objects (shlib-6): the program and each library, with
/// its own program headers as in its file - for libc's dl_iterate_phdr,
/// which reports each, as a dynamic linker does. An unwinder (C++'s
/// exceptions, Rust's backtraces) finds an object's frames through its
/// PT_GNU_EH_FRAME; the image's own headers have none. The table, read-
/// only, needs no relocation:
///
/// - u64: the address this table was linked at (the kernel moves the
///   header's p_vaddr: the difference is how far the image moved);
/// - u64: how many objects; then for each, 32 bytes: its name's and its
///   headers' places (from the table's start), how many headers, and
///   its base (linked; `dlpi_addr` is that, moved);
/// - the names, each ending in 0; the headers, 56 bytes each.
pub const PT_TAAJ_OBJECTS: u32 = 0x6000_7a03;
/// A late image's thread-locals (shlib-9), one header for each library
/// in it that has any: its template at p_vaddr (p_filesz bytes, in the
/// library's own segment, moved by the kernel with the image), its part
/// p_memsz bytes on p_align, and where the part is in every thread's
/// area - from the thread pointer, signed - in p_paddr. libc copies the
/// template there in every thread, before the image's constructors.
pub const PT_TAAJ_LATE_TLS: u32 = 0x6000_7a04;
/// Marks an object's PT_TLS header in an image's objects' table
/// (PT_TAAJ_OBJECTS, k261-macros-1): its p_paddr is where the object's
/// part of thread-local storage is from the thread pointer, signed - the
/// same in every thread. `link` writes it for the start image's objects
/// (their parts of the one block), `link_late` for a late image's (their
/// parts in libc's static reserve); `Held` reads it back, so a library
/// loaded later can reach a thread-local of any library loaded before it
/// with a constant offset, as an initial-exec access does.
///
/// Why static offsets and not a DTV with blocks allocated per thread on
/// first use (glibc's dynamic TLS): every thread-local on TheTaaJ is at a
/// fixed place from the thread pointer already (the start image's block,
/// and since shlib-9 the reserve every thread keeps for late libraries,
/// glibc's "static TLS surplus"). A fixed place serves every access model
/// - initial-exec code (x86_64's TPOFF64, which libraries built
/// `-ftls-model=initial-exec` use) cannot be served by a DTV at all - and
/// needs nothing at run time: no allocation inside `__tls_get_addr`
/// (which may run in a signal handler, where malloc may not), no
/// generation counter checked on every access, no per-thread growth to
/// race with dlopen. Threads made before the dlopen get a late part's
/// template copied in by libc under its threads lock, threads made after
/// copy it themselves (threads.rs, `add_late_parts`). The cost is the
/// reserve's size, 1 KiB a thread: a late library whose part does not fit
/// is refused with the reason, never linked wrongly.
///
/// The flag is one of p_flags' operating-system bits (PF_MASKOS); nothing
/// that reads the table (dl_iterate_phdr's callers, libunwind) looks at a
/// PT_TLS's flags or physical address. An image linked by an imaged
/// before this has no flag: a thread-local in it is refused for a late
/// library, as before, with the reason.
pub const PF_TAAJ_FROM_THREAD: u32 = 0x0010_0000;

/// Marks every PT_TLS among `headers` (an object's own program headers,
/// copied into an objects' table) with its part's place from the thread
/// pointer (`PF_TAAJ_FROM_THREAD`); with None, leaves them as they are.
fn mark_from_thread(headers: &mut [u8], from_thread: Option<u64>) {
    let Some(from_thread) = from_thread else { return };
    for h in headers.chunks_exact_mut(56) {
        if u32::from_le_bytes([h[0], h[1], h[2], h[3]]) == PT_TLS {
            let flags = u32::from_le_bytes([h[4], h[5], h[6], h[7]]) | PF_TAAJ_FROM_THREAD;
            h[4..8].copy_from_slice(&flags.to_le_bytes());
            h[24..32].copy_from_slice(&from_thread.to_le_bytes());
        }
    }
}

/// Where an object's part of thread-local storage is from the thread
/// pointer, as its marked PT_TLS in an objects' table says
/// (`PF_TAAJ_FROM_THREAD`): None with no PT_TLS; Some(None) with one
/// that is not marked (an image linked before k261-macros-1).
fn marked_from_thread(headers: &[u8]) -> Option<Option<u64>> {
    let h = headers.chunks_exact(56).find(|h| u32::from_le_bytes([h[0], h[1], h[2], h[3]]) == PT_TLS)?;
    let flags = u32::from_le_bytes([h[4], h[5], h[6], h[7]]);
    Some((flags & PF_TAAJ_FROM_THREAD != 0).then(|| u64::from_le_bytes(h[24..32].try_into().unwrap_or([0; 8]))))
}

/// `__tls_get_addr`'s module for a late image's thread-locals (shlib-9):
/// the offset is from the thread pointer, not in the start image's block
/// (module 1). libc/src/dynamic.rs.
pub const TLS_MODULE_FROM_THREAD: u64 = 2;
/// The most a late library's thread-locals may be aligned to: libc keeps
/// the thread pointer on this (libc/src/threads.rs, RESERVE_ALIGN).
pub const RESERVE_ALIGN: u64 = 64;

const DT_NULL: u64 = 0;
const DT_NEEDED: u64 = 1;
const DT_PLTRELSZ: u64 = 2;
const DT_HASH: u64 = 4;
const DT_STRTAB: u64 = 5;
const DT_SYMTAB: u64 = 6;
const DT_RELA: u64 = 7;
const DT_RELASZ: u64 = 8;
const DT_RELAENT: u64 = 9;
const DT_STRSZ: u64 = 10;
const DT_SYMENT: u64 = 11;
const DT_INIT: u64 = 12;
const DT_FINI: u64 = 13;
const DT_INIT_ARRAY: u64 = 25;
const DT_FINI_ARRAY: u64 = 26;
const DT_FINI_ARRAYSZ: u64 = 28;
const DT_PREINIT_ARRAYSZ: u64 = 33;
const DT_REL: u64 = 17;
const DT_RELSZ: u64 = 18;
const DT_PLTREL: u64 = 20;
const DT_TEXTREL: u64 = 22;
const DT_JMPREL: u64 = 23;
const DT_INIT_ARRAYSZ: u64 = 27;
const DT_FLAGS: u64 = 30;
const DT_RELRSZ: u64 = 35;
const DT_GNU_HASH: u64 = 0x6fff_fef5;
const DF_TEXTREL: u64 = 4;

/// The most libraries one program may need, all told; and the most
/// bytes of image: a hostile file must not make imaged work without end.
pub const LIBRARIES_MAX: usize = 64;
/// What this linker is, for the images imaged keeps (cache.rs): part of
/// every image's key. Changed whenever an image this file makes would
/// differ, so that an image kept by an older imaged is never taken.
pub const VERSION: &str = "imaged-link 7"; // 7: PF_TAAJ_FROM_THREAD in the objects' table (k261-macros-1)
pub const IMAGE_MAX: u64 = 1 << 30;
/// Libraries are placed this far apart, at least: AArch64's largest page
/// (K205), so no two objects share a page of any size.
const SPACING: u64 = 64 << 10;
const PAGE: u64 = 4096;

/// What a relocation asks for, the same on both CPUs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    None,
    /// The object's own address plus the addend.
    Relative,
    /// The symbol's address plus the addend (x86_64's GLOB_DAT and
    /// JUMP_SLOT take no addend; theirs is 0 in the file).
    Symbol,
    /// The TLS module of the symbol: 1, the only one.
    TlsModule,
    /// The symbol's offset in its TLS block.
    TlsOffset,
    /// The symbol's offset from the thread pointer.
    TlsFromThread,
    /// A TLS descriptor (shlib-3): two words, the function to call and
    /// what it gives back - the offset from the thread pointer.
    TlsDescriptor,
    /// Refused, and why.
    Refused(&'static str),
}

fn kind(machine: u16, kind: u32) -> Kind {
    match (machine, kind) {
        (_, 0) => Kind::None,
        (EM_X86_64, 8) | (EM_AARCH64, 1027) => Kind::Relative,
        (EM_X86_64, 1 | 6 | 7) | (EM_AARCH64, 257 | 1025 | 1026) => Kind::Symbol,
        (EM_X86_64, 16) | (EM_AARCH64, 1028) => Kind::TlsModule,
        (EM_X86_64, 17) | (EM_AARCH64, 1029) => Kind::TlsOffset,
        (EM_X86_64, 18) | (EM_AARCH64, 1030) => Kind::TlsFromThread,
        (EM_X86_64, 5) | (EM_AARCH64, 1024) => Kind::Refused("a copy relocation (build the program position-independent)"),
        (EM_X86_64, 37) | (EM_AARCH64, 1032) => Kind::Refused("an IFUNC (IRELATIVE)"),
        (EM_AARCH64, 1031) | (EM_X86_64, 36) => Kind::TlsDescriptor,
        _ => Kind::Refused("a relocation of a kind imaged does not know"),
    }
}

struct Load {
    address: u64,
    offset: u64,
    file_size: u64,
    memory_size: u64,
    flags: u32,
    align: u64,
}

struct Symbol<'a> {
    /// Its name, where it is in the file: no copy.
    name: &'a str,
    value: u64,
    defined: bool,
    global: bool,
    weak: bool,
    tls: bool,
}

struct Relocation {
    offset: u64,
    kind: Kind,
    symbol: usize,
    addend: u64,
}

/// One object, read: the program or a library.
struct Object<'a> {
    name: String,
    file: &'a [u8],
    loads: Vec<Load>,
    tls: Option<Load>,
    stack: Option<[u8; 56]>,
    /// Its PT_GNU_RELRO, (address, bytes): kept in the image, moved, for
    /// the kernel to map read-only once relocated (shlib-5).
    relro: Option<(u64, u64)>,
    needed: Vec<String>,
    symbols: Vec<Symbol<'a>>,
    relocations: Vec<Relocation>,
    /// Its constructors and destructors (shlib-4): DT_INIT and DT_FINI,
    /// and DT_INIT_ARRAY and DT_FINI_ARRAY as (address, bytes).
    init: Option<u64>,
    init_array: (u64, u64),
    fini: Option<u64>,
    fini_array: (u64, u64),
    /// The program, not a library.
    program: bool,
    /// Where it is put in the image: added to its own addresses.
    base: u64,
}

fn u16_at(file: &[u8], at: u64) -> Result<u16, String> {
    let at = usize::try_from(at).map_err(|_| "an offset past the file")?;
    Ok(u16::from_le_bytes(file.get(at..at + 2).ok_or("an offset past the file")?.try_into().unwrap_or_default()))
}

fn u32_at(file: &[u8], at: u64) -> Result<u32, String> {
    let at = usize::try_from(at).map_err(|_| "an offset past the file")?;
    Ok(u32::from_le_bytes(file.get(at..at + 4).ok_or("an offset past the file")?.try_into().unwrap_or_default()))
}

fn u64_at(file: &[u8], at: u64) -> Result<u64, String> {
    let at = usize::try_from(at).map_err(|_| "an offset past the file")?;
    Ok(u64::from_le_bytes(file.get(at..at + 8).ok_or("an offset past the file")?.try_into().unwrap_or_default()))
}

impl<'a> Object<'a> {
    /// Where address `address` (`length` bytes) is in the file.
    fn file_offset(&self, address: u64, length: u64) -> Result<u64, String> {
        self.loads
            .iter()
            .find(|l| l.address <= address && address.checked_add(length).is_some_and(|end| end <= l.address + l.file_size))
            .map(|l| l.offset + (address - l.address))
            .ok_or_else(|| format!("{}: address {address:#x} is in no part of its file", self.name))
    }

    fn string(&self, table: u64, size: u64, at: u64) -> Result<&'a str, String> {
        let file: &'a [u8] = self.file;
        if at >= size {
            return Err(format!("{}: a name past its string table", self.name));
        }
        let start = usize::try_from(table + at).map_err(|_| "too big")?;
        let end = usize::try_from(table + size).map_err(|_| "too big")?.min(self.file.len());
        let bytes = file.get(start..end).ok_or_else(|| format!("{}: its string table is past the file", self.name))?;
        let length = bytes.iter().position(|&b| b == 0).ok_or_else(|| format!("{}: a name with no end", self.name))?;
        core::str::from_utf8(&bytes[..length]).map_err(|_| format!("{}: a name that is not UTF-8", self.name))
    }

    fn read(name: &str, file: &'a [u8], machine: Option<u16>, program: bool) -> Result<Object<'a>, String> {
        let (first, count) = (u64_at(file, 32)?, u16_at(file, 56)?);
        if u16_at(file, 54)? != 56 || count > 128 {
            return Err(format!("{name}: its program headers cannot be read"));
        }
        let headers = file.get(first as usize..(first + u64::from(count) * 56) as usize).ok_or_else(|| format!("{name}: its program headers cannot be read"))?;
        Object::read_as(name, file, &file[..64.min(file.len())], headers, machine, program)
    }

    /// `read`, with the ELF header (`elf`, 64 bytes) and the program
    /// headers (`headers`, 56 bytes each) given apart from `file`, whose
    /// offsets they use (shlib-8: an object inside an image, read
    /// through its own headers with their offsets made the image's).
    fn read_as(name: &str, file: &'a [u8], elf: &[u8], headers: &[u8], machine: Option<u16>, program: bool) -> Result<Object<'a>, String> {
        if elf.len() < 64 || elf[..4] != *b"\x7fELF" || elf[4] != 2 || elf[5] != 1 {
            return Err(format!("{name}: not a 64-bit little-endian ELF file"));
        }
        let kind = u16_at(elf, 16)?;
        let this_machine = u16_at(elf, 18)?;
        if machine.is_some_and(|m| m != this_machine) || !matches!(this_machine, EM_X86_64 | EM_AARCH64) {
            return Err(format!("{name}: built for another CPU"));
        }
        match (program, kind) {
            (true, ET_EXEC | ET_DYN) | (false, ET_DYN) => {}
            (false, _) => return Err(format!("{name}: not a shared library")),
            (true, _) => return Err(format!("{name}: not a program")),
        }
        if headers.len() % 56 != 0 || headers.len() > 128 * 56 {
            return Err(format!("{name}: its program headers cannot be read"));
        }
        let mut object = Object {
            name: name.to_string(),
            file,
            loads: Vec::new(),
            tls: None,
            stack: None,
            relro: None,
            needed: Vec::new(),
            symbols: Vec::new(),
            relocations: Vec::new(),
            init: None,
            init_array: (0, 0),
            fini: None,
            fini_array: (0, 0),
            program,
            base: 0,
        };
        let mut dynamic = None;
        for at in (0..headers.len() as u64).step_by(56) {
            let header = |field: u64| u64_at(headers, at + field);
            let load = Load {
                flags: u32_at(headers, at + 4)?,
                offset: header(8)?,
                address: header(16)?,
                file_size: header(32)?,
                memory_size: header(40)?,
                align: header(48)?,
            };
            if load.offset.checked_add(load.file_size).is_none_or(|end| end > file.len() as u64) || load.file_size > load.memory_size {
                return Err(format!("{name}: a segment past the end of its file"));
            }
            match u32_at(headers, at)? {
                PT_LOAD if load.memory_size > 0 => object.loads.push(load),
                PT_DYNAMIC => dynamic = Some((load.offset, load.file_size)),
                PT_TLS if load.memory_size > 0 => object.tls = Some(load),
                PT_GNU_RELRO if load.memory_size > 0 => object.relro = Some((load.address, load.memory_size)),
                PT_GNU_STACK => {
                    let mut copy = [0u8; 56];
                    copy.copy_from_slice(&headers[at as usize..at as usize + 56]);
                    object.stack = Some(copy);
                }
                _ => {}
            }
        }
        if let Some((offset, size)) = dynamic {
            object.read_dynamic(offset, size, this_machine)?;
        }
        Ok(object)
    }

    fn read_dynamic(&mut self, offset: u64, size: u64, machine: u16) -> Result<(), String> {
        let name = self.name.clone();
        let mut tags: Vec<(u64, u64)> = Vec::new();
        for n in 0..size / 16 {
            let (tag, value) = (u64_at(self.file, offset + n * 16)?, u64_at(self.file, offset + n * 16 + 8)?);
            if tag == DT_NULL {
                break;
            }
            tags.push((tag, value));
        }
        let get = |wanted: u64| tags.iter().find(|&&(tag, _)| tag == wanted).map(|&(_, value)| value);
        for &(tag, value) in &tags {
            match tag {
                DT_REL | DT_RELSZ if value != 0 => return Err(format!("{name}: REL relocations (only RELA are read)")),
                DT_RELRSZ if value != 0 => return Err(format!("{name}: RELR relocations (link it without -z pack-relative-relocs)")),
                DT_TEXTREL => return Err(format!("{name}: relocations in its code (build it -fPIC)")),
                DT_FLAGS if value & DF_TEXTREL != 0 => return Err(format!("{name}: relocations in its code (build it -fPIC)")),
                _ => {}
            }
        }
        // Its constructors and destructors (shlib-4): run, all of them,
        // in the image's order. A library's DT_PREINIT_ARRAY, which only a
        // program may have (the ELF standard), is refused.
        if !self.program && get(DT_PREINIT_ARRAYSZ).is_some_and(|v| v != 0) {
            return Err(format!("{name}: a DT_PREINIT_ARRAY (only a program may have one)"));
        }
        self.init = get(DT_INIT).filter(|&v| v != 0);
        self.fini = get(DT_FINI).filter(|&v| v != 0);
        for (array, size, slot) in [(DT_INIT_ARRAY, DT_INIT_ARRAYSZ, 0), (DT_FINI_ARRAY, DT_FINI_ARRAYSZ, 1)] {
            let (Some(address), Some(bytes)) = (get(array), get(size)) else { continue };
            if bytes == 0 {
                continue;
            }
            // Whole addresses, in its file (an array is never .bss).
            if bytes % 8 != 0 || bytes > ARRAY_MAX * 8 {
                return Err(format!("{name}: a constructor or destructor array of {bytes} bytes"));
            }
            self.file_offset(address, bytes)?;
            if slot == 0 {
                self.init_array = (address, bytes);
            } else {
                self.fini_array = (address, bytes);
            }
        }
        if get(DT_PLTREL).is_some_and(|v| v != DT_RELA) && get(DT_PLTRELSZ).is_some_and(|v| v != 0) {
            return Err(format!("{name}: PLT relocations that are not RELA"));
        }
        if get(DT_SYMENT).is_some_and(|v| v != 24) || get(DT_RELAENT).is_some_and(|v| v != 24) {
            return Err(format!("{name}: symbols or relocations of a size imaged does not know"));
        }
        let strings = match (get(DT_STRTAB), get(DT_STRSZ)) {
            (Some(at), Some(size)) => Some((self.file_offset(at, size)?, size)),
            _ => None,
        };
        let string = |object: &Object<'a>, at: u64| -> Result<&'a str, String> { match strings {
            Some((table, size)) => object.string(table, size, at),
            None => Err(format!("{name}: names but no string table")),
        } };
        for &(tag, value) in &tags {
            if tag == DT_NEEDED {
                let needed = string(self, value)?.to_string();
                self.needed.push(needed);
            }
        }
        // The symbols: as many as the hash table says (the dynamic
        // section gives no count).
        if let Some(table) = get(DT_SYMTAB) {
            let count = match (get(DT_HASH), get(DT_GNU_HASH)) {
                (Some(hash), _) => u64::from(u32_at(self.file, self.file_offset(hash, 8)? + 4)?),
                (None, Some(hash)) => self.gnu_hash_count(hash)?,
                (None, None) => return Err(format!("{name}: symbols, and no hash table to count them by")),
            };
            if count > 1 << 20 {
                return Err(format!("{name}: too many symbols"));
            }
            let at = if count == 0 { 0 } else { self.file_offset(table, count * 24)? };
            for n in 0..count {
                let entry = at + n * 24;
                let info = *self.file.get(entry as usize + 4).ok_or("past the file")?;
                let section = u16_at(self.file, entry + 6)?;
                let symbol = Symbol {
                    name: string(self, u64::from(u32_at(self.file, entry)?))?,
                    value: u64_at(self.file, entry + 8)?,
                    defined: section != 0,
                    global: info >> 4 != 0,
                    weak: info >> 4 == 2,
                    tls: info & 0xf == 6,
                };
                self.symbols.push(symbol);
            }
        }
        for (table, size) in [(get(DT_RELA), get(DT_RELASZ)), (get(DT_JMPREL), get(DT_PLTRELSZ))] {
            let (Some(table), Some(size)) = (table, size) else { continue };
            if size == 0 {
                continue;
            }
            if size % 24 != 0 || size / 24 > 1 << 22 {
                return Err(format!("{name}: a relocation table that cannot be read"));
            }
            let at = self.file_offset(table, size)?;
            for n in 0..size / 24 {
                let info = u64_at(self.file, at + n * 24 + 8)?;
                let relocation = Relocation {
                    offset: u64_at(self.file, at + n * 24)?,
                    kind: kind(machine, info as u32),
                    symbol: (info >> 32) as usize,
                    addend: u64_at(self.file, at + n * 24 + 16)?,
                };
                if relocation.symbol >= self.symbols.len().max(1) {
                    return Err(format!("{name}: a relocation naming a symbol it does not have"));
                }
                self.relocations.push(relocation);
            }
        }
        Ok(())
    }

    /// How many symbols a GNU hash table covers: the highest one any
    /// chain reaches, plus one.
    fn gnu_hash_count(&self, hash: u64) -> Result<u64, String> {
        let at = self.file_offset(hash, 16)?;
        let (buckets, first, bloom) = (u64::from(u32_at(self.file, at)?), u64::from(u32_at(self.file, at + 4)?), u64::from(u32_at(self.file, at + 8)?));
        if buckets > 1 << 20 || bloom > 1 << 20 {
            return Err(format!("{}: a hash table that cannot be read", self.name));
        }
        let buckets_at = at + 16 + bloom * 8;
        let chains_at = buckets_at + buckets * 4;
        let mut last = 0;
        for n in 0..buckets {
            last = last.max(u64::from(u32_at(self.file, buckets_at + n * 4)?));
        }
        if last < first {
            return Ok(first);
        }
        // Walk the last chain to its end (its low bit set).
        loop {
            let word = u32_at(self.file, chains_at + (last - first) * 4)?;
            if word & 1 == 1 {
                return Ok(last + 1);
            }
            last += 1;
            if last > 1 << 20 {
                return Err(format!("{}: a hash chain with no end", self.name));
            }
        }
    }

    fn end(&self) -> u64 {
        self.loads.iter().map(|l| l.address + l.memory_size).max().unwrap_or(0)
    }

    fn start(&self) -> u64 {
        self.loads.iter().map(|l| l.address).min().unwrap_or(0)
    }
}

/// The libraries `file` names (DT_NEEDED), in order: for the caller to
/// find them, and theirs, before `link`.
pub fn needed(name: &str, file: &[u8], program: bool) -> Result<Vec<String>, String> {
    Ok(Object::read(name, file, None, program)?.needed)
}

/// The global symbols defined, by name: open addressing, FNV-1a, at
/// most half full. Each place holds (hash, object, symbol) + 1 in the
/// object, 0 for empty.
struct Defined {
    places: Vec<(u32, u32, u32)>,
}

fn fnv(name: &str) -> u32 {
    name.bytes().fold(0x811c_9dc5u32, |hash, byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193))
}

impl Defined {
    fn new(objects: &[Object]) -> Defined {
        let count: usize = objects.iter().map(|o| o.symbols.len()).sum();
        let size = (count * 2).next_power_of_two().max(16);
        let mut table = Defined { places: vec![(0, 0, 0); size] };
        for (o, object) in objects.iter().enumerate() {
            for (n, symbol) in object.symbols.iter().enumerate() {
                if !(symbol.defined && symbol.global) {
                    continue;
                }
                let hash = fnv(symbol.name);
                let mut at = hash as usize & (size - 1);
                loop {
                    let (h, slot_object, slot_symbol) = table.places[at];
                    if slot_object == 0 {
                        table.places[at] = (hash, o as u32 + 1, n as u32);
                        break;
                    }
                    // The first definition, in order, stays.
                    if h == hash && objects[slot_object as usize - 1].symbols[slot_symbol as usize].name == symbol.name {
                        break;
                    }
                    at = (at + 1) & (size - 1);
                }
            }
        }
        table
    }

    fn get(&self, objects: &[Object], name: &str) -> Option<(usize, usize)> {
        let hash = fnv(name);
        let mask = self.places.len() - 1;
        let mut at = hash as usize & mask;
        loop {
            let (h, o, n) = self.places[at];
            if o == 0 {
                return None;
            }
            if h == hash && objects[o as usize - 1].symbols[n as usize].name == name {
                return Some((o as usize - 1, n as usize));
            }
            at = (at + 1) & mask;
        }
    }
}

/// The linked image, and what it was made of.
pub struct Image {
    pub bytes: Vec<u8>,
    /// The libraries in it, in the order they were placed, with their
    /// places.
    pub libraries: Vec<(String, u64)>,
    /// The RELATIVE relocations the kernel will write at each start.
    pub relocations: usize,
    /// Where each library's segments are in `bytes`, for imaged to share
    /// the pages that are still the library's own (spawn-5): (the
    /// library, by its place in `libraries`; the offset in `bytes`; the
    /// offset in the library's file; how many bytes). The two offsets
    /// differ by a multiple of the segment's alignment, so a page of the
    /// image is a page of the library's file wherever no relocation
    /// changed it.
    pub from_libraries: Vec<(usize, u64, u64, u64)>,
    /// The pages not copied into `bytes` at all (j29-paged-2,
    /// `link_paged`): runs of whole pages of a read-only segment of an
    /// object read from a paged file - the program, or a big library -
    /// that no relocation imaged wrote changed. (the object: 0 the
    /// program, n library n - 1; the offset in `bytes`; the offset in
    /// its file; how many bytes, whole pages.) Their bytes in `bytes`
    /// are zeroes: the image is to be composed of the file's pages
    /// there, never a copy of `bytes`.
    pub from_files: Vec<(usize, u64, u64, u64)>,
}

/// A read-only segment's whole pages left out of the image's bytes
/// (j29-paged-2): object, offset in the image, offset in its file,
/// bytes.
#[derive(Clone, Copy)]
struct Skipped {
    object: usize,
    at: u64,
    from: u64,
    bytes: u64,
}

/// The pages left out and never filled (j29-paged-2), in runs:
/// `Image::from_files`.
fn left_out(skipped: &[Skipped], filled: &alloc::collections::BTreeSet<u64>, page: u64) -> Vec<(usize, u64, u64, u64)> {
    let mut runs: Vec<(usize, u64, u64, u64)> = Vec::new();
    for s in skipped {
        let mut p = s.at;
        while p < s.at + s.bytes {
            if !filled.contains(&p) {
                let from = s.from + (p - s.at);
                match runs.last_mut() {
                    Some(last) if last.0 == s.object && last.1 + last.3 == p && last.2 + last.3 == from => last.3 += page,
                    _ => runs.push((s.object, p, from, page)),
                }
            }
            p += page;
        }
    }
    runs
}

/// The pages of `[at, at + length)` that are skipped and not filled yet,
/// filled now from their object's file (j29-paged-2): imaged is about to
/// write (or read) bytes there. Each such page is then the image's own.
fn unskip(bytes: &mut [u8], skipped: &[Skipped], filled: &mut alloc::collections::BTreeSet<u64>, objects: &[Object], at: u64, length: u64, page: u64) {
    let end = at.saturating_add(length.max(1));
    for s in skipped {
        if at >= s.at + s.bytes || end <= s.at {
            continue;
        }
        let mut p = at.max(s.at) & !(page - 1);
        while p < end.min(s.at + s.bytes) {
            if filled.insert(p) {
                let from = (s.from + (p - s.at)) as usize;
                let n = page.min(s.at + s.bytes - p) as usize;
                if let Some(source) = objects[s.object].file.get(from..from + n) {
                    bytes[p as usize..p as usize + n].copy_from_slice(source);
                }
            }
            p += page;
        }
    }
}

/// The most constructors (or destructors) in one object's array.
const ARRAY_MAX: u64 = 1 << 16;

/// The image's constructors and destructors (shlib-4): the objects in
/// the order their constructors run - every library before the
/// libraries that need it, the program last: the libraries in reverse of
/// the order they were found (breadth first from the program), then the
/// program. In each, DT_INIT then DT_INIT_ARRAY; and for the fini array,
/// laid out in the same object order, DT_FINI then DT_FINI_ARRAY - libc
/// runs a fini array from its end, so the program's destructors run
/// first, each object's DT_FINI after its array's, and every library's
/// after those of the objects that need it. `value(object, n)` is the
/// address in slot n of an object's array; `entries` its (init, init
/// array, fini, fini array) with the array's length. 0 and -1, which
/// mean "none" in an array, are left out.
fn ordered_arrays(objects: usize, entries: impl Fn(usize) -> (Option<u64>, u64, Option<u64>, u64), value: impl Fn(usize, bool, u64) -> u64) -> (Vec<u64>, Vec<u64>) {
    let order = (1..objects).rev().chain(core::iter::once(0));
    let (mut init, mut fini) = (Vec::new(), Vec::new());
    let real = |v: u64| v != 0 && v != u64::MAX;
    for o in order {
        let (first, inits, last, finis) = entries(o);
        init.extend(first);
        init.extend((0..inits).map(|n| value(o, true, n)).filter(|&v| real(v)));
        fini.extend(last);
        fini.extend((0..finis).map(|n| value(o, false, n)).filter(|&v| real(v)));
    }
    (init, fini)
}

/// The function a TLS descriptor calls (libc.so's, dynamic.rs): it
/// gives back the descriptor's second word.
pub const TLSDESC_RESOLVER: &str = "__taaj_tlsdesc_static";

/// The one thread-local block of an image (shlib-3).
struct Tls {
    /// Each object's part's offset in the block; None without one.
    offsets: Vec<Option<u64>>,
    /// The template: where, its bytes, the block's, its alignment.
    address: u64,
    file_size: u64,
    memory_size: u64,
    align: u64,
}

impl Tls {
    /// Where `offset` in the block is from the thread pointer, as libc
    /// lays a thread's block out (libc/src/threads.rs, `area_layout`):
    /// x86_64, the block ends at the thread pointer, its size rounded up
    /// to its alignment; AArch64, it starts 16 bytes after it plus the
    /// template's address within its alignment (as lld counts, K205).
    fn from_thread(&self, machine: u16, offset: u64) -> u64 {
        if machine == EM_X86_64 {
            offset.wrapping_sub(self.memory_size.next_multiple_of(self.align))
        } else {
            let start = 16 + (self.address.wrapping_sub(16) & (self.align - 1));
            offset.wrapping_add(start)
        }
    }
}

/// x86_64's local dynamic model (k261-macros-1): a DTPMOD64 naming no
/// symbol - the object's own module - whose pair's second word has no
/// DTPOFF64 of its own (the static linker left the module's base there,
/// 0). The code adds each variable's offset in the object's own TLS
/// segment (x@dtpoff, a constant in its code) to what __tls_get_addr
/// gives for the pair, so that word must make it the object's part's
/// start: the part's offset in the start image's one block (module 1),
/// or its place from the thread pointer (module 2, a late image). Rust's
/// std, built position-independent, reaches its own thread-locals so.
fn local_dynamic_base(object: &Object, r: &Relocation) -> bool {
    r.kind == Kind::TlsModule && r.symbol == 0 && !object.relocations.iter().any(|o| o.offset == r.offset.wrapping_add(8) && o.kind == Kind::TlsOffset)
}

/// Where object `n`'s part of the start image's one block is from the
/// thread pointer (k261-macros-1, for its objects' table): None if it has
/// no part.
fn start_image_from_thread(tls: Option<&Tls>, machine: u16, n: usize) -> Option<u64> {
    let tls = tls?;
    let start = (*tls.offsets.get(n)?)?;
    Some(tls.from_thread(machine, start))
}

/// One TLS part: an object's template bytes, its block's size, its
/// alignment, and (for the program) the template's own address.
#[derive(Clone, Copy)]
struct TlsPart<'a> {
    object: usize,
    bytes: &'a [u8],
    memory_size: u64,
    align: u64,
    address: u64,
}

/// One block made of several objects' (shlib-3), as a dynamic linker
/// lays the blocks of the static TLS out:
/// - the program's part where its own linker (lld) put its variables,
///   whose offsets from the thread pointer are in its code already:
///   x86_64, ending at the thread pointer (its size rounded up to its
///   alignment below it); AArch64, first after the 16-byte TCB, at the
///   place its template's address gave it;
/// - each library's after it (AArch64) or before it (x86_64), each on
///   its own alignment in memory.
/// The template's bytes (zeroes for .tbss up to the last initialised
/// byte), each object's offset in the block (`objects` of them), the
/// block's size and alignment, and where in a page of `align` the
/// template must be put (AArch64: so that libc finds the block at the
/// program's place - libc/src/threads.rs, `area_layout`).
struct Combined {
    template: Vec<u8>,
    offsets: Vec<Option<u64>>,
    memory_size: u64,
    align: u64,
    address_in_align: u64,
}

fn combined_template(machine: u16, program: Option<TlsPart>, libraries: &[TlsPart], objects: usize) -> Result<Combined, String> {
    let all = program.iter().chain(libraries);
    for part in all.clone() {
        if !part.align.is_power_of_two() || part.bytes.len() as u64 > part.memory_size || part.memory_size > IMAGE_MAX {
            return Err("a TLS segment that makes no sense (its alignment, or more bytes than its size)".into());
        }
    }
    let align = all.clone().map(|p| p.align).max().unwrap_or(1);
    let mut offsets = vec![None; objects];
    let place = |offsets: &mut Vec<Option<u64>>, part: &TlsPart, at: u64, template: &mut Vec<u8>| {
        offsets[part.object] = Some(at);
        if !part.bytes.is_empty() {
            if template.len() < at as usize {
                template.resize(at as usize, 0);
            }
            template.extend_from_slice(part.bytes);
        }
    };
    let mut template = Vec::new();
    if machine == EM_X86_64 {
        // The libraries from the block's start (on `align`, since the
        // block ends at the thread pointer, on `align` too), then the
        // program's, ending at the end.
        let mut end = 0u64;
        let mut at_of = Vec::new();
        for part in libraries {
            let at = end.next_multiple_of(part.align);
            at_of.push(at);
            end = at + part.memory_size;
        }
        let (memory_size, program_at) = match program {
            Some(p) => {
                let size = p.memory_size.next_multiple_of(p.align);
                let total = (end + size).next_multiple_of(align);
                (total, Some(total - size))
            }
            None => (end, None),
        };
        for (part, &at) in libraries.iter().zip(&at_of) {
            place(&mut offsets, part, at, &mut template);
        }
        if let (Some(p), Some(at)) = (program, program_at) {
            place(&mut offsets, &p, at, &mut template);
        }
        return Ok(Combined { template, offsets, memory_size, align, address_in_align: 0 });
    }
    // AArch64: the block starts at 16 + (address - 16) mod align after
    // the thread pointer (on `align`); the program's at 0 there, where
    // its own template's address put it.
    let start = match program {
        Some(p) => 16 + (p.address.wrapping_sub(16) & (p.align - 1)),
        None => 16,
    };
    let mut end = 0u64;
    if let Some(p) = program {
        place(&mut offsets, &p, 0, &mut template);
        end = p.memory_size;
    }
    for part in libraries {
        // On its alignment in memory: start + at.
        let at = (start + end).next_multiple_of(part.align) - start;
        place(&mut offsets, part, at, &mut template);
        end = at + part.memory_size;
    }
    Ok(Combined { template, offsets, memory_size: end, align, address_in_align: start & (align - 1) })
}

/// Links the program `program` (`path`, for messages) with the libraries
/// it needs: `find(NAME)` gives each one's bytes. `float_check` is asked
/// about each library, as about the program before this (plan.rs):
/// Some(why) refuses it.
pub fn link<'a>(
    path: &str,
    program: &'a [u8],
    find: impl FnMut(&str) -> Option<&'a [u8]>,
    float_check: impl Fn(&[u8]) -> Option<&'static str>,
) -> Result<Image, String> {
    link_paged(path, program, find, float_check, |_| false, PAGE)
}

/// `link`, with the read-only segments of the objects `paged` says
/// (None: the program; Some(name): a library) left out of the image's
/// bytes where they are whole pages of `page` bytes that nothing imaged
/// writes changes (j29-paged-2): `Image::from_files` says where. Their
/// files are read only where the linking needs them - headers, symbols,
/// relocations, a page a relocation writes into - so a big library read
/// from a paged file is not read whole here; the image is composed of
/// the file's pages, read as the program touches them.
pub fn link_paged<'a>(
    path: &str,
    program: &'a [u8],
    mut find: impl FnMut(&str) -> Option<&'a [u8]>,
    float_check: impl Fn(&[u8]) -> Option<&'static str>,
    paged: impl Fn(Option<&str>) -> bool,
    page: u64,
) -> Result<Image, String> {
    if !page.is_power_of_two() {
        return Err("a page size that is not a power of two".into());
    }
    let first = Object::read(path, program, None, true)?;
    let machine = u16_at(program, 18)?;
    let movable = u16_at(program, 16)? == ET_DYN;
    // The libraries, breadth first, each once.
    let mut objects = vec![first];
    let mut next = 0;
    while next < objects.len() {
        let needed = objects[next].needed.clone();
        for name in needed {
            if objects.iter().any(|o| o.name == name) {
                continue;
            }
            if objects.len() > LIBRARIES_MAX {
                return Err(format!("more than {LIBRARIES_MAX} libraries"));
            }
            let file = find(&name).ok_or_else(|| format!("its library {name} is not in /system/lib"))?;
            if let Some(why) = float_check(file) {
                return Err(format!("its library {name}: {why}"));
            }
            objects.push(Object::read(&name, file, Some(machine), false)?);
        }
        next += 1;
    }
    // One TLS block, as a static program has - made of every object's
    // own, one after another, if more than one has some (shlib-3).
    let with_tls: Vec<usize> = (0..objects.len()).filter(|&n| objects[n].tls.is_some()).collect();
    // Places: the program where it was linked; each library after the
    // last, SPACING apart, its address within a page kept.
    let mut cursor = objects[0].end();
    for object in objects.iter_mut().skip(1) {
        let start = object.start() & !(PAGE - 1);
        let at = cursor.next_multiple_of(SPACING);
        object.base = at - start;
        cursor = object.base + object.end();
        if cursor > IMAGE_MAX {
            return Err("the image would be bigger than a program may be".into());
        }
    }

    // Where each symbol is: the first object, in order, defining it -
    // a hash table made once. Looking each relocation's symbol up
    // through every object took 47 ms for a libc-sized library (2000
    // functions, 6000 relocations); a BTreeMap, 1.6 ms to make; this,
    // a fraction of that (the journal's numbers).
    let defined = Defined::new(&objects);
    let find_symbol = |name: &str| -> Option<(usize, usize)> { defined.get(&objects, name) };

    // The image: every segment's bytes, at file offsets that agree with
    // their addresses within a page, after the headers.
    let loads: usize = objects.iter().map(|o| o.loads.len()).sum();
    // The loads, the TLS template's, the arrays', the table's, TLS, stack,
    // dynamic, the two arrays, the objects' table and its segment; and a
    // RELRO for each object.
    let headers = loads + 10 + objects.len();
    let mut offset = (64 + headers as u64 * 56).next_multiple_of(PAGE);
    let mut placed: Vec<(u64, u64, u64, u64, u32, u64)> = Vec::new(); // address, offset, file, memory, flags, align
    let mut bytes = vec![0u8; offset as usize];
    let mut from_libraries = Vec::new();
    let mut skipped: Vec<Skipped> = Vec::new();
    let mut filled = alloc::collections::BTreeSet::new();
    for (n, object) in objects.iter().enumerate() {
        let paged_object = paged(if n == 0 { None } else { Some(object.name.as_str()) });
        for load in &object.loads {
            let address = object.base + load.address;
            // Same place within a page as its address - within the
            // library's own alignment, for a library: then its pages are
            // the file's pages whatever size the machine's pages are
            // (up to SPACING), and imaged can share them (spawn-5).
            let align = if n == 0 { PAGE } else { load.align.clamp(PAGE, SPACING).next_power_of_two() };
            offset = offset.next_multiple_of(align) + (address & (align - 1));
            bytes.resize(offset as usize, 0);
            let segment = object.file.get(load.offset as usize..(load.offset + load.file_size) as usize).ok_or_else(|| format!("{}: a segment past its file", object.name))?;
            // A paged file's read-only segment (j29-paged-2): its whole
            // pages left as zeroes, the bytes around them copied - if its
            // pages fall on the file's pages.
            let (inner_start, inner_end) = (offset.next_multiple_of(page), (offset + load.file_size) & !(page - 1));
            if paged_object && load.flags & 2 == 0 && offset.abs_diff(load.offset) % page == 0 && inner_start < inner_end {
                let (head, tail) = ((inner_start - offset) as usize, (inner_end - offset) as usize);
                bytes.extend_from_slice(&segment[..head]);
                bytes.resize(inner_end as usize, 0);
                bytes.extend_from_slice(&segment[tail..]);
                skipped.push(Skipped { object: n, at: inner_start, from: load.offset + head as u64, bytes: inner_end - inner_start });
            } else {
                bytes.extend_from_slice(segment);
            }
            placed.push((address, offset, load.file_size, load.memory_size, load.flags, load.align.max(1)));
            if n > 0 && load.file_size > 0 {
                from_libraries.push((n - 1, offset, load.offset, load.file_size));
            }
            offset += load.file_size;
        }
    }
    // Where in the image's bytes an address of the image is.
    let file_at = |placed: &[(u64, u64, u64, u64, u32, u64)], address: u64| -> Option<usize> {
        placed
            .iter()
            .find(|&&(start, _, file, _, _, _)| start <= address && address + 8 <= start + file)
            .map(|&(start, at, _, _, _, _)| (at + address - start) as usize)
    };

    // The thread-local block, if any (tls.rs's layout; shlib-3): one
    // object's own template where it is, or, for several, a template
    // made of all of theirs, in a read-only segment of its own here.
    let tls = match with_tls.len() {
        0 => None,
        1 => {
            let n = with_tls[0];
            let t = objects[n].tls.as_ref().ok_or("lost the TLS block")?;
            let mut offsets = vec![None; objects.len()];
            offsets[n] = Some(0);
            Some(Tls { offsets, address: objects[n].base + t.address, file_size: t.file_size, memory_size: t.memory_size, align: t.align.max(1) })
        }
        _ => {
            let parts: Vec<TlsPart> = with_tls
                .iter()
                .map(|&n| {
                    let t = objects[n].tls.as_ref().expect("with TLS");
                    let start = usize::try_from(t.offset).unwrap_or(usize::MAX);
                    let bytes = objects[n]
                        .file
                        .get(start..start.saturating_add(t.file_size as usize))
                        .ok_or_else(|| format!("{}: its TLS template is past its file", objects[n].name))?;
                    Ok(TlsPart { object: n, bytes, memory_size: t.memory_size, align: t.align.max(1), address: t.address })
                })
                .collect::<Result<_, String>>()?;
            let (program, libraries) = match parts.split_first() {
                Some((first, rest)) if first.object == 0 => (Some(*first), rest),
                _ => (None, &parts[..]),
            };
            let combined = combined_template(machine, program, libraries, objects.len())?;
            if combined.align > SPACING {
                return Err(format!("thread-local storage aligned to {} bytes: more than imaged places", combined.align));
            }
            // A read-only segment of its own, at its place within its
            // alignment (and so within a page, as every segment).
            let address = cursor.next_multiple_of(SPACING) + combined.address_in_align;
            offset = (bytes.len() as u64).next_multiple_of(PAGE) + (address & (PAGE - 1));
            bytes.resize(offset as usize, 0);
            bytes.extend_from_slice(&combined.template);
            let size = (combined.template.len() as u64).max(1);
            if combined.template.is_empty() {
                bytes.push(0);
            }
            placed.push((address, offset, size, size, 4, PAGE));
            cursor = address + size;
            Some(Tls { offsets: combined.offsets, address, file_size: combined.template.len() as u64, memory_size: combined.memory_size, align: combined.align })
        }
    };

    // The relocations.
    let mut relative: Vec<(u64, u64)> = Vec::new();
    for (o, object) in objects.iter().enumerate() {
        for r in &object.relocations {
            let place = object.base + r.offset;
            let symbol = (r.symbol != 0).then(|| &object.symbols[r.symbol]);
            // The symbol's definition: its own, if local; else the first
            // in order.
            let target = |kind_name: &str| -> Result<Option<(usize, u64, bool)>, String> {
                let Some(symbol) = symbol else { return Ok(Some((o, 0, false))) };
                if symbol.defined && !symbol.global {
                    return Ok(Some((o, symbol.value, symbol.tls)));
                }
                match find_symbol(&symbol.name) {
                    Some((d, s)) => Ok(Some((d, objects[d].symbols[s].value, objects[d].symbols[s].tls))),
                    None if symbol.weak => Ok(None),
                    None => Err(format!("{} needs {kind_name} {}, which none of its libraries has", object.name, symbol.name)),
                }
            };
            // A local dynamic pair's second word, as the file has it.
            let local_dynamic = local_dynamic_base(object, r)
                .then(|| file_at(&placed, place + 8).map(|at| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap_or([0; 8]))))
                .flatten();
            // A word at `place` (or, for a descriptor's second, 8 on).
            let mut write_at = |place: u64, value: u64| -> Result<(), String> {
                let at = file_at(&placed, place).ok_or_else(|| format!("{}: a relocation outside its file's bytes", object.name))?;
                // Written into a page left out (j29-paged-2): the page is
                // the image's own, the file's bytes copied first.
                unskip(&mut bytes, &skipped, &mut filled, &objects, at as u64, 8, page);
                bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
                Ok(())
            };
            match r.kind {
                Kind::None => {}
                Kind::Refused(why) => return Err(format!("{}: {why}", object.name)),
                Kind::Relative => {
                    if movable {
                        relative.push((place, object.base.wrapping_add(r.addend)));
                    } else {
                        write_at(place, object.base.wrapping_add(r.addend))?;
                    }
                }
                Kind::Symbol => match target("the symbol")? {
                    Some((d, value, false)) => {
                        let address = objects[d].base.wrapping_add(value).wrapping_add(r.addend);
                        if movable {
                            relative.push((place, address));
                        } else {
                            write_at(place, address)?;
                        }
                    }
                    Some((_, _, true)) => return Err(format!("{}: a TLS symbol used as an address", object.name)),
                    // A weak symbol nobody defines: 0, as a dynamic
                    // linker gives it - nothing to move.
                    None => write_at(place, r.addend)?,
                },
                Kind::TlsModule | Kind::TlsOffset | Kind::TlsFromThread | Kind::TlsDescriptor => {
                    let (d, value) = match target("the thread-local")? {
                        Some((d, value, _)) => (d, value),
                        None => return Err(format!("{}: a weak thread-local nobody defines", object.name)),
                    };
                    let Some(tls) = &tls else {
                        return Err(format!("{}: a thread-local, and no object has thread-local storage", object.name));
                    };
                    let Some(start) = tls.offsets[d] else {
                        return Err(format!("{}: a thread-local of an object without thread-local storage", object.name));
                    };
                    // In the one block: its object's part, then the symbol.
                    let offset = start.wrapping_add(value).wrapping_add(r.addend);
                    let from_thread = tls.from_thread(machine, offset);
                    match r.kind {
                        Kind::TlsModule => {
                            write_at(place, 1)?;
                            // Local dynamic: the object's part's start in the block.
                            if let Some(word) = local_dynamic {
                                write_at(place + 8, start.wrapping_add(word))?;
                            }
                        }
                        Kind::TlsOffset => write_at(place, offset)?,
                        Kind::TlsFromThread => write_at(place, from_thread)?,
                        // Two words: the function the code calls, which
                        // gives back the second - the offset from the
                        // thread pointer, fixed in a program whose block
                        // is made at its start (libc's
                        // __taaj_tlsdesc_static, as a static linker
                        // would relax it).
                        _ => {
                            let (l, s) = find_symbol(TLSDESC_RESOLVER)
                                .ok_or_else(|| format!("{}: a TLS descriptor, and no library has {TLSDESC_RESOLVER} (libc.so does)", object.name))?;
                            let resolver = objects[l].base.wrapping_add(objects[l].symbols[s].value);
                            if movable {
                                relative.push((place, resolver));
                            } else {
                                write_at(place, resolver)?;
                            }
                            write_at(place + 8, from_thread)?;
                        }
                    }
                }
            }
        }
    }

    // The constructors and destructors (shlib-4): if a library has any,
    // one array of each for the whole image, in a read-only segment of
    // their own, named by TheTaaJ's two headers for libc's start.
    let mut arrays_header = None;
    // The arrays' words are read from the image's bytes below: any left
    // out (j29-paged-2, a read-only array) are filled first.
    if !skipped.is_empty() {
        for object in &objects {
            for (address, size) in [object.init_array, object.fini_array] {
                if size > 0 {
                    if let Some(at) = file_at(&placed, object.base + address) {
                        unskip(&mut bytes, &skipped, &mut filled, &objects, at as u64, size, page);
                    }
                }
            }
        }
    }
    if objects.iter().skip(1).any(|o| o.init.is_some() || o.fini.is_some() || o.init_array.1 > 0 || o.fini_array.1 > 0) {
        // What a slot of an array holds once linked: the address its
        // relocation gives (kept for the kernel, or written), or the
        // word in the file.
        let moved: alloc::collections::BTreeMap<u64, u64> = relative.iter().copied().collect();
        let slot = |o: usize, init: bool, n: u64| -> u64 {
            let object = &objects[o];
            let (address, _) = if init { object.init_array } else { object.fini_array };
            let place = object.base + address + n * 8;
            match moved.get(&place) {
                Some(&value) => value,
                None => file_at(&placed, place).map_or(0, |at| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap_or([0; 8]))),
            }
        };
        let (init, fini) = ordered_arrays(
            objects.len(),
            |o| {
                let object = &objects[o];
                (object.init.map(|v| object.base + v), object.init_array.1 / 8, object.fini.map(|v| object.base + v), object.fini_array.1 / 8)
            },
            slot,
        );
        let address = cursor.next_multiple_of(SPACING);
        offset = (bytes.len() as u64).next_multiple_of(PAGE);
        bytes.resize(offset as usize, 0);
        let size = ((init.len() + fini.len()) as u64 * 8).max(8);
        for (n, &value) in init.iter().chain(&fini).enumerate() {
            let place = address + n as u64 * 8;
            if movable {
                relative.push((place, value));
                bytes.extend_from_slice(&0u64.to_le_bytes());
            } else {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes.resize((offset + size) as usize, 0);
        placed.push((address, offset, size, size, 4, PAGE));
        arrays_header = Some((address, offset, init.len() as u64 * 8, fini.len() as u64 * 8));
        cursor = address + size;
    }

    // The objects' table (shlib-6), in a read-only segment of its own.
    let objects_header = {
        let address = cursor.next_multiple_of(SPACING);
        offset = (bytes.len() as u64).next_multiple_of(PAGE);
        bytes.resize(offset as usize, 0);
        let entries = 16 + 32 * objects.len() as u64;
        let mut names = Vec::new();
        let mut headers_of = Vec::new();
        let mut places = Vec::new();
        for (n, object) in objects.iter().enumerate() {
            let name_at = entries + names.len() as u64;
            names.extend_from_slice(object.name.as_bytes());
            names.push(0);
            let (first, count) = (u64_at(object.file, 32)?, u64::from(u16_at(object.file, 56)?));
            let own = object.file.get(first as usize..(first + count * 56) as usize).ok_or_else(|| format!("{}: its program headers are past its file", object.name))?;
            places.push((name_at, headers_of.len() as u64, count, object.base));
            let start = headers_of.len();
            headers_of.extend_from_slice(own);
            mark_from_thread(&mut headers_of[start..], start_image_from_thread(tls.as_ref(), machine, n));
        }
        let headers_at = (entries + names.len() as u64).next_multiple_of(8);
        for word in [address, objects.len() as u64] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        for &(name_at, at, count, base) in &places {
            for word in [name_at, headers_at + at, count, base] {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
        }
        bytes.extend_from_slice(&names);
        bytes.resize((offset + headers_at) as usize, 0);
        bytes.extend_from_slice(&headers_of);
        let size = headers_at + headers_of.len() as u64;
        placed.push((address, offset, size, size, 4, PAGE));
        cursor = address + size;
        (address, offset, size)
    };

    // The entry: the program's, or `_start` from a library (libc.so's).
    let mut entry = u64_at(program, 24)?;
    if entry == 0 {
        let (d, s) = find_symbol("_start").ok_or("no entry: the program has none, and no library has _start")?;
        entry = objects[d].base + objects[d].symbols[s].value;
    }

    // The table the kernel reads, and the .dynamic naming it: read-only,
    // in a segment of their own after everything.
    let mut tail_header = None;
    if movable {
        let address = cursor.next_multiple_of(SPACING);
        offset = (bytes.len() as u64).next_multiple_of(PAGE);
        bytes.resize(offset as usize, 0);
        let table = address + DYNAMIC_ENTRIES;
        let table_size = relative.len() as u64 * 24;
        for (tag, value) in [(DT_RELA, table), (DT_RELASZ, table_size), (DT_RELAENT, 24), (DT_NULL, 0)] {
            bytes.extend_from_slice(&tag.to_le_bytes());
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        let r_relative: u64 = if machine == EM_X86_64 { 8 } else { 1027 };
        relative.sort_unstable();
        for &(place, addend) in &relative {
            for word in [place, r_relative, addend] {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
        }
        let size = DYNAMIC_ENTRIES + table_size;
        placed.push((address, offset, size, size, 4, PAGE));
        tail_header = Some((address, offset, size));
        cursor = address + size;
    }
    if cursor > IMAGE_MAX {
        return Err("the image would be bigger than a program may be".into());
    }

    // The headers.
    let mut table: Vec<[u8; 56]> = Vec::new();
    let header = |kind: u32, flags: u32, offset: u64, address: u64, file: u64, memory: u64, align: u64| {
        let mut h = [0u8; 56];
        h[0..4].copy_from_slice(&kind.to_le_bytes());
        h[4..8].copy_from_slice(&flags.to_le_bytes());
        for (at, value) in [(8, offset), (16, address), (24, address), (32, file), (40, memory), (48, align)] {
            h[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        h
    };
    for &(address, at, file, memory, flags, align) in &placed {
        table.push(header(PT_LOAD, flags, at, address, file, memory, align));
    }
    if let Some(tls) = &tls {
        let address = tls.address;
        let at = placed
            .iter()
            .find(|&&(start, _, file, _, _, _)| start <= address && address <= start + file)
            .map(|&(start, at, _, _, _, _)| at + address - start)
            .ok_or("the TLS block is in no segment")?;
        table.push(header(PT_TLS, 4, at, address, tls.file_size, tls.memory_size, tls.align));
    }
    if let Some(stack) = objects[0].stack {
        table.push(stack);
    }
    // Each object's RELRO (shlib-5): its GOT and constant pointers, read-
    // only once the kernel has written the relocations - as a dynamic
    // linker's mprotect after relocating. One per object: the kernel
    // takes each.
    for object in &objects {
        let Some((address, size)) = object.relro else { continue };
        let address = object.base + address;
        let at = placed
            .iter()
            .find(|&&(start, _, file, memory, _, _)| start <= address && address < start + file.max(memory))
            .map(|&(start, at, _, _, _, _)| at + address - start)
            .ok_or_else(|| format!("{}: its RELRO is in no segment", object.name))?;
        table.push(header(PT_GNU_RELRO, 4, at, address, size, size, 1));
    }
    if let Some((address, at, init, fini)) = arrays_header {
        table.push(header(PT_TAAJ_INIT_ARRAY, 4, at, address, init, init, 8));
        table.push(header(PT_TAAJ_FINI_ARRAY, 4, at + init, address + init, fini, fini, 8));
    }
    {
        let (address, at, size) = objects_header;
        table.push(header(PT_TAAJ_OBJECTS, 4, at, address, size, size, 8));
    }
    // PT_DYNAMIC is the .dynamic alone, DYNAMIC_ENTRIES' bytes: the
    // segment above holds the table after it, which DT_RELA names by
    // its address. Covering the table too, it was over the kernel's
    // limit for a .dynamic (elf.rs, DYNAMIC_MAX: 64 KiB) once an image
    // had more than about 2700 relocations - a C++ program with
    // libc++.so has some 5800 - and the kernel refused the image
    // (k216-shared-7, Bugs).
    if let Some((address, at, _)) = tail_header {
        table.push(header(PT_DYNAMIC, 4, at, address, DYNAMIC_ENTRIES, DYNAMIC_ENTRIES, 8));
    }
    // The ELF header: the program's, with the new table.
    bytes[..64].copy_from_slice(&program[..64]);
    bytes[24..32].copy_from_slice(&entry.to_le_bytes());
    bytes[32..40].copy_from_slice(&64u64.to_le_bytes());
    bytes[40..48].copy_from_slice(&0u64.to_le_bytes()); // no section headers
    bytes[54..56].copy_from_slice(&56u16.to_le_bytes());
    bytes[56..58].copy_from_slice(&(table.len() as u16).to_le_bytes());
    bytes[58..64].copy_from_slice(&[64, 0, 0, 0, 0, 0]); // section header size, count, names
    for (n, h) in table.iter().enumerate() {
        bytes[64 + n * 56..64 + (n + 1) * 56].copy_from_slice(h);
    }
    let from_files = left_out(&skipped, &filled, page);
    Ok(Image {
        bytes,
        libraries: objects.iter().skip(1).map(|o| (o.name.clone(), o.base)).collect(),
        relocations: relative.len(),
        from_libraries,
        from_files,
    })
}

/// "The base of the process's image k, plus the addend" (shlib-8): the
/// one relocation of a late image the kernel adds another image's
/// place for, k in the symbol field. abi::image::R_TAAJ_IMAGE_BASE's
/// value (this file is built alone for its tests, without abi; imaged.rs
/// checks the two agree).
pub const R_TAAJ_IMAGE_BASE: u32 = 0x5461_4A01;

/// A symbol found in an image the process already has (shlib-8): which
/// image (k, the kernel's numbering) and its address as that image was
/// linked - the kernel adds where the image is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InImage {
    pub image: u32,
    pub address: u64,
}

/// What a running process already holds, for `link_late` to link a
/// library against (shlib-8). imaged reads it from the process's images
/// (their PT_TAAJ_OBJECTS tables and each object's symbols); the tests
/// give it directly.
pub trait Process {
    /// Whether a library of this name is already in the process, in any
    /// image: then it is not linked again.
    fn has(&self, library: &str) -> bool;
    /// The global scope: the start image's objects in order, then the
    /// late images loaded RTLD_GLOBAL in load order - the first that
    /// defines `symbol`.
    fn global(&self, symbol: &str) -> Option<InImage>;
    /// `symbol` in the library `library` the process already has (one
    /// the new library needs, loaded RTLD_LOCAL before).
    fn within(&self, library: &str, symbol: &str) -> Option<InImage>;
    /// The thread-local `symbol` in the global scope, as `global` finds
    /// an ordinary one (k261-macros-1): where it is from the thread
    /// pointer, or why that is not known. None if nobody there has it.
    fn global_thread_local(&self, _symbol: &str) -> Option<Result<u64, String>> {
        None
    }
    /// The thread-local `symbol` of the library `library`, as `within`.
    fn thread_local_within(&self, _library: &str, _symbol: &str) -> Option<Result<u64, String>> {
        None
    }
}

/// One image a running process has, read for `link_late` (shlib-8):
/// its number (k), whether it is in the global scope, and its objects -
/// each read through its own program headers from the image's objects'
/// table (PT_TAAJ_OBJECTS), their offsets made the image's. The image
/// comes from the process that asks, so it is read as any untrusted
/// file is: every offset checked (`Object::read_as`). A lie in it can
/// only make that process's own library point wrong.
pub struct Held<'a> {
    pub image: u32,
    pub global: bool,
    objects: Vec<(u64, Object<'a>)>,
    /// Each object's part of thread-local storage, from the thread
    /// pointer, as the table's marked PT_TLS says (k261-macros-1): None
    /// with none, Some(None) if the image does not say.
    from_thread: Vec<Option<Option<u64>>>,
}

impl<'a> Held<'a> {
    pub fn read(image: u32, global: bool, bytes: &'a [u8]) -> Result<Held<'a>, String> {
        let what = format!("image {image}");
        if bytes.len() < 64 || bytes[..4] != *b"\x7fELF" || bytes[4] != 2 || bytes[5] != 1 || u16_at(bytes, 54)? != 56 {
            return Err(format!("{what}: not an image"));
        }
        let (first, count) = (u64_at(bytes, 32)?, u64::from(u16_at(bytes, 56)?));
        if count > 512 {
            return Err(format!("{what}: too many headers"));
        }
        // Its segments' file parts: (address, offset, bytes).
        let mut loads: Vec<(u64, u64, u64)> = Vec::new();
        let mut table = None;
        for n in 0..count {
            let at = first + n * 56;
            let (kind, offset, address, file) = (u32_at(bytes, at)?, u64_at(bytes, at + 8)?, u64_at(bytes, at + 16)?, u64_at(bytes, at + 32)?);
            if offset.checked_add(file).is_none_or(|end| end > bytes.len() as u64) {
                return Err(format!("{what}: a segment past its end"));
            }
            match kind {
                PT_LOAD => loads.push((address, offset, file)),
                PT_TAAJ_OBJECTS => table = Some((offset, file)),
                _ => {}
            }
        }
        // Where `length` bytes at `address` are in the image's file.
        let in_file = |address: u64, length: u64| -> Option<u64> {
            loads
                .iter()
                .find(|&&(start, _, file)| start <= address && address.checked_add(length).is_some_and(|end| end <= start + file))
                .map(|&(start, offset, _)| offset + (address - start))
        };
        let (at, size) = table.ok_or_else(|| format!("{what}: no table of its objects"))?;
        let word = |offset: u64| -> Result<u64, String> {
            if offset.checked_add(8).is_none_or(|end| end > size) {
                return Err(format!("{what}: its objects' table is cut short"));
            }
            u64_at(bytes, at + offset)
        };
        let objects_count = word(8)?;
        if objects_count > LIBRARIES_MAX as u64 + 1 {
            return Err(format!("{what}: too many objects"));
        }
        let mut objects = Vec::new();
        let mut from_thread = Vec::new();
        for n in 0..objects_count {
            let entry = 16 + 32 * n;
            let (name_at, headers_at, headers_count, base) = (word(entry)?, word(entry + 8)?, word(entry + 16)?, word(entry + 24)?);
            if headers_count > 128 || headers_at.checked_add(headers_count * 56).is_none_or(|end| end > size) || name_at >= size {
                return Err(format!("{what}: its objects' table cannot be read"));
            }
            let name_bytes = &bytes[(at + name_at) as usize..(at + size) as usize];
            let length = name_bytes.iter().position(|&b| b == 0).ok_or_else(|| format!("{what}: a name with no end"))?;
            let name = core::str::from_utf8(&name_bytes[..length]).map_err(|_| format!("{what}: a name that is not UTF-8"))?;
            // Its headers, each file part found in the image; a part
            // that is not there (a note, the interpreter's name) is left
            // out.
            let mut headers = bytes[(at + headers_at) as usize..(at + headers_at + headers_count * 56) as usize].to_vec();
            from_thread.push(marked_from_thread(&headers));
            for h in headers.chunks_exact_mut(56) {
                let (address, file) = (u64_at(h, 16)?, u64_at(h, 32)?);
                // Its addresses stay its own, as its dynamic section and
                // symbols name them; only where their bytes are changes.
                match base.checked_add(address).and_then(|placed| in_file(placed, file)) {
                    Some(offset) => h[8..16].copy_from_slice(&offset.to_le_bytes()),
                    None => h.fill(0),
                }
            }
            let program = image == 0 && n == 0;
            let mut elf = [0u8; 64];
            elf.copy_from_slice(&bytes[..64]);
            if !program {
                elf[16..18].copy_from_slice(&ET_DYN.to_le_bytes());
            }
            let object = Object::read_as(name, bytes, &elf, &headers, None, program)?;
            objects.push((base, object));
        }
        Ok(Held { image, global, objects, from_thread })
    }

    /// The thread-local `symbol`, defined by the first of its objects
    /// that has it (k261-macros-1): its place from the thread pointer -
    /// its part's, which the table says, plus its offset in the part.
    fn find_thread_local(&self, symbol: &str, only: Option<&str>) -> Option<Result<u64, String>> {
        for ((_, object), from_thread) in self.objects.iter().zip(&self.from_thread) {
            if only.is_some_and(|name| name != object.name) {
                continue;
            }
            let Some(s) = object.symbols.iter().find(|s| s.defined && s.global && s.tls && s.name == symbol) else { continue };
            return Some(match from_thread {
                Some(Some(part)) => Ok(part.wrapping_add(s.value)),
                Some(None) => Err(format!("{}'s thread-locals: image {} does not say where they are (linked by an older imaged)", object.name, self.image)),
                None => Err(format!("{}: a thread-local {symbol} and no thread-local storage (image {})", object.name, self.image)),
            });
        }
        None
    }

    /// `symbol`, defined by the first of its objects that has it.
    fn find(&self, symbol: &str, only: Option<&str>) -> Option<InImage> {
        for (base, object) in &self.objects {
            if only.is_some_and(|name| name != object.name) {
                continue;
            }
            // Its symbols' values are its own addresses: plus its base.
            if let Some(s) = object.symbols.iter().find(|s| s.defined && s.global && !s.tls && s.name == symbol) {
                return Some(InImage { image: self.image, address: base.wrapping_add(s.value) });
            }
        }
        None
    }

    /// The names of its objects, in order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.objects.iter().map(|(_, o)| o.name.as_str())
    }
}

/// A process's images, read (`Held`): what `link_late` links against.
pub struct Images<'a>(pub Vec<Held<'a>>);

impl Process for Images<'_> {
    fn has(&self, library: &str) -> bool {
        self.0.iter().any(|held| held.names().any(|name| name == library))
    }
    fn global(&self, symbol: &str) -> Option<InImage> {
        self.0.iter().filter(|held| held.image == 0 || held.global).find_map(|held| held.find(symbol, None))
    }
    fn within(&self, library: &str, symbol: &str) -> Option<InImage> {
        self.0.iter().find_map(|held| held.find(symbol, Some(library)))
    }
    fn global_thread_local(&self, symbol: &str) -> Option<Result<u64, String>> {
        self.0.iter().filter(|held| held.image == 0 || held.global).find_map(|held| held.find_thread_local(symbol, None))
    }
    fn thread_local_within(&self, library: &str, symbol: &str) -> Option<Result<u64, String>> {
        self.0.iter().find_map(|held| held.find_thread_local(symbol, Some(library)))
    }
}

/// The late image `link_late` made: its bytes, and its libraries with
/// their places in it (the asked one first).
pub struct LateImage {
    pub bytes: Vec<u8>,
    pub libraries: Vec<(String, u64)>,
    /// Its relocations: RELATIVE ones, and those into other images.
    pub relative: usize,
    pub foreign: usize,
}

/// One entry of a late library's own scope, breadth first from it: a
/// library linked into this image, or one the process already has.
enum Scoped {
    New(usize),
    Present(String),
}

/// Where a late library's thread-local is from the thread pointer
/// (`link_late`; shlib-9, k261-macros-1), for a relocation of `object`
/// (number `own` among the new ones) naming `symbol`:
/// - its own (a local symbol, or none): its part's place in the reserve;
/// - else the first definition in the global scope - the process's
///   images, each telling where its objects' parts are
///   (`PF_TAAJ_FROM_THREAD`) - then in the library's own scope, as
///   `link_late` looks an ordinary symbol up: a new library's part in the
///   reserve, or a library the process has loaded RTLD_LOCAL.
/// The relocation's addend is the caller's to add.
fn late_thread_local(object: &Object, own: usize, symbol: Option<&Symbol>, tls_at: &[Option<i64>], scope: &[Scoped], objects: &[Object], process: &impl Process) -> Result<u64, String> {
    let in_reserve = |d: usize, value: u64| -> Result<u64, String> {
        let Some(at) = tls_at[d] else {
            return Err(format!("{}: a thread-local of a library with no thread-local storage", object.name));
        };
        Ok((at as u64).wrapping_add(value))
    };
    let s = match symbol {
        None => return in_reserve(own, 0),
        Some(s) if s.defined && !s.global => return in_reserve(own, s.value),
        Some(s) => s,
    };
    let before = |found: Result<u64, String>| found.map_err(|why| format!("{}: the thread-local {} of a library loaded before it: {why}", object.name, s.name));
    if let Some(found) = process.global_thread_local(s.name) {
        return before(found);
    }
    for entry in scope {
        match entry {
            Scoped::New(o) => {
                if let Some(d) = objects[*o].symbols.iter().find(|d| d.defined && d.global && d.name == s.name) {
                    return in_reserve(*o, d.value);
                }
            }
            Scoped::Present(library) => {
                if let Some(found) = process.thread_local_within(library, s.name) {
                    return before(found);
                }
            }
        }
    }
    Err(format!("{} needs the thread-local {}, which nobody has", object.name, s.name))
}

/// Links the library `name` for a running process (shlib-8, dlopen):
/// it, and each library it needs that the process does not have, into
/// one late image the kernel maps with PROCESS_MAP_IMAGE.
///
/// As `link`, with these differences:
/// - no program: the asked library is first, its new dependencies after
///   it, breadth first, each placed SPACING after the last from 0;
/// - a symbol is looked up in the global scope first (the process's),
///   then in the library's own scope - itself and what it needs,
///   breadth first, including libraries the process already has
///   (glibc's order for dlopen);
/// - a reference into an image the process has becomes "the base of
///   image k plus its address there" (R_TAAJ_IMAGE_BASE), one into this
///   image RELATIVE: imaged never knows where anything was put;
/// - every relocation must be in a writable segment of its library - the
///   kernel refuses anything else, and this says why first; the
///   constructor arrays are in a writable segment of their own, under a
///   PT_GNU_RELRO, so the kernel writes them and then makes them
///   read-only;
/// - thread-locals are at fixed places from the thread pointer: a new
///   library's part in libc's static reserve (shlib-9), an earlier one's
///   where its image's objects' table says (k261-macros-1);
/// - an image is always position-independent, with no entry point.
pub fn link_late<'a>(
    name: &str,
    process: &impl Process,
    reserve: Option<(i64, i64)>,
    mut find: impl FnMut(&str) -> Option<&'a [u8]>,
    float_check: impl Fn(&[u8]) -> Option<&'static str>,
) -> Result<LateImage, String> {
    if process.has(name) {
        return Err(format!("{name} is already loaded"));
    }
    let file = find(name).ok_or_else(|| format!("{name} is not in /system/lib"))?;
    if let Some(why) = float_check(file) {
        return Err(format!("{name}: {why}"));
    }
    let first = Object::read(name, file, None, false)?;
    let machine = u16_at(file, 18)?;
    // The new libraries, breadth first, each once; and the whole scope.
    let mut objects = vec![first];
    let mut scope = vec![Scoped::New(0)];
    let mut next = 0;
    while next < objects.len() {
        let needed = objects[next].needed.clone();
        for library in needed {
            if objects.iter().any(|o| o.name == library) || scope.iter().any(|s| matches!(s, Scoped::Present(p) if *p == library)) {
                continue;
            }
            if process.has(&library) {
                scope.push(Scoped::Present(library));
                continue;
            }
            if objects.len() > LIBRARIES_MAX {
                return Err(format!("more than {LIBRARIES_MAX} libraries"));
            }
            let file = find(&library).ok_or_else(|| format!("its library {library} is not in /system/lib"))?;
            if let Some(why) = float_check(file) {
                return Err(format!("its library {library}: {why}"));
            }
            objects.push(Object::read(&library, file, Some(machine), false)?);
            scope.push(Scoped::New(objects.len() - 1));
        }
        next += 1;
    }
    // Thread-locals (shlib-9): each new library's part placed in the
    // static reserve libc keeps in every thread's area, `reserve` its free
    // range from the thread pointer. x86_64's parts lie below the thread
    // pointer, so they are taken from the top of the range down; AArch64's
    // above it, from the bottom up. An asker with no reserve (protocol
    // version 2) gets the refusal of before.
    let mut tls_at: Vec<Option<i64>> = vec![None; objects.len()];
    if let Some(object) = objects.iter().find(|o| o.tls.is_some()) {
        let Some((low, high)) = reserve else {
            return Err(format!("{}: thread-locals in a library loaded later, and its asker keeps no room for them", object.name));
        };
        let (mut low, mut high) = (low, high);
        for (o, object) in objects.iter().enumerate() {
            let Some(t) = &object.tls else { continue };
            let (size, align) = (t.memory_size, t.align.max(1));
            if !align.is_power_of_two() || align > RESERVE_ALIGN || t.file_size > size || size > high.wrapping_sub(low) as u64 {
                return Err(format!("{}: thread-locals in a library loaded later: {size} bytes on {align}, and {} left in the reserve (at most {RESERVE_ALIGN}-byte alignment)", object.name, high.saturating_sub(low).max(0)));
            }
            let (size, align) = (size as i64, align as i64);
            let at = if machine == EM_X86_64 { (high - size) & !(align - 1) } else { (low + align - 1) & !(align - 1) };
            if at < low || at + size > high {
                return Err(format!("{}: thread-locals in a library loaded later: {size} bytes, and the reserve is full", object.name));
            }
            if machine == EM_X86_64 {
                high = at;
            } else {
                low = at + size;
            }
            tls_at[o] = Some(at);
        }
    }
    // Places: one after another from 0, SPACING apart, as `link` puts
    // libraries after a program.
    let mut cursor: u64 = 0;
    for object in objects.iter_mut() {
        let start = object.start() & !(PAGE - 1);
        let at = cursor.next_multiple_of(SPACING);
        object.base = at.wrapping_sub(start);
        cursor = object.base + object.end();
        if cursor > IMAGE_MAX {
            return Err("the image would be bigger than a program may be".into());
        }
    }
    // Where a symbol is: the global scope, then the library's own.
    enum Target {
        Here(usize, u64),
        There(InImage),
    }
    let lookup = |symbol: &str| -> Option<Target> {
        if let Some(found) = process.global(symbol) {
            return Some(Target::There(found));
        }
        for entry in &scope {
            match entry {
                Scoped::New(o) => {
                    if let Some(s) = objects[*o].symbols.iter().find(|s| s.defined && s.global && s.name == symbol) {
                        return Some(Target::Here(*o, s.value));
                    }
                }
                Scoped::Present(library) => {
                    if let Some(found) = process.within(library, symbol) {
                        return Some(Target::There(found));
                    }
                }
            }
        }
        None
    };

    // The bytes: every segment at a file offset that agrees with its
    // address within its alignment, after the headers.
    let loads: usize = objects.iter().map(|o| o.loads.len()).sum();
    // The loads; a RELRO each and a thread-locals' header each; the
    // arrays' load, RELRO and two headers; the objects' table's load and
    // header; the dynamic's load and header.
    let headers = loads + 2 * objects.len() + 8;
    let mut offset = (64 + headers as u64 * 56).next_multiple_of(PAGE);
    let mut placed: Vec<(u64, u64, u64, u64, u32, u64)> = Vec::new();
    let mut bytes = vec![0u8; offset as usize];
    for object in &objects {
        for load in &object.loads {
            let address = object.base + load.address;
            let align = load.align.clamp(PAGE, SPACING).next_power_of_two();
            offset = offset.next_multiple_of(align) + (address & (align - 1));
            bytes.resize(offset as usize, 0);
            bytes.extend_from_slice(&object.file[load.offset as usize..(load.offset + load.file_size) as usize]);
            placed.push((address, offset, load.file_size, load.memory_size, load.flags, load.align.max(1)));
            offset += load.file_size;
        }
    }
    let file_at = |placed: &[(u64, u64, u64, u64, u32, u64)], address: u64| -> Option<usize> {
        placed
            .iter()
            .find(|&&(start, _, file, _, _, _)| start <= address && address + 8 <= start + file)
            .map(|&(start, at, _, _, _, _)| (at + address - start) as usize)
    };

    // The relocations: (place, value) RELATIVE, (place, k, address) into
    // image k.
    let mut relative: Vec<(u64, u64)> = Vec::new();
    let mut foreign: Vec<(u64, u32, u64)> = Vec::new();
    for (own, object) in objects.iter().enumerate() {
        for r in &object.relocations {
            if r.kind == Kind::None {
                continue;
            }
            // Only where the kernel will write: 8 aligned bytes of a
            // writable segment (elf::parse_late).
            let writable = object.loads.iter().any(|l| l.flags & 2 != 0 && l.address <= r.offset && r.offset + 8 <= l.address + l.memory_size);
            if !writable || r.offset % 8 != 0 {
                return Err(format!("{}: a relocation at {:#x}, outside its writable memory", object.name, r.offset));
            }
            let place = object.base + r.offset;
            let symbol = (r.symbol != 0).then(|| &object.symbols[r.symbol]);
            match r.kind {
                Kind::Refused(why) => return Err(format!("{}: {why}", object.name)),
                Kind::Relative => relative.push((place, object.base.wrapping_add(r.addend))),
                Kind::Symbol => {
                    let target = match symbol {
                        None => Some(Target::Here(own, 0)),
                        Some(s) if s.tls => return Err(format!("{}: a TLS symbol used as an address", object.name)),
                        Some(s) if s.defined && !s.global => Some(Target::Here(own, s.value)),
                        Some(s) => lookup(s.name),
                    };
                    match (target, symbol) {
                        (Some(Target::Here(o, value)), _) => relative.push((place, objects[o].base.wrapping_add(value).wrapping_add(r.addend))),
                        (Some(Target::There(found)), _) => foreign.push((place, found.image, found.address.wrapping_add(r.addend))),
                        // A weak symbol nobody defines: 0, written here.
                        (None, Some(s)) if s.weak => {
                            let at = file_at(&placed, place).ok_or_else(|| format!("{}: a relocation outside its file's bytes", object.name))?;
                            bytes[at..at + 8].copy_from_slice(&r.addend.to_le_bytes());
                        }
                        (None, Some(s)) => return Err(format!("{} needs the symbol {}, which neither the program nor its libraries have", object.name, s.name)),
                        (None, None) => return Err(format!("{}: a symbol relocation with no symbol", object.name)),
                    }
                }
                Kind::None => {}
                Kind::TlsModule | Kind::TlsOffset | Kind::TlsFromThread | Kind::TlsDescriptor => {
                    // A thread-local of this image (shlib-9), or of a
                    // library loaded before it (k261-macros-1): its place
                    // in every thread's area, from the thread pointer, is
                    // known now - written as a constant, no relocation.
                    let from_thread = late_thread_local(object, own, symbol, &tls_at, &scope, &objects, process)?.wrapping_add(r.addend);
                    // A local dynamic pair's second word, as the file has it.
                    let local_dynamic = local_dynamic_base(object, r)
                        .then(|| file_at(&placed, place + 8).map(|at| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap_or([0; 8]))))
                        .flatten();
                    let mut write = |place: u64, value: u64| -> Result<(), String> {
                        let at = file_at(&placed, place).ok_or_else(|| format!("{}: a relocation outside its file's bytes", object.name))?;
                        bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
                        Ok(())
                    };
                    match r.kind {
                        Kind::TlsModule => {
                            write(place, TLS_MODULE_FROM_THREAD)?;
                            // Local dynamic (k261-macros-1): its part's place
                            // from the thread pointer, where the code adds
                            // each variable's own offset.
                            if let Some(word) = local_dynamic {
                                write(place + 8, from_thread.wrapping_add(word))?;
                            }
                        }
                        // Module 2's offsets are from the thread pointer.
                        Kind::TlsOffset | Kind::TlsFromThread => write(place, from_thread)?,
                        // Two words: libc.so's resolver, which gives back
                        // the second - fixed, as in a start image.
                        _ => {
                            let in_writable = object.loads.iter().any(|l| l.flags & 2 != 0 && l.address <= r.offset + 8 && r.offset + 16 <= l.address + l.memory_size);
                            if !in_writable {
                                return Err(format!("{}: a TLS descriptor at {:#x}, outside its writable memory", object.name, r.offset));
                            }
                            match lookup(TLSDESC_RESOLVER) {
                                Some(Target::There(found)) => foreign.push((place, found.image, found.address)),
                                Some(Target::Here(o, value)) => relative.push((place, objects[o].base.wrapping_add(value))),
                                None => return Err(format!("{}: a TLS descriptor, and no image has {TLSDESC_RESOLVER} (libc.so does)", object.name)),
                            }
                            write(place + 8, from_thread)?;
                        }
                    }
                }
            }
        }
    }

    // The constructors and destructors: one array of each, every library
    // before those that need it, the asked one last - in a writable
    // segment of its own (the kernel writes their addresses, RELATIVE),
    // read-only once written (its RELRO).
    let moved: alloc::collections::BTreeMap<u64, u64> = relative.iter().copied().collect();
    let into_others: alloc::collections::BTreeSet<u64> = foreign.iter().map(|&(place, _, _)| place).collect();
    let mut outside = None;
    let slot = |o: usize, init: bool, n: u64| -> u64 {
        let object = &objects[o];
        let (address, _) = if init { object.init_array } else { object.fini_array };
        let place = object.base + address + n * 8;
        match moved.get(&place) {
            Some(&value) => value,
            None => file_at(&placed, place).map_or(0, |at| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap_or([0; 8]))),
        }
    };
    for object in &objects {
        for (address, size) in [object.init_array, object.fini_array] {
            if (0..size / 8).any(|n| into_others.contains(&(object.base + address + n * 8))) {
                outside = Some(object.name.clone());
            }
        }
    }
    if let Some(library) = outside {
        return Err(format!("{library}: a constructor or destructor in another library"));
    }
    let (init, fini) = ordered_arrays(
        objects.len(),
        |o| {
            let object = &objects[o];
            (object.init.map(|v| object.base + v), object.init_array.1 / 8, object.fini.map(|v| object.base + v), object.fini_array.1 / 8)
        },
        slot,
    );
    let arrays = cursor.next_multiple_of(SPACING);
    offset = (bytes.len() as u64).next_multiple_of(PAGE);
    bytes.resize(offset as usize, 0);
    // Whole pages: RELRO is kept in whole pages only.
    let arrays_size = ((init.len() + fini.len()) as u64 * 8).max(8).next_multiple_of(PAGE);
    let arrays_at = offset;
    for (n, &value) in init.iter().chain(&fini).enumerate() {
        relative.push((arrays + n as u64 * 8, value));
    }
    bytes.resize((offset + arrays_size) as usize, 0);
    placed.push((arrays, offset, arrays_size, arrays_size, 6, PAGE));
    cursor = arrays + arrays_size;

    // The objects' table (shlib-6), as `link` writes it.
    let table = cursor.next_multiple_of(SPACING);
    offset = (bytes.len() as u64).next_multiple_of(PAGE);
    bytes.resize(offset as usize, 0);
    let table_at = offset;
    {
        let entries = 16 + 32 * objects.len() as u64;
        let mut names = Vec::new();
        let mut headers_of = Vec::new();
        let mut places = Vec::new();
        for (n, object) in objects.iter().enumerate() {
            let name_at = entries + names.len() as u64;
            names.extend_from_slice(object.name.as_bytes());
            names.push(0);
            let (first, count) = (u64_at(object.file, 32)?, u64::from(u16_at(object.file, 56)?));
            let own = object.file.get(first as usize..(first + count * 56) as usize).ok_or_else(|| format!("{}: its program headers are past its file", object.name))?;
            places.push((name_at, headers_of.len() as u64, count, object.base));
            let start = headers_of.len();
            headers_of.extend_from_slice(own);
            mark_from_thread(&mut headers_of[start..], tls_at[n].map(|at| at as u64));
        }
        let headers_at = (entries + names.len() as u64).next_multiple_of(8);
        for word in [table, objects.len() as u64] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
        for &(name_at, at, count, base) in &places {
            for word in [name_at, headers_at + at, count, base] {
                bytes.extend_from_slice(&word.to_le_bytes());
            }
        }
        bytes.extend_from_slice(&names);
        bytes.resize((offset + headers_at) as usize, 0);
        bytes.extend_from_slice(&headers_of);
    }
    let table_size = bytes.len() as u64 - table_at;
    placed.push((table, table_at, table_size, table_size, 4, PAGE));
    cursor = table + table_size;

    // The kernel's table, and the .dynamic naming it.
    let dynamic = cursor.next_multiple_of(SPACING);
    offset = (bytes.len() as u64).next_multiple_of(PAGE);
    bytes.resize(offset as usize, 0);
    let dynamic_at = offset;
    let rela = dynamic + DYNAMIC_ENTRIES;
    let rela_size = (relative.len() + foreign.len()) as u64 * 24;
    for (tag, value) in [(DT_RELA, rela), (DT_RELASZ, rela_size), (DT_RELAENT, 24), (DT_NULL, 0)] {
        bytes.extend_from_slice(&tag.to_le_bytes());
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    let r_relative: u64 = if machine == EM_X86_64 { 8 } else { 1027 };
    relative.sort_unstable();
    foreign.sort_unstable();
    for &(place, value) in &relative {
        for word in [place, r_relative, value] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
    }
    for &(place, image, address) in &foreign {
        for word in [place, u64::from(image) << 32 | u64::from(R_TAAJ_IMAGE_BASE), address] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
    }
    let dynamic_size = DYNAMIC_ENTRIES + rela_size;
    placed.push((dynamic, dynamic_at, dynamic_size, dynamic_size, 4, PAGE));
    if dynamic + dynamic_size > IMAGE_MAX {
        return Err("the image would be bigger than a program may be".into());
    }

    // The headers.
    let header = |kind: u32, flags: u32, offset: u64, address: u64, file: u64, memory: u64, align: u64| {
        let mut h = [0u8; 56];
        h[0..4].copy_from_slice(&kind.to_le_bytes());
        h[4..8].copy_from_slice(&flags.to_le_bytes());
        for (at, value) in [(8, offset), (16, address), (24, address), (32, file), (40, memory), (48, align)] {
            h[at..at + 8].copy_from_slice(&value.to_le_bytes());
        }
        h
    };
    let mut list: Vec<[u8; 56]> = placed.iter().map(|&(address, at, file, memory, flags, align)| header(PT_LOAD, flags, at, address, file, memory, align)).collect();
    for object in &objects {
        let Some((address, size)) = object.relro else { continue };
        let address = object.base + address;
        let at = placed
            .iter()
            .find(|&&(start, _, file, memory, _, _)| start <= address && address < start + file.max(memory))
            .map(|&(start, at, _, _, _, _)| at + address - start)
            .ok_or_else(|| format!("{}: its RELRO is in no segment", object.name))?;
        list.push(header(PT_GNU_RELRO, 4, at, address, size, size, 1));
    }
    for (object, at) in objects.iter().zip(&tls_at) {
        let (Some(t), Some(at)) = (&object.tls, at) else { continue };
        let address = object.base + t.address;
        // (.tbss alone: no bytes to copy, and nowhere they need be.)
        let in_file = if t.file_size == 0 {
            0
        } else {
            placed
                .iter()
                .find(|&&(start, _, file, _, _, _)| start <= address && address + t.file_size <= start + file)
                .map(|&(start, offset, _, _, _, _)| offset + address - start)
                .ok_or_else(|| format!("{}: its thread-locals' template is in no segment", object.name))?
        };
        let mut h = header(PT_TAAJ_LATE_TLS, 4, in_file, address, t.file_size, t.memory_size, t.align.max(1));
        h[24..32].copy_from_slice(&(*at as u64).to_le_bytes());
        list.push(h);
    }
    list.push(header(PT_GNU_RELRO, 4, arrays_at, arrays, arrays_size, arrays_size, 1));
    let (init_bytes, fini_bytes) = (init.len() as u64 * 8, fini.len() as u64 * 8);
    list.push(header(PT_TAAJ_INIT_ARRAY, 4, arrays_at, arrays, init_bytes, init_bytes, 8));
    list.push(header(PT_TAAJ_FINI_ARRAY, 4, arrays_at + init_bytes, arrays + init_bytes, fini_bytes, fini_bytes, 8));
    list.push(header(PT_TAAJ_OBJECTS, 4, table_at, table, table_size, table_size, 8));
    // The .dynamic alone, as a start image's (`link`).
    list.push(header(PT_DYNAMIC, 4, dynamic_at, dynamic, DYNAMIC_ENTRIES, DYNAMIC_ENTRIES, 8));
    debug_assert!(list.len() <= headers);
    // The ELF header: the asked library's, position-independent, with no
    // entry and the new table.
    bytes[..64].copy_from_slice(&file[..64]);
    bytes[16..18].copy_from_slice(&ET_DYN.to_le_bytes());
    bytes[24..32].copy_from_slice(&0u64.to_le_bytes());
    bytes[32..40].copy_from_slice(&64u64.to_le_bytes());
    bytes[40..48].copy_from_slice(&0u64.to_le_bytes());
    bytes[54..56].copy_from_slice(&56u16.to_le_bytes());
    bytes[56..58].copy_from_slice(&(list.len() as u16).to_le_bytes());
    bytes[58..64].copy_from_slice(&[64, 0, 0, 0, 0, 0]);
    for (n, h) in list.iter().enumerate() {
        bytes[64 + n * 56..64 + (n + 1) * 56].copy_from_slice(h);
    }
    Ok(LateImage {
        bytes,
        libraries: objects.iter().map(|o| (o.name.clone(), o.base)).collect(),
        relative: relative.len(),
        foreign: foreign.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    const LIBRARY: &str = r#"
int counter = 40;
int *counter_at = &counter;
extern int from_program;
extern int nobody __attribute__((weak));
int lib_add(int x) { return x + counter + from_program; }
int *lib_weak(void) { return &nobody; }
"#;
    const PROGRAM: &str = r#"
extern int lib_add(int);
extern int *lib_weak(void);
extern int *counter_at;
int from_program = 2;
int (*function)(int) = lib_add;
int compute(void) { return function(0) + *counter_at - 40 + (lib_weak() == 0 ? 0 : 1000); }
void _start(void) { for (;;) {} }
"#;
    /// A second library of the same name, without lib_add.
    const OTHER: &str = "int counter = 1; int *counter_at = &counter; int lib_weak;\n";

    /// A directory of its own for one test, under the system's.
    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("imaged-link-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A host tool, run in `dir`: None if the host has none (the tests
    /// that need it then say so, and pass).
    fn run(dir: &Path, tool: &str, arguments: &[&str]) -> Option<()> {
        let status = Command::new(tool).current_dir(dir).args(arguments).status().ok()?;
        assert!(status.success(), "{tool} {arguments:?} failed");
        Some(())
    }

    /// The library and the program, built for `triple`: compiled by
    /// clang, linked by ld.lld itself - the bare-metal driver passes
    /// neither -shared nor -pie on.
    fn build(name: &str, triple: &str) -> Option<(PathBuf, Vec<u8>, Vec<u8>, Vec<u8>)> {
        build_with(name, triple, "", "")
    }

    /// `build`, with more C in the library and in the program.
    fn build_with(name: &str, triple: &str, more_library: &str, more_program: &str) -> Option<(PathBuf, Vec<u8>, Vec<u8>, Vec<u8>)> {
        let dir = scratch(name);
        std::fs::write(dir.join("lib.c"), format!("{LIBRARY}\n{more_library}")).unwrap();
        std::fs::write(dir.join("other.c"), OTHER).unwrap();
        std::fs::write(dir.join("main.c"), format!("{PROGRAM}\n{more_program}")).unwrap();
        let target = format!("--target={triple}");
        for (source, model) in [("lib.c", "-fPIC"), ("other.c", "-fPIC"), ("main.c", "-fPIE")] {
            run(&dir, "clang", &[&target, "-O2", "-ffreestanding", "-fno-plt", "-funwind-tables", model, "-c", source])?;
        }
        // With the index of their unwinding tables (PT_GNU_EH_FRAME), as
        // libc.so and dynamic programs are linked (shlib-6).
        for (object, output) in [("lib.o", "libtest.so"), ("other.o", "other.so")] {
            run(&dir, "ld.lld", &["-shared", "-z", "now", "-z", "undefs", "--eh-frame-hdr", "-soname", "libtest.so", object, "-o", output])?;
        }
        run(&dir, "ld.lld", &["-pie", "-z", "now", "--eh-frame-hdr", "--export-dynamic", "-e", "_start", "main.o", "libtest.so", "-o", "program"])?;
        let read = |file: &str| std::fs::read(dir.join(file)).unwrap();
        Some((dir.clone(), read("program"), read("libtest.so"), read("other.so")))
    }

    /// What the kernel's loader does with an image, at `base`: its
    /// segments copied into memory, its RELATIVE relocations written.
    /// The memory, from address 0 of the image.
    fn load(image: &[u8], base: u64) -> Vec<u8> {
        let count = u16::from_le_bytes([image[56], image[57]]) as usize;
        let header = |n: usize, at: usize| u64::from_le_bytes(image[64 + n * 56 + at..64 + n * 56 + at + 8].try_into().unwrap());
        let kind = |n: usize| u32::from_le_bytes(image[64 + n * 56..64 + n * 56 + 4].try_into().unwrap());
        let end = (0..count).filter(|&n| kind(n) == PT_LOAD).map(|n| header(n, 16) + header(n, 40)).max().unwrap();
        let mut memory = vec![0u8; end as usize];
        for n in (0..count).filter(|&n| kind(n) == PT_LOAD) {
            let (offset, address, size) = (header(n, 8) as usize, header(n, 16) as usize, header(n, 32) as usize);
            memory[address..address + size].copy_from_slice(&image[offset..offset + size]);
        }
        let dynamic = (0..count).find(|&n| kind(n) == PT_DYNAMIC).expect("a PT_DYNAMIC");
        let at = header(dynamic, 16) as usize;
        let word = |memory: &[u8], at: usize| u64::from_le_bytes(memory[at..at + 8].try_into().unwrap());
        let (table, size) = (word(&memory, at + 8) as usize, word(&memory, at + 24) as usize);
        for r in (table..table + size).step_by(24) {
            let (place, addend) = (word(&memory, r) as usize, word(&memory, r + 16));
            memory[place..place + 8].copy_from_slice(&(base + addend).to_le_bytes());
        }
        memory
    }

    /// The value of `name` in the program's own symbols.
    fn symbol(file: &[u8], name: &str) -> u64 {
        let object = Object::read("/program", file, None, true).unwrap();
        object.symbols.iter().find(|s| s.name == name && s.defined).unwrap_or_else(|| panic!("no {name}")).value
    }

    fn no_float_check(_: &[u8]) -> Option<&'static str> {
        None
    }

    /// j29-paged-2: linked with the program and its library both paged,
    /// the image's bytes are link's, but for whole read-only pages left
    /// as zeroes - each one the file's own page, at the same place within
    /// a page - and nothing else differs.
    fn paged_on(name: &str, triple: &str) {
        // Constants of several pages in both, so that each has whole
        // read-only pages.
        let big = |name: &str| format!("__attribute__((used)) const unsigned long {name}[4096] = {{ [0 ... 4095] = 0x5a5a5a5a5a5a5a5a }};");
        let Some((_, program, library, _)) = build_with(name, triple, &big("library_table"), &big("program_table")) else {
            eprintln!("no clang: {name} not checked");
            return;
        };
        let find = |n: &str| (n == "libtest.so").then_some(&library[..]);
        let whole = link("/program", &program, find, no_float_check).unwrap();
        let paged = link_paged("/program", &program, find, no_float_check, |_| true, PAGE).unwrap();
        assert!(whole.from_files.is_empty(), "link pages nothing");
        assert!(paged.from_files.iter().any(|f| f.0 == 0), "some of the program's pages left out: {:x?}", paged.from_files);
        assert!(paged.from_files.iter().any(|f| f.0 == 1), "some of the library's pages left out: {:x?}", paged.from_files);
        assert_eq!(paged.bytes.len(), whole.bytes.len());
        let mut rebuilt = paged.bytes.clone();
        for &(object, at, from, bytes) in &paged.from_files {
            assert_eq!(at % PAGE, 0, "whole pages");
            assert_eq!(bytes % PAGE, 0);
            assert_eq!(at.abs_diff(from) % PAGE, 0, "at the same place within a page as in the file");
            let (at, from, bytes) = (at as usize, from as usize, bytes as usize);
            assert!(paged.bytes[at..at + bytes].iter().all(|&b| b == 0), "left as zeroes");
            let file = if object == 0 { &program } else { &library };
            rebuilt[at..at + bytes].copy_from_slice(&file[from..from + bytes]);
        }
        assert!(rebuilt == whole.bytes, "the image, with the files' pages put back, is link's");
        assert_eq!(paged.from_libraries, whole.from_libraries);
        assert_eq!(paged.relocations, whole.relocations);
        // Only the library paged: none of the program's pages left out.
        let library_only = link_paged("/program", &program, find, no_float_check, |n| n.is_some(), PAGE).unwrap();
        assert!(library_only.from_files.iter().all(|f| f.0 == 1));
        assert!(!library_only.from_files.is_empty());
    }

    #[test]
    fn a_paged_link_leaves_only_the_files_pages_out_on_x86_64() {
        paged_on("paged-x86_64", "x86_64-unknown-none-elf");
    }

    #[test]
    fn a_paged_link_leaves_only_the_files_pages_out_on_aarch64() {
        paged_on("paged-aarch64", "aarch64-unknown-none-elf");
    }

    #[test]
    fn a_page_written_into_is_filled_from_its_file_first() {
        let big = "__attribute__((used)) const unsigned long library_table[4096] = { [0 ... 4095] = 0x5a5a5a5a5a5a5a5a };";
        let Some((_, _, library, _)) = build_with("unskip", "x86_64-unknown-none-elf", big, "") else {
            eprintln!("no clang: unskip not checked");
            return;
        };
        let objects = [Object::read("libtest.so", &library, None, false).unwrap()];
        let length = (library.len() as u64).next_multiple_of(PAGE) as usize;
        assert!(library.len() >= 3 * PAGE as usize, "libtest.so with its table is past 3 pages");
        let mut bytes = vec![0u8; length];
        // Pages 1 and 2 of the library left out, at the same place.
        let skipped = [Skipped { object: 0, at: PAGE, from: PAGE, bytes: 2 * PAGE }];
        let mut filled = alloc::collections::BTreeSet::new();
        unskip(&mut bytes, &skipped, &mut filled, &objects, PAGE + 100, 8, PAGE);
        assert_eq!(filled.iter().copied().collect::<Vec<_>>(), [PAGE], "the page written into, only");
        assert!(library[PAGE as usize..2 * PAGE as usize].iter().any(|&b| b != 0), "a page of the library that is not all zeroes");
        assert_eq!(&bytes[PAGE as usize..2 * PAGE as usize], &library[PAGE as usize..2 * PAGE as usize]);
        assert!(bytes[2 * PAGE as usize..3 * PAGE as usize].iter().all(|&b| b == 0), "the next page still left out");
        // A word across the two pages fills both; outside, nothing.
        unskip(&mut bytes, &skipped, &mut filled, &objects, 3 * PAGE - 4, 8, PAGE);
        assert_eq!(filled.len(), 2);
        unskip(&mut bytes, &skipped, &mut filled, &objects, 0, 8, PAGE);
        assert_eq!(filled.len(), 2, "page 0 was never left out");
    }

    #[test]
    fn pages_filled_are_not_left_out() {
        // Two segments left out: the program's pages 2-5 (its file's 2-5)
        // and a library's at 16-17 (its file's 1-2). Page 3 was written
        // into, so filled.
        let skipped = [Skipped { object: 0, at: 2 * PAGE, from: 2 * PAGE, bytes: 4 * PAGE }, Skipped { object: 1, at: 16 * PAGE, from: PAGE, bytes: 2 * PAGE }];
        let filled: alloc::collections::BTreeSet<u64> = [3 * PAGE].into_iter().collect();
        assert_eq!(
            left_out(&skipped, &filled, PAGE),
            [(0, 2 * PAGE, 2 * PAGE, PAGE), (0, 4 * PAGE, 4 * PAGE, 2 * PAGE), (1, 16 * PAGE, PAGE, 2 * PAGE)],
            "runs broken at the filled page, never joined across objects"
        );
        assert_eq!(left_out(&skipped, &alloc::collections::BTreeSet::new(), PAGE).len(), 2);
    }

    fn links_on(name: &str, triple: &str) {
        let Some((dir, program, library, _)) = build(name, triple) else {
            eprintln!("no clang: {name} not checked");
            return;
        };
        let image = link("/program", &program, |n| (n == "libtest.so").then_some(&library[..]), no_float_check).unwrap();
        assert_eq!(image.libraries.len(), 1);
        let (_, library_base) = image.libraries[0];
        assert_eq!(library_base % SPACING, 0, "64 KiB apart");
        // Every relocation is RELATIVE now, and the image asks for no
        // library: the kernel's loader takes it.
        let object = Object::read("/image", &image.bytes, None, true).unwrap();
        assert!(object.needed.is_empty());
        assert!(object.relocations.iter().all(|r| r.kind == Kind::Relative), "only RELATIVE");
        // Loaded at a random place, the pointer to lib_add points at it,
        // and the library's pointer to its counter at the counter.
        let base = 0x7_0000_0000;
        let memory = load(&image.bytes, base);
        let word = |at: u64| u64::from_le_bytes(memory[at as usize..at as usize + 8].try_into().unwrap());
        assert_eq!(word(symbol(&program, "function")), base + library_base + symbol(&library, "lib_add"));
        assert_eq!(word(library_base + symbol(&library, "counter_at")), base + library_base + symbol(&library, "counter"));
        // shlib-5: the library's RELRO is kept in the image, moved to
        // where the library is, for the kernel to map read-only.
        let lib = Object::read("libtest.so", &library, None, false).unwrap();
        let (address, size) = lib.relro.expect("lld gives a library a RELRO");
        let count = u16::from_le_bytes([image.bytes[56], image.bytes[57]]) as usize;
        let header = |n: usize, at: usize| u64::from_le_bytes(image.bytes[64 + n * 56 + at..64 + n * 56 + at + 8].try_into().unwrap());
        let kind = |n: usize| u32::from_le_bytes(image.bytes[64 + n * 56..64 + n * 56 + 4].try_into().unwrap());
        let relro: Vec<(u64, u64)> = (0..count).filter(|&n| kind(n) == PT_GNU_RELRO).map(|n| (header(n, 16), header(n, 40))).collect();
        assert!(relro.contains(&(library_base + address, size)), "the library's RELRO, moved: {relro:x?}");
        // Its file offset agrees with its address, as every header's.
        let n = (0..count).find(|&n| kind(n) == PT_GNU_RELRO && header(n, 16) == library_base + address).unwrap();
        let load = (0..count).find(|&m| kind(m) == PT_LOAD && header(m, 16) <= header(n, 16) && header(n, 16) < header(m, 16) + header(m, 40)).unwrap();
        assert_eq!(header(n, 8) - header(load, 8), header(n, 16) - header(load, 16));
        // shlib-6: the objects' table, read from the loaded image as
        // libc's dl_iterate_phdr reads it: each object's own headers,
        // and through them its unwinding index, where it is in memory.
        let objects_header = (0..count).find(|&n| kind(n) == PT_TAAJ_OBJECTS).expect("a table of the objects");
        let table = header(objects_header, 16); // as linked; loaded at base + it
        let at = |offset: u64| (table + offset) as usize;
        let read = |place: usize| u64::from_le_bytes(memory[place..place + 8].try_into().unwrap());
        assert_eq!(read(at(0)), table, "the table knows where it was linked");
        assert_eq!(read(at(8)), 2, "the program and libtest.so");
        for (n, (name, file, base)) in [("/program", &program, 0u64), ("libtest.so", &library, library_base)].into_iter().enumerate() {
            let entry = at(16 + 32 * n as u64);
            let name_at = at(read(entry));
            assert_eq!(&memory[name_at..name_at + name.len() + 1], format!("{name}\0").as_bytes());
            let (headers, count, object_base) = (at(read(entry + 8)), read(entry + 16) as usize, read(entry + 24));
            assert_eq!(object_base, base, "{name}'s base");
            assert_eq!(count, u16::from_le_bytes([file[56], file[57]]) as usize, "{name}: all its headers");
            let own = |h: usize, field: usize| u64::from_le_bytes(memory[headers + h * 56 + field..headers + h * 56 + field + 8].try_into().unwrap());
            let eh = (0..count).find(|&h| u32::from_le_bytes(memory[headers + h * 56..headers + h * 56 + 4].try_into().unwrap()) == PT_GNU_EH_FRAME).expect("an unwinding index");
            // dlpi_addr + p_vaddr: the index, as in its file, in memory.
            let (offset, size) = (own(eh, 8) as usize, own(eh, 32) as usize);
            let there = (object_base + own(eh, 16)) as usize;
            assert_eq!(&memory[there..there + size], &file[offset..offset + size], "{name}'s .eh_frame_hdr in place");
        }
        // shlib-7: dlsym's and dladdr's reading, on the loaded image -
        // each object's .dynsym through its own headers in the table.
        let object = |n: u64| {
            let entry = at(16 + 32 * n);
            symbols::Object { bias: memory.as_ptr() as usize + read(entry + 24) as usize, phdr: memory[at(read(entry + 8))..].as_ptr(), phnum: read(entry + 16) as usize }
        };
        let (program_object, library_object) = (object(0), object(1));
        let in_memory = |address: u64| memory.as_ptr() as usize + address as usize;
        // SAFETY: both objects are in `memory`, laid out as their headers say.
        unsafe {
            let library_tables = library_object.tables().expect("libtest.so's tables");
            let add = library_tables.lookup(b"lib_add").expect("lib_add in libtest.so");
            assert_eq!(add.address, in_memory(library_base + symbol(&library, "lib_add")));
            let program_tables = program_object.tables().expect("the program's tables (--export-dynamic)");
            assert_eq!(program_tables.lookup(b"lib_add").map(|f| f.address), Err(symbols::Missing::NotFound), "the program only uses it");
            let from_program = program_tables.lookup(b"from_program").expect("the program's own, exported");
            assert_eq!(from_program.address, in_memory(symbol(&program, "from_program")));
            // dladdr: an address in lib_add is libtest.so's, and lib_add.
            assert!(library_object.contains(add.address + 1) && !program_object.contains(add.address));
            let near = library_tables.nearest(add.address + 1).expect("a symbol");
            assert_eq!(core::ffi::CStr::from_ptr(near.name.cast()).to_bytes(), b"lib_add");
            let mut needed = Vec::new();
            program_tables.needed(|name| needed.push(name.to_vec()));
            assert_eq!(needed, [b"libtest.so".to_vec()], "dlopen's dependency order starts here");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    // ---- Constructors and destructors of every object (shlib-4) ---------

    #[test]
    fn libraries_construct_before_whoever_needs_them_and_destruct_after() {
        // Three objects: the program (0) needs library 1, which needs 2.
        // Each: DT_INIT 10*o+1, its init array 10*o+2.., DT_FINI 10*o+5,
        // its fini array 10*o+6..; library 1 has a "none" (0) and a -1.
        let entries = |o: usize| (Some(100 * o as u64 + 1), 2, Some(100 * o as u64 + 5), 2);
        let value = |o: usize, init: bool, n: u64| match (o, n) {
            (1, 1) => if init { 0 } else { u64::MAX },
            _ => 100 * o as u64 + if init { 2 } else { 6 } + n,
        };
        let (init, fini) = ordered_arrays(3, entries, value);
        // Library 2 first, then 1, then the program; DT_INIT first in each.
        assert_eq!(init, [201, 202, 203, 101, 102, 1, 2, 3]);
        // Laid out the same way; libc runs it from its end: the program's
        // array (3, 2) then its DT_FINI (1)... library 2's last.
        assert_eq!(fini, [205, 206, 207, 105, 106, 5, 6, 7]);
        let run: Vec<u64> = fini.iter().rev().copied().collect();
        assert_eq!(run, [7, 6, 5, 106, 105, 207, 206, 205]);
    }

    // (`step` volatile: clang would otherwise run b_ctor at compile time.)
    const CTOR_B: &str = "int b_order; static volatile int step; int next_step(void) { return ++step; } void b_init(void) { b_order = next_step(); } __attribute__((constructor)) static void b_ctor(void) { next_step(); } __attribute__((destructor)) static void b_dtor(void) {} void b_fini(void) {}\n";
    const CTOR_A: &str = "extern int next_step(void); int a_order; __attribute__((constructor)) static void a_ctor(void) { a_order = next_step(); } __attribute__((destructor)) static void a_dtor(void) {}\n";
    const CTOR_PROGRAM: &str = "extern int a_order; int p_order; extern int next_step(void); __attribute__((constructor)) static void p_ctor(void) { p_order = next_step(); } __attribute__((destructor)) static void p_dtor(void) {} void _start(void) { for (;;) {} }\n";

    /// A program needing liba.so, which needs libb.so: every constructor
    /// and destructor in the image's two arrays, by name, in order.
    fn constructors_on(name: &str, triple: &str) {
        let dir = scratch(name);
        std::fs::write(dir.join("b.c"), CTOR_B).unwrap();
        std::fs::write(dir.join("a.c"), CTOR_A).unwrap();
        std::fs::write(dir.join("main.c"), CTOR_PROGRAM).unwrap();
        let target = format!("--target={triple}");
        let built = (|| {
            for (source, kind) in [("a.c", "-fPIC"), ("b.c", "-fPIC"), ("main.c", "-fPIE")] {
                run(&dir, "clang", &[&target, "-O2", "-ffreestanding", "-fno-plt", kind, "-c", source])?;
            }
            run(&dir, "ld.lld", &["-shared", "-z", "now", "-soname", "libb.so", "-init", "b_init", "-fini", "b_fini", "b.o", "-o", "libb.so"])?;
            run(&dir, "ld.lld", &["-shared", "-z", "now", "-soname", "liba.so", "a.o", "libb.so", "-o", "liba.so"])?;
            run(&dir, "ld.lld", &["-pie", "-z", "now", "-e", "_start", "main.o", "liba.so", "libb.so", "-o", "program"])
        })();
        if built.is_none() {
            eprintln!("no clang: {name} not checked");
            return;
        }
        let read = |file: &str| std::fs::read(dir.join(file)).unwrap();
        let (program, a, b) = (read("program"), read("liba.so"), read("libb.so"));
        let image = link("/program", &program, |n| match n {
            "liba.so" => Some(&a[..]),
            "libb.so" => Some(&b[..]),
            _ => None,
        }, no_float_check)
        .unwrap();
        // Every function's address in the image, by name, from each
        // object's symbols (the static ones from .symtab: read here by
        // the host's tool, as imaged reads only the dynamic ones).
        let mut names: Vec<(u64, String)> = Vec::new();
        for (file, base) in [("program", 0), ("liba.so", image.libraries.iter().find(|l| l.0 == "liba.so").unwrap().1), ("libb.so", image.libraries.iter().find(|l| l.0 == "libb.so").unwrap().1)] {
            let out = Command::new("llvm-nm").arg(dir.join(file)).output();
            let Ok(out) = out else {
                eprintln!("no llvm-nm: {name} not checked");
                return;
            };
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let mut words = line.split_whitespace();
                let (Some(value), Some(_), Some(symbol)) = (words.next(), words.next(), words.next()) else { continue };
                if let Ok(value) = u64::from_str_radix(value, 16) {
                    names.push((base + value, symbol.to_string()));
                }
            }
        }
        let count = u16::from_le_bytes([image.bytes[56], image.bytes[57]]) as usize;
        let header = |n: usize, at: usize| u64::from_le_bytes(image.bytes[64 + n * 56 + at..64 + n * 56 + at + 8].try_into().unwrap());
        let kind = |n: usize| u32::from_le_bytes(image.bytes[64 + n * 56..64 + n * 56 + 4].try_into().unwrap());
        let base = 0x7_0000_0000;
        let memory = load(&image.bytes, base);
        let array = |wanted: u32| -> Vec<String> {
            let n = (0..count).find(|&n| kind(n) == wanted).expect("the array's header");
            let (address, size) = (header(n, 16), header(n, 40));
            (address..address + size)
                .step_by(8)
                .map(|at| {
                    let value = u64::from_le_bytes(memory[at as usize..at as usize + 8].try_into().unwrap()) - base;
                    names.iter().find(|(v, _)| *v == value).map_or(format!("{value:#x}"), |(_, s)| s.clone())
                })
                .collect()
        };
        assert_eq!(array(PT_TAAJ_INIT_ARRAY), ["b_init", "b_ctor", "a_ctor", "p_ctor"]);
        assert_eq!(array(PT_TAAJ_FINI_ARRAY), ["b_fini", "b_dtor", "a_dtor", "p_dtor"]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn every_objects_constructors_in_one_array_on_x86_64() {
        constructors_on("ctor-x86", "x86_64-unknown-none-elf");
    }

    #[test]
    fn every_objects_constructors_in_one_array_on_aarch64() {
        constructors_on("ctor-arm", "aarch64-unknown-none-elf");
    }

    // ---- Thread-local storage in several objects (shlib-3) ------------

    fn part(object: usize, bytes: &'static [u8], memory_size: u64, align: u64, address: u64) -> TlsPart<'static> {
        TlsPart { object, bytes, memory_size, align, address }
    }

    #[test]
    fn x86_64s_block_ends_with_the_programs_part_at_the_thread_pointer() {
        // The program: 12 bytes on 8 (lld put its variables 16 below the
        // thread pointer); two libraries, 5 bytes on 4 and 3 on 16.
        let program = part(0, &[1, 2, 3, 4], 12, 8, 0x1234);
        let libraries = [part(1, &[5, 6], 5, 4, 0), part(2, &[7], 3, 16, 0)];
        let c = combined_template(EM_X86_64, Some(program), &libraries, 3).unwrap();
        assert_eq!(c.align, 16);
        // Library 1 at 0, library 2 at 16, the program's 16 bytes last:
        // 19 + 16 rounded up to 16 is 48, the program at 32.
        assert_eq!(c.offsets, [Some(32), Some(0), Some(16)]);
        assert_eq!(c.memory_size, 48);
        // So the program's variables are where lld said: 16 below.
        let tls = Tls { offsets: c.offsets.clone(), address: 0, file_size: 0, memory_size: c.memory_size, align: c.align };
        assert_eq!(tls.from_thread(EM_X86_64, 32) as i64, -16);
        // Every part's bytes at its offset, zeroes between.
        assert_eq!(&c.template[..2], &[5, 6]);
        assert_eq!(c.template[16], 7);
        assert_eq!(&c.template[32..36], &[1, 2, 3, 4]);
        assert_eq!(c.template.len(), 36);
    }

    #[test]
    fn aarch64s_block_starts_with_the_programs_part_where_its_address_put_it() {
        // The program's template at 0x440de0, on 64: libc and lld put the
        // block 16 + (0x440de0 - 16) mod 64 = 32 after the thread pointer.
        let program = part(0, &[1, 2], 8, 64, 0x440de0);
        let libraries = [part(1, &[3], 4, 16, 0), part(2, &[], 40, 32, 0)];
        let c = combined_template(EM_AARCH64, Some(program), &libraries, 3).unwrap();
        assert_eq!(c.align, 64);
        // The template's address must give 32 again: 32 within 64.
        assert_eq!(c.address_in_align, 32);
        let tls = Tls { offsets: c.offsets.clone(), address: 0x10000 + c.address_in_align, file_size: 0, memory_size: c.memory_size, align: c.align };
        assert_eq!(tls.from_thread(EM_AARCH64, 0), 32, "the program's variables where lld put them");
        // Each library on its alignment in memory (32 + offset): 16 and 32.
        assert_eq!(c.offsets, [Some(0), Some(16), Some(32)]);
        assert_eq!((32 + 16) % 16, 0);
        assert_eq!((32 + 32) % 32, 0);
        assert_eq!(c.memory_size, 72);
        assert_eq!(c.template, [1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3]);
    }

    #[test]
    fn libraries_alone_share_a_block_and_nonsense_is_refused() {
        let libraries = [part(1, &[9], 1, 1, 0), part(2, &[8], 8, 8, 0)];
        let c = combined_template(EM_AARCH64, None, &libraries, 3).unwrap();
        assert_eq!(c.offsets, [None, Some(0), Some(8)]);
        assert_eq!(c.address_in_align, 16 & 7);
        let c = combined_template(EM_X86_64, None, &libraries, 3).unwrap();
        assert_eq!((c.offsets[1], c.offsets[2], c.memory_size), (Some(0), Some(8), 16));
        assert!(combined_template(EM_X86_64, None, &[part(1, &[1, 2], 1, 1, 0)], 2).is_err(), "more bytes than its size");
        assert!(combined_template(EM_X86_64, None, &[part(1, &[], 1, 3, 0)], 2).is_err(), "an alignment of 3");
    }

    const TLS_LIBRARY: &str = "__thread int a_value = 7; __thread int a_zero; int *a_at(void) { return &a_value; } int *a_zero_at(void) { return &a_zero; }\n";
    const TLS_OTHER: &str = "__thread long b_value = 9; long *b_at(void) { return &b_value; } void __taaj_tlsdesc_static(void) {}\n";
    const TLS_PROGRAM: &str = "extern int *a_at(void); extern long *b_at(void); __thread int p_value = 5; int sum(void) { return *a_at() + (int)*b_at() + p_value; } void _start(void) { for (;;) {} }\n";

    /// Three objects with thread-locals linked into one image; each
    /// library's thread-local reached through what imaged wrote (a GOT
    /// word on x86_64, built initial-exec; a TLS descriptor on AArch64,
    /// clang's default there) lands on its own initial value in the
    /// block libc makes from the image's PT_TLS.
    fn thread_locals_on(name: &str, triple: &str, machine: u16) {
        let dir = scratch(name);
        std::fs::write(dir.join("a.c"), TLS_LIBRARY).unwrap();
        std::fs::write(dir.join("b.c"), TLS_OTHER).unwrap();
        std::fs::write(dir.join("main.c"), TLS_PROGRAM).unwrap();
        let target = format!("--target={triple}");
        let model = if machine == EM_X86_64 { "-ftls-model=initial-exec" } else { "-ftls-model=global-dynamic" };
        let built = (|| {
            for (source, kind) in [("a.c", "-fPIC"), ("b.c", "-fPIC"), ("main.c", "-fPIE")] {
                run(&dir, "clang", &[&target, "-O2", "-ffreestanding", "-fno-plt", kind, model, "-c", source])?;
            }
            run(&dir, "ld.lld", &["-shared", "-z", "now", "-soname", "liba.so", "a.o", "-o", "liba.so"])?;
            run(&dir, "ld.lld", &["-shared", "-z", "now", "-soname", "libb.so", "b.o", "-o", "libb.so"])?;
            run(&dir, "ld.lld", &["-pie", "-z", "now", "-e", "_start", "main.o", "liba.so", "libb.so", "-o", "program"])
        })();
        if built.is_none() {
            eprintln!("no clang: {name} not checked");
            return;
        }
        let read = |file: &str| std::fs::read(dir.join(file)).unwrap();
        let (program, a, b) = (read("program"), read("liba.so"), read("libb.so"));
        let image = link("/program", &program, |n| match n {
            "liba.so" => Some(&a[..]),
            "libb.so" => Some(&b[..]),
            _ => None,
        }, no_float_check)
        .unwrap();
        // The image's one PT_TLS.
        let count = u16::from_le_bytes([image.bytes[56], image.bytes[57]]) as usize;
        let header = |n: usize, at: usize| u64::from_le_bytes(image.bytes[64 + n * 56 + at..64 + n * 56 + at + 8].try_into().unwrap());
        let kind = |n: usize| u32::from_le_bytes(image.bytes[64 + n * 56..64 + n * 56 + 4].try_into().unwrap());
        let tls: Vec<usize> = (0..count).filter(|&n| kind(n) == PT_TLS).collect();
        assert_eq!(tls.len(), 1, "one PT_TLS");
        let (offset, address, file_size, memory_size, align) = (header(tls[0], 8), header(tls[0], 16), header(tls[0], 32), header(tls[0], 40), header(tls[0], 48));
        // A thread's block, as libc makes it: the template, then zeroes.
        let mut block = image.bytes[offset as usize..(offset + file_size) as usize].to_vec();
        block.resize(memory_size as usize, 0);
        // Where the block starts from the thread pointer (libc's
        // area_layout).
        let start: i64 = if machine == EM_X86_64 { -(memory_size.next_multiple_of(align) as i64) } else { (16 + (address.wrapping_sub(16) & (align - 1))) as i64 };
        let value_at = |from_thread: u64, size: usize| -> u64 {
            let at = (from_thread as i64 - start) as usize;
            let mut word = [0u8; 8];
            word[..size].copy_from_slice(&block[at..at + size]);
            u64::from_le_bytes(word)
        };
        // The program's own, where lld put it: its value 5 is in the block.
        assert!(block.windows(4).any(|w| w == 5i32.to_le_bytes()), "the program's initial value");
        // What imaged wrote for each library's thread-local.
        let base = 0x7_0000_0000;
        let memory = load(&image.bytes, base);
        let word = |at: u64| u64::from_le_bytes(memory[at as usize..at as usize + 8].try_into().unwrap());
        let mut checked = 0;
        for (n, (library, file)) in image.libraries.iter().zip([&a, &b]).enumerate() {
            let object = Object::read(&library.0, file, None, false).unwrap();
            let library_base = library.1;
            for r in &object.relocations {
                let place = library_base + r.offset;
                let symbol = &object.symbols[r.symbol];
                let expected: u64 = match symbol.name { "a_value" => 7, "b_value" => 9, "a_zero" => 0, _ => continue };
                let size = if symbol.name == "b_value" { 8 } else { 4 };
                match r.kind {
                    Kind::TlsFromThread => assert_eq!(value_at(word(place), size), expected, "{}'s {} (GOT)", library.0, symbol.name),
                    Kind::TlsDescriptor => {
                        assert_eq!(value_at(word(place + 8), size), expected, "{}'s {} (descriptor)", library.0, symbol.name);
                        let (_, b_base) = image.libraries[1];
                        let resolver = Object::read("libb.so", &b, None, false).unwrap().symbols.iter().find(|s| s.name == TLSDESC_RESOLVER && s.defined).unwrap().value;
                        assert_eq!(word(place), base + b_base + resolver, "the descriptor calls the resolver, where it was loaded");
                    }
                    Kind::TlsModule => assert_eq!(word(place), 1),
                    Kind::TlsOffset => assert_eq!(value_at((word(place) as i64 + start) as u64, size), expected),
                    _ => continue,
                }
                checked += 1;
            }
            let _ = n;
        }
        assert!(checked >= 2, "no thread-local relocation checked ({checked})");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn thread_locals_of_several_objects_make_one_block_on_x86_64() {
        thread_locals_on("tls-x86", "x86_64-unknown-none-elf", EM_X86_64);
    }

    #[test]
    fn thread_locals_of_several_objects_make_one_block_on_aarch64() {
        thread_locals_on("tls-arm", "aarch64-unknown-none-elf", EM_AARCH64);
    }

    #[test]
    fn a_program_and_its_library_become_one_image_on_x86_64() {
        links_on("x86", "x86_64-unknown-none-elf");
    }

    #[test]
    fn a_program_and_its_library_become_one_image_on_aarch64() {
        links_on("arm", "aarch64-unknown-none-elf");
    }

    /// An image with more relocations than a .dynamic of 64 KiB could
    /// hold beside them (k216-shared-7): its PT_DYNAMIC is the four
    /// entries alone, within the kernel's limit (elf.rs's DYNAMIC_MAX),
    /// and DT_RELA and DT_RELASZ there name every relocation, in a
    /// segment of the image. The old PT_DYNAMIC, entries and table, was
    /// 140 KiB for a C++ program with libc++.so, and the kernel refused it.
    #[test]
    fn an_image_with_many_relocations_has_a_dynamic_the_kernel_reads() {
        const WORDS: usize = 4000;
        const KERNEL_DYNAMIC_MAX: u64 = 64 << 10;
        let dir = scratch("many");
        let mut program = String::from("void _start(void) { for (;;) {} }\nextern int shared;\nint *to_shared = &shared;\n");
        for n in 0..WORDS {
            program.push_str(&format!("int data{n} = {n}; int *at{n} = &data{n};\n"));
        }
        std::fs::write(dir.join("many.c"), program).unwrap();
        std::fs::write(dir.join("lib.c"), "int shared = 1;\n").unwrap();
        let target = "--target=x86_64-unknown-none-elf";
        let built = run(&dir, "clang", &[target, "-O2", "-ffreestanding", "-fPIE", "-c", "many.c"])
            .and_then(|_| run(&dir, "clang", &[target, "-O2", "-ffreestanding", "-fPIC", "-c", "lib.c"]))
            .and_then(|_| run(&dir, "ld.lld", &["-shared", "-z", "now", "-soname", "libtest.so", "lib.o", "-o", "libtest.so"]))
            .and_then(|_| run(&dir, "ld.lld", &["-pie", "-z", "now", "-e", "_start", "many.o", "libtest.so", "-o", "program"]));
        if built.is_none() {
            eprintln!("no clang or ld.lld: not tested");
            return;
        }
        let (program, library) = (std::fs::read(dir.join("program")).unwrap(), std::fs::read(dir.join("libtest.so")).unwrap());
        let image = link("/program", &program, |n| (n == "libtest.so").then_some(&library[..]), no_float_check).unwrap();
        assert!(image.relocations >= WORDS, "{} relocations", image.relocations);
        let bytes = &image.bytes;
        let word = |at: usize| u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
        let count = u16::from_le_bytes([bytes[56], bytes[57]]) as usize;
        let header = |n: usize, at: usize| word(64 + n * 56 + at);
        let kind = |n: usize| u32::from_le_bytes(bytes[64 + n * 56..64 + n * 56 + 4].try_into().unwrap());
        let dynamic = (0..count).find(|&n| kind(n) == PT_DYNAMIC).expect("a PT_DYNAMIC");
        assert_eq!(header(dynamic, 32), DYNAMIC_ENTRIES, "PT_DYNAMIC's size in the file");
        assert!(header(dynamic, 32) <= KERNEL_DYNAMIC_MAX);
        // Its entries, read where the file has them: the table they name
        // lies whole in a PT_LOAD, and holds every relocation.
        let at = header(dynamic, 8) as usize;
        assert_eq!((word(at), word(at + 16), word(at + 32), word(at + 48)), (DT_RELA, DT_RELASZ, DT_RELAENT, DT_NULL));
        let (table, size) = (word(at + 8), word(at + 24));
        assert_eq!(size, image.relocations as u64 * 24);
        assert!((0..count).any(|n| kind(n) == PT_LOAD && header(n, 16) <= table && table + size <= header(n, 16) + header(n, 32)),
            "the table at {table:#x} is in no segment");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// On an x86_64 host, the image is run: loaded as the kernel loads
    /// it, `compute` called - 42 from the library's code and data, the
    /// program's own variable, and a weak symbol nobody has.
    #[cfg(all(target_arch = "x86_64", target_os = "linux"))]
    #[test]
    fn the_image_runs() {
        extern "C" {
            fn mmap(address: *mut u8, length: usize, protection: i32, flags: i32, fd: i32, offset: i64) -> *mut u8;
        }
        let Some((dir, program, library, _)) = build("run", "x86_64-unknown-none-elf") else {
            eprintln!("no clang: the image is not run");
            return;
        };
        let image = link("/program", &program, |n| (n == "libtest.so").then_some(&library[..]), no_float_check).unwrap();
        // SAFETY: a fresh anonymous mapping, readable, writable and
        // executable (this test's alone), as long as the image's memory.
        let length = load(&image.bytes, 0).len();
        let place = unsafe { mmap(core::ptr::null_mut(), length, 7, 0x22, -1, 0) };
        assert!(!place.is_null() && place as isize != -1, "mmap");
        let memory = load(&image.bytes, place as u64);
        // SAFETY: the mapping is `length` bytes; the image's code is
        // freestanding and calls only into itself.
        let result = unsafe {
            core::ptr::copy_nonoverlapping(memory.as_ptr(), place, length);
            let compute: extern "C" fn() -> i32 = core::mem::transmute(place.add(symbol(&program, "compute") as usize));
            compute()
        };
        assert_eq!(result, 42);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn what_cannot_be_linked_is_refused_with_why() {
        let Some((dir, program, library, other)) = build("refused", "x86_64-unknown-none-elf") else {
            eprintln!("no clang: refusals not checked");
            return;
        };
        let why = |found: Option<&[u8]>, check: fn(&[u8]) -> Option<&'static str>| link("/program", &program, |_| found, check).err().unwrap();
        assert!(why(None, no_float_check).contains("libtest.so is not in /system/lib"));
        assert!(why(Some(&other), no_float_check).contains("lib_add, which none of its libraries has"));
        assert!(why(Some(&library), |_| Some("built soft float")).contains("its library libtest.so: built soft float"));
        assert!(link("/program", b"\x7fELF", |_| None, no_float_check).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// What linking ahead of time costs, on the host: a library of
    /// FUNCTIONS functions and data words, and a program calling every
    /// one through a pointer - libc's size in symbols. Run by hand:
    /// `make libc-test` builds this file's tests; then
    /// `libc/target/imaged-link-test --ignored --nocapture`.
    #[test]
    #[ignore]
    fn the_cost_of_linking_a_big_library() {
        const FUNCTIONS: usize = 2000;
        let dir = scratch("cost");
        let mut library = String::new();
        let mut program = String::from("void _start(void) { for (;;) {} }\n");
        for n in 0..FUNCTIONS {
            library.push_str(&format!("int data{n} = {n}; int *at{n} = &data{n}; int f{n}(int x) {{ return x + data{n}; }}\n"));
            program.push_str(&format!("extern int f{n}(int); int (*p{n})(int) = f{n};\n"));
        }
        std::fs::write(dir.join("big.c"), library).unwrap();
        std::fs::write(dir.join("main.c"), program).unwrap();
        let target = "--target=x86_64-unknown-none-elf";
        let built = run(&dir, "clang", &[target, "-O2", "-ffreestanding", "-fPIC", "-c", "big.c"])
            .and_then(|_| run(&dir, "clang", &[target, "-O2", "-ffreestanding", "-fPIE", "-c", "main.c"]))
            .and_then(|_| run(&dir, "ld.lld", &["-shared", "-z", "now", "-soname", "libbig.so", "big.o", "-o", "libbig.so"]))
            .and_then(|_| run(&dir, "ld.lld", &["-pie", "-z", "now", "-e", "_start", "main.o", "libbig.so", "-o", "program"]));
        if built.is_none() {
            eprintln!("no clang: not measured");
            return;
        }
        let (program, library) = (std::fs::read(dir.join("program")).unwrap(), std::fs::read(dir.join("libbig.so")).unwrap());
        let started = std::time::Instant::now();
        for _ in 0..21 {
            Object::read("libbig.so", &library, None, false).unwrap();
        }
        eprintln!("reading the library: {} us each", started.elapsed().as_micros() / 21);
        let mut times = Vec::new();
        let mut image = None;
        for _ in 0..21 {
            let started = std::time::Instant::now();
            image = Some(link("/program", &program, |_| Some(&library[..]), no_float_check).unwrap());
            times.push(started.elapsed().as_micros());
        }
        times.sort_unstable();
        let image = image.unwrap();
        eprintln!(
            "linked a program ({} bytes) with a library of {FUNCTIONS} functions ({} bytes): {} bytes, {} relocations, median {} us, worst {} us",
            program.len(),
            library.len(),
            image.bytes.len(),
            image.relocations,
            times[times.len() / 2],
            times[times.len() - 1]
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A program and its libraries named by the caller, linked as imaged
    /// would, and timed: for libc.so and the programs built with it.
    ///   TAAJ_LINK_PROGRAM=build/c/dynchello TAAJ_LINK_LIBRARIES=build/c \
    ///     libc/target/imaged-link-test link_these --ignored --nocapture
    /// The libraries are looked for, by name, in TAAJ_LINK_LIBRARIES.
    #[test]
    #[ignore]
    fn link_these() {
        let Ok(path) = std::env::var("TAAJ_LINK_PROGRAM") else {
            eprintln!("TAAJ_LINK_PROGRAM not set: nothing linked");
            return;
        };
        let directory = PathBuf::from(std::env::var("TAAJ_LINK_LIBRARIES").unwrap_or_else(|_| ".".into()));
        let program = std::fs::read(&path).unwrap();
        // Read every library once, breadth first, as imaged does.
        let mut found: Vec<(String, Vec<u8>)> = Vec::new();
        let mut wanted = needed(&path, &program, true).unwrap();
        while !wanted.is_empty() {
            let name = wanted.remove(0);
            if found.iter().any(|(have, _)| *have == name) {
                continue;
            }
            let library = std::fs::read(directory.join(&name)).unwrap_or_else(|_| panic!("no {name} in {}", directory.display()));
            wanted.extend(needed(&name, &library, false).unwrap());
            found.push((name, library));
        }
        let mut times = Vec::new();
        let mut image = None;
        for _ in 0..21 {
            let started = std::time::Instant::now();
            image = Some(
                link(&path, &program, |name| found.iter().find(|(have, _)| have == name).map(|(_, l)| &l[..]), no_float_check)
                    .unwrap_or_else(|why| panic!("{why}")),
            );
            times.push(started.elapsed().as_micros());
        }
        times.sort_unstable();
        let image = image.unwrap();
        eprintln!(
            "linked {path} ({} bytes) with {}: {} bytes, {} relocations, median {} us, worst {} us",
            program.len(),
            image.libraries.iter().map(|(name, at)| format!("{name} at {at:#x}")).collect::<Vec<_>>().join(", "),
            image.bytes.len(),
            image.relocations,
            times[times.len() / 2],
            times[times.len() - 1]
        );
        if let Ok(out) = std::env::var("TAAJ_LINK_OUT") {
            std::fs::write(out, &image.bytes).unwrap();
        }
    }

    // ---- Libraries loaded later (shlib-8) --------------------------------

    const LATE: &str = r#"
extern int from_program;
extern int lib_add(int);
extern int helper(int);
int late_value = 5;
int *late_at = &late_value;
int *program_at = &from_program;
int (*add_at)(int) = lib_add;
int (*helper_at)(int) = helper;
int late_made;
__attribute__((constructor)) static void late_make(void) { late_made = helper(0); }
"#;
    const DEP: &str = "int helper(int x) { return x + 1; }\nstatic volatile int seen;
int dep_made;
__attribute__((constructor)) static void dep_make(void) { dep_made = seen + 1; }
";
    /// Loaded later still, RTLD_LOCAL's dep.so already there: it needs it.
    const USES: &str = "extern int helper(int);\nint (*uses_at)(int) = helper;\n";
    const THREADED: &str = "__thread int t = 3;\nint get(void) { return t; }\n";

    /// The start image of `build`, and the late libraries, for `triple`.
    fn build_late(name: &str, triple: &str) -> Option<(PathBuf, Vec<u8>, Vec<u8>, Vec<u8>, [Vec<u8>; 4])> {
        let (dir, program, library, _) = build(name, triple)?;
        let target = format!("--target={triple}");
        for (file, source) in [("late.c", LATE), ("dep.c", DEP), ("uses.c", USES), ("threaded.c", THREADED)] {
            std::fs::write(dir.join(file), source).unwrap();
            run(&dir, "clang", &[&target, "-O2", "-ffreestanding", "-fno-plt", "-fPIC", "-c", file])?;
        }
        run(&dir, "ld.lld", &["-shared", "-z", "now", "-soname", "dep.so", "dep.o", "-o", "dep.so"])?;
        run(&dir, "ld.lld", &["-shared", "-z", "now", "-z", "undefs", "-soname", "late.so", "late.o", "dep.so", "-o", "late.so"])?;
        run(&dir, "ld.lld", &["-shared", "-z", "now", "-soname", "uses.so", "uses.o", "dep.so", "-o", "uses.so"])?;
        run(&dir, "ld.lld", &["-shared", "-z", "now", "-soname", "threaded.so", "threaded.o", "-o", "threaded.so"])?;
        let read = |file: &str| std::fs::read(dir.join(file)).unwrap();
        let image = link("/program", &program, |n| (n == "libtest.so").then_some(&library[..]), no_float_check).unwrap().bytes;
        Some((dir.clone(), program, library, image, [read("late.so"), read("dep.so"), read("uses.so"), read("threaded.so")]))
    }

    /// What the kernel does with a late image at `base` (process.rs's
    /// map_image, elf::parse_late): its segments in memory, each
    /// relocation checked - 8 aligned bytes in a writable segment, k
    /// below the images given - and written. The memory, from 0.
    fn map_late(image: &[u8], base: u64, biases: &[u64]) -> Vec<u8> {
        let count = u16::from_le_bytes([image[56], image[57]]) as usize;
        let header = |n: usize, at: usize| u64::from_le_bytes(image[64 + n * 56 + at..64 + n * 56 + at + 8].try_into().unwrap());
        let kind = |n: usize| u32::from_le_bytes(image[64 + n * 56..64 + n * 56 + 4].try_into().unwrap());
        let flags = |n: usize| u32::from_le_bytes(image[64 + n * 56 + 4..64 + n * 56 + 8].try_into().unwrap());
        let loads: Vec<usize> = (0..count).filter(|&n| kind(n) == PT_LOAD).collect();
        assert!(loads.iter().all(|&n| flags(n) & 3 != 3), "W^X");
        let end = loads.iter().map(|&n| header(n, 16) + header(n, 40)).max().unwrap();
        let mut memory = vec![0u8; end as usize];
        for &n in &loads {
            let (offset, address, size) = (header(n, 8) as usize, header(n, 16) as usize, header(n, 32) as usize);
            memory[address..address + size].copy_from_slice(&image[offset..offset + size]);
        }
        let dynamic = (0..count).find(|&n| kind(n) == PT_DYNAMIC).expect("a PT_DYNAMIC");
        let at = header(dynamic, 16) as usize;
        let word = |memory: &[u8], at: usize| u64::from_le_bytes(memory[at..at + 8].try_into().unwrap());
        let (table, size) = (word(&memory, at + 8) as usize, word(&memory, at + 24) as usize);
        for r in (table..table + size).step_by(24) {
            let (place, info, addend) = (word(&memory, r), word(&memory, r + 8), word(&memory, r + 16));
            assert!(place % 8 == 0 && loads.iter().any(|&n| flags(n) & 2 != 0 && header(n, 16) <= place && place + 8 <= header(n, 16) + header(n, 40)), "{place:#x}: in writable memory");
            let value = match info as u32 {
                8 | 1027 => base + addend,
                R_TAAJ_IMAGE_BASE => biases[(info >> 32) as usize] + addend,
                other => panic!("a relocation of kind {other}"),
            };
            memory[place as usize..place as usize + 8].copy_from_slice(&value.to_le_bytes());
        }
        memory
    }

    /// `name`'s value in a library's own symbols.
    fn own(file: &[u8], name: &str) -> u64 {
        let object = Object::read("library", file, None, false).unwrap();
        object.symbols.iter().find(|s| s.name == name && s.defined).unwrap_or_else(|| panic!("no {name}")).value
    }

    fn loads_later_on(name: &str, triple: &str) {
        let Some((dir, program, library, image, [late, dep, uses, threaded])) = build_late(name, triple) else {
            eprintln!("no clang: {name} not checked");
            return;
        };
        let files = |n: &str| match n {
            "late.so" => Some(&late[..]),
            "dep.so" => Some(&dep[..]),
            "uses.so" => Some(&uses[..]),
            "threaded.so" => Some(&threaded[..]),
            "libtest.so" => Some(&library[..]),
            _ => None,
        };
        let start = Images(vec![Held::read(0, false, &image).unwrap()]);
        let library_base = Held::read(0, false, &image).unwrap().objects[1].0;
        let made = link_late("late.so", &start, None, files, no_float_check).unwrap();
        assert_eq!(made.libraries.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["late.so", "dep.so"], "dep.so comes with it");
        assert_eq!(made.foreign, 2, "from_program and lib_add, in image 0");
        // Mapped as the kernel maps it, image 0 somewhere, it elsewhere.
        let (bias0, base) = (0x7_0000_0000u64, 0x20_0000_0000u64);
        let memory = map_late(&made.bytes, base, &[bias0]);
        let word = |at: u64| u64::from_le_bytes(memory[at as usize..at as usize + 8].try_into().unwrap());
        let (late_base, dep_base) = (made.libraries[0].1, made.libraries[1].1);
        assert_eq!(word(late_base + own(&late, "program_at")), bias0 + symbol(&program, "from_program"), "into the program");
        assert_eq!(word(late_base + own(&late, "add_at")), bias0 + library_base + own(&library, "lib_add"), "into a library of the start");
        assert_eq!(word(late_base + own(&late, "late_at")), base + late_base + own(&late, "late_value"), "its own");
        assert_eq!(word(late_base + own(&late, "helper_at")), base + dep_base + own(&dep, "helper"), "into a library it brought");
        // Constructors: dep.so's before late.so's, the array RELRO.
        let late_image = Held::read(1, false, &made.bytes).unwrap();
        assert_eq!(late_image.names().collect::<Vec<_>>(), ["late.so", "dep.so"]);
        let count = u16::from_le_bytes([made.bytes[56], made.bytes[57]]) as usize;
        let header = |n: usize, at: usize| u64::from_le_bytes(made.bytes[64 + n * 56 + at..64 + n * 56 + at + 8].try_into().unwrap());
        let kind = |n: usize| u32::from_le_bytes(made.bytes[64 + n * 56..64 + n * 56 + 4].try_into().unwrap());
        let init = (0..count).find(|&n| kind(n) == PT_TAAJ_INIT_ARRAY).unwrap();
        let (array, bytes) = (header(init, 16), header(init, 40));
        let constructors: Vec<u64> = (0..bytes / 8).map(|n| word(array + n * 8)).collect();
        assert_eq!(constructors.len(), 2);
        // (dep.so is placed after late.so: past its base is dep.so's.)
        assert!(constructors[0] >= base + dep_base, "dep.so's first: {constructors:x?}");
        assert!(constructors[1] >= base + late_base && constructors[1] < base + dep_base, "late.so's last: {constructors:x?}");
        assert!((0..count).any(|n| kind(n) == PT_GNU_RELRO && header(n, 16) <= array && array + bytes <= header(n, 16) + header(n, 40)), "the arrays read-only once written");
        // Then uses.so, RTLD_LOCAL's dep.so already there in image 1:
        // its helper, from image 1, not linked again.
        let both = Images(vec![Held::read(0, false, &image).unwrap(), late_image]);
        let second = link_late("uses.so", &both, None, files, no_float_check).unwrap();
        assert_eq!(second.libraries.len(), 1, "dep.so is not linked twice");
        let bias1 = base;
        let memory = map_late(&second.bytes, 0x30_0000_0000, &[bias0, bias1]);
        let at = second.libraries[0].1 + own(&uses, "uses_at");
        assert_eq!(u64::from_le_bytes(memory[at as usize..at as usize + 8].try_into().unwrap()), bias1 + dep_base + own(&dep, "helper"));
        // Refused, with why, and nothing made.
        let refused = |name: &str, images: &Images, why: &str| match link_late(name, images, None, files, no_float_check) {
            Err(error) => assert!(error.contains(why), "{name}: {error}"),
            Ok(_) => panic!("{name} linked"),
        };
        refused("threaded.so", &start, "thread-locals in a library loaded later");
        refused("libtest.so", &start, "already loaded");
        refused("dep.so", &both, "already loaded");
        refused("none.so", &start, "not in /system/lib");
        // Without the program's symbols, late.so cannot be linked.
        let no_program = Images(vec![]);
        refused("late.so", &no_program, "from_program");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_library_loaded_later_points_into_the_images_before_it_on_x86_64() {
        loads_later_on("late-x86", "x86_64-unknown-none");
    }

    #[test]
    fn a_library_loaded_later_points_into_the_images_before_it_on_aarch64() {
        loads_later_on("late-a64", "aarch64-unknown-none");
    }

    /// shlib-9: a late library's thread-locals, placed in the reserve the
    /// asker names - x86_64's from its top down, AArch64's from its
    /// bottom up - each on its alignment; their offsets from the thread
    /// pointer written as constants; a header for libc; refused when the
    /// reserve is too small or the alignment too big.
    fn late_thread_locals_on(name: &str, triple: &str) {
        let Some((dir, program, library, image, _)) = build_late(name, triple) else {
            eprintln!("no clang: {name} not checked");
            return;
        };
        let target = format!("--target={triple}");
        let sources = [
            ("tls1.c", "__thread int t = 3;\n__thread long big[4] __attribute__((aligned(32))) = {1};\nint get(void) { return t; }\nlong *bigp(void) { return big; }\n"),
            ("tls2.c", "__thread char wide[64] __attribute__((aligned(128)));\nchar *widep(void) { return wide; }\n"),
        ];
        for (file, source) in sources {
            std::fs::write(dir.join(file), source).unwrap();
            run(&dir, "clang", &[&target, "-O2", "-ffreestanding", "-fPIC", "-ftls-model=initial-exec", "-c", file]).unwrap();
        }
        run(&dir, "ld.lld", &["-shared", "-z", "now", "-soname", "tls1.so", "tls1.o", "-o", "tls1.so"]).unwrap();
        run(&dir, "ld.lld", &["-shared", "-z", "now", "-soname", "tls2.so", "tls2.o", "-o", "tls2.so"]).unwrap();
        let (tls1, tls2) = (std::fs::read(dir.join("tls1.so")).unwrap(), std::fs::read(dir.join("tls2.so")).unwrap());
        let files = |n: &str| match n {
            "tls1.so" => Some(&tls1[..]),
            "tls2.so" => Some(&tls2[..]),
            "libtest.so" => Some(&library[..]),
            _ => None,
        };
        let _ = program;
        let start = Images(vec![Held::read(0, false, &image).unwrap()]);
        let x86 = triple.starts_with("x86_64");
        // libc's reserve, from the thread pointer: below it on x86_64,
        // above the program's block on AArch64.
        let reserve = if x86 { (-1024 - 48, -48) } else { (80, 80 + 1024) };
        let made = link_late("tls1.so", &start, Some(reserve), files, no_float_check).unwrap();
        let count = u16::from_le_bytes([made.bytes[56], made.bytes[57]]) as usize;
        let header = |n: usize, at: usize| u64::from_le_bytes(made.bytes[64 + n * 56 + at..64 + n * 56 + at + 8].try_into().unwrap());
        let kind = |n: usize| u32::from_le_bytes(made.bytes[64 + n * 56..64 + n * 56 + 4].try_into().unwrap());
        let tls: Vec<usize> = (0..count).filter(|&n| kind(n) == PT_TAAJ_LATE_TLS).collect();
        assert_eq!(tls.len(), 1, "one header, tls1.so's");
        let (at, file, memory, align) = (header(tls[0], 24) as i64, header(tls[0], 32), header(tls[0], 40), header(tls[0], 48));
        assert_eq!(align, 32);
        assert_eq!(at % 32, 0, "on its alignment from the (64-aligned) thread pointer");
        assert!(reserve.0 <= at && at + memory as i64 <= reserve.1, "{at} {memory} in {reserve:?}");
        if x86 {
            assert!(at + memory as i64 > reserve.1 - 32, "x86_64 takes from the top: {at}+{memory}");
        } else {
            assert_eq!(at, 96, "AArch64 takes from the bottom, 80 on 32");
        }
        // The template: what the file has at p_vaddr's place.
        assert!(file > 0 && file <= memory);
        // Every TLS relocation of tls1.so: the variable's offset from the
        // thread pointer, written in the image.
        let object = Object::read("tls1.so", &tls1, None, false).unwrap();
        let value_of = |name: &str| object.symbols.iter().find(|s| s.defined && s.name == name).unwrap().value;
        let template = &made.bytes[header(tls[0], 8) as usize..][..file as usize];
        assert_eq!(template[value_of("t") as usize..][..4], 3i32.to_le_bytes(), "t = 3 in the template");
        assert_eq!(template[value_of("big") as usize..][..8], 1i64.to_le_bytes(), "big[0] = 1 in the template");
        let memory_image = map_late(&made.bytes, 0x20_0000_0000, &[0x7_0000_0000]);
        let word = |a: u64| u64::from_le_bytes(memory_image[a as usize..a as usize + 8].try_into().unwrap());
        let mut seen = 0;
        for r in object.relocations.iter().filter(|r| r.kind == Kind::TlsFromThread) {
            let symbol = &object.symbols[r.symbol];
            let expected = (at as u64).wrapping_add(symbol.value).wrapping_add(r.addend);
            assert_eq!(word(made.libraries[0].1 + r.offset), expected, "{}", symbol.name);
            seen += 1;
        }
        assert_eq!(seen, 2, "t and big, initial-exec");
        // Refused: no reserve, too small a reserve, too big an alignment.
        let refused = |name: &str, reserve: Option<(i64, i64)>, why: &str| match link_late(name, &start, reserve, files, no_float_check) {
            Err(error) => assert!(error.contains(why), "{name}: {error}"),
            Ok(_) => panic!("{name} linked"),
        };
        refused("tls1.so", None, "keeps no room");
        refused("tls1.so", Some((reserve.0, reserve.0 + 40)), "left in the reserve");
        refused("tls2.so", Some(reserve), "at most 64-byte alignment");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_late_librarys_thread_locals_go_in_the_reserve_on_x86_64() {
        late_thread_locals_on("late-tls-x86", "x86_64-unknown-none");
    }

    #[test]
    fn a_late_librarys_thread_locals_go_in_the_reserve_on_aarch64() {
        late_thread_locals_on("late-tls-a64", "aarch64-unknown-none");
    }

    /// k261-macros-1: a late library naming thread-locals of the images
    /// loaded before it - the program's and two start libraries' (one
    /// block), and an earlier late library's (in the reserve) - gets each
    /// one's place from the thread pointer written as a constant: the
    /// place libc's layout gives the owner's variable (found here by its
    /// initial value in the start image's template, or by what `link`
    /// wrote for the owner's own reference), by every access model the
    /// compiler uses (x86_64: general dynamic's module and offset, and
    /// initial-exec; AArch64: TLS descriptors and initial-exec). Through
    /// the global scope and through the library's own (RTLD_LOCAL); and
    /// refused, with why, for an image that does not say where its
    /// thread-locals are.
    const LATE_USES1: &str = "extern __thread int a_value; extern __thread long b_value; extern __thread int p_value;\n\
        extern __attribute__((tls_model(\"initial-exec\"))) __thread int a_zero;\n\
        __thread int l1_value = 11;\n\
        int *l1_a(void) { return &a_value; } long *l1_b(void) { return &b_value; } int *l1_p(void) { return &p_value; }\n\
        int *l1_z(void) { return &a_zero; } int *l1_own(void) { return &l1_value; }\n";
    const LATE_USES2: &str = "extern __thread int l1_value; extern __attribute__((tls_model(\"initial-exec\"))) __thread int a_value;\n\
        __thread int l2_value = 12;\n\
        int *l2_l1(void) { return &l1_value; } int *l2_a(void) { return &a_value; } int *l2_own(void) { return &l2_value; }\n";

    fn late_uses_earlier_thread_locals_on(name: &str, triple: &str, machine: u16) {
        let dir = scratch(name);
        // libb.so has libc.so's part too: the late libraries' general
        // dynamic code calls __tls_get_addr.
        let other = format!("{TLS_OTHER}void *__tls_get_addr(void *index) {{ return index; }}\n");
        for (file, source) in [("a.c", TLS_LIBRARY), ("b.c", other.as_str()), ("main.c", TLS_PROGRAM), ("late1.c", LATE_USES1), ("late2.c", LATE_USES2)] {
            std::fs::write(dir.join(file), source).unwrap();
        }
        let target = format!("--target={triple}");
        let built = (|| {
            // The start libraries as thread_locals_on builds them; the
            // late ones with the compiler's own model for -fPIC code
            // (x86_64: general dynamic; AArch64: descriptors), and an
            // initial-exec variable each.
            let start_model = if machine == EM_X86_64 { "-ftls-model=initial-exec" } else { "-ftls-model=global-dynamic" };
            for (source, kind, model) in [("a.c", "-fPIC", start_model), ("b.c", "-fPIC", start_model), ("main.c", "-fPIE", start_model), ("late1.c", "-fPIC", "-ftls-model=global-dynamic"), ("late2.c", "-fPIC", "-ftls-model=global-dynamic")] {
                run(&dir, "clang", &[&target, "-O2", "-ffreestanding", "-fno-plt", kind, model, "-c", source])?;
            }
            run(&dir, "ld.lld", &["-shared", "-z", "now", "-soname", "liba.so", "a.o", "-o", "liba.so"])?;
            run(&dir, "ld.lld", &["-shared", "-z", "now", "-soname", "libb.so", "b.o", "-o", "libb.so"])?;
            run(&dir, "ld.lld", &["-pie", "-z", "now", "-e", "_start", "--export-dynamic-symbol=p_value", "main.o", "liba.so", "libb.so", "-o", "program"])?;
            run(&dir, "ld.lld", &["-shared", "-z", "now", "-soname", "late1.so", "late1.o", "liba.so", "libb.so", "-o", "late1.so"])?;
            run(&dir, "ld.lld", &["-shared", "-z", "now", "-soname", "late2.so", "late2.o", "late1.so", "liba.so", "-o", "late2.so"])
        })();
        if built.is_none() {
            eprintln!("no clang: {name} not checked");
            return;
        }
        let read = |file: &str| std::fs::read(dir.join(file)).unwrap();
        let (program, a, b, late1, late2) = (read("program"), read("liba.so"), read("libb.so"), read("late1.so"), read("late2.so"));
        let files = |n: &str| match n {
            "liba.so" => Some(&a[..]),
            "libb.so" => Some(&b[..]),
            "late1.so" => Some(&late1[..]),
            "late2.so" => Some(&late2[..]),
            _ => None,
        };
        let image = link("/program", &program, files, no_float_check).unwrap();
        // The start image's block, as libc lays it out (area_layout).
        let count = u16::from_le_bytes([image.bytes[56], image.bytes[57]]) as usize;
        let header = |n: usize, at: usize| u64::from_le_bytes(image.bytes[64 + n * 56 + at..64 + n * 56 + at + 8].try_into().unwrap());
        let kind = |n: usize| u32::from_le_bytes(image.bytes[64 + n * 56..64 + n * 56 + 4].try_into().unwrap());
        let t = (0..count).find(|&n| kind(n) == PT_TLS).expect("a PT_TLS");
        let (offset, address, file_size, memory_size, align) = (header(t, 8), header(t, 16), header(t, 32), header(t, 40), header(t, 48));
        let template = &image.bytes[offset as usize..(offset + file_size) as usize];
        let start: i64 = if machine == EM_X86_64 { -(memory_size.next_multiple_of(align) as i64) } else { (16 + (address.wrapping_sub(16) & (align - 1))) as i64 };
        // Each start variable's place from the thread pointer: where its
        // initial value is in the template (each is alone in it).
        let place_of = |value: &[u8]| -> u64 {
            let at: Vec<usize> = (0..template.len().saturating_sub(value.len() - 1)).step_by(value.len()).filter(|&i| template[i..i + value.len()] == *value).collect();
            assert_eq!(at.len(), 1, "{value:?} once in the template");
            (start + at[0] as i64) as u64
        };
        let (off_a, off_b, off_p) = (place_of(&7i32.to_le_bytes()), place_of(&9i64.to_le_bytes()), place_of(&5i32.to_le_bytes()));
        // a_zero is .tbss: where `link` put liba.so's own reference to it.
        let base0 = 0x7_0000_0000u64;
        let memory0 = load(&image.bytes, base0);
        let a_object = Object::read("liba.so", &a, None, false).unwrap();
        let a_base = image.libraries[0].1;
        let off_z = {
            let r = a_object.relocations.iter().find(|r| r.symbol != 0 && a_object.symbols[r.symbol].name == "a_zero" && matches!(r.kind, Kind::TlsFromThread | Kind::TlsDescriptor | Kind::TlsOffset)).expect("liba.so's own a_zero relocation");
            let at = (a_base + r.offset + if r.kind == Kind::TlsDescriptor { 8 } else { 0 }) as usize;
            let word = u64::from_le_bytes(memory0[at..at + 8].try_into().unwrap());
            if r.kind == Kind::TlsOffset { (start as u64).wrapping_add(word) } else { word }.wrapping_sub(r.addend)
        };
        let b_base = image.libraries[1].1;
        let resolver = Object::read("libb.so", &b, None, false).unwrap().symbols.iter().find(|s| s.name == TLSDESC_RESOLVER && s.defined).unwrap().value;
        // libc's reserve, beside the block: below it on x86_64, after it on AArch64.
        let reserve = if machine == EM_X86_64 {
            let high = start.div_euclid(64) * 64;
            (high - 1024, high)
        } else {
            let low = (start + memory_size as i64 + 63) / 64 * 64;
            (low, low + 1024)
        };
        // Checks every TLS relocation of `file` (linked at `at_base` in a
        // late image mapped as `memory`): the variable's place from the
        // thread pointer, by each model. `expected` names the places.
        let check = |what: &str, file: &[u8], memory: &[u8], at_base: u64, expected: &dyn Fn(&str) -> u64| -> usize {
            let object = Object::read(what, file, None, false).unwrap();
            let word = |at: u64| u64::from_le_bytes(memory[at as usize..at as usize + 8].try_into().unwrap());
            let mut seen = 0;
            for r in &object.relocations {
                if !matches!(r.kind, Kind::TlsModule | Kind::TlsOffset | Kind::TlsFromThread | Kind::TlsDescriptor) {
                    continue;
                }
                let symbol = object.symbols[r.symbol].name;
                let place = at_base + r.offset;
                let wanted = expected(symbol).wrapping_add(r.addend);
                match r.kind {
                    Kind::TlsModule => assert_eq!(word(place), TLS_MODULE_FROM_THREAD, "{what}'s {symbol}: module"),
                    Kind::TlsOffset | Kind::TlsFromThread => assert_eq!(word(place) as i64, wanted as i64, "{what}'s {symbol}"),
                    _ => {
                        assert_eq!(word(place + 8) as i64, wanted as i64, "{what}'s {symbol} (descriptor)");
                        assert_eq!(word(place), base0 + b_base + resolver, "{what}'s {symbol}: the descriptor calls libb.so's resolver");
                    }
                }
                seen += 1;
            }
            seen
        };
        let late_tls_at = |bytes: &[u8]| -> Vec<i64> {
            let count = u16::from_le_bytes([bytes[56], bytes[57]]) as usize;
            (0..count)
                .filter(|&n| u32::from_le_bytes(bytes[64 + n * 56..64 + n * 56 + 4].try_into().unwrap()) == PT_TAAJ_LATE_TLS)
                .map(|n| i64::from_le_bytes(bytes[64 + n * 56 + 24..64 + n * 56 + 32].try_into().unwrap()))
                .collect()
        };
        let own = |file: &[u8], name: &str| Object::read("late", file, None, false).unwrap().symbols.iter().find(|s| s.defined && s.name == name).unwrap().value;

        // late1.so: the program's and both start libraries' thread-locals.
        let start_images = || Images(vec![Held::read(0, false, &image.bytes).unwrap()]);
        let made1 = link_late("late1.so", &start_images(), Some(reserve), files, no_float_check).unwrap();
        assert_eq!(made1.libraries.len(), 1, "liba.so and libb.so are the start image's");
        let at1 = late_tls_at(&made1.bytes);
        assert_eq!(at1.len(), 1);
        let at1 = at1[0];
        let base1 = 0x20_0000_0000u64;
        let memory1 = map_late(&made1.bytes, base1, &[base0]);
        let l1 = own(&late1, "l1_value");
        let seen = check("late1.so", &late1, &memory1, made1.libraries[0].1, &|symbol| match symbol {
            "a_value" => off_a,
            "b_value" => off_b,
            "p_value" => off_p,
            "a_zero" => off_z,
            "l1_value" => (at1 as u64).wrapping_add(l1),
            other => panic!("late1.so's thread-local {other}"),
        });
        assert!(seen >= 5, "late1.so: {seen} thread-local relocations checked");

        // late2.so, late1.so loaded before it: local (its own scope) and
        // global; the reserve's free part what late1.so left.
        let left = if machine == EM_X86_64 { (reserve.0, at1) } else { (at1 + 4, reserve.1) };
        for global in [false, true] {
            let images = Images(vec![Held::read(0, false, &image.bytes).unwrap(), Held::read(1, global, &made1.bytes).unwrap()]);
            let made2 = link_late("late2.so", &images, Some(left), files, no_float_check).unwrap();
            assert_eq!(made2.libraries.len(), 1, "late1.so is not linked again");
            let at2 = late_tls_at(&made2.bytes)[0];
            assert!(left.0 <= at2 && at2 + 4 <= left.1, "{at2} in {left:?}");
            let memory2 = map_late(&made2.bytes, 0x30_0000_0000, &[base0, base1]);
            let l2 = own(&late2, "l2_value");
            let seen = check("late2.so", &late2, &memory2, made2.libraries[0].1, &|symbol| match symbol {
                "l1_value" => (at1 as u64).wrapping_add(l1),
                "a_value" => off_a,
                "l2_value" => (at2 as u64).wrapping_add(l2),
                other => panic!("late2.so's thread-local {other}"),
            });
            assert!(seen >= 3, "late2.so: {seen} checked (global {global})");
        }
        // late2.so with late1.so new beside it: both in the reserve, one image.
        let both = link_late("late2.so", &start_images(), Some(reserve), files, no_float_check).unwrap();
        assert_eq!(both.libraries.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["late2.so", "late1.so"]);
        let parts = late_tls_at(&both.bytes);
        assert_eq!(parts.len(), 2);
        let memory = map_late(&both.bytes, base1, &[base0]);
        let seen = check("late2.so", &late2, &memory, both.libraries[0].1, &|symbol| match symbol {
            "l1_value" => (parts[1] as u64).wrapping_add(l1),
            "a_value" => off_a,
            "l2_value" => (parts[0] as u64).wrapping_add(own(&late2, "l2_value")),
            other => panic!("late2.so's thread-local {other}"),
        });
        assert!(seen >= 3);
        // An image that does not say where its thread-locals are (linked
        // before k261-macros-1): refused, with why.
        let mut old = Held::read(0, false, &image.bytes).unwrap();
        for part in old.from_thread.iter_mut().filter(|p| p.is_some()) {
            *part = Some(None);
        }
        match link_late("late1.so", &Images(vec![old]), Some(reserve), files, no_float_check) {
            Err(error) => assert!(error.contains("of a library loaded before it") && error.contains("older imaged"), "{error}"),
            Ok(_) => panic!("late1.so linked against an image that does not say where its thread-locals are"),
        }
        // The start image's table marks each object's part: the program's,
        // liba.so's and libb.so's, as `link` placed them.
        let held = Held::read(0, false, &image.bytes).unwrap();
        assert_eq!(held.from_thread.iter().filter(|p| matches!(p, Some(Some(_)))).count(), 3, "three parts marked");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_late_library_reaches_earlier_images_thread_locals_on_x86_64() {
        late_uses_earlier_thread_locals_on("late-uses-x86", "x86_64-unknown-none-elf", EM_X86_64);
    }

    #[test]
    fn a_late_library_reaches_earlier_images_thread_locals_on_aarch64() {
        late_uses_earlier_thread_locals_on("late-uses-a64", "aarch64-unknown-none-elf", EM_AARCH64);
    }

    /// k261-macros-1: x86_64's local dynamic model - a library's static
    /// thread-locals reached through one (module, base) pair naming no
    /// symbol, plus each variable's own offset in the code. In a start
    /// image, the library's part second in the block (not at its start);
    /// loaded later, its part in the reserve. Rust's std reaches its own
    /// thread-locals so: before this, the pair gave the block's start (or
    /// the thread pointer itself, loaded later), and a late std wrote over
    /// the thread's own record (the journal's Bugs).
    const LD_LIBRARY: &str = "static __thread int ld_one = 3; static __thread long ld_two = 4;\n\
        int ld_sum(void) { return ld_one + (int)ld_two; } int *ld_one_at(void) { return &ld_one; } long *ld_two_at(void) { return &ld_two; }\n";

    #[test]
    fn local_dynamic_thread_locals_start_at_their_part_on_x86_64() {
        let dir = scratch("local-dynamic");
        let a = format!("{TLS_LIBRARY}void *__tls_get_addr(void *index) {{ return index; }}\n");
        for (file, source) in [("a.c", a.as_str()), ("ld.c", LD_LIBRARY), ("main.c", "__thread int p_value = 5; extern int ld_sum(void); extern int *a_at(void); int use(void) { return ld_sum() + *a_at() + p_value; } void _start(void) { for (;;) {} }\n")] {
            std::fs::write(dir.join(file), source).unwrap();
        }
        let target = "--target=x86_64-unknown-none-elf";
        let built = (|| {
            for (source, kind, model) in [("a.c", "-fPIC", "-ftls-model=initial-exec"), ("ld.c", "-fPIC", "-ftls-model=local-dynamic"), ("main.c", "-fPIE", "-ftls-model=initial-exec")] {
                run(&dir, "clang", &[target, "-O2", "-ffreestanding", "-fno-plt", kind, model, "-c", source])?;
            }
            run(&dir, "ld.lld", &["-shared", "-z", "now", "-soname", "liba.so", "a.o", "-o", "liba.so"])?;
            run(&dir, "ld.lld", &["-shared", "-z", "now", "-soname", "libld.so", "ld.o", "-o", "libld.so"])?;
            run(&dir, "ld.lld", &["-pie", "-z", "now", "-e", "_start", "main.o", "liba.so", "libld.so", "-o", "program"])
        })();
        if built.is_none() {
            eprintln!("no clang: local dynamic not checked");
            return;
        }
        let read = |file: &str| std::fs::read(dir.join(file)).unwrap();
        let (program, a, ld) = (read("program"), read("liba.so"), read("libld.so"));
        let files = |n: &str| match n {
            "liba.so" => Some(&a[..]),
            "libld.so" => Some(&ld[..]),
            _ => None,
        };
        // ld's own template: where 3 (ld_one) is in its segment.
        let ld_object = Object::read("libld.so", &ld, None, false).unwrap();
        let ld_tls = ld_object.tls.as_ref().unwrap();
        let ld_template = &ld[ld_tls.offset as usize..(ld_tls.offset + ld_tls.file_size) as usize];
        let index_of = |bytes: &[u8], value: &[u8]| (0..bytes.len().saturating_sub(value.len() - 1)).step_by(value.len()).find(|&i| bytes[i..i + value.len()] == *value).expect("the value");
        let one_in_ld = index_of(ld_template, &3i32.to_le_bytes()) as u64;
        let pair = ld_object.relocations.iter().find(|r| r.kind == Kind::TlsModule && r.symbol == 0).expect("libld.so's local dynamic pair");
        assert!(local_dynamic_base(&ld_object, pair), "no DTPOFF64 beside it");

        // The start image: liba.so's part first, libld.so's after it.
        let image = link("/program", &program, files, no_float_check).unwrap();
        let count = u16::from_le_bytes([image.bytes[56], image.bytes[57]]) as usize;
        let header = |n: usize, at: usize| u64::from_le_bytes(image.bytes[64 + n * 56 + at..64 + n * 56 + at + 8].try_into().unwrap());
        let t = (0..count).find(|&n| u32::from_le_bytes(image.bytes[64 + n * 56..64 + n * 56 + 4].try_into().unwrap()) == PT_TLS).unwrap();
        let block = &image.bytes[header(t, 8) as usize..(header(t, 8) + header(t, 32)) as usize];
        let one_in_block = index_of(block, &3i32.to_le_bytes()) as u64;
        assert!(one_in_block > one_in_ld, "libld.so's part is not the block's first");
        let memory = load(&image.bytes, 0x7_0000_0000);
        let word = |at: u64| u64::from_le_bytes(memory[at as usize..at as usize + 8].try_into().unwrap());
        let ld_base = image.libraries.iter().find(|(n, _)| n == "libld.so").unwrap().1;
        assert_eq!(word(ld_base + pair.offset), 1, "module 1");
        assert_eq!(word(ld_base + pair.offset + 8) + one_in_ld, one_in_block, "the pair's base is libld.so's part in the block");

        // Loaded later: module 2, the base its part's place in the reserve.
        let alone = program_without_ld(&dir, &a);
        let start = Images(vec![Held::read(0, false, &alone).unwrap()]);
        let made = link_late("libld.so", &start, Some((-1024 - 64, -64)), files, no_float_check).unwrap();
        let late_count = u16::from_le_bytes([made.bytes[56], made.bytes[57]]) as usize;
        let at = (0..late_count)
            .find(|&n| u32::from_le_bytes(made.bytes[64 + n * 56..64 + n * 56 + 4].try_into().unwrap()) == PT_TAAJ_LATE_TLS)
            .map(|n| i64::from_le_bytes(made.bytes[64 + n * 56 + 24..64 + n * 56 + 32].try_into().unwrap()))
            .unwrap();
        let memory = map_late(&made.bytes, 0x20_0000_0000, &[0x7_0000_0000]);
        let word = |at: u64| u64::from_le_bytes(memory[at as usize..at as usize + 8].try_into().unwrap());
        assert_eq!(word(made.libraries[0].1 + pair.offset), TLS_MODULE_FROM_THREAD, "module 2");
        assert_eq!(word(made.libraries[0].1 + pair.offset + 8) as i64, at, "the pair's base is libld.so's place from the thread pointer, not the thread pointer");
        assert!(at < 0, "below the thread pointer on x86_64");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A start image of a program needing only liba.so (with
    /// __tls_get_addr), for libld.so to be loaded later into.
    fn program_without_ld(dir: &Path, a: &[u8]) -> Vec<u8> {
        std::fs::write(dir.join("alone.c"), "extern int *a_at(void); int use(void) { return *a_at(); } void _start(void) { for (;;) {} }\n").unwrap();
        run(dir, "clang", &["--target=x86_64-unknown-none-elf", "-O2", "-ffreestanding", "-fno-plt", "-fPIE", "-c", "alone.c"]).unwrap();
        run(dir, "ld.lld", &["-pie", "-z", "now", "-e", "_start", "alone.o", "liba.so", "-o", "alone"]).unwrap();
        let program = std::fs::read(dir.join("alone")).unwrap();
        link("/alone", &program, |n| (n == "liba.so").then_some(a), no_float_check).unwrap().bytes
    }

    /// The boot test's own files (imaged-test.sh's dlopentest), when
    /// TAAJ_C_DIR names a build of them (build/c for x86_64): dlopentest
    /// linked ahead of time with libc.so, then liblate.so for it later,
    /// with liblatedep.so; liblatetls.so refused. Without the variable,
    /// not checked (the files come from `make libc-shared64`).
    #[test]
    fn the_boot_tests_late_library_links_against_its_program() {
        let Ok(dir) = std::env::var("TAAJ_C_DIR") else {
            eprintln!("TAAJ_C_DIR not set: dlopentest's libraries not checked");
            return;
        };
        let read = |file: &str| std::fs::read(Path::new(&dir).join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        let (program, libc) = (read("dynamic/dlopentest"), read("libc.so"));
        let (late, dep, threaded) = (read("dynamic/liblate.so"), read("dynamic/liblatedep.so"), read("dynamic/liblatetls.so"));
        let files = |n: &str| match n {
            "libc.so" => Some(&libc[..]),
            "liblate.so" => Some(&late[..]),
            "liblatedep.so" => Some(&dep[..]),
            "liblatetls.so" => Some(&threaded[..]),
            _ => None,
        };
        let image = link("/dlopentest", &program, files, no_float_check).unwrap().bytes;
        let start = Images(vec![Held::read(0, false, &image).unwrap()]);
        let made = link_late("liblate.so", &start, None, files, no_float_check).unwrap();
        assert_eq!(made.libraries.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["liblate.so", "liblatedep.so"]);
        // (5 since shlib-11's late_copy: memcpy and strlen too.)
        assert_eq!(made.foreign, 5, "strcmp, memcpy, strlen and dlsym in libc.so, dlopentest_value in the program: all image 0");
        let (bias0, base) = (0x7_0000_0000u64, 0x20_0000_0000u64);
        let memory = map_late(&made.bytes, base, &[bias0]);
        let word = |at: u64| u64::from_le_bytes(memory[at as usize..at as usize + 8].try_into().unwrap());
        let late_base = made.libraries[0].1;
        assert_eq!(word(late_base + own(&late, "late_value")), bias0 + own(&program, "dlopentest_value"), "into the program");
        match link_late("liblatetls.so", &start, None, files, no_float_check) {
            Err(error) => assert!(error.contains("thread-locals in a library loaded later"), "{error}"),
            Ok(_) => panic!("liblatetls.so linked with no reserve"),
        }
        // shlib-9: with a reserve, linked; its part in it, one header; the
        // general dynamic model's __tls_get_addr (x86_64), or AArch64's
        // descriptor resolver, from libc.so in image 0.
        let x86 = u16::from_le_bytes([program[18], program[19]]) == EM_X86_64;
        let reserve = if x86 { (-1088, -64) } else { (64, 64 + 1024) };
        let made = link_late("liblatetls.so", &start, Some(reserve), files, no_float_check).unwrap();
        let count = u16::from_le_bytes([made.bytes[56], made.bytes[57]]) as usize;
        let kind = |n: usize| u32::from_le_bytes(made.bytes[64 + n * 56..64 + n * 56 + 4].try_into().unwrap());
        let tls: Vec<usize> = (0..count).filter(|&n| kind(n) == PT_TAAJ_LATE_TLS).collect();
        assert_eq!(tls.len(), 1);
        let at = i64::from_le_bytes(made.bytes[64 + tls[0] * 56 + 24..64 + tls[0] * 56 + 32].try_into().unwrap());
        assert!(reserve.0 <= at && at < reserve.1 && at % 32 == 0, "{at}");
        assert!(made.foreign >= 1, "__tls_get_addr or the resolver, in libc.so");
        // k261-macros-1: liblatetlsuse.so, after it - the program's
        // dlopentest_tls and liblatetls.so's late_tls and late_ie, places
        // from the thread pointer both images' tables give.
        let Ok(using) = std::fs::read(Path::new(&dir).join("dynamic/liblatetlsuse.so")) else {
            eprintln!("no liblatetlsuse.so in TAAJ_C_DIR: not checked");
            return;
        };
        let files = |n: &str| match n {
            "liblatetlsuse.so" => Some(&using[..]),
            other => files(other),
        };
        let left = if x86 { (reserve.0, at) } else { (at + 128, reserve.1) };
        let images = Images(vec![Held::read(0, false, &image).unwrap(), Held::read(1, false, &made.bytes).unwrap()]);
        let use_made = link_late("liblatetlsuse.so", &images, Some(left), files, no_float_check).unwrap();
        assert_eq!(use_made.libraries.len(), 1, "liblatetls.so is not linked again");
    }

    #[test]
    fn a_damaged_image_is_refused_not_read_wrong() {
        // Every byte of a real image's header and objects' table changed:
        // read or refused, never a panic.
        let Some((dir, _, _, image, _)) = build_late("late-damaged", "x86_64-unknown-none") else { return };
        let count = u16::from_le_bytes([image[56], image[57]]) as usize;
        let table = (0..count)
            .find(|&n| u32::from_le_bytes(image[64 + n * 56..64 + n * 56 + 4].try_into().unwrap()) == PT_TAAJ_OBJECTS)
            .map(|n| u64::from_le_bytes(image[64 + n * 56 + 8..64 + n * 56 + 16].try_into().unwrap()) as usize)
            .unwrap();
        for at in (0..64 + count * 56).chain(table..table + 256) {
            for value in [0u8, 0xff, 0x80] {
                let mut bad = image.clone();
                bad[at] = value;
                let _ = Held::read(0, false, &bad);
            }
        }
        let _ = Held::read(0, false, &image[..image.len() / 2]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
