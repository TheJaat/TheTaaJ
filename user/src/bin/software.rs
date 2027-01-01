//! software - finding, installing, updating and removing programs, in a
//! window (K236, appstore-1; docs/design/software-window.md). "Software"
//! in the menu.
//!
//! What it shows is `pkg::catalog`'s, made of what is on the disk: the
//! kept index and the repository's `details` (both checked here against
//! the system's keys, `details` against the index's own key), and the
//! packages in use (each checked here, when its page opens, as the
//! packages service checks it). Offline, everything installed is still
//! listed.
//!
//! It holds no right to change anything: it reads the disk (`uses files
//! from files.look`), and asks softwared on "software.admin"
//! (idl/software.idl) for every change - a name only an administrator's
//! session has. Without it the window says so and offers no change.
//! Every request names what the window showed - the index's SHA-256,
//! every package to fetch at its version, the versions an update
//! replaces, the set an update kept - and softwared checks all of it
//! again.
//!
//! The keyboard does everything:
//!
//!   Tab, Shift+Tab     the next, the previous of the buttons, the
//!                      search field and the list
//!   Up, Down, Page     the list's rows
//!   Enter              opens a category or a program; presses a button
//!   Escape             back one view; at the first, closes
//!   Ctrl+R             Refresh: the repository's list taken again
//!   typing             in the search field: the programs found
//!
//! The screen reader hears what has the focus, a page's permission lines
//! when it opens, and a change's start, progress (each quarter) and end.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use gfx::Rect;
use gui::text::Key;
use gui::toolkit::{text_height, Button};
use gui::widgets::{column, inset, row, Dialog, Form, FormEvent, List, Size, TextField, Widget, CELL_WIDTH, SCROLL_BAR};
use pkg::active::{self, Active};
use pkg::catalog::{self, Catalog, Checked, Descriptions, Installed, Kept, Line};
use pkg::details;
use pkg::{grants, record, repo, switch, Version};
use protocols::software as proto;
use taaj::app::{App, AppEvent, Next};
use taaj::files::Files;
use taaj::{eprintln, Buffer, Handle};

#[path = "common/packagefile.rs"]
mod packagefile;

taaj::program!(main);

macro_rules! log {
    ($($arg:tt)*) => {{
        let mut line = Buffer::<1400>::new();
        let _ = write!(line, "[software] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
    }};
}

const WIDTH: u32 = 720;
const HEIGHT: u32 = 520;

/// The first row's widgets: the views, Refresh, the search field.
const BROWSE: usize = 0;
const UPDATES: usize = 1;
const INSTALLED: usize = 2;
const REFRESH: usize = 3;
const FIELD: usize = 4;
const LIST: usize = 5;
const STATUS: usize = 6;
/// The view's own buttons come after the status line.
const ACTIONS: usize = 7;

const ONLY_ADMIN: &str = "Only an administrator can install, update or remove programs";

/// What the list shows.
#[derive(Clone, Debug, PartialEq, Eq)]
enum View {
    Browse,
    Category(&'static str),
    Found,
    Page(String),
    Updates,
    Installed,
}

/// What a button of a view does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Install,
    Remove,
    Update,
    UpdateAll,
    Keep,
    GoBack,
    Back,
}

impl Action {
    fn label(self) -> &'static [u8] {
        match self {
            Action::Install => b"Install",
            Action::Remove => b"Remove",
            Action::Update => b"Update",
            Action::UpdateAll => b"Update all",
            Action::Keep => b"Keep this update",
            Action::GoBack => b"Go back",
            Action::Back => b"Back",
        }
    }
}

/// A request asked for, once confirmed if it must be.
#[derive(Clone, Debug)]
enum Request {
    Refresh,
    Install { names: String },
    Remove { names: String },
    Update { from: String, names: String },
    Keep { set: String },
    GoBack { set: String },
}

impl Request {
    fn what(&self) -> &'static str {
        match self {
            Request::Refresh => "Refreshing the list of programs",
            Request::Install { .. } => "Installing",
            Request::Remove { .. } => "Removing",
            Request::Update { .. } => "Updating",
            Request::Keep { .. } => "Keeping the update",
            Request::GoBack { .. } => "Going back",
        }
    }
}

/// A change sent, its answers awaited.
struct Asked {
    answers: Handle,
    what: &'static str,
    /// The step whose quarters are said (a package's download), and the
    /// last quarter said of it.
    step: String,
    quarter: u64,
    /// The wait for another change said once.
    waiting: bool,
    /// The tick of softwared's last word (or of the request): the wait
    /// ends catalog::QUIET_SECONDS after it, never sooner.
    heard: u64,
}

struct Software {
    app: App,
    form: Form,
    files: Files,
    /// "software.admin": an administrator's session's alone.
    admin: Option<Handle>,
    catalog: Catalog,
    /// The SHA-256 of `active.previous`, when an update's set is kept.
    set: Option<[u8; 32]>,
    /// The SHA-256 of the details the pages were made of: a change is
    /// held to these words, not newer ones.
    described: Option<[u8; 32]>,
    view: View,
    back: Vec<View>,
    /// What each row of the list is: a category, a program, or nothing.
    rows: Vec<Row>,
    actions: Vec<Action>,
    status: String,
    dialog: Option<(Dialog, Request)>,
    asked: Option<Asked>,
}

#[derive(Clone, Debug)]
enum Row {
    Category(&'static str),
    Program(String),
    Line,
}

fn hex(bytes: &[u8]) -> String {
    grants::hex(bytes)
}

fn now() -> u64 {
    taaj::realtime_ns() / 1_000_000_000
}

/// A file of the disk, whole, if at most `max` bytes.
fn read(files: &Files, path: &str, max: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut too_big = false;
    files
        .read(path, |piece| {
            if bytes.len() + piece.len() > max {
                too_big = true;
            } else {
                bytes.extend_from_slice(piece);
            }
        })
        .ok()?;
    (!too_big).then_some(bytes)
}

/// "NAME X.Y.Z NAME X.Y.Z": a request's names.
fn pairs<'a>(each: impl IntoIterator<Item = (&'a str, Version)>) -> String {
    let words: Vec<String> = each.into_iter().map(|(name, version)| alloc::format!("{name} {version}")).collect();
    words.join(" ")
}

/// What is on the disk, read and checked: the catalogue.
fn load(files: &Files, admin: bool) -> (Catalog, Option<[u8; 32]>, Option<[u8; 32]>, Option<String>) {
    let trust = packagefile::trusted(files, "/");
    let mut trouble = None;
    let kept = read(files, &alloc::format!("/{}", repo::KEPT), repo::INDEX_MAX).and_then(|bytes| match repo::open_signed::<crypto::Chosen>(&bytes, &trust.keys, trust.policy) {
        Ok((index, signer)) => {
            let (release, _) = taaj::signed::release_trusted(files, "/");
            let expired = index.expires <= now();
            Some((Kept { index, digest: crypto::sha2::sha256(&bytes), signer: signer.id::<crypto::Chosen>(), release: release.contains(&signer), expired }, signer))
        }
        Err(why) => {
            trouble = Some(alloc::format!("The list of programs kept is not taken: {why}"));
            None
        }
    });
    let details_bytes = read(files, &alloc::format!("/{}", details::KEPT), details::DETAILS_MAX);
    let described = details_bytes.as_ref().map(|bytes| crypto::sha2::sha256(bytes));
    let details = match (&kept, details_bytes) {
        (_, None) => Descriptions::None,
        (None, Some(_)) => Descriptions::None,
        (Some((kept, signer)), Some(bytes)) => match details::of::<crypto::Chosen>(&bytes, &trust.keys, trust.policy, &kept.index, &kept.digest, signer) {
            Ok(read) => Descriptions::Good(read),
            Err(details::Refusal::NotThisIndex) => Descriptions::Refused(String::from("the descriptions are of an older list")),
            Err(why) => Descriptions::Refused(alloc::format!("{why}")),
        },
    };
    let list = read(files, &alloc::format!("/{}", active::LIST), 1024 * 1024).and_then(|bytes| Active::parse(core::str::from_utf8(&bytes).ok()?).ok()).unwrap_or_default();
    let installed = list
        .packages
        .iter()
        .map(|(name, version)| {
            let path = alloc::format!("/{}", active::file(name, *version));
            let mut front = Vec::new();
            let _ = files.read_from(&path, 0, |bytes| front.extend_from_slice(bytes));
            let summary = pkg::peek_header(&front).map(|header| header.summary).unwrap_or_default();
            Installed { name: name.clone(), version: *version, summary, checked: None }
        })
        .collect();
    let set = read(files, &alloc::format!("/{}", switch::PREVIOUS), 1024 * 1024).map(|bytes| crypto::sha2::sha256(&bytes));
    let catalog = Catalog { kept: kept.map(|(kept, _)| kept), details, installed, set_kept: set.is_some(), admin };
    (catalog, set, described, trouble)
}

/// An installed package's file checked, as the packages service checks
/// it: the names its manifest gives and what its files carry - or why
/// it does not check against the system's keys.
fn check(files: &Files, name: &str, version: Version) -> Checked {
    let trust = packagefile::trusted(files, "/");
    let path = alloc::format!("/{}", active::file(name, version));
    let opened = files.open(&path, taaj::files::open::READ).map_err(|error| String::from(error.describe()));
    let checked = opened.and_then(|file| {
        let size = file.size().map_err(|error| String::from(error.describe()))?;
        packagefile::check(&file, size, &trust)
    });
    match checked {
        Ok(package) => {
            let (uses, refused) = match servicefile::manifest(&package.manifest) {
                Ok(uses) => grants::given(&uses),
                Err(_) => (Vec::new(), true),
            };
            let carries = details::carries(package.files.iter().map(|file| file.path.as_str()));
            Checked::System { signer: package.signer.id::<crypto::Chosen>(), uses, refused, carries }
        }
        Err(why) => Checked::Not(why),
    }
}

impl Software {
    fn reload(&mut self) {
        let (catalog, set, described, trouble) = load(&self.files, self.admin.is_some());
        self.catalog = catalog;
        self.set = set;
        self.described = described;
        // What an update gains is known only of packages checked.
        let updatable: Vec<(String, Version)> = self.catalog.updates().into_iter().map(|u| (u.name, u.from)).collect();
        for (name, version) in updatable {
            self.check_installed(&name, version);
        }
        if let Some(trouble) = trouble {
            self.status = trouble;
        }
        log!("{} programs, {} installed, {} updates; {}", self.catalog.programs().len(), self.catalog.installed.len(), self.catalog.updates().len(), self.catalog.state());
    }

    fn check_installed(&mut self, name: &str, version: Version) {
        if self.catalog.installed.iter().any(|i| i.name == name && i.checked.is_none()) {
            let checked = check(&self.files, name, version);
            if let Some(i) = self.catalog.installed.iter_mut().find(|i| i.name == name) {
                i.checked = Some(checked);
            }
        }
    }

    fn query(&self) -> String {
        self.form.field(FIELD).map(TextField::text).unwrap_or_default()
    }

    /// How many characters a row of the list holds (a scroll bar's room
    /// kept).
    fn cells(&self) -> usize {
        // At least room for the deepest indent and a word's start: `wrap`
        // is never asked for rows narrower than that (code review round 3).
        self.form.list(LIST).map_or(40, |list| (list.rect.width.saturating_sub(SCROLL_BAR + 12) / CELL_WIDTH) as usize).max(16)
    }

    /// The list's rows and the view's buttons, for the view now.
    fn fill(&mut self) {
        let mut items: Vec<String> = Vec::new();
        self.rows.clear();
        let mut actions = Vec::new();
        match self.view.clone() {
            View::Browse => {
                for (word, title, n) in self.catalog.categories() {
                    items.push(alloc::format!("{title} ({n})"));
                    self.rows.push(Row::Category(word));
                }
                if items.is_empty() {
                    items.push(String::from("No programs known: Refresh (Ctrl+R) takes the repository's list"));
                    self.rows.push(Row::Line);
                }
            }
            View::Category(word) => {
                for p in self.catalog.in_category(word) {
                    items.push(Catalog::row(&p));
                    self.rows.push(Row::Program(String::from(p.name)));
                }
                actions.push(Action::Back);
            }
            View::Found => {
                let query = self.query();
                for p in self.catalog.search(&query) {
                    items.push(Catalog::row(&p));
                    self.rows.push(Row::Program(String::from(p.name)));
                }
                if items.is_empty() {
                    items.push(alloc::format!("Nothing found for \"{query}\""));
                    self.rows.push(Row::Line);
                }
                actions.push(Action::Back);
            }
            View::Installed => {
                for p in self.catalog.installed() {
                    items.push(Catalog::row(&p));
                    self.rows.push(Row::Program(String::from(p.name)));
                }
                if items.is_empty() {
                    items.push(String::from("No programs are installed from packages"));
                    self.rows.push(Row::Line);
                }
            }
            View::Updates => {
                let updates = self.catalog.updates();
                if self.catalog.set_kept {
                    items.push(String::from("The programs as they were before the last update are kept until you keep it"));
                    self.rows.push(Row::Line);
                    actions.extend([Action::Keep, Action::GoBack]);
                }
                for u in &updates {
                    let gains = match &u.gains {
                        Some(gains) if !gains.is_empty() => alloc::format!(" - now also: {}", gains.iter().filter_map(|g| catalog::said(g)).collect::<Vec<_>>().join("; ")),
                        Some(_) => String::new(),
                        None => String::from(" - what it may use is not known"),
                    };
                    // Wrapped as a page's lines are: what it gains is
                    // the row's point.
                    for piece in wrap(&alloc::format!("{} {} to {}{gains}", u.name, u.from, u.to), "", "  ", self.cells()) {
                        items.push(piece);
                        self.rows.push(Row::Program(u.name.clone()));
                    }
                }
                if updates.is_empty() {
                    items.push(String::from("Everything installed is up to date with the list of programs"));
                    self.rows.push(Row::Line);
                } else {
                    actions.insert(0, Action::UpdateAll);
                }
            }
            View::Page(name) => {
                // Each line wrapped to the list's width: a permission
                // line cut off at the edge would hide what it says (the
                // first boot's screenshot).
                let cells = self.cells();
                for line in self.catalog.page(&name) {
                    let (first, then, text) = match line {
                        Line::Heading(text) => ("", "  ", text),
                        Line::Fact(text) => ("  ", "    ", text),
                        Line::May(words) => ("  - ", "    ", String::from(words)),
                        // The repository's words marked as theirs, not
                        // by indent alone: a line of theirs cannot pass
                        // for a permission line (code review round 1).
                        Line::Theirs(text) => ("    | ", "    | ", text),
                    };
                    for piece in wrap(&text, first, then, cells) {
                        items.push(piece);
                        self.rows.push(Row::Line);
                    }
                }
                if let Some(p) = self.catalog.program(&name) {
                    match (p.installed.is_some(), p.updatable(), p.listed.is_some()) {
                        (false, _, true) => actions.push(Action::Install),
                        (true, true, _) => actions.extend([Action::Update, Action::Remove]),
                        (true, false, _) => actions.push(Action::Remove),
                        _ => {}
                    }
                }
                actions.push(Action::Back);
            }
        }
        // A session without "software.admin": no change is offered.
        if self.admin.is_none() {
            actions.retain(|a| *a == Action::Back);
        }
        let rows = items.join(" | ");
        log!("list: {:?}: {} rows: {}", self.view, items.len(), cut(&rows, 1200));
        if let Some(list) = self.form.list_mut(LIST) {
            list.set_items(items);
            list.select_row(0);
        }
        self.set_actions(actions);
    }

    /// The view's buttons, after the status line, right to left.
    fn set_actions(&mut self, actions: Vec<Action>) {
        let focus = self.form.focus();
        self.form.widgets.truncate(ACTIONS);
        let area = self.app.bounds();
        let height = text_height() + 16;
        let bottom = Rect::new(area.x + 12, area.y + area.height as i32 - height as i32 - 12, area.width - 24, height);
        let mut sizes = Vec::from([Size::Fill(1)]);
        sizes.extend(actions.iter().map(|a| Size::Fixed((a.label().len() as u32 + 2) * CELL_WIDTH)));
        let places = row(bottom, &sizes, 8);
        for (action, place) in actions.iter().zip(&places[1..]) {
            self.form.widgets.push(Widget::Button(Button::new(*place, action.label())));
        }
        // Other buttons than before: the focus back on the list, never
        // on another button where the last one was (Remove where Install
        // was - code review round 1).
        let same = self.actions == actions;
        self.actions = actions;
        if let Some(focus) = focus.filter(|&f| f < self.form.widgets.len() && (f < ACTIONS || same)) {
            self.form.set_focus(focus);
        } else {
            self.form.set_focus(LIST);
        }
    }

    fn set_status(&mut self, text: String) {
        log!("status: {text}");
        self.status = text;
    }

    fn go(&mut self, view: View) {
        if view != self.view {
            let was = core::mem::replace(&mut self.view, view);
            if !matches!(was, View::Page(_)) || matches!(self.view, View::Page(_)) {
                self.back.push(was);
            }
        }
        if let View::Page(name) = self.view.clone() {
            if let Some(version) = self.catalog.installed.iter().find(|i| i.name == name).map(|i| i.version) {
                self.check_installed(&name, version);
            }
        }
        self.fill();
        log!("view: {:?}", self.view);
        if let View::Page(name) = &self.view {
            // The permission lines, said as the page opens.
            // The section's every line - a failed check's or an update's
            // "may also" too, not the permission lines alone (code review
            // round 2) - up to the next heading.
            let mut may: Vec<String> = Vec::new();
            let mut within = false;
            for line in self.catalog.page(name) {
                match line {
                    Line::Heading(text) => within = text == "What it may use",
                    Line::May(words) if within => may.push(String::from(words)),
                    Line::Fact(text) if within => may.push(text),
                    _ => {}
                }
            }
            let said = alloc::format!("{name}. What it may use: {}", may.join(". "));
            log!("page {name}: {}", may.join("; "));
            self.app.say(&said);
        }
    }

    fn go_back(&mut self) -> bool {
        match self.back.pop() {
            Some(view) => {
                self.view = view;
                self.fill();
                true
            }
            None if self.view != View::Browse => {
                self.view = View::Browse;
                self.fill();
                true
            }
            None => false,
        }
    }

    /// The program of the page open, or of the row chosen.
    fn chosen(&self) -> Option<String> {
        if let View::Page(name) = &self.view {
            return Some(name.clone());
        }
        let row = self.form.list(LIST).and_then(List::selected)?;
        match self.rows.get(row)? {
            Row::Program(name) => Some(name.clone()),
            _ => None,
        }
    }

    fn activate(&mut self, row: usize) {
        match self.rows.get(row).cloned() {
            Some(Row::Category(word)) => self.go(View::Category(word)),
            Some(Row::Program(name)) => self.go(View::Page(name)),
            _ => {}
        }
    }

    fn area(&self) -> Rect {
        self.app.bounds()
    }

    /// A question first (the focus on Cancel), or the request at once.
    fn ask(&mut self, message: &str, yes: &'static str, request: Request) {
        let mut dialog = Dialog::new(self.area(), 560, message, &[yes, "Cancel"]);
        let cancel = dialog.form.widgets.len() - 1;
        dialog.form.set_focus(cancel);
        log!("asked: {message}");
        self.app.say(message);
        self.dialog = Some((dialog, request));
    }

    fn action(&mut self, action: Action) {
        if action == Action::Back {
            self.go_back();
            return;
        }
        if self.admin.is_none() {
            self.set_status(String::from(ONLY_ADMIN));
            return;
        }
        let update = matches!(action, Action::Update | Action::UpdateAll);
        let names: Vec<String> = match action {
            Action::UpdateAll => self.catalog.updates().into_iter().map(|u| u.name).collect(),
            Action::Install | Action::Update | Action::Remove => self.chosen().into_iter().collect(),
            _ => Vec::new(),
        };
        match action {
            Action::Install | Action::Update | Action::UpdateAll => {
                if let Some(why) = self.catalog.refusal(&names, update) {
                    self.set_status(why);
                    return;
                }
                let fetches = match self.catalog.fetches(&names) {
                    Ok(fetches) => fetches,
                    Err(why) => return self.set_status(why),
                };
                let list = self.catalog.active();
                let names_text = pairs(fetches.iter().map(|(n, v)| (n.as_str(), *v)));
                if !update {
                    return self.send(Request::Install { names: names_text });
                }
                let from = pairs(fetches.iter().filter_map(|(n, _)| list.version(n).map(|have| (n.as_str(), have))));
                // Always asked (design review round 6): every package
                // fetched, with what each gains, or may use if new.
                let message = match self.catalog.update_question(&names) {
                    Ok(message) => message,
                    Err(why) => return self.set_status(why),
                };
                self.ask(&message, "Update", Request::Update { from, names: names_text });
            }
            Action::Remove => {
                let list = self.catalog.active();
                let Some((name, version)) = names.first().and_then(|n| list.version(n).map(|v| (n.clone(), v))) else { return };
                let kept = if self.catalog.set_kept { alloc::format!(" {}.", catalog::NOT_YET_KEPT) } else { String::new() };
                let message = alloc::format!("Remove {name} {version}? Its programs will no longer be on this computer.{kept}");
                self.ask(&message, "Remove", Request::Remove { names: pairs([(name.as_str(), version)]) });
            }
            Action::Keep | Action::GoBack => {
                let Some(set) = self.set else { return };
                let snapshot = read(&self.files, &alloc::format!("/{}", record::RECORD), record::RECORD_MAX).and_then(|bytes| record::Record::parse(core::str::from_utf8(&bytes).ok()?)).and_then(|r| r.snapshot);
                let set = hex(&set);
                if action == Action::Keep {
                    let message = match &snapshot {
                        Some(name) => alloc::format!("Keep this update? The programs as they were before it are let go, and the disk's snapshot from before it ({name}) is deleted."),
                        None => String::from("Keep this update? The programs as they were before it are let go."),
                    };
                    self.ask(&message, "Keep", Request::Keep { set });
                } else {
                    let kept = match &snapshot {
                        Some(name) => alloc::format!(" What the programs wrote to the disk stays: the disk from before the update is kept as snapshot {name} (snap rollback {name}, snap delete {name})."),
                        None => String::new(),
                    };
                    let message = alloc::format!("Every program goes back to how it was before the update - anything installed or removed since is undone too.{kept}");
                    self.ask(&message, "Go back", Request::GoBack { set });
                }
            }
            Action::Back => {}
        }
    }

    /// The request sent to softwared, its answers awaited on a channel
    /// of its own.
    fn send(&mut self, request: Request) {
        let Some(admin) = self.admin else { return self.set_status(String::from(ONLY_ADMIN)) };
        if self.asked.is_some() {
            return self.set_status(String::from("A change is being made: wait for it to end"));
        }
        let index = self.catalog.kept.as_ref().map(|k| hex(&k.digest)).unwrap_or_default();
        let details = self.described.as_ref().map(|d| hex(d)).unwrap_or_default();
        let mut out = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let n = match &request {
            Request::Refresh => (proto::Refresh {}).encode(&mut out),
            Request::Install { names } => (proto::Install { index: &index, details: &details, names }).encode(&mut out),
            Request::Remove { names } => (proto::Remove { names }).encode(&mut out),
            Request::Update { from, names } => (proto::Update { index: &index, details: &details, from, names }).encode(&mut out),
            Request::Keep { set } => (proto::Confirm { set }).encode(&mut out),
            Request::GoBack { set } => (proto::Rollback { set }).encode(&mut out),
        };
        let Some(n) = n else { return self.set_status(String::from("Too many programs at once")) };
        let Ok((ours, theirs)) = taaj::channel_create() else { return self.set_status(String::from("No channel for the answer")) };
        if taaj::send(admin, &out[..n], &[theirs]).is_err() {
            let _ = taaj::close(ours);
            let _ = taaj::close(theirs);
            return self.set_status(String::from("The installer service is not running, or has too many requests; try again"));
        }
        let what = request.what();
        log!("asked softwared: {request:?}");
        self.app.say(what);
        self.set_status(alloc::format!("{what}..."));
        self.asked = Some(Asked { answers: ours, what, step: String::new(), quarter: 0, waiting: false, heard: taaj::ticks() });
    }

    /// softwared's answers, as many as are there.
    fn answers(&mut self) {
        let Some(asked) = self.asked.as_mut() else { return };
        let mut message = alloc::vec![0u8; abi::MESSAGE_MAX as usize];
        let mut handles = [0u64; 1];
        loop {
            match taaj::receive_until(asked.answers, &mut message, &mut handles, 0) {
                Ok((n, _)) => {
                    asked.heard = taaj::ticks();
                    let Some(answer) = proto::Answer::decode(&message[..n]) else { continue };
                    if answer.status == 1 {
                        let text = if answer.total > 0 { alloc::format!("{}: {} of {}", answer.text, catalog::size(answer.done), catalog::size(answer.total)) } else { String::from(answer.text) };
                        let quarter = if answer.total > 0 { answer.done * 4 / answer.total } else { 0 };
                        // Each package's download its own quarters, said
                        // after the first, never "0%" (code review round 2).
                        if answer.total > 0 && asked.step != answer.text {
                            asked.step = String::from(answer.text);
                            asked.quarter = 0;
                        }
                        // A wait for another change (up to minutes) said
                        // once, so a screen reader's user knows why nothing
                        // moves.
                        if answer.total == 0 && answer.text.starts_with("waiting for another change") /* pkgops::lock's WAITING */ && !asked.waiting {
                            asked.waiting = true;
                            self.app.say(answer.text);
                        }
                        if quarter != asked.quarter && quarter > 0 && answer.total > 0 {
                            asked.quarter = quarter;
                            let said = alloc::format!("{}, {}: {}%", asked.what, answer.text, quarter * 25);
                            self.app.say(&said);
                        }
                        self.status = text;
                        continue;
                    }
                    let end = match answer.status {
                        0 => alloc::format!("Done. {}", answer.text.lines().last().unwrap_or("")),
                        3 => alloc::format!("Could not reach the repository ({}). The programs installed are listed; the list of programs available is from before", answer.text),
                        4 => alloc::format!("Refused: {}", answer.text),
                        5 => alloc::format!("Not understood by the service: {}", answer.text),
                        _ => alloc::format!("Not done: {}", answer.text),
                    };
                    return self.finish(end);
                }
                Err(taaj::Error::TimedOut) => return,
                // PeerClosed, with nothing left to read: softwared's end
                // closed before its last answer - it ended mid-request
                // (K236's review: the window waited for ever). Any other
                // error is the same to the user: no answer will come.
                Err(_) => return self.finish(String::from(catalog::STOPPED)),
            }
        }
    }

    /// The tick the wait for softwared's next word ends at, if one is
    /// awaited.
    fn until(&self) -> Option<u64> {
        self.asked.as_ref().map(|asked| asked.heard + catalog::QUIET_SECONDS * abi::TICKS_PER_SECOND)
    }

    /// The wait given up if softwared said nothing for QUIET_SECONDS. The
    /// request is not undone: softwared drops it if it had not started
    /// it, and finishes it (a change is whole or not at all) if it had.
    fn quiet(&mut self) {
        let Some(asked) = self.asked.as_ref() else { return };
        let second = |tick: u64| tick / abi::TICKS_PER_SECOND;
        if catalog::gone_quiet(second(asked.heard), second(taaj::ticks())) {
            self.finish(String::from(catalog::QUIET));
        }
    }

    fn finish(&mut self, end: String) {
        if let Some(asked) = self.asked.take() {
            let _ = taaj::close(asked.answers);
        }
        log!("answered: {end}");
        self.app.say(&end);
        self.reload();
        // A page of a program no longer there: back to where it was found.
        if let View::Page(name) = &self.view {
            if self.catalog.program(name).is_none() {
                self.go_back();
            }
        }
        self.fill();
        self.status = end;
    }

    fn show(&mut self) {
        let mut status = self.status.clone();
        if status.is_empty() {
            status = self.catalog.state();
            if self.admin.is_none() {
                status = alloc::format!("{ONLY_ADMIN}. {status}");
            }
        }
        if let Some(Widget::Label { text, .. }) = self.form.widgets.get_mut(STATUS) {
            *text = status;
        }
        let dialog = self.dialog.as_ref().map(|(dialog, _)| dialog);
        let form = match dialog {
            Some(dialog) => &dialog.form,
            None => &self.form,
        };
        if let Some(dialog) = dialog {
            // The window's form under the dialog, the dialog's spoken.
            let under = &self.form;
            self.app.draw_with(form, |surface, theme, glyphs, format| {
                under.draw(surface, theme, glyphs, format);
                dialog.draw(surface, theme, glyphs, format);
            });
        } else {
            self.app.draw_with(form, |_, _, _, _| {});
        }
    }

    /// A key: true if the window is to close.
    fn key(&mut self, key: Key) -> bool {
        let shift = self.app.shift;
        if let Some((dialog, _)) = self.dialog.as_mut() {
            if let Some(button) = dialog.key(key, shift) {
                self.answered(button);
            }
            return false;
        }
        if key == Key::Control(b'r') {
            self.send(Request::Refresh);
            return false;
        }
        let event = self.form.key(key, shift);
        self.event(event);
        false
    }

    fn answered(&mut self, button: usize) {
        let Some((_, request)) = self.dialog.take() else { return };
        if button == 0 {
            self.send(request);
        } else {
            log!("cancelled");
            self.set_status(String::from("Cancelled: nothing changed"));
        }
    }

    fn event(&mut self, event: FormEvent) {
        match event {
            FormEvent::Clicked(BROWSE) => {
                self.back.clear();
                self.view = View::Browse;
                self.fill();
            }
            FormEvent::Clicked(UPDATES) => self.go(View::Updates),
            FormEvent::Clicked(INSTALLED) => self.go(View::Installed),
            FormEvent::Clicked(REFRESH) => self.send(Request::Refresh),
            FormEvent::Clicked(n) if n >= ACTIONS => {
                if let Some(&action) = self.actions.get(n - ACTIONS) {
                    self.action(action);
                }
            }
            FormEvent::Changed(FIELD) => {
                if self.query().trim().is_empty() {
                    self.go_back();
                } else if self.view == View::Found {
                    self.fill();
                } else {
                    self.go(View::Found);
                }
                let found = self.rows.iter().filter(|r| matches!(r, Row::Program(_))).count();
                let said = alloc::format!("{found} found");
                self.app.say(&said);
            }
            FormEvent::Submitted(FIELD) => self.form.set_focus(LIST),
            FormEvent::Activated(LIST, row) => self.activate(row),
            _ => {}
        }
    }
}

fn main() -> i64 {
    let Some(files) = taaj::file_service() else {
        eprintln!("software: there are no files for it");
        return 1;
    };
    let admin = taaj::services().and_then(|services| services.lookup("software.admin").ok());
    let mut app = match App::open(b"Software", WIDTH, HEIGHT) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("software: no window: {}", error.describe());
            return 1;
        }
    };
    app.glyphs = taaj::fonts::toolkit_glyphs(&files, "software");
    let line = text_height() + 16;
    let parts = column(inset(app.bounds(), 12), &[Size::Fixed(line), Size::Fill(1), Size::Fixed(text_height() + 4), Size::Fixed(line)], 8);
    // Each button as wide as its label and a cell either side (the first
    // boot's screenshot: "Installed" was cut to "Installe").
    let wide = |label: &str| Size::Fixed((label.len() as u32 + 2) * CELL_WIDTH);
    let top = row(parts[0], &[wide("Browse"), wide("Updates"), wide("Installed"), wide("Refresh"), Size::Fill(1)], 8);
    let widgets = Vec::from([
        Widget::Button(Button::new(top[0], b"Browse")),
        Widget::Button(Button::new(top[1], b"Updates")),
        Widget::Button(Button::new(top[2], b"Installed")),
        Widget::Button(Button::new(top[3], b"Refresh")),
        Widget::Field(TextField::new(top[4], 60)),
        Widget::List(List::new(parts[1])),
        Widget::Label { rect: parts[2], text: String::new() },
    ]);
    let form = Form::new(widgets);
    let catalog = Catalog { kept: None, details: Descriptions::None, installed: Vec::new(), set_kept: false, admin: false };
    let mut software = Software { app, form, files, admin, catalog, set: None, described: None, view: View::Browse, back: Vec::new(), rows: Vec::new(), actions: Vec::new(), status: String::new(), dialog: None, asked: None };
    software.reload();
    software.fill();
    software.form.set_focus(LIST);
    log!("window {} open, {}; {}", software.app.window.id(), if software.admin.is_some() { "an administrator's" } else { "read-only" }, software.catalog.state());
    software.show();
    loop {
        let extra: Vec<Handle> = software.asked.as_ref().map(|a| a.answers).into_iter().collect();
        // Never a wait with no end while a request is out: the window
        // goes on answering keys, and gives up on a silent softwared.
        let event = match software.app.next_or(&extra, software.until()) {
            Next::Event(event) => event,
            Next::Ready(_) => {
                software.answers();
                software.show();
                continue;
            }
            Next::Timeout => {
                software.quiet();
                software.show();
                continue;
            }
            Next::Failed(_) => software.app.next(),
        };
        match event {
            AppEvent::Key(key) => {
                if software.key(key) {
                    return 0;
                }
            }
            AppEvent::Paste(bytes) => {
                if let (Some(field), Ok(text)) = (software.form.field_mut(FIELD), core::str::from_utf8(&bytes)) {
                    let mut now = field.text();
                    now.push_str(text.lines().next().unwrap_or(""));
                    field.set_text(&now);
                }
                software.event(FormEvent::Changed(FIELD));
            }
            AppEvent::Pointer { x, y, buttons } => {
                if let Some((dialog, _)) = software.dialog.as_mut() {
                    if let Some(button) = dialog.pointer(x, y, buttons) {
                        software.answered(button);
                    }
                } else {
                    let event = software.form.pointer(x, y, buttons);
                    software.event(event);
                }
            }
            AppEvent::Wheel { clicks, .. } => {
                if let Some(list) = software.form.list_mut(LIST) {
                    list.wheel(i32::from(clicks));
                }
            }
            AppEvent::Escape => {
                if let Some((dialog, _)) = software.dialog.as_ref() {
                    let cancel = dialog.cancel();
                    software.answered(cancel);
                } else if !software.go_back() {
                    log!("closed");
                    return 0;
                }
            }
            AppEvent::Close => {
                log!("closed");
                return 0;
            }
            AppEvent::Gone => return 2,
            AppEvent::Theme => {}
            AppEvent::Copy | AppEvent::Focus(_) | AppEvent::Chosen { .. } | AppEvent::Dropped { .. } => {}
        }
        software.show();
    }
}


/// `text` cut to at most `max` bytes, at a character's start: a log
/// line must end with its newline.
fn cut(text: &str, max: usize) -> &str {
    if text.len() <= max {
        return text;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// `text` in rows of at most `cells` characters, broken between words
/// where it can (a word longer than a row, a key's hex, anywhere): the
/// first row after `first`, the rest after `then`.
fn wrap(text: &str, first: &str, then: &str, cells: usize) -> Vec<String> {
    let mut rows = Vec::new();
    let mut row = String::from(first);
    let mut used = first.chars().count();
    let mut fresh = true;
    let whole = cells.saturating_sub(then.chars().count()).max(1);
    for word in text.split(' ').filter(|w| !w.is_empty()) {
        let mut word = word;
        loop {
            let length = word.chars().count();
            let gap = usize::from(!fresh);
            let room = cells.saturating_sub(used + gap);
            if length <= room {
                if !fresh {
                    row.push(' ');
                }
                row.push_str(word);
                used += gap + length;
                fresh = false;
                break;
            }
            // A word that fits a row of its own, or no room to start
            // one here: the next row.
            if !fresh && (length <= whole || room < 2) {
                rows.push(core::mem::replace(&mut row, String::from(then)));
                used = then.chars().count();
                fresh = true;
                continue;
            }
            // Longer than a row: as much as there is room for here.
            let take = room.max(1);
            let at = word.char_indices().nth(take).map_or(word.len(), |(i, _)| i);
            if !fresh {
                row.push(' ');
            }
            row.push_str(&word[..at]);
            word = &word[at..];
            rows.push(core::mem::replace(&mut row, String::from(then)));
            used = then.chars().count();
            fresh = true;
        }
    }
    rows.push(row);
    rows
}
