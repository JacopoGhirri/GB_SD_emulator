//! 64 KiB and 128 KiB Flash backup (GBATEK "GBA Cart Backup Flash ROM").
//!
//! The chip is driven by byte writes to the 64 KiB window at 0x0E000000. Every command starts with
//! the unlock pair `[5555h] = AAh`, `[2AAAh] = 55h`, then a command byte at 5555h:
//! - `90h` enter ID mode (offset 0 reads the manufacturer, offset 1 the device), `F0h` leave it;
//! - `80h` erase prefix, then a second unlock pair and `10h` at 5555h (whole chip) or `30h` at
//!   `n000h` (the 4 KiB sector containing the written address);
//! - `A0h` program: the next write stores one byte (programming can only clear bits; erase sets
//!   them back to 1, which is why erased Flash reads 0xFF);
//! - `B0h` bank switch (128 KiB chips only): the next write to 0000h selects the 64 KiB bank.
//!
//! Erase and program complete instantly. Real chips take milliseconds and software polls until
//! the byte reads back as expected (GBATEK "wait until ... (or timeout)"); instant completion
//! satisfies that loop, and jsmolka's flash tests poll the same way. Decision recorded in
//! `docs/log/gba-05.md`; revisit only if a game needs the delay.
//!
//! Atmel parts (128-byte page writes without `A0h`) are not emulated: we report a part that uses
//! the single-byte protocol, which every game's SDK driver supports.

use super::backup::{BackupChip, SaveError, FLASH128_SIZE, FLASH64_SIZE};
use crate::state::{StateError, StateReader, StateWriter};

/// Command addresses, as offsets into the 64 KiB window.
const CMD_ADDR_1: u32 = 0x5555;
const CMD_ADDR_2: u32 = 0x2AAA;
const UNLOCK_1: u8 = 0xAA;
const UNLOCK_2: u8 = 0x55;
const CMD_ID_ENTER: u8 = 0x90;
const CMD_ID_EXIT: u8 = 0xF0;
const CMD_ERASE_PREFIX: u8 = 0x80;
const CMD_ERASE_CHIP: u8 = 0x10;
const CMD_ERASE_SECTOR: u8 = 0x30;
const CMD_PROGRAM: u8 = 0xA0;
const CMD_BANK: u8 = 0xB0;
/// The bank register is written at 0E000000h (GBATEK).
const BANK_ADDR: u32 = 0x0000;

const WINDOW_MASK: u32 = 0xFFFF;
const BANK_SIZE: usize = 0x1_0000;
const SECTOR_MASK: u32 = 0xF000;
const SECTOR_SIZE: usize = 0x1000;
const ERASED: u8 = 0xFF;

/// ID mode offsets.
const ID_MANUFACTURER: u32 = 0;
const ID_DEVICE: u32 = 1;

/// Chip IDs from GBATEK's table (device in the high byte, manufacturer in the low byte):
/// 64 KiB: Panasonic 1B32h (16 x 4 KiB sectors, single-byte program); 128 KiB: Sanyo 1362h.
/// Which part a given game shipped with is unverified; both use the protocol modelled here.
const PANASONIC_64K: (u8, u8) = (0x32, 0x1B);
const SANYO_128K: (u8, u8) = (0x62, 0x13);

/// Where the command decoder is. Any write that does not continue a sequence returns to `Ready`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlashState {
    Ready,
    /// Saw `[5555h] = AAh`.
    Cmd1,
    /// Saw the unlock pair; the next write at 5555h is a command.
    Cmd2,
    /// Saw `80h`: waiting for the second unlock pair.
    EraseReady,
    EraseCmd1,
    /// Waiting for `10h` (chip) or `30h` (sector).
    EraseCmd2,
    /// Saw `A0h`: the next write programs one byte.
    Program,
    /// Saw `B0h`: the next write to 0000h selects the bank.
    BankSelect,
}

impl FlashState {
    const ALL: [FlashState; 8] = [
        FlashState::Ready,
        FlashState::Cmd1,
        FlashState::Cmd2,
        FlashState::EraseReady,
        FlashState::EraseCmd1,
        FlashState::EraseCmd2,
        FlashState::Program,
        FlashState::BankSelect,
    ];

    fn to_u8(self) -> u8 {
        Self::ALL.iter().position(|s| *s == self).unwrap_or(0) as u8
    }

    fn from_u8(v: u8) -> Option<FlashState> {
        Self::ALL.get(v as usize).copied()
    }
}

pub struct Flash {
    data: Vec<u8>,
    state: FlashState,
    id_mode: bool,
    /// Selected 64 KiB bank (always 0 on 64 KiB chips).
    bank: u8,
    /// (manufacturer, device).
    id: (u8, u8),
    dirty: bool,
}

impl Flash {
    pub fn new_64k() -> Flash {
        Flash::with(FLASH64_SIZE, PANASONIC_64K)
    }

    pub fn new_128k() -> Flash {
        Flash::with(FLASH128_SIZE, SANYO_128K)
    }

    fn with(size: usize, id: (u8, u8)) -> Flash {
        Flash {
            data: vec![ERASED; size],
            state: FlashState::Ready,
            id_mode: false,
            bank: 0,
            id,
            dirty: false,
        }
    }

    pub fn state(&self) -> FlashState {
        self.state
    }

    pub fn id_mode(&self) -> bool {
        self.id_mode
    }

    pub fn bank(&self) -> u8 {
        self.bank
    }

    fn banks(&self) -> usize {
        self.data.len() / BANK_SIZE
    }

    fn index(&self, offset: u32) -> usize {
        usize::from(self.bank) * BANK_SIZE + (offset & WINDOW_MASK) as usize
    }

    fn fill(&mut self, range: std::ops::Range<usize>, value: u8) {
        if self.data[range.clone()].iter().any(|b| *b != value) {
            self.data[range].fill(value);
            self.dirty = true;
        }
    }

    /// The decoder step for a write; returns the next state.
    fn command(&mut self, off: u32, value: u8) -> FlashState {
        use FlashState::*;
        match self.state {
            Ready if off == CMD_ADDR_1 && value == UNLOCK_1 => Cmd1,
            // Macronix "terminate command" (GBATEK): a lone F0h at 5555h ends the current
            // command; harmless on the parts we report, and it also leaves ID mode.
            Ready if off == CMD_ADDR_1 && value == CMD_ID_EXIT => {
                self.id_mode = false;
                Ready
            }
            Cmd1 if off == CMD_ADDR_2 && value == UNLOCK_2 => Cmd2,
            Cmd2 if off == CMD_ADDR_1 => match value {
                CMD_ID_ENTER => {
                    self.id_mode = true;
                    Ready
                }
                CMD_ID_EXIT => {
                    self.id_mode = false;
                    Ready
                }
                CMD_ERASE_PREFIX => EraseReady,
                CMD_PROGRAM => Program,
                CMD_BANK if self.banks() > 1 => BankSelect,
                _ => Ready,
            },
            EraseReady if off == CMD_ADDR_1 && value == UNLOCK_1 => EraseCmd1,
            EraseCmd1 if off == CMD_ADDR_2 && value == UNLOCK_2 => EraseCmd2,
            EraseCmd2 if off == CMD_ADDR_1 && value == CMD_ERASE_CHIP => {
                let len = self.data.len();
                self.fill(0..len, ERASED);
                Ready
            }
            EraseCmd2 if value == CMD_ERASE_SECTOR => {
                // The sector containing the written address, in the selected bank.
                let start = self.index(off & SECTOR_MASK);
                self.fill(start..start + SECTOR_SIZE, ERASED);
                Ready
            }
            Program => {
                let i = self.index(off);
                let new = self.data[i] & value;
                if new != self.data[i] {
                    self.data[i] = new;
                    self.dirty = true;
                }
                Ready
            }
            BankSelect if off == BANK_ADDR => {
                self.bank = value & (self.banks() as u8 - 1);
                Ready
            }
            _ => Ready,
        }
    }
}

impl BackupChip for Flash {
    fn read(&mut self, offset: u32) -> u8 {
        self.peek(offset)
    }

    fn peek(&self, offset: u32) -> u8 {
        let off = offset & WINDOW_MASK;
        if self.id_mode {
            match off {
                ID_MANUFACTURER => return self.id.0,
                ID_DEVICE => return self.id.1,
                _ => {}
            }
        }
        self.data[self.index(off)]
    }

    fn write(&mut self, offset: u32, value: u8) {
        self.state = self.command(offset & WINDOW_MASK, value);
    }

    fn save_data(&self) -> Option<&[u8]> {
        Some(&self.data)
    }

    fn load_save(&mut self, data: &[u8]) -> Result<(), SaveError> {
        if data.len() != self.data.len() {
            let expected: &'static [usize] = if self.data.len() == FLASH64_SIZE {
                &[FLASH64_SIZE]
            } else {
                &[FLASH128_SIZE]
            };
            return Err(SaveError::WrongSize {
                got: data.len(),
                expected,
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
        w.u8(self.state.to_u8());
        w.bool(self.id_mode);
        w.u8(self.bank);
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let mut data = vec![0; self.data.len()];
        r.bytes(&mut data)?;
        let state = FlashState::from_u8(r.u8()?).ok_or(StateError::Corrupt("flash state"))?;
        let id_mode = r.bool()?;
        let bank = r.u8()?;
        if usize::from(bank) >= self.banks() {
            return Err(StateError::Corrupt("flash bank"));
        }
        self.data = data;
        self.state = state;
        self.id_mode = id_mode;
        self.bank = bank;
        self.dirty = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use FlashState::*;

    fn unlock(f: &mut Flash) {
        f.write(CMD_ADDR_1, UNLOCK_1);
        f.write(CMD_ADDR_2, UNLOCK_2);
    }

    fn cmd(f: &mut Flash, c: u8) {
        unlock(f);
        f.write(CMD_ADDR_1, c);
    }

    fn program(f: &mut Flash, off: u32, v: u8) {
        cmd(f, CMD_PROGRAM);
        f.write(off, v);
    }

    #[test]
    fn every_transition_of_the_decoder() {
        let mut f = Flash::new_128k();
        f.write(CMD_ADDR_1, UNLOCK_1);
        assert_eq!(f.state(), Cmd1);
        f.write(CMD_ADDR_2, UNLOCK_2);
        assert_eq!(f.state(), Cmd2);
        f.write(CMD_ADDR_1, CMD_ERASE_PREFIX);
        assert_eq!(f.state(), EraseReady);
        f.write(CMD_ADDR_1, UNLOCK_1);
        assert_eq!(f.state(), EraseCmd1);
        f.write(CMD_ADDR_2, UNLOCK_2);
        assert_eq!(f.state(), EraseCmd2);
        f.write(CMD_ADDR_1, CMD_ERASE_CHIP);
        assert_eq!(f.state(), Ready);
        cmd(&mut f, CMD_PROGRAM);
        assert_eq!(f.state(), Program);
        f.write(0, 0);
        assert_eq!(f.state(), Ready);
        cmd(&mut f, CMD_BANK);
        assert_eq!(f.state(), BankSelect);
        f.write(BANK_ADDR, 1);
        assert_eq!((f.state(), f.bank()), (Ready, 1));
        cmd(&mut f, CMD_ID_ENTER);
        assert_eq!((f.state(), f.id_mode()), (Ready, true));
        cmd(&mut f, CMD_ID_EXIT);
        assert_eq!((f.state(), f.id_mode()), (Ready, false));
    }

    #[test]
    fn wrong_sequences_reset_to_ready_without_side_effects() {
        // For each state, a write that does not continue it returns to Ready.
        let prefixes: [&[(u32, u8)]; 6] = [
            &[(CMD_ADDR_1, UNLOCK_1)],
            &[(CMD_ADDR_1, UNLOCK_1), (CMD_ADDR_2, UNLOCK_2)],
            &[
                (CMD_ADDR_1, UNLOCK_1),
                (CMD_ADDR_2, UNLOCK_2),
                (CMD_ADDR_1, CMD_ERASE_PREFIX),
            ],
            &[
                (CMD_ADDR_1, UNLOCK_1),
                (CMD_ADDR_2, UNLOCK_2),
                (CMD_ADDR_1, CMD_ERASE_PREFIX),
                (CMD_ADDR_1, UNLOCK_1),
            ],
            &[
                (CMD_ADDR_1, UNLOCK_1),
                (CMD_ADDR_2, UNLOCK_2),
                (CMD_ADDR_1, CMD_ERASE_PREFIX),
                (CMD_ADDR_1, UNLOCK_1),
                (CMD_ADDR_2, UNLOCK_2),
            ],
            &[
                (CMD_ADDR_1, UNLOCK_1),
                (CMD_ADDR_2, UNLOCK_2),
                (CMD_ADDR_1, CMD_BANK),
            ],
        ];
        for prefix in prefixes {
            let mut f = Flash::new_128k();
            program(&mut f, 0x1234, 0x00);
            for (a, v) in prefix {
                f.write(*a, *v);
            }
            assert_ne!(f.state(), Ready, "{prefix:?}");
            // A wrong address with a plausible value.
            f.write(0x1111, 0x55);
            assert_eq!(f.state(), Ready, "{prefix:?}");
            assert_eq!(f.peek(0x1234), 0x00, "no erase happened: {prefix:?}");
            assert_eq!(f.bank(), 0, "no bank switch: {prefix:?}");
        }
        // Unknown command byte.
        let mut f = Flash::new_64k();
        cmd(&mut f, 0x42);
        assert_eq!(f.state(), Ready);
        // A plain write without a command does not change memory.
        f.write(0x10, 0);
        assert_eq!(f.peek(0x10), ERASED);
    }

    #[test]
    fn id_mode_reads_the_chip_ids_and_only_at_offsets_0_and_1() {
        let mut f = Flash::new_64k();
        program(&mut f, 0, 0x12);
        cmd(&mut f, CMD_ID_ENTER);
        assert_eq!((f.peek(0), f.peek(1)), (0x32, 0x1B));
        assert_eq!(f.peek(0x1_0000), 0x32, "mirrored window");
        assert_eq!(f.peek(2), ERASED);
        cmd(&mut f, CMD_ID_EXIT);
        assert_eq!(f.peek(0), 0x12);

        let mut f = Flash::new_128k();
        cmd(&mut f, CMD_ID_ENTER);
        assert_eq!((f.peek(0), f.peek(1)), (0x62, 0x13));
        // Macronix-style lone F0h also leaves ID mode.
        f.write(CMD_ADDR_1, CMD_ID_EXIT);
        assert!(!f.id_mode());
    }

    #[test]
    fn programming_only_clears_bits() {
        let mut f = Flash::new_64k();
        program(&mut f, 0x40, 0xF0);
        assert_eq!(f.peek(0x40), 0xF0);
        program(&mut f, 0x40, 0x3C);
        assert_eq!(f.peek(0x40), 0x30, "AND of both values");
        assert!(f.take_dirty());
        program(&mut f, 0x40, 0xFF);
        assert!(!f.take_dirty(), "nothing changed");
    }

    #[test]
    fn chip_erase_clears_both_banks() {
        let mut f = Flash::new_128k();
        program(&mut f, 0xFFFF, 0);
        cmd(&mut f, CMD_BANK);
        f.write(BANK_ADDR, 1);
        program(&mut f, 0, 0);
        cmd(&mut f, CMD_ERASE_PREFIX);
        cmd(&mut f, CMD_ERASE_CHIP);
        assert!(f.save_data().unwrap().iter().all(|b| *b == ERASED));
    }

    #[test]
    fn sector_erase_takes_the_sector_of_the_written_address() {
        let mut f = Flash::new_64k();
        for off in [0x2FFF, 0x3000, 0x3FFF, 0x4000] {
            program(&mut f, off, 0);
        }
        cmd(&mut f, CMD_ERASE_PREFIX);
        unlock(&mut f);
        // Any address inside the sector selects it (GBATEK writes to n000h).
        f.write(0x3ABC, CMD_ERASE_SECTOR);
        assert_eq!(f.peek(0x2FFF), 0, "previous sector untouched");
        assert_eq!(f.peek(0x3000), ERASED, "first byte of the sector");
        assert_eq!(f.peek(0x3FFF), ERASED, "last byte of the sector");
        assert_eq!(f.peek(0x4000), 0, "next sector untouched");
    }

    #[test]
    fn sector_erase_respects_the_bank() {
        let mut f = Flash::new_128k();
        program(&mut f, 0, 0);
        cmd(&mut f, CMD_BANK);
        f.write(BANK_ADDR, 1);
        program(&mut f, 0, 0);
        cmd(&mut f, CMD_ERASE_PREFIX);
        unlock(&mut f);
        f.write(0, CMD_ERASE_SECTOR);
        assert_eq!(f.peek(0), ERASED, "bank 1 sector 0 erased");
        cmd(&mut f, CMD_BANK);
        f.write(BANK_ADDR, 0);
        assert_eq!(f.peek(0), 0, "bank 0 untouched");
    }

    #[test]
    fn bank_switching_is_128k_only_and_needs_address_0() {
        let mut f = Flash::new_64k();
        cmd(&mut f, CMD_BANK);
        assert_eq!(f.state(), Ready, "B0h ignored on 64 KiB parts");
        f.write(BANK_ADDR, 1);
        assert_eq!(f.bank(), 0);

        let mut f = Flash::new_128k();
        program(&mut f, 5, 1);
        cmd(&mut f, CMD_BANK);
        f.write(0x10, 1);
        assert_eq!(f.bank(), 0, "bank number must go to 0000h");
        cmd(&mut f, CMD_BANK);
        f.write(BANK_ADDR, 1);
        assert_eq!(f.peek(5), ERASED, "bank 1 is separate");
        program(&mut f, 5, 2);
        assert_eq!(f.save_data().unwrap()[0x1_0005], 2);
        cmd(&mut f, CMD_BANK);
        f.write(BANK_ADDR, 0);
        assert_eq!(f.peek(5), 1);
    }

    #[test]
    fn save_round_trip_and_wrong_sizes() {
        let mut f = Flash::new_128k();
        program(&mut f, 0x777, 0x0F);
        let saved = f.save_data().unwrap().to_vec();
        assert_eq!(saved.len(), FLASH128_SIZE);
        let mut back = Flash::new_128k();
        back.load_save(&saved).unwrap();
        assert_eq!(back.peek(0x777), 0x0F);
        assert!(back.load_save(&saved[..FLASH64_SIZE]).is_err());
        let mut small = Flash::new_64k();
        assert_eq!(
            small.load_save(&saved),
            Err(SaveError::WrongSize {
                got: FLASH128_SIZE,
                expected: &[FLASH64_SIZE]
            })
        );
    }

    #[test]
    fn state_round_trip_mid_command() {
        let mut f = Flash::new_128k();
        cmd(&mut f, CMD_BANK);
        f.write(BANK_ADDR, 1);
        program(&mut f, 3, 0x11);
        cmd(&mut f, CMD_ID_ENTER);
        unlock(&mut f);
        let mut w = StateWriter::new();
        f.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut back = Flash::new_128k();
        back.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(back.state(), Cmd2);
        assert!(back.id_mode());
        assert_eq!(back.bank(), 1);
        assert_eq!(back.save_data(), f.save_data());
        // A corrupt state number or bank is refused without changing the chip.
        let mut bad = bytes.clone();
        let n = bad.len();
        bad[n - 3] = 99;
        assert!(Flash::new_128k()
            .load_state(&mut StateReader::new(&bad))
            .is_err());
        let mut bad = bytes.clone();
        bad[n - 1] = 2;
        assert!(Flash::new_128k()
            .load_state(&mut StateReader::new(&bad))
            .is_err());
        assert!(Flash::new_128k()
            .load_state(&mut StateReader::new(&bytes[..n - 1]))
            .is_err());
    }
}
