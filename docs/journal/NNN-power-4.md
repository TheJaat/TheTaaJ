# Hibernation resumes (power-4: K245's second half)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09, Track C's wave 4. Stacked on `power-3` (the snapshot and the sealed image). A machine hibernated with `hibernate image` is resumed on its next boot by `hibernate resume`: its kernel, every program and their state go on from the snapshot. Only one CPU, only on a disk marked `hibernate-test`, only an image of the same kernel.*

## Why

K245 asks for hibernation: the machine's memory written to the disk, the power off, and the machine back as it was. `power-3` made the image: a consistent snapshot of memory, sealed with a passphrase. This branch brings it back.

## The design

Linux's design (`kernel/power/`, `arch/x86/power/hibernate_asm_64.S`): **the boot kernel restores and the image kernel resumes itself.** The coordinator asked for the loader or the kernel early to do it. Neither fits, for three reasons:
- The image is sealed with Argon2id and ChaCha20-Poly1305 from the audited library.
- It sits on TaajFS, behind the disk driver and the file service, which are user programs here.
- A loader or an early kernel would need all of these again.

So a normal boot does it, from user space, as Linux's resume from an initramfs does:

1. **`hibernate resume PASSPHRASE`** (`user/src/bin/hibernate.rs`) checks four things before it does anything:
   - the disk's mark;
   - one CPU;
   - the header, under the key from the passphrase;
   - the kernel's resume words, sealed in the header.

   It then opens every page and checks its seal and its order (as `check` does), and lays them out in a memory object exactly as the snapshot's (`kernel64::hibernate`'s layout). It renames `/var/hibernate` to `/var/hibernate.used`, so an image is resumed once, and asks for **HIBERNATE_RESTORE (77)**.
2. **The kernel** (`ipc::hibernate::restore`) refuses three cases:
   - more than one CPU;
   - an image of another kernel: the hash and length of its text, and the address of `hibernate_resume`, are compared, then the image's bytes of `hibernate_resume` against its own;
   - a machine with other memory, or an index that is not ascending, at or above 1 MiB, and inside the machine.

   It takes frames that no image page goes to, and copies into them each page, a list of (destination, source) pairs, the trampoline's code, and page tables of the trampoline's own: this boot's direct map, executable, plus the image kernel's `hibernate_resume` page at its own address. It stops every device's DMA (bus mastering off) and jumps.
3. **The trampoline** (`arch/x86_64/hibernate.rs`) uses no stack and no data. It copies every page to its frame and drops the TLB, global entries included. It then jumps to `hibernate_resume` *in the copied kernel*, which:
   - loads the image's CR3, GDT, IDT and TR (clearing the TSS's busy bit first);
   - loads the MSRs that move between boots: FS/GS bases, KERNEL_GS_BASE, LSTAR, STAR, FMASK;
   - loads the FPU block and the callee-saved registers, as `switch_context` does;
   - returns from `save` a second time, with RESUMED.
4. **The snapshot side** changed to make that return possible. `arch::hibernate::save` saves the CPU (pushes, FPU block, `HIBERNATE_CONTEXT`) and only then calls the copy, so the image holds the saved state. From the compiler's view, `save` is an ordinary call that returns once. The resume path happens inside the frames' lock, as the copy did, and leaving the closure releases it. `hibernate_snapshot` then:
   - restarts the clock from the snapshot's time (`clock::resume_at`: the counter under it is the new boot's);
   - restores interrupts;
   - returns `abi::hibernate::RESUMED` to the program that asked. `hibernate image` prints `hibernate: resumed - ...` and exits.

The kernel's six resume words are sealed in the image's header: where it goes on, its page tables, its text's hash and length, and the clock. They are encrypted under their own nonce (`devices::hibernate`, version 2), because they say where the kernel is in memory.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who restores | A boot of the same kernel, from user space (the passphrase, the cipher and the disk are there) | The loader or the kernel early: each would need the disk driver, the file system and the audited cipher again |
| Same kernel | The hash of its text, its length, `hibernate_resume`'s address and bytes | A build id: there is none in the kernel, and the text is what must match |
| The jump | A page-aligned stub in the kernel's text switches to the trampoline's tables | Calling the trampoline in the direct map: it is NX (the first boot's fault, below) |
| Devices | DMA stopped before the copy; the image's drivers find their devices stopped | Leaving it on: a device of the boot that restores would write into the resumed machine's memory |
| An image used twice | Renamed before the kernel is asked, renamed back if it refuses | Deleted: a refusal (another kernel) would lose it |

## What changed

- TheKernel:
  - `abi`: `call::HIBERNATE_RESTORE = 77` and `hibernate::RESUMED`.
  - `kernel64/src/hibernate.rs`: version 2, the header's twelve words (the six resume words), `Resume`, `Header`, `index_valid`, the restore list's layout, `fnv`, with four host tests.
  - `arch/x86_64/hibernate.rs` (new): `save`, `hibernate_resume`, the trampoline, the `hibernate_enter` stub, `text()`.
  - `context.rs`: AREA and XSAVE visible to it.
  - `clock::resume_at`.
  - `ipc.rs`: the snapshot through `save`, `restore`, and `require_system_debug`.
  - `syscall.rs`: call 77.
  - `scripts/hibernate-test.sh`: four boots.
- TheTaaJ:
  - `devices/src/hibernate.rs`: version 2, `encode_resume` and `resume`, with one host test.
  - `user/src/bin/hibernate.rs`: `resume`; `open` and `read_record` shared with `check`.
  - `taaj::hibernate_restore`.

## How I checked it

- **Host tests:** `kernel64::hibernate` 3 (the header with its resume words; an index each frame once and in the machine; the restore list and FNV); abi 62; `devices::hibernate` 4.
- **Builds:** the ISO, and `kernel-aarch64` (the restore is x86-only, behind `cfg`).
- **`hibernate64-test`, under the test lock (KVM): passed on its second run.**
  - Boot 1 (one CPU): `KEPT=tea-and-cake`, then `hibernate image`: 8668 pages (33 MiB) copied in 20 ms, sealed, written. The image checked, power off.
  - Boot 2 (two CPUs): checked again. Refused, each: the wrong passphrase, a snapshot with two CPUs, and a resume with two CPUs.
  - Boot 3 (one CPU): the wrong passphrase refused at resume. Then the right one:
    ```text
    hibernate: 8668 pages opened and checked; /var/hibernate put aside as /var/hibernate.used; restoring
    [hibernate] restoring 8668 pages: this boot ends here
    [hibernate] resumed: the snapshot made at 7919 ms of uptime goes on
    hibernate: resumed - this machine is back where it was when the image was made
    [shell] line: "echo the shell kept $KEPT" (process 63)
    the shell kept tea-and-cake
    ```
    That is the first boot's shell (process 63), with its variable, answering keys typed after the resume.
  - Boot 4: `hibernate: no image in /var/hibernate`, so the image was used once. Then the disk without its mark is left alone.
- **`boot64-test` and `aarch64-test`** (the other parts `tools/touched-parts.py` picks; `top64` and `aarch64-top` passed on `power-3` and this branch does not touch them), under the lock: both passed.

## Bugs

- **The trampoline faulted at its first instruction** (the first run of the new boot 3). *Evidence:* `CPU EXCEPTION 14: page fault ... kernel instruction fetch at 0xffff80000625f000: protection violation`. That address is the trampoline's frame in the direct map. *Cause:* the kernel maps its direct map no-execute. The trampoline's own tables map it executable, but it was called under the kernel's tables, before it could switch. *Fix:* `hibernate_enter`, a stub on a page of its own in the kernel's text. The trampoline's tables map that page as the kernel does. The stub loads them and jumps. Its own page means mapping it never collides with the image kernel's `hibernate_resume`. *Proof:* the second run resumed.

## What is still missing

- **The image's drivers after a resume.** Their devices were set up again by the boot that restored, and bus mastering is off, so a driver waits and init's supervision restarts it. After the resume, boot 3's log shows `fs has not answered for 4 s - stopping it` and `restarting it`, but the disk's driver does not get its device back. The next step: after RESUMED, the kernel tells init, and init restarts every driver (a microkernel's advantage: they are programs).
- **The file system's view.** The resumed file service's cache is from before the image was written. On the disk, the image is now `hibernate.used`. Nothing is written while the disk's driver is stopped, so nothing is corrupted, but a resumed machine that writes would need its cache dropped. Linux writes the image to swap, outside the file system, for this reason: a dedicated area is the better home (K245's next step).
- **More than one CPU:** the others stopped before the snapshot and started after the resume (`stop_other_cpus` exists for panics).
- **AArch64:** refused (UnknownCall), as the snapshot is.
- **The time of day** is the snapshot's plus the time since the resume, until `timesync` sets it.

**Found by the kernel64-test sweep (Track C, 2026-12-10): the file service's test did not compile.**
- **Evidence:** `make kernel64-test` stopped at `error[E0063]: missing field 'wakeups' in initializer of 'abi::ProcessEntry'` (fileserver's lib test).
- **Cause:** this branch's kernel has power-2's `ProcessEntry::wakeups`, but its TheTaaJ was not stacked on power-2, so it lacked power-2's matching test line.
- **Fix:** that one test-only line (power-2's 475f4cf0f; TheJat-WSL's file, their yes in mailbox 63).
- **Proof:** the sweep's rerun of this branch.

## Testing note

`hibernate64-test` is now four boots, about five minutes under KVM. Boot 3 waits for `hibernate: resumed` (`see~~`), then types into the resumed shell.
