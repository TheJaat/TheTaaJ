//! Prepared images (K216, docs/shared-libraries.md): what libc's
//! posix_spawn decides before it asks init to start a program.
//!
//! A program that is linked against shared libraries is first handed to
//! `imaged`, which links it ahead of time into a sealed image that init
//! starts as it starts any file. A static program never asks: its start
//! is exactly what it was. The request, and what each answer means, is
//! as TheJat-WSL decided it (mailbox, TheJat-WSL 7; idl/imaged.idl).
//!
//! Only the deciding is here, with no system calls, so that it is
//! tested on the host (`make libc-test` compiles this file alone); the
//! asking itself is spawn.rs's, through `Ask`.

/// The protocol's version libc speaks (idl/imaged.idl).
pub const VERSION: u16 = 1;
/// Prepare's operation number (idl/imaged.idl).
pub const OP_PREPARE: u8 = 1;
/// Version 2's (shlib-8): Load, a library for this running process, and
/// Image, one of its images, sent before it on a channel of its own.
/// Version 3 (shlib-9): Reserve after the images, the free part of this
/// process's thread-local reserve - a library with thread-locals goes in
/// it. Load says 3.
pub const LOAD_VERSION: u16 = 3;
pub const OP_LOAD: u8 = 2;
pub const OP_IMAGE: u8 = 3;
pub const OP_RESERVE: u8 = 4;
/// How long dlopen waits for imaged: linking a library is work, and
/// imaged serves one asker at a time - 10 s, in 10 ms ticks.
pub const LOAD_PATIENCE_TICKS: u64 = 1000;
/// The longest library name sent (a name in /system/lib).
pub const NAME_MAX: usize = 255;
/// How long libc waits for imaged's answer to a Prepare before starting
/// the program as its file: as long as dlopen waits for a library. Such a
/// program needs imaged, and started as its file it can only fail
/// (ENOEXEC from the kernel), so a slow answer is better than none; with
/// no imaged at all, nothing is asked and nothing is waited for. It was
/// 200 ms, and imaged linked dchello with libc.so in 204 ms in a full
/// test's parallel boots (night-b19-fix-21): sh said "not a program".
pub const PATIENCE_TICKS: u64 = LOAD_PATIENCE_TICKS;
/// The longest path sent (POSIX's PATH_MAX here). A longer one is cut:
/// it is only for messages.
pub const PATH_MAX: usize = 4095;
/// The longest reason read from an answer.
pub const REASON_MAX: usize = 256;

pub const IMAGE: u32 = 0;
pub const NOT_DYNAMIC: u32 = 1;
pub const REFUSED: u32 = 2;
pub const NOT_NOW: u32 = 3;

/// Whether a program is linked against shared libraries, and so needs
/// imaged: it has a PT_INTERP, or its PT_DYNAMIC names a library
/// (DT_NEEDED). None if it is not a 64-bit little-endian ELF file libc
/// can read the header of. `file` is the whole file.
///
/// A PT_DYNAMIC alone is not enough. A static C program has an empty one
/// (size 0, at offset 0, from the linker). And every Rust program here is
/// a static PIE (K25): its PT_DYNAMIC holds its own relocations, which
/// the kernel writes as it loads it, and names no library. Those must
/// never ask: counted as dynamic, they were refused for having no note
/// of their float ABI, and no C program could start one (night-b18).
/// The programs linked with libc.so have no PT_INTERP either
/// (tools/build-libc-so.sh), so DT_NEEDED is the only sign of them.
///
/// A PT_DYNAMIC that is not wholly in the file counts as dynamic: imaged
/// then says what is wrong with it.
pub fn dynamic(file: &[u8]) -> Option<bool> {
    const PT_DYNAMIC: u32 = 2;
    const PT_INTERP: u32 = 3;
    if file.len() < 64 || file[..4] != *b"\x7fELF" || file[4] != 2 || file[5] != 1 {
        return None;
    }
    let u16_at = |at: usize| u16::from_le_bytes([file[at], file[at + 1]]);
    let program_headers = u64::from_le_bytes(file[32..40].try_into().ok()?);
    let size = usize::from(u16_at(54));
    let count = usize::from(u16_at(56));
    if count == 0 {
        return Some(false);
    }
    if size < 56 {
        return None;
    }
    let first = usize::try_from(program_headers).ok()?;
    let end = first.checked_add(size.checked_mul(count)?)?;
    if end > file.len() {
        return None;
    }
    for header in (first..end).step_by(size) {
        let kind = u32::from_le_bytes(file[header..header + 4].try_into().ok()?);
        let offset = u64::from_le_bytes(file[header + 8..header + 16].try_into().ok()?);
        let file_size = u64::from_le_bytes(file[header + 32..header + 40].try_into().ok()?);
        if kind == PT_INTERP || (kind == PT_DYNAMIC && needs_a_library(file, offset, file_size)) {
            return Some(true);
        }
    }
    Some(false)
}

/// Whether the dynamic section at `offset`, `size` bytes of it, names a
/// library - or cannot be read, being past the end of the file.
fn needs_a_library(file: &[u8], offset: u64, size: u64) -> bool {
    const DT_NULL: u64 = 0;
    const DT_NEEDED: u64 = 1;
    let section = usize::try_from(offset).ok().zip(usize::try_from(size).ok());
    let Some(entries) = section.and_then(|(at, size)| file.get(at..at.checked_add(size)?)) else {
        return size > 0;
    };
    // Each entry is a tag and a value, 8 bytes each; DT_NULL ends them.
    entries
        .chunks_exact(16)
        .map(|entry| entry[..8].iter().rev().fold(0u64, |tag, &byte| tag << 8 | u64::from(byte)))
        .take_while(|&tag| tag != DT_NULL)
        .any(|tag| tag == DT_NEEDED)
}

/// Prepare, written into `out`: its length. The path is cut to
/// PATH_MAX bytes (at a character's start), being only for messages.
pub fn prepare(path: &str, out: &mut [u8]) -> Option<usize> {
    let mut cut = path.len().min(PATH_MAX);
    while !path.is_char_boundary(cut) {
        cut -= 1;
    }
    let path = &path.as_bytes()[..cut];
    let length = 1 + 2 + 2 + 2 + path.len();
    let out = out.get_mut(..length)?;
    out[0] = OP_PREPARE;
    out[1..3].copy_from_slice(&VERSION.to_le_bytes());
    out[3..5].copy_from_slice(&0u16.to_le_bytes());
    out[5..7].copy_from_slice(&(path.len() as u16).to_le_bytes());
    out[7..].copy_from_slice(path);
    Some(length)
}

/// Load (idl/imaged.idl, version 2), written into `out`: its length.
/// None for a name longer than NAME_MAX, or `out` too small. `global` is
/// RTLD_GLOBAL (flags bit 0); `count` the Image messages sent before.
pub fn load(name: &[u8], global: bool, count: u8, out: &mut [u8]) -> Option<usize> {
    if name.len() > NAME_MAX {
        return None;
    }
    let length = 1 + 2 + 2 + 1 + 2 + name.len();
    let out = out.get_mut(..length)?;
    out[0] = OP_LOAD;
    out[1..3].copy_from_slice(&LOAD_VERSION.to_le_bytes());
    out[3..5].copy_from_slice(&u16::from(global).to_le_bytes());
    out[5] = count;
    out[6..8].copy_from_slice(&(name.len() as u16).to_le_bytes());
    out[8..].copy_from_slice(name);
    Some(length)
}

/// Image (idl/imaged.idl, version 2): one of this process's images, its
/// number and whether it is in the global scope. Three bytes.
pub fn image(index: u8, global: bool) -> [u8; 3] {
    [OP_IMAGE, index, u8::from(global)]
}

/// Reserve (idl/imaged.idl, version 3): the free part of the reserve,
/// from the thread pointer. 17 bytes.
pub fn reserve(low: i64, high: i64) -> [u8; 17] {
    let mut out = [0u8; 17];
    out[0] = OP_RESERVE;
    out[1..9].copy_from_slice(&low.to_le_bytes());
    out[9..].copy_from_slice(&high.to_le_bytes());
    out
}

/// The name imaged is asked for, from dlopen's: a bare name, or a path
/// in /system/lib cut to its name (imaged looks there only). None for
/// any other path - nothing else is ever loaded.
pub fn library_name(asked: &[u8]) -> Option<&[u8]> {
    let name = asked.strip_prefix(b"/system/lib/").unwrap_or(asked);
    let bad = name.is_empty() || name.contains(&b'/') || name.starts_with(b".") || name.len() > NAME_MAX;
    (!bad).then_some(name)
}

// ---- Unsigned libraries, for build-code (k261-macros-2) ---------------
//
// The user's option A for Rust proc-macros: a library cargo has just
// built in target/ - unsigned, outside /system/lib - may be loaded only
// into a program whose manifest says `uses build-code` (rustc). The
// right is a channel: imaged's second, "build-code", which the shell
// gives only to such programs; a LoadFile asked anywhere else is
// refused by imaged itself, whatever libc does. What the library needs
// still comes from /system/lib alone, signed.

/// The right's name in a program's names (`uses build-code`), and the
/// channel imaged serves LoadFile on.
pub const CODE_NAME: &str = "build-code";
/// LoadFile (idl/imaged.idl, version 4).
pub const LOAD_FILE_VERSION: u16 = 4;
pub const OP_LOAD_FILE: u8 = 5;
/// The biggest unsigned library imaged takes: it copies the file before
/// reading it (the asker could change an object it handed over). A
/// debug proc-macro is some MB; serde_derive's under 10.
pub const UNSIGNED_MAX: u64 = 128 << 20;

/// The name an unsigned library file is known by, from dlopen's
/// argument: its last part, for a path (it has a `/`) that is not into
/// /system - a name alone, or a path in /system/lib, is `library_name`'s,
/// and the rest of /system is the signed packages', never a file handed
/// over. None for anything else (a path ending in `/`, a hidden name).
pub fn unsigned_name(asked: &[u8]) -> Option<&[u8]> {
    if !asked.contains(&b'/') || asked.starts_with(b"/system/") || asked == b"/system" {
        return None;
    }
    let name = &asked[asked.iter().rposition(|&byte| byte == b'/').map_or(0, |at| at + 1)..];
    let bad = name.is_empty() || name.starts_with(b".") || name.len() > NAME_MAX;
    (!bad).then_some(name)
}

/// Why imaged refuses to load the unsigned library `name` of `size`
/// bytes, or None: the process has one of that name already (dlopen
/// knows a library by its last part, so a second would never be found),
/// or /system/lib has one - an unsigned file never stands in for a
/// signed library, for this load or any later one that needs it.
pub fn unsigned_refusal(name: &str, size: u64, process_has: bool, in_system_lib: bool) -> Option<&'static str> {
    if name.is_empty() || name.contains('/') || name.starts_with('.') || name.len() > NAME_MAX {
        Some("an unsigned library is named by its file's last part, never a path")
    } else if size == 0 || size > UNSIGNED_MAX {
        Some("an unsigned library empty, or bigger than imaged takes (128 MiB)")
    } else if in_system_lib {
        Some("an unsigned library may not take the name of a library in /system/lib")
    } else if process_has {
        Some("the process has a library of that name already")
    } else {
        None
    }
}

// ---- Carried names (k261-cargo-1, k261-cargo-2) ------------------------
//
// The user's choice for cargo: it carries build-code without using it,
// and only the rustc processes it starts get it. The shell gives a
// program whose manifest says `carries build-code` the name
// `carried.build-code`. Since k261-cargo-2's second review that name is
// init's channel to ask on (the registry's `build-code.carry`), never
// build-code itself, and init is where the rule is enforced: a start of
// /bin/rustc asks for build-code (abi::init::CARRY_CODE) and sends the
// program's sealed file, not an image - on `carried.build-code`'s
// channel if this program holds it, else on "init" as any start. init
// hands build-code (a startup handle, abi::startup::CODE, SEND alone)
// only if the request came on that channel, asked for it, and the file
// is the signed /bin/rustc and dynamic - checked on that very object,
// which init then has imaged prepare and starts (`code_refusal`).
//
// posix_spawn asks the registry, at every start, for the names this
// program has; if any is withheld (a carried name, or build-code from an
// older namespace) the program it starts gets a namespace of its own
// with every name but those. A failure anywhere - the list, the
// namespace, the carried name's channel - refuses the start: never a
// copy of this program's registry handed down instead.
//
// What this cannot stop: code running inside rustc. A proc-macro runs in
// rustc (inherent: a proc-macro is arbitrary code run at compile time),
// and so does a dependency's proc-macro, a library passed with
// `--extern` and a `-Zcodegen-backend`: each can use rustc's build-code
// to load more code into rustc, or act for a program rustc starts. It
// cannot hand the handle itself on (it has no TRANSFER), but it can start
// /bin/rustc again - which init hands build-code only if asked on
// `carried.build-code`'s channel, which rustc does not hold. The rule
// keeps build-code from spreading by accident (to build scripts, tests,
// a project's linker); it does not protect the user from a dependency
// they chose to compile, nor from themselves.

/// A carried name's prefix: the registry's.
pub const CARRIED_PREFIX: &str = "carried.";

/// The carried name for build-code: whose channel a start of /bin/rustc
/// asks on.
pub const CARRIED_CODE: &str = "carried.build-code";

/// Who build-code is asked for: the program, as a path from the root (as
/// posix_spawn resolves it, no `/` in front). The system's rustc alone -
/// a project naming a "rustc" of its own (RUSTC, `build.rustc`, a
/// wrapper) asks for nothing, and init checks the bytes of /bin/rustc
/// against /bin/signed whatever is asked.
///
/// Each program here must be one /bin/signed lists by its hash: a path
/// `bin/NAME`. `taaj::signed::Trust::check` answers Signed for any
/// `system/...` path without hashing it (a package's own files, checked
/// when the package was installed), so a CARRIED_TO program in /system
/// would be handed build-code on its path alone
/// (`carried_to_programs_are_hashed`, k261-cargo-2's second review).
pub const CARRIED_TO: &[(&str, &str)] = &[(CODE_NAME, "bin/rustc")];

/// Whether `name` is a carried name.
pub fn is_carried(name: &str) -> bool {
    name.starts_with(CARRIED_PREFIX)
}

/// Whether `name` is one posix_spawn never hands down (k261-cargo-2): a
/// carried name, or build-code itself. A program that has one starts
/// every program with a namespace of its own.
pub fn withheld(name: &str) -> bool {
    is_carried(name) || name == CODE_NAME
}

/// What a program's name `name` is for any program it starts: (its name
/// there, the starter's), or None - a withheld name is never given, to
/// any program (k261-cargo-2's second review: not to /bin/rustc either;
/// init hands it build-code itself).
pub fn handed_on(name: &str) -> Option<(&str, &str)> {
    (!withheld(name)).then_some((name, name))
}

/// Whether a start of `program` asks init for build-code
/// (abi::init::CARRY_CODE): CARRIED_TO's program.
pub fn asks_code(program: &str) -> bool {
    CARRIED_TO.iter().any(|&(_, to)| to == program)
}

/// Whether that start is asked on `carried.build-code`'s channel: this
/// program, whose names are `listed`, holds it. Else on "init", where
/// init hands no build-code.
pub fn asks_on_carried<S: AsRef<str>>(listed: &[S], program: &str) -> bool {
    asks_code(program) && listed.iter().any(|name| name.as_ref() == CARRIED_CODE)
}

/// How a started program gets this program's names, `listed`: a copy of
/// this program's registry when none is withheld (as before
/// k261-cargo-1); else a namespace of its own with the names `handed_on`
/// keeps, or nothing at all if it keeps none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handing {
    Same,
    Own,
    Nothing,
}

pub fn handing<S: AsRef<str>>(listed: &[S]) -> Handing {
    if !listed.iter().any(|name| withheld(name.as_ref())) {
        Handing::Same
    } else if listed.iter().any(|name| handed_on(name.as_ref()).is_some()) {
        Handing::Own
    } else {
        Handing::Nothing
    }
}

/// The registry handle a started program gets, by `handing`: `duplicate`
/// (None: it gets no names, as before), or `narrow`'s namespace - whose
/// failure is the start's (fails closed: never the copy instead).
pub fn registry_for<H, E>(handing: Handing, duplicate: impl FnOnce() -> Option<H>, narrow: impl FnOnce() -> Result<H, E>) -> Result<Option<H>, E> {
    match handing {
        Handing::Same => Ok(duplicate()),
        Handing::Own => narrow().map(Some),
        Handing::Nothing => Ok(None),
    }
}

/// Why init does not hand build-code to a start that asked for it
/// (abi::init::CARRY_CODE), or None: it hands it. init's four checks
/// (k261-cargo-2, the second review's design), each its own:
///   - `on_carried`: the request came on `carried.build-code`'s channel
///     (init's "carry.requests") - the asker holds that name;
///   - `asked`: CARRY_CODE is set;
///   - `signed`: the memory object init starts - the program's sealed
///     file - is /bin/rustc as /bin/signed lists it, by the keys trusted
///     at the root (CARRIED_TO's path, never the path the asker names);
///   - `dynamic`: that object is linked against shared libraries
///     (`dynamic`, read after the signature check sealed it).
/// A disk with no key trusted signs nothing: no build-code.
pub fn code_refusal(on_carried: bool, asked: bool, signed: bool, dynamic: Option<bool>) -> Option<&'static str> {
    if !asked {
        Some("not asked for")
    } else if !on_carried {
        Some("not asked on carried.build-code's channel: the asker does not hold it")
    } else if !signed {
        Some("the program is not /bin/rustc as /bin/signed lists it (or no key is trusted)")
    } else if dynamic != Some(true) {
        Some("the program is not linked against shared libraries")
    } else {
        None
    }
}

/// LoadFile (idl/imaged.idl, version 4), written into `out`: its length.
/// As `load`, for the unsigned library file named `name`.
pub fn load_file(name: &[u8], global: bool, count: u8, out: &mut [u8]) -> Option<usize> {
    let length = load(name, global, count, out)?;
    out[0] = OP_LOAD_FILE;
    out[1..3].copy_from_slice(&LOAD_FILE_VERSION.to_le_bytes());
    Some(length)
}

/// An answer read: its status and reason. None if it is not one.
pub fn prepared(message: &[u8]) -> Option<(u32, &str)> {
    let status = u32::from_le_bytes(message.get(..4)?.try_into().ok()?);
    let reason = core::str::from_utf8(&message[4..]).ok()?;
    Some((status, &reason[..floor(reason, REASON_MAX)]))
}

fn floor(text: &str, most: usize) -> usize {
    let mut at = text.len().min(most);
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// What imaged did with a Prepare, as the asker saw it.
#[derive(Debug, PartialEq, Eq)]
pub enum Answer<'a, H> {
    /// An answer, with the image if one came.
    Given { status: u32, reason: &'a str, image: Option<H> },
    /// No imaged, no answer within PATIENCE_TICKS, or one that could
    /// not be read.
    None,
    /// imaged ended while it held this request: the answer's channel
    /// closed with nothing on it (K216 step 7). init starts it again on
    /// the same "imaged" channel, so the request is worth sending once
    /// more.
    Gone,
}

/// What posix_spawn does next.
#[derive(Debug, PartialEq, Eq)]
pub enum Start<'a, H> {
    /// Hand init the file, as always.
    File,
    /// Hand init this image instead of the file.
    Image(H),
    /// ENOEXEC, with imaged's reason for the log.
    Refused(&'a str),
}

/// The way to imaged, for spawn.rs: on TheTaaJ a channel from the
/// registry; in the tests, a pretend one.
pub trait Ask {
    type Handle;
    /// Sends Prepare with the file's handle and waits for the answer,
    /// at most PATIENCE_TICKS; `reason` is where its text goes.
    fn ask<'a>(&mut self, request: &[u8], reason: &'a mut [u8; REASON_MAX]) -> Answer<'a, Self::Handle>;
    /// Lets go of a handle that came but is not used.
    fn close(&mut self, handle: Self::Handle);
}

/// The whole decision for one start: the program's first bytes (its
/// header and program headers, or all of it), its path for messages.
/// A static program, or one that is no ELF file libc can read, asks
/// nothing: the file goes to init as it always has.
pub fn decide<'a, A: Ask>(asker: &mut A, file: &[u8], path: &str, reason: &'a mut [u8; REASON_MAX]) -> Start<'a, A::Handle> {
    if dynamic(file) != Some(true) {
        return Start::File;
    }
    let mut request = [0u8; 7 + PATH_MAX];
    let Some(length) = prepare(path, &mut request) else {
        return Start::File;
    };
    // Asked once more if imaged went down with the request (K216 step 7:
    // init starts it again, and requests sent meanwhile wait on its
    // channel for the next one) - only once: a program whose request
    // itself ends imaged would end each new one too. The first answer's
    // reason is copied into `reason` - the second ask needs it free.
    let mut first_reason = [0u8; REASON_MAX];
    let answer = match asker.ask(&request[..length], &mut first_reason) {
        Answer::Gone => asker.ask(&request[..length], reason),
        Answer::Given { status, reason: text, image } => {
            let length = text.len();
            reason[..length].copy_from_slice(text.as_bytes());
            Answer::Given { status, reason: core::str::from_utf8(&reason[..length]).unwrap_or(""), image }
        }
        Answer::None => Answer::None,
    };
    match answer {
        Answer::Given { status: IMAGE, image: Some(image), .. } => Start::Image(image),
        Answer::Given { status: REFUSED, reason, image } => {
            if let Some(image) = image {
                asker.close(image);
            }
            Start::Refused(reason)
        }
        // NOT_DYNAMIC, NOT_NOW, IMAGE with no image, a status not known,
        // or no answer: as it always was (a program that needs its
        // libraries then fails as it did, ENOEXEC from the kernel).
        Answer::Given { image, .. } => {
            if let Some(image) = image {
                asker.close(image);
            }
            Start::File
        }
        Answer::None | Answer::Gone => Start::File,
    }
}

// ---- The float ABI (K216 with hardfloat-1) ---------------------------
//
// ELF says nothing of how floating-point values are passed: a program
// built soft float (in general registers) and a library built hard float
// (in SSE or FP/SIMD registers) link, and then pass each other garbage.
// So every program linked with libc carries a note saying which it is
// (`ABI_NOTE`, kept by user.ld in a PT_NOTE of its own), and imaged
// refuses to link a program with libraries of the other kind. A program
// with no note was built before the note, or not with libc: refused too,
// as its ABI is not known.

/// The note's name, with its 0 (ELF's notes are named; ours "TheTaaJ").
pub const NOTE_NAME: [u8; 8] = *b"TheTaaJ\0";
/// The note's type: the ABI the program was built for.
pub const NOTE_ABI: u32 = 1;
/// In its 4 bytes: set when floating-point values go in the floating-
/// point registers (SSE2 on x86_64, FP/SIMD on AArch64).
pub const ABI_HARD_FLOAT: u32 = 1;

/// What this code was built for: its target's own features, so the note
/// is right on whichever target builds it.
pub const BUILT_HARD_FLOAT: bool = cfg!(any(target_feature = "sse2", target_feature = "neon"));

/// The note, as it is in the file: name size, description size, type,
/// the name, the description.
#[repr(C, align(4))]
pub struct AbiNote {
    pub name_size: u32,
    pub description_size: u32,
    pub kind: u32,
    pub name: [u8; 8],
    pub abi: u32,
}

/// Every program's: libc's start is in the same object, so it is linked
/// whenever libc is, and user.ld keeps it (`.note.taaj.abi`).
/// Kept in the object by its exported name, not `#[used]`: Rust marks a
/// used static's section SHF_GNU_RETAIN, which makes the object - and,
/// by the host's ld.lld, the program - ELFOSABI_GNU, while TheTaaJ's own
/// ld.lld leaves 0: the same program came out one byte apart
/// (clang64-test's chello2). user.ld's KEEP is what keeps it linked.
#[cfg_attr(not(test), link_section = ".note.taaj.abi")]
#[export_name = "__taaj_abi_note"]
pub static ABI_NOTE: AbiNote = AbiNote {
    name_size: 8,
    description_size: 4,
    kind: NOTE_ABI,
    name: NOTE_NAME,
    abi: if BUILT_HARD_FLOAT { ABI_HARD_FLOAT } else { 0 },
};

/// The float ABI a program's note says it was built for: Some(true) for
/// hard float, Some(false) for soft, None if it has no such note (or
/// the file cannot be read). Read from its PT_NOTE segments.
pub fn hard_float(file: &[u8]) -> Option<bool> {
    const PT_NOTE: u32 = 4;
    let u16_at = |at: usize| Some(u16::from_le_bytes(file.get(at..at + 2)?.try_into().ok()?));
    let u32_at = |at: usize| Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?));
    let u64_at = |at: usize| Some(u64::from_le_bytes(file.get(at..at + 8)?.try_into().ok()?));
    if file.get(..4)? != b"\x7fELF" || file.get(4) != Some(&2) || file.get(5) != Some(&1) {
        return None;
    }
    let first = usize::try_from(u64_at(32)?).ok()?;
    let (size, count) = (usize::from(u16_at(54)?), usize::from(u16_at(56)?));
    for n in 0..count {
        let header = first.checked_add(n.checked_mul(size)?)?;
        if u32_at(header)? != PT_NOTE {
            continue;
        }
        let mut at = usize::try_from(u64_at(header + 8)?).ok()?;
        let end = at.checked_add(usize::try_from(u64_at(header + 32)?).ok()?)?;
        // Each note: its three words, its name and its description, each
        // padded to 4 bytes.
        while at.checked_add(12)? <= end {
            let (name_size, description_size, kind) = (u32_at(at)? as usize, u32_at(at + 4)? as usize, u32_at(at + 8)?);
            let name_at = at + 12;
            let description_at = name_at.checked_add(name_size.checked_add(3)? & !3)?;
            let next = description_at.checked_add(description_size.checked_add(3)? & !3)?;
            if next > end {
                break;
            }
            if kind == NOTE_ABI && file.get(name_at..name_at + name_size)? == NOTE_NAME && description_size == 4 {
                return Some(u32_at(description_at)? & ABI_HARD_FLOAT != 0);
            }
            at = next;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_program_waits_for_imaged_as_long_as_dlopen_does() {
        // A link imaged did in 204 ms under load must not make a
        // program "not a program" (night-b19-fix-21); 10 ms ticks.
        assert_eq!(super::PATIENCE_TICKS, super::LOAD_PATIENCE_TICKS);
        assert!(super::PATIENCE_TICKS * 10 >= 5_000);
    }

    use super::*;

    /// An ELF header and program headers of the given types and sizes.
    fn elf(headers: &[(u32, u64)]) -> Vec<u8> {
        let mut file = vec![0u8; 64 + 56 * headers.len()];
        file[..4].copy_from_slice(b"\x7fELF");
        file[4] = 2;
        file[5] = 1;
        file[32..40].copy_from_slice(&64u64.to_le_bytes());
        file[54..56].copy_from_slice(&56u16.to_le_bytes());
        file[56..58].copy_from_slice(&(headers.len() as u16).to_le_bytes());
        for (i, &(kind, size)) in headers.iter().enumerate() {
            let at = 64 + 56 * i;
            file[at..at + 4].copy_from_slice(&kind.to_le_bytes());
            file[at + 32..at + 40].copy_from_slice(&size.to_le_bytes());
        }
        file
    }

    /// An imaged that answers what the test gave it, and remembers what
    /// it was asked and what was let go of.
    #[derive(Default)]
    struct Pretend {
        answer: Option<(u32, &'static str, Option<u32>)>,
        /// How many asks, first, end with imaged gone (K216 step 7).
        gone: usize,
        asked: Vec<Vec<u8>>,
        closed: Vec<u32>,
    }

    impl Ask for Pretend {
        type Handle = u32;
        fn ask<'a>(&mut self, request: &[u8], reason: &'a mut [u8; REASON_MAX]) -> Answer<'a, u32> {
            self.asked.push(request.to_vec());
            if self.asked.len() <= self.gone {
                return Answer::Gone;
            }
            match self.answer {
                Some((status, text, image)) => {
                    reason[..text.len()].copy_from_slice(text.as_bytes());
                    Answer::Given { status, reason: core::str::from_utf8(&reason[..text.len()]).unwrap(), image }
                }
                None => Answer::None,
            }
        }
        fn close(&mut self, handle: u32) {
            self.closed.push(handle);
        }
    }

    /// A program linked with libc.so (its PT_DYNAMIC names a library).
    fn needing_a_library() -> Vec<u8> {
        with_dynamic(&[(1, 1), (0, 0)])
    }

    #[test]
    fn imaged_gone_with_the_request_is_asked_once_more() {
        // init starts it again on the same channel: the second answers.
        let mut imaged = Pretend { answer: Some((IMAGE, "", Some(7))), gone: 1, ..Default::default() };
        let mut reason = [0; REASON_MAX];
        assert_eq!(decide(&mut imaged, &needing_a_library(), "/dchello", &mut reason), Start::Image(7));
        assert_eq!(imaged.asked.len(), 2);
        assert_eq!(imaged.asked[0], imaged.asked[1], "the same request, sent again");
    }

    #[test]
    fn a_refusal_after_imaged_came_back_keeps_its_reason() {
        let mut imaged = Pretend { answer: Some((REFUSED, "its library libmissing.so is not in /system/lib", None)), gone: 1, ..Default::default() };
        let mut reason = [0; REASON_MAX];
        assert_eq!(
            decide(&mut imaged, &needing_a_library(), "/dynmissing", &mut reason),
            Start::Refused("its library libmissing.so is not in /system/lib")
        );
    }

    #[test]
    fn a_first_answer_keeps_its_reason_and_is_not_asked_again() {
        let mut imaged = Pretend { answer: Some((REFUSED, "why not", Some(9))), ..Default::default() };
        let mut reason = [0; REASON_MAX];
        assert_eq!(decide(&mut imaged, &needing_a_library(), "/x", &mut reason), Start::Refused("why not"));
        assert_eq!(imaged.asked.len(), 1);
        // An image that came with a refusal is let go of.
        assert_eq!(imaged.closed, vec![9]);
    }

    #[test]
    fn imaged_gone_twice_starts_the_file_as_before() {
        // Only once more: a request that ends imaged would end each new
        // one too. Then as with no imaged: the file, which the kernel
        // refuses for a program that needs its libraries (ENOEXEC).
        let mut imaged = Pretend { answer: Some((IMAGE, "", Some(7))), gone: 2, ..Default::default() };
        let mut reason = [0; REASON_MAX];
        assert_eq!(decide(&mut imaged, &needing_a_library(), "/dchello", &mut reason), Start::File);
        assert_eq!(imaged.asked.len(), 2);
    }

    #[test]
    fn no_answer_at_all_is_not_asked_again() {
        // Its patience (10 s) used up, or no imaged: not twice the wait.
        let mut imaged = Pretend { answer: None, ..Default::default() };
        let mut reason = [0; REASON_MAX];
        assert_eq!(decide(&mut imaged, &needing_a_library(), "/dchello", &mut reason), Start::File);
        assert_eq!(imaged.asked.len(), 1);
    }

    #[test]
    fn a_static_program_never_asks_even_with_imaged_gone() {
        // A static program is never imaged's: it starts as always,
        // whatever became of imaged (K216 step 7: "never broken").
        let file = elf(&[(1, 0x1000), (1, 0x200), (2, 0)]);
        let mut imaged = Pretend { gone: 5, ..Default::default() };
        let mut reason = [0; REASON_MAX];
        assert_eq!(decide(&mut imaged, &file, "/bin/chello", &mut reason), Start::File);
        assert!(imaged.asked.is_empty());
    }

    #[test]
    fn a_static_program_with_the_empty_dynamic_header_never_asks() {
        // As a program linked at a fixed address: LOADs and an empty
        // PT_DYNAMIC (every C program until aslr-c-1; the imaged tests'
        // chello-fixed still). A static PIE is the next test.
        let file = elf(&[(1, 0x1000), (1, 0x200), (2, 0)]);
        let mut imaged = Pretend { answer: Some((IMAGE, "", Some(7))), ..Default::default() };
        let mut reason = [0; REASON_MAX];
        assert_eq!(decide(&mut imaged, &file, "/bin/chello", &mut reason), Start::File);
        assert!(imaged.asked.is_empty());
    }

    /// A program whose PT_DYNAMIC holds these entries (tag, value).
    fn with_dynamic(entries: &[(u64, u64)]) -> Vec<u8> {
        let mut file = elf(&[(1, 0x1000), (2, 16 * entries.len() as u64)]);
        let at = file.len() as u64;
        file[64 + 56 + 8..64 + 56 + 16].copy_from_slice(&at.to_le_bytes());
        for (tag, value) in entries {
            file.extend_from_slice(&tag.to_le_bytes());
            file.extend_from_slice(&value.to_le_bytes());
        }
        file
    }

    #[test]
    fn a_static_pie_never_asks_and_one_naming_a_library_does() {
        // As /cat's: FLAGS_1 (PIE), DEBUG, RELA, RELASZ, and the end. A
        // DT_NEEDED after the end is not one.
        let pie = [(0x6fff_fffb, 0x0800_0001), (21, 0), (7, 0x40_6b88), (8, 816), (0, 0), (1, 5)];
        let file = with_dynamic(&pie);
        assert_eq!(dynamic(&file), Some(false));
        let mut imaged = Pretend { answer: Some((REFUSED, "no note", None)), ..Default::default() };
        let mut reason = [0; REASON_MAX];
        assert_eq!(decide(&mut imaged, &file, "/cat", &mut reason), Start::File);
        assert!(imaged.asked.is_empty());
        // The same with a library named, wherever it stands in the list.
        assert_eq!(dynamic(&with_dynamic(&[(1, 5), (7, 0x40_6b88), (0, 0)])), Some(true));
        assert_eq!(dynamic(&with_dynamic(&[(7, 0x40_6b88), (1, 5), (0, 0)])), Some(true));
        // Cut short: not known, so imaged is asked, and says why.
        let cut = with_dynamic(&pie);
        assert_eq!(dynamic(&cut[..cut.len() - 1]), Some(true));
    }

    #[test]
    fn what_is_not_an_elf_file_never_asks() {
        let mut imaged = Pretend::default();
        let mut reason = [0; REASON_MAX];
        for file in [&b"#!/bin/sh\n"[..], &[0u8; 100][..], &elf(&[(2, 16)])[..63]] {
            assert_eq!(decide(&mut imaged, file, "x", &mut reason), Start::File);
        }
        // Program headers said to be past the end.
        let mut file = elf(&[(2, 16)]);
        file[56] = 9;
        assert_eq!(dynamic(&file), None);
        assert!(imaged.asked.is_empty());
    }

    #[test]
    fn a_dynamic_program_asks_once_with_the_decided_request() {
        let file = elf(&[(1, 0x1000), (2, 0x150)]);
        let mut imaged = Pretend { answer: Some((IMAGE, "", Some(7))), ..Default::default() };
        let mut reason = [0; REASON_MAX];
        assert_eq!(decide(&mut imaged, &file, "/bin/hello", &mut reason), Start::Image(7));
        let mut wanted = vec![OP_PREPARE, 1, 0, 0, 0, 10, 0];
        wanted.extend_from_slice(b"/bin/hello");
        assert_eq!(imaged.asked, vec![wanted]);
        // PT_INTERP alone is enough.
        assert_eq!(dynamic(&elf(&[(3, 20)])), Some(true));
    }

    #[test]
    fn each_answer_does_what_was_decided() {
        let file = elf(&[(2, 0x150)]);
        let mut reason = [0; REASON_MAX];
        // REFUSED: ENOEXEC with the reason; an image sent anyway is let go.
        let mut imaged = Pretend { answer: Some((REFUSED, "libm.so not in the store", Some(9))), ..Default::default() };
        assert_eq!(decide(&mut imaged, &file, "p", &mut reason), Start::Refused("libm.so not in the store"));
        assert_eq!(imaged.closed, vec![9]);
        // NOT_DYNAMIC, NOT_NOW, an unknown status, IMAGE without an
        // image, and no answer at all: the file, as always.
        for answer in [Some((NOT_DYNAMIC, "", None)), Some((NOT_NOW, "busy", None)), Some((77, "", Some(4))), Some((IMAGE, "", None)), None] {
            let mut imaged = Pretend { answer, ..Default::default() };
            assert_eq!(decide(&mut imaged, &file, "p", &mut reason), Start::File);
            assert_eq!(imaged.closed, if answer == Some((77, "", Some(4))) { vec![4] } else { vec![] });
        }
    }

    #[test]
    fn a_long_path_is_cut_and_an_answer_is_read_back() {
        let path = "é".repeat(PATH_MAX);
        let mut out = vec![0u8; 8 + PATH_MAX];
        let length = prepare(&path, &mut out).unwrap();
        let sent = u16::from_le_bytes([out[5], out[6]]) as usize;
        assert!(sent <= PATH_MAX && sent % 2 == 0 && length == 7 + sent);
        let mut answer = 2u32.to_le_bytes().to_vec();
        answer.extend_from_slice("x".repeat(300).as_bytes());
        assert_eq!(prepared(&answer), Some((2, &*"x".repeat(REASON_MAX))));
        assert_eq!(prepared(&[1, 0]), None);
    }

    /// A program with a PT_NOTE holding `notes` (bytes) at the end.
    fn with_notes(notes: &[u8]) -> Vec<u8> {
        let mut file = elf(&[(4, notes.len() as u64)]);
        let at = file.len();
        file[64 + 8..64 + 16].copy_from_slice(&(at as u64).to_le_bytes());
        file.extend_from_slice(notes);
        file
    }

    fn note(name: &[u8], kind: u32, description: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(name.len() as u32).to_le_bytes());
        out.extend_from_slice(&(description.len() as u32).to_le_bytes());
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(name);
        out.resize((out.len() + 3) & !3, 0);
        out.extend_from_slice(description);
        out.resize((out.len() + 3) & !3, 0);
        out
    }

    #[test]
    fn the_float_abi_is_read_from_the_note() {
        assert_eq!(hard_float(&with_notes(&note(b"TheTaaJ\0", NOTE_ABI, &1u32.to_le_bytes()))), Some(true));
        assert_eq!(hard_float(&with_notes(&note(b"TheTaaJ\0", NOTE_ABI, &0u32.to_le_bytes()))), Some(false));
        // After another note (a GNU build id), and as the bytes of ABI_NOTE.
        let mut both = note(b"GNU\0", 3, &[7; 20]);
        // SAFETY (a test): ABI_NOTE is plain integers, 28 bytes.
        let ours = unsafe { core::slice::from_raw_parts((&ABI_NOTE as *const AbiNote).cast::<u8>(), core::mem::size_of::<AbiNote>()) };
        both.extend_from_slice(ours);
        assert_eq!(hard_float(&with_notes(&both)), Some(BUILT_HARD_FLOAT));
    }

    #[test]
    fn no_note_or_another_note_is_not_known() {
        assert_eq!(hard_float(&elf(&[(1, 100)])), None);
        assert_eq!(hard_float(&with_notes(&note(b"GNU\0", NOTE_ABI, &1u32.to_le_bytes()))), None);
        assert_eq!(hard_float(&with_notes(&note(b"TheTaaJ\0", 2, &1u32.to_le_bytes()))), None);
        // A note running past its segment.
        let mut cut = note(b"TheTaaJ\0", NOTE_ABI, &1u32.to_le_bytes());
        cut.truncate(20);
        assert_eq!(hard_float(&with_notes(&cut)), None);
        assert_eq!(hard_float(b"not a program"), None);
    }

    #[test]
    fn a_load_is_laid_out_as_the_protocol_says() {
        // op 2, version 3, flags 1 (global), 3 images, the name's length,
        // the name: what protocols' Load::encode writes (idl/abi.lock:
        // "Load 2 version:u16 flags:u16 count:u8 length:u16 name:text").
        let mut out = [0u8; 64];
        let n = load(b"libm.so", true, 3, &mut out).unwrap();
        assert_eq!(&out[..n], b"\x02\x03\x00\x01\x00\x03\x07\x00libm.so");
        assert_eq!(load(b"libm.so", false, 1, &mut out).map(|_| out[3]), Some(0));
        assert_eq!(load(&[b'a'; NAME_MAX + 1], false, 1, &mut out), None);
        assert_eq!(load(b"libm.so", false, 1, &mut [0u8; 8]), None);
        assert_eq!(image(4, true), [3, 4, 1]);
        assert_eq!(image(0, false), [3, 0, 0]);
        // Reserve 4 low:i64 high:i64 (version 3, shlib-9).
        let r = reserve(-1088, -64);
        assert_eq!(r[0], 4);
        assert_eq!(i64::from_le_bytes(r[1..9].try_into().unwrap()), -1088);
        assert_eq!(i64::from_le_bytes(r[9..].try_into().unwrap()), -64);
    }

    #[test]
    fn only_names_in_the_system_library_are_asked_for() {
        assert_eq!(library_name(b"libm.so"), Some(&b"libm.so"[..]));
        assert_eq!(library_name(b"/system/lib/libm.so"), Some(&b"libm.so"[..]));
        for refused in [&b"/home/me/libevil.so"[..], b"./libm.so", b"../lib/libm.so", b"", b"/system/lib/", b"/system/lib/sub/libm.so", b".hidden.so"] {
            assert_eq!(library_name(refused), None, "{:?}", core::str::from_utf8(refused));
        }
    }

    /// k261-macros-2: a path outside /system is an unsigned file, known
    /// by its last part; names and /system are never.
    #[test]
    fn only_paths_outside_the_system_are_unsigned_files() {
        assert_eq!(unsigned_name(b"/home/ann/p/target/debug/deps/libd-1a2b.so"), Some(&b"libd-1a2b.so"[..]));
        assert_eq!(unsigned_name(b"./libd.so"), Some(&b"libd.so"[..]));
        assert_eq!(unsigned_name(b"target/libd.so"), Some(&b"libd.so"[..]));
        for refused in [&b"libd.so"[..], b"/system/lib/libm.so", b"/system/lib/sub/libm.so", b"/system/bin/x.so", b"/system", b"/tmp/", b"/tmp/.libd.so", b"", b"/"] {
            assert_eq!(unsigned_name(refused), None, "{:?}", core::str::from_utf8(refused));
        }
        let long = [b'a'; NAME_MAX + 1];
        let mut path = b"/tmp/".to_vec();
        path.extend_from_slice(&long);
        assert_eq!(unsigned_name(&path), None);
        assert_eq!(unsigned_name(&path[..path.len() - 1]).map(<[u8]>::len), Some(NAME_MAX));
    }

    /// k261-macros-2: what imaged refuses of an unsigned library.
    #[test]
    fn an_unsigned_library_never_takes_a_signed_ones_name() {
        assert_eq!(unsigned_refusal("libd-1a2b.so", 4096, false, false), None);
        assert!(unsigned_refusal("libc.so", 4096, false, true).unwrap().contains("/system/lib"));
        assert!(unsigned_refusal("libc.so", 4096, true, true).unwrap().contains("/system/lib"), "the signed name wins");
        assert!(unsigned_refusal("libd.so", 4096, true, false).unwrap().contains("already"));
        for name in ["", "a/b.so", ".libd.so"] {
            assert!(unsigned_refusal(name, 4096, false, false).unwrap().contains("never a path"), "{name}");
        }
        assert!(unsigned_refusal(&"a".repeat(NAME_MAX + 1), 4096, false, false).is_some());
        assert_eq!(unsigned_refusal(&"a".repeat(NAME_MAX), 4096, false, false), None);
        assert!(unsigned_refusal("libd.so", 0, false, false).unwrap().contains("empty"));
        assert!(unsigned_refusal("libd.so", UNSIGNED_MAX + 1, false, false).unwrap().contains("128 MiB"));
        assert_eq!(unsigned_refusal("libd.so", UNSIGNED_MAX, false, false), None);
    }

    /// k261-cargo-2, second review: a start of the system's rustc asks
    /// init for build-code - on carried.build-code's channel only from a
    /// program holding that name - and no other start asks.
    #[test]
    fn only_a_start_of_the_system_s_rustc_asks_for_build_code() {
        let cargo = ["files", "init", "carried.build-code", "imaged"];
        let plain = ["files", "init", "imaged"];
        assert!(asks_code("bin/rustc"));
        assert!(asks_on_carried(&cargo, "bin/rustc"));
        assert!(!asks_on_carried(&plain, "bin/rustc"), "asked on init's channel: init hands nothing");
        assert!(!asks_on_carried(&["carried.build-codes", "build-code"], "bin/rustc"), "only that name");
        for other in ["target/debug/build/hello-1a2b/build-script-build", "target/debug/deps/hello-1a2b", "home/ann/rustc", "rustc", "bin/rustc2", "bin/rustcx", "bin/cargo", "/bin/rustc", "system/bin/rustc", "bin/sh"] {
            assert!(!asks_code(other), "{other}");
            assert!(!asks_on_carried(&cargo, other), "{other}");
        }
        assert!(is_carried("carried.build-code") && !is_carried("build-code"));
        assert_eq!(CARRIED_PREFIX, "carried.", "the registry's and servicefile's");
        assert_eq!(CARRIED_CODE.strip_prefix(CARRIED_PREFIX), Some(CODE_NAME));
    }

    /// k261-cargo-2, second review: init's four checks, each refusing on
    /// its own - every one of them is needed.
    #[test]
    fn init_hands_build_code_only_when_all_four_hold() {
        assert_eq!(code_refusal(true, true, true, Some(true)), None);
        assert!(code_refusal(false, true, true, Some(true)).unwrap().contains("channel"), "not asked on carried.build-code's channel");
        assert!(code_refusal(true, false, true, Some(true)).unwrap().contains("not asked"), "no CARRY_CODE");
        assert!(code_refusal(true, true, false, Some(true)).unwrap().contains("signed"), "not the signed /bin/rustc");
        assert!(code_refusal(true, true, true, Some(false)).unwrap().contains("shared libraries"), "a static rustc");
        assert!(code_refusal(true, true, true, None).is_some(), "not an ELF file libc reads");
        assert!(code_refusal(false, false, false, None).is_some());
    }

    /// k261-cargo-2, second review: every program build-code is asked
    /// for is one /bin/signed hashes - in /bin, no deeper - never in
    /// /system, which Trust::check takes as signed by its path.
    #[test]
    fn carried_to_programs_are_hashed() {
        for &(_, to) in CARRIED_TO {
            let name = to.strip_prefix("bin/").unwrap_or_else(|| panic!("{to}: not in /bin"));
            assert!(!name.is_empty() && !name.contains('/'), "{to}: one name in /bin");
        }
    }

    /// k261-cargo-2: no withheld name is ever handed down - build-code
    /// not by rustc to its linker, a project's `linker = "./evil"` or
    /// anything a proc-macro starts; and since the second review a
    /// carried name to no program, /bin/rustc included (init hands it
    /// build-code itself).
    #[test]
    fn a_withheld_name_is_never_handed_down() {
        for name in ["build-code", "carried.build-code", "carried.x"] {
            assert_eq!(handed_on(name), None, "{name}");
        }
        assert_eq!(handed_on("files"), Some(("files", "files")));
        assert!(withheld("build-code") && withheld("carried.build-code") && withheld("carried.x"));
        assert!(!withheld("files") && !withheld("build-codes") && !withheld("build") && !withheld("imaged"));
    }

    /// k261-cargo-2: what a started program gets of `listed`, and that
    /// every failure refuses the start.
    #[test]
    fn a_start_gets_a_namespace_of_its_own_whenever_something_is_withheld() {
        let plain = ["files", "init", "imaged", "swap"];
        let rustc = ["files", "init", "build-code", "imaged"];
        let cargo = ["files", "init", "carried.build-code", "imaged"];
        // Nothing withheld: a copy, as before.
        assert_eq!(handing(&plain), Handing::Same);
        // A holder of build-code (an older namespace): its own, without it.
        assert_eq!(handing(&rustc), Handing::Own);
        let kept: Vec<_> = rustc.iter().filter_map(|name| handed_on(name)).collect();
        assert_eq!(kept, [("files", "files"), ("init", "init"), ("imaged", "imaged")]);
        // cargo: its own for each, /bin/rustc's too - without the carried name.
        assert_eq!(handing(&cargo), Handing::Own);
        let kept: Vec<_> = cargo.iter().filter_map(|name| handed_on(name)).collect();
        assert_eq!(kept, [("files", "files"), ("init", "init"), ("imaged", "imaged")]);
        // Only withheld names: nothing at all.
        assert_eq!(handing(&["build-code"]), Handing::Nothing);
        assert_eq!(handing(&["carried.build-code"]), Handing::Nothing);
        assert_eq!(handing::<&str>(&[]), Handing::Same, "no names: as before");
        // A failed narrow fails closed: an error, the copy never made.
        let copied = core::cell::Cell::new(false);
        let copy = || {
            copied.set(true);
            Some(7)
        };
        assert_eq!(registry_for(Handing::Own, copy, || Err::<u32, &str>("refused")), Err("refused"));
        assert!(!copied.get(), "a failed narrow fell back to a copy");
        assert_eq!(registry_for(Handing::Own, copy, || Ok::<u32, &str>(9)), Ok(Some(9)));
        assert_eq!(registry_for(Handing::Nothing, copy, || Ok::<u32, &str>(9)), Ok(None));
        assert!(!copied.get());
        assert_eq!(registry_for(Handing::Same, copy, || Err::<u32, &str>("not asked")), Ok(Some(7)));
        assert!(copied.get());
    }

    /// LoadFile 5 version:u16 flags:u16 count:u8 length:u16 name:text
    /// (version 4): Load's fields under its own number.
    #[test]
    fn load_file_is_written_as_the_protocol_says() {
        let mut out = [0u8; 64];
        let n = load_file(b"libd.so", true, 3, &mut out).unwrap();
        assert_eq!(&out[..n], &[5, 4, 0, 1, 0, 3, 7, 0, b'l', b'i', b'b', b'd', b'.', b's', b'o']);
        assert_eq!(load_file(&[b'a'; NAME_MAX + 1], false, 1, &mut out), None);
        assert_eq!(load_file(b"libd.so", false, 1, &mut out[..10]), None);
    }
}
