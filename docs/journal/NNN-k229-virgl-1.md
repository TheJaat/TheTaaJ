# Programs' own 3D contexts on the host's GPU: virgl in the GPU driver, and Mesa's virgl driver over it (k229-virgl-1, K229's steps 0 and 3, K230's step 7)

*Journal entry #NNN · MaK-WSL/desktop, 2026-12-25. On `mesa-3` (a1b330332) with `main` merged in. K229 (the screen drawn by the GPU) is MaK-WSL's (mail 547). `docs/design/k229-gpu-screen.md` planned step 0 (a host that runs virgl), step 3 (`k229-virgl-1`, the driver's 3D) and, last, step 7 (Mesa's virgl driver for programs). This branch does step 0, the driver's 3D for programs (step 3's driver half and step 6's program protocol), and step 7's first form: OSMesa programs draw on the host's GPU.*

*Searched first (`git log --all` for virgl, VIRGL, SUBMIT_3D, CTX_CREATE, gpu3d, `virtio-gpu-gl`): no 3D code on any branch. k229-1 added the cursor queue, k229-measure-1 and k229-2 the software baseline; entry 405 found "egl: no drm render node available" on this machine then.*

## Why

The design note's plan put the GPU behind the display first (steps 3-5) and programs last (step 6-7). The user's question of 2026-12-25 - "can we use the GPU here?" - and this laptop's NVIDIA card turned it round: the first thing worth proving is that a program's own GL reaches the host's GPU through TheTaaJ's driver at all, safely, with every command it sends checked. Composing the display on the GPU (steps 4-5) uses the same driver code afterwards, as one more client.

## Step 0: the host (MaK-WSL)

Measured with a small EGL program on the host first (a scratch program, not committed: GBM on `/dev/dri/renderD128`, and EGL's surfaceless platform; 200 clears of 1920x1080 and a one-pixel read each):

| Mesa's choice | GL_RENDERER | 200 clears (GBM / surfaceless) |
|---|---|---|
| default | `llvmpipe (LLVM 21.1.8, 256 bits)`, GLES 3.2 | 6.238 / 11.191 ms |
| `GALLIUM_DRIVER=d3d12` | `D3D12 (Intel(R) UHD Graphics)`, GLES 3.0 | 1.547 / 1.762 ms |
| `GALLIUM_DRIVER=d3d12 MESA_D3D12_DEFAULT_ADAPTER_NAME=NVIDIA` | `D3D12 (NVIDIA GeForce RTX 5050 Laptop GPU)`, GLES 3.1 | 2.440 / 1.990 ms |

- The render node is vgem's (loaded on this machine now; entry 405 found none). WSL2 has no DRM driver for the real GPU: Mesa reaches it through `/dev/dxg` and its d3d12 driver. Without `GALLIUM_DRIVER=d3d12`, Mesa takes llvmpipe for a node that belongs to no GPU - the CPU.
- d3d12 takes Windows' first adapter, the Intel UHD; `MESA_D3D12_DEFAULT_ADAPTER_NAME=NVIDIA` picks the RTX 5050. `nvidia-smi` lists it.
- **QEMU's EGL (10.2.1, virglrenderer 1.2.0, Mesa 26.0.8):** started paused with `-device virtio-gpu-gl-pci -display egl-headless,rendernode=/dev/dri/renderD128`, its `/proc/PID/maps` holds only `libgallium` (llvmpipe) and `libvirglrenderer` without the variable; with `GALLIUM_DRIVER=d3d12` it holds `/usr/lib/wsl/lib/libd3d12.so`, `libd3d12core.so`, `libdxcore.so` and the Intel driver's `libigd12umd64.so` (and `libigc.so`); with the adapter variable too, NVIDIA's `libnvwgf2umx.so` from `/usr/lib/wsl/drivers/nvhm.inf_amd64_*`. So **QEMU's GL lands on the Windows GPU, through d3d12** - the Intel one by default, the NVIDIA one when asked.
- `make gpu-host-check` (new, `tools/gpu-host-check.sh`) does that check: QEMU paused with the device, its maps read, d3d12 (and the vendor's driver), a Mesa DRI driver, or llvmpipe said.

### The switch: TAAJ_GPU

`TAAJ_GPU=auto|yes|no` (Makefile, beside `run64`): `auto` runs the GPU boots where a render node can be opened and QEMU has `virtio-gpu-gl-pci`, and skips them elsewhere, saying why; `yes` runs them and fails if the host cannot; `no` never. On WSL2 (`/dev/dxg`) `TAAJ_GPU_DRIVER` is `d3d12` by default; `TAAJ_GPU_ADAPTER=NVIDIA` picks the card. `make run64 TAAJ_GPU=yes` gives the guest the 3D device in a `gtk,gl=on` window (not tried here: this session runs no window). Nothing machine-specific is committed: the choice is made from what the host has.

## What was built

### The driver's 3D (`gpu`, `virtio::virgl`)

- **VIRGL taken when offered** (`virtio/src/gpu.rs`'s `WANTED`): EDID and VIRGL. A device without it (QEMU's `virtio-gpu-pci`, every other boot) is driven exactly as before - the 2D path is untouched, and checked on the 3D device too (the display's flushes, the cursor plane).
- **`virtio/src/virgl.rs`**, host-tested: the 3D control commands' bytes (GET_CAPSET_INFO, GET_CAPSET, CTX_CREATE/DESTROY, CTX_ATTACH/DETACH_RESOURCE, RESOURCE_CREATE_3D, TRANSFER_TO/FROM_HOST_3D, SUBMIT_3D), each laid out as `virtio_gpu.h` has it and the context number in the header's `ctx_id`; `check`, the command-stream checker (below); `Pieces`, the arena's first-fit allocator with the driver's resource numbers; `runs_of`, a piece's physical runs for ATTACH_BACKING.
- **`user/src/bin/gpu/three.rs`**: the `gpu3d` service, served in the driver's flush loop beside the display's channel (one wait on the display's flushes, the service's channel and every connection). On Open: the capability set fetched once (VIRGL2 preferred), the arena (`DMA_PIECES`, the device's 32 MiB budget the screens draw from too) mapped and handed to the program READ|WRITE|TRANSFER, a context made (`CTX_CREATE`, "gpu3d context N"). Create, Destroy, Submit and Transfer as `idl/gpu3d.idl` says; at most 8 programs, 1024 resources each, arenas of 8 MiB by default and 16 MiB at most.
- **init** gives the driver "gpu3d"'s receiving end as its startup handle 5, kept by the keeper so a restarted driver serves the same channel (a program's connection ends with the old driver; its next Open reaches the new one). Where no virtio GPU drives the screen, the name's end is closed: an Open finds no one, and the program draws on the CPU. `init.conf` serves it (`serves gpu3d gpu3d.out send`); `shell.service` uses it, to give it on to a program whose manifest asks.
- **`idl/gpu3d.idl`** (protocol 1), with its generated Rust, C header and page (`docs/protocols/gpu3d.md`), and `idl/abi.lock`.
- **`taaj::gpu3d`** (`user/src/gpu3d.rs`): the client - `Gpu3d::open(pages)`, its arena, caps, create, destroy, submit, transfer; dropped, its connection closes. **`taaj/gpu3d.h`** (`libc/src/gpu3d.rs`): the same for C, errno set as the header says (ENODEV no 3D, EPERM refused, ENOSPC no room, EIO the device, EINVAL a bad request, EPIPE the driver gone).
- **`virglcheck`** (`user/src/bin/virglcheck.rs`, manifest `uses gpu3d`): the boot test's program, below.

### Mesa's virgl driver on TheTaaJ (`ports/mesa/patches/05-virgl-taaj.patch`)

- **A winsys of TheTaaJ's own**, `src/gallium/winsys/virgl/taaj/virgl_taaj_winsys.c`, over `taaj/gpu3d.h` - in place of Linux's (DRM ioctls) and vtest's (a socket to a renderer on the same machine). A resource's memory is a piece of the arena, so `resource_map` is a pointer; every request is answered after the host has done it, so nothing is ever busy and a fence is signalled when made (overlapping the guest and the host is a later step: fences from the host). Streams are copied into a piece kept for them - a buffer resource made first and never named in a command - and submitted from there. No import or export (dma-bufs, blobs): an OSMesa program draws in its own resources. The arena asked for is 16 MiB, then 8, then 4 when the driver has not that much DMA memory left.
- **OSMesa chooses**: `osmesa_create_screen` tries virgl first on TheTaaJ, unless `GALLIUM_DRIVER` names another driver; with no "gpu3d" for the program, no GPU driver, or a device without VIRGL, it is softpipe, as before. The program's code does not change.
- Built only for TheTaaJ (`tools/build-mesa.sh`: `-Dgallium-drivers=softpipe,virgl`); `make mesa-host` stays softpipe alone, the reference picture's build. Smaller changes in the patch: virgl's `libsync.h` include left out on TheTaaJ (libdrm's, and nothing in the driver calls it), vtest's `virpipe` left out of the software helper, and Mesa's video stubs linked (virgl's video calls answer "none").
- **glspin** says which renderer drew its headless frame, and `--compare REF.ppm` counts the pixels of its first frame that differ from a picture written before - the GPU's frame against softpipe's. Its manifest adds `gpu3d` and `tmp` (the two pictures).
- `osmesa-test` has no manifest, so no "gpu3d": it stays softpipe everywhere, and `mesa64-test`'s hash of it is unchanged.

## Security

What keeps one program's GPU work from another's, and from the driver (also at the top of `three.rs`):

- **Who may ask at all** is a name: only a program whose manifest says `uses gpu3d` (and is signed, as every program given names is) gets a channel to the driver. A program without it cannot reach the GPU.
- **Numbers are the driver's.** A program never chooses a resource or context number; the driver hands them out and keeps which are whose. A Destroy or Transfer of a number that is not the program's is refused (status 1), and the driver's log says so.
- **Memory is the driver's to give.** A resource's backing is a piece of the program's own arena, cut by the driver; the program never names a physical address. The device therefore reads and writes, for a program's resources, only memory that program already maps.
- **Contexts confine streams on the host.** Each resource is attached (`CTX_ATTACH_RESOURCE`) to its program's context only; virglrenderer looks a stream's resources up in the context's own table.
- **And the driver checks every stream itself**, on its own copy: copied out of the arena into the driver's DMA memory first, so the program cannot change a word between the check and the host's read. A stream must be a multiple of 4 bytes, at most 266,240 (Mesa's `VIRGL_MAX_CMDBUF_DWORDS`), each command whole; every command must be one the checker knows (Mesa 25.0.7's `virgl_protocol.h`); every word that names a resource (26 places, from SET_VERTEX_BUFFERS' every third word to COPY_TRANSFER3D's two) must name one of the program's own or 0. Refused outright: SET_DEBUG_FLAGS, PIPE_RESOURCE_CREATE and PIPE_RESOURCE_SET_TYPE (resources made inside a stream, outside the driver's accounting), the video commands, and any number past the last known one.
- **Transfers stay control commands, made by the driver.** QEMU looks up a TRANSFER_*_3D's resource globally, not in the context, so a program never sends one itself: it asks (Transfer), and the driver checks that the resource is the program's and the box's first byte lies inside its piece; the host checks the end against the same piece, its backing.
- **Closing ends it.** A connection that closes, however the program ended, has its resources detached and unreferenced and its context destroyed before its arena is let go.
- **Not done:** limiting how much GPU time or host memory a program's commands take, and checking what the commands mean (shaders are TGSI text the host compiles). That is the host's surface, as for any guest of QEMU; a hostile guest program can at worst do what a hostile guest kernel could.

A deviation from the design note: it said the program protocol would be "handed out by the display or init, never looked up by any program". It is a registry name here, but a name only a manifest can grant - the same capability rule every other service of TheTaaJ's follows - and the driver tells programs apart by their connections, as `per-client-channels.md` has it.

## Bugs

1. **The shell could not give virglcheck its name.** Evidence: the first `virgl64-test` boot said `[registry] shell could not give virglcheck: gpu3d` and `run: virglcheck: it cannot be given its services: no such service`, while the driver had said `programs' contexts served on gpu3d`. Cause: the registry gives a program only names its parent may ask for, and `shell.service` did not list "gpu3d" - serving a name in `init.conf` is not enough. Fix: `uses gpu3d` in `shell.service`, with why. Proof: the next boot's `[registry] shell gave virglcheck: gpu3d swap` and the 32 checks passed.
2. **Mesa's virgl did not compile on TheTaaJ: `'libsync.h' file not found`.** Cause: `virgl_context.c` includes `<libsync.h>`, which Linux's build finds in libdrm's headers; TheTaaJ has no libdrm, and Mesa's own copy in `src/util` uses Linux's `_IOWR` ioctl macros, which TheTaaJ's `sys/ioctl.h` has not. Nothing in the driver calls it (fences as file descriptors are the winsys', and TheTaaJ's gives none). Fix: the include left out on TheTaaJ (`#ifndef __TAAJ__`, in the patch). Proof: the driver compiles; no undefined `sync_*` at the link.
3. **`osmesa_target.c` could not find `virtio-gpu/virgl_hw.h`.** Cause: it included `virgl_winsys.h` to destroy a winsys whose screen failed, and the OSMesa target has no `src/virtio` on its include path. Fix: the winsys gives one call, `virgl_taaj_screen_create()`, which makes the winsys and the screen and cleans up itself; `osmesa_target.c` includes only its public header. Proof: it compiles.
4. **The link failed: `virgl_vtest_winsys_wrap` and five `vl_video_buffer_*` undefined.** Cause: Gallium's software helper offers `virpipe` (virgl over vtest's socket) whenever virgl is built, and virgl's video code calls Gallium's video buffers, which TheTaaJ's build leaves out. Fix: `virpipe` left out on TheTaaJ, and Mesa's video stubs (`libgalliumvl_stub`, as its other targets without video link) linked into OSMesa when virgl is built. Proof: `libOSMesa.a`, `osmesa-test` and `glspin` link.
5. **glspin, drawing with virgl, was killed: a page fault reading address 4.** Evidence: `[process] 82 "glspin" killed: page fault` and its crash report (`page fault at 0xa0c304, reading 0x4`); glspin relinked without `-s` (otherwise byte for byte the same code) put 0xa0c304 in `build_id_length`, called from `virgl_disk_cache_create` in `virgl_create_screen`. Cause: virgl keys its shader cache with the program's build id, found through `dl_iterate_phdr`. TheTaaJ's libc has that call, so `HAVE_DL_ITERATE_PHDR` is set, but its programs are linked without a build id: the note is NULL (Mesa only asserts it, and asserts are off). Fix: that part left out on TheTaaJ, whose Mesa has no shader cache (`-Dshader-cache=disabled`), so the key needs no build id. Proof: the next boot's glspin drew with virgl and exited 0.
6. **glspin could not write its picture to /tmp.** Evidence: `[registry] glspin asked for "files": it is not in its namespace` then `FAIL: cannot write the picture's file`. Cause: /tmp is mounted inside a program's file service, so `fopen("/tmp/...")` needs "files" as well as "tmp". Fix: `uses files from files.look` (the disk read-only) and `uses tmp` in glspin's manifest - not all of "files". Proof: softpipe's picture written and read back by `--compare`.
7. **The picture check of virgl64-test was wrong, not the picture.** Evidence: `269 of 307200 pixels differ, by at most 150`, failing the first rule (no pixel off by more than 64). Cause: a pixel on an edge of the cube may be inside for the GPU and outside for softpipe (OpenGL leaves the rasterisation rules there to the implementation), so it differs by the whole step from cube to background. Fix: `--compare` also counts how many differing pixels lie on an edge of softpipe's picture (a 4-neighbour more than 32 away) and the most any other pixel differs by; the test first asked at most 1% of the pixels differ and off the edges by at most 8 (rounding). The next boot on Intel: `269 of 307200 pixels differ, by at most 150; 8 of them on an edge, the rest by at most 1` - eight edge pixels, and 261 lit pixels one step apart (the host's GPU rounds the lighting differently). **And that count was wrong too:** on the NVIDIA card the same frame gave `4329 of 307200 pixels differ, by at most 150; 155 of them on an edge, the rest by at most 1`, over 1% - nearly all of it one step of rounding, which a raw count cannot tell from a broken picture. Fix: the test now asks that pixels off the edges differ by at most 8 and that at most 1% (3,072) differ on edges; the raw count is said, not judged. Proof: both cards pass it (Tests).
8. **`make -j4 user64 iso64 cxx64` failed on a fresh tree** (this tree's `build/` had been deleted): `cannot create build/user-files-check.log: Directory nonexistent`. Cause: `user-files-check` writes its log into `build/` before anything else in a parallel build has made it. Fix: it makes `build/` first. Proof: the rerun after `mkdir -p build` built; the fix itself is one `mkdir -p`.
9. **Two of my own host tests were wrong at first, and one mutation slipped through** (`virtio/src/virgl.rs`): an INLINE_WRITE test command one word short of its length, a vertex-buffer list whose second resource was 0 (allowed, so its mutation was not refused), and a resource-word count of 33 where the frame has 26. Then, of 16 hand mutations of the checker and the allocator (each tried on a copy, the tests run, the copy put back), the one that dropped `Pieces::take`'s duplicate-number check was not caught: the test filled the table and hit "full" first. Fixed by freeing one entry before trying the duplicate. All 16 then caught; 82 tests pass.

## Tests (only what was run)

- **Host:** `cd virtio && cargo test --release`: 82 pass, among them the virgl ones - every 3D command's bytes, the capset answer, a frame of 26 resource words each changed in turn to another's resource and refused at the right word (and the other words not), every refused command and object, sizes and cut-short commands, the arena's pieces, `runs_of`, `transfer_end`. 16 hand mutations of `check`, `Pieces` and `runs_of` (each on a copy, the tests run, the file put back): all caught (Bugs, 9). `make idl-check` passes.
- **Builds:** `make user64` and `make user-aarch64`, no warnings. `make mesa64` with the patch (Mesa's own warnings only, none in TheTaaJ's files; virgl's `virgl_encode.c` has two upstream `-Wsometimes-uninitialized`). The five patches checked to apply to the release's files, the result the same as the tree built. `make gpu-host-check` three times: d3d12 on Intel, d3d12 on NVIDIA, llvmpipe (Step 0).
- **`make virgl64-test`** (one boot, KVM, 2 CPUs, `-vga none -device virtio-gpu-gl-pci -display egl-headless`): the driver takes VIRGL and capset 2 (VIRGL2, version 2, 1408 bytes); `virglcheck`'s 32 checks - the clear read back exact (0 of 4096 pixels off), the copy exact, all 13 refusals (the screen's resource 1 in a copy, a surface, a transfer and a destroy; a number never made; a second context using the first's texture in two streams, a transfer and a destroy; the sizes; SET_DEBUG_FLAGS and PIPE_RESOURCE_CREATE) and working on after them; both contexts closed and freed when it ended. Then glspin twice, softpipe and virgl. The display's screen shown on the same device and no service stopped answering. Run on each of the host's three GLs (`make virgl64-test`, `TAAJ_GPU_ADAPTER=NVIDIA`, `TAAJ_GPU_DRIVER=` for llvmpipe): passed on Intel and llvmpipe; on NVIDIA the first run failed the picture rule, which was wrong (Bugs, 7); its rerun with the fixed rule passed - the same frame to the pixel (hash 6ef80298b9332dac both times, 4,329 apart, 155 on edges, the rest by 1).
- **`make mesa64-test`** (no 3D device): passed - osmesa-test's hash a8574d7c2aa91e15 and glspin's window to the pixel (13dcec1ab5bdce42) as before: glspin, now given "gpu3d", finds no 3D and draws with softpipe.
- **`make gui64-test`** (no 3D device): passed.

## The numbers

KVM, 2 CPUs, one boot each; the host was running other sessions' builds and boots all along (load average 20-26), so these are rough: the Intel row's frames went from 2,977 to 4,328 µs between two boots of the same build.

| The host's GL | virglcheck: 1024x768 clear + read back, median (least; the submit alone) | glspin 640x480, a frame: softpipe in the guest / virgl | virgl's first frame (host shader compile) | glspin's frame against softpipe's |
|---|---|---|---|---|
| d3d12, Intel UHD (default) | 6,880 µs (5,397; 672) - an earlier boot 4,269 (3,803; 354) | 3,692 / 4,328 µs - earlier 2,627 / 2,977 | 121 ms (earlier 53) | 269 pixels, 8 on edges, the rest by 1 |
| d3d12, NVIDIA RTX 5050 | 6,269 µs (4,744; 1,000) - the rerun 4,743 (3,514; 703) | 5,474 / 11,240 µs - the rerun 6,903 / 9,097 | 304 ms (rerun 132) | 4,329 pixels, 155 on edges, the rest by 1 |
| llvmpipe (the host's CPU) | 2,616 µs (1,788; 418) | 3,490 / 2,828 µs | 92 ms | 2 pixels, 1 on an edge, the rest by 1 |

What they say:

- **The path works and is exact where it must be:** a clear and a copy on every GL come back to the bit; the GL picture is softpipe's but for rounding and edges.
- **For glspin the GPU is not faster yet, and that is the read back, not the drawing.** OSMesa gives the program its frame in its own memory, so every virgl frame is: the stream submitted, then the whole 640x480 picture (1.2 MB) copied back from the host's GL into the guest. The cube itself is a few hundred triangles. On WSL2 the copy back crosses from the Windows GPU to the CPU through d3d12 - dearest on the NVIDIA card, a discrete GPU behind the Intel one (the laptop's Optimus) - while llvmpipe's picture is already in the host's memory, which is why the CPU on the host beats both GPUs here. Softpipe in the guest draws this small cube in 3-5 ms.
- So the GPU pays where drawing costs more than reading back: big windows, many triangles, heavy shaders (softpipe interprets them) - and above all when the picture never comes back: the display composing on the GPU and the host showing the result (K229's steps 4-5), and a window whose pixels are a GPU resource (step 6). Those are the next steps, and these numbers are their baseline.
- One submit is 0.35-1 ms: a SUBMIT_3D round trip through QEMU (a VM exit, virglrenderer decoding, the host's GL taking the calls), and on top the copy into the driver's own memory and the check (266 KiB at most).

## What is still missing

- **The display on the GPU** (design note steps 4-5): windows as 3D resources composed by the host, the screen never read back. The driver half is here (contexts, resources, checked streams); the display would be one more client, with a private channel for windows' memory.
- **Fences from the host**: SUBMIT_3D and transfers are unfenced and answered at once by QEMU, which runs them before answering; a program waits for each. Fenced submits would let the guest prepare the next frame while the host draws.
- **A window whose pixels are a GPU resource** (step 6), so glspin's frames reach the screen without coming back to the guest.
- **"gpu3d" in users' sessions** (`login.rs`'s USER_NAMES, logind's REMOTE_NAMES): only init's shell gives it now. The user's decision: every program a user runs with the name may use the host's GPU through its own context.
- **Limits per program** on GPU time and host memory: none, as for any guest; the 8 programs and 1,024 resources each are the driver's own bounds.
- **`make run64 TAAJ_GPU=yes`** (a `gtk,gl=on` window) was not tried in this session, which runs no window; nor glspin in a window drawing with virgl (mesa64-test's window runs without a 3D device: softpipe).
- **AArch64:** the driver and Mesa build for it (`make user-aarch64` passes), but no AArch64 boot with `virtio-gpu-gl-device` was run.
- **The Mesa tree was finished in place:** after the first full build with the patch, its later changes were made in `build/mesa/x86_64`'s copy and built with ninja, and the stamp set to the final patch's; the five patches were checked to apply to the release's files and give the same files. A from-scratch `make mesa64` with the final patch was not run.

## Testing note

Needs a host that runs QEMU's `virtio-gpu-gl-pci` (a render node, `make gpu-host-check` says what GL QEMU gets), and Mesa built once (`make mesa64`) for glspin's part.

```
make gpu-host-check
make virgl64-test
make virgl64-test TAAJ_GPU_ADAPTER=NVIDIA
```

**In the output**

| Look for | You should see |
|---|---|
| `gpu-host-check: its GL is` | `d3d12, on the Windows GPU` on WSL2 (Intel's or NVIDIA's driver named); llvmpipe elsewhere without a GPU driver |
| `[virglcheck] N checks passed` | 32, the clear and the copy each `0 of 4096 pixels` off |
| `[glspin] headless renderer:` | `softpipe`, then `virgl (D3D12 (...))` |
| `[glspin] compared with /tmp/soft.ppm:` | a few hundred to a few thousand pixels, nearly all `the rest by at most 1`, edges a few hundred at most |
| the driver's refusals | 9 `refused: Resource` lines and 3 `refused: Size` - each a check virglcheck made (a context's first 8 refusals are said, the rest only refused) |
| `virgl64-test passed` | at the end; on a host without the device, `virgl64-test skipped: ...` instead |

`make run64 TAAJ_GPU=yes` starts the machine with the 3D device in a GL window; in its terminal, `virglcheck` and `glspin` (which then draws with virgl) - not tried yet.
