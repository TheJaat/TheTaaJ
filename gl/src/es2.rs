//! GL ES 2's API over the rasteriser (gl-2): names for buffers, textures
//! and programs, vertex attribute arrays, uniforms by location, the
//! enable bits, and GL's error flag - the calls a GL ES 2 program makes,
//! one method each (`glDrawArrays` is `Gl::draw_arrays`), so that code
//! written to GL ES 2 moves here call for call.
//!
//! Where it differs from GL ES 2, and why:
//! - **Programs are Rust** (`Program`; program.rs says why): `create_program`
//!   takes one in place of glCreateShader/glShaderSource/glCompileShader/
//!   glAttachShader/glLinkProgram.
//! - **Attributes are floats** (GL_FLOAT): `buffer_data` takes f32s;
//!   strides and offsets are in bytes as GL's are, multiples of 4.
//! - **No mipmaps**, no cube maps, no framebuffer objects, no stencil:
//!   what the demos need is here; the rest is Mesa's (docs/gl.md).
//! - **Out-of-range reads end the draw** (robust access), never a read
//!   outside a buffer.
//!
//! Names start at 1; 0 is none, as GL's.

use alloc::boxed::Box;
use alloc::vec::Vec;

use crate::program::{Attributes, Program, Samplers, ATTRIBUTES_MAX};
use crate::{Blend, Context, Cull, Depth, Factor, Filter, Primitive, Texture, Wrap};

/// glGetError's values but GL_NO_ERROR (which is None).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    InvalidEnum,
    InvalidValue,
    InvalidOperation,
}

/// glEnable's capabilities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capability {
    DepthTest,
    Blend,
    CullFace,
    ScissorTest,
}

/// The texture units there are (GL ES 2 promises 8).
pub const UNITS: usize = 8;

/// One attribute's array (glVertexAttribPointer), or its constant value
/// when the array is off (glVertexAttrib4f).
#[derive(Clone, Copy)]
struct Array {
    buffer: u32,
    size: usize,
    /// In floats; the size when given as 0 (packed).
    stride: usize,
    offset: usize,
    enabled: bool,
    constant: [f32; 4],
}

const ARRAY_OFF: Array = Array { buffer: 0, size: 4, stride: 4, offset: 0, enabled: false, constant: [0.0, 0.0, 0.0, 1.0] };

/// A GL ES 2 context: the rasteriser's `Context`, and the objects and
/// state GL ES 2's calls name.
pub struct Gl {
    pub context: Context,
    buffers: Vec<Option<Vec<f32>>>,
    textures: Vec<Option<Texture>>,
    programs: Vec<Option<Box<dyn Program>>>,
    array_buffer: u32,
    arrays: [Array; ATTRIBUTES_MAX],
    units: [u32; UNITS],
    active: usize,
    current: u32,
    clear_colour: [f32; 4],
    clear_depth: f32,
    depth_on: bool,
    depth_func: Depth,
    depth_mask: bool,
    blend_on: bool,
    blend: (Factor, Factor),
    cull_on: bool,
    cull: Cull,
    scissor_on: bool,
    scissor: (i32, i32, u32, u32),
    error: Option<Error>,
}

/// GL's object names: index + 1 into a list, 0 never one.
fn get<T>(list: &[Option<T>], name: u32) -> Option<&T> {
    list.get((name as usize).wrapping_sub(1))?.as_ref()
}

fn get_mut<T>(list: &mut [Option<T>], name: u32) -> Option<&mut T> {
    list.get_mut((name as usize).wrapping_sub(1))?.as_mut()
}

fn add<T>(list: &mut Vec<Option<T>>, object: T) -> u32 {
    list.push(Some(object));
    list.len() as u32
}

impl Gl {
    /// A context drawing into a width x height target, GL's defaults set:
    /// depth test, blending, culling and the scissor off.
    pub fn new(width: u32, height: u32) -> Gl {
        Gl {
            context: Context::new(width, height),
            buffers: Vec::new(),
            textures: Vec::new(),
            programs: Vec::new(),
            array_buffer: 0,
            arrays: [ARRAY_OFF; ATTRIBUTES_MAX],
            units: [0; UNITS],
            active: 0,
            current: 0,
            clear_colour: [0.0; 4],
            clear_depth: 1.0,
            depth_on: false,
            depth_func: Depth::Less,
            depth_mask: true,
            blend_on: false,
            blend: (Factor::One, Factor::Zero),
            cull_on: false,
            cull: Cull::Back,
            scissor_on: false,
            scissor: (0, 0, width, height),
            error: None,
        }
    }

    /// glGetError: the first error since the last call, and cleared.
    pub fn get_error(&mut self) -> Option<Error> {
        self.error.take()
    }

    fn fail(&mut self, error: Error) {
        // GL keeps the first, until it is read.
        self.error.get_or_insert(error);
    }

    // Buffers.

    /// glGenBuffers, one.
    pub fn create_buffer(&mut self) -> u32 {
        add(&mut self.buffers, Vec::new())
    }

    /// glBindBuffer(GL_ARRAY_BUFFER, name): 0 unbinds.
    pub fn bind_buffer(&mut self, name: u32) {
        if name != 0 && get(&self.buffers, name).is_none() {
            return self.fail(Error::InvalidOperation);
        }
        self.array_buffer = name;
    }

    /// glBufferData into the bound buffer.
    pub fn buffer_data(&mut self, data: &[f32]) {
        match get_mut(&mut self.buffers, self.array_buffer) {
            Some(buffer) => *buffer = data.to_vec(),
            None => self.fail(Error::InvalidOperation),
        }
    }

    /// glDeleteBuffers, one: an array still naming it reads nothing (a
    /// draw from it ends at once).
    pub fn delete_buffer(&mut self, name: u32) {
        if let Some(slot) = self.buffers.get_mut((name as usize).wrapping_sub(1)) {
            *slot = None;
        }
        if self.array_buffer == name {
            self.array_buffer = 0;
        }
    }

    // Vertex arrays.

    /// glVertexAttribPointer(location, size, GL_FLOAT, GL_FALSE, stride,
    /// offset), from the bound buffer; stride and offset in bytes.
    pub fn vertex_attrib_pointer(&mut self, location: usize, size: usize, stride: usize, offset: usize) {
        if location >= ATTRIBUTES_MAX || !(1..=4).contains(&size) || stride % 4 != 0 || offset % 4 != 0 {
            return self.fail(Error::InvalidValue);
        }
        if self.array_buffer == 0 {
            // GL ES 2 allows client memory here; this one does not.
            return self.fail(Error::InvalidOperation);
        }
        let array = &mut self.arrays[location];
        array.buffer = self.array_buffer;
        array.size = size;
        array.stride = if stride == 0 { size } else { stride / 4 };
        array.offset = offset / 4;
    }

    /// glEnableVertexAttribArray (`on`) / glDisableVertexAttribArray.
    pub fn enable_vertex_attrib_array(&mut self, location: usize, on: bool) {
        match self.arrays.get_mut(location) {
            Some(array) => array.enabled = on,
            None => self.fail(Error::InvalidValue),
        }
    }

    /// glVertexAttrib4f: the value of an attribute whose array is off.
    pub fn vertex_attrib(&mut self, location: usize, value: [f32; 4]) {
        match self.arrays.get_mut(location) {
            Some(array) => array.constant = value,
            None => self.fail(Error::InvalidValue),
        }
    }

    // Textures.

    /// glGenTextures, one.
    pub fn create_texture(&mut self) -> u32 {
        add(&mut self.textures, Texture { width: 0, height: 0, texels: Vec::new(), filter: Filter::Linear, wrap: Wrap::Repeat })
    }

    /// glActiveTexture(GL_TEXTURE0 + unit).
    pub fn active_texture(&mut self, unit: usize) {
        if unit >= UNITS {
            return self.fail(Error::InvalidEnum);
        }
        self.active = unit;
    }

    /// glBindTexture(GL_TEXTURE_2D, name) on the active unit.
    pub fn bind_texture(&mut self, name: u32) {
        if name != 0 && get(&self.textures, name).is_none() {
            return self.fail(Error::InvalidOperation);
        }
        self.units[self.active] = name;
    }

    fn bound(&mut self) -> Option<&mut Texture> {
        let name = self.units[self.active];
        if get(&self.textures, name).is_none() {
            self.fail(Error::InvalidOperation);
        }
        get_mut(&mut self.textures, name)
    }

    /// glTexImage2D(GL_TEXTURE_2D, 0, GL_RGBA, width, height, 0, GL_RGBA,
    /// GL_UNSIGNED_BYTE, rgba) into the bound texture: rows first to
    /// last, t = 0 the first, as GL's.
    pub fn tex_image_2d(&mut self, width: u32, height: u32, rgba: &[u8]) {
        if width == 0 || height == 0 || rgba.len() != width as usize * height as usize * 4 {
            return self.fail(Error::InvalidValue);
        }
        let texels = rgba.chunks_exact(4).map(|p| (u32::from(p[3]) << 24) | (u32::from(p[0]) << 16) | (u32::from(p[1]) << 8) | u32::from(p[2])).collect();
        if let Some(texture) = self.bound() {
            (texture.width, texture.height, texture.texels) = (width, height, texels);
        }
    }

    /// glTexParameteri's filters (min and mag alike: no mipmaps) and wrap
    /// (s and t alike), for the bound texture.
    pub fn tex_parameter(&mut self, filter: Filter, wrap: Wrap) {
        if let Some(texture) = self.bound() {
            (texture.filter, texture.wrap) = (filter, wrap);
        }
    }

    // Programs.

    /// In place of glCreateProgram and the shader calls: the program,
    /// linked, and its name.
    pub fn create_program(&mut self, program: Box<dyn Program>) -> u32 {
        add(&mut self.programs, program)
    }

    /// glUseProgram; 0 for none (nothing is drawn).
    pub fn use_program(&mut self, name: u32) {
        if name != 0 && get(&self.programs, name).is_none() {
            return self.fail(Error::InvalidOperation);
        }
        self.current = name;
    }

    /// glGetAttribLocation: -1 if the program has no such attribute.
    pub fn get_attrib_location(&self, program: u32, name: &str) -> i32 {
        get(&self.programs, program).and_then(|p| p.attributes().iter().position(|&a| a == name)).map_or(-1, |n| n as i32)
    }

    /// glGetUniformLocation: -1 if the program has no such uniform.
    pub fn get_uniform_location(&self, program: u32, name: &str) -> i32 {
        get(&self.programs, program).and_then(|p| p.uniforms().iter().position(|&(u, _)| u == name)).map_or(-1, |n| n as i32)
    }

    /// glUniform{1,2,3,4}f(v), glUniformMatrix4fv and glUniform1i (a
    /// sampler's unit, as a float) on the program in use: as many
    /// values as the uniform has. Location -1 is ignored, as GL's.
    pub fn uniform(&mut self, location: i32, values: &[f32]) {
        if location == -1 {
            return;
        }
        let Some(program) = get_mut(&mut self.programs, self.current) else { return self.fail(Error::InvalidOperation) };
        match usize::try_from(location).ok().and_then(|l| program.uniforms().get(l).map(|&(_, size)| (l, size))) {
            Some((l, size)) if size == values.len() => program.set_uniform(l, values),
            _ => self.fail(Error::InvalidOperation),
        }
    }

    // State.

    /// glEnable (`on`) / glDisable.
    pub fn enable(&mut self, capability: Capability, on: bool) {
        match capability {
            Capability::DepthTest => self.depth_on = on,
            Capability::Blend => self.blend_on = on,
            Capability::CullFace => self.cull_on = on,
            Capability::ScissorTest => self.scissor_on = on,
        }
    }

    pub fn depth_func(&mut self, func: Depth) {
        self.depth_func = func;
    }

    pub fn depth_mask(&mut self, write: bool) {
        self.depth_mask = write;
    }

    pub fn blend_func(&mut self, source: Factor, destination: Factor) {
        self.blend = (source, destination);
    }

    /// glCullFace: Back or Front (None is glDisable(GL_CULL_FACE)).
    pub fn cull_face(&mut self, face: Cull) {
        if face == Cull::None {
            return self.fail(Error::InvalidEnum);
        }
        self.cull = face;
    }

    /// GL's y counts from the bottom; the target's rows from the top.
    fn from_bottom(&self, x: i32, y: i32, width: u32, height: u32) -> (i32, i32, u32, u32) {
        (x, (self.context.target.height as i32).saturating_sub(y.saturating_add(height as i32)), width, height)
    }

    /// glViewport: x, y from the bottom left, as GL's.
    pub fn viewport(&mut self, x: i32, y: i32, width: u32, height: u32) {
        self.context.viewport = self.from_bottom(x, y, width, height);
    }

    /// glScissor: from the bottom left, as GL's.
    pub fn scissor(&mut self, x: i32, y: i32, width: u32, height: u32) {
        self.scissor = self.from_bottom(x, y, width, height);
    }

    pub fn clear_color(&mut self, colour: [f32; 4]) {
        self.clear_colour = colour;
    }

    pub fn clear_depth(&mut self, depth: f32) {
        self.clear_depth = depth.clamp(0.0, 1.0);
    }

    /// The enable bits into the rasteriser's state.
    fn apply(&mut self) {
        let c = &mut self.context;
        // GL: with the depth test off, depth is not written either.
        (c.depth_test, c.depth_write) = if self.depth_on { (self.depth_func, self.depth_mask) } else { (Depth::Always, false) };
        c.blend = if self.blend_on { Blend::Factors(self.blend.0, self.blend.1) } else { Blend::Off };
        c.cull = if self.cull_on { self.cull } else { Cull::None };
        c.scissor = self.scissor_on.then_some(self.scissor);
    }

    /// glClear(GL_COLOR_BUFFER_BIT | GL_DEPTH_BUFFER_BIT, as asked); the
    /// depth only if the depth mask allows, as GL's.
    pub fn clear(&mut self, colour: bool, depth: bool) {
        self.apply();
        let depth = (depth && self.depth_mask).then_some(self.clear_depth);
        self.context.clear_only(colour.then_some(self.clear_colour), depth);
    }

    // Drawing.

    /// glDrawArrays(mode, first, count).
    pub fn draw_arrays(&mut self, mode: Primitive, first: usize, count: usize) {
        self.draw(mode, first, count, None);
    }

    /// glDrawElements(mode, count, GL_UNSIGNED_SHORT, indices) - from
    /// memory, as GL ES 2 allows.
    pub fn draw_elements(&mut self, mode: Primitive, indices: &[u16]) {
        self.draw(mode, 0, usize::MAX, Some(indices));
    }

    fn draw(&mut self, mode: Primitive, first: usize, count: usize, indices: Option<&[u16]>) {
        self.apply();
        let Some(program) = get(&self.programs, self.current) else { return };
        // The arrays the program reads, each with its buffer: the
        // vertices there are is the fewest any of them holds.
        let mut arrays: [Option<(&[f32], Array)>; ATTRIBUTES_MAX] = [None; ATTRIBUTES_MAX];
        let mut available = usize::MAX;
        for (location, slot) in arrays.iter_mut().enumerate().take(program.attributes().len()) {
            let array = self.arrays[location];
            if !array.enabled {
                continue;
            }
            let data = get(&self.buffers, array.buffer).map_or(&[][..], Vec::as_slice);
            let fits = if data.len() < array.offset + array.size { 0 } else { (data.len() - array.offset - array.size) / array.stride.max(1) + 1 };
            available = available.min(fits);
            *slot = Some((data, array));
        }
        // glDrawArrays: vertices first.. of them, numbered from 0 for
        // the rasteriser; glDrawElements: all, by index.
        let (vertices, first) = match indices {
            Some(_) => (available, 0),
            None => (available.saturating_sub(first).min(count), first),
        };
        let constants: [[f32; 4]; ATTRIBUTES_MAX] = core::array::from_fn(|n| self.arrays[n].constant);
        let units: [Option<&Texture>; UNITS] = core::array::from_fn(|n| get(&self.textures, self.units[n]).filter(|t| t.width > 0));
        let samplers = Samplers { units: &units };
        self.context.draw_program(&**program, &samplers, mode, vertices, indices, |n, out: &mut Attributes| {
            for (location, slot) in arrays.iter().enumerate() {
                out[location] = match slot {
                    Some((data, array)) => {
                        let at = array.offset + (n + first) * array.stride;
                        let mut value = [0.0, 0.0, 0.0, 1.0];
                        value[..array.size].copy_from_slice(&data[at..at + array.size]);
                        value
                    }
                    None => constants[location],
                };
            }
        });
    }
}
