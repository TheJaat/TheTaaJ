//! A program's shared-memory window as the compositor's texture (K229's
//! part 4, k229-blend-2): what the GPU's driver keeps and works out to
//! keep a copy of a window's pixels on the host, so that the window is
//! drawn into the screen by the GPU (a BLIT, or a blended draw when it
//! is translucent) like a window a program drew with the GPU - and
//! nothing that needs the device, so all of it is tested on the build
//! machine.
//!
//! The path: the display hands the driver a READ-only handle of the
//! window's memory with its size (gpu.idl's Adopt). The driver makes a
//! 2D texture of the driver's own in its compositor's context, backed
//! either by that memory itself - mapped for the device to read only,
//! through the IOMMU (`DMA_MAP` without WRITE), so the host reads the
//! program's pixels and the guest copies nothing - or, with no IOMMU, by
//! DMA memory of the driver's, into which it copies the rows that
//! changed. Then each frame the display names the rectangle of the
//! window its program damaged (Upload): the driver copies those rows (no
//! IOMMU) and sends one TRANSFER_TO_HOST_3D for that box, before the
//! batch's blits. The display then composes nothing of that window on
//! the CPU where the GPU draws it.
//!
//! The rules kept here, and tested:
//! - The texture is the driver's: made by it, numbered by it, attached
//!   to the compositor's context only. No program's context can name it
//!   (a program's streams are checked against its own resources).
//! - The driver only reads the window's memory (a READ handle; the
//!   device's mapping is read-only), and only inside it: an Adopt whose
//!   rows do not fit the memory is refused (`Adopt::fits`), an upload is
//!   cut to the texture (`cut`), and the copy reads only rows inside it
//!   (`copy_rows`).
//! - One texture a window; a second Adopt for the same window replaces
//!   the first (a resized window's new memory).

use crate::gpu::{Rect, RECORD};

/// The display's records (gpu.idl), below blend's Shade.
pub const MARK_ADOPT: u32 = u32::MAX - 11;
pub const MARK_UPLOAD: u32 = u32::MAX - 12;

/// The biggest side of a window's texture: the most every GL that
/// virglrenderer runs on gives (GL_MAX_TEXTURE_SIZE is at least 8192 on
/// any GL 4 or GLES 3 driver; screens here are at most 2560 wide).
pub const SIDE_MAX: u32 = 8192;

/// The most windows with textures at once: their DMA memory, without an
/// IOMMU, is the GPU's screens' budget (32 MiB, abi's
/// SCREENS_PAGES_MAX), which the screens and programs' arenas share.
pub const TEXTURES_MAX: usize = 16;

/// The most Upload records a batch carries: one a window a frame, from
/// the display (it joins a window's damage into one rectangle).
pub const UPLOADS_MAX: usize = 32;

/// An Adopt record: window `window`'s memory, `width` x `height` pixels
/// of 32 bits, rows `stride` bytes apart.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Adopt {
    pub window: u32,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
}

impl Adopt {
    /// Whether its sizes make sense and its rows lie inside `memory`
    /// bytes: each side 1 to SIDE_MAX, rows at least a row of pixels
    /// apart and 4-aligned, the last row's end inside the memory.
    pub fn fits(&self, memory: u64) -> bool {
        let (w, h, s) = (u64::from(self.width), u64::from(self.height), u64::from(self.stride));
        (1..=SIDE_MAX).contains(&self.width) && (1..=SIDE_MAX).contains(&self.height) && s >= w * 4 && s % 4 == 0 && (h - 1) * s + w * 4 <= memory
    }

    /// The bytes its pixels span in the memory (rows `stride` apart).
    pub fn bytes(&self) -> u64 {
        u64::from(self.height) * u64::from(self.stride)
    }
}

pub fn adopt_record(a: &Adopt) -> Option<[u8; RECORD]> {
    if a.width > 0xFFFF || a.height > 0xFFFF {
        return None;
    }
    Some(crate::compose::record([MARK_ADOPT, a.window, a.width | (a.height << 16), a.stride]))
}

pub fn adopt_of(f: [u32; 4]) -> Option<Adopt> {
    (f[0] == MARK_ADOPT).then(|| Adopt { window: f[1], width: f[2] & 0xFFFF, height: f[2] >> 16, stride: f[3] })
}

/// An Upload record: the rectangle of window `window`'s pixels (in the
/// window's own pixels) its program drew since the last.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Upload {
    pub window: u32,
    pub rect: Rect,
}

pub fn upload_record(u: &Upload) -> Option<[u8; RECORD]> {
    let r = u.rect;
    if [r.x, r.y, r.width, r.height].iter().any(|&v| v > 0xFFFF) {
        return None;
    }
    Some(crate::compose::record([MARK_UPLOAD, u.window, r.x | (r.y << 16), r.width | (r.height << 16)]))
}

pub fn upload_of(f: [u32; 4]) -> Option<Upload> {
    (f[0] == MARK_UPLOAD).then(|| Upload { window: f[1], rect: Rect { x: f[2] & 0xFFFF, y: f[2] >> 16, width: f[3] & 0xFFFF, height: f[3] >> 16 } })
}

/// `r` cut to a texture `width` x `height`: None if nothing is left.
pub fn cut(r: Rect, width: u32, height: u32) -> Option<Rect> {
    if r.x >= width || r.y >= height {
        return None;
    }
    let right = r.x.saturating_add(r.width).min(width);
    let bottom = r.y.saturating_add(r.height).min(height);
    (right > r.x && bottom > r.y).then(|| Rect { x: r.x, y: r.y, width: right - r.x, height: bottom - r.y })
}

/// The transfer of `r` (already cut to the texture) from guest memory
/// whose rows are `stride` bytes apart, the texture's pixel (0, 0) at
/// its start: the box, where its first pixel is, the stride.
pub fn transfer(r: Rect, stride: u32) -> crate::virgl::Transfer3d {
    crate::virgl::Transfer3d {
        area: crate::virgl::flat(r),
        offset: u64::from(r.y) * u64::from(stride) + u64::from(r.x) * 4,
        level: 0,
        stride,
        layer_stride: 0,
    }
}

/// The rows of `r` (cut to the texture already) copied from `from` to
/// `to`, both with rows `stride` bytes apart and pixel (0, 0) at their
/// start - the copy path, without an IOMMU. False (nothing copied) if a
/// row would fall outside either.
pub fn copy_rows(from: &[u8], to: &mut [u8], stride: u32, r: Rect) -> bool {
    if r.is_empty() {
        return true;
    }
    let (stride, x, width) = (stride as usize, r.x as usize * 4, r.width as usize * 4);
    let end = (r.y as usize + r.height as usize - 1) * stride + x + width;
    if x + width > stride || end > from.len() || end > to.len() {
        return false;
    }
    for row in r.y as usize..r.y as usize + r.height as usize {
        let at = row * stride + x;
        to[at..at + width].copy_from_slice(&from[at..at + width]);
    }
    true
}

/// A batch's uploads: one rectangle a window, the union of what came.
#[derive(Clone, Copy, Debug)]
pub struct Uploads {
    list: [Upload; UPLOADS_MAX],
    count: usize,
    /// Uploads dropped for want of room (the window's texture is then
    /// stale there until its next damage: counted, said by the driver).
    pub dropped: u32,
}

impl Default for Uploads {
    fn default() -> Uploads {
        Uploads { list: [Upload::default(); UPLOADS_MAX], count: 0, dropped: 0 }
    }
}

impl Uploads {
    pub fn add(&mut self, u: Upload) {
        if u.rect.is_empty() {
            return;
        }
        if let Some(had) = self.list[..self.count].iter_mut().find(|had| had.window == u.window) {
            had.rect = had.rect.union(&u.rect);
            return;
        }
        if self.count == UPLOADS_MAX {
            self.dropped += 1;
            return;
        }
        self.list[self.count] = u;
        self.count += 1;
    }

    pub fn absorb(&mut self, other: &Uploads) {
        for &u in other.iter() {
            self.add(u);
        }
        self.dropped += other.dropped;
    }

    pub fn iter(&self) -> impl Iterator<Item = &Upload> {
        self.list[..self.count].iter()
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
}

/// gallium's PIPE_TEXTURE_2D and virgl's VIRGL_BIND_SAMPLER_VIEW: a
/// window's texture is a 2D texture read by BLITs and draws.
pub const TARGET_2D: u32 = 2;
pub const BIND_SAMPLER_VIEW: u32 = 1 << 3;

/// A window's texture as RESOURCE_CREATE_3D makes it: 2D, B8G8R8X8 (a
/// window's 0x00RRGGBB pixels, little-endian - the screen's format; its
/// top byte is not alpha), one level, one layer. Not Y_0_TOP: its rows
/// go in as the GL's rows from 0, the picture's top row the texture's
/// row 0 - as a program's shared texture holds them (compose::place's
/// source box, `blend::quad_vertices`' texels). (Made Y_0_TOP, the host
/// turned the rows over as they went in: k229-blend-2's Bugs.)
pub fn resource(width: u32, height: u32) -> crate::virgl::Resource3d {
    crate::virgl::Resource3d {
        target: TARGET_2D,
        format: crate::blend::FORMAT_B8G8R8X8,
        bind: BIND_SAMPLER_VIEW,
        width,
        height,
        depth: 1,
        array_size: 1,
        last_level: 0,
        nr_samples: 0,
        flags: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_there_and_back() {
        let a = Adopt { window: 7, width: 640, height: 480, stride: 2560 };
        assert_eq!(adopt_of(crate::compose::fields(&adopt_record(&a).unwrap()).unwrap()), Some(a));
        assert!(adopt_record(&Adopt { width: 0x10000, ..a }).is_none());
        assert!(adopt_of([MARK_UPLOAD, 7, 0, 0]).is_none());
        let u = Upload { window: 9, rect: Rect { x: 3, y: 0xFFFF, width: 1, height: 2 } };
        assert_eq!(upload_of(crate::compose::fields(&upload_record(&u).unwrap()).unwrap()), Some(u));
        assert!(upload_record(&Upload { rect: Rect { width: 0x10000, ..u.rect }, ..u }).is_none());
        assert!(upload_of([MARK_ADOPT, 9, 0, 0]).is_none());
        // Below every mark before them, above any screen's x.
        assert!(MARK_UPLOAD < MARK_ADOPT && MARK_ADOPT < crate::blend::MARK_SHADE);
        assert!(MARK_UPLOAD > 1 << 16);
    }

    #[test]
    fn an_adopt_fits_its_memory() {
        let a = Adopt { window: 1, width: 640, height: 480, stride: 2560 };
        assert!(a.fits(2560 * 480));
        assert!(!a.fits(2560 * 480 - 1), "the last row's last byte outside");
        // The last row needs only its pixels, not the whole stride.
        let padded = Adopt { stride: 2564, ..a };
        assert!(padded.fits(2564 * 479 + 2560));
        assert!(!padded.fits(2564 * 479 + 2559));
        assert!(!Adopt { stride: 2556, ..a }.fits(u64::MAX), "rows overlap");
        assert!(!Adopt { stride: 2562, ..a }.fits(u64::MAX), "not 4-aligned");
        assert!(!Adopt { width: 0, ..a }.fits(u64::MAX));
        assert!(!Adopt { height: 0, ..a }.fits(u64::MAX));
        assert!(!Adopt { width: SIDE_MAX + 1, stride: (SIDE_MAX + 1) * 4, ..a }.fits(u64::MAX));
        assert!(Adopt { width: SIDE_MAX, height: SIDE_MAX, stride: SIDE_MAX * 4, ..a }.fits(u64::from(SIDE_MAX) * u64::from(SIDE_MAX) * 4));
        assert_eq!(a.bytes(), 2560 * 480);
    }

    #[test]
    fn uploads_are_cut_and_transferred_from_their_rows() {
        let r = Rect { x: 600, y: 470, width: 100, height: 100 };
        assert_eq!(cut(r, 640, 480), Some(Rect { x: 600, y: 470, width: 40, height: 10 }));
        assert_eq!(cut(r, 600, 480), None);
        assert_eq!(cut(r, 640, 470), None);
        assert_eq!(cut(Rect { x: 5, y: 5, width: 0, height: 3 }, 640, 480), None);
        assert_eq!(cut(Rect { x: 5, y: 5, width: u32::MAX, height: u32::MAX }, 640, 480), Some(Rect { x: 5, y: 5, width: 635, height: 475 }), "no overflow");
        let t = transfer(Rect { x: 3, y: 2, width: 10, height: 4 }, 2560);
        assert_eq!((t.offset, t.stride, t.area.x, t.area.y, t.area.width, t.area.height, t.area.depth), (2 * 2560 + 12, 2560, 3, 2, 10, 4, 1));
        // The transfer's last byte is the rectangle's last pixel's.
        assert_eq!(crate::virgl::transfer_end(&t, 40), Some(5 * 2560 + 12 + 40));
    }

    #[test]
    fn rows_are_copied_and_nothing_else() {
        let stride = 16u32; // four pixels a row
        let from: Vec<u8> = (0..64u8).collect();
        let mut to = vec![0xEEu8; 64];
        assert!(copy_rows(&from, &mut to, stride, Rect { x: 1, y: 1, width: 2, height: 2 }));
        for (n, &b) in to.iter().enumerate() {
            let (row, column) = (n / 16, (n % 16) / 4);
            let inside = (1..3).contains(&row) && (1..3).contains(&column);
            assert_eq!(b, if inside { n as u8 } else { 0xEE }, "byte {n}");
        }
        // A rectangle past either end, or wider than a row: nothing.
        let mut to = vec![0xEEu8; 64];
        assert!(!copy_rows(&from, &mut to, stride, Rect { x: 0, y: 3, width: 4, height: 2 }));
        assert!(!copy_rows(&from, &mut to[..60], stride, Rect { x: 0, y: 3, width: 4, height: 1 }));
        assert!(!copy_rows(&from, &mut to, stride, Rect { x: 3, y: 0, width: 2, height: 1 }));
        assert!(to.iter().all(|&b| b == 0xEE));
        assert!(copy_rows(&from, &mut to, stride, Rect { x: 0, y: 3, width: 4, height: 1 }), "the very last row fits");
        assert_eq!(&to[48..], &from[48..]);
        assert!(copy_rows(&from, &mut to, stride, Rect { x: 0, y: 0, width: 0, height: 0 }));
        assert!(copy_rows(&from, &mut to, stride, Rect { x: 0, y: 9, width: 4, height: 0 }), "empty: nothing to do, wherever");
    }

    #[test]
    fn a_window_has_one_upload_a_batch() {
        let mut ups = Uploads::default();
        ups.add(Upload { window: 1, rect: Rect { x: 0, y: 0, width: 10, height: 10 } });
        ups.add(Upload { window: 2, rect: Rect { x: 5, y: 5, width: 1, height: 1 } });
        ups.add(Upload { window: 1, rect: Rect { x: 20, y: 30, width: 5, height: 5 } });
        ups.add(Upload { window: 3, rect: Rect { x: 0, y: 0, width: 0, height: 5 } });
        let got: Vec<Upload> = ups.iter().copied().collect();
        assert_eq!(got, vec![Upload { window: 1, rect: Rect { x: 0, y: 0, width: 25, height: 35 } }, Upload { window: 2, rect: Rect { x: 5, y: 5, width: 1, height: 1 } }]);
        let mut full = Uploads::default();
        for w in 0..UPLOADS_MAX as u32 + 2 {
            full.add(Upload { window: w, rect: Rect { x: 0, y: 0, width: 1, height: 1 } });
        }
        assert_eq!((full.iter().count(), full.dropped), (UPLOADS_MAX, 2));
        let mut joined = Uploads::default();
        joined.absorb(&ups);
        joined.absorb(&full);
        assert_eq!(joined.iter().count(), UPLOADS_MAX);
        assert_eq!(joined.iter().find(|u| u.window == 1).unwrap().rect, Rect { x: 0, y: 0, width: 25, height: 35 });
        assert_eq!(joined.dropped, 2);
        assert!(!joined.is_empty() && Uploads::default().is_empty());
    }

    #[test]
    fn the_texture_is_a_2d_sampler_view_in_the_screens_format() {
        let r = resource(640, 480);
        assert_eq!((r.target, r.format, r.bind, r.width, r.height, r.depth, r.array_size, r.flags), (2, 2, 8, 640, 480, 1, 1, 0));
    }
}
