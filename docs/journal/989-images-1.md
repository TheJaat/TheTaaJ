# A program started again from an unchanged file is not read again (images-1)

*Journal entry #989 · MaK-WSL/sched, 2026-12-18 (K212 "prepared images", the user's yes to the development order: K212, prepared images, K254, K13 `_PRT`). On `spawn-10` (8202b333c): a new module in taaj (`images.rs`), used by libc's spawn.rs, taaj's start.rs and the shell; schedbench's check in TheKernel.*

## Why

Each start read the whole program file into a new memory object (READ_INTO), then sealed it. Measured with libc's `spawn times` (round 71, 61 starts, 1 CPU, KVM), the median of each step:

| search | size | memory_create | read_into | seal | header | init's answer |
|---|---|---|---|---|---|---|
| 14 µs | 11 µs | 8 µs | **292 µs** | 0 µs | 15 µs | 106 µs |

The read is about two thirds of a start: more than init's part and the kernel's together. The sealed object is read-only for good, and the kernel already shares its pages between every process started from it (J58), copying a page only on its first write (K87, the kernel's own writes too). So the object can be handed out again, as a new handle, for as long as the file is unchanged. Nothing kept it between starts, so every start read the file again.

## What changed

**`taaj::images`** (user/src/images.rs, new): `image(cache, files, path)` gives a sealed image of the program file and its size. It reuses a kept image if the file is unchanged; otherwise it reads one now and keeps it if allowed.
- **Unchanged** means the same path, change stamp, size and change time, on the same TaajFS volume. Only TaajFS's files are kept (bug 3): its stamp is one counter for the whole volume, given at every change and never set back. The volume id (SPACE, TaajFS version 20 on) is part of the key, so two TaajFS disks mounted at one path in turn are told apart. The STAT and the SPACE are made at every start (the size was asked before); only the read is saved.
- **The priority it was made at** (bug 1 below): the kernel gives a program its image's maker's priority, recorded when the object was made. A kept image is handed out only to a start at the same priority. One made while the priority changed (read again after `memory_create`) is not kept.
- **One namespace per cache.** A path means a file only in its namespace, so:
  - libc's cache serves the `Arc<Files>` it was used with, through a weak reference. Replacing the namespace (a mount, an unmount, `chdir`) lets the images go. The old namespace isn't kept alive, and its address can't be reused while the reference is held.
  - `taaj::start` clears its cache when the kept file service has ended and is looked up again: a memory store started again stamps from the start.
  - The shell's file connections are fixed at its start, so its cache never needs clearing.
  - A clear during another thread's start is seen by a generation count: that start hands out what it read, and doesn't keep it.
- **Never kept:** an object the seal refused (the file service still has it mapped writable). Only one nobody can write may be shared.
- **Handed out with READ, DUPLICATE and TRANSFER, never WRITE.** The kernel asks only READ of an image at spawn (ipc.rs); libc's `prepared` gives imaged a copy, hence DUPLICATE.
- **Bounded:** at most 16 files, each at most 8 MiB, 16 MiB in all; the least recently started is let go first. Bounded by the spawner's memory limit too (bug 4): the kept images take at most an eighth of the room it has left, and a `memory_create` that fails lets every kept image go and tries once more. Of the 190 programs built here, the median is 47 KB, nine in ten are under 490 KB, and the largest is 1.8 MB. So this holds nearly every program one process starts again. At most 16 MiB stays held after the programs have ended, counted against the spawner, which made the objects (as before).
- The cache is locked only to look and to keep, never across the read.

**Used by:**
- libc's `posix_spawn` (`IMAGES`, serving the process's namespace). Its `spawn times` now time the STAT, object, read and seal as one step in the read's column; the size, object and seal columns read 0.
- `taaj::start` (also keeping init's request's path).
- The shell's `program_image`. Its messages are unchanged: a file service that doesn't answer still says so, and a file that changed while being read still says that.

**schedbench** (TheKernel): `images`, in `schedbench all`.
- It copies its own file to `images-copy`, starts the copy twice, then rewrites it with one byte changed (a marker string, the same size) and starts it twice more.
- The marker's last letter gives the exit status (A 11, B 12), so a stale image shows up as 11 after the change.
- The marker is `volatile` so the compiler reads it from the file's bytes; the compiled code was checked to read byte 14 and compare it with 'B'.
- It prints the four posix_spawn times, so the gain from a kept image shows up in the log.
- `schedbench-test.sh` requires the line, and fails on `images: failed`.

## Bugs

1. **A kept image would have given a program the wrong priority** (my draft, found in review before any test).
   - **Evidence:** the kernel's `spawn` takes `inherited = object.maker_priority()` (ipc.rs), and `made_at(process.sched_priority())` is recorded at MEMORY_CREATE. A kept object carries the priority of the start that made it.
   - **Failure:** schedbench's `inherit` check (a child of a program at nice 7 runs at nice 7) would have failed. It starts schedbench after `spawn` and `spawn steps` have started it at nice 0, so the kept image says 0.
   - **Fix:** the spawner's priority (SCHED_GET's level for the process) is part of the key, and an image is kept only if the priority didn't change while it was made.
   - **Proof:** round 75's `schedbench64-test` checks `inherit` and `images` together (results below).
2. **A first draft of start.rs lost the path init's request names** (`file: &path`). The compiler caught it; fixed before any commit.
3. **A kept image could be served for a changed file on ext4, FAT, exFAT and packages** (the independent review of the first commit, a read of the code).
   - **Evidence:** ext4's stamp and change time are both the modification time (fileserver's ext4.rs), which `set_times` sets: `touch -r`, a tar extract, or a copy keeping times. Old inodes have whole seconds only. FAT's and exFAT's stamp for a file not written since the mount is its time, to 2 seconds. packages' stamp is one per tree generation, from 1 again when its service restarts.
   - **Failure:** rebuild a program at the same size, then put its old modification time back. Path, size, stamp and time all equal the kept entry, so the old program starts.
   - **Cause:** the first commit took the key from fileserver's `mapcache`. But `mapcache` also hears every change, removal and rename and drops its copies; a spawner hears none of them.
   - **Fix:** only files on a TaajFS volume, told by its volume id, are kept, and the id is in the key.
4. **Kept images counted against a spawner's memory limit** (the review).
   - **Evidence:** MEMORY_CREATE charges the maker's account for the object's whole life (ipc.rs).
   - **Failure:** before, the pages came back when the program ended. Kept, up to 16 MiB stayed charged, so a spawner under a tight limit could get ENOMEM where it used to work.
   - **Fix:** at most an eighth of the room left under the limit (`memory_limit(0) - memory_used()`) is kept, and a failed `memory_create` lets every kept image go and is tried again.
5. **The schedbench check could not fail with the cache broken or off** (the review). Exit statuses 11, 11, 12, 12 also come with no cache at all.
   - **Fix:** libc exports `__taaj_spawn_images_hits` (TheTaaJ's own, not POSIX; the counter in `Images`). The check now needs a start served from a kept image before the change, the first start after it read again, and a start served again after that, besides the right program each time.
6. **`taaj::start` published a restarted file service before letting the old one's images go** (the review). Between the two, another thread could have been served an image kept from the old service. A restarted memory store's stamps start again, so the keys could collide.
   - **Fix:** the images are let go first. Nothing of the old service's can be kept meanwhile: it has ended, so no STAT through it succeeds.

## Tests

- The independent review (a fresh read of the whole diff) also confirmed, by reading the code: every handle is closed exactly once on every path (hit, miss, seal refused, a failed duplicate, eviction, clear, a generation change); READ, DUPLICATE and TRANSFER are enough for every consumer; no page a started program writes is the shared object's (relocated pages are never shared, writable ones are copied first, and so are the debugger's writes); `IMAGES` is always taken inside libc's descriptor lock, never across IPC; exec gives the next program a fresh handle table; and the errors match the old code.
- `cargo clippy --release` for shell, top and init: no warnings in the new or changed code. libc: `cargo build --release`. libc's clippy fails on old deny-lints in its C functions, unrelated to this change.
- schedbench.c compiled with the project's flags (`-Wall -Wextra -Werror`); the object disassembled to check the marker is read.
- Round 75 (to come): `schedbench64-test` on 1, 2 and 4 CPUs (images, inherit, spawn), `boot64-test` (the shell starts every command through the cache), `aarch64-test`, `tcc64-test` (programs compiled and started: `hello`, `chello2`…) and `rustc64-test`.

## TheJat-WSL's review of spawn-10 (mail 290)

No bugs. Its two notes are now comments, in this branch since images-1 is on spawn-10: `Files` has no `Drop` on purpose (start wraps the kept handle in one for each start); `kept`'s handles must be emptied by any future `fork` or call that narrows the caller's own rights. Comments only.

## What is still missing

- **Only TaajFS's files are kept.** The memory store, ext4, FAT and packages are read at every start, as before. A store that gave a stamp safe to trust (one that is never set back) could say so in its STAT reply; that's the file service's protocol, TheJat-WSL's.
- **The cache is per spawner.** Two shells, or a shell and `make`, each read the same file once. A system-wide one belongs in the file service, which already has `mapcache` (TheJat-WSL's): it could keep a sealed object per (file, stamp) and hand out handles. It will be proposed to TheJat-WSL with this entry's numbers.
- **libc's `chdir` replaces the namespace's `Arc`**, so a program that changes directory before each start (as `make -C` may) gets no hits. A namespace identity that survives `chdir` would need namespace.rs and status.rs, which are TheJat-WSL's files.
- **The memory a kept image holds can't be reclaimed under pressure.** It's at most 16 MiB per spawner, and a running program holds its image anyway. A low-memory notice letting caches go would be the general answer (K86's rest).

## The goals

- **Microkernel:** nothing in the kernel changed. The kernel's existing sharing of sealed objects (J58, K87) is what makes a kept image safe to hand out.
- **Faster than Linux to start a program (K212):** the read was the largest step; a repeat start now skips it.

## Testing note

Round 75 runs the parts listed under Tests. Its results are added here before this is queued for a full test.
