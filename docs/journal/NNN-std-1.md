# Rust's std on TheTaaJ

*Journal entry #NNN · J15 (R3), in a branch (`std-1`) stacked on `iso-1`. Written on TheJat-WSL/ci, the night of 2026-12-04, the user asleep: TheJat-VM's lane (Era 9), taken on at the user's word.*

## Why

Every Rust program on TheTaaJ was `#![no_std]`, written against the `taaj` crate. rustc is an ordinary std program, and so is nearly every Rust program there is: Era 9's R3 asks for std, with `target_os = "taaj"`, over TheTaaJ's own C library - the way Rust supports other Unix-like systems. It is done when a program using files, the environment, `process::Command`, threads and time runs on both CPUs.

## What it is

- **Two targets**: `ports/rust/x86_64-unknown-taaj.json` and `aarch64-unknown-taaj.json`. `os: taaj`, family `unix`, hardware floating point (as C programs have it - the kernel saves it per thread), static and not position-independent (libc.a's C part is built `-fno-pic`), linked with `user/user.ld` like every program.
- **The `libc` crate's TheTaaJ module, written from our own headers**: `tools/rust-libc-taaj.py`, given `ports/rust/libc-taaj.manifest`, asks clang for everything:
  - each typedef's type;
  - each structure's fields, offsets, size and alignment (`-fdump-record-layouts`);
  - each number (from the assembly of a constant), for x86_64 and AArch64 apart, writing `#[cfg]` where they differ (`wchar_t`'s sign).

  `consts auto` takes every `#define` the crate also knows, with the crate's type (527 of them).

  Every structure written, and every one the crate defines for all Unixes (`timespec`, `iovec`, `pollfd` ...), gets **compile-time assertions of its size, alignment and every field's offset** as clang laid it out. A layout that ever drifts from the headers is a build error of the crate, never memory read wrong.

  The pthread initializers are C's own bytes.
- **std, patched** (`ports/rust/std-taaj.patch`, 14 files): `std::os::taaj` (its raw types, `MetadataExt` over our `struct stat`), and TheTaaJ named where std picks a system's way:
  - `posix_spawn` (with `addchdir`) to start programs - there is no `fork`;
  - `getrandom`;
  - `st_mtim` and `st_atim`;
  - `__errno_location`;
  - the general argument handling;
  - no thread names;
  - processors counted by `sysconf`;
  - the program's own file from `__taaj_executable`.
- **`tools/build-std.sh`** makes it all from the pinned nightly as rustup installed it, downloading nothing:
  1. the toolchain hard-linked into `host-tools/rust-taaj`, its library sources copied;
  2. the two patches;
  3. the libc crate - the nightly's own vendored copy - given its generated module;
  4. std's workspace pointed at it.

  It does this again only when an input changed, by a stamp. Programs are built in a directory named by that stamp: `-Zbuild-std` does not see std's sources change, and twice tonight a changed std was linked against an old one.
- **The C library, for std** - each a real gap, filled as POSIX says, or answered truthfully:
  - `readv` and `writev`, with `sys/uio.h`;
  - `getsockopt`: SO_ERROR, SO_TYPE, SO_REUSEADDR, TCP_NODELAY (on: TheTaaJ's TCP never delays a write), IPV6_V6ONLY; ENOPROTOOPT for the rest, named in the headers;
  - `pthread_condattr_setclock`/`getclock`: a condition's clock in what was padding of `pthread_cond_t`, so std's timed waits run on the monotonic clock;
  - `posix_memalign`;
  - `posix_spawnattr_setflags` and the rest: what a new program is anyway is taken - signals at their defaults, an empty mask, its own process group and session - and anything else refused;
  - `posix_spawn_file_actions_addchdir` (POSIX 2024; glibc's `_np` too), a relative program path taken from the new directory;
  - `setgroups`, `setuid`, `setgid`, `setsid`, `setpgid` and `chroot`, as the system's model is - no users or groups yet, each process its own session and group, files by namespace (ENOSYS);
  - `sysconf`: `_SC_HOST_NAME_MAX`, and the processors the calling thread may run on (it said 1, from when a program had one thread);
  - `WIFCONTINUED` and `WCOREDUMP` (never true of a status here);
  - `MSG_PEEK` and `SO_LINGER` named and refused.
- **The unwinder is the C++ port's own libunwind**: a Rust std program is linked as a C++ program is (`user/cxx.ld`, which keeps the unwind tables), with `libunwind.a` made from the port's libunwind objects. std's backtraces walk real frames, and there is one unwinder for both languages.
- **`rusthello`** (`ports/rust/hello`), the boot test's program, 23 checks:
  - files, directories and their metadata;
  - the environment, the arguments, the current directory and the program's own file;
  - four threads, a mutex and a channel; a condition's time limit, and its waking;
  - the processors; sleep; the time of day;
  - a child started with `Command`: its arguments, environment, output and exit code, and one started in another directory.
- **`std64-test`, `aarch64-std-test`** run it on each CPU, in test64.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| std's backend | Over our libc, a Unix like the others | Straight over system calls: std's Unix code is what is most used and tested, and libc already exists (Era 9's plan) |
| The libc crate's module | Written from the headers by a tool, every layout asserted | By hand, from reading the headers: 2,000 lines where one wrong offset is memory read wrong, silently - the kind of failure this project does not allow |
| Starting a program | posix_spawn, std's own path, with addchdir in libc | fork: TheTaaJ starts a program from its file, never by copying one (J9) - fork stays ENOSYS, and std's fallback fails with it, honestly |
| Hard floating point | As C programs | The bare-metal targets' soft-float: every float a library call, for no reason here |
| Static, not PIE | libc.a's C part is `-fno-pic` | Static PIE as the `taaj` crate's programs (K25): the C library would have to be built PIC first |
| A capability std asks that is not here | Named, and refused at run time with the right error | Left out, so std would not build; or pretended, so a program would think it had it |

## Bugs

- **Mine, found on the way**:
  - std twice linked against a stale libc crate: `-Zbuild-std` treats std's sources as fixed. Now every rebuild is clean by construction (the stamp's directory).
  - The generator skipped its own crate (a path test matched `taaj-libc`), and wrote negative numbers into unsigned constants.
  - The first `getsockopt` had no C declaration.
- **A stand-in unwinder in libc would have broken every C++ program.** The first std build took `_Unwind_Backtrace` and `_Unwind_GetIP` from a two-function stand-in in libc.a. libc++.a holds libunwind, with both; a C++ program that throws pulls them from there, and libc.a's - one global object with everything of libc's Rust in it - would have clashed ("duplicate symbol"). It was found by reading, before the C++ boots ran. The stand-in is gone; Rust std programs link libunwind as C++ programs do.
- **`clib` assumed one processor**: its sysconf check said `== 1`; now the processors are counted, and it checks `>= 1` and that both questions agree.
- **What the boot tests of `iso-1`, run from this tree, showed**: install and A/B boots failing for a stale bootloader checkout (MaK-WSL's boot-3 had added `diskboot.bin`) - the checkout updated to main's pointer, nothing changed in it.

## How I checked it

- **Host**: the crate's layout assertions, both CPUs, at every build of std. `clib`'s new section compiled `-Werror` for both.
- **Boot**:
  - `std64-test` and `aarch64-std-test`: `[rusthello] 23 checks, all passed` on both;
  - `boot64-test`: `library: 261 checks, all passed`, with readv/writev, posix_memalign, the monotonic condition, setgroups, the socket options and the spawn attributes;
  - then `make test64`.

## Not done

- **J16, unwinding**: backtraces checked on TheTaaJ; `panic = "unwind"` (std built so, and libunwind made thread-safe - the port builds it `_LIBUNWIND_HAS_NO_THREADS`, from before programs had threads).
- **Not in libc yet** - std's calls refuse them, and say so:
  - peeking at a socket;
  - socket timeouts (SO_RCVTIMEO/SNDTIMEO);
  - linger;
  - multicast;
  - thread names.
- **std's own tests on TheTaaJ**, "a chosen subset" (R3's done-when): after J16, for the ones that panic.
- **Rust 1.100.0's std**, for rustc (J21): the patches are against the pinned nightly's sources; `x.py` builds its own std, and the same changes go there.

## What I learned

The hardest part of a new Rust target is not std, which knows how to be a Unix, but the libc crate, which must know exactly what this Unix's C library is. Generating it from the headers, with every layout asserted, turned a review of 2,000 lines into a compiler's yes or no - and when it said yes, std's first program ran first time.

## Testing note

Start: `make run64`, after `make std64-test` (which puts `rusthello` on its test disk; for the run disk: `make rusthello64`, then `tfstool put build/run64.disk bin/rusthello build/rust-taaj/rusthello-x86_64`)

| Type | You should see |
|---|---|
| `with programs rusthello` | `[rusthello] 23 checks, all passed` |
| `rusthello where` | `/` |

Automated: `make std64-test aarch64-std-test`; `make rust-std` makes the toolchain (`tools/build-std.sh`).
