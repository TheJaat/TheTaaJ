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
  - Not run again.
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
