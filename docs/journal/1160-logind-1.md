# logind-1 (K185): logging in as another user over SSH - logind, its proof, the users' key lists, `sshkey`

*Journal entry #1160 · MaK-WSL, 2026-12-22. On `sshd-3` (7771ba383; TheKernel db23f0d), unmerged. Step 4 of `docs/design/k185-terminal-and-login.md` (section 6), with the user's U1-U6 (2026-12-21) and TheJat-WSL's T1-T8 (mail 355). Built in a development-only day (the user, 2026-12-22): host tests and builds only; the boot tests are listed below for the next test night. Announced in mail 482.*

*Files. MaK-WSL's: `users/` (`src/remote.rs` and its tests, new; `PRIVATE`), `user/src/session.rs` (new), `user/src/start.rs`, `user/src/bin/logind.rs` (new), `user/src/bin/shell/login.rs`, `user/src/bin/shell.rs` (one line), `lineedit/src/complete.rs`, TheKernel's `kernel64/src/programs.rs` (logind built in), the Makefile (one expected line). For TheJat-WSL's review, in a commit of their own: `idl/login.idl` and what `make idl` writes from it (`protocols/src/login.rs`, `protocols/src/generated.rs`, `protocols/include/taaj/login.h`, `docs/protocols/login.md`, `idl/abi.lock`), and init's part - `user/src/bin/init.rs` (logind's channel pair), `user/services/init.conf` (`start logind`), `user/services/logind.service` (new).*

## Why

M4's manual test begins "`ssh` in from the host" as a user of the machine (`docs/milestones.md`). sshd-2 and sshd-3 log in only the user who started sshd, with sshd's own names. Logging in as another user needs something that holds what a session is made of - the root's files, `registry.give`, the tmp service's root - and that is exactly what sshd, which parses bytes from the network, must not hold (design section 4.1). So a small service decides: logind. sshd passes it the client's proof; logind checks it again itself and starts the session. A broken sshd can then start nobody's session without a fresh signature by a key in that user's list.

Searched first (`git log --all -i --grep logind`, `-S login.remote`, `--grep sshkey`, every branch's tree for `logind`, `login.idl`, `sshkey`): only the design note and mail 472 named them. Nothing built.

## What changed

- **`users::remote` (new, host-tested).** What logind keeps and decides, with nothing of TheTaaJ's in it:
  - **Key lists** in `etc/ssh/authorized/NAME` (U1): `listed` takes `ssh-ed25519 AAAA... [comment]` lines - the word, the blob's type and the key must all say Ed25519 - and passes over comments, blank lines and any line with options before its key (as sshd-2 does: a key whose options were dropped would do more than it may). At most `KEYS_MAX` (64) keys, a file of at most `FILE_MAX`; `authorized_path` makes a path only from a valid user name. `add_key`, `remove_key` and `describe` are `sshkey`'s.
  - **The proof** (`check_proof`): the bytes the client signed, parsed again field by field as RFC 4252 7 lays them out - the session id (32 bytes), USERAUTH_REQUEST, the user's name, `ssh-connection`, `publickey`, TRUE, `ssh-ed25519`, the key's blob, and nothing after - then the Ed25519 signature over them. Each field is checked, not only the signature: a proof signed for another name, key, service or method is refused however good its signature (`ProofError`). Ed25519 is crypto's own (`crypto::ed25519::verify`), which is what `Chosen` uses (K180's table); `Chosen` itself is only there with the audited libraries, which this crate's host tests do not build.
  - **A session id once** (`Used`): the last 4096 accepted since logind started; a proof shown again is `Replayed`.
  - **Room** (`Sessions`, U6): 4 sessions per user, 16 in all.
  - **Who** (`may_log_in`): nobody while no user was ever made (U5) or the list is damaged; an administrator only when allowed (U2); the key must be in the user's own list.
  - **CHECKs limited** (`Checks`): 30 per name a minute.
  - `etc/ssh/authorized` added to `users::PRIVATE`, so `etc/private` hides the lists from users' views: a user is not shown who else may log in.
- **`idl/login.idl`, protocol `login` 1.** `Check` (user, key; answered OK or REFUSED), `Shell` (user, peer, key, signature, proof, term; handles: answer, keys, screen, session) and `Exec` (the same with `command`; handles: answer, input, output, errors, session); `Answer { status }` - 0 OK, 1 REFUSED, 2 LOCKED (step 6), 3 BAD, 4 FAILED - and `Ended { status: i64 }` on the session's channel. The proof's field is called `proof`: the generator refuses `signed`, a C keyword. It is a `bytes8` (at most 255): a proof is at most 175 bytes (a 32-byte id and a 32-byte name).
- **`taaj::session` (new).** `make_home`, `home_keyed` and `names` (the view of the disk as `files`/`files.look`, the user's own `/tmp`, extra handles, the wanted names this one has, made by the registry's Give) moved out of the shell's `login.rs` unchanged, so the console's log-in and logind follow one rule. `login.rs` now calls them; its `user_names` builds the ring and the door's copy and passes them as extras, in the same order as before (views, keyring, windows), closing the ring if the door cannot be copied, as before.
- **`taaj::start::start_for_session` and `ForSession` (new).** A service has no runtime names, and `Given::services` could only hand down the starter's own: a user's session needs the names Give made for that user, and their home as its directory. `ask_init` now takes an optional `ForSession` (the init to ask, the session's names - handed over whatever happens - and the directory); with one, the program gets those names, and no group beside its starter (init gives it one among the sessions, K100, as the console's shell). Existing callers pass `None` and are unchanged.
- **`logind` (new service, `user/src/bin/logind.rs`).** Its header says what it does; in short:
  - **Check**: from the user list and the user's key list, rate-limited per name.
  - **Shell/Exec**: `admit` - the user list read as the console's log-in reads it (`users::start`, failing closed), the setting `ssh.admins` (`yes` lets administrators in; no answer from settingsd within a second is no), the key list, the proof, the session id, the room - then `start`: the names by `taaj::session::names` with `REMOTE_NAMES` (init, imaged, net, dev, settings: U3, a shell only), `HOME`, `USER`, `LOGNAME` (and `TERM` for a shell, only a plain word of at most 64 bytes), the built-in `shell` on the pty's ends, or `sh -c COMMAND` from the disk on three streams; no right to write the kernel's log; not written into `var/session`.
  - **Its end**: the program ends - `Ended` with its status, the session counted out; sshd closes the session's channel - a command ended at once, a shell (hung up by sshd's pty already) after 2 s.
  - Every handle a request brings is taken on every path: kept with a started session, handed to init, or closed.
  - The log names users by number, never by name, and the key by its fingerprint; the peer (sshd's text) is printed only if it looks like an address.
- **`sshkey list|add|remove NAME`** (the shell's user commands, beside `useradd`; `login.rs`). Only a shell that holds the whole disk may use it - the first one before any user, or an administrator's - as the other user commands (`private_listed`). `add` takes the key line as `ssh-keygen` writes it (`sshkey add ann 'ssh-ed25519 AAAA... ann@laptop'`, quoted or not); the list is written with `etc/private` updated first, `/etc/ssh/authorized` made, mode 600. `userdel` takes the user's list out: a user made later with the name must not find the old one's keys. Tab offers `add list remove`, then the users' names (`lineedit`).
- **init's part (TheJat-WSL's files, a commit of its own).** `keeper.pair("login.remote.in")` and the two names in init's table (181 now); `start logind` after keyd; `logind.service`: `grant login.remote.in receive`, `grant names send`, `uses files tmp init imaged net dev settings registry.give`, `serves login.remote`. No program has `login.remote` until sshd-4 lists it.
- **TheKernel:** `logind` built in (`programs.rs`, both CPUs' tables).

## Bugs

None found in a test - no boot test was run today. Three found reading the diff before pushing (the user's order: review, code, review), each fixed:
1. **A request's handles closed twice.** The first `serve` closed every handle but the answer when a start did not report OK - but a start that failed after `start_for_session` had already taken the streams (handed to init, started or not). Fixed by making `shell` and `exec` take every handle but the answer on every path: closed on a refusal, handed to init on a start, the session's channel kept or closed.
2. **logind could wait for ever in `gone`.** It drained the session's channel with `receive` until an error; on a channel whose peer is still there (sshd sent something instead of closing) the receive after the last message waits for ever, and logind with it. It now receives only while `poll` says something is there.
3. **A failing wait could spin.** The main loop went round again at once if `object_wait_until` failed; it now says so and sleeps 100 ms.

And one in the test writing: a mutation that dropped the check of a key line's first word survived (an option word before the key made the line fail anyway). A test now gives an Ed25519 blob under `ssh-rsa`, `ecdsa-sha2-nistp256`, `sk-ssh-ed25519@openssh.com` and `SSH-ED25519`: none is taken, and the mutation is caught.

## Tests

- `cd users && cargo test`: **27 passed** (13 and 14 new in `remote::tests`: a good proof; the bytes the ssh crate's server builds are the bytes logind checks; another name, key, service, method, a question, another algorithm, another kind, a short session id, a name that only begins as the user's; another session's signature; every cut-short proof and one with a byte more; a session id once and the oldest forgotten past 4096; key lines; at most 64 keys; `sshkey`'s add and remove; a full list; list paths; 4 and 16 sessions; who may log in; CHECKs per name).
- **Mutations** (each made, the tests run, then put back): the user's name not checked, the key not checked, the replay list not looked at, administrators always let in, a key line's type word not checked - **each failed a test**.
- `cd lineedit && cargo test`: **69 + 67 passed** (sshkey's completion in `users`' test).
- `cd protocols && cargo test`: **49 passed** (the generator's own round trip of every login message among them); `tools/idl check .` and the C header's compile: clean.
- `cd servicefile && cargo test`: **35 passed** (logind.service read; everything served; init.conf's order). `cd registry && cargo test`: **37 passed**.
- `cd user && RUSTC_BOOTSTRAP=1 cargo build --release --bin logind --bin shell --bin init --bin sshd`, and `logind`/`shell`/`init` with `--target aarch64-unknown-none`: no warnings; clippy: nothing new in the files changed.
- `cd kernel/kernel64 && cargo build --release`, and `--target aarch64-unknown-none-softfloat`: built (logind embedded).
- **Not run (a development-only day), for the next test night:** `boot64-test` (now expects `[logind] ready: logging in over SSH`), `users64-test` (the log-in's names now through `taaj::session`), `user-keys-test`, `sshd64-test`, `sshpty64-test`, `aarch64-sshd-test`, `aarch64-sshpty-test`, `basics64-test`, `aarch64-basics-test`.

## What is still missing

- **No boot test reaches logind's requests yet.** A program can only be given names its starter has, and the shell has no `login.remote` (the design gives it to the machine's sshd only), so a check program run from the shell cannot ask logind. The step-4 boot check is the `[logind] ready` line (logind started and found its files, init and settings). Its requests are tested end to end in step 5's `sshusers64-test` (TheJat-WSL's sshd-4: ann and bob, a key each, the wrong key refused, a stranger refused, `ssh -t ann@`).
- **sshd's half (sshd-4, TheJat-WSL's):** `Question::Login`'s `Proof { signed, signature }` (T8 b), sshd asking logind (Check before PK_OK, Shell or Exec after), turning `Ended` into the exit status, git's command names translated as sshd-2 does before Exec, its manifest narrowed to `net` and `login.remote`.
- **Step 6:** the user's key ring and their files' key on a disk with per-user keys - keyd's `Join(user)` while the ring is unlocked (T2), the password asked on the terminal when it is locked, `LOCKED` for an Exec then (U4). Until then a session on such a disk sees its sealed home unreadable.
- **Step 7:** keyd's word that the host key signed a session id just now (T4); until then logind's own list, which a logind restart forgets.
- A remote session's `ssh -t host COMMAND` runs as one without a terminal (sshd-3's Not done).
- Nobody at the PC is told that someone logged in as them over SSH (U6's second half was not decided).

## The goals

The microkernel's: the service that decides a log-in is small and holds what a session needs; the program that faces the network holds none of it, and cannot make a proof. One rule for both log-ins (`taaj::session`). A remote session is a shell only (U3): no windows, sound or sticks of the PC in front of someone else, no kernel log.

## Testing note

host tests and builds only (a development-only day):

- `cd users && cargo test` - 27 passed, 14 in `remote::tests`.
- `cd lineedit && cargo test` - 69 and 67 passed.
- `cd protocols && cargo test` - 49 passed.
- `cd servicefile && cargo test` - 35 passed.
- `cd registry && cargo test` - 37 passed.
- `cd user && RUSTC_BOOTSTRAP=1 cargo build --release --bin logind --bin shell --bin init --bin sshd` and the same for `aarch64-unknown-none` - no warnings.
