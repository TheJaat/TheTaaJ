# Linking ahead of time: imaged links a program with its libraries from /system/lib into one static image; every program says its float ABI, and imaged refuses the other kind (shlib-2, K216 with hardfloat-1)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-10. On `imaged-1`. **Merge order assumed:** `spawn-3`, `shlib-1`, `imaged-1`, then this; `hardfloat-1` (Track F) before or after - either works (below).*

## Why

Track F's `hardfloat-1` moves every user program and libc to hard float: SSE2 on x86_64, FP/SIMD on AArch64. That changes libc's float ABI: a `double` is passed in an XMM or V register, not in a general one. ELF has no field for this. A program built soft float and a library built hard float link without a word, and then each reads garbage where the other put a float.

The coordinator asked for two things before shlib-2 links anything:
- every shared object built with the same targets and libc;
- a guard that a loader can check, refusing a mismatch with a clear reason.

## What was done, part 1: the float ABI guard

- **The note** (`libc/src/imaged.rs`, `ABI_NOTE`):
  - an ELF note, name "TheTaaJ", type 1, holding 4 bytes;
  - bit 0 is set for hard float;
  - it sits in the same module and object as libc's `_start` (one codegen unit, LTO), so every program linked with libc carries it.
  - Its value comes from the target's own features (`sse2` on x86_64, `neon` on AArch64), so it is right on whichever target builds it. That is why the merge order with `hardfloat-1` does not matter: before it, programs say soft; after it, hard; and imaged, built by the same Makefile, says the same.
- **The linker scripts** (`user/user.ld`, `user/cxx.ld`): `.note.taaj` is kept (KEEP, before the `/DISCARD/` that drops every other note) in a PT_NOTE of its own, the last program header, so none before it moves (`tools/build-llvm.py` finds PT_GNU_STACK by type anyway). The kernel's loader skips headers it does not use.
- **The reader** (`hard_float`, host-tested): it reads the PT_NOTE segments, note by note, and refuses a note that runs past its segment.
- **imaged's guard** (`plan.rs`, `float_abi_refusal`): before a program would be linked with libraries (a non-empty PT_DYNAMIC, or ET_DYN), imaged compares its note with its own build. The libraries are built as imaged is: the same targets, the same libc.a.
  - The other kind is refused: "it was built soft float, and this system's shared libraries are hard float", or the reverse.
  - No note is refused: "it has no note of its float ABI (built before TheTaaJ wrote one, or without libc)".
  - The same kind is refused, for now, only as "linking ahead of time is not built yet".
  - A trivial image (imaged-1) links nothing, so it is not asked.

## What was done, part 2: linking ahead of time (the coordinator: "needed libraries, relocations, libc.so")

- **`user/src/bin/imaged/link.rs`**: the linker. It is pure (no system calls) and tested on the host. What it does:
  - reads the program and the libraries it needs (DT_NEEDED): breadth first, each once, at most 64 in all;
  - places each library after the last, 64 KiB apart (AArch64's largest page, K205), keeping its address within a page;
  - resolves every relocation in the ELF order: the program, then the libraries in the order found. A symbol local to its object is its own;
  - turns everything into what the kernel's loader already takes (kernel64/src/elf.rs): one ET_DYN with only RELATIVE relocations, in a table and a PT_DYNAMIC of its own, in a read-only segment after the rest. So **the kernel does not change**: an image is started, placed at random and relocated exactly as a static PIE is (K25), and every start keeps its own random addresses (K216's rule);
  - for a fixed program (ET_EXEC), writes the values themselves, as the loader would not.
  - **Relocations:**
    - RELATIVE, ABS64/R_X86_64_64, GLOB_DAT and JUMP_SLOT, on both CPUs;
    - TLS: a module id, an offset, or an offset from the thread pointer, written as constants for the one block (x86_64's variant II, AArch64's variant I, as lld writes them in a static program);
    - a weak symbol nobody defines is 0, written in place.
  - **Refused, with the reason:**
    - copy relocations, IFUNCs, TLS descriptors, text relocations, REL or RELR tables;
    - TLS in more than one object;
    - a library's own constructors (only the program's run, from libc's start);
    - a symbol found nowhere ("dynhello needs the symbol lib_add, which none of its libraries has");
    - a library not in /system/lib;
    - a library of the other float ABI.
- **imaged** (`imaged.rs`):
  - `Plan::Link` for every dynamic program of this system's float ABI that is not a trivial image;
  - the libraries are read from `/system/lib`: the signed packages, through "packages", read-only. That is the only other thing imaged holds (`imaged.service`: `grant names send`, `uses packages`);
  - a library is named, never a path: a name with a `/` is refused;
  - the image is sealed and handed back as before. imaged logs what it linked, the image's size, the relocations left for the kernel, and the time it took.
- **libc.so (J90) is not built yet.** TheTaaJ's C code is built `-fno-pic` and its programs at a fixed address, so a shared libc needs a second, position-independent build of libc. That is the next step, with the program's start files. The linker does not wait for it: it takes any library built `-fPIC` and linked `-shared`, and the boot test brings its own.

## What was done, part 3: libc.so, and the images kept (the coordinator: "libc.so ..., then the image cache")

- **`libc.so`** (`tools/build-libc-so.sh`; `make libc-shared64`, `libc-shared-aarch64`): the same sources as libc.a, the same targets and float ABI, built a second time position-independent.
  - The Rust half is built by cargo with `relocation-model=pic` (RUSTFLAGS wins over `libc/.cargo/config.toml`'s static), in a target directory of its own (`libc/target/pic`). LTO compiles core and alloc again with it.
  - The C half is built with `-fPIC -fno-plt`.
  - It is linked `-shared -z now -Bsymbolic -z undefs`. Its only undefined symbols are `main` and `__taaj_program_array`, both the program's. There are no text relocations, no constructors, and no TLS. It carries libc's float-ABI note: 1.13 MB on x86_64, 1.18 MB on AArch64.
- **`libc_nonshared.a`** (`libc/c/dynamic_start.c`, plus the compiler's helpers): what every program linked with libc.so must have of its own.
  - **The float-ABI note.** Its value is read from libc.so's own note when it is built, so the two cannot disagree.
  - **`__dso_handle`**, hidden, as C++ needs it.
  - **`__taaj_program_array`**, where the program's constructors and destructors are. In libc.so, `atexit.c` (built with `TAAJ_SHARED`) asks for them through it: the linker would otherwise give libc.so `__init_array_start` of its own, an empty array.
  - **compiler_builtins** (memcpy, memset, `__divdc3`, ...): Rust makes them hidden, so libc.so cannot export them, and each program has its own copy, as with GCC's libgcc.a.
- **C programs linked with libc.so** (`build/c/dynamic/`): `-fPIE -fno-plt`, `ld.lld -pie -z now` with `user.ld`, `libc_nonshared.a` and `libc.so`. For now that is chello and clib (`LIBC_SO_PROGRAMS`).
  - chello is 13664 bytes against 122424 static; clib is 85600 against 574384.
  - imaged links them with `/system/lib/libc.so`. libc.so's `_start` is the entry, since the program has none.
- **The images kept** (`user/src/bin/imaged/cache.rs`, tested on the host). The key is content, never a path or a time:
  - SHA-256 of imaged's linker version (`link::VERSION`) and the program's bytes;
  - each library linked, by name and SHA-256, in link order.

  A later start takes an image only if every one of its libraries still has that hash in /system/lib. A package updated or removed changes the hash, and the old image is not taken.
  - At most 32 images and 32 MiB; past either, the least recently used are closed.
  - In memory only.
  - The asker gets a duplicate of the sealed image's handle; imaged keeps the original.
- **The libraries' hashes come from the packages** (branch `pkgfs-hash`, merged here). packagefs gives every file in /system the attribute `TAAJ:sha256`: the hash its package was signed with. So imaged never reads or hashes a library to answer the cache. When it does read one, to link it, it checks the bytes against that hash once.
  - The libraries it has checked are kept, up to 8 MiB, so the next program linked with libc.so neither reads it again nor hashes it again.
  - A library whose package gives no hash is linked as before, and no image of it is kept. Without the hash, the question would cost more than linking again (the numbers below).
  - `pkgfs-hash` changes TheJat-WSL's files (`fileserver/src/packages.rs`, `user/src/bin/packages.rs`), as an addition only, asked for in the mailbox.

## The numbers

On the host (`imaged-link-test --ignored --nocapture`), with the host loaded by other tracks' boots (load average 4-7):
- a program calling, through pointers, all 2000 functions of a library that also has 2000 data words and 2000 pointers to them: libc's size in symbols;
- the program is 258712 bytes and the library 673816 bytes; the image is 807616 bytes, with 6000 relocations for the kernel.

| Symbol lookup | Median, ms |
|---|---|
| Every object's symbols searched for each relocation | 47.0 |
| A BTreeMap made once | 3.2 - 4.9 |
| Names left in the file (no copy), and a hash table of its own (FNV-1a, open addressing) | **0.85 - 0.98** |

**libc.so, on the host** (`imaged-link-test link_these --ignored --nocapture` with TAAJ_LINK_PROGRAM, and TheTaaJ's own SHA-256, the crypto crate at opt-level "s"; load average about 4):

| | x86_64 | AArch64 |
|---|---|---|
| chello linked with libc.so | 186 us, 727 relocations, 1176680 bytes | 255 us, 1018 relocations, 1236912 bytes |
| clib linked with libc.so | 252 us, 983 relocations, 1252456 bytes | 199 us, 1268 relocations, 1320736 bytes |

| SHA-256 of | Bytes | Median |
|---|---|---|
| chello (dynamic) | 13664 | 39 us |
| clib (dynamic) | 85600 | 240 us |
| libc.so (x86_64) | 1127888 | 3168 us |
| libc.so (AArch64) | 1183752 | 3390 us |

**What the numbers decided:**
- **Linking is cheap; hashing libc.so is not.** Linking takes 0.2 ms, while SHA-256 of libc.so takes 3.2 ms, and reading it is 1.1 MB through the file protocol (some 70 messages of 16 KiB).
  - A cache that read and hashed the libraries at each start to key its images would make every second start slower than linking again.
  - Hence the signed hash from the packages, and the checked libraries kept by imaged.
- **A second start, from the cache:** SHA-256 of the program (39 us for chello, 240 us for clib), one attribute request to packagefs per library, the lookup, and a handle duplicated. It replaces: reading libc.so, linking it (0.2 ms), and making and copying a 1.2 MB image.
- **The first start of a program, libc.so already checked:** the program hashed, libc.so copied from imaged's own memory (no read, no hash), linked, and the image made.
- **The very first link with a library** pays its check once: 3.2 ms for libc.so. That is the price of never linking bytes other than those signed.

**Spawn time, static against a prepared image:**
- **In the kernel, a prepared image is a static PIE, loaded from a sealed object.** *(Corrected the same day, in spawn-4: the first version of this paragraph said the kernel copies the whole image at every start. It does not.)* `process::load_sealed` already maps a sealed object's whole, unrelocated pages as the object's own frames: read-only ones shared (J29), writable ones shared until written (K87).
  - Of dchello's image on x86_64, 278 pages are shared, 9 are copied (22 KB: the pages libc.so's relocations land in, and the partial ones), and 37 pages of .bss were zeroed at each start.
  - The static chello shares 28 pages, copies 1, and zeroes 3.
  - So what a dynamic start adds in the kernel is mapping 250 more pages and zeroing 33 more. `spawn-4` leaves .bss for the first touch.
  - TheTaaJ's numbers come tonight: `imaged64-test`'s `timed` part prints libc's `spawn times:` for chello and dchello, twice each.
- **What is not shared yet** is libc.so *between different programs*: each program's image is its own sealed object, with its own copy of libc.so's pages. Sharing those would need an image made of several objects, the program's and libc.so's own file. That is for later (§4).
- **K212's condition:** the linking, the cache and libc.so are all in user space (imaged, packagefs's attribute, the build); the kernel gained nothing.

**A disk cache?** Not now.
- What a disk cache would save is the first start after a boot: a link of about 0.2 ms, plus libc.so's 3.2 ms check, once per boot.
- What it would cost: a file per image (1.2 MB each), written by imaged. That needs a key file or signature so it cannot be forged by whoever can write the disk, and invalidation when imaged's linker changes (`link::VERSION`).
- It is worth it only once images are mapped rather than copied, and only if the first-start numbers on TheTaaJ say so.

## The rule for shared objects (docs/shared-libraries.md §5a)

Every shared object TheTaaJ ships is linked with `user.ld`'s rules and the same libc, so it carries the note. When shlib-2 links a program with its libraries, imaged checks each of them as it checks the program: one of the other kind, or with no note, and the program is refused, naming that library.

## Bugs

1. **The test's libraries and programs were not shared or PIE on AArch64.** clang's bare-metal driver (`--target=aarch64-unknown-none-elf`, and x86_64's too) passes neither `-shared` nor `-pie` to the linker: it made an executable named `libtest.so`, and the program's link then said "libtest.so: unknown file type". Fixed: the tests and `imaged-test.sh` compile with clang and link with `ld.lld` directly.
2. **The library could not leave a symbol to the program** (`from_program`): fixed with `-z undefs` for the test libraries, as a shared library may.
3. **Linking a libc-sized library took 47 ms:** every relocation's symbol was looked for through every object's symbols. Fixed with a table made once, then a hash table, and names left where they are in the file: 0.85-0.98 ms (the numbers above).
4. **`imaged-test.sh`'s `chello-pie` had to go.** It was chello with its header changed to ET_DYN: code linked for a fixed address that says it can be moved. imaged-1 refused it, as nothing was linked then. Now imaged would link it, and the kernel would place it at random and it would crash. A forged header hurts only that program, so it is not guarded against. It is replaced by `dynmissing`, a real program needing a library nobody has.
5. **The float-ABI note of the test's objects:** on this branch C code uses SSE (TAAJ_CFLAGS), but libc's Rust half is soft float, and the note says libc's ABI: 0. The compiler's macros would say 1. So `imaged-test.sh` reads chello's note and gives the test's objects the same (`dynlink/note.h`). hardfloat-1 makes the two halves one.

## The goals

| Goal | Kept? How |
|---|---|
| Safe | A float ABI mismatch can no longer pass silently: refused with the reason, before anything is linked |
| Fast | 24 bytes in each program's read-only data; nothing runs |
| Self-hosting | The same scripts link on TheTaaJ: programs built there carry the note too |
| Portable | Both CPUs; the value from the target's features, not a list of targets |

## Not done

- **libc.so's pages shared between different programs:** an image made of several sealed objects (§4).
- **A disk cache of images:** not worth it yet (the numbers above).
- **The system's packages ship no libc.so yet.** It is in imaged-test's own package. Adding it to the base package (pkgtool's `programs`) waits for the first point above.
- **C++ with libc.so** (`libc++` as a shared library), and tcc and clang on TheTaaJ linking against it.
- A program overriding a libc function (`malloc`): libc.so is `-Bsymbolic`, so libc's own calls stay its own. That is the usual rule for a libc built this way; it is said in §5.
- Libraries' own constructors; TLS in more than one object; `dlopen` (shlib-3).
- Programs linked by tcc on TheTaaJ have no note, and so would be refused for linking with libraries. They are static, and that is not asked of them.

## How it was checked

Host tests and builds, in the day (boot tests run at night):
- `make libc-test`: passed. libc's `imaged-test` has 7 tests (2 new: the note read, and no note or another note not known); `imaged-plan-test` has 12 (1 new: a program of the other kind, or with no note, refused with that reason).
- `make libc64 cprogs64 user64 cprogs-aarch64 user-aarch64`: built. `readelf -n build/c/chello` and `build/c-aarch64/chello` show the note: "TheTaaJ", 4 bytes, 0 - soft float, as this branch's targets are.
- `rustc --print cfg`: `x86_64-unknown-none` and `aarch64-unknown-none-softfloat` have neither `sse2` nor `neon`. `aarch64-unknown-none` has `neon`, and hardfloat-1's `x86_64-unknown-none-hardfloat.json` has `+sse,+sse2`. So the note says 1 there.

Part 2, the same way:
- `make libc-test`: passed. `imaged-link-test` has 4 tests and 1 measurement (ignored):
  - a program and its library built for x86_64 and for AArch64, linked, and loaded as the kernel loads them at a random base. The pointer to the library's function and the library's pointer to its own counter come out right;
  - on this x86_64 host the image is run: `compute()` returns 42, through the library's code and data, the program's own variable, and a weak symbol nobody has;
  - the refusals, with their reasons.
- `make user64 user-aarch64 iso64 kernel-aarch64`: built, with no warnings.
- `imaged-test.sh`'s host half run alone, for both CPUs (everything before the boot): dynhello, libdyn.so, the signed package and the disk made.

Part 3, the same way:
- `make libc-test`: passed. It now also runs `imaged-cache-test`, 5 tests:
  - an image is taken only while every library is what it was;
  - each library is asked about;
  - one program's images are kept apart by their libraries;
  - the least recently used is put out first, by count and by bytes;
  - an image bigger than the cache is not kept.
- `cd fileserver && cargo test --release` (pkgfs-hash): 87 passed, among them `every_file_says_its_signed_hash`.
- `make libc-shared64 libc-shared-aarch64`: libc.so, libc_nonshared.a, and the dynamic chello and clib built for both CPUs.
  - `readelf`: libc.so has no TEXTREL and no INIT_ARRAY. Its only undefined symbols are main and `__taaj_program_array`. The note is the same as libc.a's.
- `imaged-link-test link_these` on the host links chello and clib with libc.so for both CPUs (the table above).
- `make user64 user-aarch64 iso64 kernel-aarch64`: built.
- `imaged-test.sh`'s host half for both CPUs: the package holds libdyn.so and libc.so, and the disk holds dchello, clib, dclib, `welcome` and `docs/`.

**Boot tests: for the night**, on this branch:
- `imaged64-test`, `aarch64-imaged-test`. They check:
  - dynhello says "dynhello: 42 from libdyn.so";
  - dchello says hello and exits 0;
  - dclib (libc.so) gives exactly clib's (libc.a) summary and failures, constructors and atexit among them;
  - dchello's image is kept when first linked, then taken twice, never linked again;
- `packages64-test` (imaged now `uses packages`);
- `boot64-test`, `aarch64-test`;
- `cxx64-test`, `aarch64-cxx-test`, `clang64-test` (the C++ and self-hosted links use the changed scripts);
- with `hardfloat-1` merged: `imaged64-test` again.

## Testing note

- `make libc-test`: imaged-test 7 passed, imaged-plan-test 12 passed.
- `readelf -n build/c/chello`: a note from "TheTaaJ" of 4 bytes, 0 on soft-float targets, 1 on hard-float ones.
- `make imaged64-test`: "imaged64-test passed". After `== spawned ==` the log has:
  - `[imaged] linked /dynhello with libdyn.so ahead of time: N bytes, M relocations for the kernel, in T us`;
  - `dynhello: 42 from libdyn.so`, `dyn 0`;
  - `posix_spawn: imaged refused /dynmissing: its library libmissing.so is not in /system/lib`.
  
  - `[imaged] linked /dchello with libc.so ahead of time: ..., kept`, and `dchello 0`.
  
  After `== dclib ==` it has clib's own summary line.
  
  The `imaged-test:` lines at the end are libc's spawn times and imaged's `/dchello from its kept image` lines: the journal's numbers for TheTaaJ.
