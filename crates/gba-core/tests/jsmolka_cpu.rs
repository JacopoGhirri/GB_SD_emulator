//! jsmolka `arm.gba` and `thumb.gba` (MIT, pinned in docs/REFERENCES.md).
//!
//! Verdict (read from `arm.asm`, `thumb.asm` and `lib/macros.inc`): the number of the first failed
//! test is kept in r12 (`arm`) or r7 (`thumb`), 0 = all passed; after `eval` the ROM parks in
//! `idle: b idle` with the register still holding the number. Stopping at the idle loop matters:
//! 0 also means "not failed yet", so an instruction-count stop could pass a ROM that hangs.

mod common;

use common::check_jsmolka;

#[test]
fn gba_jsmolka_arm() {
    check_jsmolka("jsmolka/arm/arm.gba", 12);
}

#[test]
fn gba_jsmolka_thumb() {
    check_jsmolka("jsmolka/thumb/thumb.gba", 7);
}
