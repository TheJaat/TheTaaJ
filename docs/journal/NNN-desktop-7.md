# desktop-7: the lost "/" and "." found (a test's), a GPU's screens' memory sized by its outputs, and a clock and a calendar (K232, K236)

Three things, all MaK-WSL/desktop's (Track F, wave 3), on `browse-1`:

1. **The finding `browse-1` left open** (its bug 3: "/" and "." typed in gui-test's last boot never reached the shell): found. It was the test, not the keyboard - bug 1 below. The typed path is back in the test (`browse /www/index.html`), and the FINDING line is gone.
2. **A GPU's screens' memory is what its outputs need** (K232): `desktop-6` gave every GPU 32 MiB at start, one monitor or two. Now the driver asks the kernel for it itself, once it knows how many outputs the device has and their sizes: a one-output GPU at 1280x800 gets 4000 KiB.
3. **Two everyday applications on the toolkit (K236)**: `clock` (the time, a stopwatch, a timer) and `calendar` (a month at a time).

## What changed

- **`kernel/kernel64/scripts/gui-test.sh`:**
  - `keys()` is `key-names.py`, as every other boot test has it;
  - the last boot types `browse /www/index.html` again, and requires the shell to have got it as typed;
  - the boot runs `calendar 2026 2` and `clock timer 2`.
- **`user/src/bin/init.rs`:** it no longer asks for the screens' memory (`dma_pieces`) before starting the GPU's driver. Init had to guess, so it asked for the most (`devices::GPU_SCREEN_PAGES`, 32 MiB).
- **`user/src/bin/gpu.rs`:**
  - the driver reads the device's `num_scanouts` from its virtio configuration (the `device` structure, offset 8; clamped to 1..=`SCANOUTS_MAX`);
  - after GET_DISPLAY_INFO, it asks the kernel (`dma_pieces`, with the device's handle) for one resource as wide as all the outputs side by side and as tall as the tallest;
  - an enabled output counts at its own size, a disabled one at the size it gets when Ctrl+Alt+P turns it on (`devices::GPU_ADDED_SIZE`, 1024x768, the display's own `ADDED`).

  So a device with one output pays for one screen, and Ctrl+Alt+P on a two-output device still has the room it needs without asking again.
- **`gui::clock` (new, host-tested):**
  - the civil calendar from a day count (the days-from-civil algorithm, exact both ways for any `i64` year), weekdays, leap years and month lengths;
  - a month as six weeks, Monday first;
  - the time of day from `realtime_ns`, and durations as m:ss.t;
  - a `Stopwatch` and a countdown `Timer`, as state machines over a clock the caller gives.
- **`taaj::app::App::next_until(at)`:** the next event before a tick, or None at it. It is for a window that shows time passing: the toolkit had only `next()`, which waits for ever.
- **`clock` (new):**
  - it shows the time (UTC), the date, and the stopwatch or the timer;
  - Space starts and stops, R resets, T switches between the stopwatch and the timer, and the buttons do the same;
  - `clock timer SECONDS` starts a timer. When it is done, the window asks for attention (K126) and the screen reader says so;
  - the window is drawn again ten times a second while something runs, and once a second otherwise.
- **`calendar` (new):**
  - `calendar [YEAR MONTH]` shows a month in weeks, with today marked;
  - Left/Right (Page Up/Down) go a month back or on, Up/Down a year, and Home back to this month; the buttons do the same.
- **Makefile:**
  - `APP_PROGRAMS += clock` and `+= calendar`, each on its own line, with manifests (`uses windows`);
  - both are on gui64-test's disk.
- **`kernel/kernel64/scripts/screen-test.sh`:** the screens' memory is checked:
  - one output: at most 4096 KiB;
  - two outputs: 20160 to 20480 KiB.

## The measurement: the screens' memory before and after (KVM)

| GPU | Before (desktop-6) | After |
|---|---|---|
| One output, 1280x800 (`screen64-test`'s GPU boot) | 32768 KiB | 4000 KiB (1280x800x4) |
| Two outputs, 2560x1440 and a second turned on later (the two-monitor boot) | 32768 KiB | 20160 KiB (3584x1440x4) |
| No GPU (the firmware's framebuffer) | 0 | 0 |

The figures are the driver's own line: `[gpu] ... framebuffer in N pieces (K KiB)`. screen-test prints them and checks them.

## Bugs

1. **"/" and "." typed in gui-test never reached the shell (browse-1's bug 3, open until now).**
   - **Evidence:** in the last boot of `gui64-test`, `browse /www/index.html` arrived as `[shell] line: "browse wwwindexhtml"`, and `echo a/b.c` as `echo abc`. That happened before any new program ran, and only in this script: `edit64-test` types `view pics/pic.jpg` fine.
   - **Ruled out first** (browse-1's journal and the coordinator's leads):
     - the display's keyboard on the host gives "/" and "." for codes 53 and 52, also after Ctrl+Space;
     - the boot's layout: `gui64.log` switches to Dvorak and back to `us` ("[display] keyboard layout: us"), and the last boot starts afresh with no layout line, so it is US;
     - the settings service reads 0 settings, so no layout was saved;
     - letters were intact, so it was no layout's swap;
     - the input method's pass-through is not involved: the loss came before `ime` ran.
   - **Cause:** gui-test.sh had its own `keys()`, which made every character a key name (`sed 's/./& /g'`). `key-names.py` is what every other boot test uses, and turns "/" into `slash` and "." into `dot`. To `qemu-boot.sh`, a lone `/` is a step: "wait until a new keyboard driver is ready". It typed nothing, and waited up to 90 s for a driver that was not restarting. A lone `.` is no QMP qcode, so it went to the monitor's `sendkey`, which refused it. Before browse-1, no text this script typed had either character.
   - **Fix:** `keys()` calls `key-names.py`. The typed path is back (`browse /www/index.html`), and so is a check that the shell got the line as typed. The FINDING line and `echo a/b.c` are gone. browse-1's `browse DIR` (a directory opens its `index.html`) stays: it is useful.
   - **Proof:** gui64-test passes with `[shell] line: "browse /www/index.html"` (Testing, below).

2. **The first sizing counted the outputs' areas, not the resource's.**
   - **Evidence:** the first version summed width x height for each output: 2560x1440 + 1024x768 is 17472 KiB. But the resource is as wide as all the outputs together and as tall as the tallest: 3584x1440 is 20160 KiB. `relayout()` would have refused Ctrl+Alt+P ("does not fit").
   - **Cause:** the side-by-side layout (`gpu::side_by_side`) was forgotten.
   - **Fix:** the room is the sum of the widths times the tallest height.
   - **Proof:** found reading the code, before any boot. screen-test's two-monitor boot now checks 20160 KiB and the Ctrl+Alt+P layout.

3. **gui-test's clock check pressed Space for the stopwatch while the timer was shown.**
   - **Evidence:** `FAIL: Space did not start the clock's stopwatch`. The log has `[clock] timer started with 0:00.0 left`, then `timer paused with 0:00.0 left`.
   - **Cause:** `clock timer 2` shows the timer, and Space works whichever is shown; the test meant the stopwatch. That also showed that a done timer, started again, started at 0:00.0 left.
   - **Fix:** the test presses T (to the stopwatch) first. `Timer::toggle` on a done timer starts it again from its whole length, with a host test for it.
   - **Proof:** gui64-test passes (Testing).

4. **Seen in the test run, not this branch's: the aarch64 disk selftest's interrupt bound.**
   - **Evidence:** in `aarch64-test`'s `disk` boot, `the disk interrupted 14 and 2 times: the driver is not waiting for it` (`selftest/user.rs`), while another track's boots ran.
   - **Cause:** the known bound under load (K?-disk-interrupts, entry 250): under load, many requests finish before the driver unmasks the line. This branch changes nothing in the kernel, blk or the selftest.
   - **Fix:** none here.
   - **Proof:** `aarch64-test` passed when run again (Testing).

## Limits

- **The kernel's budget for screens is for the device's life:** `screen_pages`, at most 32 MiB, is never given back. A GPU driver restarted after a crash asks again; at 1280x800 that is eight restarts. After that the driver falls back to a screen in its DMA memory (800x600). Until now init asked once, and a restarted driver got nothing new. Giving the budget back when the memory object dies is for later.
- **A device's third output and beyond:** the room counts every output, up to `SCANOUTS_MAX`, at 1024x768 if disabled. QEMU's `max_outputs` up to 16 stays within 32 MiB only at small sizes; past that, the kernel refuses, and the driver says so and uses one screen in its DMA memory.

## The toolkit, and what it lacked

Track B's `toolkit-1` guide is not pushed yet (there is no `origin/toolkit-1`), so these two follow `calc`, the toolkit's existing example (`taaj::app::App`, `gui::widgets::Form`, labels and buttons). What they needed and the toolkit did not have:

- **No timed wait:** `App::next()` waits for ever. Added: `App::next_until(tick)`.
- **No "attention" or "notify" through `App`:** the clock calls `app.window.attention()` directly.
- **No monospaced grid widget:** the calendar lays its weeks out as labels of fixed-width text. A real grid (a cell per day, clickable) would need a `Widget::Grid`.
- **No big-text label:** a clock's time is drawn at the label's one size.

Existing everyday apps (checked first): `calc`, `edit` (notes too), `view` (images), `fileman`, `player`, `browse`. Missing before this branch: a clock/timer and a calendar.

## Testing note

- Host: `cd gui && cargo test` (`gui::clock`: five tests, among them days to dates and back over 800 000 days either side of 1970, February 2026's grid, and a timer done only once).
- Boots, under the lock (KVM), the six `tools/touched-parts.py` names:
  - First run: `screen64-test` (4000 KiB for one output, 20160 KiB for two), `aarch64-gui-test`, `aarch64-screen-test` and `boot64-test` passed. `gui64-test` failed (bug 3), and `aarch64-test` failed (bug 4, not this branch's).
  - After the fix: `gui64-test` passes, with `[shell] line: "browse /www/index.html"`, the calendar's February and March 2026, the clock's timer done and its stopwatch started and stopped. `aarch64-test` passes.
