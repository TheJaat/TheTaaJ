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

### 3. pipe-pickle-1 (03c7f0cd4; TheKernel 5a57f892)

Carries unix-named-1 (AF_UNIX names: TYPE_SOCKET nodes, files 3
SockBind 117 / SockConnect 118, TaajFS version 25).

- Kernel: clean merge (abi/src/lib.rs, tcp-test.sh).
- idl/abi.lock: both, in append order (the stack's lines, then
  `files 3 SockBind 117`, `SockConnect 118`).
- docs/items/era-13.md, K203: pipe-pickle-1's longer row (k203-threads-2,
  K264's network items) with the stack's "**Designed
  (`design-j78-k203-1` ...)**" sentence appended.
- taajfs/src/format.rs: both version constants - taajfs-attrs-2's 23
  VERSION_DIR_ATTRIBUTES and 24 VERSION_BIG_ATTRIBUTES (the stack's)
  and unix-named-1's 25 VERSION_SOCKETS; VERSION_NEWEST =
  VERSION_SOCKETS. **Semantic fix**: unix-named-1 left 23 and 24
  "kept for other branches' raises" and `Superblock::is_valid` refused
  them; with both branches in, a volume of 23 or 24 is this code's, so
  that refusal is removed (a volume raised to 24 by a big attribute list
  would otherwise no longer mount). Its test now checks 23, 24 and 25
  are valid; the comment says why.
- taajfs/src/check.rs: the import list of both.
- user/src/bin/shell.rs `prepare`: the stack's restructured input
  (j82-shell-1's `Input::File`/`Input::Text`) with pipe-pickle's
  `Kind::Socket` "is a socket" arm.
- taajfs/src/volume.rs (merged by itself, did not compile): unix-named-1's
  socket quota test called `inode.charge()`; taajfs-attrs-2 gave
  `charge` an `attribute_blocks` argument. A socket has no attribute
  list: `charge(0)`.
- `make idl` run again; idl-check passed. taajfs host tests: all pass
  (490 + 67). The two test-only warnings (volume.rs `watched`,
  slots.rs `mut c`) were in the stack before this merge.
- Found by the build after the merge (user64), two exhaustive matches on
  files' `Kind` that came from stack branches pipe-pickle-1 never saw:
  - fileserver/src/packages.rs `place` (j29-paged-2): `Kind::Socket =>
    Err(Status::NotSupported)`, as unix-named-1's `read` does.
  - user/src/bin/chooser.rs's folder walk (k275-chooser's base in the
    stack): a socket's name is not listed (`Kind::Socket => return`).
  - `cargo build --keep-going` of user: no other. kernel64 built, no
    warnings.

### 4. unix-named-2 (301606db0; kernel and bootloader already in)

- tools/idl/src/lib.rs (doc) and tests.rs: both - k218-wifi-2's
  `secret` marker and unix-named-2's `reserved BYTE`, the stack's first.
  idl's tests pass; `make idl` again; idl-check passed.
- files.idl Open flag 1024 SOCKETS: no other open flag has 1024
  (fileserver/src/lib.rs: VIEW 64, NOFOLLOW 128, HERE 256, TWIN 512,
  SOCKETS 1024).

### 5. k275-chooser-1 (cbbfd703b; TheKernel dd08b987)

- Kernel: chooser-test.sh conflicted (-> e3d62588, rerere recorded):
  - bob's second boot: the stack's Super+L lock steps (k125-lock-1)
    first, then k275's three `fs stall 1 packages|dev|tmp` refusals
    (the unlock leaves the focus on his terminal). Both comment
    bullets kept, in that order.
  - The ann part is the stack's (k279-chooser-1: her own session's
    chooser, the link walk, paint's save).
  - The closing echo: the stack's, with k275's "cchoose (libc) and
    notes (libtaajui) saved and opened files through it".
- Makefile libc-test: both (J122's mask test, then the choice test).
- libc/src/lib.rs: both modules (gpu3d, audio; choice).
- libc kinds: BUFFERED 16 (the stack's), CHOSEN 17 (k275, which had
  already left 16 for BUFFERED). libc/src/window.rs and window.h both;
  the header keeps window-frames-2's TAAJ_WINDOW_FRAME_* outcome names
  (k275's copy of the old TAAJ_WINDOW_THROTTLED/ON_SCREEN/DISCARDED is
  dropped; nothing uses them - glspin.c uses FRAME_THROTTLED), and
  adds k275's TAAJ_WINDOW_PICKED/CANCELLED/FAILED/REFUSED.
- fileserver/src/nodes.rs - **two branches took the same record bit**:
  unix-named-2's `CLIENT = 4` (a node's record carries its client) and
  k275's `WRITTEN_ONLY = 4` (a file opened to write only). Kept both
  with WRITTEN_ONLY moved to **8**; `describe` sets both, `restore`
  accepts `1 | VIEWED | CLIENT | WRITTEN_ONLY` and refuses
  WRITTEN_ONLY on a non-file, as k275 did. `Node` has both `client`
  and `reads`; `Nodes` both `next_client`/`restored_*` and
  `test_requests`; each Node literal sets both. `check` keeps the
  stack's REMOVE_WIPED refusal for views, then k275's CRASH/STALL
  refusal (test_requests, root channels only, not read-only stores).
- `make idl` again. fileserver host tests: all pass (290 + 18);
  libc's choice test passes; kernel64 built, no warnings.
