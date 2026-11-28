//! ARM7TDMI interpreter (ARMv4T): ARM and Thumb instruction sets.
//!
//! # Pipeline and R15
//! The ARM7 fetches, decodes and executes in three stages, and software sees it: reading R15
//! gives the executing instruction's address + 8 (ARM) or + 4 (Thumb). We model the pipeline
//! literally. `pipeline[0]` is the opcode being executed, `pipeline[1]` the next one (already
//! fetched), and `regs.r[15]` is the address of the *next fetch*, which is exactly the value
//! software reads.
//!
//! Every instruction performs its code fetch in its first cycle by calling [`Cpu::prefetch`],
//! which also advances R15. So a register read *after* the prefetch sees + 12 (ARM), which is
//! precisely the documented R15 value for register-specified shifts and for `STR PC` / `STM` with
//! PC (GBATEK "Data Processing", "Single Data Transfer": "R15=PC+12").
//!
//! # Timing (CLAUDE.md 4.2)
//! Cycles are not looked up in a table: they are the sum of the bus accesses an instruction
//! makes plus explicit `bus.idle(n)` internal cycles. The code fetch is sequential unless the
//! previous cycle was a data access or a branch (`next_fetch`). A branch refills the pipeline with
//! one non-sequential and one sequential fetch, which gives the documented 2S+1N.

mod alu;
mod arm;
pub mod registers;
mod thumb;

use crate::bus::{Access, Bus};
use crate::state::{StateError, StateReader, StateWriter};
use registers::*;

/// Exception vectors (GBATEK "ARM CPU Exceptions").
pub const VECTOR_UNDEFINED: u32 = 0x04;
pub const VECTOR_SWI: u32 = 0x08;
pub const VECTOR_IRQ: u32 = 0x18;

/// How a load treats its data (sizes, sign extension, misalignment rules).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Load {
    Word,
    Byte,
    Half,
    SignedByte,
    SignedHalf,
}

pub struct Cpu {
    pub regs: Registers,
    pipeline: [u32; 2],
    next_fetch: Access,
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Cpu {
    /// Reset state. The pipeline is empty: call [`Cpu::jump`] before the first step.
    pub fn new() -> Cpu {
        Cpu {
            regs: Registers::new(),
            pipeline: [0; 2],
            next_fetch: Access::N,
        }
    }

    /// Bytes per instruction in the current state.
    fn width(&self) -> u32 {
        if self.regs.thumb() {
            2
        } else {
            4
        }
    }

    /// Address of the instruction about to execute.
    pub fn executing_address(&self) -> u32 {
        self.regs.r[PC].wrapping_sub(2 * self.width())
    }

    /// The opcode about to execute (a Thumb opcode is in the low 16 bits).
    pub fn opcode(&self) -> u32 {
        self.pipeline[0]
    }

    /// Execute one instruction.
    pub fn step(&mut self, bus: &mut Bus) {
        let op = self.pipeline[0];
        if self.regs.thumb() {
            self.execute_thumb(bus, op as u16);
        } else if self.condition_passed(op >> 28) {
            self.execute_arm(bus, op);
        } else {
            // A failed condition still spends its fetch cycle: 1S.
            self.prefetch(bus);
        }
    }

    /// Condition field check (GBATEK "ARM CPU Flags & Condition Field"). Code 0xF ("NV") is
    /// reserved on ARMv3 and up; we treat it as never, its ARMv1/v2 meaning (unverified on GBA).
    pub(crate) fn condition_passed(&self, cond: u32) -> bool {
        let r = &self.regs;
        let (n, z, c, v) = (
            r.flag(FLAG_N),
            r.flag(FLAG_Z),
            r.flag(FLAG_C),
            r.flag(FLAG_V),
        );
        match cond {
            0x0 => z,
            0x1 => !z,
            0x2 => c,
            0x3 => !c,
            0x4 => n,
            0x5 => !n,
            0x6 => v,
            0x7 => !v,
            0x8 => c && !z,
            0x9 => !c || z,
            0xA => n == v,
            0xB => n != v,
            0xC => !z && n == v,
            0xD => z || n != v,
            0xE => true,
            _ => false,
        }
    }

    /// The code fetch of the current instruction's first cycle: shift the pipeline and fetch the
    /// opcode at R15, then advance R15.
    pub(crate) fn prefetch(&mut self, bus: &mut Bus) {
        let pc = self.regs.r[PC];
        self.pipeline[0] = self.pipeline[1];
        if self.regs.thumb() {
            self.pipeline[1] = bus.fetch16(pc, self.next_fetch);
            self.regs.r[PC] = pc.wrapping_add(2);
        } else {
            self.pipeline[1] = bus.fetch32(pc, self.next_fetch);
            self.regs.r[PC] = pc.wrapping_add(4);
        }
        self.next_fetch = Access::S;
    }

    /// Set R15 and refill the pipeline in the current state (1N + 1S). The target is forcibly
    /// aligned (GBATEK "ARM CPU Memory Alignments": mis-aligned PC).
    pub fn jump(&mut self, bus: &mut Bus, target: u32) {
        let aligned = if self.regs.thumb() {
            target & !1
        } else {
            target & !3
        };
        bus.branch(aligned);
        if self.regs.thumb() {
            let t = target & !1;
            self.pipeline[0] = bus.fetch16(t, Access::N);
            self.pipeline[1] = bus.fetch16(t.wrapping_add(2), Access::S);
            self.regs.r[PC] = t.wrapping_add(4);
        } else {
            let t = target & !3;
            self.pipeline[0] = bus.fetch32(t, Access::N);
            self.pipeline[1] = bus.fetch32(t.wrapping_add(4), Access::S);
            self.regs.r[PC] = t.wrapping_add(8);
        }
        self.next_fetch = Access::S;
    }

    /// A data access happened: the next code fetch is non-sequential.
    fn data_done(&mut self) {
        self.next_fetch = Access::N;
    }

    /// Replace the N, Z, C, V flags.
    fn set_nzcv(&mut self, flags: u32) {
        let cpsr = self.regs.cpsr();
        self.regs
            .set_cpsr((cpsr & !alu::NZCV_MASK) | (flags & alu::NZCV_MASK));
    }

    /// Enter an exception (GBATEK "ARM CPU Exceptions"): save CPSR to the new mode's SPSR, set
    /// LR, switch mode, ARM state, IRQs off, jump to the vector.
    fn exception(&mut self, bus: &mut Bus, vector: u32, mode: u32, return_address: u32) {
        let old = self.regs.cpsr();
        let new = (old & !(MODE_MASK | FLAG_T)) | mode | FLAG_I;
        self.regs.set_cpsr(new);
        self.regs.set_spsr(old);
        self.regs.r[LR] = return_address;
        self.jump(bus, vector);
    }

    /// SWI and undefined instructions, called after the instruction's prefetch. The return
    /// address is the instruction after the one executing: R15 now points 3 instructions ahead.
    fn software_exception(&mut self, bus: &mut Bus, vector: u32, mode: u32) {
        let ret = self.regs.r[PC].wrapping_sub(2 * self.width());
        self.exception(bus, vector, mode, ret);
    }

    /// SWI `number`. With the high-level BIOS the CPU enters Supervisor mode exactly as the
    /// exception does (SPSR, LR, I set, ARM state) but, instead of fetching the vector, lets
    /// `bios::hle_swi` perform the service in Rust; the service then continues the CPU at the
    /// BIOS's SWI return. With a real BIOS image the vector runs.
    pub(crate) fn swi(&mut self, bus: &mut Bus, number: u8) {
        self.prefetch(bus);
        if !bus.hle_bios() {
            self.software_exception(bus, VECTOR_SWI, MODE_SUPERVISOR);
            return;
        }
        let ret = self.regs.r[PC].wrapping_sub(2 * self.width());
        let old = self.regs.cpsr();
        self.regs
            .set_cpsr((old & !(MODE_MASK | FLAG_T)) | MODE_SUPERVISOR | FLAG_I);
        self.regs.set_spsr(old);
        self.regs.r[LR] = ret;
        crate::bios::hle_swi(self, bus, number);
    }

    /// Undefined instruction: 2S+1I+1N. The BIOS handler returns to the next instruction (see
    /// `bios.rs`); we warn once, because a game executing one is almost certainly an emulation
    /// bug worth knowing about.
    pub(crate) fn undefined(&mut self, bus: &mut Bus) {
        let at = self.executing_address();
        bus.warn_once(
            "undefined-instruction",
            format!("undefined instruction at {at:08X}: skipped by the BIOS handler"),
        );
        self.prefetch(bus);
        bus.idle(1);
        self.software_exception(bus, VECTOR_UNDEFINED, MODE_UNDEFINED);
    }

    /// Take an IRQ now if the CPSR I bit allows it; returns whether it was taken. Called between
    /// instructions when the interrupt controller raises the IRQ line (`Gba::step`). LR is the
    /// next instruction + 4 in both states, so `SUBS PC, LR, #4` returns to it.
    pub fn irq(&mut self, bus: &mut Bus) -> bool {
        if self.regs.flag(FLAG_I) {
            return false;
        }
        let next = self.executing_address();
        self.exception(bus, VECTOR_IRQ, MODE_IRQ, next.wrapping_add(4));
        true
    }

    /// Write a register; R15 means a jump.
    fn set_reg(&mut self, bus: &mut Bus, n: usize, value: u32) {
        if n == PC {
            self.jump(bus, value);
        } else {
            self.regs.r[n] = value;
        }
    }

    /// `CPSR = SPSR` for exception returns (`MOVS PC, ..`, `LDM ..{PC}^`). In User/System
    /// there is no SPSR; the ARM ARM calls the result unpredictable. Our documented choice:
    /// leave the CPSR unchanged.
    fn restore_cpsr(&mut self) {
        if let Some(spsr) = self.regs.spsr() {
            self.regs.set_cpsr(spsr);
        }
    }

    /// One data load with the ARM7's misalignment rules (GBATEK "ARM CPU Memory Alignments").
    pub(crate) fn load(&mut self, bus: &mut Bus, addr: u32, kind: Load, access: Access) -> u32 {
        match kind {
            // LDR reads the aligned word and rotates it so the addressed byte is in bits 0-7.
            Load::Word => bus.read32(addr, access).rotate_right((addr & 3) * 8),
            Load::Byte => bus.read8(addr, access),
            // LDRH [odd] = LDRH [odd-1] ROR 8 on ARMv4.
            Load::Half => bus.read16(addr, access).rotate_right((addr & 1) * 8),
            Load::SignedByte => bus.read8(addr, access) as u8 as i8 as i32 as u32,
            // LDRSH [odd] = LDRSB [odd] on ARMv4.
            Load::SignedHalf => {
                if addr & 1 != 0 {
                    bus.read8(addr, access) as u8 as i8 as i32 as u32
                } else {
                    bus.read16(addr, access) as u16 as i16 as i32 as u32
                }
            }
        }
    }

    /// LDM / STM and their Thumb forms (PUSH, POP, LDMIA, STMIA). GBATEK "Block Data Transfer":
    /// - registers move in increasing order from the lowest address, whatever the direction;
    /// - an empty list transfers R15 and moves the base by 0x40 (ARMv4);
    /// - STM with the base in the list stores the old base if it is the first register,
    ///   otherwise the new one; LDM with the base in the list does not write back (ARMv4);
    /// - with the S bit: LDM with R15 also copies SPSR to CPSR, otherwise the User bank moves.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn block_transfer(
        &mut self,
        bus: &mut Bus,
        rn: usize,
        rlist: u16,
        pre: bool,
        up: bool,
        writeback: bool,
        load: bool,
        s_bit: bool,
    ) {
        let base = self.regs.r[rn];
        let (list, count) = if rlist == 0 {
            (1u16 << PC, 16u32)
        } else {
            (rlist, rlist.count_ones())
        };
        let bytes = count * 4;
        let (mut addr, new_base) = if up {
            (
                if pre { base.wrapping_add(4) } else { base },
                base.wrapping_add(bytes),
            )
        } else {
            let low = base.wrapping_sub(bytes);
            (if pre { low } else { low.wrapping_add(4) }, low)
        };
        let loads_pc = load && list & (1 << PC) != 0;
        let user_bank = s_bit && !loads_pc;

        self.prefetch(bus);
        let mut access = Access::N;
        if load {
            // The loaded value wins over the written-back base: write back first.
            if writeback {
                self.regs.r[rn] = new_base;
            }
            for i in (0..16).filter(|i| list & (1 << i) != 0) {
                // LDM ignores the low address bits (forced alignment, no rotation).
                let v = bus.read32(addr, access);
                if user_bank {
                    self.regs.set_user_reg(i, v);
                } else if i != PC {
                    self.regs.r[i] = v;
                } else {
                    self.regs.r[PC] = v;
                }
                access = Access::S;
                addr = addr.wrapping_add(4);
            }
            bus.idle(1);
            self.data_done();
            if loads_pc {
                if s_bit {
                    self.restore_cpsr();
                }
                // ARMv4: the loaded bit 0 does not change the state (Thumb POP {PC} stays Thumb).
                let target = self.regs.r[PC];
                self.jump(bus, target);
            }
        } else {
            let mut first = true;
            for i in (0..16).filter(|i| list & (1 << i) != 0) {
                let v = if user_bank {
                    self.regs.user_reg(i)
                } else {
                    self.regs.r[i]
                };
                bus.write32(addr, v, access);
                if first && writeback {
                    self.regs.r[rn] = new_base;
                }
                first = false;
                access = Access::S;
                addr = addr.wrapping_add(4);
            }
            self.data_done();
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        self.regs.save_state(w);
        w.u32s(&self.pipeline);
        w.bool(self.next_fetch == Access::S);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.regs.load_state(r)?;
        r.u32s(&mut self.pipeline)?;
        self.next_fetch = if r.bool()? { Access::S } else { Access::N };
        Ok(())
    }
}

#[cfg(test)]
mod tests;
