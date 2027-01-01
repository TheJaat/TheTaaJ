# The hybrid key exchange's refusals, tested; its secrets wiped on drop (ssh-pq-tests-1)

*Journal entry · TheJat-WSL, 2027-01-01. On `ssh-pq-tests-1`, made from main (fab70a843; TheKernel dfa23ac, unchanged). TheTaaJ: the `ssh` crate (`kex.rs`, its tests, `server/tests.rs`, `tests/openssh_server.rs`), one comment in `users/src/remote.rs`.*

## Why

An audit of post-quantum key exchange found `mlkem768x25519-sha256` already there: ssh-1 (797) made the client's half and sshd-1 (913) the server's, and it is what both sides choose first, as OpenSSH 9.9 and later do. What it did not find were tests of what the hybrid must refuse. The good path was tested (every method and cipher both ways, against OpenSSH's sshd and ssh), but no test sent a share of the wrong length, a low-order X25519 key beside a good ML-KEM half, an encapsulation key failing FIPS 203's check, or a changed ciphertext. So this step adds those tests, and no new code path.

## What changed

- **Tests of the hybrid's refusals** (`kex.rs`; each runs with our suite and, with `--features audited`, the audited libraries' X25519):
  - `shares_of_the_wrong_length_are_refused`: C_INIT and S_REPLY a byte short, a byte long, and empty, each refused BadShare by the other side; a hybrid share sent to a curve25519 side, and the reverse; the same three lengths for curve25519-sha256.
  - `low_order_x25519_keys_are_refused`: zero, one, the two points of order 8, p - 1, p and p + 1 (not reduced), and zero with the top bit set (masked away), each as the X25519 half of a share whose ML-KEM half is good. Both sides refuse every one, as curve25519-sha256 does. A good ML-KEM half does not make up for a bad X25519 half.
  - `an_encapsulation_key_failing_the_modulus_check_is_refused`: 3329, 3330 and 4095 as the first coefficient and as the last (coefficient 255 of the third polynomial, whose 12 bits fall across the bytes the other way), each refused by the server. 3328 and 0 are still keys.
  - `a_changed_ciphertext_gives_another_k`: a bit changed at the ciphertext's start, middle and end. Decapsulation gives a secret, never an error (implicit rejection), and K is not the server's.
  - `the_hybrid_agrees_with_itself`: the shares' lengths, and the client's K equal to the server's.
- **The same refusals over the protocol.**
  - The client (`tests.rs`) gets them from the made-up server, which now has an option to change its S_REPLY. The change can be made on the way (after signing) or before the server hashes and signs it, keeping its own K. `a_hybrid_reply_that_is_not_one_is_refused`: a byte short, a byte long, empty, zero and low-order X25519 keys; BadShare, no host key offered to trust, a DISCONNECT with reason 3 (key exchange failed), and the same error for anything after. `a_changed_ciphertext_is_refused`: BadSignature and reason 3. Changed before signing, the share in H is the one the client has, so K alone differs, and that is enough for the signature to fail.
  - The server (`server/tests.rs`, `first_exchange`: a first exchange by hand) has `a_hybrid_share_that_is_not_one_is_refused`: the same five changes, plus an encapsulation key whose first coefficient is 4095. Each gets BadShare, a DISCONNECT with reason 3, and no KEX_ECDH_REPLY; the unchanged share gets its reply and NEWKEYS. `a_changed_encapsulation_key_gives_the_client_another_k`: a key changed on the way but still a key (t's last coefficient one more, mod q; a bit of rho). The server answers it, but the host key's signature is not on the H the client makes, even over the share as the server saw it. Unchanged, the signature is on it, so the test cannot pass for a wrongly made H.
- **The wipe** (`kex.rs`): a private `Wiped<N>` holds bytes that are wiped when it is dropped. X25519's result (`x25519_shared`, both methods, both sides), ML-KEM's encapsulated and decapsulated secrets, the 64 bytes hashed and the hash (`hybrid_k`, shared by both sides) are each held in one from the moment they are made. Before, `Ephemeral::shared` copied the decapsulated secret and the X25519 result straight from temporaries into `both`, and only `both` was wiped. The values still arrive by value from the suite, so a copy in a callee's frame or a temporary can remain; Rust gives no way to rule that out, and the rest of the crate has the same limit. The server's X25519 result was handled the same way. The refusal paths were wiped by hand, and now they are wiped on drop. Behaviour is unchanged: the same errors in the same order, and the same K (the tests against OpenSSH show it).
- **`users/src/remote.rs`**: `SESSION_ID`'s comment named only curve25519-sha256; both methods the server makes hash with SHA-256, so 32 stays.
- **`tests/openssh_server.rs`**: the 3 MB run through new key exchanges every 64 KiB now names `KexAlgorithms=mlkem768x25519-sha256` rather than relying on the client's default, and checks the server agreed on it (`Seen::method`).

## Not done

- **No boot of a Linux guest's OpenSSH against our sshd.** No existing boot has a Linux guest: netbench's other side is `netbench-host.py` on the host, and every SSH boot talks to this host's OpenSSH. Building one was out of scope. OpenSSH's ssh against our server, in the hybrid named and through more than ten new exchanges, is `tests/openssh_server.rs` on the host (above). The boots' OpenSSH 10.2 chooses the hybrid by default, and sshd64's 300000 bytes with `RekeyLimit=32K` go through it, but that boot does not name the method.
- The client's own ek is never checked by the client (it made it); a server can only send back a ciphertext, so the modulus check is the server's alone.

## Bugs

- None found in the hybrid: every refusal was already made. One mistake of this step's own: the first round of hand mutants restored each file with an mtime older than the mutated build's. After the modulus mutant, cargo kept using the mutated `crypto`, and later mutants' results showed unrelated failures. The restore now touches the file, and the two mutants that ran after it were run again (below).

## Tests

- `cd ssh && cargo test` and `cargo test --features audited` (each under the 3 GiB cap): 76 and 77 library tests, `tests/ecdsa.rs`, `tests/openssh.rs` (2; OpenSSH 10.2's sshd), `tests/openssh_server.rs` (2, and 3 with the feature; OpenSSH 10.2's ssh), `tests/vectors.rs` (2): all passed. `cargo clippy --all-targets` with and without the feature: no warnings.
- `cd users && cargo test`: 36 passed.
- Boots (x86_64): `make sshd64-test` (OpenSSH 10.2's ssh into our sshd, hybrid by default, 300000 bytes through new exchanges), `ssh64-test` (our ssh, 10 new exchanges sshd asked for), `sshusers64-test`: passed. `sshkeys64-test` failed twice, the same way, for a reason outside this step: "ann's command with her ring unlocked at the PC did not run (files locked)". SSH itself worked (ann's key let in, logind asked). The script's typer waits for `session,1,ended` before typing ann's `exit` at the PC, but `[display] session 1 ended` (ada's earlier session at the PC) is already in the log. So ann's PC session is ended at once, before the host's `ssh ann@ cat x` arrives, and her ring is locked. Left for the owner of `tools/sshkeys-test.sh`: it is not changed here.
- **Hand mutants**, each alone, then the new tests (a scratch script):
  1. the client taking an S_REPLY longer than CT + 32: caught by `shares_of_the_wrong_length_are_refused` and `a_hybrid_reply_that_is_not_one_is_refused`;
  2. the server taking a C_INIT longer than EK + 32: `shares_of_the_wrong_length_are_refused`, `a_hybrid_share_that_is_not_one_is_refused`;
  3. the all-zero X25519 result taken (`S::x25519` for `S::x25519_shared`): `low_order_x25519_keys_are_refused` and both protocol tests;
  4. FIPS 203's modulus check skipped (`crypto::mlkem::encapsulate`): `an_encapsulation_key_failing_the_modulus_check_is_refused`, `a_hybrid_share_that_is_not_one_is_refused`;
  5. K made without ML-KEM's secret: `a_changed_ciphertext_gives_another_k`, `a_changed_encapsulation_key_gives_the_client_another_k`;
  6. the client not checking the host key's signature on H: `a_changed_ciphertext_is_refused`.

## Testing note

- `cd ssh && cargo test --features audited` (and without): the new tests are `kex::tests::*` (five), `tests::a_hybrid_reply_that_is_not_one_is_refused`, `tests::a_changed_ciphertext_is_refused`, `server::tests::a_hybrid_share_that_is_not_one_is_refused`, `server::tests::a_changed_encapsulation_key_gives_the_client_another_k`. `tests/openssh_server.rs` needs OpenSSH's ssh on the host (it is passed over, and says so, without one); its rekey run needs an OpenSSH of 9.9 or later, which knows `mlkem768x25519-sha256`.
- Boots unchanged: `make sshd64-test ssh64-test sshusers64-test sshkeys64-test` build the ssh crate into sshd and ssh, and log in with the hybrid. sshkeys64-test fails at ann's first command on main's script too (Tests, above), not because of this branch.
