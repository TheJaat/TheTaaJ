# rustc and cargo on AArch64 TheTaaJ (rustc-aarch64-1)

*Journal entry #NNN · rustc-aarch64-1, written on TheJat-WSL, 2026-12-12. From cargo-2's Not done; stacked on cargo-2, in the `ci` lane. Repos: TheTaaJ and TheKernel (the boot tests).*

## Why

rustc (J21, entry 347) and cargo (cargo-1, cargo-2) ran on TheTaaJ for x86_64 only. `tools/build-rustc.sh` knew one host target, and the same went for `tools/build-cargo.sh`. TheTaaJ runs on AArch64 too, and Rust programs already build for it there (std-1's `aarch64-std-test`, from the host). Now rustc and cargo run on AArch64 TheTaaJ as well. They compile and link a project with a vendored dependency there, rebuild it incrementally, and run its tests.

## What it is

**`tools/build-rustc.sh aarch64`** (`make rustc-aarch64`): the same release, patches and tree as x86_64. Only what is the CPU's own is per target:
- **a.** std for `aarch64-unknown-taaj`, built by the stage 1 compiler that both share (the host's LLVM, Rust's fork, is built once);
- **b.** rustc's LLVM libraries for AArch64 TheTaaJ, from the fork, by `tools/build-llvm.py aarch64`, with the Makefile's AArch64 LLVM flags (`TAAJ_A64_LLVM_CXXFLAGS`: no `-mno-red-zone`, `build/cxx/aarch64`'s libc++ headers), laid out in `build/aarch64-unknown-taaj/llvm`;
- **c.** `taaj-lib/aarch64`: `build/c-aarch64/libc.a`, `build/cxx/aarch64/libc++.a`, its libunwind, and `user/cxx.ld`;
- **d.** the stage 2 compiler for `aarch64-unknown-taaj`: `build/aarch64-unknown-taaj/stage2/bin/rustc`, 176 MB, a static AArch64 program.

The tree now gets C and C++ wrappers for both CPUs (`ports/rustc/aarch64-taaj-cc.in`, `aarch64-taaj-c++.in`, beside x86_64's) and an `llvm-config-aarch64`. `ports/rustc/bootstrap.toml` has a `[target.aarch64-unknown-taaj]` like x86_64's. The target itself was already in rustc (`aarch64_unknown_taaj.rs`, rustc-1: 4 KiB pages as a link argument, NEON, stack probes), and so was std's TheTaaJ, which is the same code on both CPUs. Nothing in the compiler's patch changed.

**`tools/build-cargo.sh OUT aarch64`** (`make cargo-aarch64`): cargo cross-compiled for `aarch64-unknown-taaj` with the AArch64 C library, libc++ and wrappers. cargo's own patch has nothing x86_64 in it.

**The tests**, the x86_64 ones with `ARCH=aarch64` (`scripts/rustc-test.sh`, `scripts/cargo-test.sh`):
- **`aarch64-rustc-test`:** rustc on AArch64 TheTaaJ says the host's `rustc -vV` (with `host: aarch64-unknown-taaj`), and compiles taajfs for `x86_64-unknown-none`. The rlib must be the host's rustc's, byte for byte, as on x86_64: what rustc writes does not depend on the CPU it runs on.
- **`aarch64-cargo-test`:** cargo64-test there. hello with itoa from `vendor/`, built, run, built again with nothing to do; an edit, then an incremental rebuild of hello alone with the same output; the same edit without incremental; `cargo test`. rustc's session must be finished beside its lock, and no lock refused.
- AArch64 boots under TCG (emulated), so each command gets up to nine minutes there, not three, and the boot's limit for silence is 900 s. The checks are the same.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where AArch64's rustc is built | The same tree as x86_64's: one release, one host LLVM and stage 1, a std, LLVM and stage 2 for each | A second tree: another 15 GB, and the host's LLVM (an hour) built twice for the same thing |
| What the AArch64 rustc test compiles | taajfs for `x86_64-unknown-none`, as on x86_64 | `aarch64-unknown-none`: the host's rustup has no such target installed. Cross-compiling shows the same thing anyway: rustc's output does not depend on where it runs |
| The incremental speed check under TCG | Kept (`CARGO_A64_SPEED=check`) | Only saying the times (`SPEED=say`, which the script has): under TCG the gap was larger than under KVM (49 s against 2 min 3 s), so the check means as much there |
| Timeouts | Per command, nine minutes under TCG (six `~~` waits, each up to 90 s, which end as soon as the command has run) | One long fixed wait: a silent hang would be found no sooner |
| In the night test | No, as cargo64-test and rustc64-test are not: they need rustc built (an hour each, 15 GB) | |

## Bugs

1. **Each CPU's build took the other's std away.** After `make rustc-aarch64` and then `make rustc64`, `make cargo-aarch64` said "no rustc 1.100.0 with std for aarch64-unknown-taaj". x.py's stage 1 sysroot held std for `x86_64-unknown-taaj` only, and `stage1-std/aarch64-unknown-taaj` was gone too.
   - **Cause:** x.py builds the stage 1 compiler one way for `build library` (step a) and another way for `build compiler/rustc --host X` (step d). Each step recompiles it (`Compiling rustc_target` ... `rustc_driver`, 3.5 minutes, in both logs). Each time the compiler changes, x.py clears every target's std from the stage 1 sysroot, the host's included, and builds again only what that run asks for.
   - **On x86_64 alone** this happened on every build without showing: step d builds x86_64's std again, and the host's.
   - **With two CPUs,** the second build's step a took the first one's std away. A std-only run (step a) after a full one also took the host's std away, so cargo's build scripts didn't build ("can't find crate for `std`", the `x86_64-unknown-linux-gnu` target).
   - **Fix:**
     - build-rustc.sh keeps each target's std (the files its stamp names, and the stamp) in `build/taaj-sysroot/TARGET`, after step d. A new mode, `build-rustc.sh std ARCH`, builds and keeps std alone.
     - Step a builds the host's std along with the target's, so whichever run was last, the host's std is in the sysroot.
     - build-cargo.sh gives the kept std to the target's crates (`--sysroot`). The tests take std from there (`CARGO_STD` in the Makefile).
   - **Proof:** after both CPUs' builds, std-only runs for both, and both cargos built, cargo64-test and aarch64-cargo-test passed one after the other.
2. **`cargo64` before `rustc64` under `make -j4`:** cargo64 has never depended on rustc64 (cargo-1: it doesn't rebuild rustc). Given in one `make -j4` with rustc64, it started first and found no std. That is not a fault in either, so I left it as it is: build rustc first.
3. **A fresh checkout's `make -j4 rustc64` built libc++ before the host's LLVM.** The first build from a fresh checkout stopped with "LLVM 23 for the host is not built: make host-llvm first", while `tools/build-host-llvm.sh` went on beside it and finished.
   - **Cause:** rustc64's prerequisites `cxx64` and `host-llvm` had no order between them, and libc++ (`cxx64`'s make of `$(CXX_X86_DIR)/libc++.a`) is compiled by LLVM 23's clang. Under `-j4` both started at once. The same held for `cxx-aarch64` under rustc-aarch64 and llvm-aarch64, and for llvm64. MaK's night test builds from nothing too, so it would have hit this.
   - **A second gap behind it:** the check and LLVM 23's place first on PATH were decided when make started (`HAVE_HOST_LLVM`, set only if `host-tools/llvm-23.1.5/bin/clang` was there). In a make that built it, both stayed "not built" to the end, so with the order fixed the check would still have failed, and later recipes in the same make (build-rustc.sh) would have found the system's clang.
   - **Fix:**
     - Both libc++ targets have `| host-llvm` (order only: a newer host LLVM does not make libc++ again). `cxx64` and `cxx-aarch64` depend on `host-llvm`, since their own programs are compiled with LLVM 23 too. So cargo64 and cargo-aarch64, which depend on them, come after it as well.
     - LLVM 23's bin is put first on PATH whether it is there yet or not, and `need-host-llvm` looks for its clang when the recipe runs.
     - The siblings: llvm64, llvm-aarch64, rustc64 and rustc-aarch64 already had `host-llvm`. The lld the cargos use comes from llvm64/llvm-aarch64, which have it.
   - **Proof without building LLVM:** `make -n -j4` in a new, empty worktree (no build/, no host-tools/). The unfixed Makefile, rustc64:
     ```
     15:make --no-print-directory build/cxx/x86_64/libc++.a
     16:sh tools/build-host-llvm.sh
     17:[ "" = yes ] || { echo "LLVM 23 for the host is not built: make host-llvm first ..."; exit 1; }
     18:LLVM_AR=/usr/bin/llvm-ar tools/build-cxx.sh x86_64 build/cxx/x86_64 ...
     ```
     libc++'s make comes before the host's LLVM, and its check is already decided (`""`). rustc-aarch64 the same: libc++ at line 18, build-host-llvm.sh at 19. The fixed one, rustc64:
     ```
     15:sh tools/build-host-llvm.sh
     16:make --no-print-directory build/cxx/x86_64/libc++.a
     17:sh tools/build-host-llvm.sh
     18:[ -x ".../host-tools/llvm-23.1.5/bin/clang" ] || { echo "LLVM 23 for the host is not built: ..."; exit 1; }
     19:LLVM_AR=/usr/bin/llvm-ar tools/build-cxx.sh x86_64 build/cxx/x86_64 ...
     ```
     The host's LLVM first (line 17 is the inner make's own `host-llvm`, which finds it done and stops). rustc-aarch64: build-host-llvm.sh at 18, libc++ at 19, check at 21.

## How I checked it

- `make rustc-aarch64`: a new tree (the patches changed its stamp), the host's LLVM and stage 1, std, LLVM for AArch64 TheTaaJ (71 libraries) and the stage 2 compiler, in about two hours with 4 jobs. `file`: "ELF 64-bit LSB executable, ARM aarch64". C: stayed above 61 GB.
- `make rustc64` in the same tree: x86_64's std, LLVM and stage 2 again.
- **`aarch64-rustc-test`** (under TCG): `rustc -vV` the host's, and taajfs compiled for `x86_64-unknown-none` on AArch64 TheTaaJ in 20.33 s (2.51 s on x86_64 under KVM), 2494388 bytes, the host's rustc's byte for byte.
- **`aarch64-cargo-test`**, passed twice (before and after Bugs 1's fix):

  | Run | First build | Nothing to do | Edited (incremental) | Cold (no incremental) | cargo test |
  |---|---|---|---|---|---|
  | 1 | 2 min 26 s | 5.12 s | 48.89 s | 2 min 3 s | 46.67 s |
  | 2 | not kept | not kept | 43.34 s | 1 min 49 s | not kept |

  hello alone compiled after the edit, `hello: 42 is 42` and the same `lots:` number after each build, rustc's session finished beside its lock file, no lock refused, `cargo test` 1 passed.
- **x86_64, with the same scripts:** `rustc64-test` (taajfs in 2.51 s, the host's byte for byte) and `cargo64-test` (9.92 s, then 9.4 s incremental, against 13.3 s and 12.11 s without) passed.
- `boot64-test` and `aarch64-test` (touched-parts always picks them) passed. touched-parts also listed `rustc64-test`, above.
- **The tree's stamp, set by hand:** build-rustc.sh is in its own tree's stamp, so any change to it makes the tree again (two hours). Bugs 1's fix changed only what the script does after the tree is made. I checked that the tree-making part of the script and every other input of the stamp were the same as at the commit this tree was made from, and that the tree's stamp was that commit's. Then I wrote the new script's stamp into the tree rather than build it again. So these runs did not build from zero with the final script: the fresh checkout below did.
- **From a fresh checkout:** a new worktree of d8ce4400e (no build/, no host-tools/, nothing copied), built with `make -j4` one step at a time.
  - The first try stopped at once on Bugs 3 (libc++ beside the host's LLVM, which went on and finished). The rerun found the host's LLVM built and went through:

    | Step | Time | Result |
    |---|---|---|
    | `make rustc64` (Rust's LLVM, stage 1, TheTaaJ's LLVM, stage 2) | 08:34-09:38 | exit 0 |
    | `make rustc-aarch64` | 09:38-10:12 | exit 0 |
    | `make cargo64 cargo-aarch64` | 10:12-10:18 | exit 0 |
    | LLVMs, kernels, programs for the tests | 10:18-10:48 | exit 0 |
    | aarch64-rustc-test | | passed: taajfs in 21.48 s, the host's rlib byte for byte |
    | aarch64-cargo-test | | passed: incremental 43.54 s against 112 s in full |
    | cargo64-test | | passed: incremental 9.78 s against 12.59 s in full |

  - C: went from 67 GB free to 52 GB at its lowest.
  - Bugs 3's fix came after this checkout. In this rerun the host's LLVM was already there, so the race could not happen; the fix is proved by `make -n` above.

## Not done

- **x.py's two ways of building the stage 1 compiler** (Bugs 1): each full build compiles it twice, 3.5 minutes each time. Why the two differ is not found yet. Bugs 1's fix works around it, and doesn't depend on it.
- **rustc's fixed cost per run on TheTaaJ** (cargo-2's Not done), larger under TCG.
- From cargo-1: proc-macros (K216), network sources, and std's `Command` with a changed PATH.

## Testing note

- `make rustc-aarch64` builds AArch64's rustc in `host-tools/rustc-1.100.0` beside x86_64's. Build rustc before cargo: `make rustc64 rustc-aarch64`, then `make cargo64 cargo-aarch64`. `tools/build-rustc.sh std ARCH` brings back one target's std (`build/taaj-sysroot`) on its own. If the tree is new (a changed patch or script remakes it), the host's LLVM and stage 1 come first, about an hour. After that it takes about half an hour more. The tree with both CPUs is about 20 GB.
- `make aarch64-cargo-test` needs `make rustc-aarch64` and `make llvm-aarch64` (for lld). It runs for about ten minutes under TCG.
- `CARGO_A64_SPEED=say` only says the incremental build's time, if a slower machine ever makes the check flaky.
