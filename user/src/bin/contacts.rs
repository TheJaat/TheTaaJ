//! contacts (contacts-1, K309): the address book. A split pane: the
//! contacts, searchable, on the left (name and company); one contact's
//! details on the right, on four tabs (Details, Address, Birthday,
//! Notes); a toolbar (New, Delete, Import, Export) and a status bar.
//!
//! Its contacts are vCard 4.0 files, one a contact, in `~/Contacts/` -
//! `$HOME/Contacts`, or `/Contacts` in a session with no home - which
//! any other address book reads. Import and export are .vcf files the
//! user picks in the file chooser (4.0, 3.0 and 2.1 read; 4.0 written).
//! The reading, writing, search and order are the `vcard` crate's,
//! host-tested and fuzzed; the design, docs/design/contacts.md.
//!
//! Data safety (the design's "The folder and its files"): a contact is
//! saved only when it changed, when it is left (another chosen, New,
//! Delete, Import, Export, close) or at Ctrl+S; written to NAME.new,
//! synced, renamed over NAME, the folder synced. A file changed since
//! it was read is not written over ("changed elsewhere"). A file that
//! is not exactly one card read whole - several cards, or something in
//! it this cannot keep - is read only. A save that fails keeps the
//! window where it is.
//!
//! Keys: Tab and Shift+Tab; Ctrl+N new, Ctrl+D (or Delete in the list)
//! delete, Ctrl+O import, Ctrl+E export, Ctrl+F search, Ctrl+S save,
//! Ctrl+Tab the tabs, Ctrl+Q or Escape close. The log says what was
//! done and counts ("[contacts] ..."), never a name, number or address:
//! it is the system's.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::collections::BTreeSet;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gfx::Rect;
use gui::chooser::Status;
use gui::widgets::{column, inset, CheckBox, ComboBox, Control, DatePicker, Dialog, Form, FormEvent, List, Size, SplitPane, StatusBar, Tabs, TextArea, TextField, Toolbar, Widget};
use gui::text::Key;
use taaj::app::{App, AppEvent};
use taaj::files::{File, FileError, Files, Kind as FileKind};
use taaj::{eprintln, Buffer};
use vcard::text::{clean_line, clean_text};
use vcard::{Address, Birthday, Contact, Kind, Query, Searched, Typed, CARDS_MAX, FIELD_MAX, FILE_MAX, IMPORT_MAX, NOTE_MAX};

taaj::program!(main);

const WIDTH: u32 = 720;
const HEIGHT: u32 = 480;
/// The most bytes read from the folder at start, all files together.
const FOLDER_MAX: u64 = 64 << 20;

// The form's widgets, by their place: each field after the label that
// names it (the screen reader says the label before a widget).
const SEARCH_LABEL: usize = 0;
const SEARCH: usize = 1;
/// No room of its own: the list's name for the screen reader.
const LIST_LABEL: usize = 2;
const LIST: usize = 3;
const NAME_LABEL: usize = 4;
const NAME: usize = 5;
const COMPANY: usize = 7;
const PHONES: [usize; 3] = [9, 11, 13];
const EMAILS: [usize; 2] = [15, 17];
/// Street, City, Region, Postcode, Country.
const ADDRESS: [usize; 5] = [19, 21, 23, 25, 27];
const BIRTHDAY_LABEL: usize = 28;
const NOTES_LABEL: usize = 29;

/// Words shown (plain English, one place each, for i18n-1's `tr!`).
const TOOLS: [&str; 4] = ["New", "Delete", "Import", "Export"];
const PAGES: [&str; 4] = ["Details", "Address", "Birthday", "Notes"];
const ADDRESS_LABELS: [&str; 5] = ["Street", "City", "Region", "Postcode", "Country"];
const NEW: usize = 0;
const DELETE: usize = 1;
const IMPORT: usize = 2;
const EXPORT: usize = 3;

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<200>::new();
        let _ = write!(line, "[contacts] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

/// The controls' indices in the form.
struct Ids {
    toolbar: usize,
    split: usize,
    tabs: usize,
    phone_kinds: [usize; 3],
    email_kinds: [usize; 2],
    has_birthday: usize,
    birthday: usize,
    notes: usize,
    status: usize,
}

/// A file's length and its bytes' FNV-1a hash, as read or last written:
/// what "changed elsewhere" compares.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    length: usize,
    hash: u64,
}

impl Stamp {
    fn of(bytes: &[u8]) -> Stamp {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for &byte in bytes {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        Stamp { length: bytes.len(), hash }
    }
}

/// A contact and its file.
struct Entry {
    contact: Contact,
    searched: Searched,
    /// The folded name: the list's order.
    key: String,
    /// Its file's name in the folder; None until first saved.
    file: Option<String>,
    /// Why it may not be changed (its file is not one card read whole).
    read_only: Option<&'static str>,
    /// Its file as read or last written.
    stamp: Option<Stamp>,
}

impl Entry {
    fn new(contact: Contact, file: Option<String>, read_only: Option<&'static str>, stamp: Option<Stamp>) -> Entry {
        let searched = Searched::of(&contact);
        let key = vcard::fold(&contact.name);
        Entry { contact, searched, key, file, read_only, stamp }
    }
}

/// What the details show, as they were put there: a field the user did
/// not change keeps the contact's value as read.
#[derive(Clone, PartialEq, Eq, Default)]
struct Shown {
    name: String,
    company: String,
    phones: [(usize, String); 3],
    emails: [(usize, String); 2],
    address: [String; 5],
    has_birthday: bool,
    date: (i32, u8, u8),
    note: String,
}

/// A chooser's question open: for which.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    Import,
    Export,
}

struct Book {
    app: App,
    form: Form,
    ids: Ids,
    files: Files,
    /// The folder, from the root, without a leading '/'.
    folder: String,
    entries: Vec<Entry>,
    /// The list's rows: indices into `entries`, matching the search, in
    /// order.
    rows: Vec<usize>,
    /// The contact shown (an index into `entries`, which does not move
    /// while it is shown), and what was shown.
    current: Option<(usize, Shown)>,
    /// A new contact not yet saved: dropped when left unchanged.
    fresh: bool,
    dialog: Option<Dialog>,
    asked: Option<Asked>,
    /// A save failed at a close: a second close closes without it.
    close_armed: bool,
    /// The folder's files' bytes, as read and written: FOLDER_MAX is
    /// what the next start reads, so a save past it is refused.
    folder_bytes: u64,
    /// The last save's folder sync failed: said with "Saved".
    unsynced: bool,
    /// What the reading of the folder had to say (files not read): said
    /// over the count when the list is first made.
    load_note: Option<String>,
    /// The folder was read only in part (past its caps): a new file, whose
    /// random name may sort past where reading stopped, is refused.
    capped: bool,
    /// Why the last leave() failed, for what it stopped.
    refusal: String,
    /// "The change was not kept" (a read-only contact's edit undone by
    /// the last leave()): said again by chose() once the list is made,
    /// which would say the count over it.
    undone: Option<String>,
}

fn main() -> i64 {
    let Some(files) = taaj::file_service() else {
        eprintln!("contacts: it needs the files (~/Contacts)");
        return 1;
    };
    let app = match App::open(b"Contacts", WIDTH, HEIGHT) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("contacts: no window: {}", error.describe());
            return 1;
        }
    };
    let (form, ids) = build(&app);
    let mut book = Book { app, form, ids, files, folder: folder(), entries: Vec::new(), rows: Vec::new(), current: None, fresh: false, dialog: None, asked: None, close_armed: false, folder_bytes: 0, unsynced: false, load_note: None, capped: false, refusal: String::new(), undone: None };
    book.app.glyphs = taaj::fonts::toolkit_glyphs(&book.files, "contacts");
    book.lay_out();
    book.load();
    book.refresh(None);
    book.show_selected();
    book.form.set_focus(SEARCH);
    book.draw();
    log!("window open, {}x{}; {} contacts", WIDTH, HEIGHT, book.entries.len());
    book.run()
}

/// The folder: `$HOME/Contacts`, else `/Contacts` (the console's session
/// has no home, and `cd` alone goes to `/` there) - from the root,
/// without its leading '/', as the file calls take it.
fn folder() -> String {
    let home = taaj::command_line().environment.iter().find_map(|entry| entry.strip_prefix("HOME=").map(String::from)).filter(|home| home.starts_with('/') && !home.split('/').any(|part| part == ".."));
    let home = home.unwrap_or_else(|| String::from("/"));
    let path = format!("{}/Contacts", home.trim_end_matches('/'));
    String::from(path.trim_start_matches('/'))
}

/// The window's widgets and controls, not yet laid out.
fn build(app: &App) -> (Form, Ids) {
    let label = |text: &str| Widget::Label { rect: Rect::default(), text: String::from(text) };
    let field = |max: usize| Widget::Field(TextField::new(Rect::default(), max));
    let mut widgets = Vec::from([label("Search"), field(64), label("Contacts"), Widget::List(List::new(Rect::default())), label("Name"), field(FIELD_MAX), label("Company"), field(FIELD_MAX)]);
    for n in 1..=3 {
        widgets.push(Widget::Label { rect: Rect::default(), text: format!("Phone {n}") });
        widgets.push(field(FIELD_MAX));
    }
    for n in 1..=2 {
        widgets.push(Widget::Label { rect: Rect::default(), text: format!("Email {n}") });
        widgets.push(field(FIELD_MAX));
    }
    for text in ADDRESS_LABELS {
        widgets.push(label(text));
        widgets.push(field(FIELD_MAX));
    }
    widgets.push(label("Birthday"));
    widgets.push(label("Notes"));
    debug_assert_eq!(widgets.len(), NOTES_LABEL + 1);
    let mut form = Form::new(widgets);
    let bounds = app.bounds();
    let toolbar = form.add_before(Control::Toolbar(Toolbar::new(Rect::new(8, 8, bounds.width - 16, Toolbar::height()), &TOOLS)), SEARCH_LABEL);
    let top = 8 + Toolbar::height() as i32 + 8;
    let foot = bounds.height as i32 - StatusBar::height() as i32 - 8;
    let room = Rect::new(8, top, bounds.width - 16, (foot - top) as u32);
    let split = form.add_before(Control::Split(SplitPane::new(room, true, 250, 160)), NAME_LABEL);
    let tabs = form.add_before(Control::Tabs(Tabs::new(Rect::default(), &PAGES)), NAME_LABEL);
    let phone_names: Vec<&str> = Kind::ALL.iter().map(|k| k.name()).collect();
    let email_names: Vec<&str> = Kind::EMAIL.iter().map(|k| k.name()).collect();
    let phone_kinds = PHONES.map(|field| form.add_before(Control::Combo(ComboBox::new(Rect::default(), &phone_names)), field));
    let email_kinds = EMAILS.map(|field| form.add_before(Control::Combo(ComboBox::new(Rect::default(), &email_names)), field));
    let has_birthday = form.add_before(Control::Check(CheckBox::new(Rect::default(), "Has a birthday", false)), NOTES_LABEL);
    let birthday = form.add_before(Control::Date(DatePicker::new(Rect::default(), 2000, 1, 1)), NOTES_LABEL);
    let notes = form.add(Control::Text(TextArea::new(Rect::default())));
    let status = form.add(Control::Status(StatusBar::new(Rect::new(0, (bounds.height - StatusBar::height()) as i32, bounds.width, StatusBar::height()))));
    for index in (NAME_LABEL..=EMAILS[1]).chain(phone_kinds).chain(email_kinds) {
        form.set_page(index, tabs, 0);
    }
    for index in ADDRESS[0] - 1..=ADDRESS[4] {
        form.set_page(index, tabs, 1);
    }
    for index in [BIRTHDAY_LABEL, has_birthday, birthday] {
        form.set_page(index, tabs, 2);
    }
    for index in [NOTES_LABEL, notes] {
        form.set_page(index, tabs, 3);
    }
    form.set_tooltip(SEARCH, "Name, company, email, note or phone digits");
    (form, Ids { toolbar, split, tabs, phone_kinds, email_kinds, has_birthday, birthday, notes, status })
}

/// A widget put at `rect`.
fn place(form: &mut Form, index: usize, rect: Rect) {
    match &mut form.widgets[index] {
        Widget::Label { rect: at, .. } => *at = rect,
        Widget::Field(field) => field.rect = rect,
        Widget::List(list) => list.rect = rect,
        Widget::Button(button) => button.rect = rect,
    }
}

/// A control put at `rect`.
fn place_control(form: &mut Form, index: usize, rect: Rect) {
    match form.control_mut(index) {
        Some(Control::Combo(combo)) => combo.set_rect(rect),
        Some(Control::Tabs(tabs)) => tabs.rect = rect,
        Some(Control::Check(check)) => check.rect = rect,
        Some(Control::Date(date)) => date.rect = rect,
        Some(Control::Text(text)) => text.set_rect(rect),
        _ => {}
    }
}

/// A field's text, or "".
fn text_of(form: &Form, index: usize) -> String {
    form.field(index).map(TextField::text).unwrap_or_default()
}

fn set_text(form: &mut Form, index: usize, text: &str) {
    if let Some(field) = form.field_mut(index) {
        field.set_text(text);
    }
}

fn combo_of(form: &Form, index: usize) -> usize {
    match form.control(index) {
        Some(Control::Combo(combo)) => combo.selected().unwrap_or(0),
        _ => 0,
    }
}

fn set_combo(form: &mut Form, index: usize, item: usize) {
    if let Some(Control::Combo(combo)) = form.control_mut(index) {
        combo.select(item);
    }
}

/// An email's kind as its drop-down's item (`Kind::EMAIL`), and back.
fn email_item(kind: Kind) -> usize {
    Kind::EMAIL.iter().position(|&k| k == kind).unwrap_or(2)
}

/// Today, in UTC, for a new birthday's picker.
fn today() -> (i32, u8, u8) {
    let (date, _, _, _) = gui::clock::civil(taaj::realtime_ns());
    (date.year as i32, date.month as u8, date.day as u8)
}

/// The details with no contact: empty, each drop-down at what an empty
/// row shows (Mobile, Other), the picker at today.
fn blank() -> Shown {
    Shown {
        phones: [0, 1, 2].map(|_| (Kind::Mobile.index(), String::new())),
        emails: [0, 1].map(|_| (email_item(Kind::Other), String::new())),
        date: today(),
        ..Shown::default()
    }
}

/// 16 random bytes: a file's name, a UID.
fn random() -> Option<[u8; 16]> {
    let mut bytes = [0u8; 16];
    taaj::random(&mut bytes).ok().map(|_| bytes)
}

impl Book {
    fn status(&mut self, text: &str) {
        if let Some(Control::Status(bar)) = self.form.control_mut(self.ids.status) {
            bar.set_text(text);
        }
        // Never focused: the screen reader hears it only so.
        self.app.say(text);
    }

    fn path(&self, name: &str) -> String {
        format!("{}/{name}", self.folder)
    }

    fn draw(&mut self) {
        let Book { app, form, dialog, .. } = self;
        match dialog {
            Some(dialog) => app.draw_with(form, |surface, theme, glyphs, format| dialog.draw(surface, theme, glyphs, format)),
            None => app.draw(form),
        }
    }

    /// Everything placed where the split pane leaves room.
    fn lay_out(&mut self) {
        let Some(Control::Split(pane)) = self.form.control(self.ids.split) else { return };
        let (left, right) = (inset(pane.first(), 4), inset(pane.second(), 4));
        let rows = column(left, &[Size::Fixed(20), Size::Fixed(28), Size::Fill(1)], 6);
        place(&mut self.form, SEARCH_LABEL, rows[0]);
        place(&mut self.form, SEARCH, rows[1]);
        place(&mut self.form, LIST_LABEL, Rect::default());
        place(&mut self.form, LIST, rows[2]);
        let tab_height = Tabs::height();
        place_control(&mut self.form, self.ids.tabs, Rect::new(right.x, right.y, right.width, tab_height));
        let page = Rect::new(right.x, right.y + tab_height as i32 + 10, right.width, right.height.saturating_sub(tab_height + 10));
        let row = |n: i32| Rect::new(page.x, page.y + 36 * n, page.width, 28);
        let label = |n: i32| Rect::new(page.x, page.y + 36 * n + 4, 84, 20);
        let rest = |n: i32| Rect::new(page.x + 90, page.y + 36 * n, page.width.saturating_sub(90), 28);
        // Details: name and company, then the phones and emails, each a
        // drop-down of its kind and the field.
        for (n, index) in [NAME, COMPANY].into_iter().enumerate() {
            place(&mut self.form, index - 1, label(n as i32));
            place(&mut self.form, index, rest(n as i32));
        }
        let typed: Vec<(usize, usize)> = PHONES.iter().copied().zip(self.ids.phone_kinds).chain(EMAILS.iter().copied().zip(self.ids.email_kinds)).collect();
        for (n, (index, kind)) in typed.into_iter().enumerate() {
            let at = rest(n as i32 + 2);
            place(&mut self.form, index - 1, label(n as i32 + 2));
            // Wide enough for "Mobile" and its arrow (96 cut it to "Mobil").
            place_control(&mut self.form, kind, Rect::new(at.x, at.y, 112, at.height));
            place(&mut self.form, index, Rect::new(at.x + 118, at.y, at.width.saturating_sub(118), at.height));
        }
        for (n, index) in ADDRESS.into_iter().enumerate() {
            place(&mut self.form, index - 1, label(n as i32));
            place(&mut self.form, index, rest(n as i32));
        }
        place(&mut self.form, BIRTHDAY_LABEL, label(0));
        let check = rest(0);
        place_control(&mut self.form, self.ids.has_birthday, Rect::new(check.x, check.y, check.width.min(220), check.height));
        let (width, height) = DatePicker::size();
        place_control(&mut self.form, self.ids.birthday, Rect::new(check.x, row(1).y, width, height));
        place(&mut self.form, NOTES_LABEL, label(0));
        let notes_top = row(1).y;
        place_control(&mut self.form, self.ids.notes, Rect::new(page.x, notes_top, page.width, (page.y + page.height as i32 - notes_top).max(40) as u32));
    }

    /// The folder read: every `*.vcf`, within the caps.
    fn load(&mut self) {
        let mut names = Vec::new();
        let listed = self.files.list(&self.folder, |name, kind, size| {
            if kind == FileKind::File && name.ends_with(".vcf") {
                names.push((String::from(name), size));
            }
        });
        if let Err(error) = listed {
            // No folder yet: made at the first save.
            log!("no folder read ({}): 0 contacts", error.describe());
            return;
        }
        names.sort();
        let (mut not_read, mut total, mut read_only, mut capped) = (0, 0u64, 0, false);
        for (name, size) in names {
            if size > FILE_MAX as u64 {
                not_read += 1;
                continue;
            }
            if total + size > FOLDER_MAX || self.entries.len() >= CARDS_MAX {
                capped = true;
                break;
            }
            total += size;
            let mut bytes = Vec::new();
            if self.files.read(&self.path(&name), |piece| bytes.extend_from_slice(piece)).is_err() {
                not_read += 1;
                continue;
            }
            let parsed = match vcard::parse(&bytes, FILE_MAX) {
                Ok(parsed) if !parsed.contacts.is_empty() => parsed,
                _ => {
                    not_read += 1;
                    continue;
                }
            };
            // Written only if it is one card, read whole.
            let whole = parsed.contacts.len() == 1 && parsed.refused == 0 && parsed.dropped == 0 && !parsed.cut_short;
            let why = match parsed.contacts.len() {
                1 if whole => None,
                1 => Some("read only: its file holds what this cannot keep"),
                _ => Some("read only: its file holds several contacts"),
            };
            let stamp = Stamp::of(&bytes);
            for (n, mut contact) in parsed.contacts.into_iter().enumerate() {
                if self.entries.len() >= CARDS_MAX {
                    capped = true;
                    break;
                }
                if contact.uid.is_empty() {
                    // The same at every start (from the file's name and
                    // the card's place in it), so that an export made
                    // before imports again as "already here".
                    contact.uid = format!("urn:taaj-contacts:{name}:{n}");
                }
                read_only += usize::from(why.is_some());
                self.entries.push(Entry::new(contact, Some(name.clone()), why, Some(stamp)));
            }
        }
        self.folder_bytes = total;
        log!("read {} contacts ({} read only, {} files not read{})", self.entries.len(), read_only, not_read, if capped { ", the rest past the caps" } else { "" });
        if not_read > 0 || capped {
            let said = format!("{} contacts; {} files not read{}", self.entries.len(), not_read, if capped { " (past the most read)" } else { "" });
            self.load_note = Some(said);
            self.capped = capped;
        }
    }

    /// The list made again: the search's matches, in order, `select`
    /// (an entry) chosen if it is there, else the list's own choice
    /// (`List::set_items`: the first row).
    fn refresh(&mut self, select: Option<usize>) {
        let query = Query::new(&text_of(&self.form, SEARCH));
        let entries = &self.entries;
        let mut rows: Vec<usize> = (0..entries.len()).filter(|&n| query.matches(&entries[n].searched)).collect();
        rows.sort_by(|&a, &b| {
            let (a, b) = (&entries[a], &entries[b]);
            a.key.cmp(&b.key).then_with(|| a.contact.name.cmp(&b.contact.name)).then_with(|| a.contact.uid.cmp(&b.contact.uid))
        });
        let items: Vec<String> = rows
            .iter()
            .map(|&n| {
                let c = &entries[n].contact;
                if c.company().is_empty() {
                    c.name.clone()
                } else {
                    format!("{} - {}", c.name, c.company())
                }
            })
            .collect();
        let chosen = select.and_then(|s| rows.iter().position(|&n| n == s));
        self.rows = rows;
        if let Some(list) = self.form.list_mut(LIST) {
            list.set_items(items);
            if let Some(row) = chosen {
                list.select_row(row);
            }
        }
        let said = if query.is_empty() { format!("{} contacts", self.entries.len()) } else { format!("{} of {} shown", self.rows.len(), self.entries.len()) };
        // The folder's note, if any, over the count, once.
        let said = self.load_note.take().unwrap_or(said);
        self.status(&said);
    }

    /// The entry the list's selected row is.
    fn selected(&self) -> Option<usize> {
        self.form.list(LIST).and_then(List::selected).and_then(|row| self.rows.get(row).copied())
    }

    /// The selected row's contact put in the details.
    fn show_selected(&mut self) {
        match self.selected() {
            Some(entry) => self.show(entry),
            None => self.show_nothing(),
        }
    }

    fn show_nothing(&mut self) {
        self.current = None;
        self.fill(&blank());
    }

    fn show(&mut self, entry: usize) {
        let shown = self.shown_of(entry);
        self.fill(&shown);
        self.current = Some((entry, shown));
    }

    /// What the details show for an entry.
    fn shown_of(&self, entry: usize) -> Shown {
        let c = &self.entries[entry].contact;
        // An empty row's drop-down: Mobile for a phone, Other for an
        // email - what a number or address typed there is saved as.
        let typed = |list: &[Typed], n: usize, item: fn(Kind) -> usize, empty: Kind| list.get(n).map_or((item(empty), String::new()), |t| (item(t.kind), t.value.clone()));
        let address = c.address.clone().unwrap_or_default();
        let date = match c.birthday {
            Some(day) => (day.year.map_or(2000, i32::from), day.month, day.day),
            None => today(),
        };
        Shown {
            name: c.name.clone(),
            company: String::from(c.company()),
            phones: [0, 1, 2].map(|n| typed(&c.phones, n, Kind::index, Kind::Mobile)),
            emails: [0, 1].map(|n| typed(&c.emails, n, email_item, Kind::Other)),
            address: [address.street, address.locality, address.region, address.code, address.country],
            has_birthday: c.birthday.is_some(),
            date,
            note: c.note.clone(),
        }
    }

    /// The details made to show `shown`.
    fn fill(&mut self, shown: &Shown) {
        let form = &mut self.form;
        set_text(form, NAME, &shown.name);
        set_text(form, COMPANY, &shown.company);
        for (n, (kind, value)) in shown.phones.iter().enumerate() {
            set_combo(form, self.ids.phone_kinds[n], *kind);
            set_text(form, PHONES[n], value);
        }
        for (n, (kind, value)) in shown.emails.iter().enumerate() {
            set_combo(form, self.ids.email_kinds[n], *kind);
            set_text(form, EMAILS[n], value);
        }
        for (n, value) in shown.address.iter().enumerate() {
            set_text(form, ADDRESS[n], value);
        }
        if let Some(Control::Check(check)) = form.control_mut(self.ids.has_birthday) {
            check.set_checked(shown.has_birthday);
        }
        if let Some(Control::Date(date)) = form.control_mut(self.ids.birthday) {
            let (year, month, day) = if shown.date == (0, 0, 0) { today() } else { shown.date };
            date.set_date(year, i32::from(month), i32::from(day));
        }
        if let Some(Control::Text(text)) = form.control_mut(self.ids.notes) {
            text.set_text(&shown.note);
        }
    }

    /// What the details show now.
    fn gather(&self) -> Shown {
        let form = &self.form;
        Shown {
            name: text_of(form, NAME),
            company: text_of(form, COMPANY),
            phones: [0, 1, 2].map(|n| (combo_of(form, self.ids.phone_kinds[n]), text_of(form, PHONES[n]))),
            emails: [0, 1].map(|n| (combo_of(form, self.ids.email_kinds[n]), text_of(form, EMAILS[n]))),
            address: ADDRESS.map(|index| text_of(form, index)),
            has_birthday: matches!(form.control(self.ids.has_birthday), Some(Control::Check(check)) if check.is_checked()),
            date: match form.control(self.ids.birthday) {
                Some(Control::Date(date)) => date.date(),
                _ => (2000, 1, 1),
            },
            note: match form.control(self.ids.notes) {
                Some(Control::Text(text)) => text.text(),
                _ => String::new(),
            },
        }
    }

    /// The contact as edited: each field the user changed (`now` against
    /// `was`) put in, the rest kept as read.
    fn edited(original: &Contact, was: &Shown, now: &Shown) -> Contact {
        let mut c = original.clone();
        if now.name != was.name {
            c.name = clean_line(&now.name, FIELD_MAX);
        }
        if now.company != was.company {
            c.set_company(&clean_line(&now.company, FIELD_MAX));
        }
        c.phones = typed_rows(&original.phones, &was.phones, &now.phones, Kind::at);
        c.emails = typed_rows(&original.emails, &was.emails, &now.emails, |item| Kind::EMAIL.get(item).copied().unwrap_or(Kind::Other));
        if now.address != was.address {
            let mut address = original.address.clone().unwrap_or_default();
            // Only the parts changed cleaned: a street's line break, as
            // read, stays when the city is edited.
            let mut parts = [address.street, address.locality, address.region, address.code, address.country];
            for (n, part) in parts.iter_mut().enumerate() {
                if now.address[n] != was.address[n] {
                    *part = if n == 0 { clean_text(&now.address[n], FIELD_MAX) } else { clean_line(&now.address[n], FIELD_MAX) };
                }
            }
            [address.street, address.locality, address.region, address.code, address.country] = parts;
            c.address = if address.is_empty() && original.address_extra == vcard::Extra::default() { None } else { Some(address) };
        }
        if (now.has_birthday, now.date) != (was.has_birthday, was.date) {
            c.birthday = match now.has_birthday {
                // The picker untouched: the birthday as read (it may have
                // no year).
                true if was.has_birthday && now.date == was.date => original.birthday,
                // A birthday read without a year shows the picker's 2000;
                // a day or month changed there keeps it without one.
                true if original.birthday.is_some_and(|b| b.year.is_none()) && now.date.0 == was.date.0 => Birthday::new(None, now.date.1, now.date.2),
                true => Birthday::new(u16::try_from(now.date.0).ok(), now.date.1, now.date.2),
                false => None,
            };
        }
        if now.note != was.note {
            c.note = clean_text(&now.note, NOTE_MAX);
        }
        c
    }

    /// The contact shown saved, if it changed: Ok(true) if written.
    /// A fresh contact left empty is dropped.
    fn commit(&mut self) -> Result<bool, String> {
        if self.current.is_none() {
            // Typed with no contact shown (an empty book, an empty
            // search): a new contact, as if New had been pressed first.
            if self.gather() == blank() {
                return Ok(false);
            }
            if self.entries.len() >= CARDS_MAX || self.capped {
                // Undone rather than refused: nothing that cannot leave.
                self.fill(&blank());
                self.status("the folder holds the most it may: not kept");
                return Ok(false);
            }
            let uid = random().map(vcard::uuid).ok_or_else(|| String::from("not saved: no random numbers"))?;
            self.entries.push(Entry::new(Contact { uid, ..Contact::default() }, None, None, None));
            self.fresh = true;
            self.current = Some((self.entries.len() - 1, blank()));
        }
        let Some((entry, was)) = self.current.clone() else { return Ok(false) };
        let now = self.gather();
        let original = &self.entries[entry].contact;
        let edited = Book::edited(original, &was, &now);
        if edited == *original {
            if self.fresh {
                self.drop_fresh(entry);
            }
            return Ok(false);
        }
        if let Some(why) = self.entries[entry].read_only {
            // Never a trap: the change is undone, and said.
            self.show(entry);
            let said = format!("{why} - the change was not kept");
            self.status(&said);
            self.undone = Some(said);
            log!("a read-only contact's change not kept");
            return Ok(false);
        }
        let mut edited = edited;
        if edited.name.is_empty() {
            // A name from what it has, as a card read without one gets.
            edited.name = [String::from(edited.company()), edited.emails.first().map(|e| e.value.clone()).unwrap_or_default(), edited.phones.first().map(|p| p.value.clone()).unwrap_or_default()].into_iter().find(|n| !n.is_empty()).ok_or_else(|| String::from("not saved: a contact needs a name"))?;
        }
        self.save(entry, edited, true)?;
        self.fresh = false;
        let c = &self.entries[entry].contact;
        log!("saved a contact: {} phones, {} emails; {} in all", c.phones.len(), c.emails.len(), self.entries.len());
        // Shown again from what was saved: the rows line up with its
        // phones and emails once more (a row emptied moved the rest up),
        // so the next compare starts from it. Filled only if that differs
        // from what is there: filling puts each caret at its end.
        let shown = self.shown_of(entry);
        if shown != now {
            self.fill(&shown);
        }
        self.current = Some((entry, shown));
        Ok(true)
    }

    /// A fresh contact, never saved, taken out (it was the last entry).
    fn drop_fresh(&mut self, entry: usize) {
        self.fresh = false;
        self.current = None;
        if entry + 1 == self.entries.len() && self.entries[entry].file.is_none() {
            self.entries.pop();
        }
    }

    /// `contact` written to its entry's file (a new one, if it has none):
    /// to NAME.new, synced, renamed over NAME, the folder synced - after
    /// checking the file is still what was read.
    fn save(&mut self, entry: usize, contact: Contact, sync_folder: bool) -> Result<(), String> {
        let bytes = vcard::write(&contact).into_bytes();
        if bytes.len() > FILE_MAX {
            return Err(String::from("not saved: the contact is larger than the most"));
        }
        let before = self.entries[entry].stamp.map_or(0, |s| s.length as u64);
        let after = self.folder_bytes.saturating_sub(before) + bytes.len() as u64;
        if after > FOLDER_MAX {
            // The next start reads only FOLDER_MAX: refused, not lost.
            return Err(String::from("not saved: the folder holds the most it may"));
        }
        let said = |error: FileError| format!("not saved: {}", error.describe());
        let name = match &self.entries[entry].file {
            Some(name) => {
                self.check_unchanged(entry, name)?;
                name.clone()
            }
            None => {
                if self.capped {
                    return Err(String::from("not saved: the folder holds more than is read"));
                }
                // The folder, made at the first save (there already: fine).
                let _ = self.files.make_directory(&self.folder);
                let name = random().map(vcard::file_name).ok_or_else(|| String::from("not saved: no random numbers"))?;
                if self.files.stat(&self.path(&name)).is_ok() {
                    return Err(String::from("not saved: a file of its name is there; save again"));
                }
                name
            }
        };
        let (path, new) = (self.path(&name), format!("{}/{name}.new", self.folder));
        self.files.write(&new, &bytes).map_err(said)?;
        self.files.sync(&new).map_err(said)?;
        self.files.rename(&new, &path).map_err(said)?;
        // The rename's commit on the disk (a crash now keeps the new file).
        if sync_folder {
            self.sync_folder();
        }
        self.folder_bytes = after;
        let read_only = self.entries[entry].read_only;
        self.entries[entry] = Entry::new(contact, Some(name), read_only, Some(Stamp::of(&bytes)));
        Ok(())
    }

    /// The folder synced; a failure is said with the next "Saved".
    fn sync_folder(&mut self) {
        if let Err(error) = self.files.sync(&self.folder) {
            log!("the folder not synced: {}", error.describe());
            self.unsynced = true;
        }
    }

    /// Err if the entry's file changed since it was read or written.
    fn check_unchanged(&self, entry: usize, name: &str) -> Result<(), String> {
        let mut bytes = Vec::new();
        let read = self.files.read(&self.path(name), |piece| {
            if bytes.len() <= FILE_MAX {
                bytes.extend_from_slice(piece);
            }
        });
        if read.is_err() || Some(Stamp::of(&bytes)) != self.entries[entry].stamp {
            return Err(String::from("changed elsewhere - close and open again"));
        }
        Ok(())
    }

    /// Leaving the contact shown: saved first. False, and the status bar
    /// says why, if it could not be - the window stays where it is.
    fn leave(&mut self) -> bool {
        self.undone = None;
        match self.commit() {
            Ok(saved) => {
                if saved {
                    let selected = self.current.as_ref().map(|(entry, _)| *entry);
                    self.refresh(selected);
                    let said = if core::mem::take(&mut self.unsynced) { "Saved, but not yet on the disk" } else { "Saved" };
                    self.status(said);
                }
                true
            }
            Err(why) => {
                log!("not saved: {}", if why.contains("elsewhere") { "changed elsewhere" } else { "refused" });
                self.status(&why);
                self.refusal = why;
                false
            }
        }
    }

    fn new_contact(&mut self) {
        if !self.leave() {
            return;
        }
        if self.entries.len() >= CARDS_MAX {
            self.status("the most contacts are here: no new contact");
            return;
        }
        if self.capped {
            // Its save would be refused (save()): no contact that cannot leave.
            self.status("the folder holds more than is read: no new contact");
            return;
        }
        let Some(bytes) = random() else {
            self.status("no random numbers: no new contact");
            return;
        };
        let contact = Contact { uid: vcard::uuid(bytes), ..Contact::default() };
        self.entries.push(Entry::new(contact, None, None, None));
        self.fresh = true;
        let entry = self.entries.len() - 1;
        self.show(entry);
        if let Some(Control::Tabs(tabs)) = self.form.control_mut(self.ids.tabs) {
            tabs.select(0);
        }
        self.form.set_focus(NAME);
        log!("new contact");
        self.status("New contact: type its name");
    }

    fn ask_delete(&mut self) {
        let Some((entry, _)) = self.current.clone() else { return };
        if self.fresh {
            // Not saved yet: nothing to ask.
            self.drop_fresh(entry);
            self.refresh(None);
            self.show_selected();
            return;
        }
        if let Some(why) = self.entries[entry].read_only {
            self.status(why);
            return;
        }
        let question = format!("Delete {}?", self.entries[entry].contact.name);
        let mut dialog = Dialog::new(self.app.bounds(), 420, &question, &["Delete", "Keep"]);
        // Keep has the focus: Enter alone deletes nothing.
        let keep = dialog.form.widgets.len() - 1;
        dialog.form.set_focus(keep);
        let spoken = dialog.spoken();
        self.dialog = Some(dialog);
        self.app.say(&spoken);
        log!("asked: delete a contact?");
    }

    fn answer(&mut self, choice: usize) {
        self.dialog = None;
        let Some((entry, _)) = self.current.clone() else { return };
        if choice != 0 {
            log!("kept the contact");
            self.status("Kept");
            return;
        }
        let Some(name) = self.entries[entry].file.clone() else { return };
        if let Err(why) = self.check_unchanged(entry, &name) {
            self.status(&why);
            return;
        }
        if let Err(error) = self.files.remove(&self.path(&name)) {
            self.status(&format!("not deleted: {}", error.describe()));
            return;
        }
        self.sync_folder();
        // A read-only contact is never deleted, so the file was its alone.
        let length = self.entries[entry].stamp.map_or(0, |s| s.length as u64);
        self.folder_bytes = self.folder_bytes.saturating_sub(length);
        self.entries.remove(entry);
        self.current = None;
        log!("deleted a contact: {} in all", self.entries.len());
        self.refresh(None);
        self.show_selected();
        let disk = if core::mem::take(&mut self.unsynced) { ", but not yet on the disk" } else { "" };
        self.status(&format!("Deleted{disk}; {} contacts", self.entries.len()));
    }

    fn ask(&mut self, what: Asked) {
        if self.asked.is_some() {
            self.status("the file chooser is open already");
            return;
        }
        if !self.leave() {
            return;
        }
        let asked = match what {
            Asked::Import => self.app.choose_open_of("Import contacts", "vcf"),
            Asked::Export => self.app.choose_save_of("Export contacts", "contacts.vcf", "vcf"),
        };
        if asked {
            self.asked = Some(what);
            log!("asked the chooser for a file to {}", if what == Asked::Import { "import" } else { "export" });
        } else {
            self.status("the file chooser is not there");
        }
    }

    fn chosen(&mut self, status: Status, file: Option<File>) {
        let Some(what) = self.asked.take() else {
            drop(file);
            return;
        };
        let file = match (status, file) {
            (Status::Picked, Some(file)) => file,
            (status, _) => {
                log!("the chooser: {}", taaj::chosen::said(status));
                if status != Status::Cancelled {
                    self.status("no file");
                }
                return;
            }
        };
        match what {
            Asked::Export => self.export(file),
            Asked::Import => self.import(file),
        }
    }

    fn export(&mut self, file: File) {
        // What was typed while the chooser was open is saved first, so
        // that the export has it.
        if !self.leave() {
            drop(file);
            self.app.saved(false);
            self.status(&format!("not exported: {}", self.refusal));
            log!("not exported: the contact shown could not be saved");
            return;
        }
        let mut all: Vec<&Entry> = self.entries.iter().filter(|e| e.file.is_some()).collect();
        all.sort_by(|a, b| a.key.cmp(&b.key).then_with(|| a.contact.name.cmp(&b.contact.name)));
        let contacts: Vec<Contact> = all.iter().map(|e| e.contact.clone()).collect();
        let text = vcard::write_all(&contacts);
        let written = file.write_at(0, text.as_bytes());
        drop(file);
        // Only now does the chooser put it in place (or take it away).
        self.app.saved(written.is_ok());
        match written {
            Ok(_) => {
                log!("exported {} contacts, {} bytes", contacts.len(), text.len());
                let said = if text.len() > IMPORT_MAX { format!("Exported {} contacts (too large to import again here)", contacts.len()) } else { format!("Exported {} contacts", contacts.len()) };
                self.status(&said);
            }
            Err(error) => {
                log!("not exported: {}", error.describe());
                self.status(&format!("not exported: {}", error.describe()));
            }
        }
    }

    fn import(&mut self, file: File) {
        // The window stayed usable while the chooser was open: what was
        // typed since is saved first - or nothing is imported.
        if !self.leave() {
            drop(file);
            self.status(&format!("not imported: {}", self.refusal));
            log!("not imported: the contact shown could not be saved");
            return;
        }
        let bytes = match taaj::chosen::read_whole(&file, IMPORT_MAX as u64) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.status(&format!("not imported: {}", error.describe()));
                return;
            }
        };
        drop(file);
        let parsed = match vcard::parse(&bytes, IMPORT_MAX) {
            Ok(parsed) => parsed,
            Err(why) => {
                log!("not imported: {why}");
                self.status(&format!("not imported: {why}"));
                return;
            }
        };
        let mut uids: BTreeSet<String> = self.entries.iter().map(|e| e.contact.uid.clone()).collect();
        let (mut imported, mut already, mut refused, mut failed, mut stopped) = (0, 0, parsed.refused, None, false);
        let mut last = None;
        for mut contact in parsed.contacts {
            if self.entries.len() >= CARDS_MAX {
                stopped = true;
                break;
            }
            if contact.uid.is_empty() {
                let Some(bytes) = random() else {
                    failed = Some(String::from("no random numbers"));
                    break;
                };
                contact.uid = vcard::uuid(bytes);
            }
            if !uids.insert(contact.uid.clone()) {
                already += 1;
                continue;
            }
            self.entries.push(Entry::new(Contact::default(), None, None, None));
            let entry = self.entries.len() - 1;
            // One folder sync at the end, not one a card.
            match self.save(entry, contact, false) {
                Ok(()) => {
                    imported += 1;
                    last = Some(entry);
                }
                Err(why) => {
                    self.entries.pop();
                    if why.contains("larger") {
                        refused += 1;
                    } else if why.contains("the most it may") {
                        stopped = true;
                        break;
                    } else {
                        failed = Some(why);
                        break;
                    }
                }
            }
        }
        if imported > 0 {
            self.sync_folder();
        }
        log!("imported {} contacts ({} refused, {} already here, {} properties dropped{}); {} in all", imported, refused, already, parsed.dropped, if stopped || parsed.cut_short { ", stopped at the most" } else { "" }, self.entries.len());
        if let Some(refusal) = &parsed.first_refusal {
            log!("the first refused: line {}: {}", refusal.line, refusal.why);
        }
        self.refresh(last);
        self.show_selected();
        let mut said = format!("Imported {imported}");
        for (count, words) in [(refused, "refused"), (already, "already here")] {
            if count > 0 {
                let _ = write!(said, ", {count} {words}");
            }
        }
        if let Some(refusal) = &parsed.first_refusal {
            let _ = write!(said, " (the first at line {}: {})", refusal.line, refusal.why);
        }
        if stopped || parsed.cut_short {
            let _ = write!(said, "; stopped at the most");
        }
        if let Some(why) = failed {
            let _ = write!(said, "; stopped: {why}");
        }
        if core::mem::take(&mut self.unsynced) {
            let _ = write!(said, "; not yet on the disk");
        }
        self.status(&said);
    }

    /// Ends the program (after a save; a second close after a failed one
    /// closes without it).
    fn close(&mut self) -> bool {
        if self.leave() || self.close_armed {
            log!("closed");
            return true;
        }
        self.close_armed = true;
        self.status("Not saved - close again to close without saving");
        false
    }

    /// A Ctrl key of the program's own: whether it was.
    fn shortcut(&mut self, letter: u8) -> Option<bool> {
        match letter {
            b'n' => self.new_contact(),
            b'd' => self.ask_delete(),
            b'o' => self.ask(Asked::Import),
            b'e' => self.ask(Asked::Export),
            b'f' => self.form.set_focus(SEARCH),
            // leave() says "Saved" only when something was written.
            b's' => {
                self.leave();
            }
            b'q' => return Some(self.close()),
            _ => return None,
        }
        Some(false)
    }

    /// The list's choice moved: the contact left saved, the chosen shown.
    /// False if the one shown could not be left.
    fn chose(&mut self) -> bool {
        let chosen = self.selected();
        if self.current.as_ref().map(|(entry, _)| *entry) == chosen && chosen.is_some() {
            return true;
        }
        if !self.leave() {
            // Stay on the one that could not be saved.
            let current = self.current.as_ref().map(|(entry, _)| *entry);
            if let Some(row) = current.and_then(|e| self.rows.iter().position(|&n| n == e)) {
                if let Some(list) = self.form.list_mut(LIST) {
                    list.select_row(row);
                }
            }
            return false;
        }
        // Saving may have moved the rows: choose again by entry.
        let chosen = chosen.filter(|&entry| entry < self.entries.len());
        self.refresh(chosen);
        self.show_selected();
        if let Some(said) = self.undone.take() {
            self.status(&said);
        }
        true
    }

    fn run(&mut self) -> i64 {
        loop {
            let event = self.app.next();
            // The chooser's answer, whatever is open: never dropped (its
            // file handle, and an export's `saved`, are owed). A delete
            // question open is put away first - the answer may change
            // the contact it asks about.
            let event = match event {
                AppEvent::Chosen { status, file, .. } => {
                    if self.dialog.take().is_some() {
                        log!("kept the contact");
                    }
                    self.chosen(status, file);
                    self.draw();
                    continue;
                }
                AppEvent::Gone => {
                    // The window went; the files did not: saved if it can be.
                    let _ = self.commit();
                    return 2;
                }
                other => other,
            };
            if let Some(dialog) = self.dialog.as_mut() {
                let choice = match event {
                    AppEvent::Key(key) => dialog.key(key, self.app.shift),
                    AppEvent::Escape => Some(dialog.cancel()),
                    AppEvent::Pointer { x, y, buttons } => dialog.pointer(x, y, buttons),
                    _ => None,
                };
                if let Some(choice) = choice {
                    self.answer(choice);
                } else if let Some(dialog) = &self.dialog {
                    let spoken = dialog.spoken();
                    self.app.say(&spoken);
                }
                self.draw();
                continue;
            }
            // Only a second close in a row closes without saving.
            // (Pointer moves and the like do not count: only keys and
            // clicks reset it.)
            let closing = matches!(event, AppEvent::Close | AppEvent::Escape | AppEvent::Key(Key::Control(b'q')));
            let resets = matches!(event, AppEvent::Key(_)) || matches!(event, AppEvent::Pointer { buttons, .. } if buttons != 0);
            let outcome = match event {
                AppEvent::Close => {
                    if self.close() {
                        return 0;
                    }
                    FormEvent::Redraw
                }
                AppEvent::Escape => match self.form.escape() {
                    // Escape closed an open list: not the window.
                    FormEvent::Nothing => {
                        if self.close() {
                            return 0;
                        }
                        FormEvent::Redraw
                    }
                    other => other,
                },
                AppEvent::Key(Key::Control(letter)) if letter != b'a' => match self.shortcut(letter) {
                    Some(true) => return 0,
                    Some(false) => FormEvent::Redraw,
                    None => self.app.handle(&mut self.form, &event),
                },
                AppEvent::Key(Key::Delete) if self.form.focus() == Some(LIST) => {
                    // The row lit is the one asked about: shown first if
                    // the details show another (a search hid it).
                    let lit = self.selected();
                    if lit.is_some() && lit != self.current.as_ref().map(|(entry, _)| *entry) && !self.chose() {
                        self.draw();
                        continue;
                    }
                    self.ask_delete();
                    FormEvent::Redraw
                }
                ref event => self.app.handle(&mut self.form, event),
            };
            if !closing && resets {
                self.close_armed = false;
            }
            match outcome {
                FormEvent::Activated(index, tool) if index == self.ids.toolbar => match tool {
                    NEW => self.new_contact(),
                    DELETE => self.ask_delete(),
                    IMPORT => self.ask(Asked::Import),
                    EXPORT => self.ask(Asked::Export),
                    _ => {}
                },
                FormEvent::Changed(SEARCH) => {
                    let current = self.current.as_ref().map(|(entry, _)| *entry);
                    self.refresh(current);
                    log!("search: {} of {} shown", self.rows.len(), self.entries.len());
                }
                // Enter in the search: its first match, at its name.
                FormEvent::Submitted(SEARCH) => {
                    if !self.rows.is_empty() {
                        if let Some(list) = self.form.list_mut(LIST) {
                            list.select_row(0);
                        }
                        if !self.chose() {
                            self.draw();
                            continue;
                        }
                        if let Some(Control::Tabs(tabs)) = self.form.control_mut(self.ids.tabs) {
                            tabs.select(0);
                        }
                        self.form.set_focus(NAME);
                        log!("chose the search's first");
                    }
                }
                FormEvent::Selected(LIST, _) | FormEvent::Activated(LIST, _) => {
                    self.chose();
                }
                FormEvent::Changed(index) if index == self.ids.split => self.lay_out(),
                _ => {}
            }
            self.draw();
            self.app.read(&self.form);
        }
    }
}

/// Phones or emails as edited: each row the user changed put in (empty:
/// taken out), keeping what came with it; the rows past those shown
/// kept as they are.
fn typed_rows(original: &[Typed], was: &[(usize, String)], now: &[(usize, String)], kind_of: impl Fn(usize) -> Kind) -> Vec<Typed> {
    let mut out = Vec::new();
    for (n, (before, after)) in was.iter().zip(now).enumerate() {
        let kept = original.get(n);
        if before == after {
            if let Some(typed) = kept {
                out.push(typed.clone());
            }
            continue;
        }
        let value = clean_line(&after.1, FIELD_MAX);
        if value.is_empty() {
            continue;
        }
        let extra = kept.map(|t| t.extra.clone()).unwrap_or_default();
        out.push(Typed { kind: kind_of(after.0), value, extra });
    }
    out.extend(original.iter().skip(was.len()).cloned());
    out
}

// `Address` is named in the design; the window edits five of its parts.
const _: fn(&Address) -> [&str; 7] = Address::parts;
