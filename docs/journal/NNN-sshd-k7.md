# sshd-k7 (K185 step 7, sshd's half): the machine's sshd signs with a host key kept by keyd, and listens on port 22

*Journal entry #NNN · MaK-WSL, 2026-12-22. On `keyhost-1` (7910d2b04) with `sshd-4` merged into it (4055179a3, "sshd-4 merged onto keyhost-1": K185 steps 5-7 together); TheKernel at sshd-4's b8fd331, a descendant of keyhost-1's 7443fb2, unchanged here. The last part of step 7 of `docs/design/k185-terminal-and-login.md` (sections 4.3 and 4.6, table row 7), with TheJat-WSL's T3 (the machine's host key in the system ring, through a narrow `keyring.host`; the ssh server takes a signer instead of a seed). The step was TheJat-WSL's; TheJat-WSL is away, so it is built here. A development-only day: host tests, builds and dry runs only - no boot.*

*Files: `ssh/src/server.rs`, `ssh/src/lib.rs`, `ssh/src/server/tests.rs`, `ssh/tests/openssh_server.rs`, `fuzz/src/bin/ssh.rs`, `users/src/remote/tests.rs` (the server's config); `user/src/bin/sshd.rs`; `user/services/sshd.service`, `user/services/net.service`, `user/services/keyd.service` (a comment), `user/manifests/sshd.manifest` (a comment); `net/src/ports.rs` (new), `net/src/lib.rs`, `user/src/bin/net.rs`, `user/src/bin/init.rs`; `idl/net.idl` and what `make idl` writes from it (comments only); `servicefile/src/tests.rs`; `user/src/bin/logind.rs` (its header, at the merge); `tools/sshusers-test.sh`, `tools/sshusers-drive.py`, `tools/sshkeys-test.sh` (new), the Makefile (`sshkeys64-test`).*

## Why

keyhost-1 put the machine's host key in keyd and had logind ask keyd whether a session id was signed there just now (`Fresh`) - and so refused every SSH log-in until sshd signed through keyd: sshd-4's sshd made a host key of its own at each start. That key was also a new one after every start of the service and every boot, which a client sees as a changed host key (OpenSSH refuses it, rightly). And the machine's sshd listened on 2222: port 22 needed `net.admin`.

Searched first (`git log --all -S keyring.host`, `--grep 'port 22'`, `--grep 'HostSigner\|signer'`, `-S net.ssh`, the design and both journals): nothing built beyond keyhost-1's keyd half and sshd-4.

## What changed

### The merge

sshd-4 (step 5: sshd through logind) merged onto keyhost-1 (steps 6 and 7's keyd and logind halves). Conflicts in comments and documents only - see below; the merged tree built (logind, sshd, keyd, init) before anything else was changed.

### The ssh crate: a host key that signs elsewhere (T3)

- `ServerConfig::host` is a `HostKey`: `Seed(Identity)` - a key held in the process, as sshd-2's `-h FILE` and the tests have - or `Signer(Box<dyn HostSigner>)`. `From<Identity>` makes the first, so a caller with a key writes `host: identity.into()`.
- `HostSigner` (`Send`): `public() -> Option<[u8; 32]>` and `sign(h) -> Option<[u8; 64]>`. `&mut self` and `Option`: a signer may have to reach its key again, and may fail.
- At each key exchange the server asks the public key first (H covers the host key's blob), computes H, has it signed, and **checks a signer's signature against that public key** before sending it: a signer that reached another key in between (keyd's key forgotten and made again), or answered something that is not a signature, makes no reply a client would refuse; the exchange ends instead.
- A failure is `Error::HostKeyFailed`: a DISCONNECT, KEY_EXCHANGE_FAILED, "the host key could not sign", the shared secret wiped first, no session id kept - never a panic. `describe` says it.
- A seed signs exactly as before (`S::ed25519_sign`).

### The machine's sshd: its host key from keyd

- `sshd.service`: `uses net.ssh login.remote keyring.host`. Still no keyring.admin, no files.
- At start (machine mode): `Keyring::host()`, then `host_key("host.ssh-ed25519")` - opened, or made the first time (keyhost-1's helper). While keyd says LOCKED (the system ring not unlocked, or not made yet), sshd says once "the system key ring is locked: waiting for it, to have the host key", sends WaitUnlocked "" and waits for keyd's answer, then asks again; while keyd cannot be reached, it looks again each second. It listens only once it has the key. The log says the fingerprint and, for a client's known_hosts, `sshd: the machine's host key: ssh-ed25519 AAAA...` - the same line at every start and boot.
- `KeptHost`: the ring and the key under one lock, shared by the connections' threads; each connection's `Signer` is an `Arc` of it. `with_key` does one keyd request; if the key's channel is found closed (`Unreachable`: keyd started again, which forgets every channel), the key is opened again through keyring.host (whose channel init keeps across keyd's restarts) and the request tried once more. keyd's refusal is not tried again. So after keyd's restart the next exchange opens the key again; a session already running carries on (its keys are made), and its next rekey is signed by the new keyd too. If the key opened again has another public key (an administrator forgot and remade it), the new line is said in the log.
- The personal sshd is unchanged: `-h FILE`'s seed, port 2222, its manifest.

### Port 22: the network's narrow `net.ssh`

- The question: the network service lets a program bind or listen below 1024 only on its `net.admin` channel (`user/src/bin/net.rs`, `may_use`, K56; `abi::net::PORTS_FOR_ALL`). net.admin also sets the packet filter, routes, the gateway, the clock, the loss rate, restarts and crashes the service. Too wide for the program that faces the network.
- Chosen: a third request channel, **"net.ssh"**: what "net" may, and a TCP listener on port 22 - nothing else (no other port below 1024, no low UDP port, nothing of net.admin's). The rule is `net::ports` (`Asker::{Net, Ssh, Admin}`, `may_bind`, `may_listen`), moved out of net.rs so it is host-tested; net.rs asserts at compile time that its line is abi's.
- Wiring, as net.admin's: init makes the pair `net.ssh.in`/`.out` (kept across init's restart, closed when net will not run), `net.service` grants `net.ssh.in` as its 7th handle (startup handle 6, after the crash record and the hold, so `crash_record` and `Hold::find` are unaffected) and serves `net.ssh`; net waits on it under its own key (6) and passes `Asker::Ssh` to its requests. Only `sshd.service` uses it (servicefile's test).
- sshd in machine mode looks up "net.ssh" (`Net::new`) and listens on 22 unless `-p` says another; a personal sshd uses "net" and 2222 as before.
- Why not net.admin for the service alone, which would also have been safe from inheritance (sshd starts no programs; logind does, with the user's names): a broken sshd with net.admin could still open the firewall, move routes and set the clock. With net.ssh it can only listen where it already listens. Why not a socket handed over by init (the design's first idea): init holds no listener and the net service's listeners are its own records (kept in its hold for K59), so handing one over needs a new protocol; net.ssh needs none.

### init gives sshd keyd's name

`keyd.service` serves `keyring.host` since keyhost-1 (init's pair); init builds each service's namespace from its `uses` lines against every `serves` line (init.rs, `namespaces`), so `uses keyring.host` reaches sshd. servicefile's test now checks every name sshd uses is served by someone, and that nobody but sshd uses `login.remote`, `net.ssh` or `keyring.host`.

### The boot tests, made ready for the night (not run)

- `sshusers64-test` (`tools/sshusers-test.sh`): the system ring made on the machine (`keyring unlock < ring`, a file, since it takes no passphrase typed at the keyboard) before `service start sshd`; QEMU forwards to the machine's port 22; the host waits for "listening on port 22" and trusts the "machine's host key" line. New, session 7: after `service kill sshd` and init's restart, `ssh ann@ 'echo again'` with the same known_hosts (StrictHostKeyChecking yes) must log in, and every "machine's host key" line in the log must be the same. And no "did not sign its session id" refusal anywhere.
- `sshkeys64-test` (new, `tools/sshkeys-test.sh`; the design's row 6, logind-2's checks): a disk with per-user keys made as ann's (as `user-keys64-test`). First boot: ada (an administrator) and ann made, ann's key added, the system ring made. Second boot: ada at the PC starts sshd **while the system ring is locked** (sshd must say it waits, and listen only after she unlocks it); ada logs out, ann logs in at the PC and writes a file in her sealed home; `ssh ann@ cat x` reads it (logind joins her unlocked ring); ann logs out at the PC; `ssh ann@ cat x` is refused with "ann's files are locked: log in with ssh -t once, or at the PC", status 1; `ssh -tt ann@` asks "Password for ann's files:", a wrong one is refused ("Wrong password."), hers opens the ring and `cat x` reads the file; no password is in any log or on the terminal; on the host, ann's slot does not open the file.
- `tools/sshusers-drive.py` grew `--password WRONG RIGHT` (the question awaited, after the wrong one the question again - after the refusal's position, since both may come in one read - then 2 s for keyd's wait after a wrong password) and `--read FILE WORDS`.

## Bugs

None found by a test (no boot today). Found while building, each fixed before its commit:

1. **The password driver would have missed the second question.** *Evidence:* reading the first version of `--password`: it waited for "Wrong password." and then for the question *after the current end of what was read* - logind writes the refusal and the question again together (`ask_password`'s loop: `say("Wrong password.\n")`, then the next pass's `say("Password for ...")`), so one read can bring both, and the wait would have looked only past them: 60 s, then step 107. *Cause:* `expect_after` always marked from the end. *Fix:* it takes the mark to look after; step 7 looks after the position of "Wrong password.". *Proof:* `py_compile`; to be proved by the boot.
2. **A signer's signature was at first sent as it came.** *Evidence:* the first version of `HostKey::sign` returned the signer's answer as it was. A keyd that had forgotten the key and made another between `public()` and `sign()` would have had the server send a reply that names one key and is signed by another: the client ends with "incorrect signature", the server never learns why. *Fix:* the signature is verified against the public key put in H, else `HostKeyFailed`. *Proof:* `a_signer_that_cannot_sign_ends_the_exchange`'s third case (a signer naming the host key and signing with another) - with the check taken out (a mutation), that test fails: the client was not disconnected with KEY_EXCHANGE_FAILED.

## Tests

- `cd ssh && cargo test`: 57 + 1 + 1 + 2 passed (2 new; OpenSSH's client and server against the crate ran, as before):
  - `a_signer_signs_the_exchange_hash_and_nothing_else`: this crate's client against a server whose host key is a counting signer; the command runs and its output and status come back; the signer was asked exactly once, for exactly the session id (the first exchange's H) - what logind asks keyd about;
  - `a_signer_that_cannot_sign_ends_the_exchange`: a signer that does not sign, one with no public key (not asked to sign), one that signs with another key than it names - each: the server's error `HostKeyFailed`, no session id, closed; the client told by DISCONNECT, KEY_EXCHANGE_FAILED, "the host key could not sign".
  - Mutation: the signature check removed - the second test fails.
- `cd net && cargo test`: 154 + 13 passed (1 new, `net_ssh_adds_listening_on_22_and_nothing_else`: any free port and 1024 up for all; below 1024 net.admin's; net.ssh listens on 22 only and binds no low UDP port).
- `cd users && cargo test`: 29 passed. `cd servicefile && cargo test`: 43 passed (the files test: sshd uses exactly `net.ssh login.remote keyring.host`, each served; only sshd uses those three). `cd protocols && cargo test`: 49 passed. `cd keyring && cargo test`: 34 passed.
- `make idl` and `make idl-check`: net's comments written out, no layout changed, the C headers compile.
- Builds: `sshd`, `logind`, `keyd`, `init`, `shell`, `ssh`, `net` for x86_64 and `aarch64-unknown-none`, no warnings. Clippy on sshd: nothing new (its one warning, `Running`'s large variant, is sshd-3's).
- `sh -n tools/sshusers-test.sh tools/sshkeys-test.sh`, `python3 -m py_compile tools/sshusers-drive.py`, `make -n sshusers64-test sshkeys64-test`: clean.

## Not done

- **The boot tests** (a development-only day): `sshusers64-test` and `sshkeys64-test` are written, not run. What only a boot can tell:
  - whether the system ring, never made on a fresh disk, makes keyd answer the host key's Open with LOCKED (sshd then waits, as written) or with another refusal (sshd would end, and init give up on it);
  - whether ada, made by `useradd` after the disk was made with ann's slot, can unlock that disk at the next boot's log-in (useradd keeps a slot for each user, `files.slots`; user-keys64-test only ever unlocks with the disk's maker);
  - the session numbers sshkeys-test's machine side waits on: a command refused LOCKED is counted as session 2 (logind numbers it in `admit`, before the ring is asked) and never "ended", so the terminal's is session 3;
  - that the console's echo of `echo ann-at-the-pc` and its output reach the serial log as user-keys64-test's do.
- **Whether the machine's sshd should start at boot** now that it has a kept key and port 22: it stays `start when-asked` - a question for the user.
- **keyhost-1's own boot checks** (a replayed proof after `kill logind`, a log-in after `kill keyd`, keyring.host's refusals) are not added: they need a client that replays a proof, which OpenSSH is not.
- `sshd: the host key opened again in keyd` after keyd's restart is not in a boot test.
- The personal sshd's host key stays a file: mail 285's `ssh-host` in the user's ring is not built.

## The goals

- **Microkernel:** the host key never leaves keyd; sshd holds a channel that signs. The network's policy stays in the network service, one more channel of its own, the rule in the host-tested `net` crate. Nothing in the kernel.
- **Security:** the program facing the network has the narrowest names that let it work: `net.ssh` (port 22 and "net", not the filter, routes or clock), `login.remote`, `keyring.host` (one kind of key, sign and public only). Every failure is closed: a signer that cannot sign, or signs with another key, ends the exchange; logind refuses a session id keyd did not sign. Clients keep one host key across starts and boots, so a changed key means something.

## Testing note

host tests, builds and dry runs only (a development-only day):

- `cd ssh && cargo test` - 57, 1, 1 and 2 passed (2 new: a signer signs exactly H once; a failing or wrong signer ends the exchange with a DISCONNECT).
- `cd net && cargo test` - 154 and 13 passed (1 new: `net.ssh` listens on 22 and nothing more below 1024).
- `cd users && cargo test` - 29 passed. `cd servicefile && cargo test` - 43 passed. `cd protocols && cargo test` - 49 passed. `cd keyring && cargo test` - 34 passed.
- `make idl-check` - clean (net.idl's comments only).
- `cargo build --release` (x86_64 and `--target aarch64-unknown-none`) of `sshd`, `logind`, `keyd`, `init`, `shell`, `ssh`, `net` - no warnings; clippy on sshd - nothing new.
- `sh -n` of `tools/sshusers-test.sh` and `tools/sshkeys-test.sh`, `python3 -m py_compile tools/sshusers-drive.py`, `make -n sshusers64-test sshkeys64-test` - clean.
- Boot tests for the night: `sshusers64-test` (port 22, keyd's host key, the same after sshd's restart), `sshkeys64-test` (new: row 6's checks), and those this touches: `sshd64-test`, `aarch64-sshd-test`, `sshpty64-test`, `aarch64-sshpty-test` (the personal sshd, its host key now a `HostKey::Seed`), `keyring64-test`, `user-keys64-test`, `boot64-test` (net's new channel; init's two names), `net64-test` and the other network tests (net's request channels).
