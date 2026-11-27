//! Display timing seen by a program (phase G6, task 8): VBlank, HBlank and VCount interrupts
//! through the BIOS IRQ handler, an LYC change in the middle of a frame, HBlank DMA on visible
//! lines only, and the frame length.

mod common;

use common::asm::{Asm, RomBuilder, CODE_START};
use gba_core::{Cartridge, Gba, GbaConfig, CYCLES_PER_FRAME};

/// `b` from instruction index `from` to `to`.
fn branch(from: usize, to: usize) -> u32 {
    0xEA00_0000 | ((to as i32 - from as i32 - 2) as u32 & 0x00FF_FFFF)
}

/// The user IRQ handler, placed at index 1 (index 0 branches over it). It acknowledges IF and
/// counts VBlank in r10, HBlank in r11, VCount in r9, and stores VCOUNT at the last VCount IRQ
/// in r8. r8-r11 are not banked in IRQ mode, so the main program sees them.
const HANDLER: [u32; 13] = [
    0xE3A0_0301, // mov r0, #0x04000000
    0xE1D0_20B6, // ldrh r2, [r0, #6]   ; VCOUNT, while r0 = 0x04000000
    0xE280_0C02, // add r0, r0, #0x200
    0xE1D0_10B2, // ldrh r1, [r0, #2]   ; IF
    0xE1C0_10B2, // strh r1, [r0, #2]   ; acknowledge
    0xE311_0001, // tst r1, #1
    0x128A_A001, // addne r10, r10, #1
    0xE311_0002, // tst r1, #2
    0x128B_B001, // addne r11, r11, #1
    0xE311_0004, // tst r1, #4
    0x1289_9001, // addne r9, r9, #1
    0x11A0_8002, // movne r8, r2         ; VCOUNT read at entry
    0xE12F_FF1E, // bx lr
];

/// Index 0 jumps over the handler, which sits at index 1.
fn program() -> Asm {
    let mut a = Asm::new();
    a.raw(branch(0, 1 + HANDLER.len()));
    for w in HANDLER {
        a.raw(w);
    }
    // Install the handler at [0x03007FFC] (the BIOS IRQ vector of GBATEK).
    a.store32(0x0300_7FFC, CODE_START + 4);
    a
}

fn boot(asm: Asm) -> Gba {
    let rom = RomBuilder::new().program(asm).build();
    Gba::new(Cartridge::from_bytes(rom).unwrap(), GbaConfig::default())
}

fn run_to_idle(gba: &mut Gba) {
    for _ in 0..2_000_000 {
        if gba.cpu_snapshot().in_idle_loop() {
            return;
        }
        gba.step();
    }
    panic!("no idle loop: {}", gba.cpu_snapshot().trace_line());
}

/// (VCount IRQs, VBlank IRQs, HBlank IRQs, VCOUNT at the last VCount IRQ).
fn counters(gba: &Gba) -> (u32, u32, u32, u32) {
    let r = gba.cpu_snapshot().regs;
    (r[9], r[10], r[11], r[8])
}

#[test]
fn lcd_interrupts_and_a_mid_frame_lyc_change() {
    let mut a = program();
    // DISPSTAT: VBlank, HBlank and VCount IRQ enables, LYC = 20.
    a.store16(0x0400_0004, 0x0038 | 20 << 8);
    a.store16(0x0400_0200, 0x0007); // IE = VBlank | HBlank | VCount
    a.store16(0x0400_0208, 1); // IME
                               // Wait for line 50: ldrh r1, [r4, #6]; cmp r1, #50; bne wait.
    a.raw(0xE3A0_4301); // mov r4, #0x04000000
    let wait = a.here();
    a.raw(0xE1D4_10B6); // ldrh r1, [r4, #6]
    a.raw(0xE351_0032); // cmp r1, #50
    let from = a.here();
    a.raw(0x1A00_0000 | ((wait as i32 - from as i32 - 2) as u32 & 0x00FF_FFFF)); // bne wait
                                                                                 // Now on line 50: move LYC to 100.
    a.store16(0x0400_0004, 0x0038 | 100 << 8);
    a.idle();
    let mut gba = boot(a);
    run_to_idle(&mut gba);
    let (vc, _, _, at) = counters(&gba);
    assert_eq!((vc, at), (1, 20), "VCount IRQ at line 20");

    gba.run_frame(); // to the start of VBlank (line 160)
    let (vc, _, _, at) = counters(&gba);
    assert_eq!((vc, at), (2, 100), "the new LYC matched in the same frame");

    // A whole frame from one VBlank start to the next: 1 VBlank, 228 HBlank (VBlank lines
    // included, see ppu/mod.rs), 1 VCount.
    let before = counters(&gba);
    gba.run_frame();
    let after = counters(&gba);
    assert_eq!(after.0 - before.0, 1, "VCount");
    assert_eq!(after.1 - before.1, 1, "VBlank");
    assert_eq!(after.2 - before.2, 228, "HBlank");
}

#[test]
fn hblank_dma_runs_on_the_160_visible_lines_only() {
    let mut a = program();
    a.store16(0x0300_0000, 0xABCD);
    // DMA0: IWRAM (fixed) -> EWRAM (incrementing), 1 halfword, HBlank, repeat.
    a.store32(0x0400_00B0, 0x0300_0000);
    a.store32(0x0400_00B4, 0x0200_0000);
    a.store32(0x0400_00B8, 0xA300 << 16 | 1);
    a.idle();
    let mut gba = boot(a);
    run_to_idle(&mut gba);
    let written = |gba: &Gba| {
        (0..400u32)
            .filter(|i| gba.peek32(0x0200_0000 + i * 2) as u16 == 0xABCD)
            .count()
    };
    gba.run_frame();
    let first = written(&gba);
    gba.run_frame();
    assert_eq!(written(&gba) - first, 160);
}

#[test]
fn frames_are_280896_cycles_apart() {
    let mut a = Asm::new();
    a.idle();
    let mut gba = boot(a);
    gba.run_frame();
    // run_frame returns after the instruction during which VBlank starts, so each return
    // overshoots the boundary by less than one instruction: two returns differ from a frame by
    // less than the cost of `b .` (measured here), and the error never accumulates.
    let insn = u64::from(gba.step());
    assert_eq!(u64::from(gba.step()), insn, "a steady loop");
    const _: () = assert!(CYCLES_PER_FRAME == 280_896);
    let tolerance = insn - 1;
    gba.run_frame();
    let start = gba.cycles();
    let mut last = start;
    for _ in 0..10 {
        gba.run_frame();
        assert!(
            gba.cycles().abs_diff(last + CYCLES_PER_FRAME) <= tolerance,
            "frame took {} cycles",
            gba.cycles() - last
        );
        last = gba.cycles();
    }
    assert!(gba.cycles().abs_diff(start + 10 * CYCLES_PER_FRAME) <= tolerance);
    assert_eq!(gba.frames(), 12);
}
