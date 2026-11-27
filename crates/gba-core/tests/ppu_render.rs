//! Background rendering, mode by mode, with hand-assembled ROMs whose pixels are computable by
//! hand (phase G6, task 7). Each ROM sets up a scene and parks in `b .`; the test then runs two
//! whole frames and asserts specific pixels of the framebuffer.

mod common;

use common::asm::{Asm, RomBuilder};
use common::{run_gba_until_idle, Outcome};
use gba_core::ppu::render::rgb;
use gba_core::{Cartridge, Gba, GbaConfig, SCREEN_WIDTH};

const DISPCNT: u32 = 0x0400_0000;
const BG0CNT: u32 = 0x0400_0008;
const BG1CNT: u32 = 0x0400_000A;
const BG2CNT: u32 = 0x0400_000C;
const BG1HOFS: u32 = 0x0400_0014;
const BG1VOFS: u32 = 0x0400_0016;
const BG2PA: u32 = 0x0400_0020;
const BG2PD: u32 = 0x0400_0026;
const BG2X: u32 = 0x0400_0028;
const PALETTE: u32 = 0x0500_0000;
const VRAM: u32 = 0x0600_0000;

const BG0_ON: u16 = 1 << 8;
const BG1_ON: u16 = 1 << 9;
const BG2_ON: u16 = 1 << 10;
const FRAME_1: u16 = 1 << 4;
const FORCED_BLANK: u16 = 1 << 7;

const RED: u16 = 0x001F;
const GREEN: u16 = 0x03E0;
const BLUE: u16 = 0x7C00;
const BACKDROP: u16 = 0x4210; // mid grey

/// Assemble `scene`, run it to its idle loop, then two full frames.
fn render(scene: impl FnOnce(&mut Asm)) -> Gba {
    let mut asm = Asm::new();
    asm.store16(PALETTE, BACKDROP);
    scene(&mut asm);
    asm.idle();
    let rom = RomBuilder::new().program(asm).build();
    let mut gba = Gba::new(Cartridge::from_bytes(rom).unwrap(), GbaConfig::default());
    match run_gba_until_idle(&mut gba, 10) {
        Outcome::Idle { .. } => {}
        Outcome::Hang { snapshot, .. } => panic!("scene did not finish: {}", snapshot.trace_line()),
    }
    gba.run_frame();
    gba.run_frame();
    gba
}

fn px(gba: &Gba, x: usize, y: usize) -> u32 {
    gba.framebuffer()[y * SCREEN_WIDTH + x]
}

fn words(bytes: &[u8]) -> u32 {
    assert_eq!(bytes.len() % 4, 0);
    (bytes.len() / 4) as u32
}

#[test]
fn mode3_solid_colour_with_single_pixels() {
    let gba = render(|a| {
        let fill = a.data(&[0x1F, 0x00, 0x1F, 0x00]); // two red pixels
        a.dma3_copy(fill, VRAM, 240 * 160 / 2, true);
        a.store16(VRAM + 2 * (5 * 240 + 10), GREEN);
        a.store16(VRAM + 2 * (159 * 240 + 239), 0); // black: mode 3 colours are opaque
        a.store16(DISPCNT, 3 | BG2_ON);
    });
    assert_eq!(px(&gba, 0, 0), rgb(RED));
    assert_eq!(px(&gba, 100, 100), rgb(RED));
    assert_eq!(px(&gba, 10, 5), rgb(GREEN));
    assert_eq!(px(&gba, 239, 159), 0, "colour 0 is black, not the backdrop");
}

/// Mode 4: line 0 of frame 0 holds palette indices 0..239, frame 1 the reverse. Palette entry
/// i is the 15-bit colour i (red = i & 31, green = i >> 5).
fn mode4_scene(frame1: bool) -> Gba {
    render(|a| {
        let ramp: Vec<u8> = (0..240u32).map(|x| x as u8).collect();
        let reverse: Vec<u8> = (0..240u32).map(|x| (239 - x) as u8).collect();
        let pal: Vec<u8> = (0..256u16).flat_map(|i| i.to_le_bytes()).collect();
        let (r, v, p) = (a.data(&ramp), a.data(&reverse), a.data(&pal));
        a.dma3_copy(p, PALETTE, words(&pal), false);
        a.store16(PALETTE, BACKDROP); // entry 0 is the backdrop again
        a.dma3_copy(r, VRAM, 60, false);
        a.dma3_copy(v, VRAM + 0xA000, 60, false);
        a.store16(DISPCNT, 4 | BG2_ON | if frame1 { FRAME_1 } else { 0 });
    })
}

#[test]
fn mode4_palette_gradient_and_frame_select() {
    let gba = mode4_scene(false);
    assert_eq!(px(&gba, 0, 0), rgb(BACKDROP), "index 0 is transparent");
    for x in [1usize, 2, 31, 32, 100, 200, 239] {
        assert_eq!(px(&gba, x, 0), rgb(x as u16), "x = {x}");
    }
    assert_eq!(px(&gba, 5, 1), rgb(BACKDROP), "line 1 is empty");

    let gba = mode4_scene(true);
    assert_eq!(px(&gba, 0, 0), rgb(239), "frame 1 (0x0600A000)");
    assert_eq!(px(&gba, 239, 0), rgb(BACKDROP));
}

/// A 4 bpp tile whose row 0 has colour indices 1..8 from left to right and whose other rows
/// are all index 9.
fn ramp_tile_4bpp() -> Vec<u8> {
    let mut t = vec![0x21, 0x43, 0x65, 0x87];
    t.extend(std::iter::repeat_n(0x99, 28));
    t
}

/// Palette bank 2 (entries 32..47): entry 32 + i = colour i * 2 (distinct reds).
fn bank2_palette(a: &mut Asm) {
    for i in 1..16u16 {
        a.store16(PALETTE + 2 * (32 + u32::from(i)), i * 2);
    }
}

#[test]
fn text_bg_tiles_flips_palette_bank_and_scroll() {
    // BG1: 4 bpp, char base 0, screen base 8 (0x4000), 256x256. Tile 1 = ramp tile. Map row 0:
    // (0,0) tile 1 bank 2, (1,0) tile 1 h-flipped, (0,1) tile 1 v-flipped. HOFS = 4, VOFS = 0.
    let gba = render(|a| {
        let t = a.data(&ramp_tile_4bpp());
        a.dma3_copy(t, VRAM + 32, 8, false);
        bank2_palette(a);
        let bank2 = 2 << 12;
        a.store16(VRAM + 0x4000, 1 | bank2);
        a.store16(VRAM + 0x4002, 1 | bank2 | 1 << 10);
        a.store16(VRAM + 0x4000 + 64, 1 | bank2 | 1 << 11);
        a.store16(BG1CNT, 8 << 8);
        a.store16(BG1HOFS, 4);
        a.store16(BG1VOFS, 0);
        a.store16(DISPCNT, BG1_ON);
    });
    let c = |i: u16| rgb(i * 2);
    // Screen x maps to map x + 4: tile (0,0) pixels 4..7 at x = 0..3, indices 5..8.
    assert_eq!(px(&gba, 0, 0), c(5));
    assert_eq!(px(&gba, 3, 0), c(8));
    // x = 4..11 is tile (1,0), flipped: index 8 first.
    assert_eq!(px(&gba, 4, 0), c(8));
    assert_eq!(px(&gba, 11, 0), c(1));
    assert_eq!(px(&gba, 12, 0), rgb(BACKDROP), "tile 0 is empty");
    assert_eq!(px(&gba, 0, 1), c(9), "row 1 of the tile");
    // Tile (0,1) v-flipped: its screen row 15 is the tile's row 0.
    assert_eq!(px(&gba, 0, 15), c(5));
    assert_eq!(px(&gba, 0, 8), c(9));
    // Horizontal wrap: map x = 256 + 0 at screen x = 252.
    assert_eq!(px(&gba, 239, 0), rgb(BACKDROP));
}

#[test]
fn text_bg_8bpp_and_512_wide_map() {
    // BG0: 8 bpp, char base 0, screen base 16 (0x8000), 512x256. Tile 1 (64 bytes at 0x40):
    // index = column + 1. SC0 (0,0) = tile 1; SC1 (0,0) = tile 1 h-flipped. HOFS = 252.
    let gba = render(|a| {
        let tile: Vec<u8> = (0..64u8).map(|i| i % 8 + 1).collect();
        let t = a.data(&tile);
        a.dma3_copy(t, VRAM + 64, 16, false);
        for i in 1..9u16 {
            a.store16(PALETTE + 2 * u32::from(i), i * 3);
        }
        a.store16(VRAM + 0x8000, 1);
        a.store16(VRAM + 0x8800, 1 | 1 << 10);
        a.store16(BG0CNT, 1 << 7 | 16 << 8 | 1 << 14);
        a.store16(0x0400_0010, 252);
        a.store16(DISPCNT, BG0_ON);
    });
    // Map x 252..255 is SC0 tile 31 (empty); map x 256 starts SC1's flipped tile.
    assert_eq!(px(&gba, 3, 0), rgb(BACKDROP));
    assert_eq!(px(&gba, 4, 0), rgb(8 * 3));
    assert_eq!(px(&gba, 11, 0), rgb(3));
    assert_eq!(px(&gba, 12, 0), rgb(BACKDROP), "SC1 tile 1 is empty");
}

/// Mode 1, BG2 affine 128x128, char base 0, screen base 8 (0x4000). Tile 1 is 8 bpp with index
/// = y * 8 + x + 1 (1..64); map byte (0,0) = 1, everything else tile 0 (empty).
fn affine_scene(pa_pd: u16, wrap: bool) -> Gba {
    render(|a| {
        let tile: Vec<u8> = (0..64u8).map(|i| i + 1).collect();
        let t = a.data(&tile);
        a.dma3_copy(t, VRAM + 64, 16, false);
        for i in 1..65u16 {
            a.store16(PALETTE + 2 * u32::from(i), i);
        }
        a.store16(VRAM + 0x4000, 1); // map byte (0,0) = tile 1 (byte write would duplicate)
        a.store16(BG2CNT, 8 << 8 | if wrap { 1 << 13 } else { 0 });
        a.store16(BG2PA, pa_pd);
        a.store16(BG2PD, pa_pd);
        a.store32(BG2X, 0);
        a.store16(DISPCNT, 1 | BG2_ON);
    })
}

#[test]
fn affine_bg_identity_scaling_and_wrap() {
    let gba = affine_scene(0x100, false);
    assert_eq!(px(&gba, 0, 0), rgb(1));
    assert_eq!(px(&gba, 7, 0), rgb(8));
    assert_eq!(px(&gba, 3, 2), rgb(2 * 8 + 3 + 1));
    assert_eq!(
        px(&gba, 8, 0),
        rgb(BACKDROP),
        "map byte (1,0) = tile 0, empty"
    );
    assert_eq!(
        px(&gba, 128, 0),
        rgb(BACKDROP),
        "outside 128x128: transparent"
    );

    // 2x zoom: PA = PD = 0.5, so screen (x, y) shows map (x / 2, y / 2).
    let gba = affine_scene(0x80, false);
    assert_eq!(px(&gba, 1, 1), rgb(1));
    assert_eq!(px(&gba, 2, 0), rgb(2));
    assert_eq!(px(&gba, 15, 15), rgb(7 * 8 + 7 + 1));
    assert_eq!(px(&gba, 16, 0), rgb(BACKDROP));

    let gba = affine_scene(0x100, true);
    assert_eq!(px(&gba, 128, 0), rgb(1), "wraparound repeats the map");
    assert_eq!(px(&gba, 131, 129), rgb(8 + 3 + 1));
}

/// Mode 5: 160x128, frame 0 pixel (0,0) red and (159,127) green; frame 1 pixel (0,0) blue.
fn mode5_scene(frame1: bool) -> Gba {
    render(|a| {
        a.store16(VRAM, RED);
        a.store16(VRAM + 2 * (127 * 160 + 159), GREEN);
        a.store16(VRAM + 0xA000, BLUE);
        a.store16(DISPCNT, 5 | BG2_ON | if frame1 { FRAME_1 } else { 0 });
    })
}

#[test]
fn mode5_frames_and_backdrop_outside_160x128() {
    let gba = mode5_scene(false);
    assert_eq!(px(&gba, 0, 0), rgb(RED));
    assert_eq!(px(&gba, 159, 127), rgb(GREEN));
    assert_eq!(px(&gba, 1, 0), 0, "inside the bitmap: black");
    assert_eq!(px(&gba, 160, 0), rgb(BACKDROP));
    assert_eq!(px(&gba, 0, 128), rgb(BACKDROP));
    let gba = mode5_scene(true);
    assert_eq!(px(&gba, 0, 0), rgb(BLUE));
}

/// Two solid 4 bpp layers: BG0 red, BG1 green, with the given priorities.
fn priority_scene(prio0: u16, prio1: u16) -> Gba {
    render(|a| {
        let solid = a.data(&[0x11; 32]);
        a.dma3_copy(solid, VRAM + 32, 8, false);
        a.store16(PALETTE + 2, RED);
        a.store16(PALETTE + 2 * 17, GREEN);
        a.store16(VRAM + 0x4000, 1); // BG0 map at screen base 8
        a.store16(VRAM + 0x4800, 1 | 1 << 12); // BG1 map at screen base 9, palette bank 1
        a.store16(BG0CNT, 8 << 8 | prio0);
        a.store16(BG1CNT, 9 << 8 | prio1);
        a.store16(DISPCNT, BG0_ON | BG1_ON);
    })
}

#[test]
fn bg_priority_then_bg_number() {
    assert_eq!(
        px(&priority_scene(1, 0), 0, 0),
        rgb(GREEN),
        "BG1 priority 0 in front"
    );
    assert_eq!(px(&priority_scene(0, 1), 0, 0), rgb(RED));
    assert_eq!(
        px(&priority_scene(2, 2), 0, 0),
        rgb(RED),
        "tie: lower BG number wins"
    );
    assert_eq!(px(&priority_scene(2, 2), 8, 0), rgb(BACKDROP));
}

#[test]
fn forced_blank_is_white_and_a_disabled_layer_shows_the_backdrop() {
    let gba = render(|a| {
        a.store16(VRAM, RED);
        a.store16(DISPCNT, 3 | BG2_ON | FORCED_BLANK);
    });
    assert_eq!(px(&gba, 0, 0), 0x00FF_FFFF);
    let gba = render(|a| {
        a.store16(VRAM, RED);
        a.store16(DISPCNT, 3);
    });
    assert_eq!(px(&gba, 0, 0), rgb(BACKDROP));
}
