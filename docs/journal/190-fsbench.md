# The file-system benchmark: what file work costs, and where TaajFS spends it

*Journal entry #190 · J70, the `taajfs` lane's first item (TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "many small files made, written and removed; one big file written and read; a directory of thousands of names looked up; mount time of a full volume; blocks written per request. Both CPUs, KVM and emulated, the numbers kept in the journal". J71-J75, TaajFS version 7, are to be measured against it.*

## The numbers

`fsbench64-test`, on TheJat-WSL (KVM for the PC, AArch64 emulated), 1 and 2 CPUs, a volume of 32 MiB:

| Machine | CPUs | Small file of 1 KiB: made, read, removed (us each) | Big file, 8 MiB: written, read into memory, read by messages (MB/s) | 2000 names: made, looked up, removed (us each); listed (ms) | Mount: empty, full (ms) |
|---|---|---|---|---|---|
| PC (KVM) | 1 | 1117.7, 205.9, 495.8 | 44, 743, 11 | 2143.0, 763.1, 2095.3; 12 | 4.0, 19.0 |
| PC (KVM) | 2 | 1872.7, 354.2, 731.1 | 33, 721, 7 | 2572.5, 791.0, 2525.2; 11 | 21.2, 24.2 |
| AArch64 (emulated) | 1 | 6632.7, 1375.0, 3301.7 | 10, 231, 1 | 11436.9, 4028.4, 10400.4; 61 | 11.1, 24.7 |
| AArch64 (emulated) | 2 | 7560.0, 1571.6, 3522.0 | 9, 193, 1 | 11769.6, 4338.3, 10937.4; 66 | 8.7, 21.8 |

On the host, exact: what each request costs the disk (fileserver's `blocks` example, on the store `fs` serves from, with its cache of 256 blocks):

| Request | Blocks written | Flushes | Blocks read |
|---|---|---|---|
| A new file of 1 KiB (TRUNCATE, then WRITE: what `Files::write` sends) | 10.0 | 4.0 | 0.0 |
| 1 KiB written over the start of a file of 1 KiB | 6.0 | 2.0 | 2.0 |
| 1 KiB appended to a growing file | 4.0 | 2.0 | 0.0 |
| A file of 1 KiB removed | 3.5 | 2.0 | 1.0 |
| 1 MiB written to a new file, in one request (WRITE_FROM) | 259.0 | 2.0 | 1.0 |
| A file of 1 MiB read, 64 KiB a request | 0.0 | 0.0 | 226.2 |
| An empty file made in a directory, up to 2000 names | 13.3 | 2.0 | 0.0 |
| A name looked up in that directory of 2000 (STAT) | 0.0 | 0.0 | 0.0 |
| A file renamed in it | 22.0 | 2.0 | 1.0 |
| A directory made | 3.0 | 2.0 | 0.0 |
| Mounting a volume with 4011 of 8192 blocks free | 0 | 0 | 2083 |
| Mounting it full (156 blocks free) | 0 | 0 | 2098 |

The times vary from run to run, and with the host's load: the PC's empty mount took 4 ms on one CPU and 21 ms on two in the same run. Four machines booting at once are part of that. They are a baseline, not a constant. The block counts do not vary.

## What they say

- **Every change is two flushes**, and a small file made with `Files::write` is two requests, so four. Each change commits on its own, two flushes each. A flush is the disk's slowest answer, so this is where J71's group commits, many changes to one commit, will count most.
- **A new 1 KiB file writes 10 blocks** (40 KiB for 1 KiB of data); **a rename in a big directory writes 22**.
- **A name made in a directory of 2000 writes 13 blocks; a name looked up there takes about 0.8 ms** under KVM (4 ms emulated), with nothing read from the disk (the cache holds it all). The lookup is a walk through the whole directory. That is J72's: hashed directories.
- **Mounting reads about 2,100 blocks**, 8 MiB of a 32 MiB volume, whether the volume is half full or full. Which blocks are free is not kept on the disk (J73's item: "the free map on disk"), so mounting works it out from the tree. Under KVM it is 19 to 25 ms for a full 32 MiB volume; it grows with the tree, not with the data.
- **Reading by messages is 60 times slower than into memory**: 11 MB/s against 743 under KVM. A READ carries 4 KiB and goes by name, so each one looks the file up again: about 0.35 ms each, 2048 of them for 8 MiB. Why one READ costs that much I have not measured yet. `trace` and `profile` (K139, K140) can say.
- **Two CPUs are slower than one** for small requests: 1.9 ms against 1.1 ms for a small file. Most likely the cross-CPU wake-up that K60's IPC benchmark found for messages: each request is a round trip to `fs`, which may wait on the other CPU. That is `sched`'s K192.
- **Emulated, everything is 5 to 6 times slower**, the disk and the CPU alike.

## How

- **`fsbench`** (`user/src/bin/fsbench.rs`), on the disk in `/bin`, run as `with files fsbench all`. Each measurement is a mean, through `taaj::file_service()`, as any program does it:
  - **small files:** 200 files of 1 KiB, each made and written (`Files::write`), then each read whole, then each removed;
  - **one big file:** 8 MiB written 1 MiB a request (WRITE_FROM). Then read twice, both checked to the byte count: into a memory object (READ_INTO), and by messages (READ);
  - **a directory of 2000 names:** each made empty (a WRITE of nothing, as `open` with `O_CREAT` does), each looked up in a mixed order (n × 7919 mod 2000 visits each once), the whole listed, each removed.
- **`with files fsbench fill`** writes files of 1 MiB until the service says the volume is full, and keeps them.
- **The mount time is `fs`'s own:** its ready line now ends `mounted in N ms` (`user/src/bin/fs.rs`), at every boot. The test boots each machine twice on one disk. The first boot mounts it nearly empty, then runs `all` and `fill`; the second mounts it full.
- **The blocks are counted on the host** (`fileserver/examples/blocks.rs`), on a disk in memory that counts reads, writes and flushes. Under it is the same `DiskStore` and `Cache` that `fs` uses. The count depends only on TaajFS's code, so there it is exact.
- **`fsbench64-test`:**
  - four machines at once (the PC and AArch64, each on 1 and 2 CPUs), each booting twice;
  - then the host count;
  - it checks that every measurement ran and nothing failed, never how fast;
  - the tables above are its `build/fsbench64.log.summary`, printed at the end;
  - about a minute and a half on TheJat-WSL.

## Found on the way

- **The ready line can come after the prompt.** On AArch64, `[fs] ready: ...` came after the shell's `taaj:/> ` on the same line: `fs` mounts while the shell is already waiting. The test's first patterns expected it at the start of a line. They now find it anywhere.
- **`touch` makes nothing.** On a name that isn't there, it's `NotFound`. It sets the time of a file that is. An empty file is made the way `open` with `O_CREAT` makes one: a WRITE of nothing.

## In other lanes' files

- `user/src/bin/fs.rs` (the `files` lane's protocol side and `taajfs`' store side): the mount timed, on the ready line.

## Checked

- `fsbench64-test`, new: the tables above.
- Quick checks: `boot64-test` (fs's ready line is matched by its start), `cargo test` in `fileserver`.
- The full `make test64` is for the night.

## For later

- **J71 to J75** (`taajfs`): run `fsbench64-test` before and after, and put both tables in their entries. Flushes per change and blocks per new name (J71, J72), and blocks read to mount (J73), are the numbers to bring down.
- **One READ's 0.35 ms:** where it goes, with `trace` and `profile`.
- **K192** (`sched`): small requests on two CPUs.

## Testing note

| Do | You should see |
|---|---|
| `with files fsbench all`, with `fsbench` on the disk (`tfstool put DISK bin/fsbench user/target/x86_64-unknown-none/release/fsbench`) | The three measurements and `done in ... ms` |
| A boot with a TaajFS disk | `[fs] ready: TaajFS on the disk, ...; mounted in N ms` |
| `cd fileserver && cargo run --release --example blocks` | The table of blocks per request |
| `make fsbench64-test` | The tables, for 1 and 2 CPUs, a PC and AArch64 |

Automated: `make fsbench64-test` (part of `make test64`).
