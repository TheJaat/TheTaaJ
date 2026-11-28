# Era 20 · The command line and libc

*Part of the work list. The rules, who is doing what now, and what waits for the user are in [`docs/who-does-what.md`](../who-does-what.md); the lanes in [`docs/lanes.md`](../lanes.md).*


**Done when**: one shell language is typed at the keyboard and run in scripts, with history, Tab completion and line editing; `&` works in scripts as at the keyboard; a full-screen program (`vi`, `less`) runs in raw mode on a pseudo-terminal; a conformance suite (libc-test, Open POSIX) runs on TheTaaJ with its pass rate recorded and over a level set when it is first run; and a port that uses `regex` and `iconv` builds unchanged. Whose it is, and when, is for the user to say. Pointed to, not moved: J32-J34, J36, J40-J42 (C and C++ library), J43-J50 (developer tools), J57 (exec), K44 and K45 (pseudo-terminals, job control), K31 (DNS), K33 (UDP and loopback from C).

What is right. **libc** is one implementation with Rust: the system half (descriptors, sockets, spawn, threads, poll, signals, memory) is Rust on the `taaj` runtime, so C and Rust programs share it; what needs varargs (printf, stdio, scanf, math, locale, fenv) is C; libm is musl's. Linux's flag values, errno numbers and structure layouts, so ported code compiles as it is. Host tests for both halves. tcc, LLVM, clang and libc++ build and run on it. **`sh`** (`libc/src/sh.rs`) is nearly POSIX's language - lists, `if`, `while`, `for`, `case`, functions, variables and `${...}`, `$((...))`, `$(...)`, here-documents, `N>&M`, `set -e`, `eval` - tested on the host against a pretend system. **`shell`**, the one at the keyboard, grants each program only its services, gives a redirect a channel rather than the file service, and runs jobs in the background.

What is missing:

- **Two shells, two languages**: a script that runs in `sh` doesn't run typed at the keyboard. `shell` has no variables, `if` or `for` (J43), no `2>` (J44), and **no history, Tab completion or arrow keys**; `sh` refuses `&`.
- **libc gaps**: no `termios` (so no raw mode, no `vi` or `less`); no `regex.h`, `iconv.h`, `wctype.h`, `threads.h`, `complex.h`, `search.h`, `ftw.h`, `wordexp.h`, `syslog.h` or `sys/ioctl.h`; the "C" locale only; `malloc` a linked list with no debug mode; every program linked with its own copy; and nobody knows its coverage, since no conformance suite has been run.
- **Its own overview is out of date**: `libc/src/lib.rs` still says a process has one thread and names `emutls.c`, both gone (entry 099, step E).

All of it is user space: the shells and libc are programs and a library.

| # | Item | Size | Notes |
|---|---|---|---|
| J81 | **`libc/src/lib.rs`'s overview brought up to date**: real threads, native thread-local storage, what each file holds now | S | **Done (entry NNN)**: a table per half (each file and what it holds), threads and TLS as they are, what is tested on the host; found: `sysconf` says 1 CPU |
| J82 | **One shell language**: the shell at the keyboard parses and runs with `sh.rs`, keeping what only it does (grants, jobs, the keyboard); one parser left | M | Supersedes J43 and J44 |
| J83 | **Line editing**: history (kept in a file), Tab completion of commands and names, arrow keys, Ctrl+R search, a start-up file (`.shrc`) | M | After J82 |
| J84 | **`&` and job control in scripts** as at the keyboard | M | With K45 |
| J85 | **`termios`**: raw and cooked modes, echo, the window size (`TIOCGWINSZ`), on K44's pseudo-terminals; then a port of a small `vi` and `less` | M | With K44 |
| J86 | **The missing headers**: `regex` (POSIX regular expressions), `iconv` (UTF-8, Latin-1, UTF-16), `wctype`, `threads.h` (C11), `complex.h`, `search`, `ftw`/`nftw`, `wordexp`, `syslog`, `sys/ioctl.h` | L | Each with host tests; `semaphore.h` is J59's. First part done (the `missing-small` journal entry): `search.h`, `memmem`, `strtok`(`_r`), `strverscmp`, random and rand48, `strptime`, `mkstemp`/`mkdtemp`/`tmpfile`, `clearenv`, `tzset`; `wctype` with J11. `regex` and `iconv` done (the `regex-iconv` journal entry). `threads.h`, `ftw`, `syslog`, `sys/ioctl.h` done (the `more-headers` journal entry). **`complex.h` done (entry NNN)**. Still to do: `wordexp` |
| J87 | **A UTF-8 locale**: `setlocale` takes `C.UTF-8`, `mbrtowc` and the wide functions done properly | M | **Done (entry NNN)**, with J11: "C" one byte a character at start, any UTF-8 name (and "" with nothing set) makes LC_CTYPE UTF-8, MB_CUR_MAX and CODESET follow; one switch per program (newlocale/uselocale not yet) |
| J88 | **A faster `malloc`**: size classes and per-thread caches, a debug mode for double frees and overruns, host tests for the family | M | Covers J41 and J42. **Done (entry NNN)** |
| J89 | **A conformance suite** (libc-test, Open POSIX test suite) run on TheTaaJ, its pass rate kept in the journal and watched | M | **Done (entry NNN)**, libc-test part: 419 tests on both CPUs, 12.9% (x86_64) and 13.1% (AArch64); 344 don't build (fenv.h alone blocks 199); the baseline kept in tools/conformance-ARCH.txt, a test that stops passing fails test64. Found: a program using up memory takes the disk driver down (AArch64). The Open POSIX test suite not yet: after the headers |
| J?-fenv | **`<fenv.h>`**: the rounding mode and the exception flags, per CPU (x86_64's MXCSR and x87 words, AArch64's FPCR and FPSR); and `copysignl`, `scalbnl` | S | **Done (entry NNN)**: found by J89 - it stopped 199 of libc-test's tests; libc-test 12.9% to 28.4% (x86_64), 13.1% to 39.9% (AArch64) |
| J?-mathflags | **math.h's exception flags and edge cases**, as libc-test checks them: libc's C half compiled with the exceptions kept, quiet comparisons, sqrt's inexact and rounding modes, float functions' underflow, nextafter, ilogb, logb, nearbyint, round, hypot, fmin/fmax of zeros | S | **Done (entry NNN)**: libc-test 29.4% to 38.7% (x86_64), 40.6% to 49.6% (AArch64) |
| J?-quad | **AArch64's long double to its last bit**: the 15 long double functions musl computes in double for IEEE's 128-bit format (logl, expl, powl, the hyperbolic ones, erfl, lgammal, tgammal, ...) done in 113 bits, as FreeBSD's ld128 code does; and the long double complex functions musl passes to the double ones | M | Found by J86: before it these did not link on AArch64 at all |
| J90 | **A shared libc**: dynamic linking for programs that want it | L | After Era 16's shared code pages (J29, K87) |
| J91 | **The everyday tools**: J47 and J48, and `sed`, `awk`, `tar`, `xargs` - ported or our own | L | After J86 (`regex`) |
