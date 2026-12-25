//! How big the desktop is drawn on a screen (K124): a screen of many
//! pixels in a small space - a laptop's 2560x1600, a 4K monitor - shows
//! text one pixel a pixel too small to read. Such a screen is *scaled*:
//! the desktop is laid out at its size divided by a whole number, and
//! each of its pixels shown as a square that many pixels wide. Worked
//! out the same by the window server and the terminal, from the screen's
//! size alone.
//!
//! A whole number keeps every pixel sharp (a font pixel is 2x2, never
//! 1.5). The screen's size is all there is to go by (its inches are
//! not known), so the rule is the usual one: 2560x1440 and more is
//! doubled - 2560x1600 laptops, 4K (3840x2160) and 5K monitors, with a
//! desktop of 1280x720 to 2560x1440 - and three times 1920x1080 and
//! more (8K) tripled.
//!
//! Per monitor (desktop-k232-1): each output's scale may be chosen by
//! hand (`Layout::with_scales`); a window that says it can draws at the
//! scale of the monitor holding most of it (`Layout::window_scale`, its
//! pixels `buffer_for`), and the display copies those pixels to that
//! monitor as they are (`uncovered`) - sharp - and shrinks them
//! (`shrink`) where it composes in the desktop's pixels. New windows open
//! on the pointer's monitor (`Layout::place`); a monitor removed sends
//! its windows to another (`rehome`).
//!
//! From its inches (desktop-k232-2, the user's decision of 2026-12-25):
//! a monitor whose EDID's size the GPU's driver tells the display is
//! scaled by its dots per inch, not its pixels (`auto_scale`, `dpi`) -
//! a 27-inch 2560x1440 monitor is 109 dpi and stays at 1, a 13-inch
//! 2560x1600 laptop is 232 and is doubled. The size rule above is left
//! for screens nothing says the inches of (the firmware's, the standard
//! VGA's, an output the driver did not tell).
//!
//! The rule when no size is known (k234-k232-rest-1): the standard VGA
//! (`bochs`, QEMU's 1234:1111) and AArch64's ramfb tell no size, by
//! design. ramfb has no EDID at all. The standard VGA's EDID is always
//! an emulator's - QEMU makes its millimetres from the mode at 100 dpi,
//! whatever the host's monitor (bochs says them in its log) - so a dpi
//! from it would describe no screen: a 2560x1600 window on a 4K host
//! monitor would be "100 dpi" and stay at 1. For both the size rule
//! above stands (`Physical::Unknown`): the pixels are all that is true.
//! virtio-gpu's EDID is the one QEMU fills from its window's monitor
//! (GTK, D-Bus), so its size is told (desktop-k232-2). And the
//! full-screen terminal, which knows only the framebuffer's size (and
//! sizes its window by the size rule), is fitted by the display to the
//! first monitor's part of the desktop whenever the layout changes
//! (the display's `fit_terminal`).

use alloc::vec::Vec;

use gfx::Rect;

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

/// The most monitors one desktop spans (K232).
pub const MONITORS_MAX: usize = 4;

/// A monitor's scale not chosen by hand: the one its size calls for
/// (desktop-k232-1).
pub const AUTOMATIC: u32 = 0;

/// What the display knows of a monitor's size in the world
/// (desktop-k232-2): its scale's default is worked out from it
/// (`auto_scale`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Physical {
    /// Nothing told: a screen no GPU driver speaks for (the firmware's,
    /// the standard VGA's), an output the driver did not say. The size
    /// rule, as before (`scale`).
    #[default]
    Unknown,
    /// Its driver said, and there is no size: a projector, an EDID that
    /// gives none, a monitor with no EDID at all. Scale 1.
    NoSize,
    /// Its EDID's size, width and height in mm (`edid::Edid::size_mm`).
    Mm(u32, u32),
}

/// A monitor this many dots per inch or more is doubled by default
/// (desktop-k232-2), and this many tripled. The user's decision
/// (2026-12-25): "about 2x above ~170 dpi, 1x below". Both are where a
/// screen is equally far, in ratio, from a desktop of about 120 dpi on
/// either side of the step: 120 x sqrt(1 x 2) = 170 and 120 x sqrt(2 x
/// 3) = 294, so 300 - a 14-inch 4K laptop (315 dpi) is 105 at 3 and 157
/// at 2, the first the nearer; a 15.6-inch 4K one (282) stays at 2.
pub const DPI_DOUBLED: u32 = 170;
pub const DPI_TRIPLED: u32 = 300;
/// More dots per inch than this is no screen's: a size in the EDID that
/// is not one (16 x 9 "mm", an aspect ratio; 1 x 1 cm). Phones are 400
/// to 570.
pub const DPI_MOST: u32 = 600;
/// A monitor's part of the desktop is never made smaller than this by
/// its dpi (desktop-k232-2): a 1920x1200 10-inch panel (226 dpi) at 2
/// would be a 960x600 desktop, too small for the terminal and a window
/// beside it; it stays at 1. A scale chosen by hand may go below.
pub const DESK_LEAST: (u32, u32) = (1024, 600);
/// How far the screen's aspect and its pixels' may differ before the
/// size is not believed (desktop-k232-2), in percent: a quarter. A 16:9
/// screen's is 1.78, 4:3's 1.33 - a mode that does not fill the screen,
/// or a size that is not this screen's.
pub const ASPECT_SLACK: u64 = 25;

/// A `width` x `height` screen's dots per inch when it is `mm` (width,
/// height) big (desktop-k232-2): the mean of across and down, rounded.
/// None if the size does not fit the pixels: a side of 0, an aspect a
/// quarter off the pixels' (turned a quarter - a size given for the
/// panel's own way up, shown on its side - is tried too), or more than
/// DPI_MOST.
pub fn dpi(width: u32, height: u32, mm: (u32, u32)) -> Option<u32> {
    let (w, h) = (u64::from(width), u64::from(height));
    let fits = |(mw, mh): (u32, u32)| {
        let (mw, mh) = (u64::from(mw), u64::from(mh));
        // width / height against mw / mh, crossed: within ASPECT_SLACK.
        let (a, b) = (w * mh, h * mw);
        mw != 0 && mh != 0 && a.max(b) * 100 <= a.min(b) * (100 + ASPECT_SLACK)
    };
    let (mw, mh) = [mm, (mm.1, mm.0)].into_iter().find(|&m| fits(m))?;
    // dots per inch = pixels * 25.4 / mm: in tenths of a mm.
    let across = w * 254 * 2 / (u64::from(mw) * 10);
    let down = h * 254 * 2 / (u64::from(mh) * 10);
    // Each doubled, so the sum's half rounds: (2a + 2d + 2) / 4.
    let dpi = (across + down + 2) / 4;
    (dpi <= u64::from(DPI_MOST)).then_some(dpi as u32)
}

/// A `width` x `height` monitor's scale when none is chosen by hand
/// (desktop-k232-2): by its dpi if its size is known - 1 below
/// DPI_DOUBLED, 2 below DPI_TRIPLED, else 3, made smaller while its
/// part of the desktop would be under DESK_LEAST; 1 if it has no size,
/// or one that does not fit it (`dpi`); the size rule (`scale`) if
/// nothing is known.
pub fn auto_scale(width: u32, height: u32, physical: Physical) -> u32 {
    let (mw, mh) = match physical {
        Physical::Unknown => return scale(width, height),
        Physical::NoSize => return 1,
        Physical::Mm(mw, mh) => (mw, mh),
    };
    let Some(dpi) = dpi(width, height, (mw, mh)) else { return 1 };
    let mut s = if dpi >= DPI_TRIPLED {
        3
    } else if dpi >= DPI_DOUBLED {
        2
    } else {
        1
    };
    while s > 1 && (width / s < DESK_LEAST.0 || height / s < DESK_LEAST.1) {
        s -= 1;
    }
    s.min(MAX)
}

/// A monitor: a rectangle of the framebuffer one screen shows (in the
/// framebuffer's pixels), the scale its size calls for, and where its
/// part of the desktop is (in the desktop's pixels).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Monitor {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub scale: u32,
    /// Its part of the desktop: from `desk_x`, `width / scale` x
    /// `height / scale` (the top row of the desktop is every monitor's
    /// top row).
    pub desk_x: u32,
    /// Which output it is (desktop-k232-1): its place in the list the
    /// layout was made from - the GPU's scanout order. What a monitor
    /// is known by when the layout changes (`rehome`), and what a scale
    /// chosen by hand is kept for (`Layout::with_scales`).
    pub output: u8,
    /// Its size in the world, as far as it is known (desktop-k232-2):
    /// what its automatic scale is worked out from.
    pub physical: Physical,
}

impl Monitor {
    /// Its part of the desktop's size.
    pub fn desk_size(&self) -> (u32, u32) {
        (self.width / self.scale, self.height / self.scale)
    }

    /// Whether the desktop's column `x` is on it.
    fn holds_column(&self, x: i32) -> bool {
        x >= self.desk_x as i32 && x < (self.desk_x + self.desk_size().0) as i32
    }
}

/// The monitors a desktop spans (K232), left to right, as the GPU's
/// driver laid them out in one framebuffer: each scaled by its own size
/// (a 2560x1600 laptop's panel doubled beside a 1920x1080 monitor as it
/// is), and the desktop their parts side by side - a window dragged
/// past one's right edge is on the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    monitors: [Monitor; MONITORS_MAX],
    count: usize,
}

impl Layout {
    /// The layout of `screens` - each (x, y, width, height) in the
    /// framebuffer; empty or zero-sized ones skipped, at most
    /// MONITORS_MAX. None if none is left.
    pub fn new(screens: &[(u32, u32, u32, u32)]) -> Option<Layout> {
        Layout::with_scales(screens, &[AUTOMATIC; MONITORS_MAX])
    }

    /// As `new`, each output's scale chosen by hand (desktop-k232-1,
    /// `display scale N OUTPUT`): `chosen[n]` for output n, AUTOMATIC
    /// (0) for the one its size calls for (`scale`), else 1 to MAX -
    /// a 27-inch 2560x1440 monitor on a desk that wants 1, a 1920x1080
    /// laptop panel that wants 2. Out of range: automatic.
    pub fn with_scales(screens: &[(u32, u32, u32, u32)], chosen: &[u32; MONITORS_MAX]) -> Option<Layout> {
        Layout::with_physical(screens, chosen, &[Physical::Unknown; MONITORS_MAX])
    }

    /// As `with_scales`, each output's size in the world known as far as
    /// `physical` says (desktop-k232-2): an automatic scale is then its
    /// dpi's (`auto_scale`). One chosen by hand wins.
    pub fn with_physical(screens: &[(u32, u32, u32, u32)], chosen: &[u32; MONITORS_MAX], physical: &[Physical; MONITORS_MAX]) -> Option<Layout> {
        let mut layout = Layout { monitors: [Monitor::default(); MONITORS_MAX], count: 0 };
        let mut desk_x = 0;
        for (output, &(x, y, width, height)) in screens.iter().enumerate().take(MONITORS_MAX) {
            if width == 0 || height == 0 {
                continue;
            }
            let scale = match chosen[output] {
                s @ 1..=MAX => s,
                _ => auto_scale(width, height, physical[output]),
            };
            layout.monitors[layout.count] = Monitor { x, y, width, height, scale, desk_x, output: output as u8, physical: physical[output] };
            desk_x += width / scale;
            layout.count += 1;
        }
        (layout.count > 0).then_some(layout)
    }

    /// The same monitors, each output's scale chosen again (`chosen` as
    /// `with_scales` takes it).
    pub fn rescaled(&self, chosen: &[u32; MONITORS_MAX]) -> Option<Layout> {
        let physical: [Physical; MONITORS_MAX] = core::array::from_fn(|n| self.output(n as u8).map_or(Physical::Unknown, |m| m.physical));
        self.measured(chosen, &physical)
    }

    /// The same monitors, each output's size in the world as `physical`
    /// says now (desktop-k232-2: the GPU's driver told it), each scale
    /// chosen again.
    pub fn measured(&self, chosen: &[u32; MONITORS_MAX], physical: &[Physical; MONITORS_MAX]) -> Option<Layout> {
        let mut screens = [(0, 0, 0, 0); MONITORS_MAX];
        let mut count = 0;
        for m in self.monitors() {
            let n = usize::from(m.output);
            screens[n] = (m.x, m.y, m.width, m.height);
            count = count.max(n + 1);
        }
        Layout::with_physical(&screens[..count], chosen, physical)
    }

    /// The monitor showing output `output`, if one does.
    pub fn output(&self, output: u8) -> Option<&Monitor> {
        self.monitors().iter().find(|m| m.output == output)
    }

    /// One monitor, the whole framebuffer: as before K232.
    pub fn single(width: u32, height: u32) -> Layout {
        Layout::new(&[(0, 0, width, height)]).unwrap_or(Layout { monitors: [Monitor::default(); MONITORS_MAX], count: 0 })
    }

    /// The layout described by a display's INFO after the framebuffer
    /// (K232): a count, then x, y, width and height as u32s for each.
    /// None if there is none, or the bytes are not that.
    pub fn from_bytes(bytes: &[u8]) -> Option<Layout> {
        let (&count, rest) = bytes.split_first()?;
        if count == 0 || rest.len() != usize::from(count) * 16 {
            return None;
        }
        let mut screens = [(0, 0, 0, 0); MONITORS_MAX];
        let field = |one: &[u8], n: usize| u32::from_le_bytes([one[4 * n], one[4 * n + 1], one[4 * n + 2], one[4 * n + 3]]);
        let mut n = 0;
        for one in rest.chunks_exact(16).take(MONITORS_MAX) {
            screens[n] = (field(one, 0), field(one, 1), field(one, 2), field(one, 3));
            n += 1;
        }
        Layout::new(&screens[..n])
    }

    /// The bytes `from_bytes` reads: at most 1 + 16 * MONITORS_MAX.
    pub fn to_bytes(screens: &[(u32, u32, u32, u32)], out: &mut [u8]) -> usize {
        let count = screens.len().min(MONITORS_MAX).min(out.len().saturating_sub(1) / 16);
        out[0] = count as u8;
        for (n, &(x, y, w, h)) in screens[..count].iter().enumerate() {
            for (k, field) in [x, y, w, h].iter().enumerate() {
                out[1 + 16 * n + 4 * k..1 + 16 * n + 4 * k + 4].copy_from_slice(&field.to_le_bytes());
            }
        }
        1 + 16 * count
    }

    pub fn monitors(&self) -> &[Monitor] {
        &self.monitors[..self.count]
    }

    /// The desktop's size: the monitors' parts side by side, as tall as
    /// the tallest.
    pub fn desktop(&self) -> (u32, u32) {
        self.monitors().iter().fold((0, 0), |(w, h), m| (w + m.desk_size().0, h.max(m.desk_size().1)))
    }

    /// The monitor the desktop's point (x, y) is on: the one holding its
    /// column, or - past every edge - the nearest one.
    pub fn at(&self, x: i32) -> &Monitor {
        let found = self.monitors().iter().find(|m| m.holds_column(x));
        found.unwrap_or(if x < 0 { &self.monitors[0] } else { &self.monitors[self.count.saturating_sub(1)] })
    }

    /// Where the desktop's point (x, y) starts on the framebuffer, and
    /// the scale there.
    pub fn to_screen(&self, x: i32, y: i32) -> (i32, i32, u32) {
        let m = self.at(x);
        let s = m.scale as i32;
        (m.x as i32 + (x - m.desk_x as i32) * s, m.y as i32 + y * s, m.scale)
    }

    /// The parts of the desktop's `rect` (x, y, width, height) on each
    /// monitor: the monitor, and the part (in the desktop's pixels),
    /// clipped to what the monitor shows.
    pub fn parts(&self, rect: (i32, i32, u32, u32)) -> impl Iterator<Item = (&Monitor, (i32, i32, u32, u32))> + '_ {
        self.monitors().iter().filter_map(move |m| {
            let (w, h) = m.desk_size();
            let left = rect.0.max(m.desk_x as i32);
            let right = (rect.0 + rect.2 as i32).min((m.desk_x + w) as i32);
            let top = rect.1.max(0);
            let bottom = (rect.1 + rect.3 as i32).min(h as i32);
            (left < right && top < bottom).then(|| (m, (left, top, (right - left) as u32, (bottom - top) as u32)))
        })
    }

    /// The monitor the desktop's column `x` is on, by its output.
    pub fn output_at(&self, x: i32) -> u8 {
        self.at(x).output
    }

    /// The scale a window whose frame is `frame` (x, y, width, height,
    /// in the desktop's pixels) draws at (desktop-k232-1): that of the
    /// monitors holding most of it - two of one scale counted together.
    /// It changes from `now` only when that scale holds SWITCH_SHARE of
    /// what shows of the window, or `now`'s holds none of it: a window
    /// dragged across a seam is not told a new scale at every pixel,
    /// and redraws once, well past the middle (Windows and macOS do the
    /// same). A window wholly off every monitor takes the nearest's.
    pub fn window_scale(&self, frame: (i32, i32, u32, u32), now: u32) -> u32 {
        let mut by_scale = [0u64; MAX as usize + 1];
        for (m, (_, _, w, h)) in self.parts(frame) {
            by_scale[m.scale as usize] += u64::from(w) * u64::from(h);
        }
        let total: u64 = by_scale.iter().sum();
        if total == 0 {
            return self.at(frame.0 + frame.2 as i32 / 2).scale;
        }
        // The first of the biggest: the lower scale wins a tie.
        let best = (1..=MAX as usize).fold(1, |best, s| if by_scale[s] > by_scale[best] { s } else { best }) as u32;
        let held_now = by_scale.get(now as usize).copied().unwrap_or(0);
        if best == now || held_now == 0 || by_scale[best as usize] * 100 >= total * SWITCH_SHARE {
            best
        } else {
            now
        }
    }

    /// Where a new window's frame of `size` (width, height) goes when
    /// the pointer is at the desktop's column `pointer_x`
    /// (desktop-k232-1): on that monitor, the `nth` step of a cascade
    /// begun at `start` from the monitor's own corner (the desktop's
    /// cascade, `gui::desktop::CASCADE`, moved onto it) - kept on that
    /// monitor where it fits, and never above `top` (the panel's foot).
    pub fn place(&self, pointer_x: i32, size: (u32, u32), top: u32, start: (i32, i32), step: i32, nth: u32) -> (i32, i32) {
        let m = self.at(pointer_x);
        let (desk_w, desk_h) = m.desk_size();
        let offset = (nth % 8) as i32 * step;
        let (left, right) = (m.desk_x as i32, m.desk_x as i32 + desk_w as i32);
        let x = (left + start.0 + offset).min(right - size.0 as i32).max(left);
        let y = (start.1 + offset).min(desk_h as i32 - size.1 as i32).max(top as i32);
        (x, y)
    }
}

/// A window takes a monitor's other scale only once that monitor holds
/// this much of it, in percent (`Layout::window_scale`): the design's
/// margin (docs/design/k232-screens.md, 3 (a)).
pub const SWITCH_SHARE: u64 = 60;

/// Where a window whose frame is `frame` goes when the monitors change
/// from `old` to `new` (desktop-k232-1, hot-plug or Ctrl+Alt+P): on the
/// output that held most of it, if that output is still there - moved
/// with it, as far as its part of the desktop moved; else (its monitor
/// removed) onto the new layout's first, at the same share of the way
/// across and down as it was on the old one, and inside it. Its size is
/// not changed: a window is as big in the desktop's pixels on any
/// monitor, its program asked for no new size. None: it stays where it
/// is.
pub fn rehome(frame: (i32, i32, u32, u32), old: &Layout, new: &Layout) -> Option<(i32, i32)> {
    let (x, y, width, height) = frame;
    // The old output holding most of it (the nearest, if none shows any).
    let mut most = (old.at(x + width as i32 / 2).output, 0u64);
    for (m, (_, _, w, h)) in old.parts(frame) {
        let area = u64::from(w) * u64::from(h);
        if area > most.1 {
            most = (m.output, area);
        }
    }
    let from = old.output(most.0)?;
    let (to_x, to_y) = match new.output(most.0) {
        Some(to) => (x + to.desk_x as i32 - from.desk_x as i32, y),
        None => {
            let to = new.monitors().first()?;
            let (from_w, from_h) = from.desk_size();
            let (to_w, to_h) = to.desk_size();
            // The share of the room it had to move in, kept.
            let share = |at: i32, room: u32, to_room: u32, size: u32| -> i32 {
                let room = room.saturating_sub(size).max(1);
                let to_room = to_room.saturating_sub(size);
                (i64::from(at.clamp(0, room as i32)) * i64::from(to_room) / i64::from(room)) as i32
            };
            (to.desk_x as i32 + share(x - from.desk_x as i32, from_w, to_w, width), share(y, from_h, to_h, height))
        }
    };
    // Inside the monitor it is now on, as far as it fits there.
    let to = new.at(to_x + width as i32 / 2);
    let (desk_w, desk_h) = to.desk_size();
    let (left, right) = (to.desk_x as i32, to.desk_x as i32 + desk_w as i32);
    let to_x = to_x.min(right - width as i32).max(left);
    let to_y = to_y.min(desk_h as i32 - height as i32).max(0);
    ((to_x, to_y) != (x, y)).then_some((to_x, to_y))
}

/// The pixels a window of `logical` size (in the desktop's pixels) is
/// drawn in at `scale` (desktop-k232-1): `scale` times each side - or,
/// if that is past `size_max` (the window protocol's SIZE_MAX), the
/// biggest scale below it that fits, down to 1. The scale and the size.
pub fn buffer_for(logical: (u32, u32), scale: u32, size_max: u32) -> (u32, (u32, u32)) {
    let mut s = scale.clamp(1, MAX);
    while s > 1 && (logical.0 * s > size_max || logical.1 * s > size_max) {
        s -= 1;
    }
    (s, (logical.0 * s, logical.1 * s))
}

/// A window's size in the desktop's pixels when its program draws
/// `buffer` pixels at `scale` (desktop-k232-1): each side divided, at
/// least 1. A side that is not a whole number of squares loses its last
/// pixels: the program drew more than the window shows.
pub fn logical_of(buffer: (u32, u32), scale: u32) -> (u32, u32) {
    let s = scale.max(1);
    ((buffer.0 / s).max(1), (buffer.1 / s).max(1))
}

/// The GPU's driver to the display, on the channel it answers Hello on
/// (desktop-k232-1, idl/gpu.idl's Outputs): which outputs have a monitor
/// now, their sizes and (desktop-k232-2) their size in mm - sent when
/// virtio-gpu says its display changed (hot-plug). The message's first
/// byte; the cursor plane's answer is one byte, 0 or 1.
pub const OUTPUTS: u8 = 2;
/// The same, sent once after the answer to Hello (desktop-k232-2): what
/// each output's monitor is now, for the size of each in mm - the
/// display lays nothing out again by it (an output it turned on itself,
/// with Ctrl+Alt+P, QEMU still says has no monitor).
pub const OUTPUTS_NOW: u8 = 3;
/// The most outputs told (virtio-gpu's VIRTIO_GPU_MAX_SCANOUTS).
pub const OUTPUTS_MAX: usize = 16;
/// Each output's bytes in the message: 1 or 0, the width and height
/// (u32s), the width and height in mm (u16s, 0 x 0 for none).
pub const OUTPUT_SIZE: usize = 13;

/// One output as the GPU's driver tells it (desktop-k232-1, -2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Output {
    /// Whether a monitor is on it.
    pub on: bool,
    pub width: u32,
    pub height: u32,
    /// Its monitor's size in mm from its EDID (`edid::Edid::size_mm`),
    /// (0, 0) if none: no EDID, or none that says.
    pub mm: (u16, u16),
}

impl Output {
    /// What the display knows of its monitor's size in the world.
    pub fn physical(&self) -> Physical {
        match self.mm {
            (0, _) | (_, 0) => Physical::NoSize,
            (w, h) => Physical::Mm(u32::from(w), u32::from(h)),
        }
    }
}

/// The Outputs message for `outputs` (`kind` OUTPUTS or OUTPUTS_NOW),
/// a count, then OUTPUT_SIZE bytes each. Its length; at most
/// OUTPUTS_MAX of them.
pub fn outputs_to_bytes(kind: u8, outputs: &[Output], out: &mut [u8; 2 + OUTPUT_SIZE * OUTPUTS_MAX]) -> usize {
    let count = outputs.len().min(OUTPUTS_MAX);
    out[0] = kind;
    out[1] = count as u8;
    for (n, o) in outputs[..count].iter().enumerate() {
        let at = 2 + OUTPUT_SIZE * n;
        out[at] = u8::from(o.on);
        out[at + 1..at + 5].copy_from_slice(&o.width.to_le_bytes());
        out[at + 5..at + 9].copy_from_slice(&o.height.to_le_bytes());
        out[at + 9..at + 11].copy_from_slice(&o.mm.0.to_le_bytes());
        out[at + 11..at + 13].copy_from_slice(&o.mm.1.to_le_bytes());
    }
    2 + OUTPUT_SIZE * count
}

/// The kind (OUTPUTS or OUTPUTS_NOW) and the outputs an Outputs message
/// says; None if it is not one - another kind, its length not its
/// count's, an enabled flag not 0 or 1, more than OUTPUTS_MAX, or none.
pub fn outputs_from_bytes(bytes: &[u8]) -> Option<(u8, Vec<Output>)> {
    let (&[kind, count], rest) = bytes.split_first_chunk::<2>()?;
    let count = usize::from(count);
    if !matches!(kind, OUTPUTS | OUTPUTS_NOW) || count == 0 || count > OUTPUTS_MAX || rest.len() != OUTPUT_SIZE * count {
        return None;
    }
    let outputs = rest
        .chunks_exact(OUTPUT_SIZE)
        .map(|one| {
            let field = |at: usize| u32::from_le_bytes([one[at], one[at + 1], one[at + 2], one[at + 3]]);
            let half = |at: usize| u16::from_le_bytes([one[at], one[at + 1]]);
            (one[0] <= 1).then(|| Output { on: one[0] == 1, width: field(1), height: field(5), mm: (half(9), half(11)) })
        })
        .collect::<Option<Vec<Output>>>()?;
    Some((kind, outputs))
}

/// What of `rect` no rectangle of `covers` lies over (desktop-k232-1):
/// the parts of a sharp window the display may copy straight to the
/// screen, those under another window, a menu or a notice left to the
/// enlarged composition. In `out`, at most `max`; false (and `out` as
/// far as it got) if more pieces would be needed - the caller then
/// draws that window enlarged, as before, rather than a wrong picture.
pub fn uncovered(rect: Rect, covers: &[Rect], max: usize, out: &mut Vec<Rect>) -> bool {
    out.clear();
    if rect.is_empty() {
        return true;
    }
    out.push(rect);
    for cover in covers.iter().filter(|c| !c.is_empty()) {
        let mut n = 0;
        while n < out.len() {
            let piece = out[n];
            let over = piece.clip(cover);
            if over.is_empty() {
                n += 1;
                continue;
            }
            out.swap_remove(n);
            // Up to four bands round what lies over it: above, below,
            // then left and right of it in its rows.
            let (top, bottom) = (piece.y, piece.y + piece.height as i32);
            let (over_bottom, over_right) = (over.y + over.height as i32, over.x + over.width as i32);
            let bands = [
                Rect::new(piece.x, top, piece.width, (over.y - top) as u32),
                Rect::new(piece.x, over_bottom, piece.width, (bottom - over_bottom) as u32),
                Rect::new(piece.x, over.y, (over.x - piece.x) as u32, over.height),
                Rect::new(over_right, over.y, (piece.x + piece.width as i32 - over_right) as u32, over.height),
            ];
            for band in bands.into_iter().filter(|b| !b.is_empty()) {
                if out.len() == max {
                    return false;
                }
                out.push(band);
            }
            // The bands are pushed at the end, where this cover has not
            // looked yet - each is outside it, so they are skipped.
        }
    }
    true
}

/// A window drawn at `scale` shrunk to the desktop's pixels
/// (desktop-k232-1): what the composition, in the desktop's pixels,
/// shows of it where it cannot be copied sharp (under another window,
/// on a monitor of another scale, in the magnifier). Each pixel of
/// `rect` (in `to`'s pixels, `to` `to_stride` wide) the mean of its
/// `scale` x `scale` square of `from` (`from_stride` wide), each byte
/// of the pixel on its own - so any 8-bit-a-channel format. Pixels of
/// `rect` whose square is not all in `from` (`from_rows` rows) are left.
pub fn shrink(from: &[u32], from_stride: usize, from_rows: usize, scale: u32, to: &mut [u32], to_stride: usize, rect: (u32, u32, u32, u32)) {
    let s = scale.max(1) as usize;
    let (x0, y0, w, h) = (rect.0 as usize, rect.1 as usize, rect.2 as usize, rect.3 as usize);
    let count = (s * s) as u32;
    for y in y0..y0 + h {
        if (y + 1) * s > from_rows {
            break;
        }
        for x in x0..x0 + w {
            if (x + 1) * s > from_stride {
                break;
            }
            let mut sums = [0u32; 4];
            for row in from[y * s * from_stride..].chunks(from_stride).take(s) {
                for &pixel in &row[x * s..x * s + s] {
                    for (lane, sum) in sums.iter_mut().enumerate() {
                        *sum += (pixel >> (8 * lane)) & 0xFF;
                    }
                }
            }
            // Rounded to the nearest: a square of one colour stays it.
            let mean = sums.iter().enumerate().fold(0u32, |mean, (lane, sum)| mean | ((sum + count / 2) / count) << (8 * lane));
            if let Some(out) = to.get_mut(y * to_stride + x) {
                *out = mean;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_monitor_is_the_whole_screen_as_before() {
        let layout = Layout::single(1024, 768);
        assert_eq!(layout.desktop(), (1024, 768));
        assert_eq!(layout.to_screen(10, 20), (10, 20, 1));
        let fine = Layout::single(2560, 1600);
        assert_eq!(fine.desktop(), desktop(2560, 1600));
        assert_eq!(fine.to_screen(10, 20), (20, 40, 2));
    }

    #[test]
    fn two_monitors_side_by_side_each_with_its_own_scale() {
        // A doubled 2560x1600 panel at the left, a 1920x1080 monitor at
        // its right, one framebuffer 4480 wide.
        let layout = Layout::new(&[(0, 0, 2560, 1600), (2560, 0, 1920, 1080)]).unwrap();
        let [left, right] = [layout.monitors()[0], layout.monitors()[1]];
        assert_eq!((left.scale, right.scale), (2, 1));
        assert_eq!((left.desk_x, right.desk_x), (0, 1280));
        assert_eq!(layout.desktop(), (1280 + 1920, 800.max(1080)));
        // A point on each: its square starts where its monitor shows it.
        assert_eq!(layout.to_screen(100, 50), (200, 100, 2));
        assert_eq!(layout.to_screen(1280, 50), (2560, 50, 1));
        assert_eq!(layout.to_screen(1279, 0), (2558, 0, 2), "the left one's last column");
        // Past the edges: the nearest monitor.
        assert_eq!(layout.at(-5).desk_x, 0);
        assert_eq!(layout.at(99_999).desk_x, 1280);
    }

    #[test]
    fn a_rectangle_across_the_seam_is_cut_in_two() {
        let layout = Layout::new(&[(0, 0, 1024, 768), (1024, 0, 1024, 768)]).unwrap();
        let parts: Vec<_> = layout.parts((1000, 10, 50, 20)).map(|(m, part)| (m.desk_x, part)).collect();
        assert_eq!(parts, [(0, (1000, 10, 24, 20)), (1024, (1024, 10, 26, 20))]);
        // Below a shorter monitor: nothing of it there.
        let uneven = Layout::new(&[(0, 0, 800, 600), (800, 0, 1024, 768)]).unwrap();
        let parts: Vec<_> = uneven.parts((0, 650, 1824, 10)).map(|(m, part)| (m.desk_x, part)).collect();
        assert_eq!(parts, [(800, (800, 650, 1024, 10))]);
    }

    #[test]
    fn the_layout_travels_as_bytes() {
        let screens = [(0, 0, 1024, 768), (1024, 0, 1280, 800)];
        let mut bytes = [0u8; 1 + 16 * MONITORS_MAX];
        let n = Layout::to_bytes(&screens, &mut bytes);
        assert_eq!(n, 33);
        let layout = Layout::from_bytes(&bytes[..n]).unwrap();
        assert_eq!(layout, Layout::new(&screens).unwrap());
        assert_eq!(Layout::from_bytes(&bytes[..n - 1]), None, "cut short");
        assert_eq!(Layout::from_bytes(&[0]), None, "no monitor");
        assert_eq!(Layout::new(&[(0, 0, 0, 768)]), None, "only an empty one");
    }

    // desktop-k232-1's.

    /// A doubled 2560x1440 monitor (desktop 1280x720) beside a 1024x768
    /// one at 1: screen-test's two monitors.
    fn two() -> Layout {
        Layout::new(&[(0, 0, 2560, 1440), (2560, 0, 1024, 768)]).unwrap()
    }

    #[test]
    fn a_scale_chosen_by_hand_per_output() {
        let mut chosen = [AUTOMATIC; MONITORS_MAX];
        chosen[0] = 1;
        let layout = Layout::with_scales(&[(0, 0, 2560, 1440), (2560, 0, 1024, 768)], &chosen).unwrap();
        assert_eq!((layout.monitors()[0].scale, layout.monitors()[1].scale), (1, 1));
        assert_eq!(layout.desktop(), (2560 + 1024, 1440), "the first's part as wide as its pixels");
        assert_eq!(layout.monitors()[1].desk_x, 2560);
        // The second doubled by hand; out of range is automatic.
        chosen = [AUTOMATIC, 2, 0, 0];
        let layout = two().rescaled(&chosen).unwrap();
        assert_eq!((layout.monitors()[0].scale, layout.monitors()[1].scale), (2, 2));
        assert_eq!(layout.desktop(), (1280 + 512, 720));
        assert_eq!(two().rescaled(&[9, 0, 0, 0]), Some(two()));
        assert_eq!(two().rescaled(&[AUTOMATIC; MONITORS_MAX]), Some(two()));
        // Outputs keep their numbers past an empty one.
        let gap = Layout::new(&[(0, 0, 0, 0), (0, 0, 800, 600)]).unwrap();
        assert_eq!(gap.monitors()[0].output, 1);
        assert_eq!(gap.output(1).map(|m| m.width), Some(800));
        assert!(gap.output(0).is_none());
    }

    #[test]
    fn a_window_takes_the_scale_of_the_monitor_holding_most_of_it() {
        let layout = two();
        // Wholly on the doubled monitor, wholly on the other.
        assert_eq!(layout.window_scale((100, 100, 300, 200), 1), 2);
        assert_eq!(layout.window_scale((1400, 100, 300, 200), 2), 1);
        // Across the seam at 1280: past half, but not past SWITCH_SHARE,
        // keeps what it had - either way.
        let half_over = (1280 - 140, 100, 300, 200); // 160 of 300 on the second: 53 %
        assert_eq!(layout.window_scale(half_over, 2), 2);
        assert_eq!(layout.window_scale((1280 - 160, 100, 300, 200), 1), 1);
        // Past the share: the other's.
        let most_over = (1280 - 100, 100, 300, 200); // 200 of 300: 66 %
        assert_eq!(layout.window_scale(most_over, 2), 1);
        assert_eq!(layout.window_scale((1280 - 200, 100, 300, 200), 1), 2);
        // Exactly the share switches.
        assert_eq!(layout.window_scale((1280 - 120, 100, 300, 200), 2), 1);
        // A scale no monitor has (its monitor removed): the most's.
        assert_eq!(layout.window_scale((1280 - 140, 100, 300, 200), 3), 1);
        // Exactly half on each, and its own scale on neither: the lower.
        assert_eq!(layout.window_scale((1280 - 150, 100, 300, 200), 3), 1);
        // Below the shorter (doubled: 720 rows) monitor only the
        // second's part counts - however little of the window it is.
        assert_eq!(layout.window_scale((1000, 730, 300, 30), 2), 1);
        // Off everything: the nearest's.
        assert_eq!(layout.window_scale((-900, 50, 100, 100), 1), 2);
        assert_eq!(layout.window_scale((9000, 50, 100, 100), 2), 1);
    }

    #[test]
    fn new_windows_open_on_the_pointers_monitor() {
        let layout = two();
        // Pointer on the second: the cascade's corner moved onto it.
        assert_eq!(layout.place(1500, (300, 200), 30, (200, 150), 32, 0), (1280 + 200, 150));
        assert_eq!(layout.place(1500, (300, 200), 30, (200, 150), 32, 1), (1280 + 232, 182));
        // The eighth wraps round, as the desktop's cascade does.
        assert_eq!(layout.place(1500, (300, 200), 30, (200, 150), 32, 8), (1280 + 200, 150));
        // Pointer on the first: as the desktop's own cascade.
        assert_eq!(layout.place(10, (300, 200), 30, (200, 150), 32, 0), (200, 150));
        // Too big for the step: pushed back onto its monitor.
        assert_eq!(layout.place(1500, (900, 700), 30, (200, 150), 32, 3), (1280 + 1024 - 900, 768 - 700));
        // Bigger than the monitor: its left edge, below the panel.
        assert_eq!(layout.place(1500, (2000, 900), 30, (200, 150), 32, 0), (1280, 30));
    }

    #[test]
    fn a_removed_monitors_windows_go_to_the_one_left() {
        let old = two();
        let one = Layout::new(&[(0, 0, 2560, 1440)]).unwrap();
        // On the second (1024x768 at desk 1280): at (1280+362, 284) with
        // 724 of room across, 568 down; on the first (1280x720) the same
        // shares of 980 and 520 - half way across, half way down.
        assert_eq!(rehome((1280 + 362, 284, 300, 200), &old, &one), Some((490, 260)));
        // Its size is kept: not this function's to change.
        // One mostly on the first stays put.
        assert_eq!(rehome((100, 100, 300, 200), &old, &one), None);
        // Across the seam, mostly on the second: moved.
        assert!(rehome((1280 - 50, 100, 300, 200), &old, &one).is_some());
        // Bigger than what is left: its corner at the monitor's.
        assert_eq!(rehome((1280 + 10, 10, 1400, 760), &old, &one), Some((0, 0)));
        // An output that stays but moves on the desktop (the first's
        // scale changed by hand): its windows move with it.
        let wider = old.rescaled(&[1, 0, 0, 0]).unwrap();
        assert_eq!(rehome((1280 + 10, 50, 300, 200), &old, &wider), Some((2560 + 10, 50)));
        assert_eq!(rehome((10, 50, 300, 200), &old, &wider), None);
        // An output added: nothing moves.
        assert_eq!(rehome((300, 300, 300, 200), &one, &old), None);
        // Moved with its output, it is kept inside it: one hanging past
        // the second's right edge (2304) comes in to its new one (3584).
        assert_eq!(rehome((2200, 50, 300, 200), &old, &wider), Some((3584 - 300, 50)));
        // The middle of three removed: onto the first, not the last.
        let three = Layout::new(&[(0, 0, 2560, 1440), (2560, 0, 1024, 768), (3584, 0, 1024, 768)]).unwrap();
        let ends = Layout::new(&[(0, 0, 2560, 1440), (0, 0, 0, 0), (3584, 0, 1024, 768)]).unwrap();
        let (x, _) = rehome((1280 + 100, 100, 300, 200), &three, &ends).unwrap();
        assert!((0..1280 - 300).contains(&x), "onto the first: {x}");
        // The last stays the last: moved left with it.
        assert_eq!(rehome((2304 + 100, 100, 300, 200), &three, &ends), Some((1280 + 100, 100)));
    }

    #[test]
    fn a_windows_pixels_at_its_scale() {
        assert_eq!(buffer_for((400, 300), 2, 2048), (2, (800, 600)));
        assert_eq!(buffer_for((400, 300), 1, 2048), (1, (400, 300)));
        assert_eq!(buffer_for((400, 300), 0, 2048), (1, (400, 300)), "never below 1");
        // Past SIZE_MAX doubled: tripled is not tried, doubled is not
        // either - it stays at 1, enlarged as before.
        assert_eq!(buffer_for((1100, 300), 2, 2048), (1, (1100, 300)));
        assert_eq!(buffer_for((800, 300), 3, 2048), (2, (1600, 600)));
        assert_eq!(logical_of((800, 600), 2), (400, 300));
        assert_eq!(logical_of((801, 601), 2), (400, 300), "a last odd pixel not shown");
        assert_eq!(logical_of((1, 1), 3), (1, 1));
        assert_eq!(logical_of((640, 480), 0), (640, 480));
    }

    #[test]
    fn what_lies_over_a_window_is_cut_out() {
        let mut out = Vec::new();
        let r = Rect::new(0, 0, 100, 100);
        assert!(uncovered(r, &[], 8, &mut out));
        assert_eq!(out, [r]);
        // A window over its middle: four bands, covering the rest exactly.
        assert!(uncovered(r, &[Rect::new(40, 30, 20, 10)], 8, &mut out));
        let area: u32 = out.iter().map(|p| p.width * p.height).sum();
        assert_eq!(area, 100 * 100 - 20 * 10);
        for p in &out {
            assert!(p.clip(&Rect::new(40, 30, 20, 10)).is_empty(), "{p:?} under the cover");
            assert_eq!(p.clip(&r), *p, "{p:?} outside");
        }
        for (i, a) in out.iter().enumerate() {
            for b in &out[i + 1..] {
                assert!(a.clip(b).is_empty(), "{a:?} and {b:?} overlap");
            }
        }
        // Covered whole: nothing; covers outside: all of it.
        assert!(uncovered(r, &[Rect::new(-5, -5, 200, 200)], 8, &mut out));
        assert!(out.is_empty());
        assert!(uncovered(r, &[Rect::new(100, 0, 10, 10), Rect::new(0, 0, 0, 50)], 8, &mut out));
        assert_eq!(out, [r]);
        // Many covers: every pixel checked, against a count of each.
        let covers = [Rect::new(10, 10, 30, 30), Rect::new(30, 20, 50, 10), Rect::new(0, 90, 100, 10), Rect::new(70, 0, 5, 100)];
        assert!(uncovered(r, &covers, 64, &mut out));
        for y in 0..100 {
            for x in 0..100 {
                let covered = covers.iter().any(|c| c.contains(x, y));
                let pieces = out.iter().filter(|p| p.contains(x, y)).count();
                assert_eq!(pieces, usize::from(!covered), "({x}, {y})");
            }
        }
        // Past the most pieces: refused.
        assert!(!uncovered(r, &covers, 3, &mut out));
        assert!(uncovered(Rect::new(0, 0, 0, 0), &covers, 1, &mut out) && out.is_empty());
    }

    #[test]
    fn a_doubled_window_shrinks_to_the_mean_of_each_square() {
        // 4x2 doubled pixels: 2x1 in the desktop's.
        let from = [
            0x00_10_20_30, 0x00_30_40_50, 0xFF_FF_FF_FF, 0xFF_FF_FF_FF, //
            0x00_10_20_30, 0x00_30_40_50, 0xFF_FF_FF_FF, 0xFF_FF_FF_F9,
        ];
        let mut to = [0u32; 2];
        shrink(&from, 4, 2, 2, &mut to, 2, (0, 0, 2, 1));
        assert_eq!(to, [0x00_20_30_40, 0xFF_FF_FF_FE]);
        // A part only: the other pixel left; at scale 1 a copy.
        let mut to = [7u32; 2];
        shrink(&from, 4, 2, 2, &mut to, 2, (1, 0, 1, 1));
        assert_eq!(to, [7, 0xFF_FF_FF_FE]);
        let mut same = [0u32; 8];
        shrink(&from, 4, 2, 1, &mut same, 4, (0, 0, 4, 2));
        assert_eq!(same, from);
        // A square past the pixels there are: left alone, nothing read.
        let mut to = [7u32; 4];
        shrink(&from, 4, 2, 2, &mut to, 2, (0, 0, 2, 2));
        assert_eq!(to[2..], [7, 7]);
        // Tripled, one colour: that colour exactly.
        let from = [0x0A_0B_0C_0Du32; 9];
        let mut to = [0u32; 1];
        shrink(&from, 3, 3, 3, &mut to, 1, (0, 0, 1, 1));
        assert_eq!(to, [0x0A_0B_0C_0D]);
    }

    #[test]
    fn the_drivers_outputs_travel_as_bytes() {
        let mut out = [0u8; 2 + OUTPUT_SIZE * OUTPUTS_MAX];
        let on = |width, height, mm| Output { on: true, width, height, mm };
        let outputs = [on(2560, 1440, (294, 165)), Output::default(), on(1024, 768, (0, 0))];
        let n = outputs_to_bytes(OUTPUTS, &outputs, &mut out);
        assert_eq!(n, 2 + 3 * 13);
        assert_eq!(outputs_from_bytes(&out[..n]), Some((OUTPUTS, outputs.to_vec())));
        let n = outputs_to_bytes(OUTPUTS_NOW, &outputs, &mut out);
        assert_eq!(outputs_from_bytes(&out[..n]), Some((OUTPUTS_NOW, outputs.to_vec())));
        assert_eq!(outputs_from_bytes(&out[..n - 1]), None, "cut short");
        assert_eq!(outputs_from_bytes(&[OUTPUTS, 0]), None, "none");
        assert_eq!(outputs_from_bytes(&[1]), None, "the plane's answer");
        let mut bad = out;
        bad[2] = 2;
        assert_eq!(outputs_from_bytes(&bad[..n]), None, "enabled neither 1 nor 0");
        bad = out;
        bad[0] = 4;
        assert_eq!(outputs_from_bytes(&bad[..n]), None, "not an Outputs");
        // Each field in its place: the mm are the last four bytes.
        assert_eq!(&out[2 + 9..2 + 13], &[38, 1, 165, 0]);
        assert_eq!((outputs[0].physical(), outputs[2].physical()), (Physical::Mm(294, 165), Physical::NoSize));
        assert_eq!(on(1, 1, (5, 0)).physical(), Physical::NoSize);
        // More than there can be: cut to the most.
        let many = [on(1, 1, (1, 1)); OUTPUTS_MAX + 3];
        let n = outputs_to_bytes(OUTPUTS, &many, &mut out);
        assert_eq!(outputs_from_bytes(&out[..n]).map(|o| o.1.len()), Some(OUTPUTS_MAX));
    }

    // desktop-k232-2's: a monitor's scale from its dpi.

    /// A monitor's EDID 1.4 base block as its maker's numbers make it:
    /// its name, its size in the base block (cm) and in its preferred
    /// timing (mm), and that timing's pixels (a CVT reduced-blanking
    /// timing's blanks, 160 and 30 lines, at a clock that fits 16 bits).
    fn edid_of(name: &str, cm: (u8, u8), pixels: (u32, u32), mm: (u32, u32)) -> edid::Edid {
        let mut b = [0u8; 128];
        b[..8].copy_from_slice(&edid::HEADER);
        (b[18], b[19], b[20], b[21], b[22], b[24]) = (1, 4, 0xA5, cm.0, cm.1, 0x06);
        let d = &mut b[54..72];
        d[..2].copy_from_slice(&50_000u16.to_le_bytes());
        let (w, h, hb, vb) = (pixels.0, pixels.1, 160u32, 30u32);
        (d[2], d[3], d[4]) = (w as u8, hb as u8, ((w >> 8) << 4 | hb >> 8) as u8);
        (d[5], d[6], d[7]) = (h as u8, vb as u8, ((h >> 8) << 4 | vb >> 8) as u8);
        (d[12], d[13], d[14]) = (mm.0 as u8, mm.1 as u8, ((mm.0 >> 8) << 4 | mm.1 >> 8) as u8);
        d[17] = 0x18;
        b[75] = 0xFC;
        for (k, c) in name.bytes().chain(core::iter::once(b'\n')).take(13).enumerate() {
            b[77 + k] = c;
        }
        let sum = b.iter().fold(0u8, |s, &x| s.wrapping_add(x));
        b[127] = 0u8.wrapping_sub(sum);
        edid::Edid::parse(&b).unwrap()
    }

    /// The scale a monitor of `edid` gets on its own mode, as the
    /// display gets it: the driver's size_mm, told as Output's mm.
    fn scale_of(edid: &edid::Edid) -> (Option<u32>, u32) {
        let t = edid.preferred().unwrap();
        let mm = edid.size_mm().map_or((0, 0), |(w, h)| (w as u16, h as u16));
        let physical = Output { on: true, width: t.h_active, height: t.v_active, mm }.physical();
        let dpi = match physical {
            Physical::Mm(w, h) => dpi(t.h_active, t.v_active, (w, h)),
            _ => None,
        };
        (dpi, auto_scale(t.h_active, t.v_active, physical))
    }

    #[test]
    fn real_monitors_scaled_by_their_dpi() {
        // (what, its EDID's numbers, its dpi, its scale): the makers'
        // published sizes (the panel's active area), in cm as their
        // base blocks round them.
        let monitors = [
            ("27-inch 2560x1440 (Dell U2719D)", edid_of("DELL U2719D", (60, 34), (2560, 1440), (597, 336)), Some(109), 1),
            ("27-inch 4K (LG 27UL850)", edid_of("LG HDR 4K", (60, 34), (3840, 2160), (597, 336)), Some(163), 1),
            ("14-inch 4K laptop panel", edid_of("LQ140D1", (31, 17), (3840, 2160), (309, 174)), Some(315), 3),
            ("24-inch 1080p (Dell P2419H)", edid_of("DELL P2419H", (53, 30), (1920, 1080), (527, 296)), Some(93), 1),
            ("projector, no size (Epson)", edid_of("EPSON PJ", (0, 0), (1920, 1080), (0, 0)), None, 1),
            // More, for the steps between.
            ("24-inch 4K (Dell P2415Q)", edid_of("DELL P2415Q", (53, 30), (3840, 2160), (527, 296)), Some(185), 2),
            ("13.3-inch 2560x1600 laptop", edid_of("Color LCD", (29, 18), (2560, 1600), (286, 179)), Some(227), 2),
            ("15.6-inch 4K laptop panel", edid_of("LP156UD1", (34, 19), (3840, 2160), (344, 194)), Some(283), 2),
            ("10.1-inch 1920x1200 tablet: 960x600 is too small", edid_of("TABLET", (22, 14), (1920, 1200), (217, 136)), Some(224), 1),
            ("13.3-inch 1920x1080 laptop", edid_of("B133HAN", (29, 17), (1920, 1080), (294, 165)), Some(166), 1),
            ("projector with a timing's size: still none", edid_of("PJ", (0, 0), (1920, 1080), (1600, 900)), None, 1),
            ("timing in cm, not mm: the base block's", edid_of("ODD", (60, 34), (2560, 1440), (60, 34)), Some(108), 1),
        ];
        for (what, edid, want_dpi, want_scale) in monitors {
            assert_eq!(scale_of(&edid), (want_dpi, want_scale), "{what}");
        }
    }

    #[test]
    fn qemus_monitors_as_the_boots_give_them() {
        // QEMU's EDID with no size given: 100 dpi, so 2560x1440 is 1.
        let qemu = Output { on: true, width: 2560, height: 1440, mm: (650, 365) };
        assert_eq!(dpi(2560, 1440, (650, 365)), Some(100));
        assert_eq!(auto_scale(2560, 1440, qemu.physical()), 1);
        // Given a 13.3-inch panel's (monitors-test.sh, `-display dbus`'s
        // SetUIInfo): 221 dpi, doubled.
        assert_eq!(dpi(2560, 1440, (294, 165)), Some(221));
        assert_eq!(auto_scale(2560, 1440, Physical::Mm(294, 165)), 2);
    }

    #[test]
    fn the_steps_are_at_170_and_300_dpi() {
        // 3400x1700 at 508x254 mm: 170 exactly, across and down.
        assert_eq!(dpi(3400, 1700, (508, 254)), Some(170));
        assert_eq!(auto_scale(3400, 1700, Physical::Mm(508, 254)), 2);
        assert_eq!(dpi(3400, 1700, (511, 256)), Some(169));
        assert_eq!(auto_scale(3400, 1700, Physical::Mm(511, 256)), 1);
        // 3200x1800 at 271x152 mm: 300 (299.9 and 300.8).
        assert_eq!(dpi(3200, 1800, (271, 152)), Some(300));
        assert_eq!(auto_scale(3200, 1800, Physical::Mm(271, 152)), 3);
        assert_eq!(dpi(3200, 1800, (272, 153)), Some(299));
        assert_eq!(auto_scale(3200, 1800, Physical::Mm(272, 153)), 2);
        // Tripled only while a third is at least DESK_LEAST: 3072x1800
        // is 1024x600, 3071 wide is not - doubled.
        assert_eq!(auto_scale(3072, 1800, Physical::Mm(200, 117)), 3);
        assert_eq!(auto_scale(3071, 1800, Physical::Mm(200, 117)), 2);
        assert_eq!(auto_scale(2048, 1200, Physical::Mm(100, 59)), 2);
        assert_eq!(auto_scale(2048, 1199, Physical::Mm(100, 59)), 1);
    }

    #[test]
    fn a_size_that_does_not_fit_the_pixels_is_no_size() {
        // An aspect ratio where the mm should be: thousands of dpi.
        assert_eq!(dpi(1920, 1080, (16, 9)), None);
        assert_eq!(auto_scale(1920, 1080, Physical::Mm(16, 9)), 1);
        assert_eq!(auto_scale(3840, 2160, Physical::Mm(10, 10)), 1, "1 x 1 cm: no screen, and no aspect either");
        // DPI_MOST is the most: 600 taken, 602 not.
        assert_eq!(dpi(3000, 1500, (128, 63)), Some(600));
        assert_eq!(dpi(3000, 1500, (127, 63)), None, "600.0 and 604.8: 602");
        assert_eq!(dpi(3000, 1500, (122, 66)), None, "601");
        // A 16:9 screen's size on a 4:3 mode (one that does not fill
        // it), or a 4:3 size on a 16:9 mode: no size - 1, not a guess.
        assert_eq!(dpi(2048, 1536, (597, 336)), None);
        assert_eq!(auto_scale(2048, 1536, Physical::Mm(597, 336)), 1);
        assert_eq!(dpi(3840, 2160, (400, 300)), None);
        // A quarter off is the most taken: 16:9 pixels, 16:12 mm (1.33)
        // is 33 % off; 16:10.5 (1.524) is 16.7 % off, taken.
        assert_eq!(dpi(3840, 2160, (320, 240)), None);
        assert!(dpi(3840, 2160, (320, 210)).is_some());
        assert!(dpi(1250, 1000, (100, 100)).is_some(), "25 % off: taken");
        assert_eq!(dpi(1251, 1000, (100, 100)), None, "just past a quarter");
        // A panel's size for its own way up, shown on its side.
        assert_eq!(dpi(1440, 2560, (294, 165)), Some(221));
        // No side: none; nothing known: the size rule, as before.
        assert_eq!(dpi(2560, 1440, (0, 165)), None);
        assert_eq!(auto_scale(2560, 1440, Physical::NoSize), 1);
        assert_eq!(auto_scale(2560, 1440, Physical::Unknown), 2);
        assert_eq!(auto_scale(1920, 1080, Physical::Unknown), 1);
    }

    #[test]
    fn the_layout_keeps_each_monitors_size_and_a_hand_still_wins() {
        let screens = [(0, 0, 2560, 1440), (2560, 0, 2560, 1440)];
        let mut physical = [Physical::Unknown; MONITORS_MAX];
        // Unknown: the size rule doubles both, as before.
        let layout = Layout::with_physical(&screens, &[AUTOMATIC; MONITORS_MAX], &physical).unwrap();
        assert_eq!(layout, Layout::new(&screens).unwrap());
        // Told: QEMU's 100 dpi on the first, a 13.3-inch panel's on the second.
        physical[0] = Physical::Mm(650, 365);
        physical[1] = Physical::Mm(294, 165);
        let told = layout.measured(&[AUTOMATIC; MONITORS_MAX], &physical).unwrap();
        assert_eq!((told.monitors()[0].scale, told.monitors()[1].scale), (1, 2));
        assert_eq!(told.desktop(), (2560 + 1280, 1440));
        assert_eq!(told.monitors()[1].physical, Physical::Mm(294, 165));
        // Chosen again by hand: the sizes kept, the hand wins on its output only.
        let mut chosen = [AUTOMATIC; MONITORS_MAX];
        chosen[0] = 2;
        let by_hand = told.rescaled(&chosen).unwrap();
        assert_eq!((by_hand.monitors()[0].scale, by_hand.monitors()[1].scale), (2, 2));
        chosen = [AUTOMATIC, 1, 0, 0];
        let by_hand = told.rescaled(&chosen).unwrap();
        assert_eq!((by_hand.monitors()[0].scale, by_hand.monitors()[1].scale), (1, 1));
        // Every scale there is may be chosen: 3 on the first.
        chosen = [3, AUTOMATIC, 0, 0];
        assert_eq!(told.rescaled(&chosen).unwrap().monitors()[0].scale, 3);
        // Automatic again: the dpi's.
        assert_eq!(by_hand.rescaled(&[AUTOMATIC; MONITORS_MAX]), Some(told));
        // No size on the second: 1.
        physical[1] = Physical::NoSize;
        assert_eq!(told.measured(&[AUTOMATIC; MONITORS_MAX], &physical).unwrap().monitors()[1].scale, 1);
    }

    #[test]
    fn ordinary_screens_are_not_scaled() {
        for (width, height) in [(640, 480), (1024, 768), (1280, 800), (1920, 1080), (2559, 1440), (2560, 1439)] {
            assert_eq!(scale(width, height), 1, "{width}x{height}");
            assert_eq!(desktop(width, height), (width, height));
        }
    }

    #[test]
    fn fine_screens_are_scaled_by_a_whole_number() {
        assert_eq!(scale(2560, 1440), 2);
        assert_eq!(desktop(2560, 1600), (1280, 800));
        assert_eq!(desktop(3840, 2160), (1920, 1080), "4K, doubled");
        assert_eq!(desktop(5120, 2880), (2560, 1440), "5K, doubled");
        assert_eq!(desktop(7680, 4320), (2560, 1440), "8K, tripled");
        assert_eq!(scale(u32::MAX, u32::MAX), MAX);
        // An odd size: the last pixel or two shown as the desktop's edge.
        assert_eq!(desktop(2561, 1441), (1280, 720));
    }
}
