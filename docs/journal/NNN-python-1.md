# Python on TheTaaJ: CPython 3.14.4, built in one program

*Journal entry #NNN · K264, first step, in the `ci` lane; a branch (`python-1`) stacked on `git-1` (K260), whose C library additions it needs too. Written on TheJat-WSL, the night of 2026-12-09, the user asleep, at the user's order that every planned item get its next real step.*

## Why

Many builds and tools need Python: LLVM's and Meson's build scripts, test runners, and TheTaaJ's own `tools/`, which are Python. K264 asks for CPython ported. CPython is portable C and Python, built by its own `configure`; what a new system must give it is a C library, threads, and a way to start programs. TheTaaJ has all three, so it is a port, not a rewrite.

## What it is

- **`ports/python`**: CPython 3.14.4, the release as it is, downloaded once by `tools/build-python.sh`, checked against python.org's SHA-256 and changed by `python-taaj.patch`, as git's port is (K260). `UPSTREAM` says where it came from and what the patch changes. The release is not copied into the repository: 125 MB unpacked.
- **The build**, `make python64` and `make python-aarch64`, is CPython's own `configure` and Makefile, cross-compiling. The pieces:
  - `--host=x86_64-unknown-none` (or `aarch64-`), which the patch makes TheTaaJ: `sys.platform` is `"thetaaj"`.
  - The compiler is a small wrapper the script writes: clang with TheTaaJ's flags, and ld.lld with TheTaaJ's zlib and C library for a link.
  - `config.site` answers the questions a cross build cannot ask by running a program.
  - `PKG_CONFIG` is off, so the host's libffi, bzip2 and xz are not taken for TheTaaJ's.
  - `MODULE_BUILDTYPE=static`: every module is built into the one program, `python3` (8 MB), since TheTaaJ has no shared libraries yet (K216).
- **The modules built in**: the core's own (`posix`, `_codecs`, `_thread`, `_signal` ...) and 53 of the standard library's extension modules, among them `_io`, `_socket`, `select`, `mmap`, `_posixsubprocess`, `zlib`, `math`, `_decimal`, `_json`, `_pickle`, `_datetime`, `_struct`, `_asyncio`, `pyexpat` and `unicodedata`. The hashes come from the bundled HACL*: md5, sha1, sha2, sha3, blake2 and hmac.
- **The modules not built**, for want of a library TheTaaJ lacks: `_ssl` and `_hashlib` (OpenSSL), `_ctypes` (libffi), `_bz2`, `_lzma`, `_zstd`, `_sqlite3`, `readline` and `_curses`, `_dbm` and `_gdbm`, `_tkinter`, `_uuid`, and `grp` (its `getgrent` and the like).
- **The standard library** goes on the disk beside it, in `/lib/python3.14`, so `sys.prefix` is `/` and Python finds it from its own place, `/bin/python3`.
  - Left out: the tests (37 MB), IDLE, Tk, turtle, and `ensurepip`.
  - Each file has its bytecode beside it, compiled on the host by the same version as unchecked-hash `.pyc` files: the disk's file times are not the host's, so a time check would always fail and Python would try to write them again.
  - 1108 files, 24 MB.
- **The library's places**: `/lib/python3.14`, with an empty `lib-dynload` beside it (where shared modules would go), so `getpath` finds both prefixes with no warning.
- **Its own path**: `sys.executable` is `/bin/python3`, from `/proc/self/exe` (the patch's `getpath.c`): with no PATH and no execute bits, argv[0] cannot find it.
- **`subprocess` without fork.** TheTaaJ starts a program with `posix_spawn` (entry 077), and its kernel never learns what `fork` is (entry 001): `fork` says ENOSYS. The patch makes `subprocess` take its `posix_spawn` path on TheTaaJ, which Linux takes only with glibc 2.24 and later:
  - `posix_spawnp` for a program named with no directory;
  - `/sh` for `shell=True`;
  - `close_fds` through glibc's `posix_spawn_file_actions_addclosefrom_np`, new in TheTaaJ's C library.

  What that path cannot do (`cwd=`, `pass_fds`, `preexec_fn`, a new session) still goes to the fork path, and fails there with ENOSYS.
- **The C library**: what CPython needed and it lacked, each checked by `clib` on TheTaaJ (boot64-test, "library: N checks"):
  - `clock_getres` (a nanosecond, for each of the three clocks);
  - `times` and `sys/times.h`;
  - `sys/param.h` (`MAXPATHLEN` and the old BSD names);
  - `linkat` with `AT_SYMLINK_FOLLOW` (what `os.link` asks by default): a chain of links followed, ELOOP after 40;
  - `posix_spawn_file_actions_addclosefrom_np`;
  - `nl_langinfo`'s `CRNCYSTR`, `YESEXPR` and `NOEXPR`;
  - `RLIM_NLIMITS` and `INADDR_BROADCAST`.
- **What it is given**: `user/manifests/python3.manifest` (K105), only what it uses, as git's (K260):
  - files: its library, its scripts, and what they read and change;
  - tmp: `tempfile`;
  - dev: `/dev/null`, for `subprocess.DEVNULL`;
  - init: starting programs, for `subprocess`.

  Not /proc: the one name there it reads, `/proc/self/exe`, the C library answers itself.
- **`python64-test`** (and `aarch64-python-test`), `kernel64/scripts/python-test.sh` in TheKernel. It boots TheTaaJ with a disk holding Python and its library, runs `python3 -c`, then a script, then a failing script.
  - The script covers numbers, text, a dictionary, a class, an exception, a file written and read back, a directory made, listed and renamed in, JSON, a regular expression, SHA-256, MD5 and BLAKE2, zlib, struct, dates, four threads under a lock, and five subprocesses.
  - Every line the script prints must be the line the host's Python 3.14.4 prints for the same script, and the file it wrote must be the host's, byte for byte.
  - The failing script must show Python's traceback, naming the line, and exit with code 1.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How to build | CPython's own configure, cross-compiling, its probes compiled and linked against TheTaaJ's headers and C library | A `pyconfig.h` and a list of files by hand (as NASM's port): CPython has hundreds of probes and 500 files, and configure gets them right for each release |
| The host triple | `*-unknown-none`, made TheTaaJ by the patch | `*-linux`, which configure knows: `sys.platform` would say "linux", and the standard library would expect Linux's `/proc` and its calls |
| Modules | All built in (`MODULE_BUILDTYPE=static`, as WASI's build) | Shared modules: no `dlopen` until K216 |
| Bytecode | Compiled on the host, unchecked-hash `.pyc` beside each file | Timestamp `.pyc`: always stale on the disk, rewritten at every import. None: every start compiles what it imports |
| `subprocess` | Its `posix_spawn` path, made TheTaaJ's way; glibc's `addclosefrom_np` added to the C library for `close_fds` | Emulating fork: TheTaaJ does not copy processes (entry 001) |
| The source fixes | Three upstream slips patched where they are (`select` relying on glibc's headers, `sock_decode_hostname` missing without `gethostbyname`, signal sets tied to a define made after the header that tests it); and one `__TAAJ__` branch, `getpath.c`'s own path, beside macOS's | `gethostbyname` added to the C library to hide the second: an old interface nobody here needs |

## Bugs

1. **Host libraries taken for TheTaaJ's.** Evidence: configure's first run said yes to `_ctypes`, `_bz2`, `_lzma`, `_zstd` and `_uuid`. Cause: `pkg-config` answered with the host's libraries. Fix: `PKG_CONFIG=/bin/false`. Proof: the second run says "missing" for each, and the link finds nothing missing.
2. **Every HACL* object linked twice.** Evidence: ld.lld's "duplicate symbol: _Py_LibHacl_Hacl_Hash_SHA1_hash", the same object named twice on the link line. Cause: CPython links HACL*'s objects into each hash module, and a static build has every module in one program; WASI's build alone used the static libraries. Fix: TheTaaJ beside WASI in configure. Proof: python links.
3. **`select` had no `fd_set`.** Cause: `selectmodule.c` never includes `<sys/select.h>`; on glibc, `<sys/types.h>` brings it in. Fix: the include, in the patch (POSIX names that header for select). I first added it to TheTaaJ's `sys/time.h`, which already had it.
4. **The patch first made against the wrong tree.** `build-python.sh` unpacks a fresh tree, which is not a git repository, so `git diff` there described TheTaaJ's own repository. Fix: the patch is `diff -u` against a clean unpack, and UPSTREAM says how to make it.
5. **A stale program after a C library change.** CPython's Makefile does not know `python` depends on TheTaaJ's `libc.a`. Fix: the script links it again on every build (seconds).
6. **`linkat`'s follow off by one.** Self-review found it: ELOOP after reading 40 links, where Linux follows 40 and fails on the 41st. Fix: the 41st read decides.
7. **Python could not find its own library on TheTaaJ.** Evidence: the first boot's "Could not find platform independent libraries <prefix>", then "No module named 'encodings'". A second boot with a small C program showed `stat("/lib/python3.14/os.py")` failing with EACCES: the program had been given no file service at all. Cause: a program run by name gets only what its manifest says (K105), and `python3` had none. Fix: `user/manifests/python3.manifest`, which gives it files, tmp, dev and init, each for a reason it gives.
8. **`sys.executable` empty on TheTaaJ.** Found reading git-1's journal before this boot ran: TheTaaJ sets no PATH, and its tools put programs on disk without execute bits. So `getpath.py`'s search for its own program by argv[0] finds nothing, and `subprocess.run([sys.executable, ...])` would fail. Fix: the patch's `getpath.c` asks the C library for `/proc/self/exe` on TheTaaJ (`-D__TAAJ__`, as the other ports say TheTaaJ), as macOS's code asks `_NSGetExecutablePath`.
9. **`subprocess` refused: "sigset is not supported on this platform".** Evidence: the boot after the manifest, every line the host's up to the first subprocess, then that NotImplementedError from `os.posix_spawn`. Cause: `subprocess` asks `posix_spawn` to reset SIGPIPE and SIGXFSZ (`setsigdef`). `posixmodule.h` allows signal sets only with `PYPTHREAD_SIGMASK`, which `signalmodule.c` defines after it includes that header, or with one of the `sigwait` calls; TheTaaJ has `pthread_sigmask` but no `sigwait`. Fix: the patch's `posixmodule.h` also allows them with `HAVE_PTHREAD_SIGMASK`, which is what the define stands for.
10. **"Could not find platform dependent libraries" at every start.** Cause: `getpath` finds `exec_prefix` by the `lib-dynload` directory, and a build with no shared modules installs none. Fix: the script makes it, empty.
11. **The test's traceback check would miss a coloured traceback.** On a terminal Python 3.14 colours its tracebacks, and TheTaaJ's console is one. Fix: the test reads the log with the colour codes taken out, so it checks what a person sees.
12. **`shell=True`: "no such file or directory: '/sh'".** Evidence: the boot after bug 9's fix, where `subprocess` ran Python by path, by name and with piped input, and then failed on the shell. Cause: the test's own disk, not Python: a system disk has `/sh` (libc's `system` runs it too), and the test's disk had only Python. Fix: the test puts `sh` there, as `make-test.sh` does (`SH=`).

## How I checked it

- `make python64` and `make python-aarch64`: both build with nothing missing at the link.
- The test script run by the host's Python 3.14.4: every case, subprocesses among them.
- `make libc-test`: passed.
- Boot tests, one at a time under `/tmp/taaj-test64.lock`:
  - `python64-test` passed: "a script whose 26 lines are the host's Python's, the files it wrote, and a traceback with exit code 1";
  - `aarch64-python-test` passed;
  - `boot64-test` passed, with clib's "library: 329 checks, all passed", the new ones among them;
  - `aarch64-test` passed (touched-parts' two).
- It took six boots to get there; bugs 7, 9 and 12 are what they found.

## Not done

- **pip and packages**: no `_ssl`, so no HTTPS, so no PyPI; and no shared libraries for extension modules (K216).
- **`subprocess` with `cwd=`**: `os.posix_spawn` has no chdir action. TheTaaJ's C library has `posix_spawn_file_actions_addchdir` (POSIX 2024); CPython would need to learn it (upstream issue territory).
- **The other missing modules**: `_ctypes` (libffi to port), `_sqlite3` (SQLite to port), `_ssl` (OpenSSL or BearSSL with an adapter), `_bz2`, `_lzma`, `readline` and `_curses` (on top of TheTaaJ's terminal), `grp` (`getgrent`).
- **CPython's own test suite** on TheTaaJ: left off the disk (37 MB). Next: a chosen part of it (`test_os`, `test_subprocess`, `test_json` ...) run there.
- **The time to start**: to be measured beside Linux's.

## Testing note

- `make python64-test`: "python on TheTaaJ (x86_64) ran: -c, a script whose 26 lines are the host's Python's, the files it wrote, and a traceback with exit code 1".
- `make aarch64-python-test`: the same on AArch64.
- On TheTaaJ: `python3 -c "import sys; print(sys.platform)"` says `thetaaj`.
