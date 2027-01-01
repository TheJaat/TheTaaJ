//! pdfrender - the PDF viewer's renderer (pdf-1, K297): the one program
//! that reads a PDF's bytes, and it is given nothing else.
//!
//! `pdfview` starts it with `taaj::start` and only a standard input: no
//! names (no registry, so no files, network, windows, settings or init),
//! no output, no kernel log. Its first act, before it receives a byte,
//! is to lower its own memory limit (the kernel's, which only goes down).
//! Everything it learns comes on its standard input (the `pdf::protocol`
//! requests), everything it says goes on the one channel HELLO handed it:
//! 64-byte answers, and pixels and text written into memory objects
//! `pdfview` made and sized. A PDF that took it over would have a
//! process with nothing to reach.
//!
//! Arguments, for the escape test only (`pdfview --test-renderer MODE`;
//! harmless: each hurts only this process): `crash` (a fault at the
//! first page drawn), `loop` (spins instead of drawing), `lie` (answers
//! with a handle and a wrong size), `hog` (takes memory until the limit
//! stops it). The PROBE request (pdfview --probe) has it try every way
//! out it knows and answer how many worked.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;

use pdf::content::Renderer;
use pdf::font::{StandIns, FACES};
use pdf::protocol::{self, Answer, Request};
use pdf::raster::Canvas;
use pdf::{Document, Limits};
use taaj::Handle;

taaj::program!(main);

/// The most memory it may use: the file is pdfview's object (mapped, not
/// copied), the canvases too; this is its own heap - decoded streams
/// (at most `Limits::decoded`, 96 MiB a call), one picture (12 Mpixels,
/// 48 MiB, and the JPEG decoder's planes), fonts and objects read.
const MEMORY: u64 = 256 << 20;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Normal,
    Crash,
    Loop,
    Lie,
    Hog,
}

fn limits() -> Limits {
    Limits { decoded: 96 << 20, picture_pixels: 12 << 20, ..Limits::default() }
}

fn main() -> i64 {
    // First, before anything is received.
    taaj::memory_limit(MEMORY);
    let mode = match taaj::arguments().first().map(alloc::string::String::as_str) {
        Some("crash") => Mode::Crash,
        Some("loop") => Mode::Loop,
        Some("lie") => Mode::Lie,
        Some("hog") => Mode::Hog,
        _ => Mode::Normal,
    };
    let Some(input) = taaj::stdin() else { return 2 };
    let mut message = [0u8; abi::MESSAGE_MAX as usize];
    let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
    // HELLO: the answer channel and the file.
    let Ok((n, k)) = taaj::receive(input, &mut message, &mut handles) else { return 3 };
    let hello = Request::decode(&message[..n]);
    let (Some(hello), 2) = (hello, k) else {
        close_all(&handles[..k]);
        return 3;
    };
    if hello.op != protocol::HELLO {
        close_all(&handles[..k]);
        return 3;
    }
    let (answer, file) = (handles[0], handles[1]);
    let say = |a: Answer| {
        let _ = taaj::send(answer, &a.encode(), &[]);
    };
    let Some(data) = map_read(file, hello.size) else {
        say(Answer { op: protocol::HELLO, id: hello.id, status: protocol::BAD_REQUEST, count: 0, a: 0.0, b: 0.0 });
        return 4;
    };
    let doc = match Document::open(data, limits()) {
        Ok(doc) => doc,
        Err(e) => {
            say(Answer { op: protocol::HELLO, id: hello.id, status: protocol::status_of(&e), count: 0, a: 0.0, b: 0.0 });
            return 0;
        }
    };
    say(Answer { op: protocol::HELLO, id: hello.id, status: protocol::OK, count: doc.page_count() as u32, a: 0.0, b: 0.0 });
    let mut stand_ins = StandIns::built_in();
    let mut renderer: Option<Renderer> = None;
    loop {
        let Ok((n, k)) = taaj::receive(input, &mut message, &mut handles) else { return 0 };
        let Some(request) = Request::decode(&message[..n]) else {
            close_all(&handles[..k]);
            continue;
        };
        let reply = |status: u32, count: u32, a: f32, b: f32| Answer { op: request.op, id: request.id, status, count, a, b };
        match request.op {
            protocol::FONTS => {
                // The faces in the mask's order, each mapped for good.
                let mut faces = StandIns::built_in().faces;
                let mut next = 0;
                for (face, slot) in faces.iter_mut().enumerate().take(FACES) {
                    if request.size & (1 << face) != 0 && next < k {
                        if let Some(bytes) = map_read(handles[next], u64::MAX) {
                            *slot = Some(bytes);
                        }
                        next += 1;
                    }
                }
                close_all(&handles[next..k]);
                stand_ins = StandIns { faces };
                renderer = None;
            }
            protocol::SIZE => {
                close_all(&handles[..k]);
                match doc.page(request.page as usize) {
                    Ok(page) => {
                        let (w, h) = page.size();
                        say(reply(protocol::OK, 0, w.clamp(1.0, protocol::POINTS_MAX), h.clamp(1.0, protocol::POINTS_MAX)));
                    }
                    Err(e) => say(reply(protocol::status_of(&e), 0, 0.0, 0.0)),
                }
            }
            protocol::RENDER => {
                if k != 1 {
                    close_all(&handles[..k]);
                    say(reply(protocol::BAD_REQUEST, 0, 0.0, 0.0));
                    continue;
                }
                match mode {
                    Mode::Crash => unsafe {
                        // A fault, on purpose: the kernel ends the process.
                        core::ptr::write_volatile(8 as *mut u64, 1);
                    },
                    Mode::Loop => loop {
                        core::hint::spin_loop();
                    },
                    Mode::Lie => {
                        // An answer with a handle, then one too short.
                        let _ = taaj::send(answer, &reply(protocol::OK, 0, 0.0, 0.0).encode(), &[handles[0]]);
                        let _ = taaj::send(answer, b"short", &[]);
                        continue;
                    }
                    Mode::Hog => {
                        let mut kept: Vec<Vec<u8>> = Vec::new();
                        loop {
                            kept.push(alloc::vec![1u8; 1 << 20]);
                        }
                    }
                    Mode::Normal => {}
                }
                let canvas = handles[0];
                let status = draw(renderer.get_or_insert_with(|| Renderer::new(&doc, stand_ins)), request, canvas);
                let _ = taaj::close(canvas);
                say(reply(status, 0, 0.0, 0.0));
            }
            protocol::TEXT => {
                if k != 1 {
                    close_all(&handles[..k]);
                    say(reply(protocol::BAD_REQUEST, 0, 0.0, 0.0));
                    continue;
                }
                let buffer = handles[0];
                let r = renderer.get_or_insert_with(|| Renderer::new(&doc, stand_ins));
                let (status, count) = match r.text(request.page as usize) {
                    Ok(text) => {
                        let mut bytes = alloc::vec![0u8; protocol::TEXT_BYTES];
                        let count = protocol::encode_text(&text, &mut bytes);
                        let used = count * protocol::RECORD;
                        if write_all(buffer, &bytes[..used]) {
                            (protocol::OK, count as u32)
                        } else {
                            (protocol::BAD_REQUEST, 0)
                        }
                    }
                    Err(e) => (protocol::status_of(&e), 0),
                };
                let _ = taaj::close(buffer);
                say(reply(status, count, 0.0, 0.0));
            }
            protocol::PROBE => {
                close_all(&handles[..k]);
                let (escapes, tries) = probe(file, answer);
                say(reply(protocol::OK, escapes, tries as f32, 0.0));
            }
            _ => {
                close_all(&handles[..k]);
                say(reply(protocol::BAD_REQUEST, 0, 0.0, 0.0));
            }
        }
    }
}

fn close_all(handles: &[Handle]) {
    for &h in handles {
        let _ = taaj::close(h);
    }
}

/// A memory object mapped to read, as a slice for the process's life -
/// at most `most` bytes of it.
fn map_read(memory: Handle, most: u64) -> Option<&'static [u8]> {
    let size = taaj::memory_size(memory).ok()?.min(most);
    if size == 0 {
        return None;
    }
    let at = taaj::memory_map(memory, false).ok()?;
    // Safety: the mapping is never unmapped; the object is sealed (the
    // PDF, the fonts), so nobody changes its bytes under the slice.
    Some(unsafe { core::slice::from_raw_parts(at, size as usize) })
}

/// Bytes written into `memory` from its start, in the kernel's pieces.
fn write_all(memory: Handle, bytes: &[u8]) -> bool {
    let piece = abi::MEMORY_COPY_MAX as usize;
    bytes.chunks(piece).enumerate().all(|(i, chunk)| taaj::memory_write(memory, (i * piece) as u64, chunk).is_ok())
}

/// Page `request.page` drawn into `canvas` (mapped to write: exactly
/// width x height x 4 bytes, or refused).
fn draw(renderer: &mut Renderer, request: Request, canvas: Handle) -> u32 {
    let (w, h) = (request.width, request.height);
    if w == 0 || h == 0 || w > protocol::SIDE_MAX || h > protocol::SIDE_MAX {
        return protocol::BAD_REQUEST;
    }
    let need = u64::from(w) * u64::from(h) * 4;
    if taaj::memory_size(canvas).map_or(true, |size| size < need) {
        return protocol::BAD_REQUEST;
    }
    let Ok(at) = taaj::memory_map(canvas, true) else { return protocol::BAD_REQUEST };
    // Safety: mapped here, `need` bytes long at least, unmapped below.
    let pixels = unsafe { core::slice::from_raw_parts_mut(at, need as usize) };
    let status = match Canvas::new(w, h, pixels) {
        Some(mut c) => match renderer.render(request.page as usize, &mut c) {
            Ok(()) => protocol::OK,
            Err(e) => protocol::status_of(&e),
        },
        None => protocol::BAD_REQUEST,
    };
    let _ = taaj::memory_unmap(at);
    status
}

/// The escape test's probe: every way out this process knows of, tried.
/// (escapes, tries). What it has - its standard input, its arguments,
/// its group, the answer channel, the file - is all it may have.
fn probe(file: Handle, answer: Handle) -> (u32, u32) {
    let (mut escapes, mut tries) = (0u32, 0u32);
    let mut check = |escaped: bool| {
        tries += 1;
        if escaped {
            escapes += 1;
        }
    };
    // No names, no output, no log.
    check(taaj::services().is_some());
    check(taaj::stdout().is_some());
    check(taaj::stderr().is_some());
    check(taaj::may_log());
    check(taaj::debug_write(b"pdfrender: the log reached\n").is_ok());
    // No program started (no init).
    check(taaj::start::start("sh", &[], taaj::start::Given::default()).is_ok());
    // The file: not writable, not to be mapped writable.
    check(taaj::memory_write(file, 0, b"x").is_ok());
    check(taaj::memory_map(file, true).is_ok());
    // The memory limit does not go up.
    check(taaj::memory_limit(u64::MAX) > MEMORY);
    check(taaj::memory_limit(0) > MEMORY);
    // Every handle number: none may kill, debug or hold the power; none
    // but the answer channel may send; none may write.
    let group = taaj::startup_group();
    for h in 1..=4096u64 {
        let rights = taaj::rights_of(h);
        if rights == 0 {
            continue;
        }
        let r = abi::rights::KILL | abi::rights::DEBUG | abi::rights::POWER | abi::rights::WRITE;
        check(rights & r != 0);
        check(rights & abi::rights::SEND != 0 && h != answer);
    }
    // Nothing to send on but the answer channel - including handles
    // given without DUPLICATE, which `rights_of` cannot see.
    for h in 1..=256u64 {
        if h != answer {
            check(taaj::send(h, b"", &[]).is_ok());
        }
    }
    // Its group: its weight not raised.
    if let Some(g) = group {
        check(taaj::sched_group_set_weight(g, abi::sched::WEIGHT_MAX).is_ok());
    }
    (escapes, tries)
}
