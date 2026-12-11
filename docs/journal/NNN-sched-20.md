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
  - **A run request** (a program asked for by the shell or another program) goes in the group the request carries (`startup::GROUP` in its `flags`; see the last part below), checked by the kernel; without one, in a new group of its own under "sessions".
- **The shell** (`user/src/bin/shell.rs`):
  - `run_commands` makes a job group for the outermost line: `sched_group_create(None)`, beside the shell, inside its session's group.
  - Each program of the line is started with a copy of that group (`startup::GROUP` in the request's `flags`).
  - The shell lets go of its own handle when the line has been started; its programs hold the group as long as they run, background jobs included.
  - A subshell's or a function's commands are the same job.
- **`taaj::start`** (`user/src/start.rs`, how a Rust program asks init for a program) sends a new group made beside the asker. So a program started through init still shares its starter's share: a service's helper shares the service's, and a job's program the job's.
- **The request's group moved from `kind` to `flags`** (2026-12-11, the coordinator's word, Track B's proposal in `docs/merge-plans/terminal-shell.md` on `terminal-shell-merge-plan`). See Bugs, 2. In TheKernel's `abi`:
  - `init::Run.flags` is a `u16`, sent little-endian: the header is three bytes, `kind` then `flags`.
  - A group is `startup::GROUP` (1 << 10) in `flags`, as the program it starts gets it. `has_group()` reads it there. `init::GROUP` (the `kind` bit 0x08) is gone, and `what()` and `decode` no longer take it off `kind`.
  - Run's layout is written on the struct.
  - Its host tests take the three-byte header. A new one, `a_group_and_every_request_bit_decode_together`: every set of `kind`'s request bits, with and without a group, for both kinds, decodes to what was sent. A group never touches `kind`'s 0x04 or 0x08.
- In TheTaaJ:
  - `init` lets `GROUP` through its check of `flags`. It takes it off the flags it passes on and sets it again only with the group it hands over, so there is never a bit without its handle.
  - `taaj::start` and the shell set `startup::GROUP` in `flags`. libc's `posix_spawn` builds its flags as a `u16`.
  - The `init` protocol is version 2 (`idl/init.idl`: `flags: u16`). `idl/abi.lock` keeps version 1's layout, and `make idl` wrote it out again. `protocols`' test of init's requests has a case with GROUP.

## Bugs

- **Found here, fixed on `sched-18`** (its bug 2): GROUP's handle, placed by its bit's index, would have moved every service's plain grants one place along. It is now the last handle.
- **2. A clash of request bits, found by Track B's merge plan** (`terminal-shell.md`, "The init request's flag bits").
  - **Evidence:** `sched-18` made `abi::init::GROUP` the `kind` bit 0x08. Track D's `debug-init-stopped` made `STOPPED` (start it stopped, K262) the same bit, and claimed it first (`j57-5`'s comment, mailbox 158).
  - **Effect:** merged as they were, every program the shell starts in a job group would have started stopped, waiting for a debugger. A debugger's start would have been taken as a group with a handle that is not one.
  - **Cause:** both branches took the next free bit of `kind` on the same day, unmerged. After `EXEC` (0x04, J57) and `STOPPED`, `kind` has no bit left.
  - **Fix:** the group moved to `flags`, where it is the startup flag it stands for (above). `STOPPED` keeps 0x08.
  - **Proof:** `abi`'s new host test (every combination decodes, `kind`'s 0x04 and 0x08 untouched). With `j57-5` and `debug-init-stopped` merged in a throwaway tree, the same test with `EXEC` and `STOPPED` in its list passed (`docs/merge-plans/sched.md`).
- **3. usbstorage took its group for the disk's channel, and ended with code 3 (found by the night test of 2026-12-11, batch `night-b1`).**
  - **Evidence:** `usb64-test` failed twice, the same way (the first try and `make test64-again`). The log (`build/usb-64.pc`, lines 262-300) shows usbstorage finding port 3's stick, then port 4's ("another stick, not the disk"), then `[process] "usbstorage" exited with code 3`. init started it again five times, then gave up. `boot64-test` and every other part passed.
  - **Cause:**
    - Since this branch, init hands every service a group of its own, as the last startup handle (`abi::startup::GROUP`).
    - usbstorage finds its optional handles by number: `taaj::startup_handle(2)` and `(3)` are the disk's two channels, given only when a stick is the system's disk.
    - In this test the system's disk is not a stick, so usbstorage had no disk channels, and handle 2 was the group.
    - Once usb's Welcome came, usbstorage waited on that "channel". The kernel refused a wait on a group (WrongType), and usbstorage's main loop ends with 3 on any wait error but PeerClosed.
    - The bug was in this branch's contract, not in usbstorage. `startup::GROUP` says the group is the last handle so that grants keep their places. But `taaj::startup_handle` still counted it among the numbered handles, so any program probing for an optional trailing handle could take the group for it. `hold.rs` and `crash_record` probe the same way.
  - **Fix:** `taaj::set_startup` keeps the group out of the numbered handles. When the argument has `GROUP`, the last handle is the group, and `startup_handle` stops before it. The new `taaj::startup_group()` gives the group to a program that wants it. One place, for every Rust program and libc's C programs (libc calls `set_startup` too).
  - **Proof:** `usb64-test` on `night-b1` with the fix, under the test64 lock (below), and the night's retest of the whole `night-b1`.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | A group per job, one call; nothing per switch beyond sched-17's one load per level |
| Safe | Services and sessions each get one share against the other; no job takes more than one; nothing a program does moves it out of its group |
| Microkernel | The kernel only counts; who is grouped with whom is init's and the shell's, here |
| Portable | User code, both CPUs |

## Not done

- **libc's `posix_spawn`** (`libc/src/spawn.rs`, the libc lane) does not send a group yet. Its flags are now a `u16`, so sending one is `flags |= GROUP as u16` with the handle after the descriptors'. A C program's children go in a new group under "sessions", not in their starter's. They were at the top before groups, so nothing is worse than before. The five lines `taaj::start` has are asked for in the mailbox (159).
- **`fuzz.rs`'s run requests** do the same as libc's; it is a test program, and they are left as they are.
- **A measure on TheTaaJ:** a job of 3 busy programs against 1 busy program, about 1 : 1, and services against a busy session. A `threadcheck` mode for it comes with the night's run.

## Testing note

Host, in the day:
- `cargo check --release` of `user` (`init`, `shell`, every program) for x86_64, and of `init` and `shell` for AArch64: clean.
- `protocols` (`cargo test`, which decodes init's requests): 41 passed. `kernel/abi`: 63 passed.
- The group moved to `flags` (2026-12-11): `kernel/abi` 64 passed (the new combination test among them); `protocols` 41 passed (the GROUP case among them); `make idl-check` passed; `cargo check --release` of `user` (x86_64 and AArch64) and of `libc`: clean.

**Boot tests for the night:**
- `boot64-test`, `boot64-uefi-test`, `aarch64-boot-test`: every service and the shell now start with a group handle as their last. Any service that counts its startup handles would show here.
- `thread64-test`: its `share (K100)` line. `threadcheck share 3 &` and `threadcheck share 1` are now two jobs, each in a group of its own, so it must still come out 1 : 1.
- `kill64-test` (services stopped and started again: each new start makes a new group, and the old one goes with its process), `screen64-test` and `gui64-test` (terminals as sessions), `pipe64-test` and `make64-test` (a pipeline's programs in one job group; make's compilers through libc, in groups under "sessions" until mailbox 159 is done).
- The whole `make test64`, as for any change to init. Since the group moved to `flags`, every program started through init uses the three-byte header: `boot64-test` and `pipe64-test` fail at once if any writer was missed. `thread64-test`'s `share (K100)` line shows that a job's group still arrives.
