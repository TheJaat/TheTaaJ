# The kill test's deaths at fixed places again

*Journal entry #NNN · a step, MaK-WSL/devices' K?-kill-points. Written on MaK-WSL/desktop's tree, for the devices lane. `kill64-test` (K82, entry 160) kills each disk driver in the middle of three writes, and entry 160 found them landing in the same places every run - among them a torn superblock. Since entry 163, logd writes the system log to the disk in the background, and `disk crash N` - die in the Nth write from now - counts logd's writes too: where the deaths land became a matter of when logd writes (K77's entry, bug 1). Now two of the three are at a place, not a count: `disk crash at SECTOR`, the next write to that sector, whoever's.*

## Why

The torn superblock is the case a kill test is for: TaajFS's copy-on-write commit must keep the volume whole through it. A test that tears it only on some runs proves it only on some runs.

## How it works

- `abi::block::CRASH_AT` (9), the sector in its payload; `crash_at_request`, `crash_at_sector`.
- `block_service.rs` (every disk driver: blk, ahci, nvme, usb): beside the count, a sector; the next WRITE or WRITE_MANY covering it is the one the driver dies in - half of a WRITE_MANY written, then a fault, as for CRASH.
- The shell: `disk crash at SECTOR`.
- `kill-test.sh`: `disk crash at 0`, `disk crash 17`, `disk crash at 8`. TaajFS keeps two superblock slots, A in block 0 (sector 0) and B in block 1 (sector 8), and writes them in turn, one per commit; so the first death tears slot A, the third slot B, and the middle one is wherever the 17th write falls - logd's or killcheck's. The test now checks that the deaths landed on sectors 0 and 8.

```
[blk] dying mid-write, as asked: 4 of 8 sectors from sector 0 written
[blk] dying mid-write, as asked: 4 of 8 sectors from sector 5536 written
[blk] dying mid-write, as asked: 4 of 8 sectors from sector 8 written
```

## Bugs

None.

## How I checked it

- **Host**: `kernel/abi` (a CRASH_AT request names its sector; a CRASH is not one, nor a short request).
- `kill64-test`: passed, every disk driver dying at sector 0, at a 17th write, and at sector 8; all 36 acked writes on the disk as written, on each.
- `make test64`: no clean run in three - `aarch64-bigmem-test` (K?-blk-stall); five parts at once in a burst of failures; `aarch64-test` (the AArch64 disk self-test: the disk interrupted 34 and 10 times, 20 wanted - K75's bug 8, a second time); `kill64-test` passed in all three. Main itself, checked the same evening (entry 172, in a spare tree, nothing else running): `boot64-test` alone 8 of 8 at entries 165 and 172; `make test64` 2 of 3, the third failing `aarch64-keys-test` with two channels more at the last `ps` than the first (31, then 33) - K75's bug 6, on main. So these failures come with `make test64`'s load and are main's, not this branch's. Then, with main (entry 173, ps-channels) merged in - both change `user/src/bin/shell.rs`, so rule 15 asks for the whole run again - `make test64` passed whole, every part (741 s).

## What is still missing

- Killed at random places (K82's own "still missing": a race hunt over `disk crash N`).

## Testing note

```
make kill64-test
```

| Look for | You should see |
|---|---|
| `build/kill64.log.blk` (and `.ahci`, `.nvme`, `.usb`) | `dying mid-write, as asked: 4 of 8 sectors from sector 0 written`, and the same from sector 8 |

By hand, in `make run64` with a disk: `disk crash at 0`, then `with files killcheck write x 3` - the driver dies in the first commit's write to sector 0, init restarts it, and killcheck tries that file again and has all three acked.

Automated: `make kill64-test`, `make test64`
