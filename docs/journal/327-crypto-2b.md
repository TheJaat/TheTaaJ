# The keyring: keys a program may use but never read

*Journal entry #327 · K182, in a branch (`crypto-2b`) on main at entry 326. Written on TheJat-WSL/ci, the night of 2026-12-04, the user asleep ("keep developing ... do the recommended way. Complete all our lanes").*

## Why

Era 29's cryptography had algorithms (K176, K177) and one user, swap (K183), whose key never leaves swapd. Everything else that wants a key - a disk's (K109), a file's (K184), SSH's (K185), a package signer's - needs somewhere to keep it that is not the program using it. A program that holds key bytes can lose them: to a bug that prints its memory, a crash report, a core it writes. The era asks for capabilities to *use* a key.

## What it is

- **keyd**, a service, holds every key. A program is given a **channel to a key**, and asks keyd, on it:
  - to **seal** data and **unseal** it (authenticated encryption);
  - to **sign** and give the **public** key (Ed25519);
  - to **derive** another key (HKDF), the same one each time for the same context.

  Dropping the channel lets go of the key; keyd wipes it.
- **Kinds**, each 32 secret bytes:
  - `seal` seals and unseals;
  - `sign` signs and gives its public key;
  - `derive` only derives - a disk's or a file's key from one kept key, nothing more kept.

  A key does what its kind does and nothing else: WRONG_KIND.
- **Kept keys.** A key made with a name is kept in `/var/keys/NAME.key`: magic, kind, and its secret sealed under the **master key**, bound to its kind and name. A file renamed, or its kind byte changed, does not open.

  The master key is kept nowhere. **Argon2id** makes it from the passphrase at each unlock: 8 MiB, 3 passes, one lane, with the parameters and a 16-byte salt in `/var/keys/ring`. The ring also holds a check sealed under the master key, so a wrong passphrase is told as wrong and not taken for a new ring. The **first unlock makes the ring**.
- **Two channels**:
  - "keyring" makes keys for the moment;
  - "keyring.admin" also makes, opens, lists and forgets kept keys, and unlocks and locks the ring.

  **Locking** forgets the master key and closes every channel to a kept key, or to one derived from it. Keys made for the moment go on.
- **A wrong passphrase** pauses unlocking for 1 s, doubled for each wrong one after it (about a minute at most). keyd does not stop to wait: it refuses the unlock, says so, and serves everything else meanwhile.
- **The sealing construction**: 24 random bytes; HKDF-SHA256 of the key with them as salt gives the key for this one message; ChaCha20-Poly1305 under it, with a nonce of zeros. The sealed form is `nonce || ciphertext || tag`.
- **Pieces**:
  - `keyring/`, all of it but the channels, host-tested with our library and the audited one: 14 tests, including the construction recomputed by hand and each suite reading the other's ring;
  - `idl/keyring.idl`, the protocol, generated;
  - `keyd`, built into the kernel's programs on both CPUs;
  - `taaj::keyring`, the client;
  - `keyring`, the program, on keyring.admin;
  - `keycheck`, the boot test's.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What a program holds | A channel to a key; keyd does the work | Key bytes handed out "to trusted services": then every such service is a place keys leak from, and the era asks for capabilities |
| Sealing's nonce | 24 random bytes, a key per message by HKDF | A random 12-byte nonce: safe for 2^32 seals per key *counted across boots*, which keyd cannot count for a key derived again after a reboot. A counter: lost the same way. XChaCha20 itself: neither library offers it, and HKDF is in both |
| Where the master key comes from | Argon2id of a passphrase, at each unlock | Kept in a file: then the file is the key. Sealed to a TPM: there is none on QEMU's machines yet, and it is K182's second half (with K108) |
| Argon2id's cost | 8 MiB, 3 passes, kept in the ring's file | RFC 9106's 2 GiB: TheTaaJ's test machines have 512 MiB. The ring says its own parameters, so a later ring may ask for more; a file that asks for over 256 MiB or 64 passes is refused as damaged, not run |
| A wrong passphrase | Unlocking refused for a while, growing; keyd keeps serving | keyd sleeping it off: every program's sealing would wait with it, and init's watchdog would stop keyd |
| The passphrase's way in | Standard input, from a file (`keyring unlock < FILE`); the keyboard only if told `shown` | An argument: the shell writes every line it runs to the log. The keyboard by default: what the terminal shows is in the system log (keyring-test found it there), and nothing can hide it until termios (J85) |
| Names | Two: "keyring", "keyring.admin" | "keys": the keyboard's name already |

## Bugs

- **The IDL tool wrote code a field could break.** keyring's Sign request had a field named `message`. `decode` takes its input as `message`, and the field's local shadowed it, so the final length check compared the field with itself and **every Sign read as no request at all**. keycheck found it: `a sealing key does not sign` got REFUSED, not WRONG_KIND. Rust compiled it without a word. `tools/idl` now refuses a field named as its generated code's locals and parameters (`message`, `at`, `out`, `room`), any keyword of Rust or C, and a name C gives another field's length (`NAME_length`), saying why. Its test, and `protocols`' new round trip of every keyring request, would have caught it. The field is `data` now.
- **The registry had room for 32 services; keyd's two names made 34.** The last two init registers, `init.services` and `init.power`, were dropped, with one log line, `no room, or a bad name: a registration was dropped`. `service` then found nothing, and neither did the shell's `poweroff`. Now 64. keyring-test fails on that line, and the registry's line of names is 1024 bytes, not 400.
- **A manifest with two names on one `uses` line gave its program nothing, silently.** The shell reads a manifest it cannot parse as empty. keycheck's did that, and it started with no keyring. **`user/build.rs` now reads every manifest and service file as the shell and init will, and stops the build on one they would refuse**, naming the file and line.
- **A typed passphrase was in the system log** (keyring-test's check of the disk). The terminal shows what is typed, and logd keeps the terminal's lines. `keyring unlock` now refuses the keyboard unless told `shown`, and says why; the test unlocks from a file and checks that the passphrase is in neither `/var/keys` nor the log. For MaK-WSL's J85: when a program asks for no echo, the terminal should neither show it nor send it to the log.
- My own two: keycheck counted "what keycheck keeps" as 18 bytes (19); and an unlock with a wrong passphrase first would have *made* the ring with it on a fresh disk - the check's order was changed so the first unlock is the right one.

## The review

A second reader, who had not written it, reviewed the crate, keyd and the client. The constructions held: the sealing, the binding of a kept key to its kind and name, the backoff, Lock reaching keys derived from kept ones. What it found, and what was done:

- **keyd could block for ever.** If one wakeup brought a Lock and then a Make, the Make could reuse a slot Lock had just freed. The port's stale readiness for the old key was then read for the new one, and `receive` waits - on a holder who may never send. Port keys now carry the slot's generation, a stale one is passed over, and keyd makes sure a channel has something before it asks.
- **Any program given "keyring" could open, or take first, any kept key by name**: names have no owner yet. Kept keys are now made and opened on keyring.admin only. Per user and per program comes with K108.
- **Secrets moved when the key table grew**, and the old buffer was freed unwiped. The table now has room for every key from the start.
- **Argon2's work area was cleared with a plain fill before being freed**, which the compiler may drop. With one lane the last block gives the master key. Ours and the audited one now wipe it with volatile writes, the last block too.
- **A deleted ring file was taken for "no ring yet"**, and the next unlock made a new ring, leaving every kept key damaged for good. It is refused now while unlocked, or while any kept key's file is there (a test).
- Smaller fixes:
  - a channel keyd cannot listen to is not handed out;
  - kept keys are at most 200 (FULL), so `list` fits one answer;
  - a ring file may ask for 32 MiB and 12 passes at most, not 256 MiB and 64, so that an unlock ends within init's patience;
  - the client waits 30 s for an answer, not for ever;
  - an answer without a key's kind is an error, not "seal";
  - the per-message key is HKDF *keyed by the secret* over the nonce, the usual way round. The format was not yet released, so it changed now.
- Written down, not done:
  - a cap per program on keys held, which needs to know which program is asking (K108);
  - an answer a program never reads is charged to keyd, against its 4 MiB of messages. That one is for the kernel's accounting: the reader should pay.
  - A forgotten key's file put back opens again, because there is no sealed index of the live keys. That comes with the passphrase change, K108.

## How I checked it

- Host:
  - `keyring`: 14 tests with `--features audited`, ours and the audited library. They cover sealing (every byte of a seal flipped, other additional data, another key, the longest data), the construction recomputed by hand, derivation, signing, names, the ring (made, locked, a wrong passphrase, kept keys, forget), damaged and moved files (each header byte, the salt, the check, sizes, parameters keyd would not run), a disk that refuses, no random bytes, and no secret's bytes in any file written.
  - `protocols`: every keyring request round-tripped. `tools/idl`: the reserved names. `registry`: 23 tests.
- Boot, `keyring64-test` and `aarch64-keyring-test`, two boots on one disk:
  - first boot: keycheck's 44 checks;
  - second boot: the ring found and the kept key opened; keyd restarted, locked again; a typed unlock refused, an unlock from a file taken; a signing key made, its public key shown, forgotten;
  - then from the host: the ring 94 bytes, the kept key 81, the forgotten one gone, the passphrase in neither `/var/keys` nor `/var/log/system.log`.

## Not done

- **Unlocking at login, and sealing the master key to a TPM** (K182's other half): with users and login, K108, in `files-2` after MaK-WSL's `shell-1`.
- **K109, disk encryption, waits too.** Its key comes from the login (K108). A passphrase typed at boot would be shown and logged until termios hides it (J85). And the disk keyd keeps its ring on cannot be the one it unlocks. Moved behind `files-2`.
- **Changing the passphrase** (every kept key sealed again): with K108's passwords.
- **Which program may open which kept key.** Today any program given "keyring" may open any kept key by name. Per-user and per-program rings come with K108.

## What I learned

Three of the five bugs were things failing *silently* - a request that decodes as nothing, a registration dropped with a log line, a manifest read as empty. Each was found only because a test checked the end result rather than the absence of an error. All three now fail loudly, two of them at build time.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `keyring state` | `keyring: locked` |
| `keyring unlock < pass` (the file put on the run disk from the host first: `tfstool put build/run64.disk pass FILE`; `write pass ...` would put the passphrase in the log with its line) | `keyring: unlocked (a new ring, made with this passphrase)` the first time; `keyring: unlocked` after |
| `keyring unlock` | `keyring: typed here, the passphrase would be shown ...` |
| `keyring make sign mine` then `keyring public mine` | `keyring: made mine, a sign key`, then 64 hex digits |
| `keyring list` / `keyring lock` / `keyring forget mine` | `mine` / `keyring: locked` / `keyring: forgot mine` |
| `keycheck` | `[keycheck] 44 checks, all passed` (on a disk whose ring was made with keycheck's passphrase, or none) |

Automated: `cargo test --features audited` in `keyring/`; `make keyring64-test aarch64-keyring-test`.
