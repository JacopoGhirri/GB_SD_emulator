//! Shared helpers for the GBA ROM tests.
//!
//! A test that needs a downloaded ROM calls [`rom_bytes`]: if the file is absent it prints a
//! `SKIP:` line and returns `None`, so a missing download never fails `cargo test` (CLAUDE.md
//! section 6). `scripts/run_all_tests.sh` counts the SKIP lines in its SKIPPED column and CI
//! fails if the bundle is missing, so an all-skipped run cannot look green.
//! Running a ROM headlessly and returning registers / framebuffer is added in phase G2 together
//! with the CPU; until then nothing can be run.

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
