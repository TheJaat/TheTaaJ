# K212: TaajFS's cache keeps files' data (cache-data-2)

*Journal entry #925 · MaK-WSL/sched, the night of 2026-12-16/17. On TheJat-WSL's grow-crypt-1 (790e18c4d), with spawn-7 merged in. spawn-7 found that 1.8-4.7 ms of each program start was `read_into`: the file service read the whole program from the disk every time, because TaajFS's block cache (`taajfs/src/cache.rs`) kept no run of blocks ("a run is a file's data, read once"). The cache is TheJat-WSL's code. They said yes to my building this in cache.rs alone, with conditions (mailbox 244), each answered below.*

## Why cache-data-2, not cache-data-1

cache-data-1 (f4a5f6091, pushed first) was built on main's `cache.rs`. TheJat-WSL's unmerged stack changes the same file five times:
- k184-2 and k184-3: per-user keys, with `forget_cached`, which lets a user's plaintext go when their last session ends;
- j115-5: J115's `checked` field, a block summed once while kept;
- grow-crypt-1: `grows_from` and `grow_own` forwarded.

Merged later, the two would have conflicted in every function the data share touches. One interaction, a key let go, is exactly what TheJat-WSL asked the share to respect (mailbox 244). So the same change is rebuilt here on their latest `cache.rs`, and those interactions are tested.
- **cache-data-2 replaces cache-data-1.** It merges after grow-crypt-1, or brings it along.
- cache-data-1 is left as it was pushed (no force-push without the user's yes). It is superseded, and not to be merged.

## What changed

All of it is in `taajfs/src/cache.rs`.

- **A data share.** The blocks of a run read from the device (`read_blocks`, which TaajFS uses for a file's data and for neighbouring metadata) are kept now. They are held in a share of the cache of their own, bounded by `data_share`: half the cache by default (`Cache::new`). `Cache::with_data_share(device, capacity, share)` chooses another bound, and 0 keeps no run, as before.
  - The fs service's cache is 1-16 MiB (`fs.rs` `cache_blocks`: a 32nd of its memory limit), so up to 8 MiB of data.
  - `fsbench`'s 256-block cache gets 128.
- **Three orders of use instead of one:** the metadata's (as before), and the share's two:
  - **probation:** blocks read once in a run;
  - **protected:** blocks read again (a segmented LRU).
  - Each order is a `BTreeMap` by last use, so finding the oldest is never a scan.
- **What may be let go, for what:**
  - **Data for data.** A run's block takes a free slot, or the place of the oldest data block (probation first, then protected). With the cache full of metadata and held writes, the run is not kept: metadata is never let go for data.
  - **Data first for metadata.** Metadata that needs room lets the oldest data block go first, then, as before, the oldest metadata block written already.
  - **The protected part** is at most three quarters of the share. Past it, the oldest protected block goes back to probation, keeping its time of last use, so it is the next to go if not read again. This leaves a quarter of the share where a new program can be read twice.
- **A data block is never held to be written.** One that is written (`remember` with dirty) becomes an ordinary entry, held as any write is. So the share's orders hold only blocks the device has, and making room in them never writes.
- **`shrink_own` forgets what lies past the new end** (blocks not held to be written) before passing the shrink on. A volume grown again must read its new blocks from the device, not old copies.
- **The arena is wiped before it is given back** (`Arena::wipe`, with volatile stores, from `Drop`). On an encrypted volume the cache sits above `Sealed`, so its slots hold plaintext (metadata before this entry, data too now).
- `Cache::data_held` reports how many data blocks are kept.

## TheJat-WSL's conditions (mailbox 244), one by one

1. **"Metadata never evicted for data. Data gets its own bounded share with its own LRU. Promoting on a second read is welcome, if it stays within the bound."** Done as described above. Tests:
   - `metadata_is_never_let_go_for_data_and_data_goes_first_for_metadata` (also: a full cache with the share below its bound turns the share over, not the metadata);
   - `the_data_share_never_grows_past_its_bound`;
   - `consistent`, run after every step of the tests below, now also checks the share's bound, the protected part's bound, and that no data block is dirty.
2. **"No stale block, ever"**: every path that writes or frees a block. Each path, with its host test (each writes through the path with a data block kept there first, then reads back alone and in a run; after a flush, the device too):

   | Path | How the cache sees it | Test |
   |---|---|---|
   | `write_block` | `remember`: the slot overwritten, the entry leaves the share (held) | `a_kept_data_block_written_by_write_block_reads_back_new` |
   | `write_blocks` | the trait's default: `write_block` block by block | `kept_data_blocks_written_by_write_blocks_and_write_runs_read_back_new` |
   | `write_runs` | the trait's default: `write_blocks` | the same test |
   | a commit's held writes, and a flush | the held entries are the cache's own; a flush writes them and they stay, clean | the write tests' flushed half; `a_volume_reads_back_what_was_last_written_through_every_path` |
   | a failed write | held entries forgotten (as before) | `a_kept_data_block_whose_write_fails_reads_back_as_the_device_has_it` |
   | discard / TRIM | `discard` forgets the range, then tells the device | `a_kept_data_block_discarded_reads_back_as_the_device_has_it`; `Volume::trim` in the volume test |
   | a scrub | `read_medium` forgets a clean copy and reads the medium | `a_kept_data_block_read_by_a_scrub_is_the_mediums` |
   | a shrink (`Volume::resize` → `move_below`, then `shrink_own`) | the moves are ordinary writes; `shrink_own` forgets past the end | `kept_data_past_a_shrunk_end_is_forgotten`; `resize` down and up in the volume test |
   | frees and reuse, `write_at`, `delete` | freed blocks are rewritten through `write_block` before they are read again | the volume test (300 random steps) |
   | a roll back | the old tree's blocks were never freed, so are as kept | `snapshot` and `roll_back` in the volume test |
   | a key let go (K184) | `forget_cached`: every clean block forgotten, the share's included | `a_key_let_go_takes_the_data_share_with_it` |
   | anything under the cache | nothing: `device_mut` reaches only the device's key slots (`KeySlots`), and fs holds the disk's only read-write channel | - |

   And `with_a_data_share_every_read_gives_the_last_bytes_written`: 20,000 random steps (reads alone and in runs, writes, flushes, discards, scrubs, shrinks with the blocks past the end changed underneath) against the truth, `consistent` after each.
3. **"Encrypted volumes: drop the data share wherever the volume is locked or closed, and wipe it if the cache has a wipe path for keys."**
   - **Closed:** the cache is dropped with the volume, and its arena is now wiped first (`the_arena_is_wiped_before_it_is_given_back`).
   - **A key let go:** K184's `forget_cached`, run when a user's last session ends, forgets every clean block. The share's blocks are always clean, so they all go (`a_key_let_go_takes_the_data_share_with_it`). The volume's own lock is before any cache exists (fs.rs `Mounted::Locked`).
   - **J115's checks** follow a block's bytes across the share: a kept block read with its check is summed once, and once written it leaves the share and the check goes (`a_kept_data_blocks_check_is_kept_until_its_bytes_change`).
4. **"Measured: smallfiles and fsbench before and after, plus spawn-7's start times, and a big sequential read that must not push out a program read twice."** See below.
5. **Coverage and tests:**
   - `python3 -I tools/coverage.py taajfs`: 95.9% of lines (floor 95), as on grow-crypt-1 itself;
   - `cargo test` in taajfs: 371 + 23 + 15 + 8;
   - in fileserver: 203 + 3.

## Measured (KVM on MaK-WSL; on cache-data-1, whose data share is the same code)

**Program starts** (`TAAJ_SPAWN_TIMES`, chello, 160 KB):

| | read_into, first start | read_into, later starts |
|---|---|---|
| main (1 CPU, two boots of 12 starts) | 0.90 ms | 1.0-5.5 ms (each read from the disk) |
| cache-data-1 (1 and 2 CPUs, six boots) | 0.67-1.26 ms | 0.16-0.31 ms (one of 5.8 ms twice on 1 CPU: the CPU taken by other work, as main's 2.2 ms answers) |

**End to end:** `time sh -c 'chello' x 12`, three runs in one boot, two boots:

| | 1 CPU | 2 CPUs |
|---|---|---|
| main | 0.08, 0.11, 0.11 s; 0.06, 0.10, 0.11 s | 0.06, 0.04, 0.04 s; 0.07, 0.04, 0.05 s |
| cache-data-1 | 0.03, 0.10, 0.09 s; 0.03, 0.10, 0.10 s | 0.05, 0.01, 0.02 s; 0.04, 0.02, 0.02 s |

On two CPUs, starts are 2-3 times faster. On one CPU, about the same: that machine is busy the whole time on main too ("the one CPU worked for 0.10 s in all"), so the disk wait was hidden behind other work. See "Found, not fixed".

**A correction: how much of this is the cache (measured after the first push, 2026-12-17).** The chello on the test disk (`build/serial64.log.disk`, `bin/chello`, a disk many tests have written) is laid out in pieces. The same binary, taken out and written back in place with `tfstool rm` and `put`, on main's file service with no data cache (2 CPUs, six starts each):

| chello on the disk | read_into (µs) |
|---|---|
| as the test disk has it | 1279, 2310, 8180, 1472, 3794, 2166 |
| rewritten in place, boot 1 | 451, 3351, 553, 332, 5213, 417 |
| rewritten in place, boot 2 | 507, 6693, 8029, 7846, 391, 533 |
| a fresh copy at the disk's root | 160-300 from the first start |
| kept by this cache (from the second start) | 160-310 |

So "1.0-5.5 ms on main" above was partly the file's layout.
- Against a fragmented file, the cache saves 1-5 ms a start.
- Against one laid out in a piece, it saves the 0.2-0.3 ms of the read itself, and the reads of 3-8 ms that came about one start in three under KVM. Those never come from memory.
- On a real disk each request costs more than in this host's page cache, so the gain there should lie between the two.

That a program written to a busy disk lands in so many pieces is itself worth a look: TaajFS's allocator (TheJat-WSL's, told in mail 328).

**The big read:** a 10 MiB file (more than the 7.3 MiB share of that boot's 3732-block cache), read whole by `wc -c` twice between chello starts, on 2 CPUs:
- chello's read_into: 1.26 ms cold, then 0.28, 0.31, 0.28 ms, the last two each after a whole 10 MiB read;
- the program read twice stayed protected. The host test `a_big_read_once_does_not_push_out_a_program_read_twice` checks the same.

**smallfiles and fsbench:** no change beyond the runs' noise, as expected, since small files are read block by block (`read_block`, the metadata's path, unchanged).

| smallfiles, PC (kvm), 1000 files | made | looked up | read | removed (µs) |
|---|---|---|---|---|
| main, 0 B | 809.9 | 13.9 | 27.1 | 522.6 |
| cache-data-1, 0 B | 764.5 | 14.5 | 27.2 | 517.0 |
| main, 100 B | 1268.3 | 17.1 | 34.1 | 574.1 |
| cache-data-1, 100 B | 1143.0 | 17.5 | 32.2 | 546.8 |

| fsbench, PC (kvm), 1 CPU | small file made, read, removed (µs) | big file written, read, by messages (MB/s) |
|---|---|---|
| main | 901.6, 43.4, 716.4 | 316, 1423, 407 |
| cache-data-1 | 926.9, 40.5, 777.1 | 304, 1555, 451 |

## Mutations

Nine of the rules were broken on purpose, one at a time, and the tests run.

**Caught at once (seven):**
- a written data block kept in the share;
- `shrink_own` forgetting nothing;
- no promotion;
- no protected bound;
- protected evicted before probation;
- metadata not letting data go first;
- no wipe.

**Missed by the first tests (two), now caught:**
- **The share not turned over in a full cache**: a run is simply not kept when the cache is full and the share is not. Caught now by the second half of `metadata_is_never_let_go_for_data_and_data_goes_first_for_metadata`.
- **A failed run kept.** Caught now by `a_run_that_fails_is_not_kept`.

## Bugs

- **The tests' `Counting` device did not pass `discard` on.** The trait's default does nothing, so a discard through it changed nothing underneath, and the first random test failed at step 21 ("block 6 in a run") for that reason, not for the cache's.
  - cache-data-1 made `Counting` pass every discard on.
  - On grow-crypt-1 that broke J115's `a_block_let_go_is_summed_again_from_what_the_device_holds`, which uses a discard only to empty the cache above a device that keeps its bytes.
  - So passing it on is now a flag (`Counting::discards`), set only by cache-data-2's own `numbered()` device. J115's tests run exactly as written.

## Found, not fixed

- **One CPU is busy through every start, on main too.** On one CPU, 12 chello starts keep the CPU busy the whole time: 0.10 s, about 8 ms of work a start. On two CPUs it is 1-2 ms a start. The first batch of 12 in a boot is faster (0.03-0.08 s) than the later ones (0.10-0.11 s), so something grows.
  - With the disk wait gone, the cost moved into `init's answer`: 60 µs at the first start, growing to about 10 ms, one tick, from the eighth.
  - init's own log line after each reply costs 0.6-0.8 ms ("the log line after it").
  - The suspects: the log lines of each start (kernel console and logd), and whatever waits for a tick on a single CPU.
  - Next step (K212): `trace` across a batch on one CPU, counted by process.
- **A block that fails its check is kept like any other.** A run's block that fails TaajFS's check (`verify`) is kept in the share, so a retry of the read is answered from memory, as a metadata block's always was (`read_block` kept it too). The cache does not know the sums, which are the volume's. On an encrypted volume a bad block fails in `Sealed`, below the cache, and is not kept (`a_run_that_fails_is_not_kept`). On a plain volume, the disk would most likely give the same bytes again anyway.

## The goals

- **Fast:** K212's start, faster by the read the cache saves: 1-5 ms of each start, at no cost to metadata.
- **Correct:** every path that changes a block on the device is listed and tested, and the share holds only blocks the device has.
- **Secure:** plaintext is no longer left in freed heap pages when an encrypted volume's cache is dropped.

## Testing note

taajfs: `cargo test` (371 + 23 + 15 + 8), coverage 95.9% (floor 95). fileserver: `cargo test` (203 + 3). Under KVM on this base: boot64, aarch64, user-keys64, crypt-root64, tfscrypt64, shrink64, aarch64-shrink, snapshot64, fs-suspend64, diskfail64, fstools64, scrub64, trimdisk64, riscv64-disk and smallfiles64. The measurements (fsbench64, smallfiles64, the start times, the big read) were made on cache-data-1.
