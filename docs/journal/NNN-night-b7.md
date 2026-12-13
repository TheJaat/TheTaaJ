# The night's batch 7, built (night-b7)

*Journal entry #NNN · MaK-WSL (the night's batch builder), 2026-12-11, the test night. Asked for by the coordinator. On `night-b6` (1ab7b2c6, TheKernel 067972f, TheBootloader d7f804a), which holds batches 1 to 6. This is `docs/merge-plans/order.md`'s batch 7 (branch `night-order`, 70a45efe): TheJat-WSL's ports and locks, with their merge notes from mailbox posts 34 to 36, and two of their newer branches.*

## Why

The night tests one integration branch per batch: main, then each line in order, then one full `make test64`. Building it now finds what the merge needs while there is time to fix it.

## What was done

The lines, in order. Each was merged in TheKernel first (its `kernel` commit), then in TheTaaJ, with `kernel` pointing at that step's kernel merge. Every conflict was opened once with diff3. After each step `tools/marker-check.py` and `tools/lanes-check.py`; after each IDL change `make idl` then `make idl-check` (clean each time). The batch was begun on night-b6 before its journal commit; that commit was merged in after (rows only).

1. **`python-1`** (TheKernel e860762): `libc/programs/clib.c` keeps both: night-b6's includes (`fs_attr.h` ...) and python-1's (`langinfo.h` ...); in `main`, `job_control()`, `big_reads()`, then `for_python()`. python-1's rename of clib's own `times()` to `clocks_and_dates()` is kept.
2. **`cmake-1`** (TheKernel f140048):
   - the Makefile's `TEST64_PARTS`: cmake-1's `cmake64-test` and `aarch64-cmake-test`. (The merge base, a virtual one, held conflict markers of its own there: only cmake-1's two lines were new.)
   - `clib.c`: the queries' and job control's functions, then `for_cmake`.
3. **`cargo-1`** (TheKernel c5e5018):
   - TheKernel's `kernel64/scripts/basics.c`: both checks, spawn-group-1's (40 children in a group, no handle left behind) and cargo-1's (a child's stderr into a pipe); both child kinds (`child-quick`, `child-stderr`). Bug 1 below.
   - `libc/src/spawn.rs`: J57's `EXEC` kind, then cargo-1's `process_name`.
4. **`locks-1`** (TheKernel 2e7371f): flock and fcntl locks. Bug 2 below.
   - `fileserver/src/lib.rs`: both modules (`live`, `locks`); the statuses 21-25 and 26 WouldBlock, 27 Deadlock, in each of the three lists.
   - `libc/src/descriptors.rs`: EAGAIN and EDEADLK for the two; EIO keeps `OldProtocol`.
   - `user/src/files.rs`: both `use` lists; night-b6's exchange is split in two (`send_request`, `receive_answer`), so locks-1's saturating deadline goes into `exchange_for`'s call of `receive_answer`.
   - `user/src/bin/common/serve.rs`: the scrub's and trim's fields and requests, and the locks' (`Locks`, the waiters); both functions.
   - `clib.c`: both sets of includes.
5. **`locks-2`**:
   - `fileserver/src/disk.rs`: night-b6's query, index and space functions, then locks-2's `identity`.
   - `serve.rs`: locks-2's `answer_waiters`, with the scrub's and trim's steps before it. Bug 3 below.
6. **`waitpid-events-2`** (queued after `k45-kernel-2`, batch 2; TheKernel 794c893): no conflicts.
7. **`lldb-1`** (queued after `debug-server-2`, batch 2; TheKernel 1922ec5): `libc/src/lib.rs` keeps J57's `__taaj_signal_inherit`, then lldb-1's `_start` in assembly and `__taaj_c_start`. Bug 4 below.

**TheJat-WSL's newer branches, where they went:** `waitpid-events-2` (libc's half of K45, like `waitpid-events-1` in batch 2) and `lldb-1` (a debugger port, on batch 2's `debug-server-2`) are here. `lldb` 21.1.8 is on this machine, so `lldb64-test` and `aarch64-lldb-test` run (their post 36's question). **`cmake-2` is left out:** their post 37 says it meets a lost wake-up in the kernel (a child's end, SIGCHLD and its pipe's close together) that hangs `cmake64-test` about one run in three. In `test64` that would fail the whole batch about as often. It waits for that kernel fix (Track A/D), or for the coordinator's word to queue it on its own.

**The file protocol after this batch:** statuses to 27 Deadlock; version-2 requests 99-108, with 105 FLOCK and 106 LOCK.

**The startup handles** (night-b1's fix): audited. No line here reads a startup handle by number or lists the handles held. lldb-1's `_start` passes the startup word to `__taaj_c_start`, which gives it to `taaj::set_startup` as before, so `startup_handle(n)` still skips the group. basics.c's handle count (spawn-group-1's) reads `/proc/self/status`, unchanged.

## Bugs

1. **Two `actions` in one function of `basics.c`.**
   - Evidence: kept both, spawn-group-1's check and cargo-1's each declare `posix_spawn_file_actions_t actions;` in `main`'s scope: C refuses a second declaration.
   - Cause: each branch added its check at the end of the same function.
   - Fix: cargo-1's check in a block of its own, with a comment.
   - Proof: `clang -fsyntax-only` with TheTaaJ's x86-64 flags (`-Wall -Wextra -Werror`): clean.
2. **FLOCK and LOCK were declared as version 1's requests.**
   - Evidence: `idl/files.idl` and `abi.lock` from locks-1 have `Flock 105` and `Lock 106` with `name: text8`, in `protocol files 1`; the merged file is `protocol files 2`, every request `text16`.
   - Cause: locks-1 was written on a main without version 2 (names255-2, batch 4), though it already took 105 and 106 after version 2's numbers. Its code sends them as `fileserver::protocol::Request`, which is version 2's encoding once merged.
   - Fix: both requests in version 2, `name: text16`, between Resize 104 and WriteWhole 107; `abi.lock`'s lines as `files 2 ... name:text16`; the Answer's comment names 26 and 27. `make idl` made the generated files and `docs/protocols/files.md`.
   - Proof: `make idl-check` clean; `fileserver`'s host tests (locks.rs's among them) pass.
3. **Two port keys were the same: `WATCH` and `WAITER` both `4 << 32`.**
   - Evidence: in the merged `serve.rs`, watch-sweep-1 (batch 5) binds each watch's channel under `WATCH | key`, and locks-2 binds each waiting lock's answer channel under `WAITER | token`, both `4 << 32`. `serve_one` matches `WAITER` first (rustc warns of the unreachable arm), so a watch's channel waking the service would be taken for a waiting lock's: a closed watch would never go at its close (watch-sweep-1's point), and a lock waiter with that number could be ended.
   - Cause: both branches took the next free key on their own bases.
   - Fix: `WAITER` is `5 << 32`, with a comment.
   - Proof: `cargo check` of `fs` and `user`; not booted (locks-2's and watchcheck's tests are in the night's).
4. **No `_start` on RISC-V.**
   - Evidence: lldb-1 replaces `fn _start` with `_start` in assembly for x86-64 and AArch64 only, and renames the Rust function `__taaj_c_start`. libc is also built for RISC-V (`cprogs-riscv64`: `ctls`, which the RISC-V kernel embeds), where nothing would define `_start`.
   - Cause: lldb-1 was written on a base without RISC-V's user programs (boot-arch-join, batch 2).
   - Fix: a RISC-V `_start` in the same form: s0 and ra zero (the psABI's end of the frame chain), sp aligned to 16, `call __taaj_c_start`, then `unimp`.
   - Proof: libc checked for RISC-V; the instructions assembled alone with clang 18 for rv64gc. Not linked here: `riscv64-test` builds `ctls` tonight.

## Risks

- **`locks-1`'s requests moved to version 2** by this merge (bug 2): a judgement from their numbers and their journal ("version 2's 65-104 among them"), not from a branch of theirs. TheJat-WSL should check it.
- **`cmake-2` is not in this batch** (above).
- **Nothing here is booted.** The night's `make test64` is the test.

## Testing note

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 493 pass. `abi`: 74 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V, with only `play.rs`'s known warning (`Format`).
- **`libc`:** checked for x86-64, AArch64 and RISC-V.
- **C:** `clib.c` and `basics.c` pass `clang -fsyntax-only` with TheTaaJ's x86-64 flags (`-Wall -Wextra -Werror`). RISC-V's `_start` assembled alone with clang 18.
- **Host tests:** `protocols` 41, `fileserver` 154 (locks.rs's among them).
- **The rest:** `make idl-check`, `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`; `tools/ready-check.py --full` under the test lock.
- **The night's boot tests** (order.md): `python64-test`, `aarch64-python-test`, `cargo64-test`, `cmake64-test`, `aarch64-cmake-test`, `tcc64-test`, `aarch64-tcc-test`, `basics64-test`, `boot64-test`, `aarch64-test`; `lldb64-test` and `aarch64-lldb-test` (lldb-1); `libc64-test` (waitpid-events-2); `riscv64-test` (bug 4's `_start`).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b6`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). K263's row in era-25.md, changed on both sides, was merged by its words; this batch's own disks (64 MiB, made by its tests) are not the test disk.

## The first full test (2026-12-12, 23:14): what was the batch's own

1. **`lldb64-test` and `aarch64-lldb-test`: "bt did not show libc's start under main".**
   - Evidence: lldb's `bt` has `main`, `c::begin`, `__taaj_c_start`, `_start` on x86-64, and `main`, `c::begin` on AArch64. Nothing past `_start`.
   - Cause: the check wanted `__taaj_c_start` as frame 2 and `_start` as frame 3. night-b2 gave libc's start a function of its own (`c::begin`, for its small frame), after lldb-1 was written.
   - Fix: `lldb-test.sh` takes either as frame 2, and `_start` as frame 3 or 4; the stack must still end at `_start`, with no frame after it.
   - Proof: the new checks on both machines' saved output of that night pass; with a frame at 0xc put after `_start` they fail, as they should. Not yet booted again.
2. **`cmake64`: "mv: cannot stat cmake-4.2.3.tar.gz.part".**
   - Evidence: `cmake64` and `cmake-aarch64` both said "downloading" in the same second.
   - Cause: `make -j` runs `build-cmake.sh` for both CPUs at once, and they share the download, the source tree, the host's ninja and the configuration.
   - Fix: the shared steps under a lock (`flock`) beside the tarball. `build-python.sh` and `build-git.sh` share only their download, the same way: locked too.
3. **`cmake-aarch64`: "Cannot find appropriate Ninja processor on this system".**
   - Evidence: `cmake_bootstrap.log` has "Try: /usr/bin/make".
   - Cause: `make test64` passes `MAKE=/usr/bin/make` in the environment, and CMake's bootstrap takes `MAKE` over the ninja it finds on PATH. Built alone by hand, without `MAKE` there, it worked.
   - Fix: `build-cmake.sh` gives the bootstrap `MAKE` as its own ninja.
   - Proof: the bootstrap alone, with `MAKE=/usr/bin/make`: the same error (exit 8); with the ninja: exit 0 and a `build.ninja`.

The others that failed in that try (`aarch64-libmake-test`, `aarch64-mnt-test`, `screen64-test`, `aarch64-ninja-test`, `kill64-test`, `basics64-test`) are selftest panics and unanswered services, most with "CPU 0 had no tick" beside them; the PC was short of memory (another program on it held 12 GB). Their retry says whether any is the batch's.
