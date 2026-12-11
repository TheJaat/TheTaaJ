//! The second demo's scene (gl-2): drawn only through GL ES 2's API
//! (`es2`) with a program of its own (`Phong`) - a textured floor, three
//! turning cubes lit per pixel with highlights, a grate whose holes are
//! cut by `discard`, and a glass cube blended over them. `glscene` shows
//! it in a window; tests/scene.rs draws the same frames against
//! reference images, so what the program shows is what is tested.

use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::es2::{Capability, Gl};
use crate::math::{dot, inverse_sqrt, Mat4};
use crate::program::{Attributes, Program, Samplers, Varyings};
use crate::{cube, Cull, Factor, Filter, Primitive, Wrap};

/// x to the power n, n a whole number (no powf without std).
fn power(mut x: f32, mut n: u32) -> f32 {
    let mut out = 1.0;
    while n > 0 {
        if n & 1 == 1 {
            out *= x;
        }
        x *= x;
        n >>= 1;
    }
    out
}

/// GLSL's normalize, for a fragment: by `inverse_sqrt`, no division
/// (with `sqrt` and three divisions it was a fifth of a frame).
fn unit(v: [f32; 3]) -> [f32; 3] {
    let k = inverse_sqrt(dot(v, v));
    if k > 0.0 {
        [v[0] * k, v[1] * k, v[2] * k]
    } else {
        v
    }
}

// The uniforms' locations, in `Phong::uniforms`'s order.
const MATRIX: usize = 0;
const MODEL: usize = 1;
const LIGHT: usize = 2;
const EYE: usize = 3;
const COLOUR: usize = 4;
const AMBIENT: usize = 5;
const SHININESS: usize = 6;
const TEXTURE: usize = 7;
const CUTOUT: usize = 8;

/// Lit per pixel (Blinn-Phong): a point light's diffuse share and
/// a white highlight, over `colour` times the texture (if `texture` is
/// a unit, not -1). A texel whose alpha is under `cutout` is discarded.
///
/// As GLSL it would be:
/// ```text
/// attribute vec3 position, normal; attribute vec2 uv;
/// uniform mat4 matrix, model; uniform vec3 light, eye; uniform vec4 colour;
/// uniform float ambient, shininess, cutout; uniform sampler2D texture;
/// varying vec3 world, n; varying vec2 st;
/// void main() { world = (model * vec4(position, 1)).xyz;
///     n = (model * vec4(normal, 0)).xyz; st = uv;
///     gl_Position = matrix * vec4(position, 1); }
/// --
/// void main() { vec4 base = colour * texture2D(texture, st);
///     if (base.a < cutout) discard;
///     vec3 N = normalize(n), L = normalize(light - world), V = normalize(eye - world);
///     float d = max(dot(N, L), 0.0);
///     float s = d > 0.0 ? pow(max(dot(N, normalize(L + V)), 0.0), shininess) : 0.0;
///     gl_FragColor = vec4(base.rgb * (ambient + (1.0 - ambient) * d) + 0.6 * s, base.a); }
/// ```
pub struct Phong {
    matrix: Mat4,
    model: Mat4,
    light: [f32; 3],
    eye: [f32; 3],
    colour: [f32; 4],
    ambient: f32,
    shininess: u32,
    texture: i32,
    cutout: f32,
}

impl Default for Phong {
    fn default() -> Self {
        Phong { matrix: Mat4::IDENTITY, model: Mat4::IDENTITY, light: [0.0, 0.0, 5.0], eye: [0.0, 0.0, 5.0], colour: [1.0; 4], ambient: 0.2, shininess: 32, texture: -1, cutout: 0.0 }
    }
}

impl Program for Phong {
    fn attributes(&self) -> &[&'static str] {
        &["position", "normal", "uv"]
    }

    fn uniforms(&self) -> &[(&'static str, usize)] {
        &[("matrix", 16), ("model", 16), ("light", 3), ("eye", 3), ("colour", 4), ("ambient", 1), ("shininess", 1), ("texture", 1), ("cutout", 1)]
    }

    fn set_uniform(&mut self, location: usize, v: &[f32]) {
        let three = |v: &[f32]| [v[0], v[1], v[2]];
        match location {
            MATRIX => self.matrix.0.copy_from_slice(v),
            MODEL => self.model.0.copy_from_slice(v),
            LIGHT => self.light = three(v),
            EYE => self.eye = three(v),
            COLOUR => self.colour.copy_from_slice(v),
            AMBIENT => self.ambient = v[0],
            // A whole power: the highlight by repeated squaring.
            SHININESS => self.shininess = v[0].clamp(1.0, 256.0) as u32,
            TEXTURE => self.texture = v[0] as i32,
            CUTOUT => self.cutout = v[0],
            _ => {}
        }
    }

    fn varyings(&self) -> usize {
        8
    }

    fn vertex(&self, a: &Attributes, out: &mut Varyings) -> [f32; 4] {
        let p = [a[0][0], a[0][1], a[0][2], 1.0];
        let world = self.model.transform(p);
        let n = self.model.transform([a[1][0], a[1][1], a[1][2], 0.0]);
        out[..3].copy_from_slice(&world[..3]);
        out[3..6].copy_from_slice(&n[..3]);
        out[6] = a[2][0];
        out[7] = a[2][1];
        self.matrix.transform(p)
    }

    fn fragment(&self, v: &Varyings, samplers: &Samplers) -> Option<[f32; 4]> {
        let mut base = self.colour;
        if let Ok(unit) = usize::try_from(self.texture) {
            let t = samplers.sample(unit, v[6], v[7]);
            for (b, t) in base.iter_mut().zip(t) {
                *b *= t;
            }
        }
        if base[3] < self.cutout {
            return None;
        }
        let n = unit([v[3], v[4], v[5]]);
        let l = unit([self.light[0] - v[0], self.light[1] - v[1], self.light[2] - v[2]]);
        let eye = unit([self.eye[0] - v[0], self.eye[1] - v[1], self.eye[2] - v[2]]);
        let d = dot(n, l).max(0.0);
        let s = if d > 0.0 { power(dot(n, unit([l[0] + eye[0], l[1] + eye[1], l[2] + eye[2]])).max(0.0), self.shininess) } else { 0.0 };
        let lit = self.ambient + (1.0 - self.ambient) * d;
        Some([base[0] * lit + 0.6 * s, base[1] * lit + 0.6 * s, base[2] * lit + 0.6 * s, base[3]])
    }
}

/// Floats a vertex: position 3, normal 3, uv 2.
const FLOATS: usize = 8;
const STRIDE: usize = FLOATS * 4;

/// A mesh in a buffer: its name and how many vertices.
#[derive(Clone, Copy)]
struct Mesh {
    buffer: u32,
    vertices: usize,
}

fn upload(gl: &mut Gl, data: &[f32]) -> Mesh {
    let buffer = gl.create_buffer();
    gl.bind_buffer(buffer);
    gl.buffer_data(data);
    Mesh { buffer, vertices: data.len() / FLOATS }
}

/// A square of side 2 around the origin: in the xz plane facing up
/// (`floor`) or the xy plane facing +z; uv `repeat` times across.
fn square(floor: bool, repeat: f32) -> Vec<f32> {
    let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    let mut out = Vec::new();
    for (a, b) in corners {
        let (s, t) = ((a + 1.0) * 0.5 * repeat, (1.0 - b) * 0.5 * repeat);
        if floor {
            // b is towards the viewer's back (-z), so the winding is
            // counter-clockwise seen from above.
            out.extend_from_slice(&[a, 0.0, -b, 0.0, 1.0, 0.0, s, t]);
        } else {
            out.extend_from_slice(&[a, b, 0.0, 0.0, 0.0, 1.0, s, t]);
        }
    }
    out
}

/// RGBA bytes, `size` square, from `texel(x, y)`.
fn picture(size: u32, texel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    (0..size * size).flat_map(|i| texel(i % size, i / size)).collect()
}

pub struct Scene {
    pub gl: Gl,
    program: u32,
    locations: [i32; 9],
    cube: Mesh,
    floor: Mesh,
    grate: Mesh,
    floor_texture: u32,
    grate_texture: u32,
    projection: Mat4,
}

/// The camera: up and back, looking down a little at the origin.
const EYE_AT: [f32; 3] = [0.0, 2.2, 6.5];
const TILT: f32 = 0.33;

impl Scene {
    pub fn new(width: u32, height: u32) -> Scene {
        let mut gl = Gl::new(width, height);
        let program = gl.create_program(Box::new(Phong::default()));
        let names = ["matrix", "model", "light", "eye", "colour", "ambient", "shininess", "texture", "cutout"];
        let locations = names.map(|name| gl.get_uniform_location(program, name));
        let vertices: Vec<f32> = cube().iter().flat_map(|v| [v.position[0], v.position[1], v.position[2], v.normal[0], v.normal[1], v.normal[2], v.uv[0], v.uv[1]]).collect();
        let cube = upload(&mut gl, &vertices);
        let floor = upload(&mut gl, &square(true, 6.0));
        let grate = upload(&mut gl, &square(false, 1.0));
        let floor_texture = gl.create_texture();
        gl.bind_texture(floor_texture);
        let tiles = picture(64, |x, y| if (x / 8 + y / 8) % 2 == 0 { [232, 226, 214, 255] } else { [96, 104, 118, 255] });
        gl.tex_image_2d(64, 64, &tiles);
        gl.tex_parameter(Filter::Linear, Wrap::Repeat);
        let grate_texture = gl.create_texture();
        gl.bind_texture(grate_texture);
        // Bars two texels wide every eight, see-through between them.
        let bars = picture(32, |x, y| if x % 8 < 2 || y % 8 < 2 { [180, 150, 90, 255] } else { [0, 0, 0, 0] });
        gl.tex_image_2d(32, 32, &bars);
        gl.tex_parameter(Filter::Nearest, Wrap::Repeat);
        gl.clear_color([0.07, 0.08, 0.13, 1.0]);
        gl.enable(Capability::DepthTest, true);
        gl.cull_face(Cull::Back);
        let projection = Mat4::perspective(0.9, width as f32 / height as f32, 1.0, 30.0);
        Scene { gl, program, locations, cube, floor, grate, floor_texture, grate_texture, projection }
    }

    fn bind(&mut self, mesh: Mesh) {
        let gl = &mut self.gl;
        gl.bind_buffer(mesh.buffer);
        for (location, size, offset) in [(0, 3, 0), (1, 3, 12), (2, 2, 24)] {
            gl.vertex_attrib_pointer(location, size, STRIDE, offset);
            gl.enable_vertex_attrib_array(location, true);
        }
    }

    /// One mesh drawn with `model`, `colour` and a texture unit (-1 none).
    /// The cut-out is the grate's alone (the glass, at alpha 0.4, would
    /// be wholly discarded under it - gl-2's bug 2).
    fn draw(&mut self, mesh: Mesh, model: Mat4, colour: [f32; 4], texture: f32, shininess: f32) {
        let cutout = if mesh.buffer == self.grate.buffer { 0.5 } else { 0.0 };
        let view = Mat4::rotate_x(TILT) * Mat4::translate(-EYE_AT[0], -EYE_AT[1], -EYE_AT[2]);
        let l = self.locations;
        self.bind(mesh);
        let gl = &mut self.gl;
        gl.uniform(l[MATRIX], &(self.projection * view * model).0);
        gl.uniform(l[MODEL], &model.0);
        gl.uniform(l[COLOUR], &colour);
        gl.uniform(l[TEXTURE], &[texture]);
        gl.uniform(l[SHININESS], &[shininess]);
        gl.uniform(l[CUTOUT], &[cutout]);
        gl.draw_arrays(Primitive::Triangles, 0, mesh.vertices);
    }

    /// Frame `n`: everything drawn again, turned by n.
    pub fn frame(&mut self, n: u64) {
        let angle = n as f32 * 0.03;
        let l = self.locations;
        let gl = &mut self.gl;
        gl.clear(true, true);
        gl.use_program(self.program);
        gl.uniform(l[LIGHT], &[2.5, 3.5, 3.0]);
        gl.uniform(l[EYE], &EYE_AT);
        gl.uniform(l[AMBIENT], &[0.22]);
        gl.enable(Capability::CullFace, true);
        gl.active_texture(0);
        gl.bind_texture(self.floor_texture);
        gl.active_texture(1);
        gl.bind_texture(self.grate_texture);
        // The floor, textured, a dull shine.
        self.draw(self.floor, Mat4::translate(0.0, -1.0, 0.0) * Mat4::scale(7.0, 1.0, 7.0), [1.0; 4], 0.0, 8.0);
        // The cubes, untextured, each its colour, shiny.
        let colours = [[0.85, 0.25, 0.2, 1.0], [0.25, 0.7, 0.35, 1.0], [0.25, 0.4, 0.9, 1.0]];
        for (k, colour) in colours.into_iter().enumerate() {
            let x = (k as f32 - 1.0) * 2.4;
            let turn = angle * (1.0 + k as f32 * 0.4);
            let model = Mat4::translate(x, -0.25, -0.5) * Mat4::rotate_y(turn) * Mat4::rotate_x(turn * 0.6) * Mat4::scale(0.7, 0.7, 0.7);
            self.draw(self.cube, model, colour, -1.0, 48.0);
        }
        // The grate behind them, both faces seen: its holes discarded,
        // so the depth there stays the floor's and the sky's.
        self.gl.enable(Capability::CullFace, false);
        self.draw(self.grate, Mat4::translate(0.0, 0.6, -3.2) * Mat4::scale(4.5, 1.6, 1.0), [1.0; 4], 1.0, 16.0);
        // The glass last, over what is drawn: blended, its depth not
        // written (what is behind it stays drawn), its back faces culled
        // so that it is one layer.
        self.gl.enable(Capability::CullFace, true);
        self.gl.enable(Capability::Blend, true);
        self.gl.blend_func(Factor::SrcAlpha, Factor::OneMinusSrcAlpha);
        self.gl.depth_mask(false);
        let model = Mat4::translate(0.0, -0.4, 1.9) * Mat4::rotate_y(-angle * 0.7) * Mat4::scale(0.55, 0.55, 0.55);
        self.draw(self.cube, model, [0.6, 0.85, 1.0, 0.4], -1.0, 96.0);
        self.gl.depth_mask(true);
        self.gl.enable(Capability::Blend, false);
    }
}
