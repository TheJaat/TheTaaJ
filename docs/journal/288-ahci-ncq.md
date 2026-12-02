# K9: NCQ - a SATA disk with 8 commands in flight

*Journal entry #288 · MaK-WSL/sched, 2026-12-02. K9's NCQ part, the next step the user agreed to after K10 (entry 287): "K9 (AHCI NCQ) next, then K195". K9's other parts - more than one disk, 4Kn disks - stay open.*

## Why

K10 (entry 287) let a driver take several disk requests at once and answer them in any order; `blk` and `nvme` took 8. `ahci` still served one at a time. A SATA disk takes up to 32 commands at once through native command queueing (NCQ) and chooses the order: a spinning disk reads what is under its heads first, and an SSD works on several at once. Without NCQ a SATA disk waits for each command before it sees the next.

## How NCQ works (what the code follows)

- **Who can:** the HBA says so in CAP bit 30 (SNCQ); the disk in IDENTIFY word 76 bit 8, with its depth less one in word 75's bits 4:0.
- **The commands:** READ FPDMA QUEUED (0x60) and WRITE FPDMA QUEUED (0x61). They are 48-bit; the sector count goes in the features register, and the count register's bits 7:3 hold the command's tag, which is its slot.
- **Issuing:** the driver sets the slot's bit in PxSACT, then in PxCI. The HBA clears PxCI's bit when the disk has taken the command, and PxSACT's when the disk's Set Device Bits FIS says it is done. A command is finished when both bits are clear.
- **Errors:** an NCQ error aborts every command the disk had not finished. Which one was at fault takes READ LOG EXT (log 10h) to learn.
- **Everything else** - IDENTIFY, FLUSH CACHE, STANDBY IMMEDIATE - is not queued, and ATA allows it only with nothing in flight.

## What changed

**The `ahci` crate:**
- **The layout:** 8 command tables of 256 bytes fill the space from 0x800 to the data at 0x1000, so the first page holds the command list, the received FIS and every table. Each slot then has its own 128 KiB data buffer. `layout::needed_for(8)` is 257 pages.
- **How deep:** the least of four: the DMA memory's slots, the HBA's command slots, the disk's queue depth, and 8. NCQ is used only when the HBA and the disk both have it, the disk is 48-bit, and the depth comes out above 1. Otherwise everything goes as before, one command at a time in slot 0.
- **`begin` and `poll`** (as `nvme`'s, entry 287):
  - `begin` sends a command and returns.
  - `poll` reports one finished command at a time, in whatever order they finish.
  - Without NCQ the same two go one command at a time, with the plain DMA commands.
  - `transfer`, `flush` and `shut_down` are built on them and wait to the end, only with nothing in flight (asserted).
- **Errors:**
  - What the disk finished before an error stays done.
  - What it had not finished fails: the first reported as the disk's error, the others as `Failure::Aborted`.
  - The port is stopped and started again (`recover`, as before).
  - A command past COMMAND_WAIT fails the same way, as `TimedOut`.
- **Interrupt status** is cleared before the look at PxCI and PxSACT, as before. With commands in flight, `send` no longer clears it, or it would lose news of the others.

**The driver** (`user/src/bin/ahci.rs`):
- It implements `Queued` and runs on `serve_queued`.
- It takes the device table's whole DMA memory, which decides the depth.
- Its log says "8 at once (NCQ)" or "one at a time".
- A failed command is logged as before ("read of sector N (+n) failed ..."), from what each slot was given.

**The device table:** `ahci` gets 257 pages (1028 KiB), up from 33.

**`disk check`** (the shell): a new check 2. It sends 8 reads of 32 sectors at once, waits for all, and compares each with the same sectors read together. It also times those 8 reads together against the same 8 one at a time, and prints:

    disk check: 8 reads in flight: A us together, B us one at a time

It now has 10 checks. `ahci-test`, `nvme-test` and `usb-test` all run it, so NVMe's queue (K10) and USB's one at a time are checked the same way.

## What was measured

`ahci-test` (QEMU, x86_64 under KVM, the image in the host's page cache): the 8 reads in flight together against the same 8 one at a time, from the new `disk check` line. 6 runs, 18 measurements: per run, pc's two `disk check`s and q35's one.

| | median | range |
|---|---|---|
| 8 in flight together | 3.6 ms | 2.4-8.0 ms |
| one at a time | 4.3 ms | 2.6-8.0 ms |

- **The gain:** about 16% at the median. Together was faster in 14 of the 18; the ratio was 0.62-0.99 in those, and 1.15-1.93 in the other 4.
- **Why it is noisy:** each figure is one try of 8 reads, about 4 ms. The test boots both machines at once on the same host, so one machine's work lands in the other's measurement.
- **Why it is small:** under QEMU the disk is a file in the host's memory, and QEMU's AHCI works through the queue on its own thread. On a real disk, the disk itself chooses the order, which is where NCQ gains most.
- **Compared with K10:** the same order of gain as `blk`'s 18% under QEMU (entry 287).

## How I checked it

- **`ahci` crate, `cargo test`:** 26 tests (7 new), against the simulated controller. The simulator now has PxSACT, issues any slot, takes queued commands, and can hold them and finish them last first; its error aborts the rest, as a disk's does.
  - When NCQ is used: the HBA, the disk and the memory all allow it, and the least of them decides the depth (7 cases).
  - 8 queued reads, all taken before any finished, finished last first: each lands in its own slot.
  - 4 queued writes from 4 slots land, and a FLUSH follows.
  - An error with 4 in flight: the one finished before it stays done; the other three fail (one with the disk's error, two aborted); the port works again.
  - Queued commands that never end time out after COMMAND_WAIT; the port is stopped, so the disk forgets them, and works again.
  - A disk without NCQ goes through `begin` and `poll` one at a time.
  - The queued FIS, field by field.
  - The 19 old tests pass unchanged: the one-at-a-time path is the old one.
- **`make ahci64-test`:** passed 9 times (3 while building, 6 measured). QEMU's ICH9 AHCI has NCQ, and so does its disk (32 deep). On both machines (a PC with an added controller, a q35 with its own) the driver says "8 at once (NCQ)", and the new check 2 passed, also through the restarted driver.
- **`make nvme64-test`, `make usb64-test`:** passed, with `disk check`'s 10 checks.
  - NVMe (K10's queue): 3.2 against 3.6, 3.6 against 5.0, and 2.6 against 4.7 ms (together against one at a time).
  - USB, one at a time: 5.9 against 5.7 and 6.1 against 5.7 ms, about the same, as it should be.
- This branch's night tests (`make test64` with main merged in): the first failed on bug 1 below; the second, after the fix, passed - all of it, in 21 min 18 s (2026-12-02 16:38).

## Bugs

No bug was found in the running system: `ahci-test` passed on its first run. One mistake of mine, which the night test caught:

**1. Three tests still expected "all 9 checks passed".**
- **Evidence:** the branch's first night test (2026-12-02 15:59) failed `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`, on the retry too, with `no output matching "^disk check: all 9 checks passed"`. Each run printed `disk check: all 10 checks passed`.
- **Cause:** I looked for the old count only in `kernel64/scripts/`. The Makefile's `EXPECT_DISK`, which those three tests share, has it too.
- **Fix:** `EXPECT_DISK` expects 10. `grep -rn "9 checks passed"` over both repositories now finds nothing outside the journal.
- **Lesson:** when a line every test checks changes, search the whole tree - the Makefile's EXPECT lists included - not one directory.
- **Proof:** the second night test, below.

**Seen once, not caused here: `aarch64-libmake-test`.**
- **What happened:** in the same night test, it failed once with "make install did not exit with code 0", and passed on the retry.
- **Not caused here:** AArch64 drives its disk with `blk`, not `ahci`, and the failure is in no other night log kept (10, 2026-12-01 to 2026-12-02).
- **Why the cause is unknown:** its log (`build/aarch64/libmake.log`) was overwritten by the passing retry.
- **To do:** the night runner should keep a failed attempt's logs before it retries. Written down as an item for the runner, not done in this branch.

## What is still missing

- **K9's other parts:** more than one disk, and 4Kn disks.
- **READ LOG EXT** after an NCQ error, to fail only the command at fault and send the others again. Today all the unfinished ones fail. The block protocol returns IO_ERROR for each, and fs treats them as it treats any failed read or write.
- **J78 (`taajfs`):** `fs` still sends one request at a time, so nothing but `disk check` uses NCQ yet.

## Testing note

`[ahci] AHCI 1.0 controller ... (12 MiB), 8 at once (NCQ), MSI interrupts`: NCQ is on, 8 deep. A controller or disk without it says "one at a time". `disk check` has 10 checks now (was 9) in `ahci-test`, `nvme-test` and `usb-test`. Its new line `disk check: 8 reads in flight: A us together, B us one at a time` is what several requests at once gain through that driver: B against A. Through `usb`, which serves one at a time, the two are about the same.
