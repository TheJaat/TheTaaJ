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
- pkg: `pkg::switch::Disk` gets `put(new, path, bytes)` and `copy_put(from, part, path)`, written as the write (or copy) then the rename by default; `pkgdisk::OnDisk` gives both through `durably_renamed`. Every write-then-rename in `pkg::record`, `pkg::switch` and `pkg::system` uses them, and so do `pkg`'s own `put_whole` and package copies.

### init's build-code read

- The digest (`taaj::signed`): the object read with `memory_read_until`, MEMORY_COPY_MAX at a time, each piece's deadline 3 s from when it is asked (imaged's COPY_STALL_NS), and hashed as it comes. A stall, a bad page or a paged object that is not a file service's: Unsigned, with why. Used by init's build-code check and by the shell's signature check: neither maps the program any more.
- init's `carried_code`: no mapping. The ELF header and program headers are read by `memory_read_until` (the first 64 KiB at most), and the dynamic section, if one is named, the same way; whether the program is dynamic is decided from those (`imaged_decide::dynamic_by`, `dynamic` itself made a call of it so the two cannot differ). The zero tail is read the same way. A read that fails refuses the start: an error to the requester, never a stalled thread or init's end.
