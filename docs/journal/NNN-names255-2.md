# Names of 255 bytes for programs: the file protocol's version 2 (names255-2)

*Journal entry #NNN · names255-2, written on TheJat-WSL, 2026-12-10, the night the user asked for every item's next real step. J118's last step, in the `taajfs` and `files` lanes; stacked on trim-2.*

## Why

`names255-1` gave TaajFS names of 255 bytes, but its Not done said they did not reach programs. The file service checked every name against `COMPONENT_MAX` (64) and every path against `NAME_MAX` (200), and a request carried its path's length in one byte. libc's `NAME_MAX` and `pathconf(_PC_NAME_MAX)` said 64. A long name made on the host could be listed on TheTaaJ, but not opened, made or renamed.

## What it is

- **The file protocol's version 2** (`idl/files.idl`, `protocol files 2`; the hand-written `fileserver::protocol::VERSION`):
  - A request's path length is two bytes, little-endian: `[op] [length: u16] [path] [number: u64] [data]`. The IDL gained the type `text16` for it: in `tools/idl`, the wire helpers (`put_text16`, `get_text16`) and the C header (`taaj_put_text16`).
  - `COMPONENT_MAX` is 255. `PATH_ROOM` is `4 << 10`, the room a path needs in C, its zero byte included. `NAME_MAX`, the longest path, is `PATH_ROOM - 1`: 4095 bytes, as on Linux.
  - Version 2's requests are numbered from `LONG + 1` (65 to 98). A message whose first byte is 1 to 64 is a request of version 1: it is answered the new status **`OldProtocol`** (24) and nothing is done (`protocol::old_form`, checked before anything is read). `Request::decode` refuses one too, so no other path reads it.
  - `VERSION` (op 0, every protocol's, K153) is now answered, with 2.
  - `idl/abi.lock` keeps version 1's layouts and adds version 2's; `make idl-check` passes.
- **libc:** `NAME_MAX` is `taaj::files::COMPONENT_MAX` (255), `PATH_MAX` is `taaj::files::PATH_ROOM` (4096), and `pathconf`/`fpathconf` answer from them. `limits.h` says `NAME_MAX 255`. `OldProtocol` is `EIO`.
- **pkg:** its `COMPONENT_MAX`, the longest name a package may hold, is 255.
- **Every client rebuilt:** each one encodes and decodes through `fileserver::protocol::Request`, so the change is in one place. Requests built by hand:
  - `user/src/bin/init.rs:196` (MaK-WSL's file): `FILES_PING`, init's ping of the file service, from 10 bytes to 11, for the second length byte. The only change in a file of MaK's.
  - Tests in `fileserver/src/ram.rs`, made for the new layout.
  - `fscheck`'s buffers for one name are now `COMPONENT_MAX` long; they were `NAME_MAX`, which would have been 4 KiB each.
- **`clong`** (`libc/programs/clong.c`, built only by its test, so not on every disk): names of 64, 65, 200 and 255 bytes made, listed, renamed, read through the new name and removed; 256 refused with `ENAMETOOLONG`, for `open` and for `rename`; a path of 4095 bytes through 15 directories of 255, and one of 4096 refused; `NAME_MAX`, `PATH_MAX` and `pathconf` checked.
- **`longnames64-test`** (`kernel/kernel64/scripts/longnames-test.sh`): `with files clong`, then the shell's `rm K*`, `mv L* M...` (a new name of 200 bytes; see Not done), `cat P*` and `ls`. On the host, tfstool finds P's 255-byte name holding what clong wrote, M there, K and L gone, and `fsck` clean.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Telling an old client's request from a new one | New request numbers (65 on) | The same numbers: a one-byte length read as two would be another path, silently |
| What an old request gets | `OldProtocol`, nothing done | `BadRequest`: says nothing about why; a guess at the old layout: two layouts to keep |
| The path limit | 4095 bytes: C's `PATH_MAX` (4096) less the zero byte, a named constant | 4096 bytes on the wire: libc's `PATH_MAX` would have to be 4097 |
| The longest name | 255, TaajFS's own | More: no file system a program meets allows it |
| The length field | Two bytes | Four: a message is 16 KiB, so two always do |
| `clong` | Built by its test alone | In `C_PROGRAMS`: on every test disk, which are full enough |

## Bugs

1. **clong was given no files.** Evidence: the first boot said "FAILED: a long name made (errno 13)" for every check. Cause: a program run from a bare file gets no channels, and libc answers `EACCES`; the other C programs in the boot tests are typed `with files ...`. Fix: the test types `with files clong`. Proof: "clong: 67 checks, all passed".
2. **My tests' arithmetic:** an over-long path in the host test was 4095 bytes, not 4096: 15 directories take 3839 bytes, not 3840.
3. **Old tests of the old limits:** five of `fileserver`'s tests said 64 or 65 bytes was too long for TaajFS, or counted a 10-byte header. They now say 255 and 256, and 11.
4. **pipes.c checked that `NAME_MAX` is 64.** Evidence: pipe64-test, "pipes: failed: NAME_MAX is 64". Its long names of 40 to 64 bytes are still right; its refusal was already of `NAME_MAX + 1`. Fix: it checks 255 (TheKernel, `kernel64/scripts/pipes.c`). Proof: pipe64-test, "119 checks ... passed".

## How I checked it

- `fileserver`: 95 tests passed, 2 new:
  - `names_of_255_bytes_and_paths_of_4095_in_memory_and_on_a_disk`: 64, 65, 200 and 255 bytes, then 256; the path limit, refused by the client's `encode` and by the service; on the memory store and on TaajFS, read again after a remount.
  - `a_request_of_version_1_is_refused_and_does_nothing`: every op from 1 to 64, and a stream's, answered `OldProtocol`; nothing written; `VERSION` answered 2.
- `idl_tests::every_request_is_laid_out_as_idl_files_says` holds the hand-written encoder to the generated one for every request, with the new numbers and lengths.
- `protocols` 41, `pkg` 22, `tools/idl` 5: all passed. `make idl-check`: passed.
- Boot tests, one at a time under the lock. `touched-parts` names only `boot64-test`, `aarch64-test` and `longnames64-test`, though a protocol every program speaks changed. So I ran 31 parts in all, chosen as the ones that use files, libc, packages and the shell, without the toolchain builds (LLVM, tcc, C++):
  - **Passed (28):** boot64, aarch64, install64, ab64, crash64, stall64, aarch64-stall, swap64, keyring64, mnt64, aarch64-mnt, http64, stick64, gpt64, pipe64 (after the fix in Bugs), edit64, fsbench64, attrs64, query64, live64, tools64, watch64, packages64, conformance64, basics64, handles64, trimdisk64, longnames64.
  - **kill64 fails, and failed the same before this branch.** On all four PCs the third set of files ran out of room: "c8: the file system is full - given up after 20 tries". The test disk (`TEST_DISK_BLOCKS`, 3072) starts with 176 blocks free on this branch and 177 on trim-2, and kill64 run on a build of trim-2 fails the same way. It needs a bigger disk; see Not done.
  - **std64 and aarch64-std not run:** they build the C++ library, which needs the host's LLVM (`make host-llvm`, an hour or two and many GB). The user asked for space to be spared, so I did not build it.

## Not done

- **A 255-byte name typed whole at the shell.** The line discipline holds a line of 256 bytes (`input::discipline::LINE_MAX`), so `mv` with two names of 255 bytes cannot be typed. The test reaches them through wildcards. A longer line is MaK's (the terminal and line editor).
- **J118's note:** its row is in `docs/items/era-14.md` on `spawn-1`, not in this branch. When that merges, J118 reads done:
  - names of 255 bytes (TaajFS version 17, entry NNN `names255-1`; programs, entry NNN `names255-2`);
  - a free map of two levels, about 10.6 TiB;
  - growing and shrinking (`tfstool grow`/`shrink`).
  - Still open: moving used blocks to shrink, and resizing on TheTaaJ itself.
- **kill64's disk** (the test disk's 3072 blocks) is too full for its three sets of files and the crash reports. That was already so before this branch. A bigger `TEST_DISK_BLOCKS`, or a disk of its own, is a change to every test's disk, so it is not made here.
- **std64 and aarch64-std,** not run for want of the host's LLVM build.
- **Old programs on old disks.** One built before this protocol gets `EIO` (`OldProtocol`) from every request. No compatibility path is kept: every program is built from this tree.

## With df-1 (branch `files-v2-df`)

df-1's SPACE was the file protocol's version 1 request 35. `files-v2-df` is names255-2 with origin/df-1 merged in, in both repositories:
- SPACE is `LONG + 35` (99), its path a `text16`, as every request of version 2.
- `abi.lock` keeps df-1's version-1 line and gains version 2's; `make idl-check` passes.
- df-1's book section is 10.37, after 10.35 (names255-1) and 10.36 (trim-1).
- The test disks' change is the same on both sides, so it merged cleanly.
- `fileserver` passed 98 tests, df-1's SPACE tests among them; `mnt64-test` passed, with df saying both FAT volumes' sizes through SPACE at 99.

For the merge night: queue `files-v2-df` in place of names255-2 if df-1 comes first, or after both; either way SPACE ends at 99.

## What I learned

- A version number in a protocol helps only if each message shows which version it is. A request numbered by the version it belongs to is refused, never misread.
- A test that shows the shell doing something has to be typed as a person would: here, with `with files`, and within the line the terminal holds.

## Testing note

- `cd fileserver && cargo test`: "95 passed".
- `make longnames64-test`: "names255: clong's checks passed; the shell removed and renamed names of 255 bytes; the host read P back; fsck clean", then "longnames64-test passed".
