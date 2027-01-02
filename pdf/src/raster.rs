//! Drawing into pixels: paths filled with anti-aliasing (non-zero and
//! even-odd), strokes made into fills, pictures drawn through a matrix.
//!
//! The canvas is RGBA, 8 bits a channel, rows top to bottom - the bytes
//! of the memory object pdfview made; every write is inside it (each
//! span and pixel clamped to the canvas and the clip).
//!
//! Filling: each pixel row is sampled at `SUB` heights; at each, the
//! edges crossing it are found (an active list, the edges sorted by
//! their top), sorted by x, and the runs inside the path by the fill
//! rule are added to the row's coverage exactly in x. So coverage is
//! exact across and `SUB` steps down.

use alloc::vec::Vec;

use crate::math::{ceil, floor, sqrt, Matrix};

/// Samples down each pixel row.
const SUB: usize = 5;

/// A point, in device pixels (y down).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

/// A path in user space: subpaths of lines and cubic curves.
#[derive(Clone, Debug, PartialEq)]
pub enum Segment {
    Move(f32, f32),
    Line(f32, f32),
    Curve(f32, f32, f32, f32, f32, f32),
    Close,
}

/// A rectangle in device pixels: x0 <= x1, y0 <= y1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    pub fn intersect(&self, other: &Rect) -> Rect {
        let r = Rect { x0: self.x0.max(other.x0), y0: self.y0.max(other.y0), x1: self.x1.min(other.x1), y1: self.y1.min(other.y1) };
        if r.x1 < r.x0 || r.y1 < r.y0 {
            Rect { x0: r.x0, y0: r.y0, x1: r.x0, y1: r.y0 }
        } else {
            r
        }
    }

    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
}

/// A line of a flattened path, top to bottom, with its direction.
#[derive(Clone, Copy, Debug)]
struct Edge {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    dir: i8,
}

/// The most edges one fill may have: a path flattened past this is
/// drawn as far as it got (the budget has counted its work anyway).
pub const EDGES_MAX: usize = 2_000_000;

/// Flattened polygons: each a list of device points, closed.
pub type Polygons = Vec<Vec<Point>>;

/// `path` through `m` into device-space polygons, curves cut into lines
/// no further than a quarter pixel from the curve.
pub fn flatten(path: &[Segment], m: &Matrix) -> Polygons {
    let mut out: Polygons = Vec::new();
    let mut current: Vec<Point> = Vec::new();
    let mut points = 0usize;
    let p = |x: f32, y: f32| {
        let (x, y) = m.apply(x, y);
        Point { x, y }
    };
    let (mut cx, mut cy) = (0.0f32, 0.0f32);
    for segment in path {
        if points > EDGES_MAX {
            break;
        }
        match *segment {
            Segment::Move(x, y) => {
                if current.len() > 1 {
                    out.push(core::mem::take(&mut current));
                }
                current.clear();
                current.push(p(x, y));
                (cx, cy) = (x, y);
            }
            Segment::Line(x, y) => {
                if current.is_empty() {
                    current.push(p(cx, cy));
                }
                current.push(p(x, y));
                points += 1;
                (cx, cy) = (x, y);
            }
            Segment::Curve(x1, y1, x2, y2, x3, y3) => {
                if current.is_empty() {
                    current.push(p(cx, cy));
                }
                let (a, b, c, d) = (p(cx, cy), p(x1, y1), p(x2, y2), p(x3, y3));
                // Steps: from the control polygon's length in pixels.
                let length = dist(a, b) + dist(b, c) + dist(c, d);
                let steps = if length.is_finite() { (sqrt(length * 2.0) as usize).clamp(1, 100) } else { 1 };
                for i in 1..=steps {
                    let t = i as f32 / steps as f32;
                    let u = 1.0 - t;
                    let (w0, w1, w2, w3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
                    current.push(Point { x: w0 * a.x + w1 * b.x + w2 * c.x + w3 * d.x, y: w0 * a.y + w1 * b.y + w2 * c.y + w3 * d.y });
                }
                points += steps;
                (cx, cy) = (x3, y3);
            }
            Segment::Close => {
                if current.len() > 1 {
                    let first = current[0];
                    out.push(core::mem::take(&mut current));
                    current.push(first);
                    let (x, y) = m.inverse().map(|i| i.apply(first.x, first.y)).unwrap_or((cx, cy));
                    (cx, cy) = (x, y);
                }
            }
        }
    }
    if current.len() > 1 {
        out.push(current);
    }
    out
}

fn dist(a: Point, b: Point) -> f32 {
    let (dx, dy) = (a.x - b.x, a.y - b.y);
    sqrt(dx * dx + dy * dy)
}

/// The box round `polygons`, or None for none.
pub fn bounds(polygons: &Polygons) -> Option<Rect> {
    let mut r: Option<Rect> = None;
    for p in polygons.iter().flatten() {
        if !p.x.is_finite() || !p.y.is_finite() {
            continue;
        }
        r = Some(match r {
            None => Rect { x0: p.x, y0: p.y, x1: p.x, y1: p.y },
            Some(r) => Rect { x0: r.x0.min(p.x), y0: r.y0.min(p.y), x1: r.x1.max(p.x), y1: r.y1.max(p.y) },
        });
    }
    r
}

/// How a stroke's ends and corners are drawn.
#[derive(Clone, Copy, Debug)]
pub struct StrokeStyle {
    pub width: f32,
    /// 0 butt, 1 round, 2 square.
    pub cap: u8,
}

/// The most points one stroke is made from: each becomes up to three
/// small polygons (a quad, two corner wedges), so a stroke is bounded
/// tighter than a fill (EDGES_MAX) - 200,000 is ~35 MB of polygons.
pub const STROKE_POINTS: usize = 200_000;

/// A stroke of `path` (user space, through `m`) as polygons to fill
/// with the non-zero rule: a quadrilateral a segment, a wedge a corner
/// (bevel joins), and the caps - each counter-clockwise, so together
/// they are their union. Made in user space, so a stretched matrix
/// stretches the line as PDF says; at least about a pixel wide.
pub fn stroke(path: &[Segment], m: &Matrix, style: StrokeStyle) -> Polygons {
    let scale = m.scale().max(1e-6);
    let half = (style.width.max(0.0) * 0.5).max(0.5 / scale);
    // The path flattened in user space: flatten through the identity,
    // with the tolerance of the device's scale.
    let user = Matrix([scale, 0.0, 0.0, scale, 0.0, 0.0]);
    let back = Matrix([1.0 / scale, 0.0, 0.0, 1.0 / scale, 0.0, 0.0]);
    // The subpaths, each with whether it was closed: cut at each Move
    // and each Close (after a Close, a new one starts where it began).
    let mut pieces: Vec<(Vec<Segment>, bool)> = Vec::new();
    let mut current: Vec<Segment> = Vec::new();
    let (mut sx, mut sy) = (0.0f32, 0.0f32);
    for segment in path {
        match *segment {
            Segment::Move(x, y) => {
                if current.len() > 1 {
                    pieces.push((core::mem::take(&mut current), false));
                }
                current.clear();
                current.push(Segment::Move(x, y));
                (sx, sy) = (x, y);
            }
            Segment::Close => {
                if current.len() > 1 {
                    pieces.push((core::mem::take(&mut current), true));
                }
                current.clear();
                current.push(Segment::Move(sx, sy));
            }
            ref other => {
                if current.is_empty() {
                    current.push(Segment::Move(sx, sy));
                }
                current.push(other.clone());
            }
        }
    }
    if current.len() > 1 {
        pieces.push((current, false));
    }
    // Each flattened (in user space, at the device's tolerance), a
    // closed one back to its start; all of them at most STROKE_POINTS.
    let mut total = 0usize;
    let mut lines: Vec<(Vec<Point>, bool)> = Vec::new();
    for (piece, closed) in &pieces {
        let Some(mut line) = flatten(piece, &user).into_iter().next() else { continue };
        if *closed && line.first().map(|p| (p.x, p.y)) != line.last().map(|p| (p.x, p.y)) {
            line.push(line[0]);
        }
        total += line.len();
        if total > STROKE_POINTS {
            break;
        }
        lines.push((line, *closed));
    }
    let mut out: Polygons = Vec::new();
    let to_device = back.then(m);
    let push = |poly: [(f32, f32); 4], n: usize, out: &mut Polygons| {
        let mut pts: Vec<Point> = poly[..n].iter().map(|&(x, y)| {
            let (x, y) = to_device.apply(x, y);
            Point { x, y }
        }).collect();
        // Counter-clockwise (positive area) each, so they add up.
        let area: f32 = (0..pts.len()).map(|i| {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            a.x * b.y - b.x * a.y
        }).sum();
        if area < 0.0 {
            pts.reverse();
        }
        out.push(pts);
    };
    let h = half * scale;
    for (line, is_closed) in &lines {
        let is_closed = *is_closed;
        let pts: Vec<(f32, f32)> = line.iter().map(|p| (p.x, p.y)).collect();
        let normal = |a: (f32, f32), b: (f32, f32)| -> Option<(f32, f32)> {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let l = sqrt(dx * dx + dy * dy);
            (l > 1e-6).then(|| (-dy / l * h, dx / l * h))
        };
        let segments = pts.len().saturating_sub(1);
        if segments == 0 {
            continue;
        }
        let mut any = false;
        for i in 0..segments {
            let (a, b) = (pts[i], pts[i + 1]);
            let Some((nx, ny)) = normal(a, b) else { continue };
            any = true;
            push([(a.0 + nx, a.1 + ny), (b.0 + nx, b.1 + ny), (b.0 - nx, b.1 - ny), (a.0 - nx, a.1 - ny)], 4, &mut out);
            // The corner to the next segment: a bevel on both sides.
            let next = if i + 1 < segments { Some(pts[i + 2]) } else if is_closed && pts.len() > 2 { Some(pts[1]) } else { None };
            if let Some(c) = next {
                if let Some((mx, my)) = normal(b, c) {
                    push([(b.0, b.1), (b.0 + nx, b.1 + ny), (b.0 + mx, b.1 + my), (b.0, b.1)], 3, &mut out);
                    push([(b.0, b.1), (b.0 - nx, b.1 - ny), (b.0 - mx, b.1 - my), (b.0, b.1)], 3, &mut out);
                }
            }
        }
        // A zero-length subpath: a dot, for round and square caps.
        if !any {
            if style.cap != 0 {
                let a = pts[0];
                push([(a.0 - h, a.1 - h), (a.0 + h, a.1 - h), (a.0 + h, a.1 + h), (a.0 - h, a.1 + h)], 4, &mut out);
            }
            continue;
        }
        if is_closed || style.cap == 0 {
            continue;
        }
        // Caps: square (and round, drawn as an octagon's half).
        for (p, q) in [(pts[0], pts[1]), (pts[pts.len() - 1], pts[pts.len() - 2])] {
            let Some((nx, ny)) = normal(q, p) else { continue };
            let (tx, ty) = (ny, -nx); // along the line, outwards... rotated normal
            let (ox, oy) = (-tx, -ty);
            if style.cap == 2 {
                push([(p.0 + nx, p.1 + ny), (p.0 + nx + ox, p.1 + ny + oy), (p.0 - nx + ox, p.1 - ny + oy), (p.0 - nx, p.1 - ny)], 4, &mut out);
            } else {
                let k = 0.7071;
                push([(p.0 + nx, p.1 + ny), (p.0 + k * (nx + ox), p.1 + k * (ny + oy)), (p.0 + ox, p.1 + oy), (p.0, p.1)], 4, &mut out);
                push([(p.0 - nx, p.1 - ny), (p.0 + k * (ox - nx), p.1 + k * (oy - ny)), (p.0 + ox, p.1 + oy), (p.0, p.1)], 4, &mut out);
            }
        }
    }
    out
}

/// An RGBA canvas over bytes someone else owns.
pub struct Canvas<'a> {
    pub width: u32,
    pub height: u32,
    pub pixels: &'a mut [u8],
    /// Rows' coverage, kept between fills.
    cover: Vec<f32>,
}

impl<'a> Canvas<'a> {
    /// None unless `pixels` holds exactly width x height x 4 bytes.
    pub fn new(width: u32, height: u32, pixels: &'a mut [u8]) -> Option<Canvas<'a>> {
        let need = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
        (width > 0 && height > 0 && pixels.len() >= need).then_some(Canvas { width, height, pixels, cover: Vec::new() })
    }

    pub fn bounds(&self) -> Rect {
        Rect { x0: 0.0, y0: 0.0, x1: self.width as f32, y1: self.height as f32 }
    }

    pub fn clear(&mut self, rgb: [u8; 3]) {
        let n = self.width as usize * self.height as usize;
        for px in self.pixels[..n * 4].chunks_exact_mut(4) {
            px.copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [self.pixels[i], self.pixels[i + 1], self.pixels[i + 2], self.pixels[i + 3]]
    }

    fn blend(&mut self, x: usize, y: usize, rgb: [u8; 3], alpha: f32) {
        if alpha <= 0.0 {
            return;
        }
        let i = (y * self.width as usize + x) * 4;
        let Some(px) = self.pixels.get_mut(i..i + 4) else { return };
        if alpha >= 0.999 {
            px[..3].copy_from_slice(&rgb);
        } else {
            for c in 0..3 {
                let v = f32::from(px[c]) + (f32::from(rgb[c]) - f32::from(px[c])) * alpha;
                px[c] = (v + 0.5).clamp(0.0, 255.0) as u8;
            }
        }
        px[3] = 255;
    }

    /// Fills `polygons` (device pixels) in `rgb` at `alpha`, within
    /// `clip`. Returns the work done (pixel rows times edges, roughly),
    /// for the caller's budget.
    pub fn fill(&mut self, polygons: &Polygons, even_odd: bool, rgb: [u8; 3], alpha: f32, clip: &Rect) -> u64 {
        self.fill_within(polygons, even_odd, rgb, alpha, clip, u64::MAX)
    }

    /// `fill`, stopping once its work passes `limit` (what the caller's
    /// budget has left: pdf-1's review found one fill of 2,000,000 edges
    /// over 8192 rows could do ~10^11 steps before being charged). What
    /// was filled so far stays; the work returned is then over `limit`.
    pub fn fill_within(&mut self, polygons: &Polygons, even_odd: bool, rgb: [u8; 3], alpha: f32, clip: &Rect, limit: u64) -> u64 {
        let clip = clip.intersect(&self.bounds());
        let Some(b) = bounds(polygons) else { return 0 };
        let area = b.intersect(&clip);
        if area.is_empty() {
            return 0;
        }
        let mut edges: Vec<Edge> = Vec::new();
        for poly in polygons {
            let n = poly.len();
            for i in 0..n {
                let (a, c) = (poly[i], poly[(i + 1) % n]);
                if !(a.x.is_finite() && a.y.is_finite() && c.x.is_finite() && c.y.is_finite()) || a.y == c.y {
                    continue;
                }
                if edges.len() >= EDGES_MAX {
                    break;
                }
                edges.push(if a.y < c.y { Edge { x0: a.x, y0: a.y, x1: c.x, y1: c.y, dir: 1 } } else { Edge { x0: c.x, y0: c.y, x1: a.x, y1: a.y, dir: -1 } });
            }
        }
        if edges.is_empty() {
            return 0;
        }
        edges.sort_unstable_by(|a, b| a.y0.partial_cmp(&b.y0).unwrap_or(core::cmp::Ordering::Equal));
        let row0 = floor(area.y0).max(0.0) as usize;
        let row1 = (ceil(area.y1) as usize).min(self.height as usize);
        let col0 = floor(area.x0).max(0.0) as usize;
        let col1 = (ceil(area.x1) as usize).min(self.width as usize);
        if row0 >= row1 || col0 >= col1 {
            return 0;
        }
        let (clip_x0, clip_x1) = (clip.x0.max(col0 as f32), clip.x1.min(col1 as f32));
        let span = col1 - col0;
        self.cover.clear();
        self.cover.resize(span + 1, 0.0);
        let mut next = 0usize;
        let mut active: Vec<usize> = Vec::new();
        let mut crossings: Vec<(f32, i8)> = Vec::new();
        let mut work = 0u64;
        let w = 1.0 / SUB as f32;
        for row in row0..row1 {
            if work > limit {
                break;
            }
            let mut touched = false;
            for s in 0..SUB {
                let y = row as f32 + (s as f32 + 0.5) * w;
                while next < edges.len() && edges[next].y0 <= y {
                    active.push(next);
                    next += 1;
                }
                active.retain(|&e| edges[e].y1 > y);
                crossings.clear();
                for &e in &active {
                    let e = &edges[e];
                    if e.y0 > y {
                        continue;
                    }
                    let t = (y - e.y0) / (e.y1 - e.y0);
                    crossings.push((e.x0 + (e.x1 - e.x0) * t, e.dir));
                }
                work += active.len() as u64 + 1;
                if crossings.is_empty() {
                    continue;
                }
                crossings.sort_unstable_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(core::cmp::Ordering::Equal));
                let mut winding = 0i32;
                for i in 0..crossings.len() {
                    winding += i32::from(crossings[i].1);
                    let inside = if even_odd { winding & 1 != 0 } else { winding != 0 };
                    if !inside || i + 1 >= crossings.len() {
                        continue;
                    }
                    let (xa, xb) = (crossings[i].0.max(clip_x0), crossings[i + 1].0.min(clip_x1));
                    if xb <= xa {
                        continue;
                    }
                    touched = true;
                    add_span(&mut self.cover, xa - col0 as f32, xb - col0 as f32, w);
                }
            }
            if !touched {
                continue;
            }
            // Every pixel of the span visited: 4 each, so a unit of the
            // caller's budget (256 of this) is 64 pixels (pdf-1's review,
            // round 2: at a 16th, filling the whole canvas again and
            // again ran to the deadline before the budget).
            work += span as u64 * 4;
            for i in 0..span {
                let c = self.cover[i];
                if c > 0.0 {
                    self.blend(col0 + i, row, rgb, alpha * c.min(1.0));
                }
                self.cover[i] = 0.0;
            }
            self.cover[span] = 0.0;
        }
        work
    }

    /// Draws a picture: `pixels` (RGBA, `width` x `height`, rows top to
    /// bottom) on the unit square that `m` takes to device space,
    /// sampled nearest at each device pixel's centre, within `clip`.
    /// `alpha` over the picture's own. Returns the pixels visited.
    pub fn picture(&mut self, width: u32, height: u32, pixels: &[[u8; 4]], m: &Matrix, alpha: f32, clip: &Rect) -> u64 {
        if width == 0 || height == 0 || pixels.len() < width as usize * height as usize {
            return 0;
        }
        let Some(inverse) = m.inverse() else { return 0 };
        let corners = [m.apply(0.0, 0.0), m.apply(1.0, 0.0), m.apply(0.0, 1.0), m.apply(1.0, 1.0)];
        let poly = alloc::vec![corners.iter().map(|&(x, y)| Point { x, y }).collect::<Vec<_>>()];
        let Some(b) = bounds(&poly) else { return 0 };
        let area = b.intersect(clip).intersect(&self.bounds());
        if area.is_empty() {
            return 0;
        }
        let (x0, x1) = (floor(area.x0) as usize, (ceil(area.x1) as usize).min(self.width as usize));
        let (y0, y1) = (floor(area.y0) as usize, (ceil(area.y1) as usize).min(self.height as usize));
        let mut work = 0u64;
        for y in y0..y1 {
            for x in x0..x1 {
                let (u, v) = inverse.apply(x as f32 + 0.5, y as f32 + 0.5);
                if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                    continue;
                }
                let sx = ((u * width as f32) as usize).min(width as usize - 1);
                let sy = (((1.0 - v) * height as f32) as usize).min(height as usize - 1);
                let [r, g, b, a] = pixels[sy * width as usize + sx];
                self.blend(x, y, [r, g, b], alpha * f32::from(a) / 255.0);
            }
            work += (x1 - x0) as u64;
        }
        work
    }
}

/// Adds `w` of coverage over x from `xa` to `xb` (xa < xb, both in
/// 0..cover.len()-1), exactly: the partial pixels at each end their
/// share.
fn add_span(cover: &mut [f32], xa: f32, xb: f32, w: f32) {
    let last = cover.len() - 1;
    let (xa, xb) = (xa.max(0.0), xb.min(last as f32));
    if xb <= xa {
        return;
    }
    let (ia, ib) = (xa as usize, (xb as usize).min(last));
    if ia == ib {
        cover[ia] += (xb - xa) * w;
        return;
    }
    cover[ia] += (ia as f32 + 1.0 - xa) * w;
    for c in &mut cover[ia + 1..ib] {
        *c += w;
    }
    if ib < last {
        cover[ib] += (xb - ib as f32) * w;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas(buf: &mut Vec<u8>, w: u32, h: u32) -> Canvas<'_> {
        buf.resize((w * h * 4) as usize, 0);
        let mut c = Canvas::new(w, h, buf).unwrap();
        c.clear([255, 255, 255]);
        c
    }

    fn rect_path(x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<Segment> {
        alloc::vec![Segment::Move(x0, y0), Segment::Line(x1, y0), Segment::Line(x1, y1), Segment::Line(x0, y1), Segment::Close]
    }

    #[test]
    fn a_rectangle_is_filled_exactly_and_its_edges_are_shared() {
        let mut buf = Vec::new();
        let mut c = canvas(&mut buf, 20, 20);
        let all = c.bounds();
        let polys = flatten(&rect_path(2.0, 3.0, 10.5, 8.0), &Matrix::IDENTITY);
        c.fill(&polys, false, [255, 0, 0], 1.0, &all);
        assert_eq!(c.pixel(5, 5), [255, 0, 0, 255]);
        assert_eq!(c.pixel(1, 5), [255, 255, 255, 255]);
        assert_eq!(c.pixel(5, 8), [255, 255, 255, 255]);
        // Half of pixel 10 is covered: half red.
        let half = c.pixel(10, 5);
        assert!(half[1] > 120 && half[1] < 135, "{half:?}");
    }

    #[test]
    fn even_odd_leaves_a_hole_non_zero_does_not() {
        let mut path = rect_path(0.0, 0.0, 10.0, 10.0);
        path.extend(rect_path(3.0, 3.0, 7.0, 7.0));
        for (even_odd, hole) in [(true, true), (false, false)] {
            let mut buf = Vec::new();
            let mut c = canvas(&mut buf, 10, 10);
            let all = c.bounds();
            c.fill(&flatten(&path, &Matrix::IDENTITY), even_odd, [0, 0, 0], 1.0, &all);
            assert_eq!(c.pixel(5, 5)[0] == 255, hole);
            assert_eq!(c.pixel(1, 1), [0, 0, 0, 255]);
        }
    }

    #[test]
    fn clipping_and_strokes() {
        let mut buf = Vec::new();
        let mut c = canvas(&mut buf, 20, 20);
        let clip = Rect { x0: 0.0, y0: 0.0, x1: 10.0, y1: 20.0 };
        let line = alloc::vec![Segment::Move(2.0, 10.0), Segment::Line(18.0, 10.0)];
        let polys = stroke(&line, &Matrix::IDENTITY, StrokeStyle { width: 4.0, cap: 0 });
        c.fill(&polys, false, [0, 0, 255], 1.0, &clip);
        assert_eq!(c.pixel(5, 10), [0, 0, 255, 255]);
        assert_eq!(c.pixel(5, 9), [0, 0, 255, 255]);
        assert_eq!(c.pixel(15, 10), [255, 255, 255, 255], "clipped");
        assert_eq!(c.pixel(5, 14), [255, 255, 255, 255]);
        // A corner: an L stroked has no hole at its bend.
        let l = alloc::vec![Segment::Move(2.0, 2.0), Segment::Line(2.0, 16.0), Segment::Line(16.0, 16.0)];
        let mut buf = Vec::new();
        let mut c = canvas(&mut buf, 20, 20);
        let all = c.bounds();
        c.fill(&stroke(&l, &Matrix::IDENTITY, StrokeStyle { width: 2.0, cap: 0 }), false, [0, 0, 0], 1.0, &all);
        assert_eq!(c.pixel(2, 16), [0, 0, 0, 255]);
    }

    #[test]
    fn curves_pictures_and_garbage() {
        let mut buf = Vec::new();
        let mut c = canvas(&mut buf, 30, 30);
        let all = c.bounds();
        let circle = alloc::vec![
            Segment::Move(25.0, 15.0),
            Segment::Curve(25.0, 20.5, 20.5, 25.0, 15.0, 25.0),
            Segment::Curve(9.5, 25.0, 5.0, 20.5, 5.0, 15.0),
            Segment::Curve(5.0, 9.5, 9.5, 5.0, 15.0, 5.0),
            Segment::Curve(20.5, 5.0, 25.0, 9.5, 25.0, 15.0),
            Segment::Close,
        ];
        c.fill(&flatten(&circle, &Matrix::IDENTITY), false, [0, 128, 0], 1.0, &all);
        assert_eq!(c.pixel(15, 15), [0, 128, 0, 255]);
        assert_eq!(c.pixel(6, 6), [255, 255, 255, 255]);
        // A 2x2 picture on the square (0,0)-(10,10): its top-left red.
        let px = [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [0, 0, 0, 255]];
        let m = Matrix([10.0, 0.0, 0.0, -10.0, 0.0, 10.0]);
        c.picture(2, 2, &px, &m, 1.0, &all);
        assert_eq!(c.pixel(2, 2), [255, 0, 0, 255]);
        assert_eq!(c.pixel(7, 7), [0, 0, 0, 255]);
        // Not finite, enormous, empty: no panic.
        let bad = alloc::vec![Segment::Move(f32::NAN, 0.0), Segment::Line(1e30, -1e30), Segment::Line(0.0, f32::INFINITY), Segment::Close];
        c.fill(&flatten(&bad, &Matrix::IDENTITY), false, [0, 0, 0], 1.0, &all);
        c.fill(&flatten(&rect_path(-1e9, -1e9, 1e9, 1e9), &Matrix::IDENTITY), true, [1, 2, 3], 0.5, &all);
        c.fill(&Vec::new(), false, [0, 0, 0], 1.0, &all);
        let _ = stroke(&bad, &Matrix::IDENTITY, StrokeStyle { width: f32::NAN, cap: 1 });
    }
}
