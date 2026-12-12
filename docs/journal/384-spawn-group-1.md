# posix_spawn sends a group of processes (spawn-group-1, K100)

*Journal entry #384 · spawn-group-1, written on TheJat-WSL, 2026-12-11. MaK-WSL's ask (mailbox 159) and the coordinator's 26; stacked on `sched-20` in both repositories, in the `libc` lane. Merge after `sched-20`.*

## Why

sched-18 and sched-20 put processes into groups that share one fair share. A run request to init may carry a group (`abi::init::GROUP`); without one, init puts the program in a new group of its own under "sessions". `taaj::start` already sends a group made beside its caller, but libc's `posix_spawn` did not. So every program a C program started left its starter's share:
- a service's helpers left the service's share;
- `make`'s compilers left the job's share;
- a shell script's commands left the script's share.

That was no worse than before groups, when everything was at the top. But it undid what sched-20 is for.

## What it is

- **`libc/src/spawn.rs`, `ask_init`:**
  - It makes a group beside the caller (`taaj::sched_group_create(None)`), in the caller's own group.
  - It pushes the group's handle after the descriptors' handle and before the reply's. init takes it as the last handle it passes on (mailbox 159's correction to 156).
  - It adds `abi::init::GROUP` to the kind, in both of the request's forms (with an environment and without).
  - If no group can be made, it sends no handle and no bit. The child then goes where it went before this branch.
- **The handle is not leaked:**
  - Once sent, the group's handle belongs to init and then to the child, because a send moves its handles.
  - If the request is not sent, or fails before sending (E2BIG, no channel), `close_given` closes the group's handle along with the rest.
  - libc keeps no copy, so there is nothing to close after a send.
- **`kernel/kernel64/scripts/basics.c`:** new checks in `children_checks`. See below.

## Design decisions

| Decision | Why |
|---|---|
| The group made beside the caller (`None`), not inside the caller's group | It is the same as `taaj::start` and the shell's job groups (sched-20): a child gets a group of its own, and that group sits in the starter's group, so the child shares the starter's share without taking a share equal to it. |
| A failure to make a group is not an error | The spawn still works. The child goes among the sessions, as it did before this branch. Making the spawn fail would make a scheduling extra into a reason for `posix_spawn` to fail. |
| The handle pushed into `given` before any early return | Every error path already closes `given`, so the group needs no cleanup code of its own. |
| No host test | `ask_init` makes kernel calls (`sched_group_create`, `channel_create`, `send`) and has no host seam. The request's encoding with `GROUP` is already tested in `abi` (sched-18). The behaviour is checked on TheTaaJ. |

## Bugs

- None found in the change itself.
- My first check program declared a variable named `said` twice in `children_checks`, which clang caught. I renamed the new one.

### Merge note (night-b3, MaK-WSL/sched Track B): the group moved to `flags`

- **Evidence:** this branch was written on `sched-20`'s first form, where a run request's group was `kind`'s `abi::init::GROUP` (0x08). `sched-20`'s fix (384215b61, in night-b1) gave 0x08 to the debugger's STOPPED and moved the group to the request's two-byte `flags`, as `abi::startup::GROUP` (bit 10). `abi::init::GROUP` no longer exists. The order's batch 3 note predicted this.
- **Fix, in the merge commit:** `libc/src/spawn.rs`'s `ask_init` pushes the group's handle as before (after the descriptors', before the reply's), and sets `flags |= abi::startup::GROUP as u16` instead of adding a bit to `kind`. Both of the request's forms (with an environment and without) lose `| with_group`. The handles' order is what init expects (R3: image, passed, group, ticket, reply).
- **Proof:** `cargo check` of libc on night-b3 is clean. The boot tests named below (`basics64-test`, `pipe64-test`, `tcc64-test`) are the night's.
- The text above that says "`abi::init::GROUP` in the kind" describes this branch as written; with the merge it is `flags`' `abi::startup::GROUP`.

## How I checked it

On TheTaaJ, `basics` (`make basics64-test`) adds three checks in `children_checks`:
- **posix_spawn with a group:** 40 children are started (`posix_spawnp`, with `environ`) and ended. Each start must succeed. init passes the request's last handle on as the group (`startup::GROUP`), and the kernel refuses the spawn (WrongType) if that handle is not a group. So 40 successes mean that each group went in the right place and was accepted.
- **No handle left behind:** `/proc/self/status`'s `Handles:` (the kernel's count of this process's handles) is read before and after the 40 spawns, and must be equal. A leaked group handle per spawn would show as 40 more. The program reads the count once beforehand as a warm-up, so anything libc keeps from its first /proc read is not counted.
- **The other form:** a spawn with an empty environment, which sends the kind without `ENVIRONMENT`. The child must write its byte.

**Which group the child is in:** neither the kernel (sched-18) nor /proc shows a process's group anywhere a program can read, so the check cannot read it back. What is checked is that the request with the `GROUP` bit and the group's handle was accepted (the kernel refuses a spawn whose group handle is not a group), and that the handle went with it. That the kernel puts the child in the group it was given is sched-18's own test.

Boot tests, all passed:
- `make basics64-test`: "basics: 36 checks, all passed" (33 before, plus the three above).
- `make pipe64-test`: 119 checks of pipes, file actions, system, sh, popen and the environment. Every one of sh's and make's commands is a posix_spawn, so each now runs with a group.
- `make tcc64-test`: all 88 files byte for byte as on the host. tcc and the build scripts start their programs through posix_spawn too.

## Not done

- **Reading a process's group:** there is no way to show it. A `Group:` line in /proc/PID/status (an id for the group, and its parent's) would let a test read the group back. That is the kernel's and the /proc service's, so it is MaK-WSL's to decide.
- **`posix_spawnattr_setpgroup` and friends** do not choose the scheduling group. POSIX process groups are a separate thing from these groups.

## Testing note

- `make basics64-test`: the group and handle checks are in `children_checks`. If the handle count differs, look for an early return in `ask_init` that does not close `given`.
- `make pipe64-test` and `make tcc64-test`: many spawns each, with and without descriptors.
