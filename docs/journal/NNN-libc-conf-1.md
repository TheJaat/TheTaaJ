# libc-conf-1: libc-test's failures sorted by cause, the headers and the functions they declare, and behaviour bugs it found (J89)

*Journal entry · MaK-WSL, 2027-01-01. On main (fab70a843, TheKernel dfa23ac3), on webkit-libc-2 + random-failsafe-1 + box-allowlist-1 (merged in, TheKernel at webkit-libc-2's 1614fa6d); merge after them. Branch `libc-conf-1`, not pushed, not merged.*

## Why

The OS audit (os-audit-1) measured libc-test at 274 of 423 passing on x86_64 and 269 on AArch64 (the `pass` lines of `tools/conformance-ARCH.txt`). (Those were the baseline files, older than main: main itself, booted for this entry, passes 324 of 419 on x86_64 and 319 on AArch64 counting the api tests that compile, the rate conformance.py prints.) Most of the rest never ran: they did not compile, because a header or a declaration POSIX names was missing. J89 keeps the rate watched; this entry raises it. Rule for every change: declare only what is implemented. A function that gives a wrong answer is worse than one that says ENOSYS.

## What changed

### The failures sorted by cause (x86_64; AArch64 is the same test for test but as noted)

"Before" is the base this branch merges onto: main with webkit-libc-2, random-failsafe-1 and box-allowlist-1. Its tests were built and booted from main (fab70a843) with main's headers and library; of the three branches only webkit-libc-2 changes what compiles, and only functional/socket (which then fails for want of a right: moved to "by design" below). "After" is this branch's last conformance64-test, the one that wrote the baseline. Each test is counted once, by the first thing that stops it; 4 tests need a dynamic linker and are left out of the 419.

| Cause | Before | After | What |
|---|---|---|---|
| Harness or compiler, not the library | 4 | 4 | api/complex, api/main, api/stddef (-ffreestanding and clang's C23 warnings under -pedantic-errors), musl/pleval (the test's own `X <= Y >= Z`) |
| Missing header | 18 | 11 | Added: aio.h, cpio.h, crypt.h, monetary.h, nl_types.h, tar.h, utmpx.h. Left: sys/ipc.h, sys/msg.h, sys/sem.h, sys/shm.h (SysV IPC: 7 tests), mntent.h, resolv.h (2), sys/syscall.h |
| Missing declaration (the header there) | 36 | 18 | See "Left" below |
| Missing function at link | 2 | 2 | regression/daemon-failure (daemon needs fork), regression/flockfile-list (replaces malloc's family in a static link: aligned_alloc clashes) |
| By design (no message queues) | 1 | 1 | api/mqueue: mqueue.h says no _POSIX_MESSAGE_PASSING, so the test is empty |
| Built, runs, fails: wrong behaviour | 22 | 19 | Fixed: printf-fmt-n, inet_pton, ungetc. Left: see Not done |
| Built, runs, fails: by design | 12 | 13 | fork, setrlimit, memory limits, rights; sem_close-unmap newly built (its name has no leading '/', which TheTaaJ's sem_open refuses, and the test then uses SEM_FAILED) |
| **Passing** (pass, or api compiled) | **324 (77.3%)** | **351 (83.8%)** | AArch64: 319 (76.1%) to 346 (82.6%); it differs from x86_64 only in math tests (hypot, ldexp, scalb*: fail there; exp10l, fmal, pow10l, powl: pass), as before |

webkit-libc-2's own share of the gain (credited to it, not here): functional/socket builds (htonl and netinet/in.h); api/inttypes gets past imaxdiv_t (it now stops at wcstoimax).

### Headers and what they declare (commit 438b2b67e)

- New headers: aio.h (synchronous aio: a request is done when the call returns, which POSIX allows), cpio.h, tar.h, crypt.h, monetary.h (strfmon, strfmon_l), nl_types.h (catopen, catgets, catclose over musl's gencat format), utmpx.h (no accounting database: the get functions give NULL and pututxline NULL with ENOSYS - POSIX lets an implementation report errors it does not list), bits/locale_t.h, bits/pthread_types.h, bits/wait_status.h (the W* macros, for stdlib.h too).
- New C files: posix.c (memccpy, stpncpy, strlcpy, strlcat, wcpcpy, wcpncpy, ffs*, a64l, l64a, getsubopt, dprintf, vdprintf, asctime_r, ctime_r, clock_settime, clock_getcpuclockid, wcsftime, readdir_r, the rwlock and barrier attributes), locale_l.c (the *_l functions: exact, because TheTaaJ's two locales differ only in LC_CTYPE), catalog.c, monetary.c, utmpx.c, aio.c, getdate.c; musl's crypt family (crypt, crypt_r, DES, MD5, SHA-256, SHA-512, bcrypt) and encrypt/setkey, their internals hidden.
- Changed: stdio.c (fmemopen, fgetpos, fsetpos, ctermid; fpos_t), format.c and wide.c (%n for every length), temp.c (mktemp, tmpnam, tempnam), unix.c (mknod, mknodat, mkfifoat), users.c (setgrent, getgrent, endgrent), locale.c (newlocale, duplocale, freelocale, nl_langinfo_l), threads.rs (pthread_rwlock_timedrdlock and timedwrlock), status.rs (telldir, seekdir), and the constants and types the api tests ask for in limits.h, stdint.h, sys/types.h, time.h, signal.h, sys/resource.h, sys/stat.h, langinfo.h, math.h, stdio.h, stdlib.h, string.h, strings.h, ctype.h, wchar.h, pthread.h, grp.h, dirent.h, unistd.h.
- Every function added that a program might define itself is weak (a static link takes the program's).
- encrypt, setkey and getdate are declared only with _XOPEN_SOURCE or _GNU_SOURCE: names many programs use for their own functions.
- The Rust libc crate's generator (tools/rust-libc-taaj.py) was run on the before and after headers against libc 0.2.191 with ports/rust/libc-taaj.patch: both succeed, with no duplicate constants; the new ones it picks up are ALT_DIGITS, ERA*, BC_*, COLL_WEIGHTS_MAX, EXPR_NEST_MAX, LINE_MAX, L_tmpnam, NGROUPS_MAX, NZERO, RLIM_SAVED_*, SI_ASYNCIO and TMP_MAX.

### ENOSYS and EPERM where POSIX allows them

- utmpx.h's functions: ENOSYS (no database).
- clock_settime: EPERM for CLOCK_REALTIME (a program may not set the clock), EINVAL for other clocks.
- clock_getcpuclockid for another process: EPERM, not ESRCH - TheTaaJ's kill sees only children, so ESRCH could be untrue.
- mkfifoat and mknod with S_IFIFO: ENOSYS once the name is free, as mkfifo already did (TheTaaJ has no FIFOs). POSIX does not list ENOSYS for these; declared anyway, as mkfifo was, because programs call mkfifo and expect an error, not a build failure. An exception to the rule, said here.
- The rwlock and barrier attributes: PTHREAD_PROCESS_SHARED gives EINVAL (the locks use private futexes).

### Behaviour bugs found by the tests that now run (commits 5f31d574a, 0ae93f22c, 5d95de0b5)

See Bugs.

## Bugs

1. **printf's %n stored nothing** (regression/printf-fmt-n). Evidence: the test's count stayed at its old value. Cause: format.c had no `case 'n'`. Fix: %n for hh, h, l, ll, L, z, j, t (format.c), and %jn, %tn, %Ln (wide.c). Proof: format_test.c checks every length against the host's printf; printf-fmt-n passes.
2. **inet_aton and inet_addr refused POSIX's forms** (functional/inet_pton). Evidence: `inet_addr("1.2.03.4")` gave INADDR_NONE, want 1.2.3.4. Cause: both went through inet_pton's strict dotted-decimal parser. POSIX's inet_addr reads one to four parts, each decimal, octal or hex, the last filling the bytes left. Fix: a parser of its own (inet.c); text after the address, even white space, makes it none (as musl; glibc stops at white space). Proof: inet_test.c compares inet_aton and inet_addr with the host's on 21 new texts.
3. **inet_pton and inet_ntop did not set errno** (functional/inet_pton): EAFNOSUPPORT for an unknown family, ENOSPC for too little room. And inet_ntop refused any buffer under the longest address (16 or 46 bytes) even when the address fitted. Fix: it writes into its own buffer and copies if it fits. Proof: inet_test.c (ENOSPC and EAFNOSUPPORT; "1.2.3.4" into 8 bytes; "::" into 45).
4. **inet_aton wrapped on 32-bit CPUs** (found by review round 3, before any test): the parts were `unsigned long`, 32 bits on i686, ARMv7 and RV32, so "4294967296" wrapped to 0.0.0.0 and was accepted. Fix: 64-bit parts. Proof: reasoning; the host is 64-bit (libc-test cannot show it).
5. **ungetc after scanf failed** (functional/ungetc). Evidence: `fscanf(f, "%[x]", a)` then `ungetc('x', f)` gave EOF. Cause: scanf gives back the character it read too far with ungetc, using the stream's one slot, so the program's own ungetc had none. Fix: a second byte back moves the first into the part of the buffer already read, if there is any (stdio.c). Proof: stdio_test.c (two bytes back, read in order, ftell two back); ungetc passes.
6. **ungetwc could leave part of a character pushed back** when the rest did not fit. Cause: it pushed byte by byte and returned WEOF at the first failure. Fix: the bytes already pushed are read off again. Proof: review round 3's reading; wide.c is tested on the host with the host's ungetc, which cannot show it.
7. **fnmatch had no character classes** (functional/fnmatch): `fnmatch("*[[:alpha:]]/*[[:alnum:]]", "a/b", FNM_PATHNAME)` did not match. Fix: POSIX's twelve classes, read as glibc reads them (letters then ":]"; an unknown name is a class of nothing; "[:" not so followed is a '[' in the bracket). Proof: unix_test.c, 17 new patterns against the host's fnmatch.
8. **fmemopen's ftell after ungetc at 0 went below 0** (found by review round 1). Fix: drop_read_ahead and ftell stop at 0. Proof: stdio_test.c.
9. **getdate** (review round 1): an impossible day (Feb 31) was normalised by mktime instead of refused (now getdate_err 8); a template line longer than the buffer was read in pieces (now skipped whole); a %p template with no hour read the hour as 0 (now found by parsing twice).
10. **aio_suspend with nothing listed and no timeout never returned** (review round 2), though POSIX wants -1 EINTR after a signal. Fix: one pause. **lio_listio(LIO_NOWAIT)** returned -1 EIO when a request failed, which a caller reads as "nothing queued"; now 0, the failures left to aio_error (as musl).
11. **wide.c used intmax_t and ptrdiff_t without their headers** (older than this branch): it compiled only because another header brought them. Fix: it includes stddef.h and stdint.h.
12. **WCHAR_MAX/MIN for tcc**: stdint.h's new definitions used clang's `__WCHAR_MAX__`, which tcc lacks. Fix: defined only when the compiler gives them, and once with wchar.h.
13. **utimensat and futimens said 0 and set nothing** (functional/utime, then the coordinator's review of this entry). Older than this branch: on main. Evidence: futimens on tmpfile's file gave 0, and fstat then said 18 s (the change stamp), not the times set. Causes, in the file service (fileserver/src):
    - /tmp is the service's memory store (ram.rs), which kept no times, and the Store trait's default set_times, which it used, answered yes without a word (lib.rs: "as set_mode").
    - FAT used the same default; exFAT's and NTFS's own set_times did the same on a writable volume.
    - STAT says 0 for a time not kept, so a time set to exactly 0 (1970's first nanosecond) reads back as the stamp on every store, TaajFS too.

    Fix:
    - The memory store keeps each file's times: those UTIMES sets, and, with a clock (/tmp's fs is given the real-time clock, as the ext4 store is), the time of every change, modified and ctime - so /tmp's times are all real and order rightly; moved by rename, forgotten by remove. Without a clock (the kernel's self-test, unit tests) a change forgets the modified time set, so the stamp says it and no time goes back. (Review round 4 found that a first version, with no clock, made a file's time go back to the stamp, 1970, at its next write - under every file still holding a set time: make in /tmp would have misordered them.)
    - The default set_times, exFAT's and NTFS's say NotSupported (ENOTSUP) when a time is given (nothing given: yes). Writing exFAT's and NTFS's own stamps is not done: ENOTSUP until it is.
    - The UTIMES request refuses a time of 0 for every store (after looking the name up: a missing file is ENOENT first).
    - libc's utimensat and futimens set the times before the touch (UTIME_NOW), so a refusal changes nothing.

    Proof: ram.rs's `times_set_are_kept_until_the_file_changes`; exfat.rs's and ntfs.rs's tests now expect NotSupported; clib's `file_times` (in the ports part, libcports64-test and its AArch64 twin): futimens and utimensat on the disk and in /tmp, read back by fstat and stat, one time left by UTIME_OMIT, 0 refused with ENOTSUP and nothing changed. Only tar.c calls utimensat among TheTaaJ's own C programs, and it ignores the answer; killcheck (Rust) sets times through Files::set_times, on the disk, nonzero - unchanged. fat.rs has a new test too (times given: NotSupported). clib's file_times also checks that a write after the times set is later than them.

## Not done

Left, by cause (x86_64 after; the reason each stays):

- **Missing declarations (18):**
  - api/limits: NL_ARGMAX - printf has no numbered arguments (`%1$d`); declaring the limit would claim them.
  - api/pthread, api/time, regression/pthread_condattr_setclock: CLOCK_THREAD_CPUTIME_ID and pthread_getcpuclockid - the kernel keeps no CPU time per thread.
  - functional/pthread_mutex_pi, functional/pthread_robust: pthread_mutexattr_setprotocol - priority inheritance needs a PI futex in the kernel.
  - functional/strptime: tm_gmtoff - a new field in struct tm changes its size for every compiled program (ABI).
  - functional/vfork: vfork needs fork.
  - api/unistd: _POSIX_VERSION and some hundred option macros - each is a claim about the whole system; not made piecemeal.
  - api/signal: SIG_HOLD and the ucontext family.
  - api/stdio: gets (removed from C11; POSIX 2008 still lists it); api/wchar and functional/fwscanf: the wide scanf family and open_wmemstream - not written.
  - api/inttypes: wcstoimax, wcstoumax.
  - api/fcntl: F_GETOWN/F_SETOWN (no signal-driven I/O); api/netdb: IPPORT_RESERVED and the rest of netdb.h's old names; api/netinet_in: IPPROTO_ICMP and friends (no raw sockets).
  - api/sys_socket: struct msghdr's msg_iovlen and msg_controllen are size_t, as Linux has them; POSIX says int and socklen_t. Changing them is an ABI change for every program passing descriptors.
- **Missing headers (11):** SysV IPC (sys/ipc.h, msg.h, sem.h, shm.h: 7 tests) - POSIX shared memory and semaphores are there instead; mntent.h; resolv.h (no DNS resolver library); sys/syscall.h (TheTaaJ's calls are not Linux's).
- **Runtime, by design:** fork (regression/fflush-exit, pthread_exit-dtor, raise-race, pthread_atfork-errno-clobber), setrlimit refusing to lower limits (functional/sscanf_long, regression/rlimit-open-files; malloc-brk-fail, malloc-oom, pthread_create-oom and setenv-oom expect a lowered memory limit and get either success or a crash when memory really runs out), sigprocmask-internal (musl's own reserved signal numbers), functional/socket (a UDP port needs the `net` right the test program is not given), sem_close-unmap (a name with no leading '/', which sem_open refuses - POSIX leaves such names to the implementation - and the test uses SEM_FAILED unchecked).
- **Runtime, wrong behaviour still open:** fnmatch's backslash inside a bracket and a lone trailing backslash (TheTaaJ follows glibc; the test wants musl's reading), strftime (%c for years past 9999 and before 1000, and the 0 and + flags with a width: POSIX 2008's), stat (/dev/null's stat does not say S_ISCHR), utime (the test sets the times to 0, the first nanosecond of 1970, which STAT cannot tell from a time not kept: refused with ENOTSUP now - bug 13 - where it was a 0 that lied), popen and spawn (the child's exit status and posix_spawnp's PATH search), pthread_mutex (a PTHREAD_MUTEX_NORMAL relock returns an error where POSIX says it deadlocks - left: a hang is worse than an honest error), pthread_cancel-points and pthread_cancel-sem_wait (sem_timedwait is no cancellation point), regex back-references (regexec-backref, regex-backref-oob), functional/pthread_cancel (times out), the math tests (fma, fmaf, fmal: an underflow to zero loses its sign - fma(-0x1p-1000, 0x1p-100, 0) gives +0; powf, powl, exp10l, pow10l: wrong floating-point exception flags, e.g. INEXACT|OVERFLOW where none is due). Each is a J89 follow-up.
- Review notes kept as they are: newlocale(mask without LC_CTYPE, "", base) does not check that the environment's locale exists; catopen reports every failure as ENOENT (as musl); stdlib.h includes sys/types.h, so it brings key_t and the pthread types (as glibc's does by default).
- aarch64-test's fault boots fail on main (the kernel Image is over 16 MiB); stack-batch-2's TheKernel 380971ba fixes it. Not ported here.

## Tests

- `make libc-test`: passed after every commit (format 4164 checks, stdio 188, unix 444, inet 275697, stdlib, wide, scan, math, libm, time: all as the host's).
- Syntax checks of every changed C file for x86_64, and of inet.c for i686, ARMv7 and RV32; every header included alone in C and in C++.
- conformance64-test and aarch64-conformance-test passed (no test that passed in the old baseline fails), then ran again with CONFORMANCE_UPDATE=1 to write the baselines: x86_64 351 of 419, AArch64 346. The "before" numbers come from main's tests (built from main's headers and library) booted by kernel64/scripts/conformance-test.sh on the same kernel.
- libcports64-test (clib's ports part, with random-failsafe-1's and box-allowlist-1's checks merged in: 135 checks), basics64-test (62 checks) and tcc64-test passed.
- After bug 13's fix (the last build): fileserver's cargo tests (417), libc-test, libcports64-test and aarch64-libcports-test (149 checks each, file_times among them), mnt64-test and aarch64-mnt-test (FAT, exFAT, ext4, NTFS and TaajFS volumes mounted), and conformance64-test and aarch64-conformance-test again with CONFORMANCE_UPDATE=1: the baselines did not change (351 and 346; functional/utime still fails - its times of 0 are refused now, where they were a 0 that lied).
- Reviews: four independent rounds. Round 1 (16 findings) and round 2 (3 bugs, nits) led to bugs 8-12 and the aio fixes; round 3 (the inet, stdio and fnmatch commits) found bug 4 and bug 6; round 4 (bug 13's first version) found the times going back, the touch before a refused set, ENOTSUP before ENOENT. All fixed; the nits kept are listed under Not done.

## Testing note

This branch's build, on MaK-WSL, 2027-01-01: libc-test passed; conformance64-test and aarch64-conformance-test passed and wrote the baselines (x86_64 351 of 419, AArch64 346); libcports64-test and aarch64-libcports-test (149 checks each), mnt64-test and aarch64-mnt-test, basics64-test and tcc64-test passed; fileserver's cargo tests passed. The rest of the test map's parts were not run here (a shared machine, one boot at a time).

For the full test, before merge: conformance64-test and aarch64-conformance-test (their baselines are this branch's), libcports64-test and aarch64-libcports-test, mnt64-test and aarch64-mnt-test and the file service's other parts (the file service changed: /tmp's times, set_times on FAT, exFAT and NTFS), and the test map's @libc, @build-tools and @apps parts (libc/include and libc/c changed: basics, ground, ground2, eintr, handles, pipe, jobs, jobcheck, thread, tools, paths-check; tcc, make, libmake, ninja, cmake, cmake-cxx, nasm, clang, llvm, rustc, git; netsurf, sc, wordgrinder, docread, mesa, llvmpipe), boot64-test and aarch64-test (aarch64-test's fault boots fail on main until stack-batch-2). rustc64-test and the std tests rebuild Rust's libc crate from these headers: a failure naming a constant points at tools/rust-libc-taaj.py.
