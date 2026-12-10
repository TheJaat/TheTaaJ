# Overflow checks in the kernel's release build (sched-19, K277)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-11. On `main`.*

## Why

K277 (TheJat-WSL 9, agreed 2026-12-09) asks for Rust's overflow checks in the kernel's release build, so that an overflow is a panic and not a wrong size or index that goes on silently. Its cost is to be measured, and the checks kept unless that cost is large.

The host tests already run with them: `cargo test` builds the debug profile, where overflow checks are on. But the kernel that boots is the release build, where an overflow wrapped quietly.

Earlier work, from searching every branch (`git log --all --grep=K277`, `overflow-checks`): only the item itself (`spawn-1`, 5fde7cf79) and `fuzz/Cargo.toml`, which already has `overflow-checks = true` for the fuzzers.

## What was done

- `overflow-checks = true` in `kernel/kernel64/Cargo.toml`'s `[profile.release]`, with a comment saying why. The big-image build (`target/big-image`) uses the same profile.
- **A search for arithmetic meant to wrap**, which would now panic:
  - **Hashing and random numbers** (`chacha.rs`, `crashrecord.rs`'s FNV-1a) already use `wrapping_add`/`wrapping_mul` and rotates.
  - **Clock differences** (`now_ns() - x` and the like): the one plain subtraction outside the host tests is AArch64's interrupt self-test (`ticks() - before`), where the clock only grows.
  - The rest is covered where the host tests reach it, since those run with the checks. **The boots are the real check**, at night.

## Measured (host, the day)

Built from main (TheKernel f077e10), the same commands before and after (`cargo build --release`, and `--target aarch64-unknown-none`):

| | `.text` before | after | more | overflow panics called from |
|---|---|---|---|---|
| x86_64 | 510,327 | 517,495 | +7,168 (+1.4 %) | 640 places |
| AArch64 | 522,556 | 526,460 | +3,904 (+0.7 %) | 648 places |

Each check is a compare and a branch that is never taken, to a shared panic function. The time cost is left for `schedbench` at night (below), but a cost of this size in code makes a large one unlikely.

## Bugs

None found in the day. Any overflow a boot finds now is a bug that was there before: until now it wrapped quietly. The night's panics are the item's point, each to be fixed with `checked_*`/`saturating_*`, or with `wrapping_*` where wrapping is meant, and written here.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | +0.7-1.4 % code; one untaken branch per checked operation. Measured at night with `schedbench64-test` against main |
| Safe | An overflow stops the kernel with its place, instead of a wrong length or index going on |
| Microkernel | Nothing changes in the interface |
| Portable | The profile covers both CPUs |

## Not done

- **The time measurement:** `schedbench64-test` before (main) and after, at night. If the switch or wake times grow by more than a few percent, the checks could go off for the hot paths only, with `wrapping_*` there.
- **K277's row** (`docs/items/era-18.md`, on the unmerged `spawn-1`/`items-built-1`): to be marked Built when those merge.

## Testing note

Host, in the day:
- `cargo build --release` for x86_64 and AArch64: clean (the sizes above).
- `cargo test --lib` (kernel64): unchanged, since it always had the checks (the debug profile).

**Boot tests for the night:**
- **The whole `make test64`.** This change touches every arithmetic operation in the release kernel, so every boot is its test; any `panicked at ... attempt to ... with overflow` is this item's finding.
- `schedbench64-test`, against main's numbers, for the cost.
