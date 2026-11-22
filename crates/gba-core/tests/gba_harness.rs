//! Tests of the test harness itself: the ROM builder against the header parser, the
//! skip-on-missing-ROM behaviour, and the header of the downloaded jsmolka ROMs.

mod common;

use common::asm::RomBuilder;
use common::{rom_bytes, rom_path};
use gba_core::{BackupType, Cartridge};

#[test]
fn gba_builder_emits_a_valid_header() {
    let rom = RomBuilder::new().title("HELLO").arm(&[0xE3A0_0001]).build();
    let cart = Cartridge::from_bytes(rom).unwrap();
    let h = cart.header();
    assert!(h.logo_ok && h.fixed_ok && h.complement_ok, "{h:?}");
    assert_eq!(h.title, "HELLO");
    assert_eq!(h.game_code, "TEST");
    assert!(h.warnings().is_empty());
    assert_eq!(cart.backup_type(), BackupType::None);
}

#[test]
fn gba_builder_places_code_at_0xc0_behind_a_branch() {
    let rom = RomBuilder::new()
        .arm(&[0xDEAD_BEEF])
        .thumb(&[0x1234])
        .build();
    // jsmolka's header branches with 0xEA00002E: same target.
    assert_eq!(
        u32::from_le_bytes(rom[0..4].try_into().unwrap()),
        0xEA00_002E
    );
    assert_eq!(
        u32::from_le_bytes(rom[0xC0..0xC4].try_into().unwrap()),
        0xDEAD_BEEF
    );
    assert_eq!(
        u16::from_le_bytes(rom[0xC4..0xC6].try_into().unwrap()),
        0x1234
    );
}

#[test]
fn gba_builder_pads_to_a_legal_size() {
    let rom = RomBuilder::new().build();
    assert!(rom.len() >= 0x200 && rom.len().is_multiple_of(4));
    let odd = RomBuilder::new().thumb(&[1, 2, 3]).build();
    assert!(odd.len().is_multiple_of(4));
}

/// The one deliberate skip that keeps the scoreboard's SKIPPED column honest: this ROM never
/// exists, so the harness must print a SKIP line and return `None`.
#[test]
fn gba_missing_rom_smoke_skips() {
    assert!(rom_bytes("does-not-exist/missing.gba").is_none());
    assert!(!rom_path("does-not-exist/missing.gba").exists());
}

/// Real-ROM check of the header parser and the complement formula against jsmolka's ROMs.
#[test]
fn gba_jsmolka_headers_parse_clean() {
    let roms = [
        "jsmolka/arm/arm.gba",
        "jsmolka/thumb/thumb.gba",
        "jsmolka/bios/bios.gba",
        "jsmolka/save/flash128.gba",
    ];
    let mut present = 0;
    for rel in roms {
        let Some(bytes) = rom_bytes(rel) else {
            continue;
        };
        present += 1;
        let cart = Cartridge::from_bytes(bytes).unwrap();
        assert!(
            cart.header().warnings().is_empty(),
            "{rel}: {:?}",
            cart.header()
        );
        assert_eq!(cart.header().title, "GBA Tests");
        assert_eq!(cart.header().game_code, "1337");
        assert_eq!(cart.header().complement, 0x69);
    }
    println!("checked {present} of {} jsmolka headers", roms.len());
}

#[test]
fn gba_jsmolka_save_roms_announce_their_backup_type() {
    let cases = [
        ("jsmolka/save/none.gba", BackupType::None),
        ("jsmolka/save/sram.gba", BackupType::Sram),
        ("jsmolka/save/flash64.gba", BackupType::Flash64),
        ("jsmolka/save/flash128.gba", BackupType::Flash128),
    ];
    for (rel, want) in cases {
        let Some(bytes) = rom_bytes(rel) else {
            continue;
        };
        assert_eq!(
            Cartridge::from_bytes(bytes).unwrap().backup_type(),
            want,
            "{rel}"
        );
    }
}
