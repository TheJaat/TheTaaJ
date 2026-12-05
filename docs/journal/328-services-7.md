# Files while the disk's driver is stopped as hung

*Journal entry #328 · K186, in a branch (`services-7`) stacked on `crypto-2b`. Written on TheJat-WSL/ci, the night of 2026-12-04, the user asleep.*

## Why

Entry 117 recorded it: init stopped `blk` as hung (2 s) during `times`, while a 301 MiB file was being written. The program's file times came out wrong ("its time is a time of day", "is newer, to the nanosecond"), and one file was missing (errno 2). It was seen on `main`, under load. `make test64` never provoked it again: its disks are `cache=unsafe`, so the driver is never that slow. The item asked for a test that stops the driver mid-write on purpose.

## What it is

- **`killcheck times SET COUNT`**: COUNT files of 8 KiB, each written and then given a time of its own, to the nanosecond (2023, a second and 3,007 ns apart). A file is **acked only once both are done**; a failure is said and tried again, as `killcheck write` does. **`killcheck check-times SET COUNT`** reads every file back, and its time.
- **`stall-test.sh`**, on both CPUs (`stall64-test`, `aarch64-stall-test`), on a disk of 32 MiB:
  1. `with files killcheck times t 400 &` runs in the background;
  2. once t20 is acked, `disk stall 3`: the driver answers nothing for 3 s, init stops it at 2 and starts another, while the file service has requests waiting on it;
  3. `with files killcheck check-times t 400`.

  The test requires files acked both before the stall and after it (the stall really in the middle), all 400 written and timed, and every one as written with its time. Then, from the host, the volume is checked healthy (`tfstool dump`) and files from before, around and after the stall are read from the medium.

## What it found

**Nothing wrong, now.** On x86_64, 234 files were acked before the stall and 154 after, with 1 try again; every file and every time was right, in the running system and on the medium. Since entry 117, J71's group commits (answers sent only after their commit is on the disk) and K146's hold (open files kept across a restart) changed exactly what K186 saw fail:
- a write that could not reach the disk is now told so, and tried again;
- what was answered is on the medium.

K186 is closed by the test that would have shown it: it runs in `make test64` on both CPUs from now on.

## Bugs

- **The first run filled the disk.** The default test disk had no room for 150 files of 8 KiB beside the programs: "the file system is full", 20 tries, given up. The stall itself came late too, with 124 of 150 already acked: typing `disk stall 3` takes longer than writing a hundred files. Now there are 400 files on a 32 MiB disk, and the test fails unless files are acked both before and after the stall.

## Seen in its night test

`aarch64-thread-test` failed on the first try and on the retry, both
times on K98's `client_pays` (MaK-WSL's sched check; entries 324 and
326): a client on 5 ms in 50 made three calls of 10 ms in less than the
150 ms it must take. Nothing of this branch touches the scheduler.
The load was partly mine: LLVM 23 was being built for TheTaaJ (J14), six
compiles at a time at the lowest priority, beside the night test - and
K98's check is the one that fails under load. From then on nothing heavy
of this session's ran beside a night test; the branch was tested again
on a quiet machine.

## How I checked it

- `make stall64-test` (x86_64): passed - 400 files, 234 acked before the stall, 154 after, 1 try again.
- `make aarch64-stall-test`, and the whole `make test64`.

## Not done

- **A stall while one file is very large** (entry 117's case was 301 MiB): `times-test` writes one, but not with the driver stopped. With the medium's check above, it would take minutes of a test64 run for little more than this test shows.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `with files killcheck times t 50 &`, then at once `disk stall 3` | `disk: the driver will answer nothing for 3 s`, `[init] blk has not answered for 2 s - stopping it`, then `killcheck: wrote 50 of 50 files of 8192 bytes, each with its time, N tries again` |
| `with files killcheck check-times t 50` | `killcheck: 50 files of t, all as written, each with its time` |

Automated: `make stall64-test aarch64-stall-test`.
