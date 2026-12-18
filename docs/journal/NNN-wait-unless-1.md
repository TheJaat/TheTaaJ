# The object wait, unless a word has moved: for ppoll and pselect (wait-unless-1)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-18 (TheJat-WSL's mail 283, option 2; announced in mail 382). On `full-1219` (TheTaaJ c76c33153, TheKernel 75a395c), where calls 98-100 are; its shape agreed by TheJat-WSL in mail 288.*

## Why

`ppoll` and `pselect` promise that a signal let in by their mask is never waited through. libc's `signal.c` (TheJat-WSL's) sets the mask, looks at the thread's count of handlers run (`handled`), and then waits with `poll()`/`select()`: two steps. A handler that runs between the look and the wait leaves the wait to its whole timeout, or for ever with none. libc cannot close that gap alone: something has to compare in the same step as the wait begins. sigsuspend had the same gap, closed by a futex wait on `handled` (TheJat-WSL's clib-chld-wait-1, after mail 379). The object wait had no such compare.

## What changed

- **`abi::call::OBJECT_WAIT_UNLESS` = 101** (`kernel/abi`), with `abi::wait_unless`'s three request words: the deadline in nanoseconds (0 for none), a u32's address, and the value it should hold. `LAST` moves to it.
- **`ipc::object_wait_unless`** (`kernel64/src/ipc.rs`) reads the entries, then the u32 once. If it no longer holds the value, the call returns **`Changed`** at once, whatever is ready. Otherwise it waits exactly as `OBJECT_WAIT_FOR_NS`, whose entry reading is now `wait_entries`, shared by both.
- **Why one read is exact:** the word is the thread's own count of handlers run, and a handler runs only on that thread's way back to user mode. While the thread is inside the call, the word cannot move. A handler run before the call shows up as the word moved; a signal during the wait ends it with `Interrupted`, as any wait does. So no user memory is read under the wait queues' locks, and the wait's body is unchanged.
- **`taaj::object_wait_unless_ns`**: the call for programs (libc's ppoll/pselect side is TheJat-WSL's, in signal.c, after this).
- **No entries is allowed here** (TheJat-WSL's mail 288): `ppoll` with no descriptors waits for a signal or its time only. A caught signal wakes each of the process's threads itself (`decide_signal`), with or without a queue, so the wait ends `Interrupted`. `OBJECT_WAIT_FOR_NS` still refuses a count of 0, as it always has.
- **fuzz:** the call joins its list of waits (`WAITING`, 17 → 18). `NUMBERS` is already 108 on full-1219 (TheJat-WSL's c76c33153), past `LAST + 4` with LAST = 101.

## Bugs

One in this branch's first test round (62), found before any push: fuzz's `WAITING` is an array of a fixed length, `[u64; 17]`, and the new call made it 18 entries, so `user` did not build and all four tests failed at once. My check before the round had cut cargo's output to its first lines, and older warnings filled them, so the error was not seen. **Fixed:** the length is 18; the build is now checked by cargo's exit status. **Proof:** round 62 again, below.

Review:
- the word is read after the entries, so a bad entry pointer is refused whatever the word holds;
- the address must be 4-aligned and the value below 2^32 (InvalidArgument);
- an unmapped word gives the copy's error, never a wait;
- the word is read in the CPU's own byte order, as the program wrote it.

On the way, a warning in hwcap-1's `kernel64/src/hwcap.rs:28` (an `unsafe` around `__cpuid` that this Rust no longer needs): hwcap-1 is in full-1219, so its fix goes to full-1219-fix-1.

## Tests

- abi's host tests: 91 pass, including the one that keeps `LAST` the highest call.
- `cargo check` of the kernel for x86_64 and AArch64; clippy of threadcheck and fuzz: no warning of their own.
- **threadcheck's `wait_unless`**:
  - a word in place with nothing ready waits to the deadline;
  - a moved word ends the wait at once, even with no deadline, and wins over a ready channel;
  - a word in place with a message ready gives its index;
  - an unaligned word, a value past u32 and an unmapped word are refused;
  - no entries: a wait to the deadline (and no sooner), and Changed at once when the word moved.

  `thread-test.sh` (TheJat-WSL's) runs threadcheck. A failed case stops it before the lines that script already requires, so the test fails without a script change; a line for the new output is offered to TheJat-WSL.
- Round 62 below.

## Testing note

Round 62 (the branch before mail 288's change, on full-1219's first head): thread64-test, aarch64-thread-test, fuzz64-test and boot64-test passed, threadcheck printing every case. Round 66, the branch as pushed (no entries allowed, on c76c33153): thread64-test, aarch64-thread-test and fuzz64-test passed (fuzz: 100 children, 95 made all their calls, 4 killed for breaking a rule, 1 stopped at 2 s); threadcheck printed its line with the no-entries case. Still to do before a merge: a full test64.
