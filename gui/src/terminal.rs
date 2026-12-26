//! Where the terminal goes on the screen, and how big its cells are
//! (K115).
//!
//! Two programs need the same answer: the terminal (`term`), which
//! draws the cells and asks for a window of the size they make, and the
//! window server (`display`), which puts that window in its place - the
//! whole screen below the band, with a margin all round - and draws the
//! band. Each works it out from the screen's size alone, here, so they
//! cannot disagree.

use crate::desktop::{BORDER, TITLE_HEIGHT};

/// The terminal's place and cells on a screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Place {
    /// Pixels per font pixel: 2 on screens 800 wide or more.
    pub scale: usize,
    /// A cell, in pixels: a glyph and the space after and below it.
    pub cell_width: usize,
    pub cell_height: usize,
    /// Space between the window's edge and the cells, all round.
    pub pad: usize,
    /// Whole cells that fit.
    pub columns: usize,
    pub rows: usize,
    /// What the terminal draws: the cells and the pad round them.
    pub content_width: u32,
    pub content_height: u32,
    /// The window's frame's top-left corner, on the screen.
    pub frame_x: i32,
    pub frame_y: i32,
    /// What the cells' text is drawn with (K272): the bitmap font at
    /// first; another face when zoomed (`zoomed`).
    pub face: Face,
    /// The text's baseline, in pixels below a cell's top.
    pub baseline: usize,
}

/// Where the band at the top of the screen ends: the desktop's, with
/// the system's name in it.
pub fn band_end(screen_height: u32) -> u32 {
    screen_height / 12
}

/// The terminal's place on a `width` x `height` screen, for a font of
/// `glyph_width` x `glyph_height` and at most `max_columns` x `max_rows`
/// cells. None if not even one cell fits.
pub fn place(width: u32, height: u32, glyph_width: usize, glyph_height: usize, max_columns: usize, max_rows: usize) -> Option<Place> {
    let scale = if width >= 800 { 2 } else { 1 };
    let (cell_width, cell_height) = ((glyph_width + 1) * scale, (glyph_height + 2) * scale);
    let margin = 8 * scale as u32;
    let pad = 3 * scale;
    let frame_top = band_end(height) + margin;
    let room_x = (width.checked_sub(2 * margin + 2 * BORDER)? as usize).checked_sub(2 * pad)?;
    let room_y = (height.checked_sub(frame_top + margin + TITLE_HEIGHT + 2 * BORDER)? as usize).checked_sub(2 * pad)?;
    let (columns, rows) = (room_x / cell_width, room_y / cell_height);
    if columns == 0 || rows == 0 {
        return None;
    }
    let (columns, rows) = (columns.min(max_columns), rows.min(max_rows));
    let (content_width, content_height) = ((columns * cell_width + 2 * pad) as u32, (rows * cell_height + 2 * pad) as u32);
    let frame_x = ((width - (content_width + 2 * BORDER)) / 2) as i32;
    Some(Place { scale, cell_width, cell_height, pad, columns, rows, content_width, content_height, frame_x, frame_y: frame_top as i32, face: Face::Bitmap, baseline: glyph_height.saturating_sub(1) * scale })
}

/// An extra terminal's window (K?-more-terminals): `columns` x `rows`
/// cells at `scale`, the cells as the first terminal's at that scale.
/// It is an ordinary window, put where the window server puts windows,
/// so the frame's place is left 0; and it knows nothing of the screen,
/// so a size that does not fit is the caller's to avoid.
pub fn window(columns: usize, rows: usize, glyph_width: usize, glyph_height: usize, scale: usize) -> Place {
    let (cell_width, cell_height) = ((glyph_width + 1) * scale, (glyph_height + 2) * scale);
    let pad = 3 * scale;
    let (content_width, content_height) = ((columns * cell_width + 2 * pad) as u32, (rows * cell_height + 2 * pad) as u32);
    Place { scale, cell_width, cell_height, pad, columns, rows, content_width, content_height, frame_x: 0, frame_y: 0, face: Face::Bitmap, baseline: glyph_height.saturating_sub(1) * scale }
}

/// What the terminal draws its text with (K272).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Face {
    /// TheTaaJ's 5x8 bitmap font, each of its pixels `Place::scale`
    /// pixels square: sharp at whole scales, and what the boot tests
    /// read the screen by - so the default.
    Bitmap,
    /// DejaVu Sans Mono (`ttf::embedded::MONO`), ASCII too, at this many
    /// pixels per em: any size, which the bitmap font cannot be.
    Vector(u32),
}

/// The sizes Ctrl+plus and Ctrl+minus step through (K272), in pixels per
/// em: a step about a tenth of the size, as other terminals' zoom - from
/// 10, the smallest at which DejaVu Sans Mono's letters are still told
/// apart without hinting (TheTaaJ's rasteriser has none), to 48, at
/// which an 80-column line still fits a 1920-wide screen.
pub const ZOOM_SIZES: [u32; 13] = [10, 12, 14, 16, 18, 20, 22, 24, 28, 32, 36, 40, 48];

/// The setting the zoom is kept in (term-13), in the machine's settings
/// (K150's settingsd, /etc/settings): `bitmap`, or DejaVu Sans Mono's
/// size in pixels per em - so a terminal started again, not only one
/// restarted after a crash, comes up as it was left.
pub const ZOOM_SETTING: &str = "terminal.zoom";

/// What a setting holding no zoom says.
pub const ZOOM_BITMAP: &str = "bitmap";

/// `face` as ZOOM_SETTING's value.
pub fn zoom_setting(face: Face) -> alloc::string::String {
    match face {
        Face::Bitmap => alloc::string::String::from(ZOOM_BITMAP),
        Face::Vector(size) => alloc::format!("{size}"),
    }
}

/// How a kept zoom was read (term-13).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ZoomRead {
    /// As written.
    Kept(Face),
    /// A size past ZOOM_SIZES's ends, brought to the nearer end.
    Clamped(Face),
    /// Not a zoom at all: the bitmap font, the default, instead.
    Refused(&'static str),
}

/// ZOOM_SETTING's value read back (term-13). The file is anyone's who
/// can change settings, or a disk's after a crash: whatever it holds
/// gives a face, never a panic - a size within ZOOM_SIZES's ends as it
/// is, one past them clamped (so a zoom cannot make a cell too small to
/// read, or too big for a line to fit), and anything else refused.
pub fn read_zoom(text: &str) -> ZoomRead {
    let text = text.trim();
    if text == ZOOM_BITMAP {
        return ZoomRead::Kept(Face::Bitmap);
    }
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return ZoomRead::Refused("not `bitmap` or a size in pixels per em");
    }
    let (least, most) = (ZOOM_SIZES[0], ZOOM_SIZES[ZOOM_SIZES.len() - 1]);
    // Digits too many for a u32 are a size past the top.
    let size = text.parse::<u32>().unwrap_or(u32::MAX);
    let clamped = size.clamp(least, most);
    if clamped == size {
        ZoomRead::Kept(Face::Vector(size))
    } else {
        ZoomRead::Clamped(Face::Vector(clamped))
    }
}

/// The setting the scrollback past what init keeps is set by
/// (k270-more-1): MiB of the terminal's own memory each pane's history
/// may take beyond the 960 KiB kept through a crash. 0: none, the kept
/// history alone.
pub const SCROLLBACK_SETTING: &str = "terminal.scrollback";

/// SCROLLBACK_SETTING's default: 8 MiB a pane (`console::DEEP_BUDGET`) -
/// about 95,000 plain lines of 80; four panes, 32 MiB at most.
pub const SCROLLBACK_DEFAULT_MIB: usize = 8;

/// The most SCROLLBACK_SETTING gives: 256 MiB a pane.
pub const SCROLLBACK_MAX_MIB: usize = 256;

/// SCROLLBACK_SETTING's value read back: the bytes, and why it is not
/// the value as written, if it is not. Whatever the file holds gives a
/// budget, never a panic: a number of MiB up to SCROLLBACK_MAX_MIB as
/// it is, a bigger one SCROLLBACK_MAX_MIB, anything else the default.
pub fn read_scrollback(text: &str) -> (usize, Option<&'static str>) {
    let text = text.trim();
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return (SCROLLBACK_DEFAULT_MIB << 20, Some("not a number of MiB: the default"));
    }
    match text.parse::<usize>() {
        Ok(mib) if mib <= SCROLLBACK_MAX_MIB => (mib << 20, None),
        _ => (SCROLLBACK_MAX_MIB << 20, Some("more than the most: the most")),
    }
}

/// The setting the panes' layout is kept in (term-15): the tabs, each
/// pane's place in them, and the tab shown - so a terminal started
/// again, not only one restarted after a crash, opens the panes it had
/// (each with a new shell; their text is kept only through a crash).
pub const LAYOUT_SETTING: &str = "terminal.layout";

/// The setting pane `pane`'s directory is kept in (term-18), beside
/// LAYOUT_SETTING: its shell's, as the shell last told it - so a kept
/// layout's new shells start where they were. Empty: none.
pub fn directory_setting(pane: usize) -> alloc::string::String {
    alloc::format!("terminal.directory.{pane}")
}

/// `tabs` (each `Node::encode`d, in hex) and `current` as LAYOUT_SETTING's
/// value: `CURRENT:TAB,TAB,...`. None if it is longer than `most` bytes
/// (a setting's VALUE_MAX): not kept then, rather than kept cut.
pub fn layout_setting(tabs: &[Node], current: usize, most: usize) -> Option<alloc::string::String> {
    use core::fmt::Write;
    let mut text = alloc::format!("{current}:");
    for (k, tab) in tabs.iter().enumerate() {
        if k > 0 {
            text.push(',');
        }
        let mut bytes = alloc::vec::Vec::new();
        tab.encode(&mut bytes);
        for byte in bytes {
            let _ = write!(text, "{byte:02x}");
        }
    }
    (text.len() <= most).then_some(text)
}

/// LAYOUT_SETTING's value read back (term-15): the tabs and the tab
/// shown. Untrusted, as the zoom's: any text gives a layout or a reason,
/// never a panic. A layout must name panes 0 to N-1 once each, N at
/// most `panes_max`, in shapes `Node::decode` takes (shares and all
/// checked there), with the tab shown one of them.
pub fn read_layout(text: &str, panes_max: usize) -> Result<(alloc::vec::Vec<Node>, usize), &'static str> {
    let (current, rest) = text.trim().split_once(':').ok_or("no `:` after the tab shown")?;
    if current.is_empty() || current.len() > 3 || !current.bytes().all(|b| b.is_ascii_digit()) {
        return Err("the tab shown is not a number");
    }
    let current: usize = current.parse().map_err(|_| "the tab shown is not a number")?;
    let mut tabs = alloc::vec::Vec::new();
    for hex in rest.split(',') {
        if tabs.len() >= panes_max {
            return Err("more tabs than panes there can be");
        }
        if hex.is_empty() || hex.len() % 2 != 0 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("a tab is not hex");
        }
        let bytes: alloc::vec::Vec<u8> = (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0)).collect();
        tabs.push(Node::decode(&bytes).ok_or("a tab's shape is not one this reads")?);
    }
    let mut all: alloc::vec::Vec<usize> = tabs.iter().flat_map(Node::panes).collect();
    all.sort_unstable();
    if all.is_empty() || all.len() > panes_max || all != (0..all.len()).collect::<alloc::vec::Vec<_>>() {
        return Err("the panes are not 0 to N-1, once each");
    }
    if current >= tabs.len() {
        return Err("the tab shown is not one of them");
    }
    Ok((tabs, current))
}

/// The bitmap font's size at `scale`, as a TrueType size: its capitals
/// are 7 font pixels tall and DejaVu's 0.729 em (as `glyphs::Glyphs`).
fn bitmap_em(scale: usize) -> u32 {
    (scale as u32 * 96 + 5) / 10
}

/// The face a zoom step makes of `face` (`step` +1 bigger, -1 smaller,
/// 0 back to the bitmap font): the next size of ZOOM_SIZES past the
/// face's own - the bitmap font's counted as `bitmap_em(scale)`. At
/// either end it stays.
pub fn zoom(face: Face, scale: usize, step: i32) -> Face {
    let now = match face {
        Face::Bitmap => bitmap_em(scale),
        Face::Vector(size) => size,
    };
    let next = match step {
        0 => return Face::Bitmap,
        s if s > 0 => ZOOM_SIZES.iter().copied().find(|&size| size > now),
        _ => ZOOM_SIZES.iter().rev().copied().find(|&size| size < now),
    };
    next.map_or(face, Face::Vector)
}

/// A cell of DejaVu Sans Mono at `size` pixels per em (K272): its
/// advance wide, its ascender to its descender high and a pixel more (a
/// line's gap, so that rows do not touch) - and the baseline, below the
/// cell's top. From the font's own numbers, so nothing is guessed.
pub fn mono_cell(size: u32) -> (usize, usize, usize) {
    let Some(font) = ttf::Font::parse(ttf::embedded::MONO) else { return (size as usize * 6 / 10, size as usize * 12 / 10, size as usize) };
    let em = u32::from(font.units_per_em).max(1);
    let advance = font.glyph('M').map_or(em * 6 / 10, |g| u32::from(font.advance(g)));
    let ascent = u32::try_from(font.ascender).unwrap_or(em);
    let descent = u32::try_from(-i32::from(font.descender)).unwrap_or(0);
    let scaled = |units: u32| ((units * size + em / 2) / em) as usize;
    (scaled(advance).max(1), (scaled(ascent) + scaled(descent) + 1).max(2), scaled(ascent))
}

/// `place` with cells `cell_width` x `cell_height` (K272: zoomed): the
/// window and its pad as they were, as many whole cells as now fit in
/// it - at least one, at most `max_columns` x `max_rows`. The window is
/// not resized: the first terminal's place is the display's to choose.
pub fn refit(place: &Place, cell_width: usize, cell_height: usize, max_columns: usize, max_rows: usize) -> Place {
    let room = |content: u32, cell: usize, most: usize| ((content as usize).saturating_sub(2 * place.pad) / cell.max(1)).clamp(1, most);
    Place {
        cell_width,
        cell_height,
        columns: room(place.content_width, cell_width, max_columns),
        rows: room(place.content_height, cell_height, max_rows),
        ..*place
    }
}

/// `place` drawn in `face` (K272): `refit` with that face's cells - the
/// bitmap font's at the place's scale, for a font of `glyph_width` x
/// `glyph_height`, or DejaVu Sans Mono's at its size (`mono_cell`).
pub fn zoomed(place: &Place, face: Face, (glyph_width, glyph_height): (usize, usize), max_columns: usize, max_rows: usize) -> Place {
    let (width, height, baseline) = match face {
        Face::Bitmap => ((glyph_width + 1) * place.scale, (glyph_height + 2) * place.scale, glyph_height.saturating_sub(1) * place.scale),
        Face::Vector(size) => mono_cell(size),
    };
    Place { face, baseline, ..refit(place, width, height, max_columns, max_rows) }
}

/// The least grid a kept size must leave at start (K272, term-13's "Not
/// done"): a shell's prompt and a command on one line, and a few lines of
/// what it said - or, if the window is smaller than that in the bitmap
/// font, what the bitmap font gives it, since less is never asked of a
/// vector face than of the default one.
pub const FIT_COLUMNS: usize = 40;
pub const FIT_ROWS: usize = 10;

/// The face a terminal starts in when `face` was kept (K272): `face`
/// itself if it leaves at least `FIT_COLUMNS` x `FIT_ROWS` (or the bitmap
/// font's grid, if that is smaller) in `place`, else the largest of
/// ZOOM_SIZES below it that does, else the bitmap font. A size kept on a
/// big screen would otherwise start on a small one - or in a small
/// window - with a cell or two (`refit` keeps at least one), the prompt
/// cut and nothing readable. Only the start is fitted: the kept setting
/// stays the user's, for the next start on the bigger screen, and
/// Ctrl+plus still goes as far as asked.
pub fn fitting(place: &Place, face: Face, glyph: (usize, usize), max_columns: usize, max_rows: usize) -> Face {
    let Face::Vector(kept) = face else { return face };
    let bitmap = zoomed(place, Face::Bitmap, glyph, max_columns, max_rows);
    let (least_columns, least_rows) = (FIT_COLUMNS.min(bitmap.columns), FIT_ROWS.min(bitmap.rows));
    let fits = |size: u32| {
        let at = zoomed(place, Face::Vector(size), glyph, max_columns, max_rows);
        at.columns >= least_columns && at.rows >= least_rows
    };
    if fits(kept) {
        return face;
    }
    ZOOM_SIZES.iter().rev().copied().filter(|&size| size < kept).find(|&size| fits(size)).map_or(Face::Bitmap, Face::Vector)
}

/// What a link is (K274).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Link {
    /// An address: `http://`, `https://`, `ftp://` or `file://` and on.
    Url,
    /// An absolute path: '/' at the start of a word, and on.
    Path,
}

/// Characters an address or a path is made of: RFC 3986's (letters,
/// digits, `-._~:/?#[]@!$&'()*+,;=%`) less the quote, which is more often
/// around a link than in it.
fn in_link(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-._~:/?#[]@!$&()*+,;=%".contains(c)
}

/// The link at `column` of `line` (K274), if there is one: its first
/// cell and the one past its end, and what it is. An address or a path
/// runs until a character neither has; the punctuation a sentence puts
/// after one (`.,;:!?`, and a closing bracket with no opening one in
/// it) is not part of it. A path must be more than a '/'.
pub fn link_at(line: &[char], column: usize) -> Option<(usize, usize, Link)> {
    if column >= line.len() || !in_link(line[column]) {
        return None;
    }
    let mut start = column;
    while start > 0 && in_link(line[start - 1]) {
        start -= 1;
    }
    let mut end = column + 1;
    while end < line.len() && in_link(line[end]) {
        end += 1;
    }
    let word: alloc::string::String = line[start..end].iter().collect();
    // An address may come after other text in the run ("see:https://..."):
    // it starts at its scheme.
    let (offset, kind) = match ["https://", "http://", "ftp://", "file://"].iter().filter_map(|scheme| word.find(scheme)).min() {
        Some(at) => (at, Link::Url),
        None if word.starts_with('/') => (0, Link::Path),
        None => return None,
    };
    let start = start + word[..offset].chars().count();
    while end > start + 1 {
        let last = line[end - 1];
        let unopened = |open: char, close: char| last == close && !line[start..end - 1].contains(&open);
        if ".,;:!?".contains(last) || unopened('(', ')') || unopened('[', ']') {
            end -= 1;
        } else {
            break;
        }
    }
    let shortest = if kind == Link::Url { "http://".len() } else { 2 };
    (column >= start && column < end && end - start >= shortest).then_some((start, end, kind))
}

/// Whether a program in the terminal may set the clipboard (OSC 52,
/// term-17): off unless the machine's settings say
/// `terminal.clipboard-write=allow` - any output, `cat` of a file from
/// the web among it, could otherwise put a command in the clipboard
/// for the user to paste. Anything else, or no setting, is no.
pub const CLIPBOARD_SETTING: &str = "terminal.clipboard-write";

pub fn clipboard_write_allowed(value: Option<&str>) -> bool {
    value.is_some_and(|value| value.trim() == "allow")
}

/// A tab's name in the tabs' bar (K271, term-17): its number, and the
/// title its pane with the keys set (OSC 0, 2, cleaned by the console),
/// or what it holds - " 2:make " or " 1:split " - cut to `cells`.
///
/// `unseen` (term-tabs-1): a tab not shown whose shells wrote since it
/// was last shown - "+3:make ", the `+` in the space before the number,
/// so a label is as wide marked as not, and the number stays where it
/// was: the bar does not shift under the pointer when output comes.
pub fn tab_label(number: usize, title: Option<&str>, split: bool, unseen: bool, cells: usize) -> alloc::string::String {
    let what = match title {
        Some(title) if !title.trim().is_empty() => title.trim(),
        _ if split => "split",
        _ => "shell",
    };
    let mark = if unseen { '+' } else { ' ' };
    let mut label: alloc::string::String = alloc::format!("{mark}{number}:{what}");
    // A cell each (the console's titles are cleaned of controls; a wide
    // character counts as two).
    let mut used = 0;
    let mut cut = alloc::string::String::new();
    for c in label.chars() {
        let width = script::cells(c).max(1);
        if used + width > cells {
            break;
        }
        used += width;
        cut.push(c);
    }
    label = cut;
    while used < cells {
        label.push(' ');
        used += 1;
    }
    label
}

/// The program that opens `path` (K274: a path Ctrl+clicked in the
/// terminal): a directory in the file manager, a picture in the viewer,
/// anything else in the editor - by its name, as the file manager's
/// icons are chosen (`fileman::icon_of`). The one place the choice is
/// made, until the desktop has a table of kinds and programs.
pub fn opener(path: &str, directory: bool) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if directory {
        "fileman"
    } else if [".png", ".jpg", ".jpeg"].iter().any(|end| lower.ends_with(end)) {
        "view"
    } else {
        "edit"
    }
}

/// A link's address (term-24, OSC 8) as a path to open, if it is one:
/// a path starting with '/', as it is, or this machine's `file://`
/// address (no host, or `localhost`), %-decoded. Any other address -
/// `http:`, `mailto:`, another machine's file - is no path: TheTaaJ has
/// no browser yet, and nothing but a path is ever opened from a link.
/// None too for a path with a control character, a NUL or a bad
/// %-escape, or that is not UTF-8 once decoded.
pub fn link_path(address: &str) -> Option<alloc::string::String> {
    let path = if address.starts_with('/') {
        alloc::string::String::from(address)
    } else {
        let scheme = address.get(..7).filter(|s| s.eq_ignore_ascii_case("file://"))?;
        let rest = &address[scheme.len()..];
        let (host, path) = rest.split_at(rest.find('/')?);
        if !(host.is_empty() || host.eq_ignore_ascii_case("localhost")) {
            return None;
        }
        let bytes = path.as_bytes();
        let mut decoded = alloc::vec::Vec::with_capacity(bytes.len());
        let hex = |b: u8| (b as char).to_digit(16).map(|d| d as u8);
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'%' {
                decoded.push(hex(*bytes.get(i + 1)?)? << 4 | hex(*bytes.get(i + 2)?)?);
                i += 3;
            } else {
                decoded.push(bytes[i]);
                i += 1;
            }
        }
        alloc::string::String::from_utf8(decoded).ok()?
    };
    (path.starts_with('/') && !path.chars().any(char::is_control)).then_some(path)
}

/// How long a link's first Ctrl+click waits for the second, which opens
/// it (term-24): ticks of 10 ms, 10 s.
pub const LINK_CONFIRM: u64 = 1000;

/// What a Ctrl+click on a link (term-24, OSC 8) does.
#[derive(Debug, PartialEq, Eq)]
pub enum LinkClick {
    /// Its whole address shown; a second Ctrl+click on the same link
    /// soon opens it.
    Shown,
    /// The second Ctrl+click: this path opened (`open_link`, by the
    /// shell, as a path Ctrl+clicked in the text is).
    Open(alloc::string::String),
    /// Shown, never opened: its address is not a path (`link_path`)...
    NotAPath,
    /// ...or not what the program gave (cut, characters taken out).
    Altered,
}

/// A Ctrl+click on a link whose address is `address` (term-24): the
/// target is always shown first, the user's own second Ctrl+click opens
/// it - an OSC 8 link's text is the program's to choose, and need not
/// look like where it goes. `armed` is the link shown by the last click
/// and when.
pub fn link_click(armed: &mut Option<(alloc::string::String, u64)>, address: &str, whole: bool, now: u64) -> LinkClick {
    let shown = armed.take();
    if !whole {
        return LinkClick::Altered;
    }
    let Some(path) = link_path(address) else { return LinkClick::NotAPath };
    match shown {
        Some((before, at)) if before == address && now.wrapping_sub(at) <= LINK_CONFIRM => LinkClick::Open(path),
        _ => {
            *armed = Some((alloc::string::String::from(address), now));
            LinkClick::Shown
        }
    }
}

/// Why a clicked path is not opened (edit-3).
#[derive(Debug, PartialEq, Eq)]
pub enum NotOpened<E> {
    /// A control character in it: the text is a program's output, and a
    /// line break or an escape in a name is a trick, never a file.
    Control,
    /// Not starting with '/': a word a program would read as an option
    /// (`-x:3`, `+3`) or a name relative to somewhere else - never
    /// opened. (`link_at` finds only paths starting with '/', and the
    /// shell's OPEN takes no other: this is the third wall.)
    NotAbsolute,
    /// Neither it nor, with a place after it, the name before: what
    /// looking it up said.
    Missing(E),
}

/// What opens a path Ctrl+clicked in the terminal (K274, edit-3): the
/// program, and its arguments one by one - started as they are, never
/// made into a command line for the shell's language to read, since
/// the path is a program's output and may hold `;`, `$(...)` or quotes.
/// `kind` looks a path up: whether it is a directory, or why it is not
/// there. A path that is not there but ends in a place (`/a.c:12:5`,
/// as compilers write) opens the file before it at that place:
/// `edit +12:5 /a.c` - only in the editor; a directory or a picture so
/// named opens without it.
pub fn open_link<E>(path: &str, kind: impl Fn(&str) -> Result<bool, E>) -> Result<(&'static str, alloc::vec::Vec<alloc::string::String>), NotOpened<E>> {
    use alloc::string::ToString;
    if path.chars().any(char::is_control) {
        return Err(NotOpened::Control);
    }
    // The path is the program's last argument, and every argument
    // before it is made here (edit-3): starting with '/', it can be
    // nothing but a name - not `-x`, not edit's `+LINE`.
    if !path.starts_with('/') {
        return Err(NotOpened::NotAbsolute);
    }
    let missing = match kind(path) {
        Ok(directory) => return Ok((opener(path, directory), alloc::vec![path.to_string()])),
        Err(why) => why,
    };
    let Some((base, line, column)) = crate::text::split_place(path) else { return Err(NotOpened::Missing(missing)) };
    let Ok(directory) = kind(base) else { return Err(NotOpened::Missing(missing)) };
    let program = opener(base, directory);
    if program != "edit" {
        return Ok((program, alloc::vec![base.to_string()]));
    }
    let place = match column {
        Some(column) => alloc::format!("+{line}:{column}"),
        None => alloc::format!("+{line}"),
    };
    Ok((program, alloc::vec![place, base.to_string()]))
}

/// The terminal's own colours (red, green, blue), for the text and the
/// background a program leaves as they are: in the dark theme a pale
/// grey-blue - the colour the boot tests count the text by - on a dark
/// blue; in the light theme (K231, term-4) a dark blue-grey on a pale
/// grey; in high contrast (K127) the pale text on black, whichever
/// theme was chosen - high contrast wins, as `Theme::chosen` does for
/// the frames. A program's own colours (SGR) are drawn as they are in
/// either theme, as xterm's are.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Palette {
    pub text: (u8, u8, u8),
    pub background: (u8, u8, u8),
}

pub const DARK: Palette = Palette { text: (0xE0, 0xE8, 0xF0), background: (0x10, 0x18, 0x30) };
pub const LIGHT: Palette = Palette { text: (0x20, 0x28, 0x38), background: (0xF4, 0xF6, 0xFA) };
pub const HIGH_CONTRAST: Palette = Palette { text: (0xE0, 0xE8, 0xF0), background: (0, 0, 0) };

/// The palette for the user's looks: high contrast wins over the theme.
pub fn palette(contrast: bool, light: bool) -> Palette {
    match (contrast, light) {
        (true, _) => HIGH_CONTRAST,
        (false, true) => LIGHT,
        (false, false) => DARK,
    }
}

/// A tab's panes (K271; split again, either way, since term-4): a pane,
/// or a part split in two - beside each other or one below the other -
/// each half a pane or split again. Panes are numbered as the terminal
/// keeps them (its `panes`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Pane(usize),
    /// `share`: the first half's part, in per cent (term-11: moved by
    /// Alt+Shift and an arrow, or by dragging the line); `SHARE_EVEN` when
    /// split.
    Split { below: bool, share: u8, first: alloc::boxed::Box<Node>, second: alloc::boxed::Box<Node> },
}

/// A new split's halves: even.
pub const SHARE_EVEN: u8 = 50;
/// A share kept to this range when moved, so that each half has some of
/// the part however the window is resized later; the panes' own least
/// size (`PANE_COLUMNS_MIN`, `PANE_ROWS_MIN`) is kept by `arrange`.
pub const SHARE_MIN: u8 = 1;
pub const SHARE_MAX: u8 = 99;
/// The least a pane is given when a split's line is moved (term-11):
/// columns and rows of cells, as `arrange` keeps them. A pane narrower
/// than a short prompt is no use, and none is ever 0 cells: `refit` gives
/// at least one, and a program's screen of 0 columns would divide by 0.
pub const PANE_COLUMNS_MIN: usize = 8;
pub const PANE_ROWS_MIN: usize = 2;

/// Where a split puts its halves, and the line between them (a rect of
/// the gap's middle: `GAP_LINE` wide).
pub struct Arranged {
    /// The tabs' bar, when there is more than one tab.
    pub bar: Option<gfx::Rect>,
    /// Each pane of the tab shown, and its part of the window.
    pub panes: alloc::vec::Vec<(usize, gfx::Rect)>,
    /// The lines between halves, as rects one pixel thick at their middle.
    pub lines: alloc::vec::Vec<gfx::Rect>,
    /// Each split of the tab shown, numbered as `Node::set_share` takes
    /// them (term-11): where its line can be moved to.
    pub splits: alloc::vec::Vec<Divider>,
}

/// A split's line, as a drag or a key moves it (term-11).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Divider {
    /// The split's number: in order, each before its halves' splits.
    pub split: usize,
    pub below: bool,
    /// The part the split shares out.
    pub area: gfx::Rect,
    /// The line: one pixel thick, as `lines`.
    pub line: gfx::Rect,
    /// The first half's least and most size along the split, in pixels,
    /// so that every pane on both sides keeps its least size. `least >
    /// most` when the part is too small for both: the line does not move.
    pub least: u32,
    pub most: u32,
}

impl Divider {
    /// The share that puts the first half's size at `size` pixels (kept
    /// to `least..=most`), and the size that gives: None if the line
    /// cannot move.
    pub fn share_for(&self, size: i64) -> Option<(u8, u32)> {
        if self.least > self.most {
            return None;
        }
        let length = i64::from(if self.below { self.area.height } else { self.area.width }).max(1);
        let size = size.clamp(i64::from(self.least), i64::from(self.most));
        // Rounded to the nearest per cent, then the size that share gives
        // brought back into range (the rounding may cross a limit).
        let share = ((size * 100 + length / 2) / length).clamp(i64::from(SHARE_MIN), i64::from(SHARE_MAX)) as u8;
        Some((share, split_at(length as u32, share, self.least, self.most)))
    }

    /// The first half's size now, in pixels.
    pub fn size(&self) -> u32 {
        if self.below { (self.line.y - self.area.y) as u32 } else { (self.line.x - self.area.x) as u32 }
    }

    /// Whether (`x`, `y`) is within `grab` pixels of the line.
    pub fn near(&self, x: i32, y: i32, grab: i32) -> bool {
        let l = self.line;
        if self.below {
            x >= l.x && x < l.x + l.width as i32 && (y - l.y).abs() <= grab
        } else {
            y >= l.y && y < l.y + l.height as i32 && (x - l.x).abs() <= grab
        }
    }
}

/// The first half's size of a part `length` pixels long, split at
/// `share` per cent, kept to `least..=most` when that range is not empty.
fn split_at(length: u32, share: u8, least: u32, most: u32) -> u32 {
    // Rounded, as `share_for` rounds: a size made a share and back is
    // within half a per cent of where it was.
    let size = ((u64::from(length) * u64::from(share) + 50) / 100) as u32;
    if least > most { size } else { size.clamp(least, most) }
}

impl Node {
    /// The panes, in order: left to right, top to bottom.
    pub fn panes(&self) -> alloc::vec::Vec<usize> {
        let mut out = alloc::vec::Vec::new();
        self.each(&mut |p| out.push(p));
        out
    }

    fn each(&self, f: &mut impl FnMut(usize)) {
        match self {
            Node::Pane(p) => f(*p),
            Node::Split { first, second, .. } => {
                first.each(f);
                second.each(f);
            }
        }
    }

    pub fn contains(&self, pane: usize) -> bool {
        self.panes().contains(&pane)
    }

    /// The first pane: the one a tab gives the keys to.
    pub fn first(&self) -> usize {
        match self {
            Node::Pane(p) => *p,
            Node::Split { first, .. } => first.first(),
        }
    }

    /// `pane` split: it and `new` share its place, `new` to its right
    /// or below it. False if `pane` is not here.
    pub fn split(&mut self, pane: usize, new: usize, below: bool) -> bool {
        match self {
            Node::Pane(p) if *p == pane => {
                *self = Node::Split { below, share: SHARE_EVEN, first: alloc::boxed::Box::new(Node::Pane(pane)), second: alloc::boxed::Box::new(Node::Pane(new)) };
                true
            }
            Node::Pane(_) => false,
            Node::Split { first, second, .. } => first.split(pane, new, below) || second.split(pane, new, below),
        }
    }

    /// `pane` taken out: its half's place given to the other half. None
    /// if it was the only pane. The numbers after it one less, as the
    /// terminal's list closes up.
    pub fn without(self, pane: usize) -> Option<Node> {
        let kept = match self {
            Node::Pane(p) if p == pane => return None,
            Node::Pane(p) => Node::Pane(p),
            Node::Split { below, share, first, second } => match ((*first).without_inner(pane), (*second).without_inner(pane)) {
                (Some(a), Some(b)) => Node::Split { below, share, first: alloc::boxed::Box::new(a), second: alloc::boxed::Box::new(b) },
                (Some(one), None) | (None, Some(one)) => one,
                (None, None) => return None,
            },
        };
        Some(kept.renumbered(pane))
    }

    fn without_inner(self, pane: usize) -> Option<Node> {
        match self {
            Node::Pane(p) if p == pane => None,
            Node::Pane(p) => Some(Node::Pane(p)),
            Node::Split { below, share, first, second } => match ((*first).without_inner(pane), (*second).without_inner(pane)) {
                (Some(a), Some(b)) => Some(Node::Split { below, share, first: alloc::boxed::Box::new(a), second: alloc::boxed::Box::new(b) }),
                (Some(one), None) | (None, Some(one)) => Some(one),
                (None, None) => None,
            },
        }
    }

    /// Only the panes numbered below `count` (a crashed terminal's tabs
    /// put back while their panes come, in order): None if none is.
    pub fn only_below(self, count: usize) -> Option<Node> {
        match self {
            Node::Pane(p) => (p < count).then_some(Node::Pane(p)),
            Node::Split { below, share, first, second } => match (first.only_below(count), second.only_below(count)) {
                (Some(a), Some(b)) => Some(Node::Split { below, share, first: alloc::boxed::Box::new(a), second: alloc::boxed::Box::new(b) }),
                (Some(one), None) | (None, Some(one)) => Some(one),
                (None, None) => None,
            },
        }
    }

    /// The numbers after `removed` one less.
    pub fn renumbered(self, removed: usize) -> Node {
        match self {
            Node::Pane(p) => Node::Pane(if p > removed { p - 1 } else { p }),
            Node::Split { below, share, first, second } => {
                Node::Split { below, share, first: alloc::boxed::Box::new(first.renumbered(removed)), second: alloc::boxed::Box::new(second.renumbered(removed)) }
            }
        }
    }

    /// The least size of this part, in pixels, when each pane is to keep
    /// `least` (term-11): panes beside each other add their widths, ones
    /// below each other their heights.
    fn least(&self, least: (u32, u32)) -> (u32, u32) {
        match self {
            Node::Pane(_) => least,
            Node::Split { below, first, second, .. } => {
                let (a, b) = (first.least(least), second.least(least));
                if *below { (a.0.max(b.0), a.1 + b.1) } else { (a.0 + b.0, a.1.max(b.1)) }
            }
        }
    }

    /// Each pane's part of `area`: a split's first half its share of it,
    /// kept so that every pane on both sides has `least` where the part
    /// is big enough (the second takes what is left over). `next` numbers
    /// the splits, each before its halves'.
    fn place(&self, area: gfx::Rect, least: (u32, u32), next: &mut usize, arranged: &mut Arranged) {
        match self {
            Node::Pane(p) => arranged.panes.push((*p, area)),
            Node::Split { below, share, first, second } => {
                let split = *next;
                *next += 1;
                let (a, b) = (first.least(least), second.least(least));
                let (length, a, b) = if *below { (area.height, a.1, b.1) } else { (area.width, a.0, b.0) };
                let (low, high) = (a, length.saturating_sub(b));
                let size = split_at(length, *share, low, high);
                let (one, two, line) = if *below {
                    let y = area.y + size as i32;
                    (gfx::Rect::new(area.x, area.y, area.width, size), gfx::Rect::new(area.x, y, area.width, area.height - size), gfx::Rect::new(area.x, y, area.width, 1))
                } else {
                    let x = area.x + size as i32;
                    (gfx::Rect::new(area.x, area.y, size, area.height), gfx::Rect::new(x, area.y, area.width - size, area.height), gfx::Rect::new(x, area.y, 1, area.height))
                };
                arranged.splits.push(Divider { split, below: *below, area, line, least: low, most: high });
                first.place(one, least, next, arranged);
                second.place(two, least, next, arranged);
                arranged.lines.push(line);
            }
        }
    }

    /// Split number `split` (as `Arranged::splits` numbers them) given
    /// `share`. False if there is no such split.
    pub fn set_share(&mut self, split: usize, share: u8) -> bool {
        self.set_share_at(&mut 0, split, share.clamp(SHARE_MIN, SHARE_MAX))
    }

    fn set_share_at(&mut self, next: &mut usize, split: usize, to: u8) -> bool {
        match self {
            Node::Pane(_) => false,
            Node::Split { share, first, second, .. } => {
                if *next == split {
                    *share = to;
                    return true;
                }
                *next += 1;
                first.set_share_at(next, split, to) || second.set_share_at(next, split, to)
            }
        }
    }

    /// The split whose line Alt+Shift and an arrow moves for `pane`
    /// (term-11): the innermost one holding it whose halves are beside
    /// each other (`below` false) or one below the other - the line
    /// nearest to the pane that way. None if there is none.
    pub fn split_of(&self, pane: usize, below: bool) -> Option<usize> {
        self.split_of_at(&mut 0, pane, below)
    }

    fn split_of_at(&self, next: &mut usize, pane: usize, below: bool) -> Option<usize> {
        match self {
            Node::Pane(_) => None,
            Node::Split { below: kind, first, second, .. } => {
                let here = *next;
                *next += 1;
                let inner = if first.contains(pane) {
                    first.split_of_at(next, pane, below)
                } else {
                    // The first half's splits counted before the second's.
                    *next += first.splits();
                    if !second.contains(pane) {
                        *next += second.splits();
                        return None;
                    }
                    second.split_of_at(next, pane, below)
                };
                inner.or((*kind == below).then_some(here))
            }
        }
    }

    /// How many splits this part holds.
    fn splits(&self) -> usize {
        match self {
            Node::Pane(_) => 0,
            Node::Split { first, second, .. } => 1 + first.splits() + second.splits(),
        }
    }

    /// The shape, as bytes (for a terminal's text kept through a crash):
    /// a pane `P` and its number, a split `B` (beside) or `U` (under)
    /// and its two halves. None if `bytes` is not one shape, whole.
    pub fn encode(&self, out: &mut alloc::vec::Vec<u8>) {
        match self {
            Node::Pane(p) => {
                out.push(b'P');
                out.push(*p as u8);
            }
            // An even split as it always was (`B`, `U`); a moved one in
            // lower case with its share after it (term-11), so that a
            // shape kept before term-11 still reads.
            Node::Split { below, share, first, second } if *share == SHARE_EVEN => {
                out.push(if *below { b'U' } else { b'B' });
                first.encode(out);
                second.encode(out);
            }
            Node::Split { below, share, first, second } => {
                out.push(if *below { b'u' } else { b'b' });
                out.push(*share);
                first.encode(out);
                second.encode(out);
            }
        }
    }

    pub fn decode(bytes: &[u8]) -> Option<Node> {
        let (node, used) = Node::decode_at(bytes, 0)?;
        (used == bytes.len()).then_some(node)
    }

    fn decode_at(bytes: &[u8], depth: usize) -> Option<(Node, usize)> {
        // As deep as the most panes a window holds could make it.
        if depth > 16 {
            return None;
        }
        match *bytes.first()? {
            b'P' => Some((Node::Pane(*bytes.get(1)? as usize), 2)),
            kind @ (b'B' | b'U' | b'b' | b'u') => {
                let (share, head) = match kind {
                    b'b' | b'u' => (*bytes.get(1)?, 2),
                    _ => (SHARE_EVEN, 1),
                };
                if !(SHARE_MIN..=SHARE_MAX).contains(&share) {
                    return None;
                }
                let (first, a) = Node::decode_at(&bytes[head..], depth + 1)?;
                let (second, b) = Node::decode_at(&bytes[head + a..], depth + 1)?;
                let below = kind.eq_ignore_ascii_case(&b'U');
                Some((Node::Split { below, share, first: alloc::boxed::Box::new(first), second: alloc::boxed::Box::new(second) }, head + a + b))
            }
            _ => None,
        }
    }
}

/// Where the parts of a terminal's window go (K271): the tabs' bar - a
/// row of cells across the top, there only when there is more than one
/// tab - and the panes of the tab shown, as its `Node` splits them. A
/// pane has the window's pad round its cells, so two panes' cells are
/// two pads apart: the line between them is drawn in that gap.
pub fn arrange(place: &Place, tabs: usize, tab: &Node) -> Arranged {
    let (bar, area, least) = tab_area(place, tabs);
    let mut arranged = Arranged { bar, panes: alloc::vec::Vec::new(), lines: alloc::vec::Vec::new(), splits: alloc::vec::Vec::new() };
    tab.place(area, least, &mut 0, &mut arranged);
    arranged
}

/// The tabs' bar (when there is more than one tab), the part of the
/// window a tab's panes share, and a pane's least size in pixels: its
/// `PANE_COLUMNS_MIN` x `PANE_ROWS_MIN` cells and the pad round them
/// (`pane`).
fn tab_area(place: &Place, tabs: usize) -> (Option<gfx::Rect>, gfx::Rect, (u32, u32)) {
    let (width, height) = (place.content_width, place.content_height);
    let bar = (tabs > 1).then(|| gfx::Rect::new(0, 0, width, (place.cell_height + place.pad) as u32));
    let top = bar.map_or(0, |bar| bar.height);
    let least = ((PANE_COLUMNS_MIN * place.cell_width + 2 * place.pad) as u32, (PANE_ROWS_MIN * place.cell_height + 2 * place.pad) as u32);
    (bar, gfx::Rect::new(0, top as i32, width, height.saturating_sub(top)), least)
}

/// What the pane with the keys shows when its split is refused
/// (`split_fits`; k271-notice-1), over its bottom rows until the next key
/// or click: why, and what would make room. Before, only the log said it,
/// and the keys seemed to do nothing.
pub fn split_refused_notice(below: bool) -> alloc::string::String {
    let way = if below { "below" } else { "beside" };
    alloc::format!("No room for a pane {way} this one: each pane keeps {PANE_COLUMNS_MIN} columns and {PANE_ROWS_MIN} rows. Make the window larger, or close a pane (Ctrl+Shift+W).")
}

/// Whether `pane` of `tab` may be split (term-28, K271: Ctrl+Shift+D
/// beside, Ctrl+Shift+E below): only if, split, the tab still gives every
/// pane its least size (`PANE_COLUMNS_MIN` columns, `PANE_ROWS_MIN`
/// rows) in the window as it is - `arrange` keeps every pane its least
/// exactly when the part is at least the tab's least (`Node::least`), so
/// that is what is compared. A split that would make a pane too small to
/// read is refused, rather than made and squeezed (before term-28 it was
/// made: `arrange` gave the panes less than their least, down to a
/// cell). False if `pane` is not in `tab`. A window made smaller later
/// still squeezes them: a resize is not the terminal's to refuse.
pub fn split_fits(place: &Place, tabs: usize, tab: &Node, pane: usize, below: bool) -> bool {
    let mut split = tab.clone();
    // The new pane's number is never kept or drawn: any other will do.
    if !split.split(pane, usize::MAX, below) {
        return false;
    }
    let (_, area, least) = tab_area(place, tabs);
    let (width, height) = split.least(least);
    width <= area.width && height <= area.height
}

/// `place`'s cells in a pane of `width` x `height` pixels (K271): its
/// pad round them, as many as fit, at least one.
pub fn pane(place: &Place, width: u32, height: u32, max_columns: usize, max_rows: usize) -> Place {
    refit(&Place { content_width: width, content_height: height, ..*place }, place.cell_width, place.cell_height, max_columns, max_rows)
}

/// The word at `column` of `line` (K273: a double click): its first cell
/// and the one past its end. A word is letters and digits and what a
/// path, a name or an address holds (`-_.~/:@%+#=`), so that a double
/// click takes a path whole; None on anything else.
pub fn word_at(line: &[char], column: usize) -> Option<(usize, usize)> {
    let in_word = |c: char| c.is_alphanumeric() || "-_.~/:@%+#=".contains(c);
    if column >= line.len() || !in_word(line[column]) {
        return None;
    }
    let mut start = column;
    while start > 0 && in_word(line[start - 1]) {
        start -= 1;
    }
    let mut end = column + 1;
    while end < line.len() && in_word(line[end]) {
        end += 1;
    }
    Some((start, end))
}

/// How many rows a double click's word is looked for in, either side of
/// the row clicked (k273-wrap-word-1): a word as long as a long path
/// wrapped many times, and a bound on a click's work whatever a line's
/// length (a history line may go on for thousands of rows).
pub const WORD_ROWS: usize = 32;

/// The word under `column` of line `line` (K273, a double click) when a
/// line may go on in the next (k273-wrap-word-1): a path or an address
/// that the width wrapped is taken whole, not just its part on the row
/// clicked. `text(l)` gives line `l`'s characters and, if it goes on in
/// the next, how many of them are its text (`console::Grid::goes_on`);
/// lines are `0..lines`. The word's first cell and its last, each a
/// (line, column); None where `word_at` finds none. At most WORD_ROWS
/// rows either side are read.
pub fn word_across(line: usize, column: usize, lines: usize, text: impl Fn(usize) -> (alloc::vec::Vec<char>, Option<usize>)) -> Option<((usize, usize), (usize, usize))> {
    if line >= lines {
        return None;
    }
    // The first row of the logical line (or WORD_ROWS above).
    let mut first = line;
    while first > 0 && line - first < WORD_ROWS && text(first - 1).1.is_some() {
        first -= 1;
    }
    // Its text, row by row, each cell's place kept.
    let (mut chars, mut places) = (alloc::vec::Vec::new(), alloc::vec::Vec::new());
    let mut clicked = None;
    let mut l = first;
    while l < lines {
        let (row, goes_on) = text(l);
        let take = goes_on.unwrap_or(row.len()).min(row.len());
        if l == line {
            clicked = (column < take).then(|| chars.len() + column);
        }
        for (k, &c) in row[..take].iter().enumerate() {
            chars.push(c);
            places.push((l, k));
        }
        if goes_on.is_none() || l >= line + WORD_ROWS {
            break;
        }
        l += 1;
    }
    let (start, end) = word_at(&chars, clicked?)?;
    Some((places[start], places[end - 1]))
}

/// A way to move the keys between panes (term-9, K271: Ctrl+Shift and an
/// arrow).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// The pane the keys go to from `from` in `direction` (term-9, K271): of
/// `panes` (each pane and its part of the window, as `arrange` gives
/// them), one wholly on that side of `from`'s part - the nearest, and of
/// those the one sharing the most of `from`'s edge, then the first. None
/// at the window's edge, so the keys stay where they are.
pub fn neighbour(panes: &[(usize, gfx::Rect)], from: usize, direction: Direction) -> Option<usize> {
    let &(_, here) = panes.iter().find(|&&(p, _)| p == from)?;
    let (left, top) = (i64::from(here.x), i64::from(here.y));
    let (right, bottom) = (left + i64::from(here.width), top + i64::from(here.height));
    let overlap = |a0: i64, a1: i64, b0: i64, b1: i64| (a1.min(b1) - a0.max(b0)).max(0);
    panes
        .iter()
        .filter(|&&(p, _)| p != from)
        .filter_map(|&(p, there)| {
            let (l, t) = (i64::from(there.x), i64::from(there.y));
            let (r, b) = (l + i64::from(there.width), t + i64::from(there.height));
            // How far away along the way, and how much of the edge across.
            let (away, shared) = match direction {
                Direction::Right if l >= right => (l - right, overlap(top, bottom, t, b)),
                Direction::Left if r <= left => (left - r, overlap(top, bottom, t, b)),
                Direction::Down if t >= bottom => (t - bottom, overlap(left, right, l, r)),
                Direction::Up if b <= top => (top - b, overlap(left, right, l, r)),
                _ => return None,
            };
            // A pane beside this one but no part of it across (a corner
            // away) counts only after every one that shares an edge.
            Some(((shared == 0, away, -shared), p))
        })
        .min_by_key(|&(key, _)| key)
        .map(|(_, p)| p)
}

/// The line an underline or a bar cursor is drawn as (DECSCUSR,
/// term-27), inside a cell `cell_width` by `cell_height` pixels drawn
/// at `scale`: x, y, width and height from the cell's top-left. Two
/// pixels of the font thick (so two at scale 1, four at 2), as xterm's
/// and VTE's are about two of the screen's - never more than the cell,
/// never less than one pixel. The underline along the cell's bottom
/// rows, below where the bitmap font's own underline and the default
/// cursor's line are; the bar along its left columns, where the next
/// character typed goes.
pub fn cursor_line(bar: bool, cell_width: usize, cell_height: usize, scale: usize) -> (usize, usize, usize, usize) {
    let thick = 2 * scale.max(1);
    if bar {
        (0, 0, thick.min(cell_width).max(1), cell_height)
    } else {
        let thick = thick.min(cell_height).max(1);
        (0, cell_height.saturating_sub(thick), cell_width, thick)
    }
}

/// At most this many matches of the terminal's search are counted
/// (term-find-count-1, K274): a query that matches most of a long
/// history is counted no further, so no key typed in the find bar
/// waits on it. Three digits, as the bar shows them.
pub const FIND_COUNT_MAX: usize = 999;

/// What the find bar says after the query (term-find-count-1, K274):
/// "3 of 12" - the match found, counted from the newest, of all there
/// are in the screen and the history (`console::Grid::count`); "999+"
/// past FIND_COUNT_MAX (`more`); "?" for a place not known, the match
/// found being further back than the cap. "(not found)" when there is
/// none at all, and ", no more" when a search found none further that
/// way (`missed`) though there are some.
pub fn find_status(place: Option<usize>, total: usize, more: bool, missed: bool) -> alloc::string::String {
    use core::fmt::Write;
    let mut text = alloc::string::String::new();
    if total == 0 && !more {
        text.push_str("(not found)");
        return text;
    }
    match place {
        Some(place) => {
            let _ = write!(text, "{place} of ");
        }
        None => text.push_str("? of "),
    }
    let _ = write!(text, "{total}");
    if more {
        text.push('+');
    }
    if missed {
        text.push_str(", no more");
    }
    text
}

/// How long a blinking cursor (DECSCUSR's odd shapes, K269) is shown,
/// then hidden (k269-reports-1), in the terminal's ticks of 10 ms: half
/// a second each, as most terminals' default.
pub const BLINK_TICKS: u64 = 50;

/// Whether a blinking cursor is shown at `now`, having been shown since
/// `since` (the last key or output, which show it again at once, as
/// xterm does): on for BLINK_TICKS, off for BLINK_TICKS, and so on. A
/// `now` before `since` (a clock read in another order) is shown.
pub fn blink_shown(since: u64, now: u64) -> bool {
    (now.saturating_sub(since) / BLINK_TICKS).is_multiple_of(2)
}

/// When a blinking cursor shown since `since` next changes, after `now`.
pub fn blink_next(since: u64, now: u64) -> u64 {
    let periods = now.saturating_sub(since) / BLINK_TICKS + 1;
    since.saturating_add(periods.saturating_mul(BLINK_TICKS))
}

/// What happened to a grid's text while output was written into it
/// (k274-fold-1): read before and after, to keep the find bar's match on
/// the same text as the oldest lines of a full history are dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextMoved {
    /// `console::Grid::scrolls` before and after.
    pub scrolls: (u32, u32),
    /// `console::Grid::history_len` before and after.
    pub history: (usize, usize),
    /// `console::Grid::alternate` before and after.
    pub alternate: (bool, bool),
}

/// The search's found match (a line of `console::Grid::lines`, a
/// column) after output moved the text (k274-fold-1). Lines are counted
/// from the oldest kept: each row the main screen scrolled into a full
/// history drops the oldest, and every line's number falls by one. The
/// match is kept on its text as long as that text is kept; None if it
/// was dropped, or if what happened cannot be told (the history emptied
/// or wrapped again, the alternate screen in or out - scrolls there
/// push nothing into the history). Untrusted only as a grid's counts
/// are: any numbers give an answer, never a panic.
pub fn found_after_output(found: Option<(usize, usize)>, moved: TextMoved) -> Option<(usize, usize)> {
    let (line, column) = found?;
    let (before, after) = moved.history;
    if moved.alternate != (false, false) || after < before {
        return None;
    }
    let pushed = moved.scrolls.1.wrapping_sub(moved.scrolls.0) as usize;
    let dropped = pushed.saturating_sub(after - before);
    Some((line.checked_sub(dropped)?, column))
}

/// What a pane's shell is left with init under, in the terminal's hold
/// (k271-crash-1): "pane." and a number the terminal gives, never 0.
pub fn shell_name(id: u32) -> alloc::string::String {
    alloc::format!("pane.{id}")
}

/// The number a name in the terminal's hold is a pane's shell under, if
/// it is one: the hold's names are the terminal's own, but read from
/// another process (init), so any text gives an answer.
pub fn shell_id(name: &str) -> Option<u32> {
    let digits = name.strip_prefix("pane.")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|&id| id != 0)
}

/// The number the next pane's shell is left under: past every one held
/// (`held` from the hold, any order), so that a new one never takes the
/// name of a shell a crashed terminal left there; 1 with none. Past
/// u32::MAX, the smallest number not held.
pub fn next_shell(held: &[u32]) -> u32 {
    match held.iter().max() {
        None => 1,
        Some(&most) if most < u32::MAX => most + 1,
        Some(_) => (1..=u32::MAX).find(|id| !held.contains(id)).unwrap_or(1),
    }
}

/// A restarted terminal's kept panes and the shells left with init
/// (k271-crash-1): for each kept pane, in order (`kept`, the number its
/// shell was left under, as the kept header says), the number to take
/// its shell back by - or None, a new shell to ask for: the header named
/// none, or one not held (forgotten: its pane was closed after the text
/// was last written down). A number is given to one pane at most, the
/// first naming it (a header found after a crash may say anything). And
/// the held numbers no kept pane names, in order: shells the crashed
/// terminal left there after it last wrote its panes down, each given a
/// tab of its own.
pub fn shells_back(kept: &[Option<u32>], held: &[u32]) -> (alloc::vec::Vec<Option<u32>>, alloc::vec::Vec<u32>) {
    let mut left: alloc::vec::Vec<u32> = held.to_vec();
    left.sort_unstable();
    left.dedup();
    let back = kept
        .iter()
        .map(|&id| {
            let id = id.filter(|id| left.contains(id))?;
            left.retain(|&other| other != id);
            Some(id)
        })
        .collect();
    (back, left)
}

/// The kept panes' shells' numbers written into `out` (k271-crash-1, the
/// end of term's kept header): four bytes each, little-endian, 0 for a
/// pane with none or none there; as many as fit.
pub fn write_shells(out: &mut [u8], ids: &[Option<u32>]) {
    for (k, slot) in out.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        *slot = ids.get(k).copied().flatten().unwrap_or(0).to_le_bytes();
    }
}

/// Kept pane `k`'s shell's number (from 0), as `write_shells` wrote it:
/// None for 0, or past the bytes.
pub fn read_shell(bytes: &[u8], k: usize) -> Option<u32> {
    let word = bytes.get(4 * k..4 * k + 4)?;
    Some(u32::from_le_bytes([word[0], word[1], word[2], word[3]])).filter(|&id| id != 0)
}

/// A pane's line discipline as kept through a crash of the terminal
/// (K271, m8-small-1): its mode, and the line typed in it so far, not
/// yet sent - one byte (the mode, its top bit set: written), two of the
/// line's length (little-endian), then the line: `typed_size(line_max)` bytes in all, the rest zero. A
/// restarted terminal puts both back (`read_typed`), so a half-typed
/// command is still there to finish, and a program that asked for raw
/// keys still gets them. Before, every pane came back in the default
/// mode with an empty line, and a program in a raw mode had to ask
/// again.
pub const fn typed_size(line_max: usize) -> usize {
    3 + line_max
}

/// The mode byte's mark that `write_typed` wrote it: bytes all zero (a
/// pane never written down) read as nothing, not as a raw mode.
const WRITTEN: u8 = 0x80;

/// Writes `mode` (its top bit clear) and `line` into `out` as `read_typed` reads them; false
/// (and `out` all zero, which reads as nothing) if `out` is too small.
pub fn write_typed(out: &mut [u8], mode: u8, line: &[u8]) -> bool {
    out.fill(0);
    let Some(rest) = out.get_mut(3..3 + line.len()) else { return false };
    let Ok(length) = u16::try_from(line.len()) else { return false };
    rest.copy_from_slice(line);
    out[0] = WRITTEN | mode;
    out[1..3].copy_from_slice(&length.to_le_bytes());
    true
}

/// A kept pane's mode and half-typed line, as `write_typed` wrote them -
/// read untrusted, as init's memory after a crash may hold anything:
/// None unless the mode has only bits of `modes`, the line is at most
/// `line_max` bytes of printable UTF-8 (what the line discipline keeps
/// of what is typed: no control code, no DEL), and a mode without
/// `canonical` has no line (keys in a raw mode are sent at once).
pub fn read_typed(bytes: &[u8], line_max: usize, modes: u8, canonical: u8) -> Option<(u8, &str)> {
    let (&mode, rest) = bytes.split_first()?;
    let length = usize::from(u16::from_le_bytes([*rest.first()?, *rest.get(1)?]));
    if mode & WRITTEN == 0 {
        return None;
    }
    let mode = mode & !WRITTEN;
    if mode & !modes != 0 || length > line_max {
        return None;
    }
    let line = core::str::from_utf8(rest.get(2..2 + length)?).ok()?;
    if line.chars().any(char::is_control) || (mode & canonical == 0 && !line.is_empty()) {
        return None;
    }
    Some((mode, line))
}

#[cfg(test)]
mod typed {
    use super::{read_typed, typed_size, write_typed};
    use alloc::vec;

    const MODES: u8 = 15;
    const CANONICAL: u8 = 1;

    #[test]
    fn a_half_typed_line_and_its_mode_come_back_whole() {
        let mut out = vec![0u8; typed_size(256)];
        for (mode, line) in [(7u8, "make -j4 && ./run"), (7, ""), (6, ""), (15, "äöü 日本"), (1, &*"x".repeat(256))] {
            assert!(write_typed(&mut out, mode, line.as_bytes()));
            assert_eq!(read_typed(&out, 256, MODES, CANONICAL), Some((mode, line)), "{mode} {line:?}");
        }
        // Too long for the room: nothing written, nothing read.
        assert!(!write_typed(&mut out, 7, &[b'a'; 257]));
        assert_eq!(out, vec![0u8; typed_size(256)]);
        assert_eq!(read_typed(&out, 256, MODES, CANONICAL), None, "all zero: nothing, not a raw mode");
        assert_eq!(read_typed(&[0x87, 3, 0, b'a', b'b', b'c'], 2, MODES, CANONICAL), None, "past line_max");
    }

    #[test]
    fn what_a_crash_left_is_read_untrusted() {
        fn read(bytes: &[u8]) -> Option<(u8, &str)> {
            read_typed(bytes, 256, MODES, CANONICAL)
        }
        assert_eq!(read(&[]), None);
        assert_eq!(read(&[7]), None);
        assert_eq!(read(&[0x87, 0]), None);
        assert_eq!(read(&[0x87, 5, 0, b'a']), None, "the line cut short");
        assert_eq!(read(&[0x90, 0, 0]), None, "a mode bit not known");
        assert_eq!(read(&[0x07, 0, 0]), None, "the written mark missing");
        assert_eq!(read(&[0x86, 1, 0, b'a']), None, "a line in a raw mode");
        assert_eq!(read(&[0x87, 1, 0, 0x1b]), None, "an escape");
        assert_eq!(read(&[0x87, 2, 0, b'a', b'\n']), None, "a line's end");
        assert_eq!(read(&[0x87, 1, 0, 0x7f]), None, "DEL");
        assert_eq!(read(&[0x87, 2, 0, 0xc3, 0x28]), None, "not UTF-8");
        assert_eq!(read(&[0x87, 2, 0, 0xc2, 0x85]), None, "a C1 control");
        assert_eq!(read(&[0x87, 0xff, 0xff]), None, "a length past anything");
        assert_eq!(read(&[0x87, 2, 0, b'o', b'k', 0xAA]), Some((7, "ok")), "what follows the line is not read");
    }
}

/// The mark at the start of a pane's history kept with init
/// (small-term-1, K270): "TPH1", then the text's length (u32
/// little-endian), then the text - `console::Grid::kept_text`'s lines.
const HISTORY_MAGIC: &[u8; 4] = b"TPH1";
/// The history room's header: the mark and the length.
pub const HISTORY_HEADER: usize = 8;

/// Writes a pane's history into `room` (memory left with init): the mark
/// cleared first, `text` given the rest to fill (it returns how many
/// bytes it wrote), then the length and the mark - so a crash in the
/// middle leaves a room that reads as nothing, never half a history.
/// False (and nothing to read) if `room` has no room past the header
/// or `text` says it wrote more than it was given.
pub fn write_history(room: &mut [u8], text: impl FnOnce(&mut [u8]) -> usize) -> bool {
    if room.len() <= HISTORY_HEADER {
        if let Some(mark) = room.get_mut(..4) {
            mark.fill(0);
        }
        return false;
    }
    room[..4].fill(0);
    // The mark cleared before the text is touched, and set after it is
    // whole: never reordered or merged by the compiler (the reader is
    // another process, after this one has died).
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
    let rest = room.len() - HISTORY_HEADER;
    let length = text(&mut room[HISTORY_HEADER..]);
    let Some(length) = u32::try_from(length).ok().filter(|&length| length as usize <= rest) else { return false };
    room[4..8].copy_from_slice(&length.to_le_bytes());
    core::sync::atomic::compiler_fence(core::sync::atomic::Ordering::SeqCst);
    room[..4].copy_from_slice(HISTORY_MAGIC);
    true
}

/// Whether a pane's history room is to be written again at a save
/// (small-term-1): its pane's text changed since (output, a new size, a
/// shorter scrollback), or the room was last written for another pane
/// (`pane`: the pane's own number, never reused) or for none.
pub fn history_stale(changed: bool, written_for: Option<u64>, pane: u64) -> bool {
    changed || written_for != Some(pane)
}

/// Where a pane's slot (its newest text, small) goes on from its history
/// room (an older copy, longer, written less often: small-term-1): the
/// length of the room's part to put before the slot. The smallest line
/// start `p` of the room whose rest is how the slot begins - the longest
/// overlap; the room's whole length if none overlaps (the room, then the
/// slot: nothing lost, a gap between them possible). Both are whole
/// lines of `console::Grid::kept_text`, a line ending in CR LF, and a
/// line that goes on (wrapped) is one line in both, whatever the widths
/// they were written at.
pub fn history_overlap(room: &[u8], slot: &[u8]) -> usize {
    let first = room.len().saturating_sub(slot.len());
    (first..room.len()).find(|&p| (p == 0 || room[p - 1] == b'\n') && slot.starts_with(&room[p..])).unwrap_or(room.len())
}

/// The history rooms of panes no longer there (small-term-1): those past
/// the `kept` panes written down, of `slots`. Let go of at a save, so a
/// closed pane's text is not left with init.
pub fn histories_gone(kept: usize, slots: usize) -> core::ops::Range<usize> {
    kept.min(slots)..slots
}

/// A pane's history as `write_history` left it - read untrusted, as
/// memory a crashed terminal wrote: None without the mark, or with a
/// length past the room.
pub fn read_history(room: &[u8]) -> Option<&[u8]> {
    if room.get(..4)? != HISTORY_MAGIC {
        return None;
    }
    let length = u32::from_le_bytes(room.get(4..8)?.try_into().ok()?) as usize;
    room.get(HISTORY_HEADER..HISTORY_HEADER.checked_add(length)?)
}

/// The name in the terminal's hold of the memory pane `pane`'s history
/// is kept in (1 to the panes kept).
pub fn history_name(pane: usize) -> alloc::string::String {
    alloc::format!("history.{pane}")
}

#[cfg(test)]
mod history {
    use super::{histories_gone, history_name, history_overlap, history_stale, read_history, write_history, HISTORY_HEADER};
    use alloc::vec;

    #[test]
    fn the_newest_text_goes_on_from_the_older_copy_without_a_line_twice() {
        let join = |room: &str, slot: &str| {
            let p = history_overlap(room.as_bytes(), slot.as_bytes());
            alloc::format!("{}{}", &room[..p], slot)
        };
        // Written at the same save: the slot is the room's end.
        assert_eq!(join("a\r\nb\r\nc\r\n", "b\r\nc\r\n"), "a\r\nb\r\nc\r\n");
        // The room older: the slot goes on past it.
        assert_eq!(join("a\r\nb\r\nc\r\n", "b\r\nc\r\nd\r\ne"), "a\r\nb\r\nc\r\nd\r\ne");
        assert_eq!(join("a\r\nb\r\nc", "c and more\r\nd"), "a\r\nb\r\nc and more\r\nd", "a last line that went on");
        // Repeated lines: the longest overlap, so none is lost or doubled.
        assert_eq!(join("y\r\ny\r\ny\r\n", "y\r\ny\r\ny\r\nz\r\n"), "y\r\ny\r\ny\r\nz\r\n");
        assert_eq!(join("x\r\ny\r\ny\r\n", "y\r\ny\r\nz\r\n"), "x\r\ny\r\ny\r\nz\r\n");
        // Only at a line's start: "b" inside "ab" is not the slot's "b".
        assert_eq!(join("ab\r\n", "b\r\nc"), "ab\r\nb\r\nc");
        // No overlap (more came than the slot holds): both, whole.
        assert_eq!(join("a\r\nb\r\n", "x\r\ny\r\n"), "a\r\nb\r\nx\r\ny\r\n");
        // Empty either side.
        assert_eq!(join("", "x\r\n"), "x\r\n");
        assert_eq!(join("a\r\n", ""), "a\r\n");
        // A slot longer than the room, the room all in it.
        assert_eq!(join("b\r\n", "a\r\nb\r\nc\r\n"), "b\r\na\r\nb\r\nc\r\n", "the room is not the slot's start: both");
        assert_eq!(join("a\r\nb\r\n", "a\r\nb\r\nc\r\n"), "a\r\nb\r\nc\r\n");
    }

    #[test]
    fn a_room_is_written_again_only_when_its_text_may_differ() {
        assert!(!history_stale(false, Some(7), 7), "the same pane, nothing new: left as it is");
        assert!(history_stale(true, Some(7), 7), "its text changed");
        assert!(history_stale(false, Some(6), 7), "another pane's");
        assert!(history_stale(false, None, 7), "written for none (new, or come back from a crash)");
        assert_eq!(histories_gone(1, 3), 1..3, "one pane kept: the second and third rooms go");
        assert_eq!(histories_gone(3, 3), 3..3);
        assert_eq!(histories_gone(0, 3), 0..3);
        assert_eq!(histories_gone(5, 3), 3..3, "more panes than rooms: none go");
    }

    #[test]
    fn a_history_comes_back_whole() {
        let mut room = vec![0u8; 64];
        assert_eq!(read_history(&room), None, "zeroed memory: nothing");
        assert!(write_history(&mut room, |out| {
            out[..5].copy_from_slice(b"hello");
            5
        }));
        assert_eq!(read_history(&room), Some(&b"hello"[..]));
        // Filled to the last byte.
        assert!(write_history(&mut room, |out| {
            out.fill(b'x');
            out.len()
        }));
        assert_eq!(read_history(&room).map(<[u8]>::len), Some(64 - HISTORY_HEADER));
        // Empty is a history too (a pane cleared).
        assert!(write_history(&mut room, |_| 0));
        assert_eq!(read_history(&room), Some(&b""[..]));
        assert_eq!(history_name(2), "history.2");
    }

    #[test]
    fn a_crash_while_writing_leaves_nothing() {
        let mut room = vec![0u8; 64];
        assert!(write_history(&mut room, |out| {
            out[..3].copy_from_slice(b"old");
            3
        }));
        // What a crash in the middle of the next write leaves: the mark
        // already cleared.
        let mut seen = None;
        write_history(&mut room, |out| {
            seen = Some(out.len());
            0
        });
        assert_eq!(seen, Some(64 - HISTORY_HEADER));
        let mut cut = room.clone();
        assert!(!write_history(&mut cut, |_| 1000), "a length past the room is refused");
        assert_eq!(read_history(&cut), None, "a length past the room is not written");
        room[..4].fill(0);
        assert_eq!(read_history(&room), None);
    }

    #[test]
    fn what_a_crash_left_is_read_untrusted() {
        assert_eq!(read_history(&[]), None);
        assert_eq!(read_history(b"TPH1"), None, "no length");
        assert_eq!(read_history(b"TPH1\x03\x00\x00\x00ab"), None, "cut short");
        assert_eq!(read_history(b"TPH1\xff\xff\xff\xffab"), None, "a length past anything");
        assert_eq!(read_history(b"TPH2\x02\x00\x00\x00ab"), None, "another mark");
        assert_eq!(read_history(b"TPH1\x02\x00\x00\x00abc"), Some(&b"ab"[..]), "what follows is not read");
        // Rooms too small to hold anything.
        let mut small = vec![0xAAu8; HISTORY_HEADER];
        assert!(!write_history(&mut small, |_| 0));
        assert_eq!(&small[..4], &[0; 4]);
        assert!(!write_history(&mut [], |_| 0));
    }
}

#[cfg(test)]
mod shells {
    use super::{next_shell, read_shell, shell_id, shell_name, shells_back, write_shells};
    use alloc::vec;
    use alloc::vec::Vec;

    #[test]
    fn a_shell_is_named_by_a_number_and_read_back() {
        for id in [1, 7, 4_000_000_000] {
            assert_eq!(shell_id(&shell_name(id)), Some(id));
        }
        for name in ["pane.0", "pane.", "pane.x", "pane.-1", "pane.+3", "pane.99999999999", "window.3", "pane.3 ", ""] {
            assert_eq!(shell_id(name), None, "{name:?}");
        }
    }

    #[test]
    fn a_new_shell_never_takes_a_held_name() {
        assert_eq!(next_shell(&[]), 1);
        assert_eq!(next_shell(&[3, 9, 1]), 10);
        assert_eq!(next_shell(&[u32::MAX, 1, 2]), 3);
        let held = [u32::MAX, 5];
        assert!(!held.contains(&next_shell(&held)));
    }

    #[test]
    fn each_kept_pane_takes_its_own_shell_back_once() {
        // Panes 1-3 kept, their shells 4, 9 and 2 held, and 11 left by a
        // pane opened after the text was last written down.
        assert_eq!(shells_back(&[Some(4), Some(9), Some(2)], &[2, 4, 9, 11]), (vec![Some(4), Some(9), Some(2)], vec![11]));
        // A pane closed after it (its shell forgotten): a new shell for
        // it; a pane kept with no shell (no hold then): a new one too.
        assert_eq!(shells_back(&[Some(4), None, Some(7)], &[4]), (vec![Some(4), None, None], vec![]));
        // A header naming one shell twice (memory after a crash): the
        // first pane gets it, the second a new shell.
        assert_eq!(shells_back(&[Some(5), Some(5)], &[5, 5]), (vec![Some(5), None], vec![]));
        // Nothing kept: every held shell a tab of its own, in order.
        assert_eq!(shells_back(&[], &[8, 3]), (vec![], vec![3, 8]));
    }

    #[test]
    fn the_kept_numbers_are_written_and_read_whole() {
        let mut bytes = [0xAAu8; 12];
        write_shells(&mut bytes, &[Some(1), None, Some(0x0102_0304)]);
        assert_eq!(bytes, [1, 0, 0, 0, 0, 0, 0, 0, 4, 3, 2, 1]);
        let read: Vec<Option<u32>> = (0..4).map(|k| read_shell(&bytes, k)).collect();
        assert_eq!(read, vec![Some(1), None, Some(0x0102_0304), None]);
        // Fewer numbers than room: the rest 0. More: what fits.
        write_shells(&mut bytes, &[Some(9)]);
        assert_eq!((read_shell(&bytes, 0), read_shell(&bytes, 1), read_shell(&bytes, 2)), (Some(9), None, None));
        write_shells(&mut bytes[..4], &[Some(1), Some(2)]);
        assert_eq!(read_shell(&bytes, 0), Some(1));
        assert_eq!(read_shell(&bytes[..6], 1), None, "a number cut short is none");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_blinking_cursor_is_shown_half_the_time_from_the_last_key() {
        // k269-reports-1.
        use super::{blink_next, blink_shown, BLINK_TICKS};
        let since = 1000;
        assert!(blink_shown(since, since), "shown at once after a key");
        assert!(blink_shown(since, since + BLINK_TICKS - 1));
        assert!(!blink_shown(since, since + BLINK_TICKS), "then hidden");
        assert!(!blink_shown(since, since + 2 * BLINK_TICKS - 1));
        assert!(blink_shown(since, since + 2 * BLINK_TICKS), "then shown again");
        assert!(blink_shown(since, since - 5), "a clock read before the key: shown");
        assert_eq!(blink_next(since, since), since + BLINK_TICKS);
        assert_eq!(blink_next(since, since + BLINK_TICKS - 1), since + BLINK_TICKS);
        assert_eq!(blink_next(since, since + BLINK_TICKS), since + 2 * BLINK_TICKS, "strictly after now");
        assert_eq!(blink_next(since, 0), since + BLINK_TICKS);
        // Each change is where the phase flips.
        for now in since..since + 5 * BLINK_TICKS {
            let next = blink_next(since, now);
            assert!(next > now);
            assert_eq!(blink_shown(since, next - 1), blink_shown(since, now));
            assert_ne!(blink_shown(since, next), blink_shown(since, now));
        }
        assert_eq!(blink_next(u64::MAX - 3, u64::MAX), u64::MAX, "no overflow");
    }

    #[test]
    fn the_found_match_stays_on_its_text_as_output_arrives() {
        use super::{found_after_output, TextMoved};
        let moved = |scrolls: (u32, u32), history: (usize, usize)| TextMoved { scrolls, history, alternate: (false, false) };
        // History not full: every row scrolled is kept, no line moves.
        assert_eq!(found_after_output(Some((10, 3)), moved((5, 9), (100, 104))), Some((10, 3)));
        // Full: four rows in, four of the oldest out.
        assert_eq!(found_after_output(Some((10, 3)), moved((5, 9), (5000, 5000))), Some((6, 3)));
        // Two kept, then two dropped (the history filled on the way).
        assert_eq!(found_after_output(Some((10, 3)), moved((0, 4), (4998, 5000))), Some((8, 3)));
        // The match's own text dropped.
        assert_eq!(found_after_output(Some((3, 0)), moved((0, 4), (5000, 5000))), None);
        // The count wrapped round u32: still four.
        assert_eq!(found_after_output(Some((10, 3)), moved((u32::MAX - 1, 2), (5000, 5000))), Some((6, 3)));
        // Emptied (CSI 3 J) or wrapped again: not to be told.
        assert_eq!(found_after_output(Some((10, 3)), moved((0, 0), (5000, 12))), None);
        // The alternate screen: its scrolls push nothing.
        let full_screen = TextMoved { scrolls: (0, 50), history: (5000, 5000), alternate: (true, true) };
        assert_eq!(found_after_output(Some((100, 3)), full_screen), None);
        let left = TextMoved { alternate: (true, false), ..full_screen };
        assert_eq!(found_after_output(Some((100, 3)), left), None, "nor leaving it");
        assert_eq!(found_after_output(None, moved((0, 1), (1, 2))), None);
    }

    #[test]
    fn the_find_bar_says_which_match_of_how_many() {
        // term-find-count-1 (K274).
        assert_eq!(find_status(Some(3), 12, false, false), "3 of 12");
        assert_eq!(find_status(Some(1), 1, false, false), "1 of 1");
        assert_eq!(find_status(Some(2), FIND_COUNT_MAX, true, false), "2 of 999+", "capped");
        assert_eq!(find_status(None, FIND_COUNT_MAX, true, false), "? of 999+", "found past the cap");
        assert_eq!(find_status(None, 0, false, true), "(not found)");
        assert_eq!(find_status(None, 0, false, false), "(not found)");
        assert_eq!(find_status(Some(12), 12, false, true), "12 of 12, no more", "none further back");
    }

    #[test]
    fn the_cursors_lines_are_two_font_pixels_at_the_cells_edge() {
        // term-27: a bitmap cell at scale 2 is 16 by 20 pixels.
        assert_eq!(cursor_line(false, 16, 20, 2), (0, 16, 16, 4), "underline: the bottom rows");
        assert_eq!(cursor_line(true, 16, 20, 2), (0, 0, 4, 20), "bar: the left columns");
        assert_eq!(cursor_line(false, 8, 10, 1), (0, 8, 8, 2));
        assert_eq!(cursor_line(true, 8, 10, 0), (0, 0, 2, 10), "scale 0 taken as 1");
        // Never out of the cell, however small it is.
        assert_eq!(cursor_line(false, 1, 1, 4), (0, 0, 1, 1));
        assert_eq!(cursor_line(true, 1, 1, 4), (0, 0, 1, 1));
    }

    #[test]
    fn only_a_path_is_a_link_to_open() {
        use alloc::string::String;
        assert_eq!(link_path("/docs/a b.md"), Some(String::from("/docs/a b.md")));
        assert_eq!(link_path("file:///docs/a%20b.md"), Some(String::from("/docs/a b.md")));
        assert_eq!(link_path("FILE://localhost/x"), Some(String::from("/x")));
        for address in ["http://example.com/", "https:/x", "mailto:a@b", "file://elsewhere/x", "javascript:x", "docs/a", "-rf", "file:///a%0Ab", "file:///a%2", "file:///a%ff", "file://", "/a\u{7}b", "file:x/y"] {
            assert_eq!(link_path(address), None, "{address:?}");
        }
    }

    #[test]
    fn a_link_opens_on_the_second_ctrl_click_only() {
        use alloc::string::String;
        let mut armed = None;
        assert_eq!(link_click(&mut armed, "/a", true, 100), LinkClick::Shown);
        assert_eq!(link_click(&mut armed, "/a", true, 150), LinkClick::Open(String::from("/a")));
        // Once opened, the next is a first click again.
        assert_eq!(link_click(&mut armed, "/a", true, 160), LinkClick::Shown);
        // Too late, or another link between: shown again.
        assert_eq!(link_click(&mut armed, "/a", true, 160 + LINK_CONFIRM + 1), LinkClick::Shown);
        assert_eq!(link_click(&mut armed, "/b", true, 2000), LinkClick::Shown);
        assert_eq!(link_click(&mut armed, "/a", true, 2001), LinkClick::Shown);
        assert_eq!(link_click(&mut armed, "/a", true, 2002), LinkClick::Open(String::from("/a")));
        // Never opened, however often clicked: an address, or one changed.
        for _ in 0..3 {
            assert_eq!(link_click(&mut armed, "https://x/", true, 3000), LinkClick::NotAPath);
            assert_eq!(link_click(&mut armed, "/a", false, 3000), LinkClick::Altered);
        }
        assert_eq!(armed, None);
    }

    use super::*;

    #[test]
    fn the_keys_move_to_the_pane_that_way() {
        let place = Place { content_width: 800, content_height: 600, cell_width: 10, cell_height: 20, pad: 4, ..place_on(1024, 768).unwrap() };
        // 0 on the left; on the right 1 above 2; 2 split again: 2 | 3.
        let mut tab = Node::Pane(0);
        assert!(tab.split(0, 1, false));
        assert!(tab.split(1, 2, true));
        assert!(tab.split(2, 3, false));
        let panes = arrange(&place, 1, &tab).panes;
        use Direction::*;
        assert_eq!(neighbour(&panes, 0, Right), Some(1), "the right side's panes share as much of the edge: the first, the top one");
        assert_eq!(neighbour(&panes, 0, Left), None, "the window's edge");
        assert_eq!(neighbour(&panes, 1, Left), Some(0));
        assert_eq!(neighbour(&panes, 1, Down), Some(2), "both below share an edge as much: the first");
        assert_eq!(neighbour(&panes, 2, Up), Some(1));
        assert_eq!(neighbour(&panes, 3, Up), Some(1));
        assert_eq!(neighbour(&panes, 2, Right), Some(3));
        assert_eq!(neighbour(&panes, 3, Left), Some(2), "the nearest, not the far left half");
        assert_eq!(neighbour(&panes, 2, Left), Some(0));
        assert_eq!(neighbour(&panes, 3, Down), None);
        assert_eq!(neighbour(&panes, 9, Up), None, "a pane not shown");
        // One pane: nowhere to go.
        assert_eq!(neighbour(&arrange(&place, 1, &Node::Pane(0)).panes, 0, Right), None);
    }

    #[test]
    fn a_refused_split_says_why_in_plain_text() {
        // k271-notice-1: drawn by term as a link's address is, cell by
        // cell - so one line of printable ASCII, the least size named.
        for below in [false, true] {
            let notice = split_refused_notice(below);
            assert!(notice.chars().all(|c| c.is_ascii_graphic() || c == ' '), "{notice}");
            assert!(notice.contains(if below { "below" } else { "beside" }));
            assert!(notice.contains(&format!("{PANE_COLUMNS_MIN} columns and {PANE_ROWS_MIN} rows")));
            assert!(notice.contains("Ctrl+Shift+W"));
        }
        assert_ne!(split_refused_notice(false), split_refused_notice(true));
    }

    #[test]
    fn a_split_that_would_leave_a_pane_too_small_is_refused() {
        // term-28 (K271). Cells 10x20, pad 4: a pane's least is 8x2
        // cells and its pad, 88x48 pixels.
        let place = |width: u32, height: u32| Place { content_width: width, content_height: height, cell_width: 10, cell_height: 20, pad: 4, ..place_on(1024, 768).unwrap() };
        let all_kept = |place: &Place, tabs: usize, tab: &Node| arrange(place, tabs, tab).panes.iter().all(|(_, r)| r.width >= 88 && r.height >= 48);
        // Beside: four fit in 352 pixels, a fifth not; 351 holds three.
        let mut tab = Node::Pane(0);
        for new in 1..4 {
            assert!(split_fits(&place(352, 48), 1, &tab, new - 1, false));
            assert!(tab.split(new - 1, new, false));
        }
        assert!(all_kept(&place(352, 48), 1, &tab));
        assert!(!split_fits(&place(352, 48), 1, &tab, 3, false), "a fifth beside: 440 pixels wanted");
        assert!(!split_fits(&place(352, 48), 1, &tab, 0, true), "one below another: 96 rows of pixels wanted");
        assert!(split_fits(&place(352, 96), 1, &tab, 0, true));
        let mut three = Node::Pane(0);
        assert!(three.split(0, 1, false) && three.split(1, 2, false));
        assert!(!split_fits(&place(351, 48), 1, &three, 2, false), "four beside need 352");
        assert!(!split_fits(&place(351, 48), 1, &three, 0, false), "whichever of them is split");
        assert!(!split_fits(&place(800, 600), 1, &tab, 9, true), "a pane not in the tab");
        // The tabs' bar takes a row (24 pixels) from every tab's part.
        let mut two = Node::Pane(0);
        assert!(two.split(0, 1, true));
        assert!(split_fits(&place(200, 144), 1, &two, 1, true));
        assert!(!split_fits(&place(200, 144), 2, &two, 1, true), "120 rows of pixels under the bar, 144 wanted");
        assert!(split_fits(&place(200, 168), 2, &two, 1, true));
        // Nested: 0 | (1 over 2). Splitting 0 below needs no more width;
        // splitting 2 beside needs 88 more of the right half's, which
        // the line between 0 and the right half gives if it can.
        let mut nested = Node::Pane(0);
        assert!(nested.split(0, 1, false) && nested.split(1, 2, true));
        assert!(split_fits(&place(176, 96), 1, &nested, 0, true));
        assert!(!split_fits(&place(263, 96), 1, &nested, 2, false));
        assert!(split_fits(&place(264, 96), 1, &nested, 2, false));
        let mut wider = nested.clone();
        assert!(wider.split(2, 3, false));
        assert!(all_kept(&place(264, 96), 1, &wider), "the line moved to keep the left pane its least");
        // Whatever the window and however a tab is split, a split taken
        // leaves every pane its least, and one refused would not have.
        for width in (60..700).step_by(37) {
            for height in (30..420).step_by(23) {
                for tabs in 1..3 {
                    let place = place(width, height);
                    let mut tab = Node::Pane(0);
                    for new in 1..8 {
                        let panes = tab.panes();
                        let (pane, below) = (panes[(new * 5) % panes.len()], new % 3 == 0);
                        let mut split = tab.clone();
                        assert!(split.split(pane, new, below));
                        if split_fits(&place, tabs, &tab, pane, below) {
                            assert!(all_kept(&place, tabs, &split), "{width}x{height} {tabs} {split:?}");
                            tab = split;
                        } else {
                            assert!(!all_kept(&place, tabs, &split), "{width}x{height} {tabs} {split:?}: refused, but it fits");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn panes_split_again_either_way_and_close_up() {
        let place = Place { content_width: 800, content_height: 600, cell_width: 10, cell_height: 20, pad: 4, ..place_on(1024, 768).unwrap() };
        let mut tab = Node::Pane(0);
        assert!(tab.split(0, 1, false));
        assert!(tab.split(1, 2, true), "the right half split again, top and bottom");
        assert!(!tab.split(7, 3, true), "a pane not in the tab");
        assert_eq!(tab.panes(), [0, 1, 2]);
        let arranged = arrange(&place, 1, &tab);
        assert!(arranged.bar.is_none());
        assert_eq!(arranged.panes, [(0, gfx::Rect::new(0, 0, 400, 600)), (1, gfx::Rect::new(400, 0, 400, 300)), (2, gfx::Rect::new(400, 300, 400, 300))]);
        assert_eq!(arranged.lines.len(), 2);
        // Every pixel is one pane's, once.
        let area: u32 = arranged.panes.iter().map(|(_, r)| r.width * r.height).sum();
        assert_eq!(area, 800 * 600);
        // With two tabs, the bar takes a row.
        let arranged = arrange(&place, 2, &tab);
        assert_eq!(arranged.bar, Some(gfx::Rect::new(0, 0, 800, 24)));
        assert_eq!(arranged.panes[0].1, gfx::Rect::new(0, 24, 400, 576));
        // Closing the top right: the bottom right takes its place, and is
        // numbered one less.
        let tab = tab.without(1).unwrap();
        assert_eq!(tab, Node::Split { below: false, share: SHARE_EVEN, first: alloc::boxed::Box::new(Node::Pane(0)), second: alloc::boxed::Box::new(Node::Pane(1)) });
        assert_eq!(tab.clone().without(0), Some(Node::Pane(0)), "the other half, renumbered");
        assert_eq!(Node::Pane(3).without(3), None);
        assert_eq!(Node::Pane(3).without(1), Some(Node::Pane(2)));
        assert_eq!(tab.first(), 0);
    }

    #[test]
    fn high_contrast_wins_over_the_theme() {
        assert_eq!(palette(false, false), DARK);
        assert_eq!(palette(false, true), LIGHT);
        assert_eq!(palette(true, true), HIGH_CONTRAST);
        assert_eq!(palette(true, false), HIGH_CONTRAST);
        // Each readable: the text far from its background.
        for p in [DARK, LIGHT, HIGH_CONTRAST] {
            let light = |(r, g, b): (u8, u8, u8)| r as u32 + g as u32 + b as u32;
            assert!(light(p.text).abs_diff(light(p.background)) > 500, "{p:?}");
        }
        // The dark text is the colour the boot tests count.
        assert_eq!(DARK.text, (0xE0, 0xE8, 0xF0));
    }

    #[test]
    fn a_crashed_terminals_tabs_come_back_as_their_panes_do() {
        let mut tab = Node::Pane(0);
        tab.split(0, 1, false);
        tab.split(1, 2, true);
        assert_eq!(tab.clone().only_below(3), Some(tab.clone()));
        assert_eq!(tab.clone().only_below(2), Some(Node::Split { below: false, share: SHARE_EVEN, first: alloc::boxed::Box::new(Node::Pane(0)), second: alloc::boxed::Box::new(Node::Pane(1)) }));
        assert_eq!(Node::Pane(3).only_below(3), None);
    }

    #[test]
    fn a_tabs_shape_is_kept_as_bytes() {
        let mut tab = Node::Pane(1);
        tab.split(1, 2, true);
        tab.split(2, 3, false);
        let mut bytes = alloc::vec::Vec::new();
        tab.encode(&mut bytes);
        assert_eq!(bytes, b"UP\x01BP\x02P\x03");
        assert_eq!(Node::decode(&bytes), Some(tab));
        // Torn or made up: nothing, not a wrong shape.
        assert_eq!(Node::decode(b"UP\x01"), None);
        assert_eq!(Node::decode(b"P\x01P\x02"), None);
        assert_eq!(Node::decode(b"X"), None);
        assert_eq!(Node::decode(&[b'B'; 64]), None, "too deep");
    }

    #[test]
    fn one_tab_has_no_bar_and_panes_share_the_width() {
        let place = place_on(1024, 768).unwrap();
        let arranged = arrange(&place, 1, &Node::Pane(0));
        assert_eq!(arranged.bar, None);
        assert_eq!(arranged.panes, [(0, gfx::Rect::new(0, 0, 984, 632))]);
        let mut two = Node::Pane(0);
        two.split(0, 1, false);
        let arranged = arrange(&place, 2, &two);
        assert_eq!(arranged.bar, Some(gfx::Rect::new(0, 0, 984, 26)));
        assert_eq!(arranged.panes, [(0, gfx::Rect::new(0, 26, 492, 606)), (1, gfx::Rect::new(492, 26, 492, 606))]);
        let mut three = two.clone();
        three.split(1, 2, false);
        assert_eq!(arrange(&place, 1, &three).panes.iter().map(|(_, r)| r.width).sum::<u32>(), 984, "nothing lost to rounding");
        // A pane's cells: as many as fit in it with its pad.
        let half = pane(&place, 492, 606, 320, 120);
        assert_eq!((half.columns, half.rows), ((492 - 12) / 12, (606 - 12) / 20));
        assert_eq!(pane(&place, 1, 1, 320, 120).columns, 1);
    }

    #[test]
    fn a_splits_line_moves_and_every_pane_keeps_its_least() {
        // Cells 12 x 20 with a pad of 6: a pane's least is 8 columns and
        // 2 rows with its pad, 108 x 52 pixels.
        let place = place_on(1024, 768).unwrap();
        let (least_w, least_h) = ((PANE_COLUMNS_MIN * 12 + 12) as u32, (PANE_ROWS_MIN * 20 + 12) as u32);
        // 0 | (1 above 2): split 0 beside, split 1 below.
        let mut tab = Node::Pane(0);
        tab.split(0, 1, false);
        tab.split(1, 2, true);
        assert_eq!(tab.split_of(0, false), Some(0));
        assert_eq!(tab.split_of(2, false), Some(0), "pane 2's only line across is the outer one");
        assert_eq!(tab.split_of(2, true), Some(1));
        assert_eq!(tab.split_of(0, true), None, "pane 0 has no line above or below it");
        assert_eq!(tab.split_of(7, false), None);
        let arranged = arrange(&place, 1, &tab);
        assert_eq!(arranged.splits.len(), 2);
        let outer = arranged.splits[0];
        assert_eq!((outer.split, outer.below, outer.size(), outer.least, outer.most), (0, false, 492, least_w, 984 - least_w));
        // A share a quarter of the way: the first half a quarter wide.
        assert!(tab.set_share(0, 25));
        assert_eq!(arrange(&place, 1, &tab).panes[0].1.width, 246);
        // Moved too far either way, by a drag: kept to the least, never 0.
        let (share, size) = outer.share_for(-500).unwrap();
        assert_eq!(size, least_w);
        assert!(tab.set_share(0, share));
        let arranged = arrange(&place, 1, &tab);
        assert!(arranged.panes.iter().all(|(_, r)| r.width >= least_w && r.height >= least_h), "{:?}", arranged.panes);
        assert_eq!(pane(&place, arranged.panes[0].1.width, arranged.panes[0].1.height, 320, 120).columns, PANE_COLUMNS_MIN);
        let (share, size) = outer.share_for(5000).unwrap();
        assert!(size <= 984 - least_w && size + 984 / 100 >= 984 - least_w, "{size}: as far as a whole per cent goes");
        assert!(tab.set_share(0, share));
        let arranged = arrange(&place, 1, &tab);
        assert_eq!(arranged.panes[0].1.width, size, "the size it said");
        assert!(arranged.panes.iter().all(|(_, r)| r.width >= least_w), "{:?}", arranged.panes);
        assert_eq!(arranged.panes.iter().filter(|(p, _)| *p != 2).map(|(_, r)| r.width).sum::<u32>(), 984, "nothing lost");
        // A share stored past the least (as a crash's kept shape, or a
        // window made smaller since) is still kept to it by `arrange`.
        assert!(tab.set_share(1, SHARE_MAX));
        let arranged = arrange(&place, 1, &tab);
        assert_eq!(arranged.panes[2].1.height, least_h, "the lower half keeps two rows");
        // Nested beside: the outer line keeps room for both inner panes.
        let mut row = Node::Pane(0);
        row.split(0, 1, false);
        row.split(1, 2, false);
        assert_eq!(arrange(&place, 1, &row).splits[0].most, 984 - 2 * least_w);
        // A part too small for both halves: the line does not move.
        let tiny = Place { content_width: 150, ..place };
        let d = arrange(&tiny, 1, &row).splits[0];
        assert!(d.least > d.most);
        assert_eq!(d.share_for(10), None);
        assert!(!tab.set_share(9, 30), "no such split");
    }

    #[test]
    fn a_moved_split_is_kept_as_bytes_and_an_even_one_as_before() {
        let mut tab = Node::Pane(1);
        tab.split(1, 2, true);
        tab.split(2, 3, false);
        tab.set_share(1, 30);
        let mut bytes = alloc::vec::Vec::new();
        tab.encode(&mut bytes);
        assert_eq!(bytes, b"UP\x01b\x1eP\x02P\x03");
        assert_eq!(Node::decode(&bytes), Some(tab));
        assert_eq!(Node::decode(b"b\x00P\x01P\x02"), None, "a share of 0");
        assert_eq!(Node::decode(b"u\x64P\x01P\x02"), None, "a share of 100");
        assert_eq!(Node::decode(b"bP\x01P\x02"), None, "no share");
    }

    #[test]
    fn a_line_is_grabbed_near_it() {
        let place = place_on(1024, 768).unwrap();
        let mut tab = Node::Pane(0);
        tab.split(0, 1, false);
        let d = arrange(&place, 1, &tab).splits[0];
        assert!(d.near(492, 100, 4) && d.near(488, 100, 4) && d.near(496, 0, 4));
        assert!(!d.near(487, 100, 4) && !d.near(492, 632, 4));
    }

    #[test]
    fn a_double_click_takes_a_word_or_a_path() {
        let line: Vec<char> = "ls -l /bin/ls; echo a_b".chars().collect();
        assert_eq!(word_at(&line, 0), Some((0, 2)));
        assert_eq!(word_at(&line, 4), Some((3, 5)));
        assert_eq!(word_at(&line, 8), Some((6, 13)), "a path whole");
        assert_eq!(word_at(&line, 13), None, "the semicolon");
        assert_eq!(word_at(&line, 2), None, "a blank");
        assert_eq!(word_at(&line, 22), Some((20, 23)));
        assert_eq!(word_at(&line, 99), None);
    }

    #[test]
    fn a_double_click_takes_a_word_across_a_wrapped_line() {
        // k273-wrap-word-1: a path the width wrapped over three rows of
        // 8, clicked on any of them, is taken whole; the rows' own ends
        // still end a word.
        use super::{word_across, WORD_ROWS};
        use alloc::vec::Vec;
        let rows = ["ls /usr/", "local/sh", "are/x a", "next", "b"];
        let goes = [Some(8), Some(8), None, None, None];
        let text = |l: usize| -> (Vec<char>, Option<usize>) { (rows[l].chars().chain(core::iter::repeat(' ')).take(8).collect(), goes[l]) };
        let whole = Some(((0, 3), (2, 4)));
        assert_eq!(word_across(0, 5, 5, text), whole, "on its first row");
        assert_eq!(word_across(1, 0, 5, text), whole, "on the row between");
        assert_eq!(word_across(2, 2, 5, text), whole, "on its last row");
        assert_eq!(word_across(0, 0, 5, text), Some(((0, 0), (0, 1))), "a word on one row");
        assert_eq!(word_across(2, 6, 5, text), Some(((2, 6), (2, 6))));
        assert_eq!(word_across(3, 0, 5, text), Some(((3, 0), (3, 3))), "a line that ends ends its word: not joined to the next");
        assert_eq!(word_across(2, 5, 5, text), None, "a blank");
        assert_eq!(word_across(9, 0, 5, text), None, "no such line");
        // A line that ends exactly at the edge is not joined to the next.
        let goes = [None, None];
        let text = |l: usize| -> (Vec<char>, Option<usize>) { (["abcdefgh", "ijk"][l].chars().chain(core::iter::repeat(' ')).take(8).collect(), goes[l]) };
        assert_eq!(word_across(0, 7, 2, text), Some(((0, 0), (0, 7))));
        assert_eq!(word_across(1, 0, 2, text), Some(((1, 0), (1, 2))));
        // A wrapped row's text is what its mark says: past it (a wide
        // character's padding), nothing to click.
        let goes = [Some(6), None];
        let text = |l: usize| -> (Vec<char>, Option<usize>) { (["abcdef  ", "gh"][l].chars().chain(core::iter::repeat(' ')).take(8).collect(), goes[l]) };
        assert_eq!(word_across(0, 7, 2, text), None);
        assert_eq!(word_across(1, 1, 2, text), Some(((0, 0), (1, 1))));
        // A line going on for ever: read WORD_ROWS rows either side.
        let text = |_: usize| -> (Vec<char>, Option<usize>) { (alloc::vec!['x'; 8], Some(8)) };
        let lines = 10 * WORD_ROWS;
        let middle = 5 * WORD_ROWS;
        assert_eq!(word_across(middle, 3, lines, text), Some(((middle - WORD_ROWS, 0), (middle + WORD_ROWS, 7))));
    }

    #[test]
    fn each_panes_directory_has_a_setting_of_its_own() {
        // term-18: a name each, short enough for any pane a terminal has
        // (a setting's name is at most 64 bytes).
        assert_eq!(directory_setting(0), "terminal.directory.0");
        assert_eq!(directory_setting(15), "terminal.directory.15");
        assert!(directory_setting(usize::MAX).len() <= 64);
        assert!(directory_setting(3).starts_with("terminal."), "under the terminal's prefix, beside the layout");
    }

    #[test]
    fn a_kept_layout_is_read_whatever_the_file_holds() {
        // term-15: the layout setting written and read back, and any
        // text refused with a reason - never a panic.
        let split = |below, share, a, b| Node::Split { below, share, first: alloc::boxed::Box::new(a), second: alloc::boxed::Box::new(b) };
        let tabs = alloc::vec![split(false, 30, Node::Pane(0), split(true, 50, Node::Pane(1), Node::Pane(2))), Node::Pane(3)];
        let text = layout_setting(&tabs, 1, 256).unwrap();
        assert!(text.starts_with("1:"), "{text}");
        assert_eq!(read_layout(&text, 4), Ok((tabs.clone(), 1)));
        assert_eq!(read_layout(&layout_setting(&[Node::Pane(0)], 0, 256).unwrap(), 4), Ok((alloc::vec![Node::Pane(0)], 0)));
        // Two tabs, the second shown: what gui-test looks for.
        assert_eq!(layout_setting(&[Node::Pane(0), Node::Pane(1)], 1, 256).as_deref(), Some("1:5000,5001"));
        // What gui-test's third boot puts on the disk: two tabs, the
        // second panes 1 and 2 side by side, shown.
        let (tabs, current) = read_layout("1:5000,4250015002", 4).unwrap();
        assert_eq!((tabs.len(), current, tabs.iter().map(|t| t.panes().len()).sum::<usize>()), (2, 1, 3));
        assert_eq!(layout_setting(&tabs, current, 256).as_deref(), Some("1:5000,4250015002"), "and written back as it was read");
        // Too long for a setting: not kept.
        assert_eq!(layout_setting(&tabs, 1, 8), None);
        // Fewer panes allowed than it names.
        assert!(read_layout(&text, 3).is_err());
        let bad = [
            "", ":", "0", "x:00", "-1:00", "1:00", "0:", "0:0", "0:zz", "0:00,", "0:00,00", "0:01",
            "9999999999999999999999:00", "0:ffffffffffffffff", "0:\u{1b}[31m", "0:00\u{0}",
        ];
        for text in bad {
            assert!(read_layout(text, 4).is_err(), "{text:?} was taken");
        }
        // Every byte string of a few bytes, as hex: taken or refused,
        // never a panic, and what is taken names its panes once each.
        for a in 0..=255u8 {
            for b in [0u8, 1, 2, 3, 50, 98, 99, 100, 255] {
                let text = alloc::format!("0:{a:02x}{b:02x}00010002");
                if let Ok((tabs, _)) = read_layout(&text, 4) {
                    let mut all: alloc::vec::Vec<usize> = tabs.iter().flat_map(Node::panes).collect();
                    all.sort_unstable();
                    assert_eq!(all, (0..all.len()).collect::<alloc::vec::Vec<_>>());
                }
            }
        }
    }

    #[test]
    fn the_scrollback_setting_is_read_never_refused() {
        // k270-more-1: MiB a pane, 0 for none; past the most, the most;
        // anything else, the default.
        assert_eq!(read_scrollback("8"), (8 << 20, None));
        assert_eq!(read_scrollback(" 0\n"), (0, None));
        assert_eq!(read_scrollback("256"), (256 << 20, None));
        assert_eq!(read_scrollback("257").0, 256 << 20);
        assert_eq!(read_scrollback("99999999999999999999999999").0, 256 << 20);
        assert!(read_scrollback("257").1.is_some());
        for bad in ["", "-1", "8M", "eight", "1.5"] {
            assert_eq!(read_scrollback(bad), (SCROLLBACK_DEFAULT_MIB << 20, Some("not a number of MiB: the default")), "{bad:?}");
        }
    }

    #[test]
    fn a_kept_zoom_is_read_whatever_the_file_holds() {
        // term-13: the setting is untrusted - every value gives a face.
        assert_eq!(read_zoom("bitmap"), ZoomRead::Kept(Face::Bitmap));
        assert_eq!(read_zoom("20"), ZoomRead::Kept(Face::Vector(20)));
        assert_eq!(read_zoom(" 13\n"), ZoomRead::Kept(Face::Vector(13)), "between the steps: kept, Ctrl+plus goes on from it");
        assert_eq!(read_zoom("10"), ZoomRead::Kept(Face::Vector(10)));
        assert_eq!(read_zoom("48"), ZoomRead::Kept(Face::Vector(48)));
        assert_eq!(read_zoom("9"), ZoomRead::Clamped(Face::Vector(10)));
        assert_eq!(read_zoom("0"), ZoomRead::Clamped(Face::Vector(10)));
        assert_eq!(read_zoom("49"), ZoomRead::Clamped(Face::Vector(48)));
        assert_eq!(read_zoom("99999999999999999999999"), ZoomRead::Clamped(Face::Vector(48)));
        for bad in ["", " ", "-3", "+20", "20px", "2 0", "0x14", "Bitmap", "20.5", "\u{1b}[31m", "ß"] {
            assert!(matches!(read_zoom(bad), ZoomRead::Refused(_)), "{bad:?}");
        }
        // What is written reads back as itself.
        for face in core::iter::once(Face::Bitmap).chain(ZOOM_SIZES.iter().map(|&size| Face::Vector(size))) {
            assert_eq!(read_zoom(&zoom_setting(face)), ZoomRead::Kept(face));
        }
        // Every clamped or kept size makes a sane place.
        let place = place(1024, 768, 5, 8, 160, 60).unwrap();
        for text in ["0", "10", "48", "4294967295"] {
            let (ZoomRead::Kept(face) | ZoomRead::Clamped(face)) = read_zoom(text) else { panic!() };
            let zoomed = zoomed(&place, face, (5, 8), 160, 60);
            assert!(zoomed.columns >= 1 && zoomed.rows >= 1 && zoomed.columns <= 160 && zoomed.rows <= 60);
        }
    }

    #[test]
    fn zoom_steps_through_the_sizes_and_stops_at_the_ends() {
        // The bitmap font at scale 2 is 19 pixels per em: one step up is
        // 20, one down 18.
        assert_eq!(zoom(Face::Bitmap, 2, 1), Face::Vector(20));
        assert_eq!(zoom(Face::Bitmap, 2, -1), Face::Vector(18));
        assert_eq!(zoom(Face::Vector(20), 2, 1), Face::Vector(22));
        assert_eq!(zoom(Face::Vector(48), 2, 1), Face::Vector(48));
        assert_eq!(zoom(Face::Vector(10), 2, -1), Face::Vector(10));
        assert_eq!(zoom(Face::Vector(30), 1, 0), Face::Bitmap);
        // Up then down is where it was, between the ends.
        for &size in &ZOOM_SIZES[1..ZOOM_SIZES.len() - 1] {
            assert_eq!(zoom(zoom(Face::Vector(size), 1, 1), 1, -1), Face::Vector(size));
        }
    }

    #[test]
    fn a_mono_cell_is_dejavus_advance_and_line() {
        // DejaVu Sans Mono: 1233 units across, 1901 up and 483 down, of
        // 2048 to an em.
        let (width, height, baseline) = mono_cell(20);
        assert_eq!((width, baseline), (12, 19));
        assert_eq!(height, 19 + 5 + 1);
        for size in ZOOM_SIZES {
            let (w, h, b) = mono_cell(size);
            assert!(w >= 6 && h > b && b > 0, "{size}: {w}x{h}, baseline {b}");
        }
    }

    #[test]
    fn a_zoomed_place_keeps_its_window() {
        let place = place_on(1024, 768).unwrap();
        let (w, h, _) = mono_cell(28);
        let refitted = refit(&place, w, h, 160, 60);
        assert_eq!((refitted.content_width, refitted.content_height, refitted.pad), (place.content_width, place.content_height, place.pad));
        assert_eq!(refitted.columns, (984 - 12) / w);
        assert_eq!(refitted.rows, (632 - 12) / h);
        // `zoomed` picks the face's cells; back to the bitmap font is where
        // it started.
        let vector = zoomed(&place, Face::Vector(28), (5, 8), 160, 60);
        assert_eq!((vector.cell_width, vector.cell_height, vector.face), (w, h, Face::Vector(28)));
        assert_eq!(zoomed(&vector, Face::Bitmap, (5, 8), 160, 60), place);
        // Never no cell, never more than the grid holds.
        assert_eq!((refit(&place, 5000, 5000, 160, 60).columns, refit(&place, 5000, 5000, 160, 60).rows), (1, 1));
        assert_eq!(refit(&place, 1, 1, 160, 60).columns, 160);
    }

    #[test]
    fn a_kept_size_too_big_for_the_window_starts_smaller() {
        let glyph = (5, 8);
        let grid = |place: &Place, face: Face| {
            let at = zoomed(place, face, glyph, 160, 60);
            (at.columns, at.rows)
        };
        // A big screen: every size fits, kept as it was.
        let big = place_on(1920, 1080).unwrap();
        for size in ZOOM_SIZES {
            assert_eq!(fitting(&big, Face::Vector(size), glyph, 160, 60), Face::Vector(size), "{size} on 1920x1080");
        }
        assert_eq!(fitting(&big, Face::Bitmap, glyph, 160, 60), Face::Bitmap);
        // A small screen: 48 leaves too little; the largest that fits is
        // chosen, and the next size up does not fit.
        let small = place_on(640, 480).unwrap();
        let (c, r) = grid(&small, Face::Vector(48));
        assert!(c < FIT_COLUMNS || r < FIT_ROWS, "48 px must not fit 640x480: {c}x{r}");
        let Face::Vector(chosen) = fitting(&small, Face::Vector(48), glyph, 160, 60) else { panic!("a vector size fits 640x480") };
        assert!(chosen < 48);
        let (c, r) = grid(&small, Face::Vector(chosen));
        assert!(c >= FIT_COLUMNS && r >= FIT_ROWS, "{chosen}: {c}x{r}");
        let up = ZOOM_SIZES.iter().copied().find(|&size| size > chosen).unwrap();
        let (c, r) = grid(&small, Face::Vector(up));
        assert!(c < FIT_COLUMNS || r < FIT_ROWS, "{up} should not fit: {c}x{r}");
        // A size that fits is never made smaller.
        assert_eq!(fitting(&small, Face::Vector(10), glyph, 160, 60), Face::Vector(10));
        // A window smaller than the least: no more is asked than the
        // bitmap font gives; if no vector size gives that, the bitmap font.
        let tiny = window(12, 3, 5, 8, 1);
        let (bc, br) = grid(&tiny, Face::Bitmap);
        assert!(bc < FIT_COLUMNS && br < FIT_ROWS);
        let started = fitting(&tiny, Face::Vector(48), glyph, 160, 60);
        let (c, r) = grid(&tiny, started);
        assert!(c >= bc && r >= br, "{started:?}: {c}x{r} against the bitmap's {bc}x{br}");
        assert_eq!(started, Face::Bitmap, "at scale 1 no vector size is as small as the 5x8 font");
    }

    fn link(text: &str, column: usize) -> Option<(String, Link)> {
        let line: Vec<char> = text.chars().collect();
        link_at(&line, column).map(|(start, end, kind)| (line[start..end].iter().collect(), kind))
    }

    #[test]
    fn links_are_found_where_they_are_clicked() {
        let text = "see https://example.org/a?b=1. or /bin/ls, (file:///etc/x) /";
        assert_eq!(link(text, 10), Some(("https://example.org/a?b=1".into(), Link::Url)));
        assert_eq!(link(text, 4), link(text, 28));
        assert_eq!(link(text, 37), Some(("/bin/ls".into(), Link::Path)));
        assert_eq!(link(text, 46), Some(("file:///etc/x".into(), Link::Url)));
        // Not a link: a plain word, a blank, a lone '/', past the end.
        assert_eq!(link(text, 0), None);
        assert_eq!(link(text, 3), None);
        assert_eq!(link(text, text.len() - 1), None);
        assert_eq!(link(text, 500), None);
        // The comma after the path is not the path's; a bracket opened in
        // it is.
        assert_eq!(link("a /x/(1)", 3), Some(("/x/(1)".into(), Link::Path)));
        assert_eq!(link("prefix:http://h", 0), None);
        assert_eq!(link("prefix:http://h", 9), Some(("http://h".into(), Link::Url)));
    }

    #[test]
    fn the_clipboard_is_written_only_when_allowed_and_tabs_show_titles() {
        // term-17: off unless exactly "allow".
        assert!(clipboard_write_allowed(Some("allow")));
        assert!(clipboard_write_allowed(Some(" allow ")));
        for no in [None, Some(""), Some("yes"), Some("Allow"), Some("allow,always"), Some("1"), Some("deny")] {
            assert!(!clipboard_write_allowed(no), "{no:?}");
        }
        assert_eq!(tab_label(1, None, false, false, 8), " 1:shell");
        assert_eq!(tab_label(2, None, true, false, 10), " 2:split  ");
        assert_eq!(tab_label(3, Some("make -j4 all"), false, false, 8), " 3:make ");
        assert_eq!(tab_label(4, Some("   "), false, false, 8), " 4:shell");
        assert_eq!(tab_label(5, Some("中文中文"), false, false, 8), " 5:中文 ", "wide characters cut whole");
        assert_eq!(tab_label(1, Some("x"), false, false, 8).chars().count(), 8);
        // term-tabs-1: a tab with output not yet seen - the mark in the
        // space before the number, the width the same, cut the same.
        assert_eq!(tab_label(2, Some("make"), false, true, 8), "+2:make ");
        assert_eq!(tab_label(3, Some("make -j4 all"), false, true, 8), "+3:make ");
        assert_eq!(tab_label(12, None, true, true, 4), "+12:");
        // A wide character cut whole the same way, marked or not: the two
        // labels differ only in their first character.
        let (plain, marked) = (tab_label(7, Some("中文中文"), false, false, 8), tab_label(7, Some("中文中文"), false, true, 8));
        assert_eq!(plain, " 7:中文 ");
        assert_eq!(marked, "+7:中文 ");
    }

    #[test]
    fn a_clicked_path_opens_with_its_place_as_separate_arguments() {
        // edit-3. The files: /src/a.rs, /pics/x.png, /pics (a directory),
        // and one whose own name ends in ":3".
        let kind = |path: &str| match path {
            "/src/a.rs" | "/pics/x.png" | "/odd:3" | "/x;rm -rf $(echo y)" => Ok(false),
            "/pics" => Ok(true),
            _ => Err("not found"),
        };
        let args = |v: &[&str]| v.iter().map(|s| String::from(*s)).collect::<Vec<_>>();
        assert_eq!(open_link("/src/a.rs", kind), Ok(("edit", args(&["/src/a.rs"]))));
        assert_eq!(open_link("/src/a.rs:12:5", kind), Ok(("edit", args(&["+12:5", "/src/a.rs"]))));
        assert_eq!(open_link("/src/a.rs:12", kind), Ok(("edit", args(&["+12", "/src/a.rs"]))));
        assert_eq!(open_link("/odd:3", kind), Ok(("edit", args(&["/odd:3"]))), "a file so named is itself");
        assert_eq!(open_link("/pics/x.png:4", kind), Ok(("view", args(&["/pics/x.png"]))));
        assert_eq!(open_link("/pics:4", kind), Ok(("fileman", args(&["/pics"]))));
        assert_eq!(open_link("/nowhere:4", kind), Err(NotOpened::Missing("not found")));
        // What a program wrote, whatever it holds, is one argument: the
        // shell's language never reads it, so `;` and `$(...)` are
        // letters of a name.
        assert_eq!(open_link("/x;rm -rf $(echo y)", kind), Ok(("edit", args(&["/x;rm -rf $(echo y)"]))));
        assert_eq!(open_link("/x;rm -rf $(echo y):2", kind), Ok(("edit", args(&["+2", "/x;rm -rf $(echo y)"]))));
        assert_eq!(open_link("/a;b", kind), Err(NotOpened::Missing("not found")));
        // A control character: refused before anything is looked up.
        for bad in ["/src/a.rs\n:12", "/src/a.rs\nrm x", "/a\x1b[2J", "/a\r", "/a\u{85}"] {
            assert_eq!(open_link(bad, |_| -> Result<bool, &str> { panic!("looked up") }), Err(NotOpened::Control), "{bad:?}");
        }
        // Not starting with '/': never opened, never an option or a
        // place for the program - not even looked up.
        for bad in ["-x:3", "-x", "--help", "+3", "+3:1", "./a.c:3", "a.c:3", "", "~/a"] {
            assert_eq!(open_link(bad, |_| -> Result<bool, &str> { panic!("looked up") }), Err(NotOpened::NotAbsolute), "{bad:?}");
        }
        // Every argument made: the place (made here, '+' and digits),
        // then the path, starting with '/'.
        if let Ok((_, arguments)) = open_link("/src/a.rs:12:5", kind) {
            assert!(arguments.last().is_some_and(|path| path.starts_with('/')));
            assert!(arguments[..arguments.len() - 1].iter().all(|a| a.starts_with('+') && a[1..].bytes().all(|b| b.is_ascii_digit() || b == b':')));
        }
        // link_at finds no path that does not start with '/'.
        assert_eq!(link("see -x:3 here", 5), None);
        assert_eq!(link("see ./a.c:3 here", 6), None);
        // And link_at keeps the place, not the colon a sentence puts after.
        assert_eq!(link("error at /src/a.rs:12:5: no", 10), Some(("/src/a.rs:12:5".into(), Link::Path)));
    }

    #[test]
    fn an_extra_terminal_has_the_first_ones_cells() {
        let first = place_on(1024, 768).unwrap();
        let extra = window(64, 20, 5, 8, first.scale);
        assert_eq!((extra.cell_width, extra.cell_height, extra.pad), (first.cell_width, first.cell_height, first.pad));
        assert_eq!((extra.columns, extra.rows), (64, 20));
        assert_eq!((extra.content_width, extra.content_height), (64 * 12 + 12, 20 * 20 + 12));
    }

    /// The console crate's font, and its grid's limits.
    fn place_on(width: u32, height: u32) -> Option<Place> {
        place(width, height, 5, 8, 160, 60)
    }

    #[test]
    fn the_terminal_on_qemus_screens_is_where_it_always_was() {
        // The numbers the display worked out itself before K115, as its
        // boot logs say ("console 81x31", "window 1 "terminal" opened,
        // 984x632 at (19, 80)"): the gui tests click and drag the
        // terminal by them. 1024x768 is the PC's screen in the tests;
        // 1280x800 is the other one the logs show.
        let place = place_on(1024, 768).unwrap();
        assert_eq!((place.scale, place.cell_width, place.cell_height, place.pad), (2, 12, 20, 6));
        assert_eq!((place.columns, place.rows), (81, 31));
        assert_eq!((place.content_width, place.content_height), (984, 632));
        assert_eq!((place.frame_x, place.frame_y), (19, 80));
        let place = place_on(1280, 800).unwrap();
        assert_eq!((place.columns, place.rows), (102, 33));
        assert_eq!((place.content_width, place.content_height), (1236, 672));
        assert_eq!((place.frame_x, place.frame_y), (21, 82));
    }

    #[test]
    fn a_small_screen_has_small_cells() {
        let place = place_on(640, 480).unwrap();
        assert_eq!(place.scale, 1);
        assert_eq!((place.cell_width, place.cell_height), (6, 10));
        // The frame fits on the screen, below the band.
        assert!(place.frame_x >= 0 && place.frame_x as u32 + place.content_width + 2 * BORDER <= 640);
        assert!(place.frame_y as u32 >= band_end(480));
        assert!(place.frame_y as u32 + TITLE_HEIGHT + place.content_height + 2 * BORDER <= 480);
    }

    #[test]
    fn the_grid_limits_cap_the_cells() {
        let place = place_on(2048, 2048).unwrap();
        assert_eq!((place.columns, place.rows), (160, 60));
    }

    #[test]
    fn a_screen_too_small_for_one_cell_has_no_terminal() {
        assert_eq!(place_on(20, 20), None);
        assert_eq!(place_on(1, 1), None);
        assert_eq!(place_on(0, 0), None);
    }
}
