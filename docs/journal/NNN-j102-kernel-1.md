# J102: an update's kernel measured before the switch, the A/B fallback and the TPM's copies kept in step (j102-kernel-1)

*Journal entry · TheJat-WSL, 2026-12-25. J102 (system updates), the kernel's part: handed over by MaK-WSL (mail 583: "J102: the kernel's part of an update and re-sealing to the TPM"), claimed as `j102-kernel-1`. On `j102-reseal-1` (unmerged), with main merged in (nothing to merge: j102-reseal-1 was on main's tip, TheKernel's too). TheTaaJ: taajfs (`boot_state`, new), tpm2, user/src/keyring.rs, user/src/bin/kernels.rs, user/src/bin/keyd.rs, user/src/bin/init.rs (one line), docs/protocols/keyring.md, documentation/02-booting.md; TheKernel: kernel64/scripts/tpm-update-test.sh.*

## Step 0: what was there

- **The row.** J102: "the kernel (through Era 21's A/B), libc and the services as packages; the previous version kept until the new one has run". Done: the packages half (`update-1`, entry 799), the snapshot and record (`update-2`, entry 850), init's automatic rollback of a set that never came up (`pkg-rollback-1`, entry 849, MaK-WSL). K132's A/B (`boot-ab`, entry 258; BIOS `boot-3`, entry 316): `kernels try FILE`, `boot.state`, init's `kernels good`.
- **j102-reseal-1** (TheTaaJ 93e4dacb5 and 7316e314b, TheKernel 20cb76f; pushed, unmerged): `kernels try` asks keyd (keyring.kernels, TpmNext) to seal the ring's TPM copy again for this start and a second copy for the PCR 9 the loader will measure; `tpmupdate64-test`. Its "Left": a firmware update's PCRs 0/7; `keyring tpm next` by hand; AArch64 has no A/B.
- **MaK-WSL's notes.** M3 list (mail 431): "J102's kernel part, M"; mail 583 handed it over with "the kernel's part of an update and re-sealing to the TPM". No branch of MaK-WSL's has any of it (`git branch -r | grep -i j102`: only j102-reseal-1).
- **pkg-rollback-1's "Not done":** "The kernel's A/B mark and the packages' mark are two files with one rule." Both already fall back in the same failed start: the loader goes back to the good kernel and pkgboot puts the kept set back (they need no new link for that).
- **My other unmerged branches touching J102:** `j100-updater-1`/`-2` change pkg.rs, pkgboot.rs and pkg::switch heavily. So nothing here touches pkg or pkgboot.
- **What was missing for the kernel itself**, found by reading kernels.rs, keyd.rs and the loaders:
  1. `kernels try` predicted from the bytes in its own memory, and wrote `boot.state` *before* asking keyd: a seal that failed or was wrong still left the kernel put up, and nothing checked what keyd sealed to.
  2. No way back to the kernel before once an update's kernel has come up and been marked good: it is still in the other slot, but only `kernels try FILE` with a file could put a kernel up.
  3. **A start that fell back cannot be told from boot.state:** a loader that gives up on a try (no tries left, or not signed under Secure Boot) writes `try=-` before it boots the good kernel (uefi/main.c lines 658-671 and 709-718, stage2/fat.c line 399). So the copy keyd sealed for the failed kernel's start stayed, and that kernel - which never came up - kept unlocking the ring for as long as it sat in its slot.

## The design

An update's kernel goes up in this order (`kernels try [--sealed] FILE`):

1. FILE checked (an x86_64 ELF64), copied to the slot that is not good (as before: `new.elf`, renamed), its `.sig` with it; the partition flushed.
2. **Measured from the partition:** the partition mounted again and the slot's file read back and hashed, a MiB at a time. These are the bytes the loader hashes into PCR 9. If they are not FILE's (SHA-256 compared), it is refused.
3. **Sealed for that measurement:** keyd's TpmNext. keyd's answer now carries the PCR 9 it sealed to; `kernels` computes the loader's PCR 9 itself (`tpm2::loader_pcr9`: SHA-256(zeros, SHA-256(file))) and compares (`tpm2::sealed_for_kernel`). A copy sealed to another value is refused always: the first start would ask for the passphrase, and the copy names a kernel that is not the one in place. A copy that could not be sealed (locked ring, no TPM answering) is said, and with `--sealed` refused: an unattended update must not reboot into a start that waits for a passphrase.
4. **Only then the switch:** `\kernel\tried` (the slot, "b\n") and `boot.state` (`try=b left=1`), flushed.

A refusal flushes what was written and leaves `boot.state` trying nothing: the good kernel boots.

**`kernels back [--sealed]`**: the other slot's kernel, the one before, put up to be tried once again by steps 2-4 (measured, sealed for, checked). The A/B fallback still applies: if it does not come up, the good one comes back. For an update's kernel that came up, was marked good, and is found wanting later.

**`\kernel\tried` and the fallback.** `kernels good SLOT` (init, at "up") reads both files (`taajfs::boot_state::State::at_start`):
- the slot tried came up: it becomes good, `tried` goes (as before, plus the file);
- the good slot, and `tried` names the other one while `boot.state` no longer tries it: **the loader gave up on it.** `kernels` says so, measures the running kernel from the partition and sends TpmNext with that measurement. keyd computes the next start's PCRs = this start's, and lets go of the copy for the next start: `[keyd] the next start's PCRs are this start's: the copy sealed for another kernel's start let go`. `tried` goes;
- `tried` naming the running kernel (a start that came up, cut before removing it): removed silently;
- `tried` naming a slot still being tried (put up during this start): nothing.

`kernels` gets keyring.kernels in the namespace init gives it (init.rs: `["boot.disk", "keyring.kernels"]`); the shell's `kernels` already had it.

**keyd's TpmNext** (protocol 11, unreleased, so the same version): the answer is "next" + the 32-byte PCR 9 sealed to, or "same". When the PCRs are the same, the copy for the next start is let go even while the ring is locked (removing a file needs no key; the first copy is sealed again only when unlocked). LOCKED is answered only when a copy has to be sealed. Before, a locked ring answered LOCKED in both cases.

## Decisions

| Question | Chosen | Not chosen, and why |
|---|---|---|
| What is measured | The slot's file read back from the partition, after a flush and a fresh mount | The bytes in `kernels`' memory (j102-reseal-1): a write that went wrong would be sealed for and put up |
| Who predicts PCR 9 | Both: keyd from its PCRs (as before), `kernels` from the partition's bytes; they must agree | Only keyd: nothing checked a wrong prediction - the update's first start would ask for the passphrase, found only after the reboot |
| When the switch is | After the seal and the check | Before (j102-reseal-1): a failed or wrong seal still left the try in place |
| A seal that failed | Said; refused with `--sealed` | Refused always: a machine whose ring is locked at update time could never update its kernel without unlocking first; a person at the console can type the passphrase once |
| How a fallback is known | `\kernel\tried`, TheTaaJ's own file, which no loader writes | A field in boot.state (both loaders rewrite all 32 bytes from AbFormat, so a field of TheTaaJ's would be gone); a `fellback=` on the command line (the loaders are MaK-WSL's boot lane, in the bootloader repo); keyd guessing from which copy unsealed (a menu start of the old kernel by hand would look the same, and let go of the good kernel's copy) |
| How keyd is told | TpmNext with the running kernel's measurement ("the next start is this one's") | A new request: an IDL change, abi.lock and generated files, for what TpmNext's "same" path already does |
| Where boot.state's logic lives | `taajfs::boot_state`, host-tested | In kernels.rs (no host tests for no_std programs); a new crate (the workspace's exclude list, Cargo.lock) |
| The kernel as a package (`pkg update` calling `kernels try`) | Not here | pkg.rs and pkgboot.rs are being rewritten by `j100-updater-1/2` (unmerged): see Not done |

## Bugs

None found in what was there that a test showed failing. One gap, found by reading, fixed here:

1. **A kernel that never came up kept unlocking the ring.**
   - **Evidence:** uefi/main.c writes `Next.Try = '-'` when it gives up on a try (lines 668 and 713), so at that start boot.state reads `good=a try=- left=0`, the same as a start with nothing tried. `kernels good` did nothing, and `/var/keys/ring.tpm.next`, sealed for the failed kernel's PCR 9, stayed.
   - **Fix:** `\kernel\tried`; `kernels good` lets go of the copy at that start (above).
   - **Proof:** tpmupdate64-test's fifth and sixth boots: after the fallback, putting the failed kernel up by hand, its start is refused by the TPM (the passphrase is asked). With the fix taken out (mutant B3 below) the sixth boot unlocks.

Found while testing, in the test only (tpm-update-test.sh, from j102-reseal-1):

2. **The loader's lines reach the log twice and can interleave**, so a check anchored at the line's start misses them at random.
   - **Evidence:** the fifth boot's first run: `kernel B was tried and not marked good: beTaaJBoot (UEFI)`; and the final run after the mutants failed its first boot with `the loader's PCR 9 is "", not SHA-256(zeros, SHA-256(kernel.elf))`, the log holding `   measured the kernel into the TPM: PCR 9 is  measured the kernel into the TPM: PCR 9 is 334244a3...` on one line.
   - **Cause:** the firmware's console and COM1 both go to the log; `pcr9()` wanted `^  measured` (two spaces) and `head -1`.
   - **Fix:** `pcr9()` takes the first whole value after `PCR 9 is ` anywhere on a line; every check of a loader line is unanchored.
   - **Proof:** tpmupdate64-test passed again after it (below).

## Tests

- **Host:**
  - `cd taajfs && cargo test --release --lib boot_state`: 7 new tests, all pass - the state read back as the loaders write it, a try in the slot that is not good, `back` (refused while the other kernel is being tried, allowed after a failed try), a start of the tried kernel making it good, a start after the loader gave up told by `tried` (and a stale or pending `tried` not taken for one), a kernel booted by name, `tried`'s format.
  - `cd tpm2 && cargo test --release`: 19 pass (against swtpm), one new: `kernels_checks_keyds_seal_against_the_bytes_on_the_partition`.
  - `cd keyring` (39), `cd protocols` (51), `cd servicefile` (54 and 5) `&& cargo test --release`: unchanged crates; run again, pass. `cd taajfs && cargo test --release --lib`: 421 pass.
- **Hand mutants on the host**, each applied alone and restored: FellBack without the "no longer tried" condition; FellBack for the running slot; CameUp only with tries left; a kernel booted by name not Neither; `back` never refusing; `back` refusing after a failed try; `other()` always B; `tried()` with no tries; `parse_tried` taking any tail; `untried()` keeping the try; `sealed_for_kernel` accepting the bare hash; `loader_pcr9` extending in the wrong order: **12 of 12 killed** (the first ten by `boot_state`'s tests, the last two by tpm2's).
- **Boots** (KVM, 2026-12-25):
  - **tpmupdate64-test passed** - six UEFI boots with swtpm now:
    - seal: `kernels: the keyring's TPM copy sealed for it too (PCR 9 eec58614...d825, as computed here from the bytes on the EFI system partition)`, keyd's `PCR 9 will be eec58614...` - the host's SHA-256(zeros, SHA-256(kernel2.elf)); `\kernel\tried` names B;
    - next: the loader's PCR 9 `eec58614...`, keyd unlocked by the copy for this start, B marked good; `kernels back`: `kernel A (14160 KiB), the kernel before kernel B, is tried again at the next start`, sealed for `334244a3...` (A's, the host's value), boot.state `good=b try=a left=1`;
    - back: the loader tried A, PCR 9 `334244a3...`, unlocked by the TPM with no passphrase, A marked good; `kernels try boot/kernel2.elf` again;
    - cut: QEMU quit as soon as the loader said it tries B; boot.state `good=a try=b left=0`, no `[kernels]` line;
    - fallback: `kernel B was tried and not marked good: booting kernel A` (the loader), `[keyd] unlocked by the TPM (PCRs 0, 7, 9 as when it was sealed)`, `[kernels] kernel B was tried and did not come up: kernel A stays the good one`, `[keyd] the next start's PCRs are this start's: the copy sealed for another kernel's start let go`, `\kernel\tried` gone;
    - unforeseen: B put up by hand by the host, PCR 9 `eec58614...`: `[keyd] the TPM would not unseal the ring's copy`, the ring locked, the passphrase unlocks it. The passphrase in no log.
    - passed twice: before the mutants, and on the final image after them with the pattern fix (bug 2).
  - **ab64-test passed** (`kernels try` with no TPM copy, the A/B fallbacks of UEFI and BIOS: no new line said, `\kernel\tried` beside boot.state harmless).
  - **keyringtpm64-test passed** (the BIOS path of entry 887: four boots).
  - **tpm64-test passed.**
  - **boot64-test passed** (init's namespace for `kernels` with keyring.kernels; the leak check).
  - **quickboot64-test passed.**

- **Boot mutants** (each built into the image alone, tpmupdate64-test run, then restored and rebuilt):
  - **B1, keyd predicts the wrong PCR 9** (`next[2] = extended(now[2], kernel)`, extending from this start's PCR as a TPM would, instead of from zeros as the loader does): `kernels: keyd sealed the keyring's TPM copy for PCR 9 6e8d03d6..., but the loader will measure 0db5910d... for the bytes on the EFI system partition: not put up to be tried`, exit 1; boot.state on the host after: `good=a try=- left=0`, no `\kernel\tried`. The test failed at its first boot: **killed** - the refusal is what was wanted.
  - **B2, the seal skipped** (`kernels` acting as if no TPM copy were kept), with the first boot's seal checks taken out of a copy of the script so that it reboots: the update's start measured `c638a7ff...` and `[keyd] the TPM would not unseal the ring's copy (at the start: the TPM refused: the PCRs are not what they were when it was sealed): the passphrase unlocks it`; the test failed at its second boot (`keyd did not unlock the ring at the update's first start`): **killed** - without the seal before the reboot the next start cannot unseal.
  - **B3, the copy not let go at a fallback** (`kernels good` says the try failed but does not ask keyd), with the fifth boot's two let-go checks taken out of a copy of the script: the sixth boot - the failed kernel put up by hand - **was unlocked by the TPM**, and the test failed there (`keyd unlocked with the kernel whose copy was let go`): **killed**. This is the gap in Bugs, shown.

## Not done

- **The kernel as a package.** `pkg update` does not yet carry a kernel: a package holding `kernel/kernel.elf` would be put up by `pkg update` calling `kernels try --sealed` (pkg's namespace would need boot.disk and keyring.kernels, or pkg starting `kernels`), and `pkg rollback` calling `kernels back`. Not here because pkg.rs and pkgboot.rs are being rewritten on `j100-updater-1`/`-2`, unmerged; it should go on top of them.
- **A start that came up, then failed in pkgboot's 15 s grace**: the kernel is already marked good at "up", the packages are rolled back at the next start - a new kernel with the old set. Closing it needs init's "up" for the kernel moved after the grace, or pkgboot telling `kernels back`: init's and pkgboot's, both in MaK-WSL's review.
- **A firmware or Secure Boot update** (PCRs 0, 7): as in j102-reseal-1, not predicted.
- **The BIOS loader** writes `try=-` on a fallback too (stage2/fat.c); `\kernel\tried` handles it the same, but no BIOS boot test has a TPM (keyringtpm64-test's BIOS path measures nothing into PCR 9, so TpmNext answers "same" there).
- **AArch64**: no A/B yet (j102-reseal-1's note stands).

## Testing note

- `cd taajfs && cargo test --release --lib boot_state`, `cd tpm2 && cargo test --release` (with swtpm), `cd keyring && cargo test --release`, `cd protocols && cargo test --release`, `cd servicefile && cargo test --release`.
- `make tpmupdate64-test` (swtpm and OVMF_CODE_4M.fd): six UEFI boots - seal and `kernels try`; the update's start, then `kernels back`; the kernel before tried again, then `kernels try` once more; a start cut off at the loader's "trying kernel B"; the fallback start letting go of B's copy; B put up by hand and refused by the TPM. The fourth boot needs `nc -U -N` (QEMU's monitor).
- `make ab64-test` (`kernels try` with no TPM copy: no new line), `make keyringtpm64-test`, `make tpm64-test`, `make boot64-test`, `make quickboot64-test`.
- By hand on a PC with a TPM: `keyring tpm seal`, `kernels try --sealed boot/kernel.elf` (a new build), reboot: no passphrase; then `kernels back`, reboot: the old kernel, no passphrase.
