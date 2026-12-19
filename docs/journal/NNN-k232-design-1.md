# k232-design-1 (K232): high-DPI, several monitors, touch - a design note before any code

*Journal entry #NNN · MaK-WSL, 2026-12-19. On `mak-1222`. A design note only: `docs/design/k232-screens.md`, for TheJat-WSL's review before code.*

## Why

K232 is one of M8's desktop items: the user's manual test for M8 names two monitors, and the browser (K235) is only readable on a 4K panel if programs can draw at the monitor's scale. K229's steps 5 and 6 (scaled monitors on the GPU, a window as a GPU buffer) also need a window's scale. Before designing, every earlier step was searched (`git log --all` for scale, dpi, monitor, edid, touch, zoom, magnif, K232; the journals; the code) so nothing is designed twice.

## What changed

- **`docs/design/k232-screens.md`** (new): what exists today, with the journals' numbers (entries 227, 229, 408, 585, 588, 609, 628, 641, 964; edid-1, edid-2, k229-1, k229-measure-1, k229-2 unmerged); the goal and a proposed "done when"; the options compared (where scaling happens, integer or fractional, a window across two scales, the protocol, the monitors' layout and identity, touch, the costs); a staged plan, a branch and test per step; every ABI and IDL change; open questions for TheJat-WSL and the user.
- **Found in the code while writing it**, written in the note:
  - `gui::protocol::SIZE_MAX` is 2048: a maximised window drawn at 2x on a 2560x1440 or 4K monitor is bigger. Per-window scale needs a new limit.
  - `Event::Opened` decodes only at exactly 10 bytes, so a scale cannot be appended to it without old programs refusing it: a new event is needed.
  - `SCREENS_PAGES_MAX` (32 MiB) fits one 3840x2160 screen and no second monitor beside it.
  - The monitors' EDID (identity, size in mm) is read by `gpu` and `bochs` but never reaches the display; the layout is left-to-right only; maximise and the panel span the whole desktop; a touchscreen maps to the whole desktop; `hid` drives only virtio-mmio input, so the PC has no virtio touch path.
  - The terminal computes its desktop size from INFO's framebuffer itself (`term.rs`). With two GPU outputs that is the side-by-side resource **(a guess, not seen in a boot)**.
  - QEMU 10.2.1 here has `virtio-multitouch-pci` and `virtio-gpu-pci`'s `max_outputs`, `edid` and `outputs` (each output's name).
- **The recommendation:** programs draw at their monitor's scale when they ask to (`window.idl`: an opt-in `Scales` request and a `Scale` event before a `Resize`), and the display enlarges every other program as today; integer scales first; the window's scale is that of the monitor holding most of it. Step 1 is small and changes no protocol of TheJat-WSL's: the scale chosen by hand per monitor, and `composebench` boots at 2560x1440 and 3840x2160 at scale 1, which measure what sharp windows will cost before they are written.
- `docs/items/era-19.md`: K232's row points to the note. `docs/who-does-what.md`: MaK-WSL's Now row.

## Bugs

None: no code changed.

## Testing note

Nothing to boot: a design note. `python3 -I tools/journal-check.py`, `lanes-check.py`, `ready-check.py`, `marker-check.py` pass.
