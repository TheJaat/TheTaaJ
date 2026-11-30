# Memory objects up to 4 GiB, and a program's data copied only when written

*Journal entry #NNN · K93 and K87, in one branch (`memory-4`), stacked on `memory-3`. Written on TheJat-WSL/ci. Both are Era 16's.*

## Why

- **K93.** A memory object could be at most 512 MiB. Era 8's model weights are 1 to 3 GiB, and they need to be one object, shared between the file service and the program that reads them. Before `memory-3` a bigger object would also have been slow: a frame at a time, mapped a 4 KiB page at a time. With the buddy allocator and 2 MiB pages it need not be.
- **K87.** `memory-2` shared a program's code with its sealed file, but its data was still copied whole at load. Most of a program's data is never written: tables, strings, the parts of `.data` a run does not touch. Copying it all is memory and time spent for nothing.

## What it is

### K93: objects up to 4 GiB

- `MEMORY_MAX` is **4 GiB** (512 MiB before). `memory_create` refuses one byte more with `InvalidArgument`.
- An object is made **2 MiB at a time** from buddy blocks while there are any, and from single frames after that.
- `memory_map` puts an object of 2 MiB or more **on a 2 MiB boundary**. Plain memory is mapped with a **2 MiB page** wherever 512 of its frames are side by side, and 4 KiB pages elsewhere. Device and DMA memory keep 4 KiB pages: their caching may differ page by page.
- `Regions::allocate_aligned` finds address space on a boundary.

### K87: a program's data, copied when written

- At load, a page of a **writable** segment of a sealed image is shared too, read-only, when all of it is the file's bytes (as `memory-2` did for read-only pages). The process records the ranges it shared this way.
- **The first write** to one faults. The fault sees the page in those ranges, gives the program a copy of its own, writable, and the write runs again.
- **The kernel's own writes** into such a page (a `read()` into `.data`, say) copy it first, before taking its locks, so the program sees no difference.
- A page that has zero-fill in it, or that is not on a page boundary in the file, is copied at load as before.

## How it works

On both CPUs, a write to a present, read-only page was always a protection fault that killed the program. Now the fault handlers (x86 `idt.rs`, AArch64 `vectors.rs`) pass a write fault on a present page to `fault_in` too. `fault_in` asks `copy_on_write` first:

```rust
fn copy_on_write(process: &Process, address: u64) -> Option<Fault> {
    if !process.cow.iter().any(|range| range.contains(&address)) {
        return None;                              // not ours: a real fault
    }
    let page = address & !(PAGE_SIZE - 1);
    let copied = {
        let mut tables = process.tables.lock();
        let translation = tables.translate(page)?;
        if translation.flags.contains(Flags::WRITABLE) {
            return Some(Fault::Filled);           // another thread copied it
        }
        if translation.flags.contains(Flags::OWNED) { return None; }
        process.own_copy(tables, page, translation.physical, translation.flags | Flags::WRITABLE)
    };
    // the tables' lock is let go before every CPU is told
    ...
}
```

The copy is `memory-2`'s `own_copy`, the debugger's: a fresh frame, the page copied into it, mapped in its place with OWNED. The file's frame stays the object's.

`with_user_pages` (every copy between the kernel and a program) runs `copy_on_write` over the pages it will write before it takes any lock. The TLB shootdown that follows a copy is sent with the process's locks let go: another CPU may be spinning on them with its interrupts off.

K93's object is still a list of its frames, one a page, but they now come 512 at a time from buddy blocks. `map_memory` walks the list: where 512 frames side by side start on a 2 MiB boundary, at a 2 MiB boundary of the mapping, they become one big page; the rest are 4 KiB pages.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| K93: the largest object | 4 GiB | No limit but the process's memory limit: the object keeps a word per page, 8 MiB of kernel heap at 4 GiB, and 4 GiB is above every model Era 8 names |
| K93: big pages for objects | Plain memory, where frames run side by side | Every object: a device's registers and DMA memory are mapped with their own caching |
| K87: what is copied on write | A program's data pages from its sealed file | Child objects (K87's row also names them) and private file mappings (`MAP_PRIVATE`): they need an object that points at its parent's pages, and a fault that looks there. A new item, below |
| K87: where the shared ranges are kept | A list in the process, a range per segment | A bit in the page-table entry: there is a spare one on each CPU, but the ranges are few and the list is simpler to read |
| K87: the kernel writing into a shared page | Copy first, before any lock | Have the kernel's copy fault and handle it: the kernel's copies run with locks held |

## Bugs met

- **`pages64-test` counted one check too many.** The test counts the calls of `check()` in `pages.c` to know how many checks to expect. The copy-on-write check wrote its file and, if the write failed, called `check(0, ...)`. That call runs only on failure, but it was counted, so the program said "82 checks, all passed" and the test wanted 83. That error path now counts its failure without calling `check()`.

## How I checked it

- **`bigobj`** (new, in `bigmem64-test` and `aarch64-bigmem-test`): a 1.5 GiB object made, mapped writable and read-only on 2 MiB boundaries, a word written in every page and read back, and one byte past `MEMORY_MAX` refused. `bigobj: 1536 MiB made in 134 ms, mapped in 627 us, on 2 MiB boundaries` on the PC (KVM); 453 ms and 1550 us on AArch64, emulated.
- **`pages.c`** gained a child that is started from its sealed file and writes into its data, both itself and through `read()`. Each written page costs it one page and holds what was written: `pages: cow: a written page of the file's data cost 4 KiB; every byte as written`. `pages: 82 checks, all passed` on both CPUs.
- **Boot tests by hand, all passed** (in parallel): `boot64-test`, `smp64-test`, `kill64-test`, `debug64-test`, `fuzz64-test`, `aarch64-fuzz-test`, `aarch64-test`, `pages64-test`, `aarch64-pages-test`, `bigmem64-test`, `aarch64-bigmem-test`. The pages tests and `aarch64-test` passed after the fix above and `memory-3`'s fix, which this branch merges.
- The full `make test64` is for the night.

## Not done

- **Copy-on-write objects** (a child object over its parent's pages) and **private file mappings**: K?-cowobjects, in the `memory` lane.
- **Objects over 4 GiB.**
- **Paging an object in from its file** (the weights read as they are touched): K88's pager.

## What I learned

Neither item needed new machinery. K93 was a bigger number once `memory-3` had blocks and big pages to give. K87 was `memory-2`'s debugger copy, called from one more place. What took the care was where that place is: a fault on a page that is present, which until now could only be fatal.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `with programs pages` | `pages: cow: a written page of the file's data cost 4 KiB; every byte as written` and `pages: 82 checks, all passed` |

Automated: `make bigmem64-test` (`bigobj: all passed`), `make pages64-test`, `make test64`.
