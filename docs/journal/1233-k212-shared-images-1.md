# k212-shared-images-1: a program another spawner started is not read again - the file service's image, made the spawner's own

*Journal entry · MaK-WSL/sched, 2026-12-23 (K212 "start a program faster than Linux", M6). On m5-all-1 (766c72f96), TheKernel at 3cbdf68. TheTaaJ: `user/src/images.rs` (`image_with`, `shared_image`), `user/src/files.rs` (`Files::map`), `libc/src/spawn.rs` (TAAJ_SPAWN_SHARED, `__taaj_spawn_images_shared`, imaged's image made the spawner's own). TheKernel: `kernel64/scripts/schedbench.c` (`images`, `second`), `kernel64/scripts/schedbench-test.sh`. Nothing in the kernel, the file service or the protocol changed.*

## Why

images-1 (entry 989) keeps a sealed image of each program file a spawner started, so its next start of the same unchanged file skips the read, the biggest step of a start. "What is still missing" said: the cache is per spawner. Two shells, a shell and `make`, a program and the one it starts: each reads the same file once, at the full price. A system-wide image belongs in the file service.

## Design

**The file service already keeps one: MAP's (J79).** MAP answers "these bytes of this file" with a sealed memory object, the same object for everyone who asks for the same bytes of the same unchanged file. `mapcache` keeps it; a write, rename or removal of the file, or of a directory it is in, makes the service forget it (`watch::Change`), and the change stamp and size are in its key besides. So nothing new was needed in the service. A spawner now asks MAP for the whole file (`Files::map`, new: by name, links followed, on the same channel a READ_INTO of that name would go).

**The order of a start** (`taaj::images::image_with`, used by libc's `posix_spawn`, `taaj::start` and the shell):
1. STAT, as before: the size, and a directory is not started.
2. This spawner's own kept image, if it keeps one of this path. Only then is SPACE asked, for the volume in its key, so the shared path pays one request fewer than images-1's.
3. The file service's image: MAP of offset 0, the file's size plus one byte.
4. Otherwise the file is read here, as before, and kept here if images-1's rules allow. That is when the service keeps no images (NotPermitted: the memory store, ext4, FAT, packages), holds all it may (Busy), or the file is past one MAP (4 MiB; files of 4-8 MiB are still kept per spawner).

The decisions:

1. **The priority and memory limit: the spawner composes the image (MEMORY_COMPOSE, one piece).**
   - The rule (entry 989's bug 1): the kernel gives a program its image's maker's priority, and also its memory limit (`spawn_from`: `object.maker_priority()`, `object.account().limit()`). init starts every program, so the maker is how the kernel knows who asked. An object made by fs would start every program at fs's priority and under fs's limit. A program at nice 7 would start its children at fs's priority, and a program under a memory limit would start children with fs's (bigger) one: an escape from a sandbox's limit, not only a wrong number.
   - Options weighed: (a) the kernel keeps the priority with the spawn, not the object. But the spawn is init's call, so the kernel would need a new way to learn the real requester, or to trust init to name it: a new kernel interface, for what already works. (b) Images keyed by priority in fs: one copy per priority level, and it still leaves the limit wrong. (c) The spawner makes its own object from fs's pages.
   - Chosen: (c), with what the kernel already has. MEMORY_COMPOSE (spawn-5) makes a sealed object out of pages of other sealed objects: the frames are shared, not copied, and the composed object records its composer as maker (`limited_by` its account, `made_at` its priority now). One system call, a list of 8 bytes per page in the kernel. No kernel change, and the rule stays exactly the kernel's: whoever asks for a start is the maker of what is started. The composed object also has no WRITE (`Rights::composed`): READ, DUPLICATE and TRANSFER, as images-1 hands out.
   - Since the priority is taken at every start (the compose), no image is keyed by priority on this path.
2. **The memory is fs's, inside MAP's budget.**
   - The composed object charges nothing; the pages are fs's object's, counted against fs while any program runs from them. That is MAP's existing bound: fs may hold at most MAP_BUDGET (32 MiB) more than it did at its start in copies, its own and those others hold, and always keeps MAP_HEADROOM (16 MiB) below its limit. Past that, MAP answers Busy and the spawner reads the file itself, charged to itself as before.
   - So nobody can exhaust fs through this. Running many distinct programs (or holding many mmaps, as before) can fill the budget. Others then get Busy and start at images-1's speed, not slower. A hit takes no new memory: fs answers it before any room check.
   - Under memory pressure fs keeps no copies (`may_keep`), and every MAP makes a fresh one that goes when its programs end.
   - Across all spawners this is less memory than before: one copy per file, not one per spawner.
3. **An image from fs is not kept in the spawner's cache.** Kept there, it would hold fs's budget for the spawner's whole life: a busy shell's 16 images could take half of it, and every other spawner would get Busy. A repeat start through fs costs one MAP round trip and a compose, about what images-1's hit costs (its SPACE round trip and a duplicate): measured below. The spawner's cache now holds only objects it made and is charged for, exactly as in entry 989.
4. **Security: the same checks as a read, by the same code.**
   - MAP by name goes where READ_INTO of that name goes (`route_for`, its private root, its mount). The service resolves it with the same `Nodes::resolve` a READ_INTO goes through (`map_target`/`serve_into`). That function applies the channel's view (K108: what a user may not see is NotFound) and refuses REMOVED.
   - `mapcache` is looked at only after that check has passed for this asker, so an image of one user's file is never given to someone who could not read the file.
   - A user's key let go (K184) clears the cache. A file with two names is never kept (`cacheable`): a write through the other name would not be heard.
   - The handle is never writable. MAP gives READ, DUPLICATE and TRANSFER on a sealed object, and the composed one is sealed with no WRITE.
   - A file service the spawner can't trust (a mount of someone else's) gains nothing. MEMORY_COMPOSE refuses a piece that is not sealed plain memory, so an object its maker could still write is never started from: the spawner reads the file instead. Reading through that service was already trusting it for the bytes.
5. **Invalidation and restarts are MAP's.**
   - A change through the service forgets the copy before the next MAP is served (`forget_changed` runs first in `map`). The stamp and size are in the key too, should a change come that no list tells.
   - fs restarted: the new one starts with an empty cache. Objects given out before are immutable snapshots of a whole file. A program started from one runs the file as it was when it was asked for, as with a read.
   - On the spawner side nothing from fs is kept, so there is nothing to invalidate. images-1's own cache rules are unchanged.
6. **A file that changed between the STAT and the MAP.**
   - MAP is asked for one byte more than STAT's size. A file grown since answers more bytes than that size, and is refused as a read that brought another size is ("changed while it was being read", in the shell's words). Asking for exactly the size would have answered the grown file's first bytes: a program that never was.
   - A file rewritten at the same size is given whole, the newer one, as a read would be: fs serves one request at a time, so the copy is one version.
7. **A measuring switch.** TAAJ_SPAWN_SHARED=0 in the new program's environment (as TAAJ_SPAWN_TIMES=1) makes libc skip step 3 for that start. That is how the "before" column below is measured in the same boot, by the same spawner.

## Bugs

1. **A program linked against shared libraries started with imaged's priority and memory limit** (found while settling decision 1, by reading).
   - Evidence: libc's `prepared` hands init imaged's image when imaged links the program (`Start::Image`). imaged makes it with `memory_compose` (imaged.rs), so its maker is imaged, and `spawn_from` takes `maker_priority()` and `account().limit()` from it.
   - Failure: a dynamically linked program started by a program at nice 7, or under a memory limit, ran at imaged's priority and under imaged's limit. Not seen in a test: `inherit` (schedbench) starts schedbench, which is static.
   - Fix: libc composes imaged's image once more, one piece, pages shared (`mine`), so the spawner is its maker. If that cannot be done (no room for the page list), imaged's image is used as before.
   - Proof: by reading the kernel's `spawn_from` and `memory_compose`, and imaged64-test (below), which starts linked programs through it. No test checks a linked program's priority yet (see Not done).

## Numbers

Measured by `schedbench all` in schedbench64-test, its `images` part (KVM, MaK-WSL, one boot per CPU count, with other trees' tests running on the host).
- **A second spawner** is a new process, its own cache empty, started by schedbench after schedbench itself started the program (`images-copy`, a 370 KiB copy of schedbench) many times.
- Each second spawner starts the program four times. Three use the file service's image (now). Three use TAAJ_SPAWN_SHARED=0, so libc reads the file itself and keeps it (before: images-1, the per-spawner cache only). The two kinds take turns.
- "Start" is the time of `posix_spawn`'s call. "Read step" is libc's `spawn times` read column: STAT through to the image in hand.
- Each figure is the median of three.

| CPUs | 1 | 2 | 4 |
|---|---|---|---|
| a second spawner's first start, before (it reads the file) | 1582 us | 1655 us | 1642 us |
| the same, now (the file service's image) | **1158 us** | **935 us** | **1118 us** |
| ... its read step, before / now | 577 / **59** us | 427 / **90** us | 458 / **127** us |
| its fourth start, before (its own kept image) / now (the file service's image again) | 530 / 486 us | 260 / 254 us | 253 / 283 us |
| ... its read step, before / now | 54 / 47 us | 44 / 47 us | 84 / 92 us |

- **The gain:** a second spawner's first start of a program another has started is 424-720 us shorter (27-44%). Its read step falls from 427-577 us to 59-127 us.
- **A repeat start costs what images-1's did:** a MAP answered from fs's cache plus a compose (STAT, MAP) costs the same as the per-spawner cache's hit (STAT, SPACE, a duplicate), within the noise. So not keeping fs's images per spawner (decision 3) costs nothing measurable.
- **The first start of any process is slow:** about 1 ms, of which the steps libc times (search to init's answer) are 200-300 us. The rest is outside them: the process's first path requests and setting up what libc keeps. That is the next thing to take apart for K212.
- **Earlier runs agree.** Two earlier runs of the same test (before the four-start layout) gave read steps of 41-127 us with fs's image against 250-1054 us reading. One of them ran each second spawner's two kinds in one process, which put the private root's opening (j115-13, at a process's third path request) into different starts of each kind. That is why the final layout starts each kind in a process of its own.
- Correctness, from the same runs: the copy rewritten in place ran its new contents every time, on all three CPU counts, while 10 of the parent's starts were given the file service's image. A stale copy would have exited 11, not 12.

## Tests

- **Host:**
  - `cargo check --release` of shell, init and top (taaj with it) for x86-64, and of shell for AArch64: no warnings. `cargo clippy --release --bin shell`: nothing in the changed code.
  - libc's `cargo check --release` for x86-64 and AArch64: no warnings.
  - schedbench.c compiled with the project's flags for TheTaaJ on x86-64 and AArch64 (`-Wall -Wextra -Werror`), and with the host's clang for Linux (`tools/schedbench-linux`'s case: `second` and the check are TheTaaJ's only).
- **fileserver's host tests** (`cargo test --release`; nothing in it changed): 244 + 3 passed, 0 failed.
- **schedbench64-test** (1, 2 and 4 CPUs, KVM): passed three times. The second-spawner measurement was laid out differently in each, as Numbers says; the third is the final code. In every run:
  - the rewritten copy ran its new contents;
  - every second spawner was given the file service's image on all its starts, or, told not to ask, read and then kept the file itself;
  - `inherit` held: a child of a program at nice 7 ran at nice 7, through the composed image.
- **imaged64-test:** passed. It starts dynamically linked programs (`dchello`) through imaged, whose image libc now composes again (bug 1), and checks libc.a/libc.so (719 checks).
- **aarch64-test:** passed, 34 boots.
- **boot64-test: failed at its last check, "running programs left processes, threads or channels behind". Not this change's.**
  - smp64-test (its first part) passed, and so did the 111 checks before this one. Among them, every command the shell starts from a file now goes through `image_with`.
  - Evidence: the first `ps` shows 169 channels, the last 172. The handles that differ: packages +1, auditd +1, init +1, keeper -1, shell +1, and the restarted fs 24 to 27.
  - The same 169 to 172, with the same packages, auditd and init differences, is in two boot64-test logs of another tree at the same commit (m5-all-1, 766c72f96) without this change: `boot2.log` and `boot3.log` in the shared scratch directory, 09:50 and 10:10 today. That tree's own changes are to auditd, init, packages, serve.rs and hold.rs, so it is working on that leak.
  - fs's three handles more are the program images its MAP cache now keeps. Those are memory objects, not channels: the check counts channels, and three is the number the other three processes account for.
- **Not run:** `make idl-check` (no IDL or protocol change). The full `make test64` was not run: M5's full test owns the machine.

## Not done

- **No test of a linked program's priority or limit** (bug 1). It would need `inherit`'s check with a dynamically linked child: imaged64-test's programs, started at nice 7.
- **A file over 4 MiB is not shared.** One MAP gives at most MAP_MAX. Several MAPs composed into one image would lift that (MEMORY_COMPOSE takes up to 1024 pieces), but each would be a cache entry of its own in fs. Files of 4-8 MiB are still kept per spawner, and bigger ones read each time, as before.
- **The memory store, ext4, FAT and packages are not shared.** Their services keep no MAP copies (`shares_maps`). A start there pays one refused MAP (a round trip) before it reads, as before. Remembering a refusal per mount would save it.
- **fs's MAP budget is shared by mmap and program starts.** Many long-running distinct programs fill it, and then others get Busy and read the file themselves (images-1's speed). A budget of its own for images, or a bigger one, is fs's owner's call (TheJat-WSL's lane).

## The goals

| Goal | Kept, and how |
|---|---|
| Microkernel | Nothing in the kernel changed: no file, path or page cache there. The image is a sealed object held by a service (the file service, which already kept it); the kernel only composes and shares pages, as before. |
| init decides every start | Unchanged: init gets an image and starts it. |
| The ELF checked | Unchanged: the kernel parses the image at each start. Sealed, it can't change after the check. |
| ASLR | Unchanged: every start places the program anew. |
| A sandboxed program gets no more than it was handed | The image is made by the spawner (compose), so a child gets the spawner's limit and priority, not fs's. The same fix closes imaged's hole (bug 1). Only files the spawner could read are given (the same check as READ_INTO). |
| No global lock on the spawn path | The spawner's cache lock is held only to look; fs serves the MAP in its request loop as it served READ_INTO. |
| Faster than Linux (K212) | A second spawner's first start skips the read (numbers above). |

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `with programs sh -c 'TAAJ_SPAWN_TIMES=1; export TAAJ_SPAWN_TIMES; chello; chello'` (any program file the disk has, in place of `chello`) | the program's output twice, and two `spawn times:` lines whose `read_into` is tens of us: the file service's image, not a read |
| the same line again: a new `sh`, a second spawner | its first `read_into` tens of us too, though this `sh` never started the program |
| the same with `TAAJ_SPAWN_SHARED=0; export TAAJ_SPAWN_SHARED;` added after the first `export` | the first `read_into` hundreds of us (`sh` reads the file itself, as before), the second tens (its own kept image) |

Automated: `make schedbench64-test` (the `images` check: a rewritten program runs its new contents; three second spawners given the file service's image, three reading and keeping it themselves; `inherit`), `make boot64-test`, `make imaged64-test`, `make aarch64-test`.
