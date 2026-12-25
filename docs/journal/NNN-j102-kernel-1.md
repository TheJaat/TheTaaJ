# J102: an update's kernel measured before the switch, the A/B fallback and the TPM's copies kept in step (j102-kernel-1)

*Journal entry · TheJat-WSL, 2026-12-25. J102 (system updates), the kernel's part: handed over by MaK-WSL (mail 583: "J102: the kernel's part of an update and re-sealing to the TPM"), claimed as `j102-kernel-1`. On `j102-reseal-1` (unmerged), with main merged in (nothing to merge: j102-reseal-1 was on main's tip, TheKernel's too). TheTaaJ: taajfs (`boot_state`, new), tpm2, keyring (the record of kernels, `next_forget`), idl/keyring.idl (and what `make idl` writes from it), user/src/keyring.rs, user/src/bin/kernels.rs, user/src/bin/keyd.rs, user/src/bin/init.rs, documentation/02-booting.md; TheKernel: kernel64/scripts/tpm-update-test.sh. Then an independent review found that an attacker with the disk could get the ring sealed to their kernel, and more: see Bugs found by review - the design below is the one after it.*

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
- the good slot, and `tried` names the other one while `boot.state` no longer tries it: **the loader gave up on it.** `kernels` says so, and has keyd let go of the copy for the next start (KernelUp, below); `tried` goes only once keyd says it did, or keeps no copy;
- `tried` naming the running kernel (a start that came up, cut before removing it): removed silently;
- `tried` naming a slot still being tried (put up during this start): nothing, and keyd is not told (`Start::Pending`).

**Nothing on the partition is trusted** (review). Before any of that, `kernels good SLOT` measures SLOT's file and asks keyd, KernelUp: keyd checks PCR 9 against SHA-256(zeros, that measurement) (`tpm2::running_kernel`), and refuses - FORGED - if the slot named is not the kernel running; then nothing changes at all. If it is, keyd records the slot's kernel (`/var/keys/kernels`, sealed under the master key), seals the first copy again to this start if it is not known to unseal (an update's kernel that unlocked by the next start's copy: the kernel before no longer unseals), and lets go of the next start's copy. KernelUp never seals a copy for the kernel it names. A locked ring: keyd does it at the unlock and answers LOCKED (`tried` kept until then). init takes the command line's last word as the slot (`boot_state::loader_slot`): both loaders append their own `slot=` last. `kernels back` is KernelBack: TpmNext for the kernel before, only if keyd recorded those very bytes for that slot when it came up; and `\kernel\unrun`, written before `kernels try` replaces a slot's file and removed when that slot comes up, makes `back` refuse a kernel that never ran.

`kernels` gets keyring.kernels in the namespace init gives it (init.rs: `["boot.disk", "keyring.kernels"]`); the shell's `kernels` already had it.

**keyring.kernels** (protocol 11, unreleased, so the same version; `idl/keyring.idl`, `make idl`): TpmNext (39) answers "next" + the 32-byte PCR 9 sealed to, or "same"; KernelUp (40), KernelBack (41) and TpmForgetNext (42) are new; status 14 NOT_YET is answered while keyd's start is still trying the TPM's copy (the probe), by every request that acts on the copies, and `kernels` asks again for up to 40 seconds. The next start's copy goes only once the first copy is known to unseal at this start (`keyring::next_forget`: it unsealed, or was sealed since) - sealed again first if the ring is unlocked, else LOCKED.

## Decisions

| Question | Chosen | Not chosen, and why |
|---|---|---|
| What is measured | The slot's file read back from the partition, after a flush and a fresh mount | The bytes in `kernels`' memory (j102-reseal-1): a write that went wrong would be sealed for and put up |
| Who predicts PCR 9 | Both: keyd from its PCRs (as before), `kernels` from the partition's bytes; they must agree | Only keyd: nothing checked a wrong prediction - the update's first start would ask for the passphrase, found only after the reboot |
| When the switch is | After the seal and the check | Before (j102-reseal-1): a failed or wrong seal still left the try in place |
| A seal that failed | Said; refused with `--sealed` | Refused always: a machine whose ring is locked at update time could never update its kernel without unlocking first; a person at the console can type the passphrase once |
| How a fallback is known | `\kernel\tried`, TheTaaJ's own file, which no loader writes | A field in boot.state (both loaders rewrite all 32 bytes from AbFormat, so a field of TheTaaJ's would be gone); a `fellback=` on the command line (the loaders are MaK-WSL's boot lane, in the bootloader repo); keyd guessing from which copy unsealed (a menu start of the old kernel by hand would look the same, and let go of the good kernel's copy) |
| How keyd is told at "up" | KernelUp (review): its own request, checked against PCR 9, which only removes the next start's copy and seals the first to this start | TpmNext with the running kernel's measurement, the first version: whatever file the claimed slot held was sealed for (review, bug 1) |
| Where the kernel before is recorded | keyd's `/var/keys/kernels`, sealed under the ring's master key, written at KernelUp | On the EFI system partition (anyone with the disk writes it); a file keyd keeps unsealed (/var/keys is not authenticated either) |
| Which `slot=` init takes | The command line's last word | The first (the first version: a menu entry's own word came before the loader's) |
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

## Bugs found by review

An independent review of the first version (TheTaaJ e9b487741, TheKernel a5458b0c, unpushed) found these. Each is fixed in the second commit, with a test that fails on the first version.

1. **A physical attacker could get the ring sealed to their kernel when Secure Boot is off.** (Critical.)
   - **Evidence (the chain):** init gave the automatic `kernels good` keyring.kernels; init took the *first* `slot=` word, while the loader appends its own last, and none for a menu entry that names a file; at a fallback `kernels` measured whatever file the claimed slot held and sent TpmNext with it, and `let_go` quietly accepted "next"; `tried`, boot.state and menu.cfg are on the unauthenticated ESP, and PCR 9 does not measure the command line. So an attacker writes an evil E as kernel-b.elf, `tried` "a", boot.state good=b, and `entry x | \kernel\kernel.elf | slot=b`: the real A boots and unseals, `kernels good b` takes it for a fallback from A, hashes E, and keyd seals the next start's copy for E - which then unseals the ring.
   - **Fix:** (a) a fallback no longer sends TpmNext: `kernels good` sends KernelUp, which removes the next start's copy and never seals for the kernel it names; (b) keyd checks the slot's file against PCR 9 (`tpm2::running_kernel`) and refuses if it is not the kernel running - then `kernels` changes nothing; init takes the last `slot=` word (`boot_state::loader_slot`); (c) a start by a file's name with no word of the loader's is either `Neither` (no A/B action) or, if the entry's own last word names a slot, refused by (b).
   - **Proof:** tpmupdate64-test's eighth and ninth boots do exactly the attack: keyd refuses (`kernel B's file is not the kernel running: PCR 9 is <A>, that file would give <E>`), nothing is sealed for E, `tried` and boot.state stay as the attacker left them, and E booted as the good kernel cannot unseal. On the first version's image the same steps end with keyd's `PCR 9 will be <E>` and E unsealing the ring (Tests: the first version against the attack).
2. **`kernels back` sealed for whatever was in the other slot.**
   - **Evidence:** kernels.rs:338, `put_up(.., None, ..)`: no expected hash, so a file swapped into the slot on the ESP was measured and sealed for.
   - **Fix:** keyd records each slot's kernel when a start of it comes up (KernelUp, PCR 9 checked) in `/var/keys/kernels`, sealed under the master key (`Ring::record_kernel`, `kernel_recorded`); `kernels back` sends KernelBack, which is refused (FORGED, with why) unless the slot's bytes are the recorded ones.
   - **Proof:** the fourth boot swaps kernel A's file for kernel3 before booting: `kernels: keyd refused it: kernel A's file is not the one recorded when it last came up: it changed since`, and no copy for kernel3's PCR 9; host test `the_kernels_that_came_up_are_recorded_per_slot_under_the_master_key`.
3. **After an update came up, the kernel before could still unseal, indefinitely; and the good kernel's only copy could be deleted.**
   - **Evidence:** keyd unlocking by the next start's copy left the first copy sealed to the old kernel's PCRs, and nothing asked it to change; TpmNext's same path ran `forget_tpm_next` before `tpm_seal`, which ran only if unlocked - so a locked ring lost the next copy, which could be the only one the running kernel unseals; and `kernels good` at "up" could run while keyd's start was still unsealing (the probe), acting before the copy was tried.
   - **Fix:** KernelUp at the start that came up seals the first copy again to this start's PCRs when it is not known to unseal, then removes the next copy; every removal of the next copy goes through `drop_next`: only once the first is known to unseal (`keyring::next_forget`: unsealed at this start, or sealed since), sealed first if the ring is unlocked, LOCKED otherwise (done at the unlock: `pending_up`); while the probe is pending (at most 32 s) TpmNext, KernelUp, KernelBack and TpmForgetNext answer NOT_YET, and `kernels` asks again.
   - **Proof:** the second boot now says `[keyd] kernel B came up (PCR 9 checked): the TPM's copy sealed again for this start - the kernel before no longer unseals it`, and the third boot puts A up by hand: the TPM refuses A (`the TPM would not unseal the ring's copy`), the passphrase is needed. On the first version's image the same boot unlocked by the TPM (`BUG 3 SHOWN`, Tests). Host test `the_next_starts_copy_goes_only_once_the_first_copy_unseals`.
4. **The failed kernel's copy could survive.**
   - **Evidence:** kernels.rs:383-390 removed `tried` before asking keyd, and returned silently when `Keyring::kernels()` was None or keyd failed: the copy stayed, and nothing would ask again.
   - **Fix:** `boot_state::after_keyd`: at a fallback `tried` goes only when keyd answers done or NO_SUCH; LOCKED keeps it (keyd finishes at the unlock); any failure keeps it and is an error - the next start asks again.
   - **Proof:** host test `kernels_good_acts_only_on_what_keyd_checked`; mutant H11 below.
5. **Weaker ones:**
   - `--sealed` accepted "same" (kernels.rs:218): refused now - no copy was sealed for the next start.
   - A refused try had already replaced the old slot, and `back` would put that never-run kernel up: `\kernel\unrun` names the slot from before its file is replaced until a start of it comes up, and `back` refuses it (BackRefused::NeverRan; the sixth boot: `kernels: kernel A never came up`). In the TPM case KernelBack's record refuses it too.
   - A mismatch refusal left keyd's just-made next copy, and so did a failure to write `tried` or boot.state after the seal: `kernels` sends TpmForgetNext on both paths.
   - docs/protocols/keyring.md was edited by hand: the text is in idl/keyring.idl now, written out by `make idl`; `make idl-check` passes.
   - `let_go`'s message on "same" said the ring keeps no copy when it had just let one go: gone with `let_go`; the fallback now says `no TPM copy for kernel A's start is left`, after keyd's own line.
   - The command line is not measured (a console user can press "e"): a known limit, see Not done. The menu marks no edited line, so there is no marker keyd could refuse by; the last-word rule and keyd's PCR 9 check cover the slot word, and a recovery start already never runs `kernels good`.

Found by the tests of this round:

6. **The protocols crate's own tests did not build** (`cd protocols && cargo test`): `tests_keyring.rs` matches every Request, and the three new ones were missing. Added, with their numbers.
7. **documentation/02-booting.md had 14 stray lines** after the quote of kernels.rs's header (the first version's edit left the old tail behind the closing fence). Taken out; the quote is lines 1-45 now.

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

### After review (the second commit)

- **Host:**
  - `cd taajfs && cargo test --release --lib`: 423 pass; `boot_state` 9 (two new: `the_loaders_slot_is_the_command_lines_last_word`, `kernels_good_acts_only_on_what_keyd_checked`; `back` refusing a kernel that never ran, and `Start::Pending`, added to the old ones).
  - `cd keyring && cargo test --release`: 41 pass, two new: `the_kernels_that_came_up_are_recorded_per_slot_under_the_master_key` (per slot, kept over the other's, sealed - neither hash in the file - damaged, cut, another ring's, a kept key's file, locked, a user's ring), `the_next_starts_copy_goes_only_once_the_first_copy_unseals`.
  - `cd tpm2 && cargo test --release`: 20 pass (swtpm), one new: `the_kernel_running_is_told_by_pcr_9_alone`.
  - `cd protocols && cargo test --release`: 51 pass (the three new requests round-tripped, their numbers; bug 6). `cd servicefile && cargo test --release`: 54 and 5. `make idl-check` passes.
- **Hand mutants on the host**, each applied alone and restored:
  - tpm2: `running_kernel` without the zero case (H1); comparing PCR 9 with the bare hash (H2) - **2 of 2 killed**.
  - keyring: `next_forget` removing at once only when unlocked (H3); sealing first while locked (H4); slot B recorded in A's place (H5); writing when already recorded (H6); a damaged record read as empty instead of refused, in `record_kernel`'s caller (H7); the magic not checked (H8); opening with another additional data (H9) - **7 of 7 killed**. One more, the record's length check taken out, survived: equivalent - a file of another length never opens under the AEAD (DAMAGED either way); kept as the cheap first check.
  - taajfs `boot_state`: `loader_slot` taking the first word (H10); a fallback's `tried` removed whatever keyd said (H11); a CameUp not refused for a kernel not running (H12); `back` without the never-ran check (H13); `Start::Pending` taken for a plain good start (H14); `unrun` removed for any slot (H15: **survived** the first run - a later good start of A after B's failed try removed B's `unrun`; an assertion for exactly that added, then killed); a stale `tried` kept and a good one removed (H16) - **7 of 7 killed** (H15 after the new assertion).
- **The first version against the attack** (a script of five UEFI boots with swtpm, not committed: the steps of tpmupdate64-test that matter, saying what happened instead of failing), run on the first version's image (e9b487741, built again) - its log:
  - `BUG 3 SHOWN: the kernel before unsealed the ring after the update came up`;
  - the attack: PCR 9 A's, `command line   slot=b`, then `[kernels] kernel A was tried and did not come up: kernel B stays the good one`, `[keyd] the TPM's copy sealed again for this start, and for the next: PCR 9 will be 352d9c77...` - E's - and `[kernels] the keyring's TPM copy for kernel A's start replaced by one for this kernel's measurement`;
  - then E booted as the good kernel: PCR 9 `352d9c77...`, `BUG 1 SHOWN: the attacker's kernel E unsealed the ring`.
  - On the fixed image, tpmupdate64-test's third, eighth and ninth boots check the opposite of each, and pass (below).
- **Boots** (KVM, 2026-12-25, on the final image):
  - **tpmupdate64-test** - nine UEFI boots with swtpm now (seal, next, old, back, cut, fallback, unforeseen, attack, evil: what each does is in the script's head). Its first full run passed before the last change (the attack's refusal line in `kernels` said twice); the lines it showed:
    - next: `[keyd] unlocked by the TPM (the copy sealed for this start: PCRs 0, 7, 9 as predicted)`, `[keyd] kernel B came up (PCR 9 checked): the TPM's copy sealed again for this start - the kernel before no longer unseals it`, `[keyd] kernel B came up (PCR 9 checked): the copy sealed for another kernel's start let go`;
    - old: `[keyd] the TPM would not unseal the ring's copy (at the start: the TPM refused: ...)`; after the passphrase `kernels back` sealed for B (`PCR 9 will be 73e4def3...`, the recorded kernel);
    - back: `[keyd] refused (for the next start): kernel A's file is not the one recorded when it last came up: it changed since`, nothing sealed for kernel3; `kernels try boot/kernel.elf` sealed for A;
    - fallback: `[keyd] kernel B came up (PCR 9 checked): the copy sealed for another kernel's start let go`, `[kernels] no TPM copy for kernel A's start is left: it does not unlock the ring`, `kernels: kernel A never came up (a try of it failed, or was refused): it is not the kernel before kernel B - there is none to go back to`;
    - attack: `[keyd] refused (at the kernel's start): kernel B's file is not the kernel running: PCR 9 is 2a59d246..., that file would give 0ddf9025...`; nothing sealed; `tried` and boot.state as the attacker left them;
    - evil: PCR 9 E's, `the TPM would not unseal`, `keyring: locked`.
  - Then, on the final image, in this order: **tpmupdate64-test passed**, **ab64-test passed**, **keyringtpm64-test passed**, **tpm64-test passed**, **boot64-test passed** (its first run failed in smp64-test with 1 CPU: `FAIL: the console was taken back from logd: it owed lines for a second`, after `[clock] CPU 0 had no tick for 2730 ms` - the host loaded, nothing of this branch's; run again alone, it passed), **quickboot64-test passed**.

## Not done

- **The kernel as a package.** `pkg update` does not yet carry a kernel: a package holding `kernel/kernel.elf` would be put up by `pkg update` calling `kernels try --sealed` (pkg's namespace would need boot.disk and keyring.kernels, or pkg starting `kernels`), and `pkg rollback` calling `kernels back`. Not here because pkg.rs and pkgboot.rs are being rewritten on `j100-updater-1`/`-2`, unmerged; it should go on top of them.
- **A start that came up, then failed in pkgboot's 15 s grace**: the kernel is already marked good at "up", the packages are rolled back at the next start - a new kernel with the old set. Closing it needs init's "up" for the kernel moved after the grace, or pkgboot telling `kernels back`: init's and pkgboot's, both in MaK-WSL's review.
- **A firmware or Secure Boot update** (PCRs 0, 7): as in j102-reseal-1, not predicted.
- **The BIOS loader** writes `try=-` on a fallback too (stage2/fat.c); `\kernel\tried` handles it the same, but no BIOS boot test has a TPM (keyringtpm64-test's BIOS path measures nothing into PCR 9, so TpmNext answers "same" there).
- **AArch64**: no A/B yet (j102-reseal-1's note stands).
- **The kernel's command line is not measured** (review): PCR 9 measures the kernel file alone, so a person at the console can press "e" at the menu and change the line, and anyone with the disk can change menu.cfg. What that reaches here is the `slot=` word, which init now takes from the line's end (the loader's own) and keyd checks against PCR 9 - so a wrong slot changes nothing. Other words (`recovery`, `crashrec=...`) are not checked by anything sealed to the TPM; a recovery start never runs `kernels good`. Measuring the line (into PCR 12, say, as systemd-stub does) is the loaders' - MaK-WSL's boot lane - and the copies would then be sealed to it too. The menu marks no line as edited, so there was no marker for keyd to refuse by.
- **`kernels back` with the ring locked** puts the kernel before up without keyd's record check (keyd cannot read the record locked): said, refused with `--sealed`, and no copy is sealed for it, so nothing more than with no TPM. `\kernel\unrun` still refuses a kernel that never came up.
- **The record of kernels** is made only on a start with a TPM copy kept, the ring unlocked (or at its unlock) and PCR 9 measured: after `keyring tpm seal` on a machine that has never had an update, `kernels back` is refused until each slot has come up once with the copy kept (the safe way). A BIOS start (PCR 9 zero) records nothing and checks nothing (`Running::Unmeasured`).
- **A TPM that fails at "up"** (KernelUp REFUSED): the A/B step is still taken (the kernel did come up), the next start's copy stays until a start where the TPM answers, and a failed try's `tried` is kept so that start asks again.

## Testing note

- `cd taajfs && cargo test --release --lib`, `cd tpm2 && cargo test --release` (with swtpm), `cd keyring && cargo test --release`, `cd protocols && cargo test --release`, `cd servicefile && cargo test --release`, `make idl-check`.
- `make tpmupdate64-test` (swtpm and OVMF_CODE_4M.fd): nine UEFI boots - seal and `kernels try`; the update's start (the first copy sealed again for it); the kernel before put up by hand, refused, then `kernels back` for the recorded B; B again, `kernels back` refused for a swapped A, `kernels try` A; a start cut off at the loader's "trying kernel A"; the fallback start letting go of A's copy and refusing `back`; A put up by hand and refused by the TPM; the attack (an evil kernel in B's slot, `tried`, boot.state and a menu entry naming A's file with `slot=b`) refused by keyd's PCR 9 check; the evil kernel booted, and refused by the TPM. The fifth boot needs `nc -U -N` (QEMU's monitor).
- `make ab64-test` (`kernels try` with no TPM copy: no new line), `make keyringtpm64-test`, `make tpm64-test`, `make boot64-test`, `make quickboot64-test`.
- By hand on a PC with a TPM: `keyring tpm seal`, `kernels try --sealed boot/kernel.elf` (a new build), reboot: no passphrase; then `kernels back`, reboot: the old kernel, no passphrase.
- Reviewed (the second commit, before committing: the whole `git diff --cached` read as a reviewer): every path where keyd acts on a kernel named by `kernels` - KernelUp checks PCR 9 before anything, never seals for the hash, and a TPM failure there answers REFUSED, not FORGED (found in this review: a TPM error during the reseal was mapped to FORGED, which `kernels` reads as "not the kernel running" and would have refused a real update's start - mapped to REFUSED); KernelUp without a TPM copy asks the TPM nothing (found: on a machine whose tpmd never answers it held keyd for TPM_WAIT at every start); `drop_next` never seals where no copy is kept (checked: else TpmForgetNext on a ring without a copy would make one through `tpm_seal`); the next copy removed only after the first is known to unseal; the probe's NOT_YET bounded on both sides (32 s in keyd, 40 s in `kernels`); `tried` removed only on done or NO_SUCH; the forget-next paths after a refusal and after a failed write; no capability added (keyring.kernels' requests are still about the TPM's copies alone - no key, no ring state); the record sealed under the master key with its own additional data; no debug output left. Then an independent reviewer's findings are the Bugs found by review above.
