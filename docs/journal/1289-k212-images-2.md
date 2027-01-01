# k212-images-2 (K212): room of its own for programs' images, files past one MAP shared, a refused MAP remembered, a linked program's priority tested

*Journal entry · TheJat-WSL, 2026-12-23 (M6). On k251-parts-1 (614f51f94) with MaK-WSL's k212-shared-images-1 (628e48796) merged in, so this branch builds on its code and does not conflict with it; TheKernel the same (k251-parts-1's 4b9b0cf with k212-shared-images-1's 1ee9fba). TheTaaJ: `fileserver/src/lib.rs` (MAP's flags, `MAP_PROGRAM`), `fileserver/src/nodes.rs` (`mapped`, `MapTarget::program`), `fileserver/src/mapcache.rs` (`MAP_BUDGET`, `MAP_HEADROOM` and the new `PROGRAM_BUDGET`, `ceilings`, `pieces`), `user/src/bin/common/serve.rs` (`Maps`), `user/src/files.rs` (`Files::map`'s flags, `maps_refused`), `user/src/images.rs` (`shared_image` in pieces), `libc/programs/dynnice.c`, `Makefile` (LIBC_SO_PROGRAMS), `fuzz/src/bin/fileserver.rs`. TheKernel: `kernel64/scripts/schedbench.c` (`bench_images_big`), `schedbench-test.sh`, `imaged-test.sh`. The four leftovers in k212-shared-images-1's "Not done".*

## Why

k212-shared-images-1 gives every spawner the file service's image of a program (MAP's sealed copy, J79). Its "Not done" names four things, and says the second is the file service owner's call (mine):

1. a file over 4 MiB (MAP_MAX) is not shared;
2. a store that keeps no copies (the memory store, ext4, FAT, packages) costs a refused MAP before every read;
3. fs's MAP budget (32 MiB) is shared by mmaps and starts: long-running distinct programs fill it, and every later start then reads its file itself;
4. no test of a linked program's priority or limit (its bug 1).

## Design

1. **A program's MAP says so: `MAP_PROGRAM`.** MAP's data was the length (u64). It may now be the length and a flags word (16 bytes). `MAP_PROGRAM` (1) is the only flag; any other bit is BadRequest, as is data of any other size. Eight bytes still mean "no flags", so every existing client is unchanged. `Files::map` sends the flags only when there are any.
   - Why a flag and not a guess: the service can't tell an image from a mapped file by the bytes or the name, and the spawner knows.
2. **Programs get room of their own: `PROGRAM_BUDGET`, 32 MiB.**
   - Every MAP still stops at the old ceiling (what fs held at its start, plus MAP_BUDGET). A MAP_PROGRAM may go PROGRAM_BUDGET past that. Both stay under fs's limit less MAP_HEADROOM (`mapcache::ceilings`).
   - **What it doesn't do: protect mmaps from programs.** Programs may still use MAP_BUDGET too, as before. A strict split would need to know how much of fs's count is live program copies. The kernel doesn't tell an object's holders, and a copy is counted against fs for as long as anyone holds it, wherever its handles went. So mmaps are no worse off than before, and starts go on being shared for 32 MiB more.
   - The cost, weighed: a program that holds copies can now make fs hold 64 MiB, not 32 (it marks its MAPs MAP_PROGRAM: nothing checks that they are). That is the bound doubled, not a new hole. The copies are sealed and shared: a spawner refused would read the file into memory of its own, once per spawner. Past the bound, MAP answers Busy as before.
   - The budgets moved from serve.rs into `fileserver::mapcache`, beside the cache, so `ceilings` is tested on the host.
3. **A file past one MAP is asked for in pieces (`mapcache::pieces`, `images::shared_image`).**
   - The whole file and one byte more, in MAPs of at most MAP_MAX each, at multiples of MAP_MAX, composed in order into one image (MEMORY_COMPOSE takes many pieces, frames shared). The one byte more shows a file that grew, as before. When the size is a multiple of MAP_MAX, the last piece is that byte alone: checked to bring no file bytes, then closed, not composed.
   - At most SHARED_PIECES (4) pieces: 16 MiB, as much as fs keeps of copies at once (CACHE_MAX). A bigger file would push out every other copy fs keeps and be read again next time anyway. Files of 16 MiB or more are read as before (images-1 keeps those up to 8 MiB per spawner).
   - **One version, by the change stamp.** MAP_MAX is the most fs reads before it answers anyone else, so the pieces are separate requests, and a write could come between them. Pieces are therefore asked only of a file with a change stamp (TaajFS). After the last one, the file is STATed again: the same kind, size and stamp, or the image is not used and the file is read here instead.
   - That is enough because fs forgets a copy at a change before it answers the next MAP (`forget_changed` first), and keys its copies by stamp. Every piece is of the version whose stamp the first STAT saw, unless the stamp moved.
   - The one-piece case is the same request as before (length size+1), now with MAP_PROGRAM.
4. **A refused MAP is remembered for its channel (`Files::maps_refused`).**
   - Only NotPermitted, which fs sends only when its store keeps no copies (`shares_maps`, checked before anything else). A refusal for a file is something else: a hidden file is NotFound (K108), a big one TooBig, a full budget Busy.
   - The channel's handle is remembered for 10 s (MAPS_REFUSED_FOR), at most 8 at once. Within that, a MAP there is refused in place, with no round trip. Why not for good: /mnt's service may stand for another volume later (mnt.rs's `shares_maps` follows what is mounted), and a closed handle's number may name another channel. A stale memory costs only the read the start would have done anyway.
   - Each `Files` keeps its own (as `windows`).
5. **A test of a linked program's priority and limit (`dynnice`, imaged64-test).** `dynnice` is linked with libc.so, so imaged links it and its image's maker is imaged. At nice 7 and under a 64 MiB limit (setrlimit RLIMIT_AS, which lowers the kernel's), it starts itself again. The child says its nice and limit. The test wants "child at nice 7 under 64 MiB": without k212-shared-images-1's `mine` it would say imaged's.
6. **A test of a program past one MAP (schedbench `images`, schedbench64-test).** A copy of schedbench, padded with zeros to 6 MiB (two pieces), is started twice, rewritten in place at the same size with its marker changed, and started again. Each of the three starts must be given the file service's image, and the last must run the new contents (exit 12, not 11). The test disk grows from 4 to 16 MiB for it.

## Bugs

None found in this branch's code by its tests. Two things found in review are fixed in the design above rather than shipped:

1. **A same-size rewrite between two pieces would have started a program made of two versions** (found by reading, while designing step 3).
   - Evidence: fs serves each MAP as its own request (MAP_MAX is the most it reads before answering anyone else), so a write can land between pieces. A rewrite at the same size passes every per-piece length check.
   - Fix: pieces only with a change stamp, and the stamp compared after the last piece (design 3).
   - Proof: by reading `serve.rs`'s `map` (`forget_changed` before the lookup) and `nodes.rs`'s `mapped` (the stamp in the key). On a boot, schedbench's big check rewrites in place at the same size and must run the new contents.
2. **Remembering every refused MAP would have turned one hidden file into no sharing on its whole mount** (found by reading).
   - Fix: only NotPermitted is remembered, which `map` sends before it looks at any name (design 4).

## Tests

- **fileserver** `cargo test --release`: 246 + 3 passed, 0 failed. New:
  - `nodes`: the 16-byte data with MAP_PROGRAM, with 0, 8 bytes meaning no flags, an unknown bit (alone, and beside MAP_PROGRAM), 12 and 24 bytes refused;
  - `mapcache::a_program_has_room_of_its_own_and_both_stay_under_the_headroom`;
  - `mapcache::a_whole_file_and_one_byte_more_in_pieces`: every byte in exactly one piece, the byte more, the byte alone at a multiple, the most pieces, overflow.
- **Mutations** (by hand, each run against the lib tests): 9 of 10 caught.
  - Caught: no PROGRAM_BUDGET; the program ceiling not cut to the limit; the byte more dropped; `>` to `>=` on the most pieces; `file_bytes` not cut at the end; the zero-`most` guard gone; the unknown-flag check gone; the 16-byte form gone; 8 bytes read as MAP_PROGRAM.
  - Not caught: `program: flags & MAP_PROGRAM != 0` to `flags != 0`. Equivalent: any other bit was refused just before.
- **Fuzz:** the `fileserver` target now also reads each message as a MAP on the root's node (`Nodes::map_target`), asserting what a target may be. `FUZZ_JOBS=1 nice tools/fuzz.sh run 300 fileserver`: 300 s, coverage 4228, corpus 1787, no crashes.
- `user/`: `cargo check --release --bin shell --bin fs --bin init` for x86-64 and `--bin shell --bin fs` for `aarch64-unknown-none`: no warnings. `cargo clippy --release --bin shell --bin fs`: nothing in the changed code. `libc/`: `cargo check --release` for both: no warnings. fileserver clippy: nothing in the changed code.
- `dynnice.c` and `schedbench.c`: `clang -Wall -Wextra -Werror -fsyntax-only` with TheTaaJ's headers for x86-64 and AArch64; schedbench.c also built for Linux with the host's clang (`-D_GNU_SOURCE`, as `tools/schedbench-linux` builds it). `sh -n` of both scripts.
- **Not booted.**

## Not done

- **mmaps have no room programs can't take** (design 2): it needs fs to know which of its copies are still held. A kernel call that says whether an object has holders besides the caller would give it.
- **Files of 16 MiB or more** are read by every spawner, as before.
- **No A/B measured.** Nothing here is claimed faster: the refused-MAP memory saves one round trip per start on the memory store, ext4, FAT and packages, and a 4-16 MiB program's starts after the first skip the read. Both are for MaK-WSL's boots (Testing note).

## The goals

| Goal | Kept, and how |
|---|---|
| Microkernel | Nothing in the kernel changed. The pieces are composed with MEMORY_COMPOSE, as one piece was. |
| A sandboxed program gets no more than it was handed | The image is still the spawner's composition (its priority and limit), now tested for a linked program (`dynnice`). MAP_PROGRAM gives no access, only room in fs's count, bounded as before. |
| The ELF checked, ASLR, init decides | Unchanged: init gets one sealed image and the kernel parses it at each start. |
| A program is one version of its file | One piece: as before. Several: the change stamp the same before and after (design 3). |

## Testing note

**Not booted.** For MaK-WSL:

1. `make imaged64-test` and `make aarch64-imaged-test`: pass, with `== nice ==` showing `dynnice: child at nice 7 under 64 MiB` and `dynnice: started a child at nice 7 under 64 MiB`.
2. `make schedbench64-test`: passes, with `schedbench: images: a program of 6291456 bytes, past one MAP, ran its new contents (the file service's image 3 of 3)` on 1, 2 and 4 CPUs, and k212-shared-images-1's lines as before.
3. `make boot64-test`, `make aarch64-test`: as before (every start from a file goes through `image_with`).
4. **A/B, if wanted:** this branch against k212-shared-images-1, the same steps on each, with P a program file of 8-16 MiB on the disk (a copy of any program padded with zeros, as schedbench's big check makes). In `make run64`: `with programs sh -c 'P'`, then `with programs sh -c 'TAAJ_SPAWN_TIMES=1; export TAAJ_SPAWN_TIMES; P'`: a second spawner's first start. Its `read_into` should be tens of us here, and on the base what reading 8-16 MiB costs (past one MAP and past images-1's 8 MiB, read every time). Files of 4-8 MiB gain only on a second spawner's first start: the base keeps them per spawner.

Start: `make run64`.

| Type | You should see |
|---|---|
| `with programs sh -c dynnice` (on imaged64-test's disk) | `dynnice: child at nice 7 under 64 MiB`, then `dynnice: started a child at nice 7 under 64 MiB` |
| `with programs sh -c 'TAAJ_SPAWN_TIMES=1; export TAAJ_SPAWN_TIMES; chello; chello'` | as in k212-shared-images-1's note: `read_into` tens of us both times |

Automated: `cd fileserver && cargo test --release`; `make imaged64-test`, `make schedbench64-test`.
