# The imaged tests' chello linked at a fixed address again (imaged-fix-1)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-15. On `combined-m3-1` (c5655c29dc). Found by TheJat-WSL (mailbox 193). The user's yes of 2026-12-15: "yes, fix imaged-test and send mail 291".*

## Bugs

1. **`imaged64-test` and `aarch64-imaged-test` failed on `combined-m3-1` before any boot**, caused by my `aslr-c-1`.
   - Evidence (TheJat-WSL, mail 193): `FAIL: chello's headers could not be changed`, from the script's `no empty PT_DYNAMIC`. `build/c/chello` is ET_DYN, with a filled `.dynamic` of 17 entries, RELACOUNT 219.
   - Cause: `aslr-c-1` links every C program `-pie --no-dynamic-linker` (`TAAJ_PIE_LDFLAGS`), so its PT_DYNAMIC holds its own relocations. `imaged-test.sh` makes `chello-interp`, a static program that names an interpreter it does not need, by turning chello's empty PT_DYNAMIC into a PT_INTERP. There is no empty one any more. My `aslr-c-1` tests did not include the imaged tests.
   - Why not another header instead (TheJat-WSL's option b): imaged refuses a position-independent program that names an interpreter (`plan.rs`, ET_DYN with PT_INTERP: `Plan::Refused`). The copy would then test a refusal, not the image imaged makes for it.
   - Fix (their option a): the Makefile's `TAAJ_FIXED_LDFLAGS`, the flags before `aslr-c-1`; `TAAJ_LDFLAGS` is now those plus `TAAJ_PIE_LDFLAGS`. Both imaged rules link `chello-fixed` from the `chello.o` the build already made (AArch64 with its page size and segment spacing) and give it to the script. The script says so, and its failure message names `chello-fixed`.
   - Proof: both imaged tests pass (below). `build/c/chello` is ET_DYN (type 3) and the test's `build/c/chello-fixed` ET_EXEC (type 2).
   - What did not need a change: libc's `dynamic()` asks whether PT_DYNAMIC names a library (`DT_NEEDED`), not whether it is empty, so a static PIE starts from its file without asking imaged. `a_static_pie_never_asks_and_one_naming_a_library_does` already tests that, and the boots of `aslr-c-1` ran every C program. Two test comments that still said "every static program has an empty PT_DYNAMIC" (`libc/src/imaged.rs`, `user/src/bin/imaged/plan.rs`) are corrected.

## How I checked it

| | |
|---|---|
| before (TheJat-WSL, mail 193) | `imaged64-test` fails at `no empty PT_DYNAMIC`, before any boot |
| `imaged64-test` | **passed**, 135 s: not dynamic, sealed image, refused; through posix_spawn the static chello, chello-interp from its image, the libc.so programs, the missing library refused |
| `aarch64-imaged-test` | **passed**, 104 s, the same |

## Testing note

- Automated: `imaged64-test` and `aarch64-imaged-test` ("How I checked it" above). Then the full tests of 2026-12-16 on `settings-kept-1` and `full-test-fixes-1` (entry `NNN-full-test-fixes-1.md`), with the parts that failed run again.
