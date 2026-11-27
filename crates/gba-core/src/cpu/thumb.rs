//! Thumb (16-bit) instruction set: the 19 formats of GBATEK "THUMB Opcodes", decoded by their
//! fixed high bits. Arithmetic reuses the ARM ALU; transfers reuse the ARM load and block-transfer
//! helpers, so the misalignment and empty-list rules are shared.

use super::alu::{self, *};
use super::registers::*;
use super::{Cpu, Load};
use crate::bus::{Access, Bus};

fn low_reg(op: u16, shift: u32) -> usize {
    ((op >> shift) & 7) as usize
}

/// Thumb format 4 opcode numbers that differ from the ARM ALU numbering.
const T_LSL: u16 = 0x2;
const T_LSR: u16 = 0x3;
const T_ASR: u16 = 0x4;
const T_ADC: u16 = 0x5;
const T_SBC: u16 = 0x6;
const T_ROR: u16 = 0x7;
const T_TST: u16 = 0x8;
const T_NEG: u16 = 0x9;
const T_CMP: u16 = 0xA;
const T_CMN: u16 = 0xB;
const T_ORR: u16 = 0xC;
const T_MUL: u16 = 0xD;
const T_BIC: u16 = 0xE;
const T_MVN: u16 = 0xF;

impl Cpu {
    pub(super) fn execute_thumb(&mut self, bus: &mut Bus, op: u16) {
        match op >> 11 {
            0b00000..=0b00010 => self.thumb_shift_imm(bus, op),
            0b00011 => self.thumb_add_sub(bus, op),
            0b00100..=0b00111 => self.thumb_imm(bus, op),
            0b01000 => {
                if op & 0x0400 == 0 {
                    self.thumb_alu(bus, op);
                } else {
                    self.thumb_hi_reg(bus, op);
                }
            }
            0b01001 => self.thumb_pc_load(bus, op),
            0b01010 | 0b01011 => self.thumb_reg_offset(bus, op),
            0b01100..=0b01111 => self.thumb_imm_offset(bus, op),
            0b10000 | 0b10001 => self.thumb_halfword(bus, op),
            0b10010 | 0b10011 => self.thumb_sp_relative(bus, op),
            0b10100 | 0b10101 => self.thumb_load_address(bus, op),
            0b10110 | 0b10111 => self.thumb_misc(bus, op),
            0b11000 | 0b11001 => self.thumb_multiple(bus, op),
            0b11010 | 0b11011 => self.thumb_conditional_branch(bus, op),
            0b11100 => self.thumb_branch(bus, op),
            0b11110 => self.thumb_bl_high(bus, op),
            0b11111 => self.thumb_bl_low(bus, op),
            // 11101: BLX suffix, ARMv5 only.
            _ => self.undefined(bus),
        }
    }

    /// Format 1: LSL/LSR/ASR Rd, Rs, #imm (LSR/ASR #0 mean #32). 1S.
    fn thumb_shift_imm(&mut self, bus: &mut Bus, op: u16) {
        let kind = u32::from((op >> 11) & 3);
        let amount = u32::from((op >> 6) & 0x1F);
        let rs = self.regs.r[low_reg(op, 3)];
        let (v, c) = alu::shift_imm(kind, rs, amount, self.regs.flag(FLAG_C));
        self.prefetch(bus);
        let (r, flags) = data_op(OP_MOV, 0, v, c, self.regs.cpsr());
        self.set_nzcv(flags);
        self.regs.r[low_reg(op, 0)] = r;
    }

    /// Format 2: ADD/SUB Rd, Rs, Rn|#imm3. 1S.
    fn thumb_add_sub(&mut self, bus: &mut Bus, op: u16) {
        let field = u32::from((op >> 6) & 7);
        let operand = if op & 0x0400 != 0 {
            field
        } else {
            self.regs.r[field as usize]
        };
        let opcode = if op & 0x0200 != 0 { OP_SUB } else { OP_ADD };
        let rs = self.regs.r[low_reg(op, 3)];
        self.prefetch(bus);
        let (r, flags) = data_op(opcode, rs, operand, false, self.regs.cpsr());
        self.set_nzcv(flags);
        self.regs.r[low_reg(op, 0)] = r;
    }

    /// Format 3: MOV/CMP/ADD/SUB Rd, #imm8. 1S.
    fn thumb_imm(&mut self, bus: &mut Bus, op: u16) {
        let rd = low_reg(op, 8);
        let imm = u32::from(op & 0xFF);
        let opcode = [OP_MOV, OP_CMP, OP_ADD, OP_SUB][usize::from((op >> 11) & 3)];
        self.prefetch(bus);
        let carry = self.regs.flag(FLAG_C);
        let (r, flags) = data_op(opcode, self.regs.r[rd], imm, carry, self.regs.cpsr());
        self.set_nzcv(flags);
        if op_writes_result(opcode) {
            self.regs.r[rd] = r;
        }
    }

    /// Format 4: register ALU operations. 1S; shifts 1S+1I; MUL 1S+mI (m from the incoming Rd).
    fn thumb_alu(&mut self, bus: &mut Bus, op: u16) {
        let rd = low_reg(op, 0);
        let a = self.regs.r[rd];
        let b = self.regs.r[low_reg(op, 3)];
        let carry = self.regs.flag(FLAG_C);
        let cpsr = self.regs.cpsr();
        let code = (op >> 6) & 0xF;
        self.prefetch(bus);
        let (result, flags) = match code {
            T_LSL | T_LSR | T_ASR | T_ROR => {
                bus.idle(1);
                let kind = match code {
                    T_LSL => SHIFT_LSL,
                    T_LSR => SHIFT_LSR,
                    T_ASR => SHIFT_ASR,
                    _ => SHIFT_ROR,
                };
                let (v, c) = alu::shift_reg(kind, a, b & 0xFF, carry);
                data_op(OP_MOV, 0, v, c, cpsr)
            }
            T_ADC => data_op(OP_ADC, a, b, carry, cpsr),
            T_SBC => data_op(OP_SBC, a, b, carry, cpsr),
            T_TST => data_op(OP_TST, a, b, carry, cpsr),
            T_NEG => data_op(OP_RSB, b, 0, carry, cpsr),
            T_CMP => data_op(OP_CMP, a, b, carry, cpsr),
            T_CMN => data_op(OP_CMN, a, b, carry, cpsr),
            T_ORR => data_op(OP_ORR, a, b, carry, cpsr),
            T_MUL => {
                // The ARM equivalent is MULS Rd, Rs, Rd: the multiplier operand is Rd.
                bus.idle(alu::multiply_cycles(a, true));
                // C is "destroyed" on ARMv4; we leave it unchanged (unverified).
                data_op(OP_MOV, 0, a.wrapping_mul(b), carry, cpsr)
            }
            T_BIC => data_op(OP_BIC, a, b, carry, cpsr),
            T_MVN => data_op(OP_MVN, a, b, carry, cpsr),
            // 0 = AND, 1 = EOR: same numbers as the ARM opcodes.
            _ => data_op(u32::from(code), a, b, carry, cpsr),
        };
        self.set_nzcv(flags);
        if !matches!(code, T_TST | T_CMP | T_CMN) {
            self.regs.r[rd] = result;
        }
    }

    /// Format 5: ADD/CMP/MOV with high registers, and BX. R15 reads as $+4.
    fn thumb_hi_reg(&mut self, bus: &mut Bus, op: u16) {
        let rd = low_reg(op, 0) | if op & 0x80 != 0 { 8 } else { 0 };
        let rs = low_reg(op, 3) | if op & 0x40 != 0 { 8 } else { 0 };
        let a = self.regs.r[rd];
        let b = self.regs.r[rs];
        self.prefetch(bus);
        match (op >> 8) & 3 {
            0 => self.set_reg(bus, rd, a.wrapping_add(b)),
            1 => {
                let (_, flags) = data_op(OP_CMP, a, b, false, self.regs.cpsr());
                self.set_nzcv(flags);
            }
            2 => self.set_reg(bus, rd, b),
            _ => {
                // BX: bit 0 selects the state. BX R15 goes to ARM at ($+4) AND NOT 2, which
                // `jump`'s forced word alignment produces.
                let cpsr = self.regs.cpsr();
                if b & 1 != 0 {
                    self.regs.set_cpsr(cpsr | FLAG_T);
                } else {
                    self.regs.set_cpsr(cpsr & !FLAG_T);
                }
                self.jump(bus, b);
            }
        }
    }

    /// Format 6: LDR Rd, [PC, #imm8*4], with PC = ($+4) AND NOT 2. 1S+1N+1I.
    fn thumb_pc_load(&mut self, bus: &mut Bus, op: u16) {
        let addr = (self.regs.r[PC] & !2).wrapping_add(u32::from(op & 0xFF) * 4);
        self.thumb_load(bus, low_reg(op, 8), addr, Load::Word);
    }

    /// Formats 7 and 8: transfers with a register offset.
    fn thumb_reg_offset(&mut self, bus: &mut Bus, op: u16) {
        let addr = self.regs.r[low_reg(op, 3)].wrapping_add(self.regs.r[low_reg(op, 6)]);
        let rd = low_reg(op, 0);
        let code = (op >> 10) & 3;
        if op & 0x0200 == 0 {
            // Format 7: STR, STRB, LDR, LDRB.
            match code {
                0 => self.thumb_store(bus, rd, addr, 4),
                1 => self.thumb_store(bus, rd, addr, 1),
                2 => self.thumb_load(bus, rd, addr, Load::Word),
                _ => self.thumb_load(bus, rd, addr, Load::Byte),
            }
        } else {
            // Format 8: STRH, LDSB, LDRH, LDSH.
            match code {
                0 => self.thumb_store(bus, rd, addr, 2),
                1 => self.thumb_load(bus, rd, addr, Load::SignedByte),
                2 => self.thumb_load(bus, rd, addr, Load::Half),
                _ => self.thumb_load(bus, rd, addr, Load::SignedHalf),
            }
        }
    }

    /// Format 9: STR/LDR/STRB/LDRB Rd, [Rb, #imm5] (word offsets are scaled by 4).
    fn thumb_imm_offset(&mut self, bus: &mut Bus, op: u16) {
        let imm = u32::from((op >> 6) & 0x1F);
        let base = self.regs.r[low_reg(op, 3)];
        let rd = low_reg(op, 0);
        match (op >> 11) & 3 {
            0 => self.thumb_store(bus, rd, base.wrapping_add(imm * 4), 4),
            1 => self.thumb_load(bus, rd, base.wrapping_add(imm * 4), Load::Word),
            2 => self.thumb_store(bus, rd, base.wrapping_add(imm), 1),
            _ => self.thumb_load(bus, rd, base.wrapping_add(imm), Load::Byte),
        }
    }

    /// Format 10: STRH/LDRH Rd, [Rb, #imm5*2].
    fn thumb_halfword(&mut self, bus: &mut Bus, op: u16) {
        let addr = self.regs.r[low_reg(op, 3)].wrapping_add(u32::from((op >> 6) & 0x1F) * 2);
        let rd = low_reg(op, 0);
        if op & 0x0800 == 0 {
            self.thumb_store(bus, rd, addr, 2);
        } else {
            self.thumb_load(bus, rd, addr, Load::Half);
        }
    }

    /// Format 11: STR/LDR Rd, [SP, #imm8*4].
    fn thumb_sp_relative(&mut self, bus: &mut Bus, op: u16) {
        let addr = self.regs.r[SP].wrapping_add(u32::from(op & 0xFF) * 4);
        let rd = low_reg(op, 8);
        if op & 0x0800 == 0 {
            self.thumb_store(bus, rd, addr, 4);
        } else {
            self.thumb_load(bus, rd, addr, Load::Word);
        }
    }

    /// Format 12: ADD Rd, PC|SP, #imm8*4 (PC = ($+4) AND NOT 2). 1S.
    fn thumb_load_address(&mut self, bus: &mut Bus, op: u16) {
        let imm = u32::from(op & 0xFF) * 4;
        let base = if op & 0x0800 == 0 {
            self.regs.r[PC] & !2
        } else {
            self.regs.r[SP]
        };
        self.prefetch(bus);
        self.regs.r[low_reg(op, 8)] = base.wrapping_add(imm);
    }

    /// 1011xxxx: format 13 (ADD SP, #+-imm) and format 14 (PUSH / POP).
    fn thumb_misc(&mut self, bus: &mut Bus, op: u16) {
        if op & 0x0F00 == 0 {
            let imm = u32::from(op & 0x7F) * 4;
            let sp = self.regs.r[SP];
            self.prefetch(bus);
            self.regs.r[SP] = if op & 0x80 != 0 {
                sp.wrapping_sub(imm)
            } else {
                sp.wrapping_add(imm)
            };
        } else if op & 0x0600 == 0x0400 {
            let pop = op & 0x0800 != 0;
            let mut rlist = op & 0xFF;
            if op & 0x0100 != 0 {
                rlist |= if pop { 1 << PC } else { 1 << LR };
            }
            // PUSH = STMDB SP!, POP = LDMIA SP!.
            self.block_transfer(bus, SP, rlist, !pop, pop, true, pop, false);
        } else {
            self.undefined(bus);
        }
    }

    /// Format 15: STMIA / LDMIA Rb!, {Rlist}.
    fn thumb_multiple(&mut self, bus: &mut Bus, op: u16) {
        let load = op & 0x0800 != 0;
        self.block_transfer(
            bus,
            low_reg(op, 8),
            op & 0xFF,
            false,
            true,
            true,
            load,
            false,
        );
    }

    /// Format 16 (and 17, SWI, in condition slot 0xF). Taken: 2S+1N, not taken: 1S.
    fn thumb_conditional_branch(&mut self, bus: &mut Bus, op: u16) {
        let cond = u32::from((op >> 8) & 0xF);
        match cond {
            0xF => self.swi(bus, op as u8), // the comment byte is the function number
            0xE => self.undefined(bus),
            _ => {
                let target = self.regs.r[PC].wrapping_add((op as u8 as i8 as i32 as u32) << 1);
                self.prefetch(bus);
                if self.condition_passed(cond) {
                    self.jump(bus, target);
                }
            }
        }
    }

    /// Format 18: B with an 11-bit offset. 2S+1N.
    fn thumb_branch(&mut self, bus: &mut Bus, op: u16) {
        let offset = ((u32::from(op) << 21) as i32 >> 20) as u32;
        let target = self.regs.r[PC].wrapping_add(offset);
        self.prefetch(bus);
        self.jump(bus, target);
    }

    /// Format 19, first half: LR = PC + (imm11 << 12), sign-extended. 1S.
    fn thumb_bl_high(&mut self, bus: &mut Bus, op: u16) {
        let offset = ((u32::from(op) << 21) as i32 >> 9) as u32;
        self.regs.r[LR] = self.regs.r[PC].wrapping_add(offset);
        self.prefetch(bus);
    }

    /// Format 19, second half: PC = LR + (imm11 << 1), LR = next instruction | 1. 2S+1N.
    fn thumb_bl_low(&mut self, bus: &mut Bus, op: u16) {
        let target = self.regs.r[LR].wrapping_add(u32::from(op & 0x7FF) << 1);
        let next = self.regs.r[PC].wrapping_sub(2);
        self.prefetch(bus);
        self.regs.r[LR] = next | 1;
        self.jump(bus, target);
    }

    /// Load into a low register: 1S+1N+1I.
    fn thumb_load(&mut self, bus: &mut Bus, rd: usize, addr: u32, kind: Load) {
        self.prefetch(bus);
        let v = self.load(bus, addr, kind, Access::N);
        bus.idle(1);
        self.data_done();
        self.regs.r[rd] = v;
    }

    /// Store a low register (`bytes` = 1, 2 or 4): 2N.
    fn thumb_store(&mut self, bus: &mut Bus, rd: usize, addr: u32, bytes: u32) {
        self.prefetch(bus);
        let v = self.regs.r[rd];
        match bytes {
            1 => bus.write8(addr, v as u8, Access::N),
            2 => bus.write16(addr, v as u16, Access::N),
            _ => bus.write32(addr, v, Access::N),
        }
        self.data_done();
    }
}
