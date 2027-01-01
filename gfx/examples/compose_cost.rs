//! What composing a whole screen costs on the CPU, by size
//! (k229-measure-1, K229's step 2): the drawing operations the display's
//! `Server::compose` and `Screen::present` are made of, timed on this
//! host without a boot - so that a change to `gfx` (SIMD, bands on
//! several CPUs) can be compared before and after in seconds.
//!
//! Each size gets, into a back buffer of that size:
//!   - `fill` of the whole screen (the desk's gradient is a fill a row);
//!   - `copy` of a whole-screen solid window;
//!   - `blend` of a whole-screen window at 199 of 255 (desktop-17), the
//!     worst a translucent window can cost;
//!   - a modelled frame: the desk filled, a window of two thirds of the
//!     screen copied, one of half the screen blended at 199 over it, one
//!     of a sixth copied - then the back buffer copied to a framebuffer
//!     (`present` at scale 1);
//!   - and `copy_scaled_at` twice (present on a doubled screen: a desktop
//!     of half the size shown on this one, as 2560x1440 and up are).
//!
//! The least, the median and the 99th percentile of 101 runs each.
//! The boot's numbers (`display bench compose`, compose-bench.sh) are
//! the real ones; these are the same operations, without the kernel,
//! the frames, the shadows, the text and the arrow.
//!
//!   cargo run --release --example compose_cost

use gfx::{Format, Image, Rect, Surface};
use std::time::Instant;

const RUNS: usize = 101;

/// (least, median, p99) in microseconds of `RUNS` timed runs of `f`.
fn time(mut f: impl FnMut()) -> (f64, f64, f64) {
    f();
    let mut took: Vec<f64> = (0..RUNS)
        .map(|_| {
            let start = Instant::now();
            f();
            start.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    took.sort_by(|a, b| a.partial_cmp(b).unwrap());
    (took[0], took[RUNS / 2], took[RUNS * 99 / 100])
}

fn show(size: (u32, u32), what: &str, (least, median, p99): (f64, f64, f64)) {
    println!("{:>9} | {what:<44} | {least:>8.0} | {median:>8.0} | {p99:>8.0}", format!("{}x{}", size.0, size.1));
}

fn main() {
    let format = Format::XRGB8888;
    println!("     size | what                                         | least us | median us |  p99 us");
    for (width, height) in [(1024u32, 768u32), (1920, 1080), (2560, 1440), (3840, 2160)] {
        let n = width as usize * height as usize;
        let size = (width, height);
        let full = Rect::new(0, 0, width, height);
        let mut back = vec![0x203040u32; n];
        let mut screen = vec![0u32; n];
        // A window's pixels: not one colour, so nothing can be skipped.
        let window: Vec<u32> = (0..n as u32).map(|i| i.wrapping_mul(2654435761) & 0xFFFFFF).collect();
        let image = Image::new(&window, width, height, width as usize).unwrap();

        show(size, "fill the whole screen", time(|| Surface::new(&mut back, width, height, width as usize).unwrap().fill(full, 0x102030)));
        show(size, "copy a whole-screen window", time(|| Surface::new(&mut back, width, height, width as usize).unwrap().copy(&image, full, 0, 0)));
        show(size, "blend a whole-screen window at 199", time(|| Surface::new(&mut back, width, height, width as usize).unwrap().blend(&image, full, 0, 0, 199, &format)));
        let big = Rect::new(0, 0, width * 2 / 3, height * 2 / 3);
        let half = Rect::new(0, 0, width / 2, height / 2);
        let small = Rect::new(0, 0, width / 3, height / 2);
        show(
            size,
            "frame: desk, 3 windows (1 blended), present",
            time(|| {
                let mut surface = Surface::new(&mut back, width, height, width as usize).unwrap();
                surface.fill(full, 0x102030);
                surface.copy(&image, big, 20, 40);
                surface.blend(&image, half, (width / 3) as i32, (height / 3) as i32, 199, &format);
                surface.copy(&image, small, (width / 2) as i32, 60);
                let back = Image::new(&back, width, height, width as usize).unwrap();
                Surface::new(&mut screen, width, height, width as usize).unwrap().copy(&back, full, 0, 0);
            }),
        );
        let (w2, h2) = (width / 2, height / 2);
        let desk = Image::new(&window[..w2 as usize * h2 as usize], w2, h2, w2 as usize).unwrap();
        show(
            size,
            &format!("present a {w2}x{h2} desktop doubled"),
            time(|| Surface::new(&mut screen, width, height, width as usize).unwrap().copy_scaled_at(&desk, desk.bounds(), 2, 0, 0)),
        );
    }
}
