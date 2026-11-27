//! Shared helpers for the GBA ROM tests.
//!
//! A test that needs a downloaded ROM calls [`rom_bytes`]: if the file is absent it prints a
//! `SKIP:` line and returns `None`, so a missing download never fails `cargo test` (CLAUDE.md
//! section 6). `scripts/run_all_tests.sh` counts the SKIP lines in its SKIPPED column and CI
//! fails if the bundle is missing, so an all-skipped run cannot look green.
//! [`run_until_idle`] runs a ROM until it parks in its final `b .` loop (phase G2).

#![allow(dead_code)] // each test binary uses a different subset

pub mod asm;

use std::fs;
use std::path::PathBuf;

/// Where `scripts/fetch_gba_test_roms.sh` puts the ROMs, relative to this crate.
const ROM_ROOT: &str = "../../tests/roms/gba";

/// Absolute path of a ROM given relative to `tests/roms/gba/`, e.g. `jsmolka/arm/arm.gba`.
pub fn rom_path(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(ROM_ROOT)
        .join(relative)
}

/// The ROM's bytes, or `None` after printing a SKIP line when the file is not there.
pub fn rom_bytes(relative: &str) -> Option<Vec<u8>> {
    let path = rom_path(relative);
    match fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(_) => {
            println!(
                "SKIP: {} not found. Run scripts/fetch_gba_test_roms.sh to download it.",
                path.display()
            );
            None
        }
    }
}

/// How a headless run ended.
#[derive(Debug)]
pub enum Outcome {
    /// The CPU reached an unconditional branch-to-self (the test ROMs' final idle loop).
    Idle {
        snapshot: gba_core::CpuSnapshot,
        instructions: u64,
        cycles: u64,
    },
    /// The frame budget ran out first: a hang, which is a different failure from a wrong result.
    Hang {
        snapshot: gba_core::CpuSnapshot,
        instructions: u64,
    },
}

/// Run a ROM until it parks in its idle loop, or until `frame_budget` frames have passed.
pub fn run_until_idle(rom: Vec<u8>, frame_budget: u64) -> Outcome {
    let cart = gba_core::Cartridge::from_bytes(rom).expect("test ROM must parse");
    let mut gba = gba_core::Gba::new(cart, gba_core::GbaConfig::default());
    run_gba_until_idle(&mut gba, frame_budget)
}

/// Same, on a machine the caller keeps (to inspect memory afterwards).
pub fn run_gba_until_idle(gba: &mut gba_core::Gba, frame_budget: u64) -> Outcome {
    let limit = gba.cycles() + frame_budget * gba_core::CYCLES_PER_FRAME;
    let mut instructions = 0u64;
    while gba.cycles() < limit {
        let snapshot = gba.cpu_snapshot();
        if snapshot.in_idle_loop() {
            return Outcome::Idle {
                snapshot,
                instructions,
                cycles: gba.cycles(),
            };
        }
        gba.step();
        instructions += 1;
    }
    Outcome::Hang {
        snapshot: gba.cpu_snapshot(),
        instructions,
    }
}
