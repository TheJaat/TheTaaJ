//! pagedhostile - a client that hands trusted services memory a pager of
//! its own fills, and never answers that pager (paged-hang-fix-1). Anyone
//! may make such an object (MEMORY_PAGED); a service that touched a
//! mapping of it would wait for ever, or be ended by a "page lost". Each
//! service must refuse it at once and go on answering:
//!
//!   - the helpers here: taaj::memory_read_or_map, memory_write_or_map
//!     and memory_map_plain refuse it (WrongType);
//!   - the file service: READ_INTO into it, small and big (one copy and
//!     a mapping's worth), and WRITE_FROM from it, small and big, all
//!     BadRequest; then the file it was asked about is read whole and
//!     unchanged, and a big READ_INTO into plain memory works;
//!   - the display: a window opened with it, a dialog and a tool tip,
//!     refused; each then opens of plain memory;
//!   - then, as the test's keys come: a resize answered with it (refused,
//!     the window keeps its pixels), then with plain pixels (taken); a
//!     drag of it while the user's press is held (refused), then a drag
//!     of plain text (taken); a copy answered with it, then a paste of
//!     that clipboard into this window - nothing pasted, at once.
//!
//! Then its checks are counted ("[pagedhostile] N checks, 0 failed"), its
//! window closed, and it waits WAIT_SECONDS with its pagers still open,
//! so that the clipboard is still that object when the test pastes it
//! into the terminal (term.rs: nothing pasted, the shell answering).
//!
//! Started in the background, `pagedhostile &`, by paged-hostile-test.sh.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec::Vec;
use fileserver::protocol::{Request as FileRequest, Status, MESSAGE_MAX};
use gfx::Rect;
use gui::popup::{Edge, Kind};
use gui::protocol::{Event, Open, PopupAsk, Request};
use taaj::files::{FileError, Files};
use taaj::rights::{DUPLICATE, READ, TRANSFER};
use taaj::window::{Window, MESSAGE};
use taaj::{println, Error, Handle};

taaj::program!(main);

const NAME: &str = "pagedhostile.data";
/// The file: more than a copy's worth (MEMORY_COPY_MAX, 128 KiB), so
/// that a READ_INTO of it into a big object maps that object.
const FILE_BYTES: usize = 300 << 10;
/// How long any one refusal may take: a service that waits on the pager
/// never answers at all.
const ANSWER_TICKS: u64 = 3 * abi::TICKS_PER_SECOND;
/// How long the keys of the test have for each step.
const STEP_TICKS: u64 = 60 * abi::TICKS_PER_SECOND;
/// The pagers held open after the checks, for the terminal's paste.
const WAIT_SECONDS: u64 = 40;

struct Checks {
    count: u32,
    failed: u32,
}

impl Checks {
    fn check(&mut self, good: bool, what: &str) {
        self.count += 1;
        if good {
            println!("[pagedhostile] ok: {what}");
        } else {
            self.failed += 1;
            println!("[pagedhostile] FAILED: {what}");
        }
    }
}

fn pattern(i: usize) -> u8 {
    (i * 13 % 251) as u8
}

/// A paged object of `size` bytes of this program's own: every page asked
/// of a pager whose channel nobody ever reads (SWAP without ZERO, which
/// anyone may make). The object and the pager's receiving end, kept open
/// so that a touch waits rather than fails.
fn paged(size: u64) -> Option<(Handle, Handle)> {
    let (pager, pager_theirs) = taaj::channel_create().ok()?;
    let made = taaj::memory_paged_flags(size.next_multiple_of(taaj::page_size()), pager_theirs, 1, abi::pager::SWAP);
    let _ = taaj::close(pager_theirs);
    match made {
        Ok(memory) => Some((memory, pager)),
        Err(_) => {
            let _ = taaj::close(pager);
            None
        }
    }
}

/// One raw file request on `channel` with `memory` lent (a duplicate with
/// `rights`): the answer's status, or None if none came in ANSWER_TICKS.
fn file_request(channel: Handle, request: FileRequest, memory: Handle, rights: u32) -> Option<u8> {
    let mut message = [0u8; MESSAGE_MAX];
    let length = request.encode(&mut message)?;
    let lent = taaj::duplicate(memory, rights).ok()?;
    let (answer, theirs) = taaj::channel_create().ok()?;
    if taaj::send(channel, &message[..length], &[theirs, lent]).is_err() {
        for handle in [answer, theirs, lent] {
            let _ = taaj::close(handle);
        }
        return None;
    }
    let mut reply = [0u8; MESSAGE_MAX];
    let mut handles = [0 as Handle; 2];
    let got = taaj::receive_until(answer, &mut reply, &mut handles, taaj::ticks() + ANSWER_TICKS);
    let _ = taaj::close(answer);
    let (n, count) = got.ok()?;
    for &handle in &handles[..count] {
        let _ = taaj::close(handle);
    }
    (n > 0).then_some(reply[0])
}

fn helpers(checks: &mut Checks, small: Handle) {
    let mut buffer = [0u8; 64];
    checks.check(taaj::memory_read_or_map(small, 0, &mut buffer) == Err(Error::WrongType), "memory_read_or_map refuses a paged object, WrongType");
    checks.check(taaj::memory_write_or_map(small, 0, &buffer) == Err(Error::WrongType), "memory_write_or_map refuses a paged object, WrongType");
    checks.check(taaj::memory_map_plain(small, true).err() == Some(Error::WrongType), "memory_map_plain refuses a paged object writable, WrongType");
    checks.check(taaj::memory_map_plain(small, false).err() == Some(Error::WrongType), "memory_map_plain refuses a paged object read-only, WrongType");
    let plain = taaj::memory_create(2 * taaj::page_size()).ok();
    let mapped = plain.and_then(|plain| taaj::memory_map_plain(plain, true).ok());
    checks.check(mapped.is_some(), "memory_map_plain maps plain memory writable");
    if let Some(base) = mapped {
        let _ = taaj::memory_unmap(base);
    }
    if let Some(plain) = plain {
        checks.check(taaj::memory_write_or_map(plain, 8, b"plain").is_ok() && taaj::memory_read_or_map(plain, 8, &mut buffer[..5]).is_ok() && &buffer[..5] == b"plain", "the helpers still copy plain memory both ways");
        let _ = taaj::close(plain);
    }
}

fn file_service(checks: &mut Checks, files: &Files, small: Handle, big: Handle) {
    let data: Vec<u8> = (0..FILE_BYTES).map(pattern).collect();
    checks.check(files.write(NAME, &data) == Ok(FILE_BYTES as u64), "the file to ask about written");
    let started = taaj::ticks();
    let into_big = files.read_into(NAME, big);
    checks.check(matches!(into_big, Err(FileError::Refused(Status::BadRequest))), "READ_INTO a paged object, more than a copy's worth: BadRequest");
    let into_small = files.read_into(NAME, small);
    checks.check(matches!(into_small, Err(FileError::Refused(Status::BadRequest))), "READ_INTO a paged object, a copy's worth: BadRequest");
    let channel = files.channel();
    let place = |start: u64, length: u64| [start.to_le_bytes(), length.to_le_bytes()].concat();
    let big_place = place(0, 256 << 10);
    let from_big = file_request(channel, FileRequest { op: fileserver::protocol::WRITE_FROM, name: NAME, number: 0, data: &big_place }, big, READ | TRANSFER);
    checks.check(from_big == Some(Status::BadRequest as u8), "WRITE_FROM a paged object, more than a copy's worth: BadRequest");
    let small_place = place(0, 4096);
    let from_small = file_request(channel, FileRequest { op: fileserver::protocol::WRITE_FROM, name: NAME, number: 0, data: &small_place }, small, READ | TRANSFER);
    checks.check(from_small == Some(Status::BadRequest as u8), "WRITE_FROM a paged object, a copy's worth: BadRequest");
    let took = taaj::ticks() - started;
    println!("[pagedhostile] the file service refused all four in {took} ticks");
    checks.check(took < 2 * ANSWER_TICKS, "the file service answered them at once");
    // Still answering, and nothing was written from the paged object.
    let (mut at, mut good) = (0usize, true);
    let read = files.read(NAME, |piece| {
        good &= piece.iter().enumerate().all(|(i, &byte)| byte == pattern(at + i));
        at += piece.len();
    });
    checks.check(good && read == Ok(FILE_BYTES as u64), "then the file read whole, unchanged");
    let plain = taaj::memory_create(1 << 20).ok();
    let into_plain = plain.map(|plain| files.read_into(NAME, plain));
    let mut copied = alloc::vec![0u8; 4096];
    let same = plain.is_some_and(|plain| taaj::memory_read(plain, (FILE_BYTES - 4096) as u64, &mut copied).is_ok()) && copied.iter().enumerate().all(|(i, &byte)| byte == pattern(FILE_BYTES - 4096 + i));
    checks.check(into_plain == Some(Ok(FILE_BYTES as u64)) && same, "and READ_INTO plain memory, more than a copy's worth, works");
    if let Some(plain) = plain {
        let _ = taaj::close(plain);
    }
}

/// The answer on `answer` to an open or a popup: Refused, Opened, or
/// nothing in ANSWER_TICKS. Closed here.
fn opening(answer: Handle) -> &'static str {
    let mut buffer = [0u8; MESSAGE];
    let mut handles = [0 as Handle; 4];
    let got = taaj::receive_until(answer, &mut buffer, &mut handles, taaj::ticks() + ANSWER_TICKS);
    let _ = taaj::close(answer);
    let Ok((n, count)) = got else { return "no answer" };
    for &handle in &handles[..count] {
        let _ = taaj::close(handle);
    }
    match Event::decode(&buffer[..n]) {
        Some(Event::Refused(_)) => "refused",
        Some(Event::Opened { .. }) => "opened",
        _ => "something else",
    }
}

/// `message` sent on `to` with a new channel's end and a read-only copy
/// of `memory`, as a window's or a popup's open: what came back.
fn open_raw(to: Handle, message: &[u8], memory: Handle) -> &'static str {
    let Ok((ours, theirs)) = taaj::channel_create() else { return "no channel" };
    let Ok(seen) = taaj::duplicate(memory, READ | DUPLICATE | TRANSFER) else {
        let _ = taaj::close(ours);
        let _ = taaj::close(theirs);
        return "no copy";
    };
    if taaj::send(to, message, &[theirs, seen]).is_err() {
        for handle in [ours, theirs, seen] {
            let _ = taaj::close(handle);
        }
        return "not sent";
    }
    opening(ours)
}

/// `request` sent on the window's channel with a read-only copy of
/// `memory`.
fn send_with(window: &Window, request: Request, memory: Handle) -> bool {
    let mut message = [0u8; 64];
    let Some(n) = request.encode(&mut message) else { return false };
    let Ok(seen) = taaj::duplicate(memory, READ | DUPLICATE | TRANSFER) else { return false };
    if taaj::send(window.handle(), &message[..n], &[seen]).is_err() {
        let _ = taaj::close(seen);
        return false;
    }
    true
}

/// A dialog: the display opens it as it opens a window.
const DIALOG: PopupAsk<'static> = PopupAsk { kind: Kind::Dialog, edge: Edge::Below, x: 0, y: 0, anchor_width: 0, anchor_height: 0, width: 200, height: 100, title: b"paged dialog" };
/// A tool tip: the display's popup way (`popup_request`), which says a
/// refusal in its log.
const TIP: PopupAsk<'static> = PopupAsk { kind: Kind::Tooltip, edge: Edge::Below, x: 10, y: 10, anchor_width: 20, anchor_height: 10, width: 80, height: 24, title: b"" };

fn fill(window: &mut Window) {
    let (width, height) = (window.width(), window.height());
    window.surface().fill(Rect::new(0, 0, width, height), 0x0030_6090);
    window.damage(Rect::new(0, 0, width, height));
}

fn main() -> i64 {
    let mut checks = Checks { count: 0, failed: 0 };
    let page = taaj::page_size();
    let (Some((small, small_pager)), Some((big, big_pager))) = (paged(2 * page), paged(1 << 20)) else {
        println!("[pagedhostile] FAILED: could not make its paged objects");
        return 1;
    };
    helpers(&mut checks, small);
    // The root's channel, plainly: the raw requests below name the file
    // as `files` does, from the root.
    let Some(channel) = taaj::services().and_then(|services| services.lookup("files").ok()) else {
        println!("[pagedhostile] FAILED: no file service");
        return 1;
    };
    let files = Files::new(channel);
    file_service(&mut checks, &files, small, big);

    // The display: a window, then a dialog, of paged memory.
    let Some(server) = taaj::services().and_then(|services| services.lookup("windows").ok()) else {
        println!("[pagedhostile] FAILED: no window server");
        return 1;
    };
    let mut message = [0u8; 64];
    let opened = Open { width: 200, height: 100, title: b"paged window" }.encode(&mut message).map_or("not encoded", |n| open_raw(server, &message[..n], big));
    let _ = taaj::close(server);
    checks.check(opened == "refused", "the display refuses a window of paged memory");
    let Ok(mut window) = Window::open(b"pagedhostile", 320, 200) else {
        checks.check(false, "then a window of plain memory opens");
        return 1;
    };
    checks.check(true, "then a window of plain memory opens");
    fill(&mut window);
    let dialog = Request::Popup(DIALOG).encode(&mut message).map_or("not encoded", |n| open_raw(window.handle(), &message[..n], big));
    checks.check(dialog == "refused", "the display refuses a dialog of paged memory");
    checks.check(window.popup(&DIALOG).is_ok(), "then a dialog of plain memory opens");
    let tip = Request::Popup(TIP).encode(&mut message).map_or("not encoded", |n| open_raw(window.handle(), &message[..n], big));
    checks.check(tip == "refused", "the display refuses a tool tip of paged memory");
    checks.check(window.popup(&TIP).is_ok(), "then a tool tip of plain memory opens");

    // The test's keys from here: each step said when it is ready.
    let mut buffer = [0u8; MESSAGE];
    let mut step = "a resize";
    println!("[pagedhostile] waiting for a resize");
    let mut until = taaj::ticks() + STEP_TICKS;
    let mut pasted = None;
    while window.event_by(until) {
        let Ok(event) = window.event(&mut buffer) else { break };
        match (step, event) {
            ("a resize", Event::Resize { width, height }) => {
                let sent = send_with(&window, Request::Resized { width, height }, big);
                // `big` is 1 MiB: enough for any size Alt+F8 asks of a
                // 320x200 window shrinking. Then the plain pixels.
                let plain = window.resize(width, height).is_ok();
                fill(&mut window);
                println!("[pagedhostile] resize to {width}x{height}: answered with paged memory, then plain");
                checks.check(sent && plain, "a resize answered with paged memory, then plain pixels");
                step = "a press";
                println!("[pagedhostile] waiting for a press");
                until = taaj::ticks() + STEP_TICKS;
            }
            ("a press", Event::Pointer { buttons, .. }) if buttons & 1 != 0 => {
                let sent = send_with(&window, Request::Drag(16), small);
                let plain = window.drag(b"pagedhostile ok").is_ok();
                println!("[pagedhostile] dragged paged memory, then plain text");
                checks.check(sent && plain, "a drag of paged memory sent, then one of plain text");
                step = "a copy";
                println!("[pagedhostile] waiting for a copy");
                until = taaj::ticks() + STEP_TICKS;
            }
            ("a copy", Event::Copy) => {
                let sent = send_with(&window, Request::Copied(100), small);
                println!("[pagedhostile] offered paged memory as the copy");
                checks.check(sent, "a copy answered with paged memory");
                step = "a paste";
                println!("[pagedhostile] waiting for a paste");
                until = taaj::ticks() + STEP_TICKS;
            }
            ("a paste", Event::Paste(length)) => {
                let started = taaj::ticks();
                let mut out = [0u8; 256];
                let n = window.pasted(length, &mut out).len();
                let took = taaj::ticks() - started;
                println!("[pagedhostile] pasted {n} bytes of {length} from paged memory in {took} ticks");
                pasted = Some(n);
                break;
            }
            _ => {}
        }
    }
    checks.check(step == "a paste", "every step's key came");
    checks.check(pasted == Some(0), "a paste of paged memory: nothing pasted, at once");
    drop(window);
    println!("[pagedhostile] {} checks, {} failed", checks.count, checks.failed);
    println!("[pagedhostile] closed; holding its pagers {WAIT_SECONDS} s");
    taaj::sleep(WAIT_SECONDS * abi::TICKS_PER_SECOND);
    for handle in [small, small_pager, big, big_pager] {
        let _ = taaj::close(handle);
    }
    i64::from(checks.failed != 0)
}
