# rows-true-mak-2: fourteen of MaK-WSL's item rows said "left" for work already merged - corrected, each with its entry

## Why

The work list (docs/items/*.md, with the lanes' order in docs/lanes.md) is what each session plans from. On 2026-12-18 one fork after another was sent at an item and found most or all of it already built: K79 (AArch64's spread and the ITS merged, 742), K27 (several units, AMD-Vi, the SMMU merged, 435-437), K132-K134 ("Left: BIOS" - done in boot-3, 316), J59 (robust mutexes between programs merged, 372), K18 (S3 works, 664/665 - the row said "Not built overnight"), and, among items whose rows were right but long, K231, K267 and K272. Each cost a fork's time and a report saying "already built". The user's yes (2026-12-18): "yes, build rows-true-mak-2 and push it" - row edits had been held for the user since rows-true-mak-1.

Every correction below was checked against git first: the journal entry merged in main (by its number), or the branch pushed and not merged (by its name). A row's history stays; what changed is what it says is done and what is left.

## What changed

| Row | It said | Evidence | Now |
|---|---|---|---|
| K9 | Left: more than one disk, 4Kn | 262, 288, 698-700, 704-707 | **Done** (k9-done-1, brought in) - off the `devices` lane |
| K253 | (Notes right; still in the lane) | sched-8, 688 | **Done**; k253-rr-1's extras (pushed) named - off the `sched` lane |
| K132 | Left: BIOS | boot-3, 316 | **Done** - off the `boot` lane |
| K134 | Left: BIOS | boot-3, 316 | **Done** - off the `boot` lane |
| K133 | Left: BIOS | 256, 258, 294; k133-bios-1 (in full-1220) | the BIOS menu on k133-bios-1; left: recovery's scope |
| K78 | Left: a second stick served as a disk, more classes | usb-disk-1 640, usb-volid-1 643, mnt-usb-1 644; bt-2 627, bt-3 636 | **Done**; more classes are K219, K240 - off the `devices` lane |
| K76 | two USB controllers "not merged" | usb-two-1, 822; ahci-ports 698-700 | merged; left: more controllers (init's loop, proposed in mail 388), a manager program |
| K79 | lane: "Left: the network cards' rings" | 317, 719, 742 | all merged; left: a real AArch64 move tested |
| K27 | lane: "Left: several units, AMD-Vi, the SMMU" | 435-437, 623, 624; iommu-unclaimed-1 (full-1220) | merged; left: real hardware |
| K80 | lane: "Left: the disk drivers using it" | 435, 437, 625 | disk drivers merged; left (as the item said): usb storage, network drivers |
| J59 | Left: named semaphores and robust mutexes between programs | sched-23 372, sched-7 371 | left: named semaphores only (after fs's /shm, agreed in mail 292) |
| K248 | (steps 1-2 only) | escape-net-1 884, keyescape-1 895, settingsescape-1 896; displayescape-1 (full-1220) | the steps named; left: two threads racing a call's buffers |
| K216 | (to step 5's first half) | shlib-2..11 (754, 759-767), imaged-1 753 | steps 2-5 done; left: step 6 (base libc package, clang after LLVM 23, tcc's note), step 7 |
| K18 | Not built overnight (entry 264) | suspend-1 664, suspend-2 665 | **Done** - off the `devices` lane |
| K158 | Not built overnight (entry 264) | suspend-3 670; s3-steps-1, wake-why-1, s3-msrs-1, s3-perf-1 (pushed) | built; left: bochs after S3 (init), the wait a setting, real-PC wakes |

Two of the brief's claims did not hold and are written as git says:
- **K80** is not done: the disk drivers are, but usb storage and the network drivers still copy (no journal has them through DMA_MAP).
- **K253's** item row was already right ("built in sched-8, merged"); only its lane line was stale.

## Bugs

None in code (docs only). The rows' bug, in kind: an item's row was not updated when its work merged under another item's name or a later branch, so the lanes kept listing done work.

## Tests

- `python3 -I tools/lanes-check.py`: every open item in one lane; no done item in a lane.
- `python3 -I tools/journal-check.py`: each unnumbered entry its own, with its testing note.

## What is still missing

- The other machines' rows are theirs to check.
- A rule that a merge updates its items' rows (merge-item.py could warn when an entry names an item whose row it doesn't touch).

## The goals

The work list says what is true, so no session starts on built work and every open item's "left" is the real rest.

## Testing note

Docs only: no build, no boot. lanes-check and journal-check pass on this branch.
