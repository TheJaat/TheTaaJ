# dump-slot-1: `tfstool dump` takes the live slot as a mount does

*Journal entry #1169 · TheJat-WSL, 2026-12-21. On main cdb77dd16 (TheKernel 9580f86). One file of tfstool and its test. Found by MaK-WSL (mails 473-474).*

## Why

TaajFS version 22 (j115-3) gives each commit a record: the blocks it wrote and their checksums. Its superblock goes to the disk in the same flush as its tree, and a mount takes the newer of the two superblock slots only if every block its record lists holds what it says; otherwise the slot before, which is whole. A power cut in the middle of a commit's flush therefore loses that commit and nothing else.

`tfstool dump` did not know this. It took the valid slot with the higher generation, so after such a cut it walked a tree that was never finished and said "[DAMAGED] ... the volume is unmountable" - of a volume that mounts, and that `tfstool fsck` calls clean. MaK-WSL met it on aarch64-keys-test's disk (QEMU stopped by the test's end, mid-flush; the cache writes back in block order, so block 1, the superblock, went first). Four tests take dump's exit status as "the volume is healthy" after a kill - kill-test, stall-test, crypt-root-test and user-keys-test - so each could fail falsely whenever a kill landed inside a commit's flush.

## Design

- dump asks `taajfs::check::slots`, the function fsck uses, which asks `live_slot`, the rule a mount follows: the newer valid slot if its record holds (or if neither's does - damage, not a cut), else the older.
- When the newer slot is passed over, dump says so, in fsck's words: "passed over: slot B, generation 1134: its commit's record does not hold (cut short by a power cut, or a block it wrote damaged since)".
- Its list of features names the two it left out: "a commit record" (256) and "users' own keys" (128, K184).

## What changed

- tools/tfstool-rs/src/dump.rs: the live slot; the passed-over line; two features; a host test.

## Bugs

1. **dump chose the live slot by generation alone** (above). Its own slot loop is kept for printing both slots; the choice is now the mount's.

## Not done

- dump still prints both slots' lines before it says which is live; a slot passed over is named once, after.

## Testing note

- **Host:** `cargo test --release` in tools/tfstool-rs: all pass. The new test, `a_slot_whose_record_does_not_hold_is_passed_over` (records on; two commits; one block the newest record lists flipped): dump must call the volume healthy, take the older generation, name the newer as passed over, name "a commit record", and show the older file, not the newer. On the old dump.rs with only this test added it fails (`dump says the volume is damaged`).
