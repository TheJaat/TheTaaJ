# CPUs offline and back for programs: CPU_STATE (90) behind the power right, and `cpus` (sched-26, K256)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-11. On `sched-25` (switched off and on again), on `sched-24`, on Track C's `k79-a64-its-1`. TheKernel: branch `sched-26`. Call 90 claimed in the mailbox (169). The coordinator's conditions are below. Merge after `sched-25`.*

## Why

`sched-24` and `sched-25` take a CPU offline (switched off where the firmware can) and bring it back, but only the kernel's boot self-test could ask. This entry is the call for programs, and a tool. The coordinator asked for a call guarded by the power right, and the user's rule for it: nothing ordinary gets it.

The search first (every branch of both repositories):
- **`rights::POWER`** is on Track C's `idle-states-1` (TheKernel e5357ce; TheTaaJ 83a4f60ba and 025d83b58), not on `main`. That branch's TheTaaJ side is 74 commits ahead of `main`: Track C's whole power stack (`power-events-1`, `battery-2`, `suspend-3`, ...).
- No call 90 on any branch. Mailbox 165 said "the next free call is 90".
- No `cpus` program.

## The coordinator's conditions, and where each is kept

1. **The right is a capability that only init, or whoever holds the power handle, can grant.** No ordinary program, nor the default shell, gets it.
   - `rights::POWER` is not in `rights::ALL`, so a handle made "with every right" has not got it, and `duplicate` cannot add a right its handle lacks.
   - Host-tested: `cap::tests::the_power_right_is_not_in_all_and_no_copy_adds_it`.
   - On this branch alone, **nobody** holds it: the kernel gives init's system handle `ALL`, as on `main`.
   - With `idle-states-1` merged, init's own handle carries it, and init passes it on only as `system.power`, which only `power.service` is granted (TheJat-WSL's yes, mailbox 99).
   - `cpus.manifest` says `uses system` only.
2. **`cpus` without the right lists, and says plainly why it refuses on and off:** `cpus: CPU 1 not taken offline: that needs the power right (the system handle init gives only as system.power, to the power service), and this program was not given it`.
3. **The call refuses, all host-tested** (`hotplug::tests::a_programs_request_is_checked_before_anything_is_tried`):
   - CPU 0;
   - the last CPU online;
   - a CPU part way through a change, either way;
   - a number out of range (past the CPUs there are, past `MAX_CPUS`, `u64::MAX`).

   It also refuses a CPU already where it was asked to go. A CPU some thread may run on alone is the scheduler's refusal (`sched-24`, host-tested there).
4. **The number:** 90, claimed in the mailbox with this push.
5. **`idle-states-1`: stacked or a gate that merges cleanly?** **A gate that merges cleanly.** Stacking would tie this branch to Track C's 74 commits. The gate is defined word for word as `idle-states-1` has it:
   - `rights::POWER = 1 << 8`, `rights::KNOWN`, both comments;
   - `duplicate`'s `KNOWN` check.

   Two pieces are deliberately left out:
   - `main.rs`'s init handle with `POWER`. Without `idle-states-1`'s init, which hands out copies without it, every holder of `system` would get POWER.
   - `require_system_power`. It is written apart as `require_system_with_power`, because `idle-states-1` puts its function next to code `main` does not have, and the same function at two places would be two definitions.

   **Tried:** this branch's kernel merged with `origin/idle-states-1`: no conflict; `POWER` and `KNOWN` once each; `cargo check` clean for both CPUs. Whichever merges second may fold `require_system_with_power` into `require_system_power`.

## What was done

- **`abi`:**
  - `call::CPU_STATE = 90`, `(system, op, cpu)`;
  - `abi::cpu_state`: `GET`, `OFF`, `ON`, and the states `ONLINE`, `LEAVING`, `POWERING_OFF`, `OFF_STATE`, `IDLING`, `COMING` (as `hotplug::State`'s numbers);
  - `rights::POWER` and `KNOWN`, as above.
- **`kernel64::hotplug`:** `Refused` (`NoSuchCpu`, `KeepsTime`, `LastOnline`, `MidChange(state)`, `Already`), `check_offline(cpu, count, online)` and `check_online(cpu, count)`, both host-tested.
- **`ipc::cpu_state`:**
  - `GET` on any system handle: a CPU's state, or InvalidArgument past the last (so `cpus` counts them).
  - `OFF` and `ON` need the system handle with POWER (AccessDenied without it). The request is checked first, with nothing changed if it is refused.
  - A refusal is logged with the caller's process: `[smp] CPU 0: refused for 12 (KeepsTime)`.
  - Errors: InvalidArgument for no such CPU, CPU 0, the last online, or pinned; Changed for mid-change or already there.
  - `OFF` answers the state the CPU went to (switched off, or idling). Both wait until the CPU is there.
  - `CPU_STATE` is among the calls that may allocate: taking a CPU offline gathers its queue into a list.
- **`threads`:** `cpu_state`, `check_offline`, `check_online` over the hotplug states and the scheduler's online set.
- **`taaj::cpu_state`**, and **`cpus`** (`user/src/bin/cpus.rs`, on the disk: `DISK_PROGRAMS += cpus`, `user/manifests/cpus.manifest`):
  - `cpus` lists every CPU and its state;
  - `cpus off N` and `cpus on N` try `system.power` if given, else `system`, and say the kernel's answer in words.

## Bugs

1. **A name already taken.** My first gate was called `require_power`, and `ipc.rs` already has a `require_power`: the check for the **power handle** (`Object::Power`, PSCI's SYSTEM_OFF on AArch64), a different object from the system handle with the power right. The compiler refused (E0428). It is renamed `require_system_with_power`, and the doc comment says which it is.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | A call, rare; the checks are a few atomic loads |
| Safe | Off and on only with a right no ordinary handle has and no copy can add; every request checked whole before anything changes; the kernel logs each refusal and who asked |
| Microkernel | The kernel offers the mechanism behind a capability; which CPUs to take offline is for a service (power) to decide |
| Portable | The same call on both; the answer says whether the CPU was switched off (AArch64) or idles (the PC) |

## Not done

- **A program that holds the right.** Until `idle-states-1` is merged nothing does, so no user-space `OFF`/`ON` can succeed on this branch. The kernel's self-test exercises the path behind the call. After the merge, the power service holds `system.power`. A policy there (fewer CPUs on battery, say) is Track C's to want and design.
- **A shell command that is granted the right:** never, per the condition.
- The items `sched-25` left (the PC's CPUs switched off, GICR_WAKER).

## Testing note

Host, in the day:
- `cargo test --lib` (kernel64):
  - `hotplug::tests::a_programs_request_is_checked_before_anything_is_tried`;
  - `cap::tests::the_power_right_is_not_in_all_and_no_copy_adds_it`;
  - and `sched-24`'s and `sched-25`'s tests again.
- `make kernel64-test`: passed, 1585 tests (the kernel library 349). Both kernels build with no warnings. Clippy (kernel, both CPUs; `cpus`): nothing new on the lines changed.
- `cpus` built for x86-64 and AArch64.
- The trial merge with `origin/idle-states-1`'s kernel: clean, and it checks for both CPUs.

**Boot tests for the night** (to type at the shell of any boot with several CPUs, e.g. `boot64-test`'s, or by hand):
- `cpus`: `N CPUs, N online` and a line per CPU.
- `cpus off 1`: the power-right refusal above, and nothing changed (`cpus` again: all online).
- `cpus off 0`, `cpus on 1`, `cpus off 99`: the same refusal (the right is checked first). These refusals reach the checks behind it only from a program with `system.power`, which is the power service after `idle-states-1`.
- The test disks: `cpus` is a new file on them; `tools/disk-room.sh` will say if any is short of room.
