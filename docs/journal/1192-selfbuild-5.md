# selfbuild-5 (J97, J25 step 5): tfstool and pkgtool for TheTaaJ, and a boot test of TheTaaJ making the host's disk

*Journal entry #1192 · Written on MaK-WSL, 2026-12-22. On `repro-2` (4ce3d802c; TheKernel 7443fb2, untouched). Step 5 of the plan in repro-2's "What is still missing" (`1190-repro-2.md`): TaajFS's two disk tools built with Rust's std for TheTaaJ (J15) by the host's cargo, and a boot test for the night in which TheTaaJ makes a test disk with them and the host compares it with its own, byte for byte. A development day: the boot test is written and checked with `sh -n`, `make -n` and a dry run of its disk preparation, not booted. Files: `tools/tfstool-rs/src/random.rs` (new), `tools/tfstool-rs/src/{lib,main,sealed}.rs`, `tools/tfstool-rs/Cargo.toml`, `tools/pkgtool/src/main.rs`, `crypto/build.rs`, `crypto/src/hw.rs`, `crypto/Cargo.toml`, `fileserver/src/disk.rs` (a test), `tools/diskbuild-plan.sh`, `tools/diskbuild-test.sh`, `tools/disktools-check.sh` (new), `Makefile`.*

## Why

J25 is TheTaaJ building itself to the same bytes, and J97 the way there; repro-2 made the host's disks reproducible and wrote the plan. A system that builds itself must make its own disks - the run disk and the stick are what it boots and installs from - and TheTaaJ had no tool that writes a TaajFS image: tfstool and pkgtool ran only on the host. Both are std Rust over TheTaaJ's own crates (taajfs, pkg, crypto, keyring), which already run on TheTaaJ inside the file service and `pkg`, so the question was what of the host they lean on, and whether TheTaaJ's std and file service give them the same.

## What changed

- **The random source** (`tools/tfstool-rs/src/random.rs`, new, `tfstool::random::fill`): the four places that read `/dev/urandom` (a new volume id, a GPT disk's GUIDs, sealed volumes' keys, salts and nonces in `sealed.rs`, pkgtool's keys and hedged signing) call it. On the host it is `/dev/urandom` as before - the same bytes read the same way. On TheTaaJ (`target_os = "taaj"`) it is the C library's `getrandom` (sys/random.h), looped until filled: the kernel's generator, the source TheTaaJ's std itself uses (`ports/rust/std-taaj.patch`). TheTaaJ has a `/dev/urandom` too, but it is the dev service's (J65): a file-service round trip per read, and only where `/dev` is. std's own source (`std::random`) is unstable, and the host's build stays on stable Rust. 1 test (two fills differ, every byte written, an empty fill).
- **crypto for TheTaaJ's std** (`crypto/build.rs`): the audited C (Monocypher, BearSSL, mlkem-native, mldsa-native, HACL*'s BLAKE2s) compiled for `x86_64-unknown-taaj` as for the programs' target (freestanding, the C library's headers, no red zone), and for `aarch64-unknown-taaj` as AArch64's programs'.
- **crypto's routines left to libc.a there** (`crypto/src/hw.rs`): the AES, CLMUL and SHA routines' `global_asm!` is not compiled for `target_os = "taaj"` - a std program links TheTaaJ's libc.a, which carries this crate (feature `c`) and so the same routines, global, from the same source; the extern blocks name those.
- **`unexpected_cfgs`** (`crypto/Cargo.toml`, `tools/tfstool-rs/Cargo.toml`): `target_os = "taaj"` declared to rustc's check-cfg (`[lints.rust]`, as `gl/` declares its own cfg), so host builds stay without warnings.
- **Makefile**:
  - `rust-std-libs` (rusthello's library setup, now shared): libc.a, the empty -lm/-lrt/-lpthread, the C++ port's libunwind.
  - `disktools64`, `disktools-aarch64`: tfstool and pkgtool by the host's cargo with TheTaaJ's std, as rusthello is built, through `tools/rustc-remap.sh` (no build paths), in their own target directory under the std's stamp, copied to `build/rust-taaj/{tfstool,pkgtool}-ARCH`, then checked by `tools/disktools-check.sh`.
  - `repro-test-disk` (repro-disks' test.disk alone; `repro-disks` runs the same recipe, unchanged).
  - `diskbuild-plan`, `diskbuild-plan-test` (host), `diskbuild-test` (a boot, x86_64).
- **`tools/disktools-check.sh`** (new): each file an ELF64 executable for the CPU, static (no interpreter, no dynamic section), no glibc symbol versions, TheTaaJ's libc in it (a `__taaj_` symbol not crypto's `__taaj_audited_`), and none of this machine's paths - but the C++ port's libunwind's own (bug 5).
- **`tools/diskbuild-plan.sh`** (new): make-test-disk-from's recipe written out. Its inputs go in a directory: the programs (`user/`, `c/`), their manifests, the signing key, the recipe's own small files (welcome, broken, long, readme, made as it makes them), the four test zones' files, hosts. Its tfstool and pkgtool commands go in `make-disk.sh`, in order, with their arguments: no loops or substitutions, the host's `tac | awk` and `$(sort)` worked out here. The tools' output goes to `make-disk.log`, not `/dev/null`: on TheTaaJ `/dev` is a service, and a redirection that cannot be opened would skip its command and quietly make another disk. Commands that fail in the recipe (an `rm` of what is not there) fail here unchecked; every other one stops the script by name.
- **`tools/diskbuild-test.sh`** (new): the boot.
  - On the disk: the two tools for TheTaaJ as `/bin/tfstool` and `/bin/pkgtool`, signed into `/bin/signed` by make's `sign-disk-for`; the plan as `/diskbuild`; a free-space check first.
  - Typed: `tfstool` and `pkgtool` with no arguments (each says its usage: it runs); `export TAAJ_REPRODUCIBLE=1` and the host's `SOURCE_DATE_EPOCH`; `time with programs sh make-disk.sh`.
  - Then `/diskbuild/test.disk` is taken off and compared with the host's by `tools/repro-disk-compare.sh`, and `make-disk.log` is kept beside the log.
- **`fileserver/src/disk.rs`**: a test that a file grown by truncate is sparse (below).

## Sparse files: the answer

**A grown file on TheTaaJ is sparse.** `File::set_len` is `ftruncate` in TheTaaJ's libc (`libc/src/status.rs`). That sends the file service a TRUNCATE on the file's channel. The disk store (`fileserver/src/disk.rs`) runs `Volume::truncate`, or `put_at(path, length, &[])` for a file not there yet. On a volume of version 8 or later - every volume mkfs makes - the blocks past the old end are `gap_block()`, a null pointer (a hole), not blocks of zeros. Only a volume below version 8 writes zero blocks. Measured: the new test `a_file_grown_by_truncate_takes_no_blocks_for_its_zeros` grows a file to the size of its whole volume (256 blocks, 252 free): it takes 2 blocks (its inode and index). One 4 KiB block written in its middle, as tfstool writes, takes 1 more. After a remount the size is kept, the holes on both sides read as zeros and the block reads back. So mkfs on TheTaaJ makes a 128 MiB run disk without taking 128 MiB, as on the host. Nothing to fix in the file service. Two limits, documented here:

- **A file may not be bigger than its volume, holes or not**: `max_file_size` is the volume's size on version 8 and later (the test asks one byte more: TooBig). A 128 MiB run disk can be made only on a volume of 128 MiB or more, though it takes only the blocks written.
- **`/tmp` is the file service's memory store** (`RamStore`): 1 MiB a file, 8 MiB in all, not sparse. No disk image can be made there: the boot test makes its disk on the TaajFS boot disk (`/diskbuild`).

## Bugs

1. **crypto had no C options for TheTaaJ's std targets.**
   - Evidence: the first build of tfstool for `x86_64-unknown-taaj` stopped in crypto's build script: "crypto/build.rs: no C options for the target x86_64-unknown-taaj" (shown again with the old build.rs restored).
   - Cause: build.rs knows the programs' targets (`x86_64-unknown-none-hardfloat` and the rest) and the host, and refuses any other, rightly - TheTaaJ's std targets were new to it.
   - Fix: their arms (What changed).
   - Proof: crypto's C compiles for both, and tfstool, pkgtool and their checks build.
2. **Five duplicate symbols at the link.**
   - Evidence: `rust-lld: error: duplicate symbol: taaj_hw_aes_encrypt`, then `taaj_hw_aes_decrypt`, `taaj_hw_clmul`, `taaj_hw_sha256`, `taaj_hw_sha512`. One copy was in crypto's rlib, the other in `build/rust-taaj/x86_64/libc.a`.
   - Cause: crypto defines them in `global_asm!` with `.globl`. libc.a carries crypto too (its C names), so a std program that uses crypto had both.
   - Fix: crypto leaves them to libc.a when `target_os = "taaj"` (What changed). The two copies are the same source from the same tree, so nothing else changes.
   - Proof: both tools link. The x86_64 programs' and the kernel's targets are not "taaj" and keep their own copy unchanged.
3. **The cross-built tools carried 91 of this machine's paths** (tfstool; pkgtool 81): the tree's crates' (`taajfs/src/volume.rs`), std's sources in `host-tools/rust-taaj`, and `~/.cargo/registry`'s rustc-demangle, in panic locations.
   - Cause: built as rusthello is, which has 83 the same way - rusthello is a test program, never checked for them.
   - Fix: the tools are built through `tools/rustc-remap.sh` (RUSTC_WRAPPER: `$HOME`, rustup, cargo and the tree remapped, as the programs).
   - Proof: 2 left in each (bug 5); `disktools-check.sh` passes.
   - Found on the way: cargo did not rebuild when only RUSTC_WRAPPER changed, so the tools have a target directory of their own (`build/rust-taaj/tools`), not rusthello's.
4. **Host builds warned twice in every crate using crypto, and in tfstool**: `unexpected cfg condition value: taaj` - every user64 build showed `crypto (lib) generated 2 warnings`. Cause: `target_os = "taaj"` is not a name rustc knows. Fix: check-cfg in the two manifests. Proof: tfstool's and pkgtool's release builds have 0 warnings.
5. **Not fixed: the C++ port's libunwind keeps two source paths** (`ports/llvm/libunwind/src/DwarfParser.hpp`, `DwarfInstructions.hpp`) for its abort messages, in every program linked with it.
   - This existed before: `cxxhello` has 8 of this machine's paths (libunwind's 2 and libc++abi's 6), rusthello libunwind's 2. paths-check looks only at chello, not the C++ programs.
   - Cause: `tools/build-cxx.sh` compiles with no `-ffile-prefix-map`.
   - Why not fixed here: changing that script rebuilds libc++.a and its headers, and with them LLVM on the night test (llvm64: hours).
   - Left as its own item. `disktools-check.sh` names it and allows that one place only.
6. **My own**:
   - The imports left unused once `/dev/urandom` went (`File` and `Read` in sealed.rs, `Read` in pkgtool): removed.
   - The first sparse test asked for a file eight times its volume and got TooBig - which is the first limit above, now part of the test.
   - A first host run of the plan without `SOURCE_DATE_EPOCH` stopped at mkfs ("make-disk: mkfs failed"): the mode's refusal (repro-2), as wanted.

Looked for and not found: file locking or `mmap` in either tool (none: plain `File`, seek, read, write, `set_len`, `rename`); `std::os::unix`'s `OpenOptionsExt::mode` (pkgtool's key file) builds for TheTaaJ, which is `target_family = "unix"`; `fallocate` (hole punching) is Linux-only in tfstool already, and elsewhere "not done", which the volume takes as nothing more.

## Tests

- `make disktools64`: both built for `x86_64-unknown-taaj`, about 4 minutes the first time (libc.a and the std libraries again); `disktools-check.sh` passes:
  - tfstool 3065936 bytes, pkgtool 2797416;
  - static x86_64 executables, TheTaaJ's libc, no host paths but libunwind's 2;
  - the same check on the host's tfstool fails 6 ways (DYN, interpreter, dynamic section, glibc, no `__taaj_`, 32 paths).
- `make disktools-aarch64`: both built for `aarch64-unknown-taaj` and pass the same check (AArch64, static, TheTaaJ's libc).
- `make diskbuild-plan-test` (host): the plan's `make-disk.sh`, run with the host's tools in the mode, makes the disk repro-test-disk made: "test.disk the same in both places (33554432 bytes, sha256 8af88372ab9b08c6...)". 42 lines, 20 MiB of inputs.
  - It fails when it should: the plan with one command left out (`tools/given`) is 42934 bytes apart from offset 20; run without the mode, 7952 bytes apart from offset 44.
- `fileserver`: the new sparse-file test (above).
- `random.rs`: 1 test, in `make tfscheck`.
- The boot test, not booted: `sh -n` on the three scripts; `make -n diskbuild-test`; and a dry run of `diskbuild-test.sh` with its qemu-boot line replaced. It put the tools and the plan on a fresh 256 MiB disk, passed its free-space check, and wrote the keys: `cd /diskbuild`, the exports, `time with programs sh make-disk.sh`.

## Not done

- **The boot itself** (`make diskbuild-test`): for the night. What only it can show:
  - that std's `File`, seek, `set_len` and `rename` behave on TheTaaJ's file service as on Linux, for a 32 MiB image written a block at a time, each write a commit of the volume it is on;
  - that `getrandom` serves the tools (the mode needs no random bytes, but the tools start with none either way);
  - how long it takes under TCG - twelve waits of 90 s at most, the boot's 1500 s;
  - and the comparison: a byte apart is a fault in a tool, in std for TheTaaJ, in libc or in the file service.
- **AArch64's boot test**: the tools build for `aarch64-unknown-taaj` (`disktools-aarch64`); a boot like this one on AArch64 (its own test disk, its programs) is left - a copy of this script with AArch64's image and disk.
- **The run disk** on TheTaaJ (128 MiB): the same tools, more inputs (the whole tz database, fonts, roots, the site); it needs a boot volume of 128 MiB and more (the size limit above).
- **libunwind's paths** (bug 5).
- **Steps 6 to 8 of the plan**: mkiso and the FAT ESP, the driver, then J25 itself.

## The goals

- **Self-hosting:** the tools the build makes every disk with - not only the volume code `install` and the file service share with them - now run on TheTaaJ, built from the same sources as the host's; the test asks the strongest question there is of them: the same bytes.
- **Secure:** nothing made deterministic that was random: outside the mode the tools take their randomness from the kernel's generator on TheTaaJ, as from the host's on the host; signing keys and sealed volumes stay random.
- **Microkernel:** no kernel change. The file service already made holes; the tools are ordinary programs, run with the names `/bin/signed` gives them.
- **Quality:** the plan is the recipe or the test says so on the host, before any boot; every failure says which step and keeps the tools' own words.

## Testing note

- **Host, by hand** (2026-12-22, MaK-WSL, `CARGO_BUILD_JOBS=4`): `make rusthello64` (std for TheTaaJ, libc++, 2 min 37 s). Then tfstool for `x86_64-unknown-taaj` by hand, which found bugs 1, 2 and 3 in that order.
- **`make disktools64`**: "disktools-check: 2 programs for TheTaaJ (x86_64), none says where it was built" - tfstool 3065936 bytes, pkgtool 2797416, "libunwind's own paths: 2" each.
- **`make disktools-aarch64`**: built (10 min 12 s with AArch64's libc and libc++ first): "disktools-check: 2 programs for TheTaaJ (aarch64), none says where it was built" - tfstool 2909880 bytes, pkgtool 2534344, libunwind's own paths 3 each.
- **`make diskbuild-plan-test`**: "make-disk: test.disk made", "repro-disk: test.disk the same in both places (33554432 bytes, sha256 8af88372ab9b08c6...)", "diskbuild-plan-test passed" (16 min 54 s, most of it user64 and cprogs64 built again after crypto's change). By hand, it can fail: one command left out of the plan, "differs in 42934 bytes; the first at offset 20 (0x14), block 0 byte 20"; the plan without the mode, "differs in 7952 bytes; the first at offset 44 (0x2c)".
- **`make repro-disk-test`** (repro-2's, with the tools as changed here): passed twice - before the docs (4 min 19 s) and on the final tree (6 min 24 s, the C programs compiled again): "test.disk the same in both places (33554432 bytes, sha256 1446b585ae0578ae...)", "run.disk ... (134217728 bytes, sha256 663d251449ed89b8...)", "gpt.disk ... (34619904 bytes, sha256 931c10c9e2c1237f...)" (each run makes its own key, so its sums are its own). No `crypto (lib) generated 2 warnings` in the second run's user64 build (bug 4).
- **`make tfscheck`**: tfstool's 19 library tests (1 new) and 11 tool tests, crosscheck and gpt-check passed. `cargo test` in tools/pkgtool: 6 passed. Release builds of both: no warnings. The tool tests' 65 "unused `test::ExitCode`" warnings are older than this step (main.rs, 2026-12-12) and left.
- **fileserver** (`cargo test`): 230 library tests (1 new) and 3 others passed; the new test measured 252 free, 2 taken by the grown file, 3 after one block written.
- **`sh -n`** on `tools/diskbuild-plan.sh`, `tools/diskbuild-test.sh`, `tools/disktools-check.sh`; **`make -n diskbuild-test`**: exit 0. A dry run of diskbuild-test.sh (its boot line replaced) on a fresh 65536-block disk: the tools in `/bin`, `/diskbuild` with the plan, the keys written.
- `python3 tools/lanes-check.py`, `python3 tools/journal-check.py`: pass.
- **Not run:** any boot (a development day): `make diskbuild-test` is for the night test - its builds (disktools64 about 4 minutes the first time), the plan and its host check (about a minute), then one x86_64 boot of up to 25 minutes, `SMP=2 MEMORY=1G`. Not in test64.
