//! A colour picker (widgets-1, group 7): the accent palette Settings
//! offers (`accent::PALETTE`, look-1) as a row of swatches, and under it
//! the colour as `#rrggbb` to type any other, beside a patch of it. Keys:
//! Left and Right (Up and Down) choose the swatch before or after, Home
//! and End the first and last; `#` or a hex digit starts typing, in
//! place of the colour shown (a press on the field starts editing at the
//! cursor) - then Left, Right, Home and End move in it, Backspace and
//! Delete edit, and Enter takes what was typed; so does the focus
//! leaving (`commit`). What is not a colour is dropped, the colour shown
//! again; Up and Down (a swatch) and the program's `set_colour` drop
//! what was typed too. A press on a swatch chooses it. In a rect smaller
//! than `size`, a swatch or the field that does not fit is neither drawn
//! nor pressed.

use alloc::string::String;

use gfx::{Format, Rect, Surface};

use super::{inset, ControlOutcome, FieldOutcome, TextField, CELL_WIDTH};
use crate::accent::{self, PALETTE};
use crate::desktop::LEFT;
use crate::glyphs::Glyphs;
use crate::text::Key;
use crate::toolkit::{text_height, Theme};

/// The room between swatches, and round each for its ring.
const GAP: u32 = 8;
const RING: u32 = 3;

/// A colour picker.
pub struct ColourPicker {
    pub rect: Rect,
    /// 0xRRGGBB.
    colour: u32,
    field: TextField,
    /// The field's text is not yet the colour's.
    typed: bool,
    buttons: u8,
}

impl ColourPicker {
    /// A swatch's side.
    fn side() -> u32 {
        text_height() + 10
    }

    /// The size it wants: the swatches in a row, the field under them.
    pub fn size() -> (u32, u32) {
        let side = ColourPicker::side();
        (2 * RING + PALETTE.len() as u32 * side + (PALETTE.len() as u32 - 1) * GAP, 2 * RING + side + GAP + side)
    }

    /// A picker at `rect` showing `rgb` (0xRRGGBB; higher bits dropped).
    pub fn new(rect: Rect, rgb: u32) -> ColourPicker {
        let mut picker = ColourPicker { rect, colour: 0, field: TextField::new(Rect::default(), 7), typed: false, buttons: 0 };
        picker.set_rect(rect);
        picker.show(rgb & 0xFF_FFFF);
        picker
    }

    /// Moved or resized (libtaajui's layout): the field's text, cursor
    /// and selection stay.
    pub fn set_rect(&mut self, rect: Rect) {
        self.rect = rect;
        let side = ColourPicker::side();
        // Eight cells: `#rrggbb` and the cursor after it, so that the `#`
        // stays in sight.
        self.field.rect = Rect::new(rect.x + RING as i32, rect.y + (2 * RING + side + GAP) as i32, 8 * CELL_WIDTH + 10, side);
    }

    /// The colour, 0xRRGGBB.
    pub fn colour(&self) -> u32 {
        self.colour
    }

    /// What the field shows now (typed, perhaps not yet taken).
    pub fn field_text(&self) -> String {
        self.field.text()
    }

    fn show(&mut self, rgb: u32) {
        self.colour = rgb;
        let text = accent::value(rgb);
        self.field.set_text(core::str::from_utf8(&text).unwrap_or(""));
        self.typed = false;
    }

    /// Sets the colour as the program asks: no outcome; what was typed
    /// is dropped.
    pub fn set_colour(&mut self, rgb: u32) {
        self.show(rgb & 0xFF_FFFF);
    }

    fn change(&mut self, rgb: u32) -> ControlOutcome {
        let (was, typed) = (self.colour, self.typed);
        self.show(rgb);
        if self.colour != was {
            ControlOutcome::Changed
        } else if typed {
            ControlOutcome::Redraw
        } else {
            ControlOutcome::Nothing
        }
    }

    /// What was typed taken: `#rrggbb` (the `#` may be left out) as it
    /// is; anything else dropped, the colour shown again. `Changed` if
    /// the colour changed.
    pub fn commit(&mut self) -> ControlOutcome {
        if !self.typed {
            return ControlOutcome::Nothing;
        }
        let text = self.field.text();
        let hex = text.strip_prefix('#').unwrap_or(&text);
        let rgb = match hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            true => u32::from_str_radix(hex, 16).unwrap_or(self.colour),
            false => self.colour,
        };
        self.change(rgb)
    }

    /// The palette's swatch the colour is, if it is one.
    pub fn swatch(&self) -> Option<usize> {
        PALETTE.iter().position(|&(_, rgb)| rgb == self.colour)
    }

    /// Swatch `index`'s place.
    pub fn swatch_rect(&self, index: usize) -> Rect {
        let side = ColourPicker::side();
        Rect::new(self.rect.x + (RING + index as u32 * (side + GAP)) as i32, self.rect.y + RING as i32, side, side)
    }

    /// The patch showing the colour, right of the field.
    fn patch_rect(&self) -> Rect {
        let f = self.field.rect;
        Rect::new(f.x + (f.width + GAP) as i32, f.y, 2 * ColourPicker::side(), f.height)
    }

    /// The swatch `by` on from the one chosen (from outside the palette:
    /// the first forward, the last back), not past the ends.
    fn step(&mut self, by: isize) -> ControlOutcome {
        let last = PALETTE.len() as isize - 1;
        let to = match self.swatch() {
            Some(at) => (at as isize + by).clamp(0, last),
            None if by > 0 => 0,
            None => last,
        };
        self.change(PALETTE[to as usize].1)
    }

    /// A key, to the picker with the focus.
    pub fn key(&mut self, key: Key, shift: bool) -> ControlOutcome {
        match key {
            Key::Enter => self.commit(),
            Key::Up => self.step(-1),
            Key::Down => self.step(1),
            Key::Left if !self.typed => self.step(-1),
            Key::Right if !self.typed => self.step(1),
            Key::Home if !self.typed => self.change(PALETTE[0].1),
            Key::End if !self.typed => self.change(PALETTE[PALETTE.len() - 1].1),
            // Only what makes a colour.
            Key::Char(c) if !(c == '#' || c.is_ascii_hexdigit()) => ControlOutcome::Nothing,
            key => {
                // The first key typed replaces the colour shown (the
                // field is full: a character added to it would be lost).
                if !self.typed && matches!(key, Key::Char(_)) {
                    let _ = self.field.key(Key::Control(b'a'), false);
                }
                self.edit(key, shift)
            }
        }
    }

    /// A key to the field: typing, or moving in what is typed.
    fn edit(&mut self, key: Key, shift: bool) -> ControlOutcome {
        match self.field.key(key, shift) {
            FieldOutcome::Changed => {
                self.typed = true;
                ControlOutcome::Redraw
            }
            FieldOutcome::Moved => ControlOutcome::Redraw,
            _ => ControlOutcome::Nothing,
        }
    }

    /// Whether `part` lies wholly in its rect: in one smaller than `size`
    /// what does not is neither drawn nor pressed.
    fn fits(&self, part: Rect) -> bool {
        self.rect.clip(&part) == part
    }

    /// Swatch `index` with room for its ring, if it fits.
    fn ringed(&self, index: usize) -> Option<Rect> {
        let r = self.swatch_rect(index);
        let ring = Rect::new(r.x - RING as i32, r.y - RING as i32, r.width + 2 * RING, r.height + 2 * RING);
        self.fits(ring).then_some(ring)
    }

    /// The pointer: a press on a swatch chooses it; on the field places
    /// the cursor and starts editing (the arrows then move in it).
    pub fn pointer(&mut self, x: i32, y: i32, buttons: u8) -> ControlOutcome {
        let pressed = buttons & LEFT != 0 && self.buttons & LEFT == 0;
        self.buttons = buttons;
        // A form tells every control of every press: only its own count.
        if !pressed || !self.rect.contains(x, y) {
            return ControlOutcome::Nothing;
        }
        if let Some(index) = (0..PALETTE.len()).find(|&i| self.ringed(i).is_some() && self.swatch_rect(i).contains(x, y)) {
            return match self.change(PALETTE[index].1) {
                ControlOutcome::Nothing => ControlOutcome::Redraw,
                outcome => outcome,
            };
        }
        if self.fits(self.field.rect) && self.field.rect.contains(x, y) {
            self.field.click(x);
            self.typed = true;
            return ControlOutcome::Redraw;
        }
        ControlOutcome::Nothing
    }

    /// The swatches in their edges, the chosen one ringed in the accent's
    /// focus shade; the field as a text field is (its edge the accent's
    /// with the focus); the patch of the colour.
    pub fn draw(&self, surface: &mut Surface, theme: &Theme, focused: bool, glyphs: &mut Option<Glyphs>, format: &Format) {
        surface.fill(self.rect, theme.panel);
        let pixel = |rgb: u32| format.pixel((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
        let chosen = self.swatch();
        for (index, &(_, rgb)) in PALETTE.iter().enumerate() {
            let Some(ring) = self.ringed(index) else { continue };
            let r = self.swatch_rect(index);
            if chosen == Some(index) {
                surface.fill(ring, theme.focus);
                surface.fill(inset(ring, 2), theme.panel);
            }
            surface.fill(r, theme.button_edge);
            surface.fill(inset(r, 1), pixel(rgb));
        }
        if self.fits(self.field.rect) {
            self.field.draw(surface, theme, focused, glyphs, format);
        }
        let patch = self.patch_rect().clip(&self.rect);
        surface.fill(patch, theme.button_edge);
        surface.fill(inset(patch, 1), pixel(self.colour));
    }

    /// What the screen reader says: "#2b6cb0, blue, colour picker" - the
    /// palette's name if it is one.
    pub fn spoken(&self) -> String {
        if self.typed {
            // What is being typed, not the colour it will replace.
            return alloc::format!("{}, editing, colour picker", self.field.text());
        }
        let text = accent::value(self.colour);
        let hex = core::str::from_utf8(&text).unwrap_or("");
        match accent::name(self.colour) {
            Some(name) => alloc::format!("{hex}, {name}, colour picker"),
            None => alloc::format!("{hex}, colour picker"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toolkit::Role;

    fn picker(rgb: u32) -> ColourPicker {
        let (width, height) = ColourPicker::size();
        ColourPicker::new(Rect::new(0, 0, width, height), rgb)
    }

    #[test]
    fn the_arrows_choose_swatches_and_hex_is_typed() {
        let mut p = picker(0x12_3456);
        assert_eq!(p.swatch(), None);
        assert_eq!(p.spoken(), "#123456, colour picker");
        assert_eq!(p.key(Key::Right, false), ControlOutcome::Changed);
        assert_eq!(p.colour(), accent::DEFAULT, "from outside the palette: the first");
        assert_eq!(p.spoken(), "#e8a838, amber, colour picker");
        assert_eq!(p.key(Key::Left, false), ControlOutcome::Nothing, "the first");
        assert_eq!(p.key(Key::Down, false), ControlOutcome::Changed);
        assert_eq!(p.swatch(), Some(1));
        assert_eq!(p.key(Key::End, false), ControlOutcome::Changed);
        assert_eq!(p.key(Key::Right, false), ControlOutcome::Nothing, "the last");
        assert_eq!(p.key(Key::Home, false), ControlOutcome::Changed);
        assert_eq!(p.swatch(), Some(0));
        p.set_colour(0xFF_000000 | 0xABCDEF);
        assert_eq!(p.colour(), 0xABCDEF, "higher bits dropped");
        assert_eq!(p.key(Key::Up, false), ControlOutcome::Changed);
        assert_eq!(p.swatch(), Some(PALETTE.len() - 1), "from outside the palette back: the last");
        // Typing: the field's keys, taken with Enter.
        for _ in 0..7 {
            p.key(Key::Backspace, false);
        }
        assert_eq!(p.field_text(), "");
        assert_eq!(p.key(Key::Char('g'), false), ControlOutcome::Nothing, "not hex");
        for c in "#00ff7F".chars() {
            assert_eq!(p.key(Key::Char(c), false), ControlOutcome::Redraw);
        }
        assert_eq!(p.key(Key::Left, false), ControlOutcome::Redraw, "typing: in the field");
        assert_eq!(p.key(Key::Home, false), ControlOutcome::Redraw);
        assert_eq!(p.colour(), 0x5A6478, "not yet taken");
        assert_eq!(p.key(Key::Enter, false), ControlOutcome::Changed);
        assert_eq!(p.colour(), 0x00FF7F);
        assert_eq!(p.field_text(), "#00ff7f");
        assert_eq!(p.key(Key::Enter, false), ControlOutcome::Nothing);
        // No #: taken all the same. Not a colour: dropped.
        for _ in 0..7 {
            p.key(Key::Backspace, false);
        }
        for c in "00ff7f".chars() {
            p.key(Key::Char(c), false);
        }
        assert_eq!(p.commit(), ControlOutcome::Redraw, "00ff7f: the same colour, shown again");
        assert_eq!(p.field_text(), "#00ff7f");
        p.key(Key::Backspace, false);
        p.key(Key::Backspace, false);
        assert_eq!(p.commit(), ControlOutcome::Redraw, "too short: dropped");
        assert_eq!(p.field_text(), "#00ff7f");
        p.key(Key::Backspace, false);
        p.key(Key::Char('0'), false);
        assert_eq!(p.commit(), ControlOutcome::Changed);
        assert_eq!(p.colour(), 0x00FF70);
        // An arrow up or down while typing: a swatch, the typing dropped.
        p.key(Key::Backspace, false);
        assert_eq!(p.key(Key::Down, false), ControlOutcome::Changed);
        assert_eq!(p.colour(), accent::DEFAULT);
        assert_eq!(p.field_text(), "#e8a838");
    }

    #[test]
    fn typing_at_once_replaces_the_colour_shown() {
        let mut p = picker(accent::DEFAULT);
        for c in "#00ff7f".chars() {
            assert_eq!(p.key(Key::Char(c), false), ControlOutcome::Redraw, "{c}");
        }
        assert_eq!(p.field_text(), "#00ff7f");
        assert_eq!(p.spoken(), "#00ff7f, editing, colour picker");
        assert_eq!(p.key(Key::Enter, false), ControlOutcome::Changed);
        assert_eq!(p.colour(), 0x00FF7F);
        assert_eq!(p.spoken(), "#00ff7f, colour picker");
        // A digit alone, no #: it too replaces, and is taken with six.
        for c in "123abc".chars() {
            p.key(Key::Char(c), false);
        }
        assert_eq!(p.commit(), ControlOutcome::Changed);
        assert_eq!(p.colour(), 0x12_3ABC);
        // set_colour drops what was typed.
        p.key(Key::Char('f'), false);
        p.set_colour(0x2B6CB0);
        assert_eq!(p.spoken(), "#2b6cb0, blue, colour picker");
        assert_eq!(p.commit(), ControlOutcome::Nothing);
    }

    #[test]
    fn a_rect_smaller_than_its_size_is_never_drawn_or_pressed_past() {
        let format = Format::XRGB8888;
        let theme = Theme::new(format);
        // Room for three swatches and no field.
        let side = ColourPicker::side();
        let mut p = ColourPicker::new(Rect::new(0, 0, 2 * RING + 3 * side + 2 * GAP, 2 * RING + side), 0x5A6478);
        let (w, h) = ColourPicker::size();
        let mut pixels = alloc::vec![0u32; (w * h) as usize];
        let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
        p.draw(&mut surface, &theme, true, &mut None, &format);
        let outside = pixels.iter().enumerate().filter(|&(n, _)| !p.rect.contains((n as u32 % w) as i32, (n as u32 / w) as i32)).all(|(_, &px)| px == 0);
        assert!(outside, "nothing drawn past its rect");
        let fourth = p.swatch_rect(3);
        assert_eq!(p.pointer(fourth.x + 2, fourth.y + 2, LEFT), ControlOutcome::Nothing, "a swatch cut off: no press");
        p.pointer(0, 0, 0);
        let first = p.swatch_rect(0);
        assert_eq!(p.pointer(first.x + 2, first.y + 2, LEFT), ControlOutcome::Changed);
    }

    #[test]
    fn a_press_chooses_a_swatch_or_places_the_cursor() {
        let mut p = picker(accent::DEFAULT);
        let blue = p.swatch_rect(1);
        assert_eq!(p.pointer(blue.x + 2, blue.y + 2, LEFT), ControlOutcome::Changed);
        assert_eq!(p.colour(), 0x2B6CB0);
        assert_eq!(p.pointer(blue.x + 2, blue.y + 2, LEFT), ControlOutcome::Nothing, "held");
        p.pointer(0, 0, 0);
        assert_eq!(p.pointer(blue.x + 2, blue.y + 2, LEFT), ControlOutcome::Redraw, "chosen again");
        p.pointer(0, 0, 0);
        let field = p.field.rect;
        assert_eq!(p.pointer(field.x + 4, field.y + 4, LEFT), ControlOutcome::Redraw);
        assert_eq!(p.field.cursor(), 0);
        assert_eq!(p.spoken(), "#2b6cb0, editing, colour picker", "a press on the field starts editing");
        assert_eq!(p.key(Key::Right, false), ControlOutcome::Redraw, "the arrows move in it");
        assert_eq!(p.colour(), 0x2B6CB0);
        p.key(Key::Delete, false);
        p.key(Key::Char('9'), false);
        assert_eq!(p.commit(), ControlOutcome::Changed);
        assert_eq!(p.colour(), 0x9B6CB0);
        p.pointer(0, 0, 0);
        assert_eq!(p.pointer(p.patch_rect().x + 2, p.patch_rect().y + 2, LEFT), ControlOutcome::Nothing);
    }

    #[test]
    fn drawn_in_the_theme() {
        let format = Format::XRGB8888;
        let mut p = picker(0x2B6CB0);
        p.set_rect(p.rect.offset(4, 4));
        let (w, h) = (p.rect.width + 8, p.rect.height + 8);
        for (theme, focused) in [(Theme::new(format), true), (Theme::light(format), false), (Theme::high_contrast(format), true)] {
            let mut pixels = alloc::vec![0u32; (w * h) as usize];
            let mut surface = Surface::new(&mut pixels, w, h, w as usize).unwrap();
            p.draw(&mut surface, &theme, focused, &mut None, &format);
            let at = |x: i32, y: i32| pixels[(y as u32 * w + x as u32) as usize];
            let chosen = p.swatch_rect(1);
            assert_eq!(at(chosen.x - 3, chosen.y - 3), theme.role(Role::Focus), "the chosen swatch's ring");
            assert_eq!(at(chosen.x - 1, chosen.y - 1), theme.role(Role::Window));
            assert_eq!(at(chosen.x, chosen.y), theme.role(Role::Edge));
            assert_eq!(at(chosen.x + 2, chosen.y + 2), format.pixel(0x2B, 0x6C, 0xB0));
            let other = p.swatch_rect(0);
            assert_eq!(at(other.x - 3, other.y - 3), theme.role(Role::Window), "no ring");
            assert_eq!(at(other.x + 2, other.y + 2), format.pixel(0xE8, 0xA8, 0x38));
            let field = p.field.rect;
            assert_eq!(at(field.x, field.y), if focused { theme.role(Role::Focus) } else { theme.role(Role::Edge) });
            let patch = p.patch_rect();
            assert_eq!(at(patch.x + 3, patch.y + 3), format.pixel(0x2B, 0x6C, 0xB0));
            let text = (field.y..field.y + field.height as i32).flat_map(|y| (field.x..field.x + field.width as i32).map(move |x| (x, y))).filter(|&(x, y)| at(x, y) == theme.role(Role::Text)).count();
            assert!(text > 20, "the hex drawn");
        }
    }
}
