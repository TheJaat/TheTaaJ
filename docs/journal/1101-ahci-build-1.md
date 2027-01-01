# ahci-build-1: `ahci`'s standalone release build no longer hangs in LLVM 22 - serving_order fills its list in one pass

*Journal entry #1101 · MaK-WSL, 2026-12-19. On main (9365f7a59). TheTaaJ: ahci/src/lib.rs. TheKernel unchanged.*

## Why

`cd ahci && cargo build --release --lib` did not finish in 7 minutes. rustc sat at 99% CPU on the `ahci` crate. `cd devices && cargo test --release` hung the same way, because it builds `ahci` at opt-level 3. A debug build took about a second. The real build (user/, opt-level "s", LTO, one codegen unit, rustc 1.100) was fine.

The standalone crates have no `rust-toolchain.toml`, so they build with the machine's default rustc. On MaK-WSL that is 1.97.0, which uses LLVM 22.1.6. The repository's pinned 1.100.0 uses LLVM 23.1.5.

## What changed (TheTaaJ)

- `ahci::serving_order` puts the ports in their order in a single pass: the `first`th found goes to place 0, and the others go after it in port order. Before, it filled the array in port order with `zip` and `filter`, then called `order[..=first].rotate_right(1)`. The result is the same. A comment in the function says why it is written this way.

## Bugs

1. **rustc 1.97 (LLVM 22) never finished compiling `serving_order` at opt-level 3.**
   - **Evidence:** `-C llvm-args=-opt-bisect-limit=-1` prints each LLVM pass as it starts. The last line, before the run was stopped at 180 s, was `BISECT: running pass (3161) loop-idiom on loop %<unnamed loop> in function _RNvCsbArY7iTBdv1_4ahci13serving_order`. All of rustc's own passes (`-Z time-passes`) had finished in milliseconds.
   - **Minimal reproduction:** the zip-and-filter fill and the rotate are enough. This file, built with `rustc --crate-type lib -C opt-level=3 --emit=obj`:

     ```rust
     pub fn f(found: u32, first: usize) -> [usize; 32] {
         let mut order = [0; 32];
         for (place, n) in order.iter_mut().zip((0..32).filter(|n| found & 1 << n != 0)) { *place = n; }
         if first < 32 { order[..=first].rotate_right(1); }
         order
     }
     ```

     | rustc (LLVM) | opt-level | time |
     |---|---|---|
     | 1.97.0 (22.1.6) | 3 | did not finish in 30 s |
     | 1.97.0 (22.1.6) | 2, s, 1 | 0.14 s |
     | 1.100.0 (23.1.5) | 3 | 0.11 s |
     | stable, nightly, nightly-2026-11-25 (23.1.x) | 3 | 0.3 s |

     The rotate alone, on an array passed in, compiles at once (0.04 s). So does the fill alone. The hang needs both.
   - **Cause:** a bug in LLVM 22's loop-idiom pass, fixed by LLVM 23. It is not a large function and not a large unrolled loop.
   - **Introduced by:** cf6559124 (sata-disks-1, 2026-12-14), which added `serving_order`. Its parent's `ahci` builds at opt-level 3 in 0.23 s. Unchanged `origin/main` did not finish in 420 s (stopped by `timeout`).
   - **Fix:** the one-pass fill described above. There is no rotate after the fill, so the loop-idiom pattern is gone.
   - **Proof:** with rustc 1.97 at opt-level 3, the standalone `cargo build --release --lib` takes 0.22 s (before: more than 420 s). The same one-pass function compiled alone takes 0.06 s. `any_of_the_disks_can_be_the_first` still passes; it checks the first, middle and last disk chosen, a disk that is not there, and all 32 ports with the last one chosen.

## Tests

- `cd ahci && cargo test --release`: 54 passed (built in 1.6 s; before, it did not finish). `cargo test` (debug): 54 passed.
- `cd devices && cargo test --release`: 104 passed, 3.5 s in all (before, it hung on `ahci`).
- `cd user && RUSTC_BOOTSTRAP=1 cargo check --release --bin ahci`: clean, no warnings. `cd ahci && cargo clippy --release`: no warnings.

## What is still missing

- The standalone crates still build with whatever rustc the machine has by default. Other code could trip LLVM 22 in the same way. Pinning them to 1.100.0 (a `rust-toolchain.toml` each, or the machine's default changed) would avoid that whole class of problem. Doing so is the user's call, so this entry does not change it.

## The goals

- **Development speed:** host tests at opt-level 3 (`cargo test --release` in ahci and devices) finish in seconds again, not never.
- **Robustness:** the driver's behaviour is unchanged. The function gives the same order, as its existing test shows.

## Testing note

- No boot needed: only the host build changed. `ahci` release build 0.22 s (was more than 420 s). `ahci` `cargo test --release` 54/54. `devices` `cargo test --release` 104/104 in 3.5 s. user/'s `cargo check --release --bin ahci` is clean.
