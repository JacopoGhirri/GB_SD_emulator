//! jsmolka `bios.gba` (MIT, pinned in docs/REFERENCES.md): the BIOS read-protection latch.
//!
//! Verdict (read from `bios/bios.asm`): the number of the first failed test in r12, 0 = all
//! passed, then `eval` and `idle: b idle`; a failing test jumps straight to `eval`, so later
//! tests do not run. The tests:
//! - t001: reading address 0 after boot gives the opcode at [0xDC+8] (0xE129F000);
//! - t002: after `swi 0x80000` (Sqrt) it gives [0x188+8] (0xE3A02004);
//! - t003: inside a **VBlank** interrupt handler it gives [0x134+8] (0xE25EF004);
//! - t004: after that interrupt it gives [0x13C+8] (0xE55EC002).
//!
//! History: recorded as failing at t003 in phase G4 (no VBlank interrupt before the PPU, owner
//! waiver 2026-11-27); passes since the PPU's timing state machine (phase G6).

mod common;

#[test]
fn gba_jsmolka_bios() {
    common::check_jsmolka("jsmolka/bios/bios.gba", 12);
}
