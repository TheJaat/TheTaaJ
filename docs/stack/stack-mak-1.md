# stack-mak-1: MaK-WSL's pushed branches merged in one stack (a dry run)

2026-12-25, MaK-WSL, in ~/projects/TheTaaJ-wt-vk. A merge-only dry run of
the one-batch stack test: every MaK-WSL branch pushed and unmerged, in the
order agreed with TheJat-WSL, merged onto origin/main (831046758, the
kernel at e5ffca9b), to find and resolve the conflicts before the test.
Not pushed, nothing mailed. TheJat-WSL's branches come in their own dry
runs; git rerere is on in TheTaaJ and in kernel/, so the resolutions
recorded here are reused there.

How each merge was made: `git merge --no-ff --no-commit origin/BRANCH`;
the branch's kernel commit merged into kernel/'s `stack-mak-1` first
(always a real merge, so kernel/ holds every branch's kernel), then
`git add kernel`; the other conflicts resolved by hand, keeping both
sides' features. Two helpers did only the mechanical part: rows both
sides added to `docs/who-does-what.md` at one place joined (ours, then
theirs), and a row of `docs/items/*.md` that both sides added a note to
merged by characters. Generated files (docs/protocols, protocols/) were
never resolved by hand: `make idl` writes them from the resolved idl/.

## The merges, their conflicts and how each was resolved

- k291-2: kernel pointer only (kernel merge clean). 3086665fb
- m9-1: kernel pointer only. 99399f72a
- k169-sv39-2: kernel memory/mod.rs: main's `paged`, `reclaim_level` vs branch's `user_layout` -> all three. 9af1a6d42
- k161-pagesize-2: kernel swap-test.sh (main's swap-restart-1 kill check + branch's PAGE_KIB/SWAP_PAGES -> both, the check uses $SWAP_PAGES); kernel reclaim.rs (main moved ABOVE to memory::reclaim_level as 256 pages; branch made BATCH and ABOVE page-size scaled -> BATCH stays in reclaim.rs via pages_of, ABOVE in reclaim_level.rs is now 1 MiB in pages = 256 at 4 KiB, so the host test and the user's choice at 4 KiB unchanged); user heapswap.rs (both fixed the same 129-of-128 count: main's `kept`, branch's `before_discard` -> main's, comment names both). 5219d20ec
  checks: make -nk test64 clean (fresh tree's known git64/netsurf64 -n failures aside; build/c-riscv64 made for flock under -n); kernel64 lib 795 passed
- k254-fpu-1: kernel loongarch64/context.rs: main's real LoongArch FpArea (k170-1) vs branch's FpArea::new(uses) for every arch -> main's FpArea plus an FpArea::new that gives its default (as riscv64's)
- k254-fpu-2: kernel pointer only
- k252-wake-1: who-does-what rows (both added at the same place) -> both, ours first. Rule for every later who-does-what row conflict of this kind (script stack-union.py: base empty -> ours then theirs)
- k252-wake-2: kernel pointer only. checks: make -nk test64 clean, kernel64 lib 809 passed
- mesa-1, mesa-2, malloc-large-1, mesa-3, window-frames-2: clean. window-frames-1: kernel pointer only.
- k229-virgl-1: who-does-what rows -> both; idl/abi.lock (window-frames' window Frame/Shown vs the new gpu3d protocol, both appended at the end) -> both, main's first (append order; idl-check passes); ports/mesa/glspin.c usage lines (window-frames' --tick vs virgl's --headless --compare REF.ppm) -> both options in the comment and in the usage message (the code below merged cleanly with both).
- k229-compose-1 (holds window-frames-1 and k229-virgl-1, merged there in another order; main has window-frames-2 too):
  idl/abi.lock: nested conflict of order -> main's lines in main's order, then the branch's 12 new lines (gpu Bind..Presented, gpu3d Share/Shared, window Buffer 19/Buffered) in the branch's order; idl-check passes.
  libc/include/taaj/window.h: window-frames-2 renamed the Shown outcomes TAAJ_WINDOW_FRAME_*; the branch added the u.on values of TAAJ_WINDOW_BUFFERED (ON_GPU, IN_MEMORY, GPU_REFUSED, GPU_GONE) beside the old names -> the branch's four plus main's FRAME_ names (the old names gone, as window-frames-2 meant; no user of them left: grep).
  ports/mesa/glspin.c: usage lines -> [--tick] [--mark-memory] and --headless [--compare REF.ppm].
  user/src/window.rs: window-frames-2's damage -> damage_sent (bool) vs the branch's hand_over_resize split out for buffer() -> damage calls damage_sent, damage_sent calls hand_over_resize then sends and says whether it went; buffer() kept as the branch wrote it.
  window event numbers: SHOWN 22, BUFFERED 23; requests FRAME 18, BUFFER 19 - no clash.
- k275-menu-1: clean. k275-capi-1: kernel pointer only.
- k275-capi-2 (holds TheJat-WSL's clipboard-libc-1): libc/include/taaj/window.h header comment (window-frames-2's lock note vs the clipboard's) -> both sentences; event kinds: k229-compose-1's TAAJ_WINDOW_BUFFERED and the clipboard's COPY/CUT/PASTE all took 13 -> the clipboard keeps 13-15 (gui/src/ui/backend.rs writes KIND_COPY 13, KIND_CUT 14, KIND_PASTE 15 out, and clipboard-libc-1's journal lists them), BUFFERED moves to 16 - superseded by k229-blend-1's renumber, which takes the same 16 - (used only by name: ports/mesa/glwindow.c, glspin.c); libc/src/window.rs kind consts and taaj_window_event's match arms -> both, same numbers. (First resolved the other way, BUFFERED 13; redone before going on so rerere records the right one.)
- j99-system-1: semantic clash with k275-capi-1 - both put a package with a menu entry on gui64-test's and aarch64-gui-test's disks (notes; pcounter "Package counter").
  Makefile: both calls, put-menu-package first (it writes packages/active whole; put-notes' put-store-package adds its line to what is there).
  kernel gui-test.sh: the first menu steps keep k275-capi-1's tolerant `see:,-,chosen,...` (the /system/apps read may come late); the empty search's check is `settings(, Notes, Package counter)?` (sorted by name, one read gives both); j99's `menu: 6 entries, 1 from` -> `7 entries, 2 from`; notes' `[0-9]+ entries, 1 from` -> `2 from`; notes' window place moved one step of the 32-pixel cascade, since pcounter's window now opens before it (PC 264,214 -> 296,246; AArch64 232,182 -> 264,214) - an inference from the script's comment, to be proven by gui64-test and aarch64-gui-test.
- k270-more-2: clean. j82-shell-1, k13-pci-1: who-does-what rows -> both; kernel pointer.
- k45-k253-1 (startup bits 12, 13, left bit 11 to j82-shell-1 on purpose):
  kernel abi/src/lib.rs startup: ERROR_ELSEWHERE (1 << 11) and BACKGROUND/TOSTOP (12, 13) with job_terminal() -> all; the "not merged when this was written" note reworded.
  init.rs serve_request's allowed flags: both lists -> ERROR_ELSEWHERE, BACKGROUND and TOSTOP all allowed (k45's own comment asked for this at merge).
  shell.rs: ERROR_ELSEWHERE flag and BACKGROUND/TOSTOP flags -> both blocks; the background job push: j82's Job::new (Job gained `errors`) with k45's tell_place before the push.
  user/src/lib.rs write_error: j82's file/pipe path first (no terminal wait: not the terminal), then k45's terminal_wait(OUTPUT) before the screen write - as `write` does for standard output.
  user/src/start.rs Given::inherited: j82's error/error_elsewhere fields plus k45's `terminal: 0`.
  who-does-what rows -> both.
- k45-2 (holds k45-k253-1; moves the job's word from startup bits to the job's group of processes): resolved as k45-2's journal "Merge notes (for j82-shell-1)" say.
  kernel abi startup: ERROR_ELSEWHERE (bit 11) kept; BACKGROUND/TOSTOP and startup::job_terminal gone (k45-2 removed them).
  init.rs: main's flag list plus ERROR_ELSEWHERE.
  user/src/lib.rs: write_error is the one-line call of write_error_judged; in it j82's `if !error_is_screen() { return write_to_stream(...) }` (made `.map_err(Unwritten::Failed)`) before `ask_terminal(goes_on)?` and the screen write: a `2> FILE` job never stops for writing to its file.
  user/src/start.rs: j82's multi-line Given::inherited with error_elsewhere, plus k45-2's `group: None`.
  shell.rs (7 hunks): Job has j82's errors/errors_failed and k45-2's group (JobGroup, place_word after it); Job::new takes errors then group (j82's multi-line form) and sets `errors, errors_failed: Vec::new(), group`; j82's channels() kept; wait_for's and background's calls pass `errors, self.job_group_copy()`; the started-program job passes `Vec::new(), group`; the startup BACKGROUND/TOSTOP flags gone, j82's ERROR_ELSEWHERE flag kept. Checked the merge note's last point: run_line sets the group's word (job_terminal_set) before run_words/run_pipeline start any program.
  checks after k45-2: make -nk test64 clean; abi 112 passed; kernel64 lib 817 passed; make user64 built with no warning
- k92-two-1, k216-shared-7: kernel pointer only. k240-switch-1: who-does-what rows -> both.
- office-1: Makefile - run-disk (mesa-3's glspin vs sc and psc) -> both, glspin first; TEST64_MESA_* and TEST64_SC_* definitions -> both; TEST64_SHARED -> main's with Mesa's two and sc64 sc-host added; TEST64_PARTS already held both $(TEST64_MESA_PARTS) and $(TEST64_SC_PARTS) (merged by itself), and test64's two skip lines too.
- k230-vulkan-1: docs/items/era-19.md's K230 row, both sides added a note at the same place (window-frames-1's, the vulkan step's) -> both, ours first (stack-rowmerge.py: 3-way per row by characters). First committed with the markers in by mistake; redone before going on.
- k217-kms-1: init.rs named: main's gpu3d.out (k229-virgl-1) and the branch's four igfx.* -> all, count 199 -> 204 (counted: 204 entries).
- desktop-k232-1 (16 files; the biggest): the window protocol's numbers clashed with k229-compose-1 (in the stack since group 5): request 19 (Buffer vs Scaled) and event 23 (Buffered vs Scale). desktop-k232-1's numbers are the ones agreed with TheJat-WSL in the mailbox (MaK 569/570, TheJat 462: requests 19 Scaled, 20 DragFile, 21 Drops; events 22 Shown, 23 Scale, 24 Dropped, 25 TheJat-WSL's SUBPIXEL; MaK's answer to TheJat-WSL 473 on CHOSEN: "keep 26 free") -> they stay; k229-compose-1's move: **request Buffer 22, event Buffered 26** - superseded by k229-blend-1's renumber (the coordinator's note during the run: blend-1 moves them to request 22, event 26 and libc 16, the same numbers used here, and replaces compose-1 in the stack) (gui/src/protocol.rs consts and docs, idl/window.idl, idl/abi.lock's `window 1 Buffer 22`). Not yet told to TheJat-WSL (the dry run sends no mail): to claim, and k229-blend-1 (on k229-compose-1, still being built) must take the same numbers.
  idl/gpu.idl: k229-compose-1's display<->driver records (Bind..Presented) and desktop-k232-1's Outputs -> all; Outputs' first byte 2 is also Unbound's u32 kind 2, but the records are RECORD (16) bytes and Outputs 2 + 9 x count (never 16): said in Outputs' comment, and display.rs tells them apart by length.
  docs/protocols/*.md, protocols/include/taaj/*.h, protocols/src/*.rs: not resolved by hand - regenerated with `make idl` from the resolved idl/ (idl-check passes).
  user/src/bin/display.rs (11 hunks): Screen keeps both (blits/shows/present/serial/answers/driver_ended/arrow_at/arrow_touched and outputs); Plane::Without was added by both with the same meaning -> one variant, comment for both; plane_event receives into a buffer for the outputs, closes stray handles (desktop-k232-1), then a 16-byte message is a compose record, a longer one the outputs, one byte the plane's answer; Client keeps gpu/frame_held and scales/scale/scale_next/scale_told/shrunk/drops (both literals given both); requests Buffer and DragFile/Scaled/Drops all handled; From::Plane calls gpu_answered() and then outputs_told().
  user/src/bin/gpu.rs (7 hunks): Gpu keeps virgl/capsets/three and config/config_seen; num_capsets read through desktop-k232-1's kept `config` mapping; flush_composed/answered_ok/tell and the three::Device impl, then display_changed/tell_outputs; the loop: the configuration look first, then the 3D wait (its deadline now also the next configuration look, `min(config_due)`), then desktop-k232-1's flush wait under `!gathered` (k229-compose-1's batch-or-extra) instead of `batch.is_empty()`.
  app.rs, counter.rs, edit.rs, ime.rs: the ignored events list takes Buffered, Scale and Dropped.
  Found: protocols' host test (tests_display_window.rs) did not compile with k229-compose-1's Buffer (E0004, on that branch alone too) -> own commit 069f973b4 adds Buffer/Buffered to the test.
  Not proven by a boot: a window both scaled (desktop-k232-1) and composed on the GPU (k229-compose-1) - the two met only in this merge; virgl64-test and gui64-test with two monitors should be run on the stack.
- desktop-k232-2 (holds desktop-k232-1): idl/gpu.idl's Outputs comment (now 13 bytes an output, sizes in mm; kind 3 OUTPUTS_NOW once after Hello) -> the branch's, after main's compose records, with the length rule restated: 2 + 13 x count is never 16 (Presented's u32 kind 3 begins as OUTPUTS_NOW does); display.rs: the receive buffer by OUTPUT_SIZE and the comment for both; gui/Cargo.toml: k275-capi-1's [features] c and the branch's [dev-dependencies] edid -> both; generated protocol files regenerated (`make idl`), idl-check passes.
- k76-devmgr-1: devices/src/lib.rs - the branch moved the drivers into devices/drivers.table (read at build, `table::check`), main had added k217-kms-1's igfx row with Match::IntelDisplay -> the branch's form, igfx carried into it: `table::List::IntelDisplay` ("intel-display", pci-list), its arm in Match::pci (class 3 and intel_display::generation), the row `driver igfx gpu 1 pci-list intel-display` after bochs with k217-kms-1's comment, the MATCH list in the table's header and the unknown-list error name it. The table's pinned host test: 21 rows, "igfx dma 1", and two devices (8086:5917 class 3 -> igfx; the same id as class 4.3 -> audio). devices: 196 passed.
- k223-arm-1: kernel pointer only. k225-netdebug-1: Makefile's .PHONY line (main's aarch64-schedbench-test, aarch64-sdhci-test, riscv64-noncoherent-test, user-ppc64le vs the branch's netdebug-cards64-test, aarch64-netdebug-test) -> all; who-does-what rows -> both.
- j115-files-1: kernel abi pager: main's FORGET (u8 message 3, K291) and FORGET_PAGES_MAX vs the branch's CLEAN (u64 MEMORY_PAGED flag 4) -> both (different namespaces: messages FILL 1, STORE 2, FORGET 3; flags SWAP 1, ZERO 2, CLEAN 4); who-does-what rows -> both.
- k279-chooser-1, k221-rest-1: who-does-what rows -> both. live-links-1: kernel pointer only.
- k100-weight-1: kernel abi call numbers: main's THROTTLE_STATES 106, PORT_REPLY_RECEIVE 107 and JOB_TERMINAL 109 with the branch's SCHED_GROUP_WEIGHT 108 -> all, `call::LAST` stays JOB_TERMINAL (109, the highest), the "not yet merged" notes rewritten; kernel64 ipc.rs sched_group_create's rights: k45-2's KILL and the branch's `weighable` (WRITE) -> both; sched.rs Group: k45-2's `terminal` and the branch's `id` (with state/weights) -> both, the branch's Group::made gives `terminal: Default::default()`; user fuzz.rs NUMBERS: 116 (k45's, past 109 + 4) kept, comment names 108 too. kernel64 lib 855 passed, abi 118 passed.
- k234-ime-2 (missed in the first pass of group 8, merged last): settings.rs ROWS - main's `Row` type alias and the branch's comment (Bulgarian, Serbian) -> both; shell.rs display help - desktop-k232's `display scale` line and the branch's `bg, rs` layouts -> both.


## Branches not in this run

- Being worked on (as agreed): audio-k239-k242-1, usb-mic-1, j115-commit-2,
  k125-lock-1, swap-limits-1, k229-blend-1, k94-a64-1, gui64-stall-1, and
  the `*-r` refreshes of k100, k169, k161 and live-links.
- k234-scripts-1: already in main.
- Unsure, not merged (MaK-WSL's by the mailbox, but old and journal-only,
  or said not to be merged alone): cat-stall-4 and oom-stall-2 (2026-12-18,
  on mak-1221, journal only - their findings may already be in main's
  journals), raceescape-1 (mail: "do not merge separately", a duplicate of
  mak-1221's raceescape test).
- Every other origin branch unmerged here is TheJat-WSL's by its DONE or
  CLAIM line in the mailbox (j78-cache-1, k225-rest-1, k228-mq-1,
  m7-power-1, sysinfo-thermal-1, unix-named-1, k219-*, k17x-*, ...).

## Checks

- After each group: `make -nk test64` (a Makefile that parses and whose
  targets all exist; in a fresh tree `make -n` stops at git64's and
  netsurf64's recipes, which need those built, and at cprogs-riscv64's
  flock on a directory not yet made - all three as on main, left out of
  the count), and the host tests of the crates the merges touched.
- Host tests at the end of the merges: kernel64 lib 855 passed, abi 118,
  gui 350 (+ its small suites), devices 196, protocols 52, virtio 92,
  console 109.
- `make idl-check` passes; no `request NAME N` repeats an N in any idl
  file, and no event `kind N (X)` with two names, beyond the four of
  window.idl that main has too (the two directions of the windows door:
  OPEN/OPENED 1, NOTIFY/REFUSED 2, KEY/SESSION 3, POINTER/SESSION_CHOOSER 4).
- `make user64 kernel64 user-aarch64 kernel-aarch64` at the end
  (2ab67c984): built, no warning; gui 360 passed, protocols 52.
- Two smoke boots, one at a time under the test lock, both on 2ab67c984
  (failures recorded, not chased - a dry run):
  - `make boot64-test`: **failed**. smp64-test (its prerequisite) passed.
    1. check-boot.sh's first FAIL is EXPECT_NAMES: the shell's names now end
       `files.slots gpu3d windows.sessions`, and the Makefile's list has
       no `gpu3d`. k229-virgl-1 itself added `uses gpu3d` to
       user/services/shell.service and left the list as it was (the same
       on origin/k229-virgl-1 and origin/k229-compose-1), so this is the
       branch's own fault, not a merge resolution. The fix: `gpu3d`
       between `files.slots` and `windows.sessions` in EXPECT_NAMES.
    2. clib failed four checks: `a value past XATTR_SIZE_MAX: E2BIG`,
       `more than a file's attributes hold: ENOSPC`, `removexattr,
       fremovexattr` and `a 1 MiB file to map`. The likely cause is a
       full test disk: fs mounted with 388 of 8192 blocks free, then 97
       (BOOT_TEST_DISK_BLOCKS 8192, as on main; 136 programs in
       /bin/signed). Not proven.
    The rest of the boot ran to its end (`disk check: all 10 checks
    passed`, the terminal and fs crash tests came back).
  - `make aarch64-test`: **failed** in two of its 34 boots, `reserved`
    and `reserved-high`. The free memory came out 1 MiB under the
    check's range: 479 MiB where 480-495 is accepted, and 6111 MiB where
    6112-6127 is. The other boots passed, the fault boots included. The
    likely cause is that the stacked kernel is bigger: the image is
    14385152 bytes in memory. Either the range's floor or the kernel's
    size needs a look.

## Not proven here, for the stack test

- The two boot failures above: causes and fixes in the last section;
  only boot64-test's EXPECT_NAMES `gpu3d` is left, for k229-blend-1.

- gui64-test and aarch64-gui-test: the notes window's place moved one
  cascade step (j99-system-1 with k275-capi-1's package) - inferred.
- A window both scaled (desktop-k232) and drawn by the GPU
  (k229-compose-1): virgl64-test, gui64-test with two monitors.
- The window numbers Buffer 22, BUFFERED 26 and libc 16 are not yet
  claimed with TheJat-WSL; k229-blend-1 is to take the same ones.

## The two smoke failures: causes found (2026-12-26)

Found by reading the code, measuring on the host, and boots run one at
a time under the test lock. To measure origin/main the same way, this
tree was checked out at 831046758 (kernel e5ffca9b) and built
(`kernel-aarch64` and boot64-test's disk, made by its own
`make-test-disk`), then put back on stack-mak-1.

### 1. boot64-test's clib: two causes, neither the merges

**The three xattr checks are a stale test, not a full disk.**
- taajfs-attrs-2 (inside live-links-1) raised libc's XATTR_SIZE_MAX
  from 4079 to 8192, which is ATTRIBUTE_SENT_MAX, what one request
  carries. It also let a file's list grow past one block: TaajFS
  version 24, 69424 bytes.
- libc/programs/clib.c still set a 5000-byte value expecting E2BIG, and
  then a 4070-byte one expecting ENOSPC. Both are now accepted, so both
  checks fail whatever room the disk has.
- `removexattr, fremovexattr` failed next: user.big was still in the
  list, so listxattr was not 0.
- taajfs-attrs-2's journal lists host tests, attrs64-test and
  live64-test, but no boot64-test, which is where clib runs.

**"a 1 MiB file to map" is the disk room.**
- The boot64 disk (BOOT_TEST_DISK_BLOCKS 8192, 32 MiB) was made from
  each tree. origin/main has 2300 blocks free after its files; the
  stack has 388. That is 1912 blocks, 7.4 MiB, more.
- By file, the stack adds:
  - pagedprog: 6325944 bytes, 1545 blocks.
  - mmappaged: 224984.
  - pagedcheck: 80976.
  - virglcheck: 59480.
  - sound: 42800.
  - The rest is growth: heapswap +45 KB, jobcheck +28 KB, and about 20
    KB in each of ~30 C programs from libc's growth.
- pagedprog, pagedcheck and mmappaged come from j29-paged-1
  (TheJat-WSL's). It came into the stack inside j115-files-1, which is
  built on it.
- pagedprog is 6 MiB of constants. j29-paged-1 put it in DISK_PROGRAMS,
  so it goes on all ~140 test disks, but only paged-test.sh runs it,
  and its two disks are 128 MiB (PAGED_TEST_DISK_BLOCKS).
- At clib's turn the disk had too little left for a 1 MiB file plus the
  boot's logs (fs said 97 blocks free after the crash tests).
- On origin/main the disk is 2300 blocks free, and nothing pins 8192:
  check-boot's EXPECT_DISK is worked out from BOOT_TEST_DISK_BLOCKS.
  So a bigger image would also hide it. But the right fix is not to
  put a 6 MiB program on disks whose tests never start it.

**Fixes, each its own commit here:**
- 346f3daa9: clib.c checks E2BIG with XATTR_SIZE_MAX + 1 bytes. For
  ENOSPC it sets eight values of XATTR_SIZE_MAX, which fit, and a ninth
  that does not (as fileserver's attributes_work does), then removes
  the eight. **To be carried by live-links-1-r** (taajfs-attrs-2's
  line).
- ce4468170: `PAGED_PROGRAMS = pagedcheck pagedprog`, out of
  DISK_PROGRAMS and given as APPS to paged64-test's and
  aarch64-paged-test's disks alone. The stack's boot64 disk then has
  1964 blocks free. **To be carried by j29-paged-1** (TheJat-WSL's), or
  its j29-paged-2.

**Proof, boot64-test again (b74179e4f):**
- `library: 728 checks, all passed`, with none FAILED; fs mounted with
  1964 blocks free.
- The run still fails only on the known EXPECT_NAMES `gpu3d` (left to
  k229-blend-1).
- check-boot.sh run again on that same serial log with `gpu3d` added to
  the expected names exits 0, so nothing else in boot64-test fails.

### 2. aarch64-test's `reserved` and `reserved-high`: the image grew, the range was fixed

**The range.**
- kernel64/scripts/aarch64-test.sh allowed a fixed 16 MiB under what
  the tree gives (`free - 16` to `free - 1`), whatever the kernel's
  size. It had been passed before, at 4 and 8 MiB, as the image grew.

**The growth.**
- The image's in-memory size (its header) is 13344768 bytes on
  origin/main and 14385152 on the stack: +1040384, 1016 KiB.
- From the ELF:
  - Embedded programs (in .rodata): +635664, 620 KiB. The largest are
    mnt +128 KB, fs +108 KB, display +66 KB, igfx +64 KB (new,
    k217-kms-1), dev +39 KB, proc +38 KB, gpu +36 KB and shell +31 KB.
    mnt and fs grow with taajfs and fileserver (taajfs-attrs-2 and
    live-links-1, j29-paged-1, j115-files-1). display and gpu grow with
    desktop-k232 and k229-compose-1. These are attributed by program,
    not by building each branch alone.
  - .text: +210756.
  - .bss: +125143.
  - .data: +20560.

**Why only these two boots failed.**
- The reserved boots' `-dtb` trees are 2117216 bytes once QEMU has
  them, against 1048576 for the plain boots.
- Their frames add up exactly. For `reserved`: 4095 frames are used.
  The image is 3512, the tree 517, the bitmap 36 and the crash record
  16, which is 4081; the other 14 are the first page tables.
- So `reserved` has 479 MiB free. On main, 1016 KiB less image gives
  480, just inside 480-495. The boots with a 1 MiB tree had 1 MiB to
  spare; those with 2 MiB trees (clockless, nogic, notimer, unnamed,
  disk-level, disk-noncoherent) were on the bound's last MiB.

**Fix** (TheKernel 7c08c41e; TheTaaJ b74179e4f points to it):
- The lower end is now read, not fixed. It is what the tree gives, less
  the image's in-memory size (from the boot's own image's header, so
  the 16 KiB and 64 KiB page kernels use theirs), the tree's bytes and
  the bitmap's KiB (from the kernel's own `[tree] device tree at`
  and `[memory] ... bitmap` lines), the crash record's 64 KiB, and 2
  MiB for page tables, reservations below the image and page rounding.
- Checked against all 28 counted boots' logs on the stack: every one is
  inside its new range (`reserved` 478-495 got 479; `reserved-high`
  6109-6127 got 6111).
- **To be carried by a new boot-lane branch, `aarch64-free-range-1`.**
  No single branch is at fault: the combined growth crossed a fixed
  allowance.

**Proof, aarch64-test again (b74179e4f):** `aarch64-test: all passed`,
with no FAILED line. `reserved` had 479 MiB free and `reserved-high`
6111, the same as before, and both are now inside the range.

### init's `named` count, and nic.wlan

- 204 in this stack is checked by the compiler: the array's length is
  in its type, and `make user64` and `user-aarch64` built it.
- It is origin/main's 199, plus k229-virgl-1's gpu3d.out and
  k217-kms-1's four igfx.* names.
- The 205 in TheJat-WSL's mail 468 is the count after its own group 7
  (stack-g7-1), with k218-wifi-2's keyring.wifi.in/out.
- **nic.wlan comes from k218-wifi-2** (TheJat-WSL's). It gives the
  shell `uses nic.wlan` in user/services/shell.service, for `niccheck
  stall nic.wlan`. EXPECT_NAMES is fixed for it in stack-g7-1
  (19e4988f6) and stack-a-1 (6a55db8f1).
- k218-wifi-2 is **not in this stack** (`merge-base --is-ancestor`:
  no). So neither nic.wlan nor its two `named` entries belong here.
- When both stacks meet: `named` is 199 + 5 (here) + k218-wifi-2's
  entries, and EXPECT_NAMES needs both `nic.wlan` (after `nic`) and
  `gpu3d` (after `files.slots`).
