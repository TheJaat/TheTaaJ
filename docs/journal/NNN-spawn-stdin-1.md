# A file opened to read and write as a new program's standard input (spawn-stdin-1)

*MaK-WSL, 2026-12-20. On `mak-1222`. A bug TheJat-WSL's Python work found (k264-1); the start path - libc's `posix_spawn` (libc/src/spawn.rs) - is MaK-WSL's. K264's row (docs/items/era-25.md) is TheJat-WSL's and is not edited here.*

## Why

TheJat-WSL's k264-1 journal (`docs/journal/NNN-k264-1.md` on `origin/k264-1`, line 69), among what CPython's test suite found and k264-1 did not fix:

> **A child given a file as its standard input fails to start: EIO** (12 in test_subprocess: `stdin=DEVNULL`, `stdin=` a file object or descriptor, the standard descriptors remapped). `os.posix_spawn` with a dup2 of a file (not a pipe) onto 0 comes back EIO, which libc's spawn says when init refuses the start. Not looked into further (init's start, proc/spawn: MaK-WSL's part); tools that run `subprocess.run(..., stdin=subprocess.DEVNULL)` meet it.

## What changed

- **libc/src/spawn.rs, `standard_for`**: a file as descriptor 0, 1 or 2 becomes a stream - and which way is now the same rule an Open action already had: O_RDONLY reads, O_RDWR reads as standard input and writes as the others, O_WRONLY writes. Before, only O_RDONLY read, so an O_RDWR file as 0 was opened as an *output* stream and handed to init as standard input.
- **`wrong_way(fd, reads)`** (new): a stream the wrong way round for its place - one only written as standard input (a pipe's write end, a file opened O_WRONLY), one only read as standard output (a file opened O_RDONLY, this program's own input dup2'd onto 1) - is no longer handed down at all: the child starts without it (its input at end of file, its output nowhere), where Unix's child would start with it and fail its reads or writes there (EBADF). For a file, no stream is opened for it. Before, the start was refused: EIO.
- **This program's own input as 2 (2<&0)**: a handle to read, it now goes as descriptor 2 in the descriptors channel (Entry::Read), as a pipe's read end at 2 already did, not as the new program's standard error, which init gives SEND rights only.
- **libc/programs/clib.c, `spawn_standard_files`** (new, 29 checks, run in every boot that runs clib - boot64-test, the AArch64 test, tcc's skips them with the rest of what needs programs started): the child is clib itself (`clib stdio-child`: reads its standard input to the end, writes `in[N]:` and what it read to standard output and `e` to standard error).

## Bugs

- **posix_spawn with a file opened O_RDWR as standard input failed with EIO** (k264-1, above). Evidence: clib's new checks before the fix (boot64-test, KVM): `posix_spawn of stdio-child: error 5` and 7 of the 29 failed - every one with an O_RDWR file or /dev/null at 0 (in /tmp and on the disk; read part way; Python's swap of 0 and 1), and the wrong-way case; every O_RDONLY case passed (the first boot, `library: 634 checks, all passed`, had only O_RDONLY cases). init logs nothing for a refused start. Cause: libc/src/spawn.rs:912 (on `mak-1222` before this branch), `let reads = flags & O_ACCMODE == O_RDONLY;` - an O_RDWR file as 0 became `stream_out()`, duplicated with SEND (spawn.rs's `copy`), and passed as abi::startup::STDIN; init (user/src/bin/init.rs:4004, TheJat-WSL's, unchanged) asks the kernel for RECEIVE | DELEGABLE on standard input, and the kernel's spawn refuses a right the handle has not (`AccessDenied`, kernel/kernel64/src/ipc.rs:977-978); init answers `error: AccessDenied`, which `ask_init` (spawn.rs:1694) turns into EIO. Python opens /dev/null O_RDWR for `stdin=DEVNULL` (`_get_devnull`), and `tempfile.TemporaryFile` is "w+b": O_RDWR - every case k264-1 lists. Fix: O_RDWR reads as 0, as the Open action's rule (spawn.rs, `standard_for`). Proof: the same checks after the fix: `library: 640 checks, all passed`.
- **A standard descriptor the wrong way round failed the whole start** (found while looking at the above, same cause): a pipe's write end dup2'd onto 0, an O_RDONLY file onto 1, or 0 onto 2 gave the handle with the wrong rights to init's place for it: EIO. Fix: `wrong_way` - not handed (0, 1), or handed as a descriptor of the descriptors channel (2). Proof: clib's "a write end as standard input, a read-only file as standard output: started" - failed before (error 5), passes after.

## Tests

clib's `spawn_standard_files` (libc/programs/clib.c), 29 checks:
1. A file dup2'd onto 0, standard output a pipe: /tmp's and the disk's, each opened O_RDONLY and O_RDWR (Python's TemporaryFile), with O_CLOEXEC as Python opens it: posix_spawn 0, the child reads the 12 bytes.
2. An O_RDWR file read 5 bytes in: the child reads the other 7.
3. /dev/null dup2'd onto 0, O_RDONLY and O_RDWR (stdin=DEVNULL): the child reads end of file.
4. /dev/null by `posix_spawn_file_actions_addopen(0, "/dev/null", O_RDWR)`: end of file (already worked).
5. Standard input a file, standard output and error two files: written.
6. 0 and 1 swapped by the actions through 9 (test_swap_fds), the files O_RDWR: the child reads the one and writes the other.
7. The wrong way round: a pipe's write end as 0, an O_RDONLY file as 1: started, its standard error says `e`.
8. A pipe as standard input, as before.

The child's standard error is /dev/null unless a case gives it one (its `e` kept off the boot's screen).

Before the fix: 7 failed (list above). After: all 29 pass. Not checked by a test: 0 dup2'd onto 2 (the third change above).

## What is still missing

- **The wrong-way descriptors are left out, not given**: Unix's child has them, and its read of a write-only 0 says EBADF; here it reads end of file, and its writes to a read-only 1 go nowhere. The startup handles carry one direction each; a handle that does neither would need a new startup flag (init's and the kernel's, TheJat-WSL's and MaK-WSL's both).
- **Rust's std `Command` with `Stdio::from(File)`** of a file opened read and write goes through this same posix_spawn, so it is fixed with it; std64-test was not run (std is not changed). `Stdio::null()` opens /dev/null O_RDONLY for stdin and was not affected.
- The rest of k264-1's list (EISDIR for a directory opened O_RDONLY, fork, 32 descriptors) is untouched.

## The goals

POSIX's posix_spawn as programs ported from Unix use it - Python's subprocess first - without asking anything new of init or the kernel: the fix is in libc's own choice of which way a stream goes, and init's rights on the standard handles stay as they are (an input only received, an output only sent).

## Testing note

All on `mak-1222` (d6dec55d2), TheKernel 5273f33, TheBootloader c7e373c; MaK-WSL, KVM.

- `make cprogs64`: no warnings. libc `cargo check --release`, x86-64 and `aarch64-unknown-none`: no warnings. `make libc-test`: passed.
- **Before the fix** (the checks in, spawn.rs as on `mak-1222`): `make boot64-test` failed - `library: 7 of 640 checks failed`, each with `clib: posix_spawn of stdio-child: error 5 (the file service or the disk failed)`: the O_RDWR file of /tmp, the O_RDWR file on the disk, the file read part way (O_RDWR), /dev/null O_RDWR, both swap checks, the wrong-way case. An earlier run with only the O_RDONLY cases (and no O_RDWR ones) passed: `library: 634 checks, all passed`.
- **After**: `make boot64-test` (with `smp64-test`: 20, 2 and 1 CPUs): passed, `library: 640 checks, all passed` (and 6 skipped, 646 in all); the children's `e` nowhere on the screen.
- `make aarch64-test`: all passed. `make aarch64-keys-test` (the AArch64 typed session, which runs clib): passed, `library: 646 checks, all passed` (AArch64's long double is 113 bits: nothing skipped).
- `cd user && cargo check --release --bins`, x86-64 and `aarch64-unknown-none`: no warnings (the user crate is not changed).
- Not run: `std64-test` (Rust's std is not changed; its `Command` goes through this posix_spawn), `tcc-test` (clib there cannot start programs and skips the 29 with the rest).
