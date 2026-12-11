# Locks: hard links, and EINTR (locks-2)

*Journal entry #NNN · locks-2, written on TheJat-WSL, 2026-12-10. Two items from locks-1's Not done; stacked on locks-1, in the `files` and `libc` lanes.*

## Why

locks-1 left two gaps:
- **Hard links:** two names of one file were two files to their locks, so a program could lock a file through one name while another wrote it through the other.
- **Waits that could not be stopped:** a blocked F_SETLKW or `flock` could not be cut short by a signal, as POSIX says it must be (EINTR).

## What it is

**Two names, one lock:**
- The file service keys a lock's file by the store's identity for it, `Store::identity`, new. TaajFS gives its inode-table number to a file with more than one name (J109; `Volume::link_number`, new). Its inode's block cannot serve: it moves with every change, copy-on-write.
- Every other store, and a file with one name, is known by its path, as before. FAT and the memory store have no hard links.
- The identity is worked out at each request, for every node a lock or a wait names. A link made after a lock was taken counts at once.

**EINTR** (POSIX's rule, a signal's handler ended the wait):
- **The client** (`taaj::files::exchange_waiting`, new): a lock that waits does so with the kernel's interruptible wait (`object_wait_for_or_signal_ns`).
  - When a signal comes, an answer already there is taken.
  - Otherwise the caller says whether to give up. libc gives up only if a handler ran (signal.c's count, `__taaj_handlers_run`, new). A blocked signal, kept pending, does not end the wait, as POSIX says.
  - To give up, it closes its answer channel and returns EINTR.
- **The service**:
  - It watches each waiter's answer channel (bound to its port, `WAITER`). When the client closes it, the wait is dropped, never granted (`Locks::cancel`).
  - A waiter that gave up just as it was granted is found when its answer cannot be sent. The lock is let go again (`Locks::settle`), and others may then have it.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| A file's identity | The store's own number where a file can have two names (TaajFS's inode table), else the path | The inode's block: it moves with every write, copy-on-write. A number for every file: TaajFS has none for a file with one name, and the path is already kept right |
| When it is worked out | At each request, for the nodes involved | When the lock is taken: a link made later would not count |
| How a wait is given up | The client closes its answer channel; the service watches it | A cancel request: the protocol's way is one answer channel per request, and a closed one already means "nobody waits for this" - and it also covers a client that died mid-wait |
| A grant racing the give-up | Undone when its answer cannot be sent | Leaving it: a lock held by a program that was told it failed |
| What counts as interrupted | A handler ran (signal.c's count) | Any signal: a blocked signal, kept pending, would then end a wait it should not |

## Bugs

1. **My first rework would not compile**: one call in `acquire` still passed the nodes, not the file identities. The compiler said so.
2. **The rework script stopped half-way**: an earlier global replacement had already changed a line it then looked for. It asserted before writing, so nothing was half-changed; it was run again with the line as it then was.

## How I checked it

- **Host** (`fileserver`: 96 tests, 2 new; the 7 of locks-1 unchanged in what they check):
  - two names of one file, the second made after the lock, share it: flock and F_GETLK through the other name; another file does not; a waiter through the second name is woken when the first lets go;
  - a cancelled waiter is never granted, and the next waiter is;
  - a grant that could not be delivered is let go, and the next waiter has its lock.
- **clib on TheTaaJ** (tcc64-test, aarch64-tcc-test). A child holds the file both ways for 3 s; the parent, with a SIGALRM handler and a 1 s alarm:
  - F_SETLKW and `flock` each end with EINTR, after the alarm;
  - once the child ends, another program finds the lock free (F_GETLK: none), so the parent's waits were never granted;
  - the next taker has it.
- **Boot:** tcc64-test, aarch64-tcc-test, basics64-test, boot64-test, aarch64-test.

## Not done

- **ext4 and NTFS** (read-only stores): not on this branch. Their stores would give their inode numbers through `Store::identity`.
- **Locks across a restart of the file service**: still let go.
- **POSIX's close rule in full**: as locks-1 said.

## Testing note

- `cd fileserver && cargo test`: "96 passed".
- `make tcc64-test`: clib's checks, the EINTR ones among them.
