//! gl-2: programs and GL ES 2's API (`es2`), and the second demo's scene,
//! against reference images (tests/reference/*.ppm; `GL_BLESS=1 cargo
//! test` writes them again - looked at before they are committed) and
//! what GL ES 2 promises.

use gl::es2::{Capability, Error, Gl};
use gl::program::{Attributes, Program, Samplers, Varyings};
use gl::scene::Scene;
use gl::{Context, Cull, Depth, Factor, Primitive};

fn ppm(context: &Context) -> Vec<u8> {
    let t = &context.target;
    let mut out = format!("P6\n{} {}\n255\n", t.width, t.height).into_bytes();
    for &c in &t.colour {
        out.extend_from_slice(&[(c >> 16) as u8, (c >> 8) as u8, c as u8]);
    }
    out
}

/// As render.rs's: each channel within 2 of the reference.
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

fn rgb(c: u32) -> [u8; 3] {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}

/// The simplest program: a position and a colour, the colour drawn.
struct Plain;

impl Program for Plain {
    fn attributes(&self) -> &[&'static str] {
        &["position", "colour"]
    }
    fn uniforms(&self) -> &[(&'static str, usize)] {
        &[]
    }
    fn set_uniform(&mut self, _: usize, _: &[f32]) {}
    fn varyings(&self) -> usize {
        4
    }
    fn vertex(&self, a: &Attributes, out: &mut Varyings) -> [f32; 4] {
        out[..4].copy_from_slice(&a[1]);
        [a[0][0], a[0][1], a[0][2], 1.0]
    }
    fn fragment(&self, v: &Varyings, _: &Samplers) -> Option<[f32; 4]> {
        Some([v[0], v[1], v[2], v[3]])
    }
}

fn plain(width: u32, height: u32) -> (Gl, u32) {
    let mut gl = Gl::new(width, height);
    let program = gl.create_program(Box::new(Plain));
    gl.use_program(program);
    (gl, program)
}

/// Vertices x, y, z, r, g, b, a into a buffer, and the two arrays on.
fn vertices(gl: &mut Gl, data: &[f32]) {
    let buffer = gl.create_buffer();
    gl.bind_buffer(buffer);
    gl.buffer_data(data);
    gl.vertex_attrib_pointer(0, 3, 28, 0);
    gl.vertex_attrib_pointer(1, 4, 28, 12);
    gl.enable_vertex_attrib_array(0, true);
    gl.enable_vertex_attrib_array(1, true);
}

#[test]
fn a_program_through_the_api_draws_what_the_fixed_shader_drew() {
    // gl-1's first reference, drawn by `Shader::Colour`: the same
    // triangle through glBufferData, glVertexAttribPointer and
    // glDrawArrays, with a program, is the same picture.
    let (mut gl, _) = plain(64, 64);
    gl.clear_color([0.0, 0.0, 0.0, 1.0]);
    gl.clear(true, true);
    #[rustfmt::skip]
    vertices(&mut gl, &[
        -0.9, -0.9, 0.0, 1.0, 0.0, 0.0, 1.0,
        0.9, -0.9, 0.0, 0.0, 1.0, 0.0, 1.0,
        0.0, 0.9, 0.0, 0.0, 0.0, 1.0, 1.0,
    ]);
    gl.draw_arrays(Primitive::Triangles, 0, 3);
    assert_eq!(gl.get_error(), None);
    reference("triangle", &gl.context);
}

#[test]
fn the_depth_test_keeps_the_nearer_whatever_the_order() {
    // Two squares, red near (z -0.5) and green far (z 0.5), drawn in
    // both orders: with GL_DEPTH_TEST, red wins either way; without it,
    // the last drawn does.
    #[rustfmt::skip]
    let square = |z: f32, r: f32, g: f32| -> Vec<f32> {
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .iter().flat_map(|&(x, y)| [x, y, z, r, g, 0.0, 1.0]).collect()
    };
    let mut both = square(-0.5, 1.0, 0.0);
    both.extend(square(0.5, 0.0, 1.0));
    for (depth, first, want) in [(true, 0, [255, 0, 0]), (true, 6, [255, 0, 0]), (false, 0, [0, 255, 0]), (false, 6, [255, 0, 0])] {
        let (mut gl, _) = plain(8, 8);
        gl.enable(Capability::DepthTest, depth);
        gl.clear(true, true);
        vertices(&mut gl, &both);
        let second = 6 - first;
        gl.draw_arrays(Primitive::Triangles, first, 6);
        gl.draw_arrays(Primitive::Triangles, second, 6);
        assert_eq!(rgb(gl.context.target.pixel(4, 4)), want, "depth test {depth}, first drawn at {first}");
    }
}

#[test]
fn blend_func_mixes_as_gl_does() {
    // Blue, then red at alpha 0.5 over it, by each common pair.
    #[rustfmt::skip]
    let quad = |r: f32, b: f32, a: f32| -> Vec<f32> {
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .iter().flat_map(|&(x, y)| [x, y, 0.0, r, 0.0, b, a]).collect()
    };
    let mut data = quad(0.0, 1.0, 1.0);
    data.extend(quad(1.0, 0.0, 0.5));
    for (source, destination, want) in [
        (Factor::SrcAlpha, Factor::OneMinusSrcAlpha, [128, 0, 128]),
        (Factor::One, Factor::One, [255, 0, 255]),
        (Factor::Zero, Factor::SrcColour, [0, 0, 0]),
        (Factor::DstColour, Factor::Zero, [0, 0, 0]),
        (Factor::One, Factor::Zero, [255, 0, 0]),
        (Factor::OneMinusDstColour, Factor::One, [255, 0, 255]),
    ] {
        let (mut gl, _) = plain(4, 4);
        gl.clear(true, true);
        vertices(&mut gl, &data);
        gl.draw_arrays(Primitive::Triangles, 0, 6);
        gl.enable(Capability::Blend, true);
        gl.blend_func(source, destination);
        gl.draw_arrays(Primitive::Triangles, 6, 6);
        let got = rgb(gl.context.target.pixel(2, 2));
        for (g, w) in got.iter().zip(want) {
            assert!(g.abs_diff(w) <= 1, "{source:?}, {destination:?}: {got:?}, not {want:?}");
        }
    }
}

#[test]
fn reads_past_a_buffer_end_the_draw_and_errors_are_glgeterrors() {
    let (mut gl, program) = plain(8, 8);
    gl.clear(true, true);
    // Two whole vertices and part of a third: nothing drawn, no panic.
    vertices(&mut gl, &[0.0; 7 * 2 + 3]);
    gl.draw_arrays(Primitive::Triangles, 0, 3);
    gl.draw_elements(Primitive::Triangles, &[0, 1, 200]);
    assert_eq!(gl.context.stats.triangles, 0);
    // A deleted buffer reads as empty.
    gl.delete_buffer(1);
    gl.draw_arrays(Primitive::Triangles, 0, 3);
    assert_eq!(gl.context.stats.triangles, 0);
    assert_eq!(gl.get_error(), None);
    gl.bind_buffer(9);
    gl.vertex_attrib_pointer(0, 5, 0, 0);
    assert_eq!(gl.get_error(), Some(Error::InvalidOperation), "the first error is the one kept");
    assert_eq!(gl.get_error(), None, "and cleared once read");
    gl.vertex_attrib_pointer(0, 3, 6, 0);
    assert_eq!(gl.get_error(), Some(Error::InvalidValue), "a stride not a whole number of floats");
    gl.tex_image_2d(1, 1, &[0; 4]);
    assert_eq!(gl.get_error(), Some(Error::InvalidOperation), "no texture bound");
    gl.uniform(0, &[1.0]);
    assert_eq!(gl.get_error(), Some(Error::InvalidOperation), "Plain has no uniforms");
    gl.uniform(-1, &[1.0]);
    assert_eq!(gl.get_error(), None, "location -1 is ignored");
    gl.cull_face(Cull::None);
    assert_eq!(gl.get_error(), Some(Error::InvalidEnum));
    assert_eq!(gl.get_attrib_location(program, "colour"), 1);
    assert_eq!(gl.get_attrib_location(program, "normal"), -1);
    assert_eq!(gl.get_uniform_location(99, "matrix"), -1);
}

#[test]
fn viewport_and_scissor_count_from_the_bottom_as_gl_does() {
    let (mut gl, _) = plain(8, 8);
    gl.clear(true, true);
    #[rustfmt::skip]
    vertices(&mut gl, &[
        -1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0,
        -1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0, -1.0, 1.0, 0.0, 1.0, 1.0, 1.0, 1.0,
    ]);
    // The bottom-left quarter, by the viewport.
    gl.viewport(0, 0, 4, 4);
    gl.draw_arrays(Primitive::Triangles, 0, 6);
    assert_eq!(gl.context.target.pixel(1, 6), 0xFFFFFF);
    assert_eq!(gl.context.target.pixel(1, 1), 0);
    assert_eq!(gl.context.stats.written, 16);
    // The top-right pixel, by the scissor.
    gl.viewport(0, 0, 8, 8);
    gl.clear(true, true);
    gl.enable(Capability::ScissorTest, true);
    gl.scissor(7, 7, 1, 1);
    gl.draw_arrays(Primitive::Triangles, 0, 6);
    assert_eq!(gl.context.target.pixel(7, 0), 0xFFFFFF);
    assert_eq!(gl.context.stats.written, 17);
}

#[test]
fn the_depth_mask_and_a_disabled_depth_test_leave_the_depth() {
    let (mut gl, _) = plain(4, 4);
    gl.enable(Capability::DepthTest, true);
    gl.clear(true, true);
    #[rustfmt::skip]
    vertices(&mut gl, &[
        -1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 3.0, -1.0, 0.0, 1.0, 1.0, 1.0, 1.0, -1.0, 3.0, 0.0, 1.0, 1.0, 1.0, 1.0,
    ]);
    gl.depth_mask(false);
    gl.draw_arrays(Primitive::Triangles, 0, 3);
    gl.enable(Capability::DepthTest, false);
    gl.depth_mask(true);
    gl.draw_arrays(Primitive::Triangles, 0, 3);
    assert!(gl.context.target.depth.iter().all(|&d| d == 1.0), "no depth written");
    // And glClear's depth obeys the mask.
    gl.enable(Capability::DepthTest, true);
    gl.depth_func(Depth::Always);
    gl.draw_arrays(Primitive::Triangles, 0, 3);
    gl.depth_mask(false);
    gl.clear(false, true);
    assert!(gl.context.target.depth.iter().all(|&d| d == 0.5));
}

#[test]
fn the_scene_matches_its_references() {
    let mut scene = Scene::new(160, 120);
    for frame in [0, 70] {
        scene.gl.context.stats = Default::default();
        scene.frame(frame);
        assert_eq!(scene.gl.get_error(), None, "frame {frame}");
        reference(&format!("scene-{frame}"), &scene.gl.context);
        let stats = scene.gl.context.stats;
        // The grate's holes were discarded; the cubes' backs culled.
        assert!(stats.discarded > 100, "frame {frame}: {stats:?}");
        assert!(stats.culled >= 3 * 6, "frame {frame}: {stats:?}");
    }
}

#[test]
fn the_glass_lets_what_is_behind_it_through() {
    // At (80, 72) the green cube is behind the glass: alone it is green
    // (red and blue low); through the bluish glass, green and blue both
    // - a mix of the two, neither one.
    let mut scene = Scene::new(160, 120);
    scene.frame(0);
    let at = |x: u32, y: u32| rgb(scene.gl.context.target.pixel(x, y));
    let [r, g, b] = at(80, 72);
    assert!(g > 100 && b > 100 && r < g, "green through the glass at (80, 72): {r} {g} {b}");
    let [r, g, b] = at(80, 60);
    assert!(g > b + 40, "the green cube above the glass, unmixed: {r} {g} {b}");
    assert_eq!(at(4, 4), [18, 20, 33], "the clear colour in the corner");
}
