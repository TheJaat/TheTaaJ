# shlib-13 (K216 step 7): imaged restarted, libraries upgraded, images let go when memory runs low

*Journal entry #NNN · MaK-WSL, 2026-12-22. On `libc-dev-1` (TheTaaJ 18dd9781b; TheKernel faea3d5), unmerged. K216 step 7 (`docs/shared-libraries.md` §7). Built on a development-only day: host checks and builds only; the boot test is prepared for the next test night. Files: `user/src/bin/imaged.rs`, `user/src/bin/imaged/cache.rs`, `libc/src/imaged.rs`, `libc/src/spawn.rs`, `libc/programs/dynwait.c`, `Makefile`; TheKernel's `kernel64/scripts/imaged-restart-test.sh`.*

## Why

M4 asks that a developer work on TheTaaJ with dynamic programs as on any system. Section 7 of the design says what must hold when imaged or the libraries change under the programs: imaged may fail and come back, a library may be upgraded while programs use it, and the images imaged keeps are a cache that must give memory back. None of it had been checked as a whole, and two parts were missing.

## What already existed (searched first)

`git log --all -S/--grep` for imaged, fallback, restart, upgrade, cache; imaged's source; `imaged.service`; init's `imaged.in` pair; the shlib-2 to shlib-12 journals.

- **init restarts imaged.** `imaged.service` has the default policy (`restart 5 in 30`, servicefile). The request channel is init's (`keeper.pair("imaged.in")`), and the registry's name "imaged" is init's end of it, so requests sent while imaged is down wait in its queue for the next imaged.
- **A static program never asks imaged** (night-b18: only a program that names an interpreter or a library does), so static starts never depend on it.
- **No imaged or no answer:** libc waits at most 10 s (`PATIENCE_TICKS`), then hands init the file; the kernel refuses a dynamic one (`ENOEXEC`). Nothing hangs.
- **Upgrade, for new starts:** since shlib-2 an image is kept under the SHA-256 of each library as its package was signed (`taaj:sha256`), and taken only while every library still has that hash: an upgraded libc.so is never in a start after the upgrade (`cache.rs`).
- **Upgrade, for running programs:** since spawn-5 an image is composed (`MEMORY_COMPOSE`) of the library's sealed pages; the kernel holds them for every process mapped from it, whatever imaged then closes.
- **Bounded cache:** 32 images and 32 MiB, least recently used out first; nothing for memory pressure.

## What changed

- **imaged lets its cache go when memory runs low** (`imaged.rs`). It takes the kernel's pressure handle (K86, `MEMORY_PRESSURE`: any program may) and, while it keeps anything, waits on it beside its requests. When it is ready - or found ready when a request wakes it, so a stream of requests cannot starve it - every kept image (`Cache::clear`), every kept library (`System::checked`) and the zero pages are let go, and it says so: `[imaged] memory runs low: N kept images (K KiB) and M libraries (L KiB) let go, made again when next asked for`. While memory stays low nothing new is kept: an image is still made and still composed of the library's pages (the library read is sealed for the request, not kept), but is the asker's alone (`, kept` is replaced by `(not kept: memory runs low)`). With nothing kept, imaged waits for requests alone: the signal stays ready while memory is low, and waiting on it then would wake it again and again with nothing to give.
- **imaged puts out the images of an upgraded library** (`Cache::stale`). When a program's start finds no kept image, its images kept with a library whose signed hash is no longer the one in `/system/lib` are put out at once (`[imaged] /PATH: N kept image(s) of it put out - a library in it was upgraded or removed`). Before, they stayed until the least recently used went: up to the whole 32 MiB held by images nobody could take. Only the starting program's images are looked at - one attribute read per library, as `find` already does.
- **libc asks once more when imaged went down with its request** (`libc/src/imaged.rs`, `spawn.rs`). A receive that finds the answer channel closed with nothing on it is `Answer::Gone`: imaged ended holding the request (killed, restarted, out of memory). `decide` then sends the same request once more - init's restarted imaged gets it on the same channel. Only once: a request that itself ends imaged would end the next one too, and its restarts would be spent. A timeout (`Answer::None`) is not asked again: that would double the 10 s wait.
- **`dynwait`** (`libc/programs/dynwait.c`, in `LIBC_SO_PROGRAMS`): a program linked with libc.so that waits for a file, then uses parts of libc it had not touched (qsort, malloc, snprintf) - on the old libc.so's pages, after an upgrade.
- **`imaged-restart-test`** (`make imaged-restart64-test`, `make aarch64-imaged-restart-test`; `kernel64/scripts/imaged-restart-test.sh`): a test disk with the base libc package and `pkg`, 256 MiB, and six parts: dchello linked, kept and taken; `service restart imaged` then dchello linked again; `service stop imaged` - chello (static) runs, dchello fails and nothing hangs - and `service start imaged`; `dynwait` in the background, `pkg add` of libc's package one major version up (the same libc.so with 16 bytes after its end, so a new signed hash), dchello's old image put out and linked with the new libc.so, and `dynwait` finishing right on the old pages; `memuser hold &` running memory low, imaged letting go, and dchello linked again after. Not in `test64` until it has passed a night on both CPUs.

## Bugs

None found in a test: no boot was run today. Found while writing, each fixed before the commit:

1. **The zero pages would have woken imaged at once, again and again.** Under pressure, the first image needing zeroes made and kept the 64 KiB zero object; `keeps()` was then true, the signal was ready, and imaged would give it back and log a line after every such request. Fixed: while memory runs low, the zero object is closed after the image is composed.
2. **A borrow the compiler would refuse.** `decide`'s second ask needs `reason` while the first answer, tied to the same lifetime, still exists. The first ask now writes into a buffer of its own, copied into `reason` when it is the answer.

## Tests

- `rustc --test user/src/bin/imaged/cache.rs`: 8 passed (3 new: an upgraded library's images put out, only those of the program asked; what is current is not stale; `clear` hands everything back and the cache works after).
- `rustc --test libc/src/imaged.rs`: 17 passed (6 new: gone then answered; a refusal after the second ask keeps its reason; a first answer is not asked again and a stray image is closed; gone twice starts the file; no answer is not asked again; a static program never asks).
- `make user64 user-aarch64 libc64 libc-shared64 libc-package64 cprogs64`: built, no warnings.
- `imaged-link-test link_these` (the host, 21 links each): dchello with libc.so 0.85-0.95 ms median, dynwait 0.63-0.68 ms; both link the same with the upgraded libc.so (16 bytes after its end) - the cost of an image made again on demand.
- The test's disk on the host: `make-test-disk` with `pkg` and `TEST_LIBC_PACKAGE=yes` at 8192 blocks passes `disk-room.sh`; the script's steps before the boot (the upgrade package packed and shown by `pkgtool show --trust build/signing.pub`: hybrid signature, the three files; `dchello`, `dynwait`, `libc-next.pkg` put; every line's keys found); `sh -n`.

## Not done

- **A request that crashes imaged** is sent twice (the retry) and counts two of imaged's five restarts in 30 s. K148's poisoned requests (a request's hash kept across restarts, refused after the second crash) are not given to imaged; it would need `grant crashes` and the hash of the program's file.
- **imaged given up on** (its restarts spent): its channel stays, and every dynamic start waits its 10 s before `ENOEXEC`. Telling libc at once would need the registry to drop the name when init gives up.
- **The page cache's pages of `/system/lib`** are packagefs's; how many of an upgraded package's old pages stay while programs hold them is not measured (only a boot can).

## The goals

Reliable: imaged's failure costs a dynamic start at most a retry, never a static one anything; a library upgraded never reaches an image made before it, and never takes a running program's pages away. Efficient: the cache gives its memory back when the machine needs it and holds no image that can never be taken again. Microkernel: nothing in the kernel changed - imaged uses the pressure signal every program may wait on.

## Testing note

host checks and builds only (a development-only day):

- `rustc --test user/src/bin/imaged/cache.rs` - 8 passed.
- `rustc --test libc/src/imaged.rs` - 17 passed.
- `make user64 user-aarch64 libc64 libc-shared64 libc-package64 cprogs64` - built, no warnings.
- `imaged-link-test link_these` with `build/c/dynamic/chello` and `dynwait`, against libc.so and the upgraded copy - both link; 0.6-0.9 ms median.
- The test disk and the script's steps before the boot, on the host - built, room enough, keys found.
- **For the next test night:** `make imaged-restart64-test aarch64-imaged-restart-test`, and `imaged64-test`, `aarch64-imaged-test` (imaged and libc's spawn changed).
