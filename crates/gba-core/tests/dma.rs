//! Hand-assembled mini ROMs for DMA (phase G4). Expected values are derived from GBATEK
//! ("GBA DMA Transfers", "GBA System Control") in the comments, not taken from our own output.

mod common;

use common::asm::RomBuilder;
use common::{run_gba_until_idle, Outcome};
use gba_core::{Cartridge, CpuSnapshot, Gba, GbaConfig};

const DMA3_IRQ_BIT: u32 = 1 << 11;
const MODE_MASK: u32 = 0x1F;
const MODE_SYSTEM: u32 = 0x1F;

fn machine(code: &[u32]) -> Gba {
    let rom = RomBuilder::new().arm(code).build();
    Gba::new(Cartridge::from_bytes(rom).unwrap(), GbaConfig::default())
}

fn run_to_idle(gba: &mut Gba) -> CpuSnapshot {
    match run_gba_until_idle(gba, 5) {
        Outcome::Idle { snapshot, .. } => snapshot,
        other => panic!("program did not reach its idle loop: {other:?}"),
    }
}

/// `ldr rd, [pc, #..]` at word index `at` loading the literal at index `lit`.
fn ldr_literal(rd: u32, at: u32, lit: u32) -> u32 {
    0xE59F_0000 | rd << 12 | ((lit - at - 2) * 4)
}

/// A 32-bit `str` to DMA3CNT_L/H starts an immediate DMA3 of 4 words from ROM to IWRAM. The
/// transfer runs before the next instruction: the step after the `str` is the DMA itself,
/// costing 2I + (8 + 1) + 3 x (6 + 1) = 32 cycles (ROM word N = 5+3, S = 3+3 at WAITCNT 0;
/// IWRAM 1), and the CPU has not moved meanwhile.
#[test]
fn immediate_dma_runs_before_the_next_instruction() {
    let mut gba = machine(&[
        0xE3A0_4301,           // 0 mov r4, #0x04000000
        0xE284_50D4,           // 1 add r5, r4, #0xD4      ; DMA3SAD
        0xE3A0_0302,           // 2 mov r0, #0x08000000
        0xE585_0000,           // 3 str r0, [r5]
        0xE3A0_1403,           // 4 mov r1, #0x03000000
        0xE585_1004,           // 5 str r1, [r5, #4]       ; DMA3DAD
        ldr_literal(0, 6, 10), // 6 ldr r0, =0x84000004
        0xE585_0008,           // 7 str r0, [r5, #8]       ; count 4, enable, 32-bit, immediate
        0xE591_200C,           // 8 ldr r2, [r1, #12]      ; the fourth copied word
        0xEAFF_FFFE,           // 9 b .
        0x8400_0004,           // 10
    ]);
    // The header's branch to 0xC0, then instructions 0-7.
    for _ in 0..9 {
        gba.step();
    }
    let pc_before = gba.cpu_snapshot().regs[15];
    assert_eq!(gba.step(), 32, "the DMA step");
    assert_eq!(gba.cpu_snapshot().regs[15], pc_before, "the CPU waited");
    let s = run_to_idle(&mut gba);
    assert_eq!(
        s.regs[2],
        gba.peek32(0x0800_000C),
        "copied before the load ran"
    );
}

/// A DMA with the IRQ bit raises IF bit 11 at the end; the BIOS IRQ handler calls the user
/// handler, which acknowledges and counts, and the program returns to System mode.
#[test]
fn dma_end_irq_goes_through_the_bios_handler() {
    let mut gba = machine(&[
        0xE3A0_4301,            // 0  mov r4, #0x04000000
        0xE244_1004,            // 1  sub r1, r4, #4         ; 0x03FFFFFC
        0xE28F_0040,            // 2  add r0, pc, #0x40      ; handler (index 20)
        0xE581_0000,            // 3  str r0, [r1]
        0xE284_2C02,            // 4  add r2, r4, #0x200
        0xE3A0_0B02,            // 5  mov r0, #0x800         ; IE = DMA3
        0xE1C2_00B0,            // 6  strh r0, [r2]
        0xE3A0_0001,            // 7  mov r0, #1
        0xE1C2_00B8,            // 8  strh r0, [r2, #8]      ; IME = 1
        0xE3A0_6000,            // 9  mov r6, #0
        0xE284_50D4,            // 10 add r5, r4, #0xD4
        0xE3A0_0402,            // 11 mov r0, #0x02000000
        0xE585_0000,            // 12 str r0, [r5]
        0xE3A0_1403,            // 13 mov r1, #0x03000000
        0xE585_1004,            // 14 str r1, [r5, #4]
        ldr_literal(0, 15, 26), // 15 ldr r0, =0xC4000010   ; 16 words, IRQ, enable, 32-bit
        0xE585_0008,            // 16 str r0, [r5, #8]
        0xE356_0000,            // 17 wait: cmp r6, #0
        0x0AFF_FFFD,            // 18 beq wait
        0xEAFF_FFFE,            // 19 b .
        0xE3A0_1B02,            // 20 handler: mov r1, #0x800
        0xE280_2C02,            // 21 add r2, r0, #0x200     ; r0 = 0x04000000 from the BIOS
        0xE1C2_10B2,            // 22 strh r1, [r2, #2]      ; acknowledge IF
        0xE286_6001,            // 23 add r6, r6, #1
        0xE12F_FF1E,            // 24 bx lr
        0x0000_0000,            // 25 (padding)
        0xC400_0010,            // 26
    ]);
    let s = run_to_idle(&mut gba);
    assert_eq!(s.regs[6], 1, "handler ran once");
    assert_eq!(s.cpsr & MODE_MASK, MODE_SYSTEM);
    assert_eq!(
        gba.peek32(0x0400_0200) >> 16 & DMA3_IRQ_BIT,
        0,
        "IF acknowledged"
    );
    assert_eq!(
        gba.peek32(0x0400_00DC) & 0x8000_0000,
        0,
        "enable bit cleared"
    );
}
