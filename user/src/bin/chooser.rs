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
//! **Only what the session may reach** (K108). Each user's session has
//! a chooser of its own (below, chooser-session-2) holding only that
//! user's view, and the display sends it only the choices of that
//! session's windows. Since k279-chooser-1 an administrator's session
//! has one too, holding the whole disk (what the session has already)
//! and starting in their home. The machine's chooser - this service,
//! with the whole disk - is reached only by windows opened through the
//! machine's door: init's programs (the desktop's launcher among them),
//! an administrator's session the display could not register, and the
//! shell of a machine with no users. So
//! who is at the keyboard (`/var/session`) no longer decides what it
//! reaches: chooser-session-1 kept it to the latest log-in's view, which
//! an administrator's later log-in widened for a user's open programs;
//! and before that, a user could open or overwrite any file - another
//! user's home, `/etc/private` - through any program's Open or Save. It
//! reads that file for one thing only, where a choice starts: the first
//! after an administrator logs in starts in their home
//! (`gui::chooser::MachineStart`, chooser-admin-1).
//!
//! **The walk** (`gui::chooser::Browser::go`, `Folders`, k279-chooser-1):
//! a link is shown as what it leads to - a folder can be entered - asked
//! of these files, which follow it within what they reach; a folder
//! that cannot be listed (permission denied, gone) or a pick that
//! cannot be opened or written is said in the window, and the choice
//! goes on. Nothing is handed out until a file is open.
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
//! `choice C: in /FOLDER` (walked into), `choice C: /FOLDER cannot be
//! listed`, `choice C: could not open /PATH: WHY` (the choice goes on),
//! `choice C: /PATH saved`, `choice C: /PATH not
//! saved: /PATH.saving removed`.
//!
//! **A session's own chooser** (K279, chooser-session-2): started for a
//! session with its requests on its standard input and its names only
//! the session's `files` - a user's view, or for an administrator the
//! whole disk (k279-chooser-1): exactly what their shell has. It chooses
//! through those files only, starting in the
//! folder its one argument names (the log-in gives the user's home),
//! and never reads `/var/session`. The display sends it
//! only the choices of windows opened through that session's door
//! (`gui::choosers`), so a later log-in - an administrator's - never
//! widens it. When the display closes its requests (the session ended),
//! its saves still waiting are given up, and it exits.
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
use taaj::files::{open, File, Files, Kind};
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
    /// The chooser's own handle to TARGET.saving - the same open file the
    /// application was given a copy of and wrote through: synced before
    /// the rename (durable-saves-1, `end_save`).
    file: File,
    /// The lost-writes epoch of TARGET's file service, asked (after a
    /// sync) before the file was handed out: None if it could not be.
    /// Compared at the end, whoever synced the file meanwhile.
    epoch: Option<Option<u64>>,
}

/// A path as the log shows it, from the root.
fn shown(path: &str) -> String {
    format!("/{}", path.trim_start_matches('/'))
}

/// The chooser's own files, walked (`gui::chooser::Folders`,
/// k279-chooser-1): what is listed, and where a link leads - both asked
/// of the file service, which follows links within these files only (a
/// session's chooser: its user's view).
struct Walk<'a>(&'a Files);

impl chooser::Folders for Walk<'_> {
    fn list(&mut self, folder: &str, max: usize) -> Result<Vec<(String, chooser::Listed)>, String> {
        let mut entries = Vec::new();
        let name = if folder.is_empty() { "." } else { folder };
        self.0
            .list(name, |entry, kind, _| {
                // Names never shown are not counted: the window says
                // "only the first N" only when there are more to show.
                if entries.len() <= max && chooser::plain_name(entry) {
                    let listed = match kind {
                        Kind::Directory => chooser::Listed::Folder,
                        Kind::Symlink => chooser::Listed::Link,
                        Kind::File => chooser::Listed::File,
                        // A socket's name (unix-named-1) is nothing to
                        // open or save over: not shown.
                        Kind::Socket => return,
                    };
                    entries.push((String::from(entry), listed));
                }
            })
            .map_err(|error| String::from(error.describe()))?;
        Ok(entries)
    }

    fn is_folder(&mut self, path: &str) -> Option<bool> {
        self.0.stat(path).ok().map(|(kind, _)| kind == Kind::Directory)
    }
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
    let kinds = if browser.kinds.is_empty() { String::new() } else { format!("  (only {})", browser.kinds.replace(',', ", ")) };
    text(&mut surface, y, &format!("Folder: {}{kinds}", shown(&browser.folder)), theme.text);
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
    // What went wrong at the last step, in place of the "cut" line:
    // the one the user needs now.
    if let Some(note) = &browser.note {
        text(&mut surface, bottom, note, theme.text);
    } else if browser.cut {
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
    // Only files of the kinds the application takes (K279's extension
    // rules, small-power-1), if it named any.
    let mut browser = Browser::new(forward.save, last, forward.name).of_kinds(forward.kinds);
    // Where it was left - or, gone or no longer readable, the top.
    let start = browser.folder.clone();
    if !browser.go(&mut Walk(files), &start) && !browser.go(&mut Walk(files), "") {
        browser.folder = String::new();
        browser.set_entries([]);
    }
    let heading = format!("{}: {}", if forward.save { "Save" } else { "Open" }, forward.title);
    // The window's title is at most the protocol's TITLE_MAX (32 bytes),
    // the heading up to 6 + chooser::TITLE_MAX (48): cut at a character's
    // edge, or the display refuses the window and the choice fails - any
    // title over 26 bytes did (k275-chooser-1's first chooser64-test).
    // The whole heading is still drawn in the window.
    let mut title_end = heading.len().min(gui::protocol::TITLE_MAX);
    while !heading.is_char_boundary(title_end) {
        title_end -= 1;
    }
    let mut app = match App::open_on(channel, heading[..title_end].as_bytes(), WIDTH, HEIGHT) {
        Ok(app) => app,
        Err(error) => {
            log!("choice {number} for window {}: no window ({})", forward.window, error.describe());
            answer(channel, Status::Failed, "", None);
            return None;
        }
    };
    let of = if forward.kinds.is_empty() { String::new() } else { format!(", kinds {}", forward.kinds) };
    log!("choice {number} for window {}: {} \"{}\"{of}, starting in {}", forward.window, if forward.save { "save" } else { "open" }, forward.title, shown(&browser.folder));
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
            Outcome::Go(folder) => {
                // Not listed (permission denied, gone): it stays, and
                // the window says why (k279-chooser-1).
                if browser.go(&mut Walk(files), &folder) {
                    log!("choice {number}: in {}", shown(&folder));
                } else {
                    log!("choice {number}: {} cannot be listed", shown(&folder));
                }
                draw(&mut app, &browser, &heading);
            }
            Outcome::Cancel => {
                log!("choice {number}: cancelled");
                answer(channel, Status::Cancelled, "", None);
                return None;
            }
            Outcome::Pick(path) => {
                let name = String::from(path.rsplit('/').next().unwrap_or(&path));
                // Only the rights asked for: to read for an open; for a
                // save, to write the file beside the one chosen - beside
                // its target, if it is a symbolic link, so the link stays
                // (fileserver::save; the same SAVING as gui::chooser's).
                // Written only: open::WRITE without READ, so the program
                // cannot read the file through it (k275-chooser-1), even
                // once it is renamed over the target. And always a new
                // file: whatever is called TARGET.saving now - a stale one
                // a crash left, a symbolic link or a second name of
                // another file planted there, whose bytes an emptying open
                // would destroy and hand out - is removed first (its name
                // only; refused if it cannot be, `save::clear_stale`),
                // then made with CREATE | EXCLUSIVE (Exists if something
                // came back in between) and NOFOLLOW.
                let (opened, place) = if forward.save {
                    let not_there = |error: &taaj::files::FileError| matches!(error, taaj::files::FileError::Refused(taaj::files::Status::NotFound));
                    // A directory called TARGET.saving is never removed:
                    // the save refused (IsDirectory).
                    let cleared = save::place(&mut &*files, &path).and_then(|place| match save::clear_stale(&mut &*files, &place, not_there) {
                        Ok(()) => Ok(place),
                        Err(save::NotCleared::Directory) => Err(taaj::files::FileError::Refused(taaj::files::Status::IsDirectory)),
                        Err(save::NotCleared::Failed(error)) => Err(error),
                    });
                    match cleared {
                        // Kept (to give up on failure below) only if this
                        // open made the file: one it refused (Exists) is
                        // someone else's, and is left alone.
                        Ok(place) => match files.open(&place.saving, open::WRITE | open::CREATE | open::EXCLUSIVE | open::NOFOLLOW) {
                            Ok(file) => (Ok(file), Some(place)),
                            Err(error) => (Err(error), None),
                        },
                        Err(error) => (Err(error), None),
                    }
                } else {
                    (files.open(&path, open::READ), None)
                };
                // The epoch before the application writes (durable-saves-1):
                // one that cannot be asked refuses the pick, as a file that
                // cannot be opened - never handed out to be thrown away.
                let epoch = place.as_ref().map(|place| files.directory_epoch(&place.target));
                let opened = match &epoch {
                    Some(Err(error)) => Err(*error),
                    _ => opened,
                };
                let handle = opened.and_then(|file| if file.kind() == Kind::File { file.share().map(|handle| (handle, file)) } else { Err(taaj::files::FileError::Refused(taaj::files::Status::IsDirectory)) });
                match handle {
                    Ok((handle, file)) => {
                        // The folder last used: only a pick that was
                        // given (a failed one leaves it).
                        *last = String::from(chooser::parent(&path));
                        log!("choice {number}: picked {}", shown(&path));
                        answer(channel, Status::Picked, &name, Some(handle));
                        return place.map(|place| Saving { number, channel, path, place, file, epoch: epoch.and_then(Result::ok) });
                    }
                    // Not opened (not readable, not writable, a link to
                    // nothing, a folder): said in the window, and the
                    // choice goes on (k279-chooser-1) - before, it was
                    // answered Failed, and the application had to ask
                    // again. Nothing was handed out.
                    Err(error) => {
                        log!("choice {number}: could not open {}: {}", shown(&path), error.describe());
                        if let Some(place) = &place {
                            save::give_up(&mut &*files, place);
                        }
                        browser.not_picked(&path, error.describe());
                        draw(&mut app, &browser, &heading);
                    }
                }
            }
        }
    }
}

/// A save's end: TARGET.saving put in place of TARGET only when kept -
/// the old file's mode and attributes given to it first, then renamed
/// over it (fileserver::save); otherwise removed.
///
/// Kept, it is made durable first (durable-saves-1): synced through the
/// chooser's own handle to it (the application wrote through a copy of
/// that open file: a service that kept it and lost some of its writes
/// owes it an error, one that did not keep it closed its channel), the
/// old file's mode and attributes put on it, and the epoch of its file
/// service asked again. Any error, or an epoch other than the one asked
/// before the file was handed out - whoever was told of a loss
/// meanwhile - and it is removed, not renamed: a restart never puts a
/// short file over TARGET.
fn end_save(files: &Files, saving: Saving, message: Option<&[u8]>) {
    let place = &saving.place;
    let ending = match chooser::ending(message) {
        Ending::Rename => {
            let kept = saving.file.sync().and_then(|()| save::carry_over(&mut &*files, place)).and_then(|()| files.directory_epoch(&place.target));
            match (kept, saving.epoch) {
                (Ok(after), Some(before)) if after == before => Ending::Rename,
                (kept, _) => {
                    let why = match kept {
                        Err(error) => error.describe(),
                        Ok(_) => "a file service started again in between, and lost writes",
                    };
                    log!("choice {}: {} not saved: its writes could not be kept on the disk ({why})", saving.number, shown(&saving.path));
                    save::give_up(&mut &*files, place);
                    let _ = taaj::close(saving.channel);
                    return;
                }
            }
        }
        ending => ending,
    };
    match ending {
        // The mode and attributes are on it already, committed: only the
        // rename (committed at once) is left.
        Ending::Rename => match files.rename(&place.saving, &place.target).inspect_err(|_| save::give_up(&mut &*files, place)) {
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

/// Who the log-in last wrote is at the keyboard (`users::session`), for
/// the machine's chooser's starting folder only (chooser-admin-1): None
/// if nobody is, or the file cannot be read or is not one - the choice
/// then starts where the last one was left, as with nobody logged in.
fn session_file(files: &Files) -> Option<users::session::Session> {
    let mut bytes = Vec::new();
    files.read(&format!("/{}", users::session::FILE), |piece| bytes.extend_from_slice(piece)).ok()?;
    core::str::from_utf8(&bytes).ok().and_then(users::session::parse)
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
    // The folder last used: at first, the top - or, for a session, the
    // folder the log-in named, its user's home (K279's starting folder).
    // Only a plain path within its own files: it reaches nothing more.
    let mut last = String::new();
    if for_session {
        if let Some(home) = taaj::arguments().into_iter().next().filter(|home| chooser::plain_folder(home)) {
            if chooser::Folders::list(&mut Walk(&files), &home, 0).is_ok() {
                last = home;
            }
        }
    }
    // The machine's: an administrator's home when their session is new
    // to it (chooser-admin-1) - only where a choice starts.
    let mut machine_start = chooser::MachineStart::default();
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
            end_save(&files, saving, received.ok().map(|(n, _)| &message[..n]));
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
                    end_save(&files, saving, None);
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
        // Through this chooser's own files (chooser-session-2): a
        // session's, its user's view only; the machine's, the whole disk -
        // reached only by windows of the machine's door (init's programs,
        // an administrator's session, a machine with no users), never a
        // user's, whose session has a chooser of its own. Not who is at
        // the keyboard (`/var/session`): that was chooser-session-1's
        // rule, which a later log-in changed for windows already open.
        // Where the machine's starts (chooser-admin-1): in an
        // administrator's home, the first choice after their log-in -
        // read from the session file the log-in writes, which decides
        // only this starting folder, never what is reached: this chooser
        // has the whole disk whatever it says, and only windows that have
        // it too come here. A session's chooser has its user's home from
        // its argument, and never reads the file.
        if !for_session {
            let session = session_file(&files);
            machine_start.choice(session.as_ref().map(|s| (s.admin, s.home.as_str())), &mut last);
        }
        match serve(&files, &forward, channel, &mut last, number) {
            Some(saving) => saves.push(saving),
            None => {
                let _ = taaj::close(channel);
            }
        }
    }
}
