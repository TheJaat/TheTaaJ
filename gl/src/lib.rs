//! A software rasteriser (K230): the part of OpenGL ES 2 a program needs
//! to draw 3-D into a window - triangles (lists, strips, fans; indexed
//! or not), depth testing, blending, face culling, a viewport and a
//! scissor, textures (nearest or bilinear, repeated or clamped) - with
//! a fixed set of shaders in place of GLSL (`Shader`): what GL ES 2's
//! simplest programs are, written once in Rust. Everything a GPU does
//! is here, on the CPU: a vertex stage (`Uniforms::matrix`), clipping
//! to the near and far planes, the divide by w and the viewport,
//! rasterising by edge functions with the top-left rule (a pixel on an
//! edge two triangles share is drawn once), perspective-correct
//! varyings, the depth and blend stages. It draws into its own
//! `Target` - 0x00RRGGBB pixels and f32 depths - which a program copies
//! into its window's buffer (`Target::copy_to`).
//!
//! What is not here, and where it goes (docs/gl.md): GLSL compiled at
//! run time (a shader compiler; the fixed set covers the demos), the
//! C API (`glDrawArrays`... as a library over this, for ports), and the
//! GPU: Mesa's llvmpipe and virgl/venus over virtio-gpu, then Vulkan.
//! No machine in it: tested on the host against reference images.

#![no_std]

extern crate alloc;

pub mod es2;
pub mod math;
pub mod program;
pub mod scene;

use alloc::vec;
use alloc::vec::Vec;
use math::{ceil, dot, floor, Mat4};
pub use program::{Attributes, Program, Samplers, Varyings, ATTRIBUTES_MAX, VARYINGS_MAX};

/// What is drawn: triangles, as GL_TRIANGLES, GL_TRIANGLE_STRIP and
/// GL_TRIANGLE_FAN.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Primitive {
    Triangles,
    Strip,
    Fan,
}

/// The shaders there are - GL ES 2's commonest programs, fixed:
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shader {
    /// The vertices' colours, blended across the triangle, times `tint`.
    Colour,
    /// The texture, times `tint` (a sprite, a picture).
    Texture,
    /// The texture times the vertices' colours (and `tint`).
    TextureColour,
    /// Lit, per vertex (Gouraud): the vertices' colours - and the
    /// texture, if there is one - times `ambient` plus the light's
    /// diffuse share, from each normal turned by `Uniforms::model`.
    Lit,
}

/// GL's depth functions: when a fragment's depth passes against the
/// depth already there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    Never,
    Less,
    LessEqual,
    Equal,
    Greater,
    Always,
}

/// The blends there are: glBlendFunc's commonest pairs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Blend {
    /// The fragment replaces what is there.
    Off,
    /// GL_SRC_ALPHA, GL_ONE_MINUS_SRC_ALPHA: see-through.
    Alpha,
    /// GL_ONE, GL_ONE_MINUS_SRC_ALPHA: colours already multiplied by
    /// their alpha.
    Premultiplied,
    /// GL_ONE, GL_ONE: added (light, fire).
    Add,
    /// Any glBlendFunc pair (gl-2): the source's factor, the
    /// destination's. The target keeps no alpha, so the destination's
    /// alpha is 1, as a window's opaque pixels are.
    Factors(Factor, Factor),
}

/// glBlendFunc's factors, GL ES 2's whole list but the constant colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Factor {
    Zero,
    One,
    SrcColour,
    OneMinusSrcColour,
    DstColour,
    OneMinusDstColour,
    SrcAlpha,
    OneMinusSrcAlpha,
    DstAlpha,
    OneMinusDstAlpha,
    /// min(source alpha, 1 - destination alpha): with no destination
    /// alpha, 0 - as GL gives on a target without alpha bits.
    SrcAlphaSaturate,
}

impl Factor {
    /// The factor for channel `i` (0..3 the colour), of source `s` and
    /// destination `d`, with alphas `sa` and 1.
    fn of(self, s: f32, d: f32, sa: f32) -> f32 {
        match self {
            Factor::Zero => 0.0,
            Factor::One => 1.0,
            Factor::SrcColour => s,
            Factor::OneMinusSrcColour => 1.0 - s,
            Factor::DstColour => d,
            Factor::OneMinusDstColour => 1.0 - d,
            Factor::SrcAlpha => sa,
            Factor::OneMinusSrcAlpha => 1.0 - sa,
            Factor::DstAlpha => 1.0,
            Factor::OneMinusDstAlpha | Factor::SrcAlphaSaturate => 0.0,
        }
    }
}

/// Which faces are not drawn (glCullFace), counter-clockwise ones being
/// the front (glFrontFace's default).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cull {
    None,
    Back,
    Front,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    Nearest,
    Linear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrap {
    Repeat,
    Clamp,
}

/// A texture: texels 0xAARRGGBB, rows top first (as a picture is; t = 0
/// is its top row, as GL's is after a picture is loaded upside down).
pub struct Texture {
    pub width: u32,
    pub height: u32,
    pub texels: Vec<u32>,
    pub filter: Filter,
    pub wrap: Wrap,
}

fn unpack(texel: u32) -> [f32; 4] {
    let c = |shift: u32| ((texel >> shift) & 0xFF) as f32 / 255.0;
    [c(16), c(8), c(0), c(24)]
}

impl Texture {
    /// None if `texels` is not width x height.
    pub fn new(width: u32, height: u32, texels: Vec<u32>) -> Option<Texture> {
        (width > 0 && height > 0 && texels.len() == width as usize * height as usize).then_some(Texture { width, height, texels, filter: Filter::Linear, wrap: Wrap::Repeat })
    }

    fn texel(&self, x: i32, y: i32) -> [f32; 4] {
        let (w, h) = (self.width as i32, self.height as i32);
        let (x, y) = match self.wrap {
            Wrap::Repeat => (x.rem_euclid(w), y.rem_euclid(h)),
            Wrap::Clamp => (x.clamp(0, w - 1), y.clamp(0, h - 1)),
        };
        unpack(self.texels[y as usize * self.width as usize + x as usize])
    }

    /// The colour at (s, t), 0..1 across it.
    pub fn sample(&self, s: f32, t: f32) -> [f32; 4] {
        if !(s.is_finite() && t.is_finite()) {
            return [0.0; 4];
        }
        // Far outside, brought back near: the same texel when repeated;
        // an edge's when clamped - without overflowing an i32.
        let (s, t) = (s.clamp(-1e6, 1e6), t.clamp(-1e6, 1e6));
        let (u, v) = (s * self.width as f32, t * self.height as f32);
        match self.filter {
            Filter::Nearest => self.texel(floor(u), floor(v)),
            Filter::Linear => {
                let (u, v) = (u - 0.5, v - 0.5);
                let (x, y) = (floor(u), floor(v));
                let (fx, fy) = (u - x as f32, v - y as f32);
                let (a, b, c, d) = (self.texel(x, y), self.texel(x + 1, y), self.texel(x, y + 1), self.texel(x + 1, y + 1));
                let mut out = [0.0; 4];
                for i in 0..4 {
                    let top = a[i] + (b[i] - a[i]) * fx;
                    let bottom = c[i] + (d[i] - c[i]) * fx;
                    out[i] = top + (bottom - top) * fy;
                }
                out
            }
        }
    }
}

/// A vertex: what GL ES 2 programs give as attributes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    pub position: [f32; 3],
    /// Red, green, blue, alpha, 0..1.
    pub colour: [f32; 4],
    /// Where in the texture: s, t.
    pub uv: [f32; 2],
    pub normal: [f32; 3],
}

impl Vertex {
    pub const fn new(position: [f32; 3], colour: [f32; 4]) -> Vertex {
        Vertex { position, colour, uv: [0.0; 2], normal: [0.0, 0.0, 1.0] }
    }
}

/// A shader's uniforms.
#[derive(Clone, Copy)]
pub struct Uniforms<'t> {
    /// Model to clip space: projection x view x model.
    pub matrix: Mat4,
    /// Model to world, for the normals (`Shader::Lit`).
    pub model: Mat4,
    pub tint: [f32; 4],
    pub texture: Option<&'t Texture>,
    /// Towards the light, in world space (`Shader::Lit`).
    pub light: [f32; 3],
    /// How much light there is where the light does not reach, 0..1.
    pub ambient: f32,
}

impl Default for Uniforms<'_> {
    fn default() -> Self {
        Uniforms { matrix: Mat4::IDENTITY, model: Mat4::IDENTITY, tint: [1.0; 4], texture: None, light: [0.0, 0.0, 1.0], ambient: 0.25 }
    }
}

/// Where the pixels go: 0x00RRGGBB, rows top first, and a depth per
/// pixel (0 near, 1 far, as glDepthRange's default).
pub struct Target {
    pub width: u32,
    pub height: u32,
    pub colour: Vec<u32>,
    pub depth: Vec<f32>,
}

impl Target {
    pub fn new(width: u32, height: u32) -> Target {
        let n = width as usize * height as usize;
        Target { width, height, colour: vec![0; n], depth: vec![1.0; n] }
    }

    pub fn pixel(&self, x: u32, y: u32) -> u32 {
        self.colour[y as usize * self.width as usize + x as usize]
    }

    /// Into a window's pixels, `stride` of them a row, each made by
    /// `pixel` from red, green and blue (the window's format).
    pub fn copy_to(&self, out: &mut [u32], stride: usize, pixel: impl Fn(u8, u8, u8) -> u32) {
        for (y, row) in self.colour.chunks_exact(self.width as usize).enumerate() {
            let Some(line) = out.get_mut(y * stride..y * stride + row.len()) else { break };
            for (o, &c) in line.iter_mut().zip(row) {
                *o = pixel((c >> 16) as u8, (c >> 8) as u8, c as u8);
            }
        }
    }
}

/// What was drawn, for a program to show and a test to check.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Triangles given.
    pub triangles: u64,
    /// Not drawn: facing away (culling), or with no area.
    pub culled: u64,
    /// Cut by the near or far plane (drawn in part), and wholly outside.
    pub clipped: u64,
    pub outside: u64,
    /// Pixels a triangle covered, and those that passed the depth test
    /// and were written.
    pub fragments: u64,
    pub written: u64,
    /// Left by the fragment shader (`discard`, gl-2).
    pub discarded: u64,
}

/// GL's state, and what it draws into.
pub struct Context {
    pub target: Target,
    pub depth_test: Depth,
    pub depth_write: bool,
    pub blend: Blend,
    pub cull: Cull,
    /// x, y (from the top left), width, height.
    pub viewport: (i32, i32, u32, u32),
    pub scissor: Option<(i32, i32, u32, u32)>,
    pub stats: Stats,
}

/// A vertex after the vertex stage: in clip space, with what is blended
/// across the triangle.
#[derive(Clone, Copy, Debug)]
struct Varying {
    clip: [f32; 4],
    v: Varyings,
}

impl Varying {
    fn mix(&self, other: &Varying, t: f32, n: usize) -> Varying {
        let m = |a: f32, b: f32| a + (b - a) * t;
        let mut v = [0.0; VARYINGS_MAX];
        for (k, out) in v.iter_mut().enumerate().take(n) {
            *out = m(self.v[k], other.v[k]);
        }
        Varying { clip: [m(self.clip[0], other.clip[0]), m(self.clip[1], other.clip[1]), m(self.clip[2], other.clip[2]), m(self.clip[3], other.clip[3])], v }
    }
}

/// A vertex on the screen: its pixel position, depth 0..1, 1/w, and its
/// varyings divided by w (for perspective-correct blending).
#[derive(Clone, Copy)]
struct Screen {
    x: f32,
    y: f32,
    z: f32,
    w: f32,
    v: Varyings,
}

/// The most corners a triangle has after being cut by two planes.
const CLIPPED_MAX: usize = 5;

fn passes(test: Depth, z: f32, there: f32) -> bool {
    match test {
        Depth::Never => false,
        Depth::Less => z < there,
        Depth::LessEqual => z <= there,
        Depth::Equal => z == there,
        Depth::Greater => z > there,
        Depth::Always => true,
    }
}

fn channel(c: f32) -> u32 {
    (c.clamp(0.0, 1.0) * 255.0 + 0.5) as u32
}


/// gl-1's fixed shaders, as a program: what `Context::draw` draws with.
/// Its attributes are `Vertex`'s (position, colour, uv, normal); its
/// varyings the colour (lit, for `Lit`) and the uv.
struct Fixed<'u> {
    shader: Shader,
    uniforms: &'u Uniforms<'u>,
}

impl Program for Fixed<'_> {
    fn attributes(&self) -> &[&'static str] {
        &["position", "colour", "uv", "normal"]
    }

    fn uniforms(&self) -> &[(&'static str, usize)] {
        &[]
    }

    fn set_uniform(&mut self, _: usize, _: &[f32]) {}

    fn varyings(&self) -> usize {
        6
    }

    fn vertex(&self, a: &Attributes, out: &mut Varyings) -> [f32; 4] {
        let uniforms = self.uniforms;
        let clip = uniforms.matrix.transform([a[0][0], a[0][1], a[0][2], 1.0]);
        let mut colour = a[1];
        if self.shader == Shader::Lit {
            let normal = uniforms.model.turn([a[3][0], a[3][1], a[3][2]]);
            let light = math::normalise(uniforms.light);
            let lit = uniforms.ambient + (1.0 - uniforms.ambient) * dot(normal, light).max(0.0);
            for c in &mut colour[..3] {
                *c *= lit;
            }
        }
        out[..4].copy_from_slice(&colour);
        out[4] = a[2][0];
        out[5] = a[2][1];
        clip
    }

    fn fragment(&self, v: &Varyings, samplers: &Samplers) -> Option<[f32; 4]> {
        let colour = [v[0], v[1], v[2], v[3]];
        // No texture bound: white, as gl-1 drew it.
        let texture = || if samplers.units.first().copied().flatten().is_some() { samplers.sample(0, v[4], v[5]) } else { [1.0; 4] };
        let mut out = match self.shader {
            Shader::Colour => colour,
            Shader::Texture => texture(),
            Shader::TextureColour | Shader::Lit => {
                let t = texture();
                [t[0] * colour[0], t[1] * colour[1], t[2] * colour[2], t[3] * colour[3]]
            }
        };
        for (o, tint) in out.iter_mut().zip(self.uniforms.tint) {
            *o *= tint;
        }
        Some(out)
    }
}

impl Context {
    pub fn new(width: u32, height: u32) -> Context {
        Context { target: Target::new(width, height), depth_test: Depth::Less, depth_write: true, blend: Blend::Off, cull: Cull::None, viewport: (0, 0, width, height), scissor: None, stats: Stats::default() }
    }

    /// glClear of colour and depth (inside the scissor, as GL's is).
    pub fn clear(&mut self, colour: [f32; 4], depth: f32) {
        self.clear_only(Some(colour), Some(depth));
    }

    /// glClear with GL_COLOR_BUFFER_BIT, GL_DEPTH_BUFFER_BIT or both.
    pub fn clear_only(&mut self, colour: Option<[f32; 4]>, depth: Option<f32>) {
        let pixel = colour.map(|colour| (channel(colour[0]) << 16) | (channel(colour[1]) << 8) | channel(colour[2]));
        let (x0, y0, x1, y1) = self.bounds();
        let width = self.target.width as usize;
        for y in y0..y1 {
            let row = y as usize * width;
            if let Some(pixel) = pixel {
                self.target.colour[row + x0 as usize..row + x1 as usize].fill(pixel);
            }
            if let Some(depth) = depth {
                self.target.depth[row + x0 as usize..row + x1 as usize].fill(depth);
            }
        }
    }

    /// The pixels that may be drawn: the target, the viewport and the
    /// scissor, as x0, y0, x1, y1 (the ends not included).
    fn bounds(&self) -> (i32, i32, i32, i32) {
        let (mut x0, mut y0, mut x1, mut y1) = (0, 0, self.target.width as i32, self.target.height as i32);
        let (vx, vy, vw, vh) = self.viewport;
        for (x, y, w, h) in [Some((vx, vy, vw, vh)), self.scissor].into_iter().flatten() {
            x0 = x0.max(x);
            y0 = y0.max(y);
            x1 = x1.min(x.saturating_add(w as i32));
            y1 = y1.min(y.saturating_add(h as i32));
        }
        (x0, y0, x1.max(x0), y1.max(y0))
    }

    /// glDrawArrays (`indices` None) or glDrawElements: the triangles of
    /// `vertices` drawn with `shader`. An index past the vertices ends
    /// the draw there (GL's robust access: never a read outside).
    pub fn draw(&mut self, shader: Shader, uniforms: &Uniforms, primitive: Primitive, vertices: &[Vertex], indices: Option<&[u16]>) {
        let fixed = Fixed { shader, uniforms };
        let units = [uniforms.texture.filter(|_| shader != Shader::Colour)];
        let samplers = Samplers { units: &units };
        self.draw_program(&fixed, &samplers, primitive, vertices.len(), indices, |n, a| {
            let v = &vertices[n];
            a[0] = [v.position[0], v.position[1], v.position[2], 1.0];
            a[1] = v.colour;
            a[2] = [v.uv[0], v.uv[1], 0.0, 1.0];
            a[3] = [v.normal[0], v.normal[1], v.normal[2], 0.0];
        });
    }

    /// The triangles of `vertices` vertices (by index, if `indices`)
    /// drawn with `program` (gl-2): `fetch(n, attributes)` gives vertex
    /// n's attributes. An index past the vertices ends the draw there.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_program<P: Program + ?Sized>(&mut self, program: &P, samplers: &Samplers, primitive: Primitive, vertices: usize, indices: Option<&[u16]>, fetch: impl Fn(usize, &mut Attributes)) {
        let count = indices.map_or(vertices, <[u16]>::len);
        let n_varyings = program.varyings().min(VARYINGS_MAX);
        let index = |n: usize| -> Option<usize> {
            let i = match indices {
                Some(indices) => usize::from(indices[n]),
                None => n,
            };
            (i < vertices).then_some(i)
        };
        let shade = |i: usize| -> Varying {
            let mut a = [[0.0, 0.0, 0.0, 1.0]; ATTRIBUTES_MAX];
            fetch(i, &mut a);
            let mut v = [0.0; VARYINGS_MAX];
            let clip = program.vertex(&a, &mut v);
            Varying { clip, v }
        };
        let triangles = match primitive {
            Primitive::Triangles => count / 3,
            Primitive::Strip | Primitive::Fan => count.saturating_sub(2),
        };
        for n in 0..triangles {
            let corners = match primitive {
                Primitive::Triangles => [3 * n, 3 * n + 1, 3 * n + 2],
                // Every other triangle of a strip turned back, so that all
                // keep the first one's winding.
                Primitive::Strip if n % 2 == 1 => [n + 1, n, n + 2],
                Primitive::Strip => [n, n + 1, n + 2],
                Primitive::Fan => [0, n + 1, n + 2],
            };
            let (Some(a), Some(b), Some(c)) = (index(corners[0]), index(corners[1]), index(corners[2])) else { return };
            let triangle = [shade(a), shade(b), shade(c)];
            self.stats.triangles += 1;
            self.triangle(program, samplers, n_varyings, triangle);
        }
    }

    /// A triangle cut to the near and far planes (-w <= z <= w), then
    /// each piece rasterised. Left, right, top and bottom are not cut:
    /// the rasteriser keeps to the bounds, as a guard band does.
    fn triangle<P: Program + ?Sized>(&mut self, program: &P, samplers: &Samplers, n: usize, triangle: [Varying; 3]) {
        let inside = |v: &Varying, plane: f32| plane * v.clip[2] <= v.clip[3];
        if triangle.iter().all(|v| inside(v, 1.0) && inside(v, -1.0) && v.clip[3] > 0.0) {
            return self.raster(program, samplers, n, &triangle);
        }
        let mut polygon = [triangle[0]; CLIPPED_MAX];
        polygon[..3].copy_from_slice(&triangle);
        let mut count = 3;
        // z >= -w (near), then z <= w (far): each cut adds a corner at most.
        for plane in [-1.0f32, 1.0] {
            let mut out = [triangle[0]; CLIPPED_MAX];
            let mut k = 0;
            let distance = |v: &Varying| v.clip[3] - plane * v.clip[2];
            for i in 0..count {
                let (a, b) = (&polygon[i], &polygon[(i + 1) % count]);
                let (da, db) = (distance(a), distance(b));
                if da >= 0.0 && k < CLIPPED_MAX {
                    out[k] = *a;
                    k += 1;
                }
                if (da >= 0.0) != (db >= 0.0) && k < CLIPPED_MAX {
                    out[k] = a.mix(b, da / (da - db), n);
                    k += 1;
                }
            }
            polygon = out;
            count = k;
            if count < 3 {
                self.stats.outside += 1;
                return;
            }
        }
        self.stats.clipped += 1;
        for i in 1..count - 1 {
            // Behind the eye (w <= 0) after the near cut only by rounding.
            if [polygon[0], polygon[i], polygon[i + 1]].iter().any(|v| v.clip[3] <= 0.0) {
                continue;
            }
            self.raster(program, samplers, n, &[polygon[0], polygon[i], polygon[i + 1]]);
        }
    }

    /// The divide by w and the viewport.
    fn screen(&self, v: &Varying, n: usize) -> Screen {
        let w = 1.0 / v.clip[3];
        let (vx, vy, vw, vh) = self.viewport;
        let mut out = [0.0; VARYINGS_MAX];
        for (o, value) in out.iter_mut().zip(&v.v).take(n) {
            *o = value * w;
        }
        Screen {
            x: vx as f32 + (v.clip[0] * w + 1.0) * 0.5 * vw as f32,
            y: vy as f32 + (1.0 - v.clip[1] * w) * 0.5 * vh as f32,
            z: (v.clip[2] * w + 1.0) * 0.5,
            w,
            v: out,
        }
    }

    fn raster<P: Program + ?Sized>(&mut self, program: &P, samplers: &Samplers, n: usize, triangle: &[Varying; 3]) {
        let [a, mut b, mut c] = [self.screen(&triangle[0], n), self.screen(&triangle[1], n), self.screen(&triangle[2], n)];
        // Twice the area; on the screen y grows down, so a triangle
        // counter-clockwise in GL's y-up space has a negative one here.
        let area = (b.x - a.x) * (c.y - a.y) - (c.x - a.x) * (b.y - a.y);
        if !(area.is_finite() && area != 0.0) {
            self.stats.culled += 1;
            return;
        }
        let front = area < 0.0;
        if (self.cull == Cull::Back && !front) || (self.cull == Cull::Front && front) {
            self.stats.culled += 1;
            return;
        }
        // One winding from here on: b and c swapped for the other.
        if area < 0.0 {
            core::mem::swap(&mut b, &mut c);
        }
        let area = area.abs();
        // Multiplied by, not divided by, once a pixel (gl-2: a division
        // costs what a dozen multiplications do).
        let per_area = 1.0 / area;
        let (x0, y0, x1, y1) = self.bounds();
        let left = floor(a.x.min(b.x).min(c.x)).max(x0);
        let right = ceil(a.x.max(b.x).max(c.x)).min(x1);
        let top = floor(a.y.min(b.y).min(c.y)).max(y0);
        let bottom = ceil(a.y.max(b.y).max(c.y)).min(y1);
        if left >= right || top >= bottom {
            self.stats.outside += 1;
            return;
        }
        // The edge functions: e(x, y) = A x + B y + C, positive inside.
        // The top-left rule: a pixel centre exactly on an edge is drawn
        // only for a top edge (flat, the triangle below it) or a left one
        // - so that of two triangles sharing an edge, one draws it.
        let edge = |p: &Screen, q: &Screen| {
            let (ea, eb) = (p.y - q.y, q.x - p.x);
            let ec = p.x * q.y - p.y * q.x;
            let top_left = (ea == 0.0 && eb > 0.0) || ea > 0.0;
            (ea, eb, ec, top_left)
        };
        // Wound as above, so that e > 0 is inside: from b to c is the
        // edge opposite a, and its function a's weight.
        let edges = [edge(&b, &c), edge(&c, &a), edge(&a, &b)];
        let corners = [a, b, c];
        let width = self.target.width as usize;
        for y in top..bottom {
            let py = y as f32 + 0.5;
            for x in left..right {
                let px = x as f32 + 0.5;
                let mut weights = [0.0f32; 3];
                let mut covered = true;
                for (k, &(ea, eb, ec, top_left)) in edges.iter().enumerate() {
                    let e = ea * px + eb * py + ec;
                    if e < 0.0 || (e == 0.0 && !top_left) {
                        covered = false;
                        break;
                    }
                    weights[k] = e * per_area;
                }
                if !covered {
                    continue;
                }
                self.stats.fragments += 1;
                let at = y as usize * width + x as usize;
                let z = weights[0] * corners[0].z + weights[1] * corners[1].z + weights[2] * corners[2].z;
                // The depth test before the fragment shader (early z): a
                // hidden fragment is never shaded.
                if !passes(self.depth_test, z, self.target.depth[at]) {
                    continue;
                }
                // Perspective-correct: each varying/w and 1/w blended
                // across the screen, then divided.
                let w = 1.0 / (weights[0] * corners[0].w + weights[1] * corners[1].w + weights[2] * corners[2].w);
                let (w0, w1, w2) = (weights[0] * w, weights[1] * w, weights[2] * w);
                let mut v = [0.0; VARYINGS_MAX];
                for (k, out) in v.iter_mut().enumerate().take(n) {
                    *out = w0 * corners[0].v[k] + w1 * corners[1].v[k] + w2 * corners[2].v[k];
                }
                match program.fragment(&v, samplers) {
                    Some(colour) => self.write(at, colour, z),
                    None => self.stats.discarded += 1,
                }
            }
        }
    }

    /// The blend and the writes.
    fn write(&mut self, at: usize, colour: [f32; 4], z: f32) {
        let there = self.target.colour[at];
        let old = [((there >> 16) & 0xFF) as f32 / 255.0, ((there >> 8) & 0xFF) as f32 / 255.0, (there & 0xFF) as f32 / 255.0];
        let alpha = colour[3].clamp(0.0, 1.0);
        let mix = |i: usize| match self.blend {
            Blend::Off => colour[i],
            Blend::Alpha => colour[i] * alpha + old[i] * (1.0 - alpha),
            Blend::Premultiplied => colour[i] + old[i] * (1.0 - alpha),
            Blend::Add => colour[i] + old[i],
            Blend::Factors(source, destination) => colour[i] * source.of(colour[i], old[i], alpha) + old[i] * destination.of(colour[i], old[i], alpha),
        };
        self.target.colour[at] = (channel(mix(0)) << 16) | (channel(mix(1)) << 8) | channel(mix(2));
        if self.depth_write {
            self.target.depth[at] = z;
        }
        self.stats.written += 1;
    }
}

/// The demo's cube (`gldemo`, and a reference image): six faces of two
/// triangles, each face its colour and normal, the texture across each.
pub fn cube() -> Vec<Vertex> {
    let faces: [([f32; 3], [f32; 3], [f32; 3], [f32; 4]); 6] = [
        // normal, right, up, colour
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.55, 0.2, 1.0]),
        ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.3, 0.6, 1.0, 1.0]),
        ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [0.4, 0.9, 0.4, 1.0]),
        ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [0.95, 0.85, 0.3, 1.0]),
        ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.85, 0.4, 0.85, 1.0]),
        ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.9, 0.9, 0.9, 1.0]),
    ];
    let mut out = Vec::with_capacity(36);
    for (n, r, u, colour) in faces {
        let corner = |sr: f32, su: f32, uv: [f32; 2]| Vertex { position: [n[0] + sr * r[0] + su * u[0], n[1] + sr * r[1] + su * u[1], n[2] + sr * r[2] + su * u[2]], colour, uv, normal: n };
        let (bl, br, tr, tl) = (corner(-1.0, -1.0, [0.0, 1.0]), corner(1.0, -1.0, [1.0, 1.0]), corner(1.0, 1.0, [1.0, 0.0]), corner(-1.0, 1.0, [0.0, 0.0]));
        out.extend_from_slice(&[bl, br, tr, bl, tr, tl]);
    }
    out
}

/// A checkerboard, `squares` across, of two colours: the demo's texture.
pub fn checkerboard(size: u32, squares: u32, a: u32, b: u32) -> Texture {
    let cell = (size / squares.max(1)).max(1);
    let texels = (0..size * size).map(|i| if ((i % size) / cell + (i / size) / cell) % 2 == 0 { a } else { b }).collect();
    Texture { width: size, height: size, texels, filter: Filter::Nearest, wrap: Wrap::Repeat }
}
