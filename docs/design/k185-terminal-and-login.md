# SSH sessions: a terminal for them, and logging in as another user (K185, MaK-WSL's half)

*Design note · MaK-WSL, 2026-12-21, branch `k185-design-1` (on main cdb77dd16, unmerged) · for TheJat-WSL's review before any code. **TheJat-WSL's files:** `ssh/`, `user/src/bin/sshd.rs` and its manifest, keyd and the `keyring` crate, `user/src/bin/init.rs`, the registry, libc beyond `spawn.rs`/`semaphores.rs`/`sched.rs`/`named.rs`, `idl/` and `protocols/`. **MaK-WSL's files:** the terminal side (`input/`, `console/`, `term.rs`, `serial.rs`, the shell's terminal side in `shell.rs`), the log-in (`user/src/bin/shell/login.rs`, `useradd` and its kin, the `users` crate), and the new pty code and log-in service proposed here. `kernel/abi` is TheKernel's and shared: every change to it is announced first. Nothing is built for this note. Guesses are marked **(guess)**. Line numbers are at cdb77dd16; `kernel/abi/src/lib.rs` at TheKernel 9580f86.*

## The item, and the split

- **K185** (`docs/items/era-29.md`): "SSH: a server and a client, keys from the key service". Built and merged: the client (`ssh-1`, entry 797; `ssh-rekey-1`, 910; `ssh-hosts-1`, 911), the server's protocol (`sshd-1`, 913), the `sshd` program (`sshd-2`, 914), git over SSH (`git-ssh-1`, 919).
- **M4** (`docs/milestones.md:98`): "a developer can SSH in and work on it". Its manual test begins "`ssh` in from the host" (`docs/milestones.md:107`). That needs an interactive shell, so a terminal at the far end.
- **The split, as agreed:**
  - TheJat-WSL: the server side of `pty-req`, `shell` and `window-change` in the ssh crate and sshd; port 22; host and user keys kept in keyd (the signer trait, mail 285).
  - MaK-WSL (this note): **(a)** a terminal for an SSH session; **(b)** logging in as another user over SSH, without sshd being administrator-powerful.

## 1. What exists today

### sshd and the server protocol

- **`ssh::Server` asks its caller two questions** (`ssh/src/server.rs:71-79`):
  - `Question::Login { user, key, signed }`;
  - `Question::Run { command }`.
- **The signature is checked inside the crate** (`authenticate`, `server.rs:601-649`). It covers the session id, then the request up to the signature (RFC 4252 7). The caller is told only `signed: true`, never the signature or the signed bytes.
- **Only `exec` is taken** (`server.rs:758-773`). `env`, `pty-req`, `shell`, `subsystem` and a second `exec` get CHANNEL_FAILURE (the comment at `:768`).
- **`sshd` (`user/src/bin/sshd.rs`)**: port 2222. It reads `$HOME/.ssh/authorized_keys` for each connection (`authorized`, `:118`), and lines with options are passed over. Whatever name the client gives, it logs in the user who started sshd (header, `:8-15`; the answer, `:269-278`).
- **How a command runs:** `sh -c COMMAND` with three new channels and sshd's own names (`Command::start`, `:372-403`; `Given { ..., no_log: true, services: true }` at `:382`).
  - The output and errors go to the client as the window allows (`step`, `:425-500`).
  - The status is sent once both outputs have closed (`:497`): 0-255 as it is, a signal or fault as 255.
  - A client that goes away kills the command (`stop`, `:503`).
- **The header says what is missing** (`sshd.rs:31-33`): "logging in as another user (K108's users: the command started as them, by init), terminals and shells (pty-req), port 22".
- **sshd's names** (`user/manifests/sshd.manifest`): files, tmp, mnt, dev, proc, init, net. Every command gets them.

### How an interactive shell gets its terminal

**The terminal is a program at the other end of two channels.** The shell's **keys** come in on one channel (receive). Its **screen** goes out on another (send). The protocol on both is `kernel/abi`'s:

- **The screen** (`abi::display`):
  - `TEXT` (2, `lib.rs:2833`): bytes to show. `abi::stream::DATA` is the same byte (`lib.rs:2001`), so a program's printed text is a stream message.
  - `SIZE` (10, `:2907`): comes with one handle; the terminal answers `size_answer(columns, rows)` on it.
  - `MODE` (12, `:2945`): one byte of `MODE_CANONICAL | MODE_ECHO | MODE_SIGNALS | MODE_PASTE`. termios's `c_lflag`, the part that is here.
  - `READ` (13, `:2961`): the reader waits for the next piece. Until then, keys typed are kept unseen.
  - Others the shell sends a terminal: `PANE` (22, `:3009`), `DIRECTORY` (25), and the display's own commands passed along (STALL, KEYS, LAYOUT...).
- **The keys:** pieces of bytes, sent as they are with no DATA byte in front. In the canonical mode a piece is a whole line with its `\n`; in a raw mode it is one key. Ctrl+C is sent alone as `\x03`. Pieces that are not typed begin with a zero byte: `stream::LAUNCH`, `OPEN`, `PANE`, `START_IN`, `LITERAL` (`lib.rs:1999-2135`).
- **One piece of logic for the line discipline: `input::discipline::Discipline`** (`input/src/discipline.rs:103`; `key` `:202`, `read` `:157`, `set_mode` `:190`, `has_room` `:140`). It is host-tested (entry 203). Two programs drive it today:
  - `term` (`term.rs`): MODE at `:2007`, READ at `:2012`, SIZE at `:2017`, a window resized at `:2642`.
  - `serial` (`user/src/bin/serial.rs`): the PL011/16550 port. Bytes from the far terminal are decoded by `input::serial::Decoder` (`input/src/serial.rs:70`): CR becomes Enter, DEL becomes Backspace, escape sequences are held whole, and `flush` ends a lone ESC. They then go through the discipline (`serial.rs:289-306`). TEXT, MODE, READ and SIZE are handled at `serial.rs:345-373`, and SIZE is answered 80x24.
  - **`serial` is already "a terminal whose far end is a byte line"**, which is what an SSH channel is. Its F11 and F12 are deliberate crash tests (`serial.rs:294-304`). They must not be copied into anything a remote client types to.
- **A shell with its own keys and screen.** A shell started with both standard input and standard output is an "extra" shell (`shell.rs:5017-5018`). Its keys are its standard input and its screen is its standard output. It never runs the log-in (`:5107`). `terminal` (`open_terminal`, `:1737`) and a new pane (`open_pane`, `:1782`) start one this way. So does the log-in's user session (`login.rs:568-569`).
- **The shell's line editing:** at the prompt the shell asks for raw keys (`MODE_SIGNALS | MODE_PASTE`, `shell.rs:975`) and edits the line itself (`lineedit`, J83). It asks SIZE at each prompt for its width (`columns`, `:1082`; `size`, `:1935`). While a program runs, the terminal's discipline edits lines. After each foreground job the shell puts `MODE_DEFAULT` back (`wait_for`, `:2981`, the call at `:2989`).
- **A program's input from the keyboard:** a program in the foreground is given a channel with `abi::startup::KEYBOARD` (`lib.rs:1801`; set by the shell at `shell.rs:2873`). Before it waits, it sends `stream::WANT` up the channel (`taaj::Input::read`, `user/src/lib.rs:312-345`). The shell then sends READ to the terminal and passes the next piece on as DATA.
  - `j57-7` (pushed, **unmerged**) hands this keyboard input on through an exec. init gives it DELEGABLE (TheJat-WSL's yes, mail 351).
- **Signals come from the shell, not the terminal.**
  - Ctrl+C (`\x03`) sends SIGINT to the foreground job's programs (`shell.rs:3351-3372`).
  - Ctrl+Z (`\x1a`) sends SIGTSTP (`:3384-3398`).
  - The keys channel closing is a hang-up: SIGHUP to the foreground job (`:3412-3418`). At the prompt it is SIGHUP to every job, and the shell ends (`:5156-5175`).
- **SIGWINCH exists and nobody sends it** (`lib.rs:1554`, ignored by default at `:1565`). A size change is only seen by asking SIZE again.
- **termios in libc** (`libc/include/termios.h:1-19`, `libc/src/terminal.rs`, `libc/c/termios.c`, `libc/c/ioctl.c`):
  - `tcsetattr` sends MODE with ICANON, ECHO and ISIG (`__taaj_tty_mode`, `terminal.rs:42`).
  - `TIOCGWINSZ` asks SIZE, waiting up to 1 s (`__taaj_tty_size`, `:64`; `ioctl.c:50`).
  - The terminal is the screen channel: standard output if it is the screen, else standard error (`terminal()`, `:25`).
  - `isatty` (`libc/src/descriptors.rs:1166-1182`) is true for: standard output with `SCREEN`, standard input with `KEYBOARD`, and always for standard error.
- **TERM:** the shell sets `TERM=xterm-256color` as its own variable, not exported (`shell.rs:5098`). That is what `console::Grid` reads (entry 521).
- **A screen that stops is given up on.** `write_to_display` (`user/src/lib.rs:422-455`) waits at most 1 s (`PATIENCE`, 100 ticks) for room on the screen's channel, then drops the text. A channel holds 32 messages (`CHANNEL_QUEUE_MAX`), and a TEXT message is at most 255 bytes, so about 8 KiB. **So a pty must read the screen at once and keep the text itself**, whatever the client's window says (section 3.4).
- **Copies to the kernel's log:** what is printed to a screen is also written to the kernel's debug log (`user/src/lib.rs:177-197`), but only by a program with the LOG right (K111, `may_log`, `:228`). sshd starts commands with `no_log` (`sshd.rs:382`), so a remote session's output is not in the log. That must stay so.

### How the log-in works today (K108)

- **Who does it:** the first terminal's shell. It is init's, and holds every name (`login.rs:1-17`, `log_in` `:321`).
- **What it does, once users exist:**
  - it reads `/etc/users` (`users` crate);
  - it asks for a name and a password on its own terminal, with no echo (`read_typed`, `:138`);
  - it checks them (`users::Logins::attempt`: Argon2id, a back-off per name).
- **Then, on Welcome** (`:419-433`):
  - **The user's key ring:** keyd's `Session(number, password)` through `keyring.admin` (`user_ring`, `:453`; `user/src/keyring.rs:268`).
  - **Their files' key** (K184), given to the file service with a hold (`user_key_give`, `:808`). keyd's `volume_key` is **LOCKED unless a session of theirs holds the ring unlocked** (`keyring.rs:311-315`).
  - **The session** (`session`, `:485`):
    - `/var/...` marks who is at the keyboard (`mark_session`, `:743`);
    - a non-administrator gets a door and a file chooser of their own (chooser-session-2, entry 1110; `session_door`, `:633`);
    - their names come from the registry's Give (`user_names`, `:867`): a view of their home as `files` and `files.look`, their own `/tmp`, their ring as `keyring`, and `USER_NAMES` (`:764`: init, imaged, net, audio, power.watch, settings, mnt.look, windows, screen.text, dev);
    - their shell is started through init in their home, with a copy of the screen and keys passed on (`:568-608`).
  - An administrator gets every name instead (`Grant::Shell`).
- **What makes the log-in powerful** is what it holds: the root's read-write `files`, `registry.give`, `keyring.admin`, `tmp`. `docs/design/users.md:62-95` explains why each one is needed.
- **A session's group:** init puts `shell` and `term` in the sessions' group, each in its own (`init.rs:142`, `group_for` `:157-163`). That is the CPU share K100 gives a session. No other per-session limit exists today **(guess, from the code read: none found)**.
- **Mail 285 (TheJat-WSL, keys in keyd):** sshd's host key is the kept key `ssh-host` in **the ring of the user who started sshd**. The ssh crate's `Identity` becomes a signer trait (`public()`, `sign()`). That fits sshd-2's mode (a personal sshd). The machine's sshd of part (b) needs a host key that is the machine's, not a user's (question T3).

## 2. The goal, and "done when"

**Goal:**
- `ssh -t user@host` gives that user their own shell on TheTaaJ with a real terminal: line editing, a raw mode for full-screen programs, Ctrl+C and Ctrl+Z to the foreground job, the window's size and its changes, the client's TERM.
- `ssh user@host COMMAND` runs as that user.
- sshd itself can start nobody's session without that user's signature.

**Done when** (proposed, for the user):
1. `ssh -t` from OpenSSH on the host gets TheTaaJ's shell.
   - The prompt is edited (arrows, history, Tab); `stty size` gives the client's size; `stty raw` works; a C program's `tcsetattr` and `TIOCGWINSZ` work.
   - Ctrl+C stops `yes > /dev/null`; Ctrl+Z and `fg` work.
   - Resizing the client's window changes `stty size`, and a program that catches SIGWINCH is told.
   - `exit 3` ends the session with status 3; closing the connection sends SIGHUP to what runs.
2. With users made, `ssh ann@host` logs in **ann**: her home view, her `/tmp`, her ring where it can be unlocked (section 4.5), not the machine's names. A key in bob's list does not let anyone in as ann.
3. sshd's own names are only the network, the log-in service's remote door and its host key. A broken sshd can start no one's session without a fresh signature by a key in that user's list.
4. Tested every night on both CPUs: `sshd64-test`/`aarch64-sshd-test` grown, or a new `sshpty64-test`, with OpenSSH's `ssh -tt` driven through a host pty.

## 3. (a) A terminal for an SSH session

### 3.1 Who serves it: three options

| | (1) A library in sshd (`input::pty` + `taaj::pty`) | (2) A `pty` program per session | (3) The shell speaks bytes |
|---|---|---|---|
| What runs | sshd's connection thread drives the discipline. It holds the shell's keys (send) and screen (receive), as `serial` does | A small program with no names, between sshd's byte channels and the shell's two channels | The shell turns its own screen messages into bytes, and answers SIZE/MODE itself |
| Changes to the shell and programs | None (the extra-shell path) | None | Every program's SIZE and MODE go to the shell, and its job loop gets a terminal inside it |
| Changes to sshd | A `Pty` beside `Command`, the same `waits`/`step`/`stop` shape (`sshd.rs:347-521`) | sshd starts a program and speaks bytes to it, as to `sh -c` today, plus a size message | As (2) |
| A bug's reach | sshd's process: every connection (4 threads) | One session | The shell |
| Latency per key | No extra hop | One more process and two more messages a key **(guess: tens of µs under KVM; measure)** | None |
| Kept in step with `abi::display` | In the library, which `term` and `serial` share | The same library, in the program | The shell |

**Recommended: (1), the library, written so (2) is a small `main` around the same code.**
- The logic is pure and host-tested, like `Discipline`, and fuzzable. That makes a crash unlikely.
- It is what `serial` already does.
- It adds no process to a session.
- The pty sees nothing sshd does not see already: every byte of the session passes through sshd decrypted.

If TheJat-WSL wants a session's bug kept away from the other connections, (2) is a day's work on top (question T1).

### 3.2 The pieces (MaK-WSL's)

- **`input::pty` (new, pure, host-tested, no `taaj`).** It holds `Discipline`, a `Decoder`, the size, TERM and the output translation. It is fed bytes and messages, and says what to send where (section 5's interface). It does five things:
  - **The client's bytes → keys.** Each byte goes through `input::serial::Decoder`, as the serial line's do (Enter arrives as CR, Backspace as DEL, sequences whole). Then through `Discipline::key`: the echo goes to the client, the pieces to the shell. **`Input::Function`'s F11/F12 are passed on as their bytes**, never treated as `serial`'s crash tests.
  - **Screen messages → client bytes:**
    - `TEXT`: its bytes, with `\n` written as `\r\n` (termios's ONLCR, Linux's default, which a client in raw mode expects; `term` and the serial console never needed it).
    - `MODE`: `Discipline::set_mode`. `MODE_PASTE` is also written to the client as `ESC [ ? 2004 h`/`l`, so the client brackets its pastes. The brackets pass through as keys, as `term`'s do.
    - `READ`: `Discipline::read`.
    - `SIZE`: answered at once on the handle it brought, with the size from pty-req or the last window-change. 80x24 if the client said 0.
    - `PANE`, the display's commands, `DIRECTORY`, `READER`: dropped, and any handles closed. A remote terminal has no panes, and the display is not its to stall.
  - **The size:** `resize(columns, rows)` keeps it. From step 3 it also gives the shell a RESIZED piece (section 3.3).
  - **The end:** the shell's screen closed by every writer means the session's output is over.
- **`taaj::pty::Session` (new, `user/src/pty.rs`, MaK-WSL's): the channels around `input::pty`.**
  - It makes the two channel pairs. The shell's ends are handed out once (`ShellEnds { keys, screen }`).
  - It sends pieces on the keys channel, holding them when the queue is full (`input::held::Held`, as `serial` and `term` do).
  - It takes screen messages with their handles.
  - It keeps up to `OUTPUT_MAX` (proposed 1 MiB) for a client whose window is shut. Past that it stops reading the screen, and programs drop text after their 1 s (`write_to_display`), as on a stalled console. This is the one place the remote terminal is worse than a Unix pty, which blocks the writer (question T5).

### 3.3 Signals and the window size

- **Ctrl+C, Ctrl+Z, hang-up: no change.**
  - With `MODE_SIGNALS` the discipline sends `\x03` alone, and the shell sends SIGINT to the foreground job (`shell.rs:3351`). Ctrl+Z is the same (`:3384`).
  - In a raw mode without signals the program gets the key, as on the console.
  - sshd closing the keys channel (the client gone, or CHANNEL_CLOSE) is the hang-up of `shell.rs:3412` and `:5156`.
- **SIGWINCH: a new piece on the keys, `stream::RESIZED` (`"\0resized\0"`, an `abi` addition, announced).**
  - The terminal sends it when its size changes. That is the pty on window-change, and `term` when its window is resized (`term.rs:2642`), so both behave alike.
  - The shell sends SIGWINCH to the foreground job's programs, as it sends SIGINT. At the prompt it redraws the line at the new width.
  - Programs then ask SIZE, as `TIOCGWINSZ` does today. The size itself stays a question to the terminal, so `abi::display::SIZE` does not change.
  - It is not typed: like LAUNCH, a key's bytes never begin with a zero byte followed by "resized".
- **TERM:** the client's TERM from pty-req goes into the shell's environment at its start (`start_with_environment`, as sshd passes its environment today). The shell takes TERM from its environment when it is there, and keeps `xterm-256color` otherwise (a one-line change at `shell.rs:5098`, MaK-WSL's). The far end's terminal reads the sequences, not `console::Grid`, so its own name is the right one.
- **pty-req's terminal modes** (RFC 4254 8): kept but not applied in step 1. The shell sets the modes it wants (raw at the prompt, `MODE_DEFAULT` for a job), and the rest of termios has nothing here to switch (`termios.h:6-12`). VINTR, VERASE and the like stay Ctrl+C, Backspace, Ctrl+U, Ctrl+D (question T6).

### 3.4 The data both ways, EOF and the end

- **Client → session:** `server.take_input()` → `Session::input(bytes)`, only while `Session::input_room()`. As sshd's `Command` does (`INPUT_MAX`, `sshd.rs:425-431`): a session that does not read keeps the client waiting, and memory stays bounded.
- **Session → client:** `Session::step(|bytes| server.write(bytes))`, while `server.pending() < PENDING_MAX`. Nothing goes to `write_error`: a terminal has one output, as with OpenSSH's sshd in pty mode.
- **The client's CHANNEL_EOF in pty mode: ignored.** The user's Ctrl+D is a byte the discipline reads. OpenSSH's client sends EOF only when its own input ends.
- **CHANNEL_CLOSE or the connection gone:** `Session::hang_up()` closes the keys channel. The shell gets SIGHUP to its jobs and ends (shell.rs, above).
- **The end:** the shell's process ends, then the screen's last message is sent, then `server.exit(status)`. That is sshd-2's order: the status after the output (`sshd.rs:495-498`).

## 4. (b) Logging in as another user

### 4.1 What sshd must never be able to do

- Start any user's session without a **fresh signature by a key in that user's list**, made over this connection's session id.
- Hold the root's `files`, a home's view, `registry.give`, `keyring.admin`, `init.services`, or any user's ring.
- Choose which names a session gets.
- Read any user's `authorized_keys`. It does not need to.
- Let a remote session write the kernel's log (no LOG right), open windows on the local desktop (`windows`, `screen.text`), or read the keyboard (`keys`).

A broken sshd can still do what a broken OpenSSH sshd can: watch and hijack the sessions of the users who really log in while it runs. That is not avoidable without the client's help.

### 4.2 A log-in service: `logind` (new, MaK-WSL's)

The shell's log-in (`login.rs`) cannot serve sshd: it is busy in its own session (`session`'s loop, `login.rs:591-608`), and it is the console's. So a small service, `logind`:

- **Started by init** with the log-in's names: the root `files`, `files.look`, `tmp`, `registry.give`, `keyring.admin`, `init`. These are the ones login.rs uses, minus `windows`. That is a line in init's table (TheJat-WSL's).
- **The rest of login.rs's session code moves into a module both use** (`user/src/session.rs`, or `users::session` for the pure part): `user_ring`, `user_key_give`/`take`, `user_names`, `make_home`, and starting the shell. So the two log-ins stay one rule.
- **One name for sshd: `login.remote`**, given by init to sshd only. Its requests:
  - `CHECK { user, key }`: would this key do? For the client's question before it signs (PK_OK). Answered from the list, and rate-limited per user.
  - `START { user, proof, kind, ends }`: section 4.3 and section 5.
- **logind's own checks:**
  - the user exists in `/etc/users`;
  - the key is in their list (section 4.4);
  - the proof is good and fresh (section 4.3);
  - the session count (proposed: 4 per user, 16 in all);
  - administrators over SSH only if the user allows it (question U2).

  Its log has the user's number, the key's fingerprint, the peer address sshd gives and the result, as login.rs logs numbers, not names (`login.rs:423`).
- **The session it starts:**
  - their home view, their `/tmp`, their ring if it can be had (section 4.5);
  - `REMOTE_NAMES`, a narrower list than `USER_NAMES`: init, imaged, net, dev, settings. **Not** `windows`, `screen.text`, `audio`, `mnt.look` or `power.watch`: a remote user does not draw on, sound in, or read the sticks of the PC in front of someone else (question U3);
  - started through init with no LOG, in its own group (`group_for`);
  - not marked in `users::session::FILE`, which says who is **at the keyboard**: hibernate and the machine's chooser read it (`login.rs:740-743`).

  The shell's stdin and stdout are the pty's shell ends sshd handed over. For `exec`, `sh -c COMMAND` gets the three channel ends.
- **logind keeps the session's process.** It tells sshd the status on the session channel. When sshd closes that channel, or sshd ends, logind ends the session: exec's command at once (sshd-2's rule), a shell through the hang-up.
- **At the end:** the names are given up, the files' key taken back (`user_key_take`), the ring channel closed.

### 4.3 The proof, and why sshd cannot make one

- **What the client signed** (`server.rs:632-636`): `string(session_id) || payload` up to the signature. The payload holds the user's name, `ssh-connection`, `publickey`, TRUE, `ssh-ed25519` and the key's blob.
- **The ssh crate change (TheJat-WSL's):** `Question::Login` gains `proof: Option<Proof { signed: Vec<u8>, signature: [u8; 64] }>` when `signed`. The crate still checks it first, as now.
- **sshd passes the proof to logind, which checks it again itself.** It parses `signed`, links the ssh crate's reader, which is `no_std` (a small `ssh::auth::parse_signed` would help), and checks four things:
  - the name in it is the user asked for;
  - service, method and algorithm are those above;
  - the blob is the key;
  - the Ed25519 signature is good.
- **Freshness, step 1:** logind keeps the session ids it has accepted (the last 4096, since its start) and refuses one used before.
  - sshd cannot sign for a user, so the only proofs it can show are ones a real client made.
  - Replaying one later is refused while logind runs.
- **Freshness, later (with the host key in keyd):** the session id is the first exchange hash H, which only the host key signs. If that signing goes through keyd and keyd remembers what it signed in the last minute (`LOGIN_GRACE`, `sshd.rs:65`), logind can refuse any session id that the host key did not sign just now. This closes the replay of a proof captured before a restart. It is keyd's (TheJat-WSL's): question T4.
- **Rejected: logind doing the key exchange itself** (OpenSSH's monitor holds the host key). It would move the protocol into the trusted program, the opposite of the aim.

### 4.4 Where a user's keys are listed

- **Not in the home when the home is sealed.** On a disk with per-user keys (K184) a home is sealed with its user's key, and nobody can read it while their ring is locked (entry 1133, point 2). An administrator cannot either. So `~/.ssh/authorized_keys` cannot be read before the log-in it is for.
- **Proposed:** `/etc/ssh/authorized/NAME`, the same lines sshd-2 reads (Ed25519; lines with options passed over), as OpenSSH's `AuthorizedKeysFile /etc/ssh/authorized_keys/%u`.
  - Written by an administrator: `sshkey add NAME LINE`, `sshkey list NAME`, `sshkey remove NAME N`, the shell's user commands beside `useradd` (`login.rs:948`).
  - A user changes their own through logind on their session's channel (a later step).
  - A user's view cannot reach `/etc`, so no session can add a key for anyone (users.md, item 1).
  - `userdel` removes the file.
- **Disks without per-user keys:** the home's `~/.ssh/authorized_keys` could be read too. Proposed **not**: one place, one rule (question U1).

### 4.5 The ring and the files' key without a password

Public-key login gives the server no secret. So:

- **The ring unlocked already** (the user logged in at the PC): logind gets the files' key with `keyring.admin`'s `volume_key`, which answers while any session of theirs holds the ring (`keyring.rs:311-315`). The home is readable.
  - The session's `keyring` needs keyd to give a second channel to an unlocked ring without the password: a `Join(user)` on `keyring.admin`, refused when the ring is locked. That is keyd's, TheJat-WSL's (question T2).
- **The ring locked, with a terminal:** logind asks on the session's own terminal "Password for ann's files:". It reads the keys itself, as login.rs's `read_typed` does, with no echo, before the shell starts. Then it calls `Session(number, password)`.
  - No ssh crate change is needed (no keyboard-interactive).
  - The password passes through sshd's memory decrypted, as any typed byte does.
- **The ring locked, `exec` (no terminal):** refused with "ann's files are locked: log in with `ssh -t` once, or at the PC". Or run with the home unreadable (question U4).
- **A disk without per-user keys:** none of this. The home view works, and the ring is as above.

### 4.6 The two kinds of sshd

| | Personal sshd (sshd-2, today) | The machine's sshd (this part) |
|---|---|---|
| Started by | A user, at their shell (`sshd ... &`) | init, as a service: off on a fresh machine; `service start sshd` until the next boot, or `service enable sshd` - kept on at every boot in `/etc/init/enabled`, which only init writes, until `service disable sshd` (sshd-boot-1, the user's decision of 2026-12-22) |
| Port | 2222 (or any above 1023) | 22: the network's narrow `net.ssh` - "net" and a listener on port 22, never net.admin (sshd-k7; first planned as a socket handed over by init) |
| Logs in | The user who started it, with sshd's names | Any user, through `login.remote` |
| Keys | `$HOME/.ssh/authorized_keys` | `/etc/ssh/authorized/NAME`, read by logind |
| Host key | A file (`-h`; the user's ring, `ssh-host`, was mail 285's plan) | The machine's: `host.ssh-ed25519` in the system ring, signing in keyd through `keyring.host` (T3; built in sshd-k7) |
| pty | `taaj::pty::Session` with a shell of sshd's names | The same, with the user's shell started by logind |

sshd chooses the mode by whether it was given `login.remote`. Without it, it behaves exactly as today.

## 5. The interface between sshd (TheJat-WSL's) and the pty and logind (MaK-WSL's)

**From the ssh crate (TheJat-WSL's; the names are proposals):**
- `Question::Terminal { term: String, columns: u32, rows: u32, width: u32, height: u32, modes: Vec<u8> }`: pty-req, answered yes or no.
- `Question::Shell`: the `shell` request, after a Terminal or not (a shell with no pty: question T7).
- `Server::take_resize() -> Option<(u32, u32, u32, u32)>`: the last window-change (no reply is wanted).
- `Question::Login { ..., proof: Option<Proof> }` (section 4.3).
- `exit(status)` and `write` as today. In a pty session the client's EOF does not end the input.

**The pty (MaK-WSL's, `taaj::pty`):**
```rust
pub struct Terminal<'a> { pub term: &'a str, pub columns: u16, pub rows: u16, pub modes: &'a [u8] }
pub struct ShellEnds { pub keys: Handle /* the shell's standard input, receive */, pub screen: Handle /* its standard output, send */ }
impl Session {
    pub fn new(terminal: &Terminal) -> Result<(Session, ShellEnds), Error>;
    pub fn input(&mut self, bytes: &[u8]);                 // the client's bytes
    pub fn input_room(&self) -> bool;                      // take more from the server only if so
    pub fn resize(&mut self, columns: u16, rows: u16);     // window-change
    pub fn waits(&self, waits: &mut Vec<[Handle; 2]>, room: bool); // as Command::waits
    pub fn step(&mut self, to_client: &mut dyn FnMut(&[u8]));      // screen to client, SIZE answered, ESC flushed
    pub fn deadline(&self) -> Option<u64>;                 // a lone ESC's flush (Decoder::flush)
    pub fn screen_closed(&self) -> bool;                   // all output taken
    pub fn hang_up(&mut self);                             // client gone: the keys closed
}
```
- In sshd-2's mode, sshd starts `shell` with `Given { input: Some(ends.keys), output: Some(ends.screen), screen: false, no_log: true, services: true }` and `TERM=...` in its environment, and waits for its process as for `sh -c`.
  - `screen: false`: the shell is not told its output is the screen. It is an extra shell either way, and gives its own children SCREEN itself (`shell.rs:2870`).

**logind's `login.remote` (MaK-WSL's; the messages go in `idl/login.idl`, which TheJat-WSL reviews as every IDL):**
- `CHECK [user] [key 32]` → `YES | NO`.
- `START [user] [peer] [proof: signed, signature 64] [kind: SHELL term columns rows | EXEC command]`, with handles:
  - `SHELL`: the pty's `keys` and `screen` shell ends, and a session channel's end;
  - `EXEC`: stdin's receive end, stdout's and stderr's send ends, and a session channel's end.

  The answer is `STARTED | REFUSED [why] | LOCKED`. `LOCKED` means the files are locked and there is no terminal to ask on. The handles are taken whatever it answers, as the registry's Give does.
- **On the session channel, logind → sshd:** `ENDED [status i64]`, once. sshd turns it into `server.exit` as sshd-2 does (0-255, else 255).
- **sshd → logind:** closing the session channel ends the session.
- `RESIZE` does not go to logind: the size is the pty's, in sshd.

## 6. Steps, each a branch with its tests

| # | Branch | Whose | What | Test |
|---|---|---|---|---|
| 1 | `pty-1` | MaK-WSL | `input::pty` and `taaj::pty::Session`; no ABI change | Host: keys through Decoder and Discipline (lines, Backspace from DEL, CR as Enter, a lone ESC flushed, F11/F12 as bytes), ONLCR, SIZE answered with the set size and 80x24 for 0, MODE/READ as `serial`'s, PANE's handles closed, `OUTPUT_MAX` held then stopped, paste brackets. A fuzz target (`tools/fuzz.sh`). Mutations: no ONLCR, SIZE not answered, F12 honoured |
| 2 | `sshd-3` | TheJat-WSL | `pty-req`, `shell`, `window-change` in `ssh::Server`; sshd-2's mode runs `shell` on a `Session` | Crate tests against OpenSSH's `ssh -tt` (`tests/openssh_server.rs`). Boot: `sshpty64-test` / `aarch64-sshpty-test`: the host drives `ssh -tt` through a Python pty (`python3 -I`, `pty.fork`, `TIOCSWINSZ`), types `stty size` (the set size), `echo $TERM` (the client's), `stty raw 3` with three keys, `sleep 30` then Ctrl+C (back at the prompt within 2 s), `cat` then Ctrl+Z and `fg`, a resize then `stty size` again, `exit 3` (status 3) |
| 3 | `winch-1` | MaK-WSL | `stream::RESIZED` (TheKernel `abi`, announced); the shell sends SIGWINCH to the foreground job and redraws its line; `term` and the pty send RESIZED; TERM from the environment | Host: the marker read only whole. Boot: a C program `cwinch` that catches SIGWINCH and prints `TIOCGWINSZ` - in boot64-test after K40's resize, and in sshpty64-test after a window-change |
| 4 | `logind-1` (**built 2026-12-22**, journal NNN-logind-1; its boot check is logind's ready line, its requests tested in step 5) | MaK-WSL (+ init's line, TheJat-WSL) | `logind`, login.rs's session code shared, `idl/login.idl`, `/etc/ssh/authorized/NAME` and `sshkey` | Host: the proof (good; another user's name; another key; another service or method; truncated; a session id used twice; a signature of another session) and 8 mutations. Boot: logind answers CHECK and refuses START without a proof |
| 5 | `sshd-4` (**built 2026-12-22** by MaK-WSL in TheJat-WSL's place, journal NNN-sshd-4: the `sshd` service, started when asked, `net` and `login.remote` only, a host key per start until step 7; its test `sshusers64-test`) | TheJat-WSL | sshd with `login.remote`: the proof in `Question::Login`, exec and shell through logind; its manifest narrowed to net and `login.remote` | Boot `sshusers64-test`: `useradd ann`, `useradd bob`, a key each; `ssh ann@` runs `pwd` (her home) and `ls /` (her view only); ann's key as bob refused; a stranger refused; `ssh -t ann@` gets her shell; sshd killed mid-session, and logind logs her files locked again; no `keyring.admin` or root `files` in sshd's `services` |
| 6 | `logind-2` | MaK-WSL (keyd's Join too, since TheJat-WSL is away; built 2026-12-22, unmerged) | The ring and the files' key: joined when unlocked, asked on the terminal when locked, `exec` refused when locked | `user-keys-test` grown: ann at the PC, then `ssh ann@` reads her sealed home; ann logged out, `ssh -t` asks her password, `ssh ann@ cat ~/x` refused LOCKED (written as its own test, `sshkeys64-test`, in sshd-k7; for the night) |
| 7 | `keyhost-1` and `sshd-k7` (**built 2026-12-22** by MaK-WSL, as TheJat-WSL is away; journals NNN-keyhost-1 and NNN-sshd-k7, unmerged): keyd's and logind's half, then sshd's - the ssh server signing through a `HostSigner`, sshd's host key `host.ssh-ed25519` from `keyring.host` (waiting for a locked ring, opened again after keyd's restart), port 22 by `net.ssh` | TheJat-WSL (built by MaK-WSL) | Port 22 and the machine's host key in keyd (`keyring.host`); keyd remembering signed session ids for logind (`Fresh`) | Host: the host key's name and kind, a signature fresh once in 2 minutes, a full record failing closed, logind's decision; the server's signer (H signed once, exactly; a signer that fails or signs with another key ends the exchange); `net::ports`. Boot (written, for the night): `sshusers64-test` on port 22, the same host key after `service kill sshd`; `sshkeys64-test` (row 6's checks, on a disk with per-user keys) |

Steps 1 and 3 need nothing of TheJat-WSL's but the announcement. Step 2 needs step 1. Steps 4 and 5 can be built in parallel once section 5 is agreed.

## 7. Open questions

**For TheJat-WSL:**
- **T1.** The pty in sshd's process (recommended) or a `pty` program per session?
- **T2.** keyd: a `Join(user)` on `keyring.admin` that gives a session channel to a ring that is already unlocked, refused when it is locked? Without it, an SSH session has no `keyring` unless the password is typed.
- **T3.** The machine's sshd's host key: a kept key in the system ring (keyd's admin side), or a file only init and sshd read? Mail 285's `ssh-host` in the starter's ring stays for the personal sshd.
- **T4.** Should keyd remember the exchange hashes it signed for a host key (a minute), so logind can check freshness across restarts? Or is logind's own list of used ids enough?
- **T5.** A screen whose reader is far away: is 1 MiB held in the pty, then the 1 s drop of `write_to_display`, acceptable? Or should a program at an SSH terminal wait instead of dropping, which means a startup flag or a change to the drop rule in `taaj`?
- **T6.** pty-req's modes: ignore them in the first step (proposed), or map ECHO/ICANON/ISIG to the first MODE?
- **T7.** `shell` without `pty-req` (`ssh -T host` with input piped): run `shell` on a pty anyway (simplest, a terminal of 80x24 with no echo), or `sh` reading its input, as OpenSSH runs the login shell with pipes?
- **T8.** The `Question::Login` proof as `{ signed, signature }`, and `Question::Terminal`/`Shell`/`take_resize` as in section 5: the right shape for the crate?

**For the user:**
- **U1.** Users' SSH keys in `/etc/ssh/authorized/NAME`, written by an administrator (`sshkey add`), and not in the home (which may be sealed)? Or the home's `~/.ssh/authorized_keys` as well on disks without per-user keys?
- **U2.** May administrators log in over SSH? Proposed: off until turned on (a setting), as OpenSSH's PermitRootLogin is often set; with it on, an administrator's SSH session has every name, as at the PC.
- **U3.** A remote session's names: no windows on the PC's screen, no sound, no sticks, no battery watch (proposed). Any of these wanted over SSH?
- **U4.** A user whose files are locked and who runs `ssh host COMMAND` (no terminal): refused (proposed), or run with their home unreadable?
- **U5.** On a machine with no users made (open, K108): may the machine's sshd log anyone in? Proposed: no; there, only a personal sshd (sshd-2's mode) is used.
- **U6.** How many SSH sessions at once (proposed: 4 per user, 16 in all), and should a user be told at the PC that someone is logged in as them over SSH?

## The user's decisions (2026-12-21)

- **U1 - users' SSH keys:** in `/etc/ssh/authorized/NAME`, outside the encrypted home, managed by an administrator (`sshkey`). A locked home is never read for a login.
- **U2 - administrators over SSH:** off until a setting turns it on. Ordinary users may log in.
  - **The setting is guarded (settings-guard-1, 2026-12-22):** `ssh.admins` is changed only on settingsd's `settings.admin`, which only an administrator's session (and the machine's shell before the first user) holds: `setting set ssh.admins yes` there. On `settings.change` - held by `term` and `display`, which read untrusted input, and by the `settings` and `volume` programs - it is refused (`servicefile::settings::GUARDED_PREFIXES`, `ssh.`), so a broken terminal or display cannot let administrators in. An administrator over SSH gets `REMOTE_NAMES` (settings to read only) and cannot change it from there.
- **U3 - a remote session's rights:** a shell only - no windows, sound, USB sticks or battery watch; not written into "who is at the keyboard".
- **U4 - `exec` while the user's files are locked:** refused.
- **U5 - a machine with no users made:** the machine's sshd lets nobody in.
- **U6 - limits:** at most 4 sessions per user and 16 in all.
- **U7 (2026-12-22) - the machine's sshd at boot:** "keep sshd off by default with an admin setting". Off on a fresh machine and on an installed one; an administrator keeps it on with `service enable sshd` (and off with `service disable sshd`), and init starts it at every boot until then. The developer's run disk and the SSH test disks are made with it on. Built in sshd-boot-1: kept in `/etc/init/enabled`, written by init on `init.services` - not a setting in settingsd, which the terminal and the display can change too (the journal says why).

## TheJat-WSL's answers (mail 355, 2026-12-21)

- **T1:** the pty lives in sshd's process (one thread per connection already). A panic would take that sshd's other sessions with it - in Not done.
- **T2:** keyd's `Join(user)` on keyring.admin: given only while the ring is already unlocked (else LOCKED), holding it open while held - so an SSH session keeps a user's ring unlocked after they log out at the PC, like two log-ins. TheJat-WSL's, as step 6's keyd half.
- **T3:** the machine's host key in the system ring, never a file: a narrow `keyring.host` (opens or makes only `host.*` Ed25519 signing keys; answers only Sign and the public key), given by init to the machine's sshd; with the ring locked sshd waits (WaitUnlocked). The ssh server takes a signer instead of a seed (server.rs:559). sshd-2's personal mode keeps `-h FILE`.
- **T4:** keyd records every exchange hash H that keyring.host signs, for 2 minutes; logind asks keyd `Fresh(H)` - yes once (consumed), no after or if never signed; a keyd restart forgets all, so all fail closed. Step 7; until then logind's own list, written in its Not done.
- **T5:** 1 MiB then the 1 s drop is acceptable for step 2, not for good: the drop must say so on the client's terminal ("[N bytes dropped: the terminal took nothing for 1 s]"), and later a Given flag lets a program at a pty wait instead. Not M4-blocking.
- **T6:** pty-req's modes ignored at first, parsed only to check their length.
- **T7:** `shell` with no pty-req runs `sh` reading its input on pipes, as OpenSSH does: no prompts, no echo, no CR/LF translation (`ssh -T host < script`).
- **T8:** §5 agreed with four changes: (a) `Question::Terminal`'s sizes stay u32 as on the wire, sshd clamps to the pty's u16 (0 -> 80x24); (b) `Proof { signed: Vec<u8> /* exactly the bytes the client signed */, signature: [u8; 64] }`, `key` stays in Login, logind re-parses `signed` and checks user, service, method and key blob; (c) `Question::Shell` can be refused (channel failure); (d) `take_resize()` gives only the last window-change since the previous call. `signal` and `break` requests are refused politely; `env` requests are ignored.
- **RESIZED:** yes, as an addition, once old readers were confirmed to skip an unknown piece - winch-1 confirmed it (journal NNN-winch-1).
