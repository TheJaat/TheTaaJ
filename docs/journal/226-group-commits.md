# Group commits: the requests waiting together, on the disk together

*Journal entry #226 · J71, the `taajfs` lane (TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "the requests that arrive while one commit is being written go into the next commit together, so many small writes don't each rewrite the path to the root and the superblock. A reply still goes out only once its commit is on the disk." It covers E4.*

## Why

Every change TaajFS makes is a commit: new blocks, a new path of directories up to the root, then the superblock, with a flush before it and one after (entry 190: "every change is two flushes"). A flush is the slowest thing a disk does. The file service took one request, committed it, answered, and took the next. So eight programs each writing a small file asked the disk for 32 flushes, one after another, while the others' requests waited in the channel.

## What it is

**The file service answers in groups.** When a channel is ready, `fs` serves that request and then every request already waiting, on any of its channels, up to 32. It keeps their answers. Then it commits once and sends the answers. An answer still means what it meant: what the request did is on the disk.
- A program alone never waits for a group. Its next request comes only after its answer, so its group is a group of one: one commit, as before.
- Each request still succeeds or fails alone. A refused request changes nothing, and the ones before it in the group stand.
- A request reads what the ones before it in its group changed. Its answer goes out after the commit, like theirs.
- A STALL request (the watchdog's test) ends its group: answered, then silence, as before.
- What waits on an output stream is added before each request, as before, and is now part of the group's commit (E4).

**TaajFS holds** (`Volume::hold`, `Volume::commit_held`). While holding, a change does everything it did, but its commit only records the new root as *pending*. The next change builds on the pending tree, and the volume reads as that tree. `commit_held` publishes the last pending root with one superblock. Nothing committed is written over in between, so a power cut before that superblock lands leaves the volume as it was before the first held change. Without `hold`, every call commits before it returns, as before. That is what the C tool does, so `crosscheck.sh` compares the same thing it always did.

The fileserver crate's `Store` gains `hold` and `commit_held`. The disk store passes them to TaajFS; memory, `/dev` and `/proc` have nothing to hold.

## Three things that had to be right

1. **A request that fails in the middle of a group.** A failed change rebuilds the free map, to free what it allocated. The rebuild walked the committed tree, so it would have counted the earlier held changes' blocks as free, and the next request could have written over them. Now it walks the pending tree too.
   - The first test of this found a second problem. After such a rebuild, the pending tree's own blocks were in neither list: not committed, and no longer "fresh" (handed out since the last commit). A later held change that replaced one of them left it used for ever: the test's check that the kept free map equals a rebuilt one failed at block 9. The rebuild now marks the blocks only the pending tree reaches as fresh again, as they were.
2. **A version raised in the middle of a group.** A long name raises the volume's version, which commits the tree twice, and that commit would have freed the held changes' blocks. The changes held so far are committed first, with a commit of their own, and holding goes on. If that commit fails, the requests before it were already answered as done (in memory), so `commit_held` reports the failure at the end, even though nothing new was held after it.
3. **A group whose commit fails.** None of its changes is on the disk, though every request that made one succeeded. Each request in the group is answered `DiskError`. The service's memory, the open files' paths followed through renames, no longer matches the disk, so `fs` says so and ends. init starts it again from what the disk holds. (A disk that fails a write is rare; a commit of one that failed before left the same doubt.)

## The numbers

**Exact, on the host** (fileserver's `blocks` example: the same store and cache `fs` uses). Two new rows: eight programs at once, each sending TRUNCATE then WRITE, so the eight TRUNCATEs are one group and the eight WRITEs the next:

| Request | Blocks written | Flushes | Blocks read |
|---|---|---|---|
| A new file of 1 KiB, one program (as before) | 10.0 | 4.0 | 0.0 |
| A new file of 1 KiB, 8 programs at once, per file | 8.3 | **0.5** | 0.0 |
| A file of 1 KiB removed, one program (as before) | 3.5 | 2.0 | 1.0 |
| A file of 1 KiB removed, 8 programs at once, per file | 2.6 | **0.2** | 1.0 |

An eighth of the flushes, and fewer blocks.

**Timed, on TheTaaJ** (`fsbench64-test`, a new case: 200 small files written by four threads at once, 50 each). The same fsbench, before with groups of one (`GROUP_MAX` 1, exactly the old behaviour: a commit per request, answered after it) and after:

| Machine | CPUs | Small file, one writer (us): before, after | Small file, 4 writers at once (us): before, after |
|---|---|---|---|
| PC (KVM) | 1 | 1380.8, 1240.3 | 1323.5, 1440.0 |
| PC (KVM) | 2 | 1903.1, 1968.3 | 1812.2, **1480.7** |
| AArch64 (emulated) | 1 | 6739.1, 6963.0 | 7674.9, **6000.4** |
| AArch64 (emulated) | 2 | 7932.1, 8260.4 | 7659.4, **5989.4** |

What they say:
- **Four writers: 22% faster emulated, 18% on two CPUs under KVM.** On one CPU under KVM it was 9% slower in this run. The one-writer case, unchanged in code, moved 10% between the two runs, so that is within the noise, but it is not a gain.
- **The test disks hide most of it.** They are attached with `cache=unsafe` (`qemu-boot.sh`): QEMU answers a flush without waiting for the host's disk. So the times show only the CPU's share. On a real disk each flush is milliseconds, and an eighth of them is the gain that matters.
- **The groups form.** A count `fs` printed for one run (taken out again): of about 16,000 requests, 480 to 580 were answered in a group of two or more on each machine. That is the four writers' 400 requests and a few others. Everything one program did alone stayed a group of one.
- The rest of the table (the big file, 2000 names, mounting) is unchanged within the noise. Both tables in full are in `build/fsbench64.log.summary`.

## Not done

- **The path to the root is still written for each change.** A group writes one superblock and two flushes, but each change in it still writes its new directories, and the next change in the group copies them again. Those blocks go to the disk as they are made (the cache writes through). Holding them in the cache until the commit, and dropping those replaced before it, would write each directory once a group, not once a change (not measured: the 8.3 blocks per file would fall by about the two directory blocks each of a file's two requests writes). That changes what TaajFS asks of a block device (a way to drop a write not yet on the disk), so it is its own step, for later in the lane.
- **One program never shares a commit.** It waits for each answer. That is what an answer means, and J78 (several requests in flight) is the item that changes it.

## In other lanes' files

- `user/src/bin/common/serve.rs` (the `files` lane's request loop, shared by `fs` and `dev`): served in groups.
- `fileserver/src/lib.rs` (the `files` lane's `Store`): `hold` and `commit_held`, which do nothing unless a store has something to commit.
- `kernel/kernel64/scripts/fsbench-test.sh` (TheKernel): the four-writer line is required, and is a column of the summary.

## Checked

- **taajfs, `cargo test`:** 83 tests, five new:
  - held changes are one commit, and the same tree and the same free blocks as the changes made one by one;
  - a change that fails while holding keeps the ones before it, and no block is lost or kept;
  - holding with nothing changed writes nothing (a disk that refuses every write);
  - the power cut after every possible write, during the held changes or at the commit: the volume mounts as before the first held change, or with all of them, never some;
  - a version raised while holding commits the changes before it, and a failure of that commit is reported by `commit_held`.
- **fileserver, `cargo test`:** 56 tests, two new: requests served through the protocol while holding reach the disk in one commit, reading what the ones before them changed; a held commit cut at every write is a `DiskError`, and the store reads as the disk is at once.
- **`fsbench64-test`:** the tables above, on both machines, 1 and 2 CPUs.
- **`boot64-test`** (with the stall and the watchdog), **`aarch64-keys-test`**, **`handles64-test`** (open files), **`kill64-test`** and **`make kernel64-test`**: pass.
- **`make tfscheck`** (`crosscheck.sh`): `crosscheck passed`. Without `hold`, the Rust tool writes what the C tool writes.
- The full `make test64` is for the night.

## Testing note

| Do | You should see |
|---|---|
| `make fsbench64-test` | `fsbench: small files, 1 KiB, 200 of them from 4 threads at once: made and written N us each`, and a column for it in the table |
| `cd fileserver && cargo run --release --example blocks` | `8 programs at once` rows with 0.5 and 0.2 flushes per file |
| `cd taajfs && cargo test held` | the group-commit tests pass |

Automated: `cargo test` in taajfs and fileserver (in `make kernel64-test`); `fsbench64-test`, `boot64-test` and the rest (part of `make test64`).
