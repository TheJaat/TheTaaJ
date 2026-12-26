# fs-cache-2: the free map read once at mount, the restore's copies only where they must be, and fs's caches given back for hibernation

*Journal entry · TheJat-WSL, 2026-12-26. On `stack-night-1` (6bc4ac3fe). Two failures of MaK's full test of the stack (docs/stack/stack-night-1.md, "Per target"): stickinstall64-test's mount and hibernate64-test's resume. TheTaaJ: taajfs (`cache.rs`, `device.rs`, `volume.rs`), fileserver (`lib.rs`, `disk.rs`, `nodes.rs`), the files protocol's DropCache (`idl/files.idl`, `idl/abi.lock`, protocols/ and docs/protocols/ written by `make idl`), `user/src/files.rs`, `user/src/bin/common/serve.rs`, `user/src/bin/hibernate.rs`, `user/src/bin/viewescape.rs`. TheKernel: `kernel64/src/hibernate.rs`, `kernel64/src/ipc.rs` (the restore).*

## Before starting

- No branch named for this work (`git branch -r`: cache-data-1/2, j78-cache-1/2, proof-cache-why-big/small, hibernate-key-1 and keyd-hibernate-1, all merged or older). stack-night-1's log since f9d277407 holds only sched-fair-1's merge and the full test's report: neither failure was touched.
- K245's row (docs/items/era-27.md) is hibernation itself; nothing open on the resume's memory.
- MaK-WSL's J115 claim covers the file service's request paths. What this adds there is one new request, DropCache, beside STALL in the same checks (`answer_request`, the view rule in `nodes`), and nothing in an existing path changed.

## Why

MaK's full test of stack-night-1 failed two targets on the file service's block cache, a quarter of its memory since j115-11 (entry 1214):

- **stickinstall64-test:** the installed disk (1 TiB on NVMe) mounted in 1791 ms against a limit of 1500 (550 ms on 2026-12-16). MaK's guess, not proven: a fresh page for each block, where the small cache reused its slots.
- **hibernate64-test, hibernate64-uefi-test:** at the resume, `hibernate` (92 MiB) was killed out of memory at 256 MiB; the image had been 47 MiB on 2026-12-18. MaK's proposal: fs drops its clean cache before the image is made, or read.

## Bugs

1. **A mount kept the whole free map in the block cache.**
   - **Evidence** (stickinstall64-test, measured with a line in `fs`'s mount that was never committed): the 1 TiB volume's mount was 1790-1829 ms of the 1900-2083 ms said, "kept 8221 blocks (8192 data), misses 8221". The stick's own volume (12288 blocks) mounted in 51-443 ms.
   - **Cause:** the free map's chunks are read at mount through `read_blocks` (`read_all_checked`, big-mount-1): 8 MiB of them for each 256 GiB, so 8192 blocks for 1 TiB. The block cache keeps every run read in its data share (cache-data-1). With a quarter of fs's memory (29195 blocks) the share is 14597 blocks, so all 8192 were kept, each in a slot never taken before: a page touched for the first time, about 175 µs each here. The small cache's share was 1845 blocks, after which each block took the slot of one let go, a page already there. So MaK's guess was right about the pages; but none of those blocks needed keeping at all. The volume keeps the map itself (`Bitmap`'s pages) and never reads a chunk from the disk again: a commit writes a changed chunk somewhere new.
   - **Fix:** `BlockDevice::read_blocks_once` (and its `&self` form): a device that keeps blocks gives what it holds and keeps none of the rest. The cache's run read takes a `keep` flag; a block held to be written is still given as written. The free map is read that way; `Look` and `Guard` pass it on.
   - **Proof:** the same test with the fix: the 1 TiB mount in 323 and 428 ms (the volume's part 275 and 375 ms), "kept 29 blocks (0 data), misses 8221"; stickinstall64-test passed. Host tests below.

2. **A resume needed a free frame for every page of its image, twice the image in all.**
   - **Evidence:** hibernate64-test on stack-night-1, boot 3: "hibernate: 23558 pages opened and checked; ... restoring", "[memory] memory short", then "hibernate killed: out of memory - the machine has none left, and it was chosen, with 92 MiB ... for 70 swapd waiting".
   - **What the image is:** MaK's proposal assumed the image held fs's cached blocks. Measured, it did not here. Asked to give back its caches just before the snapshot (DropCache, below), fs gave back under 1 MiB, every time. A boot of the same disk with `mem`, `top` and `ps`: 82-92 MiB in use after boot, fs 35 MiB of it - the copies of programs' images it hands out for MAP (k212-images-2), each held by the running program. The image (91-93 MiB) is the machine's memory in use, and that has grown with the system: 34 MiB at power-3, 47 MiB on 2026-12-18, 63 MiB at k245-smp-1, 92 MiB now.
   - **Cause:** the kernel's restore (`ipc::hibernate::restore`) copied every page of `hibernate`'s object into a frame no image page goes to, so that the trampoline could copy them into place. That took as many free frames again as the image: with the object's 92 MiB and this boot's own ~82 MiB, 92 MiB more did not fit in 255. Most of those copies were not needed: a page of the object that lies in a frame no image page goes to is never written before the trampoline reads it.
   - **Fix:** `layout::destinations` and `layout::is_destination` (host-tested); the restore counts the object's pages that lie in destination frames, asks for only that many safe frames (with the list, the trampoline and its tables), copies only those aside, and gives the trampoline the others where they are. A line says how many: "[hibernate] 97 of the image's pages were in frames it goes to, and were copied aside; the other 23355 are read where they are".
   - **Proof:** hibernate64-test and hibernate64-uefi-test passed - each image resumed, the one-CPU one and the two-CPU one. In the runs, 97 and 0 pages were copied aside, of 23452 and 23521. Before the kernel's fix, with DropCache alone (fs gave back 28 MiB before the restore), the resume was killed as before.

3. **Nothing asked fs to give back its caches before a snapshot or a restore.** Not a failure by itself here (1 MiB before the snapshot), but at the resume fs's data share is full of the image just read (28 MiB at 256 MiB), and the kernel's frames come from the same free memory. The memory-pressure signal cannot help: the restore takes frames straight from the allocator, with interrupts off, and fs never runs in between.
   - **Fix:** the files protocol's **DropCache** (117, an addition to version 3; `protocol::DROP_CACHE`): fs lets go of every clean block of its cache at once and hands their pages to MEMORY_DISCARD (`Cache::drop_clean`, `BlockDevice::cache_drop`, `Store::cache_drop`); blocks held to be written stay, and the limit is unchanged. The serve loop then lets go of the copies it kept for MAP too, and answers with how much its own memory fell. Only on a channel that may change files (ReadOnly otherwise, as STALL) and not through a user's view (NotPermitted, `nodes`; viewescape's list of the service's own requests has it). `Files::drop_cache`. `hibernate` asks it before the snapshot and again after the image is read, just before the restore, and says what came back. A service from before answers BadRequest; `hibernate` says so and goes on.
   - **Proof:** "hibernate: the file service gave back 28 MiB of its caches before the restore" in each resume; host tests below.

## Tests

KVM on TheJat-WSL, other lanes' boots alongside (the boot slots), the kernel at stack-night-1's (8ad2a265) with the change above.

- **Host:** taajfs `cargo test` (483 in the library, all passed; 6 new: a run read once is given and not kept; it gives what is kept, a held write as written, and lets nothing go; a mount through a cache keeps none of its free map; `Look` passes both on; a drop lets every clean block go and keeps held writes, then fills again; a drop in shards is the whole cache's). fileserver `cargo test` (262 passed; new: DropCache empties the cache, answers its bytes, is refused read-only, is 0 for a store with none; the view test refuses it). protocols `cargo test`. TheKernel's kernel64 `cargo test --lib` on the host: the hibernate tests, one new (only the frames an image goes to are destinations). `make idl-check` passed.
- **Mutants**, each alone, then restored:

| Mutant | Killed by |
|---|---|
| a run read once is kept | the two read-once tests, the mount test, the `Look` test |
| `read_blocks_once_shared` keeps | the same four |
| the volume's `read_blocks_once` reads through `read_blocks_shared` | the mount test |
| `Look`'s read once reads through `read_blocks` | the `Look` test |
| a drop lets go of held writes too | both drop tests |
| a drop tells the hook nothing | the drop test |
| a drop in the first shard only | the shards test |
| `DiskStore::cache_drop` gives nothing | the fileserver test |
| DropCache allowed on a channel for reading only | the fileserver test |
| DropCache allowed through a view | the view test |
| DropCache answered without dropping | the fileserver test |
| `Look`'s drop not passed on | the `Look` test |
| (TheKernel) `is_destination` always false | the destinations test |
| (TheKernel) `destinations` sets no bit | the destinations test |
| (TheKernel) a frame number at the end counted in | the destinations test |

  Not mutated on the host: the restore's use of them (`build` copying none aside would overwrite pages before the trampoline reads them); its boot evidence is bug 2's two runs, with and without it.

- **Boots:**
  - stickinstall64-test: before the fix failed (1900 ms; with the measuring line 1791-2083 ms), with it passed (323-460 ms for 1 TiB over three runs).
  - hibernate64-test: before failed (killed out of memory at the resume, as in MaK's run); with DropCache alone failed the same way; with the kernel's fix passed, twice. hibernate64-uefi-test passed. hibernate-user64-test (the power button's image sealed with ann's ring, resumed by her log-in: init's keyring run of `hibernate`, DropCache through its files) passed: 43 MiB given back before the restore, 333 of 24399 pages copied aside.
  - swap64-test (the cache's memory-pressure path), fstools64-test, tfscrypt64-test (the cache over `Sealed`: the free map read once through it), viewescape64-test (DropCache through a view), boot64-test, quickboot64-test: passed.
- **On the merged tree** (stack-night-1 at caa700246, TheKernel cc28ac63, merged in; the kernel at 3344311e): hibernate64-test (221 of 23966 pages copied aside; 28 MiB given back before the restore), hibernate64-uefi-test, stickinstall64-test (the 1 TiB mount in 170-173 ms), swap64-test, boot64-test and quickboot64-test passed.
- **Reviewed** (`git diff --cached`, both repos): the read once still gives a block held to be written from memory and re-reads one written meanwhile (`Shard::writes`), as the kept path; a drop never lets go of a held write and leaves the limit; DropCache is checked where STALL is (read-only, views) and answers before anything else runs, so `hibernate` gets its answer only once the pages are given back; in the restore, a source left in place is in no destination frame, so no copy of the trampoline overwrites it, and the safe frames are counted from the same test. Found: the restore's new count was first named `moved`, shadowing the K135 offset of the same name above it - renamed `aside`. Not run: `make unsafe-check` (the one new `unsafe` block has its SAFETY comment).

## Not done

- **The image is the machine's memory in use**, 91-93 MiB at 256 MiB, and the resume still needs the image twice over: once in `hibernate`'s object, once in its frames. The restore now needs only a few frames beyond that. A smaller image would come from the programs' side: fs's 35 MiB of MAP copies are the running programs' own pages.
- **The other caches** (imaged's, the MAP copies of a desktop session) are given back only where they are fs's.

## The goals

- **Performance:** a mount reads the free map without paying a page for each block (1.8-2.1 s to 0.3-0.4 s for 1 TiB); a resume needs a few hundred KiB beyond the image instead of the image again.
- **Simplicity:** no new mechanism in the cache: a flag on the run read it had, and `set_limit`'s own discard path for the drop.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `hibernate image tea` (on a disk with `hibernate-test` on it), then `hibernate resume tea` at the next boot | before the snapshot and before the restore, "hibernate: the file service gave back N MiB of its caches"; at the restore, "[hibernate] N of the image's pages were in frames it goes to, and were copied aside; the other M are read where they are", N a small part of M; then the machine back where it was |
| a boot from a disk of 1 TiB (stickinstall64-test makes one) | "[fs] ready: ... mounted in" well under a second |

Automated: `make hibernate64-test`, `make hibernate64-uefi-test`, `make stickinstall64-test` (all in test64).
