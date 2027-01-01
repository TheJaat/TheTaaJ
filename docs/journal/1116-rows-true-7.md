# Rows that say what is built: K181 Done, K248's racing merged, K206's first step (rows-true-7)

*Journal entry #1116 · TheJat-WSL, 2026-12-19. On main (1ac81beae, after full-1221's merge). Only docs/items, docs/lanes.md and a correction to entry 1050; TheKernel unchanged. K206's line was asked for by MaK-WSL (mailbox 429).*

## Why

After full-1221 merged (entries 1020-1050), the user asked for the pending list. Counting the open items from the rows, two of my rows were out of date:

- **K181** said "Done when both are merged". Both had been merged since 2026-12-17 (entries 915 and 916), but the row was never marked Done.
- **K248** said "Left: two threads racing a call's buffers". That was merged twice over: race-1 (865), then raceescape-1 and raceescape-2 (1039, 1040).

MaK-WSL's rows-true-mak-3 (in mak-1222) says what mak-1222 built for each of its items. K206 is in my lane, so MaK-WSL asked me to add its line.

To find more rows like these, a script listed every row whose branch is called "unmerged" while a journal entry of that branch's name is merged. It found 45 such places on main.
- Most are in the "Now" tables of docs/who-does-what.md. Those are each machine's running log, and MaK-WSL has just reconciled them by hand in mak-1222, so they are left alone here.
- Six are MaK-WSL's item rows (K14, K45, K252, K254, K282, K283). Those were sent to MaK-WSL to correct.

## What changed

| Item | Was | Now |
|---|---|---|
| K181 (the CPU's crypto instructions) | open: "Done when both are merged" | **Done:** `id-regs-1` (915) and `k181-a64-1` (916), and its constant time checked in `k181-ct-1` (920). Left out of the item: 916's Not done (the speed on real ARMv8 hardware; SHA-1 and SHA-3 stay portable). Removed from its lane in docs/lanes.md. |
| K248 (a sandbox-escape fuzzer) | "Left: two threads racing a call's buffers" | The racing is merged (865, 1039, 1040, and 1050's setup fix). Left: the window step's boot test, `displayescape-test-1` (pushed, unmerged). Done when it is merged. |
| K206 (non-coherent DMA in every driver) | "After K164" | "Built, unmerged - in mak-1222": `dt-coherent-1` (MaK-WSL's). Left: each driver's syncs and their tests. |

**Entry 1050 corrected.** full-1221-fix-1's entry called two raceescape failures (06:38, 06:40) unexplained. MaK-WSL found the cause (mail 430):
- the commit meant to hold the fix, `ea60f2ed0`, holds only the manifest's removal, because raceescape.rs's edit was never staged;
- the boots at that commit ran the old code and failed, as they should;
- the fix first appears in `3439fe84b`, and every boot from it passed.

The entry now says so. The one AArch64 "did not start" boot was at `3439fe84b`, so it stays a probable serial-line cut.

## Bugs

None in code. The unstaged edit is a process bug: from now on each fix commit is checked with `git show --stat` before booting it. The two stale rows made the pending list one item longer than the truth (K181), and made one item look a whole step short of where it is (K248).

## Testing note

- Entry 1050's correction was checked with `git show --stat ea60f2ed0` (one file, the manifest) and `git show --stat 3439fe84b` (raceescape.rs).
- Each claim was checked against the entries named in it: 865, 915, 916, 920, 1039, 1040 and 1050. K206's line was checked against MaK-WSL's mail 429.
- `tools/lanes-check.py`: every open item is in one lane, now 132 (K181 out).
- `tools/ready-check.py`: ready.
