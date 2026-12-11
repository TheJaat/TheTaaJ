# TRIM, quotas and growth on TheTaaJ (fstools-1)

*Journal entry #NNN · fstools-1, written on TheJat-WSL, 2026-12-10. The Not done of trim-1, trim-2 and names255-1, in the `taajfs` and `files` lanes; on copies-2, with files-v2-df merged in.*

## Why

TaajFS could trim a volume, keep quotas and grow (entries NNN `trim-1` and `names255-1`), and tfstool could ask for each on the host. Nothing on TheTaaJ itself could: no request of the file protocol reached them, so no program could either.

## What it is

- **Four requests of the file protocol's version 2,** numbered after Space (99) and Scrub (100), in `idl/files.idl`, its `abi.lock` appended:
  - **TRIM (101):** the whole-volume pass, in steps between other requests, as SCRUB's. Answered when done with how many blocks were told.
  - **QUOTA_GET (102):** an owner's limits and use, or every owner's (`ALL_OWNERS`). A record each: owner (u32), the limits in blocks and files, and the blocks and files used (u64 each).
  - **QUOTA_SET (103):** an owner's limits, in `data` (u64 each, 0 for none). The first makes the volume keep quotas.
  - **RESIZE (104):** grow only, online, to `number` blocks or (0) to what the disk or partition holds. Answered with the old count and the new.
- **Who may ask** (`fileserver::admin_allowed`): only the root channel that may change files. The root's channel for reading is answered ReadOnly; an opened file's or directory's own channel, NotPermitted (EPERM). `serve_admin` answers QUOTA_GET, QUOTA_SET and RESIZE, and is tested on the host; the request loop runs TRIM's steps.
- **taajfs:**
  - `Volume::trim_start` and `trim_step` (`trim` is the two). A step first walks the other slot's tree again if a commit came since the last step: that tree is now the one a crash falls back to.
  - `BlockDevice::discards` and `BlockDevice::blocks`, with defaults that say no and "cannot say". The block cache passes both on. `Region` answers from the disk's INFO (asked once) and from its size as found at mount.
- **The file service:**
  - TRIM on a disk that takes no discards is NotSupported, not a count of blocks nothing was told of.
  - RESIZE is refused while a scrub or a trim runs (Busy): growing a volume with copies drops and remakes them, which moves their places.
  - Past the disk is TooBig; smaller is BadRequest.
- **Programs**, each with a manifest that asks only for `files`, and on every disk:
  - `fstrim [PATH]`: "fstrim: /: N blocks discarded".
  - `quota`, `quota get OWNER`, `quota set OWNER BLOCKS FILES`.
  - `growfs [PATH] [BLOCKS]`: "growfs: /: OLD -> NEW blocks".
- **libc:** `quotactl` with `Q_GETQUOTA` and `Q_SETQUOTA` for user quotas (`sys/quota.h`, `struct dqblk`), in Linux's units: limits in KiB, use in bytes. TaajFS keeps hard limits only: a soft one reads as 0, and is taken as the limit when no hard one is given. A volume that keeps no quotas is ESRCH, as Linux says for quotas not turned on.
- **`fstools64-test`** (`kernel/kernel64/scripts/fstools-test.sh`):
  - The host grows the test disk's image by 4 MiB and gives it as the system's disk with `discard=unmap`.
  - At the shell: `quota` (none kept); `with files cquota` (quotactl: set, read, a write past the limit EDQUOT, taken away); `quota set 0 1 0` and a shell write refused ("over the disk quota"); `quota`; `fstrim`; `df`, `growfs`, `df`.
  - On the host: the volume is 5120 blocks and `fsck` is clean.
  - The test starts no helper of its own: QEMU is `qemu-boot.sh`'s, which stops it however the test ends.
- **The merge of files-v2-df** into copies-2: Space (99) and Scrub (100) side by side in the IDL, each with its fields; `abi.lock` keeps both; the Store trait has `space` and the scrub's two.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| TRIM's length | In steps between requests, as the scrub | One request: on a big volume, every other program waits |
| A commit between steps | The other slot's tree walked again | The tree of the first step kept: after a commit it is no longer the fallback, and the new fallback's freed blocks would be told |
| A disk that takes no discards | NotSupported | A count: of blocks nothing was told of |
| Who may change quotas | The root channel that may change files | The owner of the asking process: the file service does not know who asks, only on which channel |
| Shrinking online | Not offered | Blocks past the new end may be in use by open files; tfstool shrinks a volume nothing has mounted |
| Growing a volume with copies, online | Allowed: copies dropped and made again, as offline; Busy beside a scrub or trim | Refused: the drop and remake are commits like any other, each crash-safe (names255-1's power cuts) |
| quotactl's block unit | Linux's (1 KiB), rounded up to TaajFS's 4 KiB when set | TaajFS's blocks: every program written for Linux would be four times off |

## Bugs

1. **The trim told the blocks of the other slot's free map.** Found by the new stepwise test's watching device: "block 4 discarded, and is the free map of generation 20". Cause: `older_tree`, since trim-1, kept the blocks the other slot's tree reaches but not its free map's. A mount of that slot reads its map: after a crash it would have read discarded blocks, and walked the tree instead (`read_free_map` falls back), so nothing was lost, but the map was gone. Fix: `older_tree` keeps the map's blocks, copies and all (`check::read_map`). Proof: `a_trim_in_steps_with_commits_between_tells_no_block_a_tree_needs`, which fails without it. The bug was in trim-1's `trim` too; its own test checked only the tree.
2. **quotactl refused every command (EINVAL).** Evidence: the first boot, "cquota: FAILED: a limit set (errno 22)". Cause: `QCMD(Q_GETQUOTA, USRQUOTA)` shifts 0x800007 left by 8, past an int's top bit; the int C passes is negative, and an arithmetic shift kept the sign. Fix: the command read as unsigned, as Linux does. Proof: "cquota: 12 checks, all passed".
3. **The boot test gave QEMU no disk.** Evidence: an empty serial log. Cause: `DISK= ... QEMU_ARGS="...file=$DISK..."` in one command: the shell empties DISK before it expands QEMU_ARGS. Fix: the image has its own name, IMAGE.

## How I checked it

- `taajfs`: 272 tests, 1 new: the stepwise trim with a change between every step of 200 blocks, through the block cache, each discard checked against both slots' trees and free maps and against unflushed writes.
- `fileserver`: 103 tests, 4 new:
  - quotas set, said and held to (a write past the limit is Quota);
  - growth to a number and to the disk, refused past it and smaller, read again after a remount;
  - a trim in steps that says how many;
  - the three requests refused on a read-only channel (ReadOnly) and on a non-root one (NotPermitted), and nothing grown.
- `make idl-check`: passed.
- `fstools64-test`: "fstools: a quota held (EDQUOT through quotactl, the shell's write refused); fstrim discarded 1014 blocks; growfs took the volume from 4096 to 5120 blocks, df said 20 MiB; fsck clean".
- The boot tests `touched-parts` names (boot64, aarch64, ahci64, nvme64, usb64, aarch64-pci, aarch64-noncoherent, aarch64-its, mnt64, aarch64-mnt, fstools64), and kill64, scrub64, trimdisk64 and packages64, one at a time under the lock: all 15 passed.

## Not done

- **A disk grown while the system runs** is seen at the next mount: `Region` knows the size it found at mount. Asking the driver again (INFO) for a whole disk, and reading the partition table again, would let `growfs` follow a disk grown under a running system.
- **Growing a partition** is the host's (the test disk has none): a GPT entry made bigger on TheTaaJ is the installer's kind of work.
- **Group quotas, soft limits and grace times**, and `quotactl`'s other commands (Q_QUOTAON, Q_GETINFO, Q_SYNC).
- **Who asks:** the file service cannot tell which owner a process is, so QUOTA_SET's guard is the channel, not "owner 0 only". A process's identity in requests is the IPC lane's.

## What I learned

- A test of a schedule has to move the ground under it: the trim was safe as one call, and showed its hole only when commits came between its steps.
- In `A= B="$A"` on one line, B sees the new A. A script's own names for its own values avoid it.

## Testing note

- `cd fileserver && cargo test`: "103 passed". `cd taajfs && cargo test`: "272 passed".
- `make fstools64-test`: the line above, then "fstools64-test passed".
- boot64, aarch64, ahci64, nvme64, usb64, aarch64-pci, aarch64-noncoherent, aarch64-its, mnt64, aarch64-mnt, fstools64, kill64, scrub64, trimdisk64, packages64: each "passed".
