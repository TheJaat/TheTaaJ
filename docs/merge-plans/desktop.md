# Merge plan: the desktop lane's branches (Track F)

*MaK-WSL/desktop (Track F), 2026-12-11. In the shape of `sched.md` (Track A), `drivers.md` (Track E), `terminal-shell.md` (Track B), `boot-arch.md` (Track D) and `devices.md` (Track C). It covers:*

- *the lane's branches, and the tops that carry them;*
- *what other lanes' branches they carry or meet;*
- *the order;*
- *the conflicts found by trial merges, and how to resolve each;*
- *what the merged whole was checked with;*
- *each line's night boot tests.*

Tried against `main` at c0a3b1f37 (TheKernel f077e10), with the branches as they were on origin on 2026-12-11. If any of them moves, run the trial again (see "How it was tried").

## The lane's branches: four tops

The lane has 42 unmerged branches: `desktop-3` to `-18`, `gpu-2`, `ime-1` to `-4`, `gl-1`, `-2`, `browse-1` to `-3`, `browse-plan-1`, `search-1`, `text-1`, `docs-ch15-quotes`, `hardfloat-1`, `toolkit-1`, `touch-1`, `reader-queue-1`, `layouts-1`, `video-1`, `paint-1`, `chooser-1`, `chooser-view-1`, `chooser-media-1` and `settings-layouts-1`. Two more were written for it by other tracks: Track B's `desktop-19` and `chooser-edit-1`. One is Track D's, asked for by this lane: `theme-1`.

They were written one on another, so one top carries almost all of them (checked with `git merge-base --is-ancestor`):

| Top | TheTaaJ | TheKernel | Brings of this lane | Brings of other lanes (unmerged on `main`) |
|---|---|---|---|---|
| `chooser-media-1` | 9390085ef | d1e1bf8 | every branch above except the three below, and all of `desktop-9` and `toolkit-1` but their last commits | Track B: `desktop-19` (K204's rest, written for this lane, under `chooser-1`) |
| `desktop-9` | df90f64b5 | d5dfac4 | `desktop-9`'s last commit (its additions made toolkit 1.2), on `toolkit-1`'s last two (a5c4e7768, 711fe6239) | none |
| `theme-1` | 243c89e0b | f65c300 | `desktop-4` (already in line 1) | Track D: `theme-1` itself (K231's Theme row in the settings window), `boot-5`, and `sysinfo-1` as of its TheKernel 62bb540 |
| `settings-layouts-1` | d615f95f0 | f65c300 | `settings-layouts-1` (K234: the settings window's "More layouts" row) | Track D: `theme-1` |

Track B's `chooser-edit-1` (ebb4b3f90, TheKernel 3002e9c) is line 7 of `terminal-shell.md`. It is on `chooser-1`'s tip, and it shares three texts with this lane (below), so the trial merged it too, as line 5.

## What other lanes' branches meet these

| Branch | Whose | Meets | Resolution |
|---|---|---|---|
| the K14 stack and `devpower-1` | Track C | device op 8 | `desktop-6` (line 1) claimed op 8, `DMA_PIECES`, first, in the mailbox; `devices.md` (its N) moves Track C's `POWER`, `ROUTE` and `PIN_AT_ROOT` up to 9 to 11. Nothing to do here: in the merged whole `abi::device::DMA_PIECES` is 8 the highest, and this lane adds no other device op. |
| `desktop-19` | Track B (written for this lane) | line 1 carries it (it is under `chooser-1`) | `terminal-shell.md`'s line 5 merges it on its own. If that runs first, line 1 brings only this lane's commits. Its conflicts with Track B's `term-24` (display messages, window events, `gui-test.sh`, the IDL) are `terminal-shell.md`'s A to E. |
| `chooser-edit-1` | Track B | `chooser-1`'s K279; three shared texts: K279's row in `docs/items/era-19.md`, K279's line in `docs/lanes.md`, the MaK-WSL/desktop row (and chapter 15, which merged by itself) | Line 5 here, or `terminal-shell.md`'s line 7: after line 1 either way. The shared texts: **D** and **F** below. Its `edit.rs` against `edit-3`: `terminal-shell.md`'s F. |
| `term-24`, `edit-9`, `reader-queue-term-1` | Track B | they carry `desktop-3` to `-8`, `-10`, `-11`, `ime-1`, `-2`, `gl-1`, `-2`, `gpu-2`, `browse-1` to `-3`, `hardfloat-1`, `text-1`, `docs-ch15-quotes` (`reader-queue-term-1` also `reader-queue-1`, `ime-3`, `-4`, `touch-1`) | Merged after lines 1 to 5, `term-24` conflicted in the kernel's `abi/src/lib.rs` and `gui-test.sh`, and in `idl/display.idl`, `idl/abi.lock`, the files generated from them, `docs/using-taaj.md`, the rows and `user/src/bin/edit.rs`: the files of `terminal-shell.md`'s A to F, resolved as it says. `reader-queue-term-1` merged with no conflict. The numbers do not collide: display messages THEME 21, PANE 22 (`term-24`), MONITORS 23, REDUCE_MOTION 24, DIRECTORY 25 (`term-18`), TOUCH 26, CHOSEN 27; window events SPEAK_AFTER 19, REDRAW 20, CHOSEN 21; window requests DRAG 14, OPACITY 15, CHOOSE 16, DONE 17. |
| the RISC-V chain (`arch-riscv64` to `rv-fill-fence-1`, `user-riscv64-1`, `-2`), `arch-loongarch64` | Track D | they sit on `hardfloat-1`, which line 1 carries | `boot-arch.md`'s line 5 is `hardfloat-1`. If this plan's line 1 runs first, that line brings nothing new. `rv-fill-fence-1` merged after lines 1 to 5 conflicts in the kernel's `devices.rs` and `main.rs` (against `sysinfo-1`'s lines, which line 3 brings) and in the rows: `boot-arch.md`'s P and Q. |
| `boot-5`, `sysinfo-1` | Track D | line 3 (`theme-1`) carries them | `boot-arch.md`'s lines 1 and 2. If they run first, line 3's kernel and `Makefile` conflicts (**B**) are met there instead, as its Q and R. |
| `touch-2`, `usb-touch-1` | Track E | they sit on `touch-1`, which line 1 carries | After line 1 (`drivers.md`'s first table). `drivers.md`'s Q covers `init.rs`. **One more, found here:** `usb-touch-1` against `sysinfo-1` (line 3 here, or `boot-arch.md`'s line 2): **G** below. `touch-2` merged after lines 1 to 5 with only the rows and the `kernel` pointer. |

## The order

| # | Branch | On | Item | Conflicts (kernel / TheTaaJ), against the lines before it |
|---|---|---|---|---|
| 1 | `chooser-media-1` (9390085ef) | main (main already merged in) | the lane's chain, K279's file chooser last | none: a fast-forward |
| 2 | `desktop-9` (df90f64b5) | `toolkit-1`, `desktop-8` | K236's `clock` and `calendar`, toolkit 1.2 | TheTaaJ: `gui/src/toolkit.rs`, `gui/toolkit.lock`, `docs/app-guide.md` (A) |
| 3 | `theme-1` (243c89e0b) | `sysinfo-1`, `boot-5`, `desktop-4` | K231: the settings window's Theme row (Track D's) | kernel: `kernel64/src/devices.rs` (B); TheTaaJ: `Makefile` (B), `docs/items/era-19.md` (C), rows (D), chapter 15 (E) |
| 4 | `settings-layouts-1` (d615f95f0) | `theme-1` | K234: the "More layouts" row | TheTaaJ: rows (D), chapter 15 (E) |
| 5 | `chooser-edit-1` (ebb4b3f90), Track B's | `chooser-1` | K279's rest for `edit` | kernel: the pointer only; TheTaaJ: `era-19.md`, `lanes.md` (F), rows (D) |

**Why the tops and not the 42 branches one by one.** Each branch already merged the one under it and resolved what that brought, so the tops carry those resolutions. If the runner must merge one item at a time, the order is the stack's own: each branch after the one it is on, as `git merge-base` gives it. Every branch's journal names the branch it was built on.

**Line 1 is a fast-forward**, so `main` becomes `chooser-media-1` and its kernel `d1e1bf8`. Its sweep (`kernel64-test`, the host tests) passed on 2026-12-11.

## The conflicts, and how to resolve them

Everything not named here merged by itself. `docs/who-does-what.md` takes `tools/merge-rows.py`'s merge, except the "Now" rows (D).

- **A. The toolkit's version (line 2).** Line 1 made the toolkit 2.0 (`chooser-1`'s `AppEvent::Chosen`, a change by the guide's table). `desktop-9`'s last commit made its own additions 1.2, after `toolkit-1`'s 1.1 (Track B found the two 1.1s).
  - `gui/src/toolkit.rs` (`VERSION`) and `gui/toolkit.lock`: take line 1's side, `(2, 0)` and `version 2.0`. Line 1's lock already lists every line of `desktop-9`'s (none is missing; the 2.0 lock has five more, the chooser's). `cargo test --test toolkit_api` passes on the merged whole.
  - `docs/app-guide.md`, the versions table: `desktop-9`'s 1.1 and 1.2 rows (1.1: `Looks`; 1.2: the grid, the large label, attention, notices, the timed wait), then line 1's 2.0 row. Drop line 1's 1.1 row, which put 1.1's and 1.2's additions together.
- **B. `sysinfo-1`'s lines, brought by `theme-1` (line 3).** The same two as `boot-arch.md`'s Q and R; they are met there instead if its lines 1 and 2 come first.
  - `kernel64/src/devices.rs` (`offer`): keep both, the display controller's screens' self-test (`d.class == 3`) first, then `OFFERED.lock().push((info, Arc::clone(&device)))`.
  - `Makefile`: keep both, the `APP_PROGRAMS` lines and the test film's rule first, then `DISK_PROGRAMS += sysinfo` and `lsdev` with their comments.
- **C. `docs/items/era-19.md` (line 3).** Keep both: line 1's K279 row, then the three sections `theme-1` brings ("Added 2026-12-09": K229 to K236, K269 to K274, K275). `main` does not have those sections yet; they came with d02216e66, which `boot-5` carries.
- **D. `docs/who-does-what.md`'s "Now" rows.** `merge-rows.py` merges only item rows.
  - Line 3: keep line 1's MaK-WSL/desktop row (`theme-1` did not change it), then `theme-1`'s four rows after it: three MaK-WSL/boot rows (K259 steps 1-2, K227, the theme) and MaK-WSL/sched's K212 row.
  - Lines 4 and 5: line 1's desktop row, with the branch's sentence added before `` | `gpu-2` `` and its name added at the end of the row's list (`settings-layouts-1`'s "Then `settings-layouts-1` (K234, ...)", `chooser-edit-1`'s "Then `chooser-edit-1` (K279's rest for `edit`, ...)").
  - `tools/lanes-check.py` passes after line 5.
- **E. Chapter 15 (lines 3 and 4).**
  - Line 3, first hunk: keep line 1's paragraphs (`reader-queue-1`'s "The display's words first", and the light theme, the shadows, translucency, animations and the rest after it). Take only the light theme's paragraph from `theme-1`: it adds "the settings window has a row for it, "Theme: dark / light" (theme-1)".
  - Line 3, second hunk (the programs' table): the `settings` row from `theme-1` ("the theme (dark or light)"), the `view [FILE]` row from line 1 (`chooser-view-1`'s).
  - Line 4: the same table. The `settings` row from `settings-layouts-1` (it adds the layouts "us and dvorak, and a row of more: de, fr, uk, es, it"), the `view [FILE]` row from line 1.
- **F. K279's texts (line 5, `chooser-edit-1`).**
  - `docs/items/era-19.md`: **do not take a side of the conflict.** `merge-rows.py`'s block holds the three sections of C in its base and one side, so either side loses K229 to K275. The trial did, and `lanes-check.py` caught it ("K229 (lane desktop) is not in the work list", and the rest). Take the file as it was before the merge (`git checkout --ours`, before staging), and in K279's row replace "`edit` in Track B's `chooser-edit-1`." with "`edit` in Track B's `chooser-edit-1` (journal `NNN`): with no FILE, no files of its own; Ctrl+S, Ctrl+O and Save as through the chooser; `edit FILE` as before, saved beside FILE and renamed over it." That is all `chooser-edit-1` changed in the file.
  - `docs/lanes.md`: keep one K279 line, line 1's (it names `view`, `player` and `video` done), with "(`edit`: Track B's `chooser-edit-1`)" written as ", `edit` in Track B's `chooser-edit-1`". Drop `chooser-edit-1`'s line, which still lists `view`, `video` and `player` to do.
  - `docs/using-taaj.md` and chapter 15 merged by themselves.
- **G. `kernel64/scripts/usb-test.sh`: Track E's `usb-touch-1` against `sysinfo-1` (TheKernel 62bb540).** `sysinfo-1` made the test's USB sticks 16 MiB, so its three stick lines say `32768 sectors \(16 MiB\)`. `usb-touch-1`'s side still says `24576 sectors \(12 MiB\)`, and adds the serial adapter, the tablet and the network adapter's checks. Take `usb-touch-1`'s side, with `sysinfo-1`'s `32768 sectors \(16 MiB\)` in its three stick lines. Not in `drivers.md`: met wherever `usb-touch-1` comes after `sysinfo-1` (this plan's line 3, or `boot-arch.md`'s line 2).

## What the merged whole was checked with

The trial ended with lines 1 to 5 merged and the resolutions above: 207 TheTaaJ commits over `main`, and the kernel at the merge of every line's kernel (68 commits over f077e10). It was then checked with:
- **The kernel:** `cargo check --release` for x86-64, for `aarch64-unknown-none-softfloat` (the Makefile's) and for `aarch64-unknown-none`. Clean, no warnings.
- **The kernel library and `abi`, for the host:** `cargo check --lib --tests`. Clean.
- **`user`:** `cargo check --release` for x86-64 (the hard-float target) and for AArch64 (every program but `kbd`, `port` and `gs`, as the Makefile builds). Clean. The kernel's `include_bytes!` of the programs used copies of the last built ELF files.
- **`libc`:** `cargo check --release`. Clean.
- **The crates' host tests:** `cargo check --tests` for `gui`, `gfx`, `fileserver`, `image`, `html`, `input`, `protocols` and `taajfs`. Clean, no warnings. And `gui`'s `cargo test --test toolkit_api` (the lock, A): passes.
- **The test scripts:** `bash -n` on every `kernel64/scripts/*.sh`.
- **`tools/lanes-check.py`** on the merged TheTaaJ: passes.

There was no build, image or boot: those are for the night.

## Each line's boot tests for the night

| # | Branch | The tests |
|---|---|---|
| 1 | `chooser-media-1` | the new parts, in `TEST64_PARTS`: `browse64-test`, `video64-test`, `paint64-test`, `chooser64-test`, `chooser-view64-test`, `chooser-media64-test`. The parts whose scripts the lane changed: `gui64-test` and `aarch64-gui-test` (`gui-test.sh`: every desktop step, `desktop-19`'s display crash), `screen64-test` and `aarch64-screen-test` (`desktop-6` to `-8`: the GPU, its pieces, the monitors), `deskbench64-test` (`gpu-2`), `edit64-test` and `aarch64-edit-test` (`toolkit-1`'s `greet`), `audio64-test` (`desktop-5`'s player). Then for `hardfloat-1` (every program's floating point in registers): `boot64-test`, `smp64-test`, `ipcbench64-test`, `aarch64-test`, `kernel64-test`; for `reader-queue-1`: `speech64-test`; for `text-1`: `languages64-test` |
| 2 | `desktop-9` | `gui64-test`, `aarch64-gui-test` (`clock`, `calendar`); `edit64-test` (`greet`, the toolkit's example) |
| 3 | `theme-1` | `boot-arch.md`'s for `sysinfo-1`, if they are not run yet: `sysinfo64-test`, `aarch64-sysinfo-test`, `ahci64-test`, `nvme64-test`, `usb64-test`, `aarch64-pci-test`. For the Theme row itself: `edit64-test` opens the settings window. A step clicking "light" is not written yet (the journal's "You should see" table) |
| 4 | `settings-layouts-1` | `edit64-test` (the settings window's first button has not moved) |
| 5 | `chooser-edit-1` | `chooser64-test` (its step 6), `edit64-test`, `languages64-test` (`terminal-shell.md`) |

The whole of `make test64` after line 5. Line 1 alone is most of the lane, so if the night has time for one stop between, it is after line 1.

**Waits in the new scripts.** `qemu-boot.sh`'s `see:` matches anywhere in the whole log. So the chooser's scripts wait only on lines that appear once: the chooser numbers its choices ("choice N"), and the other waits name sizes, stroke counts or the shell's prompt after a program ended. A step added to them must do the same.

**Touch:** `touch-1`'s gestures are host-tested (`gui/tests/gesture.rs`). A boot test needs a touch device: Track E's `touch-2` (`aarch64-touch-test`, `drivers.md`).

## Not in this plan

- **`desktop-2`:** merged (entry 352).
- **Track B's `desktop-19` and `chooser-edit-1`:** in `terminal-shell.md` (lines 5 and 7). Above only for the shared texts; whichever plan runs first merges them.
- **Track D's `boot-5` and `sysinfo-1`:** `boot-arch.md`'s lines 1 and 2.
- **Track E's `touch-2` and `usb-touch-1`:** `drivers.md`.

## How it was tried

1. In `~/scratch-taaj/trackF/trial` (deleted after), make a detached worktree of TheTaaJ at `origin/main`, with the kernel's worktree inside it at main's kernel (f077e10), so that its `../../` paths and the user programs' ELF files resolve.
2. For each line, merge that branch's kernel commit (its `kernel` pointer) into the kernel worktree, then the branch into the TheTaaJ worktree, and point `kernel` at the kernel merge.
   - The rows went through `tools/merge-rows.py`, the repository's merge driver (`.gitattributes`).
   - Every other conflict was resolved by hand as above, and the trial went on.
3. After line 5, Track B's `term-24`, `reader-queue-term-1`, Track D's `rv-fill-fence-1` and Track E's `touch-2` and `usb-touch-1` were each merged on top and taken back again (`git merge --abort`), only to list what they meet (the second table).
4. `cargo check` as above, with its own target directories under `~/scratch-taaj/trackF`.

No pushes, and no builds beyond `cargo check`. No disk images, nothing in the first checkout, and no boot.
