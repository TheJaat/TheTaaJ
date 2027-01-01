# J79 and K212: a file's shared mappings, the file itself; big files and mmap's room (j79-shared-1)

*Journal entry · TheJat-WSL, 2026-12-25. Handed over by MaK-WSL (mail 583), claimed as j79-shared-1. On j29-paged-2 (TheTaaJ ccb72cc39, TheKernel d8cb4ef), which has origin/main (831046758, TheKernel e5ffca9) in it already. Reworked after an independent review ("Bugs found by review"). TheKernel: `abi` (`pager::FILE`, `DROP`, MEMORY_SUPPLY's ops, `rights::PAGER`), `memory/paged.rs` (dirty marks, `Touch::MapClean`, `Touch::Upgrade`, `Clean`), `memory_object.rs`, `process.rs` (`take_dirty`, the faults, `user_pages`), `ipc.rs` (`pager_of`, `supply_write`, `supply_take_dirty`), `syscall.rs`, `cap.rs` (tests), `scripts/paged-test.sh`. TheTaaJ: `fileserver/src/shared.rs` (new), `fileserver/src/lib.rs` (MAP_SHARE, MAP_SHARE_WRITE, STAT_SYNC) and `nodes.rs`, `user/src/bin/common/serve.rs` (the shared objects' pager and the requests' hooks), `user/src/lib.rs`, `user/src/files.rs` (`File::sync`, `sync_channel`), `libc/src/descriptors.rs` (`__taaj_file_share`, `__taaj_hold_sync`, fsync), `libc/c/mmap.c`, `libc/include/sys/mman.h`, `libc/programs/clib.c` (`shared_mappings`, `shared_mappings_reviewed`), `libc/programs/mmappaged.c` (its shared part), the Makefile (EXPECT_C).*

## What was there already (step 0)

- **J79's row** (era-14): read-only sharing done (entry 322, `taajfs-10`); left, as of 2026-12-12: pages filled as they are touched, mappings over 4 MiB, shared writable mappings.
- **j29-paged-1** (unmerged, mine): mappings over 4 MiB of a file are filled as they are touched - a private mapping past one MAP asks for MAP_PAGED, a clean paged object (`__taaj_file_map`). Its "Not done" leaves "MaK's J79 parts (mappings over 4 MiB that are shared and writable)" to come next, on these objects. **j29-paged-2** (unmerged, mine): linked programs' big libraries paged; no mmap change. So the private half of "over 4 MiB, filled on touch" is done; the shared half was not: a MAP_SHARED mapping of a file, read-only or writable, was still read whole into reserved memory, and written back with pwrite at msync, munmap and exit - two copies, the file and the mapping.
- **K212's row** (era-13): "Left: files of 16 MiB or more, mmaps' own room" (k212-images-2's "Not done"). k212-shared-images-1 and k212-images-2 are merged (1233, 1289). Where the 16 MiB comes from, and what j29-paged-1 changed, is below (K212).
- No `j79*` branch on either remote. This branch builds on j29-paged-2's tips as asked; origin/main was already in both.

## Why

A shared mapping of a file is how programs share a file's bytes as memory - databases, compilers' mapped outputs, a log two programs append to through a mapping. As TheTaaJ had it, each program's mapping was a private copy written back with pwrite: another program, or read(), saw a change only after msync; two writers each wrote back their whole copy over the other's; and a 64 MiB mapping read 64 MiB before mmap returned.

## How it works

This is the design after the third review (below, "Third review: one object per file"); the first design's in-place call (MEMORY_PAGED_ACCESS, 114) and its compare-every-page write-back are gone, and so is the second design's merging of a file's several objects.

**The kernel: a file's object, its dirty pages, and a right of its pager's own.**
- **A FILE object.** MEMORY_PAGED with `pager::FILE` (only with SWAP, never ZERO) makes a paged object whose writes are tracked (`Pages::new_tracked`). The handle it returns has `rights::PAGER` (bit 9, not in ALL, given only here; a duplicate can only narrow, so a copy without it can never get it back).
- **Dirty tracking.** A page of it is mapped read-only until its first write fault: a read maps a clean page read-only (`Touch::MapClean`); a write marks it dirty and maps it writable (`Touch::Map`), or, if it is already mapped read-only, marks it and makes that entry writable (`Touch::Upgrade`). The mark is set under the pages' lock, in the same decision as the writable entry. A mapping's first mappings (premap) respect it (`writable_now`). A page sent away (STORE) or dropped clean is clean (`evicted`).
- **Taking the dirty pages** (MEMORY_SUPPLY with op SUPPLY_TAKE_DIRTY, the pager only): the first dirty page at or after an offset. Under the lock its mark is cleared and the page set Evicting (`begin_clean`), so no touch maps it meanwhile; then every mapping's entry for it is taken out with a TLB shootdown (`unmap_paged`), the frame copied to the pager's buffer, and the page made Present again (`end_clean`). A write after the copy faults and marks it again; a write before the take-out is in the copy. A page Evicting or Filling is "moving". The answer: taken (page number), none, or moving - and the object's count of STOREs and DROPs sent (`sent`), so the pager knows whether one is still on its way. If the copy to the pager's buffer fails, the page is marked dirty again.
- **Writing in place** (op SUPPLY_WRITE, the pager only): bytes into one page if it is there, its mark left alone, with the page's STORE count (as before, now through MEMORY_SUPPLY).
- **DROP.** A FILE object's clean page is not sent whole before it is dropped: a header-only DROP message tells the pager it went (so it counts what is resident).
- **Pager-only.** MEMORY_SUPPLY of a FILE object - supplying a page, losing one, writing in place, taking dirty pages - needs PAGER (`pager_of`; AccessDenied otherwise). A program's handle to map the object has READ, maybe WRITE, never PAGER: it cannot answer FILLs, end other programs' touches, or read pages through WRITE.
- **Kernel writes into such a page** (a `read()` into a mapped file's page, any system call writing user memory there) go through the same fault path: the copy is refused while the entry is read-only and retried after the page is marked (`user_pages`, up to 64 tries).
- **Growing** (op SUPPLY_GROW, the pager only, the third review): a FILE object made longer, never shorter, up to MEMORY_MAX (`Paged::grow`, `Pages::grow`). Its lists (pages, dirty marks, K288's STORE counts, now kept in `Pages` under its lock) grow under the pages' lock, then the size is stored; the mappings made before keep their lengths and every page they map.
- **No new call number.** The ops ride in MEMORY_SUPPLY's fourth word, top byte (`pager::SUPPLY_OP_SHIFT`, 56): a give-back value there was already InvalidArgument from 65537 on (a K288 give-back word is the STORE count plus one, at most 65536), so old callers are unchanged and an old kernel refuses the ops. 114 is free again; fuzz.rs is as before.

**The file service: one object per file mapped shared** (`fileserver::shared`, host-tested; serve.rs's `map_shared`, `shared_message`, `shared_before`, `shared_after`, `shared_stream_before/after`).
- MAP with `MAP_SHARE` (on an open file's channel) gives the file's one object, made longer first if the mapping is longer (`Shared::lengthen`): every mapping of a file maps the same object, so each page of the file has one copy in memory; `MAP_SHARE_WRITE` asks for one that may map it writable (the channel must be open for writing: ReadOnly, EACCES in libc). The service keeps the PAGER handle (`duplicate(WRITE | PAGER)`) and the strong one; the program gets a copy with READ, DUPLICATE, TRANSFER and maybe WRITE.
- **Filled on touch** from the live file, zeros past its end, with read-ahead of pages never given.
- **Write-back = the dirty pages only** (`write_back`): before any request about the file, at an fsync, at the last holder's close, the service takes every dirty page of the file's object and writes each where it differs from the file - but not a byte guarded (a write() the page could not take yet because it was moving: the file has it, the page not). A page no mapping wrote is never written.
- **A request's changes go into the pages, by op** (`changes`): a WRITE's or WRITE_FROM's own range (at the old end for an APPEND), a WRITE_WHOLE's whole file, and for any request that moved the end - TRUNCATE, an OPEN that empties the file, a write past the end - the range between the old end and the new: a hole's zeros, a cut's zeros. A RENAME onto a mapped file replaces it: its object follows the old file (below). Not by the file's stamp and size (two writes in one commit left both as they were). A clean page past the old end is refreshed to zeros there, so a mapping's old bytes never appear in a hole.
- **Output streams** (`cmd >> file`, `take_from`): the file's dirty pages are written back before the stream's bytes are added, and the bytes added go into the pages after.
- **Which file.** An object follows its file through the nodes of the open files that hold it (`Shared::follow`, `Nodes::resolve(node, "")`): a rename is followed; a file removed or replaced (rename-over, unlink and create) is set aside by the node table, so its objects follow it to REMOVED and the new file at the name is another file. When no holder's node resolves, the object is detached: nothing more is written. TaajFS gives single-name files no stable on-disk number (the inode block moves, copy-on-write), so the node is the identity. `Store::identity` matches hard links, asked at use time for the object's current path (never kept): a name given after the mapping counts. FILLs, STOREs and DROPs follow too (`Shared::message`), and so does every request, whatever it names.
- **STORE and guards**: a STORE older than a write never undoes it. A guard is one per page and count, a bit per byte; it goes when its message is read, when the page takes the write, and when the page goes without a message or comes back from the file, so none outlives its use (the third review). A write() that finds a page moving puts the rest of its range in before it waits. A STORE also clears the page's mark (the kernel's `evicted`).
- **Errors.** A dirty page that cannot be written is noted on its object; the next fsync or msync of the file is refused with it (DiskError, EIO in libc), once - as Linux reports a write-back error. The service logs it.
- **Room, in pages** (as the second and third reviews left it). The service counts the pages the kernel says it placed, less those sent back or dropped, with a bit per page; a detached object's are not counted (it is nobody's file: its pages can be neither written back nor dropped). All objects together keep within `room_pages`: half of what the service's limit leaves past MAP_HEADROOM, and at least ROOM_MIN. A FILL that finds the room full makes room. The service drops the oldest pages placed, across every file, itself (SUPPLY_EVICT): clean ones at once, dirty ones after a write-back. A page whose write-back failed is clean all the same and may be dropped, its bytes gone, as reclaim's STORE of it would be; the error is told to the next fsync. If nothing can be dropped, the FILL waits until room is made. Nobody's touch is ended for what others touched. A new object is refused (Busy: libc copies) only past SHARED_MAX. An object made for a request whose client copy cannot be made is removed at once.

**libc** (`map_shared` in mmap.c, `__taaj_file_share` and `__taaj_hold_sync` in descriptors.rs).
- `mmap(MAP_SHARED)` of a file maps the object whole and returns the place `offset` into it.
- **The hold is no descriptor**: a duplicate of the open file's channel (`File::share`), kept in the mapping's entry. It is not in the descriptor table, so posix_spawn never gives it to a child, and the program's close, dup2 or closefrom cannot close it. munmap unmaps first, then closes the hold: the service writes back at that close, with every write through the mapping already in the pages.
- **msync(MS_SYNC)** asks the service through the hold for a sync (a STAT with `STAT_SYNC`): dirty pages written, committed, and a write-back error since the last told returned (EIO). **fsync** of any descriptor of the file asks the same. MS_ASYNC does nothing more: read() already sees the bytes.

**Truncate under a mapping: no SIGBUS, zeros** (unchanged): a cut puts zeros past the new end into the pages there; what a mapping writes past the end is never written back.

**What the design keeps of the system's rules.**
- The pages are the file service's, as swap's are swapd's: it makes the object, is its pager, and is charged for it.
- The kernel answers only its own pager's questions about its own object: PAGER is a right of the handle MEMORY_PAGED returned, not of any writable mapping.
- A program gets a writable handle only on a channel the service would let it write the file through. The hold is a capability the program already has (its open file), not a name or a process id.

## K212: files of 16 MiB or more, and mmap's room

**Where 16 MiB came from.** `taaj::images` asks the file service for a program's image in MAPs of MAP_MAX (4 MiB, the most the service reads before it answers anyone else), at most SHARED_PIECES (4) of them: 16 MiB, as much as the service keeps of copies at once (`mapcache::CACHE_MAX`). A file of 16 MiB or more was read whole by its starter (images-1 keeps those up to 8 MiB per spawner, `ENTRY_MAX`).

**What changed it.** j29-paged-1 asks first for a paged image of any file past one MAP (MAP_PAGED, `paged_image`): none of it read, each page when touched, and counted against nobody, so it needs no room in the MAP budget. On TaajFS (the system disk), a program of any size up to PROGRAM_IMAGE_MAX (512 MiB, the kernel's bound on an image) now starts paged: rustc, 178 MB, read 12% of its pages (j29-paged-1's table). The 16 MiB bound remains only where MAP_PAGED is refused - a store that cannot hold a file's old bytes (none that shares copies today), or 256 pagers at once (PAGERS_MAX) - and then the file is read as before.

**mmap's room**, after this branch:
- A private mapping past 4 MiB: a clean paged object, up to PAGED_MAX (4 GiB, `abi::MEMORY_MAX`), in no budget.
- A private mapping up to 4 MiB: a sealed copy in MAP_BUDGET (32 MiB), which programs' images may use too. k212-images-2 gave images a room of their own (PROGRAM_BUDGET); keeping images out of MAP_BUDGET altogether still needs what fs cannot know (which copies are still held).
- A shared mapping: its own room (`room_pages`, half of the service's limit past MAP_HEADROOM, counted in pages touched), up to PAGED_MAX.
- A mapping past 4 GiB (one memory object's most): refused by `__taaj_file_map` and `__taaj_file_share`, so libc reads it into reserved memory (RESERVE_MAX, 64 GiB of address room): whole. Not done (below).
- The address room a shared mapping takes is its object's size from the file's start, not only the mapping's: a 4 KiB mapping at offset 1 GiB of a 1 GiB file maps 1 GiB of address space, no memory.

## Eighth check

The eighth check found nothing that loses data. It raised two small items:
1. **A message on an object's channel too long for the buffer, or carrying handles** (BufferTooSmall) was left queued, and readiness is level-triggered, so the loop would wake forever. No kernel pager message is like that. *Fix:* it is now received whole (MESSAGE_MAX bytes, MESSAGE_HANDLES_MAX handles), its handles closed, and dropped with a log line. If even that fails, the loop stops.
2. **`lingering_failed` counted a later "never settled" note** made by `shared_write_back` on a request naming a lingering file's path. *Fix:* `Shared::never_settled` makes no note on a file that lingers already, since its note was made when it began to. *Test:* `a_lingering_files_never_settling_again_is_not_its_pages_failing`. A mutant that notes it anyway is caught.

**Tests:**
- fileserver: 291 + 7 + 3 passed (shared::tests 42).

**Reviewed (eighth check):** the diff read as a reviewer before the commit:
- The drain receives only after BufferTooSmall: the message is still at the head of the queue, so the larger receive takes that message.
- `never_settled` changes nothing for a file that does not linger: it notes DiskError as before.

Found nothing more.

## Seventh review

The seventh review found no real bug. It confirmed:
- the `lists_fit` arithmetic;
- each node closed once;
- PeerClosed as the only "gone" status;
- no spin;
- the retry running first.

Three small fixes:
1. **A receive error on an object's channel was taken for the object gone** (`shared_message`), which is the W3 pattern again: a live object dropped with unwritten pages. *Fix:* only PeerClosed is gone (`Shared::channel_gone`). Any other error is logged, and the channel is read again at its next wake. I checked that `retry_waiting`'s Filled::Gone comes only from a real gone: the object missing, `lose_page` false (PeerClosed only), or Supply::Gone (PeerClosed only). *Test:* `only_peer_closed_means_an_objects_channel_is_gone`.
2. **A node left to close was not seen by the timer.** The service's wait also ends for `closing_left()`; the pass then closes the node and nothing re-arms.
3. **The settle log goes by the file's own errors since it began to linger** (`lingered_at`, set at `linger`, after the note of its never settling; `lingering_failed`), not by the count around one write-back. A take that finds the object gone, or a page out of order (a kernel at odds), now notes DiskError for a file's object, so neither a sync nor the settle log says its pages were written. A detached object's pages go nowhere anyway. *Test:* `a_lingering_file_tells_whether_its_own_pages_failed`.

**Tests:**
- fileserver: 290 + 7 + 3 passed (shared::tests 41).

**Mutants:** 3, each applied alone, all caught:
- any receive error taken for gone (the old way);
- the linger count left unset;
- gone or out of order not noted.

**Reviewed (seventh review):** the diff read as a reviewer before the commit:
- The new DiskError note on Gone or out-of-order reaches only an object that is not detached. A held object cannot go: the service's strong handle keeps it.
- A receive error other than PeerClosed breaks out of the loop, and the channel is bound again for its next wake. Kernel messages fit the buffer (HEADER + a page), so no message stays stuck.
- The timer arm for a node to close fires once: the pass empties `closing`.

Found nothing more.

## Sixth review

The sixth review found no real bug. It confirmed:
- the kernel's grow charge and refund on every path;
- the linger lifecycle: no node kept twice, and its slot never reused while kept;
- the 20-tick timer, with no busy wake-ups;
- errseq, including descriptors that were dup'd, which are told once.

Its weaker points, each fixed:
1. **W1: `lists_fit` capped each grant, not the total.** `memory_used` already counts the earlier lists, so n grants reached 1-(7/8)^n of the room. *Fix:* the total of every object's lists (`Shared::lists_pages` × LIST_BYTES_PER_PAGE) is compared with an eighth of the room the service had for them. *Test:* `many_objects_lists_stay_within_the_eighth_all_together`.
2. **W2: a lingering file's object gone leaked its node.** `shared_remove` dropped the file without closing the node it lingered through, so the node, and a removed file set aside for it, stayed until a restart. *Fix:* `Shared::remove` keeps the node for the service to close (`take_closing`), and `shared_lingering` closes it. Shared counts as not empty while one is left. *Test:* `a_lingering_file_removed_leaves_its_node_to_close`.
3. **W3: a failed SUPPLY_TAKE_DIRTY was taken for the object gone** (this predates the fifth review). `KernelCalls::take_dirty` mapped every error to Gone, which `write_back` takes for settled. A transient error could end a linger with dirty pages unwritten and no error noted. *Fix:* only PeerClosed (the object gone) is Gone; any other error is Take::Failed, asked again as for a page moving. After SETTLE_TRIES it lingers with DiskError noted. *Test:* `a_failed_take_is_never_taken_for_settled`.
4. **W7: the log no longer says "not written" when the pages landed.** The error noted when a write-back never settled says only that the pages were not written then. When they are written later, the settle log says so ("written after all"), and says separately whether that error was told to anyone. A page that really could not be written is logged as such. The note itself stays: an fsync told EIO then was told the truth for that moment.
5. **W5:** Not done says a restart loses a lingering object's dirty pages.

**Tests:**
- fileserver: 288 + 7 + 3 passed (shared::tests 39).

**Mutants:** 5 hand mutants, each applied alone, all caught:
- each grant capped (the old way);
- the lists counted twice;
- a lingering file's node not kept to close;
- `is_empty` forgetting the nodes to close;
- a failed take taken for settled (the old way).

**Reviewed (sixth review):** the diff read as a reviewer before the commit:
- The new `Take::Failed` reaches no match but `write_back`'s: the enum's other users compare by variant.
- `shared_remove`'s callers all run where `shared_lingering` follows: after the request, the message, or the timer. So a node left to close is closed in the same pass, and the `is_empty` guard no longer skips it.
- The settle log compares the error count before and after its own write-back, so it never calls an older note new.

Found: `shared_retry` (which may find a lingering file gone) ran after `shared_lingering` in the request path. Its node then waited for the next pass. The retry now runs first.

## Fifth review

The fifth review confirmed the fourth's fixes: the charge and refund are symmetric; swapping the lists cannot use freed memory, because every reader goes under the lock; the premap, the guard fix and `mapping_allowed` are right; and a detached object cannot corrupt, hang, leak or fault forever. The coordinator accepted the detached-object limit (third item). It found one real bug and weaker points:

1. **A lingering object was not followed** (real). An object whose write-back never settled at the last close was kept with no holder, so `follow` skipped it. After `rm f; create f` (or `mv f g; create f`) its pages were written into the new f, and a new mapping of f was given the old object.
   - *Fix:* it lingers through its last holder's node, which the service keeps open (`Shared::linger`, the LINGER hold). `follow`, renames and removals treat it as a held file: a removed one waits in REMOVED until the node closes. Once its pages are written (`shared_lingering`) the node closes and the object is let go, if nobody else holds it.
   - *Tests:* `a_lingering_object_follows_its_file_and_never_writes_a_new_one_of_its_name` (give-up, close, rm, a new f: the new f keeps its bytes, the old pages reach REMOVED), and `a_lingering_object_another_holds_again_is_not_let_go_when_it_settles`.
2. **Lingering needs a timer.** A lingering object is tried again after every request, after every message on a shared object's channel, and, while nothing comes, every LINGER_TICKS (20 ticks) by the service's wait. What it writes there is committed at once. Shutdown and unmount have no hook (Not done).
3. **EIO per open file, as errseq.** Each open file open at an error is told once at its next fsync or msync; the service samples at OPEN. The settle log says when an error was told to nobody. The journal's errseq claim is corrected.
   - *Test:* `each_open_file_is_told_of_an_error_once_as_errseq`.
4. **Kernel: a grow is charged before it allocates.** The most a grow can cost is charged before `Room::new`, then settled under the lock: the object only grows meanwhile, so the cost then is never more. A refused or lost grow gives it all back. `grow_with` returns Ok(old lists) or Err(room unused), and the size is stored only when the lists are as long. The charge order is not host-tested: memory_object.rs is in the kernel binary and needs ipc objects; it is read, and exercised by every boot.
   - *Test:* the grow test checks Err for too-short rooms.
5. **A per-client limit on objects**: not possible here. The file service is told nothing of who sent a request (Not done says why, and what it costs: Busy, then libc copies).
6. **Accounts.**
   - *Swap:* swap pieces are made by the program whose heap they are (allocator.rs, swap.rs), so their lists are charged to it, not to swapd. That is SWAP lists without dirty bits, about 18 bytes a page: 4.5 MiB for 4 GiB of heap, 0.1%. Every program's default limit is the machine's free memory less a sixteenth (`account::default_limit`), so there is room.
   - *File service:* its limit is that default too. It pays for its FILE objects' lists and its MAP_PAGED (CLEAN) objects' lists (16 bytes a page; 4 MiB for a 1 GiB file).
   - *Fix:* all the shared objects' lists together may take only an eighth of what the service's limit leaves past MAP_HEADROOM and its own use (`lists_fit`, as /shm's objects), else Busy and libc copies. (The total since the sixth review: before it each grant was capped at an eighth of what the earlier ones left, so n grants reached 1-(7/8)^n of the room.) So mappings of big files never take the memory the service needs for its own work. The CLEAN objects' lists are not capped; they were small beside the cache in every boot.
   - *Test:* `lists_fit_in_an_eighth_of_the_room_past_the_headroom`.
   - No limit raised.
7. **Journal:** shared::tests was 32, not 34. The receiver's view of a detached object (last state until dropped, then zeros) is in Not done.

**Tests:**
- fileserver: 285 + 7 + 3 passed (shared::tests 36).
- kernel64: 783 passed (memory::paged 17).

**Mutants:** 8 hand mutants, each applied alone, all caught:
- a lingering object kept with no hold. This is the old way; the test then fails at its path staying "f".
- `end_linger` never letting go;
- `end_linger` letting go while another holds it;
- an untold error not told to the next open;
- an error told again and again;
- only the first open file told (the old take);
- the lists' budget the whole room;
- `grow_with` reporting a refusal as grown.

The timer and the OPEN sample are serve.rs's loop: read, and exercised by the boots.

## Fourth review

The fourth review confirmed the one-object design's core: SUPPLY_GROW's checks, overflow handling and ordering; the fault path's bounds; and the guard and STORE merging in every interleaving. It found these, two of them proven by failing host tests:

1. **Kernel: a mapping made while its object grew premapped pages past its end.** `map_memory` read the object's size twice without a lock and premapped every page in the list. A program growing its own FILE object on one thread while mapping it on another left entries outside the mapping, never removed and naming frames later freed; the failure path then unmapped a neighbour's entries. *Fix:* the size is read once; the premap takes only the mapping's pages (`Pages::premapped(count)`). *Audit:* every other reader of `size()`/`pages()` either reads it once or checks a bound before taking the pages' lock, which a growth only loosens; clean and mixed objects never grow. *Test:* `a_new_mapping_maps_at_once_only_its_own_pages_however_the_object_grew`.
2. **A give-up guard was dropped by a later write elsewhere in the page** (the reviewer's test: byte 20 went from W back to '.'). `written_in_place` dropped every guard waiting for a later message. *Fix:* an in-place write clears only the bytes it wrote; a guard's other bytes stay until the page is refilled, dropped, or written over there. A page found gone with nothing on its way forgets them (`forget_later`). *Test:* `a_give_up_guard_is_kept_by_a_later_write_elsewhere_in_the_page`.
   - The same give-up at close detached the object with dirty pages, and msync(MS_SYNC) after a given-up write-back said all was written. *Fix:* a write-back that never settles notes DiskError (EIO to the next fsync or msync). At the last close the object is let go only once its pages are written; until then it is retried once after each request (`shared_lingering`). Not host-tested: it is serve.rs's loop, and needs a kernel that never ends an eviction.
3. **A detached object served zeros to whoever got its handle.** *Fix, partial:* a program's handle has READ, TRANSFER (and WRITE), no longer DUPLICATE, so the program cannot keep a copy while giving one away.
   - TRANSFER has to stay: the service hands the handle over in a message, and the kernel moves a handle only with TRANSFER (ipc.rs `remove_all(.., TRANSFER, ..)`) and cannot take a right away on the way.
   - The first boot with TRANSFER dropped failed 17 clib mapping checks (no mapping could be made).
   - A program can still give its one handle away and close its hold; the receiver then maps a detached object (Not done). A full fix would need a kernel way to send a handle without its TRANSFER right.
4. **Detached objects bypassed the room cap** (the reviewer's test: 1000 pages filled with room 2) **and took SHARED_MAX's places.** *Fix:* their pages are the room's. They are dropped like any other: a detached object's dirty pages are taken and their bytes let go, since it is no file's, and that also keeps the third review's hang closed. A detached object frees its file's place in SHARED_MAX at once, with OBJECTS_MAX (128) bounding all objects, since each holds a channel and a binding. *Tests:* `a_detached_object_never_passes_the_room`, `a_detached_objects_pages_are_the_rooms_and_never_hold_it`, `a_detached_object_takes_no_files_place`.
5. **The page lists' kernel memory was free to their maker** (about 18 bytes a page against a 256 MiB kernel heap), and the service accepted a 4 GiB mapping of a tiny file.
   - *Fix:* MEMORY_PAGED charges `Pages::cost` of the lists to the maker's account before making them, refused (OutOfMemory) past its limit; SUPPLY_GROW charges the difference under the pages' lock; the object's drop gives it back.
   - `Pages::grow` became `grow_with`: the longer lists are allocated before the lock (`Room::new`), filled and swapped under it, and the old ones freed after it. A room too short for any list is not used, since it would allocate under the lock.
   - The service refuses (Busy: libc copies) a mapping reaching more than PAST_END_MAX (64 MiB) past the file's end rounded up to a page; LMDB and SQLite's -shm still map ahead of their files within that.
   - Lazy lists (made only as pages are touched) are not done: every structure indexes them by page.
   - *Tests:* `lists_cost_whole_pages_of_their_bytes`, `a_grown_object_keeps_its_pages_marks_and_counts_and_adds_clean_missing_ones` (now through `grow_with`, with too-short rooms), `a_mapping_reaches_at_most_its_margin_past_the_files_end`. The charge itself is in ipc.rs and memory_object.rs's Drop, which need a process: read, and exercised by every boot.
6. **Journal:** ROLLBACK, a store matching names without case, and a mapping's bytes past the old end are in Not done.

**Tests:**
- fileserver: 281 + 7 + 3 passed (shared::tests 32; 34 counted other modules' tests whose names hold "shared").
- kernel64: 783 passed (memory::paged 17).
- abi: 104 passed.

**Mutants:** 8 hand mutants, each applied alone, all caught:
- premap past the mapping;
- the lists' cost without dirty bits and STORE counts;
- a too-short room used under the lock;
- an in-place write dropping the whole guard;
- detached pages not counted;
- a detached object's dirty pages left dirty;
- a detached object taking a file's place;
- no margin past the end.

## Third review: one object per file

The third review cleared the kernel half again: SUPPLY_EVICT against write faults, take_dirty, user_pages, accounting and PAGER, the NOT_PLACED callers, and no interaction with MaK's `held_until` (SUPPLY_EVICT never holds; the conflict in memory_object.rs is two additions side by side, keep both). In the file service it proved three more data-loss bugs with failing host tests, plus a hang:

1. A `redo` overwrote a mapping write made after it was queued. It also grew without bound, and a detached object's entries were never drained.
2. A guard leaked after the service's own SUPPLY_EVICT and masked a later STORE that should have been written.
3. `make_room`'s write-back ran inside a `written` that had not finished, and reverted the request's write().
4. Hang: a detached object's dirty pages held the room, so every FILL of every shared file waited with no event to come.

**Why the design changed instead of a fourth patch.** All three rounds found bugs in one piece of machinery: several objects per file, each with its own copy of a page, reconciled by guards, redo and three-way merges against "the file now". That machinery also has a race no patch can close. Putting another object's bytes into a page (`put_back`, `redo`) is a blind write. A mapping that writes the same bytes just after the take loses its write, because the kernel has no write-if-unchanged.

- **What forced several objects.** A paged object's size is fixed when it is made, and the kernel maps an object whole, never a window of it. A mapping longer than the file's object, made while it lived, needed a new object. Programs do this: SQLite's WAL index grows its -shm file and maps each new 32 KiB piece, and LMDB grows its file under a large map.
- **A large fixed size does not work.** The kernel keeps a list entry per page (16 bytes, plus the dirty bits and STORE counts). A 4 GiB object would cost about 18 MiB of kernel memory however little is touched, and every mapping would take that much address space.
- **A growable object does work.** One new op, SUPPLY_GROW, makes a FILE object longer, never shorter. The lists grow under the pages' lock and the size is stored after them, so any page number below the size indexes every list. K288's per-page counts moved into `Pages` to grow with it; they were always used under that lock. The mappings made before keep their lengths:
  - a fault's page number comes from the faulting mapping's own range;
  - a take-out checks the mapping's start and object (`take_out_paged`), so no page past a shorter mapping is touched.
  
  The rest of the kernel half is as the reviews left it.
- **The service now** gives every mapping of a file the same object (`find`, then `lengthen`). Each page has one copy, so the merge between copies, `put_back`, `redo` and `defer` are gone, along with the second review's guard-plus-redo for a moving page in another object. A write-back takes the object's dirty pages and writes each where it differs from the file, except guarded bytes. `of_file` returns one index; `write_back` and `take_error` take it.

**The four, and what became of them:**
1. **Redo: gone.** There is no redo. The reviewer's `rv3_redo_after_drop_clobbers_a_later_mapping_write` needed two objects and has nothing left to test. Its one-object form, a write() that finds its page moving, is `a_write_that_finds_its_page_moving_is_never_undone_by_its_store_or_its_take`: the STORE that came, and a page kept after an eviction given up then taken by a write-back.
2. **Guard leak: fixed.** A guard ends when its message is read, when the page takes the write in place (Done), when a write finds the page not there with nothing on its way (`written_in_place(page, sent)`), when the service drops the page itself (`drop_oldest` on Evicted), and when the page is placed again (`supplied`). Its FILL came after every message of the page sent before it, so a guard left then is waiting for a message that will never come. *Tests:* `rv3_a_guard_left_by_an_eviction_given_up_goes_when_the_service_drops_the_page` (the reviewer's, adapted) and `a_guard_left_by_an_eviction_given_up_goes_when_a_write_finds_the_page_gone_or_refilled`.
3. **make_room inside `written`: fixed.** A `written` that finds a page moving guards it, puts in the rest of the range all the same, and only then returns Pending. While the caller reads the channel, every page of the range has the write or is guarded, and a write-back skips guarded bytes. *Test:* `rv3_make_room_inside_a_pending_written_undoes_the_write` (the reviewer's, unchanged, plus a check of the mapping's byte).
4. **Hang: fixed.** A detached object's pages are not counted in the room (`resident`), are never dropped by the service (their bytes would go), and its FILLs (zeros) are answered without room. *Test:* `a_detached_objects_pages_never_hold_the_room`.

**Weaker points:**
- `make_room` may drop a page whose write-back failed, and its bytes go, as reclaim's STORE of it would. The error is told to the next fsync. This is said in `make_room` and in the design above.
- **Guards are bounded.** There is one per page and count, a bit per byte, so a guard never covers a byte no write() changed. There are at most as many as messages on their way plus pages moving, and none outlives its use (above). *Test:* `guards_of_one_page_and_count_are_one_and_cover_only_written_bytes`.
- **receive's bound.** A taken message's copy waits at most 64 rounds (`COPY_ROUNDS`), each up to `user_pages`' 64 tries: 4096 fault-ins at most. Each needs another program to have taken the page back meanwhile; an address that is no writable memory fails at once.
- **The second review's write-back rate limit** stays undone (it would break read() coherence), and so does the per-client object limit (the service cannot tell clients apart).
- `shared_written` that gives up after SETTLE_TRIES no longer defers to a redo. The page stays guarded (Not done).

**libc and clib:** sys/mman.h now says every mapping of a file is one object grown to the longest mapping. clib's two-lengths case checks that a write through the longer mapping is in the shorter at once, with no request between.

**Tests:**
- fileserver: 277 + 7 + 3 passed. The multi-object tests went with the machinery and were replaced by one-object ones: a longer mapping sharing the object, a moving page's write never undone, the guard-leak and make_room cases, guard bounds, detached pages and the room.
- kernel64: 781 passed (`a_grown_object_keeps_its_pages_marks_and_counts_and_adds_clean_missing_ones`).
- abi: 104 passed.

**Mutants:** 15 hand mutants, each applied alone, all caught:
- lengthen a no-op;
- a refill keeps guards; the service's own drop keeps guards; a write that finds the page gone keeps them (it survived first, because a later refill cleared them anyway; the test now checks before any refill);
- `written` stops at the first moving page;
- a taken page ignores guards; a STORE ignores guards;
- guards never merged; a guard one byte too long;
- detached pages counted, dropped, or their FILL kept waiting;
- kernel grow without dirty marks, without STORE counts, or with new pages not Missing.

## Bugs found by second review

A second independent review passed the kernel half: dirty tracking, PAGER and the op encoding held under every race it checked. It found these in the file-service half. Each has a host test that fails on the code before the fix: shown by a hand mutant that puts the old behaviour back (below, mutants 22-35).

1. **Another object's STORE in flight undid an object's write-back** (proven by the reviewer). *Cause:* `write_back` stopped at a page that was moving, but `put_back` ignored what SUPPLY_WRITE answered for the other objects. O1's byte went to the file; O2's page, on its way out, did not get it; O2's STORE, made before, then wrote O2's old byte back over it, and O1's page was clean by then. *Fix:* `put_back` handles each answer as `written` does. Done drops guards; not there with a STORE on its way, or moving, sets a guard so that STORE skips those bytes. Moving also queues the bytes (`redo`), and they are put into the page before that object's next take, in case the eviction is given up and the page stays. `stored` is a real merge against the STORE's base: the base is the file now except where a guard is. *Tests:* `review_cross_object_store_in_flight_undoes_other_objects_write` (the reviewer's), `another_objects_store_already_sent_never_undoes_a_write_back`, `a_page_moving_that_stays_gets_the_other_objects_bytes_before_its_take`.
2. **FILLs and STOREs used a stale path after a rename that named another file.** *Cause:* `shared_message` never followed. `shared_after` followed only when the request named a mapped file. So `mv new dst` with dst mapped had a FILL read the new file into the old mapping and a STORE write old bytes into the new file. `mv dir dir2` made a FILL fail and end its toucher. *Fix:* `Shared::message` follows the holders' nodes before every FILL, STORE or DROP. serve.rs also follows after every request, whatever it named. *Test:* `a_message_follows_a_rename_that_named_another_file` (both cases).
3. **A program that mapped and touched a big file got everyone else's touches ended.** *Cause:* past the room, a FILL was lost (`Budget::Lose`), and nothing gave pages back before the machine was short. *Fix:* a FILL that finds the room full makes room (`make_room`). The service drops the oldest pages placed, across every object, itself (the new kernel op SUPPLY_EVICT). Clean pages go at once; when too few are clean, dirty ones are written back first. If nothing can be dropped, the FILL waits (`waiting`, `retry_waiting` after every message and request). A touch is no longer ended for others' use; `Budget` and `fill_budget` are gone. A new object is no longer refused because the room is full. *Tests:* `a_mapper_touching_everything_never_ends_anyone_else`, `a_fill_with_nothing_to_drop_waits_and_is_answered_once_room_is_made`, kernel `the_pager_drops_only_a_clean_page_that_is_there`.
4. **The room count drifted upward.** *Cause:* every Ok of a supply was counted, but the kernel answers Ok without placing anything when the page is already there (read-ahead racing a queued FILL). *Fix:* the kernel answers `pager::NOT_PLACED` then (0 when placed, as before, so old pagers are unchanged and an old kernel reads as placed). The service keeps a bit per page there (`present`): placed sets it, a STORE, DROP or its own drop clears it. A refill after a DROP counts again. *Test:* `only_pages_the_kernel_placed_are_counted`.
5. **Hard links: identity was fixed when the object was made.** *Cause:* `SharedFile::identity` was None for a file with one name. After `ln A B`, a write() through B fell back to comparing paths, was missed, and stale dirty bytes undid it. *Fix:* identity is asked of the store at use time for the object's current path (`same_file`); no identity is kept. The reverse case was checked too. The node table sets the opened name aside with a rename (`set_aside`), so the file keeps its inode and its other names. The object follows to /.taaj-removed/N, and B still finds it by identity. *Test:* `a_second_name_given_after_mapping_finds_the_object` (both cases, on a store with hard links).

**Weaker ones:**
- **A failed take's copy** left a window where reclaim could see the page clean. Now the copy to the pager's buffer happens while the page is still Evicting, and on failure the page is Present and dirty in one step (kernel test `a_take_whose_copy_failed_is_dirty_again_before_anyone_sees_it`).
- **receive's message lost** when the copy's retries ran out. A taken message is now copied with waits again (`copy_to_user_waiting`, bounded at 64 rounds of `user_pages`' 64 tries).
- **`shared_written` giving up** after SETTLE_TRIES left old bytes in a page. The rest is now queued (`Shared::defer`) and put in before that object's next take.
- **Journal nit:** a give-back value is refused from 65537, not 65536 (fixed above).
- **Not done: the write-back rate limit.** Skipping a take for some milliseconds would let a read() return bytes older than what a mapping wrote, which is the coherence this branch exists for. A take that finds nothing dirty costs one call and no shootdown; shootdowns happen only for pages written again since the last take.
- **Not done: a per-client object limit.** The file service cannot tell clients apart: messages carry no sender, and programs often share the root channel. Past SHARED_MAX objects, a mapping is refused with Busy and libc copies, which is the old private-copy behaviour, not a failure. A real limit needs the kernel to name a channel's sender.

## Bugs found by review

An independent review of the first design found eight; each now has a host test that fails on the first design's behaviour (shown by a hand mutant that puts that behaviour back, below) and passes on this one.

1. **Two objects of one file: one object's stale page undid the other's write.** *Cause:* write-back compared each page there with the file and wrote every difference - an object whose page was merely old wrote its old bytes over what the other object (or a write()) had put in the file. *Fix:* only dirty pages are written (the kernel's marks), merged three ways with the file, and the result put into every object's page there. *Test:* `two_objects_of_one_file_a_stale_page_never_undoes_the_others_write`; clib "two shared mappings of a file, the second longer".
2. **A write() past the end left a mapping's bytes in the hole.** *Cause:* `changed_range` gave a WRITE its own range only; the pages between the old end and the write kept what a mapping had written past the end, and the next write-back wrote it into the hole. *Fix:* `changes` adds the range between the old end and the new for any request that moved the end. *Test:* `a_pwrite_past_the_end_leaves_no_mapping_bytes_in_the_hole`; clib "no mapping's bytes in the hole a write() past the end made".
3. **Two writes in one commit group: the second never reached the pages.** *Cause:* `shared_after` returned early when the size and change stamp were as before, which they are for a second write in the same commit. *Fix:* by the request's op (`changes`), not by size and stamp. *Test:* `two_writes_in_one_commit_both_reach_the_pages`.
4. **Stream writes (`take_from`) skipped `written`.** *Cause:* output streams write the file between requests, outside the hooks. *Fix:* `shared_stream_before` writes the dirty pages back before the stream's bytes are added, `shared_stream_after` puts the bytes added into the pages. *Test:* `a_stream_append_while_mapped_is_kept`; clib "the stream's bytes are in the file and in the mapping" (`>>` through posix_spawn).
5. **A file replaced (rename-over, unlink and create) got the old file's pages.** *Cause:* objects were matched by path, `Store::identity` is None for a single-name TaajFS file, and a removal or rename over was only noticed by path. *Fix:* each object follows its holders' nodes (`follow`): the node table sets a replaced file aside, so its objects go with it and are detached when no holder's node resolves. *Test:* `a_file_renamed_over_or_recreated_is_another_file`; clib "the saved file has its own bytes, none of the old mapping's".
6. **Any holder of a writable mapping could act as the pager.** *Cause:* the kernel's pager calls needed only WRITE, which a writable mapping's handle has: MEMORY_SUPPLY's lose ended other programs' touchers, an unasked supply replaced a page under the service, and MEMORY_PAGED_ACCESS with write=0 read page bytes through a handle that had only WRITE. *Fix:* `rights::PAGER`, given only by MEMORY_PAGED for a FILE object; every pager op on a FILE object needs it (`pager_of`); the program's copy never has it; the read op is gone (the service takes dirty pages instead). *Test:* kernel `cap::the_pager_right_is_not_in_all_and_a_mapping_handle_never_gets_it`.
7. **msync(MS_SYNC) said success when write-back failed.** *Cause:* errors of `write_back` were dropped; fsync was a STAT. *Fix:* the error is noted on the object and told once, to the next sync (`STAT_SYNC`): msync and fsync return EIO. *Test:* `a_write_back_that_failed_is_told_to_the_next_sync_once`.
8. **The hold `dup(fd)` had no close-on-exec, and closefrom or dup2 could close it.** *Cause:* the hold was an ordinary descriptor. *Fix:* the hold is no descriptor at all: a duplicate of the open file's channel kept in the mapping's entry, closed at munmap. No child is given it; no close of the program's reaches it. *Test:* clib "a shared mapping takes no descriptor", "a child is given no descriptor for a shared mapping's hold", and `clib share-close` (maps, dup2 over the descriptor, closes every descriptor up to 255, writes, unmaps: the bytes reach the file).

## Bugs

The first design's (1-3), then the rework's own (4, 5).

1. **A host test asked for the wrong range** (my test, not the code). *Evidence:* `a_page_moving_is_asked_again_and_its_store_guarded` failed on its first run, "page 0 only". *Cause:* `written(40, PAGE)` reaches page 1. *Fix:* `PAGE - 40`. *Proof:* it passed, and the first design's mutants 4 and 5 killed it.
2. **A mutant survived: `written` putting the file's bytes from the page's start, not the write's** (mutant 14). *Evidence:* the first mutant run. *Cause:* no test had a mapping write the same page while the write() was served: from the page's start the file's bytes equal the frame's, so nothing showed. Under real concurrency it would undo a mapping's write to the same page made between the "before" write-back and the "after". *Fix:* `a_write_reaches_every_page_there_and_only_its_bytes` writes through the mapping between the two. *Proof:* mutant 14 killed. (The test went with the first design's write-back; the rework lost it, and its mutant survived again - bug 4 below.)
3. **The 64 MiB mapping in clib would have been a second object** (found by reading my own test before booting). *Evidence:* clib mapped 3 pages first, then 64 MiB; the second is longer than the first object, so it gets its own, and "the same pages as the others" would hold only at the next request. *Fix:* the design says so (two objects agree at each request, and sys/mman.h says it); `shared_before` makes them agree there; clib maps the 64 MiB first, the common order (a file mapped whole, then parts).
4. **The rework dropped the test of `written`'s range** (found by the mutant run). *Evidence:* "`written` from the page's start" survived. *Cause:* the first design's test of it compared pages with the file and went with that code. *Fix:* `a_write_puts_only_its_own_bytes_into_a_page_a_mapping_writes_meanwhile`. *Proof:* the mutant is caught.
5. **SUPPLY_TAKE_DIRTY's answer could read as an error** (found reviewing the staged diff). *Evidence:* the object's sent count was put at bits 32-63; from 2^31 STOREs and DROPs on, the answer's top bit is set, and `abi::decode` takes a negative word for an error code. *Fix:* the answer carries the count's low 31 bits (`pager::TAKE_SENT_MASK`), and the service compares its own count under the same mask. *Proof:* `pager::take_tests` (round trip, never negative, the wrap).

## Tests, mutants

**Host:**
- fileserver `cargo test --release`: 266 + 7 + 3 passed. `shared::tests` (17), on a model of the kernel's side (objects with dirty marks, moving pages, per-page and per-object STORE/DROP counts, a STORE queue) and a store that can be made to fail: the review's eight bugs (above); a clean page never written back however stale; a write() putting only its own bytes into a page a mapping writes meanwhile; a fill (file bytes, zeros, read-ahead only of new pages); a STORE within the file and a cut file never grown; a cut putting zeros in the pages there; a STORE older than a write kept from undoing it; a moving page asked again and its STORE guarded, and its guard dropped once written in place; write-back waiting for a STORE on its way and for a dirty page moving; holders, finding, letting go, the room and the fill budget; the bytes each op changes.
- kernel64 `cargo test --lib` (x86_64 Linux): 778 passed. New: `memory::paged::dirty_tests` - a read maps a clean page read-only and the first write marks it; **the race**: two writers and a reader map a dirty page; one take runs (begin, each mapping's take-out, copy and end) with two writes, by either writer, put before any of its steps or after all - every placement; in each case the pager's copy has every byte written or the page is marked for the next take (which then has it), no write is left waiting, and every mapping reads the frame's bytes; a dirty page on its way out is moving, and its eviction clears it. `cap::the_pager_right_is_not_in_all_and_a_mapping_handle_never_gets_it`.
- abi `cargo test --release`: 104 passed (`pager::take_tests` new). kernel64 `cargo check --release` for x86_64 and AArch64; user `cargo check`/`clippy --bin fs`, libc `cargo check`: nothing new.

**Hand mutants** (each applied alone, its tests run, the file restored; runner kept out of the tree): 21 of 21 caught.
- fileserver/src/shared.rs: 1. the merge takes a stale page whole (bug 1); 2. no hole range (bug 2); 3. a write's range only when the size moved (bug 3); 4. an APPEND's range at its number; 5. WRITE_FROM's length from the wrong word; 6. no propagation to the other objects; 7. follow never detaches (bug 5); 8. follow never moves the path; 9. identity ignored; 10. let_go leaves it attached; 11. no STORE-count check at the scan's end; 12. a write-back error never noted (bug 7); 13. the error told every time; 14. an in-place write not counted against STOREs; 15. `written` from the page's start, not the write's (survived the first run: no test had a mapping write the page between the two halves of a request; `a_write_puts_only_its_own_bytes_into_a_page_a_mapping_writes_meanwhile` added, caught).
- kernel64/src/memory/paged.rs: 16. a clean page mapped writable on a read; 17. premap writable for a clean page; 18. an upgrade not marking; 19. begin_clean leaving the mark; 20. begin_clean taking without Evicting (a write races the copy); 21. an eviction leaving the mark.
- Not host-testable, so not a host mutant: `pager_of`'s PAGER check (ipc.rs needs a process); covered by the cap test of the right and by reading.

**After the second review:**
- fileserver: 274 + 7 + 3 passed; `shared::tests` has 8 more: the review's five bugs, a STORE already sent, a page that stays, and a FILL that waits.
- kernel64: 780 passed, 2 more in `memory::paged::dirty_tests` (the pager's drop, a failed take). abi: 104.
- Hand mutants 22-35, each applied alone, all caught:
  - put_back: no guard on a moving page; no redo; no guard for a STORE on its way (survived first; `another_objects_store_already_sent_never_undoes_a_write_back` added, caught);
  - write_back: redo not done first;
  - `message` without follow;
  - fill: no room made; a FILL with no room not kept waiting;
  - make_room: dirty pages never written back; a kept page forgotten;
  - a page counted again when there; a page left marked after it went;
  - identity not asked at use time;
  - kernel: a dirty page dropped; a failed take left clean.
- The first run's mutants 8 and 10 were rewritten for the changed code (both still caught). Mutant 9, "identity ignored", is replaced by the use-time one.

**C (clib's `shared_mappings`, in boot64-test):** as before, plus `shared_mappings_reviewed`: an atomic save (a new file renamed over the mapped one: the saved file keeps its bytes, the old mapping keeps the old file, a new mapping shows the new); `>>` into a mapped file from another program (posix_spawn, O_APPEND: an output stream), the bytes in the file and the mapping, a write through the mapping after keeping them; two mappings of different lengths (two objects then; one object grown since the third review, and a check that a write through one is in the other at once): each sees the other's write after a request, the older page never undoing the newer write, both writing one page and both kept; a write() past the end leaving zeros in the hole in the file and in both mappings; a shared mapping taking no descriptor, and a child given none for it; `clib share-close` mapping the file, dup2 over its descriptor, closing every descriptor to 255, writing, unmapping: the bytes reach the file.

**C (mmappaged's shared part, in paged64-test and aarch64-paged-test):** unchanged.

## Not done

- **SIGBUS** past a file's end: zeros instead (above). TheTaaJ's pagers can end a toucher ("a page lost") but not send it a signal it may catch.
- **A file over 4 GiB** mapped is still read into reserved memory whole: one memory object is at most MEMORY_MAX. Pieces of several objects in one mapping would need the kernel to map an object at an offset of a reservation.
- **A detached object's pages** are never written to the file again, and its pages read zeros once dropped. Since the fourth review a program's handle cannot be duplicated, but it can still be moved once: a program that gives its one handle to another and closes its hold leaves the receiver mapping a detached object. Otherwise only a program that let go of its own hold, or one whose file is gone with nowhere to set it aside, maps one. Linux would keep writing the file. A full fix needs the kernel to send a handle without TRANSFER, or the service to follow a file it no longer holds.
- **A write() whose page never stops moving** (a kernel that lost an eviction: SETTLE_TRIES, 10,000 yields) is left guarded until the page is refilled, dropped or written over there: its old bytes never reach the file, but its mappings show them until then. A write-back that never settles notes DiskError, so the next fsync or msync(MS_SYNC) gets EIO. At the last close it keeps the object held, retried once after each request, instead of detaching it with dirty pages; while it lingers, a rename of its file is not followed (no holder's node is left).
- **Errors, Linux-like, not more**: a page that could not be written is clean after its take (its bytes are kept only in the mapping). Since the fifth review the error is told as Linux's errseq tells it: once to each open file that was open at the error, at its next fsync or msync. An open made after someone was told is not told; an open made while nobody was told yet is. An error told to nobody when the object settles is in the service's log. A program that never syncs only sees that log line.
- **Hard links**: the object follows the node it was opened through; a write() through another name of the file is matched by `Store::identity`, asked when needed (a name given after the mapping counts).
- **A FILL waiting for room** is tried again after every message and request the service handles. A service with nothing else to do leaves it waiting until the next event (a STORE or DROP from reclaim, a close). It can only happen when every page there is dirty again or moving at once.
- **A per-client limit on objects** (the fifth review asked for one, 16 per client): the kernel tells a service nothing of who sent a message, and a root channel is shared by every program the registry gave it to. So the file service cannot tell clients apart, and one program can fill OBJECTS_MAX with detached objects, each kept by a live mapping of its own. Others are then refused (Busy) and libc copies: slower, not wrong. Each such object's lists are charged to the file service and bounded by `lists_fit`. A fix needs a sender identity from the kernel (K103's accounts are per process, not told to the receiver).
- **A write-back rate limit**: see the second review's weaker items.
- **Shutdown and unmount**: the file service has no hook that runs at shutdown or unmount before the disk goes. Dirty pages are written at each sync, at each request about the file, at the last close, and while lingering on a timer, but not at a shutdown with mappings still live. A program's own msync or munmap before it ends is what makes them safe, as on Linux without a clean unmount.
- **The receiver of a detached object** (a handle given away, the hold closed): its mappings show the pages' last state while they are there. Once the room drops them, they read zeros. Nothing of its writes reaches the file.
- **Writes the hooks do not see** (the fourth review). `shared_before` and `shared_after` run for requests on the file service's channels about a path they resolve:
  - **ROLLBACK or a snapshot restore** under a mapped file changes it without them. The pages there keep the newer bytes and are written back at the next request about it, undoing the rollback for those pages.
  - **On a store that matches names without case**, a write through a name that differs only in case finds no object: `of_file` compares paths, and `Store::identity` is None for a file with one name. The write goes to the file but not into the mapping's pages, and the mapping's dirty pages are not written back first, so a later write-back may undo it. TaajFS matches names exactly.
- **Bytes a mapping wrote past the file's old end are dropped** when the file grows over them: a grow puts the file's bytes (zeros, or what the write put there) into the pages between the old end and the new, over the mapping's. As on Unix, a mapping never makes a file longer, and such bytes were never the file's.
- **Page lists cost their maker** (the fourth review): `Pages::cost` (16 bytes an entry, a dirty bit, a 2-byte STORE count) is charged when a paged object is made or grown, refused past the account's limit. They are not made lazily: every page's entry exists from the start, as before.
- **A file service restart** (K146) loses the objects: a mapping's next touch of a page not there ends the program (its pager gone), and what was there is not written back. A lingering object's dirty pages, whose write-back never settled, are lost the same way. As j29-paged-1's paged objects; the cure is K88's for every pager.
- **`pager_of`'s check has no host test** (it needs a process); the right itself is host-tested (cap), the check is read, and a boot test of a program trying MEMORY_SUPPLY on its mapping's handle would need libc to hand that handle out, which it does not.
- **msync's error test**: clib has no way to make the system disk refuse a write on demand; the error path is host-tested (`a_write_back_that_failed_is_told_to_the_next_sync_once`).

## Testing note

**Reviewed:** the rework's diff read as a reviewer before each commit - the kernel's take (mark cleared and page Evicting under one lock before any take-out; the copy only after every mapping's entry is gone and its CPUs told; a failed copy re-marks), the upgrade path (tables lock held from the touch to the new entry, so a take waits for it), `pager_of` on every MEMORY_SUPPLY path including a lose, the DROP's count kept with the STORE's; the service's merge (a byte written only where a taken page differs from the file now), the order of write-back and `written` around every request and stream, `follow` before every lookup, the orphan object on a failed client copy, libc's hold closed after the unmap on every path. Found: the survived mutant (bug 4), the take answer's sign bit (bug 5), and two clib checks of my own that would have been weak (a descriptor count by "the next number", a dup2 from descriptor 0 a child may not have) - rewritten before any boot.

**Reviewed (fifth review):** the diff read as a reviewer before each commit:
- **kernel:** two grows at once still charge `cost(final) - cost(first)` in all: each settles against the size it finds under the lock. Every path that does not grow gives back all it charged.
- **service:** a lingering object's node is kept open only by `shared_released` returning true, and closed only by `shared_lingering` after `end_linger`. `nodes.close` then removes a file set aside in REMOVED, if no other node has it. A lingering object stays `held`, so a new mapping of its file is given it, and a later settle does not let it go while that holder is open. The idle path commits what it wrote. The OPEN sample runs only when shared files exist.

Found:
- `shared_lingering` asked the time (a system call) after every request, even with nothing lingering. It now returns first.
- A lingering object detached by `follow` (its file removed with nowhere to set it aside) settles at once: a detached object's pages are taken and discarded.

**Reviewed (fourth review):** the diff read as a reviewer before each commit:
- **kernel:** `map_memory` uses the one size it read for the allocation, the alignment and the premap, and the failure path unmaps only below the failing page, which lies inside the mapping. `grow` allocates the room before the lock, decides and charges under it, and frees outside it on every path, including a refused charge and a lost race. The charge at MEMORY_PAGED is given back if making the object fails, and Drop gives back the cost of the length the lists have then, the invariant being charged = cost(length). MEMORY_PAGED is the only maker of paged objects.
- **service:** `written_in_place` clears only the written bytes of guards later than `sent`, and drops guards left empty. A write-back that never settles notes DiskError, and `shared_let_go` never detaches unwritten. `shared_lingering` tries once per request. The program's handle rights are READ, TRANSFER and maybe WRITE.

Found:
- My first version also dropped TRANSFER. boot64 failed: every shared mapping was refused, because the kernel moves a handle in a message only with TRANSFER. TRANSFER is back, and bug 3 is fixed only in part (above).
- libc never duplicates the handle, and fork is ENOSYS, so DUPLICATE is not needed.

**Reviewed (third review: one object per file):** the diff read as a reviewer before each commit:
- **kernel:** `grow` checks `file` and MEMORY_MAX before the lock, then compares and grows under it and stores the size after the lists (Release; readers Acquire). Every list access is still under the pages' lock. Every `pages()` bound only gets looser over time, which is safe for a lookup that then takes the lock. `reclaim::take_pages` reads `pages()` once per pass. `take_out_paged` matches the mapping's start and object, so a page past a shorter mapping is never touched. MEMORY_SIZE reports the current size, and libc never uses it for a shared mapping (mmap.c keeps its own length).
- **service:** `find` and `of_file` give at most one attached object per file. `lengthen` is called before the handle is duplicated, and a failure is refused with Busy (libc copies). Every Found answer in `written` is handled. A guard's mask never reaches past the write. `write_page` reads the file now and writes only differing, unguarded bytes within the file. No redo, defer or put_back is left in serve.rs or shared.rs.

Found: the survived mutant (the NotThere clear was hidden by the refill clear; the test now checks between them). I also lost one test edit of my own while the mutant runner restored the file; I reapplied it and re-ran the mutant.

**Reviewed (second review's fixes):** the diff read as a reviewer before each commit:
- the kernel's drop: clean and Present checked under one lock with Evicting set; the mappings snapshot taken after that; the frame freed only if still Evicting at the end; the account uncharged;
- the failed take marked dirty in the same lock as Present again;
- the receive copy loop bounded;
- the supply answer compatible both ways;
- the service: every SUPPLY_WRITE answer in `put_back` handled; redo done before any take; follow at each message and after each request; `make_room` writing back by file groups, never one object alone (which would leave another object's clean page stale); waiting FILLs deduplicated and retried; the age list compacted; identity asked at use time;
- serve.rs: an object found gone by a retry is removed.

Found: the survived mutant 24, and that `shared_after` looked up objects by the path after the request, which a rename by that request had changed. It now keeps the ids it found before.

**Boots after the eighth check, each passed** (kernel 12d3b857, TheTaaJ 0023b5234), one at a time:
- boot64-test: "library: 763 checks, all passed".
- quickboot64-test: 2.091 s to the shell.

No lingering, dropped-message, read-failure or write-back error line in either.

**Boots after the seventh review, each passed** (kernel 12d3b857, TheTaaJ 44ef1eb30), one at a time:
- boot64-test: "library: 763 checks, all passed".
- paged64-test: mmappaged's "16 pages written through one mapping, seen in another and by pread; a pwrite seen; kept after munmap: 0 wrong".
- quickboot64-test: 3.999 s to the shell. The host's load was 14-15, with five QEMUs of other lanes running; it was 1.611 s on the commit before, and nothing in the boot path changed.

No lingering, read-failure or write-back error line in any of them.

**Boots after the sixth review, each passed** (kernel 12d3b857, TheTaaJ 1f1c9d23a), one at a time:
- boot64-test: "library: 763 checks, all passed".
- paged64-test: mmappaged's "16 pages written through one mapping, seen in another and by pread; a pwrite seen; kept after munmap: 0 wrong".
- fsbench64-test.
- quickboot64-test: 1.611 s to the shell.

No lingering or write-back error line in any of them.

**Boots after the fifth review, each passed** (kernel 12d3b857, TheTaaJ 30997c7f7), one at a time:
- smp64-test.
- boot64-test: "library: 763 checks, all passed"; "/clibtwo: its shared object let go: 2 of its 4 pages read".
- paged64-test and aarch64-paged-test: mmappaged's "16 pages written through one mapping, seen in another and by pread; a pwrite seen; kept after munmap: 0 wrong"; "/mapped.big: ... 256 of its 1544 / 1543 pages read".
- fsbench64-test, dynpaged64-test, swap64-test.
- quickboot64-test: 1.600 s to the shell.

No "never settled", "could not be written back", "written after all" or "told to nobody" line in any of them: nothing lingered.

**Boots after the fourth review, each passed** (kernel e726ac9b, TheTaaJ 1890ffead), one at a time:
- smp64-test: passed on its own, and again inside boot64-test.
  - The first boot64-test run failed in its smp64 step: a watchdog NMI in `threads::reap` in the threads self-test's "churn" thread, with 2 CPUs. That code is untouched here, and other lanes see the same flake. The rerun passed.
- boot64-test: "library: 763 checks, all passed". "/clibtwo: its shared object let go: 2 of its 4 pages read".
  - The run before this, with TRANSFER dropped from the program's handle, failed 17 clib mapping checks; 1890ffead puts TRANSFER back.
  - Its other miss there, "dev started", was serial interleaving: the log line read "dev started[dev] ready".
- paged64-test and aarch64-paged-test: mmappaged's "16 pages written through one mapping, seen in another and by pread; a pwrite seen; kept after munmap: 0 wrong"; "/mapped.big: ... 256 of its 1544 / 1543 pages read".
- fsbench64-test, dynpaged64-test, swap64-test.
- quickboot64-test: 2.082 s to the shell, on a busy host where other agents held all five boot slots.
- aarch64-test: "all passed"; its KERNEL STACK OVERFLOW lines come from its fault boots.

No "never settled", "could not be written back" or "written after all" line in any of them.

**Boots after the third review (one object per file), each passed** (kernel 0aed29cd, TheTaaJ 4f8094306), one at a time:
- smp64-test.
- boot64-test: "library: 763 checks, all passed". The new check is "two mappings of different lengths are one page". "/clibtwo: its shared object let go: 2 of its 4 pages read" appears once, where the second design printed two objects. "/clibshared: ... 67 of its 16384 pages read" is as before.
- paged64-test and aarch64-paged-test: mmappaged's "16 pages written through one mapping, seen in another and by pread; a pwrite seen; kept after munmap: 0 wrong"; "/mapped.big: ... 256 of its 1544 / 1543 pages read".
- fsbench64-test, dynpaged64-test, swap64-test.
- quickboot64-test: 1.689 s to the shell.
- aarch64-test: "all passed"; its KERNEL STACK OVERFLOW lines come from its fault boots.

No "never settled" or "could not be written back" line in any of them.

**Boots after the second review's fixes, each passed** (kernel d906aaf6, TheTaaJ 9890b32df), one at a time:
- smp64-test.
- boot64-test: "library: 762 checks, all passed", with "/clibshared: ... 67 of its 16384 pages read" as before.
- paged64-test and aarch64-paged-test: mmappaged's "16 pages written through one mapping, seen in another and by pread; a pwrite seen; kept after munmap: 0 wrong"; "/mapped.big: ... 256 of its 1544 / 1543 pages read".
- fsbench64-test, dynpaged64-test, swap64-test.
- quickboot64-test: 1.632 s to the shell.
- aarch64-test: "all passed"; its KERNEL STACK OVERFLOW lines come from its fault boots.

No "never settled" or "could not be written back" line in any of them.

**Boots of the rework, each passed** (kernel 61b3344e; x86_64 under KVM, AArch64 under TCG), one at a time:
- boot64-test (smp64-test first, 20 CPUs): "library: 762 checks, all passed" (the 6 skipped are long double's, as before), with `shared_mappings_reviewed`; the file service's let-go lines: "/clibshared: ... 67 of its 16384 pages read", "/clibsaved: ... 1 of its 1" and the replaced file's under "/.taaj-removed/0: ... 1 of its 1" (the old file's object followed it there), "/clibappended", "/clibtwo" twice (two objects, 1 of 1 and 2 of 4), "/clibheld".
- paged64-test and aarch64-paged-test: mmappaged's "16 pages written through one mapping, seen in another and by pread; a pwrite seen; kept after munmap: 0 wrong"; "/mapped.big: its shared object let go: 256 of its 1543 pages read" (AArch64).
- fsbench64-test, dynpaged64-test, swap64-test (160 MiB written and read back), quickboot64-test (1.569 s to the shell), aarch64-test ("all passed"; its KERNEL STACK OVERFLOW lines are its fault boots').

**Boots of the first design, each passed** (x86_64 under KVM, AArch64 under TCG):
- boot64-test (with smp64-test before it): clib's `shared_mappings`, "library: 744 checks, all passed"; the file service's "/clibshared: its shared object let go: 67 of its 16384 pages read" (the 64 MiB object) and "2 of its 2 pages read" (the last child's).
- paged64-test and aarch64-paged-test, with mmappaged's shared part: "16 pages written through one mapping, seen in another and by pread; a pwrite seen; kept after munmap: 0 wrong"; 256 of 1544 (1543 on AArch64) pages read.
- quickboot64-test (first and last), fsbench64-test, aarch64-test, dynpaged64-test, swap64-test.
- A first boot64-test run stopped when the host stood still for a minute ("the machine stood still", the disk's driver timed out, the watchdog reset it) under a load of 22, before clib ran; the next run passed. Another first try died building: /tmp (a shared RAM disk) full; the C compiler's files now go to the worktree's build/tmp (TMPDIR).

**What to try by hand:**
1. `with programs clib`: "library: N checks, all passed" and, from fs, "/clibshared: its shared object let go: (a few dozen) of its 16384 pages read".
2. `with files mmappaged /bin/pagedprog`: two "0 wrong" lines.
3. A program that cuts a file (ftruncate) under its own shared mapping of it: the mapping reads zeros past the new end, and the program goes on (clib does it).
4. In an editor that saves by writing a new file and renaming it over the old one, with the file mapped shared by another program: the saved file has the editor's bytes, and the mapping keeps the old ones (clib's "atomic save").
5. `echo more >> file` while a program has `file` mapped shared: the mapping shows the line once the file service has taken it in (before it serves anything else), and the file keeps it when the program writes through its mapping again.

Automated: boot64-test (clib), paged64-test and aarch64-paged-test (mmappaged), the host tests in fileserver (`shared::tests`, `nodes`), kernel64 (`memory::paged::dirty_tests`, `in_place_tests`, `cap`) and abi (`pager::take_tests`).
