# suspend-screen-1 (K158): services restarted after a wake were left "given up", and bochs left the display blanked

*Journal entry · MaK-WSL, 2026-12-24. On night-r5-1 (52db4d22b), round 4's branch; TheKernel on night-r5-1's (12bad409). K158 (suspend and resume end to end). TheTaaJ: user/src/bin/init.rs (`restart_after_resume`), bochs/src/lib.rs and tests.rs (`vga`, `set`), user/src/bin/bochs.rs (`Mapped`). TheKernel: kernel64/scripts/suspend-test.sh (boot 1). No ABI, protocol or service file change.*

## Why

Round 4's `suspend64-test` failed three times in a row, the last time on a quiet host: "init did not ask bochs for the screen after the wake". That check is screen-after-wake-1's (M7, merged in round 4). The branch was never booted before the merge ("Not booted" in its journal). The check is right. The code it checks found no bochs to ask, because of an older bug in init that every wake has had since suspend-1. With that fixed, the screen still did not come back: a second bug, in bochs.

## Bugs

- **Every service restarted after a wake (S3 or a hibernation image) was left `given_up`.**
  - Evidence:
    - init's log after the wake has `[init] woke from S3: restarted after the resume: bochs blk fs vconsole logind kbd nic net`, then no `after the wake: the screen ... asked of bochs again` and no error line either. So `ask_screen_back` returned at its guard.
    - A debug boot printed the guard's inputs: `screen Some((1024, 768)) bochs [(true, false, 64424509789)]`. bochs had a running process, but `given_up` was true.
    - The same log's poweroff stops imaged, memd, term, display and the rest. It never stops fs, blk, bochs, vconsole, logind, kbd, nic or net, the eight restarted services. The file service was not told to finish before the power went off.
  - Cause:
    - `restart_after_resume` stops each chosen service with `stop_service`. That sets `given_up = true`, so that the end it causes is not taken for a crash and restarted.
    - It then starts the service again with `launch`, setting `process`, `started_at` and the restart counts, but not `given_up`. (`start_asked`, the start after `service stop`, clears it.)
    - A given-up service is not watched (the supervisor's wait set takes only `!given_up`), and so it is not restarted if it crashes. It is also skipped by `shut_down`, shows as `given-up` in `service list`, and is not "running" to the next wake's `restart_after_resume`. So at a second suspend in the same boot, its device's driver would not have been restarted.
    - screen-after-wake-1's `ask_screen_back` asks only a bochs that is not given up, so it was the first code to show the bug.
    - Present on main (84c2bdd66) too. It was not caught there because no test checked a restarted service after the wake.
  - Fix: `restart_after_resume` sets `given_up = false` when the service starts again. When the start fails, the service stays given up, as before.
  - Proof: `suspend64-test` passes twice (below). Boot 1's log has init asking bochs for 1024x768, bochs setting it, and the display and the terminal starting again. The poweroff after the wake now stops fs and blk.

- **After the wake, bochs set the mode but QEMU drew nothing.**
  - Evidence: with the first fix, boot 1's log had everything: `[bochs] the screen is now 1024x768`, init's `asked of bochs again`, and the display painted 1024x768 again. The screen dump taken after the ping was still `640x480`, two colours ("the screen after the wake is 640x480, not 1024x768"). That is QEMU's placeholder, not a mode. The failing round-4 runs, where nothing set a mode, also dumped 640x480 (921615 bytes).
  - Cause:
    - QEMU's wake is a reset. It clears the VGA attribute controller's index, including bit 0x20, "display enabled". With that bit clear, QEMU's `vga_update_display` blanks the screen, whatever the DISPI registers say.
    - At boot the firmware's VGA ROM had set the bit. SeaBIOS does not run the ROM again on a resume, and `Dispi::set` wrote only DISPI's registers.
    - Linux's bochs driver turns the display on itself (`bochs_hw_blank`): it reads input status 1 (0x3da), which puts the attribute flip-flop back to "index", then writes 0x20 to 0x3c0, through BAR 2's VGA port window at 0x400.
  - Fix: `Dispi::set` does the same after enabling DISPI (`vga::IS1_RC`, `vga::ATT_W`, `vga::AR_ENABLE_DISPLAY`). `Registers` has `vga_read` and `vga_write`, which bochs's `Mapped` implements as one-byte accesses at `vga::offset(port)`. On `-device bochs-display`, which has no VGA, nothing answers there, and QEMU ignores the accesses.
  - Proof: a new host test, and suspend64-test (below).

## What changed

- **init, `restart_after_resume`**: `service.given_up = false` after a successful start, with a comment explaining why.
- **bochs, `Dispi::set`**: the display turned on in the attribute controller, as Linux does. `Registers::vga_read` and `vga_write`; the `vga` module has the ports and their place in BAR 2.
- **suspend-test boot 1**: a new check that the poweroff after the wake stops `fs` and `blk`, and that their `[init] stopped` lines come after the `woke from S3` line. It fails on the old log ("init did not stop fs at the poweroff after the wake"), which the existing bochs check would also have caught. It is there because the shutdown is where the bug can lose data.

## Tests

- The new check was run, as a shell snippet, against the failing debug boot's log: it fails with "init did not stop fs at the poweroff after the wake". `sh -n` passes on the script.
- No host test for init's fix: `restart_after_resume` belongs to init (it makes system calls and uses the binary's `Service` table), and init has no host build.
- bochs: `cargo test`, 7 pass.
  - `the_screen_asked_for_again_after_a_wake` now also clears the attribute index, as the reset does, with the flip-flop left at "index next" and at "data next". It requires that `set` turns the display on.
  - The test device models QEMU's attribute controller (vga.c's flip-flop, and its `ar_index & 0x20` test, written as QEMU's literal and not the crate's constant).
  - New: `the_vga_ports_are_where_qemu_puts_them` (0x400, 0x41a, below DISPI).
- Mutants, by hand: the IS1 read removed, the write removed, the bit changed to 0x10. Each is caught by a failing test. The last one survived at first, while the test used the crate's own constant; it is caught now.
- `cargo clippy` on bochs: only the older `is_multiple_of` warning.
- Boots, each under `flock /tmp/taaj-test64.lock`, on MaK-WSL (KVM):
  - `suspend64-test` before any fix, with a debug line in `ask_screen_back`: failed as in round 4. The debug line showed bochs given up.
  - `suspend64-test` with init's fix only: init asked, bochs set 1024x768, the display and the terminal started again. Then it failed: "the screen after the wake is 640x480, not 1024x768". That was the second bug.
  - `suspend64-test` with both fixes: **passed twice**. In boot 1 of the first pass, the wake's screen dump is 1024x768 with 347 colours, and the poweroff after the wake has `[init] stopped fs` and `[init] stopped blk`.
  - `power64-test`, once, as a no-regression check: passed.

## Testing note

- Boot: `suspend64-test`. In `build/suspend64.log.1`:
  - `[init] after the wake: the screen (1024x768) asked of bochs again`;
  - `[bochs] the screen is now 1024x768`;
  - the poweroff's `[init] stopped fs` and `[init] stopped blk`, after the woke line;
  - `build/suspend64.log.1.wake.ppm` is 1024x768 and shows the terminal, not QEMU's 640x480 placeholder.
- Host: `cd bochs && cargo test`.
- By hand: after `suspend` and a wake, `service list` shows the disk's and the card's drivers as `running`, not `given-up`.
