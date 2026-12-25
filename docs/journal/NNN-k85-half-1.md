# K85's last part: a call that needs more than half the reserve at once (k85-half-1)

*Journal entry · TheJat-WSL, 2026-12-25. K85 (the kernel never panics for want of memory), the row's "Left: a path that needs more than half the reserve in one call". TheKernel: kernel64/src/memory/share.rs (new), mm.rs, memory_object.rs, process.rs (`map_memory` only), syscall.rs, scripts/bigmem-test.sh; TheTaaJ: user/src/bin/bigobj.rs, this entry.*

## Step 0: what was there

- **The row** (era-16.md): done in entry 268 (`memory-1`): the reserve, calls that allocate refused at half of it, the heap giving back, bigmem's run out of memory. Left: "a path that needs more than half the reserve in one call". Entry 268's own Limits: "a path that allocates more than half the reserve in one call would still find none. None is known."
- **Branches:** none for this part. `oom-stall-1` (merged) and `oom-stall-2` (unmerged, no code: a note on tick gaps) are about something else. Nothing to build on, nothing redone.
- **Not touched:** process.rs's page-fault fill path (fill, fill_big, fault_in*, copy_on_write, paged_fault) - another lane's. None of the paths found is there: a fault maps one page, at most three tables.

## What was found: four calls, each sized by the program

The gate (`syscall.rs`, entry 268) refuses a call that allocates once free frames are at or under half the reserve; one let through "finds what it needs in the other half". That is true of a channel or a thread. It is not true of these, whose kernel memory grows with a size the program picks:

| Call | Kernel memory in the one call | At its largest (4 GiB, MEMORY_MAX) |
|---|---|---|
| MEMORY_CREATE | the object's list of frames, 8 bytes a page, reserved before any frame | 8 MiB of heap |
| MEMORY_PAGED | the page list, 16 bytes a page (`Page` is an enum with an address), and 2 more for a swap object's STORE counts | 18 MiB of heap |
| MEMORY_COMPOSE | the composed list, 8 bytes a page; pieces may repeat one object, so 1024 pieces of a 4 MiB object ask for 8 MiB with 4 MiB of memory behind it | 8 MiB of heap |
| MEMORY_MAP | every page table of the mapping, made in the call: 4 KiB pages for a private mapping, a device's memory, or frames not in 2 MiB runs (a composed object) | 2054 tables, 8 MiB |

The reserve is a 32nd of what was free at boot, 1 to 64 MiB; on 512 MiB about 15 MiB, so half is 7.5 MiB, and on 192 MiB under 3 MiB. Each row can take more than the kept half by itself. A call on another CPU let through by the gate then finds nothing, and the kernel's allocations that cannot fail panic - what K85 rules out.

Two more things turned up on the way:

- **MEMORY_PAGED and MEMORY_COMPOSE were not in the gate's list** (`allocates`) at all: refused never, whatever was left.
- **The heap's own ceiling.** The kernel's heap is at most 256 MiB of addresses (`HEAP_MAX`), whatever the machine has. A paged object's list is charged to nobody (its pages are, as they come), so sixteen 4 GiB paged objects - 16 MiB of list each - fill the heap on a machine with frames to spare. The next allocation anywhere in the kernel then fails, and the frame-counting gate never sees it coming.

Other calls were checked and need nothing: messages are at most 16 KiB (MESSAGE_MAX), copies in are capped (k249-usercopy-1), PROCESS_LIST and the holders' lists are a few KiB, a program's loading takes its page tables as it takes its frames (a table per 512 frames, which stop at the reserve: at most free/512, under half the reserve's free/64), and reservations and stacks take tables on a fault, three at most.

## The change: big needs come only from above the kept half

**The rule** (`kernel64::memory::share`, host-tested):
- A call that needs at most `SMALL` frames at once (16, 64 KiB) goes on as before: that is what the kept half is for.
- A call that needs more may take it only from above the kept half: free frames, less what other such calls have promised and not yet given back, must be at least half the reserve plus its need (`fits`). Otherwise it is refused, OutOfMemory, before it has taken anything.
- A list made in one block on the heap must also leave a quarter of the heap's ceiling (64 MiB) for everything else (`heap_fits`).
- When memory is plentiful the frames come from what programs could have had, as before: a 4 GiB object on a 4 GiB machine is still made. Only when memory is short is the big call refused, and the kept half stays whole for the small calls the gate let through.

**Promises.** `mm::with_share(need, work)` and `mm::with_heap_share(bytes, work)` add the need to a counter (frames; heap bytes) before they look, and take it off when `work` is done. Two big calls on two CPUs each see the other's. One that has taken its frames and not yet given back its promise is counted twice: at worst a refusal too many, when memory is short - never a share too many. No lock is held around the work.

**The needs, worked out before the work:**
- a list: its bytes (`list_bytes::<T>(count)`), and its frames (`heap_frames`: its pages and one more). The heap grows by 1 MiB at a time, but a growth takes the frames there are and stops, so only the block itself must be found.
- a mapping (`mapping_tables`, in process.rs, outside the fault path): `table_frames(pages, leaves)` - one last-level table per 2 MiB window of pages mapped 4 KiB at a time, one per GiB above, and 2 more. A plain object's 2 MiB windows that `map_object` maps as one big page need none (`big_windows`, the same test `map_object` makes: 512 frames, the first on a 2 MiB boundary, in order). A paged object's leaves are its present pages. bigobj's 1.5 GiB object, all in 2 MiB runs, needs 5 tables: under SMALL, not counted.

**Where:** `MemoryObject::new`, `contiguous`, `pieces`, `paged` (both lists in one promise) and `composed` (memory_object.rs); `map_memory` (process.rs: the work moved to `map_object`, unchanged); MEMORY_PAGED and MEMORY_COMPOSE added to the gate.

## Decisions

| Question | Chosen | Not chosen, and why |
|---|---|---|
| Refuse or split | Refuse, before anything is taken (the row: "refuse or split as the design wants"; entry 268's gate refuses) | Splitting a list into pieces made as needed: a two-level page list for paged objects is a rewrite of memory_object.rs and paged.rs, in the middle of another lane's work on the fault path; it would bound one call's need but not the total |
| The bound | From above the kept half, whatever the size | A fixed per-call cap (say a quarter of the reserve): would refuse a 4 GiB object on a machine that has the memory, and bigobj's 1.5 GiB object on small reserves |
| Two calls at once | Promise counters, no lock | A lock around each big call: held across a heap allocation and the zeroing that follows; the counters are cheaper and can only err towards a refusal |
| The heap's ceiling | A quarter of HEAP_MAX kept | Charging paged objects' lists to the maker's account: the right thing for fairness between programs (see Left), but a change to what the account means |

## Bugs

1. **A call could take more than the kept half of the reserve by itself.**
   - **Evidence:** the table above; entry 268's Limits.
   - **Cause:** the gate looks once, before the call, at a fixed level; four calls then allocate in proportion to a size the caller chooses.
   - **Fix:** `share::fits` through `mm::with_share`/`with_heap_share` in each of them.
   - **Proof:** the host tests below; bigmem64-test passes (bigobj's 1.5 GiB object, mapped on 2 MiB boundaries, is still made).
2. **MEMORY_PAGED and MEMORY_COMPOSE were never refused by the gate.**
   - **Evidence:** `allocates` in syscall.rs listed MEMORY_CREATE and MEMORY_MAP but not these two, which make a Box, page lists and an Arc.
   - **Fix:** both added, with a comment.
3. **Sixteen 4 GiB paged objects filled the kernel's heap.**
   - **Evidence:** HEAP_MAX is 256 MiB; a 4 GiB paged object's list is 16 MiB, charged to no account.
   - **Fix:** `heap_fits`: a quarter of the ceiling kept.
   - **Proof:** `bigobj flood` (below): 11 objects made, the 12th refused for want of memory, the kernel serving meanwhile (a channel; a 1 MiB object mapped and written), one made again once they were let go.

## Tests

- **Host:** `cargo test --lib` in kernel/kernel64, `memory::share`: 7 tests (a little always fits; more only from above the half, to the frame; others' promises count, no underflow; a quarter of the heap kept, to the byte; a list's frames; page tables for 4 KiB and 2 MiB mappings; which windows can be big pages). The whole `memory::` set: 53 passed.
- **Hand mutants** (each run against the host tests): `fits` with `>` for `>=`, ignoring promises, ignoring the need; the SMALL bypass with `<`; `heap_fits` keeping no quarter; `table_frames` without its 2 spare tables, without its cap at the windows; `big_windows` without the alignment check; `heap_frames` without its extra page: **9 of 9 killed**. The kernel mutant to boot - `with_heap_share` running every list unchecked, which `bigobj flood` must catch - was not booted on this branch (the boot slots were full); it is the first thing to run with this branch.
- **Boots:** bigmem64-test passed with the change, with the new `bigobj flood` step: `bigobj: flood: 11 paged objects of 4 GiB made, the next refused: out of memory; the kernel served meanwhile: yes; one made again after they were let go: yes`. quickboot64-test passed.

## Left

- **Kernel memory charged to programs.** A paged object's list is kernel memory no account pays for, so one program can still take the heap down to its kept quarter, and other programs' big lists are refused until it lets go. Charging lists (and page tables) to the maker's account would make that its own limit's problem. The kernel does not run out either way.
- The heap grows by 1 MiB at a time; on the smallest machines (a reserve of 1 MiB, its half 512 KiB) one growth can take more than the half. It takes the frames there are and stops, so nothing fails; noted, not changed.

## The goals

The kernel never panics for want of memory, however large a request a program makes: a request the kernel cannot afford is refused before it takes anything, and what is kept for the others stays kept.

## Testing note

- `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu memory::share`.
- `make bigmem64-test`: its new `== flood ==` part (`bigobj flood`) must say "all passed"; the 1.5 GiB object part must still pass.
- `make quickboot64-test`, and any test that maps big objects (bigmem64, aarch64-bigmem if run).
- Automated: the night test's bigmem64-test.
