# stack-night-3: round 3 of the combined test branch

2026-12-27, MaK-WSL, in ~/projects/TheTaaJ-wt-k185. Round 3 on top of
stack-night-2 (TheTaaJ ac9c354c8, TheKernel 6e6690ec, TheBootloader
37781ff; see stack-night-2.md for round 2's merges, its full test64 -
45 of 329 failed, causes A-Q - and the fixes since). Merges and checks
only, no boots (the test lock was in use by other proof runs). Not
pushed, nothing mailed.

How each merge was made, as in rounds 1 and 2: the branch's kernel (and
bootloader) commit merged with `--no-ff` into the submodule's local
`stack-night-3` branch first, then `git merge --no-ff --no-commit
origin/BRANCH` in TheTaaJ, the submodules added at those merges.
Generated files (docs/protocols, protocols/include, protocols/src) are
never resolved by hand: `make idl` writes them from the resolved idl/.
rerere is not on, so every resolution is written here.

After each merge kernel64 (which builds user64 first) was built with
no warnings before the next.

## Merges

### 1. followups-1 (29bf82655; TheKernel 8e1dc7c0)

- Kernel: clean merge. TheTaaJ: clean but for the kernel pointer.

### 2. usb-hotplug-fix-1 (7e016281a; TheKernel a225075b)

Fixes round 2's cause H (vconsole stopped before the last lines).
Clean merge.

### 3. logd-stop-2 (c1e055a2b; TheKernel 4962e3ed)

On usb-hotplug-fix-1. Clean merge.

### 4. bugfix-3-1-sk (8cd63945e; TheKernel 7c614d35)

The resolved merge of small-kernel-1 and bugfix-3-1, in place of both.
Checked first: origin/small-kernel-1 (c9773df66) and origin/bugfix-3-1
(ed7e6cbb7) are ancestors of bugfix-3-1-sk, and their kernels
(70252ba4, 7337c6df) ancestors of 7c614d35. Clean merge.

### 5. small-tools-1 (0830ebb2b; kernel already in)

Clean merge.

### 6. small-power-1 (a2b5e31f7; TheKernel b703689a) -> TheKernel e608219c

- kernel64/scripts/chooser-test.sh: the first checks after "the chooser
  service did not start". small-power-1 (K279) made paint's save ask
  for PNG files only ("kinds png") and checks the display's "asks for a
  file to save (kinds png): passed to the file chooser"; the stack
  counts 14 chooser windows (choices 1-6, edit's two, cchoose's four,
  notes' two - k275-chooser-1), small-power-1 8. Kept small-power-1's
  two lines (the kinds) and the stack's count of 14 with its message.
  The later lines merged by themselves (bob's and ann's checks allow
  the optional "(kinds ...)").
- idl/abi.lock: both, in append order (the stack's keyring 13 ...
  files 3 DropCache, then `chooser 1 ForwardKinds 4` and `window 1
  ChooseKinds 30`). window's 30 is unique (small-power-1 left 24-29
  for K233's popups), chooser's 4 too. `make idl`; idl-check passed.

### 7. small-display-1 (e0e9a382d; TheKernel 31deea54)

- user/src/bin/usbhid.rs: the stack's K76 `links` (one per controller,
  from handle 4) with small-display-1's `keys::Out::new("usbhid",
  abi::display::KEY_FROM_USB, ...)` (the key's source). small-display-1's
  `second` dropped: the stack's links replace it. Every `keys::Out::new`
  (usbhid, btd, hid, kbd) passes a source.

### 8. small-audio-1 (b8fe24071; TheKernel 89710c9a)

- servicefile/src/settings.rs GUARDED_PREFIXES: both - the stack's
  "power.suspend-wait" (keyd-lock-1) and small-audio-1's "user." and
  "audio.machine-volume" (K237). The doc list has all three.
- servicefile/src/tests.rs: the same list asserted, and the names
  checked guarded are both sides'. servicefile's tests pass (62 + 9).

### 9. small-term-1 (191914128; kernel already in)

Clean merge.

### 10. big-disks-hib-1 (855a32bc1; TheKernel bbd02a28)

- user/src/bin/hibernate.rs: big-disks-hib-1 moved hibernate's crypto
  from `Audited` to `crypto::Chosen` (K180, the same bytes). The stack's
  side has `NotResumed` (devices::hibernate import) and keyd-lock-1's
  `key` returning bool plus `image_key` (HKDF through
  keyring::hibernate_image_key). Kept the stack's code with every
  `Audited` made `Chosen` - the argon2id and `hibernate_image_key::<Chosen>`
  too, so no hibernate crypto is left on Audited, as the branch meant.

### 11. big-usb-fault-1 (ec5b4ae26; TheKernel 77e9392c) -> TheKernel 81c51ad7

- The kernel merged with no conflict but did not build: **two
  `mm::try_map_mmio`** - platform-dev-1's (round 2: None for addresses
  past the machine's physical limit, or that wrap; it panicked on a full
  window or a map error) and big-usb-fault-1's (None for a full window
  or a map error, pages mapped before the failure taken back). Joined
  in one (TheKernel 81c51ad7): the physical-limit check first, then
  big-usb-fault-1's body. `map_mmio`'s panic message now says "past
  this machine's physical addresses, or the MMIO window full".

### 12. big-pm-1 (9fa20a621; TheKernel 205ba0d1) -> TheKernel 022fab33

- kernel64/src/devices.rs `power`, back in D0: the stack's restore
  (k221-rest-2's reviews: bus mastering back only for a driver that
  holds it and may, decided under the device's master lock - the
  four-argument `pci::restore_config`) first, then big-pm-1's MSI-X
  entries written again (`restore_msix_of`) and the MSI message
  (`restore_msi_of`). big-pm-1's own three-argument restore dropped.
- `msix_entry_to_new_line`: the stack's `mm::try_map_mmio(..)?`
  (platform-dev-1: no panic on a table past the machine's addresses)
  with big-pm-1's `MsixEntry { function: address, .. }` (whose entry,
  for `restore_msix_of`).

### 13. big-net-pool-1 (61b1d0e08; kernel already in)

Clean merge.

### 14. k218-eap-2 (51703f518; TheKernel 82963402)

- idl/keyring.idl: k218-eap-2 raises keyring to **15** (keyring.wifi's
  `wifi.eap.*` keys may be P-256; such a key signs only a TLS 1.3
  client CertificateVerify). The protocol's first comment line: the
  stack's (tpm-forget-2's "15 NOT_MOVED" status) with k218-eap-1's
  "Still version 12" sentence and k218-eap-2's "Version 15" sentence put
  in at their places. `protocol keyring 15`.
- idl/abi.lock: both, in append order (the stack's gpu, files, chooser,
  window lines, then wlan 4 and keyring 15).
- taajfs/src/boot_state.rs `State::parse`: the same fix on both sides
  (`then`, not `then_some`); the stack's comment kept.
- Generated files (docs/protocols/keyring.md, protocols/...): `make
  idl`; idl-check passed. keyring's host tests: 78 passed.

### 15. k218-auth-1 (9338200bf; TheKernel ebce0325)

On k218-eap-2. Clean merge.

### 16. k233-popup-1 and qt-popup-2: held, then merged after the rest (26, 27)

k233-popup-1's libc event kinds TAAJ_WINDOW_POPUP_DONE 17 and
TAAJ_WINDOW_PLACED 18 took the stack's TAAJ_WINDOW_CHOSEN 17
(k275-chooser-1). Stopped and asked; the coordinator's answer: 18 and 19.

### 17. ssh-ecdsa-1 (2ffc65541; TheKernel 3ec6f728)

- user/src/bin/keyd.rs, Open's kind check: both - keyring.wifi's
  `wifi.eap.*` signer (k218-eap-1/2: `keyring::wifi_signs(kind)`) and
  ssh-ecdsa-1's keyring.host rule (`keyring::host_key_allowed(name,
  kind)`: P-256 for `host.ecdsa-*`, else Ed25519) in place of the old
  `host && kind != Kind::Sign`. The comment names both.
- idl/login.idl (merged by itself): Check's key may be a 65-byte P-256
  point; a comment only. `make idl`; idl-check passed.

### 18. k261-rest-1 (a2da36e17; TheKernel e977b942)

Clean merge.

### 19. clean-pager-1 (7714ef21b; TheKernel 33bb9872)

On k261-rest-1. Clean merge. abi::pager's CLEAN (4) is a MEMORY_PAGED
flag (beside SWAP 1, ZERO 2, FILE 8), not a message to the pager:
DROP's 4 (round 2) is in the other set (FILL 1, STORE 2, FORGET 3,
DROP 4) - no clash.

### 20. k157-cpu-power-1 (d1171c913; TheKernel 6148ebfb) -> TheKernel 6f525bdb

clean-pager-1 and k157-cpu-power-1 each add one kernel handle offered
to init, in the same places:
- Kernel: ipc.rs `Object::CleanPages` and `Object::CpuPower`;
  `offer_clean_pages` then `offer_cpu_power` and `cpu_power` (the
  conflict had cut offer_clean_pages' closing braces: put back);
  lib.rs `pub mod dtime` and `pub mod cpupower`; main.rs both offers,
  at both start_init sites. call::CPU_POWER is 116, the highest.
- user/src/bin/init.rs: both handles (`clean_pages`, `cpu_power`), both
  messages, both named entries, both facts; **`named` is 187** (each
  branch made 185 186; git merged the identical size line silently).
- servicefile/src/lib.rs FACTS: both. servicefile/src/tests.rs: both
  checks (clean-pages fs/mnt/packages only, last and `if clean-pages`;
  cpu-power cpupower's alone, at handle 0). servicefile's tests pass.

### 21. k243-sensors-1 (d55d8acea; TheKernel 032283a2)

Clean merge.

### 22. taajfs-fallback-1 (c34c39af7; kernel already in)

Clean merge.

### 23. j102-pkg-1 (b5613394f; TheKernel 4505321c, TheBootloader 87ff4ce) -> TheBootloader c53ed6e

- TheBootloader 87ff4ce (stack-night-1's bootloader merged into
  j102-pkg-1) merged into the stack's 37781ff: no conflict.
- taajfs/src/boot_state.rs `State::parse`: j102-pkg-1's (`left` 0 or 1
  only: a try is one start) with the stack's comment on `then`.
- user/src/bin/init.rs:
  - WATCHED_OWN **15**: the stack's 14 (base 11, k261-cargo-2's
    build-code, platform-dev-1's platform.gpio and platform.i2c) and
    j102-pkg-1's `kernels good` (its 12, from 11). The doc says all.
  - After "everything has started": the stack's platform-handle seal
    (platform-dev-1's reviews, `seal_at`) kept; the immediate
    `start_kernels` dropped - j102-pkg-1 marks the kernel good only
    after pkgboot's grace (`pkg_boot_said`), its comment and code kept.
  - The loop's wake: the stack's `.min(seal_at...)` and j102-pkg-1's
    pkgboot "up" and grace wakes.
- pkg/src/system/tests.rs: both sides' tests; the stack's three
  (a_plan_changes_at_most_its_most_files and the two after) call
  `at_boot(&mut disk, None)` (j102-pkg-1 gave at_boot the booted slot;
  None: no kernel in those plans). pkg's tests: 129 passed; taajfs
  boot_state's 10 passed.

### 24. k275-theme-1 (29e536942; TheKernel 5b846add)

- The toolkit's version: small-power-1 made it 3.0 (merge 6),
  k275-theme-1 2.3, both from 2.2. As k275-theme-1's own journal says
  for this order, its additions are **3.1**: `gui::toolkit::VERSION`
  (3, 1), the lock written again (`TOOLKIT_LOCK=write cargo test --test
  toolkit_api` in gui/: the union - small-power-1's App items,
  k275-theme-1's Role, Metric and Theme items), the guide's history row
  "3.1" after 3.0 and its other "2.3"s (docs/app-guide.md, toolkit.rs's
  doc comments) made 3.1. toolkit_api passes (5) with and without
  TOOLKIT_LOCK=write; gui's lib tests 401 passed. libtaajui 1.3 is
  k275-theme-1's (no other branch raised TAAJ_UI_VERSION_MINOR).

### 25. cmake-hang-1 (a00a204e3; TheKernel 1e1bfdec) -> TheKernel ba1fa2c4

(Added by the coordinator.)
- kernel64/src/threads.rs `Thread::new`: both new fields (the stack's
  `call: None`, cmake-hang-1's `note: Slot::new()`).
- `report_all`: **two rewrites of one function**. The stack's
  (k223-arm-2's leftover, via this round) lists the threads in batches
  copied onto the stack with the table's lock only tried, and allocates
  nothing - it is the watchdog's NMI report too. cmake-hang-1's (on
  stack-night-2) collected a Vec of Strings under `THREADS.lock()` and
  printed each thread's wait note. Kept the stack's, with cmake-hang-1's
  note added: `Line.note: Option<waitnote::Described>`, read under the
  table's lock with `t.note.read(crate::ipc::look_wait)` (only tries
  locks), printed after the lock is let go as "waits ..." through
  `crate::ipc::find_holders` (no allocation). A Described is some 450
  bytes, so the batch is **4 threads, not 8** (the NMI's stack is
  16 KiB); `lines` is made with `core::array::from_fn` (Described is
  not Copy). The doc comment says why.
- TheTaaJ: clean (libc's write_stream on the stack).

### 26. k233-popup-1 (ea0ebee14 + 748de513d; TheKernel 09851c0c) -> TheKernel c343ad30

- **748de513d**, its own commit on k233-popup-1, marked "for
  k233-popup-1 (TheJat-WSL to carry)": TAAJ_WINDOW_POPUP_DONE **18**
  and TAAJ_WINDOW_PLACED **19** (libc/include/taaj/window.h,
  libc/src/window.rs). Checked first: no origin branch uses 18 or 19 in
  either file (TAAJ_WINDOW_OTHER is 0). Every user goes by name
  (cwindow.c, ports/qt/qpa, display), so nothing else changes. The stack
  merged 748de513d (which holds ea0ebee14).
- idl/window.idl, gui/src/protocol.rs: both (small-power-1's ChooseKinds
  30 / CHOOSE_KINDS, k233-popup-1's Popup 24 / POPUP). idl/abi.lock:
  both, in append order. `make idl`; idl-check passed. The window
  protocol's events PopupDone 28 and Placed 29 are unique.
- libc/src/window.rs: kinds both; `taaj_window_open` through
  k233-popup-1's `made`, which now sets the stack's CWindow fields
  (choice, picked, file, taken); the event match has both Chosen and
  PopupDone/Placed.
- libc/include/taaj/window.h: CHOSEN 17, then the popups' 18 and 19.
- user/src/app.rs: the stack's ignored events (Dropped is handled
  elsewhere since small-power-1) and k233-popup-1's PopupDone, Placed.
- user/src/bin/display.rs: `Client` has the stack's `upload`,
  `texture_refused` and k233-popup-1's `placed`; all three literals
  set them (the popup's own one - found by the build - too).
- protocols/src/tests_display_window.rs: 43 cases (38 + the stack's 2 +
  k233-popup-1's 3), both encoders. protocols' tests: 54 passed.

### 27. qt-popup-2 (4f4460df7; kernel as k233-popup-1)

Clean merge; the kinds stay 18 and 19.

### 28. round2-fixes-1 (f68059720; TheKernel 0a343aca) -> TheKernel a84acd09

TheJat-WSL's fixes for round 2's D, K, N, O and ab64's efi ping.
- abi::job_terminal APART = 4 (D): ops SET 0, GET 1, CHECK 2, SIGNAL 3,
  APART 4 - no other origin branch has an op 4 there.
- tools/build-rustc-dynamic.sh (N): the stack's k261-rest-1 loop over
  both TheTaaJ sections (x86_64 and aarch64, `$TARGET`) with
  round2-fixes-1's linker replacement (taaj-ld/lld -> the host's lld,
  `$HOST_LLVM` passed in) inside the loop, for each section. Both
  sections of ports/rustc/bootstrap.toml name taaj-ld/lld.

### 29. hold-rekeep-1 (90a37b20f; TheKernel 428d4780)

Clean merge.

## Fixes on the stack found by the checks

- **fileserver (k275-chooser-1's test, small-power-1's change)**:
  nodes.rs' write-only test passed `&mut [u8; 8]` to `serve_into`, whose
  buffer small-power-1 (K281) made `impl IntoMemory + ?Sized` - which
  `[u8; 8]` is not. The test gives a slice (`&mut into[..]`), as the
  other READ_INTO test does (63f31251a).
- **devices' table test**: `the_real_table_reads_and_agrees_with_the_drivers`
  counted 22 rows; the stack had 22 and big-usb-fault-1 added EHCI's
  (K76): 23 (5cedcb510).
- **users' remote tests (ssh-ecdsa-1)**: two `ssh::Config` literals
  without `host_keys`, which ssh-ecdsa-1's review added after them - they
  did not compile on ssh-ecdsa-1 itself either. `host_keys:
  String::new()` (ssh's own order) (e5f1375e5). For TheJat-WSL to
  carry in ssh-ecdsa-1.

## Checks after the merges

- Builds, no warnings: user64, cprogs64, kernel64, user-aarch64,
  kernel-aarch64 (with cprogs-aarch64), kernel-riscv64.
- idl-check passes; lanes-check ("every open item is in one lane"),
  journal-check (238 unnumbered entries, each its own, each with its
  testing note), ready-check ("ready", without unsafe-check) pass.
- kernel64-test passes, libc-test in it (ld128's 17 functions within
  bounds), after the three fixes above; kernel64's host tests (1357,
  waitnote's among them, cmake-hang-1) pass. Its test builds print 23
  warnings, all in branches' own test code (unused `mut`, `pages`
  never read, sync.rs's futex functions in fileserver's sync_lock test,
  volume.rs `watched`, and hold-rekeep-1's held.rs:313 `now` never
  read - new this round), none from a resolution here.
- Duplicate scan: 115 kernel calls, none repeated (CPU_POWER 116 the
  highest); abi::job_terminal's ops 0-4 unique (APART 4, no other
  branch has an op 4); abi::stream's tags unique; abi::pager's sets
  each unique (CLEAN is a MEMORY_PAGED flag beside DROP's message 4);
  no request number repeated in any idl/*.idl; no (protocol, version,
  number) in abi.lock with two names; the window protocol's
  server-to-program kinds unique (PopupDone 28, Placed 29); libc's
  window kinds 0-19 unique (CHOSEN 17, POPUP_DONE 18, PLACED 19).
- No boots (the test lock was in use).
- not-in-stack.sh: three DONE branches not in - init-watchdog-1
  (57b32edb4, mail 592; to come later), k228-rest-1 (88a10bf2c, mail
  593) and k252-rest-1 (16797ae08, mail 594), both new since the list.

## The last three (the coordinator), then the freeze

### 30. init-watchdog-1 (57b32edb4; TheKernel 2004dd52)

Clean merge. It keeps both things the coordinator named: `taaj::NAMES_AT_HEAPS`
off (user/src/lib.rs - k286-2's swappable service heaps), and `Paged`'s
pages as an IrqLock (kernel64/src/memory_object.rs).

### 31. k228-rest-1 (88a10bf2c; TheKernel ce8120e7)

- user/src/nic_service.rs, the driver's loop: the stack's idle sleep
  (big-net-pool-1: woken for a ring's frame, nothing looked at while
  asleep, the idle accounting), with k228-rest-1's
  `card.receive_pairs(.., pair ..)` in place of `card.receive`.

### 32. k252-rest-1 (16797ae08; TheKernel 651c89ce) -> TheKernel 6149e92d

- kernel64/src/threads.rs `Thread::new`: the stack's fields (`call`,
  cmake-hang-1's `note`) and k252-rest-1's `user_gs` (x86_64).

### For hold-rekeep-1 (9192fde7c)

fileserver/src/held.rs's long-burst test: `let mut now;` - the 0 it was
given was never read (the test-only warning of the checks above).

## The freeze

After k252-rest-1 nothing else goes in (the coordinator). Each branch's tip, and its kernel and bootloader, checked as ancestors of the stack's TheTaaJ, TheKernel and TheBootloader:

| Branch | TheTaaJ | TheKernel | TheBootloader | In |
|---|---|---|---|---|
| followups-1 | 29bf82655 | 8e1dc7c0 | 37781ff | yes |
| usb-hotplug-fix-1 | 7e016281a | a225075b | 37781ff | yes |
| logd-stop-2 | c1e055a2b | 4962e3ed | 37781ff | yes |
| bugfix-3-1-sk | 8cd63945e | 7c614d35 | 37781ff | yes |
| small-kernel-1 | c9773df66 | 70252ba4 | 63a6576 | yes |
| bugfix-3-1 | ed7e6cbb7 | 7337c6df | 37781ff | yes |
| small-tools-1 | 0830ebb2b | cc28ac63 | 63a6576 | yes |
| small-power-1 | a2b5e31f7 | b703689a | 63a6576 | yes |
| small-display-1 | e0e9a382d | 31deea54 | 63a6576 | yes |
| small-audio-1 | b8fe24071 | 89710c9a | 63a6576 | yes |
| small-term-1 | 191914128 | cc28ac63 | 63a6576 | yes |
| big-disks-hib-1 | 855a32bc1 | bbd02a28 | 63a6576 | yes |
| big-usb-fault-1 | ec5b4ae26 | 77e9392c | 63a6576 | yes |
| big-pm-1 | 9fa20a621 | 205ba0d1 | 63a6576 | yes |
| big-net-pool-1 | 61b1d0e08 | 08de3a2d | 37781ff | yes |
| k218-eap-2 | 51703f518 | 82963402 | 6fbb513 | yes |
| k218-auth-1 | 9338200bf | ebce0325 | 6fbb513 | yes |
| ssh-ecdsa-1 | 2ffc65541 | 3ec6f728 | 6fbb513 | yes |
| k261-rest-1 | a2da36e17 | e977b942 | 37781ff | yes |
| clean-pager-1 | 7714ef21b | 33bb9872 | 37781ff | yes |
| k157-cpu-power-1 | d1171c913 | 6148ebfb | 37781ff | yes |
| k243-sensors-1 | d55d8acea | 032283a2 | 37781ff | yes |
| taajfs-fallback-1 | c34c39af7 | cc28ac63 | 63a6576 | yes |
| j102-pkg-1 | b5613394f | 4505321c | 87ff4ce | yes |
| k275-theme-1 | 29e536942 | 5b846add | 37781ff | yes |
| cmake-hang-1 | a00a204e3 | 1e1bfdec | 37781ff | yes |
| k233-popup-1 | ea0ebee14 | 09851c0c | 63a6576 | yes |
| qt-popup-2 | 4f4460df7 | 09851c0c | 63a6576 | yes |
| round2-fixes-1 | f68059720 | 0a343aca | 37781ff | yes |
| hold-rekeep-1 | 90a37b20f | 428d4780 | 37781ff | yes |
| init-watchdog-1 | 57b32edb4 | 2004dd52 | 37781ff | yes |
| k228-rest-1 | 88a10bf2c | ce8120e7 | 37781ff | yes |
| k252-rest-1 | 16797ae08 | 651c89ce | 37781ff | yes |

k233-popup-1 came in through 748de513d (its kinds 18 and 19), which
holds its tip.

## Checks on the frozen stack

- Builds, no warnings: user64, cprogs64, kernel64, user-aarch64,
  kernel-aarch64, kernel-riscv64.
- idl-check passes; lanes-check, journal-check (241 unnumbered entries,
  each its own, each with its testing note), ready-check pass.
- kernel64-test passes, libc-test in it; its test builds' warnings are
  the branches' own test code, as above, without hold-rekeep-1's.
- Duplicate scan: 115 kernel calls (116 the highest), none repeated;
  abi::stream's 8 tags unique; no idl request number repeated; abi.lock
  has no (protocol, version, number) with two names; the window events
  unique; libc's 20 window kinds unique; init's named table 187.

## Smoke boots on the pushed stack (767bf285d / 6149e92d / c53ed6e)

Under the lock, one at a time, all passed: boot64-test (1036 s),
aarch64-test (218 s), gui64-test (230 s), swap64-test (151 s),
cmake64-test (606 s).

## The full test64 (2026-12-27, 14:55:15Z - 18:53:41Z)

`flock /tmp/taaj-test64.lock nice -n 19 make -k test64` on 767bf285d
(TheKernel 6149e92d, TheBootloader c53ed6e), KVM, TEST_JOBS=12. `df /`
used went from 275 GB to 303 GB at most (the stop line was 328 GB) and
back to 274 GB; /tmp stayed at 56%. No hang held the boot slots this
time: nothing was ended by hand, and no QEMU ran outside the lock.

- **3 h 58 min 26 s. 333 parts: 318 passed, 15 failed** (round 2: 329
  parts, 284 passed, 45 failed). The logs are kept in
  build/test64-failed-logs, the times in build/test64-times.
- Every part on the coordinator's watch list passed but the ones named
  below: swap64 (408 s), swaplimit64 and aarch64-swaplimit, heapswap64,
  memmanager64 (322 s, init-watchdog-1); the cmake trio and
  aarch64-cmake/-cxx (585, 386, 544, 410 s, cmake-hang-1); fsbench64
  (316 s, hold-rekeep-1: no "could not be kept" line anywhere, cause G
  gone); debug64, pages64, aarch64-pages, ab64 (round2-fixes-1);
  hibernate64, hibernate64-uefi, hibernate-user64; usb64, handtest64,
  power64; aarch64-portrace, aarch64-conformance.

### The 15 failed parts (seconds; the cause's letter below)

| part | s | cause | owner | fixed here |
|---|---|---|---|---|
| aarch64-heapswap-test | 673 | Q1 | not found (load?) | no |
| aarch64-imaged-test | 363 | S | k264-6 / eintr-1 (libc) | no |
| aarch64-keys-test | 484 | S | k264-6 / eintr-1 (libc) | no |
| aarch64-rustc-test | - | R | round2-fixes-1 | yes |
| aarch64-swap-test | 993 | T3 (then W) | evict-race-1 (test); W swapd-keep-1's test | T3 yes |
| aarch64-tcc-test | 689 | S | k264-6 / eintr-1 (libc) | no |
| aarch64-top-test | 33 | T1 | K247/K282's top-test | yes |
| coverage | 3241 | V | k228-rest-1, k243-sensors-1, small-power-1, taajfs-fallback-1 | no |
| idle64-test | 359 | M | the merge: big-pm-1 beside k228-rest-1 | yes |
| inithang64-test | 106 | T2 | init-hang-1's test | yes |
| netdebug64-test | 535 | E3 | k225-rest-2 / console-fast-1 | no |
| rustc64-test | - | R | round2-fixes-1 | yes |
| satainstall64-test | 174 | B3 | block_service (J117) / ahci-ports-2, shown by j115-commit-2 | no |
| tpmupdate64-test | 296 | T4 | tpm-update-test (OVMF console) | yes |
| unsafe-check | 159 | U | k228-rest-1 | yes |

**T1. aarch64-top: a kernel line between top's header and its first
row.** The second frame read `  PID  NAME ...`, then `[process] 75
"top" exited with code 0`, then `74 forever 97.8% ... 96.5%` - right,
but the check takes the line after the header (`grep -A1`). Fixed in
top-test.sh (TheKernel bff5e53d): `[` lines are left out first.

**T2. inithang64: init's second hang line glued to the shell's.** Init
hung twice and keeper started it again twice, but the second line came
as `init does nothing from now on[init] asked to hang: ...` (service's
own words, with no newline yet), and the count is anchored `(^|> )`;
it counted 1. As the "killed[init]" case of 2026-12-22. Fixed in
init-hang-test.sh (bff5e53d): `from now on` is let before it.

**T3. aarch64-swap: the next command typed into pagecheck's last line.**
`spagecheck: 49 mappings made and read whole while memory was short;
every byte as the pager gave it`: the check (evict-race-1's line) is
anchored `^pagecheck`, and swap-test.sh typed `swapcheck 160` after
pagecheck's second line, before its third. Fixed in swap-test.sh
(bff5e53d): it waits for the third line.

**T4. tpmupdate64: the loader's line written twice in part.** The hang
boot's log has `  trying kernel rying kernel B (it boots this once
unless marked good)` (and `booting Recovery` twice, a `.sig): booting
it` fragment again): OVMF's console on a loaded host. The loader did
try B. Fixed in tpm-update-test.sh (bff5e53d): the line's end is
matched. (ab-test.sh's anchored `^  trying kernel B` has the same
exposure; it passed.)

**U. unsafe-check: user/src/nic.rs:403.** k228-rest-1's further receive
rings: the SAFETY comment stood above `let mut further` and the loop,
not above the statement with the unsafe block. Moved (for k228-rest-1).
`make unsafe-check` passes.

**R. rustc64 and aarch64-rustc: a proc-macro linked with the non-PIC
libunwind.a.** Since round2-fixes-1 (cause N) stage 2 links the
compiler's proc-macros for TheTaaJ as shared libraries; std's unwind
crate links `-Bstatic -lunwind`, and build-rustc.sh made
taaj-lib/ARCH/libunwind.a from build/cxx/ARCH/obj/unwind (not
position-independent): `lld: error: relocation R_X86_64_32 cannot be
used against local symbol; recompile with -fPIC` (and
R_AARCH64_ADR_PREL_PG_HI21 on AArch64) in zerovec-derive, both CPUs
(host-tools/rustc-1.100.0/build/taaj-step-d-*.log). aarch64-rustc was
not run (its rustc failed to build). Fixed in build-rustc.sh (for
round2-fixes-1): libunwind.a from obj-pic/unwind, which cxx-shared64
and cxx-shared-aarch64 (already in MAKES) make.

**V. coverage: three crates under their floors.** taajfs 94.9% (floor
95), devices 99.9% (100), ring 98.4% (100). The uncovered lines (the
lcov of the run's own profile, test items left out as coverage.py
does): ring - `Ring::is_empty` (k228-rest-1, 88a10bf2c, lib.rs:160-162),
no test calls it; devices - acpi_thermal.rs:425 `(None, _) => {}`
(k243-sensors-1, a547f8bb1) and power_time.rs:68 and :191
(small-power-1, d6c6bc807); taajfs - 17 lines of taajfs-fallback-1
(a55752da9, 481b0b330, 25ea551b0, c34c39af7, b169f4168) on top of the
older ones, enough to go under 95. Not fixed here: tests for those
lines are the owners' (each branch's own code).

**B3. satainstall64: ahci panicked "a discard with others in flight"
(round 2's Q item, found now).** In the second boot (two SATA disks)
ahci died at ahci/src/lib.rs:1452 (`Disk::discard`'s `assert!(idle)`),
and init started it again without the install.disk channels (`0 more
channels from init`): `install: no disk to install on - only the
system's`. Cause: user/src/block_service.rs `wait_for_news`
(5f4e91e4a, 2026-12-03) returns false when `interrupt_wait` fails, and
`drain` then returns with transfers still in flight. With more than one
disk on a controller (ahci-ports-2, 9c4463f73, in main) each disk's
"interrupt" is a doorbell channel, on which `interrupt_wait` fails at
once (WrongType; ahci.rs's own comment on `interrupt_seen` says so):
the drain before a DISCARD never waited, and the assert caught it.
Latent since 2026-12-10; j115-commit-2 (2b2e5cf28, this stack) shows it:
fs now discards on its own while reads may be in flight. Proposed fix
(the owner's, not made here: a driver change wants its own proof):
`wait_for_news` ignores `interrupt_wait`'s error, as serve_queued's
main loop does (block_service.rs:1052), `interrupt_seen` taking the
doorbell's rings. Second, init offering install.disk again to a
restarted ahci is a separate gap (sata-disks-1's).

**E3. netdebug64: the serial line stopped mid-line before gdb's
boot.** gdb.log.text ends `[netdebug] 00:02.0 82540EM kept by the
kernel, ... the log goe`; the host's UDP copy has the rest, `[gdb]
Secure Boot: the firmware has none` and `[gdb] waiting for gdb over
the network`. The script runs gdb when the serial log says it waits,
so gdb never ran (0 sessions) and the check on the Secure Boot line
failed. Cause: the kernel's lines go to COM1 by its transmit interrupt
(console-fast-1, `BY_INTERRUPT`); `gdb::wait_at_boot` prints and then
takes an `int3`, and the stub's loop polls only the network with
interrupts off - nothing writes the queue out. Round 2 passed when the
queue happened to be empty first. Proposed fix (k225-rest-2's, a
kernel change): `crate::console::drain()` before the `int3` in
arch/x86_64/gdb.rs's wait_at_boot (and the AArch64 one's), so what was
said reaches the serial line before the CPU stops.

**S. AArch64's clib killed by its own alarm, three times (keys, imaged,
tcc's second clib).** In each, clib ended by SIGALRM at the same place:
after child_signals' 50 children, in `interrupted_calls` (alarm(60),
no handler). `ps` after it (keys) shows two children left: 389 (the
"nap" child, 0.06 s) and 390 ("eintr-stdin", **37.3 s of CPU**).
eintr-stdin reads its standard input until a SIGUSR1 interrupts it; it
spun instead, and the parent's waitpid waited for the alarm. The first
clib of aarch64-tcc (clib2, 870 checks) passed, and smoke aarch64-test
passed the same clib on a quiet host. Lead, not proven (no dump of 390:
the boot had gone on): libc/src/interrupt.rs `waits::receive`
(k264-6, 3a33fed28, not in main) loops on CHANNEL_RECEIVE's
`Err(Interrupted)` with no wait between: if the kernel keeps answering
Interrupted while the handler has not run (`unless.ran()` false), the
thread spins at 100%. Owner k264-6 / eintr-1. Not fixed.

**Q1. aarch64-heapswap: `heapswap pressure 160` did not end in time,
as in round 2.** It started and printed nothing more before the 300 s
limit; the log is memory-short lines and `[init] looks N ticks late`
(up to 554 ticks): the machine ran, no panic, no hang. 192 MiB TCG
AArch64 at load 7-10.

**M. idle64: the e1000 service spinning with the card asleep - a merge
mistake (big-pm-1 beside k228-rest-1), fixed.** SMP=1. After the card's
first D3hot, `tcpsend ... fill 300000` started and nothing more came on
the serial line for 60 s. QEMU's registers (taken before the keys): CPU
0 in user mode (CPL=3, IF on), at an address ending 0x1c8 in both the
full run and the quiet rerun below. The SysRq dump: 12 threads ready
(keeper, init, registry, display, logd x2, packages, e1000, cpupower,
power, tcpsend), the card never woken; tcpsend had not even said
"connected". The quiet-host rerun (load hypothesis, said as such: one
rerun of idle64-test with nothing else running) failed the same way,
so it was not load. Cause, in user/src/nic_service.rs: big-pm-1's
`rings_pending` (a frame to send wakes a sleeping card) looked only at
each listener's first ring, `frames_out`; k228-rest-1 gave each shard
thread a further send ring (`sends`), and net sends through those. A
frame there woke nothing, while `rings_sleep` (which does look at
`sends`) said a ring was not asleep - so `pending` was true and the
loop took `crate::poll` and went round again at once, for ever, with
the card asleep: the driver, at its priority, kept the one CPU from
every other ready thread. Fixed on the stack: `rings_pending` looks at
`sends` too. Proof: idle64-test passed (182 s), both sleeps and both
wakes "by a frame to send (a ring)", tcpsend's 300000 bytes back in
70 ms.

**W. aarch64-swap, after T3's fix: the swapcheck across fs's restart
did not end in its waits.** The proof boot of T3 passed pagecheck's
three lines (`48 mappings made and read whole ...`, in its place) and
went on to the next check, which the full run never reached: the
first `swapcheck 160` took 33804 ticks (338 s) on AArch64 under TCG on
a quiet host; the second, in the background with `service kill fs`,
had printed nothing when the four `next~~` waits (90 s each, all after
the same key) ran out and `echo == end ==` was typed - fs's own restart
lines came only then, after the typed command. swap-test.sh's waits
are shorter than the step takes here (owner swapd-keep-1's test; the
AArch64 swap step is about 340 s each). Not changed here: how long to
wait is the test's owner's choice, and a longer boot of a part that
already takes 740-1000 s wants their say.

### Fixes on the stack after the full test, and their proofs

Each under the lock, one boot or check each, nothing else running:

| fix | commit | proof |
|---|---|---|
| T1 top-test | TheKernel bff5e53d | aarch64-top-test passed (93 s) |
| T2 init-hang-test | TheKernel bff5e53d | inithang64-test passed (206 s) |
| T3 swap-test | TheKernel bff5e53d | aarch64-swap-test: pagecheck's three lines right; then failed at W (739 s) |
| T4 tpm-update-test | TheKernel bff5e53d | tpmupdate64-test passed (1552 s) |
| U nic.rs SAFETY | 79163f7ec | `make unsafe-check` passes |
| M rings_pending | 79163f7ec | idle64-test passed (182 s); the quiet rerun before it failed as in the full run |
| R libunwind.a PIC | 79163f7ec | not run: build-rustc.sh's change makes it lay the rustc tree out again and build the compiler from the start (two to three hours under the lock). A first start was ended by hand while it unpacked the tree (its stamp not written: the next start lays it out again) |

Not fixed here (the owners'): B3 (block_service's drain), E3 (the gdb
stub's console), S (libc's interrupted receive on AArch64), V (the
coverage floors), W (swap-test's waits on AArch64), Q1.

### Branches done since the freeze (not-in-stack.sh, after the run)

j115-rest-1 (8fb09b8e4, mail 595), signal-safe-1 (ca5c85c17, mail
598), loader-safe-1 (a31c442dc, mail 601): TheJat-WSL's, done after the
freeze, not in this stack.

## After the push of 6dfaf9910 / bff5e53d: B3, E3, W and R on the stack

The coordinator's yes for these four, each in its own commit with one
proof boot, in this order.

**B3, satainstall64 (TheTaaJ e112591e3, for block_service /
ahci-ports-2).** `wait_for_news` ignores `interrupt_wait`'s WrongType,
as `serve_queued`'s loop does. It cannot spin: the `object_wait` before
it is the real wait (a doorbell channel waits for a ring), and
`interrupt_seen` takes the bell's rings, so the next wait waits again;
any other `interrupt_wait` failure gives the turn away. `drain` never
returns with a transfer in flight: a failed wait is polled instead
(`finished` says when each ends; the driver's own deadline fails one
that never does), so ahci's discard assert cannot fire through another
path. Proof: satainstall64-test passed (207 s); no panic in any of its
boots, and the second boot's installer saw "disk 1: 64 MiB".

**E3, netdebug64 (TheKernel 40f9c3ca, for k225-rest-2).**
`console::drain()` before the stop in `wait_at_boot`, on x86_64 and
AArch64. Proof: netdebug64-test passed (89 s; gdb.log.text has
"[gdb] Secure Boot: the firmware has none", "[gdb] waiting for gdb ..."
and "[gdb] going on"), aarch64-netdebug-test passed (248 s).

**W, aarch64-swap (TheKernel d9f17fd3, for swapd-keep-1's test).**
swap-test.sh waits for each swapcheck's own end line, eight 90 s waits
(720 s, about twice the measured 338 s), each ending at once when the
line is there, instead of six and four. Proof: aarch64-swap-test passed
(1014 s with its build; the two swapchecks in 24164 and 19057 ticks;
fs's restart in between).

**R, rustc64 (79163f7ec, for round2-fixes-1): proven.** rustc64-test
passed (5003 s, the rustc tree laid out again and built from the
start): zerovec-derive and the other proc-macros for TheTaaJ link
(host-tools/rustc-1.100.0/build/taaj-step-d-x86_64-unknown-taaj.log has
no error), and rustc 1.100.0 on TheTaaJ compiled taajfs byte for byte
as the host's rustc, in 17.78 s.
aarch64-rustc-test passed too (2952 s): rustc 1.100.0 on AArch64 TheTaaJ
compiled taajfs in 140.04 s, the same 9470322 bytes as the host's rustc.
