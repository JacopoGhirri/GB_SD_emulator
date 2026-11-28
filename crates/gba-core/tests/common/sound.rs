//! Hand-assembled sound programs (phase G9), shared by the FIFO and determinism tests.
//!
//! Register values follow GBATEK "GBA Sound Control Registers", "GBA Sound Channel A and B -
//! DMA Sound" and "GBA DMA Transfers"; the setup order is GBATEK's (FIFO reset, DMA, then the
//! timer).

#![allow(dead_code)]

use super::asm::{Asm, RomBuilder};
use gba_core::{Cartridge, Gba, GbaConfig};

pub const SOUNDCNT_L: u32 = 0x0400_0080;
pub const SOUNDCNT_H: u32 = 0x0400_0082;
pub const SOUNDCNT_X: u32 = 0x0400_0084;
pub const SOUND2CNT_L: u32 = 0x0400_0068;
pub const SOUND2CNT_H: u32 = 0x0400_006C;
pub const FIFO_A: u32 = 0x0400_00A0;
pub const DMA1SAD: u32 = 0x0400_00BC;
pub const TM0CNT: u32 = 0x0400_0100;

/// SOUNDCNT_X bit 7.
pub const MASTER_ENABLE: u16 = 0x0080;
/// SOUNDCNT_H: FIFO A at 100 %, left + right, reset; bit 10 selects timer 1.
pub const FIFO_A_FULL_BOTH_RESET: u16 = 0x0B04;
pub const FIFO_A_TIMER_1: u16 = 1 << 10;
/// DMA1CNT_H: enable, special (sound FIFO) timing, 32-bit, repeat; source increments. CNT_L 4.
pub const DMA_FIFO_CONTROL_AND_COUNT: u32 = 0xB600_0004;
/// TMxCNT_H: start, prescaler 1.
pub const TIMER_START: u32 = 0x0080_0000;

/// A timer reload that overflows every `cycles` cycles (prescaler 1).
pub fn reload(cycles: u32) -> u32 {
    0x1_0000 - cycles
}

/// FIFO A fed by DMA1 from a 12288-byte ramp (byte i = i mod 256), clocked by timer `timer`
/// overflowing every `period` cycles. The other timer, if `other_period` is set, also runs.
pub fn ramp_program(timer: u32, period: u32, other_period: Option<u32>) -> Vec<u8> {
    let mut a = Asm::new();
    let ramp: Vec<u8> = (0..12288u32).map(|i| i as u8).collect();
    let data = a.data(&ramp);
    a.store16(SOUNDCNT_X, MASTER_ENABLE);
    let select = if timer == 1 { FIFO_A_TIMER_1 } else { 0 };
    a.store16(SOUNDCNT_H, FIFO_A_FULL_BOTH_RESET | select);
    a.ldr_const(11, DMA1SAD);
    a.ldr_data(12, data);
    a.str(12, 11, 0);
    a.ldr_const(12, FIFO_A);
    a.str(12, 11, 4);
    a.ldr_const(12, DMA_FIFO_CONTROL_AND_COUNT);
    a.str(12, 11, 8);
    if let Some(other) = other_period {
        a.store32(TM0CNT + 4 * (1 - timer), TIMER_START | reload(other));
    }
    a.store32(TM0CNT + 4 * timer, TIMER_START | reload(period));
    a.idle();
    RomBuilder::new().program(a).build()
}

/// The CPU writes 4 words straight into FIFO A, optionally resets the FIFO, then starts timer 0
/// (no DMA).
pub fn cpu_fill_program(reset_after_fill: bool) -> Vec<u8> {
    let mut a = Asm::new();
    a.store16(SOUNDCNT_X, MASTER_ENABLE);
    a.store16(SOUNDCNT_H, FIFO_A_FULL_BOTH_RESET);
    for _ in 0..4 {
        a.store32(FIFO_A, 0x4040_4040);
    }
    if reset_after_fill {
        a.store16(SOUNDCNT_H, FIFO_A_FULL_BOTH_RESET);
    }
    a.store32(TM0CNT, TIMER_START | reload(1024));
    a.idle();
    RomBuilder::new().program(a).build()
}

/// PSG channel 2: 50 % duty square at frequency register `freq`, volume 15, both sides, master
/// volume 7, PSG at 100 %. 131072 / (2048 - freq) Hz (GBATEK).
pub fn square_program(freq: u16) -> Vec<u8> {
    let mut a = Asm::new();
    a.store16(SOUNDCNT_X, MASTER_ENABLE);
    a.store16(SOUNDCNT_L, 0x2277);
    a.store16(SOUNDCNT_H, 0x0002);
    a.store16(SOUND2CNT_L, 0xF080);
    a.store16(SOUND2CNT_H, 0x8000 | freq);
    a.idle();
    RomBuilder::new().program(a).build()
}

pub fn machine(rom: Vec<u8>) -> Gba {
    Gba::new(Cartridge::from_bytes(rom).unwrap(), GbaConfig::default())
}

/// Run `frames` frames at `rate` Hz, draining after each; returns the interleaved samples.
pub fn render(gba: &mut Gba, rate: u32, frames: usize) -> Vec<f32> {
    gba.set_sample_rate(rate);
    let mut out = Vec::new();
    for _ in 0..frames {
        gba.run_frame();
        gba.drain_audio(&mut out);
    }
    out
}

pub fn left(samples: &[f32]) -> Vec<f32> {
    samples.chunks(2).map(|f| f[0]).collect()
}
