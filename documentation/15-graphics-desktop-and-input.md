# 15. Graphics, Desktop and Input

This chapter follows a pixel from memory to a desktop. It starts with the framebuffer (a piece of memory whose bytes are the screen), then shows how TheTaaJ draws only what changed, puts a pointer on the screen of both machines, turns the display service into a window server, moves the window manager into a program of its own, and builds a panel, a toolkit, applications and a text editor on top. The second half is about input and text: key codes against characters, keyboard layouts and repeat, the scroll wheel, pointer acceleration, keys that must not be lost, copy and paste, accessibility, and text in every language (fonts, shaping, right-to-left). It ends with the desktop benchmark and a short look at the virtio GPU and sound.

Read first: [chapter 07](07-ipc-and-capabilities.md) (channels, handles, rights and memory objects: the window system is built from them), [chapter 08](08-services-and-supervision.md) (init starts and restarts the display and the window manager), and [chapter 11](11-shell-terminal-and-tools.md) (the terminal program `term`, its grid and line discipline, which this chapter only touches). The virtio GPU driver is in [chapter 09](09-drivers-and-devices.md).

The map of the programs, as they are today:

```
   kbd (PS/2) ─┐ KEY, POINTER                   ┌──────────────┐
   hid (virtio)┼──────────────────▶ display ◀──▶│ wm (window   │ Report / Decision
   usb ────────┘                    (window     │   manager)   │
                                     server)    └──────────────┘
                                      ▲   │ Event (KEY, POINTER, FOCUS, ...)
            OPEN + memory + channel   │   ▼
     term (terminal) ◀─▶ shell   counter, edit, calc, fileman, view, settings
            │                         each draws into memory it shares
            └── the screen reader's voice                  read-only with display
                                      │
                                      ▼
                         framebuffer (or the virtio GPU's)
```

## Framebuffers and pixels

### The idea

A **framebuffer** is a region of memory that the graphics hardware reads, again and again, to light the screen. Writing a number into it changes a dot on the screen. Nothing else is needed: no commands, no drawing engine. The hard parts are knowing the layout of that memory.

- A **pixel** is one dot. Here each pixel is 32 bits.
- The **pixel format** says which bits hold red, green and blue. A common one is 0x00RRGGBB, called XRGB8888 in Linux's graphics code: the top byte is unused, then 8 bits each of red, green and blue.
- The screen is stored row by row. The **pitch** (also called **stride**) is the distance from the start of one row to the start of the next. It can be larger than `width * 4` bytes, because hardware often pads rows to a round size. Pixel (x, y) is at byte `y * pitch + x * 4`. Code that uses `width` where it should use `pitch` draws a slanted, garbled picture.
- **bpp** (bits per pixel) says how big a pixel is. TheTaaJ supports only 32.

Who may write the framebuffer is an OS design question. A kernel can draw itself, or it can hand the memory to a user program. TheTaaJ does the second: the framebuffer becomes a **device memory object** (a memory object that names fixed physical addresses and owns no RAM; see [chapter 04](04-memory.md) and [chapter 07](07-ipc-and-capabilities.md)), handed to a ring-3 service called `display`.

### An analogy

A framebuffer is a wall of light bulbs wired to a grid of switches on a table: flip a switch and its bulb lights. The pitch is how many switches each row of the table has, including some spare switches at the end of each row that are wired to nothing. The analogy stops where real hardware differs: the screen re-reads the switches about 60 times a second, so a picture changed half-way through a re-read can show half old and half new (a torn frame).

### How TheTaaJ does it

The bootloader asks the firmware for a 32-bit mode (BIOS VBE or UEFI GOP, see [chapter 02](02-booting.md)) and gives the kernel a description. Since entry 011 the kernel no longer draws: it wraps the framebuffer in a device memory object, and sends init the description and the handle. init starts `display`, which maps it and draws from ring 3. The description travels as this structure in the kernel's ABI crate:

`kernel/abi/src/lib.rs:5559-5570`

```rust
pub struct FramebufferInfo {
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub bpp: u8,
    pub red_size: u8,
    pub red_shift: u8,
    pub green_size: u8,
    pub green_shift: u8,
    pub blue_size: u8,
    pub blue_shift: u8,
}
```

`u32` and `u8` are unsigned integers of 32 and 8 bits. A `pub struct` is a record whose fields are visible to other crates.

**The AArch64 machine** had no screen until entry 066. QEMU's `virt` machine offers `ramfb`, the simplest screen there is: it shows a stretch of ordinary RAM as pixels, once told where it is. It is told through **fw_cfg**, QEMU's firmware configuration device: a list of named files. The kernel finds the file `etc/ramfb` and writes a 28-byte description into it with a DMA request. Every number fw_cfg reads is big-endian:

`kernel/kernel64/src/fwcfg.rs:80-98`

```rust
/// The pixels the kernel asks of ramfb: 32 bits, 0x00RRGGBB - what
/// Linux's DRM calls XRGB8888, named by four characters ("XR24") as a
/// little-endian number.
pub const XRGB8888: u32 = u32::from_le_bytes(*b"XR24");

/// "etc/ramfb"'s contents: where the pixels are, their format, and the
/// screen's size and the bytes from one row to the next.
pub const RAMFB_CONFIG: usize = 28;

pub fn ramfb_config(address: u64, width: u32, height: u32, stride: u32) -> [u8; RAMFB_CONFIG] {
    let mut config = [0u8; RAMFB_CONFIG];
    config[0..8].copy_from_slice(&address.to_be_bytes());
    config[8..12].copy_from_slice(&XRGB8888.to_be_bytes());
    // 12..16: flags, none
    config[16..20].copy_from_slice(&width.to_be_bytes());
    config[20..24].copy_from_slice(&height.to_be_bytes());
    config[24..28].copy_from_slice(&stride.to_be_bytes());
    config
}
```

`to_be_bytes` turns a number into its bytes, most significant first. `[u8; RAMFB_CONFIG]` is a fixed-size array of 28 bytes, returned by value. The kernel allocates 3 MiB of contiguous memory for 1024 x 768 pixels, sends the request (with a memory `fence` first, so the device sees the request's bytes before the register write that starts it), and then hands the screen to init exactly as the PC's framebuffer is handed over. From there on, `display` is the same program on both machines.

**Drawing with no machine in it: `gfx`.** Every drawing routine is in the `gfx` crate, which knows pixels and nothing else, so it is tested on the host against a `Vec<u32>`. First, the pixel format:

`gfx/src/lib.rs:41-60`

```rust
impl Format {
    /// 0x00RRGGBB: eight bits each, red at the top. What QEMU's screens
    /// use on both machines (DRM calls it XRGB8888).
    pub const XRGB8888: Format = Format { red_size: 8, red_shift: 16, green_size: 8, green_shift: 8, blue_size: 8, blue_shift: 0 };

    /// The pixel for 8-bit red, green and blue, each channel cut to its
    /// size and put where this format wants it.
    pub fn pixel(&self, red: u8, green: u8, blue: u8) -> u32 {
        let channel = |value: u8, size: u8, shift: u8| -> u32 {
            let size = u32::from(size.min(8));
            if size == 0 {
                return 0;
            }
            (u32::from(value) >> (8 - size)) << shift
        };
        channel(red, self.red_size, self.red_shift)
            | channel(green, self.green_size, self.green_shift)
            | channel(blue, self.blue_size, self.blue_shift)
    }

```

`impl Format { ... }` adds methods to the `Format` struct. `&self` means the method borrows the value for reading. `channel` is a **closure** (a small unnamed function stored in a variable): it cuts an 8-bit value to the channel's size and shifts it into place. The display gets the shifts and sizes from `FramebufferInfo`, so a card with another order (blue at the top, say) would still get the right colours.

Next, the surface that is drawn on. `Surface<'a>` holds a *borrowed* slice of pixels:

`gfx/src/lib.rs:234-275`

```rust
/// Pixels to draw on.
pub struct Surface<'a> {
    pixels: &'a mut [u32],
    width: u32,
    height: u32,
    stride: usize,
}
// ...

    /// The part of this surface inside `rect`, as a surface of its own
    /// whose (0, 0) is that part's top-left corner; and where that part
    /// is here. Drawing on it cannot reach a pixel outside `rect`: the
    /// window server redraws a damaged rectangle through one, and
    /// everything it draws - backgrounds, frames, titles - is cut at the
    /// rectangle's edge for free.
    pub fn region(&mut self, rect: Rect) -> (Surface<'_>, Rect) {
        let area = rect.clip(&self.bounds());
        if area.is_empty() {
            return (Surface { pixels: &mut [], width: 0, height: 0, stride: self.stride }, area);
        }
        let start = area.y as usize * self.stride + area.x as usize;
        let length = (area.height as usize - 1) * self.stride + area.width as usize;
        let pixels = &mut self.pixels[start..start + length];
        (Surface { pixels, width: area.width, height: area.height, stride: self.stride }, area)
    }

```

`'a` is a **lifetime**: a name for "as long as the pixel memory is borrowed". `&'a mut [u32]` is a mutable borrow of a slice of 32-bit pixels. While a `Surface` exists, Rust's borrow checker allows no other way to write those pixels. `region` returns a smaller surface that borrows a part of this one; its `'_` lifetime ties the new surface to the borrow of `self`, so the outer surface cannot be used until the region is dropped. Every drawing call clips to its surface (`Rect::clip`), so drawing through a region can never reach a pixel outside it. The window server uses this to redraw a damaged rectangle without any clipping code of its own.

In `display`, the framebuffer itself becomes a `Surface`. The pitch is in bytes; the stride is in pixels:

`user/src/bin/display.rs:271-280`

```rust
    /// The framebuffer as a surface.
    fn surface(&mut self) -> Surface<'_> {
        let stride = self.fb.pitch as usize / 4;
        // SAFETY: the mapping holds `height` rows of `pitch` bytes, and
        // a framebuffer of 32 bits a pixel has a pitch that is a
        // multiple of four (checked in main). The slice lives while
        // `self` is borrowed mutably.
        let pixels = unsafe { core::slice::from_raw_parts_mut(self.base.cast::<u32>(), stride * self.fb.height as usize) };
        Surface::new(pixels, self.fb.width, self.fb.height, stride).expect("the slice is exactly as big as the surface")
    }
```

`unsafe` marks code whose safety the compiler cannot check: here, building a slice from a raw pointer returned by `memory_map`. The `// SAFETY:` comment says why it is sound. Before this, `main` refuses a framebuffer that is not 32 bits a pixel, or whose pitch is not a multiple of 4, or is smaller than the width:

`user/src/bin/display.rs:3351-3354`

```rust
    if fb.bpp != 32 || fb.width == 0 || fb.height == 0 || fb.pitch % 4 != 0 || fb.pitch / 4 < fb.width {
        println!("[display] {} bits per pixel: not supported yet", fb.bpp);
        return 3;
    }
```

**The font.** Text needs glyphs. TheTaaJ's own font is 5 x 8 pixels for printable ASCII, drawn with `#` and `.` in `console/src/font.txt`. It is turned into bits at compile time by a `const fn`, a function the compiler runs while building:

`console/src/lib.rs:25-64`

```rust
pub mod font {
    /// Glyph size in pixels.
    pub const WIDTH: usize = 5;
    pub const HEIGHT: usize = 8;

    const SOURCE: &[u8] = include_bytes!("font.txt");
    const LINE: usize = 2 + 8 * (WIDTH + 1); // "c " + 8 rows of 5 and a separator

    /// Bits for 0x20..=0x7E. In each row, bit 4 is the leftmost pixel.
    static GLYPHS: [[u8; HEIGHT]; 95] = parse();

    /// Reads font.txt at compile time. A malformed line, or one out of
    /// order, stops the build rather than drawing garbage.
    const fn parse() -> [[u8; HEIGHT]; 95] {
        assert!(SOURCE.len() == 95 * LINE, "font.txt: 95 lines of 49 characters");
        let mut glyphs = [[0u8; HEIGHT]; 95];
        let mut g = 0;
        while g < 95 {
            let line = g * LINE;
            assert!(SOURCE[line] == 0x20 + g as u8, "font.txt: characters out of order");
            let mut row = 0;
            while row < HEIGHT {
                let mut bits = 0u8;
                let mut x = 0;
                while x < WIDTH {
                    bits <<= 1;
                    match SOURCE[line + 2 + row * (WIDTH + 1) + x] {
                        b'#' => bits |= 1,
                        b'.' => {}
                        _ => panic!("font.txt: pixels are '#' or '.'"),
                    }
                    x += 1;
                }
                glyphs[g][row] = bits;
                row += 1;
            }
            g += 1;
        }
        glyphs
    }
```

A malformed line, or a glyph out of order, stops the build (`assert!` and `panic!` inside a `const fn` are compile errors). There is no font parser at run time, so there is no way to ship a broken font. `gfx::Surface::text` draws these glyphs at any whole scale.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who draws | A ring-3 service, `display`, given the framebuffer as a device memory object (entry 011) | The kernel: a drawing bug (an off-by-one past a row) would corrupt the kernel instead of crashing one restartable process |
| The font | A 5x8 bitmap in a text file, compiled by a `const fn` (entry 011) | Parsing a font at run time: a broken font could only be found when drawn |
| A screen for AArch64 | `ramfb`, described once through fw_cfg (entry 066) | virtio-gpu: every update is a command (create a resource, attach memory, transfer, flush), more protocol for the same pixels. `bochs-display`: a PCI device, and the AArch64 kernel had no PCI then |
| Drawing code | `gfx`, a crate with no machine in it | Drawing inside `display`: no host tests |

### See it work

On the host, the drawing library's tests (about a second once built):

```
cd gfx && cargo test
```

On 2026-12-07 this printed `running 15 tests` and `test result: ok. 15 passed` (clipping, copies cut at both ends, regions, scaled copies, colour mixing, the arrow and save-under).

On TheTaaJ, `make run64` boots the PC in QEMU. The serial log shows the screen being handed over and painted from ring 3, with a line such as `[display] painted the 1024x768 screen from ring 3 (framebuffer at 0x...)`. On AArch64, `make run-aarch64-screen` opens a QEMU window with a ramfb screen; the log shows `[screen] ramfb: 1024x768, 32 bits a pixel, 3072 KiB at ...` (entry 066). `make run-aarch64` stays a serial terminal with no window.

### Read more

- [011 Memory Objects, and a Text Console Drawn in Ring 3](../docs/journal/011-memory-objects-and-a-ring-3-console.md)
- [066 A screen and a pointer](../docs/journal/066-a-screen-and-a-pointer.md)

## Drawing only what changed: damage

### The idea

Redrawing the whole screen for every change is simple and slow. A 1024 x 768 screen is 786,432 pixels; a full redraw per typed character wastes almost all of that work. The usual fix is **damage tracking**: remember which parts of the screen are out of date (the **damage**, usually a list of **damage rectangles**) and redraw only those.

Two further ideas go with it:

- **Diffing against what is shown.** Keep a copy of what the screen *does* show next to what it *should* show, and draw only where they differ. Then nothing has to remember to mark damage: the difference is the damage.
- **Batching.** If many updates are already waiting, take them all before drawing. A terminal does not need to draw every line of a fast-scrolling file; lines that scroll past between two frames need never be drawn.

### An analogy

A sign painter fixing a shop sign repaints only the letters that changed, not the whole board. And if the owner sends ten corrections in a row, the painter reads all ten before climbing the ladder. The analogy is weak in one place: a painter can see what is on the board, while a program must keep its own record of what it drew.

### How TheTaaJ does it

Entry 019 found that `cat` of a 270 KB file took more than ten seconds. The display (which drew the text console then) repainted the whole screen on every scroll, painted every cell twice, and drew after every message. Measuring showed a second cause too: the kernel's serial log (three of the four seconds left after the display was fixed; see [chapter 18](18-observability-and-debugging.md)). After three changes the same `cat` took 1.82 s.

The text console has since moved to its own program, `term` (entry 175, see [chapter 11](11-shell-terminal-and-tools.md)), and the "draw only what differs" rule moved with it. `Shown` records what each cell shows now:

`user/src/bin/term.rs:79-91`

```rust
/// What the window's pixels show now: the character drawn in each
/// cell (as its number), and where the cursor is drawn. 0 is "nothing
/// drawn yet", which no cell of the grid ever holds - so the first paint
/// draws everything.
struct Shown {
    cells: [[u32; MAX_COLUMNS]; MAX_ROWS],
    /// Whether each cell is drawn selected - inverted (K120).
    selected: [[bool; MAX_COLUMNS]; MAX_ROWS],
    cursor: (usize, usize),
    /// A row drawn whole, as text beyond ASCII is (K117): a fingerprint
    /// of what it showed - its characters and marks, its selection, the
    /// cursor on it; 0 for a row drawn a cell at a time.
    rows: [u64; MAX_ROWS],
```

`sync` brings the pixels in line with the grid. A cell is drawn only if its character, the cursor, or the selection on it changed; the rectangle of everything drawn comes back as the damage to report:

`user/src/bin/term.rs:327-368`

```rust
/// Brings the pixels in line with the grid: draws the cells that differ
/// from what is shown, and moves the cursor. Returns the rectangle (in
/// the window's pixels) holding every cell drawn.
fn sync(surface: &mut Surface, place: &Place, colours: &Colours, grid: &Grid, shown: &mut Shown, selection: &Selection) -> Rect {
    let (columns, rows) = grid.size();
    let cursor = grid.cursor();
    let mut changed = Rect::default();
    for row in 0..rows {
        // Beyond ASCII (K117): the row drawn whole, if it is not as it
        // was - its clusters shaped, in the order they are shown.
        if !grid.row_is_plain(row) {
            let print = fingerprint(grid, row, (cursor.1 == row).then_some(cursor.0), selection);
            if shown.rows[row] != print {
                draw_row(surface, place, colours, grid, row, (cursor.1 == row).then_some(cursor.0), selection);
                shown.rows[row] = print;
                // Not what a cell-at-a-time drawing would leave: when the
                // row is plain again, every cell of it is drawn.
                shown.cells[row] = [u32::MAX; MAX_COLUMNS];
                let y = place.pad + row * place.cell_height;
                changed = changed.union(&Rect::new(place.pad as i32, y as i32, (columns * place.cell_width) as u32, place.cell_height as u32));
            }
            continue;
        }
        shown.rows[row] = 0;
        for column in 0..columns {
            let c = grid.at(column, row);
            let here = (column, row);
            // A cell is stale if its character changed, or if the
            // cursor arrived or left, or the selection did (K120).
            let selected = selection.contains(column, row);
            if shown.cells[row][column] != c as u32 || (here == cursor) != (here == shown.cursor) || shown.selected[row][column] != selected {
                cell(surface, place, colours, column, row, c, here == cursor, selected);
                shown.cells[row][column] = c as u32;
                shown.selected[row][column] = selected;
                let (x, y) = (place.pad + column * place.cell_width, place.pad + row * place.cell_height);
                changed = changed.union(&Rect::new(x as i32, y as i32, place.cell_width as u32, place.cell_height as u32));
            }
        }
    }
    shown.cursor = cursor;
    changed
}
```

Rows with text beyond ASCII are drawn whole (they need shaping, see the last sections) and are compared by a fingerprint instead of cell by cell. The terminal then sends one `DAMAGE` message with that rectangle to the window server.

The window server keeps its own damage: up to four rectangles, merged into one when a fifth comes. Drawing a little too much is safe; drawing too little leaves stale pixels.

`gui/src/desktop.rs` (`Damage`)

```rust
/// Up to four rectangles of the screen to draw again. One inside
/// another adds nothing. A fifth joins the two - of the five - whose
/// union wastes the fewest pixels (gpu-2): ...
pub struct Damage {
    rects: [Rect; 4],
    count: usize,
}
```

`#[derive(...)]` on it asks the compiler to write standard trait implementations: `Clone, Copy` (the value can be copied bit for bit), `PartialEq, Eq` (comparison with `==`), `Debug` (printing for tests), `Default` (an all-zero value).

Until gpu-2 a fifth rectangle joined all five into one that held them all: an arrow moved at one corner and a clock changed at the other then redrew the whole screen. Now `add` drops a rectangle already inside one it has, drops the ones a new rectangle covers, joins a new one with one it overlaps so much that their union costs no more than the two apart (a window dragged a pixel: its old and new frames, nearly one - kept apart, the overlap was drawn and sent twice), and, when full, joins only the **cheapest pair**: of the five, the two whose union adds the fewest pixels that neither had. Drawing a little too much is still right and drawing too little never is: a union always covers both.

**Batching.** The server's main loop waits until something is ready, then takes everything already waiting, up to `BATCH` (64) messages, before drawing once. `taaj::poll` is a wait with a deadline of zero: "is any of these ready now?" (entry 019 added `object_wait_until` for this):

`user/src/bin/display.rs:203-205`

```rust
/// Most messages taken in before the screen is brought up to date: a
/// program that never stops printing must not keep the screen frozen.
const BATCH: usize = 64;
```

Then, after the batch, every damaged rectangle is composed (the next sections) with the pointer's arrow lifted off while that happens:

`user/src/bin/display.rs:2022-2038`

```rust
        // Everything damaged, to the screen - the arrow off while that
        // is drawn, back on after.
        let damage = core::mem::take(&mut server.damage);
        let drawn = mouse.arrow.shown().is_some();
        if !damage.is_empty() || batch.moved {
            server.screen.hide_arrow(&mut mouse.arrow);
            for rect in damage.rects() {
                server.compose(*rect);
            }
            if server.zoom > 1 && !server.trusted.active() {
                // The magnifier (K127): the whole view again, as the
                // pointer moves it.
                server.present_zoomed(&mut mouse);
            } else if drawn || batch.moved {
                server.screen.show_arrow(&mut mouse.arrow, mouse.x, mouse.y);
            }
        }
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Finding what to redraw | Compare with a record of what is shown (entry 019) | Separate logic for changed cells, scrolls and cursor moves: three places to forget something; the diff removes that class of bug by construction |
| When to draw | After taking everything waiting, up to 64 messages (entry 019) | After every message: the screen would be wrong again a microsecond later. No limit: a program that never stops printing would freeze the screen |
| Damage in the server | At most four rectangles, merged into one beyond that | An unbounded list: memory grows with the number of changes; a single rectangle always: one small change in each corner would redraw the whole screen |
| A full queue at the sender | The sender yields and retries for about a second, then drops and marks the display as stalled (entry 019) | Dropping at once: holes in a file shown on screen. Waiting for ever: a program that prints would hang with a dead display |

Entry 019 also recorded an honest null result: making the sender yield instead of sleeping changed nothing (4.1 s both ways). Only measuring showed that.

### See it work

On TheTaaJ (`make run64`), type `help` or `ls` until the screen scrolls, then `clear`: nothing should be left behind. `time ls` prints `took 0.0N s` (entry 019's testing note). Entry 019's boot test `cat`s a 300-line file, then types `clear` and `echo screen`, and counts text-coloured pixels in a screenshot: a correct screen has 311 (sampled), and the test fails above 700, so one leftover line would be caught.

On the host, the terminal's grid (wrap, scroll, wide characters, marks):

```
cd console && cargo test
```

### Read more

- [019 Faster Text: Drawing Less, Waiting With a Limit, and a Log That Does Not Block](../docs/journal/019-faster-text.md)
- [175 The terminal, a program of its own](../docs/journal/175-display-split.md)

## A pointer on the screen

### The idea

A **pointer** (the arrow) is a small picture that follows a pointing device. Two kinds of device drive it:

- a **mouse** reports **relative** motion: "moved 3 counts left, 1 down";
- a **tablet** (or a touch screen, or QEMU's window when it does not grab the mouse) reports **absolute** positions: "I am at 40% across, 20% down".

Somebody must turn reports into one position on the screen and clamp it to the edges. The arrow must also be drawn on top of everything without damaging what is under it. With a **hardware cursor** the graphics card draws it as an overlay. Without one, software uses **save-under**: before drawing the arrow, copy the pixels it is about to cover; before moving it, put them back. The rule that comes with save-under: anyone who draws under the arrow must hide it first, or the saved pixels go stale and putting them back undoes the new drawing.

### An analogy

Save-under is like putting a sticker on a poster after photographing the spot it covers. To move the sticker, you print the photo back over the old spot first. If someone repaints the poster under the sticker while it is there, your photo is out of date, and printing it back erases their work. The analogy fails in one respect: a real sticker never changes the poster, while here the arrow's pixels really overwrite the screen's memory.

### How TheTaaJ does it

**Devices.** On the PC, the PS/2 mouse sits on the second port of the same controller as the keyboard, so the keyboard driver `kbd` drives both: two drivers reading one data port would race for each byte. A status bit (bit 5) says which device a byte came from. A mouse packet is three bytes, and bit 3 of the first byte is always 1, which lets the decoder find the start of a packet again after a lost byte. On AArch64, keyboard, mouse and tablet are **virtio-input** devices, driven by `hid`; they send Linux's evdev events (a type, a code and a value; a SYN event ends one report). Both drivers produce the same `input::pointer::Report` and send it to `display` as one `POINTER` message. Absolute positions travel as 0 to 32767 on each axis, whatever the screen's size.

**The display decides where the pointer is**, because only it knows the screen's size:

`user/src/bin/display.rs:456-479`

```rust
impl Mouse {
    /// Takes a report: moves, clamped to the screen. Says so if a
    /// button went down - one line, where: what the tests check
    /// positions by.
    fn take(&mut self, report: Report, width: u32, height: u32) {
        let (right, bottom) = (width as i32 - 1, height as i32 - 1);
        if report.absolute {
            // 0..=ABSOLUTE_MAX across: the first pixel to the last.
            self.x = (i64::from(report.x) * i64::from(right) / i64::from(ABSOLUTE_MAX)) as i32;
            self.y = (i64::from(report.y) * i64::from(bottom) / i64::from(ABSOLUTE_MAX)) as i32;
        } else {
            let (dx, dy) = self.acceleration.apply(report.x, report.y);
            self.x = self.x.saturating_add(dx).clamp(0, right);
            self.y = self.y.saturating_add(dy).clamp(0, bottom);
        }
        let pressed = report.buttons & !self.buttons;
        self.buttons = report.buttons;
        for (bit, name) in [(1, "left"), (2, "right"), (4, "middle"), (8, "side"), (16, "extra")] {
            if pressed & bit != 0 {
                println!("[display] {name} button at ({}, {})", self.x, self.y);
            }
        }
    }
}
```

`i64::from(...)` widens to 64 bits so the multiplication cannot overflow. `saturating_add` stops at the largest `i32` instead of wrapping. `clamp(0, right)` keeps the result on the screen. The `for (bit, name) in [...]` loop walks an array of pairs: each button that went down logs one line, and these lines are what the boot tests check positions by.

**The arrow** is a 12 x 19 picture in `gfx` (black outline, white inside), drawn with save-under:

`gfx/src/lib.rs:554-587`

```rust
    /// Draws it with its tip at (x, y), first saving what it covers.
    /// If it is already drawn somewhere, that is put back first.
    pub fn show(&mut self, surface: &mut Surface, x: i32, y: i32) {
        self.hide(surface);
        let scale = self.scale as usize;
        let width = POINTER_WIDTH * scale;
        let under = Rect::new(x, y, width as u32, (POINTER_HEIGHT * scale) as u32).clip(&surface.bounds());
        for row in 0..under.height as usize {
            let line = surface.row(under.x, under.y + row as i32, under.width);
            self.saved[row * width..row * width + line.len()].copy_from_slice(line);
        }
        self.saved_rect = under;
        for py in 0..POINTER_HEIGHT * scale {
            for px in 0..width {
                if let Some(edge) = arrow(px / scale, py / scale) {
                    surface.put(x + px as i32, y + py as i32, if edge { self.outline } else { self.inside });
                }
            }
        }
        self.shown = Some((x, y));
    }

    /// Puts back what it covered. Nothing if it is not drawn.
    pub fn hide(&mut self, surface: &mut Surface) {
        if self.shown.take().is_none() {
            return;
        }
        let under = self.saved_rect;
        let width = POINTER_WIDTH * self.scale as usize;
        for row in 0..under.height as usize {
            let saved = &self.saved[row * width..row * width + under.width as usize];
            surface.row(under.x, under.y + row as i32, under.width).copy_from_slice(saved);
        }
    }
```

`self.saved` is a fixed array big enough for the arrow at the largest scale. `copy_from_slice` copies one row into it. `shown.take()` returns the old value and leaves `None` behind, so `hide` restores pixels at most once.

The display keeps the save-under rule in its main loop: it hides the arrow, composes every damaged rectangle, then shows the arrow again (the loop shown in the previous section). Entry 066 points out that the borrow checker enforces the "not at the same time" half: `screen.surface()` borrows the screen mutably, so no other code can draw through it while the arrow is drawn.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the PC's mouse is driven | In `kbd`, with the keyboard (entry 066) | A separate mouse driver: two processes reading one data port, each byte going to whichever reads first |
| Who knows where the pointer is | The display | The drivers: they do not know the screen's size, and a mouse and a tablet would each keep a position of their own |
| Absolute positions | 0..32767 in the message, scaled by the display | Pixels, scaled by the driver: the driver would need the screen size and be told again when it changes |
| Drawing the arrow | Save-under, hidden around every update | Redrawing everything under it on each move; a hardware cursor: neither ramfb nor the PC's framebuffer has one |
| The message | One `POINTER` message on the display's existing channel | A channel of its own: one more handle to pass around for no gain |
| Virtio keys | Turned into PC set-1 scancodes and decoded by the PS/2 decoder | A second decoder from Linux codes: two places to keep Shift, Caps Lock and the layout right |

### See it work

`make screen64-test` and `make aarch64-screen-test` boot each machine with a screen, move the pointer to known places through QEMU's monitor (PC) or QMP (AArch64), click, and check both the log and a screenshot. Entry 066's expected output on AArch64 is `clicks: left (512, 384);right (612, 434);middle (511, 191);right (0, 0);left (1023, 767);left (783, 527)`, and `check-pointer: the arrow is at (783, 527), 114 pixels of it on the screen, and nowhere else`. Since entry 227 the test first types `display accel 0`, so that each mouse count is exactly one pixel.

By hand: `make run64`, click in QEMU's window (Ctrl+Alt+G gives the mouse back to the host), and click: the serial log shows `[display] left button at (X, Y)`.

### Read more

- [066 A screen and a pointer](../docs/journal/066-a-screen-and-a-pointer.md)

## The scroll wheel, more buttons, and pointer acceleration

### The idea

A **scroll wheel** reports clicks, not motion. By convention (Linux's) a positive value means the wheel turned away from the user: scroll up. Mice also have side buttons (back and forward).

Old PS/2 mice send three bytes per report and have no wheel. A wheel mouse switches to four-byte packets only after a "knock": three sample-rate settings in a row that no driver would choose for their own sake (200, 100, 80 asks for the IntelliMouse format, ID 3; 200, 200, 80 for the Explorer format, ID 4, with buttons 4 and 5).

**Pointer acceleration** makes a fast hand move the pointer further than its counts, and a slow hand exactly as far. A mouse reports 100 to 200 times a second, so the size of one report's motion is its speed. The X Window System's old rule: motion up to a threshold is taken as it is; motion beyond the threshold is multiplied.

### An analogy

Acceleration is like a car's gearbox in reverse: gentle pressure on the pedal moves you precisely in the car park, a hard press covers the motorway quickly. Where it breaks down: a gearbox works on time, while this rule works on each report alone, so the same reports always give the same pointer whatever the machine's load.

### How TheTaaJ does it

**The wheel (entry 152).** `kbd` knocks after resetting the mouse; a mouse that knows neither knock answers 0 and keeps sending three bytes. `input::pointer::Ps2Mouse` reads packets of the length its format says, and turns the wheel's sign round to Linux's:

`input/src/pointer.rs:136-151`

```rust
        let dx = nine(x, flags & 0x10 != 0, flags & 0x40 != 0);
        let dy = nine(y, flags & 0x20 != 0, flags & 0x80 != 0);
        // The wheel: positive towards the user on the wire, positive away
        // from the user in a Report (Linux's sign) - so negated.
        let (wheel, more) = match self.format {
            Ps2Format::Plain => (0, 0),
            Ps2Format::Wheel => (-i32::from(extra as i8), 0),
            Ps2Format::Explorer => {
                let low = (extra & 0x0F) as i8;
                let z = if low & 0x08 != 0 { low - 16 } else { low };
                let side = if extra & 0x10 != 0 { SIDE } else { 0 };
                let more = if extra & 0x20 != 0 { EXTRA } else { 0 };
                (-i32::from(z), side | more)
            }
        };
        Some(Report::Relative { dx, dy: -dy, buttons: flags & (LEFT | RIGHT | MIDDLE) | more, wheel })
```

`match self.format { ... }` chooses by the enum's variant. `extra as i8` reinterprets the byte as a signed number. The returned `Report::Relative { ... }` also carries the side buttons in the `more` bits. Note the Y axis: PS/2 counts up as positive, the screen counts down, so `dy: -dy`.

The wheel goes to the program whose window's *content is under the pointer*, not the window with the keys, so a window behind can be scrolled without clicking it first:

`user/src/bin/display.rs:1947-1958`

```rust
    /// The wheel turned (K46): told to the program whose window's content
    /// is under the pointer - not the one with the focus, as desktops do,
    /// so that a window behind can be scrolled without clicking it. The
    /// terminal, under it, has nothing to scroll yet.
    fn wheel(&mut self, x: i32, y: i32, clicks: i8) {
        if let Some((id, Part::Content)) = self.desktop.at(x, y) {
            let content = self.desktop.window(id).map(|window| window.content);
            if let (Some(client), Some(content)) = (self.client(id), content) {
                client.send(Event::Wheel { x: x - content.x, y: y - content.y, clicks });
            }
        }
    }
```

`if let Some((id, Part::Content)) = ...` matches only when the pointer is over some window's content. Positions sent to a program are in its own coordinates, so the content's corner is subtracted.

**Acceleration (entry 227)** is `input::pointer::Acceleration`:

`input/src/pointer.rs:305-353`

```rust
impl Acceleration {
    /// Levels 0 (off: every count a pixel) to MAX.
    pub const MAX: u8 = 3;
    /// What a pointer starts with.
    pub const DEFAULT: u8 = 1;
    /// The counts per report taken as they are.
    pub const THRESHOLD: i64 = 4;
    /// The factor past the threshold at each level, as a fraction over
    /// DENOMINATOR: 1, 1.5, 2, 3.
    const NUMERATORS: [i64; Acceleration::MAX as usize + 1] = [2, 3, 4, 6];
    const DENOMINATOR: i64 = 2;

    /// A pointer at `level`, clamped to 0..=MAX.
    pub fn new(level: u8) -> Self {
        Acceleration { level: level.min(Acceleration::MAX), left: (0, 0) }
    }

    pub fn level(&self) -> u8 {
        self.level
    }

    /// The level changed; the fractions kept go.
    pub fn set_level(&mut self, level: u8) {
        *self = Acceleration::new(level);
    }

    /// A relative move of (dx, dy) counts, as pixels.
    pub fn apply(&mut self, dx: i32, dy: i32) -> (i32, i32) {
        let (dx, dy) = (i64::from(dx), i64::from(dy));
        let length = isqrt(dx * dx + dy * dy);
        let numerator = Acceleration::NUMERATORS[usize::from(self.level)];
        if self.level == 0 || length <= Acceleration::THRESHOLD {
            return (dx as i32, dy as i32);
        }
        // The new length, in 1/DENOMINATOR pixels.
        let scaled = Acceleration::THRESHOLD * Acceleration::DENOMINATOR + (length - Acceleration::THRESHOLD) * numerator;
        let step = |d: i64, left: &mut i64| -> i32 {
            // d * scaled / length, in 1/DENOMINATOR pixels, plus what was
            // left; whole pixels go, the rest stays (rounded towards zero,
            // so it stays below one pixel either way).
            let total = d * scaled / length + *left;
            let whole = total / Acceleration::DENOMINATOR;
            *left = total - whole * Acceleration::DENOMINATOR;
            whole.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
        };
        let x = step(dx, &mut self.left.0);
        let y = step(dy, &mut self.left.1);
        (x, y)
    }
```

Levels 0 to 3 multiply what is past 4 counts by 1, 1.5, 2 and 3 (the numerators 2, 3, 4, 6 over a denominator of 2). The fraction of a pixel left by the division is kept in `left` for the next report, so a slow steady hand does not lose motion. `step` is a closure that takes `left` as `&mut i64`, a mutable borrow of one field. A tablet's absolute positions are never accelerated (see `Mouse::take` above: only the `else` branch calls `apply`). Level 1 is the default; `display accel LEVEL` changes it.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| PS/2 knock | Ask for ID 4, the Explorer format (entry 152) | Stop at ID 3: no side buttons; a mouse that only knows 3 still gets its wheel |
| The wheel's sign | Linux's (positive is up) | The wire's: three kinds of mouse would disagree |
| Where the wheel goes | The window under the pointer | The window with the focus: scrolling would need a click first |
| Acceleration's rule | Per report, X11's threshold and multiplier, fractions kept (entry 227) | Time-based curves: the same moves would give different positions under load, and the tests click to the pixel |
| When acceleration came | After the tests could switch it off (`display accel 0`), entry 227 | In entry 152: it was added and taken out again, because the PC's GUI test moves the mouse by exact amounts and checks exact pixels |

### See it work

In `make gui64-test` the wheel is turned up once over `counter`, and the log must say `[counter] wheel 1 at (64, 74)` (from `kernel/kernel64/scripts/gui-test.sh`). `make screen64-test` sets level 2 and moves 20 counts: 4 + 16 x 2 = 36 pixels, and the last click must be `left button at (819, 527)` (entry 227).

At TheTaaJ's shell: `display accel 3` and move the mouse fast; `display accel 0` for one pixel a count. `display accel` with a bad value prints `usage: display accel LEVEL (0, off, to 3)`.

On the host: `cd input && cargo test` (on 2026-12-07: `77 passed`, among them the PS/2 packets, the wheel formats and the acceleration).

### Read more

- [152 The scroll wheel, and two more buttons](../docs/journal/152-wheel.md)
- [227 A faster pointer, and the screen at its own size](../docs/journal/227-pointer-and-screen.md)

## A screen of many pixels

### The idea

Screens differ in **resolution** (pixels across and down) and in size. A 2560 x 1600 laptop panel at one pixel per font pixel shows an 8-pixel font far too small to read. Desktops solve this with a **scale factor**: lay everything out at a smaller logical size, then draw each logical pixel as a square of real pixels. A whole-number scale keeps every edge sharp; a fractional scale (1.5) needs fonts that can be drawn at any size.

A monitor describes itself in its **EDID** (Extended Display Identification Data), including its native size. A loader that asks for that size gets a sharp picture; one that asks for 1024 x 768 everywhere gets the monitor's own blurry scaler.

### An analogy

Scaling is like printing a pixel-art poster at double size: each square of the original becomes a 2 x 2 block of ink. It stays sharp because every block is whole. The analogy stops at fractional sizes: a poster printer can blend ink, while a 5 x 8 bitmap font cannot have a pixel and a half.

### How TheTaaJ does it

Since entry 227 the BIOS loader asks for the EDID (VBE function 4F15h), reads the native size, and takes a 32-bit mode of exactly that size if the BIOS has one; the UEFI loader does the same through the EDID protocols and GOP. Then `gui::screen` picks the scale from the size alone:

`gui/src/screen.rs:16-33`

```rust
/// The largest scale (`gfx::SCALE_MAX`: the arrow is drawn that big).
pub const MAX: u32 = 3;
/// The smallest screen doubled, and the smallest tripled.
pub const DOUBLED: (u32, u32) = (2560, 1440);
pub const TRIPLED: (u32, u32) = (5760, 3240);

/// The scale for a `width` x `height` screen: 1 to MAX.
pub fn scale(width: u32, height: u32) -> u32 {
    let at_least = |(w, h): (u32, u32)| width >= w && height >= h;
    1 + u32::from(at_least(DOUBLED)) + u32::from(at_least(TRIPLED))
}

/// The desktop's size on a `width` x `height` screen, scaled: what
/// windows are placed in and the pointer moves over.
pub fn desktop(width: u32, height: u32) -> (u32, u32) {
    let scale = scale(width, height);
    (width / scale, height / scale)
}
```

`u32::from(bool)` is 1 for true, 0 for false, so the scale is 1, 2 or 3. The display lays out the desktop at the screen's size divided by the scale, composes into a back buffer of that size, and copies it to the screen with `Surface::copy_scaled`, each pixel a square. The arrow is drawn as big (`Pointer::scaled`). Programs know nothing of it: they draw at the desktop's pixels.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Scale | A whole number, chosen from the screen's size (entry 227) | Fractional (1.5): a font pixel cannot be 1.5 pixels and stay sharp; that needs scalable fonts everywhere |
| Who scales | The display, once, when copying to the screen | Every program drawing at the screen's pixels: sharper text, but every program would have to know |
| The tests' screen | `qemu-boot.sh` gives BIOS boots a screen whose EDID says 1024x768 | Letting the tests see 1280x800 (QEMU's standard EDID): every click position in every test is worked out for 1024x768 |

### See it work

`make screen64-test` has a second boot with a screen whose EDID says 2560x1600; the log must show the loader's `framebuffer` line with `2560x1600, 32 bpp` and `[display] a screen of many pixels: the desktop is 1280x800, each of its pixels 2x2`. By hand: `make run64 RUN_SCREEN=2560x1600` (the Makefile turns this into QEMU's `-device VGA,edid=on,xres=...,yres=...`). `RUN_SCREEN=1920x1080` is taken as it is, not scaled.

### Read more

- [227 A faster pointer, and the screen at its own size](../docs/journal/227-pointer-and-screen.md)

## The display as a window server

### The idea

A **window** is a rectangle of the screen that belongs to one program. A **window server** is the process that owns the screen and shares it out: it knows where every window is, draws them, and decides where input goes. Its jobs:

- **somewhere to draw**: each program needs pixels of its own. A common design (Wayland, macOS, Windows since Vista) is that each program draws into its own buffer, and the server copies the buffers to the screen. That copying is **compositing**, and the server doing it is a **compositor**. The older X11 design instead sends drawing commands to the server.
- **somewhere for input to go**: clicks to the window under the pointer, keys to the window with the **focus** (the window the user chose to type into).
- **a stacking order**: windows overlap, so someone keeps which is on top (the **z-order**), raises the one clicked, moves a dragged one, closes one when asked.

Composing is done bottom to top: the desktop, then each window in stacking order. Doing it straight on the screen would show the desktop for a moment where a window is about to be painted: flicker. **Double buffering** avoids it: compose into a **back buffer** in memory, then copy the finished pixels to the screen in one go.

Two more terms: a **frame** (or decoration) is the border and title bar the server draws around a program's **content**. A **grab** means that after a button goes down in a window, every pointer report goes to that window until all buttons are up, even if the pointer leaves it.

### An analogy

A window server is a newspaper's layout desk. Each reporter (program) writes their article on their own sheet (the shared buffer) and shouts "page 3, second column changed" (damage). The layout editor pastes the current sheets onto a blank page in the right order (compositing into the back buffer) and only then sends the page to the press (the framebuffer). The analogy breaks in one respect: a reporter's sheet here is literally visible to the editor while being written, so a sheet half rewritten at the moment of pasting shows half old text (a torn frame), which is fixed at the next paste.

### How TheTaaJ does it

**Pixels in shared memory, never in messages.** A message on a TheTaaJ channel holds about a kilobyte; a 240 x 110 window is 105 KB. So a program opening a window creates a memory object, maps it to draw in, creates a channel, and sends `OPEN` on the server's channel (named `windows` in the registry) with two handles: its channel's other end, and a **read-only** duplicate of the memory. This is `taaj::window::Window::open_with`, in TheTaaJ's user-space runtime:

`user/src/window.rs:123-151`

```rust
    fn open_with(server: Handle, message: &[u8], request: &Open, wait: u64) -> Result<Window, WindowError> {
        // The pixels: whole pages, mapped here to draw in.
        let size = request.bytes().next_multiple_of(crate::page_size());
        let memory = crate::memory_create(size)?;
        let pixels = match crate::memory_map(memory, true) {
            Ok(pixels) => pixels.cast::<u32>(),
            Err(error) => {
                let _ = crate::close(memory);
                return Err(error.into());
            }
        };
        // From here on, a failure must undo the mapping and the memory:
        // `Window`'s Drop does, so build one now with what there is.
        let mut window = Window { channel: 0, memory, pixels, width: request.width, height: request.height, id: 0, format: Format::XRGB8888, paste: Cell::new(None), resized: Cell::new(None) };
        let (ours, theirs) = crate::channel_create()?;
        window.channel = ours;
        // The server gets a copy it can only read.
        let seen = match crate::duplicate(memory, READ | TRANSFER) {
            Ok(seen) => seen,
            Err(error) => {
                let _ = crate::close(theirs);
                return Err(error.into());
            }
        };
        if let Err(error) = crate::send(server, message, &[theirs, seen]) {
            let _ = crate::close(theirs);
            let _ = crate::close(seen);
            return Err(error.into());
        }
```

`?` after a call returns the error to the caller at once if there is one. `next_multiple_of(page_size())` rounds up to whole pages, because memory objects are made of pages. The `match ... { Ok(..) => .., Err(..) => .. }` form handles both outcomes explicitly. The comment about `Drop` refers to Rust's destructor: when a `Window` value goes out of scope, its `Drop` implementation unmaps the memory and closes the handles, so error paths cannot leak them.

The server maps the memory read-only. Because the kernel enforces rights on handles, "the server only reads" is a fact about the mapping, not a promise in the code. The worst a program can do by writing while the server reads is a torn frame:

`user/src/bin/display.rs:573-580`

```rust
    fn image(&self) -> Image<'_> {
        // SAFETY: mapped read-only in `open`, at least width x height
        // pixels (its size was checked), until `close` unmaps it. The
        // program may write while this reads: the worst is a torn frame,
        // drawn right at the next damage - never memory outside it.
        let pixels = unsafe { core::slice::from_raw_parts(self.pixels, self.width as usize * self.height as usize) };
        Image::new(pixels, self.width, self.height, self.width as usize).expect("exactly width x height")
    }
```

After that, everything travels on the window's own channel (`gui::protocol`): the server sends `OPENED` (the window's number and the screen's pixel format, so programs draw in it and no conversion is needed), `POINTER`, `KEY`, `FOCUS`, `CLOSE` and more; the program sends `DAMAGE x, y, w, h`, `TITLE`, and the answers described later. The protocol's own picture:

`gui/src/protocol.rs:14-32`

```rust
//! ```text
//!   program                                server
//!      │── OPEN (on "windows") ──────────────▶│
//!      │◀──────────── OPENED id, format ───────│   or REFUSED, why
//!      │   draws into the memory               │
//!      │── DAMAGE x, y, w, h ────────────────▶│   copies that part to the screen
//!      │◀──────── POINTER x, y, buttons ───────│   a click in the window
//!      │◀──────── KEY bytes ───────────────────│   typed while it has the focus
//!      │◀──────── FOCUS yes/no ────────────────│
//!      │◀──────── CLOSE ───────────────────────│   its close box was clicked
//!      │◀──────── COPY ────────────────────────│   the user pressed Ctrl+Shift+C
//!      │── COPIED length, + memory ──────────▶│   what is selected, if anything
//!      │◀──────── CUT ─────────────────────────│   Ctrl+Shift+X: as COPY, and the
//!      │── COPIED length, + memory ──────────▶│   program takes the selection out
//!      │◀──────── PASTE length, + memory ──────│   the user pressed Ctrl+Shift+V
//!      │◀──────── RESIZE width, height ────────│   its corner was dragged (K40)
//!      │── RESIZED width, height, + memory ──▶│   drawn at that size, or near it
//!      │── (closes its end) ─────────────────▶│   the window goes
//! ```
```

**A window closes when its channel closes.** If a program crashes, the kernel closes its handles, the server sees the peer closed, and the window goes. No dead window can stay on the screen. `CLOSE` from the server is only a request, so an editor with unsaved work can ask first.

**Windows, frames and parts.** The bookkeeping is `gui::desktop::Desktop`: windows in stacking order (at most `WINDOWS_MAX`, 32 since desktop-3), the focus, and the pointer's state. No pixels and no channels, so it is tested on the host. Each window is its content inside a frame (a 1-pixel border, a 22-pixel title bar). Which part the pointer is on decides what a press does:

(`hidden()` since desktop-4's virtual desktops: minimised, or on another desktop.)

`gui/src/desktop.rs:422-444`

```rust
    /// Which part of the window (x, y) is on, if any - none of a
    /// minimised one.
    pub fn part(&self, x: i32, y: i32) -> Option<Part> {
        if self.hidden() {
            None
        } else if self.minimise_box().is_some_and(|minimise| minimise.contains(x, y)) {
            Some(Part::Minimise)
        } else if self.maximise_box().is_some_and(|maximise| maximise.contains(x, y)) {
            Some(Part::Maximise)
        } else if self.grip().is_some_and(|grip| grip.contains(x, y)) {
            Some(Part::Grip)
        } else if self.close_box().is_some_and(|close| close.contains(x, y)) {
            Some(Part::Close)
        } else if self.title_bar().contains(x, y) {
            Some(Part::Title)
        } else if self.content.contains(x, y) {
            Some(Part::Content)
        } else if self.frame().contains(x, y) {
            Some(Part::Border)
        } else {
            None
        }
    }
```

The order of the `if`s matters: the small boxes are tested before the title bar that contains them.

**Composing.** When something changes, only the damaged rectangle is composed, bottom to top, into the back buffer, through a `region` so nothing outside the rectangle can be touched. One shortcut: if the top window that reaches into the rectangle covers all of it with its content, only that window's pixels are copied (the common case: the terminal scrolling).

`user/src/bin/display.rs:1554-1654`

```rust
    fn compose(&mut self, rect: Rect) {
        let area = rect.clip(&self.desktop.screen());
        if area.is_empty() {
            return;
        }
        let focus = self.desktop.focus();
        // The top window that reaches into the area: if its content
        // covers all of it, nothing else can show there - copy just that.
        // Not where something lies over the windows: the menu, the
        // notifications (K119, K126).
        let over = (self.desktop.menu_open() && !self.desktop.menu_area().clip(&area).is_empty())
            || (!self.notices.is_empty() && !self.notice_area().clip(&area).is_empty());
        let top = self.desktop.stack().rev().find(|window| !window.minimised && !window.frame().clip(&area).is_empty()).copied().filter(|_| !over);
        // ...
        {
            let Server { back, backdrop, theme, desktop, clients, notices, glyphs, format, clock_minute, .. } = self;
            let mut back = back.surface();
            let (mut region, area) = back.region(area);
            let content_of = |id: Id| content(clients, id);
            match top {
                // (Not where its grip is drawn over the content, K40.)
                Some(window) if window.content.clip(&area) == area && window.grip().is_none_or(|grip| grip.clip(&area).is_empty()) => {
                    if let Some(image) = content_of(window.id) {
                        region.copy(&image, image.bounds(), window.content.x - area.x, window.content.y - area.y);
                    }
                }
                _ => {
                    backdrop.draw(&mut region, area);
                    // ...
                    for window in desktop.stack() {
                        // Put away (K40): not drawn.
                        if window.minimised || window.frame().clip(&area).is_empty() {
                            continue;
                        }
                        draw_frame(&mut region, window, focus == Some(window.id), theme, -area.x, -area.y);
                        if let Some(image) = content_of(window.id) {
                            region.copy(&image, image.bounds(), window.content.x - area.x, window.content.y - area.y);
                        }
                        draw_grip(&mut region, window, theme, -area.x, -area.y);
                    }
                // ...
                }
            }
        }
        // The magnifier (K127) shows the screen another way: from the
        // whole of `back`, after (`present_zoomed`).
        if self.zoom > 1 {
            return;
        }
        // To the screen: as it is, or each pixel a square (K124).
        let back = self.back.image();
        let scale = self.screen.scale;
        self.screen.surface().copy_scaled(&back, area, scale);
        self.screen.touch(Rect::new(area.x * scale as i32, area.y * scale as i32, area.width * scale, area.height * scale));
    }
```

`let Server { back, backdrop, ... , .. } = self;` is **destructuring**: it borrows several fields of `self` separately, so that `back` can be borrowed mutably while `desktop` and `clients` are read. Borrowing `self` as a whole would not allow that. `content_of` is a closure that captures `clients`. The arrow is not in the back buffer: it is lifted off the framebuffer before copying and put back after.

```
 compose(rect):                       back buffer (desktop-sized)        framebuffer
   desktop gradient + band  ──┐       ┌──────────────────────────┐
   task bar                   │       │ ▓▓ band ▓▓  [term][counter]│      copy rect
   window 1 frame + content   ├─────▶ │   ┌term────────┐          │ ───────────────▶ screen
   window 2 frame + content   │       │   │      ┌counter┐        │   (scaled if
   clock, menu, notifications ┘       │   └──────│       │        │    the screen is)
                                      └──────────────────────────┘
```

**What a frame costs (gui-fast-1).** The work a frame does is kept to what changed, as in other compositors:

- **The desk is pixels, made once.** The generated wallpaper is a gradient with two glows and a dither. It was worked out pixel by pixel in every composition (about 5 ns a pixel, 10 ms of a 14 ms whole 1920 x 1080 frame). Now `Backdrop` draws it, or the user's picture, once into its own memory (`desk`) and copies rows from there. It is made again when the picture, the theme or the desk's size changes.
- **The top window's shortcut covers its grip too.** A terminal's last line lies under its resize grip, so it was composed from the desk up. Now the content is copied and the grip drawn over it, as the full composition draws it.
- **Shadows** are mixed a row at a time (`Surface::shade`), not one pixel at a time through `get`, `mix` and `put`.
- **Translucent windows** are blended eight pixels at a time with AVX2 where the CPU has it (a runtime CPUID and XGETBV check), else four with SSE2 or NEON. Every way gives the same bits (`mix_bytes`).
- **The terminal keeps its cells.** A cell of the bitmap font, with no cursor in it, is drawn once for its character, look and colours, then copied (`gui::cells`). The TrueType glyphs were already kept. Finding one now takes one look (`Glyphs::places`), not a search through up to 512.
- **The editor scrolls by moving pixels.** When its view moves, the rows' pixels move as far as the text did and only the rows that differ are drawn. It tells them apart by a fingerprint of each row, as the terminal does (`edit`'s `print`, `scroll_rows`). A key that changes nothing, such as a key's code told before its bytes or a key let go, sends no damage.
- **A first frame in the right theme.** The display tells a new window high contrast, the light theme and subpixel text right after `Opened`. `taaj::app` now reads those before the program draws (`App::settled`, looking for about 0.3 ms), so the first frame is not drawn dark and then again.

Already there: damage per window and for the screen; one composition a tick for what windows drew (display-frame-1); frame requests answered once a frame (window-frames-1); a virtio GPU sent only the damaged rectangles (gpu-2).

`display bench frames` watches the frames: each drawn batch timed from its damage taken to the screen flushed. On a second `display bench frames` it says the median, the 99th percentile and how many took longer than a 60 Hz frame. While it watches, each new window is timed to its program's first frame on the screen, and also from the menu's start if the menu started it. `display keys N` also times keys sent to a program's window, up to that window's next frame on the screen. `make guibench64-test` runs these: a terminal scrolling 20,000 lines, an editor paged, typed into and scrolled, and calc started from the menu.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| A window's pixels | Memory the program creates and shares read-only; DAMAGE says what changed (entry 067) | Pixels in messages: hundreds of kernel copies per frame. Drawing commands sent to the server (as X11 does): a big protocol, and every new kind of drawing a change to the server |
| Composing | Into a back buffer, then one copy to the screen | Straight onto the screen: the desktop flickers through where windows are being drawn |
| Closing | The close box asks; closing the channel closes | The server closing on a click: a program with unsaved work could not ask first. A CLOSE message from the program: a crashed program could not send it |
| Pixel format | The screen's, told in OPENED | A fixed format converted by the server: a conversion per pixel per frame |
| Focus | Click to focus | Focus follows the mouse: the rest of a word goes elsewhere when the mouse is nudged |
| A press that leaves its window | Still its window's until all buttons are up (a grab) | To whatever is under the pointer: dragging a scroll bar would stop when the pointer leaves by a pixel |
| Moves with no button held (desktop-11) | Only to a window that asked (`Request::Motion`), over its content, the last of a frame | To every window under the pointer: a message for every pixel crossed, to programs that ignore them; every move, uncoalesced: a fast mouse floods a busy program's channel |
| How many windows | 8 | More: the server waits on every window's channel at once, and the kernel's limit is 32 handles per wait |
| The terminal | First a window drawn by the server from its own grid (entry 067); since entry 175 a program of its own, `term` | Kept in the server: a bug in the console would take the whole screen down |

### See it work

`make gui64-test` (PC) and `make aarch64-gui-test` (AArch64) drive a whole session through QEMU's monitor or QMP and check the log and screenshots. Lines the test requires (from `gui-test.sh`): `[display] window 2 "counter" opened, 240x110 at (200, 150)`, `[display] focus: window 2 "counter"`, `[display] left button at (265, 247)`, `[counter] clicks: 1`, `[display] window 1 moved to (519, 330)`, `[display] window 2: its program is asked to close it`, `[counter] closed by its close box`, `[display] window 2 closed`.

By hand, in `make run64`: type `counter &`. A small window opens with the focus; click `+1`; type `+` (it counts: keys go to the window with the focus); click the terminal to give it the focus back; drag a window by its title bar; click counter's close box.

On the host: `cd gui && cargo test` runs the protocol, the desktop's rules and the toolkit.

### Read more

- [067 Windows](../docs/journal/067-windows.md)
- [175 The terminal, a program of its own](../docs/journal/175-display-split.md)

## The window manager as its own program

### The idea

The **window manager** is the policy part of a window system: where a new window opens, what a click on a title bar means, what keys move windows. X11 has always run it as a separate client; Wayland compositors usually build it in. Separating it means a bug in policy cannot take down the drawing, and one manager can be swapped for another. The cost is a conversation between processes for every pointer report that might move a window.

### An analogy

The window server is the stage crew, the window manager the director. The crew moves the scenery; the director says where it goes. If the director faints, the play pauses, the scenery stays where it is, and a new director is told where everything stands. The analogy fails on timing: a real director can afford to think, while every pointer move here crosses two processes and must still feel instant.

### How TheTaaJ does it

Entry 210 split the decisions out. `gui::desktop::Desktop` already made every decision as pure logic, so there are now two copies of it: the manager's decides, the server's is a copy it draws. The protocol between them is `gui::wm`: the server sends `Report`s (a window `Opened`, `Existing`, `Closed`, `Focused`, `Sized`; the `Pointer`; a `Reset`; a `Shortcut` key) and the manager answers `Decision`s (`Place`, `Raise`, `Focus`, `Deliver`, `Close`, `Moved`, `Minimise`, `Restore`, `Resize`, `Menu`, `Launch`, `KeyMode`). The manager finds its decisions by running `Desktop::pointer` and comparing the stack before and after:

`gui/src/wm.rs:266-295`

```rust
            Report::Pointer { x, y, buttons } => {
                let before = self.layout();
                let response = self.desktop.pointer(x, y, buttons);
                let after = self.layout();
                // ...
                // Raised: the top is another window.
                if let (Some(&(top, ..)), Some(&(was, ..))) = (after.last(), before.last()) {
                    if top != was {
                        decisions.push(Decision::Raise { id: top });
                    }
                }
                // Moved: a frame somewhere else.
                for &(id, x, y) in &after {
                    if before.iter().any(|&(old, ox, oy)| old == id && (ox, oy) != (x, y)) {
                        decisions.push(Decision::Place { id, x, y });
                    }
                }
                if let Some((_, to)) = response.focus {
                    decisions.push(Decision::Focus { id: to });
                }
                if let Some((id, x, y, buttons)) = response.deliver {
                    decisions.push(Decision::Deliver { id, x, y, buttons });
                }
```

`Vec<Decision>` is a growable list of decisions; `decisions.push(...)` appends. `if let (Some(&(top, ..)), Some(&(was, ..))) = ...` matches two options at once and takes only the first field of each tuple (`..` ignores the rest).

The program `wm` is that `Manager` plus two channels:

`user/src/bin/wm.rs:52-83`

```rust
fn main() -> i64 {
    let (Some(reports), Some(decisions)) = (taaj::startup_handle(0), taaj::startup_handle(1)) else {
        println!("[wm] started without its handles");
        return 1;
    };
    println!("[wm] window manager ready (process {}): asking the window server for its windows", taaj::process_id());
    if !decide(decisions, Decision::Hello) {
        return 2;
    }
    let mut manager = Manager::new();
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    loop {
        let n = match taaj::receive(reports, &mut message, &mut []) {
            Ok((n, _)) => n,
            Err(_) => return 3,
        };
        let Some(report) = Report::decode(&message[..n]) else { continue };
        match report {
            Report::Reset { width, height, .. } => println!("[wm] the screen is {width}x{height}"),
            Report::Crash => {
                println!("[wm] asked to crash");
                panic!("the window manager was asked to crash (a test)");
            }
            _ => {}
        }
        for decision in manager.report(report) {
            if !decide(decisions, decision) {
                return 4;
            }
        }
    }
}
```

`panic!` on `Report::Crash` exists for the test: it makes the manager crash on request. init restarts it; the new manager says `Hello`, and the server tells it the screen as it is. Windows already on the screen come as `Existing`, which the manager takes as they are without deciding anything (when they came as `Opened`, a restarted manager moved the focus to each in turn: entry 210's bug 1):

`user/src/bin/display.rs:1403-1432`

```rust
    fn decided(&mut self, decision: Decision) {
        let response = match decision {
            // A new manager: told the screen as it is - its size, every
            // window bottom first, where it is, and the focus.
            Decision::Hello => {
                let screen = self.desktop.screen();
                self.tell_wm(WmReport::Reset { width: screen.width, height: screen.height, cascaded: self.desktop.cascaded(), menu: LAUNCHERS.len() as u8 });
                let mut windows = [None; WINDOWS_MAX];
                for (slot, window) in windows.iter_mut().zip(self.desktop.stack()) {
                    let frame = window.frame();
                    *slot = Some(WmReport::Existing {
                        id: window.id,
                        width: window.content.width,
                        height: window.content.height,
                        closable: window.closable,
                        x: frame.x,
                        y: frame.y,
                        minimised: window.minimised,
                    });
                }
                let count = windows.iter().flatten().count();
                for report in windows.into_iter().flatten() {
                    self.tell_wm(report);
                }
                if let Some(id) = self.desktop.focus() {
                    self.tell_wm(WmReport::Focused { id });
                }
                println!("[display] a window manager said hello: told it {count} windows");
                return;
            }
```

The server still shows a new window at once, on top with the focus, where the manager will put it (both run the same `Desktop`, so they agree), and applies the manager's word when it comes. Reports the manager has no room for are held in order (`Held<64, 32>`, see "Keys held, not dropped"), so a button press is not lost among moves.

```
  mouse ─POINTER─▶ display ──Report::Pointer──▶ wm (Manager: Desktop::pointer)
                    ▲  draws the arrow at once        │
                    └──────Decision::Place/Raise/Focus/Deliver/...──┘
                       applied on display's own Desktop, then composed
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where policy lives | `wm`, a program of its own (entry 210) | In the server (entry 067's choice, to avoid a three-way conversation per move): a mistake in policy, where most desktop changes come, cost the whole screen |
| Keeping both in step | Two copies of the same `Desktop`; the server's applies the manager's decisions | A server that asks the manager for everything: a new window would wait for a round trip before it showed |
| A restarted manager | Told the screen as it is (`Reset`, `Existing`, `Focused`), and the cascade's count | Starting from nothing: it put new windows where the old manager had already put one (entry 220's bug 1) |
| A hung manager | Not detected; it is watched by its ending only (entry 210, "still missing") | (Not built) |

### See it work

In `make gui64-test` the test types `display crash wm`; the log must then say `[wm] asked to crash`, `[init] wm ended with code ... - restarting it`, `[display] a window manager said hello: told it 2 windows`, and the following drag is the new manager's: `[display] window 1 moved to (519, 330)`. The test also fails if the focus moves between the hello and the drag. By hand: `counter &`, drag it; `display crash wm`; a second later windows can be dragged again.

On the host: `cd gui && cargo test` covers `gui::wm` (a new window placed and focused, a press raising and focusing, a new manager told the screen and deciding nothing).

### Read more

- [210 The window manager, a program of its own](../docs/journal/210-window-manager.md)

## Minimise, a task bar, resize by corner, and windows moved by keys

### The idea

Desktops give several ways to arrange windows:

- **minimise** hides a window without closing it; a **task bar** lists every window, so a hidden one can be brought back;
- **resize** changes a window's size. Since the program draws the content, it must be asked to draw at the new size; until it answers, the server shows the old pixels;
- **maximise** makes a window fill the screen and puts it back on a second press;
- **keyboard alternatives** for all of it, for people who cannot use a pointer.

Resizing is the subtle one. If the server stretched the old pixels, text would blur. If it showed the new buffer before the program finished drawing, half a frame would show. So the program makes new pixels, draws, and only then hands them over.

### An analogy

Resizing is like asking a painter for the same picture on a bigger canvas: the gallery keeps the old painting on the wall until the new one is finished and delivered, then swaps them. It is not like a photocopier enlarging the old one. The analogy breaks for the terminal: it repaints on a canvas of whole character cells, so it may deliver a canvas a little smaller than asked.

### How TheTaaJ does it

**Minimise and the task bar (entry 213).** A minimised window is not drawn and not under the pointer (`part` returns `None` for it, as seen above). The task bar sits in the band at the top of the screen, a button for every window in the order they opened. A press on a button follows three rules:

`gui/src/desktop.rs:1151-1166`

```rust
        // The task bar (K40), in the band, which no window covers (K125).
        if pressed & LEFT != 0 && self.at(x, y).is_none() {
            let task = self.tasks().find(|(_, button)| button.contains(x, y)).map(|(id, _)| id);
            if let Some(id) = task {
                let window = *self.window(id).expect("a task is a window");
                if window.minimised {
                    return self.restore(id);
                }
                if self.focus == Some(id) && self.top_shown() == Some(id) {
                    return self.minimise(id);
                }
                self.raise(id, &mut response);
                self.give_focus(id, &mut response);
                return response;
            }
        }
```

A minimised window comes back on top with the focus; the window on top with the focus is put away; any other is raised and focused.

**Resize by the corner (entry 220).** The grip is a 12-pixel square in the content's bottom-right corner. A press there and a release elsewhere produce `Response::resize` with the new size, kept between 64 x 32 and the screen. Nothing changes yet. The manager decides `Resize`; the server sends the program `Event::Resize`; the program answers `Request::Resized` with new memory; only then does the window take the size (`Desktop::set_size`). In the program, `Window::resize` makes the new pixels; the next `damage` hands them over first:

`user/src/window.rs:208-244`

```rust
    /// Makes the window `width` x `height` (K40), as asked by
    /// `Event::Resize` - or near it, as suits the program: new pixels,
    /// blank, to draw on (`surface`). The server goes on showing the old
    /// ones until the next `damage`, which hands the new ones over first
    /// - so nothing half drawn is ever seen. Each side at least 1, at
    /// most SIZE_MAX.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), WindowError> {
        // ...
        // The old pixels: the server has its own handle to them, and shows
        // them until it has the new.
        let _ = crate::memory_unmap(self.pixels.cast());
        let _ = crate::close(self.memory);
        if let Some(earlier) = self.resized.replace(Some(seen)) {
            let _ = crate::close(earlier);
        }
        (self.memory, self.pixels, self.width, self.height) = (memory, pixels, width, height);
        Ok(())
    }
```

`(self.memory, self.pixels, self.width, self.height) = (memory, pixels, width, height);` assigns four fields at once from a tuple. `self.resized.replace(Some(seen))` puts the new read-only handle in a `Cell` (a container whose content can be swapped through a shared reference) and returns the old one, which is closed. `counter` lays itself out again; the terminal takes as many whole cells as fit and resizes its grid. The server accepts a `Resized` only when it asked, and only with memory big enough (`Server::resized`). The editor does not resize yet: it logs `resizing is not done here yet: the window keeps its size`.

**Maximise (entry 229)** is a third box between minimise and close. The manager moves the window to the panel's foot at the left edge and asks the program for the size of the screen below; a second press puts back its corner and size (`Desktop::toggle_maximise`).

**Moving and resizing by keys (entry 239).** Alt+F7 starts moving the window with the keys, Alt+F8 resizing it. The manager keeps the mode (`KeyMode`: which window, which way, where it began) and tells the server `KeyMode { on: true }`; while it is on, the server gives the manager the arrows, Enter, keypad Enter and Escape, and no other key reaches a window. Each arrow is a 16-pixel step. Ending the mode:

`gui/src/wm.rs:466-486`

```rust
            Shortcut::EndKeys(done) => {
                let Some(mode) = self.keys.take() else { return };
                decisions.push(Decision::KeyMode { on: false });
                if self.desktop.window(mode.id).is_none() {
                    return;
                }
                match (done, mode.resizing) {
                    (true, true) if mode.to != (mode.width, mode.height) => decisions.push(Decision::Resize { id: mode.id, width: mode.to.0, height: mode.to.1 }),
                    (true, false) => {
                        if let Some(frame) = self.desktop.window(mode.id).map(|w| w.frame()) {
                            decisions.push(Decision::Moved { id: mode.id, x: frame.x, y: frame.y });
                        }
                    }
                    // Escape: put back where it was.
                    (false, false) => {
                        self.desktop.place(mode.id, mode.x, mode.y);
                        decisions.push(Decision::Place { id: mode.id, x: mode.x, y: mode.y });
                    }
                    _ => {}
                }
            }
```

Enter moves for good or asks for the new size; Escape puts the window back. A `match` on a tuple `(done, mode.resizing)` handles the four cases; the guard `if mode.to != (mode.width, mode.height)` skips a resize to the same size.

**Snapping and virtual desktops** (desktop-4, K233). A title-bar drag let go with the pointer at the screen's left or right edge (within 8 pixels) fills that half below the panel, or a quarter at the edge's top or bottom quarter; let go in the panel itself, the window is maximised. Its place and size before are kept, as a maximised window's are, so its maximise box puts it back. There are four **virtual desktops** (separate sets of windows, one shown at a time): every window is on one (`Window::desk`), and those on the others are `away`, which `Window::hidden()` treats as minimised - not drawn, not under the pointer, not on the task bar, not in Alt+Tab's round. Ctrl+Alt+Left and Right switch, round; with Shift the window with the focus goes along. The window manager decides (`Shortcut::Desk`, `Decision::Desk`, `Decision::SendToDesk`); a desktop with no windows leaves the focus with none, and the program that had it is told (`Response::blurred`).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who resizes | The program, asked by `Event::Resize`, answering with new memory (entry 220) | The server scaling old pixels: blurred text. Showing the new memory at once: half-drawn frames |
| A program that does not answer | Keeps its size | Forcing it: a program that cannot lay itself out again would draw garbage |
| Feedback during the drag | None: the window changes when the button is let go (entry 220, "still missing") | An outline while dragging: not built |
| Keys while moving by keys | The arrows, Enter and Escape go to the manager, nothing else reaches a window (entry 239) | Passing other keys on: a key typed by mistake would land in a window being moved |
| Ending a move by key | Enter and keypad Enter | Enter only: the boot test's scripts count every Enter as a shell line, so the test ends moves with keypad Enter (entry 239, bug 3) |

### See it work

In `make gui64-test`, counter's minimise box at (394, 162) and its task bar button at (585, 32) must give `[display] window 2 minimised` then `[display] window 2 restored`; counter's grip dragged 60 right and 40 down must give `[display] window 2: its program is asked to draw at 300x150`, `[counter] resized to 300x150` and `[display] window 2 resized to 300x150`; a second terminal's grip makes it 39 x 15 cells: `[term] window N: now 39x15`. By keys: `[display] key for the window manager: KeyMove` and `[display] moving or resizing by keys: arrows, Enter, Escape` (entry 239's testing note).

By hand in `make run64` (from `docs/using-taaj.md`): drag a window's bottom-right corner; a terminal then has more or fewer rows and columns, and `stty size` says how many. Alt+F7 then the arrows then Enter moves the window with the keys.

### Read more

- [213 Minimise, and a task bar](../docs/journal/213-minimise-task-bar.md)
- [220 Windows resized by their corner](../docs/journal/220-resize.md)
- [239 Windows moved by keys, a menu bar and a tree, dialogs that ask, icons](../docs/journal/239-keys-and-toolkit.md)

## The panel, notifications and keys the system keeps

### The idea

A **panel** is the strip of the screen the system keeps for itself: a menu to start programs, the task bar, a clock. If windows could cover or draw over it, a program could fake it.

A **notification** is a short message shown for a few seconds over everything, without taking the keyboard.

A **trusted path** is a way for the user to reach the real system that no program can intercept or imitate. The classic example is Windows NT's Ctrl+Alt+Delete: because the keyboard's path to programs never carries that combination, pressing it always brings up the genuine login or lock screen, even if a program is showing a fake one. A **screen lock** behind it hides everything until a secret is typed. The secret should never be stored as itself, only as a **salted hash**: a one-way function (here SHA-256) of a random **salt** followed by the secret, so the stored value cannot be turned back into the passphrase.

### An analogy

The trusted path is the emergency button in a lift: whatever the display panel says, pressing it always rings the real control room. A fake panel stuck over the buttons cannot change where the wire goes. Where it stops: a lift's wire is physical, while here the guarantee rests on one program (`display`) checking the keys before any window sees them.

### How TheTaaJ does it

**The panel (entry 229)** is the band at the top: the menu under the system's name, the task bar, and the clock (hours and minutes in UTC; the display does not use libc's time zones). No window goes above the task bar's foot: `Desktop::move_window` clamps every drag and placement below `panel_foot()`, so what is drawn there is always the system's. The menu's entries are `terminal`, `counter`, `calc`, `fileman` and `settings`. The display cannot start programs (only a shell may), so it asks the first terminal with `Event::Launch`, and the terminal passes it to its shell, which runs it as if typed.

**Notifications.** A program sends `NOTIFY` and a line of UTF-8 on the windows channel, with or without a window of its own; the `notify` program does just that. The display shows each for five seconds (`NOTICE_TICKS`, 500 ticks), at most three, the oldest going first:

`user/src/bin/display.rs:1397-1409`

```rust
    /// A notification (K126): shown at the top right, over everything,
    /// for NOTICE_TICKS - the oldest goes if there are NOTICES already.
    fn notice(&mut self, message: &[u8]) {
        let Some(notice) = Notice::decode(message) else { return };
        if self.notices.len() == NOTICES {
            self.notices.remove(0);
        }
        self.notices.push((String::from(notice.text), taaj::ticks() + NOTICE_TICKS));
        println!("[display] notification: {}", notice.text);
        self.say(&format!("Notification: {}", notice.text));
        let area = self.notice_area();
        self.damage.add(area);
    }
```

A window can ask for attention (`Request::Attention`): its task bar button gets a red foot until it has the focus. It does not take the focus.

**The system's keys.** Every key goes through the display's `press` (next sections), which first asks `system_key` whether the key is the system's. If it is, no window hears it, neither its down nor its up:

`user/src/bin/display.rs:765-837`

```rust
    fn system_key(&mut self, code: u16, down: bool, repeat: bool, bytes: Option<&[u8]>) -> bool {
        use gui::protocol::{ALT, CONTROL};
        let pressed = down && !repeat;
        let held = |bits: u8| self.modifiers & (CONTROL | ALT) == bits;
        // Ctrl+Alt+Delete: always the system's, whatever has the focus.
        if pressed && held(CONTROL | ALT) && code == KEY_DELETE {
            println!("[display] Ctrl+Alt+Delete: the system's own screen");
            let outcome = self.trusted.attention();
            self.trusted_said(outcome);
            return true;
        }
        // ...
        if self.trusted.active() {
            // Its keys: a key's one byte (an arrow's three are not one).
            if let (true, Some(&[byte])) = (down, bytes) {
                let outcome = self.trusted.key(byte);
                self.trusted_said(outcome);
            }
            return true;
        }
        if pressed && held(CONTROL | ALT) && code == KEY_L {
            let outcome = self.trusted.lock_now();
            self.trusted_said(outcome);
            return true;
        }
        // ...
        let shortcut = match code {
            KEY_TAB if held(ALT) => Some(Shortcut::Cycle),
            KEY_F7 if held(ALT) => Some(Shortcut::KeyMove),
            KEY_F8 if held(ALT) => Some(Shortcut::KeyResize),
            KEY_F4 if held(ALT) => Some(Shortcut::Close),
            KEY_F9 if held(ALT) => Some(Shortcut::Minimise),
            KEY_F10 if held(ALT) => Some(Shortcut::Maximise),
            KEY_ESCAPE if held(CONTROL) => Some(Shortcut::Menu),
            2..=10 if self.desktop.menu_open() => Some(Shortcut::Choose((code - 2) as u8)),
            KEY_ESCAPE if self.desktop.menu_open() => Some(Shortcut::Dismiss),
            _ => None,
        };
        match shortcut {
            Some(shortcut) => {
                if pressed {
                    println!("[display] key for the window manager: {shortcut:?}");
                    self.tell_wm(WmReport::Shortcut(shortcut));
                }
                true
            }
            // The menu open: no other key reaches a window.
            None => self.desktop.menu_open() && down,
        }
```

`let held = |bits: u8| ...` is a closure that compares the modifiers held with the bits given. `if let (true, Some(&[byte])) = (down, bytes)` matches only a key going down whose bytes are exactly one byte (a slice pattern `&[byte]`). The shortcut keys become `Report::Shortcut` messages for the window manager, which decides what they do, as it decides for the pointer.

**The lock** is `gui::trusted::Trusted`, pure logic tested on the host. L on the system's screen locks; the first time, a passphrase is chosen and typed twice. Only its salted hash is kept:

`gui/src/trusted.rs:175-214`

```rust
    fn enter(&mut self) -> Outcome {
        let typed = core::mem::take(&mut self.typed);
        let hashed = self.salted(&typed);
        match self.screen {
            Screen::Choosing { again: false } if typed.is_empty() => Outcome::Changed,
            Screen::Choosing { again: false } => {
                self.first = Some(hashed);
                self.screen = Screen::Choosing { again: true };
                Outcome::Changed
            }
            Screen::Choosing { again: true } => {
                if self.first.take() == Some(hashed) {
                    self.lock = Some(hashed);
                    self.screen = Screen::Locked;
                    Outcome::Set
                } else {
                    self.screen = Screen::Choosing { again: false };
                    Outcome::Mismatch
                }
            }
            Screen::Locked => {
                if self.lock == Some(hashed) {
                    self.screen = Screen::None;
                    self.wrong = 0;
                    Outcome::Unlocked
                } else {
                    self.wrong += 1;
                    Outcome::Wrong
                }
            }
            Screen::None | Screen::Menu => Outcome::Nothing,
        }
    }

    fn salted(&self, passphrase: &[u8]) -> [u8; 32] {
        let mut input = Vec::with_capacity(16 + passphrase.len());
        input.extend_from_slice(&self.salt);
        input.extend_from_slice(passphrase);
        (self.hash)(&input)
    }
```

`core::mem::take(&mut self.typed)` moves the typed bytes out and leaves an empty `Vec` behind. The hash function is passed in (`hash: fn(&[u8]) -> [u8; 32]`, a plain function pointer): SHA-256 from TheTaaJ's `crypto` crate in the display, a simple stand-in in the host tests. The salt is the two clocks when the display started. While the system's screen is up, the server composes only it (`compose_trusted`): no window shows through, every key goes to it, the pointer to nobody.

**The user's password, limits, full screen (k125-lock-1).** Once someone logs in at the console, the log-in gives the display a *checker* channel (CHECKER on `windows.sessions`, the log-in's own door): Enter at the lock sends what was typed there, the log-in checks it with the same `users::Logins` as its own prompt - Argon2id, and its per-name waits - and answers right or wrong; the display keeps no hash of it, and refuses to ask at all while a wait after a wrong guess is on. Super+L locks too, and so do idle time and the machine going to sleep. To tell programs apart, init's shell makes each program it starts its own "windows" channel - a *door*, registered with the display (PROGRAM) with its manifest's permissions - and the display counts the windows opened through each: at most `desktop.window-limit` (16; a guarded setting). A window covers the whole screen only by the user's Super+F or, asked by its program, if its signed manifest says `fullscreen`; a notice says how to leave, and Super+F and Ctrl+Alt+Delete always do (`gui::limits`).

What was not built in entry 284: a lock tied to user accounts waited for the services lane's users and passwords; a limit on how many windows one program opens needed to tell programs apart, which the shared `windows` channel cannot (both built in k125-lock-1, above). Entry 284 also records that job control (Ctrl+Z, `fg`, `bg`) waited for `exec` and termios work in the shell lane ([chapter 11](11-shell-terminal-and-tools.md)).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The panel | Windows kept below its foot, so it cannot be covered (entry 229) | Windows allowed over it: a program could draw a fake panel |
| Starting programs from the menu | The display asks the first terminal's shell (`Event::Launch`) | The display starting programs: only a shell may |
| Ctrl+Alt+Delete | Kept by the display, never told to any window (entry 229) | Passed on like other keys: a program could catch it and show a fake lock screen |
| The passphrase | A salted SHA-256, never the passphrase itself | Storing it: anyone reading the display's memory would learn it |
| The lock's password (k125-lock-1) | The session's user's, checked by the log-in over a channel only it was given; its waits | The display holding a hash: a second copy of every password, and a second rate limit to keep in step. keyd's Session: it opens a ring channel, and makes a ring on a first log-in |
| Limits per program (k125-lock-1) | A channel per program, made by init's shell, counted by the display | Counting by title or a name in the request: the program's own word |
| Full screen (k125-lock-1) | The user's Super+F, or a signed manifest's `fullscreen`; announced; always left by the system's keys | Any program asking: a fake lock or log-in screen over everything |
| A program opening a file through the desk (files-launch-1) | A signed manifest's `opens` (Files'), from the focused window, four a second at most; the shell starts the opener with the opener's own rights | Any client: windows and programs started without the user, or the asker starting a program with its own rights (Files had started it with no names at all) |
| The clock | UTC | Local time: time zones are libc's, and the display is not a libc program |
| Notifications' fonts | The built-in ones only (entry 243) | The disk's fonts: the display would have to wait for the file service while it draws |
| Searching the menu (desktop-12) | In the display: the rows show what was found, and a row goes back to its program there | In the window manager: it would need the program names and the typed letters, and the display already has both. Rows changing size or number: the manager decides clicks by row, so the rows stay as they are |
| Searching files (search-1) | A program of its own, listing the disk once at its start and narrowing in memory | In the display: it would wait on the disk while it draws. Asking the file service at each key: a listing of the whole disk for every letter. An index kept up to date by the file service: a service's change for a first step; the walk is bounded instead |
| A wallpaper (desktop-13) | A program decodes the picture and gives its pixels in a sealed memory object, which the display maps and draws from | The display reading the file: it never waits on the disk. A copy in the display: 9 MB of its own memory for a screen's picture. Stretched to the desk: faces made wide or tall. Fitted with bars: the gradient showing round it |
| Drag and drop (desktop-14) | Started by the program while the user's press in its window is held; dropped by the display as a paste to the window under the pointer, found in its copy of the desktop | Started by the display on any press: it can't tell a drag of a file from a text selection or a scroll, only the program can. A new event for drops: every program that takes a paste (terminals, edit, fields) takes a drop at once. The window manager finding the target: one more message each way for something the display can see, as it does for the wheel |
| Snapping by keys (desktop-15) | Super with the arrows, decided by the window manager as a drag's snap is | Ctrl+Alt with the arrows: those switch virtual desktops (desktop-4). A key of the display's own: Super is what other desktops use, and keyboards have it |
| Translucent windows (desktop-17) | The program asks for its window's opacity; the display mixes only the content over what is behind, in 16 steps, never below 135 of 255, the title bar and border solid | Any opacity: a window nearly invisible, laid over another program's, could take the clicks and keys meant for that one. The frame translucent too: whose window it is must stay plain. Per-pixel alpha from the program: its pixels have no alpha today, and every program would have to fill it |
| Window animations (desktop-18) | Drawing only, from the clock: each frame shows the moment it is drawn at, 150 ms in all, frames skipped when the display is busy; off with reduce motion or high contrast | Moving the window step by step: it would take clicks at places it is only passing through, and a busy display would fall behind. Longer or bouncing animations: they hold the eye, and some people are made unwell by motion |
| Korean input (ime-3) | The two-set layout, the syllable being typed composed and each finished one committed at once, worked out from the keys each time | A dictionary (hanja): rare in today's Korean, a later step. Composing a whole word before committing, as pinyin does: Korean is written syllable by syllable, and text that appears only at the space feels slow. Keeping the syllable built as state: worked out from the keys, Backspace takes back exactly the last jamo with no state to undo |
| Japanese input (ime-4) | Romaji to kana by a table and the n and doubled-consonant rules, the kana committed (hiragana, or katakana by F7 or Ctrl+K) | Kanji now: a dictionary of readings to kanji is large (SKK's or Mozc's), a later step. Kana keys (the JIS kana layout): few type on it, and it needs a Japanese keyboard's extra keys |
| Switching input methods (ime-5) | One `ime` holding the methods named, F8 turning to the next, what is composed committed first | One `ime` a method, ended and another started (as before): the display keeps the first that asks, so each switch was a `kill` and a start. A key of the display's (Super+Space, as other desktops): the display would have to know the methods, and the methods are the program's. A menu of methods: F8 is one key, and the window already says which are held |
| Kanji for the kana method (ime-6) | A small dictionary in the program, the words of a reading offered as numbered candidates; space still the kana | Space converting to kanji, as Japanese IMEs do: it would change what ime-4's users type, and with a small dictionary most readings have no kanji. A big dictionary on the disk (SKK's): the right next step, with phrase splitting; this one shows the way it is offered and is checked against the disk's font |
| Touchscreens (touch-1) | The drivers say only where fingers are (one frame form for every touchscreen); the display reads gestures from them in one place and makes pointer reports, taken as a mouse's | Gestures in each driver: virtio's and USB's touchscreens would behave differently, and the thresholds would be in two places. A pointer path of its own for touch: everything a pointer does (drags, the window manager, the wheel) would be done twice |
| The screen reader's order (reader-queue-1) | The display's own words first, never cut off by a window's text, which waits for them; newer text of the same kind still cuts off older | One queue saying everything in order: a reader that is behind says what the user has already left. Newest-cuts-off for everything (as before): a window's line drowned the display's "Window: ...", and the user did not know where they were |
| Greek, Ukrainian, the fourth level (k234-scripts-1) | Generated from xkb as layouts-2's; AltGr+Shift xkb's fourth level where AltGr is its whole third; Greek's two marks together composed as X11's Compose does | Greek's polytonic variant (breathings, the iota subscript): needs dead keys `compose` has no letters for; the default `gr(basic)` is what Greek keyboards ship with. A fourth level for the first five: their AltGr is a subset, chosen by hand |
| Gujarati input (k234-scripts-1) | Devanagari's ITRANS rules with every letter moved to the Gujarati block | A table of its own: the same spellings twice, free to drift apart |
| Six more Indian scripts (k234-ime-2) | The same ITRANS tables, each script a block offset, a short list of letters it writes otherwise, and a few rules of its own (Tamil's two n's, Bengali's য়, Gurmukhi's addak and tippi, the Dravidian short e and o and final virama) | A table per script: nine copies of the same spellings. Plain offsets alone (as Gujarati): Bengali has no va, Tamil no voiced stops, Gurmukhi no vocalic r - the letters would land on unassigned code points |
| Kana phrases a word at a time (k234-ime-2) | When the whole reading is no word, the longest first part that is one is offered for its letters only; the rest stays composed | A segmenter over a big dictionary (Mozc's, SKK's): the licences and the size; this converts a sentence left to right with the 151 words and Unihan's kanji |
| Japanese sentences (k234-k232-rest-1) | IPAdic's words and connection costs, the lowest-cost cut as MeCab makes it, its matrix clustered to 500 classes; the Jōyō kanji the font draws only | Mozc's dictionary: larger and tuned for input, but its data's licence mixes sources; SKK's: readings only, no costs to choose a cut by; the whole 1316-class matrix: seven times the matrix, for the same cuts on the test sentences |
| Oriya (k234-k232-rest-1) | v as ବ, w as ୱ, ୟ after the first letter of a word | ଵ for v (U+0B35): in Unicode, but in no Oriya text or keyboard today, and not in the disk's font |
| Bulgarian and Serbian (k234-ime-2) | xkb's defaults, `bg(bds)` and `rs(basic)`, generated; Bulgarian without AltGr as xkb leaves it | Bulgarian's phonetic layout, Serbian Latin: variants, for later if asked |
| Six more layouts (layouts-2) | Generated from xkb's symbols files through libxkbcommon, with xkb's whole third level | Typed by hand from pictures of keyboards: a key one place along slips past a reader; a subset of AltGr, as the first five keep: a choice per key with no rule to check it by |
| More keyboard layouts (layouts-1) | UK, Spanish and Italian as Linux's xkb has them, three levels (plain, Shift, AltGr), on the same 87-key tables and dead keys as German and French | Windows' variants (Italian's { } on AltGr+Shift, the UK's AltGr vowels): a fourth level for rare signs; xkb's is what a Linux user of these keyboards already knows. A layout file read at run time: the tables are small, checked by host tests, and the display must not wait on the disk |
| Films (video-1) | Motion JPEG in AVI with PCM sound, read a chunk at a time, every size checked against what holds it; frames timed by the clock, late ones passed over undecoded | A modern codec (H.264, VP9, AV1) first: thousands of lines and patents for H.264; MJPEG needs only the JPEG decoder TheTaaJ has, and webcams send it (Track E's `usb::uvc`). The whole file read first, as the WAV player does: a film is gigabytes |
| Saving a picture (paint-1) | Written beside it, then renamed over it in one commit | Removing the old file, then renaming the new one: a crash between the two left neither. Writing over the file in place: a crash half way left half a picture |
| Who opens the file a program is given (chooser-1) | The file chooser, a service of its own, with the files; the program gets one open file | A dialog in the toolkit, in the program's own process: the program would need every file to show them, and could pick for the user |
| How the display knows the chooser's window (chooser-1) | It is opened on the choice's own channel, made by the display for that request | A name in the registry, or a flag in OPEN: any program can look a name up, or set a flag, and pose as the chooser |
| Saving over a symbolic link (chooser-1) | The link followed; the target replaced, with its mode and attributes | Renaming over the name saved to: the link became a plain file, and the file lost its mode and attributes |
| Saving through the chooser (chooser-1) | The program writes FILE.saving; the chooser renames it over FILE when the program says it is done | Giving the program FILE itself, emptied: a program that crashed half way would leave half a file |
| PNG compression (paint-1) | One DEFLATE block of fixed codes, greedy LZ77 over a hash of three bytes | zlib's dynamic codes and lazy matching: much more code, for little on pictures that are mostly runs of one colour (a 640x400 one with a line: 5.9 KB as written) |

### See it work

`make gui64-test` (from `gui-test.sh` and entry 229's testing note) requires `[display] menu: start counter, asked of the terminal's shell`, `[shell] the panel asked for counter: "counter &"`, `[display] notification: hello from the panel`, `[display] Ctrl+Alt+Delete: the system's own screen`, `[display] the system's screen: a passphrase chosen: the screen is locked`, `... not the passphrase: still locked` and `... unlocked`, and fails if any window was told of Ctrl+Alt+Delete.

By hand in `make run64`: click "TheTaaJ" in the band; Alt+Tab; `notify hello`; Ctrl+Alt+Delete then L. (QEMU's window takes Ctrl+Alt for itself: use its monitor's `sendkey ctrl-alt-delete`, as entry 229 notes.) The keys are listed in `docs/using-taaj.md`'s Windows section: Alt+Tab, Alt+F4 (close), Alt+F9 (put away), Alt+F10 (maximise), Alt+F7/Alt+F8 (move/resize by keys), Ctrl+Escape then 1 to 9 (the menu), Ctrl+Alt+Delete, Ctrl+Alt+L (lock now).

### Read more

- [229 The panel, notifications, and keys the system keeps](../docs/journal/229-panel-and-trusted-path.md)
- [284 The desktop lane's last items: not built, and why](../docs/journal/284-desktop-rest.md)

## Keys, not bytes: key events, layouts and repeat

### The idea

A key press passes through three different kinds of number:

- A **scancode** is what the keyboard hardware sends. PC keyboards in "set 1" send one byte for a key going down and the same byte plus 0x80 for it coming up; keys the first PC keyboard lacked (arrows, Home, Delete) get a 0xE0 prefix. USB and virtio keyboards send other numbers.
- A **key code** names a physical key independent of the hardware: Linux numbers them, and code 30 is the A key whatever it types. Linux's codes 1 to 88 are the set-1 scancodes themselves (Escape is 1 in both, F12 is 88).
- A **character** is what the key means: "a", "A", or, on another **keymap** (keyboard **layout**), "q". The layout maps key codes plus **modifiers** (Shift, Control, Alt, Caps Lock) to characters.

A terminal wants characters (and the **escape sequences** a terminal sends for keys without one: Up is the three bytes `ESC [ A`). A game wants key codes, and wants to know when a key comes *up*, which makes no character at all. Shift alone makes no byte either.

**Key repeat**: when a key is held, the system repeats it after a **delay**, then at a fixed **rate**. Some keyboards repeat by themselves; others leave it to the OS. Doing it in one place makes every keyboard behave the same.

### An analogy

A key code is a seat number in a theatre; the character is the name of whoever sits there tonight. The layout is tonight's seating plan: the same seat 30 holds "a" under one plan and "q" under another. The analogy stops at modifiers: Shift is a seat whose occupant changes the names of everyone else while it is held.

### How TheTaaJ does it

**Key events beside bytes (entry 151).** Every keyboard driver already fed one decoder (`input::Decoder`) with PC scancodes: the virtio and USB drivers translate their keys into set-1 bytes first (`input::evdev::scancode`), so one place knows the layout and what Shift-2 is. Each driver also sends the display `abi::display::KEY`: the key code and whether it went down. The display keeps the modifiers and sends a program's window `Event::KeyCode { code, down, modifiers }`, besides the bytes.

**One keyboard, in the display (entry 157).** Before, each driver made bytes itself with the US layout built in, and each repeated keys its own way (PS/2 by itself, USB with its own timer, virtio not at all). Now the drivers send only key events to the display, and `input::keyboard::Keyboard` does the rest for every keyboard at once:

`input/src/keyboard.rs:81-132`

```rust
    /// Key `code` went down or up, at tick `now`. None for a key that
    /// went down while it was down - the keyboard's own repeat, dropped
    /// (repeat is made here) - and for codes past KEY_MAX.
    ///
    /// An up for a key not down is passed on: it may have gone down
    /// before the display started, and Shift's up must still end Shift.
    pub fn key(&mut self, code: u16, down: bool, now: u64) -> Option<Press> {
        let index = usize::from(code);
        if index >= KEYS || (down && self.is_down(code)) {
            return None;
        }
        if down {
            self.down[index / 64] |= 1 << (index % 64);
        } else {
            self.down[index / 64] &= !(1 << (index % 64));
        }
        let bytes = self.decode(code, down);
        // The newest key down repeats, as on every desktop; its up ends
        // that - an older key still held does not start again.
        if down && repeats(code) {
            self.repeating = Some(code);
            self.repeat.held(None, now); // a new key: its delay from now
            self.repeat.held(Some(code), now);
        } else if !down && self.repeating == Some(code) {
            self.repeating = None;
            self.repeat.held(None, now);
        }
        Some(Press { code, down, repeat: false, bytes })
    }
    // ...
    /// Through the decoder, as set-1 bytes (`evdev`): the one place
    /// that knows Shift, Caps Lock, Control and the layout.
    fn decode(&mut self, code: u16, down: bool) -> Option<TerminalBytes> {
        let (bytes, length) = evdev::scancode(code, down)?;
        let mut event = None;
        for &byte in &bytes[..length] {
            event = self.decoder.feed(byte);
        }
        terminal_bytes(event?, self.decoder.control_held(), self.decoder.alt_held())
    }
```

The `down` field is a bit set: one bit per key code, 0x300 codes in an array of `u64`. A key going down while it is already down is the keyboard's own repeat, and is dropped (`return None`). The newest key that is not a modifier repeats: after 50 ticks (half a second) and then every 4 ticks (25 a second), the values `usb::Repeat` already used. `Option<Press>` is Rust's way to say "maybe a value": `Some(press)` or `None`. The `?` in `evdev::scancode(code, down)?` returns `None` early if the code has no scancode.

Layouts are an enum, `input::Layout`, with `Us` and `Dvorak` (Dvorak because it is ASCII only, like the bitmap font). `display layout NAME` switches while running; a layout with letters beyond ASCII (German, French) and AltGr wait for later.

**Who hears a key.** The display's `press` keeps the modifiers, lets the system take its keys, then sends the key code to the right window. A key's down goes to the window with the focus; its up goes to the window that heard its down, and nowhere else (`key_window`). Before this rule, the Enter that started `counter` went down in the terminal, `counter` opened and took the focus, and `counter` was told "key 28 up" for a key it never saw go down:

`user/src/bin/display.rs:685-735`

```rust
    fn press(&mut self, press: Press) {
        let Press { code, down, repeat, bytes } = press;
        let bit = match code {
            42 | 54 => gui::protocol::SHIFT,   // left and right Shift
            29 | 97 => gui::protocol::CONTROL, // left and right Control
            56 | 100 => gui::protocol::ALT,    // left and right Alt
            _ => 0,
        };
        if down {
            self.modifiers |= bit;
        } else {
            self.modifiers &= !bit;
        }
        // The system's keys (K125, K127), before any window is told.
        if self.system_key(code, down, repeat, bytes.as_ref().map(|bytes| bytes.as_bytes())) {
            return;
        }
        let focus = self.desktop.focus().filter(|&id| self.client(id).is_some());
        // ...
        let index = usize::from(code);
        let to = if index >= KEY_CODES {
            0
        } else if repeat {
            // A repeat goes where the key's down went, so that the window
            // told of the repeats is the one told of the up.
            self.key_window[index]
        } else if down {
            self.key_window[index] = focus.unwrap_or(0);
            self.key_window[index]
        } else {
            core::mem::take(&mut self.key_window[index])
        };
        if let Some(client) = self.client(to) {
            client.send_key(Event::KeyCode { code, down, modifiers: self.modifiers });
        }
        let Some(bytes) = bytes else { return };
```

`let Press { code, down, repeat, bytes } = press;` destructures the struct into four variables. `42 | 54 => ...` matches either value. `core::mem::take(&mut self.key_window[index])` reads the entry and resets it to 0 in one step. The bytes, made from the same press, go to the window with the focus (the terminal's included, which passes them to its shell).

The display waits for messages *or* the next repeat, with the deadline wait from entry 019:

`user/src/bin/display.rs:1922-1936`

```rust
        // Until something comes - or a held key's next repeat (K116).
        match next {
            Some(at) => {
                if taaj::object_wait_until(waited, at).is_err() {
                    return 5;
                }
                server.repeat(taaj::ticks());
                server.tick(taaj::ticks());
            }
            None => {
                if taaj::object_wait(waited).is_err() {
                    return 5;
                }
            }
        }
```

**In a program**, `edit` uses both kinds of event: the bytes for text, and `KeyCode` for Shift (selection) and for Escape, whose byte alone would start an arrow's escape sequence:

`user/src/bin/edit.rs:895-919`

```rust
            // The keys themselves (K42): the modifiers, for Shift's
            // selecting (J49), and Escape - whose byte alone means
            // nothing to the editor (it starts the arrows' sequences).
            Event::KeyCode { code, down, modifiers } => {
                edit.editor.set_modifiers(modifiers);
                edit.shift = modifiers & gui::protocol::SHIFT != 0;
                if code == ESCAPE && down {
                    if edit.dialog.is_some() {
                        edit.answered(1);
                    } else if edit.bar.open_menu().is_some() {
                        edit.bar.close();
                        edit.whole = true;
                    } else {
                        edit.editor.cancel();
                    }
                } else if code == F10 && down && edit.dialog.is_none() {
                    // F10: the bar's first menu, or the bar closed.
                    if edit.bar.open_menu().is_some() {
                        edit.bar.close();
                    } else {
                        edit.bar.open(0);
                        log!("the menu bar opened");
                    }
                    edit.whole = true;
                }
```

**German and French** (desktop-5, K234). The layouts' tables are characters, not ASCII bytes, and reach the ISO keyboards' extra key (scancode 0x56). `de` (QWERTZ) and `fr` (AZERTY) have a third layer, **AltGr** (the right Alt, which on those layouts makes characters instead of being an Alt): AltGr+Q is `@` on a German keyboard. **Dead keys** (keys that make no character but mark the next one) are combining marks in the tables: the decoder keeps the mark and `input::compose` joins it with the next letter (^ then e is ê), a space makes the accent alone, and anything else comes as it is. `display layout de` or `fr` chooses them.

**The UK, Spain and Italy** (layouts-1, K234), on the same tables, as Linux's xkb has them:
- **`uk`:** £ on Shift+3, `"` and `@` swapped from the US's, `#` `~` beside Enter, `\` `|` on the ISO key, and AltGr+4 for €. The right Alt is AltGr, as on every UK keyboard.
- **`es`:** ñ, ç, º and ¡ on their own keys, and ¿ ª with Shift. The dead keys are ` and ´, then ^ and ¨ with Shift, and ~ on AltGr+ñ: ´ then a is á, and AltGr+ñ then o is õ (layouts-2 moved the dead ~ there from AltGr+¡, where xkb has none of the five). AltGr gives `|` `@` `#` `~` `€` `[` `]` `{` `}` `\`.
- **`it`:** è ò à ù ì on their own keys, and é ç ° § with Shift. AltGr gives `[` `]` on è and +, `@` `#` on ò and à, `{` `[` `]` `}` on 7 to 0, and €. It has no dead keys.

Since k234-k232-rest-1 the five (`de`, `fr`, `uk`, `es`, `it`) have xkb's whole third and fourth levels, generated as layouts-2's (`tools/xkb-tables.py`): AltGr+Shift+Q is German's Ω, AltGr+Shift+S French's ẞ. The hand-picked subsets are gone, so a few keys moved to where xkb has them: French AltGr+é and AltGr+è are the plain ~ and `, and Shift+² is ~. `tools/xkb-tables.py --check input/src/lib.rs` makes every generated table again from the host's xkeyboard-config and fails on any difference. `search` offers "keyboard uk", "es" and "it".

**Colemak, the Nordic, Portuguese, Swiss and Russian keyboards** (layouts-2, K234). Six more, generated from xkb's own files (`us(colemak)`, `se`, `fi`, `pt`, `ch(de)`, `ru`) by asking libxkbcommon, key by key, what each level makes - so none can be a key off. Their AltGr layer is xkb's whole third level:
- **`colemak`:** the letters moved for less finger travel (the home row `arstdhneio`), the rest the US's; Caps Lock is a second Backspace, as Colemak defines it, and repeats when held as Backspace does. AltGr gives á é í ó ú ñ ä å ã ø ö ü, € and dead accents.
- **`se`** (Swedish) and **`fi`** (Finnish): å ö ä on their keys, § ½ left of 1, dead ´ ` ¨ ^ (~ on AltGr). The two are the same without and with Shift; their AltGr differs: Finland's (SFS 5966) has ‰ on 5, ə ʒ ı and more dead keys, Sweden's € on 5 as well as E, and ω σ ł ŧ.
- **`pt`:** ç º « on their keys, dead ´ ` (beside P) and ~ ^ (beside Enter); AltGr's @ £ § { [ ] } \ €.
- **`ch`** (Swiss German, QWERTZ): ü ö ä on their keys, è é à with Shift, dead ^ ` ¨, and ´ ~ on AltGr.
- **`ru`** (Russian, ЙЦУКЕН): Cyrillic letters, № on Shift+3. The characters travel as UTF-8, as ñ does, and the terminal's DejaVu font has Cyrillic. With Ctrl or Alt held its keys make the US characters, so Ctrl+С (the C key) is still Ctrl-C - what Linux's terminals do. Its right Alt is an Alt, as in xkb.

**Alt+Shift switches to US and back** (layouts-2), on every layout but US: Alt and Shift pressed together and let go with no other key between, as xkb's `grp:alt_shift_toggle` and Windows do. Without it a Russian keyboard could type no shell command, not even `display layout us`. Any other key with them (Alt+Shift+Tab) or Ctrl held is a chord, not a switch; AltGr+Shift is a level of characters, not a switch. The display logs `[display] layout: ru -> us (Alt+Shift)`. Choosing a layout makes it the one in use again.

**The layout in use is shown in the panel** (layout-shown-1): with any layout but US chosen, its short name sits small above the clock's "UTC" (`ru`, `de`, `cmk` for Colemak), and after Alt+Shift it shows `us` until the next switch. With US chosen nothing is shown, since there is nothing to switch to. The screen reader says each switch ("Keyboard layout us.").

The settings window has Colemak in the Keyboard row and a row "Others" (ch, se, fi, pt, ru, gr, ua, bg, rs); `search` offers "keyboard colemak", "se", "fi", "pt", "ch", "ru", "gr", "ua", "bg", "rs".

**Greek, Ukrainian, and xkb's fourth level** (k234-scripts-1, K234). Two more layouts generated the same way, from xkb's `gr` (section `basic`) and `ua` (its default, `unicode`):
- **`gr`** (Greek): the Greek letters on their Latin look-alikes' keys (α on A, ψ on C, ω on V), `;` on Q and the final ς on W, « » on the ISO key. The key right of Λ is the dead **tonos** (´), with Shift the dead **dialytika** (¨): ´ then α is ά, ¨ then ι is ϊ, and both, in either order, then ι or υ make ΐ or ΰ (as X11's Compose has them). The tonos is the same mark as the Latin layouts' acute, so its space makes ´ (a Greek X11 locale makes ΄, U+0384).
- **`ua`** (Ukrainian): Russian's ЙЦУКЕН with ї і є in place of ъ ы э, ґ on the backslash key, the apostrophe left of 1 (ʼ with Shift), № ; % : ? on Shift+3 to 7.
- Both have AltGr (xkb's `level3(ralt_switch)`), unlike Russian: Greek's archaic letters and signs (ϛ ϝ ϟ ϡ € ® § ©), Ukrainian's other Slavic Cyrillic (ё ъ ы э for Russian, ј џ ў љ њ ђ ћ) and ₴. With Ctrl or Alt held, both make the US keys, as Russian does.

**xkb's fourth level, AltGr with Shift**, is kept for the layouts whose AltGr is xkb's whole third level - Colemak, Swedish, Finnish, Portuguese, Swiss German, Greek and Ukrainian: AltGr+Shift+Q is Sweden's Ω, AltGr+Shift+3 Ukraine's ₴. Caps Lock flips the two where the fourth is the third's capital (AltGr's ј is Ј, AltGr+Shift's ј), as xkb's alphabetic key types do. A dead key `compose` does not know there (ring, caron, macron...) makes nothing.

**Bulgarian and Serbian** (k234-ime-2, K234), generated the same way (the generator first gave every earlier generated table back unchanged):
- **`bg`** (Bulgarian, xkb's default `bds`: BDS 5237:2006, the state standard): , у е и ш щ к с д з ц on the top row, ь я а о ж г т н в м ч on the home row, ѝ on the ISO key; Shift's ы on Q, ! ? + " % = : / – № on the digits. xkb leaves the right Alt as Alt for `bg` (its file asks that it not include `ralt_switch`), so it has no AltGr here, as Russian.
- **`rs`** (Serbian, xkb's default `basic`): Cyrillic on QWERTZ - љ њ on Q W, з on Y, ж on Z and the backslash key, ш ђ ч ћ where German has its umlauts. AltGr and AltGr+Shift are xkb's `rs(cyrlevel3)`: € £ on E, ¶ ® on R, ← ¥ on Y, „ » and “ « on S and D, [ ] { } @, and the dead ^ ` ´ on 3, 7 and 9.
- With Ctrl or Alt held, both make the US keys, as Russian does.

**A letter let go keeps a dead key's mark** (k234-scripts-1): fast typing rolls keys over - a down, ´ down and up, a up, e down - and the a's up used to take the mark the e was meant to get.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Numbering keys | Linux's key codes (entry 151) | Our own numbering, or set-1 scancodes: Linux's is what virtio and evdev already use and USB maps to; scancodes need a prefix byte and are a PC's |
| Events and bytes | Events besides the bytes | Events only: would have changed every working program at once |
| Modifiers | Kept by the display | Kept by each driver: Shift on one keyboard and A on another is still Shift-A |
| Layout, repeat and bytes | In the display, once for every keyboard (the user's decision, entry 157) | Each driver with a shared setting: three places to keep in step, no switch while running |
| An up whose down a window did not see | Held back: the up goes to the window told of the down (the user's decision, entry 157) | Every up passed on: true but surprising |
| Which key repeats | The newest non-modifier; its up ends it; an older key still held does not start again | Repeating modifiers: holding Shift is not pressing it again and again |

### See it work

`make gui64-test` and `make aarch64-gui-test` press Shift alone and Control alone at counter's window and require `[counter] key code 42 down (modifiers 1)`, `[counter] key code 42 up (modifiers 0)`, `[counter] key code 29 down (modifiers 2)`; they hold `b` for 1.2 s and expect it typed once and repeated (entry 157 counted 19 `[counter] key b` lines on both machines); and they switch to Dvorak, type the keys labelled `dijs h.soav` and expect `[shell] line: "echo dvorak"`.

At the shell: `display layout` prints `usage: display layout NAME - the layouts: us dvorak`; `display layout dvorak` switches (the display logs `[display] keyboard layout: dvorak`).

On the host, `cd input && cargo test` includes `keyboard::tests::the_layout_decides_the_characters` (the keys of "hello" type `d.nnr` on Dvorak) and `keyboard::tests::modifiers_do_not_repeat`.

### Read more

- [151 Keys, not only bytes: a window is told when Shift goes down](../docs/journal/151-key-events.md)
- [157 Real keys: one keyboard, its layout and its repeat, in the display](../docs/journal/157-real-keys.md)

## Keys held, not dropped, and keys during a display replacement

### The idea

Between a keyboard and a program there are queues. When a queue is full, the sender has three choices: drop the message, wait, or keep it aside and retry. For pointer motion, dropping is fine (the next report says where the pointer is). For keys it is not: a lost Enter joins two commands into one line, and a lost key-up leaves a key "held" and repeating. **Backpressure** means slowing the fast side to the slow side's speed; **holding** means a bounded buffer at the sender, sent in order before anything newer.

A related problem is a **restart**. A supervised service that is replaced inherits the queue its predecessor left. Whatever the user typed while the old one was stuck is in that queue, and the new one must not throw it away.

### An analogy

Holding keys is like a post office counter during a rush: when the van is full, parcels are stacked behind the counter in arrival order and go in the next van first, rather than being thrown away. Only if the back room fills too is a parcel refused, and the clerk says so. The analogy is imperfect: a post office can rent more space, while here the room is a fixed array (64 messages).

### How TheTaaJ does it

**`input::held::Held` (entry 177)** is a fixed ring of up to N messages of at most M bytes each, pure logic tested on the host:

`input/src/held.rs:58-91`

```rust
    /// Sends what is held, oldest first, until the reader is full again.
    /// True if nothing is held any more.
    pub fn flush(&mut self, mut send: impl FnMut(&[u8]) -> Sent) -> bool {
        while self.count > 0 {
            match send(&self.messages[self.head][..self.lengths[self.head]]) {
                Sent::Full => return false,
                // Sent, or never to be: either way, no longer held.
                Sent::Sent | Sent::Failed => {
                    self.head = (self.head + 1) % N;
                    self.count -= 1;
                }
            }
        }
        true
    }

    /// Sends `message` - after everything held, so that keys keep their
    /// order - or holds it if there is no room yet. A message longer than
    /// M bytes is the caller's mistake: it is cut to M.
    pub fn send(&mut self, message: &[u8], mut send: impl FnMut(&[u8]) -> Sent) {
        if self.flush(&mut send) && send(message) != Sent::Full {
            return;
        }
        if self.count == N {
            // The reader has stopped taking anything: the newest goes.
            self.dropped += 1;
            return;
        }
        let slot = (self.head + self.count) % N;
        let length = message.len().min(M);
        self.messages[slot][..length].copy_from_slice(&message[..length]);
        self.lengths[slot] = length;
        self.count += 1;
    }
```

`Held<const N: usize, const M: usize>` uses **const generics**: the sizes are part of the type, so `Held<64, 32>` and `Held<64, 24>` are different types with arrays sized at compile time and no heap. `impl FnMut(&[u8]) -> Sent` means "any closure that can be called with a byte slice and returns a `Sent`"; the caller supplies the actual send, which is why this can be tested against a simulated reader. Every keyboard driver now holds both its outputs (`taaj::keys::Out`, 64 keys each) and says so if it ever has to drop: `[kbd] N keys dropped: their reader has taken nothing for a while`. The display holds key events per window in the same way (`Client::send_key`), and its reports to the window manager.

Entry 177 found that the lost Enter in `make test64` was most likely this: the display's queue filled at `k`, `k`'s down got in but its up was dropped, the display repeated `k` as a held key, and the Enter after it was dropped, so the next command ran on into this one (`echo abcdefghijkkkk...kdisplay stall`). A first fix in the drivers was not enough under load: the display itself sent each key to the terminal as about three events and dropped what did not fit, so entry 177 made the display and the terminal hold keys too.

**Keys typed while the display is replaced (entry 202).** init keeps both ends of the display's channel, so a new display takes over the old one's queue. The display used to read until its `INFO` message (the framebuffer's description) and drop everything before it. Now key messages before `INFO` are kept, up to 128:

`user/src/bin/display.rs:3825-3841`

```rust
impl EarlyKeys {
    /// A message from before INFO: a KEY kept, anything else (text, the
    /// pointer, what the shell asked of the display that stopped) not.
    fn keep(&mut self, message: &[u8]) {
        if let [abi::display::KEY, low, high, down] = *message {
            if down > 1 {
                return;
            }
            if self.count < EARLY_KEY_EVENTS {
                self.keys[self.count] = (u16::from_le_bytes([low, high]), down == 1);
                self.count += 1;
            } else {
                self.lost += 1;
            }
        }
    }
}
```

`if let [abi::display::KEY, low, high, down] = *message` is a slice pattern: it matches only a 4-byte message whose first byte is `KEY`, and names the other three. Once the screen is set up, the kept keys are taken in the order typed, through the layout, modifiers and repeat, as if they had just come:

`user/src/bin/display.rs:3492-3500`

```rust
    // The keys typed while there was no display, in the order typed:
    // kept for the terminal until its window opens again (`early_keys`).
    if early.count > 0 || early.lost > 0 {
        let now = taaj::ticks();
        for &(code, down) in &early.keys[..early.count] {
            server.key_code(code, down, now);
        }
        println!("[display] {} key events from before the screen was set up taken, {} lost", early.count, early.lost);
    }
```

The new display has no terminal window yet (the terminal reopens it when it sees the display replaced), so the keys wait in `Server::early_keys` until it opens. Each key is kept as its length and its bytes, whole or not at all; sent as plain runs of bytes, an Enter inside one became a character of the line, and two commands ran as one (entry 202's bug 1).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| A full reader's queue | Hold the key, send it first next time; drop only when the hold is full, and count it (entry 177) | Drop and say nothing ("a reader that lags loses keys"): lost Enters ran commands together. Wait in the driver: one stalled reader would stop the driver for everyone |
| Pointer motion | Still dropped when the display lags | Holding it: there are many moves, and the next one says where the pointer is (a button press among them is lost too, noted as missing) |
| Keys before a new display's INFO | Kept, up to 128 (twice a queue's worth), replayed in order (entry 202) | Dropped with the text: a command typed during the stall vanished, and the keyboard looked broken |
| Text, pointer and shell requests before INFO | Still dropped | Kept: a click made on the old screen would land on windows that may not be where they were |
| How a driver notices room again | It looks again every tick while it holds keys | Being woken when the reader has room: the kernel has no wait for room yet (entry 177, "still missing") |

### See it work

`make boot64-test` types `display deaf 3` (a test request: the display reads nothing for 3 s but still answers init's pings), then a 36-key line, more than a queue holds. In `build/serial64.log` you should see `[display] asked not to listen: reading nothing for 300 ticks`, `[display] listening again`, then `abcdefghijklmnopqrstuvwxyzabcd` on its own line, and no `keys dropped` (entry 177). The same test types `echo unseen` during `display stall 6`; after init replaces the display the log shows `[display] N key events from before the screen was set up taken, 0 lost` and `unseen` (entry 202). `make aarch64-keys-test` does the same on AArch64's serial terminal.

By hand in `make run64`: `display deaf 5`, then type a long line at once; it shows up whole when the five seconds are over.

### Read more

- [177 Keys held, not dropped](../docs/journal/177-held-keys.md)
- [202 Keys typed while the display is replaced](../docs/journal/202-replaced-display-keys.md)

## Copy and paste

### The idea

A **clipboard** holds data one program copied so another can paste it. X11 also has a **primary selection** (whatever is highlighted, pasted with the middle button). Who holds the clipboard matters for security: if any program could read it at any time, a program could steal a password the user copied; if any program could fill it, a program could replace what the user is about to paste. A careful design moves data only when the user presses the copy and paste keys.

A **selection** inside a program is the range of text currently highlighted; copying takes it, pasting replaces it.

### An analogy

The clipboard is a cloakroom: you hand in a coat (copy) and get it back at another door (paste). The attendant only takes coats from you when you walk up to the counter, and only hands one out when you ask. The analogy stops at copies: the cloakroom hands out a read-only photocopy of the coat, and keeps the original for the next paste.

### How TheTaaJ does it

The clipboard is the window server's (entry 178). It sees every key, so it is the one place that can tell the user's Ctrl+Shift+C from a program's wish. Ctrl+Shift+C, Ctrl+Shift+X and Ctrl+Shift+V are never passed to a window, neither their key codes nor their bytes (Ctrl+C's byte 0x03 would interrupt the shell's program):

`user/src/bin/display.rs:1065-1080`

```rust
        // Copy and paste (K120): Ctrl+Shift+C, Ctrl+Shift+X (cut, J49)
        // and Ctrl+Shift+V are the server's, never the window's - not
        // their codes, not their bytes (Ctrl+C's 0x03 would stop the
        // shell's program).
        let both = gui::protocol::CONTROL | gui::protocol::SHIFT;
        if self.modifiers & both == both && matches!(code, KEY_C | KEY_V | KEY_X) {
            if down && !repeat {
                match (code, focus) {
                    (KEY_C, Some(id)) => self.ask_copy(id, false),
                    (KEY_X, Some(id)) => self.ask_copy(id, true),
                    (KEY_V, Some(id)) => self.paste(id),
                    _ => {}
                }
            }
            return;
        }
```

Copy: the display sends the window with the focus `Event::Copy` (or `Event::Cut`) and remembers that it asked. The program answers `Request::Copied(length)` with a memory object holding the text, made by `Window::copy`:

`user/src/window.rs:295-312`

```rust
    pub fn copy(&self, text: &[u8]) -> Result<(), Error> {
        let length = text.len().min(gui::protocol::CLIPBOARD_MAX as usize);
        let memory = crate::memory_create((length.max(1) as u64).next_multiple_of(crate::page_size()))?;
        let result = (|| {
            let base = crate::memory_map(memory, true)?;
            // SAFETY: a fresh mapping of at least `length` bytes.
            unsafe { base.copy_from_nonoverlapping(text.as_ptr(), length) };
            let _ = crate::memory_unmap(base);
            let given = crate::duplicate(memory, READ | DUPLICATE | TRANSFER)?;
            let mut message = [0u8; 8];
            let n = Request::Copied(length as u32).encode(&mut message).ok_or(Error::InvalidArgument)?;
            crate::send(self.channel, &message[..n], &[given]).inspect_err(|_| {
                let _ = crate::close(given);
            })
        })();
        let _ = crate::close(memory);
        result
    }
```

The `(|| { ... })()` is a closure called at once: it lets `?` work inside it while the memory handle is closed afterwards on every path. `DUPLICATE` in the rights lets the server make read-only copies for later pastes.

The display keeps it only if that window was the one asked, and only once; anything else is closed:

`user/src/bin/display.rs:1913-1934`

```rust
    fn copied(&mut self, id: Id, length: u32, handles: &[Handle]) {
        let asked = self.copy_asked == Some(id);
        let fits = |memory: Handle| length <= gui::protocol::CLIPBOARD_MAX && taaj::memory_size(memory).is_ok_and(|size| size >= u64::from(length));
        match handles {
            [memory] if asked && fits(*memory) => {
                self.copy_asked = None;
                if let Some(old) = self.clipboard.replace(Clipboard { memory: *memory, length }) {
                    let _ = taaj::close(old.memory);
                }
                let title = self.title(id);
                println!("[display] copied {length} bytes from window {id} \"{}\"", core::str::from_utf8(title.as_bytes()).unwrap_or("?"));
            }
            _ => {
                for &handle in handles {
                    let _ = taaj::close(handle);
                }
                if !asked {
                    println!("[display] window {id} offered a copy nobody asked for: refused");
                }
            }
        }
    }
```

Paste: Ctrl+Shift+V sends the window with the focus `Event::Paste(length)` with a read-only duplicate of that memory. The text never travels in messages, so it may be up to 64 KiB (`CLIPBOARD_MAX`). The terminal selects with the pointer (inverted cells) and types a paste to the shell, a line end as Enter's `\r`. The editor takes a paste as one change, leaving out control bytes so a pasted Ctrl+Q does not quit.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who holds the clipboard | The window server (entry 178) | Each program, or a separate clipboard service: neither sees the user's keys, so neither can tell the user's copy from a program's |
| When text moves | Only on the user's keys | A program filling or reading the clipboard when it likes: it could replace or steal what the user copied |
| How text travels | A memory object, read-only copies for each paste | In messages: limited to about a kilobyte |
| The keys | Ctrl+Shift+C/X/V, never passed to the window | Ctrl+C/V: Ctrl+C is the terminal's interrupt |
| Typed text | Plain bytes only | Types (as desktops have) and the primary selection: not built |

### See it work

`make gui64-test` copies from counter and pastes into the terminal: the log must say `[counter] copied "clicks: 2"`, `[display] copied 9 bytes from window 2 "counter"`, `[display] pasted 9 bytes into window 1`, `[shell] line: "echo clicks: 2"`; then "Welcome" selected in the terminal gives `[term] copied 7 bytes` and `[shell] line: "echo Welcome"`. By hand in `make run64`: drag across text in the terminal, Ctrl+Shift+C; type `echo ` and Ctrl+Shift+V, Enter.

### Read more

- [178 Copy and paste](../docs/journal/178-clipboard.md)

## High contrast, the magnifier and the screen reader

### The idea

**Accessibility** features let people with low vision, or without a pointer, use the desktop:

- **high contrast**: a theme of black, white and one bright colour, so every text has the most contrast a screen can give;
- a **magnifier**: a part of the screen around the pointer shown enlarged, following the pointer;
- keys for everything the pointer does (covered above);
- a **screen reader**: speech for what is on the screen.

A **theme** is the set of colours a toolkit draws with. For high contrast to help, it must reach inside the windows, not only the frames.

### An analogy

The magnifier is a reading glass moved over a newspaper: what is under the glass is the same paper, just larger, and the glass follows your hand. It stops being accurate when something changes on the page while you look: here the whole enlarged view is redrawn, and a camera taking a picture at that instant can catch it half done.

### How TheTaaJ does it

`display contrast on` (entry 229) swaps the server's theme for `Theme::high_contrast` and makes the desktop black. Since entry 240 every window's program is told as well:

`user/src/bin/display.rs:1008-1025`

```rust
    fn set_contrast(&mut self, on: bool) {
        self.contrast = on;
        let format = self.format;
        self.theme = if on { Theme::high_contrast(format) } else { Theme::new(format) };
        (self.backdrop.band, self.backdrop.navy) = if on { (format.pixel(0xFF, 0xFF, 0), format.pixel(0, 0, 0)) } else { (format.pixel(0xE8, 0xA8, 0x38), format.pixel(0x10, 0x18, 0x30)) };
        self.backdrop.contrast = on;
        println!("[display] high contrast {}", if on { "on" } else { "off" });
        // Every window's program told (K127): their content in it too,
        // not only the frames.
        let mut told = 0;
        for client in self.clients.iter().flatten() {
            client.send(Event::Contrast(on));
            told += 1;
        }
        println!("[display] high contrast told to {told} windows");
        let screen = self.desktop.screen();
        self.damage.add(screen);
    }
```

A window that opens while contrast is on gets `Contrast(true)` right after `Opened`, so it never draws in the usual colours first. The toolkit's applications swap their theme and draw everything again; `edit` and `counter` do the same; the terminal turns its background black but keeps its text 0xE0E8F0 (pale grey-blue), because the boot tests find the terminal's text by that colour. The high-contrast theme itself:

`gui/src/toolkit.rs:126-146`

```rust
    /// High contrast (K127): black, white and yellow - every text at
    /// the most contrast a screen has, the window with the keys in
    /// yellow, as the band.
    pub fn high_contrast(format: Format) -> Theme {
        let p = |r, g, b| format.pixel(r, g, b);
        let (black, white, yellow) = (p(0, 0, 0), p(0xFF, 0xFF, 0xFF), p(0xFF, 0xFF, 0x00));
        Theme {
            border: white,
            title_focused: yellow,
            title_unfocused: white,
            title_text: black,
            close: p(0xFF, 0x30, 0x30),
            close_mark: white,
            panel: black,
            text: white,
            button: black,
            button_pressed: p(0x40, 0x40, 0x40),
            button_edge: white,
            button_text: white,
        }
    }
```

**The magnifier** (`display zoom 2` or `3`) shows the part of the desktop round the pointer, each pixel a square, from the whole back buffer:

`user/src/bin/display.rs:1040-1057`

```rust
    /// The magnifier's view (K127): the part of the desktop round the
    /// pointer, `zoom` times bigger, the whole screen - and the arrow on
    /// it.
    fn present_zoomed(&mut self, mouse: &mut Mouse) {
        let screen = self.desktop.screen();
        let zoom = self.zoom as i32;
        let (width, height) = (screen.width as i32 / zoom, screen.height as i32 / zoom);
        let (x, y) = self.pointer_at;
        let left = (x - width / 2).clamp(0, screen.width as i32 - width);
        let top = (y - height / 2).clamp(0, screen.height as i32 - height);
        let scale = self.screen.scale * self.zoom;
        let back = self.back.image();
        self.screen.surface().copy_scaled_at(&back, Rect::new(left, top, width as u32, height as u32), scale, 0, 0);
        let s = scale as i32;
        mouse.arrow.show(&mut self.screen.surface(), (x - left) * s, (y - top) * s);
        let whole = Rect::new(0, 0, self.screen.fb.width, self.screen.fb.height);
        self.screen.touch(whole);
    }
```

Because every change redraws the whole magnified screen, a screenshot taken mid-copy can be torn. Entry 242 found this in `aarch64-gui-test` (4 pixels of one row out of 768) and fixed the test, not the display: it takes three pictures and passes if any one is all 2x2 squares. A person sees the next frame a moment later; a magnifier that drew wrong would be wrong in all three.

**The screen reader** (Ctrl+Alt+S or `display reader on`) came later, in entry 352, with a small speech synthesiser of TheTaaJ's own. The display decides what is said (the window that gets the focus, the menu, notifications, the system's screen) and sends it to the terminal, which has the voice (`Event::Speak`). It needs a sound card (`make run64 RUN_SOUND=pa`). Entry 284 had recorded that it waited for a voice.

**The display's words first** (reader-queue-1, K127). A screen reader's text goes stale as the user moves on, so newer text cuts off older. But a window's own text used to cut off the display's words too. A program that says its line as it gets the focus would leave the user hearing "Window: e" and then a line of a file, never sure where they were. Now there are two kinds of text:
- **The display's own words** (the focus, the menu, the system's screen, a notification) go as `Event::Speak`, and `taaj::speaker::say` says them at once. They cut off anything, and drop a window's text still waiting: that text was about what the user has just left.
- **A window's own text** (`Request::Say`, from the window with the focus) goes as `Event::SpeakAfter` (window event 19), and `say_after` says it. It never cuts off the display's words: it waits until they are said. A newer window's text still cuts off an older one.

Of each kind only the newest waits. The rule is `user/src/speaker_queue.rs`, tested on the host. The voice's rate, pitch and volume are settings, read and watched by the voice (voice-1, Track B's).

**A light theme** (desktop-4, K231): `Theme::light`, dark text on pale panels with the amber title bar kept, switched while running by `abi::display::THEME` (0 dark, 1 light) - from any window's `Request::Setting`; the settings window has a row for it, "Theme: dark / light" (theme-1). The display redraws its frames, panel and a pale desktop, and tells every window `Event::Light`, as it tells them `Contrast`. High contrast wins over both (`Theme::chosen`), and each program keeps both choices (`Looks`), so turning high contrast off goes back to whichever of light and dark was chosen. A host test holds every theme to WCAG's 4.5:1 for its text; it found the dark theme's unfocused title at 4.38:1, now 4.88:1.

**An accent colour** (look-1, `gui::accent`, docs/design/look.md): the focused window's title bar, edge and buttons, the start button, the focused task's mark and, in every toolkit program, the focus ring, the caret, selections and check boxes - amber until the user chooses one of eight (amber, blue, teal, green, purple, pink, red, graphite) or any `#rrggbb`. From Settings' Appearance page, `display accent NAME|#rrggbb`, or `search`'s "accent NAME"; display message 36 (`abi::display::ACCENT`, three bytes), window event 30 (`Event::Accent`), `TAAJ_WINDOW_ACCENT` for C. Any colour is allowed, so `Theme::accented` works out the rest: the text on it (the theme's navy, else white, else black - always at least 4.5:1), a lighter top and darker edge kept readable with that text, the unfocused selection moved until the selection's text reads on it, and `focus` - the accent made at least 3:1 against the window, the panel and the menu, for rings and marks (WCAG 1.4.11). High contrast ignores it. The system's own screens (the lock, Ctrl+Alt+Delete) and the notices keep the plain theme: the display keeps both (`theme`, `accented`). Kept by settingsd as `desktop.accent`, read untrusted and watched.

**Window shadows** (desktop-10, K231). Each window casts a soft shadow, right of and below its frame, over the windows and the desktop beneath it.
- **The shape:** the frame's shape moved 3 pixels right and down, fading to nothing 8 pixels out (`SHADOW`).
- **How it is drawn:** each pixel is mixed towards black by its distance from that core, at most 96 of 255. The fade uses the square of the distance, so no square root is taken.
- **When it is drawn:** the display draws it while composing, just before the window's frame, so the window lies on it. There is none in high contrast.
- **What it costs:** two bands of 8 pixels a window, only where a damaged rectangle reaches.
- **Damage covers it.** The desktop damages `Window::outer()`, the frame and its shadow, wherever it damaged the frame: opening, moving, closing, minimising, raising. So a window dragged away leaves no shadow behind, and one raised casts its shadow over the window it now lies above.
- **The composing shortcut** finds the top window by the same rectangle. A window whose shadow alone reaches a damaged rectangle never lets a lower window's content be copied there as if nothing lay over it.
- **The shadow is not part of the frame:** it takes no clicks, and cascading, snapping and maximising place frames as before.

**Translucent windows** (desktop-17, K231). A window's content may let the windows and the desk behind it show through.
- **Asked for by the program:** `Window::opacity(n)` (window request 15, `Opacity(n)`), 255 solid, as every window starts. `search` asks for 247, so a little of the desk shows behind it.
- **In steps:** the display takes the nearest of 16 steps of 8 below 255 (`gui::desktop::opacity`), from 255 down to 135. Steps, so that the four spare bits of a kept window's byte 13 hold it exactly, and a display started again (K204) shows it as it was.
- **Never below 135, a little over half:** a window the user can hardly see, laid over another program's, could take the clicks and keys meant for that one. Any value is taken, and the low ones are raised to 135.
- **Only the content:** the title bar and the border stay solid, so whose window it is stays plain; its shadow is drawn as before.
- **How it is drawn:** while composing, bottom to top, the content is mixed over what is drawn below it by then (`gfx::Surface::blend`, each channel in the screen's own bits, as `Format::mix` mixes). Everything under a damaged rectangle is drawn again each time, so nothing is mixed twice. The composing shortcut, which copies only the top window's content when it covers the whole rectangle, is not taken for a translucent window. Only the damaged rectangle is mixed. For the screen's usual formats, whose channels are whole bytes, two channels are mixed in one multiplication (`mix_bytes`), giving the same pixels as `mix`: a full 1920 x 1080 window takes about 2.5 to 4 ms on the host, against 5 to 8 with three divisions a pixel.
- **High contrast wins:** with it on, every window is solid.

**Window animations** (desktop-18, K231). Opening, minimising and restoring a window are shown, not just done.
- **Opening:** the new window's content fades in over 150 ms; its title bar and border are there, solid, at once.
- **Minimising:** an outline, two pixels of the theme's title colour, shrinks from the frame into the window's task bar button.
- **Restoring:** an outline grows from the button to the frame, and the content fades in.
- **Only drawing:** the desktop's state changes at once, as before. A window takes keys and clicks from the first moment, and one minimised takes none. Nothing in delivering input asks about animations.
- **From the clock, frames skipped:** each frame shows the moment it is drawn at (`gui::animation`, nanoseconds from `taaj::monotonic_ns`), eased out (fast, then settling). A frame is drawn each tick (10 ms) while one runs, after the batch of input is taken. A display that was busy draws the state of now, never the frames it missed.
- **Off:** with reduce motion (`abi::display::REDUCE_MOTION`, display message 24; `search`'s "reduce motion on") or high contrast. Turning either on ends those running and draws the screen again.
- **Reduce motion is kept** in the machine's settings, `desktop.reduce-motion` (`on` or `off`), so it holds across a display restart and a boot. The display reads it from settingsd as it starts, without waiting: the answer comes in its loop, and until it does no animation starts. It also watches the setting, so a change from anywhere takes effect at once. The value is read untrusted: anything but `on` or `off` is refused, logged, and leaves motion off. If settingsd is started again, which drops its watches, the display watches again and reads the value back, after 2 s and then gaps doubling up to 60 s. That is `taaj::settings::Watched`, one helper for every program that watches a setting, with the rule in `taaj::settings::Retry`.
- **What a frame costs** is logged when the last animation ends: `[display] animations ended: N frames, S skipped, longest X us, mean Y us`. On the host, a frame of a fading 800 x 600 window costs about 1 ms, and a full 1920 x 1080 one about 5.5 ms (desktop-18's journal).
- **Not animated:** windows put back after a display restart (K204), and the input method's window, which comes and goes with Ctrl+Space.

**Moves with no button held** (desktop-11). Until now a window heard of the pointer only from a press in it until all buttons were up: the grab. A terminal whose program asks for xterm's any-motion mode (1003), or a drawing program's hover, needs the moves in between too.
- **Opting in:** a window asks with `Request::Motion(true)` (`taaj::window::Window::motion`). Every window starts with it off, so ordinary windows are not sent a message for every pixel the pointer crosses.
- **What it gets:** the moves over its content, never its frame, as the same `Event::Pointer` it already reads, with `buttons` 0. A program that asked needs nothing new to read them.
- **Who decides:** the window manager, as it decides every delivery. The desktop answers a hover with `Response::hover`, apart from `deliver`, and the manager answers with `Decision::Hover`. They are not sent while the menu is open over the windows, nor while a button pressed outside every window is held.
- **One a frame:** the display holds the last hover of a batch and sends it once the batch is read. A press or a release sends the held move first, so a program sees moves and buttons in the order they came.
- **Kept:** the flag is in the window's kept state (byte 13's second bit), so a display started again keeps sending the moves. A new window manager is told it after each window's `Existing`.

**The display's own state is kept too** (desktop-19, K204's rest). High contrast, the light theme, the screen reader, the magnifier's zoom, the pointer's acceleration and the desktop shown are left in the display's hold as five bytes, `gui::desktop::Session` (a version byte first), and kept again at every change. A display started again reads them before it takes back its windows. Bytes it can't read are let go, and it starts as it always has. Reduce motion is kept in settingsd instead. Each kept window is then told every one of those settings and sent `Event::Redraw` (window event 20), asking it to draw everything again. Before, a `Contrast(false)` stood in for that, which only `taaj::app`'s programs answered. A program that doesn't know `Redraw` keeps showing the pixels the display kept until it draws next.

**Kept windows keep their desktop** (desktop-16, K233). A window kept across a display restart (K204) comes back on its own virtual desktop, not the one shown. Its kept bytes carry it in byte 13's third and fourth bits, beside minimised and motion, and a display before desks wrote 0 there, the first. Sending a window to another desktop keeps it again.

**Searching the menu** (desktop-12, K233). With the panel's menu open (a click on "TheTaaJ", or Ctrl+Escape), typing narrows its programs.
- **Typing:** letters, and digits after the first letter, search the programs. Backspace takes one back. Up and Down move the chosen row, going round from the last to the first, and Enter starts the chosen program. A digit typed first still chooses that row, and Escape closes the menu as before.
- **The order** (`gui::launcher`, tested on the host): names that start with what was typed come first, then those with a word that starts with it, then those that have it anywhere, then those that have its letters in order with others between ("fm" finds fileman). Ties keep the menu's order, and case is ignored.
- **Drawing:** each row shows a program found, the chosen row outlined, and rows with nothing found left empty. The menu's button shows "Search: cal_", or "Type to search" before anything is typed.
- **Who does what:** the window manager keeps the menu's rows as they were and decides clicks, digits and Enter by row (Enter goes to it as `Choose`). The display turns the row back into the program it shows, so a click, a digit and Enter always start what the row says.
- **Cleared when the menu opens, not when it closes:** the manager closes the menu before it says which row was chosen.
- **The screen reader** says each change: the chosen program and its place ("calc, 1 of 2"), or "nothing found for zz".

**Searching files and settings** (search-1, K233). `search [TEXT]` is a window that finds files by their names, and the settings by their words. It is a program of its own, not part of the menu: finding files means reading the disk, and the display never waits on the disk while it draws.
- **The disk, listed once:** at its start, breadth first from `/`, so the nearest files come first (`gui::launcher::walk`). It stops at 4000 entries or 8 directories down, and says so ("the nearest"). `/dev`, `/proc` and `/mnt` are listed but not gone into: they are devices, processes and other disks, and each listing of them asks a service of its own. Ctrl+R lists the disk again.
- **Typing** narrows what was found, ranked as the menu ranks (`gui::launcher::ranked`), each file by its own name: "pics" finds the directory `/docs/pics/`, not the files inside it. The settings come first ("contrast on" finds "setting: high contrast on"). At most 200 rows are shown, with the count of all.
- **Up, Down, Page Up and Page Down** choose while the typing field keeps the keys. **Enter**, or a click on the chosen row, does what the row is:
  - a setting is asked of the window server, as the settings window and the shell's `display` ask it, and search stays open for the next;
  - a file opens in the program for it (`gui::launcher::opener`): a directory in `fileman`, a PNG or JPEG in `view`, a WAV in `player`, an HTML page in `browse`, anything else in `edit`. It is started through init (`taaj::start`), with that program's own manifest, and search closes.
- **Rights** (`user/manifests/search.manifest`): windows, files, and init to start the opener. It is given no `tmp`, `dev` or `mnt`.
- **The screen reader** says the count and the first found ("3 found, /docs/a.txt"), or "nothing found for zz", and the setting chosen.

**A wallpaper** (desktop-13, K231). A picture under the windows, from the panel's band down to the desk's foot.
- **Given by a program, not read by the display:** the display never reads the disk. A program sends the picture's pixels with `Window::wallpaper`: window request 13, `Wallpaper { width, height }`, with a memory object. `view`'s `w` key gives the picture it shows, made no bigger than 1920 x 1200 first.
- **Sealed and mapped, not copied:** `Window::wallpaper` seals the memory object (J58), so its pixels can't change, and hands the display a read-only copy of the handle. The display maps it and draws from it in place, costing it no memory of its own, and the giving program may end. A new wallpaper unmaps and closes the old one.
- **Cover, not stretch:** the picture is made as big as the desk needs with its proportions kept. The middle is shown, and what is beyond the desk's sides is cut (`gui::wallpaper::cover`, host-tested), as other desktops' "fill" does. Each pixel is read from the nearest picture pixel as the desk is drawn.
- **High contrast wins:** with it on, the desk stays plain black.
- **Taking it away:** 0 x 0 (`Window::wallpaper(None)`), which `view`'s `W` and `search`'s "wallpaper none" send. The theme's gradient comes back.
- **Any window may set it.** It is drawn under every window and the band. The system's own screen (Ctrl+Alt+Delete, K125) and the lock draw their own backgrounds over everything, so a wallpaper can't pose as them.
- **Kept across a display restart** (desktop-16): the wallpaper's sides and memory are left in the display's hold (K204) under `wallpaper`. A display started again maps them and shows the picture, even if the program that gave it has ended. Taken away, it is forgotten there too.

**Drag and drop** (desktop-14, K233). Text dragged from one window and let go over another arrives there as a paste.
- **Started by the program, on the user's own press:** a program asks for a drag (`Window::drag`, window request 14, `Drag(length)` with a sealed memory object). It does so once the left button, held in its window, has moved 8 pixels (`gui::drag::far_enough`), so that a shaky click stays a click. The display takes it only from the window its held press goes to (the one `Deliver` reports go to until the release). A program can't start a drag without the user's press, and a second drag waits for the first to end.
- **Shown by the pointer:** a label with the text's first line, at most 28 characters, below and right of the arrow, kept on the screen (`gui::drag::label`, `label_rect`).
- **Let go over another window's content:** that window is sent the text as `Event::Paste`, as a Ctrl+Shift+V would send it, and its focus doesn't change. The window under the pointer is found in the display's copy of the desktop, as the wheel's is.
- **Let go elsewhere** (the desk, a frame, the same window) **or Escape:** nothing is dropped, and the log says why.
- **Never a control character:** a drag whose text holds one is never started and never taken (`gui::drag::safe`). That covers a newline, a tab, an escape, DELETE, the C1 codes, and text that isn't UTF-8. A terminal turns a pasted newline into Enter, so a file named with a newline and a command, dropped on a shell, would run the command. The text is refused whole, not cleaned. The drop's message is built by the same function as Ctrl+Shift+V's paste (`gui::drag::as_paste`).
- **fileman** drags a row's file as its full path. Let go over a terminal, the path is typed at the prompt; over `edit`, it goes in at the cursor.
- **The screen reader** says "dragging ..." and "dropped on ...", or "nothing dropped".

**The Super key** (desktop-15, K233). Either Super (Windows) key is the display's own with the arrows.
- **Super+Left / Super+Right:** the window with the focus snapped to the left or right half below the panel, as a drag let go at that edge snaps it. **Super+Up:** all the room below the panel (`Snap::Full`). **Super+Down:** a snapped or maximised window put back where it was before, and any other put away. The display passes them to the window manager (`Shortcut::Snap`, `Shortcut::Unsnap`), which decides them as it decides drags. Not while a window is moved or resized by keys.
- **Super alone**, pressed and let go with no key between, opens the panel's menu, as Ctrl+Escape does. The release still goes to the window that heard the press.
- **For programs:** `SUPER` (8) joins SHIFT, CONTROL and ALT in a key's modifiers. The arrows with Super never reach a window.
- **Where the code comes from:** USB keyboards gave Super as 125 and 126 already. The PS/2 decoder now reads E0 5B, E0 5C and the menu key's E0 5D as 125, 126 and 127 (`input::evdev`), as `Key::Unknown`, so a terminal is sent no bytes for them. Virtio keyboards go through the same table.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Contrast inside windows | Every window told (`Event::Contrast`), each program redraws in `Theme::high_contrast` (entry 240) | Only the frames (entry 229): the part of the screen people read most stayed as it was |
| The terminal's text in contrast | Kept 0xE0E8F0 on black | White: every boot test that counts text lines by colour would depend on contrast being off |
| A torn zoom picture | The test takes three pictures, one must be whole (entry 242) | Changing the display: a person sees the next frame at once; the tearing was the test's problem |
| The magnifier's view | Copied from the whole back buffer, scaled (`copy_scaled_at`) | A second composition per frame at the zoomed size: more code for the same pixels |

### See it work

`make gui64-test`: `[display] high contrast told to 2 windows`, `[counter] high contrast on`, `[term] window 1: high contrast on`, and `off` after; the picture `build/gui64.log.contrast.ppm` shows counter and the terminal black inside (entry 240). `make aarch64-gui-test` writes `build/aarch64/gui.log.zoom.ppm`, `.zoom-b.ppm` and `.zoom-c.ppm`; a torn one is reported as `zoom: torn, and another picture whole: ...` (entry 242). By hand: `display contrast on`, then open `calc` or `edit note`; `display zoom 2`, `display zoom 1`.

### Keys for hands that cannot chord, keep still or steer a mouse

X11's AccessX and Windows have four keyboard aids; TheTaaJ has all four, in `input::access` and `input::mousekeys`, pure state machines tested on the host with the time passed in. Each is off until turned on, and off it changes no key. Once turned on - from the shell, from the settings window's "Keyboard access" page, or by its keyboard shortcut - it stays on across boots (k127-settings-1): the display keeps the four in the machine's settings as one value, `desktop.access` (`off`, or for example `sticky,slow-300,mousekeys`; delays in milliseconds), and reads it back when it starts. A value that does not read exactly - the file is anyone's who may change settings - is refused whole and the aids are left as they are.

| Aid | What it does | Turned on by |
|---|---|---|
| Sticky keys (access-keys-1) | A modifier pressed and let go alone holds for the next key; twice locks it | `display sticky on`, Shift five times, `settings` |
| Slow keys (access-keys-1) | A key counts only once held 300 ms | `display slowkeys on\|MS`, the right Shift held 8 s, `settings` |
| Bounce keys (bounce-mouse-keys-1) | A key pressed again within 300 ms of its own release is ignored, press and release (X's `debounce_delay`) | `display bouncekeys on\|MS`, `settings` |
| Mouse keys (bounce-mouse-keys-1) | The keypad moves the pointer: 8 2 4 6 and the diagonals 7 9 1 3, 5 clicks, + clicks twice, / * - choose left, middle, right, 0 holds the button, . lets go | `display mousekeys on`, Shift+Alt+NumLock, `settings` |

The search finds all four ("mouse keys on"). Mouse keys moves the pointer one pixel at once, then after 160 ms every 40 ms, faster each time along X's curve (`max_speed * (n / time_to_max) ^ 1.5`), up to 30 pixels a move after 30 moves: X's `MouseKeysAccel` with its defaults. Its moves and clicks go through the same path as a mouse's reports, so windows see ordinary pointer events. While it is on, the keypad no longer types digits.

Its speed is a setting (m8-small-1): `display mousekeys speed N`, the settings window's "Mouse speed" row, or the search ("mouse keys fastest"). N is 0 to 4, and 2 is X's own curve. Level 0 reaches 10 pixels a move after 60 moves, for a hand that places the pointer to the pixel. Level 4 reaches 60 pixels after 10 moves, to cross a big screen. A move under way goes on from as far along the new curve as it was along the old one. The speed is kept in `desktop.access` as `mousespeed-N`, and only when it is not 2, so each state has one value.

With sticky keys on, the panel shows what it holds (m8-small-1). Left of the power indicator and the clock it shows S, C, A and W, for Shift, Control, Alt and Super. A letter shows while that modifier is latched, and a bar under it means it is locked. The indicator is there only while sticky keys is on, and the task bar makes room for it as it does for the power indicator. Each change is also said: `[display] sticky keys: Shift latched` in the log, and aloud with the screen reader on ("Shift latched.", "Shift locked.", "Shift off."). So someone who cannot see the panel knows that the next key will be typed with Shift.

The screen reader's voice has a page in `settings` too: "Voice", beside "Volume and mute". It sets the speed (slow, normal, fast, fastest), the pitch (low, normal, high) and the loudness (quiet, normal, loud). Each button writes `speech.rate`, `speech.pitch` or `speech.volume` to the machine's settings. The speaker watches these (voice-1), so the next words are in the new voice, and it is the voice at the next start. The page shows what is kept, read the way the speaker reads it.

### Read more

- [229 The panel, notifications, and keys the system keeps](../docs/journal/229-panel-and-trusted-path.md)
- [240 High contrast inside the windows](../docs/journal/240-app-contrast.md)
- [242 Pictures taken before, or during, the drawing](../docs/journal/242-zoom-tear.md)
- [352 A voice, and the screen reader](../docs/journal/352-desktop-2.md)

## A toolkit and the first applications

### The idea

A **toolkit** (or widget library) is the set of building blocks applications are made of: buttons, labels, text fields, lists with scroll bars, menus, dialogs, and a **layout** system that cuts a window into rows and columns. Each **widget** keeps its own state (pressed or not, where its cursor is), draws itself with the theme, and says what happened ("clicked", "chosen"). A **form** moves the keyboard's focus between widgets (Tab forward, Shift+Tab back). Without a toolkit every program redraws the same button logic and gets it slightly wrong.

### An analogy

A toolkit is a box of standard building bricks: every house built from them has doors that open the same way. The analogy stops at behaviour: a brick has no rules, while a button here has a precise rule for what counts as a click.

### How TheTaaJ does it

The first toolkit (entry 067, `gui::toolkit`) had a `Theme`, a window frame, a `Label` and a `Button`. A button's click rule: pressed over it, and let go over it. Its first version counted a press that began beside the button and was let go on it; the host test `a_button_clicks_only_if_let_go_over_it` caught that before anything booted:

`gui/src/toolkit.rs:358-377`

```rust
    /// The pointer at (x, y) - the window's coordinates - with `buttons`.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> Press {
        let over = self.rect.contains(x, y);
        let down = buttons & LEFT != 0;
        let was = self.pressed;
        if down && !self.down {
            // The left button just went down: a press of this button
            // only if it is over it.
            self.held = over;
        }
        self.down = down;
        if !down {
            let clicked = self.held && over;
            self.held = false;
            self.pressed = false;
            return if clicked { Press::Clicked } else if was { Press::Changed } else { Press::None };
        }
        self.pressed = self.held && over;
        if self.pressed != was { Press::Changed } else { Press::None }
    }
```

`self.held` remembers whether the left button went down over this button; only the report where the left button *goes* down (`down && !self.down`) can start a press.

Entry 231 added `gui::widgets`: layout, a text field, a list with a scroll bar, a menu, a dialog, a form; entry 239 added a menu bar, a tree and a dialog with a text field. Layout cuts a length into fixed parts and shares, the last share taking what rounding leaves, so nothing is a pixel short:

`gui/src/widgets.rs:38-72`

```rust
fn split(length: u32, sizes: &[Size], gap: u32) -> Vec<(u32, u32)> {
    let gaps = gap * (sizes.len() as u32).saturating_sub(1);
    let fixed: u32 = sizes.iter().map(|s| if let Size::Fixed(n) = s { *n } else { 0 }).sum();
    let shares: u32 = sizes.iter().map(|s| if let Size::Fill(n) = s { *n } else { 0 }).sum();
    let left = length.saturating_sub(fixed + gaps);
    let mut at = 0;
    let mut given = 0;
    let mut out = Vec::with_capacity(sizes.len());
    let last_fill = sizes.iter().rposition(|s| matches!(s, Size::Fill(_)));
    for (n, size) in sizes.iter().enumerate() {
        let part = match *size {
            Size::Fixed(pixels) => pixels,
            // The last share takes what rounding left over.
            Size::Fill(_) if Some(n) == last_fill => left - given,
            Size::Fill(share) => {
                let part = if shares == 0 { 0 } else { left * share / shares };
                given += part;
                part
            }
        };
        out.push((at, part));
        at += part + gap;
    }
    out
}

/// `area` cut into rows, top to bottom, `gap` apart.
pub fn column(area: Rect, sizes: &[Size], gap: u32) -> Vec<Rect> {
    split(area.height, sizes, gap).into_iter().map(|(at, h)| Rect::new(area.x, area.y + at as i32, area.width, h)).collect()
}

/// `area` cut into columns, left to right, `gap` apart.
pub fn row(area: Rect, sizes: &[Size], gap: u32) -> Vec<Rect> {
    split(area.width, sizes, gap).into_iter().map(|(at, w)| Rect::new(area.x + at as i32, area.y, w, area.height)).collect()
}
```

`Size` is an enum with data: `Fixed(u32)` or `Fill(u32)`. `iter().map(...).sum()` adds up the fixed sizes; `rposition` finds the last `Fill`. Each widget is pure logic tested on the host; `taaj::app::App` (in `user/src/app.rs`) does what every application's window does: turns events into keys (the editor's own decoder), pointer reports and Escape, and swaps the theme on `Contrast`.

**The applications** (entry 231), all in the panel's menu except `view`, which needs a file:

| Program | What it does |
|---|---|
| `calc` | A calculator: buttons or keys; Enter or = works out the sum with the usual precedence (`gui::calc`, 64-bit floating point, twelve significant digits) |
| `settings` | The pointer's speed, high contrast, the theme (dark or light), the magnifier, the keyboard's layout (us, dvorak and colemak, a row of more: de, fr, uk, es, it, and one of others: ch, se, fi, pt, ru), each sent to the display as `Request::Setting` (preferences, any window may ask) |
| `view [FILE]` | A PNG or JPEG fitted to the screen; `+` at its own size, the arrows to move, `-` back; without FILE (and `o`), picked in the file chooser |
| `fileman [DIR]` | Entries with icons, a preview of the selected one; Enter goes in, Backspace up, Delete removes after a dialog asks |
| `counter` | The first window program (entry 067): a count and two buttons |

Pictures come from the `image` crate, TheTaaJ's own PNG and JPEG decoders (DEFLATE, every PNG colour type and filter, baseline and progressive JPEG), with every size bounded before memory is taken and fuzz targets for both. The icons (`user/icons/`: folder, file, picture, 16 x 16) are PNGs drawn pixel by pixel by `tools/make-icons.py` (entry 239).

**A media player** (desktop-5, K236): `player FILE` plays a WAV file in a window, with Play/Pause and Stop. `player` alone asks the file chooser for the file (chooser-media-1). It has no thread: it sends the card one message of samples, then looks for a window event without waiting (`Window::event_by(now)`), so the card's own pace - it takes a message when it has room - keeps the window answering. The WAV header is read by `taaj::wav`, shared with `play`.

**Films** (video-1, K236): `video FILE` (or `video` alone, the film picked in the file chooser - chooser-media-1) plays an AVI of Motion JPEG frames, each frame a JPEG the image crate already decodes, with its PCM sound.
- **The file is not trusted, and never read whole.** `image::avi` reads the headers, then one chunk at a time through the file service, into one buffer used again and again. A film of any length plays in the memory of its biggest frame.
- **Every size is checked first.** Each chunk and each index entry is checked against what holds it before anything is read. A frame is at most 4K (3840x2160 pixels) and 8 MiB of JPEG; there are at most 8 streams; the frame rate is 1 to 120 a second; the sound is 8 to 192 kHz, one or two channels, 8 or 16 bits.
- **Fuzzed:** the AVI reader and the JPEG decoder (`tools/fuzz.sh run 600 avi jpeg`).
- **The clock keeps the time.** Frame n is due n frame-times after the start. An early frame waits, the window still answering. A frame already a frame-time late is passed over without being decoded, so a slow machine shows fewer frames but never drifts behind the sound.
- **Keys:** space pauses and plays, Escape stops, Left and Right go back or on 10 s by the file's index.
- **The test film is made, not downloaded:** `tools/make-test-avi.py` (`make test-clip`) writes real baseline JPEGs whose 8x8 blocks are each one colour, so it needs no DCT and nothing outside Python.

**A drawing program** (paint-1, K236): `paint FILE.png [WIDTHxHEIGHT]` paints on a picture with the mouse and saves it as a PNG.
- **The canvas is bounded** (`gui::canvas`, host-tested): at most 1920x1200 pixels and 4096 a side. A PNG bigger than that is refused when opened, not made smaller, because saving it would lose what was there. A PNG is read within the decoder's own limits first.
- **Undo is bounded too:** each stroke keeps only the rectangle it changed, as it was before. At most 64 strokes and 16 MiB are kept; the oldest go first.
- **The brush** is round, radius 0 to 32 (`[` and `]`). A dab is put at every pixel along the pointer's path, so a fast drag leaves no gaps. The bar at the top holds eight colours (clicked, or keys 1 to 8).
- **PNG is written by TheTaaJ's own encoder** (`image::png::encode`, `image::deflate`): one DEFLATE block of the fixed Huffman codes with greedy LZ77, a filter chosen per row, RGB when every pixel is opaque. A white 1024x768 canvas with a line across it is under 40 KB. Host tests read every written file back with the decoder; the `png_encode` fuzz target writes random pictures and requires the same picture back.
- **Saving cannot lose the picture:** the PNG is written to `FILE.saving`, then renamed over `FILE` in one step. TaajFS's rename replaces a file in one commit, and that commit carries every write held before it, so a crash leaves either the old picture or the new one. The file written beside is the *target's*: a FILE that is a symbolic link is followed first, so the link stays, and the old file's mode and attributes are put on the new one before the rename (`fileserver::save`, chooser-1) - the file chooser saves the same way.
- **Which file:** the one named on the command line, as `edit` does - or, with no FILE (`paint`, `paint 800x600`), one picked in the file chooser (chooser-1, below): then `paint` has no files at all.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where widgets live | `gui::widgets`, pure logic tested on the host (entry 231) | Inside each program: each new application would redo a text field's cursor and a list's scrolling |
| A button's click | Pressed over it and let go over it (entry 067) | Any release over it: a press that began beside it would count |
| Image decoders | Our own, every read checked, sizes bounded (entry 231) | A ported C library: a large unaudited parser for files anyone may write |
| Starting programs from `fileman` | Not done: it previews a picture instead of starting `view` | A program starting another: only the shell may |

### See it work

`make edit64-test` also runs the applications; it requires (from `edit-test.sh`) `[calc] 12+3*4 = 24`, `[view] pics/pic.jpg: 37x29, shown at 37x29` and `[fileman] /pics: 4 entries`. By hand in `make run64`: click "TheTaaJ" in the band and choose calc, fileman or settings; Tab moves between buttons and fields, Enter presses. On the host: `cd gui && cargo test` (widgets, calculator), `cd image && cargo test`.

### Read more

- [067 Windows](../docs/journal/067-windows.md)
- [231 A toolkit, pictures, and the first applications](../docs/journal/231-toolkit-and-applications.md)
- [239 Windows moved by keys, a menu bar and a tree, dialogs that ask, icons](../docs/journal/239-keys-and-toolkit.md)

## The text editor

### The idea

A text editor keeps text in memory, a **cursor** in it, and a **view** (the part shown), and turns keys into changes. Design questions:

- **The text's structure.** One long string makes every insertion move the rest of the file. Editors use a list of lines, a **gap buffer** (a hole kept at the cursor) or a **rope** (a tree of pieces).
- **Characters, not bytes.** UTF-8 stores "é" in two bytes and "€" in three. A cursor counted in bytes must always land on a character's start.
- **Undo and redo**: each change recorded with enough to reverse it. Typing a word is usually one undo step, not one per letter.
- **Selection**: the text between an **anchor** and the cursor, made with Shift and a move or by dragging.
- Keys arrive as terminal bytes, including escape sequences, so they must be parsed back into keys.

### An analogy

The undo list is a ledger of every change with how to reverse it: "wrote 'hello' at line 2", "erased 3 letters at line 5". Undoing reads the ledger backwards. It stops being like a ledger in one way: redo entries are thrown away as soon as a new change is written, because the old future no longer fits.

### How TheTaaJ does it

`edit FILE` (entry 068) is a program with a window; all the deciding is in `gui::text`, tested on the host. The text is `Vec<Vec<char>>`: a list of lines, each a list of `char`s (Rust's `char` is a whole Unicode character, 4 bytes), so a column is an index. A file is the lines joined by `'\n'`, read with `split('\n')`, not `lines()`, so a final newline survives every save (a 300-line file ending in a newline opens as 301 lines). A file that is not UTF-8 is refused, and files over 1 MiB too.

**Keys from bytes.** `gui::text::Keys` is a small state machine: `ESC [` sequences become arrows and page keys, and UTF-8 lead bytes collect their continuation bytes:

`gui/src/text.rs:142-182`

```rust
    fn ground(&mut self, byte: u8) -> Option<Key> {
        // In the middle of a character, only its continuation bytes
        // belong; anything else means the character was cut short, and
        // what came of it is dropped.
        if self.need > 0 {
            if byte & 0xC0 == 0x80 {
                self.utf8[self.have] = byte;
                self.have += 1;
                if self.have < self.need {
                    return None;
                }
                let character = core::str::from_utf8(&self.utf8[..self.need]).ok().and_then(|s| s.chars().next());
                self.need = 0;
                return character.map(Key::Char);
            }
            self.need = 0;
        }
        match byte {
            b'\n' | b'\r' => Some(Key::Enter),
            0x08 | 0x7F => Some(Key::Backspace),
            b'\t' => Some(Key::Tab),
            0x1B => {
                self.state = State::Escape;
                None
            }
            1..=26 => Some(Key::Control(b'a' + byte - 1)),
            0x20..=0x7E => Some(Key::Char(byte as char)),
            // The first byte of a longer character: how long it says.
            0xC2..=0xF4 => {
                self.utf8[0] = byte;
                self.have = 1;
                self.need = match byte {
                    0xC2..=0xDF => 2,
                    0xE0..=0xEF => 3,
                    _ => 4,
                };
                None
            }
            _ => None,
        }
    }
```

`0xC2..=0xDF` is an inclusive range pattern. A byte that is not a continuation in the middle of a character drops the cut-short character. Entry 068's mutation testing showed the first test of this was too weak: it only checked the moment of the break, not that a stray continuation byte *afterwards* could not complete the old character.

**Undo and redo (entry 228).** Every change goes through two primitives, put text in and take text out, each recorded as a `Change`:

`gui/src/text.rs:216-230`

```rust
/// One change to the text, kept to be undone (J49): text put in at
/// `at`, or taken out from there - a line's end is '\n' in `text`. And
/// where the cursor was before it and after it, to put it back.
#[derive(Clone, Debug)]
struct Change {
    inserted: bool,
    at: Place,
    text: Vec<char>,
    before: Place,
    after: Place,
    /// Undone with the change before it, as one: a selection typed over
    /// is taken out and the key put in, and Ctrl+Z puts both back.
    with_previous: bool,
}

```

A letter typed right after another, where it ended, joins the last change, so Ctrl+Z takes back a word; a space ends a word:

`gui/src/text.rs:1292-1308`

```rust
    fn type_char(&mut self, c: char, typing: bool) {
        let joined = self.delete_selection();
        // A letter typed straight after another, where it ended, joins
        // its change: Ctrl+Z takes back the word. A space ends a word.
        let joins = typing && !joined && self.undo.last().is_some_and(|last| last.inserted && last.after == (self.row, self.column) && !last.text.ends_with(&[' ']));
        if joins {
            let at = (self.row, self.column);
            self.insert_at(at, &[c]);
            let change = self.undo.last_mut().expect("checked");
            change.text.push(c);
            change.after = (self.row, self.column);
            self.redo.clear();
        } else {
            self.put(&[c], joined);
        }
        self.typing = true;
    }
```

Undo pops changes, applying each backwards, and continues while a change was marked `with_previous` (a selection typed over is two changes undone as one):

`gui/src/text.rs:1479-1496`

```rust
    fn undo_one(&mut self) {
        let mut undone = 0;
        while let Some(change) = self.undo.pop() {
            self.apply(&change, true);
            let with_previous = change.with_previous;
            self.redo.push(change);
            undone += 1;
            if !with_previous {
                break;
            }
        }
        if undone == 0 {
            self.set_message("nothing to undo");
        } else {
            self.action = Some("undone");
        }
        self.after_history();
    }
```

The text as saved is remembered by where the undo list stood (`saved_at`), so undoing back to it clears `[modified]`. At most 1000 changes are kept.

Entry 228 also added selection (Shift with a move, a drag, Shift-click, Ctrl+A), cut, copy and paste through the display's clipboard, find (Ctrl+F, Ctrl+N), go to line (Ctrl+L) and wrapping (Ctrl+W). Entry 239 gave `edit` a menu bar (File, Edit, Search; F10 opens it) and asks find and go-to in dialogs; the text area became 76 x 23 to keep the window at 924 x 512. Since entry 243 the cursor moves by clusters and columns are counted in cells (next section). The complete key list is in `docs/using-taaj.md`.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The text in memory | A list of lines, each a `Vec<char>` (entry 068) | One `String`: every insertion moves the rest, columns are byte offsets. A gap buffer or rope: faster for huge files, more to explain; journal entries are small |
| Splitting lines | `split('\n')`, joined back with `'\n'` | `lines()`: drops the final newline, so a file would change on every save |
| Not UTF-8 | Refused | Edited as bytes: every non-ASCII character split into pieces |
| Tab | Spaces to the next multiple of 4 | A tab character: one character as wide as several cells, so cursor and screen columns would differ |
| Leaving with unsaved changes | Warn; a second Ctrl+Q (or close box) drops them | Saving without asking: Ctrl+Q would no longer mean "throw it away" |
| Redrawing | Only the rows the editor marks, one DAMAGE | The whole window per key: 924 x 512 pixels copied twice for one letter |
| Undo granularity | Letters typed in a row join one change (entry 228) | One change per letter: Ctrl+Z takes back a letter at a time |

### See it work

`make edit64-test` and `make aarch64-edit-test` type into a new file and a 300-line one, read the saved files back off the disk on the host and compare them byte for byte. Lines required (from `edit-test.sh`): `[edit] new file note`, `[edit] window 2 open, 924x512: 76 x 23 characters`, `[edit] saved note: 22 bytes, 2 lines`, `[edit] view from line 23`, `[edit] view from line 45`, `[edit] unsaved changes: ctrl+q again to drop them`, `[edit] copied 26 bytes`, `[edit] undone: cursor at line 2, column 1, 3 lines`, `[edit] found: cursor at line 3, column 6, 3 lines`, `[edit] cut 10 bytes`, `[edit] saved utf8: 65 bytes, 3 lines`.

By hand in `make run64`: `edit hello.md`, type, Ctrl+S (`saved, N bytes` in the status line), Ctrl+Q; then `cat hello.md`. On the host: `cd gui && cargo test` (the `text` tests, e.g. `undo_takes_back_a_word_and_redo_does_it_again`).

### Read more

- [068 A text editor](../docs/journal/068-text-editor.md)
- [228 The editor grows up, and text beyond ASCII](../docs/journal/228-editor-and-text.md)
- [239 Windows moved by keys, a menu bar and a tree, dialogs that ask, icons](../docs/journal/239-keys-and-toolkit.md)

## Text in every language

### The idea

Drawing text in every language needs several layers:

- A **glyph** is the picture of a character (or of several). A **font** is a set of glyphs. **TrueType** fonts store each glyph as **outlines**: closed contours made of straight lines and **quadratic Bézier curves** (curves pulled towards "off-curve" control points). **Rasterising** turns an outline into pixels at a given size; **anti-aliasing** gives edge pixels a **coverage** between 0 and 255 (how much of the pixel the glyph covers) and mixes the colour in proportion.
- **Fallback**: no single font has every character, so several are tried in turn.
- A **grapheme cluster** is what a reader sees as one character: a letter and its accents, or an Indian syllable made of consonants joined by a **virama** with vowel signs around them.
- **Wide characters**: Chinese, Japanese and Korean characters take two cells of a terminal; marks take none.
- **Shaping** turns a run of characters into the glyphs that draw it and their positions, using the font's OpenType tables (**GSUB** substitutes glyphs, **GPOS** positions them). Devanagari moves a vowel sign before its consonant and makes conjuncts; Arabic letters take an initial, medial, final or isolated form depending on their neighbours.
- **Bidi**: Hebrew and Arabic run right to left. Unicode's **Bidirectional Algorithm** (UAX #9) gives each character an **embedding level** (even: left to right; odd: right to left) and reorders a line for display; brackets are **mirrored** in right-to-left runs.

### An analogy

Shaping is like a calligrapher copying a word: the letters on the list are the same, but the pen joins them, swaps some for ligatures, and puts a vowel mark before the consonant it follows in speech. Bidi is like a bilingual sign where the Hebrew reads from the right and the phone number in it still reads from the left. Neither analogy covers the cell grid: a terminal must also fit all of this into fixed-width boxes.

### How TheTaaJ does it

**Entry 228** kept ASCII in the bitmap font (so every picture the tests compare stayed the same) and drew everything else with TrueType glyphs. The new crate `ttf` reads the font's tables (`head`, `maxp`, `cmap`, `loca`, `glyf`, `hhea`, `hmtx`) with every read checked: a broken font is a missing glyph, never a panic. The rasteriser uses the accumulation method of Raph Levien's font-rs: each edge adds the exact area it leaves in each pixel it crosses, and a running sum turns those into coverage. The sum runs through the whole bitmap, not row by row:

`ttf/src/lib.rs:892-904`

```rust
    /// The sum runs on through the whole bitmap, not row by row: what an
    /// edge leaves past a row's last pixel is the next row's first, and
    /// cancels there (the edge's other side came back to zero in it).
    fn coverage(&self) -> Vec<u8> {
        let mut sum = 0.0;
        self.area[..self.width * self.height]
            .iter()
            .map(|&area| {
                sum += area;
                (abs(sum).min(1.0) * 255.0 + 0.5) as u8
            })
            .collect()
    }
```

**text-1 (K231)** draws the small sizes better, as FreeType, Skia and macOS draw theirs. `rasterise_with` takes a `Render`: **light hinting** puts the small letters' height and the capitals' on whole pixels (FreeType's autohinter's rule: the round letters' overshoot rounded up from three eighths of a pixel, the glyph scaled by as much, the flat tops rounded at that scale; only up and down, so widths and shapes stay); **stem darkening** widens strokes sideways by up to 0.3 px below 18 px; **subpixel** rendering gives three coverages a pixel through FreeType's LCD filter, off by default. And `gfx` now mixes a glyph's edges in **linear light** (`Format::mix_light`, through sRGB's curve as tables): a half-covered pixel of white on black is sRGB 188, half the light, not 128. The desktop draws with hinting and darkening (`Render::DEFAULT`); `rasterise` still draws the plain outline. Against FreeType's own drawing of a line at 9 to 14 px, hinting brings TheTaaJ's within 2.1 to 2.8 255ths a pixel (plain: 2.3 to 7.9), at a quarter more time a glyph, paid once (glyphs are kept). Read more: [419 small text drawn better](../docs/journal/419-text-1.md).

`.iter().map(...).collect()` builds a new `Vec<u8>` from the areas. The closure captures `sum` mutably, so each value adds to the running total. Entry 228's first glyphs had full rows through an 'o''s hole because the sum restarted on each row: what an edge leaves past a row's end belongs to the next row's first pixel. The test `an_o_has_a_hole` checks it. Glyphs are drawn with `Surface::coverage`, mixing with `Format::mix`. The fonts carried inside programs are subsets of DejaVu Sans Mono and DejaVu Sans (`fonts/`, with their licence), small enough for the kernel's image (the whole fonts made a big-image test fail through UEFI: entry 228's bug 3). The terminal's grid now holds whole characters, one per cell, with U+FFFD for broken UTF-8.

**Entry 243** completed it. The user chose that the large fonts come as Noto subsets on the disk, in `/fonts` (4.1 MB: nine Indian scripts, Thai, and Noto Sans CJK SC with 13155 glyphs), read the first time a character needs one. The new `script` crate holds Unicode 16.0's tables: cells, clusters, the full bidi algorithm (it passes all of Unicode's own BidiCharacterTest cases; a sample of every 40th, 2296, is committed and run), Arabic joining and the Indic categories. Whether a character continues the cluster before it:

`script/src/cluster.rs:18-35`

```rust
/// Whether `c`, after `before`, is in the same cluster.
pub fn continues(before: char, c: char) -> bool {
    if extends(c) || before == '\u{200D}' {
        return true;
    }
    // A consonant after a virama: one syllable, of one script.
    let consonant = matches!(indic(c).0, Syllabic::Consonant | Syllabic::ConsonantDead | Syllabic::Repha | Syllabic::ConsonantSubjoined);
    consonant && indic(before).0 == Syllabic::Virama && indic_script(before) == indic_script(c)
}

/// Where the cluster that starts at `start` ends.
pub fn end(text: &[char], start: usize) -> usize {
    let mut end = start + 1;
    while end < text.len() && continues(text[end - 1], text[end]) {
        end += 1;
    }
    end.min(text.len())
}
```

`matches!(value, A | B | ...)` is true if the value fits any of the patterns. A consonant after a virama of the same script continues the syllable.

The last step of bidi, reordering a line from its levels (rule L2 of UAX #9):

`script/src/bidi.rs:494-521`

```rust
/// L2: from each level's highest down to the lowest odd one, every run
/// at that level or higher reversed. The places, in the order shown.
pub fn reorder(levels: &[u8]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    let (Some(&highest), Some(lowest_odd)) = (levels.iter().max(), levels.iter().filter(|&&l| l % 2 == 1).min()) else {
        return order;
    };
    let mut level = highest;
    while level >= *lowest_odd {
        let mut i = 0;
        while i < order.len() {
            if levels[order[i]] >= level {
                let start = i;
                while i < order.len() && levels[order[i]] >= level {
                    i += 1;
                }
                order[start..i].reverse();
            } else {
                i += 1;
            }
        }
        if level == 0 {
            break;
        }
        level -= 1;
    }
    order
}
```

From the highest level down to the lowest odd one, every run at that level or higher is reversed. `order[start..i].reverse()` reverses a sub-slice in place.

`ttf::shape` chooses a shaper by script: the Indic shaper (following HarfBuzz's), Thai, or a generic one:

`ttf/src/shape.rs:137-145`

```rust
/// `text` shaped with `font`.
pub fn shape(font: &Font, text: &[char]) -> Shaped {
    let script = text.iter().find_map(|&c| indic_script(c));
    let layout = font.layout();
    let mut buffer = match script {
        Some(n) if layout.has(Table::Gsub) => indic_shape(font, &layout, &INDIC[n], text),
        _ if text.iter().any(|&c| ('\u{0E00}'..='\u{0E7F}').contains(&c)) => thai_shape(font, &layout, text),
        _ => generic(font, &layout, text, &[b"DFLT", b"latn"]),
    };
```

The result was checked against HarfBuzz 15 for 150 words across the scripts (`ttf/tests/shaping.txt`); after fixing eight differences one by one, all 150 match glyph for glyph and position for position.

`gui::glyphs::line` lays out a line for drawing: Arabic joined, clusters found, levels computed and the clusters reordered, brackets mirrored at odd levels. Most text takes a short way: if every character is below U+0300, each is one cell, unchanged:

`gui/src/glyphs.rs:192-241`

```rust
/// `text` laid out (see `Line`): its clusters, Arabic joined, in the
/// order the bidirectional algorithm shows them.
pub fn line(text: &[char]) -> Line {
    if text.iter().all(|&c| plain(c)) {
        let items = (0..text.len()).map(|n| Item { start: n, end: n + 1, cell: n, cells: 1, rtl: false }).collect();
        return Line { chars: text.to_vec(), items, cells: text.len() };
    }
    let arabic_letters = text.iter().any(|&c| matches!(c as u32, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF));
    let shaped = if arabic_letters { arabic::shape(text) } else { text.iter().map(|&c| arabic::Shaped { c, joined: false }).collect() };
    // An alef that went into a lam-alef is drawn by the ligature: here a
    // zero-width space, which shapes to nothing.
    let mut chars: Vec<char> = shaped.iter().map(|s| if s.joined { '\u{200B}' } else { s.c }).collect();
    // Clusters; an alef that went into a lam-alef goes into its cluster.
    let mut clusters: Vec<cluster::Cluster> = Vec::new();
    for c in cluster::clusters(text) {
        match clusters.last_mut() {
            Some(last) if shaped[c.start].joined => {
                last.end = c.end;
                last.cells += c.cells;
            }
            _ => clusters.push(c),
        }
    }
    // Their levels: all 0 unless something runs right to left.
    let rtl = text.iter().any(|&c| {
        matches!(script::bidi_class(c), Bidi::R | Bidi::AL | Bidi::AN | Bidi::RLE | Bidi::RLO | Bidi::RLI | Bidi::FSI | Bidi::LRE | Bidi::LRO | Bidi::LRI)
    });
    let levels: Vec<u8> = if rtl {
        let levels = bidi::levels(text, None);
        let line = levels.line(0, text.len());
        clusters.iter().map(|c| line[c.start]).collect()
    } else {
        vec![0; clusters.len()]
    };
    let order = if rtl { bidi::reorder(&levels) } else { (0..clusters.len()).collect() };
    let mut items = Vec::with_capacity(clusters.len());
    let mut cell = 0;
    for &k in &order {
        let c = clusters[k];
        let odd = levels[k] % 2 == 1;
        if odd {
            for ch in &mut chars[c.start..c.end] {
                *ch = script::mirror(*ch);
            }
        }
        items.push(Item { start: c.start, end: c.end, cell, cells: c.cells, rtl: odd });
        cell += c.cells;
    }
    Line { chars, items, cells: cell }
}
```

`Vec::with_capacity` reserves room up front. A lam-alef ligature's alef becomes a zero-width space so it is not drawn twice (entry 243's bug 2).

In the terminal (`console::Grid`, `term`), a wide character's second cell is marked as its tail, and marks are kept beside the cells in a table of 4096 entries. A row with anything beyond plain ASCII is drawn whole, through a `region` cut at the row's edges (a glyph taller than its row had left pixels on the row above: entry 243's bug 9). In the editor the cursor moves by clusters: Backspace takes off one character, Delete a whole cluster. The display's notifications use only the built-in fonts: the display has no file service, so it never waits for the disk while drawing, and Chinese or an Indian script in a notification shows boxes.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| ASCII | Still the bitmap font (entry 228) | TrueType for everything: every picture the tests compare would change |
| The rasteriser | Our own, exact areas (font-rs's method) | Sampling: jagged edges or many samples per pixel |
| Built-in fonts | DejaVu subsets, carried in the programs (entry 228) | Whole fonts: the kernel's image grew past what the UEFI loader can place. Fonts only on disk: a terminal must draw when the file service is what crashed |
| CJK, Indic, Thai fonts | Noto subsets on the disk, loaded when first needed (the user's choice, entry 243) | Built into the image: 4.1 MB more in every program that draws |
| Shaping | Our own Indic, Thai and generic shapers, checked against HarfBuzz | No shaping: Indian scripts and Arabic unreadable |
| Bidi | The whole UAX #9 | A simplified reversal: wrong for mixed text with numbers and brackets |
| A font read that fails | Tried again after 64 more characters want it (entry 243, bugs 6 and 7) | Given up for good: a disk not yet up would mean boxes for ever |
| Notifications | Built-in fonts only | The disk's fonts: the display could wait for the disk while it draws |

### See it work

`make languages64-test` and `make aarch64-languages-test` `cat` a file in many scripts in the terminal and open it in `edit`, then find every row on QEMU's picture of the screen pixel for pixel, as `gui/examples/rows.rs` draws it on the host. Look for `[term] loaded NotoSansCJK-Regular.ttf: 13155 glyphs` and one line for each other font, and `languages64-test passed` (entry 243's testing note).

On the host: `cd ttf && cargo test` (the 150 words against HarfBuzz, `an_o_has_a_hole`), `cd script && cargo test` (bidi, clusters, Arabic joining). By hand: `make run64`, then `cat` or `edit` a file in any of those languages.

### Read more

- [228 The editor grows up, and text beyond ASCII](../docs/journal/228-editor-and-text.md)
- [243 Text in every language](../docs/journal/243-k117-scripts.md)

## Input methods

### The idea

A keyboard has keys for a few dozen characters; Chinese has thousands. An **input method** lets the user type letters and choose what they stand for: the letters typed are the **composition**, the characters they may stand for are the **candidates**, and the one chosen is **committed** - typed into the window as if it had a key.

### An analogy

A secretary taking dictation in shorthand: what you say is not written into the letter as you say it, but kept, and written out when you say which word you meant.

### How TheTaaJ does it

The state machine is `input::ime` (host-tested): pinyin's letters composed, candidates in pages of nine, space or a digit to choose, Enter for the letters themselves, Backspace and Escape to take back. An input method is a program with a window, `ime` (ime-1, K234): it tells the display it is the input method (`Request::InputMethod`), and the display puts its window away. **Ctrl+Space** turns it on: the display remembers the window with the focus, shows the input method's window by it, and sends it the keys meant for that window; what the method commits comes back as `Request::Commit` and is given to the remembered window as keys. Keys that are not the method's are committed back unchanged. A window may say where its caret is (`Request::Caret`) to have the method's window put under it.

The second method (ime-2) is Devanagari typed in Latin letters as ITRANS spells them: `ime devanagari &`, then "namaste" becomes नमस्ते as it is typed, and space commits it. It has no dictionary, only rules: a consonant after a consonant is joined by a virama, so the font's conjuncts form, and a vowel after a consonant is its sign. What it commits shapes to the very glyphs HarfBuzz gives for the disk's Noto Sans Devanagari (a host test against the shaping reference).

The third method (ime-3) is Korean on the two-set layout (dubeolsik, KS X 5002), the layout of every Korean keyboard: `ime hangul &` (or `ime korean`).
- **Each key is a jamo**, a letter of Hangul: the consonants under the left hand, the vowels under the right; Shift gives the five tense consonants (ㅃ ㅉ ㄸ ㄲ ㅆ) and ㅒ ㅖ.
- **Put together as typed** (`input::hangul`): an initial, a vowel and perhaps a final make a block; two vowels that make one join (ㅗ ㅏ: ㅘ), as two finals do (ㄹ ㄱ: ㄺ); a vowel after a final takes it as its own initial (갑, then ㅏ: 가바), only the second half of a double one (갉, then ㅏ: 갈가). A jamo that makes no block is shown alone. "dkssudgktpdy" is 안녕하세요.
- **Committed as finished:** only the syllable being typed is composed. One that nothing can change any more is committed at once, so the text appears in the window as it is typed, as Korean input methods do. The ime window shows the syllable being typed in Hangul.
- **Keys:** space commits the syllable and a space; Enter commits it (Enter again goes to the window); a digit or a sign commits it and then itself; Backspace takes back the last jamo, not the syllable; Escape commits it and then goes to the window, so vi leaves its insert mode with the syllable typed.
- **Keys that are no text, in every method:** with something composed, an arrow, Home, End, Tab, Page Up or Down, Insert, Delete, a function key or a control key commits it first (pinyin its letters as they are, Devanagari its Devanagari, Hangul its syllable) and then goes to the window (`Outcome::CommitAndPass`). The cursor moves after the text, never before it. Escape gives the composition up in pinyin and Devanagari, as Chinese input methods do.

The fourth method (ime-4) is Japanese kana typed in romaji: `ime kana &` (or `ime japanese`).
- **The spellings** (`input::kana`): Hepburn's, and the Kunrei ones every Japanese input method also takes (shi and si, tsu and tu, fu and hu, ji and zi); the combined sounds (kya きゃ, sha しゃ, ja じゃ); the small kana (xa or la ぁ, xtu or ltu っ). A doubled consonant is a small っ (kitte きって), as is t before ch (matcha まっちゃ). n is ん before a consonant other than y; "nn" is ん, and when a vowel follows it the second n begins the next kana, so "konnichiha" and "konnnichiha" are both こんにちは. `-` is the long vowel mark ー.
- **As typed:** the window shows the kana. An n at the end stays n until committed, since it may still become な or にゃ.
- **Keys:** space or Enter commits the hiragana (no space: Japanese has none); F7 (as in Windows' IME) or Ctrl+K commits it in katakana (コーヒー) - only while composing, so with nothing typed Ctrl+K is still the shell's kill-to-end and F7 the window's; F1-F12 now reach windows as `ESC [ n ~` (F1-F4 as 11-14, the VT220's, which every reader here already parses); `.` `,` `[` `]` are 。、「」, after the kana or alone; a digit or another sign commits the kana and then itself; Backspace takes back a letter, Escape gives the composition up.
- **Long sentences:** when the composition is full, the kana already whole (up to the last vowel or ー) are committed and the rest kept, so no letter is lost.
- **Kanji for common words** (ime-6): when the whole composition is the reading of a word in a small dictionary (`input::kanji`, 151 everyday words), its kanji are offered numbered, as pinyin's characters are: `nihon` shows 1.日本, and 1 commits it. Space and Enter still commit the kana; a digit with no word to choose is still the kana and the digit. **A phrase a word at a time** (k234-ime-2): when the whole composition is no word, the words of its longest first part are offered, standing for that part only - `watashiha` shows 1.私, and 1 commits it and leaves `ha` (は) composed. A part counts only where a kana ends (`kan|a` is not かな's first part).
- **A whole sentence** (k234-k232-rest-1): with the word dictionary on the disk (`fonts/ime/ipadic.imewords`, made from IPAdic into `build/` by `make ipadic-words` - `tools/ipadic.sh` - and put there by `tools/put-fonts.sh`; not kept in the repository, the same bytes every time from the pinned download; `ime` reads it at the kana method's first key), the kana is cut into phrases (bunsetsu: a word and the particles and endings after it) by the lowest-cost path through every way to split it, as MeCab does, with IPAdic's own word costs and its connection costs between word classes (`imedict::words`). The window shows the whole conversion after "space:", the first phrase in brackets: `watashihagakkouniikimasu` is 私は学校に行きます. **Space** commits all of it; the numbered candidates are the first phrase's (its best text, the other words of its reading, the small dictionary's, single kanji, hiragana, katakana), and a digit commits that phrase alone and leaves the rest composed for the next. **Enter** commits the kana. Only kana already whole are converted - an n or a consonant at the end stays as it is. When the composition is full, the first phrase's best text is committed and the rest kept. The 151 everyday words of ime-6 are preferred where a phrase begins (にほん is 日本, not 二本).
- **The dictionary:** IPAdic 2.7.0 (mecab-ipadic-2.7.0-20070801, its licence in `imedict/data/LICENSE-ipadic`, the download pinned by SHA-256 in `tools/ipadic.sh`), 88533 readings, 6.1 MiB: names, places other than countries, rare kanji (not Jōyō, or not in the disk's CJK font) and symbols left out; katakana and the kanji of verbs written in kana (居る, 為る) cost more. Its 1316 x 1316 connection matrix is clustered into 500 x 500 classes (k-means, a fixed seed, so the file is made the same every time). Without the file the method converts a word at a time, as before (gui64-test's disk; languages64-test types a sentence with it).
- **The program's keys** (`input::ime::key_of`): which key a window's key bytes are, tested on the host against every key the display sends.
- **Unicode's arithmetic** makes every one of the 11172 syllables. The disk's font has KS X 1001's 2350, all Korean text in practice; a host test checks that a sentence's syllables, and every jamo the layout types, are in it.

The fifth method (k234-scripts-1) is **Gujarati** by the same ITRANS spelling: `ime gujarati &`, then "namaste" is નમસ્તે and "gujarAtI" ગુજરાતી. Unicode laid the Gujarati block out in Devanagari's order, 0x180 further on, and every letter the spelling makes is there, so the method is Devanagari's rules with the letters moved (`input::ime::gujarati`); a host test checks that none lands on an unassigned place. `.` commits a full stop, as Gujarati is written today, not Hindi's danda. Its words shape to HarfBuzz's glyphs for the disk's Noto Sans Gujarati (the reph of ધર્મ, the conjuncts of સ્ત્રી and દ્રષ્ટિ), checked on the host.

**Six more Indian scripts** (k234-ime-2): `ime bengali &` (or `bangla`), `gurmukhi` (or `punjabi`), `tamil`, `telugu`, `kannada`, `malayalam`, by the same ITRANS spelling (`input::ime::transliterate`, `Script`). Unicode laid each block out in Devanagari's order, so a letter is Devanagari's moved a fixed distance, except where a script has no such letter or writes the sound otherwise:
- **Bengali:** v and w are ব (it has no va), as b; y after a vowel is য় (আমায়), after a consonant য (ব্যাংক). "bAMlA" is বাংলা.
- **Gurmukhi:** consonants stand side by side (ਗੁਰਮੁਖੀ "gurmukhI"); only ਰ and ਹ are joined under the one before (ਪ੍ਰ); a doubled consonant is the addak (ਪੱਕਾ "pakkA"); M is the tippi after a consonant's own a and after ਿ ੁ ੂ (ਪੰਜਾਬੀ "paMjAbI"), the bindi elsewhere; sh and Sh are ਸ਼, RRi ਰਿ.
- **Tamil, Telugu, Kannada, Malayalam** (the Dravidian four): e and o are the short vowels, E and O the long ones, and a consonant with no vowel typed after it takes its virama, at the end of a word too ("vaNakkam" வணக்கம், "telugu" తెలుగు, "kannaDa" ಕನ್ನಡ, "malayALaM" മലയാളം); R is ற റ ఱ ಱ, L ள ള ళ ಳ, zh ழ ഴ (Tamil and Malayalam).
- **Tamil** writes one letter for each place's stops (k g gh are all க), s as ச and S as ஸ, f as ஃப, M as ம், and n as ந at the start of a word and before a dental, ன elsewhere (பொன்னியின் "ponniyin", பந்து "pandhu").
- `.` commits a danda in Bengali and Punjabi, as in Hindi; a full stop in the Dravidian four, as Gujarati.
- Host tests type the shaping reference's words of each script (HarfBuzz's, on the disk's Noto fonts) and check the very glyphs, and check that every letter any spelling makes is an assigned letter of the script's block and in its font. **Oriya** (`ime oriya`, or `odia`; k234-k232-rest-1): v is ବ (as Bengali, the script has no separate va today) and w is ୱ; y is ଯ at the start of a word and ୟ elsewhere, Y is ଯ anywhere (ସୂର୍ଯ୍ୟ "sUrYya", କାର୍ଯ୍ୟ "kArYya", ଶଯ୍ୟା "shaYyA"), so the ya-phala (ବିଦ୍ୟା "vidyA") is the virama and ୟ, as Oriya keyboards and HarfBuzz write it; R and Rh are ଡ଼ ଢ଼ (ଓଡ଼ିଆ "oRiA"); `.` commits a danda.

**Several methods in one `ime`** (ime-5): `ime hangul kana &` holds both, the first in use, and F8 turns to the next, after the last the first again.
- **Nothing typed is lost:** letters being composed when F8 is pressed are committed first, as a key that is no text commits them (pinyin its letters as they are, the others their text). The next method starts with nothing composed (`Ime::switch`).
- **F8 is taken only when there is a next method,** and only while the input method is on. With one method, or off, F8 reaches the window as before.
- **The window shows the methods** while nothing is composed: "F8: next of hangul kana".
- **`ime` alone is still pinyin;** a name given twice is held once, and every name given must be a method.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the method runs | A program with its own window | In the display: the display has no file service (it must never wait for the disk), and the characters and a method's dictionary are on the disk |
| Which window gets the text | The one with the focus when it was turned on | Whatever has the focus at each commit: a window that took the focus would get text meant for another |

### See it work

`make gui64-test`'s last boot types "echo ", turns pinyin on, types "nihao" and space, turns it off and presses Enter: the shell runs `echo 你好`.

### Read more

- [409 Input methods: Chinese typed as pinyin](../docs/journal/409-ime-1.md)

## Touchscreens

### The idea

A touchscreen says where fingers are, not what they mean. A tap is a click, a finger dragged is a drag, a finger held still asks for the context menu, two fingers scroll. Something has to read the fingers' paths and decide which of these they are: that is reading **gestures**.

### An analogy

A conductor's baton: the orchestra does not play the baton's position, but what its movement means - a beat, a pause, louder.

### How TheTaaJ does it

- **One form for every touchscreen** (`abi::display::Touch`, display message 26): every finger down now, as a frame - its number and where it is, on the absolute pointer's 0 to 0x7FFF. A finger missing from the next frame has lifted; an empty frame ends the touch. virtio's multitouch events (Linux's protocol B) become these frames in `input::touch`; a USB touchscreen's reports will too.
- **The gestures, in one place** (`gui::gesture`, host-tested on recorded finger sequences):
  - one finger moves the pointer; a tap is a left click where it touched;
  - a finger moved more than 12 pixels drags, the button down where it touched;
  - a finger held still 600 ms is a right click;
  - two fingers scroll, a wheel click each 40 pixels, the content following the fingers;
  - two fingers apart or together pinch: a step of the display's zoom (1x to 3x, as `display zoom`) each 80 pixels their distance changes, round the point between them. A touch is a scroll or a pinch, whichever its two fingers do more of by the time either has gone a step (a pinch with a thumb held still is a pinch); a third finger changes nothing. While zoomed, a touch lands on what the magnified monitor shows under the finger, the view held still - after the lift too - until a mouse or mouse keys move the pointer or the zoom changes.

  The thresholds are one `Thresholds` value. They are in the desktop's pixels, which the screens' scale has already made (`gesture::on_desktop`), so they are the same under the finger on a 4K screen at scale 2 as on a full-HD one.
- **No second pointer path:** the gestures make pointer reports, and the display takes them as it takes a mouse's. Drags, the window manager and the wheel work by touch with nothing added.
- **One monitor of several:** with two or more monitors the touchscreen's range covers the first output's part of the desktop (a laptop's own panel), not the whole desktop (`gesture::on_monitor`).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where gestures are read | The display, once | Each driver: two touchscreens would behave differently |
| What a long press is | A right click, after 600 ms held within the slop | Nothing: a touchscreen would have no context menu |
| What a pinch is | The display's zoom, round the fingers | A zoom told to the window (Ctrl+wheel): no window event carries it yet, and the toolkit's applications cannot draw at another size |

### See it work

Once the drivers send frames (Track E's part of K232): QEMU's `-device virtio-multitouch-pci`, a tap on a button, and the log's `[display] left button at`.

### Read more

- [588 touch-1: a touchscreen's gestures](../docs/journal/588-touch-1.md)
- small-display-1's journal entry (docs/journal): the pinch, a touchscreen on one monitor

## Measuring the desktop

### The idea

Before changing a system, measure it, so later changes can be compared. For a desktop the numbers that matter are **frame cost** (how long composing a frame takes, against the 16.7 ms a 60 Hz screen allows), **drag rate** (frames per second while moving a window), and **input latency** (from a key's arrival to its echo being on the screen), especially when the CPUs are busy.

### An analogy

It is a stopwatch on a relay race: you time each leg before trying a new runner, or you cannot tell whether the new runner helped. The analogy stops at the edges: this stopwatch cannot see the first leg (the keyboard's interrupt) or the last (QEMU putting pixels on the monitor).

### How TheTaaJ does it

Entry 147 measures inside `display`, where the screen is drawn. `display bench` composes the whole screen 21 times and drags the terminal 100 pixels right and back through the same `Desktop::pointer` a mouse uses:

`user/src/bin/display.rs:1497-1545`

```rust
    fn bench(&mut self, mouse: &mut Mouse) {
        let drawn = mouse.arrow.shown().is_some();
        self.screen.hide_arrow(&mut mouse.arrow);

        const TIMES: usize = 21;
        let mut took = [0u64; TIMES];
        for time in took.iter_mut() {
            let start = taaj::monotonic_ns();
            self.compose(self.desktop.screen());
            *time = taaj::monotonic_ns() - start;
        }
        took.sort_unstable();
        let screen = self.desktop.screen();
        println!(
            "[display] one composition of the {}x{} screen: median {} us, best {} us ({TIMES} times)",
            screen.width,
            screen.height,
            took[TIMES / 2] / 1000,
            took[0] / 1000
        );
        // ...
        // On the title bar, clear of the close box at its right end.
        let (x, y) = (frame.x + 60, frame.y + (BORDER + TITLE_HEIGHT / 2) as i32);
        let start = taaj::monotonic_ns();
        let step = |server: &mut Server, x: i32, buttons: u8| {
            let response = server.desktop.pointer(x, y, buttons);
            server.apply(response);
            server.flush();
        };
        step(self, x, LEFT);
        for dx in (1..=STEPS).chain((0..STEPS).rev()) {
            step(self, x + dx, LEFT);
        }
        step(self, x, 0);
        let elapsed = (taaj::monotonic_ns() - start).max(1);
        let frames = 2 * STEPS as u64;
        println!(
            "[display] dragging a window a pixel at a time: {frames} frames in {} ms, {} frames/s",
            elapsed / 1_000_000,
            frames * 1_000_000_000 / elapsed
        );
```

`(1..=STEPS).chain((0..STEPS).rev())` is one iterator that counts up and then down. `display keys N` times the next N keys from their arrival at the display to the end of the composition that shows the terminal's echo, matched by count.

Entry 147's numbers (MaK-WSL under KVM, 1024x768): one full composition, median 557 us on 1 CPU (492 us on 4); dragging 1128 frames/s; key to screen with four busy `forever spin` programs, median 227 us and worst 536 us on 1 CPU. The latency surprised the author, who checked it: init gives the keyboard drivers, the display and the shell priority -5 (entry 124, see [chapter 05](05-threads-and-scheduling.md)), so a key wakes them ahead of busy programs.

### Why this way

| Decision | Instead of | Why (entry 147) |
|---|---|---|
| Measured inside `display`, printed as lines | A program that asks and times | Composition is the display's own work; a program would time the asking too |
| The drag driven inside `display` | QEMU's mouse moves | QEMU's moves come far slower than the display composes |
| Keys typed through QEMU at the prompt | Keys made up inside `display` | The key's real way: driver, display, the shell scheduled among busy programs, the echo |
| The test checks each number was printed, not its size | Limits | A busy host is slower; a benchmark that fails on a slow machine is a flaky test |

### See it work

`make deskbench64-test` boots with 1 and 4 CPUs and requires `[display] one composition of the 1024x768 screen: median N us`, `[display] dragging a window a pixel at a time: 200 frames in N ms, N frames/s`, `[display] window 1 moved to (19, 80)` and `[display] key to screen: 20 keys, median N us, worst N us`. By hand: `display bench`; `display keys 5` then type five letters; `display keys 0` prints `usage: display keys COUNT (1 to 200)`.

### Read more

- [147 The desktop benchmark: what a frame costs, and how long a key takes to show](../docs/journal/147-desktop-bench.md)

## The virtio GPU and sound, in brief

### The idea

Some machines (QEMU's `virtio-gpu-pci` alone, many cloud machines) have no firmware framebuffer. A **virtio GPU** in 2D mode gives one: the driver creates a resource the screen's size backed by guest memory, attaches it to a **scanout** (a display output), and after each change asks the host to copy and show a rectangle (**flush**). One flush in flight at a time paces the screen, as a **vertical blank** does on real hardware. Sound is the other output device: a driver feeds samples to a ring the sound card plays from.

### An analogy

The ramfb screen is a window you look through; the virtio GPU is a noticeboard someone else updates: you post the new sheet and must tell them which part changed. It stops where pacing comes in: the noticeboard keeper takes one request at a time, which is exactly what keeps the screen from tearing.

### How TheTaaJ does it

The driver `gpu` (entry 235, detail in [chapter 09](09-drivers-and-devices.md)) gives init the memory and a framebuffer description exactly as the kernel does for a firmware screen, so `display` draws into it as into any framebuffer. The display only adds one thing: after each frame it tells the driver what it changed.

**What is sent (gpu-2, K229's first step).** The display keeps the rectangles it drew apart, in a `virtio::gpu::Batch` of up to eight (the same cheapest-pair rule as `Damage` above), and sends them all in one message, 16 bytes a rectangle. If the driver's channel is full, the message is not sent and the rectangles join the next frame's. The driver gathers every message waiting into one batch, writes each rectangle's two commands - TRANSFER_TO_HOST_2D (copy these pixels to the host's copy of the screen) and RESOURCE_FLUSH (show them) - into their own slots of its command page, puts them all in the queue, tells the device once, and waits once: only the last flush carries a **fence** (the flag that asks the device to answer only when it is done). The device does a queue's commands in order, so that one answer means the whole batch is on the screen.

Before gpu-2 the display sent one rectangle joining everything, and the driver sent two commands for it and waited for each. An arrow at one corner and a clock at the other were then the whole screen copied to the host; now they are two small copies. `display bench` on a virtio GPU prints what the flushes cost (`[gpu] bench part N: ...`).

Composing on the GPU itself (virgl, virtio-gpu's 3D) is the next step of K229; it needs a host with a GPU render node, which neither of the machines that test TheTaaJ has under QEMU.

**The full-screen terminal at a monitor's scale, and screens that say no size (k234-k232-rest-1, K232).** The terminal knows only the framebuffer's size, and sizes its window by the size rule (`gui::screen::desktop`: 2560x1440 and up doubled). A monitor's scale is now its dpi's or chosen by hand (desktop-k232-2), so the display fits the terminal's window to the first monitor's part of the desktop when that part changes, and when the window opens on a desktop the size rule does not describe - a terminal started again on the standard VGA keeps its window's size (`fit_terminal`): moved to where `gui::terminal::place` puts it and asked for that size as any resize (`Event::Resize`), logged `[display] the terminal's window fitted to a WxH desktop`; once it has the size, the window manager is told every window again, as its copy refuses a window bigger than the desktop. The standard VGA (`bochs`) and AArch64's ramfb tell the display no size: ramfb has no EDID, and the VGA's EDID is always an emulator's, its millimetres QEMU's 100 dpi whatever the host's monitor (bochs logs them). For both the size rule stands (`Physical::Unknown`).

**Its memory in pieces, and two monitors (desktop-6, K232).** A device may have at most 2 MiB of DMA memory at a time, too little for a 1024x768 screen. A display controller (PCI class 3) alone may ask the kernel for its screens' memory in pieces (`abi::device::DMA_PIECES`): up to 32 MiB as runs of at most 2 MiB, one memory object that the display maps as one framebuffer, and a list of runs the driver gives the device as the resource's backing (RESOURCE_ATTACH_BACKING's entries). With that room the screen is the device's own size (1280x800 in QEMU). Every enabled output gets its rectangle of one resource as wide as the outputs side by side; the driver tells init the monitors, init tells the display (`gui::screen::Layout`), and the display draws **one desktop** across them, each monitor's part copied at **its own scale** (2 on a high-DPI panel). Windows and the pointer move between monitors as anywhere on the desktop. Ctrl+Alt+P turns a second monitor on or off while running, as `xrandr --auto` does: the display lays the desktop out again and sends the driver a LAYOUT message, the driver makes the resource again in the same pieces. The driver asks for the pieces itself, as many as its device's outputs need side by side - a disabled one counted at the 1024x768 it gets when turned on - so a one-monitor GPU at 1280x800 has 4000 KiB, not 32 MiB (desktop-7). The memory holds its device's budget and gives it back when it is freed (the kernel's `ScreensGrant`), and init watches the GPU's driver: one that ends is started again on the same screen - the same memory, runs and layout, the display's flushes on the same channel - so a driver crash is a pause, not a frozen screen (desktop-8; `service restart gpu` is the test's crash).

Sound (entries 265 and 292) is an Intel HD Audio driver, `audio`, reached by the name "audio"; it plays WAV files and records, and the screen reader speaks through it. `make run64 RUN_SOUND=pa` adds a sound card that plays on the host's speakers.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| GPU flushes | One rectangle per frame, one in flight, fenced (entry 235) | A flush per change: many commands for one frame; unpaced flushes: faster than the host shows |
| The display's handles | The GPU channel arrives attached to the INFO message | A new startup handle: the display already has the most a program is started with |
| Two monitors | One resource, side by side, a scanout's rectangle each (desktop-6) | A resource per monitor: a flush would need to know which, and windows crossing would be two copies |
| The screens' memory | Pieces of at most 2 MiB, for display controllers only (desktop-6) | Raising every device's 2 MiB cap: a disk or network card has no use for 32 MiB |

### See it work

`make screen64-test` has a GPU boot; it requires `[gpu] virtio GPU at ...: 1 screen(s) side by side, 1280x800, one 1280x800 framebuffer in N pieces`, `[display] painted the 1280x800 screen from ring 3` and `[gpu] the display's first flush shown`. A second boot gives the GPU two outputs, presses Ctrl+Alt+P, clicks on the second monitor and reads both outputs back (`screendump FILE gpu0 1`). `make audio64-test` exists for sound (see [chapter 09](09-drivers-and-devices.md)).

### Read more

- [235 A virtio GPU for a screen](../docs/journal/235-virtio-gpu.md)
- [265 Sound: an Intel HD Audio driver](../docs/journal/265-devices-audio.md)
- [292 K48's microphone and K47's audio service: recording, and several programs at once](../docs/journal/292-audio-2.md)

## 3-D on the CPU, in brief

`gl` (gl-1, K230) is a software rasteriser with OpenGL ES 2's model: triangles, depth, blending, culling, textures, and a fixed set of shaders in place of GLSL. A program draws into its own `gl::Target` and copies it into its window; the window server sees only pixels, as from any program. `gldemo` turns a lit, textured cube; `gui64-test` runs it. Real OpenGL (Mesa), virtio-gpu's 3-D modes and Vulkan come after it, in the order of [docs/gl.md](../docs/gl.md). Read more: [410 A software rasteriser](../docs/journal/410-gl-1.md).

**Programs and GL ES 2's API (gl-2).** Shaders are Rust: a `gl::Program` is a vertex and a fragment shader (which may discard), compiled with the program that draws, not GLSL interpreted at run time - the fragment shader is most of a CPU's frame, and compiled it is inlined into the rasteriser's loop; real GLSL is Mesa's, later. `gl::es2::Gl` has GL ES 2's calls one method each (buffers, attribute arrays, texture units, uniforms by location, glBlendFunc's factors, `glGetError`), so code written to GL ES 2 moves to it call for call. `gldemo scene` draws a floor, cubes lit per pixel, a cut-out grate and a glass cube through it alone. Read more: [420 Programs and GL ES 2's API](../docs/journal/420-gl-2.md).

## Web pages, in brief

`html` (browse-1, K235) reads HTML as the standard's tokenizer and tree builder do for the common cases, and lays it out in blocks and lines at a width with a browser's default style; `browse FILE.html` shows a local page in a window, follows links inside its site (keys or clicks) and goes back. No scripts yet (browse-1 had no CSS or pictures either), and no HTTP until the network service has it (K228); the browser itself is NetSurf's engine, ported ([docs/browser.md](../docs/browser.md)). browse-2 adds the page's own style - its linked sheets and `<style>`s in a CSS subset (type, class, id and descendant selectors; colour, background, font size and weight, margin, padding, display, width), the cascade's specificity and order - and its PNG and JPEG pictures, set inline at their size; Left and Right go back and forward. browse-3 reaches the web: `browse http://HOST/PATH` (or `https://`, or a link to one) is fetched through the network service's TCP - at most a megabyte a page, ten seconds an exchange, five redirects - its sheets and pictures with it, names from `/etc/hosts` then the name server, HTTPS by the `tls` crate trusting the certificates in `/etc/tls`; and a page's forms are filled in (Tab to a field, type, Enter) and sent by GET. `browse64-test` fetches from a server on the host and from `openssl s_server`. Read more: [418 HTML read and laid out](../docs/journal/411-browse-1.md), [418 a CSS subset and pictures](../docs/journal/416-browse-2.md), [418 pages from the web, and forms](../docs/journal/418-browse-3.md).

## A file chooser, in brief

A program that asks for a file should get that file and nothing else. `chooser` (chooser-1, K279) is a service of its own, started by init, that holds the files; a program asks the display (window request Choose: open or save, a title, a suggested plain name - never a path), the display passes the request to the chooser on a channel only the two of them have, and the chooser opens its own window **on a channel the display made for that one request**. That is how the display knows the window is the chooser's: it then lets only the user's own keys and clicks into it - no input method's text, nothing dropped on it - and the program has no way to pick for the user. The user's pick comes back to the program as `AppEvent::Chosen`, with one open file: only to read for an open, only to write for a save. A save is written to `NAME.saving`, and renamed over NAME in one commit only when the program says it is done (`App::saved`); a program that gives up, or ends first, leaves NAME as it was. Replacing a file is asked first, in the chooser's window. `paint`, `view`, `player` and `video` with no FILE work this way (chooser-1, chooser-view-1, chooser-media-1), and `edit` (chooser-edit-1). The handle an application is given reads at any offset in any order - each read carries its offset - so `video` reads a film chunk by chunk through it exactly as through a file it opened. The display message the chooser answers with is 27; the window event is 21 (journal 604, chooser-1).

**One chooser per session, and started again after a crash.** A user who is not an administrator has a chooser of their own, holding only their view of the disk (chooser-session-2): the log-in starts it, and registers the session with the display (SESSION, with the session's door, the chooser's requests and a *hold* whose closing ends the session). It registers on a door of the display's that only the log-in is given, `windows.sessions` (k279-door-1): SESSION on the ordinary `windows` is refused, so a program that may open windows - even an administrator's - cannot register sessions of its own and use up the display's four. The machine's chooser is a service, so init starts it again when it crashes, and the display's channel to it outlives it. A session's chooser is the log-in's: since k279-restart-1 the log-in watches it, and when it ends while the session lives it starts it again with the same view and sends the new one's requests to the display on the hold (SESSION_CHOOSER). The display puts it in place of the old one; a choice the old one had open is answered Cancelled (the program may simply ask again), and the session's windows choose through the new chooser. As with init's services, a chooser that keeps crashing is not restarted for ever: after 5 restarts in 30 s the session goes on without one, and its choices are refused - never passed to the machine's chooser, which has the whole disk.

**An administrator's session has its own chooser too** (k279-chooser-1). It holds the whole disk - the session's own `files`, nothing more - and starts in the administrator's home; the session's programs get the session's door as `windows` in place of the machine's. So two administrators logged in at once each choose from their own home and their own folder last used, and an administrator's open choices end with their session, as a user's do. If the display cannot register the session (four already, or no display), the administrator keeps the machine's door and chooser as before: that grants nothing they do not hold. In the chooser's window a link is shown as what it leads to, so a link to a folder can be walked into; the chooser never follows a link itself - it asks its own files, which follow it only within what they reach. A folder that cannot be listed, or a file picked that cannot be opened or written, is said in the window, and the choice goes on.

## A clock and a calendar, in brief

`clock` and `calendar` (desktop-7, K236) are small applications on the toolkit, built like `calc`. `clock` shows the time (UTC), a stopwatch and a countdown timer: Space starts and stops, R resets, T switches; `clock timer SECONDS` asks for attention when it is done. `calendar [YEAR MONTH]` shows a month in weeks, Monday first, today marked; the arrows go by month and year. Their dates and timers are `gui::clock`, tested on the host: the civil calendar from a day count (exact both ways), months as weeks, a stopwatch whose runs add up, and a timer that is done once. `App::next_until` gives an application an event or a deadline, whichever comes first, so a window can show time passing. On the toolkit's 1.1 (desktop-9) the calendar's days are a `Grid` (cells of text, one selected, one marked, the arrows moving over them and off the edge to the next month) and the clock's time is a label drawn large (`Label::draw_large`); a done timer marks the task bar button and shows a notification (`App::attention`, `App::notify`).

## Summary

- The framebuffer is memory; the kernel hands it to a ring-3 service, `display`, as a device memory object. AArch64 gets a screen from QEMU's `ramfb`, described through fw_cfg. `gfx` draws with no machine in it, clipping every call.
- Only what changed is drawn: the terminal diffs its grid against what it shows, the server keeps up to four damage rectangles, and messages are taken in batches of up to 64 before drawing.
- `display` is a window server: programs draw into memory they share read-only with it, send DAMAGE, and the server composes bottom to top into a back buffer. A window closes when its channel closes, so crashes leave no dead windows.
- `wm`, a separate program, decides what the pointer and the system's shortcuts do; both run the same `Desktop` logic, and a restarted manager is told the screen as it is.
- Minimise, a task bar, maximise, resize by the corner (the program answers with new memory), and moving or resizing by keys are all window-manager decisions, tested on the host.
- The panel cannot be covered; Ctrl+Alt+Delete and the copy, cut and paste keys are never passed to any window; the lock keeps only a salted SHA-256 of its passphrase.
- Keys travel as Linux key codes; the display turns them into characters with a layout chosen while running, repeats held keys the same way for every keyboard, and sends an up only to the window that heard the down.
- Keys are held, not dropped, when a reader lags, and kept across a display replacement.
- High contrast reaches inside windows; the magnifier enlarges the desktop round the pointer; a screen reader came later.
- A GPU's screens get their memory in pieces, as much as its outputs need, given back when freed; a GPU driver that ends is started again on the same screen; two monitors show one desktop, each at its own scale, turned on and off with Ctrl+Alt+P.
- `clock` and `calendar` are everyday applications on the toolkit; their dates and timers are host-tested.
- Input methods are programs: Ctrl+Space hands one the keys, and what it commits is typed into the window that had the focus.
- 3-D is drawn on the CPU by `gl`, a rasteriser with GL ES 2's model, into a program's own memory.
- `browse` reads and lays out local HTML pages; the full browser is NetSurf, ported.
- Text beyond ASCII uses TrueType glyphs from TheTaaJ's own rasteriser, shaper and bidi code, with large fonts loaded from the disk when first needed.

## Glossary

- **Anti-aliasing**: drawing edge pixels partly covered, mixing colours in proportion.
- **Back buffer**: an off-screen copy of the screen composed first, then copied to the framebuffer in one go.
- **Bidi (bidirectional algorithm)**: Unicode's rules (UAX #9) for ordering mixed left-to-right and right-to-left text.
- **Clipboard**: data held for pasting; here held by the window server and moved only on the user's keys.
- **Cluster (grapheme cluster)**: the characters drawn as one: a letter with its marks, an Indian syllable.
- **Compositing**: building the screen from each window's own pixels, bottom to top.
- **Coverage**: how much of a pixel a glyph covers, 0 to 255.
- **Damage (rectangle)**: a part of the screen that is out of date and must be drawn again.
- **Double buffering**: drawing into a back buffer so the screen only receives finished pixels.
- **EDID**: the data a monitor gives about itself, including its native size.
- **Escape sequence**: the bytes a terminal sends for a key with no character, such as `ESC [ A` for Up.
- **Focus**: the window that receives the keys.
- **Frame**: the border and title bar the server draws around a window's content.
- **Framebuffer**: memory whose contents the hardware shows as the screen.
- **fw_cfg**: QEMU's firmware configuration device, a list of named files.
- **Glyph**: the picture of a character in a font.
- **Grab**: after a press in a window, all pointer reports go to it until every button is up.
- **Key code**: a number naming a physical key (Linux's numbering), independent of the layout.
- **Key repeat**: a held key pressed again after a delay, then at a fixed rate.
- **Keymap (layout)**: the mapping from key codes and modifiers to characters.
- **Magnifier**: part of the screen shown enlarged, following the pointer.
- **Modifier**: a key that changes others' meaning: Shift, Control, Alt.
- **Panel**: the screen strip the system keeps for its menu, task bar and clock.
- **Pitch (stride)**: the distance from one row of pixels to the next.
- **Pixel format**: where red, green and blue sit in a pixel's bits.
- **Pointer acceleration**: fast mouse motion moved further than its counts.
- **ramfb**: QEMU's simplest screen: RAM shown as pixels.
- **Rasterising**: turning a glyph's outline into pixels at a size.
- **Cascade (CSS)**: how the rules that match an element are ordered: the more specific selector wins (ids, then classes, then types), then the later; an element's own `style` over all.
- **Transliteration**: writing a language's letters with another script's; an input method that transliterates turns the Latin letters typed into the script (ITRANS for Devanagari).
- **Grid (widget)**: cells of text in rows and columns, one selected; the arrows move between them.
- **Stopwatch and timer**: a stopwatch counts up while it runs, adding up its runs; a timer counts down from a length and is done once, when nothing is left.
- **Scanout**: one of a GPU's display outputs, showing a rectangle of a resource.
- **Input method**: a program turning composed keys (pinyin letters) into characters a keyboard has no keys for.
- **Candidate**: one of the characters or words the composed letters may stand for.
- **Rasteriser (3-D)**: the stage that finds the pixels a triangle covers and blends its corners' values across them.
- **Depth buffer**: a distance per pixel, so that the nearer surface wins.
- **Salted hash**: a one-way hash of a random salt and a secret, stored instead of the secret.
- **Save-under**: saving the pixels under the arrow before drawing it, and putting them back.
- **Scale factor**: each desktop pixel drawn as a square of screen pixels.
- **Scancode**: the number a keyboard's hardware sends for a key.
- **Selection**: the highlighted text a copy takes.
- **Shaping**: turning characters into positioned glyphs with the font's tables.
- **Task bar**: a row of buttons, one per window.
- **Toolkit (widget)**: reusable pieces of a user interface, such as buttons, lists and dialogs.
- **Torn frame**: a picture partly from the old frame and partly from the new.
- **Trusted path**: a key combination that always reaches the real system, which no program can intercept.
- **TrueType outline**: a glyph's contours of lines and quadratic curves.
- **Window manager**: the program that decides placement, stacking and what pointer actions do to windows.
- **Window server**: the process that owns the screen, draws the windows and routes input.
