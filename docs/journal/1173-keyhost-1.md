# keyhost-1 (K185 step 7): the machine's host key in keyd - keyring.host, and Fresh: logind refuses a session id keyd did not sign just now

*Journal entry #1173 · MaK-WSL, 2026-12-22. On `logind-2` (a74873abc; TheKernel 7443fb2), unmerged. Step 7 of `docs/design/k185-terminal-and-login.md` (sections 4.3 and 4.6, table row 7), with TheJat-WSL's answers T3 (the machine's host key in the system ring, a narrow `keyring.host`) and T4 (keyd records the exchange hashes it signed for 2 minutes; logind asks `Fresh(H)`, yes once) from mail 355. The step was TheJat-WSL's; TheJat-WSL is away for a long time (the user, 2026-12-22), so keyd's half is built here too. sshd's half - its manifest asking for `keyring.host`, and the ssh server signing through it - is not: it waits for the sshd-4 work running in another tree. A development-only day: host builds and checks only.*

*Files: `idl/keyring.idl` and what `make idl` writes from it (`protocols/src/keyring.rs`, `protocols/include/taaj/keyring.h`, `docs/protocols/keyring.md`, `idl/abi.lock`); `protocols/src/tests_keyring.rs`; `keyring/src/lib.rs` and `keyring/src/tests.rs`; `user/src/bin/keyd.rs`; `user/services/keyd.service`; `user/src/bin/init.rs`; `user/src/keyring.rs`; `users/src/remote.rs` and `users/src/remote/tests.rs`; `user/src/bin/logind.rs`.*

## Why

logind refuses a session id it accepted before, but its list lives in its memory: after logind starts again, a proof captured earlier (the bytes a client signed and its signature) would be taken again. The session id is the connection's first exchange hash H, and only the server's host key signs H. If that key is in keyd and keyd remembers what it signed, logind can ask whether the id is a key exchange this machine made just now (design 4.3, "Freshness, later"). TheJat-WSL's T3 and T4 settled the shape: the host key a kept key of the system ring, reached by sshd through a narrow `keyring.host`; keyd keeps each signed H for 2 minutes; `Fresh(H)` says yes once.

Searched first (`git log --all --grep 'Fresh'`, `-S 'keyring.host'`, `--grep 'keyhost'`, `--grep 'step 7'`, every branch's `idl/keyring.idl`): nothing built.

## What changed

- **`keyring.host`, a third narrow scope of keyd** (copied from keyring.volumes, k184-rest-1):
  - startup handle 6 (`grant keyring.host.in receive`, `serves keyring.host keyring.host.out send` in keyd.service); init makes and keeps the pair as it does keyring.volumes's;
  - **Open and Make** only for a system-ring kept key named `host.` and more, of kind sign (Ed25519): `keyring::host_key_allowed`, host-tested. The name is checked before the ring is read, and an opened key's kind after; a hybrid key is not one (it signs only signature blocks). Anything else is REFUSED with a reason, as volumes does;
  - **WaitUnlocked and State** as on keyring.admin, so sshd can wait for the ring. WaitUnlocked by name only for a host key's name: waiting for any other name would tell which keys are kept, keyring.admin's to know;
  - a key had there is marked `host_only` and answers **Sign** (1 to 64 bytes, else LENGTH) and **Public** alone;
  - **every message such a key signs is recorded**, the exact bytes and the tick, after the signature is made: `keyring::HostSigned`, 256 records allocated at keyd's start, each kept `HOST_KEEP` (2 minutes: twice sshd's LOGIN_GRACE). A free or expired room is taken first; with none, the oldest record is dropped, and its later Fresh is no (fail closed). The first drop is said once in keyd's log.
- **`Fresh` (37), keyring protocol 8, on keyring.admin only.** `h` (1 to 64 bytes): OK if it is among the records, and every record of it is used up; NO_SUCH otherwise; LENGTH for an empty or longer `h`. Nothing is on disk: a restarted keyd says NO_SUCH to all. The IDL's version history says so (version 8).
- **The client** (`taaj::keyring`):
  - `Keyring::host()` - "keyring.host";
  - `Keyring::host_key(name)` - Open, and Make (sign) on NO_SUCH, Open again on EXISTS (two makers at once);
  - `Keyring::fresh(h) -> Result<bool, KeyError>` - NO_SUCH is `Ok(false)`;
  - `HOST_SIGNED_MAX` re-exported.
- **logind** (`admit`): after `check_proof` gives the session id and logind's own `Used` list accepts it, logind asks `self.admin.fresh(&id)`. `users::remote::signed_just_now` turns the answer into the decision: yes goes on; no is `Refusal::NotSigned` ("this machine's host key did not sign its session id just now"); keyd's error or no keyring.admin is `Refusal::Unconfirmed`. Both refuse. The `Used` list stays as a second line. logind's header says step 7 is in; its start line without keyring.admin now says nobody logs in over SSH.

### What sshd should call (for sshd-4)

1. Its manifest: `uses keyring.host` (and no `keyring.admin`, no key file).
2. `let host = taaj::keyring::Keyring::host()`; while the ring is locked, `host.wait_unlocked("")` and wait on `Waiting::channel` (State answers too).
3. `let key = host.host_key("host.ssh-ed25519")?` - opened, or made on the first start. The name is a proposal; any `host.*` name works.
4. `key.public()` for the host key blob and fingerprint; `key.sign(&h)` for the exchange's signature (32 bytes for curve25519-sha256, at most 64). The ssh server must take a signer instead of a seed (T3, `ssh/src/server.rs:610`).
5. If keyd ends, the key's channel closes: sshd must open the key again (and every H signed before is forgotten - those log-ins are refused).

## Bugs

1. **protocols' host test did not compile since logind-2 (found running it here).**
   - *Evidence:* `cd protocols && cargo test` - `error[E0004]: non-exhaustive patterns: keyring::Request::Join(_) and keyring::Request::Fresh(_) not covered` at `src/tests_keyring.rs:8`; and it still asserted `VERSION == 6`, which logind-2's version 7 broke too.
   - *Cause:* logind-2 regenerated the protocol and ran `make idl-check`, not protocols' tests, which only kernel64-test runs (`Makefile`, `cd protocols && cargo test`). The test's `round` matches every request by hand.
   - *Fix:* Join and Fresh in `round` and in the requests read back (Fresh with 32 and 64 bytes), `VERSION == 8`, and their numbers and handles asserted (36 with 2 handles, 37 with 1). In this branch's first commit.
   - *Proof:* 49 passed.

## Tests

- `make idl` and `make idl-check`: keyring 8 written out, no released layout changed, the C headers compile.
- `cd protocols && cargo test`: 49 passed (failed to compile before, bug 1).
- `cd keyring && cargo test`: 34 passed, 3 new:
  - `host_keys_are_sign_keys_named_host`: `host.ssh-ed25519` sign only; not `host.`, `ssh-host`, `hostkey`, `host.Bad`, nor seal, derive or sign-hybrid;
  - `a_host_signature_is_fresh_once_within_its_time`: other bytes, a prefix, a longer one are no; yes once then no; expired no; signed twice fresh once; 64 bytes kept, 65 and none neither recorded nor fresh;
  - `a_full_host_record_drops_the_oldest_and_fails_closed`: 257 records drop the oldest, which is then no; a used-up or expired room is taken before a live one is dropped.
- `cd users && cargo test`: 28 passed, 1 new (`only_a_session_id_keyd_signed_just_now_goes_on`: yes alone goes on; no, keyd's error and no channel refuse, each with its own text).
- `cd servicefile && cargo test`: 42 passed, keyd.service read.
- Builds: `keyd`, `logind`, `init`, `shell`, `sshd` on x86_64 and AArch64, no warnings. Clippy on `keyd` and `logind`: nothing in the changed code (the two in `keyd.rs`'s `hibernate` doc predate this); clippy on the `keyring` crate: nothing.
- **For the next test night**, once sshd-4 signs through keyring.host and this branch is combined with it: `sshusers64-test` logs in as before (Fresh says yes); the same proof shown again after `kill logind` (init starts it again) is refused `this machine's host key did not sign its session id just now`; after `kill keyd` a log-in already past its key exchange is refused; `keyring.host` refuses `Open` of a non-`host.` key, `List`, and `Seal` on a host key.

## Not done

- **sshd's half** (sshd-4, in another tree): `uses keyring.host` in sshd's manifest, and the ssh server signing H through it. **Until then this branch refuses every SSH log-in through logind** (no H is ever recorded, so Fresh is always no). That is accepted: the branch is combined with sshd-4 before any test.
- The boot test above.
- **A limit:** a broken sshd holds keyring.host and can have keyd sign any 64 bytes, so it could sign an old captured H again and make it fresh. Fresh binds a proof to "this machine's host key, in keyd, signed its session id in the last 2 minutes": it closes a replay by any program without keyring.host, and by an sshd that only signs the exchanges it makes. Closing it against a broken sshd too would need keyd to make the exchange's ephemeral key and compute H itself, which the design rejected (4.3: the protocol would move into the trusted program).

## The goals

- **Microkernel:** the machine's host key never leaves keyd; sshd gets a channel that opens or makes host keys alone, and a key that signs and gives its public key alone. logind asks keyd; nothing new in the kernel.
- **Security:** fail closed throughout - a keyd restart, a dropped record, keyd silent, or logind without keyring.admin all refuse. Fresh is on keyring.admin only, so no program but logind can use up a record. Memory stays bounded: 256 records of 64 bytes, allocated at the start.

## Testing note

builds and host tests only (a development-only day):

- `make idl-check` - keyring 8 written out, no released layout changed, the C headers compile.
- `cd protocols && cargo test` - 49 passed (it did not compile since logind-2; fixed here).
- `cd keyring && cargo test` - 34 passed (3 new: host key names, a signature fresh once, a full record failing closed).
- `cd users && cargo test` - 28 passed (1 new: only keyd's yes lets a log-in go on).
- `cd servicefile && cargo test` - 42 passed.
- `cargo build --release` (x86_64 and `--target aarch64-unknown-none`) of `keyd`, `logind`, `init`, `shell`, `sshd` - no warnings.
- The boot test waits for sshd-4: until sshd signs through keyring.host, logind refuses every SSH log-in.
