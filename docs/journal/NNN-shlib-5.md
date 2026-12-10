# RELRO: a library's GOT and constant pointers read-only once relocated (shlib-5, K216 step 2)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-10. On `shlib-4` (on shlib-3, spawn-5, spawn-4, shlib-2): merge after it.*

## What was asked

My pick, after shlib-4 (mailbox 91): the rest of K216 step 2's list, RELRO.

## What was found

- **Earlier work** (search first): no branch has RELRO work. Only K216's item text in `docs/items` and `docs/lanes.md` mentions it.
- **The kernel ignored PT_GNU_RELRO.** A program's GOT, `.data.rel.ro` and constructor arrays stayed writable for its whole life. A bug that writes through a wild pointer, or an attacker with a write primitive, could then redirect any call made through them.
- **Who has one today:** libc.so (`-z relro`, lld's default for a shared library): 0x3070 bytes on x86_64, 0x4000 on AArch64. TheTaaJ's static programs, linked with `user/user.ld`, have none. Neither do dynamic programs, which use the same script. So this change touches only what imaged links with a library.
- imaged did not carry a library's PT_GNU_RELRO into the image either.

## What was done

- **The kernel** (`kernel64/src/elf.rs`, `process.rs`):
  - `elf::parse` reads every PT_GNU_RELRO into `Image::relro`, as whole pages rounded inward (`relro_pages`). A page partly outside the RELRO stays as its segment says, so data that shares a page with the RELRO is never made read-only. A range that overflows is refused.
  - `Image::place` moves the ranges with the image. `Image::read_only_after_relocation(page)` answers for the loader.
  - `load_from` maps such pages without WRITABLE, after writing their relocations into them. That is what a dynamic linker's `mprotect` after relocating does, done once by the loader.
    - A file page in RELRO stays the sealed object's frame, read-only, and is not copy-on-write.
    - A write to the page is then a fault, and the program gets SIGSEGV, as for any read-only page.
  - .bss, which is filled later (spawn-4), is never RELRO.
- **imaged** (`link.rs`):
  - It reads each object's PT_GNU_RELRO.
  - It writes one header per object into the image, moved to where the object is, with its file offset agreeing with its address. The kernel takes each one.
  - `link::VERSION` is now "imaged-link 5".

What becomes read-only in clib's image, linked with libc.so (the RELRO headers in its image, from `link_these`):

| CPU | libc.so's RELRO in the image | Pages read-only (4 KiB) | 16 KiB | 64 KiB |
|---|---|---|---|---|
| x86_64 | 0x526f90, 0x3070 bytes | 3 (0x527000-0x52a000) | - | - |
| AArch64 | 0x562000, 0x4000 bytes | 4 | 1 | 0 |

On x86_64 the first 0x70 bytes stay writable: their page is only partly RELRO (the rest of it is empty), and a partial page is left as its segment says.

## Bugs

None found.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | No cost at a start: the same pages, mapped with one flag fewer. A file page in RELRO is still shared, and now never copied on a write |
| Safe | The GOT and constant pointers of every library imaged links cannot be overwritten after the start. Rounded inward, so nothing else becomes read-only |
| Microkernel | The loader does what the file asks. No new call. imaged only carries the headers |
| Portable | The same on both CPUs and every page size: whole pages of the kernel's size |

## Risks

- **A program that writes into its own RELRO** now faults. That would be a broken program: a dynamic linker on Linux makes the same pages read-only. libc.so has been checked (`readelf -l`): its RELRO is a segment of its own, holding `.data.rel.ro`, `.dynamic`, `.got` and lld's `.relro_padding`, which nothing writes after load.
- **The debugger** (`debug_memory`) can still write there, as into code. A page the program does not own gets a copy of its own first, and the program's own page is written through the direct map.

## Testing note

Host tests in the day (boot tests run at night):
- `cargo test --lib` (kernel64, the host's triple), `elf::`: 23 passed, 1 new. `relro_is_read_only_in_whole_pages_and_moves_with_the_image` checks:
  - the inward rounding, with libc.so's own numbers;
  - a RELRO inside one page, which makes nothing read-only;
  - an overflowing range, which is refused;
  - the range moved by `place`.
- `imaged-link-test`: 12 passed. `a_program_and_its_library_become_one_image_on_*` now also checks that the library's RELRO is in the image, moved, with its offset agreeing with its address.
- `cargo check` of the kernel, x86_64 and AArch64: clean.

**Boot tests for the night:**
- `imaged64-test` and `aarch64-imaged-test`: dchello, dclib and dyntls run with libc.so's RELRO read-only. Their outputs are unchanged, so nothing writes there.
- `boot64-test` and `aarch64-test`: static programs, which have no RELRO, unchanged.
