//! Per-pixel composition (GBATEK "LCD I/O Color Special Effects", "LCD I/O Window Feature",
//! "LCD OBJ - OAM Attributes" priority notes). This module owns every rule that decides the final
//! colour of a pixel from its layers; it is pure so it can be tested with synthetic inputs.
//!
//! 1. Layers hidden by the pixel's window region are dropped.
//! 2. The two front-most opaque layers are found: lower priority number first; at equal priority
//!    the OBJ is in front of every BG ("OBJ with the same priority as a BG is drawn on top") and
//!    a lower BG number is in front of a higher one; the backdrop is behind everything.
//! 3. If the region allows colour effects: a semi-transparent OBJ on top blends with a second
//!    target below it regardless of the BLDCNT mode; otherwise the BLDCNT mode applies (alpha needs
//!    the top layer in the first-target set and the next layer in the second-target set; brighten
//!    and darken need only the top layer in the first-target set). A semi-transparent OBJ that
//!    blends gets no brightness effect ("the semi-transparency wins").

use super::render::TRANSPARENT;
use super::window::{WIN_EFFECTS, WIN_OBJ};

/// Layer numbers as BLDCNT orders its target bits: BG0-3, OBJ, backdrop.
pub const LAYER_OBJ: usize = 4;
pub const LAYER_BACKDROP: usize = 5;

// BLDCNT (GBATEK).
const BLDCNT_MODE_SHIFT: u16 = 6;
const BLDCNT_SECOND_SHIFT: u16 = 8;
const MODE_ALPHA: u16 = 1;
const MODE_BRIGHTEN: u16 = 2;
const MODE_DARKEN: u16 = 3;
/// Coefficients count sixteenths; "17..31 are treated as 16/16".
const COEFF_MAX: u16 = 16;
const CHANNEL_MAX: u16 = 31;

/// The blend registers, as stored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BlendRegs {
    pub bldcnt: u16,
    pub bldalpha: u16,
    pub bldy: u16,
}

/// Everything that decides one pixel.
#[derive(Clone, Copy, Debug)]
pub struct PixelInputs {
    /// BG0-3 colours, [`TRANSPARENT`] where the layer is off or has no pixel.
    pub bg: [u16; 4],
    pub bg_priority: [u8; 4],
    /// The front-most OBJ pixel, [`TRANSPARENT`] if none.
    pub obj: u16,
    pub obj_priority: u8,
    pub obj_semi: bool,
    pub backdrop: u16,
    /// The pixel's window enable bits (`window::WIN_*`).
    pub window: u8,
}

/// The final 15-bit colour of one pixel.
pub fn compose_pixel(p: &PixelInputs, regs: &BlendRegs) -> u16 {
    // (sort key, layer, colour) of the two front-most opaque layers.
    let mut first: (u16, usize, u16) = (u16::MAX, LAYER_BACKDROP, p.backdrop);
    let mut second: (u16, usize, u16) = (u16::MAX, LAYER_BACKDROP, p.backdrop);
    let mut consider = |key: u16, layer: usize, colour: u16| {
        if key < first.0 {
            second = first;
            first = (key, layer, colour);
        } else if key < second.0 {
            second = (key, layer, colour);
        }
    };
    // Sort key: priority * 8, then OBJ (0) before BG0..BG3 (1..4).
    if p.obj != TRANSPARENT && p.window & WIN_OBJ != 0 {
        consider(u16::from(p.obj_priority) * 8, LAYER_OBJ, p.obj);
    }
    for bg in 0..4 {
        if p.bg[bg] != TRANSPARENT && p.window & (1 << bg) != 0 {
            consider(
                u16::from(p.bg_priority[bg]) * 8 + 1 + bg as u16,
                bg,
                p.bg[bg],
            );
        }
    }
    let (_, top_layer, top) = first;
    let (_, below_layer, below) = second;
    if p.window & WIN_EFFECTS == 0 {
        return top;
    }
    let is_first = regs.bldcnt & (1 << top_layer) != 0;
    let is_second = regs.bldcnt >> BLDCNT_SECOND_SHIFT & (1 << below_layer) != 0;
    if top_layer == LAYER_OBJ && p.obj_semi && is_second {
        return alpha(top, below, regs.bldalpha);
    }
    match regs.bldcnt >> BLDCNT_MODE_SHIFT & 3 {
        MODE_ALPHA if is_first && is_second => alpha(top, below, regs.bldalpha),
        MODE_BRIGHTEN if is_first => brightness(top, regs.bldy, true),
        MODE_DARKEN if is_first => brightness(top, regs.bldy, false),
        _ => top,
    }
}

fn channels(c: u16) -> [u16; 3] {
    [c & 0x1F, c >> 5 & 0x1F, c >> 10 & 0x1F]
}

fn pack(c: [u16; 3]) -> u16 {
    c[0] | c[1] << 5 | c[2] << 10
}

/// `I = min(31, I1*EVA + I2*EVB)` per channel, coefficients in sixteenths (the fraction is
/// dropped; GBATEK does not say how hardware rounds, unverified).
pub fn alpha(a: u16, b: u16, bldalpha: u16) -> u16 {
    let eva = (bldalpha & 0x1F).min(COEFF_MAX);
    let evb = (bldalpha >> 8 & 0x1F).min(COEFF_MAX);
    let (a, b) = (channels(a), channels(b));
    pack(std::array::from_fn(|i| {
        ((a[i] * eva + b[i] * evb) >> 4).min(CHANNEL_MAX)
    }))
}

/// Brightness increase `I + (31-I)*EVY` or decrease `I - I*EVY`, EVY in sixteenths.
pub fn brightness(c: u16, bldy: u16, increase: bool) -> u16 {
    let evy = (bldy & 0x1F).min(COEFF_MAX);
    pack(channels(c).map(|v| {
        if increase {
            v + (((CHANNEL_MAX - v) * evy) >> 4)
        } else {
            v - ((v * evy) >> 4)
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ppu::window::WIN_ALL;

    const RED: u16 = 0x001F;
    const GREEN: u16 = 0x03E0;
    const BLUE: u16 = 0x7C00;
    const GREY: u16 = 0x4210; // 16, 16, 16

    fn inputs() -> PixelInputs {
        PixelInputs {
            bg: [TRANSPARENT; 4],
            bg_priority: [0; 4],
            obj: TRANSPARENT,
            obj_priority: 0,
            obj_semi: false,
            backdrop: GREY,
            window: WIN_ALL,
        }
    }

    const NONE: BlendRegs = BlendRegs {
        bldcnt: 0,
        bldalpha: 0,
        bldy: 0,
    };

    #[test]
    fn priority_ties_obj_before_bg_and_lower_bg_first() {
        let mut p = inputs();
        assert_eq!(compose_pixel(&p, &NONE), GREY, "backdrop alone");
        p.bg = [RED, GREEN, TRANSPARENT, TRANSPARENT];
        p.bg_priority = [2, 2, 0, 0];
        assert_eq!(
            compose_pixel(&p, &NONE),
            RED,
            "BG0 before BG1 at equal priority"
        );
        p.bg_priority = [2, 1, 0, 0];
        assert_eq!(compose_pixel(&p, &NONE), GREEN);
        p.obj = BLUE;
        p.obj_priority = 1;
        assert_eq!(
            compose_pixel(&p, &NONE),
            BLUE,
            "OBJ before a BG of equal priority"
        );
        p.obj_priority = 2;
        assert_eq!(
            compose_pixel(&p, &NONE),
            GREEN,
            "BG1 priority 1 is in front of OBJ 2"
        );
    }

    #[test]
    fn alpha_with_the_next_layer_down_and_the_backdrop() {
        // BG0 red over BG2 blue (BG1 absent): BG0 first target, BG2 second, 8/16 + 8/16.
        let mut p = inputs();
        p.bg = [RED, TRANSPARENT, BLUE, TRANSPARENT];
        let regs = BlendRegs {
            bldcnt: 1 | 1 << 6 | 1 << (8 + 2),
            bldalpha: 8 | 8 << 8,
            bldy: 0,
        };
        assert_eq!(compose_pixel(&p, &regs), 15 | 15 << 10);
        // The second target must be the layer directly below: BG3 as the second target does
        // not match when BG2 is in between.
        let regs3 = BlendRegs {
            bldcnt: 1 | 1 << 6 | 1 << (8 + 3),
            ..regs
        };
        p.bg[3] = GREEN;
        assert_eq!(compose_pixel(&p, &regs3), RED);
        // Backdrop as the second target: 16/16 + 16/16 saturates.
        let mut p = inputs();
        p.bg[0] = RED;
        let bd = BlendRegs {
            bldcnt: 1 | 1 << 6 | 1 << (8 + 5),
            bldalpha: 16 | 31 << 8, // 31 acts as 16
            bldy: 0,
        };
        assert_eq!(compose_pixel(&p, &bd), 31 | 16 << 5 | 16 << 10);
    }

    #[test]
    fn semi_transparent_obj_blends_in_any_mode_and_wins_over_brightness() {
        let mut p = inputs();
        p.obj = RED;
        p.obj_semi = true;
        p.bg[1] = BLUE;
        p.bg_priority = [3, 3, 3, 3];
        // Mode "none", OBJ not a first target, BG1 a second target: still blends.
        let regs = BlendRegs {
            bldcnt: 1 << (8 + 1),
            bldalpha: 4 | 12 << 8,
            bldy: 16,
        };
        assert_eq!(
            compose_pixel(&p, &regs),
            (31 * 4 / 16) | (31 * 12 / 16) << 10
        );
        // Brighten mode with OBJ as first target: the blend wins, no brightening.
        let bright = BlendRegs {
            bldcnt: 1 << 4 | 2 << 6 | 1 << (8 + 1),
            ..regs
        };
        assert_eq!(compose_pixel(&p, &bright), compose_pixel(&p, &regs));
        // Second target not matching: the normal mode applies (brighten to white at EVY 16).
        let no_second = BlendRegs {
            bldcnt: 1 << 4 | 2 << 6,
            ..regs
        };
        assert_eq!(compose_pixel(&p, &no_second), 0x7FFF);
        // Semi OBJ but not on top: no blend.
        p.obj_priority = 3;
        p.bg_priority[1] = 0;
        assert_eq!(compose_pixel(&p, &regs), BLUE);
    }

    #[test]
    fn brighten_and_darken() {
        let mut p = inputs();
        p.bg[0] = GREY;
        let up = BlendRegs {
            bldcnt: 1 | 2 << 6,
            bldalpha: 0,
            bldy: 8,
        };
        // 16 + (15 * 8) / 16 = 16 + 7.
        assert_eq!(compose_pixel(&p, &up), pack([23; 3]));
        let down = BlendRegs {
            bldcnt: 1 | 3 << 6,
            bldalpha: 0,
            bldy: 4,
        };
        assert_eq!(compose_pixel(&p, &down), pack([12; 3]));
        // Not a first target: unchanged; EVY above 16 acts as 16.
        let other = BlendRegs {
            bldcnt: 1 << 1 | 3 << 6,
            ..down
        };
        assert_eq!(compose_pixel(&p, &other), GREY);
        let black = BlendRegs { bldy: 31, ..down };
        assert_eq!(compose_pixel(&p, &black), 0);
        // The backdrop is a first target too.
        let bd = BlendRegs {
            bldcnt: 1 << 5 | 3 << 6,
            ..black
        };
        assert_eq!(compose_pixel(&inputs(), &bd), 0);
    }

    #[test]
    fn windows_hide_layers_and_turn_off_effects() {
        let mut p = inputs();
        p.bg = [RED, GREEN, TRANSPARENT, TRANSPARENT];
        p.obj = BLUE;
        let dark = BlendRegs {
            bldcnt: 0x3F | 3 << 6,
            bldalpha: 0,
            bldy: 16,
        };
        p.window = WIN_ALL;
        assert_eq!(compose_pixel(&p, &dark), 0);
        // No effect bit: the top layer unchanged.
        p.window = WIN_ALL & !WIN_EFFECTS;
        assert_eq!(compose_pixel(&p, &dark), BLUE);
        // OBJ and BG0 hidden by the window: BG1 shows.
        p.window = 0x02;
        assert_eq!(compose_pixel(&p, &dark), GREEN);
        // Everything hidden: the backdrop, still subject to effects when the bit allows.
        p.window = WIN_EFFECTS;
        assert_eq!(compose_pixel(&p, &dark), 0);
        p.window = 0;
        assert_eq!(compose_pixel(&p, &dark), GREY);
        // Semi-transparent OBJ in a region without effects: no blend.
        let mut q = inputs();
        q.obj = RED;
        q.obj_semi = true;
        q.window = WIN_ALL & !WIN_EFFECTS;
        let semi = BlendRegs {
            bldcnt: 1 << (8 + 5),
            bldalpha: 8 | 8 << 8,
            bldy: 0,
        };
        assert_eq!(compose_pixel(&q, &semi), RED);
    }

    #[test]
    fn alpha_formula_saturates() {
        assert_eq!(alpha(0x7FFF, 0x7FFF, 16 | 16 << 8), 0x7FFF);
        assert_eq!(alpha(RED, GREEN, 16 | 16 << 8), RED | GREEN);
        assert_eq!(alpha(GREY, GREY, 0), 0);
        // 20 * 10/16 + 10 * 6/16 = 200/16 + 60/16 = 260/16 = 16 (fraction dropped)
        assert_eq!(alpha(20, 10, 10 | 6 << 8), 16);
    }
}
