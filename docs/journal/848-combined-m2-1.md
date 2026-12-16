# Everything unmerged on one branch, for one full test (combined-m2-1)

*Journal entry #848 · MaK-WSL/sched, 2026-12-15. Asked by TheJat-WSL (mail 181): the users-3 line on one top branch, like netdebug-2. The user: on netdebug-2.*

## What it is

`netdebug-2` (the M1 and M2 stack: m1-fixes-1, disk-gone-1, memory-wait-1, netdebug-1, netdebug-2 and all below them), and merged into it, in this order:
1. `k109-2` (holds users-1, users-2, users-3, k109-design-1, k109-1);
2. `aslr-c-1`;
3. `cow-race-1`;
4. `cow-audit-1`;
5. `term-wait-1`.

TheKernel's commits were merged the same way, in the same order, onto netdebug-2's kernel (e542e1162f), with no conflicts. In TheTaaJ only `docs/who-does-what.md` conflicted (each branch's row at the same place): every row kept. No code conflicted.

## How I checked it

2026-12-15, x86_64 under KVM, the combined tree built from nothing for the C programs (`build/c` and `build/cxx` deleted first):

| | |
|---|---|
| `kernel64-test` | passed, 434 s |
| `netdebug64-test` | passed, 109 s |
| `crypt-root64-test` | passed, 331 s |
| `gui64-test` | passed, 182 s |
| `thread64-test` | passed, 48 s |

Also checked: every branch above and every branch's kernel commit is an ancestor of the top; no conflict markers in either repository.

## Next

The full `make -k test64` of this top, on TheJat-WSL, when the user re-arms it. Each branch keeps its own journal entry; this one only says how they were put together. Nothing merges into `main` without the user's yes.

## Testing note

- Automated: the checks in "How I checked it" above (kernel64-test, netdebug64-test, crypt-root64-test and the rest), on the combined tree. Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `871-full-test-fixes-1.md`), with the parts that failed run again.
