# desktop-k232-1: a scale per monitor, windows drawn sharp at it, placed and moved across monitors, hot-plug; files dropped as files

*Journal entry · MaK-WSL/desktop, 2026-12-25. On `window-frames-1` (1cb3091e6). K232's leftovers - per-monitor scale, drawing at scale, placement, hot-plug - and K233's "files dropped as files". The window protocol's requests Scaled 19, DragFile 20, Drops 21 and events Scale 23, Dropped 24 (`idl/window.idl`); the display's message Scale 32 (`idl/display.idl`, `abi::display::SCALE`); the GPU's reply Outputs (`idl/gpu.idl`); `idl/abi.lock`. `gui::screen` (the layout's per-output scale, `window_scale`, `place`, `rehome`, `buffer_for`, `logical_of`, `uncovered`, `shrink`, the Outputs message), `gui::drag` (`landing`, `file_taken`), `gui::protocol`; the display (`user/src/bin/display.rs`), the GPU's driver (`user/src/bin/gpu.rs`, `virtio::gpu::EVENT_DISPLAY`), the shell's `display scale`, `taaj::window` (`scales`, `scaled`, `scale`, `drops`, `drag_file`, `dropped`), fileman (a file's row drags the file), `sharp` (new: the example and the test's window); TheKernel's `abi`, `kernel64/scripts/monitors-test.sh` (new) and `kernel64/scripts/vnc-resize.py` (new), `make monitors64-test` (new, in `TEST64_PARTS`); docs/app-guide.md, K232's and K233's rows.*

## Why

K232's design note (`docs/design/k232-screens.md`, entry 1146) planned the steps after two monitors and integer scale (entries 408-641): a scale per monitor, windows drawn at their monitor's scale (sharp on a 4K panel, not each pixel enlarged), new windows on the pointer's monitor, and monitors coming and going. Until this step the display chose one scale per monitor from its size only, every window drew at 1 and was enlarged, new windows cascaded from the first monitor's corner, and the GPU's driver logged "display configuration changed - not acted on yet" when a monitor was plugged in or out.

K233's drag and drop (entries 576-581) carries text: fileman drags a file's path, and the window it is dropped on gets the path as a paste. A path is a name, not a right: the window it lands on must then be able to open it, which a program without `uses files` cannot, and one that can may open any other path too. The audit of 2026-12-23 left "files dropped as files" on K233's row.

## Design

### A scale per monitor (gui::screen, the display, the shell)

- `Layout::with_scales(screens, chosen)`: each output's scale chosen by hand (1 to 3) or automatic (0, the size's choice, as before). `Monitor` now knows its output number, so a choice stays with its output when another is turned on or off, and `Layout::output(n)` finds it.
- `display scale 1|2|3|auto [OUTPUT]` in the shell sends the display `[SCALE, output, scale]` (abi::display::SCALE, 32; `idl/display.idl`'s `Scale`). The display keeps the choices (`scales_chosen`) and lays the monitors out again (`set_scale`, then `use_layout`): the desktop's width changes, every window is placed again (`rehome`) and each window's scale is chosen again.
- **The size from the EDID is not used for the default.** The design note's question 2 (dpi from the EDID's physical size, or the size alone) is the user's and not answered yet, and QEMU's EDID always says 100 dpi: a dpi rule would make screen64-test's 2560x1440 panel scale 1, not 2. The setting per monitor is the part that works on every monitor now; the dpi rule waits for the answer.

### Drawing at the monitor's scale (protocol, display, taaj::window)

- **Old programs are unchanged.** A window draws at scale 1 and is enlarged, as before, until its program says it can do more: `Request::Scaled(1)` ("I draw at whatever scale you tell me"; `Window::scales()`).
- Then the display tells it `Event::Scale(s)` and asks it for `Resize(width * s, height * s)`: the program draws everything `s` times bigger in `s` times the pixels. It answers `Scaled(s)` before it draws at that scale, so the display knows which scale the pixels it sends are at (`scale_next`): the next `Resized` is taken at that scale (`logical_of`), and the window's size on the desktop does not change.
- Everything the display tells a scaled window in pixels is in the window's own pixels: the pointer, the wheel, the caret it reports, its damage. The display keeps its own bookkeeping in the desktop's pixels and converts at the edge (`Client::to_pixels`, `shrink` of damage).
- **Which scale:** `Layout::window_scale(frame, now)` - the scale of the monitors holding most of the window, two of one scale counted together. It changes only when that scale holds `SWITCH_SHARE` (60 %) of what shows of the window, or its current scale holds none of it: a window dragged across a seam redraws once, well past the middle, not at every pixel (Windows and macOS do the same). A tie goes to the lower scale.
- **Too big:** `buffer_for` lowers the scale until each side fits `SIZE_MAX` (2048): a 1100-wide window on a doubled monitor stays at 1 and is enlarged, as before.
- **Shown sharp.** The display composes in the desktop's pixels, as before, from a copy of each scaled window shrunk to them (`gui::screen::shrink`, each pixel the mean of its square) - what shows under another window, on a monitor of another scale or in the magnifier. After the composition is on the screen, `present_sharp` copies each scaled window's own pixels straight to the screen where nothing lies over it (`gui::screen::uncovered`: the window cut round the windows above it, its grip, an opening or closing window's outline, the menu, the task list, notices and a drag's label - at most 64 pieces, else it is left enlarged), and only on monitors of its scale. A translucent window, one fading, and any in high contrast are left enlarged: their pixels are mixed with what is under them. The arrow is drawn after, as before. This is the design's step 5 without composing the whole screen in its own pixels: a window's pixels are exact where it is seen whole, and the rest of the composition is untouched.
- **Kept across a display restart.** The scale a window's pixels are at is kept in the hold (`scaled.ID`): a display started again takes the window's pixels at that scale, not as a window twice as big.

### Placement (gui::screen::place, rehome)

- New windows open on the monitor the pointer is on: the desktop's cascade (200, 150, then 32 down and right a window, eight steps) from that monitor's corner, kept on it where it fits and below the panel. One monitor: the desktop's own cascade, as before. The display says `window N opened on output O, the pointer's`.
- **Moving across monitors keeps the logical size.** A window is the same size in the desktop's pixels on any monitor; a scaled program is asked for its new scale's pixels (`ask_size`), never a new size.
- **Monitors changed** (Ctrl+Alt+P, hot-plug, `display scale`): `rehome` puts each window where it belongs on the new layout - with its output, if that output is still there (moved as far as the output's part of the desktop moved); else onto the first monitor at the same share of the way across and down it was on the old one. Always inside the monitor it lands on, as far as it fits. Its size is not changed. The display says `window N moved to output O at (x, y), still WxH`, then each window's scale is chosen again.

### Hot-plug (the GPU's driver, idl/gpu.idl's Outputs)

- virtio-gpu says the host's monitors changed by `VIRTIO_GPU_EVENT_DISPLAY` in its configuration's `events_read`. The driver looks at it when its interrupt's configuration bit is set (INTx's ISR bit 1) and, since MSI-X delivers the configuration change on its own vector which the driver does not ask for, once a second while it waits for work (`CONFIG_EVERY`). It clears the event (`events_clear`), asks `GET_DISPLAY_INFO` and tells the display on the channel it answers the cursor-plane question on: `Outputs` (`gui::screen::OUTPUTS`, 2; a count; then each output's enabled flag and size, nine bytes each, at most 16 - `outputs_to_bytes`/`outputs_from_bytes`).
- The display lays the monitors out again with those sizes (`outputs_told`, then `set_monitors(count, Some(sizes))`): an output turned off is a monitor removed, its windows moved to the one left.
- **Limitation:** the driver lays out rectangle k on scanout k, so the outputs enabled are taken in order; a monitor removed from between two others is the last one's place taken by the next. Two-output machines (all the tests' and QEMU's default) are not affected.
- **Tested in a boot** by the host changing its monitors: QEMU's monitor has no command for it, but its VNC server takes RFB's SetDesktopSize and passes the size to the device (`dpy_set_ui_info`), as a viewer's window resized does. `vnc-resize.py` (TheKernel's scripts) is that request and nothing more: output 0 asked to be 1920x1080, and output 1, which no viewer shows, reported by QEMU as not connected - the event of a monitor pulled out.
- A driver with no cursor plane now keeps the answer channel (`Plane::Without(channel)`), where before it was closed: the Outputs message comes on it.

### Files dropped as files (K233)

- A program adds a file to its drag, or starts a drag with only a file: `Request::DragFile { writable, name }` with the file's handle (`Window::drag_file`). Only while the user's press in its window is held, as for a drag's text, only to its own drag, at most one file a drag (`gui::drag::file_taken`). The name is a plain name (`chooser::plain_name`): no `/`, no `..`, no control character.
- A window says it takes dropped files: `Request::Drops(true)` (`Window::drops`). Where the drag is let go (`gui::drag::landing`): over a window that takes files, it gets `Event::Dropped { writable, name }` with the file's handle (`Window::dropped`), and the drag's text goes to no one. Over a window that does not take files, the text is pasted as before and the file's handle is closed - the window gets the path, never the file. A file alone over a window that takes none: nothing is dropped. Never on its own window, the file chooser's, or no window's content.
- fileman, on a file's row (not a directory), opens the file read-only (`Files::open(path, open::READ)`), gives the display a copy of the handle (`share`), and drags its path's text and the file together. It keeps its own handle until the press is let go.

#### Security of drops

- **Exactly that file.** The window receives one file handle, the one the source opened: not a path, not a directory, nothing else on the disk. A program with no `uses files` (as `sharp`, whose manifest has only `uses windows`) reads a dropped file all the same - the handle is the right.
- **Read-only unless the source says otherwise.** fileman opens the file with `open::READ` only. The file service refuses a write on a handle opened without `open::WRITE`, whatever the flag in the message says: `writable` is what the source claims, and the handle is what it gives. A source cannot give more than it holds.
- **Only on the user's drag.** The file is taken only from the window the user's held press goes to, and given only where the user lets go, to a window that asked for files. A program cannot push a file into another window by itself.
- **A window that did not ask gets no file.** Its program may not expect a handle with a paste; it gets the text, as before.
- The display holds the handle in between and closes it on every other outcome: refused, let go elsewhere, a second file in one drag, the source's window closed.

## Bugs

### 1. The first build's test disk had no `sharp`

- **Evidence:** `make iso64` stopped in `user-files-check`: `user/manifests/sharp.manifest is not in user/manifests/list.rs: add it there`.
- **Cause:** a new program's manifest must also be listed in `user/manifests/list.rs` (servicefile's `every_manifest_is_listed`).
- **Fix:** `sharp` listed.
- **Proof:** `cargo test --test user_files` in `servicefile/`: 5 pass; `make iso64` builds.

### 2. Three hand mutations of the layout's rules were not caught

- **Evidence:** the first round of mutations: `by_scale[s] >= by_scale[best]` (a tie to the higher scale), `new.monitors().last()` (a removed monitor's windows to the last monitor, not the first), and `rehome` without `.min(right - width)` (a window moved with its output left hanging past its right edge) all passed the tests.
- **Cause:** the tests had no tie with the window's own scale on neither monitor, no layout of three, and no window partly past an output's edge.
- **Fix:** tests for each (`a_window_takes_the_scale_of_the_monitor_holding_most_of_it`, `a_removed_monitors_windows_go_to_the_one_left`).
- **Proof:** all three caught in the second round.

### 3. monitors64-test's first run: the file manager under the terminal

- **Evidence:** the first boot (`fileman /k232 &`, then a click on the terminal to type `sharp &`) logged `left button at (300, 252)` then `focus: window 1 "terminal"`, and failed `fileman did not drag the file`.
- **Cause:** the test's, not the display's: the terminal's window is 1236x592 and covers the first monitor; clicked, it came to the front, over fileman.
- **Fix:** the steps reordered: sharp first, dragged to the second monitor; then the terminal clicked; then fileman started - on the first monitor, on top.
- **Proof:** the next two boots dragged the file (`[sharp] dropped note.txt (read-only): 23 bytes, ...`).

### 4. monitors64-test read the second picture at calc's place, not sharp's

- **Evidence:** the second boot failed `sharp is not drawn sharp on the second monitor at scale 2`: six pixels of the desktop's background, `(16, 37, 68)`. The picture itself had sharp's stripes, one screen pixel each, at x 578 - where they belong.
- **Cause:** the check took the last `window N moved to (x, y)` line for sharp's place; clicking calc's title bar to close it is logged as a move too (`window 4 moved to (1512, 182)`).
- **Fix:** the line of sharp's own window number.
- **Proof:** the checks run again on that boot's log pass; the third boot passed whole.

## Tests

On the host:

- `cd gui && cargo test --release`: 332 unit tests pass, among them 8 new in `screen::tests` (a scale chosen by hand per output, a window's scale by the monitor holding most of it, placement on the pointer's monitor, a removed monitor's windows moved, a window's pixels at its scale, what lies over a window cut out, a doubled window shrunk to its squares' means, the driver's outputs as bytes), 2 new in `drag::tests` (a dropped file only where files are taken; a file dragged only from the user's press), and `protocol`'s round trips and refusals of Scale, Dropped, Scaled, DragFile and Drops (a path, `..`, a control character, a scale of 0 or 4, a flag of 2). `toolkit_api` passes; `gui/toolkit.lock` unchanged.
- `cd protocols && cargo test`: passes - 34 request cases in the display/window cross-check (28 before), Scale and Dropped checked against `window::Scale` and `window::Dropped`, `display::Scale`'s bytes.
- `make idl-check`: passes.
- Mutations by hand, each run against `cargo test --lib` and put back: 15 of `gui::screen` (the share, the "holds none" rule, the tie, the hand-chosen range, the pointer's monitor, moved with its output, onto the first, kept inside, the size cap, the logical size, the Outputs flag, a band of `uncovered`, its piece limit, the rounding and the square of `shrink`), 9 of `gui::protocol` (the scale range, the plain name of Dropped and DragFile, the writable flag's range and value both ways, Drops' value), 7 of `gui::drag` (files only where taken, never on its own window, never on the chooser, text only if there is text, the user's press, another's drag, one file a drag). All caught but one, `(DRAG_FILE, 1..)` for `(DRAG_FILE, 2..)`, which is the same program: a message of one byte has an empty name, which `plain_name` refuses. Three were missed at first: Bugs 2.
- `make user64` and `make user-aarch64`: no warnings.
- `vnc-resize.py` against a bare QEMU (`-vnc unix:...`, `-trace vnc_msg_client_set_desktop_size`): QEMU took the request (`size=1920x1080 screens=1`).

Boots, one at a time under the test lock, on MaK-WSL (KVM for x86_64):

- `monitors64-test` (new): passed on its third boot (Bugs 3 and 4 were the test's). Its lines: `[display] window 2 on output 0: its scale 1 -> 2`, `[sharp] drawn at 480x160 (scale 2)`, `[display] window 2 resized to 240x80, its pixels 480x160 at scale 2`; both screen pictures with sharp's stripes one screen pixel wide (blue, white, blue, ... at x 578 on the second monitor: drawn sharp, not enlarged); dragged onto the second monitor `its scale 2 -> 1` and `resized to 240x80`; `window 3 opened on output 0, the pointer's` and `window 4 opened on output 1, the pointer's` (calc at (1512, 182)); `dropped the file "note.txt" (read-only) from window 3 on window 2 "sharp"`, `[sharp] dropped note.txt (read-only): 23 bytes, starting "Dropped as a file, K233"`, `[sharp] note.txt: writing it refused (Refused(ReadOnly))`; on calc `window 4 takes no dropped files: the drag's text pasted, its file given to no one`; `display scale 2 1`: `2 monitor(s): 2560x1440 at 0 (scale 2), 1024x768 at 2560 (scale 2), one desktop 1792x720`; then the hot-plug: `[gpu] the display's configuration changed: output 0 1920x1080 output 1 none`, `[display] the GPU's outputs changed: 0 1920x1080 1 none`, `window 2 moved to output 0 at (745, 522), still 240x80`, `1 monitor(s): 1920x1080 at 0 (scale 1), one desktop 1920x1080`, `window 2 on output 0: its scale 2 -> 1`. Its second boot, which ended with Ctrl+Alt+P instead of the hot-plug, moved sharp off the second monitor the same way: `window 2 moved to output 0 at (461, 330), still 240x80`.
- `screen64-test`: passed (one GPU output, nine driver restarts, the two-monitor boot and its bench).
- `gui64-test`: passed. It said `qemu-boot: never saw "[counter] window" after the last key` once, as before this step (window-frames-1's journal).
- `aarch64-gui-test`: passed.
- Not run: `displayescape64-test` (the display fed random messages, now able to be Scaled, DragFile and Drops) - for the night test.
- The boot's pixel check was not itself mutated by a boot (a display without `present_sharp`): what it reads was checked on the pictures instead - an enlarged window's pairs of pixels are one colour each (`shrink`'s mean), which fails the alternation it asks for.

## Testing note

```
make monitors64-test     # two outputs: a scale per monitor, sharp windows, placement, a monitor removed, a file dropped
make screen64-test       # one and two monitors as before
make gui64-test aarch64-gui-test
cd gui && cargo test --lib screen drag protocol
cd protocols && cargo test
make idl-check
```

By hand: `make run64` with `-device virtio-gpu-pci,max_outputs=2,xres=2560,yres=1440` (as monitors-test.sh), Ctrl+Alt+P for the second monitor, `sharp &`, drag it between the two and watch its text stay sharp on the doubled one; `display scale 2 1` doubles the second; `fileman` and drag a file onto `sharp`. Hot-plug in QEMU: a VNC or GTK window resized by the host changes the output's size (virtio-gpu's EVENT_DISPLAY) - the display then says `the GPU's outputs changed`; with `-vnc unix:SOCKET`, `python3 kernel/kernel64/scripts/vnc-resize.py SOCKET 1920 1080` does it from a shell.

## What is next

- The default scale from the EDID's physical size, once the design note's question 2 is answered.
- Hot-plug with a monitor removed from between two others (the driver's scanout order).
- Programs on the toolkit (`App`) drawing at scale: the toolkit's widgets and fonts at `s` times their size - `sharp` and any `Window` program can now, `App` does not ask yet.
- fileman taking drops (a file dropped on a directory copied there) - its side of K233's "drops on fileman".
- Touch per monitor and pinch (K232's last parts).
