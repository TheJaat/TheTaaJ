//! The virtio GPU (virtio 1.2, section 5.7), 2D (K123): what its
//! control queue's commands and answers are, as bytes.
//!
//! A driver asks for the displays' sizes (GET_DISPLAY_INFO), makes a
//! 2D resource of a size and pixel format (RESOURCE_CREATE_2D), gives it
//! the guest memory that holds its pixels (RESOURCE_ATTACH_BACKING: a
//! list of pieces of physical memory), shows it on a scanout
//! (SET_SCANOUT) - and then, each time pixels change, copies those to the
//! host's copy of the resource (TRANSFER_TO_HOST_2D) and asks for them to
//! be shown (RESOURCE_FLUSH). A command with the FENCE flag is answered
//! only when the host has done it: one flush in flight at a time, each
//! waited for, paces the screen as a vertical blank would.
//!
//! Every command starts with a header (type, flags, fence id, context,
//! ring); every answer too, its type saying OK or which error. All
//! little-endian.
//!
//! The monitor's EDID (edid-2, K217): a device that offers
//! VIRTIO_GPU_F_EDID (feature bit 1) answers GET_EDID for a scanout with
//! the EDID of the monitor there (up to 1024 bytes) - the same blob a
//! real card reads over DDC, read by the same `edid` crate. A device
//! without the feature is never asked: GET_EDID is not one of its
//! commands, and the driver keeps the sizes it chose before.
//!
//! The cursor plane (k229-1, K229's step 1): a device's second queue,
//! the cursor queue, takes UPDATE_CURSOR - a 64x64 resource (ARGB, its
//! pixels copied to the host as any resource's) becomes the cursor of a
//! scanout, with its hot spot, at a place - and MOVE_CURSOR, only the
//! place. The host draws the cursor over the scanout itself: moving it
//! copies no pixels. Its commands have no answer and no fence.

/// The header every command and answer begins with.
pub const HEADER: usize = 24;

pub const GET_DISPLAY_INFO: u32 = 0x0100;
pub const RESOURCE_CREATE_2D: u32 = 0x0101;
pub const RESOURCE_UNREF: u32 = 0x0102;
pub const SET_SCANOUT: u32 = 0x0103;
pub const RESOURCE_FLUSH: u32 = 0x0104;
pub const TRANSFER_TO_HOST_2D: u32 = 0x0105;
pub const RESOURCE_ATTACH_BACKING: u32 = 0x0106;
/// GET_EDID (virtio 1.2, 5.7.6.8): only with FEATURE_EDID accepted.
pub const GET_EDID: u32 = 0x010a;
/// The cursor queue's two commands (k229-1).
pub const UPDATE_CURSOR: u32 = 0x0300;
pub const MOVE_CURSOR: u32 = 0x0301;

pub const OK_NODATA: u32 = 0x1100;
pub const OK_DISPLAY_INFO: u32 = 0x1101;
pub const OK_EDID: u32 = 0x1104;

/// VIRTIO_GPU_F_EDID: the device answers GET_EDID.
pub const FEATURE_EDID: u64 = 1 << 1;
/// The features the driver asks for (`modern::start`'s `wanted`): the
/// EDID, and VIRGL (bit 0, k229-virgl-1: programs' 3D contexts, the
/// `virgl` module) - each taken only where offered. Blobs and context
/// types (venus) are not used.
pub const WANTED: u64 = FEATURE_EDID | crate::virgl::FEATURE_VIRGL;

/// The most an EDID answer holds, and the answer's size: the header,
/// the blob's size (u32), padding (u32), then 1024 bytes.
pub const EDID_MAX: usize = 1024;
pub const EDID_ANSWER_SIZE: usize = HEADER + 8 + EDID_MAX;

/// The header's flag: answer when done.
pub const FLAG_FENCE: u32 = 1;

/// Bytes B, G, R, X: in a little-endian u32, 0x00RRGGBB - the PC's own
/// framebuffers' format (`gfx::Format::XRGB8888`).
pub const FORMAT_B8G8R8X8: u32 = 2;
/// The cursor's: B8G8R8A8 - a pixel read as a little-endian u32 is
/// ARGB, alpha in the top byte (Linux's virtio-gpu cursor is the same).
pub const FORMAT_B8G8R8A8: u32 = 1;
/// A cursor's resource is this many pixels square: QEMU makes a cursor
/// of exactly 64x64 from it.
pub const CURSOR_SIZE: u32 = 64;
/// UPDATE_CURSOR and MOVE_CURSOR (struct virtio_gpu_update_cursor):
/// the header, the position (scanout, x, y, padding), the resource, the
/// hot spot, padding.
pub const CURSOR_COMMAND_SIZE: usize = HEADER + 32;

/// How many scanouts GET_DISPLAY_INFO describes.
pub const SCANOUTS_MAX: usize = 16;

/// The configuration's events_read bit for a change of the display
/// (VIRTIO_GPU_EVENT_DISPLAY): a monitor plugged in or out, or resized -
/// GET_DISPLAY_INFO says what is there now; writing it to events_clear
/// clears it (desktop-k232-1).
pub const EVENT_DISPLAY: u32 = 1;
/// GET_DISPLAY_INFO's answer: the header, then each scanout's rectangle
/// (x, y, width, height), whether it is enabled, and flags.
pub const DISPLAY_INFO_SIZE: usize = HEADER + SCANOUTS_MAX * 24;

/// A rectangle of a resource or a scanout.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// A command, written into `out`; its length. None if `out` is too
/// small.
pub struct Writer<'a> {
    out: &'a mut [u8],
    at: usize,
}

impl<'a> Writer<'a> {
    /// A command of `kind`, its header's fence id `fence` (and the FENCE
    /// flag) if Some.
    pub fn command(out: &'a mut [u8], kind: u32, fence: Option<u64>) -> Option<Writer<'a>> {
        if out.len() < HEADER {
            return None;
        }
        out[..HEADER].fill(0);
        out[0..4].copy_from_slice(&kind.to_le_bytes());
        if let Some(fence) = fence {
            out[4..8].copy_from_slice(&FLAG_FENCE.to_le_bytes());
            out[8..16].copy_from_slice(&fence.to_le_bytes());
        }
        Some(Writer { out, at: HEADER })
    }

    pub fn u32(mut self, value: u32) -> Option<Writer<'a>> {
        self.out.get_mut(self.at..self.at + 4)?.copy_from_slice(&value.to_le_bytes());
        self.at += 4;
        Some(self)
    }

    pub fn u64(mut self, value: u64) -> Option<Writer<'a>> {
        self.out.get_mut(self.at..self.at + 8)?.copy_from_slice(&value.to_le_bytes());
        self.at += 8;
        Some(self)
    }

    pub fn rect(self, r: Rect) -> Option<Writer<'a>> {
        self.u32(r.x)?.u32(r.y)?.u32(r.width)?.u32(r.height)
    }

    pub fn length(&self) -> usize {
        self.at
    }
}

/// GET_DISPLAY_INFO.
pub fn get_display_info(out: &mut [u8]) -> Option<usize> {
    Some(Writer::command(out, GET_DISPLAY_INFO, None)?.length())
}

/// GET_EDID for `scanout`: the scanout's number and padding.
pub fn get_edid(out: &mut [u8], scanout: u32) -> Option<usize> {
    Some(Writer::command(out, GET_EDID, None)?.u32(scanout)?.u32(0)?.length())
}

/// RESOURCE_CREATE_2D: resource `id`, `width` x `height` in `format`.
pub fn create_2d(out: &mut [u8], id: u32, format: u32, width: u32, height: u32) -> Option<usize> {
    Some(Writer::command(out, RESOURCE_CREATE_2D, None)?.u32(id)?.u32(format)?.u32(width)?.u32(height)?.length())
}

/// RESOURCE_ATTACH_BACKING: resource `id`'s pixels in one piece of
/// physical memory, `length` bytes at `physical`.
pub fn attach_backing(out: &mut [u8], id: u32, physical: u64, length: u32) -> Option<usize> {
    Some(Writer::command(out, RESOURCE_ATTACH_BACKING, None)?.u32(id)?.u32(1)?.u64(physical)?.u32(length)?.u32(0)?.length())
}

/// RESOURCE_ATTACH_BACKING with several pieces (K232): resource `id`'s
/// first `length` bytes in `pieces` - runs of physical memory, each
/// (where it starts, how many bytes), in order - one entry each, as
/// many as `length` takes. None if they hold less than `length`, or the
/// command does not fit in `out`.
pub fn attach_backing_pieces(out: &mut [u8], id: u32, pieces: &[(u64, u64)], length: u64) -> Option<usize> {
    let mut entries = 0u32;
    let mut left = length;
    for &(_, bytes) in pieces {
        if left == 0 {
            break;
        }
        left = left.saturating_sub(bytes);
        entries += 1;
    }
    if left > 0 {
        return None;
    }
    let mut writer = Writer::command(out, RESOURCE_ATTACH_BACKING, None)?.u32(id)?.u32(entries)?;
    let mut left = length;
    for &(physical, bytes) in &pieces[..entries as usize] {
        let take = bytes.min(left);
        writer = writer.u64(physical)?.u32(u32::try_from(take).ok()?)?.u32(0)?;
        left -= take;
    }
    Some(writer.length())
}

/// The monitors (K232): every enabled scanout's size, laid out side by
/// side from the left in one resource, as many as fit in `room` bytes
/// (taken in order: the first is the one kept when only one fits).
/// Each scanout's rectangle of the resource, and the resource's size.
pub fn side_by_side(scanouts: &[Rect], room: u64) -> Option<([Option<Rect>; SCANOUTS_MAX], u32, u32)> {
    let mut placed = [None; SCANOUTS_MAX];
    let (mut width, mut height) = (0u32, 0u32);
    for (n, s) in scanouts.iter().take(SCANOUTS_MAX).enumerate() {
        let (w, h) = (width.checked_add(s.width)?, height.max(s.height));
        if u64::from(w) * u64::from(h) * 4 > room {
            break;
        }
        placed[n] = Some(Rect { x: width, y: 0, width: s.width, height: s.height });
        (width, height) = (w, h);
    }
    (width > 0).then_some((placed, width, height))
}

/// RESOURCE_UNREF: resource `id` gone, its backing let go (K232: the
/// screens laid out again).
pub fn unref(out: &mut [u8], id: u32) -> Option<usize> {
    Some(Writer::command(out, RESOURCE_UNREF, None)?.u32(id)?.u32(0)?.length())
}

/// SET_SCANOUT: scanout `scanout` shows `r` of resource `id`.
pub fn set_scanout(out: &mut [u8], scanout: u32, id: u32, r: Rect) -> Option<usize> {
    Some(Writer::command(out, SET_SCANOUT, None)?.rect(r)?.u32(scanout)?.u32(id)?.length())
}

/// TRANSFER_TO_HOST_2D: `r` of resource `id`, whose backing has rows of
/// `stride` bytes - `r`'s first pixel `offset` bytes into it.
pub fn transfer(out: &mut [u8], id: u32, r: Rect, stride: u32) -> Option<usize> {
    let offset = u64::from(r.y) * u64::from(stride) + u64::from(r.x) * 4;
    Some(Writer::command(out, TRANSFER_TO_HOST_2D, None)?.rect(r)?.u64(offset)?.u32(id)?.u32(0)?.length())
}

/// RESOURCE_FLUSH: `r` of resource `id` shown. Fenced (`Some`), it is
/// answered only when done: the last flush of a batch is, so the batch
/// is waited for once - the commands before it are done in order.
pub fn flush(out: &mut [u8], id: u32, r: Rect, fence: Option<u64>) -> Option<usize> {
    Some(Writer::command(out, RESOURCE_FLUSH, fence)?.rect(r)?.u32(id)?.u32(0)?.length())
}

/// UPDATE_CURSOR (k229-1): scanout `scanout`'s cursor becomes resource
/// `id`'s picture, its hot spot (`hot_x`, `hot_y`) at (`x`, `y`) of the
/// scanout. `id` 0 hides it.
pub fn update_cursor(out: &mut [u8], scanout: u32, x: u32, y: u32, id: u32, hot_x: u32, hot_y: u32) -> Option<usize> {
    Some(Writer::command(out, UPDATE_CURSOR, None)?.u32(scanout)?.u32(x)?.u32(y)?.u32(0)?.u32(id)?.u32(hot_x)?.u32(hot_y)?.u32(0)?.length())
}

/// MOVE_CURSOR (k229-1): scanout `scanout`'s cursor to (`x`, `y`), the
/// picture as it was. QEMU takes whether it is shown from `id` here too
/// (0 hides it), so the cursor's resource is named again.
pub fn move_cursor(out: &mut [u8], scanout: u32, x: u32, y: u32, id: u32) -> Option<usize> {
    Some(Writer::command(out, MOVE_CURSOR, None)?.u32(scanout)?.u32(x)?.u32(y)?.u32(0)?.u32(id)?.u32(0)?.u32(0)?.u32(0)?.length())
}

/// Where the cursor goes for (`x`, `y`) of the screen's resource
/// (k229-1): the first scanout in `shown` (each a scanout and its
/// rectangle of the resource) whose rectangle holds it, and the place
/// in that scanout. None if none does: the cursor is then hidden.
pub fn cursor_place(shown: &[(u32, Rect)], x: u32, y: u32) -> Option<(u32, u32, u32)> {
    shown.iter().find(|(_, r)| x >= r.x && y >= r.y && x - r.x < r.width && y - r.y < r.height).map(|&(scanout, r)| (scanout, x - r.x, y - r.y))
}

/// A cursor's picture (k229-1): `pixels`, `width` x `height` of 32-bit
/// ARGB as bytes (little-endian, row after row), into the top-left of
/// `out` - CURSOR_SIZE square, row after row - the rest clear. False,
/// and `out` all clear, if it is bigger than the cursor or `pixels` is
/// not exactly its size.
pub fn cursor_image(pixels: &[u8], width: u32, height: u32, out: &mut [u32]) -> bool {
    let side = CURSOR_SIZE as usize;
    let (w, h) = (width as usize, height as usize);
    out.fill(0);
    if w == 0 || h == 0 || w > side || h > side || out.len() < side * side || pixels.len() != w * h * 4 {
        return false;
    }
    for (row, line) in pixels.chunks_exact(w * 4).enumerate() {
        for (column, pixel) in line.as_chunks::<4>().0.iter().enumerate() {
            out[row * side + column] = u32::from_le_bytes(*pixel);
        }
    }
    true
}

/// The display's channel to the driver (idl/gpu.idl): records of
/// RECORD bytes, four u32s, the first saying what each is - a
/// rectangle's x (a Flush), or one of these marks, all above any x.
pub const RECORD: usize = 16;
pub const MARK_REPORT: u32 = u32::MAX;
pub const MARK_LAYOUT: u32 = u32::MAX - 1;
/// The cursor plane's (k229-1): the arrow's place, whether the driver
/// has a plane, and the arrow's picture.
pub const MARK_CURSOR: u32 = u32::MAX - 2;
pub const MARK_HELLO: u32 = u32::MAX - 3;
pub const MARK_SHAPE: u32 = u32::MAX - 4;

/// The most rectangles a batch holds (gpu-2, K229's first step). Each
/// is a TRANSFER_TO_HOST_2D and a RESOURCE_FLUSH, two descriptors each:
/// eight are 32 descriptors, all sent at once and waited for once.
pub const BATCH_MAX: usize = 8;

impl Rect {
    /// Its pixels, as u64: a 4K screen's fit in u32, but a sum need not.
    pub fn area(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }

    pub fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    fn right(&self) -> u32 {
        self.x.saturating_add(self.width)
    }

    fn bottom(&self) -> u32 {
        self.y.saturating_add(self.height)
    }

    /// Whether `other` lies wholly inside it.
    pub fn covers(&self, other: &Rect) -> bool {
        other.x >= self.x && other.y >= self.y && other.right() <= self.right() && other.bottom() <= self.bottom()
    }

    /// The smallest rectangle holding both.
    pub fn union(&self, other: &Rect) -> Rect {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Rect { x, y, width: self.right().max(other.right()) - x, height: self.bottom().max(other.bottom()) - y }
    }
}

/// The rectangles that changed since the last batch was sent (gpu-2):
/// apart, not joined into one. A screen whose arrow moved at one corner
/// and whose clock changed at the other is two small copies to the
/// host, not the whole screen - the host's copy is what a flush costs.
/// When more come than it holds, the two whose union wastes the fewest
/// pixels are joined: what is copied grows as little as it can.
#[derive(Clone, Copy, Debug, Default)]
pub struct Batch {
    rects: [Rect; BATCH_MAX],
    count: usize,
}

impl Batch {
    /// `r` added: nothing if it is empty or inside one already there;
    /// those inside it dropped.
    pub fn add(&mut self, r: Rect) {
        if r.is_empty() || self.rects().iter().any(|had| had.covers(&r)) {
            return;
        }
        let mut kept = 0;
        for i in 0..self.count {
            if !r.covers(&self.rects[i]) {
                self.rects[kept] = self.rects[i];
                kept += 1;
            }
        }
        self.count = kept;
        // One it overlaps so much that their union costs no more than
        // the two apart (a dragged window's old and new frames): joined
        // - kept apart, the overlap would be copied twice (gpu-2's
        // first measurement: a drag copied 1.96 million pixels where
        // the union was 0.40 million).
        if let Some(i) = self.rects().iter().position(|had| had.union(&r).area() <= had.area() + r.area()) {
            let joined = self.rects[i].union(&r);
            self.rects.copy_within(i + 1..self.count, i);
            self.count -= 1;
            return self.add(joined);
        }
        if self.count == BATCH_MAX {
            // Full: the cheapest pair - counting the new one - joined.
            let mut all = [Rect::default(); BATCH_MAX + 1];
            all[..BATCH_MAX].copy_from_slice(&self.rects);
            all[BATCH_MAX] = r;
            let waste = |a: &Rect, b: &Rect| a.union(b).area().saturating_sub(a.area() + b.area());
            let mut best = (0, 1, u64::MAX);
            for i in 0..all.len() {
                for j in i + 1..all.len() {
                    let w = waste(&all[i], &all[j]);
                    if w < best.2 {
                        best = (i, j, w);
                    }
                }
            }
            let (i, j, _) = best;
            let joined = all[i].union(&all[j]);
            // The others kept in order, then the joined pair added as
            // one - which may now cover some of them.
            self.count = 0;
            for (n, rect) in all.iter().enumerate() {
                if n != i && n != j {
                    self.rects[self.count] = *rect;
                    self.count += 1;
                }
            }
            return self.add(joined);
        }
        self.rects[self.count] = r;
        self.count += 1;
    }

    pub fn rects(&self) -> &[Rect] {
        &self.rects[..self.count]
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// The pixels it copies.
    pub fn area(&self) -> u64 {
        self.rects().iter().map(Rect::area).sum()
    }
}

/// An answer's type: OK_NODATA, OK_DISPLAY_INFO or an error. None if it
/// is shorter than a header.
pub fn answer(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(0..4)?.try_into().ok()?))
}

/// GET_DISPLAY_INFO's answer: each enabled scanout's rectangle, in
/// order. None if it is not that answer.
pub fn displays(bytes: &[u8]) -> Option<[Option<Rect>; SCANOUTS_MAX]> {
    if answer(bytes)? != OK_DISPLAY_INFO || bytes.len() < DISPLAY_INFO_SIZE {
        return None;
    }
    let field = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let mut out = [None; SCANOUTS_MAX];
    for (n, slot) in out.iter_mut().enumerate() {
        let at = HEADER + n * 24;
        let r = Rect { x: field(at), y: field(at + 4), width: field(at + 8), height: field(at + 12) };
        if field(at + 16) != 0 && r.width > 0 && r.height > 0 {
            *slot = Some(r);
        }
    }
    Some(out)
}

/// GET_EDID's answer: the blob, as long as its size says. None if it
/// is not that answer (an error, such as ERR_INVALID_SCANOUT), is cut
/// short, or says a size of 0 or more than the 1024 bytes it has room
/// for - never a slice past what the device wrote. Whether the blob is
/// an EDID is the `edid` crate's to say.
pub fn edid(bytes: &[u8]) -> Option<&[u8]> {
    if answer(bytes)? != OK_EDID {
        return None;
    }
    let size = u32::from_le_bytes(bytes.get(HEADER..HEADER + 4)?.try_into().ok()?) as usize;
    if size == 0 || size > EDID_MAX {
        return None;
    }
    bytes.get(HEADER + 8..HEADER + 8 + size)
}

/// `mode` with the monitor's own sizes (edid-2): `preferred` and
/// `monitor` are what its EDID says (`edid::Edid::preferred`, and
/// `modes` without the interlaced). The display's own size if it fits,
/// as before; else the monitor's preferred, if it fits (no wider and no
/// taller than the display's own); else the biggest of the monitor's
/// that fits; else `mode`'s choice from `sizes`. A monitor's modes come
/// before the common sizes because they are what it shows natively - a
/// real screen may not show a common size it does not list. With no
/// monitor (no EDID, or a device without FEATURE_EDID) it is exactly
/// `mode`.
pub fn mode_for_monitor(screen: Option<(u32, u32)>, preferred: Option<(u32, u32)>, monitor: &[(u32, u32)], sizes: &[(u32, u32)], room: u64) -> Option<(u32, u32)> {
    let fits = |&(w, h): &(u32, u32)| w > 0 && h > 0 && u64::from(w) * u64::from(h) * 4 <= room && screen.is_none_or(|(sw, sh)| w <= sw && h <= sh);
    if let Some(own) = screen.filter(|own| fits(own)) {
        return Some(own);
    }
    // The first of the biggest (`max_by_key` would keep the last).
    let biggest = || monitor.iter().copied().filter(fits).fold(None, |best: Option<(u32, u32)>, (w, h)| match best {
        Some((bw, bh)) if u64::from(bw) * u64::from(bh) >= u64::from(w) * u64::from(h) => best,
        _ => Some((w, h)),
    });
    preferred.filter(fits).or_else(biggest).or_else(|| mode(screen, sizes, room))
}

/// The biggest of `sizes` (largest first) no wider and no taller than
/// `screen` (the display's own size, if it said), whose pixels fit in
/// `room` bytes - the DMA memory a driver has for them.
pub fn mode(screen: Option<(u32, u32)>, sizes: &[(u32, u32)], room: u64) -> Option<(u32, u32)> {
    let fits = |(w, h): (u32, u32)| u64::from(w) * u64::from(h) * 4 <= room;
    if let Some(own) = screen.filter(|&own| fits(own)) {
        return Some(own);
    }
    sizes.iter().copied().filter(|&(w, h)| screen.is_none_or(|(sw, sh)| w <= sw && h <= sh)).find(|&size| fits(size))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
    }

    #[test]
    fn a_screen_s_backing_is_a_list_of_pieces() {
        let mut out = [0u8; 256];
        // 3 MiB (1024x768) in pieces of 2 MiB and 1.5 MiB: two entries,
        // the second only as long as needed.
        let pieces = [(0x10_0000, 2 << 20), (0x80_0000, 3 << 19)];
        let n = attach_backing_pieces(&mut out, 1, &pieces, 1024 * 768 * 4).unwrap();
        assert_eq!(n, HEADER + 8 + 2 * 16);
        assert_eq!((word(&out, 0), word(&out, HEADER), word(&out, HEADER + 4)), (RESOURCE_ATTACH_BACKING, 1, 2));
        assert_eq!(word(&out, HEADER + 8), 0x10_0000);
        assert_eq!(word(&out, HEADER + 16), 2 << 20);
        assert_eq!(word(&out, HEADER + 24), 0x80_0000);
        assert_eq!(word(&out, HEADER + 32), 1024 * 768 * 4 - (2 << 20));
        // Too little memory, or too small a page: none.
        assert_eq!(attach_backing_pieces(&mut out, 1, &pieces[..1], 1024 * 768 * 4), None);
        assert_eq!(attach_backing_pieces(&mut out[..40], 1, &pieces, 1024 * 768 * 4), None);
    }

    #[test]
    fn monitors_are_laid_side_by_side_as_many_as_fit() {
        let r = |w, h| Rect { x: 0, y: 0, width: w, height: h };
        let (placed, width, height) = side_by_side(&[r(1024, 768), r(1280, 800)], 16 << 20).unwrap();
        assert_eq!((width, height), (2304, 800));
        assert_eq!(placed[1], Some(Rect { x: 1024, y: 0, width: 1280, height: 800 }));
        // 2 MiB: neither fits - nothing; 4 MiB: the first only.
        assert!(side_by_side(&[r(1024, 768), r(1280, 800)], 2 << 20).is_none());
        let (placed, width, _) = side_by_side(&[r(1024, 768), r(1280, 800)], 4 << 20).unwrap();
        assert_eq!((width, placed[1]), (1024, None));
    }

    #[test]
    fn commands_are_laid_out_as_the_specification_has_them() {
        let mut out = [0u8; 64];
        assert_eq!(get_display_info(&mut out), Some(24));
        assert_eq!(word(&out, 0), 0x0100);
        // create_2d: header, id, format, width, height.
        assert_eq!(create_2d(&mut out, 1, FORMAT_B8G8R8X8, 800, 600), Some(40));
        assert_eq!((word(&out, 0), word(&out, 24), word(&out, 28), word(&out, 32), word(&out, 36)), (0x0101, 1, 2, 800, 600));
        // attach_backing: id, one entry: address (u64), length, padding.
        assert_eq!(attach_backing(&mut out, 1, 0x1234_5000, 1_920_000), Some(48));
        assert_eq!((word(&out, 24), word(&out, 28), word(&out, 32), word(&out, 36), word(&out, 40)), (1, 1, 0x1234_5000, 0, 1_920_000));
        // set_scanout: rectangle, scanout, resource.
        let r = Rect { x: 0, y: 0, width: 800, height: 600 };
        assert_eq!(set_scanout(&mut out, 0, 1, r), Some(48));
        assert_eq!((word(&out, 32), word(&out, 40), word(&out, 44)), (800, 0, 1));
        // transfer: the rectangle, its offset in the backing, the id.
        let part = Rect { x: 10, y: 2, width: 5, height: 5 };
        assert_eq!(transfer(&mut out, 1, part, 3200), Some(56));
        assert_eq!(u64::from_le_bytes(out[40..48].try_into().unwrap()), 2 * 3200 + 40);
        assert_eq!(word(&out, 48), 1);
        // flush: fenced.
        assert_eq!(flush(&mut out, 1, part, Some(7)), Some(48));
        assert_eq!((word(&out, 0), word(&out, 4), u64::from_le_bytes(out[8..16].try_into().unwrap())), (0x0104, FLAG_FENCE, 7));
        // Unfenced: no flag, no fence id - answered at once.
        assert_eq!(flush(&mut out, 1, part, None), Some(48));
        assert_eq!((word(&out, 4), u64::from_le_bytes(out[8..16].try_into().unwrap())), (0, 0));
        // Too small a buffer: None.
        assert_eq!(create_2d(&mut out[..30], 1, 2, 3, 4), None);
        assert_eq!(get_display_info(&mut out[..10]), None);
    }

    #[test]
    fn the_cursor_s_commands_are_laid_out_as_the_specification_has_them() {
        let mut out = [0u8; 64];
        // update_cursor: header, scanout, x, y, padding, resource, hot
        // spot x and y, padding: 56 bytes.
        assert_eq!(update_cursor(&mut out, 1, 30, 40, 3, 2, 5), Some(CURSOR_COMMAND_SIZE));
        assert_eq!((word(&out, 0), word(&out, 4)), (0x0300, 0)); // no fence
        assert_eq!((word(&out, 24), word(&out, 28), word(&out, 32), word(&out, 36)), (1, 30, 40, 0));
        assert_eq!((word(&out, 40), word(&out, 44), word(&out, 48), word(&out, 52)), (3, 2, 5, 0));
        // move_cursor: the same layout, the resource named, no hot spot.
        assert_eq!(move_cursor(&mut out, 0, 7, 8, 3), Some(CURSOR_COMMAND_SIZE));
        assert_eq!((word(&out, 0), word(&out, 24), word(&out, 28), word(&out, 32), word(&out, 40), word(&out, 44)), (0x0301, 0, 7, 8, 3, 0));
        assert_eq!(update_cursor(&mut out[..55], 0, 0, 0, 0, 0, 0), None);
    }

    #[test]
    fn the_cursor_goes_on_the_scanout_that_holds_it() {
        let left = Rect { x: 0, y: 0, width: 2560, height: 1440 };
        let right = Rect { x: 2560, y: 0, width: 1024, height: 768 };
        let shown = [(0, left), (1, right)];
        assert_eq!(cursor_place(&shown, 0, 0), Some((0, 0, 0)));
        assert_eq!(cursor_place(&shown, 2559, 1439), Some((0, 2559, 1439)));
        // Across the edge: the second scanout, at its own place.
        assert_eq!(cursor_place(&shown, 2560, 10), Some((1, 0, 10)));
        assert_eq!(cursor_place(&shown, 3583, 767), Some((1, 1023, 767)));
        // Below the shorter one, past the right: on none.
        assert_eq!(cursor_place(&shown, 3000, 800), None);
        assert_eq!(cursor_place(&shown, 3584, 0), None);
        assert_eq!(cursor_place(&[], 0, 0), None);
    }

    #[test]
    fn a_cursor_s_picture_goes_top_left_the_rest_clear() {
        let side = CURSOR_SIZE as usize;
        let mut out = std::vec![7u32; side * side];
        // 2x3: each pixel its own value, little-endian bytes.
        let pixels: std::vec::Vec<u8> = (1u32..=6).flat_map(|p| (0xFF00_0000 | p).to_le_bytes()).collect();
        assert!(cursor_image(&pixels, 2, 3, &mut out));
        assert_eq!((out[0], out[1], out[side], out[2 * side + 1]), (0xFF00_0001, 0xFF00_0002, 0xFF00_0003, 0xFF00_0006));
        assert_eq!(out.iter().filter(|&&p| p != 0).count(), 6);
        // Too big, or the bytes not its size: refused, all clear.
        out.fill(7);
        assert!(!cursor_image(&std::vec![0xFF; 65 * 4], 65, 1, &mut out));
        assert!(out.iter().all(|&p| p == 0));
        assert!(!cursor_image(&pixels[..20], 2, 3, &mut out));
        assert!(!cursor_image(&[], 0, 0, &mut out));
        assert!(!cursor_image(&pixels, 2, 3, &mut out[..side]));
        // The whole 64x64.
        assert!(cursor_image(&std::vec![0xFF; side * side * 4], 64, 64, &mut out));
        assert!(out.iter().all(|&p| p == u32::MAX));
    }

    #[test]
    fn the_display_info_answer_gives_the_enabled_scanouts() {
        let mut answer_bytes = [0u8; DISPLAY_INFO_SIZE];
        answer_bytes[0..4].copy_from_slice(&OK_DISPLAY_INFO.to_le_bytes());
        // Scanout 0: 1280x800, enabled.
        for (k, v) in [0u32, 0, 1280, 800, 1].iter().enumerate() {
            answer_bytes[HEADER + 4 * k..HEADER + 4 * k + 4].copy_from_slice(&v.to_le_bytes());
        }
        let found = displays(&answer_bytes).unwrap();
        assert_eq!(found[0], Some(Rect { x: 0, y: 0, width: 1280, height: 800 }));
        assert!(found[1..].iter().all(Option::is_none));
        assert_eq!(displays(&answer_bytes[..100]), None);
        assert_eq!(answer(&answer_bytes), Some(OK_DISPLAY_INFO));
        assert_eq!(answer(&[1, 2]), None);
        answer_bytes[0] = 0;
        assert_eq!(displays(&answer_bytes), None);
    }

    #[test]
    fn the_mode_is_the_biggest_that_fits() {
        let sizes = [(1920, 1080), (1280, 800), (1024, 768), (800, 600), (640, 480)];
        let two_mib = 2 << 20;
        assert_eq!(mode(Some((1280, 800)), &sizes, 8 << 20), Some((1280, 800)), "the display's own");
        assert_eq!(mode(Some((1280, 800)), &sizes, two_mib), Some((800, 600)), "the biggest in 2 MiB");
        assert_eq!(mode(None, &sizes, two_mib), Some((800, 600)));
        assert_eq!(mode(Some((700, 500)), &sizes, two_mib), Some((700, 500)), "its own, as it fits");
        // Its own too big for the room: the biggest no wider or taller
        // than it - not 1024x768, taller than 700.
        assert_eq!(mode(Some((1100, 700)), &sizes, two_mib), Some((800, 600)));
        assert_eq!(mode(None, &sizes, 1000), None);
    }

    fn r(x: u32, y: u32, width: u32, height: u32) -> Rect {
        Rect { x, y, width, height }
    }

    #[test]
    fn a_batch_keeps_far_apart_changes_apart() {
        // The arrow at the top left, the clock at the bottom right of an
        // 800x600 screen: two small copies, not the whole screen.
        let mut batch = Batch::default();
        batch.add(r(0, 0, 16, 16));
        batch.add(r(740, 580, 60, 20));
        assert_eq!(batch.rects(), &[r(0, 0, 16, 16), r(740, 580, 60, 20)]);
        assert_eq!(batch.area(), 256 + 1200);
        assert_eq!(r(0, 0, 16, 16).union(&r(740, 580, 60, 20)).area(), 800 * 600);
    }

    #[test]
    fn a_batch_drops_what_is_covered_and_ignores_the_empty() {
        let mut batch = Batch::default();
        batch.add(r(10, 10, 5, 5));
        batch.add(r(0, 0, 100, 100)); // covers the first
        batch.add(r(20, 20, 10, 10)); // inside the second
        batch.add(r(500, 0, 0, 30)); // empty
        assert_eq!(batch.rects(), &[r(0, 0, 100, 100)]);
    }

    #[test]
    fn a_batch_joins_rectangles_that_mostly_overlap() {
        // A window dragged a pixel: its old and new frames, one copy.
        let mut batch = Batch::default();
        batch.add(r(100, 100, 300, 200));
        batch.add(r(101, 100, 300, 200));
        assert_eq!(batch.rects(), &[r(100, 100, 301, 200)]);
        // Touching corners only: the union wastes more than it saves.
        batch.add(r(401, 300, 10, 10));
        assert_eq!(batch.rects().len(), 2);
    }

    #[test]
    fn a_full_batch_joins_the_cheapest_pair() {
        let mut batch = Batch::default();
        // Eight squares far apart along a row...
        for n in 0..BATCH_MAX as u32 {
            batch.add(r(n * 100, 0, 10, 10));
        }
        assert_eq!(batch.rects().len(), BATCH_MAX);
        // ...and a ninth right beside the fourth: those two are joined,
        // wasting nothing, and the rest stay as they were.
        batch.add(r(310, 0, 10, 10));
        assert_eq!(batch.rects().len(), BATCH_MAX);
        assert!(batch.rects().contains(&r(300, 0, 20, 10)));
        assert_eq!(batch.area(), 9 * 100);
        // Many more, all apart: never more than it holds, and every
        // change still inside some rectangle.
        let mut added = Vec::new();
        for n in 0..40u32 {
            let one = r((n * 37) % 790, (n * 53) % 590, 10, 10);
            batch.add(one);
            added.push(one);
            assert!(batch.rects().len() <= BATCH_MAX);
        }
        for one in added.iter() {
            assert!(batch.rects().iter().any(|had| had.covers(one)), "{one:?} lost");
        }
    }

    /// A monitor's EDID 1.4 base block (edid-2): `RHT`, "QEMU Monitor",
    /// its own mode `w` x `h` at about 60 Hz in the first descriptor,
    /// and standard timings 1152x864 (4:3), 1280x1024 (5:4), 1600x1200
    /// (4:3) - laid out by the VESA standard, read back by `edid`.
    fn monitor_edid(w: u32, h: u32) -> [u8; 128] {
        let mut b = [0u8; 128];
        b[..8].copy_from_slice(&[0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0]);
        b[8..10].copy_from_slice(&[0x49, 0x14]); // R H T
        (b[18], b[19], b[20], b[21], b[22], b[24]) = (1, 4, 0x80, 32, 20, 0x02);
        b[38..54].fill(0x01); // empty standard timing slots...
        b[38..44].copy_from_slice(&[113, 0x4F, 129, 0x80, 169, 0x40]); // ...but three
        // The detailed timing: blanking 160 x 30, clock for 60 Hz.
        let (hb, vb) = (160u32, 30u32);
        let clock = (w + hb) * (h + vb) * 60 / 10_000;
        let d = &mut b[54..72];
        d[0..2].copy_from_slice(&(clock as u16).to_le_bytes());
        (d[2], d[3], d[4]) = (w as u8, hb as u8, ((w >> 8) << 4 | hb >> 8) as u8);
        (d[5], d[6], d[7]) = (h as u8, vb as u8, ((h >> 8) << 4 | vb >> 8) as u8);
        (d[8], d[9], d[10], d[17]) = (48, 32, 0x35, 0x18);
        // The name, then two empty descriptors (tag 10).
        b[72..77].copy_from_slice(&[0, 0, 0, 0xFC, 0]);
        b[77..90].copy_from_slice(b"QEMU Monitor\n");
        b[93] = 0x10;
        b[111] = 0x10;
        let sum = b[..127].iter().fold(0u8, |s, &x| s.wrapping_add(x));
        b[127] = 0u8.wrapping_sub(sum);
        b
    }

    /// GET_EDID's answer as a device writes it: OK_EDID, the size, the
    /// blob, zeros after it.
    fn edid_answer(blob: &[u8]) -> [u8; EDID_ANSWER_SIZE] {
        let mut a = [0u8; EDID_ANSWER_SIZE];
        a[0..4].copy_from_slice(&OK_EDID.to_le_bytes());
        a[HEADER..HEADER + 4].copy_from_slice(&(blob.len() as u32).to_le_bytes());
        a[HEADER + 8..HEADER + 8 + blob.len()].copy_from_slice(blob);
        a
    }

    /// What the driver takes from a monitor (user/src/bin/gpu.rs): the
    /// preferred, and its modes but the interlaced.
    type Size = (u32, u32);

    fn monitor_sizes(e: &edid::Monitor) -> (Option<Size>, Vec<Size>) {
        let sizes = e.modes().filter(|m| !m.interlaced).map(|m| (m.width, m.height)).collect();
        (e.preferred().filter(|t| !t.interlaced).map(|t| (t.width, t.height)), sizes)
    }

    #[test]
    fn get_edid_is_laid_out_as_the_specification_has_it() {
        // struct virtio_gpu_get_edid: the header, le32 scanout, le32
        // padding - 32 bytes, unfenced.
        let mut out = [0xAAu8; 64];
        assert_eq!(get_edid(&mut out, 2), Some(32));
        assert_eq!((word(&out, 0), word(&out, 4), word(&out, 24), word(&out, 28)), (0x010a, 0, 2, 0));
        assert!(out[8..24].iter().all(|&b| b == 0), "fence, context and ring zero");
        assert_eq!(get_edid(&mut out[..31], 0), None);
        // The answer has room for it, and the feature is bit 1.
        assert_eq!((EDID_ANSWER_SIZE, OK_EDID, FEATURE_EDID), (1056, 0x1104, 2));
        assert_eq!(WANTED & FEATURE_EDID, FEATURE_EDID);
    }

    #[test]
    fn an_edid_answer_gives_the_monitor() {
        let blob = monitor_edid(1920, 1080);
        let answer_bytes = edid_answer(&blob);
        let got = edid(&answer_bytes).unwrap();
        assert_eq!(got, &blob[..]);
        let monitor = edid::Monitor::parse(got).unwrap();
        assert_eq!(monitor.edid.summary().to_string(), "RHT \"QEMU Monitor\" (EDID 1.4), its own mode 1920x1080 at 60 Hz");
        let (preferred, sizes) = monitor_sizes(&monitor);
        assert_eq!(preferred, Some((1920, 1080)));
        assert_eq!(sizes, [(1920, 1080), (1152, 864), (1280, 1024), (1600, 1200)]);
        // A blob of 256 bytes (an extension block after the base one,
        // as QEMU's is): all of it handed over, the base block read.
        let mut two = [0u8; 256];
        two[..128].copy_from_slice(&blob);
        let answer_bytes = edid_answer(&two);
        assert_eq!(edid(&answer_bytes).map(<[u8]>::len), Some(256));
        assert_eq!(edid::Monitor::parse(edid(&answer_bytes).unwrap()), Ok(monitor));
        // k217-modes-1: counted (byte 126) and a CTA block - QEMU's DTA
        // block, codes 125, 101, 96, 89, 31 and 97 - its modes come after
        // the base block's, and choose a size as any monitor mode does.
        two[126] = 1;
        two[127] = two[127].wrapping_sub(1);
        two[128..139].copy_from_slice(&[0x02, 0x03, 0x0B, 0x00, 0x46, 125, 101, 96, 89, 31, 97]);
        two[255] = 0u8.wrapping_sub(two[128..255].iter().fold(0u8, |s, &x| s.wrapping_add(x)));
        let answer_bytes = edid_answer(&two);
        let monitor = edid::Monitor::parse(edid(&answer_bytes).unwrap()).unwrap();
        assert!(monitor.cta.is_some());
        let (preferred, sizes) = monitor_sizes(&monitor);
        assert_eq!(preferred, Some((1920, 1080)));
        assert_eq!(sizes, [(1920, 1080), (1152, 864), (1280, 1024), (1600, 1200), (5120, 2160), (4096, 2160), (3840, 2160), (2560, 1080), (1920, 1080), (3840, 2160)]);
        // No own size, 1920x1080 too big for the room: the biggest of the
        // monitor's that fits, now 2560x1080 from the CTA block.
        let room = 2560 * 1080 * 4;
        assert_eq!(mode_for_monitor(None, Some((3840, 2400)), &sizes, &[(800, 600)], room), Some((2560, 1080)));
    }

    #[test]
    fn a_bad_edid_answer_is_ignored() {
        let blob = monitor_edid(1280, 800);
        let good = edid_answer(&blob);
        // An error (ERR_INVALID_SCANOUT, 0x1203) or another answer.
        let mut error = good;
        error[0..4].copy_from_slice(&0x1203u32.to_le_bytes());
        assert_eq!(edid(&error), None);
        let mut other = good;
        other[0..4].copy_from_slice(&OK_NODATA.to_le_bytes());
        assert_eq!(edid(&other), None);
        // A size of 0, or more than the answer has room for.
        for size in [0u32, 1025, u32::MAX] {
            let mut bad = good;
            bad[HEADER..HEADER + 4].copy_from_slice(&size.to_le_bytes());
            assert_eq!(edid(&bad), None, "size {size}");
        }
        // Cut short: shorter than its size says, or than a header.
        assert_eq!(edid(&good[..HEADER + 8 + 100]), None);
        assert_eq!(edid(&good[..HEADER + 2]), None);
        assert_eq!(edid(&good[..3]), None);
        // An answer that is OK but whose blob is no EDID: the parser
        // refuses it, and the driver goes on as without one.
        let mut broken = blob;
        broken[60] ^= 1;
        assert_eq!(edid::Edid::parse(edid(&edid_answer(&broken)).unwrap()), Err(edid::Error::BadChecksum(1)));
        assert_eq!(edid::Edid::parse(edid(&edid_answer(&[0u8; 128])).unwrap()), Err(edid::Error::BadHeader));
        // Too short to be one.
        assert_eq!(edid::Edid::parse(edid(&edid_answer(&blob[..100])).unwrap()), Err(edid::Error::TooShort(100)));
    }

    #[test]
    fn without_a_monitor_the_mode_is_the_old_one() {
        // No EDID (no FEATURE_EDID, or a bad blob): exactly `mode`, for
        // every screen and room tried.
        let sizes = [(1920, 1080), (1280, 800), (1280, 720), (1024, 768), (800, 600), (640, 480)];
        let screens = [None, Some((1280, 800)), Some((1100, 700)), Some((700, 500)), Some((2560, 1440)), Some((640, 480))];
        for screen in screens {
            for room in [1000, 1 << 20, 2 << 20, 3 << 20, 4 << 20, 8 << 20, 16 << 20, 32 << 20] {
                assert_eq!(mode_for_monitor(screen, None, &[], &sizes, room), mode(screen, &sizes, room), "{screen:?} in {room}");
            }
        }
    }

    #[test]
    fn the_monitor_s_modes_come_before_the_common_sizes() {
        let sizes = [(1920, 1080), (1280, 800), (1280, 720), (1024, 768), (800, 600), (640, 480)];
        let (preferred, monitor) = monitor_sizes(&edid::Monitor::parse(&monitor_edid(1920, 1080)).unwrap());
        // Its own size fits: that, as before.
        assert_eq!(mode_for_monitor(Some((1920, 1080)), preferred, &monitor, &sizes, 8 << 20), Some((1920, 1080)));
        // 7 MiB: not 1920x1080 (7.9 MiB) nor 1600x1200 (7.3 MiB, and
        // taller) - 1280x1024 (5 MiB), the monitor's biggest that fits,
        // where the common sizes would give 1280x800.
        assert_eq!(mode_for_monitor(Some((1920, 1080)), preferred, &monitor, &sizes, 7 << 20), Some((1280, 1024)));
        assert_eq!(mode(Some((1920, 1080)), &sizes, 7 << 20), Some((1280, 800)));
        // 4 MiB: 1152x864 (3.8 MiB).
        assert_eq!(mode_for_monitor(Some((1920, 1080)), preferred, &monitor, &sizes, 4 << 20), Some((1152, 864)));
        // 2 MiB: none of the monitor's fits - the common sizes' 800x600.
        assert_eq!(mode_for_monitor(Some((1920, 1080)), preferred, &monitor, &sizes, 2 << 20), Some((800, 600)));
        // The display said no size: the monitor's preferred, if it fits.
        assert_eq!(mode_for_monitor(None, preferred, &monitor, &sizes, 8 << 20), Some((1920, 1080)));
        // Of two of the same area the first is kept.
        assert_eq!(mode_for_monitor(None, None, &[(1000, 600), (600, 1000)], &sizes, 4 << 20), Some((1000, 600)));
        assert_eq!(mode_for_monitor(None, None, &[], &sizes, 0), None);
    }
}
