//! fileman [DIR] - the files in a window (K121), on the toolkit: the
//! directory's entries in a list, directories first; what is selected
//! shown beside it - a picture small (`image`), the first lines of a
//! text, a directory's count. Enter (or a click on the selected row)
//! goes into a directory, Backspace back up; Delete removes the file
//! selected, asked first in a dialog. The right button opens a menu
//! (Open, Remove) where it is pressed. A row dragged with the left
//! button (K233) drags its file's full path: let go over a terminal or
//! an editor, the path is typed there. A file's row drags the file too
//! (desktop-k232-1): let go over a window that takes dropped files, that
//! window is given the file itself, opened here read-only - never its
//! path, nor anything else on the disk. Each entry has an icon (K122): a
//! folder, a picture (a .png or .jpg), a file - PNGs built in, from
//! `user/icons` (made by `tools/make-icons.py`).
//!
//! A file opened (Enter, a click on the selected row, Open in the menu;
//! desktop-basics-1) is shown by the program that opens its kind - a
//! picture in `view`, a sound in `player`, a film in `video`, a page in
//! `browse`, anything else in `edit` (`gui::launcher::opener`) - asked
//! of the desk, which has the terminal's shell start it as it starts a
//! desk icon's (files-launch-1): with that program's own manifest's
//! rights, not fileman's.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gfx::Rect;
use gui::text::Key;
use gui::widgets::{column, inset, row, Dialog, Form, FormEvent, List, Menu, Size, Widget};
use image::{Limits, Picture};
use gui::intl::{tr, trf, trnf};
use taaj::app::{draw_picture, icon, App, AppEvent};
use taaj::files::{open, path, File, Files, Kind};
use taaj::{eprintln, Buffer};

taaj::program!(main);

const WIDTH: u32 = 720;
const HEIGHT: u32 = 460;
/// The biggest file looked into for the preview.
const PREVIEW_MAX: u64 = 4 << 20;
/// The icons' room before each entry's name.
const ICON: u32 = 16;

/// The icons, as PNGs: a directory, a picture, any other file.
const FOLDER_PNG: &[u8] = include_bytes!("../../icons/folder.png");
const PICTURE_PNG: &[u8] = include_bytes!("../../icons/picture.png");
const FILE_PNG: &[u8] = include_bytes!("../../icons/file.png");

/// Which icon an entry has: by its name - not read for it.
fn icon_of(name: &str, dir: bool) -> usize {
    let lower = name.to_ascii_lowercase();
    if dir {
        0
    } else if [".png", ".jpg", ".jpeg"].iter().any(|end| lower.ends_with(end)) {
        1
    } else {
        2
    }
}

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<200>::new();
        let _ = write!(line, "[fileman] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

/// The widgets' places in the form.
const PATH: usize = 0;
const LIST: usize = 1;
const INFO: usize = 2;

struct FileMan {
    app: App,
    files: Files,
    form: Form,
    /// The directory shown, from the root.
    path: String,
    /// Its entries: name, and whether a directory - ".." first, but at
    /// the root.
    entries: Vec<(String, bool, u64)>,
    /// Where the preview goes.
    preview: Rect,
    picture: Option<Picture>,
    /// The icons, decoded once (`icon_of`'s order); one that would not
    /// decode is left out.
    icons: [Option<Picture>; 3],
    dialog: Option<(Dialog, String)>,
    menu: Option<Menu>,
    /// The left button's press (K233): where, and whether it may still
    /// become a drag (pressed on the list, not tried yet).
    press: Option<((i32, i32), bool)>,
    /// A drag of a row's path is under way: the moves are the display's
    /// until the release.
    dragging: bool,
    /// The file dragged with it (desktop-k232-1), opened read-only: held
    /// until the release - the display has a copy of its channel.
    dragged_file: Option<File>,
    /// A press on the selected row (the list's Activated): opened at the
    /// release, if the press never became a drag. Opened at the press, a
    /// drag of the selected row opened it too - its program's window
    /// over Files, or where the file was being dragged to (stack-batch-2,
    /// monitors64-test, once Files' Open started a program that shows).
    open_at_release: Option<usize>,
}

impl FileMan {
    /// The pointer, but for the right button's menu: the form's, and a
    /// drag (K233) once a press on the list has moved
    /// `gui::drag::THRESHOLD` pixels - the selected row's path, never
    /// "..". Tried once a press.
    fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> FormEvent {
        if buttons & 1 == 0 {
            // A click on the selected row - pressed and let go without
            // becoming a drag (the press is then still `(_, true)`):
            // opened now.
            // Still the selected row, of these entries: nothing moved the
            // list while the button was held.
            let selected = self.form.list(LIST).and_then(List::selected);
            let open = self.open_at_release.take().filter(|&at| !self.dragging && matches!(self.press, Some((_, true))) && selected == Some(at) && at < self.entries.len());
            self.press = None;
            self.dragging = false;
            self.dragged_file = None;
            let event = self.form.pointer(x, y, buttons);
            return match open {
                Some(at) => FormEvent::Activated(LIST, at),
                None => event,
            };
        }
        if self.dragging {
            return FormEvent::Nothing;
        }
        let mut event = self.form.pointer(x, y, buttons);
        match self.press {
            None => {
                let on_list = self.form.list(LIST).is_some_and(|list| list.rect.contains(x, y));
                self.press = Some(((x, y), on_list));
                // Held until the release: this press may yet be a drag.
                self.open_at_release = match event {
                    FormEvent::Activated(LIST, at) if on_list => Some(at),
                    _ => None,
                };
                if self.open_at_release.is_some() {
                    event = FormEvent::Redraw;
                }
            }
            Some((from, true)) if gui::drag::far_enough(from, (x, y)) => {
                self.press = Some((from, false));
                self.open_at_release = None;
                let row = self.form.list(LIST).and_then(List::selected);
                if let Some((name, _, _)) = row.and_then(|at| self.entries.get(at)).filter(|(name, _, _)| name != "..") {
                    let path = self.full(name);
                    // A name with a control character in it is not dragged
                    // (`gui::drag::safe`): dropped on a terminal, a newline
                    // in it would run what follows.
                    if !gui::drag::safe(path.as_bytes()) {
                        log!("{} not dragged: a control character in its name", path.escape_debug());
                        return event;
                    }
                    match self.app.window.drag(path.as_bytes()) {
                        Ok(()) => {
                            log!("dragging {path}");
                            self.dragging = true;
                        }
                        Err(error) => log!("{path} not dragged: {error:?}"),
                    }
                    // A file, not a directory: the file itself with it
                    // (desktop-k232-1), for a window that takes files.
                    // Read-only: a drop never lets the window it lands on
                    // change the file (the file service refuses).
                    let is_file = row.and_then(|at| self.entries.get(at)).is_some_and(|(_, dir, _)| !dir);
                    if self.dragging && is_file && gui::chooser::plain_name(name) {
                        let shared = self.files.open(&path, open::READ).ok().and_then(|file| file.share().ok().map(|copy| (file, copy)));
                        match shared {
                            Some((file, copy)) => match self.app.window.drag_file(copy, false, name) {
                                Ok(()) => {
                                    log!("dragging the file {name}, read-only");
                                    self.dragged_file = Some(file);
                                }
                                Err(error) => log!("the file {name} not dragged: {error:?}"),
                            },
                            None => log!("the file {name} could not be opened to drag"),
                        }
                    }
                }
            }
            Some(_) => {}
        }
        event
    }

    fn full(&self, name: &str) -> String {
        if name == ".." {
            let parent = self.path.trim_end_matches('/').rsplit_once('/').map_or("/", |(parent, _)| if parent.is_empty() { "/" } else { parent });
            return String::from(parent);
        }
        if self.path == "/" { alloc::format!("/{name}") } else { alloc::format!("{}/{name}", self.path) }
    }

    /// Reads the directory again, and shows it.
    fn load(&mut self) {
        let mut entries = Vec::new();
        let listed = self.files.list(&self.path.clone(), |name, kind, size| entries.push((String::from(name), kind == Kind::Directory, size)));
        entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        if self.path != "/" {
            entries.insert(0, (String::from(".."), true, 0));
        }
        match listed {
            Ok(_) => log!("{}: {} entries", self.path, entries.len()),
            Err(error) => log!("{}: {}", self.path, error.describe()),
        }
        let items = entries.iter().map(|(name, dir, size)| if *dir { alloc::format!("{name}/") } else { trf!("{name}  ({size} bytes)", name = name, size = size) }).collect();
        if let Some(list) = self.form.list_mut(LIST) {
            list.set_items(items);
        }
        self.entries = entries;
        self.open_at_release = None;
        if let Some(Widget::Label { text, .. }) = self.form.widgets.get_mut(PATH) {
            text.clone_from(&self.path);
        }
        self.select();
    }

    /// The selected entry's preview: a picture, the start of a text, a
    /// directory's count.
    fn select(&mut self) {
        self.picture = None;
        let Some(at) = self.form.list(LIST).and_then(List::selected) else { return self.info(String::from(tr!("empty"))) };
        let (name, dir, size) = self.entries[at].clone();
        let path = self.full(&name);
        if dir {
            let mut count = 0;
            let _ = self.files.list(&path, |_, _, _| count += 1);
            return self.info(trnf!("{name}/: {count} entry", "{name}/: {count} entries", count, name = name, count = count));
        }
        if size > PREVIEW_MAX {
            return self.info(trf!("{name}: {size} bytes", name = name, size = size));
        }
        let mut bytes = Vec::new();
        if self.files.read(&path, |piece| bytes.extend_from_slice(piece)).is_err() {
            return self.info(trf!("{name}: cannot be read", name = name));
        }
        if image::kind(&bytes).is_some() {
            match image::decode(&bytes, Limits::default()) {
                Ok(picture) => {
                    let text = trf!("{name}: a picture, {width}x{height}", name = name, width = picture.width, height = picture.height);
                    log!("preview of {name}: a picture, {}x{}", picture.width, picture.height);
                    self.picture = Some(picture.fitted(self.preview.width, self.preview.height));
                    return self.info(text);
                }
                Err(error) => return self.info(alloc::format!("{name}: {}", error.describe())),
            }
        }
        // A text: its first line.
        let text = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]);
        let first = text.lines().next().unwrap_or("");
        self.info(trf!("{name}: {size} bytes - {first}", name = name, size = size, first = first));
    }

    fn info(&mut self, text: String) {
        if let Some(Widget::Label { text: label, .. }) = self.form.widgets.get_mut(INFO) {
            *label = text;
        }
    }

    /// Enter, or a click on the selected row: a directory gone into, a
    /// file opened by its kind's program.
    fn open(&mut self, at: usize) {
        let (name, dir, _) = self.entries[at].clone();
        if dir {
            self.path = self.full(&name);
            self.load();
            return;
        }
        let path = self.full(&name);
        let program = gui::launcher::opener(&path, false);
        // Asked of the desk, which asks the terminal's shell, as a desk
        // icon is opened (files-launch-1): the program gets exactly its
        // own manifest's rights. Started here it got no names at all -
        // no window, nothing shown. A package's program (gaps-1's
        // video) is started by the shell from /system/bin with its
        // package's grants (J99); gaps-1's start from here gave it only
        // those Files itself had (stack-batch-2).
        if self.app.window.open_path(&path) {
            log!("asked the desk to open {path} with {program}");
            self.info(trf!("{name}: opening in {program}", name = name, program = program));
            self.app.say(&trf!("{name}, opening", name = name));
        } else {
            log!("could not ask the desk to open {path}: not a path it carries");
            self.info(trf!("{name}: cannot be opened from here (a blank, a quote or a long path)", name = name));
        }
    }

    fn draw(&mut self) {
        let bounds = self.app.bounds();
        let (theme, format) = (self.app.theme, self.app.format);
        let mut surface = self.app.window.surface();
        surface.fill(bounds, theme.panel);
        self.form.draw(&mut surface, &theme, &mut self.app.glyphs, &format);
        // Each row's icon, over the row's colour: the selected one's is
        // the selection's.
        if let Some(list) = self.form.list(LIST) {
            let focused = self.form.focus() == Some(LIST);
            for (n, (name, dir, _)) in self.entries.iter().enumerate() {
                let (Some((x, y)), Some(picture)) = (list.icon_place(n), &self.icons[icon_of(name, *dir)]) else { continue };
                let under = match list.selected() == Some(n) {
                    true if focused => theme.title_focused,
                    true => theme.selection_unfocused,
                    false => theme.panel,
                };
                draw_picture(&mut surface, &format, x, y + 2, picture, under);
            }
        }
        surface.fill(self.preview, theme.border);
        if let Some(picture) = &self.picture {
            let (ox, oy) = (self.preview.x + ((self.preview.width - picture.width) / 2) as i32, self.preview.y + ((self.preview.height - picture.height) / 2) as i32);
            draw_picture(&mut surface, &format, ox, oy, picture, theme.border);
        }
        if let Some(menu) = &self.menu {
            menu.draw(&mut surface, &theme, &mut self.app.glyphs, &format);
        }
        if let Some((dialog, _)) = &self.dialog {
            dialog.draw(&mut surface, &theme, &mut self.app.glyphs, &format);
        }
        self.app.window.damage(bounds);
    }

    /// Delete: asked first.
    fn ask_delete(&mut self) {
        let Some(at) = self.form.list(LIST).and_then(List::selected) else { return };
        let (name, dir, _) = self.entries[at].clone();
        if dir {
            self.info(String::from(tr!("directories are removed with rm, when empty")));
            return;
        }
        // Shown in the language (K307), logged in English.
        let question = trf!("Remove {name}?", name = name);
        self.dialog = Some((Dialog::new(self.app.bounds(), 420, &question, &[tr!("Remove"), tr!("Keep")]), name.clone()));
        log!("asked: Remove {name}?");
    }

    fn answer(&mut self, choice: usize) {
        let Some((_, name)) = self.dialog.take() else { return };
        if choice == 0 {
            let path = self.full(&name);
            match self.files.remove(&path) {
                Ok(()) => log!("removed {path}"),
                Err(error) => log!("{path} not removed: {}", error.describe()),
            }
            self.load();
        } else {
            log!("kept {name}");
        }
    }
}

fn main() -> i64 {
    let arguments = taaj::arguments();
    let Some(files) = taaj::file_service() else {
        eprintln!("fileman: there are no files for it");
        return 1;
    };
    // A path from the root, with its '/' (path::display): the directory
    // and `resolve` give "pics" for /pics, which the file calls would
    // take as a name in the directory fileman was started in - after
    // `cd pics`, /pics/pics.
    let start = path::display(&arguments.first().map_or_else(|| String::from(files.directory()), |dir| files.resolve(dir)));
    // The language (K307): read before anything is shown.
    taaj::intl::start("fileman", gui::intl::SYSTEM);
    let mut app = match App::open(b"fileman", WIDTH, HEIGHT) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("fileman: no window: {}", error.describe());
            return 1;
        }
    };
    app.glyphs = taaj::fonts::toolkit_glyphs(&files, "fileman");
    let parts = column(inset(app.bounds(), 12), &[Size::Fixed(24), Size::Fill(1)], 8);
    let halves = row(parts[1], &[Size::Fill(5), Size::Fill(4)], 12);
    let right = column(halves[1], &[Size::Fixed(24), Size::Fill(1)], 8);
    let mut list = List::new(halves[0]);
    list.icon_room = ICON;
    let widgets = Vec::from([
        Widget::Label { rect: parts[0], text: String::new() },
        Widget::List(list),
        Widget::Label { rect: right[0], text: String::new() },
    ]);
    let mut man = FileMan { app, files, form: Form::new(widgets), path: start, entries: Vec::new(), preview: right[1], picture: None, icons: [None, None, None], dialog: None, menu: None, press: None, dragging: false, dragged_file: None, open_at_release: None };
    man.icons = [icon("folder", FOLDER_PNG), icon("picture", PICTURE_PNG), icon("file", FILE_PNG)];
    let sizes: Vec<String> = man.icons.iter().flatten().map(|p| alloc::format!("{}x{}", p.width, p.height)).collect();
    log!("icons from PNGs: {} decoded ({})", sizes.len(), sizes.join(", "));
    man.form.set_focus(LIST);
    man.load();
    man.draw();
    log!("window {} open, {}x{}", man.app.window.id(), WIDTH, HEIGHT);
    loop {
        let event = man.app.next();
        // A press held for opening at its release (`open_at_release`):
        // forgotten at what may move the list or take the release first -
        // a key (Enter opened it already; Backspace or Down moved the
        // list), the right button, the focus lost (the pointer's grab
        // gone with it), or a dialog or the menu up. Not at the focus
        // given: the display gives it just after the press that clicks
        // an unfocused Files.
        let forget = match event {
            AppEvent::Key(_) | AppEvent::Escape | AppEvent::Focus(false) => true,
            AppEvent::Pointer { buttons, .. } => buttons & 2 != 0,
            _ => false,
        };
        if forget || man.dialog.is_some() || man.menu.is_some() {
            man.open_at_release = None;
        }
        // A dialog up: it takes everything.
        if let Some((dialog, _)) = man.dialog.as_mut() {
            let choice = match event {
                AppEvent::Key(key) => {
                    let shift = man.app.shift;
                    dialog.key(key, shift)
                }
                AppEvent::Escape => Some(dialog.cancel()),
                AppEvent::Pointer { x, y, buttons } => dialog.pointer(x, y, buttons),
                AppEvent::Gone => return 2,
                _ => None,
            };
            if let Some(choice) = choice {
                man.answer(choice);
            }
            man.draw();
            continue;
        }
        // The menu open: its choice, or closed.
        if let Some(menu) = man.menu.as_mut() {
            let choice = match event {
                AppEvent::Key(key) => menu.key(key),
                AppEvent::Escape => Some(None),
                AppEvent::Pointer { x, y, buttons } => menu.pointer(x, y, buttons),
                AppEvent::Gone => return 2,
                _ => None,
            };
            if let Some(choice) = choice {
                man.menu = None;
                match choice {
                    Some(0) => {
                        if let Some(at) = man.form.list(LIST).and_then(List::selected) {
                            man.open(at);
                        }
                    }
                    Some(_) => man.ask_delete(),
                    None => {}
                }
            }
            man.draw();
            continue;
        }
        let form = match event {
            // The right button on the list: its row selected, and the menu.
            AppEvent::Pointer { x, y, buttons } if buttons & 2 != 0 && man.form.list(LIST).is_some_and(|list| list.rect.contains(x, y)) => {
                let selected = man.form.pointer(x, y, 1);
                man.form.pointer(x, y, 0);
                man.menu = Some(Menu::new(man.app.bounds(), x, y, 140, &[tr!("Open"), tr!("Remove")]));
                log!("menu opened");
                if let FormEvent::Selected(_, _) = selected {
                    man.select();
                }
                FormEvent::Redraw
            }
            AppEvent::Key(Key::Delete) => {
                man.ask_delete();
                FormEvent::Redraw
            }
            AppEvent::Key(Key::Backspace) if man.path != "/" => {
                man.path = man.full("..");
                man.load();
                FormEvent::Redraw
            }
            AppEvent::Key(key) => {
                let shift = man.app.shift;
                man.form.key(key, shift)
            }
            AppEvent::Pointer { x, y, buttons } => man.pointer(x, y, buttons),
            AppEvent::Wheel { clicks, .. } => {
                if let Some(list) = man.form.list_mut(LIST) {
                    list.wheel(i32::from(clicks));
                }
                FormEvent::Redraw
            }
            AppEvent::Close | AppEvent::Escape => {
                log!("closed");
                return 0;
            }
            AppEvent::Gone => return 2,
            // High contrast (K127): drawn again in the new colours.
            AppEvent::Theme => FormEvent::Redraw,
            _ => FormEvent::Nothing,
        };
        match form {
            FormEvent::Selected(_, _) => man.select(),
            FormEvent::Activated(_, at) => man.open(at),
            _ => {}
        }
        if form != FormEvent::Nothing {
            man.draw();
        }
        // The screen reader (K127): the row or the field now with the
        // focus, said when it changed.
        man.app.read(&man.form);
    }
}
