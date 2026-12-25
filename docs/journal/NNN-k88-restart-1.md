# K88 and J29: a pager's service restarted - no toucher left waiting, paged programs run on (k88-restart-1)

*Journal entry · TheJat-WSL, 2026-12-25. On j29-paged-1 (TheTaaJ de003d25b, TheKernel 7e95374). TheKernel k88-restart-1 (abi: MEMORY_ATTACH, `pager::ORPHAN_WAIT_NS`; memory/paged.rs, memory_object.rs, ipc.rs, process.rs, signals.rs, reclaim.rs, syscall.rs, the four CPUs' fault entries, scripts/pagerrestart-test.sh). TheTaaJ k88-restart-1: taajfs (`HeldVersion`, `hold_version`), fileserver (`Store::held_version`, `hold_again`, `pagerhold`), serve.rs (the pagers in the hold, `take_back_pagers`), taaj's `memory_attach`, pagerrestart, its manifest, the Makefile. Claimed in mail 444.*

## Why

j29-paged-1 left two holes, written down in its "Not done":

1. **Any pager, the kernel's part.** A toucher waiting for a page whose FILL its pager read and never answered waited until it was killed. Nothing marked an Asked page when the pager's end of the channel closed. A toucher arriving after the close found PeerClosed and was ended with "page fault", as if it had broken a rule.
2. **The file service.** Its paged objects (programs started from big files, mmap past 4 MiB) lost their pager when fs ended. Init starts fs again in a moment, but the new process had no way to reach the objects, and the TaajFS holds of their files were in the old process's memory.

The kernel must stay file-agnostic: "the kernel knows memory objects, never files" (the K88 row).

## How it works

**A pager gone (the kernel, any pager).** `Paged` keeps its pager's channel end under a lock of its own now, with its key, and `orphaned`: since when the pager has been gone (0 while it has one).
- A toucher waiting for an Asked page waits on two queues: the object's, and its pager end's readers' queue. A channel's close already wakes the readers of the other end (`ChannelEnd::drop`), and the kernel never receives at a pager end, so nothing else wakes it (`ipc::kernel_closed_queue`).
- Woken by the close, the toucher finds the pager gone (`found_gone`): the time is noted once, and every page Asked of the gone pager is Missing again (`Pages::forget_asked`, host-tested). The kernel says so once: `[memory] a paged object's pager is gone (N pages waited for): its touchers wait up to 20 s for a new one`.
- A toucher whose FILL finds the channel closed waits for a new pager (`wait_for_pager`), up to `abi::pager::ORPHAN_WAIT_NS` (20 s) from when the pager was found gone. 20 s is room for fs to mount its disk and take back its hold on a slow machine. After that, or once told no pager will come, the touch fails at once (`orphan_deadline`, host-tested).
- A program's touch that fails is a SIGBUS (`Fault::PagerGone`, `signals::bus_error`): its handler runs if it catches it. Otherwise it ends by SIGBUS, and its waiter sees `exit_code(SIGBUS)`, as for a mapped file cut short on Unix. A system call's touch fails with BadAddress (EFAULT). The kernel's own read of a program file (the loader) fails the start, as for a page lost.
- Pages that are there stay. Reclaim (K89) passes over an object whose pager is gone (`has_pager`): a page dropped then could never be filled again. Without that, memory short would end a program whose pages were all read before its file service died.

**A new pager: MEMORY_ATTACH (call 110; 109 is k45-k253-1's JOB_TERMINAL).** `memory_attach(handle, channel, key)`:
- The object's pages not there are asked through `channel` from now on, with `key`. Every page still Asked is made Missing, and every waiter is woken: it asks the new pager.
- `channel` 0 means no pager will come: waiting touchers and later ones fail at once.
- It needs WRITE, which a pager's handle (`PagerMemory`) has. It is refused (AccessDenied) while the old pager's end is open: a live pager is never replaced.
- abi documents it under `call::MEMORY_ATTACH`, and `call::LAST` is raised to it (fuzz's NUMBERS to 116).

**How a restarted service finds its objects: the handle in its hold.** Three ways were open:
- the kernel lists orphaned paged objects to a service "entitled" to them;
- objects carry a token the service recognises;
- the service keeps the object's handle where it survives the service.

The third is the sound minimal one. K146 already gives every such service a hold: a channel to init, where fs leaves each open file's channel and takes it back when started again. A pager's handle there is the authority itself.
- It is the handle fs supplies pages through: WRITE, no READ, and weak (`PagerMemory`, swap-restart-1). It does not keep the object alive: when the last program lets go, the object goes, and the hold's copy answers PeerClosed.
- The kernel learns nothing new: no list of objects by owner, no identity for "the file service", no token to guess or leak. It still knows memory objects and channels, never files.
- A kernel enumeration would have needed an identity a new process inherits from a dead one. TheTaaJ's kernel has none (init starts a fresh process), and inventing one would be a second, weaker capability system beside handles.

**The file service** (serve.rs, pager part only; files.rs and the request paths are MaK-WSL's J115):
- Each paged object made is left in the hold as `pager.ID`: the pager handle, and a record (`fileserver::pagerhold::KeptPager`, host-tested) of the file's path, the version held, where the object is in the file, and its size. It is forgotten when the kernel closes the pager channel, with the TaajFS hold.
- Started again, fs takes them all back before it serves a request (`take_back_pagers`). For each, it holds the file again only if the disk still has that version (`Store::hold_again`), makes a new channel and attaches it. Otherwise it tells the kernel no pager will come. It says: `[fs] paged objects taken back from the last one: N given a new pager, M whose file's version is gone (SIGBUS for a page not read yet), K ended meanwhile`.

**Which versions can be held again (TaajFS).** `HeldVersion` is the file's size and a hash of its layout: every data block's number and check, in file order. A file with no data blocks (inline) uses its inode block and check instead. `Volume::hold_version` holds the file at the path and keeps the hold only if its version agrees.
- TaajFS never writes a block in place. A change to any byte puts it in a new block, so another version of the bytes has another layout. While the old process held a version, its blocks stayed used in its memory, so no other file got them meanwhile.
- A change to metadata alone (mode, times, an access time kept at a read) writes only the inode anew, and is still the same version (bug 1).
- Only the version the tree still reaches can be held again. An older one (written over, cut or removed while the old process held it) was kept in that process's memory alone (`retained`), and its blocks are free on the disk's map. They may have been given out since, and nothing could tell a block still holding the version from one written over. Reading such blocks as a program's code would run whatever is there now. So that version is gone, and the program gets SIGBUS at its first page not read: documented, and tested by /pagergone.

## Bugs

1. **Every version was "gone" after the restart.**
   - *Evidence:* the first pagerrestart64-test boot said `0 given a new pager, 3 whose file's version is gone`. /pagerkept and /pagerlate, whose files nobody wrote, ended by SIGBUS.
   - *Cause:* the first `HeldVersion` was the file's inode block, its check and its size. Starting a program reads its file, and the read keeps the access time, which writes the inode anew elsewhere. So the bytes were unchanged, but the inode was not.
   - *Fix:* the version is the size and the data's layout, which a metadata change leaves alone.
   - *Proof:* the TaajFS test changes a held file's mode and times (asserting its inode moved) and still holds it again; the mutant that hashes the inode again fails it.
2. **Still every version "gone": nothing had been kept.**
   - *Evidence:* the second boot said the same, with no line naming a file. The objects had been counted gone before any version was looked at: their records came back from the hold with no handle.
   - *Cause:* fs's pager handle had WRITE alone (no READ, which keeps it weak). `Hold::keep` copies a handle before sending it to init, and copying and sending need DUPLICATE and TRANSFER. The copy was refused, and init kept the record without the handle.
   - *Fix:* the pager handle is made with WRITE, DUPLICATE and TRANSFER: still no READ, so still weak (`PagerMemory`). A record that comes back without its handle, or unreadable, is now said (`a paged object's record in the hold not taken back`), and a version that does not agree names its file.
   - *Proof:* the third boot passed: `2 given a new pager, 1 whose file's version is gone`.

## Tests, mutants

**Host:**
- kernel64 `cargo test --lib` (x86_64 Linux): 774 passed, 2 new (`forget_asked`, `orphan_deadline`/`orphaned_at`).
- abi: 103 passed (`call::LAST` at MEMORY_ATTACH).
- taajfs: 420 passed. The new test holds four files, writes over, removes, cuts, changes the metadata of one, mounts the volume anew (a restart), and holds again only the unchanged one. It is read as it was through writes and churn, and the volume checks clean.
- fileserver: 251 passed. New: `a_held_file_is_held_again_by_its_version_after_a_restart` (DiskStore, a remount), and pagerhold's two tests.
- servicefile `cargo test --release` (a new manifest): passed.

**Hand mutants, each applied alone and restored** (13, all killed; 14 runs):
- taajfs: `hold_version` keeps any version; `HeldVersion::of` hashes the inode (bug 1's design); `from_bytes` reads the layout from the size's bytes. Before bug 1's fix, against the first design: its version check off, and its `to_bytes` with a field swapped.
- fileserver: `hold_again` holds the file whatever its version (run against both designs); KeptPager's words swapped; a version longer than a byte cut silently; a record with no path taken.
- kernel library: `forget_asked` leaves pages Asked; `orphan_deadline` without its "none will come" arm; `orphan_deadline` ignores the patience; `orphaned_at` not kept off 0.

**Boot mutants** (pagerrestart64-test, each built and booted alone):
1. A toucher waiting for an Asked page is not woken by the pager's close: killed ("a toucher waiting for an unanswered page was not woken by its pager's close").
2. MEMORY_ATTACH of a new pager leaves the time the old one was found gone: killed ("the toucher did not ask the new pager (with its key) for the page the old one never gave": it waited out the 20 s instead).
3. A touch with no pager ends the program as a plain kill (KILLED), not by SIGBUS: killed ("/pagergone ... ended with -1000, not by SIGBUS (-1107)").
- Bug 1's and bug 2's states each failed the boot too (the first two boots above).

## Not done

- **The map cache** of the restarted service starts empty. A program started again after the restart gets a new paged object of the file, not the old one: it shares no pages with the one still running.
- **The pages given** are not known to the new pager. Its first FILLs read ahead into pages already there, which the kernel passes over: a few reads more, once.
- **swapd** keeps no pager handles in a hold: a swap object's STOREs lived in the old swapd's memory and file. When swapd is gone, a touch of a page it stored now fails after the wait (SIGBUS). Before, a toucher waiting for a FILL waited for good, and a later one was ended as for a bad address. A swapd started again could attach itself the same way, if it kept its objects and its file's map in its hold.
- **An older version after a restart** cannot be had (above). A file written while a program runs from it, and fs restarted before the program ends, ends that program at its next page not read.
- **AArch64's pagerrestart test** is not wired up: the x86_64 boot covers the kernel's generic code, and AArch64's fault entry is the same call (`signals::bus_error`), compiled and booted by aarch64-test and aarch64-paged-test.

## Testing note

**Boots, each passed on this branch** (x86_64 under KVM, AArch64 under TCG):
- pagerrestart64-test: the new test (the third boot; the first two found bugs 1 and 2). Its log: the toucher's pager gone with `1 pages waited for`, the page not there failing after 2000 ticks, the kernel finding fs's pager gone between the kill and fs back, `2 given a new pager, 1 whose file's version is gone`, both programs `marker 1 ... 0 words wrong`, and `/pagerlate ended with 11, /pagerkept with 11, /pagergone with -1107`.
- paged64-test, aarch64-paged-test: J29's paged programs, unchanged.
- quickboot64-test, boot64-test, aarch64-test.

**Kernel check builds:** the AArch64 kernel builds and boots (its fault entry's SIGBUS); RISC-V's and LoongArch's entries take the same three lines: `cargo check` of the kernel for LoongArch is clean, and for RISC-V its only errors are the user programs it embeds, not built here.

**What to try by hand:**
1. `pagerrestart`: its lines, then the pass line.
2. Start a big program from the disk (rustc), `service kill fs` while it runs, and let it go on: it finishes. The fs says `1 given a new pager`.
3. As 2, but write over the program's file before the kill: the program ends by SIGBUS at its next page not read, and the shell says so.

Automated: `make pagerrestart64-test` (in test64's list), `make paged64-test`, `make aarch64-paged-test`.
