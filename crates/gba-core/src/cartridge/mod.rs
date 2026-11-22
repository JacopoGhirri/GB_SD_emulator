//! Cartridge: the ROM image, its parsed header and the detected backup type.

mod backup;
mod header;

pub use backup::{detect_backup, BackupType};
pub use header::{compute_complement, Header, FIXED_VALUE, HEADER_SIZE, NINTENDO_LOGO};

/// The largest legal GBA ROM: the 32 MiB game-pak window at 0x08000000.
pub const MAX_ROM_SIZE: usize = 32 * 1024 * 1024;

/// Why a ROM image was rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CartridgeError {
    Empty,
    /// Shorter than the 192-byte header.
    TooShort(usize),
    /// Longer than 32 MiB.
    TooLarge(usize),
}

impl std::fmt::Display for CartridgeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CartridgeError::Empty => write!(f, "the ROM file is empty"),
            CartridgeError::TooShort(n) => write!(
                f,
                "the ROM is {n} bytes, shorter than the {HEADER_SIZE}-byte header"
            ),
            CartridgeError::TooLarge(n) => write!(
                f,
                "the ROM is {n} bytes, larger than the {MAX_ROM_SIZE}-byte maximum"
            ),
        }
    }
}

impl std::error::Error for CartridgeError {}

/// A loaded cartridge.
#[derive(Clone, Debug)]
pub struct Cartridge {
    rom: Vec<u8>,
    header: Header,
    backup: BackupType,
}

impl Cartridge {
    /// Validate and wrap a ROM image. A wrong logo or check byte is not an error (see [`Header::warnings`]).
    pub fn from_bytes(rom: Vec<u8>) -> Result<Cartridge, CartridgeError> {
        if rom.is_empty() {
            return Err(CartridgeError::Empty);
        }
        if rom.len() < HEADER_SIZE {
            return Err(CartridgeError::TooShort(rom.len()));
        }
        if rom.len() > MAX_ROM_SIZE {
            return Err(CartridgeError::TooLarge(rom.len()));
        }
        let header = Header::parse(&rom);
        let backup = detect_backup(&rom);
        Ok(Cartridge {
            rom,
            header,
            backup,
        })
    }

    pub fn rom(&self) -> &[u8] {
        &self.rom
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    pub fn backup_type(&self) -> BackupType {
        self.backup
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_empty_short_and_oversized_roms() {
        assert_eq!(
            Cartridge::from_bytes(vec![]).unwrap_err(),
            CartridgeError::Empty
        );
        assert_eq!(
            Cartridge::from_bytes(vec![0; HEADER_SIZE - 1]).unwrap_err(),
            CartridgeError::TooShort(HEADER_SIZE - 1)
        );
        assert_eq!(
            Cartridge::from_bytes(vec![0; MAX_ROM_SIZE + 1]).unwrap_err(),
            CartridgeError::TooLarge(MAX_ROM_SIZE + 1)
        );
    }

    #[test]
    fn accepts_a_header_sized_rom_with_a_bad_header() {
        let cart = Cartridge::from_bytes(vec![0; HEADER_SIZE]).unwrap();
        assert!(!cart.header().logo_ok);
        assert_eq!(cart.backup_type(), BackupType::None);
    }

    #[test]
    fn accepts_exactly_32_mib() {
        assert!(Cartridge::from_bytes(vec![0; MAX_ROM_SIZE]).is_ok());
    }
}
