use super::render::{rgb, TRANSPARENT};
use super::*;

const IRQ_VBLANK: u16 = 1 << 0;
const IRQ_HBLANK: u16 = 1 << 1;
const IRQ_VCOUNT: u16 = 1 << 2;

struct Rig {
    ppu: Ppu,
    irq: Interrupts,
    dma: Dma,
}

impl Rig {
    fn new() -> Rig {
        Rig {
            ppu: Ppu::new(),
            irq: Interrupts::new(),
            dma: Dma::new(),
        }
    }

    fn run_to(&mut self, now: u64) {
        self.ppu.run_until(now, &mut self.irq, &mut self.dma);
    }

    fn write(&mut self, off: u32, value: u16, now: u64) {
        self.ppu.write_reg(off, value, now, &mut self.irq);
    }

    fn dispstat(&self) -> u16 {
        self.ppu.read_reg(REG_DISPSTAT)
    }
}

/// Every cycle of one frame: VCOUNT, the three flags and the IRQ requests follow GBATEK.
#[test]
fn dispstat_and_vcount_over_a_frame() {
    let mut r = Rig::new();
    r.write(REG_DISPSTAT, 0x0038 | 100 << 8, 0); // all three IRQs, LYC = 100
    let mut vblank_irqs = 0;
    let mut hblank_irqs = 0;
    let mut vcount_irqs = 0;
    for now in 0..CYCLES_PER_FRAME {
        r.run_to(now);
        let line = (now / CYCLES_PER_LINE) as u16;
        let dot = now % CYCLES_PER_LINE;
        let stat = r.dispstat();
        assert_eq!(r.ppu.read_reg(REG_VCOUNT), line, "cycle {now}");
        assert_eq!(
            stat & DISPSTAT_VBLANK != 0,
            (160..227).contains(&line),
            "VBlank flag at line {line}"
        );
        assert_eq!(
            stat & DISPSTAT_HBLANK != 0,
            dot >= HBLANK_START_CYCLE,
            "HBlank flag at cycle {now}"
        );
        assert_eq!(stat & DISPSTAT_VCOUNT_MATCH != 0, line == 100);
        for (bit, count) in [
            (IRQ_VBLANK, &mut vblank_irqs),
            (IRQ_HBLANK, &mut hblank_irqs),
            (IRQ_VCOUNT, &mut vcount_irqs),
        ] {
            if r.irq.if_ & bit != 0 {
                *count += 1;
                r.irq.acknowledge(bit);
            }
        }
    }
    assert_eq!((vblank_irqs, hblank_irqs, vcount_irqs), (1, 228, 1));
    r.run_to(CYCLES_PER_FRAME);
    assert_eq!(r.ppu.read_reg(REG_VCOUNT), 0, "next frame");
    assert_eq!(r.ppu.frames(), 1);
}

#[test]
fn irqs_need_their_dispstat_enable() {
    let mut r = Rig::new();
    r.run_to(CYCLES_PER_FRAME);
    assert_eq!(r.irq.if_, 0);
}

#[test]
fn lyc_writes_reevaluate_the_match() {
    let mut r = Rig::new();
    r.run_to(5 * CYCLES_PER_LINE + 10); // line 5
                                        // LYC = 5 while on line 5: the flag rises and, with the enable, the IRQ fires now.
    r.write(REG_DISPSTAT, 0x0020 | 5 << 8, 5 * CYCLES_PER_LINE + 10);
    assert_ne!(r.dispstat() & DISPSTAT_VCOUNT_MATCH, 0);
    assert_eq!(r.irq.if_, IRQ_VCOUNT);
    r.irq.acknowledge(IRQ_VCOUNT);
    // Rewriting the same LYC is not a new match.
    r.write(REG_DISPSTAT, 0x0020 | 5 << 8, 5 * CYCLES_PER_LINE + 20);
    assert_eq!(r.irq.if_, 0);
    // Moving LYC away clears the flag; the next line does not match either.
    r.write(REG_DISPSTAT, 0x0020 | 7 << 8, 5 * CYCLES_PER_LINE + 30);
    assert_eq!(r.dispstat() & DISPSTAT_VCOUNT_MATCH, 0);
    r.run_to(6 * CYCLES_PER_LINE);
    assert_eq!(r.irq.if_, 0);
    r.run_to(7 * CYCLES_PER_LINE);
    assert_eq!(r.irq.if_, IRQ_VCOUNT, "line 7 matches the new LYC");
}

#[test]
fn hblank_dma_only_on_visible_lines_and_vblank_dma_once() {
    use crate::dma::{CNT_ENABLE, CNT_REPEAT};
    let mut r = Rig::new();
    // DMA0 armed for HBlank with repeat; count how often it becomes active.
    let hblank = 2 << 12;
    r.dma.write_control(
        0,
        0,
        CNT_ENABLE | CNT_REPEAT | hblank,
        0x0200_0000,
        0x0300_0000,
        1,
    );
    let mut starts = Vec::new();
    for line in 0..LINES_PER_FRAME as u64 {
        r.run_to(line * CYCLES_PER_LINE + CYCLES_PER_LINE - 1);
        if r.dma.active() {
            starts.push(line);
            // Re-arm as the end of a repeat transfer would.
            r.dma.channels[0].state = crate::dma::State::Armed;
        }
    }
    assert_eq!(starts, (0..160).collect::<Vec<_>>());
}

#[test]
fn affine_reference_latches_at_vblank_and_steps_per_line() {
    let mut r = Rig::new();
    // BG2X = 0x0FFFFF00 (-1.0 in 20.8, sign bit 27) and BG2Y = 0x200; PB = 3, PD = 5.
    r.write(REG_BG2X, 0xFF00, 0);
    r.write(REG_BG2X + 2, 0x0FFF, 0);
    r.write(REG_BG2X + 4, 0x0200, 0);
    assert_eq!(r.ppu.affine_x[0], -0x100, "a write reloads at once");
    assert_eq!(r.ppu.affine_y[0], 0x200);
    r.write(io::BG2PB.addr, 3, 0);
    r.write(io::BG2PD.addr, 5, 0);
    r.run_to(10 * CYCLES_PER_LINE);
    assert_eq!(
        r.ppu.affine_x[0],
        -0x100 + 10 * 3,
        "+PB after each drawn line"
    );
    assert_eq!(r.ppu.affine_y[0], 0x200 + 10 * 5);
    r.run_to(CYCLES_PER_FRAME - 1);
    assert_eq!(
        r.ppu.affine_x[0], -0x100,
        "reloaded at VBlank, not stepped in VBlank"
    );
    assert_eq!(r.ppu.affine_y[0], 0x200);
}

#[test]
fn sign_extension_and_colour_conversion() {
    assert_eq!(sign_extend_28(0x0800_0000), -0x0800_0000);
    assert_eq!(sign_extend_28(0x07FF_FFFF), 0x07FF_FFFF);
    assert_eq!(sign_extend_28(0xF000_0001), 1, "bits 28-31 ignored");
    assert_eq!(rgb(0x7FFF), 0x00FF_FFFF);
    assert_eq!(rgb(0x001F), 0x00FF_0000);
    assert_eq!(rgb(0x03E0), 0x0000_FF00);
    assert_eq!(rgb(0x7C00), 0x0000_00FF);
    // Bit replication: 1 -> 8 | 0 = 0x08; 16 -> 0x80 | 0x04 = 0x84.
    assert_eq!(rgb(0x0001), 0x0008_0000);
    assert_eq!(rgb(0x0010), 0x0084_0000);
}

fn poke16(mem: &mut [u8], addr: usize, v: u16) {
    mem[addr..addr + 2].copy_from_slice(&v.to_le_bytes());
}

#[test]
fn text_bg_512_wide_map_uses_the_second_screen_block() {
    let mut p = Ppu::new();
    // BG0: char base 0, screen base 1 (0x800), 512x256, 4 bpp.
    p.set_reg(io::BG0CNT.addr, 1 << 8 | 1 << 14);
    // Tile 1 is solid colour 1, tile 2 solid colour 2.
    for i in 0..32 {
        p.vram[32 + i] = 0x11;
        p.vram[64 + i] = 0x22;
    }
    poke16(&mut p.palette, 2, 0x001F);
    poke16(&mut p.palette, 4, 0x03E0);
    poke16(&mut p.vram, 0x800, 1); // SC0 tile (0,0)
    poke16(&mut p.vram, 0x1000, 2); // SC1 tile (0,0) = map pixel (256, 0)
    assert_eq!(p.text_pixel(0, 0, 0), 0x001F);
    assert_eq!(p.text_pixel(0, 256, 0), 0x03E0);
    assert_eq!(p.text_pixel(0, 512, 0), 0x001F, "wraps at 512");
    assert_eq!(p.text_pixel(0, 8, 0), TRANSPARENT, "colour 0");
}

/// The per-tile line renderer (phase G12) against the per-pixel reference, over pseudo-random
/// VRAM and palette, every map size and colour depth, flips, and scroll values that split tiles.
#[test]
fn text_line_matches_text_pixel() {
    let mut p = Ppu::new();
    let mut seed = 0x1234_5678u32;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for b in p.vram.iter_mut() {
        *b = next() as u8;
    }
    for b in p.palette.iter_mut() {
        *b = next() as u8;
    }
    for size in 0..4u16 {
        for bpp8 in [0u16, 1] {
            for char_base in [0u16, 3] {
                let cnt = size << 14 | bpp8 << 7 | char_base << 2 | 9 << 8;
                p.set_reg(io::BG0CNT.addr, cnt);
                for (hofs, y) in [(0, 0), (3, 17), (255, 100), (509, 300), (77, 511)] {
                    let mut line = [0u16; SCREEN_WIDTH];
                    p.text_line(0, hofs, y, &mut line);
                    for (x, &got) in line.iter().enumerate() {
                        let want = p.text_pixel(0, x + hofs, y);
                        assert_eq!(got, want, "cnt {cnt:04X} hofs {hofs} y {y} x {x}");
                    }
                }
            }
        }
    }
}

#[test]
fn forced_blank_draws_white_and_backdrop_fills_the_rest() {
    let mut p = Ppu::new();
    poke16(&mut p.palette, 0, 0x001F);
    p.set_reg(REG_DISPCNT, 0); // mode 0, no BG enabled
    p.render_line(0);
    assert!(p.back[..SCREEN_WIDTH].iter().all(|&c| c == 0x00FF_0000));
    p.set_reg(REG_DISPCNT, 0x80);
    p.render_line(1);
    assert!(p.back[SCREEN_WIDTH..2 * SCREEN_WIDTH]
        .iter()
        .all(|&c| c == 0x00FF_FFFF));
}

#[test]
fn state_round_trip_mid_frame() {
    let mut r = Rig::new();
    r.write(REG_DISPCNT, 3 | 1 << 10, 0);
    poke16(&mut r.ppu.vram, 0, 0x1234);
    r.write(REG_BG2X, 0x0300, 0);
    r.write(REG_DISPSTAT, 0x0010 | 3 << 8, 0);
    r.run_to(CYCLES_PER_FRAME + 70 * CYCLES_PER_LINE + 1100);
    let mut w = StateWriter::new();
    r.ppu.save_state(&mut w);
    let bytes = w.into_bytes();
    let mut back = Ppu::new();
    back.load_state(&mut StateReader::new(&bytes)).unwrap();
    for off in (0..LCD_REGS_END).step_by(2) {
        assert_eq!(back.read_reg(off), r.ppu.read_reg(off), "{off:#x}");
    }
    assert_eq!(back.next_event(), r.ppu.next_event());
    assert_eq!(back.affine_x, r.ppu.affine_x);
    assert_eq!(back.mosaic_reference, r.ppu.mosaic_reference);
    assert_eq!(back.framebuffer(), r.ppu.framebuffer());
    assert_eq!(back.back, r.ppu.back);
    assert_eq!(back.vram, r.ppu.vram);
    assert_eq!(back.frames(), r.ppu.frames());
    // Both continue identically.
    let mut irq = Interrupts::new();
    let mut dma = Dma::new();
    back.run_until(3 * CYCLES_PER_FRAME, &mut irq, &mut dma);
    r.run_to(3 * CYCLES_PER_FRAME);
    assert_eq!(back.framebuffer(), r.ppu.framebuffer());
    assert_eq!(back.read_reg(REG_DISPSTAT), r.ppu.read_reg(REG_DISPSTAT));
    assert!(back
        .load_state(&mut StateReader::new(&bytes[..100]))
        .is_err());
}
