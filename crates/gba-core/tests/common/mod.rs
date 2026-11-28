//! Shared helpers for the GBA ROM tests.
//!
//! A test that needs a downloaded ROM calls [`rom_bytes`]: if the file is absent it prints a
//! `SKIP:` line and returns `None`, so a missing download never fails `cargo test` (CLAUDE.md
//! section 6). `scripts/run_all_tests.sh` counts the SKIP lines in its SKIPPED column and CI
//! fails if the bundle is missing, so an all-skipped run cannot look green.
//! [`run_until_idle`] runs a ROM until it parks in its final `b .` loop (phase G2);
//! [`check_jsmolka`] applies jsmolka's verdict rule on top of it.

#![allow(dead_code)] // each test binary uses a different subset

pub mod asm;
pub mod scene;
pub mod sound;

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

/// jsmolka's ROMs finish in a few frames; 120 frames separates a hang from a slow pass.
pub const JSMOLKA_FRAME_BUDGET: u64 = 120;

/// Run a jsmolka ROM and assert its verdict register is 0 at the idle loop.
///
/// Verdict (read from the `.asm` sources and `lib/macros.inc`): the number of the first failed
/// test is kept in a register (r12 for `arm`/`memory`, r7 for `thumb`), 0 = all passed; after
/// `eval` the ROM parks in `idle: b idle` with the register still holding the number. Stopping
/// at the idle loop matters: 0 also means "not failed yet", so an instruction-count stop could
/// pass a ROM that hangs.
pub fn check_jsmolka(rel: &str, verdict_reg: usize) {
    let Some(rom) = rom_bytes(rel) else {
        return;
    };
    match run_until_idle(rom, JSMOLKA_FRAME_BUDGET) {
        Outcome::Idle {
            snapshot: s,
            instructions,
            cycles,
        } => {
            println!(
                "{rel}: idle loop at {:08X} after {instructions} instructions, {cycles} cycles, \
                 r{verdict_reg} = {}",
                s.regs[15], s.regs[verdict_reg]
            );
            assert_eq!(
                s.regs[verdict_reg],
                0,
                "{rel}: failed test {} (see the section .asm files)\n{}",
                s.regs[verdict_reg],
                s.trace_line()
            );
        }
        Outcome::Hang {
            snapshot,
            instructions,
        } => panic!(
            "{rel}: no idle loop after {JSMOLKA_FRAME_BUDGET} frames ({instructions} instructions), \
             PC {:08X}, r{verdict_reg} = {}\n{}",
            snapshot.regs[15],
            snapshot.regs[verdict_reg],
            snapshot.trace_line()
        ),
    }
}
