//! Popups (K233, k233-popup-1, docs/design/k233-popups.md): menus and
//! tool tips a window opens beside itself - where they go, which of
//! them the pointer and the keys reach, and when they end. The display
//! keeps them apart from the windows (`desktop::Desktop`): they are not
//! in the stack, the task bar or the window manager's copy, and nothing
//! of them outlives the display. Dialogs, the third kind a window may
//! open of its own, are ordinary windows with a parent
//! (`desktop::Window::parent`); only `centred` here is theirs.
//!
//! One chain of menus at most is open on the screen: a menu opens only
//! for a window that has the focus (its root), and the focus moving ends
//! the chain - so the chain and the tool tip, if any, are all one root's.

use crate::desktop::Id;
use alloc::vec::Vec;
use gfx::Rect;

/// The most menus one chain holds: a menu and seven submenus.
pub const DEPTH_MAX: usize = 8;

/// Why a popup ended (window event 28, POPUP_DONE): a press outside the
/// chain (or, for a tool tip, any press). Only a menu's is swallowed
/// (MaK 623): a tool tip's press goes on to what it was aimed at.
pub const OUTSIDE: u8 = 1;
/// Its parent changed: closed, moved, resized, put away, no longer
/// focused; the screens changed, a system screen came up.
pub const PARENT: u8 = 2;
/// Another popup took its place: a submenu opened from a menu below it,
/// a new tool tip.
pub const REPLACED: u8 = 3;

/// The biggest tool tip, in desktop pixels - 480x160 of its parent's
/// own at scale 1, scaled with it (k233-popup-1's review). A tool tip
/// takes no press (MaK 623): any bigger and a program could lay a fake
/// button over another window and have the click go through to it.
pub const TIP_MAX: (u32, u32) = (480, 160);

/// Whether a `kind` popup `width` x `height` (desktop pixels) may open
/// in `room` (k233-popup-1's review): a tool tip at most TIP_MAX, a
/// menu at most half the room's width and its height - neither able to
/// pass for a screen; both inside the room.
pub fn size_allowed(kind: Kind, width: u32, height: u32, room: Rect) -> Result<(), Refusal> {
    if width == 0 || height == 0 || width > room.width || height > room.height {
        return Err(Refusal::TooBig);
    }
    match kind {
        Kind::Tooltip if width > TIP_MAX.0 || height > TIP_MAX.1 => Err(Refusal::TipTooBig),
        Kind::Menu if width > room.width / 2 => Err(Refusal::MenuTooWide),
        _ => Ok(()),
    }
}

/// Who is told the buttons let go when a menu opens under a held press:
/// the window manager, or the window covering the screen, which hears
/// the pointer directly (k233-popup-1's review: else its button sticks).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Release {
    Manager,
    Fullscreen(Id),
}

/// What a window asks to open (window request 24's `kind`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Takes the keys and the pointer while open; ended by a press
    /// outside the chain.
    Menu,
    /// Takes nothing; ended by any press.
    Tooltip,
    /// An ordinary framed window kept above its parent.
    Dialog,
}

impl Kind {
    pub fn from_byte(byte: u8) -> Option<Kind> {
        match byte {
            1 => Some(Kind::Menu),
            2 => Some(Kind::Tooltip),
            3 => Some(Kind::Dialog),
            _ => None,
        }
    }

    pub fn byte(self) -> u8 {
        match self {
            Kind::Menu => 1,
            Kind::Tooltip => 2,
            Kind::Dialog => 3,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Menu => "menu",
            Kind::Tooltip => "tool tip",
            Kind::Dialog => "dialog",
        }
    }
}

/// Which side of its anchor a popup goes (request 24's `edge`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Edge {
    /// Below it, its left edge at the anchor's left; above if it does
    /// not fit below and does above.
    Below,
    /// Right of it, its top at the anchor's top (a submenu); left if it
    /// does not fit right and does left.
    Right,
}

impl Edge {
    pub fn from_byte(byte: u8) -> Option<Edge> {
        match byte {
            0 => Some(Edge::Below),
            1 => Some(Edge::Right),
            _ => None,
        }
    }

    pub fn byte(self) -> u8 {
        match self {
            Edge::Below => 0,
            Edge::Right => 1,
        }
    }
}

/// The anchor (in the desktop's pixels, its sides 0 or more) cut to the
/// parent's content: None if they do not touch - a popup always lies
/// against its own window, never anywhere on the screen.
pub fn anchor_in(anchor: Rect, content: Rect) -> Option<Rect> {
    let (left, top) = (i64::from(anchor.x).max(i64::from(content.x)), i64::from(anchor.y).max(i64::from(content.y)));
    let right = (i64::from(anchor.x) + i64::from(anchor.width)).min(i64::from(content.x) + i64::from(content.width));
    let bottom = (i64::from(anchor.y) + i64::from(anchor.height)).min(i64::from(content.y) + i64::from(content.height));
    (left <= right && top <= bottom).then(|| Rect::new(left as i32, top as i32, (right - left) as u32, (bottom - top) as u32))
}

/// Where a popup `width` x `height` goes beside `anchor` on `edge`,
/// inside `room` (the desk part of the anchor's monitor): flipped to the
/// other side if it fits there and not here, then slid the least that
/// puts it wholly inside. None if it is bigger than the room either way.
pub fn place(anchor: Rect, edge: Edge, width: u32, height: u32, room: Rect) -> Option<Rect> {
    if width == 0 || height == 0 || width > room.width || height > room.height {
        return None;
    }
    let (w, h) = (i64::from(width), i64::from(height));
    let (room_left, room_top) = (i64::from(room.x), i64::from(room.y));
    let (room_right, room_bottom) = (room_left + i64::from(room.width), room_top + i64::from(room.height));
    let (left, top) = (i64::from(anchor.x), i64::from(anchor.y));
    let (right, bottom) = (left + i64::from(anchor.width), top + i64::from(anchor.height));
    let (x, y) = match edge {
        Edge::Below => {
            let y = if bottom + h <= room_bottom || top - h < room_top { bottom } else { top - h };
            (left, y)
        }
        Edge::Right => {
            let x = if right + w <= room_right || left - w < room_left { right } else { left - w };
            (x, top)
        }
    };
    let x = x.clamp(room_left, room_right - w);
    let y = y.clamp(room_top, room_bottom - h);
    Some(Rect::new(x as i32, y as i32, width, height))
}

/// Where a dialog's frame (`width` x `height`) goes: its centre on its
/// parent's frame's, then moved inside `room` - to its top-left corner,
/// if bigger than the room.
pub fn centred(parent: Rect, width: u32, height: u32, room: Rect) -> (i32, i32) {
    let x = i64::from(parent.x) + (i64::from(parent.width) - i64::from(width)) / 2;
    let y = i64::from(parent.y) + (i64::from(parent.height) - i64::from(height)) / 2;
    let fit = |at: i64, size: u32, start: i32, room: u32| {
        let (start, end) = (i64::from(start), i64::from(start) + i64::from(room) - i64::from(size));
        if end < start { start } else { at.clamp(start, end) }
    };
    (fit(x, width, room.x, room.width) as i32, fit(y, height, room.y, room.height) as i32)
}

/// An open popup: its number (the display's, from the same numbers as
/// the windows'), what it is, whose, and where its content is on the
/// desktop.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Popup {
    pub id: Id,
    pub kind: Kind,
    pub parent: Id,
    pub rect: Rect,
}

/// Why a popup was not opened.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refusal {
    /// Its root does not have the focus.
    NotFocused,
    /// A menu's parent is a menu not open, or a tool tip; a dialog's is a
    /// popup.
    BadParent,
    /// DEPTH_MAX menus are open in the chain below it.
    TooDeep,
    /// Its anchor is outside its parent's content.
    Outside,
    /// Bigger than the room on its monitor.
    TooBig,
    /// A tool tip bigger than TIP_MAX.
    TipTooBig,
    /// A menu wider than half the room.
    MenuTooWide,
}

impl Refusal {
    pub fn describe(self) -> &'static str {
        match self {
            Refusal::NotFocused => "its window does not have the focus",
            Refusal::BadParent => "its parent cannot have one",
            Refusal::TooDeep => "too many menus open inside each other",
            Refusal::Outside => "its anchor is outside its window",
            Refusal::TooBig => "bigger than the screen",
            Refusal::TipTooBig => "a tool tip bigger than 480x160",
            Refusal::MenuTooWide => "a menu wider than half the screen",
        }
    }
}

/// Popups that ended, top first, and why - each to be told POPUP_DONE
/// and closed.
pub type Ended = Vec<(Id, u8)>;

/// What a report of the pointer comes to while popups are open.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Pointed {
    /// Popups it ended.
    pub ended: Ended,
    /// For this menu, at this point of its content (desktop pixels).
    pub to: Option<(Id, i32, i32)>,
    /// Nothing else hears it: not the window manager, not a window.
    pub taken: bool,
}

/// The screen's popups: one root's chain of menus, bottom first, and its
/// tool tip.
#[derive(Clone, Debug, Default)]
pub struct Popups {
    /// The window they all belong to, and its content and whether it
    /// covered the screen when the first opened: any change ends them.
    root: Option<(Id, Rect, bool)>,
    chain: Vec<Popup>,
    tip: Option<Popup>,
    /// The buttons held at the last report.
    buttons: u8,
    /// The press that ended the chain, or held when it ended, until its
    /// buttons are let go: nobody's.
    swallow: bool,
}

impl Popups {
    pub fn new() -> Popups {
        Popups::default()
    }

    pub fn is_empty(&self) -> bool {
        self.chain.is_empty() && self.tip.is_none()
    }

    pub fn get(&self, id: Id) -> Option<&Popup> {
        self.chain.iter().chain(self.tip.iter()).find(|popup| popup.id == id)
    }

    /// The window popups of `id` belong to: its root if it is a popup,
    /// else itself.
    pub fn root_of(&self, id: Id) -> Id {
        match (self.get(id), self.root) {
            (Some(_), Some((root, _, _))) => root,
            _ => id,
        }
    }

    pub fn root(&self) -> Option<Id> {
        self.root.map(|(root, _, _)| root)
    }

    /// Every popup, in the order they are drawn: the chain bottom first,
    /// then the tool tip.
    pub fn drawn(&self) -> impl Iterator<Item = &Popup> {
        self.chain.iter().chain(self.tip.iter())
    }

    /// The menu the keys go to while `focus` has the focus: the chain's
    /// top, if the chain is `focus`'s.
    pub fn keys_to(&self, focus: Option<Id>) -> Option<Id> {
        (focus.is_some() && focus == self.root()).then(|| self.chain.last().map(|popup| popup.id)).flatten()
    }

    /// Opens `popup` (a menu or a tool tip, placed by the caller) for
    /// `root`, which has the focus, its content `content` - `fullscreen`
    /// if it covers the screen. The popups it replaces, or of another
    /// root, end; true in the second place if the window manager is to
    /// be told the buttons let go (a menu opened while a press is held:
    /// the rest of the press is the chain's).
    pub fn open(&mut self, popup: Popup, root: Id, content: Rect, fullscreen: bool) -> Result<(Ended, Option<Release>), Refusal> {
        let mut ended = Ended::new();
        let same_root = self.root().is_some_and(|r| r == root);
        // Where in the chain it goes: on the root, or on a menu of it.
        let below = if popup.parent == root {
            Some(0)
        } else if same_root {
            self.chain.iter().position(|menu| menu.id == popup.parent).map(|at| at + 1)
        } else {
            None
        };
        let Some(below) = below else { return Err(Refusal::BadParent) };
        match popup.kind {
            Kind::Dialog => return Err(Refusal::BadParent),
            Kind::Menu if below >= DEPTH_MAX => return Err(Refusal::TooDeep),
            _ => {}
        }
        if !same_root {
            ended = self.end_all(PARENT);
        }
        let was_empty = self.chain.is_empty();
        match popup.kind {
            Kind::Menu => {
                self.truncate(below, REPLACED, &mut ended);
                self.chain.push(popup);
                // The chain's again, whatever was held: the press that
                // opened it may be dragged onto an item.
                self.swallow = false;
            }
            _ => {
                if let Some(old) = self.tip.take() {
                    ended.insert(0, (old.id, REPLACED));
                }
                self.tip = Some(popup);
            }
        }
        self.root = Some((root, content, fullscreen));
        let release = (popup.kind == Kind::Menu && was_empty && self.buttons != 0).then_some(if fullscreen { Release::Fullscreen(root) } else { Release::Manager });
        Ok((ended, release))
    }

    /// The chain cut to its first `keep` menus, those above told `why`;
    /// the tool tip too, if its parent went.
    fn truncate(&mut self, keep: usize, why: u8, ended: &mut Ended) {
        let had = !self.chain.is_empty();
        while self.chain.len() > keep {
            let menu = self.chain.pop().expect("longer than keep");
            ended.push((menu.id, why));
        }
        self.drop_orphan_tip(ended);
        self.after_change(had);
    }

    /// A tool tip whose parent is a menu no longer open ends with it.
    fn drop_orphan_tip(&mut self, ended: &mut Ended) {
        if let Some(tip) = self.tip {
            let parent_open = self.root() == Some(tip.parent) || self.chain.iter().any(|menu| menu.id == tip.parent);
            if !parent_open {
                self.tip = None;
                ended.insert(0, (tip.id, PARENT));
            }
        }
    }

    /// Bookkeeping after popups went: no root left with none; a press
    /// held over a chain that ended (`had` a chain before) stays
    /// nobody's until let go.
    fn after_change(&mut self, had: bool) {
        if had && self.chain.is_empty() && self.buttons != 0 {
            self.swallow = true;
        }
        if self.is_empty() {
            self.root = None;
        }
    }

    /// Every popup ends, for `why`: the tool tip first, then the chain
    /// top first.
    pub fn end_all(&mut self, why: u8) -> Ended {
        let mut ended = Ended::new();
        let had = !self.chain.is_empty();
        if let Some(tip) = self.tip.take() {
            ended.push((tip.id, why));
        }
        while let Some(menu) = self.chain.pop() {
            ended.push((menu.id, why));
        }
        self.after_change(had);
        ended
    }

    /// Window or popup `id` is gone (its program closed it, or ended):
    /// the popups that end with it - not itself.
    pub fn closed(&mut self, id: Id) -> Ended {
        if self.root() == Some(id) {
            return self.end_all(PARENT);
        }
        let mut ended = Ended::new();
        if let Some(at) = self.chain.iter().position(|menu| menu.id == id) {
            self.truncate(at + 1, PARENT, &mut ended);
            self.chain.pop();
            self.drop_orphan_tip(&mut ended);
            self.after_change(true);
        } else if self.tip.is_some_and(|tip| tip.id == id) {
            self.tip = None;
            self.after_change(false);
        }
        ended
    }

    /// Looked at after anything that may change the root: it has the
    /// focus still (`focus`), its content is where and as big as it was
    /// (`content`: None if it is gone, put away or on another desk), and
    /// it covers the screen as it did - else every popup ends.
    pub fn check(&mut self, focus: Option<Id>, content: Option<Rect>, fullscreen: bool) -> Ended {
        match self.root {
            Some((root, was, full)) if focus != Some(root) || content != Some(was) || fullscreen != full => self.end_all(PARENT),
            _ => Ended::new(),
        }
    }

    /// The pointer at (x, y) on the desktop with `buttons` held: a press
    /// ends the tool tip; over a menu of the chain, that menu's; outside
    /// it, nobody's - and a press there ends the chain. `taken` false:
    /// the report goes on as if no popup were open.
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> Pointed {
        let pressed = buttons & !self.buttons;
        self.buttons = buttons;
        let mut pointed = Pointed::default();
        if self.swallow {
            if buttons == 0 {
                self.swallow = false;
            }
            pointed.taken = true;
            return pointed;
        }
        if pressed != 0 {
            if let Some(tip) = self.tip.take() {
                pointed.ended.push((tip.id, OUTSIDE));
                self.after_change(false);
            }
        }
        if self.chain.is_empty() {
            return pointed;
        }
        pointed.taken = true;
        match self.chain.iter().rev().find(|menu| menu.rect.contains(x, y)) {
            Some(menu) => pointed.to = Some((menu.id, x - menu.rect.x, y - menu.rect.y)),
            None if pressed != 0 => pointed.ended.extend(self.end_all(OUTSIDE)),
            None => {}
        }
        pointed
    }

    /// Whether the wheel at (x, y) is over a menu of the chain: that
    /// menu's, at that point of its content.
    pub fn menu_at(&self, x: i32, y: i32) -> Option<(Id, i32, i32)> {
        self.chain.iter().rev().find(|menu| menu.rect.contains(x, y)).map(|menu| (menu.id, x - menu.rect.x, y - menu.rect.y))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: Rect = Rect::new(0, 30, 1024, 738);

    fn menu(id: Id, parent: Id, rect: Rect) -> Popup {
        Popup { id, kind: Kind::Menu, parent, rect }
    }

    fn tip(id: Id, parent: Id) -> Popup {
        Popup { id, kind: Kind::Tooltip, parent, rect: Rect::new(10, 300, 50, 20) }
    }

    const CONTENT: Rect = Rect::new(201, 173, 424, 240);

    fn opened(popups: &mut Popups, popup: Popup) -> Ended {
        popups.open(popup, 2, CONTENT, false).expect("opens").0
    }

    #[test]
    fn a_popup_goes_below_its_anchor_or_above_it_and_slides_inside() {
        let anchor = Rect::new(221, 183, 100, 20);
        assert_eq!(place(anchor, Edge::Below, 120, 80, ROOM), Some(Rect::new(221, 203, 120, 80)));
        // Near the bottom: above, its bottom at the anchor's top.
        let low = Rect::new(221, 700, 100, 20);
        assert_eq!(place(low, Edge::Below, 120, 80, ROOM), Some(Rect::new(221, 620, 120, 80)));
        // Fits neither way: below, slid up inside.
        let tall = 400;
        assert_eq!(place(Rect::new(221, 400, 100, 20), Edge::Below, 120, tall, ROOM), Some(Rect::new(221, 368, 120, tall)));
        // Off the right edge: slid left.
        assert_eq!(place(Rect::new(980, 100, 10, 10), Edge::Below, 120, 80, ROOM), Some(Rect::new(904, 110, 120, 80)));
        // Off the left: slid right; above the room's top: slid down.
        assert_eq!(place(Rect::new(-50, 10, 10, 0), Edge::Below, 120, 80, ROOM), Some(Rect::new(0, 30, 120, 80)));
        // Exactly fitting below is below.
        assert_eq!(place(Rect::new(0, 668, 10, 20), Edge::Below, 10, 80, ROOM), Some(Rect::new(0, 688, 10, 80)));
        // Not below, exactly fitting above: above, at the room's top.
        assert_eq!(place(Rect::new(0, 110, 10, 700), Edge::Below, 10, 80, ROOM), Some(Rect::new(0, 30, 10, 80)));
        // Likewise left of a submenu's item, at the room's left edge.
        assert_eq!(place(Rect::new(100, 100, 900, 10), Edge::Right, 100, 10, ROOM), Some(Rect::new(0, 100, 100, 10)));
    }

    #[test]
    fn a_submenu_goes_right_or_flips_left() {
        let item = Rect::new(221, 223, 120, 20);
        assert_eq!(place(item, Edge::Right, 100, 60, ROOM), Some(Rect::new(341, 223, 100, 60)));
        let at_edge = Rect::new(850, 223, 120, 20);
        assert_eq!(place(at_edge, Edge::Right, 100, 60, ROOM), Some(Rect::new(750, 223, 100, 60)));
        // Neither side: right, slid in.
        let wide = Rect::new(100, 223, 824, 20);
        assert_eq!(place(wide, Edge::Right, 200, 60, ROOM), Some(Rect::new(824, 223, 200, 60)));
        // Low: slid up.
        assert_eq!(place(Rect::new(10, 760, 10, 10), Edge::Right, 50, 60, ROOM), Some(Rect::new(20, 708, 50, 60)));
    }

    #[test]
    fn a_popup_bigger_than_the_room_is_refused() {
        let anchor = Rect::new(0, 100, 10, 10);
        assert_eq!(place(anchor, Edge::Below, 1025, 10, ROOM), None);
        assert_eq!(place(anchor, Edge::Below, 10, 739, ROOM), None);
        assert_eq!(place(anchor, Edge::Below, 0, 10, ROOM), None);
        assert!(place(anchor, Edge::Below, 1024, 738, ROOM).is_some());
    }

    #[test]
    fn the_anchor_is_cut_to_its_window() {
        assert_eq!(anchor_in(Rect::new(10, 10, 100, 20), Rect::new(0, 0, 50, 50)), Some(Rect::new(10, 10, 40, 20)));
        // A point on the edge touches; one past it does not.
        assert_eq!(anchor_in(Rect::new(50, 50, 0, 0), Rect::new(0, 0, 50, 50)), Some(Rect::new(50, 50, 0, 0)));
        assert_eq!(anchor_in(Rect::new(51, 10, 0, 0), Rect::new(0, 0, 50, 50)), None);
        assert_eq!(anchor_in(Rect::new(-100, -100, 10, 10), Rect::new(0, 0, 50, 50)), None);
        assert_eq!(anchor_in(Rect::new(i32::MAX, 0, u32::MAX, 1), Rect::new(0, 0, 50, 50)), None);
    }

    #[test]
    fn a_dialog_is_centred_on_its_parent_and_kept_inside() {
        let parent = Rect::new(200, 150, 426, 264);
        assert_eq!(centred(parent, 202, 124, ROOM), (312, 220));
        // Its parent near the right edge: moved in.
        assert_eq!(centred(Rect::new(900, 150, 100, 100), 300, 124, ROOM), (724, 138));
        // Bigger than its parent, above the panel: moved down.
        assert_eq!(centred(Rect::new(400, 30, 100, 40), 300, 300, ROOM), (300, 30));
        // Bigger than the room: its corner.
        assert_eq!(centred(parent, 2000, 2000, ROOM), (0, 30));
    }

    #[test]
    fn menus_form_one_chain_and_a_sibling_replaces_a_submenu() {
        let mut popups = Popups::new();
        assert!(opened(&mut popups, menu(10, 2, Rect::new(221, 203, 120, 80))).is_empty());
        assert!(opened(&mut popups, menu(11, 10, Rect::new(341, 223, 100, 60))).is_empty());
        assert_eq!(popups.keys_to(Some(2)), Some(11));
        assert_eq!(popups.keys_to(Some(3)), None);
        assert_eq!(popups.root_of(11), 2);
        assert_eq!(popups.root_of(5), 5);
        // Another submenu of 10: 11 goes.
        assert_eq!(opened(&mut popups, menu(12, 10, Rect::new(341, 243, 100, 60))), vec![(11, REPLACED)]);
        // A new menu on the root: the whole chain goes, top first.
        assert_eq!(opened(&mut popups, menu(13, 2, Rect::new(221, 203, 120, 80))), vec![(12, REPLACED), (10, REPLACED)]);
        assert_eq!(popups.drawn().map(|p| p.id).collect::<Vec<_>>(), vec![13]);
    }

    #[test]
    fn a_menu_on_what_is_not_open_or_too_deep_is_refused() {
        let mut popups = Popups::new();
        let rect = Rect::new(0, 100, 10, 10);
        assert_eq!(popups.open(menu(10, 9, rect), 2, CONTENT, false), Err(Refusal::BadParent));
        opened(&mut popups, menu(10, 2, rect));
        for n in 1..DEPTH_MAX as Id {
            opened(&mut popups, menu(10 + n, 9 + n, rect));
        }
        assert_eq!(popups.open(menu(30, 10 + DEPTH_MAX as Id - 1, rect), 2, CONTENT, false), Err(Refusal::TooDeep));
        // A tool tip may still go on the top menu.
        assert!(popups.open(tip(31, 10 + DEPTH_MAX as Id - 1), 2, CONTENT, false).is_ok());
        assert_eq!(popups.open(Popup { kind: Kind::Dialog, ..menu(32, 2, rect) }, 2, CONTENT, false), Err(Refusal::BadParent));
        // A tool tip is no parent.
        assert_eq!(popups.open(menu(33, 31, rect), 2, CONTENT, false), Err(Refusal::BadParent));
    }

    #[test]
    fn another_roots_popup_ends_the_old_ones() {
        let mut popups = Popups::new();
        opened(&mut popups, menu(10, 2, Rect::new(0, 100, 10, 10)));
        opened(&mut popups, tip(11, 2));
        let (ended, _) = popups.open(menu(20, 3, Rect::new(0, 100, 10, 10)), 3, CONTENT, false).unwrap();
        assert_eq!(ended, vec![(11, PARENT), (10, PARENT)]);
        assert_eq!(popups.root(), Some(3));
        // A menu of root 2 now is not on an open menu.
        assert_eq!(popups.open(menu(21, 20, Rect::new(0, 0, 1, 1)), 2, CONTENT, false), Err(Refusal::BadParent));
    }

    #[test]
    fn one_tool_tip_and_any_press_ends_it() {
        let mut popups = Popups::new();
        opened(&mut popups, tip(10, 2));
        assert_eq!(opened(&mut popups, tip(11, 2)), vec![(10, REPLACED)]);
        // It takes no pointer.
        let moved = popups.pointer(20, 310, 0);
        assert_eq!(moved, Pointed::default());
        let pressed = popups.pointer(20, 310, 1);
        assert_eq!(pressed, Pointed { ended: vec![(11, OUTSIDE)], to: None, taken: false });
        assert!(popups.is_empty() && popups.root().is_none());
        // No chain: the release goes on, not swallowed.
        assert!(!popups.pointer(20, 310, 0).taken);
    }

    /// MaK 623: only a menu swallows the press that ends it. A tool tip
    /// never does - it ends, and the press (and its release) go on to
    /// what they were aimed at, even on the tool tip's own place.
    #[test]
    fn a_tool_tip_never_swallows_the_press_that_ends_it() {
        let mut popups = Popups::new();
        opened(&mut popups, tip(10, 2));
        // On the tool tip itself, and elsewhere: the same.
        for (x, y) in [(20, 310), (700, 600)] {
            let pressed = popups.pointer(x, y, 1);
            assert!(!pressed.taken && pressed.to.is_none(), "a tool tip's press goes on");
            assert!(!popups.pointer(x, y + 1, 1).taken, "its moves go on");
            assert!(!popups.pointer(x, y + 1, 0).taken, "its release goes on");
            opened(&mut popups, tip(11, 2));
        }
        // With a menu open, a press outside it is the menu's to swallow -
        // the tool tip ending with it changes nothing.
        opened(&mut popups, menu(12, 2, Rect::new(221, 203, 120, 80)));
        assert!(popups.pointer(20, 310, 1).taken);
        assert!(popups.pointer(20, 310, 0).taken);
        assert!(popups.is_empty());
    }

    #[test]
    fn a_press_outside_ends_the_chain_and_nobody_hears_it() {
        let mut popups = Popups::new();
        opened(&mut popups, tip(9, 2));
        opened(&mut popups, menu(10, 2, Rect::new(221, 203, 120, 80)));
        opened(&mut popups, menu(11, 10, Rect::new(341, 223, 100, 60)));
        // Over the submenu: its, in its content.
        assert_eq!(popups.pointer(350, 230, 0), Pointed { ended: vec![], to: Some((11, 9, 7)), taken: true });
        // Outside, a move: nobody's, nothing ends.
        assert_eq!(popups.pointer(700, 600, 0), Pointed { ended: vec![], to: None, taken: true });
        let pressed = popups.pointer(700, 600, 1);
        assert_eq!(pressed.ended, vec![(9, OUTSIDE), (11, OUTSIDE), (10, OUTSIDE)]);
        assert!(pressed.taken && pressed.to.is_none());
        // Its moves and release are nobody's too; then all goes on.
        assert!(popups.pointer(710, 600, 1).taken);
        assert!(popups.pointer(710, 600, 0).taken);
        assert!(!popups.pointer(710, 600, 1).taken);
    }

    #[test]
    fn a_press_held_into_a_menu_is_the_chains_and_its_release_picks() {
        let mut popups = Popups::new();
        // Pressed on the parent (heard by the manager, before any popup).
        assert!(!popups.pointer(230, 190, 1).taken);
        let (_, release) = popups.open(menu(10, 2, Rect::new(221, 203, 120, 80)), 2, CONTENT, false).unwrap();
        assert_eq!(release, Some(Release::Manager), "the manager is told the buttons let go");
        // Dragged into the menu and let go over an item.
        assert_eq!(popups.pointer(241, 223, 1).to, Some((10, 20, 20)));
        assert_eq!(popups.pointer(241, 223, 0), Pointed { ended: vec![], to: Some((10, 20, 20)), taken: true });
        // A second menu with nothing held: nothing to tell.
        let (_, release) = popups.open(menu(11, 10, Rect::new(0, 100, 10, 10)), 2, CONTENT, false).unwrap();
        assert!(release.is_none());
        // Over a window covering the screen, which hears the pointer
        // itself: it is told, not the manager.
        let mut popups = Popups::new();
        assert!(!popups.pointer(230, 190, 1).taken);
        let (_, release) = popups.open(menu(20, 2, Rect::new(221, 203, 120, 80)), 2, CONTENT, true).unwrap();
        assert_eq!(release, Some(Release::Fullscreen(2)));
    }

    #[test]
    fn a_tool_tip_or_menu_cannot_pass_for_a_screen() {
        let room = Rect::new(0, 30, 1024, 738);
        assert_eq!(size_allowed(Kind::Tooltip, 480, 160, room), Ok(()));
        assert_eq!(size_allowed(Kind::Tooltip, 481, 160, room), Err(Refusal::TipTooBig));
        assert_eq!(size_allowed(Kind::Tooltip, 480, 161, room), Err(Refusal::TipTooBig));
        assert_eq!(size_allowed(Kind::Menu, 512, 738, room), Ok(()));
        assert_eq!(size_allowed(Kind::Menu, 513, 100, room), Err(Refusal::MenuTooWide));
        assert_eq!(size_allowed(Kind::Menu, 100, 739, room), Err(Refusal::TooBig));
        assert_eq!(size_allowed(Kind::Menu, 0, 10, room), Err(Refusal::TooBig));
        // A small room: the tool tip still inside it.
        assert_eq!(size_allowed(Kind::Tooltip, 300, 100, Rect::new(0, 0, 200, 600)), Err(Refusal::TooBig));
    }

    #[test]
    fn a_chain_closed_by_its_program_under_a_held_press_swallows_the_rest() {
        let mut popups = Popups::new();
        opened(&mut popups, menu(10, 2, Rect::new(221, 203, 120, 80)));
        assert_eq!(popups.pointer(241, 223, 1).to, Some((10, 20, 20)));
        assert!(popups.closed(10).is_empty());
        // The release over what was the menu goes to nobody.
        assert!(popups.pointer(241, 223, 0).taken);
        assert!(!popups.pointer(241, 223, 1).taken);
    }

    #[test]
    fn a_menu_opened_under_the_press_that_replaced_its_chain_takes_the_press() {
        let mut popups = Popups::new();
        opened(&mut popups, menu(10, 2, Rect::new(221, 203, 120, 80)));
        // Pressed on the menu; its program opens another menu on the
        // root in its place (a menu bar's next menu) under the press.
        assert_eq!(popups.pointer(241, 223, 1).to, Some((10, 20, 20)));
        let (ended, release) = popups.open(menu(11, 2, Rect::new(400, 203, 120, 80)), 2, CONTENT, false).unwrap();
        assert_eq!(ended, vec![(10, REPLACED)]);
        assert!(release.is_none(), "the manager never heard this press");
        // The press dragged onto the new menu is its.
        assert_eq!(popups.pointer(410, 223, 1).to, Some((11, 10, 20)));
        assert_eq!(popups.pointer(410, 223, 0).to, Some((11, 10, 20)));
    }

    #[test]
    fn popups_end_with_their_parent() {
        let mut popups = Popups::new();
        opened(&mut popups, menu(10, 2, Rect::new(0, 100, 10, 10)));
        opened(&mut popups, menu(11, 10, Rect::new(0, 100, 10, 10)));
        opened(&mut popups, menu(12, 11, Rect::new(0, 100, 10, 10)));
        opened(&mut popups, tip(13, 11));
        // The middle menu closed by its program: those above, and the tip
        // on it, end; the menu below stays.
        assert_eq!(popups.closed(11), vec![(13, PARENT), (12, PARENT)]);
        assert_eq!(popups.drawn().map(|p| p.id).collect::<Vec<_>>(), vec![10]);
        // A tool tip closed by its program: nothing else.
        opened(&mut popups, tip(14, 2));
        assert!(popups.closed(14).is_empty());
        // The root: everything.
        opened(&mut popups, tip(15, 10));
        assert_eq!(popups.closed(2), vec![(15, PARENT), (10, PARENT)]);
        assert!(popups.is_empty() && popups.root().is_none());
        // A window with no popups closing ends none.
        assert!(popups.closed(7).is_empty());
    }

    #[test]
    fn any_change_of_the_root_ends_them() {
        let fresh = || {
            let mut popups = Popups::new();
            opened(&mut popups, menu(10, 2, Rect::new(0, 100, 10, 10)));
            popups
        };
        assert!(fresh().check(Some(2), Some(CONTENT), false).is_empty());
        assert_eq!(fresh().check(Some(3), Some(CONTENT), false), vec![(10, PARENT)], "the focus moved");
        assert_eq!(fresh().check(Some(2), Some(CONTENT.offset(1, 0)), false), vec![(10, PARENT)], "moved");
        assert_eq!(fresh().check(Some(2), Some(Rect::new(201, 173, 400, 240)), false), vec![(10, PARENT)], "resized");
        assert_eq!(fresh().check(Some(2), None, false), vec![(10, PARENT)], "put away");
        assert_eq!(fresh().check(Some(2), Some(CONTENT), true), vec![(10, PARENT)], "full screen");
        assert!(Popups::new().check(None, None, false).is_empty());
    }

    #[test]
    fn the_wheel_finds_the_top_menu_under_it() {
        let mut popups = Popups::new();
        opened(&mut popups, menu(10, 2, Rect::new(0, 100, 100, 100)));
        opened(&mut popups, menu(11, 10, Rect::new(50, 150, 100, 100)));
        assert_eq!(popups.menu_at(60, 160), Some((11, 10, 10)));
        assert_eq!(popups.menu_at(10, 110), Some((10, 10, 10)));
        assert_eq!(popups.menu_at(500, 500), None);
    }

    #[test]
    fn kinds_and_edges_read_back() {
        for kind in [Kind::Menu, Kind::Tooltip, Kind::Dialog] {
            assert_eq!(Kind::from_byte(kind.byte()), Some(kind));
        }
        assert_eq!(Kind::from_byte(0), None);
        assert_eq!(Kind::from_byte(4), None);
        for edge in [Edge::Below, Edge::Right] {
            assert_eq!(Edge::from_byte(edge.byte()), Some(edge));
        }
        assert_eq!(Edge::from_byte(2), None);
    }
}
