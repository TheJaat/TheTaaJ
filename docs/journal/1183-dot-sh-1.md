# dot-sh-1: `.` and `source` in the sh program

*Journal entry · TheJat-WSL, 2026-12-22. On sigqueue-check-1 (08213f34c, which is on full-m4b). One function in libc/src/sh_system.rs; two typed lines in the Makefile's C test.*

## Why

The sh program (libc's sh, J82) has `.` and `source`, but they ask the system for the script with `System::read_file`, and only sh.rs's test System had one. Every other System got the default, which says "reading a script into this shell is not in this shell yet". So `. ./profile` failed on the machine, and so did every script that reads another one: configure scripts, the self-build's own scripts, a user's `.profile`.

## Design

TheTaaJ's System reads the file the way `<` would open it: `open(path, O_RDONLY)` relative to the current directory, through the program's namespace. It reads 4096 bytes at a time until the end, refusing a file longer than `SCRIPT_MAX` (16 MiB, the limit `sh FILE` already has). The bytes become text by the same `text_from_bytes` the sh program uses for its own script, so a script reads the same whether it is run or sourced. On a failed open or read the error is only the reason (`why()`); the caller adds ".: FILE: ".

## What changed

- libc/src/sh_system.rs: `read_file` for TheTaaJ's System.
- Makefile: two typed lines in SH_KEYS:
  - `echo x=dotted > dotf; sh -c '. ./dotf; echo dot $x'`;
  - `sh -c '. ./nodot' || echo nodot failed`.

  EXPECT_C expects "dot dotted", ".: ./nodot: " and "nodot failed", after "jobs a".

## Bugs

- **sh:** `.` and `source` always failed on TheTaaJ (above).

## Not done

- `.` does not search PATH for a name without a slash, as POSIX asks: `read_script` hands the name to `read_file` as given, so a name without a slash is read from the current directory.

## Testing note

- The first try on main failed to compile: SCRIPT_MAX comes with full-m4b. The branch was rebuilt on full-m4b, then on sigqueue-check-1, keeping full-m4b's EXPECT_C lines and adding these.
- Under the lock, fix10, x86_64, dot-sh-1 at 16a14edba (TheKernel 7443fb2): `boot64-test` passed (run dotsh2, 13:40-13:49). The C test's lines were all there:

      dot dotted
      sh: .: ./nodot: no such file or directory
      nodot failed
