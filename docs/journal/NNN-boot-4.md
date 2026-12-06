# Secure Boot's second half and measured boot (boot-4, K107)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-04. K107. The tools it needs (`sbsigntool`, `swtpm`, `swtpm-tools`, `tpm2-tools`) were installed by the user on 2026-12-04; entry 259 had left K107 for them.*

## What was missing

UEFI Secure Boot checks one thing: that the loader the firmware runs is signed by a key in its database. The loader then reads `\kernel\kernel.elf` and runs it, whatever it is. So with Secure Boot on, anyone who could write the EFI system partition could still put any kernel there. The chain of trust ended at the loader.

Nothing was measured either. A TPM keeps a running hash of what each stage started (its PCRs), and firmware measures itself and the loader. TheTaaJBoot measured nothing, so a TPM could not tell which kernel had run.

## What was done

**The kernel's signature** (`tools/kernel-sign.c`, new):
- An Ed25519 signature (RFC 8032), made with Monocypher's `crypto_ed25519_*`, the code `ports/monocypher` already carries for the crypto library.
- `FILE.sig` beside the kernel: `TAAJSIG1`, then the 64-byte signature. The magic lets a later format be told apart.
- `keygen` makes a key pair from `/dev/urandom`, the secret file mode 0600; an existing key is kept. `header` writes the public key as `kernel-key.h` for the loader, and rewrites it only when it changed. `sign` checks every signature it makes before writing it. `check` is the same test the loader makes. Files are written through a temporary one and renamed, so a half-written key or signature is never left.
- The key is made once in `build/keys/`. It is never in a repository: they are public. `KERNEL_KEY=` names another, which is what a real installation does. (`make clean` makes a new pair; a disk installed before then has kernels the new loader will not take under Secure Boot.)

**The loader** (`bootloader/src/boot/uefi/verify.h`, new; `main.c`):
- It reads the firmware's `SecureBoot` variable and says `Secure Boot: on` or `off`.
- It checks the kernel's signature against the key built in, with Monocypher compiled into the loader (freestanding: it needs nothing from a C library). It says one of:
  - `kernel signature: good (Ed25519, key <first 8 bytes>)`;
  - `none (\kernel\kernel.elf.sig)`;
  - `does not match`.
- **The rule:** with Secure Boot on, only a good signature boots. With it off, the kernel boots anyway, and the loader says what it found.
- **A/B (K132):** a new kernel being tried whose signature is not good gives way to the good one, as one that never came up would. The try is written off in `boot.state`, the command line's `slot=` letter is changed, and the good kernel is read and checked in turn. A kernel chosen by name from the menu, or the good one, that fails: nothing boots.
- **Measured boot:** the kernel is hashed into PCR 9 with the firmware's TCG2 protocol (`HashLogExtendEvent`, event type EV_IPL, "TheTaaJ kernel"), which also puts it in the event log. Then PCR 9 is read back (`TPM2_PCR_Read`, SHA-256 bank) and printed: `measured the kernel into the TPM: PCR 9 is <hex>`. With no TPM: `no TPM: the kernel is not measured`. A failure is said, never fatal: the measurement is for whoever later asks the TPM, not a check made here.
- **AArch64's loader** (`aarch64.c`) does the same with `\kernel\Image` and `Image.sig`: the same `verify.h`, the same messages and measurement. It has no A/B, so a kernel that is not allowed under Secure Boot does not boot (`EFI_SECURITY_VIOLATION`). `aarch64-esp` signs `build/aarch64/Image` and puts `Image.sig` beside it.
- The loader's Makefile takes `MONOCYPHER` and `KEY_HEADER_DIR` from TheTaaJ's, and has no default for either: a loader that could not check a kernel would boot any kernel under Secure Boot.

**Where the kernel goes, its signature goes:**
- `iso64` and `big64-test` sign the kernel and put the `.sig` on the ESP.
- `put-boot` puts `boot/kernel.elf.sig` on test disks.
- `install` writes it to the installed ESP. It is optional there: an unsigned build still installs, and boots only with Secure Boot off.
- `kernels try FILE` copies `FILE.sig` with the kernel, or removes the slot's old signature: that one is the old kernel's, and would "not match". It says whether the new kernel is signed.

## How it was checked

- **`tools/kernel-sign.c` on the host:**
  - a signature made, checked;
  - a copy with one byte appended refused;
  - the header compiled and compared byte for byte with the public key;
  - Python's `cryptography` (its own Ed25519) verified a signature it made: the format is RFC 8032's.
- **`secureboot64-test`** (new, in `make test64`): OVMF's Secure Boot firmware (`OVMF_CODE_4M.snakeoil.fd`, Debian's test key enrolled), a TPM 2.0 from `swtpm`, four boots:
  1. **signed:** the loader signed with the test key (`sbsign`). It ran, said `Secure Boot: on` and `kernel signature: good (Ed25519, key 7ad5b62ab69a067f)` - the build's key, compared by the test with `build/keys/kernel.key.pub` - and `measured the kernel into the TPM: PCR 9 is c3a134bf...`. The test computes SHA-256(32 zero bytes, SHA-256(the kernel)) on the host; they are the same. The kernel started (its memory map; ACPI's table list even has `TPM2`).
  2. **unsigned:** the loader as built. The firmware: `BdsDxe: failed to load Boot0002 ... Access Denied -- rejected probably by Secure Boot`, and no TheTaaJBoot line.
  3. **tampered:** the signed loader, one byte in the middle of the kernel changed, the signature the original's. `kernel signature: does not match: not booting it under Secure Boot`, then `the kernel is not signed by this loader's key (status 0x800000000000001a)` (EFI_SECURITY_VIOLATION). No memory map: the kernel never ran.
  4. **off:** plain OVMF, no signature on the ESP. `Secure Boot: off`, `kernel signature: none (\kernel\kernel.elf.sig): booting it, as Secure Boot is off`, the same PCR 9, and the kernel started.
  
  Passed on its second run (bug 3), and again, in 32 s, after bug 4's fix, with no QEMU or swtpm left running.
- **`aarch64-secureboot-test`** (new, in `make test64`): the same four boots on AAVMF's Secure Boot build (`AAVMF_CODE.snakeoil.fd`, the same Debian test key), emulated, the TPM on virt's memory-mapped `tpm-tis-device`; the ESP a virtio disk. Passed in 31 s:
  1. **signed:** `Secure Boot: on`, `kernel signature: good (Ed25519, key 7ad5b62ab69a067f)`, `PCR 9 is f57d94c3...` - the host's computation for `Image` - and the kernel read its device tree (`[tree] cpus 1`).
  2. **unsigned:** `BdsDxe: failed to load Boot0002 ... Access Denied -- rejected probably by Secure Boot`.
  3. **tampered:** `does not match: not booting it under Secure Boot`, then status 0x800000000000001a; the kernel never ran.
  4. **off:** `Secure Boot: off`, `none (\kernel\Image.sig): booting it, as Secure Boot is off`, and `no TPM: the kernel is not measured` - Debian's plain AAVMF is built without TCG2, so this boot also tried the loader's path for a machine with no TPM. The kernel started.
- `ab64-test` (its `kernels try` line now ends `KiB, signed`) and `install64-test` (the installed ESP has `kernel/kernel.elf.sig`, the same as `/boot`'s): passed.
- `boot64-uefi-test`, `uefi-menu64-test`, `uefi-place64-test`, `big64-test`, `aarch64-uefi-test`, `aarch64-menu-test`: passed. `aarch64-uefi-test` first failed, before the AArch64 half was in: `KEY_HEADER_DIR is not set` - the loader's Makefile refusing to build a loader that could not check a kernel, as meant; `aarch64-esp` passes it now.
- Then the whole `make test64` (below).

## Bugs

1. **`kernel-sign sign` wrote no signature** (found by its first run). It wiped the secret key before checking the new signature with the key's public half, so the check always failed: "the signature made does not check". Fixed by wiping after the check. Its next run: signed, checked, tampered copy refused.
2. **The header had no commas between its lines** (seen in its first output). Fixed in the separator; the header then compiled and matched the key.

3. **`secureboot64-test` could not sign the loader** (its first run: `FAIL: sbsign could not sign the loader`). Debian's test key, `/usr/share/ovmf/PkKek-1-snakeoil.key`, is kept encrypted; `sbsign` asked for a passphrase on a terminal there was none of. The passphrase is `snakeoil` (Debian's own tests use it). The test now decrypts the key with `openssl pkey -passin pass:snakeoil` into its own directory, and signs with that. Next run: `Signature verification OK`, and all four boots as above.
4. **`secureboot64-test` left its four QEMUs running** after it passed. Found when the next tests waited on make test64's lock for minutes: `ps` showed four `qemu-system-x86_64 ... OVMF_CODE_4M.snakeoil.fd` processes, and `/proc/PID/fd` had `/tmp/taaj-test64.lock` open in each. The cause: QEMU runs under `boot-slots.sh`, which waits for a boot slot and then runs it as a child, so the `$!` the test killed was the wrapper and QEMU went on, holding the slot and the lock it had inherited. `aarch64-menu-test.sh`, `uefi-menu-test.sh` and `ab-test.sh` had met this already and quit QEMU through its monitor. The test now does the same: `-monitor unix:...`, `quit` sent with `nc`, and a kill only when that fails. Proof: its rerun left no QEMU behind (below).

5. **`make iso64` stopped once main had `mkiso` (iso-1)** - boot-4's night test, 2026-12-06, failed in `test64-shared` after 1 min 21 s: `mkiso: kernel/kernel.elf.sig: not a name ISO 9660 can hold (A-Z, 0-9, _ and one dot; at most 30)`. The cause: the signature was written beside the kernel in `build/iso64/kernel/` (and `build/big64/kernel/`), the tree the ISO is made of. xorriso, before iso-1, took the name; TheTaaJ's own writer holds to ISO 9660's one dot. Nothing reads the signature from the ISO's own files: the UEFI loader reads it from the ESP (`efiboot.img`) and `install` from `/boot` on a disk. The fix: `kernel-sign`'s output is moved out of the tree at once, to `build/kernel64.elf.sig` (`KERNEL64_SIG`) and `build/big64-kernel.elf.sig` (`BIG64_SIG`), and the ESP and `put-boot` copy it from there under its old name. Proof: `make iso64` built `build/image64.iso`, its ESP has `\kernel\kernel.elf.sig` (72 bytes); then the night test.

6. **`stage2-test` could not link its tests** - boot-4's night test, try 2, 2026-12-06: `clang: error: no such file or directory: '.../host-tools/llvm-23.1.5/lib/clang/23/lib/i386-unknown-linux-gnu/libclang_rt.builtins.a'`. The cause: since llvm-23b the host LLVM 23 is first on PATH for every make below the top one, and stage 2's host tests are 32-bit programs linked with clang's own i386 builtins (`-print-libgcc-file-name`); LLVM 23 here is built without compiler-rt, so the path it names does not exist. It showed only now because boot-4 changed the bootloader and the tests were relinked; on main they were still built from before. The fix, as `tools-check` and `libc-test` have it: the bootloader's test make runs with `SYSTEM_PATH` (the system's clang), set on its command line only, so `iso64`, a prerequisite, is built as before. Proof: with `bootloader/build/tests` deleted, `make stage2-test`: "stage2 host tests: 181 checks, 0 failed".

7. **`rustc64-test` failed on main: `merge-item` had numbered LLVM's code** - boot-4's night test, try 2, both runs: `2 out of 2 hunks FAILED -- saving rejects to file utils/TableGen/X86ModRMFilters.h.rej`. The cause: at rustc-1's merge (2063ff0a, entry 347) `merge-item.py` gave the journal number to every `NNN` on the lines the branch added - and LLVM names a field `NNN` in `utils/TableGen/X86ModRMFilters.h`. Three lines of `ports/rustc/llvm-taaj.patch` became `347`, and the patch no longer met rustc's LLVM. rustc-1's own test had passed: the numbering is done after it. llvm-23b's merge (a1c76a06, entry 340) had done the same to `ports/llvm` (`X86ModRMFilters.h`, `fpbits_str.h`); rustc-1's patch was made from that tree, so it carries those `340`s on purpose, to build the same LLVM - left as they are (the user's choice: the self-hosting work is finished and must not change; for TheJat-WSL, in `who-does-what.md`). The fix, the user's yes (2026-12-06): `llvm-taaj.patch` is rustc-1's own again, byte for byte (`git diff origin/rustc-1` is empty), and `merge-item.py` no longer numbers anything under `ports/` or in a `.patch`/`.diff` file (`upstream()`). Proof: `tools/build-rustc.sh` (the tree only) unpacked and patched rustc 1.100.0 with no reject, its `X86ModRMFilters.h` the same as `ports/llvm`'s; `upstream()` checked on six paths; then the night test. Then TheJat-WSL's fix-rustc-patch (entry 348) did it properly: `ports/llvm` is upstream's again and the patch has no `X86ModRMFilters.h` part; boot-4 took main's patch at its merge of main, and main has this `upstream()` word for word.

## What is left

- The kernel does not read the TCG event log or the PCRs itself. Attestation, a program proving to another machine which kernel runs, would build on that.
- The loader's own signing for a real machine: the user's db key, with `sbsign`. The test signs with Debian's public test key, which is fine for a test and worthless for anything else.
- Its merge waited on `rustc64-test` (TheJat-WSL's, the user's choice, 2026-12-06; fixed in entry 348 - MaK-WSL's rustup had `rust-src`, and rustc wrote its local path into panic locations): with bugs 5-7 fixed, every other part of test64 passed (night test of 2026-12-06, 105 min, retried once), and `rustc64-test` failed the same way three times - TheTaaJ's rustc writes taajfs's rlib 2340404 bytes long, rustup's 2340536. It fails on main here too, so it is not this branch's; what was measured is in `who-does-what.md` (MaK-WSL's note for TheJat-WSL, item 9).

## Testing note

- `make secureboot64-test`: the four boots, logs in `build/secureboot64/boot-*.log`.
- `make aarch64-secureboot-test`: the same four on AArch64 (AAVMF, emulated), logs in `build/secureboot-a64/boot-*.log`.
- `tools/kernel-sign check build/keys/kernel.key.pub build/iso64/kernel/kernel.elf`: exit 0.
