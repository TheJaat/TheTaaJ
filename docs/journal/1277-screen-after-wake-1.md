# screen-after-wake-1 (M7, K158): the screen on QEMU's standard VGA after an S3 wake

*Journal entry · TheJat-WSL, 2026-12-24. On device-idle-init-1 (a71c3eab2); TheKernel screen-after-wake-1 on device-idle-init-1's (968faa4). K158 (suspend and resume end to end). This builds the part its row left to TheJat-WSL, found and proposed in journal 1029-s3-perf-1 (bug 2). TheTaaJ: bochs/src/lib.rs and tests.rs (`size_request`), user/src/bin/init.rs (`ask_screen_back`), docs/items/era-27.md (K158's row). TheKernel: kernel64/scripts/suspend-test.sh (boot 1). No ABI, protocol or service file change.*

## Why

s3-perf-1 found by reading that on QEMU's standard VGA the screen stays dark after an S3 wake:
- QEMU's wake is a reset. It clears the DISPI registers, and SeaBIOS does not run the VGA ROM again on a resume.
- init restarts every driver with a device (`restart_after_resume(.., true)`). The new `bochs` reads `dispi.current()`, finds no mode, says "no mode set by the firmware", and sets none.
- The display keeps drawing into video memory that nothing shows.
- The mode the machine had is known only to init (`screen_now`).

A virtio GPU is not affected: `gpu` sets its resources and scanout again at its start.

## What changed

- **init, `ask_screen_back`**, right after `[init] woke from S3: ...`. If bochs is a running service and init knows the screen, init sends bochs `WxH` on its request channel (`bochs.requests.out`, the channel `mode` asks on). This is s3-perf-1's proposal.
  - bochs sets the mode and sends the screen to init as for any mode. init's existing screen step then starts the display and the terminal again on it, once.
  - No answer channel is sent: what bochs did shows in its log and in init's screen step.
  - Log: `[init] after the wake: the screen (1024x768) asked of bochs again`.
  - Nothing in bochs's program changed. The request is queued on the kept channel, so it waits for the new bochs to start reading.
- **bochs crate, `size_request(width, height)`**: the `WxH` text, built without the heap (two u32s and an x, at most 21 bytes), and read back by `parse_size`.
- **suspend-test boot 1**, which runs on `-vga std` (qemu-boot.sh's screen), checks:
  - init asked bochs for the screen after the wake;
  - bochs was in the restart line;
  - `[bochs] the screen is now WxH`, of the same size, after the woke line;
  - init restarted the display and the terminal on that screen;
  - a `screendump` taken after the ping is that size, not QEMU's 720x400 text mode, and not one colour.
  - Every check matches anywhere in a line (MaK's lesson: a typed echo may share it).

## Bugs

- **The first test's "woken" device was not woken**: the bochs crate's test device starts in the firmware's 1024x768. The test now clears the registers a reset clears (XRES, YRES, BPP, VIRT_WIDTH, ENABLE) before it checks that the request brings the mode back.
- **A mutant survived the first test**: a 20-byte buffer was not caught, because no size reached 21 bytes. `(u32::MAX, u32::MAX)` was added; all 6 mutants are now caught.
- **Two script slips, caught against synthetic logs before the commit**:
  - a `( |$)` pattern under plain `grep` (now `grep -E`);
  - a PPM reader that would have eaten a first pixel byte that looked like whitespace (now a header regex).
- The bug fixed here is s3-perf-1's bug 2, never booted until this branch's tests run.

## Tests

- bochs: `cargo test`, 5 pass. New: `the_screen_asked_for_again_after_a_wake`:
  - the text round-trips through `parse_size`, up to `u32::MAX` both ways;
  - a device with the registers a reset clears has no mode, and the request's size sets 1024x768 with a 4096-byte pitch again.
- Mutants (6, by hand, scratch script): all caught after the bug above.
- init and bochs: `cargo check --release` for x86_64-unknown-none and aarch64-unknown-none, 0 warnings. clippy: nothing in the new lines; bochs's one older warning (`is_multiple_of`) is untouched.
- suspend-test.sh: `sh -n`; its new checks run against a synthetic log, which passed, and against the same log without bochs's line after the wake, which failed as it should. The PPM check was run on 1024x768 with two colours (passes), one colour (fails) and 720x400 (fails).
- No fuzz target: init's only input is its own `screen_now`, and bochs reads the request with the `parse_size` it already had.
- Not booted.

## What is still missing

- A wake from a hibernation image is a fresh boot (the firmware sets a mode again), so it is not handled here. If it ever comes back dark, the same call goes after `restart_after_resume(.., false)`.
- A real PC's wake (K158's own leftover): real GPUs are driven by their firmware's VBIOS POST, not by bochs.

## Testing note

Not booted.

- Host: `cd bochs && cargo test`.
- Boot: `suspend64-test` boot 1. In its log:
  - `[init] woke from S3: restarted after the resume: ... bochs ...`;
  - `[init] after the wake: the screen (1024x768) asked of bochs again`;
  - `[bochs] the screen is now 1024x768`;
  - `[init] the screen is now 1024x768: the display and the terminal start again on it`;
  - `$LOG.1.wake.ppm` shows the terminal.
- By hand: `make run` with `-global PIIX4_PM.disable_s3=0`, `suspend` in the shell, `system_wakeup` in QEMU's monitor. The screen should come back with the terminal, not stay black.

## Merged in round 4

- First booted in round 4's `suspend64-test` (night-r5-1), where it failed: "init did not ask bochs for the screen after the wake". The check was right, and two older bugs stood behind it. Both are fixed in suspend-screen-1 (journal NNN-suspend-screen-1):
  - init left every service restarted after a wake "given up", so `ask_screen_back` found no bochs to ask;
  - bochs's `set` never turned the display on in the VGA attribute controller, which QEMU's wake clears, so the mode was set and nothing was drawn.
