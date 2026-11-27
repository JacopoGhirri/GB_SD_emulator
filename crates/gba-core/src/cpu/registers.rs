//! ARM7TDMI register file: 16 visible registers, the banked copies of each mode, CPSR and SPSRs.
//!
//! GBATEK "ARM CPU Register Set": R8-R12 are banked only for FIQ; R13 (SP) and R14 (LR) are banked
//! for every privileged mode except System, which shares the User registers; every exception mode
//! has its own SPSR, User and System have none.
//!
//! Design: `r` always holds the registers *as seen by the current mode*. A mode change copies
//! R8-R14 out to the old mode's bank and in from the new one. That keeps every ordinary register
//! read a plain array index, and mode changes are rare (exceptions, MSR, exception returns).

use crate::state::{StateError, StateReader, StateWriter};

// CPSR bits (GBATEK "ARM CPU Flags & Condition Field").
pub const FLAG_N: u32 = 1 << 31;
pub const FLAG_Z: u32 = 1 << 30;
pub const FLAG_C: u32 = 1 << 29;
pub const FLAG_V: u32 = 1 << 28;
/// IRQ disable.
pub const FLAG_I: u32 = 1 << 7;
/// FIQ disable.
pub const FLAG_F: u32 = 1 << 6;
/// Thumb state.
pub const FLAG_T: u32 = 1 << 5;
pub const MODE_MASK: u32 = 0x1F;

pub const MODE_USER: u32 = 0x10;
pub const MODE_FIQ: u32 = 0x11;
pub const MODE_IRQ: u32 = 0x12;
pub const MODE_SUPERVISOR: u32 = 0x13;
pub const MODE_ABORT: u32 = 0x17;
pub const MODE_UNDEFINED: u32 = 0x1B;
pub const MODE_SYSTEM: u32 = 0x1F;

pub const SP: usize = 13;
pub const LR: usize = 14;
pub const PC: usize = 15;

/// Which set of banked registers a mode uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bank {
    /// User and System.
    User = 0,
    Fiq = 1,
    Irq = 2,
    Supervisor = 3,
    Abort = 4,
    Undefined = 5,
}

const BANKS: usize = 6;

impl Bank {
    /// GBATEK says writing any other value into the mode bits "is not allowed" and does not say
    /// what the hardware does. Our choice (unverified): an illegal mode keeps its raw bits in
    /// CPSR and uses the User/System bank, with no SPSR.
    pub fn of_mode(mode: u32) -> Bank {
        match mode & MODE_MASK {
            MODE_FIQ => Bank::Fiq,
            MODE_IRQ => Bank::Irq,
            MODE_SUPERVISOR => Bank::Supervisor,
            MODE_ABORT => Bank::Abort,
            MODE_UNDEFINED => Bank::Undefined,
            _ => Bank::User,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Registers {
    /// R0-R15 of the current mode. R15 is the address of the next code fetch (see `cpu/mod.rs`).
    pub r: [u32; 16],
    cpsr: u32,
    /// R8-R12 of every mode other than FIQ, while FIQ is active (and vice versa below).
    r8_12_user: [u32; 5],
    r8_12_fiq: [u32; 5],
    /// R13, R14 per bank, valid for the banks that are *not* current.
    r13_14: [[u32; 2]; BANKS],
    /// SPSR per bank; index 0 (User/System) is unused.
    spsr: [u32; BANKS],
}

impl Default for Registers {
    fn default() -> Self {
        Self::new()
    }
}

impl Registers {
    /// Reset state: Supervisor mode, IRQ and FIQ disabled, ARM state (GBATEK "ARM CPU
    /// Exceptions", Reset).
    pub fn new() -> Registers {
        Registers {
            r: [0; 16],
            cpsr: MODE_SUPERVISOR | FLAG_I | FLAG_F,
            r8_12_user: [0; 5],
            r8_12_fiq: [0; 5],
            r13_14: [[0; 2]; BANKS],
            spsr: [0; BANKS],
        }
    }

    pub fn cpsr(&self) -> u32 {
        self.cpsr
    }

    pub fn mode(&self) -> u32 {
        self.cpsr & MODE_MASK
    }

    pub fn bank(&self) -> Bank {
        Bank::of_mode(self.cpsr)
    }

    pub fn thumb(&self) -> bool {
        self.cpsr & FLAG_T != 0
    }

    pub fn flag(&self, bit: u32) -> bool {
        self.cpsr & bit != 0
    }

    pub fn set_flag(&mut self, bit: u32, on: bool) {
        if on {
            self.cpsr |= bit;
        } else {
            self.cpsr &= !bit;
        }
    }

    /// Set N and Z from a result.
    pub fn set_nz(&mut self, result: u32) {
        self.set_flag(FLAG_N, result & 0x8000_0000 != 0);
        self.set_flag(FLAG_Z, result == 0);
    }

    /// Write the whole CPSR, switching register banks if the mode changes.
    pub fn set_cpsr(&mut self, value: u32) {
        let old = self.bank();
        let new = Bank::of_mode(value);
        if old != new {
            self.switch_bank(old, new);
        }
        self.cpsr = value;
    }

    /// True in every mode except User. (System is privileged.)
    pub fn privileged(&self) -> bool {
        self.mode() != MODE_USER
    }

    /// The SPSR of the current mode, or `None` in User/System (no SPSR exists there).
    pub fn spsr(&self) -> Option<u32> {
        match self.bank() {
            Bank::User => None,
            b => Some(self.spsr[b as usize]),
        }
    }

    /// Writes to the SPSR of User/System are ignored: there is no such register.
    pub fn set_spsr(&mut self, value: u32) {
        let b = self.bank();
        if b != Bank::User {
            self.spsr[b as usize] = value;
        }
    }

    /// Read a User-bank register while in any mode (LDM/STM with the S bit, "user bank transfer").
    pub fn user_reg(&self, n: usize) -> u32 {
        let bank = self.bank();
        match n {
            8..=12 if bank == Bank::Fiq => self.r8_12_user[n - 8],
            13 | 14 if bank != Bank::User => self.r13_14[Bank::User as usize][n - 13],
            _ => self.r[n],
        }
    }

    pub fn set_user_reg(&mut self, n: usize, value: u32) {
        let bank = self.bank();
        match n {
            8..=12 if bank == Bank::Fiq => self.r8_12_user[n - 8] = value,
            13 | 14 if bank != Bank::User => self.r13_14[Bank::User as usize][n - 13] = value,
            _ => self.r[n] = value,
        }
    }

    /// Set R13 of a given mode without switching to it (used to build the post-BIOS state).
    pub fn set_banked_sp(&mut self, mode: u32, value: u32) {
        let bank = Bank::of_mode(mode);
        if bank == self.bank() {
            self.r[SP] = value;
        } else {
            self.r13_14[bank as usize][0] = value;
        }
    }

    fn switch_bank(&mut self, old: Bank, new: Bank) {
        // Save the outgoing mode's private registers.
        self.r13_14[old as usize] = [self.r[13], self.r[14]];
        if old == Bank::Fiq {
            self.r8_12_fiq.copy_from_slice(&self.r[8..13]);
            self.r[8..13].copy_from_slice(&self.r8_12_user);
        }
        // Load the incoming mode's.
        if new == Bank::Fiq {
            self.r8_12_user.copy_from_slice(&self.r[8..13]);
            self.r[8..13].copy_from_slice(&self.r8_12_fiq);
        }
        [self.r[13], self.r[14]] = self.r13_14[new as usize];
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u32s(&self.r);
        w.u32(self.cpsr);
        w.u32s(&self.r8_12_user);
        w.u32s(&self.r8_12_fiq);
        for pair in &self.r13_14 {
            w.u32s(pair);
        }
        w.u32s(&self.spsr);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.u32s(&mut self.r)?;
        // Raw assignment: the banks in the state already match this CPSR.
        self.cpsr = r.u32()?;
        r.u32s(&mut self.r8_12_user)?;
        r.u32s(&mut self.r8_12_fiq)?;
        for pair in self.r13_14.iter_mut() {
            r.u32s(pair)?;
        }
        r.u32s(&mut self.spsr)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn in_mode(mode: u32) -> Registers {
        let mut r = Registers::new();
        r.set_cpsr(mode);
        r
    }

    #[test]
    fn reset_state_is_supervisor_arm_with_interrupts_off() {
        let r = Registers::new();
        assert_eq!(r.mode(), MODE_SUPERVISOR);
        assert!(r.flag(FLAG_I) && r.flag(FLAG_F));
        assert!(!r.thumb());
    }

    #[test]
    fn sp_and_lr_are_banked_per_mode_and_user_system_share() {
        let modes = [
            MODE_USER,
            MODE_FIQ,
            MODE_IRQ,
            MODE_SUPERVISOR,
            MODE_ABORT,
            MODE_UNDEFINED,
        ];
        let mut r = Registers::new();
        for (i, &m) in modes.iter().enumerate() {
            r.set_cpsr(m);
            r.r[SP] = 0x100 + i as u32;
            r.r[LR] = 0x200 + i as u32;
        }
        for (i, &m) in modes.iter().enumerate() {
            r.set_cpsr(m);
            assert_eq!(r.r[SP], 0x100 + i as u32, "SP in mode {m:#x}");
            assert_eq!(r.r[LR], 0x200 + i as u32, "LR in mode {m:#x}");
        }
        r.set_cpsr(MODE_SYSTEM);
        assert_eq!(r.r[SP], 0x100, "System shares User's SP");
    }

    #[test]
    fn r8_to_r12_are_banked_only_for_fiq() {
        let mut r = in_mode(MODE_SYSTEM);
        r.r[8] = 8;
        r.r[12] = 12;
        r.set_cpsr(MODE_FIQ);
        assert_eq!((r.r[8], r.r[12]), (0, 0));
        r.r[8] = 0x88;
        r.set_cpsr(MODE_IRQ);
        assert_eq!((r.r[8], r.r[12]), (8, 12), "IRQ sees the User R8-R12");
        r.set_cpsr(MODE_FIQ);
        assert_eq!(r.r[8], 0x88);
    }

    #[test]
    fn low_registers_and_pc_are_never_banked() {
        let mut r = in_mode(MODE_USER);
        r.r[0] = 1;
        r.r[7] = 7;
        r.r[PC] = 0x0800_0000;
        r.set_cpsr(MODE_FIQ);
        assert_eq!((r.r[0], r.r[7], r.r[PC]), (1, 7, 0x0800_0000));
    }

    #[test]
    fn spsr_exists_only_in_exception_modes() {
        let mut r = in_mode(MODE_IRQ);
        r.set_spsr(0x1234_5678);
        assert_eq!(r.spsr(), Some(0x1234_5678));
        r.set_cpsr(MODE_SUPERVISOR);
        assert_eq!(r.spsr(), Some(0));
        r.set_cpsr(MODE_SYSTEM);
        assert_eq!(r.spsr(), None);
        r.set_spsr(5); // ignored
        r.set_cpsr(MODE_IRQ);
        assert_eq!(r.spsr(), Some(0x1234_5678));
    }

    #[test]
    fn user_bank_access_from_privileged_modes() {
        let mut r = in_mode(MODE_USER);
        r.r[SP] = 0x3007F00;
        r.r[10] = 10;
        r.set_cpsr(MODE_FIQ);
        r.r[SP] = 0xF1F1;
        r.r[10] = 0xF10;
        assert_eq!(r.user_reg(SP), 0x3007F00);
        assert_eq!(r.user_reg(10), 10);
        r.set_user_reg(SP, 0x55);
        r.set_user_reg(10, 0x66);
        assert_eq!((r.r[SP], r.r[10]), (0xF1F1, 0xF10), "own bank untouched");
        r.set_cpsr(MODE_USER);
        assert_eq!((r.r[SP], r.r[10]), (0x55, 0x66));
    }

    #[test]
    fn t_bit_and_flags() {
        let mut r = in_mode(MODE_SYSTEM | FLAG_T);
        assert!(r.thumb());
        r.set_nz(0);
        assert!(r.flag(FLAG_Z) && !r.flag(FLAG_N));
        r.set_nz(0x8000_0000);
        assert!(!r.flag(FLAG_Z) && r.flag(FLAG_N));
        r.set_cpsr(r.cpsr() & !FLAG_T);
        assert!(!r.thumb());
    }

    #[test]
    fn illegal_mode_uses_user_bank_without_spsr() {
        let mut r = in_mode(MODE_SYSTEM);
        r.r[SP] = 0x77;
        r.set_cpsr(0x05);
        assert_eq!(r.mode(), 0x05);
        assert_eq!(r.r[SP], 0x77);
        assert_eq!(r.spsr(), None);
    }

    #[test]
    fn state_round_trip() {
        let mut r = in_mode(MODE_FIQ);
        for (i, reg) in r.r.iter_mut().enumerate() {
            *reg = i as u32 * 3;
        }
        r.set_spsr(0xABCD);
        r.set_user_reg(13, 0x999);
        let mut w = StateWriter::new();
        r.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut back = Registers::new();
        back.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(back, r);
    }
}
