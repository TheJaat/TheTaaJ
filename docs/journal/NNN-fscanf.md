# scanf from streams, and numbers read as C reads them

*Journal entry #NNN · J32 (the `libc` lane, TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "`scanf`/`fscanf` from streams - only `sscanf` today".*

## Why it needed a new scanner

`sscanf` read a number by copying the characters up to the next white space and letting `strtoll` or `strtod` say how many it used. That works on a string, where anything read too far is still there. A stream gives back one character (`ungetc`), no more, so the same scanner could not read from one.

And C asks for something else anyway. A number's conversion takes the longest run of characters that is the start of a number, then that run must be a whole number, or the conversion fails, with the characters gone. So `sscanf("10e", "%lf", &d)` reads "10e" - "10e5" would be a number - finds it isn't one, and stores nothing. The old scanner stored 10: libc-test's `functional/sscanf` said so (J89).

## What it is

- **`libc/c/scan.c` reads from one input:** a string or a stream, a character at a time. The last character read can be given back.
- **Numbers are read by their grammar,** a character at a time, as long as what has been read can still begin a number:
  - **integers:** a sign; `0x` for base 16, or a leading 0 that makes `%i` octal; the base's digits;
  - **floating point:** a sign; `inf` or `infinity`, `nan` and `nan(...)`; or decimal or hexadecimal digits with a point, and their exponent (`e` or `p`).
  - Then `strtoll`, `strtod` and the rest read what was taken. If they don't use all of it, it was no number: a matching failure.
- **`%s`, `%c` and `%[...]` read a character at a time** too, giving back the one that ends them.
- **New:** `fscanf`, `vfscanf`, `scanf`, `vscanf`; `sscanf` and `vsscanf` are the same scanner on a string.
- **`%%` skips white space before the `%`,** as glibc and musl do.

## The numbers

libc-test, before (J11, J87) and now:

| | x86_64 | AArch64 |
|---|---|---|
| Before | 277 of 419, 66.1% | 272, 64.9% |
| **Now** | **279, 66.6%** | **274, 65.4%** |

`functional/fscanf` passes (it reads from a `tmpfile`), and so does `functional/sscanf`, whose "10e" case failed before. Nothing that passed before fails.

## Checked

- **`make libc-test`:** `scan: 200461 checks, all the same as the host's sscanf`, the rewrite included. The host test now renames `fscanf` and its kin too, so they can't meet glibc's.
- **`make conformance64-test` and `make aarch64-conformance-test`:** the table above, nothing worse. The baselines are updated.
- **`boot64-test` and `aarch64-keys-test`:** `cask` reads its numbers with `sscanf`.
- The full `make test64` is for the night.

## Not done

Wide scanf (`fwscanf`, `swscanf`): `functional/fwscanf` still doesn't build, with wide printf (J11's journal entry).

## Testing note

| Do | You should see |
|---|---|
| `printf '12 3.5\n' > /tmp/n`, then a C program: `fscanf(fopen("/tmp/n", "r"), "%d %lf", &i, &d)` | 2: `i` 12, `d` 3.5 |
| `sscanf("10e", "%lf", &d)` | 0: "10e" is not a number |
| `make conformance64-test` | 279 of 419, 66.6% |

Automated: `make libc-test` (in `make kernel64-test`), `make conformance64-test` and `make aarch64-conformance-test` (all part of `make test64`).
