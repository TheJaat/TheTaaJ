# keycheck-host-1: keyring.host and Fresh checked on the machine

*Journal entry · TheJat-WSL, 2026-12-22. On MaK-WSL's sshd-k7 cc9b336d6 (keyhost-1 and audit-long-1 under it). keycheck, its manifest, the shell's names.*

## Why

keyhost-1 (K185 step 7, MaK-WSL) gave keyd a narrow channel, keyring.host, for the machine's sshd: it opens or makes only `host.*` Ed25519 signing keys, and such a key signs an exchange hash and gives its public key, nothing more. Every signature is recorded for 2 minutes, and keyring.admin's `Fresh` says once whether given bytes are among them: logind's check that an SSH session id was signed by this machine just now. keyring's host tests check the record (`HostSigned`); nothing on the machine checked keyd's answers. My own hostkey-1, written at the same time, is not pushed (MaK's is the one kept, mail 486); its boot checks are brought over here, written to keyhost-1's rules.

## Design

`host_checks` in keycheck, after the volume checks. keycheck's manifest lists keyring.host, so the shell must hold it to give it: shell.service lists it. The shell already holds keyring.admin, which opens every kept key, so it gains nothing. MaK-WSL adds keyring.host to `taaj::session::ADMIN_ONLY` at settings-guard-1, so that no console or remote session can be given it (mail 490).

## What changed

- user/src/bin/keycheck.rs: `host_checks`. On keyring.host:
  - refused (REFUSED): list, a key for the moment, a kept key not named `host.`, a `host.` key that seals or is hybrid, forget, lock, unlock, opening a name not `host.*` or `host.` alone;
  - a `host.` sealing key made on keyring.admin is not opened there (WRONG_KIND);
  - `host_key` makes the key in the system ring and has the same key again;
  - it signs 1 to 64 bytes, verifiably (LENGTH for 0 or 65), and does not seal, sign blocks, derive or describe itself.
- `Fresh` on keyring.admin:
  - true once for what a key had on keyring.host signed, from either channel;
  - false for what was never signed, for a prefix of what was, for a key for the moment, and for the host key opened on keyring.admin;
  - LENGTH for 0 or 65 bytes;
  - refused on keyring.host and on keyring.
- user/manifests/keycheck.manifest: `uses keyring.host`.
- user/services/shell.service and the Makefile's EXPECT_NAMES: keyring.host among the shell's names.

## Bugs

keyd answered every check as keyhost-1 says. One bug in this branch itself, found by MaK-WSL when merging it up (mail 492):

- **servicefile's host test failed:** `the_files_init_is_built_with_are_right` said "shell uses keyring.host: only sshd may". sshd-k7's test kept keyring.host for sshd alone, and this branch added it to shell.service. The boots did not show it: the test runs on the host (`cargo test` in servicefile/).
- **Fix:** the test now lets exactly sshd and the machine's shell use keyring.host, and says why. login.remote and net.ssh stay sshd's alone. That the shell's name never reaches a user's or SSH session is enforced at compile time by `taaj::session::ADMIN_ONLY`, from settings-guard-1 up (the condition of mail 490).
- **Proof:** servicefile's tests: 42 passed and 1 failed before; 43 passed after.

## Not done

- The record's expiry after 2 minutes and its drop when full are checked only on the host (keyring's tests): a boot check would wait 2 minutes or sign 257 hashes.

## Testing note

- Under the lock, fix10, on the old sshd-k7 aad5d7a2a with audit-long-1 merged in (0e5934197):
  - `keyring64-test` and `aarch64-keyring-test` passed: "[keycheck] 120 checks, all passed".
  - `boot64-test` failed only in clib's sigqueue "finding 1" check, which full-m4b fails the same way (MaK-WSL's sigqueue-check-1 fixes the check); auditd never ended and nothing leaked.
- On the new sshd-k7 cc9b336d6 (4c9a54570): `keyring64-test` passed, 120 checks.
