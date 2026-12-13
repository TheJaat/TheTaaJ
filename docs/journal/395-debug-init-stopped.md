# Starting a program stopped through init, and the debugger-ends test (debug-init-stopped)

*Journal entry #395 · MaK-WSL/boot (a track of the MaK-WSL/sched session), 2026-12-10. On top of `debug-kernel-1`. Development only that night: built and host-tested, not booted.*

## Why

`debug-kernel-1` gave the kernel `abi::SPAWN_STOPPED`, but programs are started by init, and init had no way to be asked for it. TheJat-WSL said in mailbox 25 that init is MaK-WSL's, so the coordinator asked this lane to add the bit:
- only for an asker that holds the DEBUG right over what it starts;
- host-tested;
- with its value posted in the mailbox.

TheJat-WSL then adds `stopped: bool` to `taaj::start`'s `Given` for their `debug-server-2`.

The coordinator also asked for the other detach path in a boot test: a debugger that ends, rather than closing its handle.

## What was done

**`abi::init::STOPPED = 0x08`**, a new bit in a `Run` request's kind (`abi/src/lib.rs`):
- It is a bit no other kind uses: `what()` and `decode` mask it out.
- `Run::stopped()` reads it.

**init** (`user/src/bin/init.rs`):
- A `Run` with STOPPED starts the program with `SPAWN_STOPPED`.
- **Only with REPLY,** the asker's own reply channel. The process handle, which carries DEBUG, goes back there and nowhere else, so the asker is the one holding the right over what it started.
- **Without REPLY** it is refused: "error: a program started stopped needs a reply channel of its own".
- init says "..., stopped at its entry" in its "started" line.
- **If the reply can't be sent** (the asker gone), init now closes the process handle instead of keeping it. A stopped program then goes on, because its debugging was let go.

**`taaj::spawn_from`** (`user/src/lib.rs`):
- `spawn` and `spawn_image` in one, with a `stopped` flag that sets `SPAWN_STOPPED` in the handle count.
- `spawn` and `spawn_image` are unchanged for their callers.

**Who the debugger is, for a program started stopped** (`kernel64/src/debug.rs`):
- No one, until a holder of a DEBUG handle uses the call. The starter (init) passes the handle on, so it must not count as the debugger.
- **While it is unclaimed,** whoever lets go of a handle with DEBUG to it (closes it, or ends) detaches it, so it can't be left stopped forever.
- **For that, a process's end now needs the rights of each handle,** not just the objects: `CapTable::take_all_with_rights`, used by `close_all_handles`.

**`debug-test`, the second detach path:**
- `debug forever for 500`, with `forever`'s new mode `for TICKS` (spins that long, then exits with 0).
- `stop` puts it in the stopped state, then Ctrl+C ends `debug` itself.
- The kernel must say it detached the second `forever`, letting its stopped thread go.
- That `forever` must then run to its end: "exited with code 0".

## Bugs

None found in this step. One hole was closed before it could happen: init kept a process handle whose reply could not be sent. A program started stopped would then have stayed stopped forever.

## Risks (known only by booting)

- **No boot here starts a program stopped through init.** The `debug` program starts through `taaj::start`, which gets the `stopped` flag from TheJat-WSL (`debug-server-2`). Their test covers it, and `debug-kernel-2` adds a kernel check that uses `SPAWN_STOPPED` directly.
- **Ctrl+C in `debug-test`** relies on the shell ending the program in the foreground (`debug`) with SIGINT, as `EXPECT_KILL` shows for `forever`.

## Testing note

- `make user64 user-aarch64`: builds.
- `cargo check` of both kernels: clean.
- The kernel's host tests: 334 passed.
- The ABI's host tests: 63 passed, the new `a_stopped_run_is_still_what_it_starts_and_says_so` among them.
- `sh -n` on `debug-test.sh`: the syntax is fine.
- **For the night:** `debug-test`, and `boot64-test` and `aarch64-test` (init's run path, and every process's end).
