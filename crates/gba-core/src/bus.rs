//! The system bus: owns every component and memory region, and charges the cost of each access.
//!
//! CLAUDE.md 4.2: every CPU access returns its cost and advances the whole system through
//! [`Bus::tick`]. Order decision (phase G2, no timing ROM yet): perform the access, then tick.
//! Revisit with an experiment matrix if a timing ROM disagrees (phase G12).
//!
//! Who decides sequential vs non-sequential: the ARM7TDMI drives its own SEQ signal, so the CPU
//! passes the [`Access`] kind; [`Bus::access_cost`] turns (region, width, kind) into cycles.
//!
//! # Memory map (GBATEK "GBA Memory Map", "Unpredictable Things")
//! [`decode`] is the one place that maps an address to a region and a mirrored offset:
//! - BIOS 0x00000000-0x00003FFF, readable only while the CPU executes inside it; otherwise reads
//!   return the last opcode fetched from the BIOS.
//! - EWRAM (256 KiB), IWRAM (32 KiB), palette (1 KiB), VRAM (96 KiB repeated in 128 KiB steps:
//!   64K + 32K + the same 32K again) and OAM (1 KiB) are mirrored across their 16 MiB region.
//! - I/O is not mirrored, except the internal memory control register at 0x4xx0800.
//! - Cartridge ROM appears in three wait-state windows of 32 MiB each; past the end of the image
//!   the bus shows the address pattern `(addr / 2) & 0xFFFF` per halfword.
//! - Everything else (0x00004000-0x01FFFFFF, 0x10000000 and up) is unmapped and reads the
//!   *open bus*: the most recently fetched opcode.
//!
//! # Width rules
//! Palette, VRAM, OAM and EWRAM sit on 16-bit buses (a 32-bit access costs two). Video memory
//! accepts 8-bit writes only partly: palette and BG VRAM write the byte into both halves of the
//! halfword; OBJ VRAM and OAM ignore them. The BG/OBJ boundary in VRAM is 0x10000, or 0x14000 in
//! the bitmap modes 3-5 (DISPCNT bits 0-2).
//!
//! # Event horizon (CLAUDE.md 4.2)
//! `tick` only adds cycles and compares against `next_event`, the cycle of the earliest scheduled
//! component event (timer overflows and the PPU's two events per line). Invariants:
//! 1. Every event at or before `cycles` has been processed when `tick` returns, at its exact cycle.
//! 2. Only `run_events` and `reschedule` write `next_event`.
//! 3. Any register write that can change a schedule (TMxCNT_H) calls `reschedule`. (PPU events
//!    are fixed in time: no register moves them.)
//! 4. After `load_state`, `next_event` is recomputed (it is derived, never saved).
//! 5. DMA needs no event of its own: triggers (register writes, the PPU's VBlank/HBlank events)
//!    mark channels active, and `Gba::step` runs active channels at the next instruction boundary
//!    ([`Bus::run_dma`]), before the CPU and before interrupts.
//!
//! # Backup memory (phase G5)
//! SRAM and Flash answer in the 0x0E/0x0F window on an 8-bit bus; the EEPROM answers in the
//! 0x0D wait-state-2 region (all of it for ROMs up to 16 MiB, else only 0x0DFFFF00 and up). Both
//! are routed *before* the address is aligned (`backup_port`), because the SRAM width rules use
//! the exact address. Chip logic lives in `cartridge/`.
//!
//! # Video (phase G6)
//! The PPU (`ppu/`) owns palette RAM, VRAM, OAM and the LCD registers 0x000-0x057; this file
//! still decides their mirrors, widths and register masks, then forwards to it.

use crate::apu::{self, Apu};
use crate::cartridge::{BackupMemory, Cartridge, Gpio};
use crate::dma::{self, Dma, UnitEnd};
use crate::interrupts::{Interrupts, Irq};
use crate::io::{self, HalfInfo, IO_SIZE, MEMCNT_MIRROR_MASK};
use crate::keypad::Keypad;
use crate::ppu::{self, Ppu, LCD_REGS_END, OAM_SIZE, PALETTE_SIZE};
use crate::prefetch::{HalfCost, Prefetch};
use crate::state::{StateError, StateReader, StateWriter};
use crate::timer::{Timers, TIMER_COUNT};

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

/// Where an address lands, after mirroring.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Region {
    Bios,
    Ewram,
    Iwram,
    Io,
    Palette,
    Vram,
    Oam,
    /// Cartridge ROM through wait-state window 0, 1 or 2.
    Rom(u8),
    Sram,
    Unmapped,
}

impl Region {
    /// Data bus width in bits (GBATEK "Address Bus Width and CPU Read/Write Access Widths").
    pub fn bus_bits(self) -> u32 {
        match self {
            Region::Ewram | Region::Palette | Region::Vram | Region::Rom(_) => 16,
            Region::Sram => 8,
            _ => 32,
        }
    }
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
/// The EEPROM sits in the upper half of wait-state region 2 (GBATEK "GBA Cart Backup EEPROM").
const REGION_EEPROM: u32 = 0xD;
const REGION_SRAM: u32 = 0xE;
const REGION_SRAM_MIRROR: u32 = 0xF;

pub const BIOS_SIZE: usize = 16 * 1024;
/// Largest cycle count a loaded state may carry: 2^56 cycles is over 136 years of emulated time,
/// and keeps every `cycles + delay` sum far from overflow.
const MAX_STATE_CYCLES: u64 = 1 << 56;
/// First address of EWRAM: everything below is the BIOS or unmapped.
const EWRAM_START: u32 = REGION_EWRAM << 24;
const EWRAM_SIZE: usize = 256 * 1024;
const IWRAM_SIZE: usize = 32 * 1024;
/// The ROM window of each wait-state region is 32 MiB.
const ROM_WINDOW_MASK: u32 = 0x01FF_FFFF;
/// The GamePak bus forces a non-sequential access at the start of each 128 KiB block of ROM
/// (GBATEK "GBA System Control", WAITCNT notes).
const ROM_BLOCK_MASK: u32 = 0x1_FFFF;
/// The SRAM window is 64 KiB, mirrored across 0x0E000000-0x0FFFFFFF.
const SRAM_WINDOW_MASK: u32 = 0xFFFF;
/// ROMs up to 16 MiB see the EEPROM anywhere in 0x0D000000-0x0DFFFFFF; larger ROMs only in the
/// top 256 bytes, 0x0DFFFF00-0x0DFFFFFF (GBATEK "GBA Cart Backup EEPROM").
const EEPROM_ANYWHERE_MAX_ROM: usize = 16 * 1024 * 1024;
const EEPROM_TOP_WINDOW: u32 = 0x00FF_FF00;
/// Only DMA3 can reach the GamePak with the EEPROM's request lengths.
const EEPROM_DMA_CHANNEL: usize = 3;
/// VRAM: 128 KiB mirror step; the 32 KiB at 0x18000 repeat the block at 0x10000.
const VRAM_MIRROR_MASK: u32 = 0x1_FFFF;
const VRAM_UPPER_MIRROR: u32 = 0x1_8000;
const VRAM_UPPER_BLOCK: u32 = 0x8000;
/// End of BG VRAM in the tile modes 0-2 and in the bitmap modes 3-5.
const VRAM_BG_END_TILED: usize = 0x1_0000;
const VRAM_BG_END_BITMAP: usize = 0x1_4000;

// I/O register offsets (from 0x04000000) the bus itself interprets.
pub const REG_DISPCNT: u32 = io::DISPCNT.addr;
pub const REG_DISPSTAT: u32 = io::DISPSTAT.addr;
pub const REG_VCOUNT: u32 = io::VCOUNT.addr;
pub const REG_TM0CNT_L: u32 = io::TM0CNT_L.addr;
/// Each timer has a 4-byte block: CNT_L then CNT_H.
const TIMER_STRIDE: u32 = 4;
pub const REG_KEYINPUT: u32 = io::KEYINPUT.addr;
pub const REG_KEYCNT: u32 = io::KEYCNT.addr;
pub const REG_IE: u32 = io::IE.addr;
pub const REG_IF: u32 = io::IF.addr;
pub const REG_WAITCNT: u32 = io::WAITCNT.addr;
pub const REG_IME: u32 = io::IME.addr;
/// POSTFLG (low byte) and HALTCNT (high byte) share this halfword.
pub const REG_POSTFLG: u32 = io::POSTFLG.addr;
pub const REG_SOUNDBIAS: u32 = io::SOUNDBIAS.addr;
pub const REG_MEMCNT: u32 = io::MEMCNT.addr;
/// HALTCNT bit 7: stop mode instead of halt.
const HALTCNT_STOP: u16 = 0x80 << 8;
/// Modes 3-5 (DISPCNT bits 0-2) are the bitmap modes.
const FIRST_BITMAP_MODE: u16 = 3;

pub use ppu::{CYCLES_PER_FRAME, CYCLES_PER_LINE};

/// GBATEK "GBA System Control": first-access wait states selected by WAITCNT (0..3).
const FIRST_ACCESS_WAITS: [u32; 4] = [4, 3, 2, 8];
/// Second-access wait states for WS0, WS1, WS2 when the WAITCNT bit is 0 (1 when set).
const SECOND_ACCESS_WAITS: [u32; 3] = [2, 4, 8];
/// WAITCNT field positions: SRAM bits 0-1; WS0/1/2 first access at 2/5/8, second at 4/7/10.
const WAITCNT_SRAM: u32 = 0x3;
const WAITCNT_FIRST_SHIFT: [u32; 3] = [2, 5, 8];
const WAITCNT_SECOND_BIT: [u32; 3] = [4, 7, 10];
/// WAITCNT bit 14: Game Pak prefetch buffer enable.
const WAITCNT_PREFETCH: u32 = 1 << 14;

/// Game Pak access costs decoded from WAITCNT. Derived state, never saved: rebuilt whenever
/// WAITCNT changes (and after a state load), so a ROM access does not decode the register again
/// (phase G12 performance work).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GamePakTiming {
    /// Cycles of one 16-bit ROM access in wait-state region 0, 1, 2.
    rom: [HalfCost; 3],
    /// Cycles of one SRAM access.
    sram: u32,
    prefetch: bool,
}

impl GamePakTiming {
    fn from_waitcnt(waitcnt: u32) -> GamePakTiming {
        let half = |ws: usize| HalfCost {
            nonseq: 1 + FIRST_ACCESS_WAITS[((waitcnt >> WAITCNT_FIRST_SHIFT[ws]) & 3) as usize],
            seq: 1 + if waitcnt >> WAITCNT_SECOND_BIT[ws] & 1 != 0 {
                1
            } else {
                SECOND_ACCESS_WAITS[ws]
            },
        };
        GamePakTiming {
            rom: [half(0), half(1), half(2)],
            sram: 1 + FIRST_ACCESS_WAITS[(waitcnt & WAITCNT_SRAM) as usize],
            prefetch: waitcnt & WAITCNT_PREFETCH != 0,
        }
    }
}
/// First and last region numbers of the Game Pak bus (ROM wait-state windows and SRAM).
const REGION_GAMEPAK_FIRST: u32 = REGION_ROM_WS0;
const REGION_GAMEPAK_LAST: u32 = REGION_SRAM_MIRROR;
/// MEMCNT bits 24-27: EWRAM wait states = 15 - value (GBATEK "GBA System Control", 4000800h).
const MEMCNT_EWRAM_WAIT_SHIFT: u32 = 24;
const MEMCNT_EWRAM_WAIT_MAX: u32 = 15;

/// Which backup chip an access reaches (see the module comment).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackupPort {
    /// The SRAM/Flash window at 0x0E000000 (8-bit bus).
    Window,
    /// The serial EEPROM (bit 0 of the data bus).
    Eeprom,
}

/// CPU power state (GBATEK HALTCNT).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Power {
    Running,
    /// Halted until `IE & IF != 0`. Stop mode is modelled as halt (its paused video and sound do
    /// not exist yet, and no game we target uses it; the bus warns once).
    Halted,
}

/// Decode an address: region plus the offset into that region's storage (after mirroring).
/// For I/O the offset is relative to 0x04000000 (unmirrored); for ROM it is the offset into the
/// 32 MiB window (may lie past the image); for unmapped space it is 0.
pub fn decode(addr: u32) -> (Region, usize) {
    let off = addr & 0x00FF_FFFF;
    match addr >> 24 {
        REGION_BIOS if (off as usize) < BIOS_SIZE => (Region::Bios, off as usize),
        REGION_EWRAM => (Region::Ewram, off as usize % EWRAM_SIZE),
        REGION_IWRAM => (Region::Iwram, off as usize % IWRAM_SIZE),
        REGION_IO => (Region::Io, off as usize),
        REGION_PALETTE => (Region::Palette, off as usize % PALETTE_SIZE),
        REGION_VRAM => {
            let o = off & VRAM_MIRROR_MASK;
            let o = if o >= VRAM_UPPER_MIRROR {
                o - VRAM_UPPER_BLOCK
            } else {
                o
            };
            (Region::Vram, o as usize)
        }
        REGION_OAM => (Region::Oam, off as usize % OAM_SIZE),
        r @ REGION_ROM_WS0..=REGION_ROM_WS2_HI => (
            Region::Rom(((r - REGION_ROM_WS0) / 2) as u8),
            (addr & ROM_WINDOW_MASK) as usize,
        ),
        REGION_SRAM | REGION_SRAM_MIRROR => (Region::Sram, (addr & SRAM_WINDOW_MASK) as usize),
        _ => (Region::Unmapped, 0),
    }
}

pub struct Bus {
    pub cart: Cartridge,
    /// The battery-backed chip (SRAM, Flash, EEPROM or none), from the ROM's ID string.
    pub(crate) backup: BackupMemory,
    /// The GPIO port in the ROM space and the real-time clock behind it (phase G10).
    pub(crate) gpio: Gpio,
    bios: Vec<u8>,
    ewram: Vec<u8>,
    iwram: Vec<u8>,
    /// Plain storage for the I/O registers that no component owns (0x04000000-0x040003FF).
    io: Vec<u8>,
    /// Per-halfword read/write masks from the `io` table.
    io_table: Vec<Option<HalfInfo>>,
    /// Internal memory control (0x4000800 and its mirrors). Only the EWRAM wait field acts.
    /// Accepted simplification (G12 triage, docs/ACCURACY.md): bit 0 (disable WRAM) and bit 5
    /// (256K EWRAM off = 32K mirror) are stored without effect; games write the standard value
    /// and never change them.
    memcnt: u32,
    /// Display: LCD registers, timing, renderer, and the video memories.
    pub(crate) ppu: Ppu,
    pub(crate) interrupts: Interrupts,
    keypad: Keypad,
    timers: Timers,
    pub(crate) dma: Dma,
    /// Sound: owns the registers 0x060-0x0A7 (PSG, control, wave RAM, FIFOs).
    pub(crate) apu: Apu,
    power: Power,
    /// The Game Pak prefetch buffer (phase G12, `prefetch.rs`).
    prefetch: Prefetch,
    /// WAITCNT decoded (derived, see the type).
    gamepak: GamePakTiming,
    /// The most recently fetched opcode (Thumb: the halfword in both halves): what unmapped
    /// reads return. Accepted simplification (G12 triage, docs/ACCURACY.md): GBATEK's per-region
    /// Thumb variants (BIOS/OAM/IWRAM mix the neighbouring halfwords) and the LDR overwrite of
    /// OldLO/OldHI are not modelled.
    open_bus: u32,
    /// The last opcode fetched from the BIOS, and whether the last fetch was inside the BIOS.
    bios_latch: u32,
    pc_in_bios: bool,
    /// Total cycles since power-on.
    cycles: u64,
    /// Cycle of the next scheduled event (see the module comment).
    next_event: u64,
    warnings: Vec<String>,
    /// Keys of the one-time warnings already given (diagnostics only, not machine state).
    warned: Vec<String>,
    stop_warned: bool,
    /// SWIs are served in Rust (`bios::hle_swi`) instead of running the image's vector.
    /// Configuration, not machine state: `Gba::new` sets it from `Bios`.
    hle_bios: bool,
    /// TEST-ONLY: the slow reference mode of the horizon-equivalence test (`tick` advances one
    /// cycle at a time and these per-cycle timers replace the lazy ones).
    #[cfg(test)]
    reference: Option<crate::timer::ReferenceTimers>,
}

impl Bus {
    pub fn new(cart: Cartridge, bios: Vec<u8>) -> Bus {
        let mut bios = bios;
        bios.resize(BIOS_SIZE, 0);
        let mut io_storage = vec![0; IO_SIZE];
        for reg in io::IO_REGISTERS {
            for i in 0..reg.size.min(4) {
                if let Some(b) = io_storage.get_mut((reg.addr + i) as usize) {
                    *b = (reg.reset >> (i * 8)) as u8;
                }
            }
        }
        Bus {
            backup: BackupMemory::new(cart.backup_type()),
            gpio: Gpio::new(),
            cart,
            bios,
            ewram: vec![0; EWRAM_SIZE],
            iwram: vec![0; IWRAM_SIZE],
            io: io_storage,
            io_table: io::half_table(),
            memcnt: io::MEMCNT.reset,
            ppu: Ppu::new(),
            interrupts: Interrupts::new(),
            keypad: Keypad::new(),
            timers: Timers::new(),
            dma: Dma::new(),
            apu: Apu::new(),
            power: Power::Running,
            prefetch: Prefetch::new(),
            gamepak: GamePakTiming::from_waitcnt(io::WAITCNT.reset),
            open_bus: 0,
            // Set to the documented after-boot value by `bios::set_boot_latch` once the CPU has
            // jumped to the cartridge (GBATEK: the opcode at [0xDC+8]).
            bios_latch: 0,
            pc_in_bios: false,
            cycles: 0,
            next_event: ppu::HBLANK_START_CYCLE,
            warnings: Vec::new(),
            warned: Vec::new(),
            stop_warned: false,
            hle_bios: true,
            #[cfg(test)]
            reference: None,
        }
    }

    /// TEST-ONLY: switch to the slow reference mode (see the field comment).
    #[cfg(test)]
    pub fn use_reference_timers(&mut self) {
        self.reference = Some(crate::timer::ReferenceTimers::default());
        self.next_event = u64::MAX;
    }

    pub fn cycles(&self) -> u64 {
        self.cycles
    }

    /// RegisterRamReset's sound flag: every sound register, wave RAM and both FIFOs back to
    /// power-on state.
    pub(crate) fn reset_sound(&mut self) {
        self.apu.run_until(self.cycles);
        self.apu.reset_registers();
    }

    /// Bring the sound output up to the current cycle and append it to `out`.
    pub fn drain_audio(&mut self, out: &mut Vec<f32>) {
        self.apu.run_until(self.cycles);
        self.apu.drain_audio(out);
    }

    pub fn set_keys(&mut self, keys: u16) {
        if self.keypad.set_keys(keys) {
            self.interrupts.request(Irq::Keypad, self.cycles);
        }
    }

    /// Buttons held (bit set = pressed).
    pub fn keys_held(&self) -> u16 {
        self.keypad.held()
    }

    pub fn power(&self) -> Power {
        self.power
    }

    /// Leave HALT (the CPU saw `IE & IF != 0`).
    pub fn wake(&mut self) {
        self.power = Power::Running;
    }

    /// Cycles a halted CPU may skip: up to the next scheduled event (the PPU always has one
    /// within a scanline, so this is never more than 1232).
    pub fn cycles_to_next_event(&self) -> u32 {
        #[cfg(test)]
        if self.reference.is_some() {
            return 1; // the slow reference idles cycle by cycle
        }
        self.next_event
            .saturating_sub(self.cycles)
            .clamp(1, CYCLES_PER_LINE) as u32
    }

    pub fn take_warnings(&mut self) -> Vec<String> {
        let mut out = std::mem::take(&mut self.warnings);
        out.extend(self.backup.take_warnings());
        out.extend(self.gpio.take_warnings());
        out
    }

    /// Queue `message` for `take_warnings` the first time `key` is seen.
    pub(crate) fn warn_once(&mut self, key: &str, message: String) {
        if !self.warned.iter().any(|k| k == key) {
            self.warned.push(key.to_string());
            self.warnings.push(message);
        }
    }

    /// True when SWIs are served by the high-level BIOS.
    /// The 16 KiB BIOS image in use (our HLE image or the user's).
    pub fn bios_image(&self) -> &[u8] {
        &self.bios
    }

    pub fn hle_bios(&self) -> bool {
        self.hle_bios
    }

    pub(crate) fn set_hle_bios(&mut self, on: bool) {
        self.hle_bios = on;
    }

    /// A word of the mapped BIOS image, ignoring read protection (for the boot latch).
    pub(crate) fn bios_word(&self, addr: u32) -> u32 {
        let a = (addr as usize & (BIOS_SIZE - 1)) & !3;
        u32::from_le_bytes([
            self.bios[a],
            self.bios[a + 1],
            self.bios[a + 2],
            self.bios[a + 3],
        ])
    }

    pub(crate) fn set_bios_latch(&mut self, value: u32) {
        self.bios_latch = value;
    }

    /// Zero `len` bytes of memory from `start` with untimed halfword stores (RegisterRamReset).
    pub(crate) fn clear_memory(&mut self, start: u32, len: u32) {
        for off in (0..len).step_by(2) {
            self.store16(start.wrapping_add(off), 0, 0xFFFF);
        }
    }

    /// An untimed halfword write to I/O offset `off` through the normal register logic.
    pub(crate) fn io_reset_write(&mut self, off: u32, value: u16) {
        self.io_write16(off, value, 0xFFFF);
    }

    /// Advance the whole system (see the event-horizon invariants in the module comment).
    pub fn tick(&mut self, cycles: u32) {
        #[cfg(test)]
        if let Some(reference) = self.reference.as_mut() {
            for _ in 0..cycles {
                self.cycles += 1;
                let overflowed = reference.step_cycle(self.cycles, &mut self.interrupts);
                self.apu.run_until(self.cycles);
                for timer in 0..TIMER_COUNT {
                    if overflowed & (1 << timer) != 0 {
                        let refill = self.apu.timer_overflow(timer);
                        self.dma.request_fifo(refill);
                    }
                }
                // The PPU's events are exact by construction; checking every cycle keeps the
                // reference independent of the horizon.
                self.ppu
                    .run_until(self.cycles, &mut self.interrupts, &mut self.dma);
            }
            return;
        }
        self.cycles += u64::from(cycles);
        if self.cycles >= self.next_event {
            self.run_events();
        }
    }

    /// Internal CPU cycles: the bus is idle but time passes.
    pub fn idle(&mut self, cycles: u32) {
        self.prefetch_run(cycles);
        self.tick(cycles);
    }

    /// The CPU refills its pipeline at `target` (branch, exception); see `Prefetch::branch`.
    pub fn branch(&mut self, target: u32) {
        self.prefetch.branch(target);
    }

    // ---- Game Pak prefetch (see `prefetch.rs`) ----

    fn prefetch_enabled(&self) -> bool {
        self.gamepak.prefetch
    }

    /// The ROM halfword costs at `addr` (a ROM address).
    fn half_cost(&self, addr: u32) -> HalfCost {
        let ws = (((addr >> 24).saturating_sub(REGION_ROM_WS0) / 2) as usize).min(2);
        self.gamepak.rom[ws]
    }

    /// Cycles in which the Game Pak bus is free: the prefetcher keeps reading.
    fn prefetch_run(&mut self, cycles: u32) {
        if self.prefetch.is_active() {
            let cost = self.half_cost(self.prefetch.read_addr());
            self.prefetch.run(cycles, cost);
        }
    }

    /// Bookkeeping around a data access (CPU or DMA) that costs `cycles`.
    fn data_access(&mut self, addr: u32, cycles: u32) {
        if (REGION_GAMEPAK_FIRST..=REGION_GAMEPAK_LAST).contains(&(addr >> 24)) {
            self.prefetch.bus_taken();
        } else {
            self.prefetch_run(cycles);
        }
        self.tick(cycles);
    }

    /// Cycles for an opcode fetch: through the prefetch buffer when it is on and the code runs
    /// from ROM, otherwise a normal access (during which, outside the Game Pak, the unit runs).
    fn code_fetch_cost(&mut self, addr: u32, width: Width, kind: Access) -> u32 {
        let in_rom = matches!(decode(addr).0, Region::Rom(_));
        if in_rom && self.prefetch_enabled() {
            let halves = if width == Width::Word { 2 } else { 1 };
            let cost = self.half_cost(addr);
            if let Some(cycles) = self.prefetch.fetch(addr, halves, cost) {
                return cycles;
            }
            let cycles = self.access_cost(addr, width, kind);
            self.prefetch.start_after(addr.wrapping_add(2 * halves));
            return cycles;
        }
        if in_rom {
            // Prefetch off (or switched off): nothing is buffered.
            self.prefetch.flush();
            return self.access_cost(addr, width, kind);
        }
        let cycles = self.access_cost(addr, width, kind);
        self.prefetch_run(cycles);
        cycles
    }

    fn run_events(&mut self) {
        // Each overflow of timer 0/1 pops a sample from the FIFOs that follow it; the APU first
        // catches up to that cycle so the new sample starts at the right mix tick.
        let apu = &mut self.apu;
        let mut refill = 0;
        self.timers
            .run_until(self.cycles, &mut self.interrupts, |timer, at| {
                apu.run_until(at);
                refill |= apu.timer_overflow(timer);
            });
        self.apu.run_until(self.cycles);
        // The refill DMA runs at the next instruction boundary, like every other DMA here.
        self.dma.request_fifo(refill);
        self.ppu
            .run_until(self.cycles, &mut self.interrupts, &mut self.dma);
        self.reschedule();
    }

    fn reschedule(&mut self) {
        #[cfg(test)]
        if self.reference.is_some() {
            return;
        }
        self.next_event = self
            .timers
            .next_event()
            .min(self.ppu.next_event())
            .min(self.apu.next_event());
    }

    /// Cycles for one access (GBATEK "Address Bus Width and CPU Read/Write Access Widths"):
    /// 1 + wait states, and a 32-bit access over a 16-bit bus costs two halfword accesses, the
    /// second always sequential ("GBA System Control").
    pub fn access_cost(&self, addr: u32, width: Width, kind: Access) -> u32 {
        let wide = width == Width::Word;
        let (region, _) = decode(addr);
        match region {
            Region::Ewram => {
                let field = (self.memcnt >> MEMCNT_EWRAM_WAIT_SHIFT) & 0xF;
                // Field 15 locks the machine up on hardware; we treat it like 14 (unverified).
                let waits = MEMCNT_EWRAM_WAIT_MAX - field.min(MEMCNT_EWRAM_WAIT_MAX - 1);
                let one = 1 + waits;
                if wide {
                    2 * one
                } else {
                    one
                }
            }
            Region::Palette | Region::Vram => {
                if wide {
                    2
                } else {
                    1
                }
            }
            Region::Rom(ws) => {
                let HalfCost { seq: s, nonseq: n } = self.gamepak.rom[ws as usize];
                // Opcode fetches through the prefetch buffer are costed in `code_fetch_cost`.
                let forced_n = addr & ROM_BLOCK_MASK == 0;
                let first = if kind == Access::N || forced_n { n } else { s };
                if wide {
                    first + s
                } else {
                    first
                }
            }
            Region::Sram => self.gamepak.sram,
            // BIOS, IWRAM, I/O, OAM (32-bit, no wait states) and unmapped space.
            _ => 1,
        }
    }

    // ---- CPU code fetches: also feed the open bus and the BIOS latch ----

    /// Fetch a Thumb opcode.
    pub fn fetch16(&mut self, addr: u32, kind: Access) -> u32 {
        // The program counter is where the fetch goes: decide BIOS access rights first.
        self.pc_in_bios = decode(addr).0 == Region::Bios;
        let v = self.value16(addr);
        let cycles = self.code_fetch_cost(addr, Width::Half, kind);
        self.tick(cycles);
        self.note_fetch(v | v << 16);
        v
    }

    /// Fetch an ARM opcode.
    pub fn fetch32(&mut self, addr: u32, kind: Access) -> u32 {
        self.pc_in_bios = decode(addr).0 == Region::Bios;
        let v = self.value32(addr);
        let cycles = self.code_fetch_cost(addr, Width::Word, kind);
        self.tick(cycles);
        self.note_fetch(v);
        v
    }

    fn note_fetch(&mut self, value: u32) {
        self.open_bus = value;
        if self.pc_in_bios {
            self.bios_latch = value;
        }
    }

    // ---- Backup memory ports (see the module comment) ----

    /// The backup chip `addr` reaches, if any.
    fn backup_port(&self, addr: u32) -> Option<BackupPort> {
        match addr >> 24 {
            REGION_SRAM | REGION_SRAM_MIRROR => Some(BackupPort::Window),
            REGION_EEPROM if self.in_eeprom_window(addr) => Some(BackupPort::Eeprom),
            _ => None,
        }
    }

    fn in_eeprom_window(&self, addr: u32) -> bool {
        self.backup.is_eeprom()
            && addr >> 24 == REGION_EEPROM
            && (self.cart.rom().len() <= EEPROM_ANYWHERE_MAX_ROM
                || addr & EEPROM_TOP_WINDOW == EEPROM_TOP_WINDOW)
    }

    /// A read through a backup port. The SRAM/Flash data bus is 8 bits wide, so a 16- or 32-bit
    /// read returns the byte at the exact address repeated in every lane (jsmolka `save` tests 4
    /// and 5). The EEPROM drives only bit 0, one bit per halfword access.
    fn backup_read(&mut self, port: BackupPort, addr: u32, width: Width) -> u32 {
        match port {
            BackupPort::Window => {
                let byte = u32::from(self.backup.window_read(addr & SRAM_WINDOW_MASK));
                match width {
                    Width::Byte => byte,
                    Width::Half => byte * 0x0101,
                    Width::Word => byte * 0x0101_0101,
                }
            }
            BackupPort::Eeprom => {
                let lo = u32::from(self.backup.eeprom_read());
                if width == Width::Word {
                    // Two halfword accesses on the 16-bit GamePak bus: two bits.
                    lo | u32::from(self.backup.eeprom_read()) << 16
                } else {
                    lo
                }
            }
        }
    }

    /// A write through a backup port. A 16- or 32-bit write to the 8-bit SRAM/Flash bus stores
    /// one byte, at the exact address, taken from the value rotated by the address's lane
    /// (jsmolka `save` tests 6-9: `strh` of 0xAABB at an odd address stores 0xAA). The EEPROM
    /// takes bit 0 of each halfword.
    fn backup_write(&mut self, port: BackupPort, addr: u32, value: u32, width: Width) {
        match port {
            BackupPort::Window => {
                let lane = match width {
                    Width::Byte => 0,
                    Width::Half => addr & 1,
                    Width::Word => addr & 3,
                };
                let byte = value.rotate_right(lane * 8) as u8;
                self.backup.window_write(addr & SRAM_WINDOW_MASK, byte);
            }
            BackupPort::Eeprom => {
                self.backup.eeprom_write(value as u8);
                if width == Width::Word {
                    self.backup.eeprom_write((value >> 16) as u8);
                }
            }
        }
    }

    // ---- CPU-facing data accesses: read/write, then charge the cost ----

    pub fn read8(&mut self, addr: u32, kind: Access) -> u32 {
        let v = match self.backup_port(addr) {
            Some(port) => self.backup_read(port, addr, Width::Byte),
            None => u32::from(self.peek8(addr)),
        };
        self.data_access(addr, self.access_cost(addr, Width::Byte, kind));
        v
    }

    /// The halfword a read at `addr` returns, with the read's side effects (EEPROM).
    fn value16(&mut self, addr: u32) -> u32 {
        match self.backup_port(addr) {
            Some(port) => self.backup_read(port, addr, Width::Half),
            None => u32::from(self.peek16(addr)),
        }
    }

    fn value32(&mut self, addr: u32) -> u32 {
        match self.backup_port(addr) {
            Some(port) => self.backup_read(port, addr, Width::Word),
            None => self.peek32(addr),
        }
    }

    /// Reads the aligned halfword (the CPU applies any rotation for misaligned addresses).
    pub fn read16(&mut self, addr: u32, kind: Access) -> u32 {
        let v = self.value16(addr);
        self.data_access(addr, self.access_cost(addr, Width::Half, kind));
        v
    }

    /// Reads the aligned word.
    pub fn read32(&mut self, addr: u32, kind: Access) -> u32 {
        let v = self.value32(addr);
        self.data_access(addr, self.access_cost(addr, Width::Word, kind));
        v
    }

    pub fn write8(&mut self, addr: u32, value: u8, kind: Access) {
        match self.backup_port(addr) {
            Some(port) => self.backup_write(port, addr, u32::from(value), Width::Byte),
            None => self.poke8(addr, value),
        }
        self.data_access(addr, self.access_cost(addr, Width::Byte, kind));
    }

    pub fn write16(&mut self, addr: u32, value: u16, kind: Access) {
        match self.backup_port(addr) {
            Some(port) => self.backup_write(port, addr, u32::from(value), Width::Half),
            None => self.store16(addr & !1, value, 0xFFFF),
        }
        self.data_access(addr, self.access_cost(addr, Width::Half, kind));
    }

    pub fn write32(&mut self, addr: u32, value: u32, kind: Access) {
        match self.backup_port(addr) {
            Some(port) => self.backup_write(port, addr, value, Width::Word),
            None => {
                let a = addr & !3;
                // Low half first: a 32-bit write of TMxCNT_L+H must set the reload before the
                // start bit.
                self.store16(a, value as u16, 0xFFFF);
                self.store16(a + 2, (value >> 16) as u16, 0xFFFF);
            }
        }
        self.data_access(addr & !3, self.access_cost(addr & !3, Width::Word, kind));
    }

    // ---- Accesses without timing (debugging, tests, the trace) ----

    pub fn peek8(&self, addr: u32) -> u8 {
        if decode(addr).0 == Region::Sram {
            // 8-bit bus: the exact byte, not a lane of the aligned halfword.
            return self.backup.window_peek(addr & SRAM_WINDOW_MASK);
        }
        (self.peek16(addr & !1) >> ((addr & 1) * 8)) as u8
    }

    pub fn peek32(&self, addr: u32) -> u32 {
        let a = addr & !3;
        u32::from(self.peek16(a)) | u32::from(self.peek16(a + 2)) << 16
    }

    /// The aligned halfword at `addr`: every read goes through here.
    pub fn peek16(&self, addr: u32) -> u16 {
        let addr = addr & !1;
        let (region, off) = decode(addr);
        let le = |mem: &[u8]| u16::from_le_bytes([mem[off], mem[off + 1]]);
        match region {
            Region::Bios => {
                if self.pc_in_bios {
                    le(&self.bios)
                } else {
                    // Read protection: the last fetched BIOS opcode.
                    (self.bios_latch >> ((addr & 2) * 8)) as u16
                }
            }
            Region::Ewram => le(&self.ewram),
            Region::Iwram => le(&self.iwram),
            Region::Io => self.io_peek16(off as u32),
            Region::Palette => le(&self.ppu.palette),
            Region::Vram => le(&self.ppu.vram),
            Region::Oam => le(&self.ppu.oam),
            Region::Rom(_) if self.in_eeprom_window(addr) => u16::from(self.backup.eeprom_peek()),
            Region::Rom(_) => {
                // A readable GPIO port hides the ROM bytes under it.
                if let Some(port) = self.gpio.read16(off as u32) {
                    return port;
                }
                match self.cart.rom().get(off..off + 2) {
                    Some(b) => u16::from_le_bytes([b[0], b[1]]),
                    // Past the end of the image: the GamePak's multiplexed address/data lines
                    // leave the low address halfword on the bus ("Unpredictable Things").
                    None => (addr >> 1) as u16,
                }
            }
            // 8-bit bus: the byte in both lanes (0xFF without an SRAM/Flash chip).
            Region::Sram => u16::from(self.backup.window_peek(off as u32)) * 0x0101,
            Region::Unmapped => self.open_bus_half(addr),
        }
    }

    fn open_bus_half(&self, addr: u32) -> u16 {
        (self.open_bus >> ((addr & 2) * 8)) as u16
    }

    /// An 8-bit store with the CPU's rules, without timing. Also used by tests to place code.
    pub fn poke8(&mut self, addr: u32, value: u8) {
        let (region, off) = decode(addr);
        let lane = (addr & 1) * 8;
        match region {
            Region::Ewram => self.ewram[off] = value,
            Region::Iwram => self.iwram[off] = value,
            Region::Io => self.io_write16(off as u32 & !1, u16::from(value) << lane, 0xFF << lane),
            // Video memory has no byte lanes for writes: the byte lands in both halves.
            Region::Palette => self.store16(addr & !1, u16::from(value) * 0x0101, 0xFFFF),
            Region::Vram if off < self.vram_bg_end() => {
                self.store16(addr & !1, u16::from(value) * 0x0101, 0xFFFF);
            }
            Region::Sram => self.backup.window_write(off as u32, value),
            // OBJ VRAM and OAM ignore 8-bit writes; BIOS and ROM are read-only.
            _ => {}
        }
    }

    /// End of BG VRAM: bitmap modes give the background 0x14000 bytes.
    fn vram_bg_end(&self) -> usize {
        if self.ppu.mode() >= FIRST_BITMAP_MODE {
            VRAM_BG_END_BITMAP
        } else {
            VRAM_BG_END_TILED
        }
    }

    /// A 16-bit store to the aligned halfword at `addr`; `lanes` selects the bytes written
    /// (only I/O distinguishes, the memories always get the full halfword here).
    fn store16(&mut self, addr: u32, value: u16, lanes: u16) {
        let (region, off) = decode(addr);
        let mem = match region {
            Region::Ewram => &mut self.ewram,
            Region::Iwram => &mut self.iwram,
            Region::Palette => &mut self.ppu.palette,
            Region::Vram => &mut self.ppu.vram,
            Region::Oam => &mut self.ppu.oam,
            Region::Io => {
                self.io_write16(off as u32, value, lanes);
                return;
            }
            // ROM is read-only, except for the GPIO port's three registers.
            Region::Rom(_) if Gpio::in_window(off as u32) => {
                self.gpio.write16(off as u32, value, self.cycles);
                return;
            }
            _ => return,
        };
        mem[off..off + 2].copy_from_slice(&value.to_le_bytes());
    }

    // ---- I/O registers ----

    fn io_half(&self, reg: u32) -> u16 {
        let r = reg as usize;
        u16::from_le_bytes([self.io[r], self.io[r + 1]])
    }

    fn set_io_half(&mut self, reg: u32, value: u16) {
        let r = reg as usize;
        self.io[r..r + 2].copy_from_slice(&value.to_le_bytes());
        if reg == REG_WAITCNT {
            self.gamepak = GamePakTiming::from_waitcnt(u32::from(value));
        }
    }

    /// The value a debug dump shows for `reg` (up to its first 4 bytes): readable halves as a CPU
    /// read sees them, write-only halves as last written. No side effects.
    pub fn debug_io_value(&self, reg: &io::IoReg) -> u32 {
        let start = reg.addr & !1;
        let mut value = 0u32;
        for (i, off) in (start..reg.addr + reg.size.min(4)).step_by(2).enumerate() {
            let half = match self.io_read16(off) {
                Some(v) => v,
                None if off < LCD_REGS_END => self.ppu.reg(off),
                None if apu::owns(off) => self.apu.debug_reg(off),
                None if (off as usize) < IO_SIZE => self.io_half(off),
                None => 0,
            };
            value |= u32::from(half) << (16 * i);
        }
        // Byte registers in the upper lane of their halfword (HALTCNT).
        let lane = (reg.addr & 1) * 8;
        let bits = reg.size.min(4) * 8;
        let mask = if bits >= 32 {
            u32::MAX
        } else {
            (1 << bits) - 1
        };
        (value >> lane) & mask
    }

    fn is_memcnt(off: u32) -> bool {
        (off & MEMCNT_MIRROR_MASK) & !3 == REG_MEMCNT
    }

    /// Halfword read of the I/O region, with GBATEK's rules for unreadable parts.
    fn io_peek16(&self, off: u32) -> u16 {
        if let Some(v) = self.io_read16(off) {
            return v;
        }
        // Unreadable: zero if the other half of its 32-bit fragment reads, else open bus.
        if self.io_read16(off ^ 2).is_some() {
            0
        } else {
            self.open_bus_half(off)
        }
    }

    /// The value of a readable halfword, `None` if it is write-only or unmapped.
    fn io_read16(&self, off: u32) -> Option<u16> {
        if Self::is_memcnt(off) {
            let shift = (off & 2) * 8;
            return Some((self.memcnt >> shift) as u16);
        }
        let info = (*self.io_table.get((off / 2) as usize)?)?;
        if !info.readable {
            return None;
        }
        let value = match off {
            o if o < LCD_REGS_END => self.ppu.read_reg(o),
            REG_KEYINPUT => self.keypad.keyinput(),
            REG_KEYCNT => self.keypad.keycnt(),
            REG_IE => self.interrupts.ie,
            REG_IF => self.interrupts.if_,
            REG_IME => self.interrupts.ime,
            o if apu::owns(o) => self.apu.read_reg(o),
            o if Self::timer_reg(o).is_some() => {
                let (index, high) = Self::timer_reg(o)?;
                self.timer_read(index, high)
            }
            _ => self.io_half(off),
        };
        Some(value & info.read_mask)
    }

    /// Timer index and whether `off` is its CNT_H (else CNT_L).
    fn timer_reg(off: u32) -> Option<(usize, bool)> {
        let rel = off.checked_sub(REG_TM0CNT_L)?;
        let index = (rel / TIMER_STRIDE) as usize;
        (index < TIMER_COUNT).then_some((index, rel % TIMER_STRIDE == 2))
    }

    fn timer_read(&self, index: usize, high: bool) -> u16 {
        #[cfg(test)]
        if let Some(r) = &self.reference {
            return if high {
                r.control(index)
            } else {
                r.counter(index)
            };
        }
        if high {
            self.timers.control(index)
        } else {
            self.timers.counter(index, self.cycles)
        }
    }

    /// Halfword write to the I/O region. `lanes` is 0x00FF / 0xFF00 for byte writes, 0xFFFF
    /// for halfword writes (a word write is two of these, low half first). Bytes outside
    /// `lanes` keep their value, so 8-bit and 16-bit writes compose on every register.
    fn io_write16(&mut self, off: u32, value: u16, lanes: u16) {
        if Self::is_memcnt(off) {
            let shift = (off & 2) * 8;
            let mask = (u32::from(lanes) << shift) & io::MEMCNT.write_mask;
            self.memcnt = (self.memcnt & !mask) | ((u32::from(value) << shift) & mask);
            return;
        }
        let Some(Some(info)) = self.io_table.get((off / 2) as usize).copied() else {
            return; // unmapped: ignored
        };
        let now = self.cycles;
        // Merge the written bytes into the current (writable) value.
        let merge = |old: u16| (old & !lanes) | (value & lanes);
        match off {
            o if o < LCD_REGS_END => {
                let mask = lanes & info.write_mask;
                let new = (self.ppu.reg(o) & !mask) | (value & mask);
                self.ppu.write_reg(o, new, now, &mut self.interrupts);
            }
            // IF: writing 1 acknowledges; only the bytes actually written count.
            REG_IF => self.interrupts.acknowledge(value & lanes),
            REG_IE => {
                let v = merge(self.interrupts.ie);
                self.interrupts.write_ie(v, now);
            }
            REG_IME => {
                let v = merge(self.interrupts.ime);
                self.interrupts.write_ime(v);
            }
            REG_KEYCNT => {
                let v = merge(self.keypad.keycnt());
                if self.keypad.write_keycnt(v) {
                    self.interrupts.request(Irq::Keypad, now);
                }
            }
            // POSTFLG is the low byte, HALTCNT (write-only) the high byte.
            REG_POSTFLG => {
                if lanes & 0x00FF != 0 {
                    self.io[off as usize] = value as u8 & io::POSTFLG.write_mask as u8;
                }
                if lanes & 0xFF00 != 0 {
                    self.write_haltcnt(value);
                }
            }
            o if apu::owns(o) => {
                // Register changes take effect from the next mix tick.
                self.apu.run_until(now);
                self.apu.write_reg(o, value, lanes & info.write_mask);
            }
            o if dma::cnt_h_channel(o).is_some() => {
                if let Some(n) = dma::cnt_h_channel(o) {
                    self.dma_write_control(n, value, lanes & info.write_mask);
                }
            }
            o if Self::timer_reg(o).is_some() => {
                if let Some((index, high)) = Self::timer_reg(o) {
                    let old = self.timer_read_raw(index, high);
                    self.timer_write(index, high, merge(old));
                }
            }
            _ => {
                let mask = lanes & info.write_mask;
                let old = self.io_half(off);
                self.set_io_half(off, (old & !mask) | (value & mask));
            }
        }
    }

    /// The stored (not live) value a partial timer write merges with: CNT_L merges with the
    /// reload register, which is what the byte write changes.
    fn timer_read_raw(&self, index: usize, high: bool) -> u16 {
        if high {
            self.timer_read(index, true)
        } else {
            self.timers_reload(index)
        }
    }

    fn timers_reload(&self, index: usize) -> u16 {
        // The reload register is write-only; keep a copy in the plain storage for byte merges.
        self.io_half(REG_TM0CNT_L + index as u32 * TIMER_STRIDE)
    }

    fn timer_write(&mut self, index: usize, high: bool, value: u16) {
        let now = self.cycles;
        if !high {
            self.set_io_half(REG_TM0CNT_L + index as u32 * TIMER_STRIDE, value);
        }
        #[cfg(test)]
        if let Some(r) = self.reference.as_mut() {
            if high {
                r.write_control(index, value);
            } else {
                r.write_reload(index, value);
            }
            return;
        }
        if high {
            self.timers.write_control(index, value, now);
            self.reschedule();
        } else {
            self.timers.write_reload(index, value);
        }
    }

    // ---- DMA (GBATEK "GBA DMA Transfers"; the channel logic is in `dma.rs`) ----

    fn io_word(&self, reg: u32) -> u32 {
        u32::from(self.io_half(reg)) | u32::from(self.io_half(reg + 2)) << 16
    }

    /// A write to DMAxCNT_H: store the masked bits, then let the channel react to the enable
    /// edge with the current SAD/DAD/CNT_L (write-only, kept in the plain storage).
    fn dma_write_control(&mut self, n: usize, value: u16, mask: u16) {
        let (sad, dad, cnt_l) = dma::register_offsets(n);
        let off = cnt_l + 2;
        let old = self.io_half(off);
        let new = (old & !mask) | (value & mask);
        self.set_io_half(off, new);
        let (sad, dad, cnt_l) = (self.io_word(sad), self.io_word(dad), self.io_half(cnt_l));
        if let Some(w) = self.dma.write_control(n, old, new, sad, dad, cnt_l) {
            self.warnings.push(w);
        }
        // EEPROM size detection: the first DMA3 transfer *to* the chip has 9/73 (512 B) or
        // 17/81 (8 KiB) units (see `cartridge/eeprom.rs`).
        let started = old & dma::CNT_ENABLE == 0 && new & dma::CNT_ENABLE != 0;
        let ch = self.dma.channels[n];
        if n == EEPROM_DMA_CHANNEL && started && self.in_eeprom_window(ch.dst) {
            self.backup.note_eeprom_dma(ch.remaining);
        }
    }

    /// True if a DMA channel wants the bus (the CPU must wait).
    pub fn dma_active(&self) -> bool {
        self.dma.active()
    }

    /// Run DMA until no channel is active. The CPU is paused meanwhile (GBATEK); a trigger that
    /// fires during the transfer (from an event inside `tick`) takes over at the next unit if
    /// its channel has a higher priority, because every unit picks the highest active channel.
    pub fn run_dma(&mut self) {
        while self.dma_step_unit() {}
        // The CPU uses the bus next: the following DMA unit is non-sequential again.
        self.dma.last_channel = None;
    }

    /// Transfer one unit of the highest-priority active channel; false if none is active.
    pub fn dma_step_unit(&mut self) -> bool {
        let Some(n) = self.dma.highest_active() else {
            return false;
        };
        let ch = self.dma.channels[n];
        if ch.fresh {
            self.dma.channels[n].fresh = false;
            let gamepak = |a: u32| matches!(decode(a).0, Region::Rom(_) | Region::Sram);
            self.idle(if gamepak(ch.src) && gamepak(ch.dst) {
                dma::DMA_GAMEPAK_INTERNAL_CYCLES
            } else {
                dma::DMA_INTERNAL_CYCLES
            });
        }
        let kind = if self.dma.last_channel == Some(n) {
            Access::S
        } else {
            Access::N
        };
        self.dma.last_channel = Some(n);
        // Sources below EWRAM (BIOS, unmapped) give the DMA latch instead of memory
        // (unverified: reference-emulator behaviour, see `Dma::latch`).
        let readable = ch.src >= EWRAM_START;
        if ch.unit() == 4 {
            let v = if readable {
                self.read32(ch.src, kind)
            } else {
                self.tick(self.access_cost(ch.src, Width::Word, kind));
                self.dma.latch
            };
            self.dma.latch = v;
            self.write32(ch.dst, v, kind);
        } else {
            let v = if readable {
                self.read16(ch.src, kind) as u16
            } else {
                self.tick(self.access_cost(ch.src, Width::Half, kind));
                (self.dma.latch >> ((ch.src & 2) * 8)) as u16
            };
            self.dma.latch = u32::from(v) * 0x0001_0001;
            self.write16(ch.dst, v, kind);
        }
        // The write may have reprogrammed this very channel (DMA into its own CNT_H).
        if self.dma.channels[n].state != dma::State::Active {
            return true;
        }
        let (_, dad_reg, cnt_l_reg) = dma::register_offsets(n);
        let (dad, cnt_l) = (self.io_word(dad_reg), self.io_half(cnt_l_reg));
        if let UnitEnd::Finished { irq, disable } = self.dma.finish_unit(n, cnt_l, dad) {
            if irq {
                self.interrupts.request(Irq::dma(n), self.cycles);
            }
            if disable {
                let off = cnt_l_reg + 2;
                let v = self.io_half(off) & !dma::CNT_ENABLE;
                self.set_io_half(off, v);
            }
        }
        true
    }

    /// HALTCNT (GBATEK "GBA System Control"): any write halts; bit 7 asks for stop mode.
    fn write_haltcnt(&mut self, value: u16) {
        if value & HALTCNT_STOP != 0 && !self.stop_warned {
            self.stop_warned = true;
            self.warnings
                .push("STOP mode requested: treated as HALT (video and sound keep running)".into());
        }
        self.power = Power::Halted;
    }

    /// Post-BIOS register values that GBATEK documents (`bios::post_boot_io`).
    pub(crate) fn set_post_boot_io(&mut self, postflg: u8, soundbias: u16) {
        self.io[REG_POSTFLG as usize] = postflg;
        self.apu.write_reg(REG_SOUNDBIAS, soundbias, 0xFFFF);
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.ewram);
        w.bytes(&self.iwram);
        w.bytes(&self.io);
        w.u32(self.memcnt);
        self.ppu.save_state(w);
        self.interrupts.save_state(w);
        self.keypad.save_state(w);
        self.timers.save_state(w);
        self.dma.save_state(w);
        self.apu.save_state(w);
        w.bool(self.power == Power::Halted);
        self.prefetch.save_state(w);
        w.u32(self.open_bus);
        w.u32(self.bios_latch);
        w.bool(self.pc_in_bios);
        w.u64(self.cycles);
        w.bool(self.stop_warned);
        self.backup.save_state(w);
        self.gpio.save_state(w);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes(&mut self.ewram)?;
        r.bytes(&mut self.iwram)?;
        r.bytes(&mut self.io)?;
        self.gamepak = GamePakTiming::from_waitcnt(u32::from(self.io_half(REG_WAITCNT)));
        self.memcnt = r.u32()? & io::MEMCNT.write_mask;
        self.ppu.load_state(r)?;
        self.interrupts.load_state(r)?;
        self.keypad.load_state(r)?;
        self.timers.load_state(r)?;
        self.dma.load_state(r)?;
        self.apu.load_state(r)?;
        self.power = if r.bool()? {
            Power::Halted
        } else {
            Power::Running
        };
        self.prefetch.load_state(r)?;
        self.open_bus = r.u32()?;
        self.bios_latch = r.u32()?;
        self.pc_in_bios = r.bool()?;
        self.cycles = r.u64()?;
        self.stop_warned = r.bool()?;
        self.backup.load_state(r)?;
        self.gpio.load_state(r)?;
        // Every event at or before `cycles` was processed when the state was saved. A damaged
        // state that breaks this is refused: catching up on it could take hours.
        if self.cycles > MAX_STATE_CYCLES
            || !self.ppu.schedule_ok(self.cycles)
            || !self.apu.schedule_ok(self.cycles)
            || !self.timers.schedule_ok(self.cycles)
        {
            return Err(StateError::Corrupt(
                "event times do not match the cycle count",
            ));
        }
        // Derived, never saved (invariant 4).
        self.reschedule();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dma::Timing;
    use crate::ppu::{DISPSTAT_HBLANK, DISPSTAT_VBLANK};

    const IO: u32 = 0x0400_0000;

    fn bus() -> Bus {
        Bus::new(
            Cartridge::from_bytes(vec![0xAB; 0x400]).unwrap(),
            vec![0x11, 0x22, 0x33, 0x44],
        )
    }

    #[test]
    fn decode_regions_and_mirrors() {
        assert_eq!(decode(0x0000_3FFF), (Region::Bios, 0x3FFF));
        assert_eq!(decode(0x0000_4000).0, Region::Unmapped);
        assert_eq!(decode(0x0100_0000).0, Region::Unmapped);
        assert_eq!(decode(0x02FC_0004), (Region::Ewram, 4));
        assert_eq!(decode(0x03FF_FFFC), (Region::Iwram, 0x7FFC));
        assert_eq!(decode(0x0500_0402), (Region::Palette, 2));
        assert_eq!(decode(0x0601_8000), (Region::Vram, 0x1_0000));
        assert_eq!(decode(0x0602_0010), (Region::Vram, 0x10));
        assert_eq!(decode(0x07FF_FC00), (Region::Oam, 0));
        assert_eq!(decode(0x0A00_0010), (Region::Rom(1), 0x10));
        assert_eq!(decode(0x0DFF_FFFE), (Region::Rom(2), 0x1FF_FFFE));
        assert_eq!(decode(0x0F01_0001), (Region::Sram, 1));
        assert_eq!(decode(0x1000_0000).0, Region::Unmapped);
        assert_eq!(Region::Ewram.bus_bits(), 16);
        assert_eq!(Region::Iwram.bus_bits(), 32);
    }

    #[test]
    fn access_costs_at_power_on_waitcnt() {
        let b = bus();
        use Access::*;
        use Width::*;
        let cases: [(u32, Width, Access, u32); 17] = [
            (0x0000_0000, Word, N, 1),
            (0x0300_0000, Word, N, 1),
            (0x0400_0000, Word, N, 1),
            (0x0700_0000, Word, N, 1),
            // EWRAM at MEMCNT's power-on 0x0D: 2 wait states -> 3/3/6.
            (0x0200_0000, Byte, N, 3),
            (0x0200_0000, Half, S, 3),
            (0x0200_0000, Word, N, 6),
            (0x0500_0000, Half, N, 1),
            (0x0500_0000, Word, N, 2),
            (0x0600_0000, Word, S, 2),
            // ROM WS0: N = 1+4, S = 1+2; a word is N+S or S+S.
            (0x0800_0004, Half, N, 5),
            (0x0800_0004, Half, S, 3),
            (0x0800_0004, Word, N, 8),
            (0x0800_0004, Word, S, 6),
            // The start of a 128 KiB block is non-sequential even when the CPU says S.
            (0x0802_0000, Half, S, 5),
            (0x0E00_0000, Byte, N, 5),
            // WS2 second access: 8 wait states at power-on.
            (0x0C00_0004, Half, S, 9),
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
        b.write16(IO + REG_WAITCNT, 0x4317, Access::N);
        assert_eq!(b.access_cost(0x0800_0004, Width::Half, Access::N), 4);
        assert_eq!(b.access_cost(0x0800_0004, Width::Half, Access::S), 2);
        assert_eq!(b.access_cost(0x0800_0004, Width::Word, Access::N), 6);
        assert_eq!(b.access_cost(0x0E00_0000, Width::Byte, Access::N), 9);
        // Bit 15 is read-only (GBA cartridge = 0).
        b.write16(IO + REG_WAITCNT, 0xFFFF, Access::N);
        assert_eq!(b.peek16(IO + REG_WAITCNT), 0x5FFF);
    }

    #[test]
    fn memcnt_sets_ewram_waits_and_is_mirrored_every_64k() {
        let mut b = bus();
        assert_eq!(b.peek32(IO + REG_MEMCNT), 0x0D00_0020);
        assert_eq!(b.peek32(0x04AB_0800), 0x0D00_0020, "mirror");
        // 0x0E: 1 wait state -> 2/2/4.
        b.write32(0x0401_0800, 0x0E00_0020, Access::N);
        assert_eq!(b.peek32(IO + REG_MEMCNT), 0x0E00_0020);
        assert_eq!(b.access_cost(0x0200_0000, Width::Half, Access::N), 2);
        assert_eq!(b.access_cost(0x0200_0000, Width::Word, Access::N), 4);
        // Unused bits 6-23 stay zero.
        b.write32(IO + REG_MEMCNT, 0xFFFF_FFFF, Access::N);
        assert_eq!(b.peek32(IO + REG_MEMCNT), 0xFF00_002F);
    }

    #[test]
    fn reads_tick_the_clock_by_their_cost() {
        let mut b = bus();
        b.read32(0x0800_0004, Access::N);
        b.read16(0x0300_0000, Access::S);
        b.idle(2);
        assert_eq!(b.cycles(), 8 + 1 + 2);
    }

    #[test]
    fn ram_mirrors_and_little_endian() {
        let mut b = bus();
        b.write32(0x0300_0010, 0x1122_3344, Access::N);
        assert_eq!(b.peek32(0x0300_8010), 0x1122_3344, "IWRAM every 32 KiB");
        assert_eq!(b.peek8(0x0300_0010), 0x44);
        b.write16(0x0204_0002, 0xBEEF, Access::N);
        assert_eq!(b.peek16(0x0200_0002), 0xBEEF, "EWRAM every 256 KiB");
        b.write16(0x0601_0000, 7, Access::N);
        assert_eq!(b.peek8(0x0601_8000), 7, "VRAM upper mirror");
        assert_eq!(b.peek8(0x0603_8000), 7, "VRAM next 128 KiB step");
        b.write16(0x0700_0004, 9, Access::N);
        assert_eq!(b.peek16(0x0700_0404), 9, "OAM every 1 KiB");
        assert_eq!(b.peek8(0x0800_0000), 0xAB);
        assert_eq!(b.peek8(0x0A00_0000), 0xAB, "ROM in every wait-state window");
        assert_eq!(b.peek8(0x0C00_0000), 0xAB);
    }

    #[test]
    fn byte_writes_to_video_memory() {
        let mut b = bus();
        b.write8(0x0500_0021, 0x12, Access::N);
        assert_eq!(
            b.peek16(0x0500_0020),
            0x1212,
            "palette: byte in both halves"
        );
        b.write8(0x0600_0010, 0x34, Access::N);
        assert_eq!(b.peek16(0x0600_0010), 0x3434, "BG VRAM");
        b.write8(0x0601_0010, 0x56, Access::N);
        assert_eq!(
            b.peek16(0x0601_0010),
            0,
            "OBJ VRAM ignores bytes in tile modes"
        );
        b.write8(0x0701_0000, 0x78, Access::N);
        assert_eq!(b.peek16(0x0700_0000), 0, "OAM ignores bytes");
        // Bitmap mode 3: BG VRAM extends to 0x14000.
        b.write16(IO + REG_DISPCNT, 3, Access::N);
        b.write8(0x0601_0010, 0x56, Access::N);
        assert_eq!(b.peek16(0x0601_0010), 0x5656);
        b.write8(0x0601_4010, 0x56, Access::N);
        assert_eq!(b.peek16(0x0601_4010), 0, "OBJ VRAM in bitmap modes");
    }

    #[test]
    fn rom_past_the_end_shows_the_address() {
        let b = bus();
        // The image is 0x400 bytes.
        assert_eq!(b.peek16(0x0800_0400), 0x0200);
        assert_eq!(b.peek32(0x0800_1000), 0x0801_0800);
        assert_eq!(b.peek8(0x0800_0403), 0x02);
    }

    #[test]
    fn open_bus_returns_the_last_fetched_opcode() {
        let mut b = bus();
        b.write32(0x0300_0000, 0xE1A0_0000, Access::N);
        b.fetch32(0x0300_0000, Access::N);
        assert_eq!(b.peek32(0x0100_0000), 0xE1A0_0000);
        assert_eq!(b.peek16(0x1000_0002), 0xE1A0);
        b.write16(0x0300_0010, 0x4770, Access::N);
        b.fetch16(0x0300_0010, Access::N);
        assert_eq!(b.peek32(0x0000_4000), 0x4770_4770, "Thumb: both halves");
    }

    #[test]
    fn bios_is_read_protected_outside_the_bios() {
        let mut b = bus();
        b.fetch32(0x0000_0000, Access::N);
        assert_eq!(
            b.peek32(0),
            0x4433_2211,
            "readable while executing in the BIOS"
        );
        b.fetch32(0x0800_0000, Access::N);
        b.fetch32(0x0800_0004, Access::N);
        assert_eq!(b.peek32(0x10), 0x4433_2211, "latched last BIOS opcode");
    }

    #[test]
    fn io_reads_follow_the_register_table() {
        let mut b = bus();
        b.write32(0x0300_0000, 0xDEAD_BEEF, Access::N);
        b.fetch32(0x0300_0000, Access::N);
        // BG0HOFS/BG0VOFS: a write-only word reads open bus.
        b.write16(IO + 0x10, 0x1FF, Access::N);
        assert_eq!(b.peek32(IO + 0x10), 0xDEAD_BEEF);
        // 0xE0: unused word -> open bus. Past the map -> open bus.
        assert_eq!(b.peek32(IO + 0xE0), 0xDEAD_BEEF);
        assert_eq!(b.peek32(IO + 0x1000), 0xDEAD_BEEF);
        // BLDY (W) with an unused upper half: lower is unreadable, upper unmapped -> open bus.
        assert_eq!(b.peek16(IO + 0x54), 0xBEEF);
        // DMA0CNT_L (W) next to DMA0CNT_H (R/W): zero.
        assert_eq!(b.peek16(IO + 0xB8), 0);
        // IME: the unused upper half of a readable word reads zero.
        assert_eq!(b.peek16(IO + 0x20A), 0);
        // Reserved bits stay zero.
        b.write16(IO + 0x48, 0xFFFF, Access::N);
        assert_eq!(b.peek16(IO + 0x48), 0x3F3F);
        // Read-only register ignores writes.
        b.write16(IO + REG_KEYINPUT, 0, Access::N);
        assert_eq!(b.peek16(IO + REG_KEYINPUT), 0x03FF);
    }

    #[test]
    fn io_byte_and_word_writes_compose() {
        let mut b = bus();
        b.write16(IO + 0x50, 0x1234, Access::N); // BLDCNT
        b.write8(IO + 0x51, 0x3F, Access::N);
        assert_eq!(
            b.peek16(IO + 0x50),
            0x3F34,
            "byte write changes only its byte"
        );
        b.write32(IO + 0x48, 0x0102_0304, Access::N); // WININ + WINOUT
        assert_eq!(b.peek16(IO + 0x48), 0x0304);
        assert_eq!(b.peek16(IO + 0x4A), 0x0102);
        assert_eq!(b.peek8(IO + 0x4B), 0x01);
    }

    #[test]
    fn interrupt_registers() {
        let mut b = bus();
        b.write16(IO + REG_IE, 0xFFFF, Access::N);
        assert_eq!(b.peek16(IO + REG_IE), 0x3FFF);
        b.interrupts.request(Irq::VBlank, 0);
        b.interrupts.request(Irq::Keypad, 0);
        // Byte write to IF's upper byte acknowledges only bits 8-15.
        b.write8(IO + REG_IF + 1, 0xFF, Access::N);
        assert_eq!(b.peek16(IO + REG_IF), 0x0001);
        b.write16(IO + REG_IF, 0x0001, Access::N);
        assert_eq!(b.peek16(IO + REG_IF), 0);
        b.write32(IO + REG_IME, 0xFFFF_FFFF, Access::N);
        assert_eq!(b.peek32(IO + REG_IME), 1);
    }

    #[test]
    fn haltcnt_halts_and_stop_warns_once() {
        let mut b = bus();
        b.write8(IO + REG_POSTFLG, 1, Access::N);
        assert_eq!(b.power(), Power::Running, "POSTFLG alone does not halt");
        assert_eq!(b.peek8(IO + REG_POSTFLG), 1);
        b.write8(IO + REG_POSTFLG + 1, 0, Access::N);
        assert_eq!(b.power(), Power::Halted);
        assert_eq!(b.peek16(IO + REG_POSTFLG), 1, "HALTCNT is write-only");
        b.wake();
        b.write8(IO + REG_POSTFLG + 1, 0x80, Access::N);
        b.write8(IO + REG_POSTFLG + 1, 0x80, Access::N);
        assert_eq!(b.take_warnings().len(), 1);
    }

    #[test]
    fn keypad_registers_and_irq() {
        let mut b = bus();
        assert_eq!(b.peek16(IO + REG_KEYINPUT), 0x03FF);
        b.set_keys(1);
        assert_eq!(b.peek16(IO + REG_KEYINPUT), 0x03FE);
        b.write16(IO + REG_KEYCNT, 0x4001, Access::N); // IRQ on A (OR)
        assert_eq!(b.interrupts.if_, Irq::Keypad.bit());
    }

    #[test]
    fn timer_registers_and_horizon() {
        let mut b = bus();
        // 32-bit write: reload 0xFFF0 and start at F/1 with IRQ, in one access.
        b.write32(IO + REG_TM0CNT_L, 0x00C0_FFF0, Access::N);
        let start = b.cycles() - 1; // the write happened before its 1-cycle cost
        assert_eq!(b.next_event, start + 16);
        assert_eq!(b.peek16(IO + REG_TM0CNT_L), 0xFFF1);
        b.tick(14);
        assert_eq!(b.interrupts.if_, 0);
        b.tick(1);
        assert_eq!(b.interrupts.if_, Irq::Timer0.bit());
        assert_eq!(b.peek16(IO + REG_TM0CNT_L), 0xFFF0);
        // Byte write to the reload's high byte keeps the low byte.
        b.write8(IO + REG_TM0CNT_L + 1, 0x80, Access::N);
        assert_eq!(b.timers_reload(0), 0x80F0);
    }

    #[test]
    fn the_ppu_drives_dispstat_vcount_irqs_and_dma() {
        let mut b = bus();
        // VBlank + HBlank IRQ enables; DISPSTAT's flag bits are read-only.
        b.write16(IO + REG_DISPSTAT, 0x0018 | 0x7, Access::N);
        assert_eq!(
            b.peek16(IO + REG_DISPSTAT) & 0x7,
            0x4,
            "only the LYC=0 match"
        );
        // A VBlank DMA: one halfword from EWRAM to IWRAM.
        b.write16(0x0200_0000, 0xCAFE, Access::N);
        program_dma(
            &mut b,
            1,
            0x0200_0000,
            0x0300_0000,
            1,
            dma::CNT_ENABLE | 1 << 12,
        );
        let now = b.cycles();
        b.tick((ppu::HBLANK_START_CYCLE - now) as u32);
        assert_ne!(b.peek16(IO + REG_DISPSTAT) & DISPSTAT_HBLANK, 0);
        assert_eq!(b.interrupts.if_, Irq::HBlank.bit());
        b.tick((CYCLES_PER_LINE * 160 - ppu::HBLANK_START_CYCLE) as u32);
        assert_eq!(b.peek16(IO + REG_VCOUNT), 160);
        assert_ne!(b.peek16(IO + REG_DISPSTAT) & DISPSTAT_VBLANK, 0);
        assert_ne!(b.interrupts.if_ & Irq::VBlank.bit(), 0);
        assert!(b.dma_active(), "VBlank DMA started");
        b.run_dma();
        assert_eq!(b.peek16(0x0300_0000), 0xCAFE);
        b.tick((CYCLES_PER_LINE * 67) as u32);
        assert_eq!(b.peek16(IO + REG_VCOUNT), 227);
        assert_eq!(
            b.peek16(IO + REG_DISPSTAT) & DISPSTAT_VBLANK,
            0,
            "not in line 227"
        );
        b.tick(CYCLES_PER_LINE as u32);
        assert_eq!(b.peek16(IO + REG_VCOUNT), 0, "wraps to line 0");
    }

    /// Program channel `n` through the I/O registers, as the CPU would.
    fn program_dma(b: &mut Bus, n: usize, sad: u32, dad: u32, count: u16, cnt_h: u16) {
        let (s, d, c) = dma::register_offsets(n);
        b.write32(IO + s, sad, Access::N);
        b.write32(IO + d, dad, Access::N);
        b.write16(IO + c, count, Access::N);
        b.write16(IO + c + 2, cnt_h, Access::N);
    }

    const ENABLE_WORD: u16 = dma::CNT_ENABLE | dma::CNT_WORD;

    #[test]
    fn dma3_rom_to_iwram_costs_what_gbatek_says() {
        let mut b = bus();
        program_dma(&mut b, 3, 0x0800_0000, 0x0300_0000, 4, ENABLE_WORD);
        assert!(b.dma_active(), "immediate timing starts at once");
        let before = b.cycles();
        b.run_dma();
        // GBATEK "Transfer Rate/Timing": 2I + reads (1N + 3S) + writes (1N + 3S). ROM WS0 at
        // WAITCNT 0: a word is N 5 + S 3 = 8 first, then S 3 + S 3 = 6; IWRAM 1 each.
        assert_eq!(b.cycles() - before, 2 + (8 + 1) + 3 * (6 + 1));
        assert_eq!(b.peek32(0x0300_000C), 0xABAB_ABAB);
        assert!(!b.dma_active());
        assert_eq!(b.peek16(IO + 0xDE) & dma::CNT_ENABLE, 0, "enable cleared");
    }

    #[test]
    fn dma_16bit_copy_with_irq_and_alignment() {
        let mut b = bus();
        for i in 0..4u32 {
            b.write16(0x0200_0000 + i * 2, 0x1000 + i as u16, Access::N);
        }
        b.write16(IO + REG_IE, 0x0200, Access::N);
        // Misaligned addresses are forced to the halfword.
        program_dma(
            &mut b,
            1,
            0x0200_0001,
            0x0300_0101,
            4,
            dma::CNT_ENABLE | dma::CNT_IRQ,
        );
        b.run_dma();
        assert_eq!(b.peek16(0x0300_0100), 0x1000);
        assert_eq!(b.peek16(0x0300_0106), 0x1003);
        assert_eq!(b.interrupts.if_, Irq::Dma1.bit());
    }

    #[test]
    fn dma0_cannot_reach_the_gamepak_and_reads_the_latch_below_ewram() {
        let mut b = bus();
        b.write32(0x0200_0000, 0xCAFE_F00D, Access::N);
        program_dma(&mut b, 3, 0x0200_0000, 0x0300_0000, 1, ENABLE_WORD);
        b.run_dma();
        // DMA0SAD keeps 27 bits: 0x08000000 becomes 0 (the BIOS), which a DMA cannot read.
        program_dma(&mut b, 0, 0x0800_0000, 0x0300_0010, 2, ENABLE_WORD);
        assert_eq!(b.dma.channels[0].src, 0);
        b.run_dma();
        assert_eq!(b.peek32(0x0300_0010), 0xCAFE_F00D, "DMA latch");
        assert_eq!(b.peek32(0x0300_0014), 0xCAFE_F00D);
    }

    #[test]
    fn dma_writes_reach_io_registers() {
        let mut b = bus();
        // Two halfwords to TM0CNT_L/H: reload 0xFF00, then start (bit 7).
        b.write16(0x0200_0000, 0xFF00, Access::N);
        b.write16(0x0200_0002, 0x0080, Access::N);
        program_dma(
            &mut b,
            3,
            0x0200_0000,
            IO + REG_TM0CNT_L,
            2,
            dma::CNT_ENABLE,
        );
        b.run_dma();
        assert_eq!(
            b.peek16(IO + REG_TM0CNT_L + 2),
            0x0080,
            "timer started by DMA"
        );
        b.tick(10);
        assert!(b.peek16(IO + REG_TM0CNT_L) > 0xFF00, "and counting");
    }

    #[test]
    fn hblank_dma_repeats_and_higher_priority_preempts() {
        let mut b = bus();
        for i in 0..8u32 {
            b.write32(0x0200_0000 + i * 4, i, Access::N);
        }
        // DMA3: 8 words, immediate. Run two units by hand.
        program_dma(&mut b, 3, 0x0200_0000, 0x0300_0000, 8, ENABLE_WORD);
        assert!(b.dma_step_unit() && b.dma_step_unit());
        assert_eq!(b.dma.channels[3].remaining, 6);
        // DMA0: HBlank, repeat, increment+reload, one word each time.
        let hblank = 2 << 12;
        let reload = 3 << 5;
        program_dma(
            &mut b,
            0,
            0x0200_0010,
            0x0300_0100,
            1,
            ENABLE_WORD | dma::CNT_REPEAT | hblank | reload,
        );
        assert_eq!(b.dma.highest_active(), Some(3), "armed, not active");
        b.dma.trigger(Timing::HBlank);
        assert_eq!(b.dma.highest_active(), Some(0), "pre-empts DMA3");
        assert!(b.dma_step_unit());
        assert_eq!(b.peek32(0x0300_0100), 4);
        assert_eq!(b.dma.channels[0].state, dma::State::Armed, "re-armed");
        assert_eq!(b.dma.channels[3].remaining, 6, "DMA3 paused meanwhile");
        b.run_dma();
        assert_eq!(b.peek32(0x0300_001C), 7, "DMA3 resumed and finished");
        b.dma.trigger(Timing::HBlank);
        b.run_dma();
        assert_eq!(
            b.peek32(0x0300_0100),
            5,
            "next HBlank: same destination, next source"
        );
        assert_ne!(
            b.peek16(IO + 0xBA) & dma::CNT_ENABLE,
            0,
            "repeat keeps enable"
        );
    }

    #[test]
    fn dma_state_round_trip_mid_transfer() {
        let mut b = bus();
        for i in 0..8u32 {
            b.write32(0x0200_0000 + i * 4, 0x100 + i, Access::N);
        }
        program_dma(&mut b, 2, 0x0200_0000, 0x0300_0000, 8, ENABLE_WORD);
        b.dma_step_unit();
        b.dma_step_unit();
        let mut w = StateWriter::new();
        b.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut back = bus();
        back.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(back.dma, b.dma);
        b.run_dma();
        back.run_dma();
        assert_eq!(back.cycles(), b.cycles());
        assert_eq!(back.peek32(0x0300_001C), 0x107);
    }

    /// A bus whose ROM (of `len` bytes) carries the backup ID string `id`.
    fn bus_with_backup(id: &[u8], len: usize) -> Bus {
        let mut rom = vec![0u8; len];
        rom[0x100..0x100 + id.len()].copy_from_slice(id);
        Bus::new(Cartridge::from_bytes(rom).unwrap(), vec![0; 4])
    }

    #[test]
    fn sram_width_rules_and_mirrors() {
        let mut b = bus_with_backup(b"SRAM_V113", 0x400);
        assert_eq!(b.read8(0x0E00_0000, Access::N), 0xFF, "fresh");
        b.write8(0x0E00_0010, 0x12, Access::N);
        assert_eq!(b.read8(0x0E01_0010, Access::N), 0x12, "64 KiB mirror");
        assert_eq!(b.read8(0x0F00_0010, Access::N), 0x12, "0x0F mirror");
        assert_eq!(b.read16(0x0E00_0010, Access::N), 0x1212);
        assert_eq!(b.read32(0x0E00_0010, Access::N), 0x1212_1212);
        // Odd address: the byte there, replicated (not a lane of the aligned halfword).
        b.write8(0x0E00_0011, 0x34, Access::N);
        assert_eq!(b.read16(0x0E00_0011, Access::N), 0x3434);
        assert_eq!(b.peek8(0x0E00_0011), 0x34);
        // A wide write stores one byte, rotated by the lane.
        b.write16(0x0E00_0021, 0xAABB, Access::N);
        assert_eq!(b.peek8(0x0E00_0021), 0xAA);
        assert_eq!(b.peek8(0x0E00_0020), 0xFF, "neighbour untouched");
        b.write32(0x0E00_0032, 0xAABB_CCDD, Access::N);
        assert_eq!(b.peek8(0x0E00_0032), 0xBB);
        assert_eq!(b.peek8(0x0E00_0030), 0xFF);
        assert_eq!(b.peek8(0x0E00_0033), 0xFF);
        assert!(b.backup.take_dirty());
    }

    #[test]
    fn no_backup_reads_ff_and_ignores_writes() {
        let mut b = bus();
        b.write8(0x0E00_0000, 0, Access::N);
        assert_eq!(b.read8(0x0E00_0000, Access::N), 0xFF);
        assert_eq!(b.read32(0x0F00_0000, Access::N), 0xFFFF_FFFF);
    }

    #[test]
    fn eeprom_window_depends_on_the_rom_size() {
        // 16 MiB or less: anywhere in 0x0D; the chip answers 1 (ready) instead of ROM data.
        let mut small = bus_with_backup(b"EEPROM_V124", 0x400);
        assert_eq!(small.read16(0x0D00_0000, Access::N), 1);
        assert_eq!(small.peek16(0x0D12_3456), 1);
        assert_eq!(small.read8(0x0E00_0000, Access::N), 0xFF, "no SRAM window");
        // Larger ROMs: only the top 256 bytes; below them is ROM (here: past the image, the
        // address pattern).
        let mut big = bus_with_backup(b"EEPROM_V124", 16 * 1024 * 1024 + 4);
        assert_eq!(big.read16(0x0DFF_FF00, Access::N), 1);
        assert_eq!(big.read16(0x0DFF_FEFE, Access::N), 0xFF7F);
        // A ROM without EEPROM sees ROM in 0x0D everywhere.
        assert_eq!(bus().peek16(0x0D00_0000), 0);
    }

    #[test]
    fn dma3_to_the_eeprom_sets_its_size() {
        let mut b = bus_with_backup(b"EEPROM_V124", 0x400);
        program_dma(&mut b, 3, 0x0200_0000, 0x0D00_0000, 17, dma::CNT_ENABLE);
        b.run_dma();
        assert_eq!(b.backup.save_data().map(|d| d.len()), Some(8192));
        // DMA to EEPROM on another channel or from it does not decide anything.
        let mut b = bus_with_backup(b"EEPROM_V124", 0x400);
        program_dma(&mut b, 3, 0x0D00_0000, 0x0200_0000, 68, dma::CNT_ENABLE);
        b.run_dma();
        assert_eq!(b.backup.save_data(), None);
    }

    #[test]
    fn state_round_trip_includes_the_backup() {
        let mut b = bus_with_backup(b"FLASH1M_V103", 0x400);
        for (a, v) in [
            (0x5555, 0xAA),
            (0x2AAA, 0x55),
            (0x5555, 0xA0),
            (0x0042, 0x24),
        ] {
            b.write8(0x0E00_0000 + a, v, Access::N);
        }
        let mut w = StateWriter::new();
        b.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut back = bus_with_backup(b"FLASH1M_V103", 0x400);
        back.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(back.peek8(0x0E00_0042), 0x24);
        // A state from a cartridge with another chip is refused.
        let mut other = bus_with_backup(b"SRAM_V113", 0x400);
        assert!(other.load_state(&mut StateReader::new(&bytes)).is_err());
    }

    #[test]
    fn state_round_trip() {
        let mut b = bus();
        b.write32(0x0200_0000, 1, Access::N);
        b.write32(0x0300_0000, 2, Access::N);
        b.write32(0x0600_0000, 3, Access::N);
        b.write16(0x0500_0000, 0x7FFF, Access::N);
        b.write16(IO + REG_DISPSTAT, 0x3318, Access::N); // LYC 0x33, VBlank+HBlank IRQ enables
        b.write32(IO + REG_TM0CNT_L, 0x0081_8000, Access::N); // F/64, running
        b.write16(IO + REG_IE, 0x0008, Access::N);
        b.write32(IO + REG_MEMCNT, 0x0E00_0020, Access::N);
        b.write16(IO + REG_KEYCNT, 0x0003, Access::N);
        b.fetch32(0x0300_0000, Access::N);
        b.set_keys(5);
        b.write8(IO + REG_POSTFLG + 1, 0, Access::N);
        b.tick(60_000); // line 48, mid-draw
        let mut w = StateWriter::new();
        b.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut back = bus();
        back.load_state(&mut StateReader::new(&bytes)).unwrap();
        for addr in [
            0x0200_0000,
            0x0300_0000,
            0x0600_0000,
            IO + REG_TM0CNT_L,
            IO + REG_IE,
            IO + REG_MEMCNT,
            IO + REG_KEYCNT,
            IO + REG_KEYINPUT,
            IO + REG_DISPSTAT, // DISPSTAT flags + VCOUNT, mid-line
            0x0500_0000,
            0x0100_0000, // open bus
        ] {
            assert_eq!(back.peek32(addr), b.peek32(addr), "{addr:#x}");
        }
        assert_eq!(back.power(), Power::Halted);
        assert_eq!(back.cycles(), b.cycles());
        assert_eq!(back.next_event, b.next_event, "recomputed on load");
        assert!(back
            .load_state(&mut StateReader::new(&bytes[..10]))
            .is_err());
    }
}
