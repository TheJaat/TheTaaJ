//! Programs (gl-2): a vertex shader and a fragment shader, as GL ES 2's
//! are - but written in Rust and compiled with the program that draws,
//! not given as GLSL text at run time.
//!
//! Why this way, not an interpreter of a GLSL subset (docs/gl.md):
//! - **Fast:** a CPU rasteriser spends its time in the fragment shader,
//!   run once a pixel. Compiled with the rest, it is inlined and
//!   vectorised; an interpreter would decode the same instructions for
//!   every pixel and be ten to fifty times slower, where the budget is a
//!   few nanoseconds a fragment.
//! - **Safe:** no parser of shader text in the process, no new language
//!   to get wrong; a shader is checked by the Rust compiler like the code
//!   around it.
//! - **Not throwaway:** real GLSL, for programs ported from elsewhere,
//!   comes from Mesa (docs/gl.md, the first path after this). A GLSL
//!   subset of TheTaaJ's own would be neither GLSL nor fast.
//!
//! Behind GL ES 2's API (`es2`) a program is found by its attributes' and
//! uniforms' names (glGetAttribLocation, glGetUniformLocation), and its
//! uniforms set by location (glUniform*), as a GLSL program's are: code
//! written to GL ES 2 moves to it by swapping the shader sources for a
//! `Program`.

use crate::Texture;

/// The most floats a vertex shader may hand to the fragment shader (GL ES
/// 2 promises 8 vec4s; 16 floats is what this rasteriser carries).
pub const VARYINGS_MAX: usize = 16;

/// What the vertex shader writes and the fragment shader reads, blended
/// across the triangle (perspective-correct).
pub type Varyings = [f32; VARYINGS_MAX];

/// The most attributes a vertex has (GL ES 2 promises 8).
pub const ATTRIBUTES_MAX: usize = 8;

/// A vertex's attributes, by location: each a vec4, the parts not given
/// (0, 0, 0, 1) - as GL fills an attribute of fewer than four parts.
pub type Attributes = [[f32; 4]; ATTRIBUTES_MAX];

/// The textures bound to the units (glActiveTexture, glBindTexture), for
/// a fragment shader's samplers.
pub struct Samplers<'a> {
    pub units: &'a [Option<&'a Texture>],
}

impl Samplers<'_> {
    /// `texture2D(unit, (s, t))`: opaque black where nothing is bound, as
    /// GL ES 2 gives an incomplete texture.
    pub fn sample(&self, unit: usize, s: f32, t: f32) -> [f32; 4] {
        match self.units.get(unit).copied().flatten() {
            Some(texture) => texture.sample(s, t),
            None => [0.0, 0.0, 0.0, 1.0],
        }
    }
}

/// A linked GL ES 2 program.
pub trait Program {
    /// Its attributes: names, by location.
    fn attributes(&self) -> &[&'static str];
    /// Its uniforms: names and sizes in floats, by location.
    fn uniforms(&self) -> &[(&'static str, usize)];
    /// glUniform: `values` for the uniform at `location` (as many floats
    /// as it has; fewer are refused by the caller).
    fn set_uniform(&mut self, location: usize, values: &[f32]);
    /// How many floats of `Varyings` it writes.
    fn varyings(&self) -> usize;
    /// The vertex shader: a vertex's attributes to its clip-space
    /// position (`gl_Position`), its varyings written to `out`.
    fn vertex(&self, attributes: &Attributes, out: &mut Varyings) -> [f32; 4];
    /// The fragment shader: the blended varyings to a colour
    /// (`gl_FragColor`), or None to leave the pixel (`discard`).
    fn fragment(&self, varyings: &Varyings, samplers: &Samplers) -> Option<[f32; 4]>;
}
