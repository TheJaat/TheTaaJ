# posix_spawn's scheduling attributes: two review nits (spawn-sched-2)

*Journal entry #1103 · MaK-WSL/sched, 2026-12-19. On `spawn-sched-1` (b3a3688b7, TheKernel 2c77cd4): its two nits from TheJat-WSL's review (mail 305), both accepted.*

## Why

TheJat-WSL's review of spawn-sched-1 (mail 305) found no bugs and two nits:

(a) "`posix_spawnattr_getschedpolicy` doesn't check a null `policy` pointer, while `posix_spawnattr_getschedparam` checks `param`" - the two getters should behave alike.

(b) "POSIX_SPAWN_SETSCHEDPARAM alone (without SETSCHEDULER) from a niced SCHED_OTHER caller gives the child the default priority, not the caller's nice." On Linux the child keeps it: glibc's posix_spawn with SETSCHEDPARAM alone calls `sched_setparam(0, &param)` in the child, which for SCHED_OTHER takes `sched_priority` 0 only (EINVAL otherwise) and does not touch the nice the child inherited from its parent across the fork. TheTaaJ gave such a child DEFAULT (0), because `abi::sched::spawned` worked out the priority from DEFAULT, the new process's own, and not from the caller's.

## What changed

TheKernel (MaK-WSL's abi::sched):
- `spawned`: for SETSCHEDPARAM alone, `for_policy` is now asked with the caller's priority as `current` (it was DEFAULT). For a SCHED_OTHER caller with posix 0, `for_policy` "keeps a nice": the child is given the caller's nice (Ok(None) still when that is DEFAULT - nothing to give, the ordinary start). A non-zero priority from a SCHED_OTHER caller stays EINVAL (`for_policy`'s "SCHED_OTHER takes 0 only", Linux's `sched_setparam` rule). A real-time caller's priority is not a nice: `for_policy` ignores `current` for SCHED_FIFO/RR, so that case is unchanged. SETSCHEDULER is unchanged too (still from DEFAULT; below). The doc comment says why.
- The ceiling needs nothing new: a nice is at or below DEFAULT's importance (0..19 against the ceiling DEFAULT for an ordinary program), so `within_ceiling` passes it; a caller niced above its ceiling cannot exist.

libc (MaK-WSL's spawn.rs, sched.rs):
- `posix_spawnattr_getschedpolicy` returns EINVAL for a null `policy`, as `-getschedparam` does for `param`.
- `scheduling` (spawn.rs) and `spawn_level` (sched.rs): comments only. `spawn_level` already read the caller's priority for SETSCHEDPARAM alone (to find its policy) and passes it to `spawned` - no new kernel call.

clib.c (additions only): the checks below.

No change to init, threads.rs or any file of TheJat-WSL's.

## Bugs

(b) was a behaviour gap rather than a crash: a niced program using SETSCHEDPARAM {0} (what a portable program passes for SCHED_OTHER) got a child more important than itself - not above anything it could not ask for itself (DEFAULT is within every program's ceiling), but not what Linux does. Evidence: `spawned(false, true, SCHED_OTHER, 0, 5)` was Ok(None) (the new test's first line fails with the old code - checked by putting DEFAULT back: `posix_spawn_scheduling_attributes` panics). Cause: `for_policy(policy, posix, DEFAULT)` for both flags. Fix: the caller's priority as `current` for SETSCHEDPARAM alone. Proof: the host test, and the clib check below (in the boots).

## Tests

- TheKernel's abi host tests (`cd kernel/abi && cargo test`): 94 passed. `posix_spawn_scheduling_attributes` has four more lines: SETSCHEDPARAM 0 alone from a caller at nice 5 gives Some(5); the attributes' policy (SCHED_RR) is still not looked at (Some(LOWEST) from a caller at LOWEST); SETSCHEDPARAM 1 from a niced SCHED_OTHER caller is EINVAL; SETSCHEDULER SCHED_OTHER 0 from a niced caller is still None. Mutation: `current` back to DEFAULT fails the test (93 passed, 1 failed), undone.
- `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bins`, x86_64 and `--target aarch64-unknown-none`: no warnings.
- `make cprogs64` and `make cprogs-aarch64` (LLVM 18.1.3): 0 warnings. `make libc-test`: passed.
- clib's new checks (they run in the boots, not here - no boot in this branch):
  - `posix_spawnattr_getschedpolicy(&a, NULL)` and `-getschedparam(&a, NULL)`: EINVAL;
  - with the right to start programs: `nice(5)`, then SETSCHEDPARAM alone with priority 0 starts `sh -c true`; `getpriority(PRIO_PROCESS, child)` is 5 (read on the child's handle before `waitpid` - an ended process keeps its priority), and it ends with 0; then back to nice 0. This is also the first clib check that reaches spawn-sched-1's stopped start (start stopped, SCHED_SET on the child's handle, let go): 5 is not DEFAULT, so the child is given it before its first instruction.

## What is still missing

- SETSCHEDULER with SCHED_OTHER 0 from a niced caller: Linux's child keeps the nice there too (`sched_setscheduler` to SCHED_OTHER keeps the nice it inherited); here it starts at DEFAULT. That is the same gap as a start with no flag at all (spawn-sched-1's "inheriting the starter's policy and priority"): fixing one without the other would make SETSCHEDULER SCHED_OTHER behave unlike no flag. Left for that item.
- The new checks have not run on a machine (development only).

## The goals

POSIX spawn's scheduling attributes behave as on Linux in one more case a portable program meets (a niced program passing SETSCHEDPARAM {0}), and the attribute getters alike - with the rule in abi::sched's one place, host-tested, and no change to init or its protocol.

## Testing note

The boots that run clib: `boot64-test` (clib64) and `aarch64-test` (aarch64-clib) - EXPECT_C's "library: N checks, all passed"; a failed check names itself. `kernel64-test` runs abi's host tests (`cd kernel/abi && cargo test`).
