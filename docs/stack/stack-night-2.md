# stack-night-2: round 2 of the combined test branch

2026-12-26, MaK-WSL, in ~/projects/TheTaaJ-wt-vk. Round 2 on top of
stack-night-1 (TheTaaJ caa700246, TheKernel cc28ac63, TheBootloader
63a6576; see stack-night-1.md for round 1's merges, its full test64 -
26 of 330 failed - and the fixes since). Not pushed, nothing mailed.

How each merge was made, as in round 1: the branch's kernel (and
bootloader) commit merged with `--no-ff` into the submodule's local
`stack-night-2` branch first, then `git merge --no-ff --no-commit
origin/BRANCH` in TheTaaJ, the submodules added at those merges.
Generated files (docs/protocols, protocols/include, protocols/src) are
never resolved by hand: `make idl` writes them from the resolved idl/.
rerere is not on in TheTaaJ (its rr-cache would be in the user's
checkout's .git), so every resolution is written here.

After each merge kernel64 and user64 were built (no warnings) before
the next.

## Merges

### 1. j102-kernel-1 (389de0466; TheKernel 439f6cb9, TheBootloader e5790fa)

The 64 MiB EFI system partition (the user's decision), keyring v13,
TPM re-seal. j102-kernel-1 had merged an earlier stack-night-1
(f9d277407), so only what came after that was new.

- Kernel and bootloader: clean merges.
- user/src/bin/kernels.rs: j102 moved `State` (boot.state's parse and
  text) to taajfs::boot_state; the stack had fixed `State::parse`'s
  eager `then_some` there (round 1, `left - b'0'` underflow). Took
  j102's side (State gone from kernels.rs) and carried the fix to
  taajfs/src/boot_state.rs `State::parse` (`.then(|| ...)`, comment
  saying why).
- Makefile: merged by itself; ESP64_KIB stays 32768 (the ISO's El
  Torito and the boot disk image; j102 keeps those at 32 MiB), and
  install.rs's ESP_SECTORS is now 64 MiB with ab-test, tpm-update-test,
  install-test and efi-test following.

### 2. trylock-fix-1 (281cc78de; kernel and bootloader already in)

The same one-line sync.rs fix as the stack's 45db571ea. One copy kept:
trylock-fix-1's (`if self.lock.try_lock() { Some(..) } else { None }`,
its doc comment and its two in-file tests, run by libc-test). The
stack's inline comment dropped; its doc comment now names 45db571ea
and the stack's own test (fileserver/tests/sync_lock.rs), which stays.
`rustc --test user/src/sync.rs`: 2 passed.
