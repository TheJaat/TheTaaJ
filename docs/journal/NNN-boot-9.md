# K259: where a boot's time goes, measured from a disk; a quick boot without the PIT (boot-9)

*Journal entry #NNN · MaK-WSL/sched, the night of 2026-12-16/17. On main (e5643edf5). K259 ("boot in about a second"), item 14 of the night's list (the user's yes, 2026-12-16). boot-5 and boot-8 built the timeline and measured from QEMU's CD drive. This entry measures from a disk, as an installed system boots, and cuts the biggest wait of the kernel's own in the boot for use.*

## What was measured (KVM, 4 CPUs, medians of 3)

| Boot | loader | kernel | self-tests done | desktop | shell |
|---|---|---|---|---|---|
| BIOS, CD (as `make boot-timeline` measured until now) | 0.13 | 0.84 | 7.74 | 7.90 | 8.11 |
| UEFI, CD | 0.93 | 1.68 | 8.59 | 8.75 | 8.96 |
| UEFI, CD, `selftest=quick` | 0.93 | 1.67 | 2.26 | 2.43 | 2.62 |
| BIOS, virtio disk | 0.15 | 0.33 | 7.26 | 7.44 | 7.63 |
| UEFI, virtio disk | 0.55 | 0.60 | 7.47 | 7.65 | 7.87 |
| UEFI, virtio disk, `selftest=quick` | 0.54 | 0.59 | - | 1.27 | 1.45 |
| **the same, with boot-9** | 0.55 | 0.60 | 0.98 | **1.18** | **1.35** |
| UEFI, NVMe disk, `selftest=quick` (before boot-9) | 0.58 | 0.63 | - | 1.29 | 1.48 |

What it says:
1. **QEMU's CD drive cost 0.7 s of every measured boot.** From "booting TheTaaJ" to "Secure Boot: off", the UEFI loader reads the 11.3 MB kernel file: 0.65 s from the CD, 0.05 s from a disk. BIOS's stage 2 reads it from a disk in 0.02 s. The kernel's size is not the cost; the emulated CD is. An installed system boots from a disk, so the boot for use is measured from one now.
   - The kernel file is 11.3 MB because of `.rodata`: 10 MB of it is the programs built into the kernel (`programs.rs`). Its code is 0.8 MB.
2. **The self-tests are 6.9 s of the full boot.** Which ordinary boots get `selftest=quick` is still the user's decision (boot-5). Until then the tests' boots and the default stay as they are.
3. **The boot for use, from a disk, now reaches the desktop in 1.18 s and the shell in 1.35 s.** 0.55 s of that is OVMF before the loader, which is not TheTaaJ's. TheTaaJ's own part: 0.05 s loader, 0.38 s kernel, 0.17 s to the desktop, 0.18 s more to the shell.
4. **The kernel's waits in the quick boot**, before boot-9:
   - 0.119 s measuring the timers against the PIT;
   - 0.109 s scanning PCI;
   - 0.100 s the quick timer self-test;
   - 0.036 s the late-interrupt self-test.

## What is new

- **A quick boot does not read the PIT when the TSC's rate is stated** (`apic::calibrate(cross_check)`).
  - Since tsc-1, every boot measured the TSC and the APIC timer against the PIT over at least six windows (~110 ms), even when KVM (kvmclock), the CPU (CPUID 0x15) or a hypervisor's leaf states the rate. It did so only to log how far the two were apart. That is a check, like the self-tests a quick boot leaves out.
  - Under `selftest=quick`, the stated rate is believed. The APIC timer's rate is timed against the TSC itself: three windows of 3 ms, the one with the tightest edges kept (`tscrate::cleanest`). The ratio is all `bus_from_windows` ever used.
  - With nothing stated (TCG's `qemu64`, a PC with neither), the PIT is measured as before: it is then the only answer.
  - Every boot with all its self-tests (every test's boot) keeps the cross-check, unchanged. The log says which: `the PIT not read (selftest=quick: the stated rate believed, the bus clock timed by the TSC)`.
  - Saved: 0.1 s of the kernel's 0.5 s. The bus clock came out at 62 MHz either way.
- **`tools/boot-timeline.py --boot-from cdrom|virtio|nvme|ide`**: the image on the CD drive (the default, as before) or as a disk. The ISO is a hybrid, MBR and ESP. `make boot-timeline BOOT_TIMELINE_ARGS="--boot-from virtio"` measures as an installed system boots.
- **`quick-iso64`** (Makefile): the boot for use's image, now a hybrid like the tests' image. Before, it was made without `--mbr`, so it could not boot from a disk by BIOS. `boot-timeline` and the new test share it.
- **`quickboot64-test`** (in TEST64_PARTS, ~15 s): the boot for use, by UEFI from a disk, to the shell.
  - It checks that the kernel took `selftest=quick`, that the quick timer check passed, and that the timer's rate was taken as above. It runs under `TAAJ_ACCEL`, so the other laptop's TCG runs the PIT's path.
  - It is the first test of the boot an ordinary start runs. Every other test boots every self-test.

## Not changed, and why

- **The PCI scan (0.109 s)** reads all 256 buses × 32 slots: 8,192 config reads, each two port exits under KVM (on bare metal ~8 ms in all).
  - Following bridges from bus 0 instead, as Linux does without ACPI, would miss root buses that only ACPI names: AMD Threadripper/EPYC boards and QEMU's `pxb`. The kernel cannot know them at that point: the AML interpreter runs in user space (`power`), as the microkernel goal wants.
  - Overlapping the scan with init's start would need init to take devices as they come, not all of them first (its facts, such as `audio`, use the whole set). That is the services lane's, to agree with TheJat-WSL.
  - So: measured and written down, not changed.
- **The quick timer self-test (0.1 s)**: it is what `selftest=quick` keeps (memory and the timer). Shortening it is the user's decision along with the self-tests' default.
- **OVMF's 0.55 s**: the firmware's own, before any TheTaaJ code.

## Merging with volume-kept-2

A trial merge of the night's unmerged branches found one conflict in the Makefile, with volume-kept-2 (unmerged): both add a part to `TEST64_PARTS` after `screenoff64-test`. **Keep both lines, `volumekept64-test` then `quickboot64-test`.** Nothing else conflicts. memrw-1, which is on this branch, meets the same conflict and takes the same resolution.

## Bugs

None found in TheTaaJ. One gap in the measuring setup: `quick.iso` was not a hybrid image, so its BIOS boot from a disk printed nothing. Fixed by `quick-iso64`.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | The boot for use from a disk: desktop 1.27 → 1.18 s, shell 1.45 → 1.35 s (KVM). TheTaaJ's own part to the desktop is 0.63 s |
| Safe | A stated rate is believed only in a quick boot. Every test's boot keeps the PIT's cross-check. Nothing stated, the PIT as before |
| Microkernel | Nothing moves into the kernel. The PCI scan stays complete rather than learn ACPI in the kernel |
| Portable | x86 only. AArch64 and RISC-V read their timers' rates from the device tree already |

## Testing note

- Host: the kernel's 644 tests. `tscrate::the_cleanest_window_has_the_smallest_edges` is new. `boot-timeline.py --self-test`.
- `quickboot64-test` passes under KVM (1.35 s to the shell; the stated rate believed) and under TCG (3.70 s; the PIT measured).
  - **Mutation:** with `calibrate(true)` forced, it fails with "a quick boot with a stated TSC rate still read the PIT".
- Regression (every self-test, so the PIT's cross-check as before): boot64, boot64-uefi, uefi-menu64, smp64, suspend64, times64, kernel64-test.
  - kernel64-test's first run failed two of tpm2's swtpm tests with "Connection reset by peer". That is the port collision TheJat-WSL fixed on `tpm2-ports-1` (mailbox 315/226), not yet on main. Run again with `RUST_TEST_THREADS=1`, every test passed.
- The measurements above: `make boot-timeline`, and with `BOOT_TIMELINE_ARGS="--boot-from virtio"` and `nvme`.
