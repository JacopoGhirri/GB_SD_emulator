//! Debug views of video memory for `gba-cli` (CLAUDE.md section 8, step 4): each BG layer on
//! its own, a whole BG map, the tile atlas, the palette. They read the PPU without changing it.
//!
//! A layer view renders all 160 lines from the registers as they are *now* (affine layers start
//! from BGxX/BGxY and step by PB/PD per line), so per-line effects made by HBlank DMA or IRQs are
//! not reproduced; the composite (the real framebuffer) shows those. Likewise vertical mosaic on
//! an affine layer is not latched here.

use super::obj::{ObjAttrs, AFFINE_GROUPS, OBJ_COUNT};
use super::render::{bg_kind, rgb, BgKind, TRANSPARENT};
use super::{sign_extend_28, Ppu, VRAM_SIZE};
use crate::io;
use crate::{SCREEN_HEIGHT, SCREEN_WIDTH};

/// Colour used for transparent pixels in the debug images (magenta, as in most tile viewers).
pub const DEBUG_TRANSPARENT: u32 = 0x00FF_00FF;

/// An image of 0x00RRGGBB pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DebugImage {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u32>,
}

fn to_rgb_or_marker(c: u16) -> u32 {
    if c == TRANSPARENT {
        DEBUG_TRANSPARENT
    } else {
        rgb(c)
    }
}

/// Tiles per row in the tile atlas.
const ATLAS_TILES_PER_ROW: usize = 32;

impl Ppu {
    /// Background `bg` alone at screen size, `None` if the current mode has no such layer.
    /// Shown whether or not DISPCNT enables it.
    pub fn debug_layer(&self, bg: usize) -> Option<DebugImage> {
        let kind = bg_kind(self.mode(), bg)?;
        let mut pixels = Vec::with_capacity(SCREEN_WIDTH * SCREEN_HEIGHT);
        let reference = match kind {
            BgKind::Text => (0, 0),
            _ => {
                let base = if bg == 2 {
                    io::BG2X.addr
                } else {
                    io::BG3X.addr
                };
                (
                    sign_extend_28(self.reg32(base)),
                    sign_extend_28(self.reg32(base + 4)),
                )
            }
        };
        let (pb, pd) = if bg >= 2 {
            self.affine_line_step(bg - 2)
        } else {
            (0, 0)
        };
        for y in 0..SCREEN_HEIGHT {
            let mut line = [TRANSPARENT; SCREEN_WIDTH];
            let step = y as i32;
            let r = (
                reference.0.wrapping_add(pb.wrapping_mul(step)),
                reference.1.wrapping_add(pd.wrapping_mul(step)),
            );
            self.bg_line(bg, kind, y, r, &mut line);
            pixels.extend(line.iter().map(|&c| to_rgb_or_marker(c)));
        }
        Some(DebugImage {
            width: SCREEN_WIDTH,
            height: SCREEN_HEIGHT,
            pixels,
        })
    }

    /// The whole map of background `bg` (text: 256/512 square or wide; affine: 128..1024
    /// square), unscrolled. `None` for a bitmap layer or a layer the mode does not have.
    pub fn debug_bg_map(&self, bg: usize) -> Option<DebugImage> {
        match bg_kind(self.mode(), bg)? {
            BgKind::Text => {
                let (w, h) = self.text_size(bg);
                let pixels = (0..h)
                    .flat_map(|y| (0..w).map(move |x| (x, y)))
                    .map(|(x, y)| to_rgb_or_marker(self.text_pixel(bg, x, y)))
                    .collect();
                Some(DebugImage {
                    width: w,
                    height: h,
                    pixels,
                })
            }
            BgKind::Affine => {
                let s = self.affine_size(bg);
                let pixels = (0..s)
                    .flat_map(|y| (0..s).map(move |x| (x, y)))
                    .map(|(x, y)| to_rgb_or_marker(self.affine_pixel(bg, x, y)))
                    .collect();
                Some(DebugImage {
                    width: s as usize,
                    height: s as usize,
                    pixels,
                })
            }
            BgKind::Bitmap(_) => None,
        }
    }

    /// All of VRAM as 8x8 tiles, 32 per row: 3072 tiles at 4 bpp (`palette_bank` 0-15 = BG
    /// palettes, 16-31 = OBJ palettes), 1536 at 8 bpp (BG palette, or the OBJ palette when
    /// `palette_bank >= 16`). Colour 0 is drawn as itself, not transparent, so the atlas shows
    /// every byte.
    pub fn debug_tiles(&self, palette_bank: usize, bpp8: bool) -> DebugImage {
        let tile_bytes = if bpp8 { 64 } else { 32 };
        let tiles = VRAM_SIZE / tile_bytes;
        let width = ATLAS_TILES_PER_ROW * 8;
        let height = tiles / ATLAS_TILES_PER_ROW * 8;
        let obj = if palette_bank >= 16 { 256 } else { 0 };
        let mut pixels = vec![0; width * height];
        for tile in 0..tiles {
            let (tx, ty) = (
                tile % ATLAS_TILES_PER_ROW * 8,
                tile / ATLAS_TILES_PER_ROW * 8,
            );
            for py in 0..8 {
                for px in 0..8 {
                    let base = tile * tile_bytes;
                    let index = if bpp8 {
                        usize::from(self.vram[base + py * 8 + px])
                    } else {
                        let b = self.vram[base + py * 4 + px / 2];
                        (palette_bank % 16) * 16 + usize::from((b >> ((px & 1) * 4)) & 0xF)
                    };
                    pixels[(ty + py) * width + tx + px] = rgb(self.palette_color(obj + index));
                }
            }
        }
        DebugImage {
            width,
            height,
            pixels,
        }
    }

    /// The OBJ layer alone at screen size, from OAM and the registers as they are now. With
    /// `priority` set, only object pixels of that priority are shown. OBJ-window objects are not
    /// drawn here (see [`Ppu::debug_obj_window`]). Shown whether or not DISPCNT enables objects.
    pub fn debug_obj_layer(&self, priority: Option<u8>) -> DebugImage {
        let ctx = self.obj_context();
        let mut pixels = Vec::with_capacity(SCREEN_WIDTH * SCREEN_HEIGHT);
        for y in 0..SCREEN_HEIGHT {
            let line = self.obj_line(y as i32, &ctx);
            pixels.extend((0..SCREEN_WIDTH).map(|x| {
                if priority.is_some_and(|p| p != line.priority[x]) {
                    DEBUG_TRANSPARENT
                } else {
                    to_rgb_or_marker(line.color[x])
                }
            }));
        }
        DebugImage {
            width: SCREEN_WIDTH,
            height: SCREEN_HEIGHT,
            pixels,
        }
    }

    /// The OBJ window region (white) made by OBJ-window objects; black elsewhere.
    pub fn debug_obj_window(&self) -> DebugImage {
        let ctx = self.obj_context();
        let mut pixels = Vec::with_capacity(SCREEN_WIDTH * SCREEN_HEIGHT);
        for y in 0..SCREEN_HEIGHT {
            let line = self.obj_line(y as i32, &ctx);
            pixels.extend(line.window.iter().map(|&w| if w { 0x00FF_FFFF } else { 0 }));
        }
        DebugImage {
            width: SCREEN_WIDTH,
            height: SCREEN_HEIGHT,
            pixels,
        }
    }

    /// All 128 decoded OAM entries.
    pub fn debug_oam(&self) -> Vec<ObjAttrs> {
        (0..OBJ_COUNT).map(|i| self.obj_attrs(i)).collect()
    }

    /// PA, PB, PC, PD of all 32 rotation/scaling groups.
    pub fn debug_affine_groups(&self) -> Vec<[i32; 4]> {
        (0..AFFINE_GROUPS).map(|g| self.affine_group(g)).collect()
    }

    /// The 512 palette colours as a 16x32 image: rows 0-15 BG palettes, rows 16-31 OBJ.
    pub fn debug_palette(&self) -> DebugImage {
        DebugImage {
            width: 16,
            height: 32,
            pixels: (0..512).map(|i| rgb(self.palette_color(i))).collect(),
        }
    }
}
