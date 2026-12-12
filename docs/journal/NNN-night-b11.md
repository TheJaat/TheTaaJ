# The night's batch 11, built (night-b11)

*Journal entry #NNN · MaK-WSL (the night's batch builder), 2026-12-12, the test night. Asked for by the coordinator. On `night-b10` (d3e4168e, TheKernel 87744e6, TheBootloader d7f804a), which holds batches 1 to 10. This is `docs/merge-plans/order.md`'s batch 11 (branch `night-order`, 70a45efe): the IOMMU, USB and the sticks - Track E's lines by `docs/merge-plans/drivers.md` (branch `drivers-merge-plan`), then TheJat-WSL's file system lines.*

## Why

The night tests one integration branch per batch: main, then each line in order, then one full `make test64`. Building it now finds what the merge needs while there is time to fix it.

## What was done

The lines, in order. Each was merged in TheKernel first (its `kernel` commit), then in TheTaaJ, with `kernel` pointing at that step's kernel merge. Every conflict was opened once with diff3. After each step `tools/marker-check.py` and `tools/lanes-check.py`; after each IDL change `make idl` and `make idl-check`.

1. **`amdvi-ir-1`** (TheKernel 2a2ada3; it holds `vtd-ir-2`). drivers.md's H:
   - `iommu.rs`'s `pub use` and remap blocks, both sides;
   - `main.rs`: the interrupt remapping's block, then the machine's lines;
   - `pci.rs`: both sides;
   - Track E's row replaced by its longer form, which holds the old one.
2. **`iommu-4`**: already in (batch 2).
3. **`sdhci-k80-1`** (line 12a; TheKernel cbfbbb4; it holds `devices-sd-2`). `block_service.rs`: both sides' trait methods with one closing `}` (A). Its row is placed after the row before it on its side.
4. **`bt-adv-1`** (line 13; TheKernel be5663f):
   - `usb-test.sh` (N): theirs' block - the serial adapter's, the tablet's and the network adapter's checks - with every stick at `32768 sectors \(16 MiB\)`, as sysinfo-1 made the test sticks.
   - G, the one-line lists:
     - `BIGENDIAN_WHOLE` with `sdhci` and `bluetooth`, and `hid` after `input`; `aml` kept in `_PARTS`;
     - `coverage.py` with `"hid"` after `"heap"`, `"bluetooth"` after `"usb"`, `"sdhci"` and `"aml"` kept;
     - one `shell.service` line, `uses ... screen.mode bluetooth`.
   - The Makefile: both sides' programs (`bt` after ours).
   - `idl/abi.lock`: both (F); `protocols/` and `docs/protocols/` written again by `make idl`.
   - `user/Cargo.toml`: `sdhci` and `bluetooth`. Both `Cargo.lock`s: ours, then `cargo` brought them up to date.
   - `documentation/16-security.md`: the fuzzers' list made from both sides' insertions in the base sentence (`avi`, `png_encode`; `hid_report`, `usb_net`, `bt_*`), then theirs' Bluetooth defaults.
   - `init.rs` (E): `named` counted again, 135 (109 on the base, +26 ours, +20 theirs).
   - The rows: theirs' Bluetooth rows each after its row before.
5. **`usb-suspend-1`'s own tip** (journal and row only): our row is the longer one (with `hub-suspend-1`); theirs' shorter form came back once as a new row and was taken out at the next step, so one row stays.
6. **`usb-disk-1`** (line 14; TheKernel 03653e1). D, A, E, F:
   - `usb-test.sh`: theirs' two-stick checks (named `usb.disk` and `usb.disk.2`) at 16 MiB, then our serial adapter's, tablet's and network adapter's; the q35 stick line once, at 16 MiB; the lone stick as the system's disk, at 16 MiB.
   - `usb/src/lib.rs`: `net`, `rndis`, `serial`, then `disks`. `usb/src/tests/mod.rs`: ours' tests, then theirs' `mod disks`.
   - `init.rs`: `WATCHED_OWN` 7 with one comment naming all seven (requests, power, init.services, init.power, the GPU's driver, the display driver's screens, usbstorage's names); both sides' pairs (usbserial, usbnet, usbbt, btd, `usb.power`, then `usbstorage.names.tx`); `named` 136; `stamp(service.name)` then usbstorage's names withdrawn on its restart; the wait list's GPU, screens, then usbstorage's names.
   - `idl/abi.lock`: both (`registry 1 Withdraw 7`).
7. **`usb-touch-1`** (TheKernel 1914073). desktop.md's G was already as it says: usb-touch-1's side, the sticks at `32768 sectors \(16 MiB\)`. Only its row.
8. **`usb-volid-1`** (TheKernel 1de9b75, TheBootloader bed6dcc; it holds `usb-disk-2`):
   - TheBootloader merged first (its own merge commit 290d15a, no conflicts, no `revision.h`).
   - `usb-test.sh`: ours (it already has the 16 MiB q35 line).
   - `main.rs`: the boot record handed to init (`bootdisk`) before AArch64's `power::offer`.
   - `start_init` now takes the boot record; RISC-V's call (`boot_riscv64.rs`, written after AArch64's) passes `None`, with a comment - see Bugs.
   - `init.rs`: `named` 137. Its row replaced by the longer form.
9. **`mnt-usb-1`** (TheJat-WSL; TheKernel fcac0dc):
   - `usb-test.sh`: ours.
   - `idl/files.idl`: ours' requests 99-108 in version 2, then the answer's comment with every status, `... 25 NameTooLong, 26 WouldBlock, 27 Deadlock, 28 NoMedium`.
   - `fileserver/src/lib.rs`: `WouldBlock` 26 and `Deadlock` 27 (ours), then `NoMedium` 28 (theirs), in the enum, the number's match and the words. `libc`'s mapping (`EAGAIN`, `EDEADLK`, `ENOMEDIUM`) merged by itself.
   - `idl/abi.lock`: ours (it held `registry 1 Withdraw 7` from step 6 already); generated files written again.
10. **`fat-case-1`**, 11. **`ext4-2`**: no conflicts.
12. **`usbnet-fix-1`** (TheKernel e2256e6, TheTaaJ adc65546f), before `net-usb-1` (mailbox 176/36): only its row.
13. **`net-usb-1`** (TheKernel 7cad20f): `libc/Cargo.lock` ours (unchanged by `cargo`); rows.
14. **`fat-short-1`**, 15. **`ntfs-2`**, 16. **`ntfs-4`** (it holds `ntfs-3`, mailbox 39): no conflicts.

**Left out:** TheJat-WSL's `block-arena-1` (the coordinator's word): not in `night-b11`.

**files.idl (mailbox 40):** `WriteWhole` 107 and `ReadIntoAt` 108 are under `protocol files 2` (`text16` names), and `abi.lock` has `files 2 WriteWhole 107 ...` and `files 2 ReadIntoAt 108 ...`. Checked on night-b10 and again here.

**Sections not met in this batch:**
- **U:** `usb/src/class.rs`'s numbers. It meets `usb-iso-1` and `watchdog-1` (Track C), which are not in batches 10 or 11. When they come: `ISO` 17, `DUMP` 18, `SPEAKER` 9.

**The startup handles** (night-b1's rule): audited, no change needed. The new and changed programs - `usb` (0-7, `usb.power.rx` 7 after usbserial's link 6), `usbstorage` (0-5; the boot record "always the fourth handle"), `usbserial`, `usbnet`, `usbbt`, `btd`, `usbhid`, `mnt`, `net`, `sdhci` - read their handles through `taaj::startup_handle(n)`, which skips the scheduler group, and each service file grants them in that order.

## Bugs

1. **RISC-V's kernel would not have compiled.** *Evidence:* after step 8, `start_init(&machine, screen, handed, boot_record)` in `main.rs` and `crate::start_init(&machine, screen, handed)` in `boot_riscv64.rs`. *Cause:* `usb-volid-1` gave the shared `start_init` a fourth argument for AArch64's boot record; RISC-V's boot (batch 7's line) was written against the three-argument form, so neither branch saw the other. *Fix:* RISC-V passes `None` (its loader gives no boot record yet), with a comment saying why. *Proof:* the kernel's `cargo check --release` for RISC-V, AArch64 and x86-64 is clean after it.
2. **files.idl's requests 99-108 dropped, once, in this merge.** Step 9's conflict on the answer's comment was first resolved with theirs' block whole, which dropped ours' requests above it; `make idl-check` did not catch it, but `fileserver`'s IDL test failed (`Scrub`, `Trim`, ... not in `protocols::files`). Resolved again from the conflict: ours' requests, then the comment. `fileserver`'s tests then pass. This merge's own slip, found before the push.

## Risks

- **On `night-b10a`, not `night-b10` (night-b11a).** TheKernel's side was rebuilt so no commit is authored `TheJat` (see night-b10's journal, its first risk): every TheKernel commit after night-b9's kernel (ba7759d) written again with `git filter-branch --env-filter` changing only the name `TheJat` to `The-Jat`. This batch's own kernel commits got new hashes as they descend from the re-authored ones; trees, messages and dates are as they were. `night-b11`'s TheKernel (9598657) and `night-b11a`'s (e7ebafa) have the same tree. TheTaaJ's `night-b11a` is `night-b11` with `night-b10a` merged in, `kernel` at e7ebafa, and these notes. `night-b10` and `night-b11` are left as they were: no force-push.
- **`net-usb-1` comes in after `usbnet-fix-1`**, as mailbox 176/36 asks; `usb64-test` and `net64-test` test the pair.
- **The boot record on AArch64** (step 8) is handed to init beside the command line; init reads `bootdisk` the same way on both. `usb64-test`'s stick-as-disk boot and `boot64-uefi-test` test it.
- **`usb-iso-1` and `watchdog-1`** (U's class numbers) are not in yet.
- **Nothing here is booted.** The night's `make test64` is the test.

## Testing note

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 519 pass. `abi`: 77 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V: no errors, no warnings (init's `named` of 137 and `WATCHED_OWN` 7 among them).
- **`libc`:** checked for x86-64, AArch64 and RISC-V: no errors, no warnings.
- **IDL:** `make idl`, then `make idl-check` passes.
- **Host tests:**
  - `usb` 110, `bluetooth` 46, `hid` 13, `input` 129, `virtio` 32, `registry` 25;
  - `fat` 50, `ext4` 13, `ntfs` 17, `fileserver` 166, `protocols` 44;
  - `devices` 6, `sdhci` 22, `servicefile` 14, `net` 149.
  - Warnings: `usb`'s two are in test code from 2026-11-25 and -27, as on night-b10. `net`'s one is net-usb-1's own (`let mut answer` in `stack.rs`'s tests, a `mut` not needed), left as it is.
- **The rest:** `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`. `ready-check --full` is not run here: the runner runs it before the batch's test64 (the coordinator's word).
- **The night's boot tests** (order.md):
  - `usb64-test` (the two sticks named, the lone stick as the system's disk, the serial, tablet and network adapters, a stick pulled out, 16 MiB sticks);
  - `boot64-test`, `boot64-uefi-test` (the boot disk and volume id from both loaders), `smp64-test` (the interrupt remapping);
  - `net64-test` (net-usb-1's cards coming and going), `files64-test`, the file system tests (FAT, ext4, NTFS), `sdhci64-test`, `kernel64-test`.
