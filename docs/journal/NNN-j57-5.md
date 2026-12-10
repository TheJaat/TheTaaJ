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

### The boot test (`cexec`, in the C programs' test)

- `libc/programs/cexec.c`, with `user/manifests/cexec.manifest` (files and init).
- It makes a pipe and marks its read end close-on-exec, blocks SIGUSR1 and ignores SIGUSR2.
- It tries `execv("/no-such-program")`: the result must be -1 with ENOENT, and everything as it was (both ends open, the mask, the ignored signal, the pid).
- It then execs itself as `cexec after PID READ WRITE CHECKS FAILED`. The new program checks:
  - the same pid;
  - the close-on-exec end closed (EBADF);
  - the other end open;
  - SIGUSR1 still blocked and SIGUSR2 still ignored (`raise` of it returns).
- It prints "cexec: N checks, all passed", which `EXPECT_C` waits for. `cexec` is added to `C_PROGRAMS` and typed in `C_KEYS` after `clib smash`.
- docs/c-programs.md now describes the exec, and clib.c's comment points to cexec.

## Bugs

None found in this step. While writing it I found one risk and avoided it: calling into signal.c from `_start` before `stack::init` would have run a C function across the stack guard's change, so the call comes after it.

## How I checked it

- `cargo test` in `kernel/abi`: 64 pass, among them the two exec-order tests above.
- `cargo test --lib` in `kernel/kernel64`: 344 pass.
- The kernel checks for x86_64 and AArch64 with no warnings (with empty program stand-ins, removed afterwards).
- libc's Rust part builds for x86_64 and AArch64. `make cprogs64 C_PROGRAMS=cexec` builds libc.a and links cexec (`signal.c` with the project's `-Wall -Wextra -Werror`).
- `init` builds for x86_64 and AArch64; `shell` builds with the new manifest.
- **Not boot-tested:** the C programs' test now runs cexec. Boot tests: for the night: boot64 (the C programs, cexec among them), spawn64, services64, signals, debug-test.

## Not done

- **POSIX keeps blocked pending signals across an exec;** here, under Track A's rule (j57-4), a carried pending bit is decided by the new program's handlers, which are none. So a blocked SIGTERM pending at the exec ends the new program. There is also a short window between the swap and `_start`'s `__taaj_signal_inherit` in which a signal blocked by the old program does its default. Both could be closed by having the kernel keep bits pending (not delivered) while the new record has no handler entry yet. That is a question for Track A.
- **`fork`** is still ENOSYS.
- **A keyboard as standard input** is still not handed on by an exec (as by `posix_spawn`). The new program starts with no input, as entry 100's did.
- **The J57 row in docs/items/thejat-vm.md** is TheJat-VM's table: it is theirs to mark done.
- **At merge with Track D's `debug-init-stopped`:** both add a Run flag (0x08 STOPPED, 0x04 EXEC); `Run::what()` must mask both.

## For the coordinator

- Merge after `j57-4`. TheKernel: `j57-5`.
- Changes the C programs' boot test (`C_PROGRAMS`, `C_KEYS`, `EXPECT_C`): one new program on the disk, typed after `clib smash`.
- Every libc exec now goes through init's EXEC path. `posix_spawn`, `system` and `popen` are unchanged apart from a `false` argument.

## Testing note

- `cargo test` in `kernel/abi`: 64 pass (the exec order: close-on-exec by the swap, a failed exec leaves the caller whole). `cargo test --lib` in `kernel/kernel64`: 344 pass. The kernel checks for x86_64 and AArch64. libc, init and the shell build for both. Boot tests: for the night (boot64's C programs now run cexec).
