# ECDSA P-256 keys in keyd (ecdsa-keyd-1)

*Journal entry · TheJat-WSL, 2026-12-26. On `ecdsa-keyd-1`: `origin/stack-night-1` (6bc4ac3fe), with `origin/keyd-lock-1` and `origin/j102-kernel-1` merged in first, because both change keyd and the keyring crate. TheTaaJ: the `keyring` crate (kind 5, `sign-p256`), keyd's key channel, the client (`taaj::keyring`), the `keyring` command, `keycheck`, `idl/keyring.idl` (version 14), crypto's timing tool, K182's row. TheKernel: the two merges, two fixes needed to build them, and `keyring-test.sh`.*

## What was there first (step 0)

- **No item row says "ECDSA in keyd".** The item comes from my lists to MaK-WSL (mail 502, 504; CLAIM in 527). Its roots are in the journals' "not done" lists. ssh-1 (797) and ssh-rekey-1 (910) list "RSA and ECDSA keys, user and host". K185's row lists "keys from the key service" and "RSA/ECDSA". tls-3 (509) gave TLS servers an ECDSA key, but read from a file (`tls::keyfile::read`), not from keyd. K182's row says keyd signs with Ed25519 only.
- **The cryptography was already there and checked.** None of it is redone here:
  - `crypto::ecdsa::sign_p256` (tls-3, 509): RFC 6979's nonce, the constant-time Montgomery ladder, the masked inverse, the secrets wiped.
  - `Suite::ecdsa_p256_sign` is in both suites. `Audited` is BearSSL's `br_ecdsa_i31_sign_raw`, whose nonce is RFC 6979's too.
  - Its vectors: RFC 6979 A.2.5, OpenSSL's deterministic signatures, and every Wycheproof P-256 message signed and checked (`crypto/tests/vectors.rs`, `ecdsa_p256_signing`).
  - K179's timing row "ECDSA P-256 sign, the private key", and K180's move to ours (921: `Chosen` takes ours for ECDSA).
- **Branches:** `git branch -r | grep -i -E 'ecdsa|p256|keyd'` lists k245-keyd-1, keyd-hibernate-1, keyd-lock-1 (round 2, not merged), p256-ecdh-1 and p256-points-1 (both merged). None has ECDSA keys in keyd.
- **The plan this step takes, and what it leaves for a decision.**
  - The curve is P-256. It is the only curve with a signer here; tls-3 left P-384 signing out, and clients expect P-256.
  - keyd gets the key kind and its uses, because every consumer needs those first.
  - The consumers are not chosen here. sshd's `ecdsa-sha2-nistp256` host and user keys need the `ssh` crate's algorithm and keyring.host's rule (K185). A TLS server signing through keyd needs `tls::ServerConfig` to take a signer instead of the scalar (K37). Both are listed under Not done.

## What it is

- **Kind 5, `sign-p256`** (`keyring::Kind::SignP256`): an ECDSA private key on P-256. Its 32 secret bytes are the scalar d itself, big-endian, 1 to n - 1. That is what a TLS server's key file (RFC 5915) and an OpenSSH ECDSA key hold, so one can be imported as it is.
  - **Made:** random bytes drawn again until they are in range (FIPS 186-5, A.2.2). The range is checked by mask (`Scalar::from_bytes_checked`), so only a redraw shows in the time, about once in 2^32 keys. Eight draws out of range in a row means the generator is broken: RANDOM, not an endless loop (`P256_DRAWS`).
  - **Derived:** FIPS 186-5's A.2.1 (the review round). 48 bytes c of HKDF's output (n's 256 bits and 64 more; the kind is in the info, as for every kind), and the key (c mod (n - 1)) + 1 (`Scalar::from_wide_nonzero`). The remainder is taken a bit at a time in 384 fixed steps, each a doubling, the bit added and n - 1 taken off by mask, so there is no branch or memory access that depends on c, and its copies are wiped. There is no second try, so the derived key is the same each time; the bias is below 2^-64. This map is fixed now: a derived key is the same at every boot, so changing the map later would change every derived key.
  - **Imported:** LENGTH unless the 32 bytes are in 1 to n - 1 (`fits`).
  - **Opened from the disk:** DAMAGED if a kept file's sealed bytes are not in range. Only a keyd with other rules could have written one.
- **`keyring::sign_p256`:** ECDSA on P-256 over SHA-256 of the message, through the suite: r || s, 32 bytes each.
  - s is as computed, not made low. TLS and SSH accept either, and RFC 6979's examples and BearSSL's signer give it so; that keeps the bytes comparable.
  - RFC 6979's nonce makes the signature deterministic: the same key and message always give the same bytes.
  - WRONG_KIND for any other kind; LENGTH for a secret that does not fit.
- **The public key** (`public_key`): SEC 1's uncompressed point, 0x04 || x || y, 65 bytes (`P256_PUBLIC`). It is d G by `crypto::ecdsa::public_p256` (the constant-time ladder), which wipes its copy of d. `Suite::p256_mul` is not used: in both suites it leaves a copy of the scalar unwiped (the review round). The point is the same whichever suite signs, and the tests check it against RFC 6979's and against the audited suite's verifier.
- **keyd** (`use_key`): on a sign-p256 key's channel, Sign answers `sign_p256` and Public answers the point.
  - Everything else answers WRONG_KIND: Seal, Unseal, Derive, SignBlock (docs/signatures.md has no ECDSA version), and SignMemory (kernel keys are Ed25519).
  - keyring.host still makes and opens only Ed25519 `host.*` keys.
  - Make, Open, Import, Describe, kept keys, lock and the user rings need no change: they go by kind.
- **The protocol:** keyring version 14, with no new request. Kind 5, and Sign's, Public's and Import's words for it (`idl/keyring.idl`, `docs/protocols/keyring.md` regenerated, abi.lock's version 14 lines).
- **The client and the command:**
  - `Key::sign` says what it returns for a P-256 key. `P256_PUBLIC` is exported.
  - `keyring make|import sign-p256 NAME` works, and `keyring public NAME` prints the 65-byte point.
  - `keyring sign` makes signature blocks, so for a P-256 key it says "not something this kind of key does".
- **keycheck** (`p256`): 23 checks through keyd's channels.
  - Keys for the moment: kind and public form, a signature checked by `Chosen`'s verifier, not for other bytes, the same signature twice, 8 KiB and empty messages, and the refusals.
  - Derived keys: the same each time, another for another context.
  - Kept keys: opened again, the same key.
  - Imported: RFC 6979's A.2.5 key, whose signature of "sample" keyd gives byte for byte. Zero and n are refused, and nothing is kept for them.
  - keyring.host refuses a P-256 key.
- **Timing tool** (`crypto/examples/constant_time.rs`):
  - Three rows added: the range check, the HKDF map, and d G through each suite's `p256_mul`.
  - A second argument picks rows by name: `constant_time 20 ecdsa-keyd-1` runs this step's rows and the control.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What the secret is | The scalar d, 32 bytes | A seed hashed to d at each use: then an existing TLS or SSH key could not be imported, and the kept file would hold something no other tool reads |
| New keys out of range | Drawn again, by mask, at most 8 times | `from_hash_nonzero` on random bytes: a bias of 2^-32 is harmless, but FIPS 186-5's rejection method is the textbook one for new keys, and its one branch is as rare as RFC 6979's own |
| Derived keys | FIPS 186-5 A.2.1: 48 bytes of HKDF reduced mod (n - 1), plus 1 | 32 bytes mapped the same way (the first version): a bias near 2^-32; drawing HKDF again with a counter: a branch on the secret, and a second format for the info |
| What Sign signs | SHA-256 of the data, keyd hashing | A digest given by the client: a client could have any 32 bytes signed with no message behind them, and the two protocols that need this (TLS 1.3's CertificateVerify, SSH's exchange hash) send short messages anyway |
| The signature's form | r \|\| s, raw | DER: SSH wants two mpints, TLS wants DER; the caller encodes (`crypto::ecdsa::encode_der`) |
| Low s | Not forced | Neither TLS nor SSH asks for it; RFC 6979's vectors, OpenSSL and BearSSL give s as computed |
| A version bump | 14 | No bump: version 10 and 12 added no request and were still bumped; a client asks the version to know kind 5 is there |
| keyring.host | Ed25519 only, as before | Opening it to P-256 now: sshd cannot use the key yet, and Fresh's records would cover a second algorithm without a consumer to test them |

## The merges

keyd-lock-1 and j102-kernel-1 both change keyd and the keyring crate, so both were merged before any change, as the round-2 merge will be.

- **TheTaaJ, keyd-lock-1:**
  - `idl/abi.lock`, `keyring/src/lib.rs`, `keyring/src/tests.rs`: both sides added, so both were kept, with the closing brace git shared between them given back to each.
  - `servicefile`'s guarded prefixes: both, `["ssh.", "desktop.window-limit", "swap.", "power.suspend-wait"]`, and the test's list too.
- **TheTaaJ, j102-kernel-1:** abi.lock's keyring 13 lines and CheckLocked, both kept.
- **TheKernel, keyd-lock-1 into stack-night-1 (6e5d72df):** `channel.rs` was a semantic conflict, not only a textual one. keyd-lock-1 made a message's bytes `channel::Bytes`, wiped when freed. stack-night-1's pipe work (pipe-capacity-1) grows a stream's last message in place and drains a part off its front, with Vec's own methods. Reconciled so that nothing leaves bytes unwiped:
  - `Bytes::grow_to` moves the bytes into a new allocation and drops the old Bytes, which wipes it. A plain `reserve` would have freed the old copy unwiped.
  - `Bytes::remove_range` moves the tail down, then wipes the bytes the move left past the new end, in the spare room that `Drop` does not see.
  - The join uses `push` (inside the room grown), and the part taken is a Bytes.
  - A host test checks both (`a_stream_s_joins_and_parts_leave_no_bytes_unwiped`).
- **TheKernel, the build (b8bde49e):** `ipc.rs`'s K251 register messages, queued and put back, built `Message { data: Vec }`. They are Bytes now, reserved and then pushed.
- **TheKernel, j102-kernel-1 (616e9907) and TheBootloader (6fbb513):** both merged clean.

## Bugs

1. **The merged kernel did not build** (found by the first `make iso64`). `ipc.rs:1167` and `:1193` failed with "expected `Bytes`, found `Vec<u8>`": two K251 paths that keyd-lock-1's branch did not have. Fixed in b8bde49e (above). The proof: the kernel builds, and keyring64-test passed on it.
2. **The merged kernel's host tests did not build** (found by `cargo test --lib` after the merge). Nine errors in `channel.rs`, where the stream code used `capacity`, `reserve_exact`, `extend_from_slice` and `drain` on Bytes. Fixed in 6e5d72df with `grow_to` and `remove_range`, wiping. The proof: 1187 kernel host tests pass, plus the new one.
3. **keyring64-test failed on j102-kernel-1's ring** (found by the first keyring64-test). The failure was "/var/keys/ring is 182 bytes, not 109 (a version 2 ring)". j102-kernel-1 made new rings version 3: version 2's 109 bytes, plus the master key's check (24 + 17 + 16) and the TPM epoch's 16 bytes, 182 in all (`RING3_LENGTH`). The script still asked for 109. This is j102-kernel-1's bug, which its own keyring64-test would show; it is not this step's. The script now asks for 182 and says why (TheKernel `keyring-test.sh`). The same fix belongs on j102-kernel-1 if it merges before this branch. The proof: keyring64-test passed after it (Testing note).
4. **A test's comment was wrong** (found in my own review, before any commit). It said a derived key "in range already" is HKDF's bytes unchanged. `from_hash_nonzero` gives (v mod (n - 1)) + 1, which is never v itself. The assertion was right; the comment now says so, and a check that the key is not the raw bytes was added.
5. **An RFC 6979 vector mistyped** (found by the first host test run). The SHA-256 "test" signature had two stray digits ("end byte index 130 is out of bounds"). It was corrected from the RFC. The proof: both suites now give exactly the RFC's bytes.

## The review round

The review of ed7e703d4 / 6dc35411 found no real bugs, and asked for three changes before the push, made in a new commit:
1. **The derived-key map is decided now, as FIPS 186-5 A.2.1** (above). The new `crypto::p256::Scalar::from_wide_nonzero` is checked against values worked out with Python's integers (`c % (n - 1) + 1`), not with this code: zero, all ones, n - 1, n - 2, a multiple of n - 1 plus 5, and the bytes 0 to 47 (`a_wide_value_maps_into_1_to_n_minus_1`). keyring's derive test checks one whole derivation the same way: HKDF-SHA256(DERIVE_SALT, 32 sevens, 05 "tls", 48) from Python's hmac, then the key; it also checks that HKDF's 16 extra bytes do not stay in the key's buffer.
2. **The public key comes from `crypto::ecdsa::public_p256`**, which wipes d, instead of `S::p256_mul(&G, d)`.
3. **Wiped copies:** `from_hash_nonzero`'s value, less and reduced (SAE's map, which wifi uses: wifi's 112 tests pass); keyd's Import builds the Secret straight from the message, with no `[u8; 32]` left on the stack, for every kind.

Mutants of the round (9, each alone, crypto's p256 tests and keyring's; scratchpad `ecdsa-mutants-2.py`): 383 steps, the bits read low first, the mask inverted, no + 1, mod n instead of n - 1, the fifth limb never subtracting, the derive using the old 32-byte map, the derive not mapping, and the derive leaving HKDF's top 16 bytes in the buffer. The last one survived at first; the buffer check was added, and then it was caught. All 9 are caught.

Boots after the round: keyring64-test passed ("[keycheck] 154 checks, all passed", the ring kept across a boot), and quickboot64-test passed. Host tests: keyring 75 (`--features audited`), crypto's lib 46, wifi 112.

Timing (3 s a row: at 6 s the runs were killed at the 3 GiB cap on a busy machine): the A.2.1 map, the bytes: 1,457,000 samples, |t| 1.8; the range check 1.4; d G by `public_p256` 0.8 and 1.3 (ours, our CPU's code and portable), and 2.4 for the audited row (still `p256_mul`, kept for comparison); the control 3095.6. All are under 4.5.

## Tests

- **Host tests, the keyring crate:** `cargo test --release --features audited` gives 75 passed (73 with ours alone). New:
  - `a_p256_key_signs_as_rfc_6979_says`: A.2.5's public key, and its SHA-256 signatures of "sample" and "test", byte for byte, by both suites.
  - `a_kept_p256_key_signs_every_wycheproof_message`: a key the ring made signs each of Wycheproof's ecdsa_secp256r1_sha256 messages (over 400: the empty one, the long ones, the hashes that are 0 or n mod n). Each signature checks by both suites' verifiers, and both suites give the same bytes.
  - `a_new_p256_key_is_drawn_again_until_it_is_in_range`:
    - zero, n and all ones are drawn again;
    - 1 and n - 1 are keys;
    - 7 refusals then a good key work, 8 refusals give RANDOM;
    - 64 keys from a real generator are all valid and all different.
  - `p256_keys_are_imported_kept_and_opened_only_in_range`:
    - imports of 0, n, all ones and a 64-byte secret are refused, and nothing is kept;
    - RFC 6979's key, 1 and n - 1 are kept, and no secret is on the disk;
    - after a new keyd: the same keys, RFC 6979's still signing its bytes;
    - 1's public key is G, and n - 1's is -G;
    - a kept file whose sealed bytes are zero is DAMAGED.
  - `p256_keys_derived_are_in_range_and_the_same_each_time`: the same for the same context; another for another context or kind; exactly HKDF's bytes mapped; 32 contexts each a key that signs; both suites the same.
  - `p256_keys_sign_only_as_p256_keys`: no signature block, sign_p256 for kind 5 alone, out-of-range or wrong-length secrets refused, 65 against 32 public bytes.
  - `names`: kind 5 known, kind 6 not.
- **Other host tests:** protocols (the version, 14), servicefile (the merged prefixes), the kernel's 1187 plus 1 (channel.rs), and `make idl-check`.
- **Hand mutants** (14, each alone, the crate's tests with `--features audited`; scratchpad `ecdsa-mutants.py`): every one was caught.

| Mutant | Caught by |
|---|---|
| the redraw loop never runs | a_new_p256_key_is_drawn_again_until_it_is_in_range |
| 9 draws, not 8 | the same |
| `draws > P256_DRAWS` | the same |
| the range check always true | the same, and p256_keys_are_imported_kept_and_opened_only_in_range |
| `fits` without the range | p256_keys_are_imported_kept_and_opened_only_in_range |
| a derived key not mapped | p256_keys_derived_are_in_range_and_the_same_each_time |
| sign_p256 for any kind | p256_keys_sign_only_as_p256_keys |
| sign_p256 hashing nothing | the RFC 6979, Wycheproof and kept-key tests |
| the public key tagged 0x02 | the RFC 6979, Wycheproof and derived-key tests |
| public_key without the P-256 branch | the RFC 6979, Wycheproof and redraw tests |
| import checking the length only | p256_keys_are_imported_kept_and_opened_only_in_range |
| open_kept without the range filter | the same |
| kind 5 unknown | names, and the import test |
| the block signer taking a P-256 key | p256_keys_sign_only_as_p256_keys |

- **Constant time** (K179's practice, dudect; 6 s a row, run 2026-12-26 on TheJat-WSL with other lanes' boots running; |t| under 4.5 is "no leak seen"):

| Row | Suite | Samples | max \|t\| |
|---|---|---|---|
| control: a comparison that stops early | - | 85,040,000 | 5019.8 (leaks, as it must) |
| P-256 private key range check, the key | ours | 96,672,000 | 1.7 |
| P-256 key from HKDF's bytes, the bytes | ours | 98,668,000 | 3.1 |
| P-256 public key d G, the private key | ours (AES-NI, PCLMULQDQ, SHA-NI, SHA512) | 35,000 | 0.9 |
| the same | ours (portable) | 35,000 | 1.1 |
| the same | audited | 32,000 | 1.5 |
| ECDSA P-256 sign, the private key (k180-1's row, again on this tree) | ours (CPU's) / portable / audited | 32,000 / 32,000 / 34,000 | 1.8 / 1.0 / 1.2 |

  At 20 s a row, as K180 ran, the fast rows keep about 300 million times (16 bytes each), more than the 3 GiB cap this machine's lanes run tests under: the run was killed with no row printed. 6 s fits.
- **Boots** (TheJat-WSL, 2026-12-26, one boot slot):
  - keyring64-test passed: "[keycheck] 154 checks, all passed" (the 23 P-256 checks among them; keyd said "made keycheck-p256, a sign-p256 key" and "imported keycheck-p256-rfc"), the ring kept across a boot (182 + 81 bytes), the hybrid-signed package taken by pkg and pkgtool. The first run failed on j102-kernel-1's ring size (Bugs, 3); the second passed after the script's fix.
  - quickboot64-test passed.

## Not done

- **Consumers.** No program uses a P-256 key from keyd yet. Each needs a decision and its own step:
  - **sshd's `ecdsa-sha2-nistp256` host key** (K185): the `ssh` crate's host-key algorithm, the client's check, keyring.host's rule extended to kind 5, and Fresh's records for it.
  - **SSH user keys** of that type in authorized_keys (logind-1 refuses the name today).
  - **A TLS server's key through keyd** (K37): `tls::ServerConfig::key` takes the scalar today, so it would take a signer instead; `tlsserve` and httpd would open a kept key.
  - **TLS client certificates**: tls-3 lists client certificates as later.
- **P-384 signing**: no signer exists (tls-3's Not done).
- **Importing a key file:** `keyring import sign-p256` takes 32 raw bytes (or 64 hex digits). Reading a PKCS #8 or SEC 1 file directly (`tls::keyfile::read`) would save a step.
- **NIST CAVP SigGen vectors:** CAVP's ECDSA SigGen cases use a random k, so their signatures cannot be compared byte for byte. RFC 6979's deterministic vectors take their place, with Wycheproof's messages signed and checked, and both suites compared. KeyPair vectors (d to Q) are not in the tree offline; 1 to G and n - 1 to -G are checked instead.
- **Booted mutants of keyd's two new arms:** keycheck's P-256 checks would fail on either (each arm's answer is checked), but no mutant was booted.
- **The kernel's K251 register path** keeps a message's bytes in a stack array and in the waiting receiver's `words` before they become Bytes. keyd-lock-1's wipe covers the heap only. That is outside this step, and is noted for the round-2 merge.

## Testing note

- `cd keyring && cargo test --release --features audited` (after `make crypto-c-host`); `cd protocols && cargo test --release`; `cd servicefile && cargo test --release`; `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`; `make idl-check`.
- `make keyring64-test`: `build/keyring64.log.first` shows "[keyd] made keycheck-p256, a sign-p256 key", "[keyd] imported keycheck-p256-rfc, a sign-p256 key" and "[keycheck] 154 checks, all passed".
- `make quickboot64-test`.
- `cd crypto && cargo run --release --features audited --example constant_time 6 ecdsa-keyd-1` (6 s a row: 20 s needs more than 3 GiB for the fast rows' times).
- Run on TheJat-WSL, 2026-12-26: keyring64-test passed (its first run failed on the ring's size: Bugs, 3), quickboot64-test passed; the host tests and the 14 mutants as above.
- Reviewed (the whole `git diff --cached` of both repositories, as a reviewer): every new secret path in constant time or masked (range check, map, d G, signing), the one data-dependent branch the redraw (about 1 in 2^32) and bounded at 8; temporaries wiped (the mapped scalar's bytes, the scalar); WRONG_KIND for every request a P-256 key does not take, including SignBlock and SignMemory; keyring.host unchanged (Ed25519 alone); kept files out of range DAMAGED; the client's `public()` refuses 65 bytes as LENGTH; the kernel merge's Bytes paths (grow, part, register queue, put back) leave no unwiped heap copy. Found: the test comment of Bugs, 4. No debug output.
- By hand, on TheTaaJ with the ring unlocked: `keyring make sign-p256 web`, then `keyring public web` prints 130 hex digits starting with 04; `keyring sign web x < f > g` says "not something this kind of key does".
