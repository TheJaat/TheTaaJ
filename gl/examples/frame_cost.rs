//! The cost of a frame on the host (gl-2's journal): gldemo's lit,
//! textured cube at 320x240 (`Context::draw`, the fixed shaders - also
//! built against gl-1's code, to see what moving its pipeline onto
//! programs cost), and glscene's scene through GL ES 2's API.
//! `cargo run --release --example frame_cost [scene]`.

use std::time::Instant;

use gl::math::Mat4;
use gl::{checkerboard, cube, Context, Cull, Filter, Primitive, Shader, Uniforms};

const WIDTH: u32 = 320;
const HEIGHT: u32 = 240;
const FRAMES: u64 = 600;

fn main() {
    let mut context = Context::new(WIDTH, HEIGHT);
    context.cull = Cull::Back;
    let mut texture = checkerboard(32, 4, 0xFFFFFFFF, 0xFFB8B8B8);
    texture.filter = Filter::Linear;
    let vertices = cube();
    let projection = Mat4::perspective(0.9, WIDTH as f32 / HEIGHT as f32, 1.0, 20.0);
    let start = Instant::now();
    for frame in 0..FRAMES {
        let angle = frame as f32 * 0.03;
        let model = Mat4::rotate_y(angle) * Mat4::rotate_x(angle * 0.7);
        let uniforms = Uniforms { matrix: projection * Mat4::translate(0.0, 0.0, -5.0) * model, model, texture: Some(&texture), light: [0.4, 0.7, 1.0], ambient: 0.3, ..Uniforms::default() };
        context.clear([0.06, 0.09, 0.16, 1.0], 1.0);
        context.draw(Shader::Lit, &uniforms, Primitive::Triangles, &vertices, None);
    }
    let ns = start.elapsed().as_nanos() as u64 / FRAMES;
    println!("cube, {WIDTH}x{HEIGHT}: {} us a frame, {} ns a pixel written", ns / 1000, ns * FRAMES / context.stats.written.max(1));
    if std::env::args().nth(1).as_deref() == Some("scene") {
        scene();
    }
}

#[cfg(not(gl1))]
fn scene() {
    let mut scene = gl::scene::Scene::new(WIDTH, HEIGHT);
    let start = Instant::now();
    for frame in 0..FRAMES {
        scene.frame(frame);
    }
    let ns = start.elapsed().as_nanos() as u64 / FRAMES;
    let s = scene.gl.context.stats;
    println!("scene, {WIDTH}x{HEIGHT}: {} us a frame, {} ns a fragment shaded ({} triangles, {} written, {} discarded a frame)", ns / 1000, ns * FRAMES / (s.written + s.discarded).max(1), s.triangles / FRAMES, s.written / FRAMES, s.discarded / FRAMES);
}

#[cfg(gl1)]
fn scene() {}
