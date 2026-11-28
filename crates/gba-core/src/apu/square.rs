//! Square channels 1 (with frequency sweep) and 2 (GBATEK "GBA Sound Channel 1 - Tone & Sweep",
//! "GBA Sound Channel 2 - Tone").
//!
//! Adapted from the Game Boy core (`gb-core/src/apu/square.rs`). The channel logic is the CGB's;
//! the register bytes arrive here in the Game Boy NRx0-NRx4 order (the APU splits the GBA's
//! 16-bit registers, see `apu/mod.rs`). The GBA difference is the clock: 16.78 MHz instead of
//! 4.19 MHz, so the timer periods are 4 times longer in cycles. GBATEK gives the tone frequency
//! as 131072 / (2048 - n) Hz with 8 duty steps per period: 16777216 / 131072 / 8 = 16 cycles per
//! step and unit of (2048 - n).

use super::common::{envelope_dac_on, Envelope, LengthCounter};

/// Duty waveforms in time order, MSB first (GBATEK: 12.5 %, 25 %, 50 %, 75 %).
const DUTY: [u8; 4] = [0b0000_0001, 0b0000_0011, 0b0000_1111, 0b1111_1100];

/// Cycles per duty step per unit of (2048 - frequency).
const CYCLES_PER_STEP_UNIT: u32 = 16;

#[derive(Debug, Clone)]
pub struct Square {
    has_sweep: bool,
    pub on: bool,
    dac: bool,
    duty: u8,
    pos: u8,
    /// Cycles until the duty position advances (always >= 1).
    timer: u32,
    freq: u16,
    pub len: LengthCounter,
    env: Envelope,
    sweep_period: u8,
    sweep_negate: bool,
    sweep_shift: u8,
    sweep_timer: u8,
    shadow: u16,
    sweep_enabled: bool,
    /// A sweep calculation was done in negate mode since the last trigger.
    negate_used: bool,
}

impl Square {
    pub fn new(has_sweep: bool) -> Square {
        Square {
            has_sweep,
            on: false,
            dac: false,
            duty: 0,
            pos: 0,
            timer: CYCLES_PER_STEP_UNIT,
            freq: 0,
            len: LengthCounter::default(),
            env: Envelope::default(),
            sweep_period: 0,
            sweep_negate: false,
            sweep_shift: 0,
            sweep_timer: 0,
            shadow: 0,
            sweep_enabled: false,
            negate_used: false,
        }
    }

    /// Master disable resets every PSG register to zero (GBATEK SOUNDCNT_X bit 7). Unlike the
    /// DMG, the length counter is not kept (unverified; the CGB clears it too).
    pub fn power_off(&mut self) {
        *self = Square::new(self.has_sweep);
    }

    fn period(&self) -> u32 {
        (2048 - u32::from(self.freq)) * CYCLES_PER_STEP_UNIT
    }

    /// Register byte write. `reg` is 0..=4 for NRx0..NRx4.
    pub fn write(&mut self, reg: u8, value: u8, next_step_odd: bool) {
        match reg {
            0 => {
                let negate = value & 0x08 != 0;
                // Leaving negate mode after a negate-mode calculation disables the channel.
                if self.negate_used && !negate {
                    self.on = false;
                }
                self.sweep_period = (value >> 4) & 7;
                self.sweep_negate = negate;
                self.sweep_shift = value & 7;
            }
            1 => {
                self.duty = value >> 6;
                self.len.counter = 64 - u16::from(value & 0x3F);
            }
            2 => {
                self.env.write(value);
                self.dac = envelope_dac_on(value);
                if !self.dac {
                    self.on = false;
                }
            }
            3 => self.freq = (self.freq & 0x700) | u16::from(value),
            _ => {
                self.freq = (self.freq & 0x0FF) | (u16::from(value & 7) << 8);
                if self.len.set_enabled(value & 0x40 != 0, next_step_odd) {
                    self.on = false;
                }
                if value & 0x80 != 0 {
                    self.trigger(next_step_odd);
                }
            }
        }
    }

    fn trigger(&mut self, next_step_odd: bool) {
        self.on = self.dac;
        self.len.trigger(64, next_step_odd);
        self.timer = self.period();
        self.env.trigger();
        if self.has_sweep {
            self.shadow = self.freq;
            self.sweep_timer = if self.sweep_period == 0 {
                8
            } else {
                self.sweep_period
            };
            self.sweep_enabled = self.sweep_period != 0 || self.sweep_shift != 0;
            self.negate_used = false;
            if self.sweep_shift != 0 {
                self.sweep_calc(); // overflow check only
            }
        }
    }

    /// Next sweep frequency; switches the channel off if it would exceed 2047.
    fn sweep_calc(&mut self) -> u16 {
        let delta = self.shadow >> self.sweep_shift;
        let next = if self.sweep_negate {
            self.negate_used = true;
            self.shadow.wrapping_sub(delta)
        } else {
            self.shadow + delta
        };
        if next > 2047 {
            self.on = false;
        }
        next
    }

    /// 128 Hz sweep clock (frame sequencer steps 2 and 6; GBATEK: sweep time units of 7.8 ms).
    pub fn clock_sweep(&mut self) {
        if !self.has_sweep || self.sweep_timer == 0 {
            return;
        }
        self.sweep_timer -= 1;
        if self.sweep_timer == 0 {
            self.sweep_timer = if self.sweep_period == 0 {
                8
            } else {
                self.sweep_period
            };
            if self.sweep_enabled && self.sweep_period != 0 {
                let next = self.sweep_calc();
                if next <= 2047 && self.sweep_shift != 0 {
                    self.shadow = next;
                    self.freq = next;
                    self.sweep_calc(); // second overflow check with the new frequency
                }
            }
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
            self.timer = self.period();
            self.pos = (self.pos + 1) & 7;
        }
        self.timer -= cycles;
    }

    /// Signed output: +volume while the duty wave is high, -volume while low, 0 when off.
    /// (Centred instead of the hardware's unsigned 0..15; see `Apu::mix` for why.)
    pub fn output(&self) -> i32 {
        if !self.on {
            return 0;
        }
        let volume = i32::from(self.env.volume);
        if (DUTY[self.duty as usize] >> (7 - self.pos)) & 1 != 0 {
            volume
        } else {
            -volume
        }
    }
}

impl Square {
    /// Save-state support (see `crate::state`). `has_sweep` is structural (channel 1 vs 2).
    pub fn save_state(&self, w: &mut crate::state::StateWriter) {
        w.bool(self.on);
        w.bool(self.dac);
        w.u8(self.duty);
        w.u8(self.pos);
        w.u32(self.timer);
        w.u16(self.freq);
        self.len.save_state(w);
        self.env.save_state(w);
        w.u8(self.sweep_period);
        w.bool(self.sweep_negate);
        w.u8(self.sweep_shift);
        w.u8(self.sweep_timer);
        w.u16(self.shadow);
        w.bool(self.sweep_enabled);
        w.bool(self.negate_used);
    }

    pub fn load_state(
        &mut self,
        r: &mut crate::state::StateReader,
    ) -> Result<(), crate::state::StateError> {
        self.on = r.bool()?;
        self.dac = r.bool()?;
        self.duty = r.u8()? & 3;
        self.pos = r.u8()? & 7;
        // At least 1 cycle and at most one full period (2048 * 16).
        self.timer = (r.u32()? & 0xFFFF).max(1);
        self.freq = r.u16()? & 0x7FF;
        self.len.load_state(r)?;
        self.env.load_state(r)?;
        self.sweep_period = r.u8()? & 7;
        self.sweep_negate = r.bool()?;
        self.sweep_shift = r.u8()? & 7;
        self.sweep_timer = r.u8()? & 0x0F;
        self.shadow = r.u16()? & 0x7FF;
        self.sweep_enabled = r.bool()?;
        self.negate_used = r.bool()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing(freq: u16, duty: u8) -> Square {
        let mut ch = Square::new(false);
        ch.write(1, duty << 6, false);
        ch.write(2, 0xF0, false); // volume 15, no envelope
        ch.write(3, freq as u8, false);
        ch.write(4, 0x80 | (freq >> 8) as u8, false);
        ch
    }

    #[test]
    fn period_is_16_cycles_per_step_unit() {
        // 131072 / (2048 - n) Hz: n = 0x700 -> 512 Hz -> 16777216 / 512 = 32768 cycles per wave.
        let mut ch = playing(0x700, 2);
        let mut changes = 0;
        let mut last = ch.output();
        for _ in 0..32768 / 64 {
            ch.advance(64);
            if ch.output() != last {
                changes += 1;
                last = ch.output();
            }
        }
        assert_eq!(changes, 2, "one high and one low half per period");
        assert_eq!(ch.output(), playing(0x700, 2).output(), "back in phase");
    }

    #[test]
    fn duty_12_5_is_high_one_step_in_eight() {
        let mut ch = playing(0x7FF, 0); // 16 cycles per step
        let mut high = 0;
        for _ in 0..8 {
            ch.advance(16);
            high += usize::from(ch.output() > 0);
        }
        assert_eq!(high, 1);
    }

    #[test]
    fn output_is_signed_volume_and_zero_when_off() {
        let ch = playing(0x700, 3);
        assert_eq!(ch.output().abs(), 15);
        let mut off = Square::new(false);
        off.write(2, 0x00, false); // DAC off
        off.write(4, 0x80, false);
        assert!(!off.on, "a channel without DAC cannot be triggered");
        assert_eq!(off.output(), 0);
    }

    #[test]
    fn length_counter_switches_the_channel_off() {
        let mut ch = playing(0x700, 2);
        ch.write(1, 0x80 | 62, false); // length 2
        ch.write(4, 0xC7, false); // trigger with length enabled
        ch.clock_length();
        assert!(ch.on);
        ch.clock_length();
        assert!(!ch.on);
    }

    #[test]
    fn sweep_up_overflow_disables_channel_1() {
        let mut ch = Square::new(true);
        ch.write(0, 0x11, false); // period 1, increase, shift 1
        ch.write(2, 0xF0, false);
        ch.write(3, 0x00, false);
        // freq 0x500: the first sweep gives 0x780, whose second check (0x780 + 0x3C0) > 2047.
        ch.write(4, 0x85, false);
        assert!(ch.on);
        ch.clock_sweep();
        assert!(
            !ch.on,
            "sweep overflow beyond 2047 switches the channel off"
        );
    }

    #[test]
    fn sweep_changes_the_frequency() {
        let mut ch = Square::new(true);
        ch.write(0, 0x11, false);
        ch.write(2, 0xF0, false);
        ch.write(3, 0x00, false);
        ch.write(4, 0x81, false); // 0x100 -> 0x180 after one sweep
        ch.clock_sweep();
        assert!(ch.on);
        assert_eq!(ch.freq, 0x180);
    }

    #[test]
    fn envelope_decreases_volume() {
        let mut ch = playing(0x700, 3);
        ch.write(2, 0xF1, false); // volume 15, decrease, step 1
        ch.write(4, 0x87, false);
        ch.clock_envelope();
        assert_eq!(ch.output().abs(), 14);
    }
}
