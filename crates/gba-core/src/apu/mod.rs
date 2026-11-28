//! Sound (GBATEK "GBA Sound Controller"): the four Game Boy-style PSG channels, the two Direct
//! Sound FIFOs, and a mixer that turns them into stereo samples at the frontend's rate.
//!
//! Timing (CLAUDE.md 4.2). Two things happen on a fixed cycle grid:
//! - the 512 Hz frame sequencer (length, sweep, envelope) every 32768 cycles. It changes what the
//!   CPU can read (the channel-on bits of SOUNDCNT_X), so it is an event on the bus horizon;
//! - a *mix tick* every 64 cycles (262144 Hz, the finest rate GBATEK lists for SOUNDBIAS and the
//!   rate at which "PSG channels are generated internally"): the PSG timers advance 64 cycles and
//!   one mixed value goes into the resampler. Mix ticks change nothing the CPU can see, so they
//!   are not bus events: [`Apu::run_until`] catches up lazily before every sound register access,
//!   at every FIFO timer overflow, and when the frontend drains audio. Because the grid is fixed
//!   and every state change first catches up, the samples do not depend on when catch-up happens
//!   (the determinism test checks this).
//!
//! The FIFOs are fed by the timers (`Bus::run_events` reports each overflow of timer 0/1 to
//! [`Apu::timer_overflow`]) and refilled by DMA1/DMA2 in sound FIFO mode (`dma.rs`).
//!
//! Mixer decisions (docs/log/gba-09.md): no high-pass filter, no PWM-resolution quantisation
//! (SOUNDBIAS bits 14-15 are stored but do not reduce the output resolution), and PSG channels are
//! centred (+-volume) instead of the hardware's unsigned 0..15, so a channel switching on or off
//! causes no DC step; the hardware removes that DC in its analogue output stage.

mod common;
mod fifo;
mod noise;
mod square;
mod wave;

use crate::io;
use crate::state::{StateError, StateReader, StateWriter};
use fifo::Fifo;
use noise::Noise;
use square::Square;
use wave::Wave;

/// System clock (GBATEK: 16.78 MHz).
const CPU_HZ: u64 = 16_777_216;
/// Cycles per mix tick (262144 Hz).
pub const MIX_TICK_CYCLES: u64 = 64;
const MIX_HZ: u32 = (CPU_HZ / MIX_TICK_CYCLES) as u32;
/// Frame sequencer: 512 Hz.
pub const FRAME_SEQUENCER_CYCLES: u64 = CPU_HZ / 512;

pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;
/// Stop queueing when this many seconds of audio are waiting (a frontend that never drains).
const MAX_BUFFERED_SECONDS: usize = 1;

// Register offsets from 0x04000000 (names from `io.rs`).
const SOUND1CNT_L: u32 = io::SOUND1CNT_L.addr;
const SOUNDCNT_L: u32 = io::SOUNDCNT_L.addr;
const SOUNDCNT_H: u32 = io::SOUNDCNT_H.addr;
const SOUNDCNT_X: u32 = io::SOUNDCNT_X.addr;
const SOUNDBIAS: u32 = io::SOUNDBIAS.addr;
const WAVE_RAM: u32 = io::WAVE_RAM.addr;
const WAVE_RAM_END: u32 = WAVE_RAM + io::WAVE_RAM.size;
pub const FIFO_A: u32 = io::FIFO_A.addr;
pub const FIFO_B: u32 = io::FIFO_B.addr;
/// First offset after the sound block (FIFO_B is 4 bytes).
const SOUND_END: u32 = FIFO_B + io::FIFO_B.size;
/// Master disable clears 4000060h..4000081h (GBATEK SOUNDCNT_X).
const PSG_REGS_END: u32 = SOUNDCNT_H;
/// Bytes of plain register storage: 0x060..=0x089 (up to and including SOUNDBIAS).
const REG_BYTES: usize = (SOUNDBIAS + 2 - SOUND1CNT_L) as usize;

// SOUNDCNT_H bits (GBATEK "GBA Sound Control Registers").
const H_PSG_VOLUME_MASK: u16 = 0x3;
const H_A_FULL_VOLUME: u16 = 1 << 2;
const H_B_FULL_VOLUME: u16 = 1 << 3;
const H_A_RIGHT: u16 = 1 << 8;
const H_A_LEFT: u16 = 1 << 9;
const H_A_TIMER: u16 = 1 << 10;
const H_A_RESET: u16 = 1 << 11;
const H_B_RIGHT: u16 = 1 << 12;
const H_B_LEFT: u16 = 1 << 13;
const H_B_TIMER: u16 = 1 << 14;
const H_B_RESET: u16 = 1 << 15;
/// SOUNDCNT_X bit 7: PSG/FIFO master enable.
const X_MASTER_ENABLE: u16 = 1 << 7;
/// SOUNDBIAS bits 1-9: the bias level (bit 0 reads as part of the level but is not stored).
const BIAS_LEVEL_MASK: u16 = 0x3FE;
/// The output DAC range: "clipped to MinMax(0,3FFh)".
const DAC_MAX: i32 = 0x3FF;
/// Half the DAC range: a FIFO at 100 % spans +-200h ("the FULL output range").
const HALF_RANGE: f32 = 512.0;

/// Bits returned by [`Apu::timer_overflow`]: which FIFO wants a DMA refill.
pub const REFILL_A: u8 = 1 << 0;
pub const REFILL_B: u8 = 1 << 1;

/// True if the I/O offset belongs to the sound block (0x060..0x0A8).
pub fn owns(off: u32) -> bool {
    (SOUND1CNT_L..SOUND_END).contains(&off)
}

#[derive(Clone, Debug)]
pub struct Apu {
    /// Raw register bytes 0x060..=0x089 as last written (write-only bits included; the bus
    /// applies the read masks of the `io` table).
    regs: [u8; REG_BYTES],
    ch1: Square,
    ch2: Square,
    ch3: Wave,
    ch4: Noise,
    fifo_a: Fifo,
    fifo_b: Fifo,
    /// Next frame-sequencer step (0..=7): length on even steps, sweep on 2 and 6, envelope on 7.
    fs_step: u8,
    /// Cycle of the next frame-sequencer step and of the next mix tick.
    next_fs: u64,
    next_mix: u64,

    // Resampler (box filter over the mix ticks of each output sample).
    sample_rate: u32,
    sample_phase: u32,
    acc_left: i32,
    acc_right: i32,
    acc_count: u32,
    /// Bits 0-3 mute PSG channels 1-4, bits 4-5 FIFO A/B (frontend debugging aid).
    muted: u8,
    out: Vec<f32>,
}

impl Default for Apu {
    fn default() -> Apu {
        Apu::new()
    }
}

impl Apu {
    /// Power-on: every register zero, sound disabled (the BIOS sets SOUNDBIAS only).
    pub fn new() -> Apu {
        Apu {
            regs: [0; REG_BYTES],
            ch1: Square::new(true),
            ch2: Square::new(false),
            ch3: Wave::new(),
            ch4: Noise::new(),
            fifo_a: Fifo::default(),
            fifo_b: Fifo::default(),
            fs_step: 0,
            next_fs: FRAME_SEQUENCER_CYCLES,
            next_mix: MIX_TICK_CYCLES,
            sample_rate: DEFAULT_SAMPLE_RATE,
            sample_phase: 0,
            acc_left: 0,
            acc_right: 0,
            acc_count: 0,
            muted: 0,
            out: Vec::new(),
        }
    }

    pub fn set_sample_rate(&mut self, rate: u32) {
        self.sample_rate = rate.clamp(8_000, 192_000);
        self.sample_phase = 0;
    }

    pub fn set_muted_channels(&mut self, mask: u8) {
        self.muted = mask & 0x3F;
    }

    /// Append the interleaved stereo samples produced so far (call `run_until` first).
    pub fn drain_audio(&mut self, out: &mut Vec<f32>) {
        out.append(&mut self.out);
    }

    // ---------------------------------------------------------------- registers

    fn half(&self, off: u32) -> u16 {
        let i = (off - SOUND1CNT_L) as usize;
        u16::from_le_bytes([self.regs[i], self.regs[i + 1]])
    }

    fn master_enabled(&self) -> bool {
        self.half(SOUNDCNT_X) & X_MASTER_ENABLE != 0
    }

    /// Halfword read (the bus masks write-only bits). SOUNDCNT_X bits 0-3 are the channel-on
    /// flags; wave RAM reads the bank that is not playing.
    pub fn read_reg(&self, off: u32) -> u16 {
        match off {
            SOUNDCNT_X => {
                let status = u16::from(self.ch1.on)
                    | u16::from(self.ch2.on) << 1
                    | u16::from(self.ch3.on) << 2
                    | u16::from(self.ch4.on) << 3;
                (self.half(off) & X_MASTER_ENABLE) | status
            }
            o if (WAVE_RAM..WAVE_RAM_END).contains(&o) => {
                let i = (o - WAVE_RAM) as usize;
                u16::from_le_bytes([self.ch3.read_ram(i), self.ch3.read_ram(i + 1)])
            }
            o if o < SOUNDBIAS + 2 => self.half(o),
            _ => 0, // FIFOs are write-only
        }
    }

    /// Halfword write; `mask` selects the bits written (byte lanes already combined with the
    /// register's write mask). The caller has caught the APU up to the current cycle.
    pub fn write_reg(&mut self, off: u32, value: u16, mask: u16) {
        match off {
            o if (WAVE_RAM..WAVE_RAM_END).contains(&o) => {
                let i = (o - WAVE_RAM) as usize;
                for (lane, idx) in [(0, i), (8, i + 1)] {
                    if (mask >> lane) & 0xFF != 0 {
                        let old = self.ch3.read_ram(idx);
                        let m = (mask >> lane) as u8;
                        self.ch3
                            .write_ram(idx, (old & !m) | ((value >> lane) as u8 & m));
                    }
                }
            }
            o if (FIFO_A..SOUND_END).contains(&o) => {
                let fifo = if o < FIFO_B {
                    &mut self.fifo_a
                } else {
                    &mut self.fifo_b
                };
                for lane in [0, 8] {
                    if (mask >> lane) & 0xFF != 0 {
                        fifo.push((value >> lane) as u8);
                    }
                }
            }
            SOUNDCNT_X => {
                let was_on = self.master_enabled();
                self.store(off, value, mask & X_MASTER_ENABLE);
                let on = self.master_enabled();
                if was_on && !on {
                    self.power_off();
                } else if !was_on && on {
                    // The frame sequencer restarts at step 0 (as on the Game Boy; unverified).
                    self.fs_step = 0;
                }
            }
            SOUNDCNT_H => {
                if value & mask & H_A_RESET != 0 {
                    self.fifo_a.reset();
                }
                if value & mask & H_B_RESET != 0 {
                    self.fifo_b.reset();
                }
                // The reset bits are actions, not state.
                self.store(off, value, mask & !(H_A_RESET | H_B_RESET));
            }
            SOUNDBIAS => self.store(off, value, mask),
            // PSG registers: read-only and zero while the master enable is off (GBATEK: they
            // "must be re-initialized after re-enabling sound"; writes ignored, as on the
            // Game Boy: unverified).
            o if o < PSG_REGS_END && !self.master_enabled() => {}
            o if o < PSG_REGS_END => {
                for lane in [0u32, 8] {
                    let m = (mask >> lane) as u8;
                    if m == 0 {
                        continue;
                    }
                    let byte_off = o + lane / 8;
                    let i = (byte_off - SOUND1CNT_L) as usize;
                    let byte = (self.regs[i] & !m) | ((value >> lane) as u8 & m);
                    self.regs[i] = byte;
                    self.write_psg_byte(byte_off, byte);
                }
            }
            _ => {}
        }
    }

    fn store(&mut self, off: u32, value: u16, mask: u16) {
        let new = (self.half(off) & !mask) | (value & mask);
        let i = (off - SOUND1CNT_L) as usize;
        self.regs[i..i + 2].copy_from_slice(&new.to_le_bytes());
    }

    /// One PSG register byte, in the Game Boy NRxy order the channel code uses. GBATEK packs
    /// two CGB byte registers into each GBA halfword ("GBA Comparison of CGB and GBA Sound").
    fn write_psg_byte(&mut self, off: u32, byte: u8) {
        let odd = self.fs_step & 1 == 1;
        match off - SOUND1CNT_L {
            0x00 => self.ch1.write(0, byte, odd), // SOUND1CNT_L: NR10
            0x02 => self.ch1.write(1, byte, odd), // SOUND1CNT_H: NR11, NR12
            0x03 => self.ch1.write(2, byte, odd),
            0x04 => self.ch1.write(3, byte, odd), // SOUND1CNT_X: NR13, NR14
            0x05 => self.ch1.write(4, byte, odd),
            0x08 => self.ch2.write(1, byte, odd), // SOUND2CNT_L: NR21, NR22
            0x09 => self.ch2.write(2, byte, odd),
            0x0C => self.ch2.write(3, byte, odd), // SOUND2CNT_H: NR23, NR24
            0x0D => self.ch2.write(4, byte, odd),
            0x10 => self.ch3.write(0, byte, odd), // SOUND3CNT_L: NR30 (+ bank bits)
            0x12 => self.ch3.write(1, byte, odd), // SOUND3CNT_H: NR31, NR32 (+ force 75 %)
            0x13 => self.ch3.write(2, byte, odd),
            0x14 => self.ch3.write(3, byte, odd), // SOUND3CNT_X: NR33, NR34
            0x15 => self.ch3.write(4, byte, odd),
            0x18 => self.ch4.write(1, byte, odd), // SOUND4CNT_L: NR41, NR42
            0x19 => self.ch4.write(2, byte, odd),
            0x1C => self.ch4.write(3, byte, odd), // SOUND4CNT_H: NR43, NR44
            0x1D => self.ch4.write(4, byte, odd),
            _ => {} // SOUNDCNT_L is read by the mixer; the rest are unused bytes
        }
    }

    /// Master disable: PSG registers 0x060..0x081 reset to zero and the channels stop (GBATEK).
    /// Wave RAM and the FIFO contents are not mentioned and are kept (unverified).
    fn power_off(&mut self) {
        let end = (PSG_REGS_END - SOUND1CNT_L) as usize;
        self.regs[..end].fill(0);
        self.ch1.power_off();
        self.ch2.power_off();
        self.ch3.power_off();
        self.ch4.power_off();
    }

    /// Every register, wave RAM and both FIFOs to power-on state; the cycle grid, the resampler
    /// and the frontend settings stay. SOUNDBIAS is kept: GBATEK's "Reset Sound registers" does
    /// not say whether it is included (unverified), and a zero bias would only cost headroom.
    pub fn reset_registers(&mut self) {
        let bias = self.half(SOUNDBIAS);
        self.regs = [0; REG_BYTES];
        self.store(SOUNDBIAS, bias, 0xFFFF);
        self.ch1 = Square::new(true);
        self.ch2 = Square::new(false);
        self.ch3 = Wave::new();
        self.ch4 = Noise::new();
        self.fifo_a.reset();
        self.fifo_b.reset();
        self.fs_step = 0;
    }

    /// The raw halfword last written, for debug dumps of write-only registers.
    pub fn debug_reg(&self, off: u32) -> u16 {
        if off < SOUNDBIAS + 2 {
            self.half(off)
        } else {
            0
        }
    }

    // ---------------------------------------------------------------- FIFOs

    /// Timer `timer` (0..=3) overflowed at the current cycle (the caller caught up to it). Each
    /// enabled FIFO that follows this timer plays its next sample. Returns `REFILL_A` /
    /// `REFILL_B` for the FIFOs that now want a DMA refill.
    pub fn timer_overflow(&mut self, timer: usize) -> u8 {
        // With the master enable off, "both PSG and FIFO sounds are disabled" (GBATEK); we take
        // that to stop the FIFO clock too, so no refill DMA runs (unverified).
        if timer > 1 || !self.master_enabled() {
            return 0;
        }
        let h = self.half(SOUNDCNT_H);
        let selected = |bit: u16| usize::from(h & bit != 0) == timer;
        let mut refill = 0;
        if selected(H_A_TIMER) && self.fifo_a.pop() {
            refill |= REFILL_A;
        }
        if selected(H_B_TIMER) && self.fifo_b.pop() {
            refill |= REFILL_B;
        }
        refill
    }

    // ---------------------------------------------------------------- time

    /// Cycle of the next frame-sequencer step (the APU's only bus event).
    pub fn next_event(&self) -> u64 {
        self.next_fs
    }

    /// True if the event times are ones `run_until` could have left at cycle `now`: the next
    /// frame-sequencer step is within one step, and the lazily caught-up mixer is no further
    /// behind than the last step (the bus runs the APU at every step) nor ahead of `now`.
    pub fn schedule_ok(&self, now: u64) -> bool {
        let fs_ok = self.next_fs > now && self.next_fs <= now + FRAME_SEQUENCER_CYCLES;
        let mix_ok = self.next_mix + FRAME_SEQUENCER_CYCLES > self.next_fs
            && self.next_mix <= now + MIX_TICK_CYCLES;
        fs_ok && mix_ok
    }

    /// Process every frame-sequencer step and mix tick up to and including cycle `now`.
    pub fn run_until(&mut self, now: u64) {
        loop {
            let at = self.next_fs.min(self.next_mix);
            if at > now {
                return;
            }
            if self.next_fs == at {
                if self.master_enabled() {
                    self.frame_step();
                }
                self.next_fs += FRAME_SEQUENCER_CYCLES;
            } else {
                self.mix_tick();
                self.next_mix += MIX_TICK_CYCLES;
            }
        }
    }

    fn frame_step(&mut self) {
        let step = self.fs_step;
        if step & 1 == 0 {
            self.ch1.clock_length();
            self.ch2.clock_length();
            self.ch3.clock_length();
            self.ch4.clock_length();
        }
        if step == 2 || step == 6 {
            self.ch1.clock_sweep();
        }
        if step == 7 {
            self.ch1.clock_envelope();
            self.ch2.clock_envelope();
            self.ch4.clock_envelope();
        }
        self.fs_step = (step + 1) & 7;
    }

    fn mix_tick(&mut self) {
        let ticks = MIX_TICK_CYCLES as u32;
        self.ch1.advance(ticks);
        self.ch2.advance(ticks);
        self.ch3.advance(ticks);
        self.ch4.advance(ticks);
        let (left, right) = self.mix();
        self.acc_left += left;
        self.acc_right += right;
        self.acc_count += 1;
        self.sample_phase += self.sample_rate;
        if self.sample_phase >= MIX_HZ {
            self.sample_phase -= MIX_HZ;
            let n = self.acc_count.max(1) as f32;
            let l = self.acc_left as f32 / n / HALF_RANGE;
            let r = self.acc_right as f32 / n / HALF_RANGE;
            self.acc_left = 0;
            self.acc_right = 0;
            self.acc_count = 0;
            if self.out.len() < 2 * self.sample_rate as usize * MAX_BUFFERED_SECONDS {
                self.out.push(l);
                self.out.push(r);
            }
        }
    }

    /// The stereo DAC input relative to the bias, after clipping (GBATEK "GBA Sound Control
    /// Registers"): each PSG spans a quarter of the range (+-80h), each FIFO at 100 % the full
    /// range (+-200h); the sum plus SOUNDBIAS is clipped to 0..3FFh. We return (value - bias) so
    /// that a bias change (SWI SoundBias ramps it at start-up) is not a DC step.
    fn mix(&self) -> (i32, i32) {
        if !self.master_enabled() {
            return (0, 0);
        }
        let muted = |i: u8| self.muted & (1 << i) != 0;
        // Channel levels in quarter steps: +-15 * 4 = +-60 at full volume.
        let psg = [
            self.ch1.output() * 4,
            self.ch2.output() * 4,
            self.ch3.output_quarters(),
            self.ch4.output() * 4,
        ];
        let cnt_l = self.half(SOUNDCNT_L);
        let h = self.half(SOUNDCNT_H);
        // SOUNDCNT_H bits 0-1: 25 %, 50 %, 100 %; 3 is "prohibited" (treated as 100 %,
        // unverified).
        let psg_divisor = match h & H_PSG_VOLUME_MASK {
            0 => 16,
            1 => 8,
            _ => 4,
        };
        let side = |enable_shift: u16, volume_shift: u16| {
            let mut sum = 0;
            for (i, level) in psg.iter().enumerate() {
                if cnt_l & (1 << (enable_shift + i as u16)) != 0 && !muted(i as u8) {
                    sum += level;
                }
            }
            // Master volume 0..7 -> 1/8..8/8; a full channel at 8/8 and 100 % = 60 * 8 / 4 =
            // 120, about the +-80h GBATEK gives a PSG channel.
            let volume = i32::from((cnt_l >> volume_shift) & 7) + 1;
            sum * volume / psg_divisor
        };
        let mut left = side(12, 4);
        let mut right = side(8, 0);
        let fifo_level = |fifo: &Fifo, full: u16, index: u8| {
            if muted(4 + index) {
                0
            } else {
                // 100 %: the signed byte times 4 spans +-200h; 50 % halves it.
                i32::from(fifo.current) * if h & full != 0 { 4 } else { 2 }
            }
        };
        let a = fifo_level(&self.fifo_a, H_A_FULL_VOLUME, 0);
        let b = fifo_level(&self.fifo_b, H_B_FULL_VOLUME, 1);
        if h & H_A_LEFT != 0 {
            left += a;
        }
        if h & H_A_RIGHT != 0 {
            right += a;
        }
        if h & H_B_LEFT != 0 {
            left += b;
        }
        if h & H_B_RIGHT != 0 {
            right += b;
        }
        let bias = i32::from(self.half(SOUNDBIAS) & BIAS_LEVEL_MASK);
        let clip = |v: i32| (v + bias).clamp(0, DAC_MAX) - bias;
        (clip(left), clip(right))
    }

    // ---------------------------------------------------------------- state

    /// Save-state support. Saves the hardware state and the resampler's partial sample, not the
    /// queue of finished samples, the sample rate or the mute mask (frontend settings).
    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.regs);
        self.ch1.save_state(w);
        self.ch2.save_state(w);
        self.ch3.save_state(w);
        self.ch4.save_state(w);
        self.fifo_a.save_state(w);
        self.fifo_b.save_state(w);
        w.u8(self.fs_step);
        w.u64(self.next_fs);
        w.u64(self.next_mix);
        w.u32(self.sample_phase);
        w.u32(self.acc_left as u32);
        w.u32(self.acc_right as u32);
        w.u32(self.acc_count);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes(&mut self.regs)?;
        self.ch1.load_state(r)?;
        self.ch2.load_state(r)?;
        self.ch3.load_state(r)?;
        self.ch4.load_state(r)?;
        self.fifo_a.load_state(r)?;
        self.fifo_b.load_state(r)?;
        self.fs_step = r.u8()? & 7;
        self.next_fs = r.u64()?;
        self.next_mix = r.u64()?;
        // Modulo the mix rate so a state saved at another sample rate cannot overflow.
        self.sample_phase = r.u32()? % MIX_HZ;
        self.acc_left = r.u32()? as i32;
        self.acc_right = r.u32()? as i32;
        // At most one output sample's worth of ticks (8000 Hz is the lowest rate).
        self.acc_count = r.u32()?;
        if self.acc_count > MIX_HZ / 8_000 + 1 {
            return Err(StateError::Corrupt("audio resampler count"));
        }
        self.out.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
