//! Objects (sprites): OAM decoding and the OBJ line renderer (GBATEK "LCD OBJ - OAM
//! Attributes", "LCD OBJ - OAM Rotation/Scaling Parameters", "LCD OBJ - VRAM Character (Tile)
//! Mapping").
//!
//! OAM is 128 entries of 8 bytes. Each entry holds three attribute halfwords; the fourth halfword
//! of every entry is *not* part of it but belongs to the rotation/scaling parameter groups: group
//! g's PA, PB, PC, PD are the fourth halfwords of entries 4g, 4g+1, 4g+2, 4g+3.
//!
//! The renderer produces one line of the OBJ layer: per pixel the colour of the front-most
//! object (lowest priority number, the lower OAM index winning ties), its priority and whether it
//! is semi-transparent, plus the OBJ window mask made by OBJ-window objects.

use super::render::TRANSPARENT;
use super::Ppu;
use crate::SCREEN_WIDTH;

pub const OBJ_COUNT: usize = 128;
const OAM_ENTRY_BYTES: usize = 8;
pub const AFFINE_GROUPS: usize = 32;
/// Group g's PA is at OAM byte 32g + 6; PB, PC, PD follow every 8 bytes.
const AFFINE_GROUP_BYTES: usize = 32;
const AFFINE_PARAM_OFFSET: usize = 6;
const AFFINE_PARAM_STRIDE: usize = 8;

// Attribute 0.
const ATTR0_Y: u16 = 0xFF;
const ATTR0_AFFINE: u16 = 1 << 8;
/// Double-size with the affine flag set, "OBJ Disable" without it.
const ATTR0_DOUBLE_OR_HIDDEN: u16 = 1 << 9;
const ATTR0_MODE_SHIFT: u16 = 10;
const ATTR0_MOSAIC: u16 = 1 << 12;
const ATTR0_8BPP: u16 = 1 << 13;
const ATTR0_SHAPE_SHIFT: u16 = 14;
// Attribute 1.
const ATTR1_X: u16 = 0x1FF;
const ATTR1_GROUP_SHIFT: u16 = 9;
const ATTR1_GROUP_MASK: u16 = 0x1F;
const ATTR1_HFLIP: u16 = 1 << 12;
const ATTR1_VFLIP: u16 = 1 << 13;
const ATTR1_SIZE_SHIFT: u16 = 14;
// Attribute 2.
const ATTR2_TILE: u16 = 0x3FF;
const ATTR2_PRIORITY_SHIFT: u16 = 10;
const ATTR2_PALETTE_SHIFT: u16 = 12;

/// OBJ tiles start at VRAM 0x10000 and span 32 KiB; tile numbers count 32-byte units.
const OBJ_VRAM_BASE: usize = 0x1_0000;
const OBJ_VRAM_MASK: usize = 0x7FFF;
const TILE_UNIT_BYTES: usize = 32;
/// In the bitmap modes the lower 16 KiB of OBJ VRAM belong to the BG: "only tile numbers
/// 512-1023 are displayed" (GBATEK).
const BITMAP_MODE_OBJ_START: usize = 0x4000;
/// 2D mapping: the tiles form a 32-tile-wide matrix.
const TILES_PER_ROW_2D: usize = 32;
/// OBJ palettes are the second half of palette RAM.
const OBJ_PALETTE_BASE: usize = 256;

/// The 9-bit X coordinate is signed in effect: 256..511 are -256..-1.
const X_WRAP: i32 = 512;
/// Y is 8 bits; an object reaching past 255 is drawn from above the screen.
const Y_WRAP: i32 = 256;

/// Attribute 0 bits 10-11.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjMode {
    Normal,
    /// Always a first target of alpha blending (GBATEK "LCD I/O Color Special Effects").
    SemiTransparent,
    /// Not drawn; its opaque pixels form the OBJ window.
    Window,
    /// "Prohibited". Not drawn here (unverified on hardware).
    Prohibited,
}

/// One decoded OAM entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObjAttrs {
    pub index: usize,
    /// Raw 8-bit Y.
    pub y: u16,
    /// Raw 9-bit X.
    pub x: u16,
    pub affine: bool,
    /// Double-size box (affine objects only).
    pub double: bool,
    /// "OBJ Disable" (non-affine objects only).
    pub hidden: bool,
    pub mode: ObjMode,
    pub mosaic: bool,
    pub bpp8: bool,
    /// Shape 0-3 and size 0-3 as stored (shape 3 is prohibited).
    pub shape: u16,
    pub size: u16,
    pub hflip: bool,
    pub vflip: bool,
    /// Rotation/scaling parameter group (affine objects only).
    pub group: usize,
    pub tile: usize,
    pub priority: u8,
    pub palette: usize,
}

/// Width and height in pixels for a shape and size (GBATEK table); `None` for the prohibited
/// shape 3.
pub fn obj_dimensions(shape: u16, size: u16) -> Option<(i32, i32)> {
    const SQUARE: [i32; 4] = [8, 16, 32, 64];
    const LONG: [i32; 4] = [16, 32, 32, 64];
    const SHORT: [i32; 4] = [8, 8, 16, 32];
    let s = usize::from(size & 3);
    match shape {
        0 => Some((SQUARE[s], SQUARE[s])),
        1 => Some((LONG[s], SHORT[s])),
        2 => Some((SHORT[s], LONG[s])),
        _ => None,
    }
}

impl ObjAttrs {
    /// Decode entry `index` from its three attribute halfwords.
    pub fn decode(index: usize, attr0: u16, attr1: u16, attr2: u16) -> ObjAttrs {
        let affine = attr0 & ATTR0_AFFINE != 0;
        let bit9 = attr0 & ATTR0_DOUBLE_OR_HIDDEN != 0;
        ObjAttrs {
            index,
            y: attr0 & ATTR0_Y,
            x: attr1 & ATTR1_X,
            affine,
            double: affine && bit9,
            hidden: !affine && bit9,
            mode: match (attr0 >> ATTR0_MODE_SHIFT) & 3 {
                0 => ObjMode::Normal,
                1 => ObjMode::SemiTransparent,
                2 => ObjMode::Window,
                _ => ObjMode::Prohibited,
            },
            mosaic: attr0 & ATTR0_MOSAIC != 0,
            bpp8: attr0 & ATTR0_8BPP != 0,
            shape: attr0 >> ATTR0_SHAPE_SHIFT,
            size: attr1 >> ATTR1_SIZE_SHIFT,
            hflip: !affine && attr1 & ATTR1_HFLIP != 0,
            vflip: !affine && attr1 & ATTR1_VFLIP != 0,
            group: usize::from(attr1 >> ATTR1_GROUP_SHIFT & ATTR1_GROUP_MASK),
            tile: usize::from(attr2 & ATTR2_TILE),
            priority: ((attr2 >> ATTR2_PRIORITY_SHIFT) & 3) as u8,
            palette: usize::from(attr2 >> ATTR2_PALETTE_SHIFT),
        }
    }

    /// Size of the sprite's texture, `None` for the prohibited shape.
    pub fn dimensions(&self) -> Option<(i32, i32)> {
        obj_dimensions(self.shape, self.size)
    }

    /// Size of the box drawn on screen: twice the texture for double-size affine objects.
    pub fn bounds(&self) -> Option<(i32, i32)> {
        let (w, h) = self.dimensions()?;
        Some(if self.double { (w * 2, h * 2) } else { (w, h) })
    }

    /// Screen X of the left edge, -256..255.
    pub fn screen_x(&self) -> i32 {
        let x = i32::from(self.x);
        if x >= X_WRAP / 2 {
            x - X_WRAP
        } else {
            x
        }
    }

    /// Screen Y of the top edge. An object whose box reaches past line 255 is treated as
    /// starting above the screen: GBATEK's caution says a tall object "at Y>128 will be treated
    /// as at Y>-128", its top part shown at the top and nothing at the bottom.
    pub fn screen_y(&self) -> i32 {
        let y = i32::from(self.y);
        let h = self.bounds().map_or(0, |b| b.1);
        if y + h > Y_WRAP {
            y - Y_WRAP
        } else {
            y
        }
    }

    /// Whether the object is drawn at all (or contributes to the OBJ window).
    pub fn displayed(&self) -> bool {
        !self.hidden && self.mode != ObjMode::Prohibited && self.dimensions().is_some()
    }

    /// The row of the box that screen line `line` crosses, if any.
    pub fn row_on(&self, line: i32) -> Option<i32> {
        let (_, h) = self.bounds()?;
        let dy = line - self.screen_y();
        (0..h).contains(&dy).then_some(dy)
    }
}

/// One line of the OBJ layer.
#[derive(Clone, Debug)]
pub struct ObjLine {
    /// 15-bit colour of the front-most object pixel, or [`TRANSPARENT`].
    pub color: [u16; SCREEN_WIDTH],
    pub priority: [u8; SCREEN_WIDTH],
    pub semi: [bool; SCREEN_WIDTH],
    /// An OBJ-window object has an opaque pixel here.
    pub window: [bool; SCREEN_WIDTH],
}

impl Default for ObjLine {
    fn default() -> Self {
        ObjLine {
            color: [TRANSPARENT; SCREEN_WIDTH],
            priority: [0; SCREEN_WIDTH],
            semi: [false; SCREEN_WIDTH],
            window: [false; SCREEN_WIDTH],
        }
    }
}

/// The parts of the PPU state an object line depends on besides OAM and VRAM.
#[derive(Clone, Copy, Debug)]
pub struct ObjContext {
    /// DISPCNT bit 6: one-dimensional tile mapping.
    pub one_d: bool,
    /// Bitmap modes 3-5: OBJ tiles below 512 are not shown.
    pub bitmap_mode: bool,
    /// OBJ mosaic block size (1 = off).
    pub mosaic_h: i32,
    pub mosaic_v: i32,
}

impl Ppu {
    fn oam16(&self, byte: usize) -> u16 {
        u16::from_le_bytes([self.oam[byte], self.oam[byte + 1]])
    }

    /// Decoded OAM entry `index` (0..127).
    pub fn obj_attrs(&self, index: usize) -> ObjAttrs {
        let base = (index % OBJ_COUNT) * OAM_ENTRY_BYTES;
        ObjAttrs::decode(
            index,
            self.oam16(base),
            self.oam16(base + 2),
            self.oam16(base + 4),
        )
    }

    /// PA, PB, PC, PD of rotation/scaling group `group` (0..31), signed 8.8 fixed point.
    pub fn affine_group(&self, group: usize) -> [i32; 4] {
        let base = (group % AFFINE_GROUPS) * AFFINE_GROUP_BYTES + AFFINE_PARAM_OFFSET;
        std::array::from_fn(|i| i32::from(self.oam16(base + i * AFFINE_PARAM_STRIDE) as i16))
    }

    /// The 4-bit or 8-bit palette index at texture coordinates (`tx`, `ty`) of `obj`; 0 means
    /// transparent.
    fn obj_texel(&self, obj: &ObjAttrs, ctx: &ObjContext, tx: i32, ty: i32, width: i32) -> usize {
        let (tx, ty) = (tx as usize, ty as usize);
        // Tile numbers count 32-byte units; an 8 bpp tile is two units.
        let units_per_tile = if obj.bpp8 { 2 } else { 1 };
        let row_stride = if ctx.one_d {
            (width as usize / 8) * units_per_tile
        } else {
            TILES_PER_ROW_2D
        };
        // "In 2D mapping mode, the lower bit [of an 8 bpp tile number] is completely ignored."
        let base = if obj.bpp8 && !ctx.one_d {
            obj.tile & !1
        } else {
            obj.tile
        };
        let unit = base + (ty / 8) * row_stride + (tx / 8) * units_per_tile;
        let (px, py) = (tx % 8, ty % 8);
        let offset = if obj.bpp8 {
            (unit * TILE_UNIT_BYTES + py * 8 + px) & OBJ_VRAM_MASK
        } else {
            (unit * TILE_UNIT_BYTES + py * 4 + px / 2) & OBJ_VRAM_MASK
        };
        if ctx.bitmap_mode && offset < BITMAP_MODE_OBJ_START {
            return 0;
        }
        let byte = self.vram[OBJ_VRAM_BASE + offset];
        if obj.bpp8 {
            usize::from(byte)
        } else {
            // Low nibble = left pixel.
            usize::from((byte >> ((px & 1) * 4)) & 0xF)
        }
    }

    /// The OBJ layer of screen line `line`. All 128 objects are considered (the per-line
    /// render-time budget is not modelled, see the phase file's "Out of scope").
    pub fn obj_line(&self, line: i32, ctx: &ObjContext) -> ObjLine {
        let mut out = ObjLine::default();
        for index in 0..OBJ_COUNT {
            let obj = self.obj_attrs(index);
            if !obj.displayed() || obj.row_on(line).is_none() {
                continue;
            }
            self.draw_obj(&obj, line, ctx, &mut out);
        }
        out
    }

    fn draw_obj(&self, obj: &ObjAttrs, line: i32, ctx: &ObjContext, out: &mut ObjLine) {
        let (Some((w, h)), Some((bw, bh))) = (obj.dimensions(), obj.bounds()) else {
            return;
        };
        let (left, top) = (obj.screen_x(), obj.screen_y());
        // Mosaic: each block shows the pixel at its upper-left corner, blocks aligned to the
        // screen origin (GBATEK does not say where OBJ blocks start; unverified). A block corner
        // outside the object falls back to the object's first row/column.
        let mosaic = obj.mosaic && (ctx.mosaic_h > 1 || ctx.mosaic_v > 1);
        let sample_line = if mosaic {
            line - line.rem_euclid(ctx.mosaic_v)
        } else {
            line
        };
        let dy = (sample_line - top).max(0);
        let params = obj.affine.then(|| self.affine_group(obj.group));
        for sx in left.max(0)..(left + bw).min(SCREEN_WIDTH as i32) {
            let sample_x = if mosaic {
                sx - sx.rem_euclid(ctx.mosaic_h)
            } else {
                sx
            };
            let dx = (sample_x - left).max(0);
            let (tx, ty) = match params {
                // Centre-relative inverse transform: the box centre maps to the texture centre
                // (GBATEK: the rotation centre is the middle of the sprite, at (w/2, h/2)).
                Some([pa, pb, pc, pd]) => {
                    let (ix, iy) = (dx - bw / 2, dy - bh / 2);
                    let tx = ((pa * ix + pb * iy) >> 8) + w / 2;
                    let ty = ((pc * ix + pd * iy) >> 8) + h / 2;
                    if !(0..w).contains(&tx) || !(0..h).contains(&ty) {
                        continue;
                    }
                    (tx, ty)
                }
                None => (
                    if obj.hflip { w - 1 - dx } else { dx },
                    if obj.vflip { h - 1 - dy } else { dy },
                ),
            };
            let index = self.obj_texel(obj, ctx, tx, ty, w);
            if index == 0 {
                continue;
            }
            let x = sx as usize;
            if obj.mode == ObjMode::Window {
                out.window[x] = true;
                continue;
            }
            // Front-most: lower priority number, then lower OAM index (objects arrive in OAM
            // order, so only a strictly lower priority number replaces a pixel).
            if out.color[x] != TRANSPARENT && obj.priority >= out.priority[x] {
                continue;
            }
            let palette_index = if obj.bpp8 {
                OBJ_PALETTE_BASE + index
            } else {
                OBJ_PALETTE_BASE + obj.palette * 16 + index
            };
            out.color[x] = self.palette_color(palette_index);
            out.priority[x] = obj.priority;
            out.semi[x] = obj.mode == ObjMode::SemiTransparent;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poke16(mem: &mut [u8], addr: usize, v: u16) {
        mem[addr..addr + 2].copy_from_slice(&v.to_le_bytes());
    }

    fn set_obj(ppu: &mut Ppu, index: usize, a0: u16, a1: u16, a2: u16) {
        let b = index * OAM_ENTRY_BYTES;
        poke16(&mut ppu.oam, b, a0);
        poke16(&mut ppu.oam, b + 2, a1);
        poke16(&mut ppu.oam, b + 4, a2);
    }

    fn set_group(ppu: &mut Ppu, g: usize, p: [i16; 4]) {
        for (i, v) in p.iter().enumerate() {
            poke16(
                &mut ppu.oam,
                g * AFFINE_GROUP_BYTES + AFFINE_PARAM_OFFSET + i * AFFINE_PARAM_STRIDE,
                *v as u16,
            );
        }
    }

    const CTX: ObjContext = ObjContext {
        one_d: true,
        bitmap_mode: false,
        mosaic_h: 1,
        mosaic_v: 1,
    };

    #[test]
    fn every_shape_and_size() {
        let expected = [
            [(8, 8), (16, 16), (32, 32), (64, 64)],
            [(16, 8), (32, 8), (32, 16), (64, 32)],
            [(8, 16), (8, 32), (16, 32), (32, 64)],
        ];
        for (shape, row) in expected.iter().enumerate() {
            for (size, &dims) in row.iter().enumerate() {
                let o = ObjAttrs::decode(0, (shape as u16) << 14, (size as u16) << 14, 0);
                assert_eq!(o.dimensions(), Some(dims), "shape {shape} size {size}");
                assert_eq!(o.bounds(), Some(dims));
                let d = ObjAttrs::decode(
                    0,
                    (shape as u16) << 14 | ATTR0_AFFINE | ATTR0_DOUBLE_OR_HIDDEN,
                    (size as u16) << 14,
                    0,
                );
                assert_eq!(d.bounds(), Some((dims.0 * 2, dims.1 * 2)));
            }
        }
        assert_eq!(ObjAttrs::decode(0, 3 << 14, 0, 0).dimensions(), None);
        assert!(!ObjAttrs::decode(0, 3 << 14, 0, 0).displayed());
    }

    #[test]
    fn bit9_is_disable_without_affine_and_double_size_with_it() {
        let hidden = ObjAttrs::decode(0, ATTR0_DOUBLE_OR_HIDDEN, 0, 0);
        assert!(hidden.hidden && !hidden.double && !hidden.displayed());
        let double = ObjAttrs::decode(0, ATTR0_AFFINE | ATTR0_DOUBLE_OR_HIDDEN, 0, 0);
        assert!(double.double && !double.hidden && double.displayed());
        let prohibited = ObjAttrs::decode(0, 3 << ATTR0_MODE_SHIFT, 0, 0);
        assert!(!prohibited.displayed());
        // With the affine flag the flip bits are the group number.
        let a = ObjAttrs::decode(0, ATTR0_AFFINE, 31 << 9, 0);
        assert_eq!(a.group, 31);
        assert!(!a.hflip && !a.vflip);
        let f = ObjAttrs::decode(0, 0, ATTR1_HFLIP | ATTR1_VFLIP, 3 << 10 | 5 << 12 | 1023);
        assert!(f.hflip && f.vflip);
        assert_eq!((f.priority, f.palette, f.tile), (3, 5, 1023));
    }

    #[test]
    fn x_and_y_wrap() {
        let o = ObjAttrs::decode(0, 250, 500, 0); // 8x8 at y 250, x 500
        assert_eq!(o.screen_x(), -12);
        assert_eq!(o.screen_y(), -6);
        assert_eq!(o.row_on(0), Some(6));
        assert_eq!(o.row_on(1), Some(7));
        assert_eq!(o.row_on(2), None);
        let o = ObjAttrs::decode(0, 255, 255, 0);
        assert_eq!(o.screen_x(), 255);
        assert_eq!(o.row_on(1), Some(2));
        // An 8x8 object at 159 ends at line 166: not wrapped, still visible on line 159.
        let o = ObjAttrs::decode(0, 159, 0, 0);
        assert_eq!(o.row_on(159), Some(0));
        // A 64x64 double-size (128 tall) object at Y 130 is "treated as Y>-128": its bottom part
        // shows at the top, nothing at the bottom of the screen.
        let o = ObjAttrs::decode(0, 130 | ATTR0_AFFINE | ATTR0_DOUBLE_OR_HIDDEN, 3 << 14, 0);
        assert_eq!(o.screen_y(), -126);
        assert_eq!(o.row_on(0), Some(126));
        assert_eq!(o.row_on(140), None);
        // The same object at Y 128 fits (128 + 128 = 256) and is at the bottom.
        let o = ObjAttrs::decode(0, 128 | ATTR0_AFFINE | ATTR0_DOUBLE_OR_HIDDEN, 3 << 14, 0);
        assert_eq!(o.row_on(140), Some(12));
        assert_eq!(o.row_on(0), None);
    }

    #[test]
    fn affine_groups_live_in_the_oam_gaps() {
        let mut ppu = Ppu::new();
        set_group(&mut ppu, 1, [0x100, -2, 3, -0x80]);
        assert_eq!(ppu.affine_group(1), [0x100, -2, 3, -0x80]);
        // PA of group 1 is the fourth halfword of entry 4, which does not touch its attributes.
        assert_eq!(ppu.obj_attrs(4), ObjAttrs::decode(4, 0, 0, 0));
        assert_eq!(ppu.oam16(4 * 8 + 6), 0x100);
    }

    /// 4 bpp tile `n` at OBJ VRAM: every pixel has palette index `n & 0xF | 1`.
    fn fill_tile_4bpp(ppu: &mut Ppu, unit: usize, index: u8) {
        let b = OBJ_VRAM_BASE + unit * 32;
        ppu.vram[b..b + 32].fill(index << 4 | index);
    }

    #[test]
    fn mapping_1d_and_2d_and_8bpp_tile_numbers() {
        let mut ppu = Ppu::new();
        for unit in 0..80 {
            fill_tile_4bpp(&mut ppu, unit, (unit % 15 + 1) as u8);
        }
        // 16x16, 4 bpp, tile 4.
        let o = ObjAttrs::decode(0, 0, 1 << 14, 4);
        let one = ObjContext { one_d: true, ..CTX };
        let two = ObjContext {
            one_d: false,
            ..CTX
        };
        let unit_of = |idx: usize| (idx + 14) % 15; // inverse of unit % 15 + 1 for small units
                                                    // 1D: rows of tiles 4,5 then 6,7. 2D: 4,5 then 36,37.
        assert_eq!(unit_of(ppu.obj_texel(&o, &one, 8, 0, 16)), 5);
        assert_eq!(unit_of(ppu.obj_texel(&o, &one, 0, 8, 16)), 6);
        assert_eq!(unit_of(ppu.obj_texel(&o, &two, 8, 8, 16)), 37 % 15);
        // 8 bpp, 16x16, tile 5: 1D uses 5,7 then 9,11 (two units per tile, bit 0 kept);
        // 2D ignores bit 0: 4,6 then 36,38.
        let o = ObjAttrs::decode(0, ATTR0_8BPP, 1 << 14, 5);
        let byte = |unit: usize| ppu.vram[OBJ_VRAM_BASE + unit * 32];
        assert_eq!(ppu.obj_texel(&o, &one, 8, 0, 16), usize::from(byte(7)));
        assert_eq!(ppu.obj_texel(&o, &one, 0, 8, 16), usize::from(byte(9)));
        assert_eq!(ppu.obj_texel(&o, &two, 0, 0, 16), usize::from(byte(4)));
        assert_eq!(ppu.obj_texel(&o, &two, 8, 8, 16), usize::from(byte(38)));
    }

    #[test]
    fn bitmap_modes_hide_tiles_below_512() {
        let mut ppu = Ppu::new();
        fill_tile_4bpp(&mut ppu, 511, 3);
        fill_tile_4bpp(&mut ppu, 512, 4);
        let bm = ObjContext {
            bitmap_mode: true,
            ..CTX
        };
        let low = ObjAttrs::decode(0, 0, 0, 511);
        let high = ObjAttrs::decode(0, 0, 0, 512);
        assert_eq!(ppu.obj_texel(&low, &CTX, 0, 0, 8), 3);
        assert_eq!(ppu.obj_texel(&low, &bm, 0, 0, 8), 0);
        assert_eq!(ppu.obj_texel(&high, &bm, 0, 0, 8), 4);
    }

    fn set_obj_palette(ppu: &mut Ppu) {
        for i in 0..256usize {
            poke16(&mut ppu.palette, (256 + i) * 2, i as u16 + 1);
        }
    }

    #[test]
    fn flips_priority_ties_and_the_obj_window() {
        let mut ppu = Ppu::new();
        set_obj_palette(&mut ppu);
        // Tile 1: column c has index c + 1 (4 bpp).
        for row in 0..8 {
            let b = OBJ_VRAM_BASE + 32 + row * 4;
            ppu.vram[b..b + 4].copy_from_slice(&[0x21, 0x43, 0x65, 0x87]);
        }
        // Object 0: x 10, priority 1, h-flipped. Object 1: x 12, priority 1 (loses the tie).
        // Object 2: x 14, priority 0 (wins where it overlaps). Object 3: OBJ window at x 100.
        set_obj(&mut ppu, 0, 0, 10 | ATTR1_HFLIP, 1 | 1 << 10);
        set_obj(&mut ppu, 1, 0, 12, 1 | 1 << 10);
        set_obj(&mut ppu, 2, 1 << 10, 14, 1);
        set_obj(&mut ppu, 3, 2 << 10, 100, 1);
        let line = ppu.obj_line(0, &CTX);
        let colour = |i: usize| ppu.palette_color(256 + i);
        assert_eq!(line.color[10], colour(8), "h-flip: last column first");
        assert_eq!(
            line.color[13],
            colour(5),
            "object 0 wins the tie with object 1"
        );
        assert_eq!(
            line.color[14],
            colour(1),
            "object 2 has the lower priority number"
        );
        assert!(line.semi[14]);
        assert_eq!(line.priority[14], 0);
        assert_eq!(
            line.color[100], TRANSPARENT,
            "OBJ-window objects are not drawn"
        );
        assert!(line.window[100] && line.window[107] && !line.window[108]);
        assert_eq!(line.color[9], TRANSPARENT);
        assert_eq!(line.color[21], colour(8), "object 2 ends at 21");
        assert_eq!(line.color[22], TRANSPARENT);
    }

    /// Slow reference: for every box pixel, the inverse transform written out directly.
    fn reference_affine(ppu: &Ppu, obj: &ObjAttrs, line: i32) -> Vec<Option<usize>> {
        let (w, h) = obj.dimensions().unwrap();
        let (bw, bh) = obj.bounds().unwrap();
        let [pa, pb, pc, pd] = ppu.affine_group(obj.group);
        let mut out = vec![None; SCREEN_WIDTH];
        let cy = line - obj.screen_y() - bh / 2;
        for (x, slot) in out.iter_mut().enumerate() {
            let cx = x as i32 - obj.screen_x() - bw / 2;
            if !(-bw / 2..bw / 2).contains(&cx) || !(-bh / 2..bh / 2).contains(&cy) {
                continue;
            }
            let u = (pa * cx + pb * cy).div_euclid(256) + w / 2;
            let v = (pc * cx + pd * cy).div_euclid(256) + h / 2;
            if u < 0 || v < 0 || u >= w || v >= h {
                continue;
            }
            // Texture: index = (u + 3 * v) % 15 + 1, laid out in 1D 8 bpp tiles.
            *slot = Some(((u + 3 * v) % 15 + 1) as usize);
        }
        out
    }

    #[test]
    fn affine_objects_match_a_slow_reference() {
        let mut ppu = Ppu::new();
        set_obj_palette(&mut ppu);
        // A 32x16 8 bpp texture at tile 0, 1D: index (u + 3v) % 15 + 1.
        let (w, h) = (32usize, 16usize);
        for v in 0..h {
            for u in 0..w {
                let unit = (v / 8) * (w / 8) * 2 + (u / 8) * 2;
                ppu.vram[OBJ_VRAM_BASE + unit * 32 + (v % 8) * 8 + u % 8] =
                    ((u + 3 * v) % 15 + 1) as u8;
            }
        }
        let cases: [[i16; 4]; 5] = [
            [0x100, 0, 0, 0x100],      // identity
            [0, -0x100, 0x100, 0],     // 90 degrees
            [0x80, 0, 0, 0x80],        // zoom x2
            [0xB5, -0xB5, 0xB5, 0xB5], // 45 degrees, about 1/sqrt(2) scale
            [-0x100, 0x40, 0x13, 0x1C0],
        ];
        for (g, params) in cases.iter().enumerate() {
            set_group(&mut ppu, g, *params);
            for double in [false, true] {
                let a0 = 20
                    | ATTR0_AFFINE
                    | ATTR0_8BPP
                    | 1 << 14
                    | if double { ATTR0_DOUBLE_OR_HIDDEN } else { 0 };
                let a1 = 50 | (g as u16) << 9 | 2 << 14; // 32x16
                set_obj(&mut ppu, 0, a0, a1, 0);
                let obj = ppu.obj_attrs(0);
                for line in 15..60 {
                    let got = ppu.obj_line(line, &CTX);
                    let want = reference_affine(&ppu, &obj, line);
                    for x in 0..SCREEN_WIDTH {
                        let expected = want[x].map_or(TRANSPARENT, |i| ppu.palette_color(256 + i));
                        assert_eq!(
                            got.color[x], expected,
                            "group {g} double {double} line {line} x {x}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn obj_mosaic_samples_block_corners() {
        let mut ppu = Ppu::new();
        set_obj_palette(&mut ppu);
        for row in 0..8 {
            let b = OBJ_VRAM_BASE + 32 + row * 4;
            ppu.vram[b..b + 4].copy_from_slice(&[0x21, 0x43, 0x65, 0x87]);
        }
        set_obj(&mut ppu, 0, ATTR0_MOSAIC, 0, 1);
        let ctx = ObjContext {
            mosaic_h: 4,
            mosaic_v: 4,
            ..CTX
        };
        let line = ppu.obj_line(2, &ctx);
        let colour = |i: usize| ppu.palette_color(256 + i);
        assert_eq!(line.color[0..4], [colour(1); 4]);
        assert_eq!(line.color[4..8], [colour(5); 4]);
        // Without the per-object flag, no mosaic.
        let second = ppu.palette_color(256 + 2);
        set_obj(&mut ppu, 0, 0, 0, 1);
        assert_eq!(ppu.obj_line(2, &ctx).color[1], second);
    }
}
