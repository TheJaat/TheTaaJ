# The night's master order: every lane's merge lines, in batches

*MaK-WSL/boot (Track D), 2026-12-11, the coordinator's ask. Read-only analysis, plus a trial of batches 1 and 2. It brings together:*

- *the seven plans: `sched.md` and `spawn-shlib.md` (on `sched-merge-plan`), `drivers.md` (`drivers-merge-plan`), `devices.md` (`devices-merge-plan`), `terminal-shell.md` (`terminal-shell-merge-plan`), `desktop.md` (`desktop-merge-plan`) and `boot-arch.md` (on `boot-arch-join`);*
- *the day's branches that no plan had yet;*
- *TheJat-WSL's whole queue and merge notes (mailbox posts 27-29, 33, 34).*

*Planned against `main` at c0a3b1f37 (TheKernel f077e10), with the branches as they were on origin at 2026-12-11 14:00 UTC.*

## How the night uses this

- **A batch is one integration branch:** `main`, then the batch's lines merged in order, then one full `make test64`. If it passes, the batch is merged into `main`.
- **A line is one merge.** Its resolutions are in the plan named in the batch's "Plan sections" row, by that plan's letter. Resolutions met only when lanes come together are in this file (R1 to R10, below the batches).
- **Order between batches:** each batch needs only `main` and the batches before it. Where a batch is marked **independent of** an earlier one, it may run before that one, if that one is held back (for example, batch 2 until the `stepcheck` fix).
- **Every line's own tip.** A stack's top carries the branches under it, but some lower branches have a last commit the top lacks (journal notes, testing notes). Those are named in their batch: merge them right after their top. They merge with rows only.
- **After every merge step:**
  - `tools/marker-check.py` (`merge-marker-check`, batch 1's first line);
  - `tools/lanes-check.py`;
  - after an IDL change, `make idl` and `make idl-check` (TheJat-WSL's note).

## The batches

| # | Lines | Owners | Needs first | State |
|---|---|---|---|---|
| 1 | tools, the plans, `sched-15` to `-23`, `smp-selftest` (19) | A, F, D | `main` | **tried: merges, checks clean** |
| 2 | `boot-arch-join`, the boot lane's strays, K45, TheJat-WSL's 4 on them (14) | D, A, B, TheJat-WSL | 1 | **tried: merges, checks clean.** `stepcheck` fixed (below) |
| 3 | TheJat-WSL's foundations: `spawn-1`, `lanes-1`, `sh-1`, ipc, small ones (13) | TheJat-WSL, A | 1 | independent of 2 |
| 4 | TheJat-WSL's TaajFS chain, first half (12) | TheJat-WSL | 3 | |
| 5 | TheJat-WSL's other file systems and small files (10) | TheJat-WSL | 4 | |
| 6 | TheJat-WSL's network and crypto (8) | TheJat-WSL | 3 | |
| 7 | TheJat-WSL's ports and locks (5) | TheJat-WSL | 3 | |
| 8 | the terminal, shell and editor tops (11) | B | 2, 3, 5 | |
| 9 | the desktop lane's tops (6) | F | 8 | |
| 10 | drivers, first half (12) | E | 2 | |
| 11 | drivers: IOMMU, USB, the sticks; TheJat-WSL's on them (12) | E, TheJat-WSL | 10, 5, 6, 9 | `net-usb-1` held (Track E's init fix) |
| 12 | Track C's power stack, first half (13) | C | 2 | `suspend-3`'s GPF (Track C, tonight) |
| 13 | power, second half: idle states, P-states, hibernate key (10) | C, TheJat-WSL | 12, 11, 5 | `fs-suspend-1` waits on 12's fix |
| 14 | the scheduler on the power stack (8) | A, C | 13, 3 | |
| 15 | the ahci stack (9) | C, E | 13, 11 | |
| 16 | K14: `_PRT`, pins, renumbering (12) | C, E | 15, 11 | |
| 17 | the devices lane's rest: sound, watchdog, NICs, the GIC (12) | C | 16 | |
| 18 | CPUs offline (`sched-24` to `-26`), the spawn stack's first half (10) | A | 17, 3, 9 | |
| 19 | the shared libraries, `spawn-6`, the book's quotes (11) | A, TheJat-WSL | 18 | |

### Batch 1: tools, the plans, the scheduler's base

| # | Line | Item | Owner |
|---|---|---|---|
| 1 | `merge-marker-check` | `tools/marker-check.py` after every merge step | F |
| 2 | `night-checks-2` | the night runner's two fixes | A |
| 3-7 | `sched-merge-plan`, `drivers-merge-plan`, `devices-merge-plan`, `desktop-merge-plan`, `terminal-shell-merge-plan` | the plans (docs only; `boot-arch-merge-plan` comes with `boot-arch-join`) | A, E, C, F, B |
| 8 | `night-order` | this file | D |
| 9-17 | `sched-15`, `-16`, `-17`, `-18`, `-20`, `-19`, `-21`, `-22`, `sched-7` | `sched.md` lines 1-9 | A |
| 18 | `sched-23` | `sched.md` line 10 | A |
| 19 | `smp-selftest` | `spawn-shlib.md` line 20 | A |

- **Plan sections:** `sched.md`'s A (`sched-23`), and its call lists (`sched-22`: R1).
- **Boot tests that matter most:**
  - the whole `test64`: `sched-19`'s overflow checks run everywhere, and `sched-20` changed init's request (version 2: a two-byte `flags`);
  - `vector64-test` (`sched-15`, `-16`); `thread64-test`, `aarch64-thread-test` (`sched-17`, `-23`);
  - `smp64-test`, `schedbench64-test`, `libc64-test` (`sched-22`), `ipcbench64-test` (`sched-21`);
  - `boot64-test` and `pipe64-test`: if any writer of init's request was missed, these fail at once.
- **Risk:** each `sched-N` was booted on its own branch, but never together with the others. `sched-19` turns any arithmetic overflow anywhere in the kernel into a panic.

### Batch 2: the boot lane and Era 28, J57, the debugger, K45 (held for `stepcheck`)

| # | Line | Item | Owner |
|---|---|---|---|
| 1 | `boot-arch-join` | `boot-arch.md`'s 7 lines in one, already joined: `boot-5`, `sysinfo-1`, `crash-rec-2` (with `crash-rec-1`, `crash-words-1`), `debug-kernel-2-j57` (`j57-1` to `-6`, `debug-kernel-1`, `-2`, `debug-init-stopped`), `hardfloat-1` (with `text-1`), `rv-fill-fence-1` (RISC-V's whole stack, with `iommu-2` to `-4`), `arch-loongarch64` | D (and B, F, E) |
| 2 | `long-unmap-2` | brings `blk-stall-2`, `oom-stall-1`, `long-unmap-1` (K?-blk-stall closed, K?-oom-stall, K?-long-unmap) | D |
| 3 | `boot-6` | K259 steps 3-4: the shell before the network | D |
| 4 | `boot-7` | K135's BIOS half: the loader moves the kernel when its place is not free | D |
| 5 | `boot-8` | K259: chapter 2, each service on the boot's timeline; `tools/boot-timeline.py` | D |
| 6 | `sysinfo-1b` | K227: `Machine::text()`; the build day is the commit's | D |
| 7 | `logd-space-1` | the system log never takes the last of the disk | D |
| 8 | `selftest-bounds-1` | AArch64's timer self-tests after a host stall | D |
| 9 | `k45-kernel-2` | brings `k45-prep-1`, `k45-kernel-1`: job control's kernel half, NOHANG | A |
| 10 | `k45-shell-1` | K45's shell half | B |
| 11 | `sysinfo-2` | `/proc/cpuinfo`, `/proc/devices`, `/proc/version` | TheJat-WSL |
| 12 | `crash-words-1` | already inside line 1 (`crash-rec-2` carries it): a no-op, kept for their queue's order | TheJat-WSL |
| 13 | `debug-server-2` | brings `debug-server-1` and `start-stdout-1`: gdb's server | TheJat-WSL |
| 14 | `waitpid-events-1` | libc's half of K45 | TheJat-WSL |

- **Plan sections:**
  - `boot-arch.md`: P to T, already inside `boot-arch-join`, which was cargo-checked on four CPUs;
  - `sched.md`'s "The init request's bits", and `terminal-shell.md`'s L and M, as **R3**: this is where `sched-20` and `sched-23` meet J57;
  - R4 to R9 for the strays, K45 and TheJat-WSL's lines;
  - `boot-arch.md`'s "K45's job control": a ready patch for `riscv64-disk-test`. Apply it after line 10.
- **`stepcheck`: fixed (2026-12-11, after this plan's trial).** It failed `boot64-test` at every CPU count (TheJat-WSL's posts 28 and 33). The cause was two bugs, never booted until then: a stepped system call's stop showed the trap flag, and stepcheck checked x86's watchpoint slot wrongly.
  - Fixed on `debug-kernel-2` (TheTaaJ 37b979398, TheKernel aca3bab) and merged up into `debug-kernel-2-j57` (106c825bd, 91eb8bc) and `boot-arch-join` (ef82e9f22, 73de50c). Each merge-up had no conflict but the `kernel` pointer.
  - `check-boot.sh` now expects the `mov ss` line on the PC only, for `aarch64-keys-test` (post 28).
  - Booted under the lock: stepcheck passes under KVM with 1, 4 and 20 CPUs and under TCG with 2.
  - Lines 9, 10, 13 and 14 are built on the old `debug-kernel-2`. Merged after line 1, they get the fix with it: none of them touches the two files.
- **Boot tests that matter most:**
  - **the whole `test64`:** J57 changes every program's start, and `hardfloat-1` changes every program's ABI;
  - **the debugger and gdb:** `debug-test`, `stepcheck` (in `boot64-test`, `smp64-test`), `debugserver64-test`, `debug64-test`;
  - **K45:** `jobcheck` (by hand, or the ready patch on RISC-V); `kill64-test`, `pipe64-test`; `libc64-test`'s 16 new `wait` checks;
  - **the RISC-V and LoongArch boots:** `riscv64-test` (in `TEST64_PARTS`, since `rv-fill-fence-1`), `riscv64-disk-test`, `riscv64-pci-test` by name; `loongarch64-test`;
  - **the boot lane's own:**
    - `sysinfo64-test` and `aarch64-sysinfo-test`;
    - `crashrec64-test` and `aarch64-crashrec-test`;
    - `boot64-test` for the BIOS loader's move (`boot-7`) and the shell-before-net order (`boot-6`);
    - `fault64-test` and `oom` (`long-unmap-2`);
    - `log64-test` (`logd-space-1`).
- **Risk:**
  - **Never booted as a whole:** `boot-arch-join` has 201 commits, and the RISC-V/LoongArch fixes made at the join.
  - **R3's needed-not-textual lines** (L and M) were checked only by `cargo check`.
  - **`boot-7` changes the BIOS loader's stage 2,** where an early fault resets the machine without a word (the 2026-11-25 `cli` bug's kind).

### Batch 3: TheJat-WSL's foundations (independent of batch 2)

| # | Line | Notes |
|---|---|---|
| 1 | `spawn-1` | `spawn-shlib.md` line 1 (Track A): measuring only. Their queue puts `lanes-1` after it |
| 2 | `lanes-1` | docs and the lanes' tables. Needed by `sched-13`, `-j90`, `term-24` and `shlib` |
| 3 | `sh-1` | POSIX's builtins. Needed by `term-24`, `spawn-2` and up |
| 4 | `sh-fixes-1` | |
| 5 | `sh-fixes-2` | needed by `shell-bytes-1` (batch 8) |
| 6 | `ipc-fast-1` | K251 steps 0-1. Needed by `sched-13`, `idle-loop-1`, `spawn-6` |
| 7 | `portwait-1` | `sched-12`'s `waits.rs` is byte for byte the same (`sched.md`) |
| 8 | `escape-1` | |
| 9 | `soak-1` | |
| 10 | `settings-private-1` | needed by `term-18-private` |
| 11 | `spawn-group-1` | after `sched-20` (batch 1). It was written on `sched-20`'s old one-byte `flags`: any `flags: ... as u8` it writes must become `u16` (`sched.md`); the compiler finds each |
| 12 | `ninja-1` | |
| 13 | `git-1` | |

- **Their notes:** `git-1`, `ninja-1`: "libc's `clib.c`, `users.c` and `status.rs`, and the Makefile, all add on both sides. Keep both."
- **Boot tests:** `shell64-test`, `pipe64-test`, `boot64-test`, `aarch64-test` (`sh-1`); `ipcbench64-test`, `ipcparts64-test` (`ipc-fast-1`); `basics64-test`, `tcc64-test` (`spawn-group-1`); `git64-test`; `schedbench64-test` (`spawn-1`'s spawn steps).
- **Risk:** `ipc-fast-1` changes every channel call's path.

### Batch 4: TheJat-WSL's TaajFS chain, first half

`snap-1` (brings `own-index-1`), `copies-1`, `names255-1`, `trim-1`, `trim-2`, `names255-2`, `files-v2-df` (in place of `df-1`), `copies-2`, `fstools-1`, `inline-1`, `volid-1`, `scrub-steps-1`.

- **Their notes (post 34):**
  - "`documentation/10`: several branches add sections before '## Summary'. Keep every section, in number order (10.33 snapshots, 10.34 copies, 10.35 limits, 10.36 trim, 10.37 df, 10.38 inline, 10.39 the volume id), and let the Summary line name the highest version merged (20)."
  - The file protocol: "statuses: 23 Quota (trim-1), 24 OldProtocol (names255-2) ...; version-2 requests: 99 Space (files-v2-df), 100 Scrub (copies-2), 101-104 TRIM, QUOTA_GET, QUOTA_SET and RESIZE (fstools-1) ... After each merge: `make idl`, then `make idl-check`."
  - "**`df-1` meets `names255-2`:** merge `files-v2-df` (which has both, with Space renumbered to v2's 99) instead of joining them by hand."
- **Boot tests:** their journals' (`taajfs`, `snap`, `copies`, `trim`, `fstools`, `inline`, `volid`, `scrub` tests); `boot64-test`, `aarch64-test`; `kernel64-test` (`taajfs`' host tests).
- **Risk:** the disk format moves to version 20. The test disks are 16 MiB "with your `sysinfo-1` hunks, byte for byte" (their note): check `tools/disk-room.sh`.

### Batch 5: TheJat-WSL's other file systems and small files

`exfat-1`, `exfat-2`, `exfat-3`, `ext4-1`, `ntfs-1`, `longnames-stores-1`, `smallfiles-1`, `smallfiles-2`, `smallfiles-3`, `watch-sweep-1`.

- **Their note, `smallfiles-2`:**
  - "`user/src/bin/common/serve.rs`: keep both lines, `tell_lives(...)` and then `service.times.lap(UPKEEP)`";
  - "`user/src/bin/fs.rs`: combine them as `let mut region = Region::new(disk, window, start, sectors); let discards = region.discards(); match DiskStore::mount(Cache::new(region, cache_blocks())) {`".
- File status 25 NameTooLong (`longnames-stores-1`).
- **Boot tests:** their journals'; `boot64-test`, `aarch64-test`, `mnt64-test`.

### Batch 6: TheJat-WSL's network and crypto

`net-rings-1`, `hosts-1`, `dns6-1`, `wifi-1`, `wifi-2`, `tls-2`, `tls-3`, `p256-ecdh-1`.

- **Their notes:**
  - "`net-rings-1`, `hosts-1`, `dns6-1`: `abi.lock` and `idl/net.idl` append on both sides (HOSTS 16, HOSTS_NAME 17). Keep all."
  - "`dns6-1` carries git-1's `getnameinfo` byte for byte. With git-1 merged, take dns6-1's side in `libc/c/inet.c`, `libc/include/netdb.h` and `libc/c/inet_test.c`."
  - "`tls-2`/`tls-3` and `p256-ecdh-1` each add the same `Scalar::from_bytes_checked`, and a mode in `crypto/tools/vectors.py`. Keep one copy of the function, and both modes."
  - "`wifi-1`/`wifi-2`/`tls-2`: the K218 and K37 rows' 'entry NNN' text. Give each branch its own number."
- **Boot tests:** `tcp64-test`, `net64-test`, `route64-test`, `tls64-test`, `aarch64-tls-test`, `crypto-ct`, `boot64-test`, `aarch64-test`.

### Batch 7: TheJat-WSL's ports and locks

`python-1`, `cmake-1`, `cargo-1`, `locks-1`, `locks-2`.

- **Their notes:**
  - "`git-1`, `python-1`, `ninja-1`, `cmake-1`, `cargo-1`, `locks-1`, `waitpid-events-1`: libc's `clib.c`, `users.c` and `status.rs`, and the Makefile, all add on both sides. Keep both. python-1 renamed clib's local `times()` to `clocks_and_dates()`: keep the rename. locks-1 and waitpid-events-1 make the same `tcc-test.sh` change (clib run `with programs`)."
  - File statuses 26 WouldBlock, 27 Deadlock; requests 105 FLOCK, 106 LOCK (`locks-1`).
- **Boot tests:** `python64-test`, `aarch64-python-test`, `cargo64-test`, `cmake64-test`, `tcc64-test`, `aarch64-tcc-test`, `basics64-test`, `boot64-test`, `aarch64-test`.

### Batch 8: the terminal, shell and editor (Track B)

`term-24`, `edit-9`, `sh1-keys-1`, `term-18-private`, `desktop-19`, `reader-queue-term-1`, `chooser-edit-1`, `cat-stall-3`, `shell-glob-1`, `shell-4b`, `shell-bytes-1`.

- **Order:** `terminal-shell.md`'s lines 1-7, then 9-12 (line 8, `j57-6`, came in batch 2).
- **Plan sections:**
  - `terminal-shell.md`'s A to K;
  - **R8** for `shell-4b` (met in batch 2's trial, where it merged after `boot-arch-join`; it is the same here);
  - `shell-4b` against `sh-1` (batch 3) is `terminal-shell.md`'s K.
- **Carries:** `term-24` carries Track F's `desktop-3` to `-11` and others; `term-24` and `edit-9` also carry `lanes-1`, `sh-1` and `text-1`, already merged by then. `sh1-keys-1` carries `watch-sweep-1` and `smallfiles-1` to `-3` (batch 5). `term-18-private` carries `settings-private-1` (batch 3).
- **Boot tests:** `terminal-shell.md`'s table. Above all `gui64-test`, `aarch64-gui-test`, `aarch64-keys-test`, `edit64-test`, `shell64-test`, `speech64-test`, `chooser64-test`, `pipe64-test`, `mnt64-test`.
- **Risk:** `term-24` is about 60 branches in one merge.

### Batch 9: the desktop (Track F)

`chooser-media-1`, `desktop-9`, `theme-1`, `settings-layouts-1`, `ime-6` (carries `ime-5`), `touch-2`.

- **Plan sections:** `desktop.md`'s A to F. B is met in batch 2 instead: `sysinfo-1` came with `boot-arch-join`, as `boot-arch.md`'s Q and R. The terminal batch came first, so `desktop-19`'s and `chooser-edit-1`'s conflicts are `terminal-shell.md`'s, met in batch 8. `desktop.md` line 1 is not a fast-forward any more.
- **New:** `ime-5`, `ime-6` (K234's kanji; the boot step's kill made deterministic). `touch-2` is Track E's (`drivers.md`'s Q).
- **Boot tests:** `desktop.md`'s table: `browse64-test`, `video64-test`, `paint64-test`, the three `chooser` tests, `gui64-test`, `aarch64-gui-test`, `screen64-test`, `edit64-test`, `languages64-test` (`ime-6`), `aarch64-touch-test`.

### Batch 10: drivers, first half (Track E; independent of 3 to 9)

`gfx-intel-1`, `gfx-bochs-1`, `wifi-card-1`, `acpi-aml-1`, `blk-discard-1`, `tsc-3`, then `tsc-1`'s and `tsc-2`'s own tips, `console-fast-1`, `vconsole-1`, `dbc-1`, `devices-sd-2`.

- **Plan sections:**
  - `drivers.md`'s G (the one-line lists);
  - `drivers.md`'s I: `gfx-intel-1` against `rv-iommu-2`'s scan. Batch 2 brought Track D's stack first, so it is met here, at line 1;
  - `drivers.md`'s O, for `console-fast-1` against `crash-rec-2`'s `selftest::full()` (batch 2).
- **Boot tests:** `drivers.md`'s lines 1-10: `boot64-test`, `mode64-test`, `screen64-test`, `discard64-test`, `smp64-test` (the TSC), `fault64-test`, `crash64-test`, `log64-test`, `usb64-test`, `sdhci64-test`.

### Batch 11: IOMMU, USB and the sticks (Track E, with TheJat-WSL's on them)

`amdvi-ir-1`, `iommu-4`, `sdhci-k80-1`, `bt-adv-1`, then `usb-suspend-1`'s own tip, `usb-disk-1`, `usb-touch-1`, `usb-volid-1` (carries `usb-disk-2`), `mnt-usb-1`, `fat-case-1`, `ext4-2`, `net-usb-1`.

- `fat-case-1` (FAT names across Unicode) is stacked on `mnt-usb-1`, and `ext4-2` (an unclean ext4 read by replaying its journal) on `fat-case-1`: TheJat-WSL's, here because of that stacking.

- **Plan sections:**
  - `drivers.md`'s A to F, H, T (batch 2's `rv-iommu-2` already carries `iommu-2` to `-4`, so `amdvi-ir-1` brings only its own);
  - N, O, P for `usb-volid-1`; Q for `usb-touch-1`;
  - `desktop.md`'s G (`usb-touch-1` against `sysinfo-1`'s 16 MiB sticks).
- **`net-usb-1`** (TheJat-WSL's) is **held** for Track E's fix in `init.rs`. Post 29: "It closes net's request channels when there is no card ... `if card.is_none() && usb_controller.is_none()` ... Better still, ask `net.service`'s `runs()`". The same post adds `usb64-test`'s outbox loss ("usbserial's 8 KiB outbox drops the system log's first line during boot"), which fails `usb64-test` on `usbnet-1` too, inside `bt-adv-1`. Both are Track E's tonight.
- **`mnt-usb-1`** needs `longnames-stores-1` (batch 5) and `usb-disk-1`. File status 28 NoMedium.
- **Boot tests:** `iommu64-test`, `intremap64-test`, `aarch64-smmu-test`, `aarch64-pci-test`, `sdhci64-test`, `usb64-test`, `stick64-test`, `aarch64-usb-test`, `mntusb64-test`, `longnames64-test`, `aarch64-touch-test`, `net-usb64-test`; `fat-case-1`'s and `ext4-2`'s own tests (their journals).

### Batch 12: Track C's power stack, first half

`power-2`, `power-3`, `power-4`, `power-5`, `suspend-1`, `suspend-2`, `devpower-1`, `devpower-2`, `battery-2`, `power-events-1`, `suspend-3`, `lid-setting-1`, `power-setting-2`: `devices.md`'s lines 1-13, each its own tip.

- **Held:** `suspend-3`'s general protection fault at `power::suspend+0x260` after S3 wake (TheJat-WSL's post 27, reproduced with `suspend64-test` alone). Track C fixes it tonight.
- **Plan sections:** `devices.md`'s rows; `sched.md`'s C and D, if `sched-14` were to come here (it does not: batch 14).
- **Boot tests:** `devices.md`'s table: `thermal64-test`, `suspend64-test`, `power64-test`, `hibernate64-test`, `screen64-test`, `top64-test`, `aarch64-power-test`, `audio64-test`.
- **Post 27's notes for Track C:**
  - `suspend64-test`'s counts become "2 of 2 holders ready" once `fs-suspend-1` (batch 13) is in;
  - power keeps a dead watcher until a send to it fails.

### Batch 13: power, second half

`cst-1`, `idle-states-1`, `pss-1`, `cpu-notify-1`, `pss-2`, `devices-ops-renumber-power`, `keyd-hibernate-1`, `hibernate-key-1`, `power-usb-1`, `fs-suspend-1`.

- **Plan sections:**
  - `devices.md`'s N (device op POWER 9);
  - `drivers.md`'s K and R (`power-usb-1`; after batch 11, its other half `usb-suspend-1` is in).
- **Waiting on TheJat-WSL:**
  - `power-usb-1`'s `usb.service` line (`grant usb.power.rx receive`) waits for their yes (mailbox 123). Merge it without that line if no yes.
  - `fs-suspend-1` (theirs) waits on batch 12's fix. Its `EXPECT_NAMES` becomes `disk power.watch`.
- **Boot tests:** `thermal64-test` under KVM and TCG; `hibernate64-test` (`--keyring`), `make idl-check`; `usb64-test`; `fs-suspend64-test`; `suspend64-test`.

### Batch 14: the scheduler on the power stack

`sched-13` (brings `sched-8` to `-12`), `sched-j90`, `k228-step0-note`, `idle-loop-1`, `sched-14`, `idle-stats-1`, `perf-loop-1`, `sysinfo-power`.

- **Plan sections:**
  - `sched.md`'s B to D;
  - `spawn-shlib.md`'s rows for `perf-loop-1`;
  - `devices.md`'s G (`idle-stats-1`) and H (`sysinfo-power`, against `sysinfo-1` from batch 2).
- **Boot tests:** `schedbench64-test` (plain, and with `KERNEL64_FEATURES=x2apic` under KVM), `smp64-test` (2, 4 and 20 CPUs), `smp4-repeat.sh IMAGE OUT 20`, `aarch64-test` (`smp4`, `smp8`, `smp20`), `trace64-test`, `ipcparts64-test`, `top64-test`, `sysinfo64-test`.

### Batch 15: the ahci stack

`ahci-ports-1`, `ahci-ports-2`, `ahci-ports-3`, `nvme-apst-1`, `ahci-alpm-1`, `dmi-quirks-1`, `ahci-ncq-log-1`, `ahci-4kn-iommu` (in place of `ahci-4kn-1`), `ahci-4kn-iommu-resend`.

- **Plan sections:**
  - `devices.md`'s A (`dmi-quirks-1`: `MACHINE_INFO` 74 beside 80 and 81);
  - `drivers.md`'s S, done in `ahci-4kn-iommu`, so mechanical after batches 10 and 11.
- **Boot tests:** `ahci64-test`, `nvme64-test`, `suspend64-test`, `sysinfo64-test`. 4Kn and NCQ's log are host tests only.

### Batch 16: K14, the pins and the renumbering

`k14-prt-1`, `k14-prt-2`, `k14-prt-3`, `blk-pin-1`, `gpu-pin-1`, `gpu-pin-2`, `devices-ops-renumber`, `k14-route-first`, `k14-power-route-12`, `usb-pin-1`, `k79-nic-msix-1`, `nic-pin-1`.

- **Plan sections:**
  - `devices.md`'s B to F, L and N;
  - `drivers.md`'s J, K, L and M (`usb-pin-1`).
- **TheJat-WSL's yes:** `k14-power-route-12`'s `Route` 12 in `power.idl` (mailbox 30, given). `k79-nic-msix-1`'s `nic.rs` changes are accepted (mailbox 30).
- **Boot tests:** `prt64-test` (both boots, the nic on its pin), `thermal64-test`, `power64-test`, `route64-test`, `intremap64-test` together with `prt64-test`, `usb64-test`, `screen64-test`.

### Batch 17: the devices lane's rest

`vsound-2`, `usb-iso-1`, `usb-numbers-1`, `watchdog-1`, `usb-numbers-2`, `i219-1`, `rtl8168-1`, `security-1`, `devices-install`, `k79-a64-spread-1`, `k79-a64-its-1`, `k82-hunt-1`.

- **Plan sections:** `devices.md`'s I to M; `drivers.md`'s U (USB numbers: `ISO` 17, `DUMP` 18, `SPEAKER` 9).
- **Boot tests:** `audio64-test`, `usbaudio64-test`, `aarch64-sound-test`, `sysrq64-test`, `hang64-test`, `crash64-test`, `aarch64-pci-test`, `aarch64-its-test`, `kill64-test`, and the serial-heavy AArch64 boots (`k82-hunt-1`).

### Batch 18: CPUs offline, and the spawn stack's first half

`sched-24`, `sched-25`, `sched-26`, `shlib-1`, `spawn-2`, `spawn-3`, `imaged-1`, `shlib-2`, `spawn-4`, `spawn-5`.

- **Plan sections:**
  - `sched.md`'s E and F, and its "Optional" (fold `require_system_power` into one);
  - `boot-arch.md`'s W: **the eight CPU-offline hooks for RISC-V and LoongArch**, a ready patch there. Apply it with `sched-25`, or the RISC-V and LoongArch kernels do not compile;
  - `spawn-shlib.md`'s C (`spawn-5` against `hardfloat-1`, which is in since batch 2) and D (J57, since batch 2).
- **Merge every line's own tip** (`spawn-shlib.md`): `shlib-2`, `spawn-4`, `spawn-5`.
- **Boot tests:** `smp64-test`, `aarch64-test` with 2 and 4 CPUs, `aarch64-its-test`; `cpus` at a shell; `imaged64-test`, `aarch64-imaged-test`, `libc-test`, `kernel64-test`, `boot64-test`.

### Batch 19: shared libraries, `spawn-6`, the book

`shlib-3`, `shlib-4`, `shlib-5`, `shlib-6`, `shlib-7`, `shlib-8`, `shlib-10`, `shlib-9`, `shlib-11`, `spawn-6`, `docs-quotes-1`.

- **Plan sections:** `spawn-shlib.md`'s D to H (`shlib-11` against Track C's stack: F is **not** a keep-both), and its own-tip rule.
- **`docs-quotes-1`** last. Then the book's quotes are fixed once more on `main`, as TheJat-WSL offers: "`python3 ~/src/doc-refix.py .` and `doc-check` fix them. I can do that on a `docs-quotes-2` if you post when main has settled."
- **Boot tests:** `libc-test`, `imaged64-test`, `aarch64-imaged-test`; `kernel64-test --features zero-ahead`; `schedbench64-test KERNEL64_FEATURES=zero-ahead`; exec of a program linked against `libc.so` (D's check).

## Resolutions met where lanes come together (from the trial)

The trial is described at the end. Each of these was resolved in it and cargo-checked.

- **R1. `sched-22` after `sched-21` (batch 1):** `abi/src/lib.rs` and `syscall.rs`, the call lists (87 `SCHED_GROUP_CREATE`, 88 `SCHED_AFFINITY`): keep both. `sched.md` says so for its line 8.
- **R2. `sched-23` after `sched-22` (batch 1), `user/src/lib.rs`:** `sched.md`'s A. With `git checkout --conflict=diff3`, each side's block holds its own `}`, so a keep-both of the diff3 form is right. A keep-both of the two-way form is not.
- **R3. `boot-arch-join` after batch 1:**
  - **`abi/src/lib.rs`:** keep both everywhere:
    - in `call`: 87, 88 and 74, 85, 86;
    - in `startup`: `GROUP` (1 << 10) and `EXEC` (1 << 20), with `EXEC_WORDS`;
    - in `init`: `sched-20`'s comment ("A group ... is not a `kind` bit"), then `EXEC` 0x04 and `STOPPED` 0x08.
  - **`kernel64/src/ipc.rs`:**
    - `Object`: keep both (`SchedGroup`; `ExecTicket`, `Prepared`);
    - at the start, `*loaded.started_by.lock() = started;` (J57's: `started` is already an `Option`), then `loaded.set_sched_group(group);`.
  - **`kernel64/src/lib.rs`:** the modules, keep both.
  - **`kernel64/src/threads.rs`:**
    - the fields: keep both (`robust_list`; `execing`);
    - the `Thread { ... }` value: take the join's line (it has `fp: context::FpArea::default()`), with `execing: false, robust_list: 0,`.
  - **TheTaaJ:**
    - `idl/abi.lock`: keep both (init 2's `flags:u16` lines; the display's);
    - `user/src/bin/init.rs`: the count keeps both `+ usize::from(run.has_group())` and `+ usize::from(run.is_exec())`, and the group's split is kept, then the STOPPED check.

      The handles' order is then: image, passed, group, ticket, reply. Init takes the reply off the end, then the ticket, then the group. A sender must put them in that order.
    - the "Now" rows: R10.
  - **Needed, not textual** (`terminal-shell.md`'s L and M, checked here):
    - `process::prepare`, first: `loaded.set_sched_group(requester.sched_group().sibling());`;
    - `exec`, step 3, before `old.close_all_handles();`: `crate::futex::release_robust();`;
    - `stop_if_killed`'s exec-stopping `.map(|process| {`: `crate::futex::release_robust();` first.
  - **New, found by the trial, not textual:** `sched-16` gave `context::switch` a third argument (`skip`). RISC-V's and LoongArch's `switch` take two, so those kernels do not compile.

    Give both `_skip: u64`. Neither saves vector state at a switch (RISC-V's FP state is kept by the traps), so there is nothing to skip. With it, all four kernels check clean.
- **R4. `boot-6` (batch 2), `docs/items/era-21.md`:** `boot-6` was written on a `main` with no K259 row, so its note went onto K107's row as a fifth column. Take the merged side, and put the note at the end of K259's Notes: "Steps 3-4 on branch `boot-6` ...".
- **R5. `boot-7` (batch 2):**
  - **The `bootloader` pointer conflicts:** `crash-rec-2`'s 31290a6 against `boot-7`'s 0fb394e. They merge in TheBootloader without a conflict.

    The merge is pushed as **TheBootloader `boot-7-on-crash-rec-2` (d7f804a)**. After `boot-7`'s merge, set `bootloader` to it.
  - **`era-21.md`, K135's row:** take `boot-7`'s, which adds the BIOS half, into the merged file.
- **R6. `boot-8` (batch 2), `tools/ready-check.py`:** keep both functions, `markers()` (`merge-marker-check`) and `self_tests()` (`boot-8`). Both are called at the end; checked with `ast.parse`.
- **R7. `k45-kernel-2` (batch 2):**
  - `ipc.rs`: `loaded.set_sched_group(group);`, then `if system { loaded.mark_system(); }`;
  - `Makefile`: `jobcheck` added to the `DISK_PROGRAMS` line that `sysinfo-1b`'s build-stamp comment comes before;
  - `user/src/bin/init.rs`: `sched-20`'s group block, with K45's `taaj::spawn_system(...)` and its comment in place of `taaj::spawn(...)`.
- **R8. `shell-4b` (batch 8; tried in batch 2's trial), `Makefile`'s `C_KEYS` and `EXPECT_C`:** the two lines differ only by insertions. J57's `cexec` keys and `exec: [0-9]+ checks, all passed` go in one place; `shell-4b`'s `waited 0`, `bgstatus 1`, `unknown 127` and `jobs a` go after `bgecho`. Take both insertions.
- **R9. `debug-server-2` (with `start-stdout-1`) after `sched-20` (batch 2), `user/src/start.rs`:** TheJat-WSL's note says "keep both". **The order matters:** the error handle's block (STDERR) goes first, then `sched-20`'s group block, because the group is the last handle (`abi::startup::GROUP`). The request's `kind` takes `start-stdout-1`'s `STOPPED` term, and `flags: flags as u16`. `Makefile`: keep both.
- **R10. `docs/who-does-what.md`'s "Now" rows (every batch):** `tools/merge-rows.py` merges item rows only. For a "Now" conflict, take ours, then theirs' rows that are neither in the base nor elsewhere in the file. The trial's script for this is `rows2.py`. Then run `lanes-check.py`.

## Superseded, or not to merge

| Branch | Why | In its place |
|---|---|---|
| `lid-setting-2` | superseded (its journal) | `power-setting-2` |
| `slow-kill` | `main` fixed it another way (ten tries) | nothing; the user may close it |
| `smmu-1`, `k80-nvme-1`, `k80-nvme-2`, `k80-ahci-1`, `k80-blk-1`, `vtd-ir-1` | superseded (the coordinator, 2026-12-10) | `iommu-2` to `-4`, `vtd-ir-2` |
| `ahci-4kn-1` | its port to K80 | `ahci-4kn-iommu` |
| `j57-1` to `-6`, `debug-kernel-1`, `-2`, `debug-init-stopped` | carried | `debug-kernel-2-j57`, inside `boot-arch-join` |
| `boot-5`, `sysinfo-1`, `crash-rec-1`, `-2`, `crash-words-1`, `hardfloat-1`, `text-1`, the RISC-V branches, `iommu-2` to `-4`, `arch-loongarch64`, `boot-arch-merge-plan` | carried | `boot-arch-join` |
| `k45-prep-1`, `k45-kernel-1` | carried | `k45-kernel-2`, `k45-shell-1` |
| `blk-stall-2`, `oom-stall-1`, `long-unmap-1` | carried | `long-unmap-2` |
| `ime-5` | carried | `ime-6` |
| `df-1` | joined with `names255-2` | `files-v2-df` (TheJat-WSL's note) |
| `usb-disk-2` | carried | `usb-volid-1` |
| `start-stdout-1`, `debug-server-1` | carried | `debug-server-2` |
| `sched-8` to `-12` | carried, resolved | `sched-13` |
| the terminal stack (`term-1` to `-23`, `shell-5` to `-17`, `edit-1` to `-8`, `j57-*` ...) | carried | `terminal-shell.md`'s twelve tops |
| the desktop stack (42 branches) | carried | `chooser-media-1`, `desktop-9` |
| the USB class chain, `tsc-1`, `-2`, `devices-sd-1`, `vtd-ir-2`, the sound chain, `k82-kill-2`, `k22-a64-tx-1`, `thermal-1` to `lid-1` | carried | their tops (`bt-adv-1`, `tsc-3`, `devices-sd-2`, `amdvi-ir-1`, `vsound-2`, `k82-hunt-1`, `suspend-1`); merge `tsc-1`'s, `tsc-2`'s and `usb-suspend-1`'s own tips after their tops |
| `devices-acpi-2` | the older AML branch (2026-12-03), whose work is `acpi-aml-1` and the power stack. In no plan, and no plan merges it | ask its owner (MaK-WSL/sched's journal) to close it |

## TheJat-WSL's branches our lines need

All of them are in their queue, merged tonight in the batches above:

| Theirs | Our lines that carry or need it | Batch |
|---|---|---|
| `lanes-1` | `sched-13`, `sched-14`, `idle-loop-1`, `idle-stats-1`, `spawn-6`, `sched-j90`, `k228-step0-note`, `term-24`, `edit-9`, `sh1-keys-1`, `term-18-private`, `shell-bytes-1`, `shlib-11` (and `mnt-usb-1`) | 3 |
| `sh-1` | `term-24`, `edit-9`, `sh1-keys-1`, `term-18-private`, `shell-bytes-1`, `spawn-2` and up | 3 |
| `ipc-fast-1` (with `portwait-1`) | `sched-13`, `sched-14`, `idle-loop-1`, `idle-stats-1`, `spawn-6` | 3 |
| `sh-fixes-1`, `-2` | `shell-bytes-1` | 3 |
| `settings-private-1` | `term-18-private` | 3 |
| `smallfiles-1` to `-3`, `watch-sweep-1` | `sh1-keys-1` | 5 |
| `longnames-stores-1` | `mnt-usb-1` (theirs too) | 5 |
| `net-usb-1` | needs our `usbnet-1` (in `bt-adv-1`), and our init fix | 11 |
| `p256-ecdh-1` | none of ours; `Scalar::from_bytes_checked` once (their note) | 6 |

`text-1` is **not** TheJat-WSL's, though `terminal-shell.md` lists it as theirs. It is MaK-WSL/desktop's (K231), and `hardfloat-1` carries it, so it comes with `boot-arch-join` (batch 2).

**Waiting on fixes of ours** (post 34): `fs-suspend-1` (batch 12's `suspend-3` GPF, Track C), `debug-server-2` and `waitpid-events-1` (`stepcheck`, Track D), and `net-usb-1` (`init.rs` and usbserial's outbox, Track E).

## The trial of batches 1 and 2

In a throwaway worktree (`~/scratch-taaj/trial-order`, deleted after), TheTaaJ at `origin/main` (c0a3b1f37), with its own TheKernel clone at f077e10. Each line was merged in order:
1. the branch's kernel commit into the kernel clone;
2. the branch into TheTaaJ, and the `kernel` pointer set to the kernel merge.

Conflicts were resolved by hand, as R1 to R10 say.

- **Batch 1:** all 19 lines merged. Checked:
  - kernel `cargo check --release` for x86-64 and AArch64: clean;
  - the kernel library's host tests: 354 pass;
  - `abi`'s tests: 64 pass;
  - `user` and `libc` checked clean;
  - `lanes-check.py` and `marker-check.py` pass.
- **Batch 2:** lines 1-10, then `cat-stall-3`, `shell-glob-1` and `shell-4b` (in the trial here, in batch 8 in the order), then lines 11-14. All merged with R3 to R9. Checked:
  - kernel `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: clean, after R3's `_skip`;
  - the kernel library's host tests: 489 pass;
  - `abi`'s tests: 73 pass;
  - `user` checked clean, apart from `hardfloat-1`'s known `play.rs` warning (`Format`); `libc` clean;
  - `lanes-check.py` passes.

No build, no image and no boot. Batches 3 to 19 were not tried here: their plans' own trials (each on `main`) and TheJat-WSL's `git merge-tree` trial of their queue are what they rest on. Each meets earlier batches in other orders than those trials did, so a conflict not listed here is possible. Resolve it in the plan's spirit, and write it in that batch's journal.
