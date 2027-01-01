# bt-smp-1 (M7, K219): LE Secure Connections pairing, the security manager

*Journal entry · TheJat-WSL, 2026-12-23. On main (80f402666). TheTaaJ: bluetooth (smp.rs, its tests), fuzz (bt_smp), tools/fuzz.sh. No kernel change. K219's first step toward M7's test, "Pair a Bluetooth keyboard". The next steps (btd's LE connection and encryption, bonds in the keyring, HOGP, the simulated controller) come on their own branches.*

## Why

A Bluetooth LE keyboard is paired by the security manager protocol (SMP, Core Vol 3 Part H), on L2CAP's channel 6. Pairing gives the two sides a key, the LTK, to encrypt the link with. Every key typed then crosses the air encrypted. Until now, l2cap.rs answered every Pairing Request with "pairing not supported": no LE keyboard could be used.

Only **LE Secure Connections** is taken. LE legacy pairing is refused. Its key comes from a passkey of at most six digits: anyone who records the pairing can try all million values and read the link. Secure Connections makes the key from an ECDH exchange on P-256: a recording does not give it away.

## What changed

**bluetooth/src/smp.rs** (no_std, no alloc; the crate now uses `crypto` for P-256, AES and AES-CMAC):

- **The crypto toolbox** (Part H 2.2): `f4` (confirm values), `f5` (MacKey and LTK), `f6` (DHKey checks), `g2` (Numeric Comparison's six digits), `ah`, and `resolves` (does a private address belong to an IRK).
  - Every value is kept little-endian, as it goes on the air. AES-CMAC and AES are defined most significant byte first, so each function turns its key, message and result around, as Linux's smp.c does.
  - Public keys are turned between the air's form (X and Y each little-endian) and SEC 1's (big-endian), which `crypto::p256` takes.
  - Every intermediate secret (CMAC's key, f5's T, the DHKey, MacKey, the nonces, the passkey) is wiped with volatile writes. `p256::SecretKey` wipes itself, and is dropped as soon as the DHKey is made.
- **`Pairing`**, one link's pairing, in either role, with no I/O of its own.
  - In: `receive` (a PDU), `confirm` and `passkey` (the user's answers), `encrypted` (the controller has encrypted the link), `tick` (time).
  - Out, through a callback as in l2cap.rs: `Send` (a PDU); `ShowPasskey`, `AskPasskey` and `Compare` (for the user); `Encrypt` (the initiator: start encryption with this key); `Key` (the responder: the key for the controller's LTK request); then `Done(Bond)` or `Failed { reason, by_peer }`.
  - Random bytes come from the caller, so that the tests are repeatable. btd will pass the kernel's random source.
- **The methods**, from both sides' IO capabilities (Part H Table 2.8, the Secure Connections column; no out-of-band data):
  - **Just Works** when neither side asks for MITM protection, or one side can neither show nor type.
  - **Numeric Comparison** when both can show digits and say yes.
  - **Passkey Entry**: the host shows six digits and the keyboard's user types them. 20 rounds, one per bit, each with its own nonces. Or one side types what the other shows, or both type the same number.
  - `Bond.authenticated` says whether the method protected against a man in the middle. Whether to take a Just Works bond, which btd must only allow for a device without keys, is btd's decision, not the protocol's.
- **What is refused**, and the Pairing Failed reason sent:
  - a peer without the SC bit, that is, legacy pairing (03);
  - a key size below 16 (06);
  - a peer that claims out-of-band data (02);
  - a Pairing Response that adds keys the request did not ask for (0A);
  - a public key that is not on the curve (0A, `p256::ecdh`'s own check; the invalid-curve attack, CVE-2018-5383);
  - **the specification's debug public key** (0A). Its private key is published, so a link paired with it is readable by anyone;
  - **our own public key sent back** (0A). This is the reflection of CVE-2020-26558, by which a man in the middle learns a passkey bit by bit;
  - a confirm value that does not match its nonce (04), a DHKey check that does not match (0B), and Numeric Comparison answered "different" (0C);
  - a passkey above 999999, or the user giving up (01);
  - an identity address that is a private one (0A);
  - every PDU must have its code's exact length (0A). An unknown code gets 07. A PDU at the wrong moment gets 08.
- **30 seconds without a PDU** ends the pairing (Part H 3.4), with nothing more sent, not even Pairing Failed. A pairing that is over takes nothing more.
- **Keys distributed**: only identities (IRK and identity address).
  - With Secure Connections the LTK is f5's and is never sent. Neither side makes signing keys or a classic link key here, and a bit agreed but never sent would leave the peer waiting. So every other distribution bit is cleared.
  - A side with no identity of its own offers none (Bugs, 1).
- **`Secret`**: the LTK and IRKs in `Bond` and `Out` are wrapped in it. Its `Debug` prints `Secret(..)`, so a `{:?}` in a log can never carry a key.
- **Passkeys are uniform**: four random bytes past the last whole million (4294000000 and up) are drawn again, so that no value comes more often than another.

**fuzz/src/bin/bt_smp.rs:**

- A pairing between this host and an honest peer, with the fuzzer between them. Its first byte chooses the host's role, both IO capabilities and MITM.
- Its steps deliver, change, drop or invent PDUs, answer the users (rightly or wrongly), encrypt, and move time on.
- It checks that nothing panics, that every PDU sent has its code's length, that nothing is said after the end, that a pairing ends at most once and is over exactly when it said so, and that passkeys and compared values have six digits.
- tools/fuzz.sh seeds it with three whole pairings: Passkey Entry, Numeric Comparison, and the host as the responder.

## Bugs

1. **A side with no identity sent an IRK of zeros** (found by this branch's fuzz target, while checking that its seeds pair).
   - Evidence: the seeds' bonds, printed by a debug build of the target. The peer's bond of the host said `peer_irk: Some([0, 0, ..., 0])`.
   - Cause: `send_keys` used `identity.unwrap_or(([0; 16], ...))` when ID_KEY was agreed but the side had no identity. The peer would have kept the zeros as that side's IRK. Any address `ah` maps through the zero key would then have been taken as that device's.
   - Fix: a side offers ID_KEY for itself only when it has an identity (`features`). `send_keys` sends one only if there is one.
   - Proof: `no_identity_is_none_offered`. It fails with the offer unmasked (a mutant run on 2026-12-23: FAILED) and passes on the branch.
2. **Key bits other than ID_KEY could be agreed and never sent** (found in review of the diff, before any push).
   - Cause: `Config` passed every bit through. A responder asked for signing keys would agree to them, and finish without sending any while the initiator waited for them.
   - Fix: only ID_KEY is distributed; the rest are cleared.
   - Proof: `only_identities_are_distributed`.
3. **A DHKey check arriving during Passkey Entry's typing was kept** (found in review).
   - Cause: the responder kept an early DHKey check while waiting for its user in any method. It was meant only for Numeric Comparison, where the initiator's check can come before the responder's user answers. The kept value was never used in Passkey Entry, but a PDU at the wrong moment should end the pairing.
   - Fix: kept only in Numeric Comparison. Otherwise it is a PDU at the wrong moment (08).

**How the tests were checked:** 18 mutants of smp.rs, each run against `cargo test --release smp`. All 18 failed a test. Among them: no confirm check, no DHKey check, no reflection check, no debug-key check, no SC check, no key-size check, no OOB check, no timeout, a fixed passkey bit, f5's nonces swapped, f6's IOcap reversed, a private identity taken, extra keys taken, a biased passkey, and the quick typist's confirm left unanswered. The first run found three that passed: IOcap reversed, a biased passkey, and the quick-typist path. Three tests were added for them (`the_dhkey_check_is_f6_of_the_pdus_as_sent`, `a_passkey_draw_past_the_last_whole_million_is_drawn_again`, `a_quick_typist_answers_before_the_first_confirm`), and each then failed its mutant.

## Tests

- **bluetooth/src/smp_tests.rs, 32 tests**:
  - The specification's sample data (Part H Appendix D, as in Linux's selftest.c): f4, f5, f6, g2, ah. P-256 from the debug private key gives the debug public key, and both sides' DHKey is the specification's. A point off the curve is refused.
  - The method table.
  - Lengths, and Features' ranges.
  - Whole pairings, an initiator against a responder: every method; a slow typist and a quick one; a wrong passkey; Numeric Comparison answered "different"; no bonding.
  - Each kind of tampering: a confirm, random or DHKey check changed from either side; a public key off the curve, the debug key, our own key back; legacy pairing, a short key, OOB, extra keys, a private identity address.
  - PDUs of the wrong length, kind or moment; the peer's failure; the timeout; and that passkeys are spread.
- `cd bluetooth && cargo test --release`: 78 passed (the crate's 46 old tests and the 32 new ones).
- `cd user && cargo check --release --bin btd --bin usbbt` (x86-64): no warning.
- `tools/fuzz.sh run 300 bt_smp`: 300 s, coverage 1300, 169 inputs kept, no crash. All three seeds pair to `Done`, checked with a debug build of the target that printed each pairing's end, not pushed.

## Testing note

Host-only: nothing on the machine uses smp.rs yet (btd's LE connection is K219's next step).

Automated: `cd bluetooth && cargo test --release` and `tools/fuzz.sh run 120 bt_smp`.
