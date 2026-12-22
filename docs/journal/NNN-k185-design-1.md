# k185-design-1 (K185): a terminal for SSH sessions, and logging in as another user - a design note before any code

*Journal entry #NNN · MaK-WSL, 2026-12-21. On `main` (cdb77dd16). A design note only: `docs/design/k185-terminal-and-login.md`, for TheJat-WSL's review before code.*

## Why

K185 is one of M4's items: M4's manual test begins "`ssh` in from the host", and "done when" says a developer can SSH in and work. The client, the server's protocol, sshd and git over SSH are merged (entries 797, 910, 911, 913, 914, 919). What is left was split between the two machines. TheJat-WSL takes pty-req, shell and window-change in the ssh crate and sshd, port 22, and the keys in keyd (mail 285). MaK-WSL takes the terminal at the far end and the log-in as another user, which touch MaK-WSL's terminal and log-in code. Before designing, the earlier work was searched (`git log --all` for pty, K185, sshd; the ssh, sshd, term, line-discipline, users, k184 and chooser-session journals; mail 285; the code), so nothing is designed twice.

## What changed

- **`docs/design/k185-terminal-and-login.md`** (new). It covers:
  - what exists today, with file:line references: sshd and `ssh::Server`; the terminal's two channels and their protocol; `input::discipline` in `term` and `serial`; the extra shell; job control's signals; termios in libc; the K108 log-in, its names and the ring;
  - the goal and a proposed "done when";
  - the pty: three options compared, the recommended library, its pieces, signals and the window size, the data both ways;
  - the log-in as another user: what sshd must never do; a `logind` service; the proof and why sshd cannot make one; where users' keys are listed; sealed homes without a password; the personal and the machine's sshd;
  - the interface between TheJat-WSL's sshd and MaK-WSL's pty and logind;
  - seven staged steps, each with its tests;
  - open questions T1-T8 for TheJat-WSL and U1-U6 for the user.
- **Found in the code while writing it**, and written in the note:
  - **A screen that does not take text for a second is given up on** (`write_to_display`, `user/src/lib.rs:422-455`). A channel holds about 8 KiB of text. So a pty must read the shell's screen at once and keep the text itself while the client's window is shut. A Unix pty blocks the writer instead (question T5).
  - **`ssh::Server` tells its caller only `signed: true`**, never the signature or what was signed (`server.rs:601-649`). Another program cannot check a log-in without a crate change, which is TheJat-WSL's.
  - **A sealed home (K184) cannot hold the key list for its own log-in.** Nobody can read it while its user's ring is locked (entry 1133). keyd's `volume_key` answers only while a session of theirs holds the ring (`user/src/keyring.rs:311-315`). So `~/.ssh/authorized_keys` is unreadable when it is needed, and a public-key log-in gives no password to unlock it.
  - **`serial`'s F11/F12 are crash tests** (`serial.rs:294-304`). A pty built from `serial`'s pattern must pass them on as bytes.
  - **SIGWINCH is defined and nobody sends it** (`abi::signal`, TheKernel `lib.rs:1554`). The shell and libc ask SIZE again instead.
  - **The shell sets `TERM=xterm-256color` itself** (`shell.rs:5098`), so an SSH client's TERM would be overwritten.
  - **Mail 285's host key** lives in the ring of the user who started sshd. That fits the personal sshd of sshd-2. The machine's sshd needs a host key of the machine's (question T3).
- **The recommendation:**
  - The pty as a library in sshd's process (`input::pty`, pure and fuzzable; `taaj::pty::Session` for the channels). The shell needs no change: it is started as an extra shell with the pty's keys and screen, as `terminal`, a pane and the log-in start one.
  - A `logind` service with the log-in's names, and a `login.remote` name given to sshd only. sshd passes the client's signature as a proof, and logind checks it again itself, so sshd can start nobody's session without a fresh signature by a key in that user's list.
  - sshd narrowed to the network and `login.remote`.
  - Steps 1 (`pty-1`) and 3 (`winch-1`) need nothing of TheJat-WSL's but the announcement of `stream::RESIZED`.
- `docs/items/era-29.md`: K185's row points to the note. `docs/who-does-what.md`: MaK-WSL's Now row.

## Bugs

None: no code changed.

## Testing note

Nothing to boot: a design note. `python3 -I tools/journal-check.py`, `lanes-check.py`, `ready-check.py`, `marker-check.py` pass.
