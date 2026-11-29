//! fileman [DIR] - the files in a window (K121), on the toolkit: the
//! directory's entries in a list, directories first; what is selected
//! shown beside it - a picture small (`image`), the first lines of a
//! text, a directory's count. Enter (or a click on the selected row)
//! goes into a directory, Backspace back up; Delete removes the file
//! selected, asked first in a dialog. The right button opens a menu
//! (Open, Remove) where it is pressed.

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
use taaj::app::{App, AppEvent};
use taaj::files::{Files, Kind};
use taaj::{eprintln, Buffer};

taaj::program!(main);

const WIDTH: u32 = 720;
const HEIGHT: u32 = 460;
/// The biggest file looked into for the preview.
const PREVIEW_MAX: u64 = 4 << 20;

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
    dialog: Option<(Dialog, String)>,
    menu: Option<Menu>,
}

impl FileMan {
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
        let items = entries.iter().map(|(name, dir, size)| if *dir { alloc::format!("{name}/") } else { alloc::format!("{name}  ({size} bytes)") }).collect();
        if let Some(list) = self.form.list_mut(LIST) {
            list.set_items(items);
        }
        self.entries = entries;
        if let Some(Widget::Label { text, .. }) = self.form.widgets.get_mut(PATH) {
            text.clone_from(&self.path);
        }
        self.select();
    }

    /// The selected entry's preview: a picture, the start of a text, a
    /// directory's count.
    fn select(&mut self) {
        self.picture = None;
        let Some(at) = self.form.list(LIST).and_then(List::selected) else { return self.info(String::from("empty")) };
        let (name, dir, size) = self.entries[at].clone();
        let path = self.full(&name);
        if dir {
            let mut count = 0;
            let _ = self.files.list(&path, |_, _, _| count += 1);
            return self.info(alloc::format!("{name}/: {count} entries"));
        }
        if size > PREVIEW_MAX {
            return self.info(alloc::format!("{name}: {size} bytes"));
        }
        let mut bytes = Vec::new();
        if self.files.read(&path, |piece| bytes.extend_from_slice(piece)).is_err() {
            return self.info(alloc::format!("{name}: cannot be read"));
        }
        if image::kind(&bytes).is_some() {
            match image::decode(&bytes, Limits::default()) {
                Ok(picture) => {
                    let text = alloc::format!("{name}: a picture, {}x{}", picture.width, picture.height);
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
        self.info(alloc::format!("{name}: {size} bytes - {first}"));
    }

    fn info(&mut self, text: String) {
        if let Some(Widget::Label { text: label, .. }) = self.form.widgets.get_mut(INFO) {
            *label = text;
        }
    }

    /// Enter, or a click on the selected row.
    fn open(&mut self, at: usize) {
        let (name, dir, _) = self.entries[at].clone();
        if dir {
            self.path = self.full(&name);
            self.load();
        }
    }

    fn draw(&mut self) {
        let bounds = self.app.bounds();
        let (theme, format) = (self.app.theme, self.app.format);
        let mut surface = self.app.window.surface();
        surface.fill(bounds, theme.panel);
        self.form.draw(&mut surface, &theme, &mut self.app.glyphs, &format);
        surface.fill(self.preview, theme.border);
        if let Some(picture) = &self.picture {
            let (ox, oy) = (self.preview.x + ((self.preview.width - picture.width) / 2) as i32, self.preview.y + ((self.preview.height - picture.height) / 2) as i32);
            for y in 0..picture.height {
                for x in 0..picture.width {
                    let [r, g, b, a] = picture.pixels[(y * picture.width + x) as usize];
                    surface.put(ox + x as i32, oy + y as i32, format.mix(theme.border, format.pixel(r, g, b), a));
                }
            }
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
            self.info(String::from("directories are removed with rm, when empty"));
            return;
        }
        let question = alloc::format!("Remove {name}?");
        self.dialog = Some((Dialog::new(self.app.bounds(), 420, &question, &["Remove", "Keep"]), name));
        log!("asked: {question}");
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
    let start = arguments.first().map_or_else(|| String::from(files.directory()), |dir| files.resolve(dir));
    let app = match App::open(b"fileman", WIDTH, HEIGHT) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("fileman: no window: {}", error.describe());
            return 1;
        }
    };
    let parts = column(inset(app.bounds(), 12), &[Size::Fixed(24), Size::Fill(1)], 8);
    let halves = row(parts[1], &[Size::Fill(5), Size::Fill(4)], 12);
    let right = column(halves[1], &[Size::Fixed(24), Size::Fill(1)], 8);
    let widgets = Vec::from([
        Widget::Label { rect: parts[0], text: String::new() },
        Widget::List(List::new(halves[0])),
        Widget::Label { rect: right[0], text: String::new() },
    ]);
    let mut man = FileMan { app, files, form: Form::new(widgets), path: if start.is_empty() { String::from("/") } else { start }, entries: Vec::new(), preview: right[1], picture: None, dialog: None, menu: None };
    man.form.set_focus(LIST);
    man.load();
    man.draw();
    log!("window {} open, {}x{}", man.app.window.id(), WIDTH, HEIGHT);
    loop {
        let event = man.app.next();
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
                man.menu = Some(Menu::new(man.app.bounds(), x, y, 140, &["Open", "Remove"]));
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
            AppEvent::Pointer { x, y, buttons } => man.form.pointer(x, y, buttons),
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
    }
}
