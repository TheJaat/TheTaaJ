# map-limit-1: a program's page tables counted against it, its mappings bounded, and a helper that cannot outlive its starter (K299, K300)

*Journal entry · MaK-WSL, 2027-01-01. On main (fab70a843; TheKernel dfa23ac3). TheKernel: abi (MAPPINGS_MAX, PROCESS_LIFELINE, init::ENDS_WITH_ASKER), kernel64 (account.rs, paging.rs, protections.rs, regions.rs, process.rs, ipc.rs, syscall.rs, programs.rs, selftest/user.rs). TheTaaJ: user (lib.rs, start.rs, init.rs, the new mapflood.rs and tether.rs).*

## Why

pdf-1's design review sandboxes a PDF renderer as a process with **no grants**, and found two gaps in the kernel.

**Gap 1 (HIGH): mappings had no limit, and page tables were not counted.** MEMORY_MAP records a region in the process's list (the kernel's heap) and makes the page tables that map it (frames). Neither was counted against the process:
- account.rs said so: "Not counted: page tables and the kernel's own bookkeeping, which are small beside these".
- The only brake was `mm::with_share`'s half-reserve gate, which stops a call only when the *machine* is nearly out of memory.

So any process holding one memory object could map it again and again, and use up the machine's memory for nothing. It can always make that object: MEMORY_CREATE needs no grant. Mapped private (K201), a plain object is mapped in 4 KiB pages, one table per 2 MiB, so a 16 MiB object costs eight tables (32 KiB) per mapping.

**Verified before the fix** (main's kernel, x86_64 under KVM, 2 CPUs, 511 MiB). `mapflood` is a new program the self-test starts with no handle at all. It lowers its limit to 64 MiB, makes a 16 MiB object and maps it private 4096 times:

```
mapflood: 4096 mappings of a 16 MiB object, then None; its account 16428 KiB at the start, 16456 KiB after, its limit 65536 KiB
[selftest] mappings: mapflood exited Some(2); the machine's free memory fell by 147924 KiB while it ran, its account said at most 16460 KiB; nothing leaked
```

- It was never refused.
- The machine lost 144 MiB, and the program's account grew by 28 KiB.
- Only its self-imposed 4096 stopped it: with more mappings it would have taken the machine down to the gate's reserve. memd then ends the program with the biggest account, which was not this one.

The region records have a second, worse end. The list is a `Vec` in the kernel's 256 MiB heap:
- grown past what the heap has, `Vec::insert` panics the kernel;
- MEMORY_PROTECT's ranges (`Protections::changed`) are a second unbounded list per reservation, rebuilt with `Vec::with_capacity` at every change: one page in every two of many reservations made read-only fills the heap the same way.

**Gap 2 (MEDIUM): nothing ends a process when its starter dies.** A compromised renderer runs on after pdfview ends. init starts nearly every program, so the kernel has no notion of "the starter" to watch.

## Design

### Gap 1: count the tables, bound the records

Two costs, two answers. Linux does the same for both: it charges page tables to the memory cgroup, and limits VMAs by `vm.max_map_count`.

**1. Page tables are the process's own memory: charged, exactly.**
- `PageTables` counts the frames of tables it makes (`made`, in `next_table` and `split`), and `take_made` hands the count over.
- Every use of a process's tables goes through `Process::tables()`, whose guard, when let go (still under the lock), adds what was made to `own_pages` and charges it to the account with `charge_forced`.
- Tables are freed only when the process's tables are destroyed (unmapping leaves an empty table behind, for the next mapping there). `own_pages` is already given back exactly then (`Drop`, the exec reap), so the charge lives exactly as long as the frames.
- The charge is *forced*: a table is made deep inside a mapping or a fault, and refusing it there would leave the work half done.
- So the refusals come before the work:
  - **MEMORY_MAP** holds the most the mapping's tables can take (`mapping_tables`, already computed for the gate) against the account first, and is refused with OutOfMemory, nothing taken, if that passes the limit;
  - **a paged object's fault** (whose tables are made at the touch, not the map) ends a process already past its limit, as a touch of reserved memory at its limit does;
  - reserved memory, copy-on-write copies and loads already charge their pages first, and are refused at the limit.
- A process goes past its limit by at most what one call or one fault makes (a few tables). Then everything else it asks for is refused.
- Nothing is freed at unmap. The tables stay charged until the end, as they stay allocated. Mapping again reuses them (first fit from the same base), so 10,000 map-and-unmap cycles add nothing (the self-test checks this).

**2. The records are the kernel's heap: bounded per process, and by the heap's share.**
- `abi::MAPPINGS_MAX` (65,536 - the measurements below say how far that is above the busiest program) bounds a process's **regions** (mappings, reservations, late images, regions still leaving) plus its reservations' **protection ranges**.
- It is checked before every region is made (`Process::room_for_region`: MEMORY_MAP, MEMORY_RESERVE, op::ALLOCATE, PROCESS_MAP_IMAGE, AArch64's port pages).
- It is also checked in MEMORY_PROTECT. `Protections::set_within` builds the new list apart, with `try_reserve`, and commits it only if it stays within the room left. So a change that would split more past the cap, or find no heap, is refused with OutOfMemory and changes nothing (Linux's mprotect gives ENOMEM past max_map_count too).
- The regions' list grows only through `mm::with_heap_share`, which keeps the last quarter of the heap for every other call (k85-half-1's rule). `Regions::allocate_aligned` asks `try_reserve` too, so no growth can panic the kernel.
- At the cap a process's records are about 65,536 x 72 bytes (4.5 MiB) of heap. What many processes at the cap together can take is bounded by the heap share, not by the cap (see Not done).

**Changes that are coming, and how the count holds.**
- *FROZEN.* `abi::access::FROZEN` (mail 713, for JSC; on no branch yet) will narrow whole pages of the main image's writable segments, one way. Those pages are the image's, not a reservation's, so they are not in `pieces` today. Whatever record FROZEN keeps, each split it makes must be counted in the same place as MEMORY_PROTECT's:
  - given only the room left (`MAPPINGS_MAX - records`),
  - added to `pieces` under the mappings' lock,
  - taken back out when the region goes.
  Otherwise a program could split its image past the cap. This branch uses neither the FROZEN bit nor MEMORY_RESERVE's coming flags.
- *memattach-pager-1's rule* (TheKernel e8a5b149: `pager_in`, WRITE plus PAGER on FILE objects, for MEMORY_SUPPLY and MEMORY_ATTACH) is untouched here. This branch changes neither path.

### Gap 2: a lifeline, a handle whose closing ends the process

The capability-style answer, as Fuchsia's job killed when its last handle closes, or Windows' KILL_ON_JOB_CLOSE:
- **PROCESS_LIFELINE(process)**, call 119 (118 is held on webkit-libc-1), makes a new kind of handle, `Object::Lifeline`:
  - it needs KILL on the process handle, so whoever could end the process anyway may tie its life to a handle, and gains nothing else;
  - it has TRANSFER only (no DUPLICATE), so there is one holder;
  - dropped, it kills the process (as PROCESS_KILL does, following an exec): closed by its holder, closed with every other handle when the holder ends (exited, killed, crashed), or buried unread in a message;
  - "crashed" needs nothing of its own: a crashed process's handles are closed like any other's.
- **Opt-in:** nothing changes for a process nobody made a lifeline of.
- **No gap between start and tie (`abi::init::ENDS_WITH_ASKER`):** a flag bit (13) of init's Run. init makes the lifeline right after the spawn and before it answers, and sends "ok" with two handles.
  - If the asker is gone before it reads the answer, the lifeline is buried with the channel, and the program ended.
  - Only with a reply channel of the asker's own (REPLY), never with EXEC.
- **The Rust API:**
  - `taaj::start::start_tied(name, arguments, given) -> Tied { process, lifeline }`;
  - `taaj::lifeline(process)` for a program holding a launcher itself.

Why not in init alone (init watching the asker): init starts the program but does not know the asker's process - it knows a channel. And a kernel object covers the direct spawners (launcher holders) as well.

## Measured: how many records the busiest programs hold

**How.** A temporary kernel line (in no commit) printed, as each process ended, the most records it had held at once (regions plus protection ranges, `records_peak`), when that was 16 or more. It ran in every boot of the Tests (x86_64 under KVM).

**Cap: MAPPINGS_MAX = 65,536** (Linux's vm.max_map_count is 65,530), against these peaks:

| Program (boot) | Most records | Cap / peak |
|---|---|---|
| memuser (memmanager64: grab, back; one reservation a MiB) | 139 | 471x |
| bigmem (bigmem64) | 62 | 1057x |
| llvm-tblgen on 28 .td files (llvm64) | 28 | 2340x |
| clib (boot64's serial boot) | 17 | 3855x |
| escape (escape64) | 16 | 4096x |
| clang and lld: 78 programs run, C compiled, linked (clang64) | under 16 each | over 4096x |
| llc, llvm-mc (llvm64); jit64's programs; the pages, heapswap, swap, kill, raceescape programs | under 16 each | over 4096x |
| osmesa-test (mesa64) | not measured: it never ended in this tree (below) | - |
| mapflood (its own flood) | 1,530 | - |

**Why no smaller cap.**
- The busiest real program is memuser (memmanager64's programs peaked at 51, 98, 102, 124 and 139), whose count grows with its memory: one region a MiB.
- A program that reserves memory a MiB at a time, as memuser does, reaches 65,536 at 64 GiB - Linux's own limit in the same place.
- A cap near the measured peaks (say 1,000) would refuse such a program at 1 GiB.
- What the cap costs: 65,536 records are about 4.5 MiB of the kernel's heap for one process. The list grows only from the heap's share, so a process at the cap cannot take the heap's last quarter.
- The work under the mappings' lock grows with the count (Not done). Measured peaks are far from where that matters.
- rustc64, llvmpipe64 and Mesa were not measured (Not done: must pass before merge).

## What changed

**TheKernel, abi**
- `MAPPINGS_MAX` - the most regions plus protection ranges a process may have.
- `call::PROCESS_LIFELINE` (119).
- `init::ENDS_WITH_ASKER` (Run flag bit 13) and `Run::ends_with_asker`, with a test that it is a bit of its own.

**TheKernel, kernel64**
- `paging.rs`:
  - `PageTables::made` counts the frames of every table made (`next_table`, `split`), and `take_made` hands them over. The root and K94's shadow are not in it: not counted, one or two frames a process, bounded by K103's count of processes.
  - `has_leaf_table` says whether a page would go into a table that is there already.
- `account.rs`:
  - `charge_forced` charges past the limit, for memory taken where a refusal would leave work half done.
  - `over` says whether an account is past its limit.
  - A host test of both.
- `process.rs`:
  - **Tables.** `Process::tables()` returns a guard that charges, when let go, whatever tables were made under it (to `own_pages` and the account). Every use of a process's tables goes through it, except the two teardowns.
  - **MEMORY_MAP.** `map_memory` holds `mapping_tables` against the account first.
  - **Touches.** `tables_refused` refuses a touch that would make tables in a process past its limit: the zero page read in `fill`, and a paged object's page in `paged_fault`.
  - **Records.** `room_for_region` checks before every region is made (MEMORY_MAP, MEMORY_RESERVE, op::ALLOCATE, PROCESS_MAP_IMAGE, port pages). It refuses at `MAPPINGS_MAX`, says so once, keeps the peak, and grows the list from the heap's share.
  - **MEMORY_PROTECT.** `protect_memory` gives the protection list only the room left, from the heap's share, and counts the ranges in `pieces`. `unmap_memory_of` takes them back out.
  - **Lifelines.** `Lifeline` kills its process when dropped, and says so unless the process had ended already.
- `protections.rs`: `set_within` builds the new list apart, with `try_reserve`, and commits it only within the room given. Refused, nothing changes. `set` is `set_within` with no bound. A host test.
- `regions.rs`:
  - `allocate_aligned` reserves before inserting, so it never panics for heap.
  - `growth` and `grow` let the caller grow the list from the heap's share.
  - A host test.
- `ipc.rs`:
  - `Object::Lifeline`.
  - `lifeline`: KILL on a process handle, TRANSFER only, refused before it is made if the table is full, so it is never dropped under the table's lock.
- `syscall.rs`: PROCESS_LIFELINE is dispatched. It and MEMORY_PROTECT are listed as calls that allocate.
- `programs.rs`, `selftest/user.rs`: `mapflood` and `tether`, and the self-tests `mappings` and `lifelines`.

**TheTaaJ**
- `user/src/lib.rs`: `taaj::lifeline`.
- `user/src/start.rs`:
  - `start_tied` / `Tied`.
  - `ask_init` asks for ENDS_WITH_ASKER when tied. It takes exactly two handles on a tied "ok" and one on any other. Anything else is closed, and a process that came with the wrong count is killed.
- `user/src/bin/init.rs`: ENDS_WITH_ASKER is accepted only with the asker's own reply channel and never with EXEC. The lifeline is made before the answer, and the program is ended if it cannot be made or sent.
- New programs:
  - `user/src/bin/mapflood.rs` - the flood, the refusal, the charge, and 10,000 map/unmap cycles;
  - `user/src/bin/tether.rs` - a starter tied to one of its two children.

## Not done

**What a process with no grant can still take (K301).** The review's adversarial round looked for every other way a process holding nothing could use up the kernel's memory, or end it, once mappings are bounded. Bounded already:
- handles (HANDLES_MAX, 1024);
- threads and their kernel stacks (THREADS_MAX, 64);
- the signal queue (`put` answers Full);
- alarms (one per process);
- futex waiters (by threads);
- memory objects (their pages charged; 4 GiB each);
- paged objects (their lists charged, `lists_cost`);
- late images (IMAGES_MAX, 32);
- channels (4096 an account).

Not bounded:
- **Scheduling groups in a chain** (sched.rs `Group.parent`, no depth limit). SCHED_GROUP_CREATE needs no grant (a parent of 0, or any group handle with no rights, ipc.rs ~2254). `create(g); close(g); g = n` a few thousand times, holding one handle, then closing it, drops the chain recursively and overflows the 60 KiB kernel stack. **Ends the machine.**
- **Composed memory objects in a chain** (memory_object.rs `compose`, ~1366). A composed object is sealed, owned and not paged, so it is accepted as a piece of the next. Each is kept by the next's `parts` and dropped recursively, the same overflow. Composed objects carry no account, so a long chain also fills the heap, and an infallible `Arc::new` then panics. **Ends the machine.**
- **Port bindings** (ipc.rs ~4811, ~4863). Ports are counted as channels (4096), but each may hold BINDINGS_MAX (4096) keys, and each binding pushes a `Watch` (infallible) on the channel end watched. That is about 4 million per process, well past the heap.
- **Queued messages** (ipc.rs ~779). MessageBytes charges a message's bytes only, so an empty one costs nothing. Channels nested in each other's queues reach about 262,000 queued messages (some 80-90 MiB of heap) per process, and handles in flight are outside HANDLES_MAX.
- **PROCESS_NOTIFY** (process.rs `notify_on_end`). One entry per call, no bound and no dedupe. It needs a process handle, which a process with no grant has none of, but any program holding a child's can grow the list without end.

The first two should come first. K301 holds all five.

**This change's own limits:**
- **Interrupts off for O(MAPPINGS_MAX) work.** The regions list is a sorted Vec:
  - an insert moves the tail (up to 65,536 x 72 bytes);
  - MEMORY_PROTECT copies and sorts a reservation's ranges;
  - first fit scans the list;
  - all of it under the mappings' IrqLock.
  A process at the cap makes each of its own calls slow, and holds interrupts off on its CPU for milliseconds (more under TCG). A tree is the cure. Until then the cap's value bounds it (see Measured).
- **Many processes at the cap.** 65,536 records is about 4.5 MiB of heap per process. Fifty such processes would fill the 256 MiB heap, but every growth asks the heap's share, so the last quarter stays for other calls: they are refused, not the machine. An account-wide count (as K103's) would bound them by the account instead.
- **Tables are kept until the end.** An unmapped range's empty tables are not freed, and stay charged. A process that maps a great span once keeps paying for its tables. This is as before (only now counted). Freeing empty tables at unmap is a change of its own.
- **Aligned reservations (mail 713).** MEMORY_RESERVE's coming flags ask for an alignment (bits 8-15, log2), up to 64 GiB for JSC's cage. Aligning costs the area, not tables, and nothing is charged until touched. But each 2 MiB window touched makes a table (4 KiB, charged), and a 64 GiB cage touched everywhere sparsely costs up to 32,768 tables (128 MiB) plus their upper levels. JSC's account limit must allow for that. A process past its limit is refused the next table (`tables_refused`), never the kernel. The records count one region per reservation, whatever its alignment.
- **A lifeline ends one process.** What the tied process started itself runs on, as a process kill does today. A tied helper with no grant cannot start anything, so pdfview's case is covered. A whole tree would need a job object.
- **exec lets its lifelines go.** A program that execs closes every handle it does not pass on, so its tied children end, as its other handles end. A lifeline of itself ends its next self.
- **mesa64-test fails in this tree with the base kernel too, so Mesa was not measured.** osmesa-test drew its first frame with the host's hash. Then the machine ran short of memory, evicting clean pages again and again ("memory short", 4,096 pages at a time), and "ok" never came; glspin never started. It failed the same way three times on this branch's kernel, with nothing refused: a temporary print on every refusal of map-limit-1's (in no commit) printed only mapflood's. It failed the same way once more on the base kernel (TheKernel dfa23ac3), with this tree's programs. So the cause is not this branch's kernel. It may be this tree's Mesa build (softpipe only, built here for this test) or the programs around it. Not looked into further. **mesa64-test must pass before merge**, in the full test.
- **Not measured: rustc on TheTaaJ (rustc64-test) and LLVM's JIT (llvmpipe64-test, llvm-jit64).** Each needs an hour or two of build (rustc64, llvm-jit64) that did not fit in this day's shared machine. Both are **must-pass before merge**: the full test runs them, and they are the programs most likely to hold many mappings (rustc's arenas, the JIT's code pages, each made read-and-run by MEMORY_PROTECT). If either fails at MAPPINGS_MAX, the log says so once ("a mapping refused - it holds 65536 regions and protection ranges").
- **libc.** posix_spawn has no way to ask for a tie yet (`posix_spawnattr_setflags` with a TheTaaJ flag and a lifeline kept in libc's child table). No C program needs it today.
- **init's own crash** between the spawn and the lifeline leaves that one child untied. init's end is the system's end anyway.

## Bugs

**1. Reads of reserved memory made tables past the limit (review, before any boot).**
- *Evidence.* The first version checked the limit before MEMORY_MAP and before a paged object's touch only. The independent review found the third way tables are made: a read of reserved memory never written maps the shared zero page (`fill`, K92). It charges no frame, so it met no refusal, though it can make tables. A process with no grant could reserve 64 GiB (RESERVE_MAX) again and again and read a byte every 2 MiB, making a table (4 KiB) a read, charged but never refused.
- *Cause.* The design assumed every table-making path already charged a page first. The zero page and a paged object's pages are charged to nobody here.
- *Fix.* `tables_refused`, in both places: a touch in a process past its limit that would have to make a table (`PageTables::has_leaf_table` false) is OverLimit. The paged fault's first check (any touch, past the limit) is narrowed to the same rule, as the review also asked. A touch into a table that is there costs nothing and goes on.
- *Proof.* mapflood's third phase (added for the review's second round, which found the first proof covered MEMORY_MAP only): reservations of 64 GiB read by the kernel a byte every 2 MiB, refused with OutOfMemory within a few tables of the limit (Tests). A system call's paged page past the limit now fails the call with OutOfMemory too (it was passed over, and failed later as BadAddress).

**2. heapcheck's exact count of a filled page (boot 1).**
- *Evidence.* `panic: ... heapcheck.rs:92: the two pages the kernel filled were counted, left: 3637248, right: 3633152`. One page more than two.
- *Cause.* The two pages a receive filled in a new reservation took a page table to map, now counted.
- *Fix.* heapcheck expects the two pages plus at most one table a level (a whole number of pages, at most five), and the same tables still counted after the unmap. Tables are kept until the end.
- *Proof.* Boot 3 (Tests).

**3. mapflood's 10,000 cycles grew by one table (boot 2).**
- *Evidence.* `10000 mappings of a page made and unmapped: 65508 KiB before, 65512 KiB after`.
- *Cause.* The first cycle's mapping went to an address with no table left by the floods. Its table is kept and serves every cycle after. One table, not one a cycle: a leak would have been 10,000.
- *Fix.* The count starts after one cycle.
- *Proof.* Boot 3.

**4. tether never knew its mode (boot 4).**
- *Evidence.* `[tether] FAILED (14): no such mode ""`, then the self-test's panic "its children were not both started". In "killed" the self-test had killed tether before it got that far, so the first run seemed to pass.
- *Cause.* The self-test sent the mode as bare bytes. A program's arguments are words each ended by a zero (`abi::arguments::decode`), so there was no word.
- *Fix.* The mode is sent with its zero.
- *Then (boot 5).* "killed" passed, with the refusals. "crashed" panicked the self-test the same way: tether crashed as soon as "loose" was started, and its lifeline ended "tied" before the self-test (looking once a tick) had seen it. That was the lifeline working, too fast for the test. tether now waits 50 ticks before it crashes.
- *Proof.* Boot 6 (Tests).

**5. pages64-test: a big page split cost a table (the test boots).**
- *Evidence.* `pages: failed: writable again; nothing more counted` and then `16 MiB less counted`: 2 of 119 checks.
- *Cause.* One page of a 2 MiB page made read-only splits the 2 MiB page into a table of 4 KiB pages (K91). That table is now counted, and kept. The second check failed only because its starting count came before the table.
- *Fix.* pages.c allows the split at most one table, and counts on from there.
- *Proof.* pages64-test again (Tests).

**6. aarch64-test: mapflood outlasted the emulated boots, and bigger pages share tables.**
- *Evidence.*
  - 19 of aarch64-test's boots "did not finish". Each log ends at `mapflood: 1529 mappings of a 16 MiB object, then Some(OutOfMemory)`.
  - pages-16k and pages-64k: `mapflood exited with code 2`, not refused in 4096 mappings. Its most records: 4097.
- *Cause.*
  - A private mapping of a 16 MiB object writes 4096 entries, and unmapping it takes them back out. 1529 of them, twice, is some 12 million entries. Under KVM that is a second; under QEMU's emulation (every AArch64 and RISC-V boot) it is longer than a boot is given.
  - With pages of 16 or 64 KiB one table reaches 32 or 512 MiB, so neighbouring mappings share tables. The flood's tables are counted (the self-test's comparison of the machine's memory with the account held) but do not reach the limit within 4096.
  - The kernel was right both times. The test was wrong.
- *Fix.* mapflood maps a 2 MiB object (512 entries a mapping) under a limit 4 MiB above what it holds, about 1000 mappings, twelve times less work. Only with pages of 4 KiB must it be refused within TRIES; elsewhere any refusal must be OutOfMemory. Its reads step a table's reach (a page of 8-byte entries, each a page), not 2 MiB.
- *Proof.* aarch64-test and riscv64-test again (Tests).

**7. riscv64-test's sv39 boot: a page refused after the flood.**
- *Evidence.* `mapflood: FAIL: a page could not be mapped: OutOfMemory` (exit 8). Its account was 65,524 KiB of 65,536 after the flood was unmapped.
- *Cause.* The flood's tables are kept, and still counted, after it is unmapped. MEMORY_MAP holds the most a mapping's tables can need before it maps, and on Sv39 that is more than the 12 KiB left. This is the refusal the design wants. The test ran its cycles in a full account.
- *Fix.* mapflood's 10,000 cycles run first, with room; the flood and the reads after.
- *Proof.* riscv64-test again (Tests).

8. **abi's own test and lanes-check failed on this branch** (found on 2027-01-02, when mak-hand-1 merged it). *Evidence:* `cd kernel/abi && cargo test` - "a call numbered 119 exists: raise call::LAST to it"; `tools/lanes-check.py` - "K299/K300/K301 is open and in no lane". *Cause:* PROCESS_LIFELINE (119) was added without raising `call::LAST`, which only that test reads (no dispatch uses it, so the boots passed); the rows were added to era-16 but not to a lane. *Fix:* `call::LAST = PROCESS_LIFELINE`; K299-K301 in the `sched` lane. *Proof:* abi's tests pass (166); lanes-check passes.

## Tests

**Host** (kernel64, `cargo test --lib` for the host, under the build lock):
- the protections, regions, account and paging tests: 128 passed, 1 ignored;
- among them the new ones:
  - `a_forced_charge_goes_past_the_limit_and_says_so`;
  - `a_change_past_the_room_is_refused_and_changes_nothing`;
  - `the_list_says_when_it_must_grow`;
- abi's `ends_with_asker_is_a_bit_of_its_own`.

**Self-tests** (every test boot runs them; boot 6 is the final one, x86_64 under KVM, 2 CPUs):
- `mappings` - mapflood, twice, with no handle, its limit 64 MiB:
  - refused with OutOfMemory after 1529 mappings of 16 MiB, its account 65,504 KiB of 65,536;
  - the machine's free memory fell by 65,604 KiB while it ran, against 65,552 KiB its account said. Before the fix it was 147,924 KiB against 16,460 (Why);
  - 10,000 maps and unmaps: its account 65,508 KiB before and after;
  - reads of reserved memory a byte every 2 MiB: refused with OutOfMemory after 80 (and 62) windows, its account 65,540 KiB - one table past its limit;
  - unused frames the same after a second run: nothing leaked.
- `lifelines` - tether, three times:
  - killed: "tied" ended (STOPPED), "loose" ran on until the test ended it;
  - crashed (a write to address 0, logged by logd as a crash report): the same;
  - closed by tether itself: tied STOPPED, loose still running after 10 ticks;
  - the refusals: without KILL (AccessDenied), of a channel (WrongType), of no handle (InvalidHandle), a copy of the lifeline (AccessDenied).

**Self-tests with mapflood as it now is** (boot 7, after bugs 6 and 7; x86_64 under KVM):
- 10,000 mappings of a page made and unmapped: its account 76 KiB before and after;
- 1014 mappings of a 2 MiB object, then OutOfMemory: its account 6,208 KiB of its 6,220;
- reads: 9 windows, then OutOfMemory at 6,224 KiB (one table past);
- the machine's free memory fell by 6,288 KiB while it ran, its account said at most 6,224;
- both runs the same, nothing leaked; lifelines as before.

**Boots** (this branch, x86_64 under KVM; the boot slots of 2027-01-01):
- passed: boot64-test (smp64-test with it), bigmem64-test, heapswap64-test, swap64-test, swaplimit64-test, escape64-test, raceescape64-test, kill64-test, jit64-test;
- pages64-test failed 2 of 119 checks: bug 5, fixed; its second run is below;
- memmanager64-test failed part three: "back" was ended at 97 MiB before it reached 100. This fails on main too (99 MiB at fab70a843). stack-batch-2 (b44189dfb, unmerged) lowers it to 64 MiB: "100 is nearly all one program can have on the test's 256 MiB machine". Not ported here. Parts one and two, and memd's choices, passed.
- pages64-test again, after bug 5: passed;
- llvm64-test and clang64-test: passed (the heavy programs' counts in Measured);
- mesa64-test: failed, and failed the same with the base kernel (Not done);
- riscv64-test, after bug 7: all passed, sv39 included;
- aarch64-test, after bug 6: all 37 boots ran to the end. The self-tests passed in each boot that runs them, pages-16k and pages-64k (both also at EL2 with GICv3) among them. The one failure was fault-stack, which fails on main too: the Image is over 16 MiB, so the stack's guard page is at 0xffffffff81000f80, past the check's pattern (TheKernel 380971ba, above).

## Testing note

- No test64 on this branch yet (the day's rule: none). Before merge, the full test must pass, and these parts above all, because every program's account now counts its page tables and every mapping is counted:
  - **the memory boots**, whose checks compare exact amounts: pages64, bigmem64, heapswap64, swap64, swaplimit64, memmanager64 (part three as main fails it: stack-batch-2's 64 MiB), and their AArch64 and RISC-V copies. A count that included no tables before may now be a page or two more. Fixed here: heapcheck, pages.c (bug 5).
  - **the programs that map the most:** llvm64, clang64, rustc64, mesa64, llvmpipe64, jit64, self-build. They are nowhere near the cap (Measured), but they now pay for their tables, so a program near its limit reaches it sooner.
  - **the services with limits of their own** (memd's choices, swapd, the file service's MAP cache): a smaller account left for pages.
  - **boot64, kill64, escape64, raceescape64:** the lifeline's kill on drop runs in every handle close.
  - **aarch64-test and riscv64-test:** the same code on other page-table formats (`has_leaf_table`). aarch64-test's fault boots fail on main (an Image over 16 MiB; stack-batch-2's TheKernel 380971ba fixes it, not ported here).
- The `[measure]` line (each ended process's most records, if 16 or more) was a temporary kernel change for the counts above. It is not in any commit.

**When merging with ipc-fast-2 (batch 2):** its `zero_page_read`, the first path of every read fault, makes page tables too. It must run `tables_refused` first, as `fill` does, or K299 is open again. Found by mak-hand-1's review on 2027-01-02, and fixed there in TheKernel e24402b2. Take that fix, and run this branch's self-test boot (mapflood's "reads refused one table past the limit") on the merged kernel.

**When merging with boot-fast-2 (TheJat-WSL's):** the self-test's programs mapflood and tether must be stored **unpacked** on the disk image. Packed, the kernel self-test reads them as ELF and panics with NotElf, failing boot64 and gui64. TheJat-WSL found this in its try-2 merge (mail 723).
