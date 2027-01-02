//! pdfview's logic, with no window in it (pdf-1): zoom and fit, which
//! page and where on it, the canvas sizes asked of the renderer, the
//! search, the cache of pages drawn - host-tested.

use alloc::string::String;
use alloc::vec::Vec;

use crate::content::TextChar;
use crate::protocol::SIDE_MAX;

/// The zoom steps, in percent of 96 pixels an inch.
pub const STEPS: [u32; 15] = [25, 33, 50, 67, 75, 90, 100, 110, 125, 150, 175, 200, 250, 300, 400];
/// The most pixels one canvas may have (48 MiB of RGBA).
pub const CANVAS_PIXELS: u64 = 12 << 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    FitWidth,
    FitPage,
    Percent(u32),
}

/// The canvas for a page of `points` (width, height) shown at `zoom` in
/// a view of `view` pixels (the window's, at scale 1) on a monitor of
/// `scale`: its size in device pixels, and the percent it is. Never more
/// than SIDE_MAX a side or CANVAS_PIXELS in all (the zoom is then less
/// than asked); never less than a pixel.
pub fn canvas_size(points: (f32, f32), zoom: Zoom, view: (u32, u32), scale: u32) -> (u32, u32) {
    let (pw, ph) = (points.0.clamp(1.0, 14_400.0), points.1.clamp(1.0, 14_400.0));
    let scale = scale.clamp(1, 4) as f32;
    let (vw, vh) = ((view.0.max(1) as f32) * scale, (view.1.max(1) as f32) * scale);
    // Pixels a point.
    let k = match zoom {
        Zoom::FitWidth => vw / pw,
        Zoom::FitPage => (vw / pw).min(vh / ph),
        Zoom::Percent(p) => 96.0 / 72.0 * p as f32 / 100.0 * scale,
    };
    let mut k = if k.is_finite() && k > 0.0 { k } else { 1.0 };
    let side = SIDE_MAX as f32;
    if pw * k > side {
        k = side / pw;
    }
    if ph * k > side {
        k = side / ph;
    }
    if (pw * k) as f64 * (ph * k) as f64 > CANVAS_PIXELS as f64 {
        k = crate::math::sqrt(CANVAS_PIXELS as f32 / (pw * ph));
    }
    (((pw * k) as u32).clamp(1, SIDE_MAX), ((ph * k) as u32).clamp(1, SIDE_MAX))
}

/// The percent a canvas of `width` pixels shows a page `points` wide at.
pub fn percent_of(width: u32, points: f32, scale: u32) -> u32 {
    let p = width as f32 / points.max(1.0) / (96.0 / 72.0) / scale.max(1) as f32 * 100.0;
    if p.is_finite() {
        (p + 0.5) as u32
    } else {
        100
    }
}

/// The next step in, or out, from `now` percent.
pub fn step(now: u32, inwards: bool) -> u32 {
    if inwards {
        STEPS.iter().copied().find(|&s| s > now).unwrap_or(STEPS[STEPS.len() - 1])
    } else {
        STEPS.iter().rev().copied().find(|&s| s < now).unwrap_or(STEPS[0])
    }
}

/// Where the reader is: the page (from 0) and the view's place on its
/// canvas, in device pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub pages: u32,
    pub page: u32,
    pub x: u32,
    pub y: u32,
}

/// What a move did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Moved {
    /// Nothing (at the first or last page's end).
    No,
    /// Within the page.
    Scrolled,
    /// To another page.
    Page,
}

impl Place {
    pub fn new(pages: u32) -> Place {
        Place { pages: pages.max(1), page: 0, x: 0, y: 0 }
    }

    /// Kept inside a canvas of `canvas` seen through `view` (device px).
    pub fn clamp(&mut self, canvas: (u32, u32), view: (u32, u32)) {
        self.x = self.x.min(canvas.0.saturating_sub(view.0));
        self.y = self.y.min(canvas.1.saturating_sub(view.1));
    }

    pub fn go(&mut self, page: u32) -> Moved {
        let page = page.min(self.pages - 1);
        if page == self.page {
            return Moved::No;
        }
        self.page = page;
        self.x = 0;
        self.y = 0;
        Moved::Page
    }

    /// Down by `by` pixels; past the page's end, the next page's top.
    pub fn down(&mut self, by: u32, canvas: (u32, u32), view: (u32, u32)) -> Moved {
        let bottom = canvas.1.saturating_sub(view.1);
        if self.y < bottom {
            self.y = (self.y + by).min(bottom);
            return Moved::Scrolled;
        }
        if self.page + 1 < self.pages {
            self.go(self.page + 1)
        } else {
            Moved::No
        }
    }

    /// Up by `by`; at the page's top, the page before's end
    /// (`u32::MAX`: clamped when its canvas is known).
    pub fn up(&mut self, by: u32) -> Moved {
        if self.y > 0 {
            self.y = self.y.saturating_sub(by);
            return Moved::Scrolled;
        }
        if self.page > 0 {
            self.page -= 1;
            self.x = 0;
            self.y = u32::MAX;
            return Moved::Page;
        }
        Moved::No
    }

    pub fn across(&mut self, by: i32, canvas: (u32, u32), view: (u32, u32)) -> Moved {
        let right = canvas.0.saturating_sub(view.0);
        let x = (self.x as i64 + by as i64).clamp(0, right as i64) as u32;
        if x == self.x {
            return Moved::No;
        }
        self.x = x;
        Moved::Scrolled
    }
}

/// A page number typed (from 1): the page, from 0; None if not one.
pub fn page_typed(text: &str, pages: u32) -> Option<u32> {
    let n: u32 = text.trim().parse().ok()?;
    (1..=pages).contains(&n).then(|| n - 1)
}

/// A page's text as one string, one character for each of `text`'s.
pub fn plain(text: &[TextChar]) -> String {
    text.iter().map(|t| t.c).collect()
}

fn fold(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

/// Where `query` is in `text`, case ignored and any run of white space
/// matching any other: (first character, how many) for each match.
pub fn find(text: &[TextChar], query: &str) -> Vec<(usize, usize)> {
    let q: Vec<char> = query.split_whitespace().collect::<Vec<_>>().join(" ").chars().map(fold).collect();
    if q.is_empty() {
        return Vec::new();
    }
    let t: Vec<char> = text.iter().map(|c| if c.c.is_whitespace() { ' ' } else { fold(c.c) }).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() {
        // Match q at i, a space in q taking one or more spaces in t.
        let (mut a, mut b) = (i, 0);
        while a < t.len() && b < q.len() {
            if q[b] == ' ' && t[a] == ' ' {
                while a < t.len() && t[a] == ' ' {
                    a += 1;
                }
                b += 1;
            } else if q[b] == t[a] {
                a += 1;
                b += 1;
            } else {
                break;
            }
        }
        if b == q.len() {
            out.push((i, a - i));
            i = a.max(i + 1);
            if out.len() >= 10_000 {
                break;
            }
        } else {
            i += 1;
        }
    }
    out
}

/// The pages drawn, kept: at most `entries` and `bytes`, the least
/// recently used let go first, all of it when memory runs low.
pub struct Cache<T> {
    items: Vec<(Key, T, usize, u64)>,
    entries: usize,
    bytes: usize,
    used: usize,
    clock: u64,
}

/// A page drawn at a size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    pub page: u32,
    pub width: u32,
    pub height: u32,
}

impl<T> Cache<T> {
    pub fn new(entries: usize, bytes: usize) -> Cache<T> {
        Cache { items: Vec::new(), entries: entries.max(1), bytes, used: 0, clock: 0 }
    }

    pub fn get(&mut self, key: Key) -> Option<&T> {
        self.clock += 1;
        let clock = self.clock;
        let item = self.items.iter_mut().find(|(k, ..)| *k == key)?;
        item.3 = clock;
        Some(&item.1)
    }

    pub fn contains(&self, key: Key) -> bool {
        self.items.iter().any(|(k, ..)| *k == key)
    }

    /// Kept, if it fits at all; older ones let go to make room.
    pub fn put(&mut self, key: Key, value: T, size: usize) {
        self.items.retain(|(k, ..)| *k != key);
        self.used = self.items.iter().map(|i| i.2).sum();
        if size > self.bytes {
            return;
        }
        while self.items.len() >= self.entries || self.used + size > self.bytes {
            let Some(oldest) = self.items.iter().enumerate().min_by_key(|(_, i)| i.3).map(|(n, _)| n) else { break };
            self.used -= self.items[oldest].2;
            self.items.remove(oldest);
        }
        self.clock += 1;
        self.items.push((key, value, size, self.clock));
        self.used += size;
    }

    /// Everything let go (memory pressure; a new document).
    pub fn clear(&mut self) {
        self.items.clear();
        self.used = 0;
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn bytes(&self) -> usize {
        self.used
    }
}

/// Deaths of one document's renderers: after `DEATHS_MAX` (in all, not
/// in a row - a renderer that fails every other page is stopped too),
/// nothing more is asked.
pub const DEATHS_MAX: u32 = 3;

/// The union of `spans` (half-open `(start, end)`), sorted: as few
/// spans as cover the same. Sorts `spans` in place.
pub fn union(spans: &mut [(i32, i32)]) -> Vec<(i32, i32)> {
    spans.sort_unstable();
    let mut out: Vec<(i32, i32)> = Vec::new();
    for &(a, b) in spans.iter().filter(|s| s.0 < s.1) {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// What of `a` is not in `b` (both unions, as `union` makes them).
pub fn minus(a: &[(i32, i32)], b: &[(i32, i32)]) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    let mut j = 0;
    for &(mut x, end) in a {
        while j < b.len() && b[j].1 <= x {
            j += 1;
        }
        let mut k = j;
        while x < end {
            match b.get(k) {
                Some(&(s, e)) if s < end => {
                    if s > x {
                        out.push((x, s));
                    }
                    x = x.max(e);
                    k += 1;
                }
                _ => {
                    out.push((x, end));
                    x = end;
                }
            }
        }
    }
    out
}

/// The pages to draw, in order: the one shown, then the next, then the
/// one before (read ahead while the reader reads).
pub fn ahead(page: u32, pages: u32) -> Vec<u32> {
    let mut out = alloc::vec![page];
    if page + 1 < pages {
        out.push(page + 1);
    }
    if page > 0 {
        out.push(page - 1);
    }
    out
}

/// A coarse map of a page's colours, for the boot test's pixel checks:
/// `cells` x `cells`, each the class of its pixels' average - w (white),
/// k (dark), r, g, b (red, green, blue), o (other).
pub fn colour_map(rgba: &[u8], width: u32, height: u32, cells: u32) -> Vec<String> {
    let mut rows = Vec::new();
    for cy in 0..cells {
        let mut row = String::new();
        for cx in 0..cells {
            let (x0, x1) = (cx * width / cells, ((cx + 1) * width / cells).max(cx * width / cells + 1));
            let (y0, y1) = (cy * height / cells, ((cy + 1) * height / cells).max(cy * height / cells + 1));
            let (mut r, mut g, mut b, mut n) = (0u64, 0u64, 0u64, 0u64);
            for y in y0..y1.min(height) {
                for x in x0..x1.min(width) {
                    let i = (y as usize * width as usize + x as usize) * 4;
                    if let Some(p) = rgba.get(i..i + 3) {
                        r += u64::from(p[0]);
                        g += u64::from(p[1]);
                        b += u64::from(p[2]);
                        n += 1;
                    }
                }
            }
            let n = n.max(1);
            row.push(classify([(r / n) as u8, (g / n) as u8, (b / n) as u8]));
        }
        rows.push(row);
    }
    rows
}

pub fn classify([r, g, b]: [u8; 3]) -> char {
    let (r, g, b) = (i32::from(r), i32::from(g), i32::from(b));
    if r > 200 && g > 200 && b > 200 {
        'w'
    } else if r < 90 && g < 90 && b < 90 {
        'k'
    } else if r > 150 && g < 110 && b < 110 {
        'r'
    } else if g > 110 && r < 110 && b < 110 {
        'g'
    } else if b > 150 && r < 110 && g < 110 {
        'b'
    } else {
        'o'
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_are_joined_and_taken_away() {
        let u = union(&mut [(5, 9), (0, 2), (1, 3), (8, 12), (20, 20), (14, 15)]);
        assert_eq!(u, [(0, 3), (5, 12), (14, 15)]);
        assert_eq!(minus(&u, &[(2, 6), (10, 11)]), [(0, 2), (6, 10), (11, 12), (14, 15)]);
        assert_eq!(minus(&u, &[]), u);
        assert!(minus(&u, &[(-5, 100)]).is_empty());
        assert!(minus(&[(0, 10)], &[(0, 10)]).is_empty());
    }

    #[test]
    fn canvases_fit_and_are_bounded() {
        let letter = (612.0, 792.0);
        assert_eq!(canvas_size(letter, Zoom::FitWidth, (800, 600), 1), (800, 1035));
        assert_eq!(canvas_size(letter, Zoom::FitWidth, (800, 600), 2), (1600, 2070));
        let (w, h) = canvas_size(letter, Zoom::FitPage, (800, 600), 1);
        assert_eq!(h, 600);
        assert!(w < 800);
        assert_eq!(canvas_size(letter, Zoom::Percent(100), (800, 600), 1), (816, 1056));
        // A page 1:10000 tall at fit width: bounded, a side and in all.
        let (w, h) = canvas_size((1.0, 14_400.0), Zoom::FitWidth, (800, 600), 2);
        assert!(w <= SIDE_MAX && h <= SIDE_MAX && u64::from(w) * u64::from(h) <= CANVAS_PIXELS);
        let (w, h) = canvas_size((14_400.0, 14_400.0), Zoom::Percent(400), (800, 600), 4);
        assert!(u64::from(w) * u64::from(h) <= CANVAS_PIXELS);
        assert_eq!(canvas_size((f32::NAN, 0.0), Zoom::FitWidth, (0, 0), 0).0 >= 1, true);
        assert_eq!(percent_of(816, 612.0, 1), 100);
    }

    #[test]
    fn zoom_steps() {
        assert_eq!(step(100, true), 110);
        assert_eq!(step(100, false), 90);
        assert_eq!(step(104, false), 100);
        assert_eq!(step(400, true), 400);
        assert_eq!(step(25, false), 25);
        assert_eq!(step(10, true), 25);
    }

    #[test]
    fn moving_through_pages() {
        let mut p = Place::new(3);
        let (canvas, view) = ((800, 1000), (800, 600));
        assert_eq!(p.down(300, canvas, view), Moved::Scrolled);
        assert_eq!(p.y, 300);
        assert_eq!(p.down(300, canvas, view), Moved::Scrolled);
        assert_eq!(p.y, 400, "the bottom");
        assert_eq!(p.down(300, canvas, view), Moved::Page);
        assert_eq!((p.page, p.y), (1, 0));
        assert_eq!(p.up(10), Moved::Page);
        assert_eq!((p.page, p.y), (0, u32::MAX));
        p.clamp(canvas, view);
        assert_eq!(p.y, 400);
        assert_eq!(p.go(99), Moved::Page);
        assert_eq!(p.page, 2);
        assert_eq!(p.down(10, (800, 500), view), Moved::No, "the last page's end");
        assert_eq!(p.go(0), Moved::Page);
        assert_eq!(p.up(10), Moved::No);
        assert_eq!(p.across(50, (1000, 500), view), Moved::Scrolled);
        assert_eq!(p.across(-500, (1000, 500), view), Moved::Scrolled);
        assert_eq!(p.x, 0);
        assert_eq!(page_typed(" 2 ", 3), Some(1));
        assert_eq!(page_typed("0", 3), None);
        assert_eq!(page_typed("4", 3), None);
        assert_eq!(page_typed("x", 3), None);
        assert_eq!(ahead(0, 3), [0, 1]);
        assert_eq!(ahead(1, 3), [1, 2, 0]);
    }

    fn chars(s: &str) -> Vec<TextChar> {
        s.chars().map(|c| TextChar { c, x0: 0.0, y0: 0.0, x1: 0.0, y1: 0.0 }).collect()
    }

    #[test]
    fn search() {
        let t = chars("Hello THE  taaj\nthe end");
        assert_eq!(find(&t, "the"), [(6, 3), (16, 3)]);
        assert_eq!(find(&t, "the taaj"), [(6, 9)], "a space matches two");
        assert_eq!(find(&t, "taaj the"), [(11, 8)], "and a line end");
        assert_eq!(find(&t, "  "), []);
        assert_eq!(find(&t, "zzz"), []);
        assert_eq!(find(&chars("ÉCOLE école"), "école"), [(0, 5), (6, 5)]);
        assert_eq!(plain(&t).len(), 23);
    }

    #[test]
    fn the_cache_is_bounded() {
        let mut c: Cache<u32> = Cache::new(2, 100);
        let k = |page| Key { page, width: 1, height: 1 };
        c.put(k(0), 0, 40);
        c.put(k(1), 1, 40);
        assert_eq!(c.get(k(0)), Some(&0));
        c.put(k(2), 2, 40);
        assert!(c.contains(k(0)) && !c.contains(k(1)), "the least used let go");
        c.put(k(3), 3, 90);
        assert_eq!(c.len(), 1);
        assert!(c.bytes() <= 100);
        c.put(k(4), 4, 101);
        assert!(!c.contains(k(4)), "too big to keep");
        c.clear();
        assert!(c.is_empty() && c.bytes() == 0);
    }

    #[test]
    fn colour_maps() {
        let mut px = alloc::vec![255u8; 4 * 4 * 4];
        for i in 0..2 {
            px[i * 4..i * 4 + 4].copy_from_slice(&[255, 0, 0, 255]);
            px[(4 + i) * 4..(4 + i) * 4 + 4].copy_from_slice(&[255, 0, 0, 255]);
        }
        assert_eq!(colour_map(&px, 4, 4, 2), ["rw", "ww"]);
        assert_eq!(classify([0, 0, 0]), 'k');
        assert_eq!(classify([0, 0, 255]), 'b');
        assert_eq!(classify([0, 160, 0]), 'g');
    }
}
