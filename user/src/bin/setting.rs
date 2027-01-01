//! setting: the machine's settings (K150), from the shell.
//!
//!   setting list [PREFIX]          every setting, or those beginning so
//!   setting get NAME               one
//!   setting set NAME VALUE         changed, kept, and told to watchers
//!   setting watch PREFIX [COUNT]   each change, as it comes (COUNT of them)
//!   setting pack load NAME         a theme pack the system has (thetaaj, daylight)
//!   setting pack load              a theme pack read from the input (< FILE)
//!   setting pack save [NAME]       the look now, as a pack, to the output (> FILE)
//!
//! A theme pack (look-1, `gui::pack`) is data: read strictly - anything
//! wrong refuses all of it - then applied as the settings it names,
//! each written as Settings would write it. The display watches them
//! and follows; it never reads a pack, so a pack can do nothing the
//! user's own clicks could not.
//!
//! Its manifest gives it "settings" (settingsd's settings.change) and,
//! where the shell has it - an administrator's session, the machine's
//! shell - "settings.admin" (settings-guard-1), on which the guarded
//! settings (ssh.admins) are changed too. It asks on settings.admin when
//! it has it, else on "settings".

#![no_std]
#![no_main]

extern crate alloc;

use abi::settings::{CHANGED, GET, LIST, OK, REFUSED, SET, WATCH};
use servicefile::settings::GUARDED_REFUSAL;
use taaj::{eprintln, print, println, Handle};

taaj::program!(main);

/// Why settingsd did not do what was asked.
enum Why {
    /// Said here.
    Plain(&'static str),
    /// A guarded setting asked on settings.change (GUARDED_REFUSAL).
    Guarded,
    /// The pack refused before anything was written (look-2).
    Whole(&'static str),
}

fn ask(settings: Handle, op: u8, text: &str, also: Option<Handle>) -> Result<alloc::vec::Vec<u8>, Why> {
    use Why::Plain;
    let (answer, theirs) = taaj::channel_create().map_err(|_| Plain("no channel"))?;
    let mut request = alloc::vec![op];
    request.extend_from_slice(text.as_bytes());
    let mut handles = alloc::vec![theirs];
    handles.extend(also);
    if taaj::send(settings, &request, &handles).is_err() {
        for handle in handles {
            let _ = taaj::close(handle);
        }
        return Err(Plain("the settings service did not take the request"));
    }
    let mut reply = [0u8; abi::MESSAGE_MAX as usize];
    let got = taaj::receive_until(answer, &mut reply, &mut [], taaj::ticks() + 500);
    let _ = taaj::close(answer);
    match got {
        Ok((n, _)) if n >= 1 && reply[0] == OK => Ok(reply[1..n].to_vec()),
        Ok((n, _)) if n >= 1 && reply[0] == abi::settings::NO_SUCH => Err(Plain("no such setting")),
        Ok((n, _)) if n > 1 && reply[0] == REFUSED && &reply[1..n] == GUARDED_REFUSAL.as_bytes() => Err(Why::Guarded),
        Ok((n, _)) if n > 1 => Err(Plain("refused")),
        _ => Err(Plain("no answer from the settings service")),
    }
}

/// The settings a pack is made of: each written (`load`) or read
/// (`save`) under its own name.
fn apply(settings: Handle, pack: &gui::pack::Pack) -> Result<(), Why> {
    // The cursor's and the icons' themes share one setting with the
    // cursor's size (look-2, `desktop.themes`): read first, before
    // anything is written, and the pack's parts put in it - never kept
    // is the default, exactly what shows; unreadable refuses the pack
    // whole rather than guess the size (the user's).
    let themes = if pack.cursor.is_some() || pack.icons.is_some() {
        let kept = match ask(settings, GET, gui::cursor::SETTING, None) {
            Ok(bytes) => core::str::from_utf8(&bytes).ok().and_then(gui::cursor::Themes::parse).ok_or(Why::Whole("desktop.themes is kept but unreadable"))?,
            Err(Why::Plain("no such setting")) => gui::cursor::Themes::default(),
            // Whatever the refusal, nothing was written: said so.
            Err(Why::Plain(why) | Why::Whole(why)) => return Err(Why::Whole(why)),
            Err(Why::Guarded) => return Err(Why::Whole("desktop.themes could not be read")),
        };
        Some(gui::cursor::Themes { cursor: pack.cursor.unwrap_or(kept.cursor), icons: pack.icons.unwrap_or(kept.icons), ..kept })
    } else {
        None
    };
    // Only what changes is written: a setting written as it was is no
    // change to settingsd, but one never kept is - and the wallpaper's
    // has the display run `wallpaper` in the terminal's shell. Not kept,
    // the wallpaper is the drawn one.
    let set = |name: &str, value: &str| {
        let kept = ask(settings, GET, name, None).ok().map(|bytes| alloc::string::String::from_utf8_lossy(&bytes).into_owned());
        let kept = kept.or_else(|| (name == gui::wallpaper::SETTING).then(|| alloc::string::String::from(gui::wallpaper::DRAWN)));
        if kept.as_deref() == Some(value) {
            return Ok(());
        }
        ask(settings, SET, &alloc::format!("{name}={value}"), None).map(|_| println!("setting: {name}={value}"))
    };
    let word = |on: bool| if on { "on" } else { "off" };
    if let Some(light) = pack.light {
        set(gui::theme::SETTING, gui::theme::value(light))?;
    }
    if let Some(accent) = pack.accent {
        set(gui::accent::SETTING, core::str::from_utf8(&gui::accent::value(accent)).unwrap_or("?"))?;
    }
    if let Some(wallpaper) = &pack.wallpaper {
        set(gui::wallpaper::SETTING, wallpaper)?;
    }
    if let Some(font) = pack.font {
        let face = if font == gui::pack::Font::Pixel { gui::look::Face::Bitmap } else { gui::look::Face::TrueType };
        set(gui::look::CHROME_SETTING, face.value())?;
    }
    if pack.corners.is_some() || pack.shadow.is_some() {
        // A pack with one of the two keeps the other as it is.
        let now = ask(settings, GET, gui::look::SHAPE_SETTING, None).ok().and_then(|bytes| gui::look::read_shape(&alloc::string::String::from_utf8_lossy(&bytes))).unwrap_or(gui::look::SHAPE_DEFAULT);
        set(gui::look::SHAPE_SETTING, &gui::look::shape_value((pack.corners.unwrap_or(now.0), pack.shadow.unwrap_or(now.1))))?;
    }
    // Animations off is reduce motion on; on leaves the user's reduce
    // motion as it is - a pack never turns motion on for someone who
    // asked for none.
    if pack.animations == Some(false) {
        set(gui::animation::REDUCE_MOTION_SETTING, "on")?;
    }
    if let Some(on) = pack.transparency {
        set(gui::blur::SETTING, word(on))?;
    }
    if let Some(themes) = themes {
        set(gui::cursor::SETTING, &themes.write())?;
    }
    Ok(())
}

/// The look now, as a pack named `name`: each setting as kept, or the
/// desktop's own default where none is.
/// None if settingsd does not answer (rather than its defaults saved
/// as the look now).
fn now(settings: Handle, name: &str) -> Option<gui::pack::Pack> {
    // A setting never kept is the default; any other failure, no pack.
    ask(settings, GET, gui::theme::SETTING, None).or_else(|why| if matches!(why, Why::Plain("no such setting")) { Ok(alloc::vec::Vec::new()) } else { Err(why) }).ok()?;
    let get = |setting: &str| ask(settings, GET, setting, None).ok().map(|bytes| alloc::string::String::from_utf8_lossy(&bytes).into_owned());
    let shape = get(gui::look::SHAPE_SETTING).and_then(|value| gui::look::read_shape(&value)).unwrap_or(gui::look::SHAPE_DEFAULT);
    let face = gui::look::kept_face(get(gui::look::CHROME_SETTING).as_deref());
    // Never kept: the default; kept but unreadable: no pack (look-2).
    let themes = match ask(settings, GET, gui::cursor::SETTING, None) {
        Ok(bytes) => gui::cursor::Themes::parse(core::str::from_utf8(&bytes).ok()?)?,
        Err(Why::Plain("no such setting")) => gui::cursor::Themes::default(),
        Err(_) => return None,
    };
    Some(gui::pack::Pack {
        name: alloc::string::String::from(name),
        light: Some(get(gui::theme::SETTING).is_some_and(|value| gui::theme::read(&value) == Ok(true))),
        accent: Some(get(gui::accent::SETTING).and_then(|value| gui::accent::read(&value).ok()).unwrap_or(gui::accent::DEFAULT)),
        wallpaper: Some(match get(gui::wallpaper::SETTING).map(|value| gui::wallpaper::read_shown(&value)) {
            Some(Ok(gui::wallpaper::Choice::Picture(path))) => path,
            _ => alloc::string::String::from(gui::wallpaper::DRAWN),
        }),
        // A kept face it cannot read: left out, not guessed.
        font: face.map(|face| if face == gui::look::Face::Bitmap { gui::pack::Font::Pixel } else { gui::pack::Font::TrueType }),
        corners: Some(shape.0),
        shadow: Some(shape.1),
        animations: Some(!get(gui::animation::REDUCE_MOTION_SETTING).is_some_and(|value| gui::animation::read_reduce_motion(&value) == Ok(true))),
        transparency: Some(get(gui::blur::SETTING).is_none_or(|value| gui::blur::read(&value) != Ok(false))),
        cursor: Some(themes.cursor),
        icons: Some(themes.icons),
    })
}

/// `setting pack load [NAME]`: the system's pack NAME, or one from the
/// input - read whole and strictly, then applied.
fn load(settings: Handle, name: Option<&str>) -> i64 {
    let text: alloc::vec::Vec<u8> = match name {
        Some(name) => match gui::pack::SYSTEM.iter().find(|(file, _)| *file == name) {
            Some((_, text)) => text.as_bytes().to_vec(),
            None => {
                eprintln!("setting: no pack {name:?} - the system's are {}", gui::pack::SYSTEM.map(|(file, _)| file).join(", "));
                return 1;
            }
        },
        None => {
            let mut input = taaj::input();
            // Not the keyboard: a typed `setting pack load` would wait
            // for an end of input that never comes.
            if !input.is_given() || taaj::input_is_keyboard() {
                eprintln!("setting: a pack to load: a name, or the file as the input (setting pack load < FILE)");
                return 2;
            }
            // Read no further than one byte past the limit: enough to
            // refuse it, and an input that never ends (`yes |`) ends here.
            let mut text = alloc::vec::Vec::new();
            let mut piece = [0u8; 1024];
            while text.len() <= gui::pack::SIZE_MAX {
                match input.read(&mut piece) {
                    0 => break,
                    n => text.extend_from_slice(&piece[..n]),
                }
            }
            text
        }
    };
    let pack = match gui::pack::parse(&text) {
        Ok(pack) => pack,
        Err(refused) => {
            eprintln!("setting: the pack is refused, nothing changed: {}", gui::pack::why(refused));
            return 1;
        }
    };
    println!("setting: pack {:?}", pack.name);
    match apply(settings, &pack) {
        Ok(()) => 0,
        Err(Why::Plain(why)) => {
            eprintln!("setting: {why} - the pack is applied only in part");
            1
        }
        Err(Why::Guarded) => {
            eprintln!("setting: a guarded setting - the pack is applied only in part");
            1
        }
        Err(Why::Whole(why)) => {
            eprintln!("setting: {why} - the pack is refused, nothing changed");
            1
        }
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let words: alloc::vec::Vec<&str> = arguments.iter().map(|w| w.as_str()).collect();
    // settings.admin first (settings-guard-1): every setting changed on it.
    let Some(settings) = taaj::services().and_then(|services| services.lookup("settings.admin").or_else(|_| services.lookup("settings")).ok()) else {
        eprintln!("setting: this program was not given the settings");
        return 1;
    };
    let text = |bytes: &[u8]| alloc::string::String::from_utf8_lossy(bytes).into_owned();
    match words[..] {
        ["pack", "load"] => return load(settings, None),
        ["pack", "load", name] => return load(settings, Some(name)),
        ["pack", "save"] | ["pack", "save", _] => {
            let name = words.get(2).copied().unwrap_or("Mine");
            let Some(pack) = now(settings, name) else {
                eprintln!("setting: not saved: no answer from the settings service");
                return 1;
            };
            // Written as `parse` reads it, and read back the same: a name
            // or a kept value it would refuse or read otherwise (a
            // wallpaper's path with " #" in it) is refused here, not
            // saved to fail or change at its load.
            let written = gui::pack::write(&pack);
            match gui::pack::parse(written.as_bytes()) {
                Ok(read) if read == pack => {}
                Ok(_) => {
                    eprintln!("setting: not saved: a value would not read back as it is (a wallpaper's path with a space and a #?)");
                    return 1;
                }
                Err(refused) => {
                    eprintln!("setting: not saved: {}", gui::pack::why(refused));
                    return 1;
                }
            }
            print!("{written}");
            return 0;
        }
        _ => {}
    }
    let done = match words[..] {
        ["list"] | ["list", _] => ask(settings, LIST, words.get(1).copied().unwrap_or(""), None).map(|bytes| print!("{}", text(&bytes))),
        ["get", name] => ask(settings, GET, name, None).map(|bytes| println!("{}", text(&bytes))),
        ["set", name, value] => ask(settings, SET, &alloc::format!("{name}={value}"), None).map(|_| println!("setting: {name}={value}")),
        ["watch", prefix] | ["watch", prefix, _] => {
            let count = words.get(2).and_then(|n| n.parse::<u32>().ok()).unwrap_or(u32::MAX);
            let Ok((events, theirs)) = taaj::channel_create() else { return 1 };
            match ask(settings, WATCH, prefix, Some(theirs)) {
                Ok(_) => {
                    println!("setting: watching {prefix}");
                    for _ in 0..count {
                        let mut event = [0u8; 1 + abi::settings::NAME_MAX + 1 + abi::settings::VALUE_MAX];
                        match taaj::receive(events, &mut event, &mut []) {
                            Ok((n, _)) if n >= 1 && event[0] == CHANGED => println!("setting: changed {}", text(&event[1..n])),
                            _ => break,
                        }
                    }
                    Ok(())
                }
                Err(why) => Err(why),
            }
        }
        _ => {
            eprintln!("usage: setting list [PREFIX] | get NAME | set NAME VALUE | watch PREFIX [COUNT] | pack load [NAME] | pack save [NAME]");
            return 2;
        }
    };
    match done {
        Ok(()) => 0,
        Err(Why::Plain(why) | Why::Whole(why)) => {
            eprintln!("setting: {why}");
            1
        }
        // Only a Set is refused so: the name is the word after `set`.
        Err(Why::Guarded) => {
            eprintln!("setting: {} can be changed only in an administrator's session", words.get(1).copied().unwrap_or("it"));
            1
        }
    }
}
