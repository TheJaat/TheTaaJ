//! The screen composed on the host's GPU (K229, k229-compose-1): what
//! the GPU's driver keeps and works out to draw a program's GPU
//! resource into the screen's resource - in the driver's own virgl
//! context, the compositor's - and nothing that needs the device, so
//! all of it is tested on the build machine.
//!
//! The path: a program drawing with virgl (k229-virgl-1's gpu3d) asks
//! the driver to share one of its resources (`Shares::offer`), and gets
//! a number and a proof - a handle the driver can recognise. It hands
//! both to the display with its window (window.idl's Buffer). The
//! display passes them on (gpu.idl's Bind); the driver checks the proof
//! and only then attaches the resource to the compositor's context
//! (`Shares::bind`). From then on each frame the display sends, beside
//! the rectangles it drew on the CPU, where the window's pixels go
//! (Blit records): the driver turns each into a virgl BLIT from the
//! program's resource into the screen's (`place`, `blit`), and shows the
//! result. The picture never comes back to the guest.
//!
//! The rules kept here, and tested:
//! - A share is found only by its number, and bound only with its proof:
//!   no program's resource reaches the compositor's context any other
//!   way, and never another program's context.
//! - A share is bound to one window at a time; the display's Unbind (the
//!   window closed, or given other pixels) takes it out of the
//!   compositor's context; a resource destroyed, or its program's
//!   connection closed, takes its shares away first, bound or not.
//! - Numbers are never used again: a Bind that names a share gone finds
//!   nothing, not some later program's resource.
//! - A blit reads only inside the shared resource and writes only
//!   inside the screen (`place` clips both).

use crate::gpu::{Rect, RECORD};
use crate::blend::{Shade, SHADES_MAX};
use crate::virgl::ccmd;

/// The most shares the driver keeps at once: a window's worth for each
/// of gpu3d's eight programs, and more.
pub const SHARES_MAX: usize = 32;

/// One share: whose resource (its program's context, its number), its
/// size and format as made, and the window it is bound to, if any.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Share {
    pub number: u32,
    pub context: u32,
    pub resource: u32,
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub window: Option<u32>,
}

/// Why a Bind was refused (gpu.idl's Bound statuses, from 1).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refused {
    /// No share has that number (never made, or gone).
    NoSuch = 1,
    /// The handle given with it is not the share's proof.
    NotProven = 2,
    /// It is bound to another window.
    Taken = 3,
}

/// The driver's shares.
#[derive(Clone, Copy, Debug)]
pub struct Shares {
    list: [Option<Share>; SHARES_MAX],
    next: u32,
}

impl Default for Shares {
    fn default() -> Shares {
        Shares::new()
    }
}

impl Shares {
    pub const fn new() -> Shares {
        Shares { list: [None; SHARES_MAX], next: 1 }
    }

    /// `resource` of `context`, `width` x `height` in `format`, offered
    /// to the display: its share's number - the one it has if offered
    /// before, else a new one, never given before. None when full (or
    /// the numbers ran out, after four thousand million shares).
    pub fn offer(&mut self, context: u32, resource: u32, width: u32, height: u32, format: u32) -> Option<u32> {
        if let Some(had) = self.list.iter().flatten().find(|s| s.context == context && s.resource == resource) {
            return Some(had.number);
        }
        let free = self.list.iter().position(Option::is_none)?;
        let number = self.next;
        self.next = self.next.checked_add(1)?;
        self.list[free] = Some(Share { number, context, resource, width, height, format, window: None });
        Some(number)
    }

    pub fn get(&self, number: u32) -> Option<&Share> {
        self.list.iter().flatten().find(|s| s.number == number)
    }

    /// The share bound to `window`, if any.
    pub fn of_window(&self, window: u32) -> Option<&Share> {
        self.list.iter().flatten().find(|s| s.window == Some(window))
    }

    /// Share `number` bound to `window`, if `proven` - the handle the
    /// display passed on was the share's proof (the driver's check).
    /// Bound to it already: done again. The share another window of
    /// the display's had - the caller unbinds it first (`unbind`).
    pub fn bind(&mut self, number: u32, window: u32, proven: bool) -> Result<Share, Refused> {
        let share = self.list.iter_mut().flatten().find(|s| s.number == number).ok_or(Refused::NoSuch)?;
        if !proven {
            return Err(Refused::NotProven);
        }
        match share.window {
            Some(other) if other != window => Err(Refused::Taken),
            _ => {
                share.window = Some(window);
                Ok(*share)
            }
        }
    }

    /// `window`'s share unbound: what it was, to take out of the
    /// compositor's context. The share stays, to be bound again.
    pub fn unbind(&mut self, window: u32) -> Option<Share> {
        let share = self.list.iter_mut().flatten().find(|s| s.window == Some(window))?;
        let was = *share;
        share.window = None;
        Some(was)
    }

    /// `resource` of `context` gone (destroyed): its share, if it had
    /// one, removed and given back - bound, the caller takes it out of
    /// the compositor's context and tells the display.
    pub fn forget(&mut self, context: u32, resource: u32) -> Option<Share> {
        let at = self.list.iter().position(|s| s.is_some_and(|s| s.context == context && s.resource == resource))?;
        self.list[at].take()
    }

    /// Every share of `context` (its connection closed) removed, each
    /// handed to `gone`.
    pub fn forget_context(&mut self, context: u32, mut gone: impl FnMut(Share)) {
        for slot in self.list.iter_mut() {
            if slot.is_some_and(|s| s.context == context) {
                if let Some(share) = slot.take() {
                    gone(share);
                }
            }
        }
    }

    /// Every bound share unbound (the display ended: its windows with
    /// it), each handed to `gone`.
    pub fn unbind_all(&mut self, mut gone: impl FnMut(Share)) {
        for share in self.list.iter_mut().flatten() {
            if share.window.take().is_some() {
                gone(*share);
            }
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &Share> {
        self.list.iter().flatten()
    }
}

/// A Blit record (gpu.idl), as the driver reads it: window `window`'s
/// pixels at (src_x, src_y), `width` x `height` of them, drawn at (x, y)
/// of the screen's resource each a `scale` x `scale` square (a monitor
/// of another scale, K124) - and (k229-blend-2, K231's translucency)
/// laid over what is there at 255 - `clear` of 255: 0, the default, is
/// opaque (a BLIT); more is a blended draw (`blend::textured`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Place {
    pub window: u32,
    pub x: u32,
    pub y: u32,
    pub src_x: u32,
    pub src_y: u32,
    pub width: u32,
    pub height: u32,
    pub scale: u32,
    pub clear: u32,
}

impl Place {
    /// How opaque it is drawn, of 255.
    pub fn opacity(&self) -> u32 {
        255 - self.clear.min(255)
    }
}

/// A BLIT's two boxes: x, y, width, height each, signed - a negative
/// height reads the source upwards.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Boxes {
    pub dst: [i32; 4],
    pub src: [i32; 4],
}

/// The biggest scale a Blit is drawn at: a monitor's (gfx::SCALE_MAX, 3)
/// times the magnifier's (gui's ZOOM_MAX, 3) - k229-blend-1 blits GPU
/// windows into the magnifier's view too. (8 before.)
pub const SCALE_LIMIT: u32 = 9;

/// The most a side may be: what virgl's boxes and the display's
/// coordinates both hold (gui's SIZE_MAX and the screens are far less).
pub const SIDE_MAX: u32 = 1 << 15;

/// Where a Blit record reads and writes: its source cut to the shared
/// resource (`resource`, width and height), its destination to the
/// screen (`screen`), each cut carried over to the other at the scale.
/// The source box's y is the row the piece ENDS at, counted from the
/// picture's top, and its height negative: it reads the picture's rows
/// `src_y .. src_y + height`, upright on the screen. (compose-1 counted
/// that y from the picture's bottom, `height - src_y`: the same row for
/// a whole window, the only blit its test looked at, and for any other
/// piece the rows `height - src_y - h ..` - a strip of the window
/// redrawn under a printing terminal showed rows 28 too high:
/// k229-blend-1's Bugs 5, measured on the screen.)
///
/// And the destination's y counted from the screen's bottom: QEMU makes
/// the screen's resource Y_0_TOP, and virglrenderer takes a BLIT's
/// destination box on such a resource in GL's rows, from the bottom -
/// it moves the box, it does not turn the picture (k229-compose-1's
/// Bugs 6: a 480-row window at y 205 of an 800-row screen landed at
/// 800 - 205 - 480 = 115, upright). None if nothing is left, or the
/// record is out of every range.
pub fn place(p: &Place, resource: (u32, u32), screen: (u32, u32)) -> Option<Boxes> {
    let s = p.scale;
    if !(1..=SCALE_LIMIT).contains(&s) || [p.x, p.y, p.src_x, p.src_y, p.width, p.height].iter().any(|&v| v >= SIDE_MAX) {
        return None;
    }
    let (rw, rh) = resource;
    let (sw, sh) = screen;
    if rw > SIDE_MAX || rh > SIDE_MAX || sw > SIDE_MAX || sh > SIDE_MAX {
        return None;
    }
    // In source pixels: what the resource has, and what fits on the
    // screen from (x, y) on.
    let width = p.width.min(rw.saturating_sub(p.src_x)).min(sw.saturating_sub(p.x) / s);
    let height = p.height.min(rh.saturating_sub(p.src_y)).min(sh.saturating_sub(p.y) / s);
    if width == 0 || height == 0 {
        return None;
    }
    // (y + height * s <= sh: the cut above.)
    let dst = [p.x as i32, (sh - p.y - height * s) as i32, (width * s) as i32, (height * s) as i32];
    // (src_y + height <= rh: the cut above.)
    let src = [p.src_x as i32, (p.src_y + height) as i32, width as i32, -(height as i32)];
    Some(Boxes { dst, src })
}

/// The words of one BLIT (virgl's VIRGL_CCMD_BLIT: a header and 21).
pub const BLIT_WORDS: usize = 22;

/// virgl's PIPE_MASK_RGBA: every channel written.
const MASK_RGBA: u32 = 0xF;

/// A BLIT of `boxes.src` of resource `src` (in `src_format`) to
/// `boxes.dst` of resource `dst` (in `dst_format`), level 0, nearest
/// (each source pixel a whole square at a scale), no blending - the
/// window is opaque on the GPU (k229-blend-1 is translucency's step).
/// The words written into `out`; None if they do not fit.
pub fn blit(out: &mut [u32], dst: u32, dst_format: u32, src: u32, src_format: u32, boxes: &Boxes) -> Option<usize> {
    let words = out.get_mut(..BLIT_WORDS)?;
    let [dx, dy, dw, dh] = boxes.dst;
    let [sx, sy, sw, sh] = boxes.src;
    let all = [
        ((BLIT_WORDS as u32 - 1) << 16) | ccmd::BLIT,
        MASK_RGBA, // filter 0 (nearest), no scissor, no render condition, no blend
        0,         // the scissor, unused
        0,
        dst,
        0,
        dst_format,
        dx as u32,
        dy as u32,
        0,
        dw as u32,
        dh as u32,
        1,
        src,
        0,
        src_format,
        sx as u32,
        sy as u32,
        0,
        sw as u32,
        sh as u32,
        1,
    ];
    words.copy_from_slice(&all);
    Some(BLIT_WORDS)
}

/// The display's records for the GPU (gpu.idl), past the ones k229-1
/// has (MARK_SHAPE and above): each below the last.
pub const MARK_BIND: u32 = u32::MAX - 5;
pub const MARK_UNBIND: u32 = u32::MAX - 6;
pub const MARK_BLIT: u32 = u32::MAX - 7;
pub const MARK_SHOW: u32 = u32::MAX - 8;
pub const MARK_PRESENT: u32 = u32::MAX - 9;
/// A Blit is two records.
pub const BLIT_RECORDS: usize = 2;

/// The driver's answers on the Hello's channel past its one byte: a
/// record of RECORD bytes, the first u32 its kind.
pub const ANSWER_BOUND: u32 = 1;
pub const ANSWER_UNBOUND: u32 = 2;
pub const ANSWER_PRESENTED: u32 = 3;

/// The most Blit records a batch carries out: more are dropped (and the
/// screen there shows what the CPU drew) - the display sends at most
/// this many (`gui::compose::PIECES_MAX` a window, few windows).
pub const BLITS_MAX: usize = 32;
/// The most rectangles shown without a copy in a batch (Show).
pub const SHOWN_MAX: usize = 16;

/// What a batch has beside its copies (`gpu::Batch`): the blits, the
/// rectangles only to show (drawn by blits alone, nothing copied), and
/// the display's serial to answer once shown.
#[derive(Clone, Copy, Debug)]
pub struct Extra {
    blits: [Place; BLITS_MAX],
    blit_count: usize,
    shown: [Rect; SHOWN_MAX],
    shown_count: usize,
    /// The newest serial asked for, if any (wrapping: the newer is the
    /// one less than half the range ahead).
    pub present: Option<u32>,
    /// Records dropped for want of room.
    pub dropped: u32,
    /// What is drawn over the blitted windows (k229-blend-1): shadows
    /// and grips, drawn after every blit of the batch.
    shades: [Shade; SHADES_MAX],
    shade_count: usize,
    /// Shades dropped for want of room.
    pub shades_dropped: u32,
    /// The rectangles of windows' textures to copy to the host before
    /// the blits (k229-blend-2): what their programs drew.
    pub uploads: crate::texture::Uploads,
}

impl Default for Extra {
    fn default() -> Extra {
        Extra {
            blits: [Place::default(); BLITS_MAX],
            blit_count: 0,
            shown: [Rect::default(); SHOWN_MAX],
            shown_count: 0,
            present: None,
            dropped: 0,
            shades: [Shade::default(); SHADES_MAX],
            shade_count: 0,
            shades_dropped: 0,
            uploads: crate::texture::Uploads::default(),
        }
    }
}

impl Extra {
    /// A shade (k229-blend-1), already cut to the screen.
    pub fn shade(&mut self, shade: Shade) {
        if self.shade_count == SHADES_MAX {
            self.shades_dropped += 1;
            return;
        }
        self.shades[self.shade_count] = shade;
        self.shade_count += 1;
    }

    pub fn shades(&self) -> &[Shade] {
        &self.shades[..self.shade_count]
    }

    /// Whether a message with `copies` rectangles of the CPU's picture
    /// and `blits` Blits may join this batch (k229-blend-1). A batch
    /// draws in three passes - every copy, then every blit, then every
    /// shade - so a later message joined to an earlier one is drawn out
    /// of its order:
    /// - its copies under the earlier blits and shades: a GPU window's
    ///   frame from before the system's lock screen drawn over the lock,
    ///   whose whole-screen copy came in the next message;
    /// - its blits under the earlier shades: a shadow drawn twice over
    ///   the same place (two frames of a window under it in one batch).
    ///
    /// - (k229-blend-2) its blits with the earlier ones: the driver
    ///   BLITs opaque shares first and draws translucent windows and
    ///   windows' memory after, so an earlier message's window would be
    ///   drawn over a later one's above it (pieces of one message never
    ///   overlap; of two, they may).
    ///
    /// So such a message does not join; it starts the next batch.
    ///
    /// Uploads (k229-blend-2) join any batch: they are done before its
    /// blits, so an earlier message's blit may show a window's newer
    /// pixels - which the later message, in the same batch, blits too.
    pub fn joins(&self, copies: usize, blits: usize) -> bool {
        (copies == 0 || (self.blit_count == 0 && self.shade_count == 0)) && (blits == 0 || (self.shade_count == 0 && self.blit_count == 0))
    }

    /// `other`, a later message's, joined to this batch (after `joins`
    /// said it may): its blits, shown rectangles, shades and serial.
    pub fn absorb(&mut self, other: &Extra) {
        for &place in other.blits() {
            self.blit(place);
        }
        for &r in other.shown() {
            self.show(r);
        }
        for &shade in other.shades() {
            self.shade(shade);
        }
        if let Some(serial) = other.present {
            self.ask(serial);
        }
        self.dropped += other.dropped;
        self.shades_dropped += other.shades_dropped;
        self.uploads.absorb(&other.uploads);
    }


    pub fn blit(&mut self, place: Place) {
        if self.blit_count == BLITS_MAX {
            self.dropped += 1;
            return;
        }
        self.blits[self.blit_count] = place;
        self.blit_count += 1;
    }

    /// A rectangle to show: one inside another already there is not
    /// kept twice; when full, the two that waste least are joined (the
    /// host's flush shows more, never less).
    pub fn show(&mut self, r: Rect) {
        if r.is_empty() || self.shown().iter().any(|had| had.covers(&r)) {
            return;
        }
        if self.shown_count == SHOWN_MAX {
            // Joined into the one whose union with it is smallest.
            let mut best = (0, u64::MAX);
            for (n, had) in self.shown().iter().enumerate() {
                let area = had.union(&r).area();
                if area < best.1 {
                    best = (n, area);
                }
            }
            self.shown[best.0] = self.shown[best.0].union(&r);
            return;
        }
        self.shown[self.shown_count] = r;
        self.shown_count += 1;
    }

    pub fn ask(&mut self, serial: u32) {
        self.present = Some(match self.present {
            Some(had) if newer(had, serial) => had,
            _ => serial,
        });
    }

    pub fn blits(&self) -> &[Place] {
        &self.blits[..self.blit_count]
    }

    pub fn shown(&self) -> &[Rect] {
        &self.shown[..self.shown_count]
    }

    pub fn is_empty(&self) -> bool {
        self.blit_count == 0 && self.shown_count == 0 && self.shade_count == 0 && self.present.is_none() && self.uploads.is_empty()
    }
}

/// Whether serial `a` is newer than `b`, wrapping: `a` is less than half
/// the range ahead.
pub fn newer(a: u32, b: u32) -> bool {
    a != b && a.wrapping_sub(b) < 1 << 31
}

/// A 16-byte record's four u32s.
pub fn fields(record: &[u8]) -> Option<[u32; 4]> {
    let r: &[u8; RECORD] = record.get(..RECORD)?.try_into().ok()?;
    let f = |n: usize| u32::from_le_bytes([r[4 * n], r[4 * n + 1], r[4 * n + 2], r[4 * n + 3]]);
    Some([f(0), f(1), f(2), f(3)])
}

/// The words a record of four u32s is.
pub fn record(fields: [u32; 4]) -> [u8; RECORD] {
    let mut out = [0u8; RECORD];
    for (n, field) in fields.iter().enumerate() {
        out[4 * n..4 * n + 4].copy_from_slice(&field.to_le_bytes());
    }
    out
}

/// A Blit's two records, from its Place: the last word the scale in its
/// low byte and (k229-blend-2) `clear` in the next - 0 there is opaque,
/// as every Blit before translucency was.
pub fn blit_records(p: &Place) -> [u8; BLIT_RECORDS * RECORD] {
    let mut out = [0u8; BLIT_RECORDS * RECORD];
    out[..RECORD].copy_from_slice(&record([MARK_BLIT, p.window, p.x, p.y]));
    out[RECORD..].copy_from_slice(&record([p.src_x, p.src_y, (p.width & 0xFFFF) | (p.height << 16), (p.scale & 0xFF) | ((p.clear & 0xFF) << 8)]));
    out
}

/// A Blit's Place from its two records' fields; None if the first is not
/// a Blit's, or its last word has bits past the scale's and `clear`'s.
pub fn blit_of(first: [u32; 4], second: [u32; 4]) -> Option<Place> {
    if first[0] != MARK_BLIT || second[3] >> 16 != 0 {
        return None;
    }
    Some(Place { window: first[1], x: first[2], y: first[3], src_x: second[0], src_y: second[1], width: second[2] & 0xFFFF, height: second[2] >> 16, scale: second[3] & 0xFF, clear: second[3] >> 8 })
}

/// A Show record: the rectangle's x and y, then its width and height as
/// two u16s (all of a screen fits).
pub fn show_record(r: Rect) -> Option<[u8; RECORD]> {
    if r.width > 0xFFFF || r.height > 0xFFFF {
        return None;
    }
    Some(record([MARK_SHOW, r.x, r.y, r.width | (r.height << 16)]))
}

pub fn show_of(f: [u32; 4]) -> Option<Rect> {
    (f[0] == MARK_SHOW).then_some(Rect { x: f[1], y: f[2], width: f[3] & 0xFFFF, height: f[3] >> 16 })
}

/// The most Unbinds kept for after a batch (`Unbinds`): more than a
/// batch's windows ever are.
pub const UNBINDS_MAX: usize = 64;

/// The display's Unbinds of one batch (blend-unbind-1), done once the
/// batch is shown: a blit of the batch from before the Unbind still
/// finds the window's share or texture, so the window's last frame is
/// drawn whole rather than with its piece missing. A Bind or Adopt of
/// the same window later in the batch has its Unbind done first
/// (`take`): the old share or texture let go, in the display's order,
/// before the new is made.
#[derive(Clone, Copy, Debug)]
pub struct Unbinds {
    windows: [u32; UNBINDS_MAX],
    count: usize,
}

impl Default for Unbinds {
    fn default() -> Unbinds {
        Unbinds { windows: [0; UNBINDS_MAX], count: 0 }
    }
}

impl Unbinds {
    /// Window `window`'s Unbind kept for after the batch (once, however
    /// often it comes). False if there is no room: the caller does it
    /// now - a piece of this frame may be missing, but nothing is kept
    /// that the display let go.
    pub fn defer(&mut self, window: u32) -> bool {
        if self.windows().contains(&window) {
            return true;
        }
        if self.count == UNBINDS_MAX {
            return false;
        }
        self.windows[self.count] = window;
        self.count += 1;
        true
    }

    /// Whether `window`'s Unbind was waiting; taken out if so, for the
    /// caller to do now.
    pub fn take(&mut self, window: u32) -> bool {
        let Some(at) = self.windows().iter().position(|&w| w == window) else { return false };
        self.windows.copy_within(at + 1..self.count, at);
        self.count -= 1;
        true
    }

    /// The first Unbind waiting, taken out: each in the order it came.
    pub fn next(&mut self) -> Option<u32> {
        let first = *self.windows().first()?;
        self.take(first);
        Some(first)
    }

    pub fn windows(&self) -> &[u32] {
        &self.windows[..self.count]
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::virgl;

    #[test]
    fn a_share_has_one_number_never_given_again() {
        let mut shares = Shares::new();
        let a = shares.offer(1, 0x1000, 640, 480, 1).unwrap();
        assert_eq!(shares.offer(1, 0x1000, 640, 480, 1), Some(a), "offered again: the same number");
        let b = shares.offer(2, 0x1000, 64, 64, 1).unwrap();
        assert_ne!(a, b, "another context's resource of the same number is another share");
        assert_eq!(shares.forget(1, 0x1000).map(|s| s.number), Some(a));
        assert!(shares.get(a).is_none());
        let c = shares.offer(1, 0x1000, 640, 480, 1).unwrap();
        assert!(c != a && c != b, "a number is never given again");
        assert_eq!(shares.bind(a, 7, true), Err(Refused::NoSuch), "the old number finds nothing");
    }

    #[test]
    fn a_bind_needs_the_number_and_the_proof() {
        let mut shares = Shares::new();
        let a = shares.offer(1, 0x1000, 640, 480, 1).unwrap();
        assert_eq!(shares.bind(a + 1, 7, true), Err(Refused::NoSuch));
        assert_eq!(shares.bind(a, 7, false), Err(Refused::NotProven));
        assert!(shares.of_window(7).is_none(), "refused: nothing bound");
        let bound = shares.bind(a, 7, true).unwrap();
        assert_eq!((bound.context, bound.resource, bound.window), (1, 0x1000, Some(7)));
        assert_eq!(shares.of_window(7).map(|s| s.number), Some(a));
        assert!(shares.bind(a, 7, true).is_ok(), "bound again to the same window");
        assert_eq!(shares.bind(a, 8, true), Err(Refused::Taken), "one window at a time");
        assert!(shares.of_window(8).is_none());
    }

    #[test]
    fn unbinds_wait_for_the_batch_in_their_order_and_a_bind_takes_its_own() {
        let mut unbinds = Unbinds::default();
        assert!(unbinds.is_empty() && unbinds.next().is_none());
        assert!(unbinds.defer(7) && unbinds.defer(3) && unbinds.defer(9));
        // The same window's again: kept once, where it first came.
        assert!(unbinds.defer(7));
        assert_eq!(unbinds.windows(), [7, 3, 9]);
        // A Bind or Adopt of window 3 has its Unbind done first, now; the
        // others keep their order.
        assert!(unbinds.take(3));
        assert!(!unbinds.take(3), "taken once");
        assert!(!unbinds.take(4), "never there");
        assert_eq!(unbinds.windows(), [7, 9]);
        // The batch shown: each in turn.
        assert_eq!(unbinds.next(), Some(7));
        assert_eq!(unbinds.next(), Some(9));
        assert_eq!(unbinds.next(), None);
        assert!(unbinds.is_empty());
        // Full: the caller is told to do it now; one more fits once one
        // is done; the last slot is taken out right.
        for w in 0..UNBINDS_MAX as u32 {
            assert!(unbinds.defer(w));
        }
        assert!(!unbinds.defer(1000), "no room");
        assert!(unbinds.defer(5), "already there: kept, not refused");
        assert!(unbinds.take(UNBINDS_MAX as u32 - 1));
        assert!(unbinds.defer(1000));
        assert_eq!(unbinds.windows().len(), UNBINDS_MAX);
        assert_eq!(unbinds.windows().last(), Some(&1000));
        assert_eq!(unbinds.windows()[UNBINDS_MAX - 2], UNBINDS_MAX as u32 - 2);
    }

    #[test]
    fn unbinding_keeps_the_share_and_forgetting_gives_back_the_bound_one() {
        let mut shares = Shares::new();
        let a = shares.offer(1, 0x1000, 640, 480, 1).unwrap();
        shares.bind(a, 7, true).unwrap();
        assert_eq!(shares.unbind(7).map(|s| (s.number, s.window)), Some((a, Some(7))));
        assert_eq!(shares.unbind(7), None, "unbound once");
        assert!(shares.get(a).is_some(), "the share stays, to be bound again");
        assert!(shares.bind(a, 8, true).is_ok(), "free for another window now");
        // Another context's resource of the same number destroyed: its
        // own share, not this one (resource numbers are each context's).
        let other = shares.offer(2, 0x1000, 64, 64, 1).unwrap();
        assert_eq!(shares.forget(2, 0x1000).map(|s| s.number), Some(other));
        assert_eq!(shares.get(a).and_then(|s| s.window), Some(8), "context 1's share untouched");
        // Destroyed while bound: given back with its window, for the
        // caller to take out of the compositor's context.
        assert_eq!(shares.forget(1, 0x1000).map(|s| s.window), Some(Some(8)));
        assert!(shares.of_window(8).is_none());
        assert_eq!(shares.forget(1, 0x1000), None);
    }

    #[test]
    fn a_closed_context_takes_all_its_shares_and_no_others() {
        let mut shares = Shares::new();
        let a = shares.offer(1, 0x1000, 8, 8, 1).unwrap();
        let b = shares.offer(1, 0x1001, 8, 8, 1).unwrap();
        let c = shares.offer(2, 0x1002, 8, 8, 1).unwrap();
        shares.bind(b, 5, true).unwrap();
        shares.bind(c, 6, true).unwrap();
        let mut gone = [None; 4];
        let mut n = 0;
        shares.forget_context(1, |s| {
            gone[n] = Some((s.number, s.window));
            n += 1;
        });
        assert_eq!(&gone[..n], &[Some((a, None)), Some((b, Some(5)))]);
        assert!(shares.get(a).is_none() && shares.get(b).is_none());
        assert_eq!(shares.of_window(6).map(|s| s.number), Some(c), "another program's untouched");
        let mut unbound = 0;
        shares.unbind_all(|s| {
            assert_eq!(s.number, c);
            unbound += 1;
        });
        assert_eq!(unbound, 1);
        assert!(shares.of_window(6).is_none() && shares.get(c).is_some());
    }

    #[test]
    fn shares_fill_up() {
        let mut shares = Shares::new();
        for n in 0..SHARES_MAX as u32 {
            assert!(shares.offer(1, 0x1000 + n, 1, 1, 1).is_some());
        }
        assert_eq!(shares.offer(2, 1, 1, 1, 1), None);
        shares.forget(1, 0x1000);
        assert!(shares.offer(2, 1, 1, 1, 1).is_some(), "room again once one is gone");
    }

    #[test]
    fn a_place_is_cut_to_the_resource_and_the_screen_and_read_upwards() {
        // A 640x480 window's whole picture at (100, 50) of a 1024x768
        // screen: the source box ends at its row 480, and the
        // destination's y is counted from the screen's bottom
        // (768 - 50 - 480).
        let p = Place { window: 1, x: 100, y: 50, src_x: 0, src_y: 0, width: 640, height: 480, scale: 1, clear: 0 };
        assert_eq!(place(&p, (640, 480), (1024, 768)), Some(Boxes { dst: [100, 768 - 50 - 480, 640, 480], src: [0, 480, 640, -480] }));
        // A piece: rows 10-19 of the window, columns 20-49 - the box
        // ends at row 20 (Bugs 5 of k229-blend-1: not 480 - 10).
        let p = Place { window: 1, x: 120, y: 60, src_x: 20, src_y: 10, width: 30, height: 10, scale: 1, clear: 0 };
        assert_eq!(place(&p, (640, 480), (1024, 768)), Some(Boxes { dst: [120, 768 - 60 - 10, 30, 10], src: [20, 20, 30, -10] }));
        // Two pieces of one window, one under the other: the rows each
        // reads are its own, as many as it has, and meet.
        let rows = |b: Boxes| (b.src[1] + b.src[3], b.src[1]);
        let upper = place(&Place { src_y: 214, height: 40, ..p }, (640, 480), (1024, 768)).unwrap();
        let lower = place(&Place { src_y: 254, height: 20, ..p }, (640, 480), (1024, 768)).unwrap();
        assert_eq!((rows(upper), rows(lower)), ((214, 254), (254, 274)));
        // Past the resource (a window larger than its picture): cut.
        let p = Place { window: 1, x: 0, y: 0, src_x: 600, src_y: 400, width: 100, height: 100, scale: 1, clear: 0 };
        assert_eq!(place(&p, (640, 480), (1024, 768)), Some(Boxes { dst: [0, 768 - 80, 40, 80], src: [600, 480, 40, -80] }));
        // Past the screen: cut, in whole source pixels at a scale.
        let p = Place { window: 1, x: 1000, y: 760, src_x: 0, src_y: 0, width: 100, height: 100, scale: 2, clear: 0 };
        assert_eq!(place(&p, (640, 480), (1024, 768)), Some(Boxes { dst: [1000, 0, 24, 8], src: [0, 4, 12, -4] }));
        // Nothing left, or out of range.
        assert_eq!(place(&Place { src_x: 640, ..p }, (640, 480), (1024, 768)), None);
        assert_eq!(place(&Place { x: 1024, scale: 1, ..p }, (640, 480), (1024, 768)), None);
        assert_eq!(place(&Place { scale: 0, ..p }, (640, 480), (1024, 768)), None);
        // (At (0, 0), where ten times would fit: refused for the scale.
        // Nine is the most: a monitor's 3 times the magnifier's 3.)
        assert!(place(&Place { scale: 9, x: 0, y: 0, ..p }, (640, 480), (1024, 768)).is_some());
        assert_eq!(place(&Place { scale: 10, x: 0, y: 0, ..p }, (640, 480), (1024, 768)), None);
        assert_eq!(place(&Place { width: SIDE_MAX, ..p }, (640, 480), (1024, 768)), None);
        assert_eq!(place(&Place { src_y: u32::MAX, ..p }, (640, 480), (1024, 768)), None);
        assert_eq!(place(&p, (SIDE_MAX + 1, 480), (1024, 768)), None);
    }

    #[test]
    fn a_place_never_reaches_outside_either_resource() {
        // Every record over a grid of values: the source box inside the
        // resource and the destination inside the screen.
        let (rw, rh, sw, sh) = (37u32, 23u32, 101u32, 59u32);
        let values = [0u32, 1, 5, 22, 23, 36, 37, 58, 59, 100, 101, 200];
        for &x in &values {
            for &y in &values {
                for &sx in &values {
                    for &sy in &values {
                        for &(w, h) in &[(1, 1), (5, 7), (37, 23), (200, 200)] {
                            for scale in 1..=3 {
                                let p = Place { window: 1, x, y, src_x: sx, src_y: sy, width: w, height: h, scale, clear: 0 };
                                let Some(b) = place(&p, (rw, rh), (sw, sh)) else { continue };
                                let [dx, dy, dw, dh] = b.dst;
                                assert!(dx >= 0 && dy >= 0 && dw > 0 && dh > 0 && dx + dw <= sw as i32 && dy + dh <= sh as i32, "{p:?} -> {b:?}");
                                let [ax, ay, aw, ah] = b.src;
                                // The rows ay + ah .. ay: the record's
                                // own, from its src_y.
                                assert!(ah < 0 && ax >= 0 && aw > 0 && ax + aw <= rw as i32 && ay + ah >= 0 && ay <= rh as i32, "{p:?} -> {b:?}");
                                assert_eq!(ay + ah, sy as i32, "{p:?} -> {b:?}");
                                assert_eq!((dw, dh), (aw * scale as i32, -ah * scale as i32));
                                // Counted from the bottom: the place's
                                // top row is the box's last.
                                assert_eq!(sh as i32 - dy - dh, y as i32, "{p:?} -> {b:?}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_blit_is_virgls_and_passes_the_drivers_own_check() {
        let boxes = Boxes { dst: [100, 50, 640, 480], src: [0, 480, 640, -480] };
        let mut out = [0u32; BLIT_WORDS];
        assert_eq!(blit(&mut out, 2, 2, 0x1005, 1, &boxes), Some(BLIT_WORDS));
        assert_eq!(out[0], (21 << 16) | 16, "BLIT, 21 words after its header");
        assert_eq!(out[1], 0xF, "RGBA, nearest, nothing else");
        assert_eq!((out[4], out[6]), (2, 2), "the screen's resource, B8G8R8X8");
        assert_eq!(&out[7..13], &[100, 50, 0, 640, 480, 1]);
        assert_eq!((out[13], out[15]), (0x1005, 1), "the window's, B8G8R8A8");
        assert_eq!(&out[16..22], &[0, 480, 0, 640, (-480i32) as u32, 1]);
        // The words naming resources are the checker's for BLIT: both
        // owned passes, either not owned is refused at its word.
        assert!(virgl::check(&out, |r| r == 2 || r == 0x1005).is_ok());
        assert!(virgl::check(&out, |r| r == 2).is_err());
        assert!(virgl::check(&out, |r| r == 0x1005).is_err());
        assert_eq!(blit(&mut [0u32; BLIT_WORDS - 1], 2, 2, 3, 1, &boxes), None);
    }

    #[test]
    fn records_go_there_and_back() {
        let p = Place { window: 9, x: 1, y: 2, src_x: 3, src_y: 4, width: 640, height: 480, scale: 2, clear: 0 };
        let bytes = blit_records(&p);
        let (a, b) = (fields(&bytes[..RECORD]).unwrap(), fields(&bytes[RECORD..]).unwrap());
        assert_eq!(blit_of(a, b), Some(p));
        assert_eq!(blit_of(b, a), None, "the second record is not a Blit's first");
        // Translucent (k229-blend-2): `clear` beside the scale, both kept;
        // bits past them refused; the old records read opaque.
        let t = Place { clear: 56, scale: 9, ..p };
        let bytes = blit_records(&t);
        let (ta, tb) = (fields(&bytes[..RECORD]).unwrap(), fields(&bytes[RECORD..]).unwrap());
        assert_eq!(tb[3], 9 | (56 << 8));
        assert_eq!(blit_of(ta, tb), Some(t));
        assert_eq!(t.opacity(), 199);
        assert_eq!(p.opacity(), 255);
        assert_eq!(Place { clear: 300, ..p }.opacity(), 0);
        // Every clear there and back - a window at 0 (clear 255) too.
        for clear in [1, 127, 128, 200, 255] {
            let c = Place { clear, ..p };
            let bytes = blit_records(&c);
            assert_eq!(blit_of(fields(&bytes[..RECORD]).unwrap(), fields(&bytes[RECORD..]).unwrap()), Some(c), "clear {clear}");
        }
        assert_eq!(blit_of(ta, [tb[0], tb[1], tb[2], tb[3] | 1 << 16]), None);
        let r = Rect { x: 5, y: 6, width: 1920, height: 1080 };
        assert_eq!(show_of(fields(&show_record(r).unwrap()).unwrap()), Some(r));
        assert_eq!(show_record(Rect { x: 0, y: 0, width: 0x10000, height: 1 }), None);
        // Every mark is above any rectangle's x the display sends, and
        // apart from k229-1's.
        let marks = [crate::gpu::MARK_REPORT, crate::gpu::MARK_LAYOUT, crate::gpu::MARK_CURSOR, crate::gpu::MARK_HELLO, crate::gpu::MARK_SHAPE, MARK_BIND, MARK_UNBIND, MARK_BLIT, MARK_SHOW, MARK_PRESENT, crate::blend::MARK_SHADE, crate::texture::MARK_ADOPT, crate::texture::MARK_UPLOAD];
        for (n, a) in marks.iter().enumerate() {
            assert!(*a > 1 << 31);
            assert!(marks[n + 1..].iter().all(|b| b != a));
        }
    }

    #[test]
    fn a_batchs_extras_keep_the_newest_serial_and_fit() {
        let mut extra = Extra::default();
        assert!(extra.is_empty());
        extra.ask(5);
        extra.ask(3);
        assert_eq!(extra.present, Some(5), "an older serial does not replace a newer one");
        extra.ask(6);
        assert_eq!(extra.present, Some(6));
        let mut wrap = Extra::default();
        wrap.ask(u32::MAX);
        wrap.ask(1);
        assert_eq!(wrap.present, Some(1), "1 is newer than u32::MAX, wrapping");
        assert!(newer(0, u32::MAX) && !newer(u32::MAX, 0) && !newer(7, 7));
        for n in 0..BLITS_MAX as u32 + 3 {
            extra.blit(Place { window: n, ..Place::default() });
        }
        assert_eq!((extra.blits().len(), extra.dropped), (BLITS_MAX, 3));
        // Shown rectangles: one inside another is kept once; past the
        // room, joined - never lost.
        extra.show(Rect { x: 0, y: 0, width: 10, height: 10 });
        extra.show(Rect { x: 2, y: 2, width: 3, height: 3 });
        assert_eq!(extra.shown().len(), 1);
        for n in 1..SHOWN_MAX as u32 + 4 {
            extra.show(Rect { x: n * 100, y: 0, width: 10, height: 10 });
        }
        assert_eq!(extra.shown().len(), SHOWN_MAX);
        for n in 0..SHOWN_MAX as u32 + 4 {
            let r = Rect { x: n * 100, y: 0, width: 10, height: 10 };
            assert!(extra.shown().iter().any(|s| s.covers(&r)), "rectangle {n} still shown");
        }
    }

    #[test]
    fn shades_fit_and_copies_never_join_after_blits() {
        let mut extra = Extra::default();
        assert!(extra.joins(0, 0) && extra.joins(3, 2), "an empty batch takes anything");
        extra.show(Rect { x: 0, y: 0, width: 1, height: 1 });
        extra.ask(4);
        assert!(extra.joins(3, 1), "shown rectangles and a serial do not draw over copies");
        let mut blitted = Extra::default();
        blitted.blit(Place::default());
        assert!(!blitted.joins(1, 0), "a later copy would go under the blit");
        assert!(!blitted.joins(0, 5), "later blits do not join earlier ones: draws come after blits (k229-blend-2)");
        assert!(blitted.joins(0, 0), "a later message of shown rectangles joins");
        let shade = Shade { x: 1, y: 2, width: 3, height: 4, colour: 0x60000000 };
        let mut only = Extra::default();
        only.shade(shade);
        assert!(!only.is_empty(), "a batch of shades alone is not empty");
        extra.shade(shade);
        assert!(!extra.joins(1, 0), "shades are drawn after the copies: a later copy may not join");
        assert!(!extra.joins(0, 1), "nor a later blit: the earlier shade would be drawn over it");
        assert!(extra.joins(0, 0), "a later message of shown rectangles or a serial joins");
        for _ in 0..SHADES_MAX + 2 {
            extra.shade(shade);
        }
        assert_eq!((extra.shades().len(), extra.shades_dropped), (SHADES_MAX, 3));
        assert!(extra.shades().iter().all(|s| *s == shade));
        // Joining keeps everything, the newer serial, the counts.
        let mut later = Extra::default();
        later.blit(Place { window: 9, ..Place::default() });
        later.shade(Shade { colour: 1, ..shade });
        later.ask(7);
        blitted.absorb(&later);
        assert_eq!(blitted.blits().len(), 2);
        assert_eq!(blitted.blits()[1].window, 9);
        assert_eq!(blitted.shades(), &[Shade { colour: 1, ..shade }]);
        assert_eq!(blitted.present, Some(7));
        let mut full = Extra::default();
        full.absorb(&extra);
        assert_eq!((full.shades().len(), full.shades_dropped), (SHADES_MAX, 3));
    }
}
