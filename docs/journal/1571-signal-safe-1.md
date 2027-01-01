# signal-safe-1: no signal handler waits for a lock its own thread holds - the heap, malloc, waitpid's lists, the timers - and read and write fit a 4 KiB signal stack

*Journal entry · TheJat-WSL, 2026-12-27. On cmake-hang-1 (TheTaaJ a00a204e3, TheKernel 1e1bfdec); branch `signal-safe-1` in both, not pushed, not merged.*

## Step 0: what was there before

- **cmake-hang-1** (MaK-WSL, 1562-cmake-hang-1.md, not merged yet): a SIGCHLD handler's write() built its message in a `Vec` and waited for `taaj::allocator::HEAP`'s lock, which its own thread held inside malloc - cmake's hang. Fixed there by putting that message on the stack. Its "Not changed, said here" listed the rest of the class, which is this branch: `Reader::read`'s `Held` vector growing in a handler; spawn.rs's `CHILDREN` and `GROUPS` as plain mutexes (a SIGCHLD handler calling waitpid); the allocator's lock as a part where no handler runs ("left for a decision"). The coordinator added the fourth: the 16 KiB message on a 4 KiB signal stack.
- **wake-lost-1** (entry 465): the descriptor table's lock (`descriptors::with`) made the first such part - `threads::signals_wait`/`signals_go`, a per-thread count signal.c's dispatch reads (`__taaj_signals_must_wait`); a signal that comes meanwhile is deferred and delivered as the part ends (`__taaj_signal_run_waiting`). Its entry said malloc's and stdio's locks were left, being not async-signal-safe by POSIX.
- No branch named for this (`git branch -r | grep -i signal-safe`: none); built on cmake-hang-1, whose write_stream fix this keeps.

## Step 1: what a handler can meet (read before coding)

Every lock and allocation reachable from a handler's async-signal-safe call (and malloc, which handlers call anyway), read from libc/src and libc/c/signal.c:

| Where | What a handler meets | Here |
|---|---|---|
| `taaj::allocator::HEAP` (user/src/allocator.rs) | its lock, held by its own thread inside alloc/dealloc (a free of 64 KiB or more makes a system call under it) - any libc call that allocates: waitpid (`list.clone()`, `collect`), a SOCK_SEQPACKET write, a first read's `Held` growth, a C++ thread_local's first use, malloc itself | **fixed**: a part where no handler runs |
| libc's malloc (memory.rs) | the thread's own cache, changed with no lock (a handler's malloc in the middle of a pop or push spoils it), and `PIECES`' lock | **fixed**: the same part around the cache and the pieces |
| spawn.rs `CHILDREN`, `GROUPS` | waitpid's lists, plain mutexes: a handler's waitpid while its thread was in posix_spawn's `adopt` or another waitpid | **fixed**: `QuietMutex` |
| timers.rs `TIMERS` | timer_settime, timer_gettime, timer_getoverrun are async-signal-safe; a SIGALRM handler setting its timer again while its thread was in timer_settime | **fixed**: `QuietMutex` |
| pipes.rs `Held` | grew a `Vec` on a pipe's first read; every read kept a 16 KiB message on the stack | **fixed**: a message's room made with the reader |
| interrupt.rs `write_stream`, pipes.rs `write_now`, sockets.rs `pair_write` | 16 KiB on the stack | **fixed**: the room by what the stack has left |
| descriptors.rs `with` | `get_or_insert_with(State::new)` gave every call a 16 KiB frame (State::new's inherit reads into a message on the stack), touched page by page on entry whether the table was made or not - found by this branch's own altstack test | **fixed**: the making apart, cold |
| errno | in the thread's record (`__errno_location`): no allocation | nothing to do |
| TLS | C's `_Thread_local` in the block made at the thread's start; C++'s emulated thread_locals (`copies`) grow a `Vec` at first use | safe now (the heap's part) |
| the descriptor table | `with` (wake-lost-1) | as it was |
| stdio's FILE locks, KEYS, THREADS, DETACHED, LATE_PARTS, IMAGES, POPENED, HOST_LOCK, UNSIGNED_IMAGES | reached only from calls POSIX does not call async-signal-safe | left |
| one open file description used by the thread and its handler: `Reader::held` (pipes, socketpairs), `INPUT` (standard input), `Shared<File>`, `Shared<Socket>` | each lock is held across a wait (a receive, the file service's answer): a handler that reads or writes the very descriptor its thread is blocked in waits for ever | **left** (below) |
| TCP and UDP sockets | `TcpStream::send`, `receive_one`, `Socket::receive_now`, `sockets::send_made`, `UdpSocket::arrival_until`: 16 KiB frames | **left** (below) |

## Step 2: the design

### The part where no handler runs, made cheap (libc/src/threads.rs)

- **The count is changed with a plain load and store**, no locked instruction: every malloc and free comes here now, and a `lock xadd` costs as much as the rest of a small malloc. Only the thread itself touches the count, and signal.c's dispatch - which runs on the thread, between two of its instructions. A handler leaves the count as it found it: its own parts end before it does, and no handler starts inside a part (so none can longjmp out of one). Compiler fences keep the count's change from moving past the lock it brackets. Compiled, `signals_wait` is one `incl` on the record.
- **A note of a deferral** (`signals_deferred`): `__taaj_signals_must_wait` sets it when it tells dispatch to defer. `signals_go_noting` takes the count down first and reads the note after: a signal before the store is deferred and noted, and seen; one after finds the count 0 and runs there and then. So a part left with nothing deferred - nearly every malloc - calls nothing of signal.c's (`__taaj_signal_run_waiting` walks 64 signals). `descriptors::with` still calls it at every outermost end, as wake-lost-1 made it.
- **`without_handlers(f)`**: the part around `f`, and the deferred delivered as it ends. **`QuietMutex<T>`**: a `taaj::sync::Mutex` whose guard holds the part - for CHILDREN, GROUPS and TIMERS, whose call sites stay as they were.

### The heap's lock (user/src/allocator.rs)

- **A registered hook, not a moved counter**: `taaj::HeapRegion { enter, leave }`, set once by libc's start (`threads::hold_handlers_in_heap`, right after `threads::init` - `current()` needs the thread pointer, and `tls_area` allocates before it). `with_all` loads the pointer once (so the same hooks end a part as began it) and calls `enter` before taking the lock and `leave` after letting it go. A program of the taaj crate alone has no handlers (caught.rs only sets bits) and pays one load and a branch. Moving the count into a crate both share would need taaj to know libc's thread record; a weak symbol is not stable Rust.
- **Threads that are not the C library's** (the review's find, the second commit): spawn.rs's `forwarded` feeds a child the bytes standard input or a pipe holds with a `taaj::thread::spawn_with` thread, not a pthread; its thread pointer was 0, and it allocates at once. The hooks read the thread's record through the thread pointer: on x86-64 `mov fs:8` with an FS base of 0 faulted (`user read at 0x8`), killing the program - git's fetch handing a pack to unpack-objects (K260, git-ssh-1); on AArch64, RISC-V and ARMv7 `current()` gave MAIN, whose count the forwarder would change with plain stores beside the main thread. Now `threads::current_or_null` (no MAIN fallback: after `init` the main thread's TCB names MAIN, so 0 is never the main thread) makes `signals_wait`, `signals_go_noting` and so the hooks do nothing on such a thread, and `stack_room` say 0 (its stack's size is not known). A thread pointer of 0 is never read through except on x86 and x86-64, where the segment base cannot be read without FSGSBASE (which the kernel leaves off); there `spawn_with` now starts each thread with a zeroed 64-byte block at its stack's top as its thread pointer: "no record". A pthread_create'd forwarder would not have covered other taaj threads in a C program.
- **Waits under the heap's lock** now defer signals too: a growth that asks swapd (`swap_piece`) waits up to ANSWER_WAIT; a handler then runs after it, not during it.

### malloc (libc/src/memory.rs)

- `take_small`, `give_small` and `thread_ends` run in `without_handlers`: the thread's cache and the pieces' lock. Big blocks go to the heap, whose own part covers them. A nested part (the pieces' refill growing the heap) only counts deeper.

### Reads (libc/src/pipes.rs)

- **`Held` has a room of MESSAGE_MAX bytes, made with the reader** (`Held::new`, in `pipe()`, `socketpair`, the inherited descriptors - never in a handler). Every receive lands there (`receive_into`, then `take_in`): read, read_now, read_record and ready keep no message on the stack and grow nothing. A stream channel still gives only what was asked (`asked_room`); a channel that refuses to cut a message (BufferTooSmall) has it received whole into the room, as before into the stack's.
- **read_record** (a SOCK_SEQPACKET end) receives into the same room. Bytes a stream read left there (a record end read first with read(), then with recv on a record socket - no program seen mixes them) were left untouched before, read by the next read(); now they come first, as one record, since the receive would write over them.
- Cost: 16 KiB of heap a reader (a program has at most 1024 descriptors).

### Writes (libc/src/interrupt.rs)

- **`message_room(stack_room, bytes, MESSAGE_MAX)`** (host-tested) decides where the messages are built: a whole message's room on the stack when 16 KiB + 8 KiB (STACK_SPARE) is left - as always; else a small room (SMALL_MESSAGE, 512 bytes) for a write that fits in it or is longer than any one message (never whole anyway: POSIX's PIPE_BUF rule is for writes of one message or less); else - more than 511 bytes and at most DATA_MAX (fpathconf's _PC_PIPE_BUF) on a short stack - one message of just that size from the heap, so it still goes all or none. The heap is safe there now: no handler runs while its lock is held. Out of memory there, nothing is written (the second commit, the review's): ENOMEM for a blocking write, EAGAIN for a non-blocking one - small pieces would break the all-or-none promise. (A send the kernel itself refuses OutOfMemory now says the same, where it said EIO.)
- **`threads::stack_room()`**: the bytes below the caller on the signal stack (sigaltstack) when it runs there, or on a pthread's stack (its bounds known); usize::MAX on the main thread's. A thread of PTHREAD_STACK_MIN (16 KiB) gets the small room too, where it ran past its end before.
- `with_message` runs the write on that room (`on_stack::<N>`, never inlined, so the small path never has the big frame); `write_stream` (blocking) and `send_now` (non-blocking: pipes' `write_now`, socketpairs' `pair_write`) use it.

### The table's 16 KiB frame (libc/src/descriptors.rs)

- `with` made the table by `get_or_insert_with(State::new)`. State::new inlined its `inherit`, which reads the inherited descriptors into a 16 KiB message: the non-inlined `get_or_insert_with` had a 16 KiB frame, probed page by page on entry, on every read, write and close - on a handler's 4 KiB signal stack too (the altstack test below found it: 13 784 bytes past the end with write's own message gone). Now `make`, cold and never inlined, is called only when the table is not there.

## Step 3: tests

### The test program (TheKernel kernel64/scripts/wakestress.c, wake-test.sh)

- **`wakestress handlers N`**: a SIGCHLD handler that reaps with waitpid(WNOHANG), writes a byte to a blocking pipe, mallocs and frees (small and 100 000 bytes), reads a pipe new to it (the parent makes a new one before each child) and sets a timer again - while the parent spawns, mallocs and frees small and 256 KiB blocks, reads its child's pipe, reaps with waitpid and sets the timer, all the time. Each child's SIGCHLD must run the handler (a deferred one lost fails it).
- **`wakestress altstack N`**: the handler on a MINSIGSTKSZ (4 KiB) signal stack in the middle of a patterned area, writing 1, 2000 (one message, whole) and 20 000 bytes (more than one) to a blocking pipe the parent drains; the area below the stack is checked after each child, and every byte written must be read.
- `make wake64-test` runs `handlers 500` and `altstack 500` after `busy 1000` (HANDLED, wake-test.sh's eighth argument).

### Before and after (one boot each unless said; KVM, 2 CPUs; the same image, only wakestress's libc.a differs - cmake-hang-1's, this branch's base, or this branch's)

| Run | Base libc | This branch |
|---|---|---|
| `wakestress handlers 500` | hung at the first child, 2 boots of 2: FUTEX_WAIT on `HEAP+0xee8` (the heap's lock), then on `PIECES+0x268` (malloc's) | passed, 3 boots (300, 500, 500): every child reaped by the handler, each SIGCHLD's handler run |
| `wakestress altstack` | `the handler ran 30216 bytes past the end of its signal stack, child 1` | passed (500, 3 boots): deepest 2248-2744 of 4096 bytes; 3-15 of each 300-500 handlers deferred off the signal stack |
| `wakestress deferred 500` | hung at once: FUTEX_WAIT on `PIECES+0x268` (the handler's malloc) | passed: 500 signals, each delivered inside the loop of mallocs |
| depth probe (scratch: a handler on a 4 KiB signal stack, one call each) | write 34 232 bytes deep | write 2 168 |

### Cost: a malloc and its free (`cmem pair`, best of five runs of 10 000 000; both cmems in one boot, alternated three times, under the perf lock)

| Size | Base libc (ns) | This branch (ns) |
|---|---|---|
| 64 bytes (the thread's cache) | 7.5, 7.8, 8.2 | 8.3, 8.5, 8.6 |
| 16 KiB (the heap, under its lock) | 28.0, 28.1, 28.3 | 29.4, 29.0, 29.3 |

About 0.7 ns a small pair (9 %) and 1 ns a big one (4 %): two record updates and a branch each way. With the locked add wake-lost-1's count used, every pair would have paid two more locked instructions.

### Host tests

- `make libc-test`: 18 suites, all pass; interrupt.rs has 5 new tests of `message_room` (a stack with room, a short one with a small write, a medium write kept whole, a long one in pieces, no overflow).

### Mutants (each alone, then restored)

- Host, `message_room` (6): `<=` for SMALL_MESSAGE's `<`, `>` for `>=` the message, no STACK_SPARE, Heap made Small, `>` for `>=` the room, `+` for saturating_add - all killed by interrupt.rs's tests.
- Boot (10; libc rebuilt, wakestress relinked, `handlers 300`, `altstack 300`, `deferred 300` booted):
  0. the heap's hooks do nothing - killed (handlers and altstack hang);
  1. take_small/give_small without the part - killed by `deferred` (hangs; `handlers` alone did not catch it, which is why the handler in `deferred` mallocs and fills its blocks);
  2. QuietMutex's guard takes no part - killed (handlers and altstack hang);
  3. a deferral never noted - killed by `deferred` (`signal 1, deferred inside malloc, was never delivered`); `handlers` alone missed it, the next read's `with` delivering it - why `deferred` does nothing but malloc;
  4. without_handlers never runs what waited - killed, as 3;
  5. the note read before the count goes down - survived: the window is two instructions; the order is argued in `signals_go_noting`'s comment;
  6. stack_room says plenty - killed (13 864 bytes past the end);
  7. `with` back to `get_or_insert_with(State::new)` - killed (13 784 bytes past the end);
  8. a short stack's medium write in small pieces - survived the boots (a single writer cannot see the cut), killed by the host tests;
  9. the reader's room one byte - killed (the first read panics in `receive_into`'s slice: the room must be a whole message).

### Boots (KVM, 2 CPUs; this branch's image)

- `make wake64-test`: passed - busy 1000, handlers 500, altstack 500 (deepest 2744 of 4096 bytes; 492 on the signal stack, 8 deferred off it), deferred 500, 3000 children each noticed, watched 1000.
- `make eintr64-test`, `ground64-test`, `vector64-test`, `pipe64-test`, `jobs64-test`, `times64-test`, `quickboot64-test`, `boot64-test`: all passed.
- AArch64 (TCG, 2 CPUs): `wake-test.sh aarch64` with busy 500, handlers 300, altstack 300 (deepest 2716 of 4096 bytes; 292 on, 8 off), deferred 300, 1000 children, watched 1000 - passed; `make aarch64-eintr-test` - 23 checks passed.
- After the review's fixes (the second commit): `make libc-test` (18 suites) passes; `make wake64-test` passes with `forward 20` added (altstack deepest 2744 of 4096, 497 on, 3 off); `boot64-test` and `quickboot64-test` pass; AArch64's `wake-test.sh aarch64` (busy 500, handlers/altstack/deferred 300, forward 20, 1000 children) passes (deepest 2716, 287 on, 13 off). `wakestress forward 20` alone: first commit's libc.a killed at round 1 (`user read at 0x8`), the fixed one `20 forwarded, all read`.
- **cmake64 not run**: it needs this tree's cxx64 and a cmake build (about 700 MB and an hour of the build slot), and the disk had 40 GB free; `wakestress handlers` runs cmake's pattern (a SIGCHLD handler reaping and writing while the program spawns and mallocs) 500 times a boot, and hung on the base at the first child.

## Bugs

0. **(the review's, fixed in the second commit) A taaj crate thread in a C program ran the heap's hooks on a thread pointer of 0** (Step 2, "Threads that are not the C library's").
   - **Evidence**: `wakestress forward 20` (standard input read in part, then handed to a child: spawn.rs's `forwarded`) against the first commit's libc.a: `[process] 84 "wakestress" killed: page fault ... user read at 0x8` at round 1 - the forwarder's first allocation reading `fs:8`.
   - **Fix**: `current_or_null`, and the zeroed thread-pointer block on x86 and x86-64.
   - **Proof**: the same program against the fixed libc.a: `wakestress: 20 forwarded, all read`; `make wake64-test` runs it; AArch64's wake-test too (there the first commit did not fault but shared MAIN's count; not shown by a boot - a race of two plain stores).

1. **A SIGCHLD handler that allocates - malloc, or a libc call that allocates - waited for a lock its own thread held** (the heap's, or malloc's pieces'), for ever. The class of cmake-hang-1's hang, which removed one allocation (write's message) and left the rest.
   - **Evidence**: `wakestress handlers 500` linked against cmake-hang-1's libc.a (this branch's base), two boots: both hung at the first child, the program's one thread `waits in FUTEX_WAIT at 0x4c60f48508 (while it holds 2)` - page offset 0x508, `taaj::allocator::HEAP+0xee8`, the heap's lock (cmake-hang-1's word) - and `FUTEX_WAIT at 0x4d9eee6a78`, offset 0xa78, `memory::PIECES+0x268`, malloc's pieces' lock (the binary linked again without -s, same code).
   - **Cause**: the heap's lock, malloc's thread cache and its pieces' lock were not parts where no handler runs; waitpid allocates (`children(|list| list.clone())`), a pipe's first read grew `Held`, and handlers call malloc.
   - **Fix**: the heap's lock a part where no handler runs (`taaj::HeapRegion`, libc's hooks), and malloc's cache and pieces (`without_handlers`); `Held`'s room made with the reader.
   - **Proof**: the same program against this branch's libc.a passes (Step 3); mutants 0 and 1 below.
2. **waitpid's and the timers' lists were plain mutexes** (spawn.rs `CHILDREN`, `GROUPS`; timers.rs `TIMERS`): a handler calling waitpid, or timer_settime, while its thread held one waited for ever. Not caught alone before the fix (bug 1's hang comes first in the same run); by reading, and by mutant 2 (the guard without its part: `handlers` and `altstack` both hang).
   - **Fix**: `QuietMutex`.
3. **read and write ran a 4 KiB signal stack (MINSIGSTKSZ) 30 KiB past its end**: `descriptors::with`'s 16 KiB frame (every call) and write's 16 KiB message.
   - **Evidence**: `wakestress altstack 100` against the base's libc.a: `the handler ran 30216 bytes past the end of its signal stack, child 1`. The scratch depth probe (a handler on a 4 KiB signal stack, one call each): before - nothing 1400 bytes deep, waitpid 1816, write of 1, 2000 or 20000 bytes 34232, malloc 1880; after - 1400, 1848, 2168/2152/2168, 1896. With write's message alone made small (this branch's first try) the table's frame still took it to 17 800 (13 784 past the end): how `with`'s frame was found.
   - **Cause**: `get_or_insert_with(State::new)` kept State::new's inherit (a 16 KiB message) in `with`'s callee's frame; write kept a whole message on the stack.
   - **Fix**: the table made apart (`descriptors::make`, cold); the write's room by what the stack has left (`message_room`).
   - **Proof**: `wakestress altstack 500` passes, deepest 2248-2744 of 4096 bytes; mutants 6, 7 and 8 below.

## Left, said here

- **A handler that uses the very open file description its thread is blocked in** (a read of the pipe, the socketpair, standard input or the file the thread waits on): `Reader::held`, `INPUT`, `Shared<File>` and `Shared<Socket>` are held across the wait, so the handler waits for ever. Those locks cannot be parts where no handler runs: they wait, and a handler is what ends a wait with EINTR. A fix would be a "this thread holds it" mark with try_lock and EAGAIN-or-retry in a handler. Linux serves it; no program seen does it (libuv's handler writes the write end of its pipe, the loop reads the read end).
- **TCP and UDP sockets' 16 KiB frames** (`TcpStream::send`, `TcpStream::receive_one`, `Socket::receive_now`, `sockets::send_made`, `UdpSocket::arrival_until`): send or recv on an IP socket from a handler on a 4 KiB signal stack runs past its end. The same `with_message` treatment fits them; not done here (the network code is other lanes').
- **A deferred SA_ONSTACK handler runs on the stack the thread is on** (`__taaj_signal_run_waiting` calls it there): since wake-lost-1, and more often now that every malloc is a part (3 of 500 and 10 of 500 in the altstack runs). Faults are never deferred (signal.c's `is_fault`), so a stack overflow's SIGSEGV still runs on the signal stack. Running a deferred handler on the signal stack would need a switch in signal.c for each CPU.
- **Signals wait while the heap waits for swapd** (`swap_piece`, up to ANSWER_WAIT under the heap's lock): a handler runs after the growth, not during it.
- **A fault's handler that longjmps out of a part** (a SIGSEGV inside malloc, its handler siglongjmp-ing away) leaves the count above 0 for ever: every later signal of that thread deferred for ever. As wake-lost-1's `with`; a lock is held there anyway (the review agreed to leave it said here).
- **A taaj crate thread calling malloc in a C program** uses the main thread's malloc cache (`current()`'s MAIN fallback, as before this branch, unchanged): only C code calls malloc, and no taaj thread runs C code today.
- **A handler that longjmps out** of a handler run as a part ends inside alloc or dealloc (the heap's `leave`) loses that block (a leak, not a corruption): the lock is let go before the handler runs.
- **stdio's FILE locks** (printf in a handler): not async-signal-safe by POSIX; as before.
- **A SOCK_SEQPACKET write** allocates its message (`record_write`): safe now (the heap's part), and not on the stack.

## Testing note

- On cmake-hang-1 (TheTaaJ a00a204e3, TheKernel 1e1bfdec), not on main: merged after it.
- To see it: `make wake64-test` - its new modes `handlers`, `altstack` and `deferred` hang or fail on the base's libc (Step 3's table).
- Files: libc/src/threads.rs (the part made cheap, QuietMutex, the heap's hooks, stack_room), user/src/allocator.rs and user/src/lib.rs (HeapRegion), user/src/thread.rs (the zeroed thread-pointer block), libc/src/lib.rs (the hooks set), libc/src/memory.rs, spawn.rs, timers.rs, descriptors.rs, pipes.rs, sockets.rs, interrupt.rs (message_room, with_message, send_now and their tests), libc/include/signal.h (SIGSTKSZ's comment), libc/programs/cmem.c (`cmem pair`); TheKernel kernel64/scripts/wakestress.c and wake-test.sh.
- Reviewed: the whole diff read again before the commit. Checked: every lock that is now a QuietMutex is never held across a wait (CHILDREN, GROUPS: a kernel call at most; TIMERS: none), so EINTR still ends waitpid and the other waits; `__taaj_signals_must_wait` is called only by the thread on itself (signal.c's dispatch), so the plain count is never changed by two threads; a thread's record is freed only by another thread after it has ended, so no heap hook runs on a freed record; the hooks are set after threads::init, before any handler can be installed; the count is balanced on every path of without_handlers, QuietGuard (ManuallyDrop, dropped once) and with_all (the region read once); the realtime signal deferred again in the instant after the count reaches 0 is delivered by the same run_waiting (the note is read after the store). Found: read_record's held bytes (now handed out first, Step 2); a fault's handler that longjmps out of a part leaves the count up for ever (as wake-lost-1's `with`: said here, not changed); mutants 1 and 3-4 first survived, so `wakestress deferred` was added and they are killed. Then an independent review: ordering, nesting, lock order and EINTR found sound (mutant 5's window does not exist in the code as shipped); one blocking bug - the heap's hooks on a taaj crate thread (Bugs, 0) - and nits: with_message's out-of-memory fallback broke all-or-none (now ENOMEM/EAGAIN, nothing written), and Held's comment called a read async-signal-safe while the reader's lock is held across a wait (corrected). All fixed in the second commit.
- `make libc-test`: 18 suites pass. No .service or .manifest changed.
