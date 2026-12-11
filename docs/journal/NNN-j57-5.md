# Exec that keeps the pid, step 5: init, libc and a boot test (j57-5)

*Journal entry #NNN · MaK-WSL/sched (Track B), 2026-12-11. On `j57-4`. Boot tests: for the night.*

## Why

J57's last step: programs can now use the exec of j57-3 and j57-4. Until now, libc's `exec*` (entry 100) started the program as a child, waited for it and passed on its exit code. The process ID changed, the caller stayed in memory, and signals sent to it never reached the new program. Now the program is replaced and keeps its pid. The coordinator added two rules for this step, both host-tested:
- close-on-exec handles are closed by the swap, not by libc afterwards;
- an exec that fails leaves the caller exactly as it was.

## What it is

### The order of the steps (`abi::exec`)

- `abi::exec::exec` runs the three steps of `Steps` in order, and libc's `exec` is that function, over the real calls:
  1. **`hand_down`:** copies of what the new program gets (`standard_for`, as for `posix_spawn`): every descriptor not marked close-on-exec, and standard input when it can be handed on. Nothing of the caller's own is touched.
  2. **`prepare`:** the file read and init asked (`start`, `ask_init`, with the exec flag). The copies go with the request, or are closed if it fails.
  3. **`exec`:** PROCESS_EXEC with the signal mask. It returns only if refused, and the prepared record is gone either way.
- **The first rule:** the caller's own handles, the close-on-exec ones among them, are closed by the kernel at the swap, all at once (`close_all_handles`, j57-4). libc closes none of them.
- **The second rule:** every step before the swap works on copies, and each step that fails closes only what it made. So -1 comes back with the descriptors, the mask and the memory untouched.
- The host tests run the same `exec` on a model handle table that checks both rules: `close_on_exec_handles_are_closed_by_the_swap_not_by_libc`, and `a_failed_exec_leaves_the_caller_as_it_was`, which fails each of the three steps in turn.

### PROCESS_EXEC takes the handle (kernel, a change to j57-4)

- Once the handle is a Prepared, the call takes it whatever happens. If the exec is refused (AccessDenied) or cannot begin (Interrupted), the prepared record is given up.
- Why: libc then never closes a handle number after the call. Another of its threads could have been given that number meanwhile, and libc would close the wrong handle.
- Any other handle is WrongType and is left alone.
- The call docs (`abi::call::PROCESS_PREPARE`, `PROCESS_EXEC`) now say all this, the ticket included.

### init (`abi::init::EXEC = 0x04`)

- A Run with EXEC carries one more handle, the asker's ticket, last before the reply's channel.
- Init does everything it does for a start (the arguments' and directory's channels, the startup handles cut down to their use, the log right), then calls `taaj::prepare_exec` instead of `spawn_image`/`spawn`, and replies "ok" with the prepared handle.
- It lets go of the ticket whatever happens.
- It logs "[init] prepared an exec of NAME for a program".
- Bit 0x04: 0x08 is Track D's STOPPED (branch `debug-init-stopped`). The kinds, BUILT_IN and IMAGE, keep the bits below it. Claimed in the mailbox (entry 158).

### The runtime (`taaj`)

- `exec_ticket()` is PROCESS_PREPARE with no arguments.
- `prepare_exec(launcher, image, name, handles, argument, ticket)` is init's half.
- `process_exec(prepared, blocked) -> Error` returns only if the exec failed.

### libc

- **`exec`** (`execv`, `execve`, `execvp`, `execvpe`): the steps above.
  - The mask comes from signal.c (`__taaj_signal_blocked`).
  - Errors: as `posix_spawn`'s for the first two steps (ENOENT, ENOEXEC, EPERM without "init", ...). From PROCESS_EXEC, EINTR if the process is ending or another thread exec'd first, ENOMEM, otherwise EIO.
- **`_start`:** with `abi::startup::EXEC` set, it reads the two words the kernel left at the top of its stack and calls `__taaj_signal_inherit(mask, ignored)` (signal.c). That sets SIG_IGN for the ignored signals and the mask, then tells the kernel. It runs after the stack protector's guard is set (signal.c is C) and before constructors and `main`.
- **`abi::startup::EXEC`'s doc** now says where the words are: `EXEC_WORDS` below the page boundary above the entry stack pointer.

### Signals across the exec, as POSIX says (the coordinator's decision)

The coordinator answered this step's question: follow POSIX, in the kernel.
1. **The mask from the swap.** The new record holds the old program's mask (`signals_held`, never SIGKILL) from the moment of the swap. Before this, the mask only reached the new program when `_start` ran, which left a window. The stack words stay, so that libc knows its state. The hold ends when the program first says where its signals go (SIGNAL_SETUP with an entry). From then on, libc keeps the mask, as for any program: what it blocks it catches, and keeps in its own pending set.
2. **Blocked pending signals stay pending.** That covers the kernel's own pending bits, signals sent during the window, and **libc's own pending set** (signals that were blocked when they came, which libc keeps in user memory and an exec would lose). That set is PROCESS_EXEC's new third argument, `kept` (`__taaj_signal_kept`), decided at the swap with the rest. Unblocked pending signals take their default at the swap, as before: an end, or dropped. An ignored signal is dropped even if blocked.
3. **Never a jump to an entry of 0.** `take_signal` gives a signal that becomes deliverable while the record has no entry its default action at that moment: the end on this way back, or nothing.
4. **`signal_waiting`** counts only deliverable signals, so a held one does not cut every wait short.

The rules are pure functions in `kernel64::exec` (`decide` with `held`, `deliverable`, `take`), used by `decide_signal`, `take_signal` and `signal_waiting`. Three host tests run a model record through an exec:
- `a_blocked_signal_survives_an_exec_and_comes_once_unblocked_with_a_handler`: a blocked SIGTERM is kept; it is held while there is no entry; a second one is not an end; after setup it is delivered once.
- `an_unblocked_signal_with_no_handler_ends_or_is_dropped_at_the_exec`: SIGTERM ends the program; SIGCHLD is dropped; an ignored and blocked signal is dropped.
- `a_signal_is_never_delivered_to_an_entry_of_0`.

### The boot test (`cexec`, in the C programs' test)

- `libc/programs/cexec.c`, with `user/manifests/cexec.manifest` (files and init).
- It makes a pipe and marks its read end close-on-exec, blocks SIGUSR1 and raises it (so it is pending in libc), and ignores SIGUSR2.
- It tries `execv("/no-such-program")`: the result must be -1 with ENOENT, and everything as it was (both ends open, the mask, the ignored signal, the pid).
- It then execs itself as `cexec after PID READ WRITE CHECKS FAILED`. The new program checks:
  - the same pid;
  - the close-on-exec end closed (EBADF);
  - the other end open;
  - SIGUSR1 still blocked and SIGUSR2 still ignored (`raise` of it returns);
  - SIGUSR1 still pending (`sigpending`). Once a handler is set and it is unblocked, it is delivered exactly once, and nothing is left pending.
- It prints "cexec: N checks, all passed", which `EXPECT_C` waits for. `cexec` is added to `C_PROGRAMS` and typed in `C_KEYS` after `clib smash`.
- docs/c-programs.md now describes the exec, and clib.c's comment points to cexec.

## Bugs

None found in this step. While writing it I found one risk and avoided it: calling into signal.c from `_start` before `stack::init` would have run a C function across the stack guard's change, so the call comes after it.

## How I checked it

- `cargo test` in `kernel/abi`: 64 pass, among them the two exec-order tests above.
- `cargo test --lib` in `kernel/kernel64`: 347 pass, among them the three signal tests above.
- The kernel checks for x86_64 and AArch64 with no warnings (with empty program stand-ins, removed afterwards).
- libc's Rust part builds for x86_64 and AArch64. `make cprogs64 C_PROGRAMS=cexec` builds libc.a and links cexec (`signal.c` with the project's `-Wall -Wextra -Werror`).
- `init` builds for x86_64 and AArch64; `shell` builds with the new manifest.
- **Not boot-tested:** the C programs' test now runs cexec. Boot tests: for the night: boot64 (the C programs, cexec among them), spawn64, services64, signals, debug-test.

## Not done

- **`fork`** is still ENOSYS.
- **A keyboard as standard input** is still not handed on by an exec (as by `posix_spawn`). The new program starts with no input, as entry 100's did.
- **The J57 row in docs/items/thejat-vm.md** is TheJat-VM's table: it is theirs to mark done.
- **At merge with Track D's `debug-init-stopped`:** both add a Run flag (0x08 STOPPED, 0x04 EXEC); `Run::what()` must mask both.

## For the coordinator

- Merge after `j57-4`. TheKernel: `j57-5`.
- Changes the C programs' boot test (`C_PROGRAMS`, `C_KEYS`, `EXPECT_C`): one new program on the disk, typed after `clib smash`.
- PROCESS_EXEC now takes three arguments (`prepared, blocked, kept`); nothing else calls it yet.
- Every libc exec now goes through init's EXEC path. `posix_spawn`, `system` and `popen` are unchanged apart from a `false` argument.
- **With Track A's `sched-23` (robust mutexes, TheKernel 1bb2fe4, on sched-7):** POSIX releases a thread's robust mutexes at an exec as at its end. Whichever of j57-5 and sched-23 merges second adds two calls to `crate::futex::release_robust()` in kernel64/src/process.rs, each while the old program's address space is still there:
  1. In `exec`, step 3, as the first line after the `threads::join` loop and **before `old.close_all_handles();`**: the exec'ing thread's own list.
  2. In `stop_if_killed`, the exec-stopping branch (`let leaving = current().filter(|process| process.exec_stopping ...)`): **first inside the `.map(|process| { ... })` closure, before `process.threads.lock().retain(...)`**. That covers each of the old program's other threads as it leaves; the exec joins them before step 3, so all are released before the swap.

  Both run on the dying thread itself, in the old address space, which is torn down only when the record's last thread is reaped (`thread_reaped`, j57-4), so the list's memory is there. `release_robust` runs once per thread (it takes the list), so a thread that also passes `end_current` later is not released twice.

## Testing note

- `cargo test` in `kernel/abi`: 64 pass (the exec order: close-on-exec by the swap, a failed exec leaves the caller whole). `cargo test --lib` in `kernel/kernel64`: 347 pass (signals across the exec: a blocked one kept and delivered once, an unblocked one ends or is dropped, never an entry of 0). The kernel checks for x86_64 and AArch64. libc, init and the shell build for both. Boot tests: for the night (boot64's C programs now run cexec).
