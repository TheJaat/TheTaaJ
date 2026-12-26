# K100's libc part was already built: the row brought up to date (k100-spawn-1)

*Journal entry #NNN · k100-spawn-1, written on MaK-WSL, 2026-12-24. The `libc` lane, for K100 (fairness between groups of processes). No code: the item's row and its lanes line only.*

## Why

K100's row in `docs/items/era-17.md` ended with "libc's `posix_spawn` asked (mailbox 159)". This branch was started to build that: `posix_spawn` putting the new program in a group of processes.

The search before starting (`git log --all --grep=K100`, then `-S` on the code) found it already built and merged:
- **`spawn-group-1`, entry 384** (TheJat-WSL, 2026-12-11; merged in night-b3): `ask_init` in `libc/src/spawn.rs` makes a group beside its caller (`taaj::sched_group_create(None)`), sends its handle after the descriptors' and before the reply's, and sets `abi::startup::GROUP` in the request's `flags`. So a C program's children stay in its share, as `taaj::start`'s and the shell's jobs do. If no group can be made, none is sent and the child goes among the sessions. `basics64-test` checks 40 such spawns and that no handle is left behind.
- **`j57-7`, entry 1166:** an exec (`ask_init` with `exec`) sends no group, so the exec'd program keeps its place, not a new group among the sessions.

The row was not changed when entry 384 merged, so it still said "asked". Building it again would have made a second, conflicting copy of the same five lines.

## What it is

- **`docs/items/era-17.md`, K100's row:** libc's `posix_spawn` is now said to be built (entry 384), with the exec rule (entry 1166). What is left is named, each from the entry that left it:
  - **A group's own weight** (entry 365, "Not done"). Every group gets one share at every level. Linux's `cpu.weight` lets a group have more or less. It is the kernel's: it would multiply into `scale` as nice does.
  - **A measure on TheTaaJ of a job of 3 busy programs against 1 busy program**, about 1 : 1 (entry 367, "Not done"). `thread64-test`'s `share (K100)` line measures 3 busy threads against 1 in two jobs, not 3 programs.
  - **A process's group, readable** (entry 384, "Not done"), for example a `Group:` line in `/proc/PID/status`. Without it, a test can only check that a spawn with a group was accepted, not which group the child is in.
- **`docs/lanes.md`, K100's line:** the same, in one line.
- The row does not say **Done**: lanes-check takes that for the whole item, and the three above are left. Whether they belong to K100 or become items of their own is for the user to decide.

## Design decisions

| Decision | Why |
|---|---|
| No `posix_spawnattr_setgroup_np` (a TheTaaJ extension to choose the child's group) | No C call makes or holds a group handle, so a program would have nothing to pass to it. No row or mail asks for one. The default (a group beside the starter) is what K100 wants for every C program. |
| `POSIX_SPAWN_SETSID` left as it is (accepted, the child in the starter's share) | Making SETSID mean "a new group among the sessions" would let any program leave its share by asking for a new session, which undoes K100's fairness. That is a policy choice for the user, not a libc detail. |

## Bugs

- None in code; no code changed.
- **The row was stale:** it said libc's part was asked when it had been merged as entry 384 (2026-12-11), and changed again by entry 1166.
  - Evidence: `git log --oneline --grep=K100 origin/main` lists 13e203bdb (spawn-group-1). `libc/src/spawn.rs` at origin/main 84c2bdd66 has the group code in `ask_init`.
  - Cause: the merge of entry 384 updated neither K100's row nor its lanes line.
  - Fix: both updated here.
  - Proof: `tools/lanes-check.py` (below).

## Tests

No code changed, so nothing was built or booted. Checked:
- `python3 tools/journal-check.py`: passed.
- `python3 tools/lanes-check.py`: passed.

## Testing note

- None for this entry: it changes two documents. The checks for libc's groups are entry 384's: `make basics64-test` (the group and handle checks in `children_checks`), `make pipe64-test`, `make tcc64-test`.
