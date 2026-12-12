# SSH, the client's first step (ssh-1)

*Journal entry #NNN · ssh-1 (K185, its first step), written on TheJat-WSL, 2026-12-12. Stacked on aes-ni-1.*

## Why

K185 is SSH on TheTaaJ. git (K260) needs it to clone and push, and a machine you can reach only through its own keyboard is hard to use. This first step is the client: TheTaaJ runs a command on another machine. The transport, authentication and one channel are what every later step stands on (the server, shells and terminals, forwarding).

## What it is

- **The `ssh` crate** (new, `ssh/`). It is bytes in and bytes out, like `tls`: no channels, no clock, and no randomness of its own beyond 32 seed bytes the caller gives. It has five parts:
  - **wire.rs:** SSH's data types (RFC 4251 5). Reading never panics: anything that does not fit is `Malformed`. It also has the client's choice of algorithm (the first of ours the server also has).
  - **packet.rs:** the binary packet protocol (RFC 4253 6) and the two ciphers.
    - **chacha20-poly1305@openssh.com** (OpenSSH's PROTOCOL.chacha20poly1305). The 64-byte key is K_2 (main) then K_1 (header). K_1 encrypts the length alone. K_2's block 0 gives the Poly1305 key, and its blocks from 1 on encrypt the rest. The tag covers the whole sealed packet. The nonce is the sequence number, as Bernstein's 8-byte nonce.
    - **aes256-gcm@openssh.com** (RFC 5647). The length goes in the clear, as the additional data. The IV's last 8 bytes count packets.

    Padding is 4 to 255 random bytes, aligned to 8 or 16 without the length (with it, before keys). Packets are at most 256 KiB, OpenSSH's own limit. A forged tag is checked in constant time, before anything else in the packet is used.
  - **kex.rs:** KEXINIT, the negotiation, and two methods:
    - **mlkem768x25519-sha256** (OpenSSH 9.9's default). The client's share is `ek || x25519`, the server's is `ct || x25519`, and K is SHA-256(K_mlkem || K_x25519), encoded as a string.
    - **curve25519-sha256** (and its libssh.org name). K is the X25519 output as an mpint; all zeros is refused.

    It also makes the exchange hash and the six keys (7.2). The ML-KEM key is boxed and wiped on drop (crypto's `DecapsulationKey`), the X25519 secret is wiped, and so are K, the hash input and the key material.
  - **keys.rs:** OpenSSH's files.
    - The Ed25519 private key file ("openssh-key-v1": the two check words, the padding, and the public key compared with one made from the seed).
    - A public key's line, and the SHA256 fingerprint as `ssh-keygen -l` shows it.
    - known_hosts: plain names, `[host]:port` for a port other than 22, `@revoked`.
    - Base64, both ways.

    `Identity` wipes its seed on drop.
  - **lib.rs:** `Client<S: Suite>`.
    - `new` has the version line and our KEXINIT ready to send.
    - `receive`, then `take_output`.
    - After the server's reply is checked (the host key's signature on H), it stops. `host_key()` gives the key, and nothing is sent until `trust_host_key()`.
    - Then NEWKEYS, `ssh-userauth`, publickey with a signature at once (no query first), a `session` channel, and `exec`.
    - `take_stdout` and `take_stderr` give the output. `exit()` gives `Status(n)` or `Signal(name)`. `write` and `close_input` send input.
    - The window works both ways:
      - The server may have 2 MiB outstanding that the caller has not taken. Room is given back (WINDOW_ADJUST) once the caller has taken at least half of it.
      - Input goes no faster than the server's window, in pieces no larger than its maximum packet.
    - **Strict key exchange** (OpenSSH 9.6, against Terrapin, CVE-2023-48795) is on. We name `kex-strict-c-v00@openssh.com`, and if the server names `-s-`:
      - during the first exchange, any other message (IGNORE included, even before KEXINIT) ends the connection;
      - each side's sequence number goes back to 0 after its NEWKEYS.
    - Every error ends the connection. The server is told why (DISCONNECT with a reason), unless the error was its own DISCONNECT. After that, `receive` gives the same error again.
    - An unknown message number is answered with UNIMPLEMENTED. Global and channel requests that want a reply are refused.
- **crypto:** two pieces the OpenSSH ChaCha20 cipher is built from, in `Suite` for both suites:
  - `chacha20_djb_xor`: Bernstein's ChaCha20, with an 8-byte nonce and a 64-bit counter. Ours is `chacha20::xor_djb`, RFC 8439's block function with the counter's high half put before the nonce, block by block, so it carries as Bernstein's does. The audited suite uses Monocypher's `crypto_chacha20_djb`.
  - `poly1305`: ours, and Monocypher's `crypto_poly1305`.

  Both have C shims in `c/audited.c`, a differential test (with counters near 2^32 and 2^64, where ours must carry), branches.py rows and timing rows.
- **The program `ssh`** (user/src/bin/ssh.rs, with its manifest `user/manifests/ssh.manifest`: net and files): `ssh [-v] [-i KEY] [-p PORT] [-o StrictHostKeyChecking=yes|accept-new] [-o UserKnownHostsFile=FILE] USER@HOST COMMAND...`.
  - The key defaults to `$HOME/.ssh/id_ed25519` and known_hosts to `$HOME/.ssh/known_hosts` (`.ssh/...` with no HOME).
  - A host that is not known is refused, with its fingerprint and the flag that would take it. `accept-new` appends the line and says so. A changed key is refused always. A revoked key is refused.
  - The command's output goes to standard output, its errors to standard error, and the banner to standard error. The exit status is the command's; 255 is ssh's own failure, as OpenSSH's.
  - `-v` names what was agreed. It uses `crypto::Audited`.
- **Tests:**
  - **The crate's own** (src/tests.rs). A server made from the crate's own pieces checks the client's userauth signature as sshd would. The tests cover:
    - every method × cipher × strict;
    - both windows;
    - refusals (auth, channel, exec, DISCONNECT);
    - a bad host signature;
    - a stray IGNORE before KEXINIT (taken when not strict, refused when strict);
    - sequence numbers out of step;
    - UNIMPLEMENTED, global and channel requests, a message on another channel, re-keying refused;
    - version lines (lines before it, SSH-1.5, overlong, too many, a byte at a time);
    - signals and banners;
    - the key files from `ssh-keygen` (and one under a passphrase, refused).
  - **Streams changed at random:** bits flipped, bytes put in, taken out, the stream cut, fed in random pieces, both the plain beginning and a sealed tail. Also made-up messages of every number, well sealed. The client must give an error or go on, never panic, and once failed, stay failed.
  - **Known answers** (tests/vectors.rs) from `tests/make-vectors.py`, which uses Python's `cryptography` (OpenSSL) and shares no code with the crate:
    - curve25519's shares, K, H, the host signature;
    - the six keys at 12, 32, 64 and 100 bytes;
    - a key made with a session id other than H (a later exchange);
    - a ChaCha20-Poly1305 packet at sequence 3;
    - two AES-GCM packets, the second with the IV counted on.

    All of these in both suites.
  - **Against OpenSSH** (tests/openssh.rs): an sshd of the test's own on a free port, every method × cipher in both suites, 3 MB out, 3 MB through `cat`, a signal, a stranger's key. It is passed over without sshd (`SSHD` names one).
  - **A fuzz target** `fuzz/src/bin/ssh.rs` (K189's libFuzzer).
  - **A boot test** `make ssh64-test` / `aarch64-ssh-test` (kernel64/scripts/ssh-test.sh). It works as tls-test.sh does: sshd started with every descriptor above 2 closed, its pid known, killed by the trap. It types, on the machine:
    - an unknown host, refused;
    - the same with `accept-new`, `-v` showing ML-KEM and ChaCha20;
    - the key known now;
    - a stranger's key, refused.

    sshd's log must show two accepted keys.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The crate's shape | Bytes in and out; it stops after the host key is checked, until the caller says | Over `taaj::net`: no host tests. A trust callback: the crate would need the program's files to read known_hosts |
| Methods | mlkem768x25519-sha256 first, curve25519-sha256 | sntrup761x25519 (OpenSSH 9.0-9.8's default): a second post-quantum KEM to write; those servers also take curve25519 |
| Ciphers | Two AEADs | aes-ctr with hmac-sha2: more code, and every OpenSSH since 6.5 has chacha20-poly1305. The MAC list names hmac-sha2-256-etm only so that a server which insists on agreeing on a MAC finds one; with an AEAD, none is used (RFC 5647 5.1, and OpenSSH) |
| The ChaCha20 pieces | New `Suite` methods, in both suites | Ours only: the client uses `Audited` (the Era's rule, real secrets on the audited libraries); RFC 8439's AEAD: it is not the same construction (the length's own key, the nonce, the tag's coverage) |
| Userauth | The signed request at once | Query first (`false`, then PK_OK): one more round trip, for a key we have anyway |
| Strict KEX | On | Off: Terrapin lets a man in the middle drop the server's EXT_INFO and more; OpenSSH 9.6 on has it |
| A stray message before KEXINIT | Remembered; refused if the server turns out strict | Refused always: the RFC allows IGNORE there; taken always: Terrapin |
| Unknown host | Refused; `accept-new` takes and records it | Taken silently (TOFU without asking): the first connection is the one an attacker wants |
| Window | 2 MiB, given back as the caller takes output | Given back as data arrives: then the program's speed would not hold the server back |
| Re-keying | Refused with `Error::Rekey` | Done now: OpenSSH re-keys chacha20-poly1305 only after a great deal of data; see Not done |
| Test keys | Committed (`ssh/tests/id_ed25519*`), made by ssh-keygen for this | Made at test time: the parser test needs ssh-keygen's exact output, and these keys guard nothing |

## Bugs

### 1. On the machine, ssh had no files

**Evidence:** the first boot (a partial run of my own, below: no sshd) printed `ssh: no files for this program` for every ssh line, exit 255. Only the usage line came out right.

**Cause:** the shell gives a program the services its manifest names (K105, `user/manifests/NAME.manifest`, built into the shell). ssh had none, so it got neither files nor the network.

**Fix:** `user/manifests/ssh.manifest`, `uses net` and `uses files`. tlsget's `files.look` is not enough here, because accept-new appends to known_hosts.

**Proof:** the next boot read the keys and reached the network. A missing key gave `ssh: nothing: no such key (-i names one)`, a key under a passphrase `ssh: locked: a key under a passphrase, which this ssh cannot open yet`, and a closed port `ssh: 10.0.2.2:1: nothing is listening on that port there`.

### 2. The fuzz test divided by zero when a mutation emptied the stream

**Evidence:** with `SSH_FUZZ_ROUNDS=20000`, `changed_streams_end_with_an_error_never_a_panic` panicked: "attempt to calculate the remainder with a divisor of zero" at the bit-flip, in the test, not the crate.

**Cause:** a cut can leave the stream empty, and the next mutation, a bit flip, picked a position with `rng.below(stream.len())`. Taking a byte out was already guarded; flipping one was not.

**Fix:** the flip has the same guard, `0 if !stream.is_empty()`.

**Proof:** 20000 rounds in 56 seconds, no panic; the default 300 in the suite.

### 3. One mutant lived: the session id never differed from H

**Evidence:** of ten mutants (a scratch script, not committed: each changes one line and runs the tests), nine failed the tests. `derive` hashing H where the session id belongs passed every test.

**Cause:** in the first exchange the session id *is* H, and every test (the crate's and the vectors) had only a first exchange.

**Fix:** make-vectors.py also derives a key with an earlier session id, as a later exchange would. vectors.rs checks it.

**Proof:** the same mutant now fails `curve25519_sha256`, so all 10 of 10 are caught.

### 4. Three of my own test expectations were wrong, and the code was right

**Evidence:** the first run failed four tests:
- known_hosts said `Yes` for `alias` on port 22, where the test expected `Unknown`;
- the input test expected 5 DATA packets after the window opened and got 4;
- the exec refusal gave `Malformed`, not `ExecRefused`;
- the libssh.org name panicked in the test server.

**Cause:**
- `alias` is a plain name on its line, so port 22 *is* its port.
- 25 bytes minus the 10 already sent is 15, which at 4 a piece is 4 packets.
- The test cleared the server's queued CHANNEL_SUCCESS but not its sequence number, so the next packet's length decrypted to garbage, which is the client correctly refusing.
- The test server's own choice list lacked the libssh.org name.

**Fix:** the expectations, and the test server's sequence number and list.

**Proof:** 26 of 26 pass; the mutants show the tests still bite.

### 5. Nine quotes in the networking chapter were stale, four of them from my TLS steps

**Evidence:** doc-check on documentation/14-networking.md (for the new SSH section): 9 problems before any change of mine. Two were in tls/src/keys.rs, because tls-4 changed `handshake_secret` to take `&[u8]` for the hybrid share. The others were in tls/src/lib.rs, tls/src/x509.rs and tlsget.rs, which grew under them.

**Cause:** the quotes give line numbers, and the files grew.

**Fix:** re-pointed eight. I found each block's smallest range where its lines appear in order, then checked it with doc-check. I also rewrote the `handshake_secret` block to today's signature and comment.

**Proof:** one problem is left: `net/src/stack.rs:1103`, `1163`, `832`, `1332` quotes four signatures under one reference. doc-check checks them all against line 1103 alone, so it is a limit of the checker, not a stale quote, and it is not mine.

## How I checked it

- **Host, the ssh crate:** `cargo test --release --features audited` passes: 26 unit tests, the key test, and 2 vector tests in both suites. The OpenSSH test is passed over here (see Not done). Clippy (1.100) is clean.
- **Host, crypto:** `--test differential` passes, with the new `chacha20_djb_and_poly1305` (ours against Monocypher).
- **Fuzzing:** `tools/fuzz.sh run 60 ssh`: 60 s, coverage 458, corpus 281, no crashes. The stream test ran 20000 rounds, no panic.
- **Coverage:** ssh 97.4% of lines; the floor is set at 97 (tools/coverage-floor).
- **Mutants:** 10 of 10 caught (after bug 2):
  - K_1 and K_2 swapped;
  - the tag not checked;
  - no sequence reset after the server's NEWKEYS;
  - our window not held;
  - mpint without its sign byte;
  - H for the session id;
  - NEWKEYS not sent;
  - the window never given back;
  - their window not held;
  - the hybrid's halves swapped.
- **Constant time:**
  - `make crypto-ct-test`: the new `chacha20::xor_djb` has 5 branches (x86_64) and 6 (AArch64). I read them all: the data's length, the 64-byte chunk count, and the per-byte loop. They are recorded in branches.txt.
  - `make crypto-timing` (1 s a row): ChaCha20 (Bernstein's) and Poly1305 show no leak, in ours with hardware, ours portable and the audited suite; |t| 0.7 to 2.3, against the control's 1581.
  - The crate's own rows, `cargo run --release --features audited --example constant_time -- 3`, show no leak in either suite. The rows are packet seal (both ciphers), seal and open, the key derivation and the exchange hash; |t| 0.8 to 3.9, against the control's 3621.
- **Boot:** `make ssh64-test` builds, makes its disk and passes over ("no sshd here"). On the machine I made a partial run of my own (not committed): a script booting the same image and disk under the test lock, with a host server that only sends `SSH-2.0-OpenSSH_only_a_version` and records what it gets. The results:

| Typed | The machine said | The host saw |
|---|---|---|
| `ssh -i nothing ...` | `ssh: nothing: no such key (-i names one)` | - |
| `ssh -i locked ...` (ssh-keygen's key with a passphrase) | `ssh: locked: a key under a passphrase, which this ssh cannot open yet` | - |
| `ssh -i id_ed25519 -p 1 ...` | `ssh: 10.0.2.2:1: nothing is listening on that port there` | - |
| `ssh -i id_ed25519 -p PORT ...`, twice | `ssh: the other side cut the connection off`, both times | `SSH-2.0-TheTaaJ_1` and a KEXINIT naming `mlkem768x25519-sha256` first; the two cookies differ (`ff9668a2...`, `e479a228...`) |
| `ssh nonsense` | the usage line, exit 2 | - |

So on the machine ssh reads its key file, connects through QEMU's network, and sends its version and KEXINIT with fresh random bytes. Everything after the server's version is still checked only on the host (see Not done). The ssh program also builds for AArch64 (`--target aarch64-unknown-none-softfloat --bin ssh`); `aarch64-ssh-test` was not run, as it would pass over in the same way.

## Not done

- **The interop and boot tests against sshd have not run.** This machine has the OpenSSH client but not sshd (`/usr/sbin/sshd` is missing; openssh-server is not installed). Running an sshd taken out of the Ubuntu package without installing it was refused here. So `tests/openssh.rs` and `ssh-test.sh` pass over and say so. The crate is checked against the known answers (independent code, OpenSSL's primitives) and its own server, but **not yet against OpenSSH itself**. That run needs `sudo apt install openssh-server` (then `sudo systemctl disable --now ssh` if no listening server is wanted: the tests start their own), or `SSHD=` naming one. The hybrid method (mlkem768x25519-sha256) has no independent check at all until then: make-vectors.py has no ML-KEM.
- **The server, pty and shell sessions** (the terminal side is MaK's), agent and port forwarding, X11.
- **Re-keying:** a server's second KEXINIT ends the connection (`Error::Rekey`). OpenSSH's default RekeyLimit for these ciphers is a great deal of data (and none by time), so a command's session rarely meets it.
- **Keys:** keys under a passphrase (bcrypt-pbkdf), and RSA and ECDSA keys, user and host.
- **known_hosts:** hashed names (`|1|`), patterns (`*`, `?`, `!`), `@cert-authority`. Lines with these are passed over.
- **The command's input:** the program sends EOF at once (the crate can send input; the program has no terminal to read it from yet).
- **ssh on the run disks:** like tlsserve, it goes on its test disks only (space; TEST_DISK_MIN_FREE).
- **curve25519's K as an mpint** leaves out leading zero bytes, so hashing it takes a block less 1 time in 256. That is the protocol's (RFC 8731), as in every implementation; the timing rows measure K in the hybrid's fixed-length form.

## Testing note

- `cd ssh && cargo test --release --features audited` is the crate. `SSH_FUZZ_ROUNDS=N` runs the stream test longer. `SSHD=/path/to/sshd` runs tests/openssh.rs against that sshd; without it, /usr/sbin/sshd or nothing.
- `make kernel64-test` runs the crate's tests; `make coverage` includes it.
- `make ssh64-test` and `make aarch64-ssh-test` need sshd on the host. Without it they say "no sshd here" and pass.
- `tools/fuzz.sh run 60 ssh` is the fuzz target.
- `python3 -I ssh/tests/make-vectors.py > ssh/tests/vectors.txt` remakes the known answers (Python's `cryptography`).
