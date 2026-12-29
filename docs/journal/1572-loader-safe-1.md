# loader-safe-1: imaged copies what it is handed by MEMORY_READ with a deadline - a disk that stopped answering, or a page its file service cannot read, is an error of one start, never imaged's wait or end

*Journal entry · TheJat-WSL, 2026-12-27. On stack-night-3 (767bf285d). TheKernel: MEMORY_READ's fifth word. The open items of clean-pager-1's review.*

## Step 0: what was there

- **The items** (clean-pager-1's review, left open):
  1. a stuck USB TaajFS disk, paged by mnt, holds up imaged, so every program start waits;
  2. a bad or crafted block makes fs or mnt call `memory_lose`, and K294 then ends imaged when it touches that page;
  3. Prepare's file is not checked as sealed - a race, and undefined behaviour of a `&[u8]` over memory the asker can write;
  4. WrongType Prepares can flood imaged's log.
- **imaged** is one thread. Prepare mapped the program's file with `memory_map_trusted` (TRUSTED_PAGER: a file service's clean object or an alias of one) and parsed it in place: a touch of a page not there waited for the pager with no end but ORPHAN_WAIT_NS once the pager was gone, and a lost page (K294) was a fault - imaged killed, init starting it again. LoadFile (the unsigned proc-macro library) did the same. Load mapped each image RESIDENT (no pager at all) or, for a mixed object imaged had marked, read it by MEMORY_READ - whose waits had no deadline either.
- **The kernel.** MEMORY_READ (95) copied plain memory, and a mixed object imaged marked (k261-rest-1) through `read_paged`, which waits for each page with no lock held (`Paged::read_page`). Every caller passed its fifth word as 0. A clean object was WrongType.
- **What pages a file.** fs pages big files (fileserver's PAGED_MIN, `Store::hold_file` on the disk store). **mnt does not**: its store is `fileserver::mounts::Mounts`, and `impl Store for Mounts` forwards no `holds_files` / `hold_file` / `read_held`, so the trait's default (NotPermitted) holds - a stick's file is read whole by whoever opens it, in pieces. Seen in a boot, too: `/mnt/usb/bad` gave the shell's own read error (`run: /mnt/usb/bad the disk failed, or the file system on it is damaged`), and no "paged object" line of mnt's. So items 1 and 2 were real for fs's paged files (the system disk, an installed TaajFS disk) and for any later store that holds files; for a stick under mnt today the shell's read fails first, and init's watchdog stops mnt after 2 s of no answer (as before).

## Design

One kernel change, small: **MEMORY_READ's fifth word is a deadline**, nanoseconds of the monotonic clock (CLOCK MONOTONIC, `threads::now_ns`). 0 keeps every old rule. With a deadline:

- a clean object or an alias of one - a file service's (clean-pager-1) - is read too, page by page through its pager; any other paged object is still WrongType at once (its pager may be the asker), and a mixed object only if imaged marked it (AccessDenied). The rule is `abi::memory_read::source`, a pure function, host-tested;
- every wait on a pager ends by the deadline: a page not come is **TimedOut**; a page its pager said cannot be had (K294) is **BadAddress**; a pager gone, waited for to the earlier of the caller's deadline (TimedOut) and ORPHAN_WAIT_NS (BadAddress); a full pager channel retried each tick only until the deadline;
- the waits are the same as before - no lock held, interruptible by a kill or a signal (`wait_any_until_ns`) - so a reader is never ended by a lost page and never held past its deadline.

No new system call: syscall5's fifth word was always 0, and a caller that never sets it sees nothing new.

**imaged copies, never maps**, what an asker hands it:

- Prepare: the file must be sealed - asked first, by MEMORY_SEAL (Ok for one sealed, AccessDenied without WRITE for one that is not) - then `copy_of` copies it into imaged's own memory, 128 KiB a call, each call's deadline `plan::copy_deadline`: 3 s from now (COPY_STALL_NS, a disk that stopped answering). (The first round also had a bound of 8 s on the whole copy; the review's round took it out - see "The review's round" below.) What is parsed and linked is the copy, which nobody else can write. An object paged by a program is said as that, sealed or not (a one-byte probe: WrongType before any page is asked).
- LoadFile's unsigned library: `copy_of` the same way.
- Load's images: RESIDENT-mapped only if also sealed (each image a process has is: PROCESS_IMAGE), refused otherwise; an image that cannot be mapped (a mixed one imaged marked, or now a file service's clean object) is read by `copy_of` with the Load's deadline.
- Refusals: answered every time; said on the log through one `plan::Quiet` for Prepare's forged files (one a second, as clean-pager-1) and one for every other refusal (REFUSALS_SAID = 8 a second), the rest counted and said with the next second's first line.

The copy's cost was measured (below) before keeping it for every file: it is small against linking, so no "keep fs mapped" special case was needed.

## What was built

- **TheKernel**: `abi::call::MEMORY_READ`'s doc; `abi::memory_read::{Source, source}` and its test; `Paged::read_page(.., deadline)`, `wait_while_waited_until`, `wait_for_pager_until`, `MemoryObject::read_paged_until`, `read_mixed(.., deadline)` (kernel64/src/memory_object.rs); `ipc::memory_read(.., deadline)` with the lookup split into `memory_object`, `plain_in_range`, `in_range`, and `read_paged_to_user` (ipc.rs); the syscall passes `args[4]`. imaged-test.sh: a Load with an unsealed image is refused.
- **user/src/lib.rs**: `taaj::memory_read_until(memory, offset, buffer, deadline)` (a deadline of 0 sent as 1: never "none").
- **imaged** (user/src/bin/imaged.rs): `copy_of` and its `Copy` reasons; Prepare, LoadFile and Load as above; `refuse` takes a `Quiet`; State's `refusals`. `memory_map_trusted` is no longer used by imaged (left in taaj for others).
- **imaged/plan.rs**: `Quiet::with_burst`, `COPY_STALL_NS`, `COPY_WITHIN_NS`, `copy_deadline`, and their tests.
- **imagedask**: `--paged PATH SECONDS` - holds PATH's file (paged, none of it read), asks imaged SECONDS later, says the answer and its time, then asks imaged's version: is imaged free at once after? And the check "Load with an unsealed image".
- **tools/loader-safe-test.sh**, `make loadersafe64-test`: one boot of the PC with a system disk and a TaajFS USB stick (QEMU usb-storage on xHCI), described in the script's header and under Tests below.

## Bugs

(The review's round found more; they are under "The review's round", each with its fix and test.)

- **mnt does not page (finding, not changed here).** Evidence: Step 0 (`impl Store for Mounts` has no hold forwarding; the boot's shell read error). Items 1 and 2 as written ("paged by mnt") do not happen today; the same exposure was real for fs's paged files and is what the boot test exercises (the system disk made to stop answering, a bad block on it). If mnt ever forwards holds, imaged needs nothing more: its copy has the deadline whatever the file service.
- **The first test's "imaged ended" check matched imagedask.** `'"imaged" (killed|ended|exited)|imaged.* exited with code'` matched `"imagedask" exited with code 0`. Cause: a loose pattern. Fix: `'"imaged" (killed|ended|exited)'`. Proof: the next run passed with imagedask exiting 0 in the log.
- **The test's disk had no room** for two 6 MiB programs ("put: no free blocks"). Fix: the paged tests' size, `PAGED_TEST_DISK_BLOCKS`.
- **Two dead clamps, found by mutants.** `copy_deadline`'s `.max(1)` (both sums are at least COPY_STALL_NS, never 0) and `with_burst`'s 0-to-1 (a second's first line is said whatever `burst` is) changed nothing; both removed, the doc saying why.
- **Prepare checked the seal after the copy (found in my review).** An unsealed file with WRITE could be written during the copy and then sealed by imaged's MEMORY_SEAL: the copy would not be the sealed file. Harmless today (the image is built from the copy and kept under the copy's hash), but a big program's pages composed from the file itself (j29-paged-2, PAGE_BIG_PROGRAMS) would disagree with the copy. Fix: the seal asked first; the "paged by a program" reason kept by a one-byte probe. Proof: imaged64-test passed after (both refusal reasons as before).

## Tests

Host:

- `cd kernel/abi && cargo test --release`: 150 passed, `memory_read_source_loader_safe_1` among them.
- `rustc --edition 2021 --test user/src/bin/imaged/plan.rs`: 44 passed (`refusals_said_a_few_a_second`, `copies_end_in_time`).

Boots (all passed):

- `make loadersafe64-test` - one boot:
  - `/bigbad` (6 MiB, a data block changed on the disk's image after it was written, so its checksum fails): `[imaged] refused /bigbad: a page of the program's file could not be read from its disk (a bad block, or a damaged disk) (in 20 ms)`; the shell says imaged refused it; imaged lives on (one `[imaged] ready` in the whole boot) and `/dynchello` links at once after.
  - `imagedask --paged /bigok 5`, the system disk throttled to 512 bytes a second meanwhile: `refused: the program's file did not come from its disk in time: the disk stopped answering (3002 ms)`, then `imaged speaks version 4, in 0 ms` - the disk still stalled. With the disk set free, `/bigok` links and runs.
  - The stick: mnt mounts its TaajFS at /mnt/usb; its bad program is refused by the shell's read; with the stick throttled, `time /mnt/usb/slow` ends in 2.38 s (init stops mnt, usb and usbstorage for not answering, and restarts them); `/dynchello` starts after.
- `make imaged64-test` (with the new Load check: `Load with an unsealed image of its own: refused: an image that is not sealed ...`), `procmacro64-test` (rustc builds a proc-macro and loads it through LoadFile, the unsigned library copied) - run before the seal was asked ahead of the copy (Bugs, last), which changes nothing for a sealed file; every other boot after it, `paged64-test`, `dynpaged64-test`, `quickboot64-test`, `boot64-test`, `mnt64-test`, `mntusb64-test`, `aarch64-test`, `aarch64-imaged-test`.

Mutants (each applied alone, then restored):

| # | Mutant | Result |
|---|---|---|
| 1 | `copy_deadline` without the 8 s bound | killed (`copies_end_in_time`) |
| 2 | `copy_deadline` without `.max(1)` | survived: dead code, removed |
| 3 | the stall measured from the start, not now | killed |
| 4 | `Quiet` says `burst + 1` | killed (`refusals_said_a_few_a_second`) |
| 5 | `with_burst` without its 0-to-1 | survived: dead code, removed |
| 6 | `Quiet::new` two a second | killed (clean-pager-1's test) |
| 7 | `source`: a clean object without a deadline | killed (abi test) |
| 8 | `source`: a mixed object nobody marked | killed |
| 9 | `source`: any pager's object with a deadline | killed |
| 10 | `source`: the mixed check skipped for a paged mixed object | killed |

Program start cost, under the perf lock: the same boot (2 GiB, 2 CPUs, the procmacro disk) with the stack's imaged (old: maps the file) and this one (new: copies it), the same kernel; `TAAJ_SPAWN_TIMES`' "header and imaged" (the whole wait for imaged) and imaged's own "linked ... in" line:

| Start | old: imaged's wait | new: imaged's wait | old: outside the link | new: outside the link |
|---|---|---|---|---|
| dynchello, first (linked) | 174.6 ms | 120.2 ms | 6.5 ms | 5.0 ms |
| dynchello, kept (3 starts) | 2.1-2.2 ms | 1.5-2.0 ms | 1.5-1.6 ms | 1.0-1.2 ms |
| rustc -vV, first | 10002 ms (libc's patience ran out; then linked again) | 7438 ms | - | 3409 ms |
| rustc -vV, again (linked again each time: not found kept, as in both) | 4231, 4803 ms | 3786, 3918, 4103 ms | 121, 126 ms | 360, 325, 330 ms |

Copying rustc's 135 MB costs about 0.2 s more outside the link (330 against 125 ms), and the link then reads RAM, not a mapping it faults in: imaged's whole wait is no longer than before (within this machine's noise; an earlier pair, with host work beside it, gave old 3.05-3.47 s and new 3.08-4.24 s). A small program is unchanged. So the copy is kept for every file - no special case for fs. (rustc is linked again at every start here in both: its kept image is not found. Not this lane's; noted under What is next.)

## The review's round

An independent review of the first two commits found the kernel side clean and confirmed that mnt never pages (Mounts overrides neither `shares_maps` nor `holds_files`). It found these, all fixed in new commits:

1. **Memory.** Prepare copied up to PROGRAM_IMAGE_MAX into imaged's heap before `plan` had looked at the file, and never asked `short()`: rustc was 135 MB of fs's cache, 135 MB of copy and 135 MB of image, and any process could make imaged take 512 MB a request for nothing.
   - **Headers first.** `plan::digest` gathers what `plan` reads - the header, the program headers, and the parts PT_DYNAMIC and PT_NOTE point at, past the first 64 KiB read by MEMORY_READ - into a small file whose `plan` says what the whole file's says whenever that is NotDynamic or Refused (host test `a_digest_plans_as_the_whole_file_does`, over eleven kinds of file and four head sizes, at least six decided from parts past the head). Such a file is answered without being read whole.
   - **Not while memory runs low.** With `short()`, a file over 4 MiB (SHORT_MOST) is NOT_NOW: "memory runs low: a big program's file is not read now". `short()` now goes on saying so for 2 s (SHORT_LASTS_NS) after the signal was last seen, by a look or by a wake on it: the kernel's signal has no hysteresis, and its own reclaim (or fs's cache given back) ends it within a tick - the test's pressure step failed so twice, the ask finding the signal gone a moment after memuser saw it.
   - **One copy at most.** The copy is let go of as soon as the link is done, before the image is composed (the key it is kept by hashed first); the image's own pages go straight into their sealed object (`sealed_filled`), never gathered in a Vec first. I did not stream the hash and compose straight from chunks: the linker needs the whole file at once (relocations, symbols), and a rewrite of link.rs for it was not worth it once the copy goes before the composing.
   - **Had at once, or refused.** The copy is a memory object of imaged's own (`Copied`), not heap: MEMORY_CREATE takes its pages at once or says OutOfMemory (NOT_NOW). A heap's pages are had only when first written, and a machine out of memory ends the program waiting for one - on a 512 MiB machine the first fix's imaged was killed linking rustc, and fs with it (below). The same before the link: `room_for_image` makes, and lets go of, a memory object the size of the program, so the link finds its pages free or the start is NOT_NOW ("no memory to link it now").
2. **The 8 s cap.** A cold rustc on a disk slower than about 17 MB/s (USB 2, a hard disk, VMware) was refused every time, and 8 s of copy and 4 s of link passed libc's 10 s anyway: the compile-time assert proved nothing.
   - **A stall, not a length.** Each 128 KiB piece may wait 3 s; there is no bound on the whole while pieces come.
   - **WORKING (protocol version 5).** A Prepare, Load or LoadFile of version 5 takes Prepared answers of status 4: not the answer, but word that imaged has got on with the request. imaged says it at most every 2 s while it copies, and before a link once 0.5 s has gone since the last (`plan::working_due`), so the link has the asker's whole 10 s. libc's posix_spawn and dlopen, the shell and init wait their patience again from each, at most 300 times (`working`, host-tested). A request of an older version is never sent one; imaged accepts versions 1-5 of Prepare, 2, 3 and 5 of Load, 4 and 5 of LoadFile. A WORKING whose send finds the asker gone ends the work (`Copy::AskerGone`). The assert now says what holds: a stall is answered (3 s) within the asker's patience after the last WORKING (2 s): 5 s < 10 s.
   - Why this and not the others: a patience scaled with the file's size guesses the disk's speed, and is wrong for the slow disks this is for; "busy, retry" makes every asker poll, and a retried Prepare starts the copy again from nothing. WORKING is said only while the copy really moves.
   - **The serial queue (review point 3), a design note.** imaged serves one asker at a time. An asker queued behind a slow request hears nothing until imaged takes its own, and gives up after its 10 s - its start then fails as with no imaged at all (`Start::File`: a dynamic program is "not a program"). Telling queued askers WORKING would need imaged to take requests off its channel while it copies and keep them; a second thread for copies would be the real fix. Not done here: written in the protocol's page (idl/imaged.idl, version 5) and in WORKING's doc.
   - init's start of rustc with build-code (`carried_code`) waits for imaged too, now as long as imaged says WORKING: init does nothing else meanwhile. That was so for 10 s before; on a slow disk it is longer now.
3. **Asks past the deadline.** A reader whose deadline had passed asked each page all the same and returned at once - a sweep filling the pager's channel. Now a page is asked only with a tick (ASK_LEAST_NS) or more left (`abi::memory_read::may_ask`, host-tested): every ask costs the reader a tick of its own waiting, or the page, as a touch of a mapping does. (A per-caller limit of outstanding asks would need a slot in each thread; not needed once each ask costs a tick.)
4. **Nits.** `read_image` checks the budget before its first read. MEMORY_READ's doc says what an error part way leaves: the pages before it in the buffer, the rest as it was. A bad block anywhere in a program's file now refuses the program - imaged copies all of it - where a mapping refused it only if the link touched that page (a bad block in the section headers or the symbol table, which nothing loads, refused nothing before).
5. **Tests the review found missing** (all in `loadersafe64-test` now):
   - the bad block moved into a loaded segment: the programs get a read-only PT_LOAD over their random bytes (chello's empty PT_TLS header made one), so the link reads every byte of them - a mapping would have been touched there;
   - a big file while memory runs low (`memuser hold`, then `imagedask --paged /bigok 0 low`, which asks at a tick the signal is on, and again - five times at most - until imaged says not now): NOT_NOW;
   - a Load whose image is a file service's clean object (`imagedask --paged PATH S load`): refused in time on a stalled disk ("an image whose pages did not come from their disk in time (3005 ms)"), and read when the disk answers ("image 0: no table of its objects" - parsed, so read);
   - a cold 32 MiB program from a disk throttled to 2 MB/s: started in 16 s, past libc's 10 s, on WORKING.
   - Not tested at a boot: LoadFile meeting TimedOut or Lost. LoadFile is served only on build-code, which init hands only to the signed /bin/rustc; a test of it needs a proc-macro on a stalled disk under rustc. It shares `read_into` and `copy_vec` with Prepare.

Boots of the round, on its last imaged (`Copied`, `room_for_image`): `imaged64-test`, `dynpaged64-test`, `procmacro64-test`, `paged64-test`, `quickboot64-test`, `boot64-test`, `aarch64-imaged-test` all pass; `loadersafe64-test` passes twice more after the 2 s memory of the signal and imagedask's `low` (imaged64 passes with it too). Host: plan.rs 48, libc's imaged.rs 37, abi 151, protocols 54; `make idl-check`.

Mutants of the round's new logic (each applied alone, then restored; host tests of plan.rs, libc's imaged.rs and abi):

| # | Mutant | Result |
|---|---|---|
| 1 | `working_due`: `>` for `>=` at 2 s | killed |
| 2 | `working_due`: no early WORKING before a link | killed |
| 3 | `working_due`: before a link after 1 s, not 0.5 s | killed |
| 4 | `copy_deadline`: no 3 s per piece (now) | killed |
| 5 | `digest`: PT_NOTE's part not gathered | killed (`a_digest_plans_as_the_whole_file_does`) |
| 6 | `digest`: a part's offset not moved to where it was put | killed |
| 7 | `digest`: no DIGEST_MOST bound | killed |
| 8 | `digest`: a part past the file's end not refused | killed |
| 9 | `digest`: a table past the head given as the head | killed |
| 10 | `digest`: a part ending at the head's end read again | killed |
| 11 | `working`: one with handles taken as WORKING | killed |
| 12 | `working`: no WORKING_MOST bound | killed |
| 13 | `working`: the count not kept | killed |
| 14 | `may_ask`: `>` for `>=`, and no bound at all (two) | killed (`a_page_is_asked_for_only_with_a_tick_left`) |

`Copied`, `room_for_image` and the order in `State::image` are imaged's own (no host test): the boots above, and the 512 MiB run below, are their tests.

### Memory, before and after (rustc -vV, linked twice, 2 GiB, imaged's own `memory_used` sampled at the start of the link, after it, and after the own pages' object is made; a temporary build, not committed)

| imaged | peak while linking rustc |
|---|---|
| the stack's (maps the file) | 405 MB, 404 MB |
| first fix (heap copy, held through the composing) | not measured |
| this round (copy let go of before composing; own pages straight into their object) | 310 MB, 309 MB (with `Copied` and `room_for_image`: 312, 310) |

On a 512 MiB machine the stack's imaged refused rustc ("no memory for the image now", at its last allocation). This round's, before `Copied` and `room_for_image`, was killed - "out of memory - the machine has none left", four times, and fs once - because the heap's pages are had one by one. With them, rustc's start is NOT_NOW at once and nothing is killed ("rustc is not a program"); rustc does not fit in 512 MiB either way.

## The second review's round

The re-review found no blocking bug (the digest's bounds, `Copied`'s Drop, `may_ask` and the 2 s memory of the signal were checked), and three design points and two nits, fixed in a new commit:

1. **A slow disk that never stalls held imaged's one queue** for as long as its copy took - rustc from a 0.2 MB/s disk, about 10 minutes - and every other dynamic start behind it failed after its own 10 s. Now (`plan::copy_over`, host-tested):
   - no copy goes on past 60 s (COPY_MOST_NS): "the program's file took more than a minute to read from its disk: imaged serves one start at a time, and others wait";
   - after its first 10 s, a copy that reads under 1 MiB between two WORKINGs (0.5 MiB/s) ends then, its asker not told WORKING again: "... came from its disk at under 0.5 MiB a second: too slow to read while other starts wait". The pace is counted for an asker of an older version too (no WORKING sent to it).
   - That still reads a 32 MiB program from a 2 MB/s disk (16 s, the slow step) and rustc's 135 MB from one of about 3 MB/s (45 s). A piece asked just before the minute may still wait its 3 s: 63 s at most. The serial queue is so bounded, not removed: a start queued behind a slow one still fails after its 10 s, for at most a minute (written with the cap in idl/imaged.idl and libc's WORKING doc). A new test step: a cold 16 MiB program from a 256 KB/s disk is refused as too slow at about 10 s, and /dynchello starts after.
2. **A new program on an old system.** libc sends version 5 always, and an imaged from before this branch answers it NOT_NOW, "a version or flags this imaged does not know" (now `UNKNOWN_VERSION`, the one text both sides use): every dynamic start would have failed. On exactly that answer, to a request of version 5, libc asks once more with the request's old version - Prepare 1, Load 3, LoadFile 4 (`older_version`, `set_version`; posix_spawn, the shell and init through `decide`, dlopen in `load_late`, which keeps a second handle to an unsigned library's image for the second ask). Host tests: `an_old_imaged_is_asked_again_with_the_old_version` (with a pretend old imaged: the second ask is Prepare 1, the same bytes else; gone then old: asked three times; a new imaged's other NOT_NOW is not asked again) and `the_old_version_is_each_requests_own`.
3. **The WORKING bound was 50 minutes, not 10.** Each WORKING gave the asker its 10 s again, so 300 of them, each just before the patience ran out, were 300 × 10 s. Now `Waiting` (libc's imaged.rs, used by posix_spawn, dlopen, the shell and init) bounds the whole wait by the clock: WAIT_MOST_TICKS, 10 minutes from the ask - each patience cut to it, and no WORKING waited past after it - as well as by the count. Host test `a_wait_ends_ten_minutes_after_the_ask_whatever_imaged_says`. (The first review round above says "at most 300 times"; with this the bound is ten minutes, whichever comes first.)
4. **Nit: the copy through a paged link's composing.** It is needed there - if the composing cannot be done, the program is linked again whole from it - so it is kept through it, said so in the comment, and let go of as soon as the composing is done (it was held to the function's end).
5. **Nit:** WORKING is said, if due, before the second, whole link of the paged-link fallback too.
6. **Note:** `room_for_image` says it is a guess, not a reservation: the pages go back at once, and the link can still meet a machine out of memory.

Mutants of this round (each alone, then restored; plan.rs and libc's imaged.rs host tests):

| # | Mutant | Result |
|---|---|---|
| 1 | `copy_over`: `>` for `>=` at the minute | killed |
| 2 | `copy_over`: the pace looked at with no WORKING due | killed |
| 3 | `copy_over`: `>` for `>=` at 10 s | killed |
| 4 | `copy_over`: `<=` for `<` at 1 MiB | killed |
| 5 | `copy_over`: a wrapping subtraction (a clock before the start) | killed (after the test asked it: it survived the first test) |
| 6 | `Waiting::until`: no ten-minute cut | killed |
| 7 | `Waiting::working`: no ten-minute bound | killed |
| 8 | `Waiting::working`: the count not kept | killed |
| 9 | `older_version`: any NOT_NOW | killed |
| 10 | `older_version`: the reason alone, any status | killed |
| 11 | `older_version`: asked again whatever the request's version | killed |
| 12 | `older_version`: Load's old version as LoadFile's | killed |
| 13 | `decide`: asked again without the version set | killed |
| 14 | `ask_again_if_gone`: not asked again when gone | killed |

Boots of this round, on its code: `loadersafe64-test` (the crawl refused as too slow in 11 s, `[imaged] refused /bigcrawl: ... under 0.5 MiB a second ... (in 11734 ms)`, /dynchello after it; /bigslow still 16 s), `imaged64-test`, `dynpaged64-test`, `procmacro64-test` (dlopen's LoadFile through the new `load_late`), `paged64-test`, `quickboot64-test`, `boot64-test`, `aarch64-imaged-test` all pass. The old-imaged second ask is host-tested only: no boot here has an imaged from before version 5.

## What is next

- init's own loader (a static program started from a file) still reads the file through the kernel's loader without a deadline: a static program on a stalled disk holds init's spawn, not imaged. Its own lane.
- packages' paged libraries (signed, in /system/lib) are still composed and mapped as before: their file service is packages, on the system disk.
- mnt paging its stores' files (`Mounts` forwarding the holds) would make big programs on sticks start without a whole read; imaged is ready for it.
- `taaj::memory_map_trusted` has no caller left in imaged.
- imaged's serial queue: an asker queued behind a slow copy is not told WORKING (design note above); the copy is bounded to a minute, and a thread for copies would end the wait.
- LoadFile under a stalled disk has no boot test (build-code only).
- rustc's image, "kept" by imaged, was not found at its next start in the perf boots (linked again each time, before and after this lane): worth a look - a kept rustc start would make the copy's 0.2 s the larger part of its start.

## Testing note

    cd kernel/abi && cargo test --release memory_read_source a_page_is_asked
    rustc --edition 2021 --test user/src/bin/imaged/plan.rs -o /tmp/plan-test && /tmp/plan-test
    rustc --edition 2021 --test libc/src/imaged.rs -o /tmp/imaged-test && /tmp/imaged-test
    make idl-check
    make loadersafe64-test imaged64-test paged64-test dynpaged64-test quickboot64-test boot64-test mnt64-test mntusb64-test aarch64-imaged-test
    make procmacro64-test RUSTC_DYN_DIR=... PROCMACRO_LLD=...

`make loadersafe64-test` says `loader-safe-test: a program with a bad block in a segment refused and imaged alive; a big file NOT_NOW while memory ran low; the system disk stalled: imaged refused a Prepare in N ms and a Load in time ...; a cold 32 MiB program from a 2 MB/s disk started in S s; a 16 MiB one from a 256 KB/s disk refused as too slow in C s ...` with N near 3000, S over 10 and C near 10.

- Reviewed: the whole diff re-read as a reviewer.
  - Kernel: every new wait is the old one with a deadline (`wait_any_until_ns`), no lock held; 0 keeps the old path exactly (`wait_while` for no queue and no deadline). TimedOut leaves a page Asked, so a later reader waits for the same ask rather than asking again. `found_gone` still runs only on Done. A deadline already past still returns a page that is there (no wait needed). The clean path charges pages to the clean object's account, as a touch of a mapping did. Anyone with READ on a clean object could already map it: reading it with a deadline gives nothing more.
  - imaged: every handle closed on every refusal in `images_of`; a mapping unmapped before its handle is closed; the copy's size checked before any allocation, and allocated by `try_reserve_exact`; the per-call deadline recomputed each 128 KiB; the reasons for TimedOut and Lost distinct and said to the asker.
  - Found: the seal asked after the copy (in Bugs), fixed; two dead clamps (mutants 2 and 5), removed.
- Reviewed (the review's round): the new diff re-read as a reviewer.
  - The digest: every offset into the head checked against its length before use (the table's end, each part's end against the file's size, DIGEST_MOST); a header too short or no headers planned from the head alone, as `plan` would; the early answer used only for NotDynamic and Refused - for Link and an Image the whole file is planned again.
  - WORKING: sent only for version 5; never with a handle (an asker treats one with a handle as an answer gone wrong); the askers' loops count them and stop at WORKING_MOST; a WORKING to an asker gone ends the work. The version checks: Load 2, 3, 5 (a Reserve for 3 to 5), LoadFile 4, 5.
  - Memory: `Copied` unmaps before it closes, on every path (Drop); the head (64 KiB) is copied into the full copy, not read again; `room_for_image`'s object is closed at once; `State::image` keeps the copy only when a paged link may have to be done again whole, and hashes the key before letting it go.
  - Found: the first fix's copy in the heap had imaged and fs killed at 512 MiB (above), fixed with `Copied` and `room_for_image`; `see:` in the test matched an earlier step's line and set the throttle free at once (the stall step then passed by luck of the cache) - `next:` now.
- Reviewed (the second review's round): the new diff re-read as a reviewer.
  - `copy_over` is asked before every piece, with the WORKING due computed once and used for both the pace and the WORKING; the pace counted afresh whenever a WORKING falls due, said or not; a refusal for the cap or the pace goes to the asker with its reason, through the same paths as TimedOut (Prepare, Load's images, LoadFile's library).
  - The second ask for an old imaged: only on NOT_NOW with the exact text, only once (the old version is under 5, so `older_version` says None for its answer), with no handle given (an answer with an image is never asked again). dlopen's second handle is closed on every path that does not use it.
  - `Waiting`: `until` never past the ten minutes (past them, a wait ends at once); each caller's loop otherwise as it was.
