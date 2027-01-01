# k245-smp-1 (K245): hibernate with more than one CPU - the others parked for the snapshot, put in INIT's wait for the restore, and started again by the image's kernel

*Journal entry · MaK-WSL, 2026-12-23. On m5-all-1. TheKernel `k245-smp-1`: `abi` (HIBERNATE_SNAPSHOT's and _RESTORE's refusals), `kernel64/src/arch/x86_64/suspend.rs` (`park_for_snapshot`, `unpark_after_snapshot`, `stop_for_restore`, `park_here`), `arch/x86_64/apic.rs` (`pv_eoi_off_this_cpu`), `arch/x86_64/watchdog.rs` (`nmi_forget_cpu`), `arch/x86_64/hibernate.rs` (comments), `hibernate.rs` (the header's version 3: the CPUs' two words), `ipc.rs` (`on_boot_cpu`, `snapshot`, `restore`), `scripts/hibernate-test.sh`, `scripts/hibernate-user-test.sh` (a comment). TheTaaJ: `devices/src/hibernate.rs` (eight resume words), `user/src/bin/hibernate.rs`.*

## Why

Hibernation worked only with one CPU. HIBERNATE_SNAPSHOT copied memory "with interrupts off on the only CPU running" and gave AccessDenied with more; HIBERNATE_RESTORE did the same, and `hibernate` refused both before asking ("more than one CPU runs"). Every real PC has more than one CPU, so every real PC was refused (row K245: "Left: ... more than one CPU (power-4)").

S3's suspend (suspend-2) already stops the other CPUs and starts them again after the wake. This entry reuses that code for both halves of hibernation.

## Design

**The snapshot** (`ipc.rs` `snapshot`, `suspend.rs` `park_for_snapshot`):
- The calling thread moves to the boot CPU first (`on_boot_cpu`, as SUSPEND does). The image goes on as the CPU it was made on, and a restoring boot runs its restore on its own boot CPU, so both must be CPU 0.
- With interrupts off, the other CPUs are parked exactly as before S3 (`park_others`): each is sent PARK_VECTOR, saves its state into its own context (`save_into`, PAT included) and halts with interrupts off, holding no IrqLock. The IOAPICs' lines are sent to CPU 0 meanwhile.
- CPU 0 copies. The parked CPUs' contexts, stacks and PARKED_SET are in memory, so they are in the copy.
- After the copy CPU 0 starts them again by INIT-SIPI (`unpark_after_snapshot`: `unpark_others`, then the IOAPICs' routes put back). Each comes back in `park_here` and returns to the thread it interrupted.
- A CPU that does not stop within a second (one waiting with its interrupts off for CPU 0, whose interrupts are off too) fails the snapshot: those that stopped are started again, interrupts go where they went, and the call returns TimedOut. `hibernate` says "the other CPUs did not all stop for the snapshot ... nothing made; try again".

**The resume, in the image's kernel:** `save` returns RESUMED on CPU 0 as before. After the clock, the NMI counters and the timer, `unpark_after_snapshot` runs again with the `Parked` the snapshot kept on its stack, so in the image: PARKED_SET says which CPUs to start, and each is started by INIT-SIPI through the same trampoline as after S3, from its own saved state. The log says "[hibernate] resumed: 1 of 1 other CPUs started again".

**The restoring boot** (`suspend.rs` `stop_for_restore`): its other CPUs must be out of the way before the trampoline copies the image over their code, stacks and page tables.
- Halted with `hlt` is not enough. An NMI or SMI returns from the `hlt` into whatever the copy put there, and a TLB miss walks page tables being overwritten.
- So each is parked first (so it holds no lock CPU 0 may still need), with FOR_RESTORE set: before it saves, it gives KVM's paravirtual EOI word back (`pv_eoi_off_this_cpu`) and stops its NMI watchdog's counter (`nmi_off_here`), as CPU 0 does for itself.
- Then CPU 0 sends each INIT. In INIT's wait-for-SIPI state a CPU runs nothing, reads no memory and takes no interrupt, and the image's kernel moves it from there with its own INIT-SIPI. Linux puts its CPUs in INIT before a kexec for the same reason.
- A CPU that does not park in time refuses the restore before anything is lost: interrupts on again, the safe frames given back, TimedOut, and `hibernate` puts the image back.
- The PCI scan (it allocates) is now done before the park; bus mastering is turned off and the console drained after it, with interrupts off (drain polls).

**Only the same CPUs:** the image's kernel sends INIT-SIPI to the APIC ids it knows, and a thread queued on a CPU that never comes back would wait for ever. So the snapshot's header gains two resume words: the CPU count and the CPUs' APIC ids in the kernel's order, hashed (`kernel64::hibernate` version 3, 14 header words; `devices::hibernate` RESUME_WORDS 8). The kernel refuses a restore on other CPUs; `hibernate resume` says so first, before the image is put aside: "the image was made with 1 CPU and this boot runs 2 - it is resumed only with as many: nothing done". An image written before this change has six sealed resume words; read as eight, their seal fails, and it is refused with "the kernel's words in its header fail their check". Images live only on test disks, and are used once.

**The TSC after INIT:** `park_here` used to set every returning CPU's TSC to the boot CPU's. That is right after S3, where the counters restart from 0. INIT does not reset the TSC, and on a resume every CPU's counter is the restoring boot's, in step since power-on. Taking the boot CPU's answer there would only set a CPU back by the handshake's latency. Now a CPU takes it only if its own counter is behind, which covers S3 (and an emulator that resets the TSC on INIT) and leaves a kept counter alone.

## Bugs

1. **A parked CPU's NMI watchdog was never set again (S3 too).** Found by reading `park_here` and `nmi_arm_here` while adding the INIT path.
   - Evidence: `nmi_arm_here` returns at once when NMI_ARMED[cpu] is true. S3's reset and INIT both reset the local APIC, masking the counter's LVT entry, but nothing cleared NMI_ARMED for a CPU coming back through `park_here`. So after its first park, a CPU went unwatched until the next boot. (A hibernation resume called `nmi_forget` for every CPU, so it was only S3 and, now, a snapshot's own unpark.)
   - Cause: NMI_ARMED is per-CPU state of the kernel, and the park reset the hardware under it.
   - Fix: `watchdog::nmi_forget_cpu(cpu)` in `park_here`'s return path, after `rearm_this_cpu`: the CPU sets its counter again at its next tick.
   - Proof: by reading only. No test watches an AP's NMI counter after a park; `suspend64-test` and `hibernate64-test` pass with it (below).

2. **`pv_eoi_off_here` would have left all but one CPU's word with KVM.** It clears the global PV_EOI_ON flag as well as this CPU's MSR, and returns at once when the flag is off. With several CPUs giving their words back one after another, the second would have seen the flag off and left its MSR on, and KVM could go on writing that CPU's word into memory the image overwrites.
   - Found while designing, before any boot: never run that way.
   - Fix: split into `pv_eoi_off_this_cpu` (the MSR and the word, each parked CPU's own) and `pv_eoi_off_here` (that, then the flag, on CPU 0 last).
   - Proof: by reading. A test cannot see it: KVM writes the word only when it injects an interrupt, and a parked CPU has its interrupts off. The two-CPU resume in `hibernate64-test` (KVM) runs this path and goes on.

3. **Not mine, found on the way: every boot of m5-all-1 panics in the boot self-test.** `fscheck` (j115-13's step 13d) makes a symbolic link on the boot's in-memory file system, whose RAM store keeps none (`symlink` answers BadRequest).
   - **Fixed in m5-all-1 (m5-boot-1, 2026-12-23):** step 13d checks the link only where the store makes one.
   - Evidence: the first two runs of `hibernate64-test` failed in boot 1, before any hibernation: "[fscheck] FAILED: and a link", "[process] 30 "fscheck" exited with code 473", then "KERNEL PANIC ... fscheck failed" in `selftest/user.rs:181`.
   - Cause: `fileserver`'s default `symlink` is BadRequest, and RamStore does not override it.
   - For the tests below only, `user/src/bin/fscheck.rs` was patched by hand to accept BadRequest there and skip the link's checks. **That patch was reverted before handing back; it is not part of this change.** j115-13's owner must fix fscheck (or the RAM store) on m5-all-1.

4. **Not mine either: after the file service restarts, the shell finds no program** (`make boot64-test`, m5-all-1 with this change; nothing of it runs in that boot).
   - **Fixed in m5-all-1 (m5-boot-1, 2026-12-23):** the cause was the private root, a twin made by the fs that ended; a `Files` now retires a twin whose channel is ready between requests and goes back to the root channel, which the new fs serves.
   - Evidence (`build/serial64.log`): `with files poisoned` makes fs crash twice; init restarts it ("[init] fs ended with code -2 - restarting it"). From then on every command the shell runs from a file is "unknown command: survive / setting / audit / logcheck / service / cat / mkdir / given (try help)".
   - Likely cause, not proven: j115-13's private root. The shell's `Files` opened a twin of its root channel on the old fs, and goes on asking there once that fs is gone, where before it asked the root's channel, which init hands to the new one.
   - Left to j115-13's owner.

## Tests

All under KVM (the default here), each run once:

- Host: `kernel64`'s `cargo test --lib hibernate` (3 tests, the header's new words and `apic_ids_hash` among them): passed. `devices`' `cargo test --lib hibernate` (7 tests, the eight resume words): passed. `make iso64` with no warnings.
- `make hibernate64-test`, with the temporary fscheck patch: **passed** (one run). Its five boots:
  - boot 1 (1 CPU): an image of 14527 pages made;
  - boot 2 (2 CPUs): the image checked, a wrong passphrase refused, and "hibernate: the image was made with 1 CPU and this boot runs 2 - it is resumed only with as many: nothing done";
  - boot 3 (1 CPU): resumed - the one-CPU path still works;
  - boot 4 (2 CPUs): "[hibernate] snapshot: 1 of 1 other CPUs parked for the copy and started again", then 14094 pages copied in 25 ms, sealed, written and checked;
  - boot 5 (2 CPUs): "[hibernate] restoring 14094 pages: this boot ends here", "[hibernate] resumed: the snapshot made at 13683 ms of uptime goes on", "[hibernate] resumed: 1 of 1 other CPUs started again", the drivers restarted by init, "the shell kept two-cpus-and-tea", a file written and read, `cpus` saying "2 CPUs, 2 online", and the unmarked disk left alone.
- Before the fscheck patch: `make hibernate64-test` failed twice in boot 1's self-test, the panic above (Bugs, 3).
- `make hibernate64-uefi-test` (the same five boots through the UEFI loader, each boot's kernel at its own random address): **passed** (one run). An image of 16184 pages made with 1 CPU and resumed; one of 16141 pages made with 2 CPUs (kernel at 0xffffffff83d00000) and resumed by a boot whose kernel was at 0xffffffffa4700000, "[hibernate] resumed: 1 of 1 other CPUs started again". (The script checks the moved addresses only for boots 1 and 3; 4 and 5 were read from their logs by hand.)
- `make suspend64-test` (S3 with 1 CPU and with 4, the shared park code): **passed** (one run): "3 of 3 other CPUs parked and started again", "1 of 1 ...", and every CPU's MSRs as before the sleep.
- `make hibernate-user64-test` (one CPU, the keyring's images): **passed** (one run): "bob's session (14579 pages) sealed with his ring, not resumed by ann's log-in, resumed by his".
- The kernel's unsafe lint (`tools/unsafe-check.sh`'s clippy line, x86-64 only: `undocumented_unsafe_blocks`, `missing_safety_doc`): clean.
- `make boot64-test`: **failed** (one run), not in anything this touches: boot64 never hibernates or suspends. After `with files poisoned` crashes the file service twice and init restarts it, every later command is "unknown command" (`survive`, `setting`, `service`, `cat`, `given` ...), and the check stops at `^given: arguments .a. .b.`. The shell's `Files` seems to keep asking its j115-13 private root - a twin channel to the file service that died - instead of the new one. Bugs, 4.

The tests ran with `fscheck` patched by hand (Bugs, 3); the patch is reverted. After the runs, one message of `hibernate image`'s TimedOut refusal was reworded (no test reaches it); `make boot64-test` rebuilt the tree with it.

Not tested: a CPU that does not park in time (the TimedOut paths of the snapshot and the restore). They are S3's `park_others` failure path, which unparks what stopped; no test makes a CPU refuse.

## Not done

- More CPUs than two in a test. The code has no two-CPU case, but only SMP=2 was booted.
- A resume on a boot with other CPUs is refused, not adapted: the image's kernel cannot be told that a CPU is gone, and its threads queued there would wait for ever.
- AArch64: hibernation is x86 only (no snapshot there at all).
- The resume line on the log-in screen, and an administrator's session (row K245's other leftovers).

## The goals

Reliability: every real PC has several CPUs, and now hibernates instead of refusing. Nothing is risked to do it: a CPU that does not stop makes the call fail with the machine running on, and an image never goes on with CPUs other than its own. Reuse: S3's park and INIT-SIPI code does both halves, with one change of its own (the TSC is taken only when behind).

## Testing note

Start: `make run64` with a test disk (`hibernate-test` on it, see `hibernate-test.sh`), two CPUs (`SMP=2`).

| Type | You should see |
|---|---|
| `hibernate image tea-for-two` | `[hibernate] snapshot: 1 of 1 other CPUs parked for the copy and started again`, then `hibernate: N pages ... copied ... written to /var/hibernate` |
| (power off, boot again with `SMP=2`) `hibernate resume tea-for-two` | `[hibernate] resumed: 1 of 1 other CPUs started again`, `hibernate: resumed - this machine is back where it was when the image was made` |
| the same, booted with `SMP=1` | `hibernate: the image was made with 2 CPUs and this boot runs 1 - it is resumed only with as many: nothing done` |

Automated: `make hibernate64-test` (one CPU and two), `make hibernate64-uefi-test`, `make hibernate-user64-test`, `make suspend64-test`.
