# sshd-3 (K185 step 2): a terminal and a shell over SSH

*Journal entry #NNN · TheJat-WSL, 2026-12-21. On MaK-WSL's `winch-1` (6e084c6c1: k185-design-1, pty-1, pty-2, winch-1; TheKernel winch-1 db23f0d). K185's design note (docs/design/k185-terminal-and-login.md, MaK-WSL's, with TheJat-WSL's answers T1-T8): step 2 is TheJat-WSL's - the SSH server's `pty-req`, `shell` and `window-change`, and sshd running the shell on pty-2's `Session`.*

## Why

Until now TheTaaJ's sshd (sshd-1, sshd-2) ran commands only: `ssh host 'command'` worked, `ssh host` did not - OpenSSH asks for a terminal (`pty-req`) and a shell (`shell`), and both were refused. K185 is "log in over SSH and use the machine as at its screen". MaK-WSL's pty-1, pty-2 and winch-1 made the terminal on TheTaaJ's side: `input::pty::Pty` (the line discipline), `taaj::pty::Session` (a shell's input and output channels around it), and `abi::stream::RESIZED` (a new size told to the shell, which sends SIGWINCH). This step joins them to the SSH server.

## Design

**The protocol (ssh crate, `ssh::server`):**
- Two new questions for the program to answer, as `Login` and `Run` are:
  - `Question::Terminal { term, columns, rows, width, height, modes }` for a `pty-req`;
  - `Question::Shell` for a `shell`.
  Each yes or no becomes the request's SUCCESS or FAILURE, if a reply is wanted (RFC 4254 6.2, 6.5).
- **Where they are taken:** on the session channel only, and only before a command or shell runs (`exec` or `shell` after one is refused). A `pty-req` once: a second is refused. `window-change` only once a terminal is given: the last one is kept, for `take_resize()`. Anything else gets a FAILURE, as before.
- **Checked before asking:** the terminal name at most 256 bytes (TERM_MAX), the modes at most 4096 (MODES_MAX) and well formed - each an opcode 1 to 159 followed by a u32, ended by 0 (TTY_OP_END) or an opcode of 160 or more (RFC 4254 8: those end the parse). A malformed `pty-req` is refused without asking.

**sshd (user/src/bin/sshd.rs):**
- A shell with a terminal runs TheTaaJ's shell on a pty-2 `Session` of the size asked.
  - The shell is started as the built-in program it is (`taaj::start::start_built_in("shell", ...)`), with the session's input and output channels as its keys and screen.
  - Its environment is sshd's, with TERM the client's (`Session::environment`).
- **Each turn of sshd's loop** (`ShellSession::step`):
  - a new size goes to `Session::resize`;
  - the client's bytes go in as far as the session takes them;
  - the session's output goes out while the channel's window and sshd's own PENDING_MAX allow.
  - When the shell has ended and its output is out, the exit status goes back to the client.
- **When the client goes away:** sshd hangs up the session (the shell sees its input end, as a closed terminal's), waits up to HANG_UP_WAIT (50 ticks, half a second) and then stops the shell.
- **A shell with no terminal** (`ssh -T host`, or `ssh host < script`) runs `sh` with no file operand, its commands its input, as other systems' sshd run the user's shell.
- sshd's log says which: "running a shell on a terminal", "running sh, its commands its input".

**libc's `sh`:** with no file and no `-c`, `sh` reads its standard input to its end (at most 16 MiB, SCRIPT_MAX), then runs it as a script. Its usage says so ("sh [-eux] < SCRIPT").

## What changed

- ssh/src/server.rs: `Question::Terminal`, `Question::Shell`; `terminal()`, `take_resize()`; the CHANNEL_REQUEST handling; `modes_well_formed`; module docs. ssh/src/server/tests.rs: four tests; ssh/tests/openssh_server.rs answers the new questions (refused: those tests run commands).
- user/src/bin/sshd.rs: `Running`, `ShellSession`, `Command::start`'s arguments; the serve loop.
- libc/src/sh_system.rs, libc/programs/sh.c: `sh` with no file reads its input.
- tools/sshpty-test.sh, tools/sshpty-drive.py; Makefile `sshpty64-test`, `aarch64-sshpty-test`.

## Bugs

None found in testing: the code passed its tests on the first boot. So each new check was made to fail once on purpose (Testing note).

## Not done

- **`exec` with a terminal** (`ssh -t host command`) runs the command as before, without one: the command's output is right, but a program that asks for its terminal's size does not get it.
- **Terminal modes** are checked for their form and not applied: TheTaaJ's discipline has its own fixed modes (pty-1). An `ssh -tt` user sees TheTaaJ's line editing whatever their terminal sent.
- **The host key and the users' keys** are still files given on sshd's command line: K185 steps 5 and 7 (the host key in keyd, port 22, the keys in /etc/ssh/authorized_keys, the user's decision of 2026-12-21) come next.
- `ssh -T` runs `sh`, not TheTaaJ's own shell: `shell` reads keys and draws a screen, and has no script mode of its own.

## Testing note

- **Host:** `cargo test` in ssh/: 55 unit tests (4 new: a terminal then a shell; a terminal refused and the session going on; requests out of place or form, and a shell refused; modes and their form), the OpenSSH integration tests, all passed.
- **Boots**, under the lock, fix10 at sshd-3 (bd85f6d44; TheKernel db23f0d):
  - `sshpty64-test` passed: OpenSSH's `ssh -tt` on a pseudo-terminal of the host (tools/sshpty-drive.py: TERM=vt220, 30 x 100) - `stty size` "30 100", `echo $TERM` "vt220", the host's terminal resized to 40 x 120 and `stty size` "40 120", `forever sleep` and Ctrl+C ("forever was stopped", the prompt again), `exit` (ssh's status 0); then `ssh -T` with a script (`echo one from sh`, `exit 5`): its output and status 5. sshd's log: "running a shell on a terminal", "running sh, its commands its input", "2 connections served".
  - `sshd64-test` (sshd-2's seven connections) passed.
  - **The resize check made to fail:** with sshd's `Session::resize` call taken out, `sshpty64-test` FAILED at its step 4 ("typed b'stty size', did not see b'40 120'"); with it back, passed.
  - Then, one after another: `sshpty64-test` passed again; `aarch64-sshpty-test` passed (the same steps, emulated); `aarch64-sshd-test` passed.
- **`sh` reading its input:** `make libc-test` (13 host suites, sh's language among them) passed; `basics64-test` (`system`, `sh -c`) passed - "48 checks of the clock, signals and fsync passed".
