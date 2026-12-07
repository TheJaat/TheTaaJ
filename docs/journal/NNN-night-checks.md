# Checks before the night: room on the test disks, and a branch's own parts (night-checks)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-07. The user's yes (2026-12-07) to the two checks MaK-WSL proposed after the night tests of 2026-12-05 and 2026-12-06, where most failures were found only by the night test and each cost a full run.*

## What was missing

- **No check of a test disk's room.** A disk made too full did not fail where it was made, but later, in the middle of a test, as something else:
  - 2026-12-05: the boot test's clib wrote its files with 34 blocks left, and every one FAILED;
  - std64-test said "put: no free blocks";
  - 2026-12-06: ab64-test and install64-test could not put the loader on their /boot disks.
- **No way to run a branch's own tests before the night.** A branch was queued after a build, and its new tests and changed scripts ran for the first time in the night test:
  - arch-k205's page-size boots, and la57-64-test;
  - test-day-fixes-2's wake-up line in aarch64-test;
  - desktop-2's speech64-test.

  Each of these failed in the night, and each fix waited for a full test64 again.

## What was done

**`tools/disk-room.sh DISK MIN`**:
- It reads the disk's free blocks (`tfstool ls`). It stops with the disk, its free blocks, its size and the variable to change when fewer than MIN are free.
- The Makefile runs it at the end of `make-test-disk-from`, so every test disk is checked, x86 and AArch64. It also runs after `put-boot`.
- `TEST_DISK_MIN_FREE = 192` (768 KiB). These were measured on new disks on 2026-12-07:

| Disk | Free after its files | Used by its tests (night of 2026-12-06) |
|---|---|---|
| 12 MiB, x86 | 262 blocks | up to about 90 |
| 12 MiB, AArch64 | 432 blocks | |
| 16 MiB boot disk | 1286 blocks | about 290, its long typed session |
| 24 MiB /boot disk, with the loader and kernel | 2053 blocks | |

  Every disk passes today. The next big program on the 12 MiB x86 disks will trip it, where the disk is made.

**`tools/touched-parts.py [BASE]`** lists the test64 parts a branch touches against BASE (`origin/main` by default). Each comes with its reason on stderr. A part is chosen when:
- it is new in `TEST64_PARTS`;
- a line of its Makefile rule changed;
- a file its rule names changed, by name or through a variable set to that file (`$(GROUND_C)`);
- or always, for `boot64-test` and `aarch64-test`.

TheKernel's files count too, between the two kernel pointers.

**`tools/queue-check.sh [BASE]`**, run as `flock /tmp/taaj-test64.lock tools/queue-check.sh` in the branch's tree:
1. Wants BASE merged into the branch.
2. Runs `ready-check.py --full`.
3. Runs the touched parts with `make -k`.
4. Says "ready for the night queue", or FAILED with the parts.

## How it was checked

- **`touched-parts.py` on the night's three branches, as they were queued:**

| Branch | Parts chosen | Matches the night's failures? |
|---|---|---|
| desktop-2 (1b0c06ed) | speech64-test, as new | yes |
| arch-k205 (a73c0a14) | la57-64-test, as new; aarch64-test, which names aarch64-test.sh | yes |
| test-day-fixes-2 (c7f43efc) | aarch64-test | yes, with the wake-up line |

  Not chosen: desktop-2's aarch64-ground-test. Its failure came from libc and a data layout, which no file name points to. ab64-test and install64-test were not chosen either; disk-room.sh now stops their full disks at once instead.
- **`disk-room.sh`:**
  - new x86 and AArch64 12 MiB disks and a 24 MiB /boot disk passed it (262, 432 and 2053 blocks free);
  - a 2900-block disk failed with "has 90 blocks free of 2900 (360 KiB) after its files; its tests need 192 at least (TEST_DISK_MIN_FREE)".
- **`queue-check.sh` on this branch** (83e41f94, under the test lock): ready-check "ready", touched-parts chose boot64-test and aarch64-test (this branch's changes are in no part's rule), both passed, smp64-test with them - "queue-check: passed - ready for the night queue".

## Bugs

None found yet.

## What is left

- The 12 MiB x86 disks have 262 blocks free, 70 above the minimum. Growing them means changing the ahci, nvme, usb and aarch64-pci tests, which check that size. Not done: to be asked when it trips.
- `touched-parts.py` cannot see a change's effect through a library or a data layout (desktop-2's thread-locals). The night's whole test64 stays.

## Testing note

- `flock /tmp/taaj-test64.lock tools/queue-check.sh`, in a branch's tree with main merged in: ready-check, then the parts it lists, then "queue-check: passed - ready for the night queue".
- `python3 tools/touched-parts.py`: the parts, and why each.
- A test disk with too little room stops `make` where it is made: "FAIL: disk-room: ... has N blocks free".
