# cmake-hang-1: the dump names every wait, and a signal handler's write() no longer allocates - cmake's hang after its last ninja

*Journal entry · MaK-WSL, 2026-12-27. On stack-night-2 (TheTaaJ ac9c354c8, TheKernel 6e6690ec); branch `cmake-hang-1` in both, not pushed, not merged.*

## Step 0: what was there before

- **The symptom** (docs/stack/stack-night-1.md, "cmake64, cmake-cxx64, aarch64-cmake: the hang"; docs/stack/stack-night-2.md, P): in both full test64 runs cmake64-test, cmake-cxx64-test, aarch64-cmake-test and aarch64-cmake-cxx-test went silent right after `[process] N "/bin/ninja" exited with code 0`. The dump (Ctrl+Alt+SysRq through each QEMU monitor) said cmake's only thread was "blocked (waiting)" and every CPU idle; no "late" or "no tick" lines. Alone on a quiet host cmake64-test passed (three times, stack-night-1 Part B).
- **Cleared before this branch**: pipe-capacity-1 (it hung with it reverted); the try_lock fix in user/src/sync.rs (no caller relies on the old bug; it passed alone with it reverted).
- **What the dump could say**: `threads::report_all` printed the scheduler's state of each thread and nothing about the wait - not which call, not on what.
- **The same class once before**: wake-lost-1 (libc/src/descriptors.rs `with`, libc/src/threads.rs `signals_wait`): ctest's only thread in FUTEX_WAIT on the descriptor table's lock, about one child in 247 - a SIGCHLD handler's write() waiting for a lock its own thread held. That lock was made a part where no handler runs. Nothing covered the allocator.

## Step 1: the dump names the wait

### Design

- **kernel64::waitnote** (new, host-tested): a `Note` - the call (`Call`: a receive, a call's answer, OBJECT_WAIT, OBJECT_WAIT_UNLESS, PROCESS_WAIT, PROCESS_WAIT_EVENTS, FUTEX_WAIT, SIGNAL_TAKE, PORT_WAIT, a page-in, a stop), up to four items (`Item`: what of it - a message or the end, room to send, a process's end, a port's key ... - the handle, a channel's end, the kernel object's address), how many in all, and a futex's or the unless-word's address and value.
- **Each thread keeps one `Slot`** (`Thread::note`, threads.rs). The waiting call fills it before it waits (`threads::note_wait`, a guard) and takes it back after. Only the thread writes its own slot.
- **Read from another CPU with no lock the waiter takes**: a hazard flag, Dekker's - the waiter clears `set` then waits while `reading`; the dump sets `reading` then looks at `set`; SeqCst both ways, so either the dump finds the note gone or the waiter waits until it is done. The objects a note names are held by the waiting call's `Arc`s for longer than its guard (declared after them, dropped first), so they live while the note is read.
- **What is looked at** (`ipc::look_wait`, inside the hazard, under the thread table's lock so the record is not freed): each channel's state by `try_lock` only - stream or not, each end open, messages (and a stream's bytes) waiting at each end, a receiver's buffer and whether it was filled; each process's own exit code (read directly: `exit_code` waits for the end's last step); a port's pending keys by `try_lock`; pressure flags. A lock that is held is said so, never waited for. An interrupt line is not looked at (its look may re-arm it).
- **Who holds the other end** (`ipc::find_holders`, after the hazard): every process's handle table, each by `try_lock`, searched for the other end of the same channel by address alone - the channel is never read there. This is what tells a pipe read that misses its end of file (the writer still held somewhere) from one whose writer is gone.
- **Nothing allocated for the note**: `Described` is written out where it is printed, as `RunningOn` is. (`report_all` itself still copies the thread list into a `Vec` before printing, as it did.)
- **Noted waits**: `receive_serving` (receives and calls' answers), `wait_for` (every OBJECT_WAIT kind; OBJECT_WAIT_UNLESS with its word), `wait` and `wait_events` (processes), `futex::wait_at`, `signal_take`, `port_wait` and `port_reply_receive`, `MemoryObject::wait_while_waited` (a page-in), and a job-control stop. A wait inside a wait keeps the outer note (`Slot::set` answers false): SIGNAL_TAKE's futex says SIGNAL_TAKE.

### The output

On the hang (wakestress below, before the fix):

```
[dump]   thread 304 "user" of wakestress (process 83): blocked (waiting)
[dump]     waits in FUTEX_WAIT at 0x91e0ee54b8 (while it holds 2)
```

And, from the sysrq boot (sysrq-test.sh, x86_64, four CPUs) that checked the format:

```
[dump]     waits in a receive, on a message or the end at handle 1 (channel 0xffffc000000d7210 end 1: 0 waiting here, 0 at the other end, a receiver's buffer filled; the other end held by process 49, 50, 53 - READY)
[dump]     waits in OBJECT_WAIT, on the end of handle 37 process 50 (running); a message or the end at handle 5 (channel 0xffffc00000065810 end 0: 0 waiting here, 0 at the other end; the other end held by process 49, 50)
[dump]     waits in PORT_WAIT, on a key at port handle 11 (0xffffc000000c7310: not ready)
[dump]     waits in OBJECT_WAIT, on a program short of memory handle 3 (0x0: not ready)
```

Every program thread the dump said "blocked (waiting)" now has a `waits` line (the first boot found registry, fs, mnt, dev, proc, packages, swapd and keyd without one: they wait in PORT_WAIT and PORT_REPLY_RECEIVE, noted since). Only the kernel's own `alarms` thread has none.

### Tests

- `kernel64::waitnote` (cargo test --lib, 6 tests): the lines for a pipe whose writer lives, a closed peer (READY), processes, a futex, a page-in, more items than kept, holders past three, an inner wait keeping the outer note; and the hazard itself - a waiter that sets a note naming a live object, clears it and lets the object go, 200,000 times, while a reader checks inside `read` that what the note names is alive. With `clear`'s wait for the reader taken out, it fails at once (three runs of three: "read a note whose object was let go").

## Step 2: reproduced, then read

- **Load harness** (scratch `load-run.sh`, `skew.sh`, `stallkill.sh`): cmake64-test (cmake-test.sh, CTEST_RUNS 10) under the test lock beside BURNERS shell loops at nice 19 - the boot's own nice - all started and ended by this harness, by PID. A run silent for 120 s has its dump asked through the monitor and its own QEMU ended.
- **Plain CPU load did not do it**: cmake linked against the old libc.a, 20 burners (1 run), 48 burners (3 runs, load ~50), 16 burners with the guest at 320 MiB (1 run), and aarch64-cmake (TCG) beside 24 burners (1 run): 6 runs, all passed. Load spread evenly slows both vCPUs alike.
- **Skewed load did** (`SKEW=6`): one of the boot's two vCPU threads pinned to host CPU 15 with six burners pinned there too (plus 8 elsewhere), so one vCPU runs at about a seventh of the other's speed - a child on the fast vCPU ends while the parent on the slow one is still at work, as among test64's twelve boots. Old cmake: **3 runs of 4 hung** (cskew2, cskew4, cskew5), each right after configure's first `[process] 91 "/bin/ninja" exited with code 0`; each dump: `thread 311 "user" of cmake (process 90): blocked (waiting)` / `waits in FUTEX_WAIT at 0xfd3fa0 (while it holds 2)`, the other CPU idle.
- **0xfd3fa0 is the heap's lock in cmake** (static, stripped): the twelve locked instructions on it sit in three groups of four at the same relative offsets (cmpxchg, xchg +0xe, xchg +0x31, xchg +0x1cb; ...; the last an `xchg %r12d`) as the twelve on `taaj::allocator::HEAP+0xee8` in wakestress's symbols - `UserHeap::alloc`, `dealloc` and `__rust_alloc_zeroed`.
- **A boot that aims at the window instead**: wakestress.c's new `busy` mode (wake-lost-1's model of ctest: a single-threaded parent, libuv's SIGCHLD handler writing a byte to a pipe of its own, children's output read in poll) has the parent allocate and free 256 KiB blocks while each child runs and ends - past the per-thread cache, so each goes to the heap under its lock, and each free gives pages back to the kernel (MEMORY_DISCARD) under that lock: a system call, at whose return a signal is delivered.
- **It hung at its first child, every time**: `[process] 84 "wakestress" exited with code 0`, then nothing; the dump: `waits in FUTEX_WAIT at 0x91e0ee54b8 (while it holds 2)`, the thread the program's only one, both CPUs idle.
- **The word is the heap's lock**: wakestress linked again from the same object and libc.a without -s - the futex words any `lock`ed instruction touches are `descriptors::STATE+0x58` (0x453520), `INPUT+0x40` (0x4534c0), spawn's GROUPS/CHILDREN/POPENED/IMAGES, memory's PIECES+0x268, message_buffer's KEPT+0x80, and `taaj::allocator::HEAP+0xee8` = 0x4564b8. A program is loaded at a page-aligned offset (PIE), so its page offset 0x4b8 survives: only HEAP's lock has it (each hung run's word ended in 4b8 too: 0x73cc9934b8, 0xae9d8ec4b8, ...).

## Step 3: the cause and the fix

- **Cause**: libc's write() on a blocking pipe (`interrupt::write_stream`, used by `pipes::write`, sockets' and standard output's writes) built its message in a 16 KiB `Vec`: an allocation, under `taaj::allocator::HEAP`'s lock. write() is async-signal-safe, and a handler runs wherever its thread was - inside malloc or free too, with that lock held. The handler's write then waited for the lock its own thread held: FUTEX_WAIT for ever, nothing else to run.
- **Why cmake**: libuv's SIGCHLD handler (cmlibuv src/unix/signal.c `uv__signal_handler`) takes its lock pipe with a read and gives it back with `uv__signal_unlock` - a write of one byte on `uv__signal_lock_pipefd`, which `uv__make_pipe(..., 0)` makes **blocking**: write_stream. (Its signal pipe is non-blocking: `write_now`, which used the stack already.) A child's SIGCHLD that lands while cmake is in a heap-locked part - freeing a big block of a ninja's output, growing the heap - hangs it. On a quiet host cmake is asleep in poll when ninja ends and the handler runs at poll's return, outside the allocator; under test64's load the child ends while cmake still works on its output. aarch64-cmake and aarch64-cmake-cxx are the same code.
- **Fix** (libc/src/interrupt.rs): `write_stream`'s message on the stack, as `write_now`'s and every read's already were. No retry, no sleep: the write no longer touches the heap.
- **Not changed, said here**: libc's async-signal-safe paths were read for other allocations or locks a handler could meet:
  - `Reader::read` copies a message into `Held::bytes`, a `Vec` - it allocates only when the vector has never held that much (libuv's lock pipe: one byte, first read in the main program under its mask). A handler's first read of a pipe could still allocate.
  - spawn.rs `CHILDREN` (and GROUPS) are plain `Mutex`es: a SIGCHLD handler that calls waitpid while its thread is in posix_spawn's `adopt` or another waitpid would wait for its own thread. libuv's handler does not call waitpid (its loop does), but a shell-like handler would.
  - Making the allocator's lock a part where no handler runs (as `descriptors::with`) would close the whole class, for handlers that call malloc as well (not async-signal-safe, but common); it needs the allocator (user/src/allocator.rs, taaj) to reach libc's per-thread count. Left for a decision.

## Bugs

1. **A signal handler's write() waited for the heap lock its own thread held** (cmake64, cmake-cxx64, aarch64-cmake, aarch64-cmake-cxx in stack-night-1 and stack-night-2).
   - **Evidence**: cmake64-test under skewed load, before the fix: 3 runs of 4 hung after configure's first ninja, each dump `waits in FUTEX_WAIT at 0xfd3fa0 (while it holds 2)` - cmake's heap lock (Step 2). wakestress busy, before the fix: hung at its first child in 4 boots of 4, the dump each time `FUTEX_WAIT at 0x...4b8`, `HEAP+0xee8`. The program's one thread each time, CPUs idle - the night dumps' shape.
   - **Cause**: `interrupt::write_stream` allocated its message (`alloc::vec!`); libuv's handler writes its blocking lock pipe.
   - **Fix**: the message on the stack (libc/src/interrupt.rs, why in the comment).
   - **Proof**: see "Proof" below.
2. **The dump could not say what a blocked thread waits on** - fixed by Step 1 (TheKernel, kernel64::waitnote).

## Proof

- **wakestress busy (a boot, fails without the fix)**: wake-test.sh now runs `wakestress busy 1000` first (BUSY, its seventh argument). One boot each (`ws-run.sh`: `wakestress busy 250` alone, the dump asked through the monitor if it does not end), wakestress linked against libc.a without and with the fix:
  - without: 4 boots of 4 hung at the first child (wake64-test's own run, and three more) - each dump `waits in FUTEX_WAIT at 0x...4b8 (while it holds 2)`: 0x91e0ee54b8, 0x73cc9934b8, 0xae9d8ec4b8, 0xfb4fce54b8;
  - with: 3 boots of 3 passed (250 busy children, all reaped), and `make wake64-test` passed: 1000 busy children, then 3000, then 1000 waited for while watched, all reaped (24 s under KVM).
- **cmake64-test under the skewed load harness** (Step 2; same kernel, same load, only cmake's libc differs): cmake linked against the old libc.a - 3 of 4 runs hung (cskew2, 4, 5; cskew3 passed); cmake linked against the fixed libc.a - 4 of 4 passed (nskew1-4, 241-248 s each, every step through cpack and tar). Under even load (6 runs, old cmake) nothing hung: the skew is what test64's load supplies.
- Not rerun: cmake-cxx64, aarch64-cmake, aarch64-cmake-cxx with the fix (the same libc function; aarch64's cmake is relinked, `make cmake-aarch64`). The kernel's dump change: one sysrq boot (above), `cargo build --release` for x86_64, `make kernel-aarch64`, clippy's undocumented-unsafe lints for x86_64, aarch64 and riscv64 clean.

## Testing note

- `make wake64-test` (in `test64`): now `wakestress busy 1000` first (BUSY, wake-test.sh's seventh argument), then the 3000 children and the 1000 watched; about 25 s under KVM. A libc whose write() allocates hangs it at the first busy child ("never saw wakestress: 250 busy children"); the dump then says `waits in FUTEX_WAIT`.
- Any hang: Ctrl+Alt+SysRq (or qemu-boot's stall capture) - each blocked program thread now has a `[dump]     waits ...` line: the call, its channels (queues, ends, who holds the other end), processes, futex address.
- `cargo test --lib waitnote` in `kernel/kernel64`: 6 tests, the hazard one included.

## Files

- TheKernel: kernel64/src/waitnote.rs (new), lib.rs, threads.rs (`Thread::note`, `note_wait`, `Noted`, `report_all`), ipc.rs (`Waitable::noted`, `noted_end`, `look_wait`, `find_holders`, `wait_for_noted`, `note_processes`, `note_port`, the notes in the waits), futex.rs, process.rs (`each_table_now`, `ended_now`, SIGNAL_TAKE's and the stop's notes), memory_object.rs (the page-in's note), channel.rs (`waiting_at`).
- TheKernel too: kernel64/scripts/wakestress.c (`busy`), kernel64/scripts/wake-test.sh (the busy round first; BUSY, default 1000).
- TheTaaJ: libc/src/interrupt.rs (the fix), this entry, docs/stack/stack-night-2.md (P), the kernel's pointer.
