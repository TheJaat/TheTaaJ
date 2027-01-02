//! libtaajui's core (K275, k275-capi-1): the toolkit's widgets kept in a
//! tree of handles, laid out in boxes, drawn and given events - for the
//! C interface (`c`, libc/include/taaj/ui.h says what each call does).
//!
//! Why a tree of handles and not `widgets::Form`: a C program builds its
//! window from calls - make a box, add a button to it - and holds what
//! it made as handles it can use after the thing is gone. So every
//! object lives here, in `Objects`, behind a `Handle` with a generation:
//! a handle of something destroyed is found out (`Error::Stale`), never
//! followed. The widgets themselves are the toolkit's - `TextField`,
//! `List`, `toolkit::Button`'s press logic, `text_line` - so a C
//! program's window looks and behaves as a Rust program's does.
//!
//! The state is one `State` per process (one app), reached only through
//! `with`, which takes a flag first: a second call while one is in
//! progress (another thread) is `Error::Busy`, never a second `&mut`.
//! Handlers (the C callbacks) are never called with the state held:
//! what happened is gathered as `Call`s, the flag dropped, and then they
//! run - so a handler may call anything (`c` runs them).
//!
//! Nothing here touches a machine: windows are opened, drawn and read
//! through `backend` - libc's taaj/window.h on TheTaaJ, a window in
//! memory on the host, where `cargo test --features c` drives the whole
//! interface (`tests`).

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use gfx::{Format, Image, Rect, Surface};

use crate::glyphs::Glyphs;
use crate::text::{Key, Keys};
use crate::toolkit::{text_height, Button, Looks, Metric, Press, Role, Theme};
use crate::tooltip::Tooltips;
use crate::widgets::{inset, text_line, ColourPicker, ComboBox, ControlOutcome, DatePicker, Dialog, Menu, MenuBar, BarOutcome, ProgressBar, RadioGroup, Slider, SpinBox, SplitPane, StatusBar, Tabs, Toolbar, List, ListOutcome, TextField, FieldOutcome, CELL_WIDTH, DIVIDER, SCROLL_BAR};

pub mod backend;
pub mod c;
pub use crate::textview;

#[cfg(test)]
mod tests;

use backend::{Backend, RawEvent, Wait};
use textview::TextView;

/// The C header's limits (TAAJ_UI_*_MAX): each bounds what a program
/// can make the library hold, so no call takes unbounded memory.
pub const TEXT_MAX: usize = crate::textview::TEXT_MAX;
pub const ITEMS_MAX: usize = 4096;
/// The most menus on a bar, and entries in a menu (1.4): a menu's index
/// and its entry's share ACTIVATE's `index`, 16 bits each.
pub const MENU_MAX: usize = 256;
/// The most buttons a dialog has (1.4): a row of them fits a window.
pub const DIALOG_BUTTONS_MAX: usize = 4;
pub const OBJECTS_MAX: usize = 4096;
pub const TIMERS_MAX: usize = 64;
pub const WINDOWS_MAX: usize = 8;
/// A window's side (gui::protocol::SIZE_MAX).
pub const SIDE_MAX: u32 = 2048;
/// A picture's side given to a canvas.
pub const IMAGE_SIDE_MAX: u32 = 8192;
/// The interface's version, (major, minor): TAAJ_UI_VERSION_*.
pub const VERSION: (u16, u16) = (1, 4);
/// How long the loop waits on one window at a time when more than one
/// is open: libc's taaj_window_wait takes one window, so the others are
/// looked at this often.
pub const MANY_WINDOWS_SLICE_MS: i32 = 20;
/// The most window messages taken in one turn of the loop, so that a
/// flood of pointer reports cannot hold off timers and drawing.
const EVENTS_PER_TURN: usize = 64;

/// The C header's TAAJ_UI_E* codes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Error {
    Invalid = -1,
    Stale = -2,
    Kind = -3,
    Busy = -4,
    NoWindow = -5,
    Range = -6,
    /// Nothing to answer (k275-capi-2): no copy asked, no paste waiting.
    Nothing = -7,
}

impl Error {
    pub fn code(self) -> i32 {
        self as i32
    }
}

/// TAAJ_UI_SIGNAL_*.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Signal {
    Clicked = 1,
    Toggled = 2,
    Changed = 3,
    Activate = 4,
    Selected = 5,
    Draw = 6,
    Pointer = 7,
    Key = 8,
    Close = 9,
    Destroy = 10,
    /// The clipboard (k275-capi-2): Ctrl+Shift+C, X or V, sent to the
    /// window when the focused widget has no text of its own to answer
    /// with (an entry and a text view answer themselves).
    Copy = 11,
    Cut = 12,
    Paste = 13,
    /// The window's theme changed (k275-theme-1): sent once per real
    /// change of light, dark or high contrast, after the window's
    /// widgets were redrawn and its drawing areas asked again.
    Theme = 14,
}

impl Signal {
    pub fn from_code(code: i32) -> Option<Signal> {
        Some(match code {
            1 => Signal::Clicked,
            2 => Signal::Toggled,
            3 => Signal::Changed,
            4 => Signal::Activate,
            5 => Signal::Selected,
            6 => Signal::Draw,
            7 => Signal::Pointer,
            8 => Signal::Key,
            9 => Signal::Close,
            10 => Signal::Destroy,
            11 => Signal::Copy,
            12 => Signal::Cut,
            13 => Signal::Paste,
            14 => Signal::Theme,
            _ => return None,
        })
    }
}

/// TAAJ_UI_KEY_* and TAAJ_UI_MOD_*.
pub mod keys {
    pub const ENTER: u32 = 0x110001;
    pub const BACKSPACE: u32 = 0x110002;
    pub const DELETE: u32 = 0x110003;
    pub const TAB: u32 = 0x110004;
    pub const UP: u32 = 0x110005;
    pub const DOWN: u32 = 0x110006;
    pub const LEFT: u32 = 0x110007;
    pub const RIGHT: u32 = 0x110008;
    pub const HOME: u32 = 0x110009;
    pub const END: u32 = 0x11000A;
    pub const PAGE_UP: u32 = 0x11000B;
    pub const PAGE_DOWN: u32 = 0x11000C;
    pub const ESCAPE: u32 = 0x11000D;
    pub const SHIFT: u32 = 1;
    pub const CONTROL: u32 = 2;
}

/// The left button's bit in a pointer report.
const LEFT_BUTTON: u8 = 1;
/// The Escape key's code (Linux's, as the display sends every key).
const ESCAPE_CODE: u16 = 1;
/// F10's: it opens the window's menu bar (1.4), as in every desktop.
const F10_CODE: u16 = 68;

/// struct taaj_ui_event, as C lays it out (tests check the offsets the
/// header's _Static_asserts in notes.c check).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CEvent {
    pub signal: i32,
    pub index: i32,
    pub x: i32,
    pub y: i32,
    pub buttons: u32,
    pub clicks: i32,
    pub key: u32,
    pub modifiers: u32,
    pub checked: i32,
    pub width: u32,
    pub height: u32,
    pub canvas: *mut c_void,
}

impl CEvent {
    pub fn new(signal: Signal) -> CEvent {
        CEvent { signal: signal as i32, index: -1, x: 0, y: 0, buttons: 0, clicks: 0, key: 0, modifiers: 0, checked: 0, width: 0, height: 0, canvas: core::ptr::null_mut() }
    }
}

/// A C handler: taaj_ui_callback. Option of a fn pointer is the C NULL
/// pointer's (Rust guarantees it), so a NULL callback reads as None.
pub type Callback = extern "C" fn(*mut c_void, *const CEvent, *mut c_void);
/// taaj_ui_timer_callback.
pub type TimerCallback = extern "C" fn(*mut c_void) -> i32;
/// taaj_ui_chosen_callback (k275-chooser-1): the window, the status
/// (TAAJ_UI_CHOSEN_*), the picked file's descriptor (-1 if none), its
/// name ("" if none), the user data.
pub type ChosenCallback = extern "C" fn(*mut c_void, i32, i32, *const core::ffi::c_char, *mut c_void);

/// A window's file choice waiting for its answer (k275-chooser-1).
#[derive(Clone, Copy)]
pub struct Choosing {
    pub save: bool,
    pub callback: ChosenCallback,
    pub data: *mut c_void,
}

// ---- handles ------------------------------------------------------------------

/// A slot's place and generation: (generation << 32) | (place + 1), so
/// never 0 (C's NULL). Handed to C as a pointer-sized value that is not
/// an address.
#[derive(Clone, Copy, PartialEq, Eq, Debug, PartialOrd, Ord)]
pub struct Handle(pub u64);

impl Handle {
    fn new(place: usize, generation: u32) -> Handle {
        Handle((u64::from(generation) << 32) | (place as u64 + 1))
    }

    fn place(self) -> Option<usize> {
        (self.0 as u32 as usize).checked_sub(1)
    }

    fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }
}

/// Every generation ever given, over every app this process makes: a
/// handle from an app destroyed never matches an object of the next.
static GENERATIONS: AtomicU32 = AtomicU32::new(1);

fn next_generation() -> u32 {
    // 0 is skipped so that a handle is never all of its high half 0 by
    // chance of the count wrapping (4 billion objects later).
    loop {
        let generation = GENERATIONS.fetch_add(1, Ordering::Relaxed);
        if generation != 0 {
            return generation;
        }
    }
}

struct Slot {
    generation: u32,
    object: Option<Object>,
}

/// Every widget and canvas, by handle.
#[derive(Default)]
pub struct Objects {
    slots: Vec<Slot>,
    free: Vec<usize>,
    live: usize,
}

impl Objects {
    fn insert(&mut self, object: Object) -> Result<Handle, Error> {
        if self.live >= OBJECTS_MAX {
            return Err(Error::Range);
        }
        let generation = next_generation();
        let place = match self.free.pop() {
            Some(place) => place,
            None => {
                self.slots.push(Slot { generation: 0, object: None });
                self.slots.len() - 1
            }
        };
        let slot = self.slots.get_mut(place).ok_or(Error::Range)?;
        slot.generation = generation;
        slot.object = Some(object);
        self.live += 1;
        Ok(Handle::new(place, generation))
    }

    fn slot(&self, handle: Handle) -> Result<&Slot, Error> {
        let slot = handle.place().and_then(|place| self.slots.get(place)).ok_or(Error::Stale)?;
        if slot.generation != handle.generation() || slot.object.is_none() {
            return Err(Error::Stale);
        }
        Ok(slot)
    }

    pub fn get(&self, handle: Handle) -> Result<&Object, Error> {
        self.slot(handle)?.object.as_ref().ok_or(Error::Stale)
    }

    pub fn get_mut(&mut self, handle: Handle) -> Result<&mut Object, Error> {
        self.slot(handle)?;
        let place = handle.place().ok_or(Error::Stale)?;
        self.slots.get_mut(place).and_then(|slot| slot.object.as_mut()).ok_or(Error::Stale)
    }

    fn remove(&mut self, handle: Handle) -> Option<Object> {
        self.slot(handle).ok()?;
        let place = handle.place()?;
        let object = self.slots.get_mut(place)?.object.take()?;
        self.free.push(place);
        self.live -= 1;
        Some(object)
    }

    pub fn live(&self) -> usize {
        self.live
    }

    fn handles(&self) -> Vec<Handle> {
        self.slots.iter().enumerate().filter(|(_, slot)| slot.object.is_some()).map(|(place, slot)| Handle::new(place, slot.generation)).collect()
    }
}

// ---- objects ------------------------------------------------------------------

/// A handler connected to an object.
#[derive(Clone, Copy)]
struct Handler {
    id: i32,
    signal: Signal,
    callback: Callback,
    data: *mut c_void,
}

/// One object: a widget (windows are widgets) or a canvas.
pub struct Object {
    pub kind: Kind,
    /// The container it is in.
    parent: Option<Handle>,
    /// Where it is, in its space: its window's, or the scroll area's
    /// it is inside (each scroll area's content has its own (0, 0)).
    pub rect: Rect,
    /// taaj_ui_widget_set_size_request.
    request: (u32, u32),
    handlers: Vec<Handler>,
    /// taaj_ui_widget_set_tooltip (1.4).
    tooltip: Option<String>,
}

pub enum Kind {
    // Boxed: a window's data (its theme, keys, glyphs) is far bigger than
    // any widget's.
    Window(alloc::boxed::Box<WindowData>),
    Box(BoxData),
    Scroll(ScrollData),
    Label(String),
    Button(ButtonData),
    Entry(TextField),
    Check(CheckData),
    List(List),
    Text(TextView),
    Drawing(DrawingData),
    Canvas(CanvasData),
    /// A drop-down (1.4, widgets-1).
    Combo(ComboBox),
    /// Radio buttons, one group (1.4).
    Radio(RadioGroup),
    /// A menu bar (1.4): in the tree; its open menu over the window.
    MenuBar(MenuBar),
    /// A menu (1.4), in no tree: opened over a window at a place.
    Menu(MenuData),
    /// A dialog (1.4), in no tree: shown over a window.
    Dialog(DialogData),
    /// Tabs (1.4): the bar, and a page for each title - its children,
    /// only the shown one laid out over the room, drawn, hit and in the
    /// Tab order.
    Tabs(TabsData),
    /// A split pane (1.4): two children either side of a divider the
    /// user moves.
    Split(SplitData),
    /// A progress bar (1.4): never focused.
    Progress(ProgressBar),
    /// A slider (1.4).
    Slider(Slider),
    /// A spin box (1.4).
    Spin(SpinBox),
    /// A toolbar (1.4): a row of buttons, one Tab stop; CLICKED with the
    /// button's index.
    Toolbar(Toolbar),
    /// A status bar (1.4): a line of text, never focused.
    Status(StatusBar),
    /// A date picker (1.4): a month's calendar, a day chosen.
    Date(DatePicker),
    /// A colour picker (1.4): the accent palette's swatches, `#rrggbb`.
    Colour(ColourPicker),
}

/// The most buttons a toolbar holds (1.4).
pub const TOOLBAR_MAX: usize = 32;

/// A split pane's (1.4): the divider, the two sides' widgets.
pub struct SplitData {
    pub pane: SplitPane,
    /// The first side's, then the second's: a side stays where it is
    /// when the other is destroyed.
    pub children: [Option<Handle>; 2],
    /// Where the program put the divider before there was room for it;
    /// `SPLIT_HALF`: in the middle. Taken at the first layout with room.
    pub wanted: Option<u32>,
}

/// A split pane's divider first placed in its middle.
pub const SPLIT_HALF: u32 = u32::MAX;
/// The least each side of a split keeps, in pixels.
pub const SPLIT_LEAST: u32 = 16;
/// A spin box's buttons' width (the toolkit's).
const SPIN_BUTTONS: u32 = 18;

/// A menu to open at a place (1.4): its entries, and the menu while
/// open over a window.
pub struct MenuData {
    pub items: Vec<String>,
    pub open: Option<Menu>,
}

/// A question over a window (1.4): its message and buttons' labels, and
/// the dialog while shown.
pub struct DialogData {
    pub message: String,
    pub buttons: Vec<&'static str>,
    pub open: Option<Dialog>,
}

pub struct TabsData {
    pub bar: Tabs,
    pub pages: Vec<Handle>,
}

impl TabsData {
    /// The page shown.
    fn shown(&self) -> Option<Handle> {
        self.bar.selected().and_then(|at| self.pages.get(at).copied())
    }
}


impl Kind {
    /// The signals a kind sends: connecting another is `Error::Kind`.
    fn sends(&self, signal: Signal) -> bool {
        use Signal::*;
        match signal {
            Destroy => !matches!(self, Kind::Canvas(_)),
            Clicked => matches!(self, Kind::Button(_) | Kind::Toolbar(_)),
            Toggled => matches!(self, Kind::Check(_)),
            Changed => matches!(self, Kind::Entry(_) | Kind::Text(_) | Kind::Split(_) | Kind::Slider(_) | Kind::Spin(_) | Kind::Date(_) | Kind::Colour(_)),
            Activate => matches!(self, Kind::Entry(_) | Kind::List(_) | Kind::MenuBar(_) | Kind::Menu(_) | Kind::Dialog(_)),
            Selected => matches!(self, Kind::List(_) | Kind::Combo(_) | Kind::Radio(_) | Kind::Tabs(_)),
            Draw | Pointer => matches!(self, Kind::Drawing(_)),
            Key => matches!(self, Kind::Drawing(_) | Kind::Window(_)),
            Close | Copy | Cut | Paste | Theme => matches!(self, Kind::Window(_)),
        }
    }

    /// Takes the keyboard's focus.
    fn focusable(&self) -> bool {
        match self {
            Kind::Button(_) | Kind::Entry(_) | Kind::Check(_) | Kind::List(_) | Kind::Text(_) | Kind::Combo(_) | Kind::Radio(_) | Kind::Tabs(_) | Kind::Split(_) | Kind::Slider(_) | Kind::Spin(_) | Kind::Date(_) | Kind::Colour(_) => true,
            // A stop only with a button drawn, as in a Rust form: one too
            // narrow for any would take the focus and show no ring. Not
            // yet laid out (no width): a stop if it has a button - the
            // first focus is chosen as widgets are added, and `prepare`
            // moves it on if the layout leaves none drawn.
            Kind::Toolbar(bar) if bar.rect.width == 0 => !bar.labels().is_empty(),
            Kind::Toolbar(bar) => bar.shown() > 0,
            Kind::Drawing(drawing) => drawing.focusable,
            _ => false,
        }
    }
}

pub struct WindowData {
    /// The backend's window.
    pub id: usize,
    pub title: String,
    pub child: Option<Handle>,
    pub focus: Option<Handle>,
    /// The widget a press went to: it gets the pointer until the
    /// buttons are let go (a button pressed and let go elsewhere is no
    /// click; a list's scroll bar dragged).
    grab: Option<Handle>,
    buttons: u8,
    shift: bool,
    keys: Keys,
    pub width: u32,
    pub height: u32,
    pub format: Format,
    pub theme: Theme,
    looks: Looks,
    /// The accent colour as last told (look-1), 0xRRGGBB: `theme` is
    /// made with it.
    accent: u32,
    /// Reduce motion, as last told (widgets-1): busy progress bars stand
    /// still, as in high contrast.
    reduce_motion: bool,
    glyphs: Option<Glyphs>,
    /// The window has the keyboard (drawn as focused).
    active: bool,
    /// Something changed: lay out and draw again.
    pub dirty: bool,
    /// The display asked for a copy and the window's COPY or CUT
    /// handlers are being called: taaj_ui_clipboard_offer_text may
    /// answer, once (k275-capi-2). Cleared by the first answer and after
    /// the handlers (`Call::Over`) - so an answer outside them, or a
    /// second one, is `Error::Nothing`, never an offer the display would
    /// refuse ("offered a copy nobody asked for").
    copy_asked: bool,
    /// A paste the window's PASTE handlers are being called with, to be
    /// read by taaj_ui_clipboard_paste_text; gone after them.
    paste: Option<String>,
    /// The file choice asked and not yet answered (k275-chooser-1): its
    /// callback is called once, with the answer - or CANCELLED when the
    /// window goes first.
    choosing: Option<Choosing>,
    /// A save picked and not yet said done (taaj_ui_choose_done).
    saving: bool,
    /// Ctrl held, as last told (1.4).
    control: bool,
    /// The open drop-down's list and its popup (widgets-1).
    list: Option<ListPopup>,
    /// The tooltip's popup: the backend's window.
    tip: Option<usize>,
    /// When tooltips show (gui::tooltip).
    tips: Tooltips,
    /// The display asked for every pointer move (the window has tooltips).
    motion: bool,
    /// Tab moved the focus since the last draw: the keys' (its tooltip
    /// shows), not a press's or the program's.
    tabbed: bool,
    /// What lies over the window and has the keys and the pointer to
    /// itself (1.4): a menu bar's open menu, a menu, or a dialog.
    overlay: Option<Handle>,
}

/// A drop-down's open list (widgets-1): in a popup of the display's, or
/// refused one and drawn over the window.
pub struct ListPopup {
    /// The drop-down.
    combo: Handle,
    /// The popup, the backend's window; None: refused, drawn inline.
    id: Option<usize>,
    /// The list where the drop-down places it (`ComboBox::list_rect`),
    /// in the drop-down's space: a popup's pointer is given to it there.
    space: Rect,
    /// The same in the window's coordinates.
    rect: Rect,
}

pub struct BoxData {
    pub vertical: bool,
    pub spacing: u32,
    pub margin: u32,
    /// Each child and whether it takes a share of the room left.
    pub children: Vec<(Handle, bool)>,
}

pub struct ScrollData {
    pub child: Option<Handle>,
    /// How far down the content is scrolled, in pixels.
    pub offset: u32,
    /// The content's height, as last laid out.
    content: u32,
    /// The thumb held by the pointer: where in it.
    dragging: Option<i32>,
}

pub struct ButtonData {
    pub label: String,
    /// The toolkit's press logic (its label unused: this one's is
    /// owned and may be any text, `label`).
    press: Button,
}

pub struct CheckData {
    pub label: String,
    pub checked: bool,
    /// The left button went down on it and is still down.
    held: bool,
}

pub struct DrawingData {
    pub min: (u32, u32),
    pub focusable: bool,
    /// What the program drew, its size's pixels (rect's size).
    pixels: Vec<u32>,
    size: (u32, u32),
    /// To be drawn again (queue_draw, a new size, a new theme).
    pub wanted: bool,
}

pub struct CanvasData {
    /// The drawing area it draws on.
    drawing: Handle,
    /// The colour, as a pixel of the window's format.
    colour: u32,
}

impl Object {
    fn new(kind: Kind) -> Object {
        Object { kind, parent: None, rect: Rect::default(), request: (0, 0), handlers: Vec::new(), tooltip: None }
    }
}

// ---- calls to C -------------------------------------------------------------------

/// A handler to call, once the state is let go.
pub enum Call {
    Signal { callback: Callback, widget: Handle, event: CEvent, data: *mut c_void },
    /// The window's clipboard handlers have all run: its copy ask and
    /// its paste are over (k275-capi-2).
    Over { window: Handle },
    /// A file choice's answer (k275-chooser-1): `name` ends with a 0.
    Chosen { callback: ChosenCallback, window: Handle, status: i32, fd: i32, name: Vec<u8>, data: *mut c_void },
}

struct Timer {
    id: i32,
    interval: u64,
    due: u64,
    callback: TimerCallback,
    data: *mut c_void,
    /// Being run now: a remove from its own callback is seen after.
    running: bool,
    removed: bool,
}

/// Everything one app has.
pub struct State {
    /// The app's handle: a number given once per process.
    pub app: u64,
    pub backend: Backend,
    pub objects: Objects,
    pub windows: Vec<Handle>,
    timers: Vec<Timer>,
    next_id: i32,
    pub calls: Vec<Call>,
    /// taaj_ui_app_quit was asked.
    pub quit: bool,
    /// The loop is running (taaj_ui_app_run or _iterate): it is not
    /// entered again, and the app is not destroyed under it.
    pub running: bool,
    /// Widgets with a tooltip (1.4): none, and no window looks for them.
    tooltips: usize,
    /// A list kept for walking a window's tree at each draw (1.4).
    scratch: Vec<Handle>,
    /// Dialogs' button labels, each text kept once (`static_label`).
    labels: Vec<&'static str>,
}

/// The most different dialog button labels a program keeps, and the
/// most bytes of each: 256 x 64 - what a program can leave kept.
const LABELS_MAX: usize = 256;
pub const LABEL_MAX: usize = 64;

/// The one app's state, and the flag that guards it.
struct Global {
    taken: AtomicBool,
    state: core::cell::UnsafeCell<Option<State>>,
}

// Safety: `state` is reached only by `with`, which holds `taken` (an
// atomic swap) for exactly as long as the &mut it gives out lives.
unsafe impl Sync for Global {}

static GLOBAL: Global = Global { taken: AtomicBool::new(false), state: core::cell::UnsafeCell::new(None) };
/// The app numbers given, so a handle of an app destroyed is never the
/// next one's.
static APPS: AtomicU64 = AtomicU64::new(1);

/// Lets go of the flag when dropped - on the host a test's assertion
/// unwinding through `with` must not leave the state taken for the next.
struct Taken;

impl Drop for Taken {
    fn drop(&mut self) {
        GLOBAL.taken.store(false, Ordering::Release);
    }
}

/// `f` with the state, the app there or not; Busy if the state is
/// already taken.
pub fn with_global<R>(f: impl FnOnce(&mut Option<State>) -> R) -> Result<R, Error> {
    if GLOBAL.taken.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
        return Err(Error::Busy);
    }
    let _taken = Taken;
    // Safety: `taken` is ours until `_taken` drops, after `f`.
    let state = unsafe { &mut *GLOBAL.state.get() };
    Ok(f(state))
}

/// `f` with the app's state; Stale if there is no app.
pub fn with<R>(f: impl FnOnce(&mut State) -> Result<R, Error>) -> Result<R, Error> {
    with_global(|state| match state {
        Some(state) => f(state),
        None => Err(Error::Stale),
    })?
}

/// `f` with the app's state, if `app` is its handle.
pub fn with_app<R>(app: u64, f: impl FnOnce(&mut State) -> Result<R, Error>) -> Result<R, Error> {
    with(|state| if state.app == app && app != 0 { f(state) } else { Err(Error::Stale) })
}

/// Makes the app. Busy if there is one.
pub fn app_new(backend: Backend) -> Result<u64, Error> {
    with_global(|state| {
        if state.is_some() {
            return Err(Error::Busy);
        }
        let app = APPS.fetch_add(1, Ordering::Relaxed);
        *state = Some(State { app, backend, objects: Objects::default(), windows: Vec::new(), timers: Vec::new(), next_id: 1, calls: Vec::new(), quit: false, running: false, tooltips: 0, scratch: Vec::new(), labels: Vec::new() });
        Ok(app)
    })?
}

/// Destroys the app and everything in it: the DESTROY handlers to call.
pub fn app_destroy(app: u64) -> Result<Vec<Call>, Error> {
    with_global(|global| {
        let state = global.as_mut().ok_or(Error::Stale)?;
        if state.app != app || app == 0 {
            return Err(Error::Stale);
        }
        if state.running {
            return Err(Error::Busy);
        }
        // Each top object (a window, or a widget in nothing) with what
        // is inside it, so every DESTROY handler is called once.
        for handle in state.objects.handles() {
            if state.objects.get(handle).is_ok_and(|object| object.parent.is_none()) {
                state.destroy(handle);
            }
        }
        let calls = core::mem::take(&mut state.calls);
        *global = None;
        Ok(calls)
    })?
}

// ---- the state's work ---------------------------------------------------------------

impl State {
    fn fresh_id(&mut self) -> i32 {
        let id = self.next_id;
        // Ids are positive: a negative return is an error.
        self.next_id = if self.next_id == i32::MAX { 1 } else { self.next_id + 1 };
        id
    }

    pub fn make(&mut self, kind: Kind) -> Result<Handle, Error> {
        self.objects.insert(Object::new(kind))
    }

    pub fn object(&self, handle: Handle) -> Result<&Object, Error> {
        self.objects.get(handle)
    }

    pub fn object_mut(&mut self, handle: Handle) -> Result<&mut Object, Error> {
        self.objects.get_mut(handle)
    }

    /// The window `handle` is in (itself, for a window), if any.
    pub fn window_of(&self, handle: Handle) -> Option<Handle> {
        let mut at = handle;
        // Bounded by the objects there are: a tree has no cycles (`adopt`
        // refuses one), but a walk never trusts that.
        for _ in 0..=OBJECTS_MAX {
            let object = self.objects.get(at).ok()?;
            if matches!(object.kind, Kind::Window(_)) {
                return Some(at);
            }
            at = object.parent?;
        }
        None
    }

    /// The looks of the window `handle` is in - a window, or a widget
    /// inside one (k275-theme-1): the theme taaj_ui_theme_* answer from.
    /// A widget in no window yet is `Error::Invalid` (as grab_focus's), a
    /// canvas `Error::Kind` (it is no widget).
    pub fn looks_of(&self, handle: Handle) -> Result<Looks, Error> {
        self.look_of(handle).map(|(looks, _)| looks)
    }

    /// `looks_of` and the window's accent colour (look-1): what the
    /// theme's colours are answered from.
    pub fn look_of(&self, handle: Handle) -> Result<(Looks, u32), Error> {
        if matches!(self.objects.get(handle)?.kind, Kind::Canvas(_)) {
            return Err(Error::Kind);
        }
        let window = self.window_of(handle).ok_or(Error::Invalid)?;
        match &self.objects.get(window)?.kind {
            Kind::Window(data) => Ok((data.looks, data.accent)),
            _ => Err(Error::Kind),
        }
    }

    /// The window marked to be drawn again.
    pub fn touch(&mut self, handle: Handle) {
        if let Some(window) = self.window_of(handle) {
            if let Ok(Object { kind: Kind::Window(data), .. }) = self.objects.get_mut(window) {
                data.dirty = true;
            }
        }
    }

    pub fn window_mut(&mut self, handle: Handle) -> Result<&mut WindowData, Error> {
        match &mut self.objects.get_mut(handle)?.kind {
            Kind::Window(data) => Ok(data),
            _ => Err(Error::Kind),
        }
    }

    /// Opens a window.
    pub fn window_new(&mut self, title: &str, width: u32, height: u32) -> Result<Handle, Error> {
        if width == 0 || height == 0 || width > SIDE_MAX || height > SIDE_MAX {
            return Err(Error::Invalid);
        }
        if self.windows.len() >= WINDOWS_MAX || self.objects.live() >= OBJECTS_MAX {
            return Err(Error::Range);
        }
        let id = self.backend.open(title, width, height).ok_or(Error::NoWindow)?;
        let format = self.backend.format(id);
        let looks = Looks::default();
        let data = WindowData {
            id,
            title: String::from(title),
            child: None,
            focus: None,
            grab: None,
            buttons: 0,
            shift: false,
            keys: Keys::new(),
            width,
            height,
            format,
            theme: Theme::of(format, looks),
            looks,
            accent: crate::accent::DEFAULT,
            reduce_motion: false,
            glyphs: None,
            active: true,
            dirty: true,
            copy_asked: false,
            paste: None,
            choosing: None,
            saving: false,
            control: false,
            list: None,
            tip: None,
            tips: Tooltips::new(),
            motion: false,
            tabbed: false,
            overlay: None,
        };
        match self.make(Kind::Window(alloc::boxed::Box::new(data))) {
            Ok(handle) => {
                self.windows.push(handle);
                Ok(handle)
            }
            Err(error) => {
                self.backend.close(id);
                Err(error)
            }
        }
    }

    /// `child` put into `container` (its owner from now): Busy if it is
    /// in one already; Invalid for a window, itself, or a container it
    /// holds (a cycle).
    fn adopt(&mut self, container: Handle, child: Handle) -> Result<(), Error> {
        let object = self.objects.get(child)?;
        // Windows, canvases, and menus and dialogs (opened over a window,
        // in no tree) are nobody's children.
        if matches!(object.kind, Kind::Window(_) | Kind::Canvas(_) | Kind::Menu(_) | Kind::Dialog(_)) {
            return Err(Error::Kind);
        }
        if object.parent.is_some() {
            return Err(Error::Busy);
        }
        // `child` has no parent, so it holds `container` only if
        // `container`'s parents lead to it.
        let mut at = Some(container);
        for _ in 0..=OBJECTS_MAX {
            let Some(handle) = at else { break };
            if handle == child {
                return Err(Error::Invalid);
            }
            at = self.objects.get(handle)?.parent;
        }
        self.objects.get_mut(child)?.parent = Some(container);
        Ok(())
    }

    /// A page added to tabs (1.4): `child` shown under `title`. Its index.
    pub fn tabs_append(&mut self, tabs: Handle, title: String, child: Handle) -> Result<i32, Error> {
        let Kind::Tabs(data) = &self.objects.get(tabs)?.kind else { return Err(Error::Kind) };
        if data.pages.len() >= ITEMS_MAX {
            return Err(Error::Range);
        }
        self.adopt(tabs, child)?;
        let Kind::Tabs(data) = &mut self.objects.get_mut(tabs)?.kind else { return Err(Error::Kind) };
        data.pages.push(child);
        let at = data.bar.push(&title);
        self.after_adding(tabs, child);
        Ok(at as i32)
    }

    /// A side added to a split pane (1.4): the first, then the second.
    pub fn split_add(&mut self, split: Handle, child: Handle) -> Result<(), Error> {
        let Kind::Split(data) = &self.objects.get(split)?.kind else { return Err(Error::Kind) };
        let Some(side) = data.children.iter().position(Option::is_none) else { return Err(Error::Range) };
        self.adopt(split, child)?;
        if let Kind::Split(data) = &mut self.objects.get_mut(split)?.kind {
            data.children[side] = Some(child);
        }
        self.after_adding(split, child);
        Ok(())
    }

    pub fn box_add(&mut self, container: Handle, child: Handle, expand: bool) -> Result<(), Error> {
        let Kind::Box(data) = &self.objects.get(container)?.kind else { return Err(Error::Kind) };
        if data.children.len() >= OBJECTS_MAX {
            return Err(Error::Range);
        }
        self.adopt(container, child)?;
        if let Kind::Box(data) = &mut self.objects.get_mut(container)?.kind {
            data.children.push((child, expand));
        }
        self.after_adding(container, child);
        Ok(())
    }

    /// The one child of a window or a scroll area: one already there is
    /// destroyed (it was the container's).
    pub fn set_child(&mut self, container: Handle, child: Handle) -> Result<(), Error> {
        let old = match &self.objects.get(container)?.kind {
            Kind::Window(data) => data.child,
            Kind::Scroll(data) => data.child,
            _ => return Err(Error::Kind),
        };
        if old == Some(child) {
            return Ok(());
        }
        self.adopt(container, child)?;
        if let Some(old) = old {
            self.destroy(old);
        }
        match &mut self.objects.get_mut(container)?.kind {
            Kind::Window(data) => data.child = Some(child),
            Kind::Scroll(data) => {
                data.child = Some(child);
                data.offset = 0;
            }
            _ => {}
        }
        self.after_adding(container, child);
        Ok(())
    }

    /// A widget added to a window: drawn, and given the focus if the
    /// window has none and it takes it.
    fn after_adding(&mut self, container: Handle, child: Handle) {
        self.touch(container);
        let Some(window) = self.window_of(container) else { return };
        let has_focus = match &self.objects.get(window).map(|o| &o.kind) {
            Ok(Kind::Window(data)) => data.focus.is_some_and(|focus| self.objects.get(focus).is_ok()),
            _ => true,
        };
        if !has_focus {
            if let Some(first) = self.focusable_in(child).first().copied() {
                if let Ok(data) = self.window_mut(window) {
                    data.focus = Some(first);
                }
            }
        }
    }

    /// Destroys `handle` and everything in it, taking it out of its
    /// container; the DESTROY handlers go to `calls`.
    pub fn destroy(&mut self, handle: Handle) {
        let Ok(object) = self.objects.get(handle) else { return };
        // Out of its container first.
        if let Some(parent) = object.parent {
            if let Ok(container) = self.objects.get_mut(parent) {
                match &mut container.kind {
                    Kind::Box(data) => data.children.retain(|&(child, _)| child != handle),
                    Kind::Split(data) => data.children.iter_mut().filter(|side| **side == Some(handle)).for_each(|side| *side = None),
                    Kind::Scroll(data) if data.child == Some(handle) => data.child = None,
                    Kind::Tabs(data) => {
                        if let Some(at) = data.pages.iter().position(|&page| page == handle) {
                            data.pages.remove(at);
                            data.bar.remove(at);
                        }
                    }
                    Kind::Window(data) if data.child == Some(handle) => data.child = None,
                    _ => {}
                }
            }
            self.touch(parent);
        }
        // Then it and everything inside, the innermost first (each
        // DESTROY handler sees its own; the order is the tree's).
        let mut order = Vec::new();
        self.subtree(handle, &mut order);
        // An open menu bar, menu or dialog among them: its window is free
        // again. A window among them: what was open over it is closed.
        for window in self.windows.clone() {
            let Ok(data) = self.window_mut(window) else { continue };
            let Some(overlay) = data.overlay else { continue };
            if order.contains(&overlay) {
                data.overlay = None;
                data.dirty = true;
            } else if order.contains(&window) {
                data.overlay = None;
                self.close_overlay_object(overlay);
            }
        }
        for &gone in order.iter().rev() {
            let Some(object) = self.objects.remove(gone) else { continue };
            if object.tooltip.is_some() {
                self.tooltips -= 1;
            }
            match &object.kind {
                Kind::Window(data) => {
                    for popup in data.list.as_ref().and_then(|list| list.id).into_iter().chain(data.tip) {
                        self.backend.close(popup);
                    }
                    self.backend.close(data.id);
                    self.windows.retain(|&window| window != gone);
                    // A choice still waiting is answered now, so its
                    // callback is called once whatever happens (the
                    // display gives the choice up with the window).
                    if let Some(choosing) = data.choosing {
                        self.calls.push(chosen_call(choosing, gone, backend::CANCELLED, -1, ""));
                    }
                }
                // A canvas of a drawing area destroyed in its own DRAW
                // handler is stale at once.
                Kind::Drawing(_) => {
                    for canvas in self.objects.handles() {
                        if matches!(self.objects.get(canvas).map(|o| &o.kind), Ok(Kind::Canvas(CanvasData { drawing, .. })) if *drawing == gone) {
                            self.objects.remove(canvas);
                        }
                    }
                }
                _ => {}
            }
            for handler in object.handlers.iter().filter(|handler| handler.signal == Signal::Destroy) {
                self.calls.push(Call::Signal { callback: handler.callback, widget: gone, event: CEvent::new(Signal::Destroy), data: handler.data });
            }
        }
    }

    /// `handle` and what it holds, each before what it holds.
    fn subtree(&self, handle: Handle, out: &mut Vec<Handle>) {
        let mut stack = vec![handle];
        while let Some(at) = stack.pop() {
            let Ok(object) = self.objects.get(at) else { continue };
            out.push(at);
            if out.len() > OBJECTS_MAX {
                return;
            }
            match &object.kind {
                Kind::Window(data) => stack.extend(data.child),
                Kind::Scroll(data) => stack.extend(data.child),
                Kind::Box(data) => stack.extend(data.children.iter().rev().map(|&(child, _)| child)),
                Kind::Tabs(data) => stack.extend(data.pages.iter().rev().copied()),
                Kind::Split(data) => stack.extend(data.children.iter().rev().flatten().copied()),
                _ => {}
            }
        }
    }

    /// Whether `handle` shows: not on a page of tabs that shows another.
    fn is_shown(&self, handle: Handle) -> bool {
        let mut at = handle;
        for _ in 0..=OBJECTS_MAX {
            let Ok(object) = self.objects.get(at) else { return false };
            let Some(parent) = object.parent else { return true };
            if let Ok(Object { kind: Kind::Tabs(data), .. }) = self.objects.get(parent) {
                if data.shown() != Some(at) {
                    return false;
                }
            }
            at = parent;
        }
        false
    }

    /// The widgets under `handle` that take the focus, in the order
    /// Tab visits them (the tree's).
    fn focusable_in(&self, handle: Handle) -> Vec<Handle> {
        let mut all = Vec::new();
        self.subtree(handle, &mut all);
        // A split pane's divider comes between its sides, not before
        // them: the first side's widgets first (a form in a split starts
        // at its field). The last split first, so one inside the first
        // side of another is in order before that one moves.
        for at in (0..all.len()).rev() {
            let Ok(Object { kind: Kind::Split(data), .. }) = self.objects.get(all[at]) else { continue };
            let Some(first) = data.children[0] else { continue };
            let mut side = Vec::new();
            self.subtree(first, &mut side);
            let end = (at + 1 + side.len()).min(all.len());
            all[at..end].rotate_left(1);
        }
        all.retain(|&h| self.objects.get(h).is_ok_and(|object| object.kind.focusable()) && self.is_shown(h));
        all
    }

    pub fn connect(&mut self, handle: Handle, signal: Signal, callback: Callback, data: *mut c_void) -> Result<i32, Error> {
        let object = self.objects.get(handle)?;
        if !object.kind.sends(signal) {
            return Err(Error::Kind);
        }
        if object.handlers.len() >= TIMERS_MAX {
            return Err(Error::Range);
        }
        let id = self.fresh_id();
        self.objects.get_mut(handle)?.handlers.push(Handler { id, signal, callback, data });
        Ok(id)
    }

    pub fn disconnect(&mut self, handle: Handle, id: i32) -> Result<(), Error> {
        let object = self.objects.get_mut(handle)?;
        let before = object.handlers.len();
        object.handlers.retain(|handler| handler.id != id);
        if object.handlers.len() == before {
            return Err(Error::Invalid);
        }
        Ok(())
    }

    /// `event` to every handler of its signal on `handle`, in the order
    /// they were connected.
    fn emit(&mut self, handle: Handle, event: CEvent) {
        let Ok(object) = self.objects.get(handle) else { return };
        for handler in &object.handlers {
            if handler.signal as i32 == event.signal {
                self.calls.push(Call::Signal { callback: handler.callback, widget: handle, event, data: handler.data });
            }
        }
    }

    pub fn grab_focus(&mut self, handle: Handle) -> Result<(), Error> {
        if !self.objects.get(handle)?.kind.focusable() {
            return Err(Error::Kind);
        }
        // On a page of tabs that shows another (1.4): it cannot have the
        // keys while it is not drawn.
        if !self.is_shown(handle) {
            return Err(Error::Invalid);
        }
        // A widget in no window yet takes it when it gets one? No - the
        // window gives the focus to its first; asking before is refused.
        let window = self.window_of(handle).ok_or(Error::Invalid)?;
        // A spin box left this way: what was typed taken (CHANGED).
        if let Some(leaving) = self.window_mut(window)?.focus.filter(|&focus| focus != handle) {
            self.commit_spin(leaving);
        }
        let data = self.window_mut(window)?;
        data.focus = Some(handle);
        data.dirty = true;
        Ok(())
    }

    pub fn has_focus(&self, handle: Handle) -> Result<bool, Error> {
        self.objects.get(handle)?;
        let Some(window) = self.window_of(handle) else { return Ok(false) };
        match &self.objects.get(window)?.kind {
            Kind::Window(data) => Ok(data.focus == Some(handle)),
            _ => Ok(false),
        }
    }

    // ---- timers --------------------------------------------------------------

    pub fn timer_add(&mut self, interval_ms: u32, callback: TimerCallback, data: *mut c_void) -> Result<i32, Error> {
        if interval_ms == 0 {
            return Err(Error::Invalid);
        }
        if self.timers.iter().filter(|timer| !timer.removed).count() >= TIMERS_MAX {
            return Err(Error::Range);
        }
        let id = self.fresh_id();
        let interval = u64::from(interval_ms);
        let due = self.backend.now_ms().saturating_add(interval);
        self.timers.push(Timer { id, interval, due, callback, data, running: false, removed: false });
        Ok(id)
    }

    pub fn timer_remove(&mut self, id: i32) -> Result<(), Error> {
        let timer = self.timers.iter_mut().find(|timer| timer.id == id && !timer.removed).ok_or(Error::Invalid)?;
        if timer.running {
            timer.removed = true;
        } else {
            self.timers.retain(|timer| timer.id != id);
        }
        Ok(())
    }

    /// The timers due now, marked running: their callbacks and data.
    pub fn timers_due(&mut self) -> Vec<(i32, TimerCallback, *mut c_void)> {
        let now = self.backend.now_ms();
        let mut due = Vec::new();
        for timer in self.timers.iter_mut().filter(|timer| !timer.removed && timer.due <= now) {
            timer.running = true;
            due.push((timer.id, timer.callback, timer.data));
        }
        due
    }

    /// A timer's callback said `again`: run it an interval from now, or
    /// forget it (as when it was removed while it ran).
    pub fn timer_ran(&mut self, id: i32, again: bool) {
        let now = self.backend.now_ms();
        if let Some(timer) = self.timers.iter_mut().find(|timer| timer.id == id) {
            timer.running = false;
            if again && !timer.removed {
                timer.due = now.saturating_add(timer.interval);
                return;
            }
        }
        self.timers.retain(|timer| timer.id != id);
    }

    /// Milliseconds until the next timer is due (0 if one is), or None.
    pub fn next_timer(&self) -> Option<u64> {
        let now = self.backend.now_ms();
        let timer = self.timers.iter().filter(|timer| !timer.removed).map(|timer| timer.due.saturating_sub(now)).min();
        match (timer, self.next_tip()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    // ---- sizes and places ------------------------------------------------------

    /// How big a widget wants to be: its own size, at least its request.
    pub fn natural(&self, handle: Handle) -> (u32, u32) {
        self.natural_depth(handle, 0)
    }

    fn natural_depth(&self, handle: Handle, depth: usize) -> (u32, u32) {
        let Ok(object) = self.objects.get(handle) else { return (0, 0) };
        if depth > OBJECTS_MAX {
            return (0, 0);
        }
        let line = text_height();
        let own = match &object.kind {
            Kind::Label(text) => (cells(text) * CELL_WIDTH + 8, line + 8),
            Kind::Button(data) => (cells(&data.label) * CELL_WIDTH + 24, line + 16),
            Kind::Entry(field) => ((field.max.clamp(4, 16) as u32) * CELL_WIDTH + 8, line + 12),
            Kind::Check(data) => (CHECK_BOX + 8 + cells(&data.label) * CELL_WIDTH + 4, line + 8),
            Kind::List(list) => (12 * CELL_WIDTH, list.row_height * 4),
            Kind::Combo(combo) => {
                let widest = combo.items().iter().map(|item| cells(item)).max().unwrap_or(0).clamp(6, 32);
                (widest * CELL_WIDTH + 36, ComboBox::height())
            }
            Kind::MenuBar(bar) => (bar.titles().map(|t| (cells(t) + 2) * CELL_WIDTH).sum::<u32>().max(CELL_WIDTH), MenuBar::height()),
            // In no tree: over a window, as big as they are.
            Kind::Menu(_) | Kind::Dialog(_) => (0, 0),
            Kind::Radio(radio) => {
                let count = radio.options().len() as u32;
                let last = radio.option_rect(radio.options().len().saturating_sub(1));
                match last {
                    Some(r) if radio.is_vertical() => (radio.options().iter().map(|o| cells(o)).max().unwrap_or(0) * CELL_WIDTH + 40, r.height * count),
                    // Its own row's height, not the one a layout stretched
                    // it to: the size asked never grows by being given.
                    Some(r) => ((r.x - radio.rect.x) as u32 + r.width, text_height() + 8),
                    None => (40, text_height() + 8),
                }
            }
            Kind::Tabs(data) => {
                let bar = data.bar.titles().iter().map(|t| cells(t) * CELL_WIDTH + 24).sum::<u32>();
                let (mut w, mut h) = (bar, 0u32);
                for &page in &data.pages {
                    let (pw, ph) = self.natural_depth(page, depth + 1);
                    w = w.max(pw);
                    h = h.max(ph);
                }
                (w, h.saturating_add(Tabs::height()))
            }
            Kind::Text(_) => (20 * CELL_WIDTH + 8, textview::ROW_HEIGHT * 5 + 8),
            // The two sides and the divider, along the split; the larger
            // across it.
            Kind::Split(data) => {
                let (mut along, mut across) = (DIVIDER, 0u32);
                for side in data.children {
                    // An empty side keeps its least.
                    let (w, h) = side.map_or((SPLIT_LEAST, 0), |child| self.natural_depth(child, depth + 1));
                    let (a, c) = if data.pane.is_side_by_side() { (w, h) } else { (h, w) };
                    along = along.saturating_add(a.max(SPLIT_LEAST));
                    across = across.max(c);
                }
                if data.pane.is_side_by_side() { (along, across) } else { (across, along) }
            }
            Kind::Progress(_) => (20 * CELL_WIDTH, line + 8),
            Kind::Toolbar(bar) => (bar.natural_width(), Toolbar::height()),
            Kind::Status(_) => (20 * CELL_WIDTH, StatusBar::height()),
            Kind::Date(_) => DatePicker::size(),
            Kind::Colour(_) => ColourPicker::size(),
            Kind::Slider(slider) if slider.is_vertical() => (24, 120),
            Kind::Slider(_) => (160, 24),
            Kind::Spin(_) => (8 * CELL_WIDTH + SPIN_BUTTONS + 8, line + 12),
            Kind::Drawing(data) => data.min,
            Kind::Scroll(_) => (64, 64),
            Kind::Box(data) => {
                let mut along = 0u32;
                let mut across = 0u32;
                for (n, &(child, _)) in data.children.iter().enumerate() {
                    let (w, h) = self.natural_depth(child, depth + 1);
                    let (a, c) = if data.vertical { (h, w) } else { (w, h) };
                    along = along.saturating_add(a).saturating_add(if n > 0 { data.spacing } else { 0 });
                    across = across.max(c);
                }
                let margin = data.margin.saturating_mul(2);
                if data.vertical {
                    (across.saturating_add(margin), along.saturating_add(margin))
                } else {
                    (along.saturating_add(margin), across.saturating_add(margin))
                }
            }
            Kind::Window(data) => (data.width, data.height),
            Kind::Canvas(_) => (0, 0),
        };
        (own.0.max(object.request.0), own.1.max(object.request.1))
    }

    /// Places `handle` at `rect` (in its space) and everything in it.
    pub fn layout(&mut self, handle: Handle, rect: Rect) {
        self.layout_depth(handle, rect, 0);
    }

    fn layout_depth(&mut self, handle: Handle, rect: Rect, depth: usize) {
        if depth > OBJECTS_MAX {
            return;
        }
        // What the children get, worked out first (it reads the tree).
        let mut children: Vec<(Handle, Rect)> = Vec::new();
        let mut scroll_content = None;
        match self.objects.get(handle).map(|o| &o.kind) {
            Ok(Kind::Box(data)) => {
                let area = inset_safe(rect, data.margin);
                let sizes: Vec<u32> = data.children.iter().map(|&(child, _)| {
                    let (w, h) = self.natural(child);
                    if data.vertical { h } else { w }
                }).collect();
                let expanders = data.children.iter().filter(|(_, expand)| *expand).count() as u32;
                let room = if data.vertical { area.height } else { area.width };
                let gaps = data.spacing.saturating_mul(data.children.len().saturating_sub(1) as u32);
                let wanted = sizes.iter().fold(0u32, |sum, &size| sum.saturating_add(size)).saturating_add(gaps);
                let mut spare = room.saturating_sub(wanted);
                let mut at = if data.vertical { area.y } else { area.x };
                let mut shares_left = expanders;
                for (&(child, expand), &size) in data.children.iter().zip(&sizes) {
                    let mut size = size;
                    if expand && shares_left > 0 {
                        // The spare room shared out, the remainder to the last.
                        let share = if shares_left == 1 { spare } else { spare / shares_left.max(1) };
                        size = size.saturating_add(share);
                        spare -= share;
                        shares_left -= 1;
                    }
                    // Never past the box: what does not fit is cut.
                    let end = if data.vertical { area.y.saturating_add(area.height as i32) } else { area.x.saturating_add(area.width as i32) };
                    let size = size.min(end.saturating_sub(at).max(0) as u32);
                    let child_rect = if data.vertical { Rect::new(area.x, at, area.width, size) } else { Rect::new(at, area.y, size, area.height) };
                    children.push((child, child_rect));
                    at = at.saturating_add(size as i32).saturating_add(data.spacing as i32);
                }
            }
            Ok(Kind::Window(data)) => {
                if let Some(child) = data.child {
                    children.push((child, Rect::new(0, 0, data.width, data.height)));
                }
            }
            // Every page over the room under the bar: switching shows one
            // already laid out.
            Ok(Kind::Tabs(data)) => {
                let bar = Tabs::height().min(rect.height);
                let room = Rect::new(rect.x, rect.y + bar as i32, rect.width, rect.height - bar);
                children.extend(data.pages.iter().map(|&page| (page, room)));
            }
            // The sides where the divider leaves them (placed first as
            // below, on a copy: the tree is only read here).
            Ok(Kind::Split(data)) => {
                let mut pane = data.pane.clone();
                place_split(&mut pane, data.wanted, rect);
                children.extend(data.children.iter().zip([pane.first(), pane.second()]).filter_map(|(&child, side)| Some((child?, side))));
            }
            Ok(Kind::Scroll(data)) => {
                if let Some(child) = data.child {
                    let (_, h) = self.natural(child);
                    // The content is as wide as the area less its bar
                    // when it is taller than the area, and at least as
                    // tall as the area. Its own space: (0, 0) the area's
                    // top-left, scrolled up by the offset.
                    let width = if h > rect.height { rect.width.saturating_sub(SCROLL_BAR) } else { rect.width };
                    let height = h.max(rect.height);
                    let offset = data.offset.min(height - rect.height.min(height));
                    scroll_content = Some((height, offset));
                    children.push((child, Rect::new(0, -(offset as i32), width, height)));
                }
            }
            _ => {}
        }
        let Ok(object) = self.objects.get_mut(handle) else { return };
        object.rect = rect;
        match &mut object.kind {
            Kind::Scroll(data) => {
                let (content, offset) = scroll_content.unwrap_or((rect.height, 0));
                data.content = content;
                data.offset = offset;
            }
            // The toolkit's widgets keep their own rectangles; each kept
            // big enough for the arithmetic they do on it (a list's
            // scroll bar is taken from its width).
            Kind::Entry(field) => field.rect = Rect::new(rect.x, rect.y, rect.width.max(CELL_WIDTH + 8), rect.height.max(text_height())),
            Kind::List(list) => {
                list.rect = Rect::new(rect.x, rect.y, rect.width.max(SCROLL_BAR + CELL_WIDTH * 2), rect.height.max(list.row_height));
                // Rows selected before the list had its size were
                // scrolled to as if one row showed: its top is brought
                // back within what the new size shows (the wheel's
                // clamp, moving nothing else). Bug 1 of the journal.
                list.wheel(0);
            }
            Kind::Button(data) => data.press.rect = rect,
            Kind::Combo(combo) => combo.set_rect(rect),
            Kind::Radio(radio) => radio.rect = rect,
            Kind::MenuBar(bar) => bar.rect = rect,
            Kind::Tabs(data) => data.bar.rect = Rect::new(rect.x, rect.y, rect.width, Tabs::height().min(rect.height)),
            Kind::Split(data) => {
                if place_split(&mut data.pane, data.wanted, rect) {
                    data.wanted = None;
                }
            }
            Kind::Text(view) => view.set_rect(rect),
            Kind::Progress(bar) => bar.rect = rect,
            Kind::Slider(slider) => slider.rect = rect,
            Kind::Toolbar(bar) => bar.rect = rect,
            Kind::Status(bar) => bar.rect = rect,
            Kind::Date(date) => date.rect = rect,
            Kind::Colour(colour) => colour.set_rect(rect),
            Kind::Spin(spin) => spin.set_rect(rect),
            // A new size: new pixels, and the program asked to draw them.
            Kind::Drawing(data) if data.size != (rect.width, rect.height) => {
                data.size = (rect.width, rect.height);
                let pixels = (rect.width as usize).saturating_mul(rect.height as usize);
                data.pixels = vec![0; pixels];
                data.wanted = true;
            }
            _ => {}
        }
        for (child, child_rect) in children {
            self.layout_depth(child, child_rect, depth + 1);
        }
    }

    /// The window's (0, 0) in `handle`'s space: the scroll areas it is
    /// inside, each one's place in the space around it, added up - and
    /// less their offsets, which are in the rects already.
    pub fn origin(&self, handle: Handle) -> (i32, i32) {
        let (mut x, mut y) = (0i32, 0i32);
        let mut at = self.objects.get(handle).ok().and_then(|object| object.parent);
        for _ in 0..=OBJECTS_MAX {
            let Some(handle) = at else { break };
            let Ok(object) = self.objects.get(handle) else { break };
            if matches!(object.kind, Kind::Scroll(_)) {
                x = x.saturating_add(object.rect.x);
                y = y.saturating_add(object.rect.y);
            }
            at = object.parent;
        }
        (x, y)
    }

    /// The widget under (x, y) of `handle`'s space, the innermost: the
    /// scroll area itself when on its bar.
    fn hit(&self, handle: Handle, x: i32, y: i32, depth: usize) -> Option<Handle> {
        let object = self.objects.get(handle).ok()?;
        if depth > OBJECTS_MAX || (!matches!(object.kind, Kind::Window(_)) && !object.rect.contains(x, y)) {
            return None;
        }
        match &object.kind {
            Kind::Window(data) => data.child.and_then(|child| self.hit(child, x, y, depth + 1)),
            Kind::Box(data) => data.children.iter().find_map(|&(child, _)| self.hit(child, x, y, depth + 1)).or(Some(handle)),
            // Under the bar: the shown page's widget, or nothing - a press
            // on a page's empty room does not take the focus to the bar.
            Kind::Tabs(data) if !data.bar.rect.contains(x, y) => data.shown().and_then(|page| self.hit(page, x, y, depth + 1)),
            // Off the divider: a side's widget, or nothing (a press on a
            // side's empty room does not take the focus to the divider).
            Kind::Split(data) if !data.pane.divider().contains(x, y) => data.children.iter().flatten().find_map(|&child| self.hit(child, x, y, depth + 1)),
            Kind::Scroll(data) => {
                if scroll_bar(object.rect, data).is_some_and(|(track, _)| track.contains(x, y)) {
                    return Some(handle);
                }
                let inner = data.child.and_then(|child| self.hit(child, x - object.rect.x, y - object.rect.y, depth + 1));
                inner.or(Some(handle))
            }
            _ => Some(handle),
        }
    }

    // ---- events ------------------------------------------------------------------

    /// One raw event to window `window`: what it does to the widgets,
    /// the handlers it calls into `calls`.
    pub fn deliver(&mut self, window: Handle, event: RawEvent) {
        match event {
            RawEvent::Key(bytes) => {
                for byte in bytes {
                    let key = match self.window_mut(window) {
                        Ok(data) => data.keys.feed(byte),
                        Err(_) => return,
                    };
                    if let Some(key) = key {
                        self.key(window, Some(key), 0);
                    }
                }
            }
            RawEvent::KeyCode { code, down, modifiers } => {
                if let Ok(data) = self.window_mut(window) {
                    data.shift = modifiers & crate::protocol::SHIFT != 0;
                    data.control = modifiers & crate::protocol::CONTROL != 0;
                }
                if code == ESCAPE_CODE && down {
                    self.key(window, None, keys::ESCAPE);
                }
                if code == F10_CODE && down {
                    self.menu_key(window);
                }
            }
            RawEvent::Pointer { x, y, buttons } => self.pointer(window, x, y, buttons),
            RawEvent::Wheel { x, y, clicks } => self.wheel(window, x, y, clicks),
            RawEvent::Focus(on) => {
                if let Ok(data) = self.window_mut(window) {
                    data.active = on;
                    data.dirty = true;
                }
            }
            RawEvent::Close => {
                let asked = self.objects.get(window).is_ok_and(|object| object.handlers.iter().any(|handler| handler.signal == Signal::Close));
                if asked {
                    self.emit(window, CEvent::new(Signal::Close));
                } else {
                    self.destroy(window);
                }
            }
            RawEvent::Gone => self.destroy(window),
            RawEvent::Resize { width, height } => {
                let Ok(data) = self.window_mut(window) else { return };
                let id = data.id;
                let (width, height) = (width.clamp(1, SIDE_MAX), height.clamp(1, SIDE_MAX));
                if self.backend.resize(id, width, height) {
                    if let Ok(data) = self.window_mut(window) {
                        data.width = width;
                        data.height = height;
                        data.dirty = true;
                    }
                }
            }
            RawEvent::Redraw => self.redraw_all(window),
            RawEvent::Contrast(on) | RawEvent::Light(on) => {
                let Ok(data) = self.window_mut(window) else { return };
                let was = data.looks;
                if matches!(event, RawEvent::Contrast(_)) {
                    data.looks.contrast = on;
                } else {
                    data.looks.light = on;
                }
                data.theme = Theme::chosen_accented(data.format, data.looks.contrast, data.looks.light, data.accent);
                let changed = data.looks != was;
                self.redraw_all(window);
                // The program told only of a real change (k275-theme-1):
                // the display repeats its state (a restart, a new reader).
                if changed {
                    self.emit(window, CEvent::new(Signal::Theme));
                }
            }
            RawEvent::ReduceMotion(on) => {
                let Ok(data) = self.window_mut(window) else { return };
                let changed = data.reduce_motion != on;
                data.reduce_motion = on;
                if changed {
                    self.redraw_all(window);
                }
            }
            RawEvent::Accent(rgb) => {
                let Ok(data) = self.window_mut(window) else { return };
                let changed = data.accent != rgb;
                data.accent = rgb;
                data.theme = Theme::chosen_accented(data.format, data.looks.contrast, data.looks.light, rgb);
                self.redraw_all(window);
                if changed {
                    self.emit(window, CEvent::new(Signal::Theme));
                }
            }
            RawEvent::Copy | RawEvent::Cut => self.copy(window, matches!(event, RawEvent::Cut)),
            RawEvent::Paste(bytes) => self.paste(window, &bytes),
            RawEvent::Chosen { status, fd, name } => self.chosen(window, status, fd, &name),
            RawEvent::PopupDone(_) | RawEvent::Other => {}
        }
    }

    /// Ctrl+Shift+C or X (k275-capi-2): the focused entry or text view
    /// answers with its selection (or, with none, nothing - the protocol's
    /// "not at all if nothing is selected"); a cut takes the selection out
    /// once the display has it. Any other focus: the window's COPY or CUT
    /// handlers are asked, and may answer with
    /// taaj_ui_clipboard_offer_text while they run.
    fn copy(&mut self, window: Handle, cut: bool) {
        let Ok(data) = self.window_mut(window) else { return };
        let id = data.id;
        let focus = data.focus;
        let selected = focus.and_then(|focus| match &self.objects.get(focus).ok()?.kind {
            Kind::Entry(field) => Some(field.selected_text()),
            Kind::Text(view) => Some(view.selected_text()),
            _ => None,
        });
        match (selected, focus) {
            (Some(text), Some(focus)) => {
                let Some(text) = text else { return };
                if self.backend.offer(id, text.as_bytes()).is_none() || !cut {
                    return;
                }
                let changed = match self.objects.get_mut(focus).map(|object| &mut object.kind) {
                    Ok(Kind::Entry(field)) => field.delete_selection(),
                    Ok(Kind::Text(view)) => view.delete_selection(),
                    _ => false,
                };
                if changed {
                    self.touch(focus);
                    self.emit(focus, CEvent::new(Signal::Changed));
                }
            }
            _ => {
                if let Ok(data) = self.window_mut(window) {
                    data.copy_asked = true;
                }
                self.emit(window, CEvent::new(if cut { Signal::Cut } else { Signal::Copy }));
                self.calls.push(Call::Over { window });
            }
        }
    }

    /// Ctrl+Shift+V, or text dropped (k275-capi-2): into the focused
    /// entry or text view, over its selection; any other focus, to the
    /// window's PASTE handlers, which read it with
    /// taaj_ui_clipboard_paste_text while they run. The bytes are UTF-8
    /// by agreement only: a broken byte is U+FFFD.
    fn paste(&mut self, window: Handle, bytes: &[u8]) {
        // A Secret: pasted into a password entry, this copy is zeroed as it
        // goes (the clipboard's own is the offerer's).
        let secret = crate::widgets::Secret::wrap(String::from_utf8_lossy(bytes).into_owned());
        let text = secret.as_str();
        let Ok(data) = self.window_mut(window) else { return };
        let focus = data.focus;
        let taken = focus.and_then(|focus| match &mut self.objects.get_mut(focus).ok()?.kind {
            Kind::Entry(field) => Some(field.insert(text)),
            Kind::Text(view) => Some(view.insert(text)),
            _ => None,
        });
        match (taken, focus) {
            (Some(changed), Some(focus)) => {
                if changed {
                    self.touch(focus);
                    self.emit(focus, CEvent::new(Signal::Changed));
                }
            }
            _ => {
                // A 0 would end the text early for C, which reads it as
                // a string: left out, as the entry leaves out control
                // characters.
                let text: String = text.chars().filter(|&c| c != '\0').collect();
                if let Ok(data) = self.window_mut(window) {
                    data.paste = Some(text);
                }
                self.emit(window, CEvent::new(Signal::Paste));
                self.calls.push(Call::Over { window });
            }
        }
    }

    /// taaj_ui_clipboard_offer_text: the window's open copy ask answered
    /// with `text`; the bytes the display took.
    pub fn clipboard_offer(&mut self, window: Handle, text: &str) -> Result<i32, Error> {
        let data = self.window_mut(window)?;
        if !data.copy_asked {
            return Err(Error::Nothing);
        }
        let id = data.id;
        let offered = self.backend.offer(id, text.as_bytes()).ok_or(Error::NoWindow)?;
        // Answered: one answer per ask (a failed one may be tried again).
        self.window_mut(window)?.copy_asked = false;
        i32::try_from(offered).map_err(|_| Error::Range)
    }

    /// taaj_ui_clipboard_paste_text's text: the paste being handled.
    pub fn clipboard_paste(&mut self, window: Handle) -> Result<String, Error> {
        self.window_mut(window)?.paste.clone().ok_or(Error::Nothing)
    }

    /// taaj_ui_choose_open and _save (k275-chooser-1): the chooser asked,
    /// `callback` to be called once with its answer. Busy while one is
    /// waiting or a picked save is not done (as libc and the display).
    pub fn choose(&mut self, window: Handle, save: bool, title: &str, name: &str, callback: ChosenCallback, data: *mut c_void) -> Result<(), Error> {
        let window_data = self.window_mut(window)?;
        if window_data.choosing.is_some() || window_data.saving {
            return Err(Error::Busy);
        }
        let id = window_data.id;
        self.backend.choose(id, save, title, name)?;
        self.window_mut(window)?.choosing = Some(Choosing { save, callback, data });
        Ok(())
    }

    /// The chooser's answer: the waiting choice's callback, once. An
    /// answer nothing waits for (a second for one choice) is dropped, its
    /// file closed.
    fn chosen(&mut self, window: Handle, status: u8, fd: i32, name: &str) {
        let choosing = self.window_mut(window).ok().and_then(|data| data.choosing.take());
        let Some(choosing) = choosing else {
            if fd >= 0 {
                self.backend.close_fd(fd);
            }
            return;
        };
        if choosing.save && status == backend::PICKED {
            if let Ok(data) = self.window_mut(window) {
                data.saving = true;
            }
        }
        self.calls.push(chosen_call(choosing, window, status, fd, name));
    }

    /// taaj_ui_choose_done: the picked save written (`kept`) or given up.
    pub fn choose_done(&mut self, window: Handle, kept: bool) -> Result<(), Error> {
        let data = self.window_mut(window)?;
        if !data.saving {
            return Err(Error::Nothing);
        }
        data.saving = false;
        let id = data.id;
        if self.backend.chosen_done(id, kept) {
            Ok(())
        } else {
            Err(Error::NoWindow)
        }
    }

    /// `Call::Over`: the window's clipboard handlers are done.
    pub fn clipboard_over(&mut self, window: Handle) {
        if let Ok(data) = self.window_mut(window) {
            data.copy_asked = false;
            data.paste = None;
        }
    }

    /// Everything in `window` drawn again, its drawing areas' handlers
    /// asked again too (a new theme's colours).
    fn redraw_all(&mut self, window: Handle) {
        let mut all = Vec::new();
        self.subtree(window, &mut all);
        for handle in all {
            match self.objects.get_mut(handle).map(|o| &mut o.kind) {
                Ok(Kind::Drawing(data)) => data.wanted = true,
                Ok(Kind::Window(data)) => data.dirty = true,
                _ => {}
            }
        }
    }

    /// A key: `key` decoded from the bytes, or `special` (Escape).
    pub fn key(&mut self, window: Handle, key: Option<Key>, special: u32) {
        let Ok(data) = self.window_mut(window) else { return };
        let shift = data.shift;
        let focus = data.focus;
        // A tooltip goes with any key (widgets-1); Escape is taken by a
        // shown one - or by an open drop-down's list, which it closes -
        // and not sent on to the window's KEY handlers.
        let tip_shown = if special == keys::ESCAPE { data.tips.escape() } else { data.tips.key() };
        if tip_shown {
            self.close_tip(window);
        }
        // An open menu or dialog has the keys to itself.
        if let Some(overlay) = self.window_mut(window).ok().and_then(|data| data.overlay) {
            let key = match (key, special) {
                (Some(key), _) => Some(key),
                (None, keys::ESCAPE) => Some(Key::Char('\u{1b}')),
                _ => None,
            };
            if let Some(key) = key {
                self.overlay_key(window, overlay, key, shift);
            }
            return;
        }
        if key.is_none() && special == keys::ESCAPE {
            if let Some(focus) = focus {
                if self.close_list_of(focus) {
                    return;
                }
            }
            if tip_shown {
                return;
            }
        }
        // Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+Page Down and Up: the next or
        // last page of the tabs the focus is in (or the window's first).
        let control = self.window_mut(window).is_ok_and(|data| data.control);
        let turn = match key {
            Some(Key::Tab) if control => Some(!shift),
            Some(Key::PageDown) if control => Some(true),
            Some(Key::PageUp) if control => Some(false),
            _ => None,
        };
        if let Some(forward) = turn {
            if let Some(tabs) = self.tabs_for(window, focus) {
                if let Some(focus) = focus {
                    self.close_list_of(focus);
                }
                let mut events = Vec::new();
                if let Ok(Object { kind: Kind::Tabs(data), .. }) = self.objects.get_mut(tabs) {
                    control_outcome(data.bar.turn(forward), &mut events);
                }
                self.touch(tabs);
                for event in events {
                    self.emit(tabs, event);
                }
                self.keep_focus_shown(window);
                return;
            }
        }
        if key == Some(Key::Tab) {
            if let Some(focus) = focus {
                self.close_list_of(focus);
            }
            if let Ok(data) = self.window_mut(window) {
                data.tabbed = true;
            }
            self.move_focus(window, shift);
            return;
        }
        let (code, modifiers) = match key {
            Some(key) => key_code(key),
            None => (special, 0),
        };
        let modifiers = modifiers | if shift { keys::SHIFT } else { 0 };
        let mut taken = false;
        if let (Some(key), Some(focus)) = (key, focus) {
            taken = self.key_to(focus, key, shift, code, modifiers);
            self.touch(focus);
            self.keep_focus_shown(window);
        }
        if !taken {
            let mut event = CEvent::new(Signal::Key);
            event.key = code;
            event.modifiers = modifiers;
            self.emit(window, event);
        }
    }

    /// A key to the focused widget; whether it took it.
    fn key_to(&mut self, handle: Handle, key: Key, shift: bool, code: u32, modifiers: u32) -> bool {
        let Ok(object) = self.objects.get_mut(handle) else { return false };
        let mut events = Vec::new();
        let taken = match &mut object.kind {
            Kind::Button(_) => {
                let press = matches!(key, Key::Enter | Key::Char(' '));
                if press {
                    events.push(CEvent::new(Signal::Clicked));
                }
                press
            }
            Kind::Check(data) => {
                let press = matches!(key, Key::Enter | Key::Char(' '));
                if press {
                    data.checked = !data.checked;
                    let mut event = CEvent::new(Signal::Toggled);
                    event.checked = i32::from(data.checked);
                    events.push(event);
                }
                press
            }
            Kind::Entry(field) => match field.key(key, shift) {
                FieldOutcome::Nothing => false,
                FieldOutcome::Moved => true,
                FieldOutcome::Changed => {
                    events.push(CEvent::new(Signal::Changed));
                    true
                }
                FieldOutcome::Submitted => {
                    events.push(CEvent::new(Signal::Activate));
                    true
                }
            },
            Kind::List(list) => list_outcome(list.key(key), &mut events),
            Kind::Combo(combo) => control_outcome(combo.key(key), &mut events),
            Kind::Radio(radio) => control_outcome(radio.key(key), &mut events),
            Kind::Tabs(data) => control_outcome(data.bar.key(key), &mut events),
            Kind::Slider(slider) => control_outcome(slider.key(key), &mut events),
            Kind::Toolbar(bar) => control_outcome(bar.key(key), &mut events),
            Kind::Spin(spin) => control_outcome(spin.key(key, shift), &mut events),
            Kind::Date(date) => control_outcome(date.key(key, shift), &mut events),
            Kind::Colour(colour) => control_outcome(colour.key(key, shift), &mut events),
            Kind::Split(data) => {
                let outcome = data.pane.key(key, shift);
                // The user's place wins over one the program asked.
                if outcome == ControlOutcome::Changed {
                    data.wanted = None;
                }
                control_outcome(outcome, &mut events)
            }
            Kind::Text(view) => {
                let (taken, changed) = view.key(key, shift);
                if changed {
                    events.push(CEvent::new(Signal::Changed));
                }
                taken
            }
            Kind::Drawing(_) => {
                let mut event = CEvent::new(Signal::Key);
                event.key = code;
                event.modifiers = modifiers;
                events.push(event);
                true
            }
            _ => false,
        };
        for event in events {
            self.emit(handle, event);
        }
        taken
    }

    /// Tab (forward) or Shift+Tab (back) among the window's widgets that
    /// take the focus.
    fn move_focus(&mut self, window: Handle, back: bool) {
        let all = self.focusable_in(window);
        let Ok(data) = self.window_mut(window) else { return };
        if all.is_empty() {
            return;
        }
        let at = data.focus.and_then(|focus| all.iter().position(|&h| h == focus));
        let leaving = data.focus;
        let next = match (at, back) {
            (None, false) => 0,
            (None, true) => all.len() - 1,
            (Some(at), false) => (at + 1) % all.len(),
            (Some(at), true) => (at + all.len() - 1) % all.len(),
        };
        data.focus = all.get(next).copied();
        data.dirty = true;
        if let Some(leaving) = leaving {
            self.commit_spin(leaving);
        }
    }

    /// The focus left `handle`: if a spin box or a colour picker, what
    /// was typed in it taken (CHANGED if its value changed).
    fn commit_spin(&mut self, handle: Handle) {
        let outcome = match self.objects.get_mut(handle) {
            Ok(Object { kind: Kind::Spin(spin), .. }) => spin.commit(),
            Ok(Object { kind: Kind::Colour(colour), .. }) => colour.commit(),
            _ => return,
        };
        if outcome == ControlOutcome::Changed {
            self.emit(handle, CEvent::new(Signal::Changed));
        }
        self.touch(handle);
    }

    fn pointer(&mut self, window: Handle, x: i32, y: i32, buttons: u8) {
        let now = self.backend.now_ms();
        let Ok(data) = self.window_mut(window) else { return };
        let pressed = buttons & LEFT_BUTTON != 0 && data.buttons & LEFT_BUTTON == 0;
        if data.tips.pointer(x, y, pressed, now) {
            self.close_tip(window);
        }
        // An open menu or dialog has the pointer to itself: a press
        // outside a menu closes it.
        let Ok(data) = self.window_mut(window) else { return };
        if let Some(overlay) = data.overlay {
            let was = data.buttons;
            data.buttons = buttons;
            self.overlay_pointer(window, overlay, x, y, buttons, was != buttons);
            return;
        }
        // An open drop-down's list (drawn over the window: its popup was
        // refused) has the pointer to itself - it lies over the rest, and
        // a press outside it only closes it.
        let Ok(data) = self.window_mut(window) else { return };
        if let Some(combo) = data.list.as_ref().map(|list| list.combo) {
            data.buttons = buttons;
            let (ox, oy) = self.origin(combo);
            self.combo_pointer(combo, x.saturating_sub(ox), y.saturating_sub(oy), buttons);
            return;
        }
        let Ok(data) = self.window_mut(window) else { return };
        let any_before = data.buttons != 0;
        data.buttons = buttons;
        let grab = data.grab.filter(|_| any_before);
        let target = match grab {
            Some(grab) if self.objects.get(grab).is_ok() => Some(grab),
            _ => self.hit(window, x, y, 0),
        };
        let Some(target) = target else { return };
        if pressed {
            let focusable = self.objects.get(target).is_ok_and(|object| object.kind.focusable());
            let mut leaving = None;
            if let Ok(data) = self.window_mut(window) {
                data.grab = Some(target);
                if focusable && data.focus != Some(target) {
                    leaving = data.focus;
                    data.focus = Some(target);
                    data.dirty = true;
                }
            }
            if let Some(leaving) = leaving {
                self.commit_spin(leaving);
            }
        }
        if buttons == 0 {
            if let Ok(data) = self.window_mut(window) {
                data.grab = None;
            }
        }
        // Into the target's space.
        let (ox, oy) = self.origin(target);
        let (x, y) = (x.saturating_sub(ox), y.saturating_sub(oy));
        let Ok(object) = self.objects.get_mut(target) else { return };
        let rect = object.rect;
        let mut events = Vec::new();
        let mut changed = true;
        let mut opened = false;
        match &mut object.kind {
            Kind::Button(data) => match data.press.pointer(x, y, buttons) {
                Press::Clicked => events.push(CEvent::new(Signal::Clicked)),
                Press::Changed => {}
                Press::None => changed = false,
            },
            Kind::Check(data) => {
                if pressed {
                    data.held = rect.contains(x, y);
                } else if buttons & LEFT_BUTTON == 0 {
                    if data.held && rect.contains(x, y) {
                        data.checked = !data.checked;
                        let mut event = CEvent::new(Signal::Toggled);
                        event.checked = i32::from(data.checked);
                        events.push(event);
                    }
                    data.held = false;
                }
            }
            Kind::Entry(field) => {
                if pressed {
                    field.click(x);
                } else {
                    changed = false;
                }
            }
            Kind::List(list) => {
                changed = list_outcome(list.pointer(x, y, buttons), &mut events);
            }
            Kind::Combo(combo) => {
                changed = control_outcome(combo.pointer(x, y, buttons), &mut events);
            }
            Kind::Radio(radio) => {
                changed = control_outcome(radio.pointer(x, y, buttons), &mut events);
            }
            Kind::MenuBar(bar) => {
                changed = bar_outcome(bar.pointer(x, y, buttons), &mut events);
                opened = bar.open_menu().is_some();
            }
            Kind::Tabs(data) => {
                changed = control_outcome(data.bar.pointer(x, y, buttons), &mut events);
            }
            Kind::Slider(slider) => {
                changed = control_outcome(slider.pointer(x, y, buttons), &mut events);
            }
            Kind::Toolbar(bar) => {
                changed = control_outcome(bar.pointer(x, y, buttons), &mut events);
            }
            Kind::Spin(spin) => {
                changed = control_outcome(spin.pointer(x, y, buttons), &mut events);
            }
            Kind::Date(date) => {
                changed = control_outcome(date.pointer(x, y, buttons), &mut events);
            }
            Kind::Colour(colour) => {
                changed = control_outcome(colour.pointer(x, y, buttons), &mut events);
            }
            Kind::Split(data) => {
                let outcome = data.pane.pointer(x, y, buttons);
                if outcome == ControlOutcome::Changed {
                    data.wanted = None;
                }
                changed = control_outcome(outcome, &mut events);
            }
            Kind::Text(view) => {
                if pressed {
                    view.click(x, y);
                } else {
                    changed = false;
                }
            }
            Kind::Drawing(_) => {
                let mut event = CEvent::new(Signal::Pointer);
                event.x = x - rect.x;
                event.y = y - rect.y;
                event.buttons = u32::from(buttons);
                events.push(event);
                changed = false;
            }
            Kind::Scroll(data) => {
                changed = scroll_pointer(rect, data, x, y, buttons, pressed);
            }
            _ => changed = pressed,
        }
        if changed {
            self.touch(target);
        }
        if opened {
            self.take_overlay(window, target);
        }
        for event in events {
            self.emit(target, event);
        }
    }

    /// The wheel, to the innermost widget under the pointer that scrolls.
    fn wheel(&mut self, window: Handle, x: i32, y: i32, clicks: i8) {
        // Nothing under an open menu or dialog scrolls.
        if self.window_mut(window).is_ok_and(|data| data.overlay.is_some()) {
            return;
        }
        if let Some(combo) = self.window_mut(window).ok().and_then(|data| data.list.as_ref().map(|list| list.combo)) {
            if let Ok(Object { kind: Kind::Combo(c), .. }) = self.objects.get_mut(combo) {
                c.wheel(i32::from(clicks));
            }
            self.touch(combo);
            return;
        }
        let mut at = self.hit(window, x, y, 0);
        for _ in 0..=OBJECTS_MAX {
            let Some(handle) = at else { return };
            let (ox, oy) = self.origin(handle);
            let Ok(object) = self.objects.get_mut(handle) else { return };
            let rect = object.rect;
            let parent = object.parent;
            let taken = match &mut object.kind {
                Kind::List(list) => {
                    list.wheel(i32::from(clicks));
                    true
                }
                Kind::Text(view) => {
                    view.wheel(i32::from(clicks));
                    true
                }
                Kind::Scroll(data) => {
                    let most = data.content.saturating_sub(rect.height);
                    let step = 3 * text_height() as i64 * i64::from(clicks);
                    data.offset = (i64::from(data.offset) - step).clamp(0, i64::from(most)) as u32;
                    true
                }
                // A slider or spin box under the pointer steps: up more;
                // a calendar turns its month, up the one before.
                Kind::Slider(_) | Kind::Spin(_) | Kind::Date(_) => {
                    let key = if clicks > 0 { Key::Up } else { Key::Down };
                    let outcome = match &mut object.kind {
                        Kind::Slider(slider) => slider.key(key),
                        Kind::Spin(spin) => spin.key(key, false),
                        Kind::Date(date) => date.key(if clicks > 0 { Key::PageUp } else { Key::PageDown }, false),
                        _ => ControlOutcome::Nothing,
                    };
                    if outcome == ControlOutcome::Changed {
                        self.emit(handle, CEvent::new(Signal::Changed));
                    }
                    self.touch(handle);
                    return;
                }
                Kind::Drawing(_) => {
                    let mut event = CEvent::new(Signal::Pointer);
                    event.x = x - ox - rect.x;
                    event.y = y - oy - rect.y;
                    event.clicks = i32::from(clicks);
                    self.emit(handle, event);
                    return;
                }
                _ => false,
            };
            if taken {
                self.touch(handle);
                return;
            }
            at = parent;
        }
    }

    // ---- drawing -------------------------------------------------------------------

    /// The window laid out, and its drawing areas that want drawing given
    /// canvases: the DRAW calls go to `calls`. Then `compose`.
    pub fn prepare(&mut self, window: Handle) -> Result<Vec<Handle>, Error> {
        let data = self.window_mut(window)?;
        let (width, height) = (data.width, data.height);
        let format = data.format;
        self.layout(window, Rect::new(0, 0, width, height));
        // A focus the layout left no stop (a toolbar too narrow for any
        // button): the window's first stop instead.
        let focus = self.window_mut(window)?.focus;
        if focus.is_some_and(|focus| self.objects.get(focus).is_ok_and(|o| !o.kind.focusable())) {
            let first = self.focusable_in(window).first().copied();
            self.window_mut(window)?.focus = first;
        }
        let mut all = Vec::new();
        self.subtree(window, &mut all);
        let mut canvases = Vec::new();
        let still = self.window_mut(window).is_ok_and(|data| data.reduce_motion || data.looks.contrast);
        for handle in all {
            // A busy progress bar stands still under reduce motion and
            // in high contrast.
            if let Ok(Object { kind: Kind::Progress(bar), .. }) = self.objects.get_mut(handle) {
                bar.set_still(still);
                continue;
            }
            // A menu bar's menus stay inside the window.
            if let Ok(Object { kind: Kind::MenuBar(bar), .. }) = self.objects.get_mut(handle) {
                bar.set_area(Rect::new(0, 0, width, height));
                continue;
            }
            let (wanted, size) = match self.objects.get(handle).map(|o| &o.kind) {
                Ok(Kind::Drawing(data)) => (data.wanted, data.size),
                _ => continue,
            };
            // On a hidden page (1.4): asked when its page shows, still
            // wanted.
            if wanted && !self.is_shown(handle) {
                continue;
            }
            if !wanted || size.0 == 0 || size.1 == 0 {
                continue;
            }
            let panel = self.window_mut(window)?.theme.panel;
            if let Ok(Object { kind: Kind::Drawing(data), .. }) = self.objects.get_mut(handle) {
                data.pixels.fill(panel);
                data.wanted = false;
            }
            let colour = format.pixel(0, 0, 0);
            let canvas = self.make(Kind::Canvas(CanvasData { drawing: handle, colour }))?;
            canvases.push(canvas);
            let mut event = CEvent::new(Signal::Draw);
            event.width = size.0;
            event.height = size.1;
            event.canvas = canvas.0 as usize as *mut c_void;
            self.emit(handle, event);
        }
        if let Ok(data) = self.window_mut(window) {
            data.dirty = true;
        }
        Ok(canvases)
    }

    /// Whether `window` has something to draw.
    pub fn wants_drawing(&self, window: Handle) -> bool {
        let Ok(Object { kind: Kind::Window(data), .. }) = self.objects.get(window) else { return false };
        if data.dirty {
            return true;
        }
        let mut all = Vec::new();
        self.subtree(window, &mut all);
        all.iter().any(|&handle| matches!(self.objects.get(handle).map(|o| &o.kind), Ok(Kind::Drawing(DrawingData { wanted: true, .. }))))
    }

    /// The window's pixels drawn from its widgets, and shown.
    pub fn compose(&mut self, window: Handle) {
        let inline = self.sync_popups(window);
        let Ok(Object { kind: Kind::Window(data), .. }) = self.objects.get_mut(window) else { return };
        let id = data.id;
        let mut glyphs = data.glyphs.take();
        data.dirty = false;
        let (width, height) = (data.width, data.height);
        let State { backend, objects, .. } = self;
        let Ok(Object { kind: Kind::Window(data), .. }) = objects.get(window) else { return };
        let look = Look { theme: data.theme, format: data.format, focus: data.focus.filter(|_| data.active) };
        if let Some(mut surface) = backend.surface(id) {
            surface.fill(surface.bounds(), look.theme.panel);
            if let Some(child) = data.child {
                draw(objects, child, &mut surface, &look, &mut glyphs, 0);
            }
            // A menu bar's open menu, a menu or a dialog: over it all.
            if let Some(overlay) = data.overlay {
                match objects.get(overlay).map(|o| &o.kind) {
                    Ok(Kind::MenuBar(bar)) => bar.draw(&mut surface, &look.theme, &mut glyphs, &look.format),
                    Ok(Kind::Menu(MenuData { open: Some(menu), .. })) => menu.draw(&mut surface, &look.theme, &mut glyphs, &look.format),
                    Ok(Kind::Dialog(DialogData { open: Some(dialog), .. })) => dialog.draw(&mut surface, &look.theme, &mut glyphs, &look.format),
                    _ => {}
                }
            }
            // A drop-down's list the display refused a popup for: over
            // the window, under the drop-down.
            if let Some((combo, (ox, oy))) = inline {
                if let Ok(Object { kind: Kind::Combo(c), .. }) = objects.get(combo) {
                    let r = c.list_rect();
                    c.draw_list(&mut surface, &look.theme, &mut glyphs, &look.format, r.x + ox, r.y + oy);
                }
            }
        }
        backend.damage(id, Rect::new(0, 0, width, height));
        if let Ok(Object { kind: Kind::Window(data), .. }) = self.objects.get_mut(window) {
            data.glyphs = glyphs;
        }
    }

    /// Canvas `canvas`'s drawing area's pixels, the window's look and
    /// glyphs - for a canvas call.
    pub fn with_canvas<R>(&mut self, canvas: Handle, f: impl FnOnce(&mut Surface, &mut u32, &Look, &mut Option<Glyphs>) -> R) -> Result<R, Error> {
        let (drawing, colour) = match &self.objects.get(canvas)?.kind {
            Kind::Canvas(data) => (data.drawing, data.colour),
            _ => return Err(Error::Kind),
        };
        let window = self.window_of(drawing).ok_or(Error::Stale)?;
        let (look, mut glyphs) = match &mut self.objects.get_mut(window)?.kind {
            Kind::Window(data) => (Look { theme: data.theme, format: data.format, focus: None }, data.glyphs.take()),
            _ => return Err(Error::Stale),
        };
        let mut colour = colour;
        let result = match &mut self.objects.get_mut(drawing)?.kind {
            Kind::Drawing(data) => {
                let (w, h) = data.size;
                match Surface::new(&mut data.pixels, w, h, w as usize) {
                    Some(mut surface) => Ok(f(&mut surface, &mut colour, &look, &mut glyphs)),
                    None => Err(Error::Stale),
                }
            }
            _ => Err(Error::Stale),
        };
        if let Ok(Object { kind: Kind::Window(data), .. }) = self.objects.get_mut(window) {
            data.glyphs = glyphs;
        }
        if let Ok(Object { kind: Kind::Canvas(data), .. }) = self.objects.get_mut(canvas) {
            data.colour = colour;
        }
        result
    }

    pub fn remove(&mut self, handle: Handle) {
        self.objects.remove(handle);
    }

    pub fn set_title(&mut self, window: Handle, title: &str) -> Result<(), Error> {
        let data = self.window_mut(window)?;
        data.title = String::from(title);
        let id = data.id;
        self.backend.set_title(id, title);
        Ok(())
    }

    /// Windows the loop has: whether `window`'s backend is ready.
    pub fn wait(&mut self, window: Handle, timeout_ms: i32) -> Wait {
        let Ok(Object { kind: Kind::Window(data), .. }) = self.objects.get(window) else { return Wait::Gone };
        self.backend.wait(data.id, timeout_ms)
    }

    /// The next event of `window`'s, after `wait` said it was ready.
    pub fn take_event(&mut self, window: Handle) -> RawEvent {
        let Ok(Object { kind: Kind::Window(data), .. }) = self.objects.get(window) else { return RawEvent::Gone };
        self.backend.event(data.id)
    }

    pub fn events_per_turn() -> usize {
        EVENTS_PER_TURN
    }
}

// ---- popups: drop-downs' lists and tooltips (1.4, widgets-1) --------------------------

impl State {
    /// The pointer to a drop-down whose list is open, in its space: its
    /// choice sent as SELECTED.
    fn combo_pointer(&mut self, combo: Handle, x: i32, y: i32, buttons: u8) {
        let Ok(Object { kind: Kind::Combo(c), .. }) = self.objects.get_mut(combo) else { return };
        let mut events = Vec::new();
        if control_outcome(c.pointer(x, y, buttons), &mut events) {
            self.touch(combo);
        }
        for event in events {
            self.emit(combo, event);
        }
    }

    /// `handle`'s list closed if it is a drop-down with its list open:
    /// whether it was.
    fn close_list_of(&mut self, handle: Handle) -> bool {
        let closed = match self.objects.get_mut(handle) {
            Ok(Object { kind: Kind::Combo(c), .. }) => c.close(),
            _ => false,
        };
        if closed {
            self.touch(handle);
        }
        closed
    }

    /// The window's tooltip popup closed (it went, or is to go).
    fn close_tip(&mut self, window: Handle) {
        let Ok(data) = self.window_mut(window) else { return };
        if let Some(popup) = data.tip.take() {
            self.backend.close(popup);
        }
    }

    /// The window's list popup closed; the drop-down, if `ended`, too.
    fn close_list_popup(&mut self, window: Handle, ended: bool) {
        let Ok(data) = self.window_mut(window) else { return };
        let Some(list) = data.list.take() else { return };
        if let Some(popup) = list.id {
            self.backend.close(popup);
        }
        if ended {
            self.close_list_of(list.combo);
        }
    }

    /// Before the window is drawn: its tooltips as they are now, and its
    /// focused drop-down's open list in a popup of the display's (drawn
    /// in it now) - or, refused, the drop-down to draw it over the
    /// window (returned, with its origin).
    fn sync_popups(&mut self, window: Handle) -> Option<(Handle, (i32, i32))> {
        let now = self.backend.now_ms();
        let tooltips = self.tooltips;
        let Ok(data) = self.window_mut(window) else { return None };
        let focus = data.focus;
        // The tooltips, when any widget has one: their places in the
        // window's coordinates.
        if tooltips > 0 || data.tips.any() {
            // Nothing allocated once warm: the tree walked into a kept
            // list, the tooltips' texts borrowed (Tooltips keeps copies
            // in strings it reuses).
            let mut tips = core::mem::take(&mut data.tips);
            let keyed = core::mem::take(&mut data.tabbed);
            let mut all = core::mem::take(&mut self.scratch);
            all.clear();
            self.subtree(window, &mut all);
            let state = &*self;
            tips.set(all.iter().filter_map(|&handle| {
                let object = state.objects.get(handle).ok()?;
                let text = object.tooltip.as_deref()?;
                if !state.is_shown(handle) {
                    return None;
                }
                let (ox, oy) = state.origin(handle);
                let r = object.rect;
                Some((handle.0, Rect::new(r.x + ox, r.y + oy, r.width, r.height), text))
            }));
            tips.focus(focus.map(|f| f.0), keyed, now);
            self.scratch = all;
            let id = data_id(self, window);
            let Ok(data) = self.window_mut(window) else { return None };
            data.tips = tips;
            let any = data.tips.any();
            let shown = data.tips.shown();
            if any != data.motion {
                data.motion = any;
                if let Some(id) = id {
                    self.backend.motion(id, any);
                }
            }
            if !shown {
                self.close_tip(window);
            }
        }
        // The list: only the focused drop-down's can be open - one whose
        // drop-down lost the focus (the program moved it) is closed.
        if let Ok(data) = self.window_mut(window) {
            if data.list.as_ref().is_some_and(|list| Some(list.combo) != focus) {
                self.close_list_popup(window, true);
            }
        }
        let open = focus.and_then(|focus| match self.objects.get(focus) {
            Ok(Object { kind: Kind::Combo(c), .. }) if c.is_open() => Some((focus, c.list_rect(), c.rect)),
            _ => None,
        });
        let Some((combo, space, anchor)) = open else {
            self.close_list_popup(window, false);
            return None;
        };
        let origin = self.origin(combo);
        let rect = Rect::new(space.x + origin.0, space.y + origin.1, space.width, space.height);
        let anchor = Rect::new(anchor.x + origin.0, anchor.y + origin.1, anchor.width, anchor.height);
        let Ok(data) = self.window_mut(window) else { return None };
        let id = data.id;
        let same = data.list.as_ref().is_some_and(|list| list.combo == combo && list.rect == rect);
        if !same {
            self.close_list_popup(window, false);
            let popup = self.backend.popup(id, POPUP_MENU, anchor, (rect.width, rect.height));
            if let Ok(data) = self.window_mut(window) {
                data.list = Some(ListPopup { combo, id: popup, space, rect });
            }
        }
        let Ok(data) = self.window_mut(window) else { return None };
        let Some(popup) = data.list.as_ref().and_then(|list| list.id) else { return Some((combo, origin)) };
        let theme = data.theme;
        let format = data.format;
        let mut glyphs = data.glyphs.take();
        let State { backend, objects, .. } = self;
        if let (Some(mut surface), Ok(Object { kind: Kind::Combo(c), .. })) = (backend.surface(popup), objects.get(combo)) {
            c.draw_list(&mut surface, &theme, &mut glyphs, &format, 0, 0);
        }
        backend.damage(popup, Rect::new(0, 0, rect.width, rect.height));
        if let Ok(data) = self.window_mut(window) {
            data.glyphs = glyphs;
        }
        None
    }

    /// An event of the window's list popup: its keys are the window's
    /// (the display sends them to the open menu), its pointer goes to the
    /// drop-down as if on the list where it places it, its end closes
    /// the list.
    fn deliver_list(&mut self, window: Handle, event: RawEvent) {
        let Ok(data) = self.window_mut(window) else { return };
        let Some((combo, space)) = data.list.as_ref().map(|list| (list.combo, list.space)) else { return };
        match event {
            RawEvent::Key(_) | RawEvent::KeyCode { .. } => self.deliver(window, event),
            RawEvent::Pointer { x, y, buttons } => self.combo_pointer(combo, space.x + x, space.y + y, buttons),
            RawEvent::Wheel { clicks, .. } => {
                if let Ok(Object { kind: Kind::Combo(c), .. }) = self.objects.get_mut(combo) {
                    c.wheel(i32::from(clicks));
                }
                self.touch(combo);
            }
            RawEvent::PopupDone(_) | RawEvent::Gone => self.close_list_popup(window, true),
            _ => {}
        }
    }

    /// An event of the window's tooltip popup: its end (any press, the
    /// window changed) sends the tooltip away.
    fn deliver_tip(&mut self, window: Handle, event: RawEvent) {
        if matches!(event, RawEvent::PopupDone(_) | RawEvent::Gone) {
            self.close_tip(window);
            if let Ok(data) = self.window_mut(window) {
                data.tips.dismiss();
            }
        }
    }

    /// Milliseconds until a window's tooltip is due, if one waits.
    fn next_tip(&self) -> Option<u64> {
        let now = self.backend.now_ms();
        self.windows.iter().filter_map(|&window| match self.objects.get(window).map(|o| &o.kind) {
            Ok(Kind::Window(data)) => data.tips.due(),
            _ => None,
        }).map(|due| due.saturating_sub(now)).min()
    }

    /// The tooltips due now shown, each in a popup under its widget.
    fn show_tips(&mut self) {
        if self.tooltips == 0 {
            return;
        }
        let now = self.backend.now_ms();
        for at in 0..self.windows.len() {
            let Some(&window) = self.windows.get(at) else { break };
            let Ok(data) = self.window_mut(window) else { continue };
            let (id, theme, format) = (data.id, data.theme, data.format);
            // Not over an open list: a second popup of the window would
            // end the list's (the display keeps one: "replaced").
            if data.list.is_some() {
                if data.tips.due().is_some() {
                    data.tips.dismiss();
                }
                continue;
            }
            let Some((anchor, text)) = data.tips.take_due(now) else { continue };
            let text = String::from(text);
            let size = Tooltips::size(&text, theme.metric(Metric::CellWidth), theme.metric(Metric::TextHeight));
            let Some(popup) = self.backend.popup(id, POPUP_TOOLTIP, anchor, size) else {
                if let Ok(data) = self.window_mut(window) {
                    data.tips.dismiss();
                }
                continue;
            };
            let Ok(data) = self.window_mut(window) else { continue };
            let mut glyphs = data.glyphs.take();
            if let Some(mut surface) = self.backend.surface(popup) {
                let all = Rect::new(0, 0, size.0, size.1);
                surface.fill(all, theme.border);
                surface.fill(inset_safe(all, 1), theme.button);
                let margin = crate::tooltip::MARGIN as i32;
                text_line(&mut surface, margin, margin, &text, crate::tooltip::CELLS_MAX, theme.button_text, &mut glyphs, &format);
            }
            self.backend.damage(popup, Rect::new(0, 0, size.0, size.1));
            if let Ok(data) = self.window_mut(window) {
                data.glyphs = glyphs;
                data.tip = Some(popup);
            }
        }
    }

    /// The backend windows the loop waits on: each window's, then its
    /// popups' - (backend id, window, what: 0 the window, 1 its list, 2
    /// its tooltip).
    fn waited(&self) -> Vec<(usize, Handle, u8)> {
        let mut all = Vec::new();
        for &window in &self.windows {
            let Ok(Object { kind: Kind::Window(data), .. }) = self.objects.get(window) else { continue };
            all.push((data.id, window, 0));
            if let Some(id) = data.list.as_ref().and_then(|list| list.id) {
                all.push((id, window, 1));
            }
            if let Some(id) = data.tip {
                all.push((id, window, 2));
            }
        }
        all
    }

    /// F10: the window's first menu bar opens its first menu - or, open,
    /// closes.
    fn menu_key(&mut self, window: Handle) {
        let Ok(data) = self.window_mut(window) else { return };
        // Open: F10 closes a menu bar's menu; a menu or dialog keeps it.
        if let Some(overlay) = data.overlay {
            if let Ok(Object { kind: Kind::MenuBar(bar), .. }) = self.objects.get_mut(overlay) {
                bar.close();
                self.end_overlay(window);
            }
            return;
        }
        let mut all = Vec::new();
        self.subtree(window, &mut all);
        let Some(bar) = all.into_iter().find(|&h| matches!(self.objects.get(h).map(|o| &o.kind), Ok(Kind::MenuBar(_))) && self.is_shown(h)) else { return };
        if let Ok(Object { kind: Kind::MenuBar(b), .. }) = self.objects.get_mut(bar) {
            b.open(0);
            if b.open_menu().is_none() {
                return;
            }
        }
        self.take_overlay(window, bar);
    }

    /// The overlay gone: the window's keys and pointer its own again.
    fn end_overlay(&mut self, window: Handle) {
        if let Ok(data) = self.window_mut(window) {
            data.overlay = None;
            data.dirty = true;
        }
    }

    /// A key to the open menu bar, menu or dialog.
    fn overlay_key(&mut self, window: Handle, overlay: Handle, key: Key, shift: bool) {
        let mut events = Vec::new();
        let mut ended = false;
        match self.objects.get_mut(overlay).map(|o| &mut o.kind) {
            Ok(Kind::MenuBar(bar)) => {
                bar_outcome(bar.key(key), &mut events);
                ended = bar.open_menu().is_none();
            }
            Ok(Kind::Menu(data)) => {
                if let Some(menu) = data.open.as_mut() {
                    match menu.key(key) {
                        Some(chosen) => {
                            ended = true;
                            data.open = None;
                            if let Some(index) = chosen {
                                events.push(activate(index as i32));
                            }
                        }
                        None => {}
                    }
                } else {
                    ended = true;
                }
            }
            Ok(Kind::Dialog(data)) => {
                if let Some(dialog) = data.open.as_mut() {
                    if let Some(index) = dialog.key(key, shift) {
                        ended = true;
                        data.open = None;
                        events.push(activate(index as i32));
                    }
                } else {
                    ended = true;
                }
            }
            _ => ended = true,
        }
        if let Ok(data) = self.window_mut(window) {
            data.dirty = true;
        }
        if ended {
            self.end_overlay(window);
        }
        for event in events {
            self.emit(overlay, event);
        }
    }

    /// The pointer to the open menu bar, menu or dialog: in the window's
    /// space (a menu bar's, its own).
    /// `pressed`: the buttons changed - a dialog's button looks different.
    fn overlay_pointer(&mut self, window: Handle, overlay: Handle, x: i32, y: i32, buttons: u8, pressed: bool) {
        let (ox, oy) = self.origin(overlay);
        let mut events = Vec::new();
        let mut ended = false;
        let mut changed = true;
        match self.objects.get_mut(overlay).map(|o| &mut o.kind) {
            Ok(Kind::MenuBar(bar)) => {
                changed = bar_outcome(bar.pointer(x - ox, y - oy, buttons), &mut events);
                ended = bar.open_menu().is_none();
            }
            Ok(Kind::Menu(data)) => match data.open.as_mut().map(|menu| menu.pointer(x, y, buttons)) {
                Some(Some(chosen)) => {
                    ended = true;
                    data.open = None;
                    if let Some(index) = chosen {
                        events.push(activate(index as i32));
                    }
                }
                Some(None) => changed = false,
                None => ended = true,
            },
            Ok(Kind::Dialog(data)) => match data.open.as_mut().map(|dialog| dialog.pointer(x, y, buttons)) {
                Some(Some(index)) => {
                    ended = true;
                    data.open = None;
                    events.push(activate(index as i32));
                }
                Some(None) => changed = pressed,
                None => ended = true,
            },
            _ => ended = true,
        }
        if changed {
            if let Ok(data) = self.window_mut(window) {
                data.dirty = true;
            }
        }
        if ended {
            self.end_overlay(window);
        }
        for event in events {
            self.emit(overlay, event);
        }
    }

    /// A menu's, dialog's or menu bar's open part closed (its window
    /// gone).
    fn close_overlay_object(&mut self, overlay: Handle) {
        match self.objects.get_mut(overlay).map(|o| &mut o.kind) {
            Ok(Kind::Menu(data)) => data.open = None,
            Ok(Kind::Dialog(data)) => data.open = None,
            Ok(Kind::MenuBar(bar)) => bar.close(),
            _ => {}
        }
    }

    /// Whether `object` is open over some window already.
    fn is_overlay(&self, object: Handle) -> bool {
        self.windows.iter().any(|&window| matches!(self.objects.get(window).map(|o| &o.kind), Ok(Kind::Window(data)) if data.overlay == Some(object)))
    }

    /// Menu `menu` opened over `window` at (x, y) of it (1.4).
    pub fn menu_popup(&mut self, menu: Handle, window: Handle, x: i32, y: i32) -> Result<(), Error> {
        let (width, height) = {
            let data = self.window_mut(window)?;
            if data.overlay.is_some() {
                return Err(Error::Busy);
            }
            (data.width, data.height)
        };
        if self.is_overlay(menu) {
            return Err(Error::Busy);
        }
        let Kind::Menu(data) = &mut self.objects.get_mut(menu)?.kind else { return Err(Error::Kind) };
        if data.items.is_empty() {
            return Err(Error::Range);
        }
        let cells = data.items.iter().map(|item| cells(item)).max().unwrap_or(0) + 2;
        let names: Vec<&str> = data.items.iter().map(String::as_str).collect();
        let mut opened = Menu::new(Rect::new(1, 1, width.saturating_sub(2), height.saturating_sub(2)), x, y, cells * CELL_WIDTH + 12, &names);
        opened.list.select_row(0);
        data.open = Some(opened);
        self.take_overlay(window, menu);
        Ok(())
    }

    /// Dialog `dialog` shown over `window` (1.4), its first button with
    /// the focus.
    pub fn dialog_show(&mut self, dialog: Handle, window: Handle) -> Result<(), Error> {
        let (width, height) = {
            let data = self.window_mut(window)?;
            if data.overlay.is_some() {
                return Err(Error::Busy);
            }
            (data.width, data.height)
        };
        if self.is_overlay(dialog) {
            return Err(Error::Busy);
        }
        let Kind::Dialog(data) = &mut self.objects.get_mut(dialog)?.kind else { return Err(Error::Kind) };
        if data.buttons.is_empty() {
            return Err(Error::Range);
        }
        let buttons_width = data.buttons.len() as u32 * 104 + 24;
        let wanted = (cells(&data.message) * CELL_WIDTH + 48).max(buttons_width).max(240);
        let area = Rect::new(0, 0, width, height);
        let opened = Dialog::new(area, wanted.min(width.saturating_sub(16)), &data.message, &data.buttons);
        data.open = Some(opened);
        self.take_overlay(window, dialog);
        Ok(())
    }

    /// `overlay` over `window`: an open drop-down's list and a tooltip
    /// closed, the keys and the pointer to it.
    fn take_overlay(&mut self, window: Handle, overlay: Handle) {
        if let Some(focus) = self.window_mut(window).ok().and_then(|data| data.focus) {
            self.close_list_of(focus);
        }
        self.close_tip(window);
        if let Ok(data) = self.window_mut(window) {
            data.overlay = Some(overlay);
            data.dirty = true;
        }
    }

    /// A dialog's button label kept for the library's life: the toolkit's
    /// buttons hold `&'static` labels. The same text is kept once, so a
    /// program showing the same dialog again keeps nothing more.
    pub fn static_label(&mut self, label: &str) -> Result<&'static str, Error> {
        if let Some(&kept) = self.labels.iter().find(|&&kept| kept == label) {
            return Ok(kept);
        }
        if self.labels.len() >= LABELS_MAX {
            return Err(Error::Range);
        }
        let kept: &'static str = alloc::boxed::Box::leak(String::from(label).into_boxed_str());
        self.labels.push(kept);
        Ok(kept)
    }

    /// The tabs Ctrl+Tab turns: the focus's own, or the nearest it is on
    /// a page of; else the window's first that shows.
    fn tabs_for(&self, window: Handle, focus: Option<Handle>) -> Option<Handle> {
        let mut at = focus;
        for _ in 0..=OBJECTS_MAX {
            let Some(handle) = at else { break };
            let Ok(object) = self.objects.get(handle) else { break };
            if matches!(object.kind, Kind::Tabs(_)) {
                return Some(handle);
            }
            at = object.parent;
        }
        let mut all = Vec::new();
        self.subtree(window, &mut all);
        all.into_iter().find(|&h| matches!(self.objects.get(h).map(|o| &o.kind), Ok(Kind::Tabs(_))) && self.is_shown(h))
    }

    /// The focus on a widget whose page no longer shows moved to the
    /// tabs that hid it (the nearest shown one above it).
    fn keep_focus_shown(&mut self, window: Handle) {
        let Ok(data) = self.window_mut(window) else { return };
        let Some(focus) = data.focus else { return };
        if self.is_shown(focus) {
            return;
        }
        let mut at = self.objects.get(focus).ok().and_then(|o| o.parent);
        for _ in 0..=OBJECTS_MAX {
            let Some(handle) = at else { break };
            if matches!(self.objects.get(handle).map(|o| &o.kind), Ok(Kind::Tabs(_))) && self.is_shown(handle) {
                // A spin box on the page put away: what was typed taken.
                self.commit_spin(focus);
                if let Ok(data) = self.window_mut(window) {
                    data.focus = Some(handle);
                    data.dirty = true;
                }
                return;
            }
            at = self.objects.get(handle).ok().and_then(|o| o.parent);
        }
    }

    /// Whether backend window `id` is still `window`'s own (what 0), its
    /// list's popup (1) or its tooltip's (2).
    fn still_waited(&self, id: usize, window: Handle, what: u8) -> bool {
        let Ok(Object { kind: Kind::Window(data), .. }) = self.objects.get(window) else { return false };
        match what {
            0 => data.id == id,
            1 => data.list.as_ref().and_then(|list| list.id) == Some(id),
            _ => data.tip == Some(id),
        }
    }

    /// `widget`'s tooltip set (None: taken away).
    pub fn set_tooltip(&mut self, widget: Handle, text: Option<String>) -> Result<(), Error> {
        let object = self.objects.get_mut(widget)?;
        if matches!(object.kind, Kind::Window(_) | Kind::Canvas(_)) {
            return Err(Error::Kind);
        }
        let had = object.tooltip.is_some();
        object.tooltip = text;
        let has = object.tooltip.is_some();
        self.tooltips = self.tooltips + usize::from(has) - usize::from(had);
        self.touch(widget);
        Ok(())
    }

    /// What the screen reader says of `widget` (1.4): its words, as the
    /// Rust toolkit's form says them.
    pub fn spoken(&self, widget: Handle) -> Result<String, Error> {
        Ok(match &self.objects.get(widget)?.kind {
            Kind::Label(text) => text.clone(),
            Kind::Button(data) => alloc::format!("{}, button", data.label),
            Kind::Check(data) => alloc::format!("{}, check box, {}", data.label, if data.checked { "checked" } else { "not checked" }),
            Kind::Entry(field) => field.spoken(),
            Kind::List(list) => match list.selected() {
                Some(row) => alloc::format!("{}, {} of {}", list.items()[row], row + 1, list.items().len()),
                None => alloc::format!("list, {} items", list.items().len()),
            },
            Kind::Text(_) => String::from("text, edit"),
            Kind::Combo(combo) => combo.spoken(),
            Kind::Radio(radio) => radio.spoken(),
            Kind::MenuBar(bar) => bar.spoken(),
            Kind::Menu(data) => data.open.as_ref().map_or_else(|| String::from("menu"), Menu::spoken),
            Kind::Dialog(data) => data.open.as_ref().map_or_else(|| alloc::format!("dialog, {}", data.message), Dialog::spoken),
            Kind::Tabs(data) => data.bar.spoken(),
            Kind::Split(data) => data.pane.spoken(),
            Kind::Progress(bar) => bar.spoken(),
            Kind::Slider(slider) => slider.spoken(),
            Kind::Toolbar(bar) => bar.spoken(),
            Kind::Status(bar) => bar.spoken(),
            Kind::Spin(spin) => spin.spoken(),
            Kind::Date(date) => date.spoken(),
            Kind::Colour(colour) => colour.spoken(),
            _ => return Err(Error::Kind),
        })
    }
}

/// A window's backend id.
fn data_id(state: &State, window: Handle) -> Option<usize> {
    match state.objects.get(window).map(|o| &o.kind) {
        Ok(Kind::Window(data)) => Some(data.id),
        _ => None,
    }
}

/// TAAJ_POPUP_MENU and _TOOLTIP (libc's taaj/window.h).
const POPUP_MENU: i32 = 1;
const POPUP_TOOLTIP: i32 = 2;

/// What drawing needs of its window.
pub struct Look {
    pub theme: Theme,
    pub format: Format,
    /// The focused widget, if the window has the keyboard.
    pub focus: Option<Handle>,
}

/// The check box's square, a side.
const CHECK_BOX: u32 = 16;

/// Characters in `text`: its cells in the toolkit's font.
fn cells(text: &str) -> u32 {
    text.chars().count().min(SIDE_MAX as usize) as u32
}

/// `inset` that never underflows (a margin larger than the area).
fn inset_safe(area: Rect, margin: u32) -> Rect {
    let margin = margin.min(area.width / 2).min(area.height / 2);
    inset(area, margin)
}

fn key_code(key: Key) -> (u32, u32) {
    match key {
        Key::Char(c) => (c as u32, 0),
        Key::Enter => (keys::ENTER, 0),
        Key::Backspace => (keys::BACKSPACE, 0),
        Key::Delete => (keys::DELETE, 0),
        Key::Tab => (keys::TAB, 0),
        Key::Up => (keys::UP, 0),
        Key::Down => (keys::DOWN, 0),
        Key::Left => (keys::LEFT, 0),
        Key::Right => (keys::RIGHT, 0),
        Key::Home => (keys::HOME, 0),
        Key::End => (keys::END, 0),
        Key::PageUp => (keys::PAGE_UP, 0),
        Key::PageDown => (keys::PAGE_DOWN, 0),
        Key::Control(letter) => (u32::from(letter.to_ascii_lowercase()), keys::CONTROL),
    }
}

/// A control's outcome (widgets-1) as signals; whether it took the key
/// or changed anything.
/// ACTIVATE with `index`.
fn activate(index: i32) -> CEvent {
    let mut event = CEvent::new(Signal::Activate);
    event.index = index;
    event
}

/// A menu bar's outcome as its signal: ACTIVATE, the menu's index in the
/// upper half of `index`, the entry's in the lower (TAAJ_UI_MENU_ITEM).
fn bar_outcome(outcome: BarOutcome, events: &mut Vec<CEvent>) -> bool {
    match outcome {
        BarOutcome::Nothing => false,
        BarOutcome::Redraw => true,
        BarOutcome::Chosen { menu, entry } => {
            events.push(activate(((menu as i32) << 16) | entry as i32));
            true
        }
    }
}

/// A split pane given `rect`, its divider where the program wanted it
/// (the middle, at first), once there is room: whether that was done.
fn place_split(pane: &mut SplitPane, wanted: Option<u32>, rect: Rect) -> bool {
    pane.set_rect(rect);
    let Some(at) = wanted else { return false };
    let length = if pane.is_side_by_side() { rect.width } else { rect.height };
    if length == 0 {
        return false;
    }
    pane.set_position(if at == SPLIT_HALF { length.saturating_sub(DIVIDER) / 2 } else { at });
    // Kept for a later, larger layout until the room holds it.
    at == SPLIT_HALF || pane.position() == at
}

fn control_outcome(outcome: ControlOutcome, events: &mut Vec<CEvent>) -> bool {
    match outcome {
        ControlOutcome::Nothing => false,
        ControlOutcome::Selected(index) => {
            let mut event = CEvent::new(Signal::Selected);
            event.index = index as i32;
            events.push(event);
            true
        }
        ControlOutcome::Activated(index) => {
            let mut event = CEvent::new(Signal::Clicked);
            event.index = index as i32;
            events.push(event);
            true
        }
        ControlOutcome::Changed => {
            events.push(CEvent::new(Signal::Changed));
            true
        }
        _ => true,
    }
}

/// A list's outcome as signals; whether it changed anything.
fn list_outcome(outcome: ListOutcome, events: &mut Vec<CEvent>) -> bool {
    match outcome {
        ListOutcome::Nothing => false,
        ListOutcome::Scrolled => true,
        ListOutcome::Selected(row) => {
            let mut event = CEvent::new(Signal::Selected);
            event.index = row as i32;
            events.push(event);
            true
        }
        ListOutcome::Activated(row) => {
            let mut event = CEvent::new(Signal::Activate);
            event.index = row as i32;
            events.push(event);
            true
        }
    }
}

/// A scroll area's bar: its track and thumb, if the content is taller.
fn scroll_bar(rect: Rect, data: &ScrollData) -> Option<(Rect, Rect)> {
    if data.content <= rect.height || rect.width < SCROLL_BAR || rect.height == 0 {
        return None;
    }
    let track = Rect::new(rect.x + (rect.width - SCROLL_BAR) as i32, rect.y, SCROLL_BAR, rect.height);
    let length = ((u64::from(rect.height) * u64::from(rect.height) / u64::from(data.content.max(1))) as u32).max(16).min(rect.height);
    let most = data.content - rect.height;
    let room = rect.height - length;
    let at = (u64::from(room) * u64::from(data.offset.min(most)) / u64::from(most.max(1))) as u32;
    Some((track, Rect::new(track.x, track.y + at as i32, SCROLL_BAR, length)))
}

/// The pointer on a scroll area's bar: a press on the thumb holds it, on
/// the track pages; a held thumb follows. Whether it moved.
fn scroll_pointer(rect: Rect, data: &mut ScrollData, x: i32, y: i32, buttons: u8, pressed: bool) -> bool {
    if buttons & LEFT_BUTTON == 0 {
        data.dragging = None;
        return false;
    }
    let Some((track, thumb)) = scroll_bar(rect, data) else { return false };
    let most = data.content - rect.height;
    if let (false, Some(grip)) = (pressed, data.dragging) {
        let room = track.height.saturating_sub(thumb.height).max(1);
        let at = (y - grip - track.y).clamp(0, room as i32) as u64;
        let offset = ((at * u64::from(most) + u64::from(room) / 2) / u64::from(room)) as u32;
        let moved = offset != data.offset;
        data.offset = offset;
        return moved;
    }
    if !pressed {
        return false;
    }
    if thumb.contains(x, y) {
        data.dragging = Some(y - thumb.y);
        return false;
    }
    data.offset = if y < thumb.y { data.offset.saturating_sub(rect.height) } else { data.offset.saturating_add(rect.height).min(most) };
    true
}

/// Draws `handle` and what it holds onto `surface`, whose (0, 0) is the
/// handle's space's.
fn draw(objects: &Objects, handle: Handle, surface: &mut Surface, look: &Look, glyphs: &mut Option<Glyphs>, depth: usize) {
    let Ok(object) = objects.get(handle) else { return };
    if depth > OBJECTS_MAX {
        return;
    }
    let r = object.rect;
    let theme = &look.theme;
    let focused = look.focus == Some(handle);
    let line = text_height();
    match &object.kind {
        Kind::Label(text) => {
            let y = r.y + (r.height.saturating_sub(line) / 2) as i32;
            text_line(surface, r.x + 4, y, text, (r.width.saturating_sub(8) / CELL_WIDTH) as usize, theme.text, glyphs, &look.format);
        }
        Kind::Button(data) => {
            // toolkit::Button::draw's look, with a label of any text.
            surface.fill(r, if focused { theme.focus } else { theme.button_edge });
            let face = inset_safe(r, if focused { 2 } else { 1 });
            let pressed = data.press.pressed();
            surface.fill(face, if pressed { theme.button_pressed } else { theme.button });
            let shift = i32::from(pressed);
            let width = cells(&data.label) * CELL_WIDTH;
            let x = r.x + (r.width.saturating_sub(width) / 2) as i32 + shift;
            let y = r.y + (r.height.saturating_sub(line) / 2) as i32 + shift;
            let (mut inside, area) = surface.region(face);
            text_line(&mut inside, x - area.x, y - area.y, &data.label, (face.width / CELL_WIDTH) as usize, theme.button_text, glyphs, &look.format);
        }
        Kind::Entry(field) => field.draw(surface, theme, focused, glyphs, &look.format),
        Kind::Check(data) => {
            let y = r.y + (r.height.saturating_sub(CHECK_BOX) / 2) as i32;
            let square = Rect::new(r.x + 2, y, CHECK_BOX, CHECK_BOX);
            surface.fill(square, if focused { theme.focus } else { theme.button_edge });
            surface.fill(inset(square, 2), theme.panel);
            if data.checked {
                surface.fill(inset(square, 4), theme.focus);
            }
            let ty = r.y + (r.height.saturating_sub(line) / 2) as i32;
            let x = square.x + CHECK_BOX as i32 + 8;
            let room = r.width.saturating_sub(CHECK_BOX + 10);
            text_line(surface, x, ty, &data.label, (room / CELL_WIDTH) as usize, theme.text, glyphs, &look.format);
        }
        Kind::List(list) => list.draw(surface, theme, focused, glyphs, &look.format),
        Kind::Combo(combo) => combo.draw(surface, theme, focused, glyphs, &look.format),
        Kind::Radio(radio) => radio.draw(surface, theme, focused, glyphs, &look.format),
        // The bar, and its open menu - drawn again over everything by
        // `compose`, where it lies over the window.
        Kind::MenuBar(bar) => bar.draw(surface, theme, glyphs, &look.format),
        // Drawn by `compose`, over the window, while open.
        Kind::Menu(_) | Kind::Dialog(_) => {}
        Kind::Progress(bar) => bar.draw(surface, theme, glyphs, &look.format),
        Kind::Slider(slider) => slider.draw(surface, theme, focused, glyphs, &look.format),
        Kind::Toolbar(bar) => bar.draw(surface, theme, focused, glyphs, &look.format),
        Kind::Status(bar) => bar.draw(surface, theme, glyphs, &look.format),
        Kind::Spin(spin) => spin.draw(surface, theme, focused, glyphs, &look.format),
        Kind::Date(date) => date.draw(surface, theme, focused, glyphs, &look.format),
        Kind::Colour(colour) => colour.draw(surface, theme, focused, glyphs, &look.format),
        Kind::Split(data) => {
            for &child in data.children.iter().flatten() {
                draw(objects, child, surface, look, glyphs, depth + 1);
            }
            data.pane.draw(surface, theme, focused, glyphs, &look.format);
        }
        Kind::Tabs(data) => {
            data.bar.draw(surface, theme, focused, glyphs, &look.format);
            if let Some(page) = data.shown() {
                draw(objects, page, surface, look, glyphs, depth + 1);
            }
        }
        Kind::Text(view) => view.draw(surface, theme, focused, glyphs, &look.format),
        Kind::Drawing(data) => {
            if let Some(image) = Image::new(&data.pixels, data.size.0, data.size.1, data.size.0 as usize) {
                surface.copy(&image, image.bounds(), r.x, r.y);
            }
            if focused {
                surface.fill(Rect::new(r.x, r.y + r.height as i32 - 2, r.width, 2), theme.focus);
            }
        }
        Kind::Box(data) => {
            for &(child, _) in &data.children {
                draw(objects, child, surface, look, glyphs, depth + 1);
            }
        }
        Kind::Scroll(data) => {
            // The content drawn on pixels of the area's size, its own
            // space's (0, 0) their top-left, then copied in: what is
            // scrolled out of the area is cut off for free.
            if r.width > 0 && r.height > 0 {
                let mut pixels = vec![theme.panel; r.width as usize * r.height as usize];
                if let Some(mut inner) = Surface::new(&mut pixels, r.width, r.height, r.width as usize) {
                    if let Some(child) = data.child {
                        draw(objects, child, &mut inner, look, glyphs, depth + 1);
                    }
                }
                if let Some(image) = Image::new(&pixels, r.width, r.height, r.width as usize) {
                    surface.copy(&image, image.bounds(), r.x, r.y);
                }
            }
            if let Some((track, thumb)) = scroll_bar(r, data) {
                surface.fill(track, theme.border);
                surface.fill(inset(thumb, 1), theme.button_edge);
            }
        }
        Kind::Window(_) | Kind::Canvas(_) => {}
    }
}

// ---- making widgets ---------------------------------------------------------------

pub fn label(text: String) -> Kind {
    Kind::Label(text)
}

pub fn button(label: String) -> Kind {
    Kind::Button(ButtonData { label, press: Button::new(Rect::default(), b"") })
}

pub fn entry(max: usize) -> Kind {
    Kind::Entry(TextField::new(Rect::default(), max))
}

pub fn check(label: String, checked: bool) -> Kind {
    Kind::Check(CheckData { label, checked, held: false })
}

pub fn list() -> Kind {
    Kind::List(List::new(Rect::default()))
}

pub fn text_view() -> Kind {
    Kind::Text(TextView::new())
}

pub fn drawing(width: u32, height: u32, focusable: bool) -> Kind {
    Kind::Drawing(DrawingData { min: (width, height), focusable, pixels: Vec::new(), size: (0, 0), wanted: true })
}

pub fn box_(vertical: bool, spacing: u32, margin: u32) -> Kind {
    Kind::Box(BoxData { vertical, spacing, margin, children: Vec::new() })
}

pub fn scroll() -> Kind {
    Kind::Scroll(ScrollData { child: None, offset: 0, content: 0, dragging: None })
}

/// A widget's request (taaj_ui_widget_set_size_request).
pub fn set_request(object: &mut Object, width: u32, height: u32) {
    object.request = (width.min(SIDE_MAX), height.min(SIDE_MAX));
}

/// Draws a line on a canvas: Bresenham's, both ends, clipped by `put`.
pub fn line(surface: &mut Surface, colour: u32, x0: i32, y0: i32, x1: i32, y1: i32) {
    // In i64, so no coordinate the program gives can overflow; the
    // steps are bounded by the surface (each side at most SIDE_MAX) -
    // a line from far outside is clipped to it first.
    let bounds = surface.bounds();
    let Some((x0, y0, x1, y1)) = clip_line(bounds, i64::from(x0), i64::from(y0), i64::from(x1), i64::from(y1)) else { return };
    let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
    let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
    let (mut x, mut y, mut error) = (x0, y0, dx + dy);
    loop {
        surface.put(x as i32, y as i32, colour);
        if x == x1 && y == y1 {
            break;
        }
        let twice = 2 * error;
        if twice >= dy {
            error += dy;
            x += sx;
        }
        if twice <= dx {
            error += dx;
            y += sy;
        }
    }
}

/// The part of a line inside `bounds` (Liang-Barsky, in fixed steps of
/// the line's own direction), rounded to pixels: None if it misses.
fn clip_line(bounds: Rect, x0: i64, y0: i64, x1: i64, y1: i64) -> Option<(i64, i64, i64, i64)> {
    let (left, top) = (i64::from(bounds.x), i64::from(bounds.y));
    let (right, bottom) = (left + i64::from(bounds.width) - 1, top + i64::from(bounds.height) - 1);
    if right < left || bottom < top {
        return None;
    }
    let inside = |x: i64, y: i64| x >= left && x <= right && y >= top && y <= bottom;
    if inside(x0, y0) && inside(x1, y1) {
        return Some((x0, y0, x1, y1));
    }
    // Parametric in f64: coordinates are at most 2^32 apart, exact enough
    // to land within a pixel of the true crossing.
    let (dx, dy) = ((x1 - x0) as f64, (y1 - y0) as f64);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    let edges = [(-dx, (x0 - left) as f64), (dx, (right - x0) as f64), (-dy, (y0 - top) as f64), (dy, (bottom - y0) as f64)];
    for (p, q) in edges {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return None;
                }
                if r > t0 {
                    t0 = r;
                }
            } else {
                if r < t0 {
                    return None;
                }
                if r < t1 {
                    t1 = r;
                }
            }
        }
    }
    let at = |t: f64| -> (i64, i64) {
        let x = x0 as f64 + t * dx;
        let y = y0 as f64 + t * dy;
        let round = |v: f64| if v < 0.0 { (v - 0.5) as i64 } else { (v + 0.5) as i64 };
        (round(x).clamp(left, right), round(y).clamp(top, bottom))
    };
    let (ax, ay) = at(t0);
    let (bx, by) = at(t1);
    Some((ax, ay, bx, by))
}

/// The scroll area's place in its content, for tests and the header's
/// get_rect.
pub fn scroll_offset(object: &Object) -> Option<u32> {
    match &object.kind {
        Kind::Scroll(data) => Some(data.offset),
        _ => None,
    }
}

/// `(byte)` the toolkit draws for a cell: used by `taaj_ui_text_size`.
pub fn text_size(text: &str) -> (u32, u32) {
    (cells(text) * CELL_WIDTH, text_height())
}

/// The canvas's colours by theme (TAAJ_UI_COLOR_*: the toolkit's
/// `Role` numbers), as pixels of `theme`'s format.
pub fn theme_colour(theme: &Theme, which: i32) -> Option<u32> {
    Some(theme.role(Role::from_code(u32::try_from(which).ok()?)?))
}

/// A role's colour in `looks`' theme as 0xRRGGBB (taaj_ui_theme_color,
/// k275-theme-1): the theme made in XRGB8888, so exact whatever the
/// screen's format. `Error::Range` for a role this library does not
/// know (a later header's).
pub fn theme_rgb(looks: Looks, which: i32) -> Result<u32, Error> {
    theme_rgb_accented(looks, crate::accent::DEFAULT, which)
}

/// `theme_rgb` with the window's accent colour (look-1): `Accent`,
/// `Focus` and `Selection` are it, and the text on them readable.
pub fn theme_rgb_accented(looks: Looks, accent: u32, which: i32) -> Result<u32, Error> {
    let role = u32::try_from(which).ok().and_then(Role::from_code).ok_or(Error::Range)?;
    Ok(Theme::chosen_accented(Format::XRGB8888, looks.contrast, looks.light, accent).role(role))
}

/// A size in `looks`' theme (taaj_ui_theme_metric): positive, or
/// `Error::Range` for a metric this library does not know.
pub fn theme_metric(looks: Looks, which: i32) -> Result<u32, Error> {
    let metric = u32::try_from(which).ok().and_then(Metric::from_code).ok_or(Error::Range)?;
    Ok(Theme::of(Format::XRGB8888, looks).metric(metric))
}

/// TAAJ_UI_THEME_LIGHT and _CONTRAST.
pub const THEME_LIGHT: i32 = 1;
pub const THEME_CONTRAST: i32 = 2;

/// Which theme `looks` is (taaj_ui_theme_flags): 0 dark.
pub fn theme_flags(looks: Looks) -> i32 {
    (if looks.light { THEME_LIGHT } else { 0 }) | (if looks.contrast { THEME_CONTRAST } else { 0 })
}

/// How many colour roles and metrics this library knows
/// (taaj_ui_theme_colors; the header's TAAJ_UI_*_COUNT).
pub const THEME_COLORS: usize = Role::ALL.len();
pub const THEME_METRICS: usize = Metric::ALL.len();

/// A picture mixed onto a canvas (taaj_ui_canvas_image): `rgba` is
/// `height` rows of `stride` bytes, checked by the caller to be that
/// long.
#[allow(clippy::too_many_arguments)] // taaj_ui_canvas_image's own
pub fn image(surface: &mut Surface, format: &Format, x: i32, y: i32, width: u32, height: u32, rgba: &[u8], stride: usize) {
    let bounds = surface.bounds();
    for row in 0..height {
        let py = i64::from(y) + i64::from(row);
        if py < 0 || py >= i64::from(bounds.height) {
            continue;
        }
        for column in 0..width {
            let px = i64::from(x) + i64::from(column);
            if px < 0 || px >= i64::from(bounds.width) {
                continue;
            }
            let at = row as usize * stride + column as usize * 4;
            let Some(&[r, g, b, a]) = rgba.get(at..at + 4).and_then(|p| <&[u8; 4]>::try_from(p).ok()) else { continue };
            if a == 0 {
                continue;
            }
            let under = surface.get(px as i32, py as i32).unwrap_or(0);
            surface.put(px as i32, py as i32, format.mix(under, format.pixel(r, g, b), a));
        }
    }
}

// ---- the loop ------------------------------------------------------------------------

/// A choice's answer as a call: the name with its 0 (a 0 inside it - not
/// in a plain name - would end it early for C).
fn chosen_call(choosing: Choosing, window: Handle, status: u8, fd: i32, name: &str) -> Call {
    let mut bytes: Vec<u8> = name.bytes().take_while(|&b| b != 0).collect();
    bytes.push(0);
    Call::Chosen { callback: choosing.callback, window, status: i32::from(status), fd, name: bytes, data: choosing.data }
}

/// The C value of a handle (a pointer that is not an address).
pub fn to_c(handle: Handle) -> *mut c_void {
    handle.0 as usize as *mut c_void
}

/// Calls the handlers gathered, the state let go.
pub fn run_calls(calls: Vec<Call>) {
    for call in calls {
        match call {
            Call::Signal { callback, widget, event, data } => callback(to_c(widget), &event, data),
            // Not Busy: no handler is running, and nothing else holds the
            // state between calls (the app may be gone: nothing to do).
            Call::Over { window } => {
                let _ = with(|state| {
                    state.clipboard_over(window);
                    Ok(())
                });
            }
            Call::Chosen { callback, window, status, fd, name, data } => callback(to_c(window), status, fd, name.as_ptr().cast(), data),
        }
    }
}

/// The milliseconds to wait: the program's limit (negative: none) and
/// the next timer's, the nearer.
fn wait_for(timeout_ms: i32, timer: Option<u64>) -> i32 {
    let timer = timer.map(|ms| ms.min(i32::MAX as u64) as i32);
    match (timeout_ms < 0, timer) {
        (true, None) => -1,
        (true, Some(timer)) => timer,
        (false, None) => timeout_ms,
        (false, Some(timer)) => timeout_ms.min(timer),
    }
}

/// One turn of the loop (taaj_ui_app_iterate): whether anything was
/// handled.
pub fn iterate(app: u64, timeout_ms: i32) -> Result<bool, Error> {
    with_app(app, |state| {
        if state.running {
            return Err(Error::Busy);
        }
        state.running = true;
        Ok(())
    })?;
    let result = turn(app, timeout_ms);
    // The app cannot have gone: it is not destroyed while running.
    let _ = with_app(app, |state| {
        state.running = false;
        Ok(())
    });
    result
}

fn turn(app: u64, timeout_ms: i32) -> Result<bool, Error> {
    let mut handled = false;
    // Draw what changed: the drawing areas' handlers first, the state let
    // go while they run, then every widget onto the window.
    let windows = with_app(app, |state| Ok(state.windows.clone()))?;
    for window in windows {
        let prepared = with_app(app, |state| {
            if !state.wants_drawing(window) {
                return Ok(None);
            }
            let canvases = state.prepare(window)?;
            Ok(Some((canvases, core::mem::take(&mut state.calls))))
        });
        let Ok(Some((canvases, calls))) = prepared else { continue };
        run_calls(calls);
        with_app(app, |state| {
            for canvas in canvases {
                state.remove(canvas);
            }
            if state.object(window).is_ok() {
                state.compose(window);
            }
            Ok(())
        })?;
    }
    // Wait for a window's event, or the next timer, or the time given.
    let ready = with_app(app, |state| {
        let wait = if state.quit { 0 } else { wait_for(timeout_ms, state.next_timer()) };
        let waited = state.waited();
        let mut ready = Vec::new();
        if waited.len() > state.windows.len() {
            // Popups open (1.4): the windows and their popups waited on
            // together, at once, by their descriptors.
            let ids: Vec<usize> = waited.iter().map(|&(id, _, _)| id).collect();
            let mut found = Vec::new();
            if let Some(id) = state.backend.wait_any(&ids, wait) {
                found.extend(waited.iter().copied().filter(|&(at, _, _)| at == id));
            }
            return Ok(found);
        }
        let windows = state.windows.clone();
        match windows.len() {
            0 => {}
            1 => {
                if state.wait(windows[0], wait) != Wait::Timeout {
                    ready.push(windows[0]);
                }
            }
            _ => {
                // libc waits on one window at a time: each is looked at,
                // then the first waited on for a slice, and again.
                let mut left = wait;
                loop {
                    for &window in &windows {
                        if state.wait(window, 0) != Wait::Timeout {
                            ready.push(window);
                        }
                    }
                    if !ready.is_empty() || left == 0 {
                        break;
                    }
                    let slice = if left < 0 { MANY_WINDOWS_SLICE_MS } else { left.min(MANY_WINDOWS_SLICE_MS) };
                    if state.wait(windows[0], slice) != Wait::Timeout {
                        ready.push(windows[0]);
                        break;
                    }
                    if left > 0 {
                        left -= slice;
                    }
                }
            }
        }
        Ok(ready.into_iter().filter_map(|window| waited.iter().copied().find(|&(_, w, what)| w == window && what == 0)).collect())
    })?;
    // Each ready window's (or popup's) events, its handlers called after
    // each.
    for (id, window, what) in ready {
        for _ in 0..State::events_per_turn() {
            let (calls, more) = with_app(app, |state| {
                // Still there and still this window's (or popup's): a
                // handler before may have closed it, and its backend slot
                // been given to a new one.
                if !state.still_waited(id, window, what) {
                    return Ok((Vec::new(), false));
                }
                let event = state.backend.event(id);
                match what {
                    0 => state.deliver(window, event),
                    1 => state.deliver_list(window, event),
                    _ => state.deliver_tip(window, event),
                }
                let more = state.object(window).is_ok() && state.backend.wait(id, 0) == Wait::Ready;
                Ok((core::mem::take(&mut state.calls), more))
            })?;
            run_calls(calls);
            handled = true;
            if !more {
                break;
            }
        }
    }
    // Tooltips due (1.4).
    with_app(app, |state| {
        state.show_tips();
        Ok(())
    })?;
    // The timers due.
    let due = with_app(app, |state| Ok(state.timers_due()))?;
    for (id, callback, data) in due {
        let again = callback(data) != 0;
        with_app(app, |state| {
            state.timer_ran(id, again);
            Ok(())
        })?;
        handled = true;
    }
    Ok(handled)
}

/// The loop until no window is left or quit is asked (taaj_ui_app_run).
pub fn run(app: u64) -> Result<(), Error> {
    loop {
        let stop = with_app(app, |state| {
            if state.running {
                return Err(Error::Busy);
            }
            let stop = state.quit || state.windows.is_empty();
            state.quit = false;
            Ok(stop)
        })?;
        if stop {
            return Ok(());
        }
        iterate(app, -1)?;
    }
}
