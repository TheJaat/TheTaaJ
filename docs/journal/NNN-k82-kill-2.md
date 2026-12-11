# Drivers killed at random points, and two at once (k82-kill-2, K82)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-10, Track C. **Stacked on `k22-a64-tx-1`** (TheTaaJ 387a75b67, TheKernel 0c1485b): the kernel branch was made on k22's by mistake and pushed before I saw it, and isn't force-pushed, so TheTaaJ's branch is stacked the same way. Merge k22-a64-tx-1 first. This change itself touches only `kill-test.sh` and docs.*

## Why

K82, a test that kills each driver in the middle of its I/O, was done in entry 160 as `kill64-test`, with two things left:
- random kill points: so far every kill lands where somebody chose (the superblock's two slots, the 17th write);
- two drivers killed at once.

Both are test-script work. No kernel or program changes.

## What changed

All in TheKernel's `kernel64/scripts/kill-test.sh`.

- **Set d on every disk PC (virtio, SATA, NVMe, USB):** `disk crash N` at a random N from 3 to 24.
  - The seed is `KILL_SEED` if given, or else two bytes of `/dev/urandom`.
  - It is printed first: `kill-test: set d crashes at write N from now (seed S; KILL_SEED=S runs it again)`.
  - Every failure message says it too (the coordinator's add): `FAIL: ... (logs: ...; seed S, KILL_SEED=S to run set d the same)`.
  - The range stays inside what killcheck writes in one set (12 files, each written and committed: more than 24 writes), with auditd and logd stopped as before, so the kill always lands in killcheck's writes.
  - The per-disk checks now count to `NSETS` (4), not 3: asked to die, died, restarted, DMA off and on, and at least 48 acked writes. A failure names set d's N and the seed.
- **A sixth PC, "both":**
  - A copy of the network disk (it has killcheck, httpd and `www/big.bin`), on virtio-blk and virtio-net, with SMP 2.
  - Steps:
    1. stop auditd and logd;
    2. `niccheck crash 200` and `disk crash 17`;
    3. `httpd 80 /www 2 &`, in the background;
    4. `with files killcheck write e 12`;
    5. `wait`;
    6. `with files killcheck check e 12`.
  - The host's two downloads start as soon as httpd says it is serving, so the card's driver dies in the first download while killcheck's writes are going on.
  - Checks:
    - both drivers died as asked, and init restarted both;
    - killcheck wrote and read back all 12 files;
    - no kernel failure, and no service given up;
    - both downloads are byte for byte;
    - the image is a healthy volume with every acked file as written.
- **The host side's download loop** is now a function, `downloads LOG PORT BOOT`, used by both network PCs. **The on-disk check** is a function too, `acked_on_disk NAME LOG IMAGE`, used by every disk.

## How I checked it

- `sh -n` passes on kill-test.sh.
- `key-names.py` types `&` as `shift-7`, the same as `stall-test.sh` and `profile-test.sh` already do.
- **Boot tests:** for the night. `kill64-test` is in TEST64_PARTS. It now boots six PCs, not five; the new one gets 180 s.

## Bugs

None found in this step.

## Testing note

- `kill64-test` prints set d's crash point and seed first. If a disk fails only in set d, run it again with that seed: `KILL_SEED=S make kill64-test`.
- **If a disk fails with "did not die mid-write 4 times"** and set d's N is near 24, killcheck wrote fewer than N times in that set. Lower the range (`RANDOM_N` in kill-test.sh), don't raise the count.
- **The "both" PC's log** is `build/kill64.log.both` (`.clean`, `.got1`, `.got2`, `.curl1`, `.curl2`, `.dump`). Its result line is `both: blk killed mid-write and nic mid-send in the same run, both restarted; ...`.
