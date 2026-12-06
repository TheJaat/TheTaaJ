# Upstream's code numbered at a merge, and a test that depended on rust-src

*Journal entry #NNN · a fix: `rustc64-test` broken on main since entry 347, written on TheJat-WSL after MaK-WSL's report (boot-4's night test, 2026-12-06).*

## Why

Since entry 347, `rustc64-test` failed on MaK-WSL on main every time, and held up MaK's branches (boot-4, arch-k205, test-day-fixes-2, desktop-2). The build stopped where `tools/build-rustc.sh` applies `ports/rustc/llvm-taaj.patch` to Rust's LLVM: the patch no longer applied.

## Bugs

`tools/merge-item.py` gives a branch its journal number by replacing the placeholder, three capital letters, on the lines the branch added. LLVM uses the same three letters, as a field's name in `utils/TableGen/X86ModRMFilters.h`.

- **Entry 340 (llvm-23b)** added `ports/llvm`, all of LLVM 23.1.5. The merge numbered two lines of `X86ModRMFilters.h` (`== 340` where upstream compares with the field) and a comment in `libc/src/__support/FPUtil/fpbits_str.h`. The field's declaration and its constructor stayed as they were, so it still compiled. But the X86 disassembler's tables, which TableGen writes from that file, now compared every ModRM field with 340. `llvm64-test` checks value types and intrinsics, not the disassembler, so nothing noticed.
- **rustc-1 (entry 347)** made `ports/rustc/llvm-taaj.patch` by comparing `ports/llvm` with upstream. So the damage came into the patch as if it were one of TheTaaJ's changes: a fifth file, changing upstream's field to 340. The merge then numbered the patch's own lines, its context too (`347`), and the patch no longer matched LLVM's source.
- **Why rustc-1's night test passed:** the number is given after a branch's night test passes, so the numbered tree is first tested by the next branch's night test. That was MaK-WSL's.
- **The host's taajfs depended on rust-src.** With the patch applying again (boot-4's version), MaK-WSL's `rustc64-test` still failed: TheTaaJ's rlib was 2340404 bytes, the host's 2340536. Stage 1 matched rustup's rustc there and here, and the two machines' rustup toolchains are the same file for file. The difference was the `rust-src` component. MaK-WSL's rustup 1.100.0 has it; mine is `--profile minimal`. With the sources present, rustc writes their local path (`~/.rustup/toolchains/1.100.0-…/lib/rustlib/src/rust/library/core/src/slice/mod.rs`, 13 strings) into the panic locations of core's code inlined into taajfs. Without them, it writes the path the release's rlibs record, `/rustc/0ef1bc386…/library/…`, as TheTaaJ's rustc does. MaK-WSL found it, and showed that the host with one more `--remap-path-prefix` writes TheTaaJ's rlib byte for byte. `rustc-test.sh` now maps `$SYSROOT/lib/rustlib/src/rust` to `/rustc/COMMIT` (the commit from `rustc -vV`); here, without rust-src, the host's rlib is unchanged (2340404 bytes, the same SHA-256).

## The fix

- `ports/llvm`'s two files are upstream's again, copied from LLVM 23.1.5's source. `ports/llvm/llvm` now differs from upstream in the four files TheTaaJ changed (J14) and no others.
- The `X86ModRMFilters.h` part of `llvm-taaj.patch` is gone. It was never TheTaaJ's change. The patch applied to upstream gives `ports/llvm`'s four files byte for byte.
- `merge-item.py` numbers nothing under `ports/` and no `.patch` or `.diff`. This is boot-4's change, taken here word for word so the fix can merge first; boot-4 has the same lines.
- `rustc-test.sh` (TheKernel): the host maps rust-src's path back to the release's, as above.

## How I checked it

- `diff` of `ports/llvm`'s two files with LLVM 23.1.5's source: the same.
- `llvm-taaj.patch`, dry run and real, on upstream's `llvm/include` and `llvm/lib`: it applies, and the four files equal `ports/llvm`'s.
- The merge commits that numbered a journal entry, back to the first: these three files are the only ones under `ports/` they touched.
- The host's taajfs with the new remap, without rust-src: the same bytes as before (SHA-256 `ef936422b811…`). With rust-src, MaK-WSL's: TheTaaJ's rlib byte for byte.
- The night test rebuilds TheTaaJ's LLVM and rustc (their inputs changed) and runs all the tests.

## What I learned

A placeholder in code we copy from elsewhere is not ours to fill. And a patch made by comparing with a copy is only as right as the copy: the copy had been damaged at its own merge, and the patch carried the damage along as if it were a change.

## Testing note

Automated: the night test (`llvm64-test`, `clang64-test`, `rustc64-test` among the rest).
