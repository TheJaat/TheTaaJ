//! gldemo (K230): the software rasteriser (`gl`) drawing into a window.
//! `gldemo` is a lit, textured cube that turns, over `gl::Context`'s
//! fixed shaders; `gldemo scene` (gl-2) is `gl::scene`: a floor, three
//! cubes lit per pixel, a cut-out grate and a glass cube, drawn only
//! through GL ES 2's API (`gl::es2`) with a program of its own. Each
//! runs until its window is closed, or `gldemo [scene] FRAMES` draws
//! that many and ends, saying how long a frame took - the numbers in
//! K230's journal entries. All of it on the CPU; the GPU's path is
//! docs/gl.md. One program for both, not two: the second would carry
//! the same `gl` again on every disk (APP_PROGRAMS).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec;
use core::fmt::Write;

use gfx::{Image, Rect};
use gl::math::Mat4;
use gl::scene::Scene;
use gl::{checkerboard, cube, Context, Cull, Filter, Primitive, Shader, Uniforms, Vertex};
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

/// The cube of gl-1, drawn by `Context::draw`.
struct Cube {
    context: Context,
    texture: gl::Texture,
    vertices: alloc::vec::Vec<Vertex>,
    projection: Mat4,
}

impl Cube {
    fn new() -> Cube {
        let mut context = Context::new(WIDTH, HEIGHT);
        context.cull = Cull::Back;
        let mut texture = checkerboard(32, 4, 0xFFFFFFFF, 0xFFB8B8B8);
        texture.filter = Filter::Linear;
        Cube { context, texture, vertices: cube(), projection: Mat4::perspective(0.9, WIDTH as f32 / HEIGHT as f32, 1.0, 20.0) }
    }

    fn frame(&mut self, frame: u64) {
        let angle = frame as f32 * 0.03;
        let model = Mat4::rotate_y(angle) * Mat4::rotate_x(angle * 0.7);
        let uniforms = Uniforms { matrix: self.projection * Mat4::translate(0.0, 0.0, -5.0) * model, model, texture: Some(&self.texture), light: [0.4, 0.7, 1.0], ambient: 0.3, ..Uniforms::default() };
        self.context.clear([0.06, 0.09, 0.16, 1.0], 1.0);
        self.context.draw(Shader::Lit, &uniforms, Primitive::Triangles, &self.vertices, None);
    }
}

enum Demo {
    Cube(Cube),
    Scene(Scene),
}

impl Demo {
    fn frame(&mut self, frame: u64) {
        match self {
            Demo::Cube(cube) => cube.frame(frame),
            Demo::Scene(scene) => scene.frame(frame),
        }
    }

    fn context(&mut self) -> &mut Context {
        match self {
            Demo::Cube(cube) => &mut cube.context,
            Demo::Scene(scene) => &mut scene.gl.context,
        }
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let scene = arguments.first().is_some_and(|a| a.as_str() == "scene");
    let frames: Option<u64> = arguments.get(usize::from(scene)).and_then(|n| n.parse().ok());
    let mut window = match Window::open(b"gldemo", WIDTH, HEIGHT) {
        Ok(window) => window,
        Err(error) => {
            eprintln!("gldemo: no window: {}", error.describe());
            return 1;
        }
    };
    let format = window.format();
    let (mut demo, what, name) = if scene {
        (Demo::Scene(Scene::new(WIDTH, HEIGHT)), "a lit scene through GL ES 2's API", "scene: ")
    } else {
        (Demo::Cube(Cube::new()), "a lit, textured cube", "")
    };
    let mut pixels = vec![0u32; (WIDTH * HEIGHT) as usize];
    let mut buffer = [0u8; MESSAGE];
    log!("window {} open, {}x{}: {what}, drawn on the CPU", window.id(), WIDTH, HEIGHT);
    let (mut frame, mut spent, mut started) = (0u64, 0u64, taaj::monotonic_ns());
    loop {
        let start = taaj::monotonic_ns();
        demo.frame(frame);
        let context = demo.context();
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
                "{name}{frame} frames, {WIDTH}x{HEIGHT}: {} us a frame drawn, {} frames a second shown; {} triangles, {} culled, {} pixels written, {} discarded",
                spent / 1000 / n,
                n * 1_000_000_000 / wall.max(1),
                stats.triangles,
                stats.culled,
                stats.written,
                stats.discarded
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
