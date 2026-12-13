# rustc's fixed cost per run on TheTaaJ (rustc-startup-1)

*Journal entry #784 · rustc-startup-1, written on TheJat-WSL, 2026-12-12. From cargo-2's and rustc-aarch64-1's Not done; stacked on rustc-aarch64-1, in the `ci` lane. Repos: TheTaaJ (libc, the files client, clib) and TheKernel (rustc-test.sh). Committed early: the session's usage ran out, so a few measurements are listed in Not done.*

## Why

cargo-2 found several seconds per rustc run on TheTaaJ that incremental compilation could not save. In its hello build, `expand_crate` took about 1.5 s, and about 4.5 s more were outside rustc's own timing. On the host the same rustc compiles an empty crate in 18 ms. On TheTaaJ, under KVM, an empty `#![no_std]` crate took 1.10 to 1.17 s.

## What I measured

All on x86_64 under KVM, two CPUs, with the shell's `time`. The time-passes runs went through `sh -c 'RUSTC_BOOTSTRAP=1 rustc -Ztime-passes ...'`, started `with programs`.

| | Host | TheTaaJ, before | TheTaaJ, after |
|---|---|---|---|
| `rustc --version` | 0.00 s | 0.22-0.30 s | 0.23-0.32 s |
| empty `#![no_std]` crate, wall | 0.018 s | 1.10-1.17 s | 0.35-0.38 s |
| its `-Ztime-passes` total | 0.011 s | 0.94 s | 0.13 s |
| of which `expand_crate` | 0.001 s | 0.88 s | 0.08 s |

- **`expand_crate` was nearly all of it.** For an empty crate that step is mostly loading `core`'s metadata. `libcore-*.rmeta` is 68 MB, and rustc maps it whole: `memmap2`'s `map_copy_read_only`, a private read-only mapping.
- **mmap.c could not map it the fast way.** The file service shares copies (MAP, J79) of at most 4 MiB (`MAP_MAX`). Above that, mmap.c filled its own copy with `pread`, and libc's pread is one READ exchange per message of about 4 KiB: about 17,000 round trips for core's metadata.
- **`rustc --version`** is starting the program itself: posix_spawn reads the 178 MB file with READ_INTO, at about 900 MB/s (spawn-1). A copy stripped of its symbols (137 MB) took 0.20-0.26 s, and its empty crate 0.31-0.33 s: about 0.04 s, near the noise. Not done.
- **No kernel cost stood out.** `profile` was not useful here: it lost most samples (1,173,243 lost in one run) and showed the CPUs mostly in `wait_any_until_ns` and idle. Nothing showed rustc waiting on a timer or a missing file. The rustc ELF is a static `EXEC` with no relocations, so relocation and lazy binding play no part.

## What it is

- **`taaj::files::File::read_into(memory)`** (`user/src/files.rs`): READ_INTO on an open file's own channel. The service writes the file's bytes into the object at the same offsets, 4 MiB (`READ_INTO_MAX`) an exchange, until the file or the object ends.
- **`__taaj_file_read_into(fd, object, got)`** (`libc/src/descriptors.rs`): the same, for a descriptor, called from C.
- **mmap.c's private mapping of a file** (`map_private`), when the file service gives no shared copy:
  - From offset 0, READ_INTO fills the new object first. pread then goes on from wherever READ_INTO stopped. At the file's end that is one exchange that finds nothing. Short of it (the service answered less), pread reads the rest.
  - At any other offset, or if READ_INTO fails, pread does it all as before. If READ_INTO failed part way, whatever pread did not reach is zeroed, so nothing of a file that shrank meanwhile is left.
  - Past the end of the file there are zeros, to the page's end and in whole pages after it, as before. The object is new, and only the file's bytes are written into it.
- **LLVM's read-only mappings** are private too (`mapped_file_region::readonly`: MAP_PRIVATE), so lld's inputs, such as std's rlibs, take the same way.
- **`rustc-test.sh`** compiles an empty crate after taajfs and says its wall time ("an empty crate in N s"). The time is informational: the test fails only past `EMPTY_MAX` seconds, 10 on x86_64 and 120 on AArch64.
- **clib** (`big_mappings`, run by boot64-test):
  - a 1 MiB + 1 page + 100 byte file on the disk, mapped 4 MiB + 2 pages (over MAP's limit, so the new path): the file's bytes, then zeros to its page's end and in whole pages past it;
  - the file truncated to 1 MiB under the first mapping and mapped again: its 1 MiB, then zeros, and the first mapping unchanged;
  - a writable private mapping: the page written is its own.
- **`libc/src/descriptors.rs`'s `handler_ran`** (from locks-2): `make unsafe-check` failed on its closure's unsafe block, which had no SAFETY comment of its own. The comment is now directly above it.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where to fix it | libc's mmap: fill the program's own copy with READ_INTO | A larger `MAP_MAX` or MAP budget in the file service: the service reads a MAP whole before it answers anyone (init stops a service silent for 4 s), and 68 MB would take its 32 MiB budget twice over |
| Which mappings | Private ones from offset 0 | Any offset: READ_INTO writes each byte at its own file offset, so the object would have to begin at the file's start |
| After READ_INTO | pread on from where it stopped | Trusting READ_INTO's count: a service that answers less than a piece would leave zeros where the file has bytes |
| Stripping rustc for the disk | Measured, not done: about 0.04 s | |

## Bugs

1. **clib's first big-mapping check failed** ("a 4 MiB file to map").
   - **Cause:** /tmp's files are 1 MiB at most (`fileserver::ram::FILE_MAX`), and the boot test disk has about 1,000 blocks free.
   - **Fix:** the file is 1 MiB on the disk. The mapping is what must be over 4 MiB.
   - **Proof:** boot64-test passed.
   - The multi-piece READ_INTO (68 MB) is rustc64-test's, whose rlib is byte for byte the host's.
2. **`make unsafe-check` failed** on `handler_ran` (from locks-2, already in my base). Fixed here (What it is).

## How I checked it

Tested on this branch's base, origin/rustc-aarch64-1. origin/main was not merged: it conflicted only in files from the queued ancestors (Makefile, tools/build-rustc.sh, libc's spawn.rs, clib.c, idl/abi.lock, era-25.md; TheKernel's basics.c, from cargo-1), so the merge was aborted, as asked. So hardfloat-1's effect on these numbers is not known.

| Test | Result |
|---|---|
| rustc64-test | passed: taajfs in **1.52 s** (2.51 s before, rustc-aarch64-1), the host's rlib byte for byte; an empty crate in 0.40 s |
| cargo64-test | passed: incremental **6.41 s**, in full **10.75 s** (9.78 s and 12.59 s in rustc-aarch64-1's fresh build) |
| aarch64-rustc-test | passed: taajfs in **15.96 s** (20.33 s and 21.48 s before), byte for byte; an empty crate in 3.78 s |
| aarch64-cargo-test | passed: incremental 37.1 s (43.54 s before), in full 154 s (112 s before) on a busy host. Run again on a quiet host, 3 times each way, same tree (2026-12-13): with the fix in full 97, 97, 98 s, incremental 29.49-29.67 s; with the old mmap.c in full 108, 108, 109 s, incremental 42.54-50.47 s. Medians: 97 s against 108 s, 29.57 s against 42.95 s - the 154 s was the host |
| boot64-test (clib's new checks) | passed |
| pages64-test, bigmem64-test, aarch64-test | passed |
| `make unsafe-check` | passed |

**cargo with `-Ztime-passes`, after the fix** (a scratch copy of cargo-test.sh, whose `[env]` sets RUSTC_BOOTSTRAP, and with `-Ztime-passes` in rustflags):

| Build of hello | rustc's total | expand_crate | codegen_crate | finish_ongoing_codegen | link | cargo's wall time |
|---|---|---|---|---|---|---|
| edited (incremental) | 6.11 s | 0.25 s | 1.24 s | 0.62 s | 2.13 s | 7.23 s |
| cold | 10.27 s | 0.24 s | 5.59 s | 1.00 s | 1.78 s | 11.39 s |

So `expand_crate` went from about 1.5 s (cargo-2) to 0.25 s, and the time outside rustc's own from about 4.5 s to about 1.1 s. cargo-2's crate had 300 functions and this one has 1000, so the remaining rows are not comparable with cargo-2's. The same probe with the old mmap.c was started and stopped unfinished (Not done).

## Not done

- **A like-for-like "before" for cargo:** the same probe on the same crate with the old mmap.c. It was running when the session's usage ran out. build/ in TheTaaJ-ninja holds that half-run's old-libc rustc and tools: rebuild (`make rustc64 llvm64 cargo64`) before anything else.
- **The rest of the floor**, about 0.2 s per run, is loading the 178 MB program. Prepared images (K212 step 3) are MaK-WSL's. Stripping rustc for the disk would save about 0.04 s.
- **link takes about 2 s** in hello's builds, and is now the largest fixed part. Not taken apart.
- **mmap of a file shared, or from an offset other than 0,** still reads with read or pread.

## Testing note

- `make rustc64-test` now says "an empty crate in N s" and fails only past `EMPTY_MAX` (10 s; 120 s for `aarch64-rustc-test`).
- A libc change reaches rustc only when it is linked again. `make rustc64` does that, and the stage 2 compiler then holds `__taaj_file_read_into` (`nm`). build-llvm.py relinks lld when libc.a is newer.
