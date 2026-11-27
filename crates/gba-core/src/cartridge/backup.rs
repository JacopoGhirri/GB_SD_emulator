//! Backup memory: type detection from the ID strings the Nintendo SDK links into the ROM
//! (GBATEK "GBA Cart Backup IDs"), the [`BackupChip`] trait the three chip models implement, and
//! the save-file sizes.

use crate::state::{StateError, StateReader, StateWriter};

/// Save-file sizes: the raw chip contents, nothing else (GBATEK "GBA Cart Backup ...").
pub const SRAM_SIZE: usize = 32 * 1024;
pub const FLASH64_SIZE: usize = 64 * 1024;
pub const FLASH128_SIZE: usize = 128 * 1024;
pub const EEPROM_SMALL: usize = 512;
pub const EEPROM_LARGE: usize = 8 * 1024;

/// Why a save file was refused. A refused file never changes the chip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SaveError {
    /// The cartridge has no backup memory.
    NoBackup,
    /// The file is not one of the sizes this chip can have.
    WrongSize {
        got: usize,
        expected: &'static [usize],
    },
}

impl std::fmt::Display for SaveError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SaveError::NoBackup => write!(f, "this cartridge has no backup memory"),
            SaveError::WrongSize { got, expected } => {
                let sizes: Vec<String> = expected.iter().map(|n| n.to_string()).collect();
                write!(
                    f,
                    "save file is {got} bytes, expected {} bytes",
                    sizes.join(" or ")
                )
            }
        }
    }
}

impl std::error::Error for SaveError {}

/// One battery-backed chip (CLAUDE.md section 4.3). Offsets are relative to the chip's window;
/// the bus applies the width rules and hands over single bytes (single bits for the EEPROM).
pub trait BackupChip {
    /// A read with the chip's side effects (the EEPROM advances its answer).
    fn read(&mut self, offset: u32) -> u8;
    /// The same value without side effects (debugging, `Bus::peek*`).
    fn peek(&self, offset: u32) -> u8;
    fn write(&mut self, offset: u32, value: u8);
    /// The raw contents for the save file; `None` while the size is still unknown (EEPROM).
    fn save_data(&self) -> Option<&[u8]>;
    /// Replace the contents with a save file. Wrong size is an error and changes nothing.
    fn load_save(&mut self, data: &[u8]) -> Result<(), SaveError>;
    /// True if the contents changed since the last call.
    fn take_dirty(&mut self) -> bool;
    fn save_state(&self, w: &mut StateWriter);
    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError>;
}

/// Which battery-backed memory the cartridge has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackupType {
    /// No ID string found: no backup (the caller shows a warning).
    None,
    /// 32 KiB SRAM (`SRAM_V`, `SRAM_F_V`).
    Sram,
    /// 64 KiB Flash (`FLASH_V`, `FLASH512_V`).
    Flash64,
    /// 128 KiB Flash (`FLASH1M_V`).
    Flash128,
    /// EEPROM, 512 B or 8 KiB (`EEPROM_V`); the size is found at run time (`eeprom.rs`).
    Eeprom,
}

/// ID prefixes. None is a prefix of another (`FLASH_V`, `FLASH512_V`, `FLASH1M_V` differ at byte 5).
const IDS: [(&[u8], BackupType); 6] = [
    (b"EEPROM_V", BackupType::Eeprom),
    (b"SRAM_F_V", BackupType::Sram),
    (b"SRAM_V", BackupType::Sram),
    (b"FLASH512_V", BackupType::Flash64),
    (b"FLASH1M_V", BackupType::Flash128),
    (b"FLASH_V", BackupType::Flash64),
];

/// Scan the ROM for an ID string and return the type of the first one found (lowest address: a
/// ROM with two different strings gets the earlier one; GBATEK does not cover that case).
///
/// Only 4-byte-aligned offsets are checked: GBATEK "GBA Cart Backup IDs" says "the ID string must
/// be located at a word-aligned memory location", which also keeps byte patterns inside code and
/// data from matching.
/// The version digits that follow in real ROMs (`SRAM_V113`) are NOT required: jsmolka's save tests fake
/// the ID as `SRAM_V` plus spaces (see docs/REFERENCES.md), and the test ROMs are the oracle.
pub fn detect_backup(rom: &[u8]) -> BackupType {
    for offset in (0..rom.len()).step_by(4) {
        let rest = &rom[offset..];
        // Cheap first-letter filter: every ID starts with E, S or F.
        if !matches!(rest[0], b'E' | b'S' | b'F') {
            continue;
        }
        for (id, kind) in IDS {
            if rest.starts_with(id) {
                return kind;
            }
        }
    }
    BackupType::None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rom_with(at: usize, text: &[u8], len: usize) -> Vec<u8> {
        let mut rom = vec![0u8; len];
        rom[at..at + text.len()].copy_from_slice(text);
        rom
    }

    #[test]
    fn detects_every_id() {
        let cases: [(&[u8], BackupType); 6] = [
            (b"EEPROM_V124", BackupType::Eeprom),
            (b"SRAM_V113", BackupType::Sram),
            (b"SRAM_F_V102", BackupType::Sram),
            (b"FLASH_V126", BackupType::Flash64),
            (b"FLASH512_V131", BackupType::Flash64),
            (b"FLASH1M_V103", BackupType::Flash128),
        ];
        for (text, want) in cases {
            assert_eq!(detect_backup(&rom_with(0x100, text, 0x400)), want);
        }
    }

    #[test]
    fn no_id_means_no_backup() {
        assert_eq!(detect_backup(&[0u8; 0x400]), BackupType::None);
        assert_eq!(detect_backup(&[]), BackupType::None);
    }

    #[test]
    fn finds_a_string_at_the_very_end_of_a_16_mib_rom() {
        let len = 16 * 1024 * 1024;
        let rom = rom_with(len - 12, b"FLASH1M_V103", len);
        assert_eq!(detect_backup(&rom), BackupType::Flash128);
    }

    #[test]
    fn unaligned_strings_are_ignored() {
        assert_eq!(
            detect_backup(&rom_with(0x101, b"SRAM_V113", 0x400)),
            BackupType::None
        );
    }

    #[test]
    fn truncated_id_is_not_a_match() {
        assert_eq!(
            detect_backup(&rom_with(0x100, b"SRAM_", 0x400)),
            BackupType::None
        );
    }

    #[test]
    fn two_strings_the_first_in_the_rom_wins() {
        let mut rom = rom_with(0x200, b"FLASH1M_V103", 0x400);
        rom[0x100..0x109].copy_from_slice(b"SRAM_V113");
        assert_eq!(detect_backup(&rom), BackupType::Sram);
        let mut rom = rom_with(0x100, b"EEPROM_V124", 0x400);
        rom[0x200..0x209].copy_from_slice(b"SRAM_V113");
        assert_eq!(detect_backup(&rom), BackupType::Eeprom);
    }

    #[test]
    fn a_string_across_a_4k_boundary_is_found() {
        // The scan is linear over the whole image: no block boundary exists for it.
        let rom = rom_with(0x1000 - 4, b"FLASH512_V131", 0x2000);
        assert_eq!(detect_backup(&rom), BackupType::Flash64);
    }

    #[test]
    fn space_padded_fake_ids_used_by_the_jsmolka_tests_match() {
        assert_eq!(
            detect_backup(&rom_with(0x100, b"SRAM_V  ", 0x400)),
            BackupType::Sram
        );
        assert_eq!(
            detect_backup(&rom_with(0x100, b"FLASH1M_V   ", 0x400)),
            BackupType::Flash128
        );
    }
}
