# TheJat-WSL's item rows made true after MaK-WSL's OS audit: "unmerged" branches given their entries, K219, K235, K236, K109, K106, K175, K248 and a row for TaajFS pools (rows-fix-3)

*Journal entry · TheJat-WSL, 2027-01-01. On origin/main. docs/items, and K297's line in docs/lanes.md's `taajfs` table. From MaK-WSL's audit on `os-audit-1` (`docs/audit/full-os-audit.md`, section 16), for the 47 items that are TheJat-WSL's.*

## Why

The audit found 53 rows in docs/items that still call a branch "unmerged" when its journal has a number on main, and a table of rows whose status disagrees with the code. A row is where a reader looks first for where an item stands. This branch fixes the rows of TheJat-WSL's items only: J67, J100, J102, J115, J122, J29, K85, K106, K109, K166, K172, K173, K175, K180, K184, K219, K235, K236, K248, K256, K259, K261, K262, K264, K269, K17, K157, K243, K246, K247, K83, K238, K231, K271, K127, K255, K257, K258, K228, K91, K135, K25, K171, K203, K218, K251 and K88. MaK-WSL's rows in the audit's list (J25, J57, J97, K13, K217, K232, K12 and the rest) are theirs to keep.

## What changed

**"Unmerged" and "journal NNN-..." made entry numbers.** In each row every branch the row called unmerged, or gave a `NNN-` journal, whose journal is numbered on main now carries its entry: for example j67-taajfs-1 (1339), j102-reseal-1 and j102-kernel-1 (1344, 1500), j102-pkg-1 (1560), j115-files-1, j115-commit-2 and j115-rest-1 (1401, 1415, 1570), k184-rest-1 to -4 and k184-wipe-1 (1131-1134, 1338), the k261 branches (1346, 1347, 1487, 1512-1514, 1555), k269's five (1297, 1300, 1305, 1306, 1334), the power rows' m7-power-1 (1489), and "in mak-1222" (entries 1051-1148). Where a row named merged branches with no number (J100, J115's earlier steps, K166, K171-K173, K203, K264), the numbers were added beside them.

**Other stale points, each checked against the journal and the code:**
- **K219:** everything in the audit line's "Left" is merged: LE and classic pairing, bonds, HOGP, classic HID, A2DP with SBC, vendor firmware (1256-1265, 1471-1473, and 1490); `bluetooth/src/{smp,bonds,hogp,hidp,classic,a2dp,sbc,firmware}.rs` exist. Only against the simulated controller, as the audit says.
- **K235:** NetSurf in a window, over TheTaaJ's TLS, with images and fonts, is on main (1266-1269; `ports/netsurf/taaj-{fetch,image,font}.c`). What is open is WebKit WPE, in progress on webkit-1; tls12-1 noted here.
- **K236:** sc, WordGrinder and docread (1391, 1527, 1536), vplay's three steps (1491-1493) and audio-rest-1 (1529) are on main. Left: a window for installing programs (no entry builds one), hardware decoding.
- **K109:** "Built" now says "built except the installer half (`k109-3`), now MaK-WSL's `installer-gui-1`" (mailbox 668). The row also gave k109-rest-1 the entry 1122, which is k109key-1's; it is 1121.
- **K106:** the publishers' key list is MaK-WSL's `publishers-1` (mailbox 666).
- **K175:** the row stopped at k175-1. All three 32-bit ports are merged (i686, ARMv7-A and RV32: 1422-1457, 1461), with ports-32-1's list of what is still missing.
- **K248:** `displayescape-test-1` and `netescape-1`, which the row waited for, are merged (1118, 1117), so every step it names is on main. The first step's entry was given as 387 (night-b3, which fixed it); escape-1 is 381. `escape-newest-1` (MaK-WSL/sched's, told to TheJat-WSL in mailbox 364) noted as unmerged (main's `escape` still draws call numbers below 80: checked); its note is word for word the one on escape-newest-1's merge with main, so the two branches merge in either order.
- **K85:** its last "Left" was built by k85-half-1 (1465). **K88 and J29:** j29-paged-1, j29-paged-2 and k88-restart-1 (1400, 1464, 1477) page programs in from their files, which J29's "Left" still asked for.
- **K180:** keyd-lock-1's `hibernate_image_key::<Audited>` "to be `Chosen` at its merge" is done: hibernate.rs asks for `Chosen`.
- **K255:** placement by core kind is used since hybrid-place-1 (1005). **K238:** fragmented MP4 is played since k238-fmp4-1 (1284). **K218:** every branch the row describes is merged (1242, 1360, 1361, 1496, 1551-1553). **K264:** unix-named-1, unix-named-2 and pipe-pickle-1 (1503-1505). **K251, K203, K257, K258:** merged steps the rows did not name.
- **K231:** true as it stands. look-1, look-2 (pushed, unmerged) and widgets-1 (claimed) noted.

**A new row, K297**, for fs-big-1 and fs-pool-1 (the audit: "work that has no row"): TaajFS version 26 past 10.6 TiB, and pools. Both are unmerged; the row is written from their journals on their branches.

No row is newly marked done: K219 (no real radio yet), K235 (WebKit open) and K248 (escape-newest-1 unmerged) stay open, so lanes-check keeps them in their lanes. K297 is in the `taajfs` lane, as lanes-check asks of an open item.

## Bugs

- K109 named entry 1122 for k109-rest-1; it is 1121 (1122 is k109key-1, named rightly in the next sentence).
- K248 named entry 387 for escape-1; it is 381.

## Testing note

- **How it was checked:** each number written was looked up in `docs/journal` on main (the branch name in its file name and title), and every branch still on origin was checked with `git merge-base --is-ancestor origin/BRANCH origin/main`: all were in main. The three with no branch left (k127-settings-1, k271-crash-1, cargo-mirror-1) have numbered journals. Unmerged branches (escape-newest-1, fs-big-1, fs-pool-1, tls12-1, look-1, look-2, webkit-libc-1) were checked not to be in main. Each row's new journals were found by searching every entry's first lines for the item's name, and the ones missing from the row were read before writing.
- `python3 -I tools/ready-check.py`: ready.
