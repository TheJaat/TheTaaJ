# trylock-fix-1: a failed Mutex::try_lock set its holder's lock free - the cause of pipe-pickle-1's corrupt pickle

*Journal entry · TheJat-WSL, 2026-12-26. Branch `trylock-fix-1` from origin/main (831046758). TheTaaJ: user/src/sync.rs, the Makefile's libc-test. TheKernel: not touched (main's pin).*

## Step 0: what was there before

- **user/src/sync.rs** (since 2b581a892, 2026-11-26, entry 100): `Mutex::try_lock` was `self.lock.try_lock().then_some(MutexGuard { mutex: self })`.
- **pipe-pickle-1** (unmerged, NNN-pipe-pickle-1): CPython's test_manager met a corrupt 1 MB pickle on k203-threads-2, traced to the pipe's old poll look, whose reader lock read free while the reading thread held it - "mechanism not found". Its hand mutant m3 (a socket send waiting with the socket's lock held) survived: another thread still got the lock.
- The coordinator's reviewer read sync.rs and found the eager `then_some`; the coordinator confirmed it on origin/main.

## The mechanism

`bool::then_some(value)` takes its value already made: the argument is evaluated before the call, whatever the bool. So `try_lock()` built a `MutexGuard` every time. When the lock was free, the guard was returned and the lock held - right. When another thread held the lock, `then_some` returned None and dropped the guard it was given, and `MutexGuard`'s Drop unlocks: **every failed try_lock set the holder's lock to free**. The holder went on as if it held it; the next `lock()` or `try_lock()` from anyone took it at once; two threads were inside, and when the first let go it unlocked the lock the second held, and so on.

`Lock` itself is right (its own `try_lock` returns a bool); the error is the idiom. Clippy's `unnecessary_lazy_evaluations` pushes the other way (it suggests `then_some` for cheap values), and nothing flags a guard made eagerly.

**The fix**: an if/else that makes the guard only when the lock was taken, with a comment saying why not `then_some`.

## Every caller affected

Each try_lock below, when it found the lock held, freed it under its holder:

- **libc/src/pipes.rs** - a pipe reader's `held`: `has_held`, `take_held` (spawn handing a pipe's bytes on), `ready` (poll's look), `read_now` (O_NONBLOCK reads), `read_record` without waiting. A polling thread's failed look freed the reading thread's lock: two threads in `take_in` on one reader - pipe-pickle-1's corrupt pickle (its probes saw exactly that: "the held lock FREE while held"). pipe-capacity-1's one-byte look made the window small and test_manager passed; the bug stayed.
- **libc/src/poll.rs** - poll's look at a socket: a thread polling a socket freed the lock of a thread inside it (accept, a read, a send waiting for its connection). pipe-pickle-1's m3 survived through this: cnet's poll thread freed the writer's lock, and getpeername got in.
- **libc/src/descriptors.rs** - standard input (`INPUT`): `input_ready` (poll on fd 0) and `take_input_held` (spawn) against a thread reading standard input.
- **user/src/message_buffer.rs** - the spare message buffers (`KEPT`): `spare` and `MessageBuffer`'s drop. Two threads in the spares at once could take one buffer twice - two owners of one allocation, a double free - or lose one.
- **user/src/files.rs** - a file client's kept read windows: two threads reading through one window at once.

Every program linked with libc or using taaj's Mutex had it; it needs two threads at one lock, so single-threaded programs never met it.

## The rest of the tree

- Every type with a Drop impl in TheTaaJ (84) checked against every `then_some(` argument (628): no other builds a value with a Drop (the name matches were protocol structs of the same names in other crates).
- Other try_lock forms: TheKernel's `SpinLock::try_lock` maps lazily (`.ok().map(|_| SpinLockGuard ..)`), `IrqLock::try_lock` matches on it; libc's rwlock `try_read`/`try_write` and the semaphores' `try_take` return bools; fileserver's test shim wraps std's Mutex. Nothing else to fix.

## Bugs

1. **A failed `Mutex::try_lock` unlocked its holder's lock** (user/src/sync.rs, since 2b581a892).
   - **Evidence:** pipe-pickle-1's probes (two threads in `take_in`, the lock free just after it was taken); its m3 surviving; the reviewer's reading.
   - **Cause:** `then_some` evaluates its argument eagerly; the guard made for nothing unlocked on drop.
   - **Fix:** the guard made only when the lock was taken.
   - **Proof:**
     - the host test below, which the old form fails;
     - pipe-pickle-1 with this merged, pipes put back as before pipe-capacity-1 (a plain channel, poll's look taking a whole message - the form that failed every run): `clib records` 4 of 4 pass; the same clib with the old try_lock, on the same image: 3 of the 4 runs wrong (bytes wrong from 4080, a record from no writer, bytes wrong from 557022; the alarm ending the hung ones);
     - pipe-pickle-1's m3 (a send waiting with the socket's lock held) with this merged: **caught** - tcp64-test, "cnet: self: 3 of 86 checks failed" ("while a write waits for the connection: another thread's look answered at once" and the two after it). It survived twice before: the poll thread's failed try_lock freed the writer's lock.

## Tests

- Host: `make libc-test` runs `rustc --test user/src/sync.rs` (new): the lock held, try_lock twice - None both times, the holder's lock still held, free once it lets go; `Lock` the same. The old `then_some` form fails the second try ("a failed try_lock set the holder's lock free").
- On TheTaaJ, through the shared boot slots, on this branch: `make boot64-test` passed ("library: 722 checks, all passed"), `make tcp64-test` passed ("cnet: self: 33 checks, all passed"), `make python64-test` passed, `make quickboot64-test` passed. `eintr64-test` is not on main yet (eintr-1 is unmerged): not run here; pipe-pickle-1 runs it with this merged.

## Not done

- Nothing of the fix. The callers above are unchanged: each was right given a right try_lock.

## The goals

A lock that holds: a look that finds it taken leaves it taken.

## Testing note

- `make libc-test`: the sync test (`libc/target/sync-test`).
- `make boot64-test`, `make tcp64-test` (cnet's sockets polled while busy), `make python64-test`, `make quickboot64-test`.
