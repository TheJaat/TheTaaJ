# After a resume, the drivers start again (power-5: K245)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-09, Track C's wave 5. Stacked on `power-4`. A resumed machine now gets its disk, network and the rest back: init restarts every driver of a DMA device, and every service that uses one of them, in dependency order. The hibernate test's boot 3 then writes a file and reads it back, and boot 4 finds it on the disk.*

## Why

After `power-4`'s resume, the kernel, the programs and the shell were back. The devices were not:
- the boot that restored had set each device up again for its own drivers;
- it had turned bus mastering off before the copy, so no device could write into the restored memory.

The image's drivers waited for devices that would never answer. init's watchdog restarted the file service, but the disk's driver never got its device back.

## The design

- **`hibernate image`, when its snapshot returns RESUMED,** asks init to restart (`init.services`, RESTART) the name `resumed`, which no service has. This is the same pattern as the existing special name `init`, so the protocol (TheJat-WSL's) gains no request. `hibernate.manifest` now uses `init.services`.
- **init (`restart_after_resume`)** picks the services to restart:
  - **the drivers of devices that move memory:** every running service granted DMA memory (a `grant NAME.dma` line): `disk`, `card`, `card2`, `usb`;
  - **then, transitively,** every service that `uses` a name a chosen service serves: `fs` (uses `disk`), whose cache is from before the image was written, and `net` (uses `nic`);
  - **never** the registry, the shell, a service that stays, or one that is not running: the system runs on those, and the shell's state is what the resume kept.

  init stops them in the reverse of the start order and starts them in it, as at shutdown and boot. Each is **killed, not finished**: a file service's cache must not be written over what the disk now holds. The answer, and the audit log, list what was restarted.
- **Why the restarted drivers work:**
  - a killed driver's handles close, so the kernel turns its device's bus mastering off;
  - the new driver asks for it again, and for its interrupt, as at boot;
  - it resets its device (virtio's status 0, and so on).

## What changed

- `user/src/bin/init.rs`: the `resumed` name in `serve_services`; `restart_after_resume`.
- `user/src/bin/hibernate.rs`: `restart_drivers` after RESUMED.
- `user/manifests/hibernate.manifest`: `uses init.services`.
- TheKernel's `scripts/hibernate-test.sh`:
  - boot 3 writes `after.txt` and reads it after the resume, and checks init's answer;
  - boot 4 reads the file again.

## How I checked it

- **Builds:** the ISO.
- **`hibernate64-test`, under the lock (KVM): passed** on its second run. The first run's one failure was the test's own pattern (bug 1). Boot 3:
  ```text
  [hibernate] resumed: the snapshot made at 8215 ms of uptime goes on
  hibernate: resumed - this machine is back where it was when the image was made
  [init] resumed: stopped net / e1000 / fs / blk      (one line each, in that order)
  [init] resumed: started blk / fs / e1000 / net
  hibernate: restarted after the resume: blk fs e1000 net
  the shell kept tea-and-cake
  written-after-the-resume                            (cat after.txt)
  ```
  Boot 4: `hibernate: no image in /var/hibernate`, and `cat after.txt` gives `written-after-the-resume`: the file was on the disk after the power was off.
- `boot64-test` and `aarch64-test`, under the lock: both passed.

## Bugs

1. **The test looked for the wrong name.** *Evidence:* the first run failed at "init did not restart the disk's driver", yet the log says `hibernate: restarted after the resume: blk fs e1000 net`. *Cause:* init names the disk's service after the program that drives it (`blk`, `ahci` or `nvme`: `$disk` in `disk.service`), not `disk`. *Fix:* the pattern accepts the three. *Proof:* the second run passed.

## What is still missing

- **Two CPUs.** The snapshot and the restore need one CPU. Resuming with more means:
  - stopping the others before the snapshot (a "park" IPI that saves each CPU's state, as `stop_other_cpus` does for panics, but able to come back);
  - starting them after the resume with INIT-SIPI, each loading its own saved state.

  Not done tonight: it needs the AP start path to accept a saved context, and the scheduler's (Track A's) agreement on how a parked CPU's run queue is handed back. Until then, `hibernate` says "more than one CPU runs" and does nothing.
- **Devices that init does not start as services**, such as the sound card (started by init itself, K47), are not restarted. No device of `hibernate64-test`'s machine is one.
- **The file system's view across a restart is the disk's,** which is what the restarted file service reads. Writes the image's file service had cached and not yet written are lost. That is an acceptable rule for a resume after power-off, and Linux has it too unless the image's caches were synced, as `hibernate image` could do first (a next step).

**Found by the kernel64-test sweep (Track C, 2026-12-10): the file service's test did not compile.**
- **Evidence:** `make kernel64-test` stopped at `error[E0063]: missing field 'wakeups' in initializer of 'abi::ProcessEntry'` (fileserver's lib test).
- **Cause:** this branch's kernel has power-2's `ProcessEntry::wakeups`, but its TheTaaJ was not stacked on power-2, so it lacked power-2's matching test line.
- **Fix:** that one test-only line (power-2's 475f4cf0f; TheJat-WSL's file, their yes in mailbox 63).
- **Proof:** the sweep's rerun of this branch.

## Testing note

`hibernate64-test` boot 3 also writes and reads a file after the resume (about 10 s more), and boot 4 reads it.
