# The night's batch 9, built (night-b9)

*Journal entry #NNN · MaK-WSL (the night's batch builder), 2026-12-11, the test night. Asked for by the coordinator. On `night-b8` (1a1b673e, TheKernel 9e3ea9a, TheBootloader d7f804a), which holds batches 1 to 8. This is `docs/merge-plans/order.md`'s batch 9 (branch `night-order`, 70a45efe): the desktop, by `docs/merge-plans/desktop.md` (branch `desktop-merge-plan`) and its resolutions A to F.*

## Why

The night tests one integration branch per batch: main, then each line in order, then one full `make test64`. Building it now finds what the merge needs while there is time to fix it.

## What was done

The lines, in order. Each was merged in TheKernel first (its `kernel` commit), then in TheTaaJ, with `kernel` pointing at that step's kernel merge. Every conflict was opened once with diff3. After each step `tools/marker-check.py` and `tools/lanes-check.py`. No IDL changed in this batch.

1. **`ime-6`** (TheKernel 9f971ce), in place of `chooser-media-1`, on the coordinator's word: `chooser-media-1` now has `ime-5` and `ime-6` on top, so `ime-6` is the top of `desktop.md`'s line 1 and order.md's `ime-6`.
   - Batch 8 brought most of the line already (`chooser-1`, `desktop-19` and the rest came with `chooser-edit-1` and `reader-queue-term-1`). What was new: `chooser-view-1`, `chooser-media-1`, `ime-5`, `ime-6`.
   - K279's texts (`desktop.md`'s F, met in the other order):
     - `docs/items/era-19.md`: the sections after K127's table kept. K279's row is line 1's (view, player and video done), with "`edit` in Track B's `chooser-edit-1`" written out as F says.
     - `docs/lanes.md`: one K279 line, line 1's, with ", `edit` in Track B's `chooser-edit-1`".
   - D: one MaK-WSL/desktop row with both sides' sentences: `chooser-edit-1`'s, then the coordinator's two fixes on `chooser-1`, `chooser-view-1`, `chooser-media-1`, `ime-5`, `ime-6`; every name in the list.
2. **`desktop-9`** (TheKernel d5dfac4, already in): A.
   - The toolkit stays 2.0 (`VERSION` and `toolkit.lock`).
   - `app-guide.md`'s table: 1.1 (`Looks`), 1.2 (desktop-9's), then 2.0. `cargo test --test toolkit_api` passes.
3. **`theme-1`** (TheKernel f65c300):
   - The kernel and the Makefile merged by themselves: B was met in batch 2 (`sysinfo-1`).
   - `era-19.md` (C) merged by itself.
   - E: line 1's paragraphs (reader-queue-1's "The display's words first" ...), with theme-1's light-theme paragraph. In the programs' table, theme-1's `settings` row and line 1's `view [FILE]` row.
   - D: theme-1's one row not yet in the file (MaK-WSL/boot's "The theme in the settings window"), after the row before it on its side.
4. **`settings-layouts-1`** (TheKernel f65c300, already in):
   - E: its `settings` row (the theme and the layouts), line 1's `view [FILE]`.
   - D: its sentence and name added to the desktop row.
5. **`touch-2`** (TheKernel 377e3b9): the rows only (Track E's K232 driver row, placed after its predecessor).
   - `usb-touch-1` is not in this batch, so G (`usb-test.sh`'s stick sizes) is not met here. It is for `drivers.md`'s batch: take usb-touch-1's side with `32768 sectors \(16 MiB\)`.

**The startup handles** (night-b1's rule): audited, no change needed.
- This batch's programs (`view`, `player`, `video`, `paint`, `ime`, `settings`, `hid`, `clock`) read no startup handle by number. They take services by name (`taaj::file_service`) and the chooser's answers on a channel of their own (`taaj::chosen`).
- The desktop programs that do read by number are `display` (0 to 11), `chooser` (0, 1) and `term` (0 to 5). All use `taaj::startup_handle(n)`, which skips the group, and batch 9 does not change them.

## Bugs

None found in this batch's merge.

## Risks

- **`ime-6` stood for `chooser-media-1`** (the coordinator's word). The line was mostly in already, so only the four branches above are new here.
- **The desktop row was put together from both sides** at lines 1 and 4: each side's merge base is old, so `merge-rows.py` does not take it. Every sentence and name of both sides is in it.
- **Nothing here is booted.** The night's `make test64` is the test.

## Testing note

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors, no warnings. The host tests: 493 pass. `abi`: 77 pass.
- **`user`:** checked for x86-64, AArch64 and RISC-V: no errors, no warnings.
- **`libc`:** checked for x86-64, AArch64 and RISC-V.
- **Host tests:** `fileserver` 158, `gfx` 19, `gui` 255 (with `toolkit_api`, A), `image` 24, `input` 129 (ime-5's methods, ime-6's kanji), `protocols` 43, `ttf` 25 (ime-6's words in the CJK font), `virtio` 32.
- **The rest:** `tools/lanes-check.py`, `tools/marker-check.py`, `tools/journal-check.py`. `ready-check --full` is not run here: the runner runs it before the batch's test64 (the coordinator's word).
- **The night's boot tests** (`desktop.md`'s table):
  - `browse64-test`, `video64-test`, `paint64-test`, `chooser64-test`, `chooser-view64-test`, `chooser-media64-test`;
  - `gui64-test` and `aarch64-gui-test` (`clock`, `calendar`, ime-5's and ime-6's steps), `screen64-test`;
  - `edit64-test` (the settings window, `greet`), `languages64-test`, `aarch64-touch-test` (touch-2).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b8`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). It merged with no conflict.
