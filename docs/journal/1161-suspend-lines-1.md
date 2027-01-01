# The wake's log lines kept: vconsole sets up its reset device again and finishes its batch when stopped, and the kernel writes PCI back before the other CPUs run (suspend-lines-1)

*Journal entry #1161 · a test failure hunted. Written on MaK-WSL/sched, 2026-12-20. Found on `mak-1222` (5b4ea6c88); moved onto main (cdb77dd16) after full-1222 merged. TheKernel: kernel64/src/arch/x86_64/suspend.rs (the order of the wake's steps). TheTaaJ: user/src/bin/vconsole.rs. No change to logd, init, the power service or the test.*

*Searched first: `git log --all -S"again_if_reset"`, `--grep=vconsole`, and the vconsole-*, K280, suspend-* and s3-* journals. Nothing had handled a console device reset under its driver. The order of `unpark_others` and `restore_pci` is s3-msrs-1's and suspend-2's, and is the same on main.*

## Why

TheJat-WSL's night test full-1222 (mails 338/339) failed `suspend64-test`, also on mak-1222 alone. The checks that failed varied from run to run:

- `the machine did not come back through the waking vector`;
- `the devices were not brought back to D0`;
- `4 CPUs: the machine did not come back`.

In every case the machine did wake: `powerwatch: ... and back (woke 1)`, `[init] woke from S3: restarted after the resume: ...`, `[fs] woke: nothing to redo`. What was missing were lines written just after the wake: always the kernel's `[acpi] suspend: awake after N s`, and one or another of power's `awake after`, `woke by:` and `after the wake, N device power methods run`. TheJat-WSL's bisect of full-1222's merges showed no pattern. Their theory was that logd counts a batch as carried once its `send` to vconsole succeeds, while init is restarting vconsole.

Reproduced here (KVM): **mak-1222 failed 3 of 3**, all with `the devices were not brought back to D0`. **main (1ac81beae) failed 3 of 3 as well**: twice in boot 1, once in boot 2 (`the lid's close did not suspend the machine, or it did not wake`), each with the same lines missing. So this is not a regression from mak-1222's merges (devpower-3/4 included). It is an older race that this host and full-1222's run happened to lose more often. That explains why the bisect found no pattern.

## What changed

- **The kernel's wake** (`arch/x86_64/suspend.rs`, `sleep`): every PCI function's configuration is written back (`restore_pci`) *before* the other CPUs are started again (`unpark_others`), not after. The others are still parked at that point, as they were for `pci_to_sleep` before the sleep. So it runs on the same one CPU, under the same lock: the PCI port lock, an IrqLock, which a parked CPU cannot hold. The MSI-X tables and the IOAPIC routes are restored where they were, after the others are started again. The MSI-X tables stay there because `MSIX_WRITTEN` is a plain SpinLock, which a CPU parked from an interrupt could hold.
- **vconsole** (`user/src/bin/vconsole.rs`): it reads the device's status (one register) before each batch's first buffer and after the batch's notify. If DRIVER_OK is gone, the device was reset under it. It then sets the device up again in place: `modern::start` again, the same queue memory zeroed (`wanted`), and the same queue as at the start required (otherwise it gives up, exit 3, and init restarts it). Every buffer the device had not given back is given again, in the order it was first given. vconsole first reclaims what the used ring says was taken before the reset, so nothing taken is given twice. It logs `[vconsole] the device was reset under it (a wake from sleep): set up again, N buffers it had not taken given again`. The same check runs in `put`'s wait for a free buffer: a reset device never gives one back, so without it the wait would have been 3 s a message. To give a buffer again, `Console` keeps each buffer it has given (`sent`: head, length, order), alongside `Slots`. The notify register and the transport are kept together in `Device`. The cost is one register read per batch when nothing was reset (two with the check after notify), against the one exit that a batch's notify already costs.
- **vconsole catches SIGTERM** (`taaj::stop`, k16-1's, as usbstorage does). It waits for messages with `taaj::stop::wait`, so a TERM is seen only between batches: a batch it has received is always written first. Told to stop, it notifies, and waits (a second at most) until the device has given back every buffer (`finish`). Its end closes the device's handle and the kernel turns bus mastering off, so a buffer the host had not read yet would be lost. If the device did not take them all, it logs `[vconsole] stopping: N buffers not taken by the device`. It then exits with code 0. init's line for it is unchanged (`vconsole ended on SIGTERM, in 0 ms`); the kernel's says `exited with code 0` instead of `ended by signal 15`.

## Bugs

- **The first batch of the log after an S3 wake was lost in a reset virtio console** (1 CPU and 4).
  - **Evidence:** in mak-1222's failed boot 1, the host's log goes straight from `[acpi] suspend: to S3 (SLP_TYP 1/1) ...` to `[process] 76 "net" ended by signal 15`. Nine lines are missing in between. The system log on the test disk (`tfstool get ... var/log/system.log`) has all nine, at the same millisecond:
    - `3 MSI-X entries written again`;
    - `... configuration written back`;
    - `every CPU's MSRs ...`;
    - `[acpi] suspend: awake after 3 s`;
    - power's `awake after 3 s`, `woke by: the power button` and `after the wake, 2 device power methods run`;
    - `ACPI mode ... put back`;
    - `[clock] CPU 0 had no tick for 3020 ms`.

    So the kernel and power wrote them, and the ring and logd had them. They were lost between logd and the host's file, with no `[log] ... missing` or `left out` line.
  - **Cause:** QEMU's PC resets every device when it wakes from S3: `system_wakeup` resets the machine, which is why init restarts the DMA drivers after a resume (power-5). init restarts vconsole only once power has told it of the wake. In between, logd's console thread runs every tick and sent the first batch. The old vconsole, still running, put it in a queue the reset device no longer had, and the notify was ignored. logd had sent it, so logd said CARRIED, and the kernel never took the console back. The batches after it waited in the channel for the new vconsole and came out. The window is a few milliseconds (the system log shows 2 ms from the wake to vconsole's SIGTERM), so who won varied with timing.
  - **Fix:** vconsole sees the reset (status without DRIVER_OK) and sets the device up again before writing, or gives the batch again after the notify (above). TheJat-WSL's theory was right that logd counts a batch as carried once sent. But logd cannot know that a device was reset. The driver that owns the device can, so the fix is there and logd is unchanged.
  - **Proof:** with the fix, boot 1 logs `[vconsole] the device was reset under it (a wake from sleep): set up again, 0 buffers it had not taken given again`, followed by the lines that were missing before. This is the reset seen: the status had lost DRIVER_OK. The `0` says the check before the batch caught it, before anything was put. suspend64-test passes (see Tests).
- **With 4 CPUs, user space touched devices before the kernel had written their PCI configuration back.**
  - **Evidence:** with only the vconsole fix, boot 3 (4 CPUs) failed 2 of 2 (`4 CPUs: the machine did not come back`), and nothing at all came out after the wake. The system log on the disk shows why:
    - first, still before the kernel's own wake lines, `[vconsole] the device was reset and would not start again: the device does not offer the modern interface`;
    - then five restarts by init, each with `[vconsole] the device would not start: the device does not offer the modern interface`, and `[init] vconsole ended (code 3) 5 times in 30 s - giving up on it`, all within 9 ms;
    - only after them, `[acpi] suspend: 3 of 3 other CPUs parked and started again` and `... every function's configuration written back`.

    The kernel did not take the console back from logd, because logd had nobody to say it was blocked on. So all the rest was lost.
  - **Cause:** `sleep` started the other CPUs again (`unpark_others`) and only then wrote the configuration back (`restore_pci`: the BARs and the command register, with a 10 ms wait when a device had to come back from D3hot). A started CPU returns at once to the thread it was parked in, and TheTaaJ has no freezer (Linux freezes its tasks until every device is resumed). So vconsole, on another CPU, read its device's registers while the BAR did not decode. The status read 0 and the features read 0. Without the vconsole fix, the same window let the old vconsole put a batch into a device with no BAR: another way to lose the wake's lines with 4 CPUs (TheJat-WSL's third failure).
  - **Fix:** `restore_pci` moved before `unpark_others` (above).
  - **Proof:** with both fixes, boot 3's log has `[vconsole] the device was reset under it ... set up again, 0 buffers ...` (no `would not start`), then the kernel's lines, `3 of 3 other CPUs parked and started again`, `awake after 3 s`, and the rest. Boot 3 passed in every run that reached it after this fix: 4 with this fix and the first (the fifth stopped at boot 2), 5 with all three.

- **vconsole killed while it held a batch it had received** (1 CPU).
  - **Evidence:** with the first two fixes, run 5 of 5 failed in boot 2 (the lid), with the same lines missing: `1 MSI-X entries written again` through `[clock] CPU 0 had no tick` (37.413-37.414 in the system log). The lines from 37.420 came out. There is no `[vconsole] the device was reset` line from the old vconsole anywhere in that boot. Its SIGTERM is at 37.421, one tick after logd's console thread would have sent that batch.
  - **Cause:** vconsole did not catch SIGTERM, so a TERM ended it at once, wherever it was. Here that was after `receive` had taken the batch from the channel, and before it was written: while it set the reset device up again, where every register write is a VM exit. A batch received is gone from the channel, and the new vconsole never sees it. logd had already said it carried.
  - **Fix:** SIGTERM caught, and seen only between batches; `finish` (above).
  - **Proof:** suspend64-test passes 5 of 5 after it (below). Each boot's old vconsole now `exited with code 0` at the resume.

## Tests

All under KVM on MaK-WSL, each boot under `/tmp/taaj-test64.lock`.

| Tree | suspend64-test | What failed |
|---|---|---|
| mak-1222 (5b4ea6c88), unchanged | 0 of 3 | boot 1, `the devices were not brought back to D0` (the wake's first batch gone), 3 times |
| main (1ac81beae), the control | 0 of 3 | boot 1 twice, boot 2 once (`the lid's close did not suspend the machine, or it did not wake`): the same lines gone |
| mak-1222 + the vconsole fix only | 0 of 2 | boots 1 and 2 passed; boot 3 (4 CPUs) gave up on vconsole (above) |
| mak-1222 + the vconsole reset and the kernel's order | 4 of 5 | run 5, boot 2: the third bug |
| mak-1222 + all three | **5 of 5** | - (every boot of every run has `[acpi] suspend: awake after N s` in the host's log) |

- `make boot64-test`: passed. `make power64-test`: passed. Both ran once, on the tree with all three fixes.
- Host: kernel `cargo test --lib --target x86_64-unknown-linux-gnu -q` 718 passed, 3 ignored. user `RUSTC_BOOTSTRAP=1 cargo check --release --bins`, for x86_64 and `--target aarch64-unknown-none`: clean. `cargo clippy --release --bin vconsole`: no warnings.

## What is still missing

- **The MSI-X tables and the IOAPIC routes are still restored after the other CPUs run.** A driver on another CPU that already has its interrupt could, in that short window, see one go to a zeroed MSI-X entry. Devices just reset by S3 have nothing outstanding, and their drivers are restarted by init, so no test sees it. Moving `restore_msix` first needs `MSIX_WRITTEN` to become an IrqLock: a SpinLock taken by a thread that is then parked would deadlock the boot CPU.
- **A buffer the device has not taken within `finish`'s second is still lost** when the process ends. That would be a host that did not read a notify for a whole second. It is logged (`stopping: N buffers not taken`). Not seen in any run.
- **init gives up on a driver that fails 5 times in 30 s, even when the 5 come within 9 ms.** That is what made the second bug lose the whole console. This is init's policy (TheJat-WSL's file), and it is not changed here.

## The goals

The log the tests read and a person reads is whole again across a sleep, on 1 CPU and on 4. Each fix is in the part that owns the cause:
- the device's driver knows its device was reset, and what it holds when told to stop;
- the kernel's wake decides when user space may run again.

logd and init are unchanged.

## Testing note

`make suspend64-test` five times in a row: each should pass. In `build/suspend64.log.1` and `.3`, after `[acpi] suspend: to S3`, you should see `[vconsole] the device was reset under it (a wake from sleep): set up again, 0 buffers it had not taken given again`, and `[acpi] suspend: awake after N s` in the host's log, not only in the system log on the disk. In `.3`, you should see no `would not start` and no `giving up on it`. At each resume, the old vconsole should end with `[process] N "vconsole" exited with code 0`. `make boot64-test` and `make power64-test` should pass as before.
