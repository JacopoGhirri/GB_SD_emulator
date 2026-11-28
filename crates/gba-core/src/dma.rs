//! The four DMA channels (GBATEK "GBA DMA Transfers").
//!
//! This module holds the channel state machine: what a write to DMAxCNT_H does, which channels a
//! trigger starts, how addresses step and what happens at the end of a transfer. The transfer
//! itself (one unit = one real, timed bus read plus one real, timed bus write) runs in
//! [`crate::bus::Bus::run_dma`], so wait states, the ROM's 128 KiB forced-N rule and I/O write
//! side effects apply to DMA exactly as they do to the CPU.
//!
//! Facts from GBATEK used here:
//! - SAD, DAD and CNT_L are write-only and the hardware never changes them: the channel copies
//!   them into internal registers when the enable bit goes 0 -> 1. On a repeat, the count is
//!   reloaded, and the destination too in "increment/reload" mode.
//! - A count of 0 means the maximum: 0x4000 units on DMA0-2, 0x10000 on DMA3.
//! - Priority DMA0 > DMA1 > DMA2 > DMA3; a lower channel pauses while a higher one runs, and the
//!   CPU is paused while any channel transfers.
//! - Cost of n units: 2N + 2(n-1)S + xI, x = 2, or 4 when source and destination are both in the
//!   GamePak. The first unit is non-sequential, the rest sequential.
//! - Without the repeat bit, the enable bit clears itself at the end; with it, the channel waits
//!   for its next trigger (VBlank, HBlank, sound FIFO).
//! - Sound FIFO mode (DMA1/2 with special timing): each request from the FIFO moves 4 words;
//!   "both Word Count register and DMA Transfer Type bit are ignored", and "the destination
//!   address will not be incremented". The FIFO is chosen by the destination address, FIFO_A
//!   (040000A0h) or FIFO_B (040000A4h).

use crate::state::{StateError, StateReader, StateWriter};

pub const DMA_CHANNELS: usize = 4;

/// Offset of DMA0SAD from 0x04000000; each channel has a 12-byte block SAD, DAD, CNT_L, CNT_H.
pub const DMA_BASE: u32 = 0x0B0;
pub const DMA_STRIDE: u32 = 12;
const DMA_CNT_L_OFFSET: u32 = 8;
const DMA_CNT_H_OFFSET: u32 = 10;

// DMAxCNT_H bits.
const DEST_CONTROL_SHIFT: u16 = 5;
const SOURCE_CONTROL_SHIFT: u16 = 7;
const ADDRESS_CONTROL_MASK: u16 = 0x3;
pub const CNT_REPEAT: u16 = 1 << 9;
pub const CNT_WORD: u16 = 1 << 10;
const TIMING_SHIFT: u16 = 12;
const TIMING_MASK: u16 = 0x3;
pub const CNT_IRQ: u16 = 1 << 14;
pub const CNT_ENABLE: u16 = 1 << 15;

/// Address control values (destination; source uses the first three, 3 is "prohibited").
const CONTROL_INCREMENT: u16 = 0;
const CONTROL_DECREMENT: u16 = 1;
const CONTROL_FIXED: u16 = 2;
const CONTROL_INCREMENT_RELOAD: u16 = 3;

/// Internal cycles of a transfer (GBATEK "Transfer Rate/Timing"): 2I normally, 4I when both
/// source and destination are in the GamePak. We charge them once, before the first unit, which
/// also stands for the "wait 2 clock cycles after enable" start-up delay (placement unverified;
/// G12 left it: no ROM we run isolates it, triaged in docs/ACCURACY.md).
pub const DMA_INTERNAL_CYCLES: u32 = 2;
pub const DMA_GAMEPAK_INTERNAL_CYCLES: u32 = 4;

/// Word-count register widths: 14 bits on DMA0-2, 16 bits on DMA3.
const COUNT_MAX_SMALL: u32 = 0x4000;
const COUNT_MAX_DMA3: u32 = 0x1_0000;

/// Units (words) per sound FIFO request.
const FIFO_UNITS: u32 = 4;
/// Destination addresses of the two sound FIFOs.
const FIFO_A_ADDR: u32 = 0x0400_00A0;
const FIFO_B_ADDR: u32 = 0x0400_00A4;

/// When a channel starts (DMAxCNT_H bits 12-13).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timing {
    Immediate,
    VBlank,
    HBlank,
    /// DMA0: prohibited; DMA1/2: sound FIFO; DMA3: video capture.
    Special,
}

impl Timing {
    fn from_control(control: u16) -> Timing {
        match (control >> TIMING_SHIFT) & TIMING_MASK {
            0 => Timing::Immediate,
            1 => Timing::VBlank,
            2 => Timing::HBlank,
            _ => Timing::Special,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    /// Enable bit clear.
    #[default]
    Idle,
    /// Enabled, waiting for its trigger.
    Armed,
    /// Transferring (or paused by a higher-priority channel).
    Active,
}

/// One channel: the CNT_H copy plus the internal pointer/counter registers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Channel {
    pub control: u16,
    pub src: u32,
    pub dst: u32,
    /// Units left in the current transfer.
    pub remaining: u32,
    pub state: State,
    /// The internal cycles of this transfer have not been charged yet.
    pub fresh: bool,
    /// Sound FIFO mode (DMA1/2, special timing); derived from `control` and the channel number.
    pub fifo: bool,
}

impl Channel {
    pub fn timing(&self) -> Timing {
        Timing::from_control(self.control)
    }

    /// Bytes per unit.
    pub fn unit(&self) -> u32 {
        if self.fifo || self.control & CNT_WORD != 0 {
            4
        } else {
            2
        }
    }

    fn dest_control(&self) -> u16 {
        if self.fifo {
            return CONTROL_FIXED;
        }
        (self.control >> DEST_CONTROL_SHIFT) & ADDRESS_CONTROL_MASK
    }

    /// Units per transfer (4 in sound FIFO mode, else the count register).
    fn units(&self, n: usize, cnt_l: u16) -> u32 {
        if self.fifo {
            FIFO_UNITS
        } else {
            unit_count(n, cnt_l)
        }
    }

    fn source_control(&self) -> u16 {
        (self.control >> SOURCE_CONTROL_SHIFT) & ADDRESS_CONTROL_MASK
    }
}

/// What the end of a unit means for the bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitEnd {
    /// More units to go.
    Continue,
    /// The transfer ended; `irq` says whether to request the channel's interrupt, `disable`
    /// whether the enable bit in DMAxCNT_H must be cleared (no repeat).
    Finished { irq: bool, disable: bool },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Dma {
    pub channels: [Channel; DMA_CHANNELS],
    /// The last value a DMA moved. A DMA that reads from below 0x02000000 (BIOS, unmapped) gets
    /// this value instead of memory. GBATEK does not document it; this is the behaviour of
    /// reference emulators (unverified). One latch for the whole DMA unit (unverified).
    pub latch: u32,
    /// The channel that transferred the previous unit without the CPU or another channel in
    /// between: its next unit is sequential. `None` when the bus was used by someone else.
    pub last_channel: Option<usize>,
    capture_warned: bool,
}

/// Count register value -> number of units (0 means the maximum).
pub fn unit_count(channel: usize, cnt_l: u16) -> u32 {
    let max = if channel == 3 {
        COUNT_MAX_DMA3
    } else {
        COUNT_MAX_SMALL
    };
    let n = u32::from(cnt_l) & (max - 1);
    if n == 0 {
        max
    } else {
        n
    }
}

/// The channel whose CNT_H is at I/O offset `off`, if any.
pub fn cnt_h_channel(off: u32) -> Option<usize> {
    let rel = off.checked_sub(DMA_BASE)?;
    let n = (rel / DMA_STRIDE) as usize;
    (n < DMA_CHANNELS && rel % DMA_STRIDE == DMA_CNT_H_OFFSET).then_some(n)
}

/// True if channel `n` with this CNT_H is in sound FIFO mode.
fn fifo_mode(n: usize, control: u16) -> bool {
    (n == 1 || n == 2) && Timing::from_control(control) == Timing::Special
}

/// I/O offsets of channel `n`'s SAD, DAD and CNT_L.
pub fn register_offsets(n: usize) -> (u32, u32, u32) {
    let base = DMA_BASE + n as u32 * DMA_STRIDE;
    (base, base + 4, base + DMA_CNT_L_OFFSET)
}

impl Dma {
    pub fn new() -> Dma {
        Dma::default()
    }

    /// A CPU (or DMA) write changed DMAxCNT_H from `old` to `new`. `sad`, `dad`, `cnt_l` are the
    /// current register values. Returns a one-time warning, if any.
    pub fn write_control(
        &mut self,
        n: usize,
        old: u16,
        new: u16,
        sad: u32,
        dad: u32,
        cnt_l: u16,
    ) -> Option<String> {
        let ch = &mut self.channels[n];
        ch.control = new;
        ch.fifo = fifo_mode(n, new);
        let was_on = old & CNT_ENABLE != 0;
        let is_on = new & CNT_ENABLE != 0;
        if !is_on {
            ch.state = State::Idle;
            return None;
        }
        if was_on {
            // Control bits changed while enabled: the internal registers keep running.
            return None;
        }
        // 0 -> 1: reload the internal registers. Addresses are forced to the unit alignment
        // (unverified: the bus ignores the low bits anyway; this keeps decrement steps aligned).
        let align = !(ch.unit() - 1);
        ch.src = sad & align;
        ch.dst = dad & align;
        ch.remaining = ch.units(n, cnt_l);
        ch.fresh = true;
        ch.state = match ch.timing() {
            Timing::Immediate => State::Active,
            _ => State::Armed,
        };
        if n == 3 && ch.timing() == Timing::Special && !self.capture_warned {
            self.capture_warned = true;
            return Some(
                "DMA3 video capture mode is not emulated: the channel never starts".into(),
            );
        }
        // DMA1/2 special timing waits for the sound FIFO (`request_fifo`). DMA0 special is
        // prohibited: it never starts (GBATEK).
        None
    }

    /// The sound FIFOs in `refill` (`apu::REFILL_A` / `REFILL_B` bits) want data: start the
    /// armed FIFO-mode channel whose destination is that FIFO.
    pub fn request_fifo(&mut self, refill: u8) {
        for (bit, addr) in [
            (crate::apu::REFILL_A, FIFO_A_ADDR),
            (crate::apu::REFILL_B, FIFO_B_ADDR),
        ] {
            if refill & bit == 0 {
                continue;
            }
            for ch in &mut self.channels[1..=2] {
                if ch.fifo && ch.state == State::Armed && ch.dst == addr {
                    ch.state = State::Active;
                    ch.fresh = true;
                }
            }
        }
    }

    /// Start every armed channel waiting for `timing`.
    pub fn trigger(&mut self, timing: Timing) {
        for ch in &mut self.channels {
            if ch.state == State::Armed && ch.timing() == timing {
                ch.state = State::Active;
                ch.fresh = true;
            }
        }
    }

    /// True if a channel wants the bus.
    pub fn active(&self) -> bool {
        self.channels.iter().any(|c| c.state == State::Active)
    }

    /// The highest-priority active channel (lowest number).
    pub fn highest_active(&self) -> Option<usize> {
        self.channels.iter().position(|c| c.state == State::Active)
    }

    /// Advance channel `n` past one unit. `cnt_l` and `dad` are the registers (for repeat).
    pub fn finish_unit(&mut self, n: usize, cnt_l: u16, dad: u32) -> UnitEnd {
        let ch = &mut self.channels[n];
        let unit = ch.unit();
        ch.src = step(ch.src, ch.source_control(), unit);
        ch.dst = step(ch.dst, ch.dest_control(), unit);
        ch.remaining -= 1;
        if ch.remaining > 0 {
            return UnitEnd::Continue;
        }
        let irq = ch.control & CNT_IRQ != 0;
        // Immediate transfers are one-shot even with the repeat bit (unverified: GBATEK only
        // describes repeat for triggered timings; mGBA and NanoBoyAdvance behave this way).
        if ch.control & CNT_REPEAT != 0 && ch.timing() != Timing::Immediate {
            ch.remaining = ch.units(n, cnt_l);
            if ch.dest_control() == CONTROL_INCREMENT_RELOAD {
                ch.dst = dad & !(unit - 1);
            }
            ch.state = State::Armed;
            UnitEnd::Finished {
                irq,
                disable: false,
            }
        } else {
            ch.state = State::Idle;
            ch.control &= !CNT_ENABLE;
            UnitEnd::Finished { irq, disable: true }
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        for ch in &self.channels {
            w.u16(ch.control);
            w.u32(ch.src);
            w.u32(ch.dst);
            w.u32(ch.remaining);
            w.u8(ch.state as u8);
            w.bool(ch.fresh);
        }
        w.u32(self.latch);
        w.u8(self.last_channel.map_or(u8::MAX, |n| n as u8));
        w.bool(self.capture_warned);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        for (n, ch) in self.channels.iter_mut().enumerate() {
            ch.control = r.u16()?;
            ch.src = r.u32()?;
            ch.dst = r.u32()?;
            ch.remaining = r.u32()?;
            ch.state = match r.u8()? {
                0 => State::Idle,
                1 => State::Armed,
                2 => State::Active,
                _ => return Err(StateError::Corrupt("DMA channel state")),
            };
            ch.fresh = r.bool()?;
            ch.fifo = fifo_mode(n, ch.control);
            let max = unit_count(n, 0);
            if ch.remaining > max || (ch.state == State::Active && ch.remaining == 0) {
                return Err(StateError::Corrupt("DMA word count"));
            }
        }
        self.latch = r.u32()?;
        self.last_channel = match r.u8()? {
            u8::MAX => None,
            n if (n as usize) < DMA_CHANNELS => Some(n as usize),
            _ => return Err(StateError::Corrupt("DMA channel number")),
        };
        self.capture_warned = r.bool()?;
        Ok(())
    }
}

/// One address step. Source control 3 is "prohibited" (GBATEK); we treat it as increment
/// (unverified). Destination control 3 increments and reloads on repeat.
fn step(addr: u32, control: u16, unit: u32) -> u32 {
    match control {
        CONTROL_DECREMENT => addr.wrapping_sub(unit),
        CONTROL_FIXED => addr,
        CONTROL_INCREMENT | CONTROL_INCREMENT_RELOAD => addr.wrapping_add(unit),
        _ => addr.wrapping_add(unit),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control(dest: u16, src: u16, word: bool, timing: u16) -> u16 {
        CNT_ENABLE
            | dest << DEST_CONTROL_SHIFT
            | src << SOURCE_CONTROL_SHIFT
            | if word { CNT_WORD } else { 0 }
            | timing << TIMING_SHIFT
    }

    #[test]
    fn count_zero_is_the_maximum() {
        assert_eq!(unit_count(0, 0), 0x4000);
        assert_eq!(unit_count(2, 0), 0x4000);
        assert_eq!(unit_count(3, 0), 0x1_0000);
        assert_eq!(unit_count(1, 5), 5);
        assert_eq!(unit_count(3, 0xFFFF), 0xFFFF);
        assert_eq!(unit_count(0, 0x7FFF), 0x3FFF, "14-bit counter on DMA0-2");
    }

    #[test]
    fn register_offsets_and_cnt_h_lookup() {
        assert_eq!(register_offsets(0), (0xB0, 0xB4, 0xB8));
        assert_eq!(register_offsets(3), (0xD4, 0xD8, 0xDC));
        assert_eq!(cnt_h_channel(0xBA), Some(0));
        assert_eq!(cnt_h_channel(0xC6), Some(1));
        assert_eq!(cnt_h_channel(0xDE), Some(3));
        assert_eq!(cnt_h_channel(0xB8), None);
        assert_eq!(cnt_h_channel(0xEA), None);
    }

    /// Every (destination, source) control pair, at both unit sizes, over three units.
    #[test]
    fn every_address_control_combination() {
        for word in [false, true] {
            let unit = if word { 4 } else { 2 };
            for dest in 0..4u16 {
                for src in 0..4u16 {
                    let mut d = Dma::new();
                    let c = control(dest, src, word, 0);
                    d.write_control(3, 0, c, 0x0200_1001, 0x0300_2003, 3);
                    let ch = d.channels[3];
                    assert_eq!(ch.src, 0x0200_1001 & !(unit - 1));
                    assert_eq!(ch.dst, 0x0300_2003 & !(unit - 1));
                    let (s0, d0) = (ch.src, ch.dst);
                    for _ in 0..2 {
                        assert_eq!(d.finish_unit(3, 3, 0), UnitEnd::Continue);
                    }
                    let ch = d.channels[3];
                    let expect = |base: u32, ctl: u16| match ctl {
                        1 => base - 2 * unit,
                        2 => base,
                        _ => base + 2 * unit,
                    };
                    assert_eq!(ch.src, expect(s0, src), "src ctl {src} word {word}");
                    assert_eq!(ch.dst, expect(d0, dest), "dst ctl {dest} word {word}");
                    assert_eq!(
                        d.finish_unit(3, 3, 0),
                        UnitEnd::Finished {
                            irq: false,
                            disable: true
                        }
                    );
                    assert_eq!(d.channels[3].state, State::Idle);
                }
            }
        }
    }

    #[test]
    fn triggers_start_only_matching_armed_channels() {
        let mut d = Dma::new();
        d.write_control(0, 0, control(0, 0, false, 2), 0, 0, 1); // HBlank
        d.write_control(1, 0, control(0, 0, false, 1), 0, 0, 1); // VBlank
        d.write_control(2, 0, control(0, 0, false, 3), 0, 0, 1); // FIFO
        assert!(!d.active());
        d.trigger(Timing::VBlank);
        assert_eq!(d.highest_active(), Some(1));
        assert_eq!(d.channels[0].state, State::Armed);
        d.trigger(Timing::HBlank);
        assert_eq!(d.highest_active(), Some(0), "DMA0 has priority");
        assert_eq!(d.channels[2].state, State::Armed);
    }

    #[test]
    fn repeat_rearms_and_reloads_the_destination() {
        let mut d = Dma::new();
        let c = control(CONTROL_INCREMENT_RELOAD, 0, true, 2) | CNT_REPEAT | CNT_IRQ;
        d.write_control(0, 0, c, 0x0200_0000, 0x0600_0000, 2);
        d.trigger(Timing::HBlank);
        d.finish_unit(0, 2, 0x0600_0000);
        let end = d.finish_unit(0, 2, 0x0600_0000);
        assert_eq!(
            end,
            UnitEnd::Finished {
                irq: true,
                disable: false
            }
        );
        let ch = d.channels[0];
        assert_eq!(ch.state, State::Armed);
        assert_eq!(ch.remaining, 2);
        assert_eq!(ch.dst, 0x0600_0000, "reloaded");
        assert_eq!(ch.src, 0x0200_0008, "the source keeps going");
    }

    #[test]
    fn repeat_without_reload_keeps_the_destination() {
        let mut d = Dma::new();
        let c = control(CONTROL_INCREMENT, 0, false, 1) | CNT_REPEAT;
        d.write_control(1, 0, c, 0, 0x0600_0000, 1);
        d.trigger(Timing::VBlank);
        d.finish_unit(1, 1, 0x0600_0000);
        assert_eq!(d.channels[1].dst, 0x0600_0002);
        assert_eq!(d.channels[1].state, State::Armed);
    }

    #[test]
    fn immediate_with_repeat_is_one_shot() {
        let mut d = Dma::new();
        let c = control(0, 0, false, 0) | CNT_REPEAT;
        d.write_control(3, 0, c, 0, 0, 1);
        assert_eq!(d.channels[3].state, State::Active);
        assert_eq!(
            d.finish_unit(3, 1, 0),
            UnitEnd::Finished {
                irq: false,
                disable: true
            }
        );
        assert_eq!(d.channels[3].state, State::Idle);
    }

    #[test]
    fn clearing_enable_cancels_and_rewriting_while_enabled_does_not_reload() {
        let mut d = Dma::new();
        let c = control(0, 0, false, 1);
        d.write_control(2, 0, c, 0x100, 0x200, 4);
        d.trigger(Timing::VBlank);
        d.finish_unit(2, 4, 0);
        // Same enable bit, other control bits: the internal counter keeps its progress.
        d.write_control(2, c, c | CNT_IRQ, 0x900, 0x900, 9);
        assert_eq!(d.channels[2].remaining, 3);
        assert_eq!(d.channels[2].src, 0x102);
        d.write_control(2, c, 0, 0, 0, 0);
        assert_eq!(d.channels[2].state, State::Idle);
        assert!(!d.active());
    }

    #[test]
    fn special_timing_never_starts_dma0_and_warns_for_capture() {
        let mut d = Dma::new();
        assert!(d
            .write_control(0, 0, control(0, 0, false, 3), 0, 0, 1)
            .is_none());
        let w = d.write_control(3, 0, control(0, 0, false, 3), 0, 0, 1);
        assert!(w.is_some_and(|m| m.contains("capture")));
        assert!(d
            .write_control(3, 0, control(0, 0, false, 3), 0, 0, 1)
            .is_none());
        d.trigger(Timing::VBlank);
        d.trigger(Timing::HBlank);
        assert!(!d.active());
    }

    #[test]
    fn state_round_trip_and_corrupt_values() {
        let mut d = Dma::new();
        d.write_control(3, 0, control(1, 2, true, 0), 0x0800_0000, 0x0200_0100, 50);
        d.finish_unit(3, 50, 0);
        d.latch = 0x1234_5678;
        d.last_channel = Some(3);
        let mut w = StateWriter::new();
        d.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut back = Dma::new();
        back.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(back, d);
        let mut bad = bytes.clone();
        bad[14] = 9; // channel 0 state byte
        assert!(Dma::new().load_state(&mut StateReader::new(&bad)).is_err());
    }

    /// DMA1/2 in special timing: 4 words per request whatever CNT_L and the word bit say, the
    /// destination fixed (GBATEK "DMA sound mode").
    #[test]
    fn sound_fifo_mode_moves_four_words_to_a_fixed_destination() {
        let mut d = Dma::new();
        let c = control(0, 0, false, 3) | CNT_REPEAT; // halfword bit clear, increment dest
        d.write_control(1, 0, c, 0x0800_0000, FIFO_A_ADDR, 100);
        let ch = d.channels[1];
        assert!(ch.fifo);
        assert_eq!((ch.unit(), ch.remaining, ch.state), (4, 4, State::Armed));
        d.request_fifo(crate::apu::REFILL_A);
        assert_eq!(d.highest_active(), Some(1));
        for _ in 0..3 {
            assert_eq!(d.finish_unit(1, 100, FIFO_A_ADDR), UnitEnd::Continue);
        }
        assert_eq!(
            d.finish_unit(1, 100, FIFO_A_ADDR),
            UnitEnd::Finished {
                irq: false,
                disable: false
            }
        );
        let ch = d.channels[1];
        assert_eq!(ch.dst, FIFO_A_ADDR, "destination not incremented");
        assert_eq!(ch.src, 0x0800_0010, "source advanced 4 words");
        assert_eq!(
            (ch.remaining, ch.state),
            (4, State::Armed),
            "re-armed for 4"
        );
    }

    #[test]
    fn fifo_requests_start_the_channel_aimed_at_that_fifo() {
        let mut d = Dma::new();
        let c = control(0, 0, true, 3) | CNT_REPEAT;
        d.write_control(1, 0, c, 0, FIFO_B_ADDR, 0);
        d.write_control(2, 0, c, 0, FIFO_A_ADDR, 0);
        d.request_fifo(crate::apu::REFILL_A);
        assert_eq!(d.channels[1].state, State::Armed, "DMA1 serves FIFO B here");
        assert_eq!(d.channels[2].state, State::Active);
        // DMA0 and DMA3 with special timing are not FIFO channels.
        let mut d = Dma::new();
        d.write_control(0, 0, c, 0, FIFO_A_ADDR, 0);
        d.write_control(3, 0, c, 0, FIFO_A_ADDR, 0);
        d.request_fifo(crate::apu::REFILL_A | crate::apu::REFILL_B);
        assert!(!d.active());
        assert!(!d.channels[0].fifo && !d.channels[3].fifo);
    }
}
