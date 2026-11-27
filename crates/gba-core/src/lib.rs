//! Game Boy Advance emulator core. std only: no I/O, no threads, no globals, no `unsafe`.
//!
//! Public API of CLAUDE.md section 4.1. Phase G2 runs the ARM7TDMI CPU on a cycle-accounted bus;
//! every `STAND-IN(phase N)` is replaced by the phase named in its tag.

mod bios;
pub mod bus;
pub mod cartridge;
pub mod cpu;
pub mod state;

pub use bus::{CYCLES_PER_FRAME, CYCLES_PER_LINE};
pub use cartridge::{BackupType, Cartridge, CartridgeError, Header};
pub use state::StateError;

use bus::Bus;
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
/// Input"). Here a set bit means *pressed*; the register itself is active-low, which the keypad
/// module will invert in phase G3.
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

/// The machine.
pub struct Gba {
    cpu: Cpu,
    bus: Bus,
    keys: Keys,
    /// STAND-IN(phase 6): the PPU fills a real framebuffer.
    framebuffer: Vec<u32>,
    warnings: Vec<String>,
}

impl Gba {
    pub fn new(cart: Cartridge, cfg: GbaConfig) -> Gba {
        let mut warnings = cart.header().warnings();
        if cart.backup_type() == BackupType::None {
            warnings.push("no backup ID string found in the ROM: saving is disabled".into());
        }
        if let Bios::Image(_) = cfg.bios {
            // STAND-IN(phase 4): running a real BIOS image arrives with the BIOS phase.
            warnings.push("BIOS images are not supported yet: using the built-in BIOS".into());
        }
        let mut bus = Bus::new(cart, bios::hle_image());
        let mut cpu = Cpu::new();
        bios::post_boot_state(&mut cpu);
        cpu.jump(&mut bus, bios::ROM_ENTRY);
        Gba {
            cpu,
            bus,
            keys: Keys::default(),
            framebuffer: vec![0; SCREEN_WIDTH * SCREEN_HEIGHT],
            warnings,
        }
    }

    pub fn cartridge(&self) -> &Cartridge {
        &self.bus.cart
    }

    /// Execute one instruction; returns the cycles it took.
    pub fn step(&mut self) -> u32 {
        let before = self.bus.cycles();
        self.cpu.step(&mut self.bus);
        (self.bus.cycles() - before) as u32
    }

    /// Run until the next frame boundary. STAND-IN(phase 6): the boundary is every 280,896
    /// cycles since power-on; the PPU will make it the start of VBlank.
    pub fn run_frame(&mut self) {
        let frame = self.bus.cycles() / CYCLES_PER_FRAME;
        while self.bus.cycles() / CYCLES_PER_FRAME == frame {
            self.step();
        }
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

    /// 240x160 pixels, 0x00RRGGBB. STAND-IN(phase 6): all zero.
    pub fn framebuffer(&self) -> &[u32] {
        &self.framebuffer
    }

    pub fn set_keys(&mut self, keys: Keys) {
        self.keys = Keys(keys.0 & Keys::MASK);
        self.bus.set_keys(self.keys.0);
    }

    /// Append interleaved stereo samples. STAND-IN(phase 9): there is no audio yet.
    pub fn drain_audio(&mut self, _out: &mut Vec<f32>) {}

    /// Raw battery backup bytes. STAND-IN(phase 5): no backup memory yet.
    pub fn save_data(&self) -> Option<Vec<u8>> {
        None
    }

    /// STAND-IN(phase 5): ignores the data.
    pub fn load_save_data(&mut self, _data: &[u8]) {}

    /// True if the backup changed since the last call. STAND-IN(phase 5).
    pub fn take_save_dirty(&mut self) -> bool {
        false
    }

    /// STAND-IN(phase 11): empty snapshot.
    pub fn save_state(&self) -> Vec<u8> {
        Vec::new()
    }

    /// STAND-IN(phase 11): always refuses.
    pub fn load_state(&mut self, _data: &[u8]) -> Result<(), StateError> {
        Err(StateError::Unsupported)
    }

    /// One-time notes (bad header, unknown backup, unimplemented SWI, ...), drained on read.
    pub fn take_warnings(&mut self) -> Vec<String> {
        std::mem::take(&mut self.warnings)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        gba.run_frame();
        assert!(gba.cycles() % CYCLES_PER_FRAME < 20);
        gba.set_keys(Keys(0xFFFF));
        assert!(gba.keys.pressed(Keys::L));
        assert_eq!(gba.framebuffer().len(), SCREEN_WIDTH * SCREEN_HEIGHT);
        let w = gba.take_warnings();
        assert!(w.iter().any(|m| m.contains("logo")));
        assert!(w.iter().any(|m| m.contains("backup")));
        assert!(gba.take_warnings().is_empty());
    }
}
