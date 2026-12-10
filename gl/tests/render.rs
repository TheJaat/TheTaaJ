//! The rasteriser against reference images (tests/reference/*.ppm) and
//! the properties GL promises. `GL_BLESS=1 cargo test` writes the
//! references again - after a change meant to alter what is drawn, the
//! new pictures looked at before they are committed.

use gl::math::{self, Mat4};
use gl::{checkerboard, cube, Blend, Context, Cull, Depth, Filter, Primitive, Shader, Uniforms, Vertex};

const SIZE: u32 = 64;

fn ppm(context: &Context) -> Vec<u8> {
    let t = &context.target;
    let mut out = format!("P6\n{} {}\n255\n", t.width, t.height).into_bytes();
    for &c in &t.colour {
        out.extend_from_slice(&[(c >> 16) as u8, (c >> 8) as u8, c as u8]);
    }
    out
}

/// The picture against its reference, each channel within 2 (rounding
/// may differ between CPUs' f32 instructions, never more).
fn reference(name: &str, context: &Context) {
    let path = format!("{}/tests/reference/{name}.ppm", env!("CARGO_MANIFEST_DIR"));
    let made = ppm(context);
    if std::env::var_os("GL_BLESS").is_some() {
        std::fs::write(&path, &made).unwrap();
        return;
    }
    let want = std::fs::read(&path).unwrap_or_else(|_| panic!("no reference {path}: GL_BLESS=1 cargo test, and look at it"));
    assert_eq!(want.len(), made.len(), "{name}: another size");
    let differ = want.iter().zip(&made).filter(|(a, b)| a.abs_diff(**b) > 2).count();
    assert_eq!(differ, 0, "{name}: {differ} channels differ from the reference");
}

fn rgb(c: u32) -> (u8, u8, u8) {
    ((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

fn ortho_context() -> Context {
    let mut context = Context::new(SIZE, SIZE);
    context.clear([0.0, 0.0, 0.0, 1.0], 1.0);
    context
}

#[test]
fn a_triangle_blends_its_corners_colours() {
    let mut context = ortho_context();
    let triangle = [Vertex::new([-0.9, -0.9, 0.0], [1.0, 0.0, 0.0, 1.0]), Vertex::new([0.9, -0.9, 0.0], [0.0, 1.0, 0.0, 1.0]), Vertex::new([0.0, 0.9, 0.0], [0.0, 0.0, 1.0, 1.0])];
    context.draw(Shader::Colour, &Uniforms::default(), Primitive::Triangles, &triangle, None);
    reference("triangle", &context);
    // Near each corner, mostly its colour; outside, the clear colour.
    let (r, g, b) = rgb(context.target.pixel(5, 60));
    assert!(r > 200 && g < 40 && b < 40, "bottom left {r} {g} {b}");
    let (r, g, b) = rgb(context.target.pixel(32, 6));
    assert!(b > 200 && r < 40 && g < 40, "top {r} {g} {b}");
    assert_eq!(context.target.pixel(2, 2), 0);
    assert_eq!(context.stats.triangles, 1);
    assert_eq!(context.stats.written, context.stats.fragments);
}

#[test]
fn two_triangles_sharing_an_edge_draw_each_pixel_once() {
    // Added at half strength: a pixel both drew would be 2 x 0x80, one
    // neither drew 0. Odd corners, so that edges cross pixel centres.
    for (offset, slant) in [(0.0f32, 0.0f32), (0.37, 0.11), (-0.21, 0.5), (0.03125, 0.0)] {
        let mut context = ortho_context();
        context.blend = Blend::Add;
        context.depth_test = Depth::Always;
        let half = [0.5, 0.5, 0.5, 1.0];
        let (l, r, t, b) = (-0.75 + offset, 0.75 + offset, 0.75 - slant, -0.75);
        let corners = [Vertex::new([l, b, 0.0], half), Vertex::new([r, b + slant, 0.0], half), Vertex::new([r, t, 0.0], half), Vertex::new([l, t + slant, 0.0], half)];
        context.draw(Shader::Colour, &Uniforms::default(), Primitive::Fan, &corners, None);
        let twice = context.target.colour.iter().filter(|&&c| rgb(c).0 > 0x90).count();
        assert_eq!(twice, 0, "offset {offset} slant {slant}: pixels drawn twice");
        assert_eq!(context.stats.fragments, context.stats.written);
        // And no hole inside: every pixel whose centre is well inside
        // was drawn.
        let x = ((offset + 1.0) * 0.5 * SIZE as f32) as u32;
        assert_eq!(rgb(context.target.pixel(x, SIZE / 2)).0, 0x80, "offset {offset}: the middle not drawn");
    }
}

#[test]
fn the_nearer_wins_whichever_is_drawn_first() {
    let quad = |z: f32, colour: [f32; 4]| [Vertex::new([-0.8, -0.8, z], colour), Vertex::new([0.5, -0.8, z], colour), Vertex::new([0.5, 0.5, z], colour), Vertex::new([-0.8, 0.5, z], colour)];
    let near = quad(-0.5, [1.0, 0.0, 0.0, 1.0]);
    let mut far = quad(0.5, [0.0, 1.0, 0.0, 1.0]);
    for v in &mut far {
        v.position[0] += 0.3;
        v.position[1] += 0.3;
    }
    let mut pictures = Vec::new();
    for order in [[&near, &far], [&far, &near]] {
        let mut context = ortho_context();
        for q in order {
            context.draw(Shader::Colour, &Uniforms::default(), Primitive::Fan, q, None);
        }
        pictures.push(context.target.colour.clone());
        if pictures.len() == 1 {
            reference("depth", &context);
        }
    }
    assert_eq!(pictures[0], pictures[1]);
    // Where both are, red (the near); where only the far, green.
    let at = |x: u32, y: u32| rgb(pictures[0][(y * SIZE + x) as usize]);
    assert_eq!(at(28, 28), (255, 0, 0));
    assert_eq!(at(52, 12), (0, 255, 0));
}

#[test]
fn alpha_blends_over_what_is_there() {
    let mut context = ortho_context();
    context.clear([0.0, 0.0, 1.0, 1.0], 1.0);
    context.blend = Blend::Alpha;
    let red = [1.0, 0.0, 0.0, 0.5];
    let quad = [Vertex::new([-1.0, -1.0, 0.0], red), Vertex::new([1.0, -1.0, 0.0], red), Vertex::new([1.0, 1.0, 0.0], red), Vertex::new([-1.0, 1.0, 0.0], red)];
    context.draw(Shader::Colour, &Uniforms::default(), Primitive::Fan, &quad, None);
    let (r, g, b) = rgb(context.target.pixel(10, 10));
    assert!((127..=128).contains(&r) && g == 0 && (127..=128).contains(&b), "{r} {g} {b}");
    // Every pixel: a quad over the whole viewport covers it once.
    assert_eq!(context.stats.written, u64::from(SIZE * SIZE));
}

#[test]
fn a_checkerboard_recedes_in_perspective() {
    let mut context = Context::new(SIZE, SIZE);
    // A green sky, unlike either square: the floor's far edge seen.
    context.clear([0.0, 0.35, 0.0, 1.0], 1.0);
    let texture = checkerboard(64, 8, 0xFFE8A838, 0xFF202040);
    let floor = |x: f32, z: f32, s: f32, t: f32| Vertex { position: [x, -1.0, z], colour: [1.0; 4], uv: [s, t], normal: [0.0, 1.0, 0.0] };
    let quad = [floor(-2.0, -1.0, 0.0, 4.0), floor(2.0, -1.0, 4.0, 4.0), floor(2.0, -12.0, 4.0, 0.0), floor(-2.0, -12.0, 0.0, 0.0)];
    let uniforms = Uniforms { matrix: Mat4::perspective(1.0, 1.0, 0.5, 50.0), texture: Some(&texture), ..Uniforms::default() };
    context.draw(Shader::Texture, &uniforms, Primitive::Fan, &quad, None);
    reference("perspective", &context);
    // Perspective-correct: the squares get smaller up the screen; a
    // screen-linear blend would make them the same height. Count the
    // colour changes down the middle column in the near and far halves.
    let changes = |rows: core::ops::Range<u32>| rows.clone().zip(rows.skip(1)).filter(|&(a, b)| context.target.pixel(40, a) != context.target.pixel(40, b)).count();
    let floor_top = (0..SIZE).find(|&y| context.target.pixel(32, y) != context.target.pixel(32, 0)).unwrap();
    let middle = (floor_top + SIZE) / 2;
    assert!(changes(floor_top..middle) > changes(middle..SIZE), "far {} near {}", changes(floor_top..middle), changes(middle..SIZE));
}

#[test]
fn a_triangle_through_the_near_plane_is_cut_and_one_behind_is_not_drawn() {
    let mut context = Context::new(SIZE, SIZE);
    let uniforms = Uniforms { matrix: Mat4::perspective(1.2, 1.0, 1.0, 10.0), ..Uniforms::default() };
    let white = [1.0; 4];
    // One corner behind the eye (z > 0), two in front.
    let through = [Vertex::new([-1.0, -0.5, -3.0], white), Vertex::new([1.0, -0.5, -3.0], white), Vertex::new([0.0, -0.5, 2.0], white)];
    context.draw(Shader::Colour, &uniforms, Primitive::Triangles, &through, None);
    assert_eq!(context.stats.clipped, 1);
    assert!(context.stats.written > 0 && context.stats.written < u64::from(SIZE * SIZE));
    let behind = [Vertex::new([-1.0, 0.0, 3.0], white), Vertex::new([1.0, 0.0, 3.0], white), Vertex::new([0.0, 1.0, 3.0], white)];
    let before = context.stats.written;
    context.draw(Shader::Colour, &uniforms, Primitive::Triangles, &behind, None);
    assert_eq!(context.stats.written, before);
    assert_eq!(context.stats.outside, 1);
}

#[test]
fn faces_turned_away_are_culled() {
    let mut context = ortho_context();
    context.cull = Cull::Back;
    let white = [1.0; 4];
    let ccw = [Vertex::new([-0.5, -0.5, 0.0], white), Vertex::new([0.5, -0.5, 0.0], white), Vertex::new([0.0, 0.5, 0.0], white)];
    let cw = [ccw[0], ccw[2], ccw[1]];
    context.draw(Shader::Colour, &Uniforms::default(), Primitive::Triangles, &cw, None);
    assert_eq!((context.stats.culled, context.stats.written), (1, 0));
    context.draw(Shader::Colour, &Uniforms::default(), Primitive::Triangles, &ccw, None);
    assert!(context.stats.written > 0);
    // A strip keeps its first triangle's winding: none culled.
    let strip = [ccw[0], ccw[1], Vertex::new([-0.5, 0.5, 0.0], white), Vertex::new([0.5, 0.5, 0.0], white)];
    context.draw(Shader::Colour, &Uniforms::default(), Primitive::Strip, &strip, None);
    assert_eq!(context.stats.culled, 1);
}

#[test]
fn the_lit_textured_cube() {
    let mut context = Context::new(SIZE, SIZE);
    context.clear([0.06, 0.09, 0.16, 1.0], 1.0);
    context.cull = Cull::Back;
    let mut texture = checkerboard(16, 4, 0xFFFFFFFF, 0xFFB0B0B0);
    texture.filter = Filter::Linear;
    let model = Mat4::rotate_y(0.6) * Mat4::rotate_x(0.4);
    let view = Mat4::translate(0.0, 0.0, -5.0);
    let uniforms = Uniforms { matrix: Mat4::perspective(0.9, 1.0, 1.0, 20.0) * view * model, model, texture: Some(&texture), light: [0.4, 0.7, 1.0], ambient: 0.3, ..Uniforms::default() };
    let vertices = cube();
    context.draw(Shader::Lit, &uniforms, Primitive::Triangles, &vertices, None);
    reference("cube", &context);
    // Twelve triangles; with back faces culled, three faces show.
    assert_eq!(context.stats.triangles, 12);
    assert_eq!(context.stats.culled, 6);
}

#[test]
fn indices_draw_the_same_and_one_past_the_end_stops_the_draw() {
    let white = [1.0; 4];
    let corners = [Vertex::new([-0.5, -0.5, 0.0], white), Vertex::new([0.5, -0.5, 0.0], white), Vertex::new([0.5, 0.5, 0.0], white), Vertex::new([-0.5, 0.5, 0.0], white)];
    let mut a = ortho_context();
    a.draw(Shader::Colour, &Uniforms::default(), Primitive::Triangles, &corners, Some(&[0, 1, 2, 0, 2, 3]));
    let mut b = ortho_context();
    b.draw(Shader::Colour, &Uniforms::default(), Primitive::Fan, &corners, None);
    assert_eq!(a.target.colour, b.target.colour);
    let mut c = ortho_context();
    c.draw(Shader::Colour, &Uniforms::default(), Primitive::Triangles, &corners, Some(&[0, 1, 2, 0, 2, 9]));
    assert_eq!(c.stats.triangles, 1);
}

#[test]
fn far_off_and_broken_coordinates_do_not_panic() {
    let mut context = ortho_context();
    let white = [1.0; 4];
    for coordinates in [[1e30f32, -1e30, 0.0], [f32::NAN, 0.0, 0.0], [f32::INFINITY, 1.0, 0.0], [1e6, 1e6, 0.0]] {
        let triangle = [Vertex::new([-0.5, -0.5, 0.0], white), Vertex::new(coordinates, white), Vertex::new([0.0, 0.5, 0.0], white)];
        context.draw(Shader::Colour, &Uniforms::default(), Primitive::Triangles, &triangle, None);
    }
    context.viewport = (-10, -10, 5, 5);
    context.draw(Shader::Colour, &Uniforms::default(), Primitive::Triangles, &[Vertex::new([-1.0, -1.0, 0.0], white), Vertex::new([1.0, -1.0, 0.0], white), Vertex::new([0.0, 1.0, 0.0], white)], None);
}

#[test]
fn the_scissor_keeps_the_drawing_inside_it() {
    let mut context = ortho_context();
    context.scissor = Some((16, 16, 8, 8));
    let white = [1.0; 4];
    let quad = [Vertex::new([-1.0, -1.0, 0.0], white), Vertex::new([1.0, -1.0, 0.0], white), Vertex::new([1.0, 1.0, 0.0], white), Vertex::new([-1.0, 1.0, 0.0], white)];
    context.draw(Shader::Colour, &Uniforms::default(), Primitive::Fan, &quad, None);
    assert_eq!(context.stats.written, 64);
    assert_eq!(context.target.pixel(15, 16), 0);
    assert_eq!(context.target.pixel(16, 16), 0xFFFFFF);
}

#[test]
fn the_arithmetic_is_the_hosts() {
    for i in 0..2000 {
        let x = (i as f32 - 1000.0) * 0.0173;
        assert!((math::sin(x) - x.sin()).abs() < 2e-6, "sin {x}");
        assert!((math::cos(x) - x.cos()).abs() < 2e-6, "cos {x}");
        let y = i as f32 * 0.731 + 1e-3;
        assert!((math::sqrt(y) - y.sqrt()).abs() <= y.sqrt() * 2e-7, "sqrt {y}");
        // gl-2's: relative error, over lengths squared from 1e-4 to 1e4.
        let z = 1e-4 * 1.0093f32.powi(i);
        assert!((math::inverse_sqrt(z) * z.sqrt() - 1.0).abs() < 1e-6, "inverse_sqrt {z}");
    }
    assert_eq!((math::inverse_sqrt(0.0), math::inverse_sqrt(-1.0), math::inverse_sqrt(f32::NAN)), (0.0, 0.0, 0.0));
    assert_eq!(math::sqrt(0.0), 0.0);
    assert!(math::sqrt(-1.0).is_nan());
    assert_eq!((math::floor(-0.5), math::floor(0.5), math::ceil(0.5), math::ceil(-0.5)), (-1, 0, 1, 0));
    let m = Mat4::rotate_y(0.3) * Mat4::translate(1.0, 2.0, 3.0);
    let p = m.transform([0.0, 0.0, 0.0, 1.0]);
    let q = Mat4::rotate_y(0.3).transform([1.0, 2.0, 3.0, 1.0]);
    for k in 0..4 {
        assert!((p[k] - q[k]).abs() < 1e-5);
    }
}
