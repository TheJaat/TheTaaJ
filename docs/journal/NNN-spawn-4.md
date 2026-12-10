# A program's .bss is charged at load but filled when first touched, not zeroed at every start; a start's page plan in one place, tested on the host (spawn-4, K212)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-10. On `shlib-2` (its imaged test gives the numbers before and after): merge after it.*

## What was asked

The coordinator, for K212:
- When a program is started from a sealed image (a static one, or imaged's), the kernel should map its read-only segments from the sealed memory object as shared read-only pages instead of copying them.
- Writable segments should be copy-on-write, or copied as now.
- This stays in the memory-object and VM layer. ASLR is kept. A sealed object's pages must not be freed while mapped.
- Host tests for the mapping logic, and the start-up cost measured on the host.

## What was found

**The kernel already does what was asked.** `process::load_sealed` (J29) maps every whole, unrelocated page of a sealed program file as the object's own frame:
- read-only pages shared, never copied;
- writable ones shared until first written (K87, `copy_on_write`).

The other parts of the request were already in place too:
- **The frames stay while mapped:** the process holds the object (`Process::image`) as long as it exists. The frames are not OWNED in the tables, so ending the process does not free them; the object does, when its last holder goes.
- **ASLR:** a movable program is placed at a random base at each start (`program_base`), whatever its pages are.
- **One path:** it is the same path for every sealed program file, so imaged's images take it too (`spawn_image`, ipc.rs).

So shlib-2's journal was wrong to say the kernel copies the whole image at every start, and it is corrected there.

**What a start really cost** (`elf::tests::start_cost` on the host, the kernel's own page plan, for the programs as built; x86_64):

| Program | Shared | Copied | .bss zeroed at each start | Relocations |
|---|---|---|---|---|
| chello (static) | 28 | 1 (2992 bytes) | 3 | 0 |
| dchello (imaged's image, with libc.so) | 278 | 9 (21974 bytes) | 37 | 727 |
| clib (static) | 139 | 1 (296 bytes) | 39 | 0 |
| dclib (imaged's image) | 296 | 9 (26190 bytes) | 38 | 983 |
| shell (Rust, static PIE) | 90 | 4 (12824 bytes) | 0 | 665 |

AArch64's static programs are the same to within a page: chello 28/1/3, clib 147/1/39. The AArch64 images could not be measured on an x86_64 host: the loader knows only its own CPU's RELATIVE.

**What was left to win:** zeroing .bss. Every page of it was taken, charged and zeroed at each start, though most of a program's .bss is never touched. For dchello that was 37 of its 46 own pages, and 39 of 40 for clib.

## What was done

- **`elf::Image::page(segment, page)`** (TheKernel `elf.rs`) is the one place that says how a page is filled, as `elf::Page`:
  - **`File`:** the file's page as it is. Shared if the file is sealed and has the page whole, otherwise copied as `Copy` would be.
  - **`Copy`:** a frame of its own, with the file's bytes and the relocations.
  - **`Zero`:** nothing yet.

  `process::load_from` follows it. The rules for sharing are unchanged; they are only in one place now, and tested on the host.
- **.bss is filled when first touched.** A page of a writable segment with nothing of the file in it and no relocation in it is `Zero`.
  - The loader leaves it out of the tables and records its range in `Process::zero_fill`.
  - **It is charged at load, all of it** (`elf::Image::charge_later`, the coordinator's rule): a program over its limit is refused at load, as before, never ended mid-run by a touch of its own .bss. Only the frame and the zeroing move to the first touch.
  - `fill` (the fault path) treats those ranges as the stack's, without charging again: a read maps the shared zero page (K92); a write gets a zeroed frame of its own (`written_at_last`, or a fresh frame).
  - **If the machine has no free frame at that touch**, it is handled as stack growth is today: the fault is `NoMemory`, and the program is ended with "killed: out of memory - the machine has none left" (`out_of_memory`). The limit cannot be the reason; only the machine running out can, as for any page of the stack or of reserved memory.
  - The kernel's own copies into the process (`with_user_pages`, `copy_between`) go through `fill`, as for the stack, so a message received into .bss works as before.
  - Read-only memory past the file's bytes is still zeroed at the start: nothing could fill it later.
  - A page with a relocation in it is still filled at the start, even past the file's bytes (only a hostile file has one there).
- **The debugger** (`Process::debug_memory`) used to fail on a page never touched ("pages it never touched are not there"). Now:
  - a read of untouched .bss or stack gives zeroes;
  - a write gives the page a zeroed frame of its own (`zeroed_page`), as the program's own write would - not charged again for .bss.

  Before this branch, .bss was always there, so reading a global variable never failed.

## What it changes for a start

| Pages zeroed in the kernel at a start | Before | After |
|---|---|---|
| chello | 4 | 1 |
| dchello | 46 | 9 |
| clib | 40 | 1 |
| dclib | 47 | 9 |

- **Memory is counted as before:** the whole .bss at load, and a program over its limit is refused at load. What changes is when the machine's frames are taken.
  - **Risks:**
    - A program's .bss frames are taken when it first touches them. On a machine out of frames altogether, that touch ends the program ("the machine has none left") where the start would have failed before. That was already true of its stack and its reserved memory, and never of its limit.
    - `memory_used` reports the charge, so programs that measure it (pages, bigmem, heapcheck) see what they saw before.
  - The machine-wide `elf::MEMORY_MAX` check is unchanged.
- **A dynamic program's start in the kernel** now differs from a static one only in the pages mapped (278 against 28 for chello, each a table entry) and 8 more pages copied, the ones libc.so's relocations land in.

## Bugs

1. **shlib-2's journal said the kernel copies a prepared image at every start.** It does not: sealed images were already mapped (J29, K87). I had read the loader's comment ("This only parses and validates; the kernel does the copying") and not `load_sealed`.
   - **Found by:** the page plan's measurement (`start_cost`): dchello shares 278 pages and copies 9.
   - **Fix:** shlib-2's journal and `docs/shared-libraries.md` corrected on shlib-2 (c0c58e0f).
2. **The first page plan gave a page with no file bytes a `from` past the file** (`Copy { from: 0xa000, bytes: 0 }`). It was harmless, since nothing is read, but meaningless. Found by the new host tests' first run; such a page now says `from: 0`.

## The goals

| Goal | Kept? How |
|---|---|
| Fast | Fewer pages zeroed at every start (46 to 9 for dchello, 40 to 1 for clib); nothing added to the fault path but a range check |
| Safe | .bss charged at load, so the limit is met at load, never mid-run; then the stack's rules: zero page to read, a zeroed frame to write; W^X unchanged (.bss is never executable); a hostile file's relocation in .bss still filled at load |
| Microkernel | No new path, no new call: the loader and the fault path the stack already uses |
| Portable | Both CPUs: the plan is in elf.rs, the filling in process.rs, neither per CPU |

## Not done

- **libc.so shared between different programs:** each image is its own sealed object. Sharing would need a start made of several objects (`docs/shared-libraries.md` §4).
- **The mapping of shared pages is one table entry each,** 278 for dchello. Big pages, or page tables shared between starts of the same image, are for when the night's numbers say the mapping costs.

## Testing note

Host tests in the day (boot tests run at night):
- `cargo test --lib` (kernel64, the host's triple), `elf::`: 22 passed, 6 of them new:
  - code is the file's own pages;
  - a segment starting inside a page shares the file's page, and one whose offset does not agree is copied;
  - .bss is left for the first touch;
  - a page with relocations is a copy, even in .bss;
  - read-only memory past the file is never left for later;
  - **.bss over the limit is refused at load:** with room for the pages filled at load and the seven left, it is taken; one page short, it is refused and nothing is charged for the .bss.

  `start_cost` (ignored) is the measurement above:
  ```
  TAAJ_ELF_FILES="build/c/chello ..." cargo test --lib --target x86_64-unknown-linux-gnu elf::tests::start_cost -- --ignored --nocapture
  ```
- `cargo check` of the kernel for x86_64 and AArch64: clean.

**Boot tests: for the night**, on this branch:
- **`imaged64-test` and `aarch64-imaged-test`:** the `imaged-test:` lines of the `timed` part, libc's `spawn times:` for chello and dchello twice each. Compare them with the same lines from `shlib-2`'s run (before).
- **Every program's .bss is now filled when first touched:**
  - `boot64-test` and `aarch64-test` (their self-tests and C programs);
  - `pages64-test` and `aarch64-pages-test`, `bigmem64-test` and `aarch64-bigmem-test` (they count `memory_used` around their own steps: unchanged, since .bss is charged at load);
  - `threads64-test`, `cxx64-test`, `clang64-test`.
- **The debugger** reading and writing untouched .bss: `debug64-test`, `gdb64-test`.
