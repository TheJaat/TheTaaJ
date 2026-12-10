# libc.so's pages shared between different programs: an image composed of several sealed objects (spawn-5, K212)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-10. On `spawn-4` (itself on `shlib-2`): merge after them.*

## What was asked

The coordinator, after spawn-4: "libc.so shared between different programs (a start built from several sealed objects), measured."

## What was found

- Up to now, every program linked with libc.so had an image of its own: one sealed object, with all of libc.so's pages copied into it (`docs/shared-libraries.md` §3d).
  - spawn-4 lets the kernel map a sealed image's pages instead of copying them at each start. So two starts of **one** program share their frames.
  - But dchello and dclib were two objects, each about 1.2 MB, holding the same libc.
- Most of those pages are libc.so's file unchanged. With `-z now -Bsymbolic`, libc's code and read-only data have no relocations. Only the GOT and data that hold pointers are changed by the link.

## What was done

**The kernel: a composed memory object** (`MemoryObject::composed`, the system call `MEMORY_COMPOSE`, number 79).
- It is made of pieces, each "these pages of that object", in order. It holds the pieces' frames themselves, not copies.
- Every piece's object must be sealed plain memory (not paged, not a device's, not DMA). Then none of those frames can change.
- The composed object is sealed too. It holds every object it took frames from (`parts`), so **no frame is freed while it, or anything mapping it, lives**. It frees none itself, and nothing is charged for it: the frames stay counted to whoever made the pieces.
  - A program started from it gets its maker's limit, as from any object its maker made (`limited_by`, `process::load_limited`).
- At most 1024 pieces.
- **Its rights** (the coordinator's checklist, each enforced and tested):
  - **READ on every source.** The caller can only compose what it could map and read itself. A source handle without READ is refused with AccessDenied (`CapTable::get` in `ipc::memory_compose`), and so is one that is not a memory object (WrongType).
  - **Every source is sealed, plain memory.** It cannot be paged, a device's, or DMA memory. Otherwise the call is refused with InvalidArgument (`MemoryObject::composed`; the boot self-test tries an unsealed piece).
  - **The result is sealed from birth** (`writers` starts at SEALED). No handle can map it writable, and nobody can unseal it. Its frames are sealed objects' frames, so nobody else writes them either. Only a private copy-on-write mapping (K201) or a start's copy-on-write pages can change a page, and both change a copy, not the frame.
  - **It gives no more rights than the sources.** The new handle carries only the rights that **every** source handle carries, and never WRITE (`Rights::composed`, host test `a_composed_object_has_no_right_a_source_lacks_and_never_write`). A source handle without DUPLICATE or TRANSFER gives a composed handle that cannot be duplicated or passed on either.
  - TheTaaJ has no EXEC right: starting a program from a memory object needs READ (`spawn_image`), which composing already requires. So composing cannot make runnable what the caller could not already start.
- Nothing else in the kernel changes: `load_sealed` (J29) maps a composed image like any sealed one. With spawn-4, its unchanged pages are the pieces' own frames.
- A boot self-test (`selftest::composed`) checks four things:
  - the frames are the pieces' own;
  - unsealed, out-of-range and empty pieces are refused;
  - the result is sealed;
  - a frame stays while the composed object holds it, and is freed with its last holder.

**imaged: images made of libc.so's pages** (`imaged/share.rs`, `State::composed`).
- A library checked against its signed hash is now kept in a **sealed object of its own** (`Kept`), read through a read-only mapping of it.
  - These are the bytes it is linked from. Before, they were a copy on imaged's heap, so the memory is the same, not double.
  - It is unmapped and closed when the last holder lets it go. An image composed of its pages keeps the frames, because the kernel holds the object.
- **The linker** (`link.rs`) now places each library segment in the image at its own alignment, not only within a 4 KiB page: up to 64 KiB, the segment's `p_align`.
  - Then a page of the image is a page of the library's file whatever the machine's page size is (AArch64: 4, 16 or 64 KiB, K205).
  - The linker also says where each library segment came from (`Image::from_libraries`).
  - `link::VERSION` is now "imaged-link 2", so images kept by the old layout are never taken.
- **Which pages are shared** (`share::pages`): a page of the image is taken from the library only if **all its bytes are the library's file page**.
  - This is compared, not assumed. A page that a relocation changed, or that has bytes beyond a segment's edge, stays the image's own.
  - A page of nothing but zeroes (the gaps that alignment leaves) comes from one sealed zero object (64 KiB) that imaged keeps.
- **The image** is the image's own pages in a small sealed object, then composed: own pages, library pages and zero pages, in order, in runs (`share::runs`).
  - If composing fails, or nothing would be shared, the image is a sealed copy of it all, as before.
  - The image cache (shlib-2) counts an image by its own pages, because the library's are held once.
- The log line says what was shared: "..., 272 of 288 pages the libraries' own, 16 its own".

## The numbers (host, `share::tests::sharing_of_these`, today's builds)

x86_64 (4 KiB pages):

| Program | Image pages | libc.so's own (shared) | Zero | Its own | Pieces | Compare |
|---|---|---|---|---|---|---|
| dchello | 288 | 272 | 0 | 16 (64 KiB) | 9 | 85 us |
| dclib | 306 | 272 | 0 | 34 (136 KiB) | 9 | 74 us |

AArch64:

| Page size | Program | Image pages | Shared | Zero | Own | Pieces |
|---|---|---|---|---|---|---|
| 4 KiB | dchello | 359 | 285 | 57 | 17 (68 KiB) | 16 |
| 4 KiB | dclib | 377 | 285 | 54 | 38 (152 KiB) | 16 |
| 16 KiB | dchello | 90 | 69 | 12 | 9 (144 KiB) | 14 |
| 16 KiB | dclib | 95 | 69 | 11 | 15 (240 KiB) | 14 |
| 64 KiB | dchello | 23 | 16 | 0 | 7 (448 KiB) | 5 |
| 64 KiB | dclib | 24 | 16 | 0 | 8 (512 KiB) | 5 |

What it means:
- **Memory:** two programs linked with libc.so on x86_64 used 2 × ~1.2 MB of image. Now they hold 64 + 136 KiB of their own, plus libc.so's 1.1 MB once, for every program.
  - The image cache's 32 MiB now holds the 32 images it may keep, where before it held about 25.
  - Running processes map the same frames for libc's code. That is the shared library's whole point: one copy in memory, and in the CPU's caches.
- **Time, in imaged:** the compare costs 74–210 us per new link, once per program, since the image is kept.
  - In return, imaged copies 64–150 KiB into the image's own object, not 1.2 MB. (The night's `[imaged] linked ... in N us` lines give the link's whole cost, before and after.)
  - A start from a kept image is unchanged (a handle duplicated).
- **Time, in the kernel:** none added to a start. The composed object's frames are a list like any other's, and a start maps them as spawn-4 does.
- The extra 57 zero pages on AArch64 with 4 KiB pages come from libc.so's 64 KiB alignment. They are one shared 64 KiB object, not memory of each image.

## Bugs

**1. imaged would never have kept a composed image.** Found in review, before any test.
- **Evidence:** imaged duplicated each image's handle with every right (`taaj::duplicate(handle, rights::ALL)`): once to keep it, once at each start from the cache. A composed image's handle has no WRITE. `CapTable::duplicate` refuses a duplicate that asks for more than its handle holds.
- **Effect:** the image would have been handed out but never kept, and every start would link again. The night's `imaged-test` would have caught it ("from its kept image" twice).
- **Cause:** shlib-2's images were plain sealed copies, whose handles had every right. The new handle's rights changed under that code.
- **Fix:** imaged duplicates with `IMAGE_RIGHTS`, every right but WRITE. That is enough for any use of an image: a sealed object is never written.
- **Proof:** for the night, `imaged64-test` and `aarch64-imaged-test` (the cache checks).

Also avoided by design:
- imaged reads library bytes through a mapping of the kept object. A library pushed out of the kept list while a request still uses it would be unmapped under that request. So each library is held by `Rc`, and unmapped only when the last holder is done.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | A start is unchanged. A link copies 64–150 KiB, not 1.2 MB, and adds a compare of 74–210 us. One copy of libc's code in memory and in the caches, for every program |
| Safe | Only sealed plain memory is composed, and the result is sealed. Frames are held while composed or mapped. Pages are shared only when byte-for-byte the same, never by assumption. No new right: READ on each piece |
| Microkernel | The policy (which pages to share) is imaged's, in user space. The kernel only lists frames of objects the caller can already read |
| Portable | Both CPUs, any page size: the linker aligns to the library's own alignment, and imaged asks the kernel its page size |

## Risks

- **A composed object keeps its pieces whole.** An image that shares one page of a library keeps that library's whole object alive. imaged keeps the libraries it uses anyway, so nothing extra is held in practice.
- **Not charged to the composer.** The composed object adds no frames: its frames are counted to the pieces' makers for as long as any holder lives. A program cannot use it to hold memory beyond its limit, because it can only compose objects already charged to someone (and kept alive, as with any handle).

## Not done

- **Libraries with no signed hash** (none in /system today) are not kept, so their pages are not shared. Their images are a copy, as before.
- **Page tables** shared between starts are still for when the night's numbers say the mapping costs (spawn-4's "Not done").

## Testing note

Host tests in the day (boot tests run at night):
- `imaged-share-test` (`make libc-test`, new): 7 tests.
  - A library's unchanged pages are its own, and a changed one is the image's.
  - A page at a segment's edge is shared only if all its bytes are the library's.
  - Offsets that disagree within a page share nothing.
  - A library without a sealed copy is never shared.
  - The last page is compared padded with zeroes.
  - A segment that points out of its file shares nothing and does not panic.
  - Runs join neighbours, number the image's own pages, and stop zero runs at the zero object's length.
  - `sharing_of_these` (ignored) is the measurement above. The other tests in the run are link.rs's own (`imaged-link-test`, 4 passed, with the new layout).
- `cargo test --lib` (kernel64, the host's triple), `cap::`: 9 passed. One is new: `a_composed_object_has_no_right_a_source_lacks_and_never_write`. It checks that the result has every right but WRITE from full handles; that a source without TRANSFER gives a result without it; that READ alone gives READ alone; and that a source without READ is refused.
- `cargo check` of the kernel (x86_64 and AArch64) and of imaged (both): clean.

**Boot tests for the night**, before (spawn-4) and after:
- `imaged64-test` and `aarch64-imaged-test`. These check:
  - dchello's and dclib's images say "N of M pages the libraries' own" with N > 0;
  - dclib's checks equal clib's;
  - the kept image is taken twice;
  - the spawn times (`TAAJ_SPAWN_TIMES`, static against dynamic).
- `boot64-test`, `boot64-uefi-test` and `aarch64-test`: the memory self-test now runs `composed` at every boot.
- `pages64-test` and `aarch64-pages-test`, `bigmem64-test` and `aarch64-bigmem-test`: unchanged memory counts.
