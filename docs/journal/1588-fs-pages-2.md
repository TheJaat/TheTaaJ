# fs-pages-2: reads with no message while a file is as it was opened

## Why

fs-pages-1 found that half of a small file request is the two cross-CPU wakes of a message to the file service and its answer: about 30 us. Linux's read() of a cached file costs no context switch at all. This branch answers reads in the reading program wherever that can be proven correct, and fixes the two imaged test disks, which had become too small.

## Design

**What proves a read can skip the service.** J115's changes table (j115-rest-1) already does this for STAT: the service marks a path's slot, and those of the directories above it, *before* every change it makes - a write, a truncate, a rename of the file or of a directory above it, a link, a mode change - and marks `all` for anything that may change everything (a roll back, a failed commit that lost held writes). A client that read the table's count before a request knows the answer still holds while `valid(path, tag)` holds.

An OPEN through a program's private root (j115-13) is answered with the file's STAT, kept under exactly such a tag. fs-pages-2 keeps that answer with the open file (`files::Opened`: path, tag, size), for a plain file with one name. A change through a second name marks only that name, so a file with two names is left out, as J115 leaves it out. While the tag is valid, the descriptor's file is the one opened, still at that path, still that size.

**What libc answers from it** (`File::read_shared`, called first by read() and pread()):
- **A read at or past the size:** the end, with no message. A program reading a file to its end (cat, fread) no longer pays a request for the last, empty read.
- **From a descriptor's second read on:** the bytes. They are copied from the file service's single shared object of the file (J79's MAP_SHARE, read-only, asked for once), which J79 already keeps coherent with every write() (`shared_after`: written bytes are put into the pages there before the answer goes). The copy is made by MEMORY_READ with a 1 s deadline, not through a mapping.
  - A missing page is asked of the service, as a touch would be.
  - A page the service cannot give (a lost disk), or not in time, is an error. libc then asks the service, which answers EIO properly, instead of the program taking a fault.
  - One read stays a request, so a file read only once costs no MAP.
- **The check is a seqlock:** `valid` before the copy and again after it. The service marks before it changes anything, so a copy that a change overlapped sees the mark afterwards. The read is then asked of the service, and so is every later one.

Sources: Linux's page cache, where read() of a cached page is a copy with no switch, and its seqlock-protected size (i_size_read). Fuchsia's VMO-backed reads in fdio, where a file's pages are a kernel object the client reads directly.

**Kernel (TheKernel):** MEMORY_READ with a deadline also reads a file's shared object (`pager::FILE`), as it reads a clean one (loader-safe-1). The deadline bounds the wait whoever the pager is. A swap object stays refused, since its pager may be the asker itself.

**fs:**
- Clients' kept answers of a shared file are pinned (never valid) only once a writable handle of it has been given (`SharedFile::writable`). Pages written through a writable mapping change the file without a request; an object only read through changes only by marked requests.
- A new read-only object leaves 16 of the 64 shared places to writable mappings, which have no other way to be shared.
- When `all` moves, fs drops the pages of every object only read through before it serves the next request. A failed commit loses held writes from the store, but those bytes were already put into the pages.

**Ended for good, back to requests:** any change seen; a failed copy; the file's channel found closed. A service started again without a hold makes a new table, which the old one never hears of. One started with a hold adopts the table and marks `all`.

## Not covered (requests as before)

- **Files opened before a program's private root is open.** The private root opens at the program's fourth path request (PRIVATE_ROOT_AFTER, j115-13), which spares short programs an OPEN. The bench's pread loop looks at the file four times first, as a program that reads a file repeatedly has done.
- **Files on another service's mount, and files with two names.**
- **Writes.** Steps 2 (block reservation at fault time) and 3 (writable shared pages) were not started; see Known, not done.

## Measured

The guest is KVM, `-cpu host -smp 2 -m 2G`, `taajbench loop`, second runs, under the perf lock.

| Loop (us each) | Before | After | Linux |
|---|---|---|---|
| pread of the same 4 KiB, one descriptor | 21.0 | 2.2-2.5 (1.25 before the review added the file channel's polls) | 0.15 on the host (not the VM) |
| open, read 4 KiB, read to the end, close | read + about 20 | the same as read | - |
| open, read 4 KiB, close (small_read) | 49-67 | unchanged (one read is a request) | 1.20 (bench-1) |

"Before" for pread is this branch with the shared copy not taken. The descriptor was opened before the private root existed, so it ran the request path. The readall row is the same comparison: its end costs nothing now.

The host's load average was 3 to 6 on 8 cores. The two polls of the file's channel, one before and one after the copy, cost about 1 us of the 2.2. They are what makes a restarted service without a hold safe. A cheaper sign of the service's end (a generation word in the table, which only a new table changes) would bring the copy back to about 1.2 us.

## Bugs

- **fixed** (found before review) The pread loop never took the shared path, because its descriptor was opened before the private root was. The loop now looks at the file first; the limit itself is documented above.
- **fixed** (review 1) A service restarted without a hold left an old table that was never marked again, so reads could stay on stale pages. The file's channel is now polled.
- **fixed** (review 1) Read shares could take all 64 shared places from writable mappings. 16 are now reserved.
- **fixed** (review 1) A failed copy left the share on, so each later read waited for its deadline first. It now turns the share off.
- **fixed** (review 1) A failed commit's lost held writes stayed in the pages a later open would read. Read-only pages are now dropped when `all` moves.
- **fixed** (review 1) An OPEN answer without metadata was taken to say one name.
- The imaged64 and imaged-restart64 disks were too small for today's programs. They are now 16 and 64 MiB.

## Known, not done

- **Step 2, TaajFS block reservation at fault time (ext4-style delayed allocation with reservation), and step 3, writable shared pages:** not started in this branch; there was no time left after step 1's review rounds. Step 3 also needs the crash mark extended to writes made through a mapping.
- **Step 4, the writer's own stat updated from its write's answer:** not started.
- **Measuring the new loops under Linux in the same VM:** not done; the Alpine image was not on this machine.

## Testing note

- Coverage: fileserver 89.7% (floor 88), kernel/abi 91.2% (87).
- Host tests: fileserver 397 + 19, including new tests for the shared-read rules, the pins, the reserve and the dropped pages; abi `memory_read` with the FILE cases.
- clib in the guest: 941 checks pass, including 21 new shared-read checks: a write through another descriptor, bytes added, truncate, a rename over the name (the open file stays the old one), a second name, an empty file, lseek.
- Boots, on 31bfbefc7, one at a time: faults64 (20 runs), faults64 with FAULTS_KINDS=cache,lies,power,service, boot64, imaged64, imaged-restart64, kill64, diskfail64, crypt-restart64, hibernate64, suspend64, fs-suspend64, power64, swap64, pagerrestart64, quickboot64, install64, update64, keyring64, keyringtpm64, crashrec64, fsbench64, profile64 - all passed.
- Review: an independent reviewer on each commit; three rounds, the last clean.
