//! Objects (sprites) with hand-assembled scene ROMs whose pixels are computable by hand (phase
//! G7, task 8). OAM powers up as zeros, i.e. 128 visible 8x8 objects at (0, 0) using tile 0, so
//! these scenes keep OBJ tile 0 empty.

mod common;

use common::asm::Asm;
use common::scene::*;
use gba_core::ppu::render::rgb;

// Attribute bits used below (GBATEK "LCD OBJ - OAM Attributes").
const AFFINE: u16 = 1 << 8;
const DOUBLE: u16 = 1 << 9;
const SEMI: u16 = 1 << 10;
const OBJ_WINDOW: u16 = 2 << 10;
const MOSAIC_FLAG: u16 = 1 << 12;
const BPP8: u16 = 1 << 13;
const HFLIP: u16 = 1 << 12;
const VFLIP: u16 = 1 << 13;
const fn shape(s: u16) -> u16 {
    s << 14
}
const fn size(s: u16) -> u16 {
    s << 14
}
const fn prio(p: u16) -> u16 {
    p << 10
}
const fn pal(p: u16) -> u16 {
    p << 12
}

/// OBJ palette bank b, entry 1 = a distinct colour per bank.
fn bank_colour(b: u16) -> u16 {
    (b * 3 + 1) | (31 - b) << 10
}

fn obj_palette_banks(a: &mut Asm) {
    for b in 0..16u16 {
        a.store16(OBJ_PALETTE + 2 * (u32::from(b) * 16 + 1), bank_colour(b));
    }
}

/// Every shape and size: four objects per shape side by side at y = 10, each a solid tile
/// block in its own palette bank; checks the last pixel inside and the first outside each box.
#[test]
fn every_shape_and_size() {
    let dims = [
        [(8, 8), (16, 16), (32, 32), (64, 64)],
        [(16, 8), (32, 8), (32, 16), (64, 32)],
        [(8, 16), (8, 32), (16, 32), (32, 64)],
    ];
    let xs = [[0, 10, 30, 70], [0, 20, 56, 92], [0, 10, 20, 40]];
    for s in 0..3 {
        let gba = render(&format!("g7_shape{s}"), |a| {
            obj_palette_banks(a);
            // Tiles 1..64 solid index 1 (1D mapping: every object uses tiles 1, 2, ...).
            fill(a, OBJ_VRAM + 32, 0x1111_1111, 64 * 8);
            for (z, &x) in xs[s].iter().enumerate() {
                obj(
                    a,
                    z as u32,
                    10 | shape(s as u16),
                    x | size(z as u16),
                    1 | pal(z as u16 + 1),
                );
            }
            a.store16(DISPCNT, OBJ_ON | OBJ_1D);
        });
        for z in 0..4 {
            let (w, h) = dims[s][z];
            let x = usize::from(xs[s][z]);
            let c = rgb(bank_colour(z as u16 + 1));
            let what = format!("shape {s} size {z}");
            assert_eq!(px(&gba, x, 10), c, "{what}: top left");
            assert_eq!(px(&gba, x + w - 1, 10 + h - 1), c, "{what}: bottom right");
            assert_eq!(px(&gba, x, 10 + h), rgb(BACKDROP), "{what}: below");
            assert_eq!(px(&gba, x + w - 1, 9), rgb(BACKDROP), "{what}: above");
            if z < 3 {
                assert_eq!(px(&gba, x + w, 10), rgb(BACKDROP), "{what}: right");
            }
        }
    }
}

/// Flips (4 bpp, bank 1) and an 8 bpp object.
#[test]
fn flips_and_8bpp() {
    let gba = render("g7_flips_8bpp", |a| {
        for i in 1..10u16 {
            a.store16(OBJ_PALETTE + 2 * (16 + u32::from(i)), i * 2); // bank 1: reds
            a.store16(OBJ_PALETTE + 2 * u32::from(i), i << 5); // 8 bpp entries 1..9: greens
        }
        let t = a.data(&ramp_tile_4bpp());
        a.dma3_copy(t, OBJ_VRAM + 32, 8, false);
        // 8 bpp tile at units 2-3: index = column + 1 on every row.
        let t8: Vec<u8> = (0..64u8).map(|i| i % 8 + 1).collect();
        let t8 = a.data(&t8);
        a.dma3_copy(t8, OBJ_VRAM + 64, 16, false);
        obj(a, 0, 0, 0, 1 | pal(1));
        obj(a, 1, 0, 10 | HFLIP, 1 | pal(1));
        obj(a, 2, 0, 20 | VFLIP, 1 | pal(1));
        obj(a, 3, BPP8, 30, 2);
        a.store16(DISPCNT, OBJ_ON | OBJ_1D);
    });
    let red = |i: u16| rgb(i * 2);
    assert_eq!(px(&gba, 0, 0), red(1));
    assert_eq!(px(&gba, 7, 0), red(8));
    assert_eq!(px(&gba, 0, 1), red(9));
    assert_eq!(px(&gba, 10, 0), red(8), "h-flip");
    assert_eq!(px(&gba, 17, 0), red(1));
    assert_eq!(px(&gba, 20, 7), red(1), "v-flip: row 0 at the bottom");
    assert_eq!(px(&gba, 27, 7), red(8));
    assert_eq!(px(&gba, 20, 0), red(9));
    assert_eq!(
        px(&gba, 30, 0),
        rgb(1 << 5),
        "8 bpp uses the 256-colour OBJ palette"
    );
    assert_eq!(px(&gba, 37, 5), rgb(8 << 5));
}

/// A 16x16 object at tile 4: the second tile row is tile 6 in 1D mapping, tile 36 in 2D.
fn mapping_scene(one_d: bool) -> gba_core::Gba {
    let name = if one_d {
        "g7_mapping_1d"
    } else {
        "g7_mapping_2d"
    };
    render(name, |a| {
        for i in 1..4u16 {
            a.store16(
                OBJ_PALETTE + 2 * u32::from(i),
                [RED, GREEN, BLUE][usize::from(i - 1)],
            );
        }
        fill(a, OBJ_VRAM + 4 * 32, 0x1111_1111, 16); // tiles 4, 5
        fill(a, OBJ_VRAM + 6 * 32, 0x2222_2222, 16); // tiles 6, 7
        fill(a, OBJ_VRAM + 36 * 32, 0x3333_3333, 16); // tiles 36, 37
        obj(a, 0, 0, 50 | size(1), 4);
        a.store16(DISPCNT, OBJ_ON | if one_d { OBJ_1D } else { 0 });
    })
}

#[test]
fn one_and_two_dimensional_mapping() {
    let gba = mapping_scene(true);
    assert_eq!(px(&gba, 50, 0), rgb(RED));
    assert_eq!(px(&gba, 65, 15), rgb(GREEN), "1D: tile 7");
    let gba = mapping_scene(false);
    assert_eq!(px(&gba, 50, 0), rgb(RED));
    assert_eq!(px(&gba, 65, 15), rgb(BLUE), "2D: tile 37");
}

/// The ramp tile (row 0 = indices 1..8, other rows 9) in bank 0, under a transform.
fn affine_scene(name: &str, params: [i16; 4], attr0_extra: u16) -> gba_core::Gba {
    render(name, |a| {
        for i in 1..10u16 {
            a.store16(OBJ_PALETTE + 2 * u32::from(i), i * 3);
        }
        let t = a.data(&ramp_tile_4bpp());
        a.dma3_copy(t, OBJ_VRAM + 32, 8, false);
        affine_group(a, 0, params);
        obj(a, 0, 40 | AFFINE | attr0_extra, 100, 1);
        a.store16(DISPCNT, OBJ_ON | OBJ_1D);
    })
}

#[test]
fn affine_rotation_by_90_degrees() {
    // PA=0, PB=-1, PC=1, PD=0: texture x = 4 - (dy - 4), texture y = dx - 4 + 4 = dx. Column
    // dx = 0 shows texture row 0 read upwards; screen row 0 maps to texture x 8 (outside).
    let gba = affine_scene("g7_affine_rot90", [0, -0x100, 0x100, 0], 0);
    let c = |i: u16| rgb(i * 3);
    assert_eq!(px(&gba, 100, 40), rgb(BACKDROP), "texture x 8 is outside");
    assert_eq!(px(&gba, 100, 41), c(8));
    assert_eq!(px(&gba, 100, 47), c(2));
    assert_eq!(px(&gba, 101, 41), c(9), "texture row 1");
    assert_eq!(px(&gba, 108, 41), rgb(BACKDROP), "box is 8 wide");
}

#[test]
fn affine_scale_by_two_in_a_double_size_box() {
    // PA=PD=0.5 in a 16x16 box: texture (x, y) = (dx / 2, dy / 2).
    let gba = affine_scene("g7_affine_zoom2", [0x80, 0, 0, 0x80], DOUBLE);
    let c = |i: u16| rgb(i * 3);
    assert_eq!(px(&gba, 100, 40), c(1));
    assert_eq!(px(&gba, 101, 41), c(1));
    assert_eq!(px(&gba, 115, 40), c(8));
    assert_eq!(px(&gba, 114, 41), c(8));
    assert_eq!(px(&gba, 100, 42), c(9));
    assert_eq!(px(&gba, 115, 55), c(9));
    assert_eq!(px(&gba, 116, 40), rgb(BACKDROP));
    // Without double size the same transform shows the middle of the texture in an 8x8 box.
    let gba = affine_scene("g7_affine_zoom2_clipped", [0x80, 0, 0, 0x80], 0);
    assert_eq!(px(&gba, 100, 40), c(9), "texture (2, 2)");
    assert_eq!(px(&gba, 108, 40), rgb(BACKDROP));
}

/// Two solid objects overlapping at equal priority, and an object against BG0 (solid 8x8 at
/// the origin, priority 1).
fn priority_scene(obj_priority: u16) -> gba_core::Gba {
    render(&format!("g7_priority_obj{obj_priority}"), |a| {
        a.store16(OBJ_PALETTE + 2, RED);
        a.store16(OBJ_PALETTE + 2 * 17, GREEN);
        a.store16(PALETTE + 2, BLUE);
        fill(a, OBJ_VRAM + 32, 0x1111_1111, 8);
        fill(a, VRAM + 32, 0x1111_1111, 8);
        a.store16(VRAM + 0x4000, 1); // BG0 map (0,0) = tile 1, screen base 8
        a.store16(BG0CNT, 8 << 8 | 1);
        // Object 0 red at x 100, object 1 green at x 104, same priority: object 0 in front.
        obj(a, 0, 0, 100, 1 | prio(1));
        obj(a, 1, 0, 104, 1 | prio(1) | pal(1));
        // Object 2 green over BG0.
        obj(a, 2, 0, 0, 1 | prio(obj_priority) | pal(1));
        a.store16(DISPCNT, BG0_ON | OBJ_ON | OBJ_1D);
    })
}

#[test]
fn object_priorities() {
    let gba = priority_scene(1);
    assert_eq!(px(&gba, 105, 0), rgb(RED), "lower OAM index wins a tie");
    assert_eq!(px(&gba, 109, 0), rgb(GREEN));
    assert_eq!(
        px(&gba, 3, 3),
        rgb(GREEN),
        "OBJ in front of a BG of equal priority"
    );
    let gba = priority_scene(2);
    assert_eq!(
        px(&gba, 3, 3),
        rgb(BLUE),
        "BG priority 1 in front of OBJ priority 2"
    );
}

#[test]
fn bitmap_modes_show_only_obj_tiles_from_512() {
    let gba = render("g7_bitmap_obj_tiles", |a| {
        a.store16(OBJ_PALETTE + 2, RED);
        fill(a, OBJ_VRAM + 511 * 32, 0x1111_1111, 16); // tiles 511 and 512
        obj(a, 0, 0, 0, 511);
        obj(a, 1, 0, 10, 512);
        a.store16(DISPCNT, 3 | OBJ_ON | OBJ_1D); // mode 3, BG2 off
    });
    assert_eq!(
        px(&gba, 0, 0),
        rgb(BACKDROP),
        "tile 511 is BG memory in mode 3"
    );
    assert_eq!(px(&gba, 10, 0), rgb(RED));
}

#[test]
fn semi_transparent_object_blends_and_obj_window_object_is_invisible() {
    let gba = render("g7_semi_and_objwin_objects", |a| {
        a.store16(OBJ_PALETTE + 2, RED);
        fill(a, OBJ_VRAM + 32, 0x1111_1111, 8);
        a.store16(BLDCNT, 1 << (8 + 5)); // second target: backdrop; mode none
        a.store16(BLDALPHA, 8 | 8 << 8);
        obj(a, 0, SEMI, 0, 1);
        obj(a, 1, OBJ_WINDOW, 20, 1);
        obj(a, 2, MOSAIC_FLAG, 40, 1); // mosaic flag with MOSAIC = 0: no change
        a.store16(DISPCNT, OBJ_ON | OBJ_1D);
    });
    // Red (31,0,0) half and grey (16,16,16) half: (23, 8, 8).
    assert_eq!(px(&gba, 0, 0), rgb(23 | 8 << 5 | 8 << 10));
    assert_eq!(
        px(&gba, 20, 0),
        rgb(BACKDROP),
        "OBJ-window objects are not drawn"
    );
    assert_eq!(px(&gba, 47, 7), rgb(RED));
}
