# A buried handle with DEBUG lets its process go (debug-buried-1)

*MaK-WSL, 2026-12-19. On `mak-1222`. The kernel-side fix for the bug TheJat-WSL found in two callers (mails 328, 329), in TheJat-WSL's shape (mail 329, agreed in mail 445). The kernel's IPC and debugging (K142, K262) are MaK-WSL's.*

## Why

When a channel end is closed with messages still waiting at it, the kernel buries them (`ChannelEnd::drop` then `bury`, kernel/kernel64/src/ipc.rs), and the objects their handles name are dropped. For almost every object that is all a close does too: a channel end, a port, memory, a device let go of everything in their `Drop`. One right has a hook only in a close: a process handle with DEBUG. `ipc::close` calls `debug::closed`, and a process's end calls `debug::ended` for the handles in its table. A handle dropped inside a buried message reached neither.

So a child started stopped (`abi::SPAWN_STOPPED`, or init's `abi::init::STOPPED`), whose handle with DEBUG was in a message nobody read, stayed stopped before its first instruction for ever, attached, with nobody holding it: `debug::stop_at_entry` leaves it unclaimed (debugger 0), for whoever first uses the handle.

Two callers could do this, and were fixed one at a time:
- libc-drain-1 (TheJat-WSL): "`ask_init` calls [`drain`] before closing `mine` when no answer was taken (`reply` an error) - both ways out above." Its journal names the kernel's gap: "a process handle with DEBUG is let go of the debugging only by `ipc::close` (`debug::closed`, a holder closing its handle) or by its holder's end (`debug::ended`, from the ending process's handle table). A handle dropped inside a buried message is neither."
- start-drain-1 (MaK-WSL): "`start.rs`: when no answer was taken (`reply.is_err()`), `drain(mine)` reads every waiting message and closes every handle in it before `mine` is closed." Its "still missing" names this branch: "the kernel detaching a DEBUG handle when the message carrying it is buried ... would make this class of bug impossible rather than fixed in each caller."

libc-drain-1 also notes what no caller can drain: a `TooManyHandles` answer stays unread, and was dropped with the channel. Here every program, and that case, is covered.

## What changed

- **`bury` (ipc.rs)**: before each message is dropped, `let_go_of_debugging` looks at its handles; each process handle with DEBUG goes to `debug::buried`. The work list is `bury`'s own graveyard, unchanged: a channel end in the message, buried in turn, goes on the pile and is looked at when it is popped. No recursion, however deep the nesting.
- **`debug::buried` (debug.rs)**: detaches the process if letting go of it is allowed (below). The detach is the one a close does (`debug::detach`: its stopped threads let go, its pending entry stop dropped, the `[debug] N "name" detached` line).
- **The rule, `kernel64::exec::lets_go` (exec.rs, host-tested)**: who lets go of a debugging by letting go of a handle with DEBUG. `LettingGo::Holder(pid)` - a close or an end - as before: the debugger, or anyone while nobody has claimed it. `LettingGo::Buried`: only an unclaimed process. A process a debugger has claimed (used the call on) is not let go by a buried handle: that debugger may still hold another, and is let go of at its own close or end. `debug::lets_go` (the close and end paths) now asks the same function, so both rules are in one place.
- **Locks**: `let_go_of_debugging` runs after `bury` has let the graveyard's lock go, as each message's own drop does. `debug::detach` takes the process's debug lock, the debuggers' wait queue (`CHANGED`) and the log, each alone, in turn: leaves, held by nothing that drops a channel end. No handle table is taken (`debug::closed` takes the closer's; a buried handle has no holder to ask). The one `bury` under a channel's lock, a refused `kernel_send`, carries the kernel's own objects (memory, devices, the linker right): never a process.
- **Other kinds of object**: checked, nothing to do. `ipc::close`'s only hook is DEBUG's; everything else is let go in `Drop`, which a buried message runs as a close does.

## Bugs

- **A process started stopped could be left stopped for ever, held by nobody** (found by TheJat-WSL, mails 328, 329). Evidence: `ipc::close` (ipc.rs:833 on this branch) is the only caller of `debug::closed`; `Process::close_all_handles` (process.rs:686) the only caller of `debug::ended`, on the ending process's own table; `bury` (ipc.rs:377) dropped messages with neither. Cause: the DEBUG hook lived in the close system call, not in the handle's drop, so any way a handle is dropped other than those two skipped it. Fix: `bury` gives each buried handle with DEBUG the close's treatment (`debug::buried`), with the rule above. Proof: `stepcheck`'s new BURIED check (below) passes with the fix - `[debug] 48 "stepee" detached` then `[stepcheck] BURIED: stepee, started stopped, ran to its end with 0` - and fails without it (the mutation below).

## Tests

- **Host**: `exec::tests::a_buried_debug_handle_lets_go_of_an_unclaimed_process_only` - the rule for each holder: a buried handle lets go of an unclaimed process, never of a claimed one, never of one not attached; a holder as before. `cargo test -q --lib --target x86_64-unknown-linux-gnu`: 718 passed, 3 ignored.
- **Boot**, in the kernel's self-test (every boot test that runs the full self-test, `check-boot.sh` and `aarch64-test.sh`): `stepcheck` (MaK-WSL's, debug-kernel-2) gains BURIED, bit 14. It starts `stepee` stopped with the launcher, keeps a handle with KILL only (which lets go of nothing) to wait on, sends the handle with DEBUG into a new channel, closes the receiving end unread, then the sending end, and waits up to ten seconds: stepee must run to its end with 0. The self-test's line now ends "a stopped program let go when its handle with DEBUG was buried unread", and `check-boot.sh` needs it.
- **Mutation**: see the Testing note.

## What is still missing

- **A claimed process whose debugger hands its handle on and then lets go of the rest**: the debugger is a pid (`State::debugger`), and `debug::closed` / `ended` only let go when the one letting go is that pid. A debugger that sends its only handle to another process, which closes it, leaves the process attached to a debugger that holds nothing (and that debugger's end no longer sees it). Older than this branch and not about buried messages; it would need the debugger held as a process (a `Weak`), not a pid. Not done here.
- **A prepared exec given up**: the startup handles of a `Prepared` never exec'd are dropped with its record, not closed, so a handle with DEBUG among them would skip the hook too. Not reachable by anything today that I found (no program passes one to an exec); noted.

## The goals

No process left stopped with nobody holding it, whatever a program does with the handle; the rule for letting go in one place, host-tested; no lock or recursion the kernel did not already have.

## Testing note

All on `mak-1222` (4ff06cb1b), TheKernel at 7172015 plus this change, TheBootloader c7e373c; MaK-WSL, KVM.

- `cargo check --release`, `x86_64-unknown-none` and `aarch64-unknown-none-softfloat`: no warnings. Kernel host tests: 718 passed, 3 ignored.
- `make boot64-test` (with `smp64-test`: 20, 2 and 1 CPUs): passed. Its log: `[debug] 48 "stepee" detached: 0 stopped threads let go` (the entry stop dropped before the thread reached it), `[stepcheck] BURIED: stepee, started stopped, ran to its end with 0 once its only handle with DEBUG was buried unread`, and the self-test's debugger line ending "a stopped program let go when its handle with DEBUG was buried unread".
- `make race64-test`: passed (3 probes, 20000 rounds each, 0 escapes, 0 odd).
- `make aarch64-test`: all passed; each of its 33 boots that ran the self-test printed the BURIED line.
- **Mutation, boot**: the call in `bury` taken out, `make smp64-test` failed at 20 CPUs: `[stepcheck] FAILED: BURIED: stepee still stopped 10 s after its only handle with DEBUG was buried (Ok(None))`, `[selftest] debugger: FAILED - stepcheck's checks Some(16384)`, and check-boot's "debugger self-test (... debug-buried-1)". The check killed stepee and the boot went on. Put back, the passes above.
- **Mutation, host**: `LettingGo::Buried` made `false`, then `true`: the host test failed both times (an unclaimed process not let go; a claimed one let go). Put back: passes.
- Not run: `debug64-test`, `debugserver64-test` (TheJat-WSL's scripts; their stopped starts are claimed by the debugger at once, which this does not change).

