# ab64-test and uefi-menu64-test under load: a boot's time counted from QEMU's start

*Journal entry #NNN · a fix found by the night test of 2026-12-01. Written on MaK-WSL/sched's session, branch `ab-test-slots`.*

## Why

`boot-ab`'s full `make test64` in the night test (entry 258, try 2) failed `ab64-test`, and `boot-secure`'s failed `uefi-menu64-test` (bug 3):

```
FAIL: broken: boot.state is "good=b try=a left=1", not "good=b try=a left=0" - the try was not taken off first
```

`make test64-again` passed it, and `boot-ab` was merged. The run was under heavy load: `virtio-modern64-test` took 915 s and `big64-test` 770 s, where they take a few minutes on a quiet machine.

## Bugs

1. **A boot's 120 s included waiting for a boot slot.**
   - *Evidence:* the failed run's `build/ab64.log.broken.qemu` was empty and there was no `build/ab64.log.broken`: QEMU never wrote its serial file.
   - *Cause:* `ab-test.sh`'s own `boot` (for the boots where only the loader is watched) gave each boot 120 s from the moment it asked `boot-slots.sh` for a slot. Under make test64's load the wait for a free slot took all of it. The test then stopped a QEMU that had not started, the loader never ran, and `boot.state` was as the test had written it.
   - *Fix:* the 120 s start when QEMU's serial file appears. If QEMU ends without making it, the test fails saying so.
2. **A check could read the last run's boot.**
   - *Evidence:* the same run's `build/ab64.log.broken.text` was dated 01:39, from my own run of the night before. The checks "the loader tried kernel A" and "failed to load the broken kernel" passed on it, though nothing had booted.
   - *Cause:* `boot` removed the log, but not the `.text` copy made from it, and `tr` fails on a missing log without touching the old copy.
   - *Fix:* the `.text` is removed with the log.

3. **`uefi-menu64-test` had both.** I wrote its `boot` the same way, for `boot-menu` (entry 256).
   - *Evidence:* `boot-secure`'s night test, the same day: `kernel/kernel64/scripts/uefi-menu-test.sh: 64: cannot open build/uefi-menu64/boot-1.log: No such file`, and an empty `boot-1.qemu`.
   - *Fix:* the same two changes in `uefi-menu-test.sh`.

*Proof:* PROOF

## How I checked it

CHECKS

## Testing note

```
make ab64-test uefi-menu64-test
```

| Look for | You should see |
|---|---|
| `ab64-test passed` | also during a full `make test64`; each `build/ab64.log.*.text` is from this run (its time) |
