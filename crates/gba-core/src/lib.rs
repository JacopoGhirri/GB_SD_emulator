//! Game Boy Advance emulator core. std only: no I/O, no threads, no globals, no `unsafe`.
//!
//! Public API of CLAUDE.md section 4.1. The ARM7TDMI CPU (phase G2) runs on a cycle-accounted
//! bus with the real memory map, I/O registers, interrupts, timers, keypad and HALT (phase G3),
//! the four DMA channels and the high-level BIOS (SWI services in Rust, phase G4), the
//! cartridge backup chips: SRAM, Flash and EEPROM (phase G5), and the PPU's display timing and
//! background renderer, modes 0-5 (phase G6), sprites and effects (G7), sound (G9), the
//! cartridge GPIO port with its real-time clock (G10), whole-machine save states (G11) and the
//! Game Pak prefetch buffer (G12). The components are private modules; this file is the API.
//! docs/ARCHITECTURE.md section 10 explains the design.

mod apu;
mod bios;
mod bus;
pub mod cartridge;
mod cpu;
mod dma;
pub mod input_script;
mod interrupts;
mod io;
mod keypad;
mod ppu;
mod prefetch;
pub mod state;
mod timer;

pub use bus::{CYCLES_PER_FRAME, CYCLES_PER_LINE};
pub use cartridge::rtc::DEFAULT_RTC_BASE;
pub use cartridge::{BackupType, Cartridge, CartridgeError, Header, SaveError};
pub use io::IoReg;
pub use ppu::debug::{DebugImage, DEBUG_TRANSPARENT};
pub use ppu::obj::{ObjAttrs, ObjMode};
pub use ppu::render::rgb;
pub use state::StateError;

use bus::{Bus, Power};
use cpu::Cpu;

/// Screen size in pixels.
pub const SCREEN_WIDTH: usize = 240;
pub const SCREEN_HEIGHT: usize = 160;

/// Which BIOS the machine uses (CLAUDE.md section 4.3).
#[derive(Clone, Debug, Default)]
pub enum Bios {
    /// High-level emulation: SWI services in Rust, post-BIOS start state.
    #[default]
    Hle,
    /// A user-supplied 16 KiB BIOS image, run for real. Never bundled.
    Image(Vec<u8>),
}

#[derive(Clone, Debug, Default)]
pub struct GbaConfig {
    pub bios: Bios,
}

/// The ten buttons as bits, in the order of the hardware KEYINPUT register (GBATEK "GBA Keypad
/// Input"). Here a set bit means *pressed*; the register itself is active-low (`keypad.rs`
/// inverts it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys(pub u16);

impl Keys {
    pub const A: u16 = 1 << 0;
    pub const B: u16 = 1 << 1;
    pub const SELECT: u16 = 1 << 2;
    pub const START: u16 = 1 << 3;
    pub const RIGHT: u16 = 1 << 4;
    pub const LEFT: u16 = 1 << 5;
    pub const UP: u16 = 1 << 6;
    pub const DOWN: u16 = 1 << 7;
    pub const R: u16 = 1 << 8;
    pub const L: u16 = 1 << 9;
    /// All ten button bits.
    pub const MASK: u16 = 0x03FF;

    pub fn pressed(self, button: u16) -> bool {
        self.0 & button != 0
    }
}

/// ARM opcode `b .` (branch to itself, condition AL): the idle loop test ROMs end in.
const ARM_BRANCH_TO_SELF: u32 = 0xEAFF_FFFE;
/// Thumb opcode `b .`.
const THUMB_BRANCH_TO_SELF: u32 = 0xE7FE;

/// A snapshot of the CPU for traces and test verdicts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CpuSnapshot {
    /// R0-R15 of the current mode. R15 is the address of the instruction about to execute
    /// (not the pipelined PC+8 software reads), which is what a trace reader wants.
    pub regs: [u32; 16],
    pub cpsr: u32,
    pub thumb: bool,
    /// The instruction about to execute (Thumb: low 16 bits).
    pub opcode: u32,
}

impl CpuSnapshot {
    /// One trace line: `R00..R15 CPSR [ARM|THUMB] opcode`, all in hex.
    pub fn trace_line(&self) -> String {
        use std::fmt::Write;
        let mut line = String::with_capacity(160);
        for r in &self.regs {
            let _ = write!(line, "{r:08X} ");
        }
        let _ = write!(line, "{:08X} ", self.cpsr);
        if self.thumb {
            let _ = write!(line, "THUMB {:04X}", self.opcode);
        } else {
            let _ = write!(line, "ARM {:08X}", self.opcode);
        }
        line
    }

    /// True if the instruction about to execute is an unconditional branch to itself: the
    /// idle loop that jsmolka's and FuzzARM's ROMs end in.
    pub fn in_idle_loop(&self) -> bool {
        if self.thumb {
            self.opcode == THUMB_BRANCH_TO_SELF
        } else {
            self.opcode == ARM_BRANCH_TO_SELF
        }
    }
}

/// Bump when the layout of any component's `save_state` changes. Old states are rejected, not
/// guessed at. History: 1 = phase G11; 2 = phase G12 (the bus saves the prefetch buffer).
const STATE_VERSION: u32 = 2;
/// magic + version + BIOS mode + BIOS hash + cartridge id + payload length + payload checksum.
const STATE_HEADER_LEN: usize = 4 + 4 + 1 + 8 + 8 + 4 + 8;
const BIOS_MODE_HLE: u8 = 0;
const BIOS_MODE_IMAGE: u8 = 1;
/// Cartridge header bytes that name the game (GBATEK "GBA Cartridge Header": title 0A0h to
/// complement check 0BDh, plus the two reserved bytes).
const HEADER_ID_RANGE: std::ops::Range<usize> = 0xA0..0xC0;

/// The machine.
pub struct Gba {
    cpu: Cpu,
    bus: Bus,
    keys: Keys,
    warnings: Vec<String>,
}

impl Gba {
    pub fn new(cart: Cartridge, cfg: GbaConfig) -> Gba {
        let mut warnings = cart.header().warnings();
        if cart.backup_type() == BackupType::None {
            warnings.push("no backup ID string found in the ROM: saving is disabled".into());
        }
        // A user-supplied BIOS image runs for real: SWIs, IRQs and undefined instructions go
        // through its own vectors. The machine still starts in the post-BIOS state (the boot
        // intro is skipped; it would also need the PPU's VBlank interrupts).
        let image = match cfg.bios {
            Bios::Image(image) if image.len() == bus::BIOS_SIZE => Some(image),
            Bios::Image(image) => {
                warnings.push(format!(
                    "BIOS image is {} bytes, expected {}: using the built-in BIOS",
                    image.len(),
                    bus::BIOS_SIZE
                ));
                None
            }
            Bios::Hle => None,
        };
        let hle = image.is_none();
        let mut bus = Bus::new(cart, image.unwrap_or_else(bios::hle_image));
        bus.set_hle_bios(hle);
        bios::post_boot_io(&mut bus);
        let mut cpu = Cpu::new();
        bios::post_boot_state(&mut cpu);
        cpu.jump(&mut bus, bios::ROM_ENTRY);
        bios::set_boot_latch(&mut bus);
        Gba {
            cpu,
            bus,
            keys: Keys::default(),
            warnings,
        }
    }

    pub fn cartridge(&self) -> &Cartridge {
        &self.bus.cart
    }

    /// Execute one instruction, or enter the IRQ handler, or let a halted CPU idle; returns the
    /// cycles it took.
    ///
    /// Interrupts are checked once per instruction boundary (GBATEK "GBA Interrupt Control"):
    /// a halted CPU wakes when `IE & IF != 0`, whatever IME says; it then takes the IRQ only if
    /// IME = 1 and CPSR.I = 0. While halted, time jumps to the next event or scanline boundary
    /// (the bus picks the step) instead of idling one cycle at a time.
    pub fn step(&mut self) -> u32 {
        let before = self.bus.cycles();
        // An active DMA owns the bus: the CPU (halted or not) and interrupts wait until it is
        // done (GBATEK "GBA DMA Transfers").
        if self.bus.dma_active() {
            self.bus.run_dma();
            return (self.bus.cycles() - before) as u32;
        }
        if self.bus.power() == Power::Halted {
            if self.bus.interrupts.pending() {
                self.bus.wake();
            } else {
                let skip = self.bus.cycles_to_next_event();
                self.bus.idle(skip);
                return (self.bus.cycles() - before) as u32;
            }
        }
        if !(self.bus.interrupts.irq_line(before) && self.cpu.irq(&mut self.bus)) {
            self.cpu.step(&mut self.bus);
        }
        (self.bus.cycles() - before) as u32
    }

    /// True if a DMA channel is active: it runs at the start of the next [`Gba::step`] (an
    /// immediate transfer just enabled, or an HBlank/VBlank/FIFO trigger that just fired). A
    /// transfer is never left half-done between steps.
    pub fn dma_pending(&self) -> bool {
        self.bus.dma_active()
    }

    /// True while the CPU waits in HALT.
    pub fn halted(&self) -> bool {
        self.bus.power() == Power::Halted
    }

    /// Run until a frame is complete: the instruction during which VBlank starts (line 160).
    /// Frames keep coming in forced blank or with a blank display, so pacing never stalls.
    pub fn run_frame(&mut self) {
        // A frame completed by an earlier `step` call (outside `run_frame`) does not count.
        self.bus.ppu.take_frame_ready();
        while !self.bus.ppu.take_frame_ready() {
            self.step();
        }
    }

    /// Frames completed (VBlank starts) since power-on.
    pub fn frames(&self) -> u64 {
        self.bus.ppu.frames()
    }

    /// Cycles since power-on.
    pub fn cycles(&self) -> u64 {
        self.bus.cycles()
    }

    /// The CPU state before the next instruction (for traces and test verdicts).
    pub fn cpu_snapshot(&self) -> CpuSnapshot {
        let mut regs = self.cpu.regs.r;
        regs[15] = self.cpu.executing_address();
        CpuSnapshot {
            regs,
            cpsr: self.cpu.regs.cpsr(),
            thumb: self.cpu.regs.thumb(),
            opcode: self.cpu.opcode(),
        }
    }

    /// Read memory without side effects or timing (debugging and tests).
    pub fn peek32(&self, addr: u32) -> u32 {
        self.bus.peek32(addr)
    }

    /// One byte, without side effects or timing (on the 8-bit SRAM/Flash bus: the exact byte).
    pub fn peek8(&self, addr: u32) -> u8 {
        self.bus.peek8(addr)
    }

    /// The last complete frame: 240x160 pixels, 0x00RRGGBB, row by row.
    pub fn framebuffer(&self) -> &[u32] {
        self.bus.ppu.framebuffer()
    }

    /// FNV-1a hash of the framebuffer (for recorded frame hashes; same scheme as `gb-core`).
    pub fn framebuffer_hash(&self) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for px in self.framebuffer() {
            for b in px.to_le_bytes() {
                h ^= u64::from(b);
                h = h.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        h
    }

    // ---- Debug views (gba-cli dumps; CLAUDE.md section 8). None of them changes the machine. ----

    /// Background `bg` (0-3) alone, as the current registers draw it; `None` if the current
    /// mode has no such layer. Transparent pixels are [`DEBUG_TRANSPARENT`].
    pub fn debug_layer(&self, bg: usize) -> Option<DebugImage> {
        self.bus.ppu.debug_layer(bg)
    }

    /// The whole map of a text or affine background, unscrolled.
    pub fn debug_bg_map(&self, bg: usize) -> Option<DebugImage> {
        self.bus.ppu.debug_bg_map(bg)
    }

    /// The OBJ layer alone (all priorities, or only `priority`); transparent pixels are
    /// [`DEBUG_TRANSPARENT`].
    pub fn debug_obj_layer(&self, priority: Option<u8>) -> DebugImage {
        self.bus.ppu.debug_obj_layer(priority)
    }

    /// The OBJ window region (white) made by OBJ-window objects.
    pub fn debug_obj_window(&self) -> DebugImage {
        self.bus.ppu.debug_obj_window()
    }

    /// The 128 decoded OAM entries.
    pub fn debug_oam(&self) -> Vec<ObjAttrs> {
        self.bus.ppu.debug_oam()
    }

    /// PA, PB, PC, PD of the 32 rotation/scaling groups (signed 8.8).
    pub fn debug_affine_groups(&self) -> Vec<[i32; 4]> {
        self.bus.ppu.debug_affine_groups()
    }

    /// All of VRAM as an atlas of 8x8 tiles (see `Ppu::debug_tiles`).
    pub fn debug_tiles(&self, palette_bank: usize, bpp8: bool) -> DebugImage {
        self.bus.ppu.debug_tiles(palette_bank, bpp8)
    }

    /// The 512 palette colours, 16 per row (BG rows 0-15, OBJ rows 16-31).
    pub fn debug_palette(&self) -> DebugImage {
        self.bus.ppu.debug_palette()
    }

    /// Every I/O register with the value a dump should show: what a CPU read returns for
    /// readable registers, the last written value for write-only ones.
    pub fn debug_io(&self) -> Vec<(IoReg, u32)> {
        io::IO_REGISTERS
            .iter()
            .map(|reg| (*reg, self.bus.debug_io_value(reg)))
            .collect()
    }

    pub fn set_keys(&mut self, keys: Keys) {
        self.keys = Keys(keys.0 & Keys::MASK);
        self.bus.set_keys(self.keys.0);
    }

    /// Append the interleaved stereo f32 samples (left, right, left, ...) produced since the
    /// last call, at the rate set by [`Gba::set_sample_rate`] (default 48000 Hz). At most one
    /// second is kept if the frontend never drains.
    pub fn drain_audio(&mut self, out: &mut Vec<f32>) {
        self.bus.drain_audio(out);
    }

    /// Output sample rate of [`Gba::drain_audio`] (clamped to 8000-192000 Hz). Does not affect
    /// emulation.
    pub fn set_sample_rate(&mut self, rate: u32) {
        self.bus.apu.set_sample_rate(rate);
    }

    /// Debugging aid: bit i set mutes PSG channel i+1 (bits 0-3) or FIFO A/B (bits 4/5).
    /// Does not affect emulation.
    pub fn set_muted_channels(&mut self, mask: u8) {
        self.bus.apu.set_muted_channels(mask);
    }

    /// The raw battery backup bytes, exactly the chip size (32768 SRAM, 65536/131072 Flash,
    /// 512/8192 EEPROM). `None` without a backup chip, or while an EEPROM's size is still unknown
    /// (no DMA to it yet and no save file loaded): then there is nothing to save.
    pub fn save_data(&self) -> Option<Vec<u8>> {
        self.bus.backup.save_data()
    }

    /// Load a save file. A wrong size is an error and leaves the backup unchanged (the frontend
    /// moves such a file to `.sav.bad`, phase G8). For an EEPROM whose size is not known yet, a
    /// 512- or 8192-byte file decides it.
    pub fn load_save_data(&mut self, data: &[u8]) -> Result<(), SaveError> {
        self.bus.backup.load_save(data)
    }

    /// True if the backup contents changed since the last call (the frontend flushes then).
    pub fn take_save_dirty(&mut self) -> bool {
        self.bus.backup.take_dirty()
    }

    // ---- Cartridge real-time clock (phase G10). The core never reads a clock: the chip shows
    // `base + offset + emulated seconds`. ----

    /// Host Unix time (seconds) at power-on, stamped by the frontend when the game starts.
    /// Without this call the base is [`DEFAULT_RTC_BASE`] (2000-01-01 00:00:00), so headless
    /// runs and input replays are deterministic.
    pub fn set_rtc_base(&mut self, unix_seconds: i64) {
        self.bus.gpio.rtc.set_base(unix_seconds);
    }

    /// Seconds between what the game set the clock to and the host time. It changes only when
    /// the game writes the clock; the frontend keeps it between sessions, so the clock runs on
    /// while the console is off, as a real cartridge's does.
    pub fn rtc_offset(&self) -> i64 {
        self.bus.gpio.rtc.offset()
    }

    /// Restore the offset kept from an earlier session (call with [`Gba::set_rtc_base`]).
    pub fn set_rtc_offset(&mut self, offset: i64) {
        self.bus.gpio.rtc.set_offset(offset);
    }

    /// Identifies the cartridge a state belongs to: a hash of header bytes 0xA0..0xC0 (title,
    /// game code, maker, unit, version, complement check) plus the ROM size. Hashing the whole
    /// ROM (up to 32 MiB) on every quick save would be slow; the header names the game and its
    /// revision.
    fn cartridge_id(&self) -> u64 {
        let rom = self.bus.cart.rom();
        let mut id = rom.get(HEADER_ID_RANGE).unwrap_or(&[]).to_vec();
        id.extend_from_slice(&(rom.len() as u64).to_le_bytes());
        state::checksum(&id)
    }

    /// Which BIOS runs: 0 = high-level emulation, 1 = a user image, followed by a hash of the
    /// image (0 for HLE). A state's CPU may be inside BIOS code, so it only makes sense with the
    /// same BIOS.
    fn bios_id(&self) -> (u8, u64) {
        if self.bus.hle_bios() {
            (BIOS_MODE_HLE, 0)
        } else {
            (BIOS_MODE_IMAGE, state::checksum(self.bus.bios_image()))
        }
    }

    /// Serialise the whole machine: CPU, memories, I/O, interrupts, timers, DMA, PPU (both frame
    /// buffers), APU, backup chip and GPIO/RTC. Not included: the ROM, the BIOS image, the audio
    /// output queue, warnings, the frontend's audio settings and the RTC's host-time base.
    /// Deterministic: the same machine always gives the same bytes (0.7-0.85 MB: RAM, VRAM,
    /// both 300 KB frame buffers and up to 128 KB of backup).
    pub fn save_state(&self) -> Vec<u8> {
        let mut payload = state::StateWriter::new();
        self.cpu.save_state(&mut payload);
        self.bus.save_state(&mut payload);
        let payload = payload.into_bytes();

        let (bios_mode, bios_hash) = self.bios_id();
        let mut out = state::StateWriter::new();
        out.bytes(&state::MAGIC);
        out.u32(STATE_VERSION);
        out.u8(bios_mode);
        out.u64(bios_hash);
        out.u64(self.cartridge_id());
        out.u32(payload.len() as u32);
        out.u64(state::checksum(&payload));
        out.bytes(&payload);
        out.into_bytes()
    }

    /// Restore a state made by [`Gba::save_state`] for the same cartridge and BIOS. Never panics
    /// on bad input. If it returns an error the machine is left exactly as it was before the call
    /// (a backup is restored), so a bad file cannot wreck a running game.
    pub fn load_state(&mut self, data: &[u8]) -> Result<(), StateError> {
        let mut r = state::StateReader::new(data);
        let mut magic = [0u8; 4];
        r.bytes(&mut magic)?;
        if magic != state::MAGIC {
            return Err(StateError::BadMagic);
        }
        let version = r.u32()?;
        if version != STATE_VERSION {
            return Err(StateError::UnsupportedVersion(version));
        }
        if (r.u8()?, r.u64()?) != self.bios_id() {
            return Err(StateError::WrongMachine("BIOS"));
        }
        if r.u64()? != self.cartridge_id() {
            return Err(StateError::WrongMachine("cartridge"));
        }
        let len = r.u32()? as usize;
        let expected = r.u64()?;
        if r.remaining() != len {
            return Err(StateError::Truncated);
        }
        let payload = &data[STATE_HEADER_LEN..];
        if state::checksum(payload) != expected {
            return Err(StateError::Checksum);
        }

        // A checksum-valid payload is still parsed field by field and can be rejected (wrong
        // sizes, impossible values). Keep a backup so that failure leaves the machine intact.
        let backup = self.save_state();
        let result = self.load_payload(payload);
        if result.is_err() {
            // Our own output always parses; ignoring the result cannot hide a failure that matters.
            let _ = self.load_payload(&backup[STATE_HEADER_LEN..]);
        }
        result
    }

    fn load_payload(&mut self, payload: &[u8]) -> Result<(), StateError> {
        let mut r = state::StateReader::new(payload);
        self.cpu.load_state(&mut r)?;
        self.bus.load_state(&mut r)?;
        if r.remaining() != 0 {
            return Err(StateError::Corrupt("trailing bytes"));
        }
        // Derived: the buttons the frontend last set are the keypad's held buttons.
        self.keys = Keys(self.bus.keys_held());
        Ok(())
    }

    /// One-time notes (bad header, unknown backup, unimplemented SWI, ...), drained on read.
    pub fn take_warnings(&mut self) -> Vec<String> {
        let mut out = std::mem::take(&mut self.warnings);
        out.extend(self.bus.take_warnings());
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// VCOUNT: the current LCD line (GBATEK "LCD I/O Display Status").
    const VCOUNT: u32 = 0x0400_0000 + io::VCOUNT.addr;

    /// `b<cond>` from instruction index `from` to index `to` (word offsets, PC = from + 2).
    fn branch(cond: u32, from: i32, to: i32) -> u32 {
        cond << 28 | 0x0A00_0000 | ((to - from - 2) as u32 & 0x00FF_FFFF)
    }

    /// `ldr rd, [pc, #..]` loading the word at index `lit`.
    fn ldr_literal(rd: u32, at: i32, lit: i32) -> u32 {
        0xE59F_0000 | rd << 12 | ((lit - at - 2) * 4) as u32
    }

    /// `add rd, pc, #..` giving the address of index `to`.
    fn adr(rd: u32, at: i32, to: i32) -> u32 {
        0xE28F_0000 | rd << 12 | ((to - at - 2) * 4) as u32
    }

    const NE: u32 = 0x1;
    const AL: u32 = 0xE;

    /// A program that exercises everything on the event horizon: three timers (one cascaded,
    /// one prescaled and re-prescaled while running), their IRQs through the BIOS handler into a
    /// user handler, live counter reads stored to EWRAM, and HALT every 16 iterations. Code
    /// starts at 0x08000000 (no header needed for the core).
    fn horizon_program() -> Vec<u8> {
        const LOOP: i32 = 18;
        const SKIP: i32 = 30;
        const HANDLER: i32 = 33;
        const LIT: i32 = 39;
        let words: Vec<u32> = vec![
            0xE3A0_4301,                 // 0  mov r4, #0x04000000
            0xE244_1004,                 // 1  sub r1, r4, #4          ; 0x03FFFFFC = [0x03007FFC]
            adr(0, 2, HANDLER),          // 2  adr r0, handler
            0xE581_0000,                 // 3  str r0, [r1]
            0xE284_2C02,                 // 4  add r2, r4, #0x200
            0xE3A0_0038,                 // 5  mov r0, #0x38           ; IE = timer 0, 1, 2
            0xE1C2_00B0,                 // 6  strh r0, [r2]
            0xE3A0_0001,                 // 7  mov r0, #1
            0xE1C2_00B8,                 // 8  strh r0, [r2, #8]       ; IME = 1
            ldr_literal(0, 9, LIT),      // 9  ldr r0, =0x00C4FFFD     ; timer 1: cascade, IRQ
            0xE584_0104,                 // 10 str r0, [r4, #0x104]
            ldr_literal(0, 11, LIT + 1), // 11 ldr r0, =0x00C1FFF0  ; timer 2: F/64, IRQ
            0xE584_0108,                 // 12 str r0, [r4, #0x108]
            ldr_literal(0, 13, LIT + 2), // 13 ldr r0, =0x00C0FF80  ; timer 0: F/1, IRQ
            0xE584_0100,                 // 14 str r0, [r4, #0x100]
            0xE3A0_6402,                 // 15 mov r6, #0x02000000
            0xE3A0_9000,                 // 16 mov r9, #0
            0xE284_5C01,                 // 17 add r5, r4, #0x100
            0xE1D5_00B0,                 // 18 loop: ldrh r0, [r5]     ; TM0CNT_L (live)
            0xE0C6_00B2,                 // 19 strh r0, [r6], #2
            0xE1D5_00B8,                 // 20 ldrh r0, [r5, #8]       ; TM2CNT_L (live)
            0xE0C6_00B2,                 // 21 strh r0, [r6], #2
            0xE289_9001,                 // 22 add r9, r9, #1
            0xE319_000F,                 // 23 tst r9, #15
            branch(NE, 24, SKIP),        // 24 bne skip
            0xE1D5_00BA,                 // 25 ldrh r0, [r5, #0xA]     ; TM2CNT_H
            0xE220_0003,                 // 26 eor r0, r0, #3          ; F/64 <-> F/256, running
            0xE1C5_00BA,                 // 27 strh r0, [r5, #0xA]
            0xE3A0_0000,                 // 28 mov r0, #0
            0xE5C4_0301,                 // 29 strb r0, [r4, #0x301]   ; HALTCNT: halt
            0xE359_00C8,                 // 30 skip: cmp r9, #200
            branch(NE, 31, LOOP),        // 31 bne loop
            branch(AL, 32, 32),          // 32 b .
            0xE280_2C02,                 // 33 handler: add r2, r0, #0x200 (r0 = 0x04000000)
            0xE1D2_10B2,                 // 34 ldrh r1, [r2, #2]       ; IF
            0xE1C2_10B2,                 // 35 strh r1, [r2, #2]       ; acknowledge all
            0xE18A_A001,                 // 36 orr r10, r10, r1
            0xE28B_B001,                 // 37 add r11, r11, #1
            0xE12F_FF1E,                 // 38 bx lr
            0x00C4_FFFD,                 // 39
            0x00C1_FFF0,                 // 40
            0x00C0_FF80,                 // 41
        ];
        let mut rom: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        rom.resize(0x400, 0);
        rom
    }

    fn run_horizon_program(reference: bool) -> (CpuSnapshot, Vec<u32>, u64, u32) {
        let cart = Cartridge::from_bytes(horizon_program()).unwrap();
        let mut gba = Gba::new(cart, GbaConfig::default());
        if reference {
            gba.bus.use_reference_timers();
        }
        let mut halted_steps = 0;
        for _ in 0..2_000_000 {
            if gba.cpu_snapshot().in_idle_loop() {
                break;
            }
            if gba.halted() {
                halted_steps += 1;
            }
            gba.step();
        }
        let ewram = (0..200).map(|i| gba.peek32(0x0200_0000 + i * 4)).collect();
        (gba.cpu_snapshot(), ewram, gba.cycles(), halted_steps)
    }

    #[test]
    fn event_horizon_matches_the_per_cycle_reference() {
        let (fast, fast_ram, fast_cycles, fast_halts) = run_horizon_program(false);
        let (slow, slow_ram, slow_cycles, slow_halts) = run_horizon_program(true);
        assert!(
            fast.in_idle_loop(),
            "program finished: {}",
            fast.trace_line()
        );
        assert_eq!(fast.regs[9], 200);
        assert!(fast.regs[11] > 10, "the handler ran: {}", fast.regs[11]);
        assert_eq!(fast.regs[10] & !0x38, 0, "only timer IRQs");
        assert_ne!(fast.regs[10] & 0x20, 0, "timer 2 fired");
        assert_ne!(fast.regs[10] & 0x10, 0, "cascaded timer 1 fired");
        assert!(
            fast_halts > 0 && slow_halts > fast_halts,
            "HALT skipped time"
        );
        assert_eq!(fast, slow);
        assert_eq!(fast_ram, slow_ram);
        assert_eq!(fast_cycles, slow_cycles);
    }

    fn machine(words: &[u32], cfg: GbaConfig) -> Gba {
        let mut rom: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        rom.resize(0x400, 0);
        Gba::new(Cartridge::from_bytes(rom).unwrap(), cfg)
    }

    fn run_to_idle(gba: &mut Gba) -> CpuSnapshot {
        for _ in 0..1_000_000 {
            if gba.cpu_snapshot().in_idle_loop() {
                return gba.cpu_snapshot();
            }
            gba.step();
        }
        panic!("no idle loop: {}", gba.cpu_snapshot().trace_line());
    }

    /// VBlankIntrWait (GBATEK): sets r0 = r1 = 1 and waits in HALT for a new VBlank flag, which
    /// the PPU raises at line 160 once DISPSTAT enables the VBlank IRQ.
    #[test]
    fn vblank_intr_wait_waits_for_a_vblank_interrupt() {
        const HANDLER: i32 = 11;
        let mut gba = machine(
            &[
                0xE3A0_4301,        // 0 mov r4, #0x04000000
                0xE244_1004,        // 1 sub r1, r4, #4
                adr(0, 2, HANDLER), // 2 adr r0, handler
                0xE581_0000,        // 3 str r0, [r1]
                0xE284_2C02,        // 4 add r2, r4, #0x200
                0xE3A0_0001,        // 5 mov r0, #1
                0xE1C2_00B0,        // 6 strh r0, [r2]        ; IE = VBlank
                0xE3A0_0008,        // 7 mov r0, #8
                0xE1C4_00B4,        // 8 strh r0, [r4, #4]    ; DISPSTAT: VBlank IRQ enable
                0xEF05_0000,        // 9 swi 0x050000 (VBlankIntrWait)
                branch(AL, 10, 10), // 10 b .
                0xE3A0_3301,        // 11 handler: mov r3, #0x04000000
                0xE283_2C02,        // 12 add r2, r3, #0x200
                0xE3A0_1001,        // 13 mov r1, #1
                0xE1C2_10B2,        // 14 strh r1, [r2, #2]   ; acknowledge VBlank
                0xE153_20B8,        // 15 ldrh r2, [r3, #-8]
                0xE182_2001,        // 16 orr r2, r2, r1
                0xE143_20B8,        // 17 strh r2, [r3, #-8]  ; BIOS flags |= VBlank
                0xE28B_B001,        // 18 add r11, r11, #1
                0xE12F_FF1E,        // 19 bx lr
            ],
            GbaConfig::default(),
        );
        // A few dozen instructions reach the HALT; a halted step then skips to the next PPU event
        // (two per line), so 100 steps stay well inside the first 160 lines.
        for _ in 0..100 {
            gba.step();
        }
        assert!(gba.peek8(VCOUNT) < 160);
        assert!(gba.halted(), "waiting for VBlank");
        assert!(!gba.cpu_snapshot().in_idle_loop());
        let s = run_to_idle(&mut gba);
        assert_eq!(gba.peek8(VCOUNT), 160, "woken at the start of VBlank");
        assert_eq!(s.regs[11], 1, "the handler ran once");
        assert_eq!((s.regs[0], s.regs[1]), (1, 1), "r0 = r1 = 1 (GBATEK)");
        assert_eq!(gba.peek32(0x0300_7FF8) & 1, 0, "flag consumed");
    }

    /// `Bios::Image`: a 16 KiB image runs for real, so a SWI goes through the image's own vector.
    /// A synthetic image (ours with a patched SWI vector) stands in for a user's BIOS dump.
    #[test]
    fn a_bios_image_runs_its_own_swi_vector() {
        let program = [0xEF0D_0000, branch(AL, 1, 1)]; // swi 0x0D0000 (GetBiosChecksum); b .
        let mut image = bios::hle_image();
        image[0x08..0x0C].copy_from_slice(&0xE3A0_0042u32.to_le_bytes()); // mov r0, #0x42
        image[0x0C..0x10].copy_from_slice(&0xE1B0_F00Eu32.to_le_bytes()); // movs pc, lr
        let mut gba = machine(
            &program,
            GbaConfig {
                bios: Bios::Image(image),
            },
        );
        assert_eq!(gba.peek32(0), 0xE129_F000, "boot latch read from the image");
        let s = run_to_idle(&mut gba);
        assert_eq!(s.regs[0], 0x42, "the image's vector ran");
        assert!(gba
            .take_warnings()
            .iter()
            .all(|w| !w.contains("BIOS image")));

        // A wrong-size image falls back to the built-in BIOS, with a warning.
        let mut gba = machine(
            &program,
            GbaConfig {
                bios: Bios::Image(vec![0; 100]),
            },
        );
        let s = run_to_idle(&mut gba);
        assert_eq!(s.regs[0], 0xBAAE_187F, "HLE GetBiosChecksum");
        assert!(gba.take_warnings().iter().any(|w| w.contains("BIOS image")));
    }

    #[test]
    fn key_bits_follow_the_keyinput_register_order() {
        assert_eq!(Keys::A, 1);
        assert_eq!(Keys::START, 8);
        assert_eq!(Keys::DOWN, 0x80);
        assert_eq!(Keys::L, 0x200);
        assert_eq!(Keys::MASK, 0x3FF);
    }

    #[test]
    fn machine_runs_a_blank_rom_and_reports_header_warnings() {
        let cart = Cartridge::from_bytes(vec![0; 0x200]).unwrap();
        let mut gba = Gba::new(cart, GbaConfig::default());
        // An all-zero ROM is `andeq r0, r0, r0` repeated: each costs its ROM fetch.
        assert!(gba.step() > 0);
        // The first frame ends at the start of VBlank (line 160), later ones a frame apart.
        gba.run_frame();
        let vblank = 160 * CYCLES_PER_LINE;
        assert!(gba.cycles() >= vblank && gba.cycles() < vblank + 20);
        let first = gba.cycles();
        gba.run_frame();
        assert!(gba.cycles().abs_diff(first + CYCLES_PER_FRAME) < 20);
        assert_eq!(gba.frames(), 2);
        gba.set_keys(Keys(0xFFFF));
        assert!(gba.keys.pressed(Keys::L));
        assert_eq!(gba.framebuffer().len(), SCREEN_WIDTH * SCREEN_HEIGHT);
        let w = gba.take_warnings();
        assert!(w.iter().any(|m| m.contains("logo")));
        assert!(w.iter().any(|m| m.contains("backup")));
        assert!(gba.take_warnings().is_empty());
    }
}
