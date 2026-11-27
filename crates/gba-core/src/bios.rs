//! The high-level-emulated BIOS (CLAUDE.md 4.3): our own small exception-vector image, the
//! machine state the real BIOS leaves behind when it starts a cartridge, and the SWI services
//! implemented in Rust (`swi.rs`, with `math.rs`, `memory.rs`, `decompress.rs`, `reset.rs`).
//!
//! Nothing here is code from Nintendo's BIOS. The vector table, the IRQ handler and the
//! IntrWait routine are written from GBATEK's *descriptions* ("BIOS Interrupt handling", "BIOS
//! Halt Functions", "How BIOS Processes SWIs") and assembled by hand into the words below.
//! The only words whose values come from the real BIOS are the four `LATCH_*` constants: the
//! opcodes that BIOS read protection returns after boot, during and after an IRQ and after a
//! SWI. GBATEK ("Unpredictable Things", "Reading from BIOS Memory") documents *where* they sit
//! ([DCh+8], [134h+8], [13Ch+8], [188h+8]); jsmolka's MIT-licensed `bios/bios.asm` test
//! documents their values. They are stored as data at those addresses so the read-protection
//! latch shows them; three are never executed, and the fourth (`LATCH_DURING_IRQ`) is our
//! own handler's return instruction, which happens to be the same opcode. The owner approved
//! storing them (2026-11-27).

mod decompress;
mod math;
mod memory;
mod reset;
mod swi;

pub(crate) use swi::call as hle_swi;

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
/// Our SWI exit: `movs pc, lr` at the address GBATEK names for the real BIOS's SWI return, so
/// executing it prefetches [0x188+8] and the latch shows [`LATCH_AFTER_SWI`].
pub(crate) const SWI_RETURN: u32 = 0x188;
/// Our IntrWait / VBlankIntrWait loop (free space in the image).
pub(crate) const INTR_WAIT_ROUTINE: u32 = 0x200;

// The documented BIOS-latch values (see the module comment for their sources).
/// [0xDC+8]: the latch after the boot and after SoftReset.
const LATCH_AFTER_BOOT_ADDR: u32 = 0xDC + 8;
const LATCH_AFTER_BOOT: u32 = 0xE129_F000;
/// [0x134+8]: the latch while the user IRQ handler runs. In our image this is the handler's own
/// `subs pc, lr, #4` at 0x13C (the same opcode).
const LATCH_DURING_IRQ: u32 = 0xE25E_F004;
const _: () = assert!(LATCH_DURING_IRQ == SUBS_PC_LR_4);
/// The IntrWait routine must not overlap the vectors and latch words.
const _: () = assert!(INTR_WAIT_ROUTINE > LATCH_AFTER_SWI_ADDR);
/// [0x13C+8]: the latch after returning from an IRQ.
const LATCH_AFTER_IRQ_ADDR: u32 = 0x13C + 8;
const LATCH_AFTER_IRQ: u32 = 0xE55E_C002;
/// [0x188+8]: the latch after a SWI.
const LATCH_AFTER_SWI_ADDR: u32 = SWI_RETURN + 8;
const LATCH_AFTER_SWI: u32 = 0xE3A0_2004;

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
/// 0x03007FF8; the *user* handler sets those for IntrWait/VBlankIntrWait. The instructions sit
/// at the same addresses as in GBATEK's listing (0x128-0x13C), so the BIOS open-bus latch sees
/// the documented addresses ([0x134+8] during the user handler).
const IRQ_HANDLER_CODE: [u32; 6] = [
    0xE92D_500F, // stmfd sp!, {r0-r3, r12, lr}
    0xE3A0_0301, // mov   r0, #0x04000000
    0xE28F_E000, // add   lr, pc, #0          ; return to the next instruction
    0xE510_F004, // ldr   pc, [r0, #-4]       ; jump to [0x03FFFFFC]
    0xE8BD_500F, // ldmfd sp!, {r0-r3, r12, lr}
    SUBS_PC_LR_4,
];

/// ARM `b` from `from` to `to` (byte addresses), condition AL.
const fn branch(from: u32, to: u32) -> u32 {
    0xEA00_0000 | ((to.wrapping_sub(from).wrapping_sub(8) >> 2) & 0x00FF_FFFF)
}

/// Index of the IntrWait loop head and exit inside [`intr_wait_code`].
const INTR_WAIT_LOOP: u32 = 9;
const INTR_WAIT_DONE: u32 = 16;
const INTR_WAIT_LEN: usize = 23;

/// IntrWait / VBlankIntrWait (GBATEK "BIOS Halt Functions"), entered from Rust in Supervisor
/// mode with IRQs masked, IME already forced to 1, r0 = discard flag, r1 = flags to wait for.
/// As GBATEK's "How BIOS Processes SWIs" describes, it saves SPSR and its registers on the
/// Supervisor stack (so a SWI called from the user IRQ handler cannot clobber our return) and
/// switches to System mode. The flag check and the HALTCNT write happen with IRQs masked, so a
/// flag set by an interrupt is never missed between check and halt; HALT wakes on IE & IF
/// whatever the I bit says, and the two `msr` then open a one-instruction window in which the
/// IRQ is taken and the user handler ORs its flags into [0x3007FF8].
fn intr_wait_code() -> [u32; INTR_WAIT_LEN] {
    let at = |i: u32| INTR_WAIT_ROUTINE + i * 4;
    [
        0xE92D_500C, // 0  stmfd sp!, {r2, r3, r12, lr}
        0xE14F_C000, // 1  mrs   r12, spsr
        0xE92D_1000, // 2  stmfd sp!, {r12}
        0xE321_F09F, // 3  msr   cpsr_c, #0x9F       ; System mode, IRQs masked
        0xE3A0_C301, // 4  mov   r12, #0x04000000    ; [r12 - 8] = 0x03FFFFF8 = flags
        0xE350_0000, // 5  cmp   r0, #0
        0x115C_20B8, // 6  ldrneh r2, [r12, #-8]     ; r0 = 1: discard the old flags
        0x11C2_2001, // 7  bicne r2, r2, r1
        0x114C_20B8, // 8  strneh r2, [r12, #-8]
        0xE15C_20B8, // 9  loop: ldrh r2, [r12, #-8]
        0xE012_3001, // 10 ands  r3, r2, r1
        0x1A00_0000 | ((INTR_WAIT_DONE - 11 - 2) & 0x00FF_FFFF), // 11 bne done
        0xE5CC_3301, // 12 strb  r3, [r12, #0x301]   ; HALTCNT = 0 (r3 is 0 here): halt
        0xE321_F01F, // 13 msr   cpsr_c, #0x1F       ; IRQ window: the handler runs here
        0xE321_F09F, // 14 msr   cpsr_c, #0x9F
        branch(at(15), at(INTR_WAIT_LOOP)), // 15 b loop
        0xE1C2_2001, // 16 done: bic r2, r2, r1   ; clear what we waited for
        0xE14C_20B8, // 17 strh  r2, [r12, #-8]
        0xE321_F093, // 18 msr   cpsr_c, #0x93    ; back to Supervisor
        0xE8BD_1000, // 19 ldmfd sp!, {r12}
        0xE169_F00C, // 20 msr   spsr_fc, r12
        0xE8BD_500C, // 21 ldmfd sp!, {r2, r3, r12, lr}
        branch(at(22), SWI_RETURN), // 22 b     SWI_RETURN
    ]
}

/// The 16 KiB image mapped at address 0 in HLE mode.
pub fn hle_image() -> Vec<u8> {
    let mut words = vec![0u32; BIOS_SIZE / 4];
    let vectors = [
        (0x00, MOV_PC_ROM_ENTRY), // reset
        // Undefined instruction: GBATEK ("Cartridge Header", 09Ch) says the BIOS forwards it
        // to a debug handler only when the header unlocks debugging; otherwise it "rejects
        // control". We return to the next instruction (what the locked handler really does is
        // unverified); the CPU also warns once.
        (0x04, MOVS_PC_LR),
        // SWI: in HLE mode the CPU calls `swi::call` instead of fetching this vector.
        (0x08, MOVS_PC_LR),
        (0x0C, SUBS_PC_LR_4), // prefetch abort (never raised on the GBA)
        (0x10, SUBS_PC_LR_4), // data abort (never raised on the GBA)
        (0x14, SUBS_PC_LR_4), // reserved
        (0x18, B_IRQ_HANDLER),
        (0x1C, SUBS_PC_LR_4), // FIQ (no FIQ source on the GBA)
        (LATCH_AFTER_BOOT_ADDR, LATCH_AFTER_BOOT),
        (LATCH_AFTER_IRQ_ADDR, LATCH_AFTER_IRQ),
        (SWI_RETURN, MOVS_PC_LR),
        (LATCH_AFTER_SWI_ADDR, LATCH_AFTER_SWI),
    ];
    for (addr, opcode) in vectors {
        words[addr as usize / 4] = opcode;
    }
    let start = (IRQ_HANDLER / 4) as usize;
    words[start..start + IRQ_HANDLER_CODE.len()].copy_from_slice(&IRQ_HANDLER_CODE);
    let start = (INTR_WAIT_ROUTINE / 4) as usize;
    words[start..start + INTR_WAIT_LEN].copy_from_slice(&intr_wait_code());
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// The BIOS latch after the boot and after SoftReset: the word at [0xDC+8] of the mapped image
/// (ours, or the user's real BIOS). Call after the jump to the entry point.
pub(crate) fn set_boot_latch(bus: &mut Bus) {
    let v = bus.bios_word(LATCH_AFTER_BOOT_ADDR);
    bus.set_bios_latch(v);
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

    fn word(img: &[u8], a: u32) -> u32 {
        let a = a as usize;
        u32::from_le_bytes([img[a], img[a + 1], img[a + 2], img[a + 3]])
    }

    #[test]
    fn image_has_the_vectors_the_handler_and_the_latch_words() {
        let img = hle_image();
        assert_eq!(img.len(), BIOS_SIZE);
        assert_eq!(word(&img, 0x08), MOVS_PC_LR);
        assert_eq!(word(&img, 0x18), B_IRQ_HANDLER);
        assert_eq!(word(&img, 0x128), 0xE92D_500F);
        assert_eq!(word(&img, 0xDC + 8), 0xE129_F000);
        assert_eq!(
            word(&img, 0x134 + 8),
            LATCH_DURING_IRQ,
            "our handler's return"
        );
        assert_eq!(word(&img, 0x13C + 8), 0xE55E_C002);
        assert_eq!(word(&img, 0x188), MOVS_PC_LR);
        assert_eq!(word(&img, 0x188 + 8), 0xE3A0_2004);
    }

    #[test]
    fn intr_wait_branches_land_on_their_labels() {
        let code = intr_wait_code();
        let target = |i: u32| {
            let off = ((code[i as usize] << 8) as i32 >> 6) as u32; // sign-extended * 4
            (INTR_WAIT_ROUTINE + i * 4 + 8).wrapping_add(off)
        };
        assert_eq!(target(11), INTR_WAIT_ROUTINE + INTR_WAIT_DONE * 4);
        assert_eq!(target(15), INTR_WAIT_ROUTINE + INTR_WAIT_LOOP * 4);
        assert_eq!(target(22), SWI_RETURN);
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
