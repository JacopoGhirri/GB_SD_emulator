//! jsmolka `arm.gba` and `thumb.gba` (MIT, pinned in docs/REFERENCES.md).
//!
//! Verdict (read from `arm.asm`, `thumb.asm` and `lib/macros.inc`): the number of the first failed
//! test is kept in r12 (`arm`) or r7 (`thumb`), 0 = all passed; after `eval` the ROM parks in
//! `idle: b idle` with the register still holding the number. Stopping at the idle loop matters:
//! 0 also means "not failed yet", so an instruction-count stop could pass a ROM that hangs.

mod common;

use common::{rom_bytes, run_until_idle, Outcome};

/// The ROMs finish in a few frames; 120 frames separates a hang from a slow pass.
const FRAME_BUDGET: u64 = 120;

fn check(rel: &str, verdict_reg: usize) {
    let Some(rom) = rom_bytes(rel) else {
        return;
    };
    match run_until_idle(rom, FRAME_BUDGET) {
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
            "{rel}: no idle loop after {FRAME_BUDGET} frames ({instructions} instructions), \
             PC {:08X}, r{verdict_reg} = {}\n{}",
            snapshot.regs[15],
            snapshot.regs[verdict_reg],
            snapshot.trace_line()
        ),
    }
}

#[test]
fn gba_jsmolka_arm() {
    check("jsmolka/arm/arm.gba", 12);
}

#[test]
fn gba_jsmolka_thumb() {
    check("jsmolka/thumb/thumb.gba", 7);
}
