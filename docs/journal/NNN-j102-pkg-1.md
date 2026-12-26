# J102: a system update's kernel and its packages, one pair - marked good together once the start is healthy, gone back from together (j102-pkg-1)

*Journal entry · TheJat-WSL, 2026-12-26. J102 (system updates), part 2: the kernel carried in a package and the automatic rollback, with MaK-WSL's three conditions (mail 623). On `tpm-forget-2` (TheTaaJ 74ecf46a0, on j102-kernel-1), with `stack-night-1` (caa700246; TheKernel cc28ac63, the bootloader 63a6576) merged in. TheTaaJ: pkg (`system`: the kernel's line, `KernelStage`, `put_up_kernel`, `rollback_by_hand`, `at_boot`'s slot; the tests and the power-cut model), servicefile (`health`, new), user/src/bin/init.rs, user/src/bin/pkgboot.rs, user/src/bin/pkg.rs, user/src/bin/kernels.rs (its documentation), tools/pkgkernel-test.sh (new), tools/efi-test.sh, the Makefile (`pkgkernel64-test`). TheKernel: kernel64/scripts/ab-test.sh (two waits).*

## Step 0: what was there

- **The row.** J102's row (era-26) leaves: "the kernel carried in a package (`pkg update` calling `kernels try`, after `j100-updater-2`); TPM parameter encryption; refusing an older kernel".
- **What this builds on, all in this branch already:** j100-updater-1/2 (pkg::system: the plan, `at_boot`, `came_up`; `pkg system update`), pkg-rollback-1 (entry 849: pkgboot, init's "up" and "now", the 15 s grace), j102-reseal-1 and j102-kernel-1 (`kernels try --sealed`, `\kernel\tried`, `taajfs::boot_state`), tpm-forget-2. `git merge-base --is-ancestor` says each is in.
- **Branches.** `git branch -r | grep -iE 'j102|j100|pkg-k|kernel-pkg'`: j100-run-disks-1, j100-updater-1/2, j102-kernel-1, j102-reseal-1 - none has any of this part.
- **MaK-WSL's 623** agreed to the design with three conditions: (1) healthy, not just alive; (2) no downgrade by rollback, the kernel's version bound to the TPM counter; (3) the package set and the kernel slot switched together or not at all, with a test that cuts power at every step.
- **Two things found while reading, both reported before any code (to the coordinator, then MaK-WSL's mail 548):**
  - **"pkg starts `kernels try --sealed`, with no new authority" cannot be done as it stands.** A program started by another gets only names its starter holds (the registry's Narrow and Give take the asker's own names), `kernels` is not one of init's RUNNABLE built-ins, and pkg's manifest (files, tmp, mnt, packages, net) has not even `init`. Who starts it for pkg is a choice: init on pkg's asking through one narrow name (M1), init at a clean shutdown (M2), or the administrator (M3). Not decided yet.
  - **j102 binds no kernel version to the TPM.** Its counter makes old sealed copies stop unsealing; nothing records a lowest kernel version. A second NV index (0x01807A4B was proposed) is tpmd/keyd work of its own. Not decided yet.
- **What the coordinator asked for meanwhile:** the part that needs neither decision - the plan records the kernel, init's "up" only once every service it must run is running and the slot told to pkgboot, pkgboot going back whenever the slot booted is not the one tried, the packages' mark before the kernel's, a failure in the grace marking nothing; the staging step behind a small interface; no new name in pkg's manifest. That is this entry.

## The design

**The pair.** An update that carries the kernel package records in its plan which slot the kernel is tried in, which was good before, the kernel's version and SHA-256. Its commit point is the plan, as every system update's: the kernel is put up to be tried *after* the plan is committed and the packages are in place. At each start pkgboot is told the slot the loader booted, and an update whose kernel is not that slot's is undone - before anything else of its marks is looked at. So:

| Where it stops | The next start boots | pkgboot | The pair |
|---|---|---|---|
| before the plan's commit | the good kernel | nothing to finish | before, before |
| after the commit, before the kernel is put up | the good kernel | finishes the plan, then undoes it (finished at this start, or not the slot tried) | before, before |
| after the kernel is put up | the kernel tried (a try left) | tries it | new, new |
| tried, the start never came up / failed in the grace | the good kernel (the loader gives up on the try) | not the slot tried: undone | before, before |
| tried, `boot.good` written, cut before `kernels good` | the good kernel (the try is used up) | not the slot tried: undone, `boot.good` or not | before, before |
| `kernels good` written | the new kernel, now good | settled | new, new |

**Condition 1, healthy:** init says "up" to pkgboot only once every service it must run is running (`servicefile::health::running_all`: not absent, not `start when-asked`, not stopped on request - each with a process and not given up on). Every end of such a service after "up" is counted. At the end of its grace pkgboot asks init ("grace"); init answers "good" only if every service still runs and none ended since "up" (`healthy_after_grace`), else "bad". Only after "good" does pkgboot write its marks (`boot.good`), and then tells init "marked" - and only then does init start `kernels good SLOT`. "unmarked" (a mark that could not be written) or "bad": the kernel is not marked. A kernel-only update is marked at the same point; a start with nothing for pkgboot to try ("settled", and pkgboot ends at once, as before) has init keep the same grace itself for the kernel - one put up by hand with `kernels try` too. At a clean shutdown in the grace ("now"), a healthy start is marked as before, and init then runs `kernels good` and waits for it (at most 20 s) while keyd and the efi service still run.

**Condition 2, no downgrade, the half that needs no decision:** pkgboot never moves the kernel. A rollback is the loader's fallback to the slot good before the update - `before`, recorded in the plan - and pkgboot only makes the packages follow. The plan still refuses a kernel package not newer than the one installed (as every package). Binding the version to the TPM is the open decision 2.

**Condition 3, atomic and power-safe:** the table above, and a model test that cuts power at every step (below).

**The staging step** (`pkg::system::KernelStage`): `slots()` - the good slot and the other, asked before anything is written - and `stage(path)`, Ok once boot.state tries the kernel. `put_up_kernel` runs it after `apply`; a refusal undoes the update. pkg's own `Staging` refuses for now ("putting a kernel up from a system update is not built yet: nothing changed"), so an update carrying a kernel is refused before anything is written. M1, M2 or M3 replace `Staging` and nothing else.

## What changed

- **pkg::system:**
  - `KERNEL_PACKAGE` ("kernel"), `KERNEL_PATH` (boot/kernel.elf), `KERNEL_SIGNATURE`, `KERNEL_DIRECTORY`; `kernel_files`: the kernel package holds the kernel, its signature and their directory alone, new to the disk or not.
  - `KernelChange` and the plan's line `kernel TRIED BEFORE VERSION SHA256`, after the packages, once; read strictly (slots a or b and different, X.Y.Z, 64 hex digits; the kernel package exactly when the line, the same version). `kernel_change` makes it from the slots and the hash.
  - `at_boot(disk, booted)`: an update with a kernel, at a start whose slot is not the one tried, or that finished its plan at this start, is undone (`Boot::KernelNotBooted`) - before `boot.good` is looked at.
  - `put_up_kernel` (the staging step, then undone if it fails), `rollback_by_hand` (refuses an update with a kernel: it goes back through its kernel, `kernels back`, and pkgboot follows), `confirm` refuses an update with a kernel until a start of it came up.
- **servicefile::health** (new): `Seen`, `running_all`, `healthy_after_grace`.
- **init:** `start_pkg_boot` gives pkgboot "boot", "slot=a|b" and "recovery" as words, and its channel end may send; "up" is owed until `running_all` (looked at again each second); ends since "up" counted; `pkg_boot_said` answers "grace", acts on "marked"/"unmarked"/"settled"; `kernels good` no longer runs at "up" but at "marked", or at init's own grace end after "settled" (`grace_over`), or at a clean shutdown (`pkg_boot_now`, waited for).
- **pkgboot:** reads its words; the slot to `system::at_boot`; says `KernelNotBooted` and leaves the snapshot as for any rollback; in a recovery start ends after at_boot; "settled" when nothing is tried; "[pkgboot] the start came up: ..." at "up"; after the grace "grace" and init's answer; "marked"/"unmarked", or "ok"/"no" to a "now".
- **pkg:** `pkg system update` asks the staging step's slots when the update carries the kernel package, writes the kernel line, puts the kernel up after `apply`; `pkg system rollback` is `rollback_by_hand`.
- **Tests' waits:** `kernels good` now comes about 15 s after "up", past `see:`'s 10 s: ab-test.sh's two and efi-test.sh's one are `see~~:` (90 s).
- **docs/lanes.md:** K296's second row in the crypto lane taken out (the merge with stack-night-1 brought both rows; ready-check's lanes-check refused it).

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The commit point of the pair | The plan (TaajFS), the kernel put up after it; at every start the slot booted decides | Putting the kernel up first: a cut after the stage and before the commit boots the new kernel with the packages before |
| The order of the marks | `boot.good` first, then `kernels good` | The kernel first: a cut between boots the new kernel (good now) with the packages rolled back by the `boot.tried` rule |
| A start not of the kernel tried, after `boot.good` | Undone all the same | Kept: the kernel unmarked falls back, and the new packages would run with the kernel before |
| No slot named (a start by name, no A/B) | Undone | Kept: not known to be the kernel tried |
| A start that finished the plan at boot | Undone, whatever the slot | Tried: a slot letter left being tried by an earlier `kernels try` could look like the update's |
| Who keeps the grace when pkgboot tries nothing | init, the same 15 s, after pkgboot's "settled" | pkgboot running on through every start's grace: one process more in boot64-test's first `ps` than in its last (its leak check); init marking at "up" as before: a kernel-only update would be marked alive, not healthy |
| "Required" services | Every one init runs here but `when-asked` and those stopped on request | A list of essential ones: none exists, and a new list is one more thing to keep in step |
| An end in the grace | Unhealthy, even if init restarted it | Only one given up on: a service crashing once in a new update's first seconds is what the grace is for |
| pkgboot not running (not started) | Nothing marked, said | Marking at "up": the old rule, alive not healthy |
| `pkg system rollback` of an update with a kernel | Refused, saying how: `kernels back`, and pkgboot follows | Rolling back the packages alone: the new kernel with the packages before; taking the kernel down needs the staging step's authority, not decided |
| The staging step | An interface, refusing for now | Building M1 now: a new name in pkg's manifest, MaK-WSL's to agree (mail 548) |

## Bugs

1. **The model test read its step count after the starts that settle the machine.** *Evidence:* `power_cut_at_every_step_of_a_kernel_only_update` failed its first run: "cut after 17 steps" - the run had not failed, as no cut fell inside it. *Cause:* `total.disk.steps` was read after `finish()`, whose starts add steps. *Fix:* the count kept right after the run. *Proof:* both model tests pass, and the mutants below are caught.
2. **The boot test's disk had no room for a second kernel.** *Evidence:* the first `pkgkernel64-test`: "put: no free blocks", "cannot put var/sysupdate/previous/0". *Cause:* previous/0 was a copy of the 16.8 MB kernel. *Fix:* a stand-in for kernel 0.1.0's file (nothing boots from the TaajFS copy; the loader boots the partition's slots), checked to come back at the rollback.
3. **The loader's lines, cut by their second copy, missed by anchored checks** (tests only). *Evidence:* tpm-update-test's hangback: `the loader did not give up on B` with `  kernel ernel B was tried and not marked good: booting kernel A` in the log; pkgkernel-test's fallback the same; tpm-update-test's control: `the loader's PCR 9 is ""` with `PCR 9 is  measured the kernel into the TPM: PCR 9 is  640e...`. *Cause:* the firmware's console and COM1 both reach the log and their copies cut each other (j102-kernel-1's bug 2); its fix left these three checks: two from the line's start, one wanting one space before the value. Commoner at the host's load of 15-23 this evening. *Fix:* the checks look from the slot's letter on (`B was tried and not marked good`), and `pcr9()` takes `is +`. *Proof:* pkgkernel64-test passed after it, and tpmupdate64-test (TIS and CRB).

## Not done

- **The staging step** (decision 1: M1, M2 or M3). Until then `pkg system update` refuses an update carrying a kernel before anything is written, and the boot test writes the staged state from the host.
- **The kernel's version bound to the TPM** (decision 2).
- **Taking down a kernel put up but not yet booted, by hand** (`pkg system rollback` of such an update): the staging step's, with decision 1.
- **A service init gave up on at once because its device is not there** counts as not running: such a start marks nothing. None of the test boots has one (the `when` lines make those services absent); a machine that has one would never mark an update good. If one turns up, its file needs a `when` line.
- **A `kernels try` typed within the grace of a start that is itself a try** makes that start's `kernels good` see neither slot (`Start::Neither`): the tried kernel that came up is not marked, the new try is tried at the next start. The window was there before (between the start and "up"); it is 15 s longer now.

## How I checked it

- **Host:**
  - `cd pkg && cargo test --release`: 120 passed (113 before; 7 new in `system::tests`): the kernel line written and read strictly (each bad form refused, twice, after a step, without its package); the kernel package holding the kernel alone (its signature, new to the disk, never older, no squatted file written over); a kernel that cannot be put up undoing the update; a start not of the kernel tried undoing it - after `boot.good` too, with no slot, and at a start that finished the plan; `pkg system rollback` refused and `confirm` held back for an update with a kernel; and the two power-cut models.
  - **The power-cut model** (`power_cut_at_every_step_leaves_one_pair`, `..._of_a_kernel_only_update`): the system disk (the tests' `Memory`, cut half way through a step) and the EFI system partition (boot.state as `taajfs::boot_state` reads it, and two slots: the kernel before in A, an older one in B) share one count of steps. The run: the update as pkg makes it (clean, stage, commit, apply), the kernel put up (B written, then boot.state), then starts - the loader as abstate.h (a try with starts left takes one off; none left, given up), pkgboot's `at_boot` with the slot, then, in a healthy start, `came_up` and `kernels good`'s CameUp. Cut at every step of all of it (53 for the update with packages); after each cut the machine starts again until settled. At every start once at_boot is done the kernel booted and the packages are one pair (the new kernel exactly with the new packages; the kernel package's file the kernel booted's), the older kernel is never booted, and the machine settles with boot.state trying nothing, the good kernel the pair's. Healthy starts settle on the new pair uncut (cuts land on both sides: 1 new, 52 before); a start that fails in its grace settles on the pair before; the kernel-only update the same.
  - `cd servicefile && cargo test --release`: 59 passed (3 new, `health`). `cd taajfs && cargo test --release boot_state`: 9 passed.
- **Hand mutants** (a script in the scratchpad, each alone, the file compared after): 14, all caught: at_boot not undoing a plan finished at boot; going by "not the slot before" (a start with no slot kept); the slot check skipped once `boot.good` is there; a kernel not put up leaving the update; confirm not held back; `rollback_by_hand` not refusing; a kernel tried in the slot that was good; the kernel line without its package taken; any file in the kernel package; the slots swapped in `kernel_change`; `kernel_files` not called; `running_all` ignoring given-up services; `healthy_after_grace` ignoring the ends; `when-asked` services required.
- **Boots** (each through the shared boot lock):

| Run | Result |
|---|---|
| `pkgkernel64-test` (new) | passed at its second run (the first: bug 2); at the branch's last code it failed once in boot 2 on the loader's line cut by its second copy (`  kernel ernel B was tried ...`: bug 3), and passed after the fix. Boot 1: `[pkgboot] the system update is being tried (kernel 0.1.0 -> 0.2.0, pkgk 0.1.0 -> 0.2.0)`, `the start came up`, `the system update came up`, then `[kernels] kernel B came up`, in that order; boot.state good=b, boot.good there. Boot 2: the loader `kernel B was tried and not marked good: booting kernel A`, pkgboot `the system update's kernel (slot b) is not the one this start runs (slot a)`, pkgk, the kernel's record and /boot/kernel.elf 0.1.0's, nothing kept. Boot 3: `registry crash` after "the start came up": `[init] registry ended ... restarting it`, `[init] a service it must run is not running, or ended within pkgboot's grace (1 ends ...)`, `[pkgboot] a service init must run failed within the grace`, no `[kernels]` line, boot.state good=a try=b left=0; boot 4: the fallback and the versions before |
| `quickboot64-test` | passed (1.477 s to the shell), twice |
| `ab64-test` | passed (B marked good about 15 s after "up" now: the waits are `see~~`) |
| `efi64-test` | passed |
| `tpmupdate64-test` | TIS: failed at the first run in boot 3 (bug 3's cut line), passed at the second and third. CRB: the second run failed in boot 3 with `[init] efi has not answered for 4 s` while `kernels try` copied the 16 MB kernel at load 20 (the flake TheJat-WSL's mail 533 reported; nothing of this branch's in efi); the third in boot 11 on the loader's PCR 9 line cut (`PCR 9 is  640e...`, two spaces: bug 3 again, in `pcr9()`). The fourth run, after bug 3's `pcr9()` fix: **passed, TIS and CRB** (1548 s, every boot of both) |
| `keyringtpm64-test` | first run: failed in the third boot, `[init] keyd has not answered for 10 s` right after the passphrase unlock, load 13 on the host (keyd's own reseal; no `[kernels]` and nothing of this branch in that boot); passed at the second run |
| `sysupdate64-test` | passed (j100's eleven boots: pkgboot's rollback, the finished cut update, the grace's mark) |
| `boot64-test` (with `smp64-test`) | passed: the leak check's first and last `ps` alike (pkgboot still ends at once at a start with nothing to try) |
| `update64-test` (x86_64 and AArch64) | passed: pkg-rollback-1's nine boots each - a start cut in the grace rolled back, the grace's mark by itself and at a poweroff |

## Testing note

- **Reviewed:** the whole diff read again before the commit - the order of the marks on every path (grace, "now", init's own grace, "bad", "unmarked"), every early return of pkgboot (each leaves the marks unwritten, so the kernel unmarked), init's statics (each kernel mark once: `KERNEL_SLOT` swapped to 0), the channel let go at a shutdown, the words pkgboot takes (anything else is its usage), and the model's step count. Found and fixed: a doubled `if !healthy` in init; the message's "1 times".
- `pkgkernel64-test` needs clang/lld and OVMF, as `ab64-test`. Boot 3 types `registry crash` after pkgboot's "the start came up" line: the grace is 15 s, so the crash lands inside it even on a slow host.
- `kernels good` comes about 15 s after the services start now, not at once: a test that waits for a `[kernels]` line needs `see~~`.
- The staging step is not built: `pkg system update` with a kernel package says "putting a kernel up from a system update is not built yet: nothing changed".
