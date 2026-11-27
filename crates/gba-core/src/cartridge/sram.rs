//! 32 KiB battery-backed SRAM (or FRAM) at 0x0E000000 (GBATEK "GBA Cart Backup SRAM/FRAM").
//!
//! The chip sits on an 8-bit data bus. The width rules (16/32-bit reads replicate the byte, wider
//! writes store one byte) are applied by the bus, which hands this chip single bytes only.

use super::backup::{BackupChip, SaveError, SRAM_SIZE};
use crate::state::{StateError, StateReader, StateWriter};

/// The 64 KiB SRAM window holds the 32 KiB chip twice (jsmolka `sram.gba` test 2 writes at an
/// address and reads it back 0x10000 higher; the 0x8000 mirror is the same address-line rule).
const SRAM_MASK: u32 = SRAM_SIZE as u32 - 1;

pub struct Sram {
    data: Vec<u8>,
    dirty: bool,
}

impl Sram {
    /// A fresh chip with no save file reads 0xFF everywhere (jsmolka `sram.gba` test 1).
    pub fn new() -> Sram {
        Sram {
            data: vec![0xFF; SRAM_SIZE],
            dirty: false,
        }
    }
}

impl Default for Sram {
    fn default() -> Self {
        Sram::new()
    }
}

impl BackupChip for Sram {
    fn read(&mut self, offset: u32) -> u8 {
        self.peek(offset)
    }

    fn peek(&self, offset: u32) -> u8 {
        self.data[(offset & SRAM_MASK) as usize]
    }

    fn write(&mut self, offset: u32, value: u8) {
        let cell = &mut self.data[(offset & SRAM_MASK) as usize];
        if *cell != value {
            *cell = value;
            self.dirty = true;
        }
    }

    fn save_data(&self) -> Option<&[u8]> {
        Some(&self.data)
    }

    fn load_save(&mut self, data: &[u8]) -> Result<(), SaveError> {
        if data.len() != SRAM_SIZE {
            return Err(SaveError::WrongSize {
                got: data.len(),
                expected: &[SRAM_SIZE],
            });
        }
        self.data.copy_from_slice(data);
        self.dirty = false;
        Ok(())
    }

    fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.data);
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes(&mut self.data)?;
        // The battery contents changed under the frontend's feet: flush them.
        self.dirty = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_reads_ff_and_mirrors_every_32k() {
        let mut s = Sram::new();
        assert_eq!(s.read(0), 0xFF);
        s.write(0x10, 7);
        assert_eq!(s.read(0x8010), 7);
        assert_eq!(s.read(0xFFFF_8010), 7);
    }

    #[test]
    fn dirty_only_when_a_byte_changes() {
        let mut s = Sram::new();
        s.write(0, 0xFF);
        assert!(!s.take_dirty());
        s.write(0, 1);
        assert!(s.take_dirty());
        assert!(!s.take_dirty());
    }

    #[test]
    fn save_round_trip_and_wrong_size() {
        let mut s = Sram::new();
        s.write(0x1234, 0x56);
        let saved = s.save_data().unwrap().to_vec();
        let mut back = Sram::new();
        back.load_save(&saved).unwrap();
        assert_eq!(back.read(0x1234), 0x56);
        for n in [0, 1, SRAM_SIZE - 1, SRAM_SIZE + 1, 65536] {
            assert_eq!(
                back.load_save(&vec![0; n]),
                Err(SaveError::WrongSize {
                    got: n,
                    expected: &[SRAM_SIZE]
                })
            );
        }
        assert_eq!(back.read(0x1234), 0x56, "a rejected file changes nothing");
    }

    #[test]
    fn state_round_trip() {
        let mut s = Sram::new();
        s.write(5, 9);
        let mut w = StateWriter::new();
        s.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut back = Sram::new();
        back.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(back.read(5), 9);
        assert!(back
            .load_state(&mut StateReader::new(&bytes[..100]))
            .is_err());
    }
}
