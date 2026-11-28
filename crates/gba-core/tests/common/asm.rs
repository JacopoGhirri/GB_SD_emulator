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

    /// Append a program assembled with [`Asm`] (code, literal pool, data).
    pub fn program(self, asm: Asm) -> Self {
        let words = asm.assemble();
        self.arm(&words)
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

/// ARM condition codes (bits 28-31).
pub const COND_EQ: u32 = 0x0;
pub const COND_NE: u32 = 0x1;
pub const COND_AL: u32 = 0xE;

/// Where [`RomBuilder`] puts the first ARM word.
pub const CODE_START: u32 = 0x0800_00C0;

/// A literal-pool entry: a plain value, or the ROM address of a byte offset in the data blob.
#[derive(Clone, Copy)]
enum Lit {
    Value(u32),
    Data(u32),
}

/// A tiny ARM assembler for test programs: a handful of encodings, `ldr rd, =value` literals
/// (pool placed after the code) and a data blob after the pool. Only for code run through
/// [`RomBuilder::program`], which places it at [`CODE_START`].
#[derive(Default)]
pub struct Asm {
    code: Vec<u32>,
    /// (code index of the `ldr`, literal).
    lits: Vec<(usize, Lit)>,
    data: Vec<u8>,
}

impl Asm {
    pub fn new() -> Self {
        Self::default()
    }

    /// Index of the next instruction (a branch target).
    pub fn here(&self) -> usize {
        self.code.len()
    }

    pub fn raw(&mut self, word: u32) -> &mut Self {
        self.code.push(word);
        self
    }

    /// `ldr rd, =value`.
    pub fn ldr_const(&mut self, rd: u32, value: u32) -> &mut Self {
        self.lits.push((self.code.len(), Lit::Value(value)));
        self.raw(0xE59F_0000 | rd << 12)
    }

    /// `ldr rd, =<address of the data blob + offset>`.
    pub fn ldr_data(&mut self, rd: u32, offset: u32) -> &mut Self {
        self.lits.push((self.code.len(), Lit::Data(offset)));
        self.raw(0xE59F_0000 | rd << 12)
    }

    /// `mov rd, #imm8`.
    pub fn mov(&mut self, rd: u32, imm8: u32) -> &mut Self {
        self.raw(0xE3A0_0000 | rd << 12 | (imm8 & 0xFF))
    }

    /// `strb rd, [rn, #off]`.
    pub fn strb(&mut self, rd: u32, rn: u32, off: u32) -> &mut Self {
        self.raw(0xE5C0_0000 | rn << 16 | rd << 12 | (off & 0xFFF))
    }

    /// `ldrb rd, [rn, #off]`.
    pub fn ldrb(&mut self, rd: u32, rn: u32, off: u32) -> &mut Self {
        self.raw(0xE5D0_0000 | rn << 16 | rd << 12 | (off & 0xFFF))
    }

    /// `str rd, [rn, #off]`.
    pub fn str(&mut self, rd: u32, rn: u32, off: u32) -> &mut Self {
        self.raw(0xE580_0000 | rn << 16 | rd << 12 | (off & 0xFFF))
    }

    /// `strh rd, [rn, #off]` (off < 256).
    pub fn strh(&mut self, rd: u32, rn: u32, off: u32) -> &mut Self {
        self.raw(0xE1C0_00B0 | rn << 16 | rd << 12 | (off & 0xF0) << 4 | (off & 0xF))
    }

    /// Store the 16-bit `value` at `addr` (uses r11 and r12).
    pub fn store16(&mut self, addr: u32, value: u16) -> &mut Self {
        self.ldr_const(11, addr);
        self.ldr_const(12, u32::from(value));
        self.strh(12, 11, 0)
    }

    /// Store the 32-bit `value` at `addr` (uses r11 and r12).
    pub fn store32(&mut self, addr: u32, value: u32) -> &mut Self {
        self.ldr_const(11, addr);
        self.ldr_const(12, value);
        self.str(12, 11, 0)
    }

    /// Copy `words` words from the data blob at `data_off` to `dst` with an immediate 32-bit
    /// DMA3 (uses r11 and r12). `fixed_source` repeats the first word (a fill).
    pub fn dma3_copy(
        &mut self,
        data_off: u32,
        dst: u32,
        words: u32,
        fixed_source: bool,
    ) -> &mut Self {
        const DMA3SAD: u32 = 0x0400_00D4;
        // DMA3CNT_H: enable, 32-bit units, source fixed (bits 7-8 = 2) or incrementing.
        let cnt_h: u32 = 0x8400 | if fixed_source { 0x0100 } else { 0 };
        self.ldr_const(11, DMA3SAD);
        self.ldr_data(12, data_off);
        self.str(12, 11, 0);
        self.ldr_const(12, dst);
        self.str(12, 11, 4);
        self.ldr_const(12, cnt_h << 16 | (words & 0xFFFF));
        self.str(12, 11, 8);
        // The DMA runs at the next instruction boundary.
        self.nop()
    }

    /// `ldrh rd, [rn]`.
    pub fn ldrh(&mut self, rd: u32, rn: u32) -> &mut Self {
        self.raw(0xE1D0_00B0 | rn << 16 | rd << 12)
    }

    /// `tst rn, #imm8`.
    pub fn tst(&mut self, rn: u32, imm8: u32) -> &mut Self {
        self.raw(0xE310_0000 | rn << 16 | (imm8 & 0xFF))
    }

    /// `beq` to instruction index `to`.
    pub fn beq(&mut self, to: usize) -> &mut Self {
        let from = self.code.len() as i32;
        self.raw(0x0A00_0000 | ((to as i32 - from - 2) as u32 & 0x00FF_FFFF))
    }

    // ---- Loops, used by the save-state stress programs (phase G11). ----

    /// ROM address of instruction index `index`.
    pub fn addr_of(index: usize) -> u32 {
        CODE_START + 4 * index as u32
    }

    fn branch_word(cond: u32, from: usize, to: usize) -> u32 {
        cond << 28 | 0x0A00_0000 | ((to as i32 - from as i32 - 2) as u32 & 0x00FF_FFFF)
    }

    /// `b` to instruction index `to`.
    pub fn b(&mut self, to: usize) -> &mut Self {
        let w = Self::branch_word(COND_AL, self.here(), to);
        self.raw(w)
    }

    /// `bne` to instruction index `to`.
    pub fn bne(&mut self, to: usize) -> &mut Self {
        let w = Self::branch_word(COND_NE, self.here(), to);
        self.raw(w)
    }

    /// A branch with condition `cond` whose target is set later with [`Self::patch_here`];
    /// returns its index.
    pub fn branch_forward(&mut self, cond: u32) -> usize {
        let at = self.here();
        self.raw(cond << 28 | 0x0A00_0000);
        at
    }

    /// Point the forward branch at `at` to the next instruction.
    pub fn patch_here(&mut self, at: usize) {
        let cond = self.code[at] >> 28;
        self.code[at] = Self::branch_word(cond, at, self.here());
    }

    /// Give the last instruction condition `cond` (e.g. [`COND_NE`]).
    pub fn cond_last(&mut self, cond: u32) -> &mut Self {
        if let Some(w) = self.code.last_mut() {
            *w = (*w & 0x0FFF_FFFF) | cond << 28;
        }
        self
    }

    /// `add rd, rn, #imm8`.
    pub fn add(&mut self, rd: u32, rn: u32, imm8: u32) -> &mut Self {
        self.raw(0xE280_0000 | rn << 16 | rd << 12 | (imm8 & 0xFF))
    }

    /// `subs rd, rn, #imm8`.
    pub fn subs(&mut self, rd: u32, rn: u32, imm8: u32) -> &mut Self {
        self.raw(0xE250_0000 | rn << 16 | rd << 12 | (imm8 & 0xFF))
    }

    /// `and rd, rn, #imm8`.
    pub fn and(&mut self, rd: u32, rn: u32, imm8: u32) -> &mut Self {
        self.raw(0xE200_0000 | rn << 16 | rd << 12 | (imm8 & 0xFF))
    }

    /// `orr rd, rn, rm`.
    pub fn orr_reg(&mut self, rd: u32, rn: u32, rm: u32) -> &mut Self {
        self.raw(0xE180_0000 | rn << 16 | rd << 12 | rm)
    }

    /// `mov rd, rm, lsl #shift`.
    pub fn lsl(&mut self, rd: u32, rm: u32, shift: u32) -> &mut Self {
        self.raw(0xE1A0_0000 | rd << 12 | (shift & 31) << 7 | rm)
    }

    /// `mov rd, rm, lsr #shift` (shift 1-31).
    pub fn lsr(&mut self, rd: u32, rm: u32, shift: u32) -> &mut Self {
        self.raw(0xE1A0_0020 | rd << 12 | (shift & 31) << 7 | rm)
    }

    /// `ldr rd, [rn, #off]`.
    pub fn ldr(&mut self, rd: u32, rn: u32, off: u32) -> &mut Self {
        self.raw(0xE590_0000 | rn << 16 | rd << 12 | (off & 0xFFF))
    }

    /// `ldrh rd, [rn, #off]` (off < 256).
    pub fn ldrh_off(&mut self, rd: u32, rn: u32, off: u32) -> &mut Self {
        self.raw(0xE1D0_00B0 | rn << 16 | rd << 12 | (off & 0xF0) << 4 | (off & 0xF))
    }

    /// `strb rd, [rn, rm]`.
    pub fn strb_reg(&mut self, rd: u32, rn: u32, rm: u32) -> &mut Self {
        self.raw(0xE7C0_0000 | rn << 16 | rd << 12 | rm)
    }

    /// `ldrb rd, [rn, rm]`.
    pub fn ldrb_reg(&mut self, rd: u32, rn: u32, rm: u32) -> &mut Self {
        self.raw(0xE7D0_0000 | rn << 16 | rd << 12 | rm)
    }

    /// `strh rd, [rn], #2` (store and step the pointer).
    pub fn strh_post2(&mut self, rd: u32, rn: u32) -> &mut Self {
        self.raw(0xE0C0_00B2 | rn << 16 | rd << 12)
    }

    /// `swi n` in ARM state (the BIOS reads the number from bits 16-23).
    pub fn swi(&mut self, n: u32) -> &mut Self {
        self.raw(0xEF00_0000 | (n & 0xFF) << 16)
    }

    /// `bx lr`.
    pub fn bx_lr(&mut self) -> &mut Self {
        self.raw(0xE12F_FF1E)
    }

    /// `mov r0, r0`. A DMA started by the previous store runs at the next instruction boundary;
    /// a `nop` before [`Self::idle`] lets it run before the harness stops at the idle loop.
    pub fn nop(&mut self) -> &mut Self {
        self.raw(0xE1A0_0000)
    }

    /// `b .`: the idle loop the test harness stops at.
    pub fn idle(&mut self) -> &mut Self {
        self.raw(0xEAFF_FFFE)
    }

    /// Append bytes to the data blob; returns their offset in it (word aligned).
    pub fn data(&mut self, bytes: &[u8]) -> u32 {
        let at = self.data.len() as u32;
        self.data.extend_from_slice(bytes);
        while !self.data.len().is_multiple_of(4) {
            self.data.push(0);
        }
        at
    }

    /// Code, then the literal pool, then the data blob, as words.
    pub fn assemble(&self) -> Vec<u32> {
        let pool_start = self.code.len();
        let data_addr = CODE_START + 4 * (pool_start + self.lits.len()) as u32;
        let mut words = self.code.clone();
        for (j, (at, lit)) in self.lits.iter().enumerate() {
            let offset = ((pool_start + j - at - 2) * 4) as u32;
            assert!(offset < 0x1000, "literal pool out of ldr range");
            words[*at] |= offset;
            words.push(match lit {
                Lit::Value(v) => *v,
                Lit::Data(off) => data_addr + off,
            });
        }
        for chunk in self.data.chunks(4) {
            words.push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        words
    }
}
