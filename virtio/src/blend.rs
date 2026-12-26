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
}

/// A vertex: its place (x, y, as the GL's clip coordinates) and its
/// colour (red, green, blue, alpha) - six f32s.
pub const VERTEX_BYTES: u32 = 24;
/// Two triangles a shade.
pub const VERTICES_A_SHADE: u32 = 6;
/// The vertex buffer's size: a batch's most shades.
pub const VERTICES_SIZE: u32 = SHADES_MAX as u32 * VERTICES_A_SHADE * VERTEX_BYTES;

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
}
