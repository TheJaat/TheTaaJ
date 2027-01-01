# bt-bond-1-format (M7, K219): the bond table's form on disk

*Journal entry · TheJat-WSL, 2026-12-23. On bt-le-1 (4f3ce2132). TheTaaJ: bluetooth (bonds.rs, its tests, lib.rs), fuzz (bt_bonds), tools/fuzz.sh. No kernel change. K219's step toward M7's test, "Pair a Bluetooth keyboard": a keyboard paired once stays paired across boots. btd's side, sealing the table with the keyring and reading it back at start, comes on its own branch.*

## Why

`le::Central` keeps its bonds (the LTK, and the identity key and address a device gave) only for the run. After a reboot, every keyboard would have to be paired again. Worse, a device that still has its half of the bond would be refused by a host that has lost its half.

btd will keep the table in a file, sealed by the keyring (AEAD). The seal says the bytes are the ones this host wrote. Even so, the format is read as strictly as anything from outside: a leaked sealing key, a file from an older build, or a bug in the writer must give no table at all, never a wrong one. A bond taken wrongly is a device that can type into this host.

## What changed

**bluetooth/src/bonds.rs** (no_std, no alloc):

- **`encode(bonds: &[le::Stored], out: &mut [u8]) -> Option<usize>`**: the table's bytes, and their length.
  - Only bonds (`bonding`) are written. `le::Central` never keeps another kind, so a `debug_assert` says so, and a release build skips them.
  - None, with nothing written, in four cases:
    - more than `le::BONDS` (8) bonds;
    - `out` too short;
    - two bonds for one device;
    - a bond `decode` would refuse (`authenticated` not what its method gives, a private identity address, Passkey Entry both shown and typed by both).
  - So whatever `encode` writes, `decode` takes.
- **`decode(bytes: &[u8], out: &mut [Option<Stored>; le::BONDS]) -> Option<usize>`**: the count.
  - Taken only as `encode` writes it: the magic and version `TBB\x01`; a count of at most 8; exactly `8 + count * 56` bytes; zero padding in the header and in every entry; peer and identity types 0 or 1; no unknown flag bits; the bonding flag set; `authenticated` the same as `Method::authenticated` gives (as smp.rs sets it).
  - The method byte must be 0 to 2, and its Passkey bits only on Passkey Entry, never both.
  - Where a flag says "no IRK" or "no identity", all its bytes must be zero.
  - An identity address must be public or random static (top bits 11), smp.rs's rule for Identity Address Information.
  - Two entries for one device are refused. One device means: the same address, one's identity as the other's address, the same identity, or an address that resolves by one's IRK. These are `Stored::matches` both ways, `le::Central::keep`'s test.
  - Anything else gives None, with `out` all None: never a partial table.
- **The layout**, written in the module doc:

  ```text
  header, 8 bytes:
    0..4    magic and version: "TBB" 0x01
    4       count of entries, 0..=le::BONDS
    5..8    zero
  entry, 56 bytes, `count` of them:
    0..6    the peer's address as connected to
    6       its type: 0 public, 1 random
    7       flags: bit 0 authenticated, bit 1 bonding (always set),
            bit 2 has IRK, bit 3 has identity address; others zero
    8       method: 0 Just Works, 1 Numeric Comparison, 2 Passkey Entry
    9       Passkey Entry's: bit 0 initiator shows, bit 1 typed by both
            (not both); zero for the other methods
    10..26  the LTK
    26..42  the peer's IRK; zero if none
    42..48  the peer's identity address; zero if none
    48      its type (random: random static); zero if none
    49..56  zero
  ```

  `ENCODED_MAX` = 456, a full table. `HEADER` = 8 and `ENTRY` = 56 are public too.
- **Keys**:
  - `encode` builds each entry in a buffer of its own, then wipes it with volatile writes (smp.rs's `wipe`, copied: smp's stays private).
  - `decode` wipes its temporaries' LTK and IRK, and before emptying `out` (at its start, and on any failure) it wipes the keys of every bond already there.

**fuzz/src/bin/bt_bonds.rs**: arbitrary bytes decoded.

- Nothing may panic.
- A refused table leaves `out` all None.
- A taken table holds exactly its count, and encodes back to the very same bytes.

tools/fuzz.sh seeds it with three tables, next to bt_le's case: none; one Just Works bond; and three bonds (Numeric Comparison with an IRK and a random static identity, Passkey Entry with a public identity, Passkey typed by both). A debug build of the target, not pushed, printed each seed decoded with its count (0, 1, 3).

## Bugs

No bug was found in bonds.rs by its tests, its mutants or the fuzzer. Two tests were too weak; the first mutant run found both:

1. **The "count of 9" test passed for the wrong reason.**
   - Evidence: the mutant that lets a count of 9 through (`count > BONDS + 1`) survived, although a ninth entry would index past `out`.
   - Cause: the test's ninth entry was a copy of the first, so the blob was refused as a duplicate before the ninth entry was ever stored.
   - Fix: the ninth entry is now a good entry for a ninth device.
   - Proof: the mutant now fails `what_decode_refuses` (a panic, index out of bounds).
2. **No test had two bonds with the same identity address and different connection addresses.**
   - Evidence: the mutant that drops the identity half of the duplicate test (`x.matches(&y.peer)` only) survived.
   - Fix: the case `same_identity` was added to `one_device_twice_is_refused`.
   - Proof: the mutant now fails it.

**How the tests were checked:** 23 mutants of bonds.rs, each run against `cargo test --release --lib -- bonds::`. 22 fail a test, after the two test fixes above.

The one that passes is equivalent: it lets Passkey bits 3 (both) through the method's match, but `valid` refuses them too. Taking out both checks together fails `what_decode_refuses`.

The mutants:
- **Header and length:** the version not checked; header padding not checked; trailing bytes taken; a count of 9 taken.
- **Entry fields:** unknown flags; a non-bond; entry padding not checked; Passkey bits on Just Works; IRK bytes without the flag; identity bytes without the flag; a private identity address; `authenticated` not checked against the method; an address type past 1.
- **Duplicates:** duplicates taken; checked one way only; the identity half dropped.
- **On failure:** a partial table left.
- **Encode:** writes duplicates; writes invalid bonds; writes non-bonds; leaves out the identity type; leaves out `typed_by_both`.

## Tests

**bluetooth/src/bonds_tests.rs, 8 tests.** A release build runs 7 of them, and a debug build runs 7.

- **Round trips:** 0, 1 and 8 bonds, and every method with each flag combination (IRK; identity none, public, random static).
- **The documented layout,** byte for byte.
- **Every truncation and every single-bit change** of a full table: each truncation is refused. Each changed blob is either refused, with `out` all None, or taken and encodes back to exactly those bytes.
- **What `decode` refuses:** a wrong magic, an unknown version, a count of 9, a count short of the length, a byte past the end, nonzero padding (header, first and last entry), key or identity bytes where the flags say none, a peer type of 2, an unknown flag, a non-bond, authenticated Just Works, a method of 3, Passkey bits on Just Works, Passkey both ways, unauthenticated Passkey, private identity addresses (resolvable and non-resolvable), an identity type of 2.
- **One device twice,** five ways (the same address; identity as address; address as identity; the same identity; an address resolving by the IRK), both orders, refused by both `encode` and `decode`.
- **Encode refuses** nine bonds, a short buffer (writing nothing), a private identity, and authenticated Just Works.
- **A bond for one link:** skipped in release builds, a `debug_assert` in debug builds (one test each).

Results:
- `cd bluetooth && cargo test --release`: 103 passed (the crate's 96 and the 7 new release tests). `cargo test bonds::` (debug): 7 passed.
- `tools/fuzz.sh run 300 bt_bonds`: 300 s, no crash.

## Testing note

Host-only: nothing on the machine reads or writes the bond file yet (btd's keyring side is the next step).

Automated: `cd bluetooth && cargo test --release` and `tools/fuzz.sh run 120 bt_bonds`.
