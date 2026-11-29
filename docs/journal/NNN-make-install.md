# make install on TheTaaJ, and J45 closed

*Journal entry #NNN · J46 and J45, the `libc` lane (TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by night, with quick checks only. The items: "Install the built libc and programs over `/lib` and the root" (J46) and "Rebuild only what changed in `/src/build` (make with real dependencies)" (J45).*

## Why

TheTaaJ builds its own C library and C programs (entry 083). Until now what it built stayed in `/src/libc`: `tcc` went on linking with the old `/lib/libc.a`, and the shell went on starting the old programs. A system that builds itself has to be able to put what it built in use.

## What it is

**`make install`**, a new target of `/src/libc/c/Makefile` (`libc/c/Makefile.taaj`):

```
cd /src/libc/c
with programs make install
```

- `libc.a` goes over `/lib/libc.a`, which `tcc` links with.
- The twelve programs go into `/bin`, where the shell and `sh` find them.
- `install` depends on `all`, so it builds whatever is out of date first.

Each file is copied beside its place (`/lib/libc.a.new`) and then renamed over it. TheTaaJ's `cp` will not replace a file, and its `mv` replaces in one step (the file service's rename, POSIX's). So a program started while `make install` runs, or a power cut, finds the old file or the new one, never half of one.

**J45** asks for the build to rebuild only what changed. Entry 083 did most of that: `make` builds only what is out of date, and after a change to one file it compiles that file alone, puts `libc.a` together again and links the programs again. Its header dependencies are written by hand, and one was missing: `format.c` and `float.c` include `u128.h`, so a change to it rebuilt neither. Now it does. Every local header each file includes is in the rules, checked against the files' `#include`s.

## How it is held to what it should do

**`libmake64-test` and `aarch64-libmake-test`** (entry 083's) have two more steps, and the disk they boot (now 64 MiB) has `cp` and `mv` on it:
- `with programs make install`: `make` exits with 0, and its recipe puts `libc.a` over `/lib`'s.
- `with programs /bin/sh -c 'echo installed: $((6 * 7))'`: the shell just installed runs and prints `installed: 42`.

After the boot, on the host, the disk is read: `/lib/libc.a` and each of the twelve in `/bin` must be byte for byte what `make` built (which the test already holds to the host's `tcc`). No `libc.a.new` may be left behind.

## Checked

- **`make libmake64-test` and `aarch64-libmake-test`:** both pass, `all 87 files byte for byte the host's tcc's` (75 before, and the 12 installed). The first try found the test's 32 MiB disk too small for the installed copies. It is 64 MiB now.
- The full `make test64` is for the night.

## Not done

- **J45's header dependencies** are still written by hand, as entry 083 chose, and must be kept so when a file gains an `#include`. They cover the headers of `/src/libc/c` and `libm`, not `/lib/include`'s. POSIX 2024's `include` is in pdpmake, and `tcc -MD` writes the dependencies. But each file is compiled from its own directory (so that what it writes is the host's, byte for byte), and tcc has no `-MT`. So a dependency file made in `libm` or `../programs` names its target as that directory sees it, not as `/src/libc/c` does. Generated dependencies need tcc to learn `-MT`, or the build to compile from one place.
- **`/lib/libc-rust.o`**, the Rust half, cannot be built on TheTaaJ (no Rust compiler there, step E) and is not installed.
- **No `make uninstall`**: what was there before is not kept.

## Testing note

| Do | You should see |
|---|---|
| `make libmake64-test` | `libmake64-test passed`; its line ends `... and installed them over /lib's and into /bin; all N files byte for byte the host's tcc's` |
| In TheTaaJ's shell: `cd /src/libc/c`, `with programs make install`, then `with programs /bin/sh -c 'echo $((6 * 7))'` | `make` ends with code 0; `42` |

Automated: `libmake64-test` and `aarch64-libmake-test` (part of `make test64`).
