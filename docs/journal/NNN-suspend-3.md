# Programs waited for before a suspend, with a time limit (suspend-3: K158's other half)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `power-events-1` (K159's `power.watch`, which this builds on). TheKernel: branch `suspend-3` on power-events-1's `358b0d4` (abi's constants and the suspend test).*

**TheJat-WSL's yes: mailbox 18** (their answer to 87). It covers the two new requests on power's protocol (`Hold 10`, `Ready 11`), their lock lines in `idl/abi.lock`, the generated files and the protocol test. It stacks on power-events-1, whose protocol lines they said yes to in mailbox 16 and whose shell.service line in mailbox 18.

## Why

K158 asks for suspend and resume end to end: "services told before and after, devices saved and restored, the clock corrected". suspend-1, suspend-2, devpower-1 and devpower-2 did the devices and the clock. power-events-1 tells every watcher "suspending" and "back", but waits for nobody. A program with something to do before the machine sleeps cannot get it done:
- an editor saving a document;
- a service flushing a disk it owns;
- a network client telling its peer it is going.

The coordinator's condition: one stuck program must not be able to block a suspend. A laptop whose lid is closed must sleep, or its battery dies in a bag.

I searched every branch first (`git log --all -S K158`, docs/items on every origin branch). devices-acpi (entry 264) and devpower-1 mention K158 but built nothing for services.

## What changed

- **power's protocol** (`idl/power.idl`, version 2, still unmerged; `make idl`; lock lines appended):
  - `Hold 10` (`name: text`), from a watcher on its watch channel: wait for my Ready before each suspend.
  - `Ready 11`: done, sleep now.
- **abi::power:** `HOLD`, `READY`, `SUSPEND_WAIT_MS` (2000).
- **`devices::suspend_hold::Round`:** the wait's bookkeeping, apart from the channels so the host tests it.
  - Holders are kept by index, with a deadline of SUSPEND_WAIT_MS from the start.
  - `ready`, `gone` and `over` track the round; `waiting` says who did not answer.
- **The power service, on each suspend** (asked, or by the lid):
  1. `read_holds`: each watcher's queued messages are read. A HOLD marks it a holder, by its name. A READY left from an earlier round that ended without it (it came too late) is dropped here, so it cannot answer this round.
  2. "suspending to RAM" is told to everyone.
  3. `wait_for_holders`: every holder's READY, waited for at most 2 s in all. A holder whose channel closes is not waited for.
  4. The log says what happened: `[power] suspend: 1 of 1 holders ready`, or `0 of 1 holders ready; not answered in 2000 ms, suspending anyway: powerwatch`.
  5. Then the devices, `_PTS`, S3, as before.

  Nothing is waited for where the machine cannot suspend.
- **`taaj::power_hold(watch, name)` and `taaj::power_ready(watch)`:** for any program.
- **`powerwatch [N] [hold [MS]]`:** with `hold`, it asks to be waited for, and answers MS milliseconds after it is told a suspend is coming (`powerwatch: ready after MS ms`). An MS over 2000 shows a stuck program.

## How I checked it

- **Host tests:**
  - `devices` (46, 3 new):
    - a round ends when all are ready, and a second READY, or one from a non-holder, changes nothing;
    - one stuck holder ends the round at the deadline and is named;
    - nobody holding is no wait; a holder gone is not waited for; a clock of 0 ticks a second still waits one tick.
  - `protocols` (41): Hold with its name and Ready encode as their abi bytes.
  - `abi` (62).
- **`make idl-check`:** passes.
- **Builds:** `power` and `powerwatch` for x86_64 and AArch64.

**Boot tests: for the night:** `make suspend64-test`.
- Boot 1 runs `powerwatch 3 hold 100 &` before `suspend`. It needs:
  - `[power] suspend: 1 of 1 holders ready`;
  - powerwatch told `suspending to RAM (suspending 0)`;
  - `ready after 100 ms`;
  - `... slept N s, and back (woke 1)`.
- Boot 3 (4 CPUs) runs `powerwatch 2 hold 5000 &`. It needs `0 of 1 holders ready; not answered in 2000 ms, suspending anyway: powerwatch`, and the suspend still happens. Every check that was there passes as before.

## Bugs

None was found while writing the step. One hazard was designed out before it could happen: a READY that arrives after its round has timed out would otherwise sit in the queue and answer the *next* suspend at once, skipping the wait. `read_holds` reads and drops it before each round's "suspending" is told.

Found after it was pushed (TheJat-WSL's mailbox 27, 2026-12-11), and fixed on this branch:

1. **A general protection fault after every S3 wake: the CPU went on with the wake trampoline's code selector.**
   - **Evidence:** `suspend64-test` on `origin/suspend-3` alone (TheJat-WSL's `fs-suspend-1` first found it; reproduced here under the lock). The log:
     ```text
     [acpi] suspend: awake after 3 s; interrupts, timer and PCI put back
     [clock] CPU 0 had no tick for 3010 ms
     *** CPU EXCEPTION 13: general protection fault
         error code 0x18
         rip 0xffffffff80101fa9  cs 0x0008  rflags 0x00010046
         #0  0xffffffff80101fa9  isr_common+0xa0
         #1  0xffffffff8014bd90  kernel64::power::suspend+0x260
     ```
     `isr_common+0xa0` is its `iretq`, and the error code is a selector, 0x18. `suspend+0x260` is the instruction after the "awake" line's print: the interrupt was taken there.
   - **Cause:** the firmware wakes the boot CPU in real mode. `s3_wake` reaches long mode through the AP trampoline, whose own GDT has 64-bit code at 0x18. It far-jumps there and then into `context_resume`. That restores the kernel's GDT (`lgdt`) but never reloads CS. The CPU keeps the cached descriptor and runs on as CS 0x18, which is the kernel's *user data* (DPL 3) in the kernel's GDT. The first interrupt taken in the kernel pushes CS 0x18. Its `iretq` loads it from the kernel's GDT and faults: GP(0x18).
     - Whether it struck depended on an interrupt arriving in the kernel before the thread went back to user mode (`sysret` loads CS from STAR). The clock's catch-up print after 3 s without a tick made that certain here.
     - The parked CPUs (suspend-2) wake through the same trampoline and `context_resume`, and had the same fault in waiting.
     - A hibernation's restore enters `context_resume` with CS already 0x08, so it never showed there.
   - **Fix (TheKernel `arch/x86_64/hibernate.rs`, `context_resume`):** after `ltr`, a far return to `gdt::KERNEL_CODE`, then SS, DS and ES set to `KERNEL_DATA`. FS and GS are left alone: their bases are the MSRs written right after, and loading a selector would zero them.
   - **Proof:** `suspend64-test` again: no exception, the wake's checks reached (bug 2 then showed).

2. **After the wake, the disk's driver had no interrupts: the MSI-X tables were lost.**
   - **Evidence:** the same test with bug 1 fixed got further and failed after the wake:
     ```text
     [blk] virtio disk at 00:03.0: ... MSI-X interrupts
     [fs] ready: TaajFS on the disk, ...; mounted in 4995.624 ms
     cat: before.txt: the file service is not answering
     [fs] cannot write the disk: the disk failed, or the file system on it is damaged; ...
     ```
     The mount took 5 s, against 44 ms before the sleep. The restarted driver's requests were given up on, not answered.
   - **Cause:** QEMU's S3 resets every device. `restore_pci` writes back each function's 256 bytes of configuration, and with them the MSI-X capability's enable bit. An MSI-X table, though, is in a BAR's memory, not in configuration space: after the reset every entry is empty and masked.
     - The kernel writes an entry only the first time a device is given a line (`devices::msix_to_new_line`). A driver started again after the wake (power-5) is given the line it had (`Device::interrupt`: once given, kept), so nothing wrote the table again, and the device never interrupted.
     - Bug 1 hid this: the machine never lived long enough after a wake to use the disk.
   - **Fix (TheKernel `devices.rs`, `arch/x86_64/suspend.rs`):** `msix_to_new_line` records each entry it writes (`MsixEntry`: its mapping, kept for good as the line is, its address and data). `devices::restore_msix` writes them all again. `sleep` calls it right after `restore_pci`, with decoding back on, and logs `[acpi] suspend: N MSI-X entries written again`. This is what Linux's `pci_restore_msi_state` does. No new mapping is made, and nothing is read from a reset device.
   - **Proof:** below, `suspend64-test`: `[acpi] suspend: 2 MSI-X entries written again` (1 in boot 2, e1000 on MSI), the remount after the wake in 5 ms, the file written before the sleep read after it, and the ping answered.

3. **power kept a watcher whose program had gone, until a send to it failed** (TheJat-WSL's mailbox 27).
   - **Evidence:** their `boot64-test` crashes `fs` on purpose. With fs holding a suspend, each restart added a watcher, and power counted the dead one as a holder.
   - **Cause:** a watcher was dropped only when `tell` failed to send to it, or a `read_holds` at a suspend found it closed.
   - **Fix (`user/src/bin/power.rs`):** when a WATCH comes, `read_holds` runs first. A channel whose peer has closed is ready to a wait and fails its receive, so it is dropped, and the log says `[power] N watcher(s) gone: dropped`. A HOLD read there is taken, as at a suspend; nothing else is sent on those channels.
   - **Proof:** `power` builds. The test's one holder, powerwatch, is counted once.

4. **`suspend64-test` broke on things it need not have counted** (two found here, one in mailbox 27).
   - **Evidence and cause:**
     - It wanted exactly `1 of 1 holders ready` and `0 of 1 ... powerwatch`. With fs holding too (`fs-suspend-1`) those become `2 of 2` and `1 of 2`.
     - It wanted the word `disk` in init's "restarted after the resume" line. A driver's service is named after its program (`disk.service`: `program $disk`), so it says `blk`. That check had never been reached since power-5 added it, because of bug 1.
   - **Fix (TheKernel `scripts/suspend-test.sh`):**
     - boot 1: "N of N holders ready", any N > 0, checked with awk (no grep back-references);
     - boot 3: any counts, with powerwatch among those that did not answer;
     - the disk's driver by name: `blk`, `ahci`, `nvme` or `disk`.
   - **Proof:** the patterns, tried against `1 of 1`, `2 of 2` and `1 of 2` (which must fail) and against the real log line, and then the run below.

5. **Boot 3's `threadcheck` was not on the test disk.**
   - **Evidence:** with bugs 1 and 2 fixed, boot 3 (4 CPUs) came back and every check passed but one: `unknown command: threadcheck (try help)`.
   - **Cause:** `threadcheck` is not one of `DISK_PROGRAMS`. Only the run disk (`put-program`) and `thread-test.sh`'s own disk have it. suspend-2 added the check, but its boot was left for a night that bug 1 always stopped first, so the check had never been reached.
   - **Fix (Makefile, `suspend64-test`):** `put-program` puts `threadcheck` in /bin on the test's disk, as the run disk does.
   - **Proof:** below.

**The proof of all five: `make suspend64-test`, under the lock (KVM), 2026-12-11: passed.**
- **Boot 1:** `1 of 1 holders ready`; `2 MSI-X entries written again`; init restarted `blk fs nic net kbd`; fs remounted in 5 ms; `before-sleep` and `after-the-wake` read back; the ping answered.
- **Boot 2:** the lid's suspend and wake.
- **Boot 3:** `3 of 3 other CPUs parked and started again`; `0 of 1 holders ready; ... powerwatch`; uptime on 4 CPUs; `threadcheck: ... all passed` on every check; the file and the ping.

No exception in any of the three. Before the fixes, the same test on `origin/suspend-3` failed at boot 1 with bug 1's fault.

**Does a hibernation's resume lose the MSI-X tables too? Yes. Does `restore_msix` cover it? Only half, and it is not called there yet.** Read from the code only (the coordinator's question; no boots):

- **The image's kernel is not told the devices were reset.** The resume is a whole new boot: the firmware resets every device, then a fresh kernel runs init, which runs the disk's driver to read the image, and `hibernate_restore` jumps into the image. The image's kernel goes on in `ipc::hibernate::snapshot`'s RESUMED branch, which only sets the clock and turns interrupts back on. No PCI configuration is written back, unlike S3's `restore_pci`, and no MSI-X entry is written.
- **Why it works today: one boot's order.** After the resume, power-5's restart gives each driver the line its device had in the image (`Device::interrupt`), so the table is not written then either. What the device's table holds is what the *restoring* boot's kernel wrote, if its own driver for that device ran before the restore. Boots are deterministic, so the same device usually gets the same vector in the same order, and `hibernate64-test` passes.
- **What breaks it:** any difference between the two boots. A device whose driver did not run before the restore has an empty, masked table. Other differences: another CPU count (K79 puts entry N on CPU N), another start order, or a vector taken by something else first. Then its restarted driver never gets an interrupt, as in bug 2.
- **What would cover it:**
  - **MSI-X:** `MSIX_WRITTEN` is in the image's memory, so it holds the image kernel's own entries, and `restore_msix` would write them correctly. It only needs calling in the RESUMED branch, after decoding is on.
  - **MSI, which `restore_msix` does not cover:** MSI's address and data are in configuration space. S3 gets them back through `restore_config`; a hibernation's resume has no saved configuration to write. So `msi_to_new_line` would need recording too, or the image would have to keep a `save_pci` of its own made at snapshot time and write it back.
  - **The command register (decoding, bus mastering):** set once per device (`Device::decode`), and after the resume it is as the restoring boot left it. That is the same as the image's state for every device that boot's drivers used, and not otherwise.
- **Not done here:** this branch is S3. The fix for hibernation belongs with power-4/power-5's resume. I'd suggest calling `restore_msix` in the RESUMED branch, and recording MSI's writes as MSI-X's are now.

## What is still missing

- **No holder yet among the services:** the file service (TheJat-WSL's) flushing its write-back before S3 is the obvious first. It needs `uses power.watch` in its service file, `taaj::power_hold`, and a flush on the event. Theirs to add: they will, after these branches merge (mailbox 18).
- **After the wake** nobody is waited for: "back" is told, and programs act on it as they like.
- **The 2 s is fixed** (abi). A setting could make it longer for a machine whose disks are slow to flush.

## Testing note

If suspend64-test's boot 1 fails at "power did not wait for the program that held", look for `[power] a watcher added`. If it is missing, `powerwatch` did not get `power.watch` (power-events-1's shell.service line). If boot 3's 2 s message is missing but the machine slept, power did not see the HOLD: read_holds runs only when a suspend comes, so the HOLD must be sent before it.
