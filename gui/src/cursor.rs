//! The pointer's pictures (look-2, `docs/design/look.md` §6): its
//! shapes, its themes and sizes, drawn at the size asked with smooth
//! edges - not a bitmap made bigger by whole numbers - and kept; and
//! the setting that chooses them and the icons' theme.
//!
//! Each shape is a few polygons on a 32-unit square. A sample inside
//! one is the outline's colour within the outline's width of its edge,
//! the inside's further in: so the outline never leaves the shape, and
//! the hot spot (the arrow's tip) is a drawn pixel at every size.
//! Drawn like the icons (`look::Icon::render`): 16 samples a pixel (4
//! above 40 pixels), a colour and a coverage per pixel.

use alloc::vec::Vec;

use gfx::{Format, Rect, Surface};

use crate::look::IconTheme;

/// What the pointer shows, chosen by the display (`Desktop::cursor`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    /// Everywhere else.
    Arrow,
    /// A window dragged by its title bar.
    Move,
    /// Over a window's grip, and while it is dragged by it.
    Resize,
    /// A program started from the menu or the desk, until its first
    /// window opens (or 5 s): the arrow with an hourglass.
    Busy,
}

impl Shape {
    pub const ALL: [Shape; 4] = [Shape::Arrow, Shape::Move, Shape::Resize, Shape::Busy];

    fn polygons(self) -> &'static [&'static [(f32, f32)]] {
        match self {
            Shape::Arrow => &[ARROW],
            Shape::Move => &[MOVE],
            Shape::Resize => &[RESIZE],
            Shape::Busy => &[ARROW, HOURGLASS],
        }
    }

    /// The hot spot on the 32-unit square: the tip, or the middle.
    fn hot(self) -> (f32, f32) {
        match self {
            Shape::Arrow | Shape::Busy => (1.0, 1.0),
            Shape::Move | Shape::Resize => (16.0, 16.0),
        }
    }
}

// The shapes, on the 32-unit square (y down).
const ARROW: &[(f32, f32)] = &[(1.0, 1.0), (1.0, 24.0), (6.5, 19.0), (10.0, 27.5), (13.5, 26.0), (10.0, 17.5), (17.0, 17.5)];
const MOVE: &[(f32, f32)] = &[
    (16.0, 0.5),
    (22.0, 6.5),
    (18.0, 6.5),
    (18.0, 14.0),
    (25.5, 14.0),
    (25.5, 10.0),
    (31.5, 16.0),
    (25.5, 22.0),
    (25.5, 18.0),
    (18.0, 18.0),
    (18.0, 25.5),
    (22.0, 25.5),
    (16.0, 31.5),
    (10.0, 25.5),
    (14.0, 25.5),
    (14.0, 18.0),
    (6.5, 18.0),
    (6.5, 22.0),
    (0.5, 16.0),
    (6.5, 10.0),
    (6.5, 14.0),
    (14.0, 14.0),
    (14.0, 6.5),
    (10.0, 6.5),
];
// A double arrow along the diagonal from the top left to the bottom
// right: (-14, 0) .. (14, 0), shaft 4 units, heads 12 wide and 7 long,
// turned 45 degrees about (16, 16).
const RESIZE: &[(f32, f32)] = &[(6.1, 6.1), (15.29, 6.81), (12.46, 9.64), (22.36, 19.54), (25.19, 16.71), (25.9, 25.9), (16.71, 25.19), (19.54, 22.36), (9.64, 12.46), (6.81, 15.29)];
// Below the arrow's right, clear of it.
const HOURGLASS: &[(f32, f32)] = &[(18.5, 18.5), (30.0, 18.5), (30.0, 20.5), (25.5, 25.0), (30.0, 29.5), (30.0, 31.5), (18.5, 31.5), (18.5, 29.5), (23.0, 25.0), (18.5, 20.5)];

/// How the cursor is coloured.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Theme {
    /// White inside, black outline: the arrow TheTaaJ has always had.
    #[default]
    TheTaaJ,
    /// Black inside, white outline.
    Dark,
}

impl Theme {
    pub const ALL: [Theme; 2] = [Theme::TheTaaJ, Theme::Dark];

    pub fn name(self) -> &'static str {
        match self {
            Theme::TheTaaJ => "thetaaj",
            Theme::Dark => "dark",
        }
    }

    /// A name from the list, nothing else.
    pub fn named(name: &str) -> Option<Theme> {
        Theme::ALL.into_iter().find(|theme| theme.name() == name)
    }

    /// Its number in the display's THEMES request.
    pub fn number(self) -> u8 {
        self as u8
    }

    pub fn numbered(number: u8) -> Option<Theme> {
        Theme::ALL.get(usize::from(number)).copied()
    }
}

/// What the cursor is drawn as: a theme, or high contrast's, which wins
/// over any theme chosen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Look {
    Theme(Theme),
    Contrast,
}

impl Look {
    /// The outline's colour, the inside's, and the outline's width in
    /// units at size 1 (a pixel): high contrast's twice as thick.
    fn paints(self) -> ((u8, u8, u8), (u8, u8, u8), f32) {
        const BLACK: (u8, u8, u8) = (0, 0, 0);
        const WHITE: (u8, u8, u8) = (0xFF, 0xFF, 0xFF);
        match self {
            Look::Theme(Theme::TheTaaJ) => (BLACK, WHITE, 1.0),
            Look::Theme(Theme::Dark) => (WHITE, BLACK, 1.0),
            // High contrast's yellow (`toolkit::Theme::high_contrast`).
            Look::Contrast => (BLACK, (0xFF, 0xFF, 0x00), 2.0),
        }
    }
}

/// The sizes, 1 to 4: how many desktop pixels a side the picture is.
pub const SIZES: [u32; 4] = [20, 28, 40, 56];
pub const SIZE_DEFAULT: u8 = 1;
/// The biggest picture: size 4 at a 3x monitor's scale.
pub const PICTURE_MAX: u32 = 56 * 3;
/// The biggest a GPU's cursor plane is sent (a message is 16 KiB:
/// 60 x 60 x 4 and its record fit, 64 x 64 does not); bigger cursors
/// are drawn in software.
pub const PLANE_MAX: u32 = 60;

/// How many pixels a side the picture is at `size` (1-4, else the
/// nearest) and a monitor's `scale`, or the magnifier's zoom (whole
/// numbers), PICTURE_MAX at most.
pub fn side(size: u8, scale: u32) -> u32 {
    let at = usize::from(size.clamp(1, 4)) - 1;
    (SIZES[at] * scale.max(1)).min(PICTURE_MAX)
}

/// A shape drawn `side` pixels square: each pixel's colour and how much
/// of it is covered, the hot spot in pixels.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Picture {
    pub shape: Shape,
    pub look: Look,
    pub side: u32,
    pub hot: (i32, i32),
    /// (red, green, blue, cover), straight (not premultiplied).
    pixels: Vec<(u8, u8, u8, u8)>,
}

/// Whether (x, y) is nearer than `width` to an edge of `polygon`:
/// squared distances compared, no root, and done at the first edge
/// near enough (look-2's review: a 168-pixel picture is 450k samples).
fn near_edge(polygon: &[(f32, f32)], x: f32, y: f32, width: f32) -> bool {
    let within = width * width;
    polygon.iter().enumerate().any(|(n, &(x0, y0))| {
        let (x1, y1) = polygon[(n + 1) % polygon.len()];
        let (dx, dy) = (x1 - x0, y1 - y0);
        let length = dx * dx + dy * dy;
        let t = if length <= 0.0 { 0.0 } else { (((x - x0) * dx + (y - y0) * dy) / length).clamp(0.0, 1.0) };
        let (px, py) = (x0 + t * dx - x, y0 + t * dy - y);
        px * px + py * py < within
    })
}

/// The box round the shape's polygons, in units: (left, top, right,
/// bottom). Pixels wholly outside it are not sampled.
fn bounds(polygons: &[&[(f32, f32)]]) -> (f32, f32, f32, f32) {
    let mut bounds = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for &(x, y) in polygons.iter().flat_map(|polygon| polygon.iter()) {
        bounds = (bounds.0.min(x), bounds.1.min(y), bounds.2.max(x), bounds.3.max(y));
    }
    bounds
}

/// Whether (x, y) is inside `polygon` (even-odd).
fn inside(polygon: &[(f32, f32)], x: f32, y: f32) -> bool {
    let mut within = false;
    for (n, &(x0, y0)) in polygon.iter().enumerate() {
        let (x1, y1) = polygon[(n + 1) % polygon.len()];
        if (y0 > y) != (y1 > y) && x < x0 + (y - y0) * (x1 - x0) / (y1 - y0) {
            within = !within;
        }
    }
    within
}

impl Picture {
    /// `shape` in `look`, `side` pixels square (1 to PICTURE_MAX); None
    /// if the memory is not there.
    pub fn render(shape: Shape, look: Look, side: u32) -> Option<Picture> {
        let side = side.clamp(1, PICTURE_MAX);
        let count = (side * side) as usize;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(count).ok()?;
        pixels.resize(count, (0, 0, 0, 0));
        let (outline, fill, width) = look.paints();
        // The arrow at the smallest size, in a theme: the hand-drawn
        // 12x19 arrow TheTaaJ has always had (`gfx::ARROW`), in the
        // theme's two colours - sharper than any drawn at 20 pixels, as
        // Windows' and macOS's small cursors are drawn by hand, not
        // scaled. High contrast's thicker outline is drawn. The busy
        // cursor's arrow is the same one, its hourglass drawn beside it
        // (look-2's review: going busy does not change the arrow).
        let hand = matches!(shape, Shape::Arrow | Shape::Busy) && side == SIZES[0] && look != Look::Contrast;
        if hand {
            for y in 0..side as usize {
                for x in 0..side as usize {
                    if let Some(edge) = gfx::arrow(x, y) {
                        let (r, g, b) = if edge { outline } else { fill };
                        pixels[y * side as usize + x] = (r, g, b, 255);
                    }
                }
            }
            if shape == Shape::Arrow {
                return Some(Picture { shape, look, side, hot: (0, 0), pixels });
            }
        }
        let unit = 32.0 / side as f32;
        // The outline a pixel wide at the smallest size, and as wide in
        // units - so as many pixels thicker - at the bigger ones.
        let width = width * (32.0 / SIZES[0] as f32).max(unit);
        // Drawn by hand: only what is beside the arrow sampled.
        let polygons = if hand { &shape.polygons()[1..] } else { shape.polygons() };
        let (left, top, right, bottom) = bounds(polygons);
        // Samples a pixel: 4x4 up to 40 pixels, 2x2 above - a pixel there
        // is under a unit, and 16 samples made the magnifier's 168-pixel
        // pictures ~38 ms for four shapes (look-2's review), 2x2 ~10.
        let across = if side > 40 { 2 } else { 4 };
        for y in 0..side {
            for x in 0..side {
                let (ux0, uy0) = (x as f32 * unit, y as f32 * unit);
                if ux0 + unit < left || ux0 > right || uy0 + unit < top || uy0 > bottom {
                    continue;
                }
                let (mut r, mut g, mut b, mut covered) = (0u32, 0u32, 0u32, 0u32);
                for sy in 0..across {
                    for sx in 0..across {
                        let ux = (x as f32 + (sx as f32 + 0.5) / across as f32) * unit;
                        let uy = (y as f32 + (sy as f32 + 0.5) / across as f32) * unit;
                        let Some(polygon) = polygons.iter().find(|polygon| inside(polygon, ux, uy)) else { continue };
                        let colour = if near_edge(polygon, ux, uy, width) { outline } else { fill };
                        r += u32::from(colour.0);
                        g += u32::from(colour.1);
                        b += u32::from(colour.2);
                        covered += 1;
                    }
                }
                let at = (y * side + x) as usize;
                // Beside the hand-drawn arrow only: a pixel of the arrow
                // stays the arrow's (look-2's second review: the
                // hourglass's corner cut a notch in it).
                if covered > 0 && pixels[at].3 == 0 {
                    pixels[at] = ((r / covered) as u8, (g / covered) as u8, (b / covered) as u8, (covered * 255 / (across * across)) as u8);
                }
            }
        }
        // The hot spot's pixel: the drawn one nearest the shape's point (a
        // sharp tip covers little of the pixel it is in).
        let (hx, hy) = shape.hot();
        let (hx, hy) = (hx / unit, hy / unit);
        let mut hot = ((hx as i32).min(side as i32 - 1), (hy as i32).min(side as i32 - 1));
        // (The hand-drawn arrow's tip is its first pixel.)
        let mut best = if hand { hot = (0, 0); -1.0 } else { f32::MAX };
        for (n, pixel) in pixels.iter().enumerate() {
            let (x, y) = ((n as u32 % side) as f32 + 0.5 - hx, (n as u32 / side) as f32 + 0.5 - hy);
            if pixel.3 > 0 && x * x + y * y < best {
                best = x * x + y * y;
                hot = ((n as u32 % side) as i32, (n as u32 / side) as i32);
            }
        }
        Some(Picture { shape, look, side, hot, pixels })
    }

    /// Pixel (x, y): colour and cover; None outside.
    pub fn at(&self, x: u32, y: u32) -> Option<((u8, u8, u8), u8)> {
        (x < self.side && y < self.side).then(|| {
            let (r, g, b, a) = self.pixels[(y * self.side + x) as usize];
            ((r, g, b), a)
        })
    }

    /// Each pixel as 0xAARRGGBB, straight alpha (its colour not
    /// multiplied by its cover), row after row: what `Sprite` lays
    /// on a surface, mixed by the cover, and what a GPU's cursor plane
    /// is sent (QEMU's virtio-gpu keeps it as a `QEMUCursor`, which its
    /// GTK front end makes a `GdkPixbuf` of and SDL's an ARGB surface,
    /// both straight). False if `out` is too small.
    pub fn argb(&self, out: &mut [u32]) -> bool {
        let Some(out) = out.get_mut(..self.pixels.len()) else { return false };
        for (out, &(r, g, b, a)) in out.iter_mut().zip(&self.pixels) {
            *out = u32::from(a) << 24 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b);
        }
        true
    }

    /// The bytes it holds.
    pub fn bytes(&self) -> usize {
        self.pixels.capacity() * 4
    }
}

/// The most pictures kept: the four shapes at three sides - monitors
/// of three scales, the magnifier's side taking the first's place.
pub const KEPT_MAX: usize = 12;

/// Pictures drawn once and kept: the display draws the four shapes of
/// the look and side in use when either is set (`prepare`), so a shape
/// change draws nothing.
#[derive(Default)]
pub struct Cursors {
    kept: Vec<Picture>,
}

impl Cursors {
    /// `shape` in `look` at `side`, drawn now if not kept; None if the
    /// memory is not there.
    pub fn get(&mut self, shape: Shape, look: Look, side: u32) -> Option<&Picture> {
        let side = side.clamp(1, PICTURE_MAX);
        let at = match self.kept.iter().position(|p| p.shape == shape && p.look == look && p.side == side) {
            Some(at) => at,
            None => {
                let picture = Picture::render(shape, look, side)?;
                if self.kept.len() >= KEPT_MAX {
                    // The oldest of another look or size: never one of
                    // the set being drawn (`prepare`).
                    let old = self.kept.iter().position(|p| p.look != look || p.side != side).unwrap_or(0);
                    self.kept.remove(old);
                }
                self.kept.push(picture);
                self.kept.len() - 1
            }
        };
        self.kept.get(at)
    }

    /// The four shapes of `look` at `side` drawn ahead, the others of
    /// that side dropped.
    pub fn prepare(&mut self, look: Look, side: u32) {
        let side = side.clamp(1, PICTURE_MAX);
        self.kept.retain(|p| p.side != side || p.look == look);
        for shape in Shape::ALL {
            let _ = self.get(shape, look, side);
        }
    }

    /// Only the pictures of sizes in `sides` kept (the magnifier turned
    /// off: its big ones let go, not held until memory runs low).
    pub fn keep_sides(&mut self, sides: &[u32]) {
        self.kept.retain(|p| sides.contains(&p.side));
        self.kept.shrink_to_fit();
    }

    /// Memory runs low: all but the picture shown let go.
    pub fn let_go_but(&mut self, shape: Shape, look: Look, side: u32) {
        self.kept.retain(|p| p.shape == shape && p.look == look && p.side == side);
        self.kept.shrink_to_fit();
    }

    pub fn bytes(&self) -> usize {
        self.kept.iter().map(Picture::bytes).sum()
    }

    pub fn len(&self) -> usize {
        self.kept.len()
    }

    pub fn is_empty(&self) -> bool {
        self.kept.is_empty()
    }
}

/// The pointer drawn into a surface (the software cursor): its picture,
/// straight ARGB, laid at its hot spot, mixed by its cover, with what it
/// covers saved to be put back. Its buffers asked with `try_reserve` for
/// the picture in use (at most PICTURE_MAX square, 110 KiB each), not
/// held at the largest; refused, the picture it has is kept (from its
/// start, the plain arrow at size 1).
pub struct Sprite {
    picture: Vec<u32>,
    side: u32,
    hot: (i32, i32),
    key: Option<(Shape, Look, u32)>,
    saved: Vec<u32>,
    /// What it covers, cut to the surface, where it is drawn.
    saved_rect: Rect,
    /// Where it is drawn (its hot spot), if it is.
    shown: Option<(i32, i32)>,
}

impl Default for Sprite {
    fn default() -> Sprite {
        Sprite::new()
    }
}

impl Sprite {
    /// The plain arrow (gfx's, 12x19: its tip the hot spot), until a
    /// picture is set.
    pub fn new() -> Sprite {
        let (width, height) = (gfx::POINTER_WIDTH, gfx::POINTER_HEIGHT);
        let side = width.max(height);
        let mut picture = alloc::vec![0u32; side * side];
        for y in 0..height {
            for x in 0..width {
                picture[y * side + x] = match gfx::arrow(x, y) {
                    Some(true) => 0xFF00_0000,
                    Some(false) => 0xFFFF_FFFF,
                    None => 0,
                };
            }
        }
        Sprite { picture, side: side as u32, hot: (0, 0), key: None, saved: alloc::vec![0; side * side], saved_rect: Rect::default(), shown: None }
    }

    /// The picture it draws: None while the plain arrow.
    pub fn key(&self) -> Option<(Shape, Look, u32)> {
        self.key
    }

    pub fn side(&self) -> u32 {
        self.side
    }

    pub fn hot(&self) -> (i32, i32) {
        self.hot
    }

    /// `picture` drawn from now; false (the old one kept) if it is shown
    /// - hide it first - or the memory is not there.
    pub fn set(&mut self, picture: &Picture) -> bool {
        if self.shown.is_some() {
            return false;
        }
        let count = (picture.side * picture.side) as usize;
        let room = |pixels: &mut Vec<u32>| pixels.len() >= count || pixels.try_reserve_exact(count - pixels.len()).is_ok();
        if !(room(&mut self.picture) && room(&mut self.saved)) {
            return false;
        }
        self.picture.resize(count, 0);
        self.saved.resize(count, 0);
        picture.argb(&mut self.picture);
        // Smaller than before: the memory given back.
        self.picture.shrink_to(count);
        self.saved.shrink_to(count);
        (self.side, self.hot, self.key) = (picture.side, picture.hot, Some((picture.shape, picture.look, picture.side)));
        true
    }

    /// The rectangle it covers with its hot spot at (x, y).
    pub fn rect_at(&self, x: i32, y: i32) -> Rect {
        Rect::new(x - self.hot.0, y - self.hot.1, self.side, self.side)
    }

    /// Where it is drawn, if it is: its hot spot.
    pub fn shown(&self) -> Option<(i32, i32)> {
        self.shown
    }

    /// What it covers on the surface, if it is drawn.
    pub fn covered(&self) -> Option<Rect> {
        self.shown.map(|_| self.saved_rect)
    }

    /// Drawn with its hot spot at (x, y), what it covers saved first; if
    /// drawn elsewhere, that put back first.
    pub fn show(&mut self, surface: &mut Surface, format: &Format, x: i32, y: i32) {
        self.hide(surface);
        let at = self.rect_at(x, y);
        let under = at.clip(&surface.bounds());
        let side = self.side as usize;
        for row in 0..under.height as usize {
            if let Some(line) = surface.line(under.x, under.y + row as i32, under.width) {
                self.saved[row * side..row * side + line.len()].copy_from_slice(line);
            }
        }
        self.saved_rect = under;
        for py in 0..under.height as i32 {
            let sy = (under.y + py - at.y) as usize;
            for px in 0..under.width as i32 {
                let sx = (under.x + px - at.x) as usize;
                let argb = self.picture[sy * side + sx];
                let alpha = (argb >> 24) as u8;
                if alpha == 0 {
                    continue;
                }
                let colour = format.pixel((argb >> 16) as u8, (argb >> 8) as u8, argb as u8);
                let (dx, dy) = (under.x + px, under.y + py);
                let mixed = if alpha == 255 { colour } else { surface.get(dx, dy).map_or(colour, |was| format.mix(was, colour, alpha)) };
                surface.put(dx, dy, mixed);
            }
        }
        self.shown = Some((x, y));
    }

    /// What it covered put back. Nothing if it is not drawn.
    pub fn hide(&mut self, surface: &mut Surface) {
        if self.shown.take().is_none() {
            return;
        }
        let under = self.saved_rect;
        let side = self.side as usize;
        for row in 0..under.height as usize {
            let saved = &self.saved[row * side..row * side + under.width as usize];
            if let Some(line) = surface.line(under.x, under.y + row as i32, under.width) {
                line.copy_from_slice(saved);
            }
        }
    }

    /// Whether, drawn where it is, it overlaps `rect`.
    pub fn covers(&self, rect: &Rect) -> bool {
        self.shown.is_some() && !self.saved_rect.clip(rect).is_empty()
    }
}

/// The setting: `"CURSOR SIZE ICONS"` - a cursor theme's name, a size
/// 1-4, an icon theme's name, one space between, nothing else.
pub const SETTING: &str = "desktop.themes";

/// What the setting says.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Themes {
    pub cursor: Theme,
    pub size: u8,
    pub icons: IconTheme,
}

impl Default for Themes {
    fn default() -> Themes {
        Themes { cursor: Theme::TheTaaJ, size: SIZE_DEFAULT, icons: IconTheme::TheTaaJ }
    }
}

impl Themes {
    /// The kept value, read untrusted: anything but exactly the three
    /// parts is refused whole (None).
    pub fn parse(text: &str) -> Option<Themes> {
        let mut parts = text.split(' ');
        let cursor = Theme::named(parts.next()?)?;
        let size = parts.next()?;
        let size = match size.as_bytes() {
            [digit @ b'1'..=b'4'] => digit - b'0',
            _ => return None,
        };
        let icons = IconTheme::named(parts.next()?)?;
        if parts.next().is_some() {
            return None;
        }
        Some(Themes { cursor, size, icons })
    }

    /// The value kept: `parse(write(t)) == t`.
    pub fn write(&self) -> alloc::string::String {
        alloc::format!("{} {} {}", self.cursor.name(), self.size, self.icons.name())
    }

    /// The display's THEMES request's three bytes: LEAVE in any leaves
    /// that part as it is.
    pub fn with_request(self, cursor: u8, size: u8, icons: u8) -> Option<Themes> {
        let cursor = if cursor == LEAVE { self.cursor } else { Theme::numbered(cursor)? };
        let size = match size {
            LEAVE => self.size,
            1..=4 => size,
            _ => return None,
        };
        let icons = if icons == LEAVE { self.icons } else { IconTheme::numbered(icons)? };
        Some(Themes { cursor, size, icons })
    }
}

/// A THEMES request's byte for "as it is".
pub const LEAVE: u8 = 255;

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb((r, g, b): (u8, u8, u8)) -> u32 {
        crate::accent::from_bytes([r, g, b])
    }

    #[test]
    fn every_shape_in_every_look_and_size_is_drawn_with_its_hot_spot_on_it() {
        for shape in Shape::ALL {
            for look in [Look::Theme(Theme::TheTaaJ), Look::Theme(Theme::Dark), Look::Contrast] {
                for size in 1..=4u8 {
                    for scale in 1..=3 {
                        let side = side(size, scale);
                        let picture = Picture::render(shape, look, side).unwrap();
                        assert_eq!(picture.side, side);
                        let (hx, hy) = picture.hot;
                        assert!(hx >= 0 && hy >= 0 && (hx as u32) < side && (hy as u32) < side);
                        let (_, cover) = picture.at(hx as u32, hy as u32).unwrap();
                        assert!(cover > 0, "{shape:?} {look:?} at {side}: the hot spot not drawn");
                        // The right and bottom edges clear: nothing cut off.
                        for n in 0..side {
                            for (x, y) in [(n, side - 1), (side - 1, n)] {
                                let (_, cover) = picture.at(x, y).unwrap();
                                assert!(cover < 255, "{shape:?} {look:?} at {side}: cut off at ({x}, {y})");
                            }
                        }
                        assert!(picture.at(side, 0).is_none());
                    }
                }
            }
        }
    }

    #[test]
    fn the_outline_is_round_the_inside() {
        let (black, white) = ((0, 0, 0), (0xFF, 0xFF, 0xFF));
        for (look, outline, fill) in [(Look::Theme(Theme::TheTaaJ), black, white), (Look::Theme(Theme::Dark), white, black), (Look::Contrast, black, (0xFF, 0xFF, 0))] {
            let picture = Picture::render(Shape::Arrow, look, 40).unwrap();
            // Along row 14 (11 units down) from the left: clear, then the
            // outline, then the inside, then the outline again.
            let row: Vec<_> = (0..40).filter_map(|x| picture.at(x, 14)).filter(|&(_, a)| a == 255).map(|(c, _)| c).collect();
            assert_eq!(row.first(), Some(&outline));
            assert_eq!(row.last(), Some(&outline));
            assert!(row.contains(&fill), "{look:?}");
            // The two are each other's contrast.
            assert!(crate::accent::ratio(rgb(outline), rgb(fill)) >= 1500);
        }
        // High contrast's outline is thicker.
        let thick = |look| (0..40).filter_map(|x| Picture::render(Shape::Arrow, look, 40).unwrap().at(x, 30)).filter(|&(c, a)| a == 255 && c == (0, 0, 0)).count();
        assert!(thick(Look::Contrast) > thick(Look::Theme(Theme::TheTaaJ)));
    }

    #[test]
    fn the_smallest_arrow_is_the_hand_drawn_one_in_the_theme_s_colours() {
        for (theme, outline, fill) in [(Theme::TheTaaJ, (0, 0, 0), (0xFF, 0xFF, 0xFF)), (Theme::Dark, (0xFF, 0xFF, 0xFF), (0, 0, 0))] {
            let picture = Picture::render(Shape::Arrow, Look::Theme(theme), SIZES[0]).unwrap();
            assert_eq!(picture.hot, (0, 0));
            for y in 0..20 {
                for x in 0..20 {
                    let want = match gfx::arrow(x as usize, y as usize) {
                        Some(true) => (outline, 255),
                        Some(false) => (fill, 255),
                        None => ((0, 0, 0), 0),
                    };
                    assert_eq!(picture.at(x, y), Some(want), "({x}, {y})");
                }
            }
        }
        // The busy cursor's arrow at that size is the same arrow, its
        // hourglass beside it (at the bottom right).
        let (arrow, busy) = (Picture::render(Shape::Arrow, Look::Theme(Theme::TheTaaJ), 20).unwrap(), Picture::render(Shape::Busy, Look::Theme(Theme::TheTaaJ), 20).unwrap());
        assert_eq!(busy.hot, (0, 0));
        for y in 0..20u32 {
            for x in 0..20u32 {
                if x < 11 || y < 11 || gfx::arrow(x as usize, y as usize).is_some() {
                    assert_eq!(busy.at(x, y), arrow.at(x, y), "({x}, {y})");
                }
            }
        }
        assert!((11..20).any(|x| (11..20).any(|y| busy.at(x, y) != arrow.at(x, y))), "an hourglass");
        // High contrast's, and every other size, drawn.
        assert!(Picture::render(Shape::Arrow, Look::Contrast, SIZES[0]).unwrap().pixels.iter().any(|p| p.3 > 0 && p.3 < 255));
    }

    #[test]
    fn bigger_is_sharp_not_squares() {
        // At 3 times the size, edge pixels are partly covered: smooth,
        // not the old arrow's whole squares.
        let picture = Picture::render(Shape::Resize, Look::Theme(Theme::TheTaaJ), side(1, 3)).unwrap();
        let partial = (0..picture.side * picture.side).filter(|n| picture.at(n % picture.side, n / picture.side).unwrap().1 % 255 != 0).count();
        assert!(partial > 20);
    }

    #[test]
    fn argb_is_straight() {
        let picture = Picture::render(Shape::Arrow, Look::Theme(Theme::TheTaaJ), 28).unwrap();
        let mut straight = alloc::vec![0u32; 28 * 28];
        assert!(picture.argb(&mut straight));
        assert!(!picture.argb(&mut [0u32; 28 * 28 - 1]));
        let mut partial = 0;
        for (n, &s) in straight.iter().enumerate() {
            let ((r, g, b), a) = picture.at(n as u32 % 28, n as u32 / 28).unwrap();
            assert_eq!(s, u32::from(a) << 24 | u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b));
            partial += usize::from(a > 0 && a < 255);
        }
        assert!(partial > 0, "smooth edges");
    }

    #[test]
    fn sizes() {
        assert_eq!(side(1, 1), 20);
        assert_eq!(side(4, 1), 56);
        assert_eq!(side(4, 3), PICTURE_MAX);
        assert_eq!(side(0, 0), 20);
        assert_eq!(side(9, 9), PICTURE_MAX);
        assert!(side(2, 2) <= PLANE_MAX);
        assert!(side(3, 2) > PLANE_MAX);
        assert_eq!(Picture::render(Shape::Move, Look::Contrast, 0).unwrap().side, 1);
        assert!(near_edge(&[(0.0, 0.0), (4.0, 0.0), (4.0, 4.0)], 2.0, 0.5, 1.0));
        assert!(!near_edge(&[(0.0, 0.0), (4.0, 0.0), (4.0, 4.0)], 3.0, 1.5, 0.5));
        assert!(near_edge(&[(1.0, 1.0), (1.0, 1.0), (1.0, 1.0)], 1.0, 1.2, 0.5));
    }

    #[test]
    fn kept_pictures_are_bounded_and_let_go_but_the_one_shown() {
        let mut cursors = Cursors::default();
        let look = Look::Theme(Theme::TheTaaJ);
        cursors.prepare(look, 20);
        assert_eq!(cursors.len(), 4);
        cursors.prepare(look, 40);
        assert_eq!(cursors.len(), 8);
        let first = cursors.get(Shape::Arrow, look, 20).unwrap().clone();
        assert_eq!(first, Picture::render(Shape::Arrow, look, 20).unwrap());
        assert_eq!(cursors.len(), 8, "kept, not drawn again");
        cursors.prepare(Look::Theme(Theme::Dark), 60);
        assert_eq!(cursors.len(), 12);
        cursors.prepare(Look::Theme(Theme::Dark), 80);
        assert_eq!(cursors.len(), KEPT_MAX);
        // Full: the set drawn is all there, the oldest others went.
        assert!(Shape::ALL.iter().all(|&shape| cursors.kept.iter().any(|p| p.shape == shape && p.side == 80)));
        // Another look at a side kept: that side's old ones go.
        cursors.prepare(Look::Contrast, 60);
        assert!(cursors.len() <= KEPT_MAX);
        assert!(cursors.kept.iter().all(|p| p.side != 60 || p.look == Look::Contrast));
        cursors.let_go_but(Shape::Busy, Look::Contrast, 60);
        assert_eq!(cursors.len(), 1);
        assert_eq!(cursors.bytes(), 60 * 60 * 4);
        assert!(!cursors.is_empty());
        // The magnifier off: only the monitors' sizes kept.
        cursors.prepare(look, 20);
        cursors.prepare(look, 56);
        cursors.keep_sides(&[20]);
        assert_eq!(cursors.len(), 4);
        assert!(cursors.kept.iter().all(|p| p.side == 20));
    }

    #[test]
    fn the_sprite_lays_its_picture_at_its_hot_spot_and_puts_back_what_it_covered() {
        let format = Format::XRGB8888;
        let mut pixels = alloc::vec![0x0030_6090u32; 100 * 80];
        let before = pixels.clone();
        let mut sprite = Sprite::new();
        assert_eq!(sprite.key(), None);
        {
            let mut surface = Surface::new(&mut pixels, 100, 80, 100).unwrap();
            // The plain arrow: its tip at (10, 10), black.
            sprite.show(&mut surface, &format, 10, 10);
            assert_eq!(surface.get(10, 10), Some(0));
            assert!(sprite.covers(&Rect::new(12, 12, 1, 1)));
            assert!(!sprite.set(&Picture::render(Shape::Move, Look::Theme(Theme::Dark), 40).unwrap()), "shown: not changed");
            sprite.hide(&mut surface);
            assert!(!sprite.covers(&Rect::new(12, 12, 1, 1)));
        }
        assert_eq!(pixels, before);
        let picture = Picture::render(Shape::Move, Look::Theme(Theme::Dark), 40).unwrap();
        assert!(sprite.set(&picture));
        assert_eq!((sprite.side(), sprite.hot(), sprite.key()), (40, picture.hot, Some((Shape::Move, Look::Theme(Theme::Dark), 40))));
        {
            let mut surface = Surface::new(&mut pixels, 100, 80, 100).unwrap();
            // Half off the surface, at its corner: cut, nothing past it.
            sprite.show(&mut surface, &format, 95, 75);
            assert_eq!(sprite.covered(), Some(Rect::new(95 - picture.hot.0, 75 - picture.hot.1, 40, 40).clip(&surface.bounds())));
            // The move cursor's middle, its hot spot, is its inside: black.
            assert_eq!(surface.get(95, 75), Some(0));
            // Moved: the first place put back.
            sprite.show(&mut surface, &format, 50, 40);
            let ((r, g, b), a) = picture.at(0, 0).unwrap();
            assert_eq!(a, 0);
            assert_eq!(surface.get(50 - picture.hot.0, 40 - picture.hot.1), Some(0x0030_6090), "clear where it draws nothing {r}{g}{b}");
            assert_eq!(surface.get(99, 79), Some(0x0030_6090));
            // Partly covered pixels mixed with what is under them.
            let mixed = (0..40 * 40).filter(|n| {
                let (x, y) = (n % 40, n / 40);
                let cover = picture.at(x, y).unwrap().1;
                cover > 0 && cover < 255 && surface.get(50 - picture.hot.0 + x as i32, 40 - picture.hot.1 + y as i32) != Some(0) && surface.get(50 - picture.hot.0 + x as i32, 40 - picture.hot.1 + y as i32) != Some(0x00FF_FFFF)
            }).count();
            assert!(mixed > 0);
            sprite.hide(&mut surface);
            sprite.hide(&mut surface);
        }
        assert_eq!(pixels, before);
        // Smaller again: it shrinks.
        assert!(sprite.set(&Picture::render(Shape::Arrow, Look::Contrast, 20).unwrap()));
        assert_eq!(sprite.side(), 20);
        assert_eq!(Sprite::default().side(), gfx::POINTER_HEIGHT as u32);
    }

    #[test]
    fn the_setting_is_read_strictly() {
        assert_eq!(Themes::parse("thetaaj 1 thetaaj"), Some(Themes::default()));
        let t = Themes { cursor: Theme::Dark, size: 3, icons: IconTheme::Mono };
        assert_eq!(Themes::parse(&t.write()), Some(t));
        assert_eq!(t.write(), "dark 3 mono");
        for bad in ["", "dark", "dark 3", "dark 3 mono ", " dark 3 mono", "dark  3 mono", "dark 0 mono", "dark 5 mono", "dark 33 mono", "dark +3 mono", "Dark 3 mono", "dark 3 Mono", "dark 3 mono x", "dark\t3 mono", "light 3 mono", "dark 3 colour", "dark ３ mono"] {
            assert_eq!(Themes::parse(bad), None, "{bad:?}");
        }
        for cursor in Theme::ALL {
            for size in 1..=4 {
                for icons in IconTheme::ALL {
                    let t = Themes { cursor, size, icons };
                    assert_eq!(Themes::parse(&t.write()), Some(t));
                }
            }
        }
    }

    #[test]
    fn the_request_changes_the_parts_it_names() {
        let now = Themes { cursor: Theme::Dark, size: 3, icons: IconTheme::Mono };
        assert_eq!(now.with_request(LEAVE, LEAVE, LEAVE), Some(now));
        assert_eq!(now.with_request(0, LEAVE, LEAVE), Some(Themes { cursor: Theme::TheTaaJ, ..now }));
        assert_eq!(now.with_request(LEAVE, 1, LEAVE), Some(Themes { size: 1, ..now }));
        assert_eq!(now.with_request(LEAVE, LEAVE, 0), Some(Themes { icons: IconTheme::TheTaaJ, ..now }));
        assert_eq!(now.with_request(2, LEAVE, LEAVE), None);
        assert_eq!(now.with_request(LEAVE, 5, LEAVE), None);
        assert_eq!(now.with_request(LEAVE, 0, LEAVE), None);
        assert_eq!(now.with_request(LEAVE, LEAVE, 2), None);
        for theme in Theme::ALL {
            assert_eq!(Theme::numbered(theme.number()), Some(theme));
        }
    }
}
