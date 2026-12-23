# selfbuild-4 (J97, J25 step 4): TheTaaJ signs its own kernels - kernel-sign built for TheTaaJ, kernel-key.h and both signatures the same bytes as make's

*Journal entry #1196 · Written on MaK-WSL, 2026-12-22. On `selfbuild-3`; TheKernel 7443fb2 and TheBootloader untouched. Step 4 of the plan in repro-2's "What is still missing" (`1190-repro-2.md`). A development day: the boot test is written and checked with `sh -n` and `make -n`, not booted. Files: `tools/selfbuild-sign.py`, `tools/sign-build-host-test.sh`, `tools/sign-build-test.sh` (new), `tools/selfbuild-compare.py`, `tools/selfbuild-loaders.py`, `Makefile`.*

## Why

The UEFI loaders refuse a kernel whose Ed25519 signature does not check (K107), and they carry the public key they check with (`kernel-key.h`, built in). A TheTaaJ that builds its own image must write that header and sign its own kernels, with the key it is given - as make is given `KERNEL_KEY` (repro-1). The tool is `tools/kernel-sign.c`, C over Monocypher; TheTaaJ has clang, ld.lld and a C library with Monocypher in it.

## What changed

- **`tools/selfbuild-sign.py`** (new): writes the signing as a script for TheTaaJ's sh from the Makefile's variables (`TAAJ_CFLAGS`, `TAAJ_LDFLAGS`, the C library, Monocypher's directory, the two kernels' paths). The script:
  - compiles `tools/kernel-sign.c` for TheTaaJ as the C programs are (`-fno-ident`: selfbuild-3's bug 3, the object is compared) and links it with libc.a alone: libc.a already holds Monocypher and its Ed25519 (the crypto crate's C, from the same `ports/monocypher`), so the host's second copy (make compiles `monocypher.c` and `monocypher-ed25519.c` into the host's tool) would be the same functions twice;
  - writes `build/keys/kernel-key.h` (`kernel-sign header KEY`), as make's kernel-key target - the header selfbuild-3's script builds the loaders with;
  - signs the PC's stripped kernel (`build/iso64/kernel/kernel.elf`, then moved to `build/kernel64.elf.sig`, as iso64 does) and AArch64's image (`build/aarch64/Image.sig`, as aarch64-esp does).
  `KEY` is `build/keys/kernel.key` unless given; the script never makes a key (keygen reads the machine's random source, and the key is the installation's, given). `KERNEL_SIGN` names the kernel-sign it runs - the one it builds unless given; the host's test gives the host's, since a program for TheTaaJ does not run on Linux.
- **`Makefile`**: `selfbuild-sign-scripts` (build/selfbuild/sign-build-x86_64.sh and -aarch64.sh, for the CPU that runs them), `sign-build-host-test`, `sign-build-test` (the boot).
- **`tools/sign-build-host-test.sh`** (new): kernel-sign.c, Monocypher, the C headers, user.ld, libc.a and the two kernels make signed copied to `/var/tmp/taaj-sign-host-test`; the script run there by TheTaaJ's sh language (taaj-sh-host) with LLVM 23.1.5 and make's own kernel-sign, given the tree's key where it is (never copied into the tree); kernel-key.h and both signatures compared with make's; kernel-sign for TheTaaJ checked a static x86_64 PIE with none of this machine's paths. `COMPARE_MAKE=0` runs it with another key (the boot's).
- **`tools/sign-build-test.sh`** (new): the boot. The host test with the tree's key first (the script is make's signing); then a test key made for the boot (`kernel-sign keygen`) and the host's run with it, which TheTaaJ's must match; the tree on the disk with that key at `build/keys/kernel.key` (the tree's own key never goes on a disk), TheTaaJ's clang and lld; typed `time with programs sh sign-build.sh`; kernel-sign, its object, kernel-key.h and both signatures compared with the host's run, and both signatures checked with the test key's public half (`kernel-sign check`). `SMP=2 MEMORY=1G`, 900 s.
- **`tools/selfbuild-compare.py`**: the kind `signature`.

## Bugs

1. **The object would have carried TheTaaJ's clang's name** (selfbuild-3's bug 3, found there first): `-fno-ident` for kernel-sign's object, as for the revision tool's. Proof: the generated scripts have it; the host test passed with it.
2. **The kernel make signs is no longer GNU strip's on main.** image-strip-1 (main) strips iso64's kernel with `llvm-objcopy --strip-debug`; this stack is older and still uses GNU strip. The script signs `build/iso64/kernel/kernel.elf` as iso64 left it, whichever tool stripped it - the signature is over that file, so nothing here depends on the strip; a merge with main changes the kernel's bytes and both signatures alike.

Looked for and not found: anything in kernel-sign that is not deterministic in `sign` or `header` (Ed25519 signs deterministically, RFC 8032: one key and one file give one signature), or that reads the time or the environment.

## Tests

- `make sign-build-host-test`: "the script signed as make does - 3 files the same, byte for byte (1 header, 2 signature) as make's; kernel-sign built for TheTaaJ" - twice, before and after `-fno-ident`.
- It can fail: the host test given another key (`kernel-sign keygen`): kernel-key.h differs at offset 201, both signatures at offset 8.
- `sh -n tools/sign-build-test.sh`; `make -n sign-build-test` with its prerequisites assumed: exit 0.

## Not done

- **The boot** (`make sign-build-test`): for the night. What only it shows: kernel-sign linked and running on TheTaaJ (Monocypher from libc.a), reading a 12 MB kernel and a 10 MB image through the file service, and the same signatures as the host's with the same key.
- **The keyring signing instead** (the plan's other way: the key never on a disk, keyring-pq-1 signs digests): not started; the test key on the test disk is a test's.
- **AArch64**: the script signs AArch64's image on the PC; `sign-build-aarch64.sh` (kernel-sign for `aarch64-unknown-none`) is written, no AArch64 boot runs it.

## The goals

- **Secure:** the signing key stays given and is never made by the build; the boot uses a key of its own, and the tree's key never goes on a disk. The signatures are checked, not only compared.
- **Self-hosting:** the loaders TheTaaJ builds (selfbuild-3) and the kernel signatures they check now both come from TheTaaJ.
- **Microkernel:** no kernel change; kernel-sign is an ordinary C program.

## Testing note

- **Host** (2026-12-22, MaK-WSL, `CARGO_BUILD_JOBS=4`): `make sign-build-host-test` (with iso64 and aarch64-esp built first: user64, kernel64, user-aarch64, kernel-aarch64): "sign-build-host-test: the script signed as make does - 3 files the same, byte for byte (1 header, 2 signature) as make's; kernel-sign built for TheTaaJ", "sign-build-host-test passed". Again after `-fno-ident`: the same.
- **It can fail**: `tools/sign-build-host-test.sh` with a new key: "FAIL: sign-build-host-test: not make's: build/keys/kernel-key.h: both 405 bytes; the first difference at offset 201 build/kernel64.elf.sig: both 72 bytes; the first difference at offset 8 build/aarch64/Image.sig: both 72 bytes; the first difference at offset 8".
- `sh -n tools/sign-build-test.sh`; `make -n sign-build-test -o iso64 -o aarch64-esp -o user64 -o cprogs64 -o tfstool-rs -o llvm64 -o selfbuild-sign-scripts -o build/tools/kernel-sign`: exit 0.
- `python3 tools/lanes-check.py`, `python3 tools/journal-check.py`: pass.
- **Not run:** any boot (a development day): `make sign-build-test` is for the night - one x86_64 boot of up to 15 minutes, `SMP=2 MEMORY=1G`, after llvm64. Not in test64.
