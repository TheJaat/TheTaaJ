//! A blur (look-1, docs/design/look.md §4): what lies under a frosted
//! surface - the start menu, the panel - made soft, cheaply, in the
//! manner of the dual filter of KWin and Picom (Kawase's): the picture
//! halved PASSES times, each half pixel the rounded mean of a 2x2
//! square, then doubled as many times, each new pixel three quarters of
//! its nearest and a quarter of the next - a tent. Most of the work is
//! the first halving and the last doubling; the passes between are on
//! pictures a quarter, a sixteenth... the size, and each spreads the
//! colours twice as far - as a wide Gaussian would, for little.
//!
//! Everything is the rounded mean of two bytes, (a + b + 1) / 2, a channel
//! at a time - what SSE2's `pavgb`, AVX2's `vpavgb` and NEON's `urhadd`
//! do sixteen or thirty-two bytes at once (`gfx::avg_row`), so the
//! SIMD ways give exactly the scalar's pixels (the tests compare them).
//! Each mean of four is two means of two, so not exactly the mean of
//! four - rounded up a little more often; a blur does not mind, and
//! every way agrees.

use alloc::vec::Vec;
use gfx::{avg_row, Format, Image, Rect, Surface};

/// How many times the picture is halved (and doubled back): 4, a
/// sixteenth of the size in each axis. Two (the design's first
/// thought, a quarter) spread an edge over only ~6 pixels - a soft
/// focus, not frosted glass; four spread it over ~25.
pub const PASSES: u32 = 4;

/// How far a pixel's colour reaches, in pixels of the full picture:
/// what lies this far outside a blurred area still colours its edge -
/// so a blurred area's source must be drawn this much beyond it.
pub const REACH: u32 = 3 << PASSES;

/// A picture to blur, owned: `width` x `height` pixels, a row after
/// another.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

/// Buffers kept for the blur from one call to the next (look-1): the
/// start menu, blurred whenever it is composed, asks for none afresh -
/// asked each time, a 300x500 menu's half a dozen buffers were mapped,
/// faulted in and given back at every frame. The display keeps one
/// while the menu is open and lets it go when it closes, or when memory
/// runs low. At most POOL_MAX buffers kept.
#[derive(Default)]
pub struct Pool {
    kept: Vec<Vec<u32>>,
}

/// The most buffers a `Pool` keeps: a blur's passes use about this many.
pub const POOL_MAX: usize = 12;

impl Pool {
    /// `count` zeros, from a kept buffer big enough, or a new one; None
    /// if the memory is not there (`try_reserve`: a blur is never worth
    /// failing for).
    fn take(&mut self, count: usize) -> Option<Vec<u32>> {
        let mut pixels = match self.kept.iter().position(|kept| kept.capacity() >= count) {
            Some(at) => self.kept.swap_remove(at),
            None => {
                let mut pixels = Vec::new();
                pixels.try_reserve_exact(count).ok()?;
                pixels
            }
        };
        pixels.clear();
        pixels.resize(count, 0);
        Some(pixels)
    }

    /// `pixels` kept for the next `take`.
    fn give(&mut self, pixels: Vec<u32>) {
        if self.kept.len() < POOL_MAX && pixels.capacity() > 0 {
            self.kept.push(pixels);
        }
    }

    /// The bytes it holds.
    pub fn bytes(&self) -> usize {
        self.kept.iter().map(|kept| kept.capacity() * 4).sum()
    }
}

impl Picture {
    /// Of zeros; None if the memory is not there (asked with
    /// `try_reserve`: a blur is never worth failing for).
    pub fn new(width: u32, height: u32) -> Option<Picture> {
        Picture::new_in(&mut Pool::default(), width, height)
    }

    /// Of zeros, its buffer from `pool`.
    pub fn new_in(pool: &mut Pool, width: u32, height: u32) -> Option<Picture> {
        Some(Picture { width, height, pixels: pool.take(width as usize * height as usize)? })
    }

    fn row(&self, y: u32) -> &[u32] {
        let start = y as usize * self.width as usize;
        &self.pixels[start..start + self.width as usize]
    }

    /// Half the size, each pixel the mean of the 2x2 square it covers
    /// (an odd last row or column taken twice).
    pub fn halved(&self, pool: &mut Pool) -> Option<Picture> {
        if self.width == 0 || self.height == 0 {
            return None;
        }
        let (width, height) = (self.width.div_ceil(2).max(1), self.height.div_ceil(2).max(1));
        let mut out = Picture::new_in(pool, width, height)?;
        let mut pairs = pool.take(self.width as usize)?;
        let mut evens = pool.take(width as usize * 2)?;
        for y in 0..height {
            let (top, bottom) = (self.row((2 * y).min(self.height - 1)), self.row((2 * y + 1).min(self.height - 1)));
            avg_row(&mut pairs, top, bottom);
            // The columns two by two: the even ones and the odd ones
            // side by side, then their means.
            let (left, right) = evens.split_at_mut(width as usize);
            for x in 0..width as usize {
                left[x] = pairs[(2 * x).min(self.width as usize - 1)];
                right[x] = pairs[(2 * x + 1).min(self.width as usize - 1)];
            }
            let start = y as usize * width as usize;
            avg_row(&mut out.pixels[start..start + width as usize], left, right);
        }
        pool.give(pairs);
        pool.give(evens);
        Some(out)
    }

    /// `width` x `height` (each at most twice this one's), each pixel
    /// three quarters of its nearest and a quarter of the next one away
    /// (the edges' own pixel taken again): a tent, a row's then a
    /// column's.
    pub fn doubled(&self, width: u32, height: u32, pool: &mut Pool) -> Option<Picture> {
        if self.width == 0 || self.height == 0 {
            return None;
        }
        let width = width.clamp(1, self.width * 2);
        let height = height.clamp(1, self.height * 2);
        // Across: each row to `width`.
        let mut wide = Picture::new_in(pool, width, self.height)?;
        let w = self.width as usize;
        let mut near = pool.take(width as usize * 3)?;
        for y in 0..self.height {
            let row = self.row(y);
            let (nearest, rest) = near.split_at_mut(width as usize);
            let (next, mean) = rest.split_at_mut(width as usize);
            for x in 0..width as usize {
                let at = x / 2;
                nearest[x] = row[at];
                next[x] = if x % 2 == 0 { row[at.saturating_sub(1)] } else { row[(at + 1).min(w - 1)] };
            }
            avg_row(mean, nearest, next);
            let start = y as usize * width as usize;
            avg_row(&mut wide.pixels[start..start + width as usize], nearest, mean);
        }
        // Down: each column to `height`, a row at a time.
        let mut out = Picture::new_in(pool, width, height)?;
        let mut mean = pool.take(width as usize)?;
        for y in 0..height {
            let at = y / 2;
            let other = if y % 2 == 0 { at.saturating_sub(1) } else { (at + 1).min(self.height - 1) };
            let (nearest, next) = (wide.row(at), wide.row(other));
            avg_row(&mut mean, nearest, next);
            let start = y as usize * width as usize;
            avg_row(&mut out.pixels[start..start + width as usize], nearest, &mean);
        }
        pool.give(near);
        pool.give(mean);
        pool.give(wide.pixels);
        Some(out)
    }

    /// Blurred: halved PASSES times, then doubled back to this size.
    /// None if the memory is not there.
    pub fn blurred(&self, pool: &mut Pool) -> Option<Picture> {
        if self.width == 0 || self.height == 0 {
            return None;
        }
        // Each pass's picture given back to `pool` once the next is made.
        let mut sizes = [(0u32, 0u32); PASSES as usize];
        let mut small = self.halved(pool)?;
        sizes[0] = (self.width, self.height);
        for size in sizes.iter_mut().skip(1) {
            *size = (small.width, small.height);
            let next = small.halved(pool)?;
            pool.give(core::mem::replace(&mut small, next).pixels);
        }
        for &(width, height) in sizes.iter().rev() {
            let next = small.doubled(width, height, pool)?;
            pool.give(core::mem::replace(&mut small, next).pixels);
        }
        Some(small)
    }
}

/// What lies in `rect` of `surface` (cut to it) made frosted glass of
/// `tint` (look-1): blurred, then `tint` laid over it at `alpha` - the
/// start menu over the windows, the panel over the wallpaper. Only for
/// a format of whole bytes (the blur means bytes); false, and nothing
/// drawn, for another or if the memory is not there - the caller then
/// fills it solid, as without transparency.
pub fn frost(surface: &mut Surface, rect: Rect, tint: u32, alpha: u8, format: &Format, pool: &mut Pool) -> bool {
    let rect = rect.clip(&surface.bounds());
    if rect.is_empty() || !format.bytes() {
        return false;
    }
    let Some(mut picture) = Picture::new_in(pool, rect.width, rect.height) else { return false };
    if let Some(mut copy) = Surface::new(&mut picture.pixels, rect.width, rect.height, rect.width as usize) {
        copy.copy(&surface.image(), rect, 0, 0);
    }
    let blurred = picture.blurred(pool);
    pool.give(picture.pixels);
    let Some(blurred) = blurred else { return false };
    if let Some(image) = Image::new(&blurred.pixels, rect.width, rect.height, rect.width as usize) {
        // The tint, then the blur over it at what the tint leaves: the
        // blend's four or eight pixels at a time.
        surface.fill(rect, tint);
        surface.blend(&image, image.bounds(), rect.x, rect.y, 255 - alpha, format);
    }
    pool.give(blurred.pixels);
    true
}

/// Frosted glass kept from one composition to the next (look-2, the
/// design's "blurred menu" cache): the pixels it was made over, and the
/// glass made of them - the blur with the tint laid over it, whole, at
/// the surface's resolution. Used again only over exactly the pixels it
/// was made of (`Image::same`, a compare of memory, a tenth of a blur's
/// time), so it never needs telling what changed under it: a window
/// that drew there, a notification, anything. Made ahead, while nothing
/// moves, from what the screen shows where the menu will open (the
/// display's `prepare_menu`): then opening the menu blurs nothing.
///
/// Two buffers of the area's size (a 300x818 menu: 1.9 MiB), a third
/// while an animation's frames defer (`settle`, `let_pending_go`), asked with
/// `try_reserve` - never needed: without them the glass is made each
/// time, as before. Let go with the display's other caches when memory
/// runs low.
#[derive(Default)]
pub struct Glass {
    under: Vec<u32>,
    glass: Vec<u32>,
    /// What `glass` is: where it is on the screen, its tint and the
    /// tint's opacity. None: nothing kept.
    made: Option<(Rect, u32, u8)>,
    /// What lay under it when an animation's frame found the glass stale
    /// and laid it anyway (`frost`'s `defer`): the glass is made of this
    /// after that frame (`settle`). Empty: nothing waits.
    pending: Vec<u32>,
    pending_for: Option<(Rect, u32, u8)>,
}

/// How `Glass::frost` drew.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Frosted {
    /// The glass kept was laid: nothing blurred.
    Kept,
    /// Blurred now (and kept, if it could be).
    Made,
    /// The kept glass laid over what is no longer what it was made of,
    /// in an animation's frame: made again after it (`settle`).
    Stale,
    /// Nothing drawn: a format of bits, or no memory (`frost`'s false).
    Not,
}

impl Glass {
    /// The bytes it holds.
    pub fn bytes(&self) -> usize {
        (self.under.capacity() + self.glass.capacity() + self.pending.capacity()) * 4
    }

    /// Whether the glass kept is for `place` on the screen, `tint` at
    /// `alpha`, and was made of what `rect` of `source` holds now.
    pub fn fits(&self, source: &Image, rect: Rect, place: Rect, tint: u32, alpha: u8) -> bool {
        self.made == Some((place, tint, alpha))
            && Image::new(&self.under, rect.width, rect.height, rect.width as usize).is_some_and(|under| source.same(rect, &under))
    }

    /// The glass made of `rect` of `source` (all of it inside), for
    /// `place` on the screen, and kept. False - nothing kept - for a
    /// format of bits or if the memory is not there.
    pub fn make(&mut self, source: &Image, rect: Rect, place: Rect, tint: u32, alpha: u8, format: &Format, pool: &mut Pool) -> bool {
        self.made = None;
        let count = rect.width as usize * rect.height as usize;
        if rect.is_empty() || rect.clip(&source.bounds()) != rect || !format.bytes() || !room(&mut self.under, count) || !room(&mut self.glass, count) {
            return false;
        }
        let stride = rect.width as usize;
        if let Some(mut under) = Surface::new(&mut self.under, rect.width, rect.height, stride) {
            under.copy(source, rect, 0, 0);
        }
        // Blurred from `under` itself, not a copy of it (as `frost` must
        // make): lent as the picture, and taken back.
        let picture = Picture { width: rect.width, height: rect.height, pixels: core::mem::take(&mut self.under) };
        let blurred = picture.blurred(pool);
        self.under = picture.pixels;
        let Some(blurred) = blurred else { return false };
        // The tint, then the blur over it at what the tint leaves, as
        // `frost` lays them.
        if let (Some(mut glass), Some(image)) = (Surface::new(&mut self.glass, rect.width, rect.height, stride), Image::new(&blurred.pixels, rect.width, rect.height, stride)) {
            let whole = glass.bounds();
            glass.fill(whole, tint);
            glass.blend(&image, whole, 0, 0, 255 - alpha, format);
        }
        pool.give(blurred.pixels);
        self.made = Some((place, tint, alpha));
        true
    }

    /// `rect` of `surface` (at `place` on the screen) made frosted
    /// glass of `tint` at `alpha`, as `frost` makes it: the kept glass
    /// laid if it fits what is there, else made now and kept. A `rect`
    /// not all on the surface is frosted as `frost` does, not kept.
    ///
    /// With `defer` (an animation's frame, whose budget is 2 ms: the
    /// menu fading in over a window that opens or closes under it, and
    /// so changes under it at every frame), glass kept for the same
    /// place and tint is laid even though what is under it changed, and
    /// what is there now kept for `settle` to make the glass of after
    /// the frame: the change shows a frame later (10 ms), and the frame
    /// never blurs - as compositors use the last frame's blur.
    #[allow(clippy::too_many_arguments)]
    pub fn frost(&mut self, surface: &mut Surface, rect: Rect, place: Rect, tint: u32, alpha: u8, format: &Format, pool: &mut Pool, defer: bool) -> Frosted {
        let made = |done: bool| if done { Frosted::Made } else { Frosted::Not };
        if rect.clip(&surface.bounds()) != rect {
            return made(frost(surface, rect, tint, alpha, format, pool));
        }
        let key = (place, tint, alpha);
        let how = if self.fits(&surface.image(), rect, place, tint, alpha) {
            Frosted::Kept
        } else if defer && self.made == Some(key) && room(&mut self.pending, rect.width as usize * rect.height as usize) {
            if let Some(mut pending) = Surface::new(&mut self.pending, rect.width, rect.height, rect.width as usize) {
                pending.copy(&surface.image(), rect, 0, 0);
            }
            self.pending_for = Some(key);
            Frosted::Stale
        } else if self.make(&surface.image(), rect, place, tint, alpha, format, pool) {
            Frosted::Made
        } else {
            return made(frost(surface, rect, tint, alpha, format, pool));
        };
        if let Some(glass) = Image::new(&self.glass, rect.width, rect.height, rect.width as usize) {
            surface.copy(&glass, glass.bounds(), rect.x, rect.y);
        }
        how
    }

    /// Room asked ahead for what a deferred frame keeps (`count`
    /// pixels): the display asks on the press that opens the menu, so
    /// no frame of its fade asks memory.
    pub fn reserve_pending(&mut self, count: usize) {
        let _ = room(&mut self.pending, count);
    }

    /// What a deferred frame kept (`frost`'s `defer`) given back: the
    /// menu closed, no frame defers again soon.
    pub fn let_pending_go(&mut self) {
        if self.pending_for.is_none() {
            self.pending = Vec::new();
        }
    }

    /// The glass made of what a deferred frame found under it (`frost`'s
    /// `defer`), if one did: where it is on the screen, to be drawn again
    /// there - also if it could not be made (no memory: the stale glass
    /// is then dropped, and the next composition, not deferred, makes it
    /// or draws as without). None if nothing waited.
    pub fn settle(&mut self, format: &Format, pool: &mut Pool) -> Option<Rect> {
        let (place, tint, alpha) = self.pending_for.take()?;
        let pending = core::mem::take(&mut self.pending);
        let made = Image::new(&pending, place.width, place.height, place.width as usize).is_some_and(|source| self.make(&source, source.bounds(), place, tint, alpha, format, pool));
        if !made {
            self.made = None;
        }
        self.pending = pending;
        Some(place)
    }
}

/// `pixels` made `count` long, the memory asked for only if it holds
/// fewer: false if it is not there.
fn room(pixels: &mut Vec<u32>, count: usize) -> bool {
    if pixels.capacity() < count {
        pixels.clear();
        if pixels.try_reserve_exact(count).is_err() {
            return false;
        }
    }
    pixels.resize(count, 0);
    true
}

/// What text must reach on what it is drawn on (WCAG AA, 4.5:1, with
/// `gui::accent`'s room for its tables).
const AA: u32 = 455;

/// The least opacity of `back` (0xRRGGBB) laid over anything at all
/// that keeps every one of `texts` AA on it (look-1, the design's §4):
/// what shows through frosted glass may be black, white or any colour,
/// and what is seen is the blend of it and `back`. Every grey from
/// black to white is tried: a colour's blend has a luminance between
/// black's and white's, so a grey of the same luminance is among them,
/// and contrast is a matter of luminance alone. 255 if even `back`
/// itself is not enough. Worked out when the theme changes, not each
/// frame (256 x 256 ratios at most, early out).
pub fn least_opacity(back: u32, texts: &[u32]) -> u8 {
    let format = Format::XRGB8888;
    (0..=255u8)
        .find(|&alpha| (0..=255u32).all(|grey| texts.iter().all(|&text| crate::accent::ratio(text, format.mix(grey * 0x0001_0101, back, alpha)) >= AA)))
        .unwrap_or(255)
}

/// Transparency as settingsd keeps it (look-1): `on` (the default) or
/// `off` - the panel and the start menu frosted or solid, windows'
/// own opacity (`display opacity`) shown or not. High contrast turns it
/// off whatever is kept.
pub const SETTING: &str = "desktop.transparency";

/// The kept value read untrusted, as reduce motion's: `on` or `off`,
/// spaces round it allowed, anything else refused (the display then
/// leaves transparency as it is).
pub fn read(value: &str) -> Result<bool, crate::animation::Refused> {
    crate::animation::read_reduce_motion(value)
}

/// A watched change's text, `name=value`: the value read, if it is this
/// setting's - None for another (a watch is by prefix).
pub fn changed(text: &str) -> Option<Result<bool, crate::animation::Refused>> {
    let (name, value) = text.split_once('=')?;
    (name == SETTING).then(|| read(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gfx::avg_bytes;

    #[test]
    fn frosted_glass_is_the_blur_under_the_tint() {
        let format = Format::XRGB8888;
        let mut pixels = alloc::vec![0u32; 64 * 32];
        let mut surface = Surface::new(&mut pixels, 64, 32, 64).unwrap();
        // Half black, half white; frosted from (8, 4), past the right
        // edge (cut to it).
        surface.fill(Rect::new(32, 0, 32, 32), 0x00FF_FFFF);
        // What is under the cut part, blurred alone (the blur stops at
        // its edges).
        let cut = Picture { width: 56, height: 28, pixels: (0..28).flat_map(|_| (8..64u32).map(|x| if x < 32 { 0 } else { 0x00FF_FFFF })).collect() };
        let blurred = cut.blurred(&mut Pool::default()).unwrap().pixels;
        assert!(frost(&mut surface, Rect::new(8, 4, 100, 100), 0x0020_3040, 230, &format, &mut Pool::default()));
        for y in 0..28u32 {
            for x in 0..56u32 {
                let want = format.mix(0x0020_3040, blurred[(y * 56 + x) as usize], 255 - 230);
                assert_eq!(surface.get(8 + x as i32, 4 + y as i32), Some(want), "({x}, {y})");
            }
        }
        // Outside it, as it was.
        assert_eq!((surface.get(7, 10), surface.get(40, 3)), (Some(0), Some(0x00FF_FFFF)));
        // Nothing drawn for a format of bits, or nothing to frost.
        let mut pixels = alloc::vec![5u32; 16];
        let mut small = Surface::new(&mut pixels, 4, 4, 4).unwrap();
        let rgb565 = Format { red_size: 5, red_shift: 11, green_size: 6, green_shift: 5, blue_size: 5, blue_shift: 0 };
        let whole = small.bounds();
        assert!(!frost(&mut small, whole, 0, 200, &rgb565, &mut Pool::default()));
        assert!(!frost(&mut small, Rect::new(10, 10, 4, 4), 0, 200, &format, &mut Pool::default()));
        assert!(pixels.iter().all(|&p| p == 5));
    }

    #[test]
    fn kept_glass_is_the_same_glass_and_only_over_what_it_was_made_of() {
        let format = Format::XRGB8888;
        let scene = |pixels: &mut Vec<u32>| {
            let mut surface = Surface::new(pixels, 64, 48, 64).unwrap();
            surface.fill(Rect::new(0, 0, 64, 48), 0x0010_2030);
            surface.fill(Rect::new(20, 0, 30, 48), 0x00F0_E0D0);
        };
        let rect = Rect::new(8, 6, 40, 30);
        let place = rect.offset(100, 200);
        // What `frost` draws, once.
        let mut want = alloc::vec![0u32; 64 * 48];
        scene(&mut want);
        assert!(frost(&mut Surface::new(&mut want, 64, 48, 64).unwrap(), rect, 0x0020_3040, 200, &format, &mut Pool::default()));
        let mut glass = Glass::default();
        let mut pool = Pool::default();
        let mut pixels = alloc::vec![0u32; 64 * 48];
        // Made the first time, laid the second: the same pixels both times.
        for expected in [Frosted::Made, Frosted::Kept] {
            scene(&mut pixels);
            let mut surface = Surface::new(&mut pixels, 64, 48, 64).unwrap();
            assert_eq!(glass.frost(&mut surface, rect, place, 0x0020_3040, 200, &format, &mut pool, false), expected);
            assert_eq!(pixels, want);
        }
        assert!(glass.bytes() >= 2 * 40 * 30 * 4);
        // One pixel under it changed: made again, of the change.
        scene(&mut pixels);
        pixels[20 * 64 + 30] = 0x00FF_0000;
        let mut changed = pixels.clone();
        assert!(frost(&mut Surface::new(&mut changed, 64, 48, 64).unwrap(), rect, 0x0020_3040, 200, &format, &mut Pool::default()));
        assert_eq!(glass.frost(&mut Surface::new(&mut pixels, 64, 48, 64).unwrap(), rect, place, 0x0020_3040, 200, &format, &mut pool, false), Frosted::Made);
        assert_eq!(pixels, changed);
        // Another tint, opacity or place: made again.
        for (tint, alpha, at) in [(0x0020_3041, 200, place), (0x0020_3040, 201, place), (0x0020_3040, 200, place.offset(1, 0))] {
            scene(&mut pixels);
            assert_eq!(glass.frost(&mut Surface::new(&mut pixels, 64, 48, 64).unwrap(), rect, at, tint, alpha, &format, &mut pool, false), Frosted::Made);
        }
        // Made ahead from an image (the display's back buffer), then laid.
        let mut ahead = Glass::default();
        scene(&mut pixels);
        assert!(ahead.make(&Image::new(&pixels, 64, 48, 64).unwrap(), rect, place, 0x0020_3040, 200, &format, &mut pool));
        assert!(ahead.fits(&Image::new(&pixels, 64, 48, 64).unwrap(), rect, place, 0x0020_3040, 200));
        assert_eq!(ahead.frost(&mut Surface::new(&mut pixels, 64, 48, 64).unwrap(), rect, place, 0x0020_3040, 200, &format, &mut pool, false), Frosted::Kept);
        assert_eq!(pixels, want);
        // Past the surface's edge: frosted as `frost` does, not kept.
        let mut edge = Glass::default();
        scene(&mut pixels);
        let mut cut = pixels.clone();
        assert!(frost(&mut Surface::new(&mut cut, 64, 48, 64).unwrap(), Rect::new(40, 40, 40, 40), 0x0020_3040, 200, &format, &mut Pool::default()));
        assert_eq!(edge.frost(&mut Surface::new(&mut pixels, 64, 48, 64).unwrap(), Rect::new(40, 40, 40, 40), place, 0x0020_3040, 200, &format, &mut pool, false), Frosted::Made);
        assert_eq!((pixels == cut, edge.bytes()), (true, 0));
        // A format of bits: nothing drawn, nothing kept.
        let rgb565 = Format { red_size: 5, red_shift: 11, green_size: 6, green_shift: 5, blue_size: 5, blue_shift: 0 };
        scene(&mut pixels);
        let before = pixels.clone();
        assert_eq!(edge.frost(&mut Surface::new(&mut pixels, 64, 48, 64).unwrap(), rect, place, 0, 200, &rgb565, &mut pool, false), Frosted::Not);
        assert!(!edge.make(&Image::new(&before, 64, 48, 64).unwrap(), rect, place, 0, 200, &rgb565, &mut pool));
        assert_eq!(pixels, before);
        assert!(!edge.make(&Image::new(&before, 64, 48, 64).unwrap(), Rect::new(0, 0, 0, 0), place, 0, 200, &format, &mut pool));
        assert_eq!(edge.settle(&format, &mut pool), None, "nothing waits");
    }

    #[test]
    fn a_deferred_frame_lays_the_kept_glass_and_the_new_is_made_after() {
        let format = Format::XRGB8888;
        let rect = Rect::new(4, 4, 40, 30);
        let place = rect.offset(10, 20);
        let mut pixels = alloc::vec![0x0030_6090u32; 64 * 48];
        let mut glass = Glass::default();
        let mut pool = Pool::default();
        // Nothing kept yet: made, deferred or not.
        assert_eq!(glass.frost(&mut Surface::new(&mut pixels, 64, 48, 64).unwrap(), rect, place, 0x0020_3040, 200, &format, &mut pool, true), Frosted::Made);
        let first = pixels.clone();
        // What is under it changes: the frame lays the old glass...
        let mut changed = alloc::vec![0x0030_6090u32; 64 * 48];
        changed[10 * 64 + 10] = 0x00FF_FFFF;
        let mut pixels = changed.clone();
        assert_eq!(glass.frost(&mut Surface::new(&mut pixels, 64, 48, 64).unwrap(), rect, place, 0x0020_3040, 200, &format, &mut pool, true), Frosted::Stale);
        assert_eq!(pixels, first, "the old glass laid");
        // ...and after it, the glass of the change is made: the next
        // frame lays it, as a frost of the change would be.
        assert_eq!(glass.settle(&format, &mut pool), Some(place));
        assert_eq!(glass.settle(&format, &mut pool), None, "once");
        // What the deferred frame kept given back once nothing waits;
        // asked again ahead.
        let before = glass.bytes();
        glass.let_pending_go();
        assert!(glass.bytes() < before);
        glass.reserve_pending(40 * 30);
        assert_eq!(glass.bytes(), before);
        glass.let_pending_go();
        assert!(glass.bytes() < before);
        let mut want = changed.clone();
        assert!(frost(&mut Surface::new(&mut want, 64, 48, 64).unwrap(), rect, 0x0020_3040, 200, &format, &mut Pool::default()));
        let mut pixels = changed.clone();
        assert_eq!(glass.frost(&mut Surface::new(&mut pixels, 64, 48, 64).unwrap(), rect, place, 0x0020_3040, 200, &format, &mut pool, true), Frosted::Kept);
        assert_eq!(pixels, want);
        // Another tint is not deferred: made at once.
        let mut pixels = changed.clone();
        assert_eq!(glass.frost(&mut Surface::new(&mut pixels, 64, 48, 64).unwrap(), rect, place, 0x0020_3041, 200, &format, &mut pool, true), Frosted::Made);
    }

    #[test]
    fn the_kept_switch_is_read_untrusted() {
        assert_eq!((read(" on\n"), read("off")), (Ok(true), Ok(false)));
        assert!(read("yes").is_err());
        assert_eq!(changed("desktop.transparency=off"), Some(Ok(false)));
        assert_eq!(changed("desktop.transparency-x=off"), None);
        assert_eq!(changed("desktop.transparency"), None);
        assert!(changed("desktop.transparency=1").unwrap().is_err());
        assert!(SETTING.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.') && SETTING.len() <= 64);
    }

    #[test]
    fn frosted_glass_keeps_its_text_readable_over_anything() {
        let format = Format::XRGB8888;
        let check = |back: u32, texts: &[u32]| {
            let alpha = least_opacity(back, texts);
            // AA over black, white and every grey at that opacity...
            for grey in 0..=255u32 {
                for &text in texts {
                    assert!(crate::accent::ratio(text, format.mix(grey * 0x0001_0101, back, alpha)) >= AA, "{back:06x} {text:06x} {alpha} {grey}");
                }
            }
            // ...and not at one less: the least.
            if alpha > 0 {
                let less = alpha - 1;
                assert!((0..=255u32).any(|grey| texts.iter().any(|&text| crate::accent::ratio(text, format.mix(grey * 0x0001_0101, back, less)) < AA)), "{back:06x} {alpha}");
            }
            alpha
        };
        // Every theme's panel and menu with their texts.
        for light in [false, true] {
            let theme = crate::toolkit::Theme::chosen(format, false, light);
            let band = check(theme.band, &[theme.band_text, theme.band_muted]);
            let menu = check(theme.menu, &[theme.menu_text, theme.menu_muted]);
            // Glass, not a solid: well short of whole on both themes.
            assert!(band < 250 && menu < 250, "{light}: {band} {menu}");
        }
        // White text on white: nothing helps - whole.
        assert_eq!(least_opacity(0x00FF_FFFF, &[0x00FF_FFFF]), 255);
        // No text: any glass does.
        assert_eq!(least_opacity(0x0012_3456, &[]), 0);
    }

    fn picture(width: u32, height: u32, value: impl Fn(u32, u32) -> u32) -> Picture {
        let mut p = Picture::new(width, height).unwrap();
        for y in 0..height {
            for x in 0..width {
                p.pixels[(y * width + x) as usize] = value(x, y);
            }
        }
        p
    }

    #[test]
    fn a_flat_picture_stays_flat_and_the_size_comes_back() {
        for (w, h) in [(1, 1), (2, 2), (3, 5), (17, 9), (480, 40), (301, 517)] {
            let p = picture(w, h, |_, _| 0x0040_80C0);
            let b = p.blurred(&mut Pool::default()).unwrap();
            assert_eq!((b.width, b.height), (w, h));
            assert!(b.pixels.iter().all(|&px| px == 0x0040_80C0), "{w}x{h}");
        }
        assert!(Picture::new(0, 4).unwrap().blurred(&mut Pool::default()).is_none());
        assert!(Picture::new(4, 0).unwrap().halved(&mut Pool::default()).is_none() && Picture::new(0, 4).unwrap().doubled(2, 2, &mut Pool::default()).is_none());
    }

    #[test]
    fn an_edge_is_softened_and_reaches_no_further_than_reach() {
        // Black left, white right of column 64, on a 128x16 picture.
        let p = picture(128, 16, |x, _| if x < 64 { 0 } else { 0x00FF_FFFF });
        let b = p.blurred(&mut Pool::default()).unwrap();
        let at = |x: u32| b.pixels[(8 * 128 + x) as usize] & 0xFF;
        // Far from the edge: as it was; near it: between, rising.
        assert_eq!(at(64 - REACH - 1), 0);
        assert_eq!(at(64 + REACH), 0xFF);
        let ramp: Vec<u32> = (64 - REACH..64 + REACH).map(at).collect();
        assert!(ramp.windows(2).all(|w| w[0] <= w[1]), "{ramp:?}");
        assert!(ramp.iter().filter(|&&v| v > 0 && v < 0xFF).count() >= 8, "softened: {ramp:?}");
        // Each row the same (nothing changes down the picture).
        assert!((0..16).all(|y| b.pixels[(y * 128) as usize..(y * 128 + 128) as usize] == b.pixels[8 * 128..8 * 128 + 128]));
    }

    #[test]
    fn a_pool_keeps_its_buffers_and_gives_the_same_blur() {
        let picture = Picture { width: 37, height: 23, pixels: (0..37 * 23).map(|k: u32| k.wrapping_mul(0x9E37_79B9) & 0x00FF_FFFF).collect() };
        let mut pool = Pool::default();
        let first = picture.blurred(&mut pool).unwrap();
        let held = pool.bytes();
        assert!(held > 0 && pool.kept.len() <= POOL_MAX);
        // Again from the kept buffers: the same pixels, nothing more held.
        let again = picture.blurred(&mut pool).unwrap();
        assert_eq!((again.pixels == first.pixels, pool.bytes()), (true, held));
        assert_eq!(first.pixels, picture.blurred(&mut Pool::default()).unwrap().pixels);
        // Never more than POOL_MAX; an empty buffer not kept.
        for _ in 0..POOL_MAX + 3 {
            pool.give(alloc::vec![0; 4]);
        }
        pool.give(Vec::new());
        assert_eq!(pool.kept.len(), POOL_MAX);
    }

    #[test]
    fn halving_and_doubling_are_their_means() {
        let p = picture(5, 3, |x, y| (x * 40 + y * 7) * 0x0001_0101);
        let h = p.halved(&mut Pool::default()).unwrap();
        assert_eq!((h.width, h.height), (3, 2));
        let px = |p: &Picture, x: u32, y: u32| p.pixels[(y * p.width + x) as usize];
        // A square's mean: the two rows' means, then the two columns'.
        let want = avg_bytes(avg_bytes(px(&p, 0, 0), px(&p, 0, 1)), avg_bytes(px(&p, 1, 0), px(&p, 1, 1)));
        assert_eq!(px(&h, 0, 0), want);
        // The odd last column and row taken twice.
        assert_eq!(px(&h, 2, 1), px(&p, 4, 2));
        let d = h.doubled(5, 3, &mut Pool::default()).unwrap();
        assert_eq!((d.width, d.height), (5, 3));
        // Across, then down: three quarters of the nearest.
        let across = |y: u32, x: u32| {
            let at = x / 2;
            let next = if x % 2 == 0 { at.saturating_sub(1) } else { (at + 1).min(2) };
            avg_bytes(px(&h, at, y), avg_bytes(px(&h, at, y), px(&h, next, y)))
        };
        let want = avg_bytes(across(1, 3), avg_bytes(across(1, 3), across(0, 3)));
        assert_eq!(px(&d, 3, 2), want);
        // Asked bigger than twice: twice.
        let big = h.doubled(100, 100, &mut Pool::default()).unwrap();
        assert_eq!((big.width, big.height), (6, 4));
    }
}
