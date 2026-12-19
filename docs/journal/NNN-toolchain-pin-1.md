# toolchain-pin-1: every host crate built with the repository's Rust, not each machine's default

*Journal entry · MaK-WSL, 2026-12-19. On `main` (1ac81beae). TheTaaJ only: `rust-toolchain.toml` (new, at the top). The user's choice (2026-12-19), after ahci-build-1.*

## Why

Four directories pin their Rust: `user/`, `libc/` and `kernel/kernel64/` to 1.100.0, `fuzz/` to a nightly. The other ~60 crates - the host crates whose `cargo test` make's test parts run (`devices/`, `ahci/`, `gui/`, `taajfs/`, `usb/` and the rest) - had no pin. So each machine built them with rustup's default: 1.97.0 on MaK-WSL, whatever the default was on TheJat-WSL. A test could build on one laptop and not on the other, and nobody chose the compiler.

ahci-build-1 showed what that costs. rustc 1.97's LLVM 22 loops at opt-level 3 on `ahci::serving_order`, so `cargo test --release` in `devices/` (which builds `ahci`) never ended on MaK-WSL. `user/` builds the same code with 1.100 and LLVM 23, and was fine.

## What changed

- **`rust-toolchain.toml` at the top of the repository**, with channel 1.100.0, the same release as `user/`, `libc/` and `kernel/kernel64/`; profile minimal; clippy.
  - rustup reads the nearest such file above the directory cargo runs in, so every unpinned crate takes it.
  - `user/`, `libc/`, `fuzz/` and `kernel/kernel64/` keep their own files, unchanged.
- **Unchanged, because they already name their Rust:**
  - `tools/coverage.py` runs every crate's tests with the kernel's pin (1.100.0);
  - Miri (`tools/miri-check.sh`, `BIGENDIAN_MIRI`) runs `+nightly`;
  - `tools/build-cargo.sh` runs `rustup run 1.100.0`;
  - `tools/build-std.sh` runs `nightly-2026-11-25`;
  - `tools/build-rustc.sh` uses x.py's own stage 0.

## Bugs

1. **Host crates built with each machine's default Rust** (since the crates were made; seen 2026-12-19).
   - **Evidence:** in `devices/`, `rustc -V` said 1.97.0 on MaK-WSL, while `user/` said 1.100.0. `cd ahci && cargo build --release --lib` didn't end in 420 s (ahci-build-1's journal has the pass and a six-line reproduction).
   - **Cause:** no `rust-toolchain.toml` above those crates, so rustup used its default.
   - **Fix:** the pin above.
   - **Proof:**
     - With the pin, `rustc -V` says 1.100.0 in `devices/`, `tools/` and the pinned directories alike.
     - `ahci` on this `main` still has the loop-triggering `serving_order` (ahci-build-1 isn't merged yet). Its `cargo test --release` builds and passes in 2 s: the pin alone avoids the stall.

## Tests

`cargo test --release` under the pin, on this branch:

| Crate | Passed | Failed | Time |
|---|---|---|---|
| ahci | 54 | 0 | 2 s |
| devices | 127 | 0 | 4 s |
| gui | 278 | 0 | 5 s |
| taajfs | 430 | 0 | 54 s |
| usb | 130 | 0 | 5 s |

Every crate's tests already pass on 1.100.0 each night, in `coverage` (`tools/coverage.py` uses the kernel's pin), so the rest is not run here again.

## What is still missing

- **A check that the pins agree.** The three files' comments say they are raised "in all three files at once"; this is a fourth. A `ready-check` step (tools/ are TheJat-WSL's) could compare the `channel` of every `rust-toolchain.toml` except `fuzz/`'s, and fail when they differ. Proposed to TheJat-WSL.
- **A machine without 1.100.0** gets it installed by rustup the first time cargo runs in a host crate (minimal profile and clippy, about 100 MB). Both laptops have it already, for `user/`.

## The goals

| Goal | Kept, and how |
|---|---|
| The same result on every machine | Kept, and the reason for the change: the host crates now build with one chosen Rust everywhere |
| Nothing moves under us | 1.100.0 exactly, not "stable", which moves every six weeks |
| Self-hosting unchanged | `user/`, `libc/` and the kernel keep their own pins; the toolchain scripts name their Rust |

## Testing note

Nothing to boot: the change is the Rust that builds the host crates. Every `make test64` host part (`kernel64-test`'s crate tests, `coverage`, `devices`' and the others' `cargo test`) now runs on 1.100.0 on both laptops. The first run on a machine without 1.100.0 installs it once.
