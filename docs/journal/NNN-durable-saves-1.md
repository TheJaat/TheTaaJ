# durable-saves-1: write-then-rename saves kept whole across a restart of the file service, and init's build-code read with a deadline

## Why

swap-restart-2 (journal NNN-swap-restart-2) gave every STAT_SYNC answer a lost-writes epoch and added `Files::durably(path, write)`, which writes again when a file service restarted and lost writes it had answered. It left two holes open:

- **Write-then-rename saves.** settingsd's /etc/settings, edit's and paint's saves, pkg's records and lists, and init's /etc/init/enabled are each written to a new name and renamed over the old one. The rename commits the held writes with it, so a power cut leaves the old file or the new one. A file service that restarts between the writes and the rename, and whose intent log cannot make the writes again, is different: the writes are gone, and the next service renames whatever its disk has (a short file, an empty one, an old temporary file) over the good one. The save then reports success, or fails after the good file is gone.
- **init's build-code read** (paged-hang-fix-1's Not done 1). init mapped the program's file (TRUSTED_PAGER) to read its ELF header and the zero tail, and `taaj::signed`'s digest mapped it whole to hash it. A stalled disk then stops that start's carry thread for as long as the disk stalls (bounded by CARRY_THREADS_MAX, never the main loop), and a page the file service cannot give (K294) is a fault that ends init. imaged reads the same files with MEMORY_READ and a deadline (loader-safe-1).

## Design (written before the code, reviewed)

### The save

One helper, `fileserver::writeback::durably_renamed(probe, write, rename, passing, lost)`, generic over the error so it runs on the host against a model, and `Files::durably_renamed(path, write, rename)` / `Files::save_whole(path, temporary, bytes)` over it in taaj. `probe` is a STAT_SYNC of the target's directory (the epoch, as `durably`'s), `write` writes the temporary file whole (safe to repeat: it starts from an empty file each time), `rename` renames it over the target. Each try:

1. `probe` - everything held committed; the epoch E0.
2. `write` - the temporary file, held by the service, not yet committed.
3. `probe` - the temporary file committed; the epoch E1. **E1 != E0: a service in between lost answered writes, maybe these: the rename is not made**, the try is spent and the whole save made again. This is the step that closes the hole: the rename only ever names a temporary file that is whole on the disk.
4. `rename` - committed at once (RENAME is never held), with nothing held left to commit.
5. `probe` - the epoch E2. E2 != E0: written again (the rename may or may not have been made; either way the target is the old whole file or the new one, and the next try puts the new one again).

All three epochs equal: the new file is on the disk, and the save returns Ok. A request cut off by the restart (`passing`: Unreachable) is a try spent and the whole save made again. Any other error is returned at once; the caller removes the temporary file, as before. After DURABLY_TRIES tries, `lost` (DiskError). No epoch on any side (a service from before swap-restart-2, FAT, the RAM store): write, sync, rename, sync - the power-cut guarantee as before, two syncs more.

Why it holds. The target only changes at a rename. A rename made at step 4 names a temporary file committed at step 3 by a service with epoch E0 - the same service that answered step 1, or one whose start lost nothing (its intent log made everything again). So the file renamed is whole, and the target is always the old whole file or the new whole one, whatever restarts and wherever. Ok is returned only when E2 == E0: no service between steps 1 and 5 lost anything, and the rename was answered, so the new file is on the disk.

What it costs: three STAT_SYNCs per save instead of none. Saves are by a person or an update, never in a loop.

### Adopted

- settingsd's `save`, init's `keep_enabled`: `save_whole`.
- edit's and paint's Ctrl+S (`fileserver::save`): the write and the old file's mode and attributes put on the temporary file are `write`; the rename is `rename`. `put_in_place` stays for the chooser.
- The file chooser's save (edit's and paint's Save As): the application writes TARGET.saving through a copy of the chooser's open file, so the bytes cannot be made again. The chooser asks the epoch (after a sync) before it hands the file out, and at the end syncs the file through its own handle, puts the old mode and attributes on it, and asks the epoch again: an error, or another epoch, and the file is removed, never renamed.
- pkg: `pkg::switch::Disk` gets `put(new, path, bytes)` and `copy_put(from, part, path)`, written as the write (or copy) then the rename by default; `pkgdisk::OnDisk` gives both through `durably_renamed`. Every write-then-rename in `pkg::record`, `pkg::switch` and `pkg::system` uses them, and so do `pkg`'s own `put_whole` and package copies.

### init's build-code read

- The digest (`taaj::signed`): the object read with `memory_read_until`, MEMORY_COPY_MAX at a time, each piece's deadline 3 s from when it is asked (imaged's COPY_STALL_NS), and hashed as it comes. A stall, a bad page or a paged object that is not a file service's: Unsigned, with why. Used by init's build-code check and by the shell's signature check: neither maps the program any more.
- init's `carried_code`: no mapping. The ELF header and program headers are read by `memory_read_until` (the first 64 KiB at most), and the dynamic section, if one is named, the same way; whether the program is dynamic is decided from those (`imaged_decide::dynamic_by`, `dynamic` itself made a call of it so the two cannot differ). The zero tail is read the same way. A read that fails refuses the start: an error to the requester, never a stalled thread or init's end.

### The design's review

The design and the first code were given to an independent reviewer with the goals. It found the core sound (the order never renames a file whose writes may be lost; every write starts from empty; `dynamic_by` answers as `dynamic` on a whole file), and:

1. **The chooser's first form synced its own handle only** (medium-high). errseq tells a loss once per open file, and the application's handle is the same open file: an application that called fsync first used up the error, and the chooser's sync then passed and renamed a short file. Fixed: the epoch asked before the hand-out, compared at the end.
2. **The chooser put the mode and attributes on after its sync** (low): a loss between them and the rename lost them without a word. Fixed: they come before the epoch is asked again.
3. **init's main loop could wait longer** (medium): `keep_enabled` retried an answer that had not come in its 2 s. Fixed: `Files::save_whole_passing`, init's passing nothing - tried again only when an epoch moved.
4. **init's message for a write that failed** named the wrong file. Fixed.
5. **Program headers past the first 64 KiB, or a dynamic section over 64 KiB**, were decided differently from before. Fixed: the headers read up to their end (1 MiB at most), sections up to 1 MiB, in MEMORY_COPY_MAX pieces. Past those bounds (no linker makes such a file) the start is refused or counts as dynamic.
6. A read error inside the signature check is said as "not signed" (the start is still refused, nothing hangs): left, in Not done.
7. A save whose last rename was made but whose last epoch moved says "not saved" though the new file is in place: acceptable under "old or new", in Not done.

A second reviewer, given the fixed code and the goals, found no way left to put a short file over a target, and one low finding: a chooser save whose first epoch could not be asked was handed out all the same and refused at its end with the wrong reason. Fixed: such a pick is refused at once, as a file that cannot be opened. Its other notes (hand-made ELF files past the 1 MiB bounds; a stalling disk costs a deadline per piece, on the carry thread, never the main loop) are as designed.

## What changed

- `fileserver::writeback::durably_renamed` and `renamed_once` (the order above), with host tests.
- `fileserver::save::carry_over`: the old file's mode and attributes onto the `.saving` file, `put_in_place`'s first step, now its own.
- taaj `Files`: `durably_renamed`, `save_whole`, `save_whole_passing`, `save_beside`, `directory_epoch`; `durably` shares `directory_of`.
- settingsd `save`, init `keep_enabled`: `save_whole` (init's with no passing errors).
- edit and paint Ctrl+S: `Files::save_beside`. paint's comment that every write is committed before it is answered (untrue since write-batch-1) corrected.
- chooser: `Saving` keeps its open file and the epoch asked before the hand-out; `end_save` as above.
- pkg: `Disk::put` and `Disk::copy_put` (defaults as before), used by `record::write`, `switch::switch`, `switch::came_up`, `system::snapshot_taken`, `commit`, `apply`'s copy of the old file, `kernel_marked`, `at_boot`'s kernel.good, `came_up`. pkgdisk: `put` (`save_whole`), `copy_put`, and `put_by`/`put_copy`/`copy_whole` with a `Failed` error that keeps a restart's error passing and a package's own failure final. pkg: `put_whole`, the packages' copies and the system update's staged files through them; its own copy of `copy` gone.
- `taaj::signed`'s digest: MEMORY_READ with a 3 s deadline a piece, hashed as read (`read_deadline`, `read_refusal`, `READ_STALL_NS`).
- init `carried_code`: no mapping; head, headers, dynamic section and zero tail read with deadlines; a read that fails refuses the start ("error: NAME cannot be read: why"). libc `imaged.rs`: `dynamic_by`, `names_a_library`, `decide_linked` (`dynamic` and `decide` are calls of them).
- The merge of paged-hang-fix-1: `serve.rs`'s WRITE_FROM copy kept fs-bulk-1's reused buffer with paged-hang-fix-1's refusal; display's wallpaper kept `set_wall` with a RESIDENT mapping's `*const`. TheKernel: merge commit on branch durable-saves-1 (swap-restart-1's d996ad39 and paged-hang-fix-1's 75bda848). `make idl-check` passes.

## Not done

- **logd's ordinary log lines** are still appended between syncs and not kept to be written again: doing so needs logd to keep every line since its last sync, sync with an epoch, and write again from the size the sync said - with its turnover and give-back in the way. Not cheap; left.
- **libc's syncfs epoch at each open** (Linux's errseq per open file description) needs the epoch without a sync - a plain STAT that says it, a protocol change - or a full commit at every open. Left.
- **The chooser cannot make a save again**: if the epoch moved, the save is refused and the old file kept, but the application has already been told by its own write that it saved (the chooser's answer does not reach it). A protocol change to wait for the chooser's end would close it.
- **A save may say "not saved" when it was**: the last try's rename made, its last epoch moved. The target is whole either way.
- **A read error inside the signature check** is said as "not signed", not as the read's error.
- **Removes held by the intent log** (fs-meta-1) and lost by a restart come back: pkg's `came_up` removes `boot.tried` after its rename; such a remove lost leaves a tried mark that the next start reads as a failed try. Not a write-then-rename; not changed.
- **init refusing an unreadable build-code file has no boot test**: it needs a start on carried.build-code (procmacro64-test, which needs the dynamic rustc, not built in this tree).

## Bugs

1-5 of the first review and the second's finding above (the chooser's errseq race, its late mode and attributes, init's longer wait, init's message, the header and section bounds), all in this branch's first code, fixed before any push.

## Tests

Host:
- `cd fileserver && cargo test --release --lib` (capped): 463 pass, 3 new in `writeback`, against a model of file services one after another - a write held until a sync or a rename commits it, a rename that commits everything held with itself, and a service that ends before a request (losing what it held with a new epoch; making it all again from its intent log; losing it with no epoch kept after), or cuts a request off before or after serving it:
  - `a_save_leaves_the_old_file_or_the_new_one_whatever_restarts`: an end at every request of three tries, of each of five kinds, alone or with a second one at every request of the next try, on services with an epoch and from before (11,040 cases). After every request the target, on the disk and as a reader sees it, is the old whole file or the new whole one; every save ends Ok, and then an end that loses what is held leaves the new file.
  - `a_service_that_restarts_at_every_request_keeps_the_old_file`: an end that loses writes before every request: nothing renamed, DiskError after three tries, the old file whole; one that cuts every request off: its error, nothing renamed.
  - `a_quiet_save_is_three_syncs_a_write_and_a_rename`: the order, a moved epoch after the rename made again, other errors returned at once, an epoch on one side only a change.
- Hand mutants of `durably_renamed` (`cargo mutants` is not installed), 7, all killed: no check before the rename; the rename before the check; no check after it; its result ignored; a cut request returned at once; one try only; the first probe after the write.
- `pkg`: `cargo test --release`: 137 pass (the defaults of `put` and `copy_put` keep every mock's behaviour).
- libc `imaged.rs` (`rustc --test`, as `make libc-test`): 41 pass, 1 new: headers and the dynamic section read apart give `dynamic`'s answer on the whole file.
- `cd servicefile && cargo test --release --test user_files`: 9 pass. `make idl-check` passes.

## Testing note

x86_64, one boot at a time, on TheJat-WSL:
- On the first build: `fstools64-test`, `edit64-test` (its save through `save_beside`), `paint64-test`, `chooser64-test`, `settingsescape64-test` (settingsd's saves), `signcheck64-test` (the digest read with deadlines), `pagedhostile64-test`, `swap64-test`, `boot64-test`: all passed.
- On the build with the reviews' fixes: `chooser64-test` (twice, the second on the final chooser), `sshkeys64-test` (init's `keep_enabled`: `service enable sshd`), `faults64 FAULTS_KINDS=service FAULTS_RUNS=20` (20 of 20 recovered; run 17 killed fs after 77 acked writes), `sysupdate64-test TEST_DISK_BLOCKS=12288` (pkg's records, lists, staged files and copies through `put`, `copy_put` and `put_by`, ten boots with cuts and rollbacks), and on the final build `pagedhostile64-test`, `settingsescape64-test`, `boot64-test`.

**sysupdate64-test fails at the default 8192 blocks, before this branch too**: the disk mounts with 177 blocks free, and the first update's copy of the old `ls` (previous/2.part) is refused "the file system is full". The same failure with this branch's pkg and pkgdisk put back to the merge's (a run on purpose, to tell); with 12288 blocks it passes. The programs on a test disk have outgrown 8192 blocks for this test; its disk wants a size of its own (`make-test-disk`'s second argument). Not changed here.

Not run: `procmacro64-test` and `cargo-procmacro64-test`, the only boots that start a program on carried.build-code (init's `carried_code`): they need the dynamic rustc (`make rustc-dynamic64`), not built in this tree. The full test should run them: a refusal "error: rustc cannot be read: ..." there would mean the deadline reads fail on a good file.

By hand, on a disk from `make run64`:

| Type | You should see |
|---|---|
| `display contrast on` (kept by settingsd), then at once `service kill fs`, then `cat /etc/settings` | the setting there, the file whole |
| `edit note`, type a line, Ctrl+S, then `service kill fs` and `cat note` | the line, or the old text if edit said "not saved" - never an empty or cut file |
| `service enable sshd`, then `cat /etc/init/enabled` | sshd listed |

