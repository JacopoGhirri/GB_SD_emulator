//! Serial EEPROM backup, 512 B or 8 KiB (GBATEK "GBA Cart Backup EEPROM").
//!
//! The chip hangs off bit 0 of the GamePak data bus. Software talks to it with DMA3, one halfword
//! per bit (only bit 0 counts), most significant bit first:
//! - read request: `11`, the block address (6 bits for 512 B, 14 bits for 8 KiB of which only the
//!   low 10 are used), a `0` stop bit: 9 or 17 bits. The chip then answers 68 bits: 4 to ignore,
//!   then the 64 data bits of the 8-byte block.
//! - write request: `10`, the address, 64 data bits, a `0` stop bit: 73 or 81 bits. The block is
//!   replaced (the chip erases it itself).
//!
//! Outside a read answer the chip returns 1 ("ready"). GBATEK: a write takes about 108,368 cycles
//! and software reads until bit 0 becomes 1; we complete writes instantly, so the first poll
//! already sees ready (unverified against games that might wait for a busy 0 first; logged).
//!
//! **Size.** Nothing in the chip or the ROM says which size it is ("there seems to be no
//! autodetection mechanism"). We take it from the first DMA3 transfer *to* the chip: 9 or 73
//! halfwords mean 512 B, 17 or 81 mean 8 KiB ([`Eeprom::note_dma_length`]). A save file of 512 or
//! 8192 bytes also fixes it. A bit stream with neither (CPU-driven, unusual) assumes 8 KiB with a
//! warning (unverified).
//!
//! **Save-file layout.** Block `k` is bytes `8k..8k+8`; the first data bit on the wire is bit 7 of
//! the first byte. This is the layout other emulators' `.sav` files use (unverified against a
//! hardware dump; logged).
//!
//! Malformed streams (a request starting with `0`, a stop bit of 1) are dropped and the chip
//! returns to waiting for a request; nothing here can panic on software input.

use super::backup::{BackupChip, SaveError, EEPROM_LARGE, EEPROM_SMALL};
use crate::state::{StateError, StateReader, StateWriter};

/// The two sizes, and how many address bits each request carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EepromSize {
    /// 512 bytes, 6-bit addresses.
    Small,
    /// 8 KiB, 14-bit addresses (low 10 bits used).
    Large,
}

impl EepromSize {
    fn bytes(self) -> usize {
        match self {
            EepromSize::Small => EEPROM_SMALL,
            EepromSize::Large => EEPROM_LARGE,
        }
    }

    fn address_bits(self) -> u32 {
        match self {
            EepromSize::Small => 6,
            EepromSize::Large => 14,
        }
    }

    /// Mask applied to the received address: 64 blocks, or 1024 blocks (GBATEK: upper 4 bits of
    /// the 14 are unused).
    fn block_mask(self) -> u32 {
        (self.bytes() / BLOCK_BYTES) as u32 - 1
    }

    /// Request lengths in bits: (read request, write request).
    fn request_bits(self) -> (u32, u32) {
        let a = self.address_bits();
        (2 + a + 1, 2 + a + DATA_BITS + 1)
    }

    fn from_dma_length(units: u32) -> Option<EepromSize> {
        match units {
            9 | 73 => Some(EepromSize::Small),
            17 | 81 => Some(EepromSize::Large),
            _ => None,
        }
    }
}

const BLOCK_BYTES: usize = 8;
const DATA_BITS: u32 = 64;
/// Bits ignored at the start of a read answer.
const ANSWER_JUNK_BITS: u32 = 4;
const ANSWER_BITS: u32 = ANSWER_JUNK_BITS + DATA_BITS;
/// The longest request (8 KiB write) is 81 bits: a u128 shift register holds it.
const MAX_REQUEST_BITS: u32 = 81;
const ERASED: u8 = 0xFF;

pub struct Eeprom {
    size: Option<EepromSize>,
    /// Empty until the size is known.
    data: Vec<u8>,
    /// Bits received for the current request, newest in bit 0.
    incoming: u128,
    incoming_len: u32,
    /// Block being answered and the next answer bit (`ANSWER_BITS` = no answer pending).
    answer_block: u32,
    answer_pos: u32,
    dirty: bool,
    warnings: Vec<String>,
    warned_mismatch: bool,
}

impl Default for Eeprom {
    fn default() -> Self {
        Eeprom::new()
    }
}

impl Eeprom {
    pub fn new() -> Eeprom {
        Eeprom {
            size: None,
            data: Vec::new(),
            incoming: 0,
            incoming_len: 0,
            answer_block: 0,
            answer_pos: ANSWER_BITS,
            dirty: false,
            warnings: Vec::new(),
            warned_mismatch: false,
        }
    }

    pub fn size(&self) -> Option<EepromSize> {
        self.size
    }

    fn set_size(&mut self, size: EepromSize) {
        self.size = Some(size);
        self.data = vec![ERASED; size.bytes()];
    }

    /// A DMA3 transfer of `units` halfwords to the chip is starting. The first one decides the
    /// size; later ones of the other size only warn (once).
    pub fn note_dma_length(&mut self, units: u32) {
        match (EepromSize::from_dma_length(units), self.size) {
            (Some(s), None) => self.set_size(s),
            (Some(s), Some(known)) if s != known && !self.warned_mismatch => {
                self.warned_mismatch = true;
                self.warnings.push(format!(
                    "EEPROM: a {units}-bit request does not match the {} B size found earlier",
                    known.bytes()
                ));
            }
            (None, _) => self.warnings.push(format!(
                "EEPROM: DMA of {units} units is not a known request length (9, 17, 73, 81)"
            )),
            _ => {}
        }
    }

    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }

    fn size_or_default(&mut self) -> EepromSize {
        if let Some(s) = self.size {
            return s;
        }
        self.warnings.push(
            "EEPROM accessed before any DMA or save file told its size: assuming 8 KiB".into(),
        );
        self.set_size(EepromSize::Large);
        EepromSize::Large
    }

    fn answer_bit(&self) -> u8 {
        if self.answer_pos >= ANSWER_BITS {
            return 1; // ready
        }
        if self.answer_pos < ANSWER_JUNK_BITS {
            return 0;
        }
        let i = self.answer_pos - ANSWER_JUNK_BITS;
        let byte = self.data[self.answer_block as usize * BLOCK_BYTES + (i / 8) as usize];
        (byte >> (7 - i % 8)) & 1
    }

    /// Bit `i` of the received request, counting from the first bit sent.
    fn request_bit(&self, i: u32) -> u32 {
        ((self.incoming >> (self.incoming_len - 1 - i)) & 1) as u32
    }

    /// `len` bits starting at bit `from` of the request, as a number (MSB first).
    fn request_field(&self, from: u32, len: u32) -> u64 {
        (0..len).fold(0u64, |acc, i| {
            acc << 1 | u64::from(self.request_bit(from + i))
        })
    }

    fn reset_request(&mut self) {
        self.incoming = 0;
        self.incoming_len = 0;
    }

    fn receive(&mut self, bit: u8) {
        let size = self.size_or_default();
        // A new request cancels an answer the software stopped reading.
        self.answer_pos = ANSWER_BITS;
        self.incoming = self.incoming << 1 | u128::from(bit & 1);
        self.incoming_len += 1;
        // Every request starts with a 1.
        if self.incoming_len == 1 && bit & 1 == 0 {
            self.reset_request();
            return;
        }
        if self.incoming_len < 2 {
            return;
        }
        let is_read = self.request_bit(1) == 1;
        let (read_len, write_len) = size.request_bits();
        let want = if is_read { read_len } else { write_len };
        if self.incoming_len < want {
            return;
        }
        let stop_ok = self.request_bit(want - 1) == 0;
        let block = self.request_field(2, size.address_bits()) as u32 & size.block_mask();
        if stop_ok {
            if is_read {
                self.answer_block = block;
                self.answer_pos = 0;
            } else {
                let data = self.request_field(2 + size.address_bits(), DATA_BITS);
                let at = block as usize * BLOCK_BYTES;
                let bytes = data.to_be_bytes();
                if self.data[at..at + BLOCK_BYTES] != bytes {
                    self.data[at..at + BLOCK_BYTES].copy_from_slice(&bytes);
                    self.dirty = true;
                }
            }
        }
        self.reset_request();
    }
}

impl BackupChip for Eeprom {
    /// One bit of the answer (bit 0); the offset is irrelevant on a serial chip.
    fn read(&mut self, _offset: u32) -> u8 {
        let bit = self.answer_bit();
        if self.answer_pos < ANSWER_BITS {
            self.answer_pos += 1;
        }
        bit
    }

    fn peek(&self, _offset: u32) -> u8 {
        self.answer_bit()
    }

    fn write(&mut self, _offset: u32, value: u8) {
        self.receive(value);
    }

    fn save_data(&self) -> Option<&[u8]> {
        self.size.map(|_| self.data.as_slice())
    }

    fn load_save(&mut self, data: &[u8]) -> Result<(), SaveError> {
        let fits = match self.size {
            None => data.len() == EEPROM_SMALL || data.len() == EEPROM_LARGE,
            Some(s) => data.len() == s.bytes(),
        };
        if !fits {
            let expected: &'static [usize] = match self.size {
                None => &[EEPROM_SMALL, EEPROM_LARGE],
                Some(EepromSize::Small) => &[EEPROM_SMALL],
                Some(EepromSize::Large) => &[EEPROM_LARGE],
            };
            return Err(SaveError::WrongSize {
                got: data.len(),
                expected,
            });
        }
        if self.size.is_none() {
            self.set_size(if data.len() == EEPROM_SMALL {
                EepromSize::Small
            } else {
                EepromSize::Large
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
        w.u8(match self.size {
            None => 0,
            Some(EepromSize::Small) => 1,
            Some(EepromSize::Large) => 2,
        });
        w.bytes(&self.data);
        w.u64(self.incoming as u64);
        w.u64((self.incoming >> 64) as u64);
        w.u32(self.incoming_len);
        w.u32(self.answer_block);
        w.u32(self.answer_pos);
    }

    fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let size = match r.u8()? {
            0 => None,
            1 => Some(EepromSize::Small),
            2 => Some(EepromSize::Large),
            _ => return Err(StateError::Corrupt("EEPROM size")),
        };
        let mut data = vec![0; size.map_or(0, EepromSize::bytes)];
        r.bytes(&mut data)?;
        let incoming = u128::from(r.u64()?) | u128::from(r.u64()?) << 64;
        let incoming_len = r.u32()?;
        let answer_block = r.u32()?;
        let answer_pos = r.u32()?;
        let blocks = data.len() / BLOCK_BYTES;
        if incoming_len >= MAX_REQUEST_BITS
            || answer_pos > ANSWER_BITS
            || (answer_pos < ANSWER_BITS && answer_block as usize >= blocks)
        {
            return Err(StateError::Corrupt("EEPROM request"));
        }
        self.size = size;
        self.data = data;
        self.incoming = incoming;
        self.incoming_len = incoming_len;
        self.answer_block = answer_block;
        self.answer_pos = answer_pos;
        self.dirty = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(e: &mut Eeprom, bits: &[u8]) {
        for b in bits {
            e.write(0, *b);
        }
    }

    fn bits_of(value: u64, n: u32) -> Vec<u8> {
        (0..n).rev().map(|i| ((value >> i) & 1) as u8).collect()
    }

    fn write_request(size: EepromSize, block: u32, data: u64) -> Vec<u8> {
        let mut v = vec![1, 0];
        v.extend(bits_of(u64::from(block), size.address_bits()));
        v.extend(bits_of(data, 64));
        v.push(0);
        v
    }

    fn read_request(size: EepromSize, block: u32) -> Vec<u8> {
        let mut v = vec![1, 1];
        v.extend(bits_of(u64::from(block), size.address_bits()));
        v.push(0);
        v
    }

    fn read_answer(e: &mut Eeprom) -> (Vec<u8>, u64) {
        let junk: Vec<u8> = (0..4).map(|_| e.read(0)).collect();
        let data = (0..64).fold(0u64, |acc, _| acc << 1 | u64::from(e.read(0)));
        (junk, data)
    }

    fn sized(size: EepromSize) -> Eeprom {
        let mut e = Eeprom::new();
        let (_, w) = size.request_bits();
        e.note_dma_length(w);
        e
    }

    #[test]
    fn request_lengths_match_gbatek() {
        assert_eq!(EepromSize::Small.request_bits(), (9, 73));
        assert_eq!(EepromSize::Large.request_bits(), (17, 81));
    }

    #[test]
    fn write_then_read_both_sizes() {
        for (size, block) in [(EepromSize::Small, 0x3F), (EepromSize::Large, 0x3FF)] {
            let mut e = sized(size);
            let value = 0x0123_4567_89AB_CDEF;
            send(&mut e, &write_request(size, block, value));
            assert!(e.take_dirty());
            assert_eq!(e.read(0), 1, "ready at once");
            send(&mut e, &read_request(size, block));
            let (junk, data) = read_answer(&mut e);
            assert_eq!(junk, [0, 0, 0, 0]);
            assert_eq!(data, value, "{size:?}");
            assert_eq!(e.read(0), 1, "ready after the answer");
            // MSB first on the wire = bit 7 of the first byte in the file.
            let at = block as usize * 8;
            assert_eq!(
                &e.save_data().unwrap()[at..at + 8],
                &value.to_be_bytes(),
                "{size:?}"
            );
        }
    }

    #[test]
    fn large_chip_ignores_the_upper_four_address_bits() {
        let mut e = sized(EepromSize::Large);
        send(&mut e, &write_request(EepromSize::Large, 0x3C05, 42));
        send(&mut e, &read_request(EepromSize::Large, 0x0005));
        assert_eq!(read_answer(&mut e).1, 42);
    }

    #[test]
    fn size_comes_from_the_first_dma_length() {
        for (units, want) in [
            (9, EepromSize::Small),
            (73, EepromSize::Small),
            (17, EepromSize::Large),
            (81, EepromSize::Large),
        ] {
            let mut e = Eeprom::new();
            e.note_dma_length(units);
            assert_eq!(e.size(), Some(want));
            assert_eq!(e.save_data().unwrap().len(), want.bytes());
        }
        // The first one wins; a different later length only warns, once.
        let mut e = Eeprom::new();
        e.note_dma_length(9);
        e.note_dma_length(81);
        e.note_dma_length(17);
        assert_eq!(e.size(), Some(EepromSize::Small));
        assert_eq!(e.take_warnings().len(), 1);
        // Unknown lengths warn and decide nothing.
        let mut e = Eeprom::new();
        e.note_dma_length(68);
        assert_eq!(e.size(), None);
        assert_eq!(e.take_warnings().len(), 1);
        assert_eq!(e.save_data(), None);
    }

    #[test]
    fn unknown_size_defaults_to_8k_with_a_warning() {
        let mut e = Eeprom::new();
        e.write(0, 1);
        assert_eq!(e.size(), Some(EepromSize::Large));
        assert_eq!(e.take_warnings().len(), 1);
    }

    #[test]
    fn malformed_requests_are_dropped_without_panicking() {
        let size = EepromSize::Small;
        let mut e = sized(size);
        send(&mut e, &write_request(size, 1, 7));
        // Stop bit 1: the write is ignored.
        let mut bad = write_request(size, 1, 99);
        *bad.last_mut().unwrap() = 1;
        send(&mut e, &bad);
        // Leading zeros are skipped as noise.
        send(&mut e, &[0, 0, 0]);
        // A truncated read request followed by a full one: the stream re-synchronises only at
        // request boundaries, so send exactly the missing bits to finish the broken one.
        send(&mut e, &read_request(size, 1)[..5]);
        send(&mut e, &[0, 0, 0, 1]); // completes a 9-bit request whose stop bit is 1: dropped
        send(&mut e, &read_request(size, 1));
        assert_eq!(read_answer(&mut e).1, 7);
        // Garbage of every length never panics and leaves the chip usable.
        for n in 0..200u32 {
            let bits: Vec<u8> = (0..n).map(|i| ((i * 7 + n) % 3 == 0) as u8).collect();
            send(&mut e, &bits);
            for _ in 0..n % 70 {
                e.read(0);
            }
        }
        let mut e = sized(size);
        send(&mut e, &read_request(size, 2)[..4]);
        assert_eq!(e.read(0), 1, "no answer for an incomplete request");
    }

    #[test]
    fn load_save_fixes_the_size_and_checks_it() {
        let mut e = Eeprom::new();
        assert_eq!(
            e.load_save(&[0; 100]),
            Err(SaveError::WrongSize {
                got: 100,
                expected: &[EEPROM_SMALL, EEPROM_LARGE]
            })
        );
        assert_eq!(e.size(), None);
        let mut file = vec![0u8; EEPROM_SMALL];
        file[8..16].copy_from_slice(&0xAAu64.to_be_bytes());
        e.load_save(&file).unwrap();
        assert_eq!(e.size(), Some(EepromSize::Small));
        send(&mut e, &read_request(EepromSize::Small, 1));
        assert_eq!(read_answer(&mut e).1, 0xAA);
        assert!(e.load_save(&[0; EEPROM_LARGE]).is_err());
        assert!(e.load_save(&[0; EEPROM_SMALL]).is_ok());
    }

    #[test]
    fn state_round_trip_mid_answer() {
        let size = EepromSize::Large;
        let mut e = sized(size);
        send(&mut e, &write_request(size, 9, u64::MAX - 5));
        send(&mut e, &read_request(size, 9));
        for _ in 0..10 {
            e.read(0);
        }
        let mut w = StateWriter::new();
        e.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut back = Eeprom::new();
        back.load_state(&mut StateReader::new(&bytes)).unwrap();
        let rest: Vec<u8> = (0..60).map(|_| back.read(0)).collect();
        let want: Vec<u8> = (0..60).map(|_| e.read(0)).collect();
        assert_eq!(rest, want);
        assert_eq!(back.save_data(), e.save_data());
        // Mid-request too.
        let mut e = sized(size);
        send(&mut e, &read_request(size, 3)[..10]);
        let mut w = StateWriter::new();
        e.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut back = Eeprom::new();
        back.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(back.incoming_len, 10);
        // Corrupt values are refused.
        let mut bad = bytes.clone();
        bad[0] = 3;
        assert!(Eeprom::new()
            .load_state(&mut StateReader::new(&bad))
            .is_err());
        assert!(Eeprom::new()
            .load_state(&mut StateReader::new(&bytes[..20]))
            .is_err());
    }
}
