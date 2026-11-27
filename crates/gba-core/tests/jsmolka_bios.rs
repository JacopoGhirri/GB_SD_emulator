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
//! RECORDED KNOWN FAILURE (owner-approved 2026-11-27, phase G4): t003 needs a VBlank interrupt,
//! which only the PPU's timing state machine raises (phase G6). Until then the ROM reports
//! r12 = 3: t001 and t002 pass, t003 fails because its handler never runs, t004 does not run.
//! The values t003/t004 check are proven with a timer interrupt instead in
//! `bios_swi::bios_latch_values_after_boot_swi_and_during_and_after_an_irq`.
//! This test asserts exactly r12 = 3 and fails if it changes in either direction. Phase G6 must
//! change the expectation to 0 (see PROGRESS.md).

mod common;

use common::{rom_bytes, run_until_idle, Outcome, JSMOLKA_FRAME_BUDGET};

const REL: &str = "jsmolka/bios/bios.gba";
/// The first failing test today. STAND-IN(phase 6): becomes 0 once VBlank interrupts exist.
const RECORDED_VERDICT: u32 = 3;

#[test]
fn gba_jsmolka_bios_recorded() {
    let Some(rom) = rom_bytes(REL) else {
        return;
    };
    match run_until_idle(rom, JSMOLKA_FRAME_BUDGET) {
        Outcome::Idle {
            snapshot: s,
            instructions,
            cycles,
        } => {
            println!(
                "{REL}: idle loop at {:08X} after {instructions} instructions, {cycles} cycles, \
                 r12 = {}",
                s.regs[15], s.regs[12]
            );
            assert_eq!(
                s.regs[12], RECORDED_VERDICT,
                "{REL}: the recorded verdict changed (was: t003 fails for lack of a VBlank IRQ)\n{}",
                s.trace_line()
            );
        }
        Outcome::Hang { snapshot, .. } => {
            panic!("{REL}: no idle loop\n{}", snapshot.trace_line())
        }
    }
}
