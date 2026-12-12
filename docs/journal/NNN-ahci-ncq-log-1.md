# AHCI: NCQ's error log - only the failed command fails, the others are sent again (ahci-ncq-log-1: K9)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. Stacked on `dmi-quirks-1`. Only `ahci/` changes; the driver and the kernel do not.*

## Why

Since NCQ (entry 288), one bad sector failed every queued command the disk still held, up to 8. The disk aborts all of them on an error, and the driver could not tell which one was at fault. Each failed with `Failure::Aborted` and came back to its client as an I/O error, although only one request had a bad sector.

## What changed

- **Reading the log.** After a queued command's error, the driver reads the disk's NCQ error log (READ LOG EXT, log 10h; ATA8-ACS). It reads it once the port has been restarted, into its own 512 bytes at `layout::LOG` (0x500, between the received FISes and the first command table), and sends it in one of the failed slots.
  - The command at fault fails, with the log's status and error bytes.
  - Every other command the disk aborted is sent again from its slot, whose data buffer it still has. `Disk` now keeps each slot's `(write, sector, count)` in `issued`.
- **Conditions, from the coordinator:**
  - **A retry limit:** a command is sent again at most `RESEND_MAX` (3) times. After that it fails with `Aborted`, so a disk that keeps failing cannot keep it going round. A new `begin` starts the slot's count again.
  - **No guess:** in any of these cases everything fails as before, one command with the disk's error and every other `Aborted`, and nothing is sent again:
    - READ LOG EXT fails or gets no answer (the port is restarted again);
    - the page's checksum is wrong;
    - it names no queued command (NQ, bit 7 of byte 0);
    - it names a tag that was not in flight.
  - **Link errors and time-outs** (no TFES) never use the log. They fail as before.
- **Each failed slot now has its own `Failure`** (`failures[]`) instead of one shared value. The old behaviour stays as the fallback.
- **`ncq_log(page, going)`:** a pure function that checks a page and gives back the tag, status and error.

## How I checked it

- **ahci host tests: 39 pass** (36 before, three new), as the coordinator asked:
  - `the_ncq_error_log_fails_only_the_command_at_fault_and_the_others_are_sent_again` (the good case): slot 2 fails with UNC; 3 had finished. Only 2 fails; 0 and 1 are sent again and read the right data.
  - `a_log_that_cannot_be_trusted_fails_every_command_as_before`: an idle tag, NQ, a wrong checksum. Each time all three fail as before and nothing is sent again, and the port works on.
  - `a_command_sent_again_resend_max_times_fails_itself`: slot 1 fails four times. Slot 0 is sent again three times and fails on the fourth.
  - The old `an_error_fails_what_the_disk_had_not_finished_and_the_port_recovers` now runs on a disk that refuses READ LOG EXT: the "log fails" fallback.
- **The simulator** gained the log. It keeps the last failed queued command's tag and error and clears them when the log is read; a disk without the log answers ABRT; a forged page can be given.
- `cargo check --release --bin ahci`.
- **Boot tests: for the night.** QEMU's AHCI does no NCQ, so `ahci-test` runs the unqueued path as before.

## Bugs

None found in this step.

## Testing note

The log is read only on a disk's own refusal of a queued command. QEMU never produces one, so the host tests are the only check until real hardware does. A disk that names a wrong tag can never make the driver send a command it did not have in flight, or fail one that had finished.
