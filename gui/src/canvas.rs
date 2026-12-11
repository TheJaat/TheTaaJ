//! The drawing program's picture (paint-1, K236): pixels painted with a
//! round brush along the pointer's path, and an undo history that never
//! grows past its limits - decided here, tested on the host; `paint`
//! does the window and the files.
//!
//! **Bounded:** a canvas is at most `SIDE_MAX` a side and `PIXELS_MAX`
//! pixels (a picture opened bigger is refused, not shrunk: saving it
//! would lose what was there). The undo history keeps, for each stroke,
//! only the rectangle it changed as it was before; at most `UNDO_STEPS`
//! of them and `UNDO_BYTES` in all, the oldest dropped first. A stroke
//! that changed more than `UNDO_BYTES` by itself (a fill of a whole big
//! canvas cannot happen with a brush, but a cleared one can) empties the
//! history: undo then says there is nothing to undo, rather than keep
//! something unbounded.

use alloc::vec::Vec;

/// A canvas's largest side, and its most pixels: 1920x1200 (9.2 MB of
/// RGBA), a screen's worth.
pub const SIDE_MAX: u32 = 4096;
pub const PIXELS_MAX: u64 = 1920 * 1200;
/// The brush's largest radius.
pub const RADIUS_MAX: u32 = 32;
/// The undo history's most steps, and most bytes of saved pixels.
pub const UNDO_STEPS: usize = 64;
pub const UNDO_BYTES: usize = 16 << 20;

pub type Pixel = [u8; 4];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CanvasError {
    /// No pixels, or more than `SIDE_MAX`/`PIXELS_MAX`.
    Size,
    /// The pixels given are not width x height of them.
    Pixels,
}

/// A rectangle of the canvas: `x`, `y`, `width`, `height`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Area {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Area {
    fn joined(self, other: Area) -> Area {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        let right = (self.x + self.width).max(other.x + other.width);
        let bottom = (self.y + self.height).max(other.y + other.height);
        Area { x, y, width: right - x, height: bottom - y }
    }

    fn bytes(self) -> usize {
        self.width as usize * self.height as usize * 4
    }
}

/// What a stroke changed: the area, and its pixels before.
struct Step {
    area: Area,
    before: Vec<Pixel>,
}

pub struct Canvas {
    width: u32,
    height: u32,
    pixels: Vec<Pixel>,
    /// The stroke being painted: its pixels before it began (the whole
    /// canvas's - kept only while the button is down) and what it has
    /// touched so far.
    stroke: Option<(Vec<Pixel>, Option<Area>)>,
    /// Where the pointer was at the stroke's last point.
    last: Option<(i32, i32)>,
    history: Vec<Step>,
    history_bytes: usize,
    /// Changed since `saved`.
    changed: bool,
}

/// Checks a canvas's size against the limits.
pub fn check(width: u32, height: u32) -> Result<(), CanvasError> {
    if width == 0 || height == 0 || width > SIDE_MAX || height > SIDE_MAX || u64::from(width) * u64::from(height) > PIXELS_MAX {
        return Err(CanvasError::Size);
    }
    Ok(())
}

impl Canvas {
    /// A new canvas of one colour.
    pub fn new(width: u32, height: u32, colour: Pixel) -> Result<Canvas, CanvasError> {
        check(width, height)?;
        Ok(Canvas::from_pixels(width, height, alloc::vec![colour; (width * height) as usize]))
    }

    /// A canvas of a picture read from a file (its size checked first).
    pub fn open(width: u32, height: u32, pixels: Vec<Pixel>) -> Result<Canvas, CanvasError> {
        check(width, height)?;
        if pixels.len() != (width * height) as usize {
            return Err(CanvasError::Pixels);
        }
        Ok(Canvas::from_pixels(width, height, pixels))
    }

    fn from_pixels(width: u32, height: u32, pixels: Vec<Pixel>) -> Canvas {
        Canvas { width, height, pixels, stroke: None, last: None, history: Vec::new(), history_bytes: 0, changed: false }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn pixels(&self) -> &[Pixel] {
        &self.pixels
    }

    pub fn at(&self, x: u32, y: u32) -> Pixel {
        self.pixels[(y * self.width + x) as usize]
    }

    /// Changed since it was opened or last saved.
    pub fn changed(&self) -> bool {
        self.changed
    }

    pub fn saved(&mut self) {
        self.changed = false;
    }

    pub fn undo_steps(&self) -> usize {
        self.history.len()
    }

    /// The pointer pressed at (`x`, `y`), canvas coordinates (anywhere:
    /// off the canvas paints only what of the brush is on it).
    pub fn begin(&mut self, x: i32, y: i32, radius: u32, colour: Pixel) -> Option<Area> {
        self.end();
        self.stroke = Some((self.pixels.clone(), None));
        self.last = Some((x, y));
        self.dab(x, y, radius, colour)
    }

    /// The pointer moved to (`x`, `y`) with the button down: a line of
    /// dabs from where it was, so a fast move leaves no gaps. Returns
    /// the area changed, to draw again.
    pub fn to(&mut self, x: i32, y: i32, radius: u32, colour: Pixel) -> Option<Area> {
        let Some((x0, y0)) = self.last else { return None };
        self.last = Some((x, y));
        // A dab every pixel along the longer axis (Bresenham's steps).
        let (dx, dy) = (x - x0, y - y0);
        let steps = dx.abs().max(dy.abs()).max(1);
        let mut changed: Option<Area> = None;
        for i in 1..=steps {
            let (px, py) = (x0 + dx * i / steps, y0 + dy * i / steps);
            if let Some(area) = self.dab(px, py, radius, colour) {
                changed = Some(changed.map_or(area, |c| c.joined(area)));
            }
        }
        changed
    }

    /// The button let go: the stroke goes into the undo history.
    pub fn end(&mut self) {
        self.last = None;
        let Some((before, touched)) = self.stroke.take() else { return };
        let Some(area) = touched else { return };
        let mut saved = Vec::with_capacity(area.bytes() / 4);
        for y in area.y..area.y + area.height {
            let row = (y * self.width) as usize;
            saved.extend_from_slice(&before[row + area.x as usize..row + (area.x + area.width) as usize]);
        }
        self.push(Step { area, before: saved });
    }

    fn push(&mut self, step: Step) {
        let bytes = step.area.bytes();
        if bytes > UNDO_BYTES {
            self.history.clear();
            self.history_bytes = 0;
            return;
        }
        while self.history.len() >= UNDO_STEPS || self.history_bytes + bytes > UNDO_BYTES {
            let oldest = self.history.remove(0);
            self.history_bytes -= oldest.area.bytes();
        }
        self.history_bytes += bytes;
        self.history.push(step);
    }

    /// The last stroke taken back. Returns the area changed, or `None`
    /// when there is nothing to undo.
    pub fn undo(&mut self) -> Option<Area> {
        self.end();
        let step = self.history.pop()?;
        self.history_bytes -= step.area.bytes();
        let Area { x, y, width, height } = step.area;
        for row in 0..height {
            let at = ((y + row) * self.width + x) as usize;
            let from = (row * width) as usize;
            self.pixels[at..at + width as usize].copy_from_slice(&step.before[from..from + width as usize]);
        }
        self.changed = true;
        Some(step.area)
    }

    /// The whole canvas one colour, as one undoable step.
    pub fn clear(&mut self, colour: Pixel) -> Area {
        self.end();
        let area = Area { x: 0, y: 0, width: self.width, height: self.height };
        let before = core::mem::replace(&mut self.pixels, alloc::vec![colour; (self.width * self.height) as usize]);
        self.push(Step { area, before });
        self.changed = true;
        area
    }

    /// A round dab of `radius` (0: one pixel) at (`cx`, `cy`).
    fn dab(&mut self, cx: i32, cy: i32, radius: u32, colour: Pixel) -> Option<Area> {
        let r = radius.min(RADIUS_MAX) as i32;
        let (w, h) = (self.width as i32, self.height as i32);
        let (left, right) = ((cx - r).max(0), (cx + r).min(w - 1));
        let (top, bottom) = ((cy - r).max(0), (cy + r).min(h - 1));
        if left > right || top > bottom {
            return None;
        }
        for y in top..=bottom {
            for x in left..=right {
                let (ex, ey) = (x - cx, y - cy);
                if ex * ex + ey * ey <= r * r + r {
                    self.pixels[(y * w + x) as usize] = colour;
                }
            }
        }
        let area = Area { x: left as u32, y: top as u32, width: (right - left + 1) as u32, height: (bottom - top + 1) as u32 };
        if let Some((_, touched)) = self.stroke.as_mut() {
            *touched = Some(touched.map_or(area, |t| t.joined(area)));
        }
        self.changed = true;
        Some(area)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Pixel = [255, 255, 255, 255];
    const RED: Pixel = [255, 0, 0, 255];
    const BLUE: Pixel = [0, 0, 255, 255];

    #[test]
    fn sizes_past_the_limits_are_refused() {
        assert!(Canvas::new(640, 400, WHITE).is_ok());
        assert!(Canvas::new(1920, 1200, WHITE).is_ok());
        assert_eq!(Canvas::new(1920, 1201, WHITE).err(), Some(CanvasError::Size));
        assert_eq!(Canvas::new(0, 10, WHITE).err(), Some(CanvasError::Size));
        assert_eq!(Canvas::new(SIDE_MAX + 1, 1, WHITE).err(), Some(CanvasError::Size));
        assert_eq!(Canvas::open(2, 2, alloc::vec![WHITE; 3]).err(), Some(CanvasError::Pixels));
    }

    #[test]
    fn a_stroke_paints_a_line_without_gaps_and_undo_takes_it_back() {
        let mut c = Canvas::new(100, 50, WHITE).unwrap();
        assert!(!c.changed());
        c.begin(10, 10, 0, RED);
        // A fast move: one event 60 pixels on.
        let area = c.to(70, 10, 0, RED).unwrap();
        c.end();
        assert!((10..=70).all(|x| c.at(x, 10) == RED));
        assert_eq!(c.at(71, 10), WHITE);
        assert_eq!(area, Area { x: 11, y: 10, width: 60, height: 1 });
        assert!(c.changed());
        assert_eq!(c.undo_steps(), 1);
        assert_eq!(c.undo(), Some(Area { x: 10, y: 10, width: 61, height: 1 }));
        assert!(c.pixels().iter().all(|&p| p == WHITE));
        assert_eq!(c.undo(), None);
    }

    #[test]
    fn the_brush_is_round_and_stays_on_the_canvas() {
        let mut c = Canvas::new(20, 20, WHITE).unwrap();
        c.begin(0, 0, 3, BLUE);
        c.end();
        assert_eq!(c.at(0, 0), BLUE);
        assert_eq!(c.at(3, 0), BLUE);
        assert_eq!(c.at(3, 3), WHITE); // the corner: outside the circle
        // Off the canvas entirely: nothing, and nothing to undo.
        assert_eq!(c.begin(-50, -50, 3, BLUE), None);
        c.end();
        assert_eq!(c.undo_steps(), 1);
        // A radius past the most is the most.
        c.begin(10, 10, 1000, RED);
        c.end();
        assert_eq!(c.at(10, 10 + RADIUS_MAX.min(9)), RED);
    }

    #[test]
    fn undo_steps_in_order_and_the_history_is_bounded() {
        let mut c = Canvas::new(200, 200, WHITE).unwrap();
        c.begin(10, 10, 2, RED);
        c.end();
        c.begin(10, 10, 2, BLUE);
        c.end();
        assert_eq!(c.at(10, 10), BLUE);
        c.undo();
        assert_eq!(c.at(10, 10), RED);
        c.undo();
        assert_eq!(c.at(10, 10), WHITE);
        // Past UNDO_STEPS: the oldest go.
        for i in 0..UNDO_STEPS + 10 {
            c.begin(i as i32, 50, 0, RED);
            c.end();
        }
        assert_eq!(c.undo_steps(), UNDO_STEPS);
        assert!(c.history_bytes <= UNDO_BYTES);
        let mut undone = 0;
        while c.undo().is_some() {
            undone += 1;
        }
        assert_eq!(undone, UNDO_STEPS);
        // The ten oldest dots stay: their steps were dropped.
        assert!((0..10).all(|x| c.at(x, 50) == RED));
        assert!((10..UNDO_STEPS as u32 + 10).all(|x| c.at(x, 50) == WHITE));
    }

    #[test]
    fn the_history_never_holds_more_than_its_bytes() {
        // 1920x1200 clears are 9.2 MB each: one fits in 16 MiB, two do not.
        let mut c = Canvas::new(1920, 1200, WHITE).unwrap();
        c.clear(RED);
        c.clear(BLUE);
        assert_eq!(c.undo_steps(), 1);
        assert!(c.history_bytes <= UNDO_BYTES);
        c.undo();
        assert_eq!(c.at(5, 5), RED);
        assert_eq!(c.undo(), None);
    }

    #[test]
    fn saving_clears_changed() {
        let mut c = Canvas::new(10, 10, WHITE).unwrap();
        c.begin(1, 1, 0, RED);
        c.end();
        assert!(c.changed());
        c.saved();
        assert!(!c.changed());
        c.undo();
        assert!(c.changed());
    }
}
