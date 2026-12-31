//! The desk's own menu and the power group's question (desktop-basics-1):
//! what they show, where, and what a key or a press on them does -
//! decided here and tested on the host. The display draws them, over
//! every window, and does what they answer.
//!
//! **The desk's menu** opens at a right press on the bare desk - no
//! window, no icon, no menu under the pointer - or at the Menu key or
//! Shift+F10 while the desk has the keys (no window has the focus, or
//! its icons were given them, Super+D). It holds `DeskItem::ALL`: change
//! the wallpaper (the Settings window, where it is chosen), Settings, a
//! terminal, and the icons' order. The arrows, Home, End and an item's
//! first letter choose; Enter or space does it; Escape, or a press
//! anywhere outside it, closes it - that press goes no further, as a
//! menu's does (`popup`). It is the display's own: not a window, never in
//! the task bar or the window manager's copy, gone with the display.
//!
//! **The question** comes before Restart and Shut down (`apps::Power::
//! confirms`): "Shut down the computer?", how many windows are open -
//! their unsaved work is lost - and two buttons, the action and Cancel.
//! Enter or space presses the focused button - the action at first, as
//! the menu's row was that already - Escape cancels, Tab and the arrows
//! move between the two; a press on a button presses it, a press outside
//! the question cancels it. While it is up nothing else takes a key or a
//! press: it is the system's, as the menu is.

use crate::apps::Power;
use crate::look::Key;
use alloc::format;
use alloc::string::String;
use gfx::Rect;

/// What the desk's menu holds, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeskItem {
    /// The Settings window, whose Wallpaper rows choose it.
    Wallpaper,
    Settings,
    Terminal,
    /// The desk's icons by name, or as the menu lists them.
    Arrange,
}

impl DeskItem {
    pub const ALL: [DeskItem; 4] = [DeskItem::Wallpaper, DeskItem::Settings, DeskItem::Terminal, DeskItem::Arrange];

    /// What its row shows and the screen reader says - Arrange by what
    /// it would do: `by_name` is how the icons are now.
    pub fn label(self, by_name: bool) -> &'static str {
        match self {
            DeskItem::Wallpaper => "Change wallpaper...",
            DeskItem::Settings => "Settings",
            DeskItem::Terminal => "Open terminal",
            DeskItem::Arrange if by_name => "Arrange icons as installed",
            DeskItem::Arrange => "Arrange icons by name",
        }
    }

    /// The program it starts, if it starts one (the menu's LAUNCH).
    pub fn program(self) -> Option<&'static str> {
        match self {
            DeskItem::Wallpaper | DeskItem::Settings => Some("settings"),
            DeskItem::Terminal => Some("terminal"),
            DeskItem::Arrange => None,
        }
    }
}

/// A row of the desk's menu, its width, and its edge round the rows.
pub const ROW: u32 = 28;
pub const WIDTH: u32 = 344;
pub const PAD: u32 = 4;

/// The setting keeping the icons' order (`DeskItem::Arrange`):
/// `ORDER_NAME` or `ORDER_INSTALLED`, the default.
pub const ORDER_SETTING: &str = "desktop.icon-order";
pub const ORDER_NAME: &str = "name";
pub const ORDER_INSTALLED: &str = "installed";

/// ORDER_SETTING's value read - untrusted text: whether the icons go by
/// name; None for anything but the two words.
pub fn read_order(value: &str) -> Option<bool> {
    match value.trim() {
        ORDER_NAME => Some(true),
        ORDER_INSTALLED => Some(false),
        _ => None,
    }
}

/// ORDER_SETTING's text: `NAME=VALUE`.
pub fn order_setting(by_name: bool) -> String {
    format!("{ORDER_SETTING}={}", if by_name { ORDER_NAME } else { ORDER_INSTALLED })
}

/// What a key or a press did to the menu or the question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer<T> {
    /// Nothing changed.
    Nothing,
    /// Another row or button is chosen: drawn again, and said.
    Moved,
    /// Done: this item, or the question answered yes.
    Chosen(T),
    /// Closed, or cancelled.
    Closed,
}

/// The desk's menu, open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeskMenu {
    area: Rect,
    /// The row chosen by the keys or under the pointer, if any.
    chosen: Option<usize>,
}

impl DeskMenu {
    /// Opened at (x, y) on `desk`: its top-left corner there, or its
    /// right or bottom edge there where it would pass the desk's - and
    /// never outside the desk (a desk smaller than the menu: its corner).
    /// `keys`: opened by a key, the first row chosen.
    pub fn open(x: i32, y: i32, desk: Rect, keys: bool) -> DeskMenu {
        let (width, height) = (WIDTH, DeskItem::ALL.len() as u32 * ROW + 2 * PAD);
        let right = desk.x.saturating_add(desk.width as i32);
        let bottom = desk.y.saturating_add(desk.height as i32);
        let mut left = if x.saturating_add(width as i32) > right { x.saturating_sub(width as i32) } else { x };
        let mut top = if y.saturating_add(height as i32) > bottom { y.saturating_sub(height as i32) } else { y };
        left = left.min(right.saturating_sub(width as i32)).max(desk.x);
        top = top.min(bottom.saturating_sub(height as i32)).max(desk.y);
        DeskMenu { area: Rect::new(left, top, width, height), chosen: keys.then_some(0) }
    }

    /// Everything it covers.
    pub fn area(&self) -> Rect {
        self.area
    }

    /// Each item and its row, top to foot.
    pub fn rows(&self) -> impl Iterator<Item = (DeskItem, Rect)> + '_ {
        let (x, y) = (self.area.x + PAD as i32, self.area.y + PAD as i32);
        DeskItem::ALL.into_iter().enumerate().map(move |(n, item)| (item, Rect::new(x, y + (n as u32 * ROW) as i32, WIDTH - 2 * PAD, ROW)))
    }

    /// The item chosen, if any.
    pub fn chosen(&self) -> Option<DeskItem> {
        self.chosen.map(|n| DeskItem::ALL[n])
    }

    /// The row under (x, y), if any.
    fn row_at(&self, x: i32, y: i32) -> Option<usize> {
        self.rows().position(|(_, row)| row.contains(x, y))
    }

    /// The pointer at (x, y), no button held: the row under it chosen.
    /// Moved if that changed; off the rows, the choice stays.
    pub fn hover(&mut self, x: i32, y: i32) -> Answer<DeskItem> {
        match self.row_at(x, y) {
            Some(n) if self.chosen != Some(n) => {
                self.chosen = Some(n);
                Answer::Moved
            }
            _ => Answer::Nothing,
        }
    }

    /// A press at (x, y): on a row, its item; inside but on none (its
    /// edge), nothing; outside, closed.
    pub fn press(&self, x: i32, y: i32) -> Answer<DeskItem> {
        match self.row_at(x, y) {
            Some(n) => Answer::Chosen(DeskItem::ALL[n]),
            None if self.area.contains(x, y) => Answer::Nothing,
            None => Answer::Closed,
        }
    }

    /// A key, the menu open: `by_name` for Arrange's label, which a
    /// letter is matched against.
    pub fn key(&mut self, key: Key, by_name: bool) -> Answer<DeskItem> {
        let count = DeskItem::ALL.len();
        let next = match key {
            Key::Down => self.chosen.map_or(0, |n| (n + 1) % count),
            Key::Up => self.chosen.map_or(count - 1, |n| (n + count - 1) % count),
            Key::Home => 0,
            Key::End => count - 1,
            Key::Open => return self.chosen().map_or(Answer::Nothing, Answer::Chosen),
            Key::Leave => return Answer::Closed,
            // The next row after the chosen one whose label starts so.
            Key::Letter(letter) => {
                let start = self.chosen.map_or(0, |n| n + 1);
                let found = (0..count).map(|k| (start + k) % count).find(|&n| DeskItem::ALL[n].label(by_name).as_bytes()[0].eq_ignore_ascii_case(&letter));
                match found {
                    Some(n) => n,
                    None => return Answer::Nothing,
                }
            }
            Key::Left | Key::Right => return Answer::Nothing,
        };
        if self.chosen == Some(next) {
            return Answer::Nothing;
        }
        self.chosen = Some(next);
        Answer::Moved
    }
}

/// The question's size, its buttons', and its margin.
pub const QUESTION_WIDTH: u32 = 440;
pub const QUESTION_HEIGHT: u32 = 156;
pub const BUTTON_WIDTH: u32 = 128;
pub const BUTTON_HEIGHT: u32 = 30;
pub const MARGIN: u32 = 16;

/// Where the question's parts are on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Layout {
    pub panel: Rect,
    /// The action's button ("Shut down") and Cancel's, at the foot, the
    /// action on the left.
    pub yes: Rect,
    pub no: Rect,
}

/// What the question before Restart or Shut down says of `count`
/// sessions over SSH, which it ends too (login-followups-1): nothing for
/// none; u32::MAX, not known, says they end too. The log-in screen's
/// question says the same.
pub fn others_said(count: u32) -> Option<String> {
    match count {
        0 => None,
        1 => Some(String::from("1 session over SSH ends too.")),
        u32::MAX => Some(String::from("Sessions over SSH end too.")),
        n => Some(format!("{n} sessions over SSH end too.")),
    }
}

/// "Are you sure?" before Restart or Shut down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Confirm {
    pub power: Power,
    /// How many windows are open: their unsaved work would be lost.
    pub windows: usize,
    /// How many of them said their work is not saved (login-screen-1,
    /// `protocol::Request::Unsaved`).
    pub unsaved: usize,
    /// How many sessions over SSH are open (login-followups-1), which
    /// Restart and Shut down end too: the log-in's answer to OTHERS;
    /// u32::MAX if it could not say; None if not asked (Log off ends only
    /// this session).
    pub others: Option<u32>,
    /// Whether the action's button has the focus (else Cancel's).
    yes: bool,
}

impl Confirm {
    pub fn new(power: Power, windows: usize) -> Confirm {
        Confirm { power, windows, unsaved: 0, others: None, yes: true }
    }

    /// The same, with `others` sessions over SSH open (u32::MAX: not
    /// known), which it ends too.
    pub fn with_others(mut self, others: u32) -> Confirm {
        self.others = Some(others);
        self
    }

    /// What it says of the sessions over SSH it ends, if anything: none
    /// open, or not asked, says nothing.
    pub fn others_line(&self) -> Option<String> {
        others_said(self.others?)
    }

    /// The windows as one short line, beside the line of the sessions
    /// over SSH (`detail_lines`).
    fn windows_short(&self) -> String {
        match (self.windows, self.unsaved) {
            (0, _) => String::from("No windows are open."),
            (1, 1) => String::from("1 window open, unsaved."),
            (1, _) => String::from("1 window is open."),
            (n, 0) => format!("{n} windows are open."),
            (n, m) => format!("{n} windows open, {m} unsaved."),
        }
    }

    /// The same, with `unsaved` of the windows holding unsaved work
    /// (never more than are open).
    pub fn with_unsaved(mut self, unsaved: usize) -> Confirm {
        self.unsaved = unsaved.min(self.windows);
        self
    }

    /// Whether the action's button has the focus.
    pub fn yes_focused(&self) -> bool {
        self.yes
    }

    /// Its heading.
    pub fn title(&self) -> &'static str {
        match self.power {
            Power::Restart => "Restart the computer?",
            Power::ShutDown => "Shut down the computer?",
            Power::LogOff => "Log off?",
            Power::Lock | Power::Sleep => "Are you sure?",
        }
    }

    /// The line under it: the windows open, which are closed.
    pub fn detail(&self) -> String {
        match (self.windows, self.unsaved) {
            (0, _) => String::from("No windows are open."),
            (1, 1) => String::from("1 window is open: it has unsaved work."),
            (1, _) => String::from("1 window is open: work not saved in it is lost."),
            (n, 0) => format!("{n} windows are open: work not saved in them is lost."),
            (n, m) => format!("{n} windows are open: {m} with unsaved work."),
        }
    }

    /// The detail as the box shows it: a line or two, split after its
    /// colon - one line is too long for the box in the pixel font.
    ///
    /// With sessions over SSH to end (login-followups-1): the windows on
    /// the first line, shorter, and those sessions on the second.
    pub fn detail_lines(&self) -> (String, Option<String>) {
        if let Some(others) = self.others_line() {
            return (self.windows_short(), Some(others));
        }
        let detail = self.detail();
        match detail.split_once(": ") {
            Some((first, rest)) => (format!("{first}:"), Some(String::from(rest))),
            None => (detail, None),
        }
    }

    /// The action's button's label.
    pub fn action(&self) -> &'static str {
        self.power.name()
    }

    /// What the screen reader says as it comes up.
    pub fn spoken(&self) -> String {
        match self.others_line() {
            Some(others) => format!("{} {} {others} Enter: {}. Escape: cancel.", self.title(), self.detail(), self.action().to_ascii_lowercase()),
            None => format!("{} {} Enter: {}. Escape: cancel.", self.title(), self.detail(), self.action().to_ascii_lowercase()),
        }
    }

    /// What the screen reader says of the focused button.
    pub fn focused_label(&self) -> &'static str {
        if self.yes {
            self.action()
        } else {
            "Cancel"
        }
    }

    /// Its parts, in the middle of `screen` (made smaller to fit a small
    /// one, never outside it).
    pub fn layout(&self, screen: Rect) -> Layout {
        let (width, height) = (QUESTION_WIDTH.min(screen.width), QUESTION_HEIGHT.min(screen.height));
        let panel = Rect::new(screen.x + ((screen.width - width) / 2) as i32, screen.y + ((screen.height - height) / 2) as i32, width, height);
        let button = BUTTON_WIDTH.min(width.saturating_sub(3 * MARGIN) / 2);
        let foot = panel.y + height.saturating_sub(MARGIN + BUTTON_HEIGHT) as i32;
        let right = panel.x + width.saturating_sub(MARGIN) as i32;
        let no = Rect::new(right - button as i32, foot, button, BUTTON_HEIGHT.min(height));
        let yes = Rect::new(no.x - (MARGIN / 2 + button) as i32, foot, button, BUTTON_HEIGHT.min(height));
        Layout { panel, yes, no }
    }

    /// A key, the question up.
    pub fn key(&mut self, key: Key) -> Answer<Power> {
        match key {
            Key::Open if self.yes => Answer::Chosen(self.power),
            Key::Open | Key::Leave => Answer::Closed,
            // Tab comes as Right (the display's): either moves.
            Key::Left | Key::Right | Key::Up | Key::Down => {
                self.yes = !self.yes;
                Answer::Moved
            }
            Key::Home if !self.yes => {
                self.yes = true;
                Answer::Moved
            }
            Key::End if self.yes => {
                self.yes = false;
                Answer::Moved
            }
            Key::Home | Key::End | Key::Letter(_) => Answer::Nothing,
        }
    }

    /// A press at (x, y), the question in the middle of `screen`: a
    /// button pressed, or - outside the question - cancelled.
    pub fn press(&self, x: i32, y: i32, screen: Rect) -> Answer<Power> {
        let layout = self.layout(screen);
        if layout.yes.contains(x, y) {
            Answer::Chosen(self.power)
        } else if layout.no.contains(x, y) || !layout.panel.contains(x, y) {
            Answer::Closed
        } else {
            Answer::Nothing
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESK: Rect = Rect { x: 0, y: 40, width: 1024, height: 728 };

    #[test]
    fn the_menu_opens_at_the_pointer_and_stays_on_the_desk() {
        let height = 4 * ROW + 2 * PAD;
        let menu = DeskMenu::open(300, 200, DESK, false);
        assert_eq!(menu.area(), Rect::new(300, 200, WIDTH, height));
        assert_eq!(menu.chosen(), None, "opened by the pointer: none chosen");
        // Near the right edge: its right edge at the pointer.
        assert_eq!(DeskMenu::open(1000, 200, DESK, false).area().x, 1000 - WIDTH as i32);
        // Near the foot: its foot at the pointer.
        assert_eq!(DeskMenu::open(300, 760, DESK, false).area().y, 760 - height as i32);
        // Both, in the corner.
        let corner = DeskMenu::open(1023, 767, DESK, false).area();
        assert_eq!((corner.x + corner.width as i32, corner.y + corner.height as i32), (1023, 767));
        // A point past the desk (a second monitor's pointer, a key's
        // place on a desk that shrank): still wholly on it.
        let past = DeskMenu::open(1400, 900, DESK, false).area();
        assert_eq!((past.x + past.width as i32, past.y + past.height as i32), (DESK.x + DESK.width as i32, DESK.y + DESK.height as i32));
        // Never above the panel, nor left of the screen.
        let top = DeskMenu::open(-50, 0, DESK, false).area();
        assert_eq!((top.x, top.y), (0, 40));
        // A desk smaller than the menu: its corner.
        let tiny = Rect::new(0, 20, 100, 60);
        assert_eq!((DeskMenu::open(50, 50, tiny, false).area().x, DeskMenu::open(50, 50, tiny, false).area().y), (0, 20));
        // Every row inside it, one under the other.
        let rows: alloc::vec::Vec<Rect> = menu.rows().map(|(_, r)| r).collect();
        assert_eq!(rows.len(), 4);
        assert!(rows.iter().all(|r| menu.area().contains(r.x, r.y) && menu.area().contains(r.x + r.width as i32 - 1, r.y + r.height as i32 - 1)));
        assert!(rows.windows(2).all(|w| w[1].y == w[0].y + ROW as i32));
    }

    #[test]
    fn a_press_chooses_a_row_or_closes_the_menu() {
        let menu = DeskMenu::open(300, 200, DESK, false);
        let row = |n: u32| (300 + 20, 200 + (PAD + n * ROW + ROW / 2) as i32);
        for (n, item) in DeskItem::ALL.into_iter().enumerate() {
            let (x, y) = row(n as u32);
            assert_eq!(menu.press(x, y), Answer::Chosen(item));
        }
        // Its edge: nothing. Outside: closed.
        assert_eq!(menu.press(301, 201), Answer::Nothing);
        assert_eq!(menu.press(299, 220), Answer::Closed);
        assert_eq!(menu.press(320, 200 + (4 * ROW + 2 * PAD) as i32), Answer::Closed);
        // Hovering chooses, once.
        let mut menu = menu;
        let (x, y) = row(2);
        assert_eq!(menu.hover(x, y), Answer::Moved);
        assert_eq!(menu.hover(x + 5, y), Answer::Nothing);
        assert_eq!(menu.chosen(), Some(DeskItem::Terminal));
        // Off the rows the choice stays.
        assert_eq!(menu.hover(10, 10), Answer::Nothing);
        assert_eq!(menu.chosen(), Some(DeskItem::Terminal));
    }

    #[test]
    fn the_keys_move_round_the_menu_and_choose() {
        let mut menu = DeskMenu::open(300, 200, DESK, true);
        assert_eq!(menu.chosen(), Some(DeskItem::Wallpaper), "opened by a key: the first chosen");
        assert_eq!(menu.key(Key::Up, false), Answer::Moved);
        assert_eq!(menu.chosen(), Some(DeskItem::Arrange), "round from the top");
        assert_eq!(menu.key(Key::Down, false), Answer::Moved);
        assert_eq!(menu.chosen(), Some(DeskItem::Wallpaper), "round from the foot");
        assert_eq!(menu.key(Key::End, false), Answer::Moved);
        assert_eq!(menu.key(Key::End, false), Answer::Nothing);
        assert_eq!(menu.key(Key::Home, false), Answer::Moved);
        // A letter: the next row starting so, case ignored.
        assert_eq!(menu.key(Key::Letter(b'o'), false), Answer::Moved);
        assert_eq!(menu.chosen(), Some(DeskItem::Terminal));
        assert_eq!(menu.key(Key::Letter(b'S'), false), Answer::Moved);
        assert_eq!(menu.chosen(), Some(DeskItem::Settings));
        assert_eq!(menu.key(Key::Letter(b'z'), false), Answer::Nothing);
        assert_eq!(menu.key(Key::Letter(b'a'), true), Answer::Moved);
        assert_eq!(menu.chosen(), Some(DeskItem::Arrange));
        assert_eq!(menu.key(Key::Open, false), Answer::Chosen(DeskItem::Arrange));
        assert_eq!(menu.key(Key::Left, false), Answer::Nothing);
        assert_eq!(menu.key(Key::Leave, false), Answer::Closed);
        // Opened by the pointer, none chosen: Enter does nothing, Down
        // chooses the first, Up the last.
        let mut menu = DeskMenu::open(300, 200, DESK, false);
        assert_eq!(menu.key(Key::Open, false), Answer::Nothing);
        assert_eq!(menu.key(Key::Down, false), Answer::Moved);
        assert_eq!(menu.chosen(), Some(DeskItem::Wallpaper));
        let mut menu = DeskMenu::open(300, 200, DESK, false);
        menu.key(Key::Up, false);
        assert_eq!(menu.chosen(), Some(DeskItem::Arrange));
    }

    #[test]
    fn the_items_say_what_they_do() {
        assert_eq!(DeskItem::Arrange.label(false), "Arrange icons by name");
        assert_eq!(DeskItem::Arrange.label(true), "Arrange icons as installed");
        assert_eq!(DeskItem::Wallpaper.program(), Some("settings"));
        assert_eq!(DeskItem::Terminal.program(), Some("terminal"));
        assert_eq!(DeskItem::Arrange.program(), None);
        // Every label is ASCII: the system's text draws it.
        for item in DeskItem::ALL {
            for by_name in [false, true] {
                // Whole in its row in either face (the row's text starts
                // 12 in and keeps 8 clear at the right).
                for face in [crate::look::Face::Bitmap, crate::look::Face::TrueType] {
                    let width = crate::look::Chrome::new(face).width(item.label(by_name));
                    assert!(item.label(by_name).is_ascii() && width <= WIDTH - 2 * PAD - 20, "{:?} {face:?}: {width}", item);
                }
            }
        }
        assert_eq!(read_order("name"), Some(true));
        assert_eq!(read_order(" installed\n"), Some(false));
        assert_eq!(read_order("by-name"), None);
        assert_eq!(order_setting(true), "desktop.icon-order=name");
        assert_eq!(read_order(order_setting(false).split_once('=').unwrap().1), Some(false));
    }

    #[test]
    fn the_question_says_what_is_lost_and_takes_enter_and_escape() {
        let mut ask = Confirm::new(Power::ShutDown, 3);
        assert_eq!(ask.title(), "Shut down the computer?");
        assert_eq!(ask.detail(), "3 windows are open: work not saved in them is lost.");
        assert_eq!(Confirm::new(Power::Restart, 1).detail(), "1 window is open: work not saved in it is lost.");
        assert_eq!(Confirm::new(Power::Restart, 0).detail(), "No windows are open.");
        assert_eq!(ask.detail_lines(), (String::from("3 windows are open:"), Some(String::from("work not saved in them is lost."))));
        assert_eq!(Confirm::new(Power::Restart, 0).detail_lines(), (String::from("No windows are open."), None));
        // Every line, the heading and the buttons whole in the box, in
        // either face, for any number of windows.
        let room = QUESTION_WIDTH - 2 * MARGIN;
        for face in [crate::look::Face::Bitmap, crate::look::Face::TrueType] {
            let mut chrome = crate::look::Chrome::new(face);
            for power in [Power::LogOff, Power::Restart, Power::ShutDown] {
                for (windows, unsaved) in [(0, 0), (1, 0), (1, 1), (2, 0), (2, 1), (16, 16), (999, 999)] {
                    for others in [None, Some(0), Some(1), Some(999), Some(u32::MAX)] {
                        let ask = Confirm::new(power, windows).with_unsaved(unsaved);
                        let ask = match others {
                            Some(n) => ask.with_others(n),
                            None => ask,
                        };
                        let (first, second) = ask.detail_lines();
                        for line in [ask.title(), first.as_str(), second.as_deref().unwrap_or("")] {
                            assert!(chrome.width(line) <= room, "{line:?} {face:?}");
                        }
                    }
                    let ask = Confirm::new(power, windows).with_unsaved(unsaved);
                    assert!(chrome.width(ask.action()) + 12 <= BUTTON_WIDTH, "{:?} {face:?}", ask.action());
                }
            }
        }
        assert_eq!(Confirm::new(Power::Restart, 0).title(), "Restart the computer?");
        // Log off (login-screen-1): how many hold unsaved work.
        let off = Confirm::new(Power::LogOff, 3).with_unsaved(2);
        assert_eq!((off.title(), off.detail().as_str()), ("Log off?", "3 windows are open: 2 with unsaved work."));
        assert_eq!(Confirm::new(Power::LogOff, 1).with_unsaved(1).detail(), "1 window is open: it has unsaved work.");
        assert_eq!(Confirm::new(Power::LogOff, 1).with_unsaved(5).unsaved, 1, "never more than are open");
        assert_eq!(off.action(), "Log off");
        // Sessions over SSH (login-followups-1): said on the second line,
        // the windows shortened on the first; none open says nothing.
        let down = Confirm::new(Power::ShutDown, 2).with_unsaved(1).with_others(2);
        assert_eq!(down.detail_lines(), (String::from("2 windows open, 1 unsaved."), Some(String::from("2 sessions over SSH end too."))));
        assert!(down.spoken().contains("2 sessions over SSH end too. Enter: shut down"), "{}", down.spoken());
        assert_eq!(Confirm::new(Power::Restart, 0).with_others(1).detail_lines(), (String::from("No windows are open."), Some(String::from("1 session over SSH ends too."))));
        assert_eq!(Confirm::new(Power::Restart, 3).with_others(0).detail_lines(), Confirm::new(Power::Restart, 3).detail_lines());
        assert_eq!(Confirm::new(Power::Restart, 1).with_others(u32::MAX).others_line().as_deref(), Some("Sessions over SSH end too."));
        assert_eq!(Confirm::new(Power::Restart, 1).others_line(), None, "not asked: nothing said");
        assert!(ask.spoken().contains("Enter: shut down") && ask.spoken().contains("Escape: cancel"));
        // The action has the focus: Enter does it.
        assert!(ask.yes_focused());
        assert_eq!(ask.key(Key::Open), Answer::Chosen(Power::ShutDown));
        // Tab (Right) to Cancel: Enter cancels.
        assert_eq!(ask.key(Key::Right), Answer::Moved);
        assert_eq!(ask.focused_label(), "Cancel");
        assert_eq!(ask.key(Key::Open), Answer::Closed);
        assert_eq!(ask.key(Key::Left), Answer::Moved);
        assert_eq!(ask.focused_label(), "Shut down");
        assert_eq!(ask.key(Key::Home), Answer::Nothing);
        assert_eq!(ask.key(Key::End), Answer::Moved);
        assert_eq!(ask.key(Key::End), Answer::Nothing);
        assert_eq!(ask.key(Key::Home), Answer::Moved);
        assert_eq!(ask.key(Key::Letter(b'y')), Answer::Nothing, "no letter answers it");
        // Escape always cancels.
        assert_eq!(ask.key(Key::Leave), Answer::Closed);
        ask.key(Key::Right);
        assert_eq!(ask.key(Key::Leave), Answer::Closed);
    }

    #[test]
    fn the_question_is_in_the_middle_and_its_buttons_answer_it() {
        let screen = Rect::new(0, 0, 1920, 1080);
        let ask = Confirm::new(Power::Restart, 2);
        let layout = ask.layout(screen);
        assert_eq!(layout.panel, Rect::new((1920 - QUESTION_WIDTH as i32) / 2, (1080 - QUESTION_HEIGHT as i32) / 2, QUESTION_WIDTH, QUESTION_HEIGHT));
        let inside = |r: Rect| layout.panel.contains(r.x, r.y) && layout.panel.contains(r.x + r.width as i32 - 1, r.y + r.height as i32 - 1);
        assert!(inside(layout.yes) && inside(layout.no));
        assert!(layout.yes.x + (layout.yes.width as i32) < layout.no.x, "the action left of Cancel, apart");
        let middle = |r: Rect| (r.x + r.width as i32 / 2, r.y + r.height as i32 / 2);
        let (x, y) = middle(layout.yes);
        assert_eq!(ask.press(x, y, screen), Answer::Chosen(Power::Restart));
        let (x, y) = middle(layout.no);
        assert_eq!(ask.press(x, y, screen), Answer::Closed);
        let (x, y) = middle(layout.panel);
        assert_eq!(ask.press(x, layout.panel.y + 10, screen), Answer::Nothing);
        assert_eq!(ask.press(5, 5, screen), Answer::Closed, "outside: cancelled");
        let _ = (x, y);
        // A small screen: made smaller, still inside it.
        let small = Rect::new(0, 0, 320, 120);
        let layout = ask.layout(small);
        assert!(layout.panel.width <= 320 && layout.panel.height <= 120 && layout.panel.x >= 0 && layout.panel.y >= 0);
        assert!(layout.no.x + layout.no.width as i32 <= 320 && layout.yes.x >= 0);
    }
}
