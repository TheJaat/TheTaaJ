# K265: big tools' start measured again - clang 13 s to 0.73 s on AArch64 (big-tools-1, measured, no code)

*Journal entry #1171 · MaK-WSL/sched, the night of 2026-12-17 to 18 (the night list's item 16). On `full-1218` (939df9ff0, TheKernel c7a82d2), LLVM 23.1.5 for TheTaaJ (llvm-23). K265's row said: "`ld.lld --version` 7.6 s and clang 13 s on AArch64, loading at ~6 MB/s (entry 76's notes)", to be measured again after K212's prepared images and faster file reads.*

## How it was measured

A throw-away clang-test (TheKernel scratch commit eb1093a, never pushed) runs, before its own steps, `time with readonly clang --version` twice and `time with readonly ld.lld --version` twice. The first of each reads the file from the disk; the second finds it in TaajFS's cache (cache-data-2). `aarch64-clang-test` and `clang64-test` on this machine: KVM for the PC, TCG for AArch64, 2 CPUs each. The shell's `time` says how long the command took and how long the CPUs worked.

Both runs then failed clang-test's own count: it wants seven `"clang" exited with code 0` lines, and the two timed runs made nine. That is the scratch commit's, not TheTaaJ's: every other check before the count passed.

## Measured

| | file | first run | second run | entry 76 (2026-11) |
|---|---|---|---|---|
| AArch64 `clang --version` | 80.9 MB | 0.73 s (CPUs 0.56 s) | 0.80 s (0.61 s) | 13 s |
| AArch64 `ld.lld --version` | 48.4 MB | 0.52 s (0.37 s) | 0.51 s (0.38 s) | 7.6 s |
| PC `clang --version` | 89.1 MB | 0.14 s (0.05 s) | 0.12 s (0.08 s) | 12.6 s (entry 80, before its fixes); 0.78 s after |
| PC `ld.lld --version` | 53.1 MB | 0.08 s (0.03 s) | 0.08 s (0.05 s) | - |

The same boots, clang-test's own timed steps: on AArch64, eleven C programs compiled in 18.28 s and one in 4.07 s; on the PC, 1.27 s and 0.17 s.

## What it says

- **The whole file is still read at each start, only much faster.** libc's start reads the program into a memory object with READ_INTO (`spawn.rs`'s `start`; anything up to `abi::PROGRAM_IMAGE_MAX`, 512 MiB). So 80.9 MB in 0.73 s is at least 110 MB/s on AArch64 under TCG, and 89.1 MB in 0.12-0.14 s is 650-740 MB/s on the PC. That is about the rate spawn-8 found for a small program from TaajFS's cache (about 1 GB/s). Entry 76's ~6 MB/s was the read path of its day, before READ_INTO and fast-tests (entry 80).
- **First and second runs are alike.** The disk image is in the host's page cache, and TaajFS's cache keeps a bounded share only, so the second run gains little. On AArch64 the CPUs' 0.56-0.61 s is most of the time: emulated work, the copy included.
- **The next gain is not reading the whole file**: map the program's pages from the file service when touched, as K212 step 3's prepared image would for a big tool. That and the read path's own speed (spawn-8, TheJat-WSL's) are what is left.
- K265's "Done when" is open to judgement: it asked for fast, not for a number. Against Linux natively, clang's `--version` is about 0.02 s. The PC's 0.12-0.14 s here is under KVM, with the start path's fixed costs (spawn-8) included.

## What is still missing

- A link's time (`ld.lld @ldflags ...`), not `time`d in clang-test. Entry 80's 1.2 s link would be worth measuring the same way.
- The row's numbers in `docs/items` and `docs/lanes.md` are updated by this entry's note only; whether K265 is done is the user's call.

## Bugs

None: no code changed.

## Testing note

No code changed. To measure again, put the four `time with readonly ...` steps (TheKernel scratch eb1093a, not pushed) before clang-test's first step. The two runs then fail its seven-jobs count, as expected. The `took ...` lines in `build/clang64.log` and `build/aarch64/clang.log`, after each `TheTaaJ clang version` or `TheTaaJ LLD` line, are the numbers.
