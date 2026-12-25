//! Small text, compared (text-1, K231): a line in DejaVu Sans Mono (the
//! desktop's Latin) at 9 to 14
//! pixels per em, laid out as `tests/text/ft-reference.c` lays out
//! FreeType's, and compared with FreeType's drawing of it (light
//! hinting: `tests/text/ft-SIZE.pgm`), and with TheTaaJ's own as it was
//! accepted (`tests/text/ours-SIZE.pgm`, the desktop's `Render::DEFAULT`).
//!
//! FreeType is the measure, not a copy to match: its light hinting moves
//! more than the heights this one puts on pixels. So the test asks that
//! hinting brings TheTaaJ's drawing nearer FreeType's over the six sizes
//! (by a fifth at least), never further at any one, and that the
//! difference left is small. The numbers are printed (`cargo
//! test --test text_quality -- --nocapture`) for the journal.
//!
//! `TEXT_REFERENCE=write cargo test --test text_quality` writes ours-*.pgm
//! again, after a change to the drawing that is meant.

use ttf::{darkening, rasterise_with, Font, Render};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/text");

fn line() -> String {
    let header = std::fs::read_to_string(format!("{DIR}/line.h")).unwrap();
    let start = header.find("#define LINE \"").unwrap() + "#define LINE \"".len();
    let end = header[start..].find('"').unwrap();
    header[start..start + end].to_string()
}

fn mono() -> Font<'static> {
    Font::parse(ttf::embedded::MONO).unwrap()
}

/// The line's coverage, as ft-reference.c makes FreeType's: 20 ems by 2,
/// the baseline 1.5 ems down, the pen from 2, coverages added. For
/// subpixels, each pixel's three averaged.
fn draw(font: &Font, size: u32, render: Render) -> (usize, usize, Vec<u8>) {
    let (width, height, baseline) = (20 * size as usize, 2 * size as usize, (3 * size / 2) as i32);
    let mut image = vec![0u8; width * height];
    let mut pen = 2i32;
    for c in line().chars() {
        let Some(glyph) = font.glyph(c).and_then(|g| rasterise_with(font, g, size, render)) else { continue };
        let across = if glyph.subpixel { 3 } else { 1 };
        for row in 0..glyph.height as i32 {
            for col in 0..glyph.width as i32 {
                let (x, y) = (pen + glyph.left + col, baseline - glyph.top + row);
                if x < 0 || y < 0 || x >= width as i32 || y >= height as i32 {
                    continue;
                }
                let at = (row * glyph.width as i32 + col) as usize * across;
                let value = glyph.coverage[at..at + across].iter().map(|&v| u32::from(v)).sum::<u32>() / across as u32;
                let cell = &mut image[y as usize * width + x as usize];
                *cell = (u32::from(*cell) + value).min(255) as u8;
            }
        }
        pen += glyph.advance as i32;
    }
    (width, height, image)
}

fn read_pgm(name: &str) -> (usize, usize, Vec<u8>) {
    let data = std::fs::read(format!("{DIR}/{name}")).unwrap_or_else(|_| panic!("{name}"));
    let mut fields = Vec::new();
    let mut at = 0;
    while fields.len() < 4 {
        while data[at].is_ascii_whitespace() {
            at += 1;
        }
        let start = at;
        while !data[at].is_ascii_whitespace() {
            at += 1;
        }
        fields.push(String::from_utf8_lossy(&data[start..at]).to_string());
    }
    assert_eq!(fields[0], "P5");
    let (width, height) = (fields[1].parse().unwrap(), fields[2].parse().unwrap());
    (width, height, data[at + 1..].to_vec())
}

fn write_pgm(name: &str, (width, height, pixels): &(usize, usize, Vec<u8>)) {
    let mut data = format!("P5\n{width} {height}\n255\n").into_bytes();
    data.extend_from_slice(pixels);
    std::fs::write(format!("{DIR}/{name}"), data).unwrap();
}

/// The mean difference per pixel, in 255ths.
fn difference(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(&x, &y)| (i32::from(x) - i32::from(y)).unsigned_abs() as f64).sum::<f64>() / a.len() as f64
}

fn ink(image: &[u8]) -> u64 {
    image.iter().map(|&v| u64::from(v)).sum()
}

#[test]
fn nearer_freetype_with_hinting() {
    let font = mono();
    let hinted = Render { darken: false, ..Render::DEFAULT };
    eprintln!("size  plain  hinted  (mean difference from FreeType's light hinting, 255ths a pixel)");
    let (mut sum_before, mut sum_after) = (0.0, 0.0);
    for size in 9..=14 {
        let (w, h, reference) = read_pgm(&format!("ft-{size}.pgm"));
        let plain = draw(&font, size, Render::PLAIN);
        let ours = draw(&font, size, hinted);
        assert_eq!((plain.0, plain.1), (w, h));
        let (before, after) = (difference(&plain.2, &reference), difference(&ours.2, &reference));
        eprintln!("{size:4}  {before:5.2}  {after:6.2}");
        // Nearer, or as near give or take a fifth of a 255th: where the
        // plain drawing's heights are on whole pixels already (DejaVu
        // Sans Mono's x-height is 6.02 pixels at 11), the autohinter's
        // other moves - stems' edges, which this does not move - are
        // what is left between the two.
        assert!(after < before + 0.2, "{size} px: hinting took it further from FreeType ({before:.2} -> {after:.2})");
        assert!(after < 4.0, "{size} px: {after:.2} 255ths a pixel from FreeType");
        (sum_before, sum_after) = (sum_before + before, sum_after + after);
    }
    assert!(sum_after < sum_before * 0.8, "hinting did not bring the six sizes nearer FreeType: {sum_before:.2} -> {sum_after:.2}");
}

#[test]
fn the_x_height_on_a_pixel() {
    // Hinted, a 'z' (flat on top, unlike an 'x') has a row of full pixels
    // at its top: its top is on a pixel's edge - where FreeType puts it
    // (its x-height rounded up from three eighths: 5, 6, 6, 7, 7, 8 for
    // DejaVu Sans Mono at 9 to 14, as ft-reference.c's FreeType draws).
    let font = mono();
    let z = font.glyph('z').unwrap();
    for (size, freetype) in (9..=14).zip([5, 6, 6, 7, 7, 8]) {
        let glyph = rasterise_with(&font, z, size, Render { darken: false, ..Render::DEFAULT }).unwrap();
        let top_row = &glyph.coverage[..glyph.width as usize];
        // Its top bar is thinner than a pixel at these sizes (0.6 of one
        // at 9): firm, not the near-empty row an edge just above a
        // pixel's leaves ([0, 3, 3, 3, 2] before the blue zones).
        assert!(top_row.iter().filter(|&&c| c > 120).count() >= 2, "{size} px: 'z' starts with a soft row: {top_row:?}");
        assert_eq!(glyph.top, freetype, "{size} px");
    }
}

#[test]
fn darker_when_small() {
    let font = mono();
    for size in 9..=24 {
        let light = ink(&draw(&font, size, Render { darken: false, ..Render::DEFAULT }).2);
        let dark = ink(&draw(&font, size, Render::DEFAULT).2);
        if darkening(size) > 0.0 {
            assert!(dark > light, "{size} px: no darker");
            // Three tenths of a pixel at most on every stroke: not bold
            // (a bold's adds half again).
            assert!(dark < light + light * 3 / 10, "{size} px: {light} -> {dark}, too dark");
        } else {
            assert_eq!(dark, light, "{size} px: darkened past 18");
        }
    }
}

#[test]
fn subpixels() {
    let font = mono();
    let lcd = Render { subpixel: true, ..Render::DEFAULT };
    let a = font.glyph('a').unwrap();
    let glyph = rasterise_with(&font, a, 12, lcd).unwrap();
    assert!(glyph.subpixel);
    assert_eq!(glyph.coverage.len(), 3 * (glyph.width * glyph.height) as usize);
    // Not grey: some pixel's three differ (an edge, coloured by its side).
    assert!(glyph.coverage.chunks(3).any(|p| p[0] != p[2]));
    // The same ink as grey drawing, within a tenth (the filter's sum is one).
    for size in 9..=14 {
        let grey = ink(&draw(&font, size, Render::DEFAULT).2) as f64;
        let lcd = ink(&draw(&font, size, lcd).2) as f64;
        assert!((lcd / grey - 1.0).abs() < 0.1, "{size} px: {grey} grey, {lcd} subpixel");
    }
}

#[test]
fn bgr_subpixels_are_rgbs_mirrored_in_each_pixel() {
    // A BGR screen (m8-small-1): each pixel's red and blue swapped, green
    // and the shape as they were; and nothing changes without subpixels.
    let font = mono();
    let rgb = Render { subpixel: true, ..Render::DEFAULT };
    let bgr = Render { bgr: true, ..rgb };
    for c in ['a', 'W', 'l', '/', 'é'] {
        let g = font.glyph(c).unwrap();
        let (a, b) = (rasterise_with(&font, g, 12, rgb).unwrap(), rasterise_with(&font, g, 12, bgr).unwrap());
        assert_eq!((a.width, a.height, a.left, a.top, a.advance, b.subpixel), (b.width, b.height, b.left, b.top, b.advance, true));
        for (p, q) in a.coverage.chunks(3).zip(b.coverage.chunks(3)) {
            assert_eq!([p[2], p[1], p[0]], [q[0], q[1], q[2]], "{c}");
        }
        assert!(a.coverage != b.coverage, "{c}: an edge is coloured by its side");
        // RGB's red stripe is the pixel's left: at a row's first inked
        // pixel (a left edge, ink growing rightwards) red has the least.
        for row in a.coverage.chunks(3 * a.width as usize) {
            if let Some(p) = row.chunks(3).find(|p| p.iter().any(|&v| v > 0)) {
                assert!(p[0] <= p[2], "{c}: a left edge {p:?}");
            }
        }
        let grey = Render { bgr: true, ..Render::DEFAULT };
        assert_eq!(rasterise_with(&font, g, 12, grey), rasterise_with(&font, g, 12, Render::DEFAULT), "{c}");
    }
}

#[test]
fn as_accepted() {
    let font = mono();
    let write = std::env::var("TEXT_REFERENCE").as_deref() == Ok("write");
    for size in 9..=14 {
        let ours = draw(&font, size, Render::DEFAULT);
        let name = format!("ours-{size}.pgm");
        if write {
            write_pgm(&name, &ours);
            continue;
        }
        let accepted = read_pgm(&name);
        assert!(accepted == ours, "{size} px: drawn differently from {name} (TEXT_REFERENCE=write if meant)");
    }
}
