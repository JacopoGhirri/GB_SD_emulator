//! Hand-assembled mini ROMs for awkward CPU behaviours that no suite isolates (CLAUDE.md 6).
//! Each program ends in `b .`; expected values are worked out from GBATEK in the comments, not
//! taken from our own output.

mod common;

use common::asm::RomBuilder;
use common::{run_gba_until_idle, Outcome};
use gba_core::{Cartridge, CpuSnapshot, Gba, GbaConfig};

const IWRAM: u32 = 0x0300_0000;
/// Code starts after the header.
const CODE: u32 = 0x0800_00C0;

const ARM_IDLE: u32 = 0xEAFF_FFFE; // b .
const THUMB_IDLE: u16 = 0xE7FE; // b .
const MOV_R1_IWRAM: u32 = 0xE3A0_1403; // mov r1, #0x03000000

fn run(rom: Vec<u8>) -> (Gba, CpuSnapshot) {
    let mut gba = Gba::new(Cartridge::from_bytes(rom).unwrap(), GbaConfig::default());
    match run_gba_until_idle(&mut gba, 5) {
        Outcome::Idle { snapshot, .. } => (gba, snapshot),
        other => panic!("program did not reach its idle loop: {other:?}"),
    }
}

fn run_arm(code: &[u32]) -> (Gba, CpuSnapshot) {
    run(RomBuilder::new().arm(code).build())
}

#[test]
fn ldm_with_base_in_list_loads_without_writeback() {
    let (_, s) = run_arm(&[
        MOV_R1_IWRAM,
        0xE3A0_0005, // mov r0, #5
        0xE581_0000, // str r0, [r1]
        0xE3A0_0007, // mov r0, #7
        0xE581_0004, // str r0, [r1, #4]
        0xE8B1_0003, // ldmia r1!, {r0, r1}
        ARM_IDLE,
    ]);
    // ARMv4: "no writeback" when the base is in an LDM list, so r1 is the loaded 7.
    assert_eq!((s.regs[0], s.regs[1]), (5, 7));
}

#[test]
fn stm_with_base_in_list_stores_old_base_only_when_first() {
    let (gba, s) = run_arm(&[
        MOV_R1_IWRAM,
        0xE8A1_0006, // stmia r1!, {r1, r2}: r1 is first -> old base stored
        0xE3A0_2403, // mov r2, #0x03000000
        0xE282_2C01, // add r2, r2, #0x100
        0xE8A2_0005, // stmia r2!, {r0, r2}: r2 is second -> new base stored
        ARM_IDLE,
    ]);
    assert_eq!(gba.peek32(IWRAM), IWRAM);
    assert_eq!(s.regs[1], IWRAM + 8);
    assert_eq!(gba.peek32(IWRAM + 0x104), IWRAM + 0x108);
    assert_eq!(s.regs[2], IWRAM + 0x108);
}

#[test]
fn empty_register_list_moves_pc_and_0x40() {
    let (gba, s) = run_arm(&[
        MOV_R1_IWRAM,
        0xE8A1_0000, // stmia r1!, {} at CODE+4: stores R15 = CODE+4+12
        ARM_IDLE,
    ]);
    assert_eq!(gba.peek32(IWRAM), CODE + 4 + 12);
    assert_eq!(s.regs[1], IWRAM + 0x40);
}

#[test]
fn misaligned_loads_rotate_or_sign_extend() {
    let (_, s) = run_arm(&[
        MOV_R1_IWRAM,
        0xE3A0_0411, // mov r0, #0x11000000
        0xE380_0822, // orr r0, r0, #0x00220000
        0xE380_0C83, // orr r0, r0, #0x00008300
        0xE380_0044, // orr r0, r0, #0x44      -> r0 = 0x11228344
        0xE581_0000, // str r0, [r1]
        0xE591_2001, // ldr r2, [r1, #1]
        0xE1D1_30B1, // ldrh r3, [r1, #1]
        0xE1D1_40F1, // ldrsh r4, [r1, #1]
        0xE1D1_50F2, // ldrsh r5, [r1, #2]
        ARM_IDLE,
    ]);
    // LDR [addr+1]: the aligned word rotated right by 8.
    assert_eq!(s.regs[2], 0x4411_2283);
    // LDRH [odd] = LDRH [odd-1] ROR 8 (ARMv4): 0x8344 -> 0x44000083.
    assert_eq!(s.regs[3], 0x4400_0083);
    // LDRSH [odd] = LDRSB [odd]: byte 0x83 sign-extended.
    assert_eq!(s.regs[4], 0xFFFF_FF83);
    assert_eq!(s.regs[5], 0x1122);
}

#[test]
fn reading_pc_gives_plus_8_plus_12_for_register_shift_and_str() {
    let (gba, s) = run_arm(&[
        MOV_R1_IWRAM,
        0xE1A0_000F, // CODE+4:  mov r0, pc            -> CODE+4+8
        0xE3A0_7000, // CODE+8:  mov r7, #0
        0xE1A0_671F, // CODE+12: mov r6, pc, lsl r7    -> CODE+12+12
        0xE581_F000, // CODE+16: str pc, [r1]          -> CODE+16+12
        ARM_IDLE,
    ]);
    assert_eq!(s.regs[0], CODE + 4 + 8);
    assert_eq!(s.regs[6], CODE + 12 + 12);
    assert_eq!(gba.peek32(IWRAM), CODE + 16 + 12);
}

#[test]
fn bx_switches_to_thumb_and_back() {
    let rom = RomBuilder::new()
        .arm(&[
            0xE28F_0001, // CODE:   add r0, pc, #1 -> r0 = (CODE+8) | 1
            0xE12F_FF10, // CODE+4: bx r0
        ])
        .thumb(&[
            0x232A, // CODE+8: mov r3, #42
            THUMB_IDLE,
        ])
        .build();
    let (_, s) = run(rom);
    assert!(s.thumb);
    assert_eq!(s.regs[3], 42);
    assert_eq!(s.regs[15], CODE + 10);
}

#[test]
fn swi_returns_to_the_next_instruction_in_the_callers_state() {
    // SWI 0Dh (GetBiosChecksum) returns through the BIOS's `movs pc, lr` (phase G4 HLE BIOS).
    let (_, s) = run_arm(&[
        0xEF0D_0000, // swi 0x0D0000
        0xE3A0_0001, // mov r0, #1
        ARM_IDLE,
    ]);
    assert_eq!(s.regs[0], 1);
    assert_eq!(s.cpsr & 0x1F, 0x1F, "back in System mode");

    let rom = RomBuilder::new()
        .arm(&[0xE28F_0001, 0xE12F_FF10]) // enter Thumb as above
        .thumb(&[
            0xDF0D, // swi 0x0D
            0x2102, // mov r1, #2
            THUMB_IDLE,
        ])
        .build();
    let (_, s) = run(rom);
    assert!(s.thumb, "SPSR restored the T bit");
    assert_eq!(s.regs[1], 2);
}

#[test]
fn thumb_pop_pc_ignores_bit_0_and_stays_thumb() {
    let rom = RomBuilder::new()
        .arm(&[0xE28F_0001, 0xE12F_FF10]) // enter Thumb at T0 = CODE+8
        .thumb(&[
            0x4678, // T0: mov r0, pc   -> T0+4
            0x3008, // T1: add r0, #8   -> T0+12 = T6, bit 0 clear
            0xB401, // T2: push {r0}
            0xBD00, // T3: pop {pc}
            0x2201, // T4: mov r2, #1   (skipped)
            THUMB_IDLE, 0x2309, // T6: mov r3, #9
            THUMB_IDLE,
        ])
        .build();
    let (_, s) = run(rom);
    assert!(s.thumb);
    assert_eq!((s.regs[2], s.regs[3]), (0, 9));
}

#[test]
fn a_loop_that_never_idles_is_reported_as_a_hang() {
    // Must-fail control for the idle-loop harness: `b` back to a `mov` never parks.
    let rom = RomBuilder::new()
        .arm(&[
            0xE3A0_0001, // mov r0, #1
            0xEAFF_FFFD, // b CODE
        ])
        .build();
    let mut gba = Gba::new(Cartridge::from_bytes(rom).unwrap(), GbaConfig::default());
    assert!(matches!(
        run_gba_until_idle(&mut gba, 2),
        Outcome::Hang { .. }
    ));
}
