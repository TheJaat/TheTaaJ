# test-races-1: four tests that could fail by chance

*Journal entry #NNN · MaK-WSL, 2026-12-13. Found by the second full run of night-b19's final version (ae9da04213), on MaK-WSL beside TheJat-WSL's run 4. Tests only: nothing of the system changes.*

## Why

A part that fails by chance costs a look, a retry, and some trust in every other failure. Each of these four was a race or a coincidence in the test itself.

## Bugs

1. **`secureboot64-test`: "the tampered copy is the same as the kernel".**
   - Evidence: the byte in the middle of that build's kernel.elf (offset 4347632 of 8695264) was FF.
   - Cause: the script made the tampered copy by writing FF there. One build in 256 has FF already.
   - Fix: the byte's bits are turned over, so the copy always differs. `aarch64-secureboot-test` uses the same script.
2. **`hang64-test`: "the watchdog did not find the hung CPU".**
   - Evidence: the boot was ended 14 s after it began; its last line is "CPU 1 hangs now", 6 s earlier. The watchdog reports a CPU silent for 10 s.
   - Cause: CPU 1 hung before the keyboard's driver was ready, which it then never was. qemu-boot.sh waits for "PS/2 keyboard ready" through 5 s of silence, then takes the picture and ends the machine.
   - Fix: `READY_SECONDS` (5 unless given) in qemu-boot.sh; hang-test.sh gives 60.
3. **`coverage`: fileserver's NTFS tests, "fusermount: failed to unmount ...: Device or resource busy".**
   - Evidence: one test of fileserver's failed, its crate's line "FAILED: its tests failed"; the mount was still there afterwards, and let go at the first try.
   - Cause: the tests fill a volume through the host's ntfs-3g and unmount it once. On a busy host something can still hold a mount for a moment. `ntfs/tests/writes.rs` met this before and tries for five seconds; fileserver's two places and `ntfs/tests/volumes.rs` did not.
   - Fix: the same five seconds in all three.
4. **`aarch64-test`: the disk self-test's panic, "the disk interrupted 3 and 71 times"** (TheJat-WSL, 2026-12-13, round 5 of j95-flaky-1's hunt; one of many rounds).
   - Evidence: both runs of blkcheck had passed every check; the first got 3 interrupts where the test wanted 5.
   - Cause: on a busy host the driver runs late, and many requests finish before it unmasks the line, all answered by one interrupt. The same bound was lowered before for the same reason (entry 250).
   - Fix: 2 a run. A driver that never unmasks the line, which is what the check is for, gets one at most.

## Testing note

- `cargo test` in `fileserver` (171) and `ntfs`: all pass.
- `make secureboot64-test aarch64-secureboot-test hang64-test coverage`.
