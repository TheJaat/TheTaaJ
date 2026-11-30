# Pictures taken before, or during, the drawing

*Journal entry #NNN · a test fix, MaK-WSL/desktop of 2026-11-30: `aarch64-gui-test`'s zoom check (K127, entry 229) and `aarch64-edit-test`'s pictures of the menu and the dialog (K118, K121, entry 239), written on MaK-WSL.*

## Why

During entry 241's `make test64`, `aarch64-gui-test` failed: "zoom 2 did not show every desktop pixel as a 2x2 square". The check reads QEMU's picture of the screen after `display zoom 2` and requires every pair of rows and every pair of columns to be one colour.

## The cause

**What the failing picture shows.** Only 4 pixels break the rule: one row of the panel (row 16, at x 306, 486, 494 and 674). The row under it is the same as that row, and the other 767 rows are whole squares.

**Why that happens.** In zoom, every change on the screen makes the display copy the whole magnified screen again (`present_zoomed`, `copy_scaled_at`). On the emulated AArch64 that copy is slow. QEMU's `screendump` reads the framebuffer whenever it is asked, so it can catch a copy half done. That is a torn picture: one part of the screen from the old frame and the rest from the new. The rows not yet copied hold the old frame's pixels, which are squares of a different picture.

**How long it has been there.** The race has been there since the check went in (entry 229). It shows only when something on the screen changes just as the picture is taken. The same part passed when run again alone.

## The fix

- **Three pictures:** gui-test takes three pictures of the magnified screen, one after another (`zoom.ppm`, `zoom-b.ppm`, `zoom-c.ppm`).
- **The check passes if any one of them is all 2x2 squares.** A torn copy is gone by the next picture; a magnifier that drew wrong would be wrong in all three, and still fails.
- **A torn picture is said:** "zoom: torn, and another picture whole", with the row it broke on.
- **The display itself is unchanged.** A screen a person looks at shows the next frame a moment later, so the tearing is the test's problem, not the user's.

## Bugs

**1. A picture taken while the zoomed screen was being copied** (since entry 229).
- **Evidence:** in entry 241's `make test64`, `build/aarch64/gui.log`: "the 2x2 squares starting on row 16 are not one colour each". 4 pixels in one row; every other row whole.
- **Cause:** the race above.
- **Fix:** three pictures, any one whole.
- **Proof:** the new check, run by hand on a picture with one pixel changed beside whole ones, passes, and says which was torn. Three torn pictures fail it, and three whole ones pass. `gui64-test` and `aarch64-gui-test` passed.

**2. The menu's and the dialog's pictures could come before the drawing** (entry 239, mine).
- **Evidence:** this branch's first `make test64`: `aarch64-edit-test` failed with "check-pixels: the dialog's edge at (322, 555) is 283044, not E8A838". The panel's colour was where the dialog's edge should have been.
- **Cause:** the picture waited for `[edit] menu: Search Go to line`, which `edit` logs when the entry is chosen, before it draws the dialog. On the emulated AArch64 the picture came first. The menu's picture had no wait at all: it was taken straight after the keys.
- **Fix:**
  - `edit` logs what lies over its text once it has drawn it, whenever that changes: `drawn: the Search menu with Go to line selected`, `drawn: dialog 4` (numbered, so a wait for the fourth does not match the first), `drawn: no menu or dialog`. It uses `MenuBar::open_entry`, which is new.
  - The test waits for those lines before each picture. The lines have no commas: in `see:`, a comma stands for a space.
- **Proof:** `edit64-test` and `aarch64-edit-test` passed, with no wait that ran out ("never saw").

## How I checked it

- **The check by hand** (as in the Bugs section): one torn picture of three passes with a note; three torn fail; three whole pass.
- **The boot tests:** `gui64-test` and `aarch64-gui-test` passed, with all three pictures taken.
- `make test64`, before the second fix: all but three parts passed.
  - `aarch64-edit-test` was the second bug, above.
  - **`aarch64-test`:** its 4-CPU boot (`smp4`) stopped at the kernel's own timer selftest: `10 timer interrupts took 417 ms, expected 100` (`build/aarch64/smp4.log`). Under the run's load the emulated CPU's timer interrupts came four times late. That is the sched lane's selftest, not this branch.
  - **`gdb64-test`:** failed for the second run in a row: gdb on the host could not connect to QEMU's COM2 port (`could not connect: Connection timed out`), while the kernel waited for it. `gdb-test.sh` finds a free port, closes it, and only then has QEMU listen on it; in a busy run another program can take the port in between. That is the boot lane's test; it is written here, not fixed.
- After the second fix: `make gdb64-test aarch64-test aarch64-edit-test gui64-test aarch64-gui-test`, all passed (164 s). Since the full run, only `edit` and `gui::widgets` changed, and `aarch64-edit-test` and `edit64-test` cover them.

## Testing note

```
make aarch64-gui-test
```

| Look for | You should see |
|---|---|
| `build/aarch64/gui.log.zoom.ppm`, `.zoom-b.ppm`, `.zoom-c.ppm` | The magnified desktop, three times |
| the test's output | `aarch64-gui-test passed`; a torn picture, if one was taken, as `zoom: torn, and another picture whole: ...` |

Automated: `make gui64-test`, `make aarch64-gui-test`, `make test64`.
