//! Local-only GBA game replay tests (phase G8). Never runs in CI: the ROMs are the owner's own.
//!
//! The same scheme as the Game Boy's `gb_local.rs`: for every
//! `tests/expected/local/<name>.hashes` whose ROM is a GBA ROM, `roms/<rom>.gba` or
//! `games/<rom>.gba` (`<rom>` is `<name>` up to its first dot, so `owner_gba_1.run2` uses
//! `owner_gba_1.gba`), replay `tests/expected/local/<name>.input` (recorded with
//! `gb-sdl --record`) from a fresh boot with the built-in BIOS and compare the framebuffer hash at
//! each listed frame count. Each line of a `.hashes` file is `<frames> <hex hash>`; the hashes are
//! `gba-cli run --hash-at` values, added only after the owner approved the screenshots.
//! Entries whose ROM is a Game Boy ROM belong to `gb_local.rs` and are skipped silently;
//! anything else missing => SKIP, not failure.

use std::path::{Path, PathBuf};
use std::time::Instant;

use gba_core::input_script::InputScript;
use gba_core::{Cartridge, Gba, GbaConfig};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// `<frames> <hash>` lines; `#` comments allowed.
fn parse_hashes(text: &str) -> Result<Vec<(u64, u64)>, String> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let bad = || format!("line {}: expected \"<frames> <hex hash>\"", i + 1);
        let mut f = line.split_whitespace();
        let frames = f.next().and_then(|s| s.parse().ok()).ok_or_else(bad)?;
        let hash = f
            .next()
            .and_then(|s| u64::from_str_radix(s, 16).ok())
            .ok_or_else(bad)?;
        out.push((frames, hash));
    }
    Ok(out)
}

/// The first existing `<dir>/<rom>.<ext>` among the ROM folders.
fn find_rom(root: &Path, rom: &str, ext: &str) -> Option<PathBuf> {
    ["roms", "games"]
        .iter()
        .map(|dir| root.join(dir).join(format!("{rom}.{ext}")))
        .find(|p| p.is_file())
}

#[test]
fn hash_file_parser() {
    let v = parse_hashes("# c\n300 00ff\n\n600 deadbeef\n").unwrap();
    assert_eq!(v, vec![(300, 0xff), (600, 0xdead_beef)]);
    assert!(parse_hashes("x y").is_err());
}

#[test]
fn approved_replays_match() {
    let root = workspace_root();
    let dir = root.join("tests/expected/local");
    let mut jobs = Vec::new();
    let entries = std::fs::read_dir(&dir).map(|d| d.flatten().collect::<Vec<_>>());
    let mut entries = entries.unwrap_or_default();
    entries.sort_by_key(|e| e.path());
    for entry in entries {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("hashes") {
            continue;
        }
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let rom_name = name.split('.').next().unwrap_or(&name);
        let rom_path = find_rom(&root, rom_name, "gba");
        if rom_path.is_none() && find_rom(&root, rom_name, "gb").is_some() {
            continue; // a Game Boy replay (gb_local.rs runs it)
        }
        let input_path = dir.join(format!("{name}.input"));
        let (Some(rom_path), Ok(input)) = (rom_path, std::fs::read_to_string(&input_path)) else {
            println!(
                "SKIP: {name}: need roms/{rom_name}.gba (or games/) and {}",
                input_path.display()
            );
            continue;
        };
        let rom = std::fs::read(&rom_path).expect("ROM readable");
        let script = InputScript::parse(&input).expect("input script parses");
        let expected = parse_hashes(&std::fs::read_to_string(&path).unwrap()).expect("hash file");
        jobs.push((name, rom, script, expected));
    }
    // Each replay takes tens of seconds and they are independent: run them side by side.
    let ran = jobs.len();
    std::thread::scope(|scope| {
        for (name, rom, script, expected) in jobs {
            scope.spawn(move || replay(&name, rom, &script, &expected));
        }
    });
    if ran == 0 {
        println!("SKIP: no approved local GBA replays yet (tests/expected/local/*.hashes)");
    }
}

/// Replay `script` from a fresh boot and check the hash at each listed frame count.
fn replay(name: &str, rom: Vec<u8>, script: &InputScript, expected: &[(u64, u64)]) {
    let last = expected.iter().map(|&(f, _)| f).max().unwrap_or(0);
    let started = Instant::now();
    let cart = Cartridge::from_bytes(rom).expect("ROM loads");
    let mut gba = Gba::new(cart, GbaConfig::default());
    for frame in 0..last {
        gba.set_keys(script.keys_at(frame));
        gba.run_frame();
        let done = frame + 1;
        for &(f, want) in expected.iter().filter(|&&(f, _)| f == done) {
            assert_eq!(
                gba.framebuffer_hash(),
                want,
                "{name}: frame {f} no longer matches the approved hash"
            );
        }
    }
    println!(
        "{name}: {} hashes match after {last} frames ({:.1} s)",
        expected.len(),
        started.elapsed().as_secs_f64()
    );
}
