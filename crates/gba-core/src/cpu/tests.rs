//! Instruction timing: the cycle counts that *emerge* from bus accesses and idle cycles, checked
//! against GBATEK's "ARM CPU Instruction Cycle Times" table. This test is the only place a cycle
//! table is allowed (phase G2 rule).
//!
//! Code runs from IWRAM, where N and S cycles both cost 1, so each count reads straight off the
//! table (S = N = I = 1). One test runs from the cartridge ROM to pin down the S/N choice.

use super::*;
use crate::bios;
use crate::bus::Bus;
use crate::cartridge::Cartridge;

const IWRAM: u32 = 0x0300_0000;
const DATA: u32 = 0x0300_1000;

struct Rig {
    cpu: Cpu,
    bus: Bus,
}

impl Rig {
    fn new(rom: Vec<u8>) -> Rig {
        let bus = Bus::new(Cartridge::from_bytes(rom).unwrap(), bios::hle_image());
        let mut cpu = Cpu::new();
        bios::post_boot_state(&mut cpu);
        Rig { cpu, bus }
    }

    /// ARM code at the start of IWRAM.
    fn arm(code: &[u32]) -> Rig {
        let mut rig = Rig::new(vec![0; 0x200]);
        for (i, w) in code.iter().enumerate() {
            for (j, b) in w.to_le_bytes().into_iter().enumerate() {
                rig.bus.poke8(IWRAM + (i * 4 + j) as u32, b);
            }
        }
        rig.cpu.jump(&mut rig.bus, IWRAM);
        rig
    }

    /// Thumb code at the start of IWRAM.
    fn thumb(code: &[u16]) -> Rig {
        let mut rig = Rig::new(vec![0; 0x200]);
        for (i, h) in code.iter().enumerate() {
            for (j, b) in h.to_le_bytes().into_iter().enumerate() {
                rig.bus.poke8(IWRAM + (i * 2 + j) as u32, b);
            }
        }
        let cpsr = rig.cpu.regs.cpsr();
        rig.cpu.regs.set_cpsr(cpsr | FLAG_T);
        rig.cpu.jump(&mut rig.bus, IWRAM);
        rig
    }

    /// Cycles taken by the next instruction.
    fn step(&mut self) -> u64 {
        let before = self.bus.cycles();
        self.cpu.step(&mut self.bus);
        self.bus.cycles() - before
    }
}

// Hand-assembled ARM opcodes used below (each verified against the GBATEK encoding tables).
const MOV_R0_R0: u32 = 0xE1A0_0000; // mov r0, r0
const MOV_R0_R1_LSL_R2: u32 = 0xE1A0_0211; // mov r0, r1, lsl r2
const MOV_PC_R1: u32 = 0xE1A0_F001; // mov pc, r1
const LDR_R0_R1: u32 = 0xE591_0000; // ldr r0, [r1]
const LDR_PC_R1: u32 = 0xE591_F000; // ldr pc, [r1]
const STR_R0_R1: u32 = 0xE581_0000; // str r0, [r1]
const LDMIA_R1_R2_R4: u32 = 0xE891_001C; // ldmia r1, {r2-r4}
const STMIA_R1_R2_R4: u32 = 0xE881_001C; // stmia r1, {r2-r4}
const MUL_R0_R1_R2: u32 = 0xE000_0291; // mul r0, r1, r2
const MLA_R0_R1_R2_R3: u32 = 0xE020_3291; // mla r0, r1, r2, r3
const UMULL_R0_R3_R1_R2: u32 = 0xE083_0291; // umull r0, r3, r1, r2
const SMLAL_R0_R3_R1_R2: u32 = 0xE0E3_0291; // smlal r0, r3, r1, r2
const SWP_R0_R2_R1: u32 = 0xE101_0092; // swp r0, r2, [r1]
const B_NEXT: u32 = 0xEAFF_FFFF; // b $+4 (the following instruction)
const SWI_0: u32 = 0xEF00_0000; // swi 0
const UNDEFINED: u32 = 0xE600_0010; // cond=AL, 011 ... bit 4 set
const MOVEQ_R0_R0: u32 = 0x01A0_0000; // moveq r0, r0

#[test]
fn data_processing_is_1s_plus_1i_for_register_shifts_plus_1s1n_for_pc() {
    let mut rig = Rig::arm(&[MOV_R0_R0, MOV_R0_R1_LSL_R2, MOV_PC_R1]);
    rig.cpu.regs.r[1] = IWRAM + 0x100;
    assert_eq!(rig.step(), 1, "1S");
    assert_eq!(rig.step(), 2, "1S+1I");
    assert_eq!(rig.step(), 3, "2S+1N");
}

#[test]
fn ldr_str_costs() {
    let mut rig = Rig::arm(&[LDR_R0_R1, STR_R0_R1, LDR_PC_R1]);
    rig.cpu.regs.r[1] = DATA;
    rig.bus.write32(DATA, IWRAM + 0x100, Access::N);
    assert_eq!(rig.step(), 3, "LDR 1S+1N+1I");
    assert_eq!(rig.step(), 2, "STR 2N");
    assert_eq!(rig.step(), 5, "LDR PC 2S+2N+1I");
}

#[test]
fn ldm_stm_costs() {
    let mut rig = Rig::arm(&[LDMIA_R1_R2_R4, STMIA_R1_R2_R4]);
    rig.cpu.regs.r[1] = DATA;
    assert_eq!(rig.step(), 5, "LDM n=3: nS+1N+1I");
    assert_eq!(rig.step(), 4, "STM n=3: (n-1)S+2N");
}

#[test]
fn multiply_costs_depend_on_the_multiplier() {
    for (rs, m) in [
        (0x12u32, 1u64),
        (0x1234, 2),
        (0x12_3456, 3),
        (0x1234_5678, 4),
    ] {
        let mut rig = Rig::arm(&[
            MUL_R0_R1_R2,
            MLA_R0_R1_R2_R3,
            UMULL_R0_R3_R1_R2,
            SMLAL_R0_R3_R1_R2,
        ]);
        rig.cpu.regs.r[1] = 0xFFFF_FFFF; // the multiplicand must not matter
        rig.cpu.regs.r[2] = rs;
        assert_eq!(rig.step(), 1 + m, "MUL 1S+mI, Rs={rs:#x}");
        assert_eq!(rig.step(), 1 + m + 1, "MLA 1S+(m+1)I");
        assert_eq!(rig.step(), 1 + m + 1, "MULL 1S+(m+1)I");
        assert_eq!(rig.step(), 1 + m + 2, "MLAL 1S+(m+2)I");
    }
}

#[test]
fn swap_branch_swi_undefined_and_false_condition() {
    let mut rig = Rig::arm(&[SWP_R0_R2_R1, B_NEXT, MOVEQ_R0_R0, SWI_0]);
    // The exception itself, as with a real BIOS image (the HLE path is tested in `bios`).
    rig.bus.set_hle_bios(false);
    rig.cpu.regs.r[1] = DATA;
    assert_eq!(rig.step(), 4, "SWP 1S+2N+1I");
    assert_eq!(rig.step(), 3, "B 2S+1N");
    assert!(!rig.cpu.regs.flag(FLAG_Z));
    assert_eq!(rig.step(), 1, "condition false: 1S");
    assert_eq!(rig.step(), 3, "SWI 2S+1N");
    assert_eq!(rig.cpu.executing_address(), VECTOR_SWI);

    let mut rig = Rig::arm(&[UNDEFINED]);
    assert_eq!(rig.step(), 4, "undefined 2S+1I+1N");
    assert_eq!(rig.cpu.executing_address(), VECTOR_UNDEFINED);
    assert_eq!(rig.cpu.regs.mode(), MODE_UNDEFINED);
}

#[test]
fn thumb_costs() {
    // bl $+4 (two halves: F000 F800), lsl r0, r1 (4088), ldr r0, [r1] (6808), push {r0-r2}
    // (B407), pop {r0-r2} (BC07), mul r0, r1 (4348), b $+2.. (E7FF = b to next instruction).
    let mut rig = Rig::thumb(&[
        0xF000, 0xF800, 0x4088, 0x6808, 0xB407, 0xBC07, 0x4348, 0xE7FF,
    ]);
    rig.cpu.regs.r[1] = DATA;
    rig.cpu.regs.r[SP] = DATA + 0x100;
    assert_eq!(rig.step() + rig.step(), 4, "BL 3S+1N");
    assert_eq!(rig.step(), 2, "LSL by register 1S+1I");
    assert_eq!(rig.step(), 3, "LDR 1S+1N+1I");
    assert_eq!(rig.step(), 4, "PUSH n=3 (n-1)S+2N");
    assert_eq!(rig.step(), 5, "POP n=3 nS+1N+1I");
    rig.cpu.regs.r[0] = 0x10; // multiplier operand is Rd
    assert_eq!(rig.step(), 2, "MUL 1S+mI, m=1");
    assert_eq!(rig.step(), 3, "B 2S+1N");
}

/// From the cartridge ROM (WS0 at power-on: N = 5, S = 3 per halfword, so a 32-bit opcode costs
/// N+S = 8 or S+S = 6). After a data access, the next code fetch is non-sequential: this is the
/// model mGBA and NanoBoyAdvance use (behaviour reference; GBATEK's per-instruction table counts
/// the same total, but attributes the N to the load's own row).
#[test]
fn rom_code_fetches_follow_sequential_and_nonsequential_timing() {
    let code = [MOV_R0_R0, LDR_R0_R1, MOV_R0_R0, B_NEXT, MOV_R0_R0];
    let mut rom = Vec::new();
    for w in code {
        rom.extend_from_slice(&w.to_le_bytes());
    }
    rom.resize(0x200, 0);
    let mut rig = Rig::new(rom);
    rig.cpu.jump(&mut rig.bus, 0x0800_0000);
    rig.cpu.regs.r[1] = DATA;
    assert_eq!(rig.step(), 6, "S fetch");
    assert_eq!(rig.step(), 6 + 1 + 1, "LDR: S fetch + N data (IWRAM) + I");
    assert_eq!(rig.step(), 8, "fetch after a data access is N");
    assert_eq!(rig.step(), 6 + 8 + 6, "B: S + refill N + S");
    assert_eq!(rig.step(), 6);
}

#[test]
fn irq_entry_and_return_address() {
    let mut rig = Rig::arm(&[MOV_R0_R0, MOV_R0_R0]);
    rig.step();
    let next = rig.cpu.executing_address();
    rig.cpu.regs.set_flag(FLAG_I, true);
    assert!(!rig.cpu.irq(&mut rig.bus), "masked by CPSR.I");
    rig.cpu.regs.set_flag(FLAG_I, false);
    let cpsr = rig.cpu.regs.cpsr();
    assert!(rig.cpu.irq(&mut rig.bus));
    assert_eq!(rig.cpu.regs.mode(), MODE_IRQ);
    assert_eq!(
        rig.cpu.regs.r[LR],
        next + 4,
        "SUBS PC, LR, #4 returns to `next`"
    );
    assert_eq!(rig.cpu.regs.spsr(), Some(cpsr));
    assert!(rig.cpu.regs.flag(FLAG_I));
    assert_eq!(rig.cpu.executing_address(), VECTOR_IRQ);

    // From Thumb: LR is still next + 4.
    let mut rig = Rig::thumb(&[0x46C0, 0x46C0]); // mov r8, r8 (NOP)
    rig.step();
    let next = rig.cpu.executing_address();
    rig.cpu.regs.set_flag(FLAG_I, false);
    assert!(rig.cpu.irq(&mut rig.bus));
    assert_eq!(rig.cpu.regs.r[LR], next + 4);
    assert!(!rig.cpu.regs.thumb(), "exceptions run in ARM state");
}

#[test]
fn cpu_state_round_trip() {
    let mut rig = Rig::arm(&[MOV_R0_R0, LDR_R0_R1]);
    rig.cpu.regs.r[1] = DATA;
    rig.step();
    let mut w = crate::state::StateWriter::new();
    rig.cpu.save_state(&mut w);
    let bytes = w.into_bytes();
    let mut back = Cpu::new();
    back.load_state(&mut crate::state::StateReader::new(&bytes))
        .unwrap();
    assert_eq!(back.regs, rig.cpu.regs);
    assert_eq!(back.pipeline, rig.cpu.pipeline);
    assert_eq!(back.next_fetch, rig.cpu.next_fetch);
    assert!(back
        .load_state(&mut crate::state::StateReader::new(&bytes[..8]))
        .is_err());
}
