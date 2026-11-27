//! The high-level-emulated BIOS (CLAUDE.md 4.3): our own small exception-vector image, and the
//! machine state the real BIOS leaves behind when it starts a cartridge.
//!
//! Nothing here comes from Nintendo's BIOS. The vector table and the IRQ handler are written from
//! GBATEK's *description* ("BIOS Interrupt handling"), assembled by hand into the words below.

use crate::bus::{Bus, BIOS_SIZE};
use crate::cpu::registers::*;
use crate::cpu::Cpu;

/// Where the cartridge's code starts.
pub const ROM_ENTRY: u32 = 0x0800_0000;

/// Stack pointers after the BIOS boot (GBATEK "BIOS RAM Usage": SP_svc=03007FE0h,
/// SP_irq=03007FA0h, SP_usr=03007F00h).
pub const SP_SUPERVISOR: u32 = 0x0300_7FE0;
pub const SP_IRQ: u32 = 0x0300_7FA0;
pub const SP_USER: u32 = 0x0300_7F00;

/// Address of our IRQ handler, the same place GBATEK shows for the real one.
const IRQ_HANDLER: u32 = 0x128;

// Hand-assembled ARM opcodes.
/// `mov pc, #0x08000000` (8-bit 0x02 rotated right by 6).
const MOV_PC_ROM_ENTRY: u32 = 0xE3A0_F302;
/// `movs pc, lr`: return from SWI / undefined, restoring CPSR from SPSR.
const MOVS_PC_LR: u32 = 0xE1B0_F00E;
/// `subs pc, lr, #4`: return from IRQ / FIQ / abort.
const SUBS_PC_LR_4: u32 = 0xE25E_F004;
/// `b 0x128` placed at 0x18: offset (0x128 - 0x18 - 8) / 4 = 0x42.
const B_IRQ_HANDLER: u32 = 0xEA00_0042;

/// The IRQ handler GBATEK describes ("BIOS Interrupt handling"): save the caller-saved registers
/// on the IRQ stack, call the user handler whose address the game stores at 0x03007FFC (read
/// through its mirror 0x03FFFFFC = 0x04000000 - 4), restore, return. GBATEK's listing has no
/// other side effects: in particular the handler does *not* touch the BIOS IRQ flags at
/// 0x03007FF8; the *user* handler sets those for IntrWait/VBlankIntrWait (phase G4). The
/// instructions sit at the same addresses as in GBATEK's listing (0x128-0x13C), so the BIOS
/// open-bus latch sees the documented addresses ([0x134+8] during the user handler).
const IRQ_HANDLER_CODE: [u32; 6] = [
    0xE92D_500F, // stmfd sp!, {r0-r3, r12, lr}
    0xE3A0_0301, // mov   r0, #0x04000000
    0xE28F_E000, // add   lr, pc, #0          ; return to the next instruction
    0xE510_F004, // ldr   pc, [r0, #-4]       ; jump to [0x03FFFFFC]
    0xE8BD_500F, // ldmfd sp!, {r0-r3, r12, lr}
    SUBS_PC_LR_4,
];

/// The 16 KiB image mapped at address 0 in HLE mode.
pub fn hle_image() -> Vec<u8> {
    let mut words = vec![0u32; BIOS_SIZE / 4];
    let vectors = [
        (0x00, MOV_PC_ROM_ENTRY), // reset
        (0x04, MOVS_PC_LR),       // undefined. STAND-IN(phase 4): no handler, just return.
        (0x08, MOVS_PC_LR),       // SWI. STAND-IN(phase 4): the BIOS services come in G4.
        (0x0C, SUBS_PC_LR_4),     // prefetch abort (never raised on the GBA)
        (0x10, SUBS_PC_LR_4),     // data abort (never raised on the GBA)
        (0x14, SUBS_PC_LR_4),     // reserved
        (0x18, B_IRQ_HANDLER),
        (0x1C, SUBS_PC_LR_4), // FIQ (no FIQ source on the GBA)
    ];
    for (addr, opcode) in vectors {
        words[addr / 4] = opcode;
    }
    let start = (IRQ_HANDLER / 4) as usize;
    words[start..start + IRQ_HANDLER_CODE.len()].copy_from_slice(&IRQ_HANDLER_CODE);
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// Put the CPU in the state the BIOS leaves when it jumps to the cartridge: System mode, ARM,
/// interrupts enabled in the CPSR, the three stacks set up, PC at the ROM entry. The register
/// contents other than the stack pointers are zero (GBATEK does not list them; unverified).
pub fn post_boot_state(cpu: &mut Cpu) {
    let regs = &mut cpu.regs;
    regs.set_cpsr(MODE_SYSTEM);
    regs.set_banked_sp(MODE_SUPERVISOR, SP_SUPERVISOR);
    regs.set_banked_sp(MODE_IRQ, SP_IRQ);
    regs.set_banked_sp(MODE_SYSTEM, SP_USER);
}

/// POSTFLG after the BIOS boot (GBATEK "GBA System Control": the BIOS sets it to 1).
pub const POST_BOOT_POSTFLG: u8 = 1;
/// SOUNDBIAS after the BIOS boot (GBATEK "GBA Sound Control Registers": default 0x0200).
pub const POST_BOOT_SOUNDBIAS: u16 = 0x0200;

/// The I/O values the BIOS leaves that GBATEK documents. Everything else keeps its power-on
/// value (zero, and MEMCNT 0x0D000020 set by hardware); other post-BIOS values are unverified.
pub fn post_boot_io(bus: &mut Bus) {
    bus.set_post_boot_io(POST_BOOT_POSTFLG, POST_BOOT_SOUNDBIAS);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_has_the_vectors_and_the_handler() {
        let img = hle_image();
        assert_eq!(img.len(), BIOS_SIZE);
        let word = |a: usize| u32::from_le_bytes(img[a..a + 4].try_into().unwrap());
        assert_eq!(word(0x08), MOVS_PC_LR);
        assert_eq!(word(0x18), B_IRQ_HANDLER);
        assert_eq!(word(0x128), 0xE92D_500F);
        assert_eq!(word(0x13C), SUBS_PC_LR_4);
    }

    #[test]
    fn post_boot_stacks_and_mode() {
        let mut cpu = Cpu::new();
        post_boot_state(&mut cpu);
        assert_eq!(cpu.regs.mode(), MODE_SYSTEM);
        assert_eq!(cpu.regs.r[SP], SP_USER);
        assert!(!cpu.regs.thumb());
        cpu.regs.set_cpsr(MODE_IRQ);
        assert_eq!(cpu.regs.r[SP], SP_IRQ);
        cpu.regs.set_cpsr(MODE_SUPERVISOR);
        assert_eq!(cpu.regs.r[SP], SP_SUPERVISOR);
    }
}
