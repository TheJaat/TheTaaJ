# The shared zero page, and a TLB that survives a switch

*Journal entry #273 · K92 and K71, in one branch (`memory-5`), stacked on `memory-4`. Written on TheJat-WSL/ci. K92 is Era 16's; K71 is Era 13's.*

## Why

- **K92.** Reserved memory got a fresh, zeroed frame on its first touch, even when that touch was a read. A program that reads before it writes was charged for memory that held nothing: a big array checked before it is filled, a sparse table, `calloc`'s promise of zeros. Every such page is the same page of zeros.
- **K71.** A switch to another process made the CPU forget every translation it remembered: on x86, writing CR3 does that; on AArch64, `activate` said `tlbi vmalle1`. Each switch back then paid a walk of the page tables for every page touched again. A request and its reply between two programs is two switches. On top of that, every shootdown made the CPUs it interrupted forget all they held of the process, even when one page was taken out.

## What it is

### K92: the shared zero page

- One frame of zeros, made at boot and never freed.
- A **read** of reserved memory never written maps that frame there, **read-only, not owned, not charged**.
- The **first write** to such a page, by the program or by the kernel's own copy into it (a `read()` into the buffer), gives the page a zeroed frame of its own, charged as before. Every CPU is then told to forget the zero page there.
- `mprotect` keeps a zero page read-only whatever the access: a write still faults and gets its frame. `munmap` and `madvise(DONTNEED)` take it out and free nothing.
- A write fault still fills a whole 2 MiB window with one big page (K91) when it can. A read fault fills one zero page, which also keeps that window from becoming a big page later.

### K71: tags for address spaces

- Each process is given a **tag** while it lives: a **PCID** on x86 (when the CPU has them; CPUID 1, ECX bit 17), an **ASID** on AArch64. There is a pool of 255 tags, and a process gives its tag back when it ends. Tag 0 is the kernel's own tables, and any process's past the 255th, which is forgotten at every switch as before.
- A switch to a process loads its tables **with its tag, forgetting nothing**, unless what this CPU holds under the tag is not this process's as it is now.
- **On x86, a shootdown forgets only the pages taken out**: page by page (`invlpg`) up to 32, all of the process's past that.
- `qemu-boot.sh` takes **`TAAJ_CPU`**: `TAAJ_CPU=max make smp64-test` boots on a CPU that has PCIDs. QEMU's own CPU model, which every PC test uses, has none, so those tests run the old path.

## How it works

### K92

`fill`, the page fault's work, now asks what kind of access it was:

- a **read** of a page with nothing there maps `mm::zero_frame()` with the reservation's flags minus OWNED and WRITABLE;
- a **write** where the page is mapped read-only although the memory is writable is the zero page being written, and `written_at_last` puts a fresh zeroed frame in its place, charged.

Replacing a mapped frame is new. Before K92, a fault only ever added a page. Another thread of the process may be reading the zero page there on another CPU, so `fill` says so (`shoot`), and its callers send a shootdown once they have let the locks go. The kernel's own writes (`with_user_pages`) do the same, after the copy.

The debugger's write into a zero page gives the program its own copy (`memory-2`'s `own_copy`), owned but still read-only. A later write by the program finds an owned read-only page in writable memory, and `written_at_last` only makes it writable.

### K71

`spaces.rs` keeps the pool and, per CPU, a record for each tag: which address space it last ran under the tag, and at which generation. Each `Space` has an id that is never used twice. The switch (threads.rs):

```rust
let (tag, forget) = crate::spaces::enter(cpu, p.space());
unsafe { mmu::activate_space(root, tag, forget) };
```

`forget` is true when the record is not (this space, its generation now):

- **x86**: CR3 = root | PCID, with bit 63 set unless `forget`. With bit 63 clear, the CPU forgets that PCID's entries.
- **AArch64**: TTBR0 = root | ASID << 48 in one write, then `tlbi aside1` if `forget`.

The kernel's own tables load with tag 0, forgetting only tag 0's entries.

Two things can make a CPU's entries under a tag stale:

1. **The tag passed to another process.** The record names the old space's id, so the next switch forgets. On AArch64, a tag given back is also forgotten on every CPU at once (`tlbi aside1is`).
2. **On x86, pages taken out while a CPU was running another process.** A shootdown only interrupts the CPUs running the tables now; before K71, the others had forgotten everything when they switched away. Now `shootdown` moves the space to a new generation before it reads which CPUs run it. A switch marks the CPU as running the tables before it reads the generation, and both are SeqCst. So either the shootdown sees the CPU and interrupts it, or the CPU sees the new generation and forgets.

AArch64 needs no generation: every page taken out is forgotten by `tlbi vaae1is`, on every CPU and for every ASID.

The shootdown's pages: each CPU has a range of pages asked of it since it last looked, merged under a small lock. The interrupt takes the range and forgets it page by page, or the whole PCID past 32 pages.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| K92: big pages | A read fault maps the zero page (4 KiB); a write fault may still make a big page | A read-only 2 MiB page of zeros: a second shared frame, 2 MiB of it, and a split on the first write |
| K92: where the write is seen | `fill`, for both the program's write and the kernel's | A pre-pass like K87's `copy_on_write`: it would take the locks twice for every write a system call makes |
| K71: tags | A global pool of 255, one per live process | Per-CPU tags handed out at switch time, as Linux does on x86: fewer tags needed, but AArch64 may share a TLB between CPUs, where per-CPU numbering is wrong. One scheme for both |
| K71: the pool runs out | Tag 0: forgotten at every switch, as before | Taking tags back from running processes: it needs every CPU told, for a case of 255 live programs |
| K71: what a CPU records | (space id, generation) per tag | The root's address: a dead process's root can be a new one's, with the old entries still under the tag |
| K71: shootdown's pages | Up to 32 page by page, else the whole PCID | Always page by page: a big `munmap` would be thousands of `invlpg`s with interrupts off |

## Bugs met

- **`pages.c`'s first zero page check failed.** It compared what the program held after the `munmap` with what it held before it read the 16 MiB, but opening the file in between grew libc's heap. The check now counts from just before the `munmap`: the three written pages come back, and nothing for the zero page.

## How I checked it

- **Host:** the kernel library's tests: 274 pass.
- **`pages.c`** gained the zero page checks:
  - 16 MiB read before written is zeros and costs page tables only;
  - a write gives its page alone a frame, and its neighbours still read zeros;
  - a page of zeros made read-only refuses a write, and made writable again takes one;
  - `read()` into a page of zeros works, and charges the frame;
  - `munmap` gives back exactly the three written pages;
  - a new mapping still reads zeros.

  `pages: 91 checks, all passed` on both CPUs.
- **The boot's selftest**: every tag comes back after the user programs' two rounds, and a line counts the switches that kept the TLB and those that forgot. With PCIDs, about a third of the selftest's switches kept the TLB (4 to 16 kept, 14 to 20 forgot, over the boots of each test); without them, `0 switches kept ... (no PCIDs on this CPU: every switch forgets)`. AArch64 always has ASIDs: 15 kept, 14 forgot.
- **Boot tests by hand**, all with QEMU's own CPU (no PCIDs) and again on `-cpu max` (PCIDs), the two trees at once:
  - QEMU's own CPU: `boot64-test`, `aarch64-test`, `smp64-test`, `kill64-test`, `fuzz64-test`, `aarch64-fuzz-test`, `debug64-test`, `pages64-test`, `aarch64-pages-test`, `pipe64-test`, `handles64-test`, `ipcbench64-test`, `bigmem64-test`, `aarch64-bigmem-test`: all passed.
  - `TAAJ_CPU=max`: `boot64-test`, `smp64-test` (20 CPUs, each with its own records), `kill64-test`, `fuzz64-test`, `debug64-test`, `pages64-test`, `pipe64-test`, `handles64-test`, `ipcbench64-test`: all passed, every boot saying `[memory] PCIDs on`.
- **`ipcbench`**, with and without PCIDs on the same CPU model (`TAAJ_CPU=max` and `max,pcid=off`), alone on the machine, twice each. Medians of a round trip of 16 bytes:

  | | 1 CPU, two programs | 1 CPU, two threads | 2 CPUs, two programs |
  |---|---|---|---|
  | PCIDs | 2692, 2689 ns | 2466, 2495 ns | 21908, 21637 ns |
  | No PCIDs | 2756, 2802 ns | 2565, 2437 ns | 22097, 21789 ns |

  With PCIDs, a round trip between two programs on one CPU is about 3% faster. Between two threads of one program there is no switch of tables, and no difference. On two CPUs the 22 us is waking a thread on the other CPU, as entry `ipc-1` found. `ipcbench` touches a few pages per round trip, so there is little for the TLB to keep. A program that touches more between switches gains more. A first run of the two trees at once, on two different CPU models, was too noisy to compare, which is why these runs were made alone.
- The full `make test64` is for the night.

## Not done

- **16-bit ASIDs** on the AArch64 CPUs that have them: 255 tags are plenty for now.
- **PCIDs in the tests by default**: they boot QEMU's own CPU model. `TAAJ_CPU=max` is there to ask for them.
- **The shared zero page for memory objects** (`memory_create`): their frames are all made at once, before any read.

## What I learned

Both items made a page fault or a switch do less, and both needed a new reason to forget a translation. K92 replaces a mapped page for the first time. K71 lets a CPU keep translations of tables it is not running. The second was the harder to see: a shootdown that only interrupts the CPUs running the tables was right only because every other CPU had already forgotten everything.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| (the boot) | `[selftest] spaces: every TLB tag given back; N switches kept what the TLB held, M forgot it` - with ` (no PCIDs on this CPU: every switch forgets)` on QEMU's own CPU |
| (the boot, `make run64 TAAJ_CPU=max`) | `[memory] PCIDs on: a switch between programs keeps what the TLB remembers of each` |
| `with programs pages` | `pages: 91 checks, all passed` |

Automated: `make pages64-test`, `TAAJ_CPU=max make smp64-test`, `make test64`.
