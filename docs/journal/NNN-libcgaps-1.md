# libcgaps-1 (K262): the libc calls LLDB's trial compile found missing

*Journal entry #NNN · TheJat-WSL, 2026-12-19. On `mak-1222`. libc only; no kernel change.*

## Why

k262-1's trial compile of LLDB 23.1.5 against TheTaaJ's headers (journal NNN-k262-1) found libc without `getpeername`, `setpwent`/`getpwent`/`endpwent`, `timegm`, `mkfifo`, `posix_openpt`/`grantpt`/`unlockpt`, and struct tm without `tm_gmtoff`/`tm_zone`. This entry adds the calls; the struct tm fields are left for a later lane (below).

## Design

Each call is built on what the library already does, not made up beside it:

- **`getpeername`** (`libc/src/sockets.rs`): `getsockname`'s twin. A connected stream answers `TcpStream::peer()` (what `accept` already reports), and a datagram socket answers the address `connect` stored in `Is::Datagram { peer }`. A fresh or listening socket, or a datagram socket that was never connected, gets ENOTCONN, as on Unix. A non-socket gets ENOTSOCK and a closed descriptor EBADF (`socket_of`).
- **`setpwent`/`getpwent`/`endpwent`** (`libc/c/users.c`): pwd.h says TheTaaJ's libc has no users, so `getpwnam` and `getpwuid` find nobody. To match, `getpwent` returns NULL at once with errno untouched ("the end", not an error), and the other two have nothing to do. If libc's lookups ever read the users database (`users/`, K108), all of them change together.
- **`timegm`** (`libc/c/time.c`): this is mktime without the zone, so it shares mktime's `local_seconds`: months out of range are carried into years and the rest counted as seconds. `gmtime_r` then puts the fields right, and that sets tm_isdst to 0. tm_isdst on input is ignored.
- **`mkfifo`** (`libc/c/unix.c`): TheTaaJ's file systems keep no FIFOs (no S_IFIFO anywhere in fileserver/taajfs; pipes are `pipe()`'s, unnamed). So it always returns -1:
  - EEXIST if the name is taken (POSIX's answer, which callers check first);
  - ENOTDIR, ENAMETOOLONG and the like from `access` if the path can't exist;
  - ENOENT for "";
  - otherwise ENOSYS, libc's "TheTaaJ does not do that" (as `fork`).
  It uses `access`, not `lstat`, so the host test can use it too: glibc's struct stat is larger than ours. One consequence: a dangling symbolic link reads as free (ENOSYS, not EEXIST).
- **`posix_openpt`/`grantpt`/`unlockpt`** (`libc/c/unix.c`): TheTaaJ has no pseudo-terminals. The terminal is the one `/dev/tty`, `ptsname` already says ENOTTY, and no service hands out pairs. The terminal code is MaK-WSL's, and no pty service was invented here. `posix_openpt` fails with EINVAL for flags other than O_RDWR, O_NOCTTY or O_CLOEXEC, and otherwise with ENOSYS. No descriptor can be a master, so `grantpt` and `unlockpt` say POSIX's EINVAL ("not a master pseudo-terminal"), or EBADF when `fcntl(F_GETFD)` finds no descriptor.

The headers declare each call with the behaviour above: `sys/socket.h`, `pwd.h`, `time.h`, `sys/stat.h`, `stdlib.h`.

## What changed

- `libc/src/sockets.rs`: `getpeername`.
- `libc/c/users.c`, `libc/c/time.c`, `libc/c/unix.c`: the other calls; the headers above.
- `libc/c/time_test.c`: `timegm_against_host`. It runs 200000 random struct tms through our `timegm` and glibc's: years 1700-2300, every field out of range both ways, tm_isdst -1/0/1, under a TZ with daylight time. Both the result and every field must match.
- `libc/c/unix_test.c`: posix_openpt (ENOSYS; EINVAL for O_APPEND), grantpt and unlockpt (EINVAL on fd 0, EBADF on 4000 and -1), and mkfifo:
  - EEXIST for /tmp;
  - ENOSYS for a free name, with nothing made;
  - ENOTDIR under /etc/passwd;
  - ENOENT for "".

  unix.c's `access` call is renamed `unix_test_access` for the host build (Makefile), a wrapper that copies glibc's errno into unix.c's. time_test does the same for the pthread lock.
- `Makefile`: UNIX_NAMES gains the four names, and the access renaming.
- `libc/programs/clib.c`: `for_lldb()`. It checks:
  - timegm of 2026-12-19 12:00 (1797681600, Saturday, day 352) and of an out-of-range date;
  - getpwent;
  - mkfifo and the pty calls on TheTaaJ itself;
  - getpeername: ENOTSOCK on a file, ENOTCONN on fresh and listening sockets, both ends of a 127.0.0.1 connection, and a connected datagram socket.

## Bugs

None found in existing code. Found while writing the tests:
- The host test can't call `lstat` from unix.c. glibc's kernel struct stat is 144 bytes and ours is 120, so the host's lstat would write past ours. `mkfifo` uses `access` instead (above).
- The line-693 `stat` call already in unix.c has the same host-only hazard if a host test ever reaches it. It wasn't changed.

- **Found by an independent review, fixed:**
  - **timegm, and mktime before it, with a year tm_year cannot hold** (`tm_year = INT_MAX`): `gmtime_r` narrowed the calendar year to an int, and `year - 1900` overflowed. That is undefined behaviour, and the call returned a positive time with a garbage tm_year. glibc gives -1 and EOVERFLOW.
    - Now `gmtime_r` returns NULL with EOVERFLOW past about 2^31 years either side of 1970, and `timegm`, `mktime` and `localtime_r` pass that on: -1, or NULL, with the fields left.
    - The fuzz test covered only the years 1700-2300; the host test now has four such years and one far year still held. This was in mktime since J103.
  - **mkfifo in a directory that isn't there** gave ENOSYS. POSIX says ENOENT: the parent is now checked first, and its error kept (ENOENT, ENOTDIR).
  - **Lesser, not changed:**
    - getpeername checks a NULL address before the descriptor (Linux: EBADF first);
    - `mkfifo(NULL)` gives ENOENT (Linux: EFAULT);
    - posix_openpt gives ENOSYS where glibc without /dev/ptmx gives ENOENT;
    - getpwent finds no users, as getpwnam doesn't: both change together with K108.

## Mutations

Each mutation was applied, the test run and seen to fail, then the code restored:
- timegm without its `gmtime_r` (fields left unnormalised): time-test, 200000 differ.
- timegm reading tm_isdst (an hour off when > 0): 66546 differ.
- timegm made mktime (the zone used): 200000 differ.
- One mutation was not caught: a mutation that only changed the returned value when tm_isdst > 0 *after* gmtime_r had already zeroed it. That code path can't happen, so it was replaced by the second mutation above.
- grantpt/unlockpt always EINVAL: unix-test fails "of no descriptor: EBADF".
- mkfifo never EEXIST: fails "of a name taken: EEXIST".
- posix_openpt with no flag check: fails "a flag POSIX has not: EINVAL".
- After the review:
  - gmtime_r without the range check: time-test stops on UBSan's "signed integer overflow: -2147481749 - 1900";
  - mkfifo without the parent check: unix-test fails "mkfifo in a directory not there: ENOENT, not ENOSYS".

## Not done

- **`tm_gmtoff`/`tm_zone`**. Adding them changes struct tm's size, so every C program and C++'s library has to be rebuilt in the same step, and time.c should fill them in `localtime_r`/`mktime` (zone_lookup already knows both). For a later lane. LLDB can use `#ifdef`-free code meanwhile; k262-1 lists a patch for it.
- **Boot tests not yet run**: clib's `for_lldb` (x86_64 test64's clib line, AArch64's) has been compiled only: `clang -fsyntax-only -Werror` for both CPUs against libc's headers, and `cargo build --release` of libc. iso64 and cprogs64 built (x86_64); the boot itself waited behind other lanes' boots on the test lock past the time budget and was stopped before it started.

## Testing note

- Host: the time-test and unix-test steps of `make libc-test`, run by hand with the Makefile's own flags. Output: "time: 2840843 checks of 15 time zones and 28 zone files, all the same as the host's" and "unix: 350 checks, all the same as the host's or as POSIX says".
- Target: libc's Rust built (`cargo build --release`). clib.c, unix.c, users.c and time.c compile with -Werror for x86_64 and aarch64.
- Not run: any boot (boot64-test / aarch64 clib). To check it: `make boot64-test`, then the line "library: N checks, all passed" with N grown by 17.
