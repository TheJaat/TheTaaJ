# pty-1 (K185): the SSH session's terminal, its pure part - `input::pty`

*Journal entry #NNN · MaK-WSL, 2026-12-21. On `k185-design-1` (23c90a656, TheKernel 9580f86), unmerged. Step 1 of `docs/design/k185-terminal-and-login.md` (section 6), its pure half. TheTaaJ only: `input/src/pty.rs` (new), `input/src/serial.rs`, `input/src/discipline.rs`, `input/src/lib.rs`, `user/src/bin/serial.rs`, `fuzz/src/bin/pty.rs` (new), `fuzz/Cargo.toml`. No ABI change; nothing of TheJat-WSL's touched.*

## Why

M4's manual test begins "`ssh` in from the host", and that needs an interactive shell with a real terminal at the far end of an SSH channel. The design note (k185-design-1) puts that terminal in a library: `input::pty`, pure and host-tested, and `taaj::pty::Session` around it for the channels, in sshd's process. This is the pure part. It is fed the client's bytes and the shell's screen messages, and says what goes to the shell's keys and what goes to the client. With no system calls in it, every rule can be tested on the host and fuzzed - the client's bytes are anyone's who logged in, and a panic here would take down sshd's process with every connection in it.

Searched first: `git log --all` for pty and `input::pty` found only the design note.

## What changed

- **`input::pty::Pty` (new, `input/src/pty.rs`).** What `serial` does for a serial line, for a byte stream from an SSH client in raw mode:
  - **Keys:** `input(bytes) -> taken` runs each byte through `serial::Decoder` (CR is Enter, DEL is Backspace, escape sequences held whole, even split across inputs) and then `discipline::Discipline` (echo, line editing, the canonical and raw modes, Ctrl+C and Ctrl+Z sent alone under signals as `term` and `serial` send them, for the shell's SIGINT and SIGTSTP). The echo goes to the client, the pieces to a queue for the shell (`piece`, `piece_sent`, `pieces_waiting`). `flush` and `holding` give up a lone ESC, as `serial` does on its timer. F11 and F12, `serial`'s crash tests, are passed on as the bytes they came as (`serial::function_key`). Ctrl+\ is an ordinary control key, as in `term` and `serial` (nobody sends SIGQUIT yet).
  - **Screen:** `screen(message, handles) -> Option<size answer>` takes the shell's `abi::display` messages, the same ones and with the same handle rules as `serial`'s `receive`:
    - TEXT: written with each `\n` as `\r\n` (ONLCR, which a raw client expects) and a form feed as `serial`'s clear;
    - MODE: the discipline's mode; and when whether pastes are to be bracketed changes (`Discipline::pastes_bracketed`: the shell's line editor asks by MODE_PASTE), the client's terminal is told `ESC [ ? 2004 h` or `l`;
    - READ: the discipline's `read`;
    - SIZE with its one handle: answered with the size from `new`/`resize` (pty-req's, then window-change's), 80x24 for a 0, clamped to 16 bits rather than wrapped;
    - everything else (PANE, DIRECTORY, READER, STALL, the display's commands): dropped. The caller closes every handle.
  - **Pastes from the client** (between `ESC [ 200 ~` and `ESC [ 201 ~`): typed in as `term` types its clipboard (`Discipline::paste`). Control codes are dropped, so a pasted Ctrl+C is no signal, and `\r\n` is one line end. The marks go through the discipline to a reader in a raw mode, and are dropped in the canonical mode. A reader that had the start always gets the end, even if its mode changed in the middle.
  - **Bounds** (constants with their reasons in the code):
    - `OUTPUT_MAX` = 1 MiB waits for the client (the note's figure, question T5 open). The caller reads the screen only while `screen_room()`: room for the worst one message can make (`HEADROOM`, 8 x MESSAGE_MAX). Past that it stops reading the screen. Programs then wait for room in the screen channel and, after `write_to_display`'s second, drop their text, as on a stalled console. A caller that reads past the room anyway cannot grow the output: a piece that does not fit is dropped whole (never half an escape sequence) and counted (`take_output_dropped`).
    - Keys: `input` takes the client's bytes only while the discipline can keep a key, fewer than `PIECES_MAX` (4, as `serial`'s `Held`) pieces wait for the shell, and the output has `HEADROOM`. It returns how many it took, and the caller holds the rest. sshd then takes no more from the client, its SSH window closes, and nothing typed is lost. **One exception:** with no room only because the discipline keeps all it can, a Ctrl+C or Ctrl+Z under signals further on is taken at once. The bytes before it are thrown away and counted, which is what the key would do to them anyway (it drops the kept keys and the line). So a person can still stop a program that has stopped reading after they typed or pasted more than 4 KiB.
  - **The ends:** `hang_up` (the client gone) throws away what waits both ways. From then on the client's bytes and the screen's text are taken and thrown away, so the programs ending do not each wait a second to write, and SIZE is still answered. The caller closes the keys channel, which is the shell's hang-up. `screen_closed` (every writer gone) turns the client's bracketed pastes off if they were on. `finished` is true once the rest of the output is taken; sshd then sends the status (sshd-2's order). The client's CHANNEL_EOF is not this code's: in a pty session it is ignored, as OpenSSH's sshd ignores it.
- **Shared with `serial`, not copied** (`input/src/serial.rs`):
  - `form_feeds_cleared` and `CLEAR`: the form feed as a terminal's clear, moved from `serial.rs`'s `show`, which now calls it;
  - `COLUMNS_UNKNOWN`/`ROWS_UNKNOWN` (80x24): serial's SIZE answer, and the pty's for a 0;
  - `function_key`: F11 and F12 as the bytes the decoder took them out of.

  `serial.rs`'s behaviour is unchanged: the same `debug_write` calls in the same order, including the empty piece before a form feed at the start (a host test says so), and the same 80 and 24. Its misplaced doc comment ("Shows `text`...", which sat on `receive`) is back on `show`.
- **The fuzz target `pty`** (`fuzz/src/bin/pty.rs`; `input` and `abi` added to `fuzz/Cargo.toml`, both path crates): any mix of client bytes, screen messages (any kind, 0-2 handles), flushes, output taken, pieces sent, resizes, hang-up and the screen's end. It checks: no panic, the output within `OUTPUT_MAX`, no piece empty or past `PIECE_MAX`, the pieces waiting within `PIECES_MAX + KEPT_MAX / 2`, and a size never 0.
- `input` now has `extern crate alloc` for the pty's queues. Its dependencies (`script`, `imedict`) already had it, and every program that links it has the user heap.

## Bugs

**1. `Discipline` panicked rubbing out a mark after bytes that are not UTF-8.** Found by the new fuzz target in its first 2 minutes: 5398 crashes, all one panic.
- **Evidence:** `input/src/discipline.rs:439:32: start byte index 1 is out of bounds for string of length 0`. Smallest input: build/fuzz/crashes/pty/crash-edcf45e7..., which reduces to the keys `\xc3`, U+0301 (`\xcc\x81`), Backspace.
- **Cause:** `echo_erase`, for a removed character of no cells (a combining mark), looks back for the letter the mark was on. It used `from_utf8(&line[..length]).unwrap_or("")`. When what is left is not UTF-8 (here a lone lead byte), that is `""`, so `start` stayed at `length`, and `text[start..]` sliced past the end of `""`.
  - Bytes that are not UTF-8 reach the line from a serial line and from an SSH client: both come a byte at a time and are not checked.
  - So the same three keys at the serial console panic `serial`. init restarts it, as for F12, but the line is lost. Over SSH they would have panicked sshd and every connection in it.
  - The bug has been there since K117 (commit 526dc44c3, wide cells and marks in the terminal).
- **Fix:** when the line before the mark is not UTF-8, there is no letter to draw again, and nothing is shown. This is the existing rule for a mark alone at the start of the line. The line keeps its bytes.
- **Proof:** the host test `rubbing_out_a_mark_after_bytes_that_are_not_text_shows_nothing` panics at that line with the old code and passes with the fix. All 5398 crash inputs replay clean against the fixed target. A further 420 s of fuzzing found none (coverage 2648, corpus 1308).

## Tests

- `cd input && cargo test`: **205 passed** (was 182). The new tests:
  - 20 in `pty::tests`: a line typed with echo and Backspace from DEL; keys before the first READ shown after the greeting; raw passthrough, with and without echo, with Ctrl+D marked; arrows and Delete whole when split across inputs, and inert in the canonical mode; a lone ESC flushed; F11/F12 as bytes; Ctrl+C and Ctrl+Z alone, at once even unread, and Ctrl+\ as a key; TEXT with CRLF and the clear; SIZE answered, changed by resize, 80x24 for 0, clamped, and refused without its one handle; display-only messages dropped; MODE/READ as `serial`'s; pastes bracketed and filtered; a paste's end kept through a mode change; output held to the bound and then the screen not read, the hard cap counted; keys past what is kept left with the caller, but not a Ctrl+C; the shell's queue holding the client back; hang-up; the end after the last output with the brackets off; no typing makes a terminal's mark; and a property test of 199 seeds x 400 random steps both ways, checking the same bounds as the fuzz target.
  - 2 in `serial::tests`: `function_key` round-trips through the decoder; `form_feeds_cleared` gives `serial` the same pieces as before.
  - 1 in `discipline::tests`: bug 1.
- **Mutations**, each by hand, all 12 killed by the tests: no ONLCR; SIZE not answered; F12 honoured (dropped); pasted keys not filtered; no Ctrl+C past a full keep; no output cap; input not stopped by a full output; brackets not told to the client; `\r\n` in a paste as two Enters; a 0 size not defaulted; `Discipline::new` in place of `not_asked`; brackets left on at the end.
- `tools/fuzz.sh run 420 pty`: 0 crashes after the fix (above).
- `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bins`, and with `--target aarch64-unknown-none`: clean.
- `make aarch64-keys-test`, the boot test that types at `serial` (TCG, under the test lock): **passed** on its fourth run (4m34s; "library: 637 checks, all passed"; four copies of cprimes at once, 21.94 s and 85.70 s worked). Its log shows `serial`'s whole part working with the shared code: the answer `24 80`, F12's and F11's crashes and restarts, the stall, and `clear` written as `ESC [ 2 J ESC [ H` (now from `form_feeds_cleared`). The three runs before it failed, none of them in `serial`'s checks:
  1. **`build/c/host-cprimes: not found`.** On a fresh tree, `aarch64-keys-test` needs the host's `cprimes` and `cwords`, which only `cprogs64` builds. That is a missing Makefile dependency, not this branch's. Built here by hand with the Makefile's own two `cc` lines. The rest of that run's checks passed: its one FAIL was this.
  2. **`tfstool cannot read the volume the OS left`.** Superblock slot B, generation 1134, points at root block 4976, and that block "is not what was written (its checksum does not match)". Every check before it passed. The disk and logs are kept in `~/.cache/pty1-damaged/` on MaK-WSL.
  3. **`the watchdog stopped fs more than once`, after `KERNEL HUNG: CPU 0 has had no timer interrupt for 49646 ms`.** Kept in `~/.cache/pty1-hung/`.

  Runs 2 and 3 are in the kernel and the file service, which this branch does not touch: it changes no code there, and `serial`'s own output is unchanged. They are reported as found, not fixed here (see What is still missing).

## What is still missing

- **Step 1b, `taaj::pty::Session`** (`user/src/pty.rs`): the channels around `Pty` - the two channel pairs and the shell's ends, sending `piece()` on the keys channel and calling `piece_sent()` when it went, receiving screen messages with their handles and closing them, the ESC timer (`holding`/`flush`, `serial`'s `SEQUENCE_WAIT`), and `waits`/`deadline`/`step` in sshd's `Command` shape (note section 5). It is thin, but it is new code in `taaj` with no caller until sshd-3 (TheJat-WSL's) starts a shell on it, so it was left for its own step and test.
- `stream::RESIZED` and SIGWINCH (winch-1): `resize` already says whether the size changed.
- TERM from pty-req into the shell's environment (`shell.rs:5098`, winch-1).
- pty-req's terminal modes are ignored (question T6).
- A canonical reader that asked for bracketed pastes by DECSET 2004 itself gets no marks here, where `term` sends them round the discipline. That needs the screen's text parsed, and no such reader exists.
- Shared with `term` and `serial`, not changed here:
  - pasted tabs are dropped, like every control code in a paste (`Discipline::paste`);
  - ESC then Ctrl+C typed faster than the ESC wait make one key `\x1b\x03`, which is no signal (`serial::Decoder`);
  - SS3 keys (`ESC O P`, F1 on xterm) arrive as two pieces. The shell's line editor joins them (`lineedit`'s decoder), and so do programs that read sequences.
- ONLCR on text that already has `\r\n` writes `\r\r\n`, as Linux does. Harmless.
- T5: whether 1 MiB and then the 1 s drop is acceptable, or a program at an SSH terminal should wait instead.
- **Found while testing, not this item's** (above, runs 2 and 3 of `aarch64-keys-test`; evidence kept on MaK-WSL):
  - a TaajFS volume left with a valid superblock whose root block's checksum does not match, after the boot was stopped;
  - CPU 0 with no timer interrupt for 49 s under TCG, then fs stopped twice by the watchdog;
  - `aarch64-keys-test` missing its dependency on the host's `cprimes`/`cwords` (built only by `cprogs64`).

  Each wants its own item.

## The goals

`ssh -t` into TheTaaJ gets a real terminal (M4). The pty is a library the shell does not know about. It is pure, so every rule is tested and fuzzed on the host. Its memory is bounded both ways, and nothing typed is lost to a slow reader. Its shared pieces are the ones `term` and `serial` use, so the three terminals behave alike. The fuzzer's first run found a crash in the shared line discipline that the serial console had too.

## Testing note

host tests, fuzz, one AArch64 boot (TCG):

- `cd input && cargo test` - 205 passed (20 in `pty`, 2 new in `serial`, 1 new in `discipline`).
- `tools/fuzz.sh run 420 pty` - `crashes 0`.
- `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bins` and `--target aarch64-unknown-none` - no errors.
- `make aarch64-keys-test` - says `aarch64-keys-test passed`. On a fresh tree, build the host's `cprimes` and `cwords` first (`make cprogs64`, or its two `cc` lines). Of its four runs here, the first three failed outside `serial` (see Tests).
