# kernel-build-1 (J22 step 1): TheTaaJ builds its kernel with cargo

*Journal entry #1150 · TheJat-WSL, 2026-12-20. On `open-max-1` (on main cdb77dd16). A test and a make target; no kernel change.*

## Why

M4's "done when" is J97: TheTaaJ builds itself. J22 was "a Makefile driving rustc without cargo", from before cargo ran on TheTaaJ. Since K261, cargo does run there, so J22 is now cargo (mail 343). Step 1 is the kernel: TheKernel's kernel64 crate, built on TheTaaJ by cargo and rustc 1.100.0 for x86_64-unknown-none, offline, and checked against the host's build byte for byte. Step 2 is the programs (user/, libc/: build-std, a JSON target, rust-src).

## Design

`tools/kernel-build-test.sh` (`make kernel-build-test`):
- **The tree.** kernel64, abi, and their path dependencies (heap, console, e1000, virtio, script, edid). None has a crates.io dependency, so offline costs nothing. Also the 70 programs the kernel holds (programs.rs's `include_bytes!` from user/target). For now they are built on the host; step 2 builds them on TheTaaJ.
- **The same place on both sides: `/var/tmp/taaj-kernel-build`.** Cargo hashes a path dependency outside the workspace root by its absolute path, and every kernel dependency is outside kernel64, its root. Found here: two copies of the tree on the host, one directory deeper, gave two kernels whose symbols' crate hashes were apart (5406 lines of `nm`). With a `[workspace]` at the tree's top both copies gave the same kernel (tried, not made: Not done).
- **No rustc wrapper on either side.** The kernel's wrapper is a shell script that adds `--remap-path-prefix`. At the same place nothing needs remapping.
- **On TheTaaJ:**
  - cargo and rustc go in /bin, lld as rust-lld, and std for x86_64-unknown-taaj (the build script runs there) with libc.a and cxx.ld;
  - rustup's core and alloc for x86_64-unknown-none go in /lib/rustlib, the same rlibs rustc64-test compiles against;
  - `export RUSTC_BOOTSTRAP=1`, then `with programs cargo build --release --offline -v`.
- **The build script's link flags come from `[host]`.** The kernel's config sets `build.target`, so cargo cross-compiles, and then it gives host units (the build script) no target rustflags, only the linker. The first boot's build script found no `-lc`. `[host]` is unstable in cargo 1.100.0: `-Zhost-config` with `-Ztarget-applies-to-host` (turned on in `[unstable]`, set false at the top level), hence RUSTC_BOOTSTRAP.
- **The host's reference build is told what TheTaaJ's rustc is.** The first full build differed only in crate hashes. Every library crate's `-C metadata` was the same on both sides; the build script's was not, and kernel64's comes from its build script's. Cargo hashes the `host:` line of `rustc -vV` into every host unit. So the host's cargo runs a small wrapper, written by the test. It answers `-vV` with TheTaaJ's host line, and adds one remap for everything else: with rust-src installed, the host's rustc writes std's real place into the debug lines, where TheTaaJ's writes `/rustc/COMMIT` (rustc-test.sh does the same). Cargo never sees a wrapper's flags, so they change no hash. The test checks that TheTaaJ's `rustc -vV` is what the wrapper said. The host's config has the same `[unstable]` keys: their presence is hashed, `[host]`'s flags are not (both tried).
- **The link** on the host is by host-tools' ld.lld, built from LLVM 23.1.5's release source as TheTaaJ's lld is (rustup's rust-lld is Rust's fork of it).

## Bugs

1. **cargo on TheTaaJ could not run four jobs: 32 descriptors a program.** "could not execute process `rustc ...` - too many open descriptors (os error 24)". Fixed in open-max-1 (its entry), which this branch is on.
2. **A kernel's bytes depend on where its tree is** (Design). Not changed here: Not done.
3. **My own: the wrapper check matched a comment.** The first boot failed "the kernel's configuration still names a wrapper": the config's comments say "rustc-wrapper". Fix: the check looks for the setting.
4. **My own: `[unstable] target-applies-to-host = false`.** cargo said "the -Zhost-config flag requires the -Ztarget-applies-to-host flag to be set". The `[unstable]` key turns the feature on (true), and the setting is the top-level key.

## Not done

- **The kernel's bytes depend on the checkout's place** (bug 2): MaK-WSL's and TheJat-WSL's kernels from the same commit differ. A `[workspace]` at the tree's top makes the hashes relative (tried: two places, one kernel). But it turns every crate below it into a would-be member, with one Cargo.lock and target directory, and kernel64's profile would move to the root. That is a change to the whole build and to TheKernel, so it is proposed to MaK-WSL (repro-1, same bytes) rather than made here.
- **A crate with a build script cannot be byte for byte across two different hosts** without the `-vV` stand-in above. Dropping kernel64's build.rs (it passes `-T` with an absolute path and the AArch64 page size) would remove the need. That is TheKernel's call.
- Step 2: the programs on TheTaaJ (build-std of core and alloc for the JSON target needs rust-src's library/ on the disk), then the kernel from them. AArch64.

## Testing note

- **Boots** (on open-max-1, main cdb77dd16, TheKernel 9580f86), under the lock, `make kernel-build-test`:
  - The first five failed, each on a cause above: bugs 3, 4 and 1; the build script's `-lc` (Design); then the ELF was not the host's (34210952 and 34358064 bytes: the crate hashes, Design).
  - The sixth passed. The pass line's crate count and its "s s" were then fixed, the branch put on open-max-1's journal commit, and the test run again on this branch's head: "kernel-build: cargo on TheTaaJ built TheKernel's kernel64 (84956 lines; 6 crates compiled) for x86_64-unknown-none offline in 20.54 s; the ELF is the host cargo's, byte for byte (34210952 bytes)", then "kernel-build-test passed".
  - TheTaaJ's own `time`: "took 21.32 s; the 4 CPUs worked for 37.82 s in all" (an earlier run, the same build).
- Host, by hand before the test had it: the host's build at the place with `rustc -vV` told TheTaaJ's host line and std's sources named back gave exactly TheTaaJ's kernel (`cmp`: the same). Without the remap, .text, .rodata, .data and .comment were already the same; the debug lines, .strtab and the local symbols' ".llvm.N" names were not.
