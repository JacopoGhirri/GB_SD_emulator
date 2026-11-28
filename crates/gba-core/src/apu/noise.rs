//! Noise channel 4 (GBATEK "GBA Sound Channel 4 - Noise").
//!
//! Adapted from the Game Boy core (`gb-core/src/apu/noise.rs`). GBATEK: frequency =
//! 524288 Hz / r / 2^(s+1), r = 0 counting as 0.5. One LFSR step therefore takes
//! 16777216 / 524288 = 32 cycles times r times 2^(s+1); written as the Game Boy's divisor table
//! (8, 16, 32, ... T-cycles at 4.19 MHz, shifted by s) times 4. The LFSR is 15 or 7 bits wide
//! (SOUND4CNT_H bit 3) and restarts at all ones. GBATEK describes the same sequence with a
//! right shift and XOR 6000h / 60h.

use super::common::{envelope_dac_on, Envelope, LengthCounter};

/// Divisor codes 0..=7 in GBA cycles: the Game Boy's 8, 16, 32, 48, ... 112 T-cycles times 4.
const DIVISORS: [u32; 8] = [32, 64, 128, 192, 256, 320, 384, 448];

#[derive(Debug, Clone)]
pub struct Noise {
    pub on: bool,
    dac: bool,
    /// SOUND4CNT_H low byte (NR43): divisor code, width, shift clock.
    nr43: u8,
    lfsr: u16,
    /// Cycles until the next LFSR step (always >= 1; u32::MAX when stopped).
    timer: u32,
    pub len: LengthCounter,
    env: Envelope,
}

impl Default for Noise {
    fn default() -> Noise {
        Noise::new()
    }
}

impl Noise {
    pub fn new() -> Noise {
        Noise {
            on: false,
            dac: false,
            nr43: 0,
            lfsr: 0x7FFF,
            timer: DIVISORS[0],
            len: LengthCounter::default(),
            env: Envelope::default(),
        }
    }

    pub fn power_off(&mut self) {
        *self = Noise::new();
    }

    /// Shift clocks 14 and 15 stop the LFSR on the Game Boy (Pan Docs NR43; GBATEK lists s up
    /// to 0Dh as useful; unverified on the GBA).
    fn period(&self) -> Option<u32> {
        let shift = self.nr43 >> 4;
        (shift < 14).then(|| DIVISORS[usize::from(self.nr43 & 7)] << shift)
    }

    /// Register byte write; `reg` is 1..=4 for NR41..NR44.
    pub fn write(&mut self, reg: u8, value: u8, next_step_odd: bool) {
        match reg {
            1 => self.len.counter = 64 - u16::from(value & 0x3F),
            2 => {
                self.env.write(value);
                self.dac = envelope_dac_on(value);
                if !self.dac {
                    self.on = false;
                }
            }
            3 => self.nr43 = value,
            4 => {
                if self.len.set_enabled(value & 0x40 != 0, next_step_odd) {
                    self.on = false;
                }
                if value & 0x80 != 0 {
                    self.on = self.dac;
                    self.len.trigger(64, next_step_odd);
                    self.env.trigger();
                    self.lfsr = 0x7FFF;
                    self.timer = self.period().unwrap_or(u32::MAX);
                }
            }
            _ => {}
        }
    }

    pub fn clock_length(&mut self) {
        if self.len.clock() {
            self.on = false;
        }
    }

    pub fn clock_envelope(&mut self) {
        self.env.clock();
    }

    /// Advance `cycles` system cycles.
    pub fn advance(&mut self, mut cycles: u32) {
        while cycles >= self.timer {
            cycles -= self.timer;
            let Some(period) = self.period() else {
                self.timer = u32::MAX;
                return;
            };
            self.timer = period;
            let feedback = (self.lfsr ^ (self.lfsr >> 1)) & 1;
            self.lfsr = (self.lfsr >> 1) | (feedback << 14);
            if self.nr43 & 0x08 != 0 {
                // 7-bit mode: the feedback bit is also copied into bit 6.
                self.lfsr = (self.lfsr & !0x40) | (feedback << 6);
            }
        }
        if self.timer != u32::MAX {
            self.timer -= cycles;
        }
    }

    /// Signed output: +volume or -volume by the LFSR's low bit, 0 when off.
    pub fn output(&self) -> i32 {
        if !self.on {
            return 0;
        }
        let volume = i32::from(self.env.volume);
        if self.lfsr & 1 == 0 {
            volume
        } else {
            -volume
        }
    }
}

impl Noise {
    /// Save-state support (see `crate::state`).
    pub fn save_state(&self, w: &mut crate::state::StateWriter) {
        w.bool(self.on);
        w.bool(self.dac);
        w.u8(self.nr43);
        w.u16(self.lfsr);
        w.u32(self.timer);
        self.len.save_state(w);
        self.env.save_state(w);
    }

    pub fn load_state(
        &mut self,
        r: &mut crate::state::StateReader,
    ) -> Result<(), crate::state::StateError> {
        self.on = r.bool()?;
        self.dac = r.bool()?;
        self.nr43 = r.u8()?;
        self.lfsr = r.u16()? & 0x7FFF;
        self.timer = r.u32()?.max(1);
        self.len.load_state(r)?;
        self.env.load_state(r)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing(nr43: u8) -> Noise {
        let mut ch = Noise::new();
        ch.write(2, 0xF0, false);
        ch.write(3, nr43, false);
        ch.write(4, 0x80, false);
        ch
    }

    /// The sequence repeats after 2^width - 1 steps (GBATEK: 7Fh or 7FFFh).
    fn sequence_period(nr43: u8) -> usize {
        let mut ch = playing(nr43);
        let step = ch.period().unwrap();
        // Skip into the cycle first (the 7-bit register needs a few steps to settle).
        for _ in 0..200 {
            ch.advance(step);
        }
        let start = ch.lfsr & 0x7F;
        let start_full = ch.lfsr;
        for n in 1..=40_000 {
            ch.advance(step);
            let same = if nr43 & 0x08 != 0 {
                ch.lfsr & 0x7F == start
            } else {
                ch.lfsr == start_full
            };
            if same {
                return n;
            }
        }
        0
    }

    #[test]
    fn lfsr_widths_repeat_after_127_and_32767_steps() {
        assert_eq!(sequence_period(0x08), 127);
        assert_eq!(sequence_period(0x00), 32767);
    }

    #[test]
    fn period_follows_the_gbatek_formula() {
        // r = 0 (0.5), s = 0: 524288 * 2 / 2 Hz -> 16777216 / 524288 = 32 cycles.
        assert_eq!(playing(0x00).period(), Some(32));
        // r = 3, s = 2: 524288 / 3 / 8 Hz -> 32 * 3 * 8 = 768 cycles.
        assert_eq!(playing(0x23).period(), Some(768));
        assert_eq!(playing(0xE0).period(), None, "shift 14 stops the LFSR");
    }

    #[test]
    fn stopped_lfsr_holds_its_output() {
        let mut ch = playing(0xF0);
        let before = ch.output();
        ch.advance(1_000_000);
        assert_eq!(ch.output(), before);
    }
}
