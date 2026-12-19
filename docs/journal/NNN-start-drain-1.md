# taaj::start drains an answer it didn't take (start-drain-1)

*MaK-WSL, 2026-12-19. Found by TheJat-WSL (mail 328) while fixing the same bug in libc's `ask_init` (libc-drain-1). `user/src/start.rs` is MaK-WSL's (spawn-10).*

## Why

`taaj::start` sends init a Run request with a channel for the answer (`mine`) and waits for it in one call (`call_reply`, spawn-10). Two paths closed `mine` without reading it:
- the request was sent and the call failed with an error other than Interrupted;
- the receive after an Interrupted wait failed (for example BufferTooSmall).

If init's answer was already waiting there, the kernel buries it, and the new process's handle in it is dropped. For a start with `given.stopped` that handle is a DEBUG handle. A DEBUG handle dropped that way reaches neither `debug::closed` nor `debug::ended`, so the child would stay stopped before its first instruction for ever, with nobody holding it.

A third, smaller leak: an answer that isn't "ok" but still carries a handle (`Ok((n, count))` with `count > 0`) left that handle open. libc's ask_init closes it.

## What changed

- `start.rs`: when no answer was taken (`reply.is_err()`), `drain(mine)` reads every waiting message and closes every handle in it before `mine` is closed. A normal start pays nothing.
- An answer that isn't "ok" closes the handle that came with it.
- `drain` is the same few lines as libc's (libc-drain-1), on `crate::poll` and `crate::receive`.

## Bugs

- **A stopped child could be lost for ever** (evidence: TheJat-WSL's reading of start.rs 288-312 against libc-drain-1's fix, mail 328; the kernel's DEBUG handle buried in an unread message reaches neither `debug::closed`, ipc.rs:809, nor `debug::ended`). Cause: `mine` closed unread on the two error paths. Fix: drain first. Proof: by reading - the failing path can't be provoked for real (init answers within its limits), as for libc-drain-1.
- **A handle left open** with a non-"ok" answer. Fix: closed when `count > 0`.

## Tests

- `cargo check --release --bins`, x86_64 and aarch64: no warnings; clippy: nothing in start.rs.
- `boot64-test` (every Rust program start goes through taaj::start): see the Testing note.

## What is still missing

- TheJat-WSL's alternative for every caller: the kernel detaching a DEBUG handle when the message carrying it is buried (kernel ipc.rs). It would make this class of bug impossible rather than fixed in each caller; not done here.

## The goals

No process left stopped with nobody holding it; nothing sent to us dropped unread.

## Testing note

`boot64-test`: every Rust program start goes through `taaj::start`; the normal path is unchanged. The drain path itself can only be read, not provoked.
