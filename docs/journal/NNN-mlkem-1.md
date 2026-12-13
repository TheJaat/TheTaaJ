# ML-KEM-768, and TLS's X25519MLKEM768 (mlkem-1)

*Journal entry #NNN · mlkem-1, written on TheJat-WSL, 2026-12-11: tls-4's Not done, "hybrid post-quantum key exchange (X25519MLKEM768), which browsers now offer first". Stacked on tls-4.*

## Why

Everything TheTaaJ's TLS agrees a key with, X25519 and P-256, is broken by a large enough quantum computer (Shor's algorithm). None exists yet, but traffic recorded today can be decrypted the day one does ("harvest now, decrypt later"). So browsers and servers have moved quickly. Chrome and Firefox offer X25519MLKEM768 first, large servers take it, and OpenSSL 3.5 offers it first by default. It puts ML-KEM-768, the lattice KEM NIST standardized in 2024 as FIPS 203, beside X25519. The connection is safe if either of the two holds.

This entry is the KEM itself (step 1) and the TLS group (step 2). One branch was enough: once ML-KEM was right, the group was a day's work.

## What it is

**Step 1, `crypto`:**

- **`sha3`** (FIPS 202): Keccak-f[1600] in a sponge. It gives SHA3-256, SHA3-512, SHAKE128 and SHAKE256, which ML-KEM uses as H, G, its XOF, J and PRF. The state is wiped on drop.
- **`mlkem`**: ML-KEM-768 as FIPS 203 writes it, one function per algorithm (k = 3, η = 2, du = 10, dv = 4):
  - **Building blocks:**
    - the NTT and its inverse (algorithms 9 and 10);
    - multiplication in the NTT domain (11, 12);
    - SampleNTT (7) and the centred binomial distribution (8);
    - ByteEncode and ByteDecode (5, 6);
    - Compress and Decompress.
  - **Algorithms:**
    - K-PKE's KeyGen, Encrypt and Decrypt (13 to 15);
    - **`keygen_internal(d, z)`** and **`keypair(seed)`**, which return a `DecapsulationKey` and the 1184-byte encapsulation key;
    - **`encapsulate(ek, m)`**, which returns the shared secret and the 1088-byte ciphertext, or None if `ek` fails FIPS 203's input check (a coefficient ≥ q);
    - **`decapsulate(dk, c)`**, which re-encrypts and compares. If they differ it returns J(z ‖ c), the implicit-rejection key, never an error.
  - **`DecapsulationKey::from_bytes`** checks the hash FIPS 203 requires (7.3). The key's 2400 bytes are wiped on drop.
  - **Sizes** as FIPS 203: ek 1184, dk 2400, ct 1088.
- **Constant time** in everything secret:
  - arithmetic mod q by Barrett reduction and a masked subtraction;
  - Compress as a multiplication by ceil(2^35/q) and a shift. Never `%` or `/` on a secret: that is KyberSlash, below;
  - the centred binomial distribution as arithmetic on bits;
  - the re-encryption compared by a fold over all 1088 bytes, and the key chosen by a mask (`equal_mask`, made from the difference through `black_box`).
  - SampleNTT is a rejection loop, so it branches, but only on ρ, which is public (it is in ek).
- **Wiped before returning:** σ, the noise polynomials s, e, y, e1, e2, the message, G's output, the rejection key and the re-encryption.
- **`Suite::mlkem768_keypair`, `mlkem768_encapsulate` and `mlkem768_decapsulate`**: provided methods, ours in both suites. Neither Monocypher nor BearSSL has ML-KEM; see the design table.

**Step 2, `tls`** (draft-ietf-tls-ecdhe-mlkem, group 0x11EC):

- **The client** offers X25519MLKEM768, X25519 and secp256r1, in that order. It sends two shares:
  - the hybrid's, ML-KEM's encapsulation key then X25519's key (1216 bytes);
  - X25519's alone, for servers without ML-KEM.

  The two share one X25519 key. The ML-KEM key pair comes from 64 more bytes of the client's random: `CLIENT_RANDOM` is now 192.
- **The server's hybrid share** is ML-KEM's ciphertext then the server's X25519 key (1120 bytes). The secret is ML-KEM's 32 bytes then X25519's 32: ML-KEM first, as the draft says for this group. (For SecP256r1MLKEM768 the order is the other way round.) The key schedule takes the 64 bytes as HKDF-Extract's input.
- **What the client refuses:**
  - a hybrid share of the wrong length, or one whose X25519 part gives zeros: illegal_parameter;
  - a changed ciphertext, which gives the implicit-rejection secret, so the server's first protected record fails as bad_record_mac;
  - a HelloRetryRequest for a group it already sent a share of, now X25519MLKEM768 or X25519: illegal_parameter.

  A retry for P-256 drops the ML-KEM key and sends P-256's share alone. A retry for a cookie alone resends the same shares.
- **The server** takes X25519MLKEM768's share first, then X25519's, then P-256's. It encapsulates to the client's key with 32 more bytes of its random (`SERVER_RANDOM` is now 96). An encapsulation key that fails ML-KEM's check is refused with illegal_parameter.
- **tls-test.sh** (tls64-test and aarch64-tls-test):
  - the RSA s_server takes only X25519MLKEM768, so the machine's tlsget must use it;
  - tlsserve serves two connections. The second s_client sends only the hybrid's share, and its "Negotiated TLS1.3 group: X25519MLKEM768" is checked.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Parameter set | ML-KEM-768 only | 512 and 1024: TLS's hybrid uses 768, and the code is the same with other k, η, du, dv; for a later step |
| Reduction mod q | Barrett (a multiplication by floor(2^32/q)) and a masked subtraction; Compress by a multiplication and shift | `%` and `/` by q: KyberSlash (2023) - compilers made the division a `div` instruction, whose time depends on its operands, on some CPUs and options; the reference code had it, and keys were recovered |
| Montgomery form, Barrett's lazy reductions, AVX2 | Plain coefficients in [0, q), reduced after every operation | Speed: the reference code's tricks are faster but harder to check; this is checked against every vector in milliseconds, and a handshake's one keypair and one decapsulation are not where the time goes |
| The FO comparison and choice | A fold of all 1088 bytes into one difference, a mask from it through `black_box`, the key chosen bytewise by the mask | `ct::equal` and an `if`: the branch would show which key came back - whether the ciphertext was valid, the thing the attacker asks |
| The audited suite | Ours in both suites, as provided `Suite` methods | `Error::Unsupported` (as BLAKE2s): then `tlsget` and `tlsserve`, which use the audited suite, could not offer the hybrid at all. Ours beside the audited X25519 is safe while either holds; vendoring an audited ML-KEM (mlkem-native, formally verified) is the better end - Not done |
| The client's X25519 key | One key, in both the hybrid's share and X25519's | Two: the draft allows the reuse; one X25519 key pair, not two |
| The ClientHello's shares | The hybrid's and X25519's | The hybrid's alone: a server without ML-KEM would need a HelloRetryRequest, a round trip; P-256's too: rarely needed, and a retry gets it |
| Vectors' size | NIST's whole; Wycheproof's long outputs (keys and ciphertexts made from seeds) as their SHA-256 | All whole: 3 MB more in the repository for bytes a test only compares |

## Bugs

### 1. The test's own table values, from memory

- **Evidence.** Before the first run I checked the four constants I had written into `the_tables` with Python. ZETAS[127] and GAMMAS[127] were each the other's value.
- **Cause.** I wrote the ends of FIPS 203's two tables from memory, and had swapped them. The code's tables, computed by `const fn`, were right.
- **Fix.** The test takes its values from an independent computation (Python's `pow`). It also recomputes every ζ at run time with the same functions, so their coverage counts.
- **Proof.** `the_tables` passes, and the NIST and Wycheproof vectors pass, which they cannot with a wrong ζ.

### 2. vectors.py: Wycheproof's malformed cases leave fields out

- **Evidence.** `vectors.py --mlkem` stopped with KeyError 'ek' in mlkem_768_test.json, then KeyError 'K' in the semi-expanded file.
- **Cause.** The "Private key too short/long" cases have no `ek`, and the invalid decapsulation keys have no `K`.
- **Fix.** Those fields are read with `.get`, and written as "-".
- **Proof.** The tests count them: 40 refused as lengths the fixed-size arrays cannot take, and 6 invalid decapsulation keys or ciphertexts.

### 3. Key generation's time depended on its seed - through ρ, which is public

- **Evidence.** The first `make crypto-timing` with ML-KEM's rows: "ML-KEM-768 keypair, the seed | ours | 66000 | 358.8 | **leaks**". Decapsulation (0.8) and encapsulation (0.9) were clean.
- **Cause.** The seed d gives ρ and σ through G. ρ seeds SampleNTT, a rejection loop that reads as many SHAKE128 blocks as it takes to find 256 values below q. So the time depends on ρ, and a fixed seed's ρ differs from random ones'. ρ is public: the encapsulation key holds it. Every ML-KEM samples A this way, and FIPS 203 says so.
  - The diagnostic: with keygen made to sample A from a fixed ρ, kept only for that run, |t| fell to 1.0.
- **Fix.** No secret leaked, so nothing in the arithmetic changed. The measurement now times only the secret. K-PKE.KeyGen is split where FIPS 203 splits it, after (ρ, σ) = G(d ‖ k), into `pke_keygen` and `pke_keygen_expanded`. A `#[doc(hidden)]` `keygen_expanded(ρ, σ, z)` lets the timing row hold ρ fixed and make σ the secret. `keygen_split_at_g` checks that it equals `keygen_internal`.
- **Proof.** "ML-KEM-768 keypair, σ (ρ public, fixed)": |t| 1.6 over 379000 samples. pke_keygen_expanded's 19 branches were read: the encoder's loops, and the 32-byte length check of ρ's copy.

## How I checked it

- **NIST's ACVP cases** (ML-KEM-768 from ACVP-Server's internalProjection files), all exact:
  - 25 KeyGen (d, z to ek and dk);
  - 25 Encaps (ek, m to c and K);
  - 10 Decaps, 5 of them "modified ciphertext", which must give the implicit-rejection key;
  - 10 checks each of ek (coefficients too large) and dk (H changed).
- **Wycheproof's ML-KEM-768 files:**
  - **201 decapsulations from seeds.** Among them are random ciphertexts, bit-flipped ones and 8 "MalleableCiphertext" cases, each needing the implicit-rejection key. There are also matrices that are hard to sample (frequent rejection, zeros, large entries). The 40 of wrong lengths cannot be given to fixed-size arrays.
  - **265 encapsulations**: 132 keys with a coefficient ≥ q must be refused.
  - **100 key generations.**
  - **9 decapsulation keys**, including a corrupted hash and a corrupted embedded key. Two are built so that a comparison skipping c1's or c2's last byte would pass.
- **SHA-3 and SHAKE**: FIPS 202's examples, and 19 messages around each rate against Python's hashlib.
- **Unit tests:**
  - every value Barrett, Compress and Decompress are used for, against plain `%` and `/`;
  - the NTT's product against a schoolbook product mod X^256 + 1;
  - a round trip, and rejection at three bytes.
- **Mutations**, each caught, then undone:
  - a comparison that skips the last byte: both vector tests fail;
  - decapsulate not wiping G's output: the wiping test finds r′ on the stack, in both suites;
  - in TLS, the hybrid's secret with X25519's half first: OpenSSL's Finished fails (bad_record_mac).
- **`make crypto-ct-test`**: 15 functions added to branches.py: Keccak, the sponge, NTT, inverse NTT, multiply_add, cbd, compress_poly, keygen_internal, pke_keygen_expanded (bug 3), pke_encrypt, pke_decrypt, equal_mask and decapsulate. Every conditional branch was read in the assembly, on both CPUs.
  - **All are on public values:**
    - loop counters and indices against fixed bounds (256, 512, 383/384, 319/320, 1088), and bounds checks;
    - the encoder's and decoder's bit count, which depends only on d;
    - the step arithmetic of the NTT's `len`;
    - the sponge's rate, length and "squeezing" flag.
  - No compare touches a coefficient, and q appears in none.
  - equal_mask and decapsulate have one branch each, the end of a loop. The mask and the choice compiled to straight-line code.
- **`make crypto-timing`** (dudect), `CT_SECONDS=10`. The three new rows, with the control and X25519 for scale:

  | Function, what is secret | Suite | Samples | max \|t\| | Verdict |
  |---|---|---|---|---|
  | control: a comparison that stops early | - | 163146000 | 10192.6 | **leaks** |
  | ML-KEM-768 decapsulate, whether the ciphertext is valid | ours | 270000 | 0.9 | no leak seen |
  | ML-KEM-768 keypair, σ (ρ public, fixed) | ours | 379000 | 1.6 | no leak seen |
  | ML-KEM-768 encapsulate, the randomness m | ours | 306000 | 0.5 | no leak seen |
  | X25519, the scalar | ours | 233000 | 0.8 | no leak seen |

  Every other row stayed below 3.
- **Wiping (tests/wiping.rs):** nothing left on the stack after keypair (σ, the noise bytes), encapsulate (r, y's noise) or decapsulate (the message, r′, K̄), in either suite.
- **Coverage**: crypto 97.9% (floor 97), tls 97.2% (floor 96).
- **TLS:**
  - **Unit tests:** our client and server agree on X25519MLKEM768 with a 1120-byte share. A ClientHello of 1.5 KB fits one record. The refusals above are tested: three changed ciphertext bytes each end in bad_record_mac, and an HRR for the hybrid is refused. The server refuses a zero X25519 part and an ek with a coefficient of 4095.
  - **Against OpenSSL 3.5.5**, for both suites:
    - our client to `s_server -groups X25519MLKEM768` (and with X25519);
    - `s_client -groups X25519MLKEM768` to our server, where OpenSSL says "Negotiated TLS1.3 group: X25519MLKEM768";
    - `s_server -groups P-256`, a HelloRetryRequest whose message_hash covers the 1.5 KB first ClientHello.

    The Finished messages check both secrets and the transcript.
- **Boot tests**: see the testing note.

## Not done

- **An audited ML-KEM in `Audited`**: mlkem-native (formally verified with CBMC and HOL-Light) vendored as BearSSL and Monocypher are. Until then the hybrid's ML-KEM half is ours, beside the audited X25519.
- **ML-KEM-512 and -1024**; **SecP256r1MLKEM768** (0x11EB, P-256 first in its secret) and **SecP384r1MLKEM1024**.
- **A server that sends a HelloRetryRequest** (tls-4's Not done still): for a client whose only share is of a group we don't take.
- **ML-DSA** (FIPS 204) certificates: post-quantum authentication, which is not urgent the way key exchange is (a signature cannot be broken after the fact).
- **The C names** (`include/taaj/crypto.h`) for ML-KEM.
- **The docs book's TLS chapters**: as tls-4's Not done says, for the docs lane.

## Testing note

- `cargo test --release --features c,audited` in crypto/, `--features audited` in tls/ (the OpenSSL tests are passed over where there is no `openssl`; 3.5 or later is needed for X25519MLKEM768).
- `python3 crypto/tools/vectors.py --mlkem DIR` remakes the ML-KEM and SHA-3 vectors from the six files its doc names.
- `make tls64-test` and `make aarch64-tls-test`: s_client's view of tlsserve over the hybrid is `build/tls64.log.sclient-X25519MLKEM768` (and aarch64's); it should say "Negotiated TLS1.3 group: X25519MLKEM768".
- Run on TheJat-WSL, 2026-12-11 and 12, one at a time under `/tmp/taaj-test64.lock`:
  - tls64-test and aarch64-tls-test passed. On both CPUs s_client said "Negotiated TLS1.3 group: X25519MLKEM768" to the machine's tlsserve, and "Peer Temp Key: ECDH, prime256v1" for the P-256 one. tlsserve served its two connections. tlsget's three connections were checked, the RSA one over X25519MLKEM768 alone;
  - boot64-test passed; aarch64-test "all passed";
  - no openssl was left after them.
- `make crypto-ct-test` passed; `make crypto-timing CT_SECONDS=10` as above.
