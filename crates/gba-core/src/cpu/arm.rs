//! ARM (32-bit) instruction set. Decoding is a `match` on bit fields (CLAUDE.md 4.3); the
//! encodings are from GBATEK "ARM Opcodes". Each handler does its reads, then the code fetch
//! (`prefetch`), then its data accesses and internal cycles, in the order the hardware does them.

use super::alu::{self, *};
use super::registers::*;
use super::{Cpu, Load};
use crate::bus::{Access, Bus};

/// Bit helpers.
fn bit(op: u32, n: u32) -> bool {
    op >> n & 1 != 0
}

fn reg_at(op: u32, shift: u32) -> usize {
    ((op >> shift) & 0xF) as usize
}

/// Field masks of MSR (bits 16-19: c, x, s, f).
const PSR_FIELD_MASKS: [u32; 4] = [0x0000_00FF, 0x0000_FF00, 0x00FF_0000, 0xFF00_0000];

impl Cpu {
    pub(super) fn execute_arm(&mut self, bus: &mut Bus, op: u32) {
        match (op >> 25) & 7 {
            0b000 => {
                if op & 0x0FFF_FFF0 == 0x012F_FF10 {
                    self.arm_bx(bus, op);
                } else if op & 0x0FC0_00F0 == 0x0000_0090 {
                    self.arm_multiply(bus, op);
                } else if op & 0x0F80_00F0 == 0x0080_0090 {
                    self.arm_multiply_long(bus, op);
                } else if op & 0x0FB0_0FF0 == 0x0100_0090 {
                    self.arm_swap(bus, op);
                } else if op & 0x90 == 0x90 && (op >> 5) & 3 != 0 {
                    self.arm_halfword_transfer(bus, op);
                } else if op & 0x90 == 0x90 {
                    // Bits 7 and 4 set with opcode 0 but no multiply/swap pattern.
                    self.undefined(bus);
                } else if is_psr_transfer(op) {
                    self.arm_psr_transfer(bus, op);
                } else {
                    self.arm_data_processing(bus, op);
                }
            }
            0b001 => {
                if is_psr_transfer(op) {
                    self.arm_psr_transfer(bus, op);
                } else {
                    self.arm_data_processing(bus, op);
                }
            }
            0b010 => self.arm_single_transfer(bus, op),
            0b011 => {
                if bit(op, 4) {
                    self.undefined(bus);
                } else {
                    self.arm_single_transfer(bus, op);
                }
            }
            0b100 => self.block_transfer(
                bus,
                reg_at(op, 16),
                op as u16,
                bit(op, 24),
                bit(op, 23),
                bit(op, 21),
                bit(op, 20),
                bit(op, 22),
            ),
            0b101 => self.arm_branch(bus, op),
            0b110 => self.undefined(bus), // coprocessor transfers: no coprocessor on the GBA
            _ => {
                if bit(op, 24) {
                    // GBATEK "How BIOS Processes SWIs": in ARM state only the upper 8 bits of
                    // the 24-bit comment field select the function.
                    self.swi(bus, (op >> 16) as u8);
                } else {
                    self.undefined(bus); // CDP / MRC / MCR
                }
            }
        }
    }

    /// B, BL: PC = PC+8 + offset*4; BL saves the next instruction in LR. 2S+1N.
    fn arm_branch(&mut self, bus: &mut Bus, op: u32) {
        let offset = ((op << 8) as i32 >> 6) as u32; // sign-extend 24 bits, times 4
        let target = self.regs.r[PC].wrapping_add(offset);
        if bit(op, 24) {
            self.regs.r[LR] = self.regs.r[PC].wrapping_sub(4);
        }
        self.prefetch(bus);
        self.jump(bus, target);
    }

    /// BX: bit 0 of Rn selects the state. 2S+1N.
    fn arm_bx(&mut self, bus: &mut Bus, op: u32) {
        let target = self.regs.r[reg_at(op, 0)];
        self.prefetch(bus);
        let cpsr = self.regs.cpsr();
        let thumb = target & 1 != 0;
        self.regs
            .set_cpsr(if thumb { cpsr | FLAG_T } else { cpsr & !FLAG_T });
        self.jump(bus, target);
    }

    /// Data processing: (1+p)S + rI + pN (p: Rd = R15, r: shift by register).
    fn arm_data_processing(&mut self, bus: &mut Bus, op: u32) {
        let opcode = (op >> 21) & 0xF;
        let set_flags = bit(op, 20);
        let rn = reg_at(op, 16);
        let rd = reg_at(op, 12);
        let carry = self.regs.flag(FLAG_C);

        let (rn_value, op2, shifter_carry) = if bit(op, 25) {
            // 8-bit immediate rotated right by twice the 4-bit field; a non-zero rotation puts
            // bit 31 of the result into the shifter carry.
            let rot = ((op >> 8) & 0xF) * 2;
            let imm = (op & 0xFF).rotate_right(rot);
            let c = if rot == 0 { carry } else { imm >> 31 != 0 };
            let v = self.regs.r[rn];
            self.prefetch(bus);
            (v, imm, c)
        } else if bit(op, 4) {
            // Shift by register: Rs is read in the first cycle, Rn and Rm in the second, by
            // which time R15 has advanced to PC+12.
            let amount = self.regs.r[reg_at(op, 8)] & 0xFF;
            self.prefetch(bus);
            bus.idle(1);
            let rm = self.regs.r[reg_at(op, 0)];
            let (v, c) = alu::shift_reg((op >> 5) & 3, rm, amount, carry);
            (self.regs.r[rn], v, c)
        } else {
            let rm = self.regs.r[reg_at(op, 0)];
            let (v, c) = alu::shift_imm((op >> 5) & 3, rm, (op >> 7) & 0x1F, carry);
            let n = self.regs.r[rn];
            self.prefetch(bus);
            (n, v, c)
        };

        let (result, flags) = data_op(opcode, rn_value, op2, shifter_carry, self.regs.cpsr());
        let writes = op_writes_result(opcode);
        if rd == PC && set_flags {
            // `MOVS PC, LR` and friends: return from an exception. TST/TEQ/CMP/CMN with Rd=15
            // are ARMv2 "P" forms; on ARMv4 they also only restore the CPSR.
            self.restore_cpsr();
            if writes {
                self.jump(bus, result);
            }
            return;
        }
        if set_flags {
            self.set_nzcv(flags);
        }
        if writes {
            self.set_reg(bus, rd, result);
        }
    }

    /// MRS / MSR (GBATEK "PSR Transfer"). 1S.
    fn arm_psr_transfer(&mut self, bus: &mut Bus, op: u32) {
        let spsr = bit(op, 22);
        if !bit(op, 21) {
            // MRS. Reading the SPSR in User/System (none exists) returns the CPSR: our choice,
            // unverified.
            let value = if spsr {
                self.regs.spsr().unwrap_or(self.regs.cpsr())
            } else {
                self.regs.cpsr()
            };
            self.regs.r[reg_at(op, 12)] = value;
            self.prefetch(bus);
            return;
        }
        let value = if bit(op, 25) {
            (op & 0xFF).rotate_right(((op >> 8) & 0xF) * 2)
        } else {
            self.regs.r[reg_at(op, 0)]
        };
        let mut mask = 0;
        for (i, m) in PSR_FIELD_MASKS.iter().enumerate() {
            if bit(op, 16 + i as u32) {
                mask |= m;
            }
        }
        self.prefetch(bus);
        if spsr {
            if let Some(old) = self.regs.spsr() {
                self.regs.set_spsr((old & !mask) | (value & mask));
            }
        } else {
            // User mode may only change the flags; nobody may change T with MSR ("use BX").
            if !self.regs.privileged() {
                mask &= PSR_FIELD_MASKS[3];
            }
            mask &= !FLAG_T;
            let old = self.regs.cpsr();
            self.regs.set_cpsr((old & !mask) | (value & mask));
        }
    }

    /// MUL / MLA: 1S + mI (+1I for MLA), m from the multiplier Rs.
    fn arm_multiply(&mut self, bus: &mut Bus, op: u32) {
        let rd = reg_at(op, 16);
        let rs = self.regs.r[reg_at(op, 8)];
        let rm = self.regs.r[reg_at(op, 0)];
        let accumulate = bit(op, 21);
        let mut result = rm.wrapping_mul(rs);
        self.prefetch(bus);
        let mut internal = alu::multiply_cycles(rs, true);
        if accumulate {
            result = result.wrapping_add(self.regs.r[reg_at(op, 12)]);
            internal += 1;
        }
        bus.idle(internal);
        if bit(op, 20) {
            // N and Z; C is "destroyed" on ARMv4 (GBATEK). We leave it unchanged: the value the
            // hardware produces is not documented (unverified).
            self.regs.set_nz(result);
        }
        self.regs.r[rd] = result;
    }

    /// UMULL / UMLAL / SMULL / SMLAL: 1S + (m+1)I (+1I when accumulating).
    fn arm_multiply_long(&mut self, bus: &mut Bus, op: u32) {
        let rd_hi = reg_at(op, 16);
        let rd_lo = reg_at(op, 12);
        let rs = self.regs.r[reg_at(op, 8)];
        let rm = self.regs.r[reg_at(op, 0)];
        let signed = bit(op, 22);
        let accumulate = bit(op, 21);
        let mut result = if signed {
            (i64::from(rm as i32) * i64::from(rs as i32)) as u64
        } else {
            u64::from(rm) * u64::from(rs)
        };
        self.prefetch(bus);
        let mut internal = alu::multiply_cycles(rs, signed) + 1;
        if accumulate {
            let acc = (u64::from(self.regs.r[rd_hi]) << 32) | u64::from(self.regs.r[rd_lo]);
            result = result.wrapping_add(acc);
            internal += 1;
        }
        bus.idle(internal);
        if bit(op, 20) {
            // N, Z from the 64-bit result; C and V are "destroyed" (left unchanged, unverified).
            self.regs.set_flag(FLAG_N, result >> 63 != 0);
            self.regs.set_flag(FLAG_Z, result == 0);
        }
        self.regs.r[rd_lo] = result as u32;
        self.regs.r[rd_hi] = (result >> 32) as u32;
    }

    /// LDR / STR / LDRB / STRB. LDR 1S+1N+1I (+1S+1N for PC), STR 2N.
    fn arm_single_transfer(&mut self, bus: &mut Bus, op: u32) {
        let pre = bit(op, 24);
        let up = bit(op, 23);
        let byte = bit(op, 22);
        let load = bit(op, 20);
        // Post-indexing always writes back (bit 21 then means "user-mode access", which makes
        // no difference without an MMU).
        let writeback = !pre || bit(op, 21);
        let rn = reg_at(op, 16);
        let rd = reg_at(op, 12);

        let offset = if bit(op, 25) {
            let rm = self.regs.r[reg_at(op, 0)];
            let carry = self.regs.flag(FLAG_C);
            alu::shift_imm((op >> 5) & 3, rm, (op >> 7) & 0x1F, carry).0
        } else {
            op & 0xFFF
        };
        self.transfer(
            bus,
            rn,
            rd,
            offset,
            pre,
            up,
            writeback,
            load,
            if byte { Transfer::Byte } else { Transfer::Word },
        );
    }

    /// LDRH / STRH / LDRSB / LDRSH. Same timing as LDR / STR.
    fn arm_halfword_transfer(&mut self, bus: &mut Bus, op: u32) {
        let pre = bit(op, 24);
        let up = bit(op, 23);
        let load = bit(op, 20);
        let writeback = !pre || bit(op, 21);
        let offset = if bit(op, 22) {
            ((op >> 4) & 0xF0) | (op & 0xF)
        } else {
            self.regs.r[reg_at(op, 0)]
        };
        let kind = match ((op >> 5) & 3, load) {
            (1, _) => Transfer::Half(Load::Half),
            (2, true) => Transfer::Half(Load::SignedByte),
            (3, true) => Transfer::Half(Load::SignedHalf),
            // LDRD / STRD are ARMv5TE: undefined here.
            _ => {
                self.undefined(bus);
                return;
            }
        };
        self.transfer(
            bus,
            reg_at(op, 16),
            reg_at(op, 12),
            offset,
            pre,
            up,
            writeback,
            load,
            kind,
        );
    }

    /// Common body of the single transfers. Rn is read before the fetch (PC+8); the stored
    /// Rd after it (PC+12). A load into the base register wins over the write-back.
    #[allow(clippy::too_many_arguments)]
    fn transfer(
        &mut self,
        bus: &mut Bus,
        rn: usize,
        rd: usize,
        offset: u32,
        pre: bool,
        up: bool,
        writeback: bool,
        load: bool,
        kind: Transfer,
    ) {
        let base = self.regs.r[rn];
        let moved = if up {
            base.wrapping_add(offset)
        } else {
            base.wrapping_sub(offset)
        };
        let addr = if pre { moved } else { base };
        self.prefetch(bus);
        if load {
            let value = match kind {
                Transfer::Word => self.load(bus, addr, Load::Word, Access::N),
                Transfer::Byte => self.load(bus, addr, Load::Byte, Access::N),
                Transfer::Half(k) => self.load(bus, addr, k, Access::N),
            };
            if writeback {
                self.regs.r[rn] = moved;
            }
            bus.idle(1);
            self.data_done();
            self.set_reg(bus, rd, value);
        } else {
            let value = self.regs.r[rd];
            match kind {
                Transfer::Word => bus.write32(addr, value, Access::N),
                Transfer::Byte => bus.write8(addr, value as u8, Access::N),
                Transfer::Half(_) => bus.write16(addr, value as u16, Access::N),
            }
            if writeback {
                self.regs.r[rn] = moved;
            }
            self.data_done();
        }
    }

    /// SWP / SWPB: read (rotated like LDR), then write (unrotated). 1S+2N+1I.
    fn arm_swap(&mut self, bus: &mut Bus, op: u32) {
        let addr = self.regs.r[reg_at(op, 16)];
        let rd = reg_at(op, 12);
        let rm = self.regs.r[reg_at(op, 0)];
        self.prefetch(bus);
        let value = if bit(op, 22) {
            let v = self.load(bus, addr, Load::Byte, Access::N);
            bus.write8(addr, rm as u8, Access::N);
            v
        } else {
            let v = self.load(bus, addr, Load::Word, Access::N);
            bus.write32(addr, rm, Access::N);
            v
        };
        bus.idle(1);
        self.data_done();
        self.regs.r[rd] = value;
    }
}

/// What a single transfer moves.
#[derive(Clone, Copy)]
pub(super) enum Transfer {
    Word,
    Byte,
    Half(Load),
}

/// MRS / MSR live in the TST/TEQ/CMP/CMN space with S = 0 (bits 24-23 = 10, bit 20 = 0).
fn is_psr_transfer(op: u32) -> bool {
    (op >> 23) & 3 == 0b10 && !bit(op, 20)
}
