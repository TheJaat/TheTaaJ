# winch-1 (K185): a terminal's new size told to the shell - `stream::RESIZED`, SIGWINCH, TERM from the environment

*Journal entry #NNN · MaK-WSL, 2026-12-21. On `pty-2` + the K185 decisions (60f1ba1e3, TheKernel 9580f86), unmerged. Step 3 of `docs/design/k185-terminal-and-login.md` (section 6). An ABI addition in TheKernel's `abi` (`stream::RESIZED`, one kernel commit, db23f0d, local: `kernel/abi/src/lib.rs` only). TheTaaJ: `input/src/pty.rs`, `input/src/discipline.rs` (a test), `lineedit/src/lib.rs`, `lineedit/src/tests.rs`, `user/src/caught.rs` (new), `user/src/lib.rs`, `user/src/pty.rs`, `user/src/bin/shell.rs`, `user/src/bin/term.rs`, `user/src/bin/ptytest.rs`, `docs/terminal.md`. Nothing of TheJat-WSL's touched (not libc, init.rs, ssh/, sshd.rs, idl/, protocols/, keyd).*

## Why

A program in a terminal learnt the terminal's size only by asking (SIZE, `TIOCGWINSZ`). SIGWINCH existed (`abi::signal::SIGWINCH`, ignored by default) and nobody sent it, so a full-screen program (`less`, an editor) kept drawing at the old size after the window was resized, a pane split, or - with sshd-3 - an SSH client's window changed. The design (section 3.3) says how: the terminal tells its shell by a piece on the keys, the shell sends SIGWINCH to its foreground job, and programs ask SIZE again. And the shell overwrote any TERM it was given with its own `xterm-256color`, where an SSH session's far end is the client's own terminal, whose name pty-req says (pty-2's `Session::environment` was ready for this).

Searched first: `git log --all -S RESIZED`, `-S SIGWINCH` and `--grep winch` found only the design note, pty-1/pty-2's mentions of this step, and the signal's definition.

## What changed

- **`abi::stream::RESIZED` (TheKernel, `kernel/abi/src/lib.rs`; an addition, nothing else changes).** On a shell's keys, from its terminal: `"\0resized\0"`, then the new columns and rows, each a u16 LE (as `display::size_answer`), 13 bytes in all (`RESIZED_LEN`). `resized_message(columns, rows)` makes one; `resized(message) -> Option<(u16, u16)>` reads one only whole - another length, or a 0 in either, is not one. Its doc says who sends it, what the shell does, and why no program reading a keyboard can take it for keys (below). Host test `a_resized_message_is_read_back_only_whole`: the bytes, every cut-short length, one byte more, a 0, another mark's name, no other mark's parser takes it, not DATA.
- **The pty (`input::pty::Pty::resize`).** When the size changed (and not after the hang-up), a RESIZED piece for the shell, among its keys. At most one waits: a drag sends many window-changes, and a slow shell needs only the last, so a waiting one is made the new size in its place. Not held back by `PIECES_MAX` (it is not typing, and must not wait behind typing a reader has not asked for). `Session::resize` and its docs say so; `Session::step` already sends the pty's pieces as the keys channel has room.
- **`term` (`user/src/bin/term.rs`, `relayout`).** Every change of a pane's cells comes through `relayout` (the window resized, a split, a pane closed, a line moved, zoom, a tab bar appearing): after the grid is resized, RESIZED with the grid's new size goes to that pane's shell, by `Pane::send_keys` - after the keys typed before it, and held with them if the shell's queue is full. Only when the grid's size changed. `serial` sends none: its size never changes.
- **The shell (`user/src/bin/shell.rs`).**
  - In `attend`, before any other piece: a RESIZED goes to `Shell::resized` and is never a key - whoever waited for keys (the prompt, `read`, `stty raw`, the log-in) goes on waiting, and nothing is kept in `typed_ahead`, so nothing of it can reach a program. In `interrupted` (keys looked at while the language runs a loop), the same, the size only kept.
  - `Shell::resized((columns, rows), foreground)`: the width kept (`columns`); with a foreground job, SIGWINCH to its running programs - the same targets as Ctrl+C's SIGINT (`lineedit::jobs::signal_targets`), Unix's foreground process group - and a log line `[shell] the terminal is CxR now: SIGWINCH to N program(s)`; at the prompt (`at_prompt`, set only around the main loop's `next_key`), `Editor::resize` and what it draws. A background job is not told.
  - TERM: the shell reads its command line's environment (`taaj::command_line().environment`, which it never read before). A `TERM=` there whose name `input::pty::term_name` takes (what pty-req's would be) starts the language with it, exported, as sshd's environment is on Unix, and the default `TERM=xterm-256color` (unexported) is not set; the log says `[shell] TERM=NAME, as the terminal said`. Nothing else of the environment is read, as before.
  - Its signal entry moved to `taaj::caught` unchanged (below); `signals::set` takes the entry from there.
- **The line editor (`lineedit::Editor::resize(columns, out)`).** A line on one row at the old width and the new is left alone (it is whole where it was, the cursor with it). Any other was or now is wrapped by the terminal, which may or may not wrap it again at a new width (`term` does; xterm does not), so where its rows and the cursor are is no longer known: it is drawn again on a row of its own after the prompt, as `show` already draws a line that does not fit. If the new row holds it, it is drawn from nothing through `show_line`/`show_search` (the suggestion cut to the new width, the cursor at the editor's place); if not, whole, the cursor at its end - where `feed` keeps it on a line that does not fit, so the editor's `cursor` is put there too.
- **`taaj::caught` (new, `user/src/caught.rs`).** Signals caught as flags: an entry (x86_64, AArch64, RISC-V) that sets the signal's bit in `CAUGHT` and returns (SIGNAL_RETURN); `catch(mask)`, `take(signal)`, `entry()`. It is the shell's own entry, moved unchanged (the same instructions, the same three CPUs), so the shell's traps and `ptytest winch` share it rather than a copy.
- **`ptytest`** (in boot64-test and aarch64-keys-test, EXPECT_PTY unchanged): the client says its terminal is `screen-256color` (not the shell's default, so the check can tell which stood), and three steps more:
  - `ptytest winch` is typed: the same program, in a mode that catches SIGWINCH (`taaj::caught`), says `ptytest winch: waiting`, waits up to 30 s for the signal, then asks its terminal's size by SIZE on standard output as libc's TIOCGWINSZ does, and says `ptytest winch: caught, size ROWS COLUMNS`. Once it waits, the client resizes to 90x25; the check wants `caught, size 25 90` and the prompt after it;
  - `stty size` then says `25 90`;
  - `echo $TERM` says `screen-256color`.

  The earlier resize at the prompt (to 120x40) now sends RESIZED too; the `stty size` after it still says `40 120` with nothing stray on the line, so a RESIZED at the prompt is not typed. 22 checks (16 before).

### Old readers: why nothing can read RESIZED as typed bytes

Checked before choosing the encoding:
- **Programs** never get a terminal's pieces. The shell takes every piece on its keys and hands a program what is typed as `stream::DATA` messages (`type_to`). RESIZED is handled before that and never kept in `typed_ahead`.
- **`taaj::Input`** (`user/src/lib.rs`, `read`/`ready`) and **libc's reader** (`libc/src/pipes.rs`, `Reader::read`/`ready`, which a keyboard stdin is) take only messages that start with DATA (2) and skip every other ("not part of the stream"). RESIZED starts with a zero byte, so even one that reached them raw would be read as nothing - as LAUNCH, OPEN, PANE and START_IN would be. **No libc change is needed**, and none is proposed.
- **Typing cannot make one:** the line discipline drops any key, paste or line in the form of a terminal's mark (a zero byte then more: term-20). Its test `no_typing_or_paste_can_make_a_mark` now has RESIZED among the marks, and the pty's `no_typing_makes_a_terminals_mark` types one.
- **A shell built before winch-1** would not be safe: it would take RESIZED at its prompt as keys (the bytes "resized" in the line), and while a job runs keep it for the job as typed. No encoding avoids that, since an old shell treats every piece it does not know as typing. It cannot happen in practice - the shell is built into the kernel image, and `term` and the pty are built from the same tree - so the design's encoding stands.

## Bugs

None in the code. In the new tests, while writing them:
- `a_shell_slow_to_read_gets_only_the_last_size...` first wanted a key typed after the RESIZED among the pieces; in a raw mode the discipline keeps a second key until the reader asks again (READ), so it was not a piece yet. The test now types until there is no room and checks that a resize is still told - the point it was after.
- The line editor's first `resize` kept the screen's cursor (`shown_cursor`) when drawing a line again; for a line that had not fitted that is its end while the editor's `cursor` was elsewhere, and the host test (`a_resize_draws_a_line_again...`) caught the cursor 3 cells off. Fixed by drawing the line from nothing through `show_line` when it fits, and by putting the editor's cursor at the end when it does not (`feed`'s rule).

## Tests

- `cd kernel/abi && cargo test --target x86_64-unknown-linux-gnu`: **96 passed**, the new `a_resized_message_is_read_back_only_whole` among them. `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu` (under the test lock): **719 passed**, 3 ignored (`~/.cache/winch-kernel-host.log`).
- `cd input && cargo test`: **209 passed** (206 and `a_resize_tells_the_shell_once_per_change`, `a_shell_slow_to_read_gets_only_the_last_size_and_keys_never_hold_it_up`, `after_the_hang_up_a_resize_tells_nobody`); the random test's bounds now allow one RESIZED and check that at most one waits, of the current size.
- `cd lineedit && cargo test`: **69 passed** (65 and `a_resize_leaves_a_line_that_fits_either_way_alone`, `a_resize_draws_a_line_again_when_it_wraps_at_either_width`, `a_resize_mid_search_shows_the_search_again`, `a_resize_to_0_is_80`).
- `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bins`, with `--target aarch64-unknown-none`, and `shell`/`term`/`ptytest` with `--target riscv64gc-unknown-none-elf`: no warnings.
- `make boot64-test` (KVM, under the test lock): **passed**, `ptytest: 22 checks, all passed`, with `ptytest winch: waiting` and `ptytest winch: caught, size 25 90` in the log (x86's screen is copied to the log). Logs: `~/.cache/winch-boot64.log`, `~/.cache/winch-boot64-serial.log`. The terminal's tab test in it (a new tab adds the tab bar, so the first pane's grid loses a row: a RESIZED at its shell's prompt) passed as before.
- `make aarch64-keys-test` (TCG): **passed**, `ptytest: 22 checks, all passed` in `build/aarch64/keys.log` (AArch64's screen is the log, so the child's lines go only to the session's client). Logs: `~/.cache/winch-a64keys.log`, `~/.cache/winch-a64keys-serial.log`.
- **Mutation:** the shell's `signal_send(.., SIGWINCH)` dropped (the call replaced by nothing), then `make aarch64-keys-test`: **failed** as it should - `ptytest: FAIL: the foreground program got no SIGWINCH, or not the new size`, `ptytest: FAIL: no prompt after ptytest winch`, `ptytest: 2 of 22 checks failed`, and the test's `FAIL: no output matching "^ptytest: [0-9]+ checks, all passed"`. Logs: `~/.cache/winch-mutation-a64keys.log`, `~/.cache/winch-mutation-a64keys-serial.log`. The shell put back as it was (no MUTATION left).

## What is still missing

- **sshd-3 (TheJat-WSL's)** calls `session.resize(..)` on window-change, as pty-2's journal says; the shell is then told by itself. Its `sshpty64-test` resize step checks it over a real SSH connection.
- **A C program that catches SIGWINCH** (the design's `cwinch`) would prove libc's `signal()` path too; libc's programs are TheJat-WSL's, so `ptytest winch` (Rust, `taaj::caught`) proves the delivery and the size instead. libc's handlers take a SIGWINCH as any caught signal.
- `term`'s RESIZED has no check of its own in a boot: no boot test resizes the terminal's window with a program in the foreground. The pty's does (ptytest), and both reach the same shell code.
- The shell logs SIGWINCH only when it sends it; a RESIZED at the prompt is silent (a drag sends one a frame).
- `less` (libc/programs, TheJat-WSL's) reads its size once at its start; it could catch SIGWINCH now and redraw.

## The goals

`ssh -t` into TheTaaJ behaves like a terminal (M4): a full-screen program follows the client's window. The terminal and the pty tell the shell the same way, so a window resized on the PC and an SSH client's resize reach a program alike, through the same SIGWINCH a Unix program already handles. The new piece cannot be typed, cannot reach a program as bytes, and old readers skip it without a change.

## Testing note

one x86_64 boot (KVM), one AArch64 boot (TCG), host tests:

- `cd kernel/abi && cargo test --target x86_64-unknown-linux-gnu` - 96 passed, `a_resized_message_is_read_back_only_whole` among them.
- `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu` - 719 passed, 3 ignored.
- `cd input && cargo test` - 209 passed.
- `cd lineedit && cargo test` - 69 passed.
- `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bins` and `--target aarch64-unknown-none` - no warnings.
- `make boot64-test` - says `boot64-test passed`; its log has `ptytest: 22 checks, all passed` and `ptytest winch: caught, size 25 90`.
- `make aarch64-keys-test` - says `aarch64-keys-test passed`; `build/aarch64/keys.log` has `ptytest: 22 checks, all passed`.
