# Shared libraries and prepared images: one design (K216, J90, K212 step 3)

*Design note, MaK-WSL/sched, 2026-12-09, written while the user slept, at the user's order that every planned item get its next real step and that anything needing approval be built "the recommended way" and written down. U9 (the user, 2026-12-09) gave K216 and J90 to MaK-WSL, to be designed with K212's prepared images. This note is that design. **Nothing in it is built yet.** The parts that touch TheJat-WSL's files (libc's `spawn.rs`, memory objects, libc's start-up) wait for TheJat-WSL's yes, asked in the mailbox (MaK-WSL 13); TheJat-WSL answered (TheJat-WSL 6): yes for `spawn.rs`'s timing points after its `sh-1`, init and memory objects; the prepared-image request's format and libc's start-up after reading this note, with three conditions for J90 - static programs byte for byte as today, the shared libc its own Makefile target (`make libc64` unchanged), and `libc-test`, `tcc64-test` and `libmake64-test` passing.*

## What is there now

- **Programs are static ELF files.** `elf.rs` refuses `PT_INTERP` and `DT_NEEDED`. Each program carries its own copy of libc (`build/c/libc.a`, about 2 MB as an archive; a small program links some hundreds of KiB of it).
- **They can be placed anywhere.** Programs are position-independent, with `R_X86_64_RELATIVE` relocations applied at start (K25), so every start gets its own random addresses (ASLR).
- **Read-only pages can be shared.**
  - A sealed memory object's read-only pages are used as they are (J58).
  - Pages a program writes are copied on its first write (entry 272, K201).
  - The file service's page cache is shared with programs (entry 322).
- **A start, measured** (`spawn-1`, KVM, medians):
  - about 2.4-2.9 ms from start to `waitpid`;
  - of that, about 0.5 ms reading the 251 KiB file into a memory object;
  - at least 0.9-2.2 ms in init and the kernel's `spawn_image` (the ELF checked, page tables made, the writable parts copied, relocations applied);
  - 0.7-3 ms to end.

## What we want

- **K212 step 3, a prepared image:** a program is checked and laid out once. Each start clones it.
- **K216, shared libraries:** one copy of libc (J90), and of any library, in memory for all programs that use it.
  - A library is updated once, not relinked into every program.
  - Ports that expect `.so` files (most of the world's software) build as they do elsewhere.

The two are one problem: a prepared image of a dynamic program is the program and its libraries, already linked.

## The choices

| | A. ELF dynamic linking, a subset, linked ahead of time | B. A TheTaaJ-native prelinked format | C. Full ELF dynamic linking at run time (`ld.so` as on Linux) |
|---|---|---|---|
| Toolchains | Unchanged: lld writes `.so` and `DT_NEEDED` as for Linux | A new linker step or post-processor | Unchanged |
| Ports | Build as on Linux, with `-z now`; no `dlopen` at first | Every port's build learns a new format | Build as on Linux |
| Work per start | Clone the image, give each object a new random base, fix the writable pages (precomputed lists) | Same | Search for libraries, parse them, resolve symbols, relocate: every time |
| Who links | A user-space service, once per program and library set | Same | The program itself, in every process |
| ASLR | Kept: every object gets its own base at every start | Kept, if designed in | Kept |
| Kernel | Unchanged beyond cloning sealed objects copy-on-write (there now) | Unchanged | Unchanged |
| Portability | ELF everywhere TheTaaJ runs (x86-64, AArch64, RISC-V...) | Ours alone, on every architecture | ELF |
| Speed | The fastest: no symbol lookup at start | The same as A | The slowest; Linux pays it on every start |

**Recommended: A.**
- B's only gain over A is a format we would have to own on every architecture and toolchain.
- C pays at every start what A pays once.
- A keeps the files standard ELF, so `readelf`, lld, gdb and every port work unchanged. The work moves from every start to a one-time step.

## The design (A)

### 1. Libraries are files like programs

- A library is an ELF shared object (`ET_DYN` with `DT_SONAME`), built `-fPIC -z now -z relro`.
- The subset accepted:
  - `DT_NEEDED`, `DT_SONAME`, `DT_SYMTAB`/`DT_HASH`/`DT_GNU_HASH`;
  - `DT_RELA` with `RELATIVE`, `GLOB_DAT`, `JUMP_SLOT` (bound eagerly) and `64` relocations;
  - TLS (`DTPMOD64`/`DTPOFF64`/`TPOFF64`) for libc's own thread-locals;
  - `DT_INIT_ARRAY`/`DT_FINI_ARRAY`.
- Everything else is refused, with the relocation's name in the message: lazy binding, `DT_TEXTREL`, symbol versioning (beyond ignoring it), `DT_RPATH`/`DT_RUNPATH`, `IFUNC` (until a port needs it).

### 2. The preparer: a user-space service (`imaged`)

- **Its input:** a program's sealed file object and the sealed objects of the libraries it names. Libraries are found only in `/system/lib` of the package store (packages service, J99) by their `DT_SONAME`, never by a path the program or its environment chooses.
- **It checks once:** the ELF headers (today's checks, moved here from each start), that every `DT_NEEDED` is found, and that every symbol resolves.
- **It writes a prepared image**, a sealed memory object holding:
  - each object's read-only segments, by reference to the file's own pages: no copy, the page cache's pages (entry 322);
  - each object's writable segments, relocated as if at base 0;
  - per object, a **fix-up list**: the offsets in the writable pages where the base of this or another object must be added at each start. These are the `RELATIVE` relocations and the resolved `GLOB_DAT`/`JUMP_SLOT`/`64` ones, each "add base of object k". Sorted by page.
  - the TLS layout, and the constructors' order.
- **The image is keyed by the hashes** of the program and of each library. A program or library updated gets a new image; the old one stays for programs already running.

### 3. A start

1. libc's `posix_spawn` asks `imaged` for the program's image. It gets a handle to a sealed object, or "none", and then falls back to today's path: a static program, or `imaged` absent.
2. init receives the image instead of a file, and asks the kernel to map it. For each object, the kernel (or init, through the memory calls) maps the read-only segments of the image's object at a fresh random base, shared and read-only. It copies only the writable pages, then applies that object's fix-up list. Only the writable pages are touched: for libc, a few pages instead of its whole data.
3. The program starts at its entry. The constructors run in the image's order.

**ASLR is kept per start, per object:** every object gets its own random base every time, as today. The fix-up lists are what make this cheap.

### 3a. The request, as decided (TheJat-WSL 7, 2026-12-09)

- **Static programs never ask.** libc's `posix_spawn` reads the ELF header and asks `imaged` only for a program with `PT_DYNAMIC`. A static start stays exactly today's path.
- **The protocol has its own IDL**, `idl/imaged.idl`, with its lines in `idl/abi.lock` and `make idl`'s output, as `display.idl` has.
- **PREPARE:**
  - one handle: the program's sealed file object, read-only;
  - body: `version: u16` (1), `flags: u16` (0, reserved), then the resolved path (`len: u16`, its bytes, at most PATH_MAX). The path is for messages only: the cache is keyed by the object's contents, not the path.
- **Reply:** `status: u32`:
  - 0: an image (one handle: the sealed image object);
  - 1: not dynamic;
  - 2: refused;
  - 3: not now (busy, or an unknown version).
  - For 2 and 3, a UTF-8 reason of at most 256 bytes.
- **posix_spawn:**
  - 0: the image goes to init (K212 step 2's path);
  - 2: ENOEXEC, and the reason logged;
  - 1, 3, or no `imaged` (no handle, or no answer within 200 ms): today's path. A dynamic program then fails with ENOEXEC, "needs imaged".
- **Written:** `idl/imaged.idl` (on this branch), with its lines in `idl/abi.lock` and `make idl`'s output (`protocols/src/imaged.rs`, `protocols/include/taaj/imaged.h`, `docs/protocols/imaged.md`). The decided `len: u16` is the field `length`, followed by the path as the rest of the message. Prepare carries two handles, not the one decided: the file, and `answer`, a channel for the reply. A service's channel from the registry is shared by every asker, as every protocol here has it (`swap.idl`, `registry.idl`), so a reply needs a channel of its own. The protocol is not merged, so its line in `abi.lock` was changed in place. Said to TheJat-WSL in the mailbox.
- **Tested on the host** against a pretend `imaged` (as `sh.rs`'s `Pretend`), under J90's three conditions.

### 4. The kernel

No new kind of object.
- Mapping a sealed object's pages read-only at a chosen address is there.
- Copying on write is there (K201).

If the fix-ups are done in the kernel's `spawn_image` (one call instead of many), that is a generic "copy these pages and add these values at these offsets" step. It knows nothing of ELF symbols or files: the kernel stays pure. Otherwise init does them through ordinary memory calls; measure both and choose. A system call, if any, gets the next free number announced in the mailbox.

### 5. libc as a shared library (J90)

- `libc.so` is built from the same sources as `libc.a` (Rust and C, `-fPIC`), with `DT_SONAME libc.so.1`.
- **Static stays the default** for the system's own programs until the measurement says otherwise. A dynamic one is built with `-lc` against `libc.so`.
- The start-up code (`_start`) is the same. A dynamic program's libc is already relocated when `_start` runs, so libc's own start-up relocation step is skipped for it (a flag in the image).

### 3c. Linking ahead of time (shlib-2, 2026-12-10)

- **`user/src/bin/imaged/link.rs`**, tested on the host: the program and its DT_NEEDED libraries, from `/system/lib` (the signed packages, read-only), become one ET_DYN with only RELATIVE relocations: what the kernel's loader already takes. The kernel does not change, and every start keeps its own random addresses.
- **Order:** the program, then the libraries breadth first. They are placed 64 KiB apart. Symbols are resolved in the ELF order.
- **TLS** is one block, written as constants.
- **Refused, with the reason:** copy relocations, IFUNCs, TLS descriptors and TLS in two objects (both linked since shlib-3, §3f), a library's own constructors (run since shlib-4, §3g), a missing library or symbol, and the other float ABI (§5a).
- **The cost**, on the host, for a libc-sized library (2000 functions, 6000 relocations): under 1 ms. Journal NNN-shlib-2.
- **Next:** `libc.so` (J90: libc built a second time, `-fPIC`), and the image cache keyed by contents.

### 3d. libc.so and the images kept (shlib-2, 2026-12-10)

- **`libc.so`** is built by `tools/build-libc-so.sh`: the same sources, `-fPIC`, linked `-shared -z now -Bsymbolic`, with SONAME `libc.so`.
  - `libc_nonshared.a` goes into every program linked with it. It holds the float-ABI note, `__dso_handle`, where the program's constructors are, and the compiler's helpers.
  - Because of `-Bsymbolic`, a program cannot override libc's own calls to itself (`malloc`).
- **The images are kept** by content (`imaged/cache.rs`): the program's SHA-256 with `link::VERSION`, and each library's signed SHA-256.
  - The library hashes come from packagefs (`taaj:sha256`, pkgfs-hash).
  - There are at most 32 images and 32 MiB, least recently used out first, in memory only.
- **What the numbers say** (journal NNN-shlib-2): linking takes about 0.2 ms.
  - The image holds all of libc.so (1.2 MB), but the kernel loads a sealed image by mapping its whole pages (J29, K87), not copying them.
  - What is not shared yet is libc.so between different programs: each image is its own object (§4). Done in spawn-5 (§3e).

### 3e. libc.so shared between programs (spawn-5, 2026-12-10)

- The kernel's `MEMORY_COMPOSE` makes a sealed object of pages of other sealed objects: their frames, not copies, held for as long as it lives.
- imaged keeps each signed library in a sealed object of its own. Each image is composed of that object's pages wherever the image's page is byte-for-byte the library's, plus a shared zero object, plus a small object of the image's own pages (relocated data, the program).
- dchello on x86_64: 272 of its 288 pages are libc.so's, and 16 are its own. Every program linked with libc.so maps the same frames for libc's code. The numbers are in journal NNN-spawn-5.

### 3f. Thread-locals in several objects (shlib-3, 2026-12-10)

- imaged links every object's thread-locals into the image's one block, laid out as a dynamic linker lays out the static TLS. On x86_64 the program's part ends at the thread pointer and the libraries' parts come before it. On AArch64 the program's part comes first after the 16-byte TCB, and the libraries' parts follow.
- TLS descriptors (AArch64's default) become two words: libc's `__taaj_tlsdesc_static` and the fixed offset from the thread pointer. libc also has `__tls_get_addr` for x86_64's default model. Journal NNN-shlib-3.

### 3g. Every library's constructors and destructors (shlib-4, 2026-12-10)

- imaged makes one init array and one fini array for the whole image, in a dynamic linker's order: libraries before what needs them, the program last, and each object's DT_INIT before its array. The fini array is laid out the same way and run from its end.
- The arrays are named by two headers of TheTaaJ's own (`PT_TAAJ_INIT_ARRAY`, `PT_TAAJ_FINI_ARRAY`). libc.so's `atexit.c` runs them instead of the program's own arrays, which they include. Journal NNN-shlib-4.

### 3h. RELRO (shlib-5, 2026-12-10)

- The kernel maps the whole pages of every PT_GNU_RELRO read-only once their relocations are written, so the GOT and constant pointers of every library cannot be overwritten. imaged keeps each object's RELRO in the image, moved. Journal NNN-shlib-5.

### 3i. dl_iterate_phdr once per object (shlib-6, 2026-12-10)

- Every image imaged links carries a table of its objects (`PT_TAAJ_OBJECTS`): each object's name, base and own program headers. libc.so's `dl_iterate_phdr` reports the program and each library from it, as a dynamic linker does, so an unwinder finds a library's code and its PT_GNU_EH_FRAME. Journal NNN-shlib-6.

### 3j. dlsym, dladdr and dlopen of what the image holds (shlib-7, 2026-12-10)

- libc reads each object's own dynamic symbol table in place, through its headers in `PT_TAAJ_OBJECTS`: `.dynsym`, `.dynstr` and the GNU or System V hash table, as a dynamic linker does (`libc/src/symbols.rs`).
- **`dlsym`:** RTLD_DEFAULT and dlopen(NULL)'s handle search every object in the image's order (the program, then its libraries breadth first). A library's handle searches it, then what it needs.
  - An IFUNC's resolver is called.
  - Thread-locals and RTLD_NEXT fail, saying so.
- **`dladdr`:** an address's object, and its symbol or the nearest below it.
- **`dlopen`:** gives a handle for an object the image holds, by its name or the last part of it. Nothing else can be loaded yet: loading a library into a running program is step 5's second half, and its design comes first.
- A program linked whole keeps no symbols, so there `dlsym` finds nothing, as before. Journal NNN-shlib-7.

### 3k. Loading a library later (designed: mailbox 130; built in shlib-8)

- **imaged links, the kernel maps.**
  - imaged links the library, and any library it needs that the process lacks, into a sealed late image, against the process's own images (LOAD, protocol version 2).
  - The kernel maps it with the start's loader code: W^X, the relocations, RELRO, a random place, all or nothing.
  - libc never maps code. It asks, keeps a record reserved before the map, and runs the constructors under one recursive lock per process.
- **The kernel's two checks** (the coordinator's conditions):
  - Only an image imaged sealed can be mapped.
  - Every "plus image k's base" relocation is re-checked: k must be an image the caller has mapped, and the place written must lie inside a writable segment of the new image.
- **Files:** the startup rules: the system library paths and `taaj:sha256`, with no override for any program.
- **Thread-locals:** refused at first. Then a static reserve in every thread's block, measured before it is chosen.
- **Binding and scope:** binding is complete at link time, so LAZY means NOW. RTLD_GLOBAL joins the global scope, and a later RTLD_GLOBAL promotes a library loaded local. References already bound never change.
- **dlclose** unloads nothing.
- **TheJat-WSL's two changes** (yes to 130, their mailbox 22):
  - Provenance: the map takes only an image imaged made, never "any sealed object".
  - The whole fix-up list is checked before anything is mapped.
- **The kernel's half, built in shlib-8:**
  - The calls `PROCESS_IMAGE` (82), `PROCESS_MAP_IMAGE` (83) and `MEMORY_MARK_LINKED` (84).
  - The linker handle: offered to init, given only to imaged. It marks a sealed image, and only marked images can be mapped.
  - The relocation `R_TAAJ_IMAGE_BASE` (k in its symbol field).
  - `elf::parse_late`: every relocation in a writable segment of the new image, and k below the image count. All of it is checked before any map.
  - `process::map_image`: all or nothing.
  - Chapter 6 §4 describes it.
- **What is built:** all of it - libc's part (the lock, the flags, the records), the kernel's calls (82-84), init granting the linker to imaged only, imaged's protocol version 2 (`Load`, `Image`) and `link_late`, and libc's dlopen over them (constructors under the lock, destructors at exit, dlsym/dladdr/dl_iterate_phdr over every image). Checked in `imaged64-test` and `aarch64-imaged-test` (`dlopentest`, `maplate`). Journal NNN-shlib-8.
- **Unsigned code, for Rust proc-macros: build-code** (k261-macros-2, the user's option A): a proc-macro is a library cargo has just built in `target/`, in no signed package, which rustc loads into itself. Only a program whose manifest says `uses build-code` (rustc; servicefile's `who_may_load_unsigned_code_says_so` lists who) may have imaged link such a file into it; every other program stays signed-only.
  - **The right is a channel**: imaged's second, "build-code" (`grant build-code.in receive`), on which alone it takes LoadFile (protocol version 4): Load's fields, plus the file's image as a handle. Asked on "imaged" - which every program that starts programs has - LoadFile is refused by imaged itself, whatever the asker's libc does.
  - **Where the rule is enforced: init** (k261-cargo-2, the second review's design). build-code is in no namespace and not in the registry at all: init holds its sending end and hands a copy as a startup handle, `abi::startup::CODE` (bit 12), with SEND alone - no DUPLICATE, no TRANSFER, so the program cannot hand it to anyone. init hands it only when a start asks (`abi::init::CARRY_CODE`, bit 14 of Run's flags; a file to start, never an exec, never started stopped, with a reply channel of the asker's own) and all of init's checks hold, run by init on the very memory object it starts (`imaged::code_refusal`, host-tested):
    - the request came on `carried.build-code`'s channel - init's "carry.requests", the registry's service `build-code.carry` - so the asker holds that name;
    - CARRY_CODE is set;
    - it is started as /bin/rustc - the path whose signature is checked: rustc finds its standard library and codegen backends beside itself (`imaged::started_as`; a second line, below);
    - the object, the program's sealed file (never an image), is /bin/rustc as /bin/signed lists it, by the keys trusted at the root - the size the file's, asked again, the bytes hashed; a disk with no key trusted signs nothing;
    - the object is no larger than that file - rounded up to a page for an object of whole pages, exactly for a paged one - and zero past the file;
    - it is linked against shared libraries;
    - its arguments, read as rustc's getopts reads them, give no `-Z` option at all (alone or in a group of short options, `-OZ...`), name no target file (`--target X.json`) and no other sysroot (`--sysroot`) (`imaged::code_arguments_refusal`). An argument file (`@PATH`: cargo's, when the arguments do not fit a request) is taken unread, and init says so ("[init] rustc: argument file PATH not read; the stable channel guards it", the path escaped). `--extern` proc-macros are what build-code is for.

    **The guard is the release rustc itself, and the environment init gives it.** A release rustc takes no `-Z` option, no unstable target and no unstable feature unless RUSTC_BOOTSTRAP says so (rustc 1.100's UnstableFeatures reads that variable alone), and init takes RUSTC_BOOTSTRAP out of a rustc's environment when it hands build-code. Custom targets are among what it refuses: `--target` naming a tuple rustc does not have built in is looked up as `TUPLE.json` in RUST_TARGET_PATH, then as `lib/rustlib/TUPLE/target.json` under the sysroot, and a `.json` path is read as it is - and all three, in rustc 1.100 (`Target::search`, compiler/rustc_target/src/spec/mod.rs), refuse without `-Zunstable-options`: "custom targets are unstable and require `-Zunstable-options`". So a target file the asker places under a sysroot of its namespace is refused as a `.json` one is, by the channel, not by init's `.json` check. The path check, the arguments' check and the `--sysroot` refusal are defence in depth, cheap, which an asker can sidestep: it chooses rustc's whole namespace (any service may be named "files"), so what /bin/rustc, /lib/rustlib, a target file or an argument file mean to rustc is the asker's to say. (k261-cargo-2's fourth review had init read argument files through that namespace; the fifth took it out: a file that never ends, /dev/zero or an asker's own service, kept a carry thread reading for ever and lent init's memory to the asker's service - for a check the asker could sidestep anyway.)
    init then asks imaged to prepare that object and starts the image, without RUSTC_BOOTSTRAP or RUST_TARGET_PATH in its environment. If a check fails the program starts without build-code, and init's log says which check failed ("[init] build-code not handed to rustc: ..."). The asker gets rustc's process handle with KILL and TRANSFER (`abi::init::CODE_PROCESS_RIGHTS`; a handle is sent only with TRANSFER) - to wait for it and end it, never to debug it nor copy it. These starts are served on threads of init's (at most 8 at once), so hashing rustc's 161 MB does not stop init supervising; with every thread taken init answers busy (`abi::init::BUSY`, the request's handles handed back), never checking on its loop. CARRY_CODE on "init" is ignored.
  - **Who asks**: the shell, for a program whose manifest says `uses build-code` that a trusted key signed and whose image is dynamic (rustc typed by name; servicefile's `code_checked`); and libc's posix_spawn, for every start of `/bin/rustc` by a program holding `carried.build-code`, on that name's channel - asked again on busy after drawn waits, some 2 to 3 s in all, then without build-code, which it says on standard error ("posix_spawn: rustc started without build-code: init busy"). The shell asks only if it holds the name too (a remote session does not: rustc runs there without build-code). The shell holds `carried.build-code` (its service file; init made it), gives it as itself to a program whose manifest says `carries build-code` (cargo) and to a user's session (USER_NAMES).
  - **The carried name** (k261-cargo-1, the user's choice for cargo): `carried.build-code` means init's channel, never build-code itself. A lookup finds that channel, which lets its holder load nothing. The registry never makes a carried name from a plain one, never turns one into what it carries (in k261-cargo-1 a NARROW made `build-code` of `carried.build-code`, so any holder could make one for itself, and the carried name only marked a convention), and lets no other name mean either service (`registry::protocol::code_named`).
  - **What a holder starts never gets build-code** (k261-cargo-2): posix_spawn asks the registry for the starter's names at every start (an error refuses the start; nothing is kept), and whenever they hold a carried name or build-code, each program started gets a namespace of its own without them. A namespace that cannot be made refuses the start. rustc's linker, a project's `linker = "./evil"` (`.cargo/config.toml`, `RUSTFLAGS=-C linker=...`), a build script, a test program and a rustc a build script starts get nothing.
  - **What it does not stop: code inside rustc.** A proc-macro runs inside rustc and holds build-code in that process - inherent: a proc-macro is arbitrary code run at compile time. So does a dependency's proc-macro and a library passed with `--extern`. Holding `carried.build-code` therefore means being able to run code with build-code inside a rustc. A build script cannot hold build-code, but cargo uses what it writes: code it wrote (a proc-macro in target/deps overwritten) can be loaded by a later rustc given build-code. Such code can use build-code to load more code into rustc, or load code on behalf of a program rustc starts by passing its requests on; it cannot hand the handle itself to another program, and a /bin/rustc it starts asks nothing and gets nothing. The rule keeps build-code from spreading by accident, to build scripts, tests and linkers; it does not protect the user from a dependency they chose to compile, nor from themselves.
  - **libc**: dlopen of a path outside /system (it has a `/`) is an unsigned file: with the CODE startup handle, the file's image (read as posix_spawn reads a program) goes to imaged under the path's last part; without it, dlopen fails with errno EPERM and nothing is asked - nothing is looked up in the registry. Names, and paths in /system/lib, are as before.
  - **imaged**: the file is copied before it is read (the asker keeps a handle to the object); it may not take the name of a library in /system/lib (any answer from the file service but "not found" counts as there) nor of one the process has; what it needs comes from /system/lib only, signed. The log says "linked the unsigned file NAME".
  - **The shell starts dynamic programs by name** (k261-macros-2): it asks imaged as posix_spawn does (the same decision, libc's imaged.rs), so a dynamic rustc typed by name runs, with its manifest's names.
- **Spawn and map differ on purpose** (TheJat-WSL's mailbox 25): `PROCESS_SPAWN_IMAGE` is gated by the launcher and takes any readable image (a start is init's decision; static and self-built programs must run); `PROCESS_MAP_IMAGE` takes only images imaged marked - the one door for code into a running process.
- **`RTLD_NEXT`** (shlib-10): dlsym's C front (`libc/c/dlfcn.c`) passes its return address; the search starts after the caller's object - in the global scope, or in the caller's own scope for a library loaded local.
- **Thread-locals in a late library** (shlib-9, mailbox 148): every thread's area in a program imaged linked keeps a static reserve of 1 KiB (below the block on x86_64, after it on AArch64; the thread pointer on 64 bytes). libc sends imaged the reserve's free range (`Reserve`, protocol 3); imaged places each new library's part in it and writes the offsets from the thread pointer as constants - no new kernel relocation. A `PT_TAAJ_LATE_TLS` header says where each part went; libc copies its template into every live thread's reserve, and into each thread made after, before the library's constructors run. `__tls_get_addr`'s module 2 means "from the thread pointer". A library that does not fit, or wants more than 64-byte alignment, is refused; a library's thread-local used by another library loaded later is not yet (k261-macros-1 adds it, next).
- **A late library using an earlier library's thread-locals** (k261-macros-1, for Rust proc-macros, which name std's thread-locals in the start image): every thread-local on TheTaaJ is at a fixed place from the thread pointer - the start image's block, and the reserve - so a late library's reference to an earlier one's is a constant too. Each image's objects' table (`PT_TAAJ_OBJECTS`) says where each object's part is: its copy of the object's `PT_TLS` has the flag `PF_TAAJ_FROM_THREAD` (0x00100000, an OS bit of p_flags) and the part's offset from the thread pointer in p_paddr - written by `link` for the start image's objects and by `link_late` for a late image's. imaged reads it back from the process's images (`Held`) and finds the symbol as it finds an ordinary one: the global scope, then the library's own (RTLD_LOCAL). Every model works: general dynamic (module 2 and the offset), initial-exec (the offset), TLS descriptors (the resolver and the offset). An image linked before this has no flag: a late library naming its thread-locals is refused with the reason.
  - **Why not a DTV with blocks made on first use** (glibc's dynamic TLS for libraries that do not fit its surplus): static places serve every access model - initial-exec code cannot use a DTV at all - and need nothing at run time: `__tls_get_addr` never allocates (it may run in a signal handler), there is no generation counter on every access, and no per-thread growth to race with dlopen. Threads made before the dlopen get a late part copied in by libc under its threads lock, threads made after copy it themselves. The cost is the reserve's size (1 KiB a thread); a library that does not fit is refused, never linked wrongly. A DTV can be added later for big late libraries if one ever needs it, beside this.
- **Not yet:** libc.so exporting `memcpy` and the other compiler helpers (a library calling them cannot be linked yet: shlib-8's Bugs).

### 5a. The float ABI (with hardfloat-1, 2026-12-10)

ELF has no field for how floating-point values are passed. A soft-float program and a hard-float library link, and then pass each other garbage. So:

- **Every program and shared object carries a note:** name "TheTaaJ", type 1, bit 0 for hard float (`libc/src/imaged.rs`, `ABI_NOTE`). It is written by libc and kept in a PT_NOTE by `user.ld` and `cxx.ld`. Its value comes from the target's own features.
- **Every shared object is built with the same targets and the same libc.a** as the programs and as imaged. So imaged's own build says what this system's libraries are.
- **imaged refuses**, with the reason, a program to be linked with libraries if it is of the other kind or has no note. In shlib-2 it checks each library in the same way. A trivial image links nothing and is not asked.

### 5b. The base libc package, and building a dynamic program on TheTaaJ (shlib-12, 2026-12-22)

- **The `libc` package** (`make libc-package64`, `make libc-package-aarch64`; signed by the build's key) puts three files in `/system/lib`: `libc.so` (what imaged links), `libc_nonshared.a` (a dynamic program's own start and the compiler's helpers) and `library_note.o` (the note of 5a, for a library). It owns them: no other package may carry them, and one that links against them says `--needs libc`.
- **Which disks:** the run disk has it (`RUN_LIBC_PACKAGE`, yes by default); the tests' disks only with `TEST_LIBC_PACKAGE=yes`; the imaged and clang tests put it on their own. A disk without it refuses dynamic programs ("libc.so is not in /system/lib").
- **clang on TheTaaJ** links statically unless asked: `-pie` makes a dynamic program, `-shared` a library, both `-z now` and against `/system/lib`; `-static` wins over both. For example, with the headers and `user.ld` on the disk as `clang-test` puts them:

  ```
  with programs clang @cflags -pie -Wl,--gc-sections -s -T user.ld hello.c -o bin/hello
  with programs clang @cflags -shared -fPIC -s lib.c -o libmine.so
  ```

  A library of one's own is used only from `/system/lib`, so it must be in a signed package (section 6).

### 5c. The libc-dev package, and clang with no flags (libc-dev-1, 2026-12-22)

- **The `libc-dev` package** (`make libc-dev-package64`, `make libc-dev-package-aarch64`; signed by the build's key, `needs libc`) holds what builds a program: the C library's headers at `/system/include`, `libc.a` and `user.ld` at `/system/lib`. No file is in both it and `libc`. The run disk has both (`RUN_LIBC_PACKAGE`); a test disk has them with `TEST_LIBC_DEV_PACKAGE=yes`.
- **clang on TheTaaJ, on its own triple** (`x86_64-unknown-taaj` or `aarch64-unknown-taaj`, the default there) compiles as TheTaaJ's build does: `-fPIE`, `-fstack-protector-strong`, stack-clash protection, the headers from `/system/include` (then a disk's loose `/include`). Each can be turned off as anywhere (`-fno-pie`, `-fno-stack-protector`, `-fno-stack-clash-protection`, `-nostdlibinc`).
- **Its links:**

  | given | the program |
  |---|---|
  | nothing (or `-static-pie`) | a static PIE, placed at random by the kernel's loader, with `libc.a` |
  | `-static` or `-no-pie` | static, at `user.ld`'s fixed address |
  | `-pie` | dynamic, linked with `libc.so` by imaged (5b) |
  | `-shared` | a library (5b) |

  A program gets `-T /system/lib/user.ld` unless it names a script, and on AArch64 the page flags of K205. So, on a disk with both packages:

  ```
  with programs clang hello.c -o bin/hello
  ```

- `--target=*-none-elf` is the bare-metal toolchain's and keeps its own defaults: TheTaaJ's build and tests name it, and compare what TheTaaJ's clang writes with the host's byte for byte.
- A program started `with files`, `with readonly` or `with programs` sees `/system` (it is read-only for everyone), so a compiler started so finds the packages' files.

### 5d. libc++ and Rust's std as shared libraries (k216-shared-7, 2026-12-25)

- **Three more libraries, each in a package of its own** (signed by the build's key, at `/system/lib`, as libc's in 5b):
  - `libunwind` - `libunwind.so`, needs libc. The one unwinder of a process: C++'s exceptions and Rust's panics. Built *not* bare-metal: it finds each object's tables through `dl_iterate_phdr` (3i), so a throw crosses from a library into the program and back.
  - `libc++` - `libc++.so` (libc++abi in it), needs libc and libunwind. Not `-Bsymbolic`: a program's own `operator new`, and its copies of inline functions and typeinfo, are what the library's references find, as on any ELF system.
  - `rust-std` - `libstd-HASH.so`, needs libc and libunwind.
- **Built:** `make cxx-shared64` / `cxx-shared-aarch64` (`tools/build-cxx.sh ... shared C_DIR`: the same sources as `libc++.a`, again with `-fPIC -fno-plt`, linked `-z now -z defs`); `make rusthello-dyn64` / `-aarch64` (`tools/build-std-so.sh`). Packages: `make cxx-package64`, `rust-std-package64` (and `-aarch64`).
- **A C++ program linked with it:** compiled `-fPIE -fno-plt`, linked `-pie -z now --eh-frame-hdr` with `libc_nonshared.a`, `libc++.so`, `libunwind.so` and `libc.so`, with no linker script (lld's layout keeps `.eh_frame` and `.dynamic`; `user.ld` drops the one and `cxx.ld` lacks the other).
- **Rust has no stable ABI.** A program built `-C prefer-dynamic` works only with the very std build it was compiled against. So the library's SONAME - and every such program's `DT_NEEDED` - is `libstd-HASH.so`, HASH covering the patched toolchain's stamp, `rustc -vV`, the dynamic target and the build script; imaged looks libraries up by that name only, so a program built against another std is refused ("not in /system/lib"), never run with the wrong one. Its symbols carry `-C metadata=taaj-HASH` too. Two std builds can be installed side by side.
- **Rust's dynamic target** is `ports/rust/dynamic/ARCH-unknown-taaj.json`: the static one with `dynamic-linking`, PIE, `relocation-model` pic, full RELRO, and `post-link-objects` (`libc_nonshared.a` for a program, `library_note.o` for a library). Static std stays the default.
- **Measured** (journal NNN-k216-shared-7): program sizes, the pages of each image that are the libraries' own, and the starts.

### 6. Capabilities and safety

- A program can name libraries only by `DT_NEEDED`. They are resolved only from the package store's sealed objects.
- There is no `LD_PRELOAD` and no `LD_LIBRARY_PATH`. For development there is a manifest entry, and init decides.
- A sandboxed program gets no more handles because it uses a library: libraries are code, not rights.
- Every image is built from sealed objects and is sealed itself. A library cannot change under a running program.
- The ELF checks run once, in `imaged`, which runs with no rights but reading the store. A malformed file breaks `imaged`'s request, not the kernel.

### 7. Restart and upgrade

- **`imaged` is a service:** if it fails, starts fall back to today's path (slower, never broken), and init restarts it.
- **Upgrading a library** installs a new sealed object. New starts get images with it; running programs keep the old pages until they end.
- **Prepared images are a cache:** dropped under memory pressure, rebuilt on demand.

**State (shlib-13, 2026-12-22): built, host-tested; its boot test waits for a night.**

- **Restart.** init restarts imaged as any service (5 ends in 30 s, `imaged.service` has the default). Its channel is init's (`imaged.in`, kept with keeper), so a request sent while imaged is down waits there for the next one. A request imaged held when it ended is lost with it: libc's `posix_spawn` sees its answer channel closed with nothing on it (`Answer::Gone`) and asks once more - only once, since a request that ends imaged would end the next one too. A static program never asks (since night-b18), so it never depends on imaged. With no imaged at all, or no answer in 10 s, a dynamic program is handed to init as its file and refused (`ENOEXEC`): slower, never hung. There is no other "today's path" for a dynamic program - the kernel links nothing.
- **Upgrade.** Since shlib-2 an image is kept under each library's signed hash (packagefs's `taaj:sha256`), so an image of an older library is never taken. Since shlib-13 the images of a program whose library changed are put out when that program is next started (`Cache::stale`), not left to fill the cache. A program already running keeps its image's pages - the kernel holds them through the composed object - until it ends (`dynwait` in `imaged-restart-test`).
- **Memory pressure.** imaged waits on the kernel's pressure signal (K86) while it keeps anything; when memory runs low it lets every kept image, every kept library and its zero pages go (`[imaged] memory runs low: ...`), and keeps nothing new while it stays low - an image is still made, composed of the library's pages, but is the asker's alone. Each is made again on demand: on this host, linking dchello with libc.so takes 0.6-0.9 ms (`link_these`, median of 21), and reading and hashing libc.so 3.2 ms (shlib-2).
- **Boot test:** `make imaged-restart64-test`, `make aarch64-imaged-restart-test` (`kernel64/scripts/imaged-restart-test.sh`; not in `test64` until it has passed a night).

## Expected win, to be measured (each step its own branch and journal, before/after)

| What | Now (`spawn-1`) | Expected | Why |
|---|---|---|---|
| Reading the program at each start | ~0.5 ms (251 KiB) | ~0 | The image holds references to cached pages; nothing is read |
| ELF checks and layout at each start | part of init + kernel's 0.9-2.2 ms | ~0 | Done once, in `imaged` |
| Writable pages copied and relocated | part of the same | a few pages per object | Fix-up lists, page by page |
| Memory per extra program using libc | its static libc part (some hundreds of KiB) | its own writable pages only | Read-only libc pages shared |
| A big tool (clang, 80 MB) | 84-160 ms to `--version` (K265) | dominated by its own work | Its pages mapped, not read |

The target is K212's: a start faster than Linux's 0.36-0.49 ms on the same PC.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | Linking once, fix-ups per writable page at start; the measured steps above |
| Efficient | One copy of each library's code in memory |
| Portable | Standard ELF and lld on every architecture; no format of our own |
| Extensible | Ports' `.so` files work; `dlopen` can be added later on the same images |
| Modular | The preparer is a service; the kernel stays generic |
| Safe | Libraries only from sealed store objects; no preload; checks once, outside the kernel; sealed images |
| Reliable | Fallback to today's path; the image cache can be dropped and rebuilt |
| Microkernel | No files, paths, symbols or ELF linking in the kernel; init still decides every start; ASLR per start, per object |

### 3b. The first imaged (imaged-1, 2026-12-10)

- `user/src/bin/imaged.rs` (and `imaged/plan.rs`): started by init, serving "imaged"; it holds nothing else. What it does is `plan.rs`'s, tested on the host, reading the header with libc's own `imaged.rs`.
- **A static program: NOT_DYNAMIC.** libc does not ask for one; imaged reads the file rather than trust the asker.
- **A program that names an interpreter and needs nothing of it** (ET_EXEC, PT_INTERP, PT_DYNAMIC empty or absent): the **trivial image**. It is a sealed copy with the PT_INTERP header made PT_NULL, which init starts as any file. The kernel still refuses PT_INTERP: it sees only images.
- **The rest: REFUSED**, and why (libraries or relocations; position-independent). That stays until shlib-2.
- `imaged64-test` and `aarch64-imaged-test` show the path end to end, through posix_spawn. Journal NNN-imaged-1.

## Order of work

1. **`spawn-2` (K212 step 2):** timing inside `spawn.rs` and init, to split the 0.9-2.2 ms. This needs TheJat-WSL's yes.
2. **`shlib-1`:** the fix-up list and the start from an image, for static programs first. This is K212 step 3: no libraries yet, the same machinery.
3. **`shlib-2`:** `libc.so` (J90) and `DT_NEEDED`, through `imaged`.
4. **`shlib-3`:** ports built dynamic; measure the memory saved; `dlopen` if a port needs it.
