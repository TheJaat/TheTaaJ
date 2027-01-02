//! The desktop's looks (ui-polish-1): what makes the screen read as a
//! desktop - a wallpaper, icons for the programs, a panel with a start
//! button and task buttons that carry those icons, a menu of them, and
//! cleaner window frames - all drawn in code, nothing from a file (no
//! picture or icon pack whose licence would have to be asked about).
//!
//! - `Wallpaper`: the desk's own picture when no program gave one
//!   (`wallpaper`, K231): a diagonal gradient of the theme's navy with
//!   two soft glows, dithered so that it shows no bands. Separable, so a
//!   pixel costs a few additions and multiplications: any part of the
//!   desk is drawn again on its own.
//! - `Icon`: a small set of icons, each a list of shapes on a 64-unit
//!   square drawn at any size, its edges smoothed (16 samples a pixel) -
//!   `render` once a size, then `draw` as often as needed.
//! - `Chrome`: the text of the system's own parts (the panel, the menu,
//!   title bars, icon labels) in one of two faces, a theme setting
//!   (`CHROME_SETTING`): TheTaaJ's bitmap font, as ever, or TrueType -
//!   DejaVu Sans Mono, smoothed, the face the terminal zooms to with
//!   Ctrl+= (built into every program that draws text; the display has
//!   no file service to read /fonts/sans' proportional faces with).
//! - `DeskIcons`: where the desktop's icons go (a column from the top
//!   left, under the panel), what a press, a second press and the keys
//!   do to their selection.
//! - The drawing of the server's own parts - frames, task buttons, menu
//!   rows - on a `gfx::Surface`, every colour from `toolkit::Theme`.
//!
//! No system calls: the display draws with all of it, the host tests it.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use gfx::{Format, Rect, Surface};

use crate::desktop::{Window, TITLE_HEIGHT};
use crate::toolkit::{Theme, GLYPH_WIDTH, TEXT_SCALE};

/// A colour as red, green and blue bytes.
pub type Rgb = (u8, u8, u8);

/// A pixel's channels in `format`, back as bytes (8-bit channels; a
/// format with smaller ones is widened).
pub fn channels(format: &Format, pixel: u32) -> Rgb {
    let one = |size: u8, shift: u8| -> u8 {
        let size = u32::from(size.min(8));
        if size == 0 {
            return 0;
        }
        let value = (pixel >> shift) & ((1 << size) - 1);
        ((value * 255) / ((1 << size) - 1)) as u8
    };
    (one(format.red_size, format.red_shift), one(format.green_size, format.green_shift), one(format.blue_size, format.blue_shift))
}

// ---------------------------------------------------------------------
// The wallpaper.

/// Which wallpaper: the dark theme's or the light one's. High contrast
/// has none - its desk is plain black, as ever.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shade {
    Dark,
    Light,
}

/// The gradient's corners and the glows, per shade.
struct Scheme {
    /// Top left and bottom right of the diagonal.
    from: Rgb,
    to: Rgb,
    /// A warm glow near the bottom right: its colour, centre (in
    /// thousandths of the desk), reach (thousandths) and strength (of
    /// 1024 at its middle).
    warm: (Rgb, (u32, u32), (u32, u32), u32),
    /// A cool one near the top left.
    cool: (Rgb, (u32, u32), (u32, u32), u32),
}

const DARK: Scheme = Scheme {
    from: (0x0B, 0x14, 0x2A),
    to: (0x10, 0x3A, 0x5C),
    warm: ((0xC8, 0x6C, 0x3A), (860, 980), (420, 300), 200),
    cool: ((0x24, 0x6E, 0xA6), (180, 120), (520, 420), 210),
};

const LIGHT: Scheme = Scheme {
    from: (0xF5, 0xEE, 0xE2),
    to: (0xD0, 0xD9, 0xE6),
    warm: ((0xF2, 0xC0, 0x6A), (820, 940), (380, 330), 230),
    cool: ((0xBF, 0xD8, 0xEA), (120, 80), (420, 380), 120),
};

/// A 4x4 ordered dither, in 256ths of a step: added before the colour is
/// cut to bytes, so that a slow gradient shows no bands.
const BAYER: [[u32; 4]; 4] = [[0, 128, 32, 160], [192, 64, 224, 96], [48, 176, 16, 144], [240, 112, 208, 80]];

/// A soft fall-off, 1024 at `d` = 0 and towards 0 far off: 1 / (1 + d²)²,
/// d in thousandths of the reach - smooth, and no `exp` needed (no_std).
fn falloff(at: u32, centre: u32, reach: u32) -> u32 {
    let d = (at as f32 - centre as f32) / reach.max(1) as f32;
    let base = 1.0 + d * d;
    (1024.0 / (base * base)) as u32
}

/// The desk's generated picture, `width` x `height`: drawn a row at a
/// time, any part of it on its own.
pub struct Wallpaper {
    width: u32,
    height: u32,
    /// Each row's and column's share of the diagonal, in 256ths of a
    /// channel step; added together.
    rows: Vec<[i32; 3]>,
    columns: Vec<[i32; 3]>,
    /// The glows' fall-off along each axis (of 1024), the row's already
    /// times the glow's strength.
    warm_x: Vec<u16>,
    warm_y: Vec<u16>,
    cool_x: Vec<u16>,
    cool_y: Vec<u16>,
    warm: [i32; 3],
    cool: [i32; 3],
}

impl Wallpaper {
    pub fn new(width: u32, height: u32, shade: Shade) -> Wallpaper {
        let scheme = match shade {
            Shade::Dark => &DARK,
            Shade::Light => &LIGHT,
        };
        let (w, h) = (width.max(1), height.max(1));
        let delta = |c: usize| -> i32 {
            let (a, b) = ([scheme.from.0, scheme.from.1, scheme.from.2][c], [scheme.to.0, scheme.to.1, scheme.to.2][c]);
            i32::from(b) - i32::from(a)
        };
        // Half the diagonal's change along each axis: (x/w + y/h) / 2.
        let rows = (0..h)
            .map(|y| core::array::from_fn(|c| i32::from([scheme.from.0, scheme.from.1, scheme.from.2][c]) * 256 + delta(c) * 128 * y as i32 / h as i32))
            .collect();
        let columns = (0..w).map(|x| core::array::from_fn(|c| delta(c) * 128 * x as i32 / w as i32)).collect();
        let axis = |length: u32, centre: u32, reach: u32, strength: u32| -> Vec<u16> {
            (0..length).map(|at| (falloff(at * 1000 / length, centre, reach) * strength / 1024) as u16).collect()
        };
        let (warm_colour, warm_centre, warm_reach, warm_strength) = scheme.warm;
        let (cool_colour, cool_centre, cool_reach, cool_strength) = scheme.cool;
        let rgb256 = |c: Rgb| [i32::from(c.0) * 256, i32::from(c.1) * 256, i32::from(c.2) * 256];
        Wallpaper {
            width: w,
            height: h,
            rows,
            columns,
            warm_x: axis(w, warm_centre.0, warm_reach.0, 1024),
            warm_y: axis(h, warm_centre.1, warm_reach.1, warm_strength),
            cool_x: axis(w, cool_centre.0, cool_reach.0, 1024),
            cool_y: axis(h, cool_centre.1, cool_reach.1, cool_strength),
            warm: rgb256(warm_colour),
            cool: rgb256(cool_colour),
        }
    }

    /// Its size.
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The colour at (x, y) - outside, the nearest edge's.
    pub fn rgb(&self, x: u32, y: u32) -> Rgb {
        let (x, y) = (x.min(self.width - 1) as usize, y.min(self.height - 1) as usize);
        let (row, column) = (&self.rows[y], &self.columns[x]);
        let warm = i32::from(self.warm_x[x]) * i32::from(self.warm_y[y]) >> 10;
        let cool = i32::from(self.cool_x[x]) * i32::from(self.cool_y[y]) >> 10;
        let dither = BAYER[y & 3][x & 3] as i32;
        let channel = |c: usize| -> u8 {
            let base = row[c] + column[c];
            let base = base + (((self.cool[c] - base) * cool) >> 10);
            let base = base + (((self.warm[c] - base) * warm) >> 10);
            ((base + dither) >> 8).clamp(0, 255) as u8
        };
        (channel(0), channel(1), channel(2))
    }

    /// Row `y`'s pixels from column `x`, as many as `out` holds, in
    /// `format`.
    pub fn row(&self, x: u32, y: u32, out: &mut [u32], format: &Format) {
        for (n, pixel) in out.iter_mut().enumerate() {
            let (r, g, b) = self.rgb(x + n as u32, y);
            *pixel = format.pixel(r, g, b);
        }
    }
}

// ---------------------------------------------------------------------
// The icons.

/// A shape on the icon's 64-unit square.
#[derive(Clone, Copy, Debug)]
enum Shape {
    /// A rectangle with corners rounded by `r`.
    Round(f32, f32, f32, f32, f32),
    /// A disc: centre and radius.
    Disc(f32, f32, f32),
    /// A ring: centre, radius (to the middle of its band), band's width.
    Ring(f32, f32, f32, f32),
    /// An ellipse: centre, radii, and its band's width - 0 for a filled
    /// one.
    Oval(f32, f32, f32, f32, f32),
    /// A line with round ends: from, to, width.
    Line(f32, f32, f32, f32, f32),
    /// A polygon (even-odd).
    Poly(&'static [(f32, f32)]),
}

/// A shape in a colour - None takes away what is under it (a hole) - cut
/// to a rectangle if `clip` says.
#[derive(Clone, Copy, Debug)]
struct Paint {
    shape: Shape,
    colour: Option<Rgb>,
    clip: Option<(f32, f32, f32, f32)>,
}

const fn p(shape: Shape, colour: Rgb) -> Paint {
    Paint { shape, colour: Some(colour), clip: None }
}

const fn hole(shape: Shape) -> Paint {
    Paint { shape, colour: None, clip: None }
}

const fn cut(shape: Shape, colour: Rgb, clip: (f32, f32, f32, f32)) -> Paint {
    Paint { shape, colour: Some(colour), clip: Some(clip) }
}

impl Shape {
    fn covers(&self, x: f32, y: f32) -> bool {
        match *self {
            Shape::Round(x0, y0, x1, y1, r) => {
                if x < x0 || x > x1 || y < y0 || y > y1 {
                    return false;
                }
                let qx = x.clamp(x0 + r, x1 - r);
                let qy = y.clamp(y0 + r, y1 - r);
                (x - qx) * (x - qx) + (y - qy) * (y - qy) <= r * r
            }
            Shape::Disc(cx, cy, r) => (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r,
            Shape::Ring(cx, cy, r, w) => {
                let d = (x - cx) * (x - cx) + (y - cy) * (y - cy);
                let (inner, outer) = ((r - w / 2.0).max(0.0), r + w / 2.0);
                d >= inner * inner && d <= outer * outer
            }
            Shape::Oval(cx, cy, rx, ry, w) => {
                let inside = |rx: f32, ry: f32| rx > 0.0 && ry > 0.0 && ((x - cx) / rx) * ((x - cx) / rx) + ((y - cy) / ry) * ((y - cy) / ry) <= 1.0;
                if w <= 0.0 {
                    inside(rx, ry)
                } else {
                    inside(rx + w / 2.0, ry + w / 2.0) && !inside(rx - w / 2.0, ry - w / 2.0)
                }
            }
            Shape::Line(x0, y0, x1, y1, w) => {
                let (dx, dy) = (x1 - x0, y1 - y0);
                let length = dx * dx + dy * dy;
                let t = if length <= 0.0 { 0.0 } else { (((x - x0) * dx + (y - y0) * dy) / length).clamp(0.0, 1.0) };
                let (nx, ny) = (x0 + t * dx - x, y0 + t * dy - y);
                nx * nx + ny * ny <= (w / 2.0) * (w / 2.0)
            }
            Shape::Poly(points) => {
                let mut inside = false;
                let mut j = points.len().wrapping_sub(1);
                for i in 0..points.len() {
                    let ((xi, yi), (xj, yj)) = (points[i], points[j]);
                    if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
                        inside = !inside;
                    }
                    j = i;
                }
                inside
            }
        }
    }
}

const NAVY: Rgb = (0x16, 0x22, 0x3C);
const NAVY2: Rgb = (0x26, 0x36, 0x58);
const AMBER: Rgb = (0xE8, 0xA8, 0x38);
const AMBER_DARK: Rgb = (0xC8, 0x86, 0x20);
const AMBER_LIGHT: Rgb = (0xF4, 0xC4, 0x5E);
const CREAM: Rgb = (0xF4, 0xF0, 0xE6);
const PAPER: Rgb = (0xF6, 0xF4, 0xEE);
const FOLD: Rgb = (0xD0, 0xD6, 0xE0);
const GREY: Rgb = (0x9A, 0xA8, 0xBC);
const SLATE: Rgb = (0x5A, 0x6A, 0x86);
const STEEL: Rgb = (0x7C, 0x8C, 0xA6);
const BLUE: Rgb = (0x34, 0x84, 0xD8);
const BLUE_DARK: Rgb = (0x22, 0x5C, 0xA8);
const BLUE_LIGHT: Rgb = (0x9C, 0xCC, 0xF6);
const SKY: Rgb = (0x8C, 0xC8, 0xF0);
const GREEN: Rgb = (0x4C, 0xAF, 0x50);
const GREEN_DARK: Rgb = (0x34, 0x8A, 0x3A);
const TEAL: Rgb = (0x26, 0xA6, 0x9A);
const RED: Rgb = (0xD8, 0x4A, 0x3A);
const INK: Rgb = (0x3C, 0x4C, 0x66);
const YELLOW: Rgb = (0xF6, 0xD8, 0x5A);
const YELLOW_DARK: Rgb = (0xC8, 0xA6, 0x30);

/// The gear's eight teeth, each a thick line out from the middle.
const fn tooth(dx: f32, dy: f32) -> Paint {
    p(Shape::Line(32.0 + 14.0 * dx, 32.0 + 14.0 * dy, 32.0 + 24.0 * dx, 32.0 + 24.0 * dy, 9.0), STEEL)
}
const D: f32 = core::f32::consts::FRAC_1_SQRT_2;

const LOGO: &[Paint] = &[
    p(Shape::Round(2.0, 2.0, 62.0, 62.0, 14.0), AMBER),
    cut(Shape::Disc(32.0, 34.0, 13.0), NAVY, (0.0, 0.0, 64.0, 34.0)),
    p(Shape::Round(17.0, 33.0, 47.0, 49.0, 1.0), NAVY),
    p(Shape::Line(32.0, 13.0, 32.0, 22.0, 2.5), NAVY),
    p(Shape::Disc(32.0, 12.0, 2.4), NAVY),
    p(Shape::Line(11.0, 22.0, 11.0, 49.0, 3.4), NAVY),
    p(Shape::Line(53.0, 22.0, 53.0, 49.0, 3.4), NAVY),
    p(Shape::Line(8.0, 52.0, 56.0, 52.0, 3.4), NAVY),
    p(Shape::Disc(32.0, 41.0, 4.0), AMBER),
    p(Shape::Round(28.0, 41.0, 36.0, 49.0, 0.0), AMBER),
];

const TERMINAL: &[Paint] = &[
    p(Shape::Round(4.0, 8.0, 60.0, 56.0, 7.0), SLATE),
    p(Shape::Round(7.0, 17.0, 57.0, 53.0, 4.0), NAVY),
    p(Shape::Disc(11.5, 12.5, 2.2), RED),
    p(Shape::Disc(18.0, 12.5, 2.2), AMBER),
    p(Shape::Disc(24.5, 12.5, 2.2), GREEN),
    p(Shape::Line(15.0, 26.0, 25.0, 34.0, 4.6), AMBER),
    p(Shape::Line(25.0, 34.0, 15.0, 42.0, 4.6), AMBER),
    p(Shape::Line(30.0, 43.0, 44.0, 43.0, 4.0), CREAM),
];

const FILES: &[Paint] = &[
    p(Shape::Round(4.0, 12.0, 30.0, 26.0, 4.0), AMBER_DARK),
    p(Shape::Round(4.0, 17.0, 60.0, 54.0, 5.0), AMBER_DARK),
    p(Shape::Round(4.0, 23.0, 60.0, 54.0, 5.0), AMBER),
    p(Shape::Line(9.0, 28.0, 55.0, 28.0, 1.6), AMBER_LIGHT),
];

const EDITOR: &[Paint] = &[
    p(Shape::Round(10.0, 4.0, 50.0, 60.0, 4.0), PAPER),
    p(Shape::Poly(&[(37.0, 4.0), (50.0, 4.0), (50.0, 17.0)]), FOLD),
    p(Shape::Line(17.0, 20.0, 38.0, 20.0, 2.6), GREY),
    p(Shape::Line(17.0, 28.0, 43.0, 28.0, 2.6), GREY),
    p(Shape::Line(17.0, 36.0, 34.0, 36.0, 2.6), GREY),
    p(Shape::Line(17.0, 44.0, 28.0, 44.0, 2.6), GREY),
    p(Shape::Line(29.0, 55.0, 52.0, 32.0, 7.5), AMBER),
    p(Shape::Line(51.0, 33.0, 55.0, 29.0, 7.5), RED),
    p(Shape::Poly(&[(23.0, 61.0), (25.5, 51.5), (32.5, 58.5)]), INK),
];

const CALCULATOR: &[Paint] = &[
    p(Shape::Round(12.0, 4.0, 52.0, 60.0, 6.0), SLATE),
    p(Shape::Round(17.0, 9.0, 47.0, 22.0, 3.0), (0xCC, 0xE8, 0xCC)),
    p(Shape::Round(17.0, 27.0, 25.0, 34.0, 2.0), CREAM),
    p(Shape::Round(28.0, 27.0, 36.0, 34.0, 2.0), CREAM),
    p(Shape::Round(39.0, 27.0, 47.0, 34.0, 2.0), CREAM),
    p(Shape::Round(17.0, 38.0, 25.0, 45.0, 2.0), CREAM),
    p(Shape::Round(28.0, 38.0, 36.0, 45.0, 2.0), CREAM),
    p(Shape::Round(39.0, 38.0, 47.0, 45.0, 2.0), CREAM),
    p(Shape::Round(17.0, 49.0, 25.0, 56.0, 2.0), CREAM),
    p(Shape::Round(28.0, 49.0, 36.0, 56.0, 2.0), CREAM),
    p(Shape::Round(39.0, 49.0, 47.0, 56.0, 2.0), AMBER),
];

const SETTINGS: &[Paint] = &[
    tooth(1.0, 0.0),
    tooth(D, D),
    tooth(0.0, 1.0),
    tooth(-D, D),
    tooth(-1.0, 0.0),
    tooth(-D, -D),
    tooth(0.0, -1.0),
    tooth(D, -D),
    p(Shape::Disc(32.0, 32.0, 19.0), STEEL),
    p(Shape::Ring(32.0, 32.0, 12.0, 3.0), (0xA8, 0xB6, 0xCA)),
    hole(Shape::Disc(32.0, 32.0, 7.0)),
];

const BROWSER: &[Paint] = &[
    p(Shape::Disc(32.0, 32.0, 26.0), BLUE),
    p(Shape::Oval(32.0, 32.0, 11.0, 25.0, 2.6), BLUE_LIGHT),
    p(Shape::Line(32.0, 7.0, 32.0, 57.0, 2.6), BLUE_LIGHT),
    p(Shape::Line(7.0, 32.0, 57.0, 32.0, 2.6), BLUE_LIGHT),
    p(Shape::Line(12.0, 20.0, 52.0, 20.0, 2.2), BLUE_LIGHT),
    p(Shape::Line(12.0, 44.0, 52.0, 44.0, 2.2), BLUE_LIGHT),
    p(Shape::Oval(32.0, 32.0, 31.0, 9.0, 2.6), AMBER),
];

const DOCUMENT: &[Paint] = &[
    p(Shape::Round(10.0, 4.0, 54.0, 60.0, 4.0), PAPER),
    cut(Shape::Round(10.0, 4.0, 54.0, 60.0, 4.0), BLUE, (0.0, 0.0, 64.0, 15.0)),
    p(Shape::Line(17.0, 24.0, 47.0, 24.0, 2.6), GREY),
    p(Shape::Line(17.0, 32.0, 47.0, 32.0, 2.6), GREY),
    p(Shape::Line(17.0, 40.0, 47.0, 40.0, 2.6), GREY),
    p(Shape::Line(17.0, 48.0, 35.0, 48.0, 2.6), GREY),
];

const PICTURES: &[Paint] = &[
    p(Shape::Round(4.0, 10.0, 60.0, 54.0, 5.0), (0xE6, 0xEA, 0xF0)),
    p(Shape::Round(8.0, 14.0, 56.0, 50.0, 3.0), SKY),
    p(Shape::Disc(44.0, 24.0, 5.0), AMBER),
    cut(Shape::Poly(&[(6.0, 52.0), (23.0, 28.0), (40.0, 52.0)]), GREEN, (8.0, 14.0, 56.0, 50.0)),
    cut(Shape::Poly(&[(26.0, 52.0), (42.0, 34.0), (58.0, 52.0)]), GREEN_DARK, (8.0, 14.0, 56.0, 50.0)),
];

const SPREADSHEET: &[Paint] = &[
    p(Shape::Round(8.0, 6.0, 56.0, 58.0, 4.0), PAPER),
    cut(Shape::Round(8.0, 6.0, 56.0, 58.0, 4.0), GREEN, (0.0, 0.0, 64.0, 16.0)),
    p(Shape::Line(24.0, 16.0, 24.0, 58.0, 1.6), GREY),
    p(Shape::Line(40.0, 16.0, 40.0, 58.0, 1.6), GREY),
    p(Shape::Line(8.0, 27.0, 56.0, 27.0, 1.6), GREY),
    p(Shape::Line(8.0, 38.0, 56.0, 38.0, 1.6), GREY),
    p(Shape::Line(8.0, 48.0, 56.0, 48.0, 1.6), GREY),
];

const VIDEO: &[Paint] = &[
    p(Shape::Round(4.0, 12.0, 60.0, 52.0, 6.0), NAVY2),
    p(Shape::Disc(32.0, 32.0, 14.0), (0x34, 0x48, 0x70)),
    p(Shape::Poly(&[(27.0, 23.0), (27.0, 41.0), (42.0, 32.0)]), AMBER),
];

const MUSIC: &[Paint] = &[
    p(Shape::Line(28.0, 46.0, 28.0, 15.0, 4.0), TEAL),
    p(Shape::Line(52.0, 40.0, 52.0, 9.0, 4.0), TEAL),
    p(Shape::Line(28.0, 15.0, 52.0, 9.0, 6.0), TEAL),
    p(Shape::Oval(21.0, 47.0, 8.0, 6.0, 0.0), TEAL),
    p(Shape::Oval(45.0, 41.0, 8.0, 6.0, 0.0), TEAL),
];

const CUBE: &[Paint] = &[
    p(Shape::Poly(&[(32.0, 6.0), (56.0, 18.0), (32.0, 30.0), (8.0, 18.0)]), BLUE_LIGHT),
    p(Shape::Poly(&[(8.0, 18.0), (32.0, 30.0), (32.0, 58.0), (8.0, 46.0)]), BLUE),
    p(Shape::Poly(&[(32.0, 30.0), (56.0, 18.0), (56.0, 46.0), (32.0, 58.0)]), BLUE_DARK),
];

const CLOCK: &[Paint] = &[
    p(Shape::Disc(32.0, 32.0, 27.0), CREAM),
    p(Shape::Ring(32.0, 32.0, 25.5, 3.4), NAVY2),
    p(Shape::Line(32.0, 32.0, 32.0, 15.0, 3.6), NAVY),
    p(Shape::Line(32.0, 32.0, 44.0, 39.0, 3.0), NAVY),
    p(Shape::Disc(32.0, 32.0, 3.2), AMBER),
];

const CALENDAR: &[Paint] = &[
    p(Shape::Round(8.0, 10.0, 56.0, 58.0, 5.0), PAPER),
    cut(Shape::Round(8.0, 10.0, 56.0, 58.0, 5.0), RED, (0.0, 0.0, 64.0, 22.0)),
    p(Shape::Line(20.0, 6.0, 20.0, 14.0, 3.6), SLATE),
    p(Shape::Line(44.0, 6.0, 44.0, 14.0, 3.6), SLATE),
    p(Shape::Disc(18.0, 31.0, 2.8), GREY),
    p(Shape::Disc(28.0, 31.0, 2.8), GREY),
    p(Shape::Disc(38.0, 31.0, 2.8), GREY),
    p(Shape::Disc(48.0, 31.0, 2.8), GREY),
    p(Shape::Disc(18.0, 41.0, 2.8), GREY),
    p(Shape::Disc(28.0, 41.0, 2.8), GREY),
    p(Shape::Disc(38.0, 41.0, 2.8), AMBER),
    p(Shape::Disc(48.0, 41.0, 2.8), GREY),
    p(Shape::Disc(18.0, 50.0, 2.8), GREY),
    p(Shape::Disc(28.0, 50.0, 2.8), GREY),
];

const COUNTER: &[Paint] = &[
    p(Shape::Disc(32.0, 32.0, 26.0), TEAL),
    p(Shape::Line(32.0, 20.0, 32.0, 44.0, 6.0), CREAM),
    p(Shape::Line(20.0, 32.0, 44.0, 32.0, 6.0), CREAM),
];

const NOTES: &[Paint] = &[
    p(Shape::Round(8.0, 8.0, 56.0, 56.0, 4.0), YELLOW),
    p(Shape::Poly(&[(40.0, 56.0), (56.0, 40.0), (56.0, 56.0)]), YELLOW_DARK),
    p(Shape::Line(16.0, 22.0, 46.0, 22.0, 2.6), (0x9C, 0x84, 0x30)),
    p(Shape::Line(16.0, 31.0, 46.0, 31.0, 2.6), (0x9C, 0x84, 0x30)),
    p(Shape::Line(16.0, 40.0, 34.0, 40.0, 2.6), (0x9C, 0x84, 0x30)),
];

const PAINT: &[Paint] = &[
    p(Shape::Oval(32.0, 34.0, 27.0, 22.0, 0.0), (0xE8, 0xD8, 0xBC)),
    hole(Shape::Disc(42.0, 45.0, 5.0)),
    p(Shape::Disc(19.0, 28.0, 5.0), RED),
    p(Shape::Disc(31.0, 20.0, 5.0), AMBER),
    p(Shape::Disc(45.0, 24.0, 5.0), BLUE),
    p(Shape::Disc(19.0, 42.0, 5.0), GREEN),
];

const SEARCH: &[Paint] = &[
    p(Shape::Disc(26.0, 26.0, 13.0), (0xCC, 0xE4, 0xF8)),
    p(Shape::Ring(26.0, 26.0, 15.0, 6.0), SLATE),
    p(Shape::Line(37.5, 37.5, 54.0, 54.0, 8.0), AMBER),
];

const MAIL: &[Paint] = &[
    p(Shape::Round(6.0, 14.0, 58.0, 50.0, 4.0), PAPER),
    p(Shape::Line(9.0, 18.0, 32.0, 35.0, 3.0), GREY),
    p(Shape::Line(55.0, 18.0, 32.0, 35.0, 3.0), GREY),
];

const APP: &[Paint] = &[
    p(Shape::Round(6.0, 6.0, 58.0, 58.0, 12.0), NAVY2),
    p(Shape::Round(16.0, 16.0, 30.0, 30.0, 3.0), AMBER),
    p(Shape::Round(34.0, 16.0, 48.0, 30.0, 3.0), CREAM),
    p(Shape::Round(16.0, 34.0, 30.0, 48.0, 3.0), CREAM),
    p(Shape::Round(34.0, 34.0, 48.0, 48.0, 3.0), CREAM),
];

// The menu's power group (desktop-basics-1): a padlock, a moon, a
// round arrow, the power sign.
const LOCK: &[Paint] = &[
    cut(Shape::Ring(32.0, 26.0, 12.0, 6.0), STEEL, (0.0, 0.0, 64.0, 30.0)),
    p(Shape::Line(20.0, 25.0, 20.0, 32.0, 6.0), STEEL),
    p(Shape::Line(44.0, 25.0, 44.0, 32.0, 6.0), STEEL),
    p(Shape::Round(12.0, 28.0, 52.0, 60.0, 6.0), AMBER),
    p(Shape::Disc(32.0, 40.0, 4.5), NAVY),
    p(Shape::Line(32.0, 41.0, 32.0, 51.0, 3.6), NAVY),
];

const SLEEP: &[Paint] = &[
    p(Shape::Disc(32.0, 32.0, 27.0), NAVY2),
    p(Shape::Disc(29.0, 33.0, 17.0), YELLOW),
    p(Shape::Disc(39.0, 26.0, 14.0), NAVY2),
    p(Shape::Disc(46.0, 44.0, 2.2), CREAM),
    p(Shape::Disc(18.0, 16.0, 1.8), CREAM),
];

const RESTART: &[Paint] = &[
    p(Shape::Disc(32.0, 32.0, 27.0), GREEN),
    cut(Shape::Ring(32.0, 32.0, 15.0, 5.0), CREAM, (0.0, 0.0, 32.0, 64.0)),
    cut(Shape::Ring(32.0, 32.0, 15.0, 5.0), CREAM, (32.0, 32.0, 64.0, 64.0)),
    p(Shape::Poly(&[(38.5, 33.0), (55.5, 33.0), (47.0, 21.0)]), CREAM),
];

const POWER: &[Paint] = &[
    p(Shape::Disc(32.0, 32.0, 27.0), RED),
    cut(Shape::Ring(32.0, 34.0, 14.0, 5.0), CREAM, (0.0, 0.0, 26.0, 64.0)),
    cut(Shape::Ring(32.0, 34.0, 14.0, 5.0), CREAM, (38.0, 0.0, 64.0, 64.0)),
    cut(Shape::Ring(32.0, 34.0, 14.0, 5.0), CREAM, (0.0, 30.0, 64.0, 64.0)),
    p(Shape::Line(32.0, 13.0, 32.0, 32.0, 5.0), CREAM),
];

/// The icons there are.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    /// TheTaaJ's own mark: a dome on amber - the start button's.
    Logo,
    Terminal,
    Files,
    Editor,
    Calculator,
    Settings,
    Browser,
    Document,
    Pictures,
    Spreadsheet,
    Video,
    Music,
    Cube,
    Clock,
    Calendar,
    Counter,
    Notes,
    Paint,
    Search,
    Mail,
    /// The menu's power group (desktop-basics-1).
    Lock,
    Sleep,
    Restart,
    Power,
    /// Any other program.
    App,
}

impl Icon {
    /// Every icon, `App` last.
    pub const ALL: [Icon; 25] = [
        Icon::Logo,
        Icon::Terminal,
        Icon::Files,
        Icon::Editor,
        Icon::Calculator,
        Icon::Settings,
        Icon::Browser,
        Icon::Document,
        Icon::Pictures,
        Icon::Spreadsheet,
        Icon::Video,
        Icon::Music,
        Icon::Cube,
        Icon::Clock,
        Icon::Calendar,
        Icon::Counter,
        Icon::Notes,
        Icon::Paint,
        Icon::Search,
        Icon::Mail,
        Icon::Lock,
        Icon::Sleep,
        Icon::Restart,
        Icon::Power,
        Icon::App,
    ];

    /// Its name in an entry's `icon` line.
    pub fn name(self) -> &'static str {
        match self {
            Icon::Logo => "logo",
            Icon::Terminal => "terminal",
            Icon::Files => "files",
            Icon::Editor => "editor",
            Icon::Calculator => "calculator",
            Icon::Settings => "settings",
            Icon::Browser => "browser",
            Icon::Document => "document",
            Icon::Pictures => "pictures",
            Icon::Spreadsheet => "spreadsheet",
            Icon::Video => "video",
            Icon::Music => "music",
            Icon::Cube => "cube",
            Icon::Clock => "clock",
            Icon::Calendar => "calendar",
            Icon::Counter => "counter",
            Icon::Notes => "notes",
            Icon::Paint => "paint",
            Icon::Search => "search",
            Icon::Mail => "mail",
            Icon::Lock => "lock",
            Icon::Sleep => "sleep",
            Icon::Restart => "restart",
            Icon::Power => "power",
            Icon::App => "app",
        }
    }

    /// The icon named so; None for a name this display does not know.
    pub fn named(name: &str) -> Option<Icon> {
        Icon::ALL.iter().copied().find(|icon| icon.name() == name)
    }

    /// The icon for a program an entry does not give one for: by what
    /// the system's own programs are, `App` for any other.
    pub fn of_program(program: &str) -> Icon {
        match program {
            "terminal" => Icon::Terminal,
            "fileman" => Icon::Files,
            "edit" => Icon::Editor,
            "calc" => Icon::Calculator,
            "settings" => Icon::Settings,
            "netsurf" | "browse" => Icon::Browser,
            "wordgrinder" | "docread" | "pdfview" => Icon::Document,
            "view" => Icon::Pictures,
            "sc" => Icon::Spreadsheet,
            "vplay" | "video" => Icon::Video,
            "player" => Icon::Music,
            "glspin" | "gldemo" => Icon::Cube,
            "clock" => Icon::Clock,
            "calendar" => Icon::Calendar,
            "counter" | "pcounter" => Icon::Counter,
            "notes" => Icon::Notes,
            "paint" => Icon::Paint,
            "search" => Icon::Search,
            "mail" => Icon::Mail,
            _ => Icon::App,
        }
    }

    fn paints(self) -> &'static [Paint] {
        match self {
            Icon::Logo => LOGO,
            Icon::Terminal => TERMINAL,
            Icon::Files => FILES,
            Icon::Editor => EDITOR,
            Icon::Calculator => CALCULATOR,
            Icon::Settings => SETTINGS,
            Icon::Browser => BROWSER,
            Icon::Document => DOCUMENT,
            Icon::Pictures => PICTURES,
            Icon::Spreadsheet => SPREADSHEET,
            Icon::Video => VIDEO,
            Icon::Music => MUSIC,
            Icon::Cube => CUBE,
            Icon::Clock => CLOCK,
            Icon::Calendar => CALENDAR,
            Icon::Counter => COUNTER,
            Icon::Notes => NOTES,
            Icon::Paint => PAINT,
            Icon::Search => SEARCH,
            Icon::Mail => MAIL,
            Icon::Lock => LOCK,
            Icon::Sleep => SLEEP,
            Icon::Restart => RESTART,
            Icon::Power => POWER,
            Icon::App => APP,
        }
    }

    /// Drawn `size` pixels square: each pixel's colour and how much of
    /// it the icon covers, from 16 samples (4 x 4) - the last shape over
    /// a sample is its colour, a hole none.
    pub fn render(self, size: u32) -> Rendered {
        self.render_in(size, IconTheme::TheTaaJ)
    }

    /// Drawn as `render` draws it, in `theme`: `Mono` (look-2: symbolic,
    /// as GNOME's and macOS's template icons) is its coverage only - a
    /// paint whose light differs from the icon's body (its first paint)
    /// by more than MONO_APART left a hole, so the shapes inside it
    /// show - tinted as it is laid (`draw_in`) with the ink of the label
    /// beside it.
    pub fn render_in(self, size: u32, theme: IconTheme) -> Rendered {
        let size = size.clamp(1, ICON_MAX);
        let paints = self.paints();
        let mono = theme == IconTheme::Mono;
        let body = paints.iter().find_map(|paint| paint.colour).map_or(0, light);
        let unit = 64.0 / size as f32;
        let mut pixels = vec![(0u8, 0u8, 0u8, 0u8); (size * size) as usize];
        for y in 0..size {
            for x in 0..size {
                let (mut r, mut g, mut b, mut covered) = (0u32, 0u32, 0u32, 0u32);
                for sy in 0..4 {
                    for sx in 0..4 {
                        let ux = (x as f32 + (sx as f32 + 0.5) / 4.0) * unit;
                        let uy = (y as f32 + (sy as f32 + 0.5) / 4.0) * unit;
                        let top = paints.iter().rev().find(|paint| {
                            paint.clip.is_none_or(|(x0, y0, x1, y1)| ux >= x0 && ux < x1 && uy >= y0 && uy < y1) && paint.shape.covers(ux, uy)
                        });
                        let colour = match top.and_then(|paint| paint.colour) {
                            Some(colour) if mono && light(colour).abs_diff(body) > MONO_APART => None,
                            Some(_) if mono => Some((0xFF, 0xFF, 0xFF)),
                            colour => colour,
                        };
                        if let Some(colour) = colour {
                            r += u32::from(colour.0);
                            g += u32::from(colour.1);
                            b += u32::from(colour.2);
                            covered += 1;
                        }
                    }
                }
                if covered > 0 {
                    pixels[(y * size + x) as usize] = ((r / covered) as u8, (g / covered) as u8, (b / covered) as u8, (covered * 255 / 16) as u8);
                }
            }
        }
        Rendered { icon: self, size, mono, pixels }
    }
}

/// A colour's light, 0 to 1000: how a `mono` icon tells its body's
/// paints from the details drawn on it (Rec. 709's weights of the
/// channels as they are - near enough to tell a body from a detail).
fn light((r, g, b): Rgb) -> u32 {
    (2126 * u32::from(r) + 7152 * u32::from(g) + 722 * u32::from(b)) / 2550
}

/// How far from the body's light a paint is a detail (a hole in a
/// `mono` icon): a quarter.
const MONO_APART: u32 = 250;

/// How the display's own icons are drawn (look-2): the task bar's and
/// the menu's. The start logo and the desk's icons keep their colours
/// in either (`docs/design/look.md` §6).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum IconTheme {
    /// In their own colours: the default.
    #[default]
    TheTaaJ,
    /// Symbolic: one ink, the text colour of the label beside it.
    Mono,
}

impl IconTheme {
    pub const ALL: [IconTheme; 2] = [IconTheme::TheTaaJ, IconTheme::Mono];

    pub fn name(self) -> &'static str {
        match self {
            IconTheme::TheTaaJ => "thetaaj",
            IconTheme::Mono => "mono",
        }
    }

    /// A name from the list, nothing else.
    pub fn named(name: &str) -> Option<IconTheme> {
        IconTheme::ALL.into_iter().find(|theme| theme.name() == name)
    }

    /// Its number in the display's THEMES request.
    pub fn number(self) -> u8 {
        self as u8
    }

    pub fn numbered(number: u8) -> Option<IconTheme> {
        IconTheme::ALL.get(usize::from(number)).copied()
    }
}

/// The biggest icon drawn: twice a desktop icon, for a scaled screen.
pub const ICON_MAX: u32 = 128;

/// An icon drawn at one size: (red, green, blue, cover) a pixel.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Rendered {
    pub icon: Icon,
    pub size: u32,
    /// Its coverage only (`IconTheme::Mono`): laid in the ink `draw_in`
    /// is given.
    pub mono: bool,
    pixels: Vec<(u8, u8, u8, u8)>,
}

impl Rendered {
    /// Pixel (x, y): colour and cover; None outside.
    pub fn at(&self, x: u32, y: u32) -> Option<(Rgb, u8)> {
        (x < self.size && y < self.size).then(|| {
            let (r, g, b, a) = self.pixels[(y * self.size + x) as usize];
            ((r, g, b), a)
        })
    }

    /// Laid on `surface` with its top-left corner at (x, y), each pixel
    /// mixed by its cover. With `shadow`, a soft dark copy two pixels
    /// down and right first - an icon on the wallpaper stands off it.
    pub fn draw(&self, surface: &mut Surface, format: &Format, x: i32, y: i32, shadow: bool) {
        self.draw_in(surface, format, x, y, shadow, None);
    }

    /// As `draw`, a `mono` icon in `ink` (a pixel of `format`): the
    /// colour of the label beside it. An icon in colour ignores it.
    pub fn draw_in(&self, surface: &mut Surface, format: &Format, x: i32, y: i32, shadow: bool, ink: Option<u32>) {
        let ink = ink.filter(|_| self.mono);
        let black = format.pixel(0, 0, 0);
        if shadow {
            for py in 0..self.size {
                for px in 0..self.size {
                    let (_, _, _, a) = self.pixels[(py * self.size + px) as usize];
                    if a == 0 {
                        continue;
                    }
                    let (sx, sy) = (x + px as i32 + 2, y + py as i32 + 2);
                    if let Some(under) = surface.get(sx, sy) {
                        surface.put(sx, sy, format.mix(under, black, a / 3));
                    }
                }
            }
        }
        for py in 0..self.size {
            for px in 0..self.size {
                let (r, g, b, a) = self.pixels[(py * self.size + px) as usize];
                if a == 0 {
                    continue;
                }
                let (dx, dy) = (x + px as i32, y + py as i32);
                if let Some(under) = surface.get(dx, dy) {
                    surface.put(dx, dy, format.mix(under, ink.unwrap_or_else(|| format.pixel(r, g, b)), a));
                }
            }
        }
    }
}

/// Icons drawn once a size and kept: the display asks for the same few
/// again and again.
#[derive(Default)]
pub struct Icons {
    kept: Vec<Rendered>,
}

/// The most icons kept: every icon at the three sizes the desktop uses.
const ICONS_KEPT: usize = 3 * Icon::ALL.len();

impl Icons {
    pub fn new() -> Icons {
        Icons { kept: Vec::new() }
    }

    /// `icon` at `size`, drawn now if it was not kept.
    pub fn get(&mut self, icon: Icon, size: u32) -> &Rendered {
        self.get_in(icon, size, IconTheme::TheTaaJ)
    }

    /// `icon` at `size` in `theme` (`Icon::render_in`), drawn now if it
    /// was not kept.
    pub fn get_in(&mut self, icon: Icon, size: u32, theme: IconTheme) -> &Rendered {
        let size = size.clamp(1, ICON_MAX);
        let mono = theme == IconTheme::Mono;
        let at = match self.kept.iter().position(|r| r.icon == icon && r.size == size && r.mono == mono) {
            Some(at) => at,
            None => {
                if self.kept.len() >= ICONS_KEPT {
                    self.kept.remove(0);
                }
                self.kept.push(icon.render_in(size, theme));
                self.kept.len() - 1
            }
        };
        &self.kept[at]
    }

    /// All let go: the icons' theme changed.
    pub fn let_go(&mut self) {
        self.kept = Vec::new();
    }

    pub fn bytes(&self) -> usize {
        self.kept.iter().map(|r| r.pixels.capacity() * 4).sum()
    }
}

// ---------------------------------------------------------------------
// The system's text.

/// The setting that says which face the system's own text is in.
pub const CHROME_SETTING: &str = "desktop.chrome-font";

/// The faces the system's own text can be in.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Face {
    /// TheTaaJ's 5x8 bitmap font, twice its size - as it has always been
    /// (the default until the user decides, K272).
    #[default]
    Bitmap,
    /// TrueType: DejaVu Sans Mono (and DejaVu Sans for what it lacks),
    /// built into the program, drawn smoothed.
    TrueType,
}

impl Face {
    /// The value kept for it: `bitmap` or `truetype`.
    pub fn value(self) -> &'static str {
        match self {
            Face::Bitmap => "bitmap",
            Face::TrueType => "truetype",
        }
    }
}

/// A kept value, read untrusted: `bitmap` or `truetype`, blanks round it
/// allowed; anything else None, and the face stays as it is.
pub fn read_face(value: &str) -> Option<Face> {
    match value.trim_matches(|c: char| c == ' ' || c == '\t' || c == '\r' || c == '\n') {
        "bitmap" => Some(Face::Bitmap),
        "truetype" => Some(Face::TrueType),
        _ => None,
    }
}

/// The Settings window's row for the face (K272, ui-font-setting-1):
/// each button's word and the face it keeps, in the row's order.
/// The words are marked for translation (K307): shown through `intl::tr`.
pub const FACE_BUTTONS: [(&str, Face); 2] = [(intl::tr_noop!("pixel"), Face::Bitmap), (intl::tr_noop!("TrueType"), Face::TrueType)];

impl Face {
    /// Its word in the Settings window (`FACE_BUTTONS`).
    pub fn word(self) -> &'static str {
        match self {
            Face::Bitmap => intl::tr_noop!("pixel"),
            Face::TrueType => intl::tr_noop!("TrueType"),
        }
    }

    /// The `name=value` that keeps it in settingsd.
    pub fn setting(self) -> alloc::string::String {
        alloc::format!("{CHROME_SETTING}={}", self.value())
    }
}

/// The face settingsd keeps, as the Settings window shows it: none kept
/// is the default (the pixel font); a value it cannot read, None - the
/// display then keeps what it has, and the window does not guess.
pub fn kept_face(kept: Option<&str>) -> Option<Face> {
    match kept {
        None => Some(Face::default()),
        Some(text) => read_face(text),
    }
}

/// A watched change's text, `name=value`: the face read (None inside for
/// a value refused), or None for another setting.
pub fn face_changed(text: &str) -> Option<Option<Face>> {
    let (name, value) = text.split_once('=')?;
    (name == CHROME_SETTING).then(|| read_face(value))
}

/// The TrueType face's size for the system's text, in pixels per em:
/// about as tall a line as the bitmap font's at TEXT_SCALE, a character
/// 10 pixels wide where the bitmap's is 12.
pub const SANS_SIZE: u32 = 16;

/// The system's text in the face chosen: drawn, and measured so that it
/// can be centred and cut.
pub struct Chrome {
    face: Face,
    /// The built-in fonts, the first that has a character drawing it;
    /// the glyphs drawn of them, by character.
    fonts: Vec<ttf::Font<'static>>,
    kept: Vec<(char, Option<ttf::Glyph>)>,
}

/// Glyphs kept: the panel, the menu and the titles use a few dozen.
const GLYPHS_KEPT: usize = 256;

impl Chrome {
    pub fn new(face: Face) -> Chrome {
        let fonts = [ttf::embedded::MONO, ttf::embedded::SANS].into_iter().filter_map(ttf::Font::parse).collect();
        Chrome { face, fonts, kept: Vec::new() }
    }

    pub fn face(&self) -> Face {
        self.face
    }

    /// Changes the face; whether it changed.
    pub fn set_face(&mut self, face: Face) -> bool {
        let changed = self.face != face;
        self.face = face;
        changed
    }

    /// The face actually drawn in: TrueType only when the fonts could be
    /// read (they always can: a test says).
    fn sans(&self) -> bool {
        self.face == Face::TrueType && !self.fonts.is_empty()
    }

    /// A line's height: the bitmap's 16 pixels, or the sans face's.
    pub fn height(&self) -> u32 {
        if self.sans() {
            SANS_SIZE + 3
        } else {
            8 * TEXT_SCALE
        }
    }

    fn glyph(&mut self, c: char) -> Option<&ttf::Glyph> {
        let at = match self.kept.iter().position(|(k, _)| *k == c) {
            Some(at) => at,
            None => {
                let drawn = self.fonts.iter().find_map(|font| font.glyph(c).map(|glyph| (font, glyph))).and_then(|(font, glyph)| ttf::rasterise_with(font, glyph, SANS_SIZE, ttf::Render::DEFAULT));
                if self.kept.len() >= GLYPHS_KEPT {
                    self.kept.remove(0);
                }
                self.kept.push((c, drawn));
                self.kept.len() - 1
            }
        };
        self.kept[at].1.as_ref()
    }

    /// How wide `text` is drawn.
    pub fn width(&mut self, text: &str) -> u32 {
        if !self.sans() {
            return text.chars().count() as u32 * (GLYPH_WIDTH + 1) * TEXT_SCALE;
        }
        text.chars().map(|c| self.glyph(c).map_or(SANS_SIZE / 3, |glyph| glyph.advance)).sum()
    }

    /// The longest start of `text` at most `room` wide: whole characters,
    /// with "..." in place of the rest if any was cut and there is room.
    pub fn fit(&mut self, text: &str, room: u32) -> String {
        if self.width(text) <= room {
            return String::from(text);
        }
        let dots = self.width("...");
        let mut out = String::new();
        for c in text.chars() {
            let mut next = out.clone();
            next.push(c);
            if self.width(&next) + dots > room {
                break;
            }
            out = next;
        }
        if dots <= room {
            out.push_str("...");
        }
        out
    }

    /// `text` with its line's top-left at (x, y), in `colour`; the width
    /// drawn. Only the glyphs: what is behind shows through.
    pub fn draw(&mut self, surface: &mut Surface, format: &Format, x: i32, y: i32, text: &str, colour: u32) -> u32 {
        if !self.sans() {
            // The bitmap font draws ASCII. Anything else (a translation's
            // "Einstellungen für Geräte", K307) is the built-in DejaVu
            // Sans's glyph, in the bitmap's cell, its capitals' top about
            // where the bitmap's are - before i18n-1 it was a '?'. A
            // control character, or one no built-in font has, is still
            // a '?'. ASCII text is drawn as before, pixel for pixel.
            if text.is_ascii() {
                let bytes: Vec<u8> = text.bytes().map(|c| if c.is_ascii_control() { b'?' } else { c }).collect();
                return surface.text(x, y, &bytes, TEXT_SCALE, colour);
            }
            let cell = (GLYPH_WIDTH + 1) * TEXT_SCALE;
            let baseline = y + SANS_SIZE as i32 - 1;
            let mut pen = x;
            for c in text.chars() {
                let glyph = if c.is_ascii() || c.is_control() { None } else { self.glyph(c).cloned() };
                match glyph {
                    Some(glyph) => {
                        if glyph.width > 0 {
                            // Centred in the cell.
                            let left = pen + (cell as i32 - glyph.advance as i32) / 2 + glyph.left;
                            if glyph.subpixel {
                                surface.coverage_rgb(left, baseline - glyph.top, glyph.width, &glyph.coverage, colour, format);
                            } else {
                                surface.coverage(left, baseline - glyph.top, glyph.width, &glyph.coverage, colour, format);
                            }
                        }
                    }
                    None => {
                        let byte = if c.is_ascii() && !c.is_ascii_control() { c as u8 } else { b'?' };
                        surface.text(pen, y, &[byte], TEXT_SCALE, colour);
                    }
                }
                pen += cell as i32;
            }
            return (pen - x) as u32;
        }
        // The baseline: the capitals' top about where the bitmap's is.
        let baseline = y + SANS_SIZE as i32 - 1;
        let mut pen = x;
        for c in text.chars() {
            let Some(glyph) = self.glyph(c).cloned() else {
                pen += (SANS_SIZE / 3) as i32;
                continue;
            };
            if glyph.width > 0 {
                if glyph.subpixel {
                    surface.coverage_rgb(pen + glyph.left, baseline - glyph.top, glyph.width, &glyph.coverage, colour, format);
                } else {
                    surface.coverage(pen + glyph.left, baseline - glyph.top, glyph.width, &glyph.coverage, colour, format);
                }
            }
            pen += glyph.advance as i32;
        }
        (pen - x) as u32
    }
}

// ---------------------------------------------------------------------
// Shapes the server draws with.

/// `rect` filled with its corners rounded by `radius`, the corners'
/// edges smoothed against what is there.
pub fn fill_round(surface: &mut Surface, format: &Format, rect: Rect, radius: u32, colour: u32) {
    if rect.is_empty() {
        return;
    }
    let r = radius.min(rect.width / 2).min(rect.height / 2) as i32;
    if r == 0 {
        surface.fill(rect, colour);
        return;
    }
    let (w, h) = (rect.width as i32, rect.height as i32);
    // The middle band and the two side bands between the corners.
    surface.fill(Rect::new(rect.x, rect.y + r, rect.width, (h - 2 * r) as u32), colour);
    surface.fill(Rect::new(rect.x + r, rect.y, (w - 2 * r) as u32, r as u32), colour);
    surface.fill(Rect::new(rect.x + r, rect.y + h - r, (w - 2 * r) as u32, r as u32), colour);
    // The corners: each pixel's cover of a disc of radius r, from 4 x 4
    // samples.
    for cy in 0..r {
        for cx in 0..r {
            let mut covered = 0u32;
            for sy in 0..4 {
                for sx in 0..4 {
                    let dx = r as f32 - (cx as f32 + (sx as f32 + 0.5) / 4.0);
                    let dy = r as f32 - (cy as f32 + (sy as f32 + 0.5) / 4.0);
                    if dx * dx + dy * dy <= (r * r) as f32 {
                        covered += 1;
                    }
                }
            }
            if covered == 0 {
                continue;
            }
            let alpha = (covered * 255 / 16) as u8;
            for (px, py) in [(rect.x + cx, rect.y + cy), (rect.x + w - 1 - cx, rect.y + cy), (rect.x + cx, rect.y + h - 1 - cy), (rect.x + w - 1 - cx, rect.y + h - 1 - cy)] {
                if let Some(under) = surface.get(px, py) {
                    surface.put(px, py, format.mix(under, colour, alpha));
                }
            }
        }
    }
}

/// A rectangle's edge, `width` pixels in.
pub fn outline(surface: &mut Surface, rect: Rect, width: u32, colour: u32) {
    let w = width.min(rect.width).min(rect.height);
    surface.fill(Rect::new(rect.x, rect.y, rect.width, w), colour);
    surface.fill(Rect::new(rect.x, rect.y + (rect.height - w) as i32, rect.width, w), colour);
    surface.fill(Rect::new(rect.x, rect.y, w, rect.height), colour);
    surface.fill(Rect::new(rect.x + (rect.width - w) as i32, rect.y, w, rect.height), colour);
}

// ---------------------------------------------------------------------
// Window frames.

/// How far the frame's top corners are rounded (look-1: 8, was 4).
pub const FRAME_RADIUS: u32 = 8;
/// The most a theme may round them (look-1's SHAPE): the masks below
/// are made for each radius up to it.
pub const RADIUS_MAX: u32 = 8;

const R: usize = RADIUS_MAX as usize;

/// How much of pixel (i, j) of a corner's square - counted from the
/// corner, `radius` on a side - lies inside the circle of `radius`
/// round the square's far corner, of 255: 16 points a pixel (4 x 4)
/// asked, in eighths of a pixel so all is whole numbers.
const fn coverage(radius: usize, i: usize, j: usize) -> u8 {
    if radius == 0 {
        return 255;
    }
    let centre = 8 * radius as i64;
    let mut inside = 0;
    let mut k = 0;
    while k < 16 {
        let (sx, sy) = (8 * i as i64 + 2 * (k % 4) as i64 + 1, 8 * j as i64 + 2 * (k / 4) as i64 + 1);
        let (ox, oy) = (centre - sx, centre - sy);
        let reach = 8 * radius as i64;
        if ox <= 0 || oy <= 0 || ox * ox + oy * oy <= reach * reach {
            inside += 1;
        }
        k += 1;
    }
    ((inside * 255 + 8) / 16) as u8
}

/// A corner's coverage (`coverage`) for each radius up to `RADIUS_MAX`:
/// [radius][row][column], 0 outside the square. Worked out when built -
/// a frame's corners cost a lookup a pixel, not 16 samples.
const fn masks() -> [[[u8; R]; R]; R + 1] {
    let mut all = [[[0u8; R]; R]; R + 1];
    let mut radius = 1;
    while radius <= R {
        let mut j = 0;
        while j < radius {
            let mut i = 0;
            while i < radius {
                all[radius][j][i] = coverage(radius, i, j);
                i += 1;
            }
            j += 1;
        }
        radius += 1;
    }
    all
}

static CORNER_MASKS: [[[u8; R]; R]; R + 1] = masks();

/// How much of pixel (i, j) of a rounded corner - counted from the
/// corner, both under `radius` - the frame covers, of 255 (look-1).
/// 255 for radius 0, and beyond the corner's square.
pub fn corner_cover(radius: u32, i: u32, j: u32) -> u8 {
    let radius = radius.min(RADIUS_MAX);
    if i >= radius || j >= radius {
        return 255;
    }
    CORNER_MASKS[radius as usize][j as usize][i as usize]
}

/// How much of pixel (i, j) of a corner lies inside the frame's edge -
/// the circle one pixel smaller, round the same centre - of 255: the
/// part of the pixel that is the title bar, the rest of what the frame
/// covers being its edge.
fn inner_cover(radius: u32, i: u32, j: u32) -> u8 {
    if i == 0 || j == 0 {
        return 0;
    }
    corner_cover(radius - 1, i - 1, j - 1)
}

/// How round a window's top corners are drawn: `radius` (the user's,
/// FRAME_RADIUS unless a pack or `display shape` said otherwise; at most
/// RADIUS_MAX) - square when it fills a part of the screen (`fills`:
/// maximised or snapped, `Desktop::fills`) and in high contrast, where
/// nothing is mixed.
pub fn frame_radius(fills: bool, contrast: bool, radius: u32) -> u32 {
    if contrast || fills {
        0
    } else {
        radius.min(RADIUS_MAX)
    }
}

/// The corners and the shadows as settingsd keeps them (look-1's packs):
/// `CORNERS,SHADOW`, as `8,2` - the radius (0 to RADIUS_MAX) and the
/// strength (0 to 3, `compose::shadow_of`).
pub const SHAPE_SETTING: &str = "desktop.shape";
/// Today's: corners of FRAME_RADIUS, shadows as they were.
pub const SHAPE_DEFAULT: (u8, u8) = (FRAME_RADIUS as u8, 2);

/// The kept value read untrusted: two numbers in range and a comma,
/// nothing else (spaces round it allowed).
pub fn read_shape(value: &str) -> Option<(u8, u8)> {
    let (corners, shadow) = value.trim().split_once(',')?;
    let number = |text: &str, most: u32| -> Option<u8> {
        let text = text.trim();
        (!text.is_empty() && text.len() <= 2 && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse::<u32>().ok()).flatten().filter(|&n| n <= most).map(|n| n as u8)
    };
    Some((number(corners, RADIUS_MAX)?, number(shadow, 3)?))
}

/// The value kept for `shape`.
pub fn shape_value((corners, shadow): (u8, u8)) -> alloc::string::String {
    alloc::format!("{corners},{shadow}")
}

/// A watched change's text, `name=value`: the shape read (None inside
/// for a value refused), if it is this setting's.
pub fn changed_shape(text: &str) -> Option<Option<(u8, u8)>> {
    let (name, value) = text.split_once('=')?;
    (name == SHAPE_SETTING).then(|| read_shape(value))
}

/// Draws a window's frame - its edge, the title bar (a gentle gradient,
/// the title centred), the minimise, maximise and close buttons - with
/// the screen's (0, 0) at (`dx`, `dy`) of `surface`. Not the content:
/// that is the program's. The top corners are rounded by `radius`
/// (`frame_radius`), anti-aliased: what is behind shows through them,
/// as it was drawn before the frame, and is mixed with their edge.
#[allow(clippy::too_many_arguments)]
pub fn draw_frame(surface: &mut Surface, window: &Window, focused: bool, radius: u32, theme: &Theme, chrome: &mut Chrome, format: &Format, dx: i32, dy: i32) {
    let frame = window.frame().offset(dx, dy);
    let bar = window.title_bar().offset(dx, dy);
    let edge = if focused { theme.frame_focused } else { theme.border };
    let b = crate::desktop::BORDER;
    // The edge round the content and the title bar: four strips, not a
    // filled rectangle - what is inside is drawn by others.
    surface.fill(Rect::new(frame.x, frame.y + (frame.height - b) as i32, frame.width, b), edge);
    let radius = radius.min(RADIUS_MAX).min(frame.width / 2).min((bar.y + bar.height as i32 - frame.y).max(0) as u32);
    surface.fill(Rect::new(frame.x, frame.y + radius as i32, b, frame.height - radius), edge);
    surface.fill(Rect::new(frame.x + (frame.width - b) as i32, frame.y + radius as i32, b, frame.height - radius), edge);
    // The title bar, its top row the edge's: a vertical gradient from a
    // shade lighter to the bar's colour, so it does not look flat.
    let (top, bottom) = if focused { (theme.title_focused_top, theme.title_focused) } else { (theme.title_unfocused_top, theme.title_unfocused) };
    let band = Rect::new(frame.x, frame.y, frame.width, (bar.y + bar.height as i32 - frame.y).max(0) as u32);
    for row in 0..band.height {
        let share = (row * 255 / band.height.saturating_sub(1).max(1)) as u8;
        let colour = if row == 0 { edge } else { format.mix(top, bottom, share) };
        let y = band.y + row as i32;
        if row >= radius {
            surface.fill(Rect::new(band.x, y, band.width, 1), colour);
            // The edge's pixel at each end of the row.
            if row > 0 {
                surface.put(band.x, y, edge);
                surface.put(band.x + band.width as i32 - 1, y, edge);
            }
            continue;
        }
        // In the corners' rows: the middle one colour, each corner's
        // pixels by its mask - the edge's ring (the mask one pixel in)
        // mixed into the row's colour, then the whole over what is
        // behind by how much of the pixel the frame covers.
        let r = radius as i32;
        surface.fill(Rect::new(band.x + r, y, band.width - 2 * radius, 1), colour);
        for i in 0..radius {
            let cover = corner_cover(radius, i, row);
            if cover == 0 {
                continue;
            }
            let ring = if row == 0 || radius < 2 { 0 } else { inner_cover(radius, i, row) };
            let own = format.mix(edge, colour, ring);
            for x in [band.x + i as i32, band.x + band.width as i32 - 1 - i as i32] {
                if let Some(behind) = surface.get(x, y) {
                    surface.put(x, y, format.mix(behind, own, cover));
                }
            }
        }
    }
    // The buttons: close a red square with a white cross, minimise and
    // maximise their marks on a square a shade darker than the bar.
    let ink = if focused { theme.title_text } else { theme.title_text_unfocused };
    let face = if focused { theme.title_button } else { theme.title_button_unfocused };
    if let Some(minimise) = window.minimise_box() {
        let m = minimise.offset(dx, dy);
        fill_round(surface, format, m, 3, face);
        surface.fill(Rect::new(m.x + 3, m.y + m.height as i32 - 5, m.width - 6, 2), ink);
    }
    if let Some(maximise) = window.maximise_box() {
        let m = maximise.offset(dx, dy);
        fill_round(surface, format, m, 3, face);
        let square = |surface: &mut Surface, r: Rect| {
            surface.fill(Rect::new(r.x, r.y, r.width, 2), ink);
            surface.fill(Rect::new(r.x, r.y + r.height as i32 - 1, r.width, 1), ink);
            surface.fill(Rect::new(r.x, r.y, 1, r.height), ink);
            surface.fill(Rect::new(r.x + r.width as i32 - 1, r.y, 1, r.height), ink);
        };
        if window.maximised.is_some() {
            square(surface, Rect::new(m.x + 5, m.y + 3, m.width - 8, m.height - 8));
            square(surface, Rect::new(m.x + 3, m.y + 5, m.width - 8, m.height - 8));
        } else {
            square(surface, Rect::new(m.x + 3, m.y + 3, m.width - 6, m.height - 6));
        }
    }
    if let Some(close) = window.close_box() {
        let c = close.offset(dx, dy);
        fill_round(surface, format, c, 3, theme.close);
        // An x two pixels thick, inset by 4.
        for n in 4..c.width as i32 - 4 {
            for (x, y) in [(c.x + n, c.y + n), (c.x + c.width as i32 - 1 - n, c.y + n)] {
                surface.put(x, y, theme.close_mark);
                surface.put(x + 1, y, theme.close_mark);
            }
        }
    }
    // The title, centred in the room left of the buttons (and as far
    // from the bar's left end), cut to fit with "...".
    let right = window.minimise_box().or(window.maximise_box()).or(window.close_box()).map_or(bar.x + bar.width as i32, |first| first.x + dx);
    let room = (right - bar.x).max(0) as u32;
    let room = room.saturating_sub(2 * TITLE_PAD);
    let title = String::from_utf8_lossy(window.title()).into_owned();
    let shown = chrome.fit(&title, room);
    let width = chrome.width(&shown);
    // Centred on the whole bar when that leaves it clear of the buttons;
    // else left, after the padding.
    let centred = bar.x + (bar.width.saturating_sub(width) / 2) as i32;
    let x = if centred + width as i32 + TITLE_PAD as i32 <= right { centred.max(bar.x + TITLE_PAD as i32) } else { bar.x + TITLE_PAD as i32 };
    let y = bar.y + (TITLE_HEIGHT.saturating_sub(chrome.height()) / 2) as i32;
    chrome.draw(surface, format, x, y, &shown, ink);
}

/// The space between a title and the title bar's ends.
pub const TITLE_PAD: u32 = 8;

// ---------------------------------------------------------------------
// The panel.

/// How the panel draws a task button.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Task {
    pub focused: bool,
    pub minimised: bool,
    pub attention: bool,
    /// The pointer is over it.
    pub hover: bool,
}

/// The size of the panel's icons: in the start button, the task buttons,
/// the menu's rows.
pub const PANEL_ICON: u32 = 20;
/// The menu's icons.
pub const MENU_ICON: u32 = 24;

/// A task button (K40) at `rect` (moved by dx, dy) on the panel: the
/// window's icon and title; the focused window's on a lighter face with
/// the accent along its foot, a minimised one's title dimmer, one asking
/// for attention (K126) with the alert colour along its foot instead.
#[allow(clippy::too_many_arguments)]
pub fn draw_task(surface: &mut Surface, format: &Format, rect: Rect, title: &str, icon: Option<&Rendered>, task: Task, theme: &Theme, chrome: &mut Chrome, dx: i32, dy: i32) {
    let rect = rect.offset(dx, dy);
    let face = Rect::new(rect.x, rect.y + 4, rect.width, rect.height.saturating_sub(8));
    if task.focused {
        fill_round(surface, format, face, 4, theme.band_active);
    } else if task.hover {
        fill_round(surface, format, face, 4, theme.band_hover);
    }
    let foot = Rect::new(face.x + 6, face.y + face.height as i32 - 3, face.width.saturating_sub(12), 3);
    if task.attention && !task.focused {
        surface.fill(foot, theme.close);
    } else if task.focused {
        surface.fill(foot, theme.focus);
    } else if task.minimised {
        surface.fill(Rect::new(foot.x + foot.width as i32 / 3, foot.y + 1, foot.width / 3, 2), theme.band_muted);
    }
    let mut x = face.x + 8;
    if let Some(icon) = icon.filter(|_| face.width >= PANEL_ICON + 24) {
        icon.draw_in(surface, format, x, face.y + (face.height.saturating_sub(icon.size) / 2) as i32 - 1, false, Some(task_ink(task, theme)));
        x += (icon.size + 6) as i32;
    }
    let room = (face.x + face.width as i32 - 6 - x).max(0) as u32;
    let shown = chrome.fit(title, room);
    let ink = task_ink(task, theme);
    let y = face.y + (face.height.saturating_sub(chrome.height()) / 2) as i32 - 1;
    chrome.draw(surface, format, x, y, &shown, ink);
}

/// The start button (K119's menu button) at `rect`: TheTaaJ's mark and
/// name on the accent, a shade darker while the menu is open or the
/// pointer is over it.
#[allow(clippy::too_many_arguments)]
pub fn draw_start(surface: &mut Surface, format: &Format, rect: Rect, logo: &Rendered, open: bool, hover: bool, theme: &Theme, chrome: &mut Chrome, dx: i32, dy: i32) {
    let rect = rect.offset(dx, dy);
    let face = Rect::new(rect.x + 4, rect.y + 4, rect.width.saturating_sub(8), rect.height.saturating_sub(8));
    let colour = if open || hover { theme.start_pressed } else { theme.start };
    fill_round(surface, format, face, 6, colour);
    let x = face.x + 6;
    // The mark on its own amber square shows only as its navy shapes on
    // the button's amber.
    logo.draw(surface, format, x, face.y + (face.height.saturating_sub(logo.size) / 2) as i32, false);
    let text_x = x + logo.size as i32 + 6;
    let room = (face.x + face.width as i32 - 4 - text_x).max(0) as u32;
    let shown = chrome.fit("TheTaaJ", room);
    let y = face.y + (face.height.saturating_sub(chrome.height()) / 2) as i32;
    chrome.draw(surface, format, text_x, y, &shown, theme.start_text);
}

/// The battery the panel's power indicator draws (power-watch-1): this
/// wide with its nub, this tall - the body 22 by 12, its outline 1
/// pixel, then a gap of 1, the inside 18 by 8; the nub 2 by 6 at its
/// right, mid-height.
pub const BATTERY_WIDTH: u32 = 24;
pub const BATTERY_HEIGHT: u32 = 12;
/// The inside's width: what `Power::filled` shares out.
pub const BATTERY_INSIDE: u32 = 18;
/// The bolt over a charging battery's inside, 6 pixels a row (bit 5 the
/// left), 8 rows: the inside's height, centred across.
const BOLT: [u8; 8] = [0b000011, 0b000110, 0b001100, 0b011111, 0b111110, 0b001100, 0b011000, 0b110000];

/// The panel's power indicator (K159, power-watch-1) at `rect`, drawn as
/// the clock beside it is (ui-polish-1): a battery, filled to the charge
/// - in the alert colour when low on the battery - with a bolt through
/// it while charging (`band`'s colour over the fill, `ink`'s over the
/// rest, so that it shows across both); then the charge in the panel's
/// face, and the label (AC, LOW) small after it, muted as "UTC" is -
/// LOW in the alert colour. Nothing before a charge is told.
#[allow(clippy::too_many_arguments)]
pub fn draw_power(surface: &mut Surface, format: &Format, rect: Rect, power: &crate::desktop::Power, band: u32, ink: u32, theme: &Theme, chrome: &mut Chrome, dx: i32, dy: i32) {
    let Some((digits, n, label)) = power.text() else { return };
    let rect = rect.offset(dx, dy);
    let (x, y) = (rect.x + 2, rect.y + (rect.height.saturating_sub(BATTERY_HEIGHT) / 2) as i32);
    let body = Rect::new(x, y, BATTERY_WIDTH - 2, BATTERY_HEIGHT);
    outline(surface, body, 1, ink);
    surface.fill(Rect::new(body.x + body.width as i32, y + 3, 2, BATTERY_HEIGHT - 6), ink);
    let inside = Rect::new(x + 2, y + 2, BATTERY_INSIDE, BATTERY_HEIGHT - 4);
    let filled = power.filled(BATTERY_INSIDE);
    let fill = if power.low() { theme.close } else { ink };
    surface.fill(Rect::new(inside.x, inside.y, filled, inside.height), fill);
    if power.supply() == crate::desktop::Supply::Charging {
        let left = inside.x + (BATTERY_INSIDE as i32 - 6) / 2;
        for (row, bits) in BOLT.iter().enumerate() {
            for column in 0..6 {
                if bits & (0b100000 >> column) != 0 {
                    let at = left + column;
                    let over_fill = at < inside.x + filled as i32;
                    surface.fill(Rect::new(at, inside.y + row as i32, 1, 1), if over_fill { band } else { ink });
                }
            }
        }
    }
    let text_x = x + (BATTERY_WIDTH + 6) as i32;
    let text_y = rect.y + (rect.height.saturating_sub(chrome.height()) / 2) as i32;
    let shown = core::str::from_utf8(&digits[..n]).unwrap_or("");
    let width = chrome.draw(surface, format, text_x, text_y, shown, ink);
    if !label.is_empty() {
        let colour = if power.low() { theme.close } else { theme.band_muted };
        surface.text(text_x + width as i32 + 6, rect.y + rect.height as i32 / 2, label, 1, colour);
    }
}

/// What a row of the menu shows.
pub struct Row<'a> {
    pub label: &'a str,
    pub icon: Option<&'a Rendered>,
    /// The digit that chooses it (1 to 9), if any.
    pub digit: Option<u8>,
    /// Chosen by the keys or under the pointer.
    pub lit: bool,
    /// The first of a group, and the group's name: a line above it.
    pub group: Option<&'a str>,
}

/// A task's label's colour - and its `mono` icon's (look-2).
fn task_ink(task: Task, theme: &Theme) -> u32 {
    match (task.focused, task.minimised) {
        (true, _) => theme.band_active_text,
        (false, true) => theme.band_muted,
        (false, false) => theme.band_text,
    }
}

/// One row of the menu (K119) at `rect`: its icon, its label, the digit
/// that chooses it in a muted colour at the right; lit (chosen, or under
/// the pointer) on the highlight with the accent along its left side.
#[allow(clippy::too_many_arguments)]
pub fn draw_menu_row(surface: &mut Surface, format: &Format, rect: Rect, row: &Row, theme: &Theme, chrome: &mut Chrome, dx: i32, dy: i32) {
    let rect = rect.offset(dx, dy);
    surface.fill(rect, theme.menu);
    // A group's first row: a line above it (the screen reader says the
    // group's name).
    if row.group.is_some() {
        surface.fill(Rect::new(rect.x + 8, rect.y, rect.width.saturating_sub(16), 1), theme.menu_line);
    }
    if row.lit {
        let lit = Rect::new(rect.x + 4, rect.y + 2, rect.width.saturating_sub(8), rect.height.saturating_sub(4));
        fill_round(surface, format, lit, 4, theme.menu_lit);
        surface.fill(Rect::new(lit.x, lit.y + 4, 3, lit.height.saturating_sub(8)), theme.focus);
    }
    let mut x = rect.x + 12;
    if let Some(icon) = row.icon {
        let ink = if row.lit { theme.menu_lit_text } else { theme.menu_text };
        icon.draw_in(surface, format, x, rect.y + (rect.height.saturating_sub(icon.size) / 2) as i32, false, Some(ink));
        x += (icon.size + 10) as i32;
    }
    let digit_room = if row.digit.is_some() { 24 } else { 0 };
    let room = (rect.x + rect.width as i32 - 8 - digit_room - x).max(0) as u32;
    let shown = chrome.fit(row.label, room);
    let y = rect.y + (rect.height.saturating_sub(chrome.height()) / 2) as i32;
    chrome.draw(surface, format, x, y, &shown, if row.lit { theme.menu_lit_text } else { theme.menu_text });
    if let Some(digit) = row.digit {
        let text = [b'0' + digit % 10];
        surface.text(rect.x + rect.width as i32 - 18, rect.y + (rect.height.saturating_sub(16) / 2) as i32, &text, TEXT_SCALE, theme.menu_muted);
    }
}

/// The desk's own menu (desktop-basics-1) as the panel's menu is drawn:
/// its rows, the chosen one lit. `by_name`: how the icons are now
/// (Arrange's label).
pub fn draw_desk_menu(surface: &mut Surface, format: &Format, menu: &crate::deskmenu::DeskMenu, by_name: bool, theme: &Theme, chrome: &mut Chrome, dx: i32, dy: i32) {
    let whole = menu.area().offset(dx, dy);
    surface.fill(whole, theme.menu);
    outline(surface, whole, 1, theme.menu_line);
    let chosen = menu.chosen();
    for (item, rect) in menu.rows() {
        let row = Row { label: item.label(by_name), icon: None, digit: None, lit: chosen == Some(item), group: None };
        draw_menu_row(surface, format, rect, &row, theme, chrome, dx, dy);
    }
}

/// A button of the power group's question: rounded, its label in the
/// middle; the focused one's face the accent (its ink on it), with a
/// ring in `focus`.
fn draw_question_button(surface: &mut Surface, format: &Format, rect: Rect, label: &str, focused: bool, theme: &Theme, chrome: &mut Chrome) {
    fill_round(surface, format, rect, 4, if focused { theme.title_focused } else { theme.button });
    if focused {
        outline(surface, Rect::new(rect.x - 2, rect.y - 2, rect.width + 4, rect.height + 4), 1, theme.focus);
    } else {
        outline(surface, rect, 1, theme.button_edge);
    }
    let shown = chrome.fit(label, rect.width.saturating_sub(12));
    let width = chrome.width(&shown);
    let x = rect.x + (rect.width.saturating_sub(width) / 2) as i32;
    let y = rect.y + (rect.height.saturating_sub(chrome.height()) / 2) as i32;
    // The focused face is the accent: its own ink (look-1; the menu's
    // lit text was cream on the amber, 1.9:1).
    chrome.draw(surface, format, x, y, &shown, if focused { theme.title_text } else { theme.button_text });
}

/// The power group's question (desktop-basics-1) at `layout`: a box in
/// the menu's colours, its heading, what is lost, and the two buttons.
pub fn draw_question(surface: &mut Surface, format: &Format, ask: &crate::deskmenu::Confirm, layout: &crate::deskmenu::Layout, theme: &Theme, chrome: &mut Chrome, dx: i32, dy: i32) {
    let panel = layout.panel.offset(dx, dy);
    surface.fill(panel, theme.menu);
    outline(surface, panel, 1, theme.menu_line);
    surface.fill(Rect::new(panel.x, panel.y, panel.width, 3), theme.focus);
    let margin = crate::deskmenu::MARGIN as i32;
    let room = panel.width.saturating_sub(2 * crate::deskmenu::MARGIN);
    let line = chrome.height() as i32 + 8;
    let heading = chrome.fit(ask.title(), room);
    chrome.draw(surface, format, panel.x + margin, panel.y + margin + 4, &heading, theme.menu_text);
    let (first, second) = ask.detail_lines();
    let first = chrome.fit(&first, room);
    chrome.draw(surface, format, panel.x + margin, panel.y + margin + 4 + line + 6, &first, theme.menu_muted);
    if let Some(second) = second {
        let second = chrome.fit(&second, room);
        chrome.draw(surface, format, panel.x + margin, panel.y + margin + 4 + 2 * line + 6, &second, theme.menu_muted);
    }
    let yes = layout.yes.offset(dx, dy);
    let no = layout.no.offset(dx, dy);
    draw_question_button(surface, format, yes, ask.action(), ask.yes_focused(), theme, chrome);
    draw_question_button(surface, format, no, intl::tr!("Cancel"), !ask.yes_focused(), theme, chrome);
}

// ---------------------------------------------------------------------
// The desktop's icons.

/// A desktop icon's picture, square.
pub const DESK_ICON: u32 = 48;
/// The cell each takes: the picture above its label.
pub const DESK_CELL_WIDTH: u32 = 124;
pub const DESK_CELL_HEIGHT: u32 = 88;
/// From the screen's left edge and the panel's foot to the first cell.
pub const DESK_MARGIN: u32 = 8;
/// How wide the column of icons is, its margins included: what a window
/// placed beside it keeps clear of.
pub const DESK_COLUMN: u32 = DESK_MARGIN + DESK_CELL_WIDTH + DESK_MARGIN;
/// Two presses on one icon within this long open it.
pub const DOUBLE_PRESS_MS: u64 = 500;

/// The cells of `count` icons on a desk below the panel (`desk`: the
/// screen under the panel), one under the other from its top-left; a
/// column that is full goes on in the next to its right. As many as fit.
pub fn desk_cells(desk: Rect, count: usize) -> Vec<Rect> {
    let rows = desk.height.saturating_sub(2 * DESK_MARGIN) / DESK_CELL_HEIGHT;
    let columns = desk.width.saturating_sub(2 * DESK_MARGIN) / DESK_CELL_WIDTH;
    if rows == 0 || columns == 0 {
        return Vec::new();
    }
    (0..count.min((rows * columns) as usize))
        .map(|n| {
            let (column, row) = (n as u32 / rows, n as u32 % rows);
            Rect::new(desk.x + (DESK_MARGIN + column * DESK_CELL_WIDTH) as i32, desk.y + (DESK_MARGIN + row * DESK_CELL_HEIGHT) as i32, DESK_CELL_WIDTH, DESK_CELL_HEIGHT)
        })
        .collect()
}

/// Whether Super+D gives the keys to the desk's icons (ui-polish-1):
/// not over a window covering the screen (a game, the lock), nor with
/// the menu open, and only when the first icon is on the screen and
/// bare - keys taken by an icon no one sees would look like typing gone
/// dead. Refused, the key is the window's.
pub fn desk_takes_keys(fullscreen: bool, menu_open: bool, first_bare: bool) -> bool {
    !fullscreen && !menu_open && first_bare
}

/// How many cells a column holds on `desk`.
pub fn desk_rows(desk: Rect) -> usize {
    (desk.height.saturating_sub(2 * DESK_MARGIN) / DESK_CELL_HEIGHT) as usize
}

/// Where a cell's picture goes, and its label's line.
pub fn desk_parts(cell: Rect) -> (Rect, Rect) {
    let picture = Rect::new(cell.x + ((cell.width - DESK_ICON) / 2) as i32, cell.y + 6, DESK_ICON, DESK_ICON);
    let label = Rect::new(cell.x + 1, picture.y + DESK_ICON as i32 + 6, cell.width - 2, 18);
    (picture, label)
}

/// What a press did to the desktop's icons.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Press {
    /// Not on one, and none was chosen: nothing.
    Nothing,
    /// The icon is chosen now (and has the keys).
    Chosen(usize),
    /// The second press on a chosen icon, soon enough: open it.
    Open(usize),
    /// A press off the icons: none is chosen now.
    Cleared,
}

/// What a key does to them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    /// Enter or space: open the chosen one.
    Open,
    /// Escape: the keys go back to the window that had them.
    Leave,
    /// A letter: the next icon whose label starts with it.
    Letter(u8),
}

/// What a key did.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Keyed {
    /// Another icon is chosen.
    Chosen(usize),
    /// Open this one.
    Open(usize),
    /// None chosen, the keys given back.
    Left,
    /// Nothing changed.
    Same,
}

/// The desktop's icons' state: which is chosen, and the last press.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct DeskIcons {
    chosen: Option<usize>,
    /// The icon pressed last and when (ms): a second press on it within
    /// DOUBLE_PRESS_MS opens it.
    last: Option<(usize, u64)>,
}

impl DeskIcons {
    pub fn new() -> DeskIcons {
        DeskIcons { chosen: None, last: None }
    }

    /// The chosen icon: while there is one, the icons have the keys.
    pub fn chosen(&self) -> Option<usize> {
        self.chosen
    }

    /// A left press on the desk, on icon `on` (None: off them) at `now`.
    pub fn press(&mut self, on: Option<usize>, now: u64) -> Press {
        match on {
            Some(n) => {
                let again = self.last.is_some_and(|(last, at)| last == n && now.saturating_sub(at) <= DOUBLE_PRESS_MS);
                self.chosen = Some(n);
                if again {
                    // A third press is a first again, not another open.
                    self.last = None;
                    Press::Open(n)
                } else {
                    self.last = Some((n, now));
                    Press::Chosen(n)
                }
            }
            None => {
                self.last = None;
                if self.chosen.take().is_some() {
                    Press::Cleared
                } else {
                    Press::Nothing
                }
            }
        }
    }

    /// Chooses icon `n` by keys (Super+D, say): the icons have the keys.
    pub fn choose(&mut self, n: usize) {
        self.chosen = Some(n);
        self.last = None;
    }

    /// None chosen: a window took the keys, or the icons went.
    pub fn clear(&mut self) -> bool {
        self.last = None;
        self.chosen.take().is_some()
    }

    /// A key, with `count` icons in columns of `rows`; `labels` for a
    /// letter's search.
    pub fn key<S: AsRef<str>>(&mut self, key: Key, count: usize, rows: usize, labels: &[S]) -> Keyed {
        let Some(at) = self.chosen.filter(|&n| n < count) else {
            // Its icons gone since: nothing to move from.
            return if self.clear() { Keyed::Left } else { Keyed::Same };
        };
        let rows = rows.max(1);
        let to = match key {
            Key::Up => at.checked_sub(1),
            Key::Down => Some(at + 1).filter(|&n| n < count),
            Key::Left => at.checked_sub(rows),
            Key::Right => Some(at + rows).filter(|&n| n < count),
            Key::Home => Some(0),
            Key::End => Some(count - 1),
            Key::Open => return Keyed::Open(at),
            Key::Leave => {
                self.clear();
                return Keyed::Left;
            }
            Key::Letter(letter) => {
                // The label's first letter or digit (K307: a translated
                // label may start with a bracket, the pseudo-locale's).
                let letter = char::from(letter.to_ascii_lowercase());
                (1..=count).map(|step| (at + step) % count).find(|&n| labels.get(n).and_then(|label| label.as_ref().chars().find(|c| c.is_alphanumeric())).is_some_and(|first| first.to_lowercase().eq(core::iter::once(letter))))
            }
        };
        match to {
            Some(n) if n != at => {
                self.chosen = Some(n);
                self.last = None;
                Keyed::Chosen(n)
            }
            _ => Keyed::Same,
        }
    }
}

/// One desktop icon drawn in `cell` (moved by dx, dy): its picture with
/// a soft shadow, its label under it with a dark edge so it reads on any
/// wallpaper; chosen, both on a translucent highlight.
#[allow(clippy::too_many_arguments)]
pub fn draw_desk_icon(surface: &mut Surface, format: &Format, cell: Rect, label: &str, icon: &Rendered, chosen: bool, theme: &Theme, chrome: &mut Chrome, dx: i32, dy: i32) {
    let cell = cell.offset(dx, dy);
    let (picture, line) = desk_parts(cell);
    // Ten of the bitmap font's letters fit ("Calculator").
    let shown = chrome.fit(label, line.width.saturating_sub(2));
    let width = chrome.width(&shown);
    if chosen {
        // The highlight: the theme's selection, mixed over the desk.
        let lit = Rect::new(cell.x + 4, cell.y + 2, cell.width - 8, cell.height - 4);
        for y in lit.y..lit.y + lit.height as i32 {
            for x in lit.x..lit.x + lit.width as i32 {
                if let Some(under) = surface.get(x, y) {
                    surface.put(x, y, format.mix(under, theme.desk_chosen, 110));
                }
            }
        }
        // Two pixels: the mix alone barely shows on high contrast's black.
        outline(surface, lit, 2, theme.focus);
    }
    icon.draw(surface, format, picture.x, picture.y, true);
    let x = line.x + (line.width.saturating_sub(width) / 2) as i32;
    let y = line.y + (line.height.saturating_sub(chrome.height()) / 2) as i32;
    // The edge: the label once in the shadow's colour a pixel down and
    // right, then itself.
    chrome.draw(surface, format, x + 1, y + 1, &shown, theme.desk_text_shadow);
    chrome.draw(surface, format, x, y, &shown, theme.desk_text);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::Desktop;

    const F: Format = Format::XRGB8888;

    fn theme() -> Theme {
        Theme::new(F)
    }

    #[test]
    fn the_wallpaper_runs_from_navy_to_teal_with_no_steps() {
        let wall = Wallpaper::new(1024, 728, Shade::Dark);
        let near = |a: Rgb, b: Rgb, by: u8| a.0.abs_diff(b.0) <= by && a.1.abs_diff(b.1) <= by && a.2.abs_diff(b.2) <= by;
        // The top left is the scheme's first colour, give or take the
        // cool glow there; the bottom right warmed by the amber glow.
        let corner = wall.rgb(0, 0);
        assert!(corner.2 > corner.0 && corner.1 < 0x40, "{corner:?}");
        let far = wall.rgb(1023, 727);
        assert!(far.0 > DARK.to.0 + 20, "the warm glow at the bottom right: {far:?}");
        // The middle between them in colour.
        let middle = wall.rgb(512, 364);
        assert!(middle.2 > 0x30 && middle.2 < 0x70, "{middle:?}");
        // No step bigger than 3 in any channel between neighbours: the
        // dither and the gradient's slowness.
        for y in (0..728).step_by(7) {
            for x in 0..1023 {
                let (a, b) = (wall.rgb(x, y), wall.rgb(x + 1, y));
                assert!(near(a, b, 3), "({x}, {y}): {a:?} then {b:?}");
            }
        }
        for x in (0..1024).step_by(13) {
            for y in 0..727 {
                let (a, b) = (wall.rgb(x, y), wall.rgb(x, y + 1));
                assert!(near(a, b, 3), "({x}, {y}): {a:?} over {b:?}");
            }
        }
    }

    #[test]
    fn the_wallpaper_is_never_the_pointers_white_nor_the_terminals_text() {
        for shade in [Shade::Dark, Shade::Light] {
            let wall = Wallpaper::new(640, 400, shade);
            for y in (0..400).step_by(3) {
                for x in (0..640).step_by(3) {
                    let (r, g, b) = wall.rgb(x, y);
                    assert_ne!((r, g, b), (0xFF, 0xFF, 0xFF));
                    let near = |c: u8, want: u8| c.abs_diff(want) <= 8;
                    assert!(!(near(r, 0xE0) && near(g, 0xE8) && near(b, 0xF0)), "{shade:?} ({x}, {y})");
                }
            }
        }
    }

    #[test]
    fn a_row_is_the_pixels_one_at_a_time_and_outside_is_the_edge() {
        let wall = Wallpaper::new(300, 200, Shade::Light);
        let mut out = vec![0u32; 50];
        wall.row(100, 50, &mut out, &F);
        for (n, &pixel) in out.iter().enumerate() {
            let (r, g, b) = wall.rgb(100 + n as u32, 50);
            assert_eq!(pixel, F.pixel(r, g, b));
        }
        assert_eq!(wall.rgb(5000, 199), wall.rgb(299, 199));
        assert_eq!(wall.size(), (300, 200));
        // A desk of nothing still draws (one pixel).
        assert_eq!(Wallpaper::new(0, 0, Shade::Dark).size(), (1, 1));
        // Light is light.
        let (r, g, b) = wall.rgb(10, 10);
        assert!(r > 0xC0 && g > 0xC0 && b > 0xC0);
    }

    #[test]
    fn every_icon_draws_something_inside_its_square_with_smooth_edges() {
        for icon in Icon::ALL {
            for size in [16, 20, 24, 48] {
                let drawn = icon.render(size);
                let covered = (0..size).flat_map(|y| (0..size).map(move |x| (x, y))).filter(|&(x, y)| drawn.at(x, y).is_some_and(|(_, a)| a > 0)).count();
                assert!(covered as u32 > size * size / 6, "{icon:?} at {size}: only {covered} pixels");
                // Some partly covered pixels: the edges are smoothed.
                let partial = (0..size).flat_map(|y| (0..size).map(move |x| (x, y))).filter(|&(x, y)| drawn.at(x, y).is_some_and(|(_, a)| a > 0 && a < 255)).count();
                assert!(partial > 0, "{icon:?} at {size}: no smoothed edge");
                assert_eq!(drawn.at(size, 0), None);
            }
        }
    }

    #[test]
    fn icons_are_named_and_found_by_program() {
        for icon in Icon::ALL {
            assert_eq!(Icon::named(icon.name()), Some(icon));
        }
        assert_eq!(Icon::named("Terminal"), None, "names are exact");
        assert_eq!(Icon::named(""), None);
        assert_eq!(Icon::of_program("fileman"), Icon::Files);
        assert_eq!(Icon::of_program("netsurf"), Icon::Browser);
        assert_eq!(Icon::of_program("pcounter"), Icon::Counter);
        assert_eq!(Icon::of_program("greet"), Icon::App);
    }

    #[test]
    fn a_hole_takes_away_what_is_under_it() {
        // The gear's middle, and the palette's thumb hole: not covered.
        let gear = Icon::Settings.render(64);
        assert_eq!(gear.at(32, 32).map(|(_, a)| a), Some(0));
        assert_eq!(gear.at(32, 16).map(|(_, a)| a), Some(255), "the gear's body");
        let palette = Icon::Paint.render(64);
        assert_eq!(palette.at(42, 45).map(|(_, a)| a), Some(0));
    }

    #[test]
    fn an_icon_is_drawn_over_what_is_there_and_cut_to_the_surface() {
        let mut pixels = vec![0x123456u32; 40 * 40];
        let mut surface = Surface::new(&mut pixels, 40, 40, 40).unwrap();
        let drawn = Icon::Counter.render(24);
        drawn.draw(&mut surface, &F, 10, 10, true);
        // Its middle: the counter's cream plus.
        let (r, g, b) = CREAM;
        assert_eq!(surface.get(10 + 12, 10 + 9), Some(F.pixel(r, g, b)));
        // A corner it does not cover: as it was.
        assert_eq!(surface.get(10, 10), Some(0x123456));
        // Far from it, untouched.
        assert_eq!(surface.get(5, 5), Some(0x123456));
        // Past the surface's edge: cut, not wrapped.
        drawn.draw(&mut surface, &F, 30, 30, true);
        assert_eq!(surface.get(0, 0), Some(0x123456));
    }

    #[test]
    fn mono_icons_are_coverage_with_holes_in_the_label_s_ink_readable_in_every_state() {
        use crate::toolkit::Theme;
        let format = Format::XRGB8888;
        let mut themes = alloc::vec![Theme::high_contrast(format)];
        for base in [Theme::new(format), Theme::light(format)] {
            themes.push(base);
            for (_, accent) in crate::accent::PALETTE {
                themes.push(base.accented(format, accent));
            }
        }
        for theme in &themes {
            // Every state a task's and a menu row's label (and so its
            // `mono` icon) is drawn in, on what it is drawn on: 3:1 or
            // more (WCAG 1.4.11).
            let mut pairs = alloc::vec![(theme.menu, theme.menu_text), (theme.menu_lit, theme.menu_lit_text)];
            for focused in [false, true] {
                for minimised in [false, true] {
                    for hover in [false, true] {
                        let task = Task { focused, minimised, hover, attention: false };
                        let under = if focused { theme.band_active } else if hover { theme.band_hover } else { theme.band };
                        pairs.push((under, task_ink(task, theme)));
                    }
                }
            }
            for (under, ink) in pairs {
                assert!(crate::accent::ratio(under, ink) >= 300, "{:06x} on {:06x}: {}", ink, under, crate::accent::ratio(under, ink));
            }
        }
        // Coverage, white (laid in the ink), with holes.
        let count = |r: &Rendered| (0..32 * 32).filter(|n| r.at(n % 32, n / 32).unwrap().1 > 0).count();
        for icon in Icon::ALL {
            let mono = icon.render_in(32, IconTheme::Mono);
            assert!(mono.mono && !icon.render(32).mono);
            assert!(count(&mono) > 32, "{icon:?} drawn");
            for n in 0..32 * 32 {
                let (colour, cover) = mono.at(n % 32, n / 32).unwrap();
                assert!(cover == 0 || colour == (0xFF, 0xFF, 0xFF), "{icon:?}");
            }
        }
        assert!(count(&Icon::Terminal.render_in(32, IconTheme::Mono)) < count(&Icon::Terminal.render(32)), "the screen a hole");
        // Laid in the ink given; an icon in colour keeps its own.
        let mut pixels = alloc::vec![0u32; 32 * 32];
        Icon::Files.render_in(32, IconTheme::Mono).draw_in(&mut Surface::new(&mut pixels, 32, 32, 32).unwrap(), &format, 0, 0, false, Some(0x0012_3456));
        assert!(pixels.contains(&0x0012_3456));
        let mut colour = alloc::vec![0u32; 32 * 32];
        Icon::Files.render(32).draw_in(&mut Surface::new(&mut colour, 32, 32, 32).unwrap(), &format, 0, 0, false, Some(0x0012_3456));
        assert!(!colour.contains(&0x0012_3456));
        for theme in IconTheme::ALL {
            assert_eq!(IconTheme::named(theme.name()), Some(theme));
            assert_eq!(IconTheme::numbered(theme.number()), Some(theme));
        }
        assert_eq!(IconTheme::named("Mono"), None);
        assert_eq!(IconTheme::numbered(2), None);
    }

    #[test]
    fn icons_are_kept_by_theme_and_let_go() {
        let mut icons = Icons::new();
        let colour = icons.get(Icon::Files, 24).clone();
        let mono = icons.get_in(Icon::Files, 24, IconTheme::Mono).clone();
        assert_ne!(colour, mono);
        assert_eq!(&mono, icons.get_in(Icon::Files, 24, IconTheme::Mono));
        assert_eq!(&colour, icons.get(Icon::Files, 24));
        assert!(icons.bytes() >= 2 * 24 * 24 * 4);
        icons.let_go();
        assert_eq!(icons.bytes(), 0);
    }

    #[test]
    fn icons_are_kept_once_a_size() {
        let mut icons = Icons::new();
        let first = icons.get(Icon::Files, 24).clone();
        assert_eq!(&first, icons.get(Icon::Files, 24));
        assert_eq!(icons.kept.len(), 1);
        for icon in Icon::ALL {
            for size in [20, 24, 48, 96] {
                icons.get(icon, size);
            }
        }
        assert!(icons.kept.len() <= ICONS_KEPT);
        assert_eq!(icons.get(Icon::App, 5000).size, ICON_MAX);
    }

    #[test]
    fn the_chrome_face_is_read_untrusted() {
        assert_eq!(read_face("bitmap"), Some(Face::Bitmap));
        assert_eq!(read_face(" truetype\r\n"), Some(Face::TrueType));
        for bad in ["", "sans", "TrueType", "serif", "truetype x", "1", "bitmap\0", "\u{1b}truetype"] {
            assert_eq!(read_face(bad), None, "{bad:?}");
        }
        assert_eq!(face_changed("desktop.chrome-font=truetype"), Some(Some(Face::TrueType)));
        assert_eq!(face_changed("desktop.chrome-font=pink"), Some(None));
        assert_eq!(face_changed("desktop.chrome-font-x=truetype"), None);
        assert_eq!(face_changed("desktop.chrome-font"), None);
        for face in [Face::Bitmap, Face::TrueType] {
            assert_eq!(read_face(face.value()), Some(face));
        }
        assert_eq!(Face::default(), Face::Bitmap, "the bitmap font stays the default until the user decides (K272)");
    }

    #[test]
    fn chrome_text_is_measured_as_drawn_in_either_face() {
        for face in [Face::Bitmap, Face::TrueType] {
            let mut chrome = Chrome::new(face);
            let mut pixels = vec![0u32; 300 * 30];
            let mut surface = Surface::new(&mut pixels, 300, 30, 300).unwrap();
            let drawn = chrome.draw(&mut surface, &F, 4, 4, "Terminal", 0xF0F0F0);
            assert_eq!(drawn, chrome.width("Terminal"), "{face:?}");
            // Ink only inside the measured width and the line.
            for y in 0..30 {
                for x in 0..300 {
                    if surface.get(x, y) != Some(0) {
                        assert!(x >= 3 && x < 4 + drawn as i32 + 1 && y >= 2 && y < 4 + chrome.height() as i32 + 2, "{face:?}: ink at ({x}, {y})");
                    }
                }
            }
            let ink = (0..30).flat_map(|y| (0..300).map(move |x| (x, y))).filter(|&(x, y)| surface.get(x, y) != Some(0)).count();
            assert!(ink > 40, "{face:?}: {ink}");
        }
        // The TrueType face is narrower than the bitmap's 12 pixels a
        // letter.
        assert!(Chrome::new(Face::TrueType).width("Calculator") < Chrome::new(Face::Bitmap).width("Calculator"));
        assert_eq!(Chrome::new(Face::TrueType).fonts.len(), 2, "both fonts are built in");
        // A character only DejaVu Sans has (Hebrew alef): drawn by it.
        let mut chrome = Chrome::new(Face::TrueType);
        assert!(chrome.glyph('\u{5D0}').is_some_and(|glyph| glyph.width > 0));
    }

    #[test]
    fn text_too_long_is_cut_with_dots_to_fit() {
        for face in [Face::Bitmap, Face::TrueType] {
            let mut chrome = Chrome::new(face);
            assert_eq!(chrome.fit("Files", 500), "Files");
            let cut = chrome.fit("A very long title indeed", 100);
            assert!(cut.ends_with("...") && chrome.width(&cut) <= 100, "{face:?}: {cut:?}");
            assert!(chrome.fit("Wide", 2).is_empty(), "no room even for the dots");
        }
        let mut chrome = Chrome::new(Face::Bitmap);
        assert_eq!(chrome.fit("Calculator", 120), "Calculator", "ten letters of 12 fit 120");
        assert_eq!(chrome.fit("Calculator", 119), "Calcul...");
        let mut face = Chrome::new(Face::Bitmap);
        assert!(face.set_face(Face::TrueType));
        assert!(!face.set_face(Face::TrueType));
        assert_eq!(face.face(), Face::TrueType);
    }

    #[test]
    fn rounded_rectangles_keep_their_corners_clear() {
        let mut pixels = vec![0u32; 40 * 30];
        let mut surface = Surface::new(&mut pixels, 40, 30, 40).unwrap();
        fill_round(&mut surface, &F, Rect::new(5, 5, 30, 20), 6, 0xFFAA00);
        assert_eq!(surface.get(5, 5), Some(0), "the corner itself");
        assert_eq!(surface.get(34, 24), Some(0));
        assert_eq!(surface.get(20, 5), Some(0xFFAA00), "the top edge's middle");
        assert_eq!(surface.get(5, 15), Some(0xFFAA00), "the left edge's middle");
        assert_eq!(surface.get(20, 15), Some(0xFFAA00));
        assert_eq!(surface.get(4, 15), Some(0), "outside");
        // A corner pixel partly covered: between.
        let edge = surface.get(6, 7).unwrap();
        assert!(edge != 0 && edge != 0xFFAA00, "{edge:06x}");
        // No radius: a plain fill.
        fill_round(&mut surface, &F, Rect::new(0, 0, 3, 3), 0, 0x010203);
        assert_eq!(surface.get(0, 0), Some(0x010203));
        fill_round(&mut surface, &F, Rect::new(0, 0, 0, 3), 4, 0x111111);
    }

    #[test]
    fn a_frame_is_drawn_round_the_content_and_not_on_it() {
        let mut d = Desktop::new(400, 300);
        let (id, _) = d.open(b"hi", 200, 50, true, Some((10, 60))).unwrap();
        let window = *d.window(id).unwrap();
        let mut pixels = vec![0u32; 400 * 300];
        let mut surface = Surface::new(&mut pixels, 400, 300, 400).unwrap();
        let t = theme();
        let mut chrome = Chrome::new(Face::Bitmap);
        draw_frame(&mut surface, &window, true, FRAME_RADIUS, &t, &mut chrome, &F, 0, 0);
        let frame = window.frame();
        // The rounded corner: left as it was; the edge below it drawn.
        assert_eq!(surface.get(frame.x, frame.y), Some(0));
        assert_eq!(surface.get(frame.x, frame.y + frame.height as i32 - 1), Some(t.frame_focused));
        assert_eq!(surface.get(frame.x, frame.y + 10), Some(t.frame_focused));
        // The bar's colour near its foot.
        let bar = window.title_bar();
        assert_eq!(surface.get(bar.x + 3, bar.y + bar.height as i32 - 1), Some(t.title_focused));
        // The close box: red with a white cross.
        let close = window.close_box().unwrap();
        assert_eq!(surface.get(close.x + 7, close.y + 1), Some(t.close));
        assert_eq!(surface.get(close.x + 4, close.y + 4), Some(t.close_mark));
        // The title, centred: its ink is in the bar's middle half.
        let first = window.minimise_box().unwrap().x;
        let ink: Vec<i32> = (bar.x..first).filter(|&x| (bar.y..bar.y + bar.height as i32).any(|y| surface.get(x, y) == Some(t.title_text))).collect();
        assert!(!ink.is_empty());
        let (first, last) = (ink[0], *ink.last().unwrap());
        let middle = (first + last) / 2;
        assert!((middle - (bar.x + bar.width as i32 / 2)).abs() <= 6, "the title's middle at {middle}");
        // Not one pixel of the content.
        let c = window.content;
        for y in c.y..c.y + c.height as i32 {
            for x in c.x..c.x + c.width as i32 {
                assert_eq!(surface.get(x, y), Some(0), "({x}, {y})");
            }
        }
        // Unfocused: the other colours.
        draw_frame(&mut surface, &window, false, FRAME_RADIUS, &t, &mut chrome, &F, 0, 0);
        assert_eq!(surface.get(bar.x + 3, bar.y + bar.height as i32 - 1), Some(t.title_unfocused));
        assert_eq!(surface.get(frame.x, frame.y + 10), Some(t.border));
    }

    #[test]
    fn the_top_corners_are_round_and_smooth() {
        // look-1: radius 8, anti-aliased against what is behind (a
        // colour no theme has), each corner the other's mirror; square
        // with radius 0.
        let mut d = Desktop::new(400, 300);
        let (id, _) = d.open(b"hi", 200, 50, true, Some((10, 60))).unwrap();
        let window = *d.window(id).unwrap();
        let t = theme();
        let behind = 0x0000_FF00;
        let mut chrome = Chrome::new(Face::Bitmap);
        let frame = window.frame();
        let draw = |radius: u32, chrome: &mut Chrome| {
            let mut pixels = vec![behind; 400 * 300];
            draw_frame(&mut Surface::new(&mut pixels, 400, 300, 400).unwrap(), &window, true, radius, &t, chrome, &F, 0, 0);
            pixels
        };
        let round = draw(FRAME_RADIUS, &mut chrome);
        let at = |pixels: &[u32], x: i32, y: i32| pixels[y as usize * 400 + x as usize];
        // The very corner: what is behind; the corner's square has some
        // pixels partly the frame's (neither behind nor a theme colour).
        assert_eq!(at(&round, frame.x, frame.y), behind);
        assert_eq!(at(&round, frame.x + frame.width as i32 - 1, frame.y), behind);
        let r = FRAME_RADIUS as i32;
        let partly = (0..r).flat_map(|i| (0..r).map(move |j| (i, j))).filter(|&(i, j)| {
            let p = at(&round, frame.x + i, frame.y + j);
            p != behind && channels(&F, p).1 > 0x40 && p != t.frame_focused
        });
        assert!(partly.count() >= 4, "anti-aliased pixels in the corner");
        // Mirrored, where the curve is (the close box comes near the
        // right end further in).
        for j in 0..r {
            for i in (0..r).filter(|&i| corner_cover(FRAME_RADIUS, i as u32, j as u32) < 255) {
                let (left, right) = (at(&round, frame.x + i, frame.y + j), at(&round, frame.x + frame.width as i32 - 1 - i, frame.y + j));
                assert_eq!(left, right, "({i}, {j})");
            }
        }
        // Past the corner's rows, the edge at each end; the middle of the
        // top row the edge.
        assert_eq!(at(&round, frame.x, frame.y + r), t.frame_focused);
        assert_eq!(at(&round, frame.x + frame.width as i32 / 2, frame.y), t.frame_focused);
        // Radius 0: nothing of what is behind is left in the bar.
        let square = draw(0, &mut chrome);
        assert_eq!(at(&square, frame.x, frame.y), t.frame_focused);
        assert!((frame.x..frame.x + frame.width as i32).all(|x| at(&square, x, frame.y + 1) != behind));
        // Which windows get which: square when filling a part of the
        // screen or in high contrast.
        assert_eq!(frame_radius(false, false, FRAME_RADIUS), FRAME_RADIUS);
        assert_eq!(frame_radius(false, false, 3), 3);
        assert_eq!(frame_radius(false, false, 50), RADIUS_MAX, "never past the masks");
        assert_eq!(frame_radius(false, true, FRAME_RADIUS), 0);
        assert_eq!(frame_radius(true, false, FRAME_RADIUS), 0);
        // The kept shape, read untrusted.
        assert_eq!((read_shape("8,2"), read_shape(" 0 , 3 ")), (Some((8, 2)), Some((0, 3))));
        for bad in ["", "8", "9,2", "8,4", "8,2,1", "-1,2", "a,b", "08,2x", "100,1"] {
            assert_eq!(read_shape(bad), None, "{bad:?}");
        }
        assert_eq!(read_shape(&shape_value(SHAPE_DEFAULT)), Some(SHAPE_DEFAULT));
        assert_eq!(changed_shape("desktop.shape=4,1"), Some(Some((4, 1))));
        assert_eq!(changed_shape("desktop.shape=4"), Some(None));
        assert_eq!(changed_shape("desktop.shapes=4,1"), None);
    }

    #[test]
    fn a_corner_s_mask_is_its_circle() {
        // Every radius: full far from the curve, empty at the very
        // corner, growing towards the centre along the diagonal, and as
        // `coverage` works it out.
        for radius in 1..=RADIUS_MAX {
            // The pixel next to the centre is whole from radius 2 (radius
            // 1's one pixel is the corner itself).
            assert!(radius < 2 || corner_cover(radius, radius - 1, radius - 1) == 255, "radius {radius}");
            assert!(corner_cover(radius, 0, 0) < 255, "radius {radius}: the very corner is cut");
            assert!(radius < 3 || corner_cover(radius, 0, 0) < 64, "radius {radius}: mostly cut");
            for k in 1..radius {
                assert!(corner_cover(radius, k, k) >= corner_cover(radius, k - 1, k - 1));
            }
            for j in 0..radius {
                for i in 0..radius {
                    assert_eq!(corner_cover(radius, i, j), coverage(radius as usize, i as usize, j as usize));
                    assert_eq!(corner_cover(radius, i, j), corner_cover(radius, j, i), "symmetric");
                }
            }
            assert_eq!(corner_cover(radius, radius, 0), 255, "past the square");
        }
        assert_eq!(corner_cover(0, 0, 0), 255);
        assert_eq!(corner_cover(RADIUS_MAX + 4, 0, 0), corner_cover(RADIUS_MAX, 0, 0), "cut to the most");
        assert_eq!(coverage(0, 0, 0), 255);
        assert_eq!(inner_cover(4, 0, 2), 0);
    }

    #[test]
    fn a_long_title_stops_before_the_buttons() {
        let mut d = Desktop::new(400, 300);
        let (id, _) = d.open(b"a title far too long for this window", 120, 40, true, Some((0, 0))).unwrap();
        let window = *d.window(id).unwrap();
        let t = theme();
        for face in [Face::Bitmap, Face::TrueType] {
            let mut pixels = vec![0u32; 400 * 300];
            let mut surface = Surface::new(&mut pixels, 400, 300, 400).unwrap();
            let mut chrome = Chrome::new(face);
            draw_frame(&mut surface, &window, true, FRAME_RADIUS, &t, &mut chrome, &F, 0, 0);
            // The title's ink ends the padding short of the first button
            // (whose marks are in the same ink, so only the gap is
            // looked at).
            let first = window.minimise_box().or(window.maximise_box()).or(window.close_box()).unwrap();
            let bar = window.title_bar();
            for y in bar.y..bar.y + bar.height as i32 {
                for x in first.x - TITLE_PAD as i32 + 3..first.x {
                    let (r, g, b) = channels(&F, surface.get(x, y).unwrap());
                    assert!(u32::from(r) + u32::from(g) + u32::from(b) >= 0x180, "{face:?}: title ink at ({x}, {y})");
                }
            }
            // And some of it was drawn, cut with dots.
            let dark = |pixel: u32| {
                let (r, g, b) = channels(&F, pixel);
                u32::from(r) + u32::from(g) + u32::from(b) < 0x180
            };
            let ink = (bar.x..first.x).flat_map(|x| (bar.y..bar.y + bar.height as i32).map(move |y| (x, y))).filter(|&(x, y)| surface.get(x, y).is_some_and(dark)).count();
            assert!(ink > 10, "{face:?}");
        }
    }

    #[test]
    fn the_terminal_has_all_three_buttons() {
        let mut d = Desktop::new(1024, 768);
        let (id, _) = d.open(b"terminal", 852, 492, true, None).unwrap();
        let w = d.window(id).unwrap();
        assert!(w.close_box().is_some() && w.maximise_box().is_some() && w.minimise_box().is_some());
    }

    #[test]
    fn task_buttons_say_which_window_has_the_focus_and_which_is_away() {
        let mut pixels = vec![0u32; 400 * 100];
        let mut surface = Surface::new(&mut pixels, 400, 100, 400).unwrap();
        let t = theme();
        let mut chrome = Chrome::new(Face::Bitmap);
        let icon = Icon::Terminal.render(PANEL_ICON);
        let rect = Rect::new(10, 0, 180, 40);
        let task = Task { focused: true, minimised: false, attention: false, hover: false };
        draw_task(&mut surface, &F, rect, "terminal", Some(&icon), task, &t, &mut chrome, 0, 0);
        assert_eq!(surface.get(100, 10), Some(t.band_active), "the focused button's face");
        assert_eq!(surface.get(100, 34), Some(t.title_focused), "the accent at its foot");
        let text = (10..190).flat_map(|x| (4..36).map(move |y| (x, y))).filter(|&(x, y)| surface.get(x, y) == Some(t.band_active_text)).count();
        assert!(text > 20, "its title");
        // Not focused, not under the pointer: no face (the band shows).
        let mut pixels = vec![0u32; 400 * 100];
        let mut surface = Surface::new(&mut pixels, 400, 100, 400).unwrap();
        draw_task(&mut surface, &F, rect, "counter", None, Task { focused: false, ..task }, &t, &mut chrome, 0, 0);
        assert_eq!(surface.get(185, 10), Some(0));
        // Under the pointer: the hover face.
        draw_task(&mut surface, &F, rect, "counter", None, Task { focused: false, hover: true, ..task }, &t, &mut chrome, 0, 0);
        assert_eq!(surface.get(100, 10), Some(t.band_hover));
        // Asking for attention, not focused: the alert at its foot.
        draw_task(&mut surface, &F, rect, "counter", None, Task { focused: false, attention: true, ..task }, &t, &mut chrome, 0, 0);
        assert_eq!(surface.get(100, 34), Some(t.close));
        // Focused, asked and answered: the accent again.
        draw_task(&mut surface, &F, rect, "counter", None, Task { attention: true, ..task }, &t, &mut chrome, 0, 0);
        assert_eq!(surface.get(100, 34), Some(t.title_focused));
        // Minimised: its title muted.
        let mut pixels = vec![0u32; 400 * 100];
        let mut surface = Surface::new(&mut pixels, 400, 100, 400).unwrap();
        draw_task(&mut surface, &F, rect, "counter", None, Task { focused: false, minimised: true, ..task }, &t, &mut chrome, 0, 0);
        assert!((10..190).flat_map(|x| (4..36).map(move |y| (x, y))).any(|(x, y)| surface.get(x, y) == Some(t.band_muted)));
        assert!(!(10..190).flat_map(|x| (4..36).map(move |y| (x, y))).any(|(x, y)| surface.get(x, y) == Some(t.band_text)));
        // A long title is cut to the button.
        draw_task(&mut surface, &F, Rect::new(0, 50, 60, 40), "a title far too long", None, Task { focused: false, ..task }, &t, &mut chrome, 0, 0);
        assert!((60..400).all(|x| (50..90).all(|y| surface.get(x, y) == Some(0))));
    }

    /// power-watch-1: the panel's battery - its outline and nub, filled
    /// to the charge, red when low on the battery, a bolt across fill and
    /// empty while charging, the charge and its label beside it; nothing
    /// before a charge is told.
    #[test]
    fn the_panel_battery_is_filled_to_the_charge_with_a_bolt_while_charging() {
        use crate::desktop::{Power, PowerEvent, POWER_WIDTH};
        let t = theme();
        let (band, ink) = (0x0010_2030, t.band_text);
        let rect = Rect::new(0, 0, POWER_WIDTH, 40);
        let drawn = |events: &[PowerEvent], face: Face| {
            let mut p = Power::default();
            for &event in events {
                p.apply(event);
            }
            let mut pixels = vec![band; (POWER_WIDTH * 40) as usize];
            let mut surface = Surface::new(&mut pixels, POWER_WIDTH, 40, POWER_WIDTH as usize).unwrap();
            draw_power(&mut surface, &F, rect, &p, band, ink, &t, &mut Chrome::new(face), 0, 0);
            pixels
        };
        let at = |pixels: &[u32], x: u32, y: u32| pixels[(y * POWER_WIDTH + x) as usize];
        // The battery's place: x 2..26, y 14..26; the inside x 4..22, y 16..24.
        let nothing = drawn(&[PowerEvent::Source(true)], Face::Bitmap);
        assert!(nothing.iter().all(|&p| p == band), "drawn before a charge was told");
        let half = drawn(&[PowerEvent::Source(true), PowerEvent::Charge(50)], Face::Bitmap);
        assert_eq!((at(&half, 2, 14), at(&half, 23, 25), at(&half, 24, 20), at(&half, 25, 17)), (ink, ink, ink, ink), "the outline and the nub");
        assert_eq!(at(&half, 24, 14), band, "the nub is shorter than the body");
        assert_eq!(at(&half, 3, 15), band, "a gap inside the outline");
        assert_eq!((at(&half, 4, 16), at(&half, 12, 23)), (ink, ink), "filled: 9 of 18");
        assert_eq!((at(&half, 13, 16), at(&half, 21, 23)), (band, band), "the rest empty");
        assert!((26..POWER_WIDTH).flat_map(|x| (0..40).map(move |y| (x, y))).filter(|&(x, y)| at(&half, x, y) == ink).count() > 40, "the charge beside it");
        assert!(!half.contains(&t.close) && !half.contains(&t.band_muted), "on the battery above the low level: no label");
        // Low on the battery: the fill and LOW in the alert colour.
        let low = drawn(&[PowerEvent::Source(true), PowerEvent::Charge(8)], Face::Bitmap);
        assert_eq!((at(&low, 4, 16), at(&low, 4, 23)), (t.close, t.close), "8% of 18: 1 pixel, red");
        assert_eq!(at(&low, 5, 16), band);
        assert!((60..POWER_WIDTH).flat_map(|x| (20..30).map(move |y| (x, y))).any(|(x, y)| at(&low, x, y) == t.close), "LOW, red");
        // On the mains, not charging: AC, muted; no bolt.
        let mains = drawn(&[PowerEvent::Source(false), PowerEvent::Charge(75), PowerEvent::Charging(false)], Face::Bitmap);
        assert!(mains.contains(&t.band_muted), "AC");
        assert!((4..22).all(|x| (16..24).all(|y| at(&mains, x, y) == if x < 18 { ink } else { band })), "75% of 18 is 14 (13.5 to the nearest): solid, no bolt");
        // Charging: the bolt's pixels in the band's colour over the fill,
        // in the ink over the empty part.
        let charging = drawn(&[PowerEvent::Source(false), PowerEvent::Charge(50), PowerEvent::Charging(true)], Face::Bitmap);
        // The bolt's columns 10..16; its row 3 (y 19) is 0b011111: x 11..16.
        assert_eq!(at(&charging, 10, 19), ink, "left of the bolt's row: the fill");
        assert_eq!((at(&charging, 11, 19), at(&charging, 12, 19)), (band, band), "the bolt over the fill: cut out");
        assert_eq!((at(&charging, 13, 19), at(&charging, 15, 19)), (ink, ink), "the bolt over the empty part: drawn");
        assert_eq!(at(&charging, 17, 19), band, "right of the bolt: empty");
        // The TrueType face draws the charge too, within the indicator.
        let sans = drawn(&[PowerEvent::Source(false), PowerEvent::Charge(100), PowerEvent::Charging(false)], Face::TrueType);
        assert!(sans.iter().filter(|&&p| p != band).count() > 100);
    }

    #[test]
    fn menu_rows_show_their_icon_label_and_digit_and_light_up() {
        let mut pixels = vec![0u32; 300 * 80];
        let mut surface = Surface::new(&mut pixels, 300, 80, 300).unwrap();
        let t = theme();
        let mut chrome = Chrome::new(Face::Bitmap);
        let icon = Icon::Calculator.render(MENU_ICON);
        let row = Row { label: "Calculator", icon: Some(&icon), digit: Some(3), lit: false, group: Some("tools") };
        draw_menu_row(&mut surface, &F, Rect::new(0, 0, 280, 36), &row, &t, &mut chrome, 0, 0);
        assert_eq!(surface.get(270, 30), Some(t.menu), "the menu's colour");
        assert_eq!(surface.get(100, 0), Some(t.menu_line), "a new group's line");
        let count = |s: &Surface, colour: u32| (0..280).flat_map(|x| (0..80).map(move |y| (x, y))).filter(|&(x, y)| s.get(x, y) == Some(colour)).count();
        assert!(count(&surface, t.menu_text) > 30, "the label");
        assert!(count(&surface, t.menu_muted) > 10, "the digit");
        // Lit: the highlight and the accent's bar at its left.
        draw_menu_row(&mut surface, &F, Rect::new(0, 40, 280, 36), &Row { lit: true, group: None, ..row }, &t, &mut chrome, 0, 0);
        assert_eq!(surface.get(150, 44), Some(t.menu_lit));
        assert_eq!(surface.get(5, 58), Some(t.title_focused));
        assert!(count(&surface, t.menu_lit_text) > 0);
    }

    #[test]
    fn the_start_button_shows_the_mark_and_the_name() {
        let mut pixels = vec![0u32; 200 * 40];
        let mut surface = Surface::new(&mut pixels, 200, 40, 200).unwrap();
        let t = theme();
        let mut chrome = Chrome::new(Face::Bitmap);
        let logo = Icon::Logo.render(PANEL_ICON);
        draw_start(&mut surface, &F, Rect::new(0, 0, 136, 40), &logo, false, false, &t, &mut chrome, 0, 0);
        assert_eq!(surface.get(130, 20), Some(t.start));
        let text = (0..136).flat_map(|x| (0..40).map(move |y| (x, y))).filter(|&(x, y)| surface.get(x, y) == Some(t.start_text)).count();
        assert!(text > 30, "the name");
        draw_start(&mut surface, &F, Rect::new(0, 0, 136, 40), &logo, true, false, &t, &mut chrome, 0, 0);
        assert_eq!(surface.get(130, 20), Some(t.start_pressed), "open: pressed");
        assert_eq!(surface.get(2, 2), Some(0), "outside the face");
    }

    #[test]
    fn desk_cells_go_down_a_column_then_the_next() {
        let desk = Rect::new(0, 40, 1024, 728);
        let cells = desk_cells(desk, 8);
        assert_eq!(cells.len(), 8);
        assert_eq!(cells[0], Rect::new(8, 48, DESK_CELL_WIDTH, DESK_CELL_HEIGHT));
        assert_eq!(cells[1].y, cells[0].y + DESK_CELL_HEIGHT as i32);
        assert!(cells.iter().all(|cell| cell.x == 8), "eight fit one column on 728 rows");
        assert_eq!(desk_rows(desk), 8);
        // On a lower desk, the ninth goes to the next column's top.
        let low = Rect::new(0, 40, 1024, 400);
        let cells = desk_cells(low, 6);
        assert_eq!(desk_rows(low), 4);
        assert_eq!((cells[4].x, cells[4].y), (8 + DESK_CELL_WIDTH as i32, 48));
        // No room: none; more than fit: as many as do.
        assert!(desk_cells(Rect::new(0, 0, 50, 50), 3).is_empty());
        assert_eq!(desk_cells(Rect::new(0, 0, 2 * DESK_MARGIN + DESK_CELL_WIDTH, 2 * DESK_MARGIN + DESK_CELL_HEIGHT), 5).len(), 1);
        // Each cell's picture and label inside it, the label under it.
        let (picture, label) = desk_parts(cells[0]);
        assert!(cells[0].clip(&picture) == picture && cells[0].clip(&label) == label);
        assert!(label.y >= picture.y + picture.height as i32);
        assert_eq!(DESK_COLUMN, 140);
    }

    #[test]
    fn a_press_chooses_and_a_quick_second_press_opens() {
        let mut icons = DeskIcons::new();
        assert_eq!(icons.press(None, 0), Press::Nothing);
        assert_eq!(icons.press(Some(2), 1000), Press::Chosen(2));
        assert_eq!(icons.chosen(), Some(2));
        assert_eq!(icons.press(Some(2), 1400), Press::Open(2));
        // A third press: chosen again, not opened again.
        assert_eq!(icons.press(Some(2), 1500), Press::Chosen(2));
        // Too slow: chosen, not opened.
        assert_eq!(icons.press(Some(2), 1500 + DOUBLE_PRESS_MS + 1), Press::Chosen(2));
        // A press on another between: that one is chosen, no open.
        icons.press(Some(1), 5000);
        assert_eq!(icons.press(Some(3), 5100), Press::Chosen(3));
        assert_eq!(icons.press(Some(1), 5200), Press::Chosen(1));
        // Off them: cleared, and a press after is a first.
        assert_eq!(icons.press(None, 5300), Press::Cleared);
        assert_eq!(icons.chosen(), None);
        assert_eq!(icons.press(Some(1), 5350), Press::Chosen(1));
        assert!(icons.clear());
        assert!(!icons.clear());
        // A clock that went back opens nothing it should not.
        icons.press(Some(0), 9000);
        assert_eq!(icons.press(Some(0), 8000), Press::Open(0));
    }

    #[test]
    fn keys_move_through_the_icons_and_open_them() {
        let labels = ["Terminal", "Files", "Editor", "Calculator", "Settings", "Pictures"];
        let mut icons = DeskIcons::new();
        // None chosen: keys are not the icons'.
        assert_eq!(icons.key(Key::Down, 6, 4, &labels), Keyed::Same);
        icons.choose(0);
        assert_eq!(icons.key(Key::Up, 6, 4, &labels), Keyed::Same, "at the top");
        assert_eq!(icons.key(Key::Down, 6, 4, &labels), Keyed::Chosen(1));
        assert_eq!(icons.key(Key::Right, 6, 4, &labels), Keyed::Chosen(5), "the next column's row");
        assert_eq!(icons.key(Key::Right, 6, 4, &labels), Keyed::Same, "no third column");
        assert_eq!(icons.key(Key::Left, 6, 4, &labels), Keyed::Chosen(1));
        assert_eq!(icons.key(Key::End, 6, 4, &labels), Keyed::Chosen(5));
        assert_eq!(icons.key(Key::Down, 6, 4, &labels), Keyed::Same, "the last");
        assert_eq!(icons.key(Key::Home, 6, 4, &labels), Keyed::Chosen(0));
        assert_eq!(icons.key(Key::Home, 6, 4, &labels), Keyed::Same, "already the first: no news");
        assert_eq!(icons.key(Key::Letter(b'c'), 6, 4, &labels), Keyed::Chosen(3));
        assert_eq!(icons.key(Key::Letter(b'S'), 6, 4, &labels), Keyed::Chosen(4), "case ignored");
        assert_eq!(icons.key(Key::Letter(b'x'), 6, 4, &labels), Keyed::Same);
        // The letter search goes round from the chosen one.
        icons.choose(5);
        assert_eq!(icons.key(Key::Letter(b't'), 6, 4, &labels), Keyed::Chosen(0));
        assert_eq!(icons.key(Key::Open, 6, 4, &labels), Keyed::Open(0));
        assert_eq!(icons.chosen(), Some(0), "opening keeps it chosen");
        assert_eq!(icons.key(Key::Leave, 6, 4, &labels), Keyed::Left);
        assert_eq!(icons.chosen(), None);
        // Icons gone since one was chosen: the keys go back.
        icons.choose(5);
        assert_eq!(icons.key(Key::Down, 3, 4, &labels), Keyed::Left);
        assert_eq!(icons.chosen(), None);
    }

    #[test]
    fn a_desk_icon_is_drawn_in_its_cell_and_lit_when_chosen() {
        let mut pixels = vec![0x0B142Au32; 200 * 120];
        let mut surface = Surface::new(&mut pixels, 200, 120, 200).unwrap();
        let t = theme();
        let mut chrome = Chrome::new(Face::Bitmap);
        let icon = Icon::Files.render(DESK_ICON);
        let cell = Rect::new(10, 10, DESK_CELL_WIDTH, DESK_CELL_HEIGHT);
        draw_desk_icon(&mut surface, &F, cell, "Files", &icon, false, &t, &mut chrome, 0, 0);
        let count = |s: &Surface, colour: u32| (0..200).flat_map(|x| (0..120).map(move |y| (x, y))).filter(|&(x, y)| s.get(x, y) == Some(colour)).count();
        assert!(count(&surface, t.desk_text) > 20, "the label");
        assert!(count(&surface, t.desk_text_shadow) > 5, "its edge");
        let (r, g, b) = AMBER;
        assert!(count(&surface, F.pixel(r, g, b)) > 200, "the folder");
        // Nothing outside the cell (the shadow two pixels past it at most).
        for y in 0..120 {
            for x in 0..200 {
                if !Rect::new(10, 10, DESK_CELL_WIDTH + 2, DESK_CELL_HEIGHT + 2).contains(x, y) {
                    assert_eq!(surface.get(x, y), Some(0x0B142A), "({x}, {y})");
                }
            }
        }
        draw_desk_icon(&mut surface, &F, cell, "Files", &icon, true, &t, &mut chrome, 0, 0);
        assert_eq!(surface.get(14, 12), Some(t.title_focused), "the chosen one's outline");
    }

    #[test]
    fn desk_labels_are_readable_on_every_wallpaper_pixel() {
        // The label's colour against the wallpaper's lightest and darkest
        // pixels: at least 4.5:1 (WCAG AA), dark and light.
        fn luminance((r, g, b): Rgb) -> f64 {
            let c = |v: u8| {
                let v = f64::from(v) / 255.0;
                if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * c(r) + 0.7152 * c(g) + 0.0722 * c(b)
        }
        let ratio = |a: Rgb, b: Rgb| {
            let (la, lb) = (luminance(a), luminance(b));
            (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
        };
        for (shade, theme) in [(Shade::Dark, Theme::new(F)), (Shade::Light, Theme::light(F))] {
            let wall = Wallpaper::new(800, 600, shade);
            let text = channels(&F, theme.desk_text);
            for y in (0..600).step_by(5) {
                for x in (0..800).step_by(5) {
                    let back = wall.rgb(x, y);
                    assert!(ratio(text, back) >= 4.5, "{shade:?}: the label on {back:?} at ({x}, {y}) is {:.2}:1", ratio(text, back));
                }
            }
        }
    }

    #[test]
    fn super_d_is_the_desks_only_over_a_bare_desk_with_nothing_covering_the_screen() {
        assert!(desk_takes_keys(false, false, true));
        assert!(!desk_takes_keys(true, false, true), "a window covers the screen: its key");
        assert!(!desk_takes_keys(false, true, true), "the menu open");
        assert!(!desk_takes_keys(false, false, false), "the first icon under a window");
        assert!(!desk_takes_keys(true, true, false));
    }

    #[test]
    fn the_settings_row_keeps_each_face_by_its_word_and_reads_the_kept_one_untrusted() {
        assert_eq!(FACE_BUTTONS.map(|(word, face)| (word, face.word() == word)), [("pixel", true), ("TrueType", true)]);
        assert_eq!(FACE_BUTTONS[0].1, Face::Bitmap);
        assert_eq!(FACE_BUTTONS[1].1, Face::TrueType);
        assert_eq!(Face::Bitmap.setting(), "desktop.chrome-font=bitmap");
        assert_eq!(Face::TrueType.setting(), "desktop.chrome-font=truetype");
        // What it writes, the display reads back as that face.
        for (_, face) in FACE_BUTTONS {
            assert_eq!(face_changed(&face.setting()), Some(Some(face)));
        }
        assert_eq!(kept_face(None), Some(Face::Bitmap), "none kept: the pixel font, the default");
        assert_eq!(kept_face(Some(" truetype\n")), Some(Face::TrueType));
        assert_eq!(kept_face(Some("bitmap")), Some(Face::Bitmap));
        assert_eq!(kept_face(Some("TrueType")), None, "the kept value is lower case; the word is not a value");
        assert_eq!(kept_face(Some("pixel")), None);
        assert_eq!(kept_face(Some("")), None);
    }
    #[test]
    fn the_desk_menu_and_the_question_are_drawn_where_they_say() {
        use crate::deskmenu::{Confirm, DeskMenu};
        let theme = theme();
        let mut chrome = Chrome::new(Face::Bitmap);
        let mut pixels = vec![0x010203u32; 800 * 600];
        let mut surface = Surface::new(&mut pixels, 800, 600, 800).unwrap();
        let mut menu = DeskMenu::open(100, 100, Rect::new(0, 40, 800, 560), true);
        menu.key(Key::Down, false);
        draw_desk_menu(&mut surface, &F, &menu, false, &theme, &mut chrome, 0, 0);
        let area = menu.area();
        // Its edge, its background, the chosen row lit; outside untouched.
        assert_eq!(surface.get(area.x, area.y), Some(theme.menu_line));
        let rows: Vec<Rect> = menu.rows().map(|(_, r)| r).collect();
        assert_eq!(surface.get(rows[0].x + rows[0].width as i32 - 6, rows[0].y + 6), Some(theme.menu), "not chosen");
        assert_eq!(surface.get(rows[1].x + rows[1].width as i32 - 8, rows[1].y + 6), Some(theme.menu_lit), "chosen");
        assert_eq!(surface.get(area.x - 1, area.y), Some(0x010203));
        // The question: its parts, the focused button in the focus colour.
        let ask = Confirm::new(crate::apps::Power::ShutDown, 2);
        let layout = ask.layout(Rect::new(0, 0, 800, 600));
        draw_question(&mut surface, &F, &ask, &layout, &theme, &mut chrome, 0, 0);
        assert_eq!(surface.get(layout.panel.x + 1, layout.panel.y + 1), Some(theme.title_focused), "the top band");
        assert_eq!(surface.get(layout.yes.x + 4, layout.yes.y + layout.yes.height as i32 / 2), Some(theme.title_focused));
        assert_eq!(surface.get(layout.no.x + 4, layout.no.y + layout.no.height as i32 / 2), Some(theme.button));
        assert_eq!(surface.get(layout.panel.x - 3, layout.panel.y), Some(0x010203));
        // Drawn offset (a region of the screen): the same, moved.
        let mut moved = vec![0x010203u32; 800 * 600];
        let mut surface = Surface::new(&mut moved, 800, 600, 800).unwrap();
        draw_question(&mut surface, &F, &ask, &layout, &theme, &mut chrome, -10, -20);
        assert_eq!(surface.get(layout.yes.x - 10 + 4, layout.yes.y - 20 + layout.yes.height as i32 / 2), Some(theme.title_focused));
    }
}
