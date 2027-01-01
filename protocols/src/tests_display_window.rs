//! The display and window protocols as described (idl/display.idl,
//! idl/window.idl) are the bytes the services spoke before: abi::display's
//! and gui::protocol's own encoders, and the layouts the shell writes.

extern crate std;

use std::vec::Vec;

use crate::{display, window};
use abi::display as hand;
use abi::FramebufferInfo;
use gfx::{Format, Rect};
use gui::protocol as gp;

fn generated(encode: impl FnOnce(&mut [u8]) -> Option<usize>) -> Vec<u8> {
    let mut out = [0u8; 256];
    let n = encode(&mut out).expect("fits");
    out[..n].to_vec()
}

#[test]
fn display_bytes_are_the_first_bytes_of_abi_display() {
    let ops = [
        (display::OP_INFO, hand::INFO),
        (display::OP_TEXT, hand::TEXT),
        (display::OP_STALL, hand::STALL),
        (display::OP_POINTER, hand::POINTER),
        (display::OP_BENCH, hand::BENCH),
        (display::OP_KEYS, hand::KEYS),
        (display::OP_KEY, hand::KEY),
        (display::OP_LAYOUT, hand::LAYOUT),
        (display::OP_CRASH_TERMINAL, hand::CRASH_TERMINAL),
        (display::OP_SIZE, hand::SIZE),
        (display::OP_DEAF, hand::DEAF),
        (display::OP_MODE, hand::MODE),
        (display::OP_READ, hand::READ),
        (display::OP_CRASH_WM, hand::CRASH_WM),
        (display::OP_ACCEL, hand::ACCEL),
        (display::OP_CONTRAST, hand::CONTRAST),
        (display::OP_ZOOM, hand::ZOOM),
        (display::OP_READER, hand::READER),
    ];
    for (described, real) in ops {
        assert_eq!(described, real);
    }
    assert_eq!(display::Size::HANDLES, 1);
}

#[test]
fn display_info_is_init_s_framebuffer_info() {
    let fb = FramebufferInfo { width: 1280, height: 800, pitch: 5120, bpp: 32, red_size: 8, red_shift: 16, green_size: 8, green_shift: 8, blue_size: 8, blue_shift: 0 };
    // As init writes it.
    let mut real = std::vec![hand::INFO];
    real.extend_from_slice(&fb.to_bytes());
    let info = display::Info {
        width: fb.width,
        height: fb.height,
        pitch: fb.pitch,
        bpp: fb.bpp,
        red_size: fb.red_size,
        red_shift: fb.red_shift,
        green_size: fb.green_size,
        green_shift: fb.green_shift,
        blue_size: fb.blue_size,
        blue_shift: fb.blue_shift,
    };
    assert_eq!(generated(|out| info.encode(out)), real);
    assert_eq!(display::Info::decode(&real), Some(info));
    assert_eq!(FramebufferInfo::from_bytes(&real[1..]), Some(fb));
}

#[test]
fn display_pointer_key_layout_and_size_are_abi_s() {
    for pointer in [
        hand::Pointer { absolute: false, x: -3, y: 70_000, buttons: 5, wheel: -2 },
        hand::Pointer { absolute: true, x: 0x7FFF, y: 0, buttons: 1, wheel: 127 },
    ] {
        let described = display::Pointer { absolute: u8::from(pointer.absolute), x: pointer.x as u32, y: pointer.y as u32, buttons: pointer.buttons, wheel: pointer.wheel as u8 };
        let real = pointer.to_message();
        assert_eq!(generated(|out| described.encode(out)), real);
        assert_eq!(display::Pointer::decode(&real), Some(described));
    }

    for (code, down) in [(42u16, true), (30, false), (0x1234, true)] {
        let real = hand::key_message(code, down);
        let described = display::Key { code, down: u8::from(down) };
        assert_eq!(generated(|out| described.encode(out)), real);
        assert_eq!(display::Request::decode(&real), Some(display::Request::Key(described)));
    }

    for name in ["us", "dvorak", "abcdefghijklmnop"] {
        let (message, n) = hand::layout_message(name.as_bytes()).unwrap();
        assert_eq!(generated(|out| display::Layout { name }.encode(out)), &message[..n]);
        assert_eq!(display::Layout::decode(&message[..n]), Some(display::Layout { name }));
    }

    let real = hand::size_answer(80, 25);
    let described = display::SizeAnswer { kind: hand::SIZE, columns: 80, rows: 25 };
    assert_eq!(generated(|out| described.encode(out)), real);
    assert_eq!(display::SizeAnswer::decode(&real), Some(described));
    assert_eq!(hand::size_of_answer(&generated(|out| described.encode(out))), Some((80, 25)));
    assert_eq!(generated(|out| display::Size.encode(out)), [hand::SIZE]);
}

/// The ones with no encoder of their own: the layouts the shell, init
/// and user::print write by hand.
#[test]
fn display_messages_the_shell_writes() {
    // Stall and Deaf: the byte, then ticks as u64 (shell.rs).
    let mut real = [0u8; 9];
    real[0] = hand::STALL;
    real[1..].copy_from_slice(&(30u64 * 100).to_le_bytes());
    assert_eq!(generated(|out| display::Stall { ticks: 3000 }.encode(out)), real);
    real[0] = hand::DEAF;
    assert_eq!(generated(|out| display::Deaf { ticks: 3000 }.encode(out)), real);
    // Keys: the byte, then a u32.
    let mut real = [0u8; 5];
    real[0] = hand::KEYS;
    real[1..].copy_from_slice(&200u32.to_le_bytes());
    assert_eq!(generated(|out| display::Keys { count: 200 }.encode(out)), real);
    // One byte after the first.
    assert_eq!(generated(|out| display::Mode { flags: hand::MODE_DEFAULT }.encode(out)), [hand::MODE, hand::MODE_DEFAULT]);
    assert_eq!(generated(|out| display::Accel { level: hand::ACCEL_MAX }.encode(out)), [hand::ACCEL, hand::ACCEL_MAX]);
    assert_eq!(generated(|out| display::Contrast { on: 1 }.encode(out)), [hand::CONTRAST, 1]);
    assert_eq!(generated(|out| display::Zoom { zoom: 3 }.encode(out)), [hand::ZOOM, 3]);
    assert_eq!(generated(|out| display::Reader { on: 1 }.encode(out)), [hand::READER, 1]);
    // Two bytes after it (desktop-k232-1): `display scale 2 1`.
    assert_eq!(generated(|out| display::Scale { output: 1, scale: 2 }.encode(out)), [hand::SCALE, 1, 2]);
    // Nothing after it.
    assert_eq!(generated(|out| display::Bench.encode(out)), [hand::BENCH]);
    assert_eq!(generated(|out| display::Read.encode(out)), [hand::READ]);
    assert_eq!(generated(|out| display::CrashTerminal.encode(out)), [hand::CRASH_TERMINAL]);
    assert_eq!(generated(|out| display::CrashWm.encode(out)), [hand::CRASH_WM]);
    // Text: the byte, then the bytes.
    assert_eq!(generated(|out| display::Text { bytes: b"\x1b[1mhi\r\n" }.encode(out)), b"\x02\x1b[1mhi\r\n");
}

#[test]
fn window_requests_are_gui_s() {
    let cases: [(gp::Request, window::Request); 44] = [
        (gp::Request::Damage(Rect::new(4, 5, 100, 30)), window::Request::Damage(window::Damage { x: 4, y: 5, width: 100, height: 30 })),
        (gp::Request::Damage(Rect::new(0, 2048, 2048, 0)), window::Request::Damage(window::Damage { x: 0, y: 2048, width: 2048, height: 0 })),
        (gp::Request::Title(b"counter: 3"), window::Request::Title(window::Title { title: b"counter: 3" })),
        (gp::Request::Title(b""), window::Request::Title(window::Title { title: b"" })),
        (gp::Request::Wrote(u32::MAX), window::Request::Wrote(window::Wrote { count: u32::MAX })),
        (gp::Request::Copied(12), window::Request::Copied(window::Copied { length: 12 })),
        (gp::Request::Resized { width: 480, height: 312 }, window::Request::Resized(window::Resized { width: 480, height: 312 })),
        (gp::Request::Attention, window::Request::Attention(window::Attention)),
        (gp::Request::Setting { kind: hand::ACCEL, value: 2 }, window::Request::Setting(window::Setting { kind: hand::ACCEL, value: 2 })),
        (gp::Request::Setting { kind: hand::READER, value: 1 }, window::Request::Setting(window::Setting { kind: hand::READER, value: 1 })),
        (gp::Request::Say(b"bin  docs"), window::Request::Say(window::Say { text: b"bin  docs" })),
        (gp::Request::InputMethod, window::Request::InputMethod(window::InputMethod)),
        (gp::Request::Commit("你好".as_bytes()), window::Request::Commit(window::Commit { text: "你好".as_bytes() })),
        (gp::Request::Caret { x: 40, y: 300, height: 16 }, window::Request::Caret(window::Caret { x: 40, y: 300, height: 16 })),
        (gp::Request::Motion(true), window::Request::Motion(window::Motion { on: 1 })),
        (gp::Request::Motion(false), window::Request::Motion(window::Motion { on: 0 })),
        (gp::Request::Wallpaper { width: 1920, height: 1080 }, window::Request::Wallpaper(window::Wallpaper { width: 1920, height: 1080 })),
        (gp::Request::Wallpaper { width: 0, height: 0 }, window::Request::Wallpaper(window::Wallpaper { width: 0, height: 0 })),
        (gp::Request::Drag(1), window::Request::Drag(window::Drag { length: 1 })),
        (gp::Request::Drag(65536), window::Request::Drag(window::Drag { length: 65536 })),
        (gp::Request::Opacity(200), window::Request::Opacity(window::Opacity { opacity: 200 })),
        (gp::Request::Opacity(255), window::Request::Opacity(window::Opacity { opacity: 255 })),
        (gp::Request::Choose { save: true, title: "Save the picture", name: "picture.png", kinds: "" }, window::Request::Choose(window::Choose { save: 1, title: "Save the picture", name: "picture.png" })),
        (gp::Request::Choose { save: false, title: "Open", name: "", kinds: "" }, window::Request::Choose(window::Choose { save: 0, title: "Open", name: "" })),
        // K279's extension rules (small-power-1).
        (gp::Request::Choose { save: true, title: "Save the picture", name: "picture", kinds: "png" }, window::Request::ChooseKinds(window::ChooseKinds { save: 1, title: "Save the picture", name: "picture", kinds: "png" })),
        (gp::Request::Choose { save: false, title: "Open", name: "", kinds: "png,jpg,jpeg" }, window::Request::ChooseKinds(window::ChooseKinds { save: 0, title: "Open", name: "", kinds: "png,jpg,jpeg" })),
        (gp::Request::Done(true), window::Request::Done(window::Done { kept: 1 })),
        (gp::Request::Done(false), window::Request::Done(window::Done { kept: 0 })),
        (gp::Request::Frame(1), window::Request::Frame(window::Frame { serial: 1 })),
        (gp::Request::Frame(u32::MAX), window::Request::Frame(window::Frame { serial: u32::MAX })),
        (gp::Request::Scaled(1), window::Request::Scaled(window::Scaled { scale: 1 })),
        (gp::Request::Scaled(3), window::Request::Scaled(window::Scaled { scale: 3 })),
        (gp::Request::DragFile { writable: false, name: "notes.txt" }, window::Request::DragFile(window::DragFile { writable: 0, name: "notes.txt" })),
        (gp::Request::DragFile { writable: true, name: "日记" }, window::Request::DragFile(window::DragFile { writable: 1, name: "日记" })),
        (gp::Request::Drops(true), window::Request::Drops(window::Drops { on: 1 })),
        (gp::Request::Drops(false), window::Request::Drops(window::Drops { on: 0 })),
        (gp::Request::Buffer(0), window::Request::Buffer(window::Buffer { share: 0 })),
        (gp::Request::Buffer(7), window::Request::Buffer(window::Buffer { share: 7 })),
        // Full screen (K125, k125-lock-1).
        (gp::Request::Fullscreen(true), window::Request::Fullscreen(window::Fullscreen { on: 1 })),
        (gp::Request::Fullscreen(false), window::Request::Fullscreen(window::Fullscreen { on: 0 })),
        // A path opened through the desk (files-launch-1).
        (gp::Request::OpenPath("/0open/a.png"), window::Request::OpenPath(window::OpenPath { path: b"/0open/a.png" })),
        // Popups and dialogs (k233-popup-1, K233).
        (
            gp::Request::Popup(gp::PopupAsk { kind: gui::popup::Kind::Menu, edge: gui::popup::Edge::Below, x: -4, y: 20, anchor_width: 100, anchor_height: 0, width: 120, height: 80, title: b"File" }),
            window::Request::Popup(window::Popup { kind: 1, edge: 0, x: -4i32 as u32, y: 20, anchor_width: 100, anchor_height: 0, width: 120, height: 80, title: b"File" }),
        ),
        (
            gp::Request::Popup(gp::PopupAsk { kind: gui::popup::Kind::Tooltip, edge: gui::popup::Edge::Right, x: 0, y: 2048, anchor_width: 2048, anchor_height: 2048, width: 1, height: 2048, title: b"" }),
            window::Request::Popup(window::Popup { kind: 2, edge: 1, x: 0, y: 2048, anchor_width: 2048, anchor_height: 2048, width: 1, height: 2048, title: b"" }),
        ),
        (
            gp::Request::Popup(gp::PopupAsk { kind: gui::popup::Kind::Dialog, edge: gui::popup::Edge::Below, x: 0, y: 0, anchor_width: 0, anchor_height: 0, width: 200, height: 100, title: b"cwindow dialog" }),
            window::Request::Popup(window::Popup { kind: 3, edge: 0, x: 0, y: 0, anchor_width: 0, anchor_height: 0, width: 200, height: 100, title: b"cwindow dialog" }),
        ),
    ];
    for (real, described) in cases {
        let real_bytes = generated(|out| real.encode(out));
        let described_bytes = generated(|out| match described {
            window::Request::Damage(m) => m.encode(out),
            window::Request::Title(m) => m.encode(out),
            window::Request::Wrote(m) => m.encode(out),
            window::Request::Copied(m) => m.encode(out),
            window::Request::Resized(m) => m.encode(out),
            window::Request::Attention(m) => m.encode(out),
            window::Request::Setting(m) => m.encode(out),
            window::Request::Say(m) => m.encode(out),
            window::Request::InputMethod(m) => m.encode(out),
            window::Request::Commit(m) => m.encode(out),
            window::Request::Caret(m) => m.encode(out),
            window::Request::Motion(m) => m.encode(out),
            window::Request::Wallpaper(m) => m.encode(out),
            window::Request::Drag(m) => m.encode(out),
            window::Request::Opacity(m) => m.encode(out),
            window::Request::Choose(m) => m.encode(out),
            window::Request::Done(m) => m.encode(out),
            window::Request::Frame(m) => m.encode(out),
            window::Request::Scaled(m) => m.encode(out),
            window::Request::DragFile(m) => m.encode(out),
            window::Request::Drops(m) => m.encode(out),
            window::Request::Buffer(m) => m.encode(out),
            window::Request::Fullscreen(m) => m.encode(out),
            window::Request::ChooseKinds(m) => m.encode(out),
            window::Request::Popup(m) => m.encode(out),
            window::Request::OpenPath(m) => m.encode(out),
            window::Request::Version(m) => m.encode(out),
        });
        assert_eq!(described_bytes, real_bytes, "{real:?}");
        assert_eq!(window::Request::decode(&real_bytes), Some(described), "{real:?}");
    }
    assert_eq!((window::Copied::HANDLES, window::Resized::HANDLES, window::DragFile::HANDLES, window::Buffer::HANDLES), (1, 1, 1, 1));
    assert_eq!(window::Popup::HANDLES, 2);
}

#[test]
fn window_open_and_notify_are_gui_s() {
    for (width, height, title) in [(240u32, 120u32, &b"counter"[..]), (2048, 1, b""), (1, 2048, &[b'x'; gp::TITLE_MAX])] {
        let real = generated(|out| gp::Open { width, height, title }.encode(out));
        let described = window::Open { kind: gp::OPEN, width: width as u16, height: height as u16, title };
        assert_eq!(generated(|out| described.encode(out)), real);
        assert_eq!(window::Open::decode(&real), Some(described));
    }
    assert_eq!(window::Open::HANDLES, 2);
    let real = generated(|out| gp::Notice { text: "Grüße: the build is done" }.encode(out));
    let described = window::Notify { kind: gp::NOTIFY, text: "Grüße: the build is done" };
    assert_eq!(generated(|out| described.encode(out)), real);
    assert_eq!(window::Notify::decode(&real), Some(described));
}

#[test]
fn window_events_are_gui_s() {
    let f = Format::XRGB8888;
    let mut out = [0u8; 256];
    let mut check = |real: gp::Event, described: &dyn Fn(&mut [u8]) -> Option<usize>| {
        let n = real.encode(&mut out).unwrap();
        let real_bytes = out[..n].to_vec();
        assert_eq!(generated(described), real_bytes, "{real:?}");
    };
    check(gp::Event::Opened { id: 7, format: f }, &|o| window::Opened { kind: 1, id: 7, red_size: f.red_size, red_shift: f.red_shift, green_size: f.green_size, green_shift: f.green_shift, blue_size: f.blue_size, blue_shift: f.blue_shift }.encode(o));
    check(gp::Event::Refused(b"no room"), &|o| window::Refused { kind: 2, why: b"no room" }.encode(o));
    check(gp::Event::Key(b"\x1b[A"), &|o| window::Key { kind: 3, bytes: b"\x1b[A" }.encode(o));
    check(gp::Event::Pointer { x: -3, y: 70_000, buttons: 5 }, &|o| window::Pointer { kind: 4, x: -3i32 as u32, y: 70_000, buttons: 5 }.encode(o));
    check(gp::Event::Focus(true), &|o| window::Focus { kind: 5, focused: 1 }.encode(o));
    check(gp::Event::Focus(false), &|o| window::Focus { kind: 5, focused: 0 }.encode(o));
    check(gp::Event::Close, &|o| window::Close { kind: 6 }.encode(o));
    check(gp::Event::KeyCode { code: 42, down: true, modifiers: gp::SHIFT }, &|o| window::KeyCode { kind: 7, code: 42, down: 1, modifiers: gp::SHIFT }.encode(o));
    check(gp::Event::Wheel { x: -5, y: 300, clicks: -2 }, &|o| window::Wheel { kind: 8, x: -5i32 as u32, y: 300, clicks: -2i8 as u8 }.encode(o));
    check(gp::Event::Copy, &|o| window::Copy { kind: 9 }.encode(o));
    check(gp::Event::Paste(gp::CLIPBOARD_MAX), &|o| window::Paste { kind: 10, length: gp::CLIPBOARD_MAX }.encode(o));
    check(gp::Event::Resize { width: 480, height: 312 }, &|o| window::Resize { kind: 11, width: 480, height: 312 }.encode(o));
    check(gp::Event::Cut, &|o| window::Cut { kind: 12 }.encode(o));
    check(gp::Event::Launch(b"terminal"), &|o| window::Launch { kind: 13, name: b"terminal" }.encode(o));
    check(gp::Event::Contrast(true), &|o| window::Contrast { kind: 14, on: 1 }.encode(o));
    check(gp::Event::Reader(true), &|o| window::Reader { kind: 15, on: 1 }.encode(o));
    check(gp::Event::Reader(false), &|o| window::Reader { kind: 15, on: 0 }.encode(o));
    check(gp::Event::Speak(b"terminal, window"), &|o| window::Speak { kind: 16, text: b"terminal, window" }.encode(o));
    check(gp::Event::Speak(b""), &|o| window::Speak { kind: 16, text: b"" }.encode(o));
    // The file chooser's answer (K279): the status, the name.
    check(gp::Event::Chosen { status: gui::chooser::Status::Picked, name: "picture.png" }, &|o| window::Chosen { kind: 21, status: 0, name: "picture.png" }.encode(o));
    check(gp::Event::Chosen { status: gui::chooser::Status::Refused, name: "" }, &|o| window::Chosen { kind: 21, status: 3, name: "" }.encode(o));
    assert_eq!(window::Chosen::HANDLES, 1);
    // The answer to a frame request (window-frames-1): each outcome.
    for (outcome, byte) in [(gui::frames::Outcome::Throttled, 0), (gui::frames::Outcome::Shown, 1), (gui::frames::Outcome::Discarded, 2)] {
        check(gp::Event::Shown { serial: 9, outcome, time: 0x0102_0304_0506_0708, refresh: gui::frames::REFRESH_NS }, &|o| window::Shown { kind: 22, serial: 9, shown: byte, time: 0x0102_0304_0506_0708, refresh: 10_000_000 }.encode(o));
    }
    // Full screen's answers (K125, k125-lock-1).
    check(gp::Event::Fullscreen(gp::FULL_ON), &|o| window::FullscreenState { kind: 27, state: 1 }.encode(o));
    check(gp::Event::Fullscreen(gp::FULL_REFUSED), &|o| window::FullscreenState { kind: 27, state: 2 }.encode(o));
    assert_eq!(window::Paste::HANDLES, 1);
    // desktop-k232-1: a scale to draw at; a file dropped, with its handle.
    check(gp::Event::Scale(2), &|o| window::Scale { kind: 23, scale: 2 }.encode(o));
    check(gp::Event::Dropped { writable: false, name: "notes.txt" }, &|o| window::Dropped { kind: 24, writable: 0, name: "notes.txt" }.encode(o));
    check(gp::Event::Dropped { writable: true, name: "a b" }, &|o| window::Dropped { kind: 24, writable: 1, name: "a b" }.encode(o));
    assert_eq!(window::Dropped::HANDLES, 1);
    // k229-compose-1: Buffer's answer, at its own number (26).
    check(gp::Event::Buffered(0), &|o| window::Buffered { kind: 26, status: 0 }.encode(o));
    check(gp::Event::Buffered(3), &|o| window::Buffered { kind: 26, status: 3 }.encode(o));
    // The two kept out of the IDL until k233-popup-1: Redraw (20) and
    // Subpixel (25).
    check(gp::Event::Redraw, &|o| window::Redraw { kind: 20 }.encode(o));
    check(gp::Event::Subpixel(gui::subpixel::Subpixel::Bgr), &|o| window::Subpixel { kind: 25, way: 2 }.encode(o));
    // k233-popup-1: a popup's end and where it went.
    check(gp::Event::PopupDone(gui::popup::OUTSIDE), &|o| window::PopupDone { kind: 28, why: 1 }.encode(o));
    check(gp::Event::PopupDone(gui::popup::REPLACED), &|o| window::PopupDone { kind: 28, why: 3 }.encode(o));
    check(gp::Event::Placed { x: -12, y: 300 }, &|o| window::Placed { kind: 29, x: -12i32 as u32, y: 300 }.encode(o));
    // look-1: the accent colour (30), red, green, blue.
    check(gp::Event::Accent(0x2B6CB0), &|o| window::Accent { kind: 30, red: 0x2B, green: 0x6C, blue: 0xB0 }.encode(o));
    // And back: what the server sends reads as the described reply.
    let n = gp::Event::Wheel { x: -5, y: 300, clicks: -2 }.encode(&mut out).unwrap();
    assert_eq!(window::Wheel::decode(&out[..n]), Some(window::Wheel { kind: 8, x: -5i32 as u32, y: 300, clicks: 0xFE }));
}

/// The file chooser's messages (K279) as gui::chooser writes them: the
/// display's Forward, the chooser's answer (display message 27), and a
/// save's end.
#[test]
fn chooser_messages_are_gui_s() {
    lock_and_program_doors_are_gui_s();
    use crate::chooser;
    use gui::chooser as gc;
    let real = generated(|out| gc::Forward { window: 7, save: true, title: "Save the picture", name: "picture.png", kinds: "" }.encode(out));
    let described = chooser::Forward { window: 7, save: 1, title: "Save the picture", name: "picture.png" };
    assert_eq!(generated(|out| described.encode(out)), real);
    assert_eq!(chooser::Forward::decode(&real), Some(described));
    assert_eq!(chooser::Forward::HANDLES, 1);
    // With kinds (K279's extension rules, small-power-1): ForwardKinds.
    let real = generated(|out| gc::Forward { window: 7, save: true, title: "Save the picture", name: "picture", kinds: "png,jpg" }.encode(out));
    let described = chooser::ForwardKinds { window: 7, save: 1, title: "Save the picture", name: "picture", kinds: "png,jpg" };
    assert_eq!(generated(|out| described.encode(out)), real);
    assert_eq!(chooser::ForwardKinds::decode(&real), Some(described));
    assert_eq!(chooser::ForwardKinds::HANDLES, 1);
    let real = generated(|out| gc::Chosen { status: gc::Status::Picked, name: "picture.png" }.encode(out));
    let described = display::Chosen { status: 0, name: "picture.png" };
    assert_eq!(generated(|out| described.encode(out)), real);
    assert_eq!(display::Chosen::OP, hand::CHOSEN);
    assert_eq!(generated(|out| chooser::Done { kept: 1 }.encode(out)), [gc::DONE, 1]);
    assert_eq!(generated(|out| chooser::Abandoned.encode(out)), [gc::ABANDONED]);
}

/// A program's own door and the screen lock's checker (K125,
/// k125-lock-1) as gui::protocol writes them.
fn lock_and_program_doors_are_gui_s() {
    let program = window::Program { kind: gp::PROGRAM, permits: gp::PERMIT_FULLSCREEN };
    assert_eq!(gp::program_door(&generated(|o| program.encode(o))), Some(gp::PERMIT_FULLSCREEN));
    let program = window::Program { kind: gp::PROGRAM, permits: gp::PERMIT_FULLSCREEN | gp::PERMIT_OPENS };
    assert_eq!(gp::program_door(&generated(|o| program.encode(o))), Some(gp::PERMIT_FULLSCREEN | gp::PERMIT_OPENS));
    assert_eq!(window::Program::HANDLES, 1);
    assert!(gp::is_checker(&generated(|o| window::Checker { kind: gp::CHECKER }.encode(o))));
    assert_eq!(window::Checker::HANDLES, 1);
    let real = generated(|o| gp::CheckAsk { password: b"sesame" }.encode(o));
    assert_eq!(generated(|o| window::CheckAsk { kind: 1, password: b"sesame" }.encode(o)), real);
    assert!(gp::is_check_locked(&generated(|o| window::CheckLocked { kind: gp::CHECK_LOCKED }.encode(o))));
    let mut out = [0u8; 5];
    let n = gp::check_answer_encode(gui::trusted::Check::Right, &mut out);
    assert_eq!(generated(|o| window::CheckRight { kind: 1 }.encode(o)), out[..n]);
    let n = gp::check_answer_encode(gui::trusted::Check::Wrong { wait_ms: 4000 }, &mut out);
    assert_eq!(generated(|o| window::CheckWrong { kind: 2, wait_ms: 4000 }.encode(o)), out[..n]);
}
