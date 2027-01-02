//! The display service: the window server. It owns the screen, from
//! ring 3.
//!
//! Startup handles, from init:
//!   1  the framebuffer's memory object (READ and WRITE)
//!   2  a channel of display messages (abi::display): first INFO - the
//!      framebuffer's description - then POINTER and KEY from the
//!      drivers of the keyboards, the mouse or the tablet
//!   3  pings from init (abi::PING)
//!   4  the keyboard drivers' bytes: read and dropped - the display makes
//!      the terminal's bytes itself, from the keys (K116); the drivers'
//!      are for the serial terminal, where there is no display
//!   5  the window server's channel (the registry's "windows"): OPEN
//!      requests from programs (gui::protocol) - the machine's door.
//!      SESSION there is refused since k279-door-1 (handle 13)
//!   6  the link from the terminal (`term`, K115): the terminal's OPEN
//!      comes on it, and what the shell asks of the display (STALL,
//!      BENCH, KEYS, LAYOUT), which the terminal passes on (K44): the
//!      shell's screen is the terminal's own channel
//!   7  reports, to the window manager (`wm`, K?-window-manager): the
//!      pointer, and the windows opened and closed (gui::wm::Report)
//!   8  the window manager's decisions (gui::wm::Decision)
//!   9  its crash record (K148), a page - only for `Hold::find`
//!  10  its hold (K146, K204): each program's window left with init,
//!      taken back by a display started again (`restore_windows`)
//!  11  its names (`taaj::startup_handle(10)`): settingsd's
//!      "settings.change", where reduce motion is kept (K231)
//!  12  the machine's file chooser's requests (K279, `startup_handle(11)`)
//!  13  its session door (`startup_handle(12)`, the registry's
//!      "windows.sessions", k279-door-1): SESSION from the log-in alone
//!      (K279, chooser-session-2) - a user's session's own door, chooser
//!      and hold, so that its windows' choices go to its own chooser
//!      (`gui::choosers::Routes`). Only init's shell is given the name.
//!      Also from it (k125-lock-1): PROGRAM, a program's own door
//!      (`gui::limits`: its windows counted against its limit, and
//!      whether it may cover the screen), and CHECKER, the log-in's
//!      channel that checks the session's password at the screen lock.
//!
//! What is on the screen, bottom to top: the desktop (the panel - the
//! start button, the task bar, the clock - and the wallpaper with the
//! desktop's icons, `gui::look`), then the
//! windows in their stacking order, each in a frame with a title bar,
//! then the pointer's arrow. Every window is a program's, whose pixels
//! are memory the program shares - the terminal's too, since K115: the
//! text console is a program of its own (`term`), so a crash in it
//! closes one window and leaves the screen. Its window is the one
//! opened on the link: put where the terminal goes (`gui::terminal`),
//! beside the desktop's icons; its close box puts it away (it is the
//! system's shell, not ended by a click). The shell's text, and every
//! program's, goes straight to the terminal (K44): none comes here.
//!
//! The screen is *composed*: a damaged rectangle is drawn again, bottom
//! to top, into a buffer the size of the screen (the back buffer), and
//! then copied to the framebuffer in one go. Drawing straight onto the
//! screen, the desktop would show for a moment where a window is about
//! to be drawn: that flicker is what the back buffer is for. Only what
//! changed is composed: a window's damage, a moved window's old and new
//! place, the terminal's changed cells.
//!
//! Where things go, and who decides:
//!
//!   - The pointer's reports go to the window manager, a program of its
//!     own (`wm`, K?-window-manager), which says what they mean: a window
//!     raised, dragged, asked to close, or a click that belongs to a
//!     program. Its decisions are carried out here on a copy of its
//!     `gui::desktop::Desktop`, which is drawn. (Before, that `Desktop`
//!     decided, in this process.) A new window is shown at once, on top
//!     with the focus, where the manager will put it; the manager's word
//!     is applied when it comes.
//!   - Keys go to the window with the focus: to the shell while that is
//!     the terminal, to the program as KEY events otherwise.
//!
//! The desktop benchmark (K114) is measured here, where the screen is
//! drawn: `display bench` times one composition of the whole screen and
//! a window dragged a pixel at a time (`Server::bench`); `display keys N`
//! times the next N keys from their arrival here to the composition that
//! shows the terminal's echo of them (`KeyTimes`).

#![no_std]
#![no_main]

extern crate alloc;

use abi::display::{Pointer as Report, Touch, ABSOLUTE_MAX, TOUCH_MAX};
use abi::rights::{READ, TRANSFER};
use abi::FramebufferInfo;
use console::font;
use gfx::{Format, Image, Rect, Surface};
use gui::cursor::{Look, Shape as CursorShape, Sprite};
use gui::animation::{self, Animations, Faded, Kind};
use gui::desktop::{Damage, Desktop, Id, Part, Power, PowerEvent, Response, BORDER, LEFT, TITLE_HEIGHT, WINDOWS_MAX};
use gui::frames::{self, Outcome};
use gui::gesture::{self, Gestures, Pointing};
use gui::glyphs::Glyphs;
use gui::screen::Layout as Monitors;
use gui::idle::{Blanker, Input as IdleInput};
use gui::choosers::{Door, Refusal, Route, Routes, SessionId, SESSIONS_MAX};
use gui::popup::{Kind as PopupKind, Popup, Popups};
use gui::protocol::{Event, Notice, Open, PopupAsk, Request, SessionAnswer};
use gui::limits::{Asked, Programs};
use gui::trusted::{Check, Outcome as Trusted_, Screen as TrustedScreen, Trusted};
use gui::wm::{Decision, Report as WmReport, Shortcut, MESSAGE_MAX as WM_MESSAGE_MAX};
use gui::apps::Power as MenuPower;
use gui::deskmenu::{Answer as MenuAnswer, Confirm, DeskItem, DeskMenu};
use gui::look;
use gui::wallpaper::Fit;
use gui::toolkit::{draw_grip, draw_notice_box, Theme, GLYPH_WIDTH, TEXT_SCALE};
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;
use input::access::{Access, Latch, Out as AccessOut};
use input::held::{Held, Sent};
use input::keyboard::{DriverKeys, Keyboard, Press};
use input::mousekeys::{Buttons, Event as MouseKeysEvent, MouseKeys};
use input::pointer::Acceleration;
use input::Layout;
use taaj::{print, println, Buffer, Error, Handle};

taaj::program!(main);

/// The desktop benchmark's key to screen (K114): from a key's arrival
/// here, on its way to the shell, to the end of the composition that
/// puts the shell's echo of it on the screen.
///
/// The keys are matched to their echoes by count: while keys wait, each
/// printable byte of text from the shell is one echo, and a composition
/// after the echo was drawn ends as many waits as echoes came, oldest
/// first. The test types single letters at the prompt, so the text that
/// comes is their echo and nothing else. What is not measured: the
/// driver's part, from the keyboard's interrupt to the key reaching this
/// program - a channel message, microseconds - and the framebuffer's way
/// to the monitor.
///
/// Since K115 the terminal (`term`) draws the echo, in its own process:
/// the key goes there and on to the shell, whose echo goes straight to
/// the terminal (K44), which draws it. Before the damage that shows new
/// text it says how many characters it wrote (`Request::Wrote`): those
/// are the echoes, on the screen at the end of the composition that
/// holds that damage.
struct KeyTimes {
    /// How many keys this measurement takes; 0 when none is running.
    wanted: usize,
    /// When each key still waiting for its echo arrived (monotonic ns),
    /// oldest first.
    arrived: [u64; KEYS_WAITING],
    waiting: usize,
    /// Echoes the terminal said it wrote, not yet on the screen.
    echoed: usize,
    /// How long each measured key took, in ns.
    took: [u64; abi::display::KEYS_MAX as usize],
    done: usize,
    /// Keys a program's window was told (gui-fast-1): an editor typed
    /// into or scrolled. Each from its arrival here to the end of the
    /// composition that holds the next damage of the window it went to
    /// - what the program drew for it - said every `wanted` keys, until
    /// the next `display keys`. The keys of one window at a time: one
    /// that goes to another starts the wait again.
    window: Id,
    window_arrived: [u64; KEYS_WAITING],
    window_waiting: usize,
    /// That window's damage came in this batch, after keys went to it.
    window_drew: bool,
    window_took: [u64; abi::display::KEYS_MAX as usize],
    window_done: usize,
    /// How many keys to a window make one line; 0 when none is timed.
    window_wanted: usize,
}

/// Keys waiting for their echo at once, at most: more are not timed.
const KEYS_WAITING: usize = 64;

impl KeyTimes {
    const fn new() -> KeyTimes {
        KeyTimes {
            wanted: 0,
            arrived: [0; KEYS_WAITING],
            waiting: 0,
            echoed: 0,
            took: [0; abi::display::KEYS_MAX as usize],
            done: 0,
            window: 0,
            window_arrived: [0; KEYS_WAITING],
            window_waiting: 0,
            window_drew: false,
            window_took: [0; abi::display::KEYS_MAX as usize],
            window_done: 0,
            window_wanted: 0,
        }
    }

    fn start(&mut self, count: u32) {
        *self = KeyTimes::new();
        self.wanted = (count as usize).min(self.took.len());
        self.window_wanted = self.wanted;
        println!("[display] key to screen: timing the next {} keys", self.wanted);
    }

    /// Keys on their way to the shell.
    fn key(&mut self, bytes: &[u8]) {
        if self.wanted == 0 {
            return;
        }
        let now = taaj::monotonic_ns();
        for _ in bytes.iter().filter(|&&b| printable(b)) {
            if self.waiting < KEYS_WAITING && self.done + self.waiting < self.wanted {
                self.arrived[self.waiting] = now;
                self.waiting += 1;
            }
        }
    }

    /// A key pressed (or repeated) went to window `id`, not the
    /// terminal's.
    fn window_key(&mut self, id: Id) {
        if self.window_wanted == 0 || id == 0 {
            return;
        }
        if self.window != id {
            self.window = id;
            self.window_waiting = 0;
            self.window_drew = false;
        }
        if self.window_waiting < KEYS_WAITING {
            self.window_arrived[self.window_waiting] = taaj::monotonic_ns();
            self.window_waiting += 1;
        }
    }

    /// Window `id` sent damage: what it drew for the keys it was told,
    /// if they wait.
    fn window_damage(&mut self, id: Id) {
        if self.window_waiting > 0 && id == self.window {
            self.window_drew = true;
        }
    }

    /// The terminal wrote `count` characters, its next damage draws.
    fn wrote(&mut self, count: u32) {
        if self.waiting > 0 {
            self.echoed += count as usize;
        }
    }

    /// A batch's composition has just ended. If it held the terminal's
    /// damage (`drawn`), what the terminal said it wrote is on the screen.
    fn shown(&mut self, drawn: bool) {
        self.window_shown();
        if !drawn {
            return;
        }
        if self.echoed == 0 || self.waiting == 0 {
            self.echoed = 0;
            return;
        }
        let now = taaj::monotonic_ns();
        let ended = self.echoed.min(self.waiting);
        for &arrived in &self.arrived[..ended] {
            self.took[self.done] = now.saturating_sub(arrived);
            self.done += 1;
        }
        self.arrived.copy_within(ended..self.waiting, 0);
        self.waiting -= ended;
        self.echoed = 0;
        if self.done == self.wanted {
            let took = &mut self.took[..self.done];
            took.sort_unstable();
            println!(
                "[display] key to screen: {} keys, median {} us, worst {} us",
                took.len(),
                took[took.len() / 2] / 1000,
                took[took.len() - 1] / 1000
            );
            self.wanted = 0;
        }
    }
}

impl KeyTimes {
    /// A batch's composition has just ended: the keys whose window's
    /// damage it held are on the screen.
    fn window_shown(&mut self) {
        if !core::mem::take(&mut self.window_drew) || self.window_wanted == 0 {
            return;
        }
        let now = taaj::monotonic_ns();
        // Every key waiting counted: one past a line's last starts the
        // next line.
        for k in 0..self.window_waiting {
            self.window_took[self.window_done] = now.saturating_sub(self.window_arrived[k]);
            self.window_done += 1;
            if self.window_done == self.window_wanted {
                let took = &mut self.window_took[..self.window_done];
                took.sort_unstable();
                println!(
                    "[display] key to a window's frame: {} keys to window {}, median {} us, worst {} us",
                    took.len(),
                    self.window,
                    took[took.len() / 2] / 1000,
                    took[took.len() - 1] / 1000
                );
                self.window_done = 0;
            }
        }
        self.window_waiting = 0;
    }
}

/// The frames watched (gui-fast-1, `display bench frames`, said again
/// to end): every batch that drew the screen while it was on, timed from
/// its damage taken to the screen flushed - what a frame costs the
/// display, a scrolling terminal's or a dragged window's, as the main
/// loop draws it - and how many took longer than a 60 Hz screen's frame
/// (16.7 ms), the frames a user sees dropped. Meanwhile each window that
/// opens is timed to its program's first frame on the screen: from its
/// window's opening, and from the menu's start of it if the menu
/// started it.
#[derive(Default)]
struct Watch {
    on: bool,
    started: u64,
    /// Each drawn batch's cost, in ns, and the pixels it composed.
    costs: Vec<u64>,
    pixels: u64,
    /// The menu's last start: when, and the program's name.
    launched: Option<(u64, String)>,
    /// Windows opened and not yet drawn by their program: the window,
    /// when it opened, and when the menu started it.
    opening: Vec<(Id, u64, Option<(u64, String)>)>,
    /// Those whose program's first damage came in this batch.
    first: Vec<(Id, u64, Option<(u64, String)>)>,
}

/// A 60 Hz screen's frame, in ns.
const FRAME_60HZ: u64 = 16_666_667;

/// How long the busy cursor waits for a started program's window
/// (look-2), in ticks: 5 s, as Windows' "working in background".
const BUSY_MOST: u64 = 5 * abi::TICKS_PER_SECOND;
/// Starts waited for at once, at most.
const BUSY_KEPT: usize = 8;

impl Watch {
    /// `display bench frames`: on, or off and what was seen said.
    fn toggle(&mut self) {
        if !self.on {
            *self = Watch { on: true, started: taaj::monotonic_ns(), ..Watch::default() };
            println!("[display] frames: watching");
            return;
        }
        self.on = false;
        let elapsed = taaj::monotonic_ns().saturating_sub(self.started).max(1);
        let count = self.costs.len();
        let over = self.costs.iter().filter(|&&cost| cost > FRAME_60HZ).count();
        self.costs.sort_unstable();
        let at = |p: usize| self.costs.get((count.saturating_sub(1) * p) / 100).copied().unwrap_or(0) / 1000;
        println!(
            "[display] frames: {count} drawn in {} ms ({} a second), each: median {} us, p99 {} us, worst {} us, {} pixels composed on average; {over} longer than a 60 Hz frame",
            elapsed / 1_000_000,
            count as u64 * 1_000_000_000 / elapsed,
            at(50),
            at(99),
            at(100),
            self.pixels / (count as u64).max(1),
        );
        self.opening.clear();
        self.launched = None;
    }

    /// A drawn batch: what it cost, what it composed.
    fn frame(&mut self, cost: u64, pixels: u64) {
        if self.on && self.costs.len() < 100_000 {
            self.costs.push(cost);
            self.pixels += pixels;
        }
    }

    /// The menu started `name`.
    fn launch(&mut self, name: &str) {
        if self.on {
            self.launched = Some((taaj::monotonic_ns(), String::from(name)));
        }
    }

    /// Window `id` opened.
    fn opened(&mut self, id: Id) {
        if self.on && self.opening.len() < 16 {
            self.opening.push((id, taaj::monotonic_ns(), self.launched.take()));
        }
    }

    /// Window `id`'s program sent damage.
    fn damage(&mut self, id: Id) {
        if let Some(at) = self.opening.iter().position(|o| o.0 == id) {
            self.first.push(self.opening.swap_remove(at));
        }
    }

    /// A batch's composition has just ended: the first frames it held
    /// are on the screen.
    fn shown(&mut self) {
        if self.first.is_empty() {
            return;
        }
        let now = taaj::monotonic_ns();
        for (id, opened, launched) in self.first.drain(..) {
            match launched {
                Some((at, name)) => println!(
                    "[display] frames: window {id}'s first frame on the screen {} us after it opened, {} us after the menu started {name}",
                    now.saturating_sub(opened) / 1000,
                    now.saturating_sub(at) / 1000
                ),
                None => println!("[display] frames: window {id}'s first frame on the screen {} us after it opened", now.saturating_sub(opened) / 1000),
            }
        }
    }
}

fn printable(byte: u8) -> bool {
    (0x20..0x7F).contains(&byte)
}

/// Most messages taken in before the screen is brought up to date: a
/// program that never stops printing must not keep the screen frozen.
const BATCH: usize = 64;

/// Pixels of our own, in a memory object: the back buffer.
struct Pixels {
    base: *mut u32,
    width: u32,
    height: u32,
}

/// Given back when replaced - the desktop at a new size (K232).
impl Drop for Pixels {
    fn drop(&mut self) {
        let _ = taaj::memory_unmap(self.base.cast());
    }
}

impl Pixels {
    fn new(width: u32, height: u32) -> Option<Pixels> {
        let bytes = (u64::from(width) * u64::from(height) * 4).next_multiple_of(taaj::page_size());
        let memory = taaj::memory_create(bytes).ok()?;
        let base = taaj::memory_map(memory, true).ok()?.cast::<u32>();
        // The mapping stays as long as the process: the handle is not
        // needed again.
        let _ = taaj::close(memory);
        Some(Pixels { base, width, height })
    }

    fn surface(&mut self) -> Surface<'_> {
        // SAFETY: a mapping of at least width x height pixels, made in
        // `new`, this process's alone, written only through this slice
        // while `self` is borrowed mutably.
        let pixels = unsafe { core::slice::from_raw_parts_mut(self.base, self.width as usize * self.height as usize) };
        Surface::new(pixels, self.width, self.height, self.width as usize).expect("exactly width x height")
    }

    fn image(&self) -> Image<'_> {
        // SAFETY: as in `surface`, read while `self` is borrowed.
        let pixels = unsafe { core::slice::from_raw_parts(self.base, self.width as usize * self.height as usize) };
        Image::new(pixels, self.width, self.height, self.width as usize).expect("exactly width x height")
    }
}

/// The screen itself.
struct Screen {
    fb: FramebufferInfo,
    base: *mut u8,
    /// How big the framebuffer's memory is: the most monitors may take
    /// (K232).
    bytes: u64,
    format: Format,
    /// The monitors the framebuffer shows (K232: one, or several side by
    /// side on a virtio GPU), each with its scale - each of the desktop's
    /// pixels a square that many pixels wide there (K124, `gui::screen`):
    /// 1 but on a screen of many pixels.
    layout: Monitors,
    /// The pointer's pictures (look-2, `gui::cursor`), drawn once and
    /// kept; the shape, the look and the size it is drawn in now (the
    /// side in pixels follows from the monitor's scale, or the
    /// magnifier's); and the side last fitted, the one kept when memory
    /// runs low.
    cursors: gui::cursor::Cursors,
    cursor: (CursorShape, Look, u8),
    cursor_side: u32,
    /// A virtio GPU's screen (K123): where the flushes are told, and what
    /// changed since the last one, in the screen's pixels - rectangles
    /// kept apart (gpu-2), so the host copies only what changed.
    gpu: Option<Handle>,
    changed: virtio::gpu::Batch,
    /// The GPU's cursor plane (k229-1): asked for once the screen is up,
    /// on when the driver answers 1 - the arrow is then the host's to
    /// draw over the screen, not drawn into it.
    plane: Plane,
    /// What the driver was last told (idl/gpu.idl): the picture's shape,
    /// look and side (look-2), and where its hot spot is (None: hidden).
    plane_shape: Option<(CursorShape, Look, u32)>,
    plane_at: Option<(u32, u32)>,
    /// A Cursor record for the next flush, after its rectangles.
    plane_record: Option<[u8; virtio::gpu::RECORD]>,
    /// The GPU's part of the next flush (k229-compose-1): where windows
    /// composed on the GPU are drawn (Blit), the rectangles drawn by
    /// blits alone (Show), and whether to ask when it is shown
    /// (Present, with the next serial).
    blits: Vec<virtio::compose::Place>,
    shows: Vec<virtio::gpu::Rect>,
    present: bool,
    serial: u32,
    /// What is laid over the blitted pieces (k229-blend-1): the shadows
    /// of the windows above and the grips, in the screen's pixels - and
    /// how many a full message left out (said, not drawn).
    shades: Vec<virtio::blend::Shade>,
    shades_dropped: u64,
    /// The driver's records on the Hello's channel, for the server to
    /// read (Bound, Unbound, Presented), and whether the driver ended
    /// since the server last looked.
    answers: Vec<[u32; 4]>,
    driver_ended: bool,
    /// The arrow drawn into the screen (no cursor plane): where, in the
    /// desktop's pixels, and where it was drawn or taken away since the
    /// last batch - the CPU's picture copied there, which the GPU's
    /// blits must cover again (k229-compose-1).
    arrow_at: Option<Rect>,
    arrow_touched: Vec<Rect>,
    /// What the driver last said of its outputs (desktop-k232-1,
    /// hot-plug), for the server to lay the desktop out on - or
    /// (desktop-k232-2, gui::screen::OUTPUTS_NOW) to know their sizes
    /// in mm by. The message's kind and the outputs.
    outputs: Option<(u8, Vec<gui::screen::Output>)>,
    /// Windows' memory kept as the GPU's textures (k229-blend-2): the
    /// rectangles their programs drew, to copy to the host before the
    /// next batch's blits (Upload); whether windows are to be kept so
    /// (`display bench textures off|on`), and all of them or only the
    /// translucent ones (`textures_all`, below); and whether this driver
    /// said it cannot (no 3D: asked no more until the next driver).
    uploads: Vec<virtio::texture::Upload>,
    textures: bool,
    /// Every window's memory a texture (`display bench textures on`),
    /// not only translucent windows' (the default). Without an IOMMU
    /// the driver copies what a program draws and the batch waits for
    /// the GPU's draws: an opaque window copied by the CPU is shown
    /// faster (k229-blend-2's numbers: softpipe's glspin 102 frames a
    /// second composed on the CPU, 37 as a texture), while a translucent
    /// one is mixed on the CPU, pixel by pixel, 2 to 5 ms a frame.
    textures_all: bool,
    textures_refused: bool,
    /// Rectangles whose blits a refused message took with it
    /// (k229-blend-2): composed again next frame - the CPU left holes
    /// there for the GPU to fill. In the desktop's pixels, as the damage
    /// is: `drawn` holds each blit's and show's desktop rectangle as it
    /// is made (the records themselves are in the screen's pixels - a
    /// monitor's place and scale, or the magnifier's view).
    redo: Vec<Rect>,
    drawn: Vec<Rect>,
    /// Unbinds the driver's channel had no room for (k229-blend-2): sent
    /// with the next flush, before its blits - a texture or share left
    /// bound would be kept by the driver for good (16 textures at most).
    /// A Bind or an Adopt of the same window takes its place: the driver
    /// lets go whatever the window had first.
    unbinds: Vec<u32>,
}

/// Where a part of the desktop is shown on the screen (k229-blend-1): the
/// desktop's `desk` rectangle from `screen`'s corner on, each pixel a
/// `scale` square - a monitor, or the magnifier's view.
struct View {
    desk: Rect,
    screen: (i32, i32),
    scale: u32,
}

/// The GPU's cursor plane (k229-1): the channel the driver answers on
/// and keeps while it runs - its closing says the driver ended.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Plane {
    /// None: no GPU, or no answer channel to be had. The arrow is drawn
    /// into the screen.
    None,
    /// Asked; drawn into the screen until the answer.
    Asked(Handle),
    On(Handle),
    /// The driver has no plane - the arrow is drawn into the screen -
    /// but its channel is kept: its answers about windows composed on
    /// the GPU (k229-compose-1) and its outputs (desktop-k232-1) come
    /// on it.
    Without(Handle),
}

impl Screen {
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

    /// `rect` of the screen (its pixels) was drawn: for the GPU to show.
    fn touch(&mut self, rect: Rect) {
        if self.gpu.is_some() {
            let on = rect.clip(&Rect::new(0, 0, self.fb.width, self.fb.height));
            if !on.is_empty() {
                // Clipped to the screen: x and y are not negative.
                self.changed.add(virtio::gpu::Rect { x: on.x as u32, y: on.y as u32, width: on.width, height: on.height });
            }
        }
    }

    /// What changed, told to the GPU's driver (K123): it copies it to the
    /// host's screen and shows it. One message, every rectangle in it.
    /// And where the arrow is now, on the cursor plane (k229-1): a
    /// record after the rectangles.
    ///
    /// The GPU's part (k229-compose-1) after them: each Blit (two
    /// records), each Show, and a Present when anything was blitted -
    /// the driver does the copies, then the blits, then shows it all.
    fn flush(&mut self) -> Option<u32> {
        let gpu = self.gpu?;
        if self.changed.is_empty() && self.plane_record.is_none() && self.blits.is_empty() && self.shows.is_empty() && self.uploads.is_empty() && self.unbinds.is_empty() {
            self.shades.clear();
            return None;
        }
        let records = self.changed.rects().len() + 1 + self.unbinds.len() + self.uploads.len() + virtio::compose::BLIT_RECORDS * self.blits.len() + self.shows.len() + 1;
        // The shades after them (k229-blend-1), as many as the message
        // and the driver's batch hold: past that a shadow or a grip is
        // missing over a GPU window for this frame - never the window's
        // memory shown.
        let room = (abi::MESSAGE_MAX as usize / virtio::gpu::RECORD).saturating_sub(records).min(virtio::blend::SHADES_MAX);
        let shades = core::mem::take(&mut self.shades);
        if shades.len() > room {
            if self.shades_dropped == 0 {
                println!("[display] {} shades over GPU windows in one frame: {} left out (no room)", shades.len(), shades.len() - room);
            }
            self.shades_dropped += (shades.len() - room) as u64;
        }
        let mut message = Vec::with_capacity(virtio::gpu::RECORD * (records + shades.len().min(room)));
        for r in self.changed.rects() {
            for field in [r.x, r.y, r.width, r.height] {
                message.extend_from_slice(&field.to_le_bytes());
            }
        }
        if let Some(record) = self.plane_record {
            message.extend_from_slice(&record);
        }
        for &window in &self.unbinds {
            message.extend_from_slice(&virtio::compose::record([virtio::compose::MARK_UNBIND, window, 0, 0]));
        }
        // What windows' programs drew, for their textures (k229-blend-2):
        // the driver copies it up before any blit.
        for upload in &self.uploads {
            if let Some(record) = virtio::texture::upload_record(upload) {
                message.extend_from_slice(&record);
            }
        }
        for place in &self.blits {
            message.extend_from_slice(&virtio::compose::blit_records(place));
        }
        for r in &self.shows {
            if let Some(record) = virtio::compose::show_record(*r) {
                message.extend_from_slice(&record);
            }
        }
        for shade in shades.iter().take(room) {
            if let Some(record) = virtio::blend::shade_record(shade) {
                message.extend_from_slice(&record);
            }
        }
        let present = self.present.then(|| self.serial.wrapping_add(1));
        if let Some(serial) = present {
            message.extend_from_slice(&virtio::compose::record([virtio::compose::MARK_PRESENT, serial, 0, 0]));
        }
        // A driver with no room: these join the next flush - but the
        // blits are of this frame, and a later frame sends its own.
        let sent = message.len() <= abi::MESSAGE_MAX as usize && taaj::send(gpu, &message, &[]).is_ok();
        let drawn = core::mem::take(&mut self.drawn);
        if !sent {
            // The blits and shows lost: their places drawn again next
            // frame (holes left by the CPU are filled only by them).
            self.redo.extend(drawn);
        }
        (self.blits, self.shows, self.present) = (Vec::new(), Vec::new(), false);
        if !sent {
            return None;
        }
        self.unbinds.clear();
        self.changed = virtio::gpu::Batch::default();
        self.plane_record = None;
        // Kept until sent, as the copies are: a texture missing what its
        // program drew would show it stale.
        self.uploads.clear();
        if let Some(serial) = present {
            self.serial = serial;
        }
        present
    }

    /// Whether windows can be composed on the GPU (k229-compose-1): a
    /// virtio GPU's screen whose driver is there to answer.
    fn gpu_composes(&self) -> bool {
        self.gpu.is_some() && matches!(self.plane, Plane::On(_) | Plane::Without(_))
    }

    /// Whether windows' memory is to be kept as the GPU's textures
    /// (k229-blend-2): a GPU that composes, the textures wanted, and the
    /// driver not having said it cannot.
    fn textures_wanted(&self) -> bool {
        self.gpu_composes() && self.textures && !self.textures_refused
    }

    /// Window `window`'s memory (`memory`, `width` x `height` pixels,
    /// rows `width` apart) handed to the driver to keep as a texture
    /// (gpu.idl's Adopt) - READ only: the driver, and through it the
    /// device, can never write a program's pixels. Its answer (Bound)
    /// comes on the Hello's channel.
    fn adopt(&mut self, window: u32, width: u32, height: u32, memory: Handle) -> bool {
        let Some(gpu) = self.gpu.filter(|_| self.textures_wanted()) else { return false };
        let Some(record) = virtio::texture::adopt_record(&virtio::texture::Adopt { window, width, height, stride: width * 4 }) else { return false };
        let Ok(read) = taaj::duplicate(memory, abi::rights::READ | abi::rights::TRANSFER) else { return false };
        if taaj::send(gpu, &record, &[read]).is_err() {
            let _ = taaj::close(read);
            return false;
        }
        self.unbinds.retain(|&w| w != window);
        true
    }

    /// Window `window`'s share `share` and its proof passed to the
    /// driver (gpu.idl's Bind); its answer comes on the Hello's channel.
    fn bind(&mut self, window: u32, share: u32, proof: Handle) -> bool {
        let Some(gpu) = self.gpu.filter(|_| self.gpu_composes()) else {
            let _ = taaj::close(proof);
            return false;
        };
        let record = virtio::compose::record([virtio::compose::MARK_BIND, window, share, 0]);
        if taaj::send(gpu, &record, &[proof]).is_err() {
            let _ = taaj::close(proof);
            return false;
        }
        self.unbinds.retain(|&w| w != window);
        true
    }

    /// Window `window` shows no share now (gpu.idl's Unbind) - nor its
    /// memory's texture. A channel with no room keeps it for the next
    /// flush (`unbinds`).
    fn unbind(&mut self, window: u32) {
        if let Some(gpu) = self.gpu {
            if taaj::send(gpu, &virtio::compose::record([virtio::compose::MARK_UNBIND, window, 0, 0]), &[]).is_err() && !self.unbinds.contains(&window) {
                self.unbinds.push(window);
            }
        }
    }

    /// The desktop's `piece` of window `window`, whose content's corner
    /// is at (`content_x`, `content_y`), drawn by the GPU: a Blit for
    /// each monitor that shows part of it, at that monitor's scale (as
    /// `present` copies) - and over it `over`, the shades of what lies
    /// on that piece (k229-blend-1: its grip, the shadows of the windows
    /// above it), in the desktop's pixels, cut to the piece.
    fn gpu_blit(&mut self, window: u32, content_x: i32, content_y: i32, opacity: u8, piece: Rect, over: &[gui::compose::Shade]) {
        let layout = self.layout;
        for m in layout.monitors() {
            let (w, h) = m.desk_size();
            let view = View { desk: Rect::new(m.desk_x as i32, 0, w, h), screen: (m.x as i32, m.y as i32), scale: m.scale };
            self.gpu_place(window, (content_x, content_y), opacity, piece, over, &view);
        }
    }

    /// `piece` of a window's content (its corner at `content`) and the
    /// shades over it, drawn by the GPU where `view` shows that part of
    /// the desktop: a monitor (`gpu_blit`), or the magnifier's view
    /// (k229-blend-1) - laid over what is there at `opacity` of 255
    /// (k229-blend-2: translucency, K231).
    fn gpu_place(&mut self, window: u32, content: (i32, i32), opacity: u8, piece: Rect, over: &[gui::compose::Shade], view: &View) {
        let part = piece.clip(&view.desk);
        if part.is_empty() {
            return;
        }
        let s = view.scale;
        let to = |x: i32, y: i32| (view.screen.0 + (x - view.desk.x) * s as i32, view.screen.1 + (y - view.desk.y) * s as i32);
        let (to_x, to_y) = to(part.x, part.y);
        let (src_x, src_y) = (part.x - content.0, part.y - content.1);
        if to_x < 0 || to_y < 0 || src_x < 0 || src_y < 0 || part.width > 0xFFFF || part.height > 0xFFFF {
            return;
        }
        self.blits.push(virtio::compose::Place { window, x: to_x as u32, y: to_y as u32, src_x: src_x as u32, src_y: src_y as u32, width: part.width, height: part.height, scale: s, clear: 255 - u32::from(opacity) });
        self.drawn.push(part);
        self.present = true;
        let screen = Rect::new(0, 0, self.fb.width, self.fb.height);
        for shade in over {
            let on = shade.rect.clip(&part);
            if on.is_empty() {
                continue;
            }
            let (x, y) = to(on.x, on.y);
            let r = Rect::new(x, y, on.width * s, on.height * s).clip(&screen);
            if !r.is_empty() {
                self.shades.push(virtio::blend::Shade { x: r.x as u32, y: r.y as u32, width: r.width, height: r.height, colour: shade.colour });
            }
        }
    }

    /// The desktop's `area`, drawn by blits alone: shown on each monitor
    /// without a copy of the guest's memory (gpu.idl's Show).
    fn gpu_show(&mut self, area: Rect) {
        self.drawn.push(area);
        let layout = self.layout;
        for (m, (x, y, width, height)) in layout.parts((area.x, area.y, area.width, area.height)) {
            let s = m.scale;
            let (to_x, to_y) = (m.x as i32 + (x - m.desk_x as i32) * s as i32, m.y as i32 + y * s as i32);
            let on = Rect::new(to_x, to_y, width * s, height * s).clip(&Rect::new(0, 0, self.fb.width, self.fb.height));
            if !on.is_empty() {
                self.shows.push(virtio::gpu::Rect { x: on.x as u32, y: on.y as u32, width: on.width, height: on.height });
            }
        }
    }

    /// Whether the arrow is on the GPU's cursor plane (k229-1).
    fn plane(&self) -> bool {
        matches!(self.plane, Plane::On(_))
    }

    /// The channel the GPU's driver answers on, while there is one.
    fn plane_channel(&self) -> Option<Handle> {
        match self.plane {
            Plane::Asked(channel) | Plane::On(channel) | Plane::Without(channel) => Some(channel),
            Plane::None => None,
        }
    }

    /// The GPU's driver asked whether it has a cursor plane (k229-1,
    /// Hello): a channel made, its sending end sent along for the
    /// answer. Drawn into the screen until then.
    fn ask_plane(&mut self) {
        let Some(gpu) = self.gpu else { return };
        let Ok((ours, theirs)) = taaj::channel_create() else {
            println!("[display] no channel for the GPU's answer: the arrow drawn into the screen");
            return;
        };
        let mut record = [0u8; virtio::gpu::RECORD];
        let hello = protocols::gpu::Hello { mark: virtio::gpu::MARK_HELLO, unused: 0, unused2: 0, unused3: 0 };
        let sent = hello.encode(&mut record).is_some() && taaj::send(gpu, &record, &[theirs]).is_ok();
        if sent {
            self.plane = Plane::Asked(ours);
        } else {
            let _ = (taaj::close(ours), taaj::close(theirs));
            println!("[display] the GPU's driver took no question about its cursor plane: the arrow drawn into the screen");
        }
    }

    /// The GPU's driver answered, or ended (k229-1). Answered 1: the
    /// arrow, if drawn, taken out of the screen and put on the plane.
    /// Answered 0: drawn as before. Ended (its end closed - init starts
    /// a new one, desktop-8): the arrow drawn into the screen at once,
    /// where the host's cursor went with the driver, and the next driver
    /// asked. False if the channel waited on changed.
    fn plane_event(&mut self, arrow: &mut Sprite, x: i32, y: i32) -> bool {
        let Some(channel) = self.plane_channel() else { return false };
        // Three kinds of message come on it: the plane's one-byte answer;
        // the GPU composition's records (k229-compose-1), RECORD (16)
        // bytes each; and the outputs (desktop-k232-1, -2), 2 +
        // OUTPUT_SIZE (13) x count bytes - never 16, so the length tells
        // them apart (Unbound's and Presented's u32 kinds, 2 and 3, begin
        // as OUTPUTS and OUTPUTS_NOW do).
        let mut answer = [0u8; 2 + gui::screen::OUTPUT_SIZE * gui::screen::OUTPUTS_MAX];
        let mut stray = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let received = taaj::receive(channel, &mut answer, &mut stray);
        if let Ok((_, count)) = received {
            for &handle in &stray[..count] {
                let _ = taaj::close(handle);
            }
        }
        match received {
            // The GPU's composition (k229-compose-1): a record, for the
            // server (`Server::gpu_answered`).
            Ok((virtio::gpu::RECORD, _)) => {
                if let Some(fields) = virtio::compose::fields(&answer[..virtio::gpu::RECORD]) {
                    self.answers.push(fields);
                }
                true
            }
            // Its outputs (desktop-k232-1), and their sizes in mm
            // (desktop-k232-2): for the server, after this.
            Ok((n, _)) if n > 1 => {
                match gui::screen::outputs_from_bytes(&answer[..n]) {
                    Some(outputs) => self.outputs = Some(outputs),
                    None => println!("[display] the GPU's driver sent {n} bytes that are not its outputs: ignored"),
                }
                true
            }
            Ok((1, _)) if answer[0] == 1 && self.plane == Plane::Asked(channel) => {
                let drawn = arrow.shown().is_some();
                self.hide_arrow(arrow);
                self.plane = Plane::On(channel);
                (self.plane_shape, self.plane_at) = (None, None);
                if drawn {
                    self.show_arrow(arrow, x, y);
                }
                println!("[display] the arrow on the GPU's cursor plane");
                true
            }
            Ok((1, _)) if answer[0] == 0 => {
                // The channel kept: the driver's other answers come on it
                // (k229-compose-1), and its outputs (desktop-k232-1). Still
                // waited on, the same handle.
                self.plane = Plane::Without(channel);
                println!("[display] the GPU's driver has no cursor plane: the arrow drawn into the screen");
                true
            }
            // Nothing else is ever sent: a second answer is ignored.
            Ok(_) => true,
            Err(_) => {
                let _ = taaj::close(channel);
                // Its windows' GPU pixels went with it (k229-compose-1).
                self.driver_ended = true;
                (self.blits, self.shows, self.present) = (Vec::new(), Vec::new(), false);
                self.shades.clear();
                // Its textures too (k229-blend-2); the next driver is asked
                // afresh.
                self.uploads.clear();
                self.unbinds.clear();
                self.drawn.clear();
                self.textures_refused = false;
                let shown = self.plane() && self.plane_at.is_some();
                self.plane = Plane::None;
                (self.plane_shape, self.plane_at, self.plane_record) = (None, None, None);
                if shown {
                    self.show_arrow(arrow, x, y);
                }
                println!("[display] the GPU's driver ended: the arrow drawn into the screen until the next one answers");
                self.ask_plane();
                false
            }
        }
    }

    /// The arrow on the cursor plane hidden (the magnifier draws its
    /// own; the screen put away): told with the next flush.
    fn plane_hide(&mut self) {
        if self.plane() && self.plane_at.take().is_some() {
            self.plane_record = cursor_record(0, 0, false);
        }
    }

    /// Whether the arrow is shown, drawn or on the plane.
    fn arrow_drawn(&self, arrow: &Sprite) -> bool {
        arrow.shown().is_some() || (self.plane() && self.plane_at.is_some())
    }

    /// The arrow hidden, on either path.
    fn put_arrow_away(&mut self, arrow: &mut Sprite) {
        self.hide_arrow(arrow);
        self.plane_hide();
    }

    /// A virtio GPU's screen off or on (K244): one byte to its driver,
    /// 0 off, 1 on - which it tells apart from a flush's 16. A
    /// firmware's framebuffer has no such switch: there, black is all.
    fn power(&mut self, on: bool) {
        if let Some(gpu) = self.gpu {
            let _ = taaj::send(gpu, &[u8::from(on)], &[]);
        }
    }

    /// `display bench`: the GPU's driver asked what the flushes since
    /// the last report cost - it prints it, `part` naming the part. What
    /// changed is sent first, so it counts in this part. Neither may be
    /// lost: on one CPU the bench keeps the driver from running, its
    /// channel fills, and a refused flush only joins the next - but a
    /// refused report would never come. So both wait for room, a second
    /// at most - asleep a tick at a time, not yielding: the display runs
    /// at the interactive priority and the driver below it, and a yield
    /// gives the CPU only to a thread as high (the first try lost both
    /// reports exactly so).
    fn report(&mut self, part: u32) {
        let Some(gpu) = self.gpu else { return };
        let deadline = taaj::ticks() + 100;
        self.flush();
        while !self.changed.is_empty() && taaj::ticks() < deadline {
            taaj::sleep(1);
            self.flush();
        }
        let mut message = [0u8; 16];
        message[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        message[4..8].copy_from_slice(&part.to_le_bytes());
        while taaj::send(gpu, &message, &[]).is_err() {
            if taaj::ticks() >= deadline {
                println!("[display] the GPU's driver took no report for a second: part {part} not reported");
                return;
            }
            taaj::sleep(1);
        }
    }

    /// The desktop's size: the monitors' parts side by side, each its
    /// screen's size scaled down.
    fn desktop(&self) -> (u32, u32) {
        self.layout.desktop()
    }

    /// The sprite made the picture of the cursor chosen (`cursor`) at
    /// `scale` - a monitor's, or the magnifier's times its zoom - drawn
    /// (and kept in `cursors`) if it was not: hidden first if it
    /// changes. Memory refused, the picture it has is kept. The key
    /// of the picture asked for.
    fn fit_arrow(&mut self, arrow: &mut Sprite, scale: u32) -> (CursorShape, Look, u32) {
        let (shape, look, size) = self.cursor;
        let key = (shape, look, gui::cursor::side(size, scale));
        self.cursor_side = key.2;
        if arrow.key() != Some(key) {
            self.hide_arrow(arrow);
            if let Some(picture) = self.cursors.get(key.0, key.1, key.2) {
                arrow.set(picture);
            }
        }
        key
    }

    /// The pointer, its hot spot at (x, y) of the desktop: on the monitor
    /// that shows that point, where that pixel's square starts, as big as
    /// its size at that monitor's scale (look-2: drawn at that size, not
    /// made bigger by whole pixels).
    ///
    /// On the GPU's cursor plane (k229-1) if it fits there (at most
    /// `gui::cursor::PLANE_MAX` a side): its picture sent if it changed,
    /// then its place - nothing drawn, nothing copied to the host. A
    /// bigger one is drawn into the screen, the plane hidden - one
    /// choice, made here, so no picture is left on the other path.
    fn show_arrow(&mut self, arrow: &mut Sprite, x: i32, y: i32) {
        let (desk_x, desk_y) = (x, y);
        let (x, y, scale) = self.layout.to_screen(x, y);
        let key = self.fit_arrow(arrow, scale);
        // A shape the plane does not have and could not be sent (a full
        // channel, no memory) is drawn in software this time, never the
        // old shape left at the new place (look-2's review).
        if self.plane() && key.2 <= gui::cursor::PLANE_MAX && (self.plane_shape == Some(key) || self.send_shape(key)) {
            self.hide_arrow(arrow);
            self.plane_shape = Some(key);
            let at = (x.max(0) as u32, y.max(0) as u32);
            if self.plane_at != Some(at) {
                self.plane_at = Some(at);
                self.plane_record = cursor_record(at.0, at.1, true);
            }
            return;
        }
        self.plane_hide();
        let format = self.format;
        arrow.show(&mut self.surface(), &format, x, y);
        if let Some(covered) = arrow.covered() {
            self.touch(covered);
        }
        // In the desktop's pixels: no smaller than on the screen.
        let (hot_x, hot_y) = arrow.hot();
        let at = Rect::new(desk_x - hot_x, desk_y - hot_y, arrow.side(), arrow.side());
        self.arrow_at = Some(at);
        self.arrow_touched.push(at);
    }

    /// The picture of `key` to the GPU's driver (k229-1, Shape; look-2:
    /// any shape, look and size up to PLANE_MAX), straight ARGB - what
    /// QEMU's virtio-gpu keeps as its cursor, which its GTK and SDL front
    /// ends take straight - with its hot spot. Whether it was sent (a
    /// full channel, or no memory: tried again at the next move).
    fn send_shape(&mut self, key: (CursorShape, Look, u32)) -> bool {
        let Some(gpu) = self.gpu else { return false };
        let Some(picture) = self.cursors.get(key.0, key.1, key.2) else { return false };
        let (side, hot) = (picture.side, picture.hot);
        let count = (side * side) as usize;
        let mut argb = Vec::new();
        if side > gui::cursor::PLANE_MAX || argb.try_reserve_exact(count).is_err() {
            return false;
        }
        argb.resize(count, 0);
        picture.argb(&mut argb);
        // Every buffer asked with try_reserve: no memory is a shape not
        // sent (look-2's review), never the display ended.
        let (mut pixels, mut message) = (Vec::new(), Vec::new());
        if pixels.try_reserve_exact(4 * count).is_err() || message.try_reserve_exact(virtio::gpu::RECORD + 4 * count).is_err() {
            return false;
        }
        pixels.extend(argb.iter().flat_map(|pixel| pixel.to_le_bytes()));
        message.resize(virtio::gpu::RECORD + 4 * count, 0);
        let shape = protocols::gpu::Shape { mark: virtio::gpu::MARK_SHAPE, width: side as u16, height: side as u16, hot_x: hot.0.max(0) as u16, hot_y: hot.1.max(0) as u16, unused: 0, pixels: &pixels };
        let Some(length) = shape.encode(&mut message) else { return false };
        length <= abi::MESSAGE_MAX as usize && taaj::send(gpu, &message[..length], &[]).is_ok()
    }

    /// The desktop's `area` of `back` to the screen: each part on the
    /// monitor that shows it, each pixel a square of that monitor's scale.
    fn present(&mut self, back: &Image<'_>, area: Rect) {
        let layout = self.layout;
        for (m, (x, y, width, height)) in layout.parts((area.x, area.y, area.width, area.height)) {
            let s = m.scale;
            let (to_x, to_y) = (m.x as i32 + (x - m.desk_x as i32) * s as i32, m.y as i32 + y * s as i32);
            self.surface().copy_scaled_at(back, Rect::new(x, y, width, height), s, to_x, to_y);
            self.touch(Rect::new(to_x, to_y, width * s, height * s));
        }
    }

    fn hide_arrow(&mut self, arrow: &mut Sprite) {
        if let Some(covered) = arrow.covered() {
            self.touch(covered);
        }
        arrow.hide(&mut self.surface());
        // Where it was is the CPU's picture again, copied to the host:
        // the GPU draws its windows there again (k229-compose-1).
        if let Some(was) = self.arrow_at.take() {
            self.arrow_touched.push(was);
        }
    }

    /// The desktop's rectangle the arrow drawn into the screen covers
    /// at most (k229-compose-1): left out of the GPU's blits. None on
    /// the cursor plane.
    fn arrow_rect(&self) -> Option<Rect> {
        self.arrow_at
    }
}

/// A Cursor record (idl/gpu.idl, k229-1): the arrow's tip at (x, y) of
/// the screen, shown or hidden.
fn cursor_record(x: u32, y: u32, shown: bool) -> Option<[u8; virtio::gpu::RECORD]> {
    let mut record = [0u8; virtio::gpu::RECORD];
    let cursor = protocols::gpu::Cursor { mark: virtio::gpu::MARK_CURSOR, x, y, shown: u32::from(shown) };
    cursor.encode(&mut record).map(|_| record)
}

/// The desktop behind the windows: the panel's band, and under it the
/// generated wallpaper (ui-polish-1, `look::Wallpaper`) or the user's
/// picture - any part of it can be drawn again on its own.
struct Backdrop {
    height: u32,
    band_end: u32,
    /// The panel's colour, its bottom line's, and its text's (the
    /// system's name on the system's own screen, K125).
    band: u32,
    band_line: u32,
    band_text: u32,
    /// The system's name on the system's own screen: where, how big.
    title_x: i32,
    title_y: i32,
    title_scale: u32,
    navy: u32,
    /// The desk's picture when no program gave one (ui-polish-1): made
    /// in code for the desk's size and the theme, dark or light.
    wallpaper: look::Wallpaper,
    format: Format,
    /// High contrast (K127): the desktop black, not a gradient.
    contrast: bool,
    /// The light theme (K231): a pale gradient. High contrast wins.
    light: bool,
    /// The desk's width: the wallpaper covers it, band to foot.
    width: u32,
    /// The desktop's picture (K231), if a program gave one. High
    /// contrast wins over it: the plain black desk stays. Changed only
    /// through `set_wall`, which lets the desk's pixels go.
    wall: Option<Wall>,
    /// The desk as drawn (gui-fast-1): the wallpaper - the picture, or
    /// the generated one, or both - made once in pixels for the rows
    /// from the band's end down, and copied from then on. Before, every
    /// composition worked out each desk pixel again (`Wallpaper::rgb`, a
    /// few multiplications a channel, or the picture's placement a
    /// pixel at a time): ~5 ns a pixel, 10 of a whole 1920x1080 frame's
    /// 14 ms. A copy is ~0.15 ns. Made again when the picture, the
    /// theme or the desk's size changes (the size it was made for kept
    /// with it); none if its memory cannot be had - then drawn as before.
    /// Let go while memory runs low (`let_desk_go`, batch2-gui-fix-1).
    desk: Option<(u32, u32, u32, Pixels)>,
    /// The kernel's memory-pressure signal (K86), if it could be had:
    /// waited on while the desk's pixels are kept, which are a cache -
    /// 3.9 MiB at 1280x800, 7.9 at 1920x1080 - let go when it is ready
    /// (batch2-gui-fix-1). Kept for good, they were in every
    /// hibernation's snapshot and beside it, and on hibernate64-uefi-
    /// test's 254 MiB machine that was past the margin about half the
    /// time (stack-batch-2).
    pressure: Option<Handle>,
    /// The panel frosted (look-1, docs/design/look.md §4): the opacity
    /// of the band's colour over the blurred wallpaper, or None - solid
    /// (transparency off, high contrast, a format not of bytes).
    glass: Option<u8>,
    /// The frosted band as drawn, its rows above the line: the desk's
    /// first rows - the wallpaper just below the panel, moved up -
    /// blurred once, the band's colour laid over at `glass`; with the
    /// band's colours and the opacity it was made for. Copied each frame
    /// as the solid band was filled (1920 x 40 x 4 B = 300 KiB). Made
    /// with the desk's pixels and let go with them (memory pressure):
    /// until they are made again the band is drawn solid. None inside:
    /// tried for these and the memory was not there - not tried again
    /// at every frame, only when the desk or the colours change.
    frost: Option<((u32, u32, u8), Option<Pixels>)>,
    /// Whether the band was last drawn whole frosted (look-1): when the
    /// glass comes or goes - made, let go under memory pressure, turned
    /// off - the composition takes the whole band (`band_turned`), not
    /// only what is damaged, or the panel would show solid patches in
    /// glass, or glass in a solid band.
    drawn_frosted: bool,
    /// When memory was last seen low after the desk's pixels were let
    /// go, in ns since the boot (0: never let go): not made again for
    /// DESK_REST_NS after, so a machine near its low line does not make
    /// and let go 4 MiB over and over.
    low_at: u64,
}

/// How long memory must not be seen low before the desk's pixels are
/// made again after they were let go (batch2-gui-fix-1): the desk is
/// worked out a pixel at a time meanwhile, as before gui-fast-1 - the
/// same pixels, so nothing on the screen changes either way. At most
/// one 4 MiB make in this time, however near its low line a machine
/// stays.
const DESK_REST_NS: u64 = 30_000_000_000;

/// How long after the last change where the start menu opens its glass
/// is made ahead (look-2, `Server::prepare_menu`): half a second, so a
/// window that draws there all the time (a clock, a video) is blurred
/// twice a second at most, and only while the menu is closed.
const MENU_PREP_TICKS: u64 = abi::TICKS_PER_SECOND / 2;

/// The hold's name for the wallpaper (K204): not "window.", so that
/// `restore_windows` never takes it for a window.
const WALLPAPER_KEPT: &str = "wallpaper";
/// The display's own state in its hold (K204's rest, desktop-19):
/// `gui::desktop::Session`. Not under `window.`, so `restore_windows`
/// never takes it for a window.
const SESSION_KEPT: &str = "display.session";
// A kept session's limits are the display's own.
const _: () = assert!(gui::desktop::ACCEL_MAX == abi::display::ACCEL_MAX && gui::desktop::ACCEL_MAX == Acceleration::MAX);
const _: () = assert!(gui::desktop::ZOOM_MAX == 3);

/// A wallpaper: the giving program's pixels, in a sealed memory object
/// (`Window::wallpaper`), mapped read-only - drawn from in place, not
/// copied, so it costs the display no memory of its own.
struct Wall {
    memory: Handle,
    pixels: *const u32,
    width: u32,
    height: u32,
    /// How it is laid on the desk (desktop-basics-1): a window's is
    /// always filled; `wallpaper`'s as kept.
    fit: Fit,
    /// Its pixels are XRGB8888 whatever the screen's format
    /// (`DeskPicture`'s), not the screen's own (a window's).
    xrgb: bool,
}

impl Drop for Wall {
    fn drop(&mut self) {
        let _ = taaj::memory_unmap(self.pixels.cast_mut().cast());
        let _ = taaj::close(self.memory);
    }
}

impl Backdrop {
    /// The panel's band, a row of it: its last row the line along its
    /// foot.
    fn band_colour(&self, y: u32) -> u32 {
        if y + 1 == self.band_end {
            self.band_line
        } else {
            self.band
        }
    }

    /// The generated wallpaper again, for the desk's size and the theme
    /// now (ui-polish-1).
    fn make_wallpaper(&mut self) {
        let shade = if self.light { look::Shade::Light } else { look::Shade::Dark };
        self.wallpaper = look::Wallpaper::new(self.width, self.height, shade);
        self.desk = None;
        self.frost = None;
    }

    /// The desktop's picture now (None: the generated wallpaper); the
    /// desk's pixels made again from it.
    fn set_wall(&mut self, wall: Option<Wall>) {
        self.wall = wall;
        self.desk = None;
        self.frost = None;
    }

    /// The pressure signal to wait on: only while the desk's pixels are
    /// kept - it stays ready while memory is low, and with nothing left
    /// to give back a wait on it would never sleep.
    fn pressure_wait(&self) -> Option<Handle> {
        self.pressure.filter(|_| self.desk.is_some())
    }

    /// Memory runs low (the pressure signal, batch2-gui-fix-1): the
    /// desk's pixels given back to the machine, and not made again for
    /// DESK_REST_NS - nor while memory stays low.
    fn let_desk_go(&mut self) {
        self.low_at = taaj::monotonic_ns().max(1);
        // The frosted band too (look-1): drawn solid meanwhile.
        self.frost = None;
        if let Some((width, _, _, pixels)) = self.desk.take() {
            let kib = u64::from(width) * u64::from(pixels.height) * 4 >> 10;
            drop(pixels);
            println!("[display] memory runs low: the desk's pixels ({kib} KiB) given back, drawn a pixel at a time until there is room again");
        }
    }

    /// After the desk's pixels were let go: whether memory is low now,
    /// a look without waiting - and if so, the rest starts again from
    /// now. Looked at as the display wakes for anything, and before the
    /// pixels are made, so they are made only after memory has not been
    /// seen low for DESK_REST_NS (not while a hibernation writes its
    /// image, which keeps it low).
    fn note_pressure(&mut self) -> bool {
        let low = self.pressure.is_some_and(|pressure| matches!(taaj::poll(&[pressure]), Ok(Some(_))));
        if low {
            self.low_at = taaj::monotonic_ns().max(1);
        }
        low
    }

    /// Whether the desk's pixels may be made now: memory not low, and
    /// not seen low within DESK_REST_NS.
    fn room_for_desk(&mut self) -> bool {
        !self.note_pressure() && (self.low_at == 0 || taaj::monotonic_ns().saturating_sub(self.low_at) >= DESK_REST_NS)
    }

    /// Draws the part of the desktop inside `area` (screen coordinates)
    /// on `region`, whose (0, 0) is `area`'s corner: the band and the
    /// plain desk of high contrast filled, the wallpaper copied from the
    /// desk's pixels (`desk`), made first if they are not.
    fn draw(&mut self, region: &mut Surface, area: Rect) {
        let rows = self.height.saturating_sub(self.band_end);
        if self.contrast || rows == 0 || self.width == 0 {
            return self.paint(region, area);
        }
        self.prepare();
        let Some((_, _, _, pixels)) = &self.desk else {
            return self.paint(region, area);
        };
        // The band's rows filled - or copied, frosted (look-1); below
        // them, the desk's rows copied.
        let band_rows = (self.band_end as i32 - area.y).clamp(0, area.height as i32) as u32;
        if band_rows > 0 {
            match self.frost.as_ref().and_then(|(_, frost)| frost.as_ref()).filter(|_| self.glass.is_some()) {
                Some(frost) => region.copy(&frost.image(), Rect::new(area.x, area.y, area.width, band_rows), 0, 0),
                None => self.paint(region, Rect::new(area.x, area.y, area.width, band_rows)),
            }
        }
        if band_rows < area.height {
            let top = area.y + band_rows as i32;
            let from = Rect::new(area.x, top - self.band_end as i32, area.width, area.height - band_rows);
            region.copy(&pixels.image(), from, 0, band_rows as i32);
        }
    }

    /// Whether the band is drawn frosted now (after `prepare`).
    fn frosted(&self) -> bool {
        !self.contrast && self.glass.is_some() && self.desk.is_some() && self.frost.as_ref().is_some_and(|(_, frost)| frost.is_some())
    }

    /// Before a composition of `area` (look-1): the desk's pixels and
    /// the glass made if they may be, and `area` grown to the whole band
    /// if it reaches into the band and the band's glass came or went
    /// since the band was last drawn whole.
    fn band_turned(&mut self, area: Rect) -> Rect {
        if !self.contrast && self.height > self.band_end && self.width > 0 {
            self.prepare();
        }
        let frosted = self.frosted();
        if area.y >= self.band_end as i32 || frosted == self.drawn_frosted {
            return area;
        }
        self.drawn_frosted = frosted;
        area.union(&Rect::new(0, 0, self.width, self.band_end))
    }

    /// The desk's pixels made if they are not (and there is room), and
    /// the band's glass for them; the glass let go when it is off.
    fn prepare(&mut self) {
        let rows = self.height.saturating_sub(self.band_end);
        let size = (self.width, self.height, self.band_end);
        if self.desk.as_ref().is_none_or(|(w, h, b, _)| (*w, *h, *b) != size) {
            self.desk = None;
            let made = if self.room_for_desk() { Pixels::new(self.width, rows) } else { None };
            if let Some(mut pixels) = made {
                self.paint(&mut pixels.surface(), Rect::new(0, self.band_end as i32, self.width, rows));
                self.desk = Some((size.0, size.1, size.2, pixels));
            }
            self.frost = None;
        }
        if self.glass.is_none() {
            self.frost = None;
        } else if self.desk.is_some() && self.glass.is_some_and(|glass| self.frost.as_ref().is_none_or(|(made, _)| *made != (self.band, self.band_line, glass))) {
            self.make_frost();
        }
    }

    /// The frosted band made (look-1): the desk's first rows copied,
    /// blurred, the band's colour laid over at `glass`, then the line
    /// along its foot. Solid if the memory is not there (and not tried
    /// again for these colours and this desk).
    fn make_frost(&mut self) {
        self.frost = None;
        let (Some(glass), Some((_, _, _, desk))) = (self.glass, self.desk.as_ref()) else { return };
        let made = (self.band, self.band_line, glass);
        self.frost = Some((made, None));
        let above = self.band_end.saturating_sub(1);
        if above == 0 || self.band_end > self.height {
            return;
        }
        let Some(mut pixels) = Pixels::new(self.width, self.band_end) else { return };
        let frosted = {
            let mut surface = pixels.surface();
            surface.copy(&desk.image(), Rect::new(0, 0, self.width, above.min(desk.height)), 0, 0);
            // Made once: its buffers given back at once.
            let frosted = gui::blur::frost(&mut surface, Rect::new(0, 0, self.width, above), self.band, glass, &self.format, &mut gui::blur::Pool::default());
            surface.fill(Rect::new(0, above as i32, self.width, 1), self.band_line);
            frosted
        };
        if frosted {
            println!("[display] the panel frosted: {}x{}, its colour at {glass} of 255 over the blurred wallpaper", self.width, above);
            self.frost = Some((made, Some(pixels)));
        }
    }

    /// `draw` working out every pixel: the desk's pixels are made by it,
    /// and it draws the band and high contrast's plain desk.
    fn paint(&self, region: &mut Surface, area: Rect) {
        // The wallpaper from the band's end down - the user's picture, or
        // the generated one; the band, and the plain black desk in high
        // contrast, as ever.
        let desk = (self.width, self.height.saturating_sub(self.band_end));
        let wall = self.wall.as_ref().filter(|_| !self.contrast).and_then(|wall| Some((wall, gui::wallpaper::place((wall.width, wall.height), desk, wall.fit)?)));
        // Each column's picture column, worked out once, not each row:
        // None where the picture is not (fitted or centred, the drawn
        // wallpaper round it, desktop-basics-1).
        let columns: Vec<Option<usize>> = match wall {
            Some((_, placed)) if area.y as u32 + area.height > self.band_end => (0..area.width).map(|column| placed.column(area.x as u32 + column).map(|x| x as usize)).collect(),
            _ => Vec::new(),
        };
        let gaps = columns.iter().any(Option::is_none);
        // `wallpaper`'s pixels are XRGB8888: made the screen's own where
        // that differs.
        let convert = wall.is_some_and(|(wall, _)| wall.xrgb) && self.format != Format::XRGB8888;
        // A row of the generated wallpaper, made then copied.
        let mut line: Vec<u32> = Vec::new();
        for row in 0..area.height {
            let y = area.y as u32 + row;
            match wall {
                Some((wall, placed)) if y >= self.band_end => {
                    let from = placed.row(y - self.band_end);
                    if from.is_none() || gaps {
                        line.resize(area.width as usize, 0);
                        self.wallpaper.row(area.x as u32, y, &mut line, &self.format);
                        if let Some(image) = Image::new(&line, area.width, 1, area.width as usize) {
                            region.copy(&image, image.bounds(), 0, row as i32);
                        }
                    }
                    let Some(from) = from.map(|sy| sy as usize * wall.width as usize) else { continue };
                    for (column, x) in columns.iter().enumerate() {
                        let Some(x) = *x else { continue };
                        // SAFETY: `place` keeps (x, y) inside the picture,
                        // whose memory was checked to hold width x height
                        // pixels when it was taken.
                        let pixel = unsafe { *wall.pixels.add(from + x) };
                        let pixel = if convert { self.format.pixel((pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8) } else { pixel };
                        region.put(column as i32, row as i32, pixel);
                    }
                }
                _ if y < self.band_end => region.fill(Rect::new(0, row as i32, area.width, 1), self.band_colour(y)),
                _ if self.contrast => region.fill(Rect::new(0, row as i32, area.width, 1), self.navy),
                _ => {
                    line.resize(area.width as usize, 0);
                    self.wallpaper.row(area.x as u32, y, &mut line, &self.format);
                    if let Some(image) = Image::new(&line, area.width, 1, area.width as usize) {
                        region.copy(&image, image.bounds(), 0, row as i32);
                    }
                }
            }
        }
    }
}

/// A program's window.
struct Client {
    id: Id,
    channel: Handle,
    memory: Handle,
    pixels: *const u32,
    width: u32,
    height: u32,
    /// Key events that found the window's queue full (K?-lost-key):
    /// held, in order, and sent before newer ones - a program that lags
    /// gets its keys late, not never (other events it loses, as ever).
    held: RefCell<Held<KEYS_HELD, KEY_EVENT_MAX>>,
    /// Asked to draw at another size (K40), and not answered yet: only
    /// then is a `Request::Resized` taken - a program does not resize its
    /// window on its own.
    resize_asked: bool,
    /// It asked for attention (K126) and has not had the focus since.
    attention: bool,
    /// Where its caret is, in its pixels, if it said (K234): an input
    /// method's window goes under it.
    caret: Option<(u16, u16, u16)>,
    /// The file chooser's window (K279), opened on a choice's channel:
    /// only the user's own keys and clicks reach it - no input method's
    /// text, nothing dropped on it.
    chooser: bool,
    /// A publisher's app's window (publishers-1): opened through a door
    /// marked PERMIT_THIRD_PARTY, or a popup of such a window. Kept with
    /// the window for its whole life - the door may go before it (its
    /// program lets go of `windows`) - and never the input method. Not
    /// kept across a display's restart (`keep_window`): such a window
    /// goes with the display, never comes back unmarked.
    third_party: bool,
    /// Its frame request waiting for an answer (window-frames-1,
    /// `gui::frames`): one at most - a second answers the first,
    /// discarded.
    frame: Option<frames::Asked>,
    /// Its pixels on the GPU (k229-compose-1).
    gpu: OnGpu,
    /// Its frame request, answered Shown by a batch that blitted it but
    /// held until the driver says that batch is on the screen
    /// (`gui::compose::Held`).
    frame_held: Option<gui::compose::Held>,
    /// Its program draws at any scale it is told (desktop-k232-1,
    /// `Request::Scaled`): told the scale of the monitor holding most
    /// of it (`Event::Scale`). Never set, it is drawn at 1 and enlarged,
    /// as every window was.
    scales: bool,
    /// The scale its pixels now are (`width` x `height` of them for
    /// `width / scale` x `height / scale` of the desktop's), the scale
    /// the next `Resized` is drawn at (the program's last `Scaled`), and
    /// the scale it was last told (`Event::Scale`).
    scale: u32,
    scale_next: u32,
    scale_told: u32,
    /// Its pixels shrunk to the desktop's (`gui::screen::shrink`), while
    /// `scale` is above 1: what the composition, in the desktop's pixels,
    /// draws of it; the screen then gets its own pixels where nothing
    /// lies over it (`Server::present_sharp`).
    shrunk: Option<Pixels>,
    /// Files may be dropped on it (desktop-k232-1, `Request::Drops`).
    drops: bool,
    /// Its memory as the GPU's texture (k229-blend-2): the rectangle of
    /// its pixels its program drew since its texture was last brought up
    /// to date, and whether the driver refused to keep it (not asked
    /// again for this memory).
    upload: Option<Rect>,
    texture_refused: bool,
    /// A popup's (k233-popup-1, `gui::popup`): where its content is on
    /// the desktop - drawn again there when it goes. None for a window.
    placed: Option<Rect>,
}

/// A window the GPU draws in an area (k229-compose-1): its content's
/// place, how opaque it is drawn (k229-blend-2), and its pieces there,
/// each with the shades laid over it (k229-blend-1).
struct GpuWindow {
    id: Id,
    content: Rect,
    opacity: u8,
    pieces: Vec<(Rect, Vec<gui::compose::Shade>)>,
}

/// What the GPU draws of a damaged area, and what the CPU leaves out for
/// it (k229-blend-2, `Server::gpu_plan`): the GPU's windows, bottom to
/// top; for each of them, where the CPU still draws its content and grip
/// (the area less its pieces); and for each window whose shadow falls on
/// the GPU's pieces below it, where the CPU still draws that shadow (the
/// area less those pieces). A window in neither list is drawn whole.
#[derive(Default)]
struct Plan {
    windows: Vec<GpuWindow>,
    content: Vec<(Id, Vec<Rect>)>,
    shadow: Vec<(Id, Vec<Rect>)>,
    /// Holes left (content or shadows): then every piece must be drawn
    /// by the GPU. The frame's blits are counted (`Server::planned`):
    /// past the driver's batch (BLITS_MAX) no holes are made, nor is an
    /// area left to a blit alone - a blit the driver drops then leaves
    /// a window's last picture, never a hole.
    holes: bool,
}

impl Plan {
    fn content_of(&self, id: Id) -> Option<&[Rect]> {
        self.content.iter().find(|(w, _)| *w == id).map(|(_, keep)| &keep[..])
    }

    fn shadow_of(&self, id: Id) -> Option<&[Rect]> {
        self.shadow.iter().find(|(w, _)| *w == id).map(|(_, keep)| &keep[..])
    }
}

/// Whether a window's pixels are a GPU resource the display composes on
/// the GPU (k229-compose-1, window.idl's Buffer): its memory is shown
/// until the driver has bound the share.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OnGpu {
    No,
    /// Bind sent for this share; the memory shown until Bound.
    Asked(u32),
    /// Composed from this share's resource, of this size.
    Yes { share: u32, width: u32, height: u32 },
    /// Its memory handed to the driver to keep as a texture
    /// (k229-blend-2, Adopt): composed on the CPU until Bound.
    MemoryAsked,
    /// Its memory kept as a texture of this size, brought up to date
    /// where its program draws (Upload); composed from it on the GPU.
    /// Its program knows nothing of it: nothing is sent to it.
    Memory { width: u32, height: u32 },
}

impl OnGpu {
    fn share(self) -> Option<u32> {
        match self {
            OnGpu::No | OnGpu::MemoryAsked | OnGpu::Memory { .. } => None,
            OnGpu::Asked(share) | OnGpu::Yes { share, .. } => Some(share),
        }
    }

    /// Its memory is, or is to be, a texture (k229-blend-2).
    fn memory(self) -> bool {
        matches!(self, OnGpu::MemoryAsked | OnGpu::Memory { .. })
    }
}

/// A request for a file (K279) passed to the chooser: the window that
/// asked, the choice's channel (this end), the chooser's window once it
/// opened one, whether it is a save, and whether the chooser answered.
struct Choice {
    app: Id,
    channel: Handle,
    window: Option<Id>,
    save: bool,
    answered: bool,
    /// The door its window came through (chooser-session-2): a
    /// session's choices end with the session.
    door: Door,
}

/// Requests for files waiting at once, for all windows together - one
/// per window at most.
const CHOICES_MAX: usize = 4;

/// Reports held for the window manager when its channel is full
/// (many-windows-2's review). A new manager's Hello is answered at once
/// with a Reset, one Existing a window, one Motion a window that asks for
/// every move, and the focus - 2 * WINDOWS_MAX + 2 reports. A channel
/// holds 32; with 64 held, past about 95 windows the newest were dropped
/// and the new manager's copy of the windows lacked some (with WINDOWS_MAX
/// 32, many-windows-1 raised it to 128). Sized so the whole Hello fits
/// here even with the channel already full, and a few reports besides:
/// 272 of 32 bytes, about 11 KiB. And one Transient a dialog
/// (k233-popup-1): 400, about 12.5 KiB.
const WM_HELD: usize = 3 * WINDOWS_MAX + 16;
const _: () = assert!(WM_HELD >= 3 * WINDOWS_MAX + 2 + 8);

/// The waits before the windows': messages, keys, windows, the link,
/// the manager's decisions, pings (6), two each for the five settings
/// watched (a watch's changes and a read's answer): reduce motion, the
/// screen-off time (K244), the volume (K237), the theme (theme-2) and
/// sticky, slow, bounce and mouse keys (K127, k127-settings-1: one
/// setting for the four, so two waits, not eight);
/// and the power events (K159). Counted, not rounded: the windows' and
/// choices' waits fill the rest exactly, and one short `waited[count]`
/// overruns once every channel is open. It was 10, written for two
/// settings and left so when the volume's came - with every window open,
/// the choosers' four and all the settings mid-read, the wait list would
/// have overflowed its array (many-windows-1, which made it 12;
/// theme-2's and power's waits make it 15 here). And the GPU's driver's
/// answer about its cursor plane (k229-1): 16. Keyboard access's: 18.
/// The session door (k279-door-1): 19. The log-in's checker
/// (k125-lock-1): 20; the window limit's setting, two more: 22;
/// subpixel text's (m8-small-1, `desktop.text`), two more: 24. The
/// system's text's face (ui-polish-1, `desktop.chrome-font`): 26.
/// `desktop.*` (desktop-basics-1: the icons' order, the kept
/// wallpaper): 28. The memory-pressure signal while the desk's pixels
/// are kept (batch2-gui-fix-1): 29. The accent colour's (look-1,
/// `desktop.accent`), two more: 31.
///
/// look-2: counted again, wait by wait, it was 37, not 31 - the
/// registration's wait was never in the first six, and transparency's
/// and the shape's watches (look-1) came without it - so with every
/// window, choice, session and program open the list overran its
/// array, a panic that ended the display (found by look-2's design
/// review). Now: messages, keys, windows, the link, the registration,
/// the manager's decisions, pings (7); thirteen settings watched, two
/// waits each (reduce motion, screen-off, volume, theme, accent,
/// transparency, shape, keyboard access, subpixel text, the system's
/// face, the installed programs, `desktop.*`, the window limit: 26);
/// power, the cursor plane's answer, the log-in's checker and the
/// memory-pressure signal (4): 37. And look-2's `desktop.themes`, the
/// fourteenth setting watched (its own watch, as the accent's: the
/// `desktop.` prefix's reads only the icons' order at its start): 39.
const FIXED: usize = 7 + 2 * 14 + 4;
/// Each user's session's waits (K279, chooser-session-2): its door, its
/// hold (closed: the session ended) and its chooser's requests (closed:
/// its chooser ended, review point 3).
const SESSION_WAITS: usize = 3 * SESSIONS_MAX;
/// Every wait: with the programs' own doors (k125-lock-1).
const WAITS: usize = FIXED + WINDOWS_MAX + CHOICES_MAX + SESSION_WAITS + gui::limits::PROGRAMS_MAX;
// Every wait in one list: the kernel takes at most WAIT_HANDLES_MAX
// (many-windows-1: WINDOWS_MAX may grow only as far as this allows).
const _: () = assert!(WAITS <= abi::WAIT_HANDLES_MAX as usize);
// Frame requests are answered in the display's ticks (window-frames-1):
// gui::frames counts in the same.
const _: () = assert!(frames::TICKS_PER_SECOND == abi::TICKS_PER_SECOND);
// The chooser's answer is display message 27 (abi), as gui's chooser
// writes it.
const _: () = assert!(abi::display::CHOSEN == gui::chooser::CHOSEN);

/// Key events held for one window, at most; past it the program has
/// stopped reading.
const KEYS_HELD: usize = 64;
/// The longest key event: KEY and a key's bytes, or KEY_CODE.
const KEY_EVENT_MAX: usize = 24;

impl Client {
    /// A key event (`Event::Key`, `Event::KeyCode`): held if the window's
    /// queue is full, and sent after what is held already.
    fn send_key(&self, event: Event) {
        let mut message = [0u8; KEY_EVENT_MAX];
        if let Some(n) = event.encode(&mut message) {
            let channel = self.channel;
            self.held.borrow_mut().send(&message[..n], |message| sent(taaj::send(channel, message, &[])));
        }
    }

    /// The held key events, tried again; whether any are still held.
    fn flush_keys(&self) -> bool {
        let channel = self.channel;
        let mut held = self.held.borrow_mut();
        held.flush(|message| sent(taaj::send(channel, message, &[])));
        let dropped = held.take_dropped();
        if dropped > 0 {
            println!("[display] window {}: {dropped} key events dropped - it has read nothing for a while", self.id);
        }
        !held.is_empty()
    }

    /// Where the desktop's point (x, y) of its content is in its pixels
    /// (desktop-k232-1): the top-left of its square at its scale.
    fn to_pixels(&self, x: i32, y: i32) -> (i32, i32) {
        (x.saturating_mul(self.scale as i32), y.saturating_mul(self.scale as i32))
    }

    /// What the composition draws of it: its pixels, or - drawn at a
    /// scale above 1 - those shrunk to the desktop's (desktop-k232-1).
    fn shown(&self) -> Image<'_> {
        match &self.shrunk {
            Some(shrunk) => shrunk.image(),
            None => self.image(),
        }
    }

    /// `rect` of its pixels shrunk again into `shrunk` (desktop-k232-1),
    /// and the part of the desktop's pixels of its content that changed.
    fn shrink(&mut self, rect: Rect) -> Rect {
        let s = self.scale.max(1);
        let rect = rect.clip(&Rect::new(0, 0, self.width, self.height));
        if s == 1 || rect.is_empty() {
            return rect;
        }
        // The squares it touches, whole.
        let (left, top) = (rect.x as u32 / s, rect.y as u32 / s);
        let right = (rect.x as u32 + rect.width).div_ceil(s);
        let bottom = (rect.y as u32 + rect.height).div_ceil(s);
        let area = Rect::new(left as i32, top as i32, right - left, bottom - top);
        let (width, height) = (self.width as usize, self.height as usize);
        // SAFETY: as in `image`: mapped, width x height pixels.
        let from = unsafe { core::slice::from_raw_parts(self.pixels, width * height) };
        if let Some(shrunk) = self.shrunk.as_mut() {
            let area = area.clip(&Rect::new(0, 0, shrunk.width, shrunk.height));
            let stride = shrunk.width as usize;
            // SAFETY: as in `Pixels::surface`, this process's alone.
            let to = unsafe { core::slice::from_raw_parts_mut(shrunk.base, stride * shrunk.height as usize) };
            gui::screen::shrink(from, width, height, s, to, stride, (area.x as u32, area.y as u32, area.width, area.height));
            return area;
        }
        area
    }

    fn image(&self) -> Image<'_> {
        // SAFETY: mapped read-only in `open`, at least width x height
        // pixels (its size was checked), until `close` unmaps it. The
        // program may write while this reads: the worst is a torn frame,
        // drawn right at the next damage - never memory outside it.
        let pixels = unsafe { core::slice::from_raw_parts(self.pixels, self.width as usize * self.height as usize) };
        Image::new(pixels, self.width, self.height, self.width as usize).expect("exactly width x height")
    }

    fn send(&self, event: Event) {
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        if let Some(n) = event.encode(&mut message) {
            // A program that does not read its events loses them; the
            // server never waits for one.
            let _ = taaj::send(self.channel, &message[..n], &[]);
        }
    }

    /// An event that brings a handle (`Event::Paste`); the handle closed
    /// if it cannot be sent.
    fn send_with(&self, event: Event, handle: Handle) {
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let sent = event.encode(&mut message).is_some_and(|n| taaj::send(self.channel, &message[..n], &[handle]).is_ok());
        if !sent {
            let _ = taaj::close(handle);
        }
    }
}

/// The clipboard (K120): the text last copied, in a memory object the
/// copying program made, which this server keeps and hands read-only
/// copies of to whatever the user pastes into.
struct Clipboard {
    memory: Handle,
    length: u32,
}

/// A drag under way (K233): the program's text, sealed, and the label
/// shown by the pointer. Dropped as a paste where the press is let go.
struct Dragged {
    from: Id,
    /// The text, if the drag has one: none for a file alone.
    memory: Option<Handle>,
    length: u32,
    label: Vec<u8>,
    /// A file with it (desktop-k232-1, `Request::DragFile`): given only
    /// to a window that takes drops.
    file: Option<DraggedFile>,
}

/// A file being dragged (desktop-k232-1): its channel, as the source
/// opened it, its plain name, and whether the source lets it be written.
struct DraggedFile {
    handle: Handle,
    name: String,
    writable: bool,
}

impl Dragged {
    /// Everything it holds let go: nothing dropped.
    fn let_go(self) {
        if let Some(memory) = self.memory {
            let _ = taaj::close(memory);
        }
        if let Some(file) = self.file {
            let _ = taaj::close(file.handle);
        }
    }
}

/// A send's result, as `Held` wants it.
fn sent(result: Result<(), Error>) -> Sent {
    match result {
        Ok(()) => Sent::Sent,
        Err(Error::QueueFull) => Sent::Full,
        Err(_) => Sent::Failed,
    }
}

/// Where the pointer is, and the buttons that were held.
struct Mouse {
    x: i32,
    y: i32,
    /// A mouse's and mouse keys' buttons, each its own share
    /// (bounce-mouse-keys-1): windows see the two together (`buttons`).
    held: Buttons,
    arrow: Sprite,
    /// What a mouse's moves are multiplied by when fast (K46).
    acceleration: Acceleration,
}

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
        let pressed = self.held.device(report.buttons);
        self.said(pressed);
    }

    /// A touchscreen's gesture's report (`gui::gesture`): the pointer at
    /// (x, y) on the screen, these buttons down - as a tablet's report,
    /// in pixels already.
    fn place(&mut self, x: i32, y: i32, buttons: u8, width: u32, height: u32) {
        self.x = x.clamp(0, width as i32 - 1);
        self.y = y.clamp(0, height as i32 - 1);
        let pressed = self.held.device(buttons);
        self.said(pressed);
    }

    /// Mouse keys' move or buttons (K127): the pointer at (x, y), mouse
    /// keys holding `keys` - only its own share; what the mouse holds
    /// stays held (bounce-mouse-keys-1).
    fn keys(&mut self, x: i32, y: i32, keys: u8, width: u32, height: u32) {
        self.x = x.clamp(0, width as i32 - 1);
        self.y = y.clamp(0, height as i32 - 1);
        let pressed = self.held.keys(keys);
        self.said(pressed);
    }

    /// The buttons down, the mouse's and mouse keys' together: what
    /// windows are told.
    fn buttons(&self) -> u8 {
        self.held.down()
    }

    /// The buttons that went down, said.
    fn said(&self, pressed: u8) {
        for (bit, name) in [(1, "left"), (2, "right"), (4, "middle"), (8, "side"), (16, "extra")] {
            if pressed & bit != 0 {
                println!("[display] {name} button at ({}, {})", self.x, self.y);
            }
        }
    }
}

/// `text` cut to at most `max` bytes, at a character's edge.
fn cut(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The gestures' clock: milliseconds since the start.
fn now_ms() -> u64 {
    taaj::monotonic_ns() / 1_000_000
}

/// The pointer reports one frame or tick of the gestures makes: at most
/// three (a press, a move or release, and a wheel's clicks).
#[derive(Default)]
struct Reports {
    reports: [Option<Pointing>; 4],
}

impl Reports {
    fn push(&mut self, report: Pointing) {
        if let Some(free) = self.reports.iter_mut().find(|r| r.is_none()) {
            *free = Some(report);
        }
    }

    fn all(&self) -> impl Iterator<Item = Pointing> + '_ {
        self.reports.iter().flatten().copied()
    }
}

/// Bytes of keys kept for a terminal not yet there (`Server::early_keys`).
const EARLY_KEYS: usize = 256;

/// Everything the server keeps.
struct Server {
    screen: Screen,
    back: Pixels,
    backdrop: Backdrop,
    /// The theme without the accent (look-1): what the system's own
    /// screens (`compose_trusted`) are drawn in, so that the lock and the
    /// log-in never follow a user's choice.
    theme: Theme,
    /// The theme with the accent colour (look-1): everything else - the
    /// frames, the panel, the menus (the notices keep `theme`).
    accented: Theme,
    /// The accent colour, 0xRRGGBB (`gui::accent`; the amber until told).
    accent: u32,
    /// Transparency (look-1, `gui::blur`): the panel and the start menu
    /// frosted, windows' own opacity shown. On until settingsd or the
    /// user says otherwise; high contrast turns it off whatever it is.
    transparency: bool,
    /// The frosted glass's opacities, the panel's and the menu's: the
    /// least that keeps their texts AA over anything (`least_opacity`),
    /// worked out when the theme changes (`band_colours`).
    glass: (u8, u8),
    /// Transparency in settingsd (`desktop.transparency`), as the accent.
    transparency_setting: Option<taaj::settings::Watched>,
    /// The corners' radius and the shadows' strength (look-1's packs,
    /// `look::SHAPE_SETTING`): FRAME_RADIUS and 2 until told.
    shape: (u8, u8),
    /// The shape in settingsd, as the accent.
    shape_setting: Option<taaj::settings::Watched>,
    /// The frame a window had before the window manager's last
    /// `Decision::Place` (look-1): the start of a morph, if a resize
    /// follows that makes it fill a part of the screen or leave one.
    /// Kept for the next decision only (`decided`).
    placed_from: Option<(Id, Rect)>,
    /// The start menu's looks (look-2): the blur's buffers
    /// (`gui::blur::Pool`); what `fading` keeps for the menu and for the
    /// newest notification; and the menu's frosted glass
    /// (`gui::blur::Glass`), made ahead while the display is idle
    /// (`prepare_menu`, due at `menu_prep_at`, ticks). Asked within the
    /// menu's first frame (look-1), with the blur made in it, that frame
    /// took 2.4-4.3 ms, against a budget of 2: now asked on the press
    /// that opens it, before the fade starts, and kept while it is open
    /// or fading (the fade's buffers only while it fades, as look-1:
    /// the closing fade asks them in its first frame). Only the glass
    /// (~0.9 MiB) is kept while it is closed:
    /// all of them kept (3.9 MiB) left the hibernation test's 256 MiB
    /// machine too little for its snapshot (look-2's Bugs). All let go
    /// when memory runs low (`let_looks_go`), and the glass when the menu
    /// is drawn solid.
    blur_pool: gui::blur::Pool,
    fade_kept: [FadeKept; 2],
    menu_glass: gui::blur::Glass,
    menu_prep_at: Option<u64>,
    /// Whether the glass was made ahead once (said in the log once).
    menu_prepared: bool,
    /// The shadows' pieces, one set for each darkness drawn (look-1:
    /// `gui::shadow`, a few hundred bytes).
    shadow_tiles: gui::shadow::Tiles,
    desktop: Desktop,
    clients: [Option<Client>; WINDOWS_MAX],
    /// The menus and tool tip open (K233, k233-popup-1): clients, not in
    /// `desktop` - drawn over the windows, the pointer and the keys
    /// routed to them here, before the window manager hears of them.
    popups: Popups,
    /// The terminal's window (K115), while it has one.
    terminal: Option<Id>,
    /// Where the terminal is (`gui::terminal`): its window goes there.
    terminal_at: (i32, i32),
    /// The terminal reported damage in this batch: what it drew is in
    /// this batch's composition (the key-to-screen timing's cue).
    terminal_drew: bool,
    /// The terminal was asked for a size by `fit_terminal`: when it has
    /// it, the window manager is told every window again (`Hello`), as
    /// a window bigger than a desktop made smaller was refused by its
    /// copy of the screen (k234-k232-rest-1).
    terminal_refit: bool,
    /// Keys typed while there was no window at all to take them - the
    /// terminal being started (or started again, after it or this
    /// display ended): kept for the terminal's window, as a display
    /// that was being replaced used to find them in its queue. Each key
    /// is kept apart - its length, then its bytes - and sent on as the
    /// key it was: sent as pieces of so many bytes, an Enter inside one
    /// was a character of the line, and two commands ran as one line
    /// (K?-replaced-display-keys, bug 1).
    early_keys: [u8; EARLY_KEYS],
    early_length: usize,
    /// What was copied last (K120), if anything.
    clipboard: Option<Clipboard>,
    /// The window the held press's pointer reports go to (`Deliver` with
    /// buttons), until the release (buttons 0): the one window that may
    /// start a drag (K233) - the user's own press, never a program's.
    pressed: Option<Id>,
    drag: Option<Dragged>,
    /// Each output's scale chosen by hand (desktop-k232-1, `display
    /// scale`): 1 to 3, or `gui::screen::AUTOMATIC` - by the GPU's
    /// output number, so kept as monitors come and go.
    scales_chosen: [u32; gui::screen::MONITORS_MAX],
    /// Each output's size in the world as the GPU's driver last said it
    /// (desktop-k232-2): what its automatic scale is worked out from, by
    /// its dpi. Unknown until told: the size rule, as before.
    physical_told: [gui::screen::Physical; gui::screen::MONITORS_MAX],
    /// The windows' animations (K231): opening, minimising, restoring -
    /// drawing only, the windows where they will be and taking input
    /// from the first moment. `animated_at` is the time the frame being
    /// composed shows (`taaj::monotonic_ns`).
    animations: Animations,
    animated_at: u64,
    /// Where the longest frame of the animations running went (look-2):
    /// logged with it when the last ends.
    frame_parts: FrameParts,
    /// What parts of the frame being drawn took (look-2): on only while
    /// an animation runs.
    spent: Spent,
    /// At most one composition a tick for the windows' own damage
    /// (display-frame-1): the tick the screen was last drawn in, how
    /// many batches drew it, and how many a window's damage waited in
    /// for the next tick (`display bench` says the two counts).
    drawn_tick: u64,
    frames: u64,
    held: u64,
    /// The windows' frame requests answered (window-frames-1): shown,
    /// throttled (not seen), discarded (drawn over first) - `display
    /// bench` says them.
    frames_answered: [u64; 3],
    /// Reduce motion (`abi::display::REDUCE_MOTION`): no animations.
    /// Kept in the machine's settings (`desktop.reduce-motion`), and held
    /// on from the start until settingsd says otherwise: a user who
    /// needs it never sees an animation after a restart or a boot.
    reduce_motion: bool,
    /// Reduce motion in settingsd (K150), if the display has names: read
    /// and watched, the answers in the loop's wait - never waited for
    /// alone, settingsd starting after the display - and watched again
    /// when settingsd is started again (`taaj::settings::Watched`).
    reduce_setting: Option<taaj::settings::Watched>,
    /// The screen-off time in settingsd (`desktop.screen-off`, K244), the
    /// same way: read and watched, never waited for. Until it answers the
    /// default holds (a screen staying on a little longer loses nothing).
    blank_setting: Option<taaj::settings::Watched>,
    /// Lock as the screen goes off (lock-blank-1): `desktop.screen-off`'s
    /// "lock" - "5 lock". Off until settingsd says so.
    blank_lock: bool,
    /// settingsd's audio.volume, watched (K237, volume-keys-1): the
    /// volume keys change it, and `volumed` puts it on the mixer.
    volume_setting: Option<taaj::settings::Watched>,
    /// The volume as last kept or set here: `(level, muted)`. A key
    /// press counts from it, so presses in a row add up before
    /// settingsd's change comes back. None until settingsd first
    /// answers: a press counted from a guess would overwrite what is
    /// kept (a kept 30 turned into 95 by the first Volume Down).
    volume: Option<(u8, bool)>,
    /// The theme in settingsd (`desktop.theme`, K231 theme-2), the same
    /// way: read and watched, never waited for. Until it answers the
    /// display shows the theme it has (the session kept across a
    /// restart, or dark), so a boot may show dark for a moment.
    theme_setting: Option<taaj::settings::Watched>,
    /// The accent colour in settingsd (`desktop.accent`, look-1), the
    /// same way: read and watched, never waited for; amber until it
    /// answers. Settings' Appearance page writes it there.
    accent_setting: Option<taaj::settings::Watched>,
    /// The cursor's theme and size and the icons' theme (look-2,
    /// `gui::cursor::Themes`), kept by settingsd as `desktop.themes`.
    themes: gui::cursor::Themes,
    themes_setting: Option<taaj::settings::Watched>,
    /// Programs started from the menu or the desk whose window has not
    /// opened yet (look-2's busy cursor): until when each is waited for.
    busy: Vec<u64>,
    /// Sticky, slow, bounce and mouse keys in settingsd (K127,
    /// k127-settings-1: `desktop.access`, `input::access_kept`), the same
    /// way: read and watched, written whenever the user turns one on or
    /// off. Until it answers, all four are off, as they always were.
    access_setting: Option<taaj::settings::Watched>,
    /// Subpixel text in settingsd (K231, m8-small-1: `desktop.text`,
    /// `gui::subpixel`), the same way as the theme. Until it answers,
    /// text is grey, as it always was.
    subpixel_setting: Option<taaj::settings::Watched>,
    /// Its own writes of it not yet told back (`input::access_kept::Echoes`):
    /// not applied again when they are.
    access_echoes: input::access_kept::Echoes,
    /// A touchscreen's fingers, read as gestures (K232).
    gestures: Gestures,
    /// Super is down and no other key has been since (K233): let go, it
    /// opens the menu.
    super_alone: bool,
    /// The window asked for its selection (Ctrl+Shift+C) and not yet
    /// answered: only it may fill the clipboard, and only once - text
    /// moves on the user's keys, never at a program's wish.
    copy_asked: Option<Id>,
    damage: Damage,
    /// The GPU's blits this frame's plans asked for (`gpu_plan`).
    planned: core::cell::Cell<usize>,
    key_times: KeyTimes,
    /// `display bench frames` (gui-fast-1).
    watch: Watch,
    /// The modifier keys held now, from the drivers' KEY messages (K42).
    modifiers: u8,
    /// A window is being moved or resized by keys (K127, the window
    /// manager's KeyMode): the arrows, Enter and Escape are its, not the
    /// window's.
    key_mode: bool,
    /// Every keyboard's keys, one state (K116): the layout, Shift and
    /// Caps Lock, the held key's repeat, the terminal's bytes.
    keyboard: Keyboard,
    /// The keys the drivers said are down, before sticky, slow and mouse
    /// keys (K285), each driver's apart: let go of when that driver
    /// starts (`keys_up`).
    driver_keys: DriverKeys,
    /// The touchscreen's monitor's part of the desktop at its last frame
    /// (`touch_part`): what a gesture's report is mapped through the
    /// zoom from.
    touched: (i32, i32, u32, u32),
    /// The zoom's view held still while a touch lasts (`gesture::Frozen`).
    touch_view: gesture::Frozen,
    /// Sticky keys and slow keys (K127, access-keys-1), in front of the
    /// keyboard: both off unless turned on (`display sticky on`,
    /// `display slowkeys on`, a window's Setting, five Shift presses, the
    /// right Shift held 8 s) - off, every key goes through unchanged.
    access: Access,
    /// Mouse keys (K127, bounce-mouse-keys-1): the keypad moves the pointer,
    /// after sticky, slow and bounce keys and before the keyboard. Off
    /// unless turned on (`display mousekeys on`, a window's Setting,
    /// Shift+Alt+NumLock) - off, it takes no key. What it makes waits in
    /// it until `mouse_keys_flush`, which has the pointer.
    mouse_keys: MouseKeys,
    /// Each group of modifiers as sticky keys holds it, as last shown in
    /// the panel and said (K127, m8-small-1; `latches_now`).
    latches: [Latch; input::access::LATCH_NAMES.len()],
    /// For each key code down now, the window its down was told to -
    /// 0 for nobody. Its up goes there and nowhere
    /// else: a window is never told of an up whose down it did not see
    /// (Enter pressed in the terminal, opening a window that has the
    /// focus by the time Enter comes up), and the window that saw the
    /// down sees the up even if the focus moved meanwhile (K116).
    key_window: [Id; KEY_CODES],
    /// The window manager's channels (K?-window-manager): reports to it,
    /// and - read in the main loop - its decisions. None without one.
    wm: Option<Handle>,
    /// Reports the manager had no room for yet, in order: a press or a
    /// release among the pointer's moves must not be lost - nor a window
    /// of a new manager's Hello (`WM_HELD`).
    wm_held: Held<WM_HELD, WM_MESSAGE_MAX>,
    /// The keys whose presses the list behind "+N" took (many-windows-2's
    /// review): their releases are held back too, so that the window
    /// brought forward by Enter is not told of an Enter let go that it
    /// never saw pressed. One bit a key code below 512.
    list_took: [u64; 8],
    /// The pointer's buttons as last reported: a press is a button that
    /// was not down (the list behind "+N" closed here at once, as the
    /// manager's copy closes it on any press).
    last_buttons: u8,
    /// The trusted path (K125): Ctrl+Alt+Delete's screen, and the lock.
    trusted: Trusted,
    /// The log-in's channel for checking the session's password at the
    /// lock (k125-lock-1, `gui::protocol::CHECKER`): while a session
    /// lives. None: the lock's own passphrase, as before users.
    checker: Option<Handle>,
    /// The programs' own doors (k125-lock-1): their windows counted
    /// against `window_limit`, and whether each may cover the screen.
    programs: Programs<Handle>,
    /// The most windows a program may have open (`gui::limits`), and a
    /// user's session (`session_cap` of it); settingsd's
    /// `desktop.window-limit`, watched.
    window_limit: usize,
    limit_setting: Option<taaj::settings::Watched>,
    /// The window that covers the whole screen (k125-lock-1), and its
    /// size before, to go back to.
    fullscreen: Option<(Id, u32, u32)>,
    /// The lock's screen says a wait (k125-lock-1): drawn again once it
    /// is over.
    lock_wait_shown: bool,
    /// The notifications shown (K126): their text, and the tick each goes.
    notices: Vec<(String, u64)>,
    /// The TrueType fonts, for text beyond ASCII in the notifications.
    glyphs: Option<Glyphs>,
    /// The screen off when idle (K244): when, and whether it is now.
    blanker: Blanker,
    /// The minute the clock shows (K119), from the realtime clock.
    clock_minute: u64,
    /// High contrast (K127), the light theme (K231), and the pixel
    /// format to make their colours in.
    contrast: bool,
    light: bool,
    /// How text is drawn (K231, m8-small-1): grey, or for an LCD's
    /// stripes - the notices' here, and every window's program told.
    subpixel: gui::subpixel::Subpixel,
    format: Format,
    /// The magnifier (K127): 1, or the desktop round the pointer shown
    /// this many times bigger; where the pointer is, for it.
    zoom: u32,
    pointer_at: (i32, i32),
    /// Settings windows asked for (K121's `settings`), done after the
    /// batch as the shell's `display` commands are.
    settings: Vec<(u8, u8)>,
    /// The last move with no button held, for a window that asked for
    /// every move (`Request::Motion`): held, and sent once the batch is
    /// read - one a frame, however many the mouse reported. A delivery
    /// (a press, a release) sends it first, so the program sees the moves
    /// and the buttons in the order they came.
    hover: Option<(Id, i32, i32)>,
    /// When the last OPEN_PATH_BURST windows' OpenPaths were asked of
    /// the shell (files-launch-1), the oldest first: another only once
    /// the oldest is a second old.
    open_paths: [u64; OPEN_PATH_BURST],
    /// The panel menu's search (K233): what was typed while it is open,
    /// and the row chosen. Cleared when the menu opens - not when it
    /// closes, because the window manager closes it before it says which
    /// row was chosen (`Decision::Launch`), and the row is read here.
    search: gui::launcher::Search,
    /// The panel's menu (K119): the programs it starts, in its order -
    /// the first terminal's shell starts them (`Event::Launch`). The
    /// system's own entries, then each package's in /system/apps (K275,
    /// `gui::apps`), read again as the menu opens (`read_menu`).
    menu: Vec<gui::apps::Entry>,
    /// Until when /system's entries are not asked for (MENU_RETRY): a
    /// packages service that was too slow, or not there.
    menu_rest_until: u64,
    /// /system's entry files and programs as last read (`read_menu`):
    /// what the menu is made again from when only the installed
    /// programs changed (`rebuild_menu`).
    menu_source: Option<(Vec<(String, Vec<u8>)>, Vec<String>)>,
    /// `desktop.installed`'s rebuilds of the menu, at most one a gap.
    installed_rebuilds: gui::apps::Rebuilds,
    /// The entries last left out, each with why (`gui::apps::Menu`):
    /// said in the log when they change.
    menu_skipped: Vec<String>,
    /// Whether /system's entries were read once (ui-polish-1): until
    /// then asked for soon again, MENU_FIRST_TRIES times, so the desk's
    /// icons for what is installed come a moment after the start.
    menu_read: bool,
    menu_tries: u32,
    /// How many programs /system/bin listed last: said when it changes.
    programs_seen: usize,
    /// /system/bin could not be listed at the last read.
    programs_unlisted: bool,
    /// The system's own text (ui-polish-1, `look::Chrome`): the panel's,
    /// the menu's, the title bars', the desk's icons' - in the face
    /// `desktop.chrome-font` says; and the icons, drawn once a size.
    chrome: look::Chrome,
    icons: look::Icons,
    /// The face setting in settingsd (`look::CHROME_SETTING`), watched.
    chrome_setting: Option<taaj::settings::Watched>,
    /// `desktop.installed` (ui-polish-1): the optional programs the first
    /// shell found where the display cannot look (/bin), and what they
    /// are, as last read.
    installed_setting: Option<taaj::settings::Watched>,
    installed: Vec<String>,
    /// `language` (K307, i18n-1): the panel's, the menus' and the power
    /// question's words in it, switched as it changes. What was read for
    /// each value, kept (a lookup's words point into it) and installed
    /// again on a switch back - at most LANGUAGES_KEPT values; and the
    /// value still to read, while /system could not be asked.
    language_setting: Option<taaj::settings::Watched>,
    languages: Vec<(String, &'static gui::intl::Translations)>,
    language_pending: Option<String>,
    language_retry_at: u64,
    language_tries: u32,
    /// The desktop's icons (ui-polish-1): which menu entries they are
    /// (`DESK_PROGRAMS` that the menu has), and which is chosen.
    desk_items: Vec<usize>,
    desk: look::DeskIcons,
    /// What the pointer is over in the panel (the start button, a task
    /// button, the clock), drawn lit; the menu's row under it.
    panel_hover: Option<Rect>,
    menu_hover: Option<usize>,
    /// Whether the machine can suspend (desktop-basics-1): the menu's
    /// Sleep is shown only then. power's answer to CAN_SUSPEND, asked as
    /// the power events are watched, waits in `suspend_answer` until the
    /// menu is next made.
    can_sleep: bool,
    suspend_answer: Option<Handle>,
    /// Until when power is not asked again (SUSPEND_RETRY), after it
    /// was not there to answer; how many times it was asked.
    suspend_rest_until: u64,
    suspend_asks: u32,
    /// The desk's own menu, open (desktop-basics-1).
    desk_menu: Option<DeskMenu>,
    /// The question before Restart or Shut down, up (desktop-basics-1).
    confirm: Option<Confirm>,
    /// The desk's icons by name (`deskmenu::ORDER_SETTING`), not as the
    /// menu lists them.
    icons_by_name: bool,
    /// `desktop.*` in settingsd, watched (desktop-basics-1): the icons'
    /// order read and followed; and the kept wallpaper's two settings,
    /// each change of which sets `wallpaper_due` - when the terminal's
    /// shell is asked to run `wallpaper`, a moment after the last change
    /// (a picture and its fit set together are one run).
    desk_setting: Option<taaj::settings::Watched>,
    wallpaper_due: Option<u64>,
    /// When `wallpaper` was last asked for: never again within
    /// WALLPAPER_EVERY, however often the setting changes (each run
    /// decodes a picture of up to 32 Mpx).
    wallpaper_asked: Option<u64>,
    /// The date under the clock (ui-polish-1): shown while the pointer
    /// is over the clock, or after a click on it until the next.
    clock_date: bool,
    /// The screen reader (K127): on or off. What it says goes to the
    /// terminal, which has the voice (`Event::Speak`).
    reader: bool,
    /// The pointer's acceleration level, as `Mouse::acceleration` has it:
    /// here too, for the session kept in the hold (desktop-19).
    acceleration: u8,
    /// The input method's window (K234, `Request::InputMethod`), if a
    /// program gave one; whether it is on (Ctrl+Space); and the window
    /// its text goes to - the one with the focus when it was turned on.
    ime: Option<Id>,
    /// Which chooser each window's choices go to (K279,
    /// chooser-session-2): the machine's (startup handle 11, a channel
    /// only the display and the machine's chooser have) for a window
    /// opened through the machine's door, its own session's for one
    /// opened through a session's door - never another's.
    routes: Routes<Handle>,
    /// Sessions whose door was closed by every program that had it: no
    /// longer waited on (the session lives until its hold closes).
    shut_doors: Vec<SessionId>,
    choices: Vec<Choice>,
    /// The power events (K159's `power.watch`), if the display's manifest
    /// uses it; closed by the power service, dropped. And what they told,
    /// for the panel's indicator.
    power_watch: Option<Handle>,
    power: Power,
    /// "no power.watch yet" said (power-watch-1): once, not each minute.
    power_unwatched_said: bool,
    ime_on: bool,
    ime_target: Option<Id>,
    /// What the input method may type (`gui::ime_credit`): earned by
    /// the keys handed to it, spent by its Commits - none of its own
    /// making (the review of K248: a program holding only "windows"
    /// could claim the role and type into a terminal at will).
    ime_credit: gui::ime_credit::Credit,
    /// What the system's screen said last (its heading, the length of
    /// what is typed): a passphrase's keys are said as "star", the
    /// heading once.
    trusted_last: (&'static str, usize),
    /// The display's hold (K146, K204): each program's window - its
    /// channel, its pixels, its size and place - left with init, so that a
    /// display started again finds the windows as they were, and their
    /// programs go on (before, every one of them lost its window and
    /// ended). The terminal's is not kept: it opens its window again on
    /// its own (K115), and shows its text again.
    hold: Option<taaj::hold::Hold>,
}

/// The name a window is kept under.
/// Where a window's scale is kept in the hold (desktop-k232-1): one
/// byte, for a window whose program draws at any scale.
fn scale_name(id: Id) -> String {
    format!("scaled.{id}")
}

fn kept_name(id: Id) -> String {
    format!("window.{id}")
}

/// The name the door a window came through is kept under (K204,
/// chooser-session-2): `[0]` the machine's, `[1, session u32 LE]` a
/// session's. A window brought back without it is not known, and its
/// choices are refused - never given the machine's chooser.
fn door_name(id: Id) -> String {
    format!("door.{id}")
}

/// The name a user's session is kept under (chooser-session-2): its
/// door, its chooser's requests and its hold, so that a display started
/// again routes its windows' choices as before.
fn session_name(id: SessionId) -> String {
    format!("chooser-session.{id}")
}

/// The name a program's door is kept under (k125-lock-1): its
/// permissions, `[fullscreen]`, and its channel.
fn program_name(id: u32) -> String {
    format!("program.{id}")
}

/// The next program door's number, `[next u32 LE]` (k125-lock-1).
const PROGRAM_NUMBERS: &str = "program-numbers";
/// The most windows' OpenPaths asked of the shell in any second
/// (files-launch-1): a user opening files one after another asks fewer;
/// a program asking in a loop is held to four programs a second.
const OPEN_PATH_BURST: usize = 4;
/// The lock (k125-lock-1): `Trusted::kept`, so that a display started
/// again - after a crash, or one a program caused - comes back locked.
const LOCK_KEPT: &str = "lock";
/// The log-in's checker (k125-lock-1), its channel.
const CHECKER_KEPT: &str = "checker";
/// The low battery's warning given (power-watch-1), `[0 or 1]`: a
/// display started again does not warn of the same low battery twice.
const POWER_WARNED: &str = "power-warned";

/// The name the next session number is kept under (mail 325): a
/// display started again goes on from it, so a number is never given to
/// two sessions - a window kept from an ended session never becomes a
/// later session's. `[next u32 LE]`.
const SESSION_NUMBERS: &str = "session-numbers";

fn door_bytes(door: Door) -> ([u8; 5], usize) {
    match door {
        Door::Machine => ([0; 5], 1),
        Door::Session(id) => {
            let b = id.to_le_bytes();
            ([1, b[0], b[1], b[2], b[3]], 5)
        }
    }
}

/// Takes the next message waiting on `channel` and drops it, closing
/// the handles it carried (a session's chooser channel, whose peer
/// sends nothing: mail 325, point 4; the hold reads its one message,
/// SESSION_CHOOSER, itself). The buffers are the kernel's
/// largest message and handle count, so `BufferTooSmall` cannot come:
/// any message a peer can send is taken off and dropped. What can still
/// fail is `PeerClosed` (the peer gone, nothing left), and, on the
/// display's side, `TooManyHandles` (its own table full) or a handle
/// not its - each leaves the message queued: the caller decides.
fn drop_message(channel: Handle) -> Result<(), Error> {
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let (_, given) = taaj::receive(channel, &mut message, &mut handles)?;
    for &handle in &handles[..given] {
        let _ = taaj::close(handle);
    }
    Ok(())
}

fn door_read(bytes: &[u8]) -> Option<Door> {
    match bytes {
        [0] => Some(Door::Machine),
        [1, a, b, c, d] => Some(Door::Session(u32::from_le_bytes([*a, *b, *c, *d]))),
        _ => None,
    }
}

/// A menu built (K275): its entries, and each one left out said in the
/// log - a package's entry that is wrong, or one that would put a
/// second program under a name already listed.
fn menu_built(menu: gui::apps::Menu) -> Vec<gui::apps::Entry> {
    for why in &menu.skipped {
        println!("[display] menu: an entry left out - {why}");
    }
    menu.entries
}

/// How long the menu waits for each answer from /system as it opens
/// (K275): its entries are a few small files, answered in well under a
/// millisecond; a packages service that has not answered by then is
/// not waited for - the menu opens with what it had.
const MENU_PATIENCE: u64 = abi::TICKS_PER_SECOND / 5;
/// The most values of `language` whose catalogues the display keeps
/// (K307): a session switching in a loop, or packages adding languages,
/// cannot grow its memory past them.
const LANGUAGES_KEPT: usize = 4;
/// After /system did not answer, or answered badly: not asked again for
/// this long, so that a menu opened often never waits each time.
const MENU_RETRY: u64 = 30 * abi::TICKS_PER_SECOND;
/// Until /system's entries are first read (ui-polish-1): asked again
/// this soon, this many times - the packages service starts a moment
/// after the display, and the desk's icons wait on it.
const MENU_FIRST_RETRY: u64 = 2 * abi::TICKS_PER_SECOND;
/// The date's box under the clock (ui-polish-1).
const DATE_WIDTH: u32 = 320;
const DATE_HEIGHT: u32 = 36;
const MENU_FIRST_TRIES: u32 = 15;
/// The least time between two rebuilds of the menu for
/// `desktop.installed` (`gui::apps::Rebuilds`).
const INSTALLED_GAP: u64 = 3 * abi::TICKS_PER_SECOND;
/// The most program names taken from /system/bin's listing: what the
/// optional entries are looked for among.
const PROGRAMS_LISTED: usize = 1024;

/// The programs the desktop has icons for (ui-polish-1), in their order
/// down the screen: each whose entry the menu has (the system's, a
/// package's, or an optional one /system/bin lists).
const DESK_PROGRAMS: [&str; 8] = ["terminal", "fileman", "edit", "calc", "settings", "netsurf", "wordgrinder", "view"];

/// The menu entries the desktop's icons are: DESK_PROGRAMS that the
/// menu has, by their place in it, then each entry that opens a path
/// (the samples' folder, desktop-basics-1) - or all of them by name
/// (`by_name`, the desk menu's Arrange).
fn desk_items(menu: &[gui::apps::Entry], by_name: bool) -> Vec<usize> {
    let mut items: Vec<usize> = DESK_PROGRAMS.iter().filter_map(|program| menu.iter().position(|entry| entry.program == *program)).collect();
    items.extend(menu.iter().enumerate().filter(|(_, entry)| entry.open.is_some()).map(|(n, _)| n));
    if by_name {
        // By the names as shown (K307): alphabetical in the language.
        items.sort_by_key(|&n| menu[n].shown().to_lowercase());
    }
    items
}

/// What the display asks of its terminal's shell is at most this long:
/// the terminal's LAUNCH message is 64 bytes (`term`).
const _: () = assert!(gui::apps::OPEN_MAX == abi::stream::LAUNCH_PATH_MAX && gui::protocol::LAUNCH_MAX == gui::apps::OPEN_MAX && abi::stream::LAUNCH.len() + gui::protocol::LAUNCH_MAX <= 64);

/// After a change to the kept wallpaper's settings, how long the display
/// waits for another before asking for `wallpaper` (desktop-basics-1).
const WALLPAPER_GAP: u64 = abi::TICKS_PER_SECOND / 2;
/// And at most once this often, however often it changes.
const WALLPAPER_EVERY: u64 = 3 * abi::TICKS_PER_SECOND;

/// After power was not there to say whether the machine can suspend:
/// not asked again for this long (desktop-basics-1), and at most
/// SUSPEND_ASKS times in all - a machine with no power service has no
/// Sleep.
const SUSPEND_RETRY: u64 = 30 * abi::TICKS_PER_SECOND;
const SUSPEND_ASKS: u32 = 10;

/// The Menu key (Linux's KEY_COMPOSE): the desk's own menu, as
/// Shift+F10 (desktop-basics-1).
const KEY_MENU: u16 = 127;

/// A key as the desk's menu and the power group's question take it
/// (desktop-basics-1). Tab moves on - down the menu (`tab_down`), to
/// the other button in the question; Shift+Tab back.
fn overlay_key(code: u16, bytes: Option<&[u8]>, shift: bool, tab_down: bool) -> Option<look::Key> {
    Some(match code {
        KEY_UP => look::Key::Up,
        KEY_DOWN => look::Key::Down,
        KEY_LEFT => look::Key::Left,
        KEY_RIGHT => look::Key::Right,
        KEY_TAB if tab_down => if shift { look::Key::Up } else { look::Key::Down },
        KEY_TAB => if shift { look::Key::Left } else { look::Key::Right },
        KEY_HOME => look::Key::Home,
        KEY_END => look::Key::End,
        KEY_ENTER | KEY_KEYPAD_ENTER | KEY_SPACE => look::Key::Open,
        KEY_ESCAPE => look::Key::Leave,
        _ => match bytes {
            Some(&[byte]) if byte.is_ascii_alphabetic() => look::Key::Letter(byte),
            _ => return None,
        },
    })
}

/// An entry's icon (ui-polish-1): the one it names if this display has
/// it, else its program's.
fn entry_icon(entry: &gui::apps::Entry) -> look::Icon {
    entry.icon.as_deref().and_then(look::Icon::named).unwrap_or_else(|| look::Icon::of_program(&entry.program))
}

/// A window's icon in the task bar (ui-polish-1): by its title's first
/// word - its program's name for the system's own ("terminal",
/// "counter"), or an icon's ("Files").
fn title_icon(title: &[u8]) -> look::Icon {
    let word: String = title.iter().take_while(|b| b.is_ascii_alphanumeric() || **b == b'-').map(|b| char::from(b.to_ascii_lowercase())).collect();
    match look::Icon::of_program(&word) {
        look::Icon::App => look::Icon::named(&word).filter(|icon| *icon != look::Icon::Logo).unwrap_or(look::Icon::App),
        icon => icon,
    }
}

/// A notification shows this many ticks (K126), at most NOTICES at once.
const NOTICE_TICKS: u64 = 500;
const NOTICES: usize = 3;
const NOTICE_WIDTH: u32 = 380;
const NOTICE_HEIGHT: u32 = 36;

/// The keys the server keeps for the system (K125, K127), by code.
const KEY_ESCAPE: u16 = 1;
const KEY_TAB: u16 = 15;
const KEY_BACKSPACE: u16 = 14;
const KEY_L: u16 = 38;
const KEY_F: u16 = 33;
const KEY_P: u16 = 25;
const KEY_S: u16 = 31;
const KEY_SPACE: u16 = 57;
const KEY_F4: u16 = 62;
const KEY_F7: u16 = 65;
const KEY_F8: u16 = 66;
const KEY_F9: u16 = 67;
const KEY_ENTER: u16 = 28;
const KEY_KEYPAD_ENTER: u16 = 96;
const KEY_UP: u16 = 103;
const KEY_LEFT: u16 = 105;
const KEY_RIGHT: u16 = 106;
const KEY_DOWN: u16 = 108;
const KEY_F10: u16 = 68;
const KEY_DELETE: u16 = 111;

/// The volume keys, as Linux numbers them (K237): a PS/2 keyboard's
/// E0 20, E0 2E, E0 30, a USB keyboard's 0x7F, 0x81, 0x80.
const KEY_MUTE: u16 = 113;
const KEY_VOLUMEDOWN: u16 = 114;
const KEY_VOLUMEUP: u16 = 115;
/// How much one press of Volume Down or Up changes the volume, in percent.
const VOLUME_STEP: u8 = 5;

/// Key codes followed: as `input::keyboard`'s.
const KEY_CODES: usize = 0x300;

/// The C and V keys' codes (Linux's): with Ctrl and Shift, copy and
/// paste (K120).
const KEY_C: u16 = 46;
const KEY_D: u16 = 32;
const KEY_HOME: u16 = 102;
const KEY_END: u16 = 107;
const KEY_V: u16 = 47;
const KEY_X: u16 = 45;

impl Server {
    fn client(&self, id: Id) -> Option<&Client> {
        self.clients.iter().flatten().find(|client| client.id == id)
    }

    /// The move held for a window that asked for every move, sent: as
    /// `Event::Pointer` with no buttons - what a program already takes
    /// for the release's last report, so one that asked needs nothing
    /// new to read it.
    fn send_hover(&mut self) {
        if let Some((id, x, y)) = self.hover.take() {
            if let Some(client) = self.client(id) {
                // In its own pixels (desktop-k232-1).
                let (x, y) = client.to_pixels(x, y);
                client.send(Event::Pointer { x, y, buttons: 0 });
            }
        }
    }

    fn title(&self, id: Id) -> Buffer<40> {
        let mut title = Buffer::<40>::new();
        if let Some(window) = self.desktop.window(id) {
            for &byte in window.title() {
                let _ = core::fmt::Write::write_char(&mut title, if byte.is_ascii_graphic() || byte == b' ' { byte as char } else { '?' });
            }
        }
        title
    }

    /// Does what a Response says: damage, events for programs, lines
    /// for the log.
    fn apply(&mut self, response: Response) {
        for rect in response.damage.rects() {
            self.damage.add(*rect);
        }
        if let Some((id, x, y, buttons)) = response.deliver {
            self.send_hover();
            if let Some(client) = self.client(id) {
                // In its own pixels (desktop-k232-1).
                let (x, y) = client.to_pixels(x, y);
                client.send(Event::Pointer { x, y, buttons });
            }
            // The press held, or let go: a drag under way is dropped where
            // it is let go (K233).
            if buttons == 0 {
                self.pressed = None;
                self.drop_drag();
            } else {
                self.pressed = Some(id);
            }
        }
        if let Some((from, to)) = response.focus {
            // The focus elsewhere (Alt+Tab, a click the manager gave to
            // another window): the one covering the screen gives it back
            // (k125-lock-1) - the keys and the screen go together.
            if self.fullscreen.is_some_and(|(id, _, _)| id != to) {
                self.leave_fullscreen("the focus moved");
            }
            if let Some(client) = from.and_then(|from| self.client(from)) {
                client.send(Event::Focus(false));
            }
            if let Some(client) = self.client(to) {
                client.send(Event::Focus(true));
            }
            // Asked for attention, and now has it (K126).
            if let Some(client) = self.clients.iter_mut().flatten().find(|client| client.id == to && client.attention) {
                client.attention = false;
                let bar = self.desktop.task_bar();
                self.damage.add(bar);
                println!("[display] window {to}: its attention answered");
            }
            let title = self.title(to);
            let title = core::str::from_utf8(title.as_bytes()).unwrap_or("?");
            println!("[display] focus: window {to} \"{title}\"");
            self.say(&format!("{title}, window"));
        }
        // The focus went to no window (K233: an empty desktop shown).
        if let Some(id) = response.blurred {
            if let Some(client) = self.client(id) {
                client.send(Event::Focus(false));
            }
            println!("[display] focus: no window");
        }
        if let Some((id, x, y)) = response.moved {
            println!("[display] window {id} moved to ({x}, {y})");
        }
        if let Some(id) = response.close {
            if let Some(client) = self.client(id) {
                client.send(Event::Close);
                println!("[display] window {id}: its program is asked to close it");
            }
        }
        if let Some(id) = response.minimised {
            if self.fullscreen.is_some_and(|(on, _, _)| on == id) {
                self.leave_fullscreen("minimised");
            }
            println!("[display] window {id} minimised");
            self.say("minimised");
        }
        if let Some(id) = response.restored {
            println!("[display] window {id} restored");
        }
    }

    /// A key went down or up, at tick `now` (K42, K116): through sticky
    /// and slow keys (K127: unchanged while both are off), then the
    /// keyboard (a keyboard's own repeats dropped), then told.
    /// `source` is the driver's number (`abi::display::KEY_FROM_*`, 0 if
    /// the KEY named none).
    fn key_code(&mut self, source: u8, code: u16, down: bool, now: u64) {
        self.driver_keys.key(source, code, down);
        self.key_through(code, down, now);
    }

    /// `key_code` past the drivers' record: sticky and slow keys, then
    /// the keyboard.
    fn key_through(&mut self, code: u16, down: bool, now: u64) {
        let outs = self.access.key(code, down, now);
        self.access_outs(outs, now);
    }

    /// A keyboard's driver has just started (`abi::display::KEYS_UP`,
    /// K285): each key a driver said was down comes up, as if its up had
    /// come - to the window that heard its down, its repeat ended, sticky
    /// and slow keys told. The life before that driver's ended without
    /// saying them. Only that driver's keys (`source`, K285's second
    /// half), and of those only the ones no other driver holds; source 0
    /// (a KEYS_UP naming no driver) lets go of every driver's.
    fn keys_up(&mut self, source: u8, now: u64) {
        let mut ups = Vec::new();
        self.driver_keys.let_go(source, |code| ups.push(code));
        let count = ups.len();
        for code in ups {
            self.key_through(code, false, now);
        }
        if count > 0 {
            println!("[display] a keyboard's driver started: {count} keys held let go");
        }
    }

    /// What sticky and slow keys passed on: each key through the
    /// keyboard and told; a shortcut's news said and shown.
    fn access_outs(&mut self, outs: input::access::Outs, now: u64) {
        for out in outs {
            match out {
                AccessOut::Key { code, down } => {
                    // The keypad with mouse keys on (K127): the pointer's,
                    // not the keyboard's - it no longer types digits.
                    if self.mouse_keys.key(code, down, now) {
                        continue;
                    }
                    if let Some(press) = self.keyboard.key(code, down, now) {
                        self.press(press);
                    }
                }
                // The keyboard's own shortcuts: the user's change too,
                // kept as one made in the settings (k127-settings-1).
                AccessOut::StickyKeys(on) => {
                    self.access_said("Sticky keys", on, "Shift pressed five times");
                    self.keep_access();
                }
                AccessOut::SlowKeys(on) => {
                    self.access_said("Slow keys", on, "The right Shift held 8 seconds");
                    self.keep_access();
                }
            }
        }
        // Alt+Shift switched to US or back (layouts-2): said once - in the
        // log, aloud with the screen reader on, and in the panel
        // (layout-shown-1, `shown_layout`).
        if let Some((from, to)) = self.keyboard.take_switch() {
            println!("[display] layout: {} -> {} (Alt+Shift)", from.name(), to.name());
            self.say(&format!("Keyboard layout {}.", to.name()));
            let clock = self.desktop.clock();
            self.damage.add(clock);
        }
        self.latches_now();
    }

    /// Sticky keys' latches as they are now (K127, m8-small-1): the
    /// panel's indicator given room while sticky keys is on (taken away
    /// when off), drawn again when a latch changed; and what changed said
    /// - in the log, and aloud with the screen reader on: someone who
    /// cannot see the panel hears that Shift is latched or locked, and
    /// when it lets go.
    fn latches_now(&mut self) {
        let before = (self.desktop.task_bar(), self.desktop.clock(), self.desktop.power());
        if self.desktop.set_latches_shown(self.access.sticky()) {
            for rect in [before.0, before.1, self.desktop.task_bar(), self.desktop.clock()].into_iter().chain(before.2).chain(self.desktop.power()).chain(self.desktop.latches()) {
                self.damage.add(rect);
            }
        }
        let now = self.access.latches();
        if now == self.latches {
            return;
        }
        if let Some(said) = input::access::latches_said(&self.latches, &now) {
            println!("[display] sticky keys: {said}");
            self.say(&format!("{said}."));
        }
        self.latches = now;
        if let Some(rect) = self.desktop.latches() {
            self.damage.add(rect);
        }
    }

    /// What mouse keys made (K127): its moves and buttons through the
    /// pointer's own path, as a mouse's report goes (`take`) - the screen
    /// woken if off, the window manager told, so that windows see
    /// ordinary pointer events; its shortcut's news said and shown.
    fn mouse_keys_flush(&mut self, mouse: &mut Mouse, batch: &mut Batch) {
        for event in self.mouse_keys.take() {
            let (x, y, buttons) = match event {
                MouseKeysEvent::MouseKeys(on) => {
                    // The same line as `set_mouse_keys`: the log shows
                    // either way of turning it on or off.
                    println!("[display] mouse keys {}", if on { "on" } else { "off" });
                    self.access_said("Mouse keys", on, "Shift+Alt+NumLock");
                    self.keep_access();
                    continue;
                }
                // Without the mouse's acceleration: mouse keys has its own.
                MouseKeysEvent::Move { dx, dy } => (mouse.x.saturating_add(dx), mouse.y.saturating_add(dy), mouse.held.keys_held()),
                // Only mouse keys' own buttons: a mouse's stay as they are.
                MouseKeysEvent::Buttons(buttons) => (mouse.x, mouse.y, buttons),
            };
            let (width, height) = self.screen.desktop();
            mouse.keys(x, y, buttons, width, height);
            if (mouse.x, mouse.y) != self.pointer_at {
                self.touch_view_release();
            }
            if self.blanker.pointer(taaj::ticks()) == IdleInput::Wake {
                self.pointer_at = (mouse.x, mouse.y);
                self.wake();
                continue;
            }
            self.pointed(mouse, batch, 0);
        }
    }

    /// Mouse keys' next move due (K127), and what it made, at `now`.
    fn mouse_keys_tick(&mut self, now: u64, mouse: &mut Mouse, batch: &mut Batch) {
        if self.mouse_keys.next().is_some_and(|at| at <= now) {
            self.mouse_keys.due(now);
        }
        self.mouse_keys_flush(mouse, batch);
    }

    /// Sticky keys or slow keys turned on or off by the keyboard's own
    /// shortcut (K127): the user may not have meant it - Shift pressed
    /// five times by chance - so it is shown as a notification and said
    /// (with the screen reader on), as Windows asks; no window is told.
    fn access_said(&mut self, what: &str, on: bool, how: &str) {
        let state = if on { "on" } else { "off" };
        self.show_notice(&format!("{what} {state}. {how} turns them {}.", if on { "off" } else { "on" }));
    }

    /// Sticky keys on or off (K127): from the shell or a window's
    /// Setting. Turned off, a latched or locked modifier is let go.
    fn set_sticky(&mut self, on: bool) {
        if self.access.sticky() == on {
            return;
        }
        let outs = self.access.set_sticky(on);
        self.access_outs(outs, taaj::ticks());
        println!("[display] sticky keys {}", if on { "on" } else { "off" });
        self.say(if on { "Sticky keys on." } else { "Sticky keys off." });
    }

    /// Slow keys (K127): `ticks` a key is held before it counts, 0 off.
    fn set_slow(&mut self, ticks: u8) {
        let delay = (ticks > 0).then_some(u64::from(ticks));
        if self.access.slow() == delay {
            return;
        }
        self.access.set_slow(delay);
        match delay {
            Some(ticks) => println!("[display] slow keys on: {} ms", ticks * 1000 / abi::TICKS_PER_SECOND),
            None => println!("[display] slow keys off"),
        }
        self.say(if delay.is_some() { "Slow keys on." } else { "Slow keys off." });
    }

    /// Bounce keys (K127, bounce-mouse-keys-1): `ticks` within which a key's
    /// second press is ignored, 0 off.
    fn set_bounce(&mut self, ticks: u8) {
        let delay = (ticks > 0).then_some(u64::from(ticks));
        if self.access.bounce() == delay {
            return;
        }
        self.access.set_bounce(delay);
        match delay {
            Some(ticks) => println!("[display] bounce keys on: {} ms", ticks * 1000 / abi::TICKS_PER_SECOND),
            None => println!("[display] bounce keys off"),
        }
        self.say(if delay.is_some() { "Bounce keys on." } else { "Bounce keys off." });
    }

    /// Mouse keys' speed (K127, m8-small-1): a level of
    /// `input::mousekeys::SPEEDS`; one past them refused, said in the log.
    fn set_mouse_keys_speed(&mut self, level: u8) {
        if self.mouse_keys.speed() == level {
            return;
        }
        if !self.mouse_keys.set_speed(level) {
            println!("[display] mouse keys speed {level} refused: 0 to {}", input::access_kept::SPEED_MAX);
            return;
        }
        let word = input::access_kept::SPEED_WORDS[usize::from(level)];
        println!("[display] mouse keys speed {word}");
        self.say(&format!("Mouse keys speed {word}."));
    }

    /// Mouse keys on or off (K127): from the shell or a window's Setting.
    /// Turned off, a button it held is let go (`mouse_keys_flush`).
    fn set_mouse_keys(&mut self, on: bool) {
        if self.mouse_keys.on() == on {
            return;
        }
        self.mouse_keys.set(on);
        println!("[display] mouse keys {}", if on { "on" } else { "off" });
        self.say(if on { "Mouse keys on." } else { "Mouse keys off." });
    }

    /// The held key, pressed again if its time has come; and a key slow
    /// keys was waiting to accept, or the right Shift's 8 s (K127).
    fn repeat(&mut self, now: u64) {
        let outs = self.access.due(now);
        self.access_outs(outs, now);
        if let Some(press) = self.keyboard.due(now) {
            self.press(press);
        }
    }

    /// A press, a release or a repeat: the modifiers kept up to date;
    /// the key told to the window that should hear it (K42) - a down to
    /// the window with the focus, an up to the one that heard the down -
    /// and the bytes (K116) to the window with the focus.
    fn press(&mut self, press: Press) {
        let Press { code, down, repeat, bytes } = press;
        let bit = match code {
            42 | 54 => gui::protocol::SHIFT,   // left and right Shift
            29 | 97 => gui::protocol::CONTROL, // left and right Control
            56 | 100 => gui::protocol::ALT,    // left and right Alt
            125 | 126 => gui::protocol::SUPER, // left and right Super (K233)
            _ => 0,
        };
        if down {
            self.modifiers |= bit;
        } else {
            self.modifiers &= !bit;
        }
        // The screen off (K244): the first key wakes it and goes no
        // further - not to a window, not to the system's keys (a key
        // pressed to see the screen must not also type, or lock). Its
        // repeats and its release neither. The modifiers are kept up to
        // date all the same: a Shift that woke it is still held.
        match self.blanker.key(code, down, taaj::ticks()) {
            IdleInput::Pass => {}
            IdleInput::Wake => return self.wake(),
            IdleInput::Swallow => return,
        }
        // Super pressed and let go with no key between (K233): the panel's
        // menu, as Ctrl+Escape opens it - other desktops' Start key.
        if bit == gui::protocol::SUPER {
            if down && !repeat {
                self.super_alone = true;
            } else if !down && core::mem::take(&mut self.super_alone) && !self.trusted.active() {
                // The release still goes on to the window that heard the
                // press, so that it doesn't think Super is held.
                println!("[display] Super alone: the menu");
                self.tell_wm(WmReport::Shortcut(Shortcut::Menu));
            }
        } else if down {
            self.super_alone = false;
        }
        // The volume keys (K237), the system's too.
        if self.volume_key(code, down, repeat) {
            return;
        }
        // The system's keys (K125, K127), before any window is told.
        if self.system_key(code, down, repeat, bytes.as_ref().map(|bytes| bytes.as_bytes())) {
            return;
        }
        let focus = self.desktop.focus().filter(|&id| self.client(id).is_some());
        // An input method on (K234): what the window with the focus would
        // have been told goes to the input method's window instead - its
        // program sends back what is typed (`Request::Commit`).
        // Off, its window never takes the keys: if the focus fell to it
        // (a window closed, and it was the next on the stack), they go
        // to the window it last typed into (ime-1's bug 3).
        let focus = match (self.ime.filter(|&ime| self.client(ime).is_some()), self.ime_on) {
            (Some(ime), true) => Some(ime),
            (Some(ime), false) if focus == Some(ime) => self.ime_target.filter(|&t| self.client(t).is_some()),
            _ => focus,
        };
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
        // A key's text handed to the input method earns it the right to
        // answer it (`gui::ime_credit`).
        if bytes.is_some() && self.ime_on && focus.is_some() && focus == self.ime {
            self.ime_credit.earn(gui::ime_credit::PER_KEY, taaj::ticks());
        }
        // A chain of menus open on it (k233-popup-1): what the window
        // would hear goes to its top menu.
        // The chain's root is the window with the desktop's focus, even
        // with an input method on (k233-popup-1's review): a menu takes
        // the keys before the input method's window would.
        let focus = self.popups.keys_to(self.desktop.focus()).or(focus);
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
        let sent = match self.client(to) {
            Some(client) => {
                client.send_key(Event::KeyCode { code, down, modifiers: self.modifiers });
                true
            }
            None => false,
        };
        if sent && down && Some(to) != self.terminal {
            self.key_times.window_key(to);
        }
        let Some(bytes) = bytes else { return };
        // To the window with the focus - the terminal's too (K115),
        // which passes them on to the shell. With no window there and no
        // terminal (one being started again, or this display new), they
        // are kept for it; with a terminal but no window, lost.
        if focus.is_some() && focus == self.terminal {
            self.key_times.key(bytes.as_bytes());
        }
        match focus.and_then(|id| self.client(id)) {
            Some(client) => client.send_key(Event::Key(bytes.as_bytes())),
            // No window at all, and no terminal: one is being started.
            // Kept for it (`open`), up to EARLY_KEYS.
            None if self.terminal.is_none() => {
                // Whole, or not at all: half a key is not a key.
                let bytes = bytes.as_bytes();
                let at = self.early_length;
                if !bytes.is_empty() && bytes.len() < 256 && at + 1 + bytes.len() <= EARLY_KEYS {
                    self.early_keys[at] = bytes.len() as u8;
                    self.early_keys[at + 1..at + 1 + bytes.len()].copy_from_slice(bytes);
                    self.early_length = at + 1 + bytes.len();
                }
            }
            None => {}
        }
    }

    /// The keys the server keeps (K125, K127): true if this one was one
    /// of them - no window hears it, its down or its up (its down set no
    /// window to tell the up to). While the system's screen is up, every
    /// key is its.
    fn system_key(&mut self, code: u16, down: bool, repeat: bool, bytes: Option<&[u8]>) -> bool {
        use gui::protocol::{ALT, CONTROL};
        let pressed = down && !repeat;
        let held = |bits: u8| self.modifiers & (CONTROL | ALT) == bits;
        // Ctrl+Alt+Delete: always the system's, whatever has the focus.
        if pressed && held(CONTROL | ALT) && code == KEY_DELETE {
            println!("[display] Ctrl+Alt+Delete: the system's own screen");
            // A window covering the screen is left (k125-lock-1): what
            // comes back after Escape is the desktop, panel and all.
            self.leave_fullscreen("Ctrl+Alt+Delete");
            let outcome = self.trusted.attention();
            self.trusted_said(outcome);
            return true;
        }
        // Ctrl+Alt+S: the screen reader on or off (K127) - here, before
        // the system's screen takes every key, so that it can be turned
        // on at the lock too, where it is needed most.
        if pressed && held(CONTROL | ALT) && code == KEY_S {
            self.set_reader(!self.reader);
            return true;
        }
        if self.trusted.active() {
            // Its keys: a key's one byte (an arrow's three are not one).
            if let (true, Some(&[byte])) = (down, bytes) {
                // L on the system's screen may lock: kept first, as every
                // lock is (power-watch-1). And the Enter that sets a
                // passphrase being chosen: locked with it, kept before
                // it is set (gaps-1, `Trusted::key_kept`).
                let outcome = if self.trusted.screen() == TrustedScreen::Menu && matches!(byte, b'l' | b'L') {
                    self.lock_kept_first(|t| t.key(byte, now_ms()))
                } else {
                    let hold = &self.hold;
                    self.trusted.key_kept(byte, now_ms(), &mut |_, bytes| {
                        if let Some(hold) = hold {
                            hold.keep(LOCK_KEPT, bytes, &[]);
                        }
                    })
                };
                self.trusted_said(outcome);
            }
            return true;
        }
        // Super+L (k125-lock-1): lock, as Ctrl+Alt+L - other desktops'
        // key for it. Super+F: the window with the focus covers the whole
        // screen, or not any more - the user's gesture, which no program
        // can make (`gui::limits`).
        if pressed && self.modifiers & (CONTROL | ALT | gui::protocol::SUPER) == gui::protocol::SUPER {
            if code == KEY_L {
                println!("[display] Super+L: lock");
                let outcome = self.lock_kept_first(Trusted::lock_now);
                self.leave_fullscreen("the lock");
                self.trusted_said(outcome);
                return true;
            }
            if code == KEY_F {
                match (self.fullscreen, self.desktop.focus()) {
                    (Some(_), _) => self.leave_fullscreen("Super+F"),
                    (None, Some(id)) => self.enter_fullscreen(id, Asked::Gesture),
                    (None, None) => {}
                }
                return true;
            }
        }
        // Super and an arrow (K233): the window with the focus snapped to
        // the left or right half, maximised (Up), or put back or away
        // (Down) - the window manager decides, as for a drag to an edge.
        if pressed && self.modifiers & (CONTROL | ALT | gui::protocol::SUPER) == gui::protocol::SUPER {
            let shortcut = match code {
                KEY_LEFT => Some(("Left", Shortcut::Snap(gui::desktop::Snap::Left))),
                KEY_RIGHT => Some(("Right", Shortcut::Snap(gui::desktop::Snap::Right))),
                KEY_UP => Some(("Up", Shortcut::Snap(gui::desktop::Snap::Full))),
                KEY_DOWN => Some(("Down", Shortcut::Unsnap)),
                _ => None,
            };
            if let Some((name, shortcut)) = shortcut {
                println!("[display] Super+{name}");
                self.tell_wm(WmReport::Shortcut(shortcut));
                return true;
            }
        }
        // Escape while dragging (K233): the drag's, not the focused
        // window's - nothing is dropped when the press is let go.
        if pressed && code == KEY_ESCAPE && self.drag.is_some() {
            self.cancel_drag();
            return true;
        }
        // Ctrl+Space: the input method on or off (K234).
        if pressed && held(CONTROL) && code == KEY_SPACE {
            self.toggle_input_method();
            return true;
        }
        // Ctrl+Alt+P: the desktop on one monitor or two (K232) - done
        // with the settings after the batch, where the pointer is known.
        if pressed && held(CONTROL | ALT) && code == KEY_P {
            let count = if self.screen.layout.monitors().len() > 1 { 1 } else { 2 };
            if self.settings.len() < 8 {
                self.settings.push((abi::display::MONITORS, count));
            }
            return true;
        }
        if pressed && held(CONTROL | ALT) && code == KEY_L {
            let outcome = self.lock_kept_first(Trusted::lock_now);
            self.leave_fullscreen("the lock");
            self.trusted_said(outcome);
            return true;
        }
        if self.key_mode {
            // Moving or resizing by keys (K127): the arrows step, held
            // ones too; Enter and Escape end it; no other key reaches a
            // window meanwhile.
            let shortcut = match code {
                KEY_LEFT => Some(Shortcut::Step(-1, 0)),
                KEY_RIGHT => Some(Shortcut::Step(1, 0)),
                KEY_UP => Some(Shortcut::Step(0, -1)),
                KEY_DOWN => Some(Shortcut::Step(0, 1)),
                KEY_ENTER | KEY_KEYPAD_ENTER => Some(Shortcut::EndKeys(true)),
                KEY_ESCAPE => Some(Shortcut::EndKeys(false)),
                _ => None,
            };
            if let Some(shortcut) = shortcut.filter(|s| down && (pressed || matches!(s, Shortcut::Step(..)))) {
                println!("[display] key for the window manager: {shortcut:?}");
                self.tell_wm(WmReport::Shortcut(shortcut));
            }
            return true;
        }
        // The list behind "+N" open (many-windows-2): Up and Down choose a
        // row, Left and Right a column's; Enter brings the chosen window
        // forward - told to the window manager by its number, so that a
        // list that changed meanwhile picks nothing wrong. Any other key
        // closes it, and reaches no window: the list has the keys while
        // it is shown, as the menu has.
        // A key whose press the list took (many-windows-2's review): its
        // release is the list's too, open or closed since - an Enter let
        // go after a Pick must not reach the window it brought forward,
        // which never saw that Enter pressed.
        // The power group's question, or the desk's own menu
        // (desktop-basics-1): every key theirs while up - its release too
        // (`list_took`), so that the Enter that answered never reaches a
        // window.
        if down && (self.confirm.is_some() || self.desk_menu.is_some()) {
            Self::list_took(&mut self.list_took, code, true);
            let shift = self.modifiers & gui::protocol::SHIFT != 0;
            let menu = self.confirm.is_none();
            let moves = matches!(code, KEY_UP | KEY_DOWN | KEY_LEFT | KEY_RIGHT | KEY_TAB);
            if let Some(key) = overlay_key(code, bytes, shift, menu).filter(|_| pressed || moves) {
                if let Some(mut ask) = self.confirm {
                    let answer = ask.key(key);
                    self.confirm = Some(ask);
                    self.confirm_answer(answer);
                } else if let Some(mut desk_menu) = self.desk_menu {
                    let answer = desk_menu.key(key, self.icons_by_name);
                    self.desk_menu = Some(desk_menu);
                    self.desk_menu_answer(answer);
                }
            }
            return true;
        }
        // The Menu key, or Shift+F10, on the desk (desktop-basics-1): the
        // desk's own menu - at the chosen icon, or the desk's corner.
        let shift_only = self.modifiers & (CONTROL | ALT | gui::protocol::SUPER | gui::protocol::SHIFT) == gui::protocol::SHIFT;
        if pressed && (code == KEY_MENU || (code == KEY_F10 && shift_only)) && self.desk_has_keys() {
            Self::list_took(&mut self.list_took, code, true);
            let at = self.desk.chosen().and_then(|n| self.desk_cell(n)).map(|cell| (cell.x + cell.width as i32 / 2, cell.y + cell.height as i32 / 2));
            let desk = self.desktop.desk_area();
            let (x, y) = at.unwrap_or((desk.x + look::DESK_COLUMN as i32, desk.y + look::DESK_MARGIN as i32));
            self.open_desk_menu(x, y, true);
            return true;
        }
        if !down && Self::list_took(&mut self.list_took, code, false) {
            return true;
        }
        if self.desktop.task_list_open() && down {
            Self::list_took(&mut self.list_took, code, true);
            let rows = self.desktop.task_list_rows() as isize;
            let step = match code {
                KEY_UP => Some(-1),
                KEY_DOWN => Some(1),
                KEY_LEFT => Some(-rows),
                KEY_RIGHT => Some(rows),
                _ => None,
            };
            if let Some(by) = step {
                if self.desktop.task_list_step(by) {
                    self.task_list_chosen();
                }
                return true;
            }
            // A modifier alone closes nothing (Shift before a letter, or
            // the Ctrl of Ctrl+Escape): held back from windows, as the
            // menu does.
            let modifier = matches!(code, 42 | 54 | 29 | 97 | 56 | 100 | 125 | 126);
            if pressed && !modifier {
                let shortcut = match code {
                    KEY_ENTER | KEY_KEYPAD_ENTER => self.desktop.task_list_chosen().map(Shortcut::Pick),
                    _ => Some(Shortcut::Dismiss),
                };
                if let Some(shortcut) = shortcut {
                    println!("[display] key for the window manager: {shortcut:?}");
                    self.tell_wm(WmReport::Shortcut(shortcut));
                }
                // Closed here at once, not when the manager answers
                // (many-windows-2's review): the two copies can disagree
                // - each closes its own list when the windows change, and
                // a window closed here is told to the manager after - and
                // an open list here with the manager's closed took every
                // key for good, Escape and Enter deciding nothing there.
                // The manager answers either with the list closed anyway.
                let closed = self.show_task_list(false);
                self.apply(closed);
            }
            return true;
        }
        // The menu open (K233): letters search its programs, Up and Down
        // choose among what was found, Enter starts the chosen one -
        // through the window manager, as a digit does (`Choose`), so it
        // closes the menu as ever. Not with Ctrl or Alt held: those are
        // the system's keys still (Ctrl+Escape, Alt+Tab). A digit first,
        // Escape and the rest go on as before.
        if self.desktop.menu_open() && down && self.modifiers & (CONTROL | ALT) == 0 {
            let count = self.search.results(&self.menu).len();
            let changed = match code {
                KEY_UP => self.search.step(-1, count),
                KEY_DOWN => self.search.step(1, count),
                KEY_BACKSPACE => self.search.backspace(),
                KEY_ENTER | KEY_KEYPAD_ENTER => {
                    if pressed && count > 0 {
                        let row = self.search.selected(count) as u8;
                        println!("[display] key for the window manager: {:?}", Shortcut::Choose(row));
                        self.tell_wm(WmReport::Shortcut(Shortcut::Choose(row)));
                    }
                    return true;
                }
                _ => match bytes {
                    Some(&[byte]) => self.search.type_char(byte),
                    _ => false,
                },
            };
            if changed {
                self.menu_searched();
                return true;
            }
        }
        // Super+D (ui-polish-1): the desktop's icons take the keys, the
        // first chosen - arrows, Home, End and a letter move, Enter opens,
        // Escape gives the keys back. While one is chosen no key reaches a
        // window.
        if pressed && self.modifiers & (CONTROL | ALT | gui::protocol::SUPER) == gui::protocol::SUPER && code == KEY_D {
            // Not over a window covering the screen: refused, the key
            // is that window's (`look::desk_takes_keys`).
            let bare = self.desk_cell(0).is_some_and(|cell| self.desktop.at(cell.x + cell.width as i32 / 2, cell.y + cell.height as i32 / 2).is_none());
            if !look::desk_takes_keys(self.fullscreen.is_some(), self.desktop.menu_open(), bare) {
                // (With the menu open no key reaches a window, as below.)
                return self.desktop.menu_open();
            }
            let before = self.desk.chosen();
            self.desk.choose(0);
            self.desk_chosen(before, 0);
            self.say("Desktop icons: arrows choose, Enter opens, Escape leaves");
            return true;
        }
        // An icon chosen before a window came to cover the screen keeps
        // no keys from it.
        if self.desk.chosen().is_some() && self.fullscreen.is_none() && !self.desktop.menu_open() && self.modifiers & (CONTROL | ALT | gui::protocol::SUPER) == 0 {
            if !down {
                // The up of a key that went down in a window goes there.
                let index = usize::from(code);
                return index < KEY_CODES && self.key_window[index] == 0;
            }
            let key = match code {
                KEY_UP => Some(look::Key::Up),
                KEY_DOWN => Some(look::Key::Down),
                KEY_LEFT => Some(look::Key::Left),
                KEY_RIGHT => Some(look::Key::Right),
                KEY_HOME => Some(look::Key::Home),
                KEY_END => Some(look::Key::End),
                KEY_ENTER | KEY_KEYPAD_ENTER | KEY_SPACE => Some(look::Key::Open),
                KEY_ESCAPE => Some(look::Key::Leave),
                _ => match bytes {
                    Some(&[byte]) if byte.is_ascii_alphanumeric() => Some(look::Key::Letter(byte)),
                    _ => None,
                },
            };
            let before = self.desk.chosen();
            let rows = look::desk_rows(self.desktop.desk_area());
            // The names as shown (K307): a letter finds the icon it starts.
            let labels: Vec<String> = self.desk_items.iter().map(|&n| self.menu.get(n).map(|e| String::from(e.shown())).unwrap_or_default()).collect();
            // The icons that fit on the desk, not those cut off.
            let shown = self.desk_shown();
            match key.map(|key| self.desk.key(key, shown, rows, &labels)) {
                Some(look::Keyed::Chosen(n)) => self.desk_chosen(before, n),
                Some(look::Keyed::Open(n)) if pressed => self.desk_open(n),
                Some(look::Keyed::Left) => {
                    if let Some(cell) = before.and_then(|n| self.desk_cell(n)) {
                        self.damage.add(cell);
                    }
                    println!("[display] desktop icons: the keys given back");
                    self.say("Desktop icons left");
                }
                _ => {}
            }
            // A modifier alone (Shift before a letter) passes.
            let modifier = matches!(code, 42 | 54 | 29 | 97 | 56 | 100 | 125 | 126);
            return !modifier;
        }
        let shortcut = match code {
            KEY_TAB if held(ALT) => Some(Shortcut::Cycle),
            KEY_F7 if held(ALT) => Some(Shortcut::KeyMove),
            KEY_F8 if held(ALT) => Some(Shortcut::KeyResize),
            KEY_F4 if held(ALT) => Some(Shortcut::Close),
            KEY_F9 if held(ALT) => Some(Shortcut::Minimise),
            KEY_F10 if held(ALT) => Some(Shortcut::Maximise),
            KEY_ESCAPE if held(CONTROL) => Some(Shortcut::Menu),
            // Virtual desktops (K233): Ctrl+Alt+arrow, with Shift the
            // window with the focus carried along.
            KEY_LEFT | KEY_RIGHT if held(CONTROL | ALT) => {
                let step = if code == KEY_RIGHT { 1 } else { -1 };
                Some(if self.modifiers & gui::protocol::SHIFT != 0 { Shortcut::CarryToDesk(step) } else { Shortcut::Desk(step) })
            }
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
    }

    /// What a key did to the system's screen: drawn again, and said.
    fn trusted_said(&mut self, outcome: Trusted_) {
        // The system's screen or the lock up: the desk's menu and the
        // power group's question closed (desktop-basics-1's review) - a
        // Shut down still focused after the passphrase would take the
        // next Enter.
        if outcome != Trusted_::Nothing && (self.trusted.active() || self.trusted.locked()) {
            self.drop_overlays("the system's screen");
        }
        let said = match outcome {
            Trusted_::Nothing => return,
            Trusted_::Changed => match self.trusted.screen() {
                TrustedScreen::Choosing { again: false } => "choose a passphrase",
                TrustedScreen::Choosing { again: true } => "the passphrase again",
                _ => "",
            },
            Trusted_::Gone => "back to the windows",
            Trusted_::Locked => "the screen is locked",
            Trusted_::Unlocked => "unlocked: back to the windows",
            Trusted_::Set => "a passphrase chosen: the screen is locked",
            Trusted_::Mismatch => "the two passphrases differ: choose again",
            Trusted_::Wrong => "not the passphrase: still locked",
            Trusted_::Wait(_) => "too soon after a wrong one: not checked",
            Trusted_::Check => "the password goes to the log-in to be checked",
            Trusted_::NoAnswer => "the log-in did not answer: still locked",
            Trusted_::Ended => "the session ended: the lock is open on the log-in",
        };
        // What was typed, to the log-in (k125-lock-1) - then wiped. No
        // log-in to send it to: no answer, still locked.
        if outcome == Trusted_::Check {
            let mut typed = self.trusted.take_check();
            let mut message = [0u8; 1 + gui::trusted::PASSPHRASE_MAX];
            let sent = match (self.checker, gui::protocol::CheckAsk { password: &typed }.encode(&mut message)) {
                (Some(checker), Some(n)) => taaj::send(checker, &message[..n], &[]).is_ok(),
                _ => false,
            };
            for byte in message.iter_mut().chain(typed.iter_mut()) {
                // SAFETY: valid bytes of ours; volatile so the wipe stays.
                unsafe { core::ptr::write_volatile(byte, 0) };
            }
            typed.clear();
            if !sent {
                let outcome = self.trusted.set_checker(false);
                self.checker_gone();
                return self.trusted_said(outcome);
            }
        }
        // Locked (keyd-lock-1): the log-in told, to lock the session's
        // user's key ring - before the lock is kept and drawn, so a
        // display that stops after keeping it has said so already.
        if matches!(outcome, Trusted_::Locked | Trusted_::Set) {
            self.tell_locked();
        }
        if let Trusted_::Wait(ms) = outcome {
            println!("[display] the system's screen: {said} - {} s left", ms.div_ceil(1000));
        } else if !said.is_empty() {
            println!("[display] the system's screen: {said}");
        }
        // Kept with init (k125-lock-1): a display started again comes
        // back locked if this one was.
        if let Some(hold) = &self.hold {
            hold.keep(LOCK_KEPT, &self.trusted.kept(), &[]);
        }
        // Aloud (K127): what changed, then the screen's heading when it
        // is a new one - or, a passphrase being typed, "star" for each
        // key, as the screen shows it; never the key itself.
        let (heading, typed) = self.trusted.lines();
        let typed = typed.len();
        let (last_heading, last_typed) = core::mem::replace(&mut self.trusted_last, (heading, typed));
        if heading != last_heading || !matches!(outcome, Trusted_::Changed) {
            let mut aloud = String::from(said);
            if heading != last_heading && !heading.is_empty() {
                if !aloud.is_empty() {
                    aloud.push_str(". ");
                }
                aloud.push_str(heading);
                if matches!(self.trusted.screen(), TrustedScreen::Menu) {
                    aloud.push_str(". L: lock the screen. Escape: back to the windows.");
                }
            }
            self.say(&aloud);
        } else if typed > last_typed {
            self.say("star");
        } else if typed < last_typed {
            self.say("deleted");
        }
        let screen = self.desktop.screen();
        self.damage.add(screen);
    }

    /// Says `text` if the screen reader is on (K127): the newest text
    /// cuts off the one being said. To the terminal, which has the voice
    /// (`Event::Speak`); without one, nothing is said. At most SAY_MAX
    /// bytes, cut at a character's edge.
    fn say(&self, text: &str) {
        if self.reader && !text.is_empty() {
            self.speak(text);
        }
    }

    /// Whatever is being said, stopped: what it was about has gone.
    fn hush(&self) {
        if self.reader {
            self.speak("");
        }
    }

    /// A window's own text (`Request::Say`), for the screen reader:
    /// said once the display's words are said, never cutting them off
    /// (K127). To the terminal, as `say`'s.
    fn say_after(&self, text: &str) {
        if !self.reader {
            return;
        }
        let text = cut(text, gui::protocol::SAY_MAX);
        if text.is_empty() {
            return;
        }
        if let Some(client) = self.terminal.and_then(|id| self.client(id)) {
            client.send(Event::SpeakAfter(text.as_bytes()));
        }
    }

    fn speak(&self, text: &str) {
        let mut end = text.len().min(gui::protocol::SAY_MAX);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        if let Some(client) = self.terminal.and_then(|id| self.client(id)) {
            client.send(Event::Speak(&text.as_bytes()[..end]));
        }
    }

    /// The screen reader on or off (K127): Ctrl+Alt+S, `display reader`,
    /// the settings window. Every window is told, as of high contrast,
    /// so that the ones that have text to say say it.
    fn set_reader(&mut self, on: bool) {
        if on && self.terminal.is_none() {
            println!("[display] the screen reader has no voice: there is no terminal to say it");
        }
        if self.reader == on {
            return;
        }
        if !on {
            // Said before it goes quiet: the user must know it went.
            self.say("Screen reader off.");
        }
        self.reader = on;
        self.keep_session();
        println!("[display] screen reader {}", if on { "on" } else { "off" });
        let mut told = 0;
        for client in self.clients.iter().flatten() {
            client.send(Event::Reader(on));
            told += 1;
        }
        println!("[display] screen reader told to {told} windows");
        if on {
            let mut said = String::from("Screen reader on.");
            if let Some(focus) = self.desktop.focus() {
                let title = self.title(focus);
                said.push_str(&format!(" {}, window.", core::str::from_utf8(title.as_bytes()).unwrap_or("")));
            }
            self.say(&said);
        }
    }

    /// A notification (K126): shown at the top right, over everything,
    /// for NOTICE_TICKS - the oldest goes if there are NOTICES already.
    fn notice(&mut self, message: &[u8]) {
        let Some(notice) = Notice::decode(message) else { return };
        self.show_notice(notice.text);
    }

    /// A notification's text shown and said: a program's (`notice`) or
    /// the display's own (sticky and slow keys' shortcuts, K127).
    fn show_notice(&mut self, text: &str) {
        if self.notices.len() == NOTICES {
            self.notices.remove(0);
        }
        self.notices.push((String::from(text), taaj::ticks() + NOTICE_TICKS));
        // The newest fading in (look-1). Its damage is all the
        // notices' room, not its own slot: if an older one ends during
        // the fade, the newest moves up, and is drawn there each frame.
        if self.animating() {
            let area = self.notice_area();
            self.animations.start_fade(Faded::Notices, area, taaj::monotonic_ns());
        }
        println!("[display] notification: {text}");
        self.say(&format!("Notification: {text}"));
        let area = self.notice_area();
        self.damage.add(area);
    }

    /// Where notification `n` goes: under the panel, at the right.
    fn notice_rect(&self, n: usize) -> Rect {
        let screen = self.desktop.screen();
        let y = self.desktop.panel_foot() as i32 + 8 + (n as i32) * (NOTICE_HEIGHT as i32 + 8);
        Rect::new(screen.width as i32 - NOTICE_WIDTH as i32 - 8, y, NOTICE_WIDTH, NOTICE_HEIGHT)
    }

    /// Everything the notifications may cover.
    fn notice_area(&self) -> Rect {
        let first = self.notice_rect(0);
        Rect::new(first.x, first.y, first.width, NOTICES as u32 * (NOTICE_HEIGHT + 8))
    }

    /// The clock's text (K119): the hour and minute, UTC - the realtime
    /// clock's; the time zone is libc's (J103), and this is not libc.
    fn clock_text(minute: u64) -> [u8; 5] {
        let (hour, minute) = ((minute / 60) % 24, minute % 60);
        [b'0' + (hour / 10) as u8, b'0' + (hour % 10) as u8, b':', b'0' + (minute / 10) as u8, b'0' + (minute % 10) as u8]
    }

    /// A message on the power watch (K159): the indicator's state, and
    /// what to draw again - the indicator, or the whole of the panel's
    /// right part when it appears or goes (the task bar makes room for
    /// it, or takes the room back). False when the power service closed
    /// the watch: the handle dropped and the indicator taken away - a
    /// charge last told minutes ago is not shown as if it were now.
    fn power_event(&mut self) -> bool {
        let Some(channel) = self.power_watch else { return false };
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let event = match receive(channel, &mut message) {
            // About to sleep (k125-lock-1): locked first, and drawn, and
            // only then READY - the display holds every suspend
            // (`watch_power`), so the screen that comes back is the lock's,
            // never the windows for a moment. Hibernate does not come
            // here: power sends init HIBERNATE directly, with no
            // EVENT_SUSPENDING, so nothing is locked before its snapshot;
            // the image is sealed by the user's ring and resumes only at
            // the user's log-in (K245).
            Ok(n) if protocols::power::Event::decode(&message[..n]).is_some_and(|event| event.kind == abi::power::EVENT_SUSPENDING) => {
                // Kept with init before anything changes (power-watch-1):
                // a display that stops now still wakes up locked.
                let outcome = self.lock_kept_first(Trusted::lock_if_chosen);
                self.leave_fullscreen("the machine sleeps");
                if outcome == Trusted_::Nothing && !self.trusted.locked() {
                    println!("[display] the machine sleeps unlocked: no passphrase chosen and no session's password to check");
                }
                self.trusted_said(outcome);
                let screen = self.desktop.screen();
                self.damage.add(screen);
                self.flush();
                self.screen.flush();
                let _ = taaj::power_ready(channel);
                println!("[display] ready for the machine to sleep");
                None
            }
            Ok(n) => protocols::power::Event::decode(&message[..n]).and_then(|event| match event.kind {
                abi::power::EVENT_SOURCE => Some(PowerEvent::Source(event.value == 2)),
                abi::power::EVENT_BATTERY => Some(PowerEvent::Charge(event.value)),
                abi::power::EVENT_CHARGING => Some(PowerEvent::Charging(event.value == 1)),
                // The button, lids, suspend and thermal trips: not shown.
                _ => None,
            }),
            Err(Error::PeerClosed) => {
                let _ = taaj::close(channel);
                self.power_watch = None;
                // What was told is forgotten - but not the warning given:
                // power started again does not warn of the same low
                // battery twice (power-watch-1).
                self.power.forget();
                self.power_shown_now();
                return false;
            }
            Err(_) => None,
        };
        if let Some(event) = event {
            let before = self.power.describe();
            if self.power.apply(event) && !self.power_shown_now() {
                if let Some(rect) = self.desktop.power() {
                    self.damage.add(rect);
                }
            }
            // Said when what the panel shows changes (power-watch-1): at
            // most once a step of 5, and at each plug and unplug and
            // each start or end of charging.
            let now = self.power.describe();
            if now != before {
                if let Some(now) = now {
                    println!("[display] the panel's battery: {now}");
                }
            }
            // The low battery (power-watch-1): a notification, said by
            // the screen reader as every notification is - once, until
            // it is charged above the level or plugged in.
            // Its state kept with init first (power-watch-1): a display
            // started again - a crash, a session's change - does not warn
            // of the same low battery twice.
            let was = self.power.warned();
            let warning = self.power.warning();
            if self.power.warned() != was {
                if let Some(hold) = &self.hold {
                    hold.keep(POWER_WARNED, &[u8::from(self.power.warned())], &[]);
                }
            }
            if let Some(warning) = warning {
                self.show_notice(&warning);
            }
        }
        true
    }

    /// The panel's room for the indicator, as `power` says: whether it
    /// changed - then the task bar, its buttons, the indicator and the
    /// clock are drawn again, from where they were to where they are.
    fn power_shown_now(&mut self) -> bool {
        let before = (self.desktop.task_bar(), self.desktop.clock());
        if !self.desktop.set_power_shown(self.power.shown()) {
            return false;
        }
        for rect in [before.0, before.1, self.desktop.task_bar(), self.desktop.clock()].into_iter().chain(self.desktop.power()) {
            self.damage.add(rect);
        }
        true
    }

    /// What time has done (K119, K126): a new minute for the clock, and
    /// notifications whose time is up.
    fn tick(&mut self, now: u64) {
        if self.blanker.check(now) {
            self.blank();
        }
        self.wallpaper_tick(now);
        // The lock (k125-lock-1): an answer given up on; a wait over, its
        // line taken away - and said, so that a test types the next guess
        // when it will be checked, not after a guessed pause (a Shift held
        // for one left later typing shifted in gui64-test).
        let outcome = self.trusted.tick(now_ms());
        self.trusted_said(outcome);
        if self.trusted.locked() && self.trusted.waiting(now_ms()).is_none() && core::mem::take(&mut self.lock_wait_shown) {
            println!("[display] the system's screen: the wait after a wrong one is over");
            let screen = self.desktop.screen();
            self.damage.add(screen);
        }
        let minute = taaj::realtime_ns() / 60_000_000_000;
        if minute != self.clock_minute {
            self.clock_minute = minute;
            let clock = self.desktop.clock();
            self.damage.add(clock);
            // No power watch - the power service not there yet when the
            // display started, or started again since and the old watch
            // closed: asked again, once a minute (one registry lookup).
            // The main loop waits on it from its next turn.
            if self.power_watch.is_none() {
                self.watch_power();
            }
        }
        let before = self.notices.len();
        self.notices.retain(|(_, until)| *until > now);
        if self.notices.len() != before {
            let area = self.notice_area();
            self.damage.add(area);
        }
    }

    /// Whether windows are animated (K231): not with reduce motion, nor in
    /// high contrast, where nothing on the screen should move needlessly.
    fn animating(&self) -> bool {
        !self.reduce_motion && !self.contrast
    }

    /// Window `id`'s task bar button, if it has one.
    fn task_button(&self, id: Id) -> Option<Rect> {
        self.desktop.tasks().find(|&(task, _)| task == id).map(|(_, button)| button)
    }

    /// Starts window `id`'s animation of `kind` (K231), if windows are
    /// animated. The window is already where it will be: this only
    /// draws.
    fn animate(&mut self, id: Id, kind: Kind) {
        if !self.animating() {
            return;
        }
        let Some(frame) = self.desktop.window(id).map(|window| window.frame()) else { return };
        // A window with no button (many-windows-1) goes to and comes
        // from "+N", where it is in the bar.
        let overflow = self.desktop.task_overflow().filter(|_| self.desktop.task_hidden().any(|hidden| hidden == id)).map(|(button, _)| button);
        let button = self.task_button(id).or(overflow).unwrap_or(frame);
        let (from, to) = match kind {
            Kind::Open => (frame, frame),
            Kind::Minimise => (frame, button),
            Kind::Restore => (button, frame),
            // `morph` gives both ends.
            Kind::Morph => (frame, frame),
        };
        if let Some(old) = self.animations.start(id, kind, taaj::monotonic_ns(), from, to) {
            self.damage.add(old);
        }
    }

    /// Window `id` maximised, snapped or put back (look-1): an outline
    /// from `from` to `to`, if windows are animated. Its place is
    /// already the new one; its size comes when its program answers.
    fn morph(&mut self, id: Id, from: Rect, to: Rect) {
        if !self.animating() || from == to {
            return;
        }
        if let Some(old) = self.animations.start(id, Kind::Morph, taaj::monotonic_ns(), from, to) {
            self.damage.add(old);
        }
    }

    /// Every animation ended at once (reduce motion or high contrast
    /// turned on): the whole screen drawn again, as it is.
    fn stop_animations(&mut self) {
        if !self.animations.is_empty() {
            self.animations.stop_all();
            self.damage.add(self.desktop.screen());
        }
    }

    /// Reduce motion on or off (`abi::display::REDUCE_MOTION`), and
    /// kept in the machine's settings when the user changed it (`keep`),
    /// not when the settings said it.
    fn set_reduce_motion(&mut self, on: bool, keep: bool) {
        self.reduce_motion = on;
        if on {
            self.stop_animations();
        }
        println!("[display] reduce motion {}", if on { "on: no animations" } else { "off" });
        // Every window told (widgets-1): a program's own motion - a busy
        // progress bar - stands still too.
        for client in self.clients.iter().flatten() {
            client.send(Event::ReduceMotion(on));
        }
        if keep {
            if let Some(watched) = self.reduce_setting.as_mut() {
                // The user's choice wins over a read still on its way,
                // which says what was kept before it.
                watched.forget_read();
                let text = format!("{}={}", animation::REDUCE_MOTION_SETTING, animation::reduce_motion_value(on));
                if !watched.set(&text) {
                    println!("[display] reduce motion: settingsd did not take it - not kept");
                }
            }
        }
    }

    /// Asks settingsd for reduce motion as kept, and to be told when it
    /// changes - the answers come in the loop. Until the first, motion is
    /// held off. With no names, or no settingsd to name, nothing is kept:
    /// animations as the display starts.
    fn ask_reduce_motion(&mut self, names: Option<Handle>) {
        let settings = names.and_then(|names| taaj::services::Services::new(names).lookup("settings.change").ok());
        let Some(settings) = settings else {
            println!("[display] reduce motion: no settings to keep it in");
            return;
        };
        let name = animation::REDUCE_MOTION_SETTING;
        // Watched by its own name: the watch is by prefix, and the
        // longer names it also gives are told apart on reading.
        let watched = taaj::settings::Watched::start(settings, name, name);
        if watched.reading() {
            self.reduce_motion = true;
            println!("[display] reduce motion: asked settingsd ({name}); no animations until it answers");
        }
        self.reduce_setting = Some(watched);
    }

    /// A lock (`lock`: Trusted's lock_now, lock_if_chosen, or L on the
    /// system's screen), kept with init first (power-watch-1,
    /// `Trusted::locking`): whatever stops the display after this, the
    /// one started again comes back locked. `trusted_said` keeps it again
    /// after, as every change.
    fn lock_kept_first(&mut self, lock: impl FnOnce(&mut Trusted) -> Trusted_) -> Trusted_ {
        let hold = &self.hold;
        self.trusted.locking(
            &mut |_, bytes| {
                if let Some(hold) = hold {
                    hold.keep(LOCK_KEPT, bytes, &[]);
                }
            },
            lock,
        )
    }

    /// The power events watched (K159), and every suspend held until the
    /// screen is locked and drawn (k125-lock-1: HOLD, then READY after
    /// each EVENT_SUSPENDING).
    ///
    /// Asked on its names (startup handle 10, display.service's `grant
    /// names` with `uses power.watch`), not on `taaj::services()`: init
    /// starts the display as a service, with no SERVICES handle, so that
    /// found nothing and the display never watched (power-watch-1) - no
    /// battery in the panel, no lock before a suspend.
    fn watch_power(&mut self) {
        let names = taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err());
        self.power_watch = names.and_then(|names| taaj::power_watch_in(&taaj::services::Services::new(names)));
        let Some(watch) = self.power_watch else {
            // Said once until a watch is had again (a lost one is said
            // again if it is not found).
            if !core::mem::replace(&mut self.power_unwatched_said, true) {
                println!("[display] no power.watch yet: no battery in the panel, no lock before a suspend - asked again each minute");
            }
            return;
        };
        self.power_unwatched_said = false;
        if taaj::power_hold(watch, "display").is_err() {
            println!("[display] the power service did not take the hold: the machine may sleep before the lock is drawn");
        } else {
            println!("[display] watching power: the panel's battery, and each suspend held until the lock is drawn");
        }
    }

    /// Asks settingsd for the window limit as kept (k125-lock-1), and to
    /// be told when it changes. Until it answers, the default.
    fn ask_window_limit(&mut self, names: Option<Handle>) {
        let settings = names.and_then(|names| taaj::services::Services::new(names).lookup("settings.change").ok());
        let Some(settings) = settings else { return };
        let name = gui::limits::SETTING;
        self.limit_setting = Some(taaj::settings::Watched::start(settings, name, name));
    }

    /// Something from settingsd for the window limit: read untrusted - a
    /// value that is not a limit leaves the one in use, and is said.
    fn limit_setting_event(&mut self, channel: Handle) {
        let Some(watched) = self.limit_setting.as_mut() else { return };
        let read = match watched.event(channel) {
            taaj::settings::Event::Value(Some(text)) => Some((gui::limits::read(&text), text)),
            taaj::settings::Event::Changed(text) => gui::limits::changed(&text).map(|read| (read, text)),
            _ => None,
        };
        match read {
            Some((Ok(limit), _)) => {
                self.window_limit = limit;
                println!("[display] a program may have {limit} windows open, a user's session {} ({})", gui::limits::session_cap(limit), gui::limits::SETTING);
            }
            Some((Err(why), text)) => println!("[display] the window limit: {text:?} refused ({why:?}): {} kept", self.window_limit),
            None => {}
        }
    }

    /// Asks settingsd for the screen-off time as kept (K244), and to be
    /// told when it changes: the answers come in the loop.
    fn ask_screen_off(&mut self, names: Option<Handle>) {
        let settings = names.and_then(|names| taaj::services::Services::new(names).lookup("settings.change").ok());
        let Some(settings) = settings else {
            println!("[display] the screen-off time: no settings to keep it in");
            return;
        };
        let name = gui::idle::SETTING;
        let watched = taaj::settings::Watched::start(settings, name, name);
        if watched.reading() {
            println!("[display] the screen-off time: asked settingsd ({name})");
        }
        self.blank_setting = Some(watched);
    }

    /// Asks settingsd for the volume as kept (K237), and to be told when
    /// it changes: the volume keys count from it.
    fn ask_volume(&mut self, names: Option<Handle>) {
        let settings = names.and_then(|names| taaj::services::Services::new(names).lookup("settings.change").ok());
        let Some(settings) = settings else { return };
        let name = abi::audio::KEPT_VOLUME;
        self.volume_setting = Some(taaj::settings::Watched::start(settings, name, name));
    }

    /// Something from settingsd for the volume: kept or changed, read
    /// untrusted (what is not a volume leaves the last one known).
    fn volume_setting_event(&mut self, channel: Handle) {
        let Some(watched) = self.volume_setting.as_mut() else { return };
        let text = match watched.event(channel) {
            taaj::settings::Event::Value(Some(text)) => Some(text),
            // None kept: the mixer's own start, as volumed leaves it.
            taaj::settings::Event::Value(None) => {
                self.volume = Some((100, false));
                None
            }
            taaj::settings::Event::Changed(text) => text.split_once('=').map(|(_, value)| String::from(value)),
            taaj::settings::Event::Gone | taaj::settings::Event::Nothing => None,
        };
        match text.as_deref().map(abi::audio::parse_kept_volume) {
            Some(Some(volume)) => self.volume = Some(volume),
            // Not a volume (volumed says so, and leaves the mixer): the
            // keys count from the mixer's start, so that they still work.
            Some(None) if self.volume.is_none() => self.volume = Some((100, false)),
            _ => {}
        }
    }

    /// The volume keys (K237): Mute, Volume Down and Volume Up, whatever
    /// window has the focus - the system's, as on every desktop. Each
    /// writes audio.volume, which `volumed` puts on the mixer: one place
    /// says what the volume is. Down and Up step by `VOLUME_STEP` and
    /// repeat while held; Up unmutes. True if `code` was one of them.
    fn volume_key(&mut self, code: u16, down: bool, repeat: bool) -> bool {
        if !matches!(code, KEY_MUTE | KEY_VOLUMEDOWN | KEY_VOLUMEUP) {
            return false;
        }
        if !down || (repeat && code == KEY_MUTE) {
            return true;
        }
        let Some((level, muted)) = self.volume else {
            println!("[display] volume key: the volume is not known yet (settingsd has not answered): ignored");
            return true;
        };
        let (level, muted) = match code {
            KEY_MUTE => (level, !muted),
            KEY_VOLUMEDOWN => (level.saturating_sub(VOLUME_STEP), muted),
            _ => (level.saturating_add(VOLUME_STEP).min(100), false),
        };
        let mut value = [0u8; 10];
        let text = format!("{}={}", abi::audio::KEPT_VOLUME, abi::audio::kept_volume(level, muted, &mut value));
        let set = self.volume_setting.as_ref().is_some_and(|watched| watched.set(&text));
        // Counted from only if settingsd took it: otherwise the mixer
        // still has the old volume, and so does the display.
        if set {
            self.volume = Some((level, muted));
        }
        println!("[display] volume key: {level}%{}{}", if muted { ", muted" } else { "" }, if set { "" } else { " (no settings service: not set)" });
        true
    }

    /// Something from settingsd for the screen-off time: kept, changed,
    /// none kept (the default), or refused as untrusted text - the time
    /// left as it is, and said.
    fn blank_setting_event(&mut self, channel: Handle) {
        let Some(watched) = self.blank_setting.as_mut() else { return };
        let name = gui::idle::SETTING;
        let read = match watched.event(channel) {
            taaj::settings::Event::Value(Some(text)) => Some((gui::idle::read(&text), text)),
            taaj::settings::Event::Value(None) => {
                println!("[display] the screen-off time: none kept - {} minutes", gui::idle::DEFAULT_MINUTES);
                None
            }
            taaj::settings::Event::Changed(text) => gui::idle::changed(&text).map(|read| (read, text)),
            taaj::settings::Event::Gone => {
                let gap = watched.retry_at().map_or(0, |at| at.saturating_sub(taaj::ticks()));
                println!("[display] the screen-off time: settingsd went - looking again in {} s", gap / abi::TICKS_PER_SECOND);
                None
            }
            taaj::settings::Event::Nothing => None,
        };
        match read {
            Some((Ok(off), _)) => {
                println!("[display] the screen-off time: {name} says {}", off.value());
                self.blank_lock = off.lock;
                self.set_blank(off.minutes, false);
            }
            Some((Err(why), text)) => println!("[display] the screen-off time: {text:?} refused ({why:?}): kept as it is"),
            None => {}
        }
    }

    /// Asks settingsd for the face of the system's own text as kept
    /// (ui-polish-1, `desktop.chrome-font`), and to be told when it
    /// changes: the answers come in the loop.
    fn ask_chrome(&mut self, names: Option<Handle>) {
        let settings = names.and_then(|names| taaj::services::Services::new(names).lookup("settings.change").ok());
        let Some(settings) = settings else {
            println!("[display] the system's text: no settings to keep its face in");
            return;
        };
        let name = look::CHROME_SETTING;
        let watched = taaj::settings::Watched::start(settings, name, name);
        if watched.reading() {
            println!("[display] the system's text: asked settingsd ({name})");
        }
        self.chrome_setting = Some(watched);
    }

    /// Asks settingsd for the optional programs installed in /bin
    /// (ui-polish-1, `gui::apps::INSTALLED_SETTING`), and to be told when
    /// the first shell writes them: the menu's optional entries and the
    /// desk's icons follow.
    fn ask_installed(&mut self, names: Option<Handle>) {
        let settings = names.and_then(|names| taaj::services::Services::new(names).lookup("settings.change").ok());
        let Some(settings) = settings else { return };
        let name = gui::apps::INSTALLED_SETTING;
        self.installed_setting = Some(taaj::settings::Watched::start(settings, name, name));
    }

    /// Asks settingsd for the language (K307), and to be told when it
    /// changes.
    fn ask_language(&mut self, names: Option<Handle>) {
        let settings = names.and_then(|names| taaj::services::Services::new(names).lookup("settings.change").ok());
        let Some(settings) = settings else { return };
        let name = taaj::intl::SETTING;
        self.language_setting = Some(taaj::settings::Watched::start(settings, name, name));
    }

    /// Something from settingsd for the language: switched to.
    fn language_setting_event(&mut self, channel: Handle) {
        let Some(watched) = self.language_setting.as_mut() else { return };
        let value = match watched.event(channel) {
            taaj::settings::Event::Value(value) => value.unwrap_or_default(),
            // The watch is of a prefix: `language-x=...` is not ours.
            taaj::settings::Event::Changed(text) => match text.strip_prefix("language=") {
                Some(value) => String::from(value),
                None => return,
            },
            taaj::settings::Event::Gone | taaj::settings::Event::Nothing => return,
        };
        self.set_language(value);
    }

    /// The display's words in the language `value` asks for: read from
    /// /system (the menu's patience, as its entries are read) unless read
    /// before; English for none. A /system that cannot be asked yet (the
    /// display starts before the packages service) is tried again when
    /// the menu's entries are (`language_pending`).
    fn set_language(&mut self, value: String) {
        if self.language_pending.as_ref() != Some(&value) {
            self.language_tries = 0;
        }
        // The value as intl takes it (checked names, `de_DE:de`): the
        // key of what was read, and all the log says of it - two values
        // asking for the same catalogues are one (the code review's
        // findings 5 and 6).
        let wanted = gui::intl::language::wanted(&value).join(":");
        let before = gui::intl::language();
        if wanted.is_empty() {
            self.language_pending = None;
            gui::intl::uninstall();
        } else if let Some(&(_, kept)) = self.languages.iter().find(|(v, _)| *v == wanted) {
            self.language_pending = None;
            gui::intl::install(kept);
        } else if self.languages.len() >= LANGUAGES_KEPT {
            self.language_pending = None;
            println!("[display] language {wanted}: {LANGUAGES_KEPT} languages read already - English until the display starts again");
            gui::intl::uninstall();
        } else {
            let names = taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err());
            let Some(packages) = names.and_then(|names| taaj::services::Services::new(names).lookup("packages").ok()) else {
                // Said once, tried again a while on (`tick`), as the
                // menu's entries are.
                if self.language_pending.as_deref().map(|v| gui::intl::language::wanted(v).join(":")) != Some(wanted.clone()) {
                    println!("[display] language {wanted}: no /system yet - read when it is");
                }
                self.language_pending = Some(value);
                self.language_retry_at = taaj::ticks() + MENU_FIRST_RETRY;
                return;
            };
            self.language_pending = None;
            // The menu's patience: the display's loop waits for it.
            let files = taaj::files::Files::with_patience(packages, MENU_PATIENCE);
            let loaded = taaj::intl::load_checked(&files, "display", &value, gui::intl::SYSTEM);
            let _ = taaj::close(packages);
            match loaded {
                Ok(Some(translations)) => {
                    let kept = gui::intl::keep(translations);
                    self.languages.push((wanted, kept));
                    gui::intl::install(kept);
                }
                Ok(None) => gui::intl::uninstall(),
                // A catalogue there but not read in the menu's patience
                // (a loaded machine): English for now, read again a
                // while on - 2 s, 5 times, then every 30 s - as the
                // menu's entries are (the second review's finding 1).
                Err(()) => {
                    gui::intl::uninstall();
                    self.language_tries += 1;
                    let wait = if self.language_tries <= 5 { MENU_FIRST_RETRY } else { MENU_RETRY };
                    self.language_pending = Some(value);
                    self.language_retry_at = taaj::ticks() + wait;
                }
            }
        }
        if gui::intl::language() != before {
            println!("[display] language: {}", gui::intl::language().unwrap_or("English"));
            self.translate_menu();
            // The desk's icons sorted again by the names shown.
            self.desk_items = desk_items(&self.menu, self.icons_by_name);
            let screen = self.desktop.screen();
            self.damage.add(screen);
        }
    }

    /// The menu's entries' search made for the names shown in the
    /// language now (`Entry::translate`).
    fn translate_menu(&mut self) {
        for entry in &mut self.menu {
            entry.translate();
        }
    }

    /// Something from settingsd for the installed programs: the menu
    /// made again with them, if they changed.
    fn installed_setting_event(&mut self, channel: Handle) {
        let Some(watched) = self.installed_setting.as_mut() else { return };
        let read = match watched.event(channel) {
            taaj::settings::Event::Value(Some(text)) => Some(gui::apps::read_installed(&text)),
            taaj::settings::Event::Changed(text) => gui::apps::installed_changed(&text),
            _ => None,
        };
        let Some(programs) = read.filter(|programs| *programs != self.installed) else { return };
        println!("[display] installed programs (from the shell): {}", if programs.is_empty() { String::from("none") } else { programs.join(", ") });
        self.installed = programs;
        // The menu made again from /system as last read - not read again,
        // and no rest between reads cut short - at most once a gap: any
        // holder of settings.change may write this (`Rebuilds`).
        if self.installed_rebuilds.changed(taaj::ticks()) {
            self.rebuild_menu();
        }
    }

    /// The menu made again from /system's entries as last read
    /// (`menu_source`), with the installed programs as they are now.
    fn rebuild_menu(&mut self) {
        let (packaged, programs) = self.menu_source.take().unwrap_or_default();
        self.build_menu(&packaged, &programs);
        self.menu_source = Some((packaged, programs));
    }

    /// Something from settingsd for the system's text's face: kept,
    /// changed, none kept (the bitmap font stays), or refused as
    /// untrusted text - left as it is, and said.
    fn chrome_setting_event(&mut self, channel: Handle) {
        let Some(watched) = self.chrome_setting.as_mut() else { return };
        let read = match watched.event(channel) {
            taaj::settings::Event::Value(Some(text)) => Some((look::read_face(&text), text)),
            taaj::settings::Event::Value(None) => None,
            taaj::settings::Event::Changed(text) => look::face_changed(&text).map(|read| (read, text)),
            taaj::settings::Event::Gone | taaj::settings::Event::Nothing => None,
        };
        match read {
            Some((Some(face), _)) => self.set_chrome_face(face),
            Some((None, text)) => println!("[display] the system's text: {text:?} refused (bitmap or truetype): kept as it is"),
            None => {}
        }
    }

    /// The system's own text in `face` (ui-polish-1): all of it drawn
    /// again.
    fn set_chrome_face(&mut self, face: look::Face) {
        if self.chrome.set_face(face) {
            println!("[display] the system's text: {}", face.value());
            let screen = self.desktop.screen();
            self.damage.add(screen);
        }
    }

    /// Asks settingsd for the theme as kept (theme-2), and to be told
    /// when it changes: the answers come in the loop.
    fn ask_theme(&mut self, names: Option<Handle>) {
        let settings = names.and_then(|names| taaj::services::Services::new(names).lookup("settings.change").ok());
        let Some(settings) = settings else {
            println!("[display] the theme: no settings to keep it in");
            return;
        };
        let name = gui::theme::SETTING;
        let watched = taaj::settings::Watched::start(settings, name, name);
        if watched.reading() {
            println!("[display] the theme: asked settingsd ({name})");
        }
        self.theme_setting = Some(watched);
    }

    /// Something from settingsd for the theme: kept, changed, none kept
    /// (the theme shown stays: dark, or the restart's session), or
    /// refused as untrusted text - the theme left as it is, and said.
    fn theme_setting_event(&mut self, channel: Handle) {
        let Some(watched) = self.theme_setting.as_mut() else { return };
        let name = gui::theme::SETTING;
        let read = match watched.event(channel) {
            taaj::settings::Event::Value(Some(text)) => Some((gui::theme::read(&text), text)),
            taaj::settings::Event::Value(None) => {
                println!("[display] the theme: none kept - {} stays", gui::theme::value(self.light));
                None
            }
            taaj::settings::Event::Changed(text) => gui::theme::changed(&text).map(|read| (read, text)),
            taaj::settings::Event::Gone => {
                let gap = watched.retry_at().map_or(0, |at| at.saturating_sub(taaj::ticks()));
                println!("[display] the theme: settingsd went - looking again in {} s", gap / abi::TICKS_PER_SECOND);
                None
            }
            taaj::settings::Event::Nothing => None,
        };
        match read {
            Some((Ok(light), _)) => {
                println!("[display] the theme: {name} says {}", gui::theme::value(light));
                self.set_light(light, false);
            }
            Some((Err(why), text)) => println!("[display] the theme: {text:?} refused ({why:?}): kept as it is"),
            None => {}
        }
    }

    /// Asks settingsd for subpixel text as kept (K231, m8-small-1), and
    /// to be told when it changes: the answers come in the loop.
    fn ask_subpixel(&mut self, names: Option<Handle>) {
        let settings = names.and_then(|names| taaj::services::Services::new(names).lookup("settings.change").ok());
        let Some(settings) = settings else {
            println!("[display] subpixel text: no settings to keep it in");
            return;
        };
        let name = gui::subpixel::SETTING;
        let watched = taaj::settings::Watched::start(settings, name, name);
        if watched.reading() {
            println!("[display] subpixel text: asked settingsd ({name})");
        }
        self.subpixel_setting = Some(watched);
    }

    /// Something from settingsd for subpixel text: kept, changed, none
    /// kept (grey stays), or refused as untrusted text - left as it is,
    /// and said.
    fn subpixel_setting_event(&mut self, channel: Handle) {
        let Some(watched) = self.subpixel_setting.as_mut() else { return };
        let name = gui::subpixel::SETTING;
        let read = match watched.event(channel) {
            taaj::settings::Event::Value(Some(text)) => Some((gui::subpixel::read(&text), text)),
            taaj::settings::Event::Value(None) => {
                println!("[display] subpixel text: none kept - {} stays", self.subpixel.value());
                None
            }
            taaj::settings::Event::Changed(text) => gui::subpixel::changed(&text).map(|read| (read, text)),
            taaj::settings::Event::Gone => {
                let gap = watched.retry_at().map_or(0, |at| at.saturating_sub(taaj::ticks()));
                println!("[display] subpixel text: settingsd went - looking again in {} s", gap / abi::TICKS_PER_SECOND);
                None
            }
            taaj::settings::Event::Nothing => None,
        };
        match read {
            Some((Ok(way), _)) => {
                println!("[display] subpixel text: {name} says {}", way.value());
                self.set_subpixel(way, false);
            }
            Some((Err(why), text)) => println!("[display] subpixel text: {text:?} refused ({why:?}): kept as it is"),
            None => {}
        }
    }

    /// Text drawn in grey or for an LCD's stripes (K231, m8-small-1):
    /// the notices' here, and every window's program told. Kept in
    /// settingsd when a window or the shell asked (`keep`), as the
    /// theme is - before the early return, for the same reason.
    fn set_subpixel(&mut self, way: gui::subpixel::Subpixel, keep: bool) {
        if keep {
            if let Some(watched) = self.subpixel_setting.as_mut() {
                watched.forget_read();
                if !watched.set(&format!("{}={}", gui::subpixel::SETTING, way.value())) {
                    println!("[display] subpixel text: settingsd did not take it - not kept");
                }
            }
        }
        if self.subpixel == way {
            return;
        }
        self.subpixel = way;
        if let Some(glyphs) = self.glyphs.as_mut() {
            glyphs.set_render(way.render(glyphs.render()));
        }
        let mut told = 0;
        for client in self.clients.iter().flatten() {
            client.send(Event::Subpixel(way));
            told += 1;
        }
        println!("[display] subpixel text {} - told to {told} windows", way.value());
        let screen = self.desktop.screen();
        self.damage.add(screen);
    }

    /// Asks settingsd for sticky, slow, bounce and mouse keys as kept
    /// (K127, k127-settings-1), and to be told when they change: the
    /// answers come in the loop.
    fn ask_access(&mut self, names: Option<Handle>) {
        let settings = names.and_then(|names| taaj::services::Services::new(names).lookup("settings.change").ok());
        let Some(settings) = settings else {
            println!("[display] keyboard access: no settings to keep it in");
            return;
        };
        let name = input::access_kept::SETTING;
        let watched = taaj::settings::Watched::start(settings, name, name);
        if watched.reading() {
            println!("[display] keyboard access: asked settingsd ({name})");
        }
        self.access_setting = Some(watched);
    }

    /// Something from settingsd for keyboard access: kept, changed, none
    /// kept (all four stay as they are: off at a start), or refused as
    /// untrusted text - left as they are, and said. Applied without being
    /// written back: only the user's own change is kept (`keep_access`).
    fn access_setting_event(&mut self, channel: Handle) {
        let Some(watched) = self.access_setting.as_mut() else { return };
        let name = input::access_kept::SETTING;
        let read = match watched.event(channel) {
            taaj::settings::Event::Value(Some(text)) => Some((input::access_kept::read(&text), text)),
            taaj::settings::Event::Value(None) => {
                println!("[display] keyboard access: none kept");
                None
            }
            // The display's own write told back: applied already.
            taaj::settings::Event::Changed(text) if text.split_once('=').is_some_and(|(n, v)| n == name && self.access_echoes.echo(v)) => None,
            taaj::settings::Event::Changed(text) => input::access_kept::changed(&text).map(|read| (read, text)),
            taaj::settings::Event::Gone => {
                let gap = watched.retry_at().map_or(0, |at| at.saturating_sub(taaj::ticks()));
                println!("[display] keyboard access: settingsd went - looking again in {} s", gap / abi::TICKS_PER_SECOND);
                None
            }
            taaj::settings::Event::Nothing => None,
        };
        match read {
            Some((Ok(kept), _)) => {
                println!("[display] keyboard access: {name} says {}", kept.describe());
                self.set_sticky(kept.sticky);
                self.set_slow(input::access_kept::Kept::ticks(kept.slow_ms, abi::TICKS_PER_SECOND));
                self.set_bounce(input::access_kept::Kept::ticks(kept.bounce_ms, abi::TICKS_PER_SECOND));
                // A button mouse keys held, let go by turning it off, is
                // flushed by the loop's `mouse_keys_tick`.
                self.set_mouse_keys(kept.mouse_keys);
                self.set_mouse_keys_speed(kept.mouse_speed_level());
            }
            Some((Err(why), text)) => println!("[display] keyboard access: {text:?} refused ({why:?}): kept as it is"),
            None => {}
        }
    }

    /// Sticky, slow, bounce and mouse keys as they are now, kept in
    /// settingsd (K127, k127-settings-1) - called when the user changed
    /// one: from the shell or a window (`abi::display::STICKY_KEYS` and
    /// the rest), or by the keyboard's own shortcuts. Not when settingsd
    /// said it. The user's choice wins over a read still on its way.
    fn keep_access(&mut self) {
        let kept = input::access_kept::Kept::from_state(self.access.sticky(), self.access.slow(), self.access.bounce(), self.mouse_keys.on(), abi::TICKS_PER_SECOND).with_mouse_speed(self.mouse_keys.speed());
        let Some(watched) = self.access_setting.as_mut() else { return };
        watched.forget_read();
        let value = kept.value();
        if watched.set(&format!("{}={value}", input::access_kept::SETTING)) {
            self.access_echoes.wrote(value);
        } else {
            println!("[display] keyboard access: settingsd did not take it - not kept");
        }
    }

    /// Something from settingsd on `channel`: the read's answer, read
    /// untrusted (none kept: animations; not on or off: motion stays
    /// off), a watched change read the same way, or settingsd gone.
    fn setting_event(&mut self, channel: Handle) {
        let Some(watched) = self.reduce_setting.as_mut() else { return };
        let name = animation::REDUCE_MOTION_SETTING;
        match watched.event(channel) {
            taaj::settings::Event::Value(Some(text)) => match animation::read_reduce_motion(&text) {
                Ok(on) => self.set_reduce_motion(on, false),
                Err(_) => {
                    println!("[display] reduce motion: {name}={text:?} refused (not on or off): no animations");
                    self.set_reduce_motion(true, false);
                }
            },
            taaj::settings::Event::Value(None) => self.set_reduce_motion(false, false),
            taaj::settings::Event::Changed(text) => match animation::changed_reduce_motion(&text) {
                Some(Ok(on)) if on != self.reduce_motion => self.set_reduce_motion(on, false),
                Some(Ok(_)) | None => {}
                Some(Err(_)) => {
                    println!("[display] reduce motion: {text:?} refused (not on or off): no animations");
                    self.set_reduce_motion(true, false);
                }
            },
            // Watched again later, the value read back: what it said
            // last stays meanwhile.
            taaj::settings::Event::Gone => {
                let gap = watched.retry_at().map_or(0, |at| at.saturating_sub(taaj::ticks()));
                println!("[display] reduce motion: settingsd went - looking again in {} s", gap / abi::TICKS_PER_SECOND);
            }
            taaj::settings::Event::Nothing => {}
        }
    }

    /// settingsd looked for again, when due: watched again, and the value
    /// read back (its answer an event).
    fn setting_retry(&mut self, now: u64) {
        if let Some(watched) = self.volume_setting.as_mut() {
            watched.retry(now);
        }
        if let Some(watched) = self.blank_setting.as_mut() {
            if watched.retry(now) {
                println!("[display] the screen-off time: settingsd asked again ({} watched, read back)", gui::idle::SETTING);
            }
        }
        if let Some(watched) = self.theme_setting.as_mut() {
            if watched.retry(now) {
                println!("[display] the theme: settingsd asked again ({} watched, read back)", gui::theme::SETTING);
            }
        }
        if let Some(watched) = self.accent_setting.as_mut() {
            if watched.retry(now) {
                println!("[display] the accent: settingsd asked again ({} watched, read back)", gui::accent::SETTING);
            }
        }
        if let Some(watched) = self.themes_setting.as_mut() {
            if watched.retry(now) {
                println!("[display] the themes: settingsd asked again ({} watched, read back)", gui::cursor::SETTING);
            }
        }
        if let Some(watched) = self.transparency_setting.as_mut() {
            if watched.retry(now) {
                println!("[display] transparency: settingsd asked again ({} watched, read back)", gui::blur::SETTING);
            }
        }
        if let Some(watched) = self.shape_setting.as_mut() {
            if watched.retry(now) {
                println!("[display] the shape: settingsd asked again ({} watched, read back)", look::SHAPE_SETTING);
            }
        }
        if let Some(watched) = self.limit_setting.as_mut() {
            watched.retry(now);
        }
        if let Some(watched) = self.access_setting.as_mut() {
            if watched.retry(now) {
                println!("[display] keyboard access: settingsd asked again ({} watched, read back)", input::access_kept::SETTING);
            }
        }
        if let Some(watched) = self.subpixel_setting.as_mut() {
            if watched.retry(now) {
                println!("[display] subpixel text: settingsd asked again ({} watched, read back)", gui::subpixel::SETTING);
            }
        }
        if let Some(watched) = self.chrome_setting.as_mut() {
            watched.retry(now);
        }
        if let Some(watched) = self.desk_setting.as_mut() {
            watched.retry(now);
        }
        if let Some(watched) = self.installed_setting.as_mut() {
            watched.retry(now);
        }
        if let Some(watched) = self.language_setting.as_mut() {
            watched.retry(now);
        }
        // A language whose catalogues /system could not give yet.
        if self.language_pending.is_some() && now >= self.language_retry_at {
            if let Some(value) = self.language_pending.clone() {
                self.set_language(value);
            }
        }
        // A rebuild for desktop.installed held back, at its gap's end.
        if self.installed_rebuilds.tick(now) {
            self.rebuild_menu();
        }
        // /system's entries, until read once (ui-polish-1): the desk's
        // icons for what is installed.
        if !self.menu_read && now >= self.menu_rest_until {
            self.read_menu();
        }
        let Some(watched) = self.reduce_setting.as_mut() else { return };
        if watched.retry(now) {
            println!("[display] reduce motion: settingsd asked again ({} watched, read back)", animation::REDUCE_MOTION_SETTING);
        }
    }

    /// The next tick something is due (`tick`): a notification's end, or
    /// the next minute.
    fn next_due(&self) -> u64 {
        let now = taaj::ticks();
        let into_minute = taaj::realtime_ns() % 60_000_000_000;
        let to_minute = (60_000_000_000 - into_minute) / 10_000_000 + 1;
        let notice = self.notices.iter().map(|(_, until)| *until).min().unwrap_or(u64::MAX);
        let blank = self.blanker.due().unwrap_or(u64::MAX);
        // The lock's (k125-lock-1): the end of a wait after a wrong guess
        // (its line goes), and the log-in's answer given up on - in ms,
        // made ticks.
        let ms = now_ms();
        let to_ticks = |at: u64| now + at.saturating_sub(ms).div_ceil(1000 / abi::TICKS_PER_SECOND);
        let lock = self.trusted.waiting(ms).map(|left| to_ticks(ms + left)).unwrap_or(u64::MAX).min(self.trusted.check_due().map_or(u64::MAX, to_ticks));
        notice.min(now + to_minute).min(blank).min(lock)
    }

    /// The screen off (K244): black, drawn over everything - all a
    /// firmware's framebuffer can do - and a virtio GPU's scanout turned
    /// off (its driver: `gpu`), which a real screen sees as no signal
    /// and sleeps on. Nothing is drawn while it is off (the main loop);
    /// windows go on drawing into their own pixels.
    fn blank(&mut self) {
        // Locked first (lock-blank-1, K244), if the setting asks and a
        // passphrase is chosen: the screen that comes back on is the
        // lock's, and the first key only wakes it (the blanker swallows
        // it), never types into the passphrase.
        if self.blank_lock {
            if self.trusted.can_lock() {
                let outcome = self.lock_kept_first(Trusted::lock_if_chosen);
                self.trusted_said(outcome);
            } else {
                println!("[display] the screen goes off unlocked: no passphrase chosen yet (Ctrl+Alt+L chooses one)");
            }
        }
        let (width, height) = (self.screen.fb.width, self.screen.fb.height);
        self.screen.surface().fill(Rect::new(0, 0, width, height), 0);
        self.screen.touch(Rect::new(0, 0, width, height));
        self.screen.flush();
        self.screen.power(false);
        println!("[display] the screen is off: nothing typed or moved for {} s", self.blanker.after().unwrap_or(0) / abi::TICKS_PER_SECOND);
    }

    /// The screen on again: all of it drawn, by the main loop.
    fn wake(&mut self) {
        self.screen.power(true);
        let screen = self.desktop.screen();
        self.damage.add(screen);
        println!("[display] the screen is on again");
    }

    /// How long without input before the screen goes off, in minutes:
    /// 0 never, at most gui::idle::MOST_MINUTES (K244). Counted from now.
    /// Kept in settingsd when a window asked (`keep`), not when settingsd
    /// said it.
    fn set_blank(&mut self, minutes: u8, keep: bool) {
        let minutes = minutes.min(gui::idle::MOST_MINUTES);
        if keep {
            if let Some(watched) = self.blank_setting.as_mut() {
                // The user's choice wins over a read still on its way.
                watched.forget_read();
                // The lock word kept as it is (lock-blank-1): `display
                // blank N` changes only the minutes.
                let off = gui::idle::Off { minutes, lock: self.blank_lock };
                if !watched.set(&format!("{}={}", gui::idle::SETTING, off.value())) {
                    println!("[display] the screen-off time: settingsd did not take it - not kept");
                }
            }
        }
        self.blanker.set(gui::idle::ticks(minutes, abi::TICKS_PER_SECOND), taaj::ticks());
        if minutes == 0 {
            println!("[display] the screen never goes off by itself");
        } else {
            println!("[display] the screen goes off after {minutes} minute{} without a key or the pointer", if minutes == 1 { "" } else { "s" });
        }
    }

    /// `display contrast` (K127): the frames, the panel and the menu in
    /// black, white and yellow, or as they were.
    fn set_light(&mut self, on: bool, keep: bool) {
        // The light theme (K231, desktop-4): the frames, the panel, the
        // menu and the desktop in pale colours - high contrast, if on,
        // still wins - and every window's program told, as for high
        // contrast: their content follows. From the settings window or
        // the shell (abi::display::THEME).
        //
        // Kept in settingsd (theme-2) when a window asked (`keep`), not
        // when settingsd or the restart's session said it. Before the
        // early return: a choice equal to the theme shown must still win
        // over a read on its way, which may say otherwise.
        if keep {
            if let Some(watched) = self.theme_setting.as_mut() {
                watched.forget_read();
                if !watched.set(&format!("{}={}", gui::theme::SETTING, gui::theme::value(on))) {
                    println!("[display] the theme: settingsd did not take it - not kept");
                }
            }
        }
        if self.light == on {
            return;
        }
        self.light = on;
        self.keep_session();
        self.theme = Theme::chosen(self.format, self.contrast, on);
        self.accented = Theme::chosen_accented(self.format, self.contrast, on, self.accent);
        self.backdrop.light = on;
        self.backdrop.make_wallpaper();
        self.band_colours();
        println!("[display] light theme {}", if on { "on" } else { "off" });
        let mut told = 0;
        for client in self.clients.iter().flatten() {
            client.send(Event::Light(on));
            told += 1;
        }
        println!("[display] light theme told to {told} windows");
        let screen = self.desktop.screen();
        self.damage.add(screen);
    }

    fn set_contrast(&mut self, on: bool) {
        self.contrast = on;
        self.keep_session();
        let format = self.format;
        self.theme = Theme::chosen(format, on, self.light);
        self.accented = Theme::chosen_accented(format, on, self.light, self.accent);
        self.backdrop.navy = if on { format.pixel(0, 0, 0) } else { format.pixel(0x10, 0x18, 0x30) };
        self.backdrop.contrast = on;
        self.band_colours();
        if on {
            self.stop_animations();
        }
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

    /// The accent colour (look-1, `gui::accent`): the frames, the panel
    /// and the menus drawn in it - not the system's own screens, which
    /// keep `theme` - and every window's program told, as for the light
    /// theme. High contrast, when on, still wins (`chosen_accented`).
    /// Kept in settingsd when a window or the shell asked (`keep`), not
    /// when settingsd said it - as `set_light`, before the early return.
    fn set_accent(&mut self, rgb: u32, keep: bool) {
        let rgb = rgb & 0x00FF_FFFF;
        let value = gui::accent::value(rgb);
        let value = core::str::from_utf8(&value).unwrap_or("?");
        if keep {
            if let Some(watched) = self.accent_setting.as_mut() {
                watched.forget_read();
                if !watched.set(&format!("{}={value}", gui::accent::SETTING)) {
                    println!("[display] the accent: settingsd did not take it - not kept");
                }
            }
        }
        if self.accent == rgb {
            return;
        }
        self.accent = rgb;
        self.accented = Theme::chosen_accented(self.format, self.contrast, self.light, rgb);
        let mut told = 0;
        for client in self.clients.iter().flatten() {
            client.send(Event::Accent(rgb));
            told += 1;
        }
        println!("[display] accent {value} ({}), told to {told} windows", gui::accent::name(rgb).unwrap_or("custom"));
        let screen = self.desktop.screen();
        self.damage.add(screen);
    }

    /// Asks settingsd for the accent as kept (look-1), and to be told
    /// when it changes - as `ask_theme`.
    fn ask_accent(&mut self, names: Option<Handle>) {
        let settings = names.and_then(|names| taaj::services::Services::new(names).lookup("settings.change").ok());
        let Some(settings) = settings else {
            println!("[display] the accent: no settings to keep it in");
            return;
        };
        let name = gui::accent::SETTING;
        let watched = taaj::settings::Watched::start(settings, name, name);
        if watched.reading() {
            println!("[display] the accent: asked settingsd ({name})");
        }
        self.accent_setting = Some(watched);
    }

    /// Something from settingsd for the accent: kept, changed (Settings'
    /// Appearance page writes it), none kept (amber stays), or refused as
    /// untrusted text - the accent left as it is, and said.
    fn accent_setting_event(&mut self, channel: Handle) {
        let Some(watched) = self.accent_setting.as_mut() else { return };
        let read = match watched.event(channel) {
            taaj::settings::Event::Value(Some(text)) => Some((gui::accent::read(&text), text)),
            taaj::settings::Event::Value(None) => None,
            taaj::settings::Event::Changed(text) => gui::accent::changed(&text).map(|read| (read, text)),
            taaj::settings::Event::Gone => {
                println!("[display] the accent: settingsd went - looking again");
                None
            }
            taaj::settings::Event::Nothing => None,
        };
        match read {
            Some((Ok(rgb), _)) => self.set_accent(rgb, false),
            Some((Err(why), text)) => println!("[display] the accent: {text:?} refused ({why:?}): kept as it is"),
            None => {}
        }
    }

    /// The cursor's theme and size and the icons' theme (look-2,
    /// `docs/design/look.md` §6): the cursor drawn anew at the next batch
    /// (`update_cursor`), the icons drawn again in their theme. Kept in
    /// settingsd when the user asked (`keep`), as the accent.
    fn set_themes(&mut self, themes: gui::cursor::Themes, keep: bool) {
        if keep {
            if let Some(watched) = self.themes_setting.as_mut() {
                watched.forget_read();
                if !watched.set(&format!("{}={}", gui::cursor::SETTING, themes.write())) {
                    println!("[display] the themes: settingsd did not take them - not kept");
                }
            }
        }
        if self.themes == themes {
            return;
        }
        let icons = self.themes.icons != themes.icons;
        self.themes = themes;
        println!("[display] themes: the cursor {} at size {}; the icons {}", themes.cursor.name(), themes.size, themes.icons.name());
        if icons {
            // The old theme's icons are not drawn again.
            self.icons.let_go();
            let screen = self.desktop.screen();
            self.damage.add(screen);
        }
    }

    /// Asks settingsd for the themes as kept (look-2) - as `ask_accent`.
    fn ask_themes(&mut self, names: Option<Handle>) {
        let settings = names.and_then(|names| taaj::services::Services::new(names).lookup("settings.change").ok());
        let Some(settings) = settings else {
            println!("[display] the themes: no settings to keep them in");
            return;
        };
        let name = gui::cursor::SETTING;
        let watched = taaj::settings::Watched::start(settings, name, name);
        if watched.reading() {
            println!("[display] the themes: asked settingsd ({name})");
        }
        self.themes_setting = Some(watched);
    }

    /// Something from settingsd for the themes: read strictly as
    /// untrusted text (`Themes::parse`) - refused whole, what shows is
    /// kept, and said.
    fn themes_setting_event(&mut self, channel: Handle) {
        let Some(watched) = self.themes_setting.as_mut() else { return };
        let text = match watched.event(channel) {
            taaj::settings::Event::Value(Some(text)) => text,
            taaj::settings::Event::Changed(text) => match text.split_once('=') {
                Some((name, value)) if name == gui::cursor::SETTING => String::from(value),
                _ => return,
            },
            taaj::settings::Event::Gone => {
                println!("[display] the themes: settingsd went - looking again");
                return;
            }
            _ => return,
        };
        match gui::cursor::Themes::parse(&text) {
            Some(themes) => self.set_themes(themes, false),
            None => println!("[display] the themes: {text:?} refused: kept as they are"),
        }
    }

    /// The icons' theme drawn (look-2): `mono` in high contrast,
    /// whatever is chosen.
    fn icon_theme(&self) -> look::IconTheme {
        if self.contrast { look::IconTheme::Mono } else { self.themes.icons }
    }

    /// The cursor as it should be now (look-2): its shape from what is
    /// under the pointer (`Desktop::cursor`) or a start waited for, its
    /// look - high contrast's whatever is chosen, the trusted screens'
    /// own, else the theme - and the size chosen (for the user's eyes:
    /// the trusted screens' too). True if that changed: the batch then
    /// draws it again. Its four shapes drawn ahead when the look or size
    /// changes.
    fn update_cursor(&mut self, x: i32, y: i32) -> bool {
        let now = taaj::ticks();
        self.busy.retain(|&until| until > now);
        let trusted = self.trusted.active() || self.trusted.locked();
        let shape = match self.desktop.cursor(x, y) {
            _ if trusted => CursorShape::Arrow,
            CursorShape::Arrow if !self.busy.is_empty() => CursorShape::Busy,
            shape => shape,
        };
        let look = if self.contrast {
            Look::Contrast
        } else if trusted {
            Look::Theme(gui::cursor::Theme::TheTaaJ)
        } else {
            Look::Theme(self.themes.cursor)
        };
        let cursor = (shape, look, self.themes.size);
        if self.screen.cursor == cursor {
            return false;
        }
        let (_, was_look, was_size) = self.screen.cursor;
        self.screen.cursor = cursor;
        if (was_look, was_size) != (look, cursor.2) {
            let scale = self.screen.layout.monitors().first().map_or(1, |m| m.scale) * self.zoom.max(1);
            self.screen.cursors.prepare(look, gui::cursor::side(cursor.2, scale));
        }
        true
    }

    /// Transparency on or off (look-1, `gui::blur`): the panel's and the
    /// start menu's glass, and windows' own opacity, everywhere drawn
    /// (`compose_with`, `present_sharp`, `gpu_opacity` - `solid`). Kept
    /// when the user asked (`keep`), as the accent.
    fn set_transparency(&mut self, on: bool, keep: bool) {
        if keep {
            if let Some(watched) = self.transparency_setting.as_mut() {
                watched.forget_read();
                if !watched.set(&format!("{}={}", gui::blur::SETTING, if on { "on" } else { "off" })) {
                    println!("[display] transparency: settingsd did not take it - not kept");
                }
            }
        }
        if self.transparency == on {
            return;
        }
        self.transparency = on;
        self.band_colours();
        println!("[display] transparency {}{}", if on { "on" } else { "off" }, if on && self.contrast { " (high contrast keeps it off)" } else { "" });
        let screen = self.desktop.screen();
        self.damage.add(screen);
    }

    /// Asks settingsd for transparency as kept, and to be told when it
    /// changes - as `ask_accent`.
    fn ask_transparency(&mut self, names: Option<Handle>) {
        let settings = names.and_then(|names| taaj::services::Services::new(names).lookup("settings.change").ok());
        let Some(settings) = settings else {
            println!("[display] transparency: no settings to keep it in");
            return;
        };
        let name = gui::blur::SETTING;
        let watched = taaj::settings::Watched::start(settings, name, name);
        if watched.reading() {
            println!("[display] transparency: asked settingsd ({name})");
        }
        self.transparency_setting = Some(watched);
    }

    /// Something from settingsd for transparency: kept, changed (Settings'
    /// Appearance page asks the display, which writes it), none kept (on
    /// stays), or refused - left as it is, and said.
    fn transparency_setting_event(&mut self, channel: Handle) {
        let Some(watched) = self.transparency_setting.as_mut() else { return };
        let read = match watched.event(channel) {
            taaj::settings::Event::Value(Some(text)) => Some((gui::blur::read(&text), text)),
            taaj::settings::Event::Changed(text) => gui::blur::changed(&text).map(|read| (read, text)),
            taaj::settings::Event::Gone => {
                println!("[display] transparency: settingsd went - looking again");
                None
            }
            taaj::settings::Event::Value(None) | taaj::settings::Event::Nothing => None,
        };
        match read {
            Some((Ok(on), _)) => self.set_transparency(on, false),
            Some((Err(why), text)) => println!("[display] transparency: {text:?} refused ({why:?}): kept as it is"),
            None => {}
        }
    }

    /// The corners' radius and the shadows' strength (look-1's packs):
    /// every window drawn again. Kept when the user asked (`keep`).
    fn set_shape(&mut self, shape: (u8, u8), keep: bool) {
        if keep {
            if let Some(watched) = self.shape_setting.as_mut() {
                watched.forget_read();
                if !watched.set(&format!("{}={}", look::SHAPE_SETTING, look::shape_value(shape))) {
                    println!("[display] the shape: settingsd did not take it - not kept");
                }
            }
        }
        if self.shape == shape {
            return;
        }
        self.shape = shape;
        println!("[display] the shape: corners {} shadow {}", shape.0, shape.1);
        let screen = self.desktop.screen();
        self.damage.add(screen);
    }

    /// Asks settingsd for the shape as kept - as `ask_accent`.
    fn ask_shape(&mut self, names: Option<Handle>) {
        let settings = names.and_then(|names| taaj::services::Services::new(names).lookup("settings.change").ok());
        let Some(settings) = settings else {
            println!("[display] the shape: no settings to keep it in");
            return;
        };
        let name = look::SHAPE_SETTING;
        let watched = taaj::settings::Watched::start(settings, name, name);
        if watched.reading() {
            println!("[display] the shape: asked settingsd ({name})");
        }
        self.shape_setting = Some(watched);
    }

    /// Something from settingsd for the shape: kept or changed (a pack
    /// loaded writes it), or refused - left as it is, and said.
    fn shape_setting_event(&mut self, channel: Handle) {
        let Some(watched) = self.shape_setting.as_mut() else { return };
        let read = match watched.event(channel) {
            taaj::settings::Event::Value(Some(text)) => Some((look::read_shape(&text), text)),
            taaj::settings::Event::Changed(text) => look::changed_shape(&text).map(|read| (read, text)),
            taaj::settings::Event::Gone => {
                println!("[display] the shape: settingsd went - looking again");
                None
            }
            taaj::settings::Event::Value(None) | taaj::settings::Event::Nothing => None,
        };
        match read {
            Some((Some(shape), _)) => self.set_shape(shape, false),
            Some((None, text)) => println!("[display] the shape: {text:?} refused: kept as it is"),
            None => {}
        }
    }

    /// Whether windows are drawn solid whatever their opacity (look-1):
    /// high contrast, or transparency off.
    fn solid(&self) -> bool {
        self.contrast || !self.transparency
    }

    /// The menu's looks given back (look-2): memory runs low.
    fn let_looks_go(&mut self) {
        let bytes = self.blur_pool.bytes() + self.menu_glass.bytes() + self.fade_kept.iter().map(FadeKept::bytes).sum::<usize>();
        self.blur_pool = gui::blur::Pool::default();
        self.menu_glass = gui::blur::Glass::default();
        self.fade_kept = Default::default();
        if bytes > 0 {
            println!("[display] memory runs low: the menu's looks ({} KiB) given back", bytes >> 10);
        }
    }

    /// The pressure signal to wait on (batch2-gui-fix-1): while the desk's
    /// pixels or the menu's glass or blur buffers are kept - those are
    /// made only while the desk is (`menu_frosted`), so after the signal
    /// nothing is kept and the wait stops, as `Backdrop::pressure_wait`
    /// says it must.
    fn pressure_wait(&self) -> Option<Handle> {
        let looks = self.blur_pool.bytes() > 0 || self.menu_glass.bytes() > 0;
        self.backdrop.pressure_wait().or(self.backdrop.pressure.filter(|_| looks))
    }

    /// After a frame: what `fading` kept for a part no longer fading is
    /// forgotten - what it drew may be stale by the next fade (the
    /// menu's programs, the theme) - but its buffers kept for the next
    /// (look-2), unless the desk's pixels are let go (memory low).
    fn fades_ended(&mut self) {
        for (kept, what) in self.fade_kept.iter_mut().zip([Faded::Menu, Faded::Notices]) {
            if !self.animations.is_fading(what) {
                kept.key = None;
                if kept.bytes() > 0 {
                    *kept = FadeKept::default();
                }
            }
        }
        // The menu closed and still: the blur's buffers, and what a
        // deferred frame kept, given back - only the glass is kept while
        // it is closed (the hibernation test's snapshot found too little
        // memory with all of them kept).
        if !self.desktop.menu_open() && !self.animations.is_fading(Faded::Menu) {
            if self.blur_pool.bytes() > 0 {
                self.blur_pool = gui::blur::Pool::default();
            }
            self.menu_glass.let_pending_go();
        }
    }

    /// The start menu's glass made ahead (look-2), as macOS and Windows
    /// prepare a menu before it is shown: while the menu is closed, the
    /// back buffer where it opens is what its blur is made of, so once
    /// the display is idle the glass is made of it (`Glass::make`) - the
    /// glass only: the blur's buffers given back after. Opening the menu
    /// then blurs nothing, unless something there changed since; the
    /// glass is laid only over exactly what it was made of.
    ///
    /// Only when due (half a second after the last change there), with
    /// nothing to draw, nothing moving, the menu closed and frosted, and
    /// no system screen or window covering the screen, nor the screen
    /// off; nothing is drawn.
    fn prepare_menu(&mut self) {
        if self.menu_prep_at.is_none_or(|at| taaj::ticks() < at) {
            return;
        }
        // Drawn at the next tick: looked at again after.
        if !self.damage.is_empty() || !self.animations.is_empty() {
            return;
        }
        // Not now, and maybe not for long (the lock, a window covering
        // the screen, the screen off): not due again until the screen
        // under the menu is drawn again, as it is when those end - a
        // time kept due would wake the display at every tick.
        self.menu_prep_at = None;
        if self.trusted.active() || self.fullscreen.is_some() || self.blanker.blank() {
            return;
        }
        // Open (its own pixels are in the back buffer there), or no rows
        // yet (it cannot open): nothing to make.
        if self.desktop.menu_open() || self.desktop.menu_rows() == 0 {
            return;
        }
        // Solid now (a window the GPU draws, transparency off): no glass.
        if !self.menu_frosted() {
            self.menu_glass = gui::blur::Glass::default();
            self.blur_pool = gui::blur::Pool::default();
            return;
        }
        self.menu_looks(false);
    }

    /// The menu's glass made of what an animation's frame laid it over
    /// stale (`gui::blur::Glass::settle`), after that frame: the menu
    /// drawn again with it, if it is still open there.
    fn settle_menu_glass(&mut self) {
        // Made or not (no memory), the menu drawn again: not deferred then,
        // its glass is made there, or it is frosted or filled as without.
        if let Some(place) = self.menu_glass.settle(&self.format, &mut self.blur_pool) {
            // What the fade kept was drawn with the stale glass.
            self.fade_kept[0].key = None;
            if self.desktop.menu_open() && self.desktop.menu_area() == place {
                self.damage.add(place);
            }
        }
    }

    /// What the menu's first frame would otherwise make (look-2), made
    /// now: the rows' icons, and - if the menu is frosted - its glass,
    /// of the back buffer where the menu opens, if the kept one is not
    /// of what is there; on the `press` that opens it the fades' buffers
    /// too. Made ahead (`prepare_menu`, not the press), the blur's
    /// buffers are given back after: only the glass is kept while the
    /// menu is closed.
    fn menu_looks(&mut self, press: bool) {
        let menu = self.desktop.menu_area();
        let started = taaj::monotonic_ns();
        // The menu's fade's buffers - none with animations off (reduce
        // motion, high contrast). (A notification's are asked in its
        // fade's first frame, as look-1 did: a few KiB.)
        let count = menu.width as usize * menu.height as usize;
        if press && self.animating() {
            let kept = &mut self.fade_kept[0];
            if !(FadeKept::room(&mut kept.under, count) && FadeKept::room(&mut kept.drawn, count)) {
                *kept = FadeKept::default();
            }
        }
        // Its rows' icons drawn (`look::Icons` keeps them): the first
        // opening after a start drew two dozen, ~1.7 ms in its frame.
        let rows = self.desktop.menu_rows().min(self.menu.len());
        let icon_theme = self.icon_theme();
        for entry in &self.menu[..rows] {
            self.icons.get_in(entry_icon(entry), look::MENU_ICON, icon_theme);
        }
        if !self.menu_frosted() {
            return;
        }
        // What a deferred frame keeps of what lies under the menu: asked
        // now, not in that frame.
        if press && self.animating() {
            self.menu_glass.reserve_pending(count);
        }
        let Server { back, menu_glass, blur_pool, accented, glass, format, .. } = self;
        let back = back.image();
        if menu_glass.fits(&back, menu, menu, accented.menu, glass.1) {
            return;
        }
        let made = menu_glass.make(&back, menu, menu, accented.menu, glass.1, format, blur_pool);
        if !press {
            self.blur_pool = gui::blur::Pool::default();
        }
        if !self.menu_prepared {
            self.menu_prepared = true;
            println!("[display] the start menu's glass made ahead: {}x{} in {} us{}", menu.width, menu.height, taaj::monotonic_ns().saturating_sub(started) / 1000, if made { "" } else { " - no memory for it" });
        }
    }

    /// Whether the start menu is frosted (look-1): transparency on, not
    /// high contrast, a format of bytes - and no window composed by the
    /// GPU, whose pixels the back buffer has a hole for (the menu is
    /// then solid, as the design says; the menu's blur is taken from
    /// the back buffer).
    ///
    /// Solid too while the desk's pixels are let go (memory runs low,
    /// `Backdrop::let_desk_go`): a frosted menu takes ~3 MiB of buffers
    /// (`blur_pool`, `menu_glass`), given back then and not taken again
    /// until the desk is made again.
    fn menu_frosted(&self) -> bool {
        !self.solid() && self.format.bytes() && self.backdrop.desk.is_some() && !self.clients.iter().flatten().any(|client| matches!(client.gpu, OnGpu::Yes { .. } | OnGpu::Memory { .. }))
    }

    /// `display zoom N` (K127): the desktop round the pointer, N times
    /// bigger - 1 is no magnifier. The arrow as big, up to the most an
    /// arrow is drawn.
    /// The desktop on `count` of the GPU's outputs, side by side (K232):
    /// those it has now at their sizes, the others at 1024x768 - an
    /// output the host shows nothing on yet, which it shows once given
    /// a picture, as a monitor turned on under Linux with `xrandr
    /// --auto`. The GPU's driver lays its screen out again in the same
    /// memory; here the framebuffer, the desktop and the pixels behind
    /// it take the new size, the window manager is told it again, and
    /// everything is drawn.
    fn set_monitors(&mut self, count: usize, sizes: Option<&[(u32, u32)]>, mouse: &mut Mouse) {
        /// An output's size with no monitor's own to go by.
        const ADDED: (u32, u32) = (1024, 768);
        let Some(gpu) = self.screen.gpu else {
            println!("[display] monitors: this screen is the firmware's, not a GPU's - one monitor");
            return;
        };
        let now = self.screen.layout;
        let mut screens = [(0u32, 0u32, 0u32, 0u32); gui::screen::MONITORS_MAX];
        let (mut width, mut height) = (0u32, 0u32);
        for (n, screen) in screens.iter_mut().enumerate().take(count) {
            // The driver's sizes, when it told them (desktop-k232-1:
            // a monitor plugged in or changed), else as they are now.
            let told = sizes.and_then(|sizes| sizes.get(n).copied());
            let (w, h) = told.unwrap_or_else(|| now.monitors().get(n).map_or(ADDED, |m| (m.width, m.height)));
            *screen = (width, 0, w, h);
            width += w;
            height = height.max(h);
        }
        let bytes = u64::from(width) * u64::from(height) * 4;
        let layout = match Monitors::with_physical(&screens[..count], &self.scales_chosen, &self.physical_told) {
            Some(layout) if bytes <= self.screen.bytes => layout,
            _ => {
                println!("[display] monitors: {count} side by side ({width}x{height}) do not fit in the screen's {} KiB", self.screen.bytes / 1024);
                return;
            }
        };
        let (desk_width, desk_height) = layout.desktop();
        let Some(back) = Pixels::new(desk_width, desk_height) else {
            println!("[display] monitors: no memory for a {desk_width}x{desk_height} desktop");
            return;
        };
        // The driver first: what it is told is what it shows. A rectangle
        // whose x is LAYOUT, its y how many, then theirs.
        let mut message = [0u8; 16 * (1 + gui::screen::MONITORS_MAX)];
        for (n, field) in [u32::MAX - 1, count as u32, 0, 0].iter().enumerate() {
            message[4 * n..4 * n + 4].copy_from_slice(&field.to_le_bytes());
        }
        for (k, &(x, y, w, h)) in screens[..count].iter().enumerate() {
            for (n, field) in [x, y, w, h].iter().enumerate() {
                message[16 * (k + 1) + 4 * n..16 * (k + 1) + 4 * n + 4].copy_from_slice(&field.to_le_bytes());
            }
        }
        self.screen.flush();
        let deadline = taaj::ticks() + 100;
        while taaj::send(gpu, &message[..16 * (count + 1)], &[]).is_err() {
            if taaj::ticks() >= deadline {
                println!("[display] monitors: the GPU's driver took no new layout for a second");
                return;
            }
            taaj::sleep(1);
        }
        self.screen.hide_arrow(&mut mouse.arrow);
        self.screen.changed = virtio::gpu::Batch::default();
        // The cursor plane's place is in the old layout's pixels: told
        // again at the next draw (k229-1).
        self.screen.plane_at = None;
        self.screen.fb.width = width;
        self.screen.fb.height = height;
        self.screen.fb.pitch = width * 4;
        self.use_layout(layout, back, mouse);
    }

    /// The desktop on `layout` (K232): monitors turned on or off, or a
    /// monitor's scale changed (desktop-k232-1) - the pixels behind it
    /// (`back`, already its size), the window manager told the screen
    /// again, everything drawn. A window that was mostly on a monitor
    /// now gone goes to the first that is left, at the same share of
    /// the way across, as big as it was (`gui::screen::rehome`); one on
    /// a monitor that stays moves with that monitor's part of the
    /// desktop. Each window that draws at its monitor's scale is told
    /// the scale it is on now.
    fn use_layout(&mut self, layout: Monitors, back: Pixels, mouse: &mut Mouse) {
        let old = self.screen.layout;
        let moves: Vec<(Id, (i32, i32))> = self
            .desktop
            .stack()
            .filter_map(|w| {
                let f = w.frame();
                gui::screen::rehome((f.x, f.y, f.width, f.height), &old, &layout).map(|to| (w.id, to))
            })
            .collect();
        let (desk_width, desk_height) = layout.desktop();
        // The driver drops what was waiting on a layout, uploads too: each
        // window's texture brought up whole again (k229-blend-2).
        for client in self.clients.iter_mut().flatten() {
            if client.gpu.memory() {
                client.upload = Some(Rect::new(0, 0, client.width, client.height));
            }
        }
        self.screen.layout = layout;
        self.back = back;
        self.desktop.set_screen(desk_width, desk_height);
        self.backdrop.height = desk_height;
        self.backdrop.width = desk_width;
        self.backdrop.band_end = gui::terminal::band_end(desk_height);
        self.backdrop.make_wallpaper();
        mouse.x = mouse.x.clamp(0, desk_width as i32 - 1);
        mouse.y = mouse.y.clamp(0, desk_height as i32 - 1);
        self.pointer_at = (mouse.x, mouse.y);
        // Another desktop: a view held for touches is of the old one.
        self.touch_view_release();
        for (id, (x, y)) in moves {
            let moved = self.desktop.place(id, x, y);
            self.apply(moved);
            self.keep_window(id);
            if let Some(window) = self.desktop.window(id) {
                let frame = window.frame();
                let output = layout.output_at(frame.x + frame.width as i32 / 2);
                println!("[display] window {id} moved to output {output} at ({}, {}), still {}x{}", frame.x, frame.y, window.content.width, window.content.height);
            }
        }
        // The manager told the screen as if it were new to it.
        self.decided(Decision::Hello);
        print!("[display] {} monitor(s):", layout.monitors().len());
        for m in layout.monitors() {
            print!(" {}x{} at {} (scale {}),", m.width, m.height, m.x, m.scale);
        }
        println!(" one desktop {desk_width}x{desk_height}");
        // Black first, so no old picture shows where nothing is drawn
        // (below a shorter monitor), then everything.
        let (width, height) = (self.screen.fb.width, self.screen.fb.height);
        self.screen.surface().fill(Rect::new(0, 0, width, height), 0);
        self.screen.touch(Rect::new(0, 0, width, height));
        let screen = self.desktop.screen();
        self.damage.add(screen);
        self.rescale_all();
        // Only when the first monitor's part changed: a layout told
        // again as it was (each GPU driver's Hello) leaves a terminal's
        // window the size its user made it.
        let part = |layout: &Monitors| layout.monitors().first().map(|m| (m.desk_x, m.desk_size()));
        if part(&old) != part(&layout) {
            self.fit_terminal();
        }
    }

    /// The terminal's window fitted to the first monitor's part of the
    /// desktop (k234-k232-rest-1, K232): put and sized as
    /// `gui::terminal::place` works out from that part's size - its
    /// monitor's scale, the dpi's or one chosen by hand. The terminal
    /// sizes its window by the size rule (`gui::screen::desktop` of the
    /// framebuffer it is told: it knows nothing of monitors or inches),
    /// so a 2560x1440 panel of 100 dpi, at 1, had it placed for 1280x720
    /// (desktop-k232-2's "What is next"). When the first monitor's part
    /// of the desktop changes, and when its window opens on a desktop
    /// the size rule does not describe; its program is asked for the size
    /// (`ask_size`, `Event::Resize`, which it answers as any resize)
    /// only if it differs.
    fn fit_terminal(&mut self) {
        let Some(first) = self.screen.layout.monitors().first().copied() else { return };
        let (width, height) = first.desk_size();
        let Some(mut place) = gui::terminal::place(width, height, font::WIDTH, font::HEIGHT, console::MAX_COLUMNS, console::MAX_ROWS) else { return };
        // No wider or taller than a window may be (SIZE_MAX, 2048): a
        // 2560x1440 desktop at scale 1 has room for 141 columns of 18
        // pixels, 2550 - fewer cells, still centred.
        let most = gui::protocol::SIZE_MAX as usize;
        if place.content_width as usize > most || place.content_height as usize > most {
            let columns = place.columns.min((most - 2 * place.pad) / place.cell_width);
            let rows = place.rows.min((most - 2 * place.pad) / place.cell_height);
            let Some(fitted) = gui::terminal::place(width, height, font::WIDTH, font::HEIGHT, columns, rows) else { return };
            place = fitted;
        }
        self.terminal_at = (first.desk_x as i32 + place.frame_x, place.frame_y);
        let Some(id) = self.terminal else { return };
        let Some((frame, content)) = self.desktop.window(id).map(|window| (window.frame(), window.content)) else { return };
        if (frame.x, frame.y) != self.terminal_at {
            let moved = self.desktop.place(id, self.terminal_at.0, self.terminal_at.1);
            self.apply(moved);
        }
        if (content.width, content.height) != (place.content_width, place.content_height) {
            println!(
                "[display] the terminal's window fitted to a {width}x{height} desktop: {}x{} at ({}, {}), {}x{} cells",
                place.content_width, place.content_height, self.terminal_at.0, self.terminal_at.1, place.columns, place.rows
            );
            self.ask_size(id, (place.content_width, place.content_height), first.scale);
            self.terminal_refit = true;
        }
    }

    /// `display scale N OUTPUT` (desktop-k232-1): an output's scale
    /// chosen by hand (1 to 3), or automatic again (0). The framebuffer
    /// is as it was - only the desktop's size on that monitor changes.
    fn set_scale(&mut self, output: u8, scale: u8, mouse: &mut Mouse) {
        let Some(chosen) = self.scales_chosen.get_mut(usize::from(output)) else { return };
        *chosen = u32::from(scale);
        let said = if scale == 0 { String::from("automatic") } else { format!("{scale}") };
        let Some(layout) = self.screen.layout.rescaled(&self.scales_chosen).filter(|layout| *layout != self.screen.layout) else {
            println!("[display] output {output}: scale {said}, nothing to change now");
            return;
        };
        let (desk_width, desk_height) = layout.desktop();
        let Some(back) = Pixels::new(desk_width, desk_height) else {
            println!("[display] output {output}: no memory for a {desk_width}x{desk_height} desktop");
            return;
        };
        println!("[display] output {output}: scale {said}");
        self.screen.hide_arrow(&mut mouse.arrow);
        self.screen.plane_at = None;
        self.use_layout(layout, back, mouse);
    }

    /// The GPU's driver says which outputs have a monitor now
    /// (desktop-k232-1, hot-plug: virtio-gpu's DISPLAY event; `kind`
    /// gui::screen::OUTPUTS): the desktop on those, at their sizes. The
    /// driver lays out on its first `count` scanouts, so the enabled ones
    /// are taken in order. With them, each one's size in mm
    /// (desktop-k232-2), kept for its place in that order: a monitor's
    /// automatic scale is its dpi's. After the answer to Hello (`kind`
    /// OUTPUTS_NOW) only the sizes in mm are taken - an output turned on
    /// here, with Ctrl+Alt+P, the host still says has no monitor, and
    /// the desktop is not laid out again by that.
    fn outputs_told(&mut self, kind: u8, outputs: &[gui::screen::Output], mouse: &mut Mouse) {
        let mut sizes = [(0u32, 0u32); gui::screen::MONITORS_MAX];
        let mut physical = [gui::screen::Physical::Unknown; gui::screen::MONITORS_MAX];
        let mut count = 0;
        for o in outputs.iter().filter(|o| o.on && o.width > 0 && o.height > 0).take(gui::screen::MONITORS_MAX) {
            sizes[count] = (o.width, o.height);
            physical[count] = o.physical();
            count += 1;
        }
        let now: Vec<(u32, u32)> = self.screen.layout.monitors().iter().map(|m| (m.width, m.height)).collect();
        let changed = kind == gui::screen::OUTPUTS;
        print!("{}", if changed { "[display] the GPU's outputs changed:" } else { "[display] the GPU's outputs:" });
        for (n, o) in outputs.iter().enumerate() {
            print!(" {n} {}", if o.on { format!("{}x{}", o.width, o.height) } else { String::from("none") });
        }
        println!();
        if count == 0 {
            println!("[display] no output has a monitor: the desktop stays as it is");
            return;
        }
        self.physical_told = physical;
        if changed && sizes[..count] != now[..] {
            self.set_monitors(count, Some(&sizes[..count]), mouse);
            self.say_scales();
            return;
        }
        // The same monitors: each one's scale chosen again by its size.
        let layout = self.screen.layout.measured(&self.scales_chosen, &self.physical_told);
        self.say_scales_of(layout.as_ref().unwrap_or(&self.screen.layout));
        let Some(layout) = layout.filter(|layout| *layout != self.screen.layout) else { return };
        let (desk_width, desk_height) = layout.desktop();
        let Some(back) = Pixels::new(desk_width, desk_height) else {
            println!("[display] the monitors' sizes: no memory for a {desk_width}x{desk_height} desktop");
            return;
        };
        self.screen.hide_arrow(&mut mouse.arrow);
        self.screen.plane_at = None;
        self.use_layout(layout, back, mouse);
    }

    /// Each monitor's scale and why (desktop-k232-2), in the log.
    fn say_scales(&self) {
        let layout = self.screen.layout;
        self.say_scales_of(&layout);
    }

    fn say_scales_of(&self, layout: &Monitors) {
        for m in layout.monitors() {
            let why = match m.physical {
                gui::screen::Physical::Unknown => String::from("its size not told: by its pixels"),
                gui::screen::Physical::NoSize => String::from("no size in its EDID"),
                gui::screen::Physical::Mm(w, h) => match gui::screen::dpi(m.width, m.height, (w, h)) {
                    Some(dpi) => format!("{w}x{h} mm, {dpi} dpi"),
                    None => format!("{w}x{h} mm, which do not fit its pixels"),
                },
            };
            let auto = gui::screen::auto_scale(m.width, m.height, m.physical);
            let by_hand = (1..=gui::screen::MAX).contains(&self.scales_chosen.get(usize::from(m.output)).copied().unwrap_or(0));
            let hand = if by_hand { format!(", chosen by hand (its own {auto})") } else { String::new() };
            println!("[display] output {}: {}x{}, {why}: scale {}{hand}", m.output, m.width, m.height, m.scale);
        }
    }

    /// Where a new window goes (desktop-k232-1): with several monitors,
    /// on the one the pointer is on - the desktop's cascade moved onto it
    /// (`gui::screen::Layout::place`); with one, None: the cascade, as
    /// before.
    fn place_new(&self, width: u32, height: u32) -> Option<(i32, i32)> {
        let layout = &self.screen.layout;
        if layout.monitors().len() < 2 {
            return None;
        }
        let frame = (width + 2 * gui::desktop::BORDER, height + gui::desktop::TITLE_HEIGHT + 2 * gui::desktop::BORDER);
        let output = layout.output_at(self.pointer_at.0);
        let on_it = self.desktop.stack().filter(|w| !w.hidden() && layout.output_at(w.frame().x) == output).count();
        Some(layout.place(self.pointer_at.0, frame, self.desktop.panel_foot(), gui::desktop::CASCADE, gui::desktop::CASCADE_STEP, on_it as u32))
    }

    /// Asks window `id`'s program to draw at `logical` (the desktop's
    /// pixels) at `wanted` scale (desktop-k232-1): a program that said it
    /// can is told the scale first if it changed, then its size at it
    /// (`gui::screen::buffer_for`: lower if that is past SIZE_MAX); any
    /// other, the size as it is.
    fn ask_size(&mut self, id: Id, logical: (u32, u32), wanted: u32) {
        let Some(client) = self.clients.iter_mut().flatten().find(|client| client.id == id) else { return };
        let (scale, (width, height)) = if client.scales { gui::screen::buffer_for(logical, wanted, gui::protocol::SIZE_MAX) } else { (1, logical) };
        if client.scales && scale != client.scale_told {
            client.scale_told = scale;
            client.send(Event::Scale(scale as u8));
            println!("[display] window {id}: told to draw at scale {scale}");
        }
        client.resize_asked = true;
        client.send(Event::Resize { width, height });
        println!("[display] window {id}: its program is asked to draw at {width}x{height}");
    }

    /// Window `id`, if its program draws at any scale, told the scale of
    /// the monitor holding most of it (desktop-k232-1,
    /// `Layout::window_scale`), and asked for its size at it - if that
    /// changed; `first`, told even if not (its program just said it can).
    fn rescale(&mut self, id: Id, first: bool) {
        let Some(window) = self.desktop.window(id) else { return };
        let (frame, logical) = (window.frame(), (window.content.width, window.content.height));
        let Some(told) = self.client(id).filter(|client| client.scales).map(|client| client.scale_told) else { return };
        let layout = self.screen.layout;
        let target = layout.window_scale((frame.x, frame.y, frame.width, frame.height), told);
        let (scale, _) = gui::screen::buffer_for(logical, target, gui::protocol::SIZE_MAX);
        if scale != told {
            let output = layout.output_at(frame.x + frame.width as i32 / 2);
            println!("[display] window {id} on output {output}: its scale {told} -> {scale}");
            self.ask_size(id, logical, scale);
        } else if first {
            if let Some(client) = self.client(id) {
                client.send(Event::Scale(scale as u8));
            }
            println!("[display] window {id}: told to draw at scale {scale}");
        }
    }

    /// Every window's scale looked at again (desktop-k232-1).
    fn rescale_all(&mut self) {
        let ids: Vec<Id> = self.clients.iter().flatten().filter(|c| c.scales).map(|c| c.id).collect();
        for id in ids {
            self.rescale(id, false);
        }
    }

    /// A window's scale kept in the hold (desktop-k232-1): a display
    /// started again reads its pixels at it (`restore_windows`). Only
    /// for a program that said it draws at any scale.
    fn keep_scale(&self, id: Id) {
        let (Some(hold), Some(client)) = (&self.hold, self.client(id)) else { return };
        if client.scales && self.terminal != Some(id) && !client.chooser {
            hold.keep(&scale_name(id), &[client.scale as u8], &[]);
        }
    }

    /// The sharp windows' pixels to the screen (desktop-k232-1): after
    /// `area` of the desktop was composed and presented - each pixel of
    /// it a square - each window drawn at a scale above 1 has its own
    /// pixels copied over its squares, on each monitor of that scale,
    /// where nothing lies over it: no window above it, its shadow or
    /// frame; no menu, task list, notice, drag label or animation's
    /// outline; not translucent, not fading. Elsewhere - and on a monitor
    /// of another scale - it shows as composed, shrunk and enlarged.
    fn present_sharp(&mut self, area: Rect) {
        /// The most pieces a window is cut into round what lies over it
        /// (`gui::screen::uncovered`); past it, it is shown enlarged.
        const PIECES: usize = 64;
        if !self.clients.iter().flatten().any(|client| client.scale > 1) {
            return;
        }
        let now = self.animated_at;
        let mut over: Vec<Rect> = self.animations.over(now).collect();
        if self.desktop.menu_open() {
            over.push(self.desktop.menu_area());
        }
        if self.desktop.task_list_open() {
            over.push(self.desktop.task_list_area());
        }
        if !self.notices.is_empty() {
            over.push(self.notice_area());
        }
        if let Some(drag) = &self.drag {
            over.push(self.drag_rect(drag.label.len(), self.pointer_at));
        }
        over.extend(self.popup_rects());
        let solid_all = self.solid();
        let Server { screen, clients, desktop, animations, .. } = self;
        let windows: Vec<&gui::desktop::Window> = desktop.stack().filter(|w| !w.hidden()).collect();
        let layout = screen.layout;
        let mut pieces = Vec::new();
        for (n, window) in windows.iter().enumerate() {
            let Some(client) = clients.iter().flatten().find(|c| c.id == window.id && c.scale > 1) else { continue };
            let solid = window.opacity == 255 || solid_all;
            if !solid || animations.frame(window.id, now).is_some_and(|frame| frame.fade.is_some()) {
                continue;
            }
            let part = window.content.clip(&area);
            let mut covers = over.clone();
            covers.extend(windows[n + 1..].iter().map(|above| above.outer()));
            covers.extend(window.grip());
            if part.is_empty() || !gui::screen::uncovered(part, &covers, PIECES, &mut pieces) {
                continue;
            }
            let (image, s) = (client.image(), client.scale);
            for piece in &pieces {
                for (m, (x, y, w, h)) in layout.parts((piece.x, piece.y, piece.width, piece.height)) {
                    if m.scale != s {
                        continue;
                    }
                    let from = Rect::new((x - window.content.x) * s as i32, (y - window.content.y) * s as i32, w * s, h * s);
                    let (to_x, to_y) = (m.x as i32 + (x - m.desk_x as i32) * s as i32, m.y as i32 + y * s as i32);
                    screen.surface().copy(&image, from, to_x, to_y);
                    screen.touch(Rect::new(to_x, to_y, w * s, h * s));
                }
            }
        }
    }

    /// Ctrl+Space (K234): the input method on or off. On, the keys meant
    /// for the window with the focus go to it, and what it commits to
    /// that window; its window is put under that window's caret.
    fn toggle_input_method(&mut self) {
        let Some(ime) = self.ime.filter(|&ime| self.client(ime).is_some()) else {
            println!("[display] no input method: start one (ime pinyin &)");
            return;
        };
        self.ime_on = !self.ime_on;
        if !self.ime_on {
            // Turned off: what is composed may be committed once.
            self.ime_credit.earn(gui::ime_credit::TURNED_OFF, taaj::ticks());
        }
        if self.ime_on {
            // The window typed into: the one with the focus, unless that
            // is the input method's own - then the one it had before.
            if let Some(focus) = self.desktop.focus().filter(|&f| f != ime) {
                self.ime_target = Some(focus);
            }
            // Shown, but the focus left where it was: the window typed
            // into keeps its focused title bar and caret.
            let shown = self.desktop.restore(ime);
            self.apply(shown);
            if let Some(target) = self.ime_target {
                let back = self.desktop.focus_on(target);
                self.apply(back);
            }
            self.place_input_method();
        } else {
            let put_away = self.desktop.minimise(ime);
            self.apply(put_away);
            if let Some(target) = self.ime_target.filter(|&t| self.client(t).is_some()) {
                let back = self.desktop.focus_on(target);
                self.apply(back);
            }
        }
        if let Some(client) = self.client(ime) {
            client.send(Event::InputMethod(self.ime_on));
        }
        println!("[display] input method {}, typing into window {}", if self.ime_on { "on" } else { "off" }, self.ime_target.unwrap_or(0));
    }

    /// The input method's window under the caret of the window it types
    /// into - or under that window's top-left corner if it said no caret
    /// - and kept on the desktop.
    fn place_input_method(&mut self) {
        let (Some(ime), Some(target)) = (self.ime, self.ime_target) else { return };
        let (Some(window), Some(frame)) = (self.desktop.window(target), self.desktop.window(ime).map(|w| w.frame())) else { return };
        let content = window.content;
        // The caret is in the window's own pixels (desktop-k232-1: at
        // its scale), the place in the desktop's.
        let (x, y) = match self.client(target).and_then(|c| c.caret.map(|caret| (caret, c.scale.max(1) as i32))) {
            Some(((x, y, height), s)) => (content.x + i32::from(x) / s, content.y + (i32::from(y) + i32::from(height)) / s + 4),
            None => (content.x, content.y + 8),
        };
        let screen = self.desktop.screen();
        let x = x.clamp(0, (screen.width as i32 - frame.width as i32).max(0));
        let y = y.clamp(0, (screen.height as i32 - frame.height as i32).max(0));
        let moved = self.desktop.place(ime, x, y);
        self.apply(moved);
        let raised = self.desktop.bring_to_top(ime);
        self.apply(raised);
    }

    fn set_zoom(&mut self, zoom: u32, mouse: &mut Mouse) {
        self.zoom = zoom.clamp(1, 3);
        // A view held for touches was for the old zoom (a pinch holds the
        // new one after this).
        self.touch_view_release();
        self.keep_session();
        self.screen.hide_arrow(&mut mouse.arrow);
        // (The magnifier shows on the first monitor: K232.) The cursor
        // drawn at its size times the zoom (look-2), its own shape and
        // look.
        let scale = self.screen.layout.monitors()[0].scale * self.zoom;
        self.screen.fit_arrow(&mut mouse.arrow, scale);
        if self.zoom == 1 {
            let size = self.screen.cursor.2;
            let sides: Vec<u32> = self.screen.layout.monitors().iter().map(|m| gui::cursor::side(size, m.scale)).collect();
            self.screen.cursors.keep_sides(&sides);
        }
        println!("[display] zoom {}", self.zoom);
        let screen = self.desktop.screen();
        self.damage.add(screen);
    }

    /// The magnifier's view (K127): the part of the desktop round the
    /// pointer, `zoom` times bigger, the whole screen - and the arrow on
    /// it.
    /// The magnifier's view (K127): on the first monitor (several
    /// monitors: K232), the desktop round the pointer, each pixel the
    /// monitor's scale times the zoom. None without a monitor.
    fn zoom_view(&self) -> Option<View> {
        let m = *self.screen.layout.monitors().first()?;
        let (desk_width, desk_height) = self.screen.desktop();
        let zoom = self.zoom.max(1) as i32;
        let (width, height) = (m.desk_size().0 as i32 / zoom, m.desk_size().1 as i32 / zoom);
        // Held still from a touch until another device moves the pointer
        // or the zoom changes (`touch_view`), else round the pointer.
        let (left, top) = match self.touch_view.origin(zoom) {
            Some(origin) => origin,
            None => {
                let (x, y) = self.pointer_at;
                ((x - width / 2).clamp(0, (desk_width as i32 - width).max(0)), (y - height / 2).clamp(0, (desk_height as i32 - height).max(0)))
            }
        };
        Some(View { desk: Rect::new(left, top, width as u32, height as u32), screen: (m.x as i32, m.y as i32), scale: m.scale * self.zoom.max(1) })
    }

    fn present_zoomed(&mut self, mouse: &mut Mouse) {
        let Some(view) = self.zoom_view() else { return };
        let (x, y) = self.pointer_at;
        let (left, top) = (view.desk.x, view.desk.y);
        let scale = view.scale;
        let back = self.back.image();
        let (to_x, to_y) = view.screen;
        self.screen.surface().copy_scaled_at(&back, view.desk, scale, to_x, to_y);
        let s = scale as i32;
        // The magnifier draws its own arrow, as big as the view: the
        // cursor plane's hidden meanwhile (k229-1).
        self.screen.plane_hide();
        self.screen.fit_arrow(&mut mouse.arrow, scale);
        let format = self.format;
        mouse.arrow.show(&mut self.screen.surface(), &format, to_x + (x - left) * s, to_y + (y - top) * s);
        let whole = Rect::new(0, 0, self.screen.fb.width, self.screen.fb.height);
        self.screen.touch(whole);
    }

    /// The panel's colours from the theme (ui-polish-1): high contrast's
    /// yellow, or the dark band.
    fn band_colours(&mut self) {
        self.backdrop.band = self.theme.band;
        self.backdrop.band_line = self.theme.band_line;
        self.backdrop.band_text = self.theme.band_text;
        // The glass's opacities (look-1): from the theme's colours as
        // 0xRRGGBB, whatever the screen's format.
        let rgb = Theme::chosen(Format::XRGB8888, self.contrast, self.light);
        self.glass = (gui::blur::least_opacity(rgb.band, &[rgb.band_text, rgb.band_muted]), gui::blur::least_opacity(rgb.menu, &[rgb.menu_text, rgb.menu_muted]));
        // The band drawn again when its glass changes (at the start too:
        // the first frame was drawn before this, solid) - the rest of the
        // band would otherwise stay as it was until something damaged it.
        let glass = (!self.solid() && self.format.bytes()).then_some(self.glass.0);
        // The menu's glass and the blur's buffers not kept while nothing
        // is frosted (look-2); made ahead again when it is.
        if glass.is_none() {
            self.menu_glass = gui::blur::Glass::default();
            self.blur_pool = gui::blur::Pool::default();
        } else {
            self.menu_prep_at = Some(taaj::ticks() + MENU_PREP_TICKS);
        }
        if self.backdrop.glass != glass {
            self.backdrop.glass = glass;
            let band = Rect::new(0, 0, self.desktop.screen().width, self.backdrop.band_end);
            self.damage.add(band);
        }
    }

    /// None of the desktop's icons chosen any more (a window took the
    /// keys, the icons changed): the one that was drawn again.
    fn desk_clear(&mut self) {
        let was = self.desk.chosen();
        if self.desk.clear() {
            if let Some(cell) = was.and_then(|n| self.desk_cell(n)) {
                self.damage.add(cell);
            }
        }
    }

    /// How many of the desktop's icons fit on the desk.
    fn desk_shown(&self) -> usize {
        look::desk_cells(self.desktop.desk_area(), self.desk_items.len()).len()
    }

    /// Where desktop icon `n` is.
    fn desk_cell(&self, n: usize) -> Option<Rect> {
        look::desk_cells(self.desktop.desk_area(), self.desk_items.len()).get(n).copied()
    }

    /// Which desktop icon is at (x, y), if any - only on the bare desk:
    /// not under a window, the menu or the list behind "+N".
    fn desk_at(&self, x: i32, y: i32) -> Option<usize> {
        if self.desktop.menu_open() || self.desktop.task_list_open() || self.desktop.at(x, y).is_some() {
            return None;
        }
        look::desk_cells(self.desktop.desk_area(), self.desk_items.len()).iter().position(|cell| cell.contains(x, y))
    }

    /// Desktop icon `n` chosen (by a press, or the keys): drawn lit, the
    /// one before not, and said.
    fn desk_chosen(&mut self, before: Option<usize>, n: usize) {
        let cells: Vec<Rect> = [before, Some(n)].into_iter().flatten().filter_map(|n| self.desk_cell(n)).collect();
        for cell in cells {
            self.damage.add(cell);
        }
        let Some(name) = self.desk_items.get(n).and_then(|&entry| self.menu.get(entry)).map(|entry| entry.name.clone()) else { return };
        println!("[display] desktop icon: {name} chosen ({} of {})", n + 1, self.desk_shown());
        // Said as shown (K307), logged in English.
        let shown = gui::intl::dtr_quiet(gui::intl::SYSTEM, &name);
        self.say(&gui::intl::trf!("{name}, icon {index} of {count}", name = shown, index = n + 1, count = self.desk_shown()));
    }

    /// Desktop icon `n` opened (a double press, Enter): its program
    /// started, as the menu starts it.
    fn desk_open(&mut self, n: usize) {
        let Some(&entry) = self.desk_items.get(n) else { return };
        if let Some(name) = self.menu.get(entry).map(|entry| entry.name.clone()) {
            println!("[display] desktop icon: {name} opened");
            self.say(&gui::intl::trf!("{item}, starting", item = gui::intl::dtr_quiet(gui::intl::SYSTEM, &name)));
        }
        self.launch(entry as u8);
    }

    /// A left press at (x, y) (ui-polish-1), before the window manager
    /// is told it: on the desk's icons, chosen or opened; anywhere else,
    /// none chosen. On the clock, the date shown or hidden.
    fn desk_press(&mut self, x: i32, y: i32) {
        let before = self.desk.chosen();
        match self.desk.press(self.desk_at(x, y), now_ms()) {
            look::Press::Chosen(n) => self.desk_chosen(before, n),
            look::Press::Open(n) => self.desk_open(n),
            look::Press::Cleared => {
                if let Some(cell) = before.and_then(|n| self.desk_cell(n)) {
                    self.damage.add(cell);
                }
            }
            look::Press::Nothing => {}
        }
        let on_clock = self.desktop.clock().contains(x, y) && self.desktop.at(x, y).is_none();
        if on_clock || self.clock_date {
            let was = self.date_rect();
            self.clock_date = on_clock && !self.clock_date;
            self.date_changed(was);
        }
    }

    /// What the pointer is over, with no button held (ui-polish-1): the
    /// panel's start button, task buttons and clock lit under it, the
    /// menu's row; drawn again only when that changed.
    fn hover_at(&mut self, x: i32, y: i32) {
        let over_window = self.desktop.at(x, y).is_some();
        let mut spot = None;
        if !over_window && y >= 0 && y < self.desktop.panel_foot() as i32 {
            let start = self.desktop.menu_button();
            let clock = self.desktop.clock();
            spot = if start.contains(x, y) {
                Some(start)
            } else if clock.contains(x, y) {
                Some(clock)
            } else {
                self.desktop.tasks().map(|(_, button)| button).chain(self.desktop.task_overflow().map(|(button, _)| button)).find(|button| button.contains(x, y))
            };
        }
        if spot != self.panel_hover {
            let was = self.date_rect();
            for rect in [self.panel_hover, spot].into_iter().flatten() {
                self.damage.add(rect);
            }
            self.panel_hover = spot;
            self.date_changed(was);
        }
        let row = if self.desktop.menu_open() { self.desktop.menu().find(|(_, rect)| rect.contains(x, y)).map(|(n, _)| n) } else { None };
        if row != self.menu_hover {
            let rows: Vec<Rect> = [self.menu_hover, row].into_iter().flatten().filter_map(|n| self.desktop.menu().nth(n).map(|(_, rect)| rect)).collect();
            for rect in rows {
                self.damage.add(rect);
            }
            self.menu_hover = row;
        }
    }

    /// Where the date under the clock is, while it is shown: under the
    /// pointer's clock, or clicked.
    fn date_rect(&self) -> Option<Rect> {
        let clock = self.desktop.clock();
        if !(self.clock_date || self.panel_hover == Some(clock)) || clock.is_empty() {
            return None;
        }
        let screen = self.desktop.screen();
        let width = DATE_WIDTH.min(screen.width);
        let x = (clock.x + clock.width as i32 - width as i32).clamp(0, (screen.width - width) as i32);
        Some(Rect::new(x, self.desktop.panel_foot() as i32 + 6, width, DATE_HEIGHT))
    }

    /// The date shown under the clock: the weekday, the day, the month
    /// and the year, UTC - as the clock is.
    fn date_text() -> String {
        let (date, _, _, _) = gui::clock::civil(taaj::realtime_ns());
        let weekday = gui::clock::WEEKDAYS[date.weekday() % 7];
        let month = gui::clock::MONTHS[(date.month as usize).saturating_sub(1) % 12];
        format!("{weekday} {} {month} {}", date.day, date.year)
    }

    /// The date shown or hidden: where it was and is drawn again; said
    /// when it appears.
    fn date_changed(&mut self, was: Option<Rect>) {
        let now = self.date_rect();
        if was == now {
            return;
        }
        for rect in [was, now].into_iter().flatten() {
            self.damage.add(rect);
        }
        if now.is_some() && was.is_none() {
            let text = Self::date_text();
            println!("[display] the date: {text}");
            self.say(&text);
        }
    }

    /// The panel's menu chose entry `entry` (K119): its program, started
    /// by the first terminal's shell.
    fn launch(&mut self, entry: u8) {
        // The power group (desktop-basics-1): the display's own.
        if let Some(power) = self.menu.get(usize::from(entry)).and_then(|entry| entry.power) {
            return self.power_chosen(power);
        }
        // A path to open (the samples' folder): asked of the shell, which
        // opens it as a Ctrl+clicked path.
        if let Some(path) = self.menu.get(usize::from(entry)).and_then(|entry| entry.open.clone()) {
            if self.ask_shell(&path) {
                println!("[display] menu: open {path}, asked of the terminal's shell");
            }
            return;
        }
        let Some((name, in_terminal)) = self.menu.get(usize::from(entry)).map(|entry| (entry.program.clone(), entry.terminal)) else { return };
        // A console program (ui-polish-1): its name after '+', which the
        // shell starts in a new terminal (abi::stream::launched_in_terminal).
        let asked = if in_terminal { format!("+{name}") } else { name.clone() };
        self.watch.launch(&name);
        match self.terminal.and_then(|id| self.client(id)) {
            Some(terminal) => {
                terminal.send(Event::Launch(asked.as_bytes()));
                // The busy cursor (look-2) until a window next opens, or
                // BUSY_MOST; at most a few starts waited for.
                if self.busy.len() < BUSY_KEPT {
                    self.busy.push(taaj::ticks() + BUSY_MOST);
                }
                if in_terminal {
                    println!("[display] menu: start {name} in a new terminal, asked of the terminal's shell");
                } else {
                    println!("[display] menu: start {name}, asked of the terminal's shell");
                }
            }
            None => println!("[display] menu: start {name} - but there is no terminal to ask"),
        }
    }

    /// Asks the terminal's shell for `asked` as the menu asks for a
    /// program (`Event::Launch`): a program's name, '!' and the desktop's
    /// own word, or a path (desktop-basics-1). False, and said, with no
    /// terminal to ask.
    fn ask_shell(&self, asked: &str) -> bool {
        match self.terminal.and_then(|id| self.client(id)) {
            Some(_) if asked.is_empty() || asked.len() > gui::protocol::LAUNCH_MAX => {
                println!("[display] {asked} - too long to ask of the terminal's shell");
                false
            }
            Some(terminal) => {
                terminal.send(Event::Launch(asked.as_bytes()));
                true
            }
            None => {
                println!("[display] {asked} - but there is no terminal to ask");
                false
            }
        }
    }

    /// `entries` with the power group at the foot of what the menu shows
    /// (desktop-basics-1): Sleep if power has said the machine can
    /// suspend - its answer taken here if it has come.
    fn with_power(&mut self, entries: Vec<gui::apps::Entry>) -> Vec<gui::apps::Entry> {
        if let Some(answer) = self.suspend_answer {
            match taaj::power_can_suspend_answer(answer) {
                None => {}
                Some(Some(can)) => {
                    self.suspend_answer = None;
                    self.can_sleep = can;
                    // Answered: never asked again.
                    self.suspend_asks = SUSPEND_ASKS;
                    println!("[display] menu: Sleep {}", if can { "shown - this machine can suspend" } else { "left out - this machine cannot suspend" });
                }
                // power not running yet: asked again a while later.
                Some(None) => {
                    self.suspend_answer = None;
                    self.suspend_rest_until = taaj::ticks() + SUSPEND_RETRY;
                }
            }
        } else {
            self.ask_can_suspend();
        }
        gui::apps::with_power(entries, self.desktop.menu_room(), self.can_sleep)
    }

    /// Asks power whether this machine can suspend (desktop-basics-1), for
    /// the menu's Sleep - on the display's names (startup handle 10, as
    /// settingsd is looked up), not its services, which init does not
    /// give a service. Not while an ask is out, once answered, within
    /// SUSPEND_RETRY of a power that was not there, nor past SUSPEND_ASKS.
    fn ask_can_suspend(&mut self) {
        if self.suspend_answer.is_some() || self.can_sleep || self.suspend_asks >= SUSPEND_ASKS || taaj::ticks() < self.suspend_rest_until {
            return;
        }
        let names = taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err()).map(taaj::services::Services::new).or_else(taaj::services);
        self.suspend_asks += 1;
        self.suspend_answer = names.as_ref().and_then(taaj::power_can_suspend_ask);
        if self.suspend_answer.is_none() {
            self.suspend_rest_until = taaj::ticks() + SUSPEND_RETRY;
        }
    }

    /// The power group made again for the menu as it is (Sleep known
    /// since, or the screen's rows changed).
    fn refresh_power(&mut self) {
        let mut entries = self.with_power(self.menu.clone());
        // Their search in the language too (K307), before they are
        // compared: an entry made now has none yet.
        for entry in &mut entries {
            entry.translate();
        }
        if entries != self.menu {
            self.menu = entries;
            self.desk_items = desk_items(&self.menu, self.icons_by_name);
            self.damage.add(self.desktop.menu_area());
            self.desktop.set_menu_entries(self.menu.len());
            self.tell_wm(WmReport::MenuEntries { count: self.menu_rows() });
        }
    }

    /// A row of the power group chosen (desktop-basics-1): Lock at once,
    /// as Ctrl+Alt+L; Sleep asked of the shell; Restart and Shut down
    /// asked about first.
    fn power_chosen(&mut self, power: MenuPower) {
        match power {
            MenuPower::Lock => {
                println!("[display] menu: Lock");
                self.leave_fullscreen("the lock");
                let outcome = self.trusted.lock_now();
                self.trusted_said(outcome);
            }
            power if power.confirms() => self.open_confirm(power),
            power => self.do_power(power),
        }
    }

    /// The shell asked to do `power` (`poweroff`, `reboot`, `suspend`):
    /// the same path and rights as the command typed.
    fn do_power(&mut self, power: MenuPower) {
        let Some(command) = power.command() else { return };
        if self.ask_shell(&format!("!{command}")) {
            println!("[display] menu: {} - {command} asked of the terminal's shell", power.name());
            self.say(power.name());
        } else {
            self.say("there is no shell to ask");
        }
    }

    /// The question before `power` (desktop-basics-1), over everything:
    /// how many windows are open, the action's button focused.
    fn open_confirm(&mut self, power: MenuPower) {
        self.leave_fullscreen("the power group's question");
        let ended = self.popups.end_all(gui::popup::PARENT);
        self.end_popups(ended);
        self.close_desk_menu();
        let windows = self.desktop.stack().count();
        let ask = Confirm::new(power, windows);
        println!("[display] the question: {} ({windows} window{} open)", ask.title_english(), if windows == 1 { "" } else { "s" });
        self.damage.add(ask.layout(self.desktop.screen()).panel);
        self.say(&ask.spoken());
        self.confirm = Some(ask);
    }

    /// What a key or a press did to the question.
    fn confirm_answer(&mut self, answer: MenuAnswer<MenuPower>) {
        let Some(ask) = self.confirm else { return };
        let panel = ask.layout(self.desktop.screen()).panel;
        match answer {
            MenuAnswer::Nothing => {}
            MenuAnswer::Moved => {
                self.damage.add(panel);
                self.say(ask.focused_label());
            }
            MenuAnswer::Chosen(power) => {
                self.confirm = None;
                self.damage.add(panel);
                println!("[display] the question: {} - yes", ask.title_english());
                self.do_power(power);
            }
            MenuAnswer::Closed => {
                self.confirm = None;
                self.damage.add(panel);
                println!("[display] the question: {} - cancelled", ask.title_english());
                self.say("cancelled");
            }
        }
    }

    /// Whether the desk has the keys (desktop-basics-1): no window has
    /// the focus, or its icons were given them (Super+D) - and nothing
    /// else is over it.
    fn desk_has_keys(&self) -> bool {
        self.fullscreen.is_none() && !self.desktop.menu_open() && !self.desktop.task_list_open() && (self.desktop.focus().is_none() || self.desk.chosen().is_some())
    }

    /// Whether (x, y) is the bare desk: under the panel, no window, no
    /// icon, no menu.
    fn desk_bare(&self, x: i32, y: i32) -> bool {
        self.desktop.desk_area().contains(x, y) && self.desktop.at(x, y).is_none() && !self.desktop.menu_open() && self.desk_at(x, y).is_none()
    }

    /// The desk's own menu opened at (x, y) (desktop-basics-1) - by a
    /// key (`keys`): its first row chosen.
    fn open_desk_menu(&mut self, x: i32, y: i32, keys: bool) {
        let ended = self.popups.end_all(gui::popup::PARENT);
        self.end_popups(ended);
        let menu = DeskMenu::open(x, y, self.desktop.desk_area(), keys);
        self.damage.add(menu.area());
        println!("[display] desk menu opened at ({}, {}){}", menu.area().x, menu.area().y, if keys { " by a key" } else { "" });
        let items: Vec<&str> = DeskItem::ALL.iter().map(|item| item.label(self.icons_by_name)).collect();
        // Said in the language (K307), as the rows are shown.
        let first = if keys { gui::intl::trf!(" {item} chosen.", item = DeskItem::ALL[0].label(self.icons_by_name)) } else { String::new() };
        self.say(&gui::intl::trf!("Desktop menu: {items}.{first}", items = items.join(", "), first = first));
        self.desk_menu = Some(menu);
    }

    /// The desk's menu and the power group's question closed, if up, and
    /// said why.
    fn drop_overlays(&mut self, why: &str) {
        if let Some(ask) = self.confirm.take() {
            self.damage.add(ask.layout(self.desktop.screen()).panel);
            println!("[display] the question: {} - closed for {why}", ask.title_english());
        }
        if self.desk_menu.is_some() {
            println!("[display] desk menu closed for {why}");
            self.close_desk_menu();
        }
    }

    fn close_desk_menu(&mut self) {
        if let Some(menu) = self.desk_menu.take() {
            self.damage.add(menu.area());
        }
    }

    /// What a key or a press did to the desk's menu.
    fn desk_menu_answer(&mut self, answer: MenuAnswer<DeskItem>) {
        let Some(menu) = self.desk_menu else { return };
        match answer {
            MenuAnswer::Nothing => {}
            MenuAnswer::Moved => {
                self.damage.add(menu.area());
                if let Some(item) = menu.chosen() {
                    self.say(item.label(self.icons_by_name));
                }
            }
            MenuAnswer::Closed => {
                println!("[display] desk menu closed");
                self.close_desk_menu();
                self.hush();
            }
            MenuAnswer::Chosen(item) => {
                println!("[display] desk menu: {}", item.name(self.icons_by_name));
                self.close_desk_menu();
                match item.program() {
                    Some(program) => {
                        if self.ask_shell(program) {
                            self.say(&gui::intl::trf!("{item}, starting", item = item.label(self.icons_by_name)));
                        }
                    }
                    None => {
                        let by_name = !self.icons_by_name;
                        self.set_icon_order(by_name);
                        if let Some(watched) = &self.desk_setting {
                            watched.set(&gui::deskmenu::order_setting(by_name));
                        }
                        self.say(if by_name { "icons arranged by name" } else { "icons arranged as installed" });
                    }
                }
            }
        }
    }

    /// The desk's icons by name, or as the menu lists them.
    fn set_icon_order(&mut self, by_name: bool) {
        if by_name == self.icons_by_name {
            return;
        }
        self.icons_by_name = by_name;
        println!("[display] desktop icons {}", if by_name { "by name" } else { "as installed" });
        self.desk_items = desk_items(&self.menu, by_name);
        self.desk_clear();
        self.damage.add(self.desktop.desk_area());
    }

    /// Asks settingsd for `desktop.*` (desktop-basics-1): the icons'
    /// order read, and the icons' order and the kept wallpaper watched.
    fn ask_desk_settings(&mut self, names: Option<Handle>) {
        let settings = names.and_then(|names| taaj::services::Services::new(names).lookup("settings.change").ok());
        let Some(settings) = settings else { return };
        self.desk_setting = Some(taaj::settings::Watched::start(settings, "desktop.", gui::deskmenu::ORDER_SETTING));
    }

    /// Something from settingsd for `desktop.*`: the icons' order kept or
    /// changed; the kept wallpaper changed - given again in a moment.
    fn desk_setting_event(&mut self, channel: Handle) {
        let Some(watched) = self.desk_setting.as_mut() else { return };
        match watched.event(channel) {
            taaj::settings::Event::Value(Some(text)) => {
                if let Some(by_name) = gui::deskmenu::read_order(&text) {
                    self.set_icon_order(by_name);
                }
            }
            taaj::settings::Event::Changed(text) => {
                let Some((name, value)) = text.split_once('=') else { return };
                if name == gui::deskmenu::ORDER_SETTING {
                    if let Some(by_name) = gui::deskmenu::read_order(value) {
                        self.set_icon_order(by_name);
                    }
                } else if name == gui::wallpaper::SETTING || name == gui::wallpaper::FIT_SETTING {
                    if self.wallpaper_due.is_none() {
                        println!("[display] {name} changed: the wallpaper asked for in a moment");
                    }
                    self.wallpaper_due = Some(taaj::ticks() + WALLPAPER_GAP);
                }
            }
            _ => {}
        }
    }

    /// The kept wallpaper changed a moment ago: the terminal's shell
    /// asked to run `wallpaper`, which reads it and gives the picture.
    fn wallpaper_tick(&mut self, now: u64) {
        if self.wallpaper_due.is_some_and(|at| now >= at) {
            // At most one run each WALLPAPER_EVERY: a setting changed
            // again and again waits for the gap's end.
            if let Some(next) = self.wallpaper_asked.map(|at| at + WALLPAPER_EVERY).filter(|&next| now < next) {
                self.wallpaper_due = Some(next);
                return;
            }
            self.wallpaper_due = None;
            self.wallpaper_asked = Some(now);
            if self.ask_shell("!wallpaper") {
                println!("[display] the kept wallpaper: wallpaper asked of the terminal's shell");
            }
        }
    }

    /// The menu's rows the window manager knows of: as many entries as
    /// the menu shows, MENU_MAX at most (the search reaches the rest).
    fn menu_rows(&self) -> u8 {
        self.menu.len().min(gui::desktop::MENU_MAX) as u8
    }

    /// The menu's entries read again as it opens (K275): the system's,
    /// then each package's in /system/apps - so a package put in use
    /// since is in it, and one removed is not. If /system could not be
    /// asked, the menu stays as it was. The window manager is told a new
    /// count of rows, which decides what a click or a digit chooses.
    fn read_menu(&mut self) {
        let resting = taaj::ticks() < self.menu_rest_until;
        let Some((packaged, programs)) = self.system_entries() else {
            // Not read yet: asked again soon, a few times (ui-polish-1),
            // then only as the menu opens. A call in a rest is no try.
            if !self.menu_read && !resting {
                if self.menu_tries < MENU_FIRST_TRIES {
                    self.menu_tries += 1;
                    self.menu_rest_until = self.menu_rest_until.max(taaj::ticks() + MENU_FIRST_RETRY);
                } else {
                    self.menu_read = true;
                }
            }
            return;
        };
        // /system/bin not there yet: the packages service answers before
        // the packages in use are mounted at boot. The menu is made of
        // what was read, and read again soon, a few times, for the desk's
        // icons (ui-polish-1).
        if self.programs_unlisted && self.menu_tries < MENU_FIRST_TRIES {
            self.menu_tries += 1;
            self.menu_rest_until = taaj::ticks() + MENU_FIRST_RETRY;
        } else {
            self.menu_read = true;
        }
        self.build_menu(&packaged, &programs);
        self.menu_source = Some((packaged, programs));
    }

    /// The menu made of /system's entry files and programs (`read_menu`),
    /// the installed programs and the system's own.
    fn build_menu(&mut self, packaged: &[(String, Vec<u8>)], programs: &[String]) {
        let files: Vec<(&str, &[u8])> = packaged.iter().map(|(name, text)| (name.as_str(), text.as_slice())).collect();
        // The optional entries whose programs are installed: /system/bin
        // lists them, or the first shell found them (`installed`).
        let installed = &self.installed;
        let built = gui::apps::menu_with(gui::apps::BUILTIN, &files, gui::apps::OPTIONAL, |program| programs.iter().chain(installed.iter()).any(|listed| listed == program));
        // What was left out, said once - not at every opening.
        if built.skipped != self.menu_skipped {
            for why in &built.skipped {
                println!("[display] menu: an entry left out - {why}");
            }
            self.menu_skipped = built.skipped;
        }
        // The power group at its foot (desktop-basics-1).
        let entries = self.with_power(built.entries);
        if entries == self.menu {
            return;
        }
        let rows = self.menu_rows();
        self.menu = entries;
        self.translate_menu();
        // The system's own come first, all of them (a host test). The
        // power group is the display's own: not counted.
        let optional = self.menu.iter().filter(|entry| entry.optional).count();
        let programs = self.menu.iter().filter(|entry| entry.power.is_none()).count();
        let from_system = programs.saturating_sub(gui::apps::BUILTIN.len() + optional);
        println!("[display] menu: {programs} entries, {from_system} from /system/{}, {optional} of the system's optional ones", gui::apps::DIRECTORY);
        // The desk's icons follow (ui-polish-1).
        let items = desk_items(&self.menu, self.icons_by_name);
        if items != self.desk_items {
            let names: Vec<&str> = items.iter().map(|&n| self.menu[n].name.as_str()).collect();
            println!("[display] desktop icons: {}", names.join(", "));
            self.desk_items = items;
            self.desk_clear();
            self.damage.add(self.desktop.desk_area());
        }
        if self.menu_rows() != rows {
            self.damage.add(self.desktop.menu_area());
            self.desktop.set_menu_entries(self.menu.len());
            self.tell_wm(WmReport::MenuEntries { count: self.menu_rows() });
        }
    }

    /// The entry files in /system/apps (K275), each its name and its
    /// bytes - one longer than `gui::apps::FILE_MAX` as that many and one
    /// more, unread, which the parser refuses as too big. None when
    /// /system could not be asked (no packages service, or one that did
    /// not answer in MENU_PATIENCE: then not asked again for MENU_RETRY);
    /// an empty list when no package has an entry. Read only, through
    /// the packages service, which shows signed packages alone.
    fn system_entries(&mut self) -> Option<(Vec<(String, Vec<u8>)>, Vec<String>)> {
        let now = taaj::ticks();
        if now < self.menu_rest_until {
            return None;
        }
        let names = taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err())?;
        let packages = match taaj::services::Services::new(names).lookup("packages") {
            Ok(packages) => packages,
            Err(why) => {
                println!("[display] menu: no /system to read entries from ({}): the system's own alone", why.describe());
                self.menu_rest_until = now + MENU_RETRY;
                return None;
            }
        };
        let files = taaj::files::Files::with_patience(packages, MENU_PATIENCE);
        let mut listed: Vec<(String, u64)> = Vec::new();
        let read = files.list(gui::apps::DIRECTORY, |name, kind, size| {
            if kind == taaj::files::Kind::File && gui::apps::is_entry_file(name) {
                listed.push((String::from(name), size));
            }
        });
        let found = match read {
            // No package has an entry (or none is in use).
            Err(taaj::files::FileError::Refused(taaj::files::Status::NotFound)) => Some(Vec::new()),
            Err(why) => {
                println!("[display] menu: /system/{} not read ({}): the menu as it was", gui::apps::DIRECTORY, why.describe());
                self.menu_rest_until = now + MENU_RETRY;
                None
            }
            Ok(_) => {
                let mut found = Vec::new();
                let mut cut = false;
                // At most as many as the menu holds: a package with
                // thousands of entries costs no more than that.
                for (name, size) in listed.into_iter().take(gui::apps::ENTRIES_MAX) {
                    if size > gui::apps::FILE_MAX as u64 {
                        found.push((name, alloc::vec![0; gui::apps::FILE_MAX + 1]));
                        continue;
                    }
                    // Kept to FILE_MAX and one more however long the file
                    // has grown since it was listed: enough to refuse it.
                    let mut text = Vec::new();
                    let keep = |text: &mut Vec<u8>, piece: &[u8]| {
                        let room = (gui::apps::FILE_MAX + 1).saturating_sub(text.len());
                        text.extend_from_slice(&piece[..piece.len().min(room)]);
                    };
                    match files.read(&format!("{}/{name}", gui::apps::DIRECTORY), |piece| keep(&mut text, piece)) {
                        Ok(_) => found.push((name, text)),
                        Err(taaj::files::FileError::Unreachable(why)) => {
                            println!("[display] menu: /system/{}/{name} not read ({why:?}): the menu as it was", gui::apps::DIRECTORY);
                            self.menu_rest_until = now + MENU_RETRY;
                            cut = true;
                            break;
                        }
                        // Gone since it was listed, say: left out.
                        Err(why) => println!("[display] menu: /system/{}/{name} not read: {}", gui::apps::DIRECTORY, why.describe()),
                    }
                }
                (!cut).then_some(found)
            }
        };
        // The programs installed (ui-polish-1): the optional entries'
        // are looked for among them. None listed if /system/bin could not
        // be read - no optional entry then, the rest as read.
        let mut programs: Vec<String> = Vec::new();
        if found.is_some() {
            let listed = files.list(gui::apps::PROGRAMS, |name, kind, _| {
                if kind == taaj::files::Kind::File && programs.len() < PROGRAMS_LISTED {
                    programs.push(String::from(name));
                }
            });
            match listed {
                Err(why) => {
                    // Said once: the first reads, before the packages in
                    // use are mounted, are tried again (read_menu).
                    if !self.programs_unlisted {
                        println!("[display] menu: /system/{} not listed ({}): no optional entries", gui::apps::PROGRAMS, why.describe());
                    }
                    self.programs_unlisted = true;
                    programs.clear();
                }
                Ok(_) if programs.len() != self.programs_seen || self.programs_unlisted => {
                    self.programs_unlisted = false;
                    println!("[display] menu: {} programs in /system/{}", programs.len(), gui::apps::PROGRAMS);
                    self.programs_seen = programs.len();
                }
                Ok(_) => {}
            }
        }
        let _ = taaj::close(packages);
        found.map(|found| (found, programs))
    }

    /// The menu's search changed (K233): its rows and the search line
    /// drawn again, the log told (the tests read it), and the reader
    /// says the chosen program and how many were found - or that none
    /// was.
    /// The list behind "+N"'s chosen row moved (many-windows-2): drawn
    /// again, and said - the window's title, and where it is in the list.
    /// The list behind "+N" opened or closed (many-windows-2): the
    /// manager's decision, or closed here first (a Pick or Dismiss sent,
    /// a press). Said only when it really changed - the manager answers
    /// a Pick or Dismiss with the list closed even when it is already,
    /// and that is no news.
    fn show_task_list(&mut self, open: bool) -> Response {
        let response = self.desktop.set_task_list(open);
        match response.task_list {
            Some(true) => {
                let titles: Vec<String> = self.desktop.task_list().filter_map(|(id, _)| self.desktop.window(id)).map(|window| String::from_utf8_lossy(window.title()).into_owned()).collect();
                println!("[display] window list opened: {} window(s) - {}", titles.len(), titles.join(", "));
                let first = titles.first().cloned().unwrap_or_default();
                self.say(&format!("Windows not in the task bar: {}. {first}, 1 of {}.", titles.len(), titles.len()));
            }
            Some(false) => {
                println!("[display] window list closed");
                self.hush();
            }
            None => {}
        }
        response
    }

    /// Notes (`take` false: asks and forgets) a key whose press the list
    /// behind "+N" took: true if it had. Codes past 511 are not kept.
    /// The bits alone, not `self`: `system_key` holds `self.modifiers`
    /// in a closure across these calls.
    fn list_took(took: &mut [u64; 8], code: u16, take: bool) -> bool {
        let (word, bit) = (usize::from(code) / 64, 1u64 << (code % 64));
        let Some(slot) = took.get_mut(word) else { return false };
        let had = *slot & bit != 0;
        if take {
            *slot |= bit;
        } else {
            *slot &= !bit;
        }
        had
    }

    fn task_list_chosen(&mut self) {
        self.damage.add(self.desktop.task_list_area());
        let count = self.desktop.task_list().count();
        let Some(id) = self.desktop.task_list_chosen() else { return };
        let at = self.desktop.task_list().position(|(shown, _)| shown == id).unwrap_or(0);
        let title = self.desktop.window(id).map(|window| String::from_utf8_lossy(window.title()).into_owned()).unwrap_or_default();
        println!("[display] window list: {title} chosen ({} of {count})", at + 1);
        self.say(&format!("{title}, {} of {count}", at + 1));
    }

    fn menu_searched(&mut self) {
        self.damage.add(self.desktop.menu_area());
        self.damage.add(self.desktop.menu_button());
        let found = self.search.results(&self.menu);
        let query = core::str::from_utf8(self.search.query()).unwrap_or("");
        // The names as shown (K307: in the language; in English, as
        // before).
        let names: Vec<&str> = found.iter().map(|&n| self.menu[n].shown()).collect();
        let chosen = found.get(self.search.selected(found.len())).map(|&n| self.menu[n].shown());
        println!("[display] menu search \"{query}\": {} - chosen {}", if names.is_empty() { String::from("nothing") } else { names.join(", ") }, chosen.unwrap_or("none"));
        let said = match chosen {
            Some(name) => gui::intl::trf!("{name}, {index} of {count}", name = name, index = self.search.selected(found.len()) + 1, count = found.len()),
            None if query.is_empty() => String::from(gui::intl::tr!("search cleared")),
            None => gui::intl::trf!("nothing found for {query}", query = query),
        };
        self.say(&said);
    }

    /// Ctrl+Shift+C (K120), or Ctrl+Shift+X (`cut`, J49): window `id` is
    /// asked for what is selected in it.
    fn ask_copy(&mut self, id: Id, cut: bool) {
        if let Some(client) = self.client(id) {
            client.send(if cut { Event::Cut } else { Event::Copy });
            self.copy_asked = Some(id);
            let title = self.title(id);
            let what = if cut { "cut" } else { "copy" };
            println!("[display] {what}: window {id} \"{}\" asked for its selection", core::str::from_utf8(title.as_bytes()).unwrap_or("?"));
        }
    }

    /// Ctrl+Shift+V (K120): window `id` gets a read-only copy of the
    /// clipboard.
    fn paste(&mut self, id: Id) {
        let Some(clipboard) = &self.clipboard else {
            println!("[display] paste: the clipboard is empty");
            return;
        };
        let (Some(client), Ok(copy)) = (self.client(id), taaj::duplicate(clipboard.memory, READ | TRANSFER)) else { return };
        client.send_with(gui::drag::as_paste(clipboard.length), copy);
        println!("[display] pasted {} bytes into window {id}", clipboard.length);
    }

    /// A program's answer to a copy (K120): its selection, kept as the
    /// clipboard - if this window was asked, and the memory holds what it
    /// says. Anything else is closed and forgotten.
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

    /// `display layout NAME` (K116): the characters keys make from now on.
    fn layout(&mut self, name: &[u8]) {
        match Layout::from_name(name) {
            Some(layout) => {
                self.keyboard.set_layout(layout);
                println!("[display] keyboard layout: {}", layout.name());
                // The panel's layout name drawn again (layout-shown-1).
                let clock = self.desktop.clock();
                self.damage.add(clock);
            }
            None => println!("[display] no keyboard layout named \"{}\"", core::str::from_utf8(name).unwrap_or("?")),
        }
    }

    /// The wheel turned (K46): told to the program whose window's content
    /// is under the pointer - not the one with the focus, as desktops do,
    /// so that a window behind can be scrolled without clicking it. The
    /// terminal, under it, has nothing to scroll yet.
    fn wheel(&mut self, x: i32, y: i32, clicks: i8) {
        if let Some((id, Part::Content)) = self.desktop.at(x, y) {
            let content = self.desktop.window(id).map(|window| window.content);
            if let (Some(client), Some(content)) = (self.client(id), content) {
                let (x, y) = client.to_pixels(x - content.x, y - content.y);
                client.send(Event::Wheel { x, y, clicks });
            }
        }
    }

    /// An OPEN request, with the handles it brought: a program's, on
    /// "windows", or the terminal's, on the link (`terminal`).
    fn open(&mut self, message: &[u8], handles: &[Handle], terminal: bool, door: Door, program: Option<u32>, dialog: Option<(Id, (i32, i32))>) {
        let (request, &[channel, memory]) = (Open::decode(message), handles) else {
            for &handle in handles {
                let _ = taaj::close(handle);
            }
            return;
        };
        let refuse = |why: &str| {
            let mut answer = [0u8; 80];
            if let Some(n) = (Event::Refused(why.as_bytes())).encode(&mut answer) {
                let _ = taaj::send(channel, &answer[..n], &[]);
            }
            let _ = taaj::close(channel);
            let _ = taaj::close(memory);
        };
        let Some(request) = request else { return refuse("not a request to open a window") };
        if !taaj::memory_size(memory).is_ok_and(|size| size >= request.bytes()) {
            return refuse("the memory is smaller than the window");
        }
        // One terminal: a new one's window replaces the old one's, if
        // this server has not yet seen that the old one ended.
        if terminal {
            if let Some(slot) = self.terminal.and_then(|id| self.clients.iter().position(|c| c.as_ref().is_some_and(|c| c.id == id))) {
                self.close(slot);
            }
        }
        // The limits (k125-lock-1): a program's, through its own door; a
        // user's session's, through its door. Said to the program, which
        // gets `Refused` with this text, and in the log.
        if let Err(why) = self.may_open(door, program) {
            println!("[display] a window refused: {why}");
            return refuse(&why);
        }
        let Some(slot) = self.clients.iter().position(Option::is_none) else { return refuse("no room for another window") };
        let pixels = match taaj::memory_map(memory, false) {
            Ok(pixels) => pixels.cast::<u32>().cast_const(),
            Err(_) => return refuse("the window's memory cannot be read"),
        };
        // The terminal's window goes where the terminal goes. Its close
        // box puts it away (ui-polish-1): it is closed by its program
        // ending, not by a click.
        // With several monitors, on the pointer's (desktop-k232-1).
        // A dialog (k233-popup-1): centred on its parent, worked out by
        // `popup_request`.
        let at = match dialog {
            _ if terminal => Some(self.terminal_at),
            Some((_, at)) => Some(at),
            None => self.place_new(request.width, request.height),
        };
        let (id, mut response) = match self.desktop.open(request.title, request.width, request.height, true, at) {
            Ok(opened) => opened,
            Err(refusal) => {
                let _ = taaj::memory_unmap(pixels.cast_mut().cast());
                return refuse(refusal.describe());
            }
        };
        let mut client = Client { id, channel, memory, pixels, width: request.width, height: request.height, held: RefCell::new(Held::new()), resize_asked: false, attention: false, caret: None, chooser: false, third_party: false, frame: None, gpu: OnGpu::No, frame_held: None, scales: false, scale: 1, scale_next: 1, scale_told: 1, shrunk: None, drops: false, upload: None, texture_refused: false, placed: None };
        client.send(Event::Opened { id, format: self.screen.format });
        // High contrast already on: the new window's program draws in it
        // from the start (K127).
        if self.contrast {
            client.send(Event::Contrast(true));
        }
        // And the light theme (K231), and subpixel text.
        if self.light {
            client.send(Event::Light(true));
        }
        if self.subpixel != gui::subpixel::Subpixel::Grey {
            client.send(Event::Subpixel(self.subpixel));
        }
        // And the accent colour (look-1), if one is chosen.
        if self.accent != gui::accent::DEFAULT {
            client.send(Event::Accent(self.accent));
        }
        // And reduce motion (widgets-1), if on.
        if self.reduce_motion {
            client.send(Event::ReduceMotion(true));
        }
        if self.reader {
            client.send(Event::Reader(true));
        }
        // A third party's (publishers-1): marked on the window itself, so
        // that it stays marked when its door goes - and a dialog of a
        // marked window is marked, door or no door (the fifth review: a
        // dialog asked after the door was let go came unmarked).
        client.third_party = program.is_some_and(|p| self.programs.get(p).is_some_and(|door| door.third_party))
            || dialog.is_some_and(|(parent, _)| self.client(parent).is_some_and(|c| c.third_party));
        self.clients[slot] = Some(client);
        self.watch.opened(id);
        // The door it came through is its for its whole life
        // (chooser-session-2): which chooser its choices go to.
        self.routes.opened(id, door);
        // And its program's own door, if one (k125-lock-1): counted there.
        if let Some(program) = program {
            self.programs.opened(program, id);
        }
        if terminal {
            self.terminal = Some(id);
            // The terminal takes the focus when it opens, as it always
            // had it at the start - told to the windows, but not logged:
            // "focus: window 1" is what the gui test looks for after a
            // click on the terminal, and must mean that click.
            if let Some((from, to)) = response.focus.take() {
                if let Some(client) = from.and_then(|from| self.client(from)) {
                    client.send(Event::Focus(false));
                }
                if let Some(client) = self.client(to) {
                    client.send(Event::Focus(true));
                }
            }
            // The keys typed while it was not there.
            let length = core::mem::take(&mut self.early_length);
            if length > 0 {
                if let Some(client) = self.client(id) {
                    let mut kept = &self.early_keys[..length];
                    while let [size, rest @ ..] = kept {
                        let (key, after) = rest.split_at((*size as usize).min(rest.len()));
                        client.send_key(Event::Key(key));
                        kept = after;
                    }
                }
            }
        }
        // The window manager says where it goes, and gives it the focus
        // (it has it here already): told it opened, and where the
        // terminal's goes - none of the rest go anywhere in particular.
        // The system's terminal has a close box too (ui-polish-1): it
        // puts it away, as its minimise box does (`decided`) - the
        // terminal is the shell everything starts from, never closed.
        self.tell_wm(WmReport::Opened { id, width: request.width, height: request.height, closable: true, at });
        // A dialog (k233-popup-1): kept above its parent, on both copies.
        if let Some((parent, _)) = dialog {
            if self.desktop.set_parent(id, parent) {
                self.tell_wm(WmReport::Transient { id, parent });
                let family = self.desktop.bring_to_top(id);
                response.damage.extend(family.damage.rects().iter().copied());
                let (child, mother) = (self.desktop.window(id).map(|w| w.frame()), self.desktop.window(parent).map(|w| w.frame()));
                if let (Some(child), Some(mother)) = (child, mother) {
                    let centre = |r: Rect| (r.x + r.width as i32 / 2, r.y + r.height as i32 / 2);
                    let (c, m) = (centre(child), centre(mother));
                    println!("[display] window {id} is a dialog of window {parent}: centred at ({}, {}), its parent's centre ({}, {})", c.0, c.1, m.0, m.1);
                }
            }
        }
        if !terminal {
            self.keep_window(id);
            if let Some(hold) = &self.hold {
                let (bytes, n) = door_bytes(door);
                hold.keep(&door_name(id), &bytes[..n], &[]);
            }
        }
        // Its content fades in (K231) - the window takes keys and clicks
        // already.
        self.animate(id, Kind::Open);
        // A start waited for has its window (look-2): the oldest.
        if !self.busy.is_empty() {
            self.busy.remove(0);
        }
        let frame = self.desktop.window(id).expect("just opened").frame();
        let title = self.title(id);
        println!(
            "[display] window {id} \"{}\" opened, {}x{} at ({}, {})",
            core::str::from_utf8(title.as_bytes()).unwrap_or("?"),
            request.width,
            request.height,
            frame.x,
            frame.y
        );
        if !terminal && self.screen.layout.monitors().len() > 1 {
            println!("[display] window {id} opened on output {}, the pointer's", self.screen.layout.output_at(frame.x));
        }
        self.apply(response);
        // The terminal's window as the monitor's scale wants it, not as
        // the terminal's size rule made it (k234-k232-rest-1) - only
        // where needed: the window not inside the first monitor's part
        // (a new terminal sized for a framebuffer two monitors wide), or
        // that monitor at another scale than the size rule gives its own
        // pixels (a dpi's, or chosen by hand) while the window is the
        // size the rule made. A terminal started again with a size its
        // user gave it keeps that size, with one monitor or several.
        let needed = terminal && self.screen.layout.monitors().first().is_some_and(|m| {
            let (width, height) = m.desk_size();
            let Some((frame, content)) = self.desktop.window(id).map(|w| (w.frame(), w.content)) else { return false };
            let fits = frame.width <= width && frame.height <= height;
            let (rule_width, rule_height) = gui::screen::desktop(self.screen.fb.width, self.screen.fb.height);
            let ruled = gui::terminal::place(rule_width, rule_height, font::WIDTH, font::HEIGHT, console::MAX_COLUMNS, console::MAX_ROWS)
                .is_some_and(|place| (place.content_width, place.content_height) == (content.width, content.height));
            !fits || ((width, height) != gui::screen::desktop(m.width, m.height) && ruled)
        });
        if needed {
            self.fit_terminal();
        }
    }

    /// A message on a program's window channel; false if the channel is
    /// closed - the program closed the window, or ended.
    fn request(&mut self, slot: usize) -> bool {
        let Some(client) = &self.clients[slot] else { return false };
        let (id, channel) = (client.id, client.channel);
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let (n, given) = match taaj::receive(channel, &mut message, &mut handles) {
            Ok(received) => received,
            Err(_) => return false,
        };
        let handles = &handles[..given];
        // Only an answer to a copy brings a handle (K120), and an answer
        // to a resize (K40); any other is closed, so that none is kept by
        // mistake.
        match Request::decode(&message[..n]) {
            Some(Request::Copied(length)) => {
                self.copied(id, length, handles);
                return true;
            }
            Some(Request::Resized { width, height }) => {
                self.resized(slot, width, height, handles);
                return true;
            }
            // Not a third party's (publishers-1): the desktop's picture is
            // the user's setting, whoever's session it is.
            Some(Request::Wallpaper { .. }) if self.client(id).is_some_and(|c| c.third_party) => {
                println!("[display] window {id} asked to set the desktop's picture: refused, a third party's app");
                for &handle in handles {
                    let _ = taaj::close(handle);
                }
                return true;
            }
            Some(Request::Wallpaper { width, height }) if self.popups.get(id).is_none() => {
                self.set_wallpaper(id, width, height, handles);
                return true;
            }
            Some(Request::Drag(length)) if self.popups.get(id).is_none() => {
                self.dragged(id, length, handles);
                return true;
            }
            // Its pixels a GPU resource (k229-compose-1): its proof comes
            // with it.
            Some(Request::Buffer(share)) if self.popups.get(id).is_none() => {
                self.buffer(slot, share, handles);
                return true;
            }
            // A file to drag (desktop-k232-1, K233): its one handle.
            Some(Request::DragFile { writable, name }) if self.popups.get(id).is_none() => {
                self.drag_file(id, writable, name, handles);
                return true;
            }
            // A popup or dialog of this window (k233-popup-1): the new
            // window's channel and memory.
            Some(Request::Popup(ask)) => {
                self.popup_request(slot, ask, handles);
                return true;
            }
            _ => {}
        }
        for &handle in handles {
            let _ = taaj::close(handle);
        }
        // A popup's own requests (k233-popup-1): its pixels and its
        // frames; nothing of a window's - no title bar, no place, no
        // focus to say anything with.
        if let Some(rect) = self.popups.get(id).map(|popup| popup.rect) {
            match Request::decode(&message[..n]) {
                Some(Request::Damage(rect_in)) => {
                    let part = match self.clients[slot].as_mut() {
                        Some(client) => client.shrink(rect_in),
                        None => rect_in,
                    };
                    let part = part.clip(&Rect::new(0, 0, rect.width, rect.height));
                    self.damage.add(part.offset(rect.x, rect.y));
                }
                Some(Request::Frame(serial)) => {
                    let now = taaj::ticks();
                    if let Some(client) = self.clients[slot].as_mut() {
                        if let Some(old) = frames::ask(&mut client.frame, serial, now) {
                            client.send(Event::Shown { serial: old.serial, outcome: Outcome::Discarded, time: taaj::monotonic_ns(), refresh: frames::REFRESH_NS });
                            self.frames_answered[Outcome::Discarded as usize] += 1;
                        }
                    }
                }
                _ => {}
            }
            return true;
        }
        let Some(window) = self.desktop.window(id) else { return true };
        let content = window.content;
        match Request::decode(&message[..n]) {
            Some(Request::Damage(rect)) => {
                // Its memory a texture (k229-blend-2): what it drew, in its
                // own pixels, to bring up to date before the next blits.
                if let Some(client) = self.clients[slot].as_mut().filter(|c| c.gpu.memory()) {
                    let drawn = rect.clip(&Rect::new(0, 0, client.width, client.height));
                    if !drawn.is_empty() {
                        client.upload = Some(client.upload.map_or(drawn, |had| had.union(&drawn)));
                    }
                }
                // In its own pixels: at a scale above 1, shrunk into what
                // the composition draws, and the desktop's part of it
                // damaged (desktop-k232-1).
                let rect = match self.clients[slot].as_mut() {
                    Some(client) => client.shrink(rect),
                    None => rect,
                };
                let rect = rect.clip(&Rect::new(0, 0, content.width, content.height));
                // Covering the screen (k125-lock-1), its pixels are drawn
                // from the screen's corner.
                let at = if self.fullscreen.is_some_and(|(on, _, _)| on == id) { (0, 0) } else { (content.x, content.y) };
                self.damage.add(rect.offset(at.0, at.1));
                if self.terminal == Some(id) {
                    self.terminal_drew = true;
                }
                self.key_times.window_damage(id);
                self.watch.damage(id);
            }
            Some(Request::Wrote(count)) => {
                if self.terminal == Some(id) {
                    self.key_times.wrote(count);
                }
            }
            Some(Request::Copied(_) | Request::Resized { .. } | Request::Wallpaper { .. } | Request::Drag(_) | Request::Buffer(_) | Request::DragFile { .. } | Request::Popup(_)) => {} // above
            // The scale its next pixels are drawn at (desktop-k232-1).
            // The first says it can draw at any: told its monitor's now.
            Some(Request::Scaled(scale)) => {
                let first = self.clients[slot].as_mut().map(|client| {
                    client.scale_next = u32::from(scale);
                    !core::mem::replace(&mut client.scales, true)
                });
                if first == Some(true) {
                    println!("[display] window {id} draws at any scale");
                    self.rescale(id, true);
                    self.keep_scale(id);
                }
            }
            // Files may be dropped on it, or not (desktop-k232-1).
            Some(Request::Drops(on)) => {
                if let Some(client) = self.clients[slot].as_mut() {
                    client.drops = on;
                }
                println!("[display] window {id} {} dropped files", if on { "takes" } else { "no longer takes" });
            }
            // A file asked for (K279): passed to the chooser.
            Some(Request::Choose { save, title, name, kinds }) => self.choose(id, save, title, name, kinds),
            Some(Request::Done(kept)) => self.choice_done(id, kept),
            // Tell the program when what it has damaged so far is shown
            // (window-frames-1): answered after the batch that draws it
            // (`answer_frames`). Its damage came before on this channel,
            // so it is in `self.damage` already.
            Some(Request::Frame(serial)) => {
                let now = taaj::ticks();
                if let Some(client) = self.clients[slot].as_mut() {
                    if let Some(old) = frames::ask(&mut client.frame, serial, now) {
                        // Drawn over before it was shown: said at once, so
                        // that a program counting its frames knows.
                        client.send(Event::Shown { serial: old.serial, outcome: Outcome::Discarded, time: taaj::monotonic_ns(), refresh: frames::REFRESH_NS });
                        self.frames_answered[Outcome::Discarded as usize] += 1;
                    }
                }
            }
            // The whole screen (k125-lock-1): only with its manifest's
            // permission (`enter_fullscreen` says no, and tells it, if
            // not); leaving is always allowed.
            Some(Request::Fullscreen(true)) => self.enter_fullscreen(id, Asked::Program),
            Some(Request::Fullscreen(false)) => {
                if self.fullscreen.is_some_and(|(on, _, _)| on == id) {
                    self.leave_fullscreen("its program asked");
                }
            }
            // A file or folder to open as the desk opens one
            // (files-launch-1: Files' Open): asked of the terminal's
            // shell, which starts the program for its kind with that
            // program's own manifest's rights. Only from a program whose
            // manifest says `opens`, from the window with the focus - the
            // user working in it - and not more than OPEN_PATH_BURST in a
            // second: a program cannot fill the screen with them.
            Some(Request::OpenPath(path)) => {
                let now = taaj::ticks();
                if !self.programs.may_ask_open(id) {
                    println!("[display] window {id} asked to open {path}: refused - its program's manifest does not say opens");
                } else if self.desktop.focus() != Some(id) {
                    println!("[display] window {id} asked to open {path} without the focus: refused");
                } else if self.open_paths[0] != 0 && now < self.open_paths[0].saturating_add(abi::TICKS_PER_SECOND) {
                    println!("[display] window {id} asked to open {path}: refused - {OPEN_PATH_BURST} in the last second already");
                } else if self.ask_shell(path) {
                    self.open_paths.rotate_left(1);
                    self.open_paths[OPEN_PATH_BURST - 1] = now.max(1);
                    println!("[display] window {id} asked to open {path}: asked of the terminal's shell");
                }
            }
            // An input method's window (K234): one at a time.
            // Never a third party's window (publishers-1): the input
            // method sees every key typed to the window with the focus,
            // and types into it - an administrator's terminal too.
            // Nor may it change the display's settings (the sixth review):
            // the layout, the reader, sticky keys are the user's, whoever's
            // session it is.
            Some(Request::Setting { .. }) if self.client(id).is_some_and(|c| c.third_party) => {
                println!("[display] window {id} asked to change a setting: refused, a third party's app");
            }
            Some(Request::InputMethod) if self.client(id).is_some_and(|c| c.third_party) || self.programs.third_party(id) => {
                println!("[display] window {id} wants to be the input method: refused, a third party's app");
            }
            Some(Request::InputMethod) => match self.ime.filter(|&ime| ime != id && self.client(ime).is_some()) {
                Some(other) => println!("[display] window {id} wants to be the input method: window {other} is"),
                None => {
                    // Put away until it is turned on: it is not a window
                    // to work in, and the focus goes back to one that is.
                    self.ime = Some(id);
                    self.ime_on = false;
                    self.ime_credit.clear();
                    let put_away = self.desktop.minimise(id);
                    self.apply(put_away);
                    println!("[display] window {id} is the input method: Ctrl+Space turns it on");
                }
            },
            // What the input method typed, to the window its keys were
            // meant for, as keys - a key event holds KEY_EVENT_MAX bytes,
            // so longer text goes in pieces, whole characters each.
            Some(Request::Commit(_)) if self.ime == Some(id) && self.ime_target.and_then(|target| self.client(target)).is_some_and(|c| c.chooser) => {
                println!("[display] the input method's text is not let into the file chooser's window");
            }
            // Not an answer to a key the user typed to it: refused, said.
            Some(Request::Commit(text)) if self.ime == Some(id) && !self.ime_credit.spend(taaj::ticks()) => {
                println!("[display] window {id}, the input method, typed {} bytes with no key of the user's to answer: refused", text.len());
            }
            Some(Request::Commit(text)) if self.ime == Some(id) => {
                let target = self.ime_target.and_then(|target| self.client(target));
                match (target, core::str::from_utf8(text)) {
                    (Some(target), Ok(text)) => {
                        let mut rest = text;
                        while !rest.is_empty() {
                            let mut end = rest.len().min(KEY_EVENT_MAX - 2);
                            while !rest.is_char_boundary(end) {
                                end -= 1;
                            }
                            target.send_key(Event::Key(&rest.as_bytes()[..end]));
                            rest = &rest[end..];
                        }
                        println!("[display] the input method typed \"{}\" into window {}", text.escape_debug(), target.id);
                    }
                    _ => println!("[display] the input method's text had no window to go to"),
                }
            }
            Some(Request::Commit(_)) => {}
            // Where a window's caret is (K234): its input method's window
            // follows it.
            Some(Request::Caret { x, y, height }) => {
                if let Some(client) = self.clients[slot].as_mut() {
                    client.caret = Some((x, y, height));
                }
                if self.ime_on && self.ime_target == Some(id) {
                    self.place_input_method();
                }
            }
            // A window asking for attention (K126): its task bar button
            // marked, until it has the focus - not if it has it now.
            // Every move over it, or only a press's (`Window::motion`):
            // kept here (a new display reads it back from the hold) and
            // told the window manager, which decides the hovers.
            Some(Request::Motion(on)) => {
                self.desktop.set_motion(id, on);
                self.keep_window(id);
                self.tell_wm(WmReport::Motion { id, on });
            }
            // How opaque its content is (K231): the nearest step, kept
            // across a restart, and the window drawn again over what is
            // behind it.
            Some(Request::Opacity(asked)) => {
                if self.desktop.set_opacity(id, asked) {
                    self.keep_window(id);
                    if let Some(window) = self.desktop.window(id) {
                        self.damage.add(window.content);
                    }
                }
            }
            Some(Request::Attention) => {
                if self.desktop.focus() != Some(id) {
                    if let Some(client) = self.clients[slot].as_mut() {
                        client.attention = true;
                    }
                    let bar = self.desktop.task_bar();
                    self.damage.add(bar);
                    let title = self.title(id);
                    println!("[display] window {id} \"{}\" asks for attention", core::str::from_utf8(title.as_bytes()).unwrap_or("?"));
                }
            }
            // One of the user's settings (K121): done after the batch,
            // as the shell's `display` command would do it.
            Some(Request::Setting { kind, value }) => {
                if self.settings.len() < 8 {
                    self.settings.push((kind, value));
                }
            }
            // Text to say (K127): from the window with the focus only - one
            // behind it must not talk over the one being used.
            // Said after the display's own words, never over them: the
            // user hears where they are, then what is there.
            Some(Request::Say(text)) => {
                if self.desktop.focus() == Some(id) {
                    self.say_after(&String::from_utf8_lossy(text));
                }
            }
            Some(Request::Title(title)) => {
                if let Some(bar) = self.desktop.set_title(id, title) {
                    self.damage.add(bar);
                    // Its task bar button shows the title too (K40).
                    self.damage.add(self.desktop.task_bar());
                    self.keep_window(id);
                }
            }
            None => {}
        }
        true
    }

    /// A window's Buffer (k229-compose-1): its pixels are the GPU
    /// resource shared as `share`, its proof the one handle with it -
    /// passed to the GPU's driver, which checks the proof and answers
    /// (`gpu_answered`). The window's memory is shown until then. Share
    /// 0: the memory again. Answered Buffered at once when there is no
    /// composition on the GPU here (1) or the request is malformed (2).
    fn buffer(&mut self, slot: usize, share: u32, handles: &[Handle]) {
        let Some(client) = self.clients[slot].as_mut() else {
            for &handle in handles {
                let _ = taaj::close(handle);
            }
            return;
        };
        let (id, was) = (client.id, client.gpu);
        let proof = match *handles {
            [proof] if share != 0 => Some(proof),
            _ => {
                for &handle in handles {
                    let _ = taaj::close(handle);
                }
                None
            }
        };
        // Whatever it had is let go first.
        if was != OnGpu::No {
            client.gpu = OnGpu::No;
            self.screen.unbind(id);
            if let Some(window) = self.desktop.window(id) {
                self.damage.add(window.content);
            }
        }
        let status = match proof {
            None if share == 0 => 1,
            None => 2,
            Some(proof) if self.screen.bind(id, share, proof) => {
                if let Some(client) = self.clients[slot].as_mut() {
                    client.gpu = OnGpu::Asked(share);
                }
                return;
            }
            Some(_) => 1,
        };
        if let Some(client) = &self.clients[slot] {
            client.send(Event::Buffered(status));
        }
    }

    /// What the GPU's driver said on the Hello's channel
    /// (k229-compose-1): a share bound or refused, a share gone, a batch
    /// on the screen - and, if it ended, every window's GPU pixels gone
    /// with it. A window whose pixels change between its memory and the
    /// GPU's is drawn again, and told (Buffered).
    fn gpu_answered(&mut self) {
        let answers = core::mem::take(&mut self.screen.answers);
        let ended = core::mem::take(&mut self.screen.driver_ended);
        let mut presented = None;
        for [kind, window, status, size] in answers {
            match kind {
                virtio::compose::ANSWER_BOUND => {
                    let Some(client) = self.clients.iter_mut().flatten().find(|c| c.id == window) else { continue };
                    // Its memory's texture (k229-blend-2): its program is
                    // told nothing. Kept, the whole of it brought up to
                    // date again (what it drew since the driver's first
                    // copy) and drawn from it; refused, it is composed on
                    // the CPU and not asked again - nor any window, if
                    // the device has no 3D.
                    // An Adopt's answer has bit 8 (gpu.idl), and the size
                    // asked: one for an older Adopt (the window resized
                    // since) or come after the window took another way
                    // is not this one's - the newest Adopt's answer comes.
                    let adopt = status & 0x100 != 0;
                    let status = status & 0xFF;
                    if adopt || client.gpu == OnGpu::MemoryAsked {
                        let (width, height) = (size & 0xFFFF, size >> 16);
                        if !adopt || client.gpu != OnGpu::MemoryAsked || (width, height) != (client.width, client.height) {
                            continue;
                        }
                        if status == 0 {
                            client.gpu = OnGpu::Memory { width, height };
                            client.upload = Some(Rect::new(0, 0, width, height));
                            println!("[display] window {window}: its memory kept as the GPU's texture ({width}x{height})");
                        } else {
                            client.gpu = OnGpu::No;
                            client.texture_refused = true;
                            if status == 5 {
                                self.screen.textures_refused = true;
                            }
                            println!("[display] window {window}: its memory not kept as the GPU's texture ({status}): composed on the CPU");
                        }
                        if let Some(w) = self.desktop.window(window) {
                            self.damage.add(w.content);
                        }
                        continue;
                    }
                    let OnGpu::Asked(share) = client.gpu else { continue };
                    let (width, height) = (size & 0xFFFF, size >> 16);
                    if status == 0 {
                        client.gpu = OnGpu::Yes { share, width, height };
                        client.send(Event::Buffered(0));
                        println!("[display] window {window} composed on the GPU (share {share}, {width}x{height})");
                    } else {
                        client.gpu = OnGpu::No;
                        // 5: the device has no 3D - its memory, as asked of
                        // a display with no GPU composition.
                        client.send(Event::Buffered(if status == 5 { 1 } else { 2 }));
                        println!("[display] window {window}: its share {share} refused by the GPU's driver ({status})");
                    }
                    if let Some(w) = self.desktop.window(window) {
                        self.damage.add(w.content);
                    }
                }
                virtio::compose::ANSWER_UNBOUND => {
                    // `size` is the share's number here.
                    let Some(client) = self.clients.iter_mut().flatten().find(|c| c.id == window && c.gpu.share() == Some(size)) else { continue };
                    client.gpu = OnGpu::No;
                    client.send(Event::Buffered(3));
                    println!("[display] window {window}: its GPU pixels are gone ({status}): its memory shown");
                    if let Some(w) = self.desktop.window(window) {
                        self.damage.add(w.content);
                    }
                }
                virtio::compose::ANSWER_PRESENTED => {
                    let serial = window;
                    presented = Some(match presented {
                        Some(had) if virtio::compose::newer(had, serial) => had,
                        _ => serial,
                    });
                }
                _ => {}
            }
        }
        if ended {
            for client in self.clients.iter_mut().flatten() {
                if client.gpu != OnGpu::No {
                    let memory = client.gpu.memory();
                    client.gpu = OnGpu::No;
                    client.upload = None;
                    // Its memory's texture went too (k229-blend-2): kept
                    // again by the next driver, if it can. Its program
                    // never knew.
                    client.texture_refused = false;
                    if !memory {
                        client.send(Event::Buffered(3));
                    }
                    if let Some(w) = self.desktop.window(client.id) {
                        self.damage.add(w.content);
                    }
                }
            }
        }
        self.release_frames(presented, ended);
    }

    /// Held frame answers given (`gui::compose::release`): the batch they
    /// wait for is shown, they waited long enough, or (`all`) the driver
    /// ended. The time is the driver's word's: when the fence came back.
    fn release_frames(&mut self, presented: Option<u32>, all: bool) {
        let now = taaj::ticks();
        let time = taaj::monotonic_ns();
        for client in self.clients.iter_mut().flatten() {
            let Some(held) = client.frame_held else { continue };
            if all || gui::compose::release(&held, presented, now) {
                client.frame_held = None;
                client.send(Event::Shown { serial: held.asked.serial, outcome: Outcome::Shown, time, refresh: frames::REFRESH_NS });
                self.frames_answered[Outcome::Shown as usize] += 1;
            }
        }
    }

    /// The parts of window `id`'s content inside `area` the GPU draws
    /// (k229-compose-1), each with what is laid over it (k229-blend-1):
    /// none unless it is composed on the GPU, seen, and the screen shows
    /// windows (not the system's own trusted screens - the lock among
    /// them - which no program's pixels may reach, nor a screen gone
    /// dark); the magnifier's view only when `magnified` asks
    /// (`gpu_magnified`). Then its content less whatever is drawn over
    /// it - the frames of the windows above, the menus, the notices,
    /// the drag's label, the animations' outlines, and the arrow when it
    /// is drawn into the screen (`gui::compose::visible`). None also
    /// when too many pieces would be needed: the CPU's picture stays
    /// there.
    ///
    /// Over each piece (k229-blend-1): the window's own grip (K40) and
    /// the shadows of the windows above it (K231; none in high
    /// contrast, as the CPU draws none) - `gui::compose::shades`, laid
    /// over the GPU's picture by the driver with blending. Before this
    /// step the GPU's picture covered both.
    fn gpu_pieces(&self, id: Id, area: Rect, magnified: bool) -> Option<Vec<(Rect, Vec<gui::compose::Shade>)>> {
        if (self.zoom > 1) != magnified || self.trusted.active() || self.blanker.blank() || !self.screen.gpu_composes() {
            return None;
        }
        let client = self.clients.iter().flatten().find(|c| c.id == id)?;
        let (OnGpu::Yes { width, height, .. } | OnGpu::Memory { width, height }) = client.gpu else { return None };
        let window = self.desktop.window(id).filter(|w| !w.hidden())?;
        // The resource's picture where the content is; past it, the CPU's.
        let content = Rect::new(window.content.x, window.content.y, window.content.width.min(width), window.content.height.min(height));
        let inside = content.clip(&area);
        if inside.is_empty() {
            return Some(Vec::new());
        }
        let higher = || self.desktop.stack().skip_while(|w| w.id != id).skip(1).filter(|w| !w.hidden());
        let mut above: Vec<Rect> = higher().map(|w| w.frame()).collect();
        if self.desktop.menu_open() {
            above.push(self.desktop.menu_area());
        }
        if self.desktop.task_list_open() {
            above.push(self.desktop.task_list_area());
        }
        if !self.notices.is_empty() {
            above.push(self.notice_area());
        }
        if let Some(drag) = self.drag.as_ref() {
            above.push(self.drag_rect(drag.label.len(), self.pointer_at));
        }
        above.extend(self.animations.over(self.animated_at));
        above.extend(self.popup_rects());
        if let Some(arrow) = self.screen.arrow_rect() {
            above.push(arrow);
        }
        // The magnifier draws its own arrow into the screen, as big as
        // its view makes it (`present_zoomed`): left out, as generously
        // as the drawn arrow above.
        if magnified {
            let (x, y) = self.pointer_at;
            above.push(Rect::new(x, y, gfx::POINTER_WIDTH as u32 * gfx::SCALE_MAX, gfx::POINTER_HEIGHT as u32 * gfx::SCALE_MAX));
        }
        let pieces = gui::compose::visible(inside, &above)?;
        let theme = &self.theme;
        let colour = |x: i32, y: i32| gui::toolkit::grip_colour(theme, gui::desktop::GRIP as i32, x, y);
        let focus = self.desktop.focus();
        let strength = self.shape.1;
        let shadows: Vec<(Rect, u8)> = if self.contrast { Vec::new() } else { higher().map(|w| (w.frame(), gui::compose::shadow_of(focus == Some(w.id), strength))).filter(|&(_, darkest)| darkest > 0).collect() };
        let over = gui::compose::Over { grip: window.grip().map(|grip| (grip, &colour as &dyn Fn(i32, i32) -> Option<u32>)), shadows: &shadows };
        Some(
            pieces
                .into_iter()
                .map(|piece| {
                    let mut shades = Vec::new();
                    gui::compose::shades(piece, &over, &mut shades);
                    (piece, shades)
                })
                .collect(),
        )
    }

    /// The windows composed on the GPU in `area`, bottom to top, and the
    /// parts of each the GPU draws, with their shades.
    fn gpu_windows(&self, area: Rect) -> Vec<GpuWindow> {
        self.gpu_windows_in(area, false)
    }

    fn gpu_windows_in(&self, area: Rect, magnified: bool) -> Vec<GpuWindow> {
        let mut out = Vec::new();
        if !self.screen.gpu_composes() || !self.clients.iter().flatten().any(|c| matches!(c.gpu, OnGpu::Yes { .. } | OnGpu::Memory { .. })) {
            return out;
        }
        for window in self.desktop.stack() {
            if let Some(pieces) = self.gpu_pieces(window.id, area, magnified).filter(|p| !p.is_empty()) {
                out.push(GpuWindow { id: window.id, content: window.content, opacity: self.gpu_opacity(window), pieces });
            }
        }
        out
    }

    /// How opaque window `window`'s content is drawn now, of 255, as
    /// `compose` draws it (K231): its opacity, a share of it while it
    /// fades in, and solid in high contrast.
    fn gpu_opacity(&self, window: &gui::desktop::Window) -> u8 {
        if self.solid() {
            return 255;
        }
        match self.animations.frame(window.id, self.animated_at).and_then(|frame| frame.fade) {
            Some(share) => (u32::from(window.opacity) * share / animation::ONE) as u8,
            None => window.opacity,
        }
    }

    /// What the GPU draws of the damaged `area`, and where the CPU then
    /// leaves the window's pixels out (k229-blend-2, `Plan`). The CPU
    /// leaves out, in each piece the GPU draws, the window's content and
    /// grip and the shadows of the windows above it - all of which the
    /// GPU draws there, the window itself (opaque, or laid at its
    /// opacity over what lies below) then its shades. So a piece costs
    /// the CPU nothing, and a translucent window is laid over what is
    /// really below it, not over its own picture.
    ///
    /// Only with the arrow on the cursor plane: an arrow drawn into the
    /// screen is put back from the CPU's picture, which would have a
    /// hole where a window is. Nor where a cut would take more than
    /// `gui::compose::PIECES_MAX` pieces. Without holes the CPU draws
    /// every window whole, as before this step, and the GPU only its
    /// opaque ones over that: a translucent one is left to the CPU (laid
    /// again over its own picture it would be too dark).
    fn gpu_plan(&self, area: Rect) -> Plan {
        let mut plan = Plan { windows: self.gpu_windows(area), ..Plan::default() };
        if plan.windows.is_empty() {
            return plan;
        }
        let monitors = self.screen.layout.monitors().len().max(1);
        let blits = plan.windows.iter().map(|w| w.pieces.len()).sum::<usize>() * monitors;
        let planned = self.planned.get() + blits;
        self.planned.set(planned);
        let room = self.screen.blits.len() + planned <= virtio::compose::BLITS_MAX;
        if !room || !self.screen.plane() || !self.leave_out(area, &mut plan) {
            plan.content.clear();
            plan.shadow.clear();
            plan.windows.retain(|w| w.opacity == 255);
        } else {
            plan.holes = true;
        }
        plan
    }

    /// `plan`'s holes worked out for `area`: bottom to top, each window's
    /// shadow left out of the pieces of the GPU's windows below it, and
    /// each GPU window's content and grip out of its own pieces. False
    /// if a cut takes too many pieces.
    fn leave_out(&self, area: Rect, plan: &mut Plan) -> bool {
        let mut below: Vec<Rect> = Vec::new();
        for window in self.desktop.stack() {
            if window.hidden() || window.outer().clip(&area).is_empty() {
                continue;
            }
            if !below.is_empty() {
                let Some(keep) = gui::compose::visible(area, &below) else { return false };
                plan.shadow.push((window.id, keep));
            }
            if let Some(w) = plan.windows.iter().find(|w| w.id == window.id) {
                let holes: Vec<Rect> = w.pieces.iter().map(|(piece, _)| *piece).collect();
                let Some(keep) = gui::compose::visible(area, &holes) else { return false };
                plan.content.push((window.id, keep));
                below.extend(holes);
            }
        }
        true
    }

    /// Windows' memory handed to the GPU's driver to keep as textures
    /// (k229-blend-2): each window shown from its memory (not a GPU
    /// resource of its program's), drawn at scale 1 (its pixels the
    /// desktop's), and not refused before - translucent ones only,
    /// unless `textures_all`.
    fn adopt_windows(&mut self) {
        if !self.screen.textures_wanted() {
            return;
        }
        let Server { clients, screen, desktop, .. } = self;
        for client in clients.iter_mut().flatten() {
            if !screen.textures_all && desktop.window(client.id).is_none_or(|w| w.opacity == 255) {
                continue;
            }
            if client.gpu != OnGpu::No || client.texture_refused || client.scale != 1 || client.shrunk.is_some() || client.width == 0 || client.height == 0 || client.width > 0xFFFF || client.height > 0xFFFF {
                continue;
            }
            if screen.adopt(client.id, client.width, client.height, client.memory) {
                client.gpu = OnGpu::MemoryAsked;
                client.upload = None;
            } else {
                client.texture_refused = true;
            }
        }
    }

    /// What the programs whose memory is a texture drew since the last
    /// batch, to the driver with this one (Upload, k229-blend-2).
    fn take_uploads(&mut self) {
        let Server { clients, screen, .. } = self;
        for client in clients.iter_mut().flatten() {
            if let (OnGpu::Memory { .. }, Some(r)) = (client.gpu, client.upload) {
                client.upload = None;
                let rect = virtio::gpu::Rect { x: r.x.max(0) as u32, y: r.y.max(0) as u32, width: r.width, height: r.height };
                screen.uploads.push(virtio::texture::Upload { window: client.id, rect });
            }
        }
    }

    /// `display bench textures off|on` (k229-blend-2): every window's
    /// memory texture let go and the textures not wanted - the CPU
    /// composes them all again - or wanted again (and none refused
    /// before asked again). The whole screen drawn again either way.
    fn set_textures(&mut self, on: bool) {
        self.screen.textures = on;
        self.screen.textures_all = on;
        for client in self.clients.iter_mut().flatten() {
            if !on && client.gpu.memory() {
                client.gpu = OnGpu::No;
                client.upload = None;
                self.screen.unbind(client.id);
            }
            client.texture_refused = false;
        }
        if on {
            self.screen.textures_refused = false;
        }
        println!("[display] windows' memory {} the GPU's textures", if on { "kept as" } else { "no longer kept as" });
        let screen = self.desktop.screen();
        self.damage.add(screen);
    }

    /// The magnifier's view (K127) with the windows composed on the GPU
    /// in it drawn by the GPU (k229-blend-1): `present_zoomed` copies the
    /// CPU's picture of the desktop round the pointer, each pixel a
    /// square - where a GPU window is, that is its stale memory - and
    /// each visible piece of such a window in the view is then blitted at
    /// the view's scale, its shades over it. The windows drawn, for their
    /// frame answers.
    fn gpu_magnified(&mut self) -> Vec<Id> {
        let mut drawn = Vec::new();
        let Some(view) = self.zoom_view() else { return drawn };
        for w in self.gpu_windows_in(view.desk, true) {
            // A window whose memory is its texture (k229-blend-2) is in
            // the CPU's picture as it is (the magnifier composes without
            // holes): copied from there, not drawn again - a translucent
            // one would be laid over itself. A program's GPU window is
            // blitted opaque, as before translucency.
            if self.clients.iter().flatten().any(|c| c.id == w.id && c.gpu.memory()) {
                continue;
            }
            for (piece, shades) in w.pieces {
                self.screen.gpu_place(w.id, (w.content.x, w.content.y), 255, piece, &shades, &view);
            }
            drawn.push(w.id);
        }
        drawn
    }

    /// A program's answer to `Event::Resize` (K40): its window is now
    /// `width` x `height`, its pixels in the memory that came with it.
    /// Taken only when asked, and only memory big enough; then the old
    /// pixels go, the window takes its new size where its corner is, and
    /// the window manager is told.
    fn resized(&mut self, slot: usize, width: u32, height: u32, handles: &[Handle]) {
        let Some(client) = self.clients[slot].as_mut() else { return };
        let id = client.id;
        let memory = match *handles {
            [memory] if client.resize_asked => memory,
            _ => {
                for &handle in handles {
                    let _ = taaj::close(handle);
                }
                println!("[display] window {id}: a resize that was not asked for, refused");
                return;
            }
        };
        let screen = self.desktop.screen();
        let big_enough = taaj::memory_size(memory).is_ok_and(|size| size >= width as u64 * height as u64 * 4);
        // Drawn at the scale its program last said (desktop-k232-1): the
        // window that big in the desktop's pixels.
        let scale = client.scale_next;
        let (logical_width, logical_height) = gui::screen::logical_of((width, height), scale);
        let shrunk = if scale > 1 { Pixels::new(logical_width, logical_height) } else { None };
        let room = scale == 1 || shrunk.is_some();
        let pixels = (big_enough && room && logical_width <= screen.width && logical_height <= screen.height).then(|| taaj::memory_map(memory, false).ok()).flatten();
        let Some(pixels) = pixels else {
            let _ = taaj::close(memory);
            println!("[display] window {id}: its new pixels cannot be used");
            return;
        };
        let _ = taaj::memory_unmap(client.pixels.cast_mut().cast());
        let _ = taaj::close(client.memory);
        client.pixels = pixels.cast::<u32>().cast_const();
        client.memory = memory;
        // Its old memory's texture let go (k229-blend-2): the new memory
        // is kept anew, at its new size, by `adopt_windows`.
        if client.gpu.memory() {
            client.gpu = OnGpu::No;
            client.upload = None;
            client.texture_refused = false;
            self.screen.unbind(id);
        }
        (client.width, client.height) = (width, height);
        client.resize_asked = false;
        client.scale = scale;
        client.shrunk = shrunk;
        client.shrink(Rect::new(0, 0, width, height));
        let (width, height) = (logical_width, logical_height);
        let response = self.desktop.set_size(id, width, height);
        self.tell_wm(WmReport::Sized { id, width, height });
        // The terminal fitted to a new layout: the window manager's copy
        // was told it before, at its old size - refused there if that
        // was bigger than the new desktop (`Desktop::open`'s TooBig), so
        // Alt+Tab passed it by. Told everything again, now it fits.
        if self.terminal == Some(id) && core::mem::take(&mut self.terminal_refit) {
            self.decided(Decision::Hello);
        }
        if scale > 1 {
            println!("[display] window {id} resized to {width}x{height}, its pixels {}x{} at scale {scale}", width * scale, height * scale);
        } else {
            println!("[display] window {id} resized to {width}x{height}");
        }
        // Its scale kept with it (a display started again reads its
        // pixels at it).
        self.keep_scale(id);
        self.apply(response);
        // Its new pixels, kept in place of the old (K204).
        self.keep_window(id);
    }

    /// Where the drag's label is for the pointer at `pointer`.
    fn drag_rect(&self, label: usize, pointer: (i32, i32)) -> Rect {
        gui::drag::label_rect(pointer, label, (GLYPH_WIDTH + 1) * TEXT_SCALE, 8 * TEXT_SCALE + 10, self.desktop.screen())
    }

    /// A program starts a drag (K233): taken only from the window the
    /// user's held press goes to, one drag at a time, its text within
    /// CLIPBOARD_MAX - else closed, and why logged.
    fn dragged(&mut self, id: Id, length: u32, handles: &[Handle]) {
        let fits = |memory: Handle| length <= gui::protocol::CLIPBOARD_MAX && taaj::memory_size(memory).is_ok_and(|size| size >= u64::from(length));
        // The whole text read once: no control character anywhere in it
        // (`gui::drag::safe` - a dropped newline would be an Enter in a
        // shell), and the label from its start. The memory is sealed by
        // `Window::drag`, but this side checks what it maps, whoever made
        // it. None: not to be taken.
        // Copied, not mapped (memrw-2, K281): at most CLIPBOARD_MAX bytes,
        // one MEMORY_READ, where a mapping's unmap flushed its pages.
        let looked = |memory: Handle| -> Option<Vec<u8>> {
            let mut text = alloc::vec![0u8; length as usize];
            taaj::memory_read_or_map(memory, 0, &mut text).ok()?;
            gui::drag::safe(&text).then(|| gui::drag::label(&text))
        };
        let why = match *handles {
            [memory] if self.pressed == Some(id) && self.drag.is_none() && fits(memory) && looked(memory).is_some() => {
                let label = looked(memory).unwrap_or_default();
                let rect = self.drag_rect(label.len(), self.pointer_at);
                self.damage.add(rect);
                let shown = String::from_utf8_lossy(&label).into_owned();
                println!("[display] window {id} drags {length} bytes: \"{shown}\"");
                self.say(&format!("dragging {shown}"));
                self.drag = Some(Dragged { from: id, memory: Some(memory), length, label, file: None });
                return;
            }
            [_] if self.pressed != Some(id) => "no press of the user's is held in it",
            [_] if self.drag.is_some() => "a drag is under way already",
            [memory] if !fits(memory) => "its text does not fit",
            [_] => "its text has a control character, which a terminal would take as a key",
            _ => "it brought no text",
        };
        for &handle in handles {
            let _ = taaj::close(handle);
        }
        println!("[display] window {id}: a drag refused - {why}");
    }

    /// The press let go (K233): the drag's text, if one is under way, to
    /// the window whose content is under the pointer - not the one it
    /// came from - as a paste. The window under it is found in this
    /// server's copy of the desktop, as the wheel's is.
    fn drop_drag(&mut self) {
        let Some(drag) = self.drag.take() else { return };
        let rect = self.drag_rect(drag.label.len(), self.pointer_at);
        self.damage.add(rect);
        let (x, y) = self.pointer_at;
        let from = drag.from;
        // Where it goes: gui::drag::landing, tested on the host.
        let at = self.desktop.at(x, y);
        let over = match at {
            Some((to, Part::Content)) => self.client(to).map(|c| (to, gui::drag::Target { chooser: c.chooser, drops: c.drops })),
            _ => None,
        };
        let landing = gui::drag::landing(from, over, drag.memory.is_some(), drag.file.is_some());
        match (landing, over) {
            (gui::drag::Landing::Nothing, Some((to, target))) if to != from && target.chooser => {
                drag.let_go();
                println!("[display] drag from window {from}: nothing is dropped on the file chooser's window");
                self.say("nothing dropped");
            }
            // A file, on a window that takes them (desktop-k232-1): that
            // file, as the source opened it - not a path - and its text
            // to no one.
            (gui::drag::Landing::File, Some((to, _))) => {
                let Dragged { memory, file, .. } = drag;
                if let Some(memory) = memory {
                    let _ = taaj::close(memory);
                }
                let Some(file) = file else { return };
                if let Some(client) = self.client(to) {
                    client.send_with(Event::Dropped { writable: file.writable, name: &file.name }, file.handle);
                }
                let title = self.title(to);
                let title = core::str::from_utf8(title.as_bytes()).unwrap_or("?");
                println!("[display] dropped the file \"{}\" ({}) from window {from} on window {to} \"{title}\"", file.name, if file.writable { "writable" } else { "read-only" });
                self.say(&format!("dropped {} on {title}", file.name));
            }
            (gui::drag::Landing::Text, Some((to, _))) => {
                let Dragged { memory, length, file, .. } = drag;
                // A file with it goes to no one: this window takes none.
                if let Some(file) = file {
                    let _ = taaj::close(file.handle);
                    println!("[display] window {to} takes no dropped files: the drag's text pasted, its file given to no one");
                }
                // Exactly a paste's message (`gui::drag::as_paste`), so the
                // window takes it as it takes Ctrl+Shift+V.
                if let (Some(client), Some(memory)) = (self.client(to), memory) {
                    client.send_with(gui::drag::as_paste(length), memory);
                }
                let title = self.title(to);
                let title = core::str::from_utf8(title.as_bytes()).unwrap_or("?");
                println!("[display] dropped {length} bytes from window {from} on window {to} \"{title}\"");
                self.say(&format!("dropped on {title}"));
            }
            // A file alone, on a window that takes no files: refused.
            (gui::drag::Landing::Nothing, Some((to, _))) if to != from => {
                drag.let_go();
                println!("[display] drag from window {from}: window {to} takes no dropped files, nothing dropped");
                self.say("nothing dropped");
            }
            _ => {
                drag.let_go();
                let place = if at.is_some_and(|(to, _)| to == from) { "its own window" } else { "no other window's content" };
                println!("[display] drag from window {from}: let go over {place}, nothing dropped");
                self.say("nothing dropped");
            }
        }
    }

    /// A program adds a file to its drag, or starts one with it
    /// (desktop-k232-1, K233): taken only from the window the user's held
    /// press goes to - as a drag's text is - with its one handle, at most
    /// one file a drag. Else the handle is closed, and why logged.
    fn drag_file(&mut self, id: Id, writable: bool, name: &str, handles: &[Handle]) {
        let allowed = gui::drag::file_taken(id, self.pressed, self.drag.as_ref().map(|drag| (drag.from, drag.file.is_some())));
        let why = match (handles, allowed) {
            ([handle], Ok(())) => {
                let file = DraggedFile { handle: *handle, name: String::from(name), writable };
                match self.drag.as_mut() {
                    Some(drag) => drag.file = Some(file),
                    None => {
                        let label = gui::drag::label(name.as_bytes());
                        let rect = self.drag_rect(label.len(), self.pointer_at);
                        self.damage.add(rect);
                        self.say(&format!("dragging {name}"));
                        self.drag = Some(Dragged { from: id, memory: None, length: 0, label, file: Some(file) });
                    }
                }
                println!("[display] window {id} drags the file \"{name}\" ({})", if writable { "writable" } else { "read-only" });
                return;
            }
            ([_], Err(why)) => why,
            _ => "it brought no file",
        };
        for &handle in handles {
            let _ = taaj::close(handle);
        }
        println!("[display] window {id}: a file's drag refused - {why}");
    }

    /// Escape while dragging (K233): nothing is dropped.
    fn cancel_drag(&mut self) {
        let Some(drag) = self.drag.take() else { return };
        let rect = self.drag_rect(drag.label.len(), self.pointer_at);
        self.damage.add(rect);
        println!("[display] drag from window {}: cancelled by Escape", drag.from);
        drag.let_go();
        self.say("drag cancelled");
    }

    /// A program's picture for the desktop (K231), or with 0 x 0 none:
    /// the theme's background again. Any window may set it - it is drawn
    /// under every window and the panel's band, and the system's own
    /// screen (K125) and the lock draw over it, so it can't pose as them.
    /// A picture that can't be used leaves the old one.
    fn set_wallpaper(&mut self, id: Id, width: u32, height: u32, handles: &[Handle]) {
        let memory = match *handles {
            [memory] => memory,
            _ => {
                for &handle in handles {
                    let _ = taaj::close(handle);
                }
                println!("[display] window {id}: a wallpaper without its pixels, refused");
                return;
            }
        };
        self.take_wall(memory, width, height, Fit::Fill, false, &format!("window {id}"));
    }

    /// DESK_PICTURE (desktop-basics-1): the desktop's picture without a
    /// window - `wallpaper`'s, on any door a window may be opened
    /// through - checked as a window's is.
    fn desk_picture(&mut self, message: &[u8], handles: &[Handle]) {
        let (Some(picture), &[memory]) = (gui::protocol::DeskPicture::decode(message), handles) else {
            for &handle in handles {
                let _ = taaj::close(handle);
            }
            println!("[display] a desktop picture without its pixels, refused");
            return;
        };
        self.take_wall(memory, picture.width, picture.height, picture.fit, true, "wallpaper");
    }

    /// `memory`, `width` x `height` pixels - or, (0, 0), none: the drawn
    /// wallpaper - as the desktop's picture, laid as `fit` says; `from`
    /// for the log. Refused if the memory holds fewer pixels or cannot be
    /// mapped; kept in the hold across a restart.
    fn take_wall(&mut self, memory: Handle, width: u32, height: u32, fit: Fit, xrgb: bool, from: &str) {
        if (width, height) == (0, 0) {
            let _ = taaj::close(memory);
            self.backdrop.set_wall(None);
            if let Some(hold) = &self.hold {
                hold.forget(WALLPAPER_KEPT);
            }
            println!("[display] wallpaper: none, from {from}");
        } else {
            let big_enough = taaj::memory_size(memory).is_ok_and(|size| size >= u64::from(width) * u64::from(height) * 4);
            // Sealed (desktop-basics-1 round 2), as the protocol says: the
            // display draws from these pixels for as long as they are the
            // wallpaper, so nobody may change them under it. MEMORY_SEAL
            // answers Ok for an object sealed already, through any handle;
            // one not yet sealed is sealed here if this handle may (WRITE)
            // and nobody maps it writable - else refused.
            if big_enough && taaj::memory_seal(memory).is_err() {
                let _ = taaj::close(memory);
                println!("[display] {from}: its wallpaper's memory is not sealed, refused");
                return;
            }
            let Some(pixels) = big_enough.then(|| taaj::memory_map(memory, false).ok()).flatten() else {
                let _ = taaj::close(memory);
                println!("[display] {from}: its wallpaper's pixels cannot be used");
                return;
            };
            // The old one unmapped and closed (Wall's drop).
            self.backdrop.set_wall(Some(Wall { memory, pixels: pixels.cast::<u32>().cast_const(), width, height, fit, xrgb }));
            // The fit said for `wallpaper`'s only: a window's is always
            // filled, and its line is as it was (gui64-test reads it).
            let fit = if xrgb { format!(" ({})", fit.word()) } else { String::new() };
            println!("[display] wallpaper {width}x{height}{fit}, from {from}");
        }
        self.keep_wallpaper();
        let screen = self.desktop.screen();
        self.damage.add(screen);
    }

    /// Leaves the display's own state in the hold (desktop-19): high
    /// contrast, the light theme, the screen reader, zoom, acceleration,
    /// the desk shown - kept again at each change, so that a display
    /// started after a crash is as the user left it.
    fn keep_session(&self) {
        let Some(hold) = &self.hold else { return };
        let session = gui::desktop::Session {
            contrast: self.contrast,
            light: self.light,
            reader: self.reader,
            zoom: self.zoom as u8,
            acceleration: self.acceleration,
            desk: self.desktop.desk(),
        };
        hold.keep(SESSION_KEPT, &session.write(), &[]);
    }

    /// The state a display before this one kept (desktop-19), back -
    /// before its windows are, so that each is told it as it comes back.
    /// Zoom and acceleration are the pointer's, set by the caller once
    /// there is one. Bytes that do not read as a session are let go: the
    /// display starts as it always has.
    fn restore_session(&mut self) -> Option<gui::desktop::Session> {
        let hold = self.hold.as_ref()?;
        let (data, handles) = hold.take(SESSION_KEPT)?;
        for handle in handles {
            let _ = taaj::close(handle);
        }
        let Some(session) = gui::desktop::Session::read(&data) else {
            hold.forget(SESSION_KEPT);
            println!("[display] the kept session cannot be read: let go, starting afresh");
            return None;
        };
        println!(
            "[display] session kept across the restart: contrast {}, light {}, reader {}, zoom {}, acceleration {}, desktop {}",
            u8::from(session.contrast),
            u8::from(session.light),
            u8::from(session.reader),
            session.zoom,
            session.acceleration,
            session.desk + 1
        );
        if session.contrast {
            self.set_contrast(true);
        }
        if session.light {
            self.set_light(true, false);
        }
        if session.reader {
            // Its voice is the terminal's, back once it opens its window
            // again; what is said till then is not heard.
            self.set_reader(true);
        }
        if session.desk != 0 {
            let response = self.desktop.switch_desk(session.desk);
            self.apply(response);
        }
        self.acceleration = session.acceleration;
        Some(session)
    }

    /// Leaves the wallpaper in the hold (K204, K231): its sides and its
    /// memory, so that a display started again shows it - the program
    /// that gave it may have ended long before.
    fn keep_wallpaper(&self) {
        let (Some(hold), Some(wall)) = (&self.hold, &self.backdrop.wall) else { return };
        // Its sides, then (desktop-basics-1) its fit and whether it is
        // XRGB8888: ten bytes - a display before it kept eight.
        let mut data = [0u8; 10];
        data[..4].copy_from_slice(&wall.width.to_le_bytes());
        data[4..8].copy_from_slice(&wall.height.to_le_bytes());
        data[8] = wall.fit.code();
        data[9] = u8::from(wall.xrgb);
        hold.keep(WALLPAPER_KEPT, &data, &[wall.memory]);
    }

    /// The wallpaper a display before this one kept, back - checked as a
    /// program's is (sides, memory size, sealed); one that can't be used is let
    /// go, and the theme's background shows.
    fn restore_wallpaper(&mut self) {
        let Some(hold) = &self.hold else { return };
        let Some((data, handles)) = hold.take(WALLPAPER_KEPT) else { return };
        let sides = match data.as_slice() {
            &[a, b, c, d, e, f, g, h] => Some((u32::from_le_bytes([a, b, c, d]), u32::from_le_bytes([e, f, g, h]), Fit::Fill, false)),
            &[a, b, c, d, e, f, g, h, fit, xrgb @ (0 | 1)] => Fit::from_code(fit).map(|fit| (u32::from_le_bytes([a, b, c, d]), u32::from_le_bytes([e, f, g, h]), fit, xrgb == 1)),
            _ => None,
        };
        let pixels = match (sides, handles.as_slice()) {
            (Some((width, height, fit, xrgb)), &[memory])
                if (1..=gui::protocol::SIZE_MAX).contains(&width)
                    && (1..=gui::protocol::SIZE_MAX).contains(&height)
                    && taaj::memory_size(memory).is_ok_and(|size| size >= u64::from(width) * u64::from(height) * 4)
                    && taaj::memory_seal(memory).is_ok() =>
            {
                taaj::memory_map(memory, false).ok().map(|pixels| (width, height, memory, pixels, fit, xrgb))
            }
            _ => None,
        };
        let Some((width, height, memory, pixels, fit, xrgb)) = pixels else {
            hold.forget(WALLPAPER_KEPT);
            for handle in handles {
                let _ = taaj::close(handle);
            }
            println!("[display] the kept wallpaper cannot be used: let go");
            return;
        };
        self.backdrop.set_wall(Some(Wall { memory, pixels: pixels.cast::<u32>().cast_const(), width, height, fit, xrgb }));
        println!("[display] wallpaper {width}x{height}, {}, kept across the restart", fit.word());
        let screen = self.desktop.screen();
        self.damage.add(screen);
    }

    /// Leaves a program's window in the hold (K204), in place of what was
    /// kept of it: its channel, its pixels, and `Window::kept`'s bytes.
    /// Not the terminal's.
    fn keep_window(&self, id: Id) {
        let Some(hold) = &self.hold else { return };
        if self.terminal == Some(id) {
            return;
        }
        let (Some(window), Some(client)) = (self.desktop.window(id), self.client(id)) else { return };
        // Nor the file chooser's (K279): its choice dies with this
        // display, and a window brought back would not be known as the
        // chooser's - the chooser sees its window gone, and gives up.
        if client.chooser {
            return;
        }
        // Nor a third party's (publishers-1): brought back, it would not
        // be known as one, and could be the input method.
        if client.third_party {
            return;
        }
        hold.keep(&kept_name(id), &window.kept(), &[client.channel, client.memory]);
    }

    /// The users' sessions a display before this one had registered
    /// (chooser-session-2), back under their own numbers - before the
    /// windows, which are tagged with them. A session that cannot be
    /// taken back (handles missing, its numbers in use) is let go: its
    /// handles closed, so its log-in sees the hold closed, and its
    /// windows are refused.
    fn restore_sessions(&mut self) {
        let Some(hold) = self.hold.take() else { return };
        // The numbering first (mail 325): above the kept next number and
        // every number still written in the hold, so no new session is
        // given a number a kept window carries.
        let kept_next = hold.take(SESSION_NUMBERS).and_then(|(data, handles)| {
            for handle in handles {
                let _ = taaj::close(handle);
            }
            <[u8; 4]>::try_from(data.as_slice()).ok().map(SessionId::from_le_bytes)
        });
        let mut seen: Vec<SessionId> = hold.list("chooser-session.").iter().filter_map(|name| name.strip_prefix("chooser-session.")?.parse().ok()).collect();
        for name in hold.list("door.") {
            let Some((data, handles)) = hold.take(&name) else { continue };
            for handle in handles {
                let _ = taaj::close(handle);
            }
            if let Some(Door::Session(id)) = door_read(&data) {
                seen.push(id);
            }
        }
        self.routes.resume_numbering(kept_next, seen);
        self.hold = Some(hold);
        self.keep_numbering();
        let Some(hold) = self.hold.take() else { return };
        for name in hold.list("chooser-session.") {
            let Some((_, handles)) = hold.take(&name) else { continue };
            let id = name.strip_prefix("chooser-session.").and_then(|n| n.parse::<SessionId>().ok());
            let restored = match (id, handles.as_slice()) {
                (Some(id), &[door, chooser, hold_end]) => self.routes.restore(id, door, chooser, hold_end).is_ok(),
                _ => false,
            };
            if restored {
                println!("[display] session {} kept across the restart", id.unwrap_or(0));
            } else {
                hold.forget(&name);
                for handle in handles {
                    let _ = taaj::close(handle);
                }
                println!("[display] {name}: not taken back: its windows' file choices are refused");
            }
        }
        self.hold = Some(hold);
    }

    /// The next session number kept in the hold (mail 325).
    fn keep_numbering(&self) {
        if let Some(hold) = &self.hold {
            hold.keep(SESSION_NUMBERS, &self.routes.next_number().to_le_bytes(), &[]);
        }
    }

    /// The windows a display before this one kept (K204), back on the
    /// screen where they were, under the same numbers: their programs
    /// never knew the display had gone. Each program is asked to paint
    /// again - told high contrast is off, as a new display starts - its
    /// pixels are shown meanwhile as they were. A kept window that no
    /// longer fits (its memory too small, its number in use) is let go:
    /// its program finds its window closed, as before K204.
    fn restore_windows(&mut self) {
        // Out of `self` while the windows are put back, and back after.
        let Some(hold) = self.hold.take() else { return };
        let mut restored = 0;
        for name in hold.list("window.") {
            let hold = &hold;
            let Some((data, handles)) = hold.take(&name) else { continue };
            let give_up = |hold: &taaj::hold::Hold, handles: &[Handle]| {
                hold.forget(&name);
                // Its door with it: nothing kept for a window that is gone.
                if let Some(id) = name.strip_prefix("window.").and_then(|n| n.parse::<Id>().ok()) {
                    hold.forget(&door_name(id));
                }
                for &handle in handles {
                    let _ = taaj::close(handle);
                }
            };
            let (Some(id), Some(gui::desktop::Kept { width, height, x, y, closable, minimised, motion, desk, opacity, title }), &[channel, memory]) =
                (name.strip_prefix("window.").and_then(|n| n.parse::<Id>().ok()), gui::desktop::Kept::read(&data), handles.as_slice())
            else {
                give_up(hold, &handles);
                continue;
            };
            let Some(slot) = self.clients.iter().position(Option::is_none) else {
                give_up(hold, &handles);
                continue;
            };
            // Its scale, if its program draws at any (desktop-k232-1):
            // its pixels are that many times the window's size.
            let scale = hold
                .take(&scale_name(id))
                .and_then(|(data, handles)| {
                    for handle in handles {
                        let _ = taaj::close(handle);
                    }
                    data.first().map(|&s| u32::from(s)).filter(|s| (1..=gui::screen::MAX).contains(s))
                });
            let (pixels_width, pixels_height) = (width * scale.unwrap_or(1), height * scale.unwrap_or(1));
            let shrunk = match scale {
                Some(2..) => match Pixels::new(width, height) {
                    Some(shrunk) => Some(shrunk),
                    None => {
                        give_up(hold, &handles);
                        continue;
                    }
                },
                _ => None,
            };
            if !taaj::memory_size(memory).is_ok_and(|size| size >= u64::from(pixels_width) * u64::from(pixels_height) * 4) {
                give_up(hold, &handles);
                continue;
            }
            let Ok(pixels) = taaj::memory_map(memory, false) else {
                give_up(hold, &handles);
                continue;
            };
            let pixels = pixels.cast::<u32>().cast_const();
            let Ok(_) = self.desktop.open_as(id, title, width, height, closable, Some((x, y))) else {
                let _ = taaj::memory_unmap(pixels.cast_mut().cast());
                give_up(hold, &handles);
                continue;
            };
            if minimised {
                self.desktop.minimise(id);
            }
            // Back on its own virtual desktop (K233), not the one shown.
            if desk != self.desktop.desk() {
                self.desktop.send_to_desk(id, desk);
            }
            self.desktop.set_motion(id, motion);
            self.desktop.set_opacity(id, opacity);
            let s = scale.unwrap_or(1);
            let mut client = Client { id, channel, memory, pixels, width: pixels_width, height: pixels_height, held: RefCell::new(Held::new()), resize_asked: false, attention: false, caret: None, chooser: false, third_party: false, frame: None, gpu: OnGpu::No, frame_held: None, scales: scale.is_some(), scale: s, scale_next: s, scale_told: s, shrunk, drops: false, upload: None, texture_refused: false, placed: None };
            client.shrink(Rect::new(0, 0, pixels_width, pixels_height));
            // Told the display's state, as a new window is after
            // `Opened` - every one, on or off: the program may have had
            // it on with the old display, and this one's may differ if
            // its session could not be kept - then asked to draw it all
            // again (desktop-19, `Event::Redraw`: before, a `Contrast`
            // stood in for it, which only `taaj::app`'s programs drew
            // again on).
            client.send(Event::Contrast(self.contrast));
            client.send(Event::Light(self.light));
            client.send(Event::Subpixel(self.subpixel));
            client.send(Event::Accent(self.accent));
            client.send(Event::ReduceMotion(self.reduce_motion));
            client.send(Event::Reader(self.reader));
            client.send(Event::Redraw);
            self.clients[slot] = Some(client);
            // The door it came through, kept with it (chooser-session-2):
            // its choices go where they went. Not kept (or its session's
            // not back), it is not known, and its choices are refused -
            // never given the machine's chooser, which has the whole disk.
            // And its kept door is forgotten then (mail 325): left in the
            // hold, a later restart could find a later session under the
            // same number and give it this window.
            let kept = hold.take(&door_name(id)).and_then(|(data, handles)| {
                for handle in handles {
                    let _ = taaj::close(handle);
                }
                door_read(&data)
            });
            if !self.routes.window_back(id, kept) {
                hold.forget(&door_name(id));
                match kept {
                    Some(_) => println!("[display] window {id}: its session did not come back: its file choices are refused"),
                    None => println!("[display] window {id}: the door it came through was not kept: its file choices are refused"),
                }
            }
            let frame = self.desktop.window(id).map(|window| window.frame()).unwrap_or_default();
            self.tell_wm(WmReport::Existing { id, width, height, closable, x: frame.x, y: frame.y, minimised, desk });
            if motion {
                self.tell_wm(WmReport::Motion { id, on: true });
            }
            println!(
                "[display] window {id} \"{}\" kept across the restart: {width}x{height} at ({}, {})",
                core::str::from_utf8(title).unwrap_or("?"),
                frame.x,
                frame.y
            );
            restored += 1;
        }
        self.hold = Some(hold);
        if restored > 0 {
            self.damage.add(self.desktop.screen());
        }
    }

    /// A window asks for a file (K279): checked, and passed to the file
    /// chooser with a channel of its own for this choice. Refused - the
    /// window told `Refused` - when it has one open already, too many
    /// are open, or there is no chooser. The title and name were checked
    /// as the request was read (`Request::decode`: a plain name only),
    /// and so were the kinds of file it takes (K279, small-power-1).
    fn choose(&mut self, id: Id, save: bool, title: &str, name: &str, kinds: &str) {
        let refuse = |server: &Self, why: &str| {
            if let Some(client) = server.client(id) {
                client.send(Event::Chosen { status: gui::chooser::Status::Refused, name: "" });
            }
            println!("[display] window {id} asks for a file: refused, {why}");
        };
        if self.choices.iter().any(|c| c.app == id) {
            return refuse(self, "it has one open already");
        }
        // The chooser's own window does not ask the chooser.
        if self.client(id).is_some_and(|c| c.chooser) {
            return refuse(self, "it is the file chooser's");
        }
        if self.choices.len() >= CHOICES_MAX {
            return refuse(self, "too many are open");
        }
        // The chooser of the door the window came through
        // (chooser-session-2): the machine's for the machine's door, its
        // session's own for a session's - never another's, and never the
        // machine's for a session's window, even once its session ended
        // or its chooser did.
        let (chooser, door, whose) = match self.routes.begin(id) {
            Route::Machine(chooser) => (chooser, Door::Machine, String::new()),
            Route::Session { session, chooser } => (chooser, Door::Session(session), format!(" of session {session}")),
            Route::Refused(Refusal::NoChooser) => return refuse(self, "there is no file chooser"),
            Route::Refused(Refusal::Ended) => return refuse(self, "its session ended"),
            Route::Refused(Refusal::ChooserGone) => return refuse(self, "its session's file chooser ended"),
            Route::Refused(Refusal::Unknown) => return refuse(self, "whose session it is not known"),
        };
        let given_up = |server: &mut Self, why: &str| {
            server.routes.over(id);
            refuse(server, why);
        };
        let Ok((ours, theirs)) = taaj::channel_create() else { return given_up(self, "no channel for it") };
        let mut message = [0u8; 9 + gui::chooser::TITLE_MAX + gui::chooser::NAME_MAX + gui::chooser::KINDS_TEXT_MAX];
        // The window it names is the one asking - this server's number
        // for it, never anything the program said (review point 2).
        let Some(n) = (gui::chooser::Forward { window: id, save, title, name, kinds }).encode(&mut message) else {
            let _ = taaj::close(ours);
            let _ = taaj::close(theirs);
            return given_up(self, "the request does not fit");
        };
        // The machine's channel outlives a chooser that ends (init keeps
        // it, and starts the chooser again): a request waits there for
        // it. A session's chooser that ended takes nothing.
        if taaj::send(chooser, &message[..n], &[theirs]).is_err() {
            let _ = taaj::close(ours);
            let _ = taaj::close(theirs);
            return given_up(self, "the file chooser's channel did not take it");
        }
        self.choices.push(Choice { app: id, channel: ours, window: None, save, answered: false, door });
        let of = if kinds.is_empty() { String::new() } else { format!(" (kinds {kinds})") };
        println!("[display] window {id} asks for a file to {}{of}: passed to the file chooser{whose}", if save { "save" } else { "open" });
    }

    /// A message on choice `at`'s channel, from the chooser: the OPEN of
    /// its window - which is then the chooser's, protected - or its
    /// answer (CHOSEN, display message 27), passed to the window that
    /// asked with the file. False when the choice is over.
    fn choice_message(&mut self, at: usize) -> bool {
        let channel = self.choices[at].channel;
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let (n, given) = match taaj::receive(channel, &mut message, &mut handles) {
            Ok(received) => received,
            Err(_) => {
                // The chooser ended. Before it answered: failed - and a
                // session's chooser, cancelled (review point 3: nothing
                // is picked, and nothing falls back to the machine's).
                let choice = &self.choices[at];
                if !choice.answered {
                    let status = if choice.door == Door::Machine { gui::chooser::Status::Failed } else { gui::chooser::Status::Cancelled };
                    if let Some(client) = self.client(choice.app) {
                        client.send(Event::Chosen { status, name: "" });
                    }
                    println!("[display] window {}: the file chooser ended before it answered", choice.app);
                }
                self.routes.over(self.choices[at].app);
                return false;
            }
        };
        let handles = &handles[..given];
        if Open::decode(&message[..n]).is_some() && self.choices[at].window.is_none() && !self.choices[at].answered {
            let before: Vec<Id> = self.clients.iter().flatten().map(|c| c.id).collect();
            self.open(&message[..n], handles, false, Door::Machine, None, None);
            let opened = self.clients.iter_mut().flatten().find(|c| !before.contains(&c.id)).map(|client| {
                client.chooser = true;
                client.id
            });
            if let Some(id) = opened {
                if let Some(hold) = &self.hold {
                    hold.forget(&kept_name(id));
                    hold.forget(&door_name(id));
                }
                // Opened on a choice's channel, through no door: it never
                // asks a chooser (it is the chooser's), so no route.
                self.routes.closed(id);
                self.choices[at].window = Some(id);
                println!("[display] window {id} is the file chooser's, for window {}", self.choices[at].app);
            }
            return true;
        }
        let chosen = gui::chooser::Chosen::decode(&message[..n]).filter(|_| !self.choices[at].answered);
        let (status, file) = match (chosen, handles) {
            (Some(chosen), [file]) if chosen.status == gui::chooser::Status::Picked => (chosen, Some(*file)),
            (Some(chosen), []) if chosen.status != gui::chooser::Status::Picked => (chosen, None),
            _ => {
                for &handle in handles {
                    let _ = taaj::close(handle);
                }
                return true; // nothing that means anything: ignored
            }
        };
        // Handed out only while the choice is pending and the window's
        // session lives (chooser-session-2): a late answer of an ended
        // session, or of a chooser taken for gone, is dropped, its file
        // closed.
        //
        // Not reachable today (mail 325, point 5): a choice of an ended
        // session, or of a chooser taken for gone, is taken out of
        // `self.choices` by `end_choices` at that moment - answered
        // Cancelled to the window, its channel told ABANDONED and closed
        // - so no message of it is read here any more; and an unanswered
        // choice still in `self.choices` is always pending in `routes`
        // (`begin` made it so; `close` and `end_choices` drop both). If
        // it ever became reachable (a choice left in `self.choices` past
        // its session's end), dropping the answer alone would leave the
        // window waiting for a choice it believes open, and a save's
        // `NAME.saving` in place: so it is told Cancelled, and the
        // chooser ABANDONED, here too, as `end_choices` does.
        let app = self.choices[at].app;
        if !self.routes.deliver(app) {
            if let Some(file) = file {
                let _ = taaj::close(file);
            }
            if let Some(client) = self.client(app) {
                client.send(Event::Chosen { status: gui::chooser::Status::Cancelled, name: "" });
            }
            let _ = taaj::send(self.choices[at].channel, &[gui::chooser::ABANDONED], &[]);
            println!("[display] window {app}: a late answer of the file chooser dropped: the choice cancelled");
            return false;
        }
        self.routes.over(app);
        let choice = &mut self.choices[at];
        choice.answered = true;
        let (app, save) = (choice.app, choice.save);
        match self.client(app) {
            Some(client) => {
                let event = Event::Chosen { status: status.status, name: status.name };
                match file {
                    Some(file) => client.send_with(event, file),
                    None => client.send(event),
                }
            }
            None => {
                if let Some(file) = file {
                    let _ = taaj::close(file);
                }
            }
        }
        println!("[display] window {app}: the file chooser answered {:?} {}", status.status, status.name);
        // A save stays open until the window says it is done.
        save && file.is_some()
    }

    /// A window is done with the file it was given to save (K279):
    /// told to the chooser, which puts it in place, or removes it.
    fn choice_done(&mut self, id: Id, kept: bool) {
        let Some(at) = self.choices.iter().position(|c| c.app == id && c.save && c.answered) else { return };
        let choice = self.choices.remove(at);
        let _ = taaj::send(choice.channel, &[gui::chooser::DONE, u8::from(kept)], &[]);
        let _ = taaj::close(choice.channel);
        println!("[display] window {id}: its save {}", if kept { "is done" } else { "is given up" });
    }

    /// SESSION (chooser-session-2): a user's session registered by the
    /// log-in - its door, its chooser's requests, its hold - when it came
    /// on the session door (`came_through` Machine; a session's door is
    /// refused), with exactly those three handles. Answered on the hold: registered, with its number,
    /// or why not; refused, all three are closed.
    fn register_session(&mut self, came_through: Door, handles: &[Handle]) {
        let &[door, chooser, hold_end] = handles else {
            for &handle in handles {
                let _ = taaj::close(handle);
            }
            println!("[display] a session refused: not the three handles");
            return;
        };
        let mut answer = [0u8; 5];
        match self.routes.register(came_through, door, chooser, hold_end) {
            Ok(id) => {
                // Its number is never given again, across a restart too
                // (mail 325) - kept first, whatever happens next.
                self.keep_numbering();
                let n = SessionAnswer::Registered(id).encode(&mut answer);
                if taaj::send(hold_end, &answer[..n], &[]).is_err() {
                    // The log-in is gone already: the session ends here.
                    println!("[display] session {id}: its hold did not take the answer");
                    self.end_session(id);
                    return;
                }
                if let Some(hold) = &self.hold {
                    hold.keep(&session_name(id), &[], &[door, chooser, hold_end]);
                }

                println!("[display] session {id} registered: its windows choose through its own file chooser");
            }
            Err(why) => self.refuse_session(&[door, chooser, hold_end], why.why()),
        }
    }

    /// A SESSION refused (`why`, gui::protocol's byte): answered on its
    /// hold if it came with the three handles, and every handle it
    /// brought closed - so its log-in sees the hold closed, and its
    /// chooser its requests end.
    fn refuse_session(&mut self, handles: &[Handle], why: u8) {
        if let &[_, _, hold_end] = handles {
            let mut answer = [0u8; 5];
            let n = SessionAnswer::Refused(why).encode(&mut answer);
            let _ = taaj::send(hold_end, &answer[..n], &[]);
        }
        for &handle in handles {
            let _ = taaj::close(handle);
        }
        println!("[display] a session refused: {}", SessionAnswer::why(why));
    }

    /// A session ended - its hold closed by the log-in (or by the kernel,
    /// the log-in gone): every choice of its windows ends. One not yet
    /// answered is answered Cancelled; its channel told ABANDONED and
    /// closed (a save waiting for Done is removed by the chooser), the
    /// chooser's window for it closed. Its door, chooser channel and hold
    /// closed: its chooser sees its requests end, and exits. Its windows
    /// stay, but their choices are refused from now on.
    fn end_session(&mut self, id: SessionId) {
        let Some((session, _)) = self.routes.end(id) else { return };
        self.shut_doors.retain(|&s| s != id);
        if let Some(hold) = &self.hold {
            hold.forget(&session_name(id));
        }
        for handle in [session.door, session.chooser, session.hold] {
            let _ = taaj::close(handle);
        }
        self.end_choices(Door::Session(id), "its session ended");
        println!("[display] session {id} ended");
    }

    /// Every choice routed through `door` ended (its session, or its
    /// session's chooser, ended): as `end_session` says.
    fn end_choices(&mut self, door: Door, why: &str) {
        while let Some(at) = self.choices.iter().position(|c| c.door == door) {
            let choice = self.choices.remove(at);
            if !choice.answered {
                if let Some(client) = self.client(choice.app) {
                    client.send(Event::Chosen { status: gui::chooser::Status::Cancelled, name: "" });
                }
            }
            let _ = taaj::send(choice.channel, &[gui::chooser::ABANDONED], &[]);
            let _ = taaj::close(choice.channel);
            self.routes.over(choice.app);
            println!("[display] window {}: {why}: the choice cancelled", choice.app);
            if let Some(slot) = choice.window.and_then(|w| self.clients.iter().position(|c| c.as_ref().is_some_and(|c| c.id == w))) {
                self.close(slot);
            }
        }
    }

    /// Something on a session's hold. Most likely the hold closed - the
    /// session ended. The log-in sends one thing there: SESSION_CHOOSER,
    /// its chooser started again after a crash (k279-restart-1). Any
    /// other message is dropped, its handles closed, and the session goes
    /// on (mail 325, point 4: before, any receive error - a message over
    /// the 8 bytes then given, say - was taken as the end).
    fn session_hold(&mut self, id: SessionId, hold_end: Handle) {
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        match taaj::receive(hold_end, &mut message, &mut handles) {
            Ok((n, 1)) if gui::protocol::is_session_chooser(&message[..n]) => self.session_chooser_again(id, hold_end, handles[0]),
            Ok((_, given)) => {
                for &handle in &handles[..given] {
                    let _ = taaj::close(handle);
                }
                println!("[display] session {id}: a message on its hold dropped");
            }
            Err(Error::PeerClosed) => self.end_session(id),
            Err(error) => {
                // Not readable at all (the buffers are the kernel's
                // largest, as in `drop_message`, which says which errors
                // can still come): left queued, it would wake this wait for ever.
                // Fail closed: the session ends, and says why.
                println!("[display] session {id}: its hold could not be read ({error:?}): the session ends");
                self.end_session(id);
            }
        }
    }

    /// SESSION_CHOOSER on session `id`'s hold (k279-restart-1): its
    /// log-in started its chooser again after it ended, and `chooser` is
    /// the new one's requests. Put in the old one's place
    /// (`Routes::chooser_again`): a choice the old one had open is
    /// answered Cancelled (it can never be answered now), its channel
    /// closed, and the session's windows choose through the new one. Kept
    /// in the display's hold in place of the old one, so a display
    /// started again finds the new chooser. Answered on the hold:
    /// `Registered` with the session's number, or why not - then the new
    /// handle is closed, and the new chooser, its requests ended, exits.
    fn session_chooser_again(&mut self, id: SessionId, hold_end: Handle, chooser: Handle) {
        let mut answer = [0u8; 5];
        match self.routes.chooser_again(id, chooser) {
            Ok((old, _)) => {
                let _ = taaj::close(old);
                // The pending windows are the ones `end_choices` finds by
                // their door: each told Cancelled, its channel ABANDONED.
                self.end_choices(Door::Session(id), "its session's file chooser was started again");
                if let (Some(hold), Some(session)) = (&self.hold, self.routes.sessions().iter().find(|s| s.id == id)) {
                    hold.keep(&session_name(id), &[], &[session.door, session.chooser, session.hold]);
                }
                let n = SessionAnswer::Registered(id).encode(&mut answer);
                let _ = taaj::send(hold_end, &answer[..n], &[]);
                println!("[display] session {id}: its file chooser started again: its windows choose through it");
            }
            Err(why) => {
                let _ = taaj::close(chooser);
                let n = SessionAnswer::Refused(why.why()).encode(&mut answer);
                let _ = taaj::send(hold_end, &answer[..n], &[]);
                println!("[display] session {id}: a chooser started again refused: {}", SessionAnswer::why(why.why()));
            }
        }
    }

    /// Something on a session's chooser's requests. The chooser sends
    /// nothing there, so it is most likely its end closed - it ended
    /// (review point 3): its open choices are answered Cancelled, later
    /// ones refused, never the machine's. A message that comes anyway is
    /// dropped (mail 325, point 4).
    fn session_chooser(&mut self, id: SessionId, chooser: Handle) {
        match drop_message(chooser) {
            Ok(()) => {
                println!("[display] session {id}: a message from its file chooser dropped");
                return;
            }
            Err(Error::PeerClosed) => {}
            Err(error) => println!("[display] session {id}: its file chooser's channel could not be read ({error:?}): taken as ended"),
        }
        if self.routes.chooser_ended(id).is_some() {
            self.end_choices(Door::Session(id), "its session's file chooser ended");
            println!("[display] session {id}: its file chooser ended: its windows' choices are refused");
        }
    }

    /// Closes a program's window: its handles, its mapping, its place.
    fn close(&mut self, slot: usize) {
        let Some(client) = self.clients[slot].take() else { return };
        // Its ghost (look-1), made first - its pixels are let go below:
        // its frame and content as they were, fading
        // and shrinking for a moment where it was. Not for a popup (it
        // closes at once, as menus do), a window not shown, one whose
        // pixels the GPU holds (`OnGpu::Yes`: no current image here), nor
        // when windows are not animated; none if the memory is not there.
        // Only the top window's: a ghost is drawn over every window, so
        // one closing behind others (a program ending itself) would show
        // over those in front. Not a full-screen one: its ghost would be
        // its framed self at its desktop place, never seen so.
        let top = self.desktop.stack().filter(|window| !window.hidden()).last().map(|window| window.id);
        let fullscreen = self.fullscreen.is_some_and(|(id, _, _)| id == client.id);
        if client.placed.is_none() && self.animating() && !matches!(client.gpu, OnGpu::Yes { .. }) && top == Some(client.id) && !fullscreen {
            if let Some(window) = self.desktop.window(client.id).filter(|window| !window.hidden()).copied() {
                let frame = window.frame();
                let focused = self.desktop.focus() == Some(client.id);
                let Server { animations, accented: theme, chrome, format, .. } = self;
                let image = client.shown();
                let made = animations.ghost(frame, taaj::monotonic_ns(), |pixels| {
                    let Some(mut surface) = Surface::new(pixels, frame.width, frame.height, frame.width as usize) else { return };
                    // Square: its corners would otherwise be black.
                    look::draw_frame(&mut surface, &window, focused, 0, theme, chrome, format, -frame.x, -frame.y);
                    surface.copy(&image, image.bounds(), window.content.x - frame.x, window.content.y - frame.y);
                });
                if let Some(number) = made {
                    println!("[display] window {} closing: ghost {number}, {}x{}", client.id, frame.width, frame.height);
                }
            }
        }
        // Its GPU pixels let go (k229-compose-1): out of the driver's
        // compositor's context.
        if client.gpu != OnGpu::No {
            self.screen.unbind(client.id);
        }
        let _ = taaj::memory_unmap(client.pixels.cast_mut().cast());
        let _ = taaj::close(client.memory);
        let _ = taaj::close(client.channel);
        println!("[display] window {} closed", client.id);
        // A file it asked for and has not finished with (K279): given up -
        // the chooser leaves the file as it was.
        if let Some(at) = self.choices.iter().position(|c| c.app == client.id) {
            let choice = self.choices.remove(at);
            let _ = taaj::send(choice.channel, &[gui::chooser::ABANDONED], &[]);
            let _ = taaj::close(choice.channel);
            println!("[display] window {}: its file choice given up", client.id);
        }
        // Its door forgotten with it: a later window of the same number
        // is not this one's (chooser-session-2).
        self.routes.closed(client.id);
        // Counted no more against its program (k125-lock-1); and if it
        // covered the screen, the desktop is shown again.
        self.programs.closed(client.id);
        if self.fullscreen.is_some_and(|(id, _, _)| id == client.id) {
            self.fullscreen = None;
            let screen = self.desktop.screen();
            self.damage.add(screen);
            println!("[display] window {} no longer covers the screen (it closed)", client.id);
        }
        // Its press, and a drag it started (K233), end with it: the
        // manager may never send their release, and a later click's
        // release must not drop this window's text.
        if self.pressed == Some(client.id) {
            self.pressed = None;
        }
        if let Some(drag) = self.drag.take_if(|drag| drag.from == client.id) {
            let rect = self.drag_rect(drag.label.len(), self.pointer_at);
            self.damage.add(rect);
            println!("[display] drag from window {}: its window closed, nothing dropped", drag.from);
            drag.let_go();
        }
        // (A popup was never kept.)
        if let Some(hold) = self.hold.as_ref().filter(|_| client.placed.is_none()) {
            hold.forget(&kept_name(client.id));
            hold.forget(&door_name(client.id));
            hold.forget(&scale_name(client.id));
        }
        if self.terminal == Some(client.id) {
            self.terminal = None;
        }
        if self.copy_asked == Some(client.id) {
            self.copy_asked = None;
        }
        // Its animation ends with it, its outline drawn over (K231).
        if let Some(outline) = self.animations.stop(client.id) {
            self.damage.add(outline);
        }
        // A popup (k233-popup-1): not the window manager's, nor in the
        // desktop - only what it covered is drawn again.
        if let Some(rect) = client.placed {
            self.damage.add(gui::desktop::with_shadow(rect));
        } else {
            let response = self.desktop.close(client.id);
            self.tell_wm(WmReport::Closed { id: client.id });
            self.apply(response);
        }
        // The popups and dialogs that end with it (k233-popup-1).
        let ended = self.popups.closed(client.id);
        self.end_popups(ended);
        let dialogs: Vec<Id> = self.desktop.stack().filter(|window| window.parent == Some(client.id)).map(|window| window.id).collect();
        for dialog in dialogs {
            if let Some(slot) = self.clients.iter().position(|c| c.as_ref().is_some_and(|c| c.id == dialog)) {
                println!("[display] window {dialog} ends with window {}, its parent", client.id);
                self.close(slot);
            }
        }
    }

    /// A report to the window manager (K?-window-manager) - after the
    /// ones it had no room for, kept in order (`wm_held`).
    fn tell_wm(&mut self, report: WmReport) {
        let Some(wm) = self.wm else { return };
        let mut message = [0u8; WM_MESSAGE_MAX];
        let length = report.encode(&mut message);
        self.wm_held.send(&message[..length], |message| sent(taaj::send(wm, message, &[])));
    }

    /// The reports the manager had no room for, again; true while any are
    /// still held.
    fn flush_wm(&mut self) -> bool {
        let Some(wm) = self.wm else { return false };
        !self.wm_held.flush(|message| sent(taaj::send(wm, message, &[])))
    }

    /// A decision of the window manager's (K?-window-manager), carried out
    /// on this server's copy of the desktop: the same `Response` - damage,
    /// focus, a delivery, a close - as when this server decided itself.
    fn decided(&mut self, decision: Decision) {
        // The frame before a place, for the decision straight after it
        // only (look-1): the manager's maximise, snap and putting back
        // send their Resize next. A place with no resize (a move, or a
        // maximise whose size did not change) leaves nothing behind for
        // a later key resize to morph from.
        let placed_from = self.placed_from.take();
        let response = match decision {
            // A new manager: told the screen as it is - its size, every
            // window bottom first, where it is, and the focus.
            Decision::Hello => {
                // A new manager, or the screens changed (use_layout says
                // Hello): the popups end, as the design says.
                let ended = self.popups.end_all(gui::popup::PARENT);
                self.end_popups(ended);
                let screen = self.desktop.screen();
                self.tell_wm(WmReport::Reset { width: screen.width, height: screen.height, cascaded: self.desktop.cascaded(), menu: self.menu_rows(), desk: self.desktop.desk() });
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
                        desk: window.desk,
                    });
                }
                let count = windows.iter().flatten().count();
                for report in windows.into_iter().flatten() {
                    self.tell_wm(report);
                }
                // Which of them asked for every move: after them.
                let mut motion = [None; WINDOWS_MAX];
                for (slot, window) in motion.iter_mut().zip(self.desktop.stack().filter(|window| window.motion)) {
                    *slot = Some(window.id);
                }
                for id in motion.into_iter().flatten() {
                    self.tell_wm(WmReport::Motion { id, on: true });
                }
                // Which are dialogs, and whose (k233-popup-1).
                let mut dialogs = [None; WINDOWS_MAX];
                for (slot, window) in dialogs.iter_mut().zip(self.desktop.stack().filter(|window| window.parent.is_some())) {
                    *slot = window.parent.map(|parent| (window.id, parent));
                }
                for (id, parent) in dialogs.into_iter().flatten() {
                    self.tell_wm(WmReport::Transient { id, parent });
                }
                if let Some(id) = self.desktop.focus() {
                    self.tell_wm(WmReport::Focused { id });
                }
                println!("[display] a window manager said hello: told it {count} windows");
                return;
            }
            // Where a window is, and whether it is put away, kept as it
            // changes (K204) - not at each step of a drag: at its end.
            Decision::Place { id, x, y } => {
                // Where it was (look-1): a resize that follows may be a
                // maximise, a snap or a putting back - `Decision::Resize`
                // morphs from here.
                self.placed_from = self.desktop.window(id).map(|window| (id, window.frame()));
                let response = self.desktop.place(id, x, y);
                self.keep_window(id);
                // On another monitor, maybe (desktop-k232-1): its scale.
                // Not at every step across a seam - `window_scale`'s
                // margin - so it is redrawn once, well past it.
                self.rescale(id, false);
                response
            }
            Decision::Raise { id } => self.desktop.bring_to_top(id),
            Decision::Focus { id } => {
                // A window has the keys: the desk's icons not.
                self.desk_clear();
                self.desktop.focus_on(id)
            }
            Decision::Deliver { id, x, y, buttons } => Response { deliver: Some((id, x, y, buttons)), ..Response::default() },
            // Held: only the batch's last is sent (`send_hover`).
            Decision::Hover { id, x, y } => {
                self.hover = Some((id, x, y));
                return;
            }
            // The system's terminal's close box, or Alt+F4 on it
            // (ui-polish-1): put away, not closed - its task button or
            // Alt+Tab brings it back (the Terminal icon opens another).
            Decision::Close { id } if Some(id) == self.terminal => {
                println!("[display] the terminal's close: put away, not closed");
                if self.desktop.focus() != Some(id) {
                    let focused = self.desktop.focus_on(id);
                    self.apply(focused);
                    self.tell_wm(WmReport::Focused { id });
                }
                self.tell_wm(WmReport::Shortcut(Shortcut::Minimise));
                return;
            }
            Decision::Close { id } => Response { close: Some(id), ..Response::default() },
            Decision::Moved { id, x, y } => {
                self.keep_window(id);
                Response { moved: Some((id, x, y)), ..Response::default() }
            }
            Decision::Minimise { id } => {
                let response = self.desktop.minimise(id);
                self.keep_window(id);
                self.animate(id, Kind::Minimise);
                response
            }
            Decision::Restore { id } => {
                let response = self.desktop.restore(id);
                self.keep_window(id);
                self.animate(id, Kind::Restore);
                response
            }
            // The panel's menu (K119).
            // The list of the windows with no task bar button
            // (many-windows-2): said as the menu is - how many, and the
            // first, which is chosen.
            Decision::TaskList { open } => self.show_task_list(open),
            Decision::Menu { open } => {
                println!("[display] menu {}", if open { "opened" } else { "closed" });
                // Its looks kept for the next opening (look-2): the glass
                // checked again, and made again if what is under it
                // changed, once the display is idle.
                if !open {
                    self.menu_prep_at = Some(taaj::ticks() + MENU_PREP_TICKS);
                }
                // Over the windows: their popups end (k233-popup-1).
                if open {
                    let ended = self.popups.end_all(gui::popup::PARENT);
                    self.end_popups(ended);
                }
                if open {
                    self.desk_clear();
                    self.menu_hover = None;
                    self.search.clear();
                    // What is installed now (K275): a package put in use
                    // since the last time is in it.
                    self.read_menu();
                    // And the power group as it is now (desktop-basics-1):
                    // Sleep once power has said, the rows the screen has.
                    self.refresh_power();
                    self.close_desk_menu();
                    // Its entries with the digit that starts each - the
                    // rows shown; the search reaches the rest.
                    let mut said = String::from(gui::intl::tr!("Menu."));
                    // As many as the screen shows (ui-polish-1), a digit
                    // for the first nine only - the digits that choose.
                    let shown = self.desktop.menu_rows().min(self.menu.len());
                    for (n, entry) in self.menu.iter().take(shown).enumerate() {
                        // A group's name before its first (ui-polish-1).
                        if gui::apps::starts_group(&self.menu, n) {
                            said.push_str(&format!(" {}:", entry.category.label()));
                        }
                        if n < 9 {
                            said.push_str(&format!(" {}, {}.", n + 1, entry.shown()));
                        } else {
                            said.push_str(&format!(" {}.", entry.shown()));
                        }
                    }
                    self.say(&said);
                    // Its looks made now, on the press (look-2): its glass,
                    // if it was not made ahead or what is under it changed
                    // since, its rows' icons as read above, the fade's
                    // buffers - its first frame then only lays them.
                    if self.desktop.menu_rows() > 0 {
                        self.menu_looks(true);
                    }
                } else {
                    self.hush();
                }
                // Fading in (look-1) from now, its glass ready; closed, at
                // once.
                if open && self.animating() && self.desktop.menu_rows() > 0 {
                    let area = self.desktop.menu_area();
                    self.animations.start_fade(Faded::Menu, area, taaj::monotonic_ns());
                } else {
                    self.animations.stop_fade(Faded::Menu);
                }
                self.desktop.set_menu(open)
            }
            // A row of the menu: the program it shows, which the search
            // may have changed (K233) - a row that shows nothing, nothing.
            Decision::Launch { entry } => {
                match self.search.program(&self.menu, usize::from(entry)) {
                    Some(program) => self.launch(program as u8),
                    None => println!("[display] menu: row {} shows no program", entry + 1),
                }
                return;
            }
            Decision::KeyMode { on } => {
                let said = if on { "moving or resizing by keys: arrows, Enter, Escape" } else { "moving or resizing by keys ended" };
                println!("[display] {said}");
                self.say(said);
                self.key_mode = on;
                return;
            }
            // Virtual desktops (K233): this copy follows the manager's.
            Decision::Desk { desk } => {
                let response = self.desktop.switch_desk(desk);
                self.keep_session();
                println!("[display] desktop {} of {}", desk + 1, gui::desktop::DESKS);
                self.say(&format!("desktop {}", desk + 1));
                response
            }
            Decision::SendToDesk { id, desk } => {
                println!("[display] window {id} to desktop {}", desk + 1);
                let response = self.desktop.send_to_desk(id, desk);
                // Its desk kept (K204): a display started again puts it
                // back there.
                self.keep_window(id);
                response
            }
            // Its program is asked to draw at that size (K40); the window
            // takes it when the program answers (`resized`).
            Decision::Resize { id, width, height } => {
                // Maximised, snapped or put back (look-1): the manager
                // placed it, then asks this size - an outline from the
                // frame before the place to the one this size makes, if
                // either fills a part of the screen (a key resize or a
                // place of a new window does not).
                let before = placed_from.filter(|&(placed, _)| placed == id).map(|(_, frame)| frame);
                if let (Some(from), Some(at)) = (before, self.desktop.window(id).map(|window| window.frame())) {
                    let to = Rect::new(at.x, at.y, width + 2 * BORDER, height + TITLE_HEIGHT + 2 * BORDER);
                    if self.desktop.fills(from) || self.desktop.fills(to) {
                        self.morph(id, from, to);
                    }
                }
                // At its scale (desktop-k232-1): the manager's size is
                // the desktop's.
                let told = self.clients.iter().flatten().find(|client| client.id == id).map(|client| client.scale_told);
                if let Some(scale) = told {
                    self.ask_size(id, (width, height), scale);
                }
                return;
            }
        };
        self.apply(response);
    }

    /// The frosted menu's damage made whole (look-1): see the main
    /// loop, where it is done before each frame.
    fn menu_whole(&mut self) {
        if self.desktop.menu_open() && self.menu_frosted() {
            let menu = self.desktop.menu_area();
            for _ in 0..16 {
                let partial = self.damage.rects().iter().copied().find(|rect| !rect.clip(&menu).is_empty() && rect.clip(&menu) != menu);
                let Some(rect) = partial else { break };
                self.damage.add(rect.union(&menu));
            }
        }
    }

    /// One frame of the animations running, as the main loop draws it
    /// on the CPU (look-2, for `animation_bench`): advanced to now, the
    /// damage composed and sent to the screen - without the GPU's plan,
    /// its blits and uploads, which the bench's vga boots have none of.
    /// How long it took.
    fn animation_frame(&mut self) -> (u64, Spent) {
        let now = taaj::monotonic_ns();
        self.animated_at = now;
        self.spent = Spent { on: true, ..Spent::default() };
        let Server { animations, desktop, damage, .. } = self;
        animations.advance(now, |id| desktop.window(id).filter(|window| !window.hidden()).map(|window| window.content), &mut |rect| damage.add(rect));
        self.fades_ended();
        self.menu_whole();
        self.flush();
        self.screen.flush();
        let took = taaj::monotonic_ns().saturating_sub(now);
        self.settle_menu_glass();
        (took, core::mem::take(&mut self.spent))
    }

    /// The start menu's fade timed (look-2): OPENINGS openings, each
    /// frame drawn as the main loop draws it, a tick apart; the first
    /// frame of each - the menu's whole drawing, its blur with it - and
    /// the rest apart. Every other opening after what lies under the
    /// menu changed: the terminal put under it, moved by a pixel.
    fn animation_bench(&mut self, pings: Option<Handle>) {
        if !self.animating() {
            println!("[display] compose-bench: animations are off: no animation timed");
            return;
        }
        const OPENINGS: usize = 40;
        let frosted = self.menu_frosted();
        let menu = self.desktop.menu_area();
        let terminal = self.terminal.and_then(|id| self.desktop.window(id).map(|window| (id, window.frame())));
        let (mut same, mut changed, mut rest) = (Vec::new(), Vec::new(), Vec::new());
        // The opening frames' parts: to the screen, the menu, its blur.
        let mut parts = [Vec::new(), Vec::new(), Vec::new()];
        // The press itself, before the fade's first frame (look-2: the
        // menu's looks made there, its glass if what is under changed).
        let mut pressed = Vec::new();
        for n in 0..OPENINGS {
            if n % 2 == 1 {
                if let Some((id, _)) = terminal {
                    let response = self.desktop.place(id, menu.x + 100 + (n / 2 % 2) as i32, menu.y + 60);
                    self.apply(response);
                }
            }
            self.flush();
            self.screen.flush();
            let press = taaj::monotonic_ns();
            self.decided(Decision::Menu { open: true });
            pressed.push(taaj::monotonic_ns().saturating_sub(press));
            let mut first = true;
            while !self.animations.is_empty() {
                let (took, spent) = self.animation_frame();
                if first {
                    for (part, ns) in parts.iter_mut().zip([spent.present, spent.menu, spent.frost]) {
                        part.push(ns);
                    }
                }
                // Without a terminal nothing was moved under it: counted as same.
                match (first, n % 2 == 1 && terminal.is_some()) {
                    (true, false) => same.push(took),
                    (true, true) => changed.push(took),
                    (false, _) => rest.push(took),
                }
                first = false;
                if let Some(channel) = pings {
                    taaj::answer_pings(channel);
                }
                taaj::sleep_until_ns(self.animated_at + animation::FRAME);
            }
            self.decided(Decision::Menu { open: false });
            self.flush();
            self.screen.flush();
        }
        if let Some((id, frame)) = terminal {
            let response = self.desktop.place(id, frame.x, frame.y);
            self.apply(response);
            self.flush();
        }
        let look = if frosted { "frosted" } else { "solid" };
        println!("[display] compose-bench: the {look} menu's opening frame ({}x{}), nothing under it changed: {}", menu.width, menu.height, summary(&mut same));
        println!("[display] compose-bench: the {look} menu's opening frame, what is under it changed: {}", summary(&mut changed));
        println!("[display] compose-bench: the {look} menu's later frames: {}", summary(&mut rest));
        println!("[display] compose-bench: the {look} menu's press, before its first frame: {}", summary(&mut pressed));
        for (part, name) in parts.iter_mut().zip(["the back buffer to the screen", "the menu drawn", "its blur"]) {
            println!("[display] compose-bench: the menu's opening frames, {name}: {}", summary(part));
        }
    }

    /// Everything damaged, to the screen.
    fn flush(&mut self) {
        let damage = core::mem::take(&mut self.damage);
        for rect in damage.rects() {
            self.compose(*rect);
        }
    }

    /// The damage drawn as a frame draws it (k229-blend-2): what the
    /// windows' programs drew uploaded, each rectangle left to the GPU
    /// where its windows are (`gpu_plan`) and composed on the CPU
    /// elsewhere - the bench's way to time that path (the main loop does
    /// the same, with the arrow and the magnifier between).
    fn flush_on_gpu(&mut self) {
        self.take_uploads();
        self.planned.set(0);
        let damage = core::mem::take(&mut self.damage);
        for rect in damage.rects() {
            self.draw_area(*rect);
        }
    }

    /// `rect` drawn as a frame draws it: only blitted if an opaque
    /// window's piece is all of it, else composed leaving out the GPU's
    /// pieces, and the GPU's windows drawn over it. The windows drawn.
    fn draw_area(&mut self, rect: Rect) -> Vec<Id> {
        let area = rect.clip(&self.desktop.screen());
        let plan = self.gpu_plan(area);
        let whole = plan.holes && plan.windows.iter().any(|w| w.opacity == 255 && w.pieces.len() == 1 && w.pieces[0].0 == area);
        if whole {
            self.screen.gpu_show(area);
        } else {
            self.compose_with(rect, &plan);
        }
        self.blit_plan(plan)
    }

    /// The GPU's windows of `plan` drawn (Blit records, and their
    /// shades): the windows drawn.
    fn blit_plan(&mut self, plan: Plan) -> Vec<Id> {
        let mut drawn = Vec::new();
        for w in plan.windows {
            for (piece, over) in w.pieces {
                self.screen.gpu_blit(w.id, w.content.x, w.content.y, w.opacity, piece, &over);
            }
            drawn.push(w.id);
        }
        drawn
    }

    /// Window `id`'s program drew `rect` of it (in its own pixels), as a
    /// Damage says (k229-blend-2's bench: what a program's damage does
    /// to its texture, without the program).
    fn drawn_by(&mut self, id: Id, rect: Rect) {
        if let Some(client) = self.clients.iter_mut().flatten().find(|c| c.id == id && c.gpu.memory()) {
            client.upload = Some(client.upload.map_or(rect, |had| had.union(&rect)));
        }
    }

    /// The desktop benchmark (K114, `display bench`): one composition of
    /// the whole screen - the most a frame can cost - and the terminal
    /// dragged by its title bar a pixel at a time, 100 to the right and
    /// back, each step through the same code a mouse's drag goes
    /// through (`Desktop::pointer`, the damage, the compositions). The
    /// drag's rate is what composing can do, not what a mouse sends:
    /// QEMU's mouse moves come far slower. The terminal ends where it
    /// was; the arrow is put back.
    fn bench(&mut self, mouse: &mut Mouse, pings: Option<Handle>) {
        let drawn = self.screen.arrow_drawn(&mouse.arrow);
        self.screen.hide_arrow(&mut mouse.arrow);

        // init's pings answered between the bench's steps (k229-1): the
        // bench runs inside one batch of the main loop, which answers
        // them only between batches, and init replaces a display that
        // has not answered for 2 s - under TCG on 4 CPUs the drag alone
        // took longer (a poll, a microsecond, against a frame's
        // hundreds).
        let answer = |pings: Option<Handle>| {
            if let Some(channel) = pings {
                let _ = taaj::answer_pings(channel);
            }
        };
        // On a virtio GPU: what was flushed before the bench, apart.
        self.screen.report(0);
        const TIMES: usize = 21;
        let mut took = [0u64; TIMES];
        for time in took.iter_mut() {
            let start = taaj::monotonic_ns();
            self.compose(self.desktop.screen());
            *time = taaj::monotonic_ns() - start;
            // To the GPU, if there is one - outside the composition's
            // time. And init's pings, as after each step below.
            self.screen.flush();
            answer(pings);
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
        println!("[display] since it started: {} batches drew the screen, {} had a window's damage wait for the next tick (display-frame-1)", self.frames, self.held);
        let [throttled, shown, discarded] = self.frames_answered;
        println!("[display] frame requests answered: {shown} shown, {throttled} throttled (not seen), {discarded} discarded (window-frames-1)");
        // On a virtio GPU, what those cost the driver: each composition
        // is the whole screen copied to the host.
        self.screen.report(1);

        const STEPS: i32 = 100;
        let Some(frame) = self.terminal.and_then(|id| self.desktop.window(id)).map(|window| window.frame()) else {
            println!("[display] no terminal's window to drag");
            if drawn {
                self.screen.show_arrow(&mut mouse.arrow, mouse.x, mouse.y);
            }
            return;
        };
        // On the title bar, clear of the close box at its right end.
        let (x, y) = (frame.x + 60, frame.y + (BORDER + TITLE_HEIGHT / 2) as i32);
        let start = taaj::monotonic_ns();
        let step = |server: &mut Server, x: i32, buttons: u8| {
            let response = server.desktop.pointer(x, y, buttons);
            server.apply(response);
            server.flush();
            server.screen.flush();
            answer(pings);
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
        self.screen.report(2);

        // Two small changes at opposite corners each frame - an arrow at
        // one, a clock at the other (gpu-2): on a virtio GPU, two small
        // copies to the host, where one rectangle joining them was the
        // whole screen.
        const CORNER: u32 = 16;
        let start = taaj::monotonic_ns();
        for _ in 0..STEPS {
            self.compose(Rect::new(0, 0, CORNER, CORNER));
            self.compose(Rect::new(screen.width as i32 - CORNER as i32, screen.height as i32 - CORNER as i32, CORNER, CORNER));
            self.screen.flush();
        }
        let elapsed = (taaj::monotonic_ns() - start).max(1);
        println!(
            "[display] two corners changed each frame: {STEPS} frames in {} us, {} frames/s",
            elapsed / 1000,
            STEPS as u64 * 1_000_000_000 / elapsed
        );
        self.screen.report(3);

        // The pointer moved a pixel at a time, 100 to the right and back
        // (k229-1): what each move costs to show the arrow - the
        // display's CPU (this process's, not the time between moves),
        // and on a virtio GPU what its driver did for it (part 4). Only
        // the arrow's own work, as the main loop does it on a move:
        // what a move tells the window manager is not part of it. A
        // tick's sleep after each move, as moves come from a mouse: the
        // driver runs between them, and each move is a batch of its own
        // - not 200 joined because the channel filled. Two seconds in
        // all: init's pings answered meanwhile, as `display deaf` does,
        // or it takes the display for stuck and replaces it.
        let (home, was) = ((mouse.x, mouse.y), self.pointer_at);
        let cpu = taaj::process_cpu_ns();
        for dx in (1..=STEPS).chain((0..STEPS).rev()) {
            mouse.x = home.0 + dx;
            self.pointer_at = (mouse.x, mouse.y);
            self.screen.hide_arrow(&mut mouse.arrow);
            self.flush();
            self.screen.show_arrow(&mut mouse.arrow, mouse.x, mouse.y);
            self.screen.flush();
            taaj::sleep(1);
            answer(pings);
        }
        let moves = 2 * STEPS as u64;
        let used = taaj::process_cpu_ns().saturating_sub(cpu);
        println!(
            "[display] the pointer moved {moves} times: {} ns of the display's CPU a move ({})",
            used / moves,
            if self.screen.plane() { "on the GPU's cursor plane" } else { "the arrow drawn into the screen" }
        );
        self.screen.report(4);
        (mouse.x, mouse.y) = home;
        self.pointer_at = was;
        self.screen.put_arrow_away(&mut mouse.arrow);

        if drawn {
            self.screen.show_arrow(&mut mouse.arrow, mouse.x, mouse.y);
        }
    }

    /// The composition benchmark (k229-measure-1, `display bench
    /// compose`): what composing in software costs on this screen - the
    /// baseline every step of K229 (the screen drawn by the GPU) is
    /// compared with (docs/design/k229-gpu-screen.md, step 2). Apart
    /// from `bench` (K114), whose lines the deskbench test reads.
    ///
    /// Each part is timed frame by frame and printed as the least, the
    /// median and the 99th percentile - a frame's cost, not an average
    /// that hides the slow ones. The parts, with every window solid and
    /// then every window's content translucent (199 of 255, desktop-17's
    /// blend), the opacities put back after:
    ///   - the whole screen composed and presented (the most a frame
    ///     costs);
    ///   - the back buffer to the screen alone (`Screen::present`), so
    ///     that composing and copying can be told apart;
    ///   - one line of the terminal (a band of its content's width, 18
    ///     pixels high: what a printed line damages when nothing scrolls);
    ///   - the terminal's whole content (what a scrolling `cat` damages);
    ///   - the terminal dragged a pixel at a time, 100 right and back,
    ///     each frame as a mouse's drag (`Desktop::pointer`, the damage,
    ///     the compositions).
    /// On a virtio GPU, the driver reports after each part what its
    /// uploads cost (TRANSFER_TO_HOST_2D and RESOURCE_FLUSH, `report`),
    /// parts numbered from 10 so as not to meet `bench`'s.
    ///
    /// It takes seconds (a translucent frame at 1920x1080 is ~5 ms, and
    /// there are ~1,800 frames), longer than init waits for a ping (2 s):
    /// init's pings are answered after each frame, outside its time -
    /// the first run was stopped as hung half-way.
    fn compose_bench(&mut self, mouse: &mut Mouse, pings: Option<Handle>) {
        let drawn = mouse.arrow.shown().is_some();
        self.screen.hide_arrow(&mut mouse.arrow);
        self.screen.report(0);
        let screen = self.desktop.screen();
        let shown: Vec<(Id, u8)> = self.desktop.stack().filter(|window| !window.hidden()).map(|window| (window.id, window.opacity)).collect();
        let content: u64 = self.desktop.stack().filter(|window| !window.hidden()).map(|window| window.content.clip(&screen)).map(|r| u64::from(r.width) * u64::from(r.height)).sum();
        let scale = self.screen.layout.monitors().first().map_or(1, |m| m.scale);
        println!(
            "[display] compose-bench: a {}x{} screen, the desktop {}x{} (each pixel {scale}x{scale}), {} windows, their content {}% of the desktop",
            self.screen.fb.width,
            self.screen.fb.height,
            screen.width,
            screen.height,
            shown.len(),
            content * 100 / (u64::from(screen.width) * u64::from(screen.height)).max(1)
        );
        let terminal = self.terminal.and_then(|id| self.desktop.window(id)).map(|window| (window.frame(), window.content));
        let mut part = 10;
        for translucent in [false, true] {
            let look = if translucent { "translucent" } else { "solid" };
            if translucent {
                for &(id, _) in &shown {
                    self.desktop.set_opacity(id, 199);
                }
            }
            let mut took = self.frames(FRAMES, pings, |server| server.compose(screen));
            println!("[display] compose-bench: {look}, the whole screen: {}", summary(&mut took));
            self.screen.report(part);
            part += 1;
            if !translucent {
                let mut took = self.frames(FRAMES, pings, |server| {
                    let Server { back, screen: to, .. } = server;
                    to.present(&back.image(), screen);
                });
                println!("[display] compose-bench: the back buffer to the screen alone: {}", summary(&mut took));
                self.screen.report(part);
                part += 1;
            }
            let Some((frame, inside)) = terminal else {
                println!("[display] compose-bench: no terminal's window: no line, scroll or drag");
                continue;
            };
            let line = Rect::new(inside.x, inside.y + inside.height as i32 - 18, inside.width, 18);
            let mut took = self.frames(FRAMES, pings, |server| server.compose(line));
            println!("[display] compose-bench: {look}, a line of the terminal ({}x18): {}", inside.width, summary(&mut took));
            self.screen.report(part);
            part += 1;
            let mut took = self.frames(FRAMES, pings, |server| server.compose(inside));
            println!("[display] compose-bench: {look}, the terminal's content ({}x{}): {}", inside.width, inside.height, summary(&mut took));
            self.screen.report(part);
            part += 1;
            // As `bench`'s drag: on the title bar, clear of the close box.
            const STEPS: i32 = 100;
            let (x, y) = (frame.x + 60, frame.y + (BORDER + TITLE_HEIGHT / 2) as i32);
            let step = |server: &mut Server, x: i32, buttons: u8| {
                let response = server.desktop.pointer(x, y, buttons);
                server.apply(response);
                server.flush();
            };
            step(self, x, LEFT);
            self.screen.flush();
            let mut moves = (1..=STEPS).chain((0..STEPS).rev());
            let mut took = self.frames(2 * STEPS as usize, pings, |server| {
                if let Some(dx) = moves.next() {
                    step(server, x + dx, LEFT);
                }
            });
            step(self, x, 0);
            self.screen.flush();
            println!("[display] compose-bench: {look}, the terminal dragged a pixel a frame: {}", summary(&mut took));
            self.screen.report(part);
            part += 1;
        }
        for &(id, opacity) in &shown {
            self.desktop.set_opacity(id, opacity);
        }
        self.compose_bench_gpu(pings, part);
        self.animation_bench(pings);
        self.compose(screen);
        if drawn {
            self.screen.show_arrow(&mut mouse.arrow, mouse.x, mouse.y);
        }
        self.screen.flush();
        println!("[display] compose-bench: done");
    }

    /// The bench's parts on the GPU (k229-blend-2), when the terminal's
    /// memory is the GPU's texture: a line of the terminal and its whole
    /// content as its program's damage makes them (uploaded by the
    /// driver, blitted, nothing composed on the CPU), the terminal's
    /// content translucent (199: composed below it, laid over by the
    /// GPU), and the terminal dragged - each frame through the path the
    /// main loop takes (`draw_area`), timed on the display's side; the
    /// driver reports after each what it cost there (its uploads too).
    /// The same parts above, on the CPU, are the numbers to compare.
    fn compose_bench_gpu(&mut self, pings: Option<Handle>, mut part: u32) {
        let Some(id) = self.terminal else { return };
        if !self.clients.iter().flatten().any(|c| c.id == id && matches!(c.gpu, OnGpu::Memory { .. })) {
            println!("[display] compose-bench: the terminal's memory is not the GPU's texture: no parts on the GPU");
            return;
        }
        let Some((frame, inside)) = self.desktop.window(id).map(|window| (window.frame(), window.content)) else { return };
        let opacity = self.desktop.window(id).map_or(255, |w| w.opacity);
        let line = Rect::new(inside.x, inside.y + inside.height as i32 - 18, inside.width, 18);
        // The line and the content in the terminal's own pixels.
        let own = |r: Rect| r.offset(-inside.x, -inside.y);
        for (look, see_through) in [("solid", false), ("translucent", true)] {
            if see_through {
                self.desktop.set_opacity(id, 199);
            }
            let mut took = self.frames(FRAMES, pings, |server| {
                server.drawn_by(id, own(line));
                server.damage.add(line);
                server.flush_on_gpu();
            });
            println!("[display] compose-bench: on the GPU, {look}, a line of the terminal ({}x18): {}", inside.width, summary(&mut took));
            self.screen.report(part);
            part += 1;
            let mut took = self.frames(FRAMES, pings, |server| {
                server.drawn_by(id, own(inside));
                server.damage.add(inside);
                server.flush_on_gpu();
            });
            println!("[display] compose-bench: on the GPU, {look}, the terminal's content ({}x{}): {}", inside.width, inside.height, summary(&mut took));
            self.screen.report(part);
            part += 1;
        }
        self.desktop.set_opacity(id, opacity);
        const STEPS: i32 = 100;
        let (x, y) = (frame.x + 60, frame.y + (BORDER + TITLE_HEIGHT / 2) as i32);
        let step = |server: &mut Server, x: i32, buttons: u8| {
            let response = server.desktop.pointer(x, y, buttons);
            server.apply(response);
            server.flush_on_gpu();
        };
        step(self, x, LEFT);
        self.screen.flush();
        let mut moves = (1..=STEPS).chain((0..STEPS).rev());
        let mut took = self.frames(2 * STEPS as usize, pings, |server| {
            if let Some(dx) = moves.next() {
                step(server, x + dx, LEFT);
            }
        });
        step(self, x, 0);
        self.screen.flush();
        println!("[display] compose-bench: on the GPU, solid, the terminal dragged a pixel a frame: {}", summary(&mut took));
        self.screen.report(part);
    }

    /// `frame` done `times` times, each timed (nanoseconds); what it drew
    /// told to the GPU, if there is one, and init's pings answered, after
    /// each - outside its time.
    fn frames(&mut self, times: usize, pings: Option<Handle>, mut frame: impl FnMut(&mut Server)) -> Vec<u64> {
        let mut took = Vec::with_capacity(times);
        for _ in 0..times {
            let start = taaj::monotonic_ns();
            frame(self);
            took.push(taaj::monotonic_ns() - start);
            self.screen.flush();
            if let Some(channel) = pings {
                taaj::answer_pings(channel);
            }
        }
        took
    }

    /// Composes `rect` of the screen into the back buffer - desktop,
    /// then every window bottom to top - and copies it to the screen.
    fn compose(&mut self, rect: Rect) {
        self.compose_with(rect, &Plan::default());
    }

    /// `compose`, leaving out what `plan` says the GPU draws
    /// (k229-blend-2): in each of its pieces a window's content and grip
    /// and the shadows of the windows above it.
    fn compose_with(&mut self, rect: Rect, plan: &Plan) {
        let mut area = rect.clip(&self.desktop.screen());
        if area.is_empty() {
            return;
        }
        // The band all frosted or all solid (look-1): drawn whole when
        // its glass came or went.
        if !self.trusted.active() && self.fullscreen.is_none() {
            area = self.backdrop.band_turned(area).clip(&self.desktop.screen());
        }
        let focus = self.desktop.focus();
        // The top window that reaches into the area: if its content
        // covers all of it, nothing else can show there - copy just that.
        // Not where something lies over the windows: the menu, the
        // notifications (K119, K126).
        // The drag's label (K233), over everything but the system's screens.
        let drag_label = self.drag.as_ref().map(|drag| (self.drag_rect(drag.label.len(), self.pointer_at), drag.label.clone()));
        // The animations' outlines (K231), over the windows too.
        let now = self.animated_at;
        let over = self.animations.over(now).any(|outline| !outline.clip(&area).is_empty())
            || (self.desktop.menu_open() && !self.desktop.menu_area().clip(&area).is_empty())
            || (self.desktop.task_list_open() && !self.desktop.task_list_area().clip(&area).is_empty())
            || (!self.notices.is_empty() && !self.notice_area().clip(&area).is_empty())
            || self.date_rect().is_some_and(|rect| !rect.clip(&area).is_empty())
            || drag_label.as_ref().is_some_and(|(rect, _)| !rect.clip(&area).is_empty())
            || self.popup_rects().any(|rect| !rect.clip(&area).is_empty());
        // By frame and shadow (K231): a window whose shadow alone falls
        // in the area is the top one there too, and its content does
        // not cover the area - so it is all drawn, the shadow with it.
        let top = self.desktop.stack().rev().find(|window| !window.hidden() && !window.outer().clip(&area).is_empty()).copied().filter(|_| !over);
        let notice_rects: [Rect; NOTICES] = core::array::from_fn(|n| self.notice_rect(n));
        if self.trusted.active() {
            self.compose_trusted(area);
            return;
        }
        // A window covering the screen (k125-lock-1): it alone, and the
        // notifications over it.
        if let Some((id, _, _)) = self.fullscreen {
            self.compose_fullscreen(id, area);
            return;
        }
        // The keyboard layout in use, by the clock (layout-shown-1): only
        // when the chosen one is not US (`Keyboard::shown_layout`).
        let shown_layout = self.keyboard.shown_layout();
        let date = self.date_rect().map(|rect| (rect, Self::date_text()));
        {
            // The accented theme (look-1): everything here is the
            // desktop's own, none of it a system screen. The notices,
            // the date and the drag's label keep the plain theme's
            // amber on navy (`plain`): `draw_notice_box` fills with the
            // title's ink, which an accent may make white - a white box.
            let (solid, frost_menu, icon_theme) = (self.solid(), self.menu_frosted(), self.icon_theme());
            let Server { back, backdrop, accented: theme, theme: plain, spent, shadow_tiles, desktop, clients, notices, glyphs, format, clock_minute, contrast, glass, blur_pool, menu_glass, shape, search, animations, fade_kept, power, menu, subpixel, latches, popups, chrome, icons, desk_items, desk, panel_hover, menu_hover, desk_menu, confirm, icons_by_name, .. } = self;
            let mut back = back.surface();
            let (mut region, area) = back.region(area);
            let content_of = |id: Id| content(clients, id);
            match top {
                // (Not when what is behind it shows through, K231.) Its
                // grip (K40) drawn over the content after, as the full
                // composition draws it: a terminal's bottom line, where
                // the grip is, was composed from the desk up (gui-fast-1).
                // Its pixels, as they are now, must cover the area too: while
                // a resize waits for the program, they are the old size.
                Some(window) if window.content.clip(&area) == area && content_of(window.id).is_some_and(|image| image.bounds().offset(window.content.x, window.content.y).clip(&area) == area) && (window.opacity == 255 || solid) && animations.frame(window.id, now).is_none_or(|frame| frame.fade.is_none()) => {
                    let grip = window.grip().is_some_and(|grip| !grip.clip(&area).is_empty());
                    if let Some(image) = content_of(window.id) {
                        match plan.content_of(window.id) {
                            Some(keep) => {
                                for k in keep {
                                    let (mut part, at) = region.region(k.offset(-area.x, -area.y));
                                    part.copy(&image, image.bounds(), window.content.x - area.x - at.x, window.content.y - area.y - at.y);
                                    if grip {
                                        draw_grip(&mut part, &window, theme, -area.x - at.x, -area.y - at.y);
                                    }
                                }
                            }
                            None => {
                                region.copy(&image, image.bounds(), window.content.x - area.x, window.content.y - area.y);
                                if grip {
                                    draw_grip(&mut region, &window, theme, -area.x, -area.y);
                                }
                            }
                        }
                    }
                }
                _ => {
                    // What an opaque window's content covers here (look-2),
                    // the largest such: nothing below it is drawn there -
                    // the desk's pixels round it only, and no window below
                    // that it hides whole, shadow and all. A maximised
                    // window's frame, or a snap's, composed its whole area
                    // from the wallpaper up (2.5-3.3 ms at 1024x768 in
                    // gui64-test, the budget 2). As the shortcut above:
                    // its pixels as they are now must cover it, it must
                    // be solid and not fading; and not with the GPU's
                    // pieces in the plan (their holes are its own).
                    let cover = if plan.content.is_empty() && plan.shadow.is_empty() {
                        desktop
                            .stack()
                            .enumerate()
                            .filter(|(_, window)| !window.hidden() && (window.opacity == 255 || solid) && animations.frame(window.id, now).is_none_or(|frame| frame.fade.is_none()))
                            .filter(|(_, window)| content_of(window.id).is_some_and(|image| image.bounds().offset(window.content.x, window.content.y).clip(&window.content) == window.content))
                            .map(|(n, window)| (n, window.content.clip(&area)))
                            .filter(|(_, rect)| !rect.is_empty())
                            .max_by_key(|(_, rect)| u64::from(rect.width) * u64::from(rect.height))
                    } else {
                        None
                    };
                    match cover {
                        Some((_, inside)) => {
                            let mut round = Vec::new();
                            gui::compose::subtract(area, inside, &mut round);
                            for part in round {
                                let (mut sub, _) = region.region(part.offset(-area.x, -area.y));
                                backdrop.draw(&mut sub, part);
                            }
                        }
                        None => backdrop.draw(&mut region, area),
                    }
                    // All of `rect` that is in the area is under the cover.
                    let covered = |rect: Rect| cover.is_some_and(|(_, inside)| rect.clip(&area).clip(&inside) == rect.clip(&area));
                    // The start button (ui-polish-1; K119's menu button):
                    // TheTaaJ's mark and name, at the panel's left end.
                    let start = desktop.menu_button();
                    if !start.clip(&area).is_empty() {
                        let logo = icons.get(look::Icon::Logo, look::PANEL_ICON);
                        look::draw_start(&mut region, format, start, logo, desktop.menu_open(), *panel_hover == Some(start), theme, chrome, -area.x, -area.y);
                    }
                    // The task bar (K40), in the band: under the windows -
                    // each window's icon and title (ui-polish-1).
                    if !desktop.task_bar().clip(&area).is_empty() {
                        for (id, button) in desktop.tasks() {
                            if let Some(window) = desktop.window(id).filter(|_| !button.clip(&area).is_empty()) {
                                let attention = clients.iter().flatten().any(|client| client.id == id && client.attention);
                                let task = look::Task { focused: focus == Some(id), minimised: window.minimised, attention, hover: *panel_hover == Some(button) };
                                let icon = icons.get_in(title_icon(window.title()), look::PANEL_ICON, icon_theme);
                                look::draw_task(&mut region, format, button, &String::from_utf8_lossy(window.title()), Some(icon), task, theme, chrome, -area.x, -area.y);
                            }
                        }
                        // The windows with no button (many-windows-1):
                        // "+N" in the bar's last place - marked if any of
                        // them asks for attention (K126).
                        if let Some((button, hidden)) = desktop.task_overflow().filter(|(button, _)| !button.clip(&area).is_empty()) {
                            let attention = desktop.task_hidden().any(|id| clients.iter().flatten().any(|client| client.id == id && client.attention));
                            let label = format!("+{hidden}");
                            let task = look::Task { focused: false, minimised: false, attention, hover: *panel_hover == Some(button) };
                            look::draw_task(&mut region, format, button, &label, None, task, theme, chrome, -area.x, -area.y);
                        }
                    }
                    // The desktop's icons (ui-polish-1), on the desk under
                    // the windows.
                    let cells = look::desk_cells(desktop.desk_area(), desk_items.len());
                    for (n, (cell, &entry)) in cells.iter().zip(desk_items.iter()).enumerate() {
                        let Some(entry) = menu.get(entry).filter(|_| !cell.clip(&area).is_empty() && !covered(*cell)) else { continue };
                        let icon = icons.get(entry_icon(entry), look::DESK_ICON);
                        look::draw_desk_icon(&mut region, format, *cell, entry.shown(), icon, desk.chosen() == Some(n), theme, chrome, -area.x, -area.y);
                    }
                    for (n, window) in desktop.stack().enumerate() {
                        // Put away (K40): not drawn. Nor one hidden whole
                        // under the cover (look-2).
                        if window.hidden() || window.outer().clip(&area).is_empty() || (cover.is_some_and(|(top, _)| n < top) && covered(window.outer())) {
                            continue;
                        }
                        // Its shadow first, over the windows below (K231);
                        // none in high contrast, where nothing is shaded.
                        // Not over the GPU's pieces of the windows below
                        // (k229-blend-2): the GPU lays it there, as a shade.
                        // The focused window's darker (look-1).
                        let darkest = gui::compose::shadow_of(focus == Some(window.id), shape.1);
                        if !*contrast {
                            match plan.shadow_of(window.id) {
                                Some(keep) => {
                                    for k in keep {
                                        let (mut part, at) = region.region(k.offset(-area.x, -area.y));
                                        shadow_tiles.draw(&mut part, format, window.frame(), darkest, -area.x - at.x, -area.y - at.y);
                                    }
                                }
                                None => shadow_tiles.draw(&mut region, format, window.frame(), darkest, -area.x, -area.y),
                            }
                        }
                        look::draw_frame(&mut region, window, focus == Some(window.id), look::frame_radius(desktop.fills(window.frame()), *contrast, u32::from(shape.0)), theme, chrome, format, -area.x, -area.y);
                        // Translucent (K231): mixed over what is drawn
                        // below it by now - solid in high contrast, where
                        // nothing may be faint.
                        // Fading in (K231): a share of that, growing.
                        if let Some(image) = content_of(window.id) {
                            let opacity = if solid { 255 } else { window.opacity };
                            let opacity = match animations.frame(window.id, now).and_then(|frame| frame.fade) {
                                Some(share) => (u32::from(opacity) * share / animation::ONE) as u8,
                                None => opacity,
                            };
                            // Where the GPU draws it (k229-blend-2), left
                            // out: what is below shows there, for the GPU
                            // to lay it over.
                            match plan.content_of(window.id) {
                                Some(keep) => {
                                    for k in keep {
                                        let (mut part, at) = region.region(k.offset(-area.x, -area.y));
                                        part.blend(&image, image.bounds(), window.content.x - area.x - at.x, window.content.y - area.y - at.y, opacity, format);
                                    }
                                }
                                None => region.blend(&image, image.bounds(), window.content.x - area.x, window.content.y - area.y, opacity, format),
                            }
                        }
                        match plan.content_of(window.id) {
                            Some(keep) => {
                                for k in keep {
                                    let (mut part, at) = region.region(k.offset(-area.x, -area.y));
                                    draw_grip(&mut part, window, theme, -area.x - at.x, -area.y - at.y);
                                }
                            }
                            None => draw_grip(&mut region, window, theme, -area.x, -area.y),
                        }
                    }
                    // The popups (k233-popup-1), over every window: their
                    // shadow, no frame, solid.
                    for popup in popups.drawn() {
                        if gui::desktop::with_shadow(popup.rect).clip(&area).is_empty() {
                            continue;
                        }
                        // As dark as the focused window's: it is over it.
                        if !*contrast {
                            shadow_tiles.draw(&mut region, format, popup.rect, gui::compose::shadow_of(true, shape.1), -area.x, -area.y);
                        }
                        if let Some(image) = content_of(popup.id) {
                            region.copy(&image, image.bounds(), popup.rect.x - area.x, popup.rect.y - area.y);
                        }
                    }
                    // Closed windows' ghosts (look-1), fading and
                    // shrinking where they were: over the windows, under
                    // the outlines, the menu and the notices.
                    for (ghost, at, alpha) in animations.ghosts(now) {
                        if at.clip(&area).is_empty() {
                            continue;
                        }
                        if let Some(image) = Image::new(&ghost.pixels, ghost.frame.width, ghost.frame.height, ghost.frame.width as usize) {
                            region.blend_scaled(&image, image.bounds(), at.offset(-area.x, -area.y), alpha, format);
                        }
                    }
                    // The animations' outlines (K231): over the windows,
                    // under the menu and the notices.
                    for outline in animations.outlines(now) {
                        for band in animation::outline_bands(outline) {
                            region.fill(band.offset(-area.x, -area.y), theme.focus);
                        }
                    }
                    // The clock (K119), in the band: the hour and minute,
                    // then "UTC" smaller - lit under the pointer, which
                    // shows the date (ui-polish-1).
                    let clock = desktop.clock();
                    if !clock.clip(&area).is_empty() {
                        if *panel_hover == Some(clock) {
                            look::fill_round(&mut region, format, Rect::new(clock.x - area.x, clock.y + 4 - area.y, clock.width, clock.height.saturating_sub(8)), 4, theme.band_hover);
                        }
                        let text = Server::clock_text(*clock_minute);
                        let shown = core::str::from_utf8(&text).unwrap_or("");
                        let y = clock.y + (clock.height as i32 - chrome.height() as i32) / 2;
                        let x = clock.x + 6;
                        let width = chrome.draw(&mut region, format, x - area.x, y - area.y, shown, backdrop.band_text);
                        let small_y = clock.y + clock.height as i32 / 2;
                        region.text(x + width as i32 + 6 - area.x, small_y - area.y, b"UTC", 1, theme.band_muted);
                        // The layout's short name above "UTC", small
                        // (layout-shown-1): `ru`, or `us` after Alt+Shift.
                        // Six letters at most fit before the clock's end
                        // (`Layout::short`). Nothing with US chosen, so the
                        // band is drawn as it always was.
                        if let Some(layout) = shown_layout {
                            region.text(x + width as i32 + 6 - area.x, small_y - 9 - area.y, layout.short().as_bytes(), 1, backdrop.band_text);
                        }
                    }
                    // The power indicator (K159), left of the clock, as
                    // the clock is drawn (power-watch-1): a battery filled
                    // to the charge, a bolt while charging; the charge in
                    // the panel's face, then its label smaller (AC, LOW).
                    if let Some(rect) = desktop.power() {
                        if !rect.clip(&area).is_empty() {
                            look::draw_power(&mut region, format, rect, power, backdrop.band, backdrop.band_text, theme, chrome, -area.x, -area.y);
                        }
                    }
                    // The sticky keys indicator (K127, m8-small-1), while
                    // sticky keys is on: a letter for each group latched
                    // (S, C, A, W), a bar under it when locked.
                    if let Some(rect) = desktop.latches() {
                        if !rect.clip(&area).is_empty() {
                            let y = rect.y + (rect.height as i32 - 8 * TEXT_SCALE as i32) / 2;
                            let cell = (rect.width / latches.len() as u32) as i32;
                            for (at, (latch, letter)) in latches.iter().zip(gui::desktop::LATCH_LETTERS).enumerate() {
                                let x = rect.x + at as i32 * cell;
                                if *latch != Latch::Off {
                                    region.text(x - area.x, y - area.y, &[letter], TEXT_SCALE, backdrop.band_text);
                                }
                                if *latch == Latch::Locked {
                                    region.fill(Rect::new(x - area.x, y + 8 * TEXT_SCALE as i32 + 1 - area.y, cell as u32 - 4, 2), backdrop.band_text);
                                }
                            }
                        }
                    }
                    // The menu (K119), over the windows: in each row the
                    // program the search found there (K233), all of them
                    // in order when nothing is typed; the chosen row
                    // outlined, a row that shows nothing left empty.
                    // ui-polish-1: under the start button, its search line
                    // on top; each row the program's icon, its name, the
                    // digit that starts it; the chosen row (or the one
                    // under the pointer) lit; a line and the group's name
                    // above each group's first when nothing is typed.
                    if desktop.menu_open() && !desktop.menu_area().clip(&area).is_empty() {
                        // Fading in (look-1) for a moment after it opens.
                        let share = animations.fade(Faded::Menu, now);
                        let key = || {
                            let shown = (desktop.menu_area(), search.selected(search.results(menu).len()), *menu_hover, menu.len(), theme.menu, theme.menu_lit);
                            fade_key(&[search.query(), format!("{shown:?}").as_bytes()])
                        };
                        let started = spent.on.then(taaj::monotonic_ns);
                        fading(&mut region, desktop.menu_area().offset(-area.x, -area.y), share, format, &mut fade_kept[0], key, (area.x, area.y), |region| {
                            let whole = desktop.menu_area().offset(-area.x, -area.y);
                            let frosting = spent.on.then(taaj::monotonic_ns);
                            // Frosted glass (look-1): what lies under it
                            // blurred, the menu's colour over it at the
                            // least opacity that keeps its text AA; the
                            // whole menu is in the area (the damage is
                            // grown to it), so the blur is of all of it.
                            // The glass kept, if what is under it is what it
                            // was made of (look-2: made ahead while idle). In
                            // an animation's frame a stale one is laid, and
                            // made again after it (`settle_menu_glass`).
                            let defer = !animations.is_empty();
                            if !(frost_menu && menu_glass.frost(region, whole, desktop.menu_area(), theme.menu, glass.1, format, blur_pool, defer) != gui::blur::Frosted::Not) {
                                region.fill(whole, theme.menu);
                            }
                            if let Some(frosting) = frosting {
                                spent.frost += taaj::monotonic_ns().saturating_sub(frosting);
                            }
                            look::outline(region, whole, 1, theme.menu_line);
                            let found = search.results(menu);
                            let chosen = search.selected(found.len());
                            let query = search.query();
                            for (n, entry) in desktop.menu() {
                                if entry.clip(&area).is_empty() {
                                    continue;
                                }
                                if let Some(&program) = found.get(n) {
                                    let item = &menu[program];
                                    let icon = icons.get_in(entry_icon(item), look::MENU_ICON, icon_theme);
                                    let group = (query.is_empty() && gui::apps::starts_group(menu, program)).then(|| item.category.label());
                                    let row = look::Row { label: item.shown(), icon: Some(icon), digit: (n < 9).then_some(n as u8 + 1), lit: n == chosen || *menu_hover == Some(n), group };
                                    look::draw_menu_row(region, format, entry, &row, theme, chrome, -area.x, -area.y);
                                }
                            }
                            // The search line: what was typed, or that typing
                            // searches.
                            let line = desktop.menu_search();
                            if !line.clip(&area).is_empty() {
                                let field = Rect::new(line.x + 8, line.y + 8, line.width.saturating_sub(16), line.height.saturating_sub(14)).offset(-area.x, -area.y);
                                look::fill_round(region, format, field, 4, theme.menu_lit);
                                let (text, ink) = if query.is_empty() {
                                    (String::from(gui::intl::tr!("Type to search")), theme.menu_muted)
                                } else {
                                    (format!("{}_", String::from_utf8_lossy(query)), theme.menu_lit_text)
                                };
                                let shown = chrome.fit(&text, field.width.saturating_sub(16));
                                let y = field.y + (field.height as i32 - chrome.height() as i32) / 2;
                                chrome.draw(region, format, field.x + 8, y, &shown, ink);
                            }
                        });
                        if let Some(started) = started {
                            spent.menu += taaj::monotonic_ns().saturating_sub(started);
                        }
                    }
                    // The list behind "+N" (many-windows-2), over the
                    // windows: each row as a task bar button, the chosen
                    // one as the focused button is, one asking for
                    // attention marked as its button would be.
                    if desktop.task_list_open() {
                        let chosen = desktop.task_list_chosen();
                        for (id, row) in desktop.task_list() {
                            if let Some(window) = desktop.window(id).filter(|_| !row.clip(&area).is_empty()) {
                                let attention = clients.iter().flatten().any(|client| client.id == id && client.attention);
                                region.fill(row.offset(-area.x, -area.y), backdrop.band);
                                let task = look::Task { focused: chosen == Some(id), minimised: window.minimised, attention, hover: false };
                                let icon = icons.get_in(title_icon(window.title()), look::PANEL_ICON, icon_theme);
                                look::draw_task(&mut region, format, row, &String::from_utf8_lossy(window.title()), Some(icon), task, theme, chrome, -area.x, -area.y);
                            }
                        }
                    }
                    // The desk's own menu and the power group's question
                    // (desktop-basics-1), over the windows and the menus.
                    if let Some(desk_menu) = desk_menu.as_ref().filter(|m| !m.area().clip(&area).is_empty()) {
                        look::draw_desk_menu(&mut region, format, desk_menu, *icons_by_name, theme, chrome, -area.x, -area.y);
                    }
                    if let Some(ask) = confirm.as_ref() {
                        let layout = ask.layout(desktop.screen());
                        if !layout.panel.clip(&area).is_empty() {
                            look::draw_question(&mut region, format, ask, &layout, theme, chrome, -area.x, -area.y);
                        }
                    }
                    // The notifications (K126), over everything, newest
                    // last - their text beyond ASCII too, in DejaVu.
                    let newest = notices.len().saturating_sub(1);
                    for (n, ((text, _), rect)) in notices.iter().zip(notice_rects).enumerate() {
                        if rect.clip(&area).is_empty() {
                            continue;
                        }
                        // The newest fading in (look-1).
                        let share = if n == newest { animations.fade(Faded::Notices, now) } else { None };
                        let key = || fade_key(&[text.as_bytes(), format!("{rect:?}").as_bytes()]);
                        fading(&mut region, rect.offset(-area.x, -area.y), share, format, &mut fade_kept[1], key, (area.x, area.y), |region| {
                        draw_notice_box(region, rect, plain, -area.x, -area.y);
                        if glyphs.is_none() {
                            *glyphs = Glyphs::new(TEXT_SCALE as usize);
                            if let Some(made) = glyphs.as_mut() {
                                made.set_render(subpixel.render(made.render()));
                            }
                        }
                        let cell = (GLYPH_WIDTH + 1) * TEXT_SCALE;
                        let fits = ((rect.width - 20) / cell) as usize;
                        let (x, y) = (rect.x + 10 - area.x, rect.y + (rect.height as i32 - 8 * TEXT_SCALE as i32) / 2 - area.y);
                        // Laid out by the toolkit (K117): accents, Hebrew,
                        // Arabic as they are read. The built-in fonts only:
                        // the display is given no file service, so it never
                        // waits for the disk while it draws - a notice in
                        // Chinese or an Indian script shows boxes.
                        gui::widgets::text_line(region, x, y, text, fits, plain.title_focused, glyphs, format);
                        });
                    }
                    // The date under the clock (ui-polish-1).
                    if let Some((rect, text)) = date.as_ref().filter(|(rect, _)| !rect.clip(&area).is_empty()) {
                        draw_notice_box(&mut region, *rect, plain, -area.x, -area.y);
                        let y = rect.y + (rect.height as i32 - chrome.height() as i32) / 2;
                        chrome.draw(&mut region, format, rect.x + 10 - area.x, y - area.y, text, plain.title_focused);
                    }
                    if let Some((rect, label)) = drag_label.as_ref().filter(|(rect, _)| !rect.clip(&area).is_empty()) {
                        draw_notice_box(&mut region, *rect, plain, -area.x, -area.y);
                        region.text(rect.x + 8 - area.x, rect.y + 5 - area.y, label, TEXT_SCALE, plain.title_focused);
                    }
                }
            }
        }
        // The magnifier (K127) shows the screen another way: from the
        // whole of `back`, after (`present_zoomed`).
        if self.zoom > 1 {
            return;
        }
        // To the screen: as it is, or each pixel a square (K124).
        let started = self.spent.on.then(taaj::monotonic_ns);
        let back = self.back.image();
        self.screen.present(&back, area);
        // Then the windows drawn at their monitor's scale, sharp
        // (desktop-k232-1).
        self.present_sharp(area);
        if let Some(started) = started {
            self.spent.present += taaj::monotonic_ns().saturating_sub(started);
        }
    }
}

/// How many times `display bench compose` times each of its whole
/// frames, lines and scrolls (k229-measure-1): enough for a 99th
/// percentile that is not simply the worst.
const FRAMES: usize = 201;

/// Frame times (nanoseconds) as the least, the median and the 99th
/// percentile, in microseconds (k229-measure-1).
fn summary(took: &mut [u64]) -> String {
    took.sort_unstable();
    let at = |share: usize| took.get((took.len() * share / 100).min(took.len().saturating_sub(1))).copied().unwrap_or(0);
    format!("least {} us, median {} us, p99 {} us ({} frames)", at(0) / 1000, at(50) / 1000, at(99) / 1000, took.len())
}

// A window's shadow (K231) is the display's own, not the toolkit's:
// programs draw no frames, so none draws a shadow. Its shape is
// `gui::compose::shadow_alpha`'s, shared with the GPU's shades over a
// window composed there (k229-blend-1), drawn from pieces kept for each
// darkness (`gui::shadow::Tiles`, look-1). Within `desktop::with_shadow`
// (the desktop damages that much on every change to the frame).

/// Where an animation's frame went (look-2), for the log's longest:
/// the display's own CPU time in it (the rest of its wall time other
/// programs ran, on one CPU), the rectangles composed and their pixels
/// and time, and the time the screen's driver took (`Screen::flush`).
#[derive(Clone, Default)]
struct FrameParts {
    /// What ran in it (`Animations::what`).
    what: String,
    cpu: u64,
    compose: u64,
    pixels: u64,
    rects: u32,
    flush: u64,
    spent: Spent,
}

/// Parts of a frame's composition, timed while an animation runs
/// (look-2): copying the back buffer to the screen, the start menu's
/// drawing, and the blur in it.
#[derive(Clone, Copy, Default)]
struct Spent {
    on: bool,
    present: u64,
    menu: u64,
    frost: u64,
}

impl FrameParts {
    fn said(&self) -> String {
        format!(
            "({}) used {} us of the display's CPU; composed {} rectangles, {} pixels, in {} us (to the screen {} us, the menu {} us, its blur {} us); the screen's flush {} us",
            self.what,
            self.cpu / 1000,
            self.rects,
            self.pixels,
            self.compose / 1000,
            self.spent.present / 1000,
            self.spent.menu / 1000,
            self.spent.frost / 1000,
            self.flush / 1000
        )
    }
}

/// What `fading` keeps while a fade runs (look-1): the pixels under
/// the part fading in, and what was drawn there with the key it was
/// drawn for. Kept from frame to frame - asked afresh each frame, a
/// 300x500 menu's 600 KiB mapped, faulted in and given back, the menu's
/// frames took up to 4 ms in gui64-test, the budget being 2 - and let
/// go when no fade runs (`Animations::fading`).
#[derive(Default)]
struct FadeKept {
    under: Vec<u32>,
    drawn: Vec<u32>,
    /// What `drawn` holds: the caller's key for what it draws, and the
    /// part's place on the screen. None: nothing yet.
    key: Option<(u64, Rect)>,
}

impl FadeKept {
    fn bytes(&self) -> usize {
        (self.under.capacity() + self.drawn.capacity()) * 4
    }

    /// `count` pixels in `pixels`, asked only if it has fewer: false if
    /// the memory is not there.
    fn room(pixels: &mut Vec<u32>, count: usize) -> bool {
        if pixels.len() < count {
            pixels.clear();
            if pixels.try_reserve_exact(count).is_err() {
                return false;
            }
            pixels.resize(count, 0);
        }
        true
    }
}

/// A key for what a fading part shows (FNV-1a over its pieces): drawn
/// again only when it changes - a letter typed in the menu's search,
/// the pointer on another row.
fn fade_key(pieces: &[&[u8]]) -> u64 {
    let mut hash = 0xCBF2_9CE4_8422_2325u64;
    for piece in pieces {
        for &byte in piece.iter().chain(&[0xFF]) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3);
        }
    }
    hash
}

/// Draws with `draw` on `region`, and where something fades in (look-1),
/// `part` of it - the menu, a notification - laid over what was there
/// before at `share` of 255: what was under it is kept first and laid
/// back over at the rest. Drawn whole when `share` is None, or if the
/// memory to keep it is not there.
///
/// While the fade runs what `draw` drew is kept with `key` (what it
/// shows) and the part's place on the screen (`at`, the region's own
/// place): the next frames copy it instead of drawing it all again,
/// unless the key, the place or what lies under the part changed.
/// `draw` must draw inside `part` only.
#[allow(clippy::too_many_arguments)]
fn fading(region: &mut Surface, part: Rect, share: Option<u8>, format: &Format, kept: &mut FadeKept, key: impl FnOnce() -> u64, at: (i32, i32), draw: impl FnOnce(&mut Surface)) {
    let part = part.clip(&region.bounds());
    let Some(share) = share.filter(|_| !part.is_empty()) else { return draw(region) };
    let count = part.width as usize * part.height as usize;
    if !FadeKept::room(&mut kept.under, count) || !FadeKept::room(&mut kept.drawn, count) {
        kept.key = None;
        return draw(region);
    }
    let wanted = (key(), part.offset(at.0, at.1));
    // What was drawn is used again only over what it was drawn over
    // (look-2): a window that drew under the menu while it fades in, or
    // what its glass is made of, shows at once - the frosted menu is
    // drawn again, its glass made again of what changed.
    let stride = part.width as usize;
    let same_under = kept.key == Some(wanted) && Image::new(&kept.under[..count], part.width, part.height, stride).is_some_and(|under| region.image().same(part, &under));
    if !same_under {
        if let Some(mut keep) = Surface::new(&mut kept.under[..count], part.width, part.height, stride) {
            keep.copy(&region.image(), part, 0, 0);
        }
    }
    match Image::new(&kept.drawn[..count], part.width, part.height, stride).filter(|_| same_under) {
        Some(drawn) => region.copy(&drawn, drawn.bounds(), part.x, part.y),
        None => {
            draw(region);
            if let Some(mut keep) = Surface::new(&mut kept.drawn[..count], part.width, part.height, part.width as usize) {
                keep.copy(&region.image(), part, 0, 0);
                kept.key = Some(wanted);
            }
        }
    }
    if let Some(image) = Image::new(&kept.under[..count], part.width, part.height, part.width as usize) {
        region.blend(&image, image.bounds(), part.x, part.y, 255 - share, format);
    }
}

impl Server {
    /// The system's own screen (K125), over everything: no window shows
    /// through - its heading and the line under it, in the middle.
    fn compose_trusted(&mut self, area: Rect) {
        let screen = self.desktop.screen();
        let (heading, line) = self.trusted.lines();
        let wait = self.trusted.waiting(now_ms()).filter(|_| self.trusted.screen() == TrustedScreen::Locked);
        self.lock_wait_shown |= wait.is_some();
        {
            let Server { back, backdrop, theme, .. } = self;
            let mut back = back.surface();
            let (mut region, area) = back.region(area);
            region.fill(Rect::new(0, 0, area.width, area.height), backdrop.navy);
            let band = Rect::new(0, 0, screen.width, backdrop.band_end);
            if !band.clip(&area).is_empty() {
                region.fill(band.offset(-area.x, -area.y), backdrop.band);
                region.text(backdrop.title_x - area.x, backdrop.title_y - area.y, b"TheTaaJ", backdrop.title_scale, backdrop.band_text);
            }
            let cell = ((GLYPH_WIDTH + 1) * TEXT_SCALE) as i32;
            let middle = (screen.height / 2) as i32;
            for (text, y) in [(heading.as_bytes(), middle - 30), (line.as_bytes(), middle + 10)] {
                let x = (screen.width as i32 - text.len() as i32 * cell) / 2;
                region.text(x - area.x, y - area.y, text, TEXT_SCALE, theme.title_focused);
            }
            // After a wrong guess (k125-lock-1): how long until the next
            // is checked - drawn again when the wait ends (`next_due`).
            if let Some(left) = wait {
                let text = format!("Not right. Try again in {} s.", left.div_ceil(1000));
                let x = (screen.width as i32 - text.len() as i32 * cell) / 2;
                region.text(x - area.x, middle + 50 - area.y, text.as_bytes(), TEXT_SCALE, theme.title_focused);
            }
        }
        let back = self.back.image();
        self.screen.present(&back, area);
    }
}

impl Server {
    /// CHECKER from the log-in (k125-lock-1): its channel takes the place
    /// of any before it, and the lock's password is the session's user's
    /// from now on. Kept with init, so a display started again keeps it.
    fn take_checker(&mut self, handles: &[Handle]) {
        let &[channel] = handles else {
            for &handle in handles {
                let _ = taaj::close(handle);
            }
            println!("[display] a checker refused: not one handle");
            return;
        };
        if let Some(old) = self.checker.replace(channel) {
            let _ = taaj::close(old);
        }
        if let Some(hold) = &self.hold {
            hold.keep(CHECKER_KEPT, &[], &[channel]);
        }
        self.trusted.set_checker(true);
        println!("[display] the lock now opens with the password of the session's user, checked by the log-in");
    }

    /// The checker closed - the session ended, or the log-in went - or
    /// could not be written to: forgotten.
    fn checker_gone(&mut self) {
        if let Some(old) = self.checker.take() {
            let _ = taaj::close(old);
        }
        if let Some(hold) = &self.hold {
            hold.forget(CHECKER_KEPT);
        }
    }

    /// The screen is locked (keyd-lock-1): CHECK_LOCKED to the log-in, if
    /// it checks the lock's password, so that it locks the session's
    /// user's key ring too. Not answered. Could not be sent: said - the
    /// checker's end, if that is why, is found where it is read.
    fn tell_locked(&mut self) {
        let Some(checker) = self.checker.filter(|_| self.trusted.checks()) else { return };
        match taaj::send(checker, &[gui::protocol::CHECK_LOCKED], &[]) {
            Ok(()) => println!("[display] the log-in told the screen is locked: it locks the session's key ring"),
            Err(error) => println!("[display] the log-in could not be told the screen is locked ({error:?}): the key ring may stay unlocked"),
        }
    }

    /// Something on the checker: the log-in's answer, or its end.
    fn checker_message(&mut self) {
        let Some(channel) = self.checker else { return };
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        match taaj::receive(channel, &mut message, &mut handles) {
            Ok((n, given)) => {
                for &handle in &handles[..given] {
                    let _ = taaj::close(handle);
                }
                match gui::protocol::check_answer_decode(&message[..n]) {
                    Some(answer) => {
                        if let Check::Wrong { wait_ms } = answer {
                            println!("[display] the log-in: not the password (its next check in {} s)", wait_ms.div_ceil(1000));
                        }
                        let outcome = self.trusted.checked(answer, now_ms());
                        self.trusted_said(outcome);
                    }
                    None => println!("[display] the checker: a message that is no answer dropped"),
                }
            }
            Err(_) => {
                println!("[display] the log-in's checker closed: its session ended");
                self.checker_gone();
                let outcome = self.trusted.set_checker(false);
                self.trusted_said(outcome);
            }
        }
    }

    /// PROGRAM from init's shell (k125-lock-1): a program's own door,
    /// waited on from the next turn. Refused (the table full), its
    /// channel is closed: the program finds `windows` closed.
    fn take_program(&mut self, permits: u8, handles: &[Handle]) {
        let &[channel] = handles else {
            for &handle in handles {
                let _ = taaj::close(handle);
            }
            println!("[display] a program's door refused: not one handle");
            return;
        };
        let fullscreen = permits & gui::protocol::PERMIT_FULLSCREEN != 0;
        let opens = permits & gui::protocol::PERMIT_OPENS != 0;
        match self.programs.add(channel, permits) {
            Ok(id) => {
                if let Some(hold) = &self.hold {
                    // Its permissions as PROGRAM's byte: 0 or 1 as before
                    // files-launch-1 (full screen), 2 for `opens`.
                    hold.keep(&program_name(id), &[permits], &[channel]);
                    hold.keep(PROGRAM_NUMBERS, &self.programs.next_number().to_le_bytes(), &[]);
                }
                let third_party = permits & gui::protocol::PERMIT_THIRD_PARTY != 0;
                println!("[display] program door {id}: at most {} windows, may cover the screen: {}{}{}", self.window_limit, if fullscreen { "yes" } else { "no" }, if opens { ", may ask to open files" } else { "" }, if third_party { ", a third party's" } else { "" });
            }
            Err(_) => {
                let _ = taaj::close(channel);
                println!("[display] a program's door refused: {} are held", gui::limits::PROGRAMS_MAX);
            }
        }
    }

    /// Every program that had door `id` let go of it.
    fn program_gone(&mut self, id: u32) {
        if let Some(door) = self.programs.remove(id) {
            let _ = taaj::close(door.channel);
        }
        if let Some(hold) = &self.hold {
            hold.forget(&program_name(id));
        }
    }

    /// The program doors and the lock a display before this one kept
    /// (k125-lock-1).
    fn restore_programs_and_lock(&mut self) {
        let Some(hold) = self.hold.take() else { return };
        if let Some((data, handles)) = hold.take(PROGRAM_NUMBERS) {
            for handle in handles {
                let _ = taaj::close(handle);
            }
            if let Ok(next) = <[u8; 4]>::try_from(data.as_slice()) {
                self.programs.resume(u32::from_le_bytes(next));
            }
            hold.keep(PROGRAM_NUMBERS, &data, &[]);
        }
        for name in hold.list("program.") {
            let Some((data, handles)) = hold.take(&name) else { continue };
            let id = name.strip_prefix("program.").and_then(|n| n.parse::<u32>().ok());
            match (id, data.as_slice(), handles.as_slice()) {
                (Some(id), &[permits], &[channel]) if gui::protocol::program_door(&[gui::protocol::PROGRAM, permits]).is_some() && self.programs.restore(id, channel, permits).is_ok() => {
                    println!("[display] program door {id} kept across the restart");
                }
                _ => {
                    hold.forget(&name);
                    for handle in handles {
                        let _ = taaj::close(handle);
                    }
                }
            }
        }
        // The low battery's warning (power-watch-1): given already, if
        // the display before said so. Anything but [1] is not given.
        if let Some((data, handles)) = hold.take(POWER_WARNED) {
            for handle in handles {
                let _ = taaj::close(handle);
            }
            self.power.restore_warned(data.as_slice() == [1]);
            hold.keep(POWER_WARNED, &data, &[]);
        }
        let checker = hold.take(CHECKER_KEPT).and_then(|(_, handles)| match handles.as_slice() {
            &[channel] => Some(channel),
            _ => {
                for handle in handles {
                    let _ = taaj::close(handle);
                }
                None
            }
        });
        self.checker = checker;
        if let Some((data, handles)) = hold.take(LOCK_KEPT) {
            for handle in handles {
                let _ = taaj::close(handle);
            }
            if self.trusted.restore(&data, checker.is_some()) {
                println!("[display] the screen was locked: it still is");
                // keyd-lock-1: said again - the ring stays locked even if
                // the display before stopped between locking and telling.
                self.tell_locked();
            }
        } else if checker.is_some() {
            self.trusted.set_checker(true);
        }
        self.hold = Some(hold);
        if let Some(hold) = &self.hold {
            hold.keep(LOCK_KEPT, &self.trusted.kept(), &[]);
        }
    }

    /// Whether window `id` may open, through `door` (and `program`'s own
    /// door, if one): Err with why, for its program.
    fn may_open(&self, door: Door, program: Option<u32>) -> Result<(), String> {
        if let Some(program) = program {
            if let Err(cap) = self.programs.may_open(program, self.window_limit) {
                return Err(format!("a program may have at most {cap} windows open ({})", gui::limits::SETTING));
            }
        }
        if let Door::Session(id) = door {
            let cap = gui::limits::session_cap(self.window_limit);
            if self.routes.count(Door::Session(id)) >= cap {
                return Err(format!("a session may have at most {cap} windows open ({})", gui::limits::SETTING));
            }
        }
        Ok(())
    }

    /// Window `id` covers the whole screen (k125-lock-1), if `asked` may
    /// make it: its program asked for it to be shown so - by Super+F
    /// always, by its program only with its manifest's `fullscreen` and
    /// while it has the focus (a window behind cannot take the screen).
    /// Its program is asked for the screen's size; a notice over it says
    /// whose it is and how to leave.
    fn enter_fullscreen(&mut self, id: Id, asked: Asked) {
        // The desk's menu and the power group's question go first
        // (desktop-basics-1's review): never left taking the keys under
        // a window covering the screen.
        self.drop_overlays("a window covering the screen");
        let title = self.title(id);
        let title = String::from(core::str::from_utf8(title.as_bytes()).unwrap_or("?"));
        let permitted = self.programs.may_fullscreen(id) && self.desktop.focus() == Some(id);
        let Some(client) = self.client(id) else { return };
        if !gui::limits::may_cover(asked, permitted) || self.terminal == Some(id) || client.chooser || self.trusted.active() {
            client.send(Event::Fullscreen(gui::protocol::FULL_REFUSED));
            println!("[display] window {id} \"{title}\": full screen refused - its program may not (the user's Super+F, or `fullscreen` in its manifest)");
            return;
        }
        if self.fullscreen.is_some_and(|(on, _, _)| on == id) {
            return;
        }
        let (width, height) = (client.width, client.height);
        self.leave_fullscreen("another window");
        let screen = self.desktop.screen();
        let (to_width, to_height) = (screen.width.min(gui::protocol::SIZE_MAX), screen.height.min(gui::protocol::SIZE_MAX));
        self.fullscreen = Some((id, width, height));
        if let Some(client) = self.clients.iter_mut().flatten().find(|client| client.id == id) {
            client.send(Event::Fullscreen(gui::protocol::FULL_ON));
            if (width, height) != (to_width, to_height) {
                client.resize_asked = true;
                client.send(Event::Resize { width: to_width, height: to_height });
            }
        }
        println!("[display] window {id} \"{title}\" covers the screen ({}): Super+F or Ctrl+Alt+Delete leaves", if asked == Asked::Gesture { "Super+F" } else { "its program asked" });
        // Whose it is, over it: a picture of a lock screen or a log-in
        // prompt comes with this line on it.
        let notice = format!("{} is full screen - Super+F leaves", cut(&title, 40));
        self.show_notice(&notice);
        self.damage.add(screen);
    }

    /// The window covering the screen, if any, goes back to its size
    /// below the panel: `why`, for the log.
    fn leave_fullscreen(&mut self, why: &str) {
        let Some((id, width, height)) = self.fullscreen.take() else { return };
        if let Some(client) = self.clients.iter_mut().flatten().find(|client| client.id == id) {
            client.send(Event::Fullscreen(gui::protocol::FULL_OFF));
            if (client.width, client.height) != (width, height) {
                client.resize_asked = true;
                client.send(Event::Resize { width, height });
            }
        }
        println!("[display] window {id} no longer covers the screen ({why})");
        let screen = self.desktop.screen();
        self.damage.add(screen);
    }

    /// The window covering the screen (k125-lock-1): its pixels from the
    /// top-left corner, black round them, and the notifications over it -
    /// the one that says whose it is among them.
    fn compose_fullscreen(&mut self, id: Id, area: Rect) {
        let notice_rects: [Rect; NOTICES] = core::array::from_fn(|n| self.notice_rect(n));
        {
            let Server { back, theme, clients, notices, glyphs, format, popups, .. } = self;
            let mut back = back.surface();
            let (mut region, area) = back.region(area);
            region.fill(Rect::new(0, 0, area.width, area.height), format.pixel(0, 0, 0));
            if let Some(image) = content(clients, id) {
                region.copy(&image, image.bounds(), -area.x, -area.y);
            }
            // Its popups over it (k233-popup-1): only its can be open.
            for popup in popups.drawn() {
                if let Some(image) = content(clients, popup.id).filter(|_| !popup.rect.clip(&area).is_empty()) {
                    region.copy(&image, image.bounds(), popup.rect.x - area.x, popup.rect.y - area.y);
                }
            }
            for ((text, _), rect) in notices.iter().zip(notice_rects) {
                if rect.clip(&area).is_empty() {
                    continue;
                }
                draw_notice_box(&mut region, rect, theme, -area.x, -area.y);
                if glyphs.is_none() {
                    *glyphs = Glyphs::new(TEXT_SCALE as usize);
                }
                let cell = (GLYPH_WIDTH + 1) * TEXT_SCALE;
                let fits = ((rect.width - 20) / cell) as usize;
                let (x, y) = (rect.x + 10 - area.x, rect.y + (rect.height as i32 - 8 * TEXT_SCALE as i32) / 2 - area.y);
                gui::widgets::text_line(&mut region, x, y, text, fits, theme.title_focused, glyphs, format);
            }
        }
        if self.zoom > 1 {
            return;
        }
        let back = self.back.image();
        self.screen.present(&back, area);
    }

    /// The pointer over a window covering the screen (k125-lock-1): its
    /// program's, in its own pixels - which are the screen's - with no
    /// window manager between (nothing else is on the screen to press).
    /// A press, a release, a move with a button held, or every move if
    /// it asked for them (`Request::Motion`).
    fn fullscreen_pointer(&mut self, id: Id, x: i32, y: i32, buttons: u8, changed: bool) {
        let motion = self.desktop.window(id).is_some_and(|window| window.motion);
        if !(changed || buttons != 0 || motion) {
            return;
        }
        if let Some(client) = self.client(id) {
            client.send(Event::Pointer { x, y, buttons });
        }
    }
}

/// Popups and dialogs (K233, k233-popup-1, docs/design/k233-popups.md).
impl Server {
    /// Where a popup may go for an anchor at the desktop's column `x`:
    /// the desk part of its monitor, below the panel's band - or, over a
    /// window covering the screen, what that window covers (its own
    /// monitor's screen, k233-popup-1's review).
    fn popup_room(&self, x: i32, fullscreen: Option<Id>) -> Rect {
        let screen = self.desktop.screen();
        if let Some(root) = fullscreen {
            return self.popup_content(root).unwrap_or(screen);
        }
        let top = self.desktop.panel_foot();
        let (left, width, height) = if self.screen.layout.monitors().len() < 2 {
            (screen.x, screen.width, screen.height)
        } else {
            let monitor = self.screen.layout.at(x);
            let (width, height) = monitor.desk_size();
            (monitor.desk_x as i32, width, height)
        };
        Rect::new(left, top as i32, width, height.saturating_sub(top))
    }

    /// Where `id`'s content is, as its popups see it: a popup's place; a
    /// window covering the screen, at the corner (k125-lock-1); a window
    /// shown, its content. None put away, on another desk, or gone.
    fn popup_content(&self, id: Id) -> Option<Rect> {
        if let Some(popup) = self.popups.get(id) {
            return Some(popup.rect);
        }
        if self.fullscreen.is_some_and(|(on, _, _)| on == id) {
            let client = self.client(id)?;
            let (width, height) = gui::screen::logical_of((client.width, client.height), client.scale);
            return Some(Rect::new(0, 0, width, height));
        }
        self.desktop.window(id).filter(|window| !window.hidden()).map(|window| window.content)
    }

    /// The popups' places with their shadows: what lies over the windows.
    fn popup_rects(&self) -> impl Iterator<Item = Rect> + '_ {
        // And the display's own over the windows (desktop-basics-1): the
        // desk's menu and the power group's question - wherever the
        // windows' content must not be put over what is drawn.
        let screen = self.desktop.screen();
        self.popups.drawn().map(|popup| gui::desktop::with_shadow(popup.rect)).chain(self.desk_menu.map(|menu| menu.area())).chain(self.confirm.map(move |ask| ask.layout(screen).panel))
    }

    /// Popups that ended: each told why (POPUP_DONE), then closed - off
    /// the screen, its channel closed.
    fn end_popups(&mut self, ended: gui::popup::Ended) {
        for (id, why) in ended {
            let Some(slot) = self.clients.iter().position(|c| c.as_ref().is_some_and(|c| c.id == id)) else { continue };
            if let Some(client) = &self.clients[slot] {
                client.send(Event::PopupDone(why));
            }
            let said = match why {
                gui::popup::OUTSIDE => "a press outside",
                gui::popup::PARENT => "its parent changed",
                _ => "replaced",
            };
            println!("[display] popup {id} ended ({said})");
            self.close(slot);
        }
    }

    /// After each batch: the popups' root as it was - focused, where it
    /// was, as big, shown, covering the screen or not - and no system
    /// screen up; else every popup ends.
    fn check_popups(&mut self) {
        if self.popups.is_empty() {
            return;
        }
        let ended = if self.trusted.active() {
            self.popups.end_all(gui::popup::PARENT)
        } else {
            let root = self.popups.root();
            let content = root.and_then(|root| self.popup_content(root));
            let full = root.is_some_and(|root| self.fullscreen.is_some_and(|(on, _, _)| on == root));
            self.popups.check(self.desktop.focus(), content, full)
        };
        self.end_popups(ended);
    }

    /// `Request::Popup` on window `slot`'s channel, with its handles: a
    /// menu, tool tip or dialog of that window - answered on the new
    /// channel (Opened or Refused), as OPEN is.
    fn popup_request(&mut self, slot: usize, ask: PopupAsk, handles: &[Handle]) {
        let (Some(parent), &[channel, memory]) = (self.clients[slot].as_ref().map(|client| client.id), handles) else {
            for &handle in handles {
                let _ = taaj::close(handle);
            }
            return;
        };
        let refuse = |why: &str| {
            let mut answer = [0u8; 80];
            if let Some(n) = (Event::Refused(why.as_bytes())).encode(&mut answer) {
                let _ = taaj::send(channel, &answer[..n], &[]);
            }
            let _ = taaj::close(channel);
            let _ = taaj::close(memory);
            println!("[display] window {parent}: a {} refused - {why}", ask.kind.name());
        };
        if !taaj::memory_size(memory).is_ok_and(|size| size >= ask.bytes()) {
            return refuse("the memory is smaller than the window");
        }
        if self.trusted.active() {
            return refuse("the system's screen is up");
        }
        // Counted as its parent's: the same door, program and limits.
        let door = self.routes.door(parent).unwrap_or(Door::Machine);
        let program = self.programs.of(parent);
        if let Err(why) = self.may_open(door, program) {
            return refuse(&why);
        }
        if ask.kind == PopupKind::Dialog {
            // An ordinary window, through the window manager, centred on
            // its parent - which must be a window, not a popup.
            let Some(frame) = self.desktop.window(parent).filter(|_| self.popups.get(parent).is_none()).map(|window| window.frame()) else {
                return refuse(gui::popup::Refusal::BadParent.describe());
            };
            // Never born apart from its family: its parent shown on this
            // desk (k233-popup-1's review).
            if !self.desktop.may_take_dialog(parent) {
                return refuse("its window is put away or on another desk");
            }
            // A window covering the screen leaves it first: else the
            // dialog - modal, often - would be hidden under it, its
            // program waiting on it unseen (qt-popup-2's review).
            if self.fullscreen.is_some_and(|(on, _, _)| on == parent) {
                self.leave_fullscreen("a dialog of it opened");
            }
            let (width, height) = (ask.width + 2 * BORDER, ask.height + TITLE_HEIGHT + 2 * BORDER);
            let room = self.popup_room(frame.x + frame.width as i32 / 2, None);
            let at = gui::popup::centred(frame, width, height, room);
            let mut message = [0u8; 64];
            let Some(n) = (Open { width: ask.width, height: ask.height, title: ask.title }).encode(&mut message) else {
                return refuse("not a window it can open");
            };
            self.open(&message[..n], &[channel, memory], false, door, program, Some((parent, at)));
            return;
        }
        // A menu or tool tip: for the window with the focus, or a menu of
        // its; never a tool tip's.
        let root = self.popups.root_of(parent);
        if self.popups.get(parent).is_some_and(|popup| popup.kind == PopupKind::Tooltip) {
            return refuse(gui::popup::Refusal::BadParent.describe());
        }
        if self.desktop.focus() != Some(root) {
            return refuse(gui::popup::Refusal::NotFocused.describe());
        }
        let (Some(content), Some(root_content)) = (self.popup_content(parent), self.popup_content(root)) else {
            return refuse(gui::popup::Refusal::NotFocused.describe());
        };
        // In its parent's pixels: the desktop's, at its scale.
        let scale = self.clients[slot].as_ref().map_or(1, |client| client.scale.max(1));
        let s = scale as i32;
        let anchor = Rect::new(content.x.saturating_add(ask.x.div_euclid(s)), content.y.saturating_add(ask.y.div_euclid(s)), ask.anchor_width / scale, ask.anchor_height / scale);
        let Some(anchor) = gui::popup::anchor_in(anchor, content) else {
            return refuse(gui::popup::Refusal::Outside.describe());
        };
        let fullscreen = self.fullscreen.is_some_and(|(on, _, _)| on == root);
        let room = self.popup_room(anchor.x + anchor.width as i32 / 2, fullscreen.then_some(root));
        let (width, height) = gui::screen::logical_of((ask.width, ask.height), scale);
        // Never able to pass for a screen, nor - a tool tip, which a press
        // goes through - to lay a fake button over another window.
        if let Err(refusal) = gui::popup::size_allowed(ask.kind, width, height, room) {
            return refuse(refusal.describe());
        }
        let Some(rect) = gui::popup::place(anchor, ask.edge, width, height, room) else {
            return refuse(gui::popup::Refusal::TooBig.describe());
        };
        let Some(free) = self.clients.iter().position(Option::is_none) else { return refuse("no room for another window") };
        let shrunk = if scale > 1 { Pixels::new(width, height) } else { None };
        if scale > 1 && shrunk.is_none() {
            return refuse("no room for another window");
        }
        let pixels = match taaj::memory_map(memory, false) {
            Ok(pixels) => pixels.cast::<u32>().cast_const(),
            Err(_) => return refuse("the window's memory cannot be read"),
        };
        let id = self.desktop.reserve_id();
        let (ended, release) = match self.popups.open(Popup { id, kind: ask.kind, parent, rect }, root, root_content, fullscreen) {
            Ok(opened) => opened,
            Err(refusal) => {
                let _ = taaj::memory_unmap(pixels.cast_mut().cast());
                return refuse(refusal.describe());
            }
        };
        let told = self.clients[slot].as_ref().map_or(1, |client| client.scale_told);
        // A third party's popup is a third party's (publishers-1).
        let third_party = self.client(parent).is_some_and(|c| c.third_party) || program.is_some_and(|p| self.programs.get(p).is_some_and(|door| door.third_party));
        let scales = self.clients[slot].as_ref().is_some_and(|client| client.scales);
        let mut client = Client { id, channel, memory, pixels, width: ask.width, height: ask.height, held: RefCell::new(Held::new()), resize_asked: false, attention: false, caret: None, chooser: false, third_party, frame: None, gpu: OnGpu::No, frame_held: None, scales, scale, scale_next: scale, scale_told: told, shrunk, drops: false, upload: None, texture_refused: false, placed: Some(rect) };
        client.shrink(Rect::new(0, 0, ask.width, ask.height));
        client.send(Event::Opened { id, format: self.screen.format });
        // Where it went, first: before anything is drawn in it.
        client.send(Event::Placed { x: (rect.x - content.x).saturating_mul(s), y: (rect.y - content.y).saturating_mul(s) });
        if self.contrast {
            client.send(Event::Contrast(true));
        }
        if self.light {
            client.send(Event::Light(true));
        }
        if self.subpixel != gui::subpixel::Subpixel::Grey {
            client.send(Event::Subpixel(self.subpixel));
        }
        // And the accent colour (look-1), if one is chosen.
        if self.accent != gui::accent::DEFAULT {
            client.send(Event::Accent(self.accent));
        }
        // And reduce motion (widgets-1), if on.
        if self.reduce_motion {
            client.send(Event::ReduceMotion(true));
        }
        if self.reader {
            client.send(Event::Reader(true));
        }
        self.clients[free] = Some(client);
        self.routes.opened(id, door);
        if let Some(program) = program {
            self.programs.opened(program, id);
        }
        println!("[display] popup {id} ({}) of window {parent} opened, {width}x{height} at ({}, {})", ask.kind.name(), rect.x, rect.y);
        self.damage.add(gui::desktop::with_shadow(rect));
        self.end_popups(ended);
        // A press held when the first menu opened: the manager hears it
        // let go (its copy and the parent see the release); the rest of
        // it is the chain's.
        // A window covering the screen hears the pointer itself, not
        // through the manager: it is told (k233-popup-1's review: its
        // button stuck down). The rest of the press is the chain's, so
        // last_buttons stays as it is - the chain sees the release.
        let (x, y) = self.pointer_at;
        match release {
            Some(gui::popup::Release::Manager) => self.tell_wm(WmReport::Pointer { x, y, buttons: 0 }),
            Some(gui::popup::Release::Fullscreen(id)) => self.fullscreen_pointer(id, x, y, 0, true),
            None => {}
        }
    }

    /// The pointer while popups are open: true if they took it - the
    /// window manager is not told.
    /// Every report goes through `Popups::pointer`, which keeps the
    /// buttons held - a menu opened under a held press needs them.
    fn popup_pointer(&mut self, x: i32, y: i32, buttons: u8, wheel: i8) -> bool {
        let pointed = self.popups.pointer(x, y, buttons);
        self.end_popups(pointed.ended);
        if let Some((id, x, y)) = pointed.to {
            if let Some(client) = self.client(id) {
                let (x, y) = client.to_pixels(x, y);
                match wheel {
                    0 => client.send(Event::Pointer { x, y, buttons }),
                    clicks => client.send(Event::Wheel { x, y, clicks }),
                }
            }
        }
        pointed.taken
    }
}

/// The lock's salt (K125): the clocks when the display started - nothing
/// a guess could know before.
fn salt() -> [u8; 16] {
    let mut salt = [0u8; 16];
    salt[..8].copy_from_slice(&taaj::realtime_ns().to_le_bytes());
    salt[8..].copy_from_slice(&taaj::monotonic_ns().to_le_bytes());
    salt
}

/// The pixels of window `id`: its program's (the terminal's too).
fn content(clients: &[Option<Client>], id: Id) -> Option<Image<'_>> {
    // In the desktop's pixels: a window drawn at a scale above 1, shrunk
    // (desktop-k232-1).
    clients.iter().flatten().find(|client| client.id == id).map(Client::shown)
}

fn main() -> i64 {
    let (Some(memory), Some(messages), Some(keys_in), Some(windows), Some(link)) = (
        taaj::startup_handle(0),
        taaj::startup_handle(1),
        taaj::startup_handle(3),
        taaj::startup_handle(4),
        taaj::startup_handle(5),
    ) else {
        println!("[display] started without its handles");
        return 1;
    };
    let mut pings = taaj::startup_handle(2);
    // The session door (K279, k279-door-1): a channel, or none - then no
    // session is registered at all (fail closed), as with an older
    // display.service.
    let mut registration = taaj::startup_handle(12).filter(|&handle| taaj::memory_size(handle).is_err());
    if registration.is_none() {
        println!("[display] no session door: users' sessions cannot be registered");
    }
    // The window manager's channels (K?-window-manager): without them,
    // nothing the pointer does moves a window.
    let (wm, decisions) = (taaj::startup_handle(6), taaj::startup_handle(7));
    let mut message = [0u8; abi::MESSAGE_MAX as usize];

    // INFO first. Before it, the queue holds what came while the
    // display before this one had stopped: text with no screen to show
    // it on (when there is no terminal), thrown away - and the keys typed
    // meanwhile, kept and taken once the screen is set up
    // (K?-replaced-display-keys: until then a command typed while the
    // display stalled was lost with it).
    let mut early = EarlyKeys::default();
    // (With it, on a machine whose screen is a virtio GPU's, the channel
    // the screen's changes are told on: K123.)
    let gpu;
    // (And after the framebuffer, from a virtio GPU with several
    // monitors, where each is in it: K232.)
    let monitors;
    let fb = loop {
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        match taaj::receive(messages, &mut message, &mut handles) {
            Ok((n, count)) if n > 0 && message[0] == abi::display::INFO => {
                gpu = (count == 1).then_some(handles[0]);
                for &extra in handles.get(1..count).unwrap_or(&[]) {
                    let _ = taaj::close(extra);
                }
                let end = (1 + FramebufferInfo::SIZE).min(n);
                monitors = Monitors::from_bytes(&message[end..n]);
                match FramebufferInfo::from_bytes(&message[1..end]) {
                    Some(fb) => break fb,
                    None => return 2,
                }
            }
            Ok((n, count)) => {
                for &handle in &handles[..count] {
                    let _ = taaj::close(handle);
                }
                early.keep(&message[..n]);
            }
            Err(_) => return 2,
        }
    };
    if fb.bpp != 32 || fb.width == 0 || fb.height == 0 || fb.pitch % 4 != 0 || fb.pitch / 4 < fb.width {
        println!("[display] {} bits per pixel: not supported yet", fb.bpp);
        return 3;
    }
    let bytes = taaj::memory_size(memory).unwrap_or(u64::from(fb.pitch) * u64::from(fb.height));
    let base = match taaj::memory_map(memory, true) {
        Ok(base) => base,
        Err(error) => {
            println!("[display] cannot map the framebuffer: {error:?}");
            return 4;
        }
    };
    let format = Format {
        red_size: fb.red_size,
        red_shift: fb.red_shift,
        green_size: fb.green_size,
        green_shift: fb.green_shift,
        blue_size: fb.blue_size,
        blue_shift: fb.blue_shift,
    };
    // The desktop's size: the screen's, or on a screen of many pixels
    // half or a third of it, each pixel drawn as a square (K124) - and
    // with several monitors (K232), their parts side by side, each
    // scaled by its own size. Monitors said to be outside the
    // framebuffer are not believed: one monitor, the whole of it.
    let inside = |l: &Monitors| l.monitors().iter().all(|m| u64::from(m.x) + u64::from(m.width) <= u64::from(fb.width) && u64::from(m.y) + u64::from(m.height) <= u64::from(fb.height));
    let layout = monitors.filter(inside).unwrap_or_else(|| Monitors::single(fb.width, fb.height));
    let first = layout.monitors()[0];
    let screen_scale = first.scale;
    let (width, height) = layout.desktop();
    let scale = if width >= 800 { 2 } else { 1 };
    let band_end = gui::terminal::band_end(height);
    let title_scale = 2 * scale;
    let theme = Theme::new(format);
    let backdrop = Backdrop {
        height,
        band_end,
        band: theme.band,
        band_line: theme.band_line,
        band_text: theme.band_text,
        title_x: 16 * scale as i32,
        title_y: (band_end.saturating_sub(font::HEIGHT as u32 * title_scale) / 2) as i32,
        title_scale,
        navy: format.pixel(0x10, 0x18, 0x30),
        wallpaper: look::Wallpaper::new(width, height, look::Shade::Dark),
        format,
        contrast: false,
        light: false,
        width,
        wall: None,
        desk: None,
        // Any program may wait on it (K86): no grant.
        pressure: taaj::memory_pressure().ok(),
        glass: None,
        frost: None,
        drawn_frosted: false,
        low_at: 0,
    };

    // Where the terminal's window goes: worked out from the screen's
    // size as the terminal works out its window's size (K115). With
    // room for no terminal, its window goes in the corner - it will not
    // ask for one.
    // (On the first monitor, where there are several.)
    let terminal_at = gui::terminal::place(first.desk_size().0, first.desk_size().1, font::WIDTH, font::HEIGHT, console::MAX_COLUMNS, console::MAX_ROWS)
        .map_or((0, 0), |place| (place.frame_x, place.frame_y));

    let Some(back) = Pixels::new(width, height) else {
        println!("[display] no memory for the screen's pixels");
        return 4;
    };
    let mut server = Server {
        screen: Screen { fb, base, bytes, format, layout, cursors: gui::cursor::Cursors::default(), cursor: (CursorShape::Arrow, Look::Theme(gui::cursor::Theme::TheTaaJ), gui::cursor::SIZE_DEFAULT), cursor_side: 0, gpu, changed: virtio::gpu::Batch::default(), plane: Plane::None, plane_shape: None, plane_at: None, plane_record: None, blits: Vec::new(), shows: Vec::new(), present: false, serial: 0, shades: Vec::new(), shades_dropped: 0, answers: Vec::new(), driver_ended: false, arrow_at: None, arrow_touched: Vec::new(), outputs: None, uploads: Vec::new(), textures: true, textures_all: false, textures_refused: false, redo: Vec::new(), drawn: Vec::new(), unbinds: Vec::new() },
        back,
        backdrop,
        theme,
        accented: theme,
        accent: gui::accent::DEFAULT,
        transparency: true,
        glass: (255, 255),
        transparency_setting: None,
        shape: look::SHAPE_DEFAULT,
        shape_setting: None,
        shadow_tiles: gui::shadow::Tiles::new(),
        placed_from: None,
        fade_kept: Default::default(),
        blur_pool: gui::blur::Pool::default(),
        menu_glass: gui::blur::Glass::default(),
        menu_prep_at: None,
        menu_prepared: false,
        desktop: Desktop::new(width, height),
        clients: [const { None }; WINDOWS_MAX],
        terminal: None,
        terminal_at,
        terminal_drew: false,
        terminal_refit: false,
        early_keys: [0; EARLY_KEYS],
        early_length: 0,
        clipboard: None,
        pressed: None,
        drag: None,
        scales_chosen: [gui::screen::AUTOMATIC; gui::screen::MONITORS_MAX],
        physical_told: [gui::screen::Physical::Unknown; gui::screen::MONITORS_MAX],
        animations: Animations::default(),
        animated_at: 0,
        frame_parts: FrameParts::default(),
        spent: Spent::default(),
        drawn_tick: u64::MAX,
        frames: 0,
        held: 0,
        frames_answered: [0; 3],
        reduce_motion: false,
        reduce_setting: None,
        blank_setting: None,
        blank_lock: false,
        volume_setting: None,
        volume: None,
        theme_setting: None,
        accent_setting: None,
        themes: gui::cursor::Themes::default(),
        themes_setting: None,
        busy: Vec::new(),
        access_setting: None,
        subpixel_setting: None,
        access_echoes: input::access_kept::Echoes::new(),
        gestures: Gestures::default(),
        super_alone: false,
        copy_asked: None,
        damage: Damage::default(),
        planned: core::cell::Cell::new(0),
        key_times: KeyTimes::new(),
        watch: Watch::default(),
        modifiers: 0,
        key_mode: false,
        keyboard: Keyboard::new(),
        driver_keys: DriverKeys::new(),
        touched: (0, 0, 0, 0),
        touch_view: gesture::Frozen::new(),
        access: Access::new(),
        mouse_keys: MouseKeys::new(),
        latches: [Latch::Off; input::access::LATCH_NAMES.len()],
        key_window: [0; KEY_CODES],
        wm,
        wm_held: Held::new(),
        list_took: [0; 8],
        last_buttons: 0,
        trusted: Trusted::new(salt(), |input| crypto::sha2::sha256(input)),
        checker: None,
        programs: Programs::default(),
        popups: Popups::new(),
        window_limit: gui::limits::PROGRAM_DEFAULT,
        limit_setting: None,
        fullscreen: None,
        lock_wait_shown: false,
        notices: Vec::new(),
        glyphs: None,
        clock_minute: taaj::realtime_ns() / 60_000_000_000,
        blanker: Blanker::new(gui::idle::ticks(gui::idle::DEFAULT_MINUTES, abi::TICKS_PER_SECOND), taaj::ticks()),
        contrast: false,
        light: false,
        subpixel: gui::subpixel::Subpixel::Grey,
        format,
        zoom: 1,
        pointer_at: (width as i32 / 2, height as i32 / 2),
        settings: Vec::new(),
        hover: None,
        open_paths: [0; OPEN_PATH_BURST],
        search: gui::launcher::Search::new(),
        // The system's entries until the menu first opens (K275): the
        // window manager is told their count now, the packages' when it
        // opens - /system may not be there yet.
        menu: menu_built(gui::apps::builtin()),
        menu_rest_until: 0,
        menu_source: None,
        installed_rebuilds: gui::apps::Rebuilds::new(INSTALLED_GAP),
        menu_skipped: Vec::new(),
        menu_read: false,
        menu_tries: 0,
        programs_seen: 0,
        programs_unlisted: false,
        chrome: look::Chrome::new(look::Face::Bitmap),
        icons: look::Icons::new(),
        chrome_setting: None,
        installed_setting: None,
        language_setting: None,
        languages: Vec::new(),
        language_pending: None,
        language_retry_at: 0,
        language_tries: 0,
        installed: Vec::new(),
        desk_items: Vec::new(),
        desk: look::DeskIcons::new(),
        panel_hover: None,
        menu_hover: None,
        can_sleep: false,
        suspend_answer: None,
        suspend_rest_until: 0,
        suspend_asks: 0,
        desk_menu: None,
        confirm: None,
        icons_by_name: false,
        desk_setting: None,
        wallpaper_due: None,
        wallpaper_asked: None,
        clock_date: false,
        reader: false,
        acceleration: Acceleration::DEFAULT,
        ime: None,
        // The machine's file chooser's channel (K279), its service
        // file's grant after the names - known before the windows and
        // sessions kept are back.
        routes: Routes::new(taaj::startup_handle(11)),
        shut_doors: Vec::new(),
        choices: Vec::new(),
        power_watch: None,
        power: Power::default(),
        power_unwatched_said: false,
        ime_on: false,
        ime_credit: gui::ime_credit::Credit::new(),
        ime_target: None,
        trusted_last: ("", 0),
        hold: taaj::hold::Hold::find(),
    };
    // The power group at the menu's foot (desktop-basics-1): Sleep only
    // once power says the machine can suspend.
    let entries = core::mem::take(&mut server.menu);
    server.menu = server.with_power(entries);
    server.desktop.set_menu_entries(server.menu.len());
    server.desk_items = desk_items(&server.menu, server.icons_by_name);
    server.compose(server.desktop.screen());
    println!("[display] the screen goes off after {} minutes without a key or the pointer", gui::idle::DEFAULT_MINUTES);
    // A new screen, with no windows: the manager forgets those it knew.
    let screen = server.desktop.screen();
    // The display's own state, as the one before it left it (desktop-19).
    let session = server.restore_session();
    server.tell_wm(WmReport::Reset { width: screen.width, height: screen.height, cascaded: 0, menu: server.menu_rows(), desk: server.desktop.desk() });
    // The windows the display before this one kept (K204).
    server.restore_sessions();
    server.restore_programs_and_lock();
    server.restore_windows();
    server.restore_wallpaper();
    // Reduce motion as kept (K231): asked of settingsd, the answer taken
    // in the loop. Startup handle 10, the display's names (its service
    // file's last grant).
    server.ask_reduce_motion(taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err()));
    server.ask_screen_off(taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err()));
    server.ask_volume(taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err()));
    // The theme as kept (theme-2): after the session's restore, so that
    // what settingsd keeps - the user's last choice, across boots - wins.
    server.ask_theme(taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err()));
    server.ask_accent(taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err()));
    server.ask_themes(taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err()));
    server.ask_transparency(taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err()));
    server.ask_shape(taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err()));
    // The glass's opacities for the theme as it starts (look-1).
    server.band_colours();
    server.ask_chrome(taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err()));
    server.ask_desk_settings(taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err()));
    server.ask_can_suspend();
    server.ask_installed(taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err()));
    server.ask_language(taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err()));
    server.ask_access(taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err()));
    server.ask_subpixel(taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err()));
    // The batteries' charge and the source, for the panel (K159): asked
    // now, and again each minute while there is none (`tick`); without
    // `power.watch` in the manifest, or with no power service, None, and
    // the panel shows no indicator, as before.
    server.watch_power();
    // The window limit as kept (k125-lock-1).
    server.ask_window_limit(taaj::startup_handle(10).filter(|&names| taaj::memory_size(names).is_err()));
    println!("[display] painted the {}x{} screen from ring 3 (framebuffer at {base:p})", fb.width, fb.height);
    // The blend's SIMD path checked against the scalar one on this CPU,
    // once (k229-2; 16,256 pixels, tens of microseconds). The host tests
    // check every value, but only on the host's CPU: this line is how an
    // AArch64 boot shows that NEON mixes as `mix_bytes` does.
    let (checked, wrong) = gfx::mix_check();
    println!("[display] the blend's SIMD: {}, {wrong} of {checked} checked pixels differ from one at a time", gfx::mix_simd());
    if layout.monitors().len() > 1 {
        print!("[display] {} monitors:", layout.monitors().len());
        for m in layout.monitors() {
            print!(" {}x{} at {} (scale {}),", m.width, m.height, m.x, m.scale);
        }
        println!(" one desktop {width}x{height} across them");
    } else if screen_scale > 1 {
        println!("[display] a screen of many pixels: the desktop is {width}x{height}, each of its pixels {screen_scale}x{screen_scale}");
    }
    // The keys typed while there was no display, in the order typed:
    // kept for the terminal until its window opens again (`early_keys`).
    if early.count > 0 || early.lost > 0 {
        let now = taaj::ticks();
        for &(code, down, source) in &early.keys[..early.count] {
            match down {
                abi::display::KEYS_UP => server.keys_up(source, now),
                _ => server.key_code(source, code, down == 1, now),
            }
        }
        println!("[display] {} key events from before the screen was set up taken, {} lost", early.count, early.lost);
    }
    // On a virtio GPU: is there a cursor plane for the arrow (k229-1)?
    // Drawn into the screen until the driver answers.
    server.screen.ask_plane();
    // The pointer starts in the middle; it is drawn once something
    // moves it - a screen with no mouse shows no arrow.
    let mut mouse = Mouse {
        x: width as i32 / 2,
        y: height as i32 / 2,
        held: Buttons::new(),
        arrow: Sprite::new(),
        acceleration: Acceleration::new(server.acceleration),
    };
    // A kept session's zoom (desktop-19): the arrow is the mouse's.
    if let Some(session) = session.filter(|session| session.zoom > 1) {
        server.set_zoom(u32::from(session.zoom), &mut mouse);
    }

    /// What each handle waited on is.
    #[derive(Clone, Copy)]
    enum From {
        Messages,
        KeysIn,
        Windows,
        Registration,
        Link,
        Decisions,
        Pings,
        Setting,
        BlankSetting,
        VolumeSetting,
        Power,
        ThemeSetting,
        AccentSetting,
        ThemesSetting,
        TransparencySetting,
        ShapeSetting,
        AccessSetting,
        SubpixelSetting,
        ChromeSetting,
        InstalledSetting,
        LanguageSetting,
        DeskSetting,
        Plane,
        Client(usize),
        Choice(usize),
        /// A user's session's door, hold, chooser (chooser-session-2).
        Door(SessionId),
        Hold(SessionId),
        SessionChooser(SessionId),
        /// The log-in's checker, the window limit's setting, a
        /// program's own door (k125-lock-1).
        Checker,
        LimitSetting,
        Program(u32),
        /// Memory runs low (K86), while the desk's pixels are kept.
        Pressure,
    }
    loop {
        // First, between batches, whoever asks if this loop is turning.
        if let Some(channel) = pings {
            if !taaj::answer_pings(channel) {
                pings = None;
            }
        }
        let mut waited = [0 as Handle; WAITS];
        let mut from = [From::Messages; WAITS];
        let mut count = 0;
        let mut wait_on = |handle: Handle, what: From| {
            waited[count] = handle;
            from[count] = what;
            count += 1;
        };
        wait_on(messages, From::Messages);
        wait_on(keys_in, From::KeysIn);
        wait_on(windows, From::Windows);
        wait_on(link, From::Link);
        if let Some(channel) = registration {
            wait_on(channel, From::Registration);
        }
        if let Some(channel) = decisions {
            wait_on(channel, From::Decisions);
        }
        if let Some(channel) = pings {
            wait_on(channel, From::Pings);
        }
        if let Some(watched) = &server.reduce_setting {
            for channel in watched.waits() {
                wait_on(channel, From::Setting);
            }
        }
        if let Some(watched) = &server.blank_setting {
            for channel in watched.waits() {
                wait_on(channel, From::BlankSetting);
            }
        }
        if let Some(watched) = &server.volume_setting {
            for channel in watched.waits() {
                wait_on(channel, From::VolumeSetting);
            }
        }
        if let Some(channel) = server.power_watch {
            wait_on(channel, From::Power);
        }
        if let Some(channel) = server.screen.plane_channel() {
            wait_on(channel, From::Plane);
        }
        if let Some(watched) = &server.theme_setting {
            for channel in watched.waits() {
                wait_on(channel, From::ThemeSetting);
            }
        }
        if let Some(watched) = &server.accent_setting {
            for channel in watched.waits() {
                wait_on(channel, From::AccentSetting);
            }
        }
        if let Some(watched) = &server.themes_setting {
            for channel in watched.waits() {
                wait_on(channel, From::ThemesSetting);
            }
        }
        if let Some(watched) = &server.transparency_setting {
            for channel in watched.waits() {
                wait_on(channel, From::TransparencySetting);
            }
        }
        if let Some(watched) = &server.shape_setting {
            for channel in watched.waits() {
                wait_on(channel, From::ShapeSetting);
            }
        }
        if let Some(watched) = &server.access_setting {
            for channel in watched.waits() {
                wait_on(channel, From::AccessSetting);
            }
        }
        if let Some(watched) = &server.subpixel_setting {
            for channel in watched.waits() {
                wait_on(channel, From::SubpixelSetting);
            }
        }
        if let Some(watched) = &server.chrome_setting {
            for channel in watched.waits() {
                wait_on(channel, From::ChromeSetting);
            }
        }
        if let Some(watched) = &server.installed_setting {
            for channel in watched.waits() {
                wait_on(channel, From::InstalledSetting);
            }
        }
        if let Some(watched) = &server.language_setting {
            for channel in watched.waits() {
                wait_on(channel, From::LanguageSetting);
            }
        }
        if let Some(watched) = &server.desk_setting {
            for channel in watched.waits() {
                wait_on(channel, From::DeskSetting);
            }
        }
        for (slot, client) in server.clients.iter().enumerate() {
            if let Some(client) = client {
                wait_on(client.channel, From::Client(slot));
            }
        }
        for (at, choice) in server.choices.iter().enumerate() {
            wait_on(choice.channel, From::Choice(at));
        }
        if let Some(channel) = server.checker {
            wait_on(channel, From::Checker);
        }
        if let Some(watched) = &server.limit_setting {
            for channel in watched.waits() {
                wait_on(channel, From::LimitSetting);
            }
        }
        for door in server.programs.doors() {
            wait_on(door.channel, From::Program(door.id));
        }
        for session in server.routes.sessions() {
            if !server.shut_doors.contains(&session.id) {
                wait_on(session.door, From::Door(session.id));
            }
            wait_on(session.hold, From::Hold(session.id));
            if server.routes.has_chooser(session.id) {
                wait_on(session.chooser, From::SessionChooser(session.id));
            }
        }
        // Last: what is ready before it is taken first.
        if let Some(pressure) = server.pressure_wait() {
            wait_on(pressure, From::Pressure);
        }
        let waited = &waited[..count];
        // Key events a window had no room for, again; while any are held,
        // the next tick is looked at too (K?-lost-key).
        // (Every window's, not only up to the first still holding some.)
        let mut holding = false;
        for client in server.clients.iter().flatten() {
            holding |= client.flush_keys();
        }
        // And the window manager's reports (K?-window-manager).
        holding |= server.flush_wm();
        // A held key's repeat, or sticky and slow keys' next moment
        // (K127: a key being accepted, the right Shift's 8 s).
        // And mouse keys' next move (K127), while a keypad key moves it.
        let keys_next = [server.keyboard.next(), server.access.next(), server.mouse_keys.next()].into_iter().flatten().min();
        let next = match (keys_next, holding) {
            (Some(at), true) => Some(at.min(taaj::ticks() + 1)),
            (None, true) => Some(taaj::ticks() + 1),
            (at, false) => at,
        };
        // And the clock's next minute, or a notification's end (K119,
        // K126).
        let due = server.next_due();
        // While an animation runs, the next tick: a frame each, at most.
        // And damage held for the next tick (display-frame-1): drawn then.
        let due = if server.animations.is_empty() && server.damage.is_empty() { due } else { due.min(taaj::ticks() + 1) };
        // And settingsd looked for again, if it went.
        let due = server.reduce_setting.as_ref().and_then(|watched| watched.retry_at()).map_or(due, |at| due.min(at));
        let due = server.blank_setting.as_ref().and_then(|watched| watched.retry_at()).map_or(due, |at| due.min(at));
        let due = server.limit_setting.as_ref().and_then(|watched| watched.retry_at()).map_or(due, |at| due.min(at));
        let due = server.volume_setting.as_ref().and_then(|watched| watched.retry_at()).map_or(due, |at| due.min(at));
        let due = server.theme_setting.as_ref().and_then(|watched| watched.retry_at()).map_or(due, |at| due.min(at));
        let due = server.accent_setting.as_ref().and_then(|watched| watched.retry_at()).map_or(due, |at| due.min(at));
        let due = server.themes_setting.as_ref().and_then(|watched| watched.retry_at()).map_or(due, |at| due.min(at));
        // The busy cursor's end, if no window opens first (look-2).
        let due = server.busy.iter().min().map_or(due, |&at| due.min(at.max(taaj::ticks() + 1)));
        let due = server.transparency_setting.as_ref().and_then(|watched| watched.retry_at()).map_or(due, |at| due.min(at));
        let due = server.shape_setting.as_ref().and_then(|watched| watched.retry_at()).map_or(due, |at| due.min(at));
        let due = server.access_setting.as_ref().and_then(|watched| watched.retry_at()).map_or(due, |at| due.min(at));
        let due = server.subpixel_setting.as_ref().and_then(|watched| watched.retry_at()).map_or(due, |at| due.min(at));
        let due = server.chrome_setting.as_ref().and_then(|watched| watched.retry_at()).map_or(due, |at| due.min(at));
        let due = server.installed_setting.as_ref().and_then(|watched| watched.retry_at()).map_or(due, |at| due.min(at));
        let due = server.language_setting.as_ref().and_then(|watched| watched.retry_at()).map_or(due, |at| due.min(at));
        let due = if server.language_pending.is_some() { due.min(server.language_retry_at) } else { due };
        let due = server.desk_setting.as_ref().and_then(|watched| watched.retry_at()).map_or(due, |at| due.min(at));
        // And the kept wallpaper asked for, a moment after it changed.
        let due = server.wallpaper_due.map_or(due, |at| due.min(at));
        // And the start menu's glass made ahead (look-2).
        // Not in the past: `prepare_menu` waits while something is drawn
        // or moves, and a due time gone by would wake the loop at once.
        let due = server.menu_prep_at.map_or(due, |at| due.min(at.max(taaj::ticks() + 1)));
        let due = server.installed_rebuilds.due().map_or(due, |at| due.min(at));
        // And /system's entries asked for again, until read once.
        let due = if server.menu_read { due } else { due.min(server.menu_rest_until.max(taaj::ticks() + 1)) };
        // And a finger held still, for its long press (K232).
        let due = server.touch_due().map_or(due, |at| due.min(at));
        // And a window's frame request with nothing left to draw for it,
        // or one not seen (window-frames-1): only while one waits, so a
        // display with no request waiting is not woken by them.
        let due = server.frames_due().map_or(due, |at| due.min(at));
        // And the keeps and forgets init had no room for (keeper-leak-1).
        if let Some(hold) = server.hold.as_ref().filter(|hold| hold.owed_deadline().is_some_and(|when| taaj::ticks() >= when)) {
            hold.flush_owed();
        }
        let due = server.hold.as_ref().and_then(taaj::hold::Hold::owed_deadline).map_or(due, |at| due.min(at));
        let next = Some(next.map_or(due, |at| at.min(due)));
        // Until something comes - or a held key's next repeat (K116).
        match next {
            Some(at) => {
                if taaj::object_wait_until(waited, at).is_err() {
                    return 5;
                }
                server.repeat(taaj::ticks());
                server.tick(taaj::ticks());
                server.setting_retry(taaj::ticks());
            }
            None => {
                if taaj::object_wait(waited).is_err() {
                    return 5;
                }
            }
        }
        // The desk's pixels let go for memory: whether it is still low
        // (a look, no wait) - the rest before they are made again.
        if server.backdrop.low_at != 0 && server.backdrop.desk.is_none() {
            server.backdrop.note_pressure();
        }
        // Everything already waiting, up to BATCH, before any drawing.
        let mut taken = 0;
        let mut batch = Batch::default();
        server.touch_tick(&mut mouse, &mut batch);
        // Mouse keys' move due, and whatever the keys taken at the wake
        // (a repeat, slow keys' acceptance) made of the keypad (K127).
        server.mouse_keys_tick(taaj::ticks(), &mut mouse, &mut batch);
        while taken < BATCH {
            let Ok(Some(ready)) = taaj::poll(waited) else { break };
            taken += 1;
            match from[ready] {
                From::Messages => {
                    let n = match receive(messages, &mut message) {
                        Ok(n) => n,
                        Err(Error::PeerClosed) => return 0,
                        Err(_) => return 5,
                    };
                    server.take(&message[..n], &mut mouse, &mut batch);
                }
                From::KeysIn => {
                    // The drivers' bytes: dropped. The bytes come from the
                    // keys (KEY, above), in the layout chosen here (K116).
                    if receive(keys_in, &mut message).is_err() {
                        return 5;
                    }
                }
                From::Windows | From::Link => {
                    let on_link = matches!(from[ready], From::Link);
                    let channel = if on_link { link } else { windows };
                    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                    match taaj::receive(channel, &mut message, &mut handles) {
                        // On the link, a message with no handles is what
                        // the shell asked of the display, passed on by the
                        // terminal (K44).
                        Ok((n, 0)) if on_link => server.take(&message[..n], &mut mouse, &mut batch),
                        // On the windows channel, with no handles: a
                        // notification (K126).
                        Ok((n, 0)) => server.notice(&message[..n]),
                        // SESSION on the machine's door: refused since
                        // k279-door-1 - the log-in registers on the
                        // session door, which no other program has.
                        Ok((n, given)) if !on_link && gui::protocol::is_session(&message[..n]) => {
                            server.refuse_session(&handles[..given], gui::protocol::SESSION_NOT_REGISTRATION);
                        }
                        // The desktop's picture without a window
                        // (desktop-basics-1): `wallpaper`'s.
                        Ok((n, given)) if !on_link && gui::protocol::DeskPicture::decode(&message[..n]).is_some() => {
                            server.desk_picture(&message[..n], &handles[..given]);
                        }
                        Ok((n, given)) => {
                            server.open(&message[..n], &handles[..given], on_link, Door::Machine, None, None);
                            // A new window: wait again with its channel.
                            break;
                        }
                        Err(_) => return 5,
                    }
                }
                // The session door (K279, k279-door-1): a user's
                // session, from the log-in - its waits added. Nothing
                // else is taken there.
                From::Registration => {
                    let Some(channel) = registration else { continue };
                    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                    match taaj::receive(channel, &mut message, &mut handles) {
                        Ok((n, given)) if gui::protocol::is_session(&message[..n]) => {
                            server.register_session(Door::Machine, &handles[..given]);
                            break;
                        }
                        // A program's own door, from init's shell
                        // (k125-lock-1): waited on from the next turn.
                        Ok((n, given)) if gui::protocol::program_door(&message[..n]).is_some() => {
                            let permits = gui::protocol::program_door(&message[..n]).unwrap_or(0);
                            server.take_program(permits, &handles[..given]);
                            break;
                        }
                        // The log-in's checker for the lock (k125-lock-1).
                        Ok((n, given)) if gui::protocol::is_checker(&message[..n]) => {
                            server.take_checker(&handles[..given]);
                            break;
                        }
                        Ok((_, given)) => {
                            for &handle in &handles[..given] {
                                let _ = taaj::close(handle);
                            }
                            println!("[display] the session door: a message that is not SESSION, PROGRAM or CHECKER dropped");
                        }
                        // init keeps its far end, so this is not to be;
                        // not waited on again rather than woken for ever.
                        Err(error) => {
                            println!("[display] the session door could not be read ({error:?}): no more sessions are registered");
                            registration = None;
                            break;
                        }
                    }
                }
                // What the window manager decided (K?-window-manager).
                From::Decisions => {
                    let Some(channel) = decisions else { continue };
                    match receive(channel, &mut message) {
                        Ok(n) => {
                            if let Some(decision) = Decision::decode(&message[..n]) {
                                server.decided(decision);
                            }
                        }
                        Err(_) => return 5,
                    }
                }
                // A ping: answered at the top of the loop.
                From::Pings => break,
                // Reduce motion, as kept or as changed (K231).
                From::Setting => server.setting_event(waited[ready]),
                // The screen-off time, as kept or as changed (K244).
                From::BlankSetting => server.blank_setting_event(waited[ready]),
                // The volume, as kept or as changed (K237).
                From::VolumeSetting => server.volume_setting_event(waited[ready]),
                From::Power => {
                    if !server.power_event() {
                        // Closed: no longer waited on.
                        break;
                    }
                }
                // The theme, as kept or as changed (K231, theme-2).
                From::ThemeSetting => server.theme_setting_event(waited[ready]),
                From::AccentSetting => server.accent_setting_event(waited[ready]),
                From::ThemesSetting => server.themes_setting_event(waited[ready]),
                From::TransparencySetting => server.transparency_setting_event(waited[ready]),
                From::ShapeSetting => server.shape_setting_event(waited[ready]),
                // Sticky, slow, bounce and mouse keys, as kept or as
                // changed (K127, k127-settings-1).
                From::AccessSetting => server.access_setting_event(waited[ready]),
                // Subpixel text, as kept or as changed (K231, m8-small-1).
                From::SubpixelSetting => server.subpixel_setting_event(waited[ready]),
                From::ChromeSetting => server.chrome_setting_event(waited[ready]),
                From::DeskSetting => server.desk_setting_event(waited[ready]),
                From::InstalledSetting => server.installed_setting_event(waited[ready]),
                From::LanguageSetting => server.language_setting_event(waited[ready]),
                // The GPU's driver about its cursor plane (k229-1).
                From::Plane => {
                    let same = server.screen.plane_event(&mut mouse.arrow, mouse.x, mouse.y);
                    // Its answers about windows on the GPU (k229-compose-1).
                    server.gpu_answered();
                    // Its outputs changed (desktop-k232-1, hot-plug).
                    if let Some((kind, outputs)) = server.screen.outputs.take() {
                        server.outputs_told(kind, &outputs, &mut mouse);
                    }
                    if !same {
                        // Its channel changed: wait again with the new one.
                        break;
                    }
                }
                From::Client(slot) => {
                    let choices = server.choices.len();
                    if !server.request(slot) {
                        server.close(slot);
                        // The list of handles changed: wait again with the new one.
                        break;
                    }
                    // A choice begun or ended (K279): its channel waited on.
                    if server.choices.len() != choices {
                        break;
                    }
                }
                // A session's door (chooser-session-2): as the machine's,
                // its windows tagged with it. SESSION on it is refused.
                From::Door(id) => {
                    let door = waited[ready];
                    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                    match taaj::receive(door, &mut message, &mut handles) {
                        Ok((n, 0)) => server.notice(&message[..n]),
                        Ok((n, given)) if gui::protocol::is_session(&message[..n]) => server.register_session(Door::Session(id), &handles[..given]),
                        Ok((n, given)) if gui::protocol::DeskPicture::decode(&message[..n]).is_some() => server.desk_picture(&message[..n], &handles[..given]),
                        Ok((n, given)) => {
                            server.open(&message[..n], &handles[..given], false, Door::Session(id), None, None);
                            break;
                        }
                        // Every program that had it let go of it: not
                        // waited on again; the session lives on until
                        // its hold closes.
                        Err(_) => {
                            server.shut_doors.push(id);
                            break;
                        }
                    }
                }
                From::Hold(id) => {
                    server.session_hold(id, waited[ready]);
                    break;
                }
                From::Checker => {
                    server.checker_message();
                    if server.checker.is_none() {
                        break;
                    }
                }
                From::LimitSetting => server.limit_setting_event(waited[ready]),
                // A program's own door (k125-lock-1): as the machine's,
                // its windows counted against its limit.
                From::Program(id) => {
                    let door = waited[ready];
                    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
                    match taaj::receive(door, &mut message, &mut handles) {
                        Ok((n, 0)) => server.notice(&message[..n]),
                        Ok((n, given)) if gui::protocol::is_session(&message[..n]) => {
                            server.refuse_session(&handles[..given], gui::protocol::SESSION_NOT_REGISTRATION);
                        }
                        Ok((n, given)) if gui::protocol::DeskPicture::decode(&message[..n]).is_some() => server.desk_picture(&message[..n], &handles[..given]),
                        Ok((n, given)) => {
                            server.open(&message[..n], &handles[..given], false, Door::Machine, Some(id), None);
                            break;
                        }
                        // Every program that had it let go of it.
                        Err(_) => {
                            server.program_gone(id);
                            break;
                        }
                    }
                }
                From::SessionChooser(id) => {
                    server.session_chooser(id, waited[ready]);
                    break;
                }
                // Memory runs low: the desk's pixels given back. The
                // signal stays ready, and is not waited on again while
                // they are not kept: this batch ends here.
                From::Pressure => {
                    server.backdrop.let_desk_go();
                    // And the menu's looks (look-1, look-2), and the
                    // cursor's pictures but the one shown (look-2).
                    server.let_looks_go();
                    let (shape, look, _) = server.screen.cursor;
                    let side = server.screen.cursor_side;
                    server.screen.cursors.let_go_but(shape, look, side);
                    break;
                }
                // The file chooser, about one choice (K279).
                From::Choice(at) => {
                    if !server.choice_message(at) {
                        let choice = server.choices.remove(at);
                        let _ = taaj::close(choice.channel);
                    }
                    // Its window opened, or the choice ended: the
                    // handles changed.
                    break;
                }
            }
        }
        // Settings windows asked for (K121): as the shell's commands.
        for (kind, value) in core::mem::take(&mut server.settings) {
            let mut message = [0u8; 40];
            let length = match kind {
                abi::display::LAYOUT => match Layout::ALL.get(usize::from(value)).and_then(|layout| abi::display::layout_message(layout.name().as_bytes())) {
                    Some((layout, n)) => {
                        message[..n].copy_from_slice(&layout[..n]);
                        n
                    }
                    None => continue,
                },
                abi::display::ACCEL | abi::display::CONTRAST | abi::display::ZOOM | abi::display::READER | abi::display::THEME | abi::display::MONITORS | abi::display::REDUCE_MOTION | abi::display::STICKY_KEYS | abi::display::SLOW_KEYS | abi::display::BOUNCE_KEYS | abi::display::MOUSE_KEYS | abi::display::SUBPIXEL | abi::display::MOUSE_KEYS_SPEED | abi::display::TRANSPARENCY => {
                    message[..2].copy_from_slice(&[kind, value]);
                    2
                }
                // The accent colour (look-1): from a window (`search`'s
                // "accent blue"), one byte - the palette's place.
                abi::display::ACCENT => match gui::accent::PALETTE.get(usize::from(value)) {
                    Some(&(_, rgb)) => {
                        let [red, green, blue] = gui::accent::bytes(rgb);
                        message[..4].copy_from_slice(&[kind, red, green, blue]);
                        4
                    }
                    None => continue,
                },
                // The screen off when idle (K244): minutes, 0 never.
                abi::display::BLANK => {
                    println!("[display] a window asked for a setting: {kind} {value}");
                    server.set_blank(value, true);
                    continue;
                }
                _ => continue,
            };
            println!("[display] a window asked for a setting: {kind} {value}");
            server.take(&message[..length], &mut mouse, &mut batch);
        }
        // The batch's last hover, if a window that asked for every move
        // was under the pointer (`Request::Motion`): one a frame.
        server.send_hover();
        // Everything damaged, to the screen - the arrow off while that
        // is drawn, back on after.
        // The animations' frame (K231), after the batch: what they draw
        // at this moment, whatever moments were missed (`gui::animation`:
        // skipped, never caught up) - and the input was all taken first.
        // The popups' root looked at first (k233-popup-1): whatever this
        // batch did to it ends them.
        server.check_popups();
        // What runs (look-2, for the log), before this frame drops the
        // ones it ends.
        let running = (!server.animations.is_empty()).then(|| server.animations.what());
        let animated = (!server.animations.is_empty()).then(|| {
            let now = taaj::monotonic_ns();
            server.animated_at = now;
            let Server { animations, desktop, damage, .. } = &mut server;
            animations.advance(now, |id| desktop.window(id).filter(|window| !window.hidden()).map(|window| window.content), &mut |rect| damage.add(rect));
            now
        });
        // The display's own CPU time when an animation's frame began
        // (look-2): the frame's wall time less this is what others ran
        // meanwhile, on one CPU.
        let cpu_at = animated.map(|_| taaj::process_cpu_ns());
        let mut parts = FrameParts::default();
        server.spent = Spent { on: animated.is_some(), ..Spent::default() };
        parts.what = running.unwrap_or_default();
        server.fades_ended();
        // At most one composition a tick for what the windows drew
        // (display-frame-1). A terminal printing a long output sends
        // damage after every few lines, and on one CPU the display woke
        // and drew the screen for each: hundreds of times a second, far
        // more than a screen shows, and each time the CPU the printing
        // program needed. So damage that comes in a tick the screen was
        // already drawn in waits for the next tick (the loop's wait wakes
        // for it, above) and is drawn then, with whatever came meanwhile.
        // Not held: the first damage after a quiet tick - a typed key's
        // echo is drawn at once - and anything the user moves or watches
        // move (the pointer, animations, the magnifier), the bench, and
        // a batch after which the display stops (`display crash`, `stall`,
        // `deaf`: the tests read what is on the screen then).
        // Nothing waits for the display to draw (damage is sent and not
        // answered), so holding it holds nobody up.
        // Windows' memory handed to the GPU's driver as textures
        // (k229-blend-2): new windows, resized ones, a new driver's.
        server.adopt_windows();
        let now = taaj::ticks();
        let hold = !server.damage.is_empty()
            && now == server.drawn_tick
            && !batch.moved
            && !batch.bench
            && !batch.crash
            && batch.stall == 0
            && batch.deaf == 0
            && animated.is_none()
            && server.zoom <= 1
            && !server.blanker.blank();
        if hold {
            server.held += 1;
        }
        if !hold {
            for r in core::mem::take(&mut server.screen.redo) {
                server.damage.add(r);
            }
        }
        // The frosted menu (look-1) is blurred from what lies under it:
        // any damage that meets it takes in all of it, so it is composed
        // whole (`Damage` only joins, never splits) - its blur never
        // made of a part, with a seam where the part ended.
        // `Damage::add` joins the cheapest pair when it holds four, and a
        // join of two rectangles round the menu may cut through it: so
        // until no rectangle meets part of the menu only, each such is
        // grown to take it all in (bounded: each round grows one, and
        // there are four at most).
        server.menu_whole();
        let damage = if hold { Damage::default() } else { core::mem::take(&mut server.damage) };
        // Where the closed menu would open drawn again (look-2): its
        // glass looked at again, once the display is idle.
        if !server.desktop.menu_open() {
            let menu = server.desktop.menu_area();
            if damage.rects().iter().any(|rect| !rect.clip(&menu).is_empty()) {
                server.menu_prep_at = Some(taaj::ticks() + MENU_PREP_TICKS);
            }
        }
        // The cursor's shape, look or size changed (look-2): drawn again.
        if server.update_cursor(mouse.x, mouse.y) {
            batch.moved = true;
        }
        let drawn = server.screen.arrow_drawn(&mouse.arrow);
        // Whether this batch drew the screen: the windows' frame requests
        // waiting are answered by it (window-frames-1).
        let mut drew = false;
        // When its drawing started, and the pixels it composed, for
        // `display bench frames` (gui-fast-1).
        let (mut frame_started, mut frame_pixels) = (0u64, 0u64);
        // The windows the GPU drew in it (k229-compose-1).
        let mut blitted: Vec<Id> = Vec::new();
        // The screen off (K244): nothing drawn; waking draws it all.
        if server.blanker.blank() {
            batch.moved = false;
        } else if !damage.is_empty() || batch.moved {
            drew = true;
            if server.watch.on {
                frame_started = taaj::monotonic_ns();
                frame_pixels = damage.rects().iter().map(|r| r.clip(&server.desktop.screen())).map(|r| u64::from(r.width) * u64::from(r.height)).sum();
            }
            server.drawn_tick = now;
            server.frames += 1;
            server.screen.hide_arrow(&mut mouse.arrow);
            // Windows composed on the GPU (k229-compose-1): a damaged
            // rectangle the GPU draws every pixel of - one such window's
            // content with nothing over it, a frame of glspin's - is not
            // composed on the CPU at all, nor copied to the host: only
            // blitted and shown. Every other is composed as ever, and
            // the GPU then draws its windows' visible parts over it.
            // (k229-blend-2) The windows whose memory is a texture are
            // among them now, and what their programs drew is uploaded
            // first; each rectangle is composed leaving out what the GPU
            // draws there (`gpu_plan`), and an opaque window's piece that
            // is the whole rectangle is only blitted - a line printed in
            // the terminal is copied once, by the driver, not composed,
            // presented and copied again.
            server.take_uploads();
            server.planned.set(0);
            let mut composed: Vec<Plan> = Vec::new();
            for rect in damage.rects() {
                let area = rect.clip(&server.desktop.screen());
                let plan = server.gpu_plan(area);
                if plan.holes && plan.windows.iter().any(|w| w.opacity == 255 && w.pieces.len() == 1 && w.pieces[0].0 == area) {
                    blitted.extend(server.blit_plan(plan));
                    server.screen.gpu_show(area);
                    continue;
                }
                let started = animated.map(|_| taaj::monotonic_ns());
                server.compose_with(*rect, &plan);
                if let Some(started) = started {
                    parts.compose += taaj::monotonic_ns().saturating_sub(started);
                    parts.pixels += u64::from(area.width) * u64::from(area.height);
                    parts.rects += 1;
                }
                composed.push(plan);
            }
            if server.zoom > 1 && !server.trusted.active() {
                // The magnifier (K127): the whole view again, as the
                // pointer moves it.
                server.present_zoomed(&mut mouse);
                // Its GPU windows drawn by the GPU, at the view's scale
                // (k229-blend-1): not their stale memory.
                blitted.extend(server.gpu_magnified());
            } else if drawn || batch.moved {
                server.screen.show_arrow(&mut mouse.arrow, mouse.x, mouse.y);
            }
            // The GPU's windows over what the CPU drew and copied: the
            // composed rectangles, by their plans, and where the arrow
            // drawn into the screen came and went (no holes there: no
            // cursor plane).
            for area in core::mem::take(&mut server.screen.arrow_touched) {
                composed.push(server.gpu_plan(area));
            }
            for plan in composed {
                blitted.extend(server.blit_plan(plan));
            }
        }
        server.screen.arrow_touched.clear();
        // A virtio GPU's screen (K123): what was drawn, shown - and the
        // serial the GPU's driver answers once it is on the screen, if
        // the GPU drew windows in it (k229-compose-1).
        let flushed = animated.map(|_| taaj::monotonic_ns());
        let presented = server.screen.flush();
        if let Some(flushed) = flushed {
            parts.flush = taaj::monotonic_ns().saturating_sub(flushed);
        }
        if drew && server.watch.on {
            server.watch.frame(taaj::monotonic_ns().saturating_sub(frame_started), frame_pixels);
        }
        // The windows that asked when their frame is shown, told: those
        // this batch drew, and those whose time has come (`gui::frames`).
        // A window the GPU drew waits for the driver's word (`Held`).
        server.answer_frames(drew, &blitted, presented);
        // What an animation's frame cost, from its time to the screen:
        // logged when the last ends (the measure the frames are kept to).
        if let Some(at) = animated {
            let took = taaj::monotonic_ns().saturating_sub(at);
            parts.cpu = taaj::process_cpu_ns().saturating_sub(cpu_at.unwrap_or(0));
            parts.spent = core::mem::take(&mut server.spent);
            if server.animations.drawn(at, took) {
                server.frame_parts = parts;
            }
            if server.animations.is_empty() {
                let a = &server.animations;
                println!(
                    "[display] animations ended: {} frames, {} skipped, longest {} us, mean {} us; the longest {}",
                    a.frames,
                    a.skipped,
                    a.longest / 1000,
                    a.total / u64::from(a.frames.max(1)) / 1000,
                    core::mem::take(&mut server.frame_parts).said()
                );
            }
        }
        // What this batch drew is on the screen: keys whose echo the
        // terminal drew have reached it - not yet if its damage waits
        // for the next tick.
        if !hold {
            server.key_times.shown(core::mem::take(&mut server.terminal_drew));
            server.watch.shown();
        }
        // The menu's glass made of what an animation's frame found under
        // it, now the frame is on the screen (look-2); and made ahead, if
        // due and nothing else is to do.
        server.settle_menu_glass();
        server.prepare_menu();
        if batch.bench {
            server.bench(&mut mouse, pings);
        }
        if batch.compose_bench {
            server.compose_bench(&mut mouse, pings);
        }
        // The test of keys typed while the display lags (K?-lost-key):
        // nothing read - the keyboards' drivers find the queue full and
        // hold their keys - but init's pings answered, so that it is not
        // replaced (a new display would throw the queue's text away; its
        // keys it keeps since K?-replaced-display-keys).
        if batch.deaf > 0 {
            println!("[display] asked not to listen: reading nothing for {} ticks", batch.deaf);
            let until = taaj::ticks() + batch.deaf;
            while taaj::ticks() < until {
                if let Some(channel) = pings {
                    if !taaj::answer_pings(channel) {
                        pings = None;
                    }
                }
                taaj::sleep(until.saturating_sub(taaj::ticks()).min(10));
            }
            println!("[display] listening again");
        }
        // The test of a display that has stopped: what was asked for
        // is on the screen, and then nothing is done.
        if batch.crash {
            return 1;
        }
        if batch.stall > 0 {
            println!("[display] asked to stall: drawing nothing for {} ticks", batch.stall);
            taaj::sleep(batch.stall);
            println!("[display] drawing again");
        }
    }
}

/// A KEY message read (K42, K285): its code, its down byte (1 down, 0
/// up, or KEYS_UP with code 0) and its driver's number - the four-byte
/// form's 0, or the five-byte form's (`abi::display::KEY_FROM_*`, below
/// KEY_SOURCES). None for anything else: another message, a down byte
/// past 1 that is not KEYS_UP, a driver number past the last.
fn key_of(message: &[u8]) -> Option<(u16, u8, u8)> {
    let (low, high, down, source) = match *message {
        [abi::display::KEY, low, high, down] => (low, high, down, 0),
        [abi::display::KEY, low, high, down, source] if usize::from(source) < abi::display::KEY_SOURCES => (low, high, down, source),
        _ => return None,
    };
    let keys_up = [low, high, down] == [0, 0, abi::display::KEYS_UP];
    (down <= 1 || keys_up).then_some((u16::from_le_bytes([low, high]), down, source))
}

/// Key events kept before the display's INFO (`EarlyKeys`): as many as
/// fill a display queue twice over - the queue the stalled display left,
/// and what the keyboards' drivers held for it (K?-lost-key) and send
/// once there is room again, still before init's INFO.
const EARLY_KEY_EVENTS: usize = 128;

/// The keys that came before the display's INFO: those typed while the
/// display before this one had stopped (K?-replaced-display-keys).
struct EarlyKeys {
    /// Each a KEY's code, its down byte: 1 down, 0 up, or KEYS_UP
    /// (K285), let go of in order with the rest - and its driver's
    /// number (0 for the four-byte form).
    keys: [(u16, u8, u8); EARLY_KEY_EVENTS],
    count: usize,
    /// Past EARLY_KEY_EVENTS: counted, and said.
    lost: usize,
}

impl Default for EarlyKeys {
    fn default() -> Self {
        EarlyKeys { keys: [(0, 0, 0); EARLY_KEY_EVENTS], count: 0, lost: 0 }
    }
}

impl EarlyKeys {
    /// A message from before INFO: a KEY kept, anything else (text, the
    /// pointer, what the shell asked of the display that stopped) not.
    fn keep(&mut self, message: &[u8]) {
        if let Some((code, down, source)) = key_of(message) {
            if self.count < EARLY_KEY_EVENTS {
                self.keys[self.count] = (code, down, source);
                self.count += 1;
            } else {
                self.lost += 1;
            }
        }
    }
}

/// What a batch of messages asked for, done once the batch is drawn.
#[derive(Default)]
struct Batch {
    /// Ticks to do nothing for (`display stall`).
    stall: u64,
    /// The pointer moved: the arrow is drawn again.
    moved: bool,
    /// `display bench`.
    bench: bool,
    /// `display bench compose` (k229-measure-1).
    compose_bench: bool,
    /// Ticks to read nothing for, answering pings (`display deaf`).
    deaf: u64,
    /// `display crash` (K204): end after this batch.
    crash: bool,
}

impl Server {
    /// The pointer has moved, or its buttons or wheel changed (a mouse's
    /// report, or a touchscreen's gesture's): what follows from it.
    fn pointed(&mut self, mouse: &mut Mouse, batch: &mut Batch, wheel: i8) {
        batch.moved = true;
        let before = self.pointer_at;
        self.pointer_at = (mouse.x, mouse.y);
        // The drag's label follows the pointer (K233).
        if let Some(chars) = self.drag.as_ref().map(|drag| drag.label.len()).filter(|_| before != self.pointer_at) {
            let (old, new) = (self.drag_rect(chars, before), self.drag_rect(chars, self.pointer_at));
            self.damage.add(old);
            self.damage.add(new);
        }
        // The system's screen up (K125): the pointer is nobody's.
        if self.trusted.active() {
            return;
        }
        // A chain of menus open (k233-popup-1): theirs, or nobody's.
        if self.popup_pointer(mouse.x, mouse.y, mouse.buttons(), wheel) {
            self.last_buttons = mouse.buttons();
            return;
        }
        // A window covering the screen (k125-lock-1): its, directly.
        if let Some((id, _, _)) = self.fullscreen {
            let changed = mouse.buttons() != self.last_buttons;
            self.last_buttons = mouse.buttons();
            self.fullscreen_pointer(id, mouse.x, mouse.y, mouse.buttons(), changed || before != self.pointer_at && mouse.buttons() != 0);
            return;
        }
        // A press with the list behind "+N" open closes it here at once
        // (many-windows-2's review), as the manager's copy closes it on
        // any press - so a list open only here (the copies disagreed) is
        // put away by a click, not only by a key. On a row, the manager
        // brings that window forward by its own copy as ever.
        let pressed = mouse.buttons() & !self.last_buttons;
        self.last_buttons = mouse.buttons();
        // The power group's question, or the desk's own menu, up
        // (desktop-basics-1): the pointer theirs - a press on the question
        // answers it or (outside it) cancels it; on the menu a row is
        // chosen, a press outside closes it and goes no further.
        if let Some(ask) = self.confirm {
            if pressed != 0 {
                let answer = ask.press(mouse.x, mouse.y, self.desktop.screen());
                self.confirm_answer(answer);
            }
            return;
        }
        if let Some(mut desk_menu) = self.desk_menu {
            let answer = if pressed != 0 {
                desk_menu.press(mouse.x, mouse.y)
            } else if mouse.buttons() == 0 {
                let moved = desk_menu.hover(mouse.x, mouse.y);
                self.desk_menu = Some(desk_menu);
                moved
            } else {
                MenuAnswer::Nothing
            };
            self.desk_menu_answer(answer);
            return;
        }
        // A right press on the bare desk: its own menu, there. The press
        // goes no further.
        if pressed & gui::gesture::RIGHT != 0 && pressed & LEFT == 0 && !self.desktop.task_list_open() && self.desk_bare(mouse.x, mouse.y) {
            self.open_desk_menu(mouse.x, mouse.y, false);
            return;
        }
        // The desk's icons, the clock's date (ui-polish-1): a left press -
        // before the list closes, so a press that only closes it does not
        // also choose an icon under it - and, with no button held, what
        // the pointer is over lit.
        if pressed & LEFT != 0 && !self.desktop.task_list_open() {
            self.desk_press(mouse.x, mouse.y);
        }
        if mouse.buttons() == 0 {
            self.hover_at(mouse.x, mouse.y);
        }
        if pressed != 0 && self.desktop.task_list_open() {
            let closed = self.show_task_list(false);
            self.apply(closed);
        }
        // What it does to the windows is the window manager's to say
        // (K?-window-manager); the arrow is drawn here, now.
        self.tell_wm(WmReport::Pointer { x: mouse.x, y: mouse.y, buttons: mouse.buttons() });
        if wheel != 0 {
            self.wheel(mouse.x, mouse.y, wheel);
        }
    }

    /// A touchscreen's frame: its fingers in pixels (the absolute
    /// pointer's scaling), through the gestures, then their reports.
    fn touch(&mut self, touch: &Touch, mouse: &mut Mouse, batch: &mut Batch) {
        // In the desktop's pixels, already divided by the screens' scale:
        // the gestures' thresholds are the same under the finger at any
        // DPI (`gesture::on_desktop`). Across the touchscreen's own
        // monitor only (K232, small-display-1): the first output - a
        // laptop's own panel - when there are several.
        let part = self.touch_part();
        self.touched = part;
        let mut fingers = [(0u8, 0i32, 0i32); TOUCH_MAX];
        for (finger, contact) in fingers.iter_mut().zip(touch.contacts()) {
            let (x, y) = gesture::on_monitor(contact.x, contact.y, part, ABSOLUTE_MAX);
            *finger = (contact.id, x, y);
        }
        let mut reports = Reports::default();
        self.gestures.frame(now_ms(), &fingers[..touch.contacts().len()], &mut |p| reports.push(p));
        // The view stays held after the last lift (the re-review): let
        // go there, the zoom would slide to the tapped point. It is let
        // go when another device moves the pointer or the zoom changes
        // (`touch_view_release`), so the next touch maps through what is
        // on the screen - also after a touch whose end never came.
        self.gestured(&reports, mouse, batch);
    }

    /// The zoom's view held for touches let go (`gesture::Frozen`): a
    /// mouse or mouse keys moved the pointer, the zoom or the monitors
    /// changed. The zoom follows the pointer again.
    fn touch_view_release(&mut self) {
        self.touch_view.release();
    }

    /// The touchscreen's monitor's part of the desktop (K232,
    /// small-display-1): the first monitor's - output 0, the GPU's first
    /// scanout, a laptop's built-in panel, or with it turned off the
    /// first left - the same monitor the zoom magnifies (`zoom_view`).
    /// The whole desktop with one monitor, as before.
    fn touch_part(&self) -> (i32, i32, u32, u32) {
        let layout = &self.screen.layout;
        match layout.monitors().first() {
            Some(m) if layout.monitors().len() > 1 => {
                let (width, height) = m.desk_size();
                (m.desk_x as i32, 0, width, height)
            }
            _ => {
                let (width, height) = self.screen.desktop();
                (0, 0, width, height)
            }
        }
    }

    /// A finger held still long enough (`gui::gesture`'s long press):
    /// looked at each time the loop wakes, which it does for it
    /// (`touch_due`).
    fn touch_tick(&mut self, mouse: &mut Mouse, batch: &mut Batch) {
        if self.gestures.due_ms().is_none() {
            return;
        }
        let mut reports = Reports::default();
        self.gestures.tick(now_ms(), &mut |p| reports.push(p));
        self.gestured(&reports, mouse, batch);
    }

    /// The windows' frame requests (window-frames-1, `gui::frames`)
    /// answered whose answer is due: after a batch that drew the screen
    /// (`drew`), every window seen; with no damage held, a seen window
    /// that asked in an earlier tick; a window not seen (minimised, or
    /// the screen off), throttled, a second after it asked. `time` is
    /// now, just after the flush: when the frame went to the screen.
    ///
    /// A window the GPU drew in this batch (`blitted`, k229-compose-1),
    /// asked Present as `presented`: its Shown is held until the GPU's
    /// driver says that batch is on the screen (`gpu_answered`) - its
    /// fence answered, the host's GL done - or half a second has gone.
    fn answer_frames(&mut self, drew: bool, blitted: &[Id], presented: Option<u32>) {
        let now = taaj::ticks();
        let time = taaj::monotonic_ns();
        let damage_waiting = !self.damage.is_empty();
        let blank = self.blanker.blank();
        // Held answers whose driver never said: given now.
        self.release_frames(None, false);
        for client in self.clients.iter_mut().flatten() {
            let Some(asked) = client.frame else { continue };
            let seen = !blank && (self.desktop.window(client.id).is_some_and(|window| !window.hidden()) || self.popups.get(client.id).is_some());
            if let Some(outcome) = frames::answer(asked, now, drew, seen, damage_waiting) {
                client.frame = None;
                if let (Outcome::Shown, Some(serial), true) = (outcome, presented, blitted.contains(&client.id)) {
                    // One held a window: an older one held is answered now
                    // (its batch went before this one's).
                    if let Some(old) = client.frame_held.replace(gui::compose::Held { asked, serial, since: now }) {
                        client.send(Event::Shown { serial: old.asked.serial, outcome, time, refresh: frames::REFRESH_NS });
                        self.frames_answered[outcome as usize] += 1;
                    }
                    continue;
                }
                client.send(Event::Shown { serial: asked.serial, outcome, time, refresh: frames::REFRESH_NS });
                self.frames_answered[outcome as usize] += 1;
            }
        }
    }

    /// The tick by which a waiting frame request must be looked at again,
    /// if any waits.
    fn frames_due(&self) -> Option<u64> {
        let blank = self.blanker.blank();
        self.clients
            .iter()
            .flatten()
            .filter_map(|client| {
                // A held answer (k229-compose-1): by its time at the latest.
                let held = client.frame_held.map(|held| held.since + gui::compose::HELD_TICKS);
                let Some(asked) = client.frame else { return held };
                let seen = !blank && (self.desktop.window(client.id).is_some_and(|window| !window.hidden()) || self.popups.get(client.id).is_some());
                Some(held.map_or(frames::due(asked, seen), |held| held.min(frames::due(asked, seen))))
            })
            .min()
    }

    /// The tick the gestures want to be looked at by, if any.
    fn touch_due(&self) -> Option<u64> {
        let due = self.gestures.due_ms()?;
        let wait = due.saturating_sub(now_ms());
        Some(taaj::ticks() + wait.div_ceil(1000 / abi::TICKS_PER_SECOND))
    }

    fn gestured(&mut self, reports: &Reports, mouse: &mut Mouse, batch: &mut Batch) {
        let (width, height) = self.screen.desktop();
        for p in reports.all() {
            // While zoomed, what the magnified monitor shows under the
            // finger (the review of small-display-1): the view round the
            // pointer, as it is when the report comes.
            // Through the view held for the touch (`gesture::Frozen`):
            // the pointer this moves must not move the view the next
            // report is mapped through.
            let (x, y) = match self.zoom_view() {
                Some(view) if self.zoom > 1 => self.touch_view.map(p.x, p.y, self.touched, self.zoom as i32, (view.desk.x, view.desk.y)),
                _ => (p.x, p.y),
            };
            mouse.place(x, y, p.buttons, width, height);
            self.pointed(mouse, batch, p.wheel);
            // A pinch (K232, small-display-1): the desktop zoomed round
            // the pointer, between the fingers - `display zoom`'s 1 to 3.
            if p.zoom != 0 {
                let zoom = (self.zoom as i32).saturating_add(i32::from(p.zoom)).clamp(1, 3) as u32;
                if zoom != self.zoom {
                    // set_zoom lets go: the new zoom's view is taken round
                    // the pinch, then held.
                    self.set_zoom(zoom, mouse);
                    if let Some(view) = self.zoom_view() {
                        self.touch_view.hold((view.desk.x, view.desk.y), self.zoom as i32);
                    }
                }
            }
        }
    }

    /// One display message: from the drivers (POINTER, KEY), or what the
    /// shell asks of the display (STALL, BENCH, KEYS, LAYOUT), which
    /// comes along the link from the terminal (K44). Text does not come
    /// here: it goes straight to the terminal.
    fn take(&mut self, message: &[u8], mouse: &mut Mouse, batch: &mut Batch) {
        let (width, height) = self.screen.desktop();
        if let Some(report) = Report::from_message(message) {
            // The screen off (K244): the pointer wakes it, and what it
            // did goes no further (the arrow's place and the buttons are
            // kept, so that the next report is told as from there).
            if self.blanker.pointer(taaj::ticks()) == IdleInput::Wake {
                mouse.take(report, width, height);
                if (mouse.x, mouse.y) != self.pointer_at {
                    self.touch_view_release();
                }
                self.pointer_at = (mouse.x, mouse.y);
                return self.wake();
            }
            mouse.take(report, width, height);
            // A mouse that moved the pointer: the zoom follows it again.
            if (mouse.x, mouse.y) != self.pointer_at {
                self.touch_view_release();
            }
            self.pointed(mouse, batch, report.wheel);
        }
        // A touchscreen's fingers (K232): what they mean is decided in
        // `gui::gesture`, and comes back as pointer reports, taken as a
        // mouse's are (`pointed`).
        if let Some(touch) = Touch::from_message(message) {
            self.touch(&touch, mouse, batch);
        }
        match *message {
            [abi::display::STALL, ..] if message.len() == 9 => {
                let mut ticks = [0u8; 8];
                ticks.copy_from_slice(&message[1..9]);
                batch.stall = u64::from_le_bytes(ticks).min(abi::STALL_MAX);
            }
            [abi::display::DEAF, ..] if message.len() == 9 => {
                let mut ticks = [0u8; 8];
                ticks.copy_from_slice(&message[1..9]);
                batch.deaf = u64::from_le_bytes(ticks).min(abi::STALL_MAX);
            }
            // A key, or a driver's start (K285): with its driver's number
            // or without (`key_of`).
            [abi::display::KEY, ..] if key_of(message).is_some() => {
                if let Some((code, down, source)) = key_of(message) {
                    match down {
                        abi::display::KEYS_UP => self.keys_up(source, taaj::ticks()),
                        _ => self.key_code(source, code, down == 1, taaj::ticks()),
                    }
                }
                // The keypad's moves and clicks with mouse keys on (K127).
                self.mouse_keys_flush(mouse, batch);
            }
            [abi::display::LAYOUT, ref name @ ..] if !name.is_empty() => self.layout(name),
            [abi::display::BENCH] => batch.bench = true,
            [abi::display::BENCH, abi::display::BENCH_COMPOSE] => batch.compose_bench = true,
            [abi::display::BENCH, abi::display::BENCH_TEXTURES_OFF] => self.set_textures(false),
            [abi::display::BENCH, abi::display::BENCH_TEXTURES_ON] => self.set_textures(true),
            [abi::display::BENCH, gui::protocol::BENCH_FRAMES] => self.watch.toggle(),
            [abi::display::CONTRAST, on] if on <= 1 => self.set_contrast(on == 1),
            [abi::display::THEME, look] if look <= 1 => self.set_light(look == 1, true),
            [abi::display::ACCENT, red, green, blue] => self.set_accent(gui::accent::from_bytes([red, green, blue]), true),
            [abi::display::TRANSPARENCY, on] if on <= 1 => self.set_transparency(on == 1, true),
            // The cursor's theme and size and the icons' theme (look-2):
            // 255 leaves a part as it is.
            [abi::display::THEMES, cursor, size, icons] => match self.themes.with_request(cursor, size, icons) {
                Some(themes) => self.set_themes(themes, true),
                None => println!("[display] themes {cursor} {size} {icons}: refused"),
            },
            [abi::display::SHAPE, corners, shadow] if u32::from(corners) <= look::RADIUS_MAX && shadow <= gui::pack::SHADOW_MAX => self.set_shape((corners, shadow), true),
            [abi::display::REDUCE_MOTION, on] if on <= 1 => self.set_reduce_motion(on == 1, true),
            [abi::display::MONITORS, count] if (1..=gui::screen::MONITORS_MAX as u8).contains(&count) => self.set_monitors(usize::from(count), None, mouse),
            // A monitor's scale (desktop-k232-1): `display scale N OUTPUT`.
            [abi::display::SCALE, output, scale] if usize::from(output) < gui::screen::MONITORS_MAX && scale <= gui::screen::MAX as u8 => self.set_scale(output, scale, mouse),
            [abi::display::READER, on] if on <= 1 => self.set_reader(on == 1),
            // Kept for the next boot (K127, k127-settings-1).
            [abi::display::STICKY_KEYS, on] if on <= 1 => {
                self.set_sticky(on == 1);
                self.keep_access();
            }
            [abi::display::SLOW_KEYS, ticks] => {
                self.set_slow(ticks);
                self.keep_access();
            }
            [abi::display::BOUNCE_KEYS, ticks] => {
                self.set_bounce(ticks);
                self.keep_access();
            }
            [abi::display::MOUSE_KEYS, on] if on <= 1 => {
                self.set_mouse_keys(on == 1);
                self.keep_access();
                self.mouse_keys_flush(mouse, batch);
            }
            [abi::display::MOUSE_KEYS_SPEED, level] => {
                self.set_mouse_keys_speed(level);
                self.keep_access();
            }
            [abi::display::ZOOM, zoom] if (1..=3).contains(&zoom) => self.set_zoom(u32::from(zoom), mouse),
            [abi::display::SUBPIXEL, way] => match gui::subpixel::Subpixel::from_byte(way) {
                Ok(way) => self.set_subpixel(way, true),
                Err(why) => println!("[display] subpixel text {way} refused ({why:?})"),
            },
            // The screen off when idle (K244): `display blank N`.
            [abi::display::BLANK, minutes] => self.set_blank(minutes, true),
            [abi::display::ACCEL, level] if level <= abi::display::ACCEL_MAX => {
                mouse.acceleration.set_level(level);
                self.acceleration = level;
                self.keep_session();
                println!("[display] pointer acceleration {level}");
            }
            // The test of a window manager that crashes: passed on to it.
            // The test of a display that crashes (K204): it ends after
            // this batch, and init starts it again.
            [abi::display::CRASH] => {
                println!("[display] asked to crash: ending, for init to start it again");
                batch.crash = true;
            }
            [abi::display::CRASH_WM] => {
                println!("[display] asking the window manager to crash");
                self.tell_wm(WmReport::Crash);
            }
            [abi::display::KEYS, a, b, c, d] => {
                self.key_times.start(u32::from_le_bytes([a, b, c, d]).min(abi::display::KEYS_MAX));
            }
            _ => {}
        }
    }
}

/// The next message's length. Handles are not part of these messages,
/// but a message may bring some - and one that did not fit would stay
/// at the head of the queue, refused again forever. So they are taken,
/// and closed.
fn receive(channel: Handle, message: &mut [u8]) -> Result<usize, Error> {
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    let (n, count) = taaj::receive(channel, message, &mut handles)?;
    for &handle in &handles[..count] {
        let _ = taaj::close(handle);
    }
    Ok(n)
}
