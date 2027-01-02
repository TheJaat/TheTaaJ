//! Windows, with no machine in them.
//!
//! - `protocol`: what a program and the window server say to each other,
//!   as bytes - opening a window, damage, keys, clicks, focus, closing.
//! - `apps`: the panel menu's entries, from files (K275): the system's
//!   own and each package's in /system/apps.
//! - `calc`: the calculator's arithmetic (K121).
//! - `canvas`: the drawing program's picture - a round brush along the
//!   pointer's path, and a bounded undo history (paint-1, K236).
//! - `chooser`: the file chooser's decisions and messages (K279): plain
//!   names only, folders walked, a save over a file asked first.
//! - `desktop`: the server's bookkeeping - where each window is, which
//!   is on top, which has the keys, what a press, a drag or a click on
//!   a close box means.
//! - `toolkit`: the colours, the window frame, and a label and a button
//!   for programs to put in their windows.
//! - `glyphs`: characters beyond ASCII in cells, from TrueType fonts
//!   (K43, K117).
//! - `terminal`: where the terminal goes on the screen, and its cells
//!   (K115) - worked out the same by the terminal and the server.
//! - `screen`: how much a screen of many pixels is scaled (K124).
//! - `widgets`: the toolkit (K118) - layout, a text field, a list and its
//!   scroll bar, a form that moves the focus, a dialog.
//! - `trusted`: the key that always reaches the system, and the screen
//!   lock (K125).
//! - `ui` (feature `c`): libtaajui, the toolkit for C programs
//!   (taaj/ui.h, K275): widgets in a tree of checked handles.
//!   lock (K125) - its passphrase the session's user's, checked by the
//!   log-in (k125-lock-1).
//! - `look`: the desktop's looks (ui-polish-1) - the generated
//!   wallpaper, the icons, the panel's start and task buttons, the
//!   menu's rows, the window frames, the desktop's icons and the face of
//!   the system's own text.
//! - `limits`: how many windows a program may open, and whether it may
//!   cover the screen (K125, k125-lock-1).
//! - `text`: text being edited - lines, a cursor, the view onto them,
//!   and the keys that change them - for the editor.
//!
//! The window server (`display`) and the programs that open windows
//! (through `taaj::window`) do the system calls; everything they decide
//! is decided here, and tested on the host.

#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod accent;
/// Translations (K307, i18n-1; docs/design/translation.md): `tr!` and
/// the rest, for apps - the toolkit's stable interface (3.5: 3.3 on i18n-1).
pub use intl;

pub mod animation;
pub mod blur;
pub mod apps;
pub mod calc;
pub mod canvas;
pub mod cells;
pub mod chooser;
pub mod compose;
pub mod choosers;
pub mod deskmenu;
pub mod desktop;
pub mod drag;
pub mod escape;
pub mod frames;
pub mod gesture;
pub mod glyphs;
pub mod launcher;
pub mod limits;
pub mod look;
pub mod pack;
pub mod popup;
pub mod idle;
pub mod ime_credit;
pub mod protocol;
pub mod screen;
pub mod shadow;
pub mod spoken;
pub mod subpixel;
pub mod terminal;
pub mod text;
pub mod theme;
pub mod toolkit;
pub mod tooltip;
pub mod trusted;
// libtaajui's core and C names (K275, k275-capi-1): only with the `c`
// feature, which only the taajui crate turns on - libc and the Rust
// programs never carry its #[no_mangle] names.
#[cfg(feature = "c")]
pub mod ui;
// The text view: libtaajui's text box, and the Rust toolkit's TextArea
// (widgets-1) - so built without the `c` feature too.
#[path = "ui/textview.rs"]
pub mod textview;
pub mod wallpaper;
pub mod widgets;
pub mod wm;
pub mod clock;
pub mod cursor;
