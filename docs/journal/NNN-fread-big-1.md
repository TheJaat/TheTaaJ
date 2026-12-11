# C's big reads in few requests (fread-big-1)

*Journal entry #NNN · fread-big-1, written on TheJat-WSL, 2026-12-11. cp-big-2's Not done, in the `libc` lane; on cp-big-2.*

## Why

cp-big-2 made `Files::read` read a big file 4 MiB a request, through READ_INTO_AT. C programs do not read through `Files::read`. libc's `read()` on a file is `File::read_at`: one READ a call, and a READ brings at most a message, 16,383 bytes, however much was asked for. So a C program that read a 16 MiB file made about 1,024 requests, whether it did one `fread` of it all or `read()`s of a megabyte.

## What it is

- **`taaj::files::ReadWindow`** (`user/src/files.rs`): a memory object an open file's big reads come through.
  - It is made at the first read of more than a message, as big as that read, and made again bigger when a bigger read comes. It is never bigger than READ_INTO_MAX (4 MiB).
  - It is kept between reads and let go when dropped. A memory object's frames are made and zeroed whole when it is made, so made once, not once a read.
  - It remembers whether the service knows READ_INTO_AT, so a service that does not is found out once.
- **`File::read_at_with(offset, out, &mut window)`**:
  - Up to a message is a READ, as `read_at` is: a 100-byte `read` costs no memory object.
  - More is one READ_INTO_AT of up to 4 MiB into the window, then copied to `out`. It returns how many came: fewer at the end of the file, and never more than 4 MiB a call, as `read` may.
  - A service that does not know READ_INTO_AT is read with READs from then on. It answers BadRequest or NotSupported, or, as the file service from before cp-big-2 does, closes the answer's channel.
- **libc** (`libc/src/descriptors.rs`): the open file (`File`, shared by the descriptors `dup` makes) keeps a `ReadWindow`, and `read` and `pread` read through it. It goes when the last descriptor sharing the file is closed. `File::new` makes one in all three places a file is opened.
- **stdio** needed nothing.
  - `fread` already reads straight into the caller's memory when its buffer is empty and it is asked for at least a buffer's worth (`fread_unlocked`), as glibc does. That read is now 4 MiB a request.
  - A file `fopen` opens has a 64 KiB buffer, and each refill is now one request, where it was four.
- **`Files::read`'s window** (cp-big-2) and `read_at_with` share the request and the test for a service that does not know it (`read_into_at`, `not_known`).
- **Pipes and devices:** a pipe is not a file to libc and never reaches this. /dev's devices are files from a service on the common loop, so a big read of /dev/zero is a READ_INTO_AT too.
- **`cread`** (`libc/programs/cread.c`), built for cpbig64-test alone: it reads a file whole, by one `fread` or by `read()` of 1 MiB at a time, and says how many bytes and their FNV-1a hash.

## Measured

`cpbig64-test` inside TheTaaJ: a PC under KVM, one CPU, 512 MiB. `cread` was linked against cp-big-2's libc ("before") and this branch's ("after"), the image and the other programs this branch's in both. Alternated twice, then "after" once more:

| | Before | After |
|---|---|---|
| Requests, one `fread` of 16 MiB | about 1,025 (a READ of 16 KiB each) | 5 (four READ_INTO_ATs of 4 MiB, one at the end) |
| Requests, `read()` of 1 MiB at a time | about 1,024 | 17 (sixteen of 1 MiB, one at the end) |
| One `fread` of 16 MiB | **0.20 s**, 0.28 s | **0.06 s**, 0.06 s, 0.06 s |
| `read()` of 1 MiB at a time | **0.23 s**, 0.30 s | 0.43 s, **0.06 s**, 0.07 s |
| The bytes | the file's, both ways (hash compared on the host) | the file's, both ways |

- The request counts are worked out from the code and the constants, not counted.
- One "after" `read()` run took 0.43 s, slower than either "before" (see Bugs). The two after it took 0.06 s and 0.07 s. The `fread` in the same boot took 0.06 s.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the object lives | With libc's open file, shared by its descriptors, freed with it | One for the whole program: two threads reading two files would take turns at it, or need a lock around every big read; one made for each read: 4 MiB made and zeroed for every 4 MiB read |
| How big | The largest read asked for, at most READ_INTO_MAX | Always 4 MiB: a program reading 64 KiB at a time would keep 4 MiB for each file it has open |
| What is small | Up to a message, a READ, as before | A window for everything: a memory object for a 100-byte read |
| A read of more than 4 MiB | 4 MiB, a short read, as POSIX allows; the caller asks again | Several requests in one `read`: `read` may return less, and every caller of it loops |
| stdio | As it was: a big `fread` already bypasses the buffer when it is empty | A bigger stream buffer: the refills are one request each now anyway |

## Bugs

1. **One "after" run of `read()` took 0.43 s, slower than any "before"; not explained.** Evidence: the first "after" run. The `fread` just before it in the same boot took 0.06 s. Its serial log, from the shell's line to `cread`'s answer, is line for line the same as a fast run's. The shell's `time` said the CPU worked 0.42 s of it, but under KVM time the host takes the virtual CPU away is counted as worked too, so that does not tell a slow guest from a busy host. Other sessions' builds were running on the host then. What was done: one more "after" run, which took 0.07 s. A per-call cost in the new path would show in every run, and the path is the same in all three. I report it, not explain it.
2. **tcc's clib counted 321 checks, where 336 less the 11 complex-number checks tcc skips is 325.** Evidence: tcc64's log. Whether the new checks ran there could not be told from the count: tcc's clib had no count written down from before. What was done: one tcc64 run with a line printed at the end of `big_reads` (not committed, the file put back with `git checkout`). It said "big_reads ran, 321 checks so far, 0 failures", in both clibs tcc builds. The new checks run and pass under tcc; the other 4 are a difference between the builds elsewhere, from before this branch.
3. **My first build of the measurement scraped the wrong compile line from `make -n`.** It gave the bootloader's `clang` line, not `cread`'s, since make prints every prerequisite's commands. Fix: the flags printed by make itself (`TAAJ_CFLAGS`, `TAAJ_LDFLAGS`). It was a scratch script, not in the tree.

## How I checked it

- **clib** (`libc/programs/clib.c`, `big_reads`), on a file of 300,123 bytes on the disk:
  - a `read` of more than the file: all of it in one call, byte for byte, and then nothing;
  - a big `read` after `lseek`, from inside a block; one across the end: what is left;
  - `pread` of 50 KB: the bytes from there, the offset not moved; a small `read` and `pread` as before;
  - `fread` of 10 bytes, then of more than the rest: every byte in order, and the end said;
  - a short file read with a big count;
  - a big `read` of a pipe, of /dev/zero (zeros) and of /dev/urandom.
- No host tests: libc and the taaj crate's client are built for TheTaaJ only. The service side, READ_INTO_AT on an open file's channel, has cp-big-2's host tests.
- The measurement above: cpbig64-test, five runs, both ways checked against the file's hash.
- Boot tests, one at a time under the lock: tcc64 and aarch64-tcc (clib built by tcc on TheTaaJ, its checks run), boot64 (clib), cpbig64 and pipe64.

## Not done

- **A program that `read`s a big file in small pieces** (4 KB `read()`s, no stdio) still makes a request of each. Only a call for more than a message goes through the window.
- **The window is not given back while the file is open.** A file read once with a 4 MiB `read`, then kept open, keeps 4 MiB.
- **`readv`** of many small buffers is a `read` each (libc's own loop), not one window.

## What I learned

- Look before building: stdio already did what was asked of it, and the change it needed was under it, in `read`.

## Testing note

- clib: "library: 336 checks, all passed" in boot64 (321 before, 15 new); "321 checks" from the clib tcc builds on TheTaaJ in tcc64, "327" in aarch64-tcc.
- cpbig64: "C, one fread of 16 MiB: took 0.06 s; read() of 1 MiB at a time: took 0.06 s; the file's bytes both ways", "passed".
- tcc64, aarch64-tcc, boot64, pipe64: each "passed".
