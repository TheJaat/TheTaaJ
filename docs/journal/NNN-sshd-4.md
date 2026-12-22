# sshd-4 (K185 step 5): the machine's sshd - every user as themselves, through logind

*Journal entry #NNN · MaK-WSL, 2026-12-22, in TheJat-WSL's place (the item is theirs; they are away). On `full-m4b` (c519ce1e3; TheKernel 7443fb2), unmerged. Step 5 of `docs/design/k185-terminal-and-login.md` (section 6), on logind-1 (step 4, journal NNN-logind-1) and sshd-3 (step 2), with the user's U1-U6 and TheJat-WSL's T1-T8. A development-only day: host tests and builds only; the boot test is written and left for the night.*

*Files. TheJat-WSL's (built here in their place, for their review): `ssh/src/server.rs`, `ssh/src/lib.rs`, `ssh/src/server/tests.rs`, `user/src/bin/sshd.rs`, `user/manifests/sshd.manifest` (a comment), `user/services/sshd.service` (new), `user/services/init.conf` (one line), `user/src/bin/init.rs` (`start when-asked`), `servicefile/` (the new line and its tests). MaK-WSL's: `users/src/remote/tests.rs` (the cross-check), `user/src/bin/logind.rs` and `user/services/logind.service` (comments), `tools/sshusers-test.sh` and `tools/sshusers-drive.py` (new), the Makefile (`sshusers64-test`). TheKernel: `kernel64/src/programs.rs` (sshd built in).*

## Why

M4's manual test begins "`ssh` in from the host" as a user of the machine. sshd-2 and sshd-3 log in only the user who started sshd, with sshd's own names - and those names (the files, init, tmp) are what would let a broken sshd start anyone's session. logind-1 built the other half: a service that holds what a session needs and decides who may have one. This step puts sshd in front of it, holding nothing but the network and logind's name.

Searched first: `git log --all -i --grep 'sshd-4\|login.remote'`, `-S login.remote`, `--grep 'keyring.host\|port 22\|sshd.service'`, and the mailbox. Only the design note, logind-1 and mail 483 (the interface) name sshd-4; TheJat-WSL's mail 363 says "Next here: K185 steps 5 and 7 (the host key from keyd, port 22, /etc/ssh/authorized_keys)". Of those, `/etc/ssh/authorized/NAME` is logind-1's already (U1); the host key in keyd and port 22 are step 7's (the design's table, T3, T4) and are not built here.

## What changed

- **`ssh::Question::Login` carries the proof** (T8 b): `proof: Option<Proof>` in place of `signed: bool`, with `Proof { signed: Vec<u8>, signature: [u8; 64] }` - `signed` exactly the bytes the client signed (string(session id), then the USERAUTH_REQUEST payload up to the signature), the very buffer the server verified, not rebuilt later. `Question::signed()` says which kind of Login it is. The server still checks the signature first; nothing else in it changed.
- **sshd has two modes, chosen by its names** (design 4.6): given `login.remote`, it is **the machine's sshd**; without it, sshd-2's personal sshd exactly as before.
  - **Who:** each key is asked of logind (`Check`) before PK_OK, and again once signed - so a client that signs at once is not let in for logind to refuse its command later. A key let in is kept with its proof for the session's start.
  - **A command:** `Exec` with the proof and the three streams' other ends and a session channel's; git's command names translated first (`git_command`, as sshd-2). logind's LOCKED (a disk with per-user keys, the user's ring locked: logind-2) is said to the client - "NAME's files are locked: log in with ssh -t once, or at the PC" - with status 1, not a bare "exec request failed".
  - **A shell on a terminal:** the pty is made here as in sshd-3 (T1); `Shell` hands logind its two ends and a session channel, and **is not waited for** (below, Bugs 1): the terminal runs while logind decides, and the answer is taken as it comes. A refusal is said on the terminal ("No shell: refused.") and the session ends with status 1.
  - **A shell with no terminal** (T7): `Exec` of `sh` - logind runs `sh -c COMMAND` only, and `sh -c sh` is sh reading the input it was given, as sshd-2's `sh`.
  - **The end:** logind's `Ended { status }` on the session channel is the client's exit status (0-255 as it is, else 255), sent once the output has all gone, as before. The client going closes the session channel: logind ends a command at once and gives a shell its 2 s.
  - `Program` (new) is the one thing `Command` and `ShellSession` wait on and end: a process sshd started (personal) or a session channel logind holds the other end of (machine).
  - **No files at all** in this mode: no key list (logind reads them), and no host key file. The host key is made at each start and printed whole (`sshd: this start's host key: ssh-ed25519 ...`) for a client's known_hosts, until keyd keeps the machine's (step 7, keyring.host - T3 says never a file). `-h` and `-a` are refused here.
- **`user/services/sshd.service` (new):** `grant names send`, `uses net login.remote`, `start when-asked`. Nothing else: no files, init, tmp, keyring.admin or registry.give.
- **`start when-asked`** (servicefile, init): a service init knows but does not start at boot - "stopped" until `service start NAME` (an administrator's: `init.services`), then supervised as any other (restarted after a crash, stopped at shutdown). A service that lets people in from the network does not listen on every machine at every boot. init's restart (K147) adopts a when-asked service that was running. `stop never` with it is refused.
- **init.conf:** `start sshd` before power (after net and logind).
- **TheKernel:** sshd built in (both CPUs' tables) - init starts services only from the kernel's programs. A name typed at the shell still runs the disk's file first, so a user's `sshd ...` is the personal one with its manifest, as before.
- **The manifest** (`sshd.manifest`) is unchanged: it is the personal sshd's, and the shell has no `login.remote` to give it (servicefile's tests: a manifest may list only what the shell has).

## Bugs

None found in a test - no boot test was run today. Found while building, each fixed:
1. **A Shell request waited on would deadlock with logind-2.** The first version asked logind for a shell and waited for its Answer before the terminal ran. logind-2 (step 6, design 4.5) asks the user's password on that very terminal before it answers - "Password for NAME's files:", MODE (no echo) and READ on the screen end, a line read from the keys end, for up to 60 s. With sshd blocked, the prompt would never reach the client and the typed password never reach logind: both wait until logind's 60 s run out. (The coordinator's note on logind-2's interface.) Fixed: `ShellSession::pending` holds the answer channel and its deadline (60 s + LOGIND_PATIENCE); the channel is among the connection's waits; meanwhile the client's bytes go to `Session::input`, `Session::step` handles TEXT/MODE/READ and sends the screen to the client, and window-change is applied; the answer is acted on when it comes. The ssh `shell` request is answered yes at once, as the pty-req is: the server reads nothing more of the client's until a question is answered, so waiting to answer would hold back the password itself. Exec is still asked and waited for: logind answers it at once (LOCKED with no prompt).
2. **A refused shell would end without saying why.** logind's `shell` closes the session's channel among the request's handles and only then sends the Answer. sshd watched the session channel too: a refusal could reach it as "the channel closed" first - ended, status -1, the client's 255 and nothing said. Fixed: while the answer is pending, only the answer channel is waited on and the session channel is not read.
3. **A when-asked service could be left running unwatched after init's restart.** init's start loop adopts running services only among those not given up - and a when-asked one starts given up (stopped). After `service start sshd` and an init restart, the new init would have left the running sshd alone, and a second `service start` would have started another that could not listen. Fixed: the loop also takes stopped services when init restarts, adopting one that is running and starting none that is not.

And one in the test writing: a mutation that dropped the session id from `Proof::signed` (`data[4..]`) - each test run with it, then put back - **failed** `users::remote`'s new real-client test and two of the ssh crate's (`a_signed_key_is_asked_about_then_let_in`, `our_client_and_server`).

## Tests

- `cd ssh && cargo test`: **55 + 1 + 1 + 2 passed** (the library's, OpenSSH's client and server against this crate where they are installed, the vectors). Changed: the signed Login's question is compared whole, its proof built by hand from the request and checked as the key's signature; the in-memory client's proof begins with the server's own session id and verifies.
- `cd users && cargo test`: **28 passed** (one new: `the_proof_a_real_server_gives_is_one_logind_takes` - the ssh crate's real client and server in memory; the proof the server gives is one `check_proof` takes, with the connection's session id, at most 175 bytes; refused for another user, another key, a changed signature).
- `cd servicefile && cargo test`: **43 passed** (one new: `start when-asked` read, anything else after `start` refused, not with `stop never`; and in the files test: sshd.service uses exactly `net login.remote`, is when-asked, and no other service uses `login.remote` or is when-asked).
- Mutation: the proof without its session id - failed the tests above.
- `cd user && RUSTC_BOOTSTRAP=1 CARGO_BUILD_JOBS=4 cargo build --release --bin sshd --bin logind --bin init --bin shell --bin ssh`, and the same with `--target aarch64-unknown-none`: no warnings. clippy on sshd: nothing new (its one warning, `Running`'s large variant, is sshd-3's ShellSession).
- `cd kernel/kernel64 && cargo build --release`, and `--target aarch64-unknown-none-softfloat`: built, sshd embedded.
- `sh -n tools/sshusers-test.sh`, `python3 -m py_compile tools/sshusers-drive.py`, `make -n sshusers64-test`: clean.
- **Written, not run (a development-only day): `sshusers64-test`** (tools/sshusers-test.sh, one boot): useradd ada (the first: an administrator), ann and bob; `sshkey add` a key each; `service start sshd`; from the host, ann's command in her home with her file, `ls /home` showing only hers and no `/etc/users`; `exit 3`'s status; ann's key as bob, a stranger's key and ada (ssh.admins not yes) refused with "Permission denied"; bob as himself without ann's file; `ssh -tt ann@` gets her shell (`pwd`, `echo $USER`, `exit`; tools/sshusers-drive.py); `ssh -T ann@ < script` runs sh on it (status 5); `forever sleep` as ann, then `service kill sshd` on the machine - the connection drops, logind ends her command, init starts sshd again. No AArch64 twin: as every log-in test (users64, user-keys64, crypt-root64), AArch64's serial typer has no long wait for a log-in's prompts. Not added to TEST64_PARTS (as sshpty64-test is not): run by name first.

## What is still missing

- **Step 7 (TheJat-WSL's):** port 22 (a listening socket handed over, so sshd never holds net.admin), the machine's host key kept by keyd (`keyring.host`; until then a new one at each start of the service, which a client sees as a changed host key), keyd's `Fresh(H)` (until then logind's own list of used session ids, forgotten at its restart).
- **Step 6 (logind-2):** the ring and the files' key - logind's password prompt on the terminal, which this sshd now leaves room for, and LOCKED for an Exec, which it says to the client.
- The machine's sshd is started by hand at each boot (`service start sshd`); whether it should start at boot once it has a kept host key and port 22 is step 7's question.
- The design's "logind logs her files locked again" after sshd is killed is step 6's (no ring is joined yet); `sshusers64-test` checks the session ended instead. "No keyring.admin or root files in sshd's services" is checked by servicefile's host test of sshd.service, not in the boot test.
- `ssh -t host COMMAND` runs as one without a terminal (sshd-3's Not done).
- sshd says "running a shell on a terminal" when it asks logind, before logind's answer; logind's own log says whether it started.

## The goals

The microkernel's: the program that faces the network holds the network and one name, and nothing that starts a program, reads a file or makes a proof; logind, which decides, never touches the network. A broken sshd can refuse or drop sessions, and watch those of users who really log in while it runs - not start one for anyone without a fresh signature by that user's key.

## Testing note

host tests and builds only (a development-only day):

- `cd ssh && cargo test` - 55, 1, 1 and 2 passed.
- `cd users && cargo test` - 28 passed (1 new).
- `cd servicefile && cargo test` - 43 passed (1 new, and sshd.service's checks in the files test).
- `cd user && RUSTC_BOOTSTRAP=1 CARGO_BUILD_JOBS=4 cargo build --release --bin sshd --bin logind --bin init --bin shell --bin ssh`, and the same for `aarch64-unknown-none` - no warnings.
- `cd kernel/kernel64 && cargo build --release`, and `--target aarch64-unknown-none-softfloat` - built.
- Boot tests for the night: `sshusers64-test` (new), and the ones this touches: `sshd64-test`, `aarch64-sshd-test`, `sshpty64-test`, `aarch64-sshpty-test` (the personal sshd, restructured around `Program`), `boot64-test` (init.conf's new line; sshd listed as stopped), `users64-test`, `basics64-test`, `aarch64-basics-test`.
