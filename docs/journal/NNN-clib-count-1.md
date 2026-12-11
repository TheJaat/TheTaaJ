# Every clib run adds up to the same whole (clib-count-1)

*Journal entry #NNN · clib-count-1, written on TheJat-WSL, 2026-12-11. From fread-big-1's tcc counts, in the `libc` lane; on fread-big-1.*

## Why

After fread-big-1, clib compiled by clang said "library: 336 checks, all passed" in boot64. Compiled by tcc on TheTaaJ (tcc64), it said 321; on AArch64 (aarch64-tcc), 327. The 11 complex-number checks tcc cannot compile left 4 unexplained, and a count that cannot be explained cannot show a check going missing.

## What the 4 were

Found by making every check print its name for one run each, clang's in boot64 and tcc's in tcc64, and comparing the two lists. The print was not committed; the file was put back with `git checkout`.

| Checks | How many | Run where | Skipped where, and why |
|---|---|---|---|
| Complex numbers (`cabs`, `cexp`, `csqrt`, ...) | 11 | clang | tcc: it has no complex numbers (`#if CLIB_COMPLEX`) |
| `wordexp`'s command substitution, by sh | 1 | boot64 | where clib may not start programs (`may_start_programs()`): the tcc test runs it `with files` only |
| Zone files: Asia/Kolkata, America/New_York, a zone with no file | 3 | boot64's disk | where the disk has no `/share/zoneinfo`: the tcc test's disk |
| `long double` to 113 bits (`expl`, `powl`, `tgammal`, ...) | 6 | AArch64 | where `long double` is not 113 bits: every PC (`#if LDBL_MANT_DIG == 113`) |

So the 4 were skipped on purpose, for the machine clib ran on, not the compiler. Nothing silently failed to run.

- Three of the skips already said so ("zone files not checked: ..."), but not how many checks each held back. So the count could not be squared from the log.
- The 113-bit one said nothing at all. It is why AArch64's counts are 6 more than a PC's.

## What changed

- **`skip(count, what, why)`** in `libc/programs/clib.c`: each skip says how many checks it left out, and why. For example, "clib: 3 checks skipped: zone files not checked: no /share/zoneinfo on this disk". The 113-bit `long double` section has an `#else` that says it, too.
- **After the count**, when anything was skipped: "library: and N skipped, said above: 342 in all". The count line itself is unchanged, so the tests that look for "library: N checks, all passed" read it as before.
- Every build and machine now comes to the same whole:

| Run | Checks run | Skipped | In all |
|---|---|---|---|
| clang, PC (boot64) | 336 | 6 (`long double` to 113 bits) | 342 |
| tcc, PC (tcc64) | 321 | 21 (11 + 1 + 3 + 6) | 342 |
| tcc, AArch64 (aarch64-tcc) | 327 | 15 (11 + 1 + 3) | 342 |

A check that went missing would now show as a whole less than the others, not as a count nobody could account for.

## Bugs

1. **The 113-bit skip was silent.** Evidence: AArch64's tcc count was 6 more than the PC's, and no line said why. Fix: the `#else` above.
2. **Reading the check names from the tcc test's disk** gave three lines run together with other bytes. The log is read straight off a raw disk image, so a line that crosses a block boundary picks up whatever is next to it. Their names, at each end, matched clang's. Only the 15 names missing from tcc's list were real differences.

## How I checked it

- One boot64 and one tcc64 run with every check printing its name (not committed): 336 names and 321; the 15 missing are the table's.
- tcc64 and boot64 with this change, each once, under the lock: the counts and wholes in the table above.

## Not done

- **open(O_TRUNC)+write in one commit:** not done in libc (it would break POSIX's visibility after open); the service's fs-defer (smallfiles-3/4) is the place for it.
- **aarch64-tcc** was not run again: its 327 is from fread-big-1, and 327 + 15 = 342.

## What I learned

- A count is a check only if every run's count can be reconciled. "N checks, all passed" said nothing about the checks that never ran.

## Testing note

- tcc64: "library: 321 checks, all passed", "library: and 21 skipped, said above: 342 in all".
- boot64: "library: 336 checks, all passed", "library: and 6 skipped, said above: 342 in all".
