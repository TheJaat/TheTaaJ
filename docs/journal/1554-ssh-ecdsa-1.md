# SSH with ECDSA P-256 keys, host and user, from keyd (ssh-ecdsa-1)

*Journal entry · TheJat-WSL, 2026-12-26. On `ssh-ecdsa-1`, made from `ecdsa-keyd-1` (f2336efb9; TheKernel 6dc35411), whose keyd kind 5 (`sign-p256`) this step uses. TheTaaJ: the `ssh` crate, `users::remote`, sshd, logind, ssh, keyd's keyring.host, the `keyring` crate's host-key rule, the `keyring` client, keycheck, the shell's `sshkey`, `idl/login.idl`'s words, the fuzz target, `tools/sshusers-test.sh`, K185's row. TheKernel: `kernel64/scripts/ssh-test.sh`.*

## What was there first (step 0)

- **K185's row** lists "RSA/ECDSA" and keys from keyd. ssh-1 (797), ssh-rekey-1 (910) and ecdsa-keyd-1 (1554) all list ECDSA host and user keys under Not done.
- **Branches:** `git branch -r | grep -i -E 'ecdsa|p256|ssh'` - ecdsa-keyd-1 (this step's base, unmerged), p256-ecdh-1 and p256-points-1 (merged), and the ssh, sshd and git-ssh branches. None has ECDSA in SSH. `git grep -i nistp256` found only the key exchange's refusal of `ecdh-sha2-nistp256` (kex.rs's tests), logind's test that refuses an `ecdsa-sha2-nistp256` line, and ecdsa-keyd-1's comments.
- **What existed and is used, not redone:**
  - keyd's kind 5 (ecdsa-keyd-1): Sign gives ECDSA's r || s over SHA-256 of the data, Public the 65-byte SEC 1 point; keyring protocol 14.
  - `crypto::ecdsa` (tls-3): `public_p256`, `sign_p256` (RFC 6979, constant time), `encode_der`, and `Suite::ecdsa_p256_verify` (DER) in both suites; `crypto::p256::EcPoint::from_bytes` (on-curve check).
  - The `ssh` crate's Ed25519 everything: `HostSigner` (sshd-k7), `Proof` (sshd-4), the client and server state machines.
- **What was Ed25519-only and changed:** the key and signature blobs, `Identity` everywhere a key was passed, the KEXINIT host key list (fixed to `ssh-ed25519`), keyring.host's rule (`host_key_allowed`: kind Sign alone; keyd.rs's Open check), sshd's single kept key, logind's 32-byte key field, authorized_keys and `etc/ssh/authorized/NAME` parsing, `sshkey add`.

## What it is

- **The `ssh` crate's keys** (`keys.rs`):
  - `PublicKey`: `Ed25519([u8; 32])` or `P256([u8; 65])`, the point always checked on the curve when made from bytes. `from_blob` / `blob` (RFC 5656 3.1: `string "ecdsa-sha2-nistp256", string "nistp256", string Q`), `from_raw` / `raw` (32 or 65 bytes: what keyd gives and login.remote carries), `line`, `fingerprint`.
  - Signatures stay 64 raw bytes for both kinds - Ed25519's, or ECDSA's r || s - so `Proof` and login.remote are unchanged in form. `signature_blob` writes RFC 5656 3.1.2's `string (mpint r, mpint s)`; `read_signature` takes back only two mpints in their shortest form (a zero byte only before a top bit; none negative, none empty), each 1 to n - 1, nothing after either; `verify` checks r and s in range again, then the suite's verifier over SHA-256 of the message (RFC 5656 6.2.1). A name that differs from the key's own, or a near one (`...@openssh.com`), is refused.
  - `P256Identity` (d and its point, wiped when dropped) and `any_private_key`: OpenSSH's unencrypted ECDSA key files (`string "nistp256", string Q, mpint d`), d range-checked and d G compared with Q. `private_key` still means Ed25519 alone (NotEd25519 for an ECDSA file); `KeyError::OtherType` for another type.
  - `Signer` (the old `HostSigner`, which is now a name for it): `algorithm`, `public`, `sign`. `Signing` is a key that signs: `Seed` (Ed25519 held), `P256` (held), `Signer` (elsewhere). A signer's public key is taken only if of the algorithm it said, and its signature only if it verifies under that key - so neither side ever sends what the other would refuse.
- **The key exchange** (`kex.rs`): `Negotiated::host_key`. The client offers `ssh-ed25519,ecdsa-sha2-nistp256` (OpenSSH's own order); the server's KEXINIT lists the types of the keys it has, in its order, and agrees the client's first one it has. The client takes a host key blob only of the type agreed (RFC 4253 7.1), not merely one it knows.
- **The server** (`server.rs`): `ServerConfig::hosts`, the host keys in order (`HostKey` = `Signing`); the exchange signs with the first of the type agreed. USERAUTH_REQUEST takes either type, the algorithm name being the blob's own type; PK_OK names the key's own algorithm.
- **The client** (`lib.rs`): `Config::identity` is a `Signing` - a key file's, or keyd's; `Error::KeyFailed` when a key kept elsewhere cannot sign (said to the server as BY_APPLICATION, not a protocol error).
- **keyring.host** (keyring crate, keyd): the name fixes the kind. `host_key_kind`: a name starting `host.ecdsa-` is a P-256 key, any other `host.*` an Ed25519 one; `host_key_allowed(name, kind)` requires exactly that kind (and `host.ecdsa-` alone names nothing). keyd checks it at Make and, newly, at Open: an Ed25519 key an administrator kept as `host.ecdsa-x`, or a P-256 key kept by an Ed25519 key's name, is WRONG_KIND there. WaitUnlocked and Open pass any host key's name to that check. Sign (at most 64 bytes) and Public alone, and Fresh's record, are as for Ed25519: keyd records what any host key signed. `taaj::keyring::Keyring::host_key(name)` makes the kind the name fixes.
- **sshd**:
  - the machine's: `host.ssh-ed25519` and `host.ecdsa-sha2-nistp256` in keyd, each opened or made, offered in that order. On a machine that had only the Ed25519 key, the machine's sshd makes `host.ecdsa-sha2-nistp256` at its first start after this step. That is intended: the key then stays the same at every start, as the Ed25519 one does, and its line is in the log for known_hosts; the ECDSA key after the Ed25519 one (which waits for the ring), and a keyd that will not have it leaves Ed25519 alone, said. Each public key checked to be of its name's algorithm; both lines in the log for known_hosts.
  - sshd-2's: `-h` may be given once per type; by default `ssh_host_ed25519_key` and `ssh_host_ecdsa_key`, each if there, at least one. The file's text is wiped once read. authorized_keys takes both types, the line's type the blob's.
- **logind** (`users::remote`): the key lists, `sshkey add`, `check_proof` and `may_log_in` take `PublicKey`; Check, Shell and Exec take a 32- or 65-byte key (BAD for anything else, or a point off the curve). The ECDSA proof checked with crypto's own verifier (`Ours`), as Ed25519's was. login.idl's words say so; its layout and version are unchanged (`make idl-check`).
- **ssh** (the client): `-i` takes an ECDSA key file, or `keyring:NAME` - the kept key NAME in the session's own ring (kind Sign or SignP256), signing in keyd (`RingKey`, a `Signer`); the manifest gains `uses keyring` (never keyring.admin). `ssh -y -i KEY` prints the public line for authorized_keys.
  - The host key types it asks for (second commit, after the review): those known_hosts already holds for the host come first, as OpenSSH orders them (`keys::known_types`, `kex::host_key_order`, `Config::host_keys`). With both known, or none, the default order applies (Ed25519 first), and accept-new adds the key shown.
  - The ring's channel is closed as soon as `-i keyring:NAME`'s key is opened, so for the connection ssh holds only that one key's channel. Without `-i keyring:`, ssh never looks the ring up.
- **A user's Sign key now signs SSH authentication too.** `-i keyring:NAME` takes any of the user's Sign (Ed25519) or SignP256 keys, so a key made for other signing (`keyring sign`) can now also sign an SSH USERAUTH request. The session id keeps the two domains apart. What SSH has signed begins with `string session_id` (the length 32, then the first exchange's hash, fresh for each connection), followed by `byte 50` (USERAUTH_REQUEST), the user, "ssh-connection" and "publickey" (RFC 4252 7). A signature made by `keyring sign` passes as an SSH login proof only if its message has exactly that form for a session that is being set up. A signer would have to be handed that connection's exchange hash before the login, which only the parties to the exchange have. The reverse direction, a login proof taken as a signature in another format, depends on that format; I did not check every format that signs with a user's key. Using a key of its own for SSH (`keyring make sign-p256 ssh`) avoids the question.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| A signature's form between the pieces | 64 raw bytes for both kinds (r \|\| s for ECDSA) | The SSH blob: login.remote's `signature` and `Proof` would change form, and logind would parse mpints too; keyd already gives r \|\| s |
| keyring.host's rule for kind 5 | The name fixes the kind (`host.ecdsa-*` P-256, the rest Ed25519), checked at Make and Open | Any signing kind for any `host.*`: sshd could be handed a key of a type it did not name, and an administrator's mistake would change what the machine's host key is |
| Which host key first | Ed25519 offered first by both sides | ECDSA first: OpenSSH puts Ed25519 first too, and known_hosts lines made before this step are Ed25519 |
| When keyd will not have the ECDSA host key | Ed25519 alone, said | Refusing to start: an older keyd, or a ring that cannot make the key, would leave the machine with no sshd |
| ECDSA r and s out of range | Refused by the reader and again by `verify` | Left to the suite: our verifier and BearSSL's refuse them too, but the check costs nothing and does not depend on which suite is chosen |
| A user key in keyd | `ssh -i keyring:NAME`, the session's ring | An agent (ssh-agent's protocol): a program of its own, for a later step |

## Bugs

1. **`have()` in the new tools test waited for ever** (found when the test ran with `--nocapture`). `ssh-keygen -h` read the test's inherited standard input; under the harness it had none and the first run passed, with a terminal it hung. Fixed: the probe's input is /dev/null. The proof: the run finishes in under a second either way.
2. **The ECDSA test against OpenSSH's client asked "Overwrite (y/n)?"** (found by the first run with `--features audited`): the second suite's pass made `other_ecdsa` again in the same directory. Fixed: one file per suite. The proof: `openssh_server` passes with both suites.
3. **`host.ecdsa-` alone was an Ed25519 key's name** (found by my own test of the rule): `host_key_kind` said Sign for a name no longer than the prefix, so `host_key_allowed("host.ecdsa-", Sign)` was true. Fixed: any name starting `host.ecdsa-` is P-256's, and the prefix alone names nothing. The proof: `host_keys_are_sign_keys_named_host` passes.
4. **A hand mutant run started while a boot test was building** (found by me a few minutes in: I stopped it). Mutants change sources in place, and `make keyring64-test` rebuilds the programs from them. The mutated file was the `ssh` crate's (`p256_in_range`, `<` made `<=`), which keyring64-test's programs (keycheck, keyd, keyring) do not use. ssh64-test and sshusers64-test rebuilt the programs from the restored sources (cargo saw the newer file). After that, mutants ran only once a boot's image was built and booting; they use the crates' own target directories.
5. **sshusers64-test's client gave up before sshd listened** (found by the first run: "never saw session 1 ended", and no known_hosts in the work directory). The host side waits for "sshd: listening" for 300 s from the script's start, and that time includes waiting for a boot slot and typing every `sshkey add` line. The ECDSA key's 172-character line pushed it past. Fixed: 600 s. The proof: the second run's sessions all ran.
6. **The test's ECDSA sessions checked the Ed25519 known_hosts** (found by the second run: "REMOTE HOST IDENTIFICATION HAS CHANGED ... Offending ED25519 key in known_hosts:1"). ssh takes an option's first value, so the `-o UserKnownHostsFile=known_hosts_ecdsa` placed after `$OPTIONS` was ignored. Fixed: `ECDSA_OPTIONS` of its own. OpenSSH's refusal also showed that the machine's sshd sent its ECDSA host key when asked for that type. The proof: the third run passed.
7. **Three hand mutants survived the first round** (2, 11 and 13 below):
   - the zero check in `p256_in_range`: the reader refuses a zero mpint by its form and the suites refuse r = 0, so no test reached this layer. Now tested directly.
   - `Signing::public`'s algorithm filter: no test had a signer naming one type and giving a key of the other. New test `a_signer_is_held_to_its_algorithm_and_key`.
   - the client's check that the host key is of the agreed type: no test server sent another type. New option in the made-up server, and new test `a_host_key_of_another_type_than_agreed_is_refused` (an ECDSA key, well signed, after a KEXINIT that offered only ssh-ed25519: BadHostKey).
   
   All three are caught now.

8. **The client ignored known_hosts when it chose the host key type** (found by the independent security review of the first commit). If known_hosts held only a host's ECDSA line, ssh still asked for Ed25519 first. A server with both keys showed its Ed25519 key, and ssh refused a legitimate host as changed. Fixed in the second commit, as OpenSSH does it: before KEXINIT, the types known_hosts holds for the host go first in the list. The proof:
   - host test `server::tests::the_host_key_type_known_is_asked_for_first`. ECDSA known alone gives ECDSA chosen and Known::Yes; Ed25519 known gives Ed25519; both known (in either line order) give the default order; none known (empty, another host's line, a revoked line) gives the default and Unknown, then the accept-new line is known.
   - `tests/openssh.rs`: real sshd with both keys, the ECDSA key alone expected, gives ECDSA.
   - ssh64-test: a fifth sshd with both keys, known_hosts on the disk holding its ECDSA line alone, lets the machine's ssh in without accept-new.

## Testing note

- **Host tests:**
  - `cd ssh && cargo test --release --features audited` (after `make crypto-c-host`): 67 library tests, `tests/ecdsa.rs`, `tests/openssh.rs` (2), `tests/openssh_server.rs` (3), `tests/vectors.rs` (2), all passed; and the library without the feature (66). New:
    - `keys::tests::ecdsa_keys_and_signatures_as_openssh_makes_them`: OpenSSH 10.2's vectors in `ssh/tests/` (`ssh-keygen -t ecdsa -b 256` and `-Y sign`): the key file and line the same key, ssh-keygen's fingerprint, OpenSSH's SSHSIG signature (r 32 bytes, s 33 with its zero byte) checked by both suites and re-encoded byte for byte, nothing else checked by it.
    - `malformed_ecdsa_key_blobs_are_refused`, `malformed_ecdsa_signature_blobs_are_refused`: another curve or algorithm name, a point off the curve, compressed, hybrid-prefixed, with x not below p, the identity, a byte after, every cut; r or s zero (empty or a zero byte), n, n + 1, negative, an unneeded zero byte, 33 bytes of number, a third mpint, bytes after, every cut; `verify` refusing raw r = 0 and s = n.
    - `ecdsa_private_key_files_are_checked`: every byte of the private part flipped gives Damaged or the same key, never another.
    - `kex::tests::host_key_types_are_agreed`; `server::tests::ecdsa_host_and_user_keys_between_our_client_and_server` (held and signing elsewhere, both host keys, a signer signing with another key: HostKeyFailed, a stranger's ECDSA key refused; every suite pairing); `an_ecdsa_request_that_does_not_hold_together_is_refused`.
    - `tests/ecdsa.rs`, with the host's tools: a key ssh-keygen makes, read here; its SSHSIG signatures of three messages checked here; 24 of ours, in SSHSIG files, checked by `ssh-keygen -Y check-novalidate` (and refused for another message), r and s each seen with and without a zero byte; an OpenSSL key the same as ssh-keygen's import of it, 8 OpenSSL signatures checked here and 8 of ours by `openssl dgst -verify`.
    - `tests/openssh.rs` (our client, OpenSSH's sshd): Ed25519 chosen when sshd has both; with `HostKeyAlgorithms ecdsa-sha2-nistp256`, each exchange method with sshd's ECDSA host key checked and an ECDSA user key file let in (sshd logs ECDSA); a user key signing elsewhere, as keyd's; one signing with another key: KeyFailed, nothing sent; a stranger's ECDSA key refused.
    - `tests/openssh_server.rs` (OpenSSH's ssh, our server): the ECDSA host key alone with each method and an ECDSA user key; both host keys, with known_hosts holding either type; the ECDSA host key signing elsewhere; a stranger's ECDSA key refused; a changed ECDSA host key refused by the client.
  - `cd users && cargo test --release`: 31, new `an_ecdsa_key_is_listed_and_its_proof_checked` (a 32-letter name's ECDSA proof fits login.idl's bytes8; other key of either type, other name, changed signature, r zero: refused).
  - `cd keyring && cargo test --release --features audited`: 75 (`host_keys_are_sign_keys_named_host` extended).
  - `cd protocols && cargo test --release` (54, login.rs regenerated); `cd servicefile && cargo test --release` (ssh.manifest changed); `make idl-check`; `cd fuzz && cargo check --bin ssh`; `cargo check` of the user programs sshd, keyd, logind, ssh, shell and keycheck.
    - `tests::a_host_key_of_another_type_than_agreed_is_refused`, `keys::tests::a_signer_is_held_to_its_algorithm_and_key` (Bugs 7).
- **Hand mutants** (a scratch script; each applied alone, then the crate's tests under the 3 GiB cap: ssh's library and its three OpenSSH test files with `--features audited`, then keyring's and users' library tests; each restored). 19 in all. 16 were caught on the first round, and the other three after the tests in Bugs 7:
  1. n counted in range
  2. zero counted in range
  3. an unneeded zero byte taken
  4. a negative mpint taken
  5. 33 bytes of number taken
  6. bytes after the mpints taken
  7. any curve name taken
  8. any point prefix taken
  9. s written as a string, not an mpint
  10. a signer's signature not checked
  11. a signer's key of another type taken
  12. the server not matching the algorithm to the blob
  13. the client taking a host key of another type than agreed
  14. the server agreeing a host key type it does not have
  15. the client preferring ECDSA
  16. keyring.host taking a host key of any kind
  17. host keys always made as Ed25519
  18. an authorized line's type word not checked against its blob
  19. a proof's algorithm name not checked
- **Boots** (TheJat-WSL, 2026-12-26, one boot slot at a time):
  - keyring64-test passed: "[keycheck] 167 checks, all passed" (13 new: `host_p256_checks` - keyring.host makes `host.ecdsa-keycheck` as a P-256 key, its point, ECDSA over SHA-256 of a hash, Fresh once, no Ed25519 key by an ECDSA name and no P-256 key by an Ed25519 one, at Make and at Open), and the ring kept across the second boot.
  - ssh64-test passed: TheKernel's `ssh-test.sh` extended with a fourth host sshd whose only host key type is ECDSA - `ssh -y -i id_ecdsa` printed the key file's line, the machine's ssh took the ECDSA host key with accept-new and checked it ("host key SHA256:... checked"), and sshd logged "Accepted publickey ... ECDSA SHA256:...".
  - sshusers64-test passed (third run; Bugs 5 and 6). `tools/sshusers-test.sh` changes:
    - the machine's sshd said both host keys from keyd ("[keyd] made host.ecdsa-sha2-nistp256, a sign-p256 key"; both lines the same at both starts);
    - `sshkey add ann` took her ECDSA key;
    - OpenSSH's ssh, with `HostKeyAlgorithms ecdsa-sha2-nistp256` and only the ECDSA host line known, checked keyd's ECDSA signature;
    - ann logged in with her ECDSA key ("[logind] user 1001 from 10.0.2.2, key SHA256:1cie...: logged in (session 8)", the fingerprint ssh-keygen gives);
    - a stranger's ECDSA key was refused;
    - the sessions before and after were unchanged (ada is now session 9).
  - quickboot64-test passed: the shell in 1.830 s. This image was built from the final sources, after the tests of Bugs 7.
- **Second commit (after the independent review), on TheJat-WSL, 2026-12-26:**
  - ssh with `--features audited`: 68 library tests, plus ecdsa.rs, openssh.rs (2, with the known-type case against real sshd), openssh_server.rs (3) and vectors.rs (2). The library without the feature: 67. `cd fuzz && cargo check --bin ssh`.
  - Hand mutants of the new code, each alone (ssh's library and openssh.rs):
    1. host_key_order ignoring the known types: caught.
    2. host_key_order putting the unknown types first: caught.
    3. known_types counting marker lines: survived, and is equivalent. A marker line's first word is the marker, never a host name, so it is passed over anyway.
    4. known_types counting other hosts: caught.
    5. the client sending the default list: caught.
    6. the client choosing by the default list: caught.
    7. the client keeping names it does not know: survived at first; caught after the `chosen_with` cases were added.

    The ring's channel closed early in ssh.rs cannot be seen from a host test, so no mutant was run on it.
  - Boots:
    - ssh64-test passed on its second run. The first failed at its first check: under a load average of 19, the console lost keystrokes, and "id_ed25519" arrived as "i". In that same first run, the new fifth sshd case passed: "known ecdsa", and sshd logged "Accepted publickey ... ED25519".
    - sshusers64-test passed.
    - quickboot64-test passed (1.632 s).
- Reviewed (the whole `git diff --cached` of both repositories, as a reviewer): the mpint reader against RFC 4251 5 (positive, shortest form) and OpenSSH's sshbuf rules; r and s range checks before and in `verify`; a signer's key and signature checked before use on both sides; the host key type agreed, not merely known; keyring.host's least privilege (the name fixes the kind at Make and Open; Sign of 64 bytes and Public alone, as before); login.remote's lengths (32 or 65, else BAD, the point on the curve); no secret copies left (P256Identity wiped on drop, sshd's key file text wiped, sshd's per-connection copies dropped with the Server). Found: Bugs 3 before the commit, and the client's KeyFailed going out as "protocol error" (now BY_APPLICATION). No debug output.

## Not done

- **A booted keyd user key against a server.** `ssh -i keyring:NAME` needs a session ring with a kept key; the machine's shell in ssh64-test has only the plain "keyring", which keeps no keys. The path is host-tested with a keyd-like signer against OpenSSH's sshd (`tests/openssh.rs`), and keyd's kind 5 Sign through a ring is keycheck's. A boot would log in as a user with per-user keys (sshkeys64-test's disk), `keyring make sign-p256 NAME`, `ssh -y`, then ssh to the host's sshd.
- **Agent forwarding and an agent**, RSA keys, `ecdsa-sha2-nistp384/521`, certificates (`*-cert-v01@openssh.com`), `ecdh-sha2-nistp256` key exchange.
- **A signing-only keyring scope for ssh.** The review asked for ssh to drop its keyring authority when it does not need it. ssh holds no ring channel unless `-i keyring:` is given, and once the key is open it holds that key's channel alone. But the manifest's `uses keyring` still lets the program look the user's whole ring up at any time: a program cannot drop one name from its registry namespace while it runs. Closing the whole registry channel would also cut lookups the library makes later (the allocator's), and a later lookup could then go to a reused handle number. The long-term fix is a keyd scope that gives a session's programs signing with the user's SSH keys alone (Sign and Public on keys marked for SSH), named in ssh.manifest in place of `keyring`.
- **sshkeys64-test** (sealed homes over SSH) was not run: it uses the Ed25519 host key alone through the same paths sshusers64-test covers.
