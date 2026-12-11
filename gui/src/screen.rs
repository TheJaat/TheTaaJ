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
        let mut layout = Layout { monitors: [Monitor::default(); MONITORS_MAX], count: 0 };
        let mut desk_x = 0;
        for &(x, y, width, height) in screens.iter().filter(|s| s.2 > 0 && s.3 > 0).take(MONITORS_MAX) {
            let scale = scale(width, height);
            layout.monitors[layout.count] = Monitor { x, y, width, height, scale, desk_x };
            desk_x += width / scale;
            layout.count += 1;
        }
        (layout.count > 0).then_some(layout)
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
