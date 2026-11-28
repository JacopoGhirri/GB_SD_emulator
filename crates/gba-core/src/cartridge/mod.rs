//! Cartridge: the ROM image, its parsed header, the detected backup type, the backup chips, and
//! the GPIO port with its real-time clock.

mod backup;
mod eeprom;
mod flash;
mod gpio;
mod header;
pub mod rtc;
mod sram;

pub use backup::{
    detect_backup, BackupChip, BackupType, SaveError, EEPROM_LARGE, EEPROM_SMALL, FLASH128_SIZE,
    FLASH64_SIZE, SRAM_SIZE,
};
pub use eeprom::{Eeprom, EepromSize};
pub use flash::{Flash, FlashState};
pub use gpio::Gpio;
pub use sram::Sram;

use crate::state::{StateError, StateReader, StateWriter};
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

/// The backup chip a cartridge carries, chosen from its [`BackupType`].
pub enum BackupMemory {
    None,
    Sram(Sram),
    Flash(Flash),
    Eeprom(Eeprom),
}

/// What an empty SRAM/Flash window reads (jsmolka `save/none.gba`: the data lines float high).
const NO_CHIP: u8 = 0xFF;

impl BackupMemory {
    pub fn new(kind: BackupType) -> BackupMemory {
        match kind {
            BackupType::None => BackupMemory::None,
            BackupType::Sram => BackupMemory::Sram(Sram::new()),
            BackupType::Flash64 => BackupMemory::Flash(Flash::new_64k()),
            BackupType::Flash128 => BackupMemory::Flash(Flash::new_128k()),
            BackupType::Eeprom => BackupMemory::Eeprom(Eeprom::new()),
        }
    }

    fn chip(&self) -> Option<&dyn BackupChip> {
        match self {
            BackupMemory::None => None,
            BackupMemory::Sram(c) => Some(c),
            BackupMemory::Flash(c) => Some(c),
            BackupMemory::Eeprom(c) => Some(c),
        }
    }

    fn chip_mut(&mut self) -> Option<&mut dyn BackupChip> {
        match self {
            BackupMemory::None => None,
            BackupMemory::Sram(c) => Some(c),
            BackupMemory::Flash(c) => Some(c),
            BackupMemory::Eeprom(c) => Some(c),
        }
    }

    /// The chip in the 0x0E000000 window (SRAM or Flash), if any.
    fn window_chip(&self) -> Option<&dyn BackupChip> {
        match self {
            BackupMemory::Sram(c) => Some(c),
            BackupMemory::Flash(c) => Some(c),
            _ => None,
        }
    }

    fn window_chip_mut(&mut self) -> Option<&mut dyn BackupChip> {
        match self {
            BackupMemory::Sram(c) => Some(c),
            BackupMemory::Flash(c) => Some(c),
            _ => None,
        }
    }

    pub fn is_eeprom(&self) -> bool {
        matches!(self, BackupMemory::Eeprom(_))
    }

    /// A byte read in the SRAM/Flash window (0xFF without such a chip).
    pub fn window_read(&mut self, offset: u32) -> u8 {
        self.window_chip_mut().map_or(NO_CHIP, |c| c.read(offset))
    }

    pub fn window_peek(&self, offset: u32) -> u8 {
        self.window_chip().map_or(NO_CHIP, |c| c.peek(offset))
    }

    /// A byte write in the SRAM/Flash window (ignored without such a chip).
    pub fn window_write(&mut self, offset: u32, value: u8) {
        if let Some(c) = self.window_chip_mut() {
            c.write(offset, value);
        }
    }

    /// One EEPROM bit (call only when [`Self::is_eeprom`]; otherwise reads 1).
    pub fn eeprom_read(&mut self) -> u8 {
        match self {
            BackupMemory::Eeprom(e) => e.read(0),
            _ => 1,
        }
    }

    pub fn eeprom_peek(&self) -> u8 {
        match self {
            BackupMemory::Eeprom(e) => e.peek(0),
            _ => 1,
        }
    }

    pub fn eeprom_write(&mut self, bit: u8) {
        if let BackupMemory::Eeprom(e) = self {
            e.write(0, bit);
        }
    }

    /// A DMA3 transfer of `units` halfwords to the EEPROM is starting.
    pub fn note_eeprom_dma(&mut self, units: u32) {
        if let BackupMemory::Eeprom(e) = self {
            e.note_dma_length(units);
        }
    }

    pub fn take_warnings(&mut self) -> Vec<String> {
        match self {
            BackupMemory::Eeprom(e) => e.take_warnings(),
            _ => Vec::new(),
        }
    }

    pub fn save_data(&self) -> Option<Vec<u8>> {
        self.chip()?.save_data().map(<[u8]>::to_vec)
    }

    pub fn load_save(&mut self, data: &[u8]) -> Result<(), SaveError> {
        self.chip_mut().ok_or(SaveError::NoBackup)?.load_save(data)
    }

    pub fn take_dirty(&mut self) -> bool {
        self.chip_mut().is_some_and(|c| c.take_dirty())
    }

    /// The chip kind first, so a state can never be loaded into a different chip.
    fn tag(&self) -> u8 {
        match self {
            BackupMemory::None => 0,
            BackupMemory::Sram(_) => 1,
            BackupMemory::Flash(f) if f.save_data().map_or(0, <[u8]>::len) == FLASH64_SIZE => 2,
            BackupMemory::Flash(_) => 3,
            BackupMemory::Eeprom(_) => 4,
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u8(self.tag());
        if let Some(c) = self.chip() {
            c.save_state(w);
        }
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        if r.u8()? != self.tag() {
            return Err(StateError::WrongMachine("backup chip"));
        }
        match self.chip_mut() {
            Some(c) => c.load_state(r),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_memory_dispatch() {
        let mut none = BackupMemory::new(BackupType::None);
        assert_eq!(none.window_read(0), 0xFF);
        none.window_write(0, 1);
        assert_eq!(none.save_data(), None);
        assert_eq!(none.load_save(&[0; 4]), Err(SaveError::NoBackup));
        assert!(!none.take_dirty());

        let mut sram = BackupMemory::new(BackupType::Sram);
        sram.window_write(3, 4);
        assert_eq!(sram.window_peek(3), 4);
        assert!(sram.take_dirty());
        assert_eq!(sram.save_data().map(|d| d.len()), Some(SRAM_SIZE));

        let mut eeprom = BackupMemory::new(BackupType::Eeprom);
        assert_eq!(
            eeprom.window_read(0),
            0xFF,
            "EEPROM carts have no SRAM window"
        );
        assert_eq!(eeprom.save_data(), None, "size unknown yet");
        eeprom.note_eeprom_dma(9);
        assert_eq!(eeprom.save_data().map(|d| d.len()), Some(EEPROM_SMALL));
        assert_eq!(eeprom.eeprom_read(), 1);
    }

    #[test]
    fn a_state_of_another_chip_is_refused() {
        let mut w = StateWriter::new();
        BackupMemory::new(BackupType::Flash64).save_state(&mut w);
        let bytes = w.into_bytes();
        let mut f128 = BackupMemory::new(BackupType::Flash128);
        assert!(f128.load_state(&mut StateReader::new(&bytes)).is_err());
        let mut f64k = BackupMemory::new(BackupType::Flash64);
        assert!(f64k.load_state(&mut StateReader::new(&bytes)).is_ok());
    }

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
