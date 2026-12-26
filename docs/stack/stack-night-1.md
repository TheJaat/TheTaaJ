# stack-night-1: the night-test stack, both machines' branches

2026-12-26, MaK-WSL, in ~/projects/TheTaaJ-wt-vk. Phase 1 of the night
test: the stack built, merged and checked; no full test64 (that is phase
2). Not pushed, nothing mailed.

Base: origin/stack-a-1 (401b7a8db; TheKernel 042132fb; TheBootloader
e488457): TheJat-WSL's dry run - main 831046758, k291-2 and its groups
1-3 (31 merges, k218-wifi-2 among them).

How each merge was made: `git merge --no-ff --no-commit origin/BRANCH`.
The branch's kernel commit (and bootloader commit) was merged into the
submodule's `stack-night-1` first, then `git add kernel`. Rows that both
sides added at one place in `docs/who-does-what.md` were joined, ours
then theirs. Generated files (docs/protocols, protocols/include,
protocols/src) were never resolved by hand: `make idl` writes them from
the resolved idl/. rerere is on in kernel/ and bootloader/. It was **not
on** in TheTaaJ: `rerere.enabled` was unset and there is no rr-cache in
the common .git (~/projects/TheTaaJ/.git, the user's checkout, which
this run does not touch). So TheTaaJ's resolutions are written here, not
recorded.

## 1. origin/stack-mak-1 (e7ffa26c0), one merge -> dca0f7f2a

Kernel: clean merge of 7c08c41e (the aarch64 free-range fix kept)
-> 6e3bd11d.

- Makefile:
  - .PHONY: the union of both lists (stack-a-1's crypt-root, discard,
    kill, usbaudio, inithang, smp tests; netdebug-cards64-test and
    aarch64-netdebug-test).
  - run-disk and run-aarch64-disk: both sides' prerequisites
    (terminfo-package64/-aarch64 and taajui64/-aarch64).
  - user-files-check: makefile-race-1 and k229-virgl-1 fixed the same
    missing build/. Kept makefile-race-1's order-only `| $(BUILD_DIR)`,
    with a comment naming both.
  - run-disk's notes: J100 (j100-run-disks-1) makes every program that
    `put-signed-program` names into a package named after it
    (install-run-packages). The notes menu-entry package (k275-capi-1)
    is also called `notes`. So bin/notes is put directly, as put-notes
    does (tfstool put, plus a line in .tosign), and its menu package by
    put-store-package, after install-run-packages. The same on the
    AArch64 run disk. Not booted here; rundisk64-test is the check.
- pkg/src/system.rs: an add/add conflict between two different modules
  with one name. j99-system-1's (the /system view: GRANTS, grants,
  in_system, uses, ALLOWED) and j100-updater-1's (system updates: Plan,
  Record, snapshot...).
  - j99's module renamed `pkg::packaged` (pkg/src/packaged.rs, the same
    code). It has fewer users: taaj::signed::package and fileserver's
    packages test.
  - Those users changed to `pkg::packaged::...`.
  - A merge note added to journal NNN-j99-system-1.
  - j100's stays `pkg::system`. pkg's tests: 115 passed.
- user/src/bin/shell.rs:
  - prepare(): J122's umask (the mode set on a file made by a
    redirection) on j82-shell-1's restructured loop, where the file
    service is `service` and no sink is set.
  - A job's end: j82's `tell_errors_failed(&job)`, then J122's
    `let_go` for each process (which counts the children's time). This
    replaces close_all.
- user/src/bin/init.rs `named`: 212 = 199 + 8 (stack-a-1) + 5 (mine).
  The compiler checks the length; user64 built.
- user/src/signed.rs: both (K106's developer_names, J99's
  Packaged/package).
- libc/src/lib.rs: both modules (mask, command).
- gdbremote server.rs and server/tests.rs: both (lldb's `_M`
  allocate/free and K161's page_size). gdbremote tests passed.
- tools/jobs-test.sh: both. The TERM step (term-taaj-1) comes before
  K45's SIGTTOU steps. The final checks are K45's plus the TERM check,
  in one line.
- idl/abi.lock: both, in append order (stack-a-1's keyring 11/12 and
  wlan 2/3 first, then stack-mak-1's window/gpu/gpu3d/display lines).
- docs/tier1-tests.md: stack-a-1's rewritten rows, without
  netdebug64-test, which k225-netdebug-1 moved to the tier-1 list
  (aarch64-netdebug-test).
- docs/who-does-what.md: rows joined.
- Checks: idl-check passed; `make -nk test64` clean (git64, git-aarch64
  and netsurf64 fail under -n in a fresh tree, as on main); user64 built
  with no warning; fileserver 270 passed.

## 2. MaK-WSL's newer branches

- **gui64-stall-1** -> 72848c8a7. Kernel clean (fcd365fc).
  who-does-what rows.
- **k229-blend-1** -> 377d9ea7e. Kernel already in.
  - Its renumber equals the numbers already in the stack: request
    Buffer 22, event BUFFERED 26, libc TAAJ_WINDOW_BUFFERED 16. So
    window.idl, gui/src/protocol.rs and libc/src/window.rs take the
    stack's side.
  - libc's window.h: the clipboard's COPY/CUT/PASTE (13-15), then
    `TAAJ_WINDOW_BUFFERED = 16` with blend-1's comment.
  - abi.lock: both (`gpu 1 Shade` appended).
  - EXPECT_NAMES: the stack's list (with nic.wlan, keyring.kernels, efi
    and efi.look), and `gpu3d` added between `files.slots` and
    `windows.sessions` (shell.service's order), with blend-1's comment.
  - display.rs: Screen's literal has blend-1's shades and
    shades_dropped, and desktop-k232's outputs.
  - gpu.rs: desktop-k232's config_due and blend-1's carried batch. The
    loop (merged by itself) was read: the configuration look, the 3D
    wait and the flush wait all use `gathered` (batch and extra).
  - Generated files: `make idl` was run again. gui 362 passed,
    protocols 52.
- **k125-lock-1** -> f6df5ad1b. Kernel: gui-test.sh conflicted (-> 17bd4b50):
  - Order: k275-capi-1's notes steps, then k125-lock-1's limits. The
    limits open windows, and notes clicks at cascade places.
  - The notes steps no longer end view with Escape on the PC:
    gui64-stall-1's `q` (merged just before) ends view first, so that
    Escape would go to the shell.
  - k125's x86 `alt-f4` was meant to close view. In the stack view and
    notes are closed already, and Alt+F4 would close the terminal, so
    it is dropped. A closed window gives the focus to the top of the
    stack, and that is the terminal, raised by the Alt+Tab before view
    (desktop.rs `close`, wm.rs Cycle: bring_to_top).
  - On AArch64 the Alt+Tab round starts at pcounter's 9 (j99-system-1),
    not calc's 8. The two steps are the same; only the comment changed.

  TheTaaJ:
  - window.idl: both (request Fullscreen 23). abi.lock: both.
  - gui/src/protocol.rs: all both. FULLSCREEN_STATE is 27 and
    FULLSCREEN 23. The round-trip list gets Fullscreen(true/false). The
    doc comment "Window request 18" on Request::Fullscreen is corrected
    to 23.
  - gui/src/lib.rs docs: both.
  - app.rs, edit.rs and ime.rs ignore `Event::Fullscreen(_)` beside the
    stack's ignored events. counter.rs has k125's Fullscreen arm, then
    the stack's ignored list.
  - display.rs: window-frames' Frame and k125's Fullscreen requests,
    both.
  - shell/login.rs: k125's lock_checker/lock_check, then the stack's
    reworded "A session's own door" comment.
  - servicefile settings.rs: GUARDED_PREFIXES with k125's
    `desktop.window-limit`; the comment also lists audio.output.
  - tests_display_window.rs: 36 + 2 = 38 cases; the rest both.
  - Generated files regenerated. gui 375, protocols 52, servicefile 56
    passed.
  - **A semantic clash found by the build** (30462d88e): k125-lock-1
    made `signed_manifest` return `(names, fullscreen)`. j99-system-1's
    package arms returned the list alone (E0308). A package's program
    now gets `(uses, false)`: never full screen by its manifest, as a
    developer's own program. The user's Super+F still works for it.
- **usb-mic-1** -> c834da6d5. Rows only; kernel already in.
- **audio-k239-k242-1** -> 66bc2ff27. Kernel clean (e724f935); rows.
- **j115-commit-2** -> a4fbf8b73. Kernel clean (427d0315).
  - serve.rs: stack-a-1's `reseal_step` (k184-wipe-1) and j115's idle
    `idle_discards`, both, in the loop and as functions.
  - blkcheck: aarch64-test.sh and riscv64-test.sh want 393 written-disk
    checks. The stack had 390 before it, and no other branch changed
    the count.
- **swap-limits-1** -> 2998bc9b7. Kernel conflicts (-> 45becd64):
  - abi: SCHED_GROUP_WEIGHT 108 and MEMORY_SAME_ACCOUNT 115, both.
    `call::LAST` is MEMORY_SAME_ACCOUNT, the highest; JOB_TERMINAL 109
    and its module are kept. 110 to 114 are not in this stack; 115's
    comment says so.
  - memory_object.rs: J29's read_page and K288's hold/held, both. The
    first "both" lost read_page's closing brace (the hunk ended inside
    the function). Found by the kernel build and fixed in the same
    kernel merge commit (amended; the TheTaaJ merge commit amended to
    point at it, so no TheTaaJ commit names an unreachable kernel
    commit).

  TheTaaJ:
  - fuzz.rs NUMBERS 120 (> LAST 115 + 4), its comment naming 108, 109
    and 115.
  - GUARDED_PREFIXES `["ssh.", "desktop.window-limit", "swap."]`, and
    servicefile's test with both sides' names.
  - swapd.rs: k161's `batch(page_size)` with swap-limits' `disk`
    (swapkeep::disk::Disk, which replaced `failing`/`refusing`) and
    `writes_now()`. given_back, said_given and short beside K291's
    forgotten.
  - Makefile: paged64/aarch64-paged and swaplimit64/aarch64-swaplimit
    targets, both.
  - servicefile 56, swapkeep 12, kernel64 lib 856 passed.
- **k223-arm-2** -> 18da11bed. Kernel clean (e6f93b56).
- **k94-a64-1** -> 1f26a385c. Kernel clean (f0390f5c).
  - Makefile kernel-aarch64: k161's `$(KERNEL_A64_FEATURES)` (its
    pages feature and target-dir) and k94's
    `$(if $(KERNEL64_FEATURES),--features ...)`, both on one cargo line.
    cargo adds the two --features together. fill-symbols reads
    `$(KERNEL_A64_ELF)` (k161's, the right ELF for a pages build).
- **k94-a64-2** -> 549d660f7. Kernel: smp.rs `secondary_main` (->
  10f68ce5), as the notes say:
  - k223-arm-2's `system_registers_here()` first;
  - then K94's `split::refused()` block;
  - whose halt is `halt_unready()`: its vectors are not the kernel's
    yet.
- **k100-weight-1-r** -> afd41e044. Kernel abi (-> 6abb02ba) and
  fuzz.rs: the stack's side, since its numbers already hold 108, 109
  and 115.
- **k169-sv39-2-r** -> b856d501d. Kernel clean (ac2331ca).
- **k161-pagesize-2-r** -> 2616b625b.
  - Kernel reclaim_level.rs ABOVE: the refresh's form, 1 MiB in pages
    and at least one (-> 0f918e17).
  - heapswap.rs: a nested conflict (recursive base). Kept the stack's
    `kept` with the comment naming both k92-discard-1 and
    k161-pagesize-2, as stack-mak-1 resolved it.
- **live-links-1-r** -> a90e84f6e. Kernel clean (a5832f57).
  - clib.c: the branch's xattr checks, the carried fix of stack-mak-1's
    346f3daa9: fill to the ninth XATTR_SIZE_MAX value, expect ENOSPC,
    take them all away. One check more than 346f3daa9's; nothing counts
    clib's checks exactly.
- **desktop-k232-2-fix** (483200010, origin's tip) -> 0fe531901. Kernel
  clean (50c0191a).
- **k275-capi-2** (29f79f128, origin's tip) -> 791450e0e. Clean (a
  journal).

## 3. TheJat-WSL's DONE replacements

- **tick-window-2: not merged.** The coordinator's change during the
  run (TheJat-WSL's mail 495: 2 of its first 10 kernel boots on a tree
  merging it hung in the threads selftest's 200-thread churn, NMI in
  `Scheduler::offer` under requeue, cause not proven). It was not yet
  merged here, so nothing was undone. tick-window-1 and reply-match-1
  are not in stack-a-1, stack-mak-1 or this stack (`merge-base
  --is-ancestor`, TheTaaJ and kernel).
- **k133-k106-2** -> 23dd7d739.
  - Kernel clean (3902a40b).
  - Bootloader: fast-forwarded e488457 -> 9a72a3a (k133-k106-2's own
    commit; no merge commit needed).
  - Makefile: stack-a-1's release-key block (which may set SIGNING_KEY)
    first, then k133's `export TAAJ_SIGN_KEY`/`TAAJ_PKGTOOL` from
    SIGNING_KEY, so the export sees the release key when one is given.
  - docs/items/era-18.md K106 row: stack-a-1's (newer: k106-release-1
    built), with k133's "Built, unmerged - k133-k106-1" note added
    before the row's end.

## 4. A branch's own fault found by the checks

- **protocols' block test** (bb8798eb3): j115-commit-2 made
  `abi::block::INFO_SIZE` version 4's, a byte longer for the
  WRITE_MANY_FUA flag. idl/block.idl is still `protocol block 3`, and
  `tests_block::the_block_requests_are_laid_out_as_abi_block_says`
  built its answer with INFO_SIZE, so Described no longer decoded (left
  None). j115-commit-2 touched neither idl/ nor protocols/, so it fails
  on the branch alone too.
  - Fix: the test builds version 3's answer (`INFO_SIZE_V3`), which is
    what the idl describes.
  - **Left to j115-commit-2:** version 4 in idl/block.idl (Described's
    FUA byte, request WriteManyFua 13).

## 5. TheJat-WSL's groups 4-7 (mails 441, 497, 498), phase 2

The coordinator's change of plan: these go in before the one full test,
so that it covers everything. Origin tips, in the coordinator's order,
each with its kernel commit merged into TheKernel's stack-night-1 first.
No dry run covers groups 4 and 5; origin/stack-g6-1 and stack-g7-1
(TheJat-WSL's) are the references for 6 and 7.

Pre-check: every listed branch exists on origin. The only one holding
an OUT branch is j78-cache-2 (j78-cache-1, allowed inside it).

### Group 4: k175-5b-2 (43b1ac99d, TheKernel 7e4c13b5)

It holds every k175-*, k172-loader-1, k172-1, k173-1/2 and m9-1 (m9-1
already in). TheKernel 4d240187, TheTaaJ 4c0d82a29.

- **The 32-bit layout (k175-4) met k169-sv39-2's RISC-V half.** Both
  are kept: 64-bit RISC-V keeps the SV39 shape (end 0x40_0000_0000,
  stack top 0x3F_FFFF_0000), 32 bits use W32.
  - abi/src/lib.rs:
    - `USER_END` and `stack::TOP` are per width, and on 64 bits per CPU
      (`user_space::NATIVE`).
    - The `user_space` module (k169) and the `layout` module (k175)
      both stay. `user_space`'s const assert runs on 64-bit builds only.
    - `layout` gets an `SV39` layout (the kernel's
      `memory::user_layout::SV39` areas). Its 64-bit `NATIVE` is SV39
      on RISC-V, else W64. Without it k175's assert
      `NATIVE.user_end == USER_END` would fail on riscv64.
    - `sound(&SV39, ...)` is asserted, and a host test checks SV39
      against the kernel's numbers.
  - kernel64/src/memory/windows.rs gets `SV39` windows, at
    `riscv64::half`'s places, using what the PC uses of each region;
    `NATIVE` picks it on RISC-V. mm.rs then takes k175's
    `WINDOWS.*` constants.
    - The 64-bit fixed-places assert is limited to non-RISC-V.
    - k169's room checks are kept, written against the windows.
  - process.rs: `MAPPING_AREA`/`PROGRAM_AREA` from abi (k175). On 64
    bits a const block asserts they equal `user_layout::NATIVE`'s
    (k169), and that `STACK_SLIDE == abi::stack::SHIFT_MAX`.
  - selftest.rs: `TEST_PAGE` per width and CPU. selftest/user.rs: the
    ASLR ranges from abi for every width.
  - paging.rs `MapError`: both `NotMapped` and `OutOfRange`.
  - mm.rs: the firmware map kept (`FIRMWARE_MAP`), then K175's
    low-memory part (`low_part`, the "left out" line).
  - memory/mod.rs: `user_layout` and `windows` both.
- **libc/src/system.rs: j122-rest-1's `Rusage::of` x k175-6b's
  Timevals** (mail 441's known conflict): `of` builds `Timeval`s, and
  k175's size asserts stay.
- Makefile `.PHONY`: k175's user-s390x, user-mips64el, user-sparc64.
- Host tests after it: abi 128, kernel64 lib 916.

### Group 5

- **k166-1** (3bc2ab6cb), TheTaaJ e63eb8a0f. 698 of its 715 files are
  ports/llvm's new upstream targets (its import). Only `.PHONY`
  conflicted.
- **k173-4** (f0e12c138, holds k172-2; TheKernel 3b96f444).
  - windows.rs: `SV39` beside K173's `WMIPS`/`WSPARC`. `NATIVE` is SV39
    on RISC-V, WMIPS/WSPARC on theirs, else W64.
  - mm.rs: the fixed-places assert excludes RISC-V, MIPS64 and SPARC64.
  - paging.rs: K173's multi-page root (`allocate_block_of`,
    `table_at`) with the stack's `no_global: false`.
  - selftest.rs `TEST_PAGE`: RISC-V's `SELFTEST_PAGE`, MIPS64's xkseg
    page, else the PC's.
  - Host tests: kernel64 lib 964.
- **k172-3** (b89c02c24; TheKernel 4b9b810e).
  - abi: `VirtioDevice::VERSION_CHANNEL` beside k161-pagesize-2's
    `offset_in_page(page_size)` (k172-3 had the old `% 4096` form).
  - user/src/bin/serial.rs: the port per CPU. PL011, or the 16550
    (RISC-V, MIPS64, and the 32-bit PC through I/O ports), or s390x's
    SCLP console through its device handle.
- **k172-4** (a265875aa; TheKernel c6d0d929).
  - It holds k175-5b-2 and k166-1 through its own merges (TheKernel
    f1bc011a). So 16 kernel files conflicted, nearly all over cfg-list
    order.
  - Checked line by line: every line on k172-4's side is in the
    stack's, or is a shorter cfg list than the stack's, which adds
    MIPS64 and SPARC64. The exceptions are in paging.rs, so the stack's
    side was kept everywhere else.
  - paging.rs: the stack's, plus k172-4's own `root_entries` by the top
    level's shape (s390x's root is a 2048-entry region-first table, not
    256) and its two tests (`f.root_entries() == 2048`,
    `without_edat_the_s390x_direct_map_is_pages`).
    - Under the recursive merge base, `next_table` showed `level` twice,
      and the automatic merge dropped both. The stack's
      `(.., user, level, frames)` signature and calls are kept.
  - Makefile: the stack's, plus k172-4's `s390x-disk` and
    `cprogs-s390x` (and in `.PHONY`). s390x-test runs on that disk, and
    the stack's `QEMU_S390X` lookup (~/opt/qemu-s390x) is kept.
  - serial.rs: the stack's (a superset, with MIPS64).
  - Host tests: kernel64 lib 981; both new tests pass.
- **k173-5** (70d1c40c2; TheKernel efce1162).
  - serial.rs: k173-5's, a strict superset (SPARC64's EBus 16550).
  - selftest/user.rs: the stack's abi ranges with k173-5's
    `code_moves` (SPARC64's programs are fixed).
  - Host tests: kernel64 lib 987.
- Build after group 5: `make user64 kernel64` clean, no warnings.
- **Cross-builds after group 5** (`make -k kernel-riscv64 kernel-i686
  kernel-mips64el kernel-sparc64 kernel-s390x`; none of these is in
  TEST64_PARTS - only riscv64's tests are):
  - kernel-riscv64 built clean, with k169-sv39's half and k175's
    layouts together.
  - **Mine, fixed:** mm.rs's MMIO room check, which I had written at
    k175-5b-2, overflowed on SPARC64, whose image is below 4 GiB
    (WSPARC). It now skips SPARC64, and PowerPC64 later. TheKernel
    commit "mm.rs's device-window room check not on SPARC64".
  - **Fixed:** serial.rs's `REGISTERS_AT` warned unused in user-i686's
    and user-s390x's builds. It is now defined only where registers are
    mapped.
  - The stepee linker note "cannot find entry symbol _start" for i686
    is expected (k175-5b-2's journal).
  - **Not fixed: cross-branch gaps.** The new kernels (i686, MIPS64,
    SPARC64, s390x; and PowerPC64, ARMv7, RV32 from ports-64-jit-1)
    lack what stack branches added for the PC, AArch64 and RISC-V 64.
    Their builds fail:
    - `threads.rs` calls `context::FpArea::new(uses)` (k254-fpu-1). The
      new ports' context.rs have no `new`. RISC-V's has it.
    - `arch/aarch64/watchdog.rs`, which these ports include by path,
      uses `super::gic` and `super::pnmi` (k223-arm-1's pseudo-NMIs).
      On i686 also x86's `timer` and a u64 register class.
    - device.rs's `op::OPREGION` match (k217-kms-1) does not cover
      s390x's `Bus::Subchannel` and `Bus::Console`.
    - x86/../x86_64/apic.rs:271 and threads.rs:1127 on i686.
    - Owners: the ports' authors (TheJat-WSL's K171/K172/K173/K175 lines)
      with k254-fpu-1, k223-arm-1 and k217-kms-1. These are not merge
      resolutions. None is in the night test.

### ports-64-jit-1 (8f7ea18da, TheKernel bb19ade1), after group 5

ports-all-1 is in neither origin/stack-g6-1 nor origin/stack-g7-1, so
ports-64-jit-1 goes in after group 5, as the coordinator said.
- It holds: ports-all-1, ports-32-1, ports-32-jit-1, k171-2/3,
  k172-5/6, k173-6/7/8, k175-9, k175-rv32-2, k175-armv7-2,
  k251-regs-1 and jit-1's TheTaaJ half.
- No OUT branch is in it (checked with `merge-base --is-ancestor`).
- TheKernel a212008b, TheTaaJ 67c0c3bbf.
- The ports line lacks k169-sv39-1/2, k161-pagesize, K94's AArch64
  half, J29 part 2, k262-4, k168-5 and k254-fpu-1. No branch on origin
  joins the two lines, so 23 kernel files conflicted.
- **paging.rs**: the ports line's version: typed table accessors
  (`table_at(..).get/set`), Radix, ArmLpae, Sv32, W^X, and the
  per-level `root_entries` already. The stack's own parts are carried
  onto it:
  - k169-sv39-1's three-level boot shape (`THREE_LEVELS`, `at_boot`,
    `use_three_levels`, `native()`);
  - K94's `no_global` field, `set_no_global`, `mirror`,
    `count_mapped` and `MapError::NotMapped`;
  - their four tests.
  - `no_global` is applied before `map` builds its leaf: the ports line
    makes the entry from the flags first, for its W^X check. Placed
    after that, as at first, the K94 test failed: bit 11 was not set.
- **RISC-V, now RV64 and RV32 in one arch directory:**
  - mmu.rs's `satp_for` takes the probed `MODE` on RV64, so both
    `satp` writes use Sv39 or Sv48 as the boot found. `MODE`,
    `take_boot_mode` and `mode()` are RV64-only.
  - The RV64 test page is in the Sv39 half's heap room.
  - boot_riscv64.rs: the mode probe and its `[cpu] Sv39/Sv48 on` line
    are RV64-only; RV32 says Sv32. k169's 128 GiB direct-map limit and
    the tree copy are shared: harmless on RV32.
  - traps.rs: J29's `fetch_in` through the frame's `cause()` and
    `address()`.
  - context.rs: `FpArea::new` kept beside RV32's `fp_words!`.
- windows.rs: SV39 gets `ram_base: 0`. `NATIVE` is SV39 on RV64, beside
  WPPC64, W32_ARM and WRV32.
- mm.rs:
  - the firmware map (k217-kms-1) kept, then the ports line's high
    memory lines;
  - the fixed-places assert excludes RISC-V, MIPS64, SPARC64 and
    PowerPC64;
  - the MMIO room check also skips PowerPC64.
- process.rs:
  - `debug_memory` is the ports line's walk closure (it tells the CPUs
    on every way out), with J29's file pages: the prefetch before the
    lock, and `file_page_now` inside the walk.
  - k262-4's `debug_allocate` is kept. It now zeroes its frames through
    `mm::with_page`, because `program_frame` gives high memory first on
    32 bits (k175-8).
- device.rs: k168-5's DMA lines, with RV32 and ARMv7 in the cfg.
- abi: K251's `CHANNEL_CALL_REGS` 112 and `CHANNEL_REPLY_RECEIVE_REGS`
  113 beside 108, 109 and 115. `LAST` stays `MEMORY_SAME_ACCOUNT`
  (115). fuzz.rs `NUMBERS` stays 120.
- Everything else in the kernel (cfg lists, the new ports' modules,
  programs.rs, hwcap, elf): the ports line's side, a superset of the
  stack's. tlb.rs dropped `x86` from the ports' list because the ports
  line moved it into x86_64's arm.
- TheTaaJ:
  - servicefile: both sides.
  - shell.service and EXPECT_NAMES: `jit` after `imaged`, beside the
    stack's nic.wlan, keyring.kernels, gpu3d, efi and efi.look.
  - init.rs `named` 213.
  - serial.rs: the ports line's (a superset).
  - Makefile: both sides' programs and tests (mmappaged with
    jitcheck/jitdeny; paged64/swaplimit64 with jit64, and in
    TEST64_PARTS), the PowerPC64, ARMv7 and RV32 sections, and
    `.PHONY`'s union.
- Host tests after it: abi 140, kernel64 lib 1116.
- **Fixed after it:** `process::code_cache_steps` warned "never used"
  in x86_64's build. Its one reader, selftest's `jit()`, is for the
  ports only. The function is marked `allow(dead_code)` off the ports;
  to be carried by ports-64-jit-1.

### Group 6

Merged in stack-g6-1's order: j29-paged-2, then k85-half-1, then
j78-cache-2. j29-paged-1, j102-reseal-1 and k133-keys-test-1 were
already in. stack-g6-1's k88-restart-1, k256-offline-1, k228-mq-1 and
k251-regs-1 are not on the list (k251-regs-1 came with
ports-64-jit-1).

- **j29-paged-2** (ccb72cc39, TheTaaJ b8c80dce3): no conflicts but
  the kernel pointer.
- **k85-half-1** (TheTaaJ 8b0820433):
  - TheKernel: memory_object.rs's `MemoryObject::paged`. J29's
    `clean` (signature and seal) is joined with k85-half-1's lists,
    which come from above the kept half (`mm::with_heap_share`), as
    stack-g6-1's TheKernel 5ee4da03 joined them (mail 441's
    k85-half-1 x j29-paged-1). That version also has K88's restart
    fields (`pager: IrqLock`, `key: AtomicU64`, `orphaned`), but
    k88-restart-1 is not in this stack, so they are left out.
    memory/mod.rs gets `share` beside `user_layout` and `windows`.
  - bigobj.rs: k85-half-1's `flood` argument first, then K161's
    page-size walk.
  - kernel64 lib: 1124 tests.
- **j78-cache-2** (61690d23f, TheTaaJ c6aff62ba; it holds
  j115-commit-2 and j78-cache-1, as allowed). The kernel's dc988087 was
  already in.
  - taajfs/src/lib.rs exports both: `View`, `WipeBegun`, `Reseal`.
  - **Not a text conflict, found by taajfs's host tests (fixed in
    4cf7e36b9):** j78-cache-2 put the cache's device in a
    `sync::Lock` and the volume's in a `DevCell`. So:
    - k109-repair-1's three slot-block forwards in cache.rs
      (`rewrite_own_slots`, `own_slots_pending`, `check_own_slots`)
      now go through `get_mut()` and `lock()`;
    - j67-taajfs-1's guarded-volume tests read and write the medium
      through `Volume::device()` and `device_mut()`.
  - taajfs: 544 host tests pass. Its src tests went from 458 to 478,
    so none was lost.

### Group 7

- **k264-4, k264-5** (TheTaaJ eca94fc3d, d0706aab1): no conflicts but
  the kernel pointer.
- **k242-voice-1** (TheTaaJ 99f9e8413): hda's tests and audio.rs keep
  both sides. audio-k239-k242-1's surround order and sample width
  stand beside K242's play format and echo link. The echo canceller is
  fed the samples as written to the ring, after the reordering. hda:
  108 tests.
- **k219-firmware-1** (TheTaaJ f04521d07): no conflicts.
- **k219-a2dp-1** (TheTaaJ 072012e45), as stack-g7-1's 9b25cb90e
  joined them:
  - sim.rs's `Note` keeps both `Firmware(..)` and `Audio`/`Heard`;
  - btd.rs runs `load_firmware` before `drive`, and gives `drive`
    `&mut speakers`;
  - the servicefile tests keep keyd's keyring.kernels/keyring.wifi
    beside btd's bluetooth.audio;
  - shell.service and EXPECT_NAMES get `bluetooth.audio` after
    `bluetooth.admin` (mail 441's j67-taajfs-1 x k219-a2dp-1);
  - init.rs `named` is 215 (213 and a2dp's two);
  - bluetooth: 298 tests; servicefile passes.
- **k219-reconnect-1** (TheTaaJ 55ef384bb): no conflicts but the
  kernel pointer. `abi::audio::PRESENT` (13) appears once; audio's
  requests are 2-18, none repeated.

### Last: k234-k232-rest-1 (TheTaaJ b2b972480)

- Makefile: run-disk and run-aarch64-disk keep the stack's taajui and
  terminfo packages and add k234's `$(IPADIC_WORDS)`.
- gui64-test keeps the stack's `taajui64` with k234's note on its disk
  (the kana words are not on it).

### The coordinator's two (after groups 4-7)

- **heap-coverage-1** (394648fea, TheTaaJ 02afde1dd): the K230 row in
  docs/items/era-19.md keeps both notes, heap-coverage-1's before
  mesa-3's. heap: 30 tests.
- **j115-commit-3** (7fda38ec7, TheTaaJ 4d9fe2a2b; the kernel
  unchanged at dc988087):
  - It brings idl/block.idl version 4 (WriteManyFua 13, Described's
    byte 20) and the regenerated protocols.
  - It replaces this stack's workaround bb8798eb3 (INFO_SIZE_V3):
    protocols/src/tests_block.rs is j115-commit-3's.
  - idl/abi.lock: the stack's lines, then block 4's.
  - `make idl` changes nothing. `make idl-check` passes. protocols: 52
    host tests.

### Newer tips (the coordinator's later message)

- **k234-k232-rest-1** at 348a7d3ea, TheKernel 9d1b484d (TheTaaJ
  9a6f20dc7): a fast-forward of the d1f6e82c2/3e92fa06 merged above,
  plus desktop-k232-2-fix merged in. desktop-k232-2-fix's commits on
  both sides were already in (through stack-mak-1), so only the kernel
  pointer moved.
- **k168-5**: TheKernel's k168-5 is at 6605e305 (TheKernel 372d6ce6,
  TheTaaJ 50a63ef74). It now carries the aarch64-test.sh virtio-count
  fix that stack-night-1 made (752a9d1e): the same code line. One copy
  is kept, with k168-5's comment. TheTaaJ's k168-5 (731c0321f) had not
  moved; it was already in.

### Found by boot64-test: the shell's `services` list cut at 512 bytes

- **Evidence:** boot64-test, the first smoke boot of phase 2, FAILED
  in EXPECT_NAMES: `no output matching "^keys display ... efi.look\s*$"`.
  The serial log shows `... windows.sessions efi ef[shell] ran
  "services"`, exactly 512 bytes of the list, and then nothing.
  The registry's `shell may ask for:` line was whole.
- **Cause:** the shell's `services` writes its list through `say!`,
  which formats into a `Buffer::<512>` and drops the rest. The list
  was 498 bytes in phase 1. jit-1's `jit` and k219-a2dp-1's
  `bluetooth.audio` made it 518. Each branch alone stays under 512;
  together they pass it. It fails every time, not a race.
- **Fix (cef4bfbe9):** the list is joined into a String and written
  whole (`self.write`, which has no such limit).
- **Proof:** boot64-test run again after the fix (one rerun: cause
  found, code changed) - see the smoke boots below. That rerun was
  started and then stopped (by me, before its end): the coordinator's
  three newer tips came in, and the boot had to be of the final tree.

### Review-fix tips (the coordinator's next message)

Each is a fast-forward of what was merged before:
- **k94-a64-2** at c5296f707, TheKernel 2fa62348 (TheTaaJ
  b560c10cf): the EFI restore-order fix and the Falkor E1003
  workaround. No conflicts; `secondary_main` stays as resolved before.
- **swap-limits-1** at bfa3b8fb7, TheKernel eb4a83d7 (TheKernel
  22f30faf, TheTaaJ a61888109): the pending cap, MEMORY_SAME_ACCOUNT
  needing WRITE, the per-process docs.
  - abi's MEMORY_SAME_ACCOUNT doc is swap-limits-1's, with this
    stack's note of which of 108-114 are in.
  - who-does-what: its newer row.
- **k125-lock-1** at eeda45486 (TheTaaJ ffc2fae18): a journal line and
  a display.rs comment. No conflicts.
- **Found by the build after them (fixed in 9753b2a97):**
  swap-limits-1's newer swapd sizes its pending cap with
  `max_pages(page_size, BATCH)`. The stack's swapd has had
  `BATCH_BYTES` and `batch(page_size)` since k161-pagesize-2, so
  `BATCH` no longer exists: E0425 in user64, user-aarch64 and
  user-riscv64. It is now `batch(page_size)`, still at least four
  batches. swapkeep: 13 tests.

### The try_lock bug (TheJat-WSL's mail 506), fixed here (45db571ea)

- **The bug** (on main since 2026-11-26): user/src/sync.rs's
  `Mutex::try_lock` was `self.lock.try_lock().then_some(MutexGuard {
  mutex: self })`. `then_some` is eager, so on failure a guard was
  built anyway and dropped at once, and its Drop unlocks. Every failed
  try_lock freed a lock another thread held.
- **Who it hit:** libc's poll on sockets; the pipes'
  ready/held/read_now (the Python pool corruption); message_buffer's
  KEPT; descriptors' INPUT; files' windows.
- **Fix:** `then(|| MutexGuard { mutex: self })`. It is to be carried
  by trylock-fix-1 (TheJat-WSL's), not yet on origin. When it appears,
  merge it and keep one copy.
- **The whole tree searched** (TheTaaJ's crates and TheKernel; 822
  `then_some`):
  - Every use whose argument builds a type with a Drop impl in its own
    crate, calls a function, or names a guard or lock was read.
  - The other matches are message structs that share a name with a
    Drop type elsewhere, or pure reads: `le32`, `Disk::logical` (a
    field), `Rsn::pmf`, and crashrecord's `u64_at`, after its header
    length is checked.
  - sync.rs's was the only one with a side effect.
- **Host test,** fileserver/tests/sync_lock.rs (3 tests): it compiles
  the real user/src/sync.rs, with the futex calls stood in for. A
  failed try_lock leaves the lock held, whether it was taken by
  try_lock or by lock.
  - With the old line, two of the three fail.
  - fileserver/tests/message_buffer.rs swaps in std's Mutex for
    sync's, which is why the host tests never saw this.
- **For test64's failures:** a multithreaded failure with poll (Python,
  cargo, ssh, the shell's jobs, pipes) could have been this bug before.
  With the fix in, one that still appears has a new cause.

### k217-kms-2 (58bdc9c6d, TheKernel 4b3ce63a; TheTaaJ ecb335dad)

- TheJat-WSL's, after four review rounds. It builds on k217-kms-1,
  already in, and holds no OUT branch. The kernel's 4b3ce63a was
  already in.
- init.rs: igfx is started with its PCH id (`start_with_arguments`,
  at the default weight; igfx.service sets none). Every other service
  is started with its file's weight (`start_weighed`, k100-weight-1).
  No service file sets a `weight` yet.

## 6. TheJat-WSL's dry runs g6 and g7, pipe-capacity-1, checkboot-leftovers-1 (phase 3)

At the coordinator's word: merge origin/stack-g6-1, then
origin/stack-g7-1. Where the stack had resolved the same merge
differently, keep the union. Where the dry run carries a fix for its
own branch, take its side. Then pipe-capacity-1 and
checkboot-leftovers-1. origin/trylock-fix-1 is still not on origin
(fetched at 05:40Z), so the stack's own try_lock fix (45db571ea) stands
alone.

### stack-g6-1 (78cf92393) -> 14d0d41ac

It brings k88-restart-1, k256-offline-1 (with k256-numa-1,
k91-bigpages-1 and fault-cost-1) and k228-mq-1 (with m6-sched-1).

Kernel: TheKernel dd0ace18, the merge of b1bfe4b1. K91 big pages and
K256 NUMA are joined with K175's high memory, which the stack already
had:

- frame.rs:
  - Both sides' fields. add_head/remove_head keep both high_counts and
    node_counts.
  - One take_block (the old split_out), counted by `count(first, 1 <<
    order, false)`.
  - set_zones' split moves the high counts and hints too.
  - allocate_block_on takes low memory only.
  - New test `numa_zones_and_high_memory_keep_their_counts_apart`. It
    fails without the set_zones part.
- mm.rs:
  - refill tries high memory first, then the program's nodes.
  - The image's big pages: first those in the direct map, then those
    after it.
  - map_giant uses the windows' low part and physical offset (K175).
    It skips mips64 and sparc64.
- memory/windows.rs: map_direct steps over a big page already in the
  way (HugePageInTheWay).
- paging.rs:
  - MapError gets both sides' variants.
  - giant_pages is false for the ports' formats.
  - free frees a big page by level, or frame by frame.
- devices.rs: the MSI-X line chosen under PLACING.
- sched, threads, reclaim, selftest, system: both sides.
- riscv64-test.sh: K91's `big` boot (2 GiB).
- kernel64 lib: 1166 tests.

TheTaaJ:

- nic.rs: k228-mq-1's multi-queue card (pairs, a control queue,
  `Plan`). The stack's s390x virtio-ccw card (k172-4) is carried onto
  it:
  - `Registers::Channel` beside Modern, with its match arms.
  - `Plan::receive_room`: pair 0's receive queue stays short of the
    channel's command scratch and indicators.
  - `start_on_channel` goes through `modern_queues` and `finish`, with
    one pair.
  - The VERSION_CHANNEL dispatch collects its line in `lines` (fixed in
    the g7 commit: the first try used the old variable).
  - **Proved only by the s390x boot (`s390x-test`), not run here.**
- Makefile:
  - pagedprog stays on the paged tests' disks alone. That is the
    stack's PAGED_PROGRAMS, and g6's PAGED_DISK_PROGRAMS is the same
    list.
  - pagerrestart goes on the disks.
  - pagerrestart64-test sits beside swaplimit64-test, and
    aarch64-numa-test beside aarch64-hang-test.
  - The run disks take the paged programs too.
  - .PHONY is the union.
- taajfs exports: HeldVersion beside View, WipeBegun and Reseal.
- fuzz NUMBERS stays 120: k88's MEMORY_ATTACH (110) is below LAST
  (115). No call number is repeated.

### stack-g7-1 (19e4988f6) -> 55154d5ac

It brings m7-power-1, m8-small-1, k236-video-1/2/3, k264-6,
k203-split-1, k203-threads-1, eintr-1 and tpm-crb-1.

Kernel: TheKernel 5fec43fa.

- abi display: SCALE 32 (desktop-k232-1), then m8-small-1's SUBPIXEL
  33 and MOUSE_KEYS_SPEED 34.
- abi audio: k240's CARDS..POSITION (14-18) kept. g7 has none.
- aarch64-test.sh's plain boot expects both K91's lines and
  m7-power-1's "no thermal zones".
- kernel64 lib: 1172 tests.

TheTaaJ:

- gui protocol:
  - SUBPIXEL is 25, after DROPPED 24, as agreed.
  - Its fuzz inputs sit beside SCALE's and DROPPED's.
  - counter.rs ignores Subpixel.
- display.rs: FIXED is 24 (the log-in checker 20, the window limit 22,
  subpixel text 24).
- settings ROWS is 9, and search SETTINGS is 49.
- libc:
  - wait_used keeps the stack's (status, used) pair, with eintr-1's
    error code.
  - audio sits beside gpu3d.
  - static_assert appears once (mesa-1's).
- idl/abi.lock: power's Thermal and Savings added.
- Makefile:
  - vplay sits beside sc on the run disks.
  - The three video tests are in TEST64 beside TEST64_SC_PARTS.
  - LIBC_SO_LIBRARIES has both big and latetlsuse.
  - .PHONY is the union. The first try put words after a line's
    trailing backslash ("missing separator"); fixed before the commit.
- EXPECT_NAMES, shell.service, servicefile's keyd checks and init's
  `named` (215): the stack's. g7's names were all in them already
  (checked word by word).
- docs: the K203 and K236 rows keep both sides' notes.
- net/src/stack.rs: k203-threads-1's `promised[].fetch_update` warns
  as deprecated with user64's toolchain. It is now `try_update`, as
  the rest of the tree has it. net: 185 + 13 tests.

### pipe-capacity-1 (4ca2745dc, TheKernel 65469dbd) -> d6bcad62d

- Kernel TheKernel 6d1bb6af. channel.rs: K251's `put_back` sits beside
  `peek_up_to`/`receive_up_to`/`splits`.
- The two paths do not meet. K251's register delivery hands a waiting
  receiver only a message that fits its buffer (`length <=
  w.capacity`). A longer stream message is queued, and the queued
  receive takes it in part.
- kernel64 lib: 1183 tests. (The first join lost put_back's closing
  brace; fixed before the commit.)

### checkboot-leftovers-1 (1f843fe1b, TheKernel 42954991) -> 480de6b55

- No conflicts (TheKernel 6891c08d). check-boot.sh keeps the stack's
  other changes.
- `kernel64/scripts/ps-leftovers-test.sh`, run once: **passed**. Every
  known difference passes, alone and together, and a leak beside them
  is still caught.
- boot64's log from the first smoke run was not kept: the stopped
  proof rerun overwrote build/serial64.log, and it holds one `ps` table
  only. The new rule is checked on this phase's boot64 smoke run
  (below).

### Ancestors (`git merge-base --is-ancestor origin/B HEAD`), on 480de6b55

All yes: m7-power-1 b2d3ce5d9, m8-small-1 1872716e9, k219-present-1
802c4be4c, k236-video-1 7f2d0c3cb, k236-video-2 17d275f14, k264-5
f55c7d3cc, k264-6 43003de46, k203-split-1 48eda4668, k203-threads-1
2b8c477b6, eintr-1 3c1dd84c7, tpm-crb-1 bfbe55725, stack-g6-1
78cf92393, stack-g7-1 19e4988f6, pipe-capacity-1 4ca2745dc,
checkboot-leftovers-1 1f843fe1b, and k236-video-3 bceb60fa3 (in g7).

Of the OUT branches, only j78-cache-1 is an ancestor, through
j78-cache-2, as allowed.

### Fixes found by the checks after the merges

- **kernel64 did not build** (TheKernel cbd9c7df). swap-limits-1's
  `forget` (K291's FORGET) read `self.key` and `self.pager` as plain
  fields, but k88-restart-1 made them an AtomicU64 and an
  IrqLock<Object>. It now uses `key.load` and `pager_end()`: the pager
  as it is now, with no lock held while sending. An unused `MapError`
  import in mm.rs is gone too.
- **boot64-test's iso64: "Disk full"** (a94ebd850). The stripped kernel,
  with its programs, is 16,799,960 bytes, past the 16 MiB x86 ESP.
  - ESP64_KIB is now 32768, as AArch64's and El Torito's most.
  - big64-test's ESP (the same kernel) uses ESP64_KIB, not its own 16384.
  - The installer's ESP was 32 MiB already.

### Checks (on a94ebd850)

- **Builds, no warnings:** user64, kernel64 (after cbd9c7df),
  user-aarch64, kernel-aarch64, kernel-riscv64.
- **idl-check:** passed.
- **journal-check:** 170 unnumbered entries, each its own, each with its
  testing note.
- **lanes-check: FAILS** with "K296 is open and in no lane". tpm-crb-1
  (TheJat-WSL's) added the K296 row in era-29.md but no lane. The same
  failure is on origin/tpm-crb-1 and origin/stack-g7-1. Not fixed here:
  lanes are not this stack's to assign.
- **`make -nk test64`:** the only failure is git64's known `-n` failure.
  It now shows through vplay-run64-test, whose `+$(MAKE) run-disk` runs
  even under -n.
- **Duplicates:**
  - no call number repeated (114 consts, LAST 115);
  - no idl request number repeated (24 files);
  - abi.lock has no repeated (protocol, version, number);
  - gui's event kinds are all different (27);
  - display's 32-34 are SCALE, SUBPIXEL, MOUSE_KEYS_SPEED.
- **Host tests:** all pass.

  | Crate | Tests |
  |---|---|
  | kernel64 lib | 1183 |
  | abi | 140 |
  | gui | 407 |
  | devices | 235 |
  | virtio | 117 |
  | console | 110 |
  | fileserver | 277 |
  | swapkeep | 13 |
  | usb | 157 |
  | hda | 108 |
  | bluetooth | 308 |
  | heap | 30 |
  | taajfs | 545 |
  | protocols | 54 |
  | servicefile | 62 |
  | tpm2 | 26 |
  | registry | 37 |
  | net | 185 + 13 |

  libc-test passed. The known test-only warnings remain: usb 2,
  taajfs 2.

### Smoke boots (under the lock, one at a time)

- **boot64-test:**
  - The first run stopped at iso64's "Disk full" (16 s).
  - After a94ebd850, its one rerun **passed** (708 s). That also proves
    the `services` 512-byte fix: EXPECT_NAMES matched up to
    `efi efi.look`.
  - checkboot-leftovers-1's rule on that log
    (`ps-leftovers.awk`): **pass**.
- **aarch64-test: passed** (215 s). It includes the plain boot's K91 and
  no-thermal-zones lines.
- **gui64-test: passed** (292 s). This run already used the 32 MiB ESP.
- **Threads selftest churn:** "200 threads spawned and reaped, nothing
  leaked". No NMI or stall line names `Scheduler::offer` or
  `schedule_as`.
- **Not run here (for the full test):**
  - riscv64-test's `big` boot (K91 x K175) and numa64 /
    aarch64-numa-test (K256 x K175 in frame.rs);
  - s390x-test (nic's ccw card on k228-mq-1);
  - pagerrestart64-test, swaplimit64-test;
  - the video tests.

### sched-fair-1 (ed3c8d3c3, TheKernel a307999f) -> d81521e9b, before the full test

At the coordinator's word, the first full test64 was stopped 18 s in,
while it was still building the shared parts (build-bootloader,
user64...). No boot had started. Only my own processes were stopped,
by PID, and the lock was free afterwards.

sched-fair-1 fixes the churn stall's cause. `Scheduler::account` lost
counts under a microsecond and charged a host stop in full. Its merge
is TheKernel 46db5486. sched.rs had two conflicts:

- K257's PACK_WAKES/PACK_BURST_NS sit beside MOST_COUNTED and
  charged_at_most.
- account_locked keeps k100-weight-1's ran_ns and group weighing
  (`share()`), with sched-fair-1's slice cap and kept remainder
  (`vrest`). The weighing is applied before the division. At
  WEIGHING_ONE that is exactly sched-fair-1's arithmetic; at any other
  weighing the part of a microsecond is kept too.

Results: kernel64 lib 1185; kernel64 and kernel-aarch64 build with no
warnings. Expect a new `[sched] counts over a slice, charged a slice
...` line in the threads self-test.

## Checks at the end (on bb8798eb3 and before it)

- `make user64 kernel64 user-aarch64 kernel-aarch64`: built, no warning.
- `make idl-check`: passed.
- `make -nk test64`: clean but for the known git64, git-aarch64 and
  netsurf64 `-n` failures of a fresh tree.
- `tools/lanes-check.py`: every open item is in one lane.
- `tools/journal-check.py`: 93 unnumbered entries, each its own, each
  with its testing note.
- Host tests:
  - kernel64 lib 861;
  - abi 122;
  - gui 400 (all suites);
  - devices 196;
  - protocols 52 (after the fix above);
  - virtio 98;
  - console 109;
  - taajfs 519;
  - fileserver 270;
  - swapkeep 12;
  - usb 157;
  - hda 78.
- Duplicate numbers: no idl/*.idl repeats a `request NAME N` number,
  and no event `kind N (X)` has two names in one direction.
- Numbers as the notes say:
  - calls 108 SCHED_GROUP_WEIGHT, 109 JOB_TERMINAL, 115
    MEMORY_SAME_ACCOUNT = LAST (110 and 112/113 not present);
  - fuzz NUMBERS 120;
  - window requests 18 Frame, 19 Scaled, 20 DragFile, 21 Drops,
    22 Buffer, 23 Fullscreen;
  - window events 21 CHOSEN, 22 SHOWN, 23 SCALE, 24 DROPPED,
    25 SUBPIXEL, 26 BUFFERED, 27 FULLSCREEN_STATE;
  - sessions-door kinds 5 PROGRAM, 6 CHECKER;
  - libc kinds 12 SHOWN, 13-15 COPY/CUT/PASTE, 16 BUFFERED;
  - EXPECT_NAMES with `nic nic.wlan` and `files.slots gpu3d
    windows.sessions`;
  - init's `named` 212.

## Smoke boots (one at a time, under /tmp/taaj-test64.lock)

All three on bb8798eb3 (TheKernel 3902a40b, TheBootloader 9a72a3a),
with KVM (this machine's TAAJ_ACCEL).

- **boot64-test: passed** (12 min 53 s, with smp64-test, which passed).
  - EXPECT_NAMES matched with both `nic.wlan` and `gpu3d`.
  - clib had no FAILED line.
  - The bootloader's known warnings, from the build it makes, not
    fixed:
    - print.c:170, 182, 192, 210, 219 `-Wpointer-sign`;
    - print.c:175 `-Warray-bounds` (index 8 past `char[5]`);
    - nasm's print32.inc:117 `-w+regsize`;
    - vesa.inc:440-441 `-w+zeroing`;
    - lld-link's `-dll:no`.
- **aarch64-test: FAILED**, in 6 of its 34 boots: disk, disk-v3,
  disk-ro, disk-level, disk-noncoherent and modern, each with `not
  exactly N virtio devices reported`. The other 28 passed: reserved
  479 MiB free and reserved-high 6110 MiB, both inside the read range
  of TheKernel 7c08c41e; nogic halts as meant.
  - **Cause: k168-5 (TheJat-WSL's, in stack-a-1), not a merge.**
    - TheKernel 0e42b95e ("k168-5: ... a virtio place's DMA said") made
      kernel64/src/device.rs print `[virtio] 0x...: its DMA allowed, for
      its driver` and `[virtio] 0x...: reset, its DMA stopped - ...` on
      AArch64 and RISC-V.
    - aarch64-test.sh's device count is
      `grep -acE '^\[virtio\] 0x[0-9a-f]+: '`, which counts those lines
      as devices too.
    - Evidence, each failed boot's log: lines matched, the DMA lines
      among them, and the boot's devices.
      - disk: 7, 5, 2 devices.
      - disk-v3, disk-ro, disk-noncoherent: 6, 5, 1.
      - disk-level: 5, 4, 1.
      - modern: 2, 1, 1.
      - In every one, matched less DMA lines is exactly the device
        count, and `[virtio] 32 places ...: N with a device` agrees.
    - The script is the same on origin/k168-5 and origin/stack-a-1
      (TheKernel 042132fb, line 391). No origin branch changes it.
    - Not fixed here, as asked: a branch's own fault. The fix is one
      line in kernel64/scripts/aarch64-test.sh: count only the
      discovery lines, for example
      `grep -aE '^\[virtio\] 0x[0-9a-f]+: ' "$log" | grep -avcE ': (its DMA allowed|reset, its DMA stopped)'`.
    - No other script counts these lines (grep of kernel64/scripts).
  - **Fixed afterwards, at the coordinator's word** (phase 2):
    TheKernel 752a9d1e changes that one line, and TheTaaJ 230e6b8d3
    points to it; both say it is to be carried by k168-5
    (TheJat-WSL's). kill-test.sh's lines 278 and 280 match the DMA
    lines on purpose and stay.
  - **Rerun once after the fix: aarch64-test: all passed** (2 min 29 s;
    all 34 boots, the six disk boots among them).
- **gui64-test: passed** (3 min 25 s).
  - The merged gui-test order ran as reasoned: notes' steps, `[notes]
    closed (ok)`, then k125-lock-1's limits with the focus on the
    terminal (`focus: window 7 "terminal"`), `extra window 4 refused`,
    `full screen refused`, Super+F and Ctrl+Alt+Delete.
- The threads selftest's churn (TheJat-WSL's question about
  tick-window-2): `[selftest] threads: ... 200 threads spawned and
  reaped, nothing leaked` in every boot of the three tests (smp64's,
  boot64's, gui64's three, aarch64's 33 with threads). No hang, and no
  NMI line naming `Scheduler::offer` or `schedule_as`. The only NMI
  lines are the watchdog's "no performance-counter NMI ... left to the
  hardware watchdog" (and on AArch64 "no timer pseudo-NMI"). So no NMI
  watchdog was armed in these boots: a hang there would have shown as a
  stalled boot, and none stalled.

## Not done, or left

- tick-window-2, tick-window-1, reply-match-1: out (above).
- k125-lock-1's journal says the CheckAsk `password` field should take
  tools/idl's `secret` marker once k218-wifi-2 is stacked. It is stacked
  now. Not done: it changes a window abi.lock line under version 1, and
  is the branch's own step.
- The run disk's notes (J100 x k275-capi-1) and the gui-test order
  (k275-capi-1, gui64-stall-1, k125-lock-1) are inferences. gui64-test
  is one of the smoke boots; rundisk64-test and aarch64-gui-test are
  for the full test.

## The full test64 (on 7dadd6160, TheKernel 46db5486)

`flock /tmp/taaj-test64.lock nice -n 19 make -k test64`, with KVM, from
06:29:15Z to 10:01:13Z: **3 h 32 min**. 330 parts; **26 targets failed**
(304 parts passed). test64's own `FAILED:` line names only 7 of them:
see "test64's failed list" below.

### Per target

| Target | Result | Cause | Owner |
|---|---|---|---|
| ab64-test, tpmupdate64-test | FAIL (mcopy "Disk full") | the scripts' fixed 32 MiB ESP cannot hold kernels A and B (16.8 MB each: .rodata 14.9 MB of carried programs); the stack's kernel size | a decision: a bigger ESP (install.rs ESP_SECTORS and ab-test, efi-test, tpm-update-test) or fewer carried programs |
| speech64-test | FAIL | speech-test.sh:96's regex ends `-bit)?$`; audio-r4-1 lengthened `[audio] playing:`; on main too | audio-r4-1 (MaK-WSL): `(?:, (\d+)-bit)?(?:;\|$)` |
| aarch64-profile-test | FAIL | idle samples in `enable_interrupts`, no longer inlined since k223-arm-1's `pnmi::on()` | k223-arm-1 (MaK-WSL): `#[inline(always)]`, or accept it in profile-test.sh |
| hibernate64-test, hibernate64-uefi-test | FAIL | the resume's `hibernate` (92 MiB) killed out of memory at 256M: the image 23656 pages (12047 on 2026-12-18), fs's cache a quarter of its memory (j115-11, on main) | K245/hibernate (TheJat-WSL): fs drops its clean cache before the image, or the test gets 512M |
| usb64-test | FAIL | k13-pci-1 makes `_PRT` evaluate, so the xHCI's pin works ("its pin's interrupts (wired)"): usb-test.sh:163's "polled" expectation is stale | k13-pci-1 (MaK-WSL/devices): the test's expectation |
| satainstall64-test, handtest64-test | FAIL | install stops in step 3 after the EFI line, waiting on a disk answer (Region's receive_until); the ahci thread "ready" while a CPU idles | not found; a diagnostic boot |
| stickinstall64-test | FAIL | mount 1791 ms (limit 1500); fs's cache 29195 blocks (3690 before, j115-11) | hypothesis: fresh-page faults for every block, plus load |
| riscv64-test | FAIL (bigmem, smp4) | bigmem: k91-bigpages-1 x k169-sv39-2 (giant_pages true for Sv39, map refuses): **fixed here**, TheKernel 8ad2a265; smp4: load | quiet rerun with the fix: **all passed** |
| aarch64-jit-test | FAIL | jitcheck killed by EC 0 (`udf`, zeros run): an untouched page made code was runnable on AArch64 | not found; hardening: zero page mapped no-execute, SIGILL in jitcheck |
| coverage, kernel64-test | FAIL | virtio/src/blend.rs:79 `then_some` is eager: `right - s.x` overflows in debug (release wraps); kernel64-test stopped at virtio, the crates after it not run | k229-blend-1 (MaK-WSL/desktop): `.then(\|\| ...)`; same pattern user/src/bin/kernels.rs:73, nvme/src/lib.rs:1051 |
| languages64-test | FAIL | put-fonts "no free blocks": LANGUAGES_DISK_BLOCKS 10240 too small for the stack's base disk | stack: raise it (measured) |
| aarch64-heapswap-test | FAIL; quiet rerun passed | quiet rerun: 22353 ticks (5635-6747 on 2026-12-25) | see aarch64-swap |
| aarch64-swap-test | FAIL, and FAIL quiet, and FAIL without sched-fair-1 | swapcheck 160: 24400 ticks quiet (27002 without sched-fair-1; 5834-10507 before), cache flips 468/527 (317-331 before); memory at boot the same (175 MiB vs 177-178) | a regression in the stack, not sched-fair-1 and not load; to bisect |
| stage2-test | FAIL | the harness maps up to 16 MiB; kernel.elf read at 0x300000 now ends near 0x1330000 | **fixed here**: TheBootloader 63a6576 (64 MiB); passed, 661 checks |
| vplay-run64-test (libc-shared64) | FAIL | build race: libc-shared64 / libc-package64 not in TEST64_SHARED, several parts built it at once, llvm-objcopy read a half-written object | Makefile (stack): add them to TEST64_SHARED |
| aarch64-conformance-test | FAIL | ctrun killed by a data abort on its own stack, then a kernel instruction abort at a kernel-stack address (garbage frame, f64 values in x4/x6/x8) | not found; candidates k254-fpu-1, k251-regs-1 |
| video-codecs64-test | FAIL | tools/host-ffmpeg.sh checks before `flock 9`, not after, then `rm -rf "$WORK" "$PREFIX"`: the parallel aarch64 part deleted the binary | k236-video-1: re-check after the flock; host-ffmpeg in TEST64_SHARED |
| aarch64-cmake-test, cmake64-test, cmake-cxx64-test | FAIL (all three) | cmake blocked (waiting) after its last ninja exited 0, CPUs idle, no late lines: not load, not one architecture | not found. **Not pipe-capacity-1**: cmake64-test with its merge reverted (TheKernel and TheTaaJ, scratch, cmake relinked against that libc) hung the same way, earlier. Next candidates: trylock-fix-1's poll paths, the process-exit wait; on 2026-12-16 the same steps passed |
| e1000-64-tcp-test | FAIL | timesync worked (03:28:38) but outside the window 03:04-03:13: ntp-host.py's clock starts before qemu-boot.sh waits for a CPU slot, and the boot waited 21.5 min in the queue | the test: start the servers after the slot, or the clock at the first question |
| unsafe-check | FAIL | process.rs:5173: k175-8's inner `unsafe` block has its SAFETY comment above the outer call | k175-8 (TheJat-WSL): move the comment into the inner closure |

Passed and watched: jit64, swaplimit64 (140 MiB in 14354 ticks),
pagerrestart64, conformance64, numa64, aarch64-numa, riscv64-pci,
aarch64-video-codecs, gui64, thread64 and aarch64-thread. s390x has no
boot in test64: only its host tests ran (elf and paging, passed). No line
anywhere names `Scheduler::offer` or `schedule_as`.

### test64's failed list

test64's last line says "FAILED: aarch64-cmake-test cmake-cxx64-test
cmake64-test e1000-64-tcp-test unsafe-check video-codecs64-test
vplay-run64-test". The run's own output (tee'd) has 26 failed targets.
build/test64-parts.log, which test64.sh reads for that list, holds only
the last part of the run, beside `make -n`-style recipe text and a dry
run's git64/netsurf64 errors: something rewrote it during the run, so
`make test64-again` would miss 19 failures. The writer was not found.

### Fixed on the stack after the run

- TheKernel 8ad2a265: Sv39's `giant_pages()` false (the merge
  interaction of k91-bigpages-1 and k169-sv39-2); the paging test
  says so. riscv64-test: all passed.
- TheBootloader 63a6576: the stage-2 harness maps 64 MiB. stage2-test:
  passed (661 checks, 0 failed).

### Reruns after the run (one each, said why)

- riscv64-test, with the Sv39 fix and on a quiet host (load 0.7):
  all passed - bigmem (the fix) and smp4 (so it was load).
- aarch64-heapswap-test, quiet host (a load hypothesis): passed, but in
  22353 ticks against 5635-6747 on 2026-12-25.
- aarch64-swap-test, quiet host: failed again (24400 ticks, 468 cache
  flips, 25 late looks of init). Then without sched-fair-1 (its kernel
  merge reverted, scratch): failed again (27002 ticks, 527 flips, 7 late
  looks). So neither load nor sched-fair-1; the boot's free memory is
  the same as 2026-12-24/25's passing runs (175 MiB against 177-178,
  fs's cache 10379 blocks then). A swap slowdown somewhere in the
  stack: to bisect (swap-limits-1 and k88-restart-1's pager first).
- cmake64-test without pipe-capacity-1 (its two merges reverted,
  scratch, not committed): failed the same way. pipe-capacity-1 is not
  the cause of the cmake hangs.


## Fixes after the full test64 (Part A), each proved by its own part

Each names the branch it belongs to, to be carried there later.
TheKernel b20dbe44..cc28ac63 (pointer: TheTaaJ 484cde8f6); TheTaaJ
058fbf0a7..ab8ab3270, and a7c949689 (jitcheck, Part B). Every
boot one at a time under /tmp/taaj-test64.lock.

### Bugs

- **virtio blend: `then_some` overflow** (k229-blend-1; TheTaaJ
  058fbf0a7).
  - Evidence: coverage and kernel64-test failed at virtio:
    `blend::tests::records_and_cuts` and
    `a_shade_covers_exactly_its_pixels` panicked "attempt to subtract
    with overflow" at virtio/src/blend.rs:79. kernel64-test stopped
    there, so the crates after virtio never ran.
  - Cause: `cut()` built its Shade with `then_some`, which is eager:
    `right - s.x` was computed for a shade wholly off the screen too.
    Debug builds check it; --release wrapped silently.
  - Fix: `.then(|| Shade { .. })`.
  - The same shape elsewhere: user/src/bin/kernels.rs:73 (boot-ab's
    `State::parse`): `left - b'0'` before `left` is known to be a
    digit - a corrupt boot.state's byte below '0' underflows. Also
    `.then`. nvme/src/lib.rs:1051 left as it is: `more_at -
    DOORBELL_BUFFERS` cannot underflow (more_at >= DATA, more than two
    pages, and line 1040 already subtracts DATA), has no effect and is
    cheap.
  - The tree searched again (TheTaaJ's crates and TheKernel, 844
    `then_some`): the 111 whose argument does arithmetic, indexes,
    calls or builds a struct were each read. The others index fixed
    arrays or slices whose bounds the condition does not guard but the
    code above does (gui's `bytes[5..]` after `len() < 5` returned,
    vbt's `child[7]` with `child_size >= 20`, block_service's
    `handles[1]` of a MESSAGE_HANDLES_MAX array), add constants to
    ticks, or build message structs that share a name with a Drop type
    of another crate. None other can panic or has an effect.
  - Proof: `make kernel64-test` passed whole (185 "test result: ok",
    exit 0; virtio's two tests ok, and every crate after it ran, tpm2
    included). coverage: virtio 94.9% (floor 92), its tests pass.
    coverage still fails, on two floors that failed the same way in
    the night run and are not this fix's: pkg 98.8% < 99 and devices
    96.6% < 100 (the stack's j100-updater/k106-release-1 and
    k217-kms/k76-devmgr-1/m7-power-1/usb-mic-1 code). See "Still
    failing".
- **speech64: the `[audio] playing:` regex** (audio-r4-1; TheKernel
  c5a67f12).
  - Evidence and cause: as above (item 2): the line now goes on after
    the bits ("16-bit; the card reads up to 256 bytes ...").
  - Fix: `(?:, (\d+)-bit)?(?:;|$)`, checked against the real line in
    build/speech64.log first.
  - Proof: speech64-test passed (recorded 5040 ms, played 5338 ms,
    said whole 5331 ms).
- **aarch64-profile: idle samples in `enable_interrupts`** (k223-arm-1;
  TheKernel b20dbe44).
  - Cause: `pnmi::on()` made `enable_interrupts` too big to inline; an
    interrupt that waited for the mask is taken on the instruction
    after `msr daifclr`, inside it.
  - Fix: `#[inline(always)]` - sound: the same instructions, run in the
    caller (pnmi::on and write_pmr are always-inlined already). The
    test is unchanged.
  - Proof: aarch64-profile-test passed.
- **usb64: the polled machine was wired** (k13-pci-1; TheKernel
  0f827390).
  - Cause: k13-pci-1 lets `_PRT` evaluate on the PC, so the polled
    machine's xHCI got its pin - correct behaviour, stale test.
  - Fix: the polled machine's controller sits under nine nested
    pci-bridges, past what the kernel follows to a root bus
    (pci::BRIDGES_MAX, 8, "None for a chain longer"): no route, so
    the polled path is still run. Also checked: init's "started
    without INTA#" line. The wired path on a pin stays prt64-test's.
  - Proof: usb64-test passed; the polled machine said `[init] usb:
    09:01.0 has no MSI, and the firmware does not say where its pin
    arrives: started without INTA#` and `[usb] xHCI 1.0 controller at
    09:01.0: ... polled`.
- **tpm2's crb_tests and the two-argument `seal`** (tpm-crb-1 x j102):
  nothing to do in this stack. Here `seal` has two arguments on every
  branch (j102-reseal-1, tpm-crb-1, main), and crb_tests.rs calls it
  so. tpm2's host tests: 26 passed, and passed again inside
  kernel64-test. The three-argument `seal` is on a branch not in this
  stack.
- **lanes-check: K296 in no lane** (tpm-crb-1; TheTaaJ 7832b6165).
  - Fix: K296's row in crypto's table (TheJat-WSL's).
  - Proof: lanes-check "every open item is in one lane"; ready-check
    "ready".
- **unsafe-check at process.rs:5173** (k175-8; TheKernel 7dcec843).
  - Fix: the SAFETY comment moved into the inner closure, just above
    `unsafe { core::ptr::copy(...) }`.
  - Proof: unsafe-check "every unsafe block, impl and public unsafe fn
    says why".
- **video-codecs64: host-ffmpeg.sh's race** (k236-video-1; TheTaaJ
  9e8835bc8).
  - Fix: the "whole build there" check (ffmpeg and its stamp) runs
    again right after `flock 9`.
  - Proof: a simulation in a scratch root with the build replaced by
    a 3 s sleep and two calls 0.5 s apart: the old script built twice
    and the first caller's ffmpeg was gone; the new one built once and
    both had it. Then video-codecs64-test passed (the films decoded,
    frames the host's). aarch64-video-codecs-test passed in the night
    run and was not run again.
- **vplay-run64: libc.so built by several parts at once** (k236-video-3
  and test64's list; TheTaaJ ab8ab3270).
  - Fix: libc-shared64 and libc-package64 in TEST64_SHARED. The parts
    get `-o` for them; a part's nested make (vplay-run64's run-disk,
    and llvm-put's for llvm64-test) runs build-libc-so.sh, which then says "up
    to date". host-ffmpeg is not added: a failed download there would
    stop every part, and its script now locks for itself.
  - Left: libc-package64's and libc-dev-package64's `pkgtool pack`
    still run in each nested run-disk (no up-to-date check); two
    nested run-disks at once (vplay-run64's and llvm-put's) could still
    write the same .pkg together. Not seen; a file target would close
    it.
  - Proof: vplay-run64-test passed; its run-disk said "libc.so
    (x86_64) is up to date".
- **languages64: no room for the words** (k234-k232-rest-1 x the
  stack's programs; TheTaaJ ab8ab3270).
  - Measured: make-test-disk with 20480 blocks, then put-fonts.sh:
    10363 blocks in use (tfstool fsck). LANGUAGES_DISK_BLOCKS was
    10240.
  - Fix: 12288 (48 MiB; ~1900 blocks, 18%, spare).
  - Proof: languages64-test passed.
- **e1000-64-tcp: the time window** (ntp-slew-1/K156's test; TheKernel
  cc28ac63).
  - Fix: ntp-host.py's clock starts at the first question, not at the
    server's start (the simpler of the two: nothing depends on when
    the boot gets its CPU slot).
  - Proof: e1000-64-tcp-test passed: "the clock is now 2030-01-02
    03:04:05 UTC", then 03:04:08 slewed.
- **test64's FAILED list named 7 of 26** (test64, entry 137; TheTaaJ
  3599e33cc).
  - Evidence: build/test64-parts.log holds two make data bases
    printed at 08:48:14 and 08:48:18, with `MAKEFLAGS = knp -j12
    -Otarget ... $(-*-eval-flags-*-)` - test64.sh's own parts make,
    plus -n and -p - and MAKECMDGOALS cprogs-riscv64-locked, ld128-test
    and libc-test (sub-makes of parts). None of it is in the run's own
    output: it was a `make -np test64` (or the like) run in this tree
    from outside, while test64 ran.
  - Cause: the test64 recipe line names `$(MAKE)`, and make runs such
    a line even under -n (-q, -t). So the dry run started a second
    tools/test64.sh: its `: > "$FAILED"` emptied build/test64-failed
    and its `tee` emptied build/test64-parts.log, while the real run
    went on writing at its own offset. Its 7 are the failures written
    after 08:48.
  - Fix: test64.sh reads MAKEFLAGS' first word (the one-letter flags)
    and, under n, q or t, says "a dry run" and exits before writing
    anything.
  - Proof: a simulation (a two-line Makefile running the old and the
    new script): `make -np` ran the old one and not the new; a real
    `make` and `make -k -j4` ran both. Then, in this tree, `make -n
    test64` and `make -np test64` said "a dry run", and
    build/test64-parts.log and build/test64-failed kept their times
    (10:01:13).
  - Not changed: tools/repeat.py (make repeat) has the same exposure
    to a dry run; it writes only build/repeat.

### Diagnosed after the run (Part B)

- **cmake64, cmake-cxx64, aarch64-cmake: the hang** - not 45db571ea
  as a fixed cause; not found.
  - Three x86 cmake64-test boots here, each on a quiet host, one at a
    time, cmake relinked each time against the libc built with it
    (build-cmake.sh configures again when libc.a is newer):
    - 45db571ea reverted (scratch, `then_some` back in sync.rs):
      passed.
    - try_lock as fixed, plus a scratch diagnostic (each failed
      try_lock sent its caller's file and line on standard error by a
      raw send): passed.
    - The tree as it is (fix in, the scratch undone): passed - every
      step, configure to tar.
  - So the fix does not make it hang every time: the night's three
    hangs were under test64's load, and the coordinator's rerun
    without pipe-capacity-1 hung too. A race, not a rule: cmake's one
    thread blocked (waiting), its last child exited 0, the CPUs idle.
  - The try_lock callers were read for re-entrant use (a lock
    tried by the thread that holds it, or code that needed a failed
    try_lock to free a lock): pipes.rs `ready`/`read_now`/`has_held`/
    `take_held`, descriptors' INPUT (`input_ready`,
    `take_input_held`), poll's socket, files.rs's windows,
    message_buffer's KEPT. None takes the same lock again with
    `lock()` after a failed try. One wait can hold a lock across a
    handler: Reader::read and read_input hold their lock through the
    receive, where signal.c runs handlers; a handler that polls or
    reads the same descriptor would wait for ever, before the fix and
    after (it is `lock()` there). cmake's libuv handler writes its
    signal pipe and reads its lock pipe, both other descriptors.
  - Note: cmake's heap is swapped memory (swapd's "heaps' sessions"
    opens as cmake starts), so the wait may be a page-in, which ties
    it to the swap slowdown below.
  - Proposal: reproduce under load (cmake64-test beside a busy host,
    or several at once), with the kernel's dump saying what a blocked
    thread waits on (the handle, or a page-in) - the dump says only
    "blocked (waiting)" now.
- **aarch64-swap, aarch64-heapswap: 3-4x slower** - not bisected here
  (each probe is a full AArch64 rebuild and a boot of 15-45 minutes).
  The candidates stay as listed above (k88-restart-1's pager,
  swap-limits-1, j115-11's cache size, j29-paged-2, k85-half-1). The
  first probe to make: the stack at ecb335dad (before stack-g6-1, so
  without k88-restart-1, k256-offline-1 and k228-mq-1, with
  swap-limits-1 and group 6's j29-paged-2, k85-half-1, j78-cache-2).
- **satainstall64, handtest64: install stops in step 3** - not found.
  - satainstall's dump: ahci's thread 314 "ready" with CPU 1 idle;
    QEMU's registers a moment later: CPU 0 halted, CPU 1 in a program
    (CPL 3). install sleeps in a receive_until for its disk's answer.
    handtest (NVMe): nvme running on CPU 2 in wait_any_until_ns.
  - Both are the installer's second disk on a driver that also
    serves the system's ("2 more channels from init": a further
    channel on the same controller); install64 (virtio) and
    stickinstall64 (NVMe, the stick its only disk) got through. The
    stop is while the ESP's 16.8 MB kernel.elf is written.
  - Candidates: k228-mq-1 (several queues on one driver) and the
    driver's second channel; a ready thread not run (sched-fair-1,
    k100-weight-1). Needs a boot with the driver's requests and
    answers traced.
- **aarch64-conformance: ctrun's stack, then a kernel stop** - not
  found.
  - ctrun (process 72) wrote its own stack at 0x4effe421a0 and the
    kernel found no level-0 entry: a whole 512 GiB of its space
    without a table - as if the CPU ran ctrun with another space's
    TTBR0 (a new one, nearly empty: math_cbrtl's, being started), not
    a stack overflow (that would be a missing level-3 page beside a
    mapped stack).
  - Then thread 515 (math_cbrtl's) took an instruction abort at a
    kernel-stack address, with a frame of zeros, f64 values in x4, x6
    and x8 (20.0, 1e9, 61.4) and vector 0x1_0000_0001: a switch frame
    read from the wrong place.
  - k254-fpu-1 changes nothing on AArch64 (FpArea stays empty there);
    k251-regs-1 writes back x1-x5 for calls 112/113 only. Next to
    look at: what changes TTBR0 or the switch frame on AArch64 in the
    stack (spawn's address-space switch, the ASID change in
    entry.rs:404/471, k94-a64-1/2 even when "not needed").
- **aarch64-jit: zeros run** - found; jitcheck fixed (for
  ports-64-jit-1; TheTaaJ a7c949689).
  - Cause: ports-64-jit-1 (TheKernel 4bf0f278, from review) maps a
    never-touched page of a read-and-run reservation as a zeroed frame
    of its own, runnable - before it, the shared zero page with
    NO_EXECUTE made a fetch fault for ever. jitcheck (jit-1) reads
    the page, then jumps into it: zeros run. On x86 that is `add
    [rax], al` with rax the code page: SIGSEGV, caught. On AArch64
    zeros are `udf`: SIGILL (EC 0), which jitcheck did not catch -
    "killed: unknown reason".
  - Fix: jitcheck catches SIGILL as it catches SIGSEGV and SIGBUS; its
    comments say a jump there faults "as the CPU takes zeros". The
    kernel is right as it is.
  - Proof: aarch64-jit-test passed ("code written at run time ran
    behind the jit handle ..."; jitdeny 8 checks), and jit64-test
    passed on x86 with the same jitcheck.

### Scratch changes, all undone

- user/src/sync.rs, twice, for the cmake hang: `then_some` back (45db571ea
  reverted), then a diagnostic in `try_lock`. Each was undone with `git
  checkout user/src/sync.rs`, and the tree rebuilt (iso64, cprogs64,
  cmake64 relinked) before the last cmake64-test, which passed on the
  tree as committed.

### Still failing (not fixed here)

- ab64-test, tpmupdate64-test: the 32 MiB ESP - waits for the user's
  decision (not touched).
- hibernate64-test, hibernate64-uefi-test: K245 and fs's cache, as in
  the run above.
- stickinstall64-test: the mount's time, as above.
- satainstall64-test, handtest64-test: install stops in step 3 (Part
  B, not found).
- aarch64-swap-test, aarch64-heapswap-test: 3-4x slower (Part B, not
  bisected).
- aarch64-conformance-test: ctrun's stack, then a kernel stop (Part B,
  not found).
- cmake64-test, cmake-cxx64-test, aarch64-cmake-test: hung under
  test64's load; cmake64-test passed three times alone here (Part B).
  cmake-cxx64 and aarch64-cmake not rerun.
- coverage: pkg 98.8% (floor 99) and devices 96.6% (floor 100) - the
  stack's new code (pkg: j100-updater-1/2, k106-release-1; devices:
  k217-kms-1/2, k76-devmgr-1, m7-power-1, usb-mic-1) without tests
  enough. virtio's, the one fixed here, is 94.9% (floor 92).
