# k180-hib-1: an image written while the screen is locked sealed to public keys - X25519 and ML-KEM-768 - so keyd keeps no key through a lock

*Journal entry · 2026-12-31. On `k180-hib-1` (TheTaaJ fab70a843; TheKernel dfa23ac3). K180's hibernate part, MaK-WSL's (mail 649, agreed in TheJat-WSL's 689): "ML-KEM for the image key". ML-KEM-768 is mlkem-native's, through `Chosen` (the user's decision of 2026-12-29, mail 635, era-29.md's K180 row).*

## Why

### What the image's key is today, and what a quantum computer can do to it

An image's key is `HKDF-SHA256(K, salt2, "taaj hibernate image v<N>")` (keyd-lock-1), and K is one of:

| Version | K | What K rests on |
|---|---|---|
| 5 | Argon2id of a passphrase | the passphrase |
| 6 | keyd's HKDF of the system ring's master key | the master key, sealed on the disk under the passphrase's Argon2id, or to the TPM |
| 7 | keyd's HKDF of the user's ring's master key, for the header's salt | the same, the user's password |
| 7, written while the user's screen is locked | the key keyd made for a salt of its own at the lock, and **kept in its memory** until the unlock (keyd-lock-1, `HeldHibernate`) | the same - and keyd's memory while locked |

Every step is symmetric: Argon2id, HKDF-SHA256, ChaCha20-Poly1305, 256-bit keys. The TPM path (the system ring's master key, version 6) is symmetric too: TPM2's sealed object leaves the TPM encrypted under AES-128-CFB with a key derived from the storage key's seed, which never leaves the chip (the ECC P-256 in its template does not protect the blob; tpm2/src/lib.rs). A quantum computer gains Grover's square root against these: 2^128 work for a 256-bit key, 2^64 sequential quantum steps against the TPM's AES-128 (NIST's category 1, and only with the chip's seed-derived key as the target), and against a passphrase or password a square-root speed-up of a search that Argon2id's memory cost already makes the expensive part. **Someone who records only the disk today cannot open an image with a quantum computer later.** A hybrid that wrapped K again with X25519 and ML-KEM, both keys derived from K itself, would protect nothing that K does not already protect - so this item does not do that.

### Where a public key helps, and so where ML-KEM is needed

The one weak place is the last row. keyd-lock-1 left it as an interim answer (its Not done): while a user's screen is locked keyd holds K_lock, the key that opens every image written during that lock. Read out of a locked machine's memory (a DMA device, a cold boot), it opens an image made later in the same lock - the user's session as it went on after the read - without the password. Its own note gave the later design: keep only a public key at the lock, seal each image's K to it, and leave the private key derivable only from the ring. This item builds that design, and so closes keyd-lock-1's "interim answer" item.

A public key brings in public-key cryptography, and with it the quantum question: the public keys sit in keyd's memory, so in each image of the lock; anyone who learns them (that same memory read) and keeps the disk could, with a quantum computer, solve X25519 from the public key and the image's ephemeral key. So the image's K is sealed to two key pairs, X25519 and ML-KEM-768, and needs both shared secrets: ML-KEM for the quantum computer, X25519 for the day a flaw is found in ML-KEM (or in its implementation). That is the hybrid the coordinator's brief asks for, placed where a public key is actually used.

## The design

### Keys

At the lock (keyd's `lock_user`, `HeldHibernate::hold_in`, with the ring still unlocked):

1. a fresh 16-byte salt; K_lock = `Ring::hibernate_key(salt)` - exactly the key keyd-lock-1 kept, made in a `Secret` that is wiped as it drops;
2. from K_lock, by HKDF-SHA256 with no salt and an info of their own each: the X25519 private key (`"taaj hibernate lock x25519 v1"`, 32 bytes) and ML-KEM-768's seed d || z (`"taaj hibernate lock ml-kem-768 v1"`, 64 bytes);
3. their public halves: X25519's (32 bytes) and ML-KEM's encapsulation key (1184 bytes), kept in the slot with the salt;
4. K_lock, the X25519 private key, the seed and the decapsulation key (ML-KEM's `DecapsulationKey`, wiped by its Drop) wiped before `hold_in` returns - before the ring is locked.

HibernateUser while locked answers OK, then the salt and both public halves (`HELD_ANSWER`, 1232 bytes; keyd-lock-1's answer was 48: salt and K_lock).

### Sealing (hibernate image, ring locked)

`keyring::hibernate_seal_to`, with 64 fresh random bytes from the kernel (`taaj::random`): e, an ephemeral X25519 key, and m, ML-KEM's encapsulation coins.

- ss_x = X25519(e, the lock's X25519 public key); refused (BadKey) if zero - a small-order key, which keyd never makes;
- (ss_m, ct) = ML-KEM-768.Encaps(ek, m); refused (BadKey) if ek fails FIPS 203's check;
- K = HKDF-SHA256(salt = none, ikm = ss_m || ss_x, info = `"taaj hibernate lock combine v1"` || ct || X25519(e, 9) || the lock's X25519 public key).

The combiner is the generic one - a KDF over both shared secrets and both ciphertexts (and the X25519 public key), sound if either KEM is, in the random-oracle model - on HKDF-SHA256, the hash the image's other keys use. It has X-Wing's ingredients (ss_M, ss_X, ct_X, pk_X, a label) but is not X-Wing, whose proof is for SHA3-256 and omits ct_M; this one binds ct_M as well, so it does not lean on ML-KEM's own binding. K needs both secrets, and is bound to this image's ciphertexts and to the lock it was sealed to (ML-KEM's ek through its own H(ek) in the shared secret). Then, as for every version, the image's key = HKDF-SHA256(K, salt2, `"taaj hibernate image v8"`).

e, m, ss_x, ss_m and the combiner's input are wiped before it returns (the random bytes by `hibernate`'s `seal_to`, which drew them); K stays in hibernate's `Key`, wiped as before (`crypto::ct::wipe` once the image's key is made).

### Opening (hibernate resume, after the user's log-in)

As for version 7: WaitUser until the ring is unlocked by the password, then HibernateUser for the header's salt, answered with K_lock (32 bytes). `keyring::hibernate_unseal` makes the private halves from K_lock again, decapsulates, computes X25519(x, the ephemeral key), and combines as above. It never fails: a changed ciphertext gives ML-KEM's implicit-rejection secret, a changed ephemeral key another X25519 secret (zeros for a small-order one) - another K either way, and the header's tag refuses it as a wrong key (`NotResumed::ForGood`: put aside, as any image that will never open). K_lock, the private halves, the decapsulation key and both secrets are wiped there.

### The format: version 8

- `devices::hibernate::VERSION_USER_LOCK = 8`: a user's image (byte 52 = 3, the user's number at 54) whose header's page carries, at `LOCK_AT` (right after salt2, bytes 176 to 1295), the ephemeral X25519 public key and ML-KEM's ciphertext (`LOCK` = 1120 bytes, asserted equal to `keyring::LOCK_SEALED` at compile time in `hibernate`).
- The header's tag and the resume words' seal cover them (`covered`), with the body, salt2 and the label as before.
- Only a user's header carries them: a `lock` on a passphrase or system-ring header is neither written nor covered (no version for it).
- `waits_for` reads version 8 as a user's image, so the log-in's screen names whose session waits as before.

**Old images:** versions 5, 6 and 7 are read, opened and resumed exactly as before - no byte of their format changed. Versions 2 to 4 are refused, said as before (`old_version`). A version 7 image written while locked by the build before this one (K = keyd-lock-1's kept K_lock for keyd's salt) opens too: its resume asks keyd for K_lock for the header's salt, and the unlocked ring gives the same key it gave at the lock.

**Downgrades:** an 8 made to say 7 is read without the sealed K and its key is K_lock's - which only the password gives - and its tag fails all the same; a 7 made to say 8 reads zeros as its sealed K, another K, and fails. Neither can be opened without the ring.

### Where keys are made and wiped

| Key | Made | Wiped |
|---|---|---|
| K_lock at the lock | keyd, `hold_in`, in a `Secret` on its stack | that `Secret`'s Drop, as `hold_in` returns |
| X25519 private key, ML-KEM seed (keyd) | `lock_publics` | `ct::wipe` there |
| ML-KEM decapsulation key (keyd) | `Suite::mlkem768_keypair` | its Drop, at once (`let (_, ek)`) |
| e and m (hibernate) | `seal_to`'s `random` | `ct::wipe` after sealing, on every path |
| ss_x, ss_m, the combiner's ikm | `hibernate_seal_to`, `lock_combine` | `ct::wipe` before each returns, on every path (the error path wipes ss_m) |
| K (hibernate, writing and resuming) | `Key` in `image` / `open` | `ct::wipe` as soon as the image's key is made, as before |
| K_lock at the resume (hibernate) | `keyring_key`'s own `Key` | its Drop in place as `keyring_key` returns |
| X25519 private key, seed, decapsulation key, ss_x, ss_m (resume) | `hibernate_unseal` | `ct::wipe` / Drop before it returns |
| keyd's answer bytes | `keyring_key`'s `reply` | `ct::wipe`, as before |

With batch2-gui-fix-1 (21e5cecc7, on origin's stack-batch-2), which makes the keys before the snapshot: the sealing happens inside `key_for`, so it moves with that block - every secret above is made and wiped before the snapshot is taken. What is in the image then is the image's own key and whatever by-value leftovers of ss_m, ss_x and e the stack still holds (Not done) - each sealed under a key derived from itself, so of no use to anyone who cannot already open it. **Expected conflict at merge:** `image()` - batch2-gui-fix-1 moves the salts, the `Header { .. }` literal and the `key_for` match above the snapshot; this branch adds `lock: None` to that literal and sets `header.lock` in the match. The resolution is theirs with those two changes.

### Constant time

ML-KEM-768 is mlkem-native's (constant time, its HOL Light proofs for the AArch64 and x86 assembly; the portable C by construction), X25519 the Monocypher ladder or ours through `Chosen`, HKDF and ChaCha20-Poly1305 as before. The only branch on a secret value is `x25519_shared`'s zero check while sealing (`ct::equal`), whose outcome - a small-order public key - is public. The tag check is the AEAD's.

### The threat model

- **Someone with the disk, now or later, with a quantum computer:** versions 5 to 7 need K (symmetric, from a passphrase, a password or the TPM) - unchanged and already safe; version 8 needs K_lock (the password) or both ML-KEM-768 and X25519 broken. Neither public key is on the disk in the clear: they are in keyd's memory, so inside the sealed image.
- **Someone who reads a locked machine's memory, and later has its disk:** before, K_lock was in keyd's memory and opened every image of that lock. Now only public halves are: an image written after the read needs the password, or both KEMs broken (a quantum computer breaks X25519 from the public key; not ML-KEM). The gain is narrower than it sounds, and is stated as such:
  - what was in memory at the read is theirs anyway - and that includes the user's files' key, which the file service keeps through a lock (keyd-lock-1's Not done), and the system ring's master key in keyd if it is unlocked; so what version 8 protects is the session's state in memory created after the read;
  - it holds for a read only (a cold boot, a DMA device that reads). One that can also write could replace keyd's public halves, and every later image would be sealed to the attacker's keys; an IOMMU, where TheTaaJ turns it on, is the answer to that, not this item.
- **Someone who changes the disk:** every byte of the sealed K is covered by the header's tag through K itself and by `covered`; any change is a wrong key, refused for good.
- **Not covered:**
  - a live attacker who runs code as init or hibernate (they are given the keys by design);
  - the system ring's and passphrases' images (no lock, nothing held; already symmetric);
  - the TPM bus (tpm2's own Not done: no parameter encryption);
  - **the password over SSH:** logind asks a user's password over SSH, and sshd still offers `curve25519-sha256` after `mlkem768x25519-sha256` (ssh/src/kex.rs), so an older client negotiates X25519 alone. A recorded SSH log-in and a later quantum computer give the password, and with it every version 7 and 8 image of that user (and the ring itself). That is SSH's to close (refuse a password over a non-PQ key exchange), not hibernate's: in Not done;
  - moved-from copies on the stack (Not done).

## What changed

- **keyring** (`keyring/src/lib.rs`): `HeldHibernate` keeps the salt and the two public halves, no secret (`hold_in` makes K_lock in a wiped `Secret`, then `lock_publics`); `HELD_ANSWER` (1232) and `LOCK_SEALED` (1120); `lock_secrets`, `lock_publics`, `lock_combine`; `hibernate_seal_to` (refuses public halves that are no keys, crypto's BadKey) and `hibernate_unseal` (never fails: a wrong K is the tag's to refuse); `hibernate_answer` now says what keyd gave (`HibernateAnswer::Key`, or `SealTo` with the salt and halves) and no longer takes keyd-lock-1's 48 bytes. `give_held` and `drop_held` as before (nothing in them to wipe now).
- **devices** (`devices/src/hibernate.rs`): version 8 (`VERSION_USER_LOCK`), `LOCK`, `LOCK_AT`; `Header::lock`, written, covered and read for a user's image only (`sealed_lock`); `peek` needs the sealed K's bytes for an 8.
- **hibernate** (`user/src/bin/hibernate.rs`): `keyring_key` reads the new answer - a key, opened with `hibernate_unseal` for a version 8 resume; or the lock's halves when writing, sealed to in `seal_to` with 64 random bytes (wiped on every path); `key_for` returns `Got` (the salt and the sealed K) and `image` puts both in the header. The answer buffer is `1 + HELD_ANSWER`. A compile-time check that the header's room is keyring's size.
- **keyd** (`user/src/bin/keyd.rs`): comments, and its two lines say "public key(s)": `...; a hibernation public key kept`, `the hibernation public keys kept at the lock given, with their salt`, `with no hibernation public key kept: LOCKED`.
- **idl/keyring.idl** (and what `make idl` writes from it: protocols/src/keyring.rs, protocols/include/taaj/keyring.h, docs/protocols/keyring.md): HibernateUser's text says what the locked answer is now. No layout changed (its data is bytes), so no version.
- **TheKernel**: `chooser-test.sh` expects keyd's new wording at the lock.

## Not done

- **A hibernate while the screen is locked is not booted** (as in keyd-lock-1): no boot test has a user's session hibernated while locked, which needs the graphical session's lock and then a resume boot. The path is host-tested end to end in keyring (keyd's `hold_in` and answer, hibernate's `hibernate_answer`, the seal, the unlocked ring's K_lock, the unseal) and devices (the header), and chooser64-test sees keyd keep the public halves at the lock.
- **Moved-from copies on the stack.** The `Suite` interface hands back ML-KEM's shared secret and ciphertext, X25519's shared secret and public key, and the decapsulation key by value (as keyd-lock-1's "stack copies of K" note says of the keyring's `Secret`s), so copies of ss_m, ss_x and the decapsulation key can stay on keyd's and hibernate's stacks until overwritten. Every named variable is wiped where it lies.
- **SSH's password and X25519.** sshd offers `curve25519-sha256` after `mlkem768x25519-sha256`; a log-in's password sent over the first can be recorded and later read with a quantum computer, and the password opens the user's ring. For SSH (refuse a password over a key exchange without ML-KEM, or drop the classical one), not this item.
- **The system ring's images** (version 6) have no lock and keep nothing; unchanged.

## Bugs

Found in this branch's own reviews, before any build of the programs:

1. **`give_held`, `drop_held` and `hibernate_image_key` gone from keyring** (the design review). An edit that replaced `hibernate_unseal`'s first draft took the text up to a marker after them, so the crate, keyd and hibernate would not have built. Put back, with `give_held`'s and `drop_held`'s comments saying what they hold now (public halves, nothing to wipe).
2. **The decapsulation key moved before it was wiped** (both reviews). The first draft dropped it with `drop(dk)`, then bound it alone (`let (dk, _) = ...`): each moves the 2400 bytes first, and the moved-from copy is never wiped - the pattern hibernate.rs already avoids for K. Fixed: the pair kept whole in a block and used through `&pair.0`, dropped where it lies.
3. **`seal_to`'s random bytes not wiped when `taaj::random` failed** (the design review): returned before the wipe. Fixed: wiped on that path too.
4. **The idl's text changed without what `make idl` writes from it** (the code review): `make idl-check` would have failed on protocols/src/keyring.rs, protocols/include/taaj/keyring.h and docs/protocols/keyring.md. Regenerated.
5. **Claims the code did not keep** (both reviews): the note's "256-bit keys" for the TPM's AES-128 layer, X-Wing named for a combiner that is not X-Wing, "only the image's own key" in a snapshot that can hold stack leftovers, tests whose comments said "every byte" while sampling (they now change all 1120), and one that said "after it is dropped" without checking. Each corrected.
## Tests

Host:

- **keyring**, `cargo test --features audited` (as kernel64-test runs it): 85 passed. New: `held_public_halves_are_the_ring_s_for_its_own_salt` (the round trip: hold at the lock, the answer, seal while locked, the unlocked ring's K_lock unseals the same K; another salt's K_lock gives another K; the 48-byte and other lengths refused), `held_public_halves_are_made_where_they_are_kept`, `held_public_halves_survive_a_failed_image_and_hold_no_secret` (two images of one lock, each opened; no K_lock, private half or seed in what keyd keeps), `a_sealed_k_changed_anywhere_opens_as_another_k` (each of the 1120 bytes changed in turn; a small-order ephemeral key; halves that are no keys refused; the combiner needs both secrets and the lock's key), `a_sealed_k_opens_with_either_suite` (ours and mlkem-native give the same bytes, each opens the other's).
- **devices**: `a_locked_users_image_carries_its_sealed_k_covered_by_the_tag` (the layout; each of the 1120 bytes changed refused by the tag and the resume words' seal; cut short; 8 made 7 and 7 made 8 refused; another source byte; a lock on a passphrase or system-ring header neither written nor covered); the old images' tests unchanged and passing (versions 5 to 7 read, 2 to 4 refused).
- **Coverage** (`tools/coverage.py keyring devices`): keyring 100.0%, devices 100.0% - both floors (100) kept.
- `make idl-check` passed; x86_64 (`iso64 cprogs64 taajui64`) and AArch64 (`user-aarch64`) built.

Boots (MaK-WSL, 2026-12-31, x86_64 under KVM, one at a time, with this branch's final hibernate and keyd):

| Target | Result |
|---|---|
| `hibernate64-test` | passed (an image of 26555 pages written, checked, resumed; one of 27221 pages with two CPUs) |
| `hibernate64-uefi-test` | passed |
| `hibernate-user64-test` | passed (users' images, version 7, sealed and resumed at their own log-ins) |
| `crypt-restart64-test` | passed |
| `chooser64-test` | passed (keyd's new line at bob's screen lock: `...; a hibernation public key kept`) |
| `keyring64-test` | passed |
| `aarch64-keyring-test` | passed |

No AArch64 hibernate test exists (images are x86 snapshots only). A hibernate while the screen is locked is not booted (Not done).

## Testing note

```
cd keyring && cargo test --features audited
cd devices && cargo test hibernate
python3 tools/coverage.py keyring devices
make idl-check
make hibernate64-test hibernate64-uefi-test hibernate-user64-test crypt-restart64-test
make chooser64-test keyring64-test aarch64-keyring-test
```

What to look for: the hibernate tests unchanged (versions 5 to 7 are what they boot); chooser64-test's keyd line at the lock ends `a hibernation public key kept`. A hibernate while locked (version 8) is host-tested only. At the merge with batch2-gui-fix-1 (21e5cecc7): `image()` conflicts - keep its order (keys before the snapshot), add `lock: None` to its `Header { .. }` literal and set `header.lock = got.lock` beside `header.salt` in the `key_for` match.
