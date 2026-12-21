# pty-2 (K185): the SSH session's terminal on channels - `taaj::pty::Session`

*Journal entry #NNN · MaK-WSL, 2026-12-21. On `pty-1` (f96b181ea, TheKernel 9580f86), unmerged. Step 1b of `docs/design/k185-terminal-and-login.md` (section 6). TheTaaJ only: `user/src/pty.rs` (new), `user/src/bin/ptytest.rs` (new), `user/src/start.rs`, `user/src/lib.rs`, `input/src/pty.rs`, `input/src/serial.rs`, `user/src/bin/serial.rs`, `Makefile`. No ABI change; nothing of TheJat-WSL's touched (not ssh/, sshd.rs, init.rs, idl/, protocols/, keyd).*

## Why

pty-1 made the SSH session's terminal as a pure value, `input::pty::Pty`: bytes and messages in, bytes and pieces out. sshd-3 (TheJat-WSL's) needs it on channels: the two channel pairs a shell is started with, the pieces sent as the shell's keys channel has room, the screen's messages read with their handles, SIZE answered, the ESC timer, and all of it fitting sshd-2's loop (`Command::waits`/`step`). This is that part, `taaj::pty::Session`, and a boot test that runs it against a real shell with no SSH in between, so that sshd-3 starts from something that works.

Searched first: `git log --all -S "pty::Session"` and `--grep pty` found only the design note and pty-1.

## What changed

- **`taaj::pty::Session` (new, `user/src/pty.rs`).** The channel side around `Pty`, in the shape of sshd-2's `Command` (`user/src/bin/sshd.rs`):
  - `Session::new(&Terminal { term, columns, rows }) -> Result<(Session, ShellEnds { keys, screen }), Error>`: two channel pairs; this side keeps the keys' sending end and the screen's receiving end. `ShellEnds` are the shell's standard input and output. A failure leaves nothing open.
  - `environment()`: `TERM=name` if pty-req's name is one `input::pty::term_name` takes (1-64 bytes of letters, digits, `-._+`), for the shell's environment. The shell still sets its own TERM today (winch-1's).
  - `input(bytes) -> taken`, `input_room()`, `resize(columns, rows) -> changed`, `size()`: `Pty`'s, with the ESC timer noted.
  - `waits(&mut Vec<[Handle; 2]>)`: the keys channel WRITABLE while a piece waits for it, else READY (its other end closing is the shell's end); the screen READY while the output has room (`Pty::screen_room`). No `room` argument, unlike `Command::waits`: the pty bounds its own output (1 MiB), so the screen is read on while the client's window is shut, up to that bound.
  - `deadline() -> Option<u64>`: a lone ESC's flush, `SEQUENCE_WAIT` ticks after it began to be held - none while there is no room for a key, since a passed deadline would only spin the caller's loop until an event `waits` already has.
  - `step(&mut dyn FnMut(&[u8]) -> usize)`: the ESC flushed if its time came; pieces sent until the keys channel is full (`QueueFull`: the piece stays first, nothing lost, retried on WRITABLE); screen messages read while there is room, at most 64 a step, each SIZE answered on its one handle and every handle closed; the output handed to the client in pieces of at most 16 KiB, the closure saying how much it took (fewer: the rest waits).
  - `hang_up()`: the pty's hang-up and the keys channel closed (the shell's SIGHUP); the screen read on and dropped until it closes.
  - `screen_closed()`, `keys_closed()`, `finished()` (the screen closed and all output taken), `take_dropped() -> Dropped { keys, output, messages }` for the log.
  - **Errors:** a keys channel that fails for good (PeerClosed or any error but QueueFull) is closed and what waited for it let go; a screen that fails is the screen's end (`Pty::screen_closed`). A message no terminal is sent (empty, SIZE without its one handle, handles on anything else, anything on the keys channel) is dropped and counted, never a panic. `Drop` closes both ends.
- **`taaj::start::start_built_in` (`user/src/start.rs`).** `shell` is built into the kernel image, not a file on the disk, so `taaj::start::start` cannot start it ("no such program on the disk"). sshd-3 needs exactly this start, so it is in the library, not in the test: `start_with_environment`'s request to init and its answer moved unchanged into `ask_init`, which takes the image as an `Option`; with none it asks for `BUILT_IN` with no file, as the shell's own `start` does for `terminal`'s shell. `start_with_environment` behaves as before (the same request, the same closing of handles on every path).
- **`input::serial::SEQUENCE_WAIT`** (3 ticks): serial's ESC wait, moved from `serial.rs` so the pty's is the same one. `serial` unchanged.
- **`input::pty::term_name` and `TERM_MAX`**: the pure check of pty-req's name, host-tested.
- **`ptytest` (new, `user/src/bin/ptytest.rs`), in boot64-test and aarch64-keys-test.** `with programs ptytest` makes a `Session` of 100x30, starts `shell` on its ends with `start_built_in` exactly as sshd-3 will (`Given { input: keys, output: screen, no_log, services }`), and is the client:
  - the greeting and `taaj:/> ` arrive, and the client is told `ESC [ ? 2004 h` (the line editor's bracketed pastes);
  - `echo hx` DEL `i` Enter: echoed, `\r\nhi\r\n` comes back, then the prompt;
  - `stty size` says `30 100`; after `resize(120, 40)` (which says the size changed), `40 120`;
  - `forever sleep`, then Ctrl+C: `forever was stopped` and the prompt again;
  - `exit`: `finished()`, both channels closed, `ESC [ ? 2004 l` after the last `h`, the shell's process ended;
  - no `\n` without its `\r` anywhere in what the client got, and nothing dropped.

  It says `ptytest: N checks, all passed` (EXPECT_PTY in TEST_EXPECT), or each failure and the client's last 160 bytes escaped. Typed in TEST_KEYS after `logcheck`, with `~~` (it may take seconds under TCG); on the test disks through `DISK_PROGRAMS`.

## Bugs

None in the code. One in the test, found by its first boot: ptytest's first run (boot64-test, KVM) failed 3 of 17 checks - "no prompt after echo's output" and both `stty size` checks - while the client's last bytes (printed by the failure) were right: `stty size\r\n\x1b[?2004l40 120\r\ntaaj:/> `. The test had wanted `\r\n` right before the command's output; the shell's line editor turns bracketed pastes off (`ESC [ ? 2004 l`) between the line's end and the command, so the output follows that mark. And the echo check had matched the typed line's own "hi" before Enter. Fixed in the test: each command's output is wanted together with the prompt after it (`hi\r\ntaaj:/> `, `30 100\r\ntaaj:/> `), which only the command's output can be followed by, and the line's end checked as `\r\n ESC [ ? 2004 l`. The second run passed (below). The session was right both times.

## Tests

- `cd input && cargo test`: **206 passed** (205 and `a_terminal_name_is_letters_digits_and_four_marks`).
- `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bins`, and with `--target aarch64-unknown-none`: no warnings. `cargo clippy --release --bin ptytest --bin serial`: nothing in the files changed here.
- `make boot64-test` (KVM, under the test lock): **passed** on its second run, with `ptytest: 16 checks, all passed` (16, not the first run's 17: the echo's output and the prompt after it are one check now). Logs: `~/.cache/pty2-boot64-2.log` (the first run, the test's patterns wrong, see Bugs), `~/.cache/pty2-boot64-3.log` (passed). The rest of the boot unchanged: `serial`'s, the shell's and the C programs' checks all passed beside it.
- `make aarch64-keys-test` (TCG): **passed** on its first run, with `ptytest: 16 checks, all passed` in `build/aarch64/keys.log` (`serial` as the outer terminal, the shell's inner one through the Session; the busy boot after it passed too). Log: `~/.cache/pty2-a64keys-1.log`.
- No host test of `Session` itself: the taaj library has none (it is system calls), so its rules are in `input::pty`'s 206 tests and its fuzz target, and its channel half in ptytest's boot.

## What is still missing

- **sshd-3 (TheJat-WSL's):** pty-req and `shell` in the ssh crate, and sshd calling this. What it calls, in its connection loop, beside `Command`:
  - on pty-req: `Session::new(&Terminal { term, columns, rows })`; on `shell`: `taaj::start::start_built_in("shell", &[], &env, Given { input: Some(ends.keys), output: Some(ends.screen), no_log: true, services: true, ..Default::default() })`, with `env` from `session.environment()`, and keep the process handle as `Command` does;
  - each time round: if `session.input_room()`, `server.take_input()`-like bytes into `session.input(..)` (keeping what it did not take); `session.resize(..)` on `take_resize()`; `session.step(&mut |bytes| if server.pending() < PENDING_MAX { server.write(bytes); bytes.len() } else { 0 })`;
  - the wait: `session.waits(&mut waits)` and `session.deadline()` as the wait's deadline if sooner than `LOOK`;
  - `server.is_closed()`: `session.hang_up()`; then the status once `session.finished()` and the process has ended (sshd-2's order).
- `stream::RESIZED` and SIGWINCH (winch-1): `resize` says whether the size changed.
- TERM: the shell sets its own (shell.rs's `TERM=xterm-256color`); `environment()` is ready for winch-1.
- pty-req's modes (T6) are not read.
- Under `exit`, the inner shell saves its history to `/.sh_history`, as any terminal's shell does; ptytest leaves that file on the test disk.
- The shell's lookups of names it was not handed down are logged under its starter's label (`[registry] ptytest asked for "init.power": it is not in its namespace`, four lines): sshd's sessions will log the same, as `sshd`. Harmless; a narrower list for a remote shell is logind's (design section 4.2).
- From pty-1, still open: T5 (the 1 MiB bound then the 1 s drop), and its three findings outside this item.

## The goals

`ssh -t` into TheTaaJ gets a real terminal (M4). The shell is unchanged: it gets two channels as any extra terminal's shell does. The rules are in the pure, fuzzed `input::pty`; this is the thin part that moves its bytes, with nothing that can panic on what a shell or a client sends, nothing lost to a slow reader, and every handle closed. It is proven against the real shell in the boot tests before sshd uses it.

## Testing note

one x86_64 boot (KVM), one AArch64 boot (TCG), host tests:

- `cd input && cargo test` - 206 passed.
- `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bins` and `--target aarch64-unknown-none` - no warnings.
- `make boot64-test` - says `boot64-test passed`; its log has `ptytest: 16 checks, all passed`.
- `make aarch64-keys-test` - says `aarch64-keys-test passed`; the same ptytest line in `build/aarch64/keys.log`.
