# Any disk on a SATA controller can be the system's (sata-disks-1: K9, K12)

*Journal entry #NNN · MaK-WSL, 2026-12-14. On `usb-two-1`. Milestone 1 part A: what a real PC needs, built and tested in the simulated one.*

## Why

A PC's SATA disks are all on one controller. `boot-stick-1` made the system's disk the one the machine was started from, but its "Not done" had this left: init could ask a controller's driver about the disk on its first port only. A PC with two SATA disks and TheTaaJ installed on the second was taken for one started from a stick, and had no files at all.

Started from a stick, such a PC had a second gap. Only the system's SATA controller offered its further disks to the installer (entry 698 and on). With the system on the stick, one disk of the PC was offered and the others were not there.

## What it is

- **`ahci.first=N`**, a word in the options message init already sends the driver. The driver serves the Nth disk it finds (from 0) on its first channels and the others, in order, on the channels offered with them (`ahci::serving_order`). With no Nth disk it serves nothing: another disk must not be served in its name.
- **init asks every disk.** It reads from the controller's registers how many disks there may be (`ahci::disks_at_most`, beside `no_disk`), and starts the driver for each in turn. It stops at the first disk that is surely the one started from (`Internal::is_surely`: both the volume's id and the disk's identity), so a machine that starts from its first disk asks one, as before.
- **What was chosen is kept** with keeper, the number too, and sent at every start of the driver. A driver the watchdog starts again serves the same disk.
- **The installer's free names** go to the system's SATA controller, as before, or else to the first SATA controller with several disks.

## Alternatives

| | Taken | Not taken |
|---|---|---|
| How init reads a further disk | The driver started once for each, told which | One start serving all: a 1 MiB DMA buffer and two channels for each, only to read a few sectors |
| How the driver is told | A word in its options | A new message: every version of init and ahci would have to agree on it |

## Bugs

1. **A system on the second SATA disk had no files.** Evidence, cause: "Why". Proof: `satainstall64-test`, machines `second` and `kept`.
2. **Started from a stick, only one disk of a SATA controller could be installed on.** Proof: `satainstall64-test`, machine `live`, which installs on disk 2.

## Not done

- Two SATA controllers with several disks each: the second one's further disks are not offered.
- A controller with only a wired interrupt (K14) is not asked, and offers only its first disk.
- More than three disks beside the system's (`devices::TARGETS`).

## Testing note

- Automated: `make satainstall64-test` (in `make test64`): `stickinstall64-test`'s four machines with both disks on a q35's SATA controller, and the driver stalled and started again. Host: `cd ahci && cargo test` (`any_of_the_disks_can_be_the_first`, and the count in `a_controller_with_no_disk_is_told_by_reading_alone`), `cd usb && cargo test`.
- `[init] the system's disk is number N on its SATA controller` counts from 1, and is said only when it is not the first.
