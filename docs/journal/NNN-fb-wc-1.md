# The firmware's framebuffer write-combining on the PC (fb-wc-1)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-17. On `term-scroll-1`. K283, step 1. For the real PC (M's part B). The kernel mapped the framebuffer write-through. On a real PC the firmware's MTRRs make PCI memory uncached, and write-through over uncached is uncached. Every pixel the display presents is then a bus write of its own. Now PAT entry 1 is write-combining, as in Linux, and the framebuffer uses it.*

## Why

display-present-1 looked first at the framebuffer's memory type for the display's slow present, then found the real cause (a division per pixel). The memory type stayed a question for real hardware:

- The kernel gave init the firmware's framebuffer as a device memory object with `Flags::WRITE_THROUGH` (main.rs). With the CPU's reset PAT, PWT alone picks entry 1: write-through.
- Firmware sets the MTRRs so that the PCI hole, where a graphics card's memory is, is uncached. Combining an uncached MTRR with write-through gives uncached (Intel SDM vol. 3, 12.5.2.2).
- Uncached writes go out one at a time, in order, each waiting for the last. Typical figures for uncached writes to a PCI framebuffer are 100-200 MB/s, against several GB/s write-combining. A 1024x768x32 screen is 3 MiB, so a whole-screen present could take 15-30 ms, and 60-120 ms at 1920x1080. Write-combining gathers a cache line's worth of writes in a buffer and sends them as one burst: what Linux maps framebuffers as (`ioremap_wc`, through its PAT entry 1, write-combining).

These figures are estimates; this machine cannot measure them (below).

## The change (TheKernel)

- **`mmu::PAT_KERNEL`**: the reset PAT (0x0007040600070406) with entry 1 write-combining (0x01) instead of write-through (0x04): 0x0007040600070106, Linux's layout for entries 0-3. Entries 4-7 need the PAT bit, which the kernel never sets (`leaf_entry` keeps HUGE out of 4 KiB entries).
- **What uses entry 1 on x86:** only the firmware framebuffer (main.rs). Device registers use NO_CACHE with WRITE_THROUGH, entry 3, uncached, unchanged: devices.rs, mmio_devices.rs, process.rs, mm.rs's `map_mmio` (the kernel's last words on the screen too). DMA memory for devices that do not see the caches uses WRITE_THROUGH alone, but "never on the PC" (device.rs).
- **`mmu::set_pat`**, on the boot CPU in `init_cpu`, before the memory manager maps anything. It writes the MSR, then does what Intel asks of a change to a type that may be in use (SDM 12.12.4): `wbinvd`, and the TLB emptied with global entries (CR4.PGE toggled, or CR3 reloaded). It says so: `[memory] PAT: entry 1 write-combining`.
- **Every CPU the same PAT:** two CPUs mapping one page as different types is undefined. `mmu::Control`, which a CPU started later is given, carries the PAT, and `set_control` writes it. That covers K256's offline and back too. `ap_main` checks it and says if it differs.
- **Suspend and hibernation:** S3 saves and restores the PAT (suspend.rs, unchanged). A hibernated image is resumed by a kernel that set the same value at its own boot.
- **check-boot.sh:** the PAT line, and no CPU saying its PAT differs.

## The proof, and what it cannot show here

- **Under KVM it makes no difference.** `display bench` (a whole 1024x768 composition, presented), one CPU, three interleaved boots each, median/best in µs:

  | write-combining | write-through |
  |---|---|
  | 465/410, 623/449, 479/386 | 423/387, 663/524, 532/448 |
  | 476/389, 517/388, 534/447 | 551/438, 441/386, 430/386 |
  | 498/439, 428/388, 467/436 | 796/425, 517/387, 457/420 |

  QEMU's emulated framebuffer is host memory either way. An earlier trial, before display-present-1's fix, saw the same, but there a division per pixel dominated, so it was measured again here with the fast present.
- **On a real PC it is not measured.** It goes on the real-PC list (part B): `display bench` on the PC with this kernel and without.
- Nothing else changes: entry 1 had no other user on x86.

## Not done

- **A framebuffer after a mode change.** `bochs` (and a real GPU's modesetting driver, K217) hands the display BAR 0 as devices.rs maps a memory BAR: NO_CACHE with WRITE_THROUGH, uncached. The display drawing on that on a real card would be as slow as before. The next step: write-combining for a prefetchable memory BAR that a driver names as a framebuffer. That is devices.rs's choice of flags, and a way for the driver to ask.

## Seen on the way: the I/O bitmap at a switch (K254)

sched-28 named `set_io_bitmap`'s copy as a suspect in a switch's address-space part. Under QEMU the virtio disk's ports are at 0xc000, so blk's bitmap is 6160 bytes, copied at each switch to it and filled at each switch away. Timed in a boot, throw-away patch, one CPU, KVM: 12,339 calls during boot, three batches of 24 starts and two `cat`s of 94 KB. Nearly all moved bytes: a mean of 387-482 cycles, 0.13-0.17 µs. About 2 ms in all, next to disk requests of hundreds of µs. Not worth a change; noted here so it is not measured again.

## Bugs

### 1. The PAT checks failed AArch64's typed session (found in review)

- **Found by:** TheJat-WSL's review, mail 250, by reading. The two PAT lines added to `check-boot.sh` sat among the checks every architecture runs, after the PC-only block. Only x86's kernel prints `PAT: entry 1 write-combining`, so `aarch64-keys-test` (the AArch64 typed session, which runs `check-boot.sh` with `ARCH=aarch64`) would fail with "the kernel did not set its PAT". The full test would have failed.
- **Why the tests here missed it:** this branch's list had `aarch64-test`, which does not run the typed session. `aarch64-keys-test` is a separate target.
- **Fix (committed on `fb-wc-2`, the top of this line of branches, 2026-12-17):** the two checks inside `if [ "$ARCH" = pc ]`.
- **Proof:** aarch64-keys-test passes with it; boot64-test and smp64-test still check the PAT on the PC.

## Goals kept

| goal | how |
|---|---|
| nothing else changes type | entry 1's only user on x86 is the framebuffer; device registers are entry 3 |
| every CPU alike | the PAT travels with the control registers; a CPU that differs says so, and check-boot.sh fails on it |
| the change done safely | before any mapping uses entry 1; caches written back and the TLB emptied after |

## Testing note

- The four targets build (x86 with main's one warning).
- smp64-test (20, 2 and 1 CPUs, with K256's CPU offline and back), boot64-test, boot64-uefi-test, gui64-test, screen64-test, suspend64-test, hibernate64-test: all passed. In the 20-CPU boot the PAT line once, 19 CPUs awake, none saying its PAT differs.
- `display bench` as above. The real PC: on part B's list.
