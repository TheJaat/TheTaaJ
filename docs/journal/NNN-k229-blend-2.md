# Windows' memory as the GPU's textures, and translucent windows blended on the GPU (k229-blend-2, K229 parts 4-5)

*Journal entry #NNN · TheJat-WSL/desktop, 2026-12-26. On `stack-night-1` (6bc4ac3fe, which holds MaK-WSL's `k229-virgl-1`, `k229-compose-1` and `k229-blend-1`). K229, virgl and the gpu driver's 3D path became TheJat-WSL's on 2026-12-26 (MaK-WSL only tests); this is the "Not built" of `NNN-k229-blend-1.md`.*

*Step 0, read first: K229's row (docs/items/era-19.md), the design note's steps 4-5, and every k229 journal - `NNN-k229-virgl-1`, `NNN-k229-compose-1`, `NNN-k229-blend-1` (its "Not built": shared-memory windows as textures, translucency, fenced submits). Searched (`git log --remotes=origin -S` for TRANSFER_TO_HOST_3D in the driver's compositor, "Adopt", SAMPLER_VIEW in `virtio/`): no branch had begun either. MaK's stack note: the eager `then_some` in `virtio/src/blend.rs`'s `cut` (an underflow for a shade wholly off the screen) was MaK's to fix (mail 617). It was not on 6bc4ac3fe when this began and is not redone here; it is on `stack-night-1` since 058fbf0a7, merged in at the end.*

## Why

compose-1 and blend-1 put on the GPU only windows whose programs draw with the GL (a share). Every other window - the terminal, every toolkit program, softpipe's glspin, a translucent search window - was still composed on the CPU and copied up whole with TRANSFER_TO_HOST_2D, and a translucent window was mixed pixel by pixel on the CPU (desktop-17's `blend`: 2 to 5 ms a frame at 1920x1080, k229-measure-1). Part 4 asks for those windows' memory as the GPU's textures, part 5 for translucency on the GPU. No virgl - the CPU path stays, unchanged.

## What was built

### Part 4: a window's memory kept as a texture

- **gpu.idl's Adopt** (mark 0xFFFFFFF4): the display sends the window's size and stride with a READ|TRANSFER duplicate of the window's memory handle. The driver checks the size fits the memory (`virtio::texture::Adopt::fits`: sides 1 to 8192, the stride a multiple of 4 and at least the width's, the last row inside), makes a 2D texture of the screen's format (B8G8R8X8, not Y_0_TOP - Bugs 1), and backs it:
  - **with an IOMMU**: `dma_map_for` the window's memory itself, read-only - the device reads the program's pixels, nothing is copied;
  - **without one** (QEMU's virtio-gpu here): a copy in the driver's DMA memory, from the same 32 MiB budget as screens and the gpu3d arenas; the rows each Upload names are copied (`texture::copy_rows`, bounds checked) before the transfer.
  It answers Bound on the Hello channel: 0, or 4 (no compositor's context, no vertex buffer), 5 (no 3D), 6 (the memory too small), 7 (no room: 16 textures at most).
- **gpu.idl's Upload** (0xFFFFFFF3): a window's program drew this rectangle - the display sends the union of each window's Damage since the last batch (`Client::upload`), the driver joins one rectangle a window a batch (`texture::Uploads`, 32 windows) and sends each with TRANSFER_TO_HOST_3D before the batch's draws.
- **The display** adopts each translucent window shown from its memory at scale 1 (`adopt_windows`; not a shrunk or scaled one, not one refused before) - every such window with `display bench textures on` (`textures_all`; see "The numbers" for why not by default) and draws its pieces through the plan below. A resize lets the texture go (Unbind) and adopts again; the program's share bound later (Buffer) takes the window from its memory texture; the driver ending clears everything and the CPU composes all again. `display bench textures off|on` (abi `BENCH_TEXTURES_OFF`/`_ON`, 2 and 3) lets every texture go or asks again - for the test's two pictures, and by hand.

### What the CPU leaves out: the plan

The point of part 4 is that the CPU does not compose what the GPU draws. For each damaged rectangle `gpu_plan` works out, bottom to top, the pieces of each GPU window (as before) and makes them **holes**: the CPU composes the rectangle leaving out each GPU window's content and grip in its own pieces, and each window's shadow where it falls on a GPU window below (that shadow is drawn by the GPU, blend-1's shades). Holes are only made with a cursor plane (the arrow never drawn into the screen) and when `gui::compose::visible` cuts the area into at most 16 pieces; otherwise the CPU composes everything as before and the translucent windows are left off the GPU's list (they are then mixed on the CPU, exactly as without virgl). A rectangle that is wholly one opaque GPU piece is not composed at all: only Show (RESOURCE_FLUSH, no transfer). Pieces of different windows never overlap (each is cut by the frames above it), so the draws need no order among themselves; shades go after.

### Part 5: translucency on the GPU

- **Blit's last word** is now `scale | clear << 8` (clear = 255 less the window's opacity; 0 opaque - every old record means what it meant; bits from 16 refused).
- **The driver draws a textured quad** for a translucent piece, and (Bugs 1) for every piece of a memory texture: six vertices with their texels, `TEX * opacity` premultiplied in a TGSI fragment shader (one for 2D textures, one for RECT ones - a program's share may be either), blend ONE / INV_SRC_ALPHA, sampler CLAMP_TO_EDGE / NEAREST, the sampler view swizzled RGB1 (the window's top byte is not alpha). The vertices go into the same vertex buffer as blend-1's shades, after them (`blend::VERTICES_SIZE`). At 255 the quad is an exact copy.
- **The CPU's rounding is kept**: `Format::mix` is `(under * (255 - a) + over * a + 127) / 255`; the GL's `over*a/255 + under*(1-a/255)` rounds once, so the two are at most 1 apart (host-tested for every value; the boot found 1 at most).

## Security

- The driver reads a window's memory only through the READ duplicate the display sends; the IOMMU mapping is read-only (`dma_map_for` with writable false - a writable answer is refused and the copy path used). The copy path copies only rows inside the memory (`copy_rows` returns false past its end; the record is then dropped).
- A texture is the display's alone: attached to the compositor's context, never to a program's. The display adopts only windows it composes from their memory; a window's texture goes with its window (Unbind, the window's close, the driver's restart).
- The lock's screen: the plan only makes holes where GPU windows show; the system's screens are not windows, and the order fix of blend-1 (`Extra::joins`) holds for uploads too (an Upload joins any batch, before its draws).

## Bugs

1. **A window's memory texture landed upside down, its place counted from the screen's top.** The first boot showed softpipe's glspin window 26 rows too high over its own title bar, the terminal's text upside down, and a band of a window's memory above a GPU window. A BLIT from a texture of the screen's own format is done by the host as a straight copy (no turn to the GL's rows), unlike a share's BLIT (another format). Making the texture Y_0_TOP turned the rows but moved the boxes too. Fixed: a memory texture is never blitted - every piece of it is drawn as a quad (exact at 255), whose rows `quad_vertices` sets itself; an Adopt is refused if the vertex buffer cannot be made. The test now compares the GPU's picture with the CPU's pixel by pixel.
2. **The virgl test's context check** took virglcheck's context as the first "context N made" line; the compositor's context is now made at boot (the terminal adopted), so it is the second. Fixed in `tools/virgl-test.sh`.
3. **The softpipe picture was taken on the wrong window**: the new script's glspin prints the same "still" line first. `grab` takes a count; the softpipe picture waits for the second (and a missing log no longer ends its wait at once: the first try took a 640x480 picture of the boot).
5. **Found by an independent review of the commit** (after it, before the push), each a way for the CPU's holes to stay unfilled or a texture to stay stale - fixed in the second commit:
   - a message the driver refused (full, or too long) took its blits with it while the CPU's holes stayed: their places are now composed again next frame (`Screen::redo`);
   - a frame with more pieces than the driver's batch (32 blits) had the rest dropped by the driver: the display now counts the frame's blits (`Server::planned`) and past 32 makes no holes and leaves no area to a blit alone;
   - a monitor layout change made the driver drop the waiting uploads: every memory texture is uploaded whole again;
   - Bound named only the window, so an answer to an older Adopt (a window resized while asked) or to a Bind was taken as the newest Adopt's: an Adopt's answer now has bit 8 and the size asked, and only the newest one's counts; a failed first upload is refused (4) instead of answered 0;
   - a message with blits joined a batch that already had blits: the driver draws quads after every BLIT, so an earlier message's window could be drawn over a later one's above it - such a message now starts the next batch (`Extra::joins`).
6. **A second review (of the fixes) found the rest**, fixed in the third commit:
   - Bugs 5's redo put the lost blits' places in the screen's pixels (a monitor's place and scale, or the magnifier's view) into the damage, which is in the desktop's: with a second monitor, a scale or the magnifier the wrong place was drawn again and the holes stayed. Each blit's and show's desktop rectangle is now kept as it is made (`Screen::drawn`) and that is what is drawn again.
   - An Unbind the driver's channel had no room for was lost, and the driver kept the texture for good (after 16, every Adopt refused): it is now kept (`Screen::unbinds`) and sent with the next flush; a Bind or an Adopt of the same window takes its place (the driver lets go whatever the window had first).
   - An Adopt of a pager's memory (K88) would make the driver's copy wait on the pager, and the screen with it: the driver now takes plain memory only (MEMORY_READ's WrongType, status 8).
   - An Adopt reaching a driver with no 3D side, or a bad record, had no answer: it is now refused (5), and the window leaves MemoryAsked.
   - The third review: that refusal said 5 (no 3D) also when the driver has 3D and only the handle was missing or the record bad, and 5 turns textures off for the whole display. Now 5 only with no 3D side, 6 otherwise (this window only). Checked: `make user64` builds, `make quickboot64-test` passed; the path is reached by no boot.
   - abi's and display.idl's comments said "on" was the default; by default only translucent windows are kept.
   Not changed: an Unbind can overtake the blits of an earlier message still waiting in the driver's batch (the window's piece missing for that frame; the display draws the window again after an unbind) - the batch would have to be flushed from inside the driver's receive loop.
4. **Every window's memory as a texture made opaque windows slower** on this host (no IOMMU): measured below. Changed: by default only translucent windows are adopted (the numbers are noisy - see below - but nothing showed opaque windows gaining).

## Tests (only what was run)

- **Host:** `cd virtio && cargo test --release` - 127 pass: records there and back (Adopt, Upload, Blit's clear), an Adopt fits its memory (stride, bounds, zero sides), uploads cut to the window and transferred from their rows, rows copied and nothing else (an empty rectangle, past the end), one upload a window a batch, the texture's resource, a translucent quad covers its blit's pixels and reads its texels (every scale, 2D and RECT), nearest texels land as the blit's squares, translucency blends as the display's mix (every value, at most 1 apart), the textured words pass the driver's own stream check.
- **Hand mutants** (each alone, then restored; `cargo test --release` in `virtio/`): 11 tried, 10 killed by the tests above - Adopt's stride check, its last-row bound, `copy_rows`' row-width bound and its empty rectangle, the uploads' union, the opacity's clamp, the Blit word's refused bits, `clear`'s byte (killed after a test of every clear there and back was added), the quad's top row, the blend's factors (killed after `the_blend_is_premultiplied_over` was added). One survives and is equivalent: `cut`'s `r.x >= width` as `>` (a rectangle at x = width is then refused by `right > r.x`). The display's plan has no host test (a program's code): the boot's picture comparison is its test.
- **Boots**: `make virgl64-test` (d3d12, Intel): the new part - glspin drawn by softpipe in a window and the search window (247) over it, the screen taken with windows composed on the CPU and again with every window's memory a texture drawn by the GPU; `tools/texture-check.py`: every opaque pixel the same, the translucent window's at most 1 apart, no magenta. compose-1's and blend-1's checks on the same boot. Passed on the branch with stack-night-1 (caa700246) merged in, with the review's fixes (Bugs 5): the same picture comparison (73,307 pixels of glspin's clear colour, every opaque pixel the same; the search window's 194,175 pixels at most 1 apart), compose-1's GPU window against softpipe's (269 pixels, 8 on edges), blend-1's shadow, pieces and lock checks.
- `make gui64-test`, `make composebench64-test` (VGA and a virtio GPU without 3D: the CPU path unchanged; the new GPU parts say "the terminal's memory is not the GPU's texture: no parts on the GPU" there), `make quickboot64-test` (the shell in 1.25 s): pass on the same tree.

## The numbers

`make virgl64-test` (KVM, d3d12 on Intel), glspin's 200-frame runs in windows - frames a second presented - with every window's memory a texture against none (one boot each, `display bench textures on|off` before them):

| glspin | textures (all), boot 1 | textures (all), boot 3 | composed on the CPU, boot 2 |
|---|---|---|---|
| softpipe, in its memory | 37 | 79 | 102 |
| virgl, copied back into its memory | 41 | 81 | 89 |
| virgl, kept on the GPU (a share) | 70 | 88 | 76 |

The host is shared (other lanes build and boot on it), and boots 1 and 3 ran the same code: the numbers swing by two. What holds in both is that textures did not make these windows faster.

Without an IOMMU the driver copies each frame's damage (~1.1 ms for 640x480, uncached DMA memory) and the batch waits for the GPU's draw (8.9 ms from the copies to the fence's answer, against 4.9 to 5.7 with blits alone). An opaque window is cheap on the CPU (a row copy) - so by default only translucent windows, which the CPU mixes pixel by pixel (2 to 5 ms a frame at 1920x1080, k229-measure-1), are kept as textures. With an IOMMU the copy is gone; opaque windows should then be tried again (not booted here).

## Known limits

- **No IOMMU on QEMU's virtio-gpu here**: the copy path runs; a 640x480 upload costs the driver about 1 ms (DMA memory, uncached). The IOMMU path is built but not booted.
- **Not measured against the CPU yet on virgl**: `display bench compose` gained GPU parts (a line, the whole content, translucent, a drag, each with the driver's upload cost), which run only where the terminal's memory is a texture - a virgl boot; `composebench64-test` boots no virgl device and says so.
- A scaled monitor or a shrunk window is composed on the CPU (no texture at scale above 1).

## Testing note

Needs a host that runs QEMU's `virtio-gpu-gl-pci` (`make gpu-host-check`) and Mesa built once (`make mesa64`).

```
make virgl64-test
make virgl64-test TAAJ_GPU_ADAPTER=NVIDIA
```

**In the output**

| Look for | You should see |
|---|---|
| `Windows' memory as the GPU's textures (k229-blend-2):` | `the GPU's picture is the CPU's: every opaque pixel the same ..., the translucent window's N pixels apart by at most 1` |
| `[gpu] 3D: window N's memory kept as a texture` | for the terminal at boot, and for glspin's and search's windows |
| `[gpu] 3D: window N's texture let go: U uploads, K KiB copied, X us an upload` | when a window closes or `display bench textures off` |
| `virgl64-test passed` | at the end |

The pictures are `build/virgl64.log.texoff.ppm` (CPU) and `build/virgl64.log.texon.ppm` (GPU). By hand: `make run64 TAAJ_GPU=yes`, type `search &` in the terminal: the search window is translucent over the terminal, drawn by the GPU; `display bench textures off` and `on` switch between the CPU and the GPU - the screen must look the same.

Reviewed: the whole `git diff --cached` before the commit - the records' bounds (sides, stride, upload rectangles cut to the window, the Blit word's top bits), the copy path's row bounds, the IOMMU mapping read-only, every Bound status answered once, textures let go on unbind/close/driver end, the plan's holes only with a cursor plane and within 16 pieces, the translucent fallback when holes are off, no debug output left. Found: Bugs 1-4 above, fixed before the first commit. Then an independent reviewer read the first commit's diff for bounds, handles, stuck states and stale pixels: no out-of-bounds or overflow, no handle leaked or closed twice, nothing letting a program reach another's pixels; Bugs 5's five, fixed in the second commit. Left as is: an Adopt arriving when the driver has no 3D gets no answer - the window stays composed on the CPU (the display only adopts once the driver composes).
