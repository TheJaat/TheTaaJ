# Merge plan: the `devices` lane's driver branches (Track E)

*MaK-WSL/devices (Track E), 2026-12-11. In the same shape as `sched.md` (Track A): what each branch needs from other lanes first, the order, the conflicts found by trial merges and how to resolve each, then each branch's night boot tests.*

Tried against `main` at c0a3b1f37 (TheKernel f077e10) and the branches as they were on origin on 2026-12-11. If any of them moves, the trial is to be run again (see "How it was tried").

## What other lanes' branches meet these

The lane's own lines (1 to 14 below) need nothing from another lane: each is on `main` or on another line. The lane's other branches are stacked on other lanes' work, and other lanes' stacks carry some of the lane's branches. Each row was tried alone on top of lines 1 to 14.

| Branch | Needs first, or meets | Whose | What happens |
|---|---|---|---|
| `usb-pin-1` (82b8a3eae, TheKernel 3b5efc6) | needs `k14-prt-3` (cae87e074), with `k14-prt-1`, `-2` and what they are on | Track C | It is one commit on `k14-prt-3`. After lines 1 to 14: J, K, L, M below. Checked: kernel for x86-64 and AArch64, `usb` and `devices` tests, `user` for x86-64 |
| `usb-disk-2`, `usb-volid-1` (2d8899533) | need `crash-rec-2` (Track D's K224) | Track D | `usb-volid-1` is on `usb-disk-2`, on `crash-rec-2`. After lines 1 to 14: N, O, P |
| `mnt-usb-1` (03bd4693a) | needs `longnames-stores-1`, and line 14 (`usb-disk-1`) | TheJat-WSL | After lines 1 to 14: N, and the list files |
| `touch-2` (5f2c60648), `usb-touch-1` (ff0104df1) | need `touch-1` (85846bb55, on `ime-4`) | Track F | `usb-touch-1` is on `touch-1`, `hub-suspend-1` and `usb-hid-report-1`. After lines 1 to 14: Q |
| `power-usb-1` (473645846) | needs `pss-2`, the top of Track C's power stack | Track C | It is `usb-suspend-1`'s other half (power's policy to the bus). Its journal says `usb.service`'s `grant usb.power.rx receive` waits for TheJat-WSL's yes (mailbox 123). After lines 1 to 14: R |
| `net-usb-1` (5a3a21828) | needs `usbnet-1` (line 13 brings it) | TheJat-WSL | After lines 1 to 14: rows and `idl/abi.lock` only (keep both) |
| `usb-iso-1`, `watchdog-1` (on `debug-1`) | add USB class messages and a kind in `usb/src/class.rs`, this lane's file | Track C | U: their numbers collide with line 13's. The yes for `devices.md`'s J (`ISO` 17, `DUMP` 18) is given here, with one more: `SPEAKER` 9 |
| Track C's ahci stack: `ahci-ports-1` to `-3`, `ahci-alpm-1`, `ahci-ncq-log-1`, `ahci-4kn-1` (21c3663ba, the top) | meets lines 5 and 11 to 12. **It is not a stack of its own:** `ahci-4kn-1` (116 commits on `main`) is built on Track C's whole power stack - `ahci-ports-1` on `cst-1`, on `power-setting-2`'s old tip, with `thermal-1`, `suspend-1` to `-3`, `power-1` to `-5`, `battery-*`, `lid-*`, `ec-1`, `gpe-1`, `devpower-*`, `power-events-1` - and on `nvme-apst-1`, `dmi-quirks-1`, and Track A's `sysinfo-1` and `boot-5` | Track C | **Not mechanical: S.** `ahci-4kn-iommu` (S) is on `ahci-4kn-1`, so it brings all of that in: it merges at `ahci-4kn-1`'s place in `devices.md`'s order (its line 29, after the power stack), never before |
| Track D's RISC-V stack: `rv-iommu-1`, `rv-iommu-2` (d457aca6e), `rv-asid-1`, `rv-fill-fence-1`, `arch-loongarch64` | carries `iommu-2` to `iommu-4` (line 11's and 12's) | Track D | After lines 1 to 14: H, I, T. Checked: kernel for x86-64, AArch64 and RISC-V, and the kernel library's host tests |
| Track C's power stack (`thermal-1` and above, `sched-14`) | carries `acpi-aml-1` (line 4) | Track C | `thermal-1` merged `acpi-aml-1`. Whichever comes first, the other then brings nothing new from it |
| `usb-suspend-1`, `hub-suspend-1` | (in line 13) | Track C's, on this lane's `usbserial-1` | They come in with line 13. The night tests are this plan's |

## The order

Each line is one merge in the night runner's order. A branch whose base is in the list (the "On" column) merges after it.

| # | Branch | On | Item | Conflicts (kernel / TheTaaJ), against the lines before it |
|---|---|---|---|---|
| 1 | `gfx-intel-1` (f5947bbad) | main | K217's first step: the display controller, said | none |
| 2 | `gfx-bochs-1` (955e3d44e) | main | K217: QEMU's standard VGA, `bochs`, `mode` | none |
| 3 | `wifi-card-1` (de2ad6829) | main | K218: the Wi-Fi card's driver, design only | none |
| 4 | `acpi-aml-1` (fded6b23b) | main | the AML interpreter | TheTaaJ: `Makefile` (G) |
| 5 | `blk-discard-1` (aa5589aca) | main | J117: DISCARD through virtio-blk, NVMe, AHCI | TheTaaJ: `Makefile` (G) |
| 6 | `tsc-3` (fd7a77cd1) | `tsc-2`, `tsc-1` | the TSC's rate, refined | none |
| 7 | `console-fast-1` (e77c69cdb) | main | the kernel console's cost to its caller | none |
| 8 | `vconsole-1` (da35184fe) | main | its journal's testing note | none |
| 9 | `dbc-1` (eb856fd75) | main | xHCI Debug Capability | none |
| 10 | `devices-sd-2` (81b730764) | `devices-sd-1` | SD cards (sdhci) | TheTaaJ: `Makefile`, `tools/coverage.py` (G) |
| 11 | `amdvi-ir-1` (b2cc0fa31) | `vtd-ir-2`, `iommu-3`, `iommu-2` | K27, K80: the IOMMU, VT-d's and AMD-Vi's interrupt remapping | TheTaaJ: `user/src/bin/ahci.rs`, `blk.rs` (B), and `ahci/src/lib.rs` without a textual conflict (C) |
| 12 | `iommu-4` (65efb692f) | `iommu-3` | the SMMU's refusal test, the v2m line, AHCI's PRD limits | TheTaaJ: `ahci/src/tests.rs` (A), rows |
| 12a | `sdhci-k80-1` (e770270cb) | `devices-sd-2`, `iommu-4` | K80 for the SD card: ADMA2 told the client's memory; `block_service::serve` gains `direct`/`transfer_at` | kernel: pointer only (merges clean, checked with `git merge-tree`); TheTaaJ: `user/src/block_service.rs` - the `Device` trait keeps both sides' methods, `blk-discard-1`'s `discard_limits`/`discard` and this branch's `direct`/`transfer_at`, with one closing `}` before `blk-discard-1`'s `fn discard` (A); `Makefile` `BIGENDIAN_WHOLE`/`_PARTS` and `tools/coverage.py` `CRATES`: `sdhci` and `aml` both (G); rows. Found by a trial merge on `ahci-4kn-iommu` then `amdvi-ir-1`, resolved by reading - no `cargo check` (test night) |
| 13 | `bt-adv-1` (4ddbb01cb) | `bt-sdp-1`, `bt-4`, `bt-3`, `bt-2`, `bt-1`, `usbnet-3` to `-1`, `usb-hid-report-1`, `hub-suspend-1`, `usb-suspend-1`, `usbserial-1`, `devices-input-1` | the USB class drivers (serial, network, Bluetooth), selective suspend, HID report protocol; Bluetooth's host, `bt`, SDP and LE advertising | TheTaaJ: `Makefile`, `tools/coverage.py` (G), `user/Cargo.toml`, `user/services/shell.service` (G), `idl/abi.lock` and the Cargo locks (F), `user/src/bin/init.rs` (E), rows |
| 14 | `usb-disk-1` (a2c8de91d) | main | K78: each USB stick a disk of its own, named by init | kernel: `scripts/usb-test.sh` (D); TheTaaJ: `usb/src/lib.rs` (modules: keep both), `usb/src/tests/mod.rs` (A), `user/src/bin/init.rs` (E), `idl/abi.lock` (F), rows |

**Why line 13 and not its twenty branches one by one.** Merged one at a time, `usbserial-1`, `hub-suspend-1`, `usb-hid-report-1` and `usbnet-3` each conflict in `usb/src/tests/mod.rs` and the rows, and those conflicts were already resolved inside the stack. A union merge then leaves `usb/src/tests/mod.rs` unclosed, and `TABLET_REPORT` defined twice (the first trial). The stack's top, `bt-adv-1`, brings all of them, with the stack's own resolutions. If the runner must merge one item at a time, the order is `devices-input-1`, `usbserial-1`, `usb-suspend-1`, `hub-suspend-1`, `usb-hid-report-1`, then `usbnet-3` (which brings `usbnet-1` and `-2`), then `bt-1` up to `bt-adv-1`. Each of those must be merged as git does it, not by union.

The same applies to line 11 (`amdvi-ir-1` brings `iommu-2`, `iommu-3` and `vtd-ir-2`), line 6 (`tsc-1`, `-2`) and line 10 (`devices-sd-1`).

**Not to merge.** `smmu-1`, `k80-nvme-1`, `k80-nvme-2`, `k80-ahci-1`, `k80-blk-1` and `vtd-ir-1` are superseded by `iommu-2` to `-4` and `vtd-ir-2` (the coordinator's decision, 2026-12-10). Each says so at the top of its journal.

## The conflicts, and how to resolve them

Everything not named here merged by itself, the rows included: `docs/who-does-what.md` takes `tools/merge-rows.py`'s merge, and `tools/lanes-check.py` passed on the merged whole.

### Within the lane

- **A. A shared closing `}` (`ahci/src/tests.rs`, line 12 after line 5; `usb/src/tests/mod.rs`, line 14 after line 13).** Both sides add a test at the same place. Keep both, but the `}` closing the first one belongs to both sides and must be written again between them. A plain keep-both leaves the file unclosed: `cargo check --tests` caught both. In `usb`, `usb-disk-1`'s `mod disks { ... }` goes after the hub-suspend test's `}`.
- **B. `user/src/bin/blk.rs` and `ahci.rs`, line 11 after line 5.**
  - In `blk.rs`, `blk-discard-1` added `FEATURE_DISCARD` to the virtio features asked for, and `iommu-2` added `FEATURE_ACCESS_PLATFORM`. This happens twice, once for each of the two places that start a disk. Keep both features in one expression:

    ```rust
    let wanted = u64::from(virtio::block::FEATURE_FLUSH | virtio::block::FEATURE_READ_ONLY | virtio::block::FEATURE_DISCARD)
        | virtio::modern::FEATURE_ACCESS_PLATFORM;
    ```

    A keep-both writes two `let wanted` lines. That compiles, but the second shadows the first, and DISCARD is never asked for.
  - The `Disk` fields: keep both, `discard,` and `translated: ...`.
  - In `ahci.rs`, `start`: keep `blk-discard-1`'s `takes discards` line, and end with `iommu-2`'s `Ok(Sata { ..., direct: None })` alone. A keep-both leaves two `Ok(...)` lines.
- **C. `ahci/src/lib.rs`, `Disk::discard` (line 11 after line 5): no textual conflict, but it does not compile.** `iommu-2` gave `send` the data's address (`send(n, fis, data: u64, bytes, write)`), so that a client's memory mapped through the IOMMU can be named (K80). `blk-discard-1`'s `discard` still calls `send(0, &fis, SECTOR as u32, true)`. Write it as `issue` does:

  ```rust
  let data = self.dma.physical(layout::data(0));
  self.send(0, &fis, data, SECTOR as u32, true);
  ```

- **D. `kernel64/scripts/usb-test.sh` (TheKernel), line 14 after line 13.** `main`'s two lines for the two sticks (`... ready$` and `... ready - another stick, not the disk$`) were changed by both sides:
  - `usb-disk-1` replaced them with "both started": a count of 2, then `served as usb.disk` and `usb.disk.2`, init registering both names, and no stick taken for the system's disk.
  - line 13 kept them, and added the serial adapter's and the tablet's checks after them.

  Take `usb-disk-1`'s lines in place of the two old ones, then line 13's serial adapter and tablet lines. Checked with `bash -n`.
- **E. `user/src/bin/init.rs` (lines 13 and 14).** Init's pairs, its wait list and its named table are lists, and both sides add to them. Keep both. Two things need a hand:
  - **The size of `named`.** It is the number of its entries: 109 on `main`, 4 more from line 2, 20 from line 13 and 1 from line 14. So it is 133 after line 13 and 134 after line 14. Count them again if another lane's branch came between.
  - **The comment above the wait list.** It names init's own handles. Write one sentence naming all of them: its requests, power, init.services, init.power, the screens a display driver makes (K217), and usbstorage's names (K78).
- **F. `idl/abi.lock`, `user/Cargo.lock`, `libc/Cargo.lock`.**
  - `abi.lock`: keep both. The protocols' lines are each side's own (`block 3`'s `Discard` from line 5, `bluetooth 1` from line 13, `registry 1 Withdraw` from line 14). `idl check` passed on the merged whole.
  - The Cargo locks: take either side, and `cargo check --offline` writes the path crates back in. A keep-both does not parse.
- **G. The one-line lists: `Makefile` and `tools/coverage.py`.** Each side adds its crate to the same line. A keep-both writes the line twice, and make takes the last one. Write one line with every crate:

  ```make
  BIGENDIAN_WHOLE  = kernel/abi net virtio ahci e1000 nvme sdhci usb bluetooth registry syslog acpi heap input hid console gfx gui script
  BIGENDIAN_PARTS  = $(addprefix bigendian-,$(notdir $(BIGENDIAN_WHOLE)) taajfs fileserver crypto aml)
  ```

  In `coverage.py`'s `CRATES`, add `"hid"` after `"heap"`, and `"sdhci"`, `"aml"` and `"bluetooth"` in their places. `shell.service` gets one `uses ... screen.mode bluetooth` line. The test lists (`cd bochs && cargo test`, `cd aml && ...`, `DISK_PROGRAMS += mode`, `+= discardcheck`, `+= bt`, `mode64-test`, `discard64-test`) are separate lines: keep both.

### With the other lanes (each tried alone after line 14)

- **H. `kernel64/src/iommu.rs`'s module comment (Track D's stack).** `rv-iommu-1` says "four encodings ... interrupt remapping is not used on the PC". Line 11 says "VT-d's, per unit; AMD-Vi's ... not used". That is stale since `amdvi-ir-1`, the lane's own: its part 3 kept the line. Write one paragraph instead: "four encodings ... Interrupt remapping: VT-d's, per unit (iommu/intel.rs), and AMD-Vi's (iommu/amd.rs), through `remap`; the SMMU's is not used (an ARM machine's ITS isolates by itself); on RISC-V the MSI page table is only 'this file or none'." Keep both of the `pub use` blocks.
- **I. `kernel64/src/devices.rs`, the scan (Track D after line 1).** `gfx-intel-1` sizes the BARs into `bars`, says a display controller, and pushes. `rv-iommu-2` skips the kernel's own IOMMU function, then pushes. A keep-both pushes every function's BARs twice. It compiles, but it is wrong. Write it as:

  ```rust
  if !GATE.lock().may_hand_out(d.address) {
      kprintln!("[pci] {}: the IOMMU - kept by the kernel, not handed to init", d.address);
      continue;
  }
  let bars = size_bars(&mut config, d);
  if d.class == 0x03 {
      say_display(&mut config, d, &bars);
  }
  BARS.lock().push((d.address, bars));
  ```

- **T. The rest of Track D's stack after line 11:**
  - `pci.rs`: `vtd-ir-2`'s `interrupt_source` and its tests, beside `rv-iommu-2`'s `Gate` and its tests. Keep both. Two `}` are shared (A's case): after `Err("a loop of bridges")`, and after the test `a_walk_that_cannot_decide_says_why`.
  - `selftest.rs`: write one `pub use system::{console_cost, pressure, serial, smp, wakeups};` and one `pub use user::{debugger, files, ipc, kill, user};`, then `rv-iommu-2`'s `#[cfg(any(target_arch = "aarch64", target_arch = "riscv64"))]` for `disk`.
  - `main.rs`: keep both (the TSC rate's thread from line 6, and `selftest::debugger()`).
  - With H and I, the kernel checks clean for x86-64, AArch64 and RISC-V, and its library's host tests too.
- **J. `kernel64/src/arch/x86_64/platform.rs` (`usb-pin-1`, Track C's K14 stack, after line 11).** Keep `vtd-ir-2`'s `remap_interrupts` and K14's `wire_gsi`, one after the other. The `}` between them is shared (A's case). Nothing else is needed. `wire_gsi` routes through `IoApic::route`, which since `vtd-ir-2` asks the IOMMU for an entry when remapping is on. So a PCI pin gets an interrupt entry like an ISA line. That is read from the code, not booted: see the night tests.
- **K. `devices/src/lib.rs` (`usb-pin-1`, `power-usb-1`, the ahci stack: Track C's `thermal-1` against line 13's `usb-suspend-1`).** Both add `extern crate alloc;`. Keep one, before both sides' modules (`usb_power`; `power`, `acpi_battery`, `acpi_ec`, `acpi_thermal`).
- **L. `user/src/bin/usb.rs`'s startup handles comment (`usb-pin-1` after line 13).**
  - `usb-pin-1` was written on `main`'s list, where handle 6 was the interrupt.
  - Line 13 made 6 `usbserial`'s channel and 7 power's policy. Its note says the interrupt is asked of the handle (K75).

  Keep line 13's list and note, and add `usb-pin-1`'s words to the note: "The controller's interrupt - MSI, MSI-X, or its pin where init routed it (K14, usb-pin-1) - is asked of its handle (K75); none, and it is polled." The code (`claim_pci(..., &[MSI, MSIX, WIRED], ...)`) merged by itself, and `user` checks clean.
- **M. `usb/src/tests/mod.rs` (`usb-pin-1` after line 14).** Its pin test goes after `mod disks`'s closing `}` (A's case).
- **N. `kernel64/scripts/usb-test.sh`, q35's stick behind the hub (`usb-volid-1`, `mnt-usb-1`).** Both make that stick 16 MiB (`32768 sectors (16 MiB)`). Line 13 added the network adapter's three checks after the old 12 MiB line. Take the 16 MiB line, then keep the network adapter's lines.
- **O. `kernel64/src/main.rs` (`usb-volid-1`, Track D's `crash-rec-2` under it).** That stack puts the selftests under `if selftest::full() { ... }`. Line 7 added `selftest::console_cost()` after `selftest::serial()`, twice (x86 and AArch64). Put `console_cost()` inside the `if`, after `serial()`, in both places.
- **P. `kernel64/src/devices.rs` (`usb-volid-1`).** `gfx-intel-1`'s `say_display` beside the other side's functions. Keep both.
- **Q. `user/src/bin/init.rs`, the display's INFO (`touch-2`, `usb-touch-1`: Track F's `desktop-8` under `touch-1`).**
  - Line 2 reads the framebuffer from `screen_now.get()`, as `mode` may change it.
  - `desktop-8` writes INFO as a `Vec` with the monitors after it, for the display only.

  Take `desktop-8`'s `Vec` form, reading `fb` from `screen_now.get()`. Write the comment above the wait list once, naming the GPU's driver too.
- **R. `user/src/bin/init.rs` (`power-usb-1`, Track C's power stack).** The `system` handle split in three (`system`, `system.debug`, `system.power`) sits right before `named`. Keep it, then `named` with its count made again, as in E.
- **U. `usb/src/class.rs`'s numbers (`usb-iso-1`, `watchdog-1`: Track C's `devices.md` J).** Line 13 numbers the messages 10 to 16 (`SERIAL_OUT`, `NET_IN`, `NET_OUT`, `NET_DROPPED`, `COMMAND`, `ACL_IN`, `ACL_OUT`) and the kinds of device 4 to 8 (`SERIAL_FTDI`, `SERIAL_CDC_ACM`, `REPORT_DEVICE`, `NETWORK`, `RADIO`). Written on `main`, `usb-iso-1` took message 10 for `ISO` and kind 4 for `SPEAKER`, and `watchdog-1` message 10 for `DUMP`. Keep every message and kind, with **`ISO` 17, `DUMP` 18 and `SPEAKER` 9**: Track E's yes (2026-12-11). The kind's collision is not a textual conflict - two `const`s of one value, each matched in `decode` - and `cargo check` gives only a warning (an unreachable pattern): a speaker would be read as an FTDI adapter. The other branches of this plan that touch the file (`usb-touch-1`, `net-usb-1`, `usb-suspend-1`, `hub-suspend-1`) add only line 13's own numbers.
- **S. Track C's ahci stack against lines 5, 11 and 12: not mechanical.**
  - `ahci-4kn-1` rewrote how a command is sent:
    - `issue` became `issue_fis`, `issue_list` and `wait_for_end`;
    - `send(n, fis, bytes, write)` became `send_list(n, fis, &[(offset in the DMA memory, bytes)], write)`;
    - `begin` became `queue`, with a scratch buffer around a read that is not on a 4 KiB sector's edges.
  - Against it, line 11 (`iommu-2`'s K80) added `begin_at(..., data: u64)`, the data at an IOMMU address that is not in the DMA memory. Line 12 checks it with `prd_can_say`.
  - Line 5 added TRIM (`Identity::trim`, `trim_ranges`, `discard`), and `nvme`'s Dataset Management. Track C added `hipm`, `dipm`, `sata_capability`, `firmware`, `logical` and the LPM and APST code at the same places in `ahci` and `nvme`.

  The resolution:
  - give `send_list` physical addresses rather than DMA offsets, so that `begin_at` can pass its own;
  - in `begin_at`, put the scratch pieces around the client's memory when a read is not on the edges (and refuse such a write, as `begin` does);
  - send `discard`'s range block through `issue_list`;
  - give `Identity` and the `nvme` structures both sides' fields.

  `rv-iommu-2` carries `iommu-2` to `-4`, so the same work falls to whichever of the three stacks comes second. It wants host tests: `ahci`'s `cargo test`, with a 4Kn disk through `begin_at`. **Proposal:** a small branch before the night, `ahci-4kn-iommu` on `ahci-4kn-1` with lines 5, 11 and 12 merged in and this port done and tested. Then the night's merges of the three stacks are mechanical. Until then, the runner should merge Track C's ahci stack and this lane's lines 11 and 12 on different nights, not one after the other.

  **Done: `ahci-4kn-iommu`** (TheTaaJ 11f456e6, TheKernel 3a2e8fe; its journal has the details). `send_list` takes the HBA's addresses. `begin_at` takes only a transfer on a 4Kn disk's sector edges; the others go through the slot, whose read-modify-write stays, since `install`, the shell and FAT write single 512-byte sectors. A resend keeps the client's memory (`issued_at`); Track C's `ahci-4kn-iommu-resend` (951d2bb38, a host test of it, stacked on this branch) merges right after it. TRIM on a 4Kn disk names only whole disk sectors, in the disk's own numbers. B is resolved in it. With it merged, Track C's ahci stack and this lane's lines 5, 11 and 12 merge mechanically in any order after it, and the earlier advice (different nights) no longer applies.

  **The branch's place (corrected 2026-12-11).** `ahci-4kn-1` carries Track C's power stack (row above), so `ahci-4kn-iommu` does too. It takes `ahci-4kn-1`'s line in `devices.md` (29), after that plan's lines 1 to 28, and after this plan's lines 5, 11 and 12, which it contains. Merged earlier, it would bring the power stack in out of its order.

## What the merged whole was checked with

The trial ended with lines 1 to 14 merged and A to G resolved (TheTaaJ, and TheKernel at the merge of every line's kernel). It was then checked with:

- `cargo check --release` of the kernel for x86-64 and AArch64: clean.
- `cargo check --lib --tests` of the kernel library for the host: clean.
- `cargo check --release` of `user`, for `x86_64-unknown-none` and `aarch64-unknown-none-softfloat`, and of `libc`: clean.
- `cargo check --tests` of `usb`, `ahci`, `bluetooth`, `sdhci`, `aml`, `bochs`, `gfx`, `hid`, `input`, `virtio`, `nvme`, `registry`: clean once A and C were resolved by hand.
- `idl check`: passes (F).
- `tools/lanes-check.py`: passes.

The cross-lane rows were each tried alone on top of that:

- `rv-iommu-2` (H, I, T): the kernel for x86-64, AArch64 and RISC-V, and its host tests.
- `usb-pin-1` (J to M): the kernel for x86-64 and AArch64, its host tests, the `usb` and `devices` tests, and `user` for x86-64.
- `ahci-4kn-1` (S): stopped at the conflict.
- The rest: only listed, not checked.

No build, image or boot: those are the night's.

## Each branch's boot tests for the night

From the journals, shortened: the journal has the exact lines to look for.

| Line / branch | Boot tests |
|---|---|
| 1 `gfx-intel-1` | `boot64-test` (the `[pci]` display controller line), `screen64-test`, `gui64-test` |
| 2 `gfx-bochs-1` | `mode64-test` (new: `mode 800x600`, `mode 1280x800`, the screen saved each time), `screen64-test`, `boot64-test` |
| 3 `wifi-card-1` | none (a design note) |
| 4 `acpi-aml-1` | `kernel64-test` (the `aml` crate's tests, big-endian too); no boot |
| 5 `blk-discard-1` | `discard64-test` (new: virtio-blk, NVMe and AHCI, the images read back), `boot64-test`, `aarch64-test` |
| 6 `tsc-1` to `-3` | `boot64-test`, `smp64-test`, under KVM and TCG (the TSC's rate lines; the "tsc rate" thread stays, so `ps` counts are unchanged) |
| 7, 8 `console-fast-1`, `vconsole-1` | `boot64-test`, `fault64-test`, `crash64-test`, `log64-test`, `smp64-test` |
| 9 `dbc-1` | `kernel64-test`, `usb64-test` |
| 10 `devices-sd-1`, `-2` | `sdhci64-test` |
| 11 `iommu-2`, `-3`, `vtd-ir-2`, `amdvi-ir-1` | `iommu64-test`, `intremap64-test` (VT-d with several units; AMD-Vi says its tables are set up, not that devices are isolated), `aarch64-smmu-test`, `aarch64-pci-test`, `smp64-test`, `boot64-test` |
| 12 `iommu-4` | `aarch64-pci-test` with `SMMU=1` (edu refused), `aarch64-smmu-test`, `aarch64-noncoherent-test`, `aarch64-its-test`, `iommu64-test` (the v2m line: in the journal) |
| 12a `sdhci-k80-1` | `iommu64-test` (its new SD boot, `build/iommu64.log.sdhci`: the K80 line, `disk check`, the copy read back), `sdhci64-test` (no IOMMU: copied as before) |
| 13 the USB classes and Bluetooth | `usb64-test` (the serial adapter and the log out of it, the tablet in the report protocol, usbnet's CDC-ECM, usbbt and btd started), `stick64-test`, `aarch64-usb-test`; `kernel64-test` (the `usb`, `bluetooth` and `hid` tests); `tools/fuzz.sh` `bt_l2cap`, `bt_sdp`, `bt_adv` if the night fuzzes |
| 14 `usb-disk-1` | `usb64-test` (two sticks: `usb.disk` and `usb.disk.2`, init registering both), `stick64-test` |
| `usb-pin-1` | `prt64-test` (xHCI with `msi=off,msix=off`: `INTD# of 00:08`, `its pin's interrupts (wired)`, `[usbhid] port N: keys`), `usb64-test`. Once line 11 is in too: `prt64-test` and `intremap64-test` together - a wired PCI pin through VT-d's remapping is not booted anywhere yet (J) |
| `usb-disk-2`, `usb-volid-1` | `stick64-test`, `usb64-test`, `aarch64-uefi-test`, `aarch64-menu-test` |
| `mnt-usb-1` | `mntusb64-test`, `usb64-test`, `longnames64-test` |
| `touch-2`, `usb-touch-1` | `aarch64-touch-test`; `usb64-test` for `usb-touch-1` |
| `power-usb-1` | `boot64-test` and `usb64-test`: the power service's `USB selective suspend` line, and the bus's `selective suspend: devices nobody drives` (only once `grant usb.power.rx receive` has TheJat-WSL's yes) |
| `net-usb-1` | TheJat-WSL's plan |

## Not in this plan

- **The superseded branches:** `smmu-1`, `k80-nvme-1`, `k80-nvme-2`, `k80-ahci-1`, `k80-blk-1`, `vtd-ir-1` (above).
- **Waiting:** `bt-5` (bonds, on TheJat-WSL's `wifi-2` and keyd's Lend, mailbox 160) and `bt-6`, not written yet.
- **Track C's branches** in this lane's area: `ahci-*`, `k14-prt-*`, `blk-pin-1`, `gpu-pin-*`, `usb-suspend-1`, `hub-suspend-1`. They are in Track C's plan. `usb-suspend-1` and `hub-suspend-1` come in with line 13.

## How it was tried

1. In a throwaway directory, `~/scratch-taaj/trackE/trial` (deleted after), make a detached worktree of TheTaaJ at `origin/main` and one of TheKernel at main's kernel.
2. For each line, merge that branch's kernel commit (its TheTaaJ commit's `kernel` pointer) into the kernel worktree, then the branch into the TheTaaJ worktree. Set the `kernel` pointer to the kernel merge.
3. When a file conflicted, it was merged keeping both sides (`git merge-file --union`) so the trial could go on, and the conflict was listed. Then each was read, and resolved by hand where the union was wrong (A to G).
4. A first trial took the usb chain one branch at a time. It is the reason for line 13's note, and was thrown away.
5. `cargo check` as above:
   - with the kernel worktree beside the TheTaaJ one (its `../../heap` and the others);
   - with empty placeholder files for the user programs and C programs the kernel's `include_bytes!` reads (no build).
6. Each cross-lane branch was then merged alone onto the result of step 3, and its conflicts listed. `rv-iommu-2` and `usb-pin-1` were resolved and checked; `ahci-4kn-1` was stopped at S.

No pushes, no builds beyond `cargo check`, no disk images, nothing in the first checkout.
