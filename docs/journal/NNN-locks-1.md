# Advisory file locks (locks-1)

*Journal entry #NNN · locks-1, written on TheJat-WSL, 2026-12-10. Stacked on cargo-1, in the `files` and `libc` lanes; for K261 (cargo's biggest gap). Repos: TheTaaJ and TheKernel (tcc-test runs clib with programs).*

## Why

TheTaaJ kept no locks between programs. `flock` and fcntl's F_SETLK failed with ENOLCK. Programs that coordinate through a file therefore had nothing to coordinate with:
- cargo locks its build directory and its package cache;
- SQLite locks its database (cargo's global-cache tracker said "database is locked");
- rustc's incremental builds lock their session directory;
- make's and git's lock files work only because nobody else is running.

## What it is

**The file service keeps the locks** (`fileserver/src/locks.rs`), per file, in memory. Every store locks alike (TaajFS, files in memory, FAT, /dev and /proc), because a lock is the service's, not the disk's.
- **flock's**: the whole file, shared or exclusive (request FLOCK, 105).
- **fcntl's record locks**: a range of bytes, to read or to write (request LOCK, 106: GET, SET, SET_WAIT).
  - Its own lock over a range the owner already holds replaces it there, splitting what it held.
  - Neighbours of the same kind merge.
  - An unlock may cut a hole.
  - GET answers the first lock in the way.

  The two families never see each other, as on Linux.
- **Owners:**
  - **An flock's owner is the opened file's channel**: every descriptor sharing it, including a dup or one handed to a child, as Linux's flock.
  - **An fcntl lock's owner is the process**, as POSIX says. The service sees channels, not processes, so libc sends a key of its own with each LOCK: 64 random bits, made once per program.
    - Locks with the same key are one owner's, whichever descriptor took them.
    - The close of any channel a key locked through lets go of every lock that key holds on that file (POSIX's rule).
    - A child makes its own key, so it inherits no locks.
    - A LOCK without a key is owned by its channel, as Linux's open file description locks are.
- **Let go when the channel closes**: its last descriptor closed, the program ended, or it crashed. A request on the root's channels, which everybody shares, is refused.
- **Waiting** (flock without LOCK_NB, F_SETLKW): the service keeps the waiter's reply channel and answers when the lock can be had. Each time a lock is let go, the waiters are looked at in the order they came.
- **Deadlock** (EDEADLK): before a request waits, the owners in its way are followed (what each waits for, and what is in the way of that). If that leads back to the one asking, it is refused. Cycles of any length within one file service are found, across files and across both families. A cycle through two services (a lock on /tmp and one on the disk) is not.
- **New statuses**: WouldBlock (26, EAGAIN) and Deadlock (27, EDEADLK).
- **Numbers**: requests 105 and 106, statuses 26 and 27, after every number in use on any branch (version 2's requests 65-104 and statuses 21-25: 23 Quota, 24 OldProtocol, 25 NameTooLong).

**The client** (`taaj::files`): `File::flock` and `File::lock`, and `flock_on`/`lock_on` on a channel. A request that may wait waits for ever (`abi::wait::FOREVER`). It ends only when answered, or when the service is gone (PeerClosed).

**libc**:
- `flock`.
- `fcntl`'s F_GETLK, F_SETLK and F_SETLKW: `l_whence` from the start, the offset (SEEK_CUR) or the size (SEEK_END), and a negative `l_len` (the bytes before). F_GETLK's `l_pid` is -1, as Linux says it for open file description locks.
- `lockf` (F_LOCK, F_TLOCK, F_ULOCK, F_TEST), as musl writes it, on fcntl.
- **The wait holds nothing:** the descriptor's channel is copied out of the table and the table let go before the request goes. A program's other threads go on, and a close meanwhile cannot take the channel from under it.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where locks live | The file service, in memory: one table for every store | In TaajFS: then FAT, /tmp and /dev would have none; and a lock is not something to keep across a crash (Unix keeps none) |
| fcntl's owner | The process, named by a key libc makes (64 random bits) and sends with each lock | The open file's channel, which I built first: SQLite counts on POSIX's rule that one process's locks never fight, and cargo's two connections to its cache database then said "database is locked" (Bugs, 2). A process number: not unique here (each parent's own numbers), and the service cannot check one. A key is not proof either - a program that learned another's could use it - but these locks are advisory: only programs that ask are held to them |
| The same file | The same path (`nodes` keeps open nodes' paths right through renames) | An inode number: the store would have to say one for every store; a hard link's two names are two files to their locks (Not done) |
| Waking | Every waiter that can now have its lock, in the order they came | Strictly first-come (a reader behind a waiting writer waits too): fairer to writers, slower for readers; Linux does not promise it either |
| Deadlock | Followed through every wait in the service, either family | Only two-party cycles: as cheap, and less |
| A blocking wait in the client | For ever (FOREVER), ended only by an answer or the service going | The client's patience (ANSWER_WAIT, 10 s): a lock can be held for minutes |

## Bugs

1. **My range test's own mistake.** I asserted that another owner could not take the hole an unlock cut, when it could: the hole was free. The test now asks F_GETLK there, which says so.
2. **SQLite's "database is locked" stayed**, with locks owned by channels. Evidence: cargo64-test's warning was still there after cargo had locks. Cause: SQLite's unix VFS keeps POSIX's rule, that one process's locks never conflict, and orders its own connections in the process itself. Two connections to one database, two channels, fought. Fix: fcntl locks owned by a process key, as above. Proof: the warning is gone (testing note).
3. **clib's deadlock check raced** under TCG: the child could take both bytes and end before the parent asked, so neither was refused. The parent now holds its byte before starting the child, and the check takes whichever side is refused.
4. **cargo was not linked again with the new C library** (cargo-1's `build-cargo.sh`). Evidence: with a log of every lock request in the file service, cargo64-test showed none at all, and the program was older than `libc.a`. Cause: the script removed `target/.../cargo` when `libc.a` was newer, but that is a hard link to the program in cargo's build directory (`build/cargo/HASH/out/cargo`), which cargo then only linked to again. Fix: every link of it is removed. Proof: the program is linked again, and the next cargo64-test showed 27 lock requests, all granted.
5. **The x.py relink of rustc was refused by the session's permission check**: it would have written this tree's libc.a into another worktree's rustc build (TheTaaJ-night). Nothing was changed there. See Not done.

## How I checked it

- **Host** (`cargo test` in `fileserver`: 93 tests, 6 new in `locks`):
  - shared locks share, and an exclusive one waits for them and is woken when the last lets go;
  - a closed channel lets go and ends its own waits;
  - ranges split and merge;
  - F_GETLK names the holder's whole lock, and "to the end";
  - a waiter is woken when its range is let go;
  - EDEADLK for two owners and for three, and for flock's two shared holders both wanting the file;
  - a renamed file keeps its locks; the root's channel, a bad type and a range past u64 are refused.
- **libc** (`make libc-test`): passes.
- **clib on TheTaaJ** (`tcc64-test`, `aarch64-tcc-test`), now run `with programs`. In one program:
  - two opens are two owners, a dup is the same one;
  - a lock is let go with its last descriptor;
  - F_GETLK says the lock in the way, `l_pid` -1;
  - split ranges; SEEK_CUR with a negative length;
  - `lockf`'s F_TEST, F_TLOCK and F_ULOCK; EINVAL and EBADF.

  Between two programs (clib starts itself):
  - the other is refused, then waits, and has the lock 200 ms later, when the parent lets go;
  - a deadlock across the two processes: EDEADLK;
  - a child that ends holding a lock lets it go.
- **cargo64-test**: cargo, linked with this C library, takes 27 locks in the test (its own flocks and SQLite's), all granted, and "database is locked" is gone.

## Not done

- **cargo's incremental builds back on**: the coordinator's step 3. The lock rustc's incremental compilation takes is in rustc itself, and rustc for TheTaaJ (the release's stage 2, in TheTaaJ-night's tree) is statically linked with the C library from before this branch, which says ENOLCK.
  - Relinking it with this C library (x.py's step d, against this `libc.a`) was refused by the session's permission check, because it writes into that other tree.
  - A fresh `make rustc64` in this tree needs about 15 GB.
  - Once rustc is built against this C library, the hunk in `ports/cargo/cargo-taaj.patch` that turns incremental builds off on TheTaaJ (`workspace/profiles.rs`) comes out. It is left in until then, so that cargo64-test passes.
- **Rust std's `File::lock`**: std 1.100's `sys/fs/unix.rs` uses flock only on a list of systems that does not name TheTaaJ, so it says Unsupported. It needs `target_os = "taaj"` in std's patch (ports/rust), and std rebuilt with rustc.
- **Hard links**: two names of one file are two files to their locks.
- **POSIX's close rule, in full**: the close of a descriptor the program never locked or asked through does not let go of its locks. The service does not know that channel is the same program's.
- **Locks across a service restart** (K146's hold): they are let go, as if every holder had closed.
- **F_SETLKW and EINTR**: a signal does not cut a wait short. It waits for its answer.

## Testing note

- `cd fileserver && cargo test`: "93 passed".
- `make tcc64-test`: clib's checks, the two-program ones among them.
- `make cargo64-test CARGO_LLD=<lld for TheTaaJ>`: "cargo64-test passed", with no "database is locked" in its log.
