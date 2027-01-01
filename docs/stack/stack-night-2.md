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

### 6. j79-shared-1 (9920e0e56; TheKernel 12d3b857)

j79-shared-1's kernel is 7 commits on j29-paged-2 (d8cb4ef3); the stack's
kernel has 391 since. The merge -> TheKernel 1280b1ed.

- kernel64/src/memory/paged.rs (4 hunks):
  - k291-2's `Discard` beside j79's `Clean` and `Room`.
  - `Pages` has both sides' fields: `dirty`, `tracked`, `stores` (j79
    moved K288's STORE counts into Pages so that a FILE object's lists
    grow together) and `owed` (K291, ZERO objects). `new_tracked`
    makes `owed` for a ZERO object, as the stack's `new` did.
  - `grow_with` refuses a ZERO object (never grown: only FILE objects
    grow, never ZERO) - its `owed` list has no room in `Room` and would
    be left short. Comment says why.
  - k88-restart-1's orphan functions and tests beside j79's `InPlace`
    and its dirty tests.
  - Host tests (kernel64 lib, memory::): 120 passed.
- kernel64/src/memory_object.rs:
  - imports: Clean, Discard, Fill, Forgets, Page; Pages, Room.
  - `Paged`: the stack's `IrqLock` pager, atomic key, `orphaned`,
    `held_until` (swap-limits-1), and j79's `size: AtomicU64`, `file`,
    `sent`, `lists_account`. The old `stores: Vec<AtomicU16>` is gone
    (it is in Pages); k291's `begin_discard` reads `pages.stores(n)`
    under the same lock.
  - `MemoryObject::paged`: j79's `file` argument and `new_tracked` +
    `keep_stores`, inside k85-half-1's `mm::with_heap_share` with the
    bytes of all its lists (Page entries, STORE counts, dirty bits,
    owed).
  - j79's `grow`: its `Room` made through `with_heap_share` too (k85).
  - j79's `store()` DROP: through `self.pager.lock()` and
    `self.key.load()` (k88-restart-1).
  - `supply`: the stack's stale-answer check (K291) returns `Ok(false)`
    in j79's placed/not-placed answer.
- **abi::pager: two kernel-to-pager ops with one number**: k291-2's
  `FORGET = 3` and j79's `DROP = 3`. **DROP is now 4** (the newcomer;
  FORGET was in the stack since round 1). Both are used only by name
  (swapd, serve.rs, memory_object.rs). abi tests 141 passed.
- ipc.rs receive: K251's receive into registers first, then j79's
  `copy_to_user_waiting` for the buffer and handles.
- syscall.rs: MEMORY_SUPPLY with its fifth word (j79) and MEMORY_ATTACH
  (k88).
- process.rs `map_object`: `mapped_at(process, ..)` (the stack's
  reference) with j79's `Result<(), u64>` (premapped's page numbers).
- TheTaaJ:
  - Makefile EXPECT_C: the stack's ("memory: 23 checks") with j79's
    `clibshared: its shared object let go ...` after `library:`.
  - libc/c/mmap.c: the mapping's `anonymous` (jit-1) and j79's
    `shared`, `base`, `hold`; both set in `remember`.
  - user/src/lib.rs: `memory_attach` (k88) and j79's
    `memory_supply_placed`, `memory_evict`, `memory_grow`,
    `memory_supply_write`, `memory_take_dirty`.
  - fileserver/src/nodes.rs MAP: k275's `may_read` first, then j79's
    resolve with its access and the ReadOnly refusal of a writable map.
  - serve.rs: both consts (j115-commit-2's discard idle, j79's
    LINGER_TICKS); `map` takes both the pagers' hold (k88) and j79's
    `shared`/`holder`; the port wait's `until` has both `linger` and
    `idle`.
  - Not merged in, left as found: j79's shared objects are not put in
    k88-restart-1's pagers' hold, so a file service restarted does not
    re-attach a shared file's object (its touchers then get SIGBUS after
    ORPHAN_WAIT_NS, as for any object with no pager). A feature gap for
    the two branches' owners, not a merge error.
- user64 and kernel64 built, no warnings; fileserver tests all pass
  (332 + 18).

### 7. k225-rest-2 (8fd9a1960; TheKernel 6a08549d, TheBootloader 269dff5)

- Kernel:
  - devicetree.rs: k206-1's architecture default (`default_coherent`:
    RISC-V devices coherent unless said) for `coherent`, and
    k225-rest-2's new `noncoherent` (said "dma-noncoherent") beside it,
    for a virtio slot and a PCI host. `netdebug::sees_caches(default,
    coherent, noncoherent)` gives the same answer either way. Host
    tests (devicetree): 47 passed.
  - efi.rs: k225-rest-2 made the AArch64 call any service's
    (`call(root, slot, args: [u64; 5])`, GetVariable too); the stack's
    k94-a64-2 added the empty TTBR0 table as an eighth argument and the
    restore order (TCR before TTBR0). Kept both: the generic signature
    with `empty`, the stack's wider list of architectures for the stub
    `call`, both comments (step 3 the stack's, step 4 names
    GetVariable). The assembly merged by itself with the stack's order.
  - mm.rs `init`: the stack's split-tables and big-page image mapping,
    then k225-rest-2's `ram` (RAM's list, `add_ram`) before the loop.
- Bootloader (rerere recorded):
  - bootmenu.h and the UEFI menu.h: k133-k106-1's lines wrapped to the
    console's width, with k225-rest-2's token masking - the command
    line shown is `MaskToken`'s copy (BootMenuChoose's loop;
    MenuEntryLine). Both includes (lineedit.h, masktoken.h).
  - tests/Makefile: both headers as dependencies.
  - bootmenu_test.c: the stack's editor and review tests, and
    k225-rest-2's mask tests, adapted to the stack's BootMenuParse
    (`&columns`) and BootMenuChoose (80 columns).
- Makefile: .PHONY and TEST64_PARTS have both riscv64-noncoherent-test
  (the stack) and riscv64-netdebug-test (k225-rest-2); TEST64_SHARED's
  comment names it.
- Found by stage2-test after the merge: the uefimenu host test (the
  stack's k133-k106-2) includes menu.h, which now includes
  masktoken.h; the tests' flags had no headers/boot. Its rule now adds
  `-I headers/boot` and the header as a dependency (TheBootloader
  3548aef). stage2-test: 670 checks, 0 failed.
- kernel64 built, no warnings (2215 functions).

### 8. keyd-lock-1 (085b8c5f5; TheKernel 2b9911c0) -> TheKernel ec7b43c4

- **kernel64/src/channel.rs - two designs on one type**: keyd-lock-1
  made a message's bytes a `Bytes` (a Vec wiped with volatile stores
  when freed, filled only inside its reserved room, so that a password
  crossing the kernel never stays in freed heap); the stack's
  pipe-capacity-1 joins small stream messages into the last one
  (`reserve_exact`, `extend_from_slice`) and takes part of one
  (`drain`). Merged by itself the kernel did not compile, and a plain
  Vec's growth or drain would have left copies unwiped. Now:
  - `Bytes::grow_to(capacity)`: a new block, the bytes copied, the old
    block dropped as a `Bytes` (wiped). The join grows through it, and
    if the heap has no room the message keeps its own place (was: a
    panic in `reserve_exact`).
  - `Bytes::cut(from, to)`: moves the rest down in place and wipes the
    bytes it leaves past the new length; `receive_up_to` uses it.
  - Both test sets kept; a new test
    `a_stream_s_joins_and_parts_leave_no_copy_unwiped` (grow, cut, the
    tail zero, and a join plus a partial receive with LEFT 0). Kernel
    lib tests (channel): 21 passed.
- ipc.rs (did not compile after the merge): K251's register send
  (`send_regs`) and `put_back` built a `Vec`; both now make a `Bytes`
  (`reserved` + `push`). Left as it was: K251's on-stack copy of a
  register message (`bytes` in `send_regs`) is the kernel stack's, not
  the heap's - keyd-lock-1 wipes heap copies only.
- kernel64/scripts/chooser-test.sh: keyd-lock-1's lock steps for bob (a
  kept key, a background wait answered "locked", unlocked again after
  the password) replace the stack's plain lock line (the same keys
  within them), then k275's `fs stall` refusals.
- idl/abi.lock: both (`window 1 CheckLocked reply kind:u8` appended).
- keyring/src/lib.rs and tests.rs: both (keyring.wifi's; keyd-lock-1's
  Rewrap and passwd model). keyring tests 67 passed.
- servicefile: GUARDED_PREFIXES `["ssh.", "desktop.window-limit",
  "swap.", "power.suspend-wait"]` (swap-limits-1's and keyd-lock-1's);
  the doc line and the test name both. servicefile tests pass.
- `make idl` again; kernel64 built, no warnings.

### 9. k45-tty-1 (0547ea248; TheKernel 931083bd)

Process groups for real, VMIN/VTIME, the keys a program did not read
given back at exec. abi::stream UNWANTED 0x75 and GIVE_BACK 0x47 beside
UNWANT 0x55; every stream tag differs (DATA 2, WANT 0x57, UNWANT 0x55,
UNWANTED 0x75, GIVE_BACK 0x47, and the control bytes 0x03, 0x1c, 0x1a,
0x04).

- Kernel: clean merge.
- Makefile EXPECT_C: the stack's (memory 23 checks, clibshared) with
  k45-tty-1's ctty lines after "ctty: back: canonical echo signals".
- libc/c/signal.c and signal.h: **k45-tty-1's `kill` and `killpg`
  replace the stack's** (k261-macros-1's, where every process was a
  group of its own and `kill(-n)` meant process n). Now a negative
  number is a real group of this program's children (ESRCH for any
  other), 0 and `-getpgrp()` the program's own group, INT_MIN ESRCH.
  killpg's comment names both branches.
- libc/src/descriptors.rs `read_input`: the stack's (eintr-1: waits on
  the channel, EINTR from a handler without SA_RESTART, returns isize)
  with k45-tty-1's timed read first: in a raw mode with VMIN/VTIME on the
  keyboard, `read_for` waits by itself - a handler does not cut that
  wait short (said in the comment). Then k45-tty-1's want-ahead,
  unwant, give-back and its test entry.
- libc/src/spawn.rs: `ask_init` takes both the stack's `grants` and
  k45-tty-1's `group`; `waitpid` keeps the stack's `wait_used` (wait4's
  usage) with k45-tty-1's group filter (-1, 0, -pgid, a pid); a reaped
  child is both `reaped` (its time counted, J122) and `forget_member`
  (k45-tty-1). The same in `waitid`.
- user/src/bin/shell.rs `Job::new`: the stack's (errors, the pumped
  channels) with k45-tty-1's `mode: None`.
- kernel64 and cprogs64 built, no warnings.

### 10. k261-cargo-2 (97296e94e; TheKernel 5e0ebab3)

Proc-macros for cargo: build-code (loading unsigned code) handed by
init, as a startup handle (abi::startup::CODE 1 << 12), to the signed,
dynamic /bin/rustc alone, asked on `carried.build-code` with
abi::init::CARRY_CODE (1 << 14, beside SHELL 1 << 15). Every startup
bit differs (0-12, EXEC 20).

- Kernel: clean merge.
- idl/abi.lock: both (`imaged 4` appended).
- Makefile: C_PROGRAMS both (mmappaged, jitcheck/jitdeny; codeload);
  EXPECT_NAMES in shell.service's merged order (`... imaged jit
  carried.build-code files.unlock files.slots gpu3d windows.sessions efi
  efi.look`); LIBC_SO_PROGRAMS with dynbig and codecheck, codecarry;
  LIBC_SO_LIBRARIES with big and unsigned.
- docs/items/era-25.md K261: the stack's row (cargo-curl-1 merged,
  k261-tls-1, k261-arm-1) with k261-cargo-2's proc-macro sentences;
  "Left: proc-macros on AArch64, git over HTTPS". K262's row the stack's
  (k262-4).
- user/manifests/cargo.manifest (added on both sides): the stack's
  (`uses net`, k261-tls-1) and `carries build-code` with its comment.
- user/services/shell.service: the stack's lines (nic.wlan,
  keyring.kernels, bluetooth.audio, jit) and `uses carried.build-code`.
- libc/src/spawn.rs: `ask_init` takes the stack's `grants` and k45's
  `group`, and k261's `size`, `listed`, `carry`. The registry handed
  down: `(None, None)` is k261-cargo-2's `child_registry` (a namespace
  of the child's own when this program holds a withheld name; fails
  closed); `(Some, None)` the sandbox; `(root, Some(uses))` j99's
  package registry. **New on the stack:** `package_registry` now leaves
  out withheld names (`imaged::handed_on`), as `child_registry` and
  `sandbox_registry` do - otherwise a package's manifest naming
  `carried.build-code` would have handed it on through posix_spawn,
  which k261-cargo-2 rules out for every program.
- servicefile: the module doc says both (`uses jit`, `uses build-code`,
  `carries build-code`); the parser checks both (jit and build-code each
  only as itself); `fullscreen`, JIT_NAME/uses_jit and BUILD_CODE_NAME,
  carried names, code_checked all kept; tests both (weight and
  build-code; who_may_make_code_says_so and
  who_may_load_unsigned_code_says_so). servicefile tests: 57 + 7 passed.
- user/src/bin/shell.rs: the trust check returns (names, fullscreen):
  names through `code_checked` (Signed: true and the image's dynamic
  bit; NotChecked: false, false), fullscreen from the manifest either
  way. The start: ERROR_ELSEWHERE (j82-shell-1) and CARRY_CODE, then
  k261's shell-side `prepared` image.
- user/src/bin/init.rs: `named` has 220 (the stack's 217 and k261's
  three); a shell's start may carry ERROR_ELSEWHERE and CARRY_CODE, with
  k261's carried-request check.
- user/src/bin/shell/login.rs USER_NAMES: both `jit` and
  `carried.build-code`, both comments.
- kernel64 and cprogs64 built, no warnings; libc choice test 4 passed.

### 11. platform-dev-1 (baa972a45; TheKernel 0e533e23, TheBootloader 6480d88b)

Platform devices (abi::device PLATFORM 20, PLATFORM_ACPI / SEAL),
k76-devmgr-1/2 (places: a file of places per kind, `expand`) and
k220-k245-1 (ACPI-only GPIO/I2C controllers, an administrator's ring
held through the session). Registries: abi::device 15-18 (k172-3),
OPREGION 19, PLATFORM 20; abi::power THERMAL 15, SAVINGS 16,
PLATFORM_DEVICES 17 - all unique.

Kernel:
- abi/src/lib.rs: the stack's OPREGION and s390x channel calls, then
  PLATFORM with PlatformAsk; power THERMAL, SAVINGS, PLATFORM_DEVICES.
- device.rs: `Bus::Fixed { start, size, interrupt }` with the stack's
  tpm-crb comment, then the stack's Subchannel and Console; OPREGION
  and PLATFORM both in the device call; INTERRUPT: platform-dev-1's
  Fixed arm (`platform_devices::interrupt`) beside the s390x/ppc arms.
- devices.rs: the stack's `msix_entry_to_new_line` (k256-offline-1's
  PLACING), with platform-dev-1's `try_map_mmio(..)?` in both its
  versions (x86/AArch64/RISC-V and PAPR's).
- netcons.rs: the stack's restructured start (k225-rest-1), and
  platform-dev-1's `try_map_mmio` in its `mapped` (a BAR past the
  machine's addresses is not used).
- main.rs: `mod platform_devices` for every arch; both the UEFI-boot
  note and `map_doubt`; `netcons::places` and `note_tree` both.
  boot_riscv64.rs: `note_tree` cfg'd to riscv64 (the function is RV32's
  too, and `note_tree` is AArch64/RISC-V 64 only).
- ipc.rs Object: Jit and Platform. lib.rs: dtthermal and
  platform_check.
- **paging.rs** (10 hunks): the stack has eight more formats (X86Pae,
  ArmLpae, Sv32, Mips, Sparc, S390x, Radix) and W^X; platform-dev-1
  makes a leaf refuse an address past the format's or the machine's
  (`MapError::BeyondAddress`, never masked). Kept both:
  - `address_mask` written for all thirteen formats (PAE's as x86's,
    LPAE's 40 bits, Sv32's 22-bit PPN, MIPS/SPARC/Radix's masks, s390x
    every bit above the page).
  - `leaf_entry(..) -> Result` = `leaf_address` (the check), then
    `leaf_bits` - the stack's bit-building function under a new name.
    `map` takes `leaf_entry(..)?` before W^X's check; `split` checks
    `holds_physical(first, format.big())` before a frame is taken and
    uses `leaf_entry(..)?`; `page_entry` (k175-8's temporary slots,
    always a frame of the kernel's) uses `leaf_bits`.
  - platform-dev-1's `Format::holds(phys, size)` renamed
    `holds_physical`: the stack's `holds(virt)` (K175's 4 GiB) kept its
    name; mm.rs's `try_map_mmio` calls `holds_physical`.
  - The stack's tests use `leaf_bits` (they check each format's bits);
    platform-dev-1's two tests kept. Kernel lib tests: paging 93
    passed.
- pci.rs: `ROM_BAR` was defined twice (the stack's reset code and
  platform-dev-1's ROM sizing, both 0x30): one kept. The stack's reset
  tests failed after the merge (the ROM BAR read back 0): platform-dev-1
  made the test fake keep only a ROM BAR's writable bits (`rom`, 0 for
  no ROM); the reset test's function now says it has a 64 KiB ROM.
  pci tests 35 passed; kernel lib tests 1269 passed.
- thermal-test.sh: the touchpad's SSDT with `--pins 1`, and the stack's
  notifying zone.

Bootloader: tests/Makefile both (uefimenu_test.o and memkind_test.o;
textsize.h, masktoken.h, memkind.h, taajboot.h); harness.c runs
uefimenu_tests and memkind_tests.

TheTaaJ:
- aml tests, devices/testdata/README.md, docs/protocols/power.md,
  idl/power.idl, protocols (power.h, power.rs), idl/abi.lock: both.
- devices/src/lib.rs: the stack's IntelDisplay match and
  `Match::Mmio(_) | Match::Dt(_) => false`; CHANNEL_DRIVERS and the dt
  driver lookup. devices table test: 22 rows (each side added one).
- devices/src/power.rs `passed_from_watch` (platform-dev-1 moved init's
  check there): WATCH, I2C_HID, **THERMAL and SAVINGS** - the stack's
  sysinfo and energy requests, which init passed on before; without
  them `sysinfo`'s thermal lines and `energy` would have stopped. Its
  test lists the four; PLATFORM_DEVICES still refused there.
- devices/src/hibernate.rs: `waits_for` read `Header::peek`, which since
  keyd-lock-1 needs salt2 (past the first 64 bytes): the log-in reads
  only the first bytes, so an image waiting for its user would not
  have been told. Now `peek_source` reads the source from the first
  HEADER_USED bytes alone; peek uses it too. The test's header has a
  salt2.
- docs/tier1-tests.md: the stack's rows, `usbmany64-test` added to the
  USB row.
- tools/fake-ssdt.py: every option of both (`--hot`, `--tz-notify`,
  `--cpc`, `--psd`; `--pins`, `--platform`).
- servicefile: names "jit" and "platform"; Service has `weight` and
  `place`; tests both. user_files: the jit and build-code checks read a
  file of places through `expand` (card.service is one now).
- user/src/bin/hibernate.rs (keyd-lock-1's per-image key x
  k220-k245-1's NotResumed): `open` keeps the stack's `key: &mut Key`
  and returns `(status, NotResumed)`; an old version's image and no
  image are NoImage (never set aside); key_for and image_key failing
  ForNow; a wrong key ForNow for a passphrase, ForGood for a ring;
  `resume_or_why` makes the key in place (`open(.., &mut key)?`). The
  keyring answer: the stack's salt answer, then k220's refusal (3) for
  a system image while a user's ring is open.
- user/src/bin/shell/login.rs: LockedRing and HeldRing both; `session`
  takes the stack's `check` and k220's admin ring hold. An
  administrator's ring is held by the log-in (`_held`) and is not
  locked by the screen lock - the comment says so; **for the owners:**
  whether an administrator's screen lock should lock it too.
- user/src/bin/power.rs: acpi_pins with acpi_cppc and savings;
  THERMAL/SAVINGS and PLATFORM_DEVICES asserts and answers; the K220
  controllers' block, then the stack's `say_served`.
- user/src/bin/init.rs: WATCHED_OWN 14 (the stack's 12 with
  carried.build-code, and platform.gpio/platform.i2c); jit and platform
  and dtnode messages; the dt drivers, then the built-in sound card;
  `named` 185 (platform-dev-1 replaced 35 per-card names by places);
  ("jit", jit) and ("platform", platform); each card's driver by its
  place (K76 step 2) **with the stack's K228 options** sent first
  (`card_drivers[number - 1]`, which replaced `card_driver`/`card2_driver`);
  power.watch's requests through `devices::power::passed_from_watch`.
  `close_end` is #[must_use] since k76-devmgr-2's review: the stack's
  gpu3d.out closing now keeps its answer (the number is not used
  again).
- `make idl` again.
- Builds: kernel64 and cprogs64, no warnings; kernel-aarch64,
  kernel-riscv64 and kernel-loongarch64 built. The other ports' kernels
  (MIPS64, SPARC64, PowerPC64, s390x, i686, RV32) fail as in round 1
  (stack-night-1's "cross-branch gaps": FpArea::new, the AArch64
  watchdog's gic/pnmi, netcons, OPREGION's match) - plus, on i686 only,
  platform-dev-1's `address_limit` in x86_64/platform.rs importing
  `core::arch::x86_64` (the same gap as apic.rs:273's). kernel-armv7
  stops earlier, at cprogs-armv7: ctls's link wants `__aeabi_read_tp`
  (nothing in this merge touches libc or ctls). None of these is in
  test64.
- Host tests: kernel lib 1269 passed; abi 144; devices 256; protocols
  54; servicefile 61 + 7; aml 32.

### 12. k221-rest-2 (4f81bbc85; TheKernel a79ed865)

The IOMMU's last part: S3, snapshots and restores refused while an
IOMMU translates (abi::hibernate::REFUSED_FOR_IOMMU), the firmware's
bus mastering off for every endpoint, `iommu::Own`, unconfirmed unmaps
never freed. TheTaaJ merged cleanly but for the kernel pointer.

Kernel:
- devices.rs `offer`: the firmware's bus mastering off first, then the
  stack's `note_other_ranges` (platform-dev-1's ROM sizing) - with the
  function's DMA already stopped - then its BARs.
- iommu.rs `map_own` (now `-> Own`): k221-rest-2's, with the stack's
  pseries way first (k171-2: the PHB's TCE table; its bool as Mapped or
  Refused), and its mapping through k225-rest-2's `map_all` (all or
  none) inside `Space::own`, the unit flushed on a refusal. The stack's
  `map_one_to_one` dropped (unused). iotables.rs: `map_all` and
  `map_frames` both.
- pci.rs: boot-12's `bridges`/`bridge_above(config, bridges, bus)` (no
  scan of 256 buses) and k221-rest-2's `shows_framebuffer`, which walks
  up through `bridge_above`: it takes the boot scan's bridge list now;
  devices.rs passes it; its test lists the fake bus's bridges
  (`shows`).
- netcons.rs: the stack's `Claim` (k225-rest-2) kept: a refused or
  stuck `map_own` fails the start, and its drop frees the rings only
  if `iommu::unmap` (#[must_use] now) says the unit confirmed - else
  they are kept, never freed, and said. (k221-rest-2's own
  `clear_bus_master` lines were for the old start; the Claim's
  `devices::release` turns bus mastering off already.)
- memory_object.rs: `kept` (k221-rest-2) and `mixed` (j29-paged-2) in
  every MemoryObject, the two mixed/sealed constructors included;
  AtomicU32 kept, AtomicU16 not needed.
- iommu/amd.rs: the stack's interrupt-entry move sends through the new
  `send(&[..]) -> bool`; a ring that takes no more is an error.
- Kernel lib tests: 1284 passed.

TheTaaJ:
- user/src/bin/hibernate.rs: k221-rest-2's REFUSED_FOR_IOMMU drop of
  the image, inside k220-k245-1's `resume_or_why`: `Err((1,
  NotResumed::NoImage))` - the image is already removed.
- kernel64 built, no warnings.

### 13. ipcparts-fix-1 (391c9fc69; TheKernel 5e6c7567)

Already in, in substance: main's ipcparts-line-1 (entry 1316) carries
the same fix (`ipcbench ways` after the untraced calls) and its journal
(1254-k251-parts-1's bug 1, the same text) - the merge changes no file.
- kernel64/scripts/ipcparts-test.sh: ours (ipcparts-line-1's STEPS: each
  trace started on its program's line, `ipcbench ways` after the
  untraced calls); theirs' STEPS was the same but for the trace on a
  line of its own, which ipcparts-line-1 fixed.
- user/src/bin/ipcbench.rs: ours (`ways` with k251-regs-1's register
  comparison and k251's both ways; theirs' `ways` has the second only).
- Nothing to build beyond the test script (`sh -n` passes).

### 14. k230-llvmpipe-1 (ff757d3a3)

llvmpipe on TheTaaJ: LLVM's JIT (`make llvm-jit64`), Mesa with
llvmpipe and lavapipe, glslang a pinned host tool, llvmpipe64-test
(only where Mesa is built with LLVM: MESA_LLVM=auto). No kernel or
bootloader change.
- Makefile, run-disk: theirs' check-and-grow of an existing run disk
  (fsck clean, grown to RUN_DISK_BLOCKS), then the stack's `.topack`
  cleanup and its program list with PAGED_DISK_PROGRAMS.
- Makefile, TEST64_MESA_PARTS: theirs (llvmpipe64-test where
  TEST64_MESA_LLVM), then the stack's TEST64_SC lines (office-1).
- Makefile, TEST64_SHARED: the stack's (libc-shared64, libc-package64,
  sc64/sc-host, the riscv64-netdebug comment) with theirs'
  `$(if $(TEST64_MESA_LLVM),llvmjit64)` after mesa64.
- docs/gl.md: the stack's virglcheck item, theirs' llvmpipe item and
  its "Next" (glmark2 only).
- docs/items/era-19.md K230: theirs' k230-llvmpipe-1 paragraph added
  to the stack's row (after k230-vulkan-1's, where theirs put it).
- user/manifests/glspin.manifest: both comments in one; `uses gpu3d`,
  files, tmp (k229) and `uses jit`. list.rs: virglcheck and vkspin.
- ports/mesa/glspin.c: k229's --tick, --mark-memory and --compare and
  theirs' --driver, in the doc, the variables and the usage line.
- ports/mesa/glspin-check.py: k229's compare/shadow/covered and theirs'
  `near`, in the usage, the docs, the functions and main.
- Checks: glspin-check-test.py and source-archive-test.py pass;
  servicefile 61 + 7; kernel64 and cprogs64 built, no warnings.
  llvmpipe64-test is not built here (no LLVM JIT or glslang built in
  this tree: MESA_LLVM=auto leaves it out of test64).

### 15a. tick-window-2 (40b600b3d; TheKernel 2ffacab8)

The timer self-tests judged by the counter whatever the host stops
(tick-window-1, -2), and reply-match-1 (a port's key handed to one
waiter only).

Kernel:
- ipc.rs (port_wait, port_reply_receive): tick-window-2's `told` (a
  word that cannot be written gives the key back) and give_back of
  every key on a failed copy - with the stack's words in the CPU's own
  order (k172-2, `to_ne_bytes`: big-endian s390x, sparc64, ppc64)
  instead of theirs' `to_le_bytes`.
- arch/aarch64/mod.rs and arch/mod.rs: `wait_for_interrupt` removed
  from AArch64 and its re-export, as tick-window-2 did (unused since
  its Ran::wait spins for the second timer interrupt); the stack's
  `shared_line_exists` kept. The stack's other ports (i686, armv7,
  MIPS64, PowerPC64, s390x) still define and re-export theirs - unused,
  harmless; port-contract.md no longer asks for it.

TheTaaJ:
- user/src/bin/ipcbench.rs (pool): reply-match-1's client byte and
  whole-reply check, through the stack's `call_in_memory` (k251-regs-1:
  the pool's calls stay in memory).
- Kernel lib tests: 1313 passed; abi 144. kernel64, cprogs64,
  kernel-aarch64, kernel-riscv64 built, no warnings.

### 15b. k251-rings-1 (38486139b; TheKernel d9d93897)

Rings for files (K251 steps 3-4): RING (120) asked in place on an open
node's channel, requests and answers through the service's memory.
The kernel merge was clean (fsbench-test.sh).
- idl/files.idl: the stack's SockBind 117, SockConnect 118 and
  `reserved 127`, theirs' Ring 120 between them; the Status line the
  stack's (31 Refused, 32 WrongType). `make idl` rewrote
  protocols/src/files.rs, protocols/include/taaj/files.h and
  docs/protocols/files.md; idl-check passes. abi.lock: both sides.
- fileserver/src/lib.rs: SockBind/SockConnect and Ring in the op list.
  fuzz/Cargo.lock: both packages (protocols, ring).
- user/src/bin/common/serve.rs:
  - the port's keys: the stack's PAGER (10) and SHARED (11) kept,
    theirs' RING moved to **12 << 32** (it was 10, PAGER's).
  - Service: the stack's `ports` and theirs' rings, turns, ring_answers.
  - The loop's wait: theirs' turns (timed duties first when due, a
    ready ring's turn) with the stack's idle discards (j115-commit-2)
    and lingering shared files (j79-shared-1) in `until`; a request,
    from the port or a ring, resets `quiet_since`. On an empty wait:
    the stack's reseal and idle discard steps, then theirs' ready ring.
  - `empty_outputs` in serve_ring with the stack's arguments (name,
    shared).
  - **New:** `serve_ring_request` does what `serve_request` does for
    the features the ring's branch did not know: a file mapped shared
    gets its pages written first and the request's changes after
    (shared_before/after, follow, retry, lingering - its key the ring's
    open node), an fsync's write-back error is told once, and a socket
    node's port follows a REMOVE or RENAME (unix-named-1). Without it a
    write through a ring to a file mapped shared would not reach the
    mappings, and a socket removed through a ring kept its port.
- user/src/files.rs: theirs' `ring` and `ring_asked_with` call the
  stack's `open_twin(requests, patience, 0) -> Result` (it was an
  Option on theirs), any refusal still BadRequest as theirs' doc says.
- Checks: fileserver 349 + others, protocols 54; kernel64 and cprogs64
  built, no warnings.

### 16. k286-2 (85e872d9b; TheKernel 77969e67)

A service's heap finds its names (abi::startup NAMES_AT, bits 32-39 of
the startup argument): every service not `swap no` may have its heap
swapped. The kernel merge was clean (abi/src/lib.rs). NAMES_AT's bits
collide with no startup flag of the stack's (STDOUT..DESCRIPTORS 0-8,
LOG 9, GROUP 10, ERROR_ELSEWHERE 11, CODE 12, EXEC 20).
- user/src/bin/init.rs: the stack's start (igfx's `pch=` on an
  arguments channel, the others weighed by their file's `weight`) with
  theirs' `service.argument` in both. **New:** start_with_arguments
  takes the argument and moves NAMES_AT one handle on - its arguments
  channel comes before the grants, which NAMES_AT counts - so a swapped
  heap in igfx would find its names, and Hold::find would skip the
  right handle.
- user/src/lib.rs: the stack's `build_code` (k261-cargo-2) and theirs'
  `heap_names`/`names_at`.
- Checks: abi 145 passed, servicefile 61 + 7; kernel64 and cprogs64
  built, no warnings.

## Checks after the merges

- Builds, no warnings: user64, cprogs64, kernel64, user-aarch64,
  cprogs-aarch64, kernel-aarch64, kernel-riscv64.
- idl-check passes; journal-check (196 unnumbered entries, each its own,
  each with its testing note); ready-check passes once lanes-check does.
- **lanes-check failed: "K296 is in more than one place: crypto,
  crypto"** - TheJat-WSL's row came in with the merged branches, beside
  the one stack-night-1 added at j102-kernel-1's merge (when K296 was in
  no lane). Stack-night-1's row taken out (c3df3825d); lanes-check
  passes.
- Duplicate scan: 114 kernel calls, none repeated; 24 idl files, no
  request number repeated in a protocol; no event number repeated;
  protocols/src/window.rs's 24 ops unique; abi::stream's 10 tags
  unique; abi::startup's flags unique (NAMES_AT's bits 32-39 clear of
  them); serve.rs's port keys 1-12 unique (RING moved to 12).
- kernel64-test: every host test passes but **libc-test's killpg host
  check, which did not compile**: tools/killpg-host-test.sh
  (k261-macros-1) cuts kill and killpg out of signal.c with stand-ins
  for what they call, and k45-tty-1's kill (merge 9) calls getpgrp and
  `__taaj_signal_group` - a negative number is a process group's now,
  not a child's. Fixed in the test: stand-ins for both (the caller's own
  group 100, child 7's), the child's-group checks through the group's
  stand-in, and a check that kill(0) signals the group's members too.
  Proof: `sh tools/killpg-host-test.sh` "all passed"; `make libc-test`
  passes (UBSan, ld128's 17 functions within bounds).
- kernel64-test's test builds print 21 warnings (unused `mut`, a field
  never read, sync.rs's futex functions in fileserver's sync_lock test),
  all from the branches' own test code (keyd-lock-1, j67-taajfs-1, ...),
  none from a resolution here; the targets above build without any.

## Smoke boots

- aarch64-test passed (216 s), gui64-test passed (215 s), ab64-test
  passed (54 s; round 1's 32 MiB ESP failure is gone), tpmupdate64-test
  passed (1304 s).
- **boot64-test failed** (773 s): `FAIL: no output matching "^library:
  [0-9]+ checks, all passed"` - clib said "FAILED: killpg of the child's
  group: the child stops" and "kill -child: the child's group
  continues". Cause: clib's job-control check is k261-macros-1's (each
  process a group of its own, numbered as the process), and k45-tty-1
  (merge 9) made process groups real - a child started without
  POSIX_SPAWN_SETPGROUP is in its parent's group (ctty.c checks
  getpgid(plain) == getpgrp()), so killpg(child) is ESRCH. Fix:
  libc/programs/clib.c checks that killpg(child) and kill(-child) are
  ESRCH and the child runs on; a group of its own stopped and continued
  is ctty.c's `group` check (k45). Proof: boot64-test passed on the
  rerun (735 s).

## keyd-lock-1's kernel: this merge against TheJat-WSL's (mail 532)

TheJat-WSL resolved the same conflict in TheKernel 6e5d72df and b8bde49e
(inside ecdsa-keyd-1's kernel 6dc35411): `Bytes::grow_to` and
`Bytes::remove_range`, ipc.rs's register messages as Bytes. Compared with
this merge's (ca3844154, kernel ec7b43c4):
- ipc.rs: the same (send_regs and put_back reserve a Bytes and push);
  only the import differs.
- grow_to: the same move-and-wipe, but **this merge's is kept**: it
  takes the new block with `Bytes::reserved` (a fallible reserve) and
  says false when the heap has no room, and the stream's join then
  leaves the message unjoined (`Err(message)`, queued as its own); theirs
  uses `Vec::with_capacity`, which on a full kernel heap is an
  allocation failure, not a refusal.
- cut / remove_range: the same copy, volatile wipe, fence and truncate;
  this one clamps its range where theirs asserts. Kept (its only caller
  passes 1..capacity, within the length).
- Their test checks that the old block's bytes were wiped (the ZEROED
  counter) as it grows; that assertion is added to this merge's test
  (kernel channel tests: 21 passed).
When ecdsa-keyd-1 is merged below, its kernel's versions of these lines
give way to these.

## Additions (the coordinator, from TheJat-WSL's mails 532-541)

### 17. tpm-forget-2 (74ecf46a0; TheKernel e0ed3d94), after j102-kernel-1

Fixes keyring64-test, which j102-kernel-1 alone breaks (rings 182 bytes,
not 109); keyd status 15 NOT_MOVED, keyring protocol 13 changed in place.
Merged cleanly, kernel and TheTaaJ (only the kernel pointer to resolve).
keyring statuses 0-15 unique; idl-check passes (protocol 13 not
released); keyring 69 passed; kernel64 and cprogs64 built, no warnings.

### 18. ecdsa-keyd-1 (f2336efb9; TheKernel 6dc35411; TheBootloader 6fbb513)

ECDSA P-256 keys in keyd (kind 5, keyring protocol 14). Its kernel is
keyd-lock-1's and j102's merged onto 6bc4ac3fe, so its kernel side was
only channel.rs and ipc.rs: **this stack's resolution kept** (see the
comparison above), ipc.rs taking its `Bytes` import. The bootloader
merged cleanly.
- idl/keyring.idl: protocol 14 (theirs), the header theirs' with
  tpm-forget-2's sentences (statuses 14 NOT_YET and 15 NOT_MOVED are
  version 13's; 15 NOT_MOVED in the status list). `make idl` rewrote
  docs/protocols/keyring.md, protocols/src/keyring.rs and
  protocols/include/taaj/keyring.h; idl-check passes.
- idl/abi.lock: the stack's lines (the file's own conflict markers from
  the earlier stack-night-1 merge in ecdsa-keyd-1's base gone), then
  keyring 14's.
- keyring/src/tests.rs: theirs, which holds the stack's tests verbatim
  and its P-256 tests (keyring: 75 passed).
- user/src/keyring.rs: both re-exports (CounterEnd, Forgot, NOT_MOVED;
  P256_PUBLIC).
- kernel64 and cprogs64 built, no warnings.

### 19. office-wg-1 (25c70517d)

WordGrinder (office), a TEST64_WG part run only where it is built
(auto). One conflict: TEST64_SHARED - the stack's line (llvmjit64,
libc-shared64, libc-package64, sc64) with theirs'
`$(if $(TEST64_WG_X86),wordgrinder64 wordgrinder-host)` at the end.
WordGrinder is not built in this tree, so test64 skips it (said).

### 20. qt-1 (114781f6f)

Qt 6.8.3 static (`make qt64`), its platform plugin, qt-qpa-host-test and
qt64-test. **Not in test64**: TEST64 names neither qt64 nor qt64-test,
so the full test does not build Qt (~25 min at -j6, 85 MB).
- Makefile: the stack's llvmjit64/llvmpipe64-test block and theirs' Qt
  block, one after the other.
- docs/items/era-19.md K275: theirs' row with the stack's additions put
  back in their places.
- libc/src/window.rs: the stack's file choice (k275-chooser-1: choice,
  picked, file, taken; EBUSY) and theirs' `fd` (taaj_window_fd, EMFILE,
  descriptors), in the imports, the struct and its constructor.
- cprogs64 built, no warnings.

### 21. audio-rest-1 (7da8e5869)

The rest of audio (hda voices, usbaudio, libc's audio, vplay). One
conflict: docs/items/era-19.md's rows - theirs' rows with the stack's
edits put back (tools: a row merge applying ours' changes against the
base onto theirs). hda 127 passed; kernel64 and cprogs64 built, no
warnings.

### 22. coverage-floors-2 (d65e0a6ef)

Tests that bring pkg and devices to 100%. Merged cleanly. devices 330
passed (the stack's platform-dev-1 table rows included), pkg 121 passed.
Whether devices stays at 100% with the stack's other new devices code is
the full test's coverage part.

### 23. k229-blend-2 (ee388eb93; TheKernel a67ced6f)

Window textures on the GPU (virtio/src/texture.rs, display bench
textures off/on). The kernel merged cleanly (abi's BENCH_TEXTURES_OFF 2
and _ON 3, after BENCH_COMPOSE 1). One conflict: idl/abi.lock - the
stack's lines, then theirs' gpu 1 Adopt/Upload replies. blend.rs's
`cut()` keeps `.then(||)` (virtio/src/blend.rs, with its comment why
not then_some). idl-check passes; virtio 128 passed, gui 392 passed;
kernel64 and cprogs64 built, no warnings.

## The final list (the coordinator, mails 549-550), then the freeze

### 24. fs-cache-2 (0e9952a56; TheKernel 3344311e)

The file service's block cache given back on request (files.idl
DropCache) and before hibernate's snapshot. Its first tip (191ce1f63)
numbered DropCache 117, unix-named-2's SockBind; it was not merged
then, and TheJat-WSL moved it to **119** (SockBind 117, SockConnect 118,
Ring 120, reserved 127 unchanged). The kernel merged cleanly.
- idl/files.idl: the stack's requests with DropCache 119 between
  SockConnect and Ring; the status line the stack's (31 Refused, 32
  WrongType). `make idl` rewrote files.md, files.rs and files.h;
  idl-check passes; abi.lock the stack's plus `files 3 DropCache 119`.
- fileserver/src/lib.rs: both constants (SOCK_BIND LONG+53,
  SOCK_CONNECT +54, DROP_CACHE +55, RING +56 - distinct) and both in
  the byte-order test.
- serve.rs (serve_one): the stack's socket-port moves around
  `nodes.serve` and theirs' DROP_CACHE (memory before, the MAP copies
  cleared after, the count answered), both kept. **A gap for
  TheJat-WSL:** serve_ring_request (k251-rings-1) calls nodes.serve
  itself and does not clear the MAP copies for a DropCache that comes
  through a ring; rings are for open files' channels and DropCache is
  asked of the service, so no caller is known to hit it.
- hibernate.rs: the stack's another_waits check first (a keyring run
  refuses when another waits), then theirs' give_back_cache.
- Duplicate scan: call consts 114, no repeats; idl 24 files, no repeats.
  fileserver 350 passed.
- kernel64 and cprogs64 built, no warnings.

### 25. intel-followup-1 (19961645a)

Intel display follow-ups (combo PHY, PLL). Merged cleanly; devices 333
passed.

### 26. blend-unbind-1 (9e85326c7)

On k229-blend-2: a window's texture let go when it is unbound (gpu
three.rs, virtio compose.rs). Merged cleanly; virtio 129 passed.

### 27. hibernate-sim-1 (81483c9c4; TheKernel 427c4fd3)

On fs-cache-2's first tip: the hibernate path checked in a simulation
(kernel hibernate.rs, ipc.rs). The kernel merged cleanly onto the
stack's ipc.rs; only the pointer to resolve. Kernel lib tests: 1316
passed (3 ignored).

### 28. office-docread-1 (b30d39bd0)

On office-wg-1: docread (documents read in the office programs; expat
and zlib), a TEST64_DOCREAD part run only where built (auto; not built
here, so test64 skips it, said). Conflicts: TEST64_SHARED - the stack's
line with theirs' `$(if $(TEST64_DOCREAD_X86),docread64)` at the end;
docs/items/era-19.md - theirs' rows with the stack's edits (row merge).
- user64, cprogs64 and kernel64 built, no warnings; lanes-, journal- and ready-check pass (208 unnumbered entries).

## The freeze

After office-docread-1 nothing else goes in before the full test64 (the coordinator). Every branch merged in round 2, its origin tip, and `git merge-base --is-ancestor origin/<b> HEAD` (TheTaaJ; its kernel and bootloader the same in the submodules):

| Branch | TheTaaJ | in | kernel in | bootloader in |
|---|---|---|---|---|
| j102-kernel-1 | 389de0466 | yes | 439f6cb9 yes | e5790fa yes |
| trylock-fix-1 | 281cc78de | yes | e5ffca9b yes | e488457 yes |
| pipe-pickle-1 | 03c7f0cd4 | yes | 5a57f892 yes | e488457 yes |
| unix-named-2 | 301606db0 | yes | 5376423d yes | e488457 yes |
| k275-chooser-1 | cbbfd703b | yes | dd08b987 yes | e488457 yes |
| j79-shared-1 | 9920e0e56 | yes | 12d3b857 yes | e488457 yes |
| k225-rest-2 | 8fd9a1960 | yes | 6a08549d yes | 269dff5 yes |
| keyd-lock-1 | 085b8c5f5 | yes | 2b9911c0 yes | e488457 yes |
| k45-tty-1 | 0547ea248 | yes | 931083bd yes | e488457 yes |
| k261-cargo-2 | 97296e94e | yes | 5e0ebab3 yes | e488457 yes |
| platform-dev-1 | baa972a45 | yes | 0e533e23 yes | 6480d88 yes |
| k221-rest-2 | 4f81bbc85 | yes | a79ed865 yes | e488457 yes |
| ipcparts-fix-1 | 391c9fc69 | yes | 5e6c7567 yes | e488457 yes |
| k230-llvmpipe-1 | ff757d3a3 | yes | 5cd53ded yes | e488457 yes |
| tick-window-2 | 40b600b3d | yes | 2ffacab8 yes | e488457 yes |
| k251-rings-1 | 38486139b | yes | d9d93897 yes | e488457 yes |
| k286-2 | 85e872d9b | yes | 77969e67 yes | e488457 yes |
| tpm-forget-2 | 74ecf46a0 | yes | e0ed3d94 yes | e5790fa yes |
| ecdsa-keyd-1 | f2336efb9 | yes | 6dc35411 yes | 6fbb513 yes |
| office-wg-1 | 25c70517d | yes | cc28ac63 yes | 63a6576 yes |
| qt-1 | 114781f6f | yes | cc28ac63 yes | 63a6576 yes |
| audio-rest-1 | 7da8e5869 | yes | cc28ac63 yes | 63a6576 yes |
| coverage-floors-2 | d65e0a6ef | yes | cc28ac63 yes | 63a6576 yes |
| k229-blend-2 | ee388eb93 | yes | a67ced6f yes | 63a6576 yes |
| fs-cache-2 | 0e9952a56 | yes | 3344311e yes | 63a6576 yes |
| intel-followup-1 | 19961645a | yes | cc28ac63 yes | 63a6576 yes |
| blend-unbind-1 | 9e85326c7 | yes | a67ced6f yes | 63a6576 yes |
| hibernate-sim-1 | 81483c9c4 | yes | 427c4fd3 yes | 63a6576 yes |
| office-docread-1 | b30d39bd0 | yes | cc28ac63 yes | 63a6576 yes |

All 29 yes. Stack tips at the freeze: TheTaaJ 2282e54df (before this note), TheKernel stack-night-2 08de3a2d, TheBootloader stack-night-2 37781ff.

## Checks and boots on the frozen stack

- kernel64-test (with libc-test): passed, 578 s (inet-test 275635
  checks, stdio 161, all passed).
- **aarch64-conformance-test: passed** (235 s). Round 1's failure
  (ctrun's stack fault with another space's TTBR0, then a kernel
  instruction abort at a kernel-stack address) did not come back. The
  planned scratch-revert boot of k94-a64-2 was not run: against a
  passing baseline it tells nothing. The cause stays not found; it may
  be timing-dependent (round 1 ran under test64's load). Owner for the
  analysis: whoever has the AArch64 switch path (k94-a64-1/2).
- **satainstall64-test: passed** (77 s), the one rerun planned. Round
  1's step-3 stop did not come back; not found, not reproduced here.
- keyring64-test: passed (448 s; keycheck 154 checks, and 2 from the
  disk's ring) - tpm-forget-2's fix of j102's ring size holds.

## The full test64 (2026-12-27, 02:41:55Z - 07:04:32Z)

It waited for room on C: (11 GB free on 2026-12-26). The vhdx was then
given room (348 GB allocated, 264 GB used in `df /`), and the run was
started: `flock /tmp/taaj-test64.lock nice -n 19 make -k test64`, on
9171fd579 (TheKernel 08de3a2d, TheBootloader 37781ff), KVM, TEST_JOBS=12.
`df /` stayed at 267 GB, /tmp at 49-53%. No QEMU ran outside the lock
(checked during the run: every boot was test64's own, from this tree).
Load ~10-11 while twelve boots ran.

- **4 h 22 min 37 s. 329 parts: 284 passed, 45 failed** (make's exit 2;
  the logs kept in build/test64-failed-logs, the times in
  build/test64-times).
- Ended by hand, 05:47Z: the three hung cmake boots (below) held boot
  slots, and the leftover serial typer of one of them (its QEMU ended)
  held three more; the 20-CPU intremap boot held twelve and waited for
  three, so every other boot waited on boot-slots' gate (load 0.3).
  Ending those QEMUs and the typer let the run go on. Their dumps and
  registers were taken first.
- About a minute during the run, power.rs and devices/power.rs were
  edited in the tree and put back (`git checkout`): a part that built
  user programs in that minute could have taken the edit. None of the
  failures below depends on it.

### The 45 failed parts (seconds; the cause's letter below)

| part | s | cause |
|---|---|---|
| aarch64-cmake-cxx-test | 2355 | P |
| aarch64-cmake-test | 1664 | P |
| aarch64-ground-test | 101 | J |
| aarch64-hang-test | 418 | F |
| aarch64-heapswap-test | 656 | Q |
| aarch64-imaged-test | 331 | G |
| aarch64-netdebug-test | 1219 | Q |
| aarch64-pages-test | 45 | K |
| aarch64-portrace-test | 448 | Q |
| aarch64-swap-test | 1077 | I |
| aarch64-swaplimit-test | 1894 | I |
| aarch64-tcc-test | 833 | G |
| aarch64-test | 1488 | Q |
| ab64-test | 134 | Q |
| basics64-test | 126 | B |
| cmake-cxx64-test | 1732 | P |
| cmake64-test | 1833 | P |
| coverage | 2331 | O |
| debug64-test | 179 | D |
| fsbench64-test | 331 | G |
| ground64-test | 115 | J |
| handles64-test | 80 | B |
| handtest64-test | 160 | H |
| hibernate-user64-test | 1050 | C |
| hibernate64-test | 259 | C |
| hibernate64-uefi-test | 264 | C |
| jobs64-test | 80 | B |
| memmanager64-test | 605 | I |
| mesa64-test | 761 | Q |
| mntusb64-test | 65 | H |
| netdebug64-test | 490 | E |
| pages64-test | 47 | K |
| power64-test | 93 | A |
| profile64-test | 53 | B |
| prt64-test | 96 | A |
| rustc64-test | 62 | N |
| satainstall64-test | 175 | Q |
| screenoff64-test | 207 | Q (I) |
| std64-test | 4 | M |
| swap64-test | 1064 | I |
| thermal64-test | 850 | A?/small-power-1 |
| top64-test | 33 | B |
| unsafe-check | 80 | L |
| usb64-test | 75 | H |
| watch64-test | 232 | Q |

### The failures, by cause

**A. power's configuration windows: a merge combination (fixed here).**
k76-devmgr-2 (in through platform-dev-1) moved init's `config.windows`
grant to handle `4 + Usb.most()`; power still read a fixed 6.
power64 (pc-button: "no configuration window from init"), prt64.
thermal64's boot 8 (power had no window, then switched off without its
escalate line) may be the same, or small-power-1's "two writers ran
together" (mail 556). Fix: `devices::power::CONFIG_WINDOWS_HANDLE`, the
one number both sides use; `PROFILE_HANDLE` after it.

**B. More than 32 processes: taaj::process_list's cap (fixed here).**
platform-dev-1's gpio and i2chid run on every PC boot: 34 processes.
process_list read 32 entries, so the last processes started were in no
list: top64 (forever never shown), profile64 (pid 83 named "?" with 52%
of the time), handles64 (proc.c: "this process is listed in /proc",
"/proc/self is /proc/PID"), basics64 (handles_now() reads
/proc/self/status: not there), jobs64 ("/proc did not list the running
job"). Fix: `taaj::PROCESS_LIST_MAX` (256), the list on the heap; top,
profile, trace, shell and proc ask for that many; top shows its first 32
rows after sorting.

**C. hibernate: an image that can never resume is put aside.**
k220-k245-1's review (bug 5, 42d13e65c, via platform-dev-1): boot 2's
CPU mismatch puts the passphrase image aside as /var/hibernate.failed,
so boot 3 has no image (hibernate64, hibernate64-uefi). TheJat-WSL's
followups-1 (mail 569) changes the test to that behaviour (a boot 2b
makes the image again); it is for round 3, and this stack does not
change hibernate.rs. hibernate-user64's sixth boot: bob's refused image
(~99 MiB) is kept as .failed and ann's ~100 MiB image failed at page
6688 of a 256 MiB disk - the test disk is 384 MiB now (fixed here).

**D. debug64: the detached debuggee got the Ctrl+C.** forever (86),
started by `debug forever for 500` and detached, "ended by signal 2
(SIGINT)" when the test's Ctrl+C stopped debug: since k45-tty-1 the
terminal's SIGINT goes to the foreground process group, and debug
starts its debuggee in its own. Owner k45-tty-1: debug starts the
debuggee in a group of its own (as a job control shell does).

**E. netdebug64: gdb's name for `devices::offer`.** k221-rest-2 gave
offer a closure, so `kernel64::devices::offer` is also a DWARF scope and
gdb's `break *'...'` read it as a type. Test side (fixed here):
netdebug-test.sh breaks at the address of the mangled symbol, from nm.

**F. aarch64-hang: watchdog::beat inlined.** The test reads `beat` in
the hung CPU's record; it is inlined into timer::on_interrupt now.
Fixed here: `#[inline(never)]`, as hang_here has.

**G. "[hold] node.N could not be kept: init's queue is full".** Every
REMOVE or RENAME a file service serves keeps every open node with init
again (K146); a burst of them (fsbench's 1000 removes through a ring,
k251-rings-1; the C library built on TheTaaJ by tcc) floods init's
queue: 16100 such lines in fsbench64 (its last line lost: "1138199
bytes of program output are missing here"), 122 in aarch64-tcc (the
second clib's "library:" line never came before the time ran out), 253
in aarch64-imaged (dclib's line likewise). Owner k251-rings-1 / K146:
keep again only the nodes the rename or remove moved. small-term-1
(round 3) adds `hold.keep_checked`, asked again later.

**H. USB names: the registry's 63 services.** usb64's hotstick ("the
registry was not told usb.disk.look went": "withdrawn, and was not
registered"), handtest64 (the ext4 stick on usb.disk.4 not mounted),
mntusb64 (the power-off log lost before usbstorage's "stopping" line).
TheJat-WSL's usb-hotplug-fix-1 (mail 572, round 3) found both: the
registry held 63 names and stack-night-2 registers more at boot; and
vconsole stopped before logd at power-off (k286-2), losing the log.

**I. init's watchdog under memory pressure, and K148's record.** In
aarch64-swap, aarch64-swaplimit, swap64 and memmanager64, init stopped
tmp, dev, proc or packages "has not answered for 2 s" one look after
"slow to answer ... while memory is short - given up to 60 s more"
(K287's grace holds only while `memory_short()` is true at that look).
Each restarted service then said "the last one died serving a request
(7ca95aa5577b9faf)" - the same request in every one: the one they were
killed while serving. After the second, "a request it died serving 2
times: refused" (K148): swapcheck then got "no swap memory". Both rules
are on main (K287, K148), shown here by load. Owner K287/K148: a stop
by init is not a crash, and the grace should not end on one look.
swap64 also took an NMI on CPU 0 in the heap's magazine lock, from
Paged::mappings (a Vec built under the object's lock) <- reclaim::run;
screenoff64's dump had CPUs 1-3 spinning in reclaim::paged_made on
PAGED. Allocating under reclaim's locks: owner j79-shared-1 (the
memory_object and reclaim changes of round 2), not proven.

**J. ground64, aarch64-ground: waitid(P_PGID, 0).** k45-tty-1 made
process groups real: a group with no child left is ECHILD, as POSIX
says; ground.c expected EINVAL. Fixed here (test side).

**K. pages64, aarch64-pages: "not in the file before msync".** The
errno 22 printed is stale (from the negative-offset check): the read
returned 'X', the mapping's byte. j79-shared-1's file service writes a
shared mapping's pages back before serving a request on that file
(shared_before), as Linux shows a MAP_SHARED write to read() at once.
On j79-shared-1's own tip it passed. Owner j79-shared-1: which is
meant; if Linux's, the check changes.

**L. unsafe-check.** "unsafe block missing a safety comment":
kernel64/src/netcons.rs (the RTL8168 Bus impl, k225-rest-1's: one
comment over the impl) and user/src/nic.rs:312 (k203-threads-2's
SendRing: the comment above the `let`, the block in a closure). Fixed
here: a SAFETY comment on each block.

**M. std64: the disk full.** "put: no free blocks" for rusthello: the
32 MiB disk holds 142 signed programs and k261-macros-1's three
packages. 64 MiB now (fixed here).

**N. rustc64 (and rustc64-test, not remade).** The rustc tree's inputs
changed, so x.py's build was made again (steps a and b, 05:53-07:00);
step d failed: "lld: error: cannot open library_note.o" linking the
proc-macro zerovec-derive for x86_64-unknown-taaj. k261-macros-2 part 2
(e2133f8f1, in with k261-cargo-2) makes a taaj proc-macro a dylib with
library_note.o after it (ports/rustc/rustc-taaj.patch); build-rustc.sh's
step d links with taaj-lib/x86_64 only (libc.a, libc++.a, libunwind.a).
Owner k261-macros-2: library_note.o (and libc.so, libunwind.so) where
step d links.

**O. coverage.** keyring 99.4% (floor 100), devices 99.8% (100), ring
96.3% (100): round 2's code in those crates without tests that reach it
(keyring: tpm-forget-2, ecdsa-keyd-1; devices: platform-dev-1, under
coverage-floors-2's 100%; ring: keyd-lock-1's grow_to/cut). Owners
those branches; the floor is not lowered here.

**P. The cmake trio: stack-night-1's open hang.** cmake64,
cmake-cxx64, aarch64-cmake-cxx, and aarch64-cmake (after ctest's
"Start 1: runs"): each silent from ~05:18 right after
"[process] N "/bin/ninja" exited with code 0". The x86 dumps
(Ctrl+Alt+SysRq through each QEMU monitor, 05:28): cmake's one thread
"blocked (waiting)", every service blocked or sleeping, both CPUs idle;
the AArch64 ones: both CPUs in halt_masked. **The dump says a thread is
blocked, not on what**: the next step is a kernel dump that names each
blocked thread's wait (its handles and what it waits for), so the next
hang says whether cmake waits on the child's process handle (an end not
told) or on a pipe or poll (EOF or SIGCHLD lost). Not round 2's.
- **Found (cmake-hang-1, docs/journal/1562-cmake-hang-1.md)**: none of
  those - a SIGCHLD handler's write() waiting for the heap's lock its own
  thread held. libuv's handler unlocks its blocking lock pipe with a
  write; libc's write_stream allocated its message, so a SIGCHLD landing
  while cmake was inside malloc/free (more likely under load) left its
  one thread in FUTEX_WAIT on `taaj::allocator::HEAP`'s lock for ever.
  The dump now names each wait (TheKernel, kernel64::waitnote: the
  call, the channel or process or futex); `wakestress busy` (wake-test.sh)
  hung at its first child in 4 boots of 4 without the fix, passed with it.

**Q. Not found, or load.**
- ab64: init's 4 s watchdog stopped efi during `kernels try`'s 17.6 MB
  copy at load ~11 (tpmupdate64's watch item).
- satainstall64: ahci panicked "a discard with others in flight"
  (ahci/src/lib.rs:1452) and was restarted; init did not offer
  install.disk to it again. Neither file changed in round 2. It passed
  alone on the frozen stack.
- screenoff64: the display's settings lookups failed at its start; the
  dump above (I).
- mesa64: osmesa's second context took 334 s, the 13 MB program's pages
  read 11 times over (37977 of 3282), e1000 and net watchdog-stopped.
- aarch64-portrace: every CPU idle, a lost wake-up in the port/binder
  path (tick-window-2's port-key give_back is the candidate).
- aarch64-test (smp20): "CPU 19 did not switch itself off within 200
  ticks: it idles offline (K256)" - 20 emulated CPUs under twelve boots.
- aarch64-heapswap: `heapswap pressure 160` did not end in time.
- watch64 (aarch64): 249 channels after the first closed watch, 248
  after the second: let go late, not kept.
- aarch64-netdebug (virtio): the kernel kept the virtio-net card and
  said where the log goes, and the host got 0 bytes (the e1000 boot
  sent). Candidate k221-rest-2's PCI/IOMMU changes (2bd80375); offer's
  bus-master-off pass skips kept cards (checked).

### Fixed on the stack after the run, each with its proof

TheKernel 6e6690ec (on 08de3a2d), then this commit. Each part was
booted alone under the test lock, on the fixed tree:

- **A** (power's configuration windows): `devices::power::
  CONFIG_WINDOWS_HANDLE`, used by power (user/src/bin/power.rs).
  prt64-test passed (93 s). power64-test now gets its window ("a
  configuration window on 00:01.0, 0x60-0x63") but its pc-button boot
  still fails: "power did not see the button pressed" - the line went
  to the virtio console after "[logd] the console is the virtio
  console's from here", and was lost when vconsole stopped first at
  power-off: cause H, which usb-hotplug-fix-1 (round 3) fixes.
- **B** (more than 32 processes): `taaj::PROCESS_LIST_MAX` (256, the
  kernel's own limit), the words on the heap; top (its busiest 32 rows
  shown), profile, trace, shell, proc. top64, profile64, handles64,
  jobs64 and basics64 passed.
- **C** (hibernate-user64's disk): 384 MiB (Makefile, with why).
  hibernate-user64-test passed (454 s).
- **E** (netdebug64): netdebug64-test passed.
- **F** (aarch64-hang): aarch64-hang-test passed.
- **J** (ground.c's ECHILD): ground64-test and aarch64-ground-test
  passed.
- **L** (SAFETY comments, kernel64/src/netcons.rs and user/src/nic.rs):
  unsafe-check passed.
- **M** (std64's disk): 64 MiB (Makefile, with why). std64-test passed.
- Host: devices' tests (333) and servicefile's passed.

Not changed here, each with its owner above: C's hibernate64 (followups-1
in round 3), D, G, H (usb-hotplug-fix-1 in round 3), I, K, N, O, P, Q.
