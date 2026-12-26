//! What is drawn over a window composed on the host's GPU, on the GPU
//! (K229, k229-blend-1): the shadows of the windows above it and its own
//! resize grip - "shades", rectangles of one premultiplied colour laid
//! over the screen with blending - and the virgl words that draw them in
//! the driver's compositor context. Nothing here needs the device: it is
//! all tested on the build machine (the words through the driver's own
//! stream check, the corners through the arithmetic the host's GL does).
//!
//! Why rectangles of one colour and not a picture: k229-compose-1's
//! BLIT cannot blend (virglrenderer reads the BLIT's alpha_blend bit and
//! then ignores it - its blitter has no blend path), so whatever darkens
//! or is drawn over a GPU window must be a draw. The smallest draw is
//! two triangles a rectangle, their colour in the vertices: no texture,
//! no sampler, no upload of pixels. A shadow is a handful of such
//! rectangles (its alpha changes only with the distance from the
//! window's edge: equal runs, joined, gui::compose::shades) and the grip
//! a few dozen of one pixel. The display cuts them; the driver only
//! turns each into six vertices and draws them all at once.
//!
//! The blend is premultiplied "over": the screen's pixel becomes
//! `colour + screen * (1 - alpha)` - for a shadow (black, alpha a)
//! exactly the display's own `Format::mix(under, black, a)`, for the
//! grip (opaque) its colour. Drawn after the window's blits, in the
//! same stream, so in the GL's order.
//!
//! The pipeline - a blend, a rasterizer, a depth state that does
//! nothing, two TGSI shaders (the position and the colour passed
//! through: TheTaaJ compiles no shader, the host's virglrenderer turns
//! the text into GLSL), the vertices' layout, a surface of the screen's
//! resource - is made once in the compositor's context (`pipeline`), the
//! surface again when the screen's resource is made anew (`surface`).
//! Each batch then writes its vertices into the driver's vertex buffer
//! with RESOURCE_INLINE_WRITE, binds it all again (cheap, and nothing
//! is left to whatever state a stream before left) and draws (`draw`).

use crate::gpu::RECORD;
use crate::virgl::{ccmd, header, object};

/// A shade: `width` x `height` at (`x`, `y`) of the screen's resource,
/// in one premultiplied colour (`colour`: 0xAARRGGBB, its red, green and
/// blue already multiplied by its alpha - a shadow is `alpha << 24`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Shade {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub colour: u32,
}

/// The display's Shade record (gpu.idl), below compose's.
pub const MARK_SHADE: u32 = u32::MAX - 10;

/// The most shades a batch draws: past it they are dropped (counted),
/// and the screen there lacks a shadow or a grip - never shows a
/// window's stale memory. The display sends at most this many; a
/// shadow over a window is a few dozen, the grip about forty.
pub const SHADES_MAX: usize = 512;

/// A Shade record: x and y as two u16s, width and height as two u16s,
/// the colour. None if a side does not fit 16 bits (no screen is that
/// big: virgl's boxes and gui's sizes are less).
pub fn shade_record(s: &Shade) -> Option<[u8; RECORD]> {
    if [s.x, s.y, s.width, s.height].iter().any(|&v| v > 0xFFFF) {
        return None;
    }
    Some(crate::compose::record([MARK_SHADE, s.x | (s.y << 16), s.width | (s.height << 16), s.colour]))
}

/// A Shade from its record's fields; None if it is not one.
pub fn shade_of(f: [u32; 4]) -> Option<Shade> {
    (f[0] == MARK_SHADE).then_some(Shade { x: f[1] & 0xFFFF, y: f[1] >> 16, width: f[2] & 0xFFFF, height: f[2] >> 16, colour: f[3] })
}

/// `s` cut to a screen of `size`: None if nothing is left.
pub fn cut(s: &Shade, size: (u32, u32)) -> Option<Shade> {
    let right = s.x.saturating_add(s.width).min(size.0);
    let bottom = s.y.saturating_add(s.height).min(size.1);
    // `then`, not `then_some`: then_some's argument is built even when
    // the test fails, and a shade wholly off the screen (s.x >= right)
    // makes `right - s.x` underflow - a panic in debug builds (coverage,
    // kernel64-test's host tests), a silently wrapped width in release.
    (s.x < right && s.y < bottom).then(|| Shade { width: right - s.x, height: bottom - s.y, ..*s })
}

/// The compositor context's objects, by its own handles (each context
/// has its own; nothing else draws in this one).
pub mod handle {
    pub const BLEND: u32 = 1;
    pub const RASTERIZER: u32 = 2;
    pub const DSA: u32 = 3;
    pub const VERTEX_SHADER: u32 = 4;
    pub const FRAGMENT_SHADER: u32 = 5;
    pub const ELEMENTS: u32 = 6;
    pub const SURFACE: u32 = 7;
    /// Translucent windows' (k229-blend-2): the sampler, the textured
    /// vertex shader, the fragment shaders for 2D and rectangle
    /// textures, the textured vertices' layout, and the first of the
    /// sampler views a batch makes (one a quad, destroyed after it).
    pub const SAMPLER: u32 = 8;
    pub const TEXTURED_VERTEX_SHADER: u32 = 9;
    pub const TEXTURED_2D: u32 = 10;
    pub const TEXTURED_RECT: u32 = 11;
    pub const TEXTURED_ELEMENTS: u32 = 12;
    pub const VIEW_FIRST: u32 = 16;
}

/// A vertex: its place (x, y, as the GL's clip coordinates) and its
/// colour (red, green, blue, alpha) - six f32s.
pub const VERTEX_BYTES: u32 = 24;
/// Two triangles a shade.
pub const VERTICES_A_SHADE: u32 = 6;
/// The shades' part of the vertex buffer: a batch's most shades.
pub const VERTICES_SIZE: u32 = SHADES_MAX as u32 * VERTICES_A_SHADE * VERTEX_BYTES;
/// A translucent window's vertex (k229-blend-2): its place (x, y, clip
/// coordinates), where in the texture (s, t) and its opacity four times
/// (the colour the texture is multiplied by) - eight f32s.
pub const TEXTURED_VERTEX_BYTES: u32 = 32;
/// The most translucent quads a batch draws: one a Blit.
pub const TEXTURED_MAX: usize = crate::compose::BLITS_MAX;
/// The textured part of the vertex buffer, after the shades' part.
pub const TEXTURED_SIZE: u32 = TEXTURED_MAX as u32 * VERTICES_A_SHADE * TEXTURED_VERTEX_BYTES;
/// The whole vertex buffer.
pub const BUFFER_SIZE: u32 = VERTICES_SIZE + TEXTURED_SIZE;

/// virgl's formats used (virgl_hw.h): the screen's, a buffer's bytes,
/// two and four f32s.
pub const FORMAT_B8G8R8X8: u32 = 2;
pub const FORMAT_R8: u32 = 64;
const FORMAT_R32G32_FLOAT: u32 = 29;
const FORMAT_R32G32B32A32_FLOAT: u32 = 31;
/// gallium's PIPE_BUFFER target and virgl's VIRGL_BIND_VERTEX_BUFFER:
/// the vertex buffer's resource (RESOURCE_CREATE_3D).
pub const TARGET_BUFFER: u32 = 0;
pub const BIND_VERTEX_BUFFER: u32 = 1 << 4;

/// The shaders, as TGSI text (tgsi_dump's form, which virglrenderer's
/// tgsi_text_translate reads): the vertex's place and colour passed
/// through; the colour written.
pub const VERTEX_SHADER: &str = "VERT\nDCL IN[0]\nDCL IN[1]\nDCL OUT[0], POSITION\nDCL OUT[1], GENERIC[0]\n  0: MOV OUT[0], IN[0]\n  1: MOV OUT[1], IN[1]\n  2: END\n";
pub const FRAGMENT_SHADER: &str = "FRAG\nDCL IN[0], GENERIC[0], PERSPECTIVE\nDCL OUT[0], COLOR\n  0: MOV OUT[0], IN[0]\n  1: END\n";
/// A translucent window's shaders (k229-blend-2): the place, the
/// texture's coordinates and the opacity passed through; the texture's
/// pixel times the opacity written - premultiplied, so the same "over"
/// blend as the shades' lays it over the screen: pixel * a + screen *
/// (1 - a), the display's `Format::mix(screen, pixel, a)`. Its alpha is
/// the opacity (the sampler view reads the texture's alpha as 1: a
/// window's top byte is not alpha). One fragment shader for 2D textures
/// (normalised coordinates: a window's texture, `texture::resource`),
/// one for rectangle ones (in texels: OSMesa's colour buffer).
pub const TEXTURED_VERTEX_SHADER: &str = "VERT\nDCL IN[0]\nDCL IN[1]\nDCL IN[2]\nDCL OUT[0], POSITION\nDCL OUT[1], GENERIC[0]\nDCL OUT[2], GENERIC[1]\n  0: MOV OUT[0], IN[0]\n  1: MOV OUT[1], IN[1]\n  2: MOV OUT[2], IN[2]\n  3: END\n";
pub const TEXTURED_2D: &str = "FRAG\nDCL IN[0], GENERIC[0], PERSPECTIVE\nDCL IN[1], GENERIC[1], PERSPECTIVE\nDCL OUT[0], COLOR\nDCL SAMP[0]\nDCL SVIEW[0], 2D, FLOAT\nDCL TEMP[0]\n  0: TEX TEMP[0], IN[0], SAMP[0], 2D\n  1: MUL OUT[0], TEMP[0], IN[1]\n  2: END\n";
pub const TEXTURED_RECT: &str = "FRAG\nDCL IN[0], GENERIC[0], PERSPECTIVE\nDCL IN[1], GENERIC[1], PERSPECTIVE\nDCL OUT[0], COLOR\nDCL SAMP[0]\nDCL SVIEW[0], RECT, FLOAT\nDCL TEMP[0]\n  0: TEX TEMP[0], IN[0], SAMP[0], RECT\n  1: MUL OUT[0], TEMP[0], IN[1]\n  2: END\n";
/// gallium's PIPE_TEXTURE_RECT: a rectangle texture's target.
pub const TARGET_RECT: u32 = 5;
/// The sampler: clamped to the edge, nearest, no mipmaps - each texel a
/// whole square at a scale, as the BLIT draws it (gallium's
/// PIPE_TEX_WRAP_CLAMP_TO_EDGE 2 on s, t and r; PIPE_TEX_FILTER_NEAREST
/// 0 both ways; PIPE_TEX_MIPFILTER_NONE 2).
const SAMPLER_S0: u32 = 2 | (2 << 3) | (2 << 6) | (2 << 11);
/// The view's swizzle: red, green and blue as they are, alpha 1
/// (PIPE_SWIZZLE_X, _Y, _Z, _1).
const SWIZZLE_RGB1: u32 = (1 << 3) | (2 << 6) | (5 << 9);

/// The tokens virglrenderer is told to make room for (it allocates them
/// before it parses): more than either shader has.
const SHADER_TOKENS: u32 = 128;
/// virgl's shader stages.
const STAGE_VERTEX: u32 = 0;
const STAGE_FRAGMENT: u32 = 1;

/// gallium's blend factors and the "over" blend: colour + dst * (1 -
/// alpha), for all four channels.
const FACTOR_ONE: u32 = 0x1;
const FACTOR_INV_SRC_ALPHA: u32 = 0x13;
const BLEND_OVER: u32 = 1 | (FACTOR_ONE << 4) | (FACTOR_INV_SRC_ALPHA << 9) | (FACTOR_ONE << 17) | (FACTOR_INV_SRC_ALPHA << 22) | (0xF << 27);
/// The rasterizer: depth clip on, the GL's half-pixel centres; no cull,
/// filled, no scissor.
const RASTERIZER_S0: u32 = (1 << 1) | (1 << 29);
/// PIPE_PRIM_TRIANGLES.
const TRIANGLES: u32 = 4;

/// Words written one after another into `out`, failing (None) at the
/// first that does not fit.
struct Words<'a> {
    out: &'a mut [u32],
    at: usize,
}

impl Words<'_> {
    fn put(&mut self, words: &[u32]) -> Option<()> {
        self.out.get_mut(self.at..self.at + words.len())?.copy_from_slice(words);
        self.at += words.len();
        Some(())
    }

    /// A shader's CREATE_OBJECT: its handle, stage, the text's length
    /// (with its NUL; one piece, so no continuation), the tokens, no
    /// stream output, the text in words.
    fn shader(&mut self, handle: u32, stage: u32, text: &str) -> Option<()> {
        let bytes = text.as_bytes();
        let length = bytes.len() + 1;
        let words = length.div_ceil(4);
        self.put(&[header(ccmd::CREATE_OBJECT, object::SHADER, 5 + words as u32), handle, stage, length as u32, SHADER_TOKENS, 0])?;
        for n in 0..words {
            let mut word = [0u8; 4];
            for (i, b) in word.iter_mut().enumerate() {
                *b = bytes.get(4 * n + i).copied().unwrap_or(0);
            }
            self.put(&[u32::from_le_bytes(word)])?;
        }
        Some(())
    }
}

/// The pipeline's objects, made once in the compositor's context: the
/// words written into `out`, how many; None if they do not fit.
pub fn pipeline(out: &mut [u32]) -> Option<usize> {
    let mut w = Words { out, at: 0 };
    // The blend: "over" on the first colour buffer, the others off.
    w.put(&[header(ccmd::CREATE_OBJECT, object::BLEND, 11), handle::BLEND, 0, 0, BLEND_OVER, 0, 0, 0, 0, 0, 0, 0])?;
    // The rasterizer: S0, point size 1, no sprite coordinates, no
    // stipple or clip planes, line width 1, no offsets.
    let one = 1.0f32.to_bits();
    w.put(&[header(ccmd::CREATE_OBJECT, object::RASTERIZER, 9), handle::RASTERIZER, RASTERIZER_S0, one, 0, 0, one, 0, 0, 0])?;
    // No depth, stencil or alpha test.
    w.put(&[header(ccmd::CREATE_OBJECT, object::DSA, 5), handle::DSA, 0, 0, 0, 0])?;
    w.shader(handle::VERTEX_SHADER, STAGE_VERTEX, VERTEX_SHADER)?;
    w.shader(handle::FRAGMENT_SHADER, STAGE_FRAGMENT, FRAGMENT_SHADER)?;
    // The vertices: two f32s of place at 0, four of colour at 8, from
    // buffer 0.
    w.put(&[header(ccmd::CREATE_OBJECT, object::VERTEX_ELEMENTS, 9), handle::ELEMENTS, 0, 0, 0, FORMAT_R32G32_FLOAT, 8, 0, 0, FORMAT_R32G32B32A32_FLOAT])?;
    Some(w.at)
}

/// The translucent windows' objects (k229-blend-2), made once beside
/// `pipeline`'s: the sampler, the textured vertex shader, both
/// fragment shaders, the textured vertices' layout. The words, how many.
pub fn textured_pipeline(out: &mut [u32]) -> Option<usize> {
    let mut w = Words { out, at: 0 };
    w.put(&[header(ccmd::CREATE_OBJECT, object::SAMPLER_STATE, 9), handle::SAMPLER, SAMPLER_S0, 0, 0, 0, 0, 0, 0, 0])?;
    w.shader(handle::TEXTURED_VERTEX_SHADER, STAGE_VERTEX, TEXTURED_VERTEX_SHADER)?;
    w.shader(handle::TEXTURED_2D, STAGE_FRAGMENT, TEXTURED_2D)?;
    w.shader(handle::TEXTURED_RECT, STAGE_FRAGMENT, TEXTURED_RECT)?;
    // Place (two f32s) at 0, the texture's coordinates (two) at 8, the
    // opacity (four) at 16, from buffer 0.
    w.put(&[header(ccmd::CREATE_OBJECT, object::VERTEX_ELEMENTS, 13), handle::TEXTURED_ELEMENTS, 0, 0, 0, FORMAT_R32G32_FLOAT, 8, 0, 0, FORMAT_R32G32_FLOAT, 16, 0, 0, FORMAT_R32G32B32A32_FLOAT])?;
    Some(w.at)
}

/// A translucent window's piece drawn with blending (k229-blend-2): the
/// texture (`resource`, made `format`, its whole size `size`, a
/// rectangle texture if `rect`), where it reads and draws (`boxes`, as
/// `compose::place` cut them for a BLIT) and how opaque, of 255.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Quad {
    pub resource: u32,
    pub format: u32,
    pub rect: bool,
    pub size: (u32, u32),
    pub boxes: crate::compose::Boxes,
    pub opacity: u32,
}

/// A quad's six vertices on a screen of `size`: the corners where its
/// BLIT would draw (the destination box is in the GL's rows from the
/// screen's bottom, its height positive; turned back here into the
/// screen's rows, `vertices`' rule), each with the texel there - the
/// source box (its y the row the piece ends at, its height negative:
/// the texture's rows are the picture's from the top, row 0 its top, as
/// the BLIT reads them - a window's memory goes in so too,
/// `texture::resource`) - and the opacity.
pub fn quad_vertices(q: &Quad, size: (u32, u32)) -> [[f32; 8]; VERTICES_A_SHADE as usize] {
    let [dx, dy, dw, dh] = q.boxes.dst;
    let top = size.1 as i32 - dy - dh;
    let corners = vertices(&Shade { x: dx.max(0) as u32, y: top.max(0) as u32, width: dw.max(0) as u32, height: dh.max(0) as u32, colour: 0 }, size);
    let [sx, sy, sw, sh] = q.boxes.src;
    let (left, right, upper, lower) = (sx as f32, (sx + sw) as f32, (sy + sh) as f32, sy as f32);
    let (left, right, upper, lower) = if q.rect {
        (left, right, upper, lower)
    } else {
        let (w, h) = (q.size.0.max(1) as f32, q.size.1.max(1) as f32);
        (left / w, right / w, upper / h, lower / h)
    };
    let a = q.opacity.min(255) as f32 / 255.0;
    // `vertices`' corners: top-left, top-right, bottom-left, top-right,
    // bottom-right, bottom-left.
    let texel = [(left, upper), (right, upper), (left, lower), (right, upper), (right, lower), (left, lower)];
    core::array::from_fn(|n| {
        let (x, y) = (corners[n][0], corners[n][1]);
        let (s, t) = texel[n];
        [x, y, s, t, a, a, a, a]
    })
}

/// The words that draw `quads` over the screen (`size` big, its surface
/// made by `surface`), after `textured_pipeline` and `pipeline`: their
/// vertices into the textured part of `vertex_buffer` (inline), the
/// state bound, then for each its sampler view made, bound and drawn;
/// the views unbound and destroyed at the end. How many words; None if
/// they do not fit, or there are none or too many.
pub fn textured(out: &mut [u32], vertex_buffer: u32, size: (u32, u32), quads: &[Quad]) -> Option<usize> {
    if quads.is_empty() || quads.len() > TEXTURED_MAX || size.0 == 0 || size.1 == 0 {
        return None;
    }
    let mut w = Words { out, at: 0 };
    let floats = quads.len() * VERTICES_A_SHADE as usize * 8;
    let bytes = (floats * 4) as u32;
    w.put(&[header(ccmd::RESOURCE_INLINE_WRITE, 0, 11 + floats as u32), vertex_buffer, 0, 0, 0, 0, VERTICES_SIZE, 0, 0, bytes, 1, 1])?;
    for q in quads {
        for vertex in quad_vertices(q, size) {
            for value in vertex {
                w.put(&[value.to_bits()])?;
            }
        }
    }
    w.put(&[header(ccmd::BIND_OBJECT, object::BLEND, 1), handle::BLEND])?;
    w.put(&[header(ccmd::BIND_OBJECT, object::RASTERIZER, 1), handle::RASTERIZER])?;
    w.put(&[header(ccmd::BIND_OBJECT, object::DSA, 1), handle::DSA])?;
    w.put(&[header(ccmd::BIND_OBJECT, object::VERTEX_ELEMENTS, 1), handle::TEXTURED_ELEMENTS])?;
    w.put(&[header(ccmd::BIND_SHADER, 0, 2), handle::TEXTURED_VERTEX_SHADER, STAGE_VERTEX])?;
    w.put(&[header(ccmd::SET_FRAMEBUFFER_STATE, 0, 3), 1, 0, handle::SURFACE])?;
    let (half_w, half_h) = ((size.0 as f32 / 2.0).to_bits(), (size.1 as f32 / 2.0).to_bits());
    let half = 0.5f32.to_bits();
    w.put(&[header(ccmd::SET_VIEWPORT_STATE, 0, 7), 0, half_w, half_h, half, half_w, half_h, half])?;
    w.put(&[header(ccmd::SET_VERTEX_BUFFERS, 0, 3), TEXTURED_VERTEX_BYTES, VERTICES_SIZE, vertex_buffer])?;
    w.put(&[header(ccmd::BIND_SAMPLER_STATES, 0, 3), STAGE_FRAGMENT, 0, handle::SAMPLER])?;
    for (n, q) in quads.iter().enumerate() {
        let view = handle::VIEW_FIRST + n as u32;
        w.put(&[header(ccmd::CREATE_OBJECT, object::SAMPLER_VIEW, 6), view, q.resource, q.format, 0, 0, SWIZZLE_RGB1])?;
        w.put(&[header(ccmd::SET_SAMPLER_VIEWS, 0, 3), STAGE_FRAGMENT, 0, view])?;
        let fragment = if q.rect { handle::TEXTURED_RECT } else { handle::TEXTURED_2D };
        w.put(&[header(ccmd::BIND_SHADER, 0, 2), fragment, STAGE_FRAGMENT])?;
        w.put(&[header(ccmd::DRAW_VBO, 0, 12), n as u32 * VERTICES_A_SHADE, VERTICES_A_SHADE, TRIANGLES, 0, 1, 0, 0, 0, 0, 0, u32::MAX, 0])?;
    }
    w.put(&[header(ccmd::SET_SAMPLER_VIEWS, 0, 3), STAGE_FRAGMENT, 0, 0])?;
    for n in 0..quads.len() as u32 {
        w.put(&[header(ccmd::DESTROY_OBJECT, object::SAMPLER_VIEW, 1), handle::VIEW_FIRST + n])?;
    }
    Some(w.at)
}

/// The screen's resource `screen` as the surface drawn into - the one
/// made before (`again`) destroyed first: the words, how many.
pub fn surface(out: &mut [u32], screen: u32, again: bool) -> Option<usize> {
    let mut w = Words { out, at: 0 };
    if again {
        w.put(&[header(ccmd::DESTROY_OBJECT, object::SURFACE, 1), handle::SURFACE])?;
    }
    w.put(&[header(ccmd::CREATE_OBJECT, object::SURFACE, 5), handle::SURFACE, screen, FORMAT_B8G8R8X8, 0, 0])?;
    Some(w.at)
}

/// A shade's six vertices, for a screen of `size`: its corners as the
/// GL's clip coordinates. The screen's resource is drawn in the GL's
/// rows, counted from its bottom (as compose::place's BLIT destination,
/// k229-compose-1's Bugs 6): the screen's top row is the clip space's
/// top (+1). Each pixel's centre lies half a pixel inside the edges,
/// so a shade covers exactly its pixels, by any fill rule.
pub fn vertices(s: &Shade, size: (u32, u32)) -> [[f32; 6]; VERTICES_A_SHADE as usize] {
    let (w, h) = (size.0 as f32, size.1 as f32);
    let x0 = 2.0 * s.x as f32 / w - 1.0;
    let x1 = 2.0 * (s.x + s.width) as f32 / w - 1.0;
    let y0 = 1.0 - 2.0 * s.y as f32 / h;
    let y1 = 1.0 - 2.0 * (s.y + s.height) as f32 / h;
    let c = s.colour;
    let channel = |shift: u32| ((c >> shift) & 0xFF) as f32 / 255.0;
    let (r, g, b, a) = (channel(16), channel(8), channel(0), channel(24));
    let v = |x: f32, y: f32| [x, y, r, g, b, a];
    [v(x0, y0), v(x1, y0), v(x0, y1), v(x1, y0), v(x1, y1), v(x0, y1)]
}

/// The words that draw `shades` over the screen (`size` big, its
/// surface made by `surface`): the vertices into `vertex_buffer`
/// (inline), the pipeline bound, the framebuffer and viewport set, one
/// draw. How many words; None if they do not fit, or there are more
/// shades than the buffer holds.
pub fn draw(out: &mut [u32], vertex_buffer: u32, size: (u32, u32), shades: &[Shade]) -> Option<usize> {
    if shades.is_empty() || shades.len() > SHADES_MAX || size.0 == 0 || size.1 == 0 {
        return None;
    }
    let mut w = Words { out, at: 0 };
    let floats = shades.len() * VERTICES_A_SHADE as usize * 6;
    let bytes = (floats * 4) as u32;
    // RESOURCE_INLINE_WRITE: the buffer, level 0, usage 0, strides 0,
    // the box (x 0, y 0, z 0, `bytes` x 1 x 1), then the data.
    w.put(&[header(ccmd::RESOURCE_INLINE_WRITE, 0, 11 + floats as u32), vertex_buffer, 0, 0, 0, 0, 0, 0, 0, bytes, 1, 1])?;
    for s in shades {
        for vertex in vertices(s, size) {
            for value in vertex {
                w.put(&[value.to_bits()])?;
            }
        }
    }
    w.put(&[header(ccmd::BIND_OBJECT, object::BLEND, 1), handle::BLEND])?;
    w.put(&[header(ccmd::BIND_OBJECT, object::RASTERIZER, 1), handle::RASTERIZER])?;
    w.put(&[header(ccmd::BIND_OBJECT, object::DSA, 1), handle::DSA])?;
    w.put(&[header(ccmd::BIND_OBJECT, object::VERTEX_ELEMENTS, 1), handle::ELEMENTS])?;
    w.put(&[header(ccmd::BIND_SHADER, 0, 2), handle::VERTEX_SHADER, STAGE_VERTEX])?;
    w.put(&[header(ccmd::BIND_SHADER, 0, 2), handle::FRAGMENT_SHADER, STAGE_FRAGMENT])?;
    // One colour buffer, the screen's surface; no depth.
    w.put(&[header(ccmd::SET_FRAMEBUFFER_STATE, 0, 3), 1, 0, handle::SURFACE])?;
    // The whole screen: clip space's -1..1 onto 0..width and 0..height.
    let (half_w, half_h) = ((size.0 as f32 / 2.0).to_bits(), (size.1 as f32 / 2.0).to_bits());
    let half = 0.5f32.to_bits();
    w.put(&[header(ccmd::SET_VIEWPORT_STATE, 0, 7), 0, half_w, half_h, half, half_w, half_h, half])?;
    w.put(&[header(ccmd::SET_VERTEX_BUFFERS, 0, 3), VERTEX_BYTES, 0, vertex_buffer])?;
    // DRAW_VBO: start 0, the count, triangles, not indexed, one
    // instance, no bias, first instance 0, no restart, index bounds
    // (none), no stream output's count.
    let count = shades.len() as u32 * VERTICES_A_SHADE;
    w.put(&[header(ccmd::DRAW_VBO, 0, 12), 0, count, TRIANGLES, 0, 1, 0, 0, 0, 0, 0, u32::MAX, 0])?;
    Some(w.at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::virgl;

    /// Which pixels of a `size` screen the GL fills for a shade: those
    /// whose centre is inside both triangles' union, worked out from the
    /// clip coordinates back through the viewport - as the GL does.
    fn covered(s: &Shade, size: (u32, u32)) -> (f32, f32, f32, f32) {
        let v = vertices(s, size);
        let to_x = |c: f32| (c + 1.0) * size.0 as f32 / 2.0;
        // The GL's row from the bottom, then the screen's from the top.
        let to_row = |c: f32| size.1 as f32 - (c + 1.0) * size.1 as f32 / 2.0;
        let xs = v.iter().map(|p| to_x(p[0]));
        let ys = v.iter().map(|p| to_row(p[1]));
        (xs.clone().fold(f32::MAX, f32::min), ys.clone().fold(f32::MAX, f32::min), xs.fold(f32::MIN, f32::max), ys.fold(f32::MIN, f32::max))
    }

    #[test]
    fn a_shade_covers_exactly_its_pixels() {
        for size in [(1280u32, 800u32), (1024, 768), (2560, 1600), (7, 5)] {
            for s in [
                Shade { x: 0, y: 0, width: 1, height: 1, colour: 0x60000000 },
                Shade { x: 233, y: 205, width: 8, height: 488, colour: 0x5C000000 },
                Shade { x: size.0 - 1, y: size.1 - 1, width: 1, height: 1, colour: 0xFF102030 },
                Shade { x: 3, y: 2, width: size.0 - 3, height: size.1 - 2, colour: 0x22000000 },
            ] {
                let Some(s) = cut(&s, size) else { continue };
                let (left, top, right, bottom) = covered(&s, size);
                // Each edge within a thousandth of a pixel of where it
                // should be: every centre (half a pixel in) falls the
                // right side.
                for (got, want) in [(left, s.x), (top, s.y), (right, s.x + s.width), (bottom, s.y + s.height)] {
                    assert!((got - want as f32).abs() < 1e-3, "{s:?} on {size:?}: an edge at {got}, not {want}");
                }
            }
        }
    }

    #[test]
    fn the_colour_is_premultiplied_and_blends_as_the_displays_mix() {
        // A shadow's alpha a over a channel u gives round(u * (1 - a)):
        // the display's mix(u, black, a) is (u * (255 - a) + 127) / 255,
        // the same number (255 is odd: never exactly half way).
        for a in 0..=255u32 {
            let v = vertices(&Shade { x: 0, y: 0, width: 1, height: 1, colour: a << 24 }, (4, 4));
            let alpha = v[0][5];
            assert_eq!(&v[0][2..5], &[0.0, 0.0, 0.0]);
            for u in 0..=255u32 {
                let gpu = (u as f32 * (1.0 - alpha)).round() as u32;
                let cpu = (u * (255 - a) + 127) / 255;
                assert_eq!(gpu, cpu, "u {u}, a {a}");
            }
        }
        let v = vertices(&Shade { x: 0, y: 0, width: 1, height: 1, colour: 0xFF336699 }, (4, 4));
        assert_eq!([v[0][2], v[0][3], v[0][4], v[0][5]], [0x33 as f32 / 255.0, 0x66 as f32 / 255.0, 0x99 as f32 / 255.0, 1.0]);
    }

    #[test]
    fn records_and_cuts() {
        let s = Shade { x: 1279, y: 799, width: 8, height: 488, colour: 0x5C000000 };
        let back = shade_of(crate::compose::fields(&shade_record(&s).unwrap()).unwrap()).unwrap();
        assert_eq!(back, s);
        assert!(shade_record(&Shade { width: 0x10000, ..s }).is_none());
        assert!(shade_of([crate::compose::MARK_SHOW, 0, 0, 0]).is_none());
        assert_eq!(cut(&s, (1280, 800)), Some(Shade { width: 1, height: 1, ..s }));
        assert_eq!(cut(&s, (1279, 800)), None);
        assert_eq!(cut(&Shade { x: u32::MAX, width: 5, ..s }, (1280, 800)), None, "no overflow");
    }

    #[test]
    fn the_words_are_virgls_and_pass_the_drivers_own_check() {
        let (screen, buffer) = (7, 0x20);
        let owned = |r: u32| r == screen || r == buffer;
        let mut out = [0u32; 256];
        let n = pipeline(&mut out).unwrap();
        virgl::check(&out[..n], owned).unwrap();
        // Six commands, each its header's length.
        let mut at = 0;
        let mut commands = 0;
        while at < n {
            at += 1 + (out[at] >> 16) as usize;
            commands += 1;
        }
        assert_eq!((at, commands), (n, 6));
        // The shaders' text is there, NUL ended.
        let text: Vec<u8> = out[..n].iter().flat_map(|w| w.to_le_bytes()).collect();
        let found = |needle: &[u8]| text.windows(needle.len()).any(|w| w == needle);
        assert!(found(b"VERT\nDCL IN[0]") && found(b"  1: END\n\0"));
        let n = surface(&mut out, screen, true).unwrap();
        assert_eq!(n, 2 + 6);
        virgl::check(&out[..n], owned).unwrap();
        assert!(virgl::check(&out[..n], |r| r == buffer).is_err(), "the surface names the screen's resource");
        let shades = [Shade { x: 10, y: 20, width: 30, height: 40, colour: 0x60000000 }; 3];
        let mut big = vec![0u32; 64 * 1024];
        let n = draw(&mut big, buffer, (1280, 800), &shades).unwrap();
        virgl::check(&big[..n], owned).unwrap();
        assert!(virgl::check(&big[..n], |r| r == screen).is_err(), "the vertex buffer is named twice");
        assert_eq!(n, 12 + 3 * 36 + 2 * 4 + 3 * 2 + 4 + 8 + 4 + 13);
        // The draw's count: six vertices a shade; the inline write's
        // box as wide as the vertices' bytes, into the vertex buffer.
        assert_eq!(big[n - 11], 18);
        assert_eq!((big[1], big[9], big[10], big[11]), (buffer, 3 * 6 * VERTEX_BYTES, 1, 1));
        assert_eq!(f32::from_bits(big[12]), -1.0 + 2.0 * 10.0 / 1280.0, "the first vertex's x");
        // The vertex buffer bound is that buffer (three words: stride,
        // offset, resource).
        let at = (0..n).find(|&i| big[i] == header(ccmd::SET_VERTEX_BUFFERS, 0, 3)).unwrap();
        assert_eq!(&big[at + 1..at + 4], &[VERTEX_BYTES, 0, buffer]);
        // Nothing to draw, too many, or no room: None.
        assert!(draw(&mut big, buffer, (1280, 800), &[]).is_none());
        assert!(draw(&mut big, buffer, (1280, 800), &[shades[0]; SHADES_MAX + 1]).is_none());
        assert!(draw(&mut big[..100], buffer, (1280, 800), &shades).is_none());
        // The most shades fit one stream, with the blits before them.
        let n = draw(&mut big, buffer, (1280, 800), &[shades[0]; SHADES_MAX]).unwrap();
        assert!((n + crate::compose::BLITS_MAX * crate::compose::BLIT_WORDS + 256) * 4 <= virgl::SUBMIT_MAX);
        assert_eq!(VERTICES_SIZE as usize, SHADES_MAX * 6 * 24);
    }

    /// A translucent piece's quad (k229-blend-2): where its BLIT would
    /// have drawn, reading the same texels.
    fn quad_of(p: &crate::compose::Place, resource: (u32, u32), screen: (u32, u32), rect: bool) -> Quad {
        let boxes = crate::compose::place(p, resource, screen).unwrap();
        Quad { resource: 0x30, format: FORMAT_B8G8R8X8, rect, size: resource, boxes, opacity: p.opacity() }
    }

    #[test]
    fn a_translucent_quad_covers_its_blits_pixels_and_reads_its_texels() {
        use crate::compose::Place;
        let screen = (1024u32, 768u32);
        // A piece of a 640x480 window, 30x10 of it from (20, 10), drawn
        // at (120, 60) - and the same at scale 2, and cut at the screen's
        // corner.
        for (p, want) in [
            (Place { window: 1, x: 120, y: 60, src_x: 20, src_y: 10, width: 30, height: 10, scale: 1, clear: 56 }, (120, 60, 30, 10, 20, 10, 30, 10)),
            (Place { window: 1, x: 120, y: 60, src_x: 20, src_y: 10, width: 30, height: 10, scale: 2, clear: 56 }, (120, 60, 60, 20, 20, 10, 30, 10)),
            (Place { window: 1, x: 1000, y: 760, src_x: 0, src_y: 0, width: 100, height: 100, scale: 1, clear: 0 }, (1000, 760, 24, 8, 0, 0, 24, 8)),
        ] {
            for rect in [false, true] {
                let q = quad_of(&p, (640, 480), screen, rect);
                let v = quad_vertices(&q, screen);
                // Its corners: as a shade of the destination covers.
                let (x, y, w, h, sx, sy, sw, sh) = want;
                let corners = vertices(&Shade { x, y, width: w, height: h, colour: 0 }, screen);
                for n in 0..6 {
                    assert_eq!((v[n][0], v[n][1]), (corners[n][0], corners[n][1]), "{p:?} corner {n}");
                }
                // Top-left reads the piece's first texel's corner, the
                // bottom-right its last's: in texels for a rectangle
                // texture, else normalised.
                let (scale_s, scale_t) = if rect { (1.0, 1.0) } else { (640.0, 480.0) };
                assert_eq!((v[0][2] * scale_s, v[0][3] * scale_t), (sx as f32, sy as f32), "{p:?} rect {rect}");
                assert_eq!((v[4][2] * scale_s, v[4][3] * scale_t), ((sx + sw) as f32, (sy + sh) as f32), "{p:?} rect {rect}");
                assert_eq!(&v[0][4..], &[q.opacity as f32 / 255.0; 4]);
            }
        }
    }

    #[test]
    fn nearest_texels_land_as_the_blits_squares() {
        // At scale 3 each destination pixel's centre, carried back
        // through the quad's coordinates, falls in the texel the BLIT
        // copies there: (x - left) / 3 from the piece's first.
        use crate::compose::Place;
        let screen = (1280u32, 800u32);
        let p = Place { window: 1, x: 99, y: 33, src_x: 7, src_y: 5, width: 11, height: 6, scale: 3, clear: 100 };
        let q = quad_of(&p, (640, 480), screen, false);
        let v = quad_vertices(&q, screen);
        let (s0, s1, t0, t1) = (v[0][2], v[4][2], v[0][3], v[4][3]);
        for dx in 0..33u32 {
            let s = s0 + (s1 - s0) * (dx as f32 + 0.5) / 33.0;
            assert_eq!((s * 640.0).floor() as u32, 7 + dx / 3, "column {dx}");
        }
        for dy in 0..18u32 {
            let t = t0 + (t1 - t0) * (dy as f32 + 0.5) / 18.0;
            assert_eq!((t * 480.0).floor() as u32, 5 + dy / 3, "row {dy}");
        }
    }

    #[test]
    fn translucency_blends_as_the_displays_mix() {
        // The texel times a, plus the screen times 1 - a: the display's
        // mix(under, over, a) = (under * (255 - a) + over * a + 127) / 255
        // for every opacity, at the ends of each channel's range and
        // between.
        for opacity in 0..=255u32 {
            let q = Quad { resource: 1, format: 2, rect: false, size: (1, 1), boxes: crate::compose::Boxes { dst: [0, 0, 1, 1], src: [0, 1, 1, -1] }, opacity };
            let a = quad_vertices(&q, (1, 1))[0][4];
            for over in [0u32, 1, 77, 128, 254, 255] {
                for under in [0u32, 3, 128, 200, 255] {
                    let gpu = (over as f32 * a + under as f32 * (1.0 - a)).round() as u32;
                    let cpu = (under * (255 - opacity) + over * opacity + 127) / 255;
                    assert_eq!(gpu, cpu, "opacity {opacity}, over {over}, under {under}");
                }
            }
        }
    }

    #[test]
    fn the_blend_is_premultiplied_over() {
        // virgl's blend word: enabled, then rgb func, src, dst and alpha
        // func, src, dst at bits 1, 4, 9, 14, 17, 22; the mask at 27. The
        // colour (premultiplied) plus the screen times 1 - alpha, in
        // colour and in alpha.
        assert_eq!(BLEND_OVER & 1, 1);
        assert_eq!((BLEND_OVER >> 1) & 7, 0, "add");
        assert_eq!((BLEND_OVER >> 4) & 0x1F, FACTOR_ONE);
        assert_eq!((BLEND_OVER >> 9) & 0x1F, FACTOR_INV_SRC_ALPHA);
        assert_eq!((BLEND_OVER >> 14) & 7, 0, "add");
        assert_eq!((BLEND_OVER >> 17) & 0x1F, FACTOR_ONE);
        assert_eq!((BLEND_OVER >> 22) & 0x1F, FACTOR_INV_SRC_ALPHA);
        assert_eq!(BLEND_OVER >> 27, 0xF);
    }

    #[test]
    fn the_textured_words_are_virgls_and_pass_the_drivers_own_check() {
        use crate::compose::Place;
        let (screen, buffer, texture, other) = (7, 0x20, 0x30, 0x31);
        let owned = |r: u32| r == screen || r == buffer || r == texture || r == other;
        let mut out = [0u32; 512];
        let n = textured_pipeline(&mut out).unwrap();
        virgl::check(&out[..n], owned).unwrap();
        let text: Vec<u8> = out[..n].iter().flat_map(|w| w.to_le_bytes()).collect();
        let found = |needle: &[u8]| text.windows(needle.len()).any(|w| w == needle);
        assert!(found(b"TEX TEMP[0], IN[0], SAMP[0], 2D") && found(b"TEX TEMP[0], IN[0], SAMP[0], RECT") && found(b"DCL SVIEW[0], RECT, FLOAT"));
        let p = Place { window: 1, x: 10, y: 20, src_x: 0, src_y: 0, width: 64, height: 48, scale: 1, clear: 56 };
        let mut a = quad_of(&p, (640, 480), (1280, 800), false);
        a.resource = texture;
        let mut b = quad_of(&p, (640, 480), (1280, 800), true);
        b.resource = other;
        let mut big = vec![0u32; 64 * 1024];
        let n = textured(&mut big, buffer, (1280, 800), &[a, b]).unwrap();
        virgl::check(&big[..n], owned).unwrap();
        // Each texture named, by its view: without either, refused.
        assert!(virgl::check(&big[..n], |r| r != other).is_err());
        assert!(virgl::check(&big[..n], |r| r != texture).is_err());
        // The vertices go into the buffer's textured part, read from
        // there; each quad its own six, its own view and shader.
        assert_eq!((big[1], big[6], big[9]), (buffer, VERTICES_SIZE, 2 * 6 * TEXTURED_VERTEX_BYTES));
        let at = (0..n).find(|&i| big[i] == header(ccmd::SET_VERTEX_BUFFERS, 0, 3)).unwrap();
        assert_eq!(&big[at + 1..at + 4], &[TEXTURED_VERTEX_BYTES, VERTICES_SIZE, buffer]);
        let draws: Vec<usize> = (0..n).filter(|&i| big[i] == header(ccmd::DRAW_VBO, 0, 12)).collect();
        assert_eq!(draws.len(), 2);
        assert_eq!((big[draws[0] + 1], big[draws[0] + 2], big[draws[1] + 1]), (0, 6, 6));
        let shaders: Vec<u32> = (0..n).filter(|&i| big[i] == header(ccmd::BIND_SHADER, 0, 2) && big[i + 2] == STAGE_FRAGMENT).map(|i| big[i + 1]).collect();
        assert_eq!(shaders, [handle::TEXTURED_2D, handle::TEXTURED_RECT]);
        let views: Vec<(u32, u32)> = (0..n).filter(|&i| big[i] == header(ccmd::CREATE_OBJECT, object::SAMPLER_VIEW, 6)).map(|i| (big[i + 1], big[i + 2])).collect();
        assert_eq!(views, [(handle::VIEW_FIRST, texture), (handle::VIEW_FIRST + 1, other)]);
        let destroyed = (0..n).filter(|&i| big[i] == header(ccmd::DESTROY_OBJECT, object::SAMPLER_VIEW, 1)).count();
        assert_eq!(destroyed, 2, "every view made is destroyed");
        // None for none, too many, or no room; the most fit a stream
        // beside the most blits and shades.
        assert!(textured(&mut big, buffer, (1280, 800), &[]).is_none());
        assert!(textured(&mut big, buffer, (1280, 800), &[a; TEXTURED_MAX + 1]).is_none());
        assert!(textured(&mut big[..50], buffer, (1280, 800), &[a]).is_none());
        let most = textured(&mut big, buffer, (1280, 800), &[a; TEXTURED_MAX]).unwrap();
        let shades = draw(&mut big, buffer, (1280, 800), &[Shade::default(); SHADES_MAX]).unwrap();
        assert!((most + shades + crate::compose::BLITS_MAX * crate::compose::BLIT_WORDS + 512) * 4 <= virgl::SUBMIT_MAX);
        assert_eq!(BUFFER_SIZE, VERTICES_SIZE + 32 * 6 * 32);
    }
}
