//! The keypad: KEYINPUT and KEYCNT (GBATEK "GBA Keypad Input").
//!
//! KEYINPUT is active low (bit = 0 while the button is held). KEYCNT selects buttons and asks
//! for an interrupt when any (OR) or all (AND) selected buttons are held. GBATEK does not say
//! whether the request is an edge or a level; we evaluate the condition whenever the keys or
//! KEYCNT change and request when it holds (unverified). Since IF latches, holding the keys
//! after software acknowledged does not re-request until the next change.

use crate::state::{StateError, StateReader, StateWriter};

/// The ten button bits of KEYINPUT / KEYCNT.
pub const KEY_MASK: u16 = 0x03FF;
/// KEYCNT bits 0-9, 14, 15.
pub const KEYCNT_MASK: u16 = 0xC3FF;
const KEYCNT_IRQ_ENABLE: u16 = 1 << 14;
const KEYCNT_IRQ_AND: u16 = 1 << 15;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keypad {
    /// Buttons held, bit set = pressed (the frontend's view).
    held: u16,
    keycnt: u16,
}

impl Keypad {
    pub fn new() -> Keypad {
        Keypad::default()
    }

    /// KEYINPUT: 0 = pressed.
    pub fn keyinput(&self) -> u16 {
        !self.held & KEY_MASK
    }

    /// Buttons held, bit set = pressed.
    pub fn held(&self) -> u16 {
        self.held
    }

    pub fn keycnt(&self) -> u16 {
        self.keycnt
    }

    /// Update the held buttons; returns true if a keypad interrupt should be requested.
    pub fn set_keys(&mut self, held: u16) -> bool {
        self.held = held & KEY_MASK;
        self.irq_condition()
    }

    /// Write KEYCNT; returns true if a keypad interrupt should be requested.
    pub fn write_keycnt(&mut self, value: u16) -> bool {
        self.keycnt = value & KEYCNT_MASK;
        self.irq_condition()
    }

    fn irq_condition(&self) -> bool {
        if self.keycnt & KEYCNT_IRQ_ENABLE == 0 {
            return false;
        }
        let selected = self.keycnt & KEY_MASK;
        let held = self.held & selected;
        if self.keycnt & KEYCNT_IRQ_AND != 0 {
            // GBATEK: AND = "ALL of the selected buttons are pressed". With no buttons selected
            // that is vacuously true on paper; we require at least one selected (unverified).
            selected != 0 && held == selected
        } else {
            held != 0
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u16(self.held);
        w.u16(self.keycnt);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.held = r.u16()? & KEY_MASK;
        self.keycnt = r.u16()? & KEYCNT_MASK;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: u16 = 1;
    const B: u16 = 2;
    const START: u16 = 8;

    #[test]
    fn keyinput_is_active_low() {
        let mut k = Keypad::new();
        assert_eq!(k.keyinput(), 0x03FF);
        k.set_keys(A | 0xFC00);
        assert_eq!(k.keyinput(), 0x03FE);
    }

    #[test]
    fn or_condition_needs_any_selected_key() {
        let mut k = Keypad::new();
        assert!(!k.write_keycnt(KEYCNT_IRQ_ENABLE | A | B));
        assert!(!k.set_keys(START), "START is not selected");
        assert!(k.set_keys(B));
    }

    #[test]
    fn and_condition_needs_all_selected_keys() {
        let mut k = Keypad::new();
        k.write_keycnt(KEYCNT_IRQ_ENABLE | KEYCNT_IRQ_AND | A | START);
        assert!(!k.set_keys(A));
        assert!(k.set_keys(A | START | B));
    }

    #[test]
    fn disabled_irq_never_fires_and_mask_applies() {
        let mut k = Keypad::new();
        k.write_keycnt(!KEYCNT_IRQ_ENABLE);
        assert_eq!(k.keycnt(), KEYCNT_MASK & !KEYCNT_IRQ_ENABLE);
        assert!(!k.set_keys(KEY_MASK));
    }

    #[test]
    fn state_round_trip() {
        let mut k = Keypad::new();
        k.set_keys(5);
        k.write_keycnt(0x4003);
        let mut w = StateWriter::new();
        k.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut back = Keypad::new();
        back.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(back, k);
    }
}
