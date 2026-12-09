//! gldemo (K230): the software rasteriser (`gl`) drawing a lit,
//! textured cube that turns, into a window. `gldemo` runs until its
//! window is closed; `gldemo FRAMES` draws that many and ends, saying
//! how long a frame took - the numbers in K230's journal entry. All of
//! it on the CPU: the same calls a GL ES 2 program makes, over
//! `gl::Context`; the GPU's path is docs/gl.md.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec;
use core::fmt::Write;

use gfx::{Image, Rect};
use gl::math::Mat4;
use gl::{checkerboard, cube, Context, Cull, Filter, Primitive, Shader, Uniforms};
use gui::protocol::Event;
use taaj::eprintln;
use taaj::window::{Window, MESSAGE};

taaj::program!(main);

const WIDTH: u32 = 320;
const HEIGHT: u32 = 240;
/// Frames between two lines of the log.
const REPORT: u64 = 60;

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = String::new();
        let _ = write!(line, "[gldemo] ");
        let _ = write!(line, $($arg)*);
        line.push('\n');
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

fn main() -> i64 {
    let frames: Option<u64> = taaj::arguments().first().and_then(|n| n.parse().ok());
    let mut window = match Window::open(b"gldemo", WIDTH, HEIGHT) {
        Ok(window) => window,
        Err(error) => {
            eprintln!("gldemo: no window: {}", error.describe());
            return 1;
        }
    };
    let format = window.format();
    let mut context = Context::new(WIDTH, HEIGHT);
    context.cull = Cull::Back;
    let mut texture = checkerboard(32, 4, 0xFFFFFFFF, 0xFFB8B8B8);
    texture.filter = Filter::Linear;
    let vertices = cube();
    let projection = Mat4::perspective(0.9, WIDTH as f32 / HEIGHT as f32, 1.0, 20.0);
    let mut pixels = vec![0u32; (WIDTH * HEIGHT) as usize];
    let mut buffer = [0u8; MESSAGE];
    log!("window {} open, {}x{}: a lit, textured cube, drawn on the CPU", window.id(), WIDTH, HEIGHT);
    let (mut frame, mut spent, mut started) = (0u64, 0u64, taaj::monotonic_ns());
    loop {
        let start = taaj::monotonic_ns();
        let angle = frame as f32 * 0.03;
        let model = Mat4::rotate_y(angle) * Mat4::rotate_x(angle * 0.7);
        let uniforms = Uniforms { matrix: projection * Mat4::translate(0.0, 0.0, -5.0) * model, model, texture: Some(&texture), light: [0.4, 0.7, 1.0], ambient: 0.3, ..Uniforms::default() };
        context.clear([0.06, 0.09, 0.16, 1.0], 1.0);
        context.draw(Shader::Lit, &uniforms, Primitive::Triangles, &vertices, None);
        context.target.copy_to(&mut pixels, WIDTH as usize, |r, g, b| format.pixel(r, g, b));
        let whole = Rect::new(0, 0, WIDTH, HEIGHT);
        if let Some(image) = Image::new(&pixels, WIDTH, HEIGHT, WIDTH as usize) {
            window.surface().copy(&image, whole, 0, 0);
        }
        window.damage(whole);
        spent += taaj::monotonic_ns() - start;
        frame += 1;
        if frame % REPORT == 0 || Some(frame) == frames {
            let n = if frame % REPORT == 0 { REPORT } else { frame % REPORT };
            let wall = taaj::monotonic_ns() - started;
            let stats = context.stats;
            log!(
                "{frame} frames, {WIDTH}x{HEIGHT}: {} us a frame drawn, {} frames a second shown; {} triangles, {} culled, {} pixels written",
                spent / 1000 / n,
                n * 1_000_000_000 / wall.max(1),
                stats.triangles,
                stats.culled,
                stats.written
            );
            (spent, started) = (0, taaj::monotonic_ns());
            context.stats = Default::default();
        }
        if Some(frame) == frames {
            log!("done");
            return 0;
        }
        // The events waiting, then the next frame - a tick at most later.
        while window.event_by(taaj::ticks() + 1) {
            match window.event(&mut buffer) {
                Ok(Event::Close) => {
                    log!("closed");
                    return 0;
                }
                Ok(_) => {}
                Err(_) => {
                    log!("the window server is gone");
                    return 2;
                }
            }
        }
    }
}
