# Groups of processes made and handed over: SCHED_GROUP_CREATE and startup's GROUP (sched-18, K100)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-11. On `sched-17`: merge after it.*

## Why

sched-17 let the scheduler's groups sit inside one another, but nothing made a group of processes. The design was decided on 2026-12-10 (sched-17's Not done; the coordinator's yes to MaK-WSL's proposal, which the user may overturn):
- a group is a capability, made inside a parent group by whoever holds the parent;
- it is handed over when a program starts;
- init and the shell decide who is grouped with whom;
- the kernel has no per-user default.

Earlier work, from searching every branch: none beyond sched-17 and entry 315. Call 87 and startup bit 10 were free on every branch and were claimed in the mailbox (156).

## What was done

- **The `SchedGroup` object** (`ipc::Object::SchedGroup`) holds a `sched::Group`.
- **Call 87, `SCHED_GROUP_CREATE(parent)`**, returns a handle with DUPLICATE and TRANSFER.
  - It makes a group inside `parent`, a SchedGroup handle.
  - With `parent` 0, the group goes beside the caller, in the group the caller is in: at the top for init, which is in no group.
  - It needs no right beyond holding the parent. A group never gets more than its parent's share, so making one only splits what its maker could already have.
- **`abi::startup::GROUP` (bit 10)** hands the child its group: the child is made in it and keeps the handle, to make groups for its own children. **The handle is the last one handed over, whatever the other flags.**
  - It is *not* one of `startup::HANDLES`. A service started with plain grants (flags 0) would otherwise have found its grants moved one place along (bug 2).
  - `spawn_from` checks that handle before anything changes: it must be a SchedGroup (WrongType otherwise).
- **`abi::init::GROUP` (0x08, a `Run` kind bit; moved on `sched-20` to `startup::GROUP` in a two-byte `flags`, since 0x08 is Track D's STOPPED)**, so a program that asks init to start one (the shell, `taaj::start`) can hand over a group. Its handle comes after the descriptors' and before the reply's. `Run::decode` and `what()` know it, and `has_group()` reads it.
- **Without GROUP, a child goes beside its starter** (`Group::sibling`), counted in the starter's group. So a service's helpers stay in the service's share, and no program leaves its group by starting another.
  - Processes started by init (at the top) stay at the top, as before. So until init uses groups, nothing changes in what runs.
- **A process's group can be set until its first thread** (`Loaded::set_sched_group`; `Process::sched_group` is now behind an `IrqLock`).
  - The two locks are taken one after the other, never nested: `create_thread` takes the group's lock inside the thread list's.
  - The function asserts that the process has no thread yet.
- **Exec keeps the group (for J57).** In `process::prepare`, before the main thread is made, the new record goes beside the old one: `loaded.set_sched_group(requester.sched_group().sibling())`. Whichever of `sched-18` and `j57-*` merges second adds this line (mailbox 156). It is not on this branch, because `prepare` is only on Track B's branches.
- `taaj::sched_group_create(parent: Option<Handle>)` in the user library.

## Bugs

- **1. A lock order that would have deadlocked** (caught while writing, never run).
  - **Evidence:** the first `set_sched_group` took the group's lock, then the thread list's to assert there was no thread yet. `create_thread` takes them the other way round: the list, then the group's inside `try_spawn_in`.
  - **Cause:** the two locks were taken nested, in the opposite order to `create_thread`.
  - **Fix:** take them one after the other.
  - **Proof:** the code, and the comment there that says why; no boot reached it.

- **2. GROUP's handle placed by index would have moved services' grants** (found writing sched-20's init part, before any boot).
  - **Evidence:** init starts most services with flags 0 and their grants as plain handles 1..n. With GROUP in `HANDLES`, `startup::index(GROUP, GROUP)` is 0, so the group would have had to come first and every grant would have moved one place.
  - **Cause:** GROUP was made a flag-ordered startup handle, like STDOUT's, but services' grants are not flag-ordered.
  - **Fix:** GROUP's handle is the last one handed over, and GROUP is out of `HANDLES`.
  - **Proof:** `a_run_with_a_group_is_still_a_program` (abi) checks that DESCRIPTORS's index is unchanged and that GROUP has none.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | One lock taken per thread made (the group's, briefly), none per switch or tick |
| Safe | A group only splits its parent's share; no program can leave its group (beside its starter by default) |
| Microkernel | A capability, made and handed over like any other; who is grouped with whom is init's and the shell's policy, not the kernel's |
| Portable | Kernel and abi only, the same on both CPUs |

## Not done

- **init and the shell using it** (the next step):
  - init: a "services" group with a group for each service, and a "sessions" group with a group for each session;
  - the shell: a group per job.

  init's `run` requests accept a fixed set of flags (`init.rs`, `Run::decode`), and GROUP will need adding there.
- **libc's `posix_spawn`/`fork` side:** a C program's children go beside it, which is what Unix's process groups would want anyway.
- **The exec line in `prepare`** (above), when the branches meet.

## Testing note

Host, in the day:
- `cargo test --lib` (kernel64, the host): 337 passed, including `a_child_handed_no_group_goes_beside_its_starter`. `cd kernel/abi && cargo test`: 63 passed (with `a_run_with_a_group_is_still_a_program`); `protocols`: 41 passed.
- `cargo check --release` of kernel64 for x86_64 and AArch64: clean. `user`: `cargo check` clean.

**Boot tests for the night:**
- `thread64-test`: its `share (K100)` line. Processes started by the shell now go beside it, in no group (it is at the top), so the 3-threads-to-1 result must not change.
- `boot64-test` and `aarch64-boot-test`: every program started at boot passes through the new group check.
- A group test, with init's step: a job of 3 busy processes in one group against 1 busy process, about 1 : 1.
