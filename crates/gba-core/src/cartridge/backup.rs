//! Backup-memory type detection from the ID strings the Nintendo SDK links into the ROM
//! (GBATEK "GBA Cart Backup IDs").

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
    /// EEPROM, 512 B or 8 KiB (`EEPROM_V`); the size is found at run time in phase G5.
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

/// Scan the ROM for an ID string and return the type of the first one found.
///
/// Only 4-byte-aligned offsets are checked: the SDK places the strings on word boundaries (unverified
/// in GBATEK, check again in phase G5), which also keeps byte patterns inside code and data from matching.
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
