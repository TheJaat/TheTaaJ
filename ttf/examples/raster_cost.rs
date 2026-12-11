//! What drawing glyphs costs (text-1, K231): the 95 printable ASCII
//! characters of DejaVu Sans Mono at 9 to 14 pixels per em, drawn 200
//! times each way; the time a glyph, on this host.
//!
//!   cargo run --release --example raster_cost
//!
//! The way `rasterise` drew before text-1 is `Render::PLAIN` (the same
//! code: ttf's tests check its glyphs did not change).

use std::time::Instant;
use ttf::{rasterise_with, Font, Render};

fn main() {
    let font = Font::parse(ttf::embedded::MONO).unwrap();
    let glyphs: Vec<u16> = (b'!'..=b'~').filter_map(|c| font.glyph(char::from(c))).collect();
    let ways = [
        ("plain (before text-1)", Render::PLAIN),
        ("hinted", Render { darken: false, ..Render::DEFAULT }),
        ("hinted, darkened (the default)", Render::DEFAULT),
        ("and subpixel", Render { subpixel: true, ..Render::DEFAULT }),
    ];
    for (name, render) in ways {
        let mut best = f64::MAX;
        // The best of five: the least disturbed by the rest of the host.
        for _ in 0..5 {
            let start = Instant::now();
            let mut pixels = 0usize;
            for _ in 0..200 {
                for size in 9..=14 {
                    for &glyph in &glyphs {
                        pixels += rasterise_with(&font, glyph, size, render).map_or(0, |g| g.coverage.len());
                    }
                }
            }
            let each = start.elapsed().as_secs_f64() * 1e9 / (200 * 6 * glyphs.len()) as f64;
            std::hint::black_box(pixels);
            best = best.min(each);
        }
        println!("{name:32} {best:7.0} ns a glyph");
    }
}
