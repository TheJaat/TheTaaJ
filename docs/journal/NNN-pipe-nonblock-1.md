# Non-blocking pipes (pipe-nonblock-1)

*Journal entry #NNN · pipe-nonblock-1, on branch `pipe-nonblock-1` from `sigmask-thread-1`. Written on TheJat-WSL, 2026-12-12.*

## Why

sigmask-thread-1's clib check hung on a pipe it had set O_NONBLOCK on. libc accepted the flag and ignored it: `fcntl(F_SETFL)` answered 0, `pipe2` dropped it, `F_GETFL` never said it, and every read of an empty pipe waited. libuv, CMake and any event loop rely on non-blocking pipes. They read and write until EAGAIN, then poll. On TheTaaJ such a loop would stop in its first read.

## What it is

**O_NONBLOCK lives on a pipe's end** (`libc/src/pipes.rs`): a flag in the `Reader` and in a new `Writer`, which replaces the bare `Channel` the write end was. Every descriptor `dup` made of an end shares it, as POSIX's open file description does. It is set by:
- `fcntl(F_SETFL)`, and `F_GETFL` says it;
- `pipe2(fds, O_NONBLOCK)`. `pipe2` now refuses flags it doesn't know (EINVAL), as POSIX says;
- `ioctl(FIONBIO)`, which already went through fcntl.

**With it set, nothing waits:**
- **A read** with nothing there fails with EAGAIN (`Reader::read_now`). After the last writer has gone it returns 0, the end, as before. If another thread is reading the same end, it holds the bytes and waits for the next message itself, so this read also gets EAGAIN.
- **A write** into a full pipe fails with EAGAIN if nothing fitted. Otherwise it returns how many bytes went: a **partial write** (`write_now`). A pipe holds `abi::CHANNEL_QUEUE_MAX` (32) messages of up to `DATA_MAX` bytes (16383, fpathconf's `_PC_PIPE_BUF`). A write that size or smaller is one message, all of it or none: POSIX's PIPE_BUF rule.
- **poll** says POLLOUT for a write end only while its queue has room, and otherwise waits for room (`abi::wait::WRITABLE`). Before, it said writable always, so a loop of non-blocking writes would have spun on EAGAIN. A closed reader is still POLLERR.

**No kernel change, and no request for MaK.** The kernel could already answer "would it block?" without waiting: a send never waits (a full queue is `QueueFull`), `taaj::poll` says whether a message is there, and a wait for `WRITABLE` says when a send would find room.

## Design decisions

- **The flag on the end, not on the descriptor.** POSIX keeps O_NONBLOCK on the open file description, which `dup` shares and `fork` would. The `Arc` that dups share is that description here.
- **All or none up to DATA_MAX.** A message is the unit the kernel queues, so a write of one message's bytes can't half-happen. Bigger writes go a message at a time, and stop at the first full queue.
- **A read that finds another thread reading gives EAGAIN**, not a wait for that thread's lock. That thread is waiting for the next message anyway, and gets it.
- **Blocking ends unchanged.** Without the flag, every path is the one before: `write_to_stream`, and `Reader::read`.
- **The book's `_start` section rewritten.** sigmask-thread-1 made `_start` two instructions of assembly, and the book said "TheTaaJ's `_start` is not assembly". Its three lib.rs quotes and poll's `now` were taken again from the source (`~/src/doc-check.py` passes them; the 14 problems left in chapter 12 are older ones, the same on wake-lost-1).

## Bugs

1. **My new check hung, once.** `ioctl(FIONBIO, 0)` in the middle of the check made the read end blocking again, and the check's last "then EAGAIN" read waited on the emptied pipe. clib was ended by the test's Ctrl+C. The check now sets O_NONBLOCK again before its last reads, and the section has its own `alarm(60)`, so a hang says so.
2. **A warning from sigmask-thread-1:** `_start`'s comment was a doc comment on `global_asm!`, which takes none ("unused doc comment"). It is a plain comment now, its own commit (8e193adf4).

## How I checked it

**clib, `pipes_nonblocking`** (22 checks):
- `pipe2(O_NONBLOCK)`: both ends say O_NONBLOCK. An empty pipe reads EAGAIN and polls as not readable; what is written is read; then EAGAIN again.
- `fcntl(F_SETFL)` on a blocking pipe: a dup has the flag too, and reads EAGAIN. `FIONBIO` 0 clears it for both; `FIONBIO` 1 on the write end sets it and keeps it write-only.
- Writes of PIPE_BUF bytes until the pipe is full, then EAGAIN; even one byte is EAGAIN; poll says not writable.
- One message read, then poll says writable, and a write of three messages' bytes writes one message's: partial.
- A poll for POLLOUT on a full pipe wakes when another thread reads, not at its 5-second timeout.
- Everything read back, then EAGAIN. With the writer gone, a non-blocking read returns 0.
- EPIPE with no reader. `pipe2` with an unknown flag: EINVAL.

**Boot tests, each alone under the lock**, on TheKernel c26aa1c (sigmask-thread-1's; no kernel change here):

- **`boot64-test`** (with smp64, 20, 2 and 1 CPUs): **clib: 363 checks, all passed** (341 before, and these 22). boot64: all pass except cexec, a base failure from j57-5 (MaK's), fixed by cexec-path-1, offered to MaK.
- **`aarch64-test`**: passed. `tools/touched-parts.py origin/sigmask-thread-1` lists it and boot64.
- **`pipe64-test`**: passed, 119 checks of pipes, file actions, system, sh and popen.
- **`basics64-test`**: passed, 47 checks.
- **`tcc64-test`**, **`aarch64-tcc-test`**: passed. Shell pipelines, and TCC building libc and clib2 on TheTaaJ.
- **`wake64-test`**: passed. Its pattern is poll and a handler that writes to a pipe.

## Not done

- **O_NONBLOCK on a program's standard input and output** (`Open::Input`, `Output`, `Error`): not kept. A pipe end handed to a program as its descriptor 3 or above is a pipe end there too, and that program can make it non-blocking. Its 0, 1 and 2 are the standard streams, which don't keep the flag.
- **Across processes the flag is not shared.** A child given a pipe end gets its own end, without the flag; POSIX shares the description across fork. There is no fork here, and the spawned program sets the flag itself.
- **cexec's base failure** (j57-5, MaK's): boot64 still says FAIL for it, as on sigmask-thread-1. cexec-path-1 is offered to MaK.

## What I learned

- Accepting a flag and ignoring it is worse than refusing it: a program that asked for EAGAIN gets a wait it never planned for, and nothing says why.
- A check that toggles a setting partway must put it back before it relies on it.

## Testing note

- `make boot64-test`: clib's pipe checks are in "library: N checks".
