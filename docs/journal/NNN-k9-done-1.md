# K9 (AHCI: NCQ, more than one disk, 4Kn disks) found done; its rows say so (k9-done-1)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-18 (the user: "keep developing next"; K9 was taken up as the next devices item). From `main` (85e38ce33). Rows only: docs/items/mak-wsl.md and docs/lanes.md.*

## Why

K9 was picked as the next item because docs/lanes.md still listed "AHCI: more than one disk, 4Kn disks" as open. The search before starting (`git log --all --grep=K9`, `-S 4Kn`, the journals) found every part of it already merged:

| Part | Entries | Where |
|---|---|---|
| STANDBY IMMEDIATE before power-off | 262 | `devices-storage` |
| NCQ: READ/WRITE FPDMA QUEUED, 8 in flight | 288 | `ahci-ncq` |
| READ LOG EXT: only the failed queued command fails | 704 | `ahci-ncq-log-1` |
| More than one disk: found, served by one driver, offered to the installer | 698, 699, 700 | `ahci-ports-1/2/3`; `ahci-test.sh` boots a second disk on port 4 |
| 4Kn disks behind the 512-byte block protocol; through the IOMMU; resends | 705, 706, 707 | `ahci-4kn-1`, `ahci-4kn-iommu`, `-resend` |

The item row named most of these as merged in its own notes, but never said **Done**, and the lanes row was never updated. So the lane showed work that wasn't there.

## What changed

- K9's item row now starts with **Done (entries 262, 288, 698-700, 704-707)**. It names each part, says 4Kn is checked by host tests only, and keeps the old notes as history.
- K9 is taken off the `devices` lane table in docs/lanes.md: lanes-check counts a done item still in a lane as an error.

No code changed.

## Bugs

None: rows only. (The out-of-date lanes row was itself the fault. It cost a search, nothing worse.)

## Tests

- `python3 -I tools/lanes-check.py`: every open item in one lane (136 open, 126 rows in 14 lanes).
- `journal-check.py` and `marker-check.py`: clean.

## What is still missing

- **4Kn on a real disk.** QEMU's `ide-hd` takes no logical sector above 512 bytes, so ahci's 4Kn path is checked only by its host tests (44, five of them for 4Kn, entry 705). A real 4Kn SATA disk belongs to K1-K3, the real PC.
- **Two cases in init's `start_target`** (TheJat-WSL's file, entry 700's notes): a SATA controller that isn't the system disk's doesn't offer its other disks, and a restarted ahci serves the system disk alone. They're left for when a machine needs them; whoever takes them up needs init.

## Testing note

Rows only: no boot test needed. lanes-check, journal-check and marker-check pass on this commit.
