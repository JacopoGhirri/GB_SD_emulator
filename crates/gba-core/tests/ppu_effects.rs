//! Windows, colour effects and mosaic with hand-assembled scene ROMs whose pixels are computable
//! by hand (phase G7, task 8).

mod common;

use common::asm::Asm;
use common::scene::*;
use gba_core::ppu::render::rgb;

/// BGR555 from 5-bit channels.
const fn bgr(r: u16, g: u16, b: u16) -> u16 {
    r | g << 5 | b << 10
}

/// BG `bg` (0 or 1) covers the screen with solid tile `tile` (index 1, palette bank `bank`):
/// char base 0, screen base 8 + bg, the whole 32x32 map filled.
fn solid_bg(a: &mut Asm, bg: u32, tile: u16, bank: u16, priority: u16) {
    fill(a, VRAM + u32::from(tile) * 32, 0x1111_1111, 8);
    let entry = u32::from(tile | bank << 12);
    fill(a, VRAM + 0x4000 + bg * 0x800, entry | entry << 16, 512);
    a.store16(BG0CNT + 2 * bg, (8 + bg as u16) << 8 | priority);
}

#[test]
fn win0_rectangle_hides_a_bg() {
    let gba = render("g7_win0", |a| {
        a.store16(PALETTE + 2, RED);
        solid_bg(a, 0, 1, 0, 0);
        a.store16(WIN0H, 10 << 8 | 20);
        a.store16(WIN0V, 5 << 8 | 15);
        a.store16(WININ, 0); // nothing inside WIN0
        a.store16(WINOUT, 0x01); // BG0 outside
        a.store16(DISPCNT, BG0_ON | WIN0_ON);
    });
    assert_eq!(px(&gba, 10, 5), rgb(BACKDROP));
    assert_eq!(px(&gba, 19, 14), rgb(BACKDROP));
    assert_eq!(px(&gba, 20, 5), rgb(RED), "X2 is exclusive");
    assert_eq!(px(&gba, 9, 5), rgb(RED));
    assert_eq!(px(&gba, 10, 15), rgb(RED), "Y2 is exclusive");
    assert_eq!(px(&gba, 10, 4), rgb(RED));
}

#[test]
fn obj_window_selects_a_region() {
    let gba = render("g7_obj_window", |a| {
        a.store16(PALETTE + 2, RED);
        a.store16(PALETTE + 2 * 17, GREEN);
        solid_bg(a, 0, 1, 0, 0);
        solid_bg(a, 1, 1, 1, 1);
        // An 8x8 OBJ-window object at (50, 50); its colour never shows.
        a.store16(OBJ_PALETTE + 2, BLUE);
        fill(a, OBJ_VRAM + 32, 0x1111_1111, 8);
        obj(a, 0, 50 | 2 << 10, 50, 1);
        a.store16(WINOUT, 0x01 | 0x02 << 8); // outside: BG0; OBJ window: BG1
        a.store16(DISPCNT, BG0_ON | BG1_ON | OBJ_ON | OBJ_1D | OBJ_WIN_ON);
    });
    assert_eq!(px(&gba, 50, 50), rgb(GREEN));
    assert_eq!(px(&gba, 57, 57), rgb(GREEN));
    assert_eq!(px(&gba, 58, 50), rgb(RED));
    assert_eq!(px(&gba, 49, 50), rgb(RED));
    assert_eq!(px(&gba, 0, 0), rgb(RED));
}

#[test]
fn alpha_blend_of_two_flat_colours() {
    // BG0 (20, 10, 0) over BG1 (0, 10, 30), EVA 12/16, EVB 4/16:
    // r = (240 + 0) / 16 = 15, g = (120 + 40) / 16 = 10, b = (0 + 120) / 16 = 7.
    let gba = render("g7_alpha", |a| {
        a.store16(PALETTE + 2, bgr(20, 10, 0));
        a.store16(PALETTE + 2 * 17, bgr(0, 10, 30));
        solid_bg(a, 0, 1, 0, 0);
        solid_bg(a, 1, 1, 1, 1);
        a.store16(BLDCNT, 1 | 1 << 6 | 1 << (8 + 1));
        a.store16(BLDALPHA, 12 | 4 << 8);
        a.store16(DISPCNT, BG0_ON | BG1_ON);
    });
    assert_eq!(px(&gba, 0, 0), rgb(bgr(15, 10, 7)));
    assert_eq!(px(&gba, 239, 159), rgb(bgr(15, 10, 7)));
}

#[test]
fn semi_transparent_object_over_a_second_target_bg() {
    // OBJ (31, 0, 0) semi-transparent over BG1 (0, 10, 30); BLDCNT mode none, second target
    // BG1 only, EVA 12, EVB 4: (23, 2, 7). Elsewhere BG1 unchanged.
    let gba = render("g7_semi_obj", |a| {
        a.store16(PALETTE + 2 * 17, bgr(0, 10, 30));
        solid_bg(a, 1, 1, 1, 1);
        a.store16(OBJ_PALETTE + 2, RED);
        fill(a, OBJ_VRAM + 32, 0x1111_1111, 8);
        obj(a, 0, 100 | 1 << 10, 100, 1);
        a.store16(BLDCNT, 1 << (8 + 1));
        a.store16(BLDALPHA, 12 | 4 << 8);
        a.store16(DISPCNT, BG1_ON | OBJ_ON | OBJ_1D);
    });
    assert_eq!(px(&gba, 100, 100), rgb(bgr(23, 2, 7)));
    assert_eq!(px(&gba, 99, 100), rgb(bgr(0, 10, 30)));
}

fn brightness_scene(name: &str, mode: u16, evy: u16) -> gba_core::Gba {
    render(name, |a| {
        a.store16(PALETTE + 2, bgr(16, 16, 16));
        solid_bg(a, 0, 1, 0, 0);
        a.store16(BLDCNT, 1 | mode << 6);
        a.store16(BLDY, evy);
        a.store16(WIN0H, 8); // X1 = 0, X2 = 8
        a.store16(WIN0V, 8);
        a.store16(WININ, 0x01); // WIN0: BG0 shown, effects off
        a.store16(WINOUT, 0x21); // outside: BG0 and effects
        a.store16(DISPCNT, BG0_ON | WIN0_ON);
    })
}

#[test]
fn brighten_darken_and_a_window_without_effects() {
    // 16 + (31 - 16) * 8 / 16 = 23; 16 - 16 * 4 / 16 = 12.
    let gba = brightness_scene("g7_brighten", 2, 8);
    assert_eq!(px(&gba, 100, 100), rgb(bgr(23, 23, 23)));
    assert_eq!(
        px(&gba, 0, 0),
        rgb(bgr(16, 16, 16)),
        "WIN0 turns effects off"
    );
    let gba = brightness_scene("g7_darken", 3, 4);
    assert_eq!(px(&gba, 100, 100), rgb(bgr(12, 12, 12)));
    assert_eq!(px(&gba, 7, 7), rgb(bgr(16, 16, 16)));
}

#[test]
fn mosaic_size_4_on_a_bg_and_an_object() {
    let gba = render("g7_mosaic", |a| {
        for i in 1..10u16 {
            a.store16(PALETTE + 2 * u32::from(i), i * 2);
            a.store16(OBJ_PALETTE + 2 * u32::from(i), i << 5);
        }
        // BG0: the ramp tile everywhere, mosaic on.
        let t = a.data(&ramp_tile_4bpp());
        a.dma3_copy(t, VRAM + 32, 8, false);
        fill(a, VRAM + 0x4000, 0x0001_0001, 512);
        a.store16(BG0CNT, 8 << 8 | 1 << 6 | 1);
        // An 8x8 object with the ramp tile at (100, 40), mosaic on, priority 0.
        let t = a.data(&ramp_tile_4bpp());
        a.dma3_copy(t, OBJ_VRAM + 32, 8, false);
        obj(a, 0, 40 | 1 << 12, 100, 1);
        a.store16(MOSAIC, 3 | 3 << 4 | 3 << 8 | 3 << 12);
        a.store16(DISPCNT, BG0_ON | OBJ_ON | OBJ_1D);
    });
    let bg = |i: u16| rgb(i * 2);
    let ob = |i: u16| rgb(i << 5);
    // BG: blocks of 4x4 take their upper-left pixel; tile row 0 holds 1..8, rows 1-7 hold 9.
    assert_eq!(px(&gba, 3, 0), bg(1));
    assert_eq!(px(&gba, 4, 0), bg(5));
    assert_eq!(px(&gba, 7, 3), bg(5), "line 3 still samples line 0");
    assert_eq!(px(&gba, 0, 4), bg(9));
    assert_eq!(px(&gba, 9, 9), bg(1), "line 8 is tile row 0 again");
    // OBJ: the same blocks, screen-aligned (the object starts on a block corner).
    assert_eq!(px(&gba, 101, 40), ob(1));
    assert_eq!(px(&gba, 104, 40), ob(5));
    assert_eq!(px(&gba, 100, 43), ob(1));
    assert_eq!(px(&gba, 100, 44), ob(9));
}
