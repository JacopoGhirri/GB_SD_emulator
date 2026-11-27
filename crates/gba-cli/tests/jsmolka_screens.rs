//! Screenshot tests: jsmolka's ROMs must match the reference PNGs in `tests/expected/gba/`.
//!
//! The references are our own output, approved by the owner on 2026-11-27 (phase G6, see
//! docs/log/gba-06.md): jsmolka ships no reference images. `ppu/*` are judged only by their
//! screen; the CPU/memory/BIOS/save ROMs also have a register verdict (gba-core tests), and here
//! must show "All tests passed". Runs the real `gba-cli` binary with `--compare`, so the path ROM
//! -> core -> framebuffer -> PNG comparison is exercised. Skips with a message when the ROMs have
//! not been fetched (CLAUDE.md section 6).

use std::path::PathBuf;
use std::process::{Command, Output};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// (ROM under tests/roms/gba/jsmolka, reference under tests/expected/gba/jsmolka, frames).
/// The Flash ROMs need about 75 frames (their erase loops), the others finish in 2.
const CASES: &[(&str, &str, &str)] = &[
    ("ppu/hello.gba", "hello.png", "10"),
    ("ppu/stripes.gba", "stripes.png", "10"),
    ("ppu/shades.gba", "shades.png", "10"),
    ("arm/arm.gba", "all-tests-passed.png", "10"),
    ("thumb/thumb.gba", "all-tests-passed.png", "10"),
    ("memory/memory.gba", "all-tests-passed.png", "10"),
    ("bios/bios.gba", "all-tests-passed.png", "10"),
    ("save/none.gba", "all-tests-passed.png", "10"),
    ("save/sram.gba", "all-tests-passed.png", "10"),
    ("save/flash64.gba", "all-tests-passed.png", "120"),
    ("save/flash128.gba", "all-tests-passed.png", "120"),
];

/// Run `rom` for `frames` and compare with `reference`; `None` (after a SKIP line) if absent.
fn compare(rom: &str, reference: &str, frames: &str) -> Option<Output> {
    let rom_path = root().join("tests/roms/gba/jsmolka").join(rom);
    let ref_path = root().join("tests/expected/gba/jsmolka").join(reference);
    if !rom_path.exists() {
        println!(
            "SKIP: {} not found. Run scripts/fetch_gba_test_roms.sh to download it.",
            rom_path.display()
        );
        return None;
    }
    assert!(
        ref_path.exists(),
        "missing reference {}",
        ref_path.display()
    );
    Some(
        Command::new(env!("CARGO_BIN_EXE_gba-cli"))
            .arg("run")
            .arg(&rom_path)
            .args(["--frames", frames, "--compare"])
            .arg(&ref_path)
            .output()
            .expect("failed to run gba-cli"),
    )
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn gba_jsmolka_screens_match_the_approved_references() {
    for (rom, reference, frames) in CASES {
        let Some(out) = compare(rom, reference, frames) else {
            continue;
        };
        let t = text(&out);
        println!("{rom}: {}", t.lines().last().unwrap_or(""));
        assert!(out.status.success(), "{rom} differs from {reference}:\n{t}");
        assert!(t.contains("compare passed"));
    }
}

/// Must-fail controls: the comparison has to be able to fail. A different image, and a run cut
/// off before the ROM has drawn anything (after 200 instructions the screen is still blank),
/// must both be rejected.
#[test]
fn gba_jsmolka_comparison_detects_a_wrong_frame() {
    if let Some(out) = compare("ppu/stripes.gba", "shades.png", "10") {
        assert!(!out.status.success(), "stripes must not match shades");
        assert!(text(&out).contains("compare FAILED"));
    }
    let rom = root().join("tests/roms/gba/jsmolka/ppu/hello.gba");
    if !rom.exists() {
        println!("SKIP: {} not found.", rom.display());
        return;
    }
    let out = Command::new(env!("CARGO_BIN_EXE_gba-cli"))
        .arg("run")
        .arg(&rom)
        .args(["--max-instructions", "200", "--compare"])
        .arg(root().join("tests/expected/gba/jsmolka/hello.png"))
        .output()
        .expect("failed to run gba-cli");
    assert!(
        !out.status.success(),
        "a blank screen must not match:\n{}",
        text(&out)
    );
}
