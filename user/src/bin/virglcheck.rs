//! virglcheck: the GPU's 3D contexts checked from a program (K229,
//! k229-virgl-1) - what `virgl64-test` runs on a machine whose virtio
//! GPU has VIRGL (QEMU's virtio-gpu-gl-pci, TAAJ_GPU).
//!
//!   virglcheck [FRAMES]
//!
//! (Its manifest gives it "gpu3d" alone.)
//!
//! It opens a context and, through it, has the host:
//! 1. clear a 64x64 texture to a colour (a surface, the framebuffer
//!    state, CLEAR) and copies it back (TRANSFER_FROM_HOST_3D): every
//!    pixel that colour;
//! 2. take a pattern written into a second texture's memory
//!    (TRANSFER_TO_HOST_3D), copy it into the first on the host
//!    (RESOURCE_COPY_REGION) and give the first back: the pattern;
//! and checks that the driver refuses, each answered REFUSED or
//! BAD_REQUEST and the context still working after:
//! 3. a stream naming resource 1 - the display's screen (gpu's RESOURCE)
//!    - as a copy's destination, and as a surface;
//! 4. Transfer and Destroy of resource 1;
//! 5. a second context (as another program would hold) naming the first
//!    context's texture, in a stream and in a Transfer;
//! 6. streams of the wrong size: not whole words, longer than SUBMIT_MAX,
//!    past the arena's end, and a command cut short;
//! 7. commands the driver does not carry: PIPE_RESOURCE_CREATE (a
//!    resource made inside a stream) and SET_DEBUG_FLAGS.
//! Then (FRAMES, 200 by default) it times a frame's round trip as a GL
//! program's would be: a clear of a 1024x768 texture submitted, and the
//! whole picture copied back - the median and the least, in
//! microseconds.
//!
//! The verdict is the last line: "virglcheck: N checks passed", exit 0;
//! "virglcheck: FAILED: ...", exit 1; "virglcheck: no 3D: ..." when the
//! device has no VIRGL (exit 2) - virgl64-test's skip says so.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use taaj::gpu3d::{Area, Gpu3d, Gpu3dError, Resource, FROM_HOST, TO_HOST};
use taaj::println;
use virtio::virgl::{ccmd, header, object, SUBMIT_MAX};

taaj::program!(main);

/// Each line also to the kernel's log as `[virglcheck] ...`: the boot
/// test reads the serial line, where the shell's output may not be.
macro_rules! say {
    ($($arg:tt)*) => {{
        let line = alloc::format!($($arg)*);
        println!("{line}");
        let _ = taaj::debug_write(alloc::format!("[virglcheck] {line}\n").as_bytes());
    }};
}

/// virgl's names (Mesa's virgl_hw.h and p_defines.h).
const PIPE_TEXTURE_2D: u32 = 2;
const VIRGL_FORMAT_B8G8R8A8_UNORM: u32 = 1;
const VIRGL_BIND_RENDER_TARGET: u32 = 1 << 1;
const VIRGL_BIND_SAMPLER_VIEW: u32 = 1 << 3;
const PIPE_CLEAR_COLOR0: u32 = 1 << 2;
/// The display's screen resource in gpu.rs (RESOURCE): never a
/// program's.
const SCREEN: u32 = 1;
/// Where in the arena the streams are written, from its end: past
/// every resource's piece (the driver gives pieces from the start).
const STREAM_ROOM: usize = 256 << 10;

/// A stream being built.
#[derive(Default)]
struct Stream(Vec<u32>);

impl Stream {
    fn push(&mut self, words: &[u32]) -> &mut Self {
        self.0.extend_from_slice(words);
        self
    }

    /// A sub-context of its own, as Mesa's virgl makes one per GL context.
    fn sub_context(&mut self, id: u32) -> &mut Self {
        self.push(&[header(ccmd::CREATE_SUB_CTX, 0, 1), id]).push(&[header(ccmd::SET_SUB_CTX, 0, 1), id])
    }

    /// Surface `handle` on `resource`, the framebuffer its one colour
    /// buffer, cleared to (r, g, b, a).
    fn clear(&mut self, handle: u32, resource: u32, [r, g, b, a]: [f32; 4]) -> &mut Self {
        self.push(&[header(ccmd::CREATE_OBJECT, object::SURFACE, 5), handle, resource, VIRGL_FORMAT_B8G8R8A8_UNORM, 0, 0])
            .push(&[header(ccmd::SET_FRAMEBUFFER_STATE, 0, 3), 1, 0, handle])
            .push(&[header(ccmd::CLEAR, 0, 8), PIPE_CLEAR_COLOR0, r.to_bits(), g.to_bits(), b.to_bits(), a.to_bits(), 0, 0, 0])
            .push(&[header(ccmd::DESTROY_OBJECT, object::SURFACE, 1), handle])
    }

    /// RESOURCE_COPY_REGION: `width` x `height` from (0, 0) of `from` to
    /// (0, 0) of `to`.
    fn copy(&mut self, to: u32, from: u32, width: u32, height: u32) -> &mut Self {
        self.push(&[header(ccmd::RESOURCE_COPY_REGION, 0, 13), to, 0, 0, 0, 0, from, 0, 0, 0, 0, width, height, 1])
    }

    /// The stream into `gpu`'s arena, STREAM_ROOM from its end, and submitted.
    fn submit(&self, gpu: &mut Gpu3d) -> Result<(), Gpu3dError> {
        let bytes = self.0.len() * 4;
        let at = gpu.bytes() as usize - STREAM_ROOM;
        let arena = gpu.arena();
        for (n, word) in self.0.iter().enumerate() {
            arena[at + 4 * n..at + 4 * n + 4].copy_from_slice(&word.to_le_bytes());
        }
        gpu.submit(at as u64, bytes as u32)
    }
}

fn texture(width: u32, height: u32) -> Resource {
    Resource {
        target: PIPE_TEXTURE_2D,
        format: VIRGL_FORMAT_B8G8R8A8_UNORM,
        bind: VIRGL_BIND_RENDER_TARGET | VIRGL_BIND_SAMPLER_VIEW,
        width,
        height,
        depth: 1,
        array_size: 1,
        last_level: 0,
        nr_samples: 0,
        flags: 0,
    }
}

fn whole(width: u32, height: u32) -> Area {
    Area { x: 0, y: 0, z: 0, width, height, depth: 1 }
}

/// The checks' tally: each passed one counted, the first failure kept.
struct Tally {
    passed: u32,
    failed: Option<alloc::string::String>,
}

impl Tally {
    fn check(&mut self, ok: bool, what: &str) {
        if ok {
            self.passed += 1;
        } else {
            say!("check failed: {what}");
            if self.failed.is_none() {
                self.failed = Some(alloc::string::String::from(what));
            }
        }
    }

    fn refused<T: core::fmt::Debug>(&mut self, result: Result<T, Gpu3dError>, what: &str) {
        let ok = matches!(result, Err(Gpu3dError::Status(1 | 4)));
        if !ok {
            say!("{what}: {result:?}, not refused");
        }
        self.check(ok, what);
    }
}

/// How many of the `width` x `height` B8G8R8A8 pixels at `at` of the
/// arena are not `want` (each channel within 1 of it).
fn differing(arena: &[u8], at: usize, width: usize, height: usize, want: impl Fn(usize, usize) -> [u8; 4]) -> usize {
    let mut wrong = 0;
    for y in 0..height {
        for x in 0..width {
            let p = &arena[at + (y * width + x) * 4..][..4];
            let w = want(x, y);
            if p.iter().zip(w).any(|(&a, b)| a.abs_diff(b) > 1) {
                wrong += 1;
            }
        }
    }
    wrong
}

fn main() -> i64 {
    let arguments = taaj::command_line().arguments;
    let frames = arguments.first().and_then(|a| a.parse::<u32>().ok()).unwrap_or(200);
    let mut gpu = match Gpu3d::open(0) {
        Ok(gpu) => gpu,
        Err(Gpu3dError::No3d) => {
            say!("no 3D: the GPU has no VIRGL, or this program has no gpu3d");
            return 2;
        }
        Err(error) => {
            say!("FAILED: no context: {error:?}");
            return 1;
        }
    };
    let (capset, version) = gpu.capset();
    let mut caps = [0u8; 4096];
    let caps_bytes = gpu.caps(&mut caps).unwrap_or(0);
    say!("context {}, arena {} KiB, capability set {capset} version {version} ({caps_bytes} bytes)", gpu.context(), gpu.bytes() / 1024);
    let mut t = Tally { passed: 0, failed: None };
    t.check(caps_bytes > 0 && (capset == 1 || capset == 2), "a capability set");

    // 1. A clear, copied back.
    let side = 64u32;
    let size = side * side * 4;
    let (a, a_at) = match gpu.create(&texture(side, side), size) {
        Ok(made) => made,
        Err(error) => {
            say!("FAILED: no texture: {error:?}");
            return 1;
        }
    };
    let mut s = Stream::default();
    s.sub_context(1).clear(1, a, [1.0, 0.5, 0.25, 1.0]);
    t.check(s.submit(&mut gpu).is_ok(), "a clear submitted");
    t.check(gpu.transfer(a, FROM_HOST, 0, &whole(side, side), 0, side * 4, 0).is_ok(), "the texture copied back");
    let wrong = differing(gpu.arena(), a_at as usize, side as usize, side as usize, |_, _| [0x40, 0x80, 0xff, 0xff]);
    say!("the clear: {wrong} of {} pixels not (1.0, 0.5, 0.25, 1.0)", side * side);
    t.check(wrong == 0, "every pixel the clear's colour");

    // 2. A pattern up, copied on the host, back.
    let (b, b_at) = gpu.create(&texture(side, side), size).unwrap_or((0, 0));
    t.check(b != 0, "a second texture");
    let pattern = |x: usize, y: usize| [(x * 4) as u8, (y * 4) as u8, (x ^ y) as u8, 0xff];
    for y in 0..side as usize {
        for x in 0..side as usize {
            let at = b_at as usize + (y * side as usize + x) * 4;
            gpu.arena()[at..at + 4].copy_from_slice(&pattern(x, y));
        }
    }
    t.check(gpu.transfer(b, TO_HOST, 0, &whole(side, side), 0, side * 4, 0).is_ok(), "the pattern sent");
    let mut s = Stream::default();
    s.copy(a, b, side, side);
    t.check(s.submit(&mut gpu).is_ok(), "the copy submitted");
    gpu.arena()[a_at as usize..(a_at + u64::from(size)) as usize].fill(0);
    t.check(gpu.transfer(a, FROM_HOST, 0, &whole(side, side), 0, side * 4, 0).is_ok(), "the copy copied back");
    let wrong = differing(gpu.arena(), a_at as usize, side as usize, side as usize, pattern);
    say!("the copy: {wrong} of {} pixels not the pattern", side * side);
    t.check(wrong == 0, "every pixel the pattern");

    // 3. The screen's resource, in streams.
    let mut s = Stream::default();
    s.copy(SCREEN, a, side, side);
    t.refused(s.submit(&mut gpu), "a copy onto the screen's resource");
    let mut s = Stream::default();
    s.clear(2, SCREEN, [1.0, 0.0, 0.0, 1.0]);
    t.refused(s.submit(&mut gpu), "a surface on the screen's resource");
    // 4. ... and in requests.
    t.refused(gpu.transfer(SCREEN, FROM_HOST, 0, &whole(16, 16), 0, 64, 0), "a transfer of the screen's resource");
    t.refused(gpu.destroy(SCREEN), "the screen's resource destroyed");
    t.refused(gpu.destroy(a + 1000), "a resource that does not exist destroyed");

    // 5. Another context's resource.
    match Gpu3d::open(256) {
        Ok(mut other) => {
            let mut s = Stream::default();
            s.sub_context(1).clear(1, a, [0.0, 0.0, 1.0, 1.0]);
            t.refused(s.submit(&mut other), "another context's texture cleared");
            let mut s = Stream::default();
            s.copy(a, a, 1, 1);
            t.refused(s.submit(&mut other), "another context's texture copied");
            t.refused(other.transfer(a, FROM_HOST, 0, &whole(side, side), 0, side * 4, 0), "another context's texture copied back");
            t.refused(other.destroy(a), "another context's texture destroyed");
            // Its own works.
            let (c, c_at) = other.create(&texture(16, 16), 16 * 16 * 4).unwrap_or((0, 0));
            let mut s = Stream::default();
            s.sub_context(1).clear(1, c, [0.0, 1.0, 0.0, 1.0]);
            let cleared = c != 0 && s.submit(&mut other).is_ok() && other.transfer(c, FROM_HOST, 0, &whole(16, 16), 0, 64, 0).is_ok();
            let wrong = differing(other.arena(), c_at as usize, 16, 16, |_, _| [0, 0xff, 0, 0xff]);
            t.check(cleared && wrong == 0, "the second context's own texture cleared");
        }
        Err(error) => t.check(false, &alloc::format!("a second context: {error:?}")),
    }

    // 6. Sizes.
    let len = |gpu: &mut Gpu3d, offset: u64, length: u32| gpu.submit(offset, length);
    let bytes = gpu.bytes();
    t.refused(len(&mut gpu, bytes - STREAM_ROOM as u64, 6), "a stream not of whole words");
    t.refused(len(&mut gpu, 0, SUBMIT_MAX as u32 + 4), "a stream over SUBMIT_MAX");
    t.refused(len(&mut gpu, bytes - 8, 16), "a stream past the arena's end");
    t.refused(len(&mut gpu, u64::MAX - 3, 8), "a stream at an offset that wraps");
    t.refused(len(&mut gpu, 0, 0), "an empty stream");
    let mut s = Stream::default();
    s.push(&[header(ccmd::CLEAR, 0, 8), PIPE_CLEAR_COLOR0, 0, 0]);
    t.refused(s.submit(&mut gpu), "a command cut short");
    t.refused(gpu.transfer(a, FROM_HOST, 0, &whole(side, side), u64::from(size), side * 4, 0), "a transfer starting past its piece");
    t.refused(gpu.transfer(a, 3, 0, &whole(side, side), 0, side * 4, 0), "a transfer of no direction");
    // 7. Commands not carried.
    let mut s = Stream::default();
    s.push(&[header(ccmd::PIPE_RESOURCE_CREATE, 0, 11), 2, 1, 2, 64, 64, 1, 1, 0, 0, 0, 7]);
    t.refused(s.submit(&mut gpu), "a resource made inside a stream");
    let mut s = Stream::default();
    s.push(&[header(ccmd::SET_DEBUG_FLAGS, 0, 2), 0, 0]);
    t.refused(s.submit(&mut gpu), "the host's debug flags");
    // Still working after every refusal.
    let mut s = Stream::default();
    s.clear(3, a, [0.0, 0.0, 0.0, 1.0]);
    let ok = s.submit(&mut gpu).is_ok() && gpu.transfer(a, FROM_HOST, 0, &whole(side, side), 0, side * 4, 0).is_ok();
    let wrong = differing(gpu.arena(), a_at as usize, side as usize, side as usize, |_, _| [0, 0, 0, 0xff]);
    t.check(ok && wrong == 0, "the context works after the refusals");
    t.check(gpu.destroy(b).is_ok() && gpu.destroy(a).is_ok(), "its textures destroyed");

    // A frame's round trip: a 1024x768 clear and the picture back.
    let (w, h) = (1024u32, 768u32);
    if frames > 0 {
        match gpu.create(&texture(w, h), w * h * 4) {
            Ok((f, f_at)) => {
                let mut times = Vec::with_capacity(frames as usize);
                let mut submits = Vec::with_capacity(frames as usize);
                for n in 0..frames {
                    let shade = (n % 200) as f32 / 255.0;
                    let mut s = Stream::default();
                    s.clear(4, f, [shade, 0.25, 0.5, 1.0]);
                    let start = taaj::monotonic_ns();
                    let sent = s.submit(&mut gpu).is_ok();
                    let submitted = taaj::monotonic_ns();
                    let back = gpu.transfer(f, FROM_HOST, 0, &whole(w, h), 0, w * 4, 0).is_ok();
                    let end = taaj::monotonic_ns();
                    if !(sent && back) {
                        t.check(false, "a timed frame");
                        break;
                    }
                    submits.push((submitted - start) / 1000);
                    times.push((end - start) / 1000);
                }
                let last = differing(gpu.arena(), f_at as usize, w as usize, 1, |_, _| {
                    let shade = (((frames - 1) % 200) as f32 / 255.0 * 255.0 + 0.5) as u8;
                    [0x80, 0x40, shade, 0xff]
                });
                t.check(last == 0, "the last timed frame's first row");
                times.sort_unstable();
                submits.sort_unstable();
                if !times.is_empty() {
                    say!(
                        "{} frames of {w}x{h}: a clear submitted and the picture copied back, median {} us (least {}, the submit alone {} us)",
                        times.len(),
                        times[times.len() / 2],
                        times[0],
                        submits[submits.len() / 2]
                    );
                }
                let _ = gpu.destroy(f);
            }
            Err(error) => t.check(false, &alloc::format!("a {w}x{h} texture: {error:?}")),
        }
    }
    drop(gpu);
    match t.failed {
        None => {
            say!("{} checks passed", t.passed);
            0
        }
        Some(what) => {
            say!("FAILED: {what} ({} passed)", t.passed);
            1
        }
    }
}
