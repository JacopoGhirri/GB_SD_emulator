//! The 192-byte cartridge header at the start of the ROM (GBATEK "GBA Cartridge Header").

/// Header size in bytes; the first instruction after it is at ROM offset 0xC0.
pub const HEADER_SIZE: usize = 0xC0;

const OFFSET_LOGO: usize = 0x04;
const OFFSET_TITLE: usize = 0xA0;
const OFFSET_GAME_CODE: usize = 0xAC;
const OFFSET_MAKER: usize = 0xB0;
const OFFSET_FIXED: usize = 0xB2;
const OFFSET_VERSION: usize = 0xBC;
const OFFSET_COMPLEMENT: usize = 0xBD;

/// Byte at 0xB2 that the real BIOS requires to be 0x96.
pub const FIXED_VALUE: u8 = 0x96;

/// First and last byte covered by the complement check (0xA0..=0xBC).
const CHECK_RANGE: std::ops::RangeInclusive<usize> = OFFSET_TITLE..=OFFSET_VERSION;
/// GBATEK: chk = 0; for i = A0h..BCh: chk = chk - [i]; chk = (chk - 19h) and FFh.
const CHECK_BIAS: u8 = 0x19;

/// The compressed Nintendo logo (156 bytes at 0x04). The real BIOS refuses to boot a ROM
/// without it; our HLE BIOS only warns. Same bytes as every GBA ROM carries.
pub const NINTENDO_LOGO: [u8; 156] = [
    0x24, 0xFF, 0xAE, 0x51, 0x69, 0x9A, 0xA2, 0x21, 0x3D, 0x84, 0x82, 0x0A, 0x84, 0xE4, 0x09, 0xAD,
    0x11, 0x24, 0x8B, 0x98, 0xC0, 0x81, 0x7F, 0x21, 0xA3, 0x52, 0xBE, 0x19, 0x93, 0x09, 0xCE, 0x20,
    0x10, 0x46, 0x4A, 0x4A, 0xF8, 0x27, 0x31, 0xEC, 0x58, 0xC7, 0xE8, 0x33, 0x82, 0xE3, 0xCE, 0xBF,
    0x85, 0xF4, 0xDF, 0x94, 0xCE, 0x4B, 0x09, 0xC1, 0x94, 0x56, 0x8A, 0xC0, 0x13, 0x72, 0xA7, 0xFC,
    0x9F, 0x84, 0x4D, 0x73, 0xA3, 0xCA, 0x9A, 0x61, 0x58, 0x97, 0xA3, 0x27, 0xFC, 0x03, 0x98, 0x76,
    0x23, 0x1D, 0xC7, 0x61, 0x03, 0x04, 0xAE, 0x56, 0xBF, 0x38, 0x84, 0x00, 0x40, 0xA7, 0x0E, 0xFD,
    0xFF, 0x52, 0xFE, 0x03, 0x6F, 0x95, 0x30, 0xF1, 0x97, 0xFB, 0xC0, 0x85, 0x60, 0xD6, 0x80, 0x25,
    0xA9, 0x63, 0xBE, 0x03, 0x01, 0x4E, 0x38, 0xE2, 0xF9, 0xA2, 0x34, 0xFF, 0xBB, 0x3E, 0x03, 0x44,
    0x78, 0x00, 0x90, 0xCB, 0x88, 0x11, 0x3A, 0x94, 0x65, 0xC0, 0x7C, 0x63, 0x87, 0xF0, 0x3C, 0xAF,
    0xD6, 0x25, 0xE4, 0x8B, 0x38, 0x0A, 0xAC, 0x72, 0x21, 0xD4, 0xF8, 0x07,
];

/// Parsed header fields. Parsing never fails once the ROM is long enough; problems are reported
/// through [`Header::warnings`] because the real BIOS would refuse the ROM but an HLE one boots it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    /// Game title, up to 12 ASCII characters (trailing NULs removed).
    pub title: String,
    /// Four-character game code, e.g. "ABCE".
    pub game_code: String,
    /// Two-character maker code.
    pub maker_code: String,
    pub version: u8,
    /// Value stored at 0xBD.
    pub complement: u8,
    /// Whether 0xBD matches the checksum of 0xA0..=0xBC.
    pub complement_ok: bool,
    pub logo_ok: bool,
    pub fixed_ok: bool,
}

/// Compute the header complement check byte over a ROM's header (needs at least 0xBD bytes).
pub fn compute_complement(rom: &[u8]) -> u8 {
    let sum = CHECK_RANGE.fold(0u8, |acc, i| acc.wrapping_sub(rom[i]));
    sum.wrapping_sub(CHECK_BIAS)
}

fn ascii_field(bytes: &[u8]) -> String {
    bytes
        .iter()
        .take_while(|&&b| b != 0)
        .map(|&b| {
            if (0x20..0x7F).contains(&b) {
                b as char
            } else {
                '?'
            }
        })
        .collect()
}

impl Header {
    /// Parse the header. `rom` must be at least [`HEADER_SIZE`] bytes (the caller checks).
    pub fn parse(rom: &[u8]) -> Header {
        let complement = rom[OFFSET_COMPLEMENT];
        Header {
            title: ascii_field(&rom[OFFSET_TITLE..OFFSET_GAME_CODE]),
            game_code: ascii_field(&rom[OFFSET_GAME_CODE..OFFSET_MAKER]),
            maker_code: ascii_field(&rom[OFFSET_MAKER..OFFSET_FIXED]),
            version: rom[OFFSET_VERSION],
            complement,
            complement_ok: complement == compute_complement(rom),
            logo_ok: rom[OFFSET_LOGO..OFFSET_LOGO + NINTENDO_LOGO.len()] == NINTENDO_LOGO,
            fixed_ok: rom[OFFSET_FIXED] == FIXED_VALUE,
        }
    }

    /// One line per header problem, for the warning list.
    pub fn warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.logo_ok {
            out.push("header: Nintendo logo is wrong (a real BIOS would refuse this ROM)".into());
        }
        if !self.fixed_ok {
            out.push("header: fixed byte at 0xB2 is not 0x96".into());
        }
        if !self.complement_ok {
            out.push(format!(
                "header: complement check byte 0x{:02X} is wrong (a real BIOS would refuse this ROM)",
                self.complement
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blank_rom() -> Vec<u8> {
        let mut rom = vec![0u8; 0x200];
        rom[OFFSET_LOGO..OFFSET_LOGO + 156].copy_from_slice(&NINTENDO_LOGO);
        rom[OFFSET_TITLE..OFFSET_TITLE + 4].copy_from_slice(b"TEST");
        rom[OFFSET_GAME_CODE..OFFSET_GAME_CODE + 4].copy_from_slice(b"ABCD");
        rom[OFFSET_MAKER..OFFSET_MAKER + 2].copy_from_slice(b"01");
        rom[OFFSET_FIXED] = FIXED_VALUE;
        rom[OFFSET_COMPLEMENT] = compute_complement(&rom);
        rom
    }

    #[test]
    fn complement_matches_the_gbatek_formula_by_hand() {
        let mut rom = vec![0u8; 0x100];
        // All zeros: 0 - 0x19 = 0xE7.
        assert_eq!(compute_complement(&rom), 0xE7);
        rom[0xA0] = 1;
        assert_eq!(compute_complement(&rom), 0xE6);
    }

    #[test]
    fn well_formed_header_has_no_warnings() {
        let h = Header::parse(&blank_rom());
        assert_eq!(h.title, "TEST");
        assert_eq!(h.game_code, "ABCD");
        assert_eq!(h.maker_code, "01");
        assert!(h.warnings().is_empty());
    }

    #[test]
    fn bad_logo_fixed_byte_and_complement_each_warn() {
        let mut rom = blank_rom();
        rom[OFFSET_LOGO] ^= 1;
        rom[OFFSET_FIXED] = 0;
        rom[OFFSET_COMPLEMENT] ^= 1;
        let h = Header::parse(&rom);
        assert!(!h.logo_ok && !h.fixed_ok && !h.complement_ok);
        assert_eq!(h.warnings().len(), 3);
    }

    #[test]
    fn non_ascii_title_bytes_become_question_marks() {
        let mut rom = blank_rom();
        rom[OFFSET_TITLE + 1] = 0xFF;
        assert_eq!(Header::parse(&rom).title, "T?ST");
    }
}
