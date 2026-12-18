# full-1219-fix-1: my two failures in full-1219's run (taajfs's PCLMULQDQ on a soft-float target, tcc-test's full disk)

*Journal entry #NNN · TheJat-WSL, 2026-12-18. On full-1219 (c76c33153). TheTaaJ: taajfs/src/format.rs. TheKernel: kernel64/scripts/tcc-test.sh, usb-test.sh (full-1219-fix-1, 82cd399, on full-1219's 75a395c).*

## Why

full-1219's run (TheTaaJ c76c33153, TheKernel 75a395c) ran on TheJat-WSL, 2026-12-18 07:14-14:16 UTC:
- The gates passed: unsafe-check, idl-check, boot64-test and aarch64-test. test64-shared, and the rustc64 and rustc-aarch64 builds, passed too.
- In test64, 229 parts passed and 5 failed: rustc64, tcc64, sysrq64, usb64 and aarch64-imaged.
- Of the six long parts, cargo64, aarch64-cargo, riscv64-disk, riscv64-pci and loongarch64 passed. aarch64-rustc failed.
- On retry, aarch64-imaged passed. Its failure was clib's "setitimer every 5 ms: about twelve in 60 ms" (14 rang), under TCG with test64's other boots beside it. The other four failed again.

Three of the failures are mine: rustc64, aarch64-rustc and tcc64. sysrq64 (the kernel's dump written twice on x86_64) and usb64 (the hot-unplugged keyboard never seen to go) went to MaK-WSL (mailbox 288).
- MaK-WSL found both causes in vconsole-2 (mailbox 383-384): the SysRq dump took the console back from logd while logd was writing, and the virtconsole, added with no id, took QEMU's anonymous device[1]. Their fixes are their own commits on top of this branch's kernel.
- usb64's test was also mine to harden: it unplugged the keyboard by that anonymous place (bug 3).

## What changed

1. **taajfs/src/format.rs:** the PCLMULQDQ module, `clmul`, and `block_check`'s call to it are built only under `cfg(all(target_arch = "x86_64", target_feature = "sse2"))`, where they were under `target_arch = "x86_64"` alone. Elsewhere the tables do it all. The doc comments say why.
2. **tcc-test.sh:** the disk is 64 MiB (16384 blocks), not 48 MiB.
3. **usb-test.sh:** the hot boot's keyboard is added as `usb-kbd+id=hotkbd` and unplugged with `device_del,hotkbd`.

## Bugs

1. **taajfs did not compile for x86_64-unknown-none (taajfs-crc-1).**
   - Evidence: rustc64-test and aarch64-rustc-test compile taajfs for `x86_64-unknown-none`, a soft-float target, with the host's rustc 1.100.0 as the reference. The compile failed with `error: enabling the sse target feature on the current target is unsupported due to LLVM backend issues`, at `#[target_feature(enable = "pclmulqdq,sse2")]`. The lint is `x86_softfloat_sse`, deny by default.
   - Cause: taajfs-crc-1 was tested on the host and in TheTaaJ's programs. Both targets have SSE2 on. Its tests never compiled it for the soft-float target.
   - Fix: change 1. On a target with SSE2 off, `target_feature = "sse2"` is false at cfg time, so the module is not built.
   - Proof: `rustup run 1.100.0 rustc --edition 2021 --crate-type rlib --target x86_64-unknown-none -C opt-level=3 taajfs/src/lib.rs` compiles the fixed file and refuses the old one with the test's error. On the host (SSE2 on) clmul's three tests still run and pass, among taajfs's 429 tests. rustc64-test and aarch64-rustc-test: see the testing note.
2. **tcc64-test's disk was too small.**
   - Evidence: the run's build/tcc64.log ends with "clib: FAILED: a 1 MiB file to map" in the second clib, the one /src/build linked on TheTaaJ. That check writes a file of 1 MiB + 4 KiB in /. `tfstool ls` on the disk image left by the test says "241 blocks free" (964 KiB). In full-1218 the same check passed, with 515 checks against 529 now.
   - Cause: this stack's C library and clib grew. On TheTaaJ, /src/build builds both, so less room was left on the disk.
   - Fix: change 2. This is the second time this disk has grown: it went from 16 to 48 MiB at night-b3, for the same reason. The comment above it records both.
   - Proof: see the testing note.

3. **usb64-test unplugged whatever was QEMU's anonymous device[1].**
   - Evidence: build/usb-64.hot has the late keyboard seen and typed on, then no `[usb] port N: unplugged` after `device_del`. MaK-WSL reproduced it 3 of 3 times, and it passed with `TAAJ_VCONSOLE=0`.
   - Cause: the test unplugged `/machine/peripheral-anon/device[1]`, a place that depends on every other unnamed device in the boot. vconsole-2's virtconsole, added with no id, took one of those places.
   - Fix: change 3. The keyboard is unplugged by its own name, as HOTHUB already did. MaK-WSL's fix also names the virtconsole (`id=vconsole0`).
   - Proof: usb64-test passed on this branch's kernel before MaK-WSL's fix (82cd399, with the virtconsole still unnamed). That build/usb-64.hot has the `unplugged` line.

## Testing note

- Host: taajfs's tests, 429 passed (`cargo test --release`). The soft-float compile is as in bug 1.
- clippy 1.100.0 with `-D warnings` reports style lints (`chunks_exact_to_as_chunks`, `manual_is_multiple_of` and others) across format.rs and volume.rs, most of them older than taajfs-crc-1. The repo's gate is unsafe-check's two lints.
- Fix round on this branch (TheTaaJ 1dd1760a6, TheKernel db57767), one part at a time under the test lock, 2026-12-18 14:19-15:10 UTC. All seven passed: unsafe-check, boot64, aarch64, tcc64, aarch64-tcc, rustc64, aarch64-rustc.
  - tcc64: both clibs, the one tcc compiled from clib.c and the one /src/build linked, said "library: 503 checks, all passed". The log has no FAILED line.
  - rustc64 and aarch64-rustc: taajfs compiled on TheTaaJ for x86_64-unknown-none, 7815010 bytes, the host's rustc's byte for byte (4.71 s on x86_64, 51.79 s on AArch64).
- After the round, with change 3 (TheKernel 82cd399): usb64-test passed.
- Not rerun here: sysrq64, which is MaK-WSL's (mailbox 383; their round 70 passed it), and aarch64-imaged, which passed on the run's own retry.
