//! A progress bar (widgets-1): how much of a piece of work is done - or,
//! when that is not known, that work goes on (busy, "indeterminate"): a
//! band that moves along the bar, frame by frame as the program asks
//! (`frame`). Under reduce motion and high contrast (`App::still`) the
//! band stands still - a striped bar that says "busy" without moving. Never focused: it is
//! read, not used.

use alloc::string::String;

use gfx::{Format, Rect, Surface};

use super::{number_text, text_line, CELL_WIDTH};
use crate::glyphs::Glyphs;
use crate::toolkit::{Metric, Theme};

/// Milliseconds between the busy band's frames: at most 20 a second.
pub const FRAME_MS: u64 = 50;

/// How far the band goes in a frame, in pixels.
const STEP: u32 = 6;

/// A progress bar.
pub struct ProgressBar {
    pub rect: Rect,
    done: u32,
    total: u32,
    busy: bool,
    /// The busy band's place, in pixels along the bar.
    phase: u32,
    /// Stand still (reduce motion, high contrast).
    still: bool,
}

impl ProgressBar {
    /// An empty bar at `rect`: 0 of 100.
    pub fn new(rect: Rect) -> ProgressBar {
        ProgressBar { rect, done: 0, total: 100, busy: false, phase: 0, still: false }
    }

    /// `done` of `total` (a `total` of 0 is taken as 1; `done` past it is
    /// taken as all); no longer busy.
    pub fn set(&mut self, done: u32, total: u32) {
        self.total = total.max(1);
        self.done = done.min(self.total);
        self.busy = false;
    }

    /// Busy (the amount not known), or back to the amount.
    pub fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
        self.phase = 0;
    }

    pub fn is_busy(&self) -> bool {
        self.busy
    }

    /// Done and total.
    pub fn value(&self) -> (u32, u32) {
        (self.done, self.total)
    }

    /// The part done, in thousandths.
    pub fn permille(&self) -> u32 {
        (u64::from(self.done) * 1000 / u64::from(self.total)) as u32
    }

    /// Whether the band stands still: set it under the reader's reduce
    /// motion and in high contrast - `App::still` says
    /// when -, where a moving band is hard to follow.
    pub fn set_still(&mut self, still: bool) {
        self.still = still;
    }

    /// Whether the bar wants frames: busy and not still. The program calls
    /// `frame` every `FRAME_MS` while it does (in C,
    /// `taaj_ui_progress_pulse`: libtaajui has no timer of its own).
    pub fn animating(&self) -> bool {
        self.busy && !self.still
    }

    /// The next frame: the band moved on. Whether it moved (draw it
    /// again: only `rect` changed).
    pub fn frame(&mut self) -> bool {
        if !self.animating() {
            return false;
        }
        let span = self.rect.width.max(1) + self.band();
        self.phase = (self.phase + STEP) % span;
        true
    }

    /// The busy band's width: a third of the bar.
    fn band(&self) -> u32 {
        (self.rect.width / 3).max(8)
    }

    /// The bar: an edge in the border colour, the trough in the window's
    /// colour, the part done (or the band) in the accent's shade, and the
    /// per cent as text over it when there is room. Still and busy: every
    /// other stripe of 8 pixels filled.
    pub fn draw(&self, surface: &mut Surface, theme: &Theme, glyphs: &mut Option<Glyphs>, format: &Format) {
        let r = self.rect;
        surface.fill(r, theme.border);
        let inner = Rect::new(r.x + 1, r.y + 1, r.width.saturating_sub(2), r.height.saturating_sub(2));
        surface.fill(inner, theme.panel);
        if self.busy {
            if self.still {
                let mut x = 0;
                while x < inner.width {
                    surface.fill(Rect::new(inner.x + x as i32, inner.y, 8.min(inner.width - x), inner.height), theme.focus);
                    x += 16;
                }
            } else {
                let band = self.band();
                let start = self.phase as i32 - band as i32;
                let left = start.max(0);
                let right = (start + band as i32).min(inner.width as i32);
                if right > left {
                    surface.fill(Rect::new(inner.x + left, inner.y, (right - left) as u32, inner.height), theme.focus);
                }
            }
            return;
        }
        let filled = (u64::from(inner.width) * u64::from(self.done) / u64::from(self.total)) as u32;
        surface.fill(Rect::new(inner.x, inner.y, filled, inner.height), theme.focus);
        // The per cent, centred, when the bar is a line of text high: on
        // a plate of the window's colour so it reads over either part.
        let line = theme.metric(Metric::TextHeight);
        if inner.height >= line + 2 {
            let mut buffer = [0u8; 8];
            let text = number_text(&mut buffer, (self.permille() / 10) as i64, b"%");
            let width = text.len() as u32 * CELL_WIDTH;
            let x = inner.x + (inner.width.saturating_sub(width) / 2) as i32;
            let y = inner.y + (inner.height.saturating_sub(line) / 2) as i32;
            surface.fill(Rect::new(x - 2, y, width + 4, line), theme.panel);
            text_line(surface, x, y, text, text.len(), theme.text, glyphs, format);
        }
    }

    /// What the screen reader says: "progress bar, 40 %", or "progress
    /// bar, busy".
    pub fn spoken(&self) -> String {
        if self.busy {
            String::from("progress bar, busy")
        } else {
            alloc::format!("progress bar, {} %", self.permille() / 10)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toolkit::{text_height, Role};

    fn themes() -> [Theme; 4] {
        [Theme::new(Format::XRGB8888), Theme::light(Format::XRGB8888), Theme::high_contrast(Format::XRGB8888), Theme::new(Format::XRGB8888).accented(Format::XRGB8888, 0x2B6CB0)]
    }

    #[test]
    fn values_are_kept_within_the_total() {
        let mut p = ProgressBar::new(Rect::new(0, 0, 202, 20));
        assert_eq!(p.value(), (0, 100));
        assert_eq!(p.spoken(), "progress bar, 0 %");
        p.set(40, 100);
        assert_eq!(p.permille(), 400);
        assert_eq!(p.spoken(), "progress bar, 40 %");
        p.set(9, 0);
        assert_eq!(p.value(), (1, 1), "no total: all or nothing");
        p.set(u32::MAX, u32::MAX);
        assert_eq!(p.permille(), 1000, "no overflow");
        p.set(300, 200);
        assert_eq!(p.value(), (200, 200));
        p.set_busy(true);
        assert!(p.is_busy());
        assert_eq!(p.spoken(), "progress bar, busy");
        p.set(1, 2);
        assert!(!p.is_busy(), "an amount ends busy");
    }

    #[test]
    fn the_done_part_is_in_the_accent_and_the_per_cent_shows() {
        for theme in themes() {
            let (w, h) = (202u32, text_height() + 8);
            let mut pixels = alloc::vec![0u32; (w * h) as usize];
            let at = |pixels: &[u32], x: i32, y: i32| pixels[(y as u32 * w + x as u32) as usize];
            let mut p = ProgressBar::new(Rect::new(0, 0, w, h));
            p.set(1, 4);
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            p.draw(&mut surface, &theme, &mut None, &Format::XRGB8888);
            assert_eq!(at(&pixels, 0, 0), theme.role(Role::Border));
            assert_eq!(at(&pixels, 1, 1), theme.role(Role::Accent), "done");
            assert_eq!(at(&pixels, 50, 1), theme.role(Role::Accent), "the last done pixel: 200 / 4 = 50");
            assert_eq!(at(&pixels, 51, 1), theme.role(Role::Window), "not done");
            let text = (1..w - 1).flat_map(|x| (1..h - 1).map(move |y| (x, y))).filter(|&(x, y)| at(&pixels, x as i32, y as i32) == theme.role(Role::Text)).count();
            assert!(text > 20, "the per cent is drawn");
            // Too low for text: none.
            let mut low = alloc::vec![0u32; (w * 6) as usize];
            p.rect = Rect::new(0, 0, w, 6);
            let mut surface = Surface::new(&mut low, w, 6, w as usize).unwrap();
            p.draw(&mut surface, &theme, &mut None, &Format::XRGB8888);
            let inside = (1..w - 1).flat_map(|x| (1..5u32).map(move |y| (x, y)));
            assert!(inside.map(|(x, y)| low[(y * w + x) as usize]).all(|p| p == theme.focus || p == theme.panel), "no text inside");
        }
    }

    #[test]
    fn the_busy_band_moves_unless_still() {
        let theme = Theme::new(Format::XRGB8888);
        let (w, h) = (90u32, 10u32);
        let mut pixels = alloc::vec![0u32; (w * h) as usize];
        let mut p = ProgressBar::new(Rect::new(0, 0, w, h));
        assert!(!p.frame(), "not busy: no frames");
        p.set_busy(true);
        assert!(p.animating());
        let lit = |p: &ProgressBar, pixels: &mut [u32]| {
            let mut surface = Surface::new(pixels, w, h, w as usize).unwrap();
            p.draw(&mut surface, &theme, &mut None, &Format::XRGB8888);
            (0..w).filter(|&x| pixels[(5 * w + x) as usize] == theme.focus).collect::<alloc::vec::Vec<_>>()
        };
        assert!(lit(&p, &mut pixels).is_empty(), "the band starts off the bar's left");
        let mut seen = alloc::vec::Vec::new();
        for _ in 0..40 {
            assert!(p.frame());
            let now = lit(&p, &mut pixels);
            assert!(now.len() <= p.band() as usize);
            seen.push(now.first().copied());
        }
        assert!(seen.iter().flatten().any(|&x| x > 40), "it went along");
        assert!(seen.windows(2).any(|pair| pair[0] != pair[1]), "it moved");
        // Still: no frames, a striped bar.
        p.set_still(true);
        assert!(!p.animating());
        assert!(!p.frame());
        let stripes = lit(&p, &mut pixels);
        assert_eq!(stripes.first(), Some(&1));
        assert!(stripes.contains(&8) && !stripes.contains(&9) && stripes.contains(&17));
        // In high contrast (the program sets it still there too).
        let hc = Theme::high_contrast(Format::XRGB8888);
        let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
        p.draw(&mut surface, &hc, &mut None, &Format::XRGB8888);
        assert_eq!(pixels[(5 * w + 1) as usize], hc.focus);
        assert_eq!(pixels[(5 * w + 9) as usize], hc.panel);
    }
}
