//! Windows (GBATEK "LCD I/O Window Feature"): per pixel, which layers are shown and whether
//! colour effects apply.
//!
//! WIN0 and WIN1 are rectangles, the OBJ window is the set of opaque pixels of OBJ-window
//! objects, and everything else is "outside". A pixel belongs to the first region that contains
//! it in the order WIN0, WIN1, OBJ window, outside. Each region has six enable bits in WININ /
//! WINOUT: BG0-3, OBJ, colour effects. With no window enabled in DISPCNT everything is shown.

use super::Ppu;
use crate::io;
use crate::{SCREEN_HEIGHT, SCREEN_WIDTH};

/// Enable bits of one window region (the layout of each byte of WININ and WINOUT).
pub const WIN_OBJ: u8 = 1 << 4;
pub const WIN_EFFECTS: u8 = 1 << 5;
pub const WIN_ALL: u8 = 0x3F;

// DISPCNT window enables.
const DISPCNT_WIN0: u16 = 1 << 13;
const DISPCNT_WIN1: u16 = 1 << 14;
const DISPCNT_OBJ_WINDOW: u16 = 1 << 15;
/// The OBJ window also needs the OBJ layer on ("DISPCNT Bits 12 and 15 must both be set").
const DISPCNT_OBJ: u16 = 1 << 12;

const REG_WIN0H: u32 = io::WIN0H.addr;
const REG_WIN0V: u32 = io::WIN0V.addr;
const REG_WININ: u32 = io::WININ.addr;
const REG_WINOUT: u32 = io::WINOUT.addr;

/// Whether `pos` lies in the window span given by a WINxH/WINxV value (high byte = first
/// coordinate, low byte = last + 1). GBATEK: "Garbage values of X2>240 or X1>X2 are interpreted
/// as X2=240" (and Y2>160 or Y1>Y2 as Y2=160). We follow GBATEK; mGBA and NanoBoyAdvance wrap
/// around instead when X1>X2 (unverified on hardware, a G12 triage candidate).
pub fn in_span(reg: u16, pos: usize, limit: usize) -> bool {
    let start = usize::from(reg >> 8);
    let mut end = usize::from(reg & 0xFF);
    if end > limit || start > end {
        end = limit;
    }
    (start..end).contains(&pos)
}

impl Ppu {
    /// The enable bits of each pixel of line `y`; `obj_window` marks the opaque pixels of
    /// OBJ-window objects.
    pub fn window_line(&self, y: usize, obj_window: &[bool; SCREEN_WIDTH]) -> [u8; SCREEN_WIDTH] {
        let dispcnt = self.dispcnt();
        let win = [dispcnt & DISPCNT_WIN0 != 0, dispcnt & DISPCNT_WIN1 != 0];
        let obj_win = dispcnt & DISPCNT_OBJ_WINDOW != 0 && dispcnt & DISPCNT_OBJ != 0;
        if !win[0] && !win[1] && dispcnt & DISPCNT_OBJ_WINDOW == 0 {
            return [WIN_ALL; SCREEN_WIDTH];
        }
        let winin = self.reg(REG_WININ);
        let winout = self.reg(REG_WINOUT);
        let inside = [(winin & 0x3F) as u8, (winin >> 8 & 0x3F) as u8];
        let outside = (winout & 0x3F) as u8;
        let obj_bits = (winout >> 8 & 0x3F) as u8;
        // Vertical test once per line for each rectangle.
        let on_line: [bool; 2] = std::array::from_fn(|i| {
            win[i] && in_span(self.reg(REG_WIN0V + 2 * i as u32), y, SCREEN_HEIGHT)
        });
        let h = [self.reg(REG_WIN0H), self.reg(REG_WIN0H + 2)];
        std::array::from_fn(|x| {
            for i in 0..2 {
                if on_line[i] && in_span(h[i], x, SCREEN_WIDTH) {
                    return inside[i];
                }
            }
            if obj_win && obj_window[x] {
                obj_bits
            } else {
                outside
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interrupts::Interrupts;

    #[test]
    fn spans_and_garbage_values() {
        assert!(in_span(10 << 8 | 20, 10, 240));
        assert!(in_span(10 << 8 | 20, 19, 240));
        assert!(!in_span(10 << 8 | 20, 20, 240));
        assert!(!in_span(10 << 8 | 20, 9, 240));
        assert!(!in_span(10 << 8 | 10, 10, 240), "X1 = X2 is empty");
        // X1 > X2: X2 becomes 240 (GBATEK).
        assert!(in_span(200 << 8 | 20, 239, 240));
        assert!(!in_span(200 << 8 | 20, 5, 240));
        // X2 > 240: 240.
        assert!(in_span(230 << 8 | 250, 239, 240));
        assert!(in_span(150 << 8 | 170, 159, 160));
        assert!(!in_span(150 << 8 | 170, 160, 160));
    }

    fn ppu_with(regs: &[(u32, u16)]) -> Ppu {
        let mut ppu = Ppu::new();
        let mut irq = Interrupts::new();
        for &(off, v) in regs {
            ppu.write_reg(off, v, 0, &mut irq);
        }
        ppu
    }

    #[test]
    fn precedence_win0_win1_obj_window_outside() {
        let dispcnt = io::DISPCNT.addr;
        let ppu = ppu_with(&[
            (
                dispcnt,
                DISPCNT_WIN0 | DISPCNT_WIN1 | DISPCNT_OBJ_WINDOW | DISPCNT_OBJ,
            ),
            (REG_WIN0H, 10 << 8 | 30),
            (REG_WIN0V, 100),
            (REG_WIN0H + 2, 20 << 8 | 50),
            (REG_WIN0V + 2, 160),
            (REG_WININ, 0x01 | 0x02 << 8),
            (REG_WINOUT, 0x04 | 0x08 << 8),
        ]);
        let mut objw = [false; SCREEN_WIDTH];
        objw[25] = true;
        objw[60] = true;
        let line = ppu.window_line(5, &objw);
        assert_eq!(line[10], 0x01, "WIN0");
        assert_eq!(line[25], 0x01, "WIN0 beats WIN1 and the OBJ window");
        assert_eq!(line[40], 0x02, "WIN1");
        assert_eq!(line[60], 0x08, "OBJ window");
        assert_eq!(line[100], 0x04, "outside");
        // Below WIN0's span only WIN1 remains.
        assert_eq!(ppu.window_line(120, &objw)[25], 0x02);
    }

    #[test]
    fn no_window_enables_everything_and_obj_window_needs_obj_on() {
        let ppu = ppu_with(&[(REG_WINOUT, 0)]);
        assert_eq!(
            ppu.window_line(0, &[true; SCREEN_WIDTH]),
            [WIN_ALL; SCREEN_WIDTH]
        );
        // OBJ window enabled but OBJ off: no OBJ-window region, so everything is outside.
        let ppu = ppu_with(&[
            (io::DISPCNT.addr, DISPCNT_OBJ_WINDOW),
            (REG_WINOUT, 0x01 | 0x02 << 8),
        ]);
        assert_eq!(ppu.window_line(0, &[true; SCREEN_WIDTH])[0], 0x01);
    }
}
