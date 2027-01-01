# K252's rest: FSGSBASE built, the choice's reads of other queues measured, PCIDs found built - `pcid=off` added, the rest left for real hardware - and a stress test for them

*Journal entry · TheJat-WSL, 2026-12-27. On `bugfix-3-1-sk` (8cd63945e, TheKernel 7c614d35). TheTaaJ: `user/src/bin/heldback.rs`, `Makefile` (`tlbstress64-test`). TheKernel: `kernel64/src/arch/x86_64/context.rs` (`enable_fsgsbase`, `save_user_gs`, `load_user_gs`, `canonical_or_0`), `percpu.rs` (`user_gs`), `gdt.rs` (`CpuTables::block`, `BLOCK`), `idt.rs` (`debug_entry`, `nmi_entry`, `isr_common`), `hibernate.rs` (`Context::cr4`, `CR4_KEPT`), `kernel64/src/hwdebug.rs` (`debug_entry`), `threads.rs`, `hwcap.rs`, `main.rs`, `kernel64/scripts/vector.c`, `vector-test.sh`, `tlbstress.c`, `tlbstress-test.sh`.*

## Before starting

- **K252's row** (era-17) ends with k252-wake-2's list: "the choice's reads of other queues, the requeue's offer, FSGSBASE, PCID, the interrupt's entry - each a design change". The agreed list for this branch: queue reads, FSGSBASE, PCID.
- **Branches:** `k252-wake-1` and `k252-wake-2` (both TheTaaJ and TheKernel), `k254-fpu-1`, `k254-fpu-2` and small-kernel-1 are all in `bugfix-3-1-sk` already (`git merge-base --is-ancestor`). No branch for FSGSBASE or PCIDs (`git branch -r | grep -i 'pcid\|fsgs'`: none).
- **What the code says about each:**
  - **FSGSBASE:** off. `context.rs` loads FS's base by `wrmsr` at every switch to a program's thread; `hwcap.rs` gives AT_HWCAP2 0 "the kernel turns on neither"; `hwdebug::debug_entry` (the NMI's and #DB's ways in) tells the kernel's GS from a program's by the half of the address space it is in - right only while no program can set its GS base.
  - **PCIDs: built, by K71 (entry 273)**, with K94's user-mode tags and J57's early release. k252-wake-2's own words: "on a CPU that has it the kernel tags already (`mmu::tags_on`)". What is left is listed in the PCID section below.
  - **The choice's reads of other queues:** `Scheduler::choose` (sched.rs) reads `queued` (the set of CPUs with a thread waiting, K258's scale-2 summary) and the published head key of each such CPU. sched-31 (entry 975) proposed "a cheaper summary, such as one word for 'is there anything better than level L anywhere' ... after measuring how often the scan finds something". That measurement had not been made: it is made below.
- **The host.** TheJat-WSL, Intel Core Ultra 9 275HX, WSL2 (Hyper-V) with KVM inside it: every guest is nested. `-cpu host` has FSGSBASE, PCID, INVPCID and RDCL_NO (so no separate tables). QEMU's usual model has neither FSGSBASE nor PCID.

## The base, measured

Every timing run below: KVM, `TAAJ_CPU=host`, each boot running every benchmark twice and only the second pass read (the first pays the VM's first touch), the ISOs alternated A B A B, three pairs, each boot under `flock` of the shared perf lock and a boot slot. The machine was shared with other lanes' builds and boots throughout. `ipcbench all` and `schedbench switch 3` (yield, yield with a vector register, handoff, pipe), medians of each boot's numbers, then the median and range over the three boots; ns.

## FSGSBASE

### Design

- **Turned on** where CPUID 7 EBX bit 0 says so (`context::enable_fsgsbase`), on the boot CPU before the others start; they copy CR4 (`mmu::control`), as S3's wake does (`S3_CR4`). `fsgsbase=off` on the command line keeps it off. The boot says which: `[cpu] FSGSBASE on: ...`.
- **FS** (the thread pointer): the switch reads it back from the leaving thread (`save_thread_pointer`: `rdfsbase`, since the program may now set it itself) and loads the arriving one's by `wrfsbase` - only if it differs from what FS holds (`rdfsbase` again: a move, not a record, because THREAD_POINTER may run after the program's own `wrfsbase`). Without FSGSBASE: `wrmsr` as before.
- **The program's GS base** is now a thread's own: `Thread::user_gs` (x86_64), 0 for a new thread. In ring 0 it waits in KERNEL_GS_BASE. The switch reads it from a leaving program thread (`swapgs; rdgsbase; swapgs`, interrupts off - cheaper than `rdmsr`) and writes the arriving one's the same way, only if it differs from this CPU's record of what is there (`PerCpu::user_gs`). The record is right at every switch: only a program changes the base; a program's thread leaves its CPU only by a switch, which reads it back before any other thread's is loaded; `percpu::install` writes both the MSR and the record (also when a switched-off CPU starts again, K256); S3 and hibernation put back the MSR value that was there with the record in memory.
- **A canonical value only:** `wrfsbase`/`wrgsbase`/`wrmsr` fault in the kernel on any other; `canonical_or_0` checks 48 bits, or 57 with five levels (K205). Values read back are canonical by construction; system calls still check theirs against `USER_END`.
- **AT_HWCAP2 bit 1** (Linux's HWCAP2_FSGSBASE) when on: a program may use the four instructions, which fault otherwise.

### The kernel's GS when a program may set its own (the Linux "paranoid entry" question)

With FSGSBASE, CR4's bit enables the instructions in every ring: there is no "kernel only" mode. So a program can put any canonical address in its GS base - an address in the kernel's half too, even the address of a CPU's block. What that breaks, and what was done:

1. **The NMI's and #DB's ways in** (`nmi_entry`, `debug_entry`) cannot trust the saved CS: in ring 0 they may arrive in the one or two instructions after `syscall` and before `swapgs` (or on the way out after it), with the program's GS loaded. Until now `hwdebug::debug_entry` decided "the GS base in the kernel's half is the kernel's". With a program's GS base in the kernel's half, an NMI just after its `syscall` would have run the handler on the program's GS - per-CPU data at an address the program chose. **Now the block is never guessed:** each CPU's GDT carries its block's address right after the descriptors (`CpuTables::block`, at `gdt::BLOCK`, outside the GDT's limit, written by `percpu::install` once GS_BASE is it); the stub reads the GDT's base with `sgdt` and the block from there, and `debug_entry(gs_base, kernel_gs_base, block, cr3, user_cr3, flags)` decides: GS_BASE equal to the block - the kernel's, no swap (also when the program set its base to the block's address and both are it: either is right); else KERNEL_GS_BASE equal to it - swap; neither (cannot happen in ring 0 once installed) or no block yet - nothing done, as before. Linux finds the per-CPU base without GS too (from the CPU number in the GDT's per-CPU segment limit, or RDPID); `sgdt` needs no feature and is not affected by UMIP in ring 0. The GDT's page is mapped in the program's tables with separate tables (K94), as before.
2. **Every other way in** goes by the ring it came from (`isr_common`'s test of the saved CS): from ring 3 swap, from ring 0 not - right whatever the program's base is, as long as the CPU does not run past the test on a wrong guess. An `lfence` now follows the choice on both ways (as Linux's FENCE_SWAPGS_USER_ENTRY/KERNEL_ENTRY, the SWAPGS variant of Spectre v1): a CPU that guessed the test wrong would otherwise load through the other GS base - since FSGSBASE, one the program chose - before the guess is undone. `syscall`'s entry swaps unconditionally: no guess there.
3. **The switch's own `swapgs` pair** (to read or write the inactive base) is two instructions in ring 0 with the program's base in GS_BASE: only an NMI or #DB can come there (interrupts are off), and their ways in now compare with the block (1).
4. **A #MC or a double fault** take the NMI's way in now (after the security review, below): neither is held back, so either may come in the entry code with the program's GS. #MC has a stack of its own (IST 3), so it never pushes onto a program's RSP.

### Hibernation's CR4

A hibernation's resume ran on with the restoring boot's CR4, though the image's kernel holds its own flags for FSGSBASE (`fsgsbase_on`) and PCIDs (`PCID_ON`) - one boot told `fsgsbase=off` restoring an image that used it would fault on the first `rdfsbase`, and a PCID in the image's CR3 needs CR4.PCIDE. `hibernate_save` now keeps CR4 (`Context::cr4`, offset 192) and `context_resume` puts back its FSGSBASE and PCIDE bits (`CR4_KEPT`) before it loads the image's CR3 - setting PCIDE wants CR3's PCID 0, which the trampoline's and the S3 wake's tables have. The other bits the restoring boot sets the same way, as before. S3 already restored the whole of CR4 from `S3_CR4`.

### Measured

`B` = this branch (FSGSBASE on), `A` = the base, 1 CPU (the switch alone, no other CPU's wake in it):

| ns, median (range of 3 boots) | base | FSGSBASE | B/A |
|---|---|---|---|
| schedbench yield (2 threads of one program) | 474 (442-646) | 442 (406-484) | 0.93 |
| schedbench yield, a vector register changed | 476 (443-620) | 441 (417-599) | 0.93 |
| schedbench handoff | 2002 (1821-2670) | 2020 (1851-2710) | 1.01 |
| schedbench pipe round trip | 4920 (4543-5533) | 4746 (4567-4892) | 0.96 |
| ipcbench round trip, two programs | 4515 (4399-4905) | 4703 (4545-11004) | 1.04 |
| ipcbench round trip, two threads | 3262 (3148-4588) | 3096 (2844-4482) | 0.95 |
| ipcbench channel_call to channel_reply_receive | 5537 (4805-5980) | 4726 (4660-9408) | 0.85 |
| ipcbench in registers, both ways | 3320 (3195-3347) | 3541 (3181-6807) | 1.07 |

**Reading it.** A yield between two threads of one program is the cleanest case - two switches, each changing FS's base, nothing else - and it is about 30 ns (7%) less, every boot's yields at or under the base's: one `wrmsr` (serializing, and under two hypervisors) replaced by `rdfsbase`/`wrfsbase`, less the new `swapgs` pair. The round trips between programs move by as much either way between boots (their ranges overlap): the `wrmsr` was a small part of them. Their cost is elsewhere - IBPB between programs is on here (the boot says "guesses dropped between programs: yes (IBPB)"), several hundred ns a switch, out of this item.

## The choice's reads of other queues: measured, nothing to build

sched-31 asked first how often the look at the other queues finds something. A throw-away probe (never committed) counted, per CPU, in `choose`: the choices, those with another CPU's queue in `queued`, those where a better thread was seen elsewhere, those that took it, and the cycles of the look; `schedbench all N`, `ipcbench all` and `schedbench split N`, KVM, `-cpu host`:

| CPU | choices | another queue waiting | a better one seen | taken from it | cycles of the look, mean over all choices |
|---|---|---|---|---|---|
| 2 CPUs: 0 | 2,097,152 | 26,044 (1.2%) | 17,298 | 15,617 | 89 |
| 2 CPUs: 1 | 163,840 | 21,316 (13%) | 15,181 | 13,551 | 236 |
| 4 CPUs: 0 | 163,840 | 16,940 (10%) | 13,810 | 12,335 | 277 |
| 4 CPUs: 1 | 65,536 | 7,986 (12%) | 6,595 | 5,642 | 368 |
| 4 CPUs: 2 | 65,536 | 7,020 (11%) | 5,656 | 4,890 | 356 |
| 4 CPUs: 3 | 65,536 | 7,121 (11%) | 6,025 | 5,303 | 298 |

(The cycles include the probe's own atomic adds and two `rdtsc`, ~60-90 cycles.)

**Reading it.** In 87-99% of choices no other queue has anything, and the look is one load of `queued` - already the one-word summary sched-31 had in mind (K258 put it there). When another queue has something, the look takes from it in 60-75% of cases (a thread more important than this CPU's own: the global order working), and a better one is seen in 70-85%. A summary that says "nothing better anywhere" could skip only the remaining ~25-40% of the 1-13% - and to say it for fair threads it must compare deadlines, that is read the keys it was meant to save. The cost that grows with CPUs (sched-31's 384 → 480 cycles) is the take itself - another CPU's lock, its queue, the thread's record - which is the migration the global order exists for. So no design change is made: a cheaper summary would trade exactness for a saving the numbers do not show. What would change the picture is giving up the global order for fair threads (each CPU choosing from its own queue, with periodic balancing, as Linux does) - a scheduler design decision for the user, not a K252 detail.

## PCIDs: what is there, and what is left (decided: wait for real hardware)

### What is there

On a CPU with CPUID 1 ECX bit 17 the kernel sets CR4.PCIDE at boot (`mmu::enable_tags`); the other CPUs copy CR4.

- **Tags.** Each process's `Space` takes a tag from a global pool of 255 (`spaces::FREE`, under an `IrqLock`) and gives it back when the process ends, or early for an exec's stub (`release`). Past 255 live processes a new one gets tag 0: correct, but forgotten at every switch, as the kernel's own tables are.
- **A switch** (`threads.rs` → `spaces::enter` → `mmu::activate_space`) loads CR3 with the tag and bit 63 (keep), unless this CPU's record for the tag (`RECORDS[cpu][tag]`: the space's never-reused id and its generation) is not this space at its current generation; then without bit 63, which drops that PCID's entries.
- **Unmap and protect.** `tlb::shootdown` moves the space's generation (SeqCst), then interrupts only the CPUs running the tables now; each `invlpg`s (32 pages or fewer) or reloads CR3. A CPU that ran the process before and runs something else now is not interrupted: its record no longer matches, so it drops the tag when it next runs the process. The switch writes `active_root` (SeqCst) before it reads the generation; the shootdown moves the generation before it reads `active_root`: one of the two sees the other.
- **The kernel's own pages** (K85): `shootdown_kernel` toggles CR4.PGE on every CPU, which drops every PCID's entries, global ones too.
- **Separate tables (K94, CPUs that leak).** The user-mode table runs under the tag with bit 11 set; global pages are off. A local `invlpg` reaches only the kernel-side PCID, so it sets `user_flush`, and the way out loads the user CR3 without bit 63 - dropping the whole user-side PCID.
- **Without PCIDs** (`tags_on()` false): CR3 loads as before, every switch forgets.
- **Resume.** S3 restores CR4 (`S3_CR4`). Every resume toggles CR4.PGE, dropping all PCIDs' entries; the restored `RECORDS` may then say "kept" for a tag whose entries are gone, which costs a refill, never a stale entry. Hibernation's CR4.PCIDE: now put back from the image (above).

### What PCIDs buy here now

The same kernel, `-cpu host` against `-cpu host,-pcid` (the boot then says "no PCIDs on this CPU: every switch forgets"), 1 CPU, three pairs:

| ns, median (range) | PCIDs on | PCIDs off | off/on |
|---|---|---|---|
| ipcbench round trip, two programs | 4345 (4183-4532) | 4334 (4293-4722) | 1.00 |
| ipcbench channel_call to channel_reply_receive | 4198 (4180-4474) | 4506 (4352-4573) | 1.07 |
| ipcbench in registers, both ways | 3064 (3053-3252) | 3090 (3088-3493) | 1.01 |
| schedbench yield | 399 (394-409) | 405 (396-582) | 1.02 |
| schedbench pipe round trip | 4370 (4304-4442) | 4702 (4309-5958) | 1.08 |

Within the boot-to-boot spread but for one IPC case: the benchmarks touch a few pages, which a flushed TLB refills quickly, and this CPU needs no separate tables (the case where PCIDs matter most: two CR3 loads per system call). That is the ceiling for everything left below on this PC.

### The design for what is left

**Decided after review:** items 1 and 2 are not built now. They wait for numbers from real hardware, since on this PC PCIDs themselves are within the spread (above). Item 3, `pcid=off`, is built here (below, "After the security review"). The design is kept for when they are built.

1. **The 255-tag pool → per-CPU tags (x86 only; the riskiest part).** As Linux's `TLB_NR_DYN_ASIDS`:
   - each CPU keeps a small table of `SLOTS` entries (proposed 32; Linux has 6): (space id, generation, last used). PCID = slot + 1 for the kernel side, | bit 11 for the user side with separate tables;
   - at a switch to a space: its slot if this CPU has one - loaded with bit 63 if the generation matches, without if not; if it has none, the least recently used slot is taken and loaded without bit 63, dropping its old owner's entries;
   - no global lock at process creation and exit, no limit on processes, nothing to give back when a process ends: a dead space's slot ages out, and its id is never reused, so it never matches again. `spaces::free_tags` and the self-test's "every TLB tag given back" stay for AArch64 and RISC-V;
   - the shootdown, the generation and their SeqCst pair stay exactly as they are; on another CPU's shootdown nothing new: a CPU not running the space drops its slot's entries at its next switch to it, because the generation moved;
   - AArch64 and RISC-V keep the global pool: their invalidations are broadcast per ASID (`tlbi ... is`, SBI RFENCE), which per-CPU numbers would break. So `Space::tag` stays theirs, and x86 asks `spaces::enter_x86(cpu, space) -> (pcid, forget)`;
   - the claim to check in review: a PCID's entries on a CPU belong to the space its slot names, at that slot's recorded generation or an earlier one; every reuse of a slot and every generation mismatch loads without bit 63 first; a shootdown that did not interrupt this CPU moved the generation before this CPU could read the old one;
   - the risk: a CPU alternating among more than `SLOTS` processes forgets more often than today (up to 255 kept). The boot's kept/forgot counts (`spaces::kept`, `forgot`) show it.
2. **INVPCID with separate tables.** Where CPUID 7 EBX bit 10 says so, `mmu::flush(page)` also invalidates that address in the user-side PCID (`invpcid` type 0) instead of setting `user_flush` - today every single-page unmap drops the whole user side at the next return to the program. Only for CPUs that leak (separate tables on); this PC is not one. Without INVPCID: as today.
3. **`pcid=off`**, to test the fallback on a CPU that has PCIDs (until now only `-cpu ...,-pcid` reached it). Built here.
4. **Hibernation's CR4.PCIDE:** done here (above).
5. **The stress test, built here and run on the code as it is** (`tlbstress64-test`): it must pass before and after 1 and 2, with and without PCIDs, on 2 and 4 CPUs.

## After the security review

An independent security review of the branch found no exploitable GS or FS bug, and asked for six changes, made in a second kernel commit:

1. **`lfence` after the NMI's and #DB's conditional `swapgs`** (CVE-2019-1125's class, as Linux's FENCE_SWAPGS_KERNEL_ENTRY): one at the point where both ways join, in `nmi_entry` (label 3) and in `debug_entry`'s held-back path (label 4). Since a program can choose its GS base, a wrong guess there could load through an address it chose.
2. **#MC and #DF by the NMI's way** (`paranoid_entry`, idt.rs): their stubs push the vector and jump to the NMI's body. In ring 0 it decides by the CPU block in the GDT, not by the saved CS, loads the kernel's GS and tables for the handler, and puts back exactly what it found before `iretq`. #DF already had an IST stack (the NMI's). #MC gets its own, IST 3 (`MACHINE_CHECK_IST`): 16 KiB under #DB's part of the same stack. The boot CPU's stack grew from 32 to 48 KiB; the other CPUs' are 60 KiB kernel stacks. A #MC from user mode moves to the thread's own stack, as a #DB does, because it may end the thread.
3. **A hibernation image needs what its kernel turned on.** The image's header now carries `cpu_needs` (FSGSBASE, PCIDs: `kernel64::hibernate::cpu`), in the high 16 bits of the word with the text's length. Only the kernel reads that word, and the count of resume words is sealed into the image's file format, so no format changed. Before the point of no return, `restore` compares it with CPUID (`arch::hibernate::cpu_offers`) and refuses an image that needs more: "[hibernate] not restored: the image's kernel used FSGSBASE PCIDs, which this CPU does not have - this boot goes on". This is the same way out as an image of another CPU count. `hibernate-test.sh` gained `REFUSE_CPU`: the image made on `max` and the resume tried on `qemu64`.
4. **exec:** the new program runs on a new thread made at `prepare`, whose GS base (`user_gs`) is 0 and whose FS pointer is its own; the switch writes both. So exec already reset them, as Linux does. Now a boot shows it: vector sets a GS base in the kernel's half, execs itself, and the new image reads 0 ("vector: exec: the GS base 0 after an exec"). vector-test.sh now runs it as `with programs vector`: started by its bare name, a program has no files, so libc's exec found nothing to run (ENOENT for both `execv` and `execvp`, the first try of this check).
5. **PCIDs:** decided as above. `pcid=off` on the command line keeps them off on a CPU that has them ("[memory] PCIDs off (pcid=off): ..."). `TLBSTRESS_OPTIONS=pcid=off make tlbstress64-test` boots the stress test with it, from a menu on a copy of the ISO, as cpuoff64-test does.
6. **GS base equal to the CPU's own block** (the equality edge): not reachable from a program. The kernel is placed by KASLR, and the other CPUs' blocks are on the heap, so a program cannot know its block's address without a leak, which would itself be a bug. The host tests cover it: `debug_entry(BLOCK, BLOCK, BLOCK, ...)` is the kernel's GS, with no swap, with and without the program's tables.

## The stress test: tlbstress

`kernel64/scripts/tlbstress.c`, `tlbstress-test.sh`, `make tlbstress64-test` (also in `test64`). Six processes, each a mapper thread and three readers, and four processes that only yield, on 4 CPUs (`TLBSTRESS_CPUS`). Round by round the mapper takes the page away (the slot NULL), waits until every reader has parked, unmaps its decoy and its page, maps both again - the page most often at the address just given up (the count is checked: at least half) - writes marks in the decoy first and the round's number in the page, and hands the page out. Parked readers yield (now and then sleep), so when the page goes their CPU is most often running a hog or another process; back, they read the page, and a translation kept from before the unmap shows the old frame - the decoy's or the last round's number - not this round's.

The first version (readers sleeping, no decoy) passed with the generation check broken on purpose: a halt under the nested hypervisor may drop the TLB, and a frame handed out again to the same address gave the right number through a stale translation. With the hogs (switches without halts) and the decoy it fails with the check broken: on 4 CPUs (`-cpu host`) in both boots of that kernel, once at round 2 (`tlbstress: STALE: round 2, reader 2 read 1/fffffffffffffffe`, three readers) and once at round 661 (one read in 9000 rounds); a 2-CPU boot of it passed. So it catches the mistake it is for, not every time on every count of CPUs. The kernel as it is: 28 boots, 0 stale reads - 12 on `-cpu host`, 12 on `host,-pcid`, 4 on `host,-fsgsbase`, 4 CPUs each.

## Bugs

1. **Mine, FS's cache.** The first FS load skipped `wrfsbase` when a per-CPU record of FS's base already matched. THREAD_POINTER after the program's own `wrfsbase` would then have been skipped and left the program's value. Found reading the diff before the first boot. Fix: FS is compared with `rdfsbase`, never with a record; only GS keeps a record, whose argument is above.
2. **Mine, the stress test could not fail.** Evidence: with `spaces::enter` comparing only the space's id (the generation ignored - the case PCIDs make dangerous), `tlbstress64-test` passed twice, 0 stale reads. Cause: readers parked by sleeping, so their CPU halted - and a halt under WSL2's Hyper-V and KVM may drop the guest's TLB; and with nothing taken between the unmap and the new map, the frame came back to the same address, so a stale translation read the right number. Fix: hogs that only yield (switches between address spaces without halts), readers that mostly yield, and a decoy page mapped and written between, so the page's old frame is never its new one. Proof: the same broken kernel now fails on round 2 (above); the real one passes (Tests).
3. **Mine, a hibernation's resume read its context before its tables.** Evidence: `TAAJ_CPU=max TAAJ_ACCEL=kvm make hibernate64-test` and the same on QEMU's usual CPU: "FAIL: the image's kernel did not go on", the restoring boot's log ending at "[hibernate] restoring 24215 pages: this boot ends here". Cause: the CR4 merge read `[rsi + 192]` before `mov cr3, rdi`; on a hibernation's resume `rsi` is the image kernel's HIBERNATE_CONTEXT, which the trampoline's tables do not map - a page fault with no IDT that works. S3's wake passed, its context being mapped there. Fix: the image's tables are loaded first with PCID 0 (which setting PCIDE wants), the context read and CR4 merged under them, then the image's CR3 as saved. Proof: both hibernate64-test runs pass (Tests).
4. **The canonical check.** The first `canonical_or_0` took 48 bits as canonical always; with five levels (K205) a program's base above 2^47 would have read back as 0 after a switch. Found in review; it now takes 57 bits where CR4.LA57 is set (`enable_fsgsbase`).

## Tests

- **Host:** the kernel's library tests (`cargo test --lib --target x86_64-unknown-linux-gnu`): 1331 passed, 3 ignored. New: `hwdebug::a_program_gs_in_the_kernels_half_is_still_the_programs`; the two old `debug_entry` tests through the new signature, and a block of 0 refused even where a GS base of 0 would match it.
- **Hand mutations** (each alone, then restored):
  - host, `debug_entry`: the old "kernel's half" rule; no check for a missing block; KERNEL_GS_BASE compared first; "neither is the block" taken as a swap; the tables loaded without IN_ENTRY - each caught by the host tests (5 of 5);
  - kernel, by `vector64-test` on `-cpu host`: the leaving thread's GS base not kept; `load_user_gs` never writing; `save_thread_pointer` returning None with FSGSBASE on; the canonical check back to `< USER_END` - each caught by vector.c's bases phase (4 of 4: e.g. "thread 5 round 151: GS 0x0, not 0xffff800000005000");
  - kernel, the generation ignored in `spaces::enter`: caught by `tlbstress64-test` (after Bugs, 2).
- **Boots** (KVM, on the last kernel - TheKernel 15a71034), all passed:
  - `smp64-test` on QEMU's usual CPU and on `TAAJ_CPU=host`; `boot64-test` on both (on `host` the boot says "[cpu] FSGSBASE on" and heldback "... a GS base in the kernel's half - still here, the GS base kept"); `quickboot64-test`;
  - `vector64-test` on the usual CPU (`vector: FSGSBASE off (AT_HWCAP2 0x0)`), `VECTOR_CPU=host`, and every model of bugfix-3-1-sk's list: `max` XSAVES, `max,xsaves=off,xsaveopt=off` XSAVEC, `max,xsaves=off,xsaveopt=off,xsavec=off` XSAVE, `max,xsaves=off` XSAVEOPT; and `max,fsgsbase=off` ("[cpu] FSGSBASE: not on this CPU; FS's base by wrmsr");
  - `hibernate64-test` with `TAAJ_CPU=max` and on the usual CPU; `suspend64-test` with `TAAJ_CPU=host` and on the usual CPU;
  - `tlbstress64-test`: the 28 boots above, a 2-CPU boot on `host`, and one on the usual CPU (no PCIDs);
  - `aarch64-test`; the kernels for AArch64, RISC-V and LoongArch built with no warnings. i686's (`make kernel-i686`) does not build: 18 errors, none in code this branch changed (`FpArea::new`, `devices::offer`'s arguments, AArch64's watchdog compiled in) - another lane's.
- **After the security review** (the second kernel commit; KVM), all passed:
  - host: 1332 passed, 3 ignored; new `hibernate::what_the_cpu_needs_rides_with_the_texts_length`. `ends::each_old_order_breaks_one_rule` failed once under load and passed alone: it needs a race to show in 2000 tries, and nothing here touches it;
  - hand mutants, host: `lacking` always 0, and `cpu_needs` not written into the header word - both caught; on a boot, the refusal itself (`REFUSE_CPU`); and vector's exec check turned round (`gs == 0` taken as the base coming through): vector64-test failed with "the exec check failed" (vector-test.sh checks that line first, after the re-review);
  - `REFUSE_CPU=qemu64 TAAJ_CPU=max make hibernate64-test`: "[hibernate] not restored: the image's kernel used FSGSBASE PCIDs, which this CPU does not have - this boot goes on", then the shell went on; `hibernate64-test` on `max` and on the usual CPU; `suspend64-test` on `host` and on the usual CPU;
  - `vector64-test` on `VECTOR_CPU=host` ("vector: exec: the GS base 0 after an exec (0xffff800000007000 before)"), on the usual CPU, and the models `max` XSAVES, XSAVEC, XSAVE, XSAVEOPT, `max,fsgsbase=off`;
  - `TLBSTRESS_OPTIONS=pcid=off TAAJ_CPU=host make tlbstress64-test` ("the TLB stress (PCIDs off by pcid=off, 4 CPUs) ... no stale read"); `tlbstress64-test` on `host` with 4 and 2 CPUs;
  - `fault64-double-test`, `fault64-stack-test`, `fault64-thread-stack-test` (a double fault, now by the NMI's way in, still reported);
  - `smp64-test` and `boot64-test`, each on the usual CPU and on `host` (heldback's kernel-half GS line); `aarch64-test`; `quickboot64-test`.
- **What no boot here reaches:** the NMI/#DB way in with a program's kernel-half GS base. `heldback` now sets one before its `mov ss; syscall` where FSGSBASE is on, and passes - but under this nested KVM the #DB is not held back into the kernel at all ("0 debug exceptions dropped in the kernel's entry"), so the decision is covered by the host tests only. On a PC it is reached.

## What is left for K252

- **PCIDs:** items 1 and 2 of the design above (per-CPU tags, INVPCID), once real hardware has numbers.
- **From k252-wake-2's list, not this branch's:** the requeue's offer, the interrupt's entry; and IBPB between programs, which this host's boots run (several hundred ns a switch between programs).
- **The choice's reads of other queues:** nothing, unless the user wants the global order given up for fair threads.
- **A quiet host:** every number above moved by more between boots than most of the changes; the real PC (K1-K4) is where to measure next.

## Testing note

- Host: `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`.
- Boots: `TAAJ_ACCEL=kvm TAAJ_CPU=host make tlbstress64-test vector64-test boot64-test` (the boot says `[cpu] FSGSBASE on`; vector's "bases" line; heldback's "GS base in the kernel's half" line); `make vector64-test` on QEMU's usual CPU says `vector: FSGSBASE off (AT_HWCAP2 0x0)`; `TAAJ_CPU=max TAAJ_ACCEL=kvm make hibernate64-test`, `TAAJ_CPU=host make suspend64-test` (CR4 back after the resume).
- To compare kernels: the A/B method above, `-cpu host`, second passes, interleaved boots, under the perf lock.
- A hand mutant put back by `mv` of a copy keeps the copy's older time: cargo then does not build again, and the next boots run the mutant. One run of the boot list here did (its one stale read above was the mutant's); every boot in Tests was run again on a kernel built after the last source change. `touch` the file put back.
- The machine check's way in is not reached by any boot: no fault here raises a #MC. QEMU's monitor can inject one (`mce`), not tried.
- Reviewed: the security review's six points, each checked in the second commit's diff (both `lfence`s at the join; the three stubs' frames the same as the NMI's: vector at [rsp], CS at [rsp + 24], RIP at [rsp + 136] after the pushes; the IST slot's range inside the mapped stack on every CPU; the header word's mask both ways). Before that: the whole diff of both repositories read before each commit - the switch's FS/GS (each place a base is read or written, with interrupts off), the NMI/#DB stubs against `debug_entry`'s flags and the GDT offset, `isr_common`'s two fenced ways, hibernation's save and resume offsets, tlbstress's park protocol (no reader holds the page while it goes). Found there: Bugs 1 and 4; Bugs 2 and 3 by the boots.
