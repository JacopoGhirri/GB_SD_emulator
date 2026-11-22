//! A tiny ROM builder for hand-assembled test programs (CLAUDE.md section 6).
//!
//! ```ignore
//! let rom = RomBuilder::new().arm(&[0xE3A0_0001]).build(); // mov r0, #1
//! ```
//!
//! Layout: the 192-byte header (valid logo, fixed byte, complement) whose first word is an ARM
//! branch to the code at 0xC0, then the ARM words, then the Thumb halfwords (padded to 4 bytes so
//! the code stays word aligned), then zero padding to a legal size (a multiple of 4 and at least
//! 0x200 bytes). Code starts in ARM state, like a real ROM.

#![allow(dead_code)]

use gba_core::cartridge::{compute_complement, FIXED_VALUE, HEADER_SIZE, NINTENDO_LOGO};

/// Smallest ROM the builder emits.
const MIN_ROM_SIZE: usize = 0x200;

/// ARM `b` opcode with condition AL; the offset is in words, relative to the instruction + 8.
const ARM_BRANCH_AL: u32 = 0xEA00_0000;

#[derive(Default)]
pub struct RomBuilder {
    arm: Vec<u32>,
    thumb: Vec<u16>,
    title: String,
}

impl RomBuilder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append ARM instructions (they run first, from 0x080000C0).
    pub fn arm(mut self, words: &[u32]) -> Self {
        self.arm.extend_from_slice(words);
        self
    }

    /// Append Thumb instructions after the ARM block.
    pub fn thumb(mut self, halfwords: &[u16]) -> Self {
        self.thumb.extend_from_slice(halfwords);
        self
    }

    /// Game title, up to 12 ASCII characters.
    pub fn title(mut self, title: &str) -> Self {
        self.title = title.chars().take(12).collect();
        self
    }

    pub fn build(self) -> Vec<u8> {
        let mut rom = vec![0u8; HEADER_SIZE];
        // Branch over the header: the target is 0xC0, the branch sits at 0, and the pipeline makes
        // the base PC = 8, so the word offset is (0xC0 - 8) / 4 = 0x2E (jsmolka's header agrees).
        let offset = ((HEADER_SIZE - 8) / 4) as u32;
        rom[0..4].copy_from_slice(&(ARM_BRANCH_AL | offset).to_le_bytes());
        rom[4..4 + NINTENDO_LOGO.len()].copy_from_slice(&NINTENDO_LOGO);
        rom[0xA0..0xA0 + self.title.len()].copy_from_slice(self.title.as_bytes());
        rom[0xAC..0xB0].copy_from_slice(b"TEST");
        rom[0xB0..0xB2].copy_from_slice(b"00");
        rom[0xB2] = FIXED_VALUE;
        rom[0xBD] = compute_complement(&rom);

        for word in &self.arm {
            rom.extend_from_slice(&word.to_le_bytes());
        }
        for half in &self.thumb {
            rom.extend_from_slice(&half.to_le_bytes());
        }
        let padded = rom.len().max(MIN_ROM_SIZE).next_multiple_of(4);
        rom.resize(padded, 0);
        rom
    }
}
