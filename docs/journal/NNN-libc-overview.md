# libc's overview brought up to date

*Journal entry #NNN · J81, the first item of Era 20 and of the `libc` lane (TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day. The item: "`libc/src/lib.rs`'s overview brought up to date: real threads, native thread-local storage, what each file holds now". The rest of the era reads it first.*

## What was wrong

The overview at the top of `libc/src/lib.rs` was written when libc began (entry 70 and the ones after it), and added to a paragraph at a time. By now it said things that are no longer true:

- **"pthread.c (a process has one thread, so its locks only count...)" and "emutls.c".** Both files are gone. Threads are real (`threads.rs`): the kernel's threads, thread pointers and futexes. Thread-local storage is native, laid out from the program's PT_TLS template.
- **"fork, exec and wait, which say they cannot".** `exec` and `wait` work (`spawn.rs`); only `fork` says ENOSYS.
- **No word of** most of what came since:
  - `at.rs`, `namespace.rs`, `pipes.rs`, `poll.rs`;
  - `spawn.rs`, `threads.rs`, `sched.rs`, `timers.rs`;
  - `dynamic.rs`, `random.rs`;
  - the shell (`sh.rs`, `sh_system.rs`, `words.rs`);
  - most of the C half (`fp128.c`, `setjmp.c`, `abort.c`, `unix.c`, `time.c`, `ctype.c`, `float.c`, `fcntl.c`);
  - K176's crypto names.
- **Its title** still said "its beginning".

## What it says now

- Two tables, one for the Rust half and one for the C half: each file and what it holds, in a line.
- Which files are also tested alone on the host (`make libc-test`).
- A paragraph on threads and thread-local storage. It says what is native, and that C++ is still compiled with `-femulated-tls`, served by `__emutls_get_address` here.
- What is TheTaaJ's own beyond POSIX: `taaj.h`'s mounts, and `taaj/crypto.h`.

Each line was checked against the file it describes: its own opening comment, and the functions it exports. Three things I first wrote were wrong and are fixed:
- `errno` is a field of each thread's record, not a thread-local variable;
- C++ still uses emulated TLS;
- the host tests cover `string.rs`, `errno.rs` and `stdio.c` too.

## Found on the way

**`sysconf(_SC_NPROCESSORS_ONLN)` says 1** (`system.rs`), though TheTaaJ has run on several CPUs since the SMP work. A program that sizes a thread pool by it, as `make -j` and LLVM's thread pool do, gets one thread. A fix is a code change: the kernel's SYSTEM_INFO already says how many CPUs. That belongs in a libc item (J89, the conformance suite, would find it), not in this one about the overview.

## Checked

- `make libc64` and `make libc-test`: libc builds, and its host tests pass. Only comments changed.

## Testing note

| Do | You should see |
|---|---|
| Read the top of `libc/src/lib.rs` | A table for each half of the library: each file, and what it holds |
| `make libc-test` | libc's host tests, all passing: only comments changed |

Automated: nothing new; `make libc-test` is part of `make test64`.
