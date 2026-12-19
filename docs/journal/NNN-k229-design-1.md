# k229-design-1 (K229): the screen drawn by the GPU - a design note before any code

*Journal entry #NNN · MaK-WSL, 2026-12-19. On `mak-1222`. A design note only: `docs/design/k229-gpu-screen.md`, for TheJat-WSL's review before code.*

## Why

K229 is the first of M8's desktop items: the browser (K235) is "second, after K229", and OpenGL for programs (K230) needs a way for the display to compose a GPU resource. Before building, every earlier step was searched (`git log --all` for gpu, virgl, compos, damage, display-frame, fb-wc and the rest; the journals; the code) so nothing is designed twice.

## What changed

- **`docs/design/k229-gpu-screen.md`** (new): what exists today, with the journals' numbers (entries 147, 235, 405, 408, 413, 583, 611, 612, 928, 931, 932, 933; edid-1/2 unmerged); the goal and a proposed "done when"; four options compared (virtio-gpu 3D, 2D planes only, real cards first, faster software); a staged plan, a branch and test per step; the IDL changes for TheJat-WSL to agree; open questions.
- **Found in the code while writing it**, written in the note:
  - `DMA_MAP` (`kernel/kernel64/src/device.rs`) answers NotFound without an IOMMU, so a window's own memory reaches the GPU only on a machine with one; otherwise a copy into the driver's DMA memory.
  - The display-to-`gpu` flush channel is private, not in `idl/`.
  - This host: no `/dev/dri` (only WSLg's `/dev/dxg`), no udmabuf, `vgem.ko` present as a module; QEMU 10.2.1 has `virtio-gpu-gl-pci` with `blob`, `hostmem`, `venus`.
- **The recommendation:** virgl for K229, with a fixed subset of its commands in the display (no Mesa, no shader compiler in TheTaaJ); step 0 finds a host that runs it (vgem on MaK-WSL, WSLg's GL window, VMware 3D on TheJat-VM: none tried); step 1 puts the arrow on virtio-gpu's cursor plane, testable everywhere.
- `docs/items/era-19.md`: K229's row points to the note. `docs/who-does-what.md`: MaK-WSL's Now row.

## Bugs

None: no code changed. One plan in an earlier entry corrected in the note, not new: entry 405 already found that "a resource per window, host-side blits" cannot work on virtio-gpu 2D (no command draws one resource onto another), so the note's first code step is the cursor plane instead.

## Testing note

Nothing to boot: a design note. `python3 -I tools/journal-check.py`, `lanes-check.py`, `ready-check.py`, `marker-check.py` pass.
