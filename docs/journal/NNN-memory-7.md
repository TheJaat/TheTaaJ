# Each CPU's own small blocks in the kernel heap, and private mappings copied on write

*Journal entry #NNN · K200 and K201, in one branch (`memory-7`), stacked on `ipc-6`. Written on TheJat-WSL/ci. K200 is Era 13's (K69's other half), K201 Era 16's (K87's other half).*

## Why

- **K200.** Every allocation in the kernel took the heap's one lock, on every CPU: a message's buffer, a handle table's entry, a thread's record. `memory-3` (K69) gave each CPU its own free frames; the heap was the half left.
- **K201.** `memory-4` (K87) copied a program's data pages only when written, but only those. A `MAP_PRIVATE` mapping of a file was still a copy of all of it, made at `mmap`, and the kernel had no way to map an object so that writes stay one process's own.

## What it is

### K200: each CPU's small blocks

- **Size classes.** An allocation of up to 512 bytes is made a power of two, 16 to 512 - its class - aligned to its size, so any block of a class serves any request of it (`heap::magazines`, host-tested).
- **Each CPU keeps up to 16 free blocks a class.** A small `alloc` takes one from its CPU's own stack, under that CPU's lock only. When the stack is empty it takes 8 from the heap at once, under the heap's lock.
- **A small `dealloc` keeps the block** on its CPU's stack; when that is full, half of them go back to the heap with it.
- **What the CPUs keep is free memory.** `heap_usage` does not count it as used: it adds up the CPUs' stacks when asked, one CPU at a time.
- **Giving the heap's tail back (K85) gives the CPUs' blocks back first**: one kept at the heap's end would hold its whole tail.

### K201: private mappings, copied when written

- **`memory_map(handle, PRIVATE)`** (`abi::memory_map`: `READ_ONLY`, `WRITABLE`, `PRIVATE`). It maps the object's pages read-only. The first write to a page, the program's or the kernel's on its behalf (a `read()` into it), gives this process a copy of its own, writable. The object, and every other mapping of it, never change.
  - It needs only READ: the object is never written. Sealed objects too.
  - Plain memory only: a copy of a device's page would not be the device's.
  - 4 KiB pages, each copied alone.
  - The copies are the process's (OWNED, counted against its limit), freed when the mapping goes or the process ends.
  - `taaj::memory_map_private`.
- **The fault** is K87's: `copy_on_write` now knows a page of a private mapping as well as a program's data page, and `with_user_pages` and K62's one copy make the copy before they take their locks, as for K87.
- **libc's `mmap` of a regular file with `MAP_PRIVATE`**, readable or readable and writable:
  - the file is read once into a new memory object, which is sealed and mapped private (or read-only, without `PROT_WRITE`);
  - a page the program writes is its own;
  - **a second private mapping** of the same file at the same place, unchanged since (its size and time), **shares the first's object**: no read, and no memory but for the pages written.

```
pages: private file mapping: the second cost 0 KiB, a written page 4 KiB
```

### The numbers

ipcbench (`ipcbench64-test`), alone on the machine, two runs each; median of a round trip of 16 bytes between two programs:

| Machine | `ipc-6` (before) | `memory-7` |
|---|---|---|
| PC, first | 4.6 µs, 4.6 µs | 4.5 µs, 4.5 µs |
| PC, second | 26.3 µs, 26.1 µs | 26.7 µs, 25.5 µs |
| AArch64 (emulated), first | 50.8 µs, 50.3 µs | 49.8 µs, 50.3 µs |

The same: since K62 a round trip allocates nothing in the kernel, so this path does not show the caches. The heap's lock is now taken a time in eight that a CPU runs out of a class, instead of at every allocation; the numbers here say only that the round trip did not get slower.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| K200: what a CPU keeps | Up to 16 blocks of each of 6 classes, to 512 bytes | Bigger blocks too: few, and they would hold whole pages away from the heap's tail |
| K200: a class's blocks | Aligned to their size | Any alignment: then a block could not serve every request of its class |
| K200: refill and spill | 8 at a time, half when full | One at a time: the heap's lock every time a CPU runs out, which is what was to be avoided |
| K200: blocks kept and the heap's tail | Every CPU's blocks given back before a trim | Leaving them: one block at the end keeps megabytes from the frames |
| K201: the form | A private mapping of an object | A child memory object, shareable: a write in one process would have to change every other process's mapping of the child - a reverse map the kernel does not have. Not done |
| K201: sharing a file's pages | Between private mappings in one program | Between programs: the file service would have to hand out one object per file - a pager's work (K88, `memory-8`) |
| K201: a private mapping's protection | Kept as mapped: mprotect to other fails, munmap of a part waits for the rest | Splitting an object's mapping: the kernel maps objects whole |

## Bugs met

- **AArch64 was 15% slower** (ipcbench's round trip, 58 µs against 50, twice). Every small allocation and free also changed one count of the bytes the CPUs kept, shared by all of them: an atomic every CPU wrote, which is what the caches were to do away with. The count is gone; `heap_usage` adds the stacks up instead.

- **The heap gave nothing back** (the self-test, every boot test): after a 4 MiB block was freed, the small blocks the CPUs kept lay past it, at the heap's end, so its tail was never free. Now a trim gives every CPU's blocks back first, and freeing any block bigger than a trim asks for one, wherever it lies.

## How I checked it

- **Host:** `heap`, 23 tests, among them the classes, a CPU's stack filled, taken, given half back. Coverage 99.1% (floor 99).
- **pages64-test and aarch64-pages-test**, new checks (K201):
  - a second private mapping of a file costs no pages (its object is shared);
  - a page written costs one page, the writer sees its write, the other mapping and the file do not, and the other way round;
  - a read-only private mapping faults on a write;
  - mprotect to other than it was mapped with: EACCES; to the same: done;
  - the file changed, a new mapping reads it again, the old ones keep what they had.
- **Boot tests, all passed:** boot64, smp64 (to 20 CPUs), pages64, fuzz64, aarch64, kill64, bigmem64, ipcbench64, conformance64, tcc64; unsafe-check.

## Not done

- **Child memory objects** (K201's first half as the item put it): an object over its parent's pages that several processes map and write. Private mappings do what `MAP_PRIVATE` needs.
- **Private file mappings shared between programs:** with a file's object from the file service (K88's pager).
- **munmap of part of a private file mapping**, and mprotect of one to other than it was mapped with.
- **The frames' and the heap's caches given back under pressure** (K86 tells services; the heap's are small: 16 KiB a CPU at most).

## What I learned

A per-CPU cache is easy; what it hides is not. The heap's own bookkeeping counted the CPUs' blocks as used, and its tail as busy. Both checks were right until blocks started living outside it.

## Testing note

Start: `make run64`

| Type | You should see |
|---|---|
| `with programs pages` | `pages: private file mapping: the second cost 0 KiB, a written page 4 KiB`, then `pages: N checks, all passed` |

Automated: `cargo test` in `heap/`, `make pages64-test`, `make aarch64-pages-test`, `make smp64-test`, `make test64`.
