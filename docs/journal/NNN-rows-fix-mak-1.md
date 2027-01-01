# MaK-WSL's item rows made true after the OS audit: "unmerged" branches given their entries, K217, K275, K232, K12, K13, K31, K133, J76, J89, K105, the real PC list, and J59, K211, K16, K282 and K284 done (rows-fix-mak-1)

*Journal entry · MaK-WSL, 2027-01-01. On origin/main (fab70a843). docs/items, docs/lanes.md and docs/milestones/real-pc-list.md only: no code. From the OS audit on `os-audit-1` (`docs/audit/full-os-audit.md`, section 16), for the rows that are MaK-WSL's; TheJat-WSL's were made true on `rows-fix-3` (8ab70c5af), which this branch does not touch.*

## Why

The audit found rows in docs/items that still call a branch "unmerged" when its journal has a number on main, and rows whose status disagrees with the code. A row is where a reader looks first for where an item stands. rows-fix-3 fixed TheJat-WSL's 47; this branch fixes MaK-WSL's: the rest of section 16's list, the rows TheJat-WSL's checker left for MaK-WSL (mailbox 711: J59, K237, K242, K253, K133, K223, K2, K281 and K72's watchdog-idle-1), and K16, K282 and K283, which say "unmerged" in the same way.

Every number written was looked up in `docs/journal` on main (the branch in its file name), and every branch still on origin was checked with `git merge-base --is-ancestor origin/BRANCH origin/main`. The audit's claims were each checked against the code before writing.

## What changed

**"Unmerged" made "merged", with the entry, in 42 rows.** Each branch a row called unmerged, or gave a `NNN-` journal, whose journal is numbered on main now carries its entry, in rows-fix-3's words: "Built, merged with mak-1222 (2026-12-18/19; entries 1051-1148)" and each branch's own number beside it (for example semopen-2 1086, settings-sound-2 1081, midi-1 1089, threads-sched-2 1098, menu-edit-1 1071, nmi-watchdog-1 1051, usb-hub-deep-1 1069, doorbell-1 1059); `NNN-x` and "journal NNN-x" made "entry N". The rows: J25, J57, J59, J97, J110, K2, K13, K16, K27, K45, K72, K76, K79, K80, K94, K133, K158, K185, K211, K212, K216, K217, K220, K221, K223, K229, K232, K234, K237, K242, K245, K252, K253, K254, K268, K270, K272, K274, K275, K279, K281, K284. In docs/lanes.md the same for the lines of K76, K212, K252 and K283.

**Other rows, each checked against the code:**

| Row | It said | Now | Evidence |
|---|---|---|---|
| J59, K211 | "nothing - done once it is merged" (named-sem-1 unmerged) | **Done (entry 1164)**; out of the sched lane | `1164-named-sem-1.md`; origin/named-sem-1 in main |
| K284 | "Built, unmerged" (hwcap-1) | **Done (entry 980)**; out of the sched lane | `980-hwcap-1.md`; `CPU_FEATURES` (100) and `getauxval` on main |
| K16 | k16-1 unmerged | **Done (entries 264, 993)**; out of the devices lane | `993-k16-1.md`; the row's other half was 264 |
| K282 | "nothing of the item once merged" | **Done (entries 929, 953, 988)**; out of the sched lane | all three journals numbered |
| K13 | "Complete once that is merged" | a state line: both merged (858, 1385), complete on QEMU | `858-k13-s5-1.md`, `1385-k13-pci-1.md` |
| K12 | "Left: BIOS boot of it, a real PC" | BIOS boot done (316); left: a real PC | `user/src/bin/install.rs` calls `taajfs::partition::bios_boot`; entry 316's `install64-test` boots the installed disk by SeaBIOS |
| K31 | "No resolv.conf, hosts file or IPv6 yet" | hosts (504) and AAAA/PTR (505) done; left: resolv.conf | `net/src/hosts.rs`, `net/src/dns.rs` TYPE_AAAA; no `resolv.conf` in the code |
| K217 | the 2026-12-23 line "Left: Intel/AMD/NVIDIA drivers" | Intel's mode setting merged (1393, 1476), host-tested only; left: AMD, NVIDIA, Intel on a real display | `devices/src/intel_display/` |
| K275 | the 2026-12-23 line "Left: Theme stable, GTK/Qt" | only GTK left (1528, 1561, 1564) | `ports/qt`; no GTK in `ports/` |
| K232 | the 2026-12-23 line "Left: per-monitor scale, drawing at scale, placement, hotplug" | the rest is small-display-1's "Left after it" | 1394, 1395, 1474, 1544 and its Not done |
| K133 | "what else recovery should leave out" | a state line saying what a recovery start is today | `user/services/*.service`: `unless recovery` in net, card, usbnet, wlan, btd, btsim only; init's "recovery" word |
| J76 | "Nothing enforces them yet (K108)" | nor will K108: access goes by views | `docs/design/users.md` (OPEN_VIEW; entries 839-861) |
| J89 | 12.9% (x86_64), 13.1% (AArch64) | those were entry 197's first run; now 274 and 269 of 423 (65%, 64%) | `tools/conformance-x86_64.txt`, `-aarch64.txt`, column 2 |
| K105 | 39 manifests | 146 now; mounts still left | `user/manifests/*.manifest`; `servicefile::manifest` reads only `uses`, `swap`, `carries` |
| K212 | k212-images-2 "not booted" | merged (1289) | `1289-k212-images-2.md`; k212-shared-images-1 1233 |
| real-pc-list, step 2 | "two USB controllers are driven, a third is not"; "A touchpad has no driver yet" | four driven, a fifth not; the touchpad by I2C-HID, never on a real one | `devices/drivers.table` (`kind usb 4`); `devices/src/i2c_hid.rs`, entries 1278, 1516, 1517 |
| K72, K223 | watchdog-idle-1 with no journal | entry 1097 (its journal is `1097-watchdog-128.md`) | commit 2d0ce1e3c names it |
| K253 | k253-rr-1 "(pushed, not merged)" | merged since, entry 1024 | `1024-k253-rr-1.md` |
| K27 | iommu-unclaimed-1 "in full-1220" | merged, entry 1008 | `1008-iommu-unclaimed-1.md` |

**Where the audit was not right:**
- **J119:** the audit says its title's "ext4 and NTFS read-only" disagrees with the code. The title is the item's first ask; the status already says Done, and that NTFS (650-652) and ext4 (808-810) have been written since, past the ask. Nothing to correct; left as it is.
- **K12:** the audit is right that BIOS boot is done, but it was done in `boot-3` (entry 316) for K132/K134 - the row had not been told.

## Bugs

- **K76** gave entry 1517 for both k76-devmgr-1 and k76-devmgr-2 (1517 is platform-dev-1's). They are 1396 and 1515.

In all, 48 item rows, four lines of docs/lanes.md (and five taken out) and two lines of the real PC list.

## Not done

- **J119's title** left as the original ask (above).
- **The audit's "work that has no row"** (look-1, widgets-1, sdk-1, ddk-1, wireguard-1, mdns-1, smb-1, UI translation, a backup tool, ...): no rows added here. Today's new lanes add their own (K298-K305 are kept for them).
- **The "Now" tables** in docs/who-does-what.md: not touched.
- **Rows whose only stale words are the 2026-12-23 note "older 'unmerged' notes above are stale"** (K79, K158, K220, K245, K272): the note is left; it is true, and the branches it covers now say merged anyway.

## Testing note

- **How it was checked:** each number written was looked up in `docs/journal` on main by the branch in its file name; each branch on origin named as merged was checked with `git merge-base --is-ancestor origin/BRANCH origin/main` (smmu-1 and vtd-ir-1, not in main, stay "superseded: kept, not to merge"). After the edits no MaK-WSL row in the list still says "unmerged" or "NNN-" of a numbered branch, but for the 2026-12-23 note above.
- `python3 -I tools/lanes-check.py` (under a 1 GiB memory limit): "every open item is in one lane" - after J59, K211, K284, K16 and K282 were taken out of their lanes, as it asked.
- `python3 -I tools/journal-check.py` and `python3 -I tools/marker-check.py`: pass.
- `python3 -I tools/ready-check.py`: its only complaints are 12 Cargo.lock files "not in step" with "no matching package named `abi`" - the kernel submodule is not checked out in this docs-only worktree, so cargo cannot find `abi`; nothing this branch changed.
