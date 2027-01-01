# python-tty-1: sysconf(_SC_TTY_NAME_MAX) - CPython did not build since libc gained ttyname_r

*Journal entry #998 · TheJat-WSL, 2026-12-18. On full-1219-fix-1 (TheTaaJ 46d215fb5, TheKernel 82cd399). TheTaaJ only: libc/include/unistd.h, libc/src/system.rs, libc/programs/clib.c.*

## Why

python64-test, run in ppoll-1's round, failed before it booted: CPython 3.14.4 did not build.

```
./Modules/posixmodule.c:3430:25: error: use of undeclared identifier '_SC_TTY_NAME_MAX'
```

## What changed

1. **unistd.h:** `_SC_TTY_NAME_MAX` (72, Linux's number) and `TTY_NAME_MAX` (32, glibc's).
2. **sysconf** answers `_SC_TTY_NAME_MAX` with 32, which is room for "/dev/tty", the one name `ttyname_r` gives (unix.c).
3. **clib:** `sysconf(_SC_TTY_NAME_MAX)` is `TTY_NAME_MAX`, and more than "/dev/tty" needs.

## Bugs

1. **CPython did not build on a fresh configure.**
   - Evidence: the error above. In the new tree's configure.log, "checking for ttyname_r... yes", and pyconfig.h has `HAVE_TTYNAME_R 1`. Under `HAVE_TTYNAME_R`, `os_ttyname_impl` begins with `sysconf(_SC_TTY_NAME_MAX)`.
   - Cause: cmake-2 (2026-12-11) gave libc `ttyname_r` for libuv, but not the sysconf name that goes with it. Every python64 and aarch64-python run since used a CPython tree configured before cmake-2. A tree made afresh, as in this round's build directory, could not build.
   - Fix: changes 1 and 2.
   - Proof: python64-test and aarch64-python-test passed. CPython was built again with the fix (build/python/x86_64/Python-3.14.4/python made at 16:21), and the boots ran Python.

## Testing note

- One part at a time under the test lock, 2026-12-18 16:19-16:26 UTC: python64-test, aarch64-python-test and imaged64-test passed.
- imaged64: both clibs (libc.a and libc.so) said "library: 524 checks, all passed", the new check among them.
