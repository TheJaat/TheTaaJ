//! installer - TheTaaJ installed on another disk, in a window (K12,
//! installer-gui-1): the disk chosen from a list that says what is on
//! each, the first user made (an administrator, K108), the disk
//! encrypted unless the person says otherwise (K109's k109-3), the
//! erase confirmed by typing "erase disk N", then the progress and what
//! to do to start the new system.
//!
//! The work is the engine's (`common/install_engine.rs`, the same as
//! the `install` command's); the steps, and what each must have before
//! the next, are `install::wizard::Wizard`'s (host-tested, fuzzed). This
//! file only shows them and passes on what the person does:
//!
//! - Everything by keys: Tab and Shift+Tab move, Enter presses or goes
//!   on, Escape goes back a step (closes from the first); nothing needs
//!   the pointer.
//! - The theme's colours (the toolkit draws everything) and the screen
//!   reader: each step's title and text said when it opens, a refusal
//!   said when it happens, the progress said at each phase.
//! - Nothing is written before Install, which needs the phrase typed;
//!   the window cannot be closed while the installation runs.
//!
//! The passwords are typed in the toolkit's password fields (toolkit 3.3,
//! widgets-1; the design review's B2): drawn as dots, never spoken - the
//! reader says "password field, N characters" - never copied, zeroed on
//! every change and when dropped. The window keeps the three fields
//! themselves (moved between the steps' forms, never their text); a
//! password is read from them only as a `Secret`, zeroed when it goes,
//! and handed to the engine as a `Password`, wiped when it goes.
//!
//! Its manifest (`installer.manifest`): the windows, the disks to
//! install on (only in an administrator's session, `ADMIN_ONLY`), the
//! files to copy, and mnt (to let go of the disk).

#![no_std]
#![no_main]

extern crate alloc;

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::fmt::Write;

use gui::toolkit::{text_width, Button};
use gui::widgets::{column, inset, List, Form, FormEvent, Size, TextField, Widget};
use gfx::Rect;
use install::account::{self, Strength};
use install::encryption::Protection;
use install::wizard::{Refused, Step, Wizard};
use taaj::app::{App, AppEvent};
use taaj::sync::Mutex;
use taaj::{eprintln, Buffer};

#[allow(dead_code)]
#[path = "common/install_engine.rs"]
mod install_engine;

use install_engine::{Failure, Phase, Setup, Target};

taaj::program!(main);

const WIDTH: u32 = 640;
const HEIGHT: u32 = 460;
/// Lines of text a step shows (labels, one line each).
const LINES: usize = 9;
/// The progress looked at this often while installing: 0.25 s.
const POLL: u64 = 25;
/// The longest name (`users::valid_name` takes 32).
const NAME_MAX: usize = 32;

/// A line in the kernel's log, "[installer] ...": what the boot test
/// reads.
macro_rules! log {
    ($($arg:tt)*) => {{
        // 400: a failure's text is ~250 bytes. One cut short still ends its
        // line (installer-gui64-test: a cut failure ran into the next
        // line, with no newline).
        let mut line = Buffer::<400>::new();
        let _ = write!(line, "[installer] ");
        let _ = writeln!(line, $($arg)*);
        let _ = taaj::debug_write(line.as_bytes());
        if !line.as_bytes().ends_with(b"\n") {
            let _ = taaj::debug_write(b"...\n");
        }
    }};
}

/// What a button does.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    Next,
    Back,
    Encrypt,
    Plain,
    Acknowledge,
    Install,
    Close,
}

/// A disk in the list: the engine's target, what is on it, and why it
/// may not be installed on.
struct Listed {
    target: Target,
    survey: Vec<String>,
    refusal: Option<String>,
}

/// What the installation thread says: its phase, then its end.
struct Progress {
    phase: Phase,
    /// Some when it ended: the BIOS loader written too (Ok), or what
    /// went wrong and what the disk was left as.
    end: Option<Result<bool, String>>,
}

struct Installer {
    app: App,
    wizard: Wizard,
    disks: Vec<Listed>,
    /// No disk name was given to the program: not an administrator's
    /// session (R7).
    not_given: bool,
    /// The files to copy from, until the installation takes them.
    files: Option<taaj::files::Files>,
    form: Form,
    /// The form's buttons, by index.
    buttons: Vec<(usize, Action)>,
    list: Option<usize>,
    name: Option<usize>,
    phrase: Option<usize>,
    /// What the person typed, kept across the steps' forms.
    name_text: String,
    phrase_text: String,
    /// The password fields - the password, it again, the rehearsal -
    /// while their step is not shown (`PASSWORD`, `AGAIN`, `REHEARSAL`);
    /// in the form while it is, at `secret_at`.
    secrets: [Option<TextField>; 3],
    secret_at: [Option<usize>; 3],
    /// The password's strength, once the user step's fields pass.
    strength: Option<Strength>,
    /// Why the user step's fields do not pass yet, if they do not.
    user_problem: Option<&'static str>,
    /// The last refusal or problem, shown under the step's text.
    problem: Option<String>,
    progress: Option<Arc<Mutex<Progress>>>,
    /// The phase last shown and said.
    shown: Option<Phase>,
    /// The disk installed on, and its end, once it ended.
    installed: Option<(usize, Result<bool, String>)>,
}

fn main() -> i64 {
    let Some(files) = taaj::file_service() else {
        eprintln!("installer: no files to install from");
        return 1;
    };
    let app = match App::open(b"Install TheTaaJ", WIDTH, HEIGHT) {
        Ok(app) => app,
        Err(error) => {
            eprintln!("installer: no window: {}", error.describe());
            return 1;
        }
    };
    // The keys of the password steps are US while they are typed (B3):
    // chosen now, so the wizard knows it; the display's Alt+Shift
    // switches nothing with US chosen.
    app.window.setting(abi::display::LAYOUT, 0);
    let found = install_engine::targets();
    let system = install_engine::system_volume_id(&files);
    let disks = found
        .targets
        .into_iter()
        .map(|target| {
            let survey = target.survey();
            let refusal = target.refusal(system, &survey);
            Listed { survey: survey.lines(), refusal, target }
        })
        .collect::<Vec<_>>();
    for listed in &disks {
        log!("{}{}", listed.target.title(), listed.refusal.as_deref().map(|why| alloc::format!(" - {why}")).unwrap_or_default());
    }
    let mut wizard = Wizard::new();
    wizard.set_layout_us(true);
    let mut installer = Installer {
        app,
        wizard,
        disks,
        not_given: found.not_given,
        files: Some(files),
        form: Form::new(Vec::new()),
        buttons: Vec::new(),
        list: None,
        name: None,
        phrase: None,
        name_text: String::new(),
        phrase_text: String::new(),
        secrets: [Some(secret_field()), Some(secret_field()), Some(secret_field())],
        secret_at: [None; 3],
        strength: None,
        user_problem: None,
        problem: None,
        progress: None,
        shown: None,
        installed: None,
    };
    installer.build();
    installer.say_step();
    log!("window {} open, {} disks", installer.app.window.id(), installer.disks.len());
    installer.run()
}

impl Installer {
    fn run(&mut self) -> i64 {
        loop {
            let event = if self.progress.is_some() {
                let event = self.app.next_until(taaj::ticks() + POLL);
                self.poll();
                match event {
                    Some(event) => event,
                    None => continue,
                }
            } else {
                self.app.next()
            };
            let outcome = match event {
                AppEvent::Key(key) => {
                    let shift = self.app.shift;
                    self.form.key(key, shift)
                }
                AppEvent::Pointer { x, y, buttons } => self.form.pointer(x, y, buttons),
                AppEvent::Escape => {
                    if self.back() {
                        return 0;
                    }
                    FormEvent::Nothing
                }
                AppEvent::Close => {
                    if self.wizard.may_close() {
                        log!("closed at {:?}", self.wizard.step());
                        return 0;
                    }
                    self.refused(Refused::Running);
                    FormEvent::Nothing
                }
                // The window server gone: an installation running goes on
                // to its end (code review of step 2 - ending the program
                // would stop the engine part-way, the disk with no table),
                // said in the log; then the program ends.
                AppEvent::Gone => {
                    self.finish_unseen();
                    return 2;
                }
                // The colours changed: all drawn again.
                AppEvent::Theme => FormEvent::Redraw,
                // Back on the window: US again for the password steps -
                // another program may have changed the layout (Not done:
                // a window is not told of a change).
                AppEvent::Focus(true) => {
                    self.app.window.setting(abi::display::LAYOUT, 0);
                    self.wizard.set_layout_us(true);
                    FormEvent::Nothing
                }
                _ => FormEvent::Nothing,
            };
            if self.handle(outcome) == Some(Action::Close) {
                return 0;
            }
        }
    }

    /// What the form said happened, done. Close, if the window is to end.
    fn handle(&mut self, outcome: FormEvent) -> Option<Action> {
        match outcome {
            FormEvent::Clicked(index) => {
                let action = self.buttons.iter().find(|(at, _)| *at == index).map(|(_, action)| *action)?;
                return self.act(action);
            }
            // Enter in a field: the step's main button.
            FormEvent::Submitted(index) if Some(index) == self.phrase => return self.act(Action::Install),
            FormEvent::Submitted(_) | FormEvent::Activated(..) => return self.act(Action::Next),
            FormEvent::Changed(index) => {
                self.take_fields(index);
                self.app.draw(&self.form);
            }
            FormEvent::Selected(index, row) if Some(index) == self.list => self.choose(row),
            FormEvent::Nothing => return None,
            _ => self.app.draw(&self.form),
        }
        self.app.read(&self.form);
        None
    }

    fn act(&mut self, action: Action) -> Option<Action> {
        self.problem = None;
        match action {
            Action::Next => match self.wizard.next() {
                Ok(_) => self.moved(),
                Err(refused) => self.refused(refused),
            },
            Action::Back => {
                if self.back() {
                    return Some(Action::Close);
                }
            }
            Action::Encrypt => {
                self.wizard.choose_encrypted();
                self.rebuild();
                self.app.say("Encrypted.");
            }
            Action::Plain => {
                self.wizard.choose_plain();
                self.rebuild();
                self.app.say(PLAIN_WARNING);
            }
            Action::Acknowledge => {
                self.wizard.acknowledge_plain();
                log!("plain chosen and acknowledged");
                self.rebuild();
                self.app.say("A plain disk: acknowledged.");
            }
            Action::Install => self.install(),
            Action::Close => {
                if self.wizard.may_close() {
                    log!("closed at {:?}", self.wizard.step());
                    return Some(Action::Close);
                }
                self.refused(Refused::Running);
            }
        }
        None
    }

    /// Back a step; true when that closes the window (back from the
    /// first step: as Cancel).
    fn back(&mut self) -> bool {
        self.problem = None;
        match self.wizard.back() {
            Ok(Some(step)) => {
                // Back past the rehearsal: typed again on the way forward,
                // as the wizard says - its field emptied, not read again
                // by `moved` (code review of step 5).
                if matches!(step, Step::Welcome | Step::Disk | Step::User | Step::Encryption) {
                    if let Some(field) = self.secrets[REHEARSAL].as_mut() {
                        field.clear();
                    }
                }
                self.moved()
            }
            Ok(None) => {
                log!("closed at {:?}", self.wizard.step());
                return true;
            }
            Err(refused) => self.refused(refused),
        }
        false
    }

    /// A step opened: its form, said.
    fn moved(&mut self) {
        log!("step: {}", self.wizard.step().title());
        self.build();
        // The rehearsal field as it was left (Back and Next again): the
        // wizard told whether it holds the password.
        if self.wizard.step() == Step::Rehearse {
            if let Some(index) = self.secret_at[REHEARSAL] {
                self.take_fields(index);
            }
        }
        // The list's first row chosen when the step opens with none: what
        // is shown under it is what Next takes.
        if self.wizard.step() == Step::Disk && self.wizard.disk().is_none() && !self.disks.is_empty() {
            self.choose(0);
        }
        self.say_step();
    }

    /// The step's form made again (a choice, a refusal, the progress),
    /// the focus kept on the same button or field - by what it does, not
    /// its place, which moves when the text's lines or the buttons change
    /// (code review of step 2: "Do not encrypt" pressed twice must not
    /// land on "I understand"). A button no longer there: the step's
    /// first.
    fn rebuild(&mut self) {
        let focus = self.form.focus();
        let action = focus.and_then(|at| self.buttons.iter().find(|(index, _)| *index == at).map(|(_, action)| *action));
        let role = focus.map(|at| (Some(at) == self.list, Some(at) == self.name, Some(at) == self.phrase));
        let secret = focus.and_then(|at| self.secret_at.iter().position(|&s| s == Some(at)));
        self.build();
        let again = match (action, role) {
            (None, _) if secret.is_some() => secret.and_then(|k| self.secret_at[k]),
            (Some(Action::Plain), _) => None,
            (Some(action), _) => self.buttons.iter().find(|(_, a)| *a == action).map(|(index, _)| *index),
            (None, Some((true, _, _))) => self.list,
            (None, Some((_, true, _))) => self.name,
            (None, Some((_, _, true))) => self.phrase,
            _ => None,
        };
        if let Some(index) = again {
            self.form.set_focus(index);
        }
        self.app.draw(&self.form);
    }

    /// The installation's end waited for, with no window (the display
    /// gone): its phases and its end in the log only.
    fn finish_unseen(&mut self) {
        while self.progress.is_some() {
            taaj::sleep(POLL);
            let Some(progress) = &self.progress else { break };
            let end = progress.lock().end.take();
            if let Some(end) = end {
                match &end {
                    Ok(_) => log!("done, with no window"),
                    Err(why) => log!("failed, with no window: {why}"),
                }
                self.progress = None;
            }
        }
    }

    fn refused(&mut self, refused: Refused) {
        let number = self.wizard.disk().map_or(0, |identity| identity.number);
        // The user step's own reason (too short, not the same, the name
        // in it), said and shown, not only "not complete yet": act()
        // clears the line that showed it (code review of step 5).
        let text = match (refused, self.user_problem) {
            (Refused::User, Some(why)) => String::from(why),
            (Refused::NotRehearsed, _) => String::from("That is not the password chosen in the user step: type it once more, as you will at the log-in."),
            _ => refused.text(number),
        };
        log!("refused: {text}");
        self.app.say(&text);
        self.problem = Some(text);
        self.rebuild();
    }

    fn say_step(&mut self) {
        let mut said = String::from(self.wizard.step().title());
        said.push_str(". ");
        said.push_str(&self.text().replace('\n', " "));
        self.app.say(&said);
        self.app.read(&self.form);
    }

    /// A field's text, kept; the wizard told (the name's check).
    fn take_fields(&mut self, index: usize) {
        if Some(index) == self.name {
            self.name_text = self.form.field(index).map(|field| field.text()).unwrap_or_default();
            self.check_user();
        } else if Some(index) == self.phrase {
            self.phrase_text = self.form.field(index).map(|field| field.text()).unwrap_or_default();
        } else if Some(index) == self.secret_at[PASSWORD] || Some(index) == self.secret_at[AGAIN] {
            self.check_user();
        } else if Some(index) == self.secret_at[REHEARSAL] {
            let (Some(password), Some(typed)) = (self.secret(PASSWORD), self.secret(REHEARSAL)) else { return };
            let same = account::rehearsed(password.as_str().as_bytes(), typed.as_str().as_bytes());
            self.wizard.set_rehearsed(same);
        }
    }

    /// The user step's fields checked (`account`), the wizard told: a
    /// user once the name and both passwords pass, else none - and what
    /// is wrong shown under the step, once something is typed.
    fn check_user(&mut self) {
        let (Some(password), Some(again)) = (self.secret(PASSWORD), self.secret(AGAIN)) else { return };
        let name = self.name_text.clone();
        let checked = account::check_name(&name).map_err(|problem| problem.text()).and_then(|()| account::check_password(&name, password.as_str().as_bytes(), again.as_str().as_bytes()).map_err(|problem| problem.text()));
        let typed = !password.is_empty() || !name.is_empty();
        let before = (self.strength, self.problem.clone());
        drop((password, again));
        // A rehearsal typed for another password no longer counts.
        if let Some(field) = self.secrets[REHEARSAL].as_mut() {
            field.clear();
        }
        self.user_problem = checked.err();
        match checked {
            Ok(strength) => {
                // Said when it changes: the line under the fields is not
                // read by the screen reader as it is typed.
                if self.strength != Some(strength) {
                    self.app.say(&alloc::format!("Password strength: {}.", strength.text()));
                }
                self.strength = Some(strength);
                self.problem = None;
                if !self.wizard.set_user(Some((&name, strength))) {
                    self.problem = Some(Refused::Layout.text(0));
                }
            }
            Err(why) => {
                self.strength = None;
                self.wizard.set_user(None);
                self.problem = typed.then(|| String::from(why));
            }
        }
        // Made again only when what it shows changed: a field made again
        // has its cursor at the end.
        if (self.strength, self.problem.clone()) != before {
            self.rebuild();
        }
    }

    /// A password field's text, as a `Secret` (zeroed when dropped): from
    /// the form while its step is shown, else from where it is kept.
    fn secret(&self, which: usize) -> Option<gui::widgets::Secret> {
        match self.secret_at[which] {
            Some(index) => self.form.field(index).map(TextField::secret),
            None => self.secrets[which].as_ref().map(TextField::secret),
        }
    }

    /// The password fields taken back from the form (moved, never their
    /// text), before the form is made again.
    fn reclaim_secrets(&mut self) {
        for which in 0..3 {
            if let Some(index) = self.secret_at[which].take() {
                if let Some(Widget::Field(field)) = self.form.widgets.get_mut(index) {
                    self.secrets[which] = Some(core::mem::replace(field, TextField::new(Rect::default(), 0)));
                }
            }
        }
    }

    /// Every password field emptied (zeroed), once the engine has its
    /// copy. (When the window ends, each field's own drop zeroes it.)
    fn clear_secrets(&mut self) {
        self.reclaim_secrets();
        for field in self.secrets.iter_mut().flatten() {
            field.clear();
        }
    }

    /// A row of the disk list selected: that disk chosen (read again,
    /// for its identity).
    fn choose(&mut self, row: usize) {
        let Some(listed) = self.disks.get(row) else { return };
        match listed.target.identity() {
            Ok(identity) => {
                log!("chosen: disk {}", listed.target.number);
                let allowed = listed.refusal.is_none();
                self.wizard.choose_disk(identity, allowed);
            }
            Err(why) => self.problem = Some(why),
        }
        self.rebuild();
        self.app.read(&self.form);
    }

    /// Install: the phrase checked against the disk read again; the
    /// wizard's start; the engine on a thread of its own.
    fn install(&mut self) {
        // The password from its field (B2): a wiped copy, for the engine.
        // The fields cannot change after the user step without the wizard
        // dropping its user, so it is the one checked and rehearsed.
        let Some(password) = self.password() else { return self.refused(Refused::User) };
        let Some(identity) = self.wizard.disk().cloned() else { return self.refused(Refused::NoDisk) };
        let Some(at) = self.disks.iter().position(|listed| listed.target.number == identity.number) else { return self.refused(Refused::NoDisk) };
        let now = match self.disks[at].target.identity() {
            Ok(now) => now,
            Err(why) => {
                self.problem = Some(why);
                return self.rebuild();
            }
        };
        if let Err(refused) = self.wizard.confirm(&self.phrase_text, &now) {
            return self.refused(refused);
        }
        let start = match self.wizard.start() {
            Ok(start) => start,
            Err(refused) => return self.refused(refused),
        };
        let setup = Setup { protection: start.protection, user: Some((start.user, password)) };
        // The engine has its copy: the fields emptied (zeroed).
        self.clear_secrets();
        let Some(files) = self.files.take() else {
            // Never: `start` runs once. Said, and the window closable.
            self.wizard.finished(false);
            self.installed = Some((identity.number, Err(String::from("The installation could not start. Nothing was written."))));
            return self.moved();
        };
        let listed = self.disks.remove(at);
        let number = listed.target.number;
        let progress = Arc::new(Mutex::new(Progress { phase: Phase::Checking, end: None }));
        let shared = progress.clone();
        let confirmed = start.confirmed;
        log!("installing on disk {number} ({})", if start.protection == Protection::Plain { "plain" } else { "encrypted" });
        let work = move || {
            let mut say = |phase: Phase| shared.lock().phase = phase;
            let end = install_engine::run(&files, listed.target, confirmed, setup, &mut say).map_err(|failure: Failure| failure.text(number));
            shared.lock().end = Some(end);
        };
        // A stack for Argon2id's and the copy's calls (their memory is
        // the heap's): 256 KiB.
        match taaj::thread::spawn_with(256 * 1024, work) {
            Ok(_running) => {
                self.progress = Some(progress);
                self.installed = None;
                self.moved();
            }
            Err(error) => {
                // Nothing was written: the thread never ran.
                self.wizard.finished(false);
                self.installed = Some((number, Err(alloc::format!("The installation could not start ({error:?}). Nothing was written."))));
                self.moved();
            }
        }
    }

    /// The thread's progress, shown; its end, taken.
    fn poll(&mut self) {
        let Some(progress) = &self.progress else { return };
        let (phase, end) = {
            let mut now = progress.lock();
            (now.phase, now.end.take())
        };
        if self.shown != Some(phase) {
            let first = self.shown.is_none_or(|shown| core::mem::discriminant(&shown) != core::mem::discriminant(&phase));
            self.shown = Some(phase);
            if first {
                log!("{}", phase.text());
                self.app.say(&phase.text());
            }
            self.rebuild();
        }
        if let Some(end) = end {
            let number = self.wizard.disk().map_or(0, |identity| identity.number);
            match &end {
                Ok(bios) => log!("done: disk {number} starts TheTaaJ ({})", if *bios { "UEFI or BIOS" } else { "UEFI" }),
                Err(why) => log!("failed: {why}"),
            }
            self.wizard.finished(end.is_ok());
            self.installed = Some((number, end));
            self.progress = None;
            self.app.attention();
            self.moved();
        }
    }

    /// The password typed in the user step, for the engine: its bytes in
    /// a `Password` (wiped when dropped), the `Secret` it came from zeroed
    /// as it goes.
    fn password(&self) -> Option<install_engine::Password> {
        let secret = self.secret(PASSWORD)?;
        (!secret.is_empty()).then(|| install_engine::Password::new(secret.as_str().as_bytes().to_vec()))
    }

    /// The step's text, as shown and said.
    fn text(&self) -> String {
        let number = self.wizard.disk().map_or(0, |identity| identity.number);
        match self.wizard.step() {
            Step::Welcome => String::from(
                "This puts TheTaaJ on one of this computer's disks. Everything on the disk you choose is erased.\n\nYou choose the disk, make the first user (an administrator), and say whether the disk is encrypted - it is, unless you choose otherwise. Nothing is written until you type the confirmation.\n\nTab moves, Enter goes on, Escape goes back.",
            ),
            Step::Disk if self.disks.is_empty() => String::from(if self.not_given {
                "No disk to install on. The installer sees the disks only in an administrator's session."
            } else {
                "No disk to install on: this computer has only the disk TheTaaJ runs from."
            }),
            Step::Disk => {
                let mut text = String::from("Choose the disk to install on. Everything on it will be erased.");
                if let Some(listed) = self.chosen() {
                    text.push_str("\n\nOn it now:");
                    for line in &listed.survey {
                        text.push('\n');
                        text.push_str(line);
                    }
                    if let Some(why) = &listed.refusal {
                        text.push_str("\n\nIt cannot be installed on: ");
                        text.push_str(why);
                    }
                }
                text
            }
            Step::User => String::from(
                "The first user: an administrator. Their name is letters, digits, - and _, starting with a lower-case letter.\n\nThe password (8 or more characters, typed twice) is typed with the US keyboard layout, which the installer has chosen: the disk's unlock at start reads US keys.",
            ),
            Step::Encryption if self.wizard.protection() == Protection::Plain => alloc::format!("{PLAIN_WARNING}\n\nPress \"I understand\" to install a plain disk, or \"Encrypt\"."),
            Step::Encryption => String::from(
                "The disk will be encrypted: it opens only with the first user's password, asked at each start. Without it, nothing on the disk can be read - there is no other way in, so do not lose it.\n\nAn old plain disk's data may still be readable in places the new system has not written over.",
            ),
            Step::Rehearse => String::from("Type the password once more, as you will at each start."),
            Step::Confirm => {
                let mut text = String::new();
                if let Some(listed) = self.chosen() {
                    text.push_str(&listed.target.title());
                    if !listed.target.serial.is_empty() {
                        text.push_str(", serial ");
                        text.push_str(&listed.target.serial);
                    }
                    text.push_str(". On it now:");
                    for line in &listed.survey {
                        text.push('\n');
                        text.push_str(line);
                    }
                }
                let how = if self.wizard.plain() { "plain (not encrypted)" } else { "encrypted" };
                text.push_str(&alloc::format!(
                    "\n\nAll of it will be erased, and TheTaaJ installed, {how}, with the user {}. Type \"{}\" and press Enter.",
                    self.wizard.user().unwrap_or("?"),
                    install::confirm::phrase(number)
                ));
                text
            }
            Step::Installing => {
                let phase = self.shown.unwrap_or(Phase::Checking);
                alloc::format!("{}.\n\n{}% done. Do not switch the computer off; the window cannot be closed until the installation ends.", phase.text(), phase.permille() / 10)
            }
            Step::Done => alloc::format!(
                "TheTaaJ is installed on disk {number}.\n\nTo start it: take out the stick or disc this system runs from, restart (the menu's Restart, or reboot in a terminal), and choose disk {number} in the computer's boot menu if it does not start by itself (often F12, F11, F8 or Escape at power-on): no boot entry was added.{}",
                if self.wizard.plain() { " At the start, log in as the user you made." } else { " At each start, log in as the user you made: their name and password unlock the disk." }
            ),
            Step::Failed => match &self.installed {
                Some((_, Err(why))) => why.clone(),
                _ => String::from("The installation did not finish."),
            },
        }
    }

    fn chosen(&self) -> Option<&Listed> {
        let number = self.wizard.disk()?.number;
        self.disks.iter().find(|listed| listed.target.number == number)
    }

    /// The step's form: its title, its text in lines, its widgets, the
    /// problem, then its buttons.
    fn build(&mut self) {
        let step = self.wizard.step();
        let inner = inset(self.app.bounds(), 16);
        let columns = (inner.width / text_width(b"m").max(1)) as usize;
        let row = gui::toolkit::text_height() + 6;
        let mut widgets = Vec::new();
        let mut buttons = Vec::new();
        self.reclaim_secrets();
        self.list = None;
        self.name = None;
        self.phrase = None;
        let rows = column(inner, &[Size::Fixed(row), Size::Fill(1), Size::Fixed(row), Size::Fixed(32)], 8);
        widgets.push(Widget::Label { rect: rows[0], text: String::from(step.title()) });
        let body = rows[1];
        let mut y = body.y;
        let line = |y: &mut i32, widgets: &mut Vec<Widget>, text: String| {
            widgets.push(Widget::Label { rect: Rect::new(body.x, *y, body.width, row), text });
            *y += row as i32;
        };
        // The step's own widgets, at the top of the body.
        match step {
            Step::Disk if !self.disks.is_empty() => {
                let height = row * (self.disks.len() as u32).clamp(1, 3) + 8;
                let mut list = List::new(Rect::new(body.x, y, body.width, height));
                list.set_items(self.disks.iter().map(|listed| listed.target.title()).collect());
                self.list = Some(widgets.len());
                widgets.push(Widget::List(list));
                y += height as i32 + 8;
            }
            Step::User => {
                // A label and its field on one row: the reader says the
                // label before the field (`Form::spoken`).
                let label_width = 150;
                let field_rect = |y: i32| Rect::new(body.x + label_width as i32, y, body.width - label_width - 60, 28);
                widgets.push(Widget::Label { rect: Rect::new(body.x, y, label_width, 28), text: String::from("Name") });
                let mut field = TextField::new(field_rect(y), NAME_MAX);
                field.set_text(&self.name_text);
                self.name = Some(widgets.len());
                widgets.push(Widget::Field(field));
                y += 36;
                for (which, label) in [(PASSWORD, "Password"), (AGAIN, "Again")] {
                    widgets.push(Widget::Label { rect: Rect::new(body.x, y, label_width, 28), text: String::from(label) });
                    let mut field = self.secrets[which].take().unwrap_or_else(secret_field);
                    field.rect = field_rect(y);
                    self.secret_at[which] = Some(widgets.len());
                    widgets.push(Widget::Field(field));
                    y += 36;
                }
                line(&mut y, &mut widgets, match self.strength {
                    Some(strength) => alloc::format!("Strength: {}. Keyboard: US.", strength.text()),
                    None => String::from("Keyboard: US."),
                });
                y += 4;
            }
            Step::Rehearse => {
                let label_width = 150;
                widgets.push(Widget::Label { rect: Rect::new(body.x, y, label_width, 28), text: String::from("Password") });
                let mut field = self.secrets[REHEARSAL].take().unwrap_or_else(secret_field);
                field.rect = Rect::new(body.x + label_width as i32, y, body.width - label_width - 60, 28);
                self.secret_at[REHEARSAL] = Some(widgets.len());
                widgets.push(Widget::Field(field));
                y += 36;
                line(&mut y, &mut widgets, String::from("Keyboard: US."));
                y += 4;
            }
            Step::Confirm => {
                line(&mut y, &mut widgets, alloc::format!("Type \"{}\":", install::confirm::phrase(self.wizard.disk().map_or(0, |identity| identity.number))));
                let mut field = TextField::new(Rect::new(body.x, y, body.width / 2, 28), 24);
                field.set_text(&self.phrase_text);
                self.phrase = Some(widgets.len());
                widgets.push(Widget::Field(field));
                y += 36;
            }
            _ => {}
        }
        let room = ((body.y + body.height as i32 - y).max(0) as u32 / row) as usize;
        for text in install::wrap(&self.text(), columns).into_iter().take(room.min(LINES + 8)) {
            line(&mut y, &mut widgets, text);
        }
        widgets.push(Widget::Label { rect: rows[2], text: self.problem.clone().unwrap_or_default() });
        // The buttons, left to right.
        let actions: &[(Action, &'static [u8])] = match step {
            Step::Welcome => &[(Action::Next, b"Next"), (Action::Close, b"Cancel")],
            Step::Disk | Step::User | Step::Rehearse => &[(Action::Next, b"Next"), (Action::Back, b"Back")],
            Step::Encryption if self.wizard.protection() == Protection::Plain => &[(Action::Encrypt, b"Encrypt"), (Action::Acknowledge, b"I understand: a plain disk"), (Action::Next, b"Next"), (Action::Back, b"Back")],
            Step::Encryption => &[(Action::Next, b"Next"), (Action::Plain, b"Do not encrypt"), (Action::Back, b"Back")],
            Step::Confirm => &[(Action::Install, b"Install"), (Action::Back, b"Back")],
            Step::Installing => &[],
            Step::Done | Step::Failed => &[(Action::Close, b"Close")],
        };
        // Each at least 96 wide with room round its label - or, when that
        // is wider than the window (the plain warning's four buttons were
        // cut at the right edge in installer-gui64-test's screenshot),
        // each just its label and a little room.
        let roomy = |label: &[u8]| (text_width(label) + 32).max(96);
        let tight = |label: &[u8]| text_width(label) + 16;
        let wide: u32 = actions.iter().map(|&(_, label)| roomy(label) + 12).sum();
        let (width_of, gap): (&dyn Fn(&[u8]) -> u32, i32) = if wide <= rows[3].width + 12 { (&roomy, 12) } else { (&tight, 8) };
        let mut x = rows[3].x;
        for &(action, label) in actions {
            let width = width_of(label);
            buttons.push((widgets.len(), action));
            widgets.push(Widget::Button(Button::new(Rect::new(x, rows[3].y, width, rows[3].height), label)));
            x += width as i32 + gap;
        }
        let mut form = Form::new(widgets);
        // The focus where the step is used: the list, the field, the
        // first button.
        if let Some(index) = self.list.or(self.name).or(self.secret_at[REHEARSAL]).or(self.phrase).or(buttons.first().map(|(index, _)| *index)) {
            form.set_focus(index);
        }
        if let (Some(index), Some(chosen)) = (self.list, self.wizard.disk().map(|identity| identity.number)) {
            // Selected as it was (toolkit 3.3's `select_row`): Down from
            // no row selected went to the second, so the first disk,
            // chosen, showed no row selected.
            if let (Some(Widget::List(list)), Some(row)) = (form.widgets.get_mut(index), self.disks.iter().position(|listed| listed.target.number == chosen)) {
                list.select_row(row);
            }
        }
        self.form = form;
        self.buttons = buttons;
        self.app.draw(&self.form);
    }
}

/// The password fields, by their place in `Installer::secrets`.
const PASSWORD: usize = 0;
const AGAIN: usize = 1;
const REHEARSAL: usize = 2;

/// A password field (toolkit 3.3): dots, never spoken or copied.
fn secret_field() -> TextField {
    let mut field = TextField::new(Rect::default(), account::PASSWORD_MAX);
    field.set_password(true);
    field
}

const PLAIN_WARNING: &str = "Not encrypted: anyone who has this disk - a stolen computer, a disk taken out - can read everything on it, the users' files and passwords' hashes too.";
