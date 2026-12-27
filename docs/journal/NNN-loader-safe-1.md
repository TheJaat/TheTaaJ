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

- Prepare: the file must be sealed - asked first, by MEMORY_SEAL (Ok for one sealed, AccessDenied without WRITE for one that is not) - then `copy_of` copies it into imaged's own memory, 128 KiB a call, each call's deadline `plan::copy_deadline`: 3 s from now (COPY_STALL_NS, a disk that stopped answering) but never past 8 s from the start (COPY_WITHIN_NS, one that crawls) - both below libc's 10 s patience (asserted at compile time). What is parsed and linked is the copy, which nobody else can write. An object paged by a program is said as that, sealed or not (a one-byte probe: WrongType before any page is asked).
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

## What is next

- init's own loader (a static program started from a file) still reads the file through the kernel's loader without a deadline: a static program on a stalled disk holds init's spawn, not imaged. Its own lane.
- packages' paged libraries (signed, in /system/lib) are still composed and mapped as before: their file service is packages, on the system disk.
- mnt paging its stores' files (`Mounts` forwarding the holds) would make big programs on sticks start without a whole read; imaged is ready for it.
- `taaj::memory_map_trusted` has no caller left in imaged.
- rustc's image, "kept" by imaged, was not found at its next start in the perf boots (linked again each time, before and after this lane): worth a look - a kept rustc start would make the copy's 0.2 s the larger part of its start.

## Testing note

    cd kernel/abi && cargo test --release memory_read_source
    rustc --edition 2021 --test user/src/bin/imaged/plan.rs -o /tmp/plan-test && /tmp/plan-test
    make loadersafe64-test imaged64-test paged64-test dynpaged64-test quickboot64-test boot64-test mnt64-test mntusb64-test
    make procmacro64-test RUSTC_DYN_DIR=... PROCMACRO_LLD=...

`make loadersafe64-test` says `loader-safe-test: a program with a bad block refused and imaged alive; the system disk stalled: imaged refused in N ms ...` with N near 3000.

- Reviewed: the whole diff re-read as a reviewer.
  - Kernel: every new wait is the old one with a deadline (`wait_any_until_ns`), no lock held; 0 keeps the old path exactly (`wait_while` for no queue and no deadline). TimedOut leaves a page Asked, so a later reader waits for the same ask rather than asking again. `found_gone` still runs only on Done. A deadline already past still returns a page that is there (no wait needed). The clean path charges pages to the clean object's account, as a touch of a mapping did. Anyone with READ on a clean object could already map it: reading it with a deadline gives nothing more.
  - imaged: every handle closed on every refusal in `images_of`; a mapping unmapped before its handle is closed; the copy's size checked before any allocation, and allocated by `try_reserve_exact`; the per-call deadline recomputed each 128 KiB; the reasons for TimedOut and Lost distinct and said to the asker.
  - Found: the seal asked after the copy (in Bugs), fixed; two dead clamps (mutants 2 and 5), removed.
