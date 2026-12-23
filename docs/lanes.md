# Lanes: Eras 12 to 29 worked on in parallel

Fourteen **lanes**, each worked by one session on one machine, so that the eras of `docs/who-does-what.md` move forward at the same time. A lane is a set of items that change the same files; two lanes rarely change the same file, so their branches rarely conflict.

A new session reads `docs/start-here.md` first; it says how to work. This file says **what** each lane does, in which order, which files are its own, and what it waits for from other lanes.

**Status lives in the work list (`docs/items/*.md`, indexed in `docs/who-does-what.md`), not here.** An item's Notes there say when it is done ("**Done (entry 132)**"). This file holds each lane's order, and a lane's table is changed only by that lane's session (rule 6). `python3 tools/lanes-check.py` says which open items are in no lane, or in two.

## The week (from 2026-11-27)

There are about 270 open items, and many are L-sized (a week or more alone), so not all of them can be finished in a week. What a week can do:

- every lane started, its benchmark (where it has one) merged first, so every speed item after it says what it moved;
- each lane's **first wave** (the rows marked **1** below) merged: the ground the rest of its era builds on;
- the items other lanes wait for done first (see "Across lanes").

The second and later waves follow on the same lanes in the weeks after, in the same order.

## The machines and their lanes

| Machine | Lanes (one session each) | Why there |
|---|---|---|
| **TheJat-WSL** (KVM, 24 CPUs, 15 GiB; `make test64` 389 s, entry 109) | `ipc`, `memory`, `ci`, `network`, `services` | The kernel's hot paths and the network need fast, real-time boots; the most CPUs for five sessions; Era 25's CI suits it |
| **MaK-WSL** (KVM, laptop, the real PC, owns TheBootloader) | `sched`, `boot`, `devices`, `desktop` | `sched` continues step A (K20); `boot` is TheBootloader's (rule 7); `devices` and `desktop` need the real PC now and then |
| **TheJat-VM** (no KVM, 16 CPUs, 15 GB, the reference host versions) - **unavailable from 2026-11-28: its lanes are run from TheJat-WSL** (the user's choice), as `TheJat-WSL/files` and so on, until it is back | `files`, `taajfs`, `libc`, `crypto`, `arch` | Mostly user space and host-tested crates, where emulated boots cost least; `arch`'s new CPUs are emulated on every machine |

**Starting a session.** Open a new session on the machine, in its first TheTaaJ checkout, and type one line:

```
You are TheJat-WSL/ipc. Read docs/start-here.md.
```

with the machine and lane changed. The session makes its own tree (`sh tools/new-session.sh ipc`), reads its lane below and starts on the lane's first open item. It asks the user only before merging.

A machine may run fewer sessions than it has lanes: then it starts them in the order listed, and a session that finishes its lane's first wave may start the next lane of its machine (in its own worktree).

**Not in a lane this week:**
- Era 8 (the AI engine), waiting for U5;
- Era 9 (rustc: J14, J21, J22, J25, J110), resumed at the user's word on 2026-12-04 (J15, J16, J23, J24 done, entries 330-337); J14 for x86_64 first and AArch64's LLVM 23 after it (J110), the user's choice on 2026-12-05;
- Era 10 and 11 (sound and voice), apart from the two sound items in `devices`' last wave;
- Era 30 (the assistant);
- E6-E8 and J97, which come later or wait for the user.
- J51 (test programs out of the kernel image): not needed if K130 comes - the user's decision (U7).
- K186 (files after the disk driver is restarted), found by `ci` in entry 117: for the `services` lane to take into its table.
- K196 and K197 (a device tree's interrupt numbers, a short USB configuration), found by `ci`'s fuzzing (K189, entry 162): taken by the `devices` lane, fixed on `devices-manager` (entry 260).
- K276, a Linux compatibility layer: in no lane, the user's decision (U10: not for now, 2026-12-09). The user's other items of 2026-12-09 for TheJat-WSL's lanes are in their tables (`lanes-1`).
- J90 (a shared libc): out of `libc`'s table, to `sched`'s with K216 (U9, 2026-12-09); `sched`'s session adds its row (rule 6).

## Across lanes

What one lane waits for from another. When an item's dependency isn't merged yet, the session takes the next ready item of its own lane; it never does the other lane's item in its branch (rule 11 allows only small fixes).

| Waiting | For | From lane |
|---|---|---|
| `sched` K98 | K97 scheduling contexts (K61 done, K65 entry 308) | `sched` |
| `ipc` K73 services with several threads; `taajfs` J78's reads during a commit | K61; then ~~K10 (disk queue, `devices`)~~ and J71 (`taajfs`) | `ipc`, `devices` - K10 done (entry 287), `taajfs`; J78's disk half done (`taajfs-10`) |
| ~~`taajfs` J79 a shared page cache~~ | ~~K88 a generic pager~~, J58 sealed objects | done (`taajfs-10`) |
| `sched` J90 a shared libc, with K216 (U9: MaK-WSL's, 2026-12-09) | J29, K87 (shared code pages) | `memory` |
| `files` J63-J67, `services` ~~K105~~ (done in `services-3`), `crypto` J99 | J62 a namespace per process | `files` |
| ~~`taajfs` J76/J77 (owners, links)~~ | ~~the file protocol's new operations (J61)~~ | `files` - done (`taajfs-8`: the operations added there) |
| `ipc` K152 the file protocol on the IDL | J61 one file protocol | `files` |
| ~~`desktop` K123 virtio-gpu~~ | ~~K81 virtio 1.x~~ | `devices` - done (entry 180) |
| ~~`arch` K161/K162 (page size, page-table shape)~~ | ~~`memory`'s K90/K91 merged (both change `paging.rs`)~~ | `memory` - done (`arch-2`) |
| `crypto` K106 signed programs, ~~`boot` K107~~ (done, entry 349) (~~`network` K37 TLS~~: done, `net-8`) | K176/K177 the crypto libraries; K106 also K105 | `crypto`, `services` |
| ~~`network` K156 NTP~~ | ~~K30 DHCP, K33 UDP (its own)~~ | - done (`net-1`, `net-2`); K156 itself done (`net-4`) |
| `crypto` J102 system updates | K132 kernels A and B | `boot` |
| `files` K108 users | J62 (its own), ~~J76 owners~~ | `taajfs` - J76 done (`taajfs-8`) |
| ~~`ci` K141 `top`~~ | ~~K21 CPU time per process~~ | `sched` - done (entry 114); K141 done (entry 167) |
| `desktop` K45 job control, `libc` J84/J85 | ~~K?-line-discipline (K44's rest: entry 176 did the terminal's own channel)~~ | `desktop` - done (entry 203): abi::display::MODE and READ for J85's `tcsetattr` |
| **Every lane that adds kernel tests** | ~~J51 test programs out of the kernel image, or K130 a kernel of any size~~ - K130 (entry 146) ended the 3 MiB wall: the BIOS loader takes a kernel up to 1 GiB | `boot` - done; J51 is `ci`'s to order |

## Lanes

Each lane's table is its order. **Wave 1** is this week's aim. An item marked "with" another goes in the same branch when that is smaller than two.

### `ipc` - TheJat-WSL/ipc · Era 13's IPC, then Era 24 (the IDL)

Its files: `kernel/kernel64/src/channel.rs`, `ipc.rs`, `cap.rs`, the channel and handle parts of `kernel/abi`, `user/src/services.rs`, and a new `tools/idl` for Era 24. Repos: TheKernel, TheTaaJ.

| Item | Wave | Note |
|---|---|---|
| K251 | 3 | IPC as fast as seL4: a request and its reply's fast path (a direct switch to the waiting server, no queue), measured on one CPU and across. Capabilities still checked on every call (the user's condition): a table of the goals kept in each step's entry **The direct switch: built in k251-switch-1 (MaK-WSL, 2026-12-23, `1234-k251-switch-1.md`): `threads::wake_and_wait` holds the woken thread in no queue and hands it this CPU and the rest of the slice when `pick_next` would choose it, else wakes and waits as before; `channel_call` and `channel_reply_receive` defer their wake-up to it; measured under KVM about 225 ns (19%) off a call's switch to its server, about 4% of a round trip; every rule kept (rights, charges, loans given back only after the wake-up, budgets, the sync hold's release, affinity, kills and signals).** |

### `memory` - TheJat-WSL/memory · Era 16, and the memory parts of Eras 9 and 18

Its files: `kernel/kernel64/src/memory/`, `mm.rs`, `memory_object.rs`, `paging.rs`, `protections.rs`, `regions.rs`, the memory part of `kernel/abi`. Repos: TheKernel, TheTaaJ (tests).

| Item | Wave | Note |
|---|---|---|
| K208 | 3 | Every program's own memory swappable (after K89, E5) |

### `ci` - TheJat-WSL/ci · Era 25, the test suite, then Era 22 (observability)

Its files: the test rules of the `Makefile`, `kernel/kernel64/scripts/*-test.sh`, `tools/`, CI scripts; for Era 22 `logring.rs`, `lastwords.rs` and a new log service. Repos: TheTaaJ, TheKernel.

| Item | Wave | Note |
|---|---|---|
| J95 | 2 | No flaky tests (every part 50 times) |
| K50 | 2 | `bigmem64-test` once did not finish under KVM |
| K52 | 2 | `aarch64-tcp-test`'s late segment |
| K261 | 3 | cargo on TheTaaJ: crates from a local mirror first, no network needed. Built on `cargo-1` (vendored crates, offline; tests run); next: rustc against the new C library, file locks, proc-macros (K216) |
| K262 | 3 | A real debugger: lldb on TheTaaJ's own debugging calls (entry 170) |
| K263 | 3 | CMake and Ninja. Ninja built on `ninja-1`; CMake's bootstrap cmake on `cmake-1`; the whole CMake (ctest, cpack, archives, curl without TLS) on `cmake-2`, C++ on `cmake-3`; `k263-1`: archives, ctest's timeout and ctest ten times in `cmake64-test` (both CPUs passed; no hang in 20 runs) |
| K264 | 3 | Python: CPython ported, for builds and `tools/` |

### `network` - TheJat-WSL/network · Era 12's network items

Its files: the `net` crate, `user/src/bin/net.rs`, `user/src/net.rs`, `nic.rs`, `nic_service.rs`, `e1000/`, `libc/src/sockets.rs`. Repos: TheTaaJ, TheKernel (tests). Taken over from MaK-WSL's step D, so that MaK-WSL's sessions are free for the real PC, the bootloader and the scheduler.

| Item | Wave | Note |
|---|---|---|
| K203 | 3 | The network service with a pool of threads (K73's other half): the stack's connections served apart (the user, 2026-12-02); a branch of its own after `net-6b`, whose journal says what it needs |
| K228 | 3 | The network faster than Linux's: K210 first (done, `net-rings-1`), then measured beside a Linux guest on the same QEMU card. Never at the microkernel's cost (the user's condition): a table of the goals kept in each step's entry |

### `services` - TheJat-WSL/services · Era 23, and the service parts of Era 18

Its files: `user/src/bin/init.rs`, `registry.rs`, the `registry` crate, `servers/init`, `servers/regsrv`, service description files. `user/src/services.rs` is shared with `ipc`: keep changes there small. Repos: TheTaaJ.

| Item | Wave | Note |
|---|---|---|
| K285 | 3 | kbd's restart says a release for every key held (MaK-WSL 511: in TheJat-WSL's lane; a driver, kept here as a service's restart contract) |
| K286 | 3 | The registry past 32 namespaces (a kernel port, or threads): K208's swap for every service and program waits on it **First step built in k286-1 (MaK-WSL, 2026-12-23): the registry waits on a port, NAMESPACES_MAX 256; its boots to run. Next: k286-2, a namespace with swap for every service, with K292.** |
| K287 | 3 | init's watch asks memd before it stops a slow service, and waits longer while memory is short (MaK-WSL 513) **Built in k287-1 (MaK-WSL, 2026-12-23): the kernel's pressure handle asked; a silent service's patience given again while memory is short, up to 60 s; its boots to run.** |
| K288 | 3 | Swap on a full disk: swapd gives pages back to their memory; MEMORY_SUPPLY waits out an eviction |
| K289 | 3 | A heap's swap counted against its program, not swapd (LiveMemory) **Built in k289-1 (MaK-WSL, 2026-12-23): `Swap` is a session of one piece the program makes; swapd refuses LiveMemory and lost its own pager channel and life objects; its boots to run.** |
| K290 | 3 | A cap on swap per program, not per session (after K286) |
| K291 | 3 | MEMORY_DISCARD of a page Asked or Evicting; swapd's copy of a discarded page freed **First half built in k291-1 (MaK-WSL, 2026-12-23): a discard waits out Asked and Evicting pages; its boots to run. Left: swapd's copy of a discarded page freed (a kernel-to-pager message).** |
| K292 | 3 | `swap no` for the services K286 gives swap (tmp, usb, dev, auditd, tpmd, mnt, sshd, logind) **Built in k292-1 (MaK-WSL, 2026-12-23): `swap no` for mnt, sshd, logind (given swap, with keys; no service's heap finds its names yet, so latent), tpmd, usb, usbstorage, auditd, settingsd, and the keyring, ssh, mkvol, tfscrypt programs; dev and tmp may swap (nothing on swap's path uses them); a test pins the list.** |
| K293 | 3 | swapd: ask again after a missed ANSWER_WAIT; end a session whose watch fails **Built in k293-1 (MaK-WSL, 2026-12-23): both, its boots to run.** |
| K294 | 3 | MEMORY_SUPPLY's LOST: a page that cannot be had ends its toucher at once **Built in k294-1 (MaK-WSL, 2026-12-23): MEMORY_SUPPLY of page 0, Page::Lost, the toucher ended; swapd answers it for a lasting read error, a missing page and a failed seal (which gave zeros before); its boots to run.** |

### `sched` - MaK-WSL/sched · step A, Era 13's threads, then Era 17

Its files: `kernel/kernel64/src/sched.rs`, `smp.rs`, `futex.rs`, `alarms.rs`, `clock.rs`, the thread parts of `kernel/abi` and of `libc/src/threads.rs`. Repos: TheKernel, TheTaaJ.

| Item | Wave | Note |
|---|---|---|
| K?-blk-stall | 2 | **Closed by `blk-stall-2` (2026-12-10): not seen since entry 314.** Every stop of `blk` no test asked for in the kept night logs of 2026-12-03 to 2026-12-08 (7 logs, all AArch64) came after CPU 0 had no tick for seconds - the machine, not `blk`, stood still - and none during `bigmem`. Two were the host (many machines silent at once); five were K?-oom-stall. `tools/stall-scan.py` finds them |
| K?-oom-stall | 2 | New (`blk-stall-2`, 2026-12-10): while libc-test's four memory tests use up memory, CPU 0 takes no tick for seconds - 536 of AArch64 conformance's 537 gaps of 1 s or more in 38 night boots, 5 of them long enough for init to stop `blk`; x86_64 too, shorter. The machine alone, not the host. Candidates: a lock with interrupts off on the out-of-memory path, or TCG's broadcast TLB flushes. Whose (memory lane or sched) to be agreed. **Cause found and fixed on `oom-stall-1` (2026-12-10):** libc-test's `t_vmfill` maps up to 64 GiB `PROT_NONE` again and again, and `protect_memory`/`unmap_range` walked every 4 KiB page of it (16M walks, 70 ms natively) under `IrqLock`s, one the global frame lock - also a security bug (any program could freeze the machine). Walks now skip absent tables (`next_present`). Proof: the night experiment in its journal |
| K?-long-unmap | 2 | New (`oom-stall-1`, 2026-12-10): `munmap`/`mprotect` of a large range that was all touched walks every mapped page in one hold of `mappings` and the tables lock, both `IrqLock`s - 393,216 pages for 1.5 GiB, interrupts off. Needs the range held back while it is walked, or `mappings` made a lock that sleeps; see `oom-stall-1`'s journal. **`munmap` done on `long-unmap-1` (2026-12-10):** the region marked leaving, not removed, and walked 512 pages per hold with the locks let go between; **`mprotect`/`MADV_DONTNEED` on `long-unmap-2`:** the part walked marked in the reservation's record, a fault there runs again, a second change or the unmap waits. **Measured under emulation on `long-unmap-3`** (journal NNN-long-unmap-3): before, each walk of 1.5 GiB kept interrupts off for its whole length (170-290 ms gaps, x86 TCG); after, gaps of 20-30 ms, TCG's own. It also found AArch64's walks taking 10 s (a broadcast TLB invalidation per page), now 0.1-0.2 s: a chunk's pages forgotten together, past 32 by the process's ASID; with 32 or fewer, one `dsb` for them all (long-unmap-4). Left: `bigmem shoot-many` run on KVM or a real ARM machine (TCG cannot tell a missing flush) |
| K?-cpu2-idle | 2 | **Closed by `cpu2-idle-close` (2026-12-17): 40 four-CPU boots on tick-keep-1's kernel, 20 plain and 20 EL2/GICv3, every one with threads on all 4 CPUs, none slow.** AArch64's 4-CPU boot: CPU 2 ran none of the self-test's spinning threads in 2 s (`{0, 1, 3}`), twice (entry 283, entry 315); not reproduced in 60 boots. Look at an idle CPU claimed (`reschedule`) whose interrupt is lost: later offers pass it over, and its ticks are stopped. Seen again on TheJat-WSL (2026-12-09, `pages-16k-el2v3`, `{0, 1, 2}` of 4, ~20 tests queued on the host; passed again): on `sched-10` the self-test waits up to 20 s, not 2, and says when it took more than 2 - a CPU that is only slow then passes and is seen, one whose wake-up is lost still fails. **2026-12-10, branch `sched-13`:** the way in found - an interrupt between the idle loop's last look and its halt could run a `schedule` that collected its own CPU's poke, so the CPU halted claimed (host test `an_idle_cpu_never_halts_claimed`); the look now made with interrupts masked up to the halt, and a `dsb` before AArch64's SGI. Closed if the night's `smp4-repeat.sh` (20 boots before, 20 after) shows no CPU without a spinner after |
| K?-cat-stall | 2 | The PC's `boot64-test`: after `cat long`, the shell never came back and the serial line said nothing more - twice in about twenty boots (entry 317, `devices-irq-dma`), before and after its bug 3's fix. `qemu-boot.sh` now leaves every CPU's registers (`$LOG.cpus`) for the next one; whether it is older than COM1's transmit interrupt is not known **2026-12-10, branch `cat-stall-1`:** read, no race shown - not the serial line alone (the screen had no prompt either), not `sched-13`'s (CPU 0's tick rescues within 10 ms); left: the shell's wake-up on cat's exit, a lock held, or the shell blocked on output. A stall now leaves `$LOG.stall` (all registers, PIC, LAPICs) and asks for `debug-1`'s dump (SysRq, then NMI); 20 boots tonight with `debug-1` |
| K72 | 2 | Idle CPUs that sleep: branch `sched-wake-idle` (on `sched-cpus`) |
| K282 | 2 | Interrupt time apart from threads' CPU time: step 1 `irq-time-1` (2026-12-17, unmerged); step 2 `irq-time-2` (2026-12-17, unmerged): `ps`/`top` show it, by SYSTEM_INFO's ask word (agreed, mail 250); left: per interrupt source |
| K284 | 2 | The CPU's features for programs (AT_HWCAP, AT_HWCAP2; TheJat-WSL's mail 280): `hwcap-1` (2026-12-18, unmerged) |
| J59 | 2 | Named semaphores (the rest after `sched-posix`, `sched-5`, `sched-23`): wait for fs's `/shm` (TheJat-WSL, agreed) |
| K211 | 2 | Futexes in shared memory: **the futexes and libc's pshared done (`sched-7`); robust mutexes between programs (`sched-23`)**; named semaphores left (J59's rest) |
| K212 | 2 | **Start a program faster than Linux** (the user, 2026-12-09: one item, owned here). Measured that day on MaK-WSL by `schedbench`'s spawn (start and wait for a program that exits at once): TheTaaJ 3.5-5.2 ms, Linux 6.6 0.36-0.49 ms, the same program on the same PC. Steps, each its own branch and night test: (1) time each step of one spawn; (2) fewer round trips (one request to the file service for the program's pages, init's handle kept, the child's setup in the start request); (3) a prepared image per program file, cloned for each start; (4) memory on first touch, pages zeroed while CPUs idle, an ended process freed after `waitpid`. **The user's condition: never at the cost of the microkernel's goals** (who-does-what.md, Goals). So: no file, path or page cache in the kernel - the prepared image is held by a service as a sealed memory object, and the kernel only clones a memory object's pages copy-on-write; init still decides every start, and the ELF file is still checked (once, when sealed); every start still gets its own random addresses (ASLR); a sandboxed program gets no more than it was handed; no global lock on the spawn path; idle zeroing never delays the input and display path. Each step's journal entry has a table of the goals: kept, and how. Steps 2-4 change files of TheJat-WSL's `ipc`, `services` and `memory` lanes (libc's spawn, init, memory objects): told to TheJat-WSL before each branch. **spawn-7 (measured, 2026-12-17):** steps 1-6 merged, a start still 1.8-4.7 ms in `read_into` - TaajFS's cache does not keep file data, so a program is read from the disk at every start; kept in an experiment, 0.19-0.28 ms. The fix is in `taajfs/src/cache.rs` (TheJat-WSL's): built on `cache-data-2` (on grow-crypt-1) with their yes (mail 244) - read_into 0.16-0.31 ms from the second start, against 1-5 ms for the test disk's fragmented chello and 0.3-0.5 ms (with 3-8 ms outliers) for one laid out in a piece. Next: init's answer is two wakes across CPUs (57-79 us on 1 CPU, 144-416 us on 2) - a sync send or a call with its own reply end, `ipc`'s (mail 324) **`call-reply-1` (2026-12-17, unmerged):** `CHANNEL_CALL_REPLY` (97), a request on a shared channel and its answer at another end in one call, used by libc's start request; init's shape on 2 CPUs 54 to 36 us, 15 us when the server waits before closing (K199's hold lasts one system call: `sched-30` next). **`onecpu-1` (2026-12-17, journal only):** on one CPU a start's time is mostly its 4 log lines on the serial console (0.85 ms each under this KVM): the registry's 2 refusals for mounts a program is not given are a third of a silent start (TheJat-WSL asked, mail 332); a printed terminal line 1.5-2 ms (desktop, next) **`display-present-1` (2026-12-17, unmerged, on `onecpu-1`):** most of a printed line was the display's copy to the screen - `gfx`'s `copy_scaled_at` went pixel by pixel with a division each, even at scale 1; now rows at scale 1 and a counter above: a whole-screen composition 2.2-3.6 to 0.44-0.61 ms, the display's part of a printed line 1.8 to 0.55 ms (one CPU, KVM). **`term-scroll-1` (2026-12-17, unmerged, on `irq-time-1`):** on a scroll the terminal moves its drawn rows up and draws only the new ones, when that is cheaper: 300 differing lines, term 49-56 to 20-21 ms and the command 0.10 to 0.06-0.07 s; identical lines unchanged. **`display-frame-1` (2026-12-17, unmerged, on `fb-wc-1`):** a window's damage drawn at most once a tick (the first after a quiet tick at once): 300 differing lines, the display 29-37 to 8-9 ms and the command 0.07-0.09 to 0.05-0.06 s; key to screen unchanged **`sched-30` (2026-12-17, unmerged, on call-reply-1):** an answered caller held 10 us, not one system call: init's shape on 2 CPUs 32.6 to 13.2 us, a pool 14-38% more requests/s. **`spawn-8` (2026-12-18, measured, no code):** on full-1218 a start's 548 us is read_into 310 us (309 KiB from TaajFS's cache at ~1 GB/s - the read path, TheJat-WSL's, mail 364) and init's answer 118 us on 1 CPU (init's own work 20 us), 160-480 us on 2-4 CPUs (a cross-CPU wake) **`spawn-10`** (2026-12-18, unmerged): a start no longer asks the registry for init (libc and `taaj::start` keep it, `taaj::start::kept`) - init's answer on 4 CPUs halved (374 → 176 µs); `taaj::start`'s two lost handles per start fixed **A system-wide image cache: built in k212-shared-images-1 (MaK-WSL, 2026-12-23, unmerged), with no kernel or file-service change - every spawner (libc, `taaj::start`, the shell) asks the file service for the image it keeps for MAP (J79, one copy per unchanged file, forgotten at any change, checked as a read) and composes it (MEMORY_COMPOSE) so the program still gets the spawner's priority and memory limit, falling back to its own read and cache: a second spawner's first start of a 370 KiB program 1582/1655/1642 → 1158/935/1118 us on 1/2/4 CPUs (its read step 427-577 → 59-127 us), a repeat start as fast as images-1's; a linked program no longer gets imaged's priority and limit (`1233-k212-shared-images-1.md`).** |
| K213 | 3 | **A soak test** (the user, 2026-12-09: for later). TheTaaJ under a steady load for 24-72 hours - programs started and ended, files written and read, the network, the desktop - counting stalls, restarts, leaks (memory, handles, frames) and the clock's drift. Run by the night runner on nights with a short queue. Why: the longest runs so far are test boots of minutes; reliability over days is unmeasured |
| K214 | 3 | **Faults injected at random times** (the user, 2026-12-09: for later). Any service or driver killed at a random moment, power cut at any point of a write, memory starved: many runs, counting the ones the system did not recover from. Why: `kill64-test`, the power-loss tests and `fuzz64-test` check chosen moments; random ones find the cases nobody thought of. Kills of TheJat-WSL's services (`services`, `network`) told to TheJat-WSL first |
| K215 | 3 | **The same failures on Linux** (the user, 2026-12-09: for later). The failures both can survive, done to both on this PC: a user-space service killed, a virtual disk pulled in the middle of a write, power cut during a write, memory starved. What each lost and how long it took to recover, side by side - the first fair reliability comparison with another OS (Windows and macOS would follow the same way where they can be run) |
| K216 | 3 | **Shared libraries, the whole plan** (the user, 2026-12-09: for later; about 3-4 weeks, a first working version 1-2). Owner MaK-WSL (U9, the user, 2026-12-09), with J90, the shared libc What is there: read-only pages shared with their file (J29), data copied when written (entry 272, K201), the page cache shared with programs (entry 322), programs placed anywhere with RELATIVE relocations (K25). `elf.rs` refuses PT_INTERP and DT_NEEDED. Steps: (1) the design - the dynamic linker a program, not in the kernel; libraries only from sealed, signed packages (`/system`); (2) `ld.so`: DT_NEEDED, symbol lookup, every relocation, init and fini order, RELRO; (3) `libc.so` (libc is a Rust staticlib today) and its start files; (4) thread-local storage across libraries, and `dl_iterate_phdr` for C++ exceptions and Rust's unwinding; (5) `dlopen`, `dlsym`, `dlclose`; (6) x86_64 and AArch64, tests, clang and lld on TheTaaJ making dynamic programs; (7) later, libc++ and Rust's std shared. **Rules:** static stays the default - the self-hosting build must not change; every start keeps its own random addresses; designed with K212's step 3, so a dynamic program's prepared image holds its libraries already linked and starts as fast as a static one |
| J90 | 3 | **A shared libc**, with K216 (after `memory`'s J29, K87): owner MaK-WSL (U9, the user, 2026-12-09); out of `libc`'s table on `lanes-1` |
| K248 | 3 | **A sandbox-escape fuzzer** (the user, 2026-12-09: for later): programs with no handles, or only a few, trying every way out - files, the network, other programs' memory and channels, the kernel's objects, handles guessed or forged, rights widened by duplicating - over many seeds; any reach beyond what was handed is a failure. Grows K104's system-call fuzzer (entry 123, `ci`'s): told to TheJat-WSL first. Security measured, not claimed, as K213-K215 for reliability |
| K249 | 3 | **Linux's past bugs, checked against TheTaaJ** (the user, 2026-12-09: for later): the kinds of Linux's serious CVEs of recent years (use-after-free in a driver, a privilege gained through a file system, memory read past a buffer, and so on) - for each kind, whether it is possible here, and why not (Rust, capabilities, the driver a program, the IOMMU); written up as evidence for the design's claims, with the kinds that are still possible made items |
| K250 | 3 | **An outside security review** (the user, 2026-12-09: for later): people who did not build TheTaaJ look at the kernel, the capability model, the drivers' isolation and the crypto, before anyone relies on it; after K108 (users) and K106 (signed programs) exist, so the review sees the whole model |
| K252 | 2 | **A woken thread on a busy machine as fast as Linux** (the user, 2026-12-09: for later): **first of the scheduler's.** `schedbench`'s loaded wake, median, 28-42 us here against Linux's 2-7 us on the same PC (2026-12-09), with K99's EEVDF already in (entry 315) - so the cause is elsewhere: measure each step (the waking CPU's decision, the interrupt to the busy one, its switch) with the tracer; then under TCG and on the real PC, to tell the nested KVM's share from ours. **sched-27:** a Linux guest on the same QEMU wakes onto a busy CPU in 9 us; the x2APIC by default halved TheTaaJ's (38-43 → 21-22 us). **sched-28:** `trace -w` times each step (wakeparts64-test); the interrupt's end was a 3.6 us VM exit, gone with KVM's paravirtual EOI (busy wake 16-17 us). Next: the interrupt's flight (POKE → POKED, 9 us); KVM's paravirtual IPI measured on sched-28 (`pv-ipi-1`, 2026-12-17): no faster than the command register under this nested KVM, not built; the Linux guest's wake taken apart the same way (`linux-wakeparts-1`): busy wake 8-10 µs against 15-18, the gap mostly after the interrupt (choose 1.1-1.5 µs and return 1.7 µs against Linux's 0.5 and 0.65) and a 1.5-2 µs longer flight; the return path (`return-path-1`): a woken waiter went round its wait loop once more for nothing - fixed, 1.25 → 0.6 µs (Linux 0.65); next, the choosing (1.1-1.5 µs). **Since:** x2APIC by default (`sched-27`), paravirtual EOI (`sched-28`), the return path (`return-path-1`), the tick kept (`tick-keep-1`), the choice looked at once (`sched-31`); the serial line's stalls gone with K280 (`vconsole-2`); a thread left behind a CPU that left idle for another offered on to an idle one (`sched-33`, 2026-12-18, unmerged). Left (`spawn-9`, measured): init's wake on another CPU (~150 µs on 4 CPUs, nested KVM) |
| K254 | 3 | **A faster thread switch** (the user, 2026-12-09: for later): 333-515 ns against Linux's 84-106 (2026-12-09). Save the floating-point and vector state only for threads that used it since (lazily, or by XSAVEOPT's own tracking), and less bookkeeping on the switch's path (entry 124 measured 45 ns of it) |
| K255 | 3 | **Fast and slow cores** (the user, 2026-12-09: for later): Intel's P- and E-cores (this PC's i7-13620H has both; Thread Director's hints), ARM's big.LITTLE (the device tree's capacities): demanding threads on fast cores, background ones on slow; with K157 and K246 |
| K256 | 3 | **Hyper-threads, NUMA, CPUs offline** (the user, 2026-12-09: for later): not two busy threads on one core's two threads while a core is idle; memory and threads near each other on machines with several sockets (ACPI's SRAT and SLIT); CPUs taken offline and back while running |
| K257 | 3 | **Energy-aware placement** (the user, 2026-12-09: for later): with little work, keep it on few cores so the rest sleep deeply (with K157's C-states), measured by K247. Built: `sched-29` - on under the saver profile, an idle hyper-thread of an awake core before a whole idle core (and a fix: without hyper-threads packing used no idle CPU). Left: packing without hyper-threads, for threads that wake often for little work (K247's counts), measured on a real PC |
| K258 | 3 | **Scale** (the user, 2026-12-09: for later): tested to 20 CPUs today; 64, 128 and more under QEMU - the run queues, the wake-up paths and the shootdowns measured at each size, as `schedbench` does at 1, 2 and 4. **scale-1 (2026-12-17):** 64, 128 and 255 CPUs boot and pass smp64's check under KVM; schedbench at 16/64/128: nothing breaks; yield +1.2 ns per CPU (`choose`'s scan), thread create 29 → 54 us (the host's overcommit: no shootdowns to other CPUs) |
| K100 | 3 | **Done for processes (entry 315)**; groups of processes: the scheduler's part on `sched-17`, the capability and spawn on `sched-18`; init's and the shell's groups on `sched-20` |
| K157 | 3 | CPU idle states and frequency (Era 27): after K13's AML (`_CST`) **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Partly: `_CST`, `_PSS`/`_PPC`/`_PSD`, `_TSS`, the idle loop and counters, the speed cap merged (674-678, 692, 694, 695, 1003-1005, 1066, 1067). Left: a P-state policy, per-CPU tables, `_CSD`, clock modulation, per-domain caps, AArch64 CPPC, a C-state column in `top`.** |

### `boot` - MaK-WSL/boot · Era 21, the bootloader (MaK-WSL's alone, rule 7)

Its files: all of TheBootloader; `kernel/kernel64/src/bootinfo.rs`, `elf.rs`, the linker scripts. Repos: TheBootloader, TheKernel, TheTaaJ.

| Item | Wave | Note |
|---|---|---|
| K135 | 2 | A relocatable kernel: done for the UEFI loader on `boot-3` (entry 316) - 2 MiB steps, `place=random`; the BIOS loader moves it 2 MiB steps up when its place is not free, on `boot-7` |
| K25 | 2 | ASLR: stack and memory (entry 255); programs' code and data on `boot-3` (entry 316), Rust programs as static PIEs relocated by the kernel, `aslr=off`. Left: the C and C++ programs built position-independent |
| K133 | 2 | **Closed by `k133-bios-1` (2026-12-17): the BIOS loader's menu, the last part** (UEFI and AArch64: entries 256, 258, 294). Left (rows-true-mak-2): what else recovery should leave out - a design question |
| ~~K107~~ | 3 | ~~Secure Boot and measured boot~~ - **done** (entry 349, `boot-4`: the loader checks the kernel's signature, and measures it into the TPM's PCR 9); this row was left behind, struck 2026-12-09 |
| K259 | 2 | **Boot in about a second** (the user, 2026-12-09: one item, for later). Last measured in entry 144 (K23, late November): the kernel at 0.50 s and the shell at 3.2-3.3 s under KVM (3.8-3.9 s emulated); never since, never to the desktop, never by UEFI, never on a real PC. Steps: (1) measure again - to the shell and to the desktop, BIOS and UEFI, each service's start on the timeline (a boot chart, as `systemd-analyze`); (2) the kernel's ~24 self-tests on every boot only in test builds, or a quick few; (3) services started in parallel, each once what it needs is up (init's order: the `services` lane's, told to TheJat-WSL); (4) nothing waits on the network - DHCP's 1.5 s in the background; (5) programs started faster (K212's prepared images); (6) the real PC's own time with K1-K4 (K23's other half). The goal: the desktop in about a second under KVM, faster than any full desktop system **2026-12-10, branch `boot-8` (on `boot-5`):** each service on the timeline - init prints when it launched each (`[init] start times`); `boot-timeline.py --chart`/`--svg`/`--save`/`--log`/`--self-test`; the measurements for the night |

### `devices` - MaK-WSL/devices · Era 15, the real PC, ACPI, then sound

Its files: `kernel/kernel64/src/pci.rs`, `devices.rs`, `interrupts.rs`, `mmio_devices.rs`, `acpi.rs`, `devicetree.rs`, `power.rs`, and the drivers: `ahci/`, `nvme/`, `virtio/`, `usb/`, `e1000/` (shared with `network`: the card's protocol is `network`'s, the hardware is `devices`'), `acpi/`. Repos: TheKernel, TheTaaJ.

The real-PC items need the user at the PC (U4): done whenever the user is there, ahead of the rest.

| Item | Wave | Note |
|---|---|---|
| K76 | 1 | The device manager: several disks (entry 290), two USB controllers (822) done; left: more controllers (init's loop, TheJat-WSL), a manager program |
| K283 | 2 | The screen's memory write-combining on the PC: step 1 `fb-wc-1`, step 2 `fb-wc-2` (a card's named video memory BAR, after a mode change) (2026-12-17, unmerged; the real PC's measure on part B's list); left: each modesetting driver's card (K217) |
| K1 | real PC | R7: boot from a USB stick |
| K7 | real PC | x2APIC: branch `sched-cpus` (in QEMU) |
| K3 | real PC | A day on the real PC |
| K4 | real PC | What K1-K3 find |
| K2 | 2 | USB hubs (with K78): branch `devices-manager`; plugging in later on `devices-usb-hub`; USB 3 hubs on `devices-usb-2` (entry 318, the simulator). Left: real hardware, a hub behind a hub in a boot test |
| K5 | 2 | Intel I219 |
| K6 | 2 | Realtek |
| K79 | 2 | MSI-X queues: built and merged (entries 317, 719, 742); left: a real AArch64 move tested **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Done (317, 719, 741, 742); one AArch64 move test left.** |
| K22 | 2 | A transmit-interrupt serial writer: the tick's part on branch `devices-interrupts`; the PC's COM1 written by its own interrupt on `devices-irq-dma` (entry 317). Left: AArch64 (the line is the `serial` driver's) |
| K280 | user | virtio-console for the kernel's output: designed in its item, waits for the user's decision (2026-12-10) |
| K281 | 2 | A disk request without mapping the client's window (TheJat-WSL's mail 226): `MEMORY_READ`/`MEMORY_WRITE` and `block_service` on `memrw-1`. Left: the doorbell, other services that map lent objects per request |
| K13 | 2 | The AML interpreter |
| K14 | 2 | `_PRT` |
| K16 | 2 | A clean shutdown's driver half (`services`' K149, done in `services-1`, has the rest): the disk drivers' SIGTERM on `k16-1` (2026-12-18, unmerged) |
| K159 | 3 | Power button, lid and battery as events (is K15, K17) **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Done (669, 671, 672, 995, 996): the panel shows charge and source; lid, button and thermal are powerwatch's.** |
| K17 | 3 | Battery and lid **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Nearly done: battery, AC, EC, lid, `battery`, the critical action, the firmware's Notifys and the panel are merged (660, 661, 663, 668, 867, 995, 996, 1065). Left: `_BTP`, EC events by GPE, the lid with only an external screen.** |
| K12 | 3 | The installer: BIOS boot of the installed disk, a real PC (choosing among disks done, entry 290) |
| K27 | 3 | An IOMMU: VT-d (several units), AMD-Vi, the SMMU merged (entries 317, 435-437, 623, 624); left: real hardware |
| K80 | 3 | DMA into a program's memory: DMA_MAP and the disk drivers merged (entries 317, 435, 437, 625); left: usb storage and the network drivers |
| K83 | 3 | Device power states **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Partly: APST, ALPM, quirks, USB selective suspend, by profile, ACPI power resources, `_S3D`/`_S3W` merged (631, 632, 666, 667, 682, 701-703, 981, 1062-1064, 1094, 1095). Left: init's half (as K246), USB classes, e1000, `_S0W`, `_PSC`/`_DSW`, D1/D2.** **Init's half built in k246-init-1 (MaK-WSL, 2026-12-23): `grant power.profile`, the profile's disk words to the system disk's driver (now and at a restart), the command line's words still last; further disks not yet; its boots to run.** |
| K158 | 3 | Suspend and resume (K18 done): follow-ups pushed; left: bochs after S3 (init), the wait a setting, real-PC wakes **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Mostly done: s3-steps-1, wake-why-1, s3-msrs-1, s3-perf-1 merged (1028-1031), the wait a setting (1049). Left: the bochs mode after S3, real PCs' wakes.** |
| K217 | 3 | **Graphics cards** (the user, 2026-12-09: for later): Intel's built-in graphics first (documented openly), then AMD; NVIDIA last. Today a real PC gets only the firmware's framebuffer, no acceleration and no mode change. Each a driver program with its device handle, like every other **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Partly (611, 612, 931-933, 1073, 1074): Intel display read-only, bochs mode-set, EDID, WC framebuffer. Left: Intel/AMD/NVIDIA drivers, virtio-gpu modes, EDID on change, flips.** |
| K218 | 3 | **Wi-Fi** (the user, 2026-12-09: for later): Intel's cards first (iwlwifi's firmware), WPA2/WPA3 with `crypto`'s libraries; the frames handed to the `network` lane's service as from any card (told to TheJat-WSL) **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Partly: the `wifi` crate (WPA2, WPA3 SAE, CCMP) host-tested (506, 507); the driver half a design (613). No driver yet.** |
| K219 | 3 | **Bluetooth** (the user, 2026-12-09: for later): USB Bluetooth controllers (HCI over USB, after K78), keyboards, mice and headsets **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Partly (626, 627, 636-639): HCI over USB, usbbt, btd, L2CAP, `bt`, SDP, scanning. Left: pairing (LE SC), bonds, HOGP, classic HID, A2DP, vendor firmware.** |
| K220 | 3 | **A laptop's own devices** (the user, 2026-12-09: for later): I2C-HID touchpads and touchscreens, the function keys and backlight (ACPI events, after K13), USB webcams (UVC), SD card readers (SDHCI and USB) **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Partly: SDHCI and eMMC, ACPI backlight, I2C-HID and UVC parsers host-tested (620, 621, 625, 628, 1016, 1032, 1033). Left: `i2cbus`/`touchpad` with GPIO, `camera`, IGD OpRegion, a brightness control.** |
| K221 | 3 | **The IOMMU everywhere** (the user, 2026-12-09: for later): K27's rest - several Intel units, AMD-Vi, ARM's SMMU - and K80's: every DMA-capable driver through DMA_MAP. Written with K27 and K80, its own item so the gap is counted |
| K223 | 3 | Built for the PC and merged (entry 735, `hang64-test`). Left: ACPI's WDAT, and ARM's watchdog |
| K225 | 3 | **Debugging over the network**: the kernel's messages and the gdb stub (entry 184) over the network card, with no serial port, polled so it works with interrupts off (as Windows' KDNET, Linux's netconsole and kgdboe); after K5/K6 for a real PC's card. The `network` lane's service is not used: the kernel's own minimal path, told to TheJat-WSL. Debugging on the real PC (the user, 2026-12-09: for later; with K1-K4, when it is needed). Era 22's files (`lastwords.rs`, the log) are `ci`'s: told to TheJat-WSL first |
| K226 | 3 | **USB 3's debug port**: the xHCI Debug Capability, a USB 3 or USB-C cable between two PCs as a serial line - the kernel's messages and the gdb stub on laptops with no serial port (as Linux's `xhci-dbc`). Debugging on the real PC (the user, 2026-12-09: for later; with K1-K4, when it is needed). Era 22's files (`lastwords.rs`, the log) are `ci`'s: told to TheJat-WSL first |
| K237 | 3 | **Volume and mute** (the user, 2026-12-09: for later): **first of the sound items.** Overall and per program, in the audio service (`mixer`); the keys for them (with K220's function keys) and a sound page in `settings` **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Done (722, 948-950, 1048, 1081-1083) but a volume per user (K108).** |
| K238 | 3 | **More file formats** (the user, 2026-12-09: for later): **second.** FLAC, Ogg Vorbis and Opus (open), then MP3 and AAC; decoders of our own or ported, fuzzed like the picture decoders (entry 231); `play` takes them **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Done (722, 878-880, 1087, 1088, 1096, 1100): five formats and m4a. Left: HE-AAC (SBR/PS).** |
| K239 | 3 | **Less delay** (the user, 2026-12-09: for later): from up to ~100 ms (the mixer's lead, `LEAD_TICKS`) to ~10 ms - the audio service at a real-time priority, woken by the card's interrupt rather than the tick, a smaller lead; measured key to sound, as the desktop's key to screen **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Mostly done (723): 12-20 ms. Left: the ~10 ms target, a key-to-sound measurement.** |
| K240 | 3 | **More devices** (the user, 2026-12-09: for later): USB audio (class 1 and 2: headsets, microphones, interfaces, after K78), HDMI and DisplayPort audio (HD Audio's digital pins, with K217's cards), Bluetooth audio (after K219); choosing the device, and switching when one is plugged in **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Partly (724, 733): a UAC1 speaker over isochronous xHCI. Left: UAC2, feedback, a USB microphone, choosing and switching devices, HDMI and Bluetooth audio.** |
| K241 | 3 | **Sound on real PCs** (the user, 2026-12-09: for later): HD Audio codecs as wired by each maker (pin setup, amplifiers, per-model fixes, as Linux's quirks); then Intel's audio DSP that most laptops since about 2019 use (Sound Open Firmware), a driver of its own. With K1-K4 **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Not started beyond a quirk table (725): needs real codecs and SOF.** |
| K242 | 3 | **Better sound** (the user, 2026-12-09: for later): 24- and 32-bit samples, surround (5.1, 7.1), the mixer at 48 kHz and the device's own rate; the microphone's echo and noise cancelling; MIDI **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Partly (725, 727, 728, 1089, 1090, 1099): 48 kHz mixing, sinc resampling, 24/32-bit, dither, MIDI, noise shaping. Left: echo and noise cancelling, surround, SoundFonts.** |
| K243 | 3 | **Temperature** (the user, 2026-12-09: for later): ACPI's thermal zones (after K13) and the CPU's own sensors (x86's thermal MSRs; the device tree's thermal zones on ARM): fans controlled, the CPU slowed when hot (with K157), a clean shutdown before the critical point, and the temperatures in K227's `sysinfo`. **First of these:** the others save battery, this one keeps a machine safe **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Partly: x86 MSR temperatures (654), zones, fans, throttling, the cap, critical switch-off merged (659, 1065-1068, 1091, 1093). Left: AArch64 device-tree zones, clock modulation, `_FPS`/`_FIF`, temperatures in `sysinfo`.** |
| K244 | 3 | **The screen off when idle** (the user, 2026-12-09: for later): after some minutes without a key or the pointer, the display blanks and the screen is told to sleep (DPMS, or the GPU's own, K217), and wakes on the first key; with the lock (K125) if asked; the time in `settings` **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Done (654, 869): blank after idle, scanout off, the first key wakes, the time a setting. Left (option): lock when it blanks.** |
| K245 | 3 | **Hibernate** (the user, 2026-12-09: for later): memory written to disk (through swap, entry 307 - encrypted, entry 313), power off, and the next boot resumes it (the loaders, K132's kernels); after K18's suspend, sharing its device-state saving (K83) **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Partly: image, seal, resume, drivers restarted, resume at that user's log-in merged (656-658, 680, 681, 868, 888, 954). Left: more than one CPU (refused today - every real PC), an administrator's session, the resume on the log-in screen.** |
| K246 | 3 | **Power profiles** (the user, 2026-12-09: for later): battery saver, balanced, performance - each a choice of CPU speed (K157), deep sleep, screen and device timeouts; switched by hand or when on battery (K17) **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Partly: profiles, auto on battery, critical action, disks and USB idle by profile merged (655, 660, 867, 1006, 1062-1064). Left: init's `grant power.profile`, the profile kept across boots, `device_idle_seconds`.** **Init's half built in k246-init-1 (MaK-WSL, 2026-12-23): `grant power.profile`, the profile's disk words to the system disk's driver (now and at a restart), the command line's words still last; further disks not yet; its boots to run.** |
| K247 | 3 | **Measuring power** (the user, 2026-12-09: for later): the CPU's energy counters (Intel's RAPL, AMD's), the battery's rate (K17), and each program's share by its CPU time and wake-ups, in `top` and `sysinfo` (as powertop) - each power item then says what it saved **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Mostly done (655, 694, 696, 942): RAPL, wake-ups per process, `top` WAKE/S and POWER%, `energy`, sysinfo. Left: what each item saved, `top`'s C-state column.** |

### `desktop` - MaK-WSL/desktop · Era 19, the terminal and job control

Its files: `gui/`, `gfx/`, `input/`, `console/`, `user/src/window.rs`, `user/src/bin/display.rs`, `term.rs` (entry 175), `edit.rs`, `shell.rs`'s terminal side. Repos: TheTaaJ, TheKernel (tests).

| Item | Wave | Note |
|---|---|---|
| K?-boot-console | 2 | The boot console as a program of its own: K?-window-manager's rest (entry 210 made the window manager one) - what it covers is to be agreed with the user first |
| K45 | 2 | Job control (after K44; with `libc`'s J84) |
| K125 | 3 | A trusted path: a window limit per program, after a channel per program (`services`), and the lock's passphrase the user's after K108 (its first part, entry 229) **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Partly (229, 972): Ctrl+Alt+Del, the lock, cover limits. Left: channels per client (design 972), the lock's passphrase the user's.** |
| K127 | 3 | Accessibility: the screen reader (Era 11's voice) (its first part, entry 229; keys to move and resize, entry 239; programs' content in high contrast, entry 240) **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Mostly done (229, 239, 240, 352, 589, 590, 730, 732, 1077, 1079): the reader's queue and AArch64 sound are done. Left: those settings kept and in the settings window, voice settings, indicators.** |
| K229 | 3 | **The screen drawn by the GPU** (the user, 2026-12-09: for later): the display composes windows on the GPU - virtio-gpu's 3D (virgl) in QEMU first, then the real cards of K217; the CPU draws only what changed. **First of this list:** the looks, video and high-DPI below need it. Today a full composition is ~0.5 ms on the CPU (entry 147) **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Partly: steps 1 and 2 merged (405, 1105-1107, 1109). Left: step 0 (a host with virgl), steps 3-6.** |
| K230 | 3 | **OpenGL and Vulkan for programs** (the user, 2026-12-09: for later): Mesa ported (its software renderer first, then virgl and the real cards), each program drawing into its own GPU memory, the display composing it **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Partly (410, 420): our own GL ES 2 rasteriser. Left: Mesa (the user's call), Vulkan, GPU memory per program.** |
| K231 | 3 | **The looks** (the user, 2026-12-09: for later): themes and a dark mode, transparency, shadows, animations (opening, minimising), smoother text (hinting, subpixel), a wallpaper; after K229 **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Done (406, 419, 537, 578, 582-584, 607, 1013) but subpixel text and its setting.** |
| K232 | 3 | **High-DPI, several monitors, touch** (the user, 2026-12-09: for later): a scale per screen (sharp on 4K), the desktop across two or more monitors, touch screens and gestures (with K220's touchpads) **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Partly (408, 412, 413, 588, 609, 641, 1146): two monitors on virtio-gpu, integer scale, touch. Left: per-monitor scale, drawing at scale, placement, hotplug, touch per monitor, pinch.** |
| K233 | 3 | **Working with windows** (the user, 2026-12-09: for later): drag and drop between programs (through the display, on the user's own drag, as the clipboard), virtual desktops, snapping to halves and corners, a search launcher (programs, files, settings) **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Done (406, 576, 577, 580, 581, 1075, 1076). Left: files dropped as files, drops on fileman.** |
| K234 | 3 | **Typing every language** (the user, 2026-12-09: for later): input methods (IME) for Chinese, Japanese, Korean and the Indian scripts - shown already (entry 243), not yet typed - and more keyboard layouts than US and Dvorak **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Mostly done (409, 417, 586, 587, 591, 605, 606, 608, 881, 882, 1078, 1080): pinyin, Devanagari, Korean, kana and kanji IMEs, F8, 11+ layouts. Left: other Indic scripts, Japanese phrases, xkb level 4, Greek/Cyrillic.** |
| K235 | 3 | **A web browser** (the user, 2026-12-09: for later): **second, after K229.** A port of an open-source one: a small one first (NetSurf-like: HTML, CSS, no JavaScript), then a modern engine (after K216's shared libraries and K230) **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Partly (411, 416, 418, 875, 898, 900, 963, 964): `browse`, NetSurf headless. Left: NetSurf in a window, over TheTaaJ's TLS, images and fonts; a modern engine.** |
| K236 | 3 | **More applications** (the user, 2026-12-09: for later): a video player (codecs; hardware decoding after K217), email, an office suite (a port), and a window for installing programs (with J101's repository) **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Partly (412, 415, 592, 877): MJPEG video, email, clock and calendar. Left: H.264/VP9, an office suite, an installer window.** |
| K267 | 3 | **Completion of more than names** (the user, 2026-12-09: for later): options and arguments per program (each program's `help` or a description file saying what it takes), variables, users and services **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Done (528, 541, 546, 861, 1012).** |
| K268 | 3 | **Colors, highlighting, suggestions** (the user, 2026-12-09: for later): the prompt and `ls` in color, a command highlighted as it is typed (known or not, strings, errors), a suggestion from the history shown greyed after the cursor (as fish and zsh) **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Done (522, 542, 545, 547, 551, 1017). Left: command errors as fish shows them.** |
| K269 | 3 | **VT100 and xterm's control codes** (the user, 2026-12-09: for later): **first of the terminal's.** Cursor movement, erasing parts of the line and screen, scrolling regions, the alternate screen, saving the cursor, 16 and 256 colors and 24-bit color, bold, italic, underline, inverse; `TERM` and a terminfo entry so ported programs know what it speaks; parsed in the `console` crate and tested on the host against xterm's behaviour (vttest's cases). Unlocks vim, less, htop, nano, tmux, compilers' colored errors, and K268's colors **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Done (521, 531, 533, 1014, 1035, 1084). Left: blinking cursor, DECRQSS, DECSLRM, `TERM` for programs.** |
| K270 | 3 | **Scrollback** (the user, 2026-12-09: for later): **second.** Thousands of lines kept, Shift+PageUp and the wheel to read them, within the terminal's memory budget; kept through a crash with the rest of the text (init's copy, entry 175) **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Done (521 term-1, 523 term-2, 930): 1000 lines, Shift+PgUp/PgDn and the wheel, kept through a crash.** |
| K271 | 3 | **Tabs and split panes** (the user, 2026-12-09: for later): several shells in one terminal window, switched by keys and by the mouse **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Done (524, 525, 534, 540, 550, 1041, 1104). Left: other panes' shells kept through a crash.** |
| K272 | 3 | **Fonts and zoom** (the user, 2026-12-09: for later): a monospace TrueType font for ASCII too (the 5x8 bitmap today), a size chosen and Ctrl+plus/minus, bold and italic faces for K269 **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Done (523, 548, 549, 1015): DejaVu Sans Mono, Ctrl+=/-/0, zoom kept, bold and italic. Left: bold/italic beyond ASCII; the bitmap still the default.** |
| K274 | 3 | **Search and links** (the user, 2026-12-09: for later): finding text in the output and scrollback; addresses and paths shown as links that open **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Done (523, 535, 539, 1034, 1035, 1085). Left: Unicode case folding, a live count.** |
| K275 | 3 | **For app makers: a stable toolkit and a guide** (the user, 2026-12-09: for later): the toolkit's interface (`gui::toolkit`, entries 231, 239) given a version and kept stable as the protocols are (the IDL's versions and ABI check, entries 303-304); a guide - a first app step by step, its manifest, packing and signing it (`pkgtool`), testing it on the host; example apps; later, GTK or Qt ported onto the display (after K216, K230) so existing apps can come **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Partly (414, 415): the toolkit versioned with an ABI lock, `docs/app-guide.md`. Left: a C interface, menu entries from the manifest, Theme stable, GTK/Qt.** |
| K279 | 3 | A file chooser for every application (split from paint-1): the chooser service and `paint` in `chooser-1`, `view` in `chooser-view-1`, `player` and `video` in `chooser-media-1`, `edit` in Track B's `chooser-edit-1`; then the user's home as the starting folder (K108) **The state (audit of 2026-12-23, entry numbers are merged journals; older "unmerged" notes above are stale): Mostly done (594, 595, 603, 604, 862, 1110, 1112). Left: an administrator's own chooser, a send-only registration door, a restart after a crash.** |

### `files` - TheJat-VM/files · Era 14's VFS, then users

Its files: `libc/src/descriptors.rs`, `user/src/files.rs`, the `fileserver` crate, `user/src/bin/fs.rs`'s protocol side, the file-protocol part of `kernel/abi`, `servers/fat32`, new services for `/tmp`, `/dev`, `/proc`. Repos: TheTaaJ, TheKernel (`abi`, tests).

| Item | Wave | Note |
|---|---|---|
| K108 | 3 | Users and login (after J62 and `taajfs`' J76) |
| K109 | 3 | Whole-disk encryption: built (entries 842, 843). Left: the three points in its row |

### `taajfs` - TheJat-VM/taajfs · TaajFS version 7 (Era 14's other half)

Its files: the `taajfs` crate, `tools/tfstool-rs`, the store side of `user/src/bin/fs.rs`. The file protocol is `files`': a new operation (links, owners) is added there, or in this lane's branch after asking that session through who-does-what.md. Repos: TheTaaJ, TheKernel (tests).

| Item | Wave | Note |
|---|---|---|
| K184 | 3 | Per-file encryption: built (entries 802-804, 890, 891, 918); four of its six left points in `k184-rest-1`, five with `k184-rest-2`, all six with `k184-rest-3` (an administrator's own key; unmerged) |
| J114 | 3 | Snapshots and clones: a commit's root kept, named and read-only - nearly free with copy-on-write. First of this lane's 2026-12-09 items |
| J115 | 3 | Small files as fast as Linux: measured against ext4 on the same QEMU disk first, then fewer blocks and flushes per change. Step 0 on `smallfiles-1`: measured; the block checksum made faster |

Version 8 (`taajfs-8`) was one format change for J74, J75, J76, symbolic links and E1, as the fewer-bigger-steps rule asks. Hard links (J109, `taajfs-9`) are version 9. J78's other half - reads served while a commit is written - needs a service with several threads (`ipc`'s K73): in the waiting table above.

### `libc` - TheJat-VM/libc · Era 20, and the libc items of Era 9's list

Its files: `libc/src/` except `descriptors.rs` (`files`') and `sockets.rs` (`network`'s), `libc/c`, `libc/include`, `libc/programs`, `servers/sh`, `libc/src/sh*.rs`, the C ports in `ports/` other than LLVM. Repos: TheTaaJ, TheKernel (tests).

| Item | Wave | Note |
|---|---|---|
| J57 | 3 | exec without the go-between: built (entries 397-401, 403). Left: the console's keyboard handed on |

### `crypto` - TheJat-VM/crypto · Era 29, then Era 26 (packages)

Its files: new crates (`crypto/`, `pkg/`) and their tools (`tools/pkgtool`). J98 and J100 done (`crypto-1`). It is the lane least in anyone's way: start it on any machine with a free slot. Repos: TheTaaJ.

| Item | Wave | Note |
|---|---|---|
| K106 | 2 | Signed programs: built (entries 851, 889, 892, 909); programs a user builds in `k106-dev-1` (unmerged). Left: a release key (K107, K250) |
| J99 | 2 | The package service, as packagefs - **first** (the user, 2026-12-08), on TheJat-WSL: `pkgfs-1`. The shell's view of `/system` (programs in `/system/bin`, their manifests) is a small `shell.rs` change for MaK-WSL |
| J102 | 3 | System updates (after `boot`'s K132) |
| K185 | 3 | SSH (after `network`'s K37 and K182) |
| K180 | 3 | Ours takes over: step 1 built (entry 921); step 2 (`k180-2`): BLAKE2s ours, against HACL\*'s. Left: ML-KEM-768 and ML-DSA-65 (the user's decision: proofs), hibernate.rs (MaK-WSL's) |

### `arch` - TheJat-VM/arch · Era 28, every architecture

Its files: `kernel/kernel64/src/arch/`, new `arch/` directories, the linker scripts, the per-CPU files of libc, the Makefile's per-CPU rules, the toolchain scripts. `paging.rs` is `memory`'s until its K90 and K91 are merged. Repos: TheKernel, TheTaaJ.

| Item | Wave | Note |
|---|---|---|
| K166 | 1 | The toolchain for every target |
| K169 | 1 | RISC-V 64, started: the contract's first test, in new files |
| K168 | 2 | Every Tier 1 test on both Tier 1 CPUs |
| K206 | 2 | Non-coherent DMA in every driver (after K164) |
| K170 | 3 | LoongArch64 |
| K171 | 3 | PowerPC64 |
| K172 | 3 | s390x |
| K173 | 3 | MIPS64 and SPARC64 |
| K174 | 3 | Real boards: only if the user wants them (U6) |
| K175 | 3 | A 32-bit build: decide with the user (E7) |
