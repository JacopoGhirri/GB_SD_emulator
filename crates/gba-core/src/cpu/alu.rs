//! Barrel shifter and arithmetic helpers shared by ARM and Thumb (GBATEK "ARM Opcodes: Data
//! Processing (ALU)").
//!
//! The shifter functions take the shift amount as the *effective* amount (0-255, the low byte of
//! Rs for register shifts). The immediate-shift special cases (LSR#0 = LSR#32, ASR#0 = ASR#32,
//! ROR#0 = RRX) are decoded by [`shift_imm`] before reaching them.

pub const SHIFT_LSL: u32 = 0;
pub const SHIFT_LSR: u32 = 1;
pub const SHIFT_ASR: u32 = 2;
pub const SHIFT_ROR: u32 = 3;

/// Result and carry-out of a shift. A shift by 0 returns the carry-in unchanged.
pub fn lsl(v: u32, amount: u32, carry: bool) -> (u32, bool) {
    match amount {
        0 => (v, carry),
        1..=31 => (v << amount, (v >> (32 - amount)) & 1 != 0),
        32 => (0, v & 1 != 0),
        _ => (0, false),
    }
}

pub fn lsr(v: u32, amount: u32, carry: bool) -> (u32, bool) {
    match amount {
        0 => (v, carry),
        1..=31 => (v >> amount, (v >> (amount - 1)) & 1 != 0),
        32 => (0, v >> 31 != 0),
        _ => (0, false),
    }
}

pub fn asr(v: u32, amount: u32, carry: bool) -> (u32, bool) {
    match amount {
        0 => (v, carry),
        1..=31 => (((v as i32) >> amount) as u32, (v >> (amount - 1)) & 1 != 0),
        // 32 and above: every bit becomes the sign bit, and so does the carry.
        _ => (((v as i32) >> 31) as u32, v >> 31 != 0),
    }
}

pub fn ror(v: u32, amount: u32, carry: bool) -> (u32, bool) {
    if amount == 0 {
        return (v, carry);
    }
    // Rotating by a multiple of 32 leaves the value, but the carry is still bit 31.
    let r = v.rotate_right(amount & 31);
    (r, r >> 31 != 0)
}

/// RRX: rotate right by one through the carry.
pub fn rrx(v: u32, carry: bool) -> (u32, bool) {
    ((v >> 1) | (u32::from(carry) << 31), v & 1 != 0)
}

/// Shift by a register (amount = low byte of Rs).
pub fn shift_reg(kind: u32, v: u32, amount: u32, carry: bool) -> (u32, bool) {
    match kind {
        SHIFT_LSL => lsl(v, amount, carry),
        SHIFT_LSR => lsr(v, amount, carry),
        SHIFT_ASR => asr(v, amount, carry),
        _ => ror(v, amount, carry),
    }
}

/// Shift by a 5-bit immediate, with the zero-amount special cases.
pub fn shift_imm(kind: u32, v: u32, amount: u32, carry: bool) -> (u32, bool) {
    match (kind, amount) {
        (SHIFT_LSL, _) => lsl(v, amount, carry),
        (SHIFT_LSR, 0) => lsr(v, 32, carry),
        (SHIFT_ASR, 0) => asr(v, 32, carry),
        (SHIFT_ROR, 0) => rrx(v, carry),
        _ => shift_reg(kind, v, amount, carry),
    }
}

/// a + b + carry_in; returns (result, carry out, signed overflow).
pub fn add(a: u32, b: u32, carry_in: bool) -> (u32, bool, bool) {
    let wide = u64::from(a) + u64::from(b) + u64::from(carry_in);
    let r = wide as u32;
    let overflow = (!(a ^ b) & (a ^ r)) >> 31 != 0;
    (r, wide >> 32 != 0, overflow)
}

/// a - b - (1 - carry_in). ARM's carry after a subtraction is NOT borrow.
pub fn sub(a: u32, b: u32, carry_in: bool) -> (u32, bool, bool) {
    add(a, !b, carry_in)
}

// Condition-flag bits, same positions as in the CPSR.
const N: u32 = 1 << 31;
const Z: u32 = 1 << 30;
const C: u32 = 1 << 29;
const V: u32 = 1 << 28;
pub const NZCV_MASK: u32 = N | Z | C | V;

/// Data-processing opcodes (bits 24-21 of an ARM ALU instruction).
pub const OP_AND: u32 = 0x0;
pub const OP_EOR: u32 = 0x1;
pub const OP_SUB: u32 = 0x2;
pub const OP_RSB: u32 = 0x3;
pub const OP_ADD: u32 = 0x4;
pub const OP_ADC: u32 = 0x5;
pub const OP_SBC: u32 = 0x6;
pub const OP_RSC: u32 = 0x7;
pub const OP_TST: u32 = 0x8;
pub const OP_TEQ: u32 = 0x9;
pub const OP_CMP: u32 = 0xA;
pub const OP_CMN: u32 = 0xB;
pub const OP_ORR: u32 = 0xC;
pub const OP_MOV: u32 = 0xD;
pub const OP_BIC: u32 = 0xE;
pub const OP_MVN: u32 = 0xF;

/// TST, TEQ, CMP, CMN only set flags.
pub fn op_writes_result(op: u32) -> bool {
    !(OP_TST..=OP_CMN).contains(&op)
}

/// One of the 16 ALU operations. `flags` holds the current NZCV (CPSR bit positions),
/// `shifter_carry` the carry-out of operand 2. Returns the result and the NZCV the operation
/// would set (logical ops: C from the shifter, V unchanged; arithmetic: C and V from the adder).
pub fn data_op(op: u32, rn: u32, op2: u32, shifter_carry: bool, flags: u32) -> (u32, u32) {
    let c_in = flags & C != 0;
    let logical = |r: u32| (r, nz(r) | if shifter_carry { C } else { 0 } | (flags & V));
    let arith =
        |(r, c, v): (u32, bool, bool)| (r, nz(r) | if c { C } else { 0 } | if v { V } else { 0 });
    match op {
        OP_AND | OP_TST => logical(rn & op2),
        OP_EOR | OP_TEQ => logical(rn ^ op2),
        OP_SUB | OP_CMP => arith(sub(rn, op2, true)),
        OP_RSB => arith(sub(op2, rn, true)),
        OP_ADD | OP_CMN => arith(add(rn, op2, false)),
        OP_ADC => arith(add(rn, op2, c_in)),
        OP_SBC => arith(sub(rn, op2, c_in)),
        OP_RSC => arith(sub(op2, rn, c_in)),
        OP_ORR => logical(rn | op2),
        OP_MOV => logical(op2),
        OP_BIC => logical(rn & !op2),
        _ => logical(!op2),
    }
}

fn nz(r: u32) -> u32 {
    (r & N) | if r == 0 { Z } else { 0 }
}

/// Number of internal cycles (m) a multiply spends, from the multiplier operand Rs
/// (GBATEK "ARM Opcodes: Multiply"): m=1 if bits 31-8 are all zero (or all one when `signed`),
/// 2 for bits 31-16, 3 for bits 31-24, 4 otherwise.
pub fn multiply_cycles(rs: u32, signed: bool) -> u32 {
    let all = |mask: u32| rs & mask == 0 || (signed && rs & mask == mask);
    if all(0xFFFF_FF00) {
        1
    } else if all(0xFFFF_0000) {
        2
    } else if all(0xFF00_0000) {
        3
    } else {
        4
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Values that exercise every carry/overflow boundary.
    const EDGES: [u32; 14] = [
        0,
        1,
        2,
        0x7F,
        0x80,
        0xFF,
        0x7FFF_FFFF,
        0x8000_0000,
        0x8000_0001,
        0xFFFF_FFFE,
        0xFFFF_FFFF,
        0x1234_5678,
        0xEDCB_A987,
        0x0001_0000,
    ];

    /// A dense operand set: the edges plus a deterministic pseudo-random spread.
    fn operands() -> Vec<u32> {
        let mut v = EDGES.to_vec();
        let mut x = 0x2545_F491u32;
        for _ in 0..50 {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            v.push(x);
        }
        v
    }

    /// Slow, obviously-correct reference: shift through a 64-bit window one bit at a time.
    fn ref_shift(kind: u32, v: u32, amount: u32, carry: bool) -> (u32, bool) {
        let (mut r, mut c) = (v, carry);
        for _ in 0..amount {
            match kind {
                SHIFT_LSL => {
                    c = r >> 31 != 0;
                    r <<= 1;
                }
                SHIFT_LSR => {
                    c = r & 1 != 0;
                    r >>= 1;
                }
                SHIFT_ASR => {
                    c = r & 1 != 0;
                    r = ((r as i32) >> 1) as u32;
                }
                _ => {
                    c = r & 1 != 0;
                    r = r.rotate_right(1);
                }
            }
        }
        (r, c)
    }

    #[test]
    fn register_shifts_match_bit_by_bit_reference() {
        for v in operands() {
            for amount in (0..=40).chain([63, 64, 65, 96, 128, 255]) {
                for kind in 0..4 {
                    for carry in [false, true] {
                        assert_eq!(
                            shift_reg(kind, v, amount, carry),
                            ref_shift(kind, v, amount, carry),
                            "kind {kind} v {v:#x} amount {amount} carry {carry}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn immediate_zero_amount_special_cases() {
        let v = 0x8000_0001;
        assert_eq!(shift_imm(SHIFT_LSL, v, 0, true), (v, true), "LSL#0 keeps C");
        assert_eq!(
            shift_imm(SHIFT_LSR, v, 0, false),
            (0, true),
            "LSR#0 = LSR#32"
        );
        assert_eq!(
            shift_imm(SHIFT_ASR, v, 0, false),
            (0xFFFF_FFFF, true),
            "ASR#0 = ASR#32"
        );
        assert_eq!(
            shift_imm(SHIFT_ROR, v, 0, true),
            (0xC000_0000, true),
            "ROR#0 = RRX"
        );
        assert_eq!(shift_imm(SHIFT_ROR, 2, 0, false), (1, false));
        for amount in 1..32 {
            for kind in 0..4 {
                assert_eq!(
                    shift_imm(kind, v, amount, false),
                    ref_shift(kind, v, amount, false)
                );
            }
        }
    }

    #[test]
    fn add_and_sub_match_wide_reference() {
        for a in operands() {
            for b in operands() {
                for c in [false, true] {
                    let wide = i128::from(a) + i128::from(b) + i128::from(c);
                    let signed = i128::from(a as i32) + i128::from(b as i32) + i128::from(c);
                    let (r, co, v) = add(a, b, c);
                    assert_eq!(r, wide as u32);
                    assert_eq!(co, wide > 0xFFFF_FFFF, "add carry {a:#x} {b:#x} {c}");
                    assert_eq!(v, signed != i128::from(r as i32), "add overflow");

                    // SUB/SBC: a - b - !c; carry = no borrow.
                    let wide = i128::from(a) - i128::from(b) - i128::from(!c);
                    let signed = i128::from(a as i32) - i128::from(b as i32) - i128::from(!c);
                    let (r, co, v) = sub(a, b, c);
                    assert_eq!(r, wide as u32);
                    assert_eq!(co, wide >= 0, "sub carry {a:#x} {b:#x} {c}");
                    assert_eq!(v, signed != i128::from(r as i32), "sub overflow");
                }
            }
        }
    }

    /// Reference for all 16 operations written from the GBATEK opcode table with i128 maths.
    fn ref_data_op(op: u32, a: u32, b: u32, sc: bool, flags: u32) -> (u32, u32) {
        let c = i128::from(flags & C != 0);
        let (ua, ub) = (i128::from(a), i128::from(b));
        let (sa, sb) = (i128::from(a as i32), i128::from(b as i32));
        // (unsigned result, signed result, carry rule) for the arithmetic ops.
        let arith = |u: i128, s: i128, is_add: bool| {
            let r = u as u32;
            let carry = if is_add { u > 0xFFFF_FFFF } else { u >= 0 };
            let ovf = s != i128::from(r as i32);
            let mut f = 0;
            if r >> 31 == 1 {
                f |= N;
            }
            if r == 0 {
                f |= Z;
            }
            if carry {
                f |= C;
            }
            if ovf {
                f |= V;
            }
            (r, f)
        };
        let logical = |r: u32| {
            let mut f = flags & V;
            if r >> 31 == 1 {
                f |= N;
            }
            if r == 0 {
                f |= Z;
            }
            if sc {
                f |= C;
            }
            (r, f)
        };
        match op {
            0x0 | 0x8 => logical(a & b),
            0x1 | 0x9 => logical(a ^ b),
            0x2 | 0xA => arith(ua - ub, sa - sb, false),
            0x3 => arith(ub - ua, sb - sa, false),
            0x4 | 0xB => arith(ua + ub, sa + sb, true),
            0x5 => arith(ua + ub + c, sa + sb + c, true),
            0x6 => arith(ua - ub - (1 - c), sa - sb - (1 - c), false),
            0x7 => arith(ub - ua - (1 - c), sb - sa - (1 - c), false),
            0xC => logical(a | b),
            0xD => logical(b),
            0xE => logical(a & !b),
            _ => logical(!b),
        }
    }

    #[test]
    fn all_sixteen_operations_match_the_reference() {
        let ops = operands();
        for op in 0..16 {
            for &a in &ops {
                for &b in &ops {
                    for flags in [0, C, V, N | Z | C | V] {
                        for sc in [false, true] {
                            assert_eq!(
                                data_op(op, a, b, sc, flags),
                                ref_data_op(op, a, b, sc, flags),
                                "op {op:#x} a {a:#x} b {b:#x} flags {flags:#x} sc {sc}"
                            );
                        }
                    }
                }
            }
        }
        assert!(!op_writes_result(OP_CMP) && op_writes_result(OP_MVN));
    }

    #[test]
    fn multiply_cycle_count_follows_the_multiplier_magnitude() {
        assert_eq!(multiply_cycles(0, false), 1);
        assert_eq!(multiply_cycles(0xFF, false), 1);
        assert_eq!(multiply_cycles(0x100, false), 2);
        assert_eq!(multiply_cycles(0xFFFF, false), 2);
        assert_eq!(multiply_cycles(0x10000, false), 3);
        assert_eq!(multiply_cycles(0x0100_0000, false), 4);
        assert_eq!(
            multiply_cycles(0xFFFF_FFFF, false),
            4,
            "unsigned: ones count"
        );
        assert_eq!(multiply_cycles(0xFFFF_FFFF, true), 1, "signed: all ones");
        assert_eq!(multiply_cycles(0xFFFF_8000, true), 2);
        assert_eq!(multiply_cycles(0xFF80_0000, true), 3);
    }
}
