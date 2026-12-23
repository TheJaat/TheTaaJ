# selfbuild-1 (J97, J25): TheTaaJ's build of its programs, make's way

*Journal entry #1191 · Written on MaK-WSL, 2026-12-22. On `repro-2` (4ce3d802c, on full-m4b; TheKernel 7443fb2, untouched). Step 1 of the plan in `1190-repro-2.md`'s "What is still missing": user-build-1's "not done" - TheTaaJ's cargo builds user/'s programs with the same path mappings as make's build, so that what it builds can be compared with the programs make puts on the disks, not with a build made for the comparison. A development-only day: host builds and host checks; the boot test is prepared for the night (`sh -n`, `make -n`), not run. Files: `tools/rustc-remap-flags.sh`, `tools/user-build-tree.sh`, `tools/user-build-config.sh`, `tools/user-build-sim.sh` (new), `tools/user-build-test.sh`, `tools/rustc-remap.sh` (a comment), `Makefile`.*

## Why

J97 is "TheTaaJ builds itself", and J25 asks that what it builds is the same bytes as what it runs. user-build-1 proved that cargo on TheTaaJ builds every program of user/ byte for byte as the host's cargo does - but both builds were made for the test: the same fixed place, no rustc wrapper on either side, a sysroot told to be "/" with Rust's library somewhere else, and the host told TheTaaJ's host. The programs make puts on the disks and in the kernel are built otherwise: at the checkout's place, by `tools/rustc-remap.sh` (privacy-paths-1: every path rustc writes mapped to "~", /rustup, /cargo or "."), from rustup's sysroot. So nothing said that TheTaaJ could build its own `/bin` again. This step makes TheTaaJ's build the same as make's in every way it can be, and measures what is left.

## Design

- **The mappings as rustflags, not the wrapper.** TheTaaJ cannot run the wrapper: it is a shell script, cargo runs a `rustc-wrapper` as a program, and TheTaaJ runs no `#!` script as one (libc's `imaged` refuses it: `plan(b"#!/bin/sh\n")` is `Refused`). So the copy of the tree TheTaaJ builds carries a cargo configuration (`TREE/.cargo/config.toml`, above user/'s own) whose `[target.x86_64-unknown-none-hardfloat] rustflags` are `--remap-path-prefix` flags written for TheTaaJ's places, each mapped to the name the wrapper gives the same thing here:
  - the tree's place to "." (the wrapper's `$ROOT=.`);
  - Rust's sources, `/lib/rustlib/src/rust` there, to what the wrapper makes of this machine's `SYSROOT/lib/rustlib/src/rust` - `/rustup/toolchains/1.100.0-x86_64-unknown-linux-gnu/lib/rustlib/src/rust`;
  - the library's crates.io crates (vendored there, each as NAME-VERSION) to `/cargo/registry/src/index.crates.io-1949cf8c6b5b557f`, cargo's own place for them (no program carries such a path today; mapped so that none ever differs by it).
  `tools/rustc-remap-flags.sh TREE RUST_SRC [VENDOR]` writes them, by the wrapper's own rules (its four mappings, in its order, the last match winning), and the wrapper's comment points to it: a change to one is a change to the other.
- **Why the host keeps its wrapper.** Cargo sees rustflags and not a wrapper's flags, so the two ways could differ in what cargo hashes. Read in cargo 1.100.0 (`compilation_files.rs`, `compute_metadata`): rustflags are never in a crate's `-C metadata` (only in its `unit_id`, the file name's hash), and rustflags that remap a path are left out of every hash (`has_remap_path_prefix`). So the mechanism changes file names in target/ at most, not a crate's hashes - and measured: 200 of 200 programs the same bytes (Tests). Moving make's own build to rustflags would mean passing machine paths into every cargo call of the Makefile (user, libc, the kernel, three CPUs) and TheKernel's own build, for no byte of difference; a hand-run `cargo build` would lose the mappings. Not done.
- **Rust's library where a sysroot has it.** Cargo hashes a build-std crate's place relative to rustc's sysroot (`unit.is_std`: "so that where rustc is installed does not matter"). make's build: rustup's sysroot, so `lib/rustlib/src/rust/library/core`. user-build-1 put the library at `/var/tmp/taaj-user-build/rust/library` and named it by `__CARGO_TESTS_ONLY_SRC_ROOT`, with TheTaaJ's sysroot "/": `var/tmp/taaj-user-build/rust/library/core` - another core than make's (bug 2). Now the library goes where TheTaaJ's sysroot has it, `/lib/rustlib/src/rust/library` (rust-src's own place), and cargo finds it there by itself; the variable is gone.
- **The workspace as make's.** repro-1's top `Cargo.toml` makes the tree's top the workspace root, and cargo hashes a path crate's place relative to it. user-build-1's copy (as repro-1 left it) held only user/'s crates, not the top `Cargo.toml`: there user/ was its own root and every other crate was hashed by its absolute path (bug 3). Now the copy is the workspace: the top `Cargo.toml` and `Cargo.lock` and every package of it (cargo loads every member to read the workspace, so kernel64 and libc too). `tools/user-build-tree.sh` makes it, and checks that cargo's workspace root is the tree's top.
- **`target-applies-to-host = true`.** The build scripts run on TheTaaJ and are linked with its C library (`[host] rustflags`, from kernel-build-1), which needs `-Zhost-config`; with it, `target-applies-to-host` defaults to false, and then cargo hashes "are the host's flags not the target's" into every build script's `-C metadata` (`compute_metadata`'s HACK for cargo#14253) - and so into user/'s and crypto's, every program's. make's build has neither (the default, true). user-build-1 set it false on both sides, so they matched each other and not make's (bug 4). Now it is said true at the top: no hash, and `[host]`'s flags still apply (a host unit of a cross build takes only `[host]`'s). The build scripts' linker is then `[target.x86_64-unknown-taaj]`'s. `tools/user-build-config.sh` writes the one configuration both builds use, the sim's and TheTaaJ's.
- **What is left: the name of the host that builds.** Cargo hashes `rustc -vV` into every crate's metadata, and its `host:` line into host units' (`hash_rustc_version`: "for cross-compiled builds the host: line ... is omitted" - for target units only). user/ and crypto have build scripts, host units; their metadata goes into the crates' (a crate's run of its build script is one of its dependencies), and from them into every program's symbols and code order. TheTaaJ's rustc says `x86_64-unknown-taaj`, rustup's `x86_64-unknown-linux-gnu`: measured, 159 of 200 programs apart, same sizes, other entry points (bug 1). Nothing in the build can say it otherwise without lying to cargo on one side. So the boot test compares in two steps:
  1. **On the host, before the boot**: the copy TheTaaJ gets, built here exactly as TheTaaJ builds it (`tools/user-build-sim.sh`: at another place, the mappings as rustflags, the library in a sysroot of its own - a stand-in rustc says that sysroot -, the crates vendored, the same configuration), must be make's own programs, all of them. `make user-build-sim-test` is this step alone.
  2. **On TheTaaJ**: its build must be, byte for byte, the same build here told TheTaaJ's host (the stand-in's `-vV` says `x86_64-unknown-taaj`; the test checks TheTaaJ's `-vV` is exactly that) and linked by LLVM 23.1.5's ld.lld, as TheTaaJ's lld is (measured: the same bytes as rustup's rust-lld makes of them).
  Together: TheTaaJ's programs are make's programs but for the builder's name in cargo's hashes. The pass line also says how many of TheTaaJ's programs are make's own bytes (41 of 200 expected: those the host's name does not move).
- **The kernel** (kernel-build-1's test) is left as it is. Its "Not done" (bytes depended on the checkout's place) is repro-1's top workspace. Against make's own kernel three things remain: the same host-name hash (kernel64 has a build script, which kernel-build-1 found first), the programs it carries (this step's two steps, the same name), and its debug lines: make's kernel names std's sources `/rustup/...` (2688 strings) and `/rustc/COMMIT` (45, from the release's own rlibs, which a kernel build uses ready-built); TheTaaJ's rustc writes `/rustc/COMMIT` for all of them unless it finds rust-src in its sysroot - which this step now puts there, for the programs. Not measured: Not done.

## What changed

- `tools/rustc-remap-flags.sh` (new): the wrapper's mappings as a TOML array of rustflags for a copy at other places.
- `tools/user-build-tree.sh` (new): the copy - the workspace (top `Cargo.toml`, `Cargo.lock`, every package), fonts, targets, `tools/hosts.default`, `libc/include`, the ports crypto compiles, user/'s configuration without the wrapper; Rust's library; its crates.io crates as NAME-VERSION. Out of user-build-test.sh, which had it inline.
- `tools/user-build-config.sh` (new): the cargo configuration of the copy, for both builds.
- `tools/user-build-sim.sh` (new): the copy built here as TheTaaJ builds it, optionally told TheTaaJ's host (`as-taaj`), optionally compared (`COMPARE=DIR`).
- `tools/user-build-test.sh`: the two steps above; on the disk the tree at `/var/tmp/taaj-user-build/tree`, the crates at `.../vendor`, CARGO_HOME at `.../home`, the library at `/lib/rustlib/src/rust/library`; no `__CARGO_TESTS_ONLY_SRC_ROOT`; make's stamps required (it is run from make, which built the programs with them), not "unknown"; the host's build at `/var/tmp/taaj-user-build` is gone (no fixed place on the host any more).
- `tools/rustc-remap.sh`: a comment naming rustc-remap-flags.sh. Its behaviour is unchanged, so no `taaj_remap_v` bump.
- Makefile: `user-build-sim-test` (new, host only); user-build-test's comment.

## Bugs

1. **The builder's name is in every program's crate hashes.** Evidence: the copy built here as TheTaaJ builds it, once as is and once with `rustc -vV` saying `host: x86_64-unknown-taaj` (nothing else changed): 159 of 200 programs apart (the shell: 982200 bytes both, first byte apart 25 - the ELF's entry point); 41 alike (hello, primes, the USB and disk drivers, ...). Cause: cargo's `hash_rustc_version` hashes the `host:` line into host units' metadata; user/ and crypto have build scripts; a crate's metadata takes its dependencies', its build script's run among them. Not fixed: cargo does it, and it is honest on both sides. The test compares with a build told TheTaaJ's host (Design). The ways to remove it, for the user to choose (Not done).
2. **user-build-1's core was not make's core.** Found by reading cargo's `compute_metadata` (`is_std`: relative to the sysroot): the library at `/var/tmp/taaj-user-build/rust/library` with the sysroot "/" hashes as `var/tmp/taaj-user-build/rust/library/core`; make's as `lib/rustlib/src/rust/library/core` (the cause of user-build-1's bug 5, which it matched by making the host's side the same). Fix: the library in the sysroot's own place, on TheTaaJ and in the sim. Proof: the sim, with the library in its own sysroot, gives make's 200 programs (Tests).
3. **user-build-1's copy was not make's workspace** (since repro-1: user/'s crates only, without the top `Cargo.toml`). Found by reading the copy's list against repro-1's `Cargo.toml`: user/ was its own root, so every crate beside it was hashed by its absolute path. Fix: the whole workspace (user-build-tree.sh), checked against cargo's `workspace_root`. Proof: the sim, at a place with another depth, gives make's 200 programs.
4. **`target-applies-to-host = false`** (kernel-build-1's configuration, user-build-1's): found by reading cargo (Design); on both of user-build-1's sides, never in make's. Fix: said true. Proof: `make user-build-sim-test` with that configuration: make's 200 programs.
5. **My own: the copy's top has no `.cargo/`.** The first `make user-build-sim-test`: "cannot create .../place/tree/.cargo/config.toml: Directory nonexistent" (user-build-1's copy had no top configuration of its own before its config was written; the workspace's top has none in the tree). Fix: `mkdir -p` before writing it, in the sim and the test. Proof: the second run (Tests).

## Tests

- **The mechanism, by hand first** (a scratch script, then the committed tools): make's `make user64` (TheTaaJ at repro-2; host-tools' LLVM 23.1.5 first on PATH, as make has it) gave 200 programs, R. Each build below of a copy of the tree (the scratch script's, with no `[unstable]` keys or `[host]`: the committed configuration is checked after), compared with R program by program:
  - A: the copy one directory deeper elsewhere (`/var/tmp/.../a/deeper/place`), no wrapper, the mappings as rustflags: **0 of 200 apart**.
  - B1: as A, and the library copied into a sysroot of its own (the stand-in rustc saying it), the library's crates vendored as NAME-VERSION with crates.io replaced: **0 of 200 apart**.
  - B2: as B1, and `-vV` saying TheTaaJ's host: **159 of 200 apart** (bug 1).
  - C: as B1, and linked by LLVM 23.1.5's ld.lld instead of rustup's rust-lld: **0 of 200 apart**.
- **`make user-build-sim-test`** (the committed tools, with the configuration TheTaaJ gets): "user-build-sim: all 200 programs of .../user/target/x86_64-unknown-none-hardfloat/release built again the same bytes, as TheTaaJ builds them", "user-build-sim-test passed" - 3 min 52 s (the copy at `build/user-build-sim/place`, inside the checkout: another place, one level deeper). The first run stopped on bug 5.
- **The boot test's second host build, by hand** (`user-build-sim.sh ... as-taaj` with `LINKER` = LLVM 23.1.5's ld.lld and `COMPARE` = make's programs): fails as it should, "159 of 200" apart from make's, and its 200 programs are B2's, byte for byte; its stand-in's `-vV` says `host: x86_64-unknown-taaj`, the rest rustup's 1.100.0 (`commit-hash: 0ef1bc38...`, `LLVM version: 23.1.5`), which TheTaaJ's must match.
- **`[host]` with `target-applies-to-host = true`**, on a scratch crate with a build script, built for `--target x86_64-unknown-linux-gnu` with `-v`: the build script got `[host]`'s `--cfg` and `[target.HOST]`'s linker - what TheTaaJ's build scripts rely on (its C library, its lld).
- **`make paths-check`**: "paths-check: none of 205 files says where it was built".
- **make's build unchanged**: the wrapper's only change is a comment; user/ built again with it (`make user64` after touching both build scripts) gives R's 200 programs, 0 apart (9 crates compiled, 2 min 12 s).
- `sh -n` of the five scripts; `make -n user-build-test` and `make -n user-build-sim-test`; `tools/rustc-remap-flags.sh` and `user-build-config.sh` run by hand for TheTaaJ's places (the configuration below).
- **Not run: the boot test** (a development-only day). For the night: `make user-build-test` (cargo64, rustc64, llvm64 first; about 10 minutes of host builds before the boot, the boot as user-build-1's).

TheTaaJ's configuration, as the test writes it:

```
target-applies-to-host = true
[unstable]
host-config = true
target-applies-to-host = true
[host]
rustflags = ["-Clink-arg=-L/lib", "-Clink-arg=-T/lib/cxx.ld"]
[target.x86_64-unknown-taaj]
linker = "/lib/rustlib/x86_64-unknown-taaj/bin/rust-lld"
[target.x86_64-unknown-none-hardfloat]
linker = "/lib/rustlib/x86_64-unknown-taaj/bin/rust-lld"
rustflags = ["--remap-path-prefix=/var/tmp/taaj-user-build/tree=.", "--remap-path-prefix=/lib/rustlib/src/rust=/rustup/toolchains/1.100.0-x86_64-unknown-linux-gnu/lib/rustlib/src/rust", "--remap-path-prefix=/var/tmp/taaj-user-build/vendor=/cargo/registry/src/index.crates.io-1949cf8c6b5b557f"]
```

## Not done

- **The builder's name (bug 1).** TheTaaJ's programs can be make's own bytes only if no crate in them has a build script (or a proc macro: any host unit). The ways, each a change to the build the user should choose:
  - user/'s build script: its `-T user.ld` as a rustflag in user/'s configuration (cargo runs rustc in the workspace's root, so `-Clink-arg=-Tuser/user.ld`), and the service files' and manifests' lists as a file make writes (or one committed and checked by a test) instead of OUT_DIR's;
  - crypto's: its C (the audited Monocypher, BearSSL, ML-KEM, ML-DSA, BLAKE2s) archived by make before cargo, and named by a `links` override in the configuration (cargo then neither builds nor runs the script) - on TheTaaJ by its make or a script;
  - kernel64's (the same for the kernel): `-T` and the AArch64 page size as rustflags (kernel-build-1's "Not done").
  Or keep the comparison as it is: the same program but for the builder's name, proved in two steps.
- **The kernel** (Design): the same mappings on TheTaaJ (rustc-remap-flags.sh, rust-src in its sysroot) and a test against make's kernel, after the build scripts.
- **AArch64**: user-build-test has no AArch64 form yet (user-build-1's "not done").
- **Two runs at once** still share `/var/tmp/taaj-user-build` on TheTaaJ's disk (each its own disk, so harmless) and the work directory under build/.
- The rest of repro-2's plan: steps 2-8.

## The goals

- **Reproducible, and so checkable:** TheTaaJ now builds its programs the way make does - the same paths in them, the same crate hashes for everything but the builder's name - and the test says how far from make's own bytes they are, rather than comparing two builds made alike for it.
- **Secure and private:** the mappings TheTaaJ gets are the wrapper's own, so its programs say no more about where they were built than make's do (`make paths-check`); nothing of this machine's paths goes in the repository (the flags are written at test time).
- **Microkernel:** no kernel, ABI or service change; the build is ordinary programs (cargo, rustc, clang, lld) on TheTaaJ.

## Testing note

- Host (no boot): `make user-build-sim-test` - builds user/ (make user64), copies the tree as TheTaaJ gets it (`tools/user-build-tree.sh`), builds it at `build/user-build-sim` as TheTaaJ will (`tools/user-build-sim.sh`) and compares: ends "user-build-sim: all 200 programs of ... built again the same bytes, as TheTaaJ builds them" and "user-build-sim-test passed". Needs `host-tools/rustc-1.100.0/vendor` (make rustc64) or `VENDOR=DIR`. About as long as `make user64` from nothing.
- Boot (night, not run here): `make user-build-test` (needs cargo64, rustc64, llvm64): two host builds as above (the second told TheTaaJ's host), then the boot; ends "user-build: cargo on TheTaaJ built user/'s 200 programs (...) every path mapped as make's build maps it. Built here that way, all 200 are make's own bytes; TheTaaJ's are those of the host told TheTaaJ's host, byte for byte (N of them make's own bytes)" and "user-build-test passed". N is expected to be 41 (bug 1).
- `make paths-check` passes; `python3 tools/lanes-check.py`, `python3 tools/journal-check.py` pass.
