# The block cache in one arena, and the deferred create on by default (block-arena-1)

*Journal entry #NNN · smallfiles-4's Not done 1 and 3, on branch `block-arena-1` from `smallfiles-4`, with `fread-big-1` merged in. Written on TheJat-WSL, 2026-12-11.*

## Why

smallfiles-3 made a create answered before its commit (`etc/fs-defer`): the file made and its first data go to the disk in one commit, not two. smallfiles-4 found the cost that kept it off. With it on, every later lookup and read in the guest took about a fifth longer (100 B files: lookups 31.3 → 41.5 µs, reads 68.1 → 92.7 µs), while reading the same cached blocks, the same number of them, none from the disk. Its suspect, untested: the cache's blocks were each a separate heap allocation (a `Box` each), the one-commit path might leave them scattered, and the guest's nested paging makes a scattered layout cost more TLB misses. Its next step was to test that directly: the blocks in one arena.

## What it is

**`taajfs::Cache` keeps its blocks in one arena** (`taajfs/src/cache.rs`, `Arena`):

- One allocation for as many blocks as the cache holds (`Cache::new`'s `capacity`), made when the cache is made. Each block has a fixed slot, one block size long and aligned to one. The user heap gives frames only to pages touched, so a slot never used costs no memory.
- An entry keeps its slot's number instead of its bytes. A slot freed by eviction, by `discard` or by a read straight from the medium goes on a free list, and the next block made takes it first.
- What the cache does is unchanged: the same eviction order, the same dirty blocks and runs at a flush, and, when it is full of blocks held to be written, the same write-back of them all to make room. Only where the bytes live has changed. One new answer: a cache made with room for no blocks now says so ("the block cache is full of blocks held to be written") where the boxed one kept one block past its limit. Nothing makes such a cache: the file service's has 256 blocks or more.

**The deferred create is on by default** (`user/src/bin/common/serve.rs`), in its own commit. A file `etc/fs-no-defer` on the store when the service starts turns it off, saying so. `tools/smallfiles/smallfiles-test.sh` takes `NODEFER=1` instead of `DEFER=1`.

## Measured

smallfiles-4's harness, `QUICK=1` (a PC under KVM, one CPU, 512 MiB, 1000 files a size). One run at a time under the lock, every setting once a round, two rounds. Three builds of the same tree, fs-defer off and on in each:

- **A:** the cache as it was, a `Box` per block;
- **B:** the arena with every block 64 bytes off a page, so each spans two pages: the alignment as a variable;
- **C:** the arena as committed, a page per block.

Microseconds per file, in round 1 / round 2 order. "Lookups after" and "reads after" are the phases after all the files are made:

**100 B files**

| Build | fs-defer | Lookups after | Reads after | Made |
|---|---|---|---|---|
| A, boxed | off | 29.5 / 29.6 | 63.7 / 62.5 | 1115 / 1204 |
| A, boxed | **on** | **34.9 / 37.2** | **71.6 / 79.8** | 1052 / 1115 |
| B, arena across pages | off | 26.6 / 28.3 | 55.7 / 60.4 | 1133 / 1161 |
| B, arena across pages | on | 29.0 / 29.1 | 55.9 / 57.6 | 1226 / 1006 |
| C, arena a page each | off | 28.5 / 29.2 | 56.3 / 58.7 | 1216 / 1148 |
| C, arena a page each | **on** | **26.9 / 29.7** | **55.0 / 59.7** | 980 / 1116 |

**4096 B files**

| Build | fs-defer | Lookups after | Reads after | Made |
|---|---|---|---|---|
| A | off | 63.1 / 62.6 | 165.3 / 161.8 | 1444 / 1395 |
| A | on | 50.9 / 57.1 | 127.9 / 163.9 | 1122 / 2110 |
| B | off | 28.7 / 36.4 | 70.9 / 91.8 | 1084 / 1439 |
| B | on | 28.6 / 30.8 | 67.6 / 73.1 | 937 / 966 |
| C | off | 32.3 / 30.0 | 77.5 / 69.0 | 1256 / 1271 |
| C | on | 28.8 / 38.0 | 68.2 / 74.1 | 944 / 1022 |

The 0 B phase showed no difference beyond noise in any setting: lookups 27-39 µs, reads 50-61 µs, made 644-882 µs.

What the numbers say:

1. **The slowdown is reproduced with the boxed cache**, in both rounds: with fs-defer on, lookups take 18-26% longer and reads 12-28% longer at 100 B, as smallfiles-4 found.
2. **With the arena it is gone.** At 100 B, fs-defer on and off are the same within the noise, in both arena builds: lookups 27-30 µs, reads 55-60 µs.
3. **The arena is faster than the boxed cache even with fs-defer off.** At 100 B, reads take 55-60 µs instead of 62-64 µs. At 4096 B, lookups take 29-36 µs instead of 63 µs and reads 69-92 µs instead of 162-165 µs. smallfiles-4 did not look at the 4096 B phase. The boxed cache was slow there with fs-defer off too, so the scattered blocks were never only fs-defer's problem.
4. **Alignment is not the variable.** B, where every block spans two pages, is as fast as C. Whatever cost the boxed cache its time is the blocks' place on the heap among the service's other allocations, not each block's alignment. Not shown here: whether that cost was TLB misses, cache sets or something else. The guest has no counters for it.
5. **The deferral's gain in the made time is smaller than smallfiles-4 measured.** In the arena builds, the mean over both rounds went from 1165 to 1082 µs at 100 B (7% faster; single runs range from 980 to 1226 µs, so it is noisy), from 1263 to 967 µs at 4096 B (23%), and from 736 to 682 µs at 0 B (7%). smallfiles-4 had 1037 → 786 µs at 100 B (24%), from one run each.

So fs-defer is on by default here, in its own commit (outcome 1). Every later request is no slower with it on, and every file made is faster.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The blocks' memory | One arena for the cache's whole capacity, made at once | A `Vec<Block>` grown as blocks come: it would move the blocks when it grows, and they are lent out as `&Block` |
| Slots | Fixed, taken from a free list first, then the next never used | A slot per block number (a direct map): a disk has far more blocks than the cache |
| Alignment | One block size, so a block is a page | 64 bytes off (B): measured no slower, but there was no reason to choose it |
| The arena's bytes at first | Not zeroed | Zeroed: it would touch every page at once, 16 MiB on a big machine. A slot is always written before it is read |
| The deferral's switch | On unless `etc/fs-no-defer` | Keep `etc/fs-defer` as an opt-in: the reason for it being off is gone; a disk that needs the old way says so |

## Bugs

1. **The cache's order of use kept keys of blocks it had forgotten.** `discard` and a read straight from the medium took the block out of `blocks` but left its key in smallfiles-2's `order` (oldest first). Eviction then looked at the stale key first. That could evict a block in use ahead of an older one, and the order grew with keys of blocks not there. This came from the merge: `discard` (trim-1) and `read_medium` (scrub-steps-1) were written before smallfiles-2's `order` existed, and each side was right alone. Evidence: a new test (`a_block_forgotten_by_discard_or_read_medium_leaves_no_key_behind`), which fails with the old removal ("a key in the order of use for each block, no more"). Fix: one `forget` for every removal, which removes the key and frees the slot too.
2. **My first measuring runs were emulated, not under KVM.** I called smallfiles' script directly. The harness uses KVM only when the Makefile sets `TAAJ_ACCEL=kvm`, so the runs used TCG: about 300 µs a lookup. A WSL restart stopped them after two runs, and the TCG speed showed in those two. Fix: `TAAJ_ACCEL=kvm` in the measuring script, and every setting run again. The `-accel kvm` was checked on the running qemu.
3. **The merge left a second `Volume::device`,** one from each side. One was removed, and the doc comment on `into_device` was put back.
4. **Two stale quotes in the book, both mine:** chapter 10's `write_through_memory` (cp-big-1 changed it to batches of WRITE_FROMs) and chapter 8's `FILES_PING`. Also, the line references into `cache.rs` and `volume.rs` moved with the merge and the arena. All are fixed; `doc-check` is clean on both chapters apart from the `NNN` placeholders.

## How I checked it

- **`taajfs`: 290 host tests** (288 before; 2 new, for the arena's slots and bug 1). One existing test changed only where it read a block's bytes from its entry, which now holds a slot. **`fileserver`: 121.** `make idl-check` passed.
- **The arena's own test** fills the cache past its capacity, with dirty and clean blocks and discards, and checks that no more slots are taken than the cache holds and every block reads back what was written.
- **The measurement above:** 12 runs. The B build differs from C by one constant, set to 64 in a temporary copy and not committed.
- **Boot tests, one at a time under the lock, with fs-defer on by default:** `boot64-test`, `aarch64-test`, `fsbench64-test`, `smallfiles64-test` (the full run: 1000 and 10,000 files on the PC, 1000 on AArch64 emulated). Each passed.
- **The full run's PC rows**, the deferral on by default and the arena:
  - 1000 files of 100 B: made 1028 µs, looked up 28.6, read 57.5, removed 491.
  - 10,000 files of 100 B: made 947, looked up 113, read 137.
  - 10,000 files of 4 KiB: looked up 110, read 290.
  - The 10,000-file lookups are four times the 1000-file ones: a bigger directory's tree, and more blocks than the cache keeps. There is no recent full run to compare them with. smallfiles-1's was 321-338 µs a lookup, before smallfiles-2.

## The merge

`smallfiles-4` with `fread-big-1` (and the branches under it: write-whole-1, cp-big-1 and -2, trim, scrub-steps). Both sides had changed the file service's request loop (`serve.rs`). smallfiles-4 added its deferred commit's timer and the timing points; mine added live queries (`Liver`) and the scrub and trim steps when idle. Kept: smallfiles-4's loop, with the live queries told after every commit, the deferred one too. The scrub and trim steps run only when nothing is deferred, because while something is deferred the volume holds changes not yet committed. The kernel had its own merge (smallfiles-4's `6d7c20a` into fread-big-1's `8c88168`), which went cleanly.

## Not done

- **Why the scattered blocks were slow** is still not shown: alignment is ruled out, and TLB misses against cache sets is not decided. With the arena it no longer matters to the file service. It might matter to other programs that keep many 4 KiB `Box`es.
- **The made time's gain was measured in two rounds.** It is noisy run to run (980-1226 µs for the same setting). A longer run (`smallfiles64-test` without `QUICK`) would narrow it.
- **The arena is made for the whole capacity at once.** On a machine with little memory that is still only pages touched, but it is address space the heap gives out in one piece.

## What I learned

- Check the harness's mode before trusting its numbers: the script and the Makefile do not run the same machine.
- A variable that costs one constant (the 64-byte offset) is worth a build. It ruled out the obvious explanation.

## Testing note

- `make smallfiles64-test` (with `QUICK=1` for 1000 files on the PC alone): fs-defer is on now; `NODEFER=1` measures the old way.
- `cd taajfs && cargo test cache`: the arena's tests among the cache's.
