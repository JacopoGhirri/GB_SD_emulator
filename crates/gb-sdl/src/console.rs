//! The frontend's view of "a console": everything `game.rs`, `audio.rs`, `save.rs` and `files.rs`
//! need from an emulator core, behind one small trait, so the game loop does not care which
//! machine runs. Phase G1 has one implementation (Game Boy / Game Boy Color); the Game Boy
//! Advance adapter arrives in phase G8. One dynamic call per frame is far below the cost of
//! emulating the frame, so a trait object is fine.

use std::path::Path;

use gb_core::{Buttons, Cartridge, GameBoy};

/// Picture size of the game list (and of the Game Boy): the list is drawn as a 160x144 picture.
pub const MENU_SIZE: (usize, usize) = (160, 144);

/// File extensions the game list shows (lower case). `.gba` is added in phase G8.
pub const GAME_EXTENSIONS: &[&str] = &["gb", "gbc"];

/// The ten GBA buttons (the Game Boy has the first eight). The low eight bits use the same layout
/// as `gb_core::Buttons`, so the Game Boy adapter is a mask.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Pad(pub u16);

impl Pad {
    pub const RIGHT: u16 = 1 << 0;
    pub const LEFT: u16 = 1 << 1;
    pub const UP: u16 = 1 << 2;
    pub const DOWN: u16 = 1 << 3;
    pub const A: u16 = 1 << 4;
    pub const B: u16 = 1 << 5;
    pub const SELECT: u16 = 1 << 6;
    pub const START: u16 = 1 << 7;
    pub const R: u16 = 1 << 8;
    pub const L: u16 = 1 << 9;

    /// The Game Boy's eight buttons; L and R do not exist there and are dropped.
    pub fn to_gb(self) -> Buttons {
        Buttons((self.0 & 0xFF) as u8)
    }

    /// The bits a Game Boy input recording stores (see `gb_core::input_script`).
    pub fn gb_mask(self) -> u8 {
        self.to_gb().0
    }
}

pub trait Console {
    /// Picture size in pixels, `(width, height)`.
    fn size(&self) -> (usize, usize);
    fn run_frame(&mut self);
    /// `size().0 * size().1` pixels, `0x00RRGGBB`.
    fn framebuffer(&self) -> &[u32];
    fn set_pad(&mut self, pad: Pad);
    /// False means the console makes no sound and the frame must be paced by a timer.
    fn produces_audio(&self) -> bool;
    fn set_sample_rate(&mut self, hz: u32);
    /// Mute mask for the sound channels (a debugging aid; no-op where not supported).
    fn set_muted_channels(&mut self, _mask: u8) {}
    fn drain_audio(&mut self, out: &mut Vec<f32>);
    /// Battery backup bytes; `None` if the cartridge has no battery.
    fn save_data(&self) -> Option<Vec<u8>>;
    fn load_save_data(&mut self, data: &[u8]) -> Result<(), String>;
    /// Real-time clock on the cartridge (Game Boy MBC3). The core never reads a clock; the
    /// frontend stamps the save and advances the clock on load.
    fn has_rtc(&self) -> bool {
        false
    }
    /// Advance the clock by the real time since the save was written. Returns the seconds added.
    fn rtc_catch_up(&mut self, _now: u64) -> Option<u64> {
        None
    }
    /// Stamp the save data with the current time (before `save_data` is read).
    fn rtc_stamp(&mut self, _now: u64) {}
    fn save_state(&self) -> Vec<u8>;
    /// A failed load leaves the machine unchanged.
    fn load_state(&mut self, bytes: &[u8]) -> Result<(), String>;
    /// Whether the DMG colour scheme recolours this picture (not for Game Boy Color games).
    fn dmg_palette_applies(&self) -> bool;
    fn title(&self) -> String;
    /// Whether `--record` input scripts exist for this console (Game Boy only for now).
    fn supports_recording(&self) -> bool;
}

/// Picks the core from the file extension and builds the machine. An unknown extension is tried
/// as a Game Boy ROM, as before this abstraction existed.
pub fn open_console(path: &Path, rom: Vec<u8>) -> Result<Box<dyn Console>, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("gba") => Err(format!(
            "cannot load {}: Game Boy Advance games are not supported yet",
            path.display()
        )),
        _ => {
            let cart = Cartridge::from_bytes(rom)
                .map_err(|e| format!("cannot load {}: {e}", path.display()))?;
            Ok(Box::new(GbConsole::new(cart)))
        }
    }
}

/// Game Boy / Game Boy Color.
pub struct GbConsole {
    gb: GameBoy,
}

impl GbConsole {
    pub fn new(cart: Cartridge) -> GbConsole {
        let model = GameBoy::default_model_for(&cart);
        GbConsole {
            gb: GameBoy::new(cart, model),
        }
    }
}

impl Console for GbConsole {
    fn size(&self) -> (usize, usize) {
        (gb_core::SCREEN_WIDTH, gb_core::SCREEN_HEIGHT)
    }
    fn run_frame(&mut self) {
        self.gb.run_frame();
    }
    fn framebuffer(&self) -> &[u32] {
        self.gb.framebuffer()
    }
    fn set_pad(&mut self, pad: Pad) {
        self.gb.set_buttons(pad.to_gb());
    }
    fn produces_audio(&self) -> bool {
        true
    }
    fn set_sample_rate(&mut self, hz: u32) {
        self.gb.set_sample_rate(hz);
    }
    fn set_muted_channels(&mut self, mask: u8) {
        self.gb.set_muted_channels(mask);
    }
    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        self.gb.drain_audio(out);
    }
    fn save_data(&self) -> Option<Vec<u8>> {
        // `save_ram()` is empty exactly when the cartridge has no battery.
        let ram = self.gb.save_ram();
        (!ram.is_empty()).then_some(ram)
    }
    fn load_save_data(&mut self, data: &[u8]) -> Result<(), String> {
        self.gb.load_save_ram(data);
        Ok(())
    }
    fn has_rtc(&self) -> bool {
        self.gb.cartridge().has_rtc()
    }
    fn rtc_catch_up(&mut self, now: u64) -> Option<u64> {
        if !self.gb.cartridge().has_rtc() {
            return None;
        }
        let saved = self.gb.cartridge().save_timestamp().unwrap_or(0);
        let secs = crate::save::elapsed_since(saved, now);
        self.gb.cartridge_mut().advance_rtc_seconds(secs);
        Some(secs)
    }
    fn rtc_stamp(&mut self, now: u64) {
        if self.gb.cartridge().has_rtc() {
            self.gb.cartridge_mut().set_save_timestamp(now);
        }
    }
    fn save_state(&self) -> Vec<u8> {
        self.gb.save_state()
    }
    fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.gb.load_state(bytes).map_err(|e| e.to_string())
    }
    fn dmg_palette_applies(&self) -> bool {
        !self.gb.cgb_mode()
    }
    fn title(&self) -> String {
        self.gb.cartridge().header().title.clone()
    }
    fn supports_recording(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB_BITS: [(u16, u8); 8] = [
        (Pad::RIGHT, Buttons::RIGHT),
        (Pad::LEFT, Buttons::LEFT),
        (Pad::UP, Buttons::UP),
        (Pad::DOWN, Buttons::DOWN),
        (Pad::A, Buttons::A),
        (Pad::B, Buttons::B),
        (Pad::SELECT, Buttons::SELECT),
        (Pad::START, Buttons::START),
    ];

    #[test]
    fn the_eight_game_boy_buttons_round_trip_through_the_adapter() {
        for (pad, gb) in GB_BITS {
            assert_eq!(Pad(pad).to_gb(), Buttons(gb));
            assert_eq!(Pad(pad).gb_mask(), gb);
        }
        let all: u16 = GB_BITS.iter().map(|b| b.0).fold(0, |a, b| a | b);
        let all_gb: u8 = GB_BITS.iter().map(|b| b.1).fold(0, |a, b| a | b);
        assert_eq!(Pad(all).to_gb(), Buttons(all_gb));
    }

    #[test]
    fn l_and_r_are_ignored_by_the_game_boy() {
        assert_eq!(Pad(Pad::L).to_gb(), Buttons(0));
        assert_eq!(Pad(Pad::R).to_gb(), Buttons(0));
        assert_eq!(
            Pad(Pad::L | Pad::R | Pad::A).to_gb(),
            Buttons(Buttons::A),
            "other buttons survive"
        );
        assert_eq!(Pad(Pad::L | Pad::R).gb_mask(), 0);
    }

    #[test]
    fn all_ten_buttons_are_distinct_bits() {
        let bits = [
            Pad::RIGHT,
            Pad::LEFT,
            Pad::UP,
            Pad::DOWN,
            Pad::A,
            Pad::B,
            Pad::SELECT,
            Pad::START,
            Pad::R,
            Pad::L,
        ];
        let all = bits.iter().fold(0u16, |a, b| a | b);
        assert_eq!(all.count_ones(), 10);
    }

    #[test]
    fn gba_files_get_a_clear_not_supported_error_until_phase_g8() {
        for name in ["game.gba", "GAME.GBA"] {
            let err = open_console(Path::new(name), vec![0; 16])
                .err()
                .expect("a .gba file must not load yet");
            assert!(err.contains("not supported yet"), "{err}");
            assert!(err.contains(name), "{err}");
        }
    }

    #[test]
    fn game_boy_files_go_to_the_game_boy_core() {
        // Too short to be a ROM: the error comes from the Game Boy loader, not from dispatch.
        let err = open_console(Path::new("x.gb"), vec![0; 16])
            .err()
            .expect("a 16-byte file is not a ROM");
        assert!(err.starts_with("cannot load x.gb"), "{err}");
        assert!(!err.contains("not supported yet"), "{err}");
    }

    #[test]
    fn a_minimal_rom_runs_a_frame_through_the_trait() {
        let mut rom = vec![0u8; 0x8000];
        rom[0x100] = 0x18; // JR -2: spin forever
        rom[0x101] = 0xFE;
        rom[0x134..0x137].copy_from_slice(b"HEY");
        let mut c = open_console(Path::new("x.gb"), rom).expect("minimal ROM loads");
        assert_eq!(c.size(), (160, 144));
        assert_eq!(c.title(), "HEY");
        assert!(c.produces_audio() && c.supports_recording());
        assert!(c.dmg_palette_applies());
        assert!(c.save_data().is_none(), "no battery");
        c.set_pad(Pad(Pad::A | Pad::L));
        c.run_frame();
        assert_eq!(c.framebuffer().len(), 160 * 144);
        let state = c.save_state();
        assert!(c.load_state(&state).is_ok());
        assert!(c.load_state(b"junk").is_err());
    }
}
