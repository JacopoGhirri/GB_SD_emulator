//! Game Boy Advance emulator core. std only: no I/O, no threads, no globals, no `unsafe`.
//!
//! Phase G0 provides the cartridge (header, backup detection) and the public API of CLAUDE.md
//! section 4.1 as placeholders. Nothing is emulated yet: every `STAND-IN(phase N)` is replaced by
//! the phase named in its tag.

pub mod cartridge;

pub use cartridge::{BackupType, Cartridge, CartridgeError, Header};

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

/// Why a save state could not be loaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StateError {
    /// STAND-IN(phase 11): save states do not exist yet.
    Unsupported,
}

/// The machine.
pub struct Gba {
    cart: Cartridge,
    keys: Keys,
    /// STAND-IN(phase 6): the PPU fills a real framebuffer.
    framebuffer: Vec<u32>,
    warnings: Vec<String>,
}

impl Gba {
    pub fn new(cart: Cartridge, _cfg: GbaConfig) -> Gba {
        let mut warnings = cart.header().warnings();
        if cart.backup_type() == BackupType::None {
            warnings.push("no backup ID string found in the ROM: saving is disabled".into());
        }
        Gba {
            cart,
            keys: Keys::default(),
            framebuffer: vec![0; SCREEN_WIDTH * SCREEN_HEIGHT],
            warnings,
        }
    }

    pub fn cartridge(&self) -> &Cartridge {
        &self.cart
    }

    /// STAND-IN(phase 2): executes nothing and returns 0 cycles.
    pub fn step(&mut self) -> u32 {
        0
    }

    /// STAND-IN(phase 6): runs nothing.
    pub fn run_frame(&mut self) {}

    /// 240x160 pixels, 0x00RRGGBB. STAND-IN(phase 6): all zero.
    pub fn framebuffer(&self) -> &[u32] {
        &self.framebuffer
    }

    pub fn set_keys(&mut self, keys: Keys) {
        self.keys = Keys(keys.0 & Keys::MASK);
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
    fn placeholder_machine_does_not_panic_and_reports_header_warnings() {
        let cart = Cartridge::from_bytes(vec![0; 0x200]).unwrap();
        let mut gba = Gba::new(cart, GbaConfig::default());
        gba.step();
        gba.run_frame();
        gba.set_keys(Keys(0xFFFF));
        assert!(gba.keys.pressed(Keys::L));
        assert_eq!(gba.framebuffer().len(), SCREEN_WIDTH * SCREEN_HEIGHT);
        let w = gba.take_warnings();
        assert!(w.iter().any(|m| m.contains("logo")));
        assert!(w.iter().any(|m| m.contains("backup")));
        assert!(gba.take_warnings().is_empty());
    }
}
