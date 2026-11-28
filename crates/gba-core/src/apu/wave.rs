//! Wave channel 3 (GBATEK "GBA Sound Channel 3 - Wave Output").
//!
//! Adapted from the Game Boy core (`gb-core/src/apu/wave.rs`) with the GBA differences GBATEK
//! lists: two banks of 32 4-bit digits; SOUND3CNT_L bit 6 selects the bank that *plays* while the
//! CPU reads and writes the *other* one; bit 5 plays both banks as 64 digits; SOUND3CNT_H bit 15
//! forces 75 % volume. The DMG's wave-RAM access quirks are not part of it (GBATEK does not list
//! them for the GBA, and the CPU never touches the playing bank).
//!
//! Timing: GBATEK gives 2097152 / (2048 - n) digits per second, so a digit lasts
//! 16777216 / 2097152 = 8 cycles per unit of (2048 - n).

use super::common::LengthCounter;

const CYCLES_PER_DIGIT_UNIT: u32 = 8;
/// Bytes per bank (32 digits).
pub const BANK_BYTES: usize = 16;
const DIGITS_PER_BANK: u8 = 32;

#[derive(Debug, Clone)]
pub struct Wave {
    pub on: bool,
    dac: bool,
    /// SOUND3CNT_L bit 5: 64 digits (both banks) instead of 32.
    two_banks: bool,
    /// SOUND3CNT_L bit 6: the bank that plays (0 or 1).
    bank: u8,
    volume_code: u8,
    force_75: bool,
    freq: u16,
    /// Cycles until the next digit (always >= 1).
    timer: u32,
    /// Index of the digit being played, 0..32 or 0..64.
    pos: u8,
    sample: u8,
    pub len: LengthCounter,
    /// Bank 0 then bank 1.
    ram: [u8; 2 * BANK_BYTES],
}

impl Default for Wave {
    fn default() -> Wave {
        Wave::new()
    }
}

impl Wave {
    pub fn new() -> Wave {
        Wave {
            on: false,
            dac: false,
            two_banks: false,
            bank: 0,
            volume_code: 0,
            force_75: false,
            freq: 0,
            timer: CYCLES_PER_DIGIT_UNIT,
            pos: 0,
            sample: 0,
            len: LengthCounter::default(),
            ram: [0; 2 * BANK_BYTES],
        }
    }

    /// Master disable: the registers reset, wave RAM is kept (GBATEK lists only 4000060h-81h,
    /// and wave RAM is at 4000090h).
    pub fn power_off(&mut self) {
        let ram = self.ram;
        *self = Wave::new();
        self.ram = ram;
    }

    fn period(&self) -> u32 {
        (2048 - u32::from(self.freq)) * CYCLES_PER_DIGIT_UNIT
    }

    /// The bank the CPU sees: the one *not* selected for playback (GBATEK).
    fn cpu_bank_offset(&self) -> usize {
        usize::from(self.bank ^ 1) * BANK_BYTES
    }

    pub fn read_ram(&self, index: usize) -> u8 {
        self.ram[self.cpu_bank_offset() + index % BANK_BYTES]
    }

    pub fn write_ram(&mut self, index: usize, value: u8) {
        let base = self.cpu_bank_offset();
        self.ram[base + index % BANK_BYTES] = value;
    }

    /// Register byte write; `reg` is 0..=4 for NR30..NR34. NR30 (SOUND3CNT_L low byte) carries
    /// the GBA bank bits 5-6; NR32 (SOUND3CNT_H high byte) the volume in bits 5-6 and the
    /// force-75 % flag in bit 7.
    pub fn write(&mut self, reg: u8, value: u8, next_step_odd: bool) {
        match reg {
            0 => {
                self.two_banks = value & 0x20 != 0;
                self.bank = (value >> 6) & 1;
                self.dac = value & 0x80 != 0;
                if !self.dac {
                    self.on = false;
                }
            }
            1 => self.len.counter = 256 - u16::from(value),
            2 => {
                self.volume_code = (value >> 5) & 3;
                self.force_75 = value & 0x80 != 0;
            }
            3 => self.freq = (self.freq & 0x700) | u16::from(value),
            _ => {
                self.freq = (self.freq & 0x0FF) | (u16::from(value & 7) << 8);
                if self.len.set_enabled(value & 0x40 != 0, next_step_odd) {
                    self.on = false;
                }
                if value & 0x80 != 0 {
                    self.on = self.dac;
                    self.len.trigger(256, next_step_odd);
                    self.timer = self.period();
                    self.pos = 0;
                }
            }
        }
    }

    pub fn clock_length(&mut self) {
        if self.len.clock() {
            self.on = false;
        }
    }

    /// Advance `cycles` system cycles. Playback starts at the selected bank; in 64-digit mode
    /// the other bank follows (GBATEK; the order is unverified).
    pub fn advance(&mut self, mut cycles: u32) {
        while cycles >= self.timer {
            cycles -= self.timer;
            self.timer = self.period();
            let digits = if self.two_banks {
                2 * DIGITS_PER_BANK
            } else {
                DIGITS_PER_BANK
            };
            self.pos = (self.pos + 1) % digits;
            let bank = (self.bank + self.pos / DIGITS_PER_BANK) & 1;
            let digit = self.pos % DIGITS_PER_BANK;
            let byte = self.ram[usize::from(bank) * BANK_BYTES + usize::from(digit / 2)];
            // The high nibble plays first (GBATEK).
            self.sample = if digit & 1 == 0 {
                byte >> 4
            } else {
                byte & 0xF
            };
        }
        self.timer -= cycles;
    }

    /// Signed output in quarter steps of the 4-bit digit: the digit centred to -15..15, times
    /// 4 at 100 %, 3 at the forced 75 %, 2 at 50 %, 1 at 25 %. (Square and noise use the same
    /// scale, see `Apu::mix`.)
    pub fn output_quarters(&self) -> i32 {
        if !self.on {
            return 0;
        }
        let centred = 2 * i32::from(self.sample) - 15;
        let quarters = if self.force_75 {
            3
        } else {
            match self.volume_code {
                0 => 0,
                1 => 4,
                2 => 2,
                _ => 1,
            }
        };
        centred * quarters
    }
}

impl Wave {
    /// Save-state support (see `crate::state`). Includes both wave RAM banks.
    pub fn save_state(&self, w: &mut crate::state::StateWriter) {
        w.bool(self.on);
        w.bool(self.dac);
        w.bool(self.two_banks);
        w.u8(self.bank);
        w.u8(self.volume_code);
        w.bool(self.force_75);
        w.u16(self.freq);
        w.u32(self.timer);
        w.u8(self.pos);
        w.u8(self.sample);
        self.len.save_state(w);
        w.bytes(&self.ram);
    }

    pub fn load_state(
        &mut self,
        r: &mut crate::state::StateReader,
    ) -> Result<(), crate::state::StateError> {
        self.on = r.bool()?;
        self.dac = r.bool()?;
        self.two_banks = r.bool()?;
        self.bank = r.u8()? & 1;
        self.volume_code = r.u8()? & 3;
        self.force_75 = r.bool()?;
        self.freq = r.u16()? & 0x7FF;
        self.timer = (r.u32()? & 0x7FFF).max(1);
        self.pos = r.u8()? % (2 * DIGITS_PER_BANK);
        self.sample = r.u8()? & 0x0F;
        self.len.load_state(r)?;
        r.bytes(&mut self.ram)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digits_played(ch: &mut Wave, n: usize) -> Vec<u8> {
        let step = ch.period();
        (0..n)
            .map(|_| {
                ch.advance(step);
                ch.sample
            })
            .collect()
    }

    fn start(ch: &mut Wave, nr30: u8) {
        ch.write(0, nr30, false);
        ch.write(2, 0x20, false); // 100 %
        ch.write(3, 0xFF, false);
        ch.write(4, 0x87, false); // freq 0x7FF: 8 cycles per digit
    }

    #[test]
    fn cpu_writes_the_bank_that_does_not_play() {
        let mut ch = Wave::new();
        // Select bank 1 for playback: the CPU now fills bank 0.
        ch.write(0, 0x40, false);
        for i in 0..BANK_BYTES {
            ch.write_ram(i, 0x11);
        }
        // Select bank 0: the CPU fills bank 1.
        ch.write(0, 0x00, false);
        for i in 0..BANK_BYTES {
            ch.write_ram(i, 0x22);
        }
        assert_eq!(ch.read_ram(0), 0x22);
        start(&mut ch, 0x80); // play bank 0
        assert!(digits_played(&mut ch, 32).iter().all(|&d| d == 1));
    }

    #[test]
    fn sixty_four_digit_mode_plays_both_banks() {
        let mut ch = Wave::new();
        ch.write(0, 0x40, false); // CPU -> bank 0
        for i in 0..BANK_BYTES {
            ch.write_ram(i, 0x33);
        }
        ch.write(0, 0x00, false); // CPU -> bank 1
        for i in 0..BANK_BYTES {
            ch.write_ram(i, 0x44);
        }
        start(&mut ch, 0x80 | 0x20); // play bank 0 first, 64 digits
        let d = digits_played(&mut ch, 64);
        // Digit 0 is played last (the position advances before each fetch).
        assert!(d[..31].iter().all(|&x| x == 3), "{d:?}");
        assert!(d[31..63].iter().all(|&x| x == 4), "{d:?}");
        assert_eq!(d[63], 3);
    }

    #[test]
    fn high_nibble_plays_first() {
        let mut ch = Wave::new();
        ch.write(0, 0x40, false);
        ch.write_ram(0, 0x5A);
        start(&mut ch, 0x80);
        let d = digits_played(&mut ch, 32);
        // Position 1 (the low nibble of byte 0) comes first, position 0 last.
        assert_eq!(d[0], 0xA);
        assert_eq!(d[31], 0x5);
    }

    #[test]
    fn volume_codes_and_forced_75_percent() {
        let mut ch = Wave::new();
        ch.write(0, 0x40, false);
        for i in 0..BANK_BYTES {
            ch.write_ram(i, 0xFF);
        }
        start(&mut ch, 0x80);
        ch.advance(8);
        let full = ch.output_quarters();
        assert_eq!(full, 15 * 4);
        ch.write(2, 0x40, false);
        assert_eq!(ch.output_quarters(), 15 * 2);
        ch.write(2, 0x60, false);
        assert_eq!(ch.output_quarters(), 15);
        ch.write(2, 0x00, false);
        assert_eq!(ch.output_quarters(), 0);
        ch.write(2, 0x80, false);
        assert_eq!(ch.output_quarters(), 15 * 3);
    }

    #[test]
    fn digit_rate_is_8_cycles_per_unit() {
        let mut ch = Wave::new();
        start(&mut ch, 0x80);
        ch.write(3, 0x00, false);
        ch.write(4, 0x87, false); // freq 0x700: 256 units -> 2048 cycles per digit
        let before = ch.pos;
        ch.advance(2047);
        assert_eq!(ch.pos, before);
        ch.advance(1);
        assert_eq!(ch.pos, before + 1);
    }
}
