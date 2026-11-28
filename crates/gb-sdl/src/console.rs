//! The frontend's view of "a console": everything `game.rs`, `audio.rs`, `save.rs` and `files.rs`
//! need from an emulator core, behind one small trait, so the game loop does not care which
//! machine runs. Two implementations: Game Boy / Game Boy Color (`GbConsole`, phase G1) and Game
//! Boy Advance (`GbaConsole`, phase G8). One dynamic call per frame is far below the cost of
//! emulating the frame, so a trait object is fine.

use std::path::Path;

use gb_core::{Buttons, Cartridge, GameBoy};
use gba_core::{BackupType, Bios, Gba, GbaConfig, Keys};

/// Picture size of the game list (and of the Game Boy): the list is drawn as a 160x144 picture.
pub const MENU_SIZE: (usize, usize) = (160, 144);

/// File extensions the game list shows (lower case).
pub const GAME_EXTENSIONS: &[&str] = &["gb", "gbc", "gba"];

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

    /// The GBA's ten buttons. Its KEYINPUT order (A, B, Select, Start, Right, Left, Up, Down,
    /// R, L) differs from the Game Boy order used by `Pad`, so each bit is moved by name.
    pub fn to_gba(self) -> Keys {
        const MAP: [(u16, u16); 10] = [
            (Pad::RIGHT, Keys::RIGHT),
            (Pad::LEFT, Keys::LEFT),
            (Pad::UP, Keys::UP),
            (Pad::DOWN, Keys::DOWN),
            (Pad::A, Keys::A),
            (Pad::B, Keys::B),
            (Pad::SELECT, Keys::SELECT),
            (Pad::START, Keys::START),
            (Pad::R, Keys::R),
            (Pad::L, Keys::L),
        ];
        Keys(
            MAP.iter()
                .filter(|(pad, _)| self.0 & pad != 0)
                .fold(0, |keys, (_, key)| keys | key),
        )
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
    /// Names of the mutable sound channels, in mute-mask bit order.
    fn sound_channel_names(&self) -> &'static [&'static str] {
        &["channel 1", "channel 2", "channel 3", "channel 4"]
    }
    fn drain_audio(&mut self, out: &mut Vec<f32>);
    /// Battery backup bytes; `None` if the cartridge has no battery.
    fn save_data(&self) -> Option<Vec<u8>>;
    fn load_save_data(&mut self, data: &[u8]) -> Result<(), String>;
    /// Whether the cartridge has battery-backed memory, even if `save_data` has nothing to give
    /// yet (a GBA EEPROM's size is unknown until the game first talks to it).
    fn has_battery(&self) -> bool {
        self.save_data().is_some()
    }
    /// Whether a save file of `len` bytes belongs to this cartridge; the error says what was
    /// expected. A file that fails this is moved aside to `.sav.bad`, never loaded.
    fn check_save_size(&self, len: usize) -> Result<(), String>;
    /// False when the battery memory certainly did not change since the last call (saves
    /// comparing the whole save every flush). The default is "maybe changed".
    fn take_save_dirty(&mut self) -> bool {
        true
    }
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
    /// GBA cartridge clock (phase G10): start it at host Unix time `now`, moved by the `offset`
    /// the game set in an earlier session (kept in the `.rtc` sidecar). Not called while
    /// recording, so recordings run on the core's fixed default time.
    fn start_clock(&mut self, _now: u64, _offset: i64) {}
    /// The offset to keep in the sidecar; `None` for consoles without such a clock (the Game
    /// Boy's MBC3 clock lives in its save footer instead).
    fn clock_offset(&self) -> Option<i64> {
        None
    }
    fn save_state(&self) -> Result<Vec<u8>, String>;
    /// A failed load leaves the machine unchanged.
    fn load_state(&mut self, bytes: &[u8]) -> Result<(), String>;
    /// Whether the DMG colour scheme recolours this picture (not for Game Boy Color games).
    fn dmg_palette_applies(&self) -> bool;
    fn title(&self) -> String;
    /// The buttons as an input-script field (`A+START`, `-`), in this console's script format.
    fn script_buttons(&self, pad: Pad) -> String;
    /// One-time notes from the core (unimplemented BIOS call, unknown save type, ...), drained.
    fn take_warnings(&mut self) -> Vec<String> {
        Vec::new()
    }
}

/// Picks the core from the file extension and builds the machine. An unknown extension is tried
/// as a Game Boy ROM, as before this abstraction existed. `gba_bios` is the user's BIOS image
/// (config key `bios`); without one the GBA core uses its built-in high-level BIOS.
pub fn open_console(
    path: &Path,
    rom: Vec<u8>,
    gba_bios: Option<&[u8]>,
) -> Result<Box<dyn Console>, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("gba") => {
            let cart = gba_core::Cartridge::from_bytes(rom)
                .map_err(|e| format!("cannot load {}: {e}", path.display()))?;
            let bios = gba_bios.map_or(Bios::Hle, |image| Bios::Image(image.to_vec()));
            Ok(Box::new(GbaConsole::new(cart, bios)))
        }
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
    fn check_save_size(&self, len: usize) -> Result<(), String> {
        // The RTC footer may be 44 or 48 bytes, so accept a small range above RAM size.
        let expected = self.gb.save_ram().len();
        let plausible = len >= expected.saturating_sub(48) && len <= expected + 48;
        if plausible {
            Ok(())
        } else {
            Err(format!("expected about {expected}"))
        }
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
    fn save_state(&self) -> Result<Vec<u8>, String> {
        Ok(self.gb.save_state())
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
    fn script_buttons(&self, pad: Pad) -> String {
        gb_core::input_script::format_buttons(pad.gb_mask())
    }
}

/// Game Boy Advance: the four PSG channels plus the two Direct Sound FIFOs.
pub struct GbaConsole {
    gba: Gba,
}

impl GbaConsole {
    pub fn new(cart: gba_core::Cartridge, bios: Bios) -> GbaConsole {
        GbaConsole {
            gba: Gba::new(cart, GbaConfig { bios }),
        }
    }
}

impl Console for GbaConsole {
    fn size(&self) -> (usize, usize) {
        (gba_core::SCREEN_WIDTH, gba_core::SCREEN_HEIGHT)
    }
    fn run_frame(&mut self) {
        self.gba.run_frame();
    }
    fn framebuffer(&self) -> &[u32] {
        self.gba.framebuffer()
    }
    fn set_pad(&mut self, pad: Pad) {
        self.gba.set_keys(pad.to_gba());
    }
    fn produces_audio(&self) -> bool {
        true
    }
    fn set_sample_rate(&mut self, hz: u32) {
        self.gba.set_sample_rate(hz);
    }
    fn set_muted_channels(&mut self, mask: u8) {
        self.gba.set_muted_channels(mask);
    }
    fn sound_channel_names(&self) -> &'static [&'static str] {
        &[
            "channel 1",
            "channel 2",
            "channel 3",
            "channel 4",
            "FIFO A",
            "FIFO B",
        ]
    }
    fn drain_audio(&mut self, out: &mut Vec<f32>) {
        self.gba.drain_audio(out);
    }
    fn save_data(&self) -> Option<Vec<u8>> {
        self.gba.save_data()
    }
    fn load_save_data(&mut self, data: &[u8]) -> Result<(), String> {
        self.gba.load_save_data(data).map_err(|e| e.to_string())
    }
    fn has_battery(&self) -> bool {
        self.gba.cartridge().backup_type() != BackupType::None
    }
    fn check_save_size(&self, len: usize) -> Result<(), String> {
        // Saves are raw chip images with no footer, so the size must match exactly
        // (GBATEK "GBA Cart Backup IDs" lists the chip sizes).
        let expected: &[usize] = match (self.gba.cartridge().backup_type(), self.save_data()) {
            (BackupType::None, _) => &[],
            (_, Some(data)) => return exact_size(len, data.len()),
            // EEPROM of unknown size: the file decides between the two chips.
            (BackupType::Eeprom, None) => &[512, 8192],
            (BackupType::Sram, None) => &[32 * 1024],
            (BackupType::Flash64, None) => &[64 * 1024],
            (BackupType::Flash128, None) => &[128 * 1024],
        };
        if expected.contains(&len) {
            Ok(())
        } else {
            let sizes: Vec<String> = expected.iter().map(usize::to_string).collect();
            Err(format!("expected {}", sizes.join(" or ")))
        }
    }
    fn take_save_dirty(&mut self) -> bool {
        self.gba.take_save_dirty()
    }
    fn start_clock(&mut self, now: u64, offset: i64) {
        self.gba
            .set_rtc_base(i64::try_from(now).unwrap_or(i64::MAX));
        self.gba.set_rtc_offset(offset);
    }
    fn clock_offset(&self) -> Option<i64> {
        // Every GBA cartridge has the GPIO port (no per-game detection); a game that never
        // touches the clock keeps offset 0 and never gets a sidecar file.
        Some(self.gba.rtc_offset())
    }
    fn save_state(&self) -> Result<Vec<u8>, String> {
        Ok(self.gba.save_state())
    }
    fn load_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.gba.load_state(bytes).map_err(|e| e.to_string())
    }
    fn dmg_palette_applies(&self) -> bool {
        false
    }
    fn title(&self) -> String {
        self.gba.cartridge().header().title.clone()
    }
    fn script_buttons(&self, pad: Pad) -> String {
        gba_core::input_script::format_buttons(pad.to_gba().0)
    }
    fn take_warnings(&mut self) -> Vec<String> {
        self.gba.take_warnings()
    }
}

fn exact_size(len: usize, expected: usize) -> Result<(), String> {
    if len == expected {
        Ok(())
    } else {
        Err(format!("expected {expected}"))
    }
}

/// TEST-ONLY: tiny GBA ROMs for the frontend's unit tests.
#[cfg(test)]
/// A GBA ROM that spins forever: `b .` at the entry point, a valid header, and optionally a
/// backup ID string (word aligned, as games store it).
pub(crate) fn spin_rom(backup_id: Option<&[u8]>) -> Vec<u8> {
    let mut rom = vec![0u8; 0x400];
    rom[0..4].copy_from_slice(&0xEAFF_FFFEu32.to_le_bytes()); // ARM `b .`
    rom[0xA0..0xA4].copy_from_slice(b"SPIN");
    rom[0xB2] = 0x96; // fixed value GBATEK requires
    let sum = rom[0xA0..0xBD]
        .iter()
        .fold(0u8, |acc, b| acc.wrapping_sub(*b));
    rom[0xBD] = sum.wrapping_sub(0x19);
    if let Some(id) = backup_id {
        rom[0x200..0x200 + id.len()].copy_from_slice(id);
    }
    rom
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
    fn game_boy_files_go_to_the_game_boy_core() {
        // Too short to be a ROM: the error comes from the Game Boy loader, not from dispatch.
        let err = open_console(Path::new("x.gb"), vec![0; 16], None)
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
        let mut c = open_console(Path::new("x.gb"), rom, None).expect("minimal ROM loads");
        assert_eq!(c.size(), (160, 144));
        assert_eq!(c.title(), "HEY");
        assert!(c.produces_audio());
        assert_eq!(c.script_buttons(Pad(Pad::A | Pad::L)), "A");
        assert!(c.dmg_palette_applies());
        assert!(c.save_data().is_none(), "no battery");
        c.set_pad(Pad(Pad::A | Pad::L));
        c.run_frame();
        assert_eq!(c.framebuffer().len(), 160 * 144);
        let state = c.save_state().expect("Game Boy states work");
        assert!(c.load_state(&state).is_ok());
        assert!(c.load_state(b"junk").is_err());
    }

    #[test]
    fn pad_bits_land_on_the_named_gba_keys() {
        let pairs = [
            (Pad::RIGHT, Keys::RIGHT),
            (Pad::LEFT, Keys::LEFT),
            (Pad::UP, Keys::UP),
            (Pad::DOWN, Keys::DOWN),
            (Pad::A, Keys::A),
            (Pad::B, Keys::B),
            (Pad::SELECT, Keys::SELECT),
            (Pad::START, Keys::START),
            (Pad::R, Keys::R),
            (Pad::L, Keys::L),
        ];
        for (pad, key) in pairs {
            assert_eq!(Pad(pad).to_gba(), Keys(key));
        }
        assert_eq!(Pad(0x03FF).to_gba(), Keys(Keys::MASK));
        assert_eq!(Pad(0).to_gba(), Keys(0));
    }

    #[test]
    fn gba_files_go_to_the_gba_core() {
        for name in ["x.gba", "X.GBA"] {
            let mut c = open_console(Path::new(name), spin_rom(None), None).expect("loads");
            assert_eq!(c.size(), (240, 160));
            assert_eq!(c.title(), "SPIN");
            assert!(c.produces_audio(), "audio-paced since phase G9");
            assert_eq!(c.sound_channel_names()[4..], ["FIFO A", "FIFO B"]);
            assert!(!c.dmg_palette_applies());
            assert!(!c.has_battery() && c.save_data().is_none());
            c.set_pad(Pad(Pad::A | Pad::L));
            c.run_frame();
            assert_eq!(c.framebuffer().len(), 240 * 160);
            assert_eq!(c.script_buttons(Pad(Pad::A | Pad::L)), "A+L");
            // Save states (phase G11): a round trip, junk refused, the machine kept.
            let state = c.save_state().expect("GBA states save");
            c.run_frame();
            assert!(c.load_state(&state).is_ok());
            assert!(c.save_state().unwrap() == state, "loaded exactly");
            let err = c.load_state(b"x").unwrap_err();
            assert!(err.contains("truncated"), "{err}");
            assert!(
                c.save_state().unwrap() == state,
                "failed load changed nothing"
            );
        }
        let err = open_console(Path::new("x.gba"), vec![0; 16], None)
            .err()
            .expect("a 16-byte file is not a GBA ROM");
        assert!(err.starts_with("cannot load x.gba"), "{err}");
    }

    #[test]
    fn gba_save_sizes_must_match_the_chip_exactly() {
        let c = open_console(Path::new("f.gba"), spin_rom(Some(b"FLASH1M_V103")), None).unwrap();
        assert!(c.has_battery());
        assert!(c.check_save_size(128 * 1024).is_ok());
        for bad in [0, 64 * 1024, 128 * 1024 + 16, 128 * 1024 - 1] {
            assert!(c.check_save_size(bad).is_err(), "{bad}");
        }
        let c = open_console(Path::new("s.gba"), spin_rom(Some(b"SRAM_V113")), None).unwrap();
        assert!(c.check_save_size(32 * 1024).is_ok());
        assert!(
            c.check_save_size(32 * 1024 + 48).is_err(),
            "no RTC footer slack"
        );
    }

    #[test]
    fn a_gba_eeprom_has_a_battery_before_its_size_is_known() {
        let mut c = open_console(Path::new("e.gba"), spin_rom(Some(b"EEPROM_V124")), None).unwrap();
        assert!(c.has_battery(), "saving must not be switched off");
        assert!(
            c.save_data().is_none(),
            "size unknown until the game uses it"
        );
        assert!(c.check_save_size(512).is_ok() && c.check_save_size(8192).is_ok());
        let err = c.check_save_size(1024).unwrap_err();
        assert!(err.contains("512 or 8192"), "{err}");
        c.load_save_data(&[0x5A; 8192]).unwrap();
        assert_eq!(
            c.save_data().map(|d| d.len()),
            Some(8192),
            "the file fixed the size"
        );
        assert!(c.check_save_size(512).is_err());
    }

    #[test]
    fn a_gba_bios_image_is_passed_to_the_core() {
        // A wrong-size image makes the core fall back to its own BIOS with a warning, which
        // proves the image reached it.
        let mut c = open_console(Path::new("x.gba"), spin_rom(None), Some(&[0u8; 16])).unwrap();
        let warnings = c.take_warnings();
        assert!(warnings.iter().any(|w| w.contains("BIOS")), "{warnings:?}");
    }
}
