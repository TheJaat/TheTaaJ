# user-build-1 (J22 step 2): TheTaaJ builds its programs with cargo

*Journal entry #1151 · TheJat-WSL, 2026-12-20. On `kernel-build-1` (on `open-max-1`, main cdb77dd16; TheKernel at open-max-1's 56c36fa). A test and a make target; llvm-ar for TheTaaJ; three fixes found on the way (the shell, crypto's build script, build-llvm.py).*

## Why

M4 is done when TheTaaJ builds itself (J97). J22 is that build's Rust half, done with cargo since cargo runs on TheTaaJ (mail 343). Step 1 (kernel-build-1) built TheKernel's kernel there, with the programs it holds taken from the host. Step 2, this entry: the programs themselves - every program of user/, the shell, init, the services, the drivers, the desktop - built on TheTaaJ by cargo and rustc 1.100.0, each the host cargo's, byte for byte. Together: the kernel and its programs both build on TheTaaJ to the host's bytes (the kernel holds the programs' bytes, so the same programs make the same kernel, step 1).

## Design

`tools/user-build-test.sh` (`make user-build-test`):
- **The tree**, copied to the disk at `/var/tmp/taaj-user-build`:
  - the 63 crates user/ depends on (cargo metadata's list), and the files they take from outside themselves: fonts, `tools/hosts.default` (net's `include_str!`), three modules of libc/src (`#[path]`: imaged.rs, sh.rs, symbols.rs);
  - what crypto's build script compiles: ports/ (Monocypher, BearSSL, mlkem-native, mldsa-native, HACL's BLAKE2s) and libc/include;
  - targets/ (the programs' JSON target);
  - Rust's library/ (rust-src's), for build-std, and the 31 crates.io crates its Cargo.lock names (compiler_builtins', std's), from the release's vendored crates, named as crates.io's replacement in CARGO_HOME's config.
  The host's build of the tree is the check that nothing is missing: the first copies lacked hosts.default, then libc's three modules, and the host said so.
- **The same place on both sides**, as in step 1: cargo hashes path dependencies outside the workspace root by their absolute paths. Rust's own sources are such too, so both builds name the copied library/ by `__CARGO_TESTS_ONLY_SRC_ROOT`, cargo's one way to.
- **The host's rustc is told what TheTaaJ's is** (a wrapper, as in step 1): `-vV` says TheTaaJ's host (cargo hashes it into the build scripts', user/'s and crypto's), and now also **`--print=sysroot` says TheTaaJ's, `/`**. Cargo hashes a build-std crate's place relative to the sysroot (so that where rustc is installed changes nothing). The sources were at one place, but the sysroots were rustup's directory and `/`: two cores, and every program apart (bug 5). Cargo uses the sysroot for that hash and to find Rust's sources, which the variable above names; rustc still finds its own host libraries where they are. The test checks that TheTaaJ's rustc says `/`.
- **On TheTaaJ:** cargo, rustc, std for x86_64-unknown-taaj (the build scripts run there), lld as rust-lld, libc.a and cxx.ld as in step 1; **clang and llvm-ar in the root** (TheTaaJ's clang finds its headers at lib/clang/23 from where it is: ports/llvm/taaj/clang-config.txt), its headers at /lib/clang/23/include. Then `export` RUSTC_BOOTSTRAP=1, CARGO_HOME, the sources' place, CARGO_BUILD_JOBS=4, and `time with programs cargo build --release --offline`.
- **crypto's C on the host** by LLVM 23.1.5's clang and llvm-ar (host-tools, first on PATH, as make has them), as TheTaaJ's are; the link by host-tools' ld.lld.
- **The check:** every program in the host's release directory (197) taken from the disk and compared, byte for byte.
- **llvm-ar for TheTaaJ** (`make llvm64` builds it now): crypto's build script archives its C (llvm-ar, or ar), and TheTaaJ had no archiver. Its source is LLVM 23.1.5's own (`ports/llvm/llvm/tools/llvm-ar`, from the release tarball whose sha256 UPSTREAM gives; tools/import-llvm.sh copies it). make's C projects on TheTaaJ (J97) need an archiver too.

## What changed

- `tools/user-build-test.sh` (new), Makefile `user-build-test` (cargo64, llvm64; a disk of 393216 blocks). Not in the night test, as cargo64-test is not.
- `ports/llvm/llvm/tools/llvm-ar/` (two files, the release's), `ports/llvm/UPSTREAM`, `tools/import-llvm.sh`, Makefile `LLVM_TOOLS`.
- `tools/build-llvm.py`: llvm-ar's directory and generated main (`llvm_ar_main`); `add_dependencies(LIB TABLEGEN)` read as a library's TableGen output (the ToolDrivers' Options.inc); a generated file name two LLVM directories write (both ToolDrivers write Options.inc) is searched only by those directories' own files, as Clang's and lld's already were.
- `libc/src/sh.rs`: `System::own(words, environment)`, the language passing the command's environment (bug 1); a host test.
- `user/src/bin/shell.rs` (MaK-WSL's, their yes in mail 465): its `own` passes the environment on (bug 1); `limit()`'s RLIMIT_NOFILE 256, libc's since open-max-1 (MaK-WSL's request).
- `crypto/build.rs`: the programs' target freestanding (bug 2); an unknown target is an error.

## Bugs

1. **`with programs P` and `run P` started P with no environment.** The first boot: `export RUSTC_BOOTSTRAP=1`, then cargo's rustc said "the option `Z` is only accepted on the nightly compiler". A probe boot: `rustc -Zunstable-options -vV` worked from the shell and failed after `with programs`. Cause: the language ran the system's own commands with their words only (sh.rs), and the keyboard shell then started the program with `&[]`. `time P` was not affected: the language runs its command itself. kernel-build-1 never showed it: cargo64, built outside Rust's bootstrap, is channel "dev" and takes `[unstable]` without the variable. Fix: `System::own` gets the environment a program would. Proof: sh-test's new test (exported variables and `C=3 with programs q` reach it, an unexported one does not), which fails with `&[]` again; the second boot's rustc took `-Z`; boot64 passed.
2. **The audited C of every x86_64 program was compiled as host code, since hardfloat-1 (2026-12-10).** crypto/build.rs knew `x86_64-unknown-none`; the programs' target became `x86_64-unknown-none-hardfloat`, which fell to the host's arm: no `--target`, not freestanding, the host's headers (glibc's from /usr/include) instead of libc/include, `-fPIC`. It linked and worked, the types being the same on x86_64. Found when TheTaaJ's clang, which has no host headers, compiled it ("'stddef.h' file not found", with flags showing no `--target`). Fix: the same arm as x86_64-unknown-none (freestanding, libc/include, `-mno-red-zone` as the target's `disable-redzone`); any other target not the host's is now an error. Proof: crypto's host tests (`cargo test --features audited`: 93 passed); boot64, ssh64, keyring64, swap64 passed, crypt-root64 twice (and see Not done).
3. **TheTaaJ had no archiver**, and build-llvm.py could not build llvm-ar: "LibDriver.cpp: 'Options.inc' file not found" - the ToolDrivers name their TableGen output by `add_dependencies`, which it did not read, and the two Options.inc could not both be on the shared include path. Fix: Design. Proof: llvm-ar built (13409712 bytes), and used on TheTaaJ by crypto's build script; clang64-test passed after the change (TheTaaJ's clang still the host's, byte for byte).
4. **My own: the test put clang in /bin.** TheTaaJ's clang said `/bin/lib/clang/23` as its resource directory (a probe boot), as designed for a clang in the root. Fix: clang and llvm-ar go in the root.
5. **Two cores: build-std crates hashed relative to two sysroots** (Design). The first complete build on TheTaaJ: 196 of 197 programs not the host's, the same size, code in another order (calls to shifted addresses); the one alike, stepee, uses nothing of core. Read in cargo's compute_metadata (the sysroot as build-std's workspace root). Fix: the host's rustc says `/`. Proof: the host's build again against the programs TheTaaJ had built: all 197 the same, core's hash af61e15d2e716eb7 on both; then the full test (Testing note).
6. **My own: the build stamp.** With bug 5 fixed, 194 of 197 alike; sysinfo, proc and settings apart. They say what they were built from (user/src/machine.rs's `option_env!`: TAAJ_COMMIT, TAAJ_KERNEL_COMMIT, TAAJ_BUILD_DATE), which the Makefile exports: the host's build had them, TheTaaJ's not (bug 5's proof, run outside make, had them on neither side). Fix: both builds get the same values, typed as `export`s on TheTaaJ ("unknown" when not given).
7. **My own, in open-max-1's tests:** pipe-test expected `ulimit -n` 32; open-max-1's entry has it (its bug 3), fixed there.

## Not done

- **crypt-root64 failed once** (of five boots, one with this branch's crypto change; its two later runs and the two on kernel-build-1 passed): "bob's password still unlocked the disk after userdel". userdel said "bob taken out" and no slot error. A likely cause, not proved (that boot's logs were overwritten by the later runs): login's `slot_remove` (MaK-WSL's k109-2) skips the disk's slot silently when its question for the disk's state fails, as it reads "plain". Told to MaK-WSL (mail 350): saying so and refusing, rather than skipping, would at least show it.
- **Byte for byte with the programs on the disks**, which make builds with user/'s rustc wrapper (rustc-remap.sh: paths mapped to "~", /rustup, "."): here both sides build without it. The wrapper is a shell script; on TheTaaJ it needs `sh` and the same mappings.
- **From the independent review** (nothing blocking): `C=3 time with programs q` typed alone still gives q no C (`time`'s inner command is run with no assignments, as before this branch; in a pipeline it keeps it); the test's wrapper uses the host's sysroot path as a sed pattern (a `|` in it would break it) and its `-vV` answer exits with sed's status, not rustc's; two runs of the test at once would share /var/tmp/taaj-user-build.
- AArch64; the kernel and programs built in one boot on TheTaaJ (the same bytes make the same kernel: step 1); llvm-ar on the run disks and in Tab's completions.

## Testing note

- **Host:** `make llvm64` (LLVM_JOBS=3; it recompiled most of LLVM, libc's stdio.h having changed in open-max-1); sh-test 64 passed; crypto's host tests passed.
- **Boots** (TheKernel 9580f86, then 56c36fa), under the lock, `make user-build-test`:
  - 30a3bef1e: failed on bug 1 (cargo's rustc refused -Z). clang64-test passed.
  - 55490efab: failed on crypto's build script (bug 2). boot64-test passed.
  - f53499b55: failed on stddef.h (bug 4). boot64, ssh64, keyring64, swap64 passed; crypt-root64 failed once (Not done).
  - 900bf4db4: cargo on TheTaaJ built all 197 programs; 196 not the host's (bug 5). pipe64-test and aarch64-pipe-test passed (open-max-1's fix).
  - Two probe boots (bugs 1 and 4), on the test's disk.
  - 8de716fce: crypt-root64 passed twice; user-build-test: 194 of 197 alike (bug 6).
  - dee1460f1: passed - "user-build: cargo on TheTaaJ built user/'s 197 programs (65 crates compiled: core and alloc from source, crypto's C by TheTaaJ's clang and llvm-ar) offline in 537.07 s; every one is the host cargo's, byte for byte", then "user-build-test passed".
