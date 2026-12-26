# k261-macros-1 (K261): killpg, late libraries using earlier thread-locals, and how far Rust proc-macros on TheTaaJ get today

*Journal entry · TheJat-WSL, 2026-12-25. On MaK-WSL's `k216-shared-7` (TheTaaJ 35c183a9a, TheKernel 634307b: libc++ and Rust's std as signed shared libraries in /system/lib, unmerged). K261 (`docs/items/era-25.md`): cargo on TheTaaJ - "Left: proc-macros (... they wait for a shared-library rustc, K216)". Three parts, a commit each: libc's `killpg` (MaK-WSL's ask, mail 565), imaged's late libraries using thread-locals of images loaded before them, and the proc-macro step itself as far as it can be built today. Files: `libc/c/signal.c`, `libc/include/signal.h`, `libc/programs/clib.c`, `tools/killpg-host-test.sh` (new), `tools/build-std-so.sh`, `ports/rust/dynamic/std-shims.c` (gone); `user/src/bin/imaged/link.rs`, `docs/shared-libraries.md` §5, `libc/programs/dlopentest.c`, `liblatetls.c`, `liblatetlsuse.c` (new); `ports/rust/late/` (new), the `Makefile`; TheKernel's `kernel64/scripts/imaged-test.sh` and `std-test.sh`.*

## What was there (searched first)

- **K261's row** (era-25): cargo built (`cargo-1`, entry 515), the local mirror (`cargo-mirror-1`, 1119), `cargo-curl-1` (1144) merged; "Left: proc-macros, crates.io and TLS". Branches: `k261-1`, `cargo-2`, `cargo-curl-1` merged; **`k261-tls-1` and `k261-arm-1` unmerged** (cargo over HTTPS on x86_64 and AArch64 - curl's TLS over libc's `taaj/tls.h`). Nothing of proc-macros on any branch (`git branch -r | grep -i 'k261\|macro'`).
- **`k216-shared-7`'s journal** (NNN-k216-shared-7, its "Rust proc-macros (K261)" part): a proc-macro is loaded by rustc into rustc, so it "must be built against the std *rustc itself* runs with"; rustc on TheTaaJ is static; imaged refuses "the thread-local ... of a library loaded before it: not yet". Its Bugs 3: `killpg` missing from libc.so, stood in for by `std-shims.c`.
- **J21's journal** (347, `rustc-1`): rustc 1.100.0 for TheTaaJ, one static program of 178 MB built by the release's `x.py` (`tools/build-rustc.sh`); `rustc_driver` an rlib; "dropping unsupported crate type dylib" expected (`dynamic_linking: false` in `rustc_target`'s taaj spec); libloading given a `taaj` case. The first build takes "about half an hour and 15 GB".
- **imaged** (shlib-2 .. -11, `link.rs`): a late library's own thread-locals go in libc's static reserve, 1 KiB in every thread (shlib-9, `threads.rs`'s RESERVE, glibc's "static TLS surplus"); a `PT_TAAJ_LATE_TLS` header per part; `__tls_get_addr`'s module 2 means "from the thread pointer".
- **libc's process groups** (`system.rs`): each process is its own group and session, numbered as the process (`getpgid`, `setpgid` only for itself, posix_spawn's `SETPGROUP` only 0). `kill` (signal.c) signals the caller or a child it started (`__taaj_signal_child`), ESRCH otherwise. K100's groups (`sched_group_create`, the shell's jobs, init's sessions) are *scheduling* groups: handles that share CPU time, with no number a signal could name.

## Part 1: killpg

- **`killpg(group, signal)`** (signal.c): POSIX's `kill(-group, signal)`. POSIX leaves `group <= 1` undefined; Linux and glibc: group 0 is the caller's own group, and a negative group is EINVAL - followed.
- **`kill(-group)`** now means a group: every process is a group of its own, so group g is process g - the caller itself, or its child g, or ESRCH. Nobody else's group can be reached, as nobody else's process. `kill(INT_MIN)` is ESRCH (no positive group number; `-INT_MIN` is never computed). `kill(-1)`, "every process it may signal", stays ESRCH as before: it would be every child, and the children's list is `spawn.rs`'s (MaK-WSL's k45-2 is working there; not touched).
- **`std-shims.c` is gone**: `build-std-so.sh` no longer compiles or hashes it; libstd-HASH.so links with `--no-allow-shlib-undefined` and finds `killpg` in libc.so (std64-test's library is built without it).

## Part 2: a late library using thread-locals of earlier images

**The choice: static places, not a DTV.** Every thread-local on TheTaaJ is already at a fixed place from the thread pointer: the start image's one block (shlib-3) and the reserve every thread keeps for late libraries (shlib-9). So a late library's reference to an earlier library's thread-local is a constant too, written by imaged - no relocation the kernel must learn, nothing at run time.

- *Rejected, a DTV with blocks allocated per thread on first use* (glibc's dynamic TLS): initial-exec code (x86_64's TPOFF64, which libraries built `-ftls-model=initial-exec` use) cannot be served by a DTV at all; `__tls_get_addr` would have to allocate (it can run in a signal handler, where malloc may not); every access would check a generation counter; and every thread's vector would grow under dlopen's feet. Glibc keeps both because big libraries can overflow its surplus. Measured in shlib-9 (and here: libstd-HASH.so's part is 144 bytes, liblatea 12, liblateb 40), parts are small; a library that does not fit is refused with the reason. A DTV can still be added beside this if a big late library ever needs it.
- **How imaged knows where an earlier part is**: each image's objects' table (`PT_TAAJ_OBJECTS`, shlib-6) holds a copy of every object's program headers. Its copy of an object's `PT_TLS` now carries `PF_TAAJ_FROM_THREAD` (0x00100000, one of p_flags' OS bits) and, in p_paddr, the part's offset from the thread pointer (signed): `link` writes it for the start image's objects (`start_image_from_thread`: the part's offset in the block, through libc's layout), `link_late` for a late image's (its place in the reserve). Nothing that reads the table (dl_iterate_phdr's callers, libunwind) looks at a PT_TLS's flags or physical address; `dl_iterate_phdr` is unchanged.
- **Reading it back**: `Held::read` records each object's mark (`marked_from_thread`); `Process` gets `global_thread_local` and `thread_local_within` (default None, so the tests' own Process types are unchanged); `link_late`'s thread-local branch is one function, `late_thread_local`: the library's own part, else the global scope, else the library's own scope (a new library's part in the reserve, or a library loaded RTLD_LOCAL before) - the order `link_late` looks an ordinary symbol up in.
- **Every model**: general dynamic (module 2 and the offset), initial-exec (the offset), TLS descriptors (libc's resolver and the offset), and x86_64's local dynamic (Bugs 1).
- **An image linked by an older imaged** has no mark: a late library naming its thread-locals is refused - "the thread-local X of a library loaded before it: ... does not say where they are (linked by an older imaged)" - never linked wrongly. `VERSION` is "imaged-link 7", so no image kept by the older imaged is taken.

## Part 3: proc-macros - what was found, what was built, what is left

**A finding that changes the plan.** k216-shared-7 wrote that a proc-macro must be built against the std rustc itself runs with, so rustc would need a shared std. Upstream rustc does not work so: rustup's 1.100.0 `librustc_driver-*.so` needs no libstd (std is linked into it statically; `llvm-readelf -d`), while proc-macros are linked against the sysroot's `libstd-*.so` - a *second* std in rustc's process, beside rustc's own. The proc-macro bridge shares no std state between the two (its buffers carry their own functions to grow and free them). What a proc-macro needs is the *same compiler's* std as a shared library and a process that can load it. So for TheTaaJ:

- rustc can keep std inside, but must be a **dynamic program** - libc.so, libunwind.so (one unwinder, which must see the macro's tables) and libc++.so shared - because a static program cannot dlopen anything: the macro's libstd needs libc.so, and a second libc in a process would be a second malloc, a second thread manager, a second signal state.
- The first macro brings libstd-HASH.so into a late image with it; **every macro after it names std's thread-locals in an earlier late image** - Part 2.

**Built: rustlate, the same shape with what exists** (`ports/rust/late`, run by `std64-test`):

- `rustlate`: std inside (-Zbuild-std, the pinned nightly's patched std), libc.so and libunwind.so shared (k216-shared-7's dynamic target) - rustc's shape;
- `liblatea.so`: a Rust `dylib` built `-C prefer-dynamic` against libstd-HASH.so; loaded first, it brings the library in (late image 1, `with [libstd-8d0f9bd78974f667.so]`);
- `liblateb.so`: a second, needing latea; its image (2) reaches latea's `#[thread_local]` static `LATEA_SHARED` directly (DTPMOD64/DTPOFF64 against it) and std through image 1;
- from the main thread, a thread running before the loads and one made after: each library's thread-locals are the thread's own and start as their templates say; a panic thrown and caught inside each library (std's panic count, a thread-local; libunwind.so finding a late image's tables); latea's thread-local written through lateb's reference is what latea reads, and back. "[rustlate] 22 checks, all passed".

**Not built: a dynamically linked rustc, and so no real proc-macro in `cargo build` and no `procmacro64-test`.** Two reasons, one of them a decision for the user:

1. **Disk**: rebuilding rustc with `x.py` takes about 15 GB (J21; `TheTaaJ-fix10`'s tree is 17 GB, and it may not be changed). C: had 26 GB free all day, beside some 14 lanes, against the lanes' floor of 25 GB.
2. **Policy (the user's)**: imaged loads a library only from `/system/lib`, by name, out of signed packages (shlib-8, design §6; dlopentest checks that `/home/libevil.so` is refused). A proc-macro is a library cargo has just built in the project's `target/` - unsigned, anywhere. Some door is needed: (a) a right in rustc's manifest to have imaged link a library the process hands over as a file (as the JIT decision gave a jit handle to one program, never W+X), the image marked as unsigned code; (b) a key of the developer's own that cargo's build signs macros with, trusted for that user's processes only; or (c) proc-macros run out of process, in a helper rustc talks to (rust-analyzer's proc-macro-srv does this; rustc itself does not). (a) is the smallest; (c) keeps macros out of rustc's address space.

**The remaining plan**, once there is room and a yes:

1. `ports/rustc/rustc-taaj.patch`: the taaj targets in `rustc_target` with `dynamic_linking: true`, PIE and full RELRO (the k216-shared-7 dynamic target's settings), `crt_static_default` and `crt_static_respected` kept, so programs stay static by default and `--crate-type proc-macro` and `dylib` are built rather than dropped;
2. `x.py` then builds `libstd-*.so` (std's `crate-type = ["dylib", "rlib"]`) for `x86_64-unknown-taaj` against libc.so and libunwind.so: the sysroot's dylib std, packaged and signed as k216-shared-7's is (rustc's own `-C metadata` hash is already in its name - the same refusal of a mismatched std);
3. rustc linked as a dynamic program: `-C target-feature=-crt-static`, libc.so, libunwind.so, libc++.so (LLVM's C++); rustc_driver and std stay inside it, as upstream. Checked here for size: upstream's driver has 112 298 RELATIVE relocations, under the kernel's `RELOCATIONS_MAX` (1 << 20), and 178 MB is under imaged's `IMAGE_MAX` (1 GiB); its TLS (13 KiB) goes in the start image's block;
4. the door of point 2 above;
5. `procmacro64-test`: `cargo build` on TheTaaJ of a crate using a small derive of its own, then `serde_derive` from the local mirror (`tools/cargo-mirror.py`), and the program run.

## Bugs

1. **Rust's std loaded later wrote its own thread-locals over the thread's record.**
   - *Evidence:* the first std64-test with rustlate: `[imaged] linked liblateb.so ...`, then `[process] general protection fault at 0x7596189d99 in user mode`, `rustlate 139`. The crash report (`var/log/crashes/...-rustlate-93` on the test disk): rip in libc.so's heap (`mov (%rax),%rcx`, rax 0x1f00001c58da2709); the caller read the thread's record from `%fs:8` and got the main thread's static record **plus one** (r15 - 0x4b8 = libc.so's 0x2017e0 + 1).
   - *Cause:* x86_64's local dynamic model. latea's `thread_local!` counter is reached through one (module, base) GOT pair naming no symbol - lld writes no DTPOFF64 for its second word, only 0 - plus the variable's offset in the library's own segment, a constant in the code. imaged wrote module 2 and left the base 0, so `__tls_get_addr(2, 0)` gave the thread pointer itself, and `CALLS += 1` incremented the TCB's second word, the thread's record. The same pair in a *start* image gave the block's start, right only for the library whose part is first in the block. No C test had a static thread-local in a library; Rust's std reaches all its own so.
   - *Fix:* `local_dynamic_base`: a DTPMOD64 naming no symbol with no DTPOFF64 at its pair's second word gets that word made the object's part's start - its offset in the block (module 1, `link`) or its place from the thread pointer (module 2, `link_late`) - plus what the file had there.
   - *Proof:* `local_dynamic_thread_locals_start_at_their_part_on_x86_64` (a local dynamic library second in a start image's block, and loaded later); fails with either half taken out (mutants M11, M12) and when the check of the pair's second word is turned round (M13). std64-test's next run passed.
2. **A host test that no longer matched its library.** `the_boot_tests_late_library_links_against_its_program` (run only with TAAJ_C_DIR) expected 3 relocations into image 0 from liblate.so; it has 5 since shlib-11's `late_copy` (memcpy and strlen). *Cause:* the test is skipped without TAAJ_C_DIR, so nobody had run it since. *Fix:* 5, the comment saying why. *Proof:* it passes with `TAAJ_C_DIR=build/c`, and now also links liblatetlsuse.so after liblatetls.so.
3. **Two killpg mutants survived the first host test** (hand mutation, below): `killpg` passing `group` instead of `-group`, and `kill` taking -1 as a group. Both are the same answer while no child is numbered 1. *Fix:* the host test's stand-in has a child 1 too; both now fail it.

## What it touches of others' work

- **`user/src/bin/imaged/link.rs`** - unmerged `j29-paged-2` (mine) changes it too. My hunks: the module comment; `PF_TAAJ_FROM_THREAD`, `mark_from_thread`, `marked_from_thread` (new, after `PT_TAAJ_OBJECTS`); `VERSION` 6 to 7; `local_dynamic_base` and `start_image_from_thread` (new, before `TlsPart`); in `link`, the `local_dynamic` read before `write_at` and the `Kind::TlsModule` arm, and the objects' table loop (`enumerate`, `mark_from_thread`); `Process`'s two new methods, `Held`'s `from_thread` and `find_thread_local`, `Images`' two methods; `late_thread_local` (new, before `link_late`), `link_late`'s doc line, its thread-local branch (one call) and its `Kind::TlsModule` arm, its objects' table loop; and the tests. A trial merge (`git merge-tree` with `origin/j29-paged-2`): link.rs merges by itself; the Makefile conflicts on `LIBC_SO_LIBRARIES`/`LIBC_SO_LATE` (both add a library: keep both, `latetlsuse` and `big`); TheKernel merges by itself.
- **libc** (`signal.c`'s `kill`, a new `killpg`; `signal.h`): not termios.c, not spawn.rs (MaK-WSL's k45-2). `kill(-1)` is left as it was for that reason.
- **k216-shared-7's** `build-std-so.sh` (the shim's lines) and `std-shims.c` (removed, as its journal planned); `std-test.sh` and the std tests' Makefile lines get rustlate beside drusthello.
- **K261's row is not changed here**: `k261-tls-1` (unmerged) rewrites it; this entry says what this branch adds.

## Tests

**Host:**

- `rustc --edition 2021 --test user/src/bin/imaged/link.rs` (LLVM 23 on PATH): 27 passed, 2 ignored (the timings); with `TAAJ_C_DIR=build/c` the boot test's files too. New: `a_late_library_reaches_earlier_images_thread_locals_on_x86_64` and `_on_aarch64` (late1.so naming the program's, two start libraries' and its own thread-locals - general dynamic and initial-exec on x86_64, descriptors and initial-exec on AArch64 - each checked against where libc's layout puts the owner's variable, found by its initial value in the start template; late2.so naming late1.so's through the library's own scope and through the global one; the two in one image; the refusal for an unmarked image), and `local_dynamic_thread_locals_start_at_their_part_on_x86_64`.
- `tools/killpg-host-test.sh` (in `make libc-test`): kill and killpg cut out of signal.c, under UBSan - 14 checks, all passed.

**Hand mutants** (each alone, then put back; `cmp` with the saved file after):

| # | mutant | caught by |
|---|---|---|
| M1 | the mark's flag not set | 3 tests |
| M2 | a start part's raw block offset instead of its place from the thread pointer | 2 |
| M3 | the symbol's offset in its part dropped | 2 |
| M4 | the library's own scope (RTLD_LOCAL) not searched | 3 |
| M5 | a late image's table not marked | 3 |
| M6 | a late part marked 8 bytes off | 2 |
| M7 | the start table's marks shifted one object | 2 |
| M8 | the start image left out of the global scope | 3 |
| M9 | a local thread-local symbol's value dropped | **survived**: lld never emits a relocation against a local TLS symbol (it uses symbol 0 and the addend); the line is shlib-9's, kept |
| M10 | a new library's part taken for the referring library's | 2 |
| M11, M12 | local dynamic's base not written (start image; late) | the local dynamic test |
| M13 | local dynamic taken despite a DTPOFF64 beside it | the local dynamic test |
| K1 | killpg's EINVAL at 0 too | "group 0 is the caller" |
| K2 | kill's group not negated | 5 checks |
| K3 | kill's INT_MIN guard removed | UBSan: "negation of -2147483648" |
| K4 | killpg passing group, not -group | survived, then caught once the stand-in had a child 1 (Bugs 3) |
| K5 | kill taking -1 as a group | as K4 |

**Boots** (TheJat-WSL, x86_64 with KVM, one at a time in this worktree):

- `make boot64-test`: passed (clib "library: 729 checks, all passed": killpg's own group, a child's group stopped and continued by killpg and kill -child).
- `make imaged64-test`: passed - "[imaged] linked liblatetlsuse.so for a running process, against its 3 images, with []", "dlopentest: liblatetlsuse.so reaches the program's and liblatetls.so's thread-locals in 3 threads".
- `make std64-test`: **failed** first (Bugs 1), passed after the fix - "[rustlate] 22 checks, all passed", libstd-8d0f9bd78974f667.so built without the shim. imaged's lines: rustlate linked with libc.so and libunwind.so ahead of time (2 738 096 bytes, 1 786 relocations, 6.9 ms); liblatea.so for the running process "with [libstd-8d0f9bd78974f667.so]" (1 417 512 bytes, 2 399 relocations, 167 into its other images, 4.3 ms); liblateb.so "against its 2 images, with []" (31 relocations, 26 into its other images, 0.7-1.3 ms).
- `make imaged64-test` again after the local dynamic fix, `imaged-restart64-test`, `cxx64-test` ("dcxxlib's 73 checks passed, as cxxlib's"), `quickboot64-test`: passed.
- AArch64 (emulated): `make aarch64-imaged-test` - passed (liblatetlsuse.so through TLS descriptors and initial-exec: "reaches the program's and liblatetls.so's thread-locals in 3 threads"); `make aarch64-std-test` - passed, "[rustlate] 22 checks, all passed" with libstd-9945b2656c8e6cbc.so.

## The goals

Rust programs on TheTaaJ will build with proc-macros as they do elsewhere - serde's derives above all - without a second, weaker way to load code: macros will be loaded through the same imaged as every library, and late libraries now see every earlier library's thread-locals, soundly and with nothing allocated at run time. What stands between this and `cargo build` with serde_derive is a rebuild of rustc (disk) and the user's choice of how a just-built, unsigned macro may enter rustc.

## Testing note

tested on TheJat-WSL, 2026-12-25 (x86_64 with KVM), one boot at a time in this worktree (AArch64 emulated):

- Host: `rustc --edition 2021 --test user/src/bin/imaged/link.rs` (LLVM 23 on PATH) - 27 passed, 2 ignored; `TAAJ_C_DIR=build/c` - the boot files' test passed; `sh tools/killpg-host-test.sh libc/c/signal.c OUT` - all passed. 18 hand mutants: 17 caught (K4 and K5 once the host test had a child 1, Bugs 3), M9 survived and explained.
- `make boot64-test` - passed.
- `make imaged64-test` - passed.
- `make std64-test` - failed first (Bugs 1), passed after the fix.
- `make imaged64-test` (after the fix), `imaged-restart64-test`, `cxx64-test`, `quickboot64-test` - passed.
- `make aarch64-imaged-test`, `aarch64-std-test` (AArch64 emulated) - passed.
