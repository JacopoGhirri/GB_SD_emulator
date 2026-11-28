//! Hand-assembled display scenes (phases G6 and G7): a ROM sets up a picture and parks in `b .`;
//! the test runs two more whole frames and asserts specific pixels.
//!
//! With the environment variable `GBA_SCENE_ROM_DIR` set, every scene ROM is also written there
//! as `<name>.gba`, so screenshots for the owner's review can be made with `gba-cli run`.

use super::asm::{Asm, RomBuilder};
use super::{run_gba_until_idle, Outcome};
use gba_core::{Cartridge, Gba, GbaConfig, SCREEN_WIDTH};

pub const DISPCNT: u32 = 0x0400_0000;
pub const BG0CNT: u32 = 0x0400_0008;
pub const BG1CNT: u32 = 0x0400_000A;
pub const BG2CNT: u32 = 0x0400_000C;
pub const WIN0H: u32 = 0x0400_0040;
pub const WIN0V: u32 = 0x0400_0044;
pub const WININ: u32 = 0x0400_0048;
pub const WINOUT: u32 = 0x0400_004A;
pub const MOSAIC: u32 = 0x0400_004C;
pub const BLDCNT: u32 = 0x0400_0050;
pub const BLDALPHA: u32 = 0x0400_0052;
pub const BLDY: u32 = 0x0400_0054;
pub const PALETTE: u32 = 0x0500_0000;
pub const OBJ_PALETTE: u32 = 0x0500_0200;
pub const VRAM: u32 = 0x0600_0000;
pub const OBJ_VRAM: u32 = 0x0601_0000;
pub const OAM: u32 = 0x0700_0000;

// DISPCNT bits.
pub const OBJ_1D: u16 = 1 << 6;
pub const BG0_ON: u16 = 1 << 8;
pub const BG1_ON: u16 = 1 << 9;
pub const BG2_ON: u16 = 1 << 10;
pub const OBJ_ON: u16 = 1 << 12;
pub const WIN0_ON: u16 = 1 << 13;
pub const OBJ_WIN_ON: u16 = 1 << 15;

pub const RED: u16 = 0x001F;
pub const GREEN: u16 = 0x03E0;
pub const BLUE: u16 = 0x7C00;
pub const BACKDROP: u16 = 0x4210; // mid grey

/// Assemble `scene` (after setting the backdrop), run it to its idle loop, then two frames.
pub fn render(name: &str, scene: impl FnOnce(&mut Asm)) -> Gba {
    let mut asm = Asm::new();
    asm.store16(PALETTE, BACKDROP);
    scene(&mut asm);
    asm.idle();
    let rom = RomBuilder::new().program(asm).build();
    if let Some(dir) = std::env::var_os("GBA_SCENE_ROM_DIR") {
        let path = std::path::Path::new(&dir).join(format!("{name}.gba"));
        std::fs::write(&path, &rom).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    }
    let mut gba = Gba::new(Cartridge::from_bytes(rom).unwrap(), GbaConfig::default());
    match run_gba_until_idle(&mut gba, 10) {
        Outcome::Idle { .. } => {}
        Outcome::Hang { snapshot, .. } => panic!("scene did not finish: {}", snapshot.trace_line()),
    }
    gba.run_frame();
    gba.run_frame();
    gba
}

pub fn px(gba: &Gba, x: usize, y: usize) -> u32 {
    gba.framebuffer()[y * SCREEN_WIDTH + x]
}

pub fn words(bytes: &[u8]) -> u32 {
    assert_eq!(bytes.len() % 4, 0);
    (bytes.len() / 4) as u32
}

/// Fill `count` words at `dst` with `word` (DMA3 with a fixed source).
pub fn fill(a: &mut Asm, dst: u32, word: u32, count: u32) {
    let w = a.data(&word.to_le_bytes());
    a.dma3_copy(w, dst, count, true);
}

/// Write the three attribute halfwords of OAM entry `index`.
pub fn obj(a: &mut Asm, index: u32, attr0: u16, attr1: u16, attr2: u16) {
    let base = OAM + index * 8;
    a.store16(base, attr0);
    a.store16(base + 2, attr1);
    a.store16(base + 4, attr2);
}

/// Write PA, PB, PC, PD of rotation/scaling group `group` (the fourth halfwords of entries
/// 4g..4g+3).
pub fn affine_group(a: &mut Asm, group: u32, params: [i16; 4]) {
    for (i, p) in params.iter().enumerate() {
        a.store16(OAM + group * 32 + 6 + 8 * i as u32, *p as u16);
    }
}

/// A 4 bpp tile whose row 0 has colour indices 1..8 from left to right and whose other rows
/// are all index 9.
pub fn ramp_tile_4bpp() -> Vec<u8> {
    let mut t = vec![0x21, 0x43, 0x65, 0x87];
    t.extend(std::iter::repeat_n(0x99, 28));
    t
}
