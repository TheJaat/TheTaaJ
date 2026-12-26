//! virtio-gpu's 3D (virtio 1.2, 5.7.6.11, K229, k229-virgl-1): what the
//! driver sends to a device that offers VIRGL (feature bit 0), and the
//! check it puts every program's virgl command stream through.
//!
//! With VIRGL the host runs a context per number the guest makes
//! (CTX_CREATE): QEMU hands each to virglrenderer, which runs its
//! commands on the host's OpenGL. A resource is made by number
//! (RESOURCE_CREATE_3D), given guest memory (RESOURCE_ATTACH_BACKING,
//! as a 2D one), and attached to the contexts that may use it
//! (CTX_ATTACH_RESOURCE). A context's command stream (SUBMIT_3D) is
//! virgl's protocol: 32-bit words, each command a header word - its
//! length in words in the top 16 bits, an object type, the command in
//! the low byte - and that many words after it. Copies between a
//! resource's guest memory and the host's copy are TRANSFER_TO_HOST_3D
//! and TRANSFER_FROM_HOST_3D, by box, level and strides.
//!
//! Why the driver checks the streams (`check`), though the host parses
//! them: virglrenderer looks a command's resources up in the context's
//! own table - those attached to it - so a stream cannot reach another
//! context's resources on a host that gets that right. The driver does
//! not rely on that alone (a host bug, or a QEMU that looks up a
//! control command's resource globally - TRANSFER_*_3D are, which is
//! why those are the driver's own requests, never in a program's
//! hands): every command must be one it knows, every resource number
//! it names the program's own (or 0, none), and the commands that make
//! resources inside the stream (PIPE_RESOURCE_CREATE, for blobs) and
//! the video ones are refused outright. The positions are virgl's
//! (`virgl_protocol.h`, Mesa 25.0 and virglrenderer 1.x agree).

use crate::gpu::{Rect, Writer, HEADER};

/// VIRTIO_GPU_F_VIRGL: the device runs virgl 3D contexts.
pub const FEATURE_VIRGL: u64 = 1 << 0;

pub const GET_CAPSET_INFO: u32 = 0x0108;
pub const GET_CAPSET: u32 = 0x0109;
pub const CTX_CREATE: u32 = 0x0200;
pub const CTX_DESTROY: u32 = 0x0201;
pub const CTX_ATTACH_RESOURCE: u32 = 0x0202;
pub const CTX_DETACH_RESOURCE: u32 = 0x0203;
pub const RESOURCE_CREATE_3D: u32 = 0x0204;
pub const TRANSFER_TO_HOST_3D: u32 = 0x0205;
pub const TRANSFER_FROM_HOST_3D: u32 = 0x0206;
pub const SUBMIT_3D: u32 = 0x0207;

pub const OK_CAPSET_INFO: u32 = 0x1102;
pub const OK_CAPSET: u32 = 0x1103;

/// The capability sets: virgl's first, and VIRGL2 (a bigger union,
/// what Mesa's virgl driver asks for first).
pub const CAPSET_VIRGL: u32 = 1;
pub const CAPSET_VIRGL2: u32 = 2;
/// GET_CAPSET_INFO's answer: the header, then the set's id, its
/// highest version, its size, padding.
pub const CAPSET_INFO_ANSWER: usize = HEADER + 16;
/// The most of a capability set kept: virgl's union virgl_caps is about
/// 1.4 KiB in virglrenderer 1.x; room for it to grow.
pub const CAPSET_MAX: usize = 4096;

/// CTX_CREATE: the header, the debug name's length, context_init (0:
/// virgl), the name (64 bytes).
pub const CTX_CREATE_SIZE: usize = HEADER + 8 + 64;
/// SUBMIT_3D's header: the header, the stream's size in bytes, padding.
/// The stream follows it.
pub const SUBMIT_HEADER: usize = HEADER + 8;
/// The longest stream taken: Mesa's VIRGL_MAX_CMDBUF_DWORDS (64 Ki
/// words and 1 Ki for a transfer's), so that its fullest buffer fits.
pub const SUBMIT_MAX: usize = ((64 * 1024) + 1024) * 4;

/// The header with its context's number (bytes 16-19): every 3D command
/// says which context it is for.
fn in_context(out: &mut [u8], context: u32) {
    out[16..20].copy_from_slice(&context.to_le_bytes());
}

/// GET_CAPSET_INFO for capability set number `index` (0 to the device's
/// num_capsets less 1).
pub fn get_capset_info(out: &mut [u8], index: u32) -> Option<usize> {
    Some(Writer::command(out, GET_CAPSET_INFO, None)?.u32(index)?.u32(0)?.length())
}

/// GET_CAPSET: set `id` at `version`.
pub fn get_capset(out: &mut [u8], id: u32, version: u32) -> Option<usize> {
    Some(Writer::command(out, GET_CAPSET, None)?.u32(id)?.u32(version)?.length())
}

/// GET_CAPSET_INFO's answer: the set's id, highest version, size.
pub fn capset_info(answer: &[u8]) -> Option<(u32, u32, u32)> {
    if crate::gpu::answer(answer)? != OK_CAPSET_INFO || answer.len() < CAPSET_INFO_ANSWER {
        return None;
    }
    let word = |at: usize| u32::from_le_bytes([answer[at], answer[at + 1], answer[at + 2], answer[at + 3]]);
    Some((word(HEADER), word(HEADER + 4), word(HEADER + 8)))
}

/// CTX_CREATE: context `context`, named `name` (at most 64 bytes, for
/// the host's log).
pub fn ctx_create(out: &mut [u8], context: u32, name: &[u8]) -> Option<usize> {
    let name = &name[..name.len().min(64)];
    let mut writer = Writer::command(out, CTX_CREATE, None)?.u32(name.len() as u32)?.u32(0)?;
    for chunk in name.chunks(4).chain(core::iter::repeat_n(&[][..], (64 - name.len().next_multiple_of(4)) / 4)) {
        let mut word = [0u8; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        writer = writer.u32(u32::from_le_bytes(word))?;
    }
    let length = writer.length();
    in_context(out, context);
    Some(length)
}

/// CTX_DESTROY: context `context` gone, with everything it made.
pub fn ctx_destroy(out: &mut [u8], context: u32) -> Option<usize> {
    let length = Writer::command(out, CTX_DESTROY, None)?.length();
    in_context(out, context);
    Some(length)
}

/// CTX_ATTACH_RESOURCE (`attach`) or CTX_DETACH_RESOURCE: resource
/// `resource` usable in context `context`'s commands, or no more.
pub fn ctx_resource(out: &mut [u8], attach: bool, context: u32, resource: u32) -> Option<usize> {
    let kind = if attach { CTX_ATTACH_RESOURCE } else { CTX_DETACH_RESOURCE };
    let length = Writer::command(out, kind, None)?.u32(resource)?.u32(0)?.length();
    in_context(out, context);
    Some(length)
}

/// A 3D resource's description: virgl's, as Mesa's winsys gives it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Resource3d {
    pub target: u32,
    pub format: u32,
    pub bind: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub array_size: u32,
    pub last_level: u32,
    pub nr_samples: u32,
    pub flags: u32,
}

/// RESOURCE_CREATE_3D: resource `id` as `r` says.
pub fn create_3d(out: &mut [u8], id: u32, r: &Resource3d) -> Option<usize> {
    Some(
        Writer::command(out, RESOURCE_CREATE_3D, None)?
            .u32(id)?
            .u32(r.target)?
            .u32(r.format)?
            .u32(r.bind)?
            .u32(r.width)?
            .u32(r.height)?
            .u32(r.depth)?
            .u32(r.array_size)?
            .u32(r.last_level)?
            .u32(r.nr_samples)?
            .u32(r.flags)?
            .u32(0)?
            .length(),
    )
}

/// A box of a resource: x, y, z and its width, height and depth.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Box3d {
    pub x: u32,
    pub y: u32,
    pub z: u32,
    pub width: u32,
    pub height: u32,
    pub depth: u32,
}

/// A transfer: which box of which level, where in the resource's guest
/// memory (`offset`, rows `stride` bytes apart, layers `layer_stride`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Transfer3d {
    pub area: Box3d,
    pub offset: u64,
    pub level: u32,
    pub stride: u32,
    pub layer_stride: u32,
}

/// TRANSFER_TO_HOST_3D (`to_host`) or TRANSFER_FROM_HOST_3D for
/// resource `id` in context `context`; fenced (answered only when done)
/// if `fence` is Some.
pub fn transfer_3d(out: &mut [u8], to_host: bool, context: u32, id: u32, t: &Transfer3d, fence: Option<u64>) -> Option<usize> {
    let kind = if to_host { TRANSFER_TO_HOST_3D } else { TRANSFER_FROM_HOST_3D };
    let a = t.area;
    let length = Writer::command(out, kind, fence)?
        .u32(a.x)?
        .u32(a.y)?
        .u32(a.z)?
        .u32(a.width)?
        .u32(a.height)?
        .u32(a.depth)?
        .u64(t.offset)?
        .u32(id)?
        .u32(t.level)?
        .u32(t.stride)?
        .u32(t.layer_stride)?
        .length();
    in_context(out, context);
    Some(length)
}

/// SUBMIT_3D's header for a stream of `size` bytes in context
/// `context`, fenced if `fence` is Some; the stream goes right after it
/// (in the same buffer, or the next descriptor).
pub fn submit_3d(out: &mut [u8], context: u32, size: u32, fence: Option<u64>) -> Option<usize> {
    let length = Writer::command(out, SUBMIT_3D, fence)?.u32(size)?.u32(0)?.length();
    in_context(out, context);
    Some(length)
}

/// A 2D rectangle as a box one deep, for a transfer of a 2D resource.
pub fn flat(r: Rect) -> Box3d {
    Box3d { x: r.x, y: r.y, z: 0, width: r.width, height: r.height, depth: 1 }
}

// The virgl commands (`virgl_protocol.h`'s enum virgl_context_cmd).
pub mod ccmd {
    pub const NOP: u32 = 0;
    pub const CREATE_OBJECT: u32 = 1;
    pub const BIND_OBJECT: u32 = 2;
    pub const DESTROY_OBJECT: u32 = 3;
    pub const SET_VIEWPORT_STATE: u32 = 4;
    pub const SET_FRAMEBUFFER_STATE: u32 = 5;
    pub const SET_VERTEX_BUFFERS: u32 = 6;
    pub const CLEAR: u32 = 7;
    pub const DRAW_VBO: u32 = 8;
    pub const RESOURCE_INLINE_WRITE: u32 = 9;
    pub const SET_SAMPLER_VIEWS: u32 = 10;
    pub const SET_INDEX_BUFFER: u32 = 11;
    pub const SET_CONSTANT_BUFFER: u32 = 12;
    pub const SET_STENCIL_REF: u32 = 13;
    pub const SET_BLEND_COLOR: u32 = 14;
    pub const SET_SCISSOR_STATE: u32 = 15;
    pub const BLIT: u32 = 16;
    pub const RESOURCE_COPY_REGION: u32 = 17;
    pub const BIND_SAMPLER_STATES: u32 = 18;
    pub const BEGIN_QUERY: u32 = 19;
    pub const END_QUERY: u32 = 20;
    pub const GET_QUERY_RESULT: u32 = 21;
    pub const SET_POLYGON_STIPPLE: u32 = 22;
    pub const SET_CLIP_STATE: u32 = 23;
    pub const SET_SAMPLE_MASK: u32 = 24;
    pub const SET_STREAMOUT_TARGETS: u32 = 25;
    pub const SET_RENDER_CONDITION: u32 = 26;
    pub const SET_UNIFORM_BUFFER: u32 = 27;
    pub const SET_SUB_CTX: u32 = 28;
    pub const CREATE_SUB_CTX: u32 = 29;
    pub const DESTROY_SUB_CTX: u32 = 30;
    pub const BIND_SHADER: u32 = 31;
    pub const SET_TESS_STATE: u32 = 32;
    pub const SET_MIN_SAMPLES: u32 = 33;
    pub const SET_SHADER_BUFFERS: u32 = 34;
    pub const SET_SHADER_IMAGES: u32 = 35;
    pub const MEMORY_BARRIER: u32 = 36;
    pub const LAUNCH_GRID: u32 = 37;
    pub const SET_FRAMEBUFFER_STATE_NO_ATTACH: u32 = 38;
    pub const TEXTURE_BARRIER: u32 = 39;
    pub const SET_ATOMIC_BUFFERS: u32 = 40;
    pub const SET_DEBUG_FLAGS: u32 = 41;
    pub const GET_QUERY_RESULT_QBO: u32 = 42;
    pub const TRANSFER3D: u32 = 43;
    pub const END_TRANSFERS: u32 = 44;
    pub const COPY_TRANSFER3D: u32 = 45;
    pub const SET_TWEAKS: u32 = 46;
    pub const CLEAR_TEXTURE: u32 = 47;
    pub const PIPE_RESOURCE_CREATE: u32 = 48;
    pub const PIPE_RESOURCE_SET_TYPE: u32 = 49;
    pub const GET_MEMORY_INFO: u32 = 50;
    pub const EMIT_STRING_MARKER: u32 = 51;
    pub const LINK_SHADER: u32 = 52;
    pub const CREATE_VIDEO_CODEC: u32 = 53;
    pub const END_FRAME: u32 = 60;
    pub const CLEAR_SURFACE: u32 = 61;
}

/// The objects CREATE_OBJECT makes (`enum virgl_object_type`).
pub mod object {
    pub const BLEND: u32 = 1;
    pub const RASTERIZER: u32 = 2;
    pub const DSA: u32 = 3;
    pub const SHADER: u32 = 4;
    pub const VERTEX_ELEMENTS: u32 = 5;
    pub const SAMPLER_VIEW: u32 = 6;
    pub const SAMPLER_STATE: u32 = 7;
    pub const SURFACE: u32 = 8;
    pub const QUERY: u32 = 9;
    pub const STREAMOUT_TARGET: u32 = 10;
    pub const MSAA_SURFACE: u32 = 11;
}

/// A command's header word: `command`, of `object` type, `length`
/// words after it.
pub const fn header(command: u32, object: u32, length: u32) -> u32 {
    command | (object << 8) | (length << 16)
}

/// Why a stream was refused, and at which word (of the stream) the
/// command that was refused starts.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refusal {
    /// The stream's bytes are not whole words, it is empty, or longer
    /// than SUBMIT_MAX.
    Size,
    /// A command's length runs past the stream's end.
    Truncated { at: usize },
    /// A command the driver does not carry: unknown, or one that makes
    /// resources or debug state (see the module's words).
    Command { at: usize, command: u32 },
    /// CREATE_OBJECT of an object type the driver does not know.
    Object { at: usize, object: u32 },
    /// A resource that is not the program's, named at word `word` of
    /// the command.
    Resource { at: usize, word: usize, resource: u32 },
}

/// The words of `command` (its header's low byte; `object` for
/// CREATE_OBJECT) that name a resource, given `length` words after the
/// header: each such word's index, counting the header as 0, passed to
/// `each` - or the reason the command is not carried at all.
fn resources_named(command: u32, object: u32, length: usize, mut each: impl FnMut(usize) -> bool) -> Result<bool, Option<u32>> {
    use ccmd::*;
    // Words at `first`, `first + step`, ... up to `length`.
    let mut every = |first: usize, step: usize| -> bool {
        let mut word = first;
        while word <= length {
            if !each(word) {
                return false;
            }
            word += step;
        }
        true
    };
    let ok = match command {
        CREATE_OBJECT => match object {
            object::SURFACE | object::SAMPLER_VIEW | object::STREAMOUT_TARGET | object::MSAA_SURFACE => every(2, usize::MAX / 2),
            object::QUERY => every(4, usize::MAX / 2),
            object::BLEND | object::RASTERIZER | object::DSA | object::SHADER | object::VERTEX_ELEMENTS | object::SAMPLER_STATE => true,
            other => return Err(Some(other)),
        },
        // stride, offset, resource - three words a buffer.
        SET_VERTEX_BUFFERS => every(3, 3),
        // The indirect buffer, and the indirect count's.
        DRAW_VBO => every(15, usize::MAX / 2) && every(20, usize::MAX / 2),
        RESOURCE_INLINE_WRITE | SET_INDEX_BUFFER | TRANSFER3D | CLEAR_TEXTURE | GET_MEMORY_INFO => every(1, usize::MAX / 2),
        BLIT => every(4, usize::MAX / 2) && every(13, usize::MAX / 2),
        RESOURCE_COPY_REGION => every(1, usize::MAX / 2) && every(6, usize::MAX / 2),
        SET_UNIFORM_BUFFER => every(5, usize::MAX / 2),
        // shader, start, then offset, length, resource a buffer.
        SET_SHADER_BUFFERS => every(5, 3),
        // shader, start, then format, access, offset, size, resource.
        SET_SHADER_IMAGES => every(7, 5),
        LAUNCH_GRID => every(7, usize::MAX / 2),
        // start, then offset, length, resource a buffer.
        SET_ATOMIC_BUFFERS => every(4, 3),
        GET_QUERY_RESULT_QBO => every(2, usize::MAX / 2),
        COPY_TRANSFER3D => every(1, usize::MAX / 2) && every(12, usize::MAX / 2),
        // Commands naming no resource: state, objects by the context's
        // own handles (surfaces, views, queries, shaders), sub-contexts.
        NOP | BIND_OBJECT | DESTROY_OBJECT | SET_VIEWPORT_STATE | SET_FRAMEBUFFER_STATE | CLEAR | SET_SAMPLER_VIEWS | SET_CONSTANT_BUFFER
        | SET_STENCIL_REF | SET_BLEND_COLOR | SET_SCISSOR_STATE | BIND_SAMPLER_STATES | BEGIN_QUERY | END_QUERY | GET_QUERY_RESULT
        | SET_POLYGON_STIPPLE | SET_CLIP_STATE | SET_SAMPLE_MASK | SET_STREAMOUT_TARGETS | SET_RENDER_CONDITION | SET_SUB_CTX
        | CREATE_SUB_CTX | DESTROY_SUB_CTX | BIND_SHADER | SET_TESS_STATE | SET_MIN_SAMPLES | MEMORY_BARRIER
        | SET_FRAMEBUFFER_STATE_NO_ATTACH | TEXTURE_BARRIER | END_TRANSFERS | SET_TWEAKS | EMIT_STRING_MARKER | LINK_SHADER
        | CLEAR_SURFACE => true,
        // Not carried: SET_DEBUG_FLAGS (the host's logging, a debugging
        // aid), PIPE_RESOURCE_CREATE and _SET_TYPE (resources made
        // inside a stream, for blobs - every resource is the driver's
        // to make), the video commands, and anything newer.
        _ => return Err(None),
    };
    Ok(ok)
}

/// `words`, a program's command stream, checked: every command known
/// and carried, none past the end, every resource it names `owned` (0,
/// none, always is). Run on the driver's own copy - never on memory the
/// program can still write, or it could change a word after the check.
pub fn check(words: &[u32], owned: impl Fn(u32) -> bool) -> Result<(), Refusal> {
    if words.is_empty() || words.len() * 4 > SUBMIT_MAX {
        return Err(Refusal::Size);
    }
    let mut at = 0;
    while at < words.len() {
        let head = words[at];
        let command = head & 0xff;
        let object = (head >> 8) & 0xff;
        let length = (head >> 16) as usize;
        if at + 1 + length > words.len() {
            return Err(Refusal::Truncated { at });
        }
        let body = &words[at + 1..at + 1 + length];
        let mut refused = None;
        let named = resources_named(command, object, length, |word| {
            let resource = body[word - 1];
            if resource == 0 || owned(resource) {
                true
            } else {
                refused = Some(Refusal::Resource { at, word, resource });
                false
            }
        });
        match named {
            Ok(true) => {}
            Ok(false) => return Err(refused.unwrap_or(Refusal::Truncated { at })),
            Err(Some(object)) => return Err(Refusal::Object { at, object }),
            Err(None) => return Err(Refusal::Command { at, command }),
        }
        at += 1 + length;
    }
    Ok(())
}

/// A program's arena (its resources' guest memory) handed out in
/// pieces, one a resource: first fit, each piece `ALIGN`-aligned, at
/// most `N` pieces. Also the program's list of resources: a number is
/// the program's exactly while it has a piece here (one of 0 bytes for
/// a resource with no memory).
pub struct Pieces<const N: usize> {
    /// (resource, offset, size), kept in the order of the resources'
    /// numbers - the driver numbers them upward - to find one by
    /// halving.
    used: [(u32, u64, u64); N],
    count: usize,
    bytes: u64,
}

/// Every piece starts on this many bytes: enough for any format's
/// rows (virgl's resources are laid out from their start).
pub const ALIGN: u64 = 256;

impl<const N: usize> Pieces<N> {
    /// An arena of `bytes`.
    pub const fn new(bytes: u64) -> Self {
        Pieces { used: [(0, 0, 0); N], count: 0, bytes }
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub fn count(&self) -> usize {
        self.count
    }

    fn find(&self, resource: u32) -> Result<usize, usize> {
        self.used[..self.count].binary_search_by_key(&resource, |&(id, _, _)| id)
    }

    /// Whether `resource` is one of this arena's.
    pub fn owns(&self, resource: u32) -> bool {
        self.find(resource).is_ok()
    }

    /// `resource`'s piece: its offset and size.
    pub fn piece(&self, resource: u32) -> Option<(u64, u64)> {
        self.find(resource).ok().map(|n| (self.used[n].1, self.used[n].2))
    }

    /// A piece of `size` bytes for `resource` (a new number, above every
    /// number here): its offset. None if the arena has no gap that
    /// big, or N pieces are out.
    pub fn take(&mut self, resource: u32, size: u64) -> Option<u64> {
        if self.count == N || self.find(resource).is_ok() || self.count > 0 && resource < self.used[self.count - 1].0 {
            return None;
        }
        let offset = if size == 0 {
            0
        } else {
            // The pieces in the order of their places, then the first gap.
            let mut places = [(0u64, 0u64); N];
            let mut n = 0;
            for &(_, offset, length) in &self.used[..self.count] {
                if length > 0 {
                    places[n] = (offset, offset + length);
                    n += 1;
                }
            }
            places[..n].sort_unstable();
            let mut free = 0u64;
            let mut found = None;
            for &(start, end) in &places[..n] {
                if start >= free && start - free >= size {
                    found = Some(free);
                    break;
                }
                free = free.max(end.next_multiple_of(ALIGN));
            }
            match found {
                Some(at) => at,
                None if free.checked_add(size)? <= self.bytes => free,
                None => return None,
            }
        };
        self.used[self.count] = (resource, offset, size);
        self.count += 1;
        Some(offset)
    }

    /// `resource`'s piece given back: whether it was one.
    pub fn give_back(&mut self, resource: u32) -> bool {
        match self.find(resource) {
            Ok(n) => {
                self.used.copy_within(n + 1..self.count, n);
                self.count -= 1;
                true
            }
            Err(_) => false,
        }
    }

    /// Every resource here, in order.
    pub fn resources(&self) -> impl Iterator<Item = u32> + '_ {
        self.used[..self.count].iter().map(|&(id, _, _)| id)
    }
}

/// The physical runs of `length` bytes at `offset` of an arena whose
/// memory is `runs` (each its physical address and bytes, in order),
/// one entry each into `out`: how many. None if the arena is shorter,
/// or `out` too small.
pub fn runs_of(runs: &[(u64, u64)], offset: u64, length: u64, out: &mut [(u64, u64)]) -> Option<usize> {
    let mut skip = offset;
    let mut left = length;
    let mut n = 0;
    for &(physical, bytes) in runs {
        if left == 0 {
            break;
        }
        if skip >= bytes {
            skip -= bytes;
            continue;
        }
        let take = (bytes - skip).min(left);
        *out.get_mut(n)? = (physical + skip, take);
        n += 1;
        left -= take;
        skip = 0;
    }
    (left == 0).then_some(n)
}

/// A transfer's bytes in the resource's memory: from `offset`, `depth`
/// layers `layer_stride` apart, each `height` rows `stride` apart, each
/// row `row` bytes. Where it ends, None on overflow. The host checks
/// against the backing too; the driver checks first against the
/// program's piece.
pub fn transfer_end(t: &Transfer3d, row: u64) -> Option<u64> {
    let a = t.area;
    if a.width == 0 || a.height == 0 || a.depth == 0 {
        return Some(t.offset);
    }
    let last_layer = u64::from(a.depth - 1).checked_mul(u64::from(t.layer_stride))?;
    let last_row = u64::from(a.height - 1).checked_mul(u64::from(t.stride))?;
    t.offset.checked_add(last_layer)?.checked_add(last_row)?.checked_add(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn control_commands_are_laid_out_as_the_spec_says() {
        let mut out = [0u8; 128];
        let n = ctx_create(&mut out, 7, b"glspin").unwrap();
        assert_eq!(n, CTX_CREATE_SIZE);
        assert_eq!(word(&out, 0), CTX_CREATE);
        assert_eq!(word(&out, 16), 7, "the context in the header");
        assert_eq!(word(&out, 24), 6, "the name's length");
        assert_eq!(word(&out, 28), 0, "context_init: virgl");
        assert_eq!(&out[32..38], b"glspin");
        assert!(out[38..96].iter().all(|&b| b == 0));
        // A name of 64 bytes and one longer, cut.
        let n = ctx_create(&mut out, 1, &[b'x'; 80]).unwrap();
        assert_eq!(n, CTX_CREATE_SIZE);
        assert_eq!(word(&out, 24), 64);

        let n = ctx_resource(&mut out, true, 3, 0x105).unwrap();
        assert_eq!((n, word(&out, 0), word(&out, 16), word(&out, 24)), (32, CTX_ATTACH_RESOURCE, 3, 0x105));
        let n = ctx_resource(&mut out, false, 3, 0x105).unwrap();
        assert_eq!((n, word(&out, 0)), (32, CTX_DETACH_RESOURCE));
        assert_eq!(ctx_destroy(&mut out, 9), Some(HEADER));
        assert_eq!((word(&out, 0), word(&out, 16)), (CTX_DESTROY, 9));

        let r = Resource3d { target: 2, format: 1, bind: 2, width: 640, height: 480, depth: 1, array_size: 1, last_level: 0, nr_samples: 0, flags: 0 };
        let n = create_3d(&mut out, 0x101, &r).unwrap();
        assert_eq!(n, HEADER + 48);
        let fields: [u32; 11] = core::array::from_fn(|k| word(&out, HEADER + 4 * k));
        assert_eq!(fields, [0x101, 2, 1, 2, 640, 480, 1, 1, 0, 0, 0]);

        let t = Transfer3d { area: Box3d { x: 1, y: 2, z: 0, width: 3, height: 4, depth: 1 }, offset: 0x1_0000_0010, level: 0, stride: 2560, layer_stride: 0 };
        let n = transfer_3d(&mut out, false, 5, 0x101, &t, Some(77)).unwrap();
        assert_eq!(n, HEADER + 48);
        assert_eq!((word(&out, 0), word(&out, 4), word(&out, 8), word(&out, 16)), (TRANSFER_FROM_HOST_3D, 1, 77, 5));
        let box_words: [u32; 6] = core::array::from_fn(|k| word(&out, HEADER + 4 * k));
        assert_eq!(box_words, [1, 2, 0, 3, 4, 1]);
        assert_eq!(u64::from_le_bytes(out[HEADER + 24..HEADER + 32].try_into().unwrap()), 0x1_0000_0010);
        assert_eq!((word(&out, HEADER + 32), word(&out, HEADER + 36), word(&out, HEADER + 40)), (0x101, 0, 2560));
        transfer_3d(&mut out, true, 5, 0x101, &t, None).unwrap();
        assert_eq!((word(&out, 0), word(&out, 4)), (TRANSFER_TO_HOST_3D, 0));

        assert_eq!(submit_3d(&mut out, 4, 400, None), Some(SUBMIT_HEADER));
        assert_eq!((word(&out, 0), word(&out, 16), word(&out, HEADER)), (SUBMIT_3D, 4, 400));
        assert_eq!(get_capset_info(&mut out, 1), Some(HEADER + 8));
        assert_eq!((word(&out, 0), word(&out, HEADER)), (GET_CAPSET_INFO, 1));
        assert_eq!(get_capset(&mut out, 2, 1), Some(HEADER + 8));
        assert_eq!((word(&out, 0), word(&out, HEADER), word(&out, HEADER + 4)), (GET_CAPSET, 2, 1));
        // Too small a buffer: nothing.
        assert_eq!(ctx_create(&mut out[..40], 1, b"x"), None);
    }

    #[test]
    fn a_capset_info_answer_is_read() {
        let mut answer = [0u8; CAPSET_INFO_ANSWER];
        answer[..4].copy_from_slice(&OK_CAPSET_INFO.to_le_bytes());
        answer[HEADER..HEADER + 4].copy_from_slice(&2u32.to_le_bytes());
        answer[HEADER + 4..HEADER + 8].copy_from_slice(&1u32.to_le_bytes());
        answer[HEADER + 8..HEADER + 12].copy_from_slice(&1416u32.to_le_bytes());
        assert_eq!(capset_info(&answer), Some((2, 1, 1416)));
        answer[..4].copy_from_slice(&0x1200u32.to_le_bytes());
        assert_eq!(capset_info(&answer), None, "an error answer");
        assert_eq!(capset_info(&answer[..HEADER + 4]), None);
    }

    // A program owning resources 10 and 11 (and so 0, none).
    fn ours(r: u32) -> bool {
        r == 10 || r == 11
    }

    /// A stream like the one Mesa's virgl driver sends for a cleared,
    /// drawn frame, every resource ours.
    fn frame() -> alloc_free::Stream {
        let mut s = alloc_free::Stream::default();
        s.push(&[header(ccmd::CREATE_OBJECT, object::SURFACE, 5), 1, 10, 2, 0, 0]);
        s.push(&[header(ccmd::CREATE_OBJECT, object::SAMPLER_VIEW, 6), 2, 11, 2, 0, 0, 0]);
        s.push(&[header(ccmd::CREATE_OBJECT, object::QUERY, 4), 3, 0, 0, 11]);
        s.push(&[header(ccmd::CREATE_OBJECT, object::BLEND, 3), 4, 0, 0]);
        s.push(&[header(ccmd::SET_FRAMEBUFFER_STATE, 0, 3), 1, 0, 1]);
        s.push(&[header(ccmd::CLEAR, 0, 8), 4, 0, 0, 0, 0, 0, 0, 0]);
        s.push(&[header(ccmd::SET_VERTEX_BUFFERS, 0, 6), 16, 0, 10, 16, 64, 11]);
        s.push(&[header(ccmd::SET_INDEX_BUFFER, 0, 3), 11, 2, 0]);
        s.push(&[header(ccmd::SET_UNIFORM_BUFFER, 0, 5), 0, 0, 0, 64, 10]);
        let mut draw = [0u32; 21];
        draw[0] = header(ccmd::DRAW_VBO, 0, 20);
        draw[15] = 11;
        draw[20] = 10;
        s.push(&draw);
        let mut blit = [0u32; 22];
        blit[0] = header(ccmd::BLIT, 0, 21);
        blit[4] = 10;
        blit[13] = 11;
        s.push(&blit);
        let mut rcr = [0u32; 14];
        rcr[0] = header(ccmd::RESOURCE_COPY_REGION, 0, 13);
        rcr[1] = 11;
        rcr[6] = 10;
        s.push(&rcr);
        s.push(&[header(ccmd::SET_SHADER_BUFFERS, 0, 8), 1, 0, 0, 16, 10, 0, 16, 11]);
        s.push(&[header(ccmd::SET_SHADER_IMAGES, 0, 7), 1, 0, 0, 0, 0, 0, 11]);
        s.push(&[header(ccmd::SET_ATOMIC_BUFFERS, 0, 7), 0, 0, 4, 10, 0, 4, 11]);
        let mut transfer = [0u32; 14];
        transfer[0] = header(ccmd::TRANSFER3D, 0, 13);
        transfer[1] = 10;
        s.push(&transfer);
        let mut copy = [0u32; 15];
        copy[0] = header(ccmd::COPY_TRANSFER3D, 0, 14);
        copy[1] = 10;
        copy[12] = 11;
        s.push(&copy);
        s.push(&[header(ccmd::RESOURCE_INLINE_WRITE, 0, 13), 11, 0, 0, 4, 0, 0, 0, 0, 1, 1, 1, 0xabcd, 0x1234]);
        s.push(&[header(ccmd::LAUNCH_GRID, 0, 8), 1, 1, 1, 1, 1, 1, 10, 0]);
        s.push(&[header(ccmd::GET_QUERY_RESULT_QBO, 0, 6), 3, 11, 0, 0, 0, 0]);
        s.push(&[header(ccmd::CLEAR_TEXTURE, 0, 12), 10, 0, 0, 0, 0, 1, 1, 1, 0, 0, 0, 0]);
        s.push(&[header(ccmd::GET_MEMORY_INFO, 0, 1), 11]);
        s.push(&[header(ccmd::NOP, 0, 0)]);
        s.push(&[header(ccmd::SET_TWEAKS, 0, 2), 1, 1]);
        s
    }

    mod alloc_free {
        /// A command stream built in a fixed buffer (the crate is no_std).
        pub struct Stream {
            pub words: [u32; 1024],
            pub len: usize,
        }
        impl Default for Stream {
            fn default() -> Self {
                Stream { words: [0; 1024], len: 0 }
            }
        }
        impl Stream {
            pub fn push(&mut self, command: &[u32]) {
                self.words[self.len..self.len + command.len()].copy_from_slice(command);
                self.len += command.len();
            }
            pub fn words(&self) -> &[u32] {
                &self.words[..self.len]
            }
        }
    }

    #[test]
    fn a_frame_of_our_own_resources_is_taken() {
        let s = frame();
        assert_eq!(check(s.words(), ours), Ok(()));
    }

    #[test]
    fn every_resource_word_is_checked() {
        // Each word the checker reads as a resource, found by asking it:
        // the words it looks up are exactly the ones a mutation to
        // another's resource is refused at - and every one of the frame's
        // resource words (written 10 or 11 above) is one of them.
        let s = frame();
        let mut refused = 0;
        for k in 0..s.len {
            if s.words[k] != 10 && s.words[k] != 11 {
                continue;
            }
            let mut words = s.words;
            words[k] = 99; // not ours
            match check(&words[..s.len], ours) {
                Err(Refusal::Resource { resource: 99, at, word }) => {
                    assert_eq!(at + word, k, "refused at the word changed");
                    refused += 1;
                }
                other => panic!("word {k} changed to another's resource: {other:?}"),
            }
        }
        // The frame's 26 resource words: one in each command naming one,
        // two in vertex buffers, draw, blit, copy region, shader and
        // atomic buffers and the copy transfer.
        assert_eq!(refused, 26);
    }

    #[test]
    fn words_that_are_not_resources_are_not_read_as_ones() {
        // Changing any word that is not a resource number (and not a
        // header) to 99 is still taken: the checker does not refuse what
        // it should carry. (Headers are changed in the next test.)
        let s = frame();
        let mut headers = [false; 1024];
        let mut at = 0;
        while at < s.len {
            headers[at] = true;
            at += 1 + (s.words[at] >> 16) as usize;
        }
        for k in 0..s.len {
            if headers[k] || s.words[k] == 10 || s.words[k] == 11 {
                continue;
            }
            let mut words = s.words;
            words[k] = 99;
            assert_eq!(check(&words[..s.len], ours), Ok(()), "word {k}");
        }
    }

    #[test]
    fn unknown_and_refused_commands_and_objects() {
        for command in [ccmd::SET_DEBUG_FLAGS, ccmd::PIPE_RESOURCE_CREATE, ccmd::PIPE_RESOURCE_SET_TYPE, ccmd::CREATE_VIDEO_CODEC, 55, ccmd::END_FRAME, 62, 200, 255] {
            let words = [header(ccmd::NOP, 0, 0), header(command, 0, 2), 1, 2];
            assert_eq!(check(&words, ours), Err(Refusal::Command { at: 1, command }), "command {command}");
        }
        for object in [0, 12, 255] {
            let words = [header(ccmd::CREATE_OBJECT, object, 2), 1, 10];
            assert_eq!(check(&words, ours), Err(Refusal::Object { at: 0, object }));
        }
        // The other commands named no resource: each taken with any words.
        for command in 0..=ccmd::CLEAR_SURFACE {
            let words = [header(command, object::BLEND, 3), 1, 2, 3];
            let refused = check(&words, |_| false);
            match command {
                ccmd::SET_DEBUG_FLAGS | ccmd::PIPE_RESOURCE_CREATE | ccmd::PIPE_RESOURCE_SET_TYPE | 53..=60 => assert!(matches!(refused, Err(Refusal::Command { .. }))),
                // Those naming a resource within three words.
                ccmd::SET_VERTEX_BUFFERS | ccmd::RESOURCE_INLINE_WRITE | ccmd::SET_INDEX_BUFFER | ccmd::TRANSFER3D | ccmd::CLEAR_TEXTURE | ccmd::GET_MEMORY_INFO | ccmd::RESOURCE_COPY_REGION | ccmd::COPY_TRANSFER3D | ccmd::GET_QUERY_RESULT_QBO => {
                    assert!(matches!(refused, Err(Refusal::Resource { .. })), "command {command}: {refused:?}")
                }
                _ => assert_eq!(refused, Ok(()), "command {command}"),
            }
        }
    }

    #[test]
    fn sizes_and_truncation() {
        assert_eq!(check(&[], ours), Err(Refusal::Size));
        let long = [0u32; SUBMIT_MAX / 4 + 1];
        assert_eq!(check(&long, ours), Err(Refusal::Size));
        let full = [0u32; SUBMIT_MAX / 4];
        assert_eq!(check(&full, ours), Ok(()), "SUBMIT_MAX of NOPs");
        // A length past the end, by one word.
        assert_eq!(check(&[header(ccmd::CLEAR, 0, 8), 0, 0, 0, 0, 0, 0, 0], ours), Err(Refusal::Truncated { at: 0 }));
        assert_eq!(check(&[header(ccmd::NOP, 0, 0), header(ccmd::NOP, 0, 1)], ours), Err(Refusal::Truncated { at: 1 }));
        // The resource word of a short command is not read past it.
        assert_eq!(check(&[header(ccmd::SET_UNIFORM_BUFFER, 0, 4), 0, 0, 0, 0], ours), Ok(()));
        assert_eq!(check(&[header(ccmd::CREATE_OBJECT, object::QUERY, 3), 1, 0, 0], ours), Ok(()));
        // A buffer list one word short of a whole buffer: the resource
        // word of the last is not there.
        assert_eq!(check(&[header(ccmd::SET_VERTEX_BUFFERS, 0, 5), 0, 0, 10, 0, 0], ours), Ok(()));
    }

    #[test]
    fn pieces_first_fit_aligned_and_given_back() {
        let mut p = Pieces::<4>::new(4096);
        assert_eq!(p.take(1, 100), Some(0));
        assert_eq!(p.take(2, 1000), Some(256));
        assert_eq!(p.take(3, 0), Some(0), "no memory: no place");
        assert!(p.owns(1) && p.owns(2) && p.owns(3) && !p.owns(4));
        assert_eq!(p.take(4, 3000), None, "1280 + 3000 > 4096");
        assert_eq!(p.take(4, 2816), Some(1280));
        assert_eq!(p.take(5, 1), None, "four pieces out");
        assert!(p.give_back(2));
        assert!(!p.give_back(2), "only once");
        assert!(!p.owns(2));
        assert_eq!(p.take(5, 1024), Some(256), "the gap 2 left, first fit");
        assert_eq!(p.piece(5), Some((256, 1024)));
        assert!(p.give_back(1));
        assert_eq!(p.take(5, 1), None, "a number twice (with room for it)");
        assert!(p.give_back(3) && p.give_back(4) && p.give_back(5));
        assert_eq!(p.count(), 0);
        assert_eq!(p.take(6, 4096), Some(0), "the whole arena");
        assert_eq!(p.take(2, 0), None, "numbers only go up");
    }

    #[test]
    fn runs_of_a_piece() {
        let runs = [(0x10_0000, 0x1000), (0x30_0000, 0x2000), (0x50_0000, 0x1000)];
        let mut out = [(0, 0); 4];
        assert_eq!(runs_of(&runs, 0x800, 0x1000, &mut out), Some(2));
        assert_eq!(&out[..2], &[(0x10_0800, 0x800), (0x30_0000, 0x800)]);
        assert_eq!(runs_of(&runs, 0x1000, 0x2000, &mut out), Some(1));
        assert_eq!(out[0], (0x30_0000, 0x2000));
        assert_eq!(runs_of(&runs, 0x2fff, 0x1001, &mut out), Some(2));
        assert_eq!(&out[..2], &[(0x30_1fff, 1), (0x50_0000, 0x1000)]);
        assert_eq!(runs_of(&runs, 0x3000, 0x1001, &mut out), None, "past the arena");
        assert_eq!(runs_of(&runs, 0, 0x4000, &mut out[..2]), None, "too many runs for out");
        assert_eq!(runs_of(&runs, 0, 0x4000, &mut out), Some(3));
    }

    #[test]
    fn transfer_ends() {
        let t = Transfer3d { area: Box3d { x: 0, y: 0, z: 0, width: 4, height: 3, depth: 2 }, offset: 100, level: 0, stride: 64, layer_stride: 1000 };
        assert_eq!(transfer_end(&t, 16), Some(100 + 1000 + 128 + 16));
        let empty = Transfer3d { area: Box3d { width: 0, ..t.area }, ..t };
        assert_eq!(transfer_end(&empty, 16), Some(100));
        let huge = Transfer3d { area: Box3d { height: u32::MAX, depth: u32::MAX, ..t.area }, offset: u64::MAX - 10, stride: u32::MAX, layer_stride: u32::MAX, ..t };
        assert_eq!(transfer_end(&huge, 16), None);
    }
}
