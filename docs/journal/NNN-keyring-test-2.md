# keyd's lines after the shell's prompt

*Journal entry #NNN · a test fix for K182 (entry 327), in a branch (`keyring-test-2`) on main at entry 337. Written on TheJat-WSL/ci, the morning of 2026-12-05, the user asleep.*

## Why

`aarch64-keyring-test` failed its first try twice the night of 2026-12-04 (`ports-zlib`'s run and `std-1`'s), each time passing on the retry: "keyd did not find the ring on the disk". The log had the line: `taaj:/> [keyd] ready: locked; a ring in /var/keys`.

## What it is

keyd writes its lines from its own process, while the shell, started beside it, writes its prompt. On AArch64 (emulated, slower) the prompt came first on the same line, and the test's patterns were anchored at the line's start. The five patterns for keyd's own lines (`ready`, `unlocked`, `a wrong passphrase`, `locked`) may now follow a prompt (`taaj:...> `); nothing else about them is loosened. The lines of `keycheck` and `keyring`, which the shell runs and waits for, stay anchored.

## Bugs

- **Mine, in K182's test**: an anchored match on a line written by another process than the one that owns the terminal at that moment. The program was right both times.

## How I checked it

- The new pattern against both failed logs: it matches; against a line with anything after it: it does not.
- `make keyring64-test aarch64-keyring-test`, then the night's `make test64`.

## Testing note

No change to what a person sees; `make aarch64-keyring-test`.
