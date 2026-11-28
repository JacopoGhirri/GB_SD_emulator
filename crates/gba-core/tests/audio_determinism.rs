//! Audio must be deterministic (CLAUDE.md section 4.1): the same ROM and inputs give
//! bit-identical samples, and how often the frontend drains must not change them. Uses the
//! hand-assembled FIFO ramp and PSG programs, and the owner's GBA ROM 1 when present
//! (`roms/owner_gba_1.gba` or `games/`; skipped otherwise).

mod common;

use common::sound::*;
use std::path::PathBuf;

fn bits(samples: &[f32]) -> Vec<u32> {
    samples.iter().map(|s| s.to_bits()).collect()
}

fn check(name: &str, rom: Vec<u8>, frames: usize) {
    let a = render(&mut machine(rom.clone()), 48_000, frames);
    let b = render(&mut machine(rom.clone()), 48_000, frames);
    assert!(
        a.iter().any(|s| s.abs() > 0.01),
        "{name}: expected audible output"
    );
    assert_eq!(bits(&a), bits(&b), "{name}: two identical runs differ");
    // Draining once at the end instead of every frame gives the same samples (the buffer
    // holds one second, so stay under it).
    let mut gba = machine(rom);
    gba.set_sample_rate(48_000);
    let mut once = Vec::new();
    let chunk = 50;
    for start in (0..frames).step_by(chunk) {
        for _ in start..(start + chunk).min(frames) {
            gba.run_frame();
        }
        gba.drain_audio(&mut once);
    }
    assert_eq!(
        bits(&a),
        bits(&once),
        "{name}: drain points changed the samples"
    );
    println!("audio determinism: {name}: {} samples identical", a.len());
}

#[test]
fn hand_assembled_programs_give_identical_audio() {
    check("fifo ramp", ramp_program(0, 1024, None), 120);
    check("psg square", square_program(0x700), 120);
}

#[test]
fn owner_gba_1_gives_identical_audio() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let Some(path) = ["roms", "games"]
        .iter()
        .map(|d| root.join(d).join("owner_gba_1.gba"))
        .find(|p| p.exists())
    else {
        println!("SKIP: roms/owner_gba_1.gba not found (the owner's own ROM).");
        return;
    };
    let rom = std::fs::read(path).expect("readable ROM");
    // 600 frames (10 s) reach the intro music without input.
    check("owner_gba_1", rom, 600);
}
