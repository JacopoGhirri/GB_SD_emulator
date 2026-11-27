//! jsmolka `save/*.gba` (MIT, pinned in docs/REFERENCES.md): backup memory as games see it.
//!
//! - `none.gba`: without a backup chip, 0x0E000000 and its 0x0F mirror read 0xFF (tests 1-2).
//! - `sram.gba`: fresh 0xFF, mirrors, 8-bit bus width rules for 16/32-bit loads and stores
//!   (tests 1-9).
//! - `flash64.gba`, `flash128.gba`: the same through the Flash program command, then chip and
//!   sector erase (10-11) and, for 128 KiB, bank switching (12).
//!
//! Verdict (read from the `.asm` sources): `m_exit` puts the failed test number in r12, 0 = all
//! passed, then `eval` and `idle: b idle` (see `common::check_jsmolka`). No EEPROM ROM exists in
//! the suite; `tests/saves.rs` covers the EEPROM with a hand-assembled ROM.

mod common;

use common::check_jsmolka;

#[test]
fn gba_jsmolka_save_none() {
    check_jsmolka("jsmolka/save/none.gba", 12);
}

#[test]
fn gba_jsmolka_save_sram() {
    check_jsmolka("jsmolka/save/sram.gba", 12);
}

#[test]
fn gba_jsmolka_save_flash64() {
    check_jsmolka("jsmolka/save/flash64.gba", 12);
}

#[test]
fn gba_jsmolka_save_flash128() {
    check_jsmolka("jsmolka/save/flash128.gba", 12);
}
