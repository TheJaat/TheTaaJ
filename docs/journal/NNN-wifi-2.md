# WPA3's SAE: commit and confirm on P-256 (wifi-2)

*Journal entry #NNN · wifi-2, written on TheJat-WSL, 2026-12-09, the next step of K218's network half. Stacked on wifi-1 (frames, WPA2's keys and handshake, CCMP). The driver half is MaK-WSL's.*

## Why

wifi-1 left WPA3 half done: the 4-way handshake could run with SAE's AKM, but only if someone handed it SAE's PMK. WPA3-Personal makes that PMK with SAE, Simultaneous Authentication of Equals (802.11-2020 12.4): a commit and a confirm each way, over an elliptic curve.

WPA2's PSK is a fixed function of the passphrase, so a recorded 4-way handshake lets anyone test guesses offline, as fast as they can compute PBKDF2. With SAE, each guess needs a fresh exchange with the access point, which can count and refuse them. It is the reason to have WPA3, and every WPA3 network requires it.

## What it is

- **`crypto::p256`**: NIST P-256, everything SAE's group 19 needs.
  - **The field and the scalars** (mod p and mod n): Montgomery multiplication on four 64-bit limbs. Each addition, subtraction and multiplication ends with a subtraction chosen by a mask, never a branch.
    - Inversion, square roots and the square test are powers with fixed exponents, every multiplication done and kept or not by mask.
    - Byte strings of any length are reduced (SAE reduces 48 bytes mod p).
  - **Points** are projective, added with Renes, Costello and Batina's complete formula for a = −3 (2016, algorithm 4). It is one formula for every pair of points, doubling and the identity included, so nothing branches on what the points are.
  - **Multiplication** by a scalar is a Montgomery ladder over all 256 bits, its swaps by mask.
  - **Reading a point** checks both coordinates are below p and that the point is on the curve. P-256's order is prime, so that is enough.
  - **RFC 9380's simplified SWU map** (`map_to_curve`, Z = −10) is the map hash-to-element uses, with the sign of y taken from u's.
  - **For hunting and pecking**: reading a value with a mask that says whether it was below p, the test of whether some point has a given x, and the point with a given x and y's parity. All three are constant time.
  - `Suite::p256_mul`: a point times a scalar, in both suites. `Audited`'s is BearSSL's `ec_p256_m31`, copied unchanged from the same checked tarball as the rest of `ports/bearssl` (with `codec/ccopy.c`, the one more file it needs).
- **`wifi::sae`**: the station's side of SAE.
  - **`Pt`**, hash-to-element's password token (12.4.4.2.3):
    - an HKDF over the SSID and the password (and the password identifier, if there is one);
    - two 48-byte values, each mapped to the curve, then added.
    - It is derived once per network. `Pt::pwe` gives the PWE for a pair of addresses: PT times (H(0, max ‖ min) mod (r − 1)) + 1.
  - **`hunting_and_pecking`** (12.4.4.2.2), for access points without H2E:
    - always 40 rounds, each an HMAC over the password and a counter, then the KDF;
    - the first good x chosen by mask, never by a branch that stops early;
    - y's parity from the seed's low bit.
  - **`Sae`**, the state machine of 12.4.8.6: Nothing, Committed, Confirmed, Accepted, Failed.
    - **`commit`** draws rand and mask, each with 1 < value < r, from a random source the caller gives. It sends their sum as the scalar, and the inverse of mask × PWE as the element.
      - The status says H2E (126) or not (0).
      - Any password identifier goes in its element; an anti-clogging token goes in its container element (H2E) or after the group (otherwise).
    - **A peer commit** is checked:
      - group 19;
      - the status matching our PWE method;
      - 1 < scalar < r;
      - the element on the curve (so not the identity);
      - not a reflection: if the scalar or the element is ours, the commit is dropped.
      - K = rand × (scalar × PWE + element) must not be the identity.
      - Then keyseed = HKDF-Extract(0, K's x), KCK ‖ PMK = KDF(keyseed, "SAE KCK and PMK", the scalars' sum mod r), and the PMKID is the sum's first 16 bytes.
    - **The confirm** is HMAC-SHA-256 under the KCK of the send-confirm counter, then the sender's scalar and element, then the receiver's. The peer's is checked in constant time.
    - **Counting** (dot11RSNASAESync = 5):
      - each retransmission on `timeout`, each peer commit sent again (answered with our confirm again, its counter up), and each confirm that fails counts;
      - the sixth gives up (`Error::Failed`);
      - so does a send-confirm counter reaching its end, more than 5 anti-clogging requests, or a refusal status (unsupported group, unknown identifier: `Error::Refused`).
    - **Accepted** gives the PMK and PMKID, which go to the 4-way handshake with `Akm::Sae`.
  - A random source that keeps giving values out of range is refused after 32 of them (`Failed`), not looped on.
- **`wifi`'s tests' access point** (`test_ap.rs`): moved out of `handshake`'s tests so that `sae`'s tests can run the 4-way handshake after SAE.
- **Hooks.**
  - `crypto/tools/branches.py` now checks p256's `EcPoint::multiply`, `EcPoint::add`, `EcPoint::from_x`, `Fp::pow`, `Fp::from_bytes_masked`, `Scalar::add` and `map_to_curve`. Their counts are recorded in `branches.txt` after reading them.
  - `crypto/tests/differential.rs` compares the two suites' P-256.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Whose P-256 | Ours, in `crypto`, with BearSSL's beside it in `Audited` and a differential test between them, as for X25519, Ed25519 and AES-GCM | BearSSL's alone: its public EC interface (`br_ec_impl`: `mul`, `mulgen`, `muladd`) has no field or scalar arithmetic, and SAE needs both - the SWU map works in the field (inverse, square root, square test) and the commit adds scalars mod r. Reaching into BearSSL's internal `br_i31_*` functions would tie the crate to interfaces BearSSL does not publish |
| Point formulas | Complete addition (RCB 2016) for everything, doubling too | Jacobian with separate doubling: faster, but the identity and P = Q are special cases, each a branch to make constant time |
| Scalar multiplication | Montgomery ladder, 256 steps | A window with a table: faster, but needs a constant-time table lookup; SAE does four multiplications per exchange, and the ladder is simpler to check |
| PWE method | H2E by default; hunting and pecking too | H2E only: hunting and pecking is the only way the standard's commit/KCK/PMK example is made (Annex J.10), and the only way to join access points made before H2E |
| Hunting and pecking's loop | 40 rounds always, selection by mask | Stopping at the first good x: the number of rounds would depend on the password, a timing leak that has been attacked (Dragonblood, Vanhoef and Ronen, 2019) |
| A reflected commit | Dropped if the scalar or the element is ours | Only if both are: a real peer's random scalar or element equals ours with negligible chance, so either one equal means the commit is not the peer's own |
| Confirms that fail | Counted with retransmissions, toward dot11RSNASAESync | Dropped without counting: a peer, or anyone, could then make the station check confirms forever |
| Randomness | The caller's source, called for rand and mask | A source in the crate: as for the SNonce (wifi-1, bug 4) |

## How it was written

From the bottom up: `crypto::p256` against RFC 9380's map vectors and OpenSSL's k × G, then the differential test against BearSSL, then `wifi::sae` against Annex J.10. The whole-exchange test uses an access point written in the test from 12.4.5 and 12.4.6 with `crypto::p256` directly, not from `Sae`'s code.

## Bugs

### 1. The square test's exponent had one wrong limb

- **Evidence.** The first run of `p256`'s tests: `field_arithmetic` failed (`square.is_square_mask() != 0`), and `rfc_9380s_map_to_curve` failed on its first vector.
- **Cause.** (p − 1)/2, written out by hand as four limbs, had 0x7fffffffffffffff for its lowest limb instead of 0xffffffffffffffff.
- **Fix.** All three exponents (p − 2, (p + 1)/4, (p − 1)/2) were recomputed with Python and compared. Only that one was wrong.
- **Proof.** Both tests pass, and the map gives RFC 9380's points.

### 2. BearSSL gives the identity as success with zeros

- **Evidence.** The first run of the differential test: every random round agreed, but scalar 0 gave `Err(BadKey)` from ours and `Ok([0; 64])` from BearSSL.
- **Cause.** BearSSL's `mul` encodes the point at infinity as zeros and returns success. Ours has no affine form for it, and refuses.
- **Fix.** `Audited::p256_mul` treats an all-zero result as the identity and refuses it. (0, 0) is not on P-256, since b ≠ 0, so it can be nothing else. Both suites now refuse the same things.
- **Proof.** The differential test's edge cases: scalars 0, 1, n − 1, n and 2^256 − 1 agree.

### 3. A broken random source would have hung the commit

- **Evidence.** Self-review: `draw` looped until the source gave a value with 1 < value < r.
- **Cause.** A source that only ever gives zeros (broken, or not seeded) would loop forever in the station's process.
- **Fix.** At most 32 draws (a good source fails about once in 2^32 draws), then `Error::Failed`. The commit's own retry loop is bounded the same way.
- **Proof.** The test `identifiers_and_the_random_source`: a source of zeros gives `Failed`, and values 0, 1 and r are skipped.

## How I checked it

- **`cargo test` in `wifi/`: 29 tests** (20 before). The new ones:
  - **Annex J.10, hunting and pecking**, as hostapd's own tests carry it (`src/common/common_module_tests.c`):
    - with its rand and mask, our commit is its 98 bytes;
    - with its peer commit, KCK, PMK and PMKID are its values.
    - The vectors in the test were compared byte for byte with hostapd's arrays by a script.
  - **Annex J.10, hash-to-element**: the PT from "byteme", "mekmitasdigoat" and "psk4internet", and the PWE for its two addresses, as hostapd's `pwe_19_x` and `pwe_19_y`. The addresses' order does not matter.
  - **A whole exchange**, then the 4-way handshake:
    - our commit is refused for an anti-clogging token, and sent again with it;
    - the access point's commit comes back, then our confirm and its confirm (each checked on the other side);
    - the PMKs and PMKID agree;
    - then the 4-way handshake with AKM 8 installs the same TK on both sides.
  - **A wrong password**: the access point's confirm fails five times, and the sixth gives up.
  - **Bad commits**:
    - scalars 0, 1, r and 2^256 − 1;
    - an element off the curve, one with a coordinate of p or above, all zeros;
    - another group, the wrong status, every truncation, not SAE, a confirm first.
    - None of these changes the state: the good commit still works after them.
  - **Reflection**: our commit sent back, our scalar with another element, our element with another scalar.
  - **Counting**:
    - timeouts in Committed and Confirmed;
    - a peer commit sent again, answered with send-confirm 2, then 3;
    - a different commit in Confirmed, dropped;
    - the sixth time gives up.
  - **Refusals**: unsupported group, unknown identifier, other statuses. Malformed, empty, truncated and too many tokens. The non-H2E token placed after the group.
  - **Identifiers** (in their element; empty or over 253 bytes refused) and the random source (values out of range skipped, a broken source refused).
- **`cargo test --release --features c,audited` in `crypto/`**: all pass. The new tests:
  - `p256`'s 6:
    - the Montgomery constants rebuilt by doubling;
    - field arithmetic, and 48-byte reduction against Python;
    - k × G for five k against Python's `cryptography` (OpenSSL) and NIST's 2G, with n − 1, n and 0;
    - points off the curve;
    - scalar arithmetic, checked against point arithmetic;
    - RFC 9380 J.1.1's three u → Q0, Q1 and P = Q0 + Q1.
  - The differential P-256 test against BearSSL: random k × G, then s × (k × G), then a point with one bit changed (both refuse), and the edge scalars.
- **`make crypto-ct-test`**: passes. Every new function was read in the assembly on both CPUs:
  - `EcPoint::multiply` and `Fp::pow`: one branch each, the loop counter (`addq $-1` and `jb` back);
  - `EcPoint::add`, `EcPoint::from_x`, `Fp::from_bytes_masked`, `Scalar::add` and `map_to_curve`: none.
- **`python3 tools/coverage.py wifi`**: 98.0% of lines, 99.3% of functions (floor 97).
- `tools/lanes-check.py`: every open item in one lane.
- boot64-test and aarch64-test (touched-parts: always): libc and user programs link the audited suite, so BearSSL's P-256 is now in programs that boot. See the testing note.

## Not done

- **MaK-WSL's driver half**, and the station's join sequence (scan, authenticate with SAE, associate, 4-way handshake) that ties `sae` and `handshake` to it.
- **The access point's side of SAE**: anti-clogging tokens given, commits counted per peer. Only the tests' small one exists.
- **Other groups** (20, P-384; 21, P-521; the finite-field ones): group 19 only, which every WPA3 device must support.
- **Rejected groups** in H2E commits: with one group there is nothing to reject; a second group would need them.
- **SAE-PK** (public-key passwords), **PMK caching** by PMKID, **BIP** (management frame protection, which WPA3 requires: the IGTK is read, not used).
- **Hunting and pecking's blinding** of the square test (hostapd's extra mask on the quadratic residue test): ours is Euler's criterion as a fixed power, constant time by itself.

## What I learned

- `crypto/tools/branches.py` finds a function by a piece of its mangled name and takes the first symbol that matches. A new `Point::multiply` would have been counted as ed25519's (`Point8multiply`), and the check would have measured the wrong function without a word. The p256 types are `Fp` and `EcPoint` so that each piece names one function.
- A v0-mangled name piece counts the name's characters: `map_to_curve` is `12map_to_curve`. A wrong count makes the function look inlined, and it goes unchecked.

## Testing note

- `cd wifi && cargo test` (also in `make kernel64-test`); `python3 tools/coverage.py wifi`.
- `cd crypto && cargo test --release --features c,audited`; `make crypto-ct-test`.
- boot64-test and aarch64-test were run under `/tmp/taaj-test64.lock`; results are in the commit message.
- `tools/ready-check.py` will find this branch's unnumbered entries (lanes-1's, spawn-1's, wifi-1's and this one) until the earlier ones are merged and numbered.
