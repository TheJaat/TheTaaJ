# libc-test on TheTaaJ: the C library's first pass rate

*Journal entry #197 · J89, the `libc` lane's item that measures Era 20 (TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "a conformance suite (libc-test, Open POSIX test suite) run on TheTaaJ, its pass rate kept in the journal and watched".*

## The number

| | Tests | Pass | Fail | Crash | Timeout | Does not build | Rate |
|---|---|---|---|---|---|---|---|
| **x86_64** | 419 | 54 | 17 | 0 | 4 | 344 | **12.9%** |
| **AArch64** | 419 | 55 | 16 | 0 | 4 | 344 | **13.1%** |

By part, x86_64 (AArch64 the same, but for the two tests below):

| Part | Tests | Pass | Fail | Timeout | Does not build | Rate |
|---|---|---|---|---|---|---|
| api (headers: compile only) | 79 | 17 | 0 | 0 | 62 | 21.5% |
| functional | 71 | 19 | 11 | 0 | 41 | 26.8% |
| regression | 69 | 17 | 6 | 4 | 42 | 24.6% |
| math | 199 | 1 | 0 | 0 | 198 | 0.5% |
| musl | 1 | 0 | 0 | 0 | 1 | 0% |

Four tests need a dynamic linker (`dlopen`, two TLS tests through `dlopen`, `tls_get_new-dtv`), which TheTaaJ doesn't have; they are left out of the rate.

The two CPUs differ in one test of their own: `regression/fpclassify-invalid-ld80` prints x87's 80-bit long double with `%La` (it fails on x86_64 for want of `%a`; on AArch64 there is no x87 to test).

**Of the programs that built, most pass:** 37 of 58 on x86_64. Most of the rate is lost before running: 344 of 423 tests don't compile against our headers.

## What fails, and what it says

**One missing header blocks half the suite.** `<fenv.h>` (rounding modes and floating-point exceptions) is included by libc-test's math helper, so all 199 math tests, and the helper itself, fail on it. Then, by how many tests each missing header stops:

`semaphore.h` 10, `regex.h` 9, `search.h` 5, `wctype.h` 3, `iconv.h` 3, `complex.h` 3, `wordexp.h` 2, `sys/shm.h`, `sys/sem.h`, `sys/msg.h` and `resolv.h` 2 each. Then one each: `utmpx.h`, `termios.h`, `tar.h`, `syslog.h`, `sys/uio.h`, `sys/times.h`, `sys/syscall.h`, `sys/ipc.h`, `nl_types.h`, `netinet/tcp.h`, `netdb.h`, `net/if.h`, `monetary.h`, `mntent.h`, `grp.h`, `ftw.h`, `crypt.h`, `cpio.h`, `aio.h`.

**Names our headers don't declare.** These are each test's first complaint only, so there are more behind them:
- types: `FILE` (where wchar.h needs it), `fpos_t`, `clock_t`, `sigset_t`, `suseconds_t`, `id_t`, `locale_t`, `imaxdiv_t`, `pthread_barrier_t`;
- constants: `AF_INET6`, `INET6_ADDRSTRLEN`, `SIGRTMIN`, `SIG_HOLD`, `SIG_ATOMIC_MIN`, `F_GETOWN`, `SO_RCVTIMEO`, `MCL_CURRENT`, `BC_BASE_MAX`, `_POSIX_VERSION`, `S_TYPEISMQ`, and `WEXITSTATUS`/`WIFCONTINUED` where stdlib.h must have them;
- functions: `strtok`, `memmem`, `tmpfile`, `mkstemp` (declared nowhere; and `mkstemp`, `mkdtemp` not in libc.a at all), `getppid`, `strptime`, `tzset`, `srandom`, `lrand48`, `clearenv`, `alphasort`, `strverscmp`, `fmemopen`, `open_memstream`, `vfork`, `endpwent`, `sched_rr_get_interval`, `signgam`, `pthread_atfork`, `pthread_barrier_wait`, `pthread_cleanup_push`, `pthread_condattr_setclock`, and the wide functions (`mbsrtowcs`, `fgetwc`, `swprintf`, `wcstol`, `wcsncpy`, `wcsstr`).

**What runs and fails** (x86_64, each with the test's own message):

| Test | What it said |
|---|---|
| `functional/strtol` | `strtol("123", &end, 37)`: base 37 must fail and leave `end` at the start; it left `end` pointing nowhere (`-4270776`) |
| `functional/snprintf`, `strtod`, `strtod_simple`, `strtold` | `%a` (hex floats) is not in `printf`: the output is the literal `%a` |
| `regression/printf-fmt-n` | `%n` stores the wrong count (1 for 257), and the line is 7 bytes too long |
| `functional/fnmatch` | `[` and `]` inside brackets: `fnmatch("[[?*\]", "\")` and `fnmatch("[]?*\]", "]")` say no match |
| `functional/sscanf` | Hex floats and a bare exponent: `"10e"` must not match `%lf`, and does |
| `functional/strftime` | `%c` for years outside 1000 to 9999: `0` for `0000`, `10009` for `+10009` |
| `regression/statvfs` | `statvfs("/")` fails, and the structure it leaves says more free blocks than total: a field left unset |
| `functional/popen`, `functional/spawn` | `popen` says ENOSYS; `posix_spawnp("echo")` finds no `echo` program (it is the shell's own command) |
| `regression/execle-env` | `execle` finds no file to run |
| `regression/pthread_exit-dtor` | Needs `fork` |
| `functional/sscanf_long`, `regression/rlimit-open-files` | `setrlimit` refuses: the limits are fixed |
| Four memory tests: `malloc-brk-fail`, `malloc-oom`, `pthread_create-oom`, `setenv-oom` | They wait for memory to run out, and it doesn't in 20 s: killed |

## A system bug it found: one program's memory took the disk driver down

On AArch64, while `regression/malloc-oom` used up memory, the disk driver `blk` stopped answering:
- init's watchdog stopped and restarted it, again and again (`blk has not answered for 2 s`);
- from then on every program failed to start with `EIO`. The first runs lost 20 tests to it.

One program's appetite should not reach a driver. It belongs to the `memory` lane: K141 counts each process's memory; what limits it, and how a driver is kept from starving, is that lane's to say. The tests that use up memory on purpose now run last, so they hide nothing. Their results still count: on AArch64 the last three sometimes say "could not start" (`nostart`), sometimes `timeout`, as the driver comes and goes.

## How

- **`ports/libc-test`:** libc-test, copied unchanged from commit 63e36e93 (2026-11-01), MIT. git.musl-libc.org answered 502 that day, so it came from repo.or.cz, the mirror the musl wiki lists. `UPSTREAM` says so.
- **`tools/conformance.py build ARCH OUT`:**
  - It builds each test's static variant as libc-test's Makefile does: `options.h` from what our `unistd.h` says, then the common library.
  - It uses TheTaaJ's compiler flags with libc-test's own warnings, and links with `libc.a`.
  - A test that doesn't build is a result, its first complaint kept.
  - It compiles from the repository root by relative path. The tests print `__FILE__`, and the logs shouldn't carry a machine's home directory.
- **Two flags were added to the header tests, and are said in the script:** `-Wno-strict-prototypes` (each test is `static void f()`, an error to clang 15 on under `-Werror`), and `-Wno-switch-bool` (`switch (S_ISBLK(0))` asks for a constant that is a comparison in every C library). Without them, 49 and 3 header tests failed on libc-test's own style, not on our headers.
- **`tools/ctrun.c`:** the runner on TheTaaJ. libc-test's own forks, and TheTaaJ starts programs with `posix_spawn`. It reads the list, and for each test it starts it, polls `waitpid(WNOHANG)`, kills it with `SIGKILL` after 20 s, and prints `ct: NAME pass|fail CODE|crash SIGNAL|timeout|nostart ERRNO`.
- **`tools/conformance.py report`:**
  - It reads the log and writes `build/conformance/ARCH/results.txt`, one line a test.
  - It prints the table above, and compares with the kept baseline, `tools/conformance-ARCH.txt`.
  - **A test that passed there and doesn't now fails the run.** The rate can only go up quietly. `CONFORMANCE_UPDATE=1` records a new baseline.
- **`conformance64-test` and `aarch64-conformance-test`:** in `make test64`; about 1.5 and 1 minute.

## Found on the way

- **ctrun ran 44 of 58 tests once, then said it was done.** It read its list a line at a time while starting tests, and something one of them did, while sharing its descriptors, ended the list early. It reads the whole list first now, and the report checks that ctrun ran as many as were listed. Why the stream ended is not found yet; it may be a bug in how a child shares its parent's open files.
- **Two flags, said above:** what libc-test's style costs with today's clang.

## Not done

**The Open POSIX test suite.** The item names it too. It is thousands of tests, mostly of threads, signals, timers and message queues, which need many of the headers above. It belongs after the headers are there, in its own branch; its numbers would mostly repeat what this table already says is missing.

## What it is for

For the rest of Era 20, every libc item now has a number to move:
- `<fenv.h>` alone would let 199 math tests build;
- J11 (wide characters), J86 (`regex`, `iconv` and the missing headers), J32 (`scanf` from streams) and J33 (`%a`, long double) are each a line of the tables above.

## Checked

- `make conformance64-test` twice and `make aarch64-conformance-test`, the same numbers each time.
- The full `make test64` is for the night.

## Testing note

| Do | You should see |
|---|---|
| `make conformance64-test` | The table: 419 tests, 12.9%, and `conformance64-test passed` |
| `make aarch64-conformance-test` | The same for AArch64: 13.1% |
| `CONFORMANCE_UPDATE=1 make conformance64-test` | The baseline rewritten (`tools/conformance-x86_64.txt`), after a libc change that makes more tests pass |
| `with programs ctrun /ct/list` on a disk with the tests (the test makes it: `build/conformance/x86_64.log.disk`) | One `ct:` line per test, then `ct: done 58` |

Automated: `make conformance64-test` and `make aarch64-conformance-test` (both part of `make test64`).
