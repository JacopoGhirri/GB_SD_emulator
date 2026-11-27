//! The system bus: owns every component and memory region, and charges the cost of each access.
//!
//! CLAUDE.md 4.2: every CPU access returns its cost and advances the whole system through
//! [`Bus::tick`]. Order decision (phase G2, no timing ROM yet): perform the access, then tick.
//! Revisit with an experiment matrix if a timing ROM disagrees (phase G3/G12).
//!
//! Who decides sequential vs non-sequential: the ARM7TDMI drives its own SEQ signal, so the CPU
//! passes the [`Access`] kind; [`Bus::access_cost`] turns (region, width, kind) into cycles.
//!
//! Phase G2 scope: flat regions with their GBATEK mirrors, plain-storage I/O.
//! STAND-IN(phase 3): open bus, unused-region reads, I/O register behaviour, byte writes to
//! VRAM/palette/OAM, ROM beyond its end. They all read 0 or ignore writes for now.

use crate::cartridge::Cartridge;
use crate::state::{StateError, StateReader, StateWriter};

/// Non-sequential ("1st access") or sequential ("2nd access") memory cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    N,
    S,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Width {
    Byte,
    Half,
    Word,
}

// Region numbers: bits 24-27 of the address (GBATEK "GBA Memory Map").
const REGION_BIOS: u32 = 0x0;
const REGION_EWRAM: u32 = 0x2;
const REGION_IWRAM: u32 = 0x3;
const REGION_IO: u32 = 0x4;
const REGION_PALETTE: u32 = 0x5;
const REGION_VRAM: u32 = 0x6;
const REGION_OAM: u32 = 0x7;
const REGION_ROM_WS0: u32 = 0x8;
/// The three cartridge wait-state regions WS0, WS1, WS2 each span two region numbers.
const REGION_ROM_WS2_HI: u32 = 0xD;
const REGION_SRAM: u32 = 0xE;
const REGION_SRAM_MIRROR: u32 = 0xF;

pub const BIOS_SIZE: usize = 16 * 1024;
const EWRAM_SIZE: usize = 256 * 1024;
const IWRAM_SIZE: usize = 32 * 1024;
const IO_SIZE: usize = 0x400;
const PALETTE_SIZE: usize = 1024;
const VRAM_SIZE: usize = 96 * 1024;
const OAM_SIZE: usize = 1024;
/// The ROM window of each wait-state region is 32 MiB.
const ROM_WINDOW_MASK: u32 = 0x01FF_FFFF;

// I/O register offsets (from 0x04000000).
pub const REG_DISPSTAT: u32 = 0x004;
pub const REG_VCOUNT: u32 = 0x006;
pub const REG_KEYINPUT: u32 = 0x130;
pub const REG_WAITCNT: u32 = 0x204;

// Display timing (GBATEK "LCD Dimensions and Timings"): 1232 cycles per line, 228 lines.
pub const CYCLES_PER_LINE: u64 = 1232;
pub const LINES_PER_FRAME: u64 = 228;
pub const CYCLES_PER_FRAME: u64 = CYCLES_PER_LINE * LINES_PER_FRAME;
const VISIBLE_LINES: u64 = 160;
/// GBATEK "LCD I/O Interrupts and Status": the H-Blank flag is 0 for the first 1006 cycles.
const HBLANK_FLAG_START: u64 = 1006;
const DISPSTAT_VBLANK: u16 = 1 << 0;
const DISPSTAT_HBLANK: u16 = 1 << 1;
const DISPSTAT_VCOUNT_MATCH: u16 = 1 << 2;
/// The 10 KEYINPUT bits; the register is active-low (0 = pressed).
const KEYINPUT_MASK: u16 = 0x03FF;

/// GBATEK "GBA System Control": first-access wait states selected by WAITCNT (0..3).
const FIRST_ACCESS_WAITS: [u32; 4] = [4, 3, 2, 8];
/// Second-access wait states for WS0, WS1, WS2 when the WAITCNT bit is 0 (1 when set).
const SECOND_ACCESS_WAITS: [u32; 3] = [2, 4, 8];

pub struct Bus {
    pub cart: Cartridge,
    bios: Vec<u8>,
    ewram: Vec<u8>,
    iwram: Vec<u8>,
    io: Vec<u8>,
    palette: Vec<u8>,
    vram: Vec<u8>,
    oam: Vec<u8>,
    /// Buttons currently held, bit set = pressed (same bit order as KEYINPUT).
    keys: u16,
    /// Total cycles since power-on.
    cycles: u64,
}

impl Bus {
    pub fn new(cart: Cartridge, bios: Vec<u8>) -> Bus {
        let mut bios = bios;
        bios.resize(BIOS_SIZE, 0);
        Bus {
            cart,
            bios,
            ewram: vec![0; EWRAM_SIZE],
            iwram: vec![0; IWRAM_SIZE],
            io: vec![0; IO_SIZE],
            palette: vec![0; PALETTE_SIZE],
            vram: vec![0; VRAM_SIZE],
            oam: vec![0; OAM_SIZE],
            keys: 0,
            cycles: 0,
        }
    }

    pub fn cycles(&self) -> u64 {
        self.cycles
    }

    pub fn set_keys(&mut self, keys: u16) {
        self.keys = keys & KEYINPUT_MASK;
    }

    /// Advance the whole system. STAND-IN(phase 3): no timers, DMA or interrupts to run yet, so
    /// there is no event horizon to compare against.
    pub fn tick(&mut self, cycles: u32) {
        self.cycles += u64::from(cycles);
    }

    /// Internal CPU cycles: the bus is idle but time passes.
    pub fn idle(&mut self, cycles: u32) {
        self.tick(cycles);
    }

    /// Cycles for one access (GBATEK "Address Bus Width and CPU Read/Write Access Widths"):
    /// 1 + wait states, and a 32-bit access over a 16-bit bus costs two halfword accesses, the
    /// second always sequential ("GBA System Control").
    pub fn access_cost(&self, addr: u32, width: Width, kind: Access) -> u32 {
        let wide = width == Width::Word;
        match addr >> 24 {
            REGION_EWRAM => {
                // 16-bit bus with 2 wait states: GBATEK lists 3/3/6 cycles for 8/16/32 bits.
                // (The internal memory control register 0x4000800 that changes this: phase G3.)
                if wide {
                    6
                } else {
                    3
                }
            }
            REGION_PALETTE | REGION_VRAM => {
                if wide {
                    2
                } else {
                    1
                }
            }
            r @ REGION_ROM_WS0..=REGION_ROM_WS2_HI => {
                let ws = ((r - REGION_ROM_WS0) / 2) as usize;
                let n = 1 + self.rom_first_waits(ws);
                let s = 1 + self.rom_second_waits(ws);
                let first = if kind == Access::N { n } else { s };
                if wide {
                    first + s
                } else {
                    first
                }
            }
            REGION_SRAM | REGION_SRAM_MIRROR => {
                let waits = self.waitcnt() & 3;
                1 + FIRST_ACCESS_WAITS[waits as usize]
            }
            // BIOS, IWRAM, I/O, OAM (32-bit, no wait states) and unmapped space.
            _ => 1,
        }
    }

    fn waitcnt(&self) -> u32 {
        u32::from(self.io_half(REG_WAITCNT))
    }

    /// WAITCNT bits 2-3 (WS0), 5-6 (WS1), 8-9 (WS2).
    fn rom_first_waits(&self, ws: usize) -> u32 {
        let shift = [2, 5, 8][ws];
        FIRST_ACCESS_WAITS[((self.waitcnt() >> shift) & 3) as usize]
    }

    /// WAITCNT bits 4 (WS0), 7 (WS1), 10 (WS2).
    fn rom_second_waits(&self, ws: usize) -> u32 {
        let bit = [4, 7, 10][ws];
        if self.waitcnt() >> bit & 1 != 0 {
            1
        } else {
            SECOND_ACCESS_WAITS[ws]
        }
    }

    // ---- CPU-facing accesses: read/write, then charge the cost ----

    pub fn read8(&mut self, addr: u32, kind: Access) -> u32 {
        let v = u32::from(self.peek8(addr));
        self.tick(self.access_cost(addr, Width::Byte, kind));
        v
    }

    /// Reads the aligned halfword (the CPU applies any rotation for misaligned addresses).
    pub fn read16(&mut self, addr: u32, kind: Access) -> u32 {
        let v = u32::from(self.peek16(addr));
        self.tick(self.access_cost(addr, Width::Half, kind));
        v
    }

    /// Reads the aligned word.
    pub fn read32(&mut self, addr: u32, kind: Access) -> u32 {
        let v = self.peek32(addr);
        self.tick(self.access_cost(addr, Width::Word, kind));
        v
    }

    pub fn write8(&mut self, addr: u32, value: u8, kind: Access) {
        self.poke8(addr, value);
        self.tick(self.access_cost(addr, Width::Byte, kind));
    }

    pub fn write16(&mut self, addr: u32, value: u16, kind: Access) {
        let addr = addr & !1;
        self.poke8(addr, value as u8);
        self.poke8(addr + 1, (value >> 8) as u8);
        self.tick(self.access_cost(addr, Width::Half, kind));
    }

    pub fn write32(&mut self, addr: u32, value: u32, kind: Access) {
        let addr = addr & !3;
        for (i, b) in value.to_le_bytes().into_iter().enumerate() {
            self.poke8(addr + i as u32, b);
        }
        self.tick(self.access_cost(addr, Width::Word, kind));
    }

    // ---- Side-effect-free accesses (debugging, tests, the trace) ----

    pub fn peek16(&self, addr: u32) -> u16 {
        let a = addr & !1;
        u16::from_le_bytes([self.peek8(a), self.peek8(a + 1)])
    }

    pub fn peek32(&self, addr: u32) -> u32 {
        let a = addr & !3;
        u32::from_le_bytes([
            self.peek8(a),
            self.peek8(a + 1),
            self.peek8(a + 2),
            self.peek8(a + 3),
        ])
    }

    pub fn peek8(&self, addr: u32) -> u8 {
        let off = addr & 0x00FF_FFFF;
        match addr >> 24 {
            // STAND-IN(phase 4): reads from the BIOS while executing outside it return the last
            // fetched BIOS opcode on hardware (jsmolka bios.gba tests this).
            REGION_BIOS => self.bios.get(off as usize).copied().unwrap_or(0),
            REGION_EWRAM => self.ewram[(off as usize) % EWRAM_SIZE],
            REGION_IWRAM => self.iwram[(off as usize) % IWRAM_SIZE],
            REGION_IO => self.io_read8(off),
            REGION_PALETTE => self.palette[(off as usize) % PALETTE_SIZE],
            REGION_VRAM => self.vram[vram_index(off)],
            REGION_OAM => self.oam[(off as usize) % OAM_SIZE],
            REGION_ROM_WS0..=REGION_ROM_WS2_HI => {
                let i = (addr & ROM_WINDOW_MASK) as usize;
                self.cart.rom().get(i).copied().unwrap_or(0)
            }
            // STAND-IN(phase 5): no backup memory; an empty SRAM bus reads 0xFF.
            REGION_SRAM | REGION_SRAM_MIRROR => 0xFF,
            _ => 0,
        }
    }

    /// A write with no timing. Also used by tests to place code in RAM.
    pub fn poke8(&mut self, addr: u32, value: u8) {
        let off = addr & 0x00FF_FFFF;
        match addr >> 24 {
            REGION_EWRAM => self.ewram[(off as usize) % EWRAM_SIZE] = value,
            REGION_IWRAM => self.iwram[(off as usize) % IWRAM_SIZE] = value,
            REGION_IO => {
                if (off as usize) < IO_SIZE {
                    self.io[off as usize] = value;
                }
            }
            REGION_PALETTE => self.palette[(off as usize) % PALETTE_SIZE] = value,
            REGION_VRAM => self.vram[vram_index(off)] = value,
            REGION_OAM => self.oam[(off as usize) % OAM_SIZE] = value,
            // BIOS and ROM are read-only; SRAM arrives in phase G5.
            _ => {}
        }
    }

    fn io_half(&self, reg: u32) -> u16 {
        let r = reg as usize;
        u16::from_le_bytes([self.io[r], self.io[r + 1]])
    }

    fn io_read8(&self, off: u32) -> u8 {
        if off as usize >= IO_SIZE {
            return 0;
        }
        let half = off & !1;
        let value = match half {
            REG_DISPSTAT => self.dispstat(),
            REG_VCOUNT => self.vcount() as u16,
            // STAND-IN(phase 3): the keypad module owns KEYINPUT.
            REG_KEYINPUT => !self.keys & KEYINPUT_MASK,
            _ => return self.io[off as usize],
        };
        (value >> ((off & 1) * 8)) as u8
    }

    /// STAND-IN(phase 6): a free-running line counter derived from the cycle count, so code that
    /// waits for VBlank (jsmolka's `m_vsync`) can run before the PPU exists.
    fn vcount(&self) -> u64 {
        (self.cycles % CYCLES_PER_FRAME) / CYCLES_PER_LINE
    }

    /// STAND-IN(phase 6): flags computed from the same counter; the writable bits are stored.
    fn dispstat(&self) -> u16 {
        let line = self.vcount();
        let dot = self.cycles % CYCLES_PER_LINE;
        let mut flags = 0;
        // VBlank flag: lines 160..226, not 227 (GBATEK "LCD I/O Interrupts and Status").
        if (VISIBLE_LINES..LINES_PER_FRAME - 1).contains(&line) {
            flags |= DISPSTAT_VBLANK;
        }
        if dot >= HBLANK_FLAG_START {
            flags |= DISPSTAT_HBLANK;
        }
        let stored = self.io_half(REG_DISPSTAT);
        if u64::from(stored >> 8) == line {
            flags |= DISPSTAT_VCOUNT_MATCH;
        }
        (stored & !0x7) | flags
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.ewram);
        w.bytes(&self.iwram);
        w.bytes(&self.io);
        w.bytes(&self.palette);
        w.bytes(&self.vram);
        w.bytes(&self.oam);
        w.u16(self.keys);
        w.u64(self.cycles);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes(&mut self.ewram)?;
        r.bytes(&mut self.iwram)?;
        r.bytes(&mut self.io)?;
        r.bytes(&mut self.palette)?;
        r.bytes(&mut self.vram)?;
        r.bytes(&mut self.oam)?;
        self.keys = r.u16()? & KEYINPUT_MASK;
        self.cycles = r.u64()?;
        Ok(())
    }
}

/// VRAM is 96 KiB mirrored in 128 KiB steps; the upper 32 KiB of each step mirror the
/// 0x10000-0x17FFF block (GBATEK "GBA Memory Map", VRAM mirrors).
fn vram_index(off: u32) -> usize {
    let o = off & 0x1_FFFF;
    (if o >= 0x1_8000 { o - 0x8000 } else { o }) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bus() -> Bus {
        Bus::new(
            Cartridge::from_bytes(vec![0xAB; 0x400]).unwrap(),
            Vec::new(),
        )
    }

    #[test]
    fn access_costs_at_power_on_waitcnt() {
        let b = bus();
        use Access::*;
        use Width::*;
        let cases: [(u32, Width, Access, u32); 16] = [
            (0x0000_0000, Word, N, 1),
            (0x0300_0000, Word, N, 1),
            (0x0400_0000, Word, N, 1),
            (0x0700_0000, Word, N, 1),
            (0x0200_0000, Byte, N, 3),
            (0x0200_0000, Half, S, 3),
            (0x0200_0000, Word, N, 6),
            (0x0500_0000, Half, N, 1),
            (0x0500_0000, Word, N, 2),
            (0x0600_0000, Word, S, 2),
            // ROM WS0: N = 1+4, S = 1+2; a word is N+S or S+S.
            (0x0800_0000, Half, N, 5),
            (0x0800_0000, Half, S, 3),
            (0x0800_0000, Word, N, 8),
            (0x0800_0000, Word, S, 6),
            (0x0E00_0000, Byte, N, 5),
            // WS2 second access: 8 wait states at power-on.
            (0x0C00_0000, Half, S, 9),
        ];
        for (addr, width, kind, want) in cases {
            assert_eq!(
                b.access_cost(addr, width, kind),
                want,
                "{addr:#x} {width:?} {kind:?}"
            );
        }
    }

    #[test]
    fn waitcnt_changes_rom_costs() {
        let mut b = bus();
        // 0x4317: the value commercial games use (GBATEK): WS0 N=3, S=1; SRAM 8.
        b.poke8(0x0400_0204, 0x17);
        b.poke8(0x0400_0205, 0x43);
        assert_eq!(b.access_cost(0x0800_0000, Width::Half, Access::N), 4);
        assert_eq!(b.access_cost(0x0800_0000, Width::Half, Access::S), 2);
        assert_eq!(b.access_cost(0x0800_0000, Width::Word, Access::N), 6);
        assert_eq!(b.access_cost(0x0E00_0000, Width::Byte, Access::N), 9);
    }

    #[test]
    fn reads_tick_the_clock_by_their_cost() {
        let mut b = bus();
        b.read32(0x0800_0000, Access::N);
        b.read16(0x0300_0000, Access::S);
        b.idle(2);
        assert_eq!(b.cycles(), 8 + 1 + 2);
    }

    #[test]
    fn ram_mirrors_and_little_endian() {
        let mut b = bus();
        b.write32(0x0300_0010, 0x1122_3344, Access::N);
        assert_eq!(
            b.peek32(0x0300_8010),
            0x1122_3344,
            "IWRAM mirrors every 32 KiB"
        );
        assert_eq!(b.peek8(0x0300_0010), 0x44);
        b.write16(0x0204_0002, 0xBEEF, Access::N);
        assert_eq!(b.peek16(0x0200_0002), 0xBEEF, "EWRAM mirrors every 256 KiB");
        b.poke8(0x0601_0000, 7);
        assert_eq!(b.peek8(0x0601_8000), 7, "VRAM upper mirror");
        assert_eq!(b.peek8(0x0800_0000), 0xAB);
        assert_eq!(
            b.peek8(0x0A00_0000),
            0xAB,
            "ROM visible in every wait-state window"
        );
    }

    #[test]
    fn vblank_flag_follows_the_cycle_counter() {
        let mut b = bus();
        assert_eq!(b.peek16(0x0400_0004) & DISPSTAT_VBLANK, 0);
        b.tick((CYCLES_PER_LINE * 160) as u32);
        assert_eq!(b.peek16(0x0400_0006), 160);
        assert_ne!(b.peek16(0x0400_0004) & DISPSTAT_VBLANK, 0);
        b.tick((CYCLES_PER_LINE * 67) as u32);
        assert_eq!(b.peek16(0x0400_0006), 227);
        assert_eq!(
            b.peek16(0x0400_0004) & DISPSTAT_VBLANK,
            0,
            "not in line 227"
        );
    }

    #[test]
    fn keyinput_is_active_low() {
        let mut b = bus();
        assert_eq!(b.peek16(0x0400_0130), 0x03FF);
        b.set_keys(1);
        assert_eq!(b.peek16(0x0400_0130), 0x03FE);
    }

    #[test]
    fn state_round_trip() {
        let mut b = bus();
        b.write32(0x0200_0000, 1, Access::N);
        b.write32(0x0300_0000, 2, Access::N);
        b.write32(0x0600_0000, 3, Access::N);
        b.set_keys(5);
        let mut w = StateWriter::new();
        b.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut back = bus();
        back.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(back.peek32(0x0200_0000), 1);
        assert_eq!(back.peek32(0x0300_0000), 2);
        assert_eq!(back.peek32(0x0600_0000), 3);
        assert_eq!(back.keys, 5);
        assert_eq!(back.cycles(), b.cycles());
        assert!(back
            .load_state(&mut StateReader::new(&bytes[..10]))
            .is_err());
    }
}
