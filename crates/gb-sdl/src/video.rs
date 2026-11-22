//! Window geometry helpers. The picture size is a parameter: 160x144 for the Game Boy and the
//! game list, 240x160 for the Game Boy Advance.

/// Largest integer scale that fits the window (at least 1).
/// Deck 1280x800 -> 5 for both 160x144 (800x720) and 240x160 (1200x800); integer scaling keeps
/// pixels crisp.
pub fn integer_scale(win: (u32, u32), pic: (u32, u32)) -> u32 {
    (win.0 / pic.0).min(win.1 / pic.1).max(1)
}

/// Destination rectangle (x, y, w, h) centred in the window; the rest is letterbox.
pub fn dest_rect(win: (u32, u32), pic: (u32, u32)) -> (i32, i32, u32, u32) {
    let s = integer_scale(win, pic);
    let w = pic.0 * s;
    let h = pic.1 * s;
    (
        (win.0 as i32 - w as i32) / 2,
        (win.1 as i32 - h as i32) / 2,
        w,
        h,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: (u32, u32) = (160, 144);
    const GBA: (u32, u32) = (240, 160);

    #[test]
    fn steam_deck_screen_scales_by_five() {
        assert_eq!(integer_scale((1280, 800), GB), 5);
        assert_eq!(dest_rect((1280, 800), GB), (240, 40, 800, 720));
    }

    #[test]
    fn steam_deck_screen_fits_the_gba_picture_exactly_at_five() {
        assert_eq!(integer_scale((1280, 800), GBA), 5);
        assert_eq!(dest_rect((1280, 800), GBA), (40, 0, 1200, 800));
    }

    #[test]
    fn tiny_window_still_scales_by_one() {
        assert_eq!(integer_scale((100, 100), GB), 1);
        assert_eq!(integer_scale((100, 100), GBA), 1);
    }

    #[test]
    fn height_can_be_the_limit() {
        assert_eq!(integer_scale((1920, 1080), GB), 7);
        assert_eq!(integer_scale((1920, 1080), GBA), 6);
    }
}
