//! FuzzARM (DenSinH, GPL-3.0, downloaded for local use only, pinned in docs/REFERENCES.md):
//! 10,000 random ARM/Thumb ALU, multiply and load/store tests per ROM.
//!
//! Verdict (read from the pinned `asm/run_tests.asm` and README): after the last test the ROM
//! draws "End of testing" and parks in `mainloop: b mainloop`. On the first failure it writes a
//! report to EWRAM (first word 'AAAA' or 'TTTT' for the CPU state) and waits for a key press;
//! with no keys held that wait never ends, which the harness sees as a hang.
//!
//! Recorded, not gated (phase G2): the expected outcome per ROM is listed below and the test
//! fails if it changes in either direction.

mod common;

use common::{rom_bytes, run_gba_until_idle, Outcome};
use gba_core::{Cartridge, Gba, GbaConfig};

const EWRAM: u32 = 0x0200_0000;
/// 10,000 tests take about 100 frames; a generous budget still separates "hung on a failure".
const FRAME_BUDGET: u64 = 2000;

/// Decode the EWRAM failure report (layout from the FuzzARM README).
fn failure_report(gba: &Gba) -> Option<String> {
    let word = |i: u32| gba.peek32(EWRAM + 4 * i);
    let state = word(0);
    if state != u32::from_le_bytes(*b"AAAA") && state != u32::from_le_bytes(*b"TTTT") {
        return None;
    }
    let text: String = [word(1), word(2), word(3)]
        .iter()
        .flat_map(|w| w.to_le_bytes())
        .map(|b| if b.is_ascii_graphic() { b as char } else { ' ' })
        .collect();
    Some(format!(
        "{} '{}' in r0={:08X} r1={:08X} r2={:08X} cpsr={:08X} | got r3={:08X} r4={:08X} \
         cpsr={:08X} | expected r3={:08X} r4={:08X} cpsr={:08X}",
        if state & 0xFF == u32::from(b'A') {
            "ARM"
        } else {
            "THUMB"
        },
        text.trim_end(),
        word(4),
        word(5),
        word(6),
        word(7),
        word(8),
        word(9),
        word(11),
        word(12),
        word(13),
        word(15),
    ))
}

/// Ok(()) = all tests passed; Err = the first failure (or a hang without a report).
fn run(rel: &str) -> Option<Result<(), String>> {
    let rom = rom_bytes(rel)?;
    let mut gba = Gba::new(Cartridge::from_bytes(rom).unwrap(), GbaConfig::default());
    let outcome = run_gba_until_idle(&mut gba, FRAME_BUDGET);
    let result = match (outcome, failure_report(&gba)) {
        (Outcome::Idle { instructions, .. }, None) => {
            println!("{rel}: End of testing after {instructions} instructions");
            Ok(())
        }
        (_, Some(report)) => Err(report),
        (Outcome::Hang { snapshot, .. }, None) => Err(format!(
            "hang without a failure report at PC {:08X}",
            snapshot.regs[15]
        )),
    };
    if let Err(e) = &result {
        println!("{rel}: FAIL {e}");
    }
    Some(result)
}

fn expect_pass(rel: &str) {
    if let Some(result) = run(rel) {
        assert_eq!(result, Ok(()), "{rel}");
    }
}

#[test]
fn gba_fuzzarm_arm_data_processing() {
    expect_pass("fuzzarm/ARM_DataProcessing.gba");
}

#[test]
fn gba_fuzzarm_arm_any() {
    expect_pass("fuzzarm/ARM_Any.gba");
}

#[test]
fn gba_fuzzarm_thumb_data_processing() {
    expect_pass("fuzzarm/THUMB_DataProcessing.gba");
}

#[test]
fn gba_fuzzarm_thumb_any() {
    expect_pass("fuzzarm/THUMB_Any.gba");
}

#[test]
fn gba_fuzzarm_mixed() {
    expect_pass("fuzzarm/FuzzARM.gba");
}
