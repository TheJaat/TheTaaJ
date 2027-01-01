# J102: the keyring's TPM copy sealed again for an update's kernel (j102-reseal-1)

*Journal entry · TheJat-WSL, 2026-12-25. J102 (system updates), TheJat-WSL's part: sealing to the TPM again when an update changes the measured boot chain. MaK-WSL owns J102's kernel part (A/B kernel updates); nothing of it is changed here but one call at the end of `kernels try`. TheTaaJ: tpm2, keyring, idl/keyring.idl (protocol 11, generated files), user/src/bin/keyd.rs, user/src/bin/kernels.rs, user/src/bin/init.rs, user/src/keyring.rs, user/src/session.rs, keyd.service, shell.service, kernels.manifest, servicefile's tests, Makefile (`tpmupdate64-test`, EXPECT_NAMES); TheKernel: kernel64/scripts/tpm-update-test.sh.*

## Step 0: what was there

- **The rows.** J102: the packages half (`update-1`, merged) and init's rollback (`pkg-rollback-1`, merged). K107: the loader measures the kernel into PCR 9 (boot-4, entry 349). K109: the disk's key from the log-in, and fs's hold across restarts (k109key-1, entry 1122). K182: keyd's system ring sealed to PCRs 0, 7 and 9 (k182-3, entry 887), and in its own words "sealing again before an update's reboot is J102's".
- **Entry 887's Limits:** "Sealing again after an update is not automatic before the reboot: TheTaaJ has no way yet to predict the next kernel's PCR 9. The first boot after an update needs the passphrase once." After that passphrase keyd already seals the copy again to the PCRs as they are (`tpm_check_copy`).
- **What an update of the kernel is today:** `kernels try FILE` (boot-ab, entry 258) - the new kernel written to the slot that is not good, `boot.state` told to try it once; init runs `kernels good` once the system is up. That is the one moment a new kernel is known before the reboot.
- **How PCR 9 is measured** (boot-4, `verify.h`): the UEFI loader extends PCR 9 once, with SHA-256 of the kernel's file (`HashLogExtendEvent`, EV_IPL); secureboot64-test checks PCR 9 = SHA-256(32 zeros, SHA-256(kernel)) against the host's computation. The BIOS loader measures nothing: PCR 9 stays zero.
- **Branches:** `update-1`, `update-2`, `tpmd-1`, `tpm2-ports-1`, `k182-2`, `k182-3` are merged; no branch had any of this. Nothing redone.
- **The disk's key (K109)** is fs's, unlocked by the log-in, not sealed to the TPM; the TPM-sealed key is the system ring's master key (K182), which holds the keys of encrypted volumes (K184). That is what is sealed again here.

## The choice: predict the next PCRs before the reboot, keep both copies

The two standard ways:

1. **Predict and seal before the reboot** (systemd-pcrlock and `systemd-cryptenroll --tpm2-pcrs` with predicted values; BitLocker re-seals for the known boot manager): the update knows the new kernel's bytes, and so its measurement.
2. **Seal again after the first successful start** of the new version: the passphrase is asked once at that start, as now.

Chosen: **1, with the copy for the running kernel kept beside it.** Why:

- **The prediction is exact here.** PCR 9 is one measurement from zero of the kernel's file; PCRs 0 and 7 (firmware, Secure Boot's state) do not change when the kernel does. So the next start's values are PCR 0 and 7 as now, and SHA-256(zeros, SHA-256(new kernel)). No event log has to be replayed.
- **An update must not need a person at the console.** J102's point is updates that can run unattended; 2 leaves every update waiting for the passphrase at the first start, which on a machine with an encrypted volume (K184, mounted from a ring key) means the volume stays shut until someone types it.
- **A/B falls back.** The loader tries the new kernel once and goes back to the good one if it does not come up (boot-ab). So both kernels must unlock: the copy for the next start is a second file, `/var/keys/ring.tpm.next`, and the first copy is sealed again at the same moment to the PCRs as they are (the running kernel's). keyd tries the first copy, then the next one. Each is the same master key wrapped under its own random key, sealed by the TPM to its own PCR values - the same TAAJTPM1 format, read by the same strict code.
- **Nothing to lower:** the copies are sealed to exact PCR values, as before. No wider policy (PolicyOR, or PolicyAuthorize with a signing key, systemd's "signed PCR policy") was needed for two values, and neither needs a new TPM command in tpmd's list (`tpm2::allowed`): TPM2_Create with a policy digest computed here is all, as before.
- **If the prediction is wrong** (another firmware between, a PCR 9 something else extended), neither copy unseals and the passphrase unlocks the ring, after which keyd seals the first copy again (entry 887's path): what happens today. The failure is a question asked, never a ring unlocked that should not be.

## What is new

- **tpm2:** `Tpm::seal_to(secret, pcrs, values)` - sealed to PCR values given, not read (the policy digest computed here, as `seal` already did from values read); `seal` now calls it. `extended(from, digest)`, a SHA-256 PCR's extend. `next_kernel_pcr(now, kernel)`: PCR 9 at the next start - `extended(zeros, kernel)` if PCR 9 is not zero now, else zero (a start no loader measured: the next one by the same loader measures nothing either).
- **keyring:** `TPM_NEXT_FILE`, `keep_tpm_next`, `tpm_next`, `forget_tpm_next`; `forget_tpm_copy` removes both. System ring only, unlocked, as the first copy.
- **Protocol 11:** `TpmNext` (39), `kernel: bytes` (32: the new kernel's SHA-256). On keyring.admin, and on **keyring.kernels**, a fifth narrow channel that takes TpmNext (and Ping, Version) alone. keyd answers OK with "next" (a copy for the next start sealed) or "same" (the PCRs will be the same); NO_SUCH if no TPM copy is kept - sealing to the TPM stays the user's choice (`keyring tpm seal`); LOCKED while the ring is locked; LENGTH; REFUSED if no TPM answers.
- **keyd:** `tpm_next`: the first copy sealed again to the PCRs now (`tpm_seal`), then the next copy sealed to the prediction, or an older one removed when the prediction is the PCRs as they are. `tpm_unlock` tries the next start's copy when the TPM will not unseal the first (not on "no TPM", nor on the ring's own errors). The start's lines: `[keyd] unlocked by the TPM (the copy sealed for this start: PCRs 0, 7, 9 as predicted)`; TpmNext's: `[keyd] the TPM's copy sealed again for this start, and for the next: PCR 9 will be <hex>`. Handle 8, keyring.kernels.
- **`kernels try`:** after the kernel and `boot.state` are written, it sends TpmNext with the file's SHA-256 on keyring.kernels: `kernels: the keyring's TPM copy sealed for it too: its first start unlocks the ring without the passphrase`. With no copy kept it says nothing; locked or failed, it says the first start asks for the passphrase once.
- **Who may:** keyring.kernels is used by kernels.manifest, listed in the machine's shell's names (shell.service, EXPECT_NAMES) and in `taaj::session::ADMIN_ONLY`, so no user's or SSH session is given it; servicefile's tests check that only the shell uses it and only keyd holds its receiving end at handle 8. TpmNext seals the ring to a kernel of the caller's choosing: the same power as `kernels try` itself, which writes the boot partition; it reaches no key.

## Decisions

| Question | Chosen | Not chosen, and why |
|---|---|---|
| When | Before the reboot, predicted (`kernels try`) | After the first start (the passphrase once per update): unattended updates and encrypted volumes wait for a person |
| The old kernel | Its copy sealed again and kept, the new one's beside it | One copy for the new kernel alone: A/B's fallback start would ask for the passphrase |
| Two values | Two copies, each sealed to exact PCRs | PolicyOR of two digests: one file, but a new command for tpmd's list and a policy session to build; PolicyAuthorize (signed policies): needs a signing key for PCR policies and every kernel shipped with its signed prediction - more than two values need |
| Who asks | A narrow channel, keyring.kernels, for `kernels` | keyring.admin for `kernels`: every kept key and VolumeKey's bytes for a program that needs one request |
| A BIOS start | PCR 9 zero now, zero next; the next copy removed ("same") | Predicting a measurement the BIOS loader does not make |

## Bugs

None found in what was there. Found in this work:

1. **keyd was not started at all: init had no `keyring.kernels.in`.**
   - **Evidence:** the first tpmupdate64-test boot: `[init] keyd.service: keyring.kernels.in is no handle init has - not started`, then `keyring: keyd did not answer` for every keyring command, and `[registry] kernels asked for "keyring.kernels": nothing is registered under that name`. (Before that run, the test's disk was too small for a second kernel: `put: no free blocks`; it is now 20480 blocks.)
   - **Cause:** a service's grant names one of init's channels; a new narrow channel needs its pair made in init (as `keyring.bluetooth`'s in bt-keyring-1), and keyd.service's grant alone is refused whole - so keyd, and the ring with it, did not start.
   - **Fix:** init makes `keyring.kernels.in`/`.out` beside the other keyring channels (the named list 199 to 201).
   - **Proof:** the boots below.
2. **`kernels try` on a machine with a locked ring and no TPM copy would have said "the keyring is locked"** (ab64-test's machine): keyd checked the ring's lock before whether a copy is kept. Now NO_SUCH comes first, and `kernels` says nothing.

## Tests

- **Host:** `cd tpm2 && cargo test --release`: 18 passed, against swtpm (installed here): the new `an_extend_is_computed_here_as_the_tpm_does_it` (PCR 16 extended in swtpm, read back, equal to `extended`), `sealed_to_the_pcrs_predicted_it_unseals_after_the_measurement` (sealed to PCR 16 predicted: refused before the measurement, unsealed after it, the copy for the PCRs before refused after; a value count that does not match refused), `the_next_kernels_pcr_9_is_predicted_as_the_loader_measures`. `cd keyring && cargo test --release`: the new `the_next_starts_copy_is_kept_beside_and_unlocks_alone`, and all the others. `cd protocols && cargo test --release`: 51 (TpmNext round trip, version 11, op 39). `cd servicefile && cargo test --release`: 54.
- **Hand mutants**, each run against those tests: next_kernel_pcr ignoring an unmeasured start; extending from PCR 9's value instead of zeros; the extend's order swapped; `seal_to` without its count check; `seal_to` sealing to the PCRs as read; the next copy written over the first, read from the first; `forget_tpm_copy` leaving the next copy; the next copy kept for a user's ring: **9 of 9 killed**.
- **Boots** (KVM, 2026-12-25):
  - **tpmupdate64-test passed** (after the two fixes in Bugs). Seal boot: `measured the kernel into the TPM: PCR 9 is 1c92eba3...` (the host's SHA-256(zeros, SHA-256(kernel.elf))); `[keyd] the TPM's copy sealed again for this start, and for the next: PCR 9 will be 41fbc5b2...4f53033e1e2071f7e0a883c2bc1b6f34` - the host's value for kernel2.elf; `kernels: the keyring's TPM copy sealed for it too: its first start unlocks the ring without the passphrase`. Next boot: the loader tried B and said `PCR 9 is 41fbc5b2...` - the prediction; `[keyd] unlocked by the TPM (the copy sealed for this start: PCRs 0, 7, 9 as predicted)`; `[kernels] kernel B came up`. Unforeseen boot: `PCR 9 is 484c4abe...` (kernel3); `[keyd] the TPM would not unseal the ring's copy (at the start: the TPM refused: ...)`, the ring locked, the passphrase unlocked it and keyd sealed the copy again. The passphrase in no log.
  - **keyringtpm64-test passed** (the BIOS path of entry 887, four boots, unchanged).
  - **ab64-test passed**: `kernels try` on a machine with no TPM copy says only what it said before.
  - **boot64-test passed** (EXPECT_NAMES with keyring.kernels; keyd started with its new handle).
  - **A mutant booted:** keyd's `tpm_unlock` not trying the next start's copy - tpmupdate64-test with it **failed** at the update's first start (`FAIL: keyd did not unlock the ring at the update's first start: [keyd] the TPM would not unseal the ring's copy ...`): killed. keyd restored and rebuilt after it.

## Left

- **`tpmupdate64-test` is not in TEST64_PARTS:** adding a part is MaK-WSL's yes (as for keyringtpm64-test, entry 887).
- **A firmware or Secure Boot update** changes PCR 0 or 7, which nothing here can predict: the passphrase once, then sealed again (entry 887's path). A firmware update tool would need its own prediction.
- **`keyring tpm next FILE`** by hand is not in the `keyring` program (keyring.admin takes TpmNext, so a later line there is enough) - every kernel update today goes through `kernels try`.
- **AArch64's loader** measures `\kernel\Image` the same way, but AArch64 has no A/B and no `kernels try` yet (boot-4): when it does, the same call applies.

## The goals

An update that changes the kernel does not ask for the passphrase at its first start, and a start that falls back to the old kernel does not either; the TPM still unseals the ring only for kernels the machine itself put in place.

## Testing note

- `cd tpm2 && cargo test --release` (with swtpm: the sealing tests are skipped without it), `cd keyring && cargo test --release`, `cd protocols && cargo test --release`, `cd servicefile && cargo test --release`.
- `make tpmupdate64-test` (swtpm and OVMF_CODE_4M.fd): three UEFI boots - sealed and `kernels try boot/kernel2.elf` (keyd's predicted PCR 9 must be the host's); the update's start unlocked by the TPM with no passphrase, PCR 9 as predicted; a kernel nobody sealed for refused.
- `make keyringtpm64-test` (the BIOS path, unchanged), `make ab64-test` (`kernels try` with no TPM copy: no new line), `make boot64-test` (EXPECT_NAMES with keyring.kernels).
- By hand on a PC with a TPM: `keyring tpm seal`, `kernels try boot/kernel.elf` (a new build), reboot: no passphrase asked.
