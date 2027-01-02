//! The panel menu's entries (K275, k275-menu-1): what the menu lists,
//! read from files, so that a program installed later - a package put
//! in use with `pkg add` - is in the menu without the display being
//! built again.
//!
//! An entry is a small text file, `NAME.entry`, in the manifests' and
//! service files' style - one `key value` a line, `#` for a comment:
//!
//! ```text
//!   # greet: the app guide's example (docs/app-guide.md)
//!   name greet           what the menu shows, and what its search
//!                        matches: 1 to NAME_MAX printable ASCII
//!                        characters; the program's name if left out
//!   program greet        the program started: what the panel's LAUNCH
//!                        carries (abi::stream::launched) - letters,
//!                        digits and '-', at most PROGRAM_MAX
//!   icon notes           optional (ui-polish-1): one of the display's
//!                        own icons, by name (`look::Icon::named`:
//!                        terminal, files, editor, calculator, settings,
//!                        browser, document, pictures, spreadsheet,
//!                        video, music, cube, clock, calendar, counter,
//!                        notes, paint, search, mail, lock, sleep,
//!                        restart, power, app); an icon this
//!                        display does not know is the program's own or
//!                        the plain one - never a refusal
//!   category office      optional (ui-polish-1): the menu's group -
//!                        system, accessories, office, graphics, media,
//!                        internet, games, development; any other word
//!                        is "other"
//!   open /Samples        in place of `program` (desktop-basics-1): a
//!                        folder or file the entry opens, as a path
//!                        Ctrl+clicked in the terminal is - its program
//!                        chosen by what it is (a folder in Files). An
//!                        absolute path of at most OPEN_MAX characters
//!                        a LAUNCH carries (no blank, no quote, no `.`
//!                        or `..` part); `name` must then be given
//!   terminal yes         optional (ui-polish-1): a console program,
//!                        started in a new terminal of its own - the
//!                        LAUNCH's name after '+'
//!                        (abi::stream::launched_in_terminal), which
//!                        the shell runs as `terminal --run NAME`; any
//!                        other value, or none, is a window program
//! ```
//!
//! Where they are: the system's own (`BUILTIN`, the files in `gui/apps/`,
//! built into the display - it starts from a CD with no disk, no
//! /system, and the menu must still start a terminal), then every
//! `/system/apps/*.entry` - the files of the packages in use, which the
//! packages service shows read-only, each package signed by a key the
//! machine trusts. A package carries its entry as any other file
//! (`pkgtool pack ... --dir apps --file apps/NAME.entry=...`); pkgtool's
//! one-owner rule keeps two packages from carrying one path.
//!
//! What an entry can do: name a program, nothing more. The display sends
//! that name the way it always has (`Event::Launch`): the terminal's
//! shell checks it again (`abi::stream::launched`) and starts it as it
//! starts a typed name, with its own manifest's grants and its own
//! signature check. An entry carries no command line, no arguments, no
//! path: there is nothing in one for the shell's language to read.
//!
//! Reading is strict on what it knows and lenient on what it does not:
//! a known key twice, a bad name or program, or no program refuses the
//! entry (it is skipped, and the display's log says why); a key it does
//! not know, written for a later display, is passed over, so that an
//! entry written for a newer display still shows in an older one. (The
//! displays before ui-polish-1 passed `icon` and `category` over so.)
//!
//! The optional entries (`OPTIONAL`, `gui/apps/optional/`, ui-polish-1):
//! the system's programs that a disk may or may not have - the editor,
//! the picture viewer, NetSurf, WordGrinder, ... - each listed only when
//! its program is installed, and only if no package's entry starts it
//! already. Installed: /system/bin lists it (a package in use), or the
//! setting INSTALLED_SETTING names it - written by the first shell as
//! it starts, from where it would find each optional program (/, /bin,
//! /system/bin): the display has no file service of its own to look
//! in /bin with. The setting only makes entries show; a forged one
//! shows an entry whose program the shell then does not find.
//!
//! The list (`menu`): the system's entries first, in their order - the
//! order the menu has always had, which people and the boot tests know
//! by row - then the packages' and the optional ones, by group
//! (`Category`'s order) and in a group by name (case ignored), so that
//! where one lands does not hang on its file's name. An entry whose
//! name or program is already listed is a duplicate, skipped: a package
//! cannot put a second "terminal" in the menu, nor take the system's
//! place. At most ENTRIES_MAX in all; the menu shows MENU_MAX rows of
//! them, and its search - by name or program - reaches the rest.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

/// Where the packages' entries are, under /system (the packages
/// service's root).
pub const DIRECTORY: &str = "apps";
/// An entry file's name ends so.
pub const SUFFIX: &str = ".entry";
/// The biggest entry file read: an entry is a few lines.
pub const FILE_MAX: usize = 1024;
/// The most entries the menu holds, the system's included.
pub const ENTRIES_MAX: usize = 64;
/// The longest name: as long as the longest program, which is the name
/// when an entry gives none. A row shows what fits (`look::draw_menu_row`);
/// the search matches the whole name.
pub const NAME_MAX: usize = PROGRAM_MAX;
/// The longest program: abi::stream::LAUNCH_NAME_MAX (gui does not
/// depend on abi; `program_is_what_launch_carries` holds them together).
pub const PROGRAM_MAX: usize = 32;
/// The longest path an entry opens: abi::stream::LAUNCH_PATH_MAX (the
/// display holds them together).
pub const OPEN_MAX: usize = 56;

/// The system's own entries: each file of `gui/apps/`, its name and its
/// text, in the menu's order. A test (`the_builtin_list_is_the_directory`)
/// fails on a file there that is not listed, or a line with no file.
pub const BUILTIN: &[(&str, &str)] = &[
    ("terminal.entry", include_str!("../apps/terminal.entry")),
    ("counter.entry", include_str!("../apps/counter.entry")),
    ("calc.entry", include_str!("../apps/calc.entry")),
    ("fileman.entry", include_str!("../apps/fileman.entry")),
    ("settings.entry", include_str!("../apps/settings.entry")),
];

/// The system's optional entries (ui-polish-1): each file of
/// `gui/apps/optional/`, listed when its program is installed.
/// A test (`the_optional_list_is_the_directory`) holds them together.
pub const OPTIONAL: &[(&str, &str)] = &[
    ("edit.entry", include_str!("../apps/optional/edit.entry")),
    ("view.entry", include_str!("../apps/optional/view.entry")),
    ("paint.entry", include_str!("../apps/optional/paint.entry")),
    ("clock.entry", include_str!("../apps/optional/clock.entry")),
    ("calendar.entry", include_str!("../apps/optional/calendar.entry")),
    ("contacts.entry", include_str!("../apps/optional/contacts.entry")),
    ("search.entry", include_str!("../apps/optional/search.entry")),
    ("player.entry", include_str!("../apps/optional/player.entry")),
    ("video.entry", include_str!("../apps/optional/video.entry")),
    ("netsurf.entry", include_str!("../apps/optional/netsurf.entry")),
    ("glspin.entry", include_str!("../apps/optional/glspin.entry")),
    ("wordgrinder.entry", include_str!("../apps/optional/wordgrinder.entry")),
    ("docread.entry", include_str!("../apps/optional/docread.entry")),
    ("pdfview.entry", include_str!("../apps/optional/pdfview.entry")),
    ("sc.entry", include_str!("../apps/optional/sc.entry")),
    ("mail.entry", include_str!("../apps/optional/mail.entry")),
    ("samples.entry", include_str!("../apps/optional/samples.entry")),
    ("installer.entry", include_str!("../apps/optional/installer.entry")),
    ("software.entry", include_str!("../apps/optional/software.entry")),
];

/// The setting that names the optional programs installed where the
/// display cannot look (ui-polish-1): `desktop.installed`, their names
/// with ',' between, written by the first shell as it starts.
pub const INSTALLED_SETTING: &str = "desktop.installed";

/// The optional entries' programs - or, for one that opens a path, the
/// path (desktop-basics-1) - in OPTIONAL's order: what the shell looks
/// for to write INSTALLED_SETTING.
pub fn optional_programs() -> Vec<String> {
    OPTIONAL.iter().filter_map(|(_, text)| parse(text.as_bytes()).ok()).map(|entry| String::from(entry.key())).collect()
}

/// INSTALLED_SETTING's value read: the names of OPTIONAL's programs in
/// it, each once - anything else in it (untrusted text: the settings
/// are the user's) passed over.
pub fn read_installed(value: &str) -> Vec<String> {
    let known = optional_programs();
    let mut found: Vec<String> = Vec::new();
    for name in value.split(',').map(str::trim) {
        if known.iter().any(|program| program == name) && !found.iter().any(|f| f == name) {
            found.push(String::from(name));
        }
    }
    found
}

/// A settings change (`NAME=VALUE`) read: the programs, if it is
/// INSTALLED_SETTING's; None for any other setting.
pub fn installed_changed(text: &str) -> Option<Vec<String>> {
    let (name, value) = text.split_once('=')?;
    (name == INSTALLED_SETTING).then(|| read_installed(value))
}

/// INSTALLED_SETTING's text for `programs`: `NAME=a,b,c`.
pub fn installed_setting(programs: &[String]) -> String {
    format!("{INSTALLED_SETTING}={}", programs.join(","))
}

/// How often the menu is made again for `desktop.installed`
/// (ui-polish-1): any holder of settings.change may write it, so a
/// writer that keeps changing it gets at most one rebuild a `gap` - the
/// changes between are taken together, the last one applied when the
/// gap ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rebuilds {
    gap: u64,
    last: Option<u64>,
    pending: bool,
}

impl Rebuilds {
    pub const fn new(gap: u64) -> Rebuilds {
        Rebuilds { gap, last: None, pending: false }
    }

    /// The setting changed at `now`: whether the menu is made again now.
    /// If not, it is when `due` says.
    pub fn changed(&mut self, now: u64) -> bool {
        match self.last {
            Some(last) if now < last.saturating_add(self.gap) => {
                self.pending = true;
                false
            }
            _ => {
                self.last = Some(now);
                self.pending = false;
                true
            }
        }
    }

    /// When a rebuild held back is due, if one is.
    pub fn due(&self) -> Option<u64> {
        self.pending.then(|| self.last.map_or(0, |last| last.saturating_add(self.gap)))
    }

    /// At `now`: whether the rebuild held back is to be done now.
    pub fn tick(&mut self, now: u64) -> bool {
        if self.due().is_some_and(|at| now >= at) {
            self.last = Some(now);
            self.pending = false;
            return true;
        }
        false
    }
}

/// Where the programs are listed, under /system: the optional entries'
/// programs are looked for there.
pub const PROGRAMS: &str = "bin";

/// The longest icon name an entry gives.
pub const ICON_NAME_MAX: usize = 24;

/// The menu's groups (ui-polish-1), in the menu's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Category {
    System,
    Accessories,
    Office,
    Graphics,
    Media,
    Internet,
    Games,
    Development,
    #[default]
    Other,
    /// The power group (desktop-basics-1): the display's own entries -
    /// lock, sleep, restart, shut down - never an entry file's (`read`
    /// gives `Other` for "power").
    Power,
}

impl Category {
    /// The word an entry gives; any other is `Other`.
    pub fn read(word: &str) -> Category {
        match word {
            "system" => Category::System,
            "accessories" => Category::Accessories,
            "office" => Category::Office,
            "graphics" => Category::Graphics,
            "media" => Category::Media,
            "internet" => Category::Internet,
            "games" => Category::Games,
            "development" => Category::Development,
            _ => Category::Other,
        }
    }

    /// Its name, for the screen reader and the menu's group line - in
    /// the language (K307, i18n-1; `intl::tr`).
    pub fn label(self) -> &'static str {
        intl::tr(match self {
            Category::System => intl::tr_noop!("System"),
            Category::Accessories => intl::tr_noop!("Accessories"),
            Category::Office => intl::tr_noop!("Office"),
            Category::Graphics => intl::tr_noop!("Graphics"),
            Category::Media => intl::tr_noop!("Sound and video"),
            Category::Internet => intl::tr_noop!("Internet"),
            Category::Games => intl::tr_noop!("Games and demos"),
            Category::Development => intl::tr_noop!("Development"),
            Category::Other => intl::tr_noop!("Other"),
            Category::Power => intl::tr_noop!("Power"),
        })
    }
}

/// One entry of the menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// What the menu shows and its search matches.
    pub name: String,
    /// The program started.
    pub program: String,
    /// The icon it named (ui-polish-1): checked for its shape only - the
    /// display takes it if it knows it.
    pub icon: Option<String>,
    /// Its group.
    pub category: Category,
    /// One of the system's own (`BUILTIN`): listed first, in its order.
    pub system: bool,
    /// One of the system's optional entries (`OPTIONAL`).
    pub optional: bool,
    /// A console program, started in a new terminal (`terminal yes`).
    pub terminal: bool,
    /// One of the power group's (desktop-basics-1): not a program - the
    /// display does it (`Power`). Never an entry file's.
    pub power: Option<Power>,
    /// The path it opens instead of starting a program (`open`,
    /// desktop-basics-1); `program` is then empty.
    pub open: Option<String>,
    /// What the menu's search matches: the name, and the program when
    /// the name does not hold it ("Files fileman").
    search: String,
    /// The same with the name as shown in the language first
    /// ("Dateien Files fileman"; `translate`, K307), or empty in
    /// English - the search matches both.
    translated: String,
}

impl Entry {
    /// An entry of `name` starting `program`, in no group, no icon given.
    pub fn new(name: &str, program: &str) -> Entry {
        let mut entry = Entry { name: String::from(name), program: String::from(program), icon: None, category: Category::Other, system: false, optional: false, terminal: false, power: None, open: None, search: String::new(), translated: String::new() };
        entry.set_search();
        entry
    }

    /// What it is known by besides its name: its program, or the path it
    /// opens - what the optional entries are looked for by.
    pub fn key(&self) -> &str {
        self.open.as_deref().unwrap_or(&self.program)
    }

    fn set_search(&mut self) {
        self.search = if self.name.to_ascii_lowercase().contains(&self.program.to_ascii_lowercase()) {
            self.name.clone()
        } else {
            format!("{} {}", self.name, self.program)
        };
    }
}

/// The power group's entries (desktop-basics-1), at the foot of the menu:
/// what the shell's `poweroff`, `reboot` and `suspend` do, and the
/// display's own lock (Ctrl+Alt+L). The display does each - Lock itself,
/// the rest by asking its terminal's shell, as the menu's programs are
/// asked for (abi::stream::LAUNCH_DESKTOP) - so the menu has no right of
/// its own to switch the machine off. Restart and Shut down ask first
/// (`confirms`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Lock,
    Sleep,
    Restart,
    ShutDown,
}

impl Power {
    /// In the menu's order, top to foot: Shut down last, at the foot.
    pub const ALL: [Power; 4] = [Power::Lock, Power::Sleep, Power::Restart, Power::ShutDown];

    /// What the menu shows and the screen reader says - in English: the
    /// log's word; shown through `intl::tr` (`Entry::shown`, K307).
    pub fn name(self) -> &'static str {
        match self {
            Power::Lock => intl::tr_noop!("Lock"),
            Power::Sleep => intl::tr_noop!("Sleep"),
            Power::Restart => intl::tr_noop!("Restart"),
            Power::ShutDown => intl::tr_noop!("Shut down"),
        }
    }

    /// Its icon's name (`look::Icon::named`).
    pub fn icon(self) -> &'static str {
        match self {
            Power::Lock => "lock",
            Power::Sleep => "sleep",
            Power::Restart => "restart",
            Power::ShutDown => "power",
        }
    }

    /// What the menu's search matches besides the name: the other words
    /// for it ("reboot", "power off", "suspend").
    fn search(self) -> &'static str {
        match self {
            Power::Lock => "Lock screen",
            Power::Sleep => "Sleep suspend",
            Power::Restart => "Restart reboot",
            Power::ShutDown => "Shut down power off",
        }
    }

    /// Whether it asks "are you sure?" first: what ends the session.
    pub fn confirms(self) -> bool {
        matches!(self, Power::Restart | Power::ShutDown)
    }

    /// The shell's command that does it - the word after
    /// abi::stream::LAUNCH_DESKTOP; None for Lock, the display's own.
    pub fn command(self) -> Option<&'static str> {
        match self {
            Power::Lock => None,
            Power::Sleep => Some("suspend"),
            Power::Restart => Some("reboot"),
            Power::ShutDown => Some("poweroff"),
        }
    }
}

/// The power group's entries: all four, or without Sleep where the
/// machine cannot suspend (`sleep` false).
pub fn power_entries(sleep: bool) -> Vec<Entry> {
    Power::ALL
        .into_iter()
        .filter(|&power| sleep || power != Power::Sleep)
        .map(|power| {
            let mut entry = Entry::new(power.name(), "");
            entry.icon = Some(String::from(power.icon()));
            entry.category = Category::Power;
            entry.power = Some(power);
            entry.search = String::from(power.search());
            entry
        })
        .collect()
}

/// `entries` with the power group (`power_entries`) in them, at the foot
/// of what the menu shows: after the programs if all of them fit in
/// `rows` (the rows the menu has room for), else in its last rows, the
/// programs past them reached by the search. Any power entries already
/// in `entries` are taken out first, so it can be done again as the
/// room or `sleep` change.
pub fn with_power(mut entries: Vec<Entry>, rows: usize, sleep: bool) -> Vec<Entry> {
    entries.retain(|entry| entry.power.is_none());
    let power = power_entries(sleep);
    let at = entries.len().min(rows.saturating_sub(power.len()));
    entries.splice(at..at, power);
    entries
}

/// The menu's search matches an entry by its name, or its program.
impl AsRef<str> for Entry {
    fn as_ref(&self) -> &str {
        if self.translated.is_empty() { &self.search } else { &self.translated }
    }
}

impl Entry {
    /// Its name as the menu shows it (K307, i18n-1): translated when the
    /// system's catalogue has it - the system's own entries and the
    /// power group - else as its file says. Not a miss when there is
    /// none: a package's entry names its own program.
    pub fn shown(&self) -> &str {
        intl::dtr_quiet(intl::SYSTEM, &self.name)
    }

    /// The search made to match the name shown too, in the language
    /// installed now; called again when it changes.
    pub fn translate(&mut self) {
        let shown = intl::dtr_quiet(intl::SYSTEM, &self.name);
        self.translated = if shown == self.name { String::new() } else { alloc::format!("{shown} {}", self.search) };
    }
}

/// Why an entry file is not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Longer than FILE_MAX.
    TooBig,
    /// Not UTF-8, or a line with a control character in it.
    NotText,
    /// A line with a key and no value.
    NoValue,
    /// `name`, `program`, `icon` or `category` given twice.
    Twice(&'static str),
    /// No `program` line (nor `open`).
    NoProgram,
    /// Both `program` and `open`: an entry does one or the other.
    Both,
    /// The path to open is not one a LAUNCH carries (`open_is_valid`).
    BadOpen,
    /// The name is empty, too long, or not printable ASCII.
    BadName,
    /// The program is not what LAUNCH carries.
    BadProgram,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::TooBig => write!(f, "longer than {FILE_MAX} bytes"),
            Refused::NotText => write!(f, "not text"),
            Refused::NoValue => write!(f, "a key with no value"),
            Refused::Twice(key) => write!(f, "`{key}` given twice"),
            Refused::NoProgram => write!(f, "no `program` line"),
            Refused::Both => write!(f, "both `program` and `open`"),
            Refused::BadOpen => write!(f, "an `open` path not absolute, longer than {OPEN_MAX}, or with a blank, a quote or a `.` or `..` part"),
            Refused::BadName => write!(f, "a name not of 1 to {NAME_MAX} printable characters"),
            Refused::BadProgram => write!(f, "a program not of 1 to {PROGRAM_MAX} letters, digits or '-'"),
        }
    }
}

/// Whether `program` is a name the panel's LAUNCH carries: letters,
/// digits and '-', 1 to PROGRAM_MAX of them - abi::stream::launched's
/// rule, so the shell never refuses what the menu shows.
pub fn program_is_valid(program: &str) -> bool {
    !program.is_empty() && program.len() <= PROGRAM_MAX && program.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Whether `path` is one an entry may open: absolute, at most OPEN_MAX
/// bytes, printable ASCII with no blank, quote or backslash (what
/// abi::stream::launched_path takes), and no empty, `.` or `..` part.
pub fn open_is_valid(path: &str) -> bool {
    path.len() > 1
        && path.len() <= OPEN_MAX
        && path.starts_with('/')
        && path.bytes().all(|b| b.is_ascii_graphic() && b != b'\'' && b != b'"' && b != b'\\')
        && path.split('/').skip(1).all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Whether `name` can be shown: 1 to NAME_MAX printable ASCII
/// characters (the menu's rows draw ASCII), not starting or ending with
/// a space.
pub fn name_is_valid(name: &str) -> bool {
    !name.is_empty() && name.len() <= NAME_MAX && name.bytes().all(|b| b.is_ascii_graphic() || b == b' ') && !name.starts_with(' ') && !name.ends_with(' ')
}

/// Whether a file listed in /system/apps is an entry: `NAME.entry`,
/// NAME not empty and not hidden.
pub fn is_entry_file(file: &str) -> bool {
    file.strip_suffix(SUFFIX).is_some_and(|stem| !stem.is_empty() && !stem.starts_with('.') && !stem.contains('/'))
}

/// An entry file's text, read.
pub fn parse(text: &[u8]) -> Result<Entry, Refused> {
    if text.len() > FILE_MAX {
        return Err(Refused::TooBig);
    }
    let text = core::str::from_utf8(text).map_err(|_| Refused::NotText)?;
    let mut name = None;
    let mut program = None;
    let mut icon = None;
    let mut category = None;
    let mut terminal = None;
    let mut open = None;
    for line in text.lines() {
        // A control character - an escape, say - is never shown, and
        // never let into the log through a value.
        if line.chars().any(|c| c.is_control() && c != '\t') {
            return Err(Refused::NotText);
        }
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = match line.split_once([' ', '\t']) {
            Some((key, value)) => (key, value.trim()),
            None => (line, ""),
        };
        let (slot, key) = match key {
            "name" => (&mut name, "name"),
            "program" => (&mut program, "program"),
            "icon" => (&mut icon, "icon"),
            "category" => (&mut category, "category"),
            "terminal" => (&mut terminal, "terminal"),
            "open" => (&mut open, "open"),
            // A key for a later display: passed over (see the top).
            _ => continue,
        };
        if value.is_empty() {
            return Err(Refused::NoValue);
        }
        if slot.is_some() {
            return Err(Refused::Twice(key));
        }
        *slot = Some(value);
    }
    // An icon that is not a name (a path, a picture written for a later
    // display): passed over, as an unknown key is - the entry stays.
    let icon = icon.filter(|icon| !icon.is_empty() && icon.len() <= ICON_NAME_MAX && icon.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'));
    // A path to open, in place of a program (desktop-basics-1): named.
    if let Some(path) = open {
        if program.is_some() {
            return Err(Refused::Both);
        }
        if !open_is_valid(path) {
            return Err(Refused::BadOpen);
        }
        let name = name.ok_or(Refused::BadName)?;
        if !name_is_valid(name) {
            return Err(Refused::BadName);
        }
        let mut entry = Entry::new(name, "");
        entry.open = Some(String::from(path));
        entry.icon = icon.map(String::from);
        entry.category = category.map_or(Category::Other, Category::read);
        return Ok(entry);
    }
    let program = program.ok_or(Refused::NoProgram)?;
    if !program_is_valid(program) {
        return Err(Refused::BadProgram);
    }
    let name = name.unwrap_or(program);
    if !name_is_valid(name) {
        return Err(Refused::BadName);
    }
    let mut entry = Entry::new(name, program);
    entry.icon = icon.map(String::from);
    entry.category = category.map_or(Category::Other, Category::read);
    entry.terminal = terminal == Some("yes");
    Ok(entry)
}

/// The menu as built: its entries, and a line for the log for each
/// entry left out and why.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Menu {
    pub entries: Vec<Entry>,
    pub skipped: Vec<String>,
}

impl Menu {
    /// How many entries it has.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether entry `n` begins a group (ui-polish-1): the first after
    /// the system's own, or the first of another category after them -
    /// a line drawn above it.
    pub fn starts_group(&self, n: usize) -> bool {
        starts_group(&self.entries, n)
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Whether `entries[n]` begins a group (`Menu::starts_group`).
pub fn starts_group(entries: &[Entry], n: usize) -> bool {
    let (Some(before), Some(entry)) = (n.checked_sub(1).and_then(|b| entries.get(b)), entries.get(n)) else { return false };
    before.system != entry.system || (!entry.system && before.category != entry.category) || before.power.is_some() != entry.power.is_some()
}

/// The menu: `builtin`'s entries (each `(file, text)`), in their order,
/// then `packaged`'s (each `(file, text)` as read from /system/apps),
/// sorted by name with case ignored - then by name, then by file, so
/// the order never hangs on how the directory was listed. An entry that
/// does not parse, or whose name (case ignored) or program is already
/// in the menu, is skipped with a line saying why; so is every one past
/// ENTRIES_MAX.
pub fn menu(builtin: &[(&str, &str)], packaged: &[(&str, &[u8])]) -> Menu {
    menu_with(builtin, packaged, &[], |_| false)
}

/// `menu`, with the optional entries (each `(file, text)`) whose
/// program `present` says /system/bin lists (ui-polish-1): among the
/// packages' by group and name; one whose program a package's entry
/// starts already is left out without a line (the package's is the one
/// kept), as is one whose program is not there.
pub fn menu_with(builtin: &[(&str, &str)], packaged: &[(&str, &[u8])], optional: &[(&str, &str)], present: impl Fn(&str) -> bool) -> Menu {
    let mut built = Menu::default();
    let add = |built: &mut Menu, place: String, mut entry: Entry| {
        // The power group's names and icons are its own (round 2): they
        // are added at the foot (`with_power`), after this, so no entry
        // file - a package's above all - may pose as Lock or Shut down
        // and start its own program where the person meant to lock the
        // screen. The name is refused; a power icon is let go.
        if let Some(power) = Power::ALL.into_iter().find(|power| power.name().eq_ignore_ascii_case(entry.name.trim())) {
            built.skipped.push(format!("{place}: \"{}\" ({}) is the power group's own name, as {}", entry.name, entry.program, power.name()));
            return;
        }
        if entry.icon.as_deref().is_some_and(|icon| Power::ALL.iter().any(|power| power.icon() == icon)) {
            built.skipped.push(format!("{place}: the icon \"{}\" of \"{}\" is the power group's own: not shown", entry.icon.as_deref().unwrap_or_default(), entry.name));
            entry.icon = None;
        }
        let clash = built.entries.iter().find(|e| e.key() == entry.key() || e.name.eq_ignore_ascii_case(&entry.name));
        if let Some(earlier) = clash {
            built.skipped.push(format!("{place}: \"{}\" ({}) is listed already, as \"{}\" ({})", entry.name, entry.program, earlier.name, earlier.program));
        } else if built.entries.len() == ENTRIES_MAX {
            built.skipped.push(format!("{place}: past the {ENTRIES_MAX} entries the menu holds"));
        } else {
            built.entries.push(entry);
        }
    };
    for &(file, text) in builtin {
        match parse(text.as_bytes()) {
            Ok(mut entry) => {
                entry.system = true;
                add(&mut built, format!("the system's {file}"), entry)
            }
            Err(why) => built.skipped.push(format!("the system's {file}: {why}")),
        }
    }
    let mut read: Vec<(String, Entry)> = Vec::new();
    for &(file, text) in packaged {
        match parse(text) {
            Ok(entry) => read.push((format!("/system/{DIRECTORY}/{file}"), entry)),
            Err(why) => built.skipped.push(format!("/system/{DIRECTORY}/{file}: {why}")),
        }
    }
    for &(file, text) in optional {
        match parse(text.as_bytes()) {
            Ok(mut entry) => {
                entry.optional = true;
                let started = built.entries.iter().chain(read.iter().map(|(_, e)| e)).any(|e| e.key() == entry.key());
                if present(entry.key()) && !started {
                    read.push((format!("the system's optional {file}"), entry));
                }
            }
            Err(why) => built.skipped.push(format!("the system's optional {file}: {why}")),
        }
    }
    read.sort_by(|(a_file, a), (b_file, b)| {
        let lower = |s: &str| s.to_ascii_lowercase();
        a.category.cmp(&b.category).then_with(|| lower(&a.name).cmp(&lower(&b.name))).then_with(|| a.name.cmp(&b.name)).then_with(|| a_file.cmp(b_file))
    });
    for (place, entry) in read {
        add(&mut built, place, entry);
    }
    built
}

/// The system's entries alone: the menu before /system is read, or
/// with no /system to read.
pub fn builtin() -> Menu {
    menu(BUILTIN, &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, program: &str) -> Entry {
        Entry::new(name, program)
    }

    fn names(menu: &Menu) -> Vec<&str> {
        menu.entries.iter().map(|e| e.name.as_str()).collect()
    }

    #[test]
    fn an_entry_is_read() {
        let text = b"# greet: the app guide's example\nname Greeter\nprogram greet\n";
        assert_eq!(parse(text), Ok(entry("Greeter", "greet")));
        // Tabs and blanks around, no last newline.
        assert_eq!(parse(b"  program\tgreet  \n\tname   Say hello"), Ok(entry("Say hello", "greet")));
        // No name: the program's.
        assert_eq!(parse(b"program greet"), Ok(entry("greet", "greet")));
        // A key for a later display is passed over.
        assert_eq!(parse(b"program greet\nshortcut Ctrl+G\n"), Ok(entry("greet", "greet")));
        // An icon and a group (ui-polish-1).
        let read = parse(b"program greet\nicon notes\ncategory office\n").unwrap();
        assert_eq!((read.icon.as_deref(), read.category), (Some("notes"), Category::Office));
        // A group this display does not know: "other", not refused; an
        // icon it does not know: kept, for the display to pass over.
        let read = parse(b"program greet\nicon hologram\ncategory Accessories\n").unwrap();
        assert_eq!((read.icon.as_deref(), read.category), (Some("hologram"), Category::Other));
        // An icon that is not a name: passed over, the entry kept.
        for bad in ["greet.png", "/icons/a", "Notes", &"a".repeat(ICON_NAME_MAX + 1)] {
            let read = parse(format!("program greet\nicon {bad}\n").as_bytes()).unwrap();
            assert_eq!(read.icon, None, "{bad}");
        }
        // A console program (ui-polish-1): `terminal yes`, nothing else.
        assert!(parse(b"program sc\nterminal yes\n").unwrap().terminal);
        assert!(!parse(b"program sc\nterminal no\n").unwrap().terminal);
        assert!(!parse(b"program sc\n").unwrap().terminal);
        assert_eq!(parse(b"program sc\nterminal yes\nterminal yes\n"), Err(Refused::Twice("terminal")));
        assert_eq!(parse(b"program greet\nicon a\nicon b\n"), Err(Refused::Twice("icon")));
        assert_eq!(parse(b"program greet\ncategory a\ncategory b\n"), Err(Refused::Twice("category")));
    }

    #[test]
    fn the_search_matches_the_name_or_the_program() {
        assert_eq!(entry("Files", "fileman").as_ref(), "Files fileman");
        assert_eq!(entry("Notes", "notes").as_ref(), "Notes");
        assert_eq!(entry("Package counter", "pcounter").as_ref(), "Package counter pcounter");
        let menu = builtin();
        let found = crate::launcher::ranked(&menu.entries, b"fm");
        assert_eq!(found.iter().map(|&n| menu.entries[n].program.as_str()).collect::<Vec<_>>(), ["fileman"]);
        let found = crate::launcher::ranked(&menu.entries, b"calc");
        assert_eq!(found.iter().map(|&n| menu.entries[n].program.as_str()).collect::<Vec<_>>(), ["calc"]);
    }

    #[test]
    fn a_bad_entry_is_refused() {
        assert_eq!(parse(b""), Err(Refused::NoProgram));
        assert_eq!(parse(b"name greet\n"), Err(Refused::NoProgram));
        assert_eq!(parse(b"program\n"), Err(Refused::NoValue));
        assert_eq!(parse(b"program greet\nname\n"), Err(Refused::NoValue));
        assert_eq!(parse(b"program greet\nprogram calc\n"), Err(Refused::Twice("program")));
        assert_eq!(parse(b"program greet\nname a\nname b\n"), Err(Refused::Twice("name")));
        assert_eq!(parse(b"program \xff\n"), Err(Refused::NotText));
        assert_eq!(parse(b"program greet\nname a\x1b[2Jb\n"), Err(Refused::NotText));
        assert_eq!(parse(&[b'#'; FILE_MAX + 1]), Err(Refused::TooBig));
        let mut just = alloc::vec![b'#'; FILE_MAX - 14];
        just.extend_from_slice(b"\nprogram greet");
        assert_eq!(just.len(), FILE_MAX);
        assert_eq!(parse(&just), Ok(entry("greet", "greet")));
    }

    #[test]
    fn a_program_is_only_a_name_the_shell_starts() {
        // Nothing the shell's language would read: no blank, no ';', no
        // '&', no '$', no path, no argument.
        for bad in ["greet; rm -r /", "greet &", "$(x)", "/bin/greet", "../greet", "greet --all", "a_b", "a.b", "naïve"] {
            assert_eq!(parse(format!("program {bad}\n").as_bytes()), Err(Refused::BadProgram), "{bad}");
        }
        assert_eq!(parse(format!("program {}\n", "a".repeat(PROGRAM_MAX)).as_bytes()).map(|e| e.program.len()), Ok(PROGRAM_MAX));
        assert_eq!(parse(format!("program {}\n", "a".repeat(PROGRAM_MAX + 1)).as_bytes()), Err(Refused::BadProgram));
        assert!(program_is_valid("git-remote-http") && program_is_valid("x2"));
    }

    #[test]
    fn program_is_what_launch_carries() {
        // abi::stream::LAUNCH_NAME_MAX and its rule, written here too
        // (kernel/abi/src/lib.rs, `launched`): change both together.
        assert_eq!(PROGRAM_MAX, 32);
        for b in 0u8..=255 {
            let s = [b];
            let one = core::str::from_utf8(&s).unwrap_or("");
            if !one.is_empty() {
                assert_eq!(program_is_valid(one), b.is_ascii_alphanumeric() || b == b'-', "{b}");
            }
        }
    }

    #[test]
    fn a_name_is_shown_as_it_is() {
        assert!(name_is_valid("File manager") && name_is_valid("C++ IDE"));
        assert!(!name_is_valid(" padded") && !name_is_valid("padded ") && !name_is_valid(""));
        assert!(!name_is_valid(&"n".repeat(NAME_MAX + 1)) && name_is_valid(&"n".repeat(NAME_MAX)));
        assert_eq!(parse("program x\nname Café\n".as_bytes()), Err(Refused::BadName));
    }

    #[test]
    fn entry_files_are_named_so() {
        assert!(is_entry_file("greet.entry"));
        assert!(!is_entry_file(".entry") && !is_entry_file(".hidden.entry") && !is_entry_file("greet.entry~") && !is_entry_file("greet"));
        assert!(!is_entry_file("a/b.entry"));
    }

    #[test]
    fn the_system_s_entries_are_the_menu_it_always_had() {
        let menu = builtin();
        assert!(menu.skipped.is_empty(), "{:?}", menu.skipped);
        // In the order it always had; named as people say them
        // (ui-polish-1), each with an icon this display has.
        assert_eq!(names(&menu), ["Terminal", "Counter", "Calculator", "Files", "Settings"]);
        let programs: Vec<&str> = menu.entries.iter().map(|e| e.program.as_str()).collect();
        assert_eq!(programs, ["terminal", "counter", "calc", "fileman", "settings"]);
        assert!(menu.entries.iter().all(|e| e.system && e.icon.as_deref().and_then(crate::look::Icon::named).is_some()));
        assert!((1..menu.len()).all(|n| !menu.starts_group(n)), "the system's entries are one group");
    }

    #[test]
    fn the_optional_entries_show_when_their_program_is_there() {
        let all = menu_with(BUILTIN, &[], OPTIONAL, |_| true);
        assert!(all.skipped.is_empty(), "{:?}", all.skipped);
        assert_eq!(all.len(), BUILTIN.len() + OPTIONAL.len());
        // Every one an icon this display has and a group of its own.
        for e in &all.entries[BUILTIN.len()..] {
            assert!(!e.system && e.optional, "{}", e.program);
            assert!(e.icon.as_deref().and_then(crate::look::Icon::named).is_some(), "{}", e.program);
            assert_ne!(e.category, Category::Other, "{}", e.program);
        }
        // By group, then name: the groups in Category's order.
        let groups: Vec<Category> = all.entries[BUILTIN.len()..].iter().map(|e| e.category).collect();
        assert!(groups.windows(2).all(|w| w[0] <= w[1]), "{groups:?}");
        assert!(all.starts_group(BUILTIN.len()));
        assert!(!all.starts_group(0) && !all.starts_group(1));
        // A package's entry in the system's category is still a group of
        // its own after the system's entries.
        let package: &[(&str, &[u8])] = &[("pk.entry", b"program pk\ncategory system\n")];
        let mixed = menu_with(BUILTIN, package, &[], |_| false);
        assert_eq!(mixed.entries[BUILTIN.len()].program, "pk");
        assert!(mixed.starts_group(BUILTIN.len()), "after the system's own");
        // Only those /system/bin lists.
        let some = menu_with(BUILTIN, &[], OPTIONAL, |program| program == "edit" || program == "netsurf");
        assert_eq!(names(&some)[BUILTIN.len()..], ["Editor", "Browser"]);
        assert_eq!(names(&menu_with(BUILTIN, &[], OPTIONAL, |_| false)), names(&builtin()));
        // A package's entry for the program wins, with no line said.
        let packaged: [(&str, &[u8]); 1] = [("ed.entry", b"name My editor\nprogram edit\n")];
        let with = menu_with(BUILTIN, &packaged, OPTIONAL, |program| program == "edit");
        assert!(with.skipped.is_empty(), "{:?}", with.skipped);
        assert_eq!(names(&with)[BUILTIN.len()..], ["My editor"]);
        assert!(!with.entries[BUILTIN.len()].optional);
        // An optional entry with a system's program: never a second.
        let clash = menu_with(BUILTIN, &[], &[("t.entry", "name Shell\nprogram terminal\n")], |_| true);
        assert_eq!(names(&clash), names(&builtin()));
    }

    #[test]
    fn the_optional_list_is_the_directory() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/apps/optional");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        on_disk.sort();
        let mut listed: Vec<String> = OPTIONAL.iter().map(|(file, _)| String::from(*file)).collect();
        listed.sort();
        assert_eq!(on_disk, listed, "gui/apps/optional/ and OPTIONAL differ");
        for (file, text) in OPTIONAL {
            assert_eq!(std::fs::read_to_string(format!("{dir}/{file}")).unwrap(), *text);
            // Named for its program - or, for one that opens a path, for
            // its name (samples.entry, desktop-basics-1).
            let entry = parse(text.as_bytes()).unwrap();
            let stem = if entry.open.is_some() { entry.name.to_ascii_lowercase() } else { entry.program };
            assert_eq!(format!("{stem}.entry"), *file);
        }
    }

    #[test]
    fn the_builtin_list_is_the_directory() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/apps");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap()).filter(|e| e.file_type().unwrap().is_file()).map(|e| e.file_name().into_string().unwrap()).collect();
        on_disk.sort();
        let mut listed: Vec<String> = BUILTIN.iter().map(|(file, _)| String::from(*file)).collect();
        listed.sort();
        assert_eq!(on_disk, listed, "gui/apps/ and BUILTIN differ");
        for (file, text) in BUILTIN {
            assert_eq!(std::fs::read_to_string(format!("{dir}/{file}")).unwrap(), *text);
            assert!(is_entry_file(file));
        }
    }

    #[test]
    fn packages_come_after_sorted_by_name() {
        let packaged: [(&str, &[u8]); 4] = [
            ("zed.entry", b"program zed\n"),
            ("b.entry", b"name paint\nprogram paint\n"),
            ("a.entry", b"name Browse\nprogram browse\n"),
            ("m.entry", b"name clock\nprogram clock\n"),
        ];
        let menu = menu(BUILTIN, &packaged);
        assert!(menu.skipped.is_empty(), "{:?}", menu.skipped);
        assert_eq!(names(&menu), ["Terminal", "Counter", "Calculator", "Files", "Settings", "Browse", "clock", "paint", "zed"]);
        // However the directory listed them.
        let mut reversed = packaged;
        reversed.reverse();
        assert_eq!(super::menu(BUILTIN, &reversed), menu);
    }

    #[test]
    fn duplicates_are_skipped_and_said() {
        let packaged: [(&str, &[u8]); 4] = [
            // The system's terminal, by program: a package cannot take it.
            ("myterm.entry", b"name My terminal\nprogram terminal\n"),
            // The system's name, case ignored, another program.
            ("calc2.entry", b"name CALCULATOR\nprogram evilcalc\n"),
            ("greet.entry", b"program greet\n"),
            ("greet2.entry", b"name Greeter\nprogram greet\n"),
        ];
        let menu = menu(BUILTIN, &packaged);
        assert_eq!(names(&menu), ["Terminal", "Counter", "Calculator", "Files", "Settings", "greet"]);
        assert_eq!(menu.skipped.len(), 3, "{:?}", menu.skipped);
        assert!(menu.skipped.iter().any(|s| s.starts_with("/system/apps/myterm.entry: ") && s.contains("listed already")));
        assert!(menu.skipped.iter().any(|s| s.starts_with("/system/apps/calc2.entry: ")));
        assert!(menu.skipped.iter().any(|s| s.starts_with("/system/apps/greet2.entry: ")));
    }

    #[test]
    fn a_bad_entry_is_skipped_with_a_line_and_the_rest_kept() {
        let packaged: [(&str, &[u8]); 3] = [("bad.entry", b"program greet; reboot\n"), ("empty.entry", b""), ("good.entry", b"program greet\n")];
        let menu = menu(BUILTIN, &packaged);
        assert_eq!(names(&menu).last(), Some(&"greet"));
        assert_eq!(menu.len(), 6);
        assert_eq!(
            menu.skipped,
            [
                format!("/system/apps/bad.entry: {}", Refused::BadProgram),
                format!("/system/apps/empty.entry: {}", Refused::NoProgram),
            ]
        );
        // A bad system entry too (never shipped: the test above).
        let menu = super::menu(&[("broken.entry", "name x\n"), ("t.entry", "program terminal\n")], &[]);
        assert_eq!(names(&menu), ["terminal"]);
        assert_eq!(menu.skipped, [format!("the system's broken.entry: {}", Refused::NoProgram)]);
    }

    #[test]
    fn the_menu_holds_at_most_entries_max() {
        let texts: Vec<(String, String)> = (0..ENTRIES_MAX + 3).map(|n| (format!("p{n:03}.entry"), format!("program p{n:03}\n"))).collect();
        let packaged: Vec<(&str, &[u8])> = texts.iter().map(|(f, t)| (f.as_str(), t.as_bytes())).collect();
        let menu = menu(BUILTIN, &packaged);
        assert_eq!(menu.len(), ENTRIES_MAX);
        assert_eq!(menu.entries[5].program, "p000");
        assert_eq!(menu.skipped.len(), BUILTIN.len() + 3);
        assert!(menu.skipped.iter().all(|s| s.contains("past the")));
    }

    #[test]
    fn the_search_finds_entries_by_name() {
        let menu = menu(BUILTIN, &[("g.entry", b"name Greeter\nprogram greet\n")]);
        let mut search = crate::launcher::Search::new();
        for b in b"gre" {
            search.type_char(*b);
        }
        let found = search.results(&menu.entries);
        assert_eq!(found.iter().map(|&n| menu.entries[n].program.as_str()).collect::<Vec<_>>(), ["greet"]);
        assert_eq!(search.program(&menu.entries, 0), Some(5));
    }

    #[test]
    fn installed_changes_rebuild_the_menu_at_most_once_a_gap_the_last_applied() {
        let mut r = Rebuilds::new(300);
        assert_eq!(r.due(), None);
        assert!(r.changed(1000), "the first change: at once");
        assert_eq!(r.due(), None);
        // A storm: none at once, one held back.
        for now in [1001, 1050, 1200, 1299] {
            assert!(!r.changed(now), "at {now}: inside the gap");
        }
        assert_eq!(r.due(), Some(1300));
        assert!(!r.tick(1299), "not before the gap ends");
        assert!(r.tick(1300), "the held one at the gap's end");
        assert!(!r.tick(1301), "once");
        assert_eq!(r.due(), None);
        // The held rebuild started a new gap.
        assert!(!r.changed(1500));
        assert_eq!(r.due(), Some(1600));
        assert!(r.tick(5000));
        // Quiet for a gap: at once again.
        assert!(r.changed(5300));
        assert!(!r.tick(9999), "nothing held");
    }

    #[test]
    fn the_installed_setting_names_optional_programs_only() {
        let programs = optional_programs();
        assert!(["edit", "netsurf", "wordgrinder", "docread", "sc", "glspin"].iter().all(|p| programs.iter().any(|q| q == p)), "{programs:?}");
        // Untrusted text: only OPTIONAL's programs, each once.
        assert_eq!(read_installed("netsurf, wordgrinder,ls,netsurf,,rm -rf /"), ["netsurf", "wordgrinder"]);
        assert_eq!(read_installed(""), Vec::<String>::new());
        assert_eq!(installed_changed("desktop.installed=sc"), Some(alloc::vec![String::from("sc")]));
        assert_eq!(installed_changed("desktop.chrome-font=sc"), None, "another setting");
        assert_eq!(installed_changed("desktop.installed"), None, "no value");
        let text = installed_setting(&[String::from("edit"), String::from("sc")]);
        assert_eq!(text, "desktop.installed=edit,sc");
        assert_eq!(installed_changed(&text).unwrap(), ["edit", "sc"]);
        // Every program's name fits the setting's value at once.
        assert!(installed_setting(&programs).len() <= 64 + 1 + 256);
        // The console ones say so; the window ones do not.
        let all = menu_with(BUILTIN, &[], OPTIONAL, |_| true);
        let terminal: Vec<&str> = all.entries.iter().filter(|e| e.terminal).map(|e| e.program.as_str()).collect();
        assert!(["wordgrinder", "docread", "sc", "mail"].iter().all(|p| terminal.contains(p)), "{terminal:?}");
        assert!(!terminal.contains(&"netsurf") && !terminal.contains(&"edit"));
    }
    #[test]
    fn the_power_group_is_at_the_foot_of_what_the_menu_shows() {
        let apps = menu_with(BUILTIN, &[], OPTIONAL, |_| true).entries;
        let n = apps.len();
        // Room for all: after the programs, in the menu's order, Shut
        // down last.
        let menu = with_power(apps.clone(), 40, true);
        assert_eq!(menu.len(), n + 4);
        let names: Vec<&str> = menu[n..].iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Lock", "Sleep", "Restart", "Shut down"]);
        assert!(menu[..n] == apps[..], "the programs as they were");
        assert!(starts_group(&menu, n), "a line above the group");
        assert!(!starts_group(&menu, n + 1));
        assert_eq!(menu[n].category.label(), "Power");
        // No suspend on this machine: no Sleep.
        let menu = with_power(apps.clone(), 40, false);
        assert_eq!(menu[n..].iter().map(|e| e.power.unwrap()).collect::<Vec<_>>(), [Power::Lock, Power::Restart, Power::ShutDown]);
        // Not room for all: the group in the last rows shown, the
        // programs past it after it (the search reaches them).
        let menu = with_power(apps.clone(), 10, true);
        assert_eq!(menu.len(), n + 4);
        assert!(menu[6..10].iter().all(|e| e.power.is_some()), "rows 7-10");
        assert!(menu[..6] == apps[..6] && menu[10..] == apps[6..]);
        assert!(starts_group(&menu, 10), "a line after the group too");
        // Fewer rows than the group: the group first.
        let menu = with_power(apps.clone(), 2, true);
        assert!(menu[..4].iter().all(|e| e.power.is_some()));
        // Done again (the room or Sleep changed): one group, not two.
        let again = with_power(with_power(apps.clone(), 10, true), 40, false);
        assert_eq!(again.iter().filter(|e| e.power.is_some()).count(), 3);
        assert_eq!(again.len(), n + 3);
        assert!(again[..n] == apps[..]);
        // An empty menu: the group alone.
        assert_eq!(with_power(Vec::new(), 24, true).len(), 4);
    }

    #[test]
    fn the_power_entries_are_the_displays_not_a_files() {
        for entry in power_entries(true) {
            let power = entry.power.unwrap();
            assert_eq!(entry.name, power.name());
            assert_eq!(entry.program, "", "nothing a LAUNCH carries");
            assert_eq!(entry.icon.as_deref(), Some(power.icon()));
            assert!(!entry.system && !entry.optional && !entry.terminal);
            // The search finds them by their other words too.
            assert!(entry.as_ref().starts_with(power.name()));
        }
        assert!(power_entries(true)[3].as_ref().contains("power off"));
        assert!(power_entries(true)[2].as_ref().contains("reboot"));
        assert!(power_entries(true)[1].as_ref().contains("suspend"));
        // Only what ends the session asks first; Lock is the display's.
        assert_eq!(Power::ALL.map(Power::confirms), [false, false, true, true]);
        assert_eq!(Power::ALL.map(Power::command), [None, Some("suspend"), Some("reboot"), Some("poweroff")]);
        // An entry file cannot make one: no key for it, and "power" is
        // no category of a file's.
        assert_eq!(Category::read("power"), Category::Other);
        let entry = parse(b"name Shut down\nprogram poweroff\ncategory power\npower yes\n").unwrap();
        assert_eq!((entry.power, entry.category), (None, Category::Other));
    }
    #[test]
    fn no_entry_file_may_pose_as_the_power_group() {
        let names = ["Lock", "lock", "SLEEP", "Restart", "shut down", "Shut Down", " Lock"];
        let files: Vec<(String, String)> = names.iter().enumerate().map(|(n, name)| (alloc::format!("fake{n}.entry"), alloc::format!("name {name}\nprogram fake{n}\n"))).collect();
        let packaged: Vec<(&str, &[u8])> = files.iter().map(|(file, text)| (file.as_str(), text.as_bytes())).collect();
        let built = menu(&[("notes.entry", "name Notes\nprogram notes\n")], &packaged);
        assert!(built.entries.iter().all(|e| e.program == "notes"), "{:?}", built.entries);
        let refused = built.skipped.iter().filter(|why| why.contains("the power group's own name")).count();
        // " Lock" is trimmed by the parser or here: either way refused.
        assert_eq!(refused + usize::from(built.entries.iter().any(|e| e.name.trim() == "Lock")), names.len(), "{:?}", built.skipped);
        // Its icons are let go, the entry kept; another word is fine.
        let built = menu(&[], &[("bat.entry", b"name Battery\nprogram battery\nicon power\n"), ("dim.entry", b"name Dim\nprogram dim\nicon sleep\n"), ("locker.entry", b"name Locker\nprogram locker\nicon notes\n")]);
        let icons: Vec<(&str, Option<&str>)> = built.entries.iter().map(|e| (e.name.as_str(), e.icon.as_deref())).collect();
        assert_eq!(icons, [("Battery", None), ("Dim", None), ("Locker", Some("notes"))]);
        assert_eq!(built.skipped.iter().filter(|why| why.contains("the power group's own: not shown")).count(), 2);
        // And with the group added, each power name is there once - the
        // group's.
        let rows = with_power(built.entries, 15, true);
        for power in Power::ALL {
            assert_eq!(rows.iter().filter(|e| e.name.eq_ignore_ascii_case(power.name())).count(), 1, "{power:?}");
            assert_eq!(rows.iter().filter(|e| e.icon.as_deref() == Some(power.icon())).count(), 1, "{power:?}");
        }
    }

    #[test]
    fn an_entry_may_open_a_path_in_place_of_a_program() {
        let entry = parse(b"name Samples\nopen /Samples\nicon files\ncategory accessories\n").unwrap();
        assert_eq!((entry.name.as_str(), entry.program.as_str(), entry.open.as_deref()), ("Samples", "", Some("/Samples")));
        assert_eq!(entry.key(), "/Samples");
        assert_eq!(entry.category, Category::Accessories);
        assert!(!entry.terminal);
        // One or the other; named; a path a LAUNCH carries.
        assert_eq!(parse(b"name S\nopen /Samples\nprogram fileman\n"), Err(Refused::Both));
        assert_eq!(parse(b"open /Samples\n"), Err(Refused::BadName));
        for bad in ["Samples", "/", "/a b", "/a'b", "/a/../etc", "/a/./b", "/a//b", "/a\\b"] {
            assert_eq!(parse(alloc::format!("name S\nopen {bad}\n").as_bytes()), Err(Refused::BadOpen), "{bad:?}");
        }
        let long = alloc::format!("/{}", "a".repeat(OPEN_MAX));
        assert!(!open_is_valid(&long) && open_is_valid(&long[..OPEN_MAX]));
        assert_eq!(parse(b"name S\nopen /a\nopen /b\n"), Err(Refused::Twice("open")));
        // The optional Samples: listed where the folder is, by its path;
        // a second entry opening the same path is a duplicate.
        assert!(optional_programs().iter().any(|key| key == "/Samples"));
        assert_eq!(read_installed("/Samples,netsurf,/etc"), ["/Samples", "netsurf"]);
        let with = menu_with(BUILTIN, &[("dup.entry", b"name More samples\nopen /Samples\n")], OPTIONAL, |key| key == "/Samples");
        assert_eq!(with.entries.iter().filter(|e| e.open.is_some()).count(), 1);
        assert_eq!(with.entries.iter().find(|e| e.open.is_some()).unwrap().name, "More samples", "the package's is kept");
        let without = menu_with(BUILTIN, &[], OPTIONAL, |_| false);
        assert!(without.entries.iter().all(|e| e.open.is_none()), "no folder, no entry");
        let shown = menu_with(BUILTIN, &[], OPTIONAL, |key| key == "/Samples");
        assert!(shown.entries.iter().any(|e| e.name == "Samples"));
    }

    /// pkg::publishers::entry_program (publishers-1) reads a publisher's
    /// entry as `parse` does, only tighter: whatever it takes, `parse`
    /// takes too, with the same program and name. Fuzzed as the packs
    /// are: good entries mutated, and random ones.
    #[test]
    fn entry_program_is_gui_s() {
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let bases: [&[u8]; 4] = [b"name Hello\nprogram hello\nicon app\ncategory games\n", b"program hello\n", b"# c\n  program\thello \nterminal yes\nname  Hi There \n", b"program hello\nopen /x\n"];
        let alphabet = b"name program icon category terminal open hello mnt Editor #\n\t\r \x00\x1b\xff\xc3\xa9/-";
        let mut taken = 0;
        for round in 0..20_000 {
            let mut bytes = bases[round % bases.len()].to_vec();
            match next() % 4 {
                0 => {
                    for _ in 0..1 + next() % 3 {
                        let at = (next() as usize) % bytes.len();
                        bytes[at] = alphabet[(next() as usize) % alphabet.len()];
                    }
                }
                1 => {
                    let at = (next() as usize) % (bytes.len() + 1);
                    let piece: Vec<u8> = (0..1 + next() % 10).map(|_| alphabet[(next() as usize) % alphabet.len()]).collect();
                    bytes.splice(at..at, piece);
                }
                2 => bytes.truncate((next() as usize) % (bytes.len() + 1)),
                _ => bytes = (0..next() % 80).map(|_| alphabet[(next() as usize) % alphabet.len()]).collect(),
            }
            if let Some((program, name)) = pkg::publishers::entry_program(&bytes) {
                taken += 1;
                let entry = parse(&bytes).unwrap_or_else(|why| panic!("{:?}: taken by pkg, refused by gui ({why})", String::from_utf8_lossy(&bytes)));
                assert_eq!(entry.program, program, "{:?}", String::from_utf8_lossy(&bytes));
                assert_eq!(entry.name, name.unwrap_or(program), "{:?}", String::from_utf8_lossy(&bytes));
                assert!(entry.open.is_none());
            }
        }
        assert!(taken > 100, "{taken}");
    }
}
