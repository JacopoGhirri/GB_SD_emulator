//! The scanline renderer: backgrounds in all six modes, priority, backdrop, forced blank
//! (GBATEK "LCD I/O BG Control", "LCD VRAM Character Data", "LCD VRAM BG Screen Data Format",
//! "LCD VRAM Bitmap BG Modes", "LCD Color Palettes").
//!
//! Each enabled background produces one line of 15-bit colours or [`TRANSPARENT`], the objects
//! one OBJ line ([`super::obj`]), the windows one mask ([`super::window`]); then every pixel is
//! decided by [`super::compose::compose_pixel`], which owns the priority and effect rules.
//!
//! Mosaic (GBATEK "LCD I/O Mosaic Function") is applied to the *sampled position*, not to the
//! composed output: each block shows the source pixel at its upper-left corner, blocks aligned
//! to the screen origin. Text layers sample `x - x % H` on line `y - y % V`; affine and bitmap
//! layers hold each sample for H pixels and use the reference point latched on the first line
//! of the vertical block (see `Ppu::render_line`).

use super::compose::{compose_pixel, BlendRegs, PixelInputs};
use super::obj::ObjContext;
use super::Ppu;
use crate::io;
use crate::SCREEN_WIDTH;

/// A pixel no layer covers. Real colours are 15-bit, so bit 15 is free for the marker.
pub const TRANSPARENT: u16 = 0x8000;

/// Forced blank shows white lines (GBATEK DISPCNT bit 7).
const WHITE: u16 = 0x7FFF;

// DISPCNT (GBATEK "LCD I/O Display Control").
const DISPCNT_MODE: u16 = 0x7;
const DISPCNT_FRAME_SELECT: u16 = 1 << 4;
const DISPCNT_OBJ_1D: u16 = 1 << 6;
const DISPCNT_FORCED_BLANK: u16 = 1 << 7;
const DISPCNT_BG0_SHIFT: u16 = 8;
const DISPCNT_OBJ: u16 = 1 << 12;

// BGxCNT (GBATEK "LCD I/O BG Control").
const BGCNT_PRIORITY: u16 = 0x3;
const BGCNT_CHAR_BASE_SHIFT: u16 = 2;
const BGCNT_MOSAIC: u16 = 1 << 6;
const BGCNT_8BPP: u16 = 1 << 7;
const BGCNT_SCREEN_BASE_SHIFT: u16 = 8;
const BGCNT_SCREEN_BASE_MASK: u16 = 0x1F;
const BGCNT_WRAP: u16 = 1 << 13;
const BGCNT_SIZE_SHIFT: u16 = 14;
/// Character base blocks are 16 KiB, screen base blocks 2 KiB.
const CHAR_BLOCK: usize = 0x4000;
const SCREEN_BLOCK: usize = 0x800;
/// BG tiles and maps live in the first 64 KiB of VRAM in the tile modes. A tile address beyond
/// it (char base 3 with a high tile number) reaches OBJ VRAM; GBATEK does not say what is shown,
/// we draw it transparent (unverified).
const BG_VRAM_END: usize = 0x1_0000;

// Text map entries (GBATEK "LCD VRAM BG Screen Data Format").
const ENTRY_TILE: u16 = 0x3FF;
const ENTRY_HFLIP: u16 = 1 << 10;
const ENTRY_VFLIP: u16 = 1 << 11;
const ENTRY_PALETTE_SHIFT: u16 = 12;
/// One 32x32-tile screen block is 256 pixels square.
const SCREEN_BLOCK_PIXELS: usize = 256;
const TILES_PER_BLOCK_ROW: usize = 32;
const TILE_BYTES_4BPP: usize = 32;
const TILE_BYTES_8BPP: usize = 64;

// Bitmap modes (GBATEK "LCD VRAM Bitmap BG Modes").
/// Frame 1 of modes 4 and 5 starts at 0x0600A000.
const BITMAP_FRAME_1: usize = 0xA000;
const MODE5_WIDTH: i32 = 160;
const MODE5_HEIGHT: i32 = 128;

// Register offsets.
const REG_BG0CNT: u32 = io::BG0CNT.addr;
const REG_BG0HOFS: u32 = io::BG0HOFS.addr;
const REG_BG2PA: u32 = io::BG2PA.addr;
const REG_MOSAIC: u32 = io::MOSAIC.addr;
const REG_BLDCNT: u32 = io::BLDCNT.addr;
const REG_BLDALPHA: u32 = io::BLDALPHA.addr;
const REG_BLDY: u32 = io::BLDY.addr;
/// BG3's affine block follows BG2's at this distance.
const AFFINE_BLOCK_STRIDE: u32 = io::BG3PA.addr - io::BG2PA.addr;
/// PA, PB, PC, PD are consecutive halfwords.
const PB: u32 = 2;
const PC: u32 = 4;
const PD: u32 = 6;

/// What a BG layer is in the current mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BgKind {
    Text,
    Affine,
    /// BG2 in modes 3, 4, 5.
    Bitmap(u16),
}

/// The kind of background `bg` has in `mode`, `None` if the mode has no such layer
/// (GBATEK "LCD I/O Display Control": modes 0-5; 6 and 7 are prohibited and show nothing).
pub fn bg_kind(mode: u16, bg: usize) -> Option<BgKind> {
    match (mode, bg) {
        (0, 0..=3) | (1, 0 | 1) => Some(BgKind::Text),
        (1, 2) | (2, 2 | 3) => Some(BgKind::Affine),
        (3..=5, 2) => Some(BgKind::Bitmap(mode)),
        _ => None,
    }
}

/// BGR555 to 0x00RRGGBB by bit replication, `(c << 3) | (c >> 2)`, so 31 maps to 255.
pub fn rgb(color: u16) -> u32 {
    let expand = |c: u16| {
        let c = u32::from(c & 0x1F);
        (c << 3) | (c >> 2)
    };
    expand(color) << 16 | expand(color >> 5) << 8 | expand(color >> 10)
}

impl Ppu {
    fn vram16(&self, addr: usize) -> u16 {
        match self.vram.get(addr..addr + 2) {
            Some(b) => u16::from_le_bytes([b[0], b[1]]),
            None => 0,
        }
    }

    fn vram8(&self, addr: usize) -> u8 {
        self.vram.get(addr).copied().unwrap_or(0)
    }

    /// BG palette colour `index` (0..255).
    pub fn bg_color(&self, index: usize) -> u16 {
        let a = (index & 0xFF) * 2;
        u16::from_le_bytes([self.palette[a], self.palette[a + 1]]) & WHITE
    }

    /// Any palette colour, 0..511 (256 BG then 256 OBJ).
    pub fn palette_color(&self, index: usize) -> u16 {
        let a = (index & 0x1FF) * 2;
        u16::from_le_bytes([self.palette[a], self.palette[a + 1]]) & WHITE
    }

    pub fn mode(&self) -> u16 {
        self.dispcnt() & DISPCNT_MODE
    }

    pub fn bgcnt(&self, bg: usize) -> u16 {
        self.reg(REG_BG0CNT + 2 * bg as u32)
    }

    fn bg_enabled(&self, bg: usize) -> bool {
        self.dispcnt() >> (DISPCNT_BG0_SHIFT + bg as u16) & 1 != 0
    }

    /// (PB, PD) of affine layer `bg` (0 = BG2, 1 = BG3): the per-line step of the reference point.
    pub(super) fn affine_line_step(&self, bg: usize) -> (i32, i32) {
        let base = REG_BG2PA + AFFINE_BLOCK_STRIDE * bg as u32;
        (
            i32::from(self.reg(base + PB) as i16),
            i32::from(self.reg(base + PD) as i16),
        )
    }

    /// (PA, PC): the per-pixel step along a line.
    fn affine_pixel_step(&self, bg: usize) -> (i32, i32) {
        let base = REG_BG2PA + AFFINE_BLOCK_STRIDE * bg as u32;
        (
            i32::from(self.reg(base) as i16),
            i32::from(self.reg(base + PC) as i16),
        )
    }

    /// Draw visible line `y` into the back buffer.
    pub(super) fn render_line(&mut self, y: usize) {
        // Vertical BG mosaic on affine layers: the first line of each block latches the internal
        // reference point and the block's other lines reuse it (blocks counted from line 0).
        let (_, mosaic_v) = self.bg_mosaic();
        if y.is_multiple_of(mosaic_v) {
            for bg in 0..2 {
                self.mosaic_reference[bg] = (self.affine_x[bg], self.affine_y[bg]);
            }
        }
        let mut out = [TRANSPARENT; SCREEN_WIDTH];
        self.compose_line(y, &mut out);
        let row = &mut self.back[y * SCREEN_WIDTH..(y + 1) * SCREEN_WIDTH];
        for (dst, &c) in row.iter_mut().zip(out.iter()) {
            *dst = rgb(c);
        }
    }

    /// The final 15-bit colours of line `y`, from the registers and the internal affine state.
    fn compose_line(&self, y: usize, out: &mut [u16; SCREEN_WIDTH]) {
        let dispcnt = self.dispcnt();
        if dispcnt & DISPCNT_FORCED_BLANK != 0 {
            out.fill(WHITE);
            return;
        }
        let mode = self.mode();
        let mut bg = [[TRANSPARENT; SCREEN_WIDTH]; 4];
        let mut bg_priority = [0u8; 4];
        for (n, line) in bg.iter_mut().enumerate() {
            let Some(kind) = bg_kind(mode, n) else {
                continue;
            };
            bg_priority[n] = (self.bgcnt(n) & BGCNT_PRIORITY) as u8;
            if self.bg_enabled(n) {
                self.bg_line(n, kind, y, self.line_reference(n), line);
            }
        }
        // OBJ-window objects shape the window even where the window hides the OBJ layer, so
        // the OBJ line is built whenever objects are on.
        let obj = if dispcnt & DISPCNT_OBJ != 0 {
            self.obj_line(y as i32, &self.obj_context())
        } else {
            Default::default()
        };
        let window = self.window_line(y, &obj.window);
        let regs = BlendRegs {
            bldcnt: self.reg(REG_BLDCNT),
            bldalpha: self.reg(REG_BLDALPHA),
            bldy: self.reg(REG_BLDY),
        };
        let backdrop = self.bg_color(0);
        for (x, px) in out.iter_mut().enumerate() {
            let inputs = PixelInputs {
                bg: [bg[0][x], bg[1][x], bg[2][x], bg[3][x]],
                bg_priority,
                obj: obj.color[x],
                obj_priority: obj.priority[x],
                obj_semi: obj.semi[x],
                backdrop,
                window: window[x],
            };
            *px = compose_pixel(&inputs, &regs);
        }
    }

    /// DISPCNT and MOSAIC settings the OBJ renderer needs.
    pub(super) fn obj_context(&self) -> ObjContext {
        let mosaic = self.reg(REG_MOSAIC);
        ObjContext {
            one_d: self.dispcnt() & DISPCNT_OBJ_1D != 0,
            bitmap_mode: self.mode() >= 3,
            mosaic_h: i32::from(mosaic >> 8 & 0xF) + 1,
            mosaic_v: i32::from(mosaic >> 12 & 0xF) + 1,
        }
    }

    /// BG mosaic block size (H, V), 1 = none (MOSAIC holds size - 1); a layer uses it only with
    /// its BGxCNT bit 6 set.
    pub(super) fn bg_mosaic(&self) -> (usize, usize) {
        let mosaic = self.reg(REG_MOSAIC);
        (
            usize::from(mosaic & 0xF) + 1,
            usize::from(mosaic >> 4 & 0xF) + 1,
        )
    }

    fn bg_mosaic_on(&self, bg: usize) -> bool {
        self.bgcnt(bg) & BGCNT_MOSAIC != 0
    }

    /// The reference point an affine layer draws this line from (unused for text layers): the
    /// internal one, or with mosaic on the one latched at the top of the vertical mosaic block.
    fn line_reference(&self, bg: usize) -> (i32, i32) {
        match bg {
            2 | 3 if self.bg_mosaic_on(bg) => self.mosaic_reference[bg - 2],
            2 | 3 => (self.affine_x[bg - 2], self.affine_y[bg - 2]),
            _ => (0, 0),
        }
    }

    /// One line of background `bg`, with its mosaic. `y` is the screen line (text layers scroll
    /// from it); affine and bitmap layers start at `reference` (20.8 fixed point) and step by
    /// (PA, PC) per pixel.
    pub(super) fn bg_line(
        &self,
        bg: usize,
        kind: BgKind,
        y: usize,
        reference: (i32, i32),
        out: &mut [u16; SCREEN_WIDTH],
    ) {
        let (mosaic_h, mosaic_v) = if self.bg_mosaic_on(bg) {
            self.bg_mosaic()
        } else {
            (1, 1)
        };
        match kind {
            BgKind::Text => {
                let hofs = usize::from(self.reg(REG_BG0HOFS + 4 * bg as u32));
                let vofs = usize::from(self.reg(REG_BG0HOFS + 4 * bg as u32 + 2));
                let y = y - y % mosaic_v;
                if mosaic_h == 1 {
                    self.text_line(bg, hofs, y + vofs, out);
                } else {
                    for (x, px) in out.iter_mut().enumerate() {
                        *px = self.text_pixel(bg, x - x % mosaic_h + hofs, y + vofs);
                    }
                }
            }
            BgKind::Affine | BgKind::Bitmap(_) => {
                let (pa, pc) = self.affine_pixel_step(bg - 2);
                let (mut tx, mut ty) = reference;
                let mut held = TRANSPARENT;
                for (x, px) in out.iter_mut().enumerate() {
                    if x % mosaic_h == 0 {
                        // Integer part of the 20.8 coordinates (arithmetic shift: floor).
                        let (ix, iy) = (tx >> 8, ty >> 8);
                        held = match kind {
                            BgKind::Bitmap(mode) => self.bitmap_pixel(mode, ix, iy),
                            _ => self.affine_pixel(bg, ix, iy),
                        };
                    }
                    *px = held;
                    tx = tx.wrapping_add(pa);
                    ty = ty.wrapping_add(pc);
                }
            }
        }
    }

    /// Size in pixels (width, height) of a text background (GBATEK BGxCNT screen size).
    pub fn text_size(&self, bg: usize) -> (usize, usize) {
        let size = self.bgcnt(bg) >> BGCNT_SIZE_SHIFT;
        let w = if size & 1 != 0 { 512 } else { 256 };
        let h = if size & 2 != 0 { 512 } else { 256 };
        (w, h)
    }

    /// The pixel at map coordinates (`x`, `y`) of text background `bg`; coordinates wrap around
    /// the map ("When the screen is scrolled it'll always wraparound").
    pub fn text_pixel(&self, bg: usize, x: usize, y: usize) -> u16 {
        let cnt = self.bgcnt(bg);
        let (w, h) = self.text_size(bg);
        let (x, y) = (x & (w - 1), y & (h - 1));
        let entry = self.text_entry(cnt, w, x, y);
        self.text_tile_pixel(cnt, entry, x & 7, y & 7)
    }

    /// The screen entry (tile number, flips, palette bank) covering map pixel (`x`, `y`), both
    /// already wrapped to the map size; `w` is the map width.
    fn text_entry(&self, cnt: u16, w: usize, x: usize, y: usize) -> u16 {
        // Maps wider or taller than 256 pixels are 32x32-tile screen blocks laid out SC0 SC1 in
        // the upper row and SC2 SC3 in the lower row, each 2 KiB after the previous one; a
        // 256x512 map has only SC0 above SC1 (GBATEK "LCD VRAM BG Screen Data Format").
        let blocks_per_row = w / SCREEN_BLOCK_PIXELS;
        let block = x / SCREEN_BLOCK_PIXELS + (y / SCREEN_BLOCK_PIXELS) * blocks_per_row;
        let screen_base =
            usize::from(cnt >> BGCNT_SCREEN_BASE_SHIFT & BGCNT_SCREEN_BASE_MASK) * SCREEN_BLOCK;
        let (bx, by) = (x % SCREEN_BLOCK_PIXELS, y % SCREEN_BLOCK_PIXELS);
        let entry_addr =
            screen_base + block * SCREEN_BLOCK + ((by / 8) * TILES_PER_BLOCK_ROW + bx / 8) * 2;
        self.vram16(entry_addr)
    }

    /// One line of a text background without horizontal mosaic: the screen entry is looked up
    /// once per tile instead of once per pixel (phase G12 performance work). Same pixels as
    /// [`Ppu::text_pixel`] at every x (`text_line_matches_text_pixel` checks it).
    pub(super) fn text_line(
        &self,
        bg: usize,
        hofs: usize,
        y: usize,
        out: &mut [u16; SCREEN_WIDTH],
    ) {
        let cnt = self.bgcnt(bg);
        let (w, h) = self.text_size(bg);
        let y = y & (h - 1);
        let mut x = 0;
        while x < SCREEN_WIDTH {
            let mx = (x + hofs) & (w - 1);
            let first = mx & 7;
            let run = (8 - first).min(SCREEN_WIDTH - x);
            let entry = self.text_entry(cnt, w, mx, y);
            for (i, px) in out[x..x + run].iter_mut().enumerate() {
                *px = self.text_tile_pixel(cnt, entry, first + i, y & 7);
            }
            x += run;
        }
    }

    /// Pixel (`px`, `py`) of the tile named by screen `entry` (before flipping).
    fn text_tile_pixel(&self, cnt: u16, entry: u16, px: usize, py: usize) -> u16 {
        let tile = usize::from(entry & ENTRY_TILE);
        let mut px = px;
        let mut py = py;
        if entry & ENTRY_HFLIP != 0 {
            px = 7 - px;
        }
        if entry & ENTRY_VFLIP != 0 {
            py = 7 - py;
        }
        let char_base = usize::from(cnt >> BGCNT_CHAR_BASE_SHIFT & 3) * CHAR_BLOCK;
        if cnt & BGCNT_8BPP != 0 {
            let addr = char_base + tile * TILE_BYTES_8BPP + py * 8 + px;
            if addr >= BG_VRAM_END {
                return TRANSPARENT;
            }
            match self.vram8(addr) {
                0 => TRANSPARENT,
                index => self.bg_color(usize::from(index)),
            }
        } else {
            let addr = char_base + tile * TILE_BYTES_4BPP + py * 4 + px / 2;
            if addr >= BG_VRAM_END {
                return TRANSPARENT;
            }
            // Low nibble = left pixel.
            let index = (self.vram8(addr) >> ((px & 1) * 4)) & 0xF;
            if index == 0 {
                return TRANSPARENT;
            }
            let bank = usize::from(entry >> ENTRY_PALETTE_SHIFT);
            self.bg_color(bank * 16 + usize::from(index))
        }
    }

    /// Side length in pixels of an affine background: 128, 256, 512 or 1024.
    pub fn affine_size(&self, bg: usize) -> i32 {
        128 << (self.bgcnt(bg) >> BGCNT_SIZE_SHIFT)
    }

    /// The pixel at integer map coordinates of affine background `bg`. Outside the map it is
    /// transparent, or wraps around when BGxCNT bit 13 is set. Affine maps are one byte per
    /// tile and always 256 colours (GBATEK).
    pub fn affine_pixel(&self, bg: usize, x: i32, y: i32) -> u16 {
        let cnt = self.bgcnt(bg);
        let size = self.affine_size(bg);
        let (x, y) = if cnt & BGCNT_WRAP != 0 {
            (x & (size - 1), y & (size - 1))
        } else if (0..size).contains(&x) && (0..size).contains(&y) {
            (x, y)
        } else {
            return TRANSPARENT;
        };
        let (x, y) = (x as usize, y as usize);
        let tiles_per_row = size as usize / 8;
        let screen_base =
            usize::from(cnt >> BGCNT_SCREEN_BASE_SHIFT & BGCNT_SCREEN_BASE_MASK) * SCREEN_BLOCK;
        let tile = usize::from(self.vram8(screen_base + (y / 8) * tiles_per_row + x / 8));
        let char_base = usize::from(cnt >> BGCNT_CHAR_BASE_SHIFT & 3) * CHAR_BLOCK;
        let addr = char_base + tile * TILE_BYTES_8BPP + (y & 7) * 8 + (x & 7);
        if addr >= BG_VRAM_END {
            return TRANSPARENT;
        }
        match self.vram8(addr) {
            0 => TRANSPARENT,
            index => self.bg_color(usize::from(index)),
        }
    }

    /// The pixel of a bitmap mode at integer coordinates; outside the bitmap it is transparent
    /// ("the outside of the Bitmaps is always transparent"), there is no wraparound.
    pub fn bitmap_pixel(&self, mode: u16, x: i32, y: i32) -> u16 {
        let frame = if self.dispcnt() & DISPCNT_FRAME_SELECT != 0 {
            BITMAP_FRAME_1
        } else {
            0
        };
        let (w, h) = match mode {
            5 => (MODE5_WIDTH, MODE5_HEIGHT),
            _ => (SCREEN_WIDTH as i32, crate::SCREEN_HEIGHT as i32),
        };
        if !(0..w).contains(&x) || !(0..h).contains(&y) {
            return TRANSPARENT;
        }
        let i = (y * w + x) as usize;
        match mode {
            // 15-bit direct colour; mode 3 has a single frame.
            3 => self.vram16(i * 2) & WHITE,
            5 => self.vram16(frame + i * 2) & WHITE,
            // Mode 4: palette indices; index 0 is transparent like every colour 0.
            _ => match self.vram8(frame + i) {
                0 => TRANSPARENT,
                index => self.bg_color(usize::from(index)),
            },
        }
    }
}
