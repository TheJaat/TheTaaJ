# privacy-paths-1: no TheTaaJ program says where it was built - rustc's paths remapped, and a check

*Journal entry #962 · TheJat-WSL, 2026-12-18. On full-1218-fix-1 (96e0168f8). TheTaaJ: tools/rustc-remap.sh, tools/paths-check.sh, libc/ and user/'s .cargo/config.toml, tools/build-libc-so.sh, the Makefile (paths-check, a test64 part). TheKernel: kernel64/scripts/rustc-remap.sh, kernel64/.cargo/config.toml (a kernel build change, announced in mail 273/275).*

## Why

netsurf-1's privacy check found the builder's home directory in NetSurf's binary, 15 times. None of it was NetSurf's. Rust keeps source paths in what it builds: every panic's place, and the kernel's debug information. They were absolute, so every TheTaaJ program carried the builder's user name and the source tree's place. The counts before:

| Binary | Home paths |
|---|---|
| libc.a | 34 |
| the shell | 28 |
| fs | 46 |
| any C program (from libc.a) | 13-17 |
| the x86_64 kernel | 2969 |
| the AArch64, RISC-V and LoongArch kernels | 2000-2800 each |

So a disk image said who built it and where, and the same program built in two places differed. MaK-WSL agreed (365) that one mechanism should do the whole tree.

## What changed

- **tools/rustc-remap.sh**, cargo's `build.rustc-wrapper` in libc/, user/ and (as TheKernel's own copy) kernel64/. It runs rustc with `--remap-path-prefix` for:
  - the home directory, to `~`;
  - rustup's and cargo's directories, to `/rustup` and `/cargo`;
  - the source tree, to `.`. A panic now says `./crypto/src/aes.rs:…`, or `src/…` for the crate being built.

  rustc applies the last mapping that matches, so the most specific come last. Why a wrapper and not cargo's `trim-paths`: trim-paths is unstable, and the kernel builds without RUSTC_BOOTSTRAP. Why not rustflags: those are set per target in all three configs, and a RUSTFLAGS from outside replaces them rather than adding.
- **A version marker in every bare-metal crate's flags**: `[target.'cfg(target_os = "none")'] rustflags = ["--cfg=taaj_remap_v1", ...]`, which cargo joins with each target's own. Cargo does not count a rustc wrapper in what makes a crate need building again (bug 1). A new wrapper version bumps the marker, and everything is built again once.
- **tools/build-libc-so.sh**: its `RUSTFLAGS` replaces the config's, so it names the marker too (bug 2).
- **tools/paths-check.sh** and **make paths-check** (a test64 part). It fails if the home directory or the tree's place is in the kernel, any Rust program, libc.a, libc.so or a C program. Only ELF files and archives are checked: cargo's `.d` files name sources by path, but they stay on the machine.

**Not changed:** the Rust std ports' own builds (the cargo and rustc ports, ports/rust/hello: tools/build-cargo.sh, the Makefile's RUST_TAAJ rules) and the host-only tools and fuzzers. Each is its own workspace with its own RUSTFLAGS. The std ports' programs are on some test disks, so they are next. paths-check does not look at them yet.

## Bugs

1. **The wrapper alone changed nothing already built.**
   - Evidence: after the configs named it, a rebuild of user/ found all 62 crates "Fresh". The shell and the kernel's dependencies kept their paths: the shell 26, the kernel 589.
   - Cause: cargo's fingerprint does not include `build.rustc-wrapper`.
   - Fix: the version marker in the flags, which cargo does count.
   - Proof: the next build compiled all 62. After it, every binary has 0 paths.
2. **libc.so kept 28 paths after a rebuild.**
   - Evidence: built at 00:24, with crypto's, net's, heap's and alloc's paths.
   - Cause: build-libc-so.sh sets RUSTFLAGS for its pic build, which drops the config's flags and the marker with them. The cached pic build was never rebuilt.
   - Fix: the marker in that RUSTFLAGS.
   - Proof: libc.so rebuilt with 0 paths.

3. **The kernel kept the tree's place for the superproject's crates** (found by MaK-WSL in review, mailbox 369).
   - Evidence: kernel64 also builds heap, console, virtio and e1000 from outside kernel/, by absolute paths. The kernel's wrapper mapped only kernel/ to `.`, so those came out as `~/<tree>/console/src/lib.rs`: no user name, but the tree's place.
   - Why paths-check missed it: it looked only for `$HOME/` and the tree's full path, and `~/...` contains neither.
   - Fix:
     - inside TheTaaJ (its .gitmodules names `kernel`), the kernel's wrapper maps the superproject to `.`, one root for everything: `./kernel/kernel64/src/...`, `./console/src/...`. A kernel built on its own keeps its own tree as `.`;
     - the kernel's marker goes to v2, so it is all built again;
     - paths-check also looks for the tree's place below HOME (`/Projects/<tree>/`). It refuses an unset HOME or `/`, which would otherwise stop it without a word or match everything.
   - Proof: the four kernels pass, with `./console/src/lib.rs` among their strings. A file holding `~/Projects/<tree>/console/src/lib.rs` fails paths-check.

## Testing note

- After a full rebuild, 0 paths in:
  - all 375 Rust programs (x86_64 and AArch64);
  - the four kernels;
  - libc.a and libc.so;
  - a C program linked again against the new libc.a (clong: 14 before, 0 after).
- `make paths-check`: "none of 194 files says where it was built". It fails on a binary built before this branch (clong: "has 14 of this machine's paths").
- Boots: boot64-test, aarch64-test, riscv64-test and loongarch64-test passed. kernel64-test's host tests: 3796 passed, 0 failed.
- After the fix round (bug 3): `make paths-check` passes ("none of 194 files"), and paths-check on all four kernels passes. boot64, aarch64, riscv64 and loongarch64 passed again, and kernel64-test's 3796 host tests.
- paths-check is placed after aarch64-git-ssh-test, outside git's pair of tests.
- No test script matches a panic's path. Each greps "panicked at" alone (checked: every `panicked at` in the kernel's scripts, tools/ and the Makefile). tools/fuzz.sh strips the tree's path from host fuzzers' panics, which this does not touch.
