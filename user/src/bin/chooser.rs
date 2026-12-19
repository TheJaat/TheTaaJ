//! chooser - the file chooser (K279, chooser-1): a service of its own,
//! started by init, that the display passes applications' requests for a
//! file to. What it decides is `gui::chooser` (host-tested); this is the
//! window and the files.
//!
//! **What an application gets** is one open file - the one the user
//! picked here - and its name: to read for an open; for a save,
//! `NAME.saving`, to write, emptied. Never a path or a directory, and
//! never the file service: the chooser has that (startup handle 1), the
//! application need not.
//!
//! **Only the user picks.** The chooser's window is opened on the choice's
//! own channel (`App::open_on`), so the display knows it is the chooser's
//! and lets only the user's keys and clicks into it: no input method's
//! text, nothing dropped on it. The application's request carries only a
//! title, open or save, and a suggested plain name; where the chooser
//! starts is its own choice - the folder last used in this session, the
//! session's home at first.
//!
//! **Only what the person at the keyboard may reach** (K108, chooser-session-1).
//! The chooser is one service holding the whole disk, and a user's
//! programs reach it too (their sessions have `windows`). So each choice
//! is made through the session's own view: the log-in writes who is at
//! the keyboard (`users::session::FILE`), and for a user the chooser
//! opens that user's view (`open::VIEW` on their home - exactly what
//! their session's `files` is) and lists, opens and saves through it.
//! An administrator's choices, and a machine with nobody logged in, use
//! the whole disk, as their shells do. A session file that cannot be
//! read, or a view that cannot be opened, refuses the choice: never the
//! whole disk for a user. Before this, a user could open or overwrite
//! any file - another user's home, `/etc/private` - through any
//! program's Open or Save.
//!
//! **A save is put in place only when the application says so.** After
//! the pick, the chooser waits - with the next requests - for `DONE`
//! from the display: kept, and `NAME.saving` is renamed over NAME, in one
//! commit on TaajFS (paint-1's journal); given up, or the window closed,
//! or the application or the display gone (the channel closed), and
//! `NAME.saving` is removed, NAME left as it was. Replacing a file that
//! is there is asked in the chooser's window first.
//!
//! The log, for tests, each line with the choice's number (from 1, in
//! the order the display passed them): `[chooser] choice C for window
//! N: open|save "TITLE", starting in /FOLDER`, `choice C: picked /PATH`,
//! `choice C: asks to replace /PATH`, `choice C: cancelled`,
//! `choice C: /PATH saved`, `choice C: /PATH not
//! saved: /PATH.saving removed`.
//!
//! **A session's own chooser** (K279, chooser-session-2): started for a
//! user's session with its requests on its standard input and its names
//! only the session's `files` - the user's view, exactly what their
//! shell has. It chooses through those files only, from their top (the
//! user's home), and never reads `/var/session`. The display sends it
//! only the choices of windows opened through that session's door
//! (`gui::choosers`), so a later log-in - an administrator's - never
//! widens it. When the display closes its requests (the session ended),
//! its saves still waiting are given up, and it exits. Until the log-in
//! starts one for each user's session, the machine's chooser keeps
//! chooser-session-1's rule above.
//!
//! Startup handles (chooser.service): 0 its requests (`chooser.in`), 1
//! the file service (`files.out`). A session's: its requests as standard
//! input, `files` from its names.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gfx::Rect;
use gui::chooser::{self, Browser, Chosen, Ending, Forward, Outcome, Status};
use gui::text::Key;
use gui::toolkit::{text_height, TEXT_SCALE};
use taaj::app::{App, AppEvent};
use fileserver::save;
use taaj::files::{open, Files, Kind};
use taaj::{Buffer, Handle};

taaj::program!(main);

const WIDTH: u32 = 520;
const HEIGHT: u32 = 380;
/// Saves picked and not yet done with, at most (the display allows as
/// many choices at once).
const SAVES_MAX: usize = 4;

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<200>::new();
        let _ = write!(line, "[chooser] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

/// A save picked: the choice's channel, the path picked, and where the
/// save goes (`fileserver::save`: a link followed, TARGET.saving beside
/// its target).
struct Saving {
    number: u64,
    channel: Handle,
    path: String,
    place: save::Place,
    /// The session's view it was picked through (a user's), closed when
    /// it is done; None for the whole disk.
    view: Option<Handle>,
}

/// Whose choice it is (chooser-session-1).
enum Whose {
    /// Nobody logged in (no users, or none at the keyboard): the whole
    /// disk, as before K108.
    Machine,
    Session(users::session::Session),
    /// A session file that could not be read or is not one: refused.
    Unknown,
}

fn whose(files: &Files) -> Whose {
    let mut bytes = Vec::new();
    match files.read(&format!("/{}", users::session::FILE), |piece| bytes.extend_from_slice(piece)) {
        Err(taaj::files::FileError::Refused(taaj::files::Status::NotFound)) => Whose::Machine,
        Err(_) => Whose::Unknown,
        Ok(_) => match core::str::from_utf8(&bytes).ok().and_then(users::session::parse) {
            Some(session) => Whose::Session(session),
            None => Whose::Unknown,
        },
    }
}

/// A user's view of the disk, as their session's `files` is (login.rs):
/// their home writable, the system read-only, no other home.
fn view_of(files: &Files, home: &str) -> Option<Handle> {
    files.open(&format!("/{home}"), open::VIEW | open::DIRECTORY | open::READ | open::WRITE).and_then(|file| file.share()).ok()
}

/// A path as the log shows it, from the root.
fn shown(path: &str) -> String {
    format!("/{}", path.trim_start_matches('/'))
}

/// The folder's entries, or None if it cannot be listed.
fn list(files: &Files, folder: &str) -> Option<Vec<(String, bool)>> {
    let mut entries = Vec::new();
    let name = if folder.is_empty() { "." } else { folder };
    files
        .list(name, |entry, kind, _| {
            if entries.len() <= chooser::ENTRIES_MAX {
                entries.push((String::from(entry), kind == Kind::Directory));
            }
        })
        .ok()?;
    Some(entries)
}

fn draw(app: &mut App, browser: &Browser, heading: &str) {
    let bounds = app.bounds();
    let theme = app.theme;
    let line = text_height() + 4;
    let mut surface = app.window.surface();
    surface.fill(bounds, theme.panel);
    let mut y = 6;
    let text = |surface: &mut gfx::Surface, y: i32, s: &str, pixel: u32| {
        // The toolkit's font is ASCII: other characters as '?'.
        let bytes: Vec<u8> = s.chars().map(|c| if c.is_ascii() && !c.is_ascii_control() { c as u8 } else { b'?' }).collect();
        surface.text(8, y, &bytes, TEXT_SCALE, pixel);
    };
    text(&mut surface, y, heading, theme.text);
    y += line as i32;
    text(&mut surface, y, &format!("Folder: {}", shown(&browser.folder)), theme.text);
    y += line as i32 + 4;
    // The rows that fit, the selected one among them.
    let bottom = HEIGHT as i32 - 3 * line as i32 - 8;
    let rows = ((bottom - y) / line as i32).max(1) as usize;
    let first = browser.selected.saturating_sub(rows - 1);
    for (n, entry) in browser.entries.iter().enumerate().skip(first).take(rows) {
        let row = Rect::new(4, y - 2, WIDTH - 8, line);
        if n == browser.selected {
            surface.fill(row, theme.button_pressed);
        }
        let name = if entry.folder { format!("{}/", entry.name) } else { entry.name.clone() };
        text(&mut surface, y, &name, theme.text);
        y += line as i32;
    }
    if browser.entries.is_empty() {
        text(&mut surface, y, "(empty)", theme.text);
    }
    if browser.cut {
        text(&mut surface, bottom, &format!("(only the first {} shown)", chooser::ENTRIES_MAX), theme.text);
    }
    let mut y = HEIGHT as i32 - 2 * line as i32 - 6;
    if browser.save {
        let prompt = match &browser.asking {
            Some(path) => format!("Replace {}? Enter or y: yes; Escape or n: no", shown(path)),
            None => format!("Name: {}_", browser.name),
        };
        text(&mut surface, y, &prompt, theme.text);
    }
    y += line as i32;
    let hint = if browser.save { "Enter: save here  Backspace: up  Escape: cancel" } else { "Type: find  Enter: open  Backspace: up  Escape: cancel" };
    text(&mut surface, y, hint, theme.text);
    app.window.damage(bounds);
}

/// Sends the answer on the choice's channel; a picked one with the file.
fn answer(channel: Handle, status: Status, name: &str, file: Option<Handle>) {
    let mut message = [0u8; 2 + chooser::NAME_MAX];
    let Some(n) = (Chosen { status, name }).encode(&mut message) else { return };
    let handles: Vec<Handle> = file.into_iter().collect();
    if taaj::send(channel, &message[..n], &handles).is_err() {
        for handle in handles {
            let _ = taaj::close(handle);
        }
    }
}

/// One choice, shown until the user picks or cancels. A save picked is
/// returned, to wait for the application's DONE.
fn serve(files: &Files, forward: &Forward, channel: Handle, last: &mut String, number: u64) -> Option<Saving> {
    let mut browser = Browser::new(forward.save, last, forward.name);
    let listed = match list(files, &browser.folder) {
        Some(listed) => listed,
        None => {
            browser.folder = String::new();
            list(files, "").unwrap_or_default()
        }
    };
    browser.set_entries(listed);
    let heading = format!("{}: {}", if forward.save { "Save" } else { "Open" }, forward.title);
    let mut app = match App::open_on(channel, heading.as_bytes(), WIDTH, HEIGHT) {
        Ok(app) => app,
        Err(error) => {
            log!("choice {number} for window {}: no window ({})", forward.window, error.describe());
            answer(channel, Status::Failed, "", None);
            return None;
        }
    };
    log!("choice {number} for window {}: {} \"{}\", starting in {}", forward.window, if forward.save { "save" } else { "open" }, forward.title, shown(&browser.folder));
    draw(&mut app, &browser, &heading);
    loop {
        let key = match app.next() {
            AppEvent::Key(Key::Up) => chooser::Key::Up,
            AppEvent::Key(Key::Down) => chooser::Key::Down,
            AppEvent::Key(Key::Enter) => chooser::Key::Enter,
            AppEvent::Key(Key::Backspace) => chooser::Key::Backspace,
            AppEvent::Key(Key::Char(c)) => chooser::Key::Char(c),
            AppEvent::Escape => chooser::Key::Escape,
            // A click on a row selects it.
            AppEvent::Pointer { y, buttons, .. } if buttons & 1 != 0 => {
                let line = (text_height() + 4) as i32;
                let top = 6 + 2 * line + 4;
                if y >= top {
                    let rows = (HEIGHT as i32 - 3 * line - 8 - top) / line;
                    let first = browser.selected.saturating_sub(rows.max(1) as usize - 1);
                    let row = first + ((y - top) / line) as usize;
                    if row < browser.entries.len() && (y - top) / line < rows {
                        browser.selected = row;
                        if browser.save && !browser.entries[row].folder {
                            browser.name = browser.entries[row].name.clone();
                        }
                        draw(&mut app, &browser, &heading);
                    }
                }
                continue;
            }
            AppEvent::Close => chooser::Key::Escape,
            AppEvent::Gone => {
                answer(channel, Status::Failed, "", None);
                return None;
            }
            AppEvent::Theme => {
                draw(&mut app, &browser, &heading);
                continue;
            }
            _ => continue,
        };
        let was_asking = browser.asking.is_some();
        match browser.key(key) {
            Outcome::Drawn => {
                if let Some(path) = browser.asking.as_ref().filter(|_| !was_asking) {
                    log!("choice {number}: asks to replace {}", shown(path));
                }
                draw(&mut app, &browser, &heading);
            }
            Outcome::Go(folder) => match list(files, &folder) {
                Some(listed) => {
                    browser.folder = folder;
                    browser.set_entries(listed);
                    draw(&mut app, &browser, &heading);
                }
                None => log!("choice {number}: {} cannot be listed", shown(&folder)),
            },
            Outcome::Cancel => {
                log!("choice {number}: cancelled");
                answer(channel, Status::Cancelled, "", None);
                return None;
            }
            Outcome::Pick(path) => {
                *last = String::from(chooser::parent(&path));
                let name = String::from(path.rsplit('/').next().unwrap_or(&path));
                // Only the rights asked for: to read for an open; for a
                // save, to write the file beside the one chosen - beside
                // its target, if it is a symbolic link, so the link stays
                // (fileserver::save; the same SAVING as gui::chooser's).
                let (opened, place) = if forward.save {
                    match save::place(&mut &*files, &path) {
                        Ok(place) => (files.open(&place.saving, open::WRITE | open::CREATE | open::TRUNCATE), Some(place)),
                        Err(error) => (Err(error), None),
                    }
                } else {
                    (files.open(&path, open::READ), None)
                };
                let handle = opened.and_then(|file| if file.kind() == Kind::File { file.share() } else { Err(taaj::files::FileError::Refused(taaj::files::Status::IsDirectory)) });
                return match handle {
                    Ok(handle) => {
                        log!("choice {number}: picked {}", shown(&path));
                        answer(channel, Status::Picked, &name, Some(handle));
                        place.map(|place| Saving { number, channel, path, place, view: None })
                    }
                    Err(error) => {
                        log!("choice {number}: could not open {}: {}", shown(&path), error.describe());
                        if let Some(place) = &place {
                            save::give_up(&mut &*files, place);
                        }
                        answer(channel, Status::Failed, "", None);
                        None
                    }
                };
            }
        }
    }
}

/// A save's end: TARGET.saving put in place of TARGET only when kept -
/// the old file's mode and attributes given to it first, then renamed
/// over it (fileserver::save); otherwise removed.
fn end_save(files: &Files, saving: Saving, message: Option<&[u8]>) {
    let place = &saving.place;
    match chooser::ending(message) {
        Ending::Rename => match save::put_in_place(&mut &*files, place) {
            Ok(()) if place.target.trim_start_matches('/') == saving.path => log!("choice {}: {} saved", saving.number, shown(&saving.path)),
            Ok(()) => log!("choice {}: {} saved (through the link, to {})", saving.number, shown(&saving.path), shown(&place.target)),
            Err(error) => log!("choice {}: {} not saved: {}", saving.number, shown(&saving.path), error.describe()),
        },
        Ending::Remove => {
            save::give_up(&mut &*files, place);
            log!("choice {}: {} not saved: {} removed", saving.number, shown(&saving.path), shown(&place.saving));
        }
    }
    let _ = taaj::close(saving.channel);
}

/// Where this chooser's requests come from, and through which files it
/// chooses: a session's (standard input, its names' `files`; true), or
/// the machine's service's (startup handles 0 and 1; false).
fn started() -> Option<(Handle, Handle, bool)> {
    if let (Some(requests), Some(names)) = (taaj::stdin(), taaj::services()) {
        return names.lookup("files").ok().map(|files| (requests, files, true));
    }
    Some((taaj::startup_handle(0)?, taaj::startup_handle(1)?, false))
}

fn main() -> i64 {
    let Some((requests, files, for_session)) = started() else {
        log!("not started as a service or for a session: no requests or files");
        return 1;
    };
    let files = Files::new(files);
    let mut last = String::new();
    // The session `last` belongs to: a new one starts in its home.
    let mut last_session: Option<users::session::Session> = None;
    let mut saves: Vec<Saving> = Vec::new();
    let mut number = 0u64;
    log!("ready ({})", if for_session { "for a session, through its files only" } else { "for the machine" });
    loop {
        let mut waited: Vec<Handle> = alloc::vec![requests];
        waited.extend(saves.iter().map(|s| s.channel));
        let Ok(ready) = taaj::object_wait(&waited) else { return 5 };
        if ready > 0 {
            // A save's DONE, ABANDONED, or its channel closed.
            let saving = saves.remove(ready - 1);
            let mut message = [0u8; 8];
            let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
            let received = taaj::receive(saving.channel, &mut message, &mut handles);
            if let Ok((_, given)) = received {
                for &handle in &handles[..given] {
                    let _ = taaj::close(handle);
                }
            }
            // Through the files it was picked through.
            let view = saving.view;
            let through = view.map(Files::new);
            end_save(through.as_ref().unwrap_or(&files), saving, received.ok().map(|(n, _)| &message[..n]));
            if let Some(view) = view {
                let _ = taaj::close(view);
            }
            continue;
        }
        let mut message = [0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; abi::MESSAGE_HANDLES_MAX as usize];
        let (n, given) = match taaj::receive(requests, &mut message, &mut handles) {
            Ok(received) => received,
            Err(_) => {
                // The display let go of this chooser (a session's ended,
                // chooser-session-2): a save still waiting for its Done
                // is given up - its NAME.saving removed.
                for saving in saves.drain(..) {
                    let view = saving.view;
                    let through = view.map(Files::new);
                    end_save(through.as_ref().unwrap_or(&files), saving, None);
                    if let Some(view) = view {
                        let _ = taaj::close(view);
                    }
                }
                log!("its requests ended: done");
                return 0;
            }
        };
        let (Some(forward), &[channel]) = (Forward::decode(&message[..n]), &handles[..given]) else {
            for &handle in &handles[..given] {
                let _ = taaj::close(handle);
            }
            continue;
        };
        number += 1;
        if forward.save && saves.len() >= SAVES_MAX {
            log!("choice {number} for window {}: refused, {SAVES_MAX} saves are waiting", forward.window);
            answer(channel, Status::Failed, "", None);
            let _ = taaj::close(channel);
            continue;
        }
        // Through whose files (chooser-session-1), and from where. A
        // session's own chooser has only its session's files, from their
        // top: no file to read.
        let session = match if for_session { Whose::Machine } else { whose(&files) } {
            Whose::Machine => None,
            Whose::Session(session) => Some(session),
            Whose::Unknown => {
                log!("choice {number} for window {}: refused, who is at the keyboard is not known ({} unreadable)", forward.window, shown(users::session::FILE));
                answer(channel, Status::Failed, "", None);
                let _ = taaj::close(channel);
                continue;
            }
        };
        if session != last_session {
            last = session.as_ref().map(|s| s.home.clone()).unwrap_or_default();
            last_session = session.clone();
        }
        let view = match &session {
            Some(s) if !s.admin => match view_of(&files, &s.home) {
                Some(view) => Some(view),
                None => {
                    log!("choice {number} for window {}: refused, the view of /{} could not be opened", forward.window, s.home);
                    answer(channel, Status::Failed, "", None);
                    let _ = taaj::close(channel);
                    continue;
                }
            },
            _ => None,
        };
        let through = view.map(Files::new);
        match serve(through.as_ref().unwrap_or(&files), &forward, channel, &mut last, number) {
            Some(mut saving) => {
                saving.view = view;
                saves.push(saving);
            }
            None => {
                let _ = taaj::close(channel);
                if let Some(view) = view {
                    let _ = taaj::close(view);
                }
            }
        }
    }
}
