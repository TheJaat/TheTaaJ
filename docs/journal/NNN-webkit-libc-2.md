# webkit-libc-2: webkit-1's C library work on main's line - GLib's and libsoup's gaps, libintl, futexes, aligned and frozen memory, with TheKernel's two ABI bits

*Journal entry · TheJat-WSL, 2027-01-01 (K235). Branch webkit-libc-2, on webkit-libc-1. TheTaaJ: `libc/include/{fcntl,inttypes,libintl,netdb,pthread}.h`, `libc/include/{netinet/in,sys/mman,sys/poll,sys/socket,sys/time,taaj/futex}.h`, `libc/c/{intl,fcntl,format,format_test,inet,mmap,signal,stdio,stdlib,time}.c`, `libc/src/{futex,memory,sched,sockets,lib}.rs`, `libc/programs/{clib,cnet,jitcheck}.c`, `user/src/lib.rs`, `Makefile`. TheKernel (webkit-libc-2): `abi` (reserve, access::FROZEN), `kernel64/src/{process,protections}.rs`, `kernel64/scripts/{pages.c,pages-test.sh,jit-test.sh}`.*

## Why

MaK-WSL claimed libc-conf-1 (mailbox 673): raising libc-test's conformance, which changes the C library's headers. webkit-1 had changed 14 of them since webkit-libc-1. So that the two do not clash, mail 714 said webkit-1's C library commits would go to main on their own as this branch, and asked MaK to base libc-conf-1 on it.

The branch holds the C library parts and their tests only. WebKit's ports (`ports/`), their build scripts and the WebKit design stay on webkit-1. The random-bytes fail-safe (arc4random, getrandom) goes to main alone as random-failsafe-1. tls12-1's `taaj/tls.h` is its own branch.

## What changed

Each commit is webkit-1's, picked in webkit-1's order. webkit-1's journal lines for them were left out: this entry says it instead.

1. **fcntl.h's note on record locks** (f91522b36 on webkit-1). Since locks-1 the locks are the process's, as POSIX says, and no longer the open file's. webkit-libc-1 did not have this note yet.
2. **sys/time.h's BSD timeval macros** (73ae9cf4b): timerisset, timerclear, timercmp, timeradd, timersub, as glibc and musl define them. Fontconfig uses timercmp.
3. **libintl.h and sys/poll.h** (50ec0506c). `libc/c/intl.c`: there are no message catalogs, so every message is its own translation, as GNU gettext gives a message that no catalog holds. textdomain and bindtextdomain keep copies of what they are given (at most 64 domains). bind_textdomain_codeset accepts only UTF-8. sys/poll.h includes poll.h. GLib's configure needs both.
4. **What GLib's build and tests need** (0055dce66):
   - netinet/in.h: the IPv6 multicast scope tests, IN6_IS_ADDR_V4COMPAT, IN_MULTICAST, the RFC 3493 names IPV6_JOIN_GROUP and IPV6_LEAVE_GROUP, IPV6_TCLASS, and the byte-order prototypes;
   - sys/socket.h: PF_UNIX and PF_LOCAL;
   - creat;
   - getservbyname, from a fixed table of the services getaddrinfo knows;
   - remove of a directory: it calls rmdir when unlink says EISDIR;
   - strftime's %z and %Z when tm_isdst is negative: they write nothing;
   - printf's `'` flag: accepted, since the only locale has no thousands separator.

   clib gained its ports part, with `make libcports64-test` and `make aarch64-libcports-test`.
5. **sched.rs's mlock comment** (de0d6f9c5). It now says what is paged since swap-default-1.
6. **inttypes.h's imaxabs and imaxdiv**, with imaxdiv_t (3e91293ef). libxkbcommon uses them.
7. **SO_ACCEPTCONN in getsockopt** (f220b32ce), Linux's 30. It is 1 once listen() was called on a TCP socket or a named AF_UNIX socket, else 0; setsockopt still refuses it. libsoup's server needs it. cnet checks a TCP listener.
8. **taaj/futex.h and taaj_threads_peak** (4b141eb75). taaj_futex_wait and taaj_futex_wake put the kernel's private futexes under libpas's lock. taaj_threads_peak gives the most threads the process has had at once.
9. **taaj_mmap_aligned, taaj_freeze, and MADV_FREE, MADV_DONTDUMP and MADV_DODUMP** (7b2093615).
   - taaj_mmap_aligned: anonymous memory on a boundary from the page size up to 64 GiB, in one kernel reservation. This is for JavaScriptCore's Gigacage.
   - taaj_freeze: pages become read-only, or out of reach, for good. This is for WTF's permanentlyFreezePages. munmap, madvise(MADV_DONTNEED) and mprotect of frozen pages fail with EACCES.
   - The three advice values are accepted and do nothing. MAP_FILE is 0.
   - user's `taaj` gained memory_reserve_aligned and memory_freeze. jitcheck checks that a frozen page never becomes code.
   - The kernel pointer moves here.
10. **Review round 1** (this branch):
    - two comments moved back over the code they describe (lib.rs, signal.c);
    - `docs/design/jsc.md` is named as webkit-1's;
    - sys/mman.h states the 16-range limit on frozen program data.

**TheKernel** (branch webkit-libc-2, on webkit-libc-1's kernel e6f36e83, which has TheKernel main under it) carries webkit-1's aa23a822. It carries the two ABI extensions reserved in mail 713, which MaK accepted in 671. Neither adds a call number, and old callers are unchanged:
- **MEMORY_RESERVE's second argument becomes flags:** bit 0 is writable; bits 8-15 are the log2 of the alignment (0 is the kernel's choice, otherwise 12 to 36). Any other bit is InvalidArgument.
- **MEMORY_PROTECT's `access::FROZEN` (1 << 8),** with NONE or READ only, is one-way. With it, the call also takes whole pages of the main image's writable segments (not RELRO). These are kept in a record of at most 16 ranges per process. A reservation that holds a frozen page is never unmapped or discarded.

MaK's map-limit-1 (not yet on TheKernel main) counts FROZEN's mprotect splits like any other (671). Whichever of the two merges second takes the other in.

## Not done

- **Freezing reaches only the main program's own .data and .bss.** A library loaded later falls through to the reservation path, and its freeze is EINVAL. JavaScriptCore is linked static in the WebKit plan, so this is enough for now.
- The boot tests do not check the debugger writing to a frozen page, nor the 16-range limit through the system call. The host unit test covers the limit.
- taaj_threads_peak counts claimed signal slots, so a pthread_create that fails, and libc's own timer thread, count briefly. It is a peak, so this errs high.
- b8bd78fa6 (random fail-safe) is not here: it goes to main as random-failsafe-1.

## Bugs

- No new bug was found while picking the commits. None of them needed tls12-1 or anything else that is only on webkit-1.
- Review round 1 found no blocking bug, only the points in item 10 and in "Not done". Round 2 on the fixes was clean.
- webkit-1's bugs in these parts were fixed there, before the commits were made.

## Tests

On this branch's base (webkit-libc-1 plus the commits above), TheJat-WSL:
- libc-test passed.
- TheKernel's cargo tests passed: abi (178) and kernel64 (1403, 3 ignored).
- x86_64 boots: libcports64-test (clib's ports part: 120 checks, as on webkit-1 after its futex commit), conformance64-test, pages64-test (195 checks, among them aligned reservations and frozen pages), jit64-test (jitcheck 36 checks, jitdeny 8) and boot64-test.
- AArch64 boots: aarch64-libcports-test (120 checks), aarch64-conformance-test and aarch64-pages-test (195 checks).
- libcports64-test ran again after review round 1's comment fixes, with 120 checks.
- An independent review of the whole diff against webkit-libc-1, in both repositories, took two rounds; the last was clean.

## Testing note

This branch's final build, on TheJat-WSL, 2027-01-01: all passed - libc-test; TheKernel's abi and kernel64 cargo tests; libcports64-test and aarch64-libcports-test (120 checks each); conformance64-test and aarch64-conformance-test; pages64-test and aarch64-pages-test (195 checks each); jit64-test; boot64-test.

For the full test: libcports64-test and aarch64-libcports-test (120 checks each), pages64-test and aarch64-pages-test (the alignment and freeze checks), and jit64-test. A pages failure naming a frozen page given access back is the kernel's record of frozen ranges being missed on some path. Look at fill, copy-on-write and the debugger's writes first.
