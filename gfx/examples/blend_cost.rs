//! What laying a glyph on the screen costs (text-1, K231): a 13 px
//! glyph's coverage (8 x 13, half its pixels partly covered) mixed onto
//! a surface, the old way (`Format::mix`, sRGB values mixed as they are)
//! and the new (`Surface::coverage`: `Format::mix_light`, in linear
//! light). The best of five runs of a million glyphs, on this host.
//!
//!   cargo run --release --example blend_cost

use gfx::{Format, Surface};
use std::time::Instant;

fn main() {
    let format = Format::XRGB8888;
    // A glyph's coverage: an edge of every shade, a middle of full ones.
    let coverage: Vec<u8> = (0..8 * 13).map(|n| [0, 40, 128, 255, 255, 200, 90, 0][n % 8]).collect();
    let mut pixels = vec![0x1e5a3cu32; 64 * 16];
    let rounds = 1_000_000;
    let mut best = [f64::MAX; 2];
    for _ in 0..5 {
        let start = Instant::now();
        for n in 0..rounds {
            let x = (n % 7) as usize;
            for row in 0..13 {
                for col in 0..8 {
                    let p = &mut pixels[row * 64 + x + col];
                    *p = format.mix(*p, 0xf0f0f0, coverage[row * 8 + col]);
                }
            }
        }
        best[0] = best[0].min(start.elapsed().as_secs_f64() * 1e9 / rounds as f64);
        let start = Instant::now();
        for n in 0..rounds {
            let mut surface = Surface::new(&mut pixels, 64, 16, 64).unwrap();
            surface.coverage((n % 7) as i32, 0, 8, &coverage, 0xf0f0f0, &format);
        }
        best[1] = best[1].min(start.elapsed().as_secs_f64() * 1e9 / rounds as f64);
        std::hint::black_box(&pixels);
    }
    println!("mix (before text-1)        {:6.0} ns a glyph", best[0]);
    println!("coverage, mix_light (now)  {:6.0} ns a glyph", best[1]);
}
