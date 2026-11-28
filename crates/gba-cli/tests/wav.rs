//! `--wav` must write a valid WAV whose content is right: a hand-assembled ROM plays PSG channel
//! 2 as a 50 % square at a known frequency, and the file must have the expected length, level
//! and pitch (GBATEK: 131072 / (2048 - n) Hz). The owner's GBA ROM 1, when present, must not be
//! silent after its intro starts (skipped otherwise).

// The core's test ROM builder (test code, shared by path rather than copied).
#[path = "../../gba-core/tests/common/asm.rs"]
mod asm;

use asm::{Asm, RomBuilder};
use std::path::{Path, PathBuf};
use std::process::Command;

const RATE: f64 = 48_000.0;
const CYCLES_PER_FRAME: f64 = 280_896.0;
const CPU_HZ: f64 = 16_777_216.0;
/// The first frame ends at the first VBlank (line 160 of 228), so it is shorter.
const FIRST_FRAME: f64 = 160.0 * 1232.0;

/// Channel 2: duty 50 %, volume 15, both sides, master volume 7, PSG 100 %.
fn tone_rom(freq: u16) -> Vec<u8> {
    let mut a = Asm::new();
    a.store16(0x0400_0084, 0x0080); // SOUNDCNT_X: master enable
    a.store16(0x0400_0080, 0x2277); // SOUNDCNT_L: channel 2 left + right, volume 7
    a.store16(0x0400_0082, 0x0002); // SOUNDCNT_H: PSG 100 %
    a.store16(0x0400_0068, 0xF080); // SOUND2CNT_L: volume 15, duty 50 %
    a.store16(0x0400_006C, 0x8000 | freq); // SOUND2CNT_H: trigger
    a.idle();
    RomBuilder::new().program(a).build()
}

/// Run gba-cli on `rom` for `frames` and return the left-channel samples of its WAV.
fn wav_left(rom: &Path, frames: u32, name: &str) -> Vec<i16> {
    let wav_path = std::env::temp_dir().join(format!("gba-cli-wav-test-{name}.wav"));
    let out = Command::new(env!("CARGO_BIN_EXE_gba-cli"))
        .arg("run")
        .arg(rom)
        .args(["--frames", &frames.to_string(), "--wav"])
        .arg(&wav_path)
        .output()
        .expect("failed to run gba-cli");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{stdout}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(stdout.contains("wav written to"), "{stdout}");
    let wav = std::fs::read(&wav_path).expect("wav file written");
    let _ = std::fs::remove_file(&wav_path);
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(&wav[8..12], b"WAVE");
    assert_eq!(
        u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]),
        48_000
    );
    wav[44..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|f| i16::from_le_bytes([f[0], f[1]]))
        .collect()
}

#[test]
fn wav_of_a_known_tone_has_the_right_length_level_and_pitch() {
    let rom_path = std::env::temp_dir().join("gba-cli-wav-test-tone.gba");
    std::fs::write(&rom_path, tone_rom(0x783)).unwrap();
    let frames = 120;
    let left = wav_left(&rom_path, frames, "tone");
    let _ = std::fs::remove_file(&rom_path);

    let seconds = (f64::from(frames - 1) * CYCLES_PER_FRAME + FIRST_FRAME) / CPU_HZ;
    let expected_len = seconds * RATE;
    assert!(
        (left.len() as f64 - expected_len).abs() <= 2.0,
        "{} frames, expected {expected_len:.0}",
        left.len()
    );
    // One full channel: 15 * 8 = 120 of 512 (GBATEK: a PSG spans about +-80h of +-200h).
    let full = 120.0 / 512.0 * 32767.0;
    let peak = left.iter().map(|s| i32::from(*s).abs()).max().unwrap_or(0);
    assert!((f64::from(peak) - full).abs() < 2.0, "peak {peak}");
    let rms = (left.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>() / left.len() as f64).sqrt();
    assert!(rms > 0.9 * full && rms <= full, "rms {rms:.0} vs {full:.0}");
    // Pitch from rising zero crossings: 131072 / (2048 - 0x783) = 1048.6 Hz.
    let rising = left.windows(2).filter(|w| w[0] < 0 && w[1] >= 0).count() as f64;
    let hz = rising / seconds;
    let expected = 131_072.0 / (2048.0 - f64::from(0x783));
    assert!(
        (hz - expected).abs() / expected < 0.01,
        "{hz:.1} Hz, expected {expected:.1}"
    );
}

#[test]
fn owner_gba_1_wav_is_not_silent() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let Some(rom) = ["roms", "games"]
        .iter()
        .map(|d| root.join(d).join("owner_gba_1.gba"))
        .find(|p| p.exists())
    else {
        println!("SKIP: roms/owner_gba_1.gba not found (the owner's own ROM).");
        return;
    };
    let left = wav_left(&rom, 600, "owner_gba_1");
    assert!(
        left.iter().any(|&s| s.unsigned_abs() > 1000),
        "owner GBA ROM 1's first 10 s are silent"
    );
}
