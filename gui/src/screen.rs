//! How big the desktop is drawn on a screen (K124): a screen of many
//! pixels in a small space - a laptop's 2560x1600, a 4K monitor - shows
//! text one pixel a pixel too small to read. Such a screen is *scaled*:
//! the desktop is laid out at its size divided by a whole number, and
//! each of its pixels shown as a square that many pixels wide. Worked
//! out the same by the window server and the terminal, from the screen's
//! size alone.
//!
//! A whole number keeps every pixel sharp (a font pixel is 2x2, never
//! 1.5). The screen's size is all there is to go by (its inches are
//! not known), so the rule is the usual one: 2560x1440 and more is
//! doubled - 2560x1600 laptops, 4K (3840x2160) and 5K monitors, with a
//! desktop of 1280x720 to 2560x1440 - and three times 1920x1080 and
//! more (8K) tripled.

/// The largest scale (`gfx::SCALE_MAX`: the arrow is drawn that big).
pub const MAX: u32 = 3;
/// The smallest screen doubled, and the smallest tripled.
pub const DOUBLED: (u32, u32) = (2560, 1440);
pub const TRIPLED: (u32, u32) = (5760, 3240);

/// The scale for a `width` x `height` screen: 1 to MAX.
pub fn scale(width: u32, height: u32) -> u32 {
    let at_least = |(w, h): (u32, u32)| width >= w && height >= h;
    1 + u32::from(at_least(DOUBLED)) + u32::from(at_least(TRIPLED))
}

/// The desktop's size on a `width` x `height` screen, scaled: what
/// windows are placed in and the pointer moves over.
pub fn desktop(width: u32, height: u32) -> (u32, u32) {
    let scale = scale(width, height);
    (width / scale, height / scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_screens_are_not_scaled() {
        for (width, height) in [(640, 480), (1024, 768), (1280, 800), (1920, 1080), (2559, 1440), (2560, 1439)] {
            assert_eq!(scale(width, height), 1, "{width}x{height}");
            assert_eq!(desktop(width, height), (width, height));
        }
    }

    #[test]
    fn fine_screens_are_scaled_by_a_whole_number() {
        assert_eq!(scale(2560, 1440), 2);
        assert_eq!(desktop(2560, 1600), (1280, 800));
        assert_eq!(desktop(3840, 2160), (1920, 1080), "4K, doubled");
        assert_eq!(desktop(5120, 2880), (2560, 1440), "5K, doubled");
        assert_eq!(desktop(7680, 4320), (2560, 1440), "8K, tripled");
        assert_eq!(scale(u32::MAX, u32::MAX), MAX);
        // An odd size: the last pixel or two shown as the desktop's edge.
        assert_eq!(desktop(2561, 1441), (1280, 720));
    }
}
