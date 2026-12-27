//! The file chooser (K279, chooser-1): what it decides, tested on the
//! host. The `chooser` service shows it and does the files; the display
//! carries the requests (`display.rs`); `taaj::app` asks.
//!
//! **Why a process of its own:** an application asks for a file and gets
//! one open file - the one the user picked in the chooser's window - and
//! nothing else: not a path, not a directory, not the file service. The
//! chooser has the files; the application need not.
//!
//! The way a choice goes:
//! 1. The application sends its window's `Request::Choose` (window
//!    request 16): open or save, a title, and for a save a suggested
//!    name - a plain name (`plain_name`), never a path. Where the chooser
//!    starts is its own choice (the last folder used), not the
//!    application's.
//! 2. The display checks it (one choice per window at a time, the name
//!    plain), makes a channel for this choice, and passes one end to the
//!    chooser service with `Forward` - the window's number, so the
//!    chooser can say whose request it is.
//! 3. The chooser opens its window on that channel - so the display
//!    knows that window is the chooser's, and lets nothing but the user's
//!    own keys and clicks into it (no input method's text, no drop).
//! 4. The user picks. The chooser opens the file at the file service -
//!    to read for open; for a save `NAME.saving`, to write, emptied - and
//!    sends `CHOSEN` (display message 27, `Chosen`) with that file's
//!    channel and its name. The display passes them to the application as
//!    `Event::Chosen` (window event 21).
//! 5. For a save, the application writes, then says `Request::Done`
//!    (window request 17); the display passes `DONE` on; the chooser
//!    renames `NAME.saving` over NAME (TaajFS: one commit, paint-1). A
//!    save the application gives up (`Done(false)`), or a window closed or
//!    an application ended before it is done (`ABANDONED`, or the channel
//!    closed), leaves NAME as it was and removes `NAME.saving`.

use alloc::string::String;
use alloc::vec::Vec;

/// The longest name the chooser takes or suggests, in bytes.
pub const NAME_MAX: usize = 64;
/// The longest path it goes to, and how deep.
pub const PATH_MAX: usize = 255;
pub const DEPTH_MAX: usize = 16;
/// The most entries of a folder it lists: the rest are not shown (and
/// the window says so).
pub const ENTRIES_MAX: usize = 1000;
/// The longest title an application gives the chooser's window.
pub const TITLE_MAX: usize = 48;
/// What the name being saved is written as first.
pub const SAVING: &str = ".saving";

/// Display message 27, `abi::display::CHOSEN` (the display checks the two
/// agree): the chooser's answer, on the choice's channel.
pub const CHOSEN: u8 = 27;
/// On the chooser service's channel, from the display: a choice to show.
pub const FORWARD: u8 = 1;
/// On the choice's channel, from the display: the application is done
/// with a save (1: keep it, 0: give it up).
pub const DONE: u8 = 2;
/// On the choice's channel, from the display: the application's window
/// closed before it was done.
pub const ABANDONED: u8 = 3;
/// On the chooser service's channel, from the display: a choice to show
/// with the kinds of file the application takes (K279, small-power-1).
pub const FORWARD_KINDS: u8 = 4;

/// The most kinds one choice names, and the longest kind: an extension
/// without its dot (K279, small-power-1).
pub const KINDS_MAX: usize = 8;
pub const KIND_MAX: usize = 8;
/// The longest kinds' text: KINDS_MAX kinds and the commas between.
pub const KINDS_TEXT_MAX: usize = KINDS_MAX * (KIND_MAX + 1) - 1;

/// The kinds of file an application takes (K279's extension rules,
/// small-power-1): `png` or `png,jpg,jpeg` - extensions without their
/// dot, comma-separated, each 1 to KIND_MAX ASCII letters and digits,
/// at most KINDS_MAX, lower case (a file's own may be any case). Empty:
/// any file.
pub fn kinds_valid(kinds: &str) -> bool {
    kinds.is_empty()
        || (kinds.len() <= KINDS_TEXT_MAX
            && kinds.split(',').count() <= KINDS_MAX
            && kinds.split(',').all(|kind| (1..=KIND_MAX).contains(&kind.len()) && kind.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())))
}

/// Whether `name` is of one of `kinds` (valid ones, `kinds_valid`): its
/// extension - after its last dot, which is not its first character -
/// one of them, in any case. Any name is, for no kinds.
pub fn of_kind(name: &str, kinds: &str) -> bool {
    if kinds.is_empty() {
        return true;
    }
    match name.rfind('.') {
        Some(at) if at > 0 => kinds.split(',').any(|kind| name[at + 1..].eq_ignore_ascii_case(kind)),
        _ => false,
    }
}

/// The name a save is written as (K279's extension rules): `name` if it
/// is of one of `kinds` already; else `name` with the first kind added
/// (`picture` saved as `picture.png`, `notes.txt` as `notes.txt.png` -
/// the application writes a PNG whatever it is called, and a name that
/// says otherwise would mislead the next program to open it). None if
/// that is no plain name (too long).
pub fn with_kind(name: &str, kinds: &str) -> Option<String> {
    if of_kind(name, kinds) {
        return plain_name(name).then(|| String::from(name));
    }
    let first = kinds.split(',').next().unwrap_or("");
    // A name ending in dots gets one, not two: `picture.` is picture.png.
    // Dots alone are no name.
    let base = name.trim_end_matches('.');
    if base.is_empty() {
        return None;
    }
    let named = alloc::format!("{base}.{first}");
    plain_name(&named).then_some(named)
}

/// How a choice ended, as `Chosen` and `Event::Chosen` carry it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    /// The user picked: a file comes with it.
    Picked = 0,
    /// The user closed the chooser, or pressed Escape.
    Cancelled = 1,
    /// The chooser could not serve the choice: no window for it, too
    /// many saves waiting, or the chooser ended. (A file picked that
    /// could not be opened is said in the chooser's window, and the
    /// choice goes on - k279-chooser-1; before, it was Failed.)
    Failed = 2,
    /// The display refused the request: one is open for this window, the
    /// name is not plain, or there is no chooser.
    Refused = 3,
}

impl Status {
    pub fn from_byte(byte: u8) -> Option<Status> {
        [Status::Picked, Status::Cancelled, Status::Failed, Status::Refused].into_iter().find(|s| *s as u8 == byte)
    }
}

/// A name a file may have: 1 to NAME_MAX bytes of UTF-8, no `/`, no
/// control character, not `.` or `..`, and not one of the chooser's own
/// `.saving` names - so an application's suggestion can never point
/// anywhere but at a file in the folder the user chose.
pub fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME_MAX
        && name != "."
        && name != ".."
        && !name.ends_with(SAVING)
        && !name.chars().any(|c| c == '/' || c.is_control())
}

/// `name` in `folder` ("" is the top), if the path is not too long or
/// too deep.
pub fn join(folder: &str, name: &str) -> Option<String> {
    if !plain_name(name) {
        return None;
    }
    let path = if folder.is_empty() { String::from(name) } else { alloc::format!("{folder}/{name}") };
    (path.len() <= PATH_MAX && path.split('/').count() <= DEPTH_MAX).then_some(path)
}

/// The folder `folder` is in ("" for one at the top, and for the top).
pub fn parent(folder: &str) -> &str {
    folder.rfind('/').map_or("", |at| &folder[..at])
}

/// The display's request to the chooser service: FORWARD, the window
/// (u32 LE), save (0 or 1), the title's length, the title, the name. The
/// choice's channel comes with it. With kinds (K279, small-power-1):
/// FORWARD_KINDS, the same, but the name's length before the name and
/// the kinds after it (`kinds_valid`, not empty) - a choice without
/// kinds is still sent as FORWARD.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Forward<'a> {
    pub window: u32,
    pub save: bool,
    pub title: &'a str,
    pub name: &'a str,
    /// The kinds of file the application takes; empty: any.
    pub kinds: &'a str,
}

impl<'a> Forward<'a> {
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let (title, name, kinds) = (self.title.as_bytes(), self.name.as_bytes(), self.kinds.as_bytes());
        if title.len() > TITLE_MAX || name.len() > NAME_MAX || !kinds_valid(self.kinds) {
            return None;
        }
        let with_kinds = !kinds.is_empty();
        let length = 7 + title.len() + name.len() + if with_kinds { 1 + kinds.len() } else { 0 };
        let out = out.get_mut(..length)?;
        out[0] = if with_kinds { FORWARD_KINDS } else { FORWARD };
        out[1..5].copy_from_slice(&self.window.to_le_bytes());
        out[5] = u8::from(self.save);
        out[6] = title.len() as u8;
        out[7..7 + title.len()].copy_from_slice(title);
        let rest = &mut out[7 + title.len()..];
        if with_kinds {
            rest[0] = name.len() as u8;
            rest[1..1 + name.len()].copy_from_slice(name);
            rest[1 + name.len()..].copy_from_slice(kinds);
        } else {
            rest.copy_from_slice(name);
        }
        Some(length)
    }

    pub fn decode(bytes: &'a [u8]) -> Option<Forward<'a>> {
        let [first @ (FORWARD | FORWARD_KINDS), a, b, c, d, save, title_length, rest @ ..] = bytes else { return None };
        let (title, rest) = rest.split_at_checked(usize::from(*title_length))?;
        let (name, kinds) = if *first == FORWARD_KINDS {
            let (length, rest) = rest.split_first()?;
            let (name, kinds) = rest.split_at_checked(usize::from(*length))?;
            let kinds = core::str::from_utf8(kinds).ok()?;
            if kinds.is_empty() {
                return None; // kinds, or FORWARD
            }
            (name, kinds)
        } else {
            (rest, "")
        };
        let (title, name) = (core::str::from_utf8(title).ok()?, core::str::from_utf8(name).ok()?);
        if *save > 1 || title.len() > TITLE_MAX || (!name.is_empty() && !plain_name(name)) || (*save == 1 && name.is_empty()) || !kinds_valid(kinds) {
            return None;
        }
        Some(Forward { window: u32::from_le_bytes([*a, *b, *c, *d]), save: *save == 1, title, name, kinds })
    }
}

/// The chooser's answer: CHOSEN, the status, and the name picked (empty
/// unless picked). A picked one brings the file's channel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Chosen<'a> {
    pub status: Status,
    pub name: &'a str,
}

impl<'a> Chosen<'a> {
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let name = self.name.as_bytes();
        if name.len() > NAME_MAX {
            return None;
        }
        let out = out.get_mut(..2 + name.len())?;
        out[0] = CHOSEN;
        out[1] = self.status as u8;
        out[2..].copy_from_slice(name);
        Some(2 + name.len())
    }

    pub fn decode(bytes: &'a [u8]) -> Option<Chosen<'a>> {
        let [CHOSEN, status, name @ ..] = bytes else { return None };
        let status = Status::from_byte(*status)?;
        let name = core::str::from_utf8(name).ok()?;
        let fits = if status == Status::Picked { plain_name(name) } else { name.is_empty() };
        fits.then_some(Chosen { status, name })
    }
}

/// A key, as far as the chooser cares.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Up,
    Down,
    Enter,
    Backspace,
    Escape,
    Char(char),
}

/// What a key asked for.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Outcome {
    /// Nothing to do but draw again.
    Drawn,
    /// List this folder (and `set_entries` with what is in it).
    Go(String),
    /// The user picked this path - for a save, confirmed if it was there.
    Pick(String),
    /// Closed without a pick.
    Cancel,
}

/// One entry of a folder.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Entry {
    pub name: String,
    pub folder: bool,
}

/// An entry as a folder's listing names it (the file service's kinds).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Listed {
    File,
    Folder,
    /// A symbolic link: a folder or a file as what it leads to says.
    Link,
}

/// What the chooser walks through: its own files (the service), or a
/// tree of the tests' own. Every path is from the top of the chooser's
/// files, as `Browser`'s folders are.
pub trait Folders {
    /// `folder`'s entries with plain names (`plain_name`: the others are
    /// never shown), unsorted - at most `max` + 1 of them, so that one
    /// more says there are more - or why it cannot be listed.
    fn list(&mut self, folder: &str, max: usize) -> Result<Vec<(String, Listed)>, String>;
    /// Whether the link `path` leads to a folder (true) or a file
    /// (false); None if it leads nowhere that can be reached - a link
    /// to nothing, a loop, or a place not readable.
    fn is_folder(&mut self, path: &str) -> Option<bool>;
}

/// A listing as the browser shows it (k279-chooser-1): each link a
/// folder or a file as what it leads to, asked of `is_folder` - one
/// question a link, and a listing has at most ENTRIES_MAX + 1 entries
/// (`Folders::list`), so a folder of links costs no more. A link that leads nowhere
/// is shown as a file: picking it says why in the window.
///
/// Before, a link was listed as a file whatever it led to: a link to a
/// folder could not be entered, and picking it opened a folder, which
/// ended the whole choice Failed.
///
/// **Why this widens nothing:** the chooser never follows a link
/// itself. It asks its own files, which follow links within what they
/// reach (a session's chooser: its user's view); a link out of that
/// view leads nowhere for it, and is shown as a file that cannot be
/// opened. And a path through links is still a plain path within
/// PATH_MAX and DEPTH_MAX (`join`), so a loop of links (`a` to `.`) is
/// walked at most DEPTH_MAX deep.
pub fn resolve(folder: &str, listing: Vec<(String, Listed)>, mut is_folder: impl FnMut(&str) -> Option<bool>) -> Vec<(String, bool)> {
    listing
        .into_iter()
        .filter(|(name, _)| plain_name(name))
        .map(|(name, listed)| {
            let folder_too = match listed {
                Listed::Folder => true,
                Listed::File => false,
                Listed::Link => join(folder, &name).and_then(|path| is_folder(&path)).unwrap_or(false),
            };
            (name, folder_too)
        })
        .collect()
}

/// The chooser's window's state: the folder shown, its entries (folders
/// first, then by name), the one selected, and for a save the name typed
/// and whether replacing a file is being asked.
pub struct Browser {
    pub save: bool,
    pub folder: String,
    pub entries: Vec<Entry>,
    /// More entries than ENTRIES_MAX: the rest not shown.
    pub cut: bool,
    pub selected: usize,
    /// For a save: the name being typed. For an open: the letters typed
    /// so far, the first entry they begin selected (cleared by the
    /// arrows and by another folder).
    pub name: String,
    /// For a save: replacing this path was asked (Enter or `y` again
    /// replaces it; Escape or `n` goes back).
    pub asking: Option<String>,
    /// What went wrong at the last step, shown in the window until the
    /// next key (k279-chooser-1): a folder that cannot be listed, a file
    /// that cannot be opened or written. Before, the first ended the
    /// step with a line in the log only - the window looked as if the
    /// key did nothing - and the second ended the whole choice Failed,
    /// so one unreadable file in a folder threw the user out of the
    /// chooser and the application had to ask again.
    pub note: Option<String>,
    /// The kinds of file the application takes (K279's extension rules,
    /// small-power-1; `kinds_valid`): only files of them are listed, and
    /// a save's name gets the first kind's extension when it has none of
    /// them. Empty: any file.
    pub kinds: String,
}

impl Browser {
    /// A browser at `folder`; for a save, `name` suggested.
    pub fn new(save: bool, folder: &str, name: &str) -> Browser {
        let name = if save && plain_name(name) { String::from(name) } else { String::new() };
        Browser { save, folder: String::from(folder), entries: Vec::new(), cut: false, selected: 0, name, asking: None, note: None, kinds: String::new() }
    }

    /// The same, taking only files of `kinds` (K279, small-power-1) -
    /// set before the first folder is listed. Kinds that are not valid
    /// are taken as none (the display and the chooser's decode refuse
    /// them before this).
    pub fn of_kinds(mut self, kinds: &str) -> Browser {
        if kinds_valid(kinds) {
            self.kinds = String::from(kinds);
        }
        self
    }

    /// Goes to `folder` through `folders` (k279-chooser-1): listed, its
    /// links shown as what they lead to, and shown - true. If it cannot
    /// be listed (not there, not a folder, not readable: permission
    /// denied), the browser stays where it was and says why in its note -
    /// false. The walk the chooser service does, and the host tests do
    /// with a tree of their own.
    pub fn go(&mut self, folders: &mut impl Folders, folder: &str) -> bool {
        match folders.list(folder, ENTRIES_MAX) {
            Ok(listing) => {
                // At most ENTRIES_MAX + 1 entries: set_entries keeps the
                // first ENTRIES_MAX and says it cut the rest.
                let entries = resolve(folder, listing, |path| folders.is_folder(path));
                self.folder = String::from(folder);
                self.set_entries(entries);
                self.note = None;
                true
            }
            Err(why) => {
                self.note = Some(alloc::format!("/{folder} cannot be opened: {why}"));
                false
            }
        }
    }

    /// A pick the chooser could not open (to read, or for a save to
    /// write beside): said in the window, and the choice goes on - the
    /// user picks another, or cancels (k279-chooser-1).
    pub fn not_picked(&mut self, path: &str, why: &str) {
        self.note = Some(alloc::format!("/{path} cannot be {}: {why}", if self.save { "written" } else { "opened" }));
    }

    /// The folder's entries, as listed: sorted, folders first, at most
    /// ENTRIES_MAX; names that are not plain (and `.saving` ones) left
    /// out. The entry `..` leads up, except at the top.
    pub fn set_entries(&mut self, listed: impl IntoIterator<Item = (String, bool)>) {
        let mut entries: Vec<Entry> = Vec::new();
        self.cut = false;
        for (name, folder) in listed {
            // A file of no kind the application takes is not shown, nor
            // counted towards the ENTRIES_MAX listed.
            if !plain_name(&name) || (!folder && !of_kind(&name, &self.kinds)) {
                continue;
            }
            if entries.len() == ENTRIES_MAX {
                self.cut = true;
                break;
            }
            entries.push(Entry { name, folder });
        }
        entries.sort_by(|a, b| b.folder.cmp(&a.folder).then_with(|| a.name.cmp(&b.name)));
        if !self.folder.is_empty() {
            entries.insert(0, Entry { name: String::from(".."), folder: true });
        }
        self.entries = entries;
        self.selected = 0;
        if !self.save {
            self.name.clear();
        }
    }

    fn exists(&self, name: &str) -> bool {
        self.entries.iter().any(|e| !e.folder && e.name == name)
    }

    /// A key, from the user (the display lets nothing else reach the
    /// chooser's window).
    pub fn key(&mut self, key: Key) -> Outcome {
        // A note is read by the next key.
        self.note = None;
        if let Some(path) = self.asking.clone() {
            return match key {
                Key::Enter | Key::Char('y' | 'Y') => {
                    self.asking = None;
                    Outcome::Pick(path)
                }
                Key::Escape | Key::Char('n' | 'N') => {
                    self.asking = None;
                    Outcome::Drawn
                }
                _ => Outcome::Drawn,
            };
        }
        match key {
            Key::Escape => Outcome::Cancel,
            Key::Up => {
                if !self.save {
                    self.name.clear();
                }
                self.selected = self.selected.saturating_sub(1);
                self.copy_selected();
                Outcome::Drawn
            }
            Key::Down => {
                if !self.save {
                    self.name.clear();
                }
                if self.selected + 1 < self.entries.len() {
                    self.selected += 1;
                }
                self.copy_selected();
                Outcome::Drawn
            }
            Key::Backspace if !self.name.is_empty() => {
                self.name.pop();
                Outcome::Drawn
            }
            Key::Backspace => self.up(),
            Key::Char(c) if self.save && !c.is_control() => {
                if self.name.len() + c.len_utf8() <= NAME_MAX {
                    self.name.push(c);
                }
                Outcome::Drawn
            }
            // An open: to the first entry that begins with what is typed.
            Key::Char(c) if !c.is_control() => {
                self.name.push(c);
                if let Some(at) = self.entries.iter().position(|e| e.name.starts_with(self.name.as_str())) {
                    self.selected = at;
                }
                Outcome::Drawn
            }
            Key::Char(_) => Outcome::Drawn,
            Key::Enter => self.enter(),
        }
    }

    /// For a save, the file selected is the name to save as.
    fn copy_selected(&mut self) {
        if let Some(entry) = self.entries.get(self.selected).filter(|e| self.save && !e.folder) {
            self.name = entry.name.clone();
        }
    }

    fn up(&mut self) -> Outcome {
        if self.folder.is_empty() {
            return Outcome::Drawn;
        }
        Outcome::Go(String::from(parent(&self.folder)))
    }

    fn enter(&mut self) -> Outcome {
        // A folder selected (in a save, while no name is typed, or the
        // name is the folder's): into it.
        let selected = self.entries.get(self.selected).cloned();
        if let Some(entry) = &selected {
            if entry.folder && (!self.save || self.name.is_empty() || self.name == entry.name) {
                if entry.name == ".." {
                    return self.up();
                }
                return match join(&self.folder, &entry.name) {
                    Some(path) => Outcome::Go(path),
                    None => Outcome::Drawn,
                };
            }
        }
        if self.save {
            if !plain_name(&self.name) {
                return Outcome::Drawn; // nothing, or a path: no name to save as
            }
            // The extension rules (small-power-1): saved under a name of
            // a kind the application writes - its extension added if it
            // has none of them, shown in the name field.
            let Some(named) = with_kind(&self.name, &self.kinds) else {
                self.note = Some(alloc::format!("{} with its extension is too long a name", self.name));
                return Outcome::Drawn;
            };
            self.name = named;
            let Some(path) = join(&self.folder, &self.name) else { return Outcome::Drawn };
            if self.entries.iter().any(|e| e.folder && e.name == self.name) {
                return Outcome::Drawn; // a folder's name: not a file to save over
            }
            if self.exists(&self.name) {
                self.asking = Some(path);
                return Outcome::Drawn;
            }
            return Outcome::Pick(path);
        }
        match selected {
            Some(entry) if !entry.folder => join(&self.folder, &entry.name).map_or(Outcome::Drawn, Outcome::Pick),
            _ => Outcome::Drawn,
        }
    }
}

/// What the chooser does with a save's `NAME.saving` when the choice
/// ends: renamed over NAME only when the application said it is done
/// and keeps it; removed in every other case.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ending {
    Rename,
    Remove,
}

/// The message that ended a save (None: the channel closed - the display
/// or the application went): what to do with `NAME.saving`.
pub fn ending(message: Option<&[u8]>) -> Ending {
    match message {
        Some([DONE, 1]) => Ending::Rename,
        _ => Ending::Remove,
    }
}

/// A folder named to the chooser from outside it - a session's chooser's
/// argument (its user's home), or the home in the session file
/// (`MachineStart`): a plain path from the top, as `Browser`'s folders
/// are. Not empty, no `/` first, no empty, `.` or `..` part, within
/// PATH_MAX and DEPTH_MAX. Only a starting folder: what the chooser can
/// reach is its files, whatever it is named.
pub fn plain_folder(folder: &str) -> bool {
    folder.len() <= PATH_MAX && folder.split('/').count() <= DEPTH_MAX && folder.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Where the machine's chooser starts a choice (chooser-admin-1, K279):
/// in an administrator's home when their session is new to it, and
/// otherwise in the folder last used.
///
/// The machine's chooser serves only windows of the machine's door
/// (chooser-session-2): init's programs and administrators' sessions.
/// The display routes by door, and every administrator's session has
/// the same one, so neither the display nor the chooser can tell whose
/// window asks. What the chooser has is the session file the log-in
/// writes at each session's start (`users::session`, read by hibernate
/// too): the last to log in, administrator or user. Only an
/// administrator's home is taken from it - a user's windows never
/// reach this chooser, and a user's home is no folder for an
/// administrator to start in.
///
/// **A starting folder, never a view.** The machine's chooser chooses
/// through the whole disk whatever the file says, and only windows that
/// already have the whole disk reach it; so a file damaged, stale or
/// naming another administrator moves where a choice starts, and
/// nothing it can reach. chooser-session-1's over-grant was the file
/// deciding a *view*; that is not brought back.
///
/// **Two administrators at once** share this chooser, as they share the
/// machine's door: the next choice after one logs in starts in that
/// one's home - the latest to log in, as the file says - and every later
/// one in the folder last used, by either.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MachineStart {
    /// The administrator's home last started in, while the file still
    /// names that session: a different one, or the same after a session
    /// of anyone else (or none) in between, starts in its home again.
    home: Option<String>,
}

impl MachineStart {
    /// A choice is about to be served: `session` is what the session
    /// file says now (an administrator, true, or a user, and their home;
    /// None for nobody logged in, or the file not one). `last`, the
    /// folder the choice starts in, is moved to an administrator's home
    /// the first time their session is seen; left alone otherwise.
    pub fn choice(&mut self, session: Option<(bool, &str)>, last: &mut String) {
        match session {
            Some((true, home)) if plain_folder(home) => {
                if self.home.as_deref() != Some(home) {
                    *last = String::from(home);
                    self.home = Some(String::from(home));
                }
            }
            _ => self.home = None,
        }
    }
}

/// What a window does with the handles of a message it received, if
/// the message is the chooser's answer (`protocol::Event::Chosen`):
/// Some((file, rest)) - `file` the picked file's handle, to keep in place
/// of the one kept before (which is closed: a pick never taken is not
/// kept past the next answer, whatever it says), `rest` the handles left
/// to close. Only a Picked answer's first handle is a file; any other
/// answer, and a Picked one with no handle, keeps none - so an old pick
/// is never handed out as a new one's (k275-chooser-1). None for any
/// other message.
pub fn chosen_handles<'a, H: Copy>(event: Option<&crate::protocol::Event>, handles: &'a [H]) -> Option<(Option<H>, &'a [H])> {
    match (event?, handles) {
        (crate::protocol::Event::Chosen { status: Status::Picked, .. }, [file, rest @ ..]) => Some((Some(*file), rest)),
        (crate::protocol::Event::Chosen { .. }, _) => Some((None, handles)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    #[test]
    fn a_window_keeps_only_the_last_picks_file() {
        use crate::protocol::Event;
        let picked = Event::Chosen { status: Status::Picked, name: "a" };
        assert_eq!(chosen_handles(Some(&picked), &[7u64, 8]), Some((Some(7), &[8u64][..])), "the first handle is the file");
        assert_eq!(chosen_handles(Some(&picked), &[] as &[u64]), Some((None, &[][..])), "picked with no file: nothing kept, not the old one");
        for status in [Status::Cancelled, Status::Failed, Status::Refused] {
            let answer = Event::Chosen { status, name: "" };
            assert_eq!(chosen_handles(Some(&answer), &[9u64]), Some((None, &[9u64][..])), "{status:?}: nothing kept, the handle closed");
            assert_eq!(chosen_handles(Some(&answer), &[] as &[u64]), Some((None, &[][..])), "{status:?}: an old pick let go");
        }
        assert_eq!(chosen_handles(Some(&Event::Redraw), &[9u64]), None, "not an answer: the kept file stays");
        assert_eq!(chosen_handles(None, &[9u64]), None);
    }

    #[test]
    fn only_plain_names_are_names() {
        for good in ["picture.png", "a", "Grüße.txt", "with space", ".hidden"] {
            assert!(plain_name(good), "{good}");
        }
        let long = "x".repeat(NAME_MAX + 1);
        for bad in ["", ".", "..", "a/b", "/etc", "../up", "tab\there", "nl\n", "x.saving", long.as_str()] {
            assert!(!plain_name(bad), "{bad:?}");
        }
        assert_eq!(join("", "a"), Some("a".to_string()));
        assert_eq!(join("docs/pics", "a.png"), Some("docs/pics/a.png".to_string()));
        assert_eq!(join("docs", "../etc"), None);
        let deep = ["d"; DEPTH_MAX].join("/");
        assert_eq!(join(&deep, "f"), None);
        assert_eq!(parent("docs/pics"), "docs");
        assert_eq!(parent("docs"), "");
        assert_eq!(parent(""), "");
    }

    #[test]
    fn typing_in_an_open_goes_to_the_name() {
        let mut b = Browser::new(false, "", "ignored.png");
        assert_eq!(b.name, "");
        b.set_entries([("pics".to_string(), true), ("picture.png".to_string(), false), ("a.txt".to_string(), false), ("pict".to_string(), false)]);
        // pics/, a.txt, pict, picture.png
        for c in "pictu".chars() {
            assert_eq!(b.key(Key::Char(c)), Outcome::Drawn);
        }
        assert_eq!(b.entries[b.selected].name, "picture.png");
        assert_eq!(b.key(Key::Enter), Outcome::Pick("picture.png".to_string()));
        // Nothing that begins so: the selection stays.
        b.key(Key::Char('z'));
        assert_eq!(b.entries[b.selected].name, "picture.png");
        // Backspace takes a letter off first; the arrows start again.
        b.key(Key::Backspace);
        assert_eq!(b.name, "pictu");
        b.key(Key::Up);
        assert_eq!(b.name, "");
        assert_eq!(b.entries[b.selected].name, "pict");
        // Another folder: nothing typed.
        b.key(Key::Char('p'));
        b.set_entries([("x".to_string(), false)]);
        assert_eq!(b.name, "");
    }

    #[test]
    fn the_kinds_of_file_an_application_takes() {
        // K279's extension rules (small-power-1).
        for good in ["", "png", "png,jpg,jpeg", "mp3", "12345678", "a,b,c,d,e,f,g,h"] {
            assert!(kinds_valid(good), "{good:?}");
        }
        for bad in ["PNG", ".png", "png,", ",png", "png,,jpg", "p g", "123456789", "a,b,c,d,e,f,g,h,i", "pn/g", "ü"] {
            assert!(!kinds_valid(bad), "{bad:?}");
        }
        assert!(of_kind("a.png", "png") && of_kind("A.PNG", "png") && of_kind("x.jpeg", "png,jpg,jpeg"));
        assert!(!of_kind("a.png.txt", "png") && !of_kind("png", "png") && !of_kind(".png", "png") && !of_kind("a.pn", "png"));
        assert!(of_kind("anything", "") && of_kind("a.txt", ""));
        assert_eq!(with_kind("pic", "png").as_deref(), Some("pic.png"));
        assert_eq!(with_kind("pic.", "png").as_deref(), Some("pic.png"), "one dot, not two");
        assert_eq!(with_kind("pic..", "png,jpg").as_deref(), Some("pic.png"));
        assert_eq!(with_kind("..", "png"), None);
        assert_eq!(with_kind("pic.PNG", "png").as_deref(), Some("pic.PNG"));
        assert_eq!(with_kind("notes.txt", "png,jpg").as_deref(), Some("notes.txt.png"));
        assert_eq!(with_kind("x", "").as_deref(), Some("x"));
        // Too long with its extension: none.
        let long = "x".repeat(NAME_MAX - 3);
        assert_eq!(with_kind(&long, "png"), None);
        assert_eq!(with_kind(&"x".repeat(NAME_MAX - 4), "png").map(|n| n.len()), Some(NAME_MAX));
        // Kinds that are not valid: never sent, never taken.
        let mut out = [0u8; 200];
        assert_eq!(Forward { window: 1, save: false, title: "t", name: "", kinds: "PNG" }.encode(&mut out), None);
        let n = Forward { window: 1, save: false, title: "t", name: "", kinds: "png" }.encode(&mut out).unwrap();
        assert_eq!(out[0], FORWARD_KINDS);
        let mut bytes = out[..n].to_vec();
        bytes.extend_from_slice(b",/x");
        assert_eq!(Forward::decode(&bytes), None);
        // FORWARD_KINDS with no kinds, or a name's length past the end.
        assert_eq!(Forward::decode(&[FORWARD_KINDS, 1, 0, 0, 0, 0, 0, 0]), None);
        assert_eq!(Forward::decode(&[FORWARD_KINDS, 1, 0, 0, 0, 0, 0, 5, b'a']), None);
        // A path in a FORWARD_KINDS name.
        let mut bytes = alloc::vec![FORWARD_KINDS, 1, 0, 0, 0, 1, 0, 3];
        bytes.extend_from_slice(b"a/bpng");
        assert_eq!(Forward::decode(&bytes), None);
        assert_eq!(Browser::new(false, "", "").of_kinds("PNG").kinds, "");
    }

    #[test]
    fn a_choice_of_kinds_lists_them_and_names_a_save_so() {
        let listed = || ["a.png", "b.txt", "C.PNG", "d.jpg"].map(|n| (n.to_string(), false)).into_iter().chain([("pics".to_string(), true)]);
        // An open: only the kinds' files, and every folder.
        let mut b = Browser::new(false, "", "").of_kinds("png");
        b.set_entries(listed());
        let names: Vec<&str> = b.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["pics", "C.PNG", "a.png"]);
        // Files of no kind are not counted towards ENTRIES_MAX.
        let mut b = Browser::new(false, "", "").of_kinds("png");
        b.set_entries((0..ENTRIES_MAX + 5).map(|n| (alloc::format!("{n}.txt"), false)).chain([("last.png".to_string(), false)]));
        assert_eq!((b.entries.len(), b.cut), (1, false));
        // A save: the extension added to a name with none of the kinds.
        let mut b = Browser::new(true, "", "picture").of_kinds("png,jpg");
        b.set_entries(listed());
        assert_eq!(b.key(Key::Enter), Outcome::Pick("picture.png".to_string()));
        assert_eq!(b.name, "picture.png");
        // A name of a kind kept; one that exists asked about first.
        let mut b = Browser::new(true, "", "d.jpg").of_kinds("png,jpg");
        b.set_entries(listed());
        assert_eq!(b.key(Key::Enter), Outcome::Drawn);
        assert_eq!(b.asking.as_deref(), Some("d.jpg"));
        // `a` becomes a.png, which is there: asked too.
        let mut b = Browser::new(true, "", "").of_kinds("png");
        b.set_entries(listed());
        b.key(Key::Char('a'));
        assert_eq!(b.key(Key::Enter), Outcome::Drawn);
        assert_eq!(b.asking.as_deref(), Some("a.png"));
        // Too long with the extension: said, nothing picked.
        let mut b = Browser::new(true, "", &"x".repeat(NAME_MAX)).of_kinds("png");
        b.set_entries([]);
        assert_eq!(b.key(Key::Enter), Outcome::Drawn);
        assert!(b.note.as_deref().unwrap().ends_with("too long a name"));
        // No kinds: as before.
        let mut b = Browser::new(true, "", "notes").of_kinds("");
        b.set_entries(listed());
        assert_eq!(b.key(Key::Enter), Outcome::Pick("notes".to_string()));
    }

    #[test]
    fn the_messages_go_there_and_back_and_paths_never_do() {
        let mut out = [0u8; 200];
        for f in [
            Forward { window: 7, save: true, title: "Save the picture", name: "pic.png", kinds: "" },
            Forward { window: u32::MAX, save: false, title: "", name: "", kinds: "" },
            Forward { window: 3, save: true, title: "Save", name: "pic", kinds: "png" },
            Forward { window: 4, save: false, title: "Open a picture", name: "", kinds: "png,jpg,jpeg" },
        ] {
            let n = f.encode(&mut out).unwrap();
            assert_eq!(Forward::decode(&out[..n]), Some(f));
        }
        // A path in the name: refused both ways.
        let n = Forward { window: 1, save: true, title: "t", name: "ok", kinds: "" }.encode(&mut out).unwrap();
        let mut bytes = out[..n].to_vec();
        bytes.truncate(n - 2);
        bytes.extend_from_slice(b"../x");
        assert_eq!(Forward::decode(&bytes), None);
        // A save with no name, a broken length, a save flag of 2.
        assert_eq!(Forward::decode(&[FORWARD, 1, 0, 0, 0, 1, 0]), None);
        assert_eq!(Forward::decode(&[FORWARD, 1, 0, 0, 0, 0, 9, b'a']), None);
        assert_eq!(Forward::decode(&[FORWARD, 1, 0, 0, 0, 2, 0]), None);
        for c in [Chosen { status: Status::Picked, name: "pic.png" }, Chosen { status: Status::Cancelled, name: "" }, Chosen { status: Status::Refused, name: "" }] {
            let n = c.encode(&mut out).unwrap();
            assert_eq!(Chosen::decode(&out[..n]), Some(c));
        }
        assert_eq!(Chosen::decode(&[CHOSEN, 0]), None, "picked, with no name");
        assert_eq!(Chosen::decode(&[CHOSEN, 0, b'a', b'/', b'b']), None, "a path");
        assert_eq!(Chosen::decode(&[CHOSEN, 1, b'a']), None, "cancelled, with a name");
        assert_eq!(Chosen::decode(&[CHOSEN, 9]), None);
    }

    fn listed() -> Vec<(String, bool)> {
        [("b.png", false), ("docs", true), ("a.png", false), ("x.png.saving", false), ("bad/name", false)].into_iter().map(|(n, f)| (n.to_string(), f)).collect()
    }

    #[test]
    fn open_walks_folders_and_picks_a_file() {
        let mut b = Browser::new(false, "", "ignored");
        assert_eq!(b.name, "", "an open has no name");
        b.set_entries(listed());
        let names: Vec<&str> = b.entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["docs", "a.png", "b.png"], "folders first, sorted, no .saving, no bad names, no .. at the top");
        assert_eq!(b.key(Key::Enter), Outcome::Go("docs".to_string()));
        b.folder = "docs".to_string();
        b.set_entries([("c.png".to_string(), false)]);
        assert_eq!(b.entries[0].name, "..");
        assert_eq!(b.key(Key::Down), Outcome::Drawn);
        assert_eq!(b.key(Key::Enter), Outcome::Pick("docs/c.png".to_string()));
        assert_eq!(b.key(Key::Backspace), Outcome::Go(String::new()));
        assert_eq!(b.key(Key::Up), Outcome::Drawn);
        assert_eq!(b.key(Key::Enter), Outcome::Go(String::new()), ".. goes up");
        assert_eq!(b.key(Key::Escape), Outcome::Cancel);
    }

    #[test]
    fn a_save_over_a_file_is_asked_first() {
        let mut b = Browser::new(true, "", "new.png");
        b.set_entries(listed());
        // The suggested name, not there: picked at once - even with a
        // folder selected, as the name is not the folder's.
        assert_eq!(b.entries[0].name, "docs");
        assert_eq!(b.key(Key::Enter), Outcome::Pick("new.png".to_string()));
        // The folder's own name typed: into it, not a file to save.
        let mut b = Browser::new(true, "", "docs");
        b.set_entries(listed());
        assert_eq!(b.key(Key::Enter), Outcome::Go("docs".to_string()));
        // A file selected: its name, and replacing it is asked.
        let mut b = Browser::new(true, "", "new.png");
        b.set_entries(listed());
        b.key(Key::Down);
        assert_eq!(b.name, "a.png");
        assert_eq!(b.key(Key::Enter), Outcome::Drawn);
        assert_eq!(b.asking.as_deref(), Some("a.png"));
        assert_eq!(b.key(Key::Char('n')), Outcome::Drawn);
        assert_eq!(b.asking, None);
        b.key(Key::Enter);
        assert_eq!(b.key(Key::Char('y')), Outcome::Pick("a.png".to_string()));
        // Typing: a name of its own; Backspace edits it, then goes up.
        let mut b = Browser::new(true, "docs", "");
        b.set_entries([]);
        for c in "z.png".chars() {
            b.key(Key::Char(c));
        }
        assert_eq!(b.name, "z.png");
        b.key(Key::Backspace);
        assert_eq!(b.name, "z.pn");
        for _ in 0..4 {
            b.key(Key::Backspace);
        }
        assert_eq!(b.key(Key::Backspace), Outcome::Go(String::new()));
        // A name that is not plain is never picked.
        let mut b = Browser::new(true, "", "");
        b.set_entries([]);
        b.key(Key::Char('.'));
        b.key(Key::Char('.'));
        assert_eq!(b.key(Key::Enter), Outcome::Drawn);
        // Too long a name stops growing.
        for _ in 0..NAME_MAX + 5 {
            b.key(Key::Char('a'));
        }
        assert!(b.name.len() <= NAME_MAX);
    }

    #[test]
    fn a_suggested_path_is_not_taken() {
        assert_eq!(Browser::new(true, "", "../etc/passwd").name, "");
        assert_eq!(Browser::new(true, "", "a/b").name, "");
    }

    #[test]
    fn a_long_folder_is_cut() {
        let mut b = Browser::new(false, "", "");
        b.set_entries((0..ENTRIES_MAX + 10).map(|i| (alloc::format!("f{i:05}"), false)));
        assert_eq!(b.entries.len(), ENTRIES_MAX);
        assert!(b.cut);
    }

    #[test]
    fn only_done_keeps_a_save() {
        assert_eq!(ending(Some(&[DONE, 1])), Ending::Rename);
        assert_eq!(ending(Some(&[DONE, 0])), Ending::Remove);
        assert_eq!(ending(Some(&[ABANDONED])), Ending::Remove);
        assert_eq!(ending(Some(&[DONE, 1, 0])), Ending::Remove);
        assert_eq!(ending(None), Ending::Remove, "the channel closed: the display or the application went");
        assert_eq!(Status::from_byte(4), None);
    }

    /// A tree of the tests' own for `Folders` (k279-chooser-1): each
    /// path from the top is a folder, a folder not readable, a file, or
    /// a link to another path from the top. Links are followed within
    /// the tree only, at most 40 on one path - as the file service does
    /// within a chooser's files.
    #[derive(Default)]
    struct Tree {
        nodes: alloc::collections::BTreeMap<String, Node>,
        /// How many links `is_folder` was asked about.
        asked: usize,
    }

    #[derive(Clone)]
    enum Node {
        Folder,
        Denied,
        File,
        Link(&'static str),
    }

    impl Tree {
        fn with(nodes: &[(&str, Node)]) -> Tree {
            Tree { nodes: nodes.iter().map(|(path, node)| (path.to_string(), node.clone())).collect(), asked: 0 }
        }

        /// `path` with every link on it followed: the node it reaches.
        fn real(&self, path: &str) -> Option<(String, Node)> {
            let mut at = String::new();
            let mut hops = 0;
            for part in path.split('/').filter(|p| !p.is_empty()) {
                at = if at.is_empty() { part.to_string() } else { alloc::format!("{at}/{part}") };
                while let Some(Node::Link(to)) = self.nodes.get(&at) {
                    hops += 1;
                    if hops > 40 {
                        return None;
                    }
                    at = to.to_string();
                }
                self.nodes.get(&at)?;
            }
            let node = if at.is_empty() { Node::Folder } else { self.nodes.get(&at)?.clone() };
            Some((at, node))
        }
    }

    impl Folders for Tree {
        fn list(&mut self, folder: &str, max: usize) -> Result<Vec<(String, Listed)>, String> {
            let (at, node) = self.real(folder).ok_or_else(|| "not there".to_string())?;
            match node {
                Node::Folder => {}
                Node::Denied => return Err("permission denied".to_string()),
                _ => return Err("not a folder".to_string()),
            }
            let mut listed = Vec::new();
            for (path, node) in &self.nodes {
                let Some(name) = (if at.is_empty() { Some(path.as_str()) } else { path.strip_prefix(&alloc::format!("{at}/")) }) else { continue };
                if name.contains('/') || !plain_name(name) || listed.len() > max {
                    continue;
                }
                let kind = match node {
                    Node::Folder | Node::Denied => Listed::Folder,
                    Node::File => Listed::File,
                    Node::Link(_) => Listed::Link,
                };
                listed.push((name.to_string(), kind));
            }
            Ok(listed)
        }

        fn is_folder(&mut self, path: &str) -> Option<bool> {
            self.asked += 1;
            match self.real(path)?.1 {
                Node::Folder | Node::Denied => Some(true),
                Node::File => Some(false),
                Node::Link(_) => None,
            }
        }
    }

    fn shown(b: &Browser) -> Vec<String> {
        b.entries.iter().map(|e| if e.folder { alloc::format!("{}/", e.name) } else { e.name.clone() }).collect()
    }

    #[test]
    fn a_link_is_shown_as_what_it_leads_to_and_walked_into() {
        let mut tree = Tree::with(&[
            ("docs", Node::Folder),
            ("docs/a.txt", Node::File),
            ("to-docs", Node::Link("docs")),
            ("to-a", Node::Link("docs/a.txt")),
            ("dead", Node::Link("gone")),
            ("round", Node::Link("round")),
        ]);
        let mut b = Browser::new(false, "", "");
        assert!(b.go(&mut tree, ""));
        assert_eq!(shown(&b), ["docs/", "to-docs/", "dead", "round", "to-a"], "a link to a folder is a folder; to a file, to nothing or to itself, a file");
        // Into the link: its folder's entries, under the link's name.
        b.selected = 1;
        assert_eq!(b.key(Key::Enter), Outcome::Go("to-docs".to_string()));
        assert!(b.go(&mut tree, "to-docs"));
        assert_eq!(b.folder, "to-docs");
        assert_eq!(shown(&b), ["../", "a.txt"]);
        // Up goes back the way it came (the link's folder), not to the
        // folder the link leads to's parent.
        assert_eq!(b.key(Key::Backspace), Outcome::Go(String::new()));
        // A link to a file is picked as a file, by its own name: the
        // file service follows it when the chooser opens it.
        assert!(b.go(&mut tree, ""));
        b.selected = 4;
        assert_eq!(b.key(Key::Enter), Outcome::Pick("to-a".to_string()));
    }

    #[test]
    fn a_loop_of_links_is_walked_no_deeper_than_the_depth() {
        // `here` leads to the folder it is in: Enter on it again and
        // again goes one deeper each time, until the path would be too
        // deep - then nothing more happens.
        let mut tree = Tree::with(&[("loop", Node::Folder), ("loop/here", Node::Link("loop"))]);
        let mut b = Browser::new(false, "loop", "");
        assert!(b.go(&mut tree, "loop"));
        let mut steps = 0;
        loop {
            let at = b.entries.iter().position(|e| e.name == "here").expect("the link is listed");
            // A folder while a path through it can still be walked; at
            // the deepest folder, its path would be too deep: not asked
            // about, shown as a file, and Enter on it does nothing.
            assert_eq!(b.entries[at].folder, b.folder.split('/').count() < DEPTH_MAX, "at {}", b.folder);
            b.selected = at;
            match b.key(Key::Enter) {
                Outcome::Go(folder) => {
                    assert!(folder.split('/').count() <= DEPTH_MAX && folder.len() <= PATH_MAX);
                    assert!(b.go(&mut tree, &folder));
                }
                Outcome::Drawn => break,
                other => panic!("{other:?}"),
            }
            steps += 1;
            assert!(steps <= DEPTH_MAX, "the walk must end");
        }
        assert_eq!(b.folder.split('/').count(), DEPTH_MAX, "stopped at the deepest folder a path may name");
    }

    #[test]
    fn a_folder_that_cannot_be_listed_keeps_the_browser_where_it_was() {
        let mut tree = Tree::with(&[("secret", Node::Denied), ("a.txt", Node::File), ("to-secret", Node::Link("secret"))]);
        let mut b = Browser::new(false, "", "");
        assert!(b.go(&mut tree, ""));
        let before = shown(&b);
        assert_eq!(b.key(Key::Enter), Outcome::Go("secret".to_string()));
        assert!(!b.go(&mut tree, "secret"), "permission denied");
        assert_eq!(b.folder, "", "the browser stays");
        assert_eq!(shown(&b), before, "with its entries");
        assert_eq!(b.note.as_deref(), Some("/secret cannot be opened: permission denied"), "and says why, in the window");
        // Through a link to it: the same.
        assert!(!b.go(&mut tree, "to-secret"));
        assert_eq!(b.folder, "");
        // Not there (removed meanwhile): the same.
        assert!(!b.go(&mut tree, "gone"));
        assert_eq!(b.note.as_deref(), Some("/gone cannot be opened: not there"));
        // The next key reads the note.
        b.key(Key::Down);
        assert_eq!(b.note, None);
    }

    #[test]
    fn a_pick_that_cannot_be_opened_keeps_the_choice() {
        let mut b = Browser::new(true, "", "a.txt");
        b.set_entries([]);
        assert_eq!(b.key(Key::Enter), Outcome::Pick("a.txt".to_string()));
        b.not_picked("a.txt", "read-only");
        assert_eq!(b.note.as_deref(), Some("/a.txt cannot be written: read-only"));
        // The choice goes on: another name, picked.
        b.key(Key::Backspace);
        assert_eq!(b.note, None);
        b.key(Key::Char('2'));
        assert_eq!(b.key(Key::Enter), Outcome::Pick("a.tx2".to_string()));
        let mut b = Browser::new(false, "", "");
        b.not_picked("dead", "not there");
        assert_eq!(b.note.as_deref(), Some("/dead cannot be opened: not there"));
    }

    #[test]
    fn a_very_long_folder_is_cut_says_so_and_asks_about_few_links() {
        // (The names never shown - `.saving`, a control character - are
        // not counted by `Folders::list`: below, a folder of exactly
        // ENTRIES_MAX plain names with them beside is not said to be cut.)
        // Twice ENTRIES_MAX links: the first ENTRIES_MAX shown, the
        // window says there are more, and no more links asked about
        // than one listing brings (ENTRIES_MAX + 1).
        let mut nodes: Vec<(String, Node)> = Vec::new();
        nodes.push(("big".to_string(), Node::Folder));
        for i in 0..2 * ENTRIES_MAX {
            nodes.push((alloc::format!("big/l{i:05}"), Node::Link("big")));
        }
        let mut tree = Tree { nodes: nodes.into_iter().collect(), asked: 0 };
        let mut b = Browser::new(false, "", "");
        assert!(b.go(&mut tree, "big"));
        assert_eq!(b.entries.len(), ENTRIES_MAX + 1, "the first ENTRIES_MAX, and ..");
        assert!(b.entries[1].folder, "each a link to a folder");
        assert!(b.cut, "the window says the rest are not shown");
        assert!(tree.asked <= ENTRIES_MAX + 1, "{} links asked about", tree.asked);
        // Exactly ENTRIES_MAX plain names, and names never shown beside
        // them: all shown, and not said to be cut.
        let mut nodes: Vec<(String, Node)> = alloc::vec![("full".to_string(), Node::Folder)];
        for i in 0..ENTRIES_MAX {
            nodes.push((alloc::format!("full/f{i:05}"), Node::File));
        }
        // Sorted before every plain one, so they would be counted first.
        for bad in ["full/.x.saving", "full/\tx"] {
            nodes.push((bad.to_string(), Node::File));
        }
        let mut tree = Tree { nodes: nodes.into_iter().collect(), asked: 0 };
        assert!(b.go(&mut tree, "full"));
        assert_eq!(b.entries.len(), ENTRIES_MAX + 1);
        assert!(!b.cut, "nothing more to show");
        // An empty folder: just the way up.
        let mut tree = Tree::with(&[("empty", Node::Folder)]);
        assert!(b.go(&mut tree, "empty"));
        assert_eq!(shown(&b), ["../"]);
    }

    /// chooser-admin-1: the machine's chooser, the choices it serves in
    /// turn, with what the session file says at each.
    fn starts(sessions: &[Option<(bool, &str)>], used: &[&str]) -> Vec<String> {
        let mut start = MachineStart::default();
        let mut last = String::new();
        let mut started = Vec::new();
        for (n, session) in sessions.iter().enumerate() {
            start.choice(*session, &mut last);
            started.push(last.clone());
            // The user walks to a folder and picks there.
            if let Some(folder) = used.get(n) {
                last = folder.to_string();
            }
        }
        started
    }

    #[test]
    fn an_administrators_first_choice_starts_in_their_home_then_where_they_left() {
        let ann = Some((true, "home/ann"));
        assert_eq!(starts(&[ann, ann, ann], &["home/ann/pics", "etc"]), ["home/ann", "home/ann/pics", "etc"], "the home at first, then the folder last used");
        assert_eq!(starts(&[None, None], &["tmp"]), ["", "tmp"], "nobody logged in: the top, then the folder last used, as before");
    }

    #[test]
    fn a_users_session_never_moves_the_machines_chooser() {
        let (ann, bob) = (Some((true, "home/ann")), Some((false, "home/bob")));
        // bob's windows have a chooser of their own; this one serves
        // init's programs and administrators. bob's log-in moves nothing.
        assert_eq!(starts(&[bob, bob], &["tmp"]), ["", "tmp"], "a user's home is not taken");
        assert_eq!(starts(&[ann, bob, bob], &["home/ann/pics", "etc"]), ["home/ann", "home/ann/pics", "etc"], "ann's choices after bob logs in stay where she was");
    }

    #[test]
    fn two_administrators_each_new_session_starts_in_its_home() {
        let (ann, carl) = (Some((true, "home/ann")), Some((true, "home/carl")));
        // carl logs in while ann's session goes on: the next choice (of
        // either: the chooser cannot tell whose window asks) starts in
        // carl's home, the latest log-in's; the ones after, where it was left.
        assert_eq!(starts(&[ann, carl, carl], &["home/ann/pics", "srv"]), ["home/ann", "home/carl", "srv"]);
        // ann logs out and in again, a choice with nobody logged in
        // between: her new session starts in her home again.
        assert_eq!(starts(&[ann, None, ann], &["home/ann/pics", "tmp"]), ["home/ann", "home/ann/pics", "home/ann"]);
        // A user's session between two of hers: the same.
        assert_eq!(starts(&[ann, Some((false, "home/bob")), ann], &["home/ann/pics", "tmp"]), ["home/ann", "home/ann/pics", "home/ann"]);
    }

    #[test]
    fn only_a_plain_folder_is_a_starting_folder() {
        for good in ["home/ann", "a", "home/ann/pics"] {
            assert!(plain_folder(good), "{good}");
        }
        let deep = ["d"; DEPTH_MAX + 1].join("/");
        let long = "x".repeat(PATH_MAX + 1);
        for bad in ["", "/home/ann", "home/", "home//ann", "home/./ann", "home/../etc", "..", ".", deep.as_str(), long.as_str()] {
            assert!(!plain_folder(bad), "{bad:?}");
            assert_eq!(starts(&[Some((true, bad))], &[]), [""], "{bad:?} is not taken: the top");
        }
    }
}
