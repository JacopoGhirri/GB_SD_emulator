//! The interrupt controller: IE, IF, IME (GBATEK "GBA Interrupt Control").
//!
//! Components raise a source with [`Interrupts::request`]; only software clears IF, by writing 1
//! to a bit. A request latches in IF whatever IE and IME say. Two different questions follow:
//! - [`Interrupts::pending`] (`IE & IF != 0`) wakes the CPU from HALT, *regardless of IME*
//!   (GBATEK "GBA System Control", HALTCNT);
//! - [`Interrupts::irq_line`] additionally needs IME = 1; the CPU then takes the IRQ exception
//!   unless its CPSR I bit masks it.

use crate::state::{StateError, StateReader, StateWriter};

/// The 14 interrupt sources, numbered as their IE/IF bits. `Serial` (link port) and `GamePak`
/// (cartridge removed) are never raised: the link cable is a non-goal and a cartridge cannot be
/// pulled. They stay so that the enum documents the whole IE/IF layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub enum Irq {
    VBlank = 0,
    HBlank = 1,
    VCount = 2,
    Timer0 = 3,
    Timer1 = 4,
    Timer2 = 5,
    Timer3 = 6,
    Serial = 7,
    Dma0 = 8,
    Dma1 = 9,
    Dma2 = 10,
    Dma3 = 11,
    Keypad = 12,
    GamePak = 13,
}

impl Irq {
    pub fn bit(self) -> u16 {
        1 << self as u16
    }

    /// Timer N's overflow source.
    pub fn timer(n: usize) -> Irq {
        [Irq::Timer0, Irq::Timer1, Irq::Timer2, Irq::Timer3][n & 3]
    }

    /// DMA channel N's end-of-transfer source.
    pub fn dma(n: usize) -> Irq {
        [Irq::Dma0, Irq::Dma1, Irq::Dma2, Irq::Dma3][n & 3]
    }
}

/// IE/IF bits 0-13 exist; 14-15 are unused.
pub const IRQ_MASK: u16 = 0x3FFF;
/// IME bit 0 is the only bit.
pub const IME_MASK: u16 = 0x0001;

/// Cycles between `IE & IF & IME` becoming true and the CPU being allowed to take the IRQ at an
/// instruction boundary. GBATEK gives no figure; 0 is our choice (unverified). The mGBA timing
/// suite probes it (not built, no toolchain); G12 left it at 0 after triage (docs/ACCURACY.md,
/// alyosha `irq/`). Keep it in this one place.
pub const IRQ_LATENCY_CYCLES: u64 = 0;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Interrupts {
    pub ie: u16,
    pub if_: u16,
    pub ime: u16,
    /// Cycle at which `IE & IF` last became non-zero (for [`IRQ_LATENCY_CYCLES`]).
    pending_since: u64,
}

impl Interrupts {
    pub fn new() -> Interrupts {
        Interrupts::default()
    }

    /// Latch a request in IF at cycle `now`.
    pub fn request(&mut self, irq: Irq, now: u64) {
        let was = self.pending();
        self.if_ |= irq.bit();
        self.note_pending(was, now);
    }

    pub fn write_ie(&mut self, value: u16, now: u64) {
        let was = self.pending();
        self.ie = value & IRQ_MASK;
        self.note_pending(was, now);
    }

    /// Writing 1 to an IF bit acknowledges (clears) it; 0 leaves it alone.
    pub fn acknowledge(&mut self, value: u16) {
        self.if_ &= !value;
    }

    pub fn write_ime(&mut self, value: u16) {
        self.ime = value & IME_MASK;
    }

    fn note_pending(&mut self, was: bool, now: u64) {
        if !was && self.pending() {
            self.pending_since = now;
        }
    }

    /// An enabled source is requesting: wakes HALT even with IME = 0.
    pub fn pending(&self) -> bool {
        self.ie & self.if_ != 0
    }

    /// The IRQ line to the CPU, after the latency in [`IRQ_LATENCY_CYCLES`].
    pub fn irq_line(&self, now: u64) -> bool {
        self.ime != 0 && self.pending() && now >= self.pending_since + IRQ_LATENCY_CYCLES
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u16(self.ie);
        w.u16(self.if_);
        w.u16(self.ime);
        w.u64(self.pending_since);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.ie = r.u16()? & IRQ_MASK;
        self.if_ = r.u16()? & IRQ_MASK;
        self.ime = r.u16()? & IME_MASK;
        self.pending_since = r.u64()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_latch_regardless_of_ie_and_ime() {
        let mut i = Interrupts::new();
        i.request(Irq::Timer2, 10);
        assert_eq!(i.if_, 1 << 5);
        assert!(!i.pending(), "IE is 0");
        i.write_ie(Irq::Timer2.bit(), 11);
        assert!(i.pending());
        assert!(!i.irq_line(11), "IME is 0");
        i.write_ime(0xFFFF);
        assert_eq!(i.ime, 1);
        assert!(i.irq_line(11));
    }

    #[test]
    fn if_is_write_one_to_clear() {
        let mut i = Interrupts::new();
        i.request(Irq::VBlank, 0);
        i.request(Irq::Keypad, 0);
        i.acknowledge(0);
        assert_eq!(i.if_, 0x1001);
        i.acknowledge(Irq::VBlank.bit());
        assert_eq!(i.if_, 0x1000);
        i.acknowledge(0xFFFF);
        assert_eq!(i.if_, 0);
    }

    #[test]
    fn unused_bits_stay_zero() {
        let mut i = Interrupts::new();
        i.write_ie(0xFFFF, 0);
        assert_eq!(i.ie, IRQ_MASK);
        assert_eq!(Irq::GamePak.bit(), 1 << 13);
        assert_eq!(Irq::timer(3), Irq::Timer3);
    }

    #[test]
    fn state_round_trip() {
        let mut i = Interrupts::new();
        i.write_ie(0x0123, 5);
        i.request(Irq::Dma1, 7);
        i.write_ime(1);
        let mut w = StateWriter::new();
        i.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut back = Interrupts::new();
        back.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(back, i);
    }
}
