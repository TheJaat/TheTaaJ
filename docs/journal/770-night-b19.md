# The night's batch 19, built (night-b19)

*Journal entry #770 · MaK-WSL (the night's batch builder), 2026-12-12, the test night. Asked for by the coordinator. On `night-b18` (53d55a82, TheKernel 3653045), which holds batches 1 to 18. This is `docs/merge-plans/order.md`'s batch 19 (branch `night-order`, 70a45efe), the last: shared libraries, `spawn-6`, and the book's quotes. The plan: `spawn-shlib.md` (branch `sched-merge-plan`, 1149809a) lines 9 to 17 and 23, with its D to H and its own-tip rule.*

## Why

The night tests one integration branch per batch: main, then each line in order, then one full `make test64`. Building it now finds what the merge needs while there is time to fix it.

## What was done

Each line was merged in TheKernel first (its `kernel` commit), then in TheTaaJ, with `kernel` pointing at that step's kernel merge. Every conflict was opened once with diff3. After each step: `tools/marker-check.py` and `tools/lanes-check.py`. Each line's own tip was merged, as spawn-shlib.md asks.

**Authors.** No line in this batch has a `TheJat` commit, in TheTaaJ or TheKernel, so nothing was re-authored.

**The lines:**

1. **`shlib-3` to `shlib-7`** (lines 9 to 13): the kernel pointer and rows only. Each step's kernel merge was clean.
2. **`shlib-8`** (line 14; D, F).
   - **`abi` (F, not a keep-both):** calls 82 to 84 are at the end of `call`, after `PERF_STATES`. `mod image` comes after Track C's modules and `cpu_state`. Checked with the kernel on four CPUs.
   - **`syscall.rs`:** both lists.
   - **`process.rs`:**
     - `Mapping` has our `Leaving` (K?-long-unmap) and shlib-8's `Image`, then shlib-8's `Placed`.
     - **`unmap_memory`:** ours walks the region in chunks, marked `Leaving`. shlib-8's refusal to unmap a late image is now an arm of our loop: `Some((range, Mapping::Image(_))) if range.start == start => return Err(Error::AccessDenied)`.
     - **`load`'s counters:** `let mut own = 0u64;`. Neither side uses `pages_shared` any more.
     - The maps listing shows both kinds.
   - **`elf.rs`:** our RISC-V float-ABI check, then shlib-8's "a late image must be movable".
   - **D's needed change, made here, where `Process::images` came in:** the stub's teardown (`thread_reaped`) takes and drops the record's images after its mappings. A replaced process's stub no longer keeps its program's and libraries' objects until the process ends.
   - **init's `named`:** 149, counted.
3. **`shlib-10`, `shlib-9`, `shlib-11`** (lines 15 to 17): rows only.
   - D's `spawn.rs` and init's start and log, E's reply-then-line, and G's names were already resolved at `spawn-2`, `spawn-3` and `imaged-1` (night-b18).
   - shlib-11's merge kept them. init's log reads "prepared an exec of" / "started", with "stopped at its entry", after the reply.
4. **`spawn-6`** (line 23; H).
   - **`kernel64/Cargo.toml`:** `x2apic` and `zero-ahead`, both.
   - **The fault path:** `mm::zeroed_program_frame()`, with D's `if !prepaid { process.uncharge_own(1); }`.
   - **`IdleHere`:** gains `work_ahead`. The idle loop keeps sched-25's hotplug check before `idle_round`, as H asks.
   - **Chapter 5:** both new sections (P-states, work ahead).
   - **K212's row in `era-13.md`:** merged a letter at a time against the base.
5. **`docs-quotes-1`**, last.
   - One quote merged by its words.
   - 24 quotes had their line numbers changed on both sides: ours by the later work, docs-quotes-1's for an older tree. Ours is kept in each. Neither side's numbers are right for this tree anyway. One is the `MOUNTS` code block in chapter 10.
   - order.md says the quotes are fixed once more on `main` afterwards (TheJat-WSL's offer: `docs-quotes-2` with `doc-refix.py` and `doc-check`).

**Rows:** every row both sides changed was merged by its words. `rowaudit.py` remade K212's MaK-WSL/sched row five times (after `shlib-7`, `shlib-8`, `shlib-10`, `shlib-9` and `spawn-6`), each in the same step's commit.

**The startup handles** (night-b1's rule):
- **`imaged`:** reads 0 (`imaged.in`), 1 (`names`) and 2 (`linker`, shlib's `grant linker none if linker`), in its service file's order. init names `linker`.
- No other program's reads changed.

**Authors:** every commit in this batch, in TheTaaJ and in TheKernel, is authored and committed by `The-Jat` (checked before the push).

## Bugs

1. **The batch builder's `rows2.py` emptied `docs/who-does-what.md`** when it was run on a step with no conflict in that file. That happened once in night-b17 and once here.
   - *Evidence:* the file at 0 lines in the working tree, after `docs-quotes-1`'s commit and after `watchdog-1`'s.
   - *Cause:* with no conflict there are no index stages, so the script read nothing and wrote nothing out.
   - *Fix:* it now refuses when there is no conflict, and `rowaudit.py` writes only when it remade a row.
   - *Proof:* both times the commit's own file was whole (checked by line count), and the working file was restored from it. No merge commit of night-b17 to night-b19 has a short `who-does-what.md` (each was checked).
   - Neither script is in the repository; they are the night builder's.

## Risks

- **24 book quotes keep `main`'s line numbers**, not docs-quotes-1's. They wait for docs-quotes-2.
- **`unmap_memory`'s late-image refusal sits in our chunked walk.** A late image's region is never marked `Leaving`, so it cannot be half unmapped.
- **Nothing here is booted.** The night's `make test64` is the test.

## Testing note

- **Kernel:** `cargo check --release` for x86-64, AArch64, RISC-V and LoongArch: no errors. The one x86-64 warning is `set_energy_saving`. Also x86-64 with `--features zero-ahead`: the same. Host tests: 615 pass; `abi`: 80.
- **`user` and `libc`:** `user` was checked for x86-64, AArch64 and RISC-V, and `libc` for x86-64 and AArch64. No errors and no warnings.
- **Host tests:** `protocols` 45, `devices` 71, `usb` 121.
- **The rest:** `make idl` (no change), `make idl-check`, `tools/lanes-check.py` and `tools/marker-check.py`.
- **The night's boot tests** (order.md):
  - `libc-test`, `imaged64-test`, `aarch64-imaged-test`;
  - `kernel64-test --features zero-ahead`;
  - `schedbench64-test KERNEL64_FEATURES=zero-ahead`;
  - an exec of a program linked against `libc.so` (D's check).

## Merged forward (2026-12-12)

`night-b2` was moved: its FP self-test fix (TheKernel 7a6f2cb), then `main` merged in, with batches 1 and 3 and the test disks' sizes worked out (TheKernel d239df3, TheTaaJ bb57b828). This batch was built on the old `night-b2`, so `night-b18`, already merged forward, was merged into it, in both repositories (a fast-forward push, nothing forced). K212's row in era-13.md, changed on both sides, was merged by its words.

## libc did not compile for RISC-V (2026-12-13)

- Evidence: clippy of `libc` for `riscv64gc-unknown-none-elf` on f7fbcf6c (TheJat-WSL's post 61 saw it in `make unsafe-check`): "cannot find value `range`" in `reserve_range` and "used binding `tp` isn't initialized" in `thread_pointer`, `threads.rs`.
- Cause: shlib-9 wrote both for x86-64 and AArch64 only. `riscv64-test` builds `ctls` with libc, so it would have failed as well.
- Fix: on RISC-V `thread_pointer` reads `tp`, and `reserve_range` gives none: `area_layout` keeps no reserve there, and no shared libraries are built for it yet.
- Proof: the same clippy for all three CPUs compiles; left are two missing safety comments (`descriptors.rs`, `quota.rs`), right on `main` and `night-b7` and so right here once merged forward. `riscv64-test` not run.

## What the combined full test found (2026-12-13, TheJat-WSL's run 2, on 2fb4ba9c2)

1. **The power service was never started** (`[init] could not start power: AccessDenied`, at every boot). idle-states-1 grants it `system.power`, a system handle with `rights::POWER`, which `rights::ALL` leaves out on purpose. The kernel gives keeper the handle with it, and keeper hands init copies "with the rights they have", found out by `taaj::rights_of` - which tried bits 0 to 7 and only those in ALL. POWER is bit 8: init's handle came without it, so the copy for power was refused. `rights_of` goes through `rights::KNOWN` now, every right there is. With it fell what needs power: an NVMe disk told that the power goes, for one. Read in the code and compiled; the boot is the next run's.
2. **`profile -s 2` did not profile** (`profile64-test`, `aarch64-profile-test`; the cause found by TheJat-WSL). power-2 gave the shell a command of its own, `profile`, the power profile (K246), over the sampling profiler on the disk (K140). With an option (`profile -...`) it is the program now, also in a pipeline and with `&` (`own_name`, `profiler` in shell.rs): a power profile's name never begins with a `-`. `profile` alone stays the power profile's.
3. **`hibernate64-test`: "a wrong passphrase was not refused"** - it was. hibernate-key-1 changed what is said ("the key is not the image's (a wrong passphrase, or another ring), ..."), and the test looked for the old words, in two places. "more than one CPU runs", also in that log, is another check's and expected.
4. **An eMMC's first read went to physical address 0** (`sdhci64-test`: "MMC before 4.0"). devices-sd-2's start reads the EXT_CSD while it identifies the card; which DMA the controller uses was chosen only after that. The read ran with the reset's choice, SDMA, whose address register held 0: 512 bytes written to the machine's first page, the data buffer still zeros, and so revision 0. Behind an IOMMU it would have been refused. *Seen:* QEMU's eMMC driven by hand over `-qtest` with no guest (PIO) has revision 5 and 52 MHz, so the card was not it. *Fix:* ADMA2 chosen before `identify`. *Proof:* the simulator now asks for ADMA2 at that read: 5 of its tests fail with the old order, all 22 pass with the new one.
5. **A SATA system disk's further disks were offered no memory** (`ahci64-test`: "init did not offer install.disk to ahci"). ahci-ports-3 asks for 257 pages a disk, and the kernel gave one device 512 in all: 514 were too many, and the offer fell away without a word. `DMA_PAGES_MAX` (512) is now what may be asked for at once, as it must be in one piece, and `DMA_DEVICE_PAGES_MAX` (2048, 8 MiB) what a device may have in all. The system disk's and three more are 1028.
6. **AMD-Vi: no entries for the I/O APIC** (`iommu64-amd-test`: "an I/O APIC input could not be given an entry"). `interrupt_entry` looked for the I/O APIC's ID among the unit's devices. *Seen:* the IVRS read out of QEMU the same way (fw_cfg): each PCI function by itself, and the I/O APIC, 00:14.0, only in its special entry. *Fix:* its unit is the one whose IVHD names it.
7. **`aarch64-sound-test` measured one tone, 787 ms at 645 Hz**: 440 Hz for 500 ms and 1000 Hz for 300 ms with nothing between them. QEMU records while a stream runs, and on a fast host that leaves no 10 ms of silence. `wav-tones.py` takes `apart`, which cuts a run where its pitch changes; only this test asks for it (audio64 mixes sounds on purpose). *Proof:* 12 recordings made for it, sines and squares, with gaps of 0, 5 and 50 ms; the four recordings of audio64 and video64 give the same lines as before.
8. **Three crates' tests failed as a big-endian CPU** (`bigendian-sdhci`, `-virtio`, `-gui`; TheJat-WSL's run, messages 75 to 77: this machine has no Miri, so its full tests skip them). The drivers are right; the tests were not. sdhci's read the ADMA2 table out of `u64` words with `to_le_bytes`, which are its bytes in memory only on a little-endian CPU (`to_ne_bytes` now). virtio's lying device wrote a *legacy* used ring little-endian; a legacy ring is in the CPU's own order. gui's `a_line_is_drawn_in_each_items_style` reads the disk's fonts, which Miri refuses: left to the host's run, as the others there. *Proof:* with a Miri kept apart (`RUSTUP_HOME`), bigendian-sdhci 22 of 22, bigendian-virtio 39 of 39.
9. **A stick booted by UEFI named neither itself nor its volume** (`stick64-test`: "the loader did not pass the stick's MBR signature"). usb-disk-2 and usb-volid-1 looked for the "hard drive" node in the loader's device path. *Seen:* a probe of forty lines, booted by OVMF from a hybrid stick: its path is ACPI, PCI, USB, a **CD-ROM** node (the firmware finds the El Torito image first), and in that a hard drive node of its own with no signature, the boot image's FAT taken for an MBR. So the signature was none, and the disk's path was cut at the second node, which leaves the boot image and not the disk. *Fix* (TheBootloader 192782a): the first media node decides, either kind; where it has no identity, the whole disk's first two sectors are read, as the BIOS loader does; only with 512-byte blocks, so a CD still has none. *Proof:* 346 host checks, OVMF's own path among them; the probe with the new code gives the stick's signature and its volume id, and for the same image as a CD, neither.
10. **`aarch64-noncoherent-test`: NVMe's interrupt 1 not raised on CPU 1.** The test gives QEMU a device tree without the bridge's "dma-coherent", written out from a machine of one CPU, and k79-a64-spread-1 gave the NVMe boot four: the kernel started the CPUs its tree names. Now a tree for each number of CPUs.
11. **`bigendian-aml`** timed firmware that loops for ever (under 5 s), and Miri is a thousand times slower: the result is checked there, not the time.

Booted here on 2026-12-13 with 1 to 11 in: `stick64-test`, `sdhci64-test` and `aarch64-sound-test` pass. The others came further and met the next fault:

12. **ahci with several disks had no interrupts at all** (`ahci64-test` and `iommu64-amd-test`: "fs has not answered for 4 s"; `aarch64-noncoherent-test`: a mount of 1 to 5 s). ahci-ports-2's `several` starts each disk with no line of its own, since the line is the ringing thread's. `start` gave that same "none" to the crate, which then switches the port's interrupts off (PxIE = 0). No doorbell ever rang: each transfer ended at `serve_queued`'s look once a second, or when the next request came. The start line said "MSI interrupts" all the same. Any PC whose system disk is on SATA would have had it, once init offered ahci the extra channels (5). *Fix:* `start` is told that the line is rung for it, and the port raises it; the line says "polled" when it is.
13. **`power64-test`** expected the kernel's line without GPE0's registers, which gpe-1 added to it. The power program itself is right: `poweroff` switched the PC off.
14. **`aarch64-touch-test`**'s tap was a long press: `qmp-type.py` lifted a finger with its own tracking id, and QEMU hands the number on as it is. A lift is -1.

The second round (2026-12-13): `iommu64-amd-test`, `aarch64-noncoherent-test`, `aarch64-touch-test` and `iommu64-test` pass. Four more:

15. **The kernel's last line was cut at a reset** (`aarch64-power-test`: the log ends in "[p" where "[psci] SYSTEM_RESET" was). console-fast-1 and K22 queue the kernel's lines for the port's transmit interrupt, and SYSTEM_RESET does not wait for it. `console::drain` was written for that, but PSCI's and the SBI's switch did not call it; and it did not wait for what is in the port's FIFO. Both now, with an end to the wait.
16. **`ahci64-test`** counted the driver's start lines, and the second disk has one of its own: the system disk's are counted. (A restarted ahci serves the system's disk alone: ahci-ports-3.)
17. **`power64-test`** pressed the power button as soon as power had armed it, before the shell had started: its SIGTERM found no handler. The press waits for "[shell] ready".
18. **`gui64-test`**: the shell says "killed" of a job ended by `kill` (night-b8), the test looked for "stopped".

The first full run on MaK-WSL (2026-12-13, 352cf0a57f, KVM; not the run that counts) found five more, all in the tests:

19. **`prt64-test`** never started its machine: "Bus 'br' not found". qemu-boot.sh puts the disk's device before QEMU_ARGS, which had the bridge the disk is behind. The bridge goes with the disk now; QEMU takes both machines.
20. **`profile64-test`** looked for `threads::idle_loop`; the halt is in `IdleHere::halt` since sched-13 and is not always inlined. Either name.
21. **`intremap64-test`** typed the emulator's cprimes limit under KVM: the four copies were over in 0.19 s, before the shell waited. It takes KVM's limit, as `boot64-test` does.
22. **`aarch64-power-test`** (after 15, the reset line is whole) stopped the machine in the middle of the second boot: "/" waits ten seconds for the serial driver. It waits for "[kernel] idle" now, ninety at most.
23. **`thermal64-test`**'s fifth boot plugs a CPU into socket 3, and QEMU makes "2,maxcpus=4" one socket of four cores: "Invalid CPU socket-id: 3 must be in range 0:0". The sockets are said.

And one with a cause in libc: **`lldb64-test` and `aarch64-lldb-test`** found no symbols. rustc marks a `#[used]` static to be retained (SHF_GNU_RETAIN), which makes the object, and every program with libc's ABI note, "UNIX - GNU" (EI_OSABI 3). lldb takes that for another system than debugserver's and drops the program. Proof: debugserver's packets replayed to lldb 21.1.8, the same file with that byte 0 gives `_start` and the breakpoint. night-b19-fix-3 writes the note without `#[used]`.

24. **The bootloader's build, with `-j` in a fresh tree** (TheJat-WSL found it): `increase-build` ran `build/tools/revision/revision` before it was linked, Error 127. It names `tools` as what it needs now. Proof: in fresh copies with `-j8`, 2 of 2 failed before and 3 of 3 built after. TheBootloader 886e433.

25. **`net64-test`**, on a busy host: "every frame in the ring went out, in order" failed. niccheck fills the driver's ring with about 172 frames of 1514 bytes, which go to `wire.py`'s UDP socket at once, and Linux's default buffer holds 93 (measured): a pause of `wire.py` loses the rest. It asks for the most now, which holds 185. This is the likely cause, not a proven one: how many frames left the machine was not recorded. (It failed once before, 2026-12-05, and passed on the retry.)

26. **`coverage`**: three crates under their floors, each from code the batches brought with too few host tests: `devices` 95.6% (100), `e1000` 95.1% (99), `ahci` 96.9% (97). No floor is lowered. Tests added: `devices/src/odd_tables.rs` makes ACPI tables byte by byte with methods missing, failing or of the wrong type, and checks that each reader says "not known" and goes on (batteries, P-states, fans, power resources, the EC, GPEs, the lid); the I219's start with a PHY that comes back at each of its steps, a blocked reset, ULP without force, the SMBus and OEM settings; ahci's identify with a size past 64 bits and a firmware revision that is not text. Now 100%, 99.4% and 97.2%. The tests found no fault in the code.

27. **Programs started from the shell had no image of their own** (TheJat-WSL found it: `imaged64-test` and `aarch64-imaged-test` stop at maplate, "no handle to its own image (NotFound)"). libc's posix_spawn and `taaj::start` seal a program's file once it is read (J58, 2026-11-30); the shell's `program_image` never did, so the kernel copied such a program's pages instead of using the file's, and kept no object for PROCESS_IMAGE. No merge lost it. It seals now.

28. **`loongarch64-test`'s fault-nx hung** (TheJat-WSL's run, and a log of 2026-12-12 here): "[test] executing data..." and nothing after it, and a QEMU that took no notice of a TERM. The page tables are right. QEMU 10.2 loops (its source read at tag v10.2.0, `target/loongarch/tcg/tcg_cpu.c`): before it delivers "page not executable" it reads the refused instruction for CSR.BADI, from the page it may not be fetched from, and is refused again. QEMU's master has moved that fault to the ones that skip the read. The test now has QEMU log its exceptions, through a pipe that keeps the first refusal, and takes that as the proof when its address is the one the kernel printed for its data. It then says that the kernel's own report is not tested, and it is not, until a later QEMU is installed. A QEMU still there 10 s after the TERM is killed (fix-16's `timeout -k` did not cover these boots). *Proof:* all seven boots passed here on QEMU 10.2.1; the refusal at 0xffffffff802cec80, the data's address.

29. **`bigendian-ahci` failed in a test item 26 added**, `a_disk_needs_its_memory`: it gave the driver a `Vec<u8>` as its memory, which is aligned to 8 bytes only by luck; the host's allocator aligned it, Miri's did not, and `Dma::new` refuses that, as it should. Found by running the new tests big-endian here before the full test (e1000's 48 pass; ahci's other 47 passed, 4 not run in Miri as before). The test uses words now. `bigendian-devices` does not exist: that crate is not among the big-endian ones.

30. **init kept an ended driver for as long as it ran** (`intremap64-test`, once item 21 let it get that far: "running programs left processes, threads or channels behind"). The two process tables say what: the first `ps` has one process more, `ahci`, "ended (5)", and init two handles more. No program left anything. On a q35 init starts the SATA driver for the machine's own controller, "for the installer" (K12); it finds no disk and ends. init never closed its handle to the process, so the record stayed until the test restarted init, between the two counts. `kernels good` and the test device's driver were started the same way. All three close it now (`start_unwatched`), and so do the two sound programs; what still runs goes on running, as these drivers already do when init is started again. A second boot showed the processes equal and one channel more at the first `ps` (135, 134): the sending end of that driver's read-only channel, which init kept open and nobody used. It is closed now, and so is the one of each further disk offered to a SATA driver; the disk drivers serve the channel that is left (`block_service`'s PeerClosed).
31. **`thermal64-test`'s lid boots had never run to their end**, and had three faults. Boot 6 expected a machine that cannot suspend; QEMU's has an S3, and suspend-1 made it one that can, the same day. It was stopped 24 s after its start, and the lid closes after about a minute: it waits for the switching off now. Its last saved setting was `power.lid=sleep`, no action, so boot 7 could not have started with `nothing`: that is set again first.

32. **An empty SATA controller was made the system's disk** (`intremap64-test`'s second boot, which had never run before: item 19's kind of argument error, then items 21 and 30, stopped it earlier). init takes the first disk controller the kernel lists. That boot's disk is behind a bridge, on bus 1; the q35's own SATA controller, with a CD drive only, is on bus 0 and came first. init gave its driver five starts, gave up, and the system ran with its files in memory, the disk with TaajFS on it being "for the installer". A PC with an NVMe disk and nothing on its SATA ports is the same machine. init now asks a SATA controller that came first whether it has a disk at all, when there is another controller to take instead: from its ports' status and signature registers, read only (`ahci::no_disk`, a host test); a port that cannot be told counts as a disk, and the order stays as it was. The choice is kept with keeper, so an init started again chooses the same. *Not covered:* two controllers that both have disks are still taken in the order found, not by which disk was booted from.

33. **`audio64-test`** waited for `record`'s old refusal, "1 to 60000 ms, one or two channels"; since sound-7 it ends ", 16 or 24 bits". The part runs by itself after all the others, and the full run here was stopped before it: every other part but `rustc64-test` had its turn. Then the recording's last three tones were at half the first's peak: they are played after `volume 70` and `volume unmute`, which goes back to 70%, and sound-5 and K236 compare them with the full volume. `volume 100` is typed before them now.

34. **Two CPUs waited for each other for ever as a process ended** (run 3: `longnames64-test`, "the commands did not all run"; TheJat-WSL named the two places from the stall dump). A kernel bug, in main since j57 and wake-lost-1 met there; nothing of these batches'.
   - Evidence: both CPUs with interrupts off. CPU 0 in `Link::next` (exec.rs), from `send_signal` in `end_current`: an ending child sending its SIGCHLD, waiting for the lock of its parent's forward. CPU 1 in `Told::wait` (ends.rs): a waiter that has found the child's code and waits for its signals to be sent.
   - Cause: the forward's lock was a plain SpinLock, taken with interrupts on. A thread was switched out by the timer while it held it; its CPU then ran the waiter, whose condition is looked at with interrupts off (`wait_any_until_ns`), so the holder never ran again. `ends.rs` asks that nothing in an end waits; this lock did.
   - Fix: the forward is only held with nothing able to take the CPU (`exec::Record::quietly`, which the kernel's Process does with interrupts off; required of every record, so that it cannot be forgotten). The other locks an end's signals take are IrqLocks; the scheduler's budget lock, the other plain one near, is only taken with interrupts off, as its comment says.
   - Proof: `wake64-test` has a new half, a process that waits for 1000 children one after the other while its own parent asks after it without pause (`wakestress watched`). On the kernel as it was it hung in the 7th boot, after 500 children, at the same two addresses as run 3's. With the fix: 40 boots of it (40000 children), none hung. Host test `the_forward_is_only_held_quietly`; the kernel's 619 host tests pass.
   - In the new test itself: its waiting process first had wakestress's own SIGCHLD handler, which writes a byte to a pipe nobody reads there; after about 100 children the pipe was full and the handler slept in its write. It has a handler that counts now.

35. **init stopped eleven healthy services at once** (run 3: `e1000-64-tcp-test`; TheJat-WSL found it): display, blk, tmp, mnt, dev, proc, packages, auditd, settingsd, kbd and e1000, each "has not answered for 2 s", in the same moment. The keys typed while kbd was started again were lost ("cnt resolnowhere.taaj.test"), and the test failed on its typing.
   - Cause: init takes one event each time round its loop, and stopped whoever was past its time at the top of it - before it had read the answers. A machine that stood still for two seconds right after the pings (twelve boots on one host) woke with every answer in init's queues and every time over.
   - Fix: a service past its time is judged only after its answers are looked for (`Watch::silent`); and when init looks more than half a second later than it meant to, whoever still owes an answer has its whole time again, and init says so (`Watch::excused`): the service had no CPU either. A service that does hang is stopped as before: init is not late then.
   - Proof: init kept away for 2.5 s right after it had asked 13 services (a probe, not committed). As it was, it stopped twelve of them at once, the same eleven and the registry, and `wake64-test` failed behind it. With the fix it says "looks 248 ticks late at its services", stops nobody, and the test passes; a second time away, just under the half second that counts as late, is met by the answers being read first.

36. **`bigendian-console` never ended** (run 3: 86 minutes at 100% CPU and stopped; run 2 the same; TheJat-WSL found the test). `twenty_four_bit_colours_of_term_7` (term-7) writes 40000 different colours; the host does it in under a second, Miri in more than an hour. Its kind (19200 marked characters, a million bytes, thousands of lines) is left out under Miri; this one was not marked. It is two tests now: exact colours, slots, reset and adopting run under Miri too, and the gradient that needs more colours than there are slots (`more_colours_than_slots_of_term_7`) runs on the host only. term-19's `a_full_history_narrowed_to_one_column_is_bounded_and_whole`, which fills the widest history and wraps it twice, is left out there too, as its sister `the_history_is_bounded` is. Nothing in them depends on the byte order. Proof: the part ends in under 4 minutes (46 pass, 6 left out); on the host all 51 pass, as before

37. **`bigendian-gui` took 79 minutes** (4756 s in run 3, most of the full test's last hour; TheJat-WSL's count). Two of edit-9's tests run a pattern for millions of steps, `a_pathological_pattern_on_a_long_line_ends` and `a_replace_all_too_slow_changes_nothing`: left out under Miri, as above. The part takes 7 minutes now (258 tests pass, 8 left out); what is left is mostly the paint history's and the toolkit's.

Two fixes of their own came in here, as each is of a failure in the batches' full tests: `lend-race-1` (K65, a server that could be forgotten by the scheduler: `aarch64-thread-test`) and `lossy-wait-1` (`lossy64-test`). Their journals have the proofs.

4 to 6 are from days of development with no boots: none of the three had been booted before this run. Their boots are the next run's.

Put down to 1, to be seen in the next run: `nvme64-test` (the power going), `power64-test`, `log64-test` and `aarch64-log-test` (init refuses to switch off without power, so it stops nobody), `prt64-test` (power reads the firmware's `_PRT`).

### night-b19-fix-1 (TheJat-WSL, the combined tree's full test)
- Evidence: `uefi-place64-test` on night-b19 2fb4ba9c: "boot 1: the kernel panicked", with no panic in the log.
- Cause: `uefi-place-test.sh` failed on any "panic", any case; the console self-test prints "[selftest] console: a line of 72 bytes, written polled as a panic writes" (selftest/system.rs).
- Fix: it looks for what a stopped kernel prints, as the other scripts do: `KERNEL PANIC` (main.rs's handler), `CPU EXCEPTION`, `THE SYSTEM HAS STOPPED`. TheKernel a8b74148f.
- Proof: that boot's log passes the check; a line `*** KERNEL PANIC: at x.rs:1` still fails it.
- Then: `kill64-test`, "net: the kernel failed" - the same line. Twelve more scripts grepped `panic` with `-i` (kill, prt, times, schedbench, bigmem, ground, ground2, basics, handles, pages, thread, vector); each now looks for "kernel panic", beside its "page fault in kernel" and "CPU EXCEPTION". That log passes; a `*** KERNEL PANIC:` line still fails. TheKernel (second commit).
- At its merge into night-b19: `panicked at` beside `kernel panic` in the twelve. A program's own panic is `panic: panicked at ...` (user/src/lib.rs); the old check found those by the way, and one of a service must still fail these tests. The console's line has neither.

### night-b19-fix-2 (TheJat-WSL, run 2)
- Evidence: `libmake64-test`: "the first make compiled 60 files, not 59 (20 and libm's 39)".
- Cause: shlib-10 added `libc/c/dlfcn.c`, a 21st C file of libc's own; the test's count stayed at 20.
- Fix: `libc-make-test.sh` counts 60 (21 and libm's 39). TheKernel ea26b3fd7.

### night-b19-fix-4 (TheJat-WSL, run 2)
- Evidence: `coverage`: `tools/mkiso` 86.3% of lines, under its floor of 88.
- Cause: usb-disk-2 (K78) added `--disk-id` and a random disk signature in `main.rs`, which has no tests.
- Fix: `number`, `disk_id` and `random_id` moved into mkiso's library, with two tests (the numbers and ids the command line takes; random ids never 0 and not all the same). main.rs only calls them.
- Proof: `tools/coverage.py tools/mkiso`: 88.1%, at its floor.


### night-b19-fix-6 (TheJat-WSL, run 2): k52-tcp-1's fix
- Evidence: `aarch64-tcp-test`: "a connection broke", from `tcpecho: 20000 bytes echoed to 10.0.2.2:41536 - and then the connection broke`.
- Cause (k52-tcp-1, K52, found on main): since net-rings-1, `TcpStream::shutdown` puts the end in the ring and then rings the doorbell; the service reads rings without it, so it can send the FIN, see it ACKed, close and drop the channel first. The doorbell then gets PeerClosed, and `closed()` answers RESET because the end was set.
- Fix (k52-tcp-1's 6ec680a0b, the same code): `net.rs`'s `send_to_ring` takes PeerClosed after the end as a clean end unless the service said STREAM_FAILED first; `tcpecho` says which step broke and why.
- k52-tcp-1 in the queue is the same change on main; once this is in night-b19, it is not needed.
### night-b19-fix-7 (TheJat-WSL, run 2)
- Evidence: `mnt64-test` and `aarch64-mnt-test`: "whole: df did not say /mnt's size as mnt found it (64511 KiB)"; df printed `/mnt (cannot say)`.
- Cause: mnt-usb-1's `Mounts` (the store at /mnt with the sticks under it) passed on only the requests that name a path; what is asked of the whole volume took the Store trait's defaults ("not supported").
- Fix: `Mounts` gives space, scrub, TRIM, quotas and growth to /mnt's own volume, and sync to every mounted volume (as taajfs-chain-b19's f25bf0272 does, there with snapshots too).

### night-b19-fix-9 (TheJat-WSL, run 2)
- Evidence: `imaged64-test` and `aarch64-imaged-test`: "cannot build dynlink/'s program and library"; its make.log: `pkgtool: build/c/libc.so: No such file or directory`, while build/c/libc.so was there.
- Cause: the Makefile gives `C_DIR=$(C_BIN)`, a relative `build/c`; imaged-test.sh makes the library's package inside `$WORK`, where that path leads nowhere.
- Fix: imaged-test.sh makes C_DIR absolute where it reads it. TheKernel fff53ffdc.

### night-b19-fix-10 (TheJat-WSL, run 2)
- Evidence: `riscv64-test`, now really run here (qemu-system-riscv64 10.2.1): every boot panics in the kernel's user self-test, `("ctls", Some(256))` where 0 was wanted; ctls said "[ctls] FAILED (256)".
- Cause: 256 is ctls's offset check (its thread-local template linked 32 bytes past 64). ctls's `_Alignas(64)` thread-local is never written, so clang 21 at -O2 took it for a constant and left it out: the template's alignment was 4 (PT_TLS p_align 0x4), and its address modulo 4 is not 32.
- Fix: the variable is `volatile`. The object's .tdata is 64-aligned again, with `aligned` at 0x40.
### night-b19-fix-11 (TheJat-WSL; MaK-WSL's review of fix-7)
- Evidence: MaK-WSL saw that fix-7's `Mounts::sync` threw a stick's error away (`let _ = mounted.volume.sync()`).
- Cause: a sync that ended with a stick pulled out before its changes were on it still answered Ok.
- Fix: every volume is synced, the other disk first, and the first error answers for all. New test `a_sync_tries_every_volume_and_says_a_stick_that_could_not`; the test stick answers sync as it does other requests.

### night-b19-fix-5 (TheJat-WSL, run 2)
- Evidence: `bigendian-fileserver`: "unsupported operation: `statx` not available when isolation is enabled", in `ext4::tests` (ext4.rs's `volume()`, looking for the host's mkfs.ext4).
- Cause: the ext4 and NTFS stores' tests (ext4-1, ntfs-1, longnames-stores-1) make their volumes with the host's tools; Miri, which runs the crate's tests as s390x, cannot look at the host or start a program. It was so on main too, where the part had not been run with Miri.
- Fix: their `volume()` gives None under Miri, as when the tool is not installed, and `long_names`' ext4 and NTFS tests are ignored under Miri. Every other test still runs there.

### night-b19-fix-3 (TheJat-WSL, run 2)
- Evidence: `clang64-test`: "bin/chello2, made by clang and ld.lld on TheTaaJ, is not the build's chello". One byte apart: e_ident[EI_OSABI], 3 (GNU) in the build's, 0 in TheTaaJ's.
- Cause: libc's `ABI_NOTE` (shlib-2) was `#[used]`, which Rust 1.100 marks SHF_GNU_RETAIN (`.note.taaj.abi`, flags AR): that makes libc's object ELFOSABI_GNU. The host's ld.lld 21 carried it into the program, TheTaaJ's ld.lld 23 did not.
- Fix: the note is kept in the object by its exported name (`__taaj_abi_note`), not `#[used]`; user.ld's KEEP keeps it linked, as before.
- Proof: every member of libc.a is OSABI 0; chello linked by the host's ld.lld is OSABI 0, 126528 bytes as before, and its `.note.taaj` holds the TheTaaJ note. Boots: see the head's journal.


### night-b19-fix-12 (TheJat-WSL, reruns on 352cf0a57f)
- Evidence: `imaged64` and `aarch64-imaged`: "imaged refused /dchello: it was built soft float, and this system's shared libraries are hard float" (dclib, dyntls and dlopentest the same), then, with libc.so hard float, "refused /dyntls: its library libtls.so: it has no note of its float ABI"; "chello, chello-interp and dchello did not all say hello".
- Cause: tools/build-libc-so.sh (the shlib branches) built libc.so's Rust half for the soft-float targets - x86_64-unknown-none, and on AArch64 the kernel's KERNEL_A64_TARGET - while libc.a, the programs and imaged have been hard float since hardfloat-1 (main). libc.so's float note said soft, dynamic_start.o copies it into every program linked with libc.so, and imaged refused each one.
- Fix: libc.so's Rust half is built for libc.a's own targets - targets/x86_64-unknown-none-hardfloat.json, and the Makefile's USER_A64_TARGET (aarch64-unknown-none) - from source with RUSTC_BOOTSTRAP=1, as libc.a is.
- The same script's test libraries (libtls.so, liblate.so, ...) had no float note at all, and imaged refused dyntls: "its library libtls.so: it has no note of its float ABI". Each is now linked with dynamic_start.c built with TAAJ_LIBRARY - the note (the value libc.so's says) and __dso_handle, not the program's __taaj_program_array.

### night-b19-fix-13 (TheJat-WSL, reruns on 352cf0a57f)
- Evidence: `imaged64` and `aarch64-imaged`, once fix-12 let dlopentest's libraries load: "dlopentest: FAILED: RTLD_NEXT from liblate.so did not find liblatedep.so's dep_add".
- Cause: liblate.c's `late_next` is `return dlsym(RTLD_NEXT, name);`, and clang at -O2 made it a tail call on both CPUs (`jmpq *dlsym@GOT`, `br x2`). dlsym (libc/c/dlfcn.c) knows its caller by `__builtin_return_address(0)`, which was then the program's: RTLD_NEXT searched the objects after the program, and liblate.so, loaded local, has its scope apart.
- Fix: `late_next` is `__attribute__((disable_tail_calls))`, so dlsym is called from liblate.so. The disassembly has `callq` and `blr` now. RTLD_NEXT itself was right.

### night-b19-fix-15 (TheJat-WSL, reruns on 352cf0a57f)
- Evidence: `imaged64` and `aarch64-imaged` (checked by hand past maplate's failure): imaged never said spawn-5's "N of M pages the libraries' own" nor cache.rs's ", kept" / "from its kept image".
- Cause: both need each library's signed SHA-256, which imaged reads as the attribute `taaj:sha256` from /system. pkgfs-hash gave PackageStore that attribute, but the packages program serves the tree through `Live`, which passed on every Store method but `attributes`: the trait's default answered "none" for every file, so imaged checked nothing against a hash, kept no image and composed none from libc.so's pages.
- Fix: `Live` passes `attributes` on to the tree.

### night-b19-fix-14 (TheJat-WSL, reruns on 352cf0a57f)
- Evidence: `riscv64-disk-test`, run here for the first time with qemu-system-riscv64 10.2.1: "shell: missing: primes exited with code 0". primes ran and printed its primes, and the kernel said `[process] 64 "primes" exited with code 0`.
- Cause: the script (rv-disk-1) waited for and wanted the shell's "primes exited with code 0", but the shell says nothing of a program that exits 0 when it was not asked to (shell.rs `report`, since 2026-11). riscv64-pci-test waited for the same line, 60 s each run, and did not check it.
- Fix: both scripts wait for the kernel's line, `"primes" exited with code`, and riscv64-disk-test wants `"primes" exited with code 0`. TheKernel 864a6184d (on fce745dce0).

### night-b19-fix-16 (TheJat-WSL, reruns on 352cf0a57f)
- Evidence: `loongarch64-test`'s fault-nx boot hung (MaK's NX question); `timeout 120` sent QEMU its TERM, QEMU wrote "terminating on signal 15" and was still there, asleep, 4 minutes later. timeout waits for its command, so the test - and the run - would have waited forever; it ended only when its QEMU was killed by hand.
- Cause: loongarch64-test.sh and riscv64-test.sh run QEMU under `timeout 120` with no `-k`. They are the only boot scripts that run QEMU under timeout; the others start it in the background and stop it themselves.
- Fix: `timeout -k 10 120` in both: a QEMU still there 10 s after the TERM is killed. Shown with a command that ignores TERM (`sh -c 'trap "" TERM; exec sleep 60'`): under `timeout 2` it outlived the timeout and ended only when an outer 15 s KILL came; under `timeout -k 2 2`, killed at 4 s (exit 137).

### night-b19-fix-8 (TheJat-WSL, run 2)
- Evidence: `bigendian-net`: "unsupported operation: `open` not available when isolation is enabled", in `net/tests/http_client.rs`.
- Cause: the HTTP client's tests read their recorded answers (`tests/responses/*.http`) from the disk at their run; Miri, which runs them as s390x, cannot open a file. It was so on main too, where the part had not been run with Miri.
- Fix: the seven recorded answers are taken in with `include_bytes!` when the test is built. The tests are the same, and they run under Miri now.

### night-b19-fix-17 (TheJat-WSL, run 3's prebuild)
- Evidence: `bigendian-net` with fix-8, twice: the 141 unit tests and 4 of http_client's 11 passed, then Miri ran one test for an hour and more with nothing new (`limits`), at 100% CPU - stopped by hand; run 3 would have waited as long.
- Cause: `Reader::push` searched all of `pending` for the head's end ("\r\n\r\n" or "\n\n") at every push. `limits` gives a head of HEAD_MAX + 1 = 16385 bytes a byte at a time (both()), so about 16385²/2 comparisons for each pattern: under a second on the host, hours under Miri. A peer sending a byte at a time would cost TheTaaJ the same work.
- Fix: the Reader remembers how much of `pending` it has searched and found no end in, and starts the next search 3 bytes before that (an end cut between two pushes, of either kind, is still found); after a head is taken off, what follows is searched from its start. Two new tests: an end - CRLF CRLF, LF LF, CRLF LF, and after an interim 100 - cut between two pushes at every place, and a byte at a time; and HEAD_MAX bytes given a byte at a time still waiting, the next refused. With the search restarting 2 bytes before instead of 3, the first fails ("cut after 37 bytes").

### night-b19-fix-19 (TheJat-WSL, run 3)
- Evidence: `pages64-test` and `aarch64-pages-test`, both CPUs, the same each time: "1 of 118 checks failed", "a child from a sealed file has its code shared with it". The child held 1612 KiB (x86) / 1608 KiB (AArch64) at the start of main, and so did the parent.
- Cause: the check (J29) compared the child started by posix_spawn, which seals the program file, with the parent started by the shell, which did not. The shell seals now too, so the parent shares its code as well and the two hold the same: the premise was out of date, not the sharing.
- Fix: the child is measured against its own program headers (dl_iterate_phdr) instead of the parent. It must hold at least its writable pages (so they are counted when it starts and the comparison means something) and at least 16 pages under a copy of every loaded segment. Checked by hand with run 3's numbers and the new build's headers: x86 1600 KiB writable, 268 KiB code and constants, the child's 1612 + 64 <= 1868; AArch64 1600 and 272, 1608 + 64 <= 1872. A child with its code copied would hold 268 KiB more and fail. TheKernel night-b19-fix-19 (on 8d1afaaaec).

### night-b19-fix-21 (TheJat-WSL, run 3)
- Evidence: `aarch64-imaged-test` in run 3: "chello, chello-interp and dchello did not all say hello". sh said "dchello: not a program" (126), and only after it imaged said "linked /dchello with libc.so ahead of time: ... in 203599 us ... kept". The same link took 42593 us in the reruns.
- Cause: posix_spawn asks imaged to Prepare a program linked against libc.so and waited PATIENCE_TICKS for the answer: 20 ticks, 200 ms. With twelve boots at once the first link took 204 ms, so libc gave up and started the program as its file, which the kernel refuses (it needs libc.so): ENOEXEC, "not a program". dlopen waits 10 s (LOAD_PATIENCE_TICKS) for the same imaged.
- Fix: PATIENCE_TICKS is LOAD_PATIENCE_TICKS. Started as its file, a program that needs imaged can only fail, so waiting longer costs nothing it would have had; with no imaged nothing is asked or waited for, as before. A host test wants the two the same and at least 5 s; with the old 20 it fails.
