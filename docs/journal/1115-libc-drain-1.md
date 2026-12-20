# libc-drain-1: libc's `ask_init` takes init's answer left at its answer channel, and closes the handle it carries, before closing the channel - a child started stopped is no longer left stopped for ever

*Journal entry #1115 · TheJat-WSL, 2026-12-19. On mak-1222 (7017f0010); TheKernel unchanged.*

## Why

`ask_init` (libc/src/spawn.rs: every `posix_spawn`, `system`, `popen`) asks init on the shared channel and waits for the answer at `mine`, a channel of its own. On two ways out it closed `mine` without having read the answer:

- `call_reply` failed after the request was sent, with an error other than `Interrupted` (the arm `Err(failed) => Err(failed.error)`);
- `call_reply` was interrupted, and the `receive` at `mine` that follows failed.

The errors that get there with an answer waiting are the ones that leave it in the queue: `BufferTooSmall` (an answer longer than `answer`'s 128 bytes, or with more than one handle: call-reply-1's tests show the answer kept for a bigger buffer) and `TooManyHandles` (no room in the program's table for the answer's handle; the kernel checks before it takes the message). `receive` restarts itself after a signal, so a second `Interrupted` cannot.

What is lost then depends on what the answer carries. The kernel does not leak it: `ChannelEnd::drop` (kernel/kernel64/src/ipc.rs) buries the unread messages, and the objects their handles name are dropped. But a process handle with DEBUG is let go of the debugging only by `ipc::close` (`debug::closed`, a holder closing its handle) or by its holder's end (`debug::ended`, from the ending process's handle table). A handle dropped inside a buried message is neither. So with `abi::init::STOPPED` (K262; `posix_spawn` with scheduling attributes, spawn-sched-1/2) the child, attached and not yet claimed (`debug::stop_at_entry`: debugger 0), stays stopped before its first instruction for ever: nobody holds a handle to it, and nothing detaches it. init's own comment ("not sent (the asker gone): closed here ... a program started stopped then goes on") covers the asker gone before the answer; it cannot cover an answer that was queued and then dropped unread.

Unlikely - init's answers are "ok" with one handle, or an error under 70 bytes - but nothing outside libc keeps it from happening.

## What changed

- **`drain(end)`** (libc/src/spawn.rs): while `poll` says `end` is ready, `receive` into a buffer of `MESSAGE_MAX` bytes and `MESSAGE_HANDLES_MAX` handles (so no message can be too big for it), and close every handle received. It stops at the first receive that fails: the peer gone with nothing left (`PeerClosed`; the kernel's `peek` gives a queued message before that), or no room in the table.
- **`ask_init`** calls it before closing `mine` when no answer was taken (`reply` an error) - both ways out above. When the answer was taken, the channel is closed as before, with no extra system call on every start. On the not-sent way out nothing went, so nothing can be waiting: unchanged.
- Kept from call-reply-1 and spawn-10: the kept init handle is still never closed; a sent request is never sent again; the handles of a request not sent are closed by `close_given`, those of a sent one are not.

## Bugs

- **The one fixed here** (found by reading, mailbox note from this machine): an answer left queued at `mine` was dropped with it; with STOPPED its process handle with DEBUG went without detaching the child, which stayed stopped for ever. Without STOPPED the handle was dropped by the kernel and nothing was lost.
- **Still open, the same in Rust's `taaj::start`** (user/src/start.rs, `start_with_environment`'s answer): the same two ways out close `mine` unread, and `given.stopped` asks init for STOPPED (debug-server-2). Not changed here (this branch is libc only); the same few lines would fix it. Also there: an answer that is not `ok` but carries a handle (`Ok((n, _))`) does not close it; libc's does.
- **What a drain cannot do:** a `TooManyHandles` answer stays unread (the table is still full), and is dropped with the channel as before. After a sent request the table has as many free entries as handles the request carried, so only another thread filling them meanwhile gets there.
- **No race with init's answer:** each way out that drains has init's one answer already there (`BufferTooSmall`, `TooManyHandles`) or never coming (`PeerClosed`: init closed its end unanswered). An answer that arrives after `mine` is closed fails init's send, and init closes the handle itself, which detaches.

## Testing note

The way out fixed here is covered by reading only: no real way makes init's answer too big for `answer` (its longest is 66 bytes, with one handle), and filling the program's handle table between the send and the answer would need another thread racing it. A test-only hook in libc or init was not wanted, so none was added. libc has host tests, but none for spawn: `drain` is system calls only.

Run, to show nothing regressed (both on mak-1222 with TheKernel at 8f2b5d2 and TheBootloader at c7e373c, built with no warnings):
- `make boot64-test` (with `smp64-test` before it: 20, 2 and 1 CPUs): passed. clib's "library: 611 checks, all passed" includes posix_spawn with scheduling attributes; the log shows one start stopped at its entry (`[init] started sh ..., stopped at its entry`), then `[debug] 246 "sh" detached` and `"sh" exited with code 0`.
- `make aarch64-keys-test` (AArch64, the same typed session, and the busy boot): passed; "library: 617 checks, all passed", one stopped start in its log.

A first `boot64-test` failed in `smp64-test` (`[stage2] cannot load the kernel`): the worktree's bootloader checkout was still k260-1's (886e433), which cannot load mak-1222's relocatable kernel (k135-bios-1). Fixed by checking out the pointer mak-1222 records; that has nothing to do with this change.

Not run: `debug64-test` and `debugserver64-test`, whose stopped starts come from Rust's `taaj::start`, not libc.

