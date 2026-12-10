# init's services and sessions groups, the shell's job groups (sched-20, K100)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-11. On `sched-18`: merge after it.*

## Why

sched-18 made groups of processes, and the means to hand one over. This step puts them to use, as decided on 2026-12-10 (the coordinator's yes to MaK-WSL's proposal, for the user to confirm):
- init puts each service in a group of its own, under one "services" group;
- init puts each session in a group of its own, under one "sessions" group;
- the shell makes a group for each job.

So a busy build in a terminal does not starve the services, a busy service does not starve the person typing, and a job of five busy programs gets what one program would.

init is MaK-WSL's (TheJat-WSL, mailbox 25). The shell's job start is in `user/src/bin/shell.rs`, Track B's lane: the coordinator told Track B of the few lines added here.

## What was done

- **init** (`user/src/bin/init.rs`):
  - `make_groups` first thing in `main`: two top groups, SERVICES_GROUP and SESSIONS_GROUP. init is at the top (keeper, which the kernel starts, starts it), so they are top-level groups beside init.
  - `start` (every service init starts) makes the service a group of its own, under "sessions" for `shell` and `term` (SESSIONS) and under "services" for the rest. The group is handed over as the last handle (`startup::GROUP`), if a grant slot is left.
  - **A run request** (a program asked for by the shell or another program) goes in the group the request carries (`abi::init::GROUP`), checked by the kernel; without one, in a new group of its own under "sessions".
- **The shell** (`user/src/bin/shell.rs`):
  - `run_commands` makes a job group for the outermost line: `sched_group_create(None)`, beside the shell, inside its session's group.
  - Each program of the line is started with a copy of that group (`abi::init::GROUP`).
  - The shell lets go of its own handle when the line has been started; its programs hold the group as long as they run, background jobs included.
  - A subshell's or a function's commands are the same job.
- **`taaj::start`** (`user/src/start.rs`, how a Rust program asks init for a program) sends a new group made beside the asker. So a program started through init still shares its starter's share: a service's helper shares the service's, and a job's program the job's.

## Bugs

- **Found here, fixed on `sched-18`** (its bug 2): GROUP's handle, placed by its bit's index, would have moved every service's plain grants one place along. It is now the last handle.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | A group per job, one call; nothing per switch beyond sched-17's one load per level |
| Safe | Services and sessions each get one share against the other; no job takes more than one; nothing a program does moves it out of its group |
| Microkernel | The kernel only counts; who is grouped with whom is init's and the shell's, here |
| Portable | User code, both CPUs |

## Not done

- **libc's `posix_spawn`** (`libc/src/spawn.rs`, the libc lane) does not send a group yet. A C program's children go in a new group under "sessions", not in their starter's. They were at the top before groups, so nothing is worse than before. The five lines `taaj::start` has are asked for in the mailbox (159).
- **`fuzz.rs`'s run requests** do the same as libc's; it is a test program, and they are left as they are.
- **A measure on TheTaaJ:** a job of 3 busy programs against 1 busy program, about 1 : 1, and services against a busy session. A `threadcheck` mode for it comes with the night's run.

## Testing note

Host, in the day:
- `cargo check --release` of `user` (`init`, `shell`, every program) for x86_64, and of `init` and `shell` for AArch64: clean.
- `protocols` (`cargo test`, which decodes init's requests): 41 passed. `kernel/abi`: 63 passed.

**Boot tests for the night:**
- `boot64-test`, `boot64-uefi-test`, `aarch64-boot-test`: every service and the shell now start with a group handle as their last. Any service that counts its startup handles would show here.
- `thread64-test`: its `share (K100)` line. `threadcheck share 3 &` and `threadcheck share 1` are now two jobs, each in a group of its own, so it must still come out 1 : 1.
- `kill64-test` (services stopped and started again: each new start makes a new group, and the old one goes with its process), `screen64-test` and `gui64-test` (terminals as sessions), `pipe64-test` and `make64-test` (a pipeline's programs in one job group; make's compilers through libc, in groups under "sessions" until mailbox 159 is done).
- The whole `make test64`, as for any change to init.
