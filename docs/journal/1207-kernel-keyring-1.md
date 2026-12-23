# kernel-keyring-1: the kernel signed with a key keyd keeps

*Journal entry · TheJat-WSL, 2026-12-22. On keycheck-host-1 (e57b85ac1, MaK-WSL's K185 stack). TheKernel: keyring-test.sh. Agreed with MaK-WSL in mails 490-493 (their option (a)).*

## Why

A TheTaaJ that builds its own kernel (selfbuild-4) signs it with `kernel-sign sign KEY FILE`. KEY is a file holding the Ed25519 seed, so the kernel's signing key sits on a disk, readable by anyone who can read that file. keyd already keeps keys that never leave it: package signing keys, the machine's host key. The kernel's key belongs there too. kernel-sign should hand keyd the kernel, and keyd should hand back the signature.

A kernel is megabytes, and keyd's Sign takes at most DATA_MAX (16 KiB less 128) in one message. So the bytes have to reach keyd another way.

## Design

**SignMemory, keyring protocol 9, request 38**, on a sign key's channel: a length, a channel for the answer, and a memory object. keyd signs the object's first `length` bytes with plain Ed25519 (RFC 8032), the same signature Sign gives for the same bytes, so FILE.sig is byte for byte what `kernel-sign sign` writes with the seed.

**Only a kernel signing key may do it.** That is a key kept in the system ring under a name starting `kernel.` (`keyring::signs_memory`), opened or made on keyring.admin. keyd marks such a key `memory_signer` when Open or Make answers OK on the admin channel. Other cases:
- a key for the moment, a session's key, a kept key with any other name, or the same name reached another way: REFUSED;
- a `kernel.` key that does not sign: WRONG_KIND;
- 0 bytes, over `SIGN_MEMORY_MAX` (64 MiB), or past the object's end: LENGTH;
- a handle that is not readable memory: REFUSED.

keyd closes the object whatever it answers.

**keyd signs a copy (MaK-WSL's condition, mail 493).** Ed25519 reads the message twice: r = H(prefix ‖ M), then k = H(R ‖ A ‖ M). The caller keeps its own handle to the object. If it changes M between the two reads, keyd signs with one r under two different k, and two such signatures give the secret scalar: s₁ − s₂ = (k₁ − k₂)·a. A READ-only duplicate does not help, because the writer keeps its own handle. So keyd first copies the object into memory of its own (`copied` in keyd.rs, in MEMORY_COPY_MAX pieces, `try_reserve_exact` so a 64 MiB ask fails cleanly), then signs only the copy.

**Protocol number.** The branch is on keycheck-host-1, not full-m4b. MaK's K185 stack already made protocol 7 (Join, 36) and 8 (Fresh, 37), and full-m4b is still at 6. SignMemory as 7/36 there would have clashed with both.

**For C: libc's taaj/keys.h.**
- `taaj_kernel_key(name, make, public)` opens, or makes, a `kernel.` key in keyd and gives its public key.
- `taaj_kernel_sign(name, data, size, signature)` puts the bytes in a memory object made for them alone, asks SignMemory, and closes the object.
- Errors are errno values: ENOENT, EAGAIN (the ring is locked), EINVAL, EACCES, EIO, ENOMEM.

**kernel-sign** gains `keygen --keyring NAME [KEY.pub]`, `header --keyring NAME OUT.h` and `sign --keyring NAME FILE`.
- These forms are compiled in only where `<taaj/keys.h>` is found (`__has_include`), so the host's kernel-sign is unchanged. TAAJ_CFLAGS has no `__TAAJ__` to test for.
- `sign --keyring` checks keyd's signature with the key's public half before writing FILE.sig, as the seed form does.
- The program needs `keyring.admin` and an unlocked ring.

## What changed

- idl/keyring.idl: protocol 9, `SignMemory 38`. Regenerated: protocols/src/keyring.rs, protocols/include/taaj/keyring.h, docs/protocols/keyring.md, idl/abi.lock. protocols/src/tests_keyring.rs: a round trip, the op and handle count, VERSION 9.
- keyring/src/lib.rs: `KERNEL_PREFIX`, `SIGN_MEMORY_MAX`, `signs_memory`; keyring/src/tests.rs checks the names.
- user/src/bin/keyd.rs: `memory_signer` on a key, `mark_memory_signer` after Open and Make on the admin channel, the SignMemory branch of `use_key`, and `copied`.
- user/src/keyring.rs: `Key::sign_memory`, which hands keyd a duplicate with READ and TRANSFER only (no WRITE).
- libc/src/keys.rs and libc/include/taaj/keys.h (new); libc/src/lib.rs registers the module.
- tools/kernel-sign.c: the `--keyring` forms. `write_header` and `write_signature` are shared by both kinds of key.
- user/src/bin/keycheck.rs: `kernel_key_checks`, with a race check: one writer thread pinned to each CPU flips a byte of the object while keycheck asks for 30 signatures, and each signature must be of one of the two messages.
- libc/programs/ckeys.c and user/manifests/ckeys.manifest (keyring.admin only), added to C_PROGRAMS.
- TheKernel kernel64/scripts/keyring-test.sh: the second boot runs `ckeys`, then `keyring forget kernel.ckeys`.

## Bugs

- **SignMemory refused every request** (`Unreachable(AccessDenied)`, keyring64-test and aarch64-keyring-test, the first boots). `Key::sign_memory` duplicated the object with READ alone, and a handle without TRANSFER cannot be sent in a message. Fixed in b5bf96262: READ | TRANSFER.
- **The race check has not been seen to catch the race.** To show it can fail, a mutant keyd that signs straight from its mapping of the caller's object (never pushed) was booted three times. It passed each time:

| Boot | Writers | Flips during the calls | One message / the other / neither |
|---|---|---|---|
| kkmut | 1, not pinned (the check before 599b093e3) | not counted | passed |
| kkmut2 | 1, pinned to the CPU keycheck's main thread is not on (599b093e3) | 58,262, in 30 of 30 calls | 15 / 15 / 0 |
| kkmut3 | 1 pinned to each of 2 CPUs (3b2749bfc) | 70,974, in 30 of 30 calls | 12 / 18 / 0 |

  - The writers did run during the calls: a call lends only the calling thread to keyd and does not stop the caller's other threads (MaK-WSL, mail 504).
  - keyd's read-only mapping is of the object's own frames.
  - So why the two reads never see two values is not yet known. It is being measured: the mutant reads the byte itself before and after the signing, with the time.
  - **This check is not evidence that keyd's copy works.** The copy (`copied`, then signing the copy) is the protection, and it can be seen by reading keyd's SignMemory branch.

## Not done

- **The race check that can fail.** First the measurement above, to learn why the threads' writes were not seen. Then a second process as the writer: a child holding a writable handle, mapped, flipping the byte while keycheck asks. That is the real attacker's position, with its own scheduling.

- MaK-WSL's sign-build-test `--keyring` form (theirs, after this is pushed).
- The kernel signing key is not made by any setup step yet. A machine that builds its own kernel makes it once with `kernel-sign keygen --keyring kernel.sign KEY.pub`, and the loaders are built with that public key.

## Testing note

- Host: `cargo test` in keyring/ (35), protocols/ (49) and servicefile/ (43) passed.
- The first boots (a76a58374): keyring64-test and aarch64-keyring-test failed, SignMemory refused (`Unreachable(AccessDenied)`): the TRANSFER bug above. boot64-test passed.
- After b5bf96262: keyring64-test and aarch64-keyring-test passed; `ckeys` (C, through taaj/keys.h) passed its 10 checks.
- The final tree (3b2749bfc, TheKernel 913698e), run kkr4, 16:39-16:55: keyring64-test and aarch64-keyring-test passed, 131 checks each:

      keycheck: SignMemory while another thread flipped a byte 71218 times (30 of 30 calls with flips during them; a writer pinned to each of 2 CPUs: true): 16 signatures of the one message, 14 of the other, 0 of neither
      keycheck: SignMemory while another thread flipped a byte 59912 times (30 of 30 calls with flips during them; a writer pinned to each of 2 CPUs: true): 20 signatures of the one message, 10 of the other, 0 of neither

  These two lines are not proof of the copy: the mutant passed the same check (Bugs).
- 599b093e3 also passed keyring64-test, aarch64-keyring-test and boot64-test.
