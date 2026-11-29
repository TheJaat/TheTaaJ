# Constant time and wiping, checked: a branch on the secret bit, found and fixed

*Journal entry #196 · K179, the `crypto` lane's fourth item (TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "a tool on the host that checks the secret-dependent code takes the same path and time (dudect-style, or checking the machine code for branches on secrets); secrets zeroed after use, in the library and the services".*

## What it found

**Our X25519 and Ed25519 branched on the secret.** K176 wrote their scalar multiplication as constant time in the source: each step swaps two values with a mask, never `if bit`. The mask came from `0 - (black_box(bit) & 1)`.
- From `& 1`, LLVM still knew the mask is 0 or all ones. It turned `mask & x` back into a choice, and the backend made that choice a jump: `test byte ptr [rsp+528], 1; jne` in the X25519 ladder, on both CPUs.
- The time showed it. With a zero scalar the swap pattern is regular and the branch predictor wins; with random bits it misses. The timing test measured |t| = 34.6 for X25519 and 68.3 for Ed25519 signing, where a leak is anything above 10.
- On the same machine, Monocypher's two stayed near 1.

**The fix:** `ct::mask64` puts the mask itself through `black_box`, so the compiler cannot know its values. Each loop now has one conditional jump, its own back-edge. |t| fell to 1.3 and 1.4. The branch check below fails if the old mask comes back: it then finds 4 to 7 new branches in each function, on x86_64 and on AArch64.

**Four secrets were left in memory after use, all ours:**
- ChaCha20-Poly1305's one-time Poly1305 key: `tag()` wiped its copy of the key, but not the ChaCha block it was cut from;
- AES-GCM's hash key H: `AesGcm::new` never wiped the block it computed H in, and nothing wiped `AesGcm` or GHASH's state;
- in a debug build, Ed25519's expanded key and nonce prefix: `expand` returned them by value, and left SHA-512's output unwiped;
- in a debug build, the one-time key again: `chacha20::block` returned its block by value, and never wiped its own working state, which holds the key.

All are fixed:
- `chacha20::block_into` and `Sha256`/`Sha512::finish_to` write into the caller's buffer;
- `expand` fills the caller's arrays;
- Drop wipes `Poly1305`, `AesGcm`, GHASH's state and the SHA-2 states;
- `ct::wipe_words`, `wipe_u128` and `wipe_value` are new, all volatile writes.

Monocypher and BearSSL left nothing.

## The three checks

1. **The machine code** (`crypto/tools/branches.py`, `make crypto-ct-test`, part of `make test64`):
   - It compiles the crate for x86_64 and AArch64 with the system's own toolchain, and counts the conditional branches in 15 functions that handle secrets: the curve loops, the scalar and field arithmetic, AES, GCM, Poly1305, ChaCha20, `ct::equal`, Argon2's compression.
   - It cannot tell a branch on a secret from one on a length; that takes a reader. So every branch in those functions was read, on both CPUs. Each is a loop counter, a length, the public exponent in `Fe::pow`, Argon2's pass flag, or AES's key-schedule rule (`i % words`). The counts are recorded in `branches.txt`.
   - A count that grows fails the test, until someone reads the new branch and fixes it or records it (`--update`).
2. **The time** (`crypto/examples/constant_time.rs`, `make crypto-timing`):
   - dudect's method (Reparaz, Balasch and Verbauwhede): many calls, each with a fixed secret (zeros) or a random one, interleaved at random, each timed (`rdtsc`).
   - Welch's t-test between the two classes, also on the fastest calls only (below the 50th to 99th percentiles), the largest |t| reported.
   - A comparison that stops early is the control. It must show as a leak, and does, at |t| in the thousands.
   - Statistical and slow (2 s a function), so not part of `test64`.
3. **Wiping** (`crypto/tests/wiping.rs`, in the host tests):
   - It zeroes 64 KiB of stack and runs one function under a 4 KiB pad. Then it copies the stack out, into a buffer allocated before, and searches it for values only the secret gives. Those values are computed by the test, beforehand.
   - An allocator checks that every block of 1 KiB or more freed during Argon2id comes back zeroed.
   - A control function leaves its secret on purpose, and must be seen. A careful twin wipes it, and must not be.

## Found on the way

**The wiping test first missed its own control.** A function with a small frame leaves its secret right where the copying function's own frame then lands. Running the work under a 4 KiB pad put it out of reach; the control passed then. With the pad, the test also saw AES-GCM's H for the first time: the gap had hidden it.

## The numbers

`make crypto-timing CT_SECONDS=3`, after the fixes, on TheJat-WSL:

| Function, what is secret | Suite | Samples | max \|t\| | Verdict |
|---|---|---|---|---|
| control: a comparison that stops early, the value compared | - | 54391000 | 8110.9 | **leaks** |
| ct::equal, the value compared | ours | 55789000 | 1.3 | no leak seen |
| Poly1305, the key | ours | 32768000 | 1.6 | no leak seen |
| HMAC-SHA-256, the key | ours | 3219000 | 1.3 | no leak seen |
| BLAKE2b keyed, the key | ours | 10884000 | 1.0 | no leak seen |
| ChaCha20-Poly1305 seal, the key | ours | 10484000 | 1.9 | no leak seen |
| AES-128-GCM seal, the key | ours | 73000 | 1.3 | no leak seen |
| AES-256-GCM seal, the key | ours | 53000 | 1.5 | no leak seen |
| X25519, the scalar | ours | 74000 | 1.3 | no leak seen |
| Ed25519 sign, the seed | ours | 17000 | 1.4 | no leak seen |
| HMAC-SHA-256, the key | audited | 3659000 | 1.6 | no leak seen |
| BLAKE2b keyed, the key | audited | 11814000 | 1.5 | no leak seen |
| ChaCha20-Poly1305 seal, the key | audited | 10544000 | 1.6 | no leak seen |
| AES-128-GCM seal, the key | audited | 2306000 | 2.2 | no leak seen |
| AES-256-GCM seal, the key | audited | 1828000 | 1.7 | no leak seen |
| X25519, the scalar | audited | 72000 | 0.8 | no leak seen |
| Ed25519 sign, the seed | audited | 70000 | 1.7 | no leak seen |

Our Ed25519 signs about 4 times slower than Monocypher's (17,000 calls in 3 s against 70,000), and our AES-GCM about 30 times slower than BearSSL's. AES-GCM's figure is the price of the computed S-box. Neither is measured otherwise yet; speed is for K180 and K181.

## What it cannot say

- **No leak seen is not none.** The timing test sees what this CPU, this compiler and this many samples show. The branch check sees branches, not variable-time instructions (division on some CPUs) or cache behaviour that depends on secret addresses. There are none of those by design: no tables indexed by secrets, no division of secrets.
- **Wiping is checked where it was looked for.** That means the secrets above, on the host, at the stack depths and in the builds tried (release and debug). Rust copies values when it moves them, and no test can prove there is no copy anywhere. The test now fails on any leftover it can see.
- **"And the services":** no service uses the library yet. The key service (K182) and TLS (K37) will be checked the same way when they do.

## In other lanes' files

`Makefile`: `crypto-ct-test` (in `test64`) and `crypto-timing`.

## Checked

- `cargo test` in `crypto/`, release and debug, with and without the `audited` feature: 22 tests with it.
- `make crypto-ct-test`; and, by hand, with the old mask put back, it fails as it should.
- `boot64-test` and `aarch64-keys-test`: `crypto: 50 checks, all passed` with the changed library.
- `unsafe-check`.
- The full `make test64` is for the night.

## Testing note

| Do | You should see |
|---|---|
| `make crypto-ct-test` | A table of 15 functions on both CPUs, each "as reviewed" (or "inlined"), and `crypto-ct-test passed` |
| `make crypto-timing` | The control **leaks**; every other row "no leak seen" |
| `cd crypto && cargo test --release --features c,audited --test wiping -- --nocapture` | The table: nothing left on the stack, no unwiped Argon2id memory |

Automated: `make crypto-ct-test` and `make kernel64-test` (the wiping test), both part of `make test64`.
