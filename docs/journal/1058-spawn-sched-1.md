# A started program's policy before its first instruction (spawn-sched-1)

*Journal entry #1058 · MaK-WSL/sched, 2026-12-18. On `threads-sched-1` (fc022674e, TheKernel dc35ab2), whose sched.rs helpers it uses.*

## Why

posix_spawn's attributes refused the two scheduling flags: `check_attributes` (libc/src/spawn.rs) answered ENOSYS for POSIX_SPAWN_SETSCHEDPARAM (0x10) and POSIX_SPAWN_SETSCHEDULER (0x20), and `posix_spawnattr_setschedpolicy`/`-getschedpolicy`/`-setschedparam`/`-getschedparam` did not exist - so a program built for POSIX that starts a helper with a policy (a real-time audio or control program's worker, a test harness that starts its children at SCHED_OTHER on purpose) failed to link, or failed at the start. K253 (sched-8, k253-rr-1) gave TheTaaJ the policies and threads-sched-1 the pthread attributes; this is the third place POSIX lets a program choose one.

## What changed

TheKernel (MaK-WSL's abi::sched, and one line of ipc.rs):
- `abi::sched::SCHED_OTHER`, `SCHED_FIFO`, `SCHED_RR` (sched.h's numbers), and the policy rules moved here from libc's sched.rs, unchanged, so that host tests cover the code the calls run: `for_policy(policy, posix, current)` (sched.rs's `wanted`: SCHED_OTHER takes 0 only and keeps a nice, SCHED_FIFO/RR 1..99 through `realtime`), `policy_of(priority)` (the real-time class reads back as SCHED_RR).
- `spawned(scheduler, param, policy, posix, caller)`: the priority a new program must be given. SETSCHEDULER: the attributes' policy and priority. SETSCHEDPARAM alone: the attributes' priority in the caller's policy (POSIX: "the scheduling policy of the calling process"). A new process starts at DEFAULT (the kernel's `Process`: `sched_priority: DEFAULT`), so Ok(None) when the answer is DEFAULT - nothing to give, and the start is exactly as without the flags. InvalidArgument for a pair that is no use.
- `within_ceiling(priority, ceiling)`: the kernel's SCHED_SET rule (`priority >= ceiling`), now the one written in ipc.rs's `sched_set` too, and asked by libc before it starts anything.

libc's sched.rs (MaK-WSL's):
- `wanted` and `policy_of` call abi's; the SCHED_* constants are abi's. `SchedParam.sched_priority` is `pub(crate)` (spawn.rs reads it).
- `give_to(target, id, level)`: SCHED_SET with sched.rs's error mapping (EPERM for AccessDenied, else EAGAIN) - `give` (threads-sched-1's, for a new thread) now goes through it, and `give_child` (a child process, by its handle) is the other user. No second copy of the call.
- `spawn_level(scheduler, param, policy, priority)`: asks the kernel only when a flag is set - this process's priority (for SETSCHEDPARAM alone), then `spawned`, then this process's ceiling (`SCHED_GET` of CEILING): EINVAL or EPERM before anything is read or started.

libc's spawn.rs (MaK-WSL's):
- `posix_spawnattr_t` keeps its 32 bytes: the two reserved ints are now `policy` and `priority`, so a zeroed or `posix_spawnattr_init`ed one is SCHED_OTHER, 0.
- `posix_spawnattr_setschedpolicy` (SCHED_OTHER, SCHED_FIFO, SCHED_RR - sched.rs's `policy_known`, the same as pthread_attr_setschedpolicy; EINVAL otherwise) and `-getschedpolicy`; `-setschedparam` (any number: whether it suits the policy is posix_spawn's EINVAL, as pthread_create's is for the pthread attribute, and as glibc's) and `-getschedparam`.
- `posix_spawnattr_setflags` and `check_attributes` take 0x10 and 0x20 (one `KNOWN_FLAGS` for both, where each had its own list).
- `spawn` works out the level first (`scheduling`); `run` and `start` carry it (`system`, `popen`, the shell's jobs and exec pass None); `ask_init` adds abi::init::STOPPED to the request when there is one; `give_scheduling` gives it and lets the child go; `end_unstarted` ends a refused child.

Headers: `spawn.h` - includes sched.h (POSIX: spawn.h defines sched_param as sched.h does), the two flags with a note on what they do here, the attribute's new field names, the four declarations; the stale "Attributes cannot be set: ENOSYS" line replaced.

clib.c (additions only): the scheduling attributes' checks (below).

### Before the first instruction: init's STOPPED

POSIX means the child to run with the policy from its start. TheTaaJ starts a program through init (abi::init::Run), and the request has no priority field - but it already has `abi::init::STOPPED` (K262, made for TheJat-WSL's debugserver): the kernel stops the new program's first thread before its first instruction (`debug::stop_at_entry`, `debug::entry`), and init sends the process handle back with DEBUG to the asker's reply channel - libc always gives one (REPLY). So, with no change to init or to the protocol:

1. libc asks init with STOPPED;
2. it makes a copy of the returned handle without DEBUG (DUPLICATE | TRANSFER | KILL - the handle libc keeps for waitpid);
3. SCHED_SET of PROCESS on the child: the process's priority and every thread's (its one thread, waiting at its entry);
4. it closes the handle with DEBUG: the last handle with DEBUG to a process started stopped and not yet claimed by a debugger lets it go (`debug::closed` -> `detach`), and its first instruction runs at the new priority. Not `op::CONTINUE`: that leaves the process attached, so a breakpoint instruction in the program would stop it for a debugger that never comes.

No window: nothing of the program runs at the default priority. The cost is paid only by starts that ask for a priority other than the default - one duplicate, one SCHED_SET, one close; an ordinary posix_spawn (no flags, or SCHED_OTHER 0, which is what a new program has anyway) asks the kernel nothing more than before.

Refused at step 3 (EPERM - possible only if whoever started this program lowered its ceiling between `spawn_level`'s check and the set) or at step 2 (no room for the copy, EAGAIN): `end_unstarted` kills the child, lets it go (a killed process waiting at its entry ends there, `debug::entry`'s "killed while it waited"), waits until it has ended and closes its handle - posix_spawn returns the error, no child is reported, nothing of it ran and nothing is left running. Usually EPERM never gets that far: `spawn_level` reads the ceiling first and refuses before anything is read or started.

A start-request field (a priority in abi::init::Run, set by init before its spawn) would save the duplicate and the close, but needs init and the protocol (TheJat-WSL's) and gains little over this: not proposed for now.

## Bugs

None found in the existing code. Things to know:
- The handle libc keeps for a child started with a priority has no DEBUG; every other child's has (init passes on the kernel's DUPLICATE | TRANSFER | KILL | DEBUG). Nothing in libc uses DEBUG on a child.
- Each such start writes two lines more to the log: init's "started NAME for a program, from a file, stopped at its entry", and the kernel's "[debug] PID NAME detached: 1 stopped threads let go; ..." (0 if the child had not yet reached its entry; then it never stops). Both are true; only programs that ask for a priority see them.
- Without either flag a new program starts at DEFAULT, whatever its starter runs at - POSIX says it inherits the starter's policy and priority. As before this branch; written in spawn.h. Inheriting would cost every posix_spawn a SCHED_GET (and a stopped start whenever the starter is not at DEFAULT): left for its own item (below).
- A child given a real-time priority keeps the ceiling every program started by init has (DEFAULT): it runs at that priority, but cannot give it to itself again once it lowered it, nor give it to a child. On Linux an unprivileged program cannot have a real-time child at all; only a starter with a raised ceiling can make one here, and that starter can raise the child's ceiling too (SCHED_SET of CEILING on its handle) when it means to.

An independent review found no correctness bug; one small gap fixed after it: `end_unstarted` ignored the wait's error, so a signal handler interrupting it let posix_spawn return while the killed child was still ending (nothing leaked - it ends by itself - but "waited until it ended" was not true). It now waits again on Interrupted. Two notes from the review, left: each detach writes the kernel's debug line and resets its system-wide hit counter (a debugger attached elsewhere then under-reports in its own detach line - the log only); and no test yet reaches the stopped start (see below).

## Tests

- TheKernel's abi host tests: 94 passed (91 before), three new:
  - `policies_give_their_priorities`: SCHED_OTHER 0 keeps a nice and brings real time back to DEFAULT; SCHED_OTHER 1, SCHED_FIFO 0, SCHED_RR 100 and policy 3 refused; FIFO 1 and RR 99 the class's ends; `policy_of`.
  - `posix_spawn_scheduling_attributes`: neither flag nothing whatever the attributes hold; SETSCHEDULER RR 50 and FIFO 1 given, SCHED_OTHER 0 nothing (from a real-time caller too), SCHED_OTHER 5, policy 9 and RR 0 EINVAL; SETSCHEDPARAM alone uses the caller's policy, not the attributes': 0 from a SCHED_OTHER caller is nothing, 50 EINVAL; from a real-time caller 50 is given and 0 is EINVAL.
  - `the_ceiling_rule`.
  - Proven by two mutations, each undone: SETSCHEDPARAM taking the attributes' policy (`if scheduler || true`) fails `posix_spawn_scheduling_attributes`; `priority > ceiling` fails `the_ceiling_rule`.
- TheKernel's kernel64 host tests (`cargo test --lib`, x86_64 Linux): 661 passed, 3 ignored. `cargo check --release` for x86_64 and aarch64-unknown-none-softfloat: no warnings.
- libc: `cargo check --release` for x86_64 (hardfloat target) and aarch64-unknown-none: no warnings; clippy's two safety lints (unsafe-check's) for both: clean.
- `clang -fsyntax-only -Wall -Wextra` of clib.c against libc's headers, for x86_64 and AArch64: clean.
- clib's new checks (they run in the boots, not here - development only):
  - attributes: SCHED_OTHER, 0 at first; SCHED_RR and 50 kept; policy 9 EINVAL, SCHED_RR kept; setflags takes both flags;
  - with the right to start programs: SETSCHEDULER SCHED_RR 50 from an ordinary program EPERM (its ceiling is the default); SCHED_OTHER 5 EINVAL; SETSCHEDPARAM 50 alone from a SCHED_OTHER program EINVAL; SCHED_OTHER 0 starts `sh -c true`, which ends with 0.
  - No clib check can reach the stopped start itself: an ordinary program can give no priority but the default, and that one needs no stop. It needs a starter with a raised ceiling (a service init trusts) - for a later boot test.
- `python3 -I tools/ready-check.py`: ready (every Cargo.lock in step).

## What is still missing

- The stopped start, the set and the let-go have not run on a machine: no boot in this branch (development only). The first boot of `boot64-test` runs the clib checks above; a check with a real-time starter would show the child's priority (`sched_getscheduler` on its pid) before and after its first instruction.
- Inheriting the starter's policy and priority when neither flag is set (POSIX's default; TheTaaJ starts every program at DEFAULT).
- SCHED_FIFO is still the real-time class, read back as SCHED_RR (k253-rr-1's note).
- TheJat-WSL's review (mail 305): two nits, both taken in `spawn-sched-2` (1103-spawn-sched-2.md) - `posix_spawnattr_getschedpolicy` EINVAL for a null pointer, and SETSCHEDPARAM alone from a niced SCHED_OTHER caller keeps its nice, as Linux.

## The goals

POSIX's spawn scheduling attributes do what POSIX says - the child runs its first instruction with the policy asked, EINVAL and EPERM come back from posix_spawn with nothing started - built from what TheTaaJ already has (init's STOPPED, the debugger's let-go, SCHED_SET on a child's handle), with no change to init or its protocol and no cost to an ordinary posix_spawn; and the policy rules in one place (abi::sched), host-tested, for sched.rs, pthread attributes and posix_spawn alike.

## Testing note

The boots that run clib: `boot64-test` (clib64) and `aarch64-test` (aarch64-clib) - EXPECT_C's "library: N checks, all passed", a failed check names itself. `kernel64-test` runs abi's host tests (`cd kernel/abi && cargo test`). `schedbench64-test` uses the real-time calls through sched.rs (`wanted`, now abi's `for_policy`), so it shows them unchanged.
