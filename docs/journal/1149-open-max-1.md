# open-max-1 (K264, J22): 256 descriptors a program

*Journal entry #1149 · TheJat-WSL, 2026-12-20. On main (cdb77dd16). libc, and one line of TheKernel's pipe-test (its own `open-max-1`, 56c36fa).*

## Why

kernel-build-1's first full boot: cargo on TheTaaJ, building the kernel's crates four at a time, could not start the next rustc: "could not execute process `rustc ...` - too many open descriptors (os error 24)". libc gave a program 32 descriptors (`OPEN_MAX`, descriptors.rs). cargo holds a pipe pair for each rustc it runs, the jobserver's pipe, and the files it reads, so four jobs were enough to reach 32. k264-1 had already listed the limit under "Found and not fixed": CPython's test_tempfile ("too many open descriptors", test_basic_many). TheTaaJ building itself (J97) needs cargo and make running many jobs at once.

## Design

- **256.** Two things set the ceiling:
  - a descriptor handed to a program it starts is numbered in a byte (`abi::descriptors`' entries, spawn.rs);
  - the kernel lets a process hold 1024 handles (`abi::HANDLES_MAX`).

  256 is the most the byte allows. A compile-time check in descriptors.rs ties the constant to both.
- **The close-on-exec bits** were one `u32`, a bit per descriptor. Now they are `[u64; 4]`.
- **One constant.** spawn.rs had its own `OPEN_MAX = 32`, sysconf said 32 and getrlimit `(32, 32)`. All now come from `descriptors::OPEN_MAX`. stdio.h's `FOPEN_MAX` (a C constant, so a number in the header) is 256 too: a stream is a descriptor, and stdio keeps no table of its own.
- **A child is still handed at most about 32 descriptors, and that is now reachable.** Its descriptors beyond 0, 1 and 2 go to it as messages on one channel, one each, filled before it starts, and a channel holds 32 messages (`CHANNEL_QUEUE_MAX`). With 32 descriptors a program could never reach that: it failed at `open` first. With 256 it can: a program holding 40 open, not close-on-exec, gets EMFILE from posix_spawn. The parent loses nothing (what was sent were copies), and no program that worked before fails now, but it is a new place for EMFILE. Left so because:
  - the tools M4 needs don't meet it: Rust's std (cargo, rustc) opens everything close-on-exec, and make and the shell hold few descriptors;
  - the format can't change compatibly. Programs on the disk are linked with older libcs, and an old child would drop entries it can't read (closing their handles) where today the parent gets an error.

  clib checks both sides (below). The way to lift it is in Not done.

## What changed

- `libc/src/descriptors.rs`: `OPEN_MAX` 256 (pub(crate)), the check, `cloexec` a bitset.
- `libc/src/spawn.rs`, `libc/src/system.rs` (sysconf `_SC_OPEN_MAX`, getrlimit `RLIMIT_NOFILE`): the one constant.
- `libc/include/stdio.h` (`FOPEN_MAX`), `libc/include/sys/resource.h` (a comment).
- `libc/programs/cfile.c`, `cstdio.c`: the limit checks take the number from sysconf, and cfile checks sysconf and getrlimit say 256. `cnet.c`: a comment. Makefile: cfile's count 49.
- TheKernel `kernel64/scripts/pipe-test.sh`: posix.sh's `ulimit -n` is to say 256 (bug 3).

## Bugs

1. **cargo could not run four jobs: 32 descriptors.** Evidence, cause and fix above. Proof: kernel-build-1's build (its entry).
2. **My own, found by an independent review: the first version of this entry called the hand-down limit "unchanged" and "rare".** It is unchanged in code but newly reachable (Design). Fix: said so, and clib's `many_handed` checks it: 40 open and not close-on-exec, posix_spawn says EMFILE and all 40 are still open; the same 40 close-on-exec, the start works. The review found nothing else (the u8 numbers up to 255, the bitset, dup2, F_DUPFD, closefrom, poll/select's FD_SETSIZE of 1024, the C side).
3. **pipe-test expected `ulimit -n` to say 32**: posix.sh (pipe-test.sh's, sh-1) prints it from the `sh` program, which asks libc's getrlimit - 256 now, so pipe64-test and aarch64-pipe-test would have failed. Not booted by me before pushing: I ran boot64 and aarch64 only. Found when MaK-WSL asked for the keyboard shell's own `limit()` to follow (mail 465; that change is in user-build-1). Fix: TheKernel's `open-max-1` (56c36fa) expects 256.

## Not done

- **More than about 32 descriptors handed to one child** (Design). A compatible way: posix_spawn sends the first 32, starts the child, and sends the rest as the child reads them. Its libc reads the channel until the parent closes its end, so an old libc works too. exec can't do that (the parent is the child by then), so it would stay at 32.

## Testing note

- Host: `make cprogs64` builds with no warning.
- **Boots** (on main cdb77dd16, TheKernel 9580f86), under the lock:
  - d678c00af: aarch64-test passed ("all passed"). boot64-test failed only on cfile's count: 49 checks with the new one, where the Makefile still looked for 48. Fixed in the next commit. The C library's other checks all passed: "crypto: 111 checks, all passed", "disk check: all 10 checks passed".
  - With the count fixed (644b3f5d6; booted with kernel-build-1's commits on top, 9802e7410): boot64-test passed, cfile's "files: 49 checks, all passed" among the library's checks. And cargo on TheTaaJ ran its four jobs: kernel-build-test passed (kernel-build-1's entry).
  - With the review's check (f2007cdf7): boot64-test passed, "library: 634 checks, all passed" (clib's three `many_handed` checks among them); aarch64-test passed ("all passed").
