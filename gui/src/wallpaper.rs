//! The desktop's picture (K231): which of its pixels goes where on the
//! desk. The display draws it; this is the arithmetic, tested on the
//! host.
//!
//! "Cover", as other desktops' "fill": the picture made as big as the
//! desk needs, proportions kept, the middle shown and what is beyond the
//! desk's sides cut. Not stretched (faces would be wide or tall), and
//! not fitted with bars (the desk's own background would show round it).

/// The part of a `picture` (width, height) shown on a `desk` of (width,
/// height), as (x, y, width, height) in the picture's pixels: the middle
/// of it, with the desk's proportions. None for an empty picture or desk.
pub fn cover(picture: (u32, u32), desk: (u32, u32)) -> Option<(u32, u32, u32, u32)> {
    let (pw, ph) = (u64::from(picture.0), u64::from(picture.1));
    let (dw, dh) = (u64::from(desk.0), u64::from(desk.1));
    if pw == 0 || ph == 0 || dw == 0 || dh == 0 {
        return None;
    }
    // Wider than the desk (pw/ph > dw/dh): all its height, the middle of
    // its width; else all its width, the middle of its height. At least
    // one pixel each way.
    let (vw, vh) = if pw * dh > ph * dw { (((ph * dw) / dh).max(1), ph) } else { (pw, ((pw * dh) / dw).max(1)) };
    Some((((pw - vw) / 2) as u32, ((ph - vh) / 2) as u32, vw as u32, vh as u32))
}

/// Which picture pixel, in one direction, the desk's pixel `at` shows:
/// `shown` = (first, count) from `cover`, over a desk `length` long.
/// Nearest, not averaged: the display samples once a pixel as it draws.
pub fn source(at: u32, length: u32, shown: (u32, u32)) -> u32 {
    let (first, count) = shown;
    first + ((u64::from(at.min(length.saturating_sub(1))) * u64::from(count)) / u64::from(length.max(1))) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_proportions_show_all_of_it() {
        assert_eq!(cover((1920, 1080), (1280, 720)), Some((0, 0, 1920, 1080)));
        assert_eq!(cover((640, 360), (1920, 1080)), Some((0, 0, 640, 360)));
    }

    #[test]
    fn a_wider_picture_loses_its_sides_a_taller_one_its_top_and_foot() {
        // 2:1 on 4:3 - all 600 rows, the middle 800 of 1200 columns.
        assert_eq!(cover((1200, 600), (1024, 768)), Some((200, 0, 800, 600)));
        // 1:2 on 4:3 - all 300 columns, the middle 225 of 600 rows.
        assert_eq!(cover((300, 600), (1024, 768)), Some((0, 187, 300, 225)));
    }

    #[test]
    fn nothing_to_show_or_nowhere_to_show_it() {
        assert_eq!(cover((0, 10), (100, 100)), None);
        assert_eq!(cover((10, 10), (100, 0)), None);
        // A line of a picture still shows one pixel's worth.
        assert_eq!(cover((1, 1000), (1000, 1)), Some((0, 499, 1, 1)));
    }

    #[test]
    fn each_desk_pixel_reads_inside_what_is_shown() {
        let (x, y, w, h) = cover((1200, 600), (1024, 768)).unwrap();
        // The corners map to the shown part's corners.
        assert_eq!(source(0, 1024, (x, w)), 200);
        assert_eq!(source(1023, 1024, (x, w)), 200 + 799);
        assert_eq!(source(0, 768, (y, h)), 0);
        assert_eq!(source(767, 768, (y, h)), 599);
        // Never past the end, whatever `at` is.
        for at in [0, 1, 511, 1023, 5000] {
            let sx = source(at, 1024, (x, w));
            assert!((200..1000).contains(&sx), "{at} -> {sx}");
        }
        // A small picture on a big desk: each pixel shown several times.
        assert_eq!((source(0, 1920, (0, 640)), source(2, 1920, (0, 640)), source(3, 1920, (0, 640))), (0, 0, 1));
    }
}
