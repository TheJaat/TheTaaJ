//! wallpaper - the desktop's kept picture (desktop-basics-1).
//!
//!   wallpaper                       the kept one given to the display now
//!   wallpaper --boot                the same, as the first shell starts:
//!                                   nothing at all for the drawn one
//!   wallpaper PATH [fill|fit|centre]  PATH kept as the wallpaper (and how
//!                                   it is laid) - read and decoded first,
//!                                   so a file that is not a picture is
//!                                   never kept
//!   wallpaper drawn                 the drawn wallpaper kept
//!   wallpaper --fit fill|fit|centre how it is laid, kept
//!
//! What is kept is two settings (`gui::wallpaper::SETTING`, `FIT_SETTING`),
//! in the machine's settings, so it lasts across boots. The display has no
//! file service, so it never reads the picture: this program does - the
//! file read only, at most FILE_MAX bytes; decoded here, in a process of
//! its own, at most LIMITS' pixels (a picture that says it is bigger is
//! refused before any of it is decoded) - and gives the display the
//! pixels in a sealed memory object (`gui::protocol::DeskPicture`), at
//! most `wallpaper::SENT_MOST` a side. Nothing a window could not do: it
//! opens no window for it.
//!
//! Who runs it: the first shell at boot (`--boot`), and the shell again
//! when the display sees the setting change (the Settings window's
//! Wallpaper rows, `setting set`, or this program with PATH) - the
//! display's LAUNCH_DESKTOP "wallpaper". So setting it is enough: the
//! picture follows.
//!
//! Anything wrong with the kept picture - gone, not a picture, too big -
//! and the drawn wallpaper is shown again, and said.
//!
//! The log, for the tests: `[wallpaper] PATH: WxH, sent WxH, FIT`,
//! `[wallpaper] the drawn wallpaper`, `[wallpaper] PATH: WHY - the drawn
//! wallpaper instead`, `[wallpaper] kept PATH (FIT)`.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use abi::rights::{DUPLICATE, READ, TRANSFER};
use gui::protocol::DeskPicture;
use gui::wallpaper::{Choice, Fit, DRAWN, FIT_SETTING, SETTING};
use image::{Limits, Picture};
use taaj::files::{Files, Kind};
use taaj::{eprintln, println, Buffer};

taaj::program!(main);

/// The biggest file read: a camera's JPEG is a few MiB.
const FILE_MAX: u64 = 16 << 20;
/// The biggest picture decoded: 8192 a side, 32 megapixels (128 MiB of
/// RGBA) - a camera's, not a poster's.
const LIMITS: Limits = Limits { side: 8192, pixels: 32 * 1024 * 1024 };
/// How long settingsd is waited for: it may be busy with its disk.
const SETTINGS_PATIENCE: u64 = 3 * abi::TICKS_PER_SECOND;

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<320>::new();
        let _ = write!(line, "[wallpaper] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

/// settingsd's answer to `op` with `text`: the value (GET), nothing (SET,
/// kept), or why not.
fn ask(op: u8, text: &str) -> Result<Option<String>, &'static str> {
    let settings = taaj::services().and_then(|services| services.lookup("settings").ok()).ok_or("this program was not given the settings")?;
    let (answer, theirs) = match taaj::channel_create() {
        Ok(pair) => pair,
        Err(_) => {
            let _ = taaj::close(settings);
            return Err("no channel");
        }
    };
    let mut request = alloc::vec![op];
    request.extend_from_slice(text.as_bytes());
    let sent = taaj::send(settings, &request, &[theirs]);
    let _ = taaj::close(settings);
    if sent.is_err() {
        let _ = taaj::close(theirs);
        let _ = taaj::close(answer);
        return Err("the settings service did not take the request");
    }
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + SETTINGS_PATIENCE);
    let _ = taaj::close(answer);
    match got {
        Ok((n, _)) if n >= 1 && reply[0] == abi::settings::OK => Ok(core::str::from_utf8(&reply[1..n]).ok().map(String::from)),
        Ok((n, _)) if n >= 1 && reply[0] == abi::settings::NO_SUCH => Ok(None),
        Ok((n, _)) if n >= 1 && reply[0] == abi::settings::REFUSED => Err("the settings service refused it"),
        _ => Err("no answer from the settings service"),
    }
}

fn get(name: &str) -> Result<Option<String>, &'static str> {
    ask(abi::settings::GET, name)
}

fn set(name: &str, value: &str) -> Result<(), &'static str> {
    ask(abi::settings::SET, &alloc::format!("{name}={value}")).map(|_| ())
}

/// The picture in `path`, read whole and decoded.
fn decode(files: &Files, path: &str) -> Result<Picture, &'static str> {
    match files.stat(path) {
        Ok((Kind::Directory, _)) => return Err("it is a directory"),
        Ok((_, size)) if size > FILE_MAX => return Err("the file is too big"),
        Ok(_) => {}
        Err(error) => return Err(error.describe()),
    }
    let mut bytes = Vec::new();
    files.read(path, |piece| bytes.extend_from_slice(piece)).map_err(|e| e.describe())?;
    if bytes.len() as u64 > FILE_MAX {
        return Err("the file is too big");
    }
    image::decode(&bytes, LIMITS).map_err(|e| e.describe())
}

/// What is sent of `picture` for `fit` (`gui::wallpaper::to_send`), in
/// the screen's XRGB8888, its transparent parts over black.
fn pixels(picture: &Picture, fit: Fit) -> Option<(u32, u32, Vec<u32>)> {
    let ((x, y, w, h), (sw, sh)) = gui::wallpaper::to_send((picture.width, picture.height), fit)?;
    let cut;
    let whole = if (x, y, w, h) == (0, 0, picture.width, picture.height) {
        picture
    } else {
        let mut part = Vec::with_capacity(w as usize * h as usize);
        for row in y..y + h {
            let from = (row * picture.width + x) as usize;
            part.extend_from_slice(&picture.pixels[from..from + w as usize]);
        }
        cut = Picture { width: w, height: h, pixels: part };
        &cut
    };
    let sent = if (sw, sh) == (whole.width, whole.height) { None } else { Some(whole.fitted(sw, sh)) };
    let sent = sent.as_ref().unwrap_or(whole);
    let format = gfx::Format::XRGB8888;
    let black = format.pixel(0, 0, 0);
    let pixels = sent.pixels.iter().map(|&[r, g, b, a]| format.mix(black, format.pixel(r, g, b), a)).collect();
    Some((sent.width, sent.height, pixels))
}

/// Gives the display `picture` (width, height, pixels), or none (the
/// drawn wallpaper), laid as `fit` says: on "windows", in a sealed
/// memory object of its own.
fn give(picture: Option<(u32, u32, &[u32])>, fit: Fit) -> Result<(), &'static str> {
    let (width, height, pixels) = picture.unwrap_or((0, 0, &[]));
    let count = width as usize * height as usize;
    if pixels.len() < count {
        return Err("too few pixels");
    }
    let mut message = [0u8; DeskPicture::LENGTH];
    let n = DeskPicture { width, height, fit }.encode(&mut message).ok_or("a picture of a size the display does not take")?;
    let windows = taaj::services().and_then(|services| services.lookup("windows").ok()).ok_or("there is no display")?;
    let bytes = (count.max(1) as u64 * 4).next_multiple_of(taaj::page_size());
    let result = (|| {
        let memory = taaj::memory_create(bytes).map_err(|_| "no memory for the picture")?;
        let given = (|| {
            let base = taaj::memory_map(memory, true).map_err(|_| "the picture's memory cannot be mapped")?;
            // SAFETY: a fresh mapping of at least `count` x 4 bytes.
            unsafe { base.cast::<u32>().copy_from_nonoverlapping(pixels.as_ptr(), count) };
            let _ = taaj::memory_unmap(base);
            taaj::memory_seal(memory).map_err(|_| "the picture's memory cannot be sealed")?;
            let given = taaj::duplicate(memory, READ | DUPLICATE | TRANSFER).map_err(|_| "no handle for the display")?;
            taaj::send(windows, &message[..n], &[given]).map_err(|_| {
                let _ = taaj::close(given);
                "the display did not take it"
            })
        })();
        let _ = taaj::close(memory);
        given
    })();
    let _ = taaj::close(windows);
    result
}

/// The kept wallpaper given to the display. At `boot`, nothing for the
/// drawn one (the display shows it anyway).
fn apply(boot: bool) -> i64 {
    let choice = match get(SETTING) {
        Ok(Some(value)) => match gui::wallpaper::read(&value) {
            Some(choice) => choice,
            None => {
                log!("{SETTING}={value:?} is not a picture's path: the drawn wallpaper");
                Choice::Drawn
            }
        },
        Ok(None) => Choice::Drawn,
        Err(why) => {
            // settingsd not there: what is shown stays.
            log!("the kept wallpaper cannot be read: {why}");
            return 1;
        }
    };
    let fit = match get(FIT_SETTING) {
        Ok(Some(word)) => Fit::read(&word).unwrap_or_default(),
        _ => Fit::default(),
    };
    let path = match choice {
        Choice::Drawn if boot => return 0,
        Choice::Drawn => {
            return match give(None, fit) {
                Ok(()) => {
                    log!("the drawn wallpaper");
                    0
                }
                Err(why) => {
                    log!("the drawn wallpaper not given: {why}");
                    1
                }
            };
        }
        Choice::Picture(path) => path,
    };
    let Some(files) = taaj::file_service() else {
        log!("{path}: there are no files for it");
        return 1;
    };
    let shown = decode(&files, &path).and_then(|picture| pixels(&picture, fit).map(|sent| (picture.width, picture.height, sent)).ok_or("a picture of no pixels"));
    match shown {
        Ok((width, height, (sw, sh, sent))) => match give(Some((sw, sh, &sent)), fit) {
            Ok(()) => {
                log!("{path}: {width}x{height}, sent {sw}x{sh}, {}", fit.word());
                0
            }
            Err(why) => {
                log!("{path}: not given to the display: {why}");
                1
            }
        },
        Err(why) => {
            log!("{path}: {why} - the drawn wallpaper instead");
            if !boot {
                let _ = give(None, fit);
            }
            1
        }
    }
}

/// `PATH [FIT]` kept, once it decodes.
fn keep(path: &str, fit: Option<Fit>) -> i64 {
    let Some(files) = taaj::file_service() else {
        eprintln!("wallpaper: there are no files for it");
        return 1;
    };
    // From the root, with its '/' (`path::display`): `resolve` gives
    // "Samples/a.png" for /Samples/a.png, which the setting would refuse.
    let absolute = taaj::files::path::display(&files.resolve(path));
    let Some(Choice::Picture(absolute)) = gui::wallpaper::read(&absolute) else {
        eprintln!("wallpaper: {path}: not a path a wallpaper can be kept as (absolute, at most {} bytes, no `..`)", gui::wallpaper::PATH_MAX);
        return 1;
    };
    match decode(&files, &absolute) {
        Ok(picture) => {
            // The fit first: the display gives the picture once both are
            // changed (it waits a moment after a change for the next).
            if let Some(fit) = fit {
                if let Err(why) = set(FIT_SETTING, fit.word()) {
                    eprintln!("wallpaper: {why}");
                    return 1;
                }
            }
            match set(SETTING, &absolute) {
                Ok(()) => {
                    let fit = fit.map_or_else(|| String::from("as kept"), |fit| String::from(fit.word()));
                    log!("kept {absolute} ({fit})");
                    println!("wallpaper: {absolute} ({}x{}), {fit} - kept; the desktop shows it", picture.width, picture.height);
                    0
                }
                Err(why) => {
                    eprintln!("wallpaper: {why}");
                    1
                }
            }
        }
        Err(why) => {
            eprintln!("wallpaper: {path}: {why} - not kept");
            1
        }
    }
}

fn keep_fit(fit: Fit) -> i64 {
    match set(FIT_SETTING, fit.word()) {
        Ok(()) => {
            println!("wallpaper: {} - kept", fit.word());
            0
        }
        Err(why) => {
            eprintln!("wallpaper: {why}");
            1
        }
    }
}

fn usage() -> i64 {
    eprintln!("usage: wallpaper [--boot] | wallpaper PATH [fill|fit|centre] | wallpaper drawn | wallpaper --fit fill|fit|centre");
    2
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match words[..] {
        [] => apply(false),
        ["--boot"] => apply(true),
        [DRAWN] => match set(SETTING, DRAWN) {
            Ok(()) => {
                log!("kept {DRAWN}");
                println!("wallpaper: the drawn wallpaper - kept");
                0
            }
            Err(why) => {
                eprintln!("wallpaper: {why}");
                1
            }
        },
        ["--fit", word] => match Fit::read(word) {
            Some(fit) => keep_fit(fit),
            None => usage(),
        },
        [path] if !path.starts_with('-') => keep(path, None),
        [path, word] if !path.starts_with('-') => match Fit::read(word) {
            Some(fit) => keep(path, Some(fit)),
            None => usage(),
        },
        _ => usage(),
    }
}
