# virtio-reset-2 (M5, virtio-reset-1's Not done): hid, vsound, vconsole and gpu give up on a device that says it needs a reset; vsound's and gpu's waits on the device bounded

*Journal entry · TheJat-WSL, 2026-12-23. On virtio-reset-1 (dc42c9f1b); TheKernel virtio-reset-2 at virtio-reset-1's d9a53d2 (no kernel change). TheTaaJ: vsound (the crate: `Sound::feed_all`, `Transport::gone_wrong`, `Failure::Broken`, tests), hid, vsound, vconsole, gpu.*

## Why

virtio-reset-1 gave nic a NEEDS_RESET check, as virtio-zero-1 gave blk. Its Not done left hid, vsound, vconsole and gpu out: "none hangs a client the way a disk or a card did". A second look at each one's waits says that was wrong for two of them:

- **vsound's SAMPLES had no bound.** It loops `feed`, `poll`, `pause` until the device has taken the whole piece. A device that stops giving buffers back never takes it, so the loop spun for ever. The mixer waited for the answer, and so did every program playing sound. DRAIN, STOP and the control requests were bounded, but SAMPLES was not.
- **gpu's wait for a command waited for ever on an interrupt.** `Gpu::wait` checked its three seconds only between interrupts, and waited in `interrupt_wait` with no deadline. On MSI-X or a pin, a device that stops answering raises nothing on the queue's vector, so the driver stopped there for good, and every flush after it went with it. Only a polled gpu ever saw its three seconds.
- **vconsole read the status at every batch, but only for DRIVER_OK.** A device that needs a reset keeps DRIVER_OK set. So every buffer stayed with the device, each message waited three seconds for a free one and was dropped, and the log reached the host no more.
- **hid:** an input queue that stops cannot be told from nobody typing (virtio-reset-1 said so), so no keys came, ever.

## Design

**How a device says it.** A virtio 1.x device that finds an error in what it was given sets NEEDS_RESET in its status. If DRIVER_OK is set, it also raises the configuration-change interrupt (virtio 1.x 2.1.2; QEMU's `virtio_error` does both). After that it stops its queues. A legacy device has no such bit. Each driver reads the status at one of two moments:

- when the device has raised a configuration-change interrupt, which is free to see where the driver already reads its interrupt status;
- or when it has been stuck for a second, and then at most once a second. The status is a register read, an exit to the hypervisor, so it is never read while work comes back.

A driver that finds NEEDS_RESET says why and ends with `device::DEVICE_BROKEN`, as blk and nic do. init then starts it afresh. The new driver's start resets the device (`modern::start` writes 0 to the status first), and so does the kernel at the old driver's end on a virtio place in memory (virtio-reset-1). Ending, not a reset in place, for the same reason in every driver: a buffer the device refused may be among those it holds, and giving them again would only stop it again.

- **vsound.** The SAMPLES loop moves into the crate as `Sound::feed_all`, where the simulated device tests it:
  - While nothing is taken and nothing given back for `GONE_WRONG_AFTER` (1 s), it asks `Transport::gone_wrong`, and then once a second.
  - After `FEED_WAIT` (2 s, as DRAIN_WAIT: four periods are 40 ms) it gives up with `Failure::Device`. The answer is `audio::DEVICE`, and the mixer stops every stream on that (`card.finish`), as it does for HD Audio's DEVICE.
  - Any progress starts both counts again.
  - A buffer given back with a bad status ends it at once, as before.
  - A drain that fails asks too.
  - `Failure::Broken` is answered as `audio::DEVICE`. Then the driver ends: the answer first, so the client is not left waiting for it.
  - While idle or recording, nothing waits on the device. There the configuration-change interrupt is the only sign: `acknowledge` now says whether it saw one, and only then is the status read.
- **gpu.**
  - The wait for a command takes at most a second (`object_wait_until`, then `interrupt_wait` only if the line is up).
  - `virtio::Stuck` asks `gone_wrong` once a second while the command is out, through the common structure's status (a `Mapped`, so a read outside it reads 0).
  - The three seconds now hold on MSI-X and on a pin, as they did when polled. `flush` returning false was already handled ("a flush failed"), and the display draws again.
- **vconsole.** `again_if_reset` reads the status as before, one read a batch, and now looks at NEEDS_RESET too. `Gone::NeedsReset` ends the driver with DEVICE_BROKEN. A reset under it (a wake from S3) is set up again in place, as before: its status is 0, not NEEDS_RESET.
- **hid.**
  - A device on an interrupt is asked at a configuration-change interrupt: `interrupt_seen` already reads the interrupt status, so the only cost is the one status read on that interrupt.
  - A polled device's status is read once a second (`POLLED_ASK_EVERY`). Its loop already runs every tick.
  - Legacy devices are never asked (`Device::modern`).
  - The new driver lets go of every key the old one held (K285).

## Bugs

1. **vsound's SAMPLES waited for ever on a device that stopped.**
   - Evidence: found in review. The loop in `vsound.rs`' SAMPLES arm had no exit but the whole piece taken, or a bad status. `a_device_that_never_plays_holds_at_most_four_periods...` showed that such a device takes nothing more after five periods. The old test helper `play` had to assert "fed for ever" at 10 000 waits to avoid hanging the test.
   - Cause: no deadline, and no look at the device's status.
   - Fix: `Sound::feed_all` (Design).
   - Proof: `a_device_that_stops_is_asked_after_a_second_and_given_up_on_after_two` checks:
     - Device at exactly FEED_WAIT;
     - asked at exactly 1 s and 2 s, never before;
     - what the device holds is given back by the stop.
     `a_device_that_says_it_needs_a_reset_is_found_broken_at_the_first_ask` checks Broken at 1 s, and from a failed drain.
2. **gpu's command wait had no deadline on an interrupt.**
   - Evidence: found in review. On MSI-X or a pin, `wait` reached its `ticks() - started > 300` only after `interrupt_wait` returned, and a device that answers nothing raises nothing.
   - Cause: the deadline was checked between waits, not given to them.
   - Fix: the wait bounded at a second, and the status asked through `virtio::Stuck` (Design).
   - Proof: `virtio::Stuck` is tested in the virtio crate (virtio-reset-1). The bounded wait is the pattern vsound's `pause` uses. Not booted: QEMU has no switch to make a GPU stop.
3. **vconsole took a device that needs a reset as running.**
   - Evidence: found in review. `again_if_reset` tested DRIVER_OK only, which stays set with NEEDS_RESET.
   - Fix: NEEDS_RESET looked at in the same read.
   - Proof: by reading. `needs_reset`'s own test (virtio crate) covers the bit and all ones.
4. **hid could not tell a device that stopped from nobody typing.**
   - Fix: the configuration-change interrupt, or the once-a-second read when polled (Design).
   - Proof: by reading. Not booted.

## Tests

- `cd vsound && cargo test --release`: 18 pass, 4 new:
  - `a_device_that_stops_is_asked_after_a_second_and_given_up_on_after_two`
  - `a_device_that_says_it_needs_a_reset_is_found_broken_at_the_first_ask`
  - `a_slow_device_that_keeps_playing_is_waited_for_and_each_stretch_counts_alone`: a buffer back every 1.5 s, all of it played, and each ask a second after the last progress.
  - `a_bad_status_ends_feed_all_at_once_and_nothing_is_fed_for_nothing`
  
  The helper `play` uses `feed_all` now, so the older tests run through it. The first test checks that a device that plays is never asked.
- **Mutants of `feed_all` and the drain's ask**, by hand, 10. Eight were caught (two of them only after the tests were tightened: the give-up time is checked exactly, and each ask's place after the last progress):
  - `>=` as `>` in each of the two comparisons;
  - the progress reset dropped, whole or half (`since` only);
  - the ask's `asked = now` dropped;
  - Broken returned as Device;
  - the drain's ask removed;
  - `poll()?` ignored.

  Two survive, and both are equivalent: progress as "taken" alone, or as "given back" alone. A buffer given back lets the next `feed` take a piece one tick later, so either half moves the count within a tick of the other. Both are kept, as the doc says: "nothing taken and nothing given back".
- `cd virtio && cargo test --release`: 58 pass.
- hid, vsound, vconsole and gpu built for x86_64, AArch64 (`aarch64-unknown-none`) and RISC-V (`riscv64gc-unknown-none-elf`, the Makefile's target dir): no warnings. vsound's clippy: two warnings, in tests.rs lines that were there before.
- Not fuzzed: no new parser of outside input. The status is one byte compared with one bit.
- No stack buffer added. vsound's and gpu's MESSAGE_MAX buffers are as they were.
- **Not booted.**

## Not done

- **HD Audio's SAMPLES loop** (`audio.rs`, `wait_card`) has the same shape as vsound's had. Its bound needs the controller's own sign of a stopped stream: not virtio, not this item.
- gpu's cursor queue is not asked: it never waits more than a second for a slot, and a broken device is found by the control queue's next command.
- A boot with a device made to need a reset: QEMU has no monitor command for it. The only ways are a malformed buffer, which these drivers do not make, or a patched QEMU.

## The goals

Reliability: no driver of a virtio device waits for ever on one that has stopped. Each gives up in bounded time, and each one that says it needs a reset is started afresh. The screen, the sound, the log and the keys come back without a reboot.

## Testing note

Not booted. The boot steps, for MaK-WSL:

1. `make aarch64-sound-test` (vsound: SAMPLES through `feed_all`, then DRAIN). It passes as before, and there is no new line.
2. `make aarch64-keys-test` and `make aarch64-test` (hid, vconsole on AArch64's virtio-serial-device). They pass as before.
3. `make boot64-test`, `make screen64-test` (gpu on MSI-X, one and two outputs), `make prt64-test` (gpu on its pin: `vectors=0`), and `make suspend64-test` (vconsole's set-up-again-in-place path: the `[vconsole] the device was reset under it` line is still there).
4. By hand, `make run-aarch64-screen`: play a sound (`play` a WAV), type, move the mouse. It all works as before.

| Type | You should see |
|---|---|
| (a device that needs a reset, if one is ever seen) | `[hid] the device at 0x... will send nothing more: it says it needs a reset ...`, or the same from `[vsound]`, `[vconsole]` or `[gpu]`; then init's restart line and the driver's start line |
| (a sound device that stops without saying so) | SAMPLES answered DEVICE after 2 s, the mixer's `the driver did not take the sound: every stream stopped` |
