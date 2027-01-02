//! Drawing, with no machine in it.
//!
//! A screen is memory: a row of pixels, then the next row, each pixel
//! a 32-bit number whose bits say how much red, green and blue. This
//! crate draws into such memory - the framebuffer itself, or any buffer
//! shaped like one - and knows nothing of where it came from. So every
//! function here runs as an ordinary test on the host, against a Vec.
//!
//!   - `Format`: where red, green and blue sit in a pixel's 32 bits.
//!     The PC's screen and QEMU's AArch64 one happen to agree; a real
//!     card may not.
//!   - `Rect`: a rectangle, and the one operation everything else
//!     leans on - cutting it down to what is inside another (`clip`).
//!   - `Surface`: pixels to draw on: fill, put, copy a rectangle from an
//!     `Image` (pixels to read), text in TheTaaJ's font.
//!   - `Pointer`: the arrow that follows the mouse. It saves what it
//!     covers before it draws, and puts it back when it moves, so
//!     nothing under it has to be redrawn.
//!
//! Coordinates are signed: a rectangle may start left of the screen or
//! above it, and is cut at the edge - a pointer half off the screen, or
//! (later) a window dragged partly out of sight.

#![cfg_attr(not(test), no_std)]

use console::font;

pub mod srgb;

/// Where each colour lives in a pixel: how many bits, and how far up.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Format {
    pub red_size: u8,
    pub red_shift: u8,
    pub green_size: u8,
    pub green_shift: u8,
    pub blue_size: u8,
    pub blue_shift: u8,
}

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

    /// Its three channels are whole bytes at bits 0, 8 and 16, in any
    /// order (XRGB8888, its BGR twin): `mix_bytes` mixes them exactly
    /// as `mix` does, two at a time.
    pub fn bytes(&self) -> bool {
        let mut shifts = [self.red_shift, self.green_shift, self.blue_shift];
        shifts.sort_unstable();
        shifts == [0, 8, 16] && [self.red_size, self.green_size, self.blue_size] == [8, 8, 8]
    }

    /// `over` laid on `under` with `alpha` of 255 (K117: a glyph's edge,
    /// partly covering its pixel): each channel mixed in proportion, in
    /// this format's own bits.
    pub fn mix(&self, under: u32, over: u32, alpha: u8) -> u32 {
        match alpha {
            0 => return under,
            255 => return over,
            _ => {}
        }
        let a = u32::from(alpha);
        let channel = |size: u8, shift: u8| -> u32 {
            let size = u32::from(size.min(16));
            if size == 0 || u32::from(shift) + size > 32 {
                return 0;
            }
            let mask = ((1u32 << size) - 1) << shift;
            let (u, o) = ((under & mask) >> shift, (over & mask) >> shift);
            ((o * a + u * (255 - a) + 127) / 255) << shift
        };
        channel(self.red_size, self.red_shift) | channel(self.green_size, self.green_shift) | channel(self.blue_size, self.blue_shift)
    }

    /// `over` laid on `under` with `alpha` of 255, mixed in linear light
    /// (text-1): a pixel half covered by a white glyph on black gives
    /// half the light - sRGB 188, not 128, which looks a quarter lit and
    /// makes thin light-on-dark strokes fade and dark-on-light ones
    /// heavy. What FreeType's, Skia's and DirectWrite's text blending
    /// do. A format whose channels are not 8 bits mixes as `mix` does.
    pub fn mix_light(&self, under: u32, over: u32, alpha: u8) -> u32 {
        self.mix_channels(under, over, [alpha; 3])
    }

    /// `mix_light` with an alpha for each channel, red, green, blue: a
    /// glyph drawn for an LCD's stripes (`Surface::coverage_rgb`).
    pub fn mix_channels(&self, under: u32, over: u32, alpha: [u8; 3]) -> u32 {
        let sizes = [(self.red_size, self.red_shift), (self.green_size, self.green_shift), (self.blue_size, self.blue_shift)];
        if sizes.iter().any(|&(size, shift)| size != 8 || shift > 24) {
            return self.mix(under, over, alpha[1]);
        }
        let mut out = 0;
        for (&(_, shift), &a) in sizes.iter().zip(&alpha) {
            let (u, o) = ((under >> shift) & 0xFF, (over >> shift) & 0xFF);
            let value = match a {
                0 => u,
                255 => o,
                _ => {
                    let (lu, lo, a) = (u32::from(srgb::TO_LINEAR[u as usize]), u32::from(srgb::TO_LINEAR[o as usize]), u32::from(a));
                    let light = (lo * a + lu * (255 - a) + 127) / 255;
                    u32::from(srgb::TO_SRGB[light as usize])
                }
            };
            out |= value << shift;
        }
        out
    }
}

/// A rectangle: its top-left corner, and its size. Empty if either size
/// is 0.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, width: u32, height: u32) -> Rect {
        Rect { x, y, width, height }
    }

    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// One past the right edge, and one past the bottom. In i64: a
    /// rectangle near i32::MAX must not wrap round to the left.
    fn right(&self) -> i64 {
        i64::from(self.x) + i64::from(self.width)
    }

    fn bottom(&self) -> i64 {
        i64::from(self.y) + i64::from(self.height)
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && i64::from(x) < self.right() && y >= self.y && i64::from(y) < self.bottom()
    }

    /// The part of this rectangle that is also inside `other` - empty
    /// (all zeros) if they do not meet.
    pub fn clip(&self, other: &Rect) -> Rect {
        let left = i64::from(self.x.max(other.x));
        let top = i64::from(self.y.max(other.y));
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if right <= left || bottom <= top {
            return Rect::default();
        }
        Rect { x: left as i32, y: top as i32, width: (right - left) as u32, height: (bottom - top) as u32 }
    }

    /// The same rectangle, moved.
    pub fn offset(&self, dx: i32, dy: i32) -> Rect {
        Rect { x: self.x.saturating_add(dx), y: self.y.saturating_add(dy), ..*self }
    }

    /// The smallest rectangle holding both. An empty one adds nothing:
    /// the union of an empty rectangle and another is the other.
    pub fn union(&self, other: &Rect) -> Rect {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        let left = self.x.min(other.x);
        let top = self.y.min(other.y);
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        // Two rectangles inside i32 can span more than u32 only in
        // theory; saturate rather than wrap.
        let width = u32::try_from(right - i64::from(left)).unwrap_or(u32::MAX);
        let height = u32::try_from(bottom - i64::from(top)).unwrap_or(u32::MAX);
        Rect { x: left, y: top, width, height }
    }
}

/// Pixels to read from: `width` x `height`, each row starting `stride`
/// pixels after the one before (a screen's rows may be longer than what
/// it shows).
#[derive(Clone, Copy)]
pub struct Image<'a> {
    pixels: &'a [u32],
    width: u32,
    height: u32,
    stride: usize,
}

impl<'a> Image<'a> {
    /// None if `pixels` is too short for the size and stride said.
    pub fn new(pixels: &'a [u32], width: u32, height: u32, stride: usize) -> Option<Image<'a>> {
        fits(pixels.len(), width, height, stride).then_some(Image { pixels, width, height, stride })
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    pub fn get(&self, x: i32, y: i32) -> Option<u32> {
        self.bounds().contains(x, y).then(|| self.pixels[y as usize * self.stride + x as usize])
    }

    /// Whether `from` of this image holds exactly the pixels of `other`
    /// (look-2: a kept blur is used again only over what it was made
    /// from). False if `from` is not all inside this image, or is not
    /// `other`'s size. A row at a time, as slices: the compiler's own
    /// comparison of memory, many bytes at once.
    pub fn same(&self, from: Rect, other: &Image) -> bool {
        if from.clip(&self.bounds()) != from || (from.width, from.height) != (other.width, other.height) {
            return false;
        }
        (0..from.height as usize).all(|row| {
            let mine = (from.y as usize + row) * self.stride + from.x as usize;
            let theirs = row * other.stride;
            self.pixels[mine..mine + from.width as usize] == other.pixels[theirs..theirs + from.width as usize]
        })
    }
}

/// Whether `length` pixels hold `height` rows of `width`, `stride` apart.
fn fits(length: usize, width: u32, height: u32, stride: usize) -> bool {
    if height == 0 || width == 0 {
        return true;
    }
    (width as usize) <= stride
        && (height as usize - 1).checked_mul(stride).and_then(|rows| rows.checked_add(width as usize)).is_some_and(|needed| needed <= length)
}

/// Pixels to draw on.
pub struct Surface<'a> {
    pixels: &'a mut [u32],
    width: u32,
    height: u32,
    stride: usize,
}

impl<'a> Surface<'a> {
    /// None if `pixels` is too short for the size and stride said.
    pub fn new(pixels: &'a mut [u32], width: u32, height: u32, stride: usize) -> Option<Surface<'a>> {
        fits(pixels.len(), width, height, stride).then_some(Surface { pixels, width, height, stride })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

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

    /// The same pixels, to read.
    pub fn image(&self) -> Image<'_> {
        Image { pixels: self.pixels, width: self.width, height: self.height, stride: self.stride }
    }

    pub fn get(&self, x: i32, y: i32) -> Option<u32> {
        self.image().get(x, y)
    }

    /// One pixel; nothing if it is off the surface.
    pub fn put(&mut self, x: i32, y: i32, pixel: u32) {
        if self.bounds().contains(x, y) {
            self.pixels[y as usize * self.stride + x as usize] = pixel;
        }
    }

    /// The pixels of row `y` from column `x`, `count` of them, if all are
    /// on the surface (look-2: the cursor's sprite saves and puts back
    /// what it covers a row at a time).
    pub fn line(&mut self, x: i32, y: i32, count: u32) -> Option<&mut [u32]> {
        let bounds = self.bounds();
        if count == 0 {
            return Some(&mut []);
        }
        let last = i32::try_from(count - 1).ok().and_then(|more| x.checked_add(more));
        let whole = bounds.contains(x, y) && last.is_some_and(|last| bounds.contains(last, y));
        whole.then(|| self.row(x, y, count))
    }

    /// The pixels of row `y` from column `x`, `count` of them - inside
    /// the surface: callers clip first.
    fn row(&mut self, x: i32, y: i32, count: u32) -> &mut [u32] {
        let start = y as usize * self.stride + x as usize;
        &mut self.pixels[start..start + count as usize]
    }

    /// The part of `rect` on the surface moved up by `by` rows, within
    /// itself: each row takes the pixels of the row `by` below it. The
    /// bottom `by` rows keep what they had - the caller draws them. A
    /// terminal's scroll (term-scroll-1): a line's pixels moved, not
    /// drawn again glyph by glyph. Nothing if `by` is not less than the
    /// part's height.
    pub fn move_up(&mut self, rect: Rect, by: u32) {
        let area = rect.clip(&self.bounds());
        if area.is_empty() || by >= area.height {
            return;
        }
        let (x, width) = (area.x as usize, area.width as usize);
        for y in area.y as usize..(area.y as usize + (area.height - by) as usize) {
            let from = (y + by as usize) * self.stride + x;
            self.pixels.copy_within(from..from + width, y * self.stride + x);
        }
    }

    /// `move_up`'s other way (gui-fast-1: an editor's view scrolled
    /// back): each row of the part of `rect` on the surface takes the
    /// pixels of the row `by` above it, the top `by` rows keeping what
    /// they had. Nothing if `by` is not less than the part's height.
    pub fn move_down(&mut self, rect: Rect, by: u32) {
        let area = rect.clip(&self.bounds());
        if area.is_empty() || by >= area.height {
            return;
        }
        let (x, width) = (area.x as usize, area.width as usize);
        for y in (area.y as usize + by as usize..area.y as usize + area.height as usize).rev() {
            let from = (y - by as usize) * self.stride + x;
            self.pixels.copy_within(from..from + width, y * self.stride + x);
        }
    }

    /// Fills the part of `rect` that is on the surface.
    pub fn fill(&mut self, rect: Rect, pixel: u32) {
        let area = rect.clip(&self.bounds());
        for y in area.y..area.y + area.height as i32 {
            self.row(area.x, y, area.width).fill(pixel);
        }
    }

    /// Copies `from` (a rectangle of `source`) so that its top-left
    /// corner lands at (x, y). Whatever falls outside either - off the
    /// source, or off this surface - is left out, and the rest stays
    /// where it would have been.
    pub fn copy(&mut self, source: &Image, from: Rect, x: i32, y: i32) {
        // How far everything moves - from the rectangle as asked, not as
        // cut: a corner off the source does not move the rest. Then what
        // of `from` exists, where it lands, cut to this surface, and
        // back to the source by the same offset.
        let (dx, dy) = (i64::from(x) - i64::from(from.x), i64::from(y) - i64::from(from.y));
        let from = from.clip(&source.bounds());
        let Some(landed) = shift(from, dx, dy) else { return };
        let to = landed.clip(&self.bounds());
        if to.is_empty() {
            return;
        }
        let (sx, sy) = ((i64::from(to.x) - dx) as usize, (i64::from(to.y) - dy) as usize);
        for row in 0..to.height as usize {
            let start = (sy + row) * source.stride + sx;
            let line = &source.pixels[start..start + to.width as usize];
            self.row(to.x, to.y + row as i32, to.width).copy_from_slice(line);
        }
    }

    /// `copy` with the source laid over what is here at `alpha` of 255
    /// (K231: a translucent window's content over the windows and desk
    /// behind it), each pixel mixed as `Format::mix` mixes - in the
    /// format's own bits, not in linear light: what is mixed is whole
    /// pictures, where the eye expects the plain average of the two
    /// (every compositor does this), not text's thin edges. 255 is
    /// `copy`, 0 leaves this surface as it was.
    pub fn blend(&mut self, source: &Image, from: Rect, x: i32, y: i32, alpha: u8, format: &Format) {
        match alpha {
            255 => return self.copy(source, from, x, y),
            0 => return,
            _ => {}
        }
        // Cut exactly as `copy` cuts.
        let (dx, dy) = (i64::from(x) - i64::from(from.x), i64::from(y) - i64::from(from.y));
        let from = from.clip(&source.bounds());
        let Some(landed) = shift(from, dx, dy) else { return };
        let to = landed.clip(&self.bounds());
        if to.is_empty() {
            return;
        }
        let (sx, sy) = ((i64::from(to.x) - dx) as usize, (i64::from(to.y) - dy) as usize);
        let bytes = format.bytes();
        for row in 0..to.height as usize {
            let start = (sy + row) * source.stride + sx;
            let line = &source.pixels[start..start + to.width as usize];
            let under = self.row(to.x, to.y + row as i32, to.width);
            if bytes {
                mix_row(under, line, alpha);
            } else {
                for (under, &over) in under.iter_mut().zip(line) {
                    *under = format.mix(*under, over, alpha);
                }
            }
        }
    }

    /// Each pixel of `rect` on the surface mixed towards `colour` by
    /// `alpha(x, y)` of 255, as `Format::mix` mixes; 0 leaves it as it
    /// is. A window's shadow (K231): it was a `get`, a `mix` with its
    /// three divisions and a `put` a pixel; here a row's pixels are
    /// reached once, and an XRGB8888 screen's mixed as `mix_bytes` does,
    /// bit for bit the same (gui-fast-1).
    pub fn shade(&mut self, rect: Rect, colour: u32, format: &Format, alpha: impl Fn(i32, i32) -> u8) {
        let area = rect.clip(&self.bounds());
        let bytes = format.bytes();
        for y in area.y..area.y + area.height as i32 {
            let row = self.row(area.x, y, area.width);
            for (n, pixel) in row.iter_mut().enumerate() {
                let a = alpha(area.x + n as i32, y);
                if a == 0 {
                    continue;
                }
                *pixel = if bytes && a != 255 { mix_bytes(*pixel, colour, a) } else { format.mix(*pixel, colour, a) };
            }
        }
    }

    /// `from`, a rectangle of `source`, laid on `to` of this surface at
    /// `alpha` of 255, stretched or shrunk to it (look-1: a closed
    /// window's ghost, shrinking as it fades): each pixel of `to` takes
    /// the source pixel its place falls on (nearest, in 16.16 fixed-point
    /// steps, no division a pixel), mixed as `blend` mixes - a row's
    /// pixels gathered, then `mix_row`'s four or eight at a time. `to`
    /// is cut to the surface, `from` to `source` - and what is left of
    /// `from` is what is stretched over the whole of `to`.
    pub fn blend_scaled(&mut self, source: &Image, from: Rect, to: Rect, alpha: u8, format: &Format) {
        let from = from.clip(&source.bounds());
        let area = to.clip(&self.bounds());
        if alpha == 0 || from.is_empty() || area.is_empty() {
            return;
        }
        // Source steps per destination pixel, 16.16; the pixel's centre.
        let step_x = (u64::from(from.width) << 16) / u64::from(to.width);
        let step_y = (u64::from(from.height) << 16) / u64::from(to.height);
        let source_at = |d: i64, step: u64, size: u32| (((d as u64) * step + step / 2) >> 16).min(u64::from(size) - 1) as usize;
        let bytes = format.bytes();
        let mut line = [0u32; WIDE];
        for y in area.y..area.y + area.height as i32 {
            let sy = from.y as usize + source_at(i64::from(y - to.y), step_y, from.height);
            let row = &source.pixels[sy * source.stride..];
            let mut x = area.x;
            while x < area.x + area.width as i32 {
                let count = ((area.x + area.width as i32 - x) as usize).min(WIDE);
                for (n, pixel) in line[..count].iter_mut().enumerate() {
                    *pixel = row[from.x as usize + source_at(i64::from(x + n as i32 - to.x), step_x, from.width)];
                }
                let under = self.row(x, y, count as u32);
                if alpha == 255 {
                    // Whole (a ghost's first frame): a copy, as `mix`
                    // gives `over` at 255 in any format.
                    under.copy_from_slice(&line[..count]);
                } else if bytes {
                    mix_row(under, &line[..count], alpha);
                } else {
                    for (under, &over) in under.iter_mut().zip(&line[..count]) {
                        *under = format.mix(*under, over, alpha);
                    }
                }
                x += count as i32;
            }
        }
    }

    /// Each pixel of `rect` on the surface mixed towards black by one
    /// `alpha` of 255 (look-1: the long straight parts of a window's
    /// shadow) - bit for bit `shade(rect, 0, format, |_, _| alpha)`, but
    /// an XRGB8888 screen's rows through `mix_row` against a row of
    /// black: four or eight pixels at a time where the CPU has the
    /// instructions (`simd`).
    pub fn darken(&mut self, rect: Rect, format: &Format, alpha: u8) {
        if alpha == 0 {
            return;
        }
        if !format.bytes() || alpha == 255 {
            return self.shade(rect, 0, format, |_, _| alpha);
        }
        const BLACK: [u32; 64] = [0; 64];
        let area = rect.clip(&self.bounds());
        for y in area.y..area.y + area.height as i32 {
            for piece in self.row(area.x, y, area.width).chunks_mut(BLACK.len()) {
                mix_row(piece, &BLACK[..piece.len()], alpha);
            }
        }
    }

    /// `from`, a rectangle of `source`, enlarged `scale` times (K124):
    /// each of its pixels becomes a `scale` x `scale` square of this
    /// surface, (x, y) of the source landing at (x * scale, y * scale).
    /// How a screen too fine to read at one pixel a pixel shows a
    /// desktop laid out at its size divided by `scale`. Scale 1 is
    /// `copy`; 0 is taken as 1.
    pub fn copy_scaled(&mut self, source: &Image, from: Rect, scale: u32) {
        let scale = scale.max(1);
        if scale == 1 {
            self.copy(source, from, from.x, from.y);
            return;
        }
        let s = i64::from(scale);
        let corner = |v: i32| (i64::from(v) * s).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        self.copy_scaled_at(source, from, scale, corner(from.x), corner(from.y));
    }

    /// `from`, a rectangle of `source`, enlarged `scale` times with its
    /// top-left corner at (x, y) of this surface - a magnifier's view of
    /// part of a desktop (K127's zoom), or `copy_scaled`'s.
    pub fn copy_scaled_at(&mut self, source: &Image, from: Rect, scale: u32, x: i32, y: i32) {
        let scale = scale.max(1);
        // Scale 1 - every screen but a HiDPI one - is a plain copy: whole
        // rows at a time (`copy`), not a pixel and two divisions at a
        // time. The display presents through here: a 1024x768 screen
        // took about 2 ms the slow way, under 0.4 ms this way
        // (display-present-1).
        if scale == 1 {
            self.copy(source, from, x, y);
            return;
        }
        // How far everything moves, from the rectangle as asked (as
        // `copy`): a corner off the source does not move the rest.
        let (fx, fy) = (from.x, from.y);
        let from = from.clip(&source.bounds());
        if from.is_empty() {
            return;
        }
        let s = i64::from(scale);
        let landed = Rect::new(
            (i64::from(x) + i64::from(from.x - fx) * s).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
            (i64::from(y) + i64::from(from.y - fy) * s).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32,
            from.width.saturating_mul(scale),
            from.height.saturating_mul(scale),
        );
        let to = landed.clip(&self.bounds());
        if to.is_empty() {
            return;
        }
        // A row at a time (k229-2), not a pixel at a time: a source row
        // is widened once into `wide` (each pixel `scale` times), and that
        // row is copied whole into each of the `scale` rows that show it -
        // `copy_from_slice`, the streaming copy a scale-1 present makes.
        // The pixel-and-counter loop this replaced spent ~0.8 ns a pixel
        // writing to the framebuffer against ~0.14 ns for a row copy: a
        // doubled 2560x1440 present took 2.9 ms (k229-measure-1). The
        // copies come from `wide`, never from the rows already written:
        // the destination is the screen, whose write-combined memory is
        // slow to read. `wide` is a piece of a row on the stack (gfx has
        // no allocator): a wider row is done in pieces of it.
        let mut wide = [0u32; WIDE];
        // How far into the landed rectangle the first column is: `to` is
        // cut from `landed`, so never left of it.
        let skipped = (i64::from(to.x) - i64::from(landed.x)) as usize;
        let (bottom, width) = (i64::from(to.y) + i64::from(to.height), to.width as usize);
        let mut py = i64::from(to.y);
        while py < bottom {
            // The source row this screen row shows, and how many screen
            // rows from here on show it too (fewer at the top and bottom
            // edges, where the square is cut).
            let into = py - i64::from(landed.y);
            let sy = (i64::from(from.y) + into / s) as usize;
            let rows = (s - into % s).min(bottom - py);
            let source_row = &source.pixels[sy * source.stride + from.x as usize..];
            let mut done = 0;
            while done < width {
                let count = (width - done).min(WIDE);
                widen(&mut wide[..count], source_row, skipped + done, scale as usize);
                for row in py..py + rows {
                    self.row(to.x + done as i32, row as i32, count as u32).copy_from_slice(&wide[..count]);
                }
                done += count;
            }
            py += rows;
        }
    }

    /// A glyph (K117): `coverage`, `width` values a row, how much of
    /// each pixel it covers (0 to 255), laid on this surface in `colour`
    /// with its top-left corner at (x, y) - each pixel mixed with what is
    /// there in proportion (`Format::mix`). Cut to the surface.
    pub fn coverage(&mut self, x: i32, y: i32, width: u32, coverage: &[u8], colour: u32, format: &Format) {
        if width == 0 {
            return;
        }
        let height = (coverage.len() / width as usize) as u32;
        let to = Rect::new(x, y, width, height).clip(&self.bounds());
        for py in to.y..to.y + to.height as i32 {
            let row = (py - y) as usize * width as usize;
            let line = self.row(to.x, py, to.width);
            for (n, pixel) in line.iter_mut().enumerate() {
                let alpha = coverage[row + (to.x - x) as usize + n];
                *pixel = format.mix_light(*pixel, colour, alpha);
            }
        }
    }

    /// As `coverage`, three coverages a pixel - red, green, blue, left to
    /// right: a glyph drawn for an LCD's stripes (ttf's subpixels).
    pub fn coverage_rgb(&mut self, x: i32, y: i32, width: u32, coverage: &[u8], colour: u32, format: &Format) {
        if width == 0 {
            return;
        }
        let height = (coverage.len() / (3 * width as usize)) as u32;
        let to = Rect::new(x, y, width, height).clip(&self.bounds());
        for py in to.y..to.y + to.height as i32 {
            let row = (py - y) as usize * width as usize;
            let line = self.row(to.x, py, to.width);
            for (n, pixel) in line.iter_mut().enumerate() {
                let at = 3 * (row + (to.x - x) as usize + n);
                *pixel = format.mix_channels(*pixel, colour, [coverage[at], coverage[at + 1], coverage[at + 2]]);
            }
        }
    }

    /// `text` in TheTaaJ's font, each font pixel `scale` x `scale`, the
    /// first character's top-left corner at (x, y), one font column of
    /// space between characters. Only the glyphs' pixels are drawn: what
    /// is behind them shows through. Returns the width drawn.
    pub fn text(&mut self, x: i32, y: i32, text: &[u8], scale: u32, pixel: u32) -> u32 {
        let scale = scale.max(1);
        let advance = (font::WIDTH as u32 + 1) * scale;
        for (n, &c) in text.iter().enumerate() {
            let left = x.saturating_add((n as u32 * advance) as i32);
            for gy in 0..font::HEIGHT {
                for gx in 0..font::WIDTH {
                    if font::pixel(c, gx, gy) {
                        let cell = Rect::new(left + (gx as u32 * scale) as i32, y + (gy as u32 * scale) as i32, scale, scale);
                        self.fill(cell, pixel);
                    }
                }
            }
        }
        text.len() as u32 * advance
    }
}

/// `rect` moved by (dx, dy), or None if it would leave i32.
fn shift(rect: Rect, dx: i64, dy: i64) -> Option<Rect> {
    let x = i32::try_from(i64::from(rect.x) + dx).ok()?;
    let y = i32::try_from(i64::from(rect.y) + dy).ok()?;
    Some(Rect { x, y, ..rect })
}

/// The arrow: '#' its outline, '.' inside it, ' ' not part of it. Its
/// tip - the pixel that points - is the top-left corner.
const ARROW: [&[u8; POINTER_WIDTH]; POINTER_HEIGHT] = [
    b"#           ",
    b"##          ",
    b"#.#         ",
    b"#..#        ",
    b"#...#       ",
    b"#....#      ",
    b"#.....#     ",
    b"#......#    ",
    b"#.......#   ",
    b"#........#  ",
    b"#.........# ",
    b"#......#####",
    b"#...#..#    ",
    b"#..# #..#   ",
    b"#.#  #..#   ",
    b"##    #..#  ",
    b"#     #..#  ",
    b"       ##   ",
    b"            ",
];
pub const POINTER_WIDTH: usize = 12;
pub const POINTER_HEIGHT: usize = 19;
/// The most a screen is scaled (K124), and so the arrow.
pub const SCALE_MAX: u32 = 3;
const SAVED_MAX: usize = POINTER_WIDTH * POINTER_HEIGHT * (SCALE_MAX * SCALE_MAX) as usize;
/// The most pixels the arrow has, at the biggest scale: room enough for
/// `arrow_image` at any.
pub const ARROW_PIXELS_MAX: usize = SAVED_MAX;

/// Whether the arrow covers pixel (x, y) of its picture, and with
/// which of its two colours: Some(true) for the outline.
pub fn arrow(x: usize, y: usize) -> Option<bool> {
    match ARROW.get(y)?.get(x)? {
        b'#' => Some(true),
        b'.' => Some(false),
        _ => None,
    }
}

/// The arrow `scale` times as big (1 to SCALE_MAX), as a picture for a
/// GPU's cursor plane (k229-1): `outline` and `inside` (whole pixels as
/// the plane takes them - ARGB on virtio's) where it is drawn, `clear`
/// where it is not, row after row into `out`. Its width and height -
/// its tip, the hot spot, is (0, 0) - or None if `out` is too small.
/// The same pixels `Pointer::show` puts on a surface.
pub fn arrow_image(scale: u32, outline: u32, inside: u32, clear: u32, out: &mut [u32]) -> Option<(u32, u32)> {
    let scale = scale.clamp(1, SCALE_MAX) as usize;
    let (width, height) = (POINTER_WIDTH * scale, POINTER_HEIGHT * scale);
    let out = out.get_mut(..width * height)?;
    for (n, pixel) in out.iter_mut().enumerate() {
        *pixel = match arrow(n % width / scale, n / width / scale) {
            Some(true) => outline,
            Some(false) => inside,
            None => clear,
        };
    }
    Some((width as u32, height as u32))
}

/// The pointer on a surface: where it is, and what it covers.
pub struct Pointer {
    outline: u32,
    inside: u32,
    /// Where it is drawn now (its tip), if it is.
    shown: Option<(i32, i32)>,
    /// What was there before it was drawn: the rectangle under it, cut
    /// to the surface, row by row.
    saved: [u32; SAVED_MAX],
    saved_rect: Rect,
    /// Each of the arrow's pixels a square this big (K124).
    scale: u32,
}

impl Pointer {
    pub fn new(outline: u32, inside: u32) -> Pointer {
        Pointer::scaled(outline, inside, 1)
    }

    /// An arrow `scale` times as big (1 to SCALE_MAX), for a screen
    /// that is scaled (K124).
    pub fn scaled(outline: u32, inside: u32, scale: u32) -> Pointer {
        Pointer { outline, inside, shown: None, saved: [0; SAVED_MAX], saved_rect: Rect::default(), scale: scale.clamp(1, SCALE_MAX) }
    }

    /// Where it is drawn, if it is.
    pub fn shown(&self) -> Option<(i32, i32)> {
        self.shown
    }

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

    /// Whether, drawn where it is, it overlaps `rect` - so whoever is
    /// about to draw there knows to hide it first.
    pub fn covers(&self, rect: &Rect) -> bool {
        self.shown.is_some() && !self.saved_rect.clip(rect).is_empty()
    }
}

/// `Format::mix` for a format whose channels are the bytes at 0, 8 and
/// 16 (`Format::bytes`), the bytes at 0 and 16 mixed together in one
/// multiplication, the one at 8 in another (K231: a translucent
/// window's every pixel). round(x / 255) is (t + (t >> 8)) >> 8 with
/// t = x + 128, exact for every x up to 255 x 255 - so the same pixel
/// as `mix`, checked for every channel value and alpha (the test below,
/// and desktop-17's journal). About twice as fast as `mix`'s three
/// divisions: a 1920 x 1080 window in 2.5 to 4 ms on the host, not 5.3
/// to 8 (desktop-17's journal has the measurement).
fn mix_bytes(under: u32, over: u32, alpha: u8) -> u32 {
    let (a, b) = (u32::from(alpha), 255 - u32::from(alpha));
    let outer = (over & 0x00FF_00FF) * a + (under & 0x00FF_00FF) * b + 0x0080_0080;
    let outer = ((outer + ((outer >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
    let middle = (over & 0x0000_FF00) * a + (under & 0x0000_FF00) * b + 0x0000_8000;
    let middle = ((middle + ((middle >> 8) & 0x00FF_FF00)) >> 8) & 0x0000_FF00;
    outer | middle
}

/// Pixels `copy_scaled_at` widens a source row into at a time: 4 KiB of
/// the stack. A 2560-pixel screen row is three pieces.
const WIDE: usize = 1024;

/// `out[i]` is `row[(skip + i) / scale]`: the part of a source row's
/// widened copy (each pixel `scale` times) that starts `skip` pixels in.
/// Scales 2 and 3 - every HiDPI screen - get their own copy of the loop,
/// with the square's width known: two or three stores a pixel.
fn widen(out: &mut [u32], row: &[u32], skip: usize, scale: usize) {
    match scale {
        2 => widen_by(out, row, skip, 2),
        3 => widen_by(out, row, skip, 3),
        _ => widen_by(out, row, skip, scale),
    }
}

#[inline(always)]
fn widen_by(out: &mut [u32], row: &[u32], skip: usize, scale: usize) {
    let (mut sx, into) = (skip / scale, skip % scale);
    let mut out = out;
    // The rest of a square cut at the left.
    if into != 0 {
        let (head, rest) = out.split_at_mut((scale - into).min(out.len()));
        head.fill(row[sx]);
        sx += 1;
        out = rest;
    }
    let whole = out.len() / scale;
    let mut squares = out.chunks_exact_mut(scale);
    for (square, &pixel) in (&mut squares).zip(&row[sx..sx + whole]) {
        square.fill(pixel);
    }
    // A square cut at the right.
    let tail = squares.into_remainder();
    if !tail.is_empty() {
        tail.fill(row[sx + whole]);
    }
}

/// Each pixel of `under` with the same pixel of `over` laid on it at
/// `alpha`, as `mix_bytes` mixes (k229-2): four pixels at a time where
/// the CPU has the instructions (`simd`), the last few - or all, where
/// it has not - one at a time. Bit for bit the same pixels either way
/// (the tests check every value through both).
fn mix_row(under: &mut [u32], over: &[u32], alpha: u8) {
    let done = simd::mix_row(simd::way(), under, over, alpha);
    for (under, &over) in under[done..].iter_mut().zip(&over[done..]) {
        *under = mix_bytes(*under, over, alpha);
    }
}

/// The rounded mean of each of the four bytes of `a` and `b`,
/// (a + b + 1) / 2 a byte at a time - what SSE2's `pavgb`, AVX2's
/// `vpavgb` and NEON's `urhadd` do (look-1's blur, `gui::blur`).
pub fn avg_bytes(a: u32, b: u32) -> u32 {
    // (a | b) - ((a ^ b) >> 1) per byte: the rounded-up mean with no
    // carry from one byte into the next (the shifted bit masked off).
    (a | b).wrapping_sub(((a ^ b) >> 1) & 0x7F7F_7F7F)
}

/// Each pixel of `out` the `avg_bytes` of the same pixels of `a` and `b`
/// (look-1's blur): sixteen bytes at a time with SSE2 or NEON, 32 with
/// AVX2 - the same bytes either way, the tests check every way. As far
/// as the shortest of the three.
pub fn avg_row(out: &mut [u32], a: &[u32], b: &[u32]) {
    let count = out.len().min(a.len()).min(b.len());
    let (out, a, b) = (&mut out[..count], &a[..count], &b[..count]);
    let done = simd::avg_row(simd::way(), out, a, b);
    for ((out, &a), &b) in out[done..].iter_mut().zip(&a[done..]).zip(&b[done..]) {
        *out = avg_bytes(a, b);
    }
}

/// Which instructions `mix_row` mixes with (batch2-gui-fix-1): one
/// pixel at a time, four (SSE2 or NEON), or eight (AVX2, only with the
/// proof that this CPU has it). `simd::way` chooses the widest the CPU
/// has; the tests choose narrower ones too, so every way is run and
/// checked on one machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    // Chosen by `simd::way` only where there is no SIMD; the tests ask
    // for it everywhere.
    #[cfg_attr(any(all(target_arch = "x86_64", target_feature = "sse2"), all(target_arch = "aarch64", target_feature = "neon")), allow(dead_code))]
    Scalar,
    #[cfg_attr(not(any(all(target_arch = "x86_64", target_feature = "sse2"), all(target_arch = "aarch64", target_feature = "neon"))), allow(dead_code))]
    Four,
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    Avx2(simd::HasAvx2),
}

impl Way {
    /// Its name, as `mix_simd` says it.
    fn name(self) -> &'static str {
        match self {
            Way::Scalar => "none",
            Way::Four => MIX_SIMD,
            #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
            Way::Avx2(_) => "AVX2",
        }
    }
}

/// The instructions `blend` mixes with, four pixels at a time: "SSE2",
/// "NEON", or "none" where every pixel goes through `mix_bytes`.
///
/// On x86-64 the blend takes AVX2 where the CPU has it (gui-fast-1):
/// `mix_simd` says which this CPU uses.
pub const MIX_SIMD: &str = if cfg!(all(target_arch = "x86_64", target_feature = "sse2")) {
    "SSE2"
} else if cfg!(all(target_arch = "aarch64", target_feature = "neon")) {
    "NEON"
} else {
    "none"
};

/// The instructions `blend` mixes with on this CPU: "AVX2" where an
/// x86-64 has it, else `MIX_SIMD`.
pub fn mix_simd() -> &'static str {
    simd::way().name()
}

/// `mix_row` checked against `mix_bytes` on the machine it runs on
/// (k229-2): every alpha, with rows of 16 pixels of scattered values,
/// four rows an alpha - (pixels checked, pixels that differ). The host
/// tests check every value, but only through the host's own SIMD path;
/// the display runs this once at its start, so an AArch64 boot says
/// whether NEON mixed as the scalar code does. 16,256 pixels: tens of
/// microseconds, a few milliseconds under TCG.
pub fn mix_check() -> (u32, u32) {
    let (mut checked, mut wrong) = (0, 0);
    for alpha in 1..255u8 {
        for k in 0..4u32 {
            let value = |j: u32, salt: u32| (u32::from(alpha) << 8 | k << 5 | j).wrapping_mul(0x9E37_79B9) ^ salt;
            let over: [u32; 16] = core::array::from_fn(|j| value(j as u32, 0x85EB_CA6B));
            let under: [u32; 16] = core::array::from_fn(|j| value(j as u32, 0xC2B2_AE35).rotate_left(13));
            let mut mixed = under;
            mix_row(&mut mixed, &over, alpha);
            for ((&got, &u), &o) in mixed.iter().zip(&under).zip(&over) {
                checked += 1;
                wrong += u32::from(got != mix_bytes(u, o, alpha));
            }
        }
    }
    (checked, wrong)
}

/// `mix_bytes` four pixels at a time (k229-2). The blend was ~10 times
/// a copy per pixel (k229-measure-1: a translucent 1920x1080 frame 4.9
/// ms against 1.6 solid). Each channel byte is widened to 16 bits,
/// so the exact rounding of `mix_bytes` holds in every lane:
/// t = over x a + under x (255 - a) + 128, at most 65,153; then
/// (t + (t >> 8)) >> 8, at most 65,407 before the shift - no lane
/// overflows. The fourth byte, which `mix_bytes` leaves 0, is mixed
/// too and then cleared.
///
/// `mix_row` returns how many pixels it did, a multiple of four; the
/// caller does the rest with `mix_bytes`. Only baseline instructions:
/// SSE2 is in every x86-64 (TheTaaJ's programs are built with it, the
/// kernel without - there `mix_row` does nothing), NEON in every
/// AArch64 that runs TheTaaJ's programs (aarch64-unknown-none has it).
/// desktop-17 found that the compiler's own vectorising of `mix_bytes`
/// gained nothing, so these are written out.
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod simd {
    use core::arch::x86_64::*;
    use core::sync::atomic::{AtomicU8, Ordering};

    use super::Way;

    /// Proof that this CPU has AVX2 and the system saves its registers:
    /// made only by `avx2`, so `Way::Avx2` - which runs AVX2's
    /// instructions - cannot be chosen on a CPU without them.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) struct HasAvx2(());

    /// The widest way this CPU has: AVX2's eight pixels at a time, else
    /// SSE2's four. Under test, no wider than the test asks
    /// (`tests::narrowed`).
    pub(crate) fn way() -> Way {
        let widest = avx2().map_or(Way::Four, Way::Avx2);
        #[cfg(test)]
        let widest = super::tests::narrowed(widest);
        widest
    }

    /// Mixed `way`'s way: how many pixels it did - a multiple of four,
    /// the caller doing the rest one at a time. Eight pixels at a time
    /// with AVX2 (gui-fast-1), the same arithmetic in each 128-bit
    /// half, and a row's last 4 to 7 pixels through SSE2.
    pub(crate) fn mix_row(way: Way, under: &mut [u32], over: &[u32], alpha: u8) -> usize {
        match way {
            Way::Scalar => 0,
            Way::Four => mix_row_sse2(under, over, alpha),
            Way::Avx2(HasAvx2(())) => {
                // SAFETY: a `HasAvx2` is made only where `avx2` found
                // AVX2 on this CPU, and the system saving its registers.
                let done = unsafe { mix_row_avx2(under, over, alpha) };
                done + mix_row_sse2(&mut under[done..], &over[done.min(over.len())..], alpha)
            }
        }
    }

    /// `avg_row`'s way: how many it did, a multiple of four; all three
    /// slices are one length.
    pub(crate) fn avg_row(way: Way, out: &mut [u32], a: &[u32], b: &[u32]) -> usize {
        match way {
            Way::Scalar => 0,
            Way::Four => avg_row_sse2(out, a, b),
            Way::Avx2(HasAvx2(())) => {
                // SAFETY: a `HasAvx2` is made only where `avx2` found
                // AVX2 on this CPU, and the system saving its registers.
                let done = unsafe { avg_row_avx2(out, a, b) };
                done + avg_row_sse2(&mut out[done..], &a[done..], &b[done..])
            }
        }
    }

    fn avg_row_sse2(out: &mut [u32], a: &[u32], b: &[u32]) -> usize {
        let count = out.len() & !3;
        // SAFETY: SSE2 is on for this build (the module's cfg). Each
        // unaligned load and store covers pixels i..i + 4, with
        // i + 4 <= count <= each slice's length (the caller's one).
        unsafe {
            let mut i = 0;
            while i < count {
                let x = _mm_loadu_si128(a.as_ptr().add(i).cast());
                let y = _mm_loadu_si128(b.as_ptr().add(i).cast());
                _mm_storeu_si128(out.as_mut_ptr().add(i).cast(), _mm_avg_epu8(x, y));
                i += 4;
            }
        }
        count
    }

    /// # Safety
    ///
    /// The CPU must have AVX2, and the system must save its registers.
    #[target_feature(enable = "avx2")]
    unsafe fn avg_row_avx2(out: &mut [u32], a: &[u32], b: &[u32]) -> usize {
        let count = out.len() & !7;
        let mut i = 0;
        while i < count {
            // SAFETY: AVX2 is there (the caller's promise); each
            // unaligned load and store covers pixels i..i + 8 <= count.
            unsafe {
                let x = _mm256_loadu_si256(a.as_ptr().add(i).cast());
                let y = _mm256_loadu_si256(b.as_ptr().add(i).cast());
                _mm256_storeu_si256(out.as_mut_ptr().add(i).cast(), _mm256_avg_epu8(x, y));
            }
            i += 8;
        }
        count
    }

    /// AVX2's, if the CPU has it: asked once (`detect`), then kept.
    pub(crate) fn avx2() -> Option<HasAvx2> {
        static ASKED: AtomicU8 = AtomicU8::new(0);
        kept(&ASKED, detect).then_some(HasAvx2(()))
    }

    /// `ask`'s answer, kept in `cell` (0 not asked yet, 1 no, 2 yes):
    /// asked only the first time.
    pub(crate) fn kept(cell: &AtomicU8, ask: impl FnOnce() -> bool) -> bool {
        match cell.load(Ordering::Relaxed) {
            1 => false,
            2 => true,
            _ => {
                let yes = ask();
                cell.store(if yes { 2 } else { 1 }, Ordering::Relaxed);
                yes
            }
        }
    }

    /// This CPU's answer to `has_avx2`, from CPUID and XGETBV.
    #[cold]
    #[inline(never)]
    fn detect() -> bool {
        #[allow(unused_unsafe)]
        // SAFETY: every x86_64 CPU has CPUID, and leaves 0 and 1.
        let (highest, leaf1) = unsafe { (__cpuid(0).eax, __cpuid(1)) };
        has_avx2(
            highest,
            leaf1.ecx,
            || {
                #[allow(unused_unsafe)]
                // SAFETY: leaf 7 is there: `has_avx2` asks only when leaf
                // 0 said so.
                unsafe { __cpuid_count(7, 0) }.ebx
            },
            || {
                let (xcr0, _high): (u32, u32);
                // SAFETY: `has_avx2` asks only when OSXSAVE is set, so
                // XGETBV with ECX = 0 is allowed at any privilege; it
                // reads, and changes nothing.
                unsafe { core::arch::asm!("xgetbv", in("ecx") 0u32, out("eax") xcr0, out("edx") _high, options(nomem, nostack, preserves_flags)) };
                xcr0
            },
        )
    }

    /// Whether AVX2 may be used: the CPU has it (CPUID leaf 7 EBX bit
    /// 5) with AVX and OSXSAVE (leaf 1 ECX bits 28 and 27), and the
    /// system saves the YMM registers (XCR0's SSE and AVX bits). Leaf 7
    /// is read only if leaf 0's `highest` has it, XCR0 only with
    /// OSXSAVE - each a question to the CPU, asked only when allowed.
    pub(crate) fn has_avx2(highest: u32, leaf1_ecx: u32, leaf7_ebx: impl FnOnce() -> u32, xcr0: impl FnOnce() -> u32) -> bool {
        let avx = (1 << 27) | (1 << 28);
        if highest < 7 || leaf1_ecx & avx != avx {
            return false;
        }
        if leaf7_ebx() & (1 << 5) == 0 {
            return false;
        }
        xcr0() & 0b110 == 0b110
    }

    /// `mix_row`'s eight at a time: how many it did, a multiple of 8.
    ///
    /// # Safety
    ///
    /// The CPU must have AVX2, and the system must save its registers
    /// (`avx2`).
    #[target_feature(enable = "avx2")]
    unsafe fn mix_row_avx2(under: &mut [u32], over: &[u32], alpha: u8) -> usize {
        let count = under.len().min(over.len()) & !7;
        let zero = _mm256_setzero_si256();
        let a = _mm256_set1_epi16(i16::from(alpha));
        let b = _mm256_set1_epi16(255 - i16::from(alpha));
        let half = _mm256_set1_epi16(128);
        let colours = _mm256_set1_epi32(0x00FF_FFFF);
        let mut i = 0;
        while i < count {
            // SAFETY: pixels i..i + 8, with i + 8 <= count, no more than
            // either slice's length; unaligned loads and stores.
            unsafe {
                let u = _mm256_loadu_si256(under.as_ptr().add(i).cast());
                let o = _mm256_loadu_si256(over.as_ptr().add(i).cast());
                // unpack and pack work within each 128-bit half, so each
                // pixel comes back where it was.
                let low = mix16(_mm256_unpacklo_epi8(u, zero), _mm256_unpacklo_epi8(o, zero), a, b, half);
                let high = mix16(_mm256_unpackhi_epi8(u, zero), _mm256_unpackhi_epi8(o, zero), a, b, half);
                let mixed = _mm256_and_si256(_mm256_packus_epi16(low, high), colours);
                _mm256_storeu_si256(under.as_mut_ptr().add(i).cast(), mixed);
            }
            i += 8;
        }
        count
    }

    /// Sixteen channels in 16-bit lanes, as `mix8`.
    #[inline]
    #[target_feature(enable = "avx2")]
    fn mix16(under: __m256i, over: __m256i, a: __m256i, b: __m256i, half: __m256i) -> __m256i {
        let t = _mm256_add_epi16(_mm256_add_epi16(_mm256_mullo_epi16(over, a), _mm256_mullo_epi16(under, b)), half);
        _mm256_srli_epi16::<8>(_mm256_add_epi16(t, _mm256_srli_epi16::<8>(t)))
    }

    pub(crate) fn mix_row_sse2(under: &mut [u32], over: &[u32], alpha: u8) -> usize {
        let count = under.len().min(over.len()) & !3;
        // SAFETY: SSE2 is on for this build (the module's cfg), so these
        // instructions exist. Each load and store is unaligned
        // (`loadu`/`storeu`) and covers pixels i..i + 4, with i + 4 <=
        // count, which is no more than either slice's length.
        unsafe {
            let zero = _mm_setzero_si128();
            let a = _mm_set1_epi16(i16::from(alpha));
            let b = _mm_set1_epi16(255 - i16::from(alpha));
            let half = _mm_set1_epi16(128);
            let colours = _mm_set1_epi32(0x00FF_FFFF);
            let mut i = 0;
            while i < count {
                let u = _mm_loadu_si128(under.as_ptr().add(i).cast());
                let o = _mm_loadu_si128(over.as_ptr().add(i).cast());
                let low = mix8(_mm_unpacklo_epi8(u, zero), _mm_unpacklo_epi8(o, zero), a, b, half);
                let high = mix8(_mm_unpackhi_epi8(u, zero), _mm_unpackhi_epi8(o, zero), a, b, half);
                let mixed = _mm_and_si128(_mm_packus_epi16(low, high), colours);
                _mm_storeu_si128(under.as_mut_ptr().add(i).cast(), mixed);
                i += 4;
            }
        }
        count
    }

    /// Eight channels in 16-bit lanes (each 0..=255): mixed and rounded
    /// as `mix_bytes` does, still in 16-bit lanes (each 0..=255, so
    /// `packus` packs them back unchanged).
    #[inline(always)]
    fn mix8(under: __m128i, over: __m128i, a: __m128i, b: __m128i, half: __m128i) -> __m128i {
        // SAFETY: SSE2 is on for this build; these only compute.
        unsafe {
            let t = _mm_add_epi16(_mm_add_epi16(_mm_mullo_epi16(over, a), _mm_mullo_epi16(under, b)), half);
            _mm_srli_epi16::<8>(_mm_add_epi16(t, _mm_srli_epi16::<8>(t)))
        }
    }
}

/// The same for AArch64, in NEON: `umull`/`umlal` multiply the bytes
/// into 16-bit lanes, and `addhn` - the high byte of t + (t >> 8) -
/// is the final shift and the narrowing in one.
#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
mod simd {
    use super::Way;
    use core::arch::aarch64::*;

    /// NEON's four pixels at a time, in every AArch64 that runs
    /// TheTaaJ's programs; under test, as the test asks.
    pub(crate) fn way() -> Way {
        #[cfg(test)]
        return super::tests::narrowed(Way::Four);
        #[cfg(not(test))]
        Way::Four
    }

    /// Mixed `way`'s way: how many pixels it did, a multiple of four.
    pub(crate) fn mix_row(way: Way, under: &mut [u32], over: &[u32], alpha: u8) -> usize {
        if way == Way::Scalar {
            return 0;
        }
        let count = under.len().min(over.len()) & !3;
        // SAFETY: NEON is on for this build (the module's cfg). Each
        // load and store covers pixels i..i + 4, with i + 4 <= count,
        // which is no more than either slice's length; `vld1q_u8` needs
        // no alignment, and `vst1q_u32` only a u32's, which the slice
        // has (strict-align targets included).
        unsafe {
            let a = vdup_n_u8(alpha);
            let b = vdup_n_u8(255 - alpha);
            let half = vdupq_n_u16(128);
            let colours = vdupq_n_u32(0x00FF_FFFF);
            let mut i = 0;
            while i < count {
                let u = vld1q_u8(under.as_ptr().add(i).cast());
                let o = vld1q_u8(over.as_ptr().add(i).cast());
                let low = mix8(vget_low_u8(u), vget_low_u8(o), a, b, half);
                let high = mix8(vget_high_u8(u), vget_high_u8(o), a, b, half);
                let mixed = vandq_u32(vreinterpretq_u32_u8(vcombine_u8(low, high)), colours);
                vst1q_u32(under.as_mut_ptr().add(i), mixed);
                i += 4;
            }
        }
        count
    }

    /// `avg_row`'s way: how many it did, a multiple of four; all three
    /// slices are one length.
    pub(crate) fn avg_row(way: Way, out: &mut [u32], a: &[u32], b: &[u32]) -> usize {
        if way == Way::Scalar {
            return 0;
        }
        let count = out.len() & !3;
        // SAFETY: NEON is on for this build. Each load and store covers
        // pixels i..i + 4 <= count <= each slice's length; `vld1q_u8`
        // and `vst1q_u8` need no alignment.
        unsafe {
            let mut i = 0;
            while i < count {
                let x = vld1q_u8(a.as_ptr().add(i).cast());
                let y = vld1q_u8(b.as_ptr().add(i).cast());
                vst1q_u8(out.as_mut_ptr().add(i).cast(), vrhaddq_u8(x, y));
                i += 4;
            }
        }
        count
    }

    /// Eight channel bytes mixed and rounded as `mix_bytes` does.
    #[inline(always)]
    fn mix8(under: uint8x8_t, over: uint8x8_t, a: uint8x8_t, b: uint8x8_t, half: uint16x8_t) -> uint8x8_t {
        // SAFETY: NEON is on for this build; these only compute.
        unsafe {
            let t = vaddq_u16(vmlal_u8(vmull_u8(over, a), under, b), half);
            vaddhn_u16(t, vshrq_n_u16::<8>(t))
        }
    }
}

/// No SIMD here (the kernel's soft-float builds, other CPUs): every
/// pixel goes through `mix_bytes`.
#[cfg(not(any(all(target_arch = "x86_64", target_feature = "sse2"), all(target_arch = "aarch64", target_feature = "neon"))))]
mod simd {
    use super::Way;

    pub(crate) fn way() -> Way {
        Way::Scalar
    }

    pub(crate) fn mix_row(_way: Way, _under: &mut [u32], _over: &[u32], _alpha: u8) -> usize {
        0
    }

    pub(crate) fn avg_row(_way: Way, _out: &mut [u32], _a: &[u32], _b: &[u32]) -> usize {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas(height: u32, stride: usize) -> Vec<u32> {
        (0..stride * height as usize).map(|n| n as u32).collect()
    }

    #[test]
    fn a_pixel_is_put_where_the_format_says() {
        assert_eq!(Format::XRGB8888.pixel(0x12, 0x34, 0x56), 0x0012_3456);
        // Blue at the top, as some cards have it.
        let bgr = Format { red_size: 8, red_shift: 0, green_size: 8, green_shift: 8, blue_size: 8, blue_shift: 16 };
        assert_eq!(bgr.pixel(0x12, 0x34, 0x56), 0x0056_3412);
        // Five, six and five bits: the top bits of each 8-bit value.
        let rgb565 = Format { red_size: 5, red_shift: 11, green_size: 6, green_shift: 5, blue_size: 5, blue_shift: 0 };
        assert_eq!(rgb565.pixel(0xFF, 0xFF, 0xFF), 0xFFFF);
        // red 10000, green 010000, blue 00001
        assert_eq!(rgb565.pixel(0x80, 0x40, 0x08), 0b1000_0010_0000_0001);
        let none = Format { red_size: 0, ..Format::XRGB8888 };
        assert_eq!(none.pixel(0xFF, 0, 0), 0);
    }

    #[test]
    fn mixing_bytes_two_at_a_time_is_mix_for_every_value() {
        let format = Format::XRGB8888;
        assert!(format.bytes());
        assert!(Format { red_shift: 0, blue_shift: 16, ..format }.bytes());
        assert!(!Format { red_size: 5, red_shift: 11, green_size: 6, green_shift: 5, blue_size: 5, blue_shift: 0 }.bytes());
        // Every channel value under and over, at every alpha: each
        // channel is mixed alone, so this is every case there is.
        for alpha in 1..255u8 {
            for u in 0..256u32 {
                for o in (0..256u32).step_by(if cfg!(debug_assertions) { 15 } else { 1 }) {
                    let (under, over) = (u | (255 - u) << 8 | u << 16, o | o << 8 | (255 - o) << 16);
                    assert_eq!(mix_bytes(under, over, alpha), format.mix(under, over, alpha));
                }
            }
        }
    }

    /// The pixels `mix_bytes` makes of `under` and `over` at `alpha`,
    /// one at a time: what `mix_row` and `simd::mix_row` must match.
    fn mixed_one_by_one(under: &[u32], over: &[u32], alpha: u8) -> Vec<u32> {
        under.iter().zip(over).map(|(&u, &o)| mix_bytes(u, o, alpha)).collect()
    }

    #[test]
    fn mixing_four_at_a_time_is_mix_bytes_for_every_value() {
        // k229-2: every channel value under and over at every alpha, as
        // above, through the SIMD path alone (where this CPU has one)
        // and through `mix_row`. A row holds every `over` against one
        // `under`; the fourth byte is not 0 (a window's pixels may have
        // anything there) and must come out 0, as from `mix_bytes`.
        let step = if cfg!(debug_assertions) { 15 } else { 1 };
        let over: Vec<u32> = (0..256u32).step_by(step).map(|o| 0xA500_0000 | o | o << 8 | (255 - o) << 16).collect();
        let mut simd_did = 0;
        for alpha in 1..255u8 {
            for u in 0..256u32 {
                let under = vec![0x5A00_0000 | u | (255 - u) << 8 | u << 16; over.len()];
                let want = mixed_one_by_one(&under, &over, alpha);
                let mut pixels = under.clone();
                let done = simd::mix_row(simd::way(), &mut pixels, &over, alpha);
                assert_eq!(&pixels[..done], &want[..done], "alpha {alpha}, under {u}");
                assert_eq!(&pixels[done..], &under[done..], "the SIMD path went past what it said it did");
                simd_did += done;
                let mut pixels = under.clone();
                mix_row(&mut pixels, &over, alpha);
                assert_eq!(pixels, want, "alpha {alpha}, under {u}");
            }
        }
        // On the two CPUs with a SIMD path, it did all but each row's
        // last few (256 / 18 pixels a row: a multiple of four).
        if cfg!(any(all(target_arch = "x86_64", target_feature = "sse2"), all(target_arch = "aarch64", target_feature = "neon"))) {
            assert_eq!(simd_did, 254 * 256 * (over.len() & !3));
        }
    }

    #[test]
    fn a_shade_is_mix_a_pixel_at_a_time_cut_to_the_surface() {
        // gui-fast-1: `shade` against the get, mix, put it replaced -
        // on XRGB8888 (`mix_bytes`) and on RGB565 (`mix`), a rectangle
        // reaching off the surface, alphas 0 to 255 across it.
        let rgb565 = Format { red_size: 5, red_shift: 11, green_size: 6, green_shift: 5, blue_size: 5, blue_shift: 0 };
        for format in [Format::XRGB8888, rgb565] {
            let mut pixels = canvas(12, 16);
            let mut want = pixels.clone();
            // 0 (left as it is) and 255 (the colour) among them.
            let alpha = |x: i32, y: i32| match (x + y) % 7 {
                0 => 0,
                1 => 255,
                _ => ((x * 37 + y * 101) & 0xFF) as u8,
            };
            let rect = Rect::new(-3, 2, 14, 20);
            Surface::new(&mut pixels, 16, 12, 16).unwrap().shade(rect, 0x0012_3456, &format, alpha);
            let mut slow = Surface::new(&mut want, 16, 12, 16).unwrap();
            let area = rect.clip(&slow.bounds());
            for y in area.y..area.y + area.height as i32 {
                for x in area.x..area.x + area.width as i32 {
                    let a = alpha(x, y);
                    if a != 0 {
                        let under = slow.get(x, y).unwrap();
                        slow.put(x, y, format.mix(under, 0x0012_3456, a));
                    }
                }
            }
            assert_eq!(pixels, want);
        }
    }

    #[test]
    fn a_mean_of_rows_is_each_byte_s_rounded_mean_in_every_way() {
        for (a, b) in [(0u32, 0u32), (0xFFFF_FFFF, 0), (0x0102_0304, 0x0403_0201), (0x00FF_00FF, 0x0001_0001), (0x8080_8080, 0x7F7F_7F7F)] {
            let want = (0..4).fold(0u32, |out, k| {
                let (x, y) = ((a >> (8 * k)) & 0xFF, (b >> (8 * k)) & 0xFF);
                out | ((x + y + 1) / 2) << (8 * k)
            });
            assert_eq!((avg_bytes(a, b), avg_bytes(b, a)), (want, want), "{a:08x} {b:08x}");
        }
        // Every pair of byte values, and rows of each length to 40 (the
        // SIMD widths and their rests), each way.
        let values: Vec<u32> = (0..256u32).map(|v| v * 0x0101_0101 ^ 0x00FF_0000).collect();
        let exact = |a: u32, b: u32| (0..4).fold(0u32, |w, s| w | ((((a >> (8 * s)) & 0xFF) + ((b >> (8 * s)) & 0xFF) + 1) / 2) << (8 * s));
        for ask in [Ask::Scalar, Ask::Four, Ask::Widest] {
            with_way(ask, || {
                for &x in values.iter().step_by(if cfg!(debug_assertions) { 5 } else { 1 }) {
                    let a: Vec<u32> = (0..256u32).map(|k| x.rotate_left(k % 32)).collect();
                    let mut out = vec![0u32; 256];
                    avg_row(&mut out, &a, &values);
                    for k in 0..256 {
                        assert_eq!(out[k], exact(a[k], values[k]), "{ask:?} {k}");
                    }
                }
                for length in 0..40usize {
                    let a: Vec<u32> = (0..length as u32).map(|k| k.wrapping_mul(0x9E37_79B9)).collect();
                    let b: Vec<u32> = (0..length as u32 + 3).map(|k| k.wrapping_mul(0x85EB_CA6B)).collect();
                    let mut out = vec![7u32; length + 1];
                    avg_row(&mut out, &a, &b);
                    assert!((0..length).all(|k| out[k] == avg_bytes(a[k], b[k])), "{ask:?} {length}");
                    assert_eq!(out[length], 7, "as far as the shortest");
                }
            });
        }
    }

    #[test]
    fn a_scaled_blend_takes_the_nearest_pixel_in_every_way() {
        // look-1: `blend_scaled` against the same worked out a pixel at a
        // time - shrunk (a ghost at 90%), the same size, stretched; cut
        // by the surface; XRGB8888 through each way of `mix_row`, rows
        // wider than WIDE, RGB565, alphas 0 to 255.
        let rgb565 = Format { red_size: 5, red_shift: 11, green_size: 6, green_shift: 5, blue_size: 5, blue_shift: 0 };
        let source: Vec<u32> = (0..1200u32 * 6).map(|n| n.wrapping_mul(0x9E37_79B9) & 0x00FF_FFFF).collect();
        let image = Image::new(&source, 1200, 6, 1200).unwrap();
        let mut asks = vec![Ask::Scalar, Ask::Four];
        if simd::way() != Way::Four {
            asks.push(Ask::Widest);
        }
        let cases = [
            (Rect::new(0, 0, 100, 6), Rect::new(5, 0, 90, 5)),
            (Rect::new(10, 1, 50, 4), Rect::new(-7, -1, 50, 4)),
            (Rect::new(0, 0, 30, 3), Rect::new(3, 2, 77, 9)),
            (Rect::new(0, 0, 1200, 6), Rect::new(-40, 1, 1180, 6)),
            (Rect::new(1190, 4, 40, 40), Rect::new(0, 0, 9, 9)),
        ];
        for ask in asks {
            for format in [Format::XRGB8888, rgb565] {
                for alpha in [0u8, 1, 128, 230, 255] {
                    for (from, to) in cases {
                        let mut pixels = canvas(12, 1200);
                        let mut want = pixels.clone();
                        with_way(ask, || Surface::new(&mut pixels, 1200, 12, 1200).unwrap().blend_scaled(&image, from, to, alpha, &format));
                        let from = from.clip(&image.bounds());
                        let mut slow = Surface::new(&mut want, 1200, 12, 1200).unwrap();
                        let area = to.clip(&slow.bounds());
                        if alpha != 0 && !from.is_empty() {
                            for y in area.y..area.y + area.height as i32 {
                                for x in area.x..area.x + area.width as i32 {
                                    // The source pixel under the destination
                                    // pixel's centre, in 16.16 steps - within a
                                    // pixel of the exact one (checked).
                                    let near = |d: i32, size: u32, onto: u32| {
                                        let step = (u64::from(size) << 16) / u64::from(onto);
                                        let fixed = ((d as u64 * step + step / 2) >> 16).min(u64::from(size) - 1);
                                        let exact = ((2 * d + 1) as u64 * u64::from(size)) / (2 * u64::from(onto));
                                        assert!(fixed.abs_diff(exact.min(u64::from(size) - 1)) <= 1);
                                        fixed
                                    };
                                    let (sx, sy) = (near(x - to.x, from.width, to.width), near(y - to.y, from.height, to.height));
                                    let over = source[(from.y as usize + sy as usize) * 1200 + from.x as usize + sx as usize];
                                    let under = slow.get(x, y).unwrap();
                                    slow.put(x, y, format.mix(under, over, alpha));
                                }
                            }
                        }
                        assert_eq!(pixels, want, "{ask:?}, {from:?} to {to:?}, alpha {alpha}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_darkening_is_a_shade_of_black_in_every_way() {
        // look-1: `darken` against `shade` with one alpha - XRGB8888
        // through each way `mix_row` has (rows longer than its 64-pixel
        // pieces, and not a multiple of 4 or 8), RGB565 and the two ends
        // through `shade` itself - a rectangle reaching off the surface.
        let rgb565 = Format { red_size: 5, red_shift: 11, green_size: 6, green_shift: 5, blue_size: 5, blue_shift: 0 };
        let mut asks = vec![Ask::Scalar, Ask::Four];
        if simd::way() != Way::Four {
            asks.push(Ask::Widest);
        }
        for ask in asks {
            for format in [Format::XRGB8888, rgb565] {
                for alpha in [0u8, 1, 64, 96, 127, 200, 254, 255] {
                    let mut pixels = canvas(9, 150);
                    let mut want = pixels.clone();
                    let rect = Rect::new(-5, 2, 147, 20);
                    with_way(ask, || Surface::new(&mut pixels, 150, 9, 150).unwrap().darken(rect, &format, alpha));
                    Surface::new(&mut want, 150, 9, 150).unwrap().shade(rect, 0, &format, |_, _| alpha);
                    assert_eq!(pixels, want, "{ask:?}, alpha {alpha}");
                }
            }
        }
    }

    #[test]
    fn moving_down_is_moving_up_the_other_way() {
        // A part cut by the surface's bottom and left edges, moved down 3
        // rows: each row has the one 3 above it, the top 3 kept, nothing
        // outside the part touched.
        let (width, height, stride) = (10u32, 8u32, 12usize);
        let mut pixels = canvas(height, stride);
        let before = pixels.clone();
        let rect = Rect::new(-2, 2, 7, 9);
        Surface::new(&mut pixels, width, height, stride).unwrap().move_down(rect, 3);
        for y in 0..height as usize {
            for x in 0..stride {
                let inside = x < 5 && (2..8).contains(&y);
                let want = if inside && y >= 5 { before[(y - 3) * stride + x] } else { before[y * stride + x] };
                assert_eq!(pixels[y * stride + x], want, "({x}, {y})");
            }
        }
        // As far as the part is high, or further: nothing.
        let mut same = before.clone();
        Surface::new(&mut same, width, height, stride).unwrap().move_down(rect, 6);
        assert_eq!(same, before);
    }

    /// The SSE2 path alone (gui-fast-1): on a CPU with AVX2 `mix_row`
    /// leaves it only a row's last few pixels.
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    #[test]
    fn mixing_four_at_a_time_without_avx2_is_mix_bytes_for_every_value() {
        let step = if cfg!(debug_assertions) { 15 } else { 1 };
        let over: Vec<u32> = (0..256u32).step_by(step).map(|o| 0xAB00_0000 | o | o << 8 | (255 - o) << 16).collect();
        for alpha in 1..255u8 {
            for u in (0..256u32).step_by(step) {
                let under: Vec<u32> = over.iter().map(|_| 0x5500_0000 | u | (255 - u) << 8 | u << 16).collect();
                let want = mixed_one_by_one(&under, &over, alpha);
                let mut pixels = under.clone();
                let done = simd::mix_row_sse2(&mut pixels, &over, alpha);
                assert_eq!(done, over.len() & !3);
                assert_eq!(&pixels[..done], &want[..done], "alpha {alpha}, under {u}");
                assert_eq!(&pixels[done..], &under[done..]);
            }
        }
    }

    #[test]
    fn the_display_s_check_of_the_mix_passes_here() {
        for ask in [Ask::Scalar, Ask::Four, Ask::Widest] {
            assert_eq!(with_way(ask, mix_check), (254 * 4 * 16, 0), "{ask:?}");
        }
        if cfg!(target_arch = "x86_64") {
            assert_eq!(MIX_SIMD, "SSE2");
        }
    }

    /// How narrow a way a test asks `simd::way` for (batch2-gui-fix-1):
    /// one pixel at a time, four (SSE2 or NEON), or the widest this CPU
    /// has - never wider than it has. Each test thread its own.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum Ask {
        Scalar,
        Four,
        Widest,
    }

    std::thread_local! {
        static ASKED: core::cell::Cell<Ask> = const { core::cell::Cell::new(Ask::Widest) };
    }

    /// `widest`, the CPU's, narrowed to what this thread's test asks.
    #[cfg_attr(not(any(all(target_arch = "x86_64", target_feature = "sse2"), all(target_arch = "aarch64", target_feature = "neon"))), allow(dead_code))]
    pub(crate) fn narrowed(widest: Way) -> Way {
        match ASKED.with(core::cell::Cell::get) {
            Ask::Widest => widest,
            Ask::Four if widest != Way::Scalar => Way::Four,
            _ => Way::Scalar,
        }
    }

    /// `run` with `simd::way` narrowed to `ask` on this thread.
    fn with_way<T>(ask: Ask, run: impl FnOnce() -> T) -> T {
        struct Back;
        impl Drop for Back {
            fn drop(&mut self) {
                ASKED.with(|asked| asked.set(Ask::Widest));
            }
        }
        ASKED.with(|asked| asked.set(ask));
        let _back = Back;
        run()
    }

    /// Whether this CPU mixes eight at a time; if not, the line the
    /// AVX2 tests print as they pass over it.
    fn avx2_here() -> bool {
        #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
        if simd::avx2().is_some() {
            return true;
        }
        // No AVX2 way is built for other CPUs: nothing passed over.
        if !cfg!(all(target_arch = "x86_64", target_feature = "sse2")) {
            return false;
        }
        eprintln!("skipped: the AVX2 blend is not tested - this CPU has no AVX2 (or its system does not save the YMM registers)");
        false
    }

    /// Rows of every width from 0 to 41 (more than five of AVX2's
    /// eight and ten of SSE2's four, so every tail length), starting at
    /// each of the first nine places (unaligned loads), at alphas 0 and
    /// 255 and between, with black, white and scattered pixels: each
    /// pixel as `mix_bytes` makes it, nothing either side touched, and
    /// `simd::mix_row` doing `done` of them.
    fn check_way_on_edges(ask: Ask, done: impl Fn(usize) -> usize) {
        let mut under_all: Vec<u32> = (0..64u32).map(|n| n.wrapping_mul(0x9E37_79B9)).collect();
        let mut over_all: Vec<u32> = (0..64u32).map(|n| n.wrapping_mul(0x85EB_CA6B) ^ 0x00F0_0F0F).collect();
        for n in (0..64).step_by(5) {
            (under_all[n], over_all[n]) = (0xFFFF_FFFF, 0);
            (under_all[n + 2], over_all[n + 2]) = (0, 0x00FF_FFFF);
        }
        with_way(ask, || {
            for alpha in [0u8, 1, 2, 77, 127, 128, 129, 199, 254, 255] {
                for start in 0..9 {
                    for width in 0..42 {
                        let range = start..start + width;
                        let want_row = mixed_one_by_one(&under_all[range.clone()], &over_all[range.clone()], alpha);
                        let mut want = under_all.clone();
                        want[range.clone()].copy_from_slice(&want_row);
                        let mut pixels = under_all.clone();
                        mix_row(&mut pixels[range.clone()], &over_all[range.clone()], alpha);
                        assert_eq!(pixels, want, "{ask:?}: alpha {alpha}, start {start}, width {width}");
                        let mut pixels = under_all.clone();
                        let did = simd::mix_row(simd::way(), &mut pixels[range.clone()], &over_all[range.clone()], alpha);
                        assert_eq!(did, done(width), "{ask:?}: width {width}");
                        want[start + did..].copy_from_slice(&under_all[start + did..]);
                        assert_eq!(pixels, want, "{ask:?}: alpha {alpha}, start {start}, width {width}: only what it said it did");
                    }
                }
            }
        });
    }

    #[test]
    fn one_at_a_time_when_asked_is_mix_bytes_on_every_edge() {
        with_way(Ask::Scalar, || {
            assert_eq!(simd::way(), Way::Scalar);
            assert_eq!(mix_simd(), "none");
        });
        check_way_on_edges(Ask::Scalar, |_| 0);
    }

    #[test]
    fn four_at_a_time_when_asked_is_mix_bytes_on_every_edge() {
        let simd = cfg!(any(all(target_arch = "x86_64", target_feature = "sse2"), all(target_arch = "aarch64", target_feature = "neon")));
        with_way(Ask::Four, || {
            assert_eq!(simd::way(), if simd { Way::Four } else { Way::Scalar });
            assert_eq!(mix_simd(), MIX_SIMD);
        });
        check_way_on_edges(Ask::Four, |width| if simd { width & !3 } else { 0 });
    }

    #[test]
    fn eight_at_a_time_where_the_cpu_has_avx2_is_mix_bytes_on_every_edge() {
        if !avx2_here() {
            return;
        }
        with_way(Ask::Widest, || {
            assert!(matches!(simd::way(), Way::Avx2(_)));
            assert_eq!(mix_simd(), "AVX2");
        });
        // Eight at a time, then the last 4 to 7 through SSE2: all but
        // the last 0 to 3, as SSE2 alone.
        check_way_on_edges(Ask::Widest, |width| width & !3);
    }

    #[test]
    fn every_way_mixes_every_value_as_mix_bytes() {
        // Every channel value under and over at every alpha, 0 and 255
        // too, through each way: one at a time, four, and AVX2's eight
        // where the CPU has it. Rows of 256 / 18 pixels: a tail too.
        let step = if cfg!(debug_assertions) { 15 } else { 1 };
        let over: Vec<u32> = (0..256u32).step_by(step).map(|o| 0xC300_0000 | o | o << 8 | (255 - o) << 16).collect();
        let mut asks = vec![Ask::Scalar, Ask::Four];
        if avx2_here() {
            asks.push(Ask::Widest);
        }
        for ask in asks {
            with_way(ask, || {
                for alpha in 0..=255u8 {
                    for u in (0..256u32).step_by(step) {
                        let under = vec![0x3C00_0000 | u | (255 - u) << 8 | u << 16; over.len()];
                        let mut pixels = under.clone();
                        mix_row(&mut pixels, &over, alpha);
                        assert_eq!(pixels, mixed_one_by_one(&under, &over, alpha), "{ask:?}: alpha {alpha}, under {u}");
                    }
                }
            });
        }
    }

    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    #[test]
    fn the_cpu_is_asked_for_avx2_once_and_its_answer_kept() {
        use core::sync::atomic::AtomicU8;
        for answer in [false, true] {
            let cell = AtomicU8::new(0);
            let mut asked = 0;
            assert_eq!(
                simd::kept(&cell, || {
                    asked += 1;
                    answer
                }),
                answer
            );
            assert_eq!(simd::kept(&cell, || unreachable!("asked again")), answer);
            assert_eq!(asked, 1);
        }
    }

    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    #[test]
    fn avx2_only_where_the_cpu_and_its_system_both_have_it() {
        let (avx, osxsave, leaf7_avx2, xcr0_both) = ((1 << 28) | (1 << 27), 1 << 27, 1 << 5, 0b111);
        let never = || -> u32 { unreachable!("a question the CPU may not be asked here") };
        // No leaf 7, or no AVX or OSXSAVE: leaf 7 and XCR0 not asked.
        assert!(!simd::has_avx2(6, avx, never, never));
        assert!(!simd::has_avx2(7, osxsave, never, never));
        assert!(!simd::has_avx2(7, 1 << 28, never, never));
        // No AVX2 in leaf 7: XCR0 not asked.
        assert!(!simd::has_avx2(7, avx, || !leaf7_avx2, never));
        // The system saves SSE's registers but not AVX's, or AVX's only.
        assert!(!simd::has_avx2(7, avx, || leaf7_avx2, || 0b011));
        assert!(!simd::has_avx2(13, avx, || leaf7_avx2, || 0b101));
        assert!(simd::has_avx2(7, avx, || leaf7_avx2, || xcr0_both));
        assert!(simd::has_avx2(0x20, u32::MAX, || u32::MAX, || u32::MAX));
        // This CPU's own answer, as the standard library finds it.
        assert_eq!(simd::avx2().is_some(), std::is_x86_feature_detected!("avx2"));
    }

    #[test]
    fn mixing_a_row_does_every_pixel_of_it_and_no_other() {
        // Rows of every length to 19, starting at every place in four
        // (so the SIMD loads start unaligned too), with a pixel on each
        // side that must not change: the tail after the last four, and
        // rows shorter than four, are mixed one at a time.
        let under_all: Vec<u32> = (0..32u32).map(|n| n.wrapping_mul(0x9E37_79B9)).collect();
        let over_all: Vec<u32> = (0..32u32).map(|n| n.wrapping_mul(0x85EB_CA6B) ^ 0x00F0_0F0F).collect();
        for alpha in [1u8, 77, 128, 199, 254] {
            for start in 1..5 {
                for length in 0..20 {
                    let mut pixels = under_all.clone();
                    mix_row(&mut pixels[start..start + length], &over_all[start..start + length], alpha);
                    let mut want = under_all.clone();
                    want[start..start + length].copy_from_slice(&mixed_one_by_one(&under_all[start..start + length], &over_all[start..start + length], alpha));
                    assert_eq!(pixels, want, "alpha {alpha}, start {start}, length {length}");
                }
            }
        }
    }

    #[test]
    fn a_blend_mixes_by_alpha_and_cuts_as_a_copy_does() {
        let format = Format::XRGB8888;
        let white = [0x00FF_FFFFu32; 4];
        let source = Image::new(&white, 2, 2, 2).unwrap();
        let mut pixels = [0u32; 9];
        let mut surface = Surface::new(&mut pixels, 3, 3, 3).unwrap();
        // Half way: 0x80 of each channel, over black.
        surface.blend(&source, source.bounds(), 0, 0, 128, &format);
        assert_eq!(surface.get(0, 0), Some(0x0080_8080));
        assert_eq!(surface.get(1, 1), Some(0x0080_8080));
        assert_eq!(surface.get(2, 2), Some(0), "outside the source: untouched");
        // 0: nothing changes; 255: a copy.
        surface.blend(&source, source.bounds(), 1, 1, 0, &format);
        assert_eq!(surface.get(2, 2), Some(0));
        surface.blend(&source, source.bounds(), 1, 1, 255, &format);
        assert_eq!(surface.get(2, 2), Some(0x00FF_FFFF));
        // Off the edges: only what lands is mixed, nothing panics.
        let mut pixels = [0u32; 9];
        let mut surface = Surface::new(&mut pixels, 3, 3, 3).unwrap();
        surface.blend(&source, source.bounds(), -1, 2, 128, &format);
        assert_eq!(surface.get(0, 2), Some(0x0080_8080));
        assert_eq!(surface.get(1, 2), Some(0));
        surface.blend(&source, source.bounds(), i32::MAX, i32::MIN, 128, &format);
        surface.blend(&source, Rect::new(-5, -5, 1, 1), 0, 0, 128, &format);
        assert_eq!(surface.get(0, 0), Some(0));
        // A format whose channels are not bytes (a 16-bit screen): each
        // pixel as `Format::mix` mixes it, not two channels at a time.
        let rgb565 = Format { red_size: 5, red_shift: 11, green_size: 6, green_shift: 5, blue_size: 5, blue_shift: 0 };
        let white = [0xFFFFu32; 4];
        let source = Image::new(&white, 2, 2, 2).unwrap();
        let mut pixels = [0u32; 9];
        let mut surface = Surface::new(&mut pixels, 3, 3, 3).unwrap();
        surface.blend(&source, source.bounds(), 1, 1, 128, &rgb565);
        assert_eq!(surface.get(1, 1), Some((16 << 11) | (32 << 5) | 16));
        assert_eq!(surface.get(0, 0), Some(0), "outside the source: untouched");
    }

    #[test]
    fn a_rectangle_is_cut_to_another() {
        let screen = Rect::new(0, 0, 100, 50);
        assert_eq!(Rect::new(10, 10, 20, 20).clip(&screen), Rect::new(10, 10, 20, 20));
        assert_eq!(Rect::new(-5, -7, 20, 20).clip(&screen), Rect::new(0, 0, 15, 13));
        assert_eq!(Rect::new(90, 45, 20, 20).clip(&screen), Rect::new(90, 45, 10, 5));
        assert!(Rect::new(100, 0, 5, 5).clip(&screen).is_empty());
        assert!(Rect::new(-5, 0, 5, 5).clip(&screen).is_empty());
        assert!(Rect::new(i32::MAX, i32::MAX, u32::MAX, u32::MAX).clip(&screen).is_empty());
        assert_eq!(Rect::new(i32::MIN, i32::MIN, u32::MAX, u32::MAX).clip(&screen), Rect::new(0, 0, 100, 50));
        assert!(Rect::new(10, 10, 0, 5).is_empty());
        assert!(Rect::new(3, 4, 2, 2).contains(4, 5) && !Rect::new(3, 4, 2, 2).contains(5, 5));
        assert_eq!(Rect::new(i32::MAX - 1, 0, 1, 1).offset(5, 0).x, i32::MAX);
    }

    #[test]
    fn two_rectangles_make_one_that_holds_both() {
        assert_eq!(Rect::new(0, 0, 10, 10).union(&Rect::new(20, 5, 5, 10)), Rect::new(0, 0, 25, 15));
        assert_eq!(Rect::new(-5, -5, 2, 2).union(&Rect::new(3, 3, 2, 2)), Rect::new(-5, -5, 10, 10));
        // An empty rectangle adds nothing, wherever it is.
        assert_eq!(Rect::new(100, 100, 0, 0).union(&Rect::new(1, 2, 3, 4)), Rect::new(1, 2, 3, 4));
        assert_eq!(Rect::new(1, 2, 3, 4).union(&Rect::new(-50, 0, 7, 0)), Rect::new(1, 2, 3, 4));
        assert!(Rect::default().union(&Rect::default()).is_empty());
        // At the ends of i32: saturated, not wrapped.
        let huge = Rect::new(i32::MIN, 0, 1, 1).union(&Rect::new(i32::MAX, 0, u32::MAX, 1));
        assert_eq!((huge.x, huge.width), (i32::MIN, u32::MAX));
    }

    #[test]
    fn a_region_is_a_surface_that_cannot_draw_outside_itself() {
        let mut pixels = vec![0u32; 10 * 6];
        let mut surface = Surface::new(&mut pixels, 10, 6, 10).unwrap();
        {
            // Half off the right edge: cut to what is on the surface.
            let (mut region, area) = surface.region(Rect::new(6, 2, 10, 3));
            assert_eq!(area, Rect::new(6, 2, 4, 3));
            assert_eq!((region.width(), region.height()), (4, 3));
            // A fill far bigger than the region stays inside it.
            region.fill(Rect::new(-100, -100, 1000, 1000), 7);
            region.put(0, 0, 9); // the region's (0, 0) is the surface's (6, 2)
        }
        for y in 0..6 {
            for x in 0..10 {
                let want = match (x, y) {
                    (6, 2) => 9,
                    (6..=9, 2..=4) => 7,
                    _ => 0,
                };
                assert_eq!(surface.get(x, y), Some(want), "({x}, {y})");
            }
        }
        // Off the surface: an empty region, on which drawing does nothing.
        let (mut region, area) = surface.region(Rect::new(20, 20, 5, 5));
        assert!(area.is_empty());
        region.fill(Rect::new(0, 0, 5, 5), 1);
        assert_eq!(region.get(0, 0), None);
    }

    #[test]
    fn a_surface_must_have_its_pixels() {
        let mut pixels = vec![0u32; 10 * 4];
        assert!(Surface::new(&mut pixels, 10, 4, 10).is_some());
        assert!(Surface::new(&mut pixels, 8, 4, 10).is_some());
        assert!(Surface::new(&mut pixels, 10, 5, 10).is_none());
        assert!(Surface::new(&mut pixels, 11, 1, 10).is_none()); // wider than its stride
        // The last row need not be followed by the rest of a stride.
        assert!(Surface::new(&mut pixels, 8, 5, 8).is_some());
        assert!(Surface::new(&mut pixels, 1, usize::MAX as u32, usize::MAX).is_none());
        assert!(Image::new(&pixels, 0, 0, 0).is_some());
    }

    #[test]
    fn filling_stays_inside_the_surface_and_the_rectangle() {
        // A stride wider than the surface: the extra pixels must never
        // be touched - on a screen they may not be pixels at all.
        let mut pixels = canvas(6, 10);
        let before = pixels.clone();
        let mut surface = Surface::new(&mut pixels, 8, 6, 10).unwrap();
        surface.fill(Rect::new(-3, 4, 6, 9), 0xAA);
        surface.fill(Rect::new(6, -1, 5, 2), 0xBB);
        for y in 0..6 {
            for x in 0..10 {
                let expected = match (x, y) {
                    (0..=2, 4..=5) => 0xAA,
                    (6..=7, 0) => 0xBB,
                    _ => before[y * 10 + x],
                };
                assert_eq!(pixels[y * 10 + x], expected, "({x}, {y})");
            }
        }
    }

    #[test]
    fn a_line_is_given_only_if_all_of_it_is_on_the_surface() {
        let mut pixels = [7u32; 4 * 3];
        let mut surface = Surface::new(&mut pixels, 4, 3, 4).unwrap();
        surface.line(1, 2, 3).unwrap().fill(9);
        assert_eq!(surface.get(3, 2), Some(9));
        assert_eq!(surface.get(0, 2), Some(7));
        assert!(surface.line(2, 0, 3).is_none());
        assert!(surface.line(-1, 0, 2).is_none());
        assert!(surface.line(0, 3, 1).is_none());
        assert_eq!(surface.line(9, 9, 0).map(|line| line.len()), Some(0));
    }

    #[test]
    fn same_compares_a_part_with_a_whole_image() {
        let pixels: Vec<u32> = (0..6 * 5).map(|n| 1000 + n).collect();
        let image = Image::new(&pixels, 6, 5, 6).unwrap();
        // (1, 1) to (3, 2) of it, with a stride of its own.
        let part = [1007, 1008, 1009, 0, 1013, 1014, 1015, 0];
        let other = Image::new(&part, 3, 2, 4).unwrap();
        assert!(image.same(Rect::new(1, 1, 3, 2), &other));
        assert!(!image.same(Rect::new(0, 1, 3, 2), &other), "other pixels");
        assert!(!image.same(Rect::new(1, 1, 2, 2), &other), "another size");
        assert!(!image.same(Rect::new(4, 4, 3, 2), &other), "not all inside");
        let changed = [1007, 1008, 1009, 0, 1013, 1014, 1016, 0];
        assert!(!image.same(Rect::new(1, 1, 3, 2), &Image::new(&changed, 3, 2, 4).unwrap()), "its last pixel");
        // Nothing is nothing.
        assert!(image.same(Rect::new(0, 0, 0, 0), &Image::new(&[], 0, 0, 0).unwrap()));
    }

    #[test]
    fn copying_lands_where_asked_and_is_cut_at_both_ends() {
        let source_pixels: Vec<u32> = (0..6 * 5).map(|n| 1000 + n).collect();
        let source = Image::new(&source_pixels, 6, 5, 6).unwrap();
        let mut pixels = vec![0u32; 8 * 7];
        let mut surface = Surface::new(&mut pixels, 8, 7, 8).unwrap();
        // From (1, 1) of the source, 3x2, to (4, 2).
        surface.copy(&source, Rect::new(1, 1, 3, 2), 4, 2);
        assert_eq!(surface.get(4, 2), source.get(1, 1));
        assert_eq!(surface.get(6, 3), source.get(3, 2));
        assert_eq!(surface.get(7, 2), Some(0));
        assert_eq!(surface.get(3, 2), Some(0));
        // Off the left and top of the surface: what is left lands where
        // it would have.
        surface.copy(&source, Rect::new(0, 0, 6, 5), -2, -3);
        assert_eq!(surface.get(0, 0), source.get(2, 3));
        assert_eq!(surface.get(3, 1), source.get(5, 4));
        assert_eq!(surface.get(4, 0), Some(0));
        // Asked for more than the source has: only what it has, at the
        // place it would have had.
        let mut pixels = vec![0u32; 8 * 7];
        let mut surface = Surface::new(&mut pixels, 8, 7, 8).unwrap();
        surface.copy(&source, Rect::new(-2, -1, 10, 10), 0, 0);
        assert_eq!(surface.get(2, 1), source.get(0, 0));
        assert_eq!(surface.get(7, 5), source.get(5, 4));
        assert_eq!(surface.get(1, 1), Some(0));
        // Nowhere near: nothing, and no panic.
        surface.copy(&source, Rect::new(0, 0, 6, 5), i32::MAX, i32::MIN);
        surface.copy(&source, Rect::new(i32::MIN, 0, 6, 5), 0, 0);
    }

    #[test]
    fn text_is_the_font_scaled() {
        let mut pixels = vec![0u32; 40 * 20];
        let mut surface = Surface::new(&mut pixels, 40, 20, 40).unwrap();
        let width = surface.text(1, 2, b"Hi", 2, 7);
        assert_eq!(width, 2 * (font::WIDTH as u32 + 1) * 2);
        for (n, c) in b"Hi".iter().enumerate() {
            for gy in 0..font::HEIGHT {
                for gx in 0..font::WIDTH {
                    let lit = font::pixel(*c, gx, gy);
                    for (sx, sy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (x, y) = (1 + n as i32 * 12 + gx as i32 * 2 + sx, 2 + gy as i32 * 2 + sy);
                        assert_eq!(surface.get(x, y), Some(if lit { 7 } else { 0 }), "{} ({x}, {y})", *c as char);
                    }
                }
            }
        }
        // Off the edge: cut, no panic.
        surface.text(35, 15, b"Wide", 3, 9);
        surface.text(-100, -100, b"x", 1, 9);
    }

    #[test]
    fn the_pointer_leaves_nothing_behind() {
        let mut pixels = canvas(30, 44);
        let before = pixels.clone();
        let mut surface = Surface::new(&mut pixels, 40, 30, 44).unwrap();
        let mut pointer = Pointer::new(1, 2);
        assert_eq!(pointer.shown(), None);
        pointer.show(&mut surface, 5, 6);
        assert_eq!(surface.get(5, 6), Some(1)); // the tip is outline
        assert_eq!(surface.get(6, 8), Some(2)); // inside
        assert_eq!(surface.get(16, 6), before.get(6 * 44 + 16).copied()); // not part of the arrow
        assert!(pointer.covers(&Rect::new(10, 10, 1, 1)) && !pointer.covers(&Rect::new(30, 0, 5, 5)));
        // Moved: the first place is as it was, the second has it.
        pointer.show(&mut surface, 30, 20);
        assert_eq!(surface.get(5, 6), Some(before[6 * 44 + 5]));
        assert_eq!(surface.get(30, 20), Some(1));
        // Half off the bottom right, then off the top left.
        pointer.show(&mut surface, 35, 25);
        pointer.show(&mut surface, -3, -10);
        assert_eq!(pointer.shown(), Some((-3, -10)));
        pointer.hide(&mut surface);
        pointer.hide(&mut surface); // twice: nothing more
        assert_eq!(pointer.shown(), None);
        assert!(!pointer.covers(&Rect::new(0, 0, 40, 30)));
        // (The surface's borrow of the pixels ends here, at its last use.)
        assert!(pixels == before, "the surface is not as it was");
        // Entirely off: nothing drawn, nothing to restore.
        let mut surface = Surface::new(&mut pixels, 40, 30, 44).unwrap();
        pointer.show(&mut surface, 100, 100);
        pointer.hide(&mut surface);
        assert!(pixels == before);
    }

    #[test]
    fn the_cursor_plane_s_arrow_is_the_drawn_one() {
        // At every scale, the picture is the pixels `Pointer::show`
        // draws on a clear surface: the same arrow on either path.
        for scale in 1..=SCALE_MAX {
            let mut out = [0u32; 64 * 64];
            let (w, h) = arrow_image(scale, 1, 2, 9, &mut out).unwrap();
            assert_eq!((w, h), (POINTER_WIDTH as u32 * scale, POINTER_HEIGHT as u32 * scale));
            let mut pixels = std::vec![9u32; (w * h) as usize];
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            Pointer::scaled(1, 2, scale).show(&mut surface, 0, 0);
            assert!(pixels[..] == out[..(w * h) as usize], "scale {scale}");
            // The tip, the hot spot, is outline; a pixel right of the
            // first row's is clear.
            assert_eq!((out[0], out[w as usize - 1]), (1, 9));
        }
        // Out of range scales are kept in range; too small an `out`, None.
        let mut out = [0u32; 64 * 64];
        assert_eq!(arrow_image(0, 1, 2, 0, &mut out), Some((12, 19)));
        assert_eq!(arrow_image(9, 1, 2, 0, &mut out), Some((36, 57)));
        assert_eq!(arrow_image(1, 1, 2, 0, &mut out[..12 * 19 - 1]), None);
    }

    #[test]
    fn the_arrow_is_drawn_as_its_picture_says() {
        assert_eq!(arrow(0, 0), Some(true));
        assert_eq!(arrow(1, 2), Some(false));
        assert_eq!(arrow(5, 0), None);
        assert_eq!(arrow(POINTER_WIDTH, 0), None);
        assert_eq!(arrow(0, POINTER_HEIGHT), None);
        // Every row of the picture is in the picture's alphabet, and the
        // outline closes: no inside pixel touches the outside.
        for y in 0..POINTER_HEIGHT {
            for x in 0..POINTER_WIDTH {
                if arrow(x, y) == Some(false) {
                    for (dx, dy) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
                        let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                        let neighbour = if nx < 0 || ny < 0 { None } else { arrow(nx as usize, ny as usize) };
                        assert!(neighbour.is_some(), "inside pixel ({x}, {y}) touches the outside");
                    }
                }
            }
        }
    }

    #[test]
    fn a_scaled_copy_makes_each_pixel_a_square() {
        // A 3x2 source, enlarged twice into a 8x5 surface.
        let source_pixels: Vec<u32> = (1..=6).collect();
        let source = Image::new(&source_pixels, 3, 2, 3).unwrap();
        let mut pixels = vec![0u32; 8 * 5];
        let mut surface = Surface::new(&mut pixels, 8, 5, 8).unwrap();
        surface.copy_scaled(&source, Rect::new(1, 0, 2, 2), 2);
        #[rustfmt::skip]
        let want = [
            0, 0, 2, 2, 3, 3, 0, 0,
            0, 0, 2, 2, 3, 3, 0, 0,
            0, 0, 5, 5, 6, 6, 0, 0,
            0, 0, 5, 5, 6, 6, 0, 0,
            0, 0, 0, 0, 0, 0, 0, 0,
        ];
        assert_eq!(pixels, want);
        // Cut at the surface's edge; scale 1 is a plain copy.
        let mut pixels = vec![0u32; 3 * 3];
        let mut surface = Surface::new(&mut pixels, 3, 3, 3).unwrap();
        surface.copy_scaled(&source, source.bounds(), 3);
        assert_eq!(pixels, [1, 1, 1, 1, 1, 1, 1, 1, 1]);
        let mut pixels = vec![0u32; 6];
        let mut surface = Surface::new(&mut pixels, 3, 2, 3).unwrap();
        surface.copy_scaled(&source, source.bounds(), 1);
        // A rectangle off the source: nothing.
        surface.copy_scaled(&source, Rect::new(10, 10, 2, 2), 2);
        assert_eq!(pixels, [1, 2, 3, 4, 5, 6]);
    }

    #[test]
    fn a_scaled_arrow_is_bigger_and_puts_back_what_it_covered() {
        let mut pixels = vec![7u32; 64 * 64];
        let mut surface = Surface::new(&mut pixels, 64, 64, 64).unwrap();
        let mut arrow = Pointer::scaled(1, 2, 2);
        arrow.show(&mut surface, 10, 10);
        // The tip, 2x2 of outline; the arrow's last row of outline
        // (row 17, "       ##   ") at 34..36.
        assert_eq!(surface.row(10, 10, 2), &[1, 1]);
        assert_eq!(surface.row(10, 11, 2), &[1, 1]);
        assert_eq!(surface.row(10 + 14, 10 + 34, 4), &[1, 1, 1, 1]);
        assert!(arrow.covers(&Rect::new(33, 47, 1, 1)), "24 wide, 38 high");
        arrow.hide(&mut surface);
        assert!(pixels.iter().all(|&p| p == 7));
        assert_eq!(Pointer::scaled(1, 2, 9).scale, SCALE_MAX);
    }

    #[test]
    fn colours_mix_in_proportion_in_any_format() {
        let xrgb = Format::XRGB8888;
        let (black, white) = (xrgb.pixel(0, 0, 0), xrgb.pixel(255, 255, 255));
        assert_eq!(xrgb.mix(black, white, 0), black);
        assert_eq!(xrgb.mix(black, white, 255), white);
        assert_eq!(xrgb.mix(black, white, 128), xrgb.pixel(128, 128, 128));
        assert_eq!(xrgb.mix(xrgb.pixel(200, 0, 100), xrgb.pixel(0, 100, 100), 51), xrgb.pixel(160, 20, 100));
        // 5-6-5: each channel in its own bits.
        let rgb565 = Format { red_size: 5, red_shift: 11, green_size: 6, green_shift: 5, blue_size: 5, blue_shift: 0 };
        assert_eq!(rgb565.mix(0, 0xFFFF, 255), 0xFFFF);
        assert_eq!(rgb565.mix(0, 0xFFFF, 128), (16 << 11) | (32 << 5) | 16);
        // A channel with no bits, or past the pixel's 32: nothing.
        let odd = Format { red_size: 0, red_shift: 0, green_size: 8, green_shift: 30, blue_size: 8, blue_shift: 0 };
        assert_eq!(odd.mix(0, 0xFF, 128), 0x80);
    }

    #[test]
    fn a_glyph_s_coverage_is_laid_on_the_surface() {
        let xrgb = Format::XRGB8888;
        let mut pixels = vec![0u32; 4 * 3];
        let mut surface = Surface::new(&mut pixels, 4, 3, 4).unwrap();
        // 3x2, put one right and two down: its last row is cut off.
        surface.coverage(1, 2, 3, &[255, 128, 0, 9, 9, 9], 0xFFFFFF, &xrgb);
        // Half covered, in linear light: half the light, sRGB 188.
        assert_eq!(&pixels[8..12], &[0, 0xFFFFFF, 0xBCBCBC, 0]);
        assert!(pixels[..8].iter().all(|&p| p == 0));
        // Off the left edge, and nothing at all.
        let mut surface = Surface::new(&mut pixels, 4, 3, 4).unwrap();
        surface.coverage(-2, 0, 3, &[0, 0, 255], 0x123456, &xrgb);
        surface.coverage(0, 0, 0, &[], 0x123456, &xrgb);
        assert_eq!(pixels[0], 0x123456);
    }

    #[test]
    fn srgb_tables_are_the_formula() {
        for v in 0..=255u32 {
            let c = f64::from(v) / 255.0;
            let light = if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
            assert_eq!(srgb::TO_LINEAR[v as usize], (light * 4095.0).round() as u16, "{v}");
        }
        for (n, &v) in srgb::TO_SRGB.iter().enumerate() {
            let l = n as f64 / 4095.0;
            let s = if l <= 0.0031308 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 };
            assert_eq!(v, (s * 255.0).round().clamp(0.0, 255.0) as u8, "{n}");
        }
        // There and back, every value itself.
        for v in 0..=255usize {
            assert_eq!(usize::from(srgb::TO_SRGB[usize::from(srgb::TO_LINEAR[v])]), v);
        }
    }

    #[test]
    fn mixed_in_light() {
        let xrgb = Format::XRGB8888;
        // Ends, and a half each way: white on black and black on white
        // meet at the same light (188 and 188 are not 128's two halves).
        assert_eq!(xrgb.mix_light(0, 0xFFFFFF, 0), 0);
        assert_eq!(xrgb.mix_light(0, 0xFFFFFF, 255), 0xFFFFFF);
        assert_eq!(xrgb.mix_light(0x000000, 0xFFFFFF, 128), 0xBCBCBC);
        assert_eq!(xrgb.mix_light(0xFFFFFF, 0x000000, 127), 0xBCBCBC);
        // Each channel its own alpha: red only.
        assert_eq!(xrgb.mix_channels(0, 0xFFFFFF, [255, 0, 0]), 0xFF0000);
        // A format of 5- and 6-bit channels mixes as before.
        let rgb565 = Format { red_size: 5, red_shift: 11, green_size: 6, green_shift: 5, blue_size: 5, blue_shift: 0 };
        assert_eq!(rgb565.mix_light(0, 0xFFFF, 128), rgb565.mix(0, 0xFFFF, 128));
        // Subpixel coverage: three a pixel.
        let mut pixels = vec![0u32; 2];
        let mut surface = Surface::new(&mut pixels, 2, 1, 2).unwrap();
        surface.coverage_rgb(0, 0, 2, &[255, 0, 0, 0, 0, 255], 0xFFFFFF, &xrgb);
        // A glyph of no width (a space): nothing drawn.
        surface.coverage_rgb(0, 0, 0, &[], 0xFFFFFF, &xrgb);
        assert_eq!(pixels, [0xFF0000, 0x0000FF]);
    }

    /// What `copy_scaled_at` does, pixel by pixel: the destination's
    /// (px, py) shows the source's pixel (px - landed.x) / scale along
    /// from the rectangle's corner - the definition the fast paths keep
    /// to (display-present-1).
    fn scaled_reference(pixels: &mut [u32], width: u32, height: u32, source: &Image, from: Rect, scale: u32, x: i32, y: i32) {
        let s = i64::from(scale);
        for py in 0..height as i64 {
            for px in 0..width as i64 {
                let (ox, oy) = (px - i64::from(x), py - i64::from(y));
                if ox < 0 || oy < 0 || ox >= i64::from(from.width) * s || oy >= i64::from(from.height) * s {
                    continue;
                }
                let (sx, sy) = (i64::from(from.x) + ox / s, i64::from(from.y) + oy / s);
                if sx < 0 || sy < 0 || sx >= i64::from(source.width) || sy >= i64::from(source.height) {
                    continue;
                }
                pixels[(py * i64::from(width) + px) as usize] = source.pixels[sy as usize * source.stride + sx as usize];
            }
        }
    }

    #[test]
    fn scaled_copies_match_the_pixel_by_pixel_definition() {
        // A 7x5 source in a wider stride; rectangles inside it, across
        // its edges and off it; landing inside the 11x9 surface, across
        // its edges and off it; scales 1 to 4.
        let source_pixels: Vec<u32> = (1..=9 * 5).collect();
        let source = Image::new(&source_pixels, 7, 5, 9).unwrap();
        let mut cases = 0;
        for scale in 1..=4u32 {
            for &(fx, fy, fw, fh) in &[(0, 0, 7, 5), (2, 1, 3, 3), (-2, -1, 4, 3), (5, 3, 4, 4), (1, 4, 6, 1), (9, 9, 2, 2)] {
                for &(x, y) in &[(0, 0), (3, 2), (-5, -3), (8, 7), (-1, 6), (12, 0)] {
                    let from = Rect::new(fx, fy, fw, fh);
                    let mut want = vec![99u32; 11 * 9];
                    scaled_reference(&mut want, 11, 9, &source, from, scale, x, y);
                    let mut pixels = vec![99u32; 11 * 9];
                    let mut surface = Surface::new(&mut pixels, 11, 9, 11).unwrap();
                    surface.copy_scaled_at(&source, from, scale, x, y);
                    assert_eq!(pixels, want, "scale {scale}, from {from:?}, to ({x}, {y})");
                    cases += 1;
                }
            }
        }
        assert_eq!(cases, 4 * 6 * 6);
    }

    #[test]
    fn scaled_copies_of_every_shape_match_the_definition() {
        // k229-2: the row-at-a-time copy against the pixel-by-pixel
        // definition over many more shapes than the test above: odd and
        // even widths, scales 1 to 5, rectangles cut at every edge of the
        // source, landing cut at the surface's left, right, top and
        // bottom at every phase of a square, and a surface wider than
        // `WIDE`, so that a row is widened in pieces - one of which
        // starts inside a square (1023 is not a multiple of 2 or 5).
        let source_pixels: Vec<u32> = (1..=13 * 9).collect();
        let source = Image::new(&source_pixels, 11, 9, 13).unwrap();
        let mut cases = 0;
        for scale in 1..=5u32 {
            for &(fx, fy, fw, fh) in &[(0, 0, 11, 9), (1, 2, 5, 3), (-3, -2, 7, 6), (6, 5, 9, 9), (10, 8, 1, 1), (3, 0, 2, 9), (0, 4, 11, 1)] {
                for x in [-7, -4, -1, 0, 1, 2, 3, 9, 14, 16] {
                    for y in [-6, -1, 0, 1, 5, 12] {
                        for (width, height) in [(17u32, 13u32), (16, 14), (3, 2)] {
                            let from = Rect::new(fx, fy, fw, fh);
                            let mut want = vec![99u32; (width * height) as usize];
                            scaled_reference(&mut want, width, height, &source, from, scale, x, y);
                            let mut pixels = vec![99u32; (width * height) as usize];
                            let mut surface = Surface::new(&mut pixels, width, height, width as usize).unwrap();
                            surface.copy_scaled_at(&source, from, scale, x, y);
                            assert_eq!(pixels, want, "scale {scale}, from {from:?}, to ({x}, {y}) on {width}x{height}");
                            cases += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(cases, 5 * 7 * 10 * 6 * 3);
        // Wider than `WIDE`: 2500 x 3 (and 2047 x 3, cut at the left
        // mid-square), the source's 1300 x 2 doubled and trebled.
        let source_pixels: Vec<u32> = (0..1300 * 2).collect();
        let source = Image::new(&source_pixels, 1300, 2, 1300).unwrap();
        for scale in [2u32, 3] {
            for (width, x) in [(2500u32, 0), (2500, -1), (2047, -3), (2500, 7)] {
                let mut want = vec![99u32; width as usize * 5];
                scaled_reference(&mut want, width, 5, &source, source.bounds(), scale, x, 0);
                let mut pixels = vec![99u32; width as usize * 5];
                Surface::new(&mut pixels, width, 5, width as usize).unwrap().copy_scaled_at(&source, source.bounds(), scale, x, 0);
                assert_eq!(pixels, want, "scale {scale}, {width} wide, at {x}");
            }
        }
    }

    #[test]
    fn moving_up_takes_each_row_from_below_within_the_rectangle() {
        // A 4x5 surface (stride 5), rows numbered by tens, columns by ones.
        let mut pixels: Vec<u32> = (0..5 * 5).map(|n| (n / 5) * 10 + n % 5).collect();
        let mut surface = Surface::new(&mut pixels, 4, 5, 5).unwrap();
        // Columns 1-2 of rows 1-4, up by 2: rows 1-2 take rows 3-4.
        surface.move_up(Rect::new(1, 1, 2, 4), 2);
        #[rustfmt::skip]
        let want = [
             0,  1,  2,  3,  4,
            10, 31, 32, 13, 14,
            20, 41, 42, 23, 24,
            30, 31, 32, 33, 34,
            40, 41, 42, 43, 44,
        ];
        assert_eq!(pixels, want);
        // Cut to the surface (the stride's fifth column is not on it);
        // as tall a move as the part, or taller: nothing.
        let mut pixels: Vec<u32> = (0..5 * 5).map(|n| (n / 5) * 10 + n % 5).collect();
        let before = pixels.clone();
        let mut surface = Surface::new(&mut pixels, 4, 5, 5).unwrap();
        surface.move_up(Rect::new(0, 0, 9, 3), 3);
        surface.move_up(Rect::new(0, 3, 4, 9), 5);
        assert_eq!(pixels, before);
        let mut surface = Surface::new(&mut pixels, 4, 5, 5).unwrap();
        surface.move_up(Rect::new(2, -1, 9, 3), 1);
        assert_eq!(&pixels[..5], &[0, 1, 12, 13, 4]);
    }

    #[test]
    fn a_magnified_part_lands_where_it_is_asked() {
        // The source's middle 2x2 (of 4x4), three times, at (1, 1).
        let source_pixels: Vec<u32> = (0..16).collect();
        let source = Image::new(&source_pixels, 4, 4, 4).unwrap();
        let mut pixels = vec![99u32; 8 * 8];
        let mut surface = Surface::new(&mut pixels, 8, 8, 8).unwrap();
        surface.copy_scaled_at(&source, Rect::new(1, 1, 2, 2), 3, 1, 1);
        assert_eq!(&pixels[8..16], &[99, 5, 5, 5, 6, 6, 6, 99]);
        assert_eq!(&pixels[4 * 8..5 * 8], &[99, 9, 9, 9, 10, 10, 10, 99]);
        assert_eq!(pixels[7 * 8 + 1], 99);
        // A rectangle partly off the source: the rest stays where it was
        // asked to go - (-1, -1) of the source would have been at (0, 0).
        let mut pixels = vec![99u32; 4 * 4];
        let mut surface = Surface::new(&mut pixels, 4, 4, 4).unwrap();
        surface.copy_scaled_at(&source, Rect::new(-1, -1, 2, 2), 2, 0, 0);
        assert_eq!(&pixels[..4], &[99, 99, 99, 99]);
        assert_eq!(&pixels[8..12], &[99, 99, 0, 0]);
    }
}
