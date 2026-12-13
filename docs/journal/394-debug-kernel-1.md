# The debugger's kernel side, 1: stable thread ids, a thread list, start stopped, detach (debug-kernel-1)

*Journal entry #394 · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-10. From `main`. Development only that night: built and host-tested, not booted.*

## Why

TheJat-WSL's `debug-server-1` (K262) speaks gdb's remote protocol over the debugging call (`process_debug`, K142). In their mailbox 23 they asked the kernel for four things:
- hardware single-step;
- thread ids that last from stop to stop, and a call to list a process's threads;
- starting a program stopped at its entry;
- hardware breakpoints and watchpoints.

The design went to the coordinator first and was agreed, with four conditions. The op numbers and `SPAWN_STOPPED` were announced in mailbox 138 before any code. This branch has the first two of the four, as agreed. Single-step and hardware breakpoints are `debug-kernel-2`.

## What was done

**Thread ids** (`kernel64/src/debug.rs`, `abi/src/debug.rs`):
- A stopped thread is named by its kernel thread id: the number `WAIT` returns, and that `GET_REGISTERS` and `SET_REGISTERS` take.
- Before, it was a counter that grew at each stop, so the same thread had a new number every time.
- Thread ids only grow (`threads.rs`'s `next_id`), so an id is never another thread's.
- `Stop` keeps its three words, so nothing else in the ABI changes.

**`op::THREADS` (8):**
- Writes up to `c` of the process's thread ids at `b`, as u64s, and returns how many threads it has.
- The ids are the ones `WAIT` gives, whether the threads are stopped or running.

**Start stopped:**
- `abi::SPAWN_STOPPED = 1 << 63`, set in the handle count of `process_spawn`, or of `process_spawn_image`'s request.
- Its first thread waits before its first instruction (`debug::entry`, called by `process::start`'s thread before `enter_user`). It stops with `reason::ENTRY` (4) and the entry address.
- **Its registers there:** the starting ones (pc, stack, the two argument registers, the flags).
- **What a change to them can do:** only the pc, the stack pointer and the two argument registers count, and only user addresses. That is all a program's start is given.
- **Killed while it waits:** it ends there, before running anything.
- **A kernel without this change:** it refuses the count, because it is above `SPAWN_HANDLES_MAX`. So a debugger asking an old kernel gets a clean InvalidArgument.

**Detach** (the coordinator's condition 1):
- **Who the debugger is:** whoever last used the call on the process (`State::debugger`, a pid). A process started stopped has its starter as its debugger.
- **When it detaches:**
  - when that debugger closes its last handle with DEBUG to the process (`ipc::close` → `debug::closed`, which checks the debugger's table with the new `CapTable::any`);
  - when the debugger ends (`close_all_handles` → `debug::ended`).
- **What detaching does:**
  - stopped threads go on, with the registers the debugger gave them;
  - no thread stops any more;
  - a breakpoint left in the code is passed over, as in a process never debugged.
- The kernel says so: `[debug] PID "NAME" detached: N stopped threads let go`.
- `debug::detach` is public, so Track B's exec (J57) can call it.
- `debug-kernel-2` adds clearing the hardware slots and the step flags to the same function.

**`debug`** (`user/src/bin/debug.rs`):
- `threads` lists the ids.
- `detach` keeps a handle with only KILL, then closes the one with DEBUG.
- A stop at the entry is reported as such.

**`debug-test`:**
- The three stops must name the same thread, by the id the first gave.
- `threads` must list that one id.
- `detach` must make the kernel let the stopped thread go.
- `quit` still ends the program, through the KILL handle.

## Bugs

None found in this step.

## Risks (known only by booting)

- **Start stopped can't be tried by a program yet.** Programs are started through init (`taaj::start`'s `Run` request), and init has no kind bit for it. That bit is TheJat-WSL's to add; asked in mailbox 138.
  - Until then, only a program holding a launcher can use `SPAWN_STOPPED`: init and keeper.
  - `debug-test` does not cover it.
- **Ending the debugger without closing:** the "debugger ends" path is not in a boot test. `debug-test` exercises the close path; both end in the same `detach`.
- **Breakpoints after detach:** a breakpoint the debugger left in the code is passed over after detach, but its bytes stay in the program's code. This is as before for a process never attached. Whether the instruction under it then runs correctly depends on the CPU's breakpoint handling (unchanged here).
- **`debugserver`** (TheJat-WSL's, not merged) used the old counter as a thread number. The new numbers are larger; it should take them as gdb's thread ids as they are.

## Testing note

- Builds: `make kernel64 kernel-aarch64` (all programs, both CPUs).
- `make unsafe-check`: clean.
- The kernel's host tests: 334 passed, the new `CapTable::any` test among them.
- The ABI's host tests: 62 passed.
- `sh -n` on `debug-test.sh`: the syntax is fine.
- **For the night:** `debug-test` (in `make test64`). Also `boot64-test` and `aarch64-test`: process start and handle close are on every program's path.
