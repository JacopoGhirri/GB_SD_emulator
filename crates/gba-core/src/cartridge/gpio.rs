//! The cartridge GPIO port (GBATEK "GBA Cart I/O Port (GPIO)"): three halfword registers inside
//! the ROM address space, wired to the real-time clock.
//!
//! - ROM offset 0xC4, data: bits 0-3 are the four pins (1 = high).
//! - 0xC6, direction: per pin, 0 = input to the GBA, 1 = output from the GBA.
//! - 0xC8, control: bit 0 = the three registers can be read. While it is 0 they are write-only
//!   and reads return the ordinary ROM bytes, so a game that never uses the port sees plain ROM.
//!
//! The port exists for every cartridge (no per-game detection, CLAUDE.md section 7 rule 6): it
//! is inert until a game writes it, and games without one never do. The pins match the address
//! lines, not the wait-state region, so all three ROM mirrors reach it (decision G10). RTC wiring:
//! pin 0 = SCK, pin 1 = SIO, pin 2 = CS. Pin 3 (solar sensor, rumble on other cartridges) is not
//! emulated: using it gives one warning.

use super::rtc::Rtc;
use crate::state::{StateError, StateReader, StateWriter};

/// ROM offsets of the three registers.
pub const GPIO_DATA: u32 = 0xC4;
pub const GPIO_DIRECTION: u32 = 0xC6;
pub const GPIO_CONTROL: u32 = 0xC8;
/// One past the last byte of the port.
const GPIO_END: u32 = 0xCA;

const PIN_SCK: u8 = 1 << 0;
const PIN_SIO: u8 = 1 << 1;
const PIN_CS: u8 = 1 << 2;
const PIN_3: u8 = 1 << 3;
const PINS: u8 = 0xF;
const CONTROL_READABLE: u16 = 1;

pub struct Gpio {
    /// Last value written to the data register (only the output pins drive anything).
    data: u8,
    direction: u8,
    control: u16,
    pub(crate) rtc: Rtc,
    warnings: Vec<String>,
    /// Diagnostics only, not machine state.
    pin3_warned: bool,
}

impl Default for Gpio {
    fn default() -> Self {
        Gpio::new()
    }
}

impl Gpio {
    pub fn new() -> Gpio {
        Gpio {
            data: 0,
            direction: 0,
            control: 0,
            rtc: Rtc::new(),
            warnings: Vec::new(),
            pin3_warned: false,
        }
    }

    /// True if ROM offset `off` (within the 32 MiB window) is one of the port's bytes.
    pub fn in_window(off: u32) -> bool {
        (GPIO_DATA..GPIO_END).contains(&off)
    }

    /// The halfword the port drives at ROM offset `off`, or `None` when the port is not readable
    /// (or `off` is outside it) and the ROM answers instead. No side effects.
    pub fn read16(&self, off: u32) -> Option<u16> {
        if !Self::in_window(off) || self.control & CONTROL_READABLE == 0 {
            return None;
        }
        Some(match off & !1 {
            GPIO_DATA => u16::from(self.pins_read()),
            GPIO_DIRECTION => u16::from(self.direction),
            _ => self.control,
        })
    }

    /// Output pins read back what the GBA drives; input pins read the device. The RTC drives
    /// only SIO; SCK and CS as inputs read low (unverified: nothing reads them).
    fn pins_read(&self) -> u8 {
        let from_device = if self.rtc.sio_out() { PIN_SIO } else { 0 };
        (self.data & self.direction) | (from_device & !self.direction)
    }

    /// A halfword write at ROM offset `off` (inside the window). Writes work whatever the
    /// control register says (GBATEK calls that state "write-only").
    pub fn write16(&mut self, off: u32, value: u16, cycles: u64) {
        match off & !1 {
            GPIO_DATA => self.data = value as u8 & PINS,
            GPIO_DIRECTION => self.direction = value as u8 & PINS,
            GPIO_CONTROL => {
                self.control = value & CONTROL_READABLE;
                return;
            }
            _ => return,
        }
        if self.direction & PIN_3 != 0 && !self.pin3_warned {
            self.pin3_warned = true;
            self.warnings.push(
                "the game uses GPIO pin 3 (solar sensor / rumble / gyro): not emulated".into(),
            );
        }
        // What the RTC sees: the GBA's level on its output pins; a pin set to input is not driven
        // by the GBA and is taken as low.
        let driven = self.data & self.direction;
        self.rtc.set_pins(
            driven & PIN_SCK != 0,
            driven & PIN_SIO != 0,
            driven & PIN_CS != 0,
            cycles,
        );
    }

    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u8(self.data);
        w.u8(self.direction);
        w.u16(self.control);
        self.rtc.save_state(w);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.data = r.u8()? & PINS;
        self.direction = r.u8()? & PINS;
        self.control = r.u16()? & CONTROL_READABLE;
        self.rtc.load_state(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_reads_as_rom_until_made_readable() {
        let mut g = Gpio::new();
        assert_eq!(g.read16(GPIO_DATA), None);
        g.write16(GPIO_DIRECTION, 0x5, 0);
        g.write16(GPIO_DATA, 0x7, 0);
        assert_eq!(g.read16(GPIO_DIRECTION), None, "write-only so far");
        g.write16(GPIO_CONTROL, 0xFFFF, 0);
        assert_eq!(g.read16(GPIO_CONTROL), Some(1));
        assert_eq!(g.read16(GPIO_DIRECTION), Some(0x5));
        assert_eq!(g.read16(0xC0), None, "outside the port");
        assert_eq!(g.read16(GPIO_END), None);
        g.write16(GPIO_CONTROL, 0, 0);
        assert_eq!(g.read16(GPIO_DATA), None);
    }

    #[test]
    fn output_pins_read_back_and_input_pins_read_the_device() {
        let mut g = Gpio::new();
        g.write16(GPIO_CONTROL, 1, 0);
        // SCK and CS out, SIO in: the idle RTC leaves SIO high.
        g.write16(GPIO_DIRECTION, u16::from(PIN_SCK | PIN_CS), 0);
        g.write16(GPIO_DATA, 0xF, 0);
        assert_eq!(
            g.read16(GPIO_DATA),
            Some(u16::from(PIN_SCK | PIN_CS | PIN_SIO))
        );
        // All out: the written value, including a low SIO.
        g.write16(GPIO_DIRECTION, 0x7, 0);
        g.write16(GPIO_DATA, u16::from(PIN_SCK), 0);
        assert_eq!(g.read16(GPIO_DATA), Some(u16::from(PIN_SCK)));
    }

    #[test]
    fn pin_3_warns_once() {
        let mut g = Gpio::new();
        g.write16(GPIO_DIRECTION, 0xF, 0);
        g.write16(GPIO_DIRECTION, 0xF, 0);
        assert_eq!(g.take_warnings().len(), 1);
        assert!(g.take_warnings().is_empty());
    }
}
