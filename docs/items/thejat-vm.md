# TheJat-VM: the road to rustc on TheTaaJ (Era 9), and what it needs

*Part of the work list. The rules, who is doing what now, and what waits for the user are in [`docs/who-does-what.md`](../who-does-what.md); the lanes in [`docs/lanes.md`](../lanes.md).*


The order matters here: each item is needed by the ones after it.

### Before R3: what Rust's std will ask libc and the kernel for

| # | Item | Size | Notes |
|---|---|---|---|
| J1 | **Real thread-local storage (ELF TLS)**: `PT_TLS` loaded per thread, the FS base / `TPIDR_EL0` pointing at a proper TLS block, `__tls_get_addr` for the general model | M | **Done (entry 099)** for static programs (local-exec); C++ still emulated until step E; no `__tls_get_addr` (no shared libraries) |
| J2 | **`getrandom`** in the kernel: RDRAND/RDSEED on x86, `RNDR` or virtio-rng on AArch64, mixed with timer jitter into a ChaCha20 generator; `getrandom()`, `getentropy()`, `/dev/urandom`-like call in libc | M | **Done (entry 099)**: ChaCha20, RDSEED/RDRAND/RNDR + timings; no virtio-rng, no `/dev/urandom` file |
| J3 | **`poll`** (and `select` on top of it) over pipes, files, sockets and the keyboard | M | **Done (entry 100)**: in libc, over the read ends' channels; sockets always "ready" until the network service says when data comes |
| J4 | **`sigaltstack`** and running a handler on it; SIGSEGV on a stack overflow reaches that handler | S | **Done (entry 099)** |
| J5 | **`dl_iterate_phdr`** (for the program itself only, no shared libraries) | S | **Done (entry 100)**, with `getauxval` |
| J6 | **`pthread_getattr_np`**, `pthread_attr_getstack`, `pthread_sigmask` | S | **Done (entry 100)**: glibc's 56-byte `pthread_attr_t`, `pthread_attr_setstack`, `pthread_getattr_np` (the main thread's too); `pthread_sigmask` was already there |
| J8 | **`realpath`, `getcwd`, `fchdir`, `opendir` on handles** | S | **Done (entry 100)**: `realpath` and `getcwd` were there; `open` with O_DIRECTORY, `fchdir`, `fdopendir`, `dirfd` added |
| J9 | **`posix_spawn` file actions for fd 3+** (E11 left over from Era 6) | M | **Done**: entry 092 (E11) for spawn; entry 100 checks it through exec too |
| J10 | **`waitid`, `WNOHANG` everywhere, SIGCHLD** | S | **Done (entry 099)**: PROCESS_NOTIFY; WNOHANG and WNOWAIT. MaK-WSL fixed an ordering bug in it (entry 105): the exit code is now published after the watchers' signals, so SIGCHLD's handler has run when `waitid` returns |
| J11 | **Wide characters**: `wchar_t` functions, `mbrtowc`, `wcrtomb` in UTF-8 | M | **Done (entry 205)**, with J87: musl's conversions, wctype and wcs*/wmem*, TheTaaJ's wcsto* and wide I/O; wide printf/scanf not yet; libc-test 66.1% and 64.9% |
| J12 | **`dlopen`/`dlsym` stubs answering "unsupported"** honestly | S | **Done (entry 100)**: `dlopen(NULL)` works, `dlsym` says no, `dlerror` says why |
| J13 | **zlib** ported (for rustc's metadata compression) | S | **Done (entry 100)**: zlib 1.3.2 in `ports/zlib`, `make zlib64`/`zlib-aarch64` |
| J14 | **LLVM 23** for TheTaaJ (our port is 18; rustc 1.100 needs 23) | L | **Done for x86_64 (entry 340)**: LLVM, Clang, lld and the C++ runtimes 23.1.5, built with a host LLVM 23; clang and lld 23 on TheTaaJ write and link byte for byte as the host's; C++ on real ELF TLS. AArch64's LLVM 23 is J110 (the user, 2026-12-05) |
| J110 | **LLVM 23 for AArch64**: clang, lld, llc, llvm-mc and llvm-tblgen built for AArch64 TheTaaJ, and `aarch64-clang-test` and `aarch64-llvm-test` back in `make test64` | M | **Done (`j110-1`, unmerged)**: LLVM 23 for AArch64 (`make llvm-aarch64`) and rustc 1.100.0 for aarch64-unknown-taaj (rustc-aarch64-1); `aarch64-clang-test`, `aarch64-llvm-test` and `aarch64-rustc-test` back in `make test64`, run only where built (`TEST64_A64_TOOLS`) |

### Era 9 proper

| # | Item | Size | Notes |
|---|---|---|---|
| J15 | **R3 Rust's std**: `x86_64-unknown-taaj` and `aarch64-unknown-taaj`, std over our libc, `panic = "abort"` first | L | **Done (`std-1`)**: std for `x86_64-unknown-taaj` and `aarch64-unknown-taaj` over our libc - the libc crate's module written from libc/include with every layout asserted, std patched (posix_spawn, the monotonic condition clock, getrandom), tools/build-std.sh from the pinned nightly; `rusthello`'s 23 checks (files, env, threads, time, Command) pass on both CPUs (std64-test, aarch64-std-test). std's own tests: after J16 |
| J16 | **R3b unwinding**, if rustc needs it (libunwind for TheTaaJ, `.eh_frame_hdr`) | M | **Done (entry 337)**: panics unwind (both targets, std with panic_unwind), through the C++ port's libunwind, now built with threads; rusthello catches panics, drops values on the way, 1000 panics on 4 threads, a backtrace; cxxlib throws on 4 threads at once. Function names in backtraces: with J21 |
| J21 | **R4 rustc runs on TheTaaJ**, cross-built with `x.py`; `taajfs.rlib` byte for byte as the host's | L | **Done (`rustc-1`)**: rustc 1.100.0 for x86_64 TheTaaJ, from the release's source by its own x.py (`tools/build-rustc.sh`, `ports/rustc`), one static program with LLVM 23 (threads on) linked in; `rustc64-test`: taajfs compiled there in 2.41 s, rustup's rustc 1.100.0's rlib byte for byte. AArch64: after J110 |
| J22 | **R5 a Makefile driving rustc without cargo**, checked against cargo on the host | L | |
| J23 | **R5 nasm ported**; the BIOS loader built with clang (`--target=i686-elf`) | M | **Done (entry 334)**: NASM 3.01 in `ports/nasm` (its C as released, `config/config.h` by hand), `make nasm64`/`nasm-aarch64`/`nasm-host`; `nasm64-test` and `aarch64-nasm-test` assemble the BIOS loader's own sources on TheTaaJ, every file byte for byte as the same NASM on the host; on the run disks. The bootloader half (stage2 built with clang) was MaK-WSL's, `boot-secure` (entry 259) |
| J24 | **R6 our own ISO 9660 / El Torito writer** (a Rust program) | M | **Done (`iso-1`)**: `tools/mkiso` - ISO 9660 with El Torito (BIOS and UEFI) and the hybrid MBR with partition 1's own descriptors and appended partitions, reproducible to the byte; every image and script uses it, xorriso only reads one in a host test |
| J25 | **R6 the milestone**: `make` on TheTaaJ builds everything, the image boots and passes test64, and builds itself again to the same bytes | L | **Built, unmerged - `repro-1` (MaK-WSL, 2026-12-21; on `user-build-1`):** the host half of "the same bytes": one commit built twice, in two places and at two times, gives the same ISOs, kernels (PC and AArch64), loaders, ESPs and C and Rust programs, byte for byte - `make repro64-test` builds and compares. The causes fixed: cargo hashing a crate outside its workspace by its absolute path (a top `Cargo.toml` workspace of kernel64, user, libc), the build's time in revision.h, the PE and COFF time stamps, FAT's volume id and dates and the ISO's random disk signature (`SOURCE_DATE_EPOCH`, the commit's time); the kernel key is given (`KERNEL_KEY`). **Left:** TaajFS images (random volume ids, the host's clock in file times, the per-tree package key, pkgtool's index time); the same two builds on TheTaaJ itself (TheJat-WSL's driver, stamps and key given); journal NNN-repro-1 |

### Memory, also needed for big builds

| # | Item | Size | Notes |
|---|---|---|---|
| J29 | **Programs loaded page by page from their file** (not whole, not twice in memory) | M | A 182 MB rustc. Needs J58: sharing the program object's frames as code is only safe once nobody can write them (entry 103). **Done (entry 270)**: a sealed image's read-only pages are its object's own frames; `taaj::start` and `posix_spawn` seal. Left (checked 2026-12-12): the keyboard's shell sealing what it starts (`shell.rs` reads a program into an object and starts it unsealed), and pages read from the file only when first touched (K88's pager, entry 307) |
| J58 | **Sealed memory objects**: an object made read-only for good - no writable mapping or handle left - checked by the kernel before it shares the frames | M | For J29; maybe for real shared file mappings later. **Done (entry 270)**: `MEMORY_SEAL` (55), `taaj::memory_seal`; refused while a writable mapping exists |

### C and C++ library, left over from Era 6

| # | Item | Size | Notes |
|---|---|---|---|
| J32 | `scanf`/`fscanf` from streams | S | **Done (entry 206)**: one scanner for strings and streams, numbers read by their grammar with one character given back (so "10e" is no number, as C says); libc-test 66.6% and 65.4% |
| J33 | `%a` in printf; long double done properly (`strtold`, `%Lf`) | M | **Done (entry 209)**, in two halves: hexadecimal first (the `hex-float` journal entry: %a and %A for double and long double, hex floats in strtod, strtof, strtold), then decimal (strtold of decimal text and %Lf, %Le, %Lg to the long double's last bit) |
| J34 | `erf`, `erfc`, `tgamma`, `lgamma` and the long double math | S | **Done (entry 201)**: musl's, the long double ones for the x87 on the PC and what compiler-builtins lacks on AArch64, the Bessel functions and the POSIX/GNU extras besides; libc-test 59.7% and 58.5%, math 96.5% and 94.0% |
| J36 | libc descriptors follow the file, not the name (rename/remove of an open file) | M | **Done (entry 115)**, by J60 |
| J37 | `getenv`/`setenv` with a real environment passed to children | S | **Done** before this list (`environ`, posix_spawn's envp; checked through exec in entry 100) |
| J38 | `execvp`, `PATH` search; a `/bin` directory | S | **Done (entry 100)**: the exec family as spawn-and-wait with the exact exit code; PATH, or `/` then `/bin`. The `/bin` directory itself waits for step D |
| J39 | `argv[0]` is the program's real name (not "program") | S | **Done**: argv[0] is the parent's (checked in entry 100) |
| J40 | libc++ `<filesystem>`, `random_device` (after J2), wide streams | M | **Done (entry 246)**: all three on (random_device on arc4random); the C library's wcscoll, wcsxfrm, the wide printf family, `%lc`/`%ls`, fseeko, ftello, pathconf; `cxxfs` checks them on TheTaaJ. Time zones still off |
| J41 | Double `free` and overrun detection in `malloc` (a debug mode) | S | **Done (entry 208, J88)** |
| J42 | Host tests for `malloc`'s family | S | **Done (entry 208, J88)** |

### Developer tools on TheTaaJ

| # | Item | Size | Notes |
|---|---|---|---|
| J43 | Shell: variables, `if`, `for`, `&&`, `||`, `;`, wildcards | M | Build scripts need them. `sh` has them; Era 20's J82 brings them to the shell at the keyboard. **Done by J82 (entry 339, shell-1)** |
| J44 | Shell: `2>`, `2>&1`, here-documents, `exec` for the last command | S | `sh` has them; Era 20's J82. **Done by J82 (entry 339, shell-1)** for scripts and copies of the shell. Left (checked 2026-12-12): `2>`, `2>&1` and here-documents at the keyboard, refused by name there (J82's rest) |
| J45 | Rebuild only what changed in `/src/build` (make with real dependencies) | S | **Done (entries 083 and 245)**: make rebuilds only what is out of date (083); the hand-written header rules made whole (`u128.h`, 245). Generated ones need tcc's `-MT` |
| J46 | Install the built libc and programs over `/lib` and the root | S | **Done (entry 245)**: `make install` in `/src/libc/c` puts libc.a over `/lib`'s and the 12 programs into `/bin`, each copied beside its place and renamed over it; `libmake64-test` checks it |
| J47 | `cp -r`, `rm -r`, `mv`/`cp` with many names, `find`, `grep`, `diff`, `wc`, `sort`, `head`, `tail` | M | **Done (entry 234)**: `head`, `tail`, `sort`, `grep`, `find`, `diff` in C (`libc/programs`), held to GNU's by `make tools-check`; `cp -r`, `rm -r`, `cp`/`mv` with several names; `getline` in the C library. `wc` stays the Rust one |
| J48 | A pager (`less`-like) and per-command help | S | **Done (entry 342, shell-3)**: `less FILE` on termios's raw mode; `help` lists the names, `help NAME` tells of one |
| J49 | Editor: undo, selection, copy and paste, search, go to line, line wrap | M | **Done (entry 228)**, by MaK-WSL/desktop (its lane): every change through `gui::text`'s two primitives, kept to undo (Ctrl+Z, Ctrl+Y; a word typed is one change, a paste one, a selection typed over one); Shift with the moves, a drag, Ctrl+A select; Ctrl+Shift+C, X (new: `Event::Cut`), V; Ctrl+F, Ctrl+N find, round to the start; Ctrl+L go to line; Ctrl+W wrap, the view by rows |
| J50 | `git`-like tool, or at least `patch` | L | **Done (entry 335)**, as `patch`: POSIX's, in C beside the other tools (`libc/programs/patch.c`) - unified, context and POSIX's default diffs, offsets and fuzz, rejects, -p/-R/-N/-o/-b/-l/-E; `tools-check` holds it to GNU patch (45 cases), `tools64-test` runs it on both CPUs. A `git`-like tool is not made: nothing on TheTaaJ needs one yet |

### Test suite health

| # | Item | Size | Notes |
|---|---|---|---|
| J51 | Test programs out of the kernel image (onto the test disk) | M | The kernel image has ~500 KiB left under 3 MiB (entry 122). **Not needed: K130 came** (entry 146) - the BIOS loader takes a kernel up to 1 GiB, so the every-boot self-tests stay in the kernel, as U7 decided (2026-11-27) |
| J52 | A test that fails when rule 1 or rule 3 of `threads.rs` is broken | S | **Done (entry 119)**: rule 1 checked at every switch (the lock still held where it is released), rule 3 by the threads self-test (a waiter woken before it waits is still in its queue); each broken on purpose panics. Found and fixed with it: a panic on a machine with more CPUs than the kernel uses was a triple fault (the stopping NMI reached the CPUs left asleep); `fault-test.sh`'s new `page@20` checks it |
| J53 | A test for the ticks mutation from entry 097 (late timer interrupts) | S | **Done (entry 128)**: the late-interrupts self-test (35 ms with interrupts off); entry 097's mutation now caught on x86 (on AArch64 it changes nothing) |
| J54 | A fresh `git clone --recurse-submodules` builds and passes (in a clean container) | S | **Done (entry 133)**, by J92 |
| J55 | Programs moved into `/bin` on the run disks (libc's exec and the shell both look there, entries 100 and 101) | S | **Done (entry 187)**: the run disks, `make cput`, `put-tcc.sh` (`/bin/tcc`) and the shared test disk put every program in `/bin`; `put-program` removes an older disk's copy in the root as it fills `/bin`; the tests that read a program as data name `bin/ls` and `/bin/cwords` |
| J56 | zlib (and later other libraries) installed on TheTaaJ's disk with its header, for programs compiled there | S | **Done (entry 333)**: `tools/put-zlib.sh` installs `/lib/libz.a`, `/include/zlib.h` and a configured `zconf.h` on the run disks and the tcc boots' disks; `tcc64-test` and `aarch64-tcc-test` compile a zlib program there with `-lz`, whose `hello.gz` the host's zlib reads |
| J57 | exec without the go-between: signals sent to it passed on to the program it started, and a keyboard handed on | M | **Built, one part left.** Exec keeps the pid (MaK-WSL's j57-1 to j57-5, entries 397-401; the debugger joined, 403): there is no go-between, so a signal sent to the pid reaches the new program, and the parent's wait sees it end. libc's `exec*` hands on every descriptor not marked close-on-exec, standard input too, whether a pipe, a terminal or a file (`libc/src/spawn.rs`, `hand_down`). **Built, unmerged - `j57-7`** (MaK-WSL, 2026-12-21; `j57-6` is entry 402): the keyboard as standard input is handed on by an exec - a copy to the next self with abi::startup::KEYBOARD, so it asks the same shell for its lines; never by a spawn; nothing for a 0 closed or close-on-exec. Two exec bugs fixed with it (a close-on-exec standard input was handed on; a keyboard copy without the flag would wait for ever); a third found and fixed with TheJat-WSL's two init.rs lines (mail 351): an exec with a standard input and a descriptor from 3 up asked init with 9 handles, one more than a message carries (EIO) - no group is sent for an exec now. Boot-tested by `cexec typed` and `echo piped | cexec` in boot64-test. **Left:** two lines in init.rs (TheJat-WSL's, journal NNN-j57-7): P1, the keyboard input given with DELEGABLE, as every other input is; P2, no group made for an exec (the kernel places the next self itself) - then libc's one line, no group sent for an exec. Until then the exec'd program still starts with no input, and j57-7's boot64-test fails on those two lines. `fork` is ENOSYS, but that's not this item. |
