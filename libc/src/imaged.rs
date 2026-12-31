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

/// The protocol's version libc speaks (idl/imaged.idl): Prepare's, and
/// Load's and LoadFile's below. 5 (loader-safe-1) is 1's Prepare, 3's
/// Load and 4's LoadFile, each taking WORKING answers.
pub const VERSION: u16 = WORKING_VERSION;
/// Prepare's operation number (idl/imaged.idl).
pub const OP_PREPARE: u8 = 1;
/// Version 2's (shlib-8): Load, a library for this running process, and
/// Image, one of its images, sent before it on a channel of its own.
/// Version 3 (shlib-9): Reserve after the images, the free part of this
/// process's thread-local reserve - a library with thread-locals goes in
/// it. Load says 5: 3's, taking WORKING answers (loader-safe-1).
pub const LOAD_VERSION: u16 = WORKING_VERSION;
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
    dynamic_by(file, |offset, size| needs_a_library(file, offset, size))
}

/// `dynamic`, for a reader that has only the file's first bytes in
/// `head` (init's build-code check, durable-saves-1: read with a
/// deadline, never mapped): the ELF header and the program headers are
/// read from `head` (None if they are not wholly in it), and whether a
/// PT_DYNAMIC at `offset`, `size` bytes, names a library is `needs`'s -
/// `needs_a_library` on the whole file for `dynamic`, so the two cannot
/// differ.
pub fn dynamic_by(head: &[u8], mut needs: impl FnMut(u64, u64) -> bool) -> Option<bool> {
    const PT_DYNAMIC: u32 = 2;
    const PT_INTERP: u32 = 3;
    let file = head;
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
        if kind == PT_INTERP || (kind == PT_DYNAMIC && needs(offset, file_size)) {
            return Some(true);
        }
    }
    Some(false)
}

/// Whether the dynamic section at `offset`, `size` bytes of it, names a
/// library - or cannot be read, being past the end of the file.
fn needs_a_library(file: &[u8], offset: u64, size: u64) -> bool {
    let section = usize::try_from(offset).ok().zip(usize::try_from(size).ok());
    let Some(entries) = section.and_then(|(at, size)| file.get(at..at.checked_add(size)?)) else {
        return size > 0;
    };
    names_a_library(entries)
}

/// Whether a dynamic section's `entries` name a library (DT_NEEDED
/// before DT_NULL).
pub fn names_a_library(entries: &[u8]) -> bool {
    const DT_NULL: u64 = 0;
    const DT_NEEDED: u64 = 1;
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
/// LoadFile (idl/imaged.idl, version 4; sent as 5, taking WORKING
/// answers, loader-safe-1).
pub const LOAD_FILE_VERSION: u16 = WORKING_VERSION;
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
// /bin/rustc by a program holding `carried.build-code` asks for
// build-code (abi::init::CARRY_CODE) on that name's channel and sends
// the program's sealed file, not an image (on "init" init ignores the
// flag: the third review). init hands build-code (a startup handle,
// abi::startup::CODE, SEND alone) only if the request came on that
// channel, asked for it, and the file is the signed /bin/rustc, no
// larger, dynamic, with no argument that loads other code into rustc -
// checked on that very object, which init then has imaged prepare and
// starts (`code_refusal`); the asker gets its process handle with KILL
// alone. With every thread init checks on taken, it answers busy, and
// the start is asked again, then made without build-code.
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
// and so does a dependency's proc-macro and a library passed with
// `--extern`: each can use rustc's build-code to load more code into
// rustc, or act for a program rustc starts. Holding carried.build-code
// is so being able to run code with build-code inside a rustc; and a
// build script, which holds none, writes files cargo uses - a proc-macro
// in target/deps it overwrote is loaded by the next rustc given
// build-code. Such code cannot hand the handle itself on (it has no
// TRANSFER), and a /bin/rustc it starts asks nothing. The rule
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
/// (abi::init::CARRY_CODE), or None: it hands it. init's checks
/// (k261-cargo-2, the second review's design and the third's), each its
/// own:
///   - `asked`: CARRY_CODE is set;
///   - `on_carried`: the request came on `carried.build-code`'s channel
///     (init's "carry.requests") - the asker holds that name;
///   - `named`: the program is started as /bin/rustc, the path init
///     checks the signature of (the fourth review): rustc finds its
///     standard library and codegen backends by its own path, so the
///     signed file started as /tmp/x/bin/rustc would take /tmp/x's;
///   - `fits`: the memory object init starts is no larger than the file
///     /bin/signed lists, rounded up to a page, and zero past it
///     (`object_fits`);
///   - `signed`: that object - the program's sealed file - is /bin/rustc
///     as /bin/signed lists it, by the keys trusted at the root
///     (CARRIED_TO's path, never the path the asker names);
///   - `dynamic`: that object is linked against shared libraries
///     (`dynamic`, read after the signature check sealed it);
///   - `arguments`: `code_arguments_refusal`'s answer for its arguments.
/// A disk with no key trusted signs nothing: no build-code.
pub fn code_refusal(on_carried: bool, asked: bool, named: bool, fits: bool, signed: bool, dynamic: Option<bool>, arguments: Option<&'static str>) -> Option<&'static str> {
    if !asked {
        Some("not asked for")
    } else if !on_carried {
        Some("not asked on carried.build-code's channel: the asker does not hold it")
    } else if !named {
        Some("the program is started from another path than /bin/rustc (rustc finds its standard library by its own)")
    } else if !fits {
        Some("the program's memory is larger than /bin/rustc as /bin/signed lists it")
    } else if !signed {
        Some("the program is not /bin/rustc as /bin/signed lists it (or no key is trusted)")
    } else if dynamic != Some(true) {
        Some("the program is not linked against shared libraries")
    } else {
        arguments
    }
}

/// Whether a start's file - the path it is started as, Run's `file` -
/// is `program` (CARRIED_TO's, from the root), the path whose signature
/// init checks: code_refusal's `named` (k261-cargo-2's fourth review).
/// Exactly that path: a copy of the signed file anywhere else - or the
/// same file by another spelling - would be started as itself, and rustc
/// finds its standard library from there.
pub fn started_as(file: &str, program: &str) -> bool {
    file.strip_prefix('/') == Some(program)
}

/// How init serves a start request (k261-cargo-2's third review).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Serving {
    /// On init's loop, as any start: CARRY_CODE was not asked, or was
    /// asked on "init" - where init ignores it (takes it off and starts
    /// the program as it came, doing no imaged or file-service work any
    /// other start would not).
    Here,
    /// On a thread of init's: asked on carried.build-code's channel, a
    /// thread free.
    Thread,
    /// Refused, busy: asked on that channel with every thread taken, or
    /// once a shutdown has begun. Never on the loop - hashing rustc and
    /// waiting on imaged and the file service there would stop init
    /// supervising, for anyone who could send a request.
    Busy,
}

/// `asks`: CARRY_CODE in the request; `on_carried`: it came on
/// carried.build-code's channel; `free_thread`: fewer than init's most
/// are checking starts now; `shutting_down`: init is ending its services.
pub fn carry_serving(asks: bool, on_carried: bool, free_thread: bool, shutting_down: bool) -> Serving {
    if !(asks && on_carried) {
        Serving::Here
    } else if shutting_down || !free_thread {
        Serving::Busy
    } else {
        Serving::Thread
    }
}

/// Whether a request asking for build-code is one init takes (k261-
/// cargo-2): a program's file to start (`image`), not an exec, not
/// started stopped - its process handle would come back with DEBUG, for
/// the asker to change rustc's memory and registers while it holds
/// build-code (the third review) - and with a reply channel of the
/// asker's own (`replies_apart`), which a busy answer hands the handles
/// back on.
pub fn carried_request_ok(image: bool, exec: bool, stopped: bool, replies_apart: bool) -> bool {
    image && !exec && !stopped && replies_apart
}

/// Whether the memory object init starts, `have` bytes, is the signed
/// file of `size` bytes and no more (the third and fourth reviews). An
/// object is whole pages of the kernel's (`page`, call::PAGE_SIZE: what
/// memory_object.rs counts frames by), or - a paged object - exactly the
/// size it was made with; which one is the object's own: a size that is
/// no whole number of pages must be the file's exactly, a whole number
/// no more than the file rounded up to a page. Bytes past what
/// /bin/signed hashes are then only the last page's rest, which init
/// checks are zero. An empty file is no program.
pub fn object_fits(have: u64, size: u64, page: u64) -> bool {
    size > 0
        && page > 0
        && match have % page {
            0 => have >= size && size.checked_next_multiple_of(page).is_some_and(|whole| have <= whole),
            _ => have == size,
        }
}

/// Why rustc may not be started with build-code given these arguments
/// (`words`), or None (k261-cargo-2's third to fifth reviews).
///
/// **Not the guard.** What keeps code other than proc-macros out of a
/// rustc given build-code is the release rustc itself: it takes no `-Z`
/// option, no unstable target and no unstable feature unless
/// RUSTC_BOOTSTRAP says so (rustc 1.100's UnstableFeatures reads that
/// variable alone), and init takes RUSTC_BOOTSTRAP out of its
/// environment (`environment_kept`). This is a cheap second line,
/// which an asker can sidestep: it chooses rustc's whole namespace, so
/// what a path means to rustc - its sysroot (/lib/rustlib), a target
/// file, an argument file - is the asker's to say.
///
/// Read as rustc's getopts reads its arguments, it refuses:
///   - any `-Z` (codegen backends, LLVM plugins, ...), alone or in a
///     group of short options (`-OZx`, `-vZ x`): a word with one dash
///     whose letters, up to the first that takes a value, include Z;
///   - `--target` naming a `.json` file, and `--sysroot`, in both
///     spellings (`--x y`, `--x=y`).
/// A word `@PATH` - an argument file, which cargo writes when the
/// arguments do not fit a request (E2BIG) - is taken unread (the fifth
/// review: init reading a file through the asker's namespace could be
/// made to read for ever, and lend its memory to the asker's service,
/// for a check the asker could sidestep anyway). `--extern` proc-macros
/// stay: they are what build-code is for.
pub fn code_arguments_refusal<'a>(words: impl IntoIterator<Item = &'a [u8]>) -> Option<&'static str> {
    let mut check = ArgumentCheck { target_next: false };
    for word in words {
        if word.starts_with(b"@") {
            // Unread: whatever it says, the value of a `--target` before
            // it among it.
            check.target_next = false;
            continue;
        }
        if let refused @ Some(_) = check.word(word) {
            return refused;
        }
    }
    None
}

/// The most argument files init names, one line each, for one start
/// (k261-cargo-2's sixth review): an asker's thousand `@` words make five
/// lines of init's log, not a thousand.
pub const ARGFILES_SAID: usize = 4;

/// The argument files (`@PATH` words) of a start, as init says them
/// unread: the first ARGFILES_SAID, in order, and how many more.
pub struct UnreadFiles<'a> {
    first: [&'a [u8]; ARGFILES_SAID],
    count: usize,
}

impl<'a> UnreadFiles<'a> {
    pub fn of(words: impl IntoIterator<Item = &'a [u8]>) -> Self {
        let mut files = UnreadFiles { first: [&[]; ARGFILES_SAID], count: 0 };
        for path in words.into_iter().filter_map(|word| word.strip_prefix(b"@")) {
            if let Some(slot) = files.first.get_mut(files.count) {
                *slot = path;
            }
            files.count += 1;
        }
        files
    }

    /// The paths said one by one.
    pub fn said(&self) -> &[&'a [u8]] {
        &self.first[..self.count.min(ARGFILES_SAID)]
    }

    /// How many more there are, said as a number.
    pub fn more(&self) -> usize {
        self.count.saturating_sub(ARGFILES_SAID)
    }
}

/// The longest part of an untrusted string init's log shows.
pub const ESCAPED_MAX: usize = 200;

/// An untrusted string - a program's name, a path, an asker's word - as
/// init's log shows it (k261-cargo-2's fifth review): printable ASCII as
/// it is, a backslash doubled, every other byte `\xNN` - so no line of
/// the log is made by the asker - and cut after ESCAPED_MAX bytes, then
/// "...".
pub struct Escaped<'a>(pub &'a [u8]);

impl core::fmt::Display for Escaped<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        for &byte in self.0.iter().take(ESCAPED_MAX) {
            match byte {
                b'\\' => f.write_str("\\\\")?,
                0x20..=0x7e => core::fmt::Write::write_char(f, char::from(byte))?,
                _ => write!(f, "\\x{byte:02x}")?,
            }
        }
        if self.0.len() > ESCAPED_MAX {
            f.write_str("...")?;
        }
        Ok(())
    }
}

/// `code_arguments_refusal`'s look at one word after another.
struct ArgumentCheck {
    /// The word before was `--target`: this one is its value.
    target_next: bool,
}

impl ArgumentCheck {
    fn word(&mut self, word: &[u8]) -> Option<&'static str> {
        let target = Some("its arguments name a target file (--target FILE.json)");
        if core::mem::take(&mut self.target_next) && word.ends_with(b".json") {
            return target;
        }
        if word == b"--sysroot" || word.starts_with(b"--sysroot=") {
            return Some("its arguments name another sysroot (--sysroot)");
        }
        if word == b"--target" {
            self.target_next = true;
            return None;
        }
        if word.strip_prefix(b"--target=").is_some_and(|value| value.ends_with(b".json")) {
            return target;
        }
        if word.starts_with(b"--") {
            return None;
        }
        // One dash: short options, as getopts reads them - each letter
        // one, those that take no value (-h -g -O -v -V) followed by the
        // next; the first that takes one has the rest of the word, or
        // the next word, for its value.
        for &letter in word.strip_prefix(b"-").unwrap_or(&[]) {
            match letter {
                b'Z' => return Some("its arguments give rustc a -Z option (codegen backends, plugins: unstable, not for a rustc given build-code)"),
                b'h' | b'g' | b'O' | b'v' | b'V' => continue,
                _ => break,
            }
        }
        None
    }
}

/// Whether an environment entry is passed to a rustc given build-code
/// (k261-cargo-2's third and fourth reviews): every one but
/// RUSTC_BOOTSTRAP, which lets a release rustc take -Z options and
/// unstable features, and RUST_TARGET_PATH, where it would look for a
/// target named without `.json` as a file of the asker's.
pub fn environment_kept(entry: &[u8]) -> bool {
    let named = |name: &[u8]| entry == name || entry.strip_prefix(name).is_some_and(|rest| rest.starts_with(b"="));
    !(named(b"RUSTC_BOOTSTRAP") || named(b"RUST_TARGET_PATH"))
}

/// How often a start asking for build-code is asked again when init
/// answers busy (abi::init::BUSY), and what then (k261-cargo-2's third
/// and fourth reviews).
pub const CARRY_BUSY_TRIES: u64 = 8;

/// What an asker does after its `busy`th busy answer (from 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterBusy {
    /// Asks again after this many ticks: longer each time, with a part
    /// drawn from `seed` - askers that met a busy init together do not
    /// ask again together. Some 2 to 3 s in all.
    Again(u64),
    /// Gives up asking for build-code: libc's posix_spawn starts the
    /// program without it, and says this line on standard error - never
    /// silently (the fourth review); the shell starts nothing.
    Without(&'static str),
}

pub fn after_busy(busy: u64, seed: u64) -> AfterBusy {
    if busy >= CARRY_BUSY_TRIES {
        AfterBusy::Without("rustc started without build-code: init busy")
    } else {
        // Fibonacci hashing: the seed's every bit moves the draw.
        let drawn = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 60;
        AfterBusy::Again(10 + 5 * busy + drawn)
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

/// What an imaged answers, NOT_NOW, to a request of a version it does
/// not know - every imaged before version 5 to every request libc now
/// sends.
pub const UNKNOWN_VERSION: &str = "a version or flags this imaged does not know";
/// What each request was sent as before version 5 (loader-safe-1's
/// second review): Prepare 1, Load 3, LoadFile 4 - the same bytes but
/// the version, and no WORKING answers.
pub const PREPARE_OLD_VERSION: u16 = 1;
pub const LOAD_OLD_VERSION: u16 = 3;
pub const LOAD_FILE_OLD_VERSION: u16 = 4;

/// The version to ask `request` again with, once, after an answer of
/// `status` and `reason`: an imaged from before version 5 (a new
/// program, an old system) refuses version 5 as not known - then the
/// request's old version. None for any other answer, for a request
/// already of an old version, or one that is none of the three.
pub fn older_version(request: &[u8], status: u32, reason: &str) -> Option<u16> {
    if status != NOT_NOW || reason != UNKNOWN_VERSION {
        return None;
    }
    if u16::from_le_bytes(request.get(1..3)?.try_into().ok()?) < WORKING_VERSION {
        return None;
    }
    match *request.first()? {
        OP_PREPARE => Some(PREPARE_OLD_VERSION),
        OP_LOAD => Some(LOAD_OLD_VERSION),
        OP_LOAD_FILE => Some(LOAD_FILE_OLD_VERSION),
        _ => None,
    }
}

/// `request` (Prepare, Load or LoadFile) made one of `version`.
pub fn set_version(request: &mut [u8], version: u16) {
    if let Some(at) = request.get_mut(1..3) {
        at.copy_from_slice(&version.to_le_bytes());
    }
}

/// WORKING (version 5, loader-safe-1): not an answer - imaged is still
/// at this request and has got on with it since it last said so (a
/// program's file copied from a slow disk, a big link). The asker waits
/// its patience again from this; the answer still comes on the same
/// channel. Sent only for a request of WORKING_VERSION or later, at most
/// every `WORKING_EVERY_NS`, never while it waits on a disk that stopped
/// answering (that copy is refused within 3 s), nor once a copy has gone
/// on 10 s and reads under 1 MiB between two (it is refused then), and
/// no copy goes on past a minute (loader-safe-1's second review). An
/// asker queued behind another's slow request hears nothing until imaged
/// takes its own, so its start fails after its 10 s - one asker at a
/// time, as always; the minute is the most a slow disk holds the others
/// up.
pub const WORKING: u32 = 4;
/// The first version whose requests take WORKING answers.
pub const WORKING_VERSION: u16 = 5;
/// How often imaged says WORKING while it gets on with a request: well
/// inside the asker's patience (PATIENCE_TICKS, 10 s).
pub const WORKING_EVERY_NS: u64 = 2_000_000_000;
/// The most WORKING answers an asker waits past for one request: a
/// bound for an imaged gone wrong, not for any real start.
pub const WORKING_MOST: u32 = 300;
/// The longest an asker waits for one request, WORKING or not, from
/// when it was sent: 10 minutes, in 10 ms ticks. Each WORKING gives the
/// asker its patience again, so WORKING_MOST alone would be 300 times
/// 10 s - 50 minutes - from an imaged that says WORKING just before each
/// patience runs out (loader-safe-1's second review).
pub const WAIT_MOST_TICKS: u64 = 60_000;

/// An asker's wait for one answer (posix_spawn, dlopen, the shell's and
/// init's starts): its patience from the last word imaged said, the
/// WORKINGs counted, all within WAIT_MOST_TICKS of the ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Waiting {
    since: u64,
    taken: u32,
}

impl Waiting {
    /// Asked at tick `now`.
    pub fn new(now: u64) -> Waiting {
        Waiting { since: now, taken: 0 }
    }

    /// The tick to wait until, at tick `now`: `patience` on, but never
    /// past WAIT_MOST_TICKS from the ask.
    pub fn until(&self, now: u64, patience: u64) -> u64 {
        now.saturating_add(patience).min(self.since.saturating_add(WAIT_MOST_TICKS))
    }

    /// Whether a message on the answer's channel (`message`, with
    /// `handles` handles), had at tick `now`, is a WORKING to wait past:
    /// under WORKING_MOST of them, and inside WAIT_MOST_TICKS. A WORKING
    /// with a handle is not one: that is an answer gone wrong, and is the
    /// asker's to close.
    pub fn working(&mut self, message: &[u8], handles: usize, now: u64) -> bool {
        if handles != 0 || self.taken >= WORKING_MOST || now >= self.since.saturating_add(WAIT_MOST_TICKS) || !matches!(prepared(message), Some((WORKING, _))) {
            return false;
        }
        self.taken += 1;
        true
    }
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
    decide_linked(asker, dynamic(file), path, reason)
}

/// `decide`, with what `dynamic` says of the file already known
/// (`linked`): init's build-code check, which reads the file's first
/// bytes with a deadline and never has it whole (durable-saves-1).
pub fn decide_linked<'a, A: Ask>(asker: &mut A, linked: Option<bool>, path: &str, reason: &'a mut [u8; REASON_MAX]) -> Start<'a, A::Handle> {
    if linked != Some(true) {
        return Start::File;
    }
    let mut request = [0u8; 7 + PATH_MAX];
    let Some(length) = prepare(path, &mut request) else {
        return Start::File;
    };
    // An imaged from before version 5 does not know it: asked once more
    // as Prepare 1 (loader-safe-1's second review).
    let mut first_reason = [0u8; REASON_MAX];
    let answer = match ask_again_if_gone(asker, &request[..length], &mut first_reason) {
        Answer::Given { status, reason: text, image: None } if older_version(&request[..length], status, text).is_some() => {
            let version = older_version(&request[..length], status, text).unwrap_or(PREPARE_OLD_VERSION);
            set_version(&mut request[..length], version);
            ask_again_if_gone(asker, &request[..length], reason)
        }
        Answer::Given { status, reason: text, image } => {
            let length = text.len();
            reason[..length].copy_from_slice(text.as_bytes());
            Answer::Given { status, reason: core::str::from_utf8(&reason[..length]).unwrap_or(""), image }
        }
        Answer::None => Answer::None,
        Answer::Gone => Answer::Gone,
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

/// One ask, and once more if imaged went down with the request (K216
/// step 7: init starts it again, and requests sent meanwhile wait on its
/// channel for the next one) - only once: a program whose request itself
/// ends imaged would end each new one too. The answer's reason is in
/// `reason`.
fn ask_again_if_gone<'a, A: Ask>(asker: &mut A, request: &[u8], reason: &'a mut [u8; REASON_MAX]) -> Answer<'a, A::Handle> {
    let mut first_reason = [0u8; REASON_MAX];
    match asker.ask(request, &mut first_reason) {
        Answer::Gone => asker.ask(request, reason),
        Answer::Given { status, reason: text, image } => {
            let length = text.len();
            reason[..length].copy_from_slice(text.as_bytes());
            Answer::Given { status, reason: core::str::from_utf8(&reason[..length]).unwrap_or(""), image }
        }
        Answer::None => Answer::None,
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

    /// loader-safe-1: WORKING is waited past, at most WORKING_MOST times
    /// for one request; nothing else is - an answer, one with a handle,
    /// or a message that is no answer.
    #[test]
    fn working_is_waited_past_a_bounded_number_of_times() {
        let working_message = WORKING.to_le_bytes();
        let mut waiting = Waiting::new(100);
        assert!(waiting.working(&working_message, 0, 100));
        assert_eq!(waiting.taken, 1);
        assert!(!waiting.working(&working_message, 1, 100), "with a handle: not a WORKING");
        assert!(!waiting.working(&IMAGE.to_le_bytes(), 1, 100), "the answer");
        assert!(!waiting.working(&REFUSED.to_le_bytes(), 0, 100));
        assert!(!waiting.working(&NOT_NOW.to_le_bytes(), 0, 100));
        assert!(!waiting.working(&[4, 0], 0, 100), "not an answer");
        assert_eq!(waiting.taken, 1, "only a WORKING is counted");
        let mut waiting = Waiting { since: 100, taken: WORKING_MOST - 1 };
        assert!(waiting.working(&working_message, 0, 100));
        assert!(!waiting.working(&working_message, 0, 100), "past WORKING_MOST: the asker stops waiting");
        // Every request libc sends takes WORKING answers; imaged says it
        // often enough that an asker never runs out of patience between.
        assert!(VERSION >= WORKING_VERSION && LOAD_VERSION >= WORKING_VERSION && LOAD_FILE_VERSION >= WORKING_VERSION);
        assert!(WORKING_EVERY_NS * 2 <= PATIENCE_TICKS * 10_000_000);
    }

    /// loader-safe-1's second review: the whole wait is bounded by the
    /// clock, not only by the count - each WORKING gives the patience
    /// again, and 300 of them just before it ran out would be 50 minutes.
    #[test]
    fn a_wait_ends_ten_minutes_after_the_ask_whatever_imaged_says() {
        let working_message = WORKING.to_le_bytes();
        let mut waiting = Waiting::new(1000);
        assert_eq!(waiting.until(1000, PATIENCE_TICKS), 1000 + PATIENCE_TICKS);
        // Just before each patience runs out: told WORKING, waits again -
        // until the ten minutes, then not, however few WORKINGs came.
        let mut now = 1000;
        let mut told = 0;
        loop {
            let until = waiting.until(now, PATIENCE_TICKS);
            assert!(until <= 1000 + WAIT_MOST_TICKS, "never waited past the ten minutes");
            // The next WORKING a tick before the patience runs out - or
            // none, the wait's end reached.
            if until <= now + 1 || !waiting.working(&working_message, 0, until - 1) {
                now = until;
                break;
            }
            told += 1;
            now = until - 1;
        }
        assert_eq!(now, 1000 + WAIT_MOST_TICKS, "the wait ended at the ten minutes");
        assert!(told < WORKING_MOST, "the clock ended it, not the count");
        assert_eq!(waiting.until(1000 + WAIT_MOST_TICKS - 5, PATIENCE_TICKS), 1000 + WAIT_MOST_TICKS, "the last patience cut to the ten minutes");
        assert!(!waiting.working(&working_message, 0, 1000 + WAIT_MOST_TICKS), "at ten minutes: no more");
        assert_eq!(waiting.until(u64::MAX - 1, PATIENCE_TICKS), 1000 + WAIT_MOST_TICKS, "no overflow");
        assert_eq!(WAIT_MOST_TICKS, 10 * 60 * 100, "ten minutes of 10 ms ticks");
    }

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
        /// An imaged from before version 5: NOT_NOW, UNKNOWN_VERSION, to
        /// any request of version 5 or later.
        old: bool,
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
            if self.old && u16::from_le_bytes([request[1], request[2]]) >= WORKING_VERSION {
                reason[..UNKNOWN_VERSION.len()].copy_from_slice(UNKNOWN_VERSION.as_bytes());
                return Answer::Given { status: NOT_NOW, reason: core::str::from_utf8(&reason[..UNKNOWN_VERSION.len()]).unwrap(), image: None };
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

    /// loader-safe-1's second review: a new program on a system whose
    /// imaged is from before version 5 - refused NOT_NOW as a version
    /// not known - asks once more as Prepare 1, the same bytes else.
    #[test]
    fn an_old_imaged_is_asked_again_with_the_old_version() {
        let mut imaged = Pretend { answer: Some((IMAGE, "", Some(7))), old: true, ..Default::default() };
        let mut reason = [0; REASON_MAX];
        assert_eq!(decide(&mut imaged, &needing_a_library(), "/dchello", &mut reason), Start::Image(7));
        assert_eq!(imaged.asked.len(), 2);
        assert_eq!(imaged.asked[0][1..3], WORKING_VERSION.to_le_bytes());
        assert_eq!(imaged.asked[1][1..3], PREPARE_OLD_VERSION.to_le_bytes());
        assert_eq!(imaged.asked[0][3..], imaged.asked[1][3..], "only the version changed");
        // Gone, then old: init's new imaged is old too - asked as 1 then.
        let mut imaged = Pretend { answer: Some((REFUSED, "no", None)), old: true, gone: 1, ..Default::default() };
        assert_eq!(decide(&mut imaged, &needing_a_library(), "/dchello", &mut reason), Start::Refused("no"));
        assert_eq!(imaged.asked.len(), 3);
        // A new imaged's NOT_NOW for anything else: not asked again.
        let mut imaged = Pretend { answer: Some((NOT_NOW, "memory runs low", None)), ..Default::default() };
        assert_eq!(decide(&mut imaged, &needing_a_library(), "/dchello", &mut reason), Start::File);
        assert_eq!(imaged.asked.len(), 1);
    }

    /// The decision itself: only NOT_NOW with UNKNOWN_VERSION, only for a
    /// request of version 5 or later, each to its own old version.
    #[test]
    fn the_old_version_is_each_requests_own() {
        let mut prepare_request = [0u8; 16];
        let n = prepare("x", &mut prepare_request).unwrap();
        let mut load_request = [0u8; 16];
        let l = load(b"libm.so", false, 1, &mut load_request).unwrap();
        let mut file_request = [0u8; 16];
        let f = load_file(b"libm.so", false, 1, &mut file_request).unwrap();
        assert_eq!(older_version(&prepare_request[..n], NOT_NOW, UNKNOWN_VERSION), Some(1));
        assert_eq!(older_version(&load_request[..l], NOT_NOW, UNKNOWN_VERSION), Some(3));
        assert_eq!(older_version(&file_request[..f], NOT_NOW, UNKNOWN_VERSION), Some(4));
        assert_eq!(older_version(&prepare_request[..n], REFUSED, UNKNOWN_VERSION), None);
        assert_eq!(older_version(&prepare_request[..n], NOT_NOW, "busy"), None);
        set_version(&mut prepare_request[..n], 1);
        assert_eq!(older_version(&prepare_request[..n], NOT_NOW, UNKNOWN_VERSION), None, "already old: not again");
        assert_eq!(&prepare_request[1..3], &[1, 0]);
        assert_eq!(older_version(&[9, 5, 0], NOT_NOW, UNKNOWN_VERSION), None, "not a request of the three");
        assert_eq!(older_version(&[1], NOT_NOW, UNKNOWN_VERSION), None, "too short");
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

    /// init's build-code check (durable-saves-1): the headers from the
    /// file's first bytes, the dynamic section read apart - the same
    /// answers as `dynamic` on the whole file, and the section asked
    /// for where the header says it is.
    #[test]
    fn the_headers_and_the_section_read_apart_say_what_the_whole_file_says() {
        let pie = [(0x6fff_fffb, 0x0800_0001), (21, 0), (7, 0x40_6b88), (8, 816), (0, 0), (1, 5)];
        for file in [with_dynamic(&pie), with_dynamic(&[(7, 1), (1, 5), (0, 0)]), elf(&[(1, 0x1000), (3, 0x20)]), elf(&[(1, 0x1000)]), elf(&[])] {
            let headers = (64 + 56 * usize::from(u16::from_le_bytes([file[56], file[57]]))).min(file.len());
            let mut asked = Vec::new();
            let apart = dynamic_by(&file[..headers], |offset, size| {
                asked.push((offset, size));
                let (at, size) = (offset as usize, size as usize);
                names_a_library(&file[at..at + size])
            });
            assert_eq!(apart, dynamic(&file), "{file:?}");
            for (offset, size) in asked {
                assert!(offset as usize >= headers && offset as usize + size as usize <= file.len(), "the section where it is");
            }
        }
        // Headers not wholly in what was read: not known.
        let file = with_dynamic(&pie);
        assert_eq!(dynamic_by(&file[..64 + 55], |_, _| panic!("not asked")), None);
        assert!(!names_a_library(&[]) && names_a_library(&[1, 0, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0, 0, 0, 0]));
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
        let mut wanted = vec![OP_PREPARE, 5, 0, 0, 0, 10, 0]; // version 5: takes WORKING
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
        assert_eq!(&out[..n], b"\x02\x05\x00\x01\x00\x03\x07\x00libm.so", "version 5: 3's, taking WORKING");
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
        assert!(!asks_on_carried(&plain, "bin/rustc"), "without carried.build-code nothing is asked");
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
        let backend = Some("its arguments load a codegen backend");
        assert_eq!(code_refusal(true, true, true, true, true, Some(true), None), None);
        assert!(code_refusal(false, true, true, true, true, Some(true), None).unwrap().contains("channel"), "not asked on carried.build-code's channel");
        assert!(code_refusal(true, false, true, true, true, Some(true), None).unwrap().contains("not asked"), "no CARRY_CODE");
        assert!(code_refusal(true, true, false, true, true, Some(true), None).unwrap().contains("another path"), "started as another path than /bin/rustc");
        assert!(code_refusal(true, true, true, false, true, Some(true), None).unwrap().contains("larger"), "an object larger than the file");
        assert!(code_refusal(true, true, true, true, false, Some(true), None).unwrap().contains("signed"), "not the signed /bin/rustc");
        assert!(code_refusal(true, true, true, true, true, Some(false), None).unwrap().contains("shared libraries"), "a static rustc");
        assert!(code_refusal(true, true, true, true, true, None, None).is_some(), "not an ELF file libc reads");
        assert_eq!(code_refusal(true, true, true, true, true, Some(true), backend), backend, "its arguments");
        assert!(code_refusal(false, false, false, false, false, None, backend).is_some());
    }

    /// k261-cargo-2's fourth review: build-code only for rustc started as
    /// /bin/rustc - the signed file started from elsewhere would take its
    /// standard library (and codegen backends) from there.
    #[test]
    fn build_code_only_for_rustc_started_as_bin_rustc() {
        assert!(started_as("/bin/rustc", "bin/rustc"));
        for file in ["/tmp/x/bin/rustc", "/bin/rustc2", "bin/rustc", "//bin/rustc", "/bin/../bin/rustc", "/bin/./rustc", ""] {
            assert!(!started_as(file, "bin/rustc"), "{file}");
        }
    }

    /// k261-cargo-2's third review: a start asking for build-code on
    /// "init" is served as any start, the flag ignored (init does no
    /// imaged or file-service work for it); on carried.build-code's
    /// channel it is served on a thread or refused busy - never on init's
    /// loop - and refused once a shutdown has begun.
    #[test]
    fn a_carried_start_never_waits_on_init_s_loop() {
        for (asks, on_carried) in [(false, false), (false, true), (true, false)] {
            for free in [false, true] {
                for down in [false, true] {
                    assert_eq!(carry_serving(asks, on_carried, free, down), Serving::Here, "{asks} {on_carried} {free} {down}");
                }
            }
        }
        assert_eq!(carry_serving(true, true, true, false), Serving::Thread);
        assert_eq!(carry_serving(true, true, false, false), Serving::Busy, "no free thread: busy, not the loop");
        assert_eq!(carry_serving(true, true, true, true), Serving::Busy, "no thread after a shutdown began");
        assert_eq!(carry_serving(true, true, false, true), Serving::Busy);
    }

    /// k261-cargo-2's third review: build-code is asked only for a file
    /// to start, never an exec, never started stopped (whose process
    /// handle would come back with DEBUG), and always with a reply
    /// channel of the asker's own.
    #[test]
    fn a_carried_start_is_a_file_with_a_reply_channel_never_stopped() {
        assert!(carried_request_ok(true, false, false, true));
        assert!(!carried_request_ok(false, false, false, true), "built in");
        assert!(!carried_request_ok(true, true, false, true), "an exec");
        assert!(!carried_request_ok(true, false, true, true), "started stopped");
        assert!(!carried_request_ok(true, false, false, false), "no reply channel");
    }

    /// k261-cargo-2's third review: the object init starts is no larger
    /// than the signed file, rounded up to a page - nothing unhashed past
    /// it but the last page's rest.
    #[test]
    fn an_object_larger_than_the_signed_file_is_refused() {
        assert!(object_fits(4096, 4096, 4096));
        assert!(object_fits(8192, 4097, 4096));
        assert!(object_fits(4096, 1, 4096));
        assert!(!object_fits(8192, 4096, 4096), "a page more than the file");
        assert!(object_fits(4096 * 42, 4096 * 40 + 1, 4096 * 2), "the page is the object's");
        assert!(!object_fits(4096 * 43, 4096 * 40 + 1, 4096 * 2));
        assert!(!object_fits(1 << 30, 161 << 20, 4096));
        assert!(!object_fits(4095, 4096, 4096), "smaller than the file: not it either");
        assert!(!object_fits(4096, 0, 4096), "an empty file");
        // The fourth review: a paged object is exactly its size - no
        // whole number of pages: then it must be the file's exactly.
        assert!(object_fits(5000, 5000, 4096), "a paged object of the file's size");
        assert!(!object_fits(5001, 5000, 4096), "a paged object a byte larger");
        assert!(!object_fits(4999, 4000, 4096), "within the page, but not the file's size");
    }

    /// k261-cargo-2's third and fourth reviews: with build-code handed,
    /// rustc takes no -Z option - in any spelling getopts reads, grouped
    /// short options too - no target file and no other sysroot; everything
    /// else, `--extern` proc-macros first, as given.
    #[test]
    fn rustc_given_build_code_takes_no_z_option_target_file_or_sysroot() {
        let refused = |words: &[&str]| code_arguments_refusal(words.iter().map(|word| word.as_bytes()));
        for words in [
            &["-Zcodegen-backend=/tmp/evil.so"][..],
            &["-Zcodegen_backend=x"],
            &["-Z", "codegen-backend=x"],
            &["-Zllvm-plugins=/tmp/p.so"],
            &["-Zunpretty=expanded"],
            &["-OZcodegen-backend=x"],
            &["-vZ", "codegen-backend=x"],
            &["-gOvZx"],
            &["-Zunstable-options", "--target", "evil.json"],
            &["--target", "/tmp/evil.json"],
            &["--target=evil.json"],
            &["--sysroot", "/tmp/s"],
            &["--sysroot=/tmp/s"],
        ] {
            assert!(refused(words).is_some(), "{words:?}");
        }
        for words in [
            &[][..],
            &["--edition=2021", "--crate-type", "proc-macro", "src/lib.rs"],
            &["--extern", "serde_derive=/app/target/debug/deps/libserde_derive-1.so", "-C", "prefer-dynamic"],
            &["-C", "codegen-units=16", "--cfg", "feature=\"sysroot\""],
            &["-L", "dependency=/app/target/debug/deps", "--crate-name", "sysroot"],
            &["-Lnative=/home/Zed", "-Cmetadata=Z1", "-W", "Zlint"],
            &["--target", "x86_64-unknown-taaj", "-O", "-g"],
            &["--cfg", "json", "src/a.json.rs"],
        ] {
            assert_eq!(refused(words), None, "{words:?}");
        }
    }

    /// k261-cargo-2's fifth review: cargo, refused a start whose
    /// arguments do not fit (E2BIG), runs rustc with `@/tmp/cargo-
    /// argfile.X` - taken unread, whatever it would say; the words beside
    /// it are checked as ever.
    #[test]
    fn an_argument_file_is_taken_unread() {
        let check = |words: &[&str]| code_arguments_refusal(words.iter().map(|word| word.as_bytes()));
        assert_eq!(check(&["rustc", "@/tmp/cargo-argfile.1"]), None, "cargo's argument file");
        assert_eq!(check(&["@/dev/zero", "@", "@@x"]), None, "nothing is read");
        assert_eq!(check(&["--target", "@/tmp/t", "evil.json"]), None, "an argument file is --target's value, not the word after it");
        assert!(check(&["@/tmp/cargo-argfile.1", "-Zcodegen-backend=x"]).is_some(), "the words beside it are checked");
    }

    /// k261-cargo-2's sixth review: init names at most ARGFILES_SAID
    /// argument files of a start, the first, then says how many more.
    #[test]
    fn at_most_four_argument_files_are_named_then_counted() {
        let files = |words: &[&'static str]| {
            let unread = UnreadFiles::of(words.iter().map(|word| word.as_bytes()));
            (unread.said().iter().map(|path| core::str::from_utf8(path).unwrap()).collect::<Vec<_>>(), unread.more())
        };
        assert_eq!(files(&["rustc", "--edition=2021"]), (vec![], 0));
        assert_eq!(files(&["rustc", "@/tmp/a", "x", "@b"]), (vec!["/tmp/a", "b"], 0));
        assert_eq!(files(&["@1", "@2", "@3", "@4"]), (vec!["1", "2", "3", "4"], 0), "exactly the most");
        assert_eq!(files(&["@1", "@2", "@3", "@4", "@5", "x", "@6"]), (vec!["1", "2", "3", "4"], 2), "the first four, then a count");
        let many: Vec<String> = (0..1000).map(|n| format!("@/tmp/{n}")).collect();
        let unread = UnreadFiles::of(many.iter().map(|word| word.as_bytes()));
        assert_eq!((unread.said().len(), unread.more()), (ARGFILES_SAID, 1000 - ARGFILES_SAID));
    }

    /// k261-cargo-2's sixth review: init's log lines on the start path
    /// show the asker's strings - the program's name, its file, its
    /// directory - only through `Escaped`, so no name with a newline makes
    /// a line such as "[init] build-code handed to rustc". Read from
    /// init's source: each println! in start_program and carried_code.
    #[test]
    fn init_prints_an_askers_strings_only_escaped() {
        let source = include_str!("../../user/src/bin/init.rs");
        let from = source.find("\nfn start_program(").expect("start_program in init.rs");
        let to = from + source[from..].find("\n/// Switches the machine off").expect("the function after carried_code");
        let mut printing = false;
        let mut prints = 0;
        for line in source[from..to].lines() {
            printing |= line.contains("println!(");
            if printing {
                prints += 1;
                for raw in ["run.name", "run.file", "run.directory"] {
                    for (at, _) in line.match_indices(raw) {
                        assert!(line[..at].ends_with("Escaped("), "init.rs prints {raw} unescaped: {}", line.trim());
                    }
                }
                printing = !line.trim_end().ends_with(");");
            }
        }
        assert!(prints >= 8, "the start path's println!s were found ({prints} lines)");
    }

    /// k261-cargo-2's fifth review: what init logs of an asker's strings
    /// makes no line of its own, and is cut.
    #[test]
    fn an_untrusted_string_is_escaped_and_cut_in_init_s_log() {
        let shown = |bytes: &[u8]| format!("{}", Escaped(bytes));
        assert_eq!(shown(b"/tmp/cargo-argfile.Ab3"), "/tmp/cargo-argfile.Ab3");
        assert_eq!(shown(b"x\n[init] build-code handed to rustc"), "x\\x0a[init] build-code handed to rustc");
        assert_eq!(shown(b"a\rb\x1b[2Jc\\d"), "a\\x0db\\x1b[2Jc\\\\d");
        assert_eq!(shown("é".as_bytes()), "\\xc3\\xa9");
        let long = [b'a'; ESCAPED_MAX + 50];
        assert_eq!(shown(&long), format!("{}...", "a".repeat(ESCAPED_MAX)));
        assert_eq!(shown(&long[..ESCAPED_MAX]), "a".repeat(ESCAPED_MAX), "exactly the most: not cut");
    }

    /// k261-cargo-2's fourth review: an asker answered busy asks again,
    /// longer each time and not in step with another - some 2 to 3 s in
    /// all - then says it goes on without build-code.
    #[test]
    fn a_busy_answer_is_asked_again_for_2_to_3_seconds_then_said() {
        for seed in [0, 1, 7, u64::MAX, 0x1234_5678_9abc_def0] {
            let mut waited = 0;
            for busy in 1..CARRY_BUSY_TRIES {
                match after_busy(busy, seed ^ busy) {
                    AfterBusy::Again(ticks) => waited += ticks,
                    other => panic!("gave up after {busy}: {other:?}"),
                }
            }
            assert!((200..=320).contains(&waited), "{waited} ticks for seed {seed:#x}");
            assert_eq!(after_busy(CARRY_BUSY_TRIES, seed), AfterBusy::Without("rustc started without build-code: init busy"));
        }
        let draws: Vec<_> = (0..64u64).map(|seed| after_busy(1, seed.wrapping_mul(0x5851_f42d_4c95_7f2d))).collect();
        assert!(draws.iter().any(|draw| *draw != draws[0]), "the wait is drawn, not fixed");
    }

    /// k261-cargo-2's third review: RUSTC_BOOTSTRAP (which lets a stable
    /// rustc take -Z options) is not passed to a rustc given build-code;
    /// every other entry is.
    #[test]
    fn rustc_given_build_code_is_not_bootstrapped() {
        assert!(!environment_kept(b"RUSTC_BOOTSTRAP=1"));
        assert!(!environment_kept(b"RUSTC_BOOTSTRAP="));
        assert!(!environment_kept(b"RUSTC_BOOTSTRAP"));
        assert!(environment_kept(b"RUSTC_BOOTSTRAPX=1"));
        assert!(environment_kept(b"PATH=/bin"));
        assert!(environment_kept(b"CARGO_PKG_NAME=RUSTC_BOOTSTRAP"));
        assert!(environment_kept(b""));
        assert!(!environment_kept(b"RUST_TARGET_PATH=/tmp/targets"), "the fourth review: no target files of the asker's");
        assert!(environment_kept(b"RUST_TARGET_PATHS=x"));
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
        assert_eq!(&out[..n], &[5, 5, 0, 1, 0, 3, 7, 0, b'l', b'i', b'b', b'd', b'.', b's', b'o']);
        assert_eq!(load_file(&[b'a'; NAME_MAX + 1], false, 1, &mut out), None);
        assert_eq!(load_file(b"libd.so", false, 1, &mut out[..10]), None);
    }
}
