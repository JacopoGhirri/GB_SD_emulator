//! Hand-assembled mini ROMs for interrupts, HALT and wait states (CLAUDE.md section 6, phase G3).
//! Each program ends in `b .`; expected values are worked out from GBATEK in the comments, not
//! taken from our own output.

mod common;

use common::asm::RomBuilder;
use common::{run_gba_until_idle, Outcome};
use gba_core::{Cartridge, CpuSnapshot, Gba, GbaConfig};

const IO: u32 = 0x0400_0000;
const REG_TM0CNT: u32 = IO + 0x100;
const REG_IE_IF: u32 = IO + 0x200;
const MODE_MASK: u32 = 0x1F;
const MODE_IRQ: u32 = 0x12;
const MODE_SYSTEM: u32 = 0x1F;
const FLAG_I: u32 = 1 << 7;
/// SP_usr after the BIOS boot (GBATEK "BIOS RAM Usage").
const SP_USER: u32 = 0x0300_7F00;
const TIMER0_BIT: u32 = 1 << 3;

fn machine(code: &[u32]) -> Gba {
    let rom = RomBuilder::new().arm(code).build();
    Gba::new(Cartridge::from_bytes(rom).unwrap(), GbaConfig::default())
}

fn run_to_idle(gba: &mut Gba) -> CpuSnapshot {
    match run_gba_until_idle(gba, 5) {
        Outcome::Idle { snapshot, .. } => snapshot,
        other => panic!("program did not reach its idle loop: {other:?}"),
    }
}

/// Timer 0 overflows, raises IRQ 3; the BIOS handler calls the user handler stored at
/// 0x03007FFC (written through its mirror 0x03FFFFFC), which acknowledges IF, counts in r5 and
/// returns; the main loop then sees r5 != 0 and parks, back in System mode.
#[test]
fn timer_overflow_irq_runs_the_user_handler_and_returns() {
    let mut gba = machine(&[
        0xE3A0_4301, // 0  mov r4, #0x04000000
        0xE244_1004, // 1  sub r1, r4, #4            ; r1 = 0x03FFFFFC
        0xE28F_0030, // 2  add r0, pc, #0x30         ; r0 = handler (index 16)
        0xE581_0000, // 3  str r0, [r1]              ; user IRQ handler pointer
        0xE3A0_5000, // 4  mov r5, #0
        0xE3A0_0008, // 5  mov r0, #8
        0xE284_2C02, // 6  add r2, r4, #0x200
        0xE1C2_00B0, // 7  strh r0, [r2]             ; IE = timer 0
        0xE3A0_0001, // 8  mov r0, #1
        0xE1C2_00B8, // 9  strh r0, [r2, #8]         ; IME = 1
        0xE3A0_0CFF, // 10 mov r0, #0xFF00           ; reload 0xFF00: 256 ticks to overflow
        0xE380_0503, // 11 orr r0, r0, #0x00C00000   ; TM0CNT_H = start | IRQ, F/1
        0xE584_0100, // 12 str r0, [r4, #0x100]      ; one 32-bit write: reload, then start
        0xE355_0000, // 13 wait: cmp r5, #0
        0x0AFF_FFFD, // 14 beq wait
        0xEAFF_FFFE, // 15 b .
        0xE3A0_1008, // 16 handler: mov r1, #8       ; r0 = 0x04000000 (set by the BIOS stub)
        0xE280_2C02, // 17 add r2, r0, #0x200
        0xE1C2_10B2, // 18 strh r1, [r2, #2]         ; acknowledge IF bit 3
        0xE285_5001, // 19 add r5, r5, #1
        0xE10F_6000, // 20 mrs r6, cpsr              ; record the mode the handler runs in
        0xE12F_FF1E, // 21 bx lr                     ; back into the BIOS stub
    ]);
    let s = run_to_idle(&mut gba);
    assert_eq!(s.regs[5], 1, "handler ran once");
    assert_eq!(s.regs[6] & MODE_MASK, MODE_IRQ, "handler runs in IRQ mode");
    assert_ne!(s.regs[6] & FLAG_I, 0, "with IRQs masked");
    assert_eq!(s.cpsr & MODE_MASK, MODE_SYSTEM, "returned to System mode");
    assert_eq!(s.cpsr & FLAG_I, 0, "CPSR.I restored");
    assert_eq!(s.regs[13], SP_USER, "user stack untouched");
    assert_eq!(
        gba.peek32(REG_IE_IF) >> 16 & TIMER0_BIT,
        0,
        "IF acknowledged"
    );
}

/// With IME = 0, HALT still wakes when IE & IF != 0 (GBATEK HALTCNT), but no IRQ is taken.
#[test]
fn halt_wakes_on_ie_and_if_with_ime_off_without_running_a_handler() {
    let mut gba = machine(&[
        0xE3A0_4301, // 0  mov r4, #0x04000000
        0xE3A0_0008, // 1  mov r0, #8
        0xE284_2C02, // 2  add r2, r4, #0x200
        0xE1C2_00B0, // 3  strh r0, [r2]             ; IE = timer 0, IME stays 0
        0xE3A0_0CFF, // 4  mov r0, #0xFF00
        0xE380_0503, // 5  orr r0, r0, #0x00C00000
        0xE584_0100, // 6  str r0, [r4, #0x100]      ; timer 0: reload 0xFF00, start, IRQ
        0xE3A0_1000, // 7  mov r1, #0
        0xE284_3C03, // 8  add r3, r4, #0x300
        0xE5C3_1001, // 9  strb r1, [r3, #1]         ; HALTCNT = 0: halt
        0xE3A0_7001, // 10 mov r7, #1                ; runs only after the wake-up
        0xE1D2_80B2, // 11 ldrh r8, [r2, #2]         ; r8 = IF
        0xEAFF_FFFE, // 12 b .
    ]);
    let mut steps = 0;
    while !gba.halted() {
        gba.step();
        steps += 1;
        assert!(steps < 100, "never halted");
    }
    let halted_at = gba.cycles();
    let mut halted_steps = 0;
    let mut last_step = 0;
    while gba.halted() {
        last_step = gba.step();
        halted_steps += 1;
    }
    // The step that wakes also executes the next instruction (`mov r7`). Woken exactly at the
    // overflow means the counter, reloaded to 0xFF00 then, has counted only that instruction.
    assert_eq!(
        gba.peek32(REG_TM0CNT) & 0xFFFF,
        0xFF00 + last_step,
        "woke at the overflow cycle"
    );
    assert!(
        gba.cycles() - halted_at < 256,
        "woke within one timer period"
    );
    assert!(
        halted_steps <= 2,
        "HALT skipped to the event ({halted_steps} steps)"
    );
    let s = run_to_idle(&mut gba);
    assert_eq!(s.regs[7], 1);
    assert_ne!(
        s.regs[8] & TIMER0_BIT,
        0,
        "IF still set: no handler acknowledged it"
    );
    assert_eq!(s.cpsr & MODE_MASK, MODE_SYSTEM, "no IRQ was taken");
}

/// Time a fixed ROM loop with timer 0 at F/1, at WAITCNT = 0 (power-on) and 0x4317 (the value
/// commercial games use). The loop body is ARM code in WS0, so every fetch is a 32-bit GamePak
/// access = two 16-bit accesses, the second sequential (GBATEK "GBA System Control"):
///   WAITCNT 0:      N = 1+4, S = 1+2  ->  word N-fetch 5+3 = 8, word S-fetch 3+3 = 6
///   WAITCNT 0x4317: N = 1+3, S = 1+1  ->  word N-fetch 4+2 = 6, word S-fetch 2+2 = 4
/// From the timer start (the moment of the STR's data write) to the LDR's data read:
///   STR data write (I/O)                      1
///   MOV fetch (after a data access: N)        1N
///   10 x SUBS                                 10S
///   9 x BNE taken (2S + 1N, GBATEK "B")       18S + 9N
///   1 x BNE not taken                         1S
///   LDR code fetch before its data read       1S
///   total = 1 + 10N + 30S  ->  261 at WAITCNT 0, 181 at 0x0317 (0x4317 without prefetch).
/// (Our CPU charges the fetch after a data access as N; GBATEK's per-instruction totals are the
/// same, see docs/log/gba-02.md. Timer start delay is 0, unverified.)
///
/// With the prefetch buffer on (WAITCNT bit 14, 0x4317; phase G12), the STR's 1-cycle I/O write
/// leaves the Game Pak bus free, so the buffer starts reading the next halfword. The MOV's fetch
/// then waits 1 cycle for that halfword, 2 for the second one, and reads the word from the buffer
/// in 1: 4 cycles instead of the 6 of a plain N-fetch. Every later fetch follows a branch, which
/// empties the buffer, so they are unchanged: 181 - 2 = 179. (Rules: `prefetch.rs`.)
fn timed_loop(waitcnt_hi: u32, waitcnt_lo: u32) -> u32 {
    let mut gba = machine(&[
        0xE3A0_4301,              // 0  mov r4, #0x04000000
        0xE284_2C02,              // 1  add r2, r4, #0x200
        0xE3A0_0C00 | waitcnt_hi, // 2  mov r0, #(hi << 8)
        0xE380_0000 | waitcnt_lo, // 3  orr r0, r0, #lo
        0xE1C2_00B4,              // 4  strh r0, [r2, #4]       ; WAITCNT
        0xE3A0_0502,              // 5  mov r0, #0x00800000     ; TM0CNT_H = start, F/1
        0xE584_0100,              // 6  str r0, [r4, #0x100]    ; timer 0 starts at 0
        0xE3A0_100A,              // 7  mov r1, #10
        0xE251_1001,              // 8  loop: subs r1, r1, #1
        0x1AFF_FFFD,              // 9  bne loop
        0xE594_3100,              // 10 ldr r3, [r4, #0x100]    ; r3 = TM0CNT_L | TM0CNT_H << 16
        0xEAFF_FFFE,              // 11 b .
    ]);
    let s = run_to_idle(&mut gba);
    s.regs[3] & 0xFFFF
}

#[test]
fn waitcnt_changes_the_cycles_a_rom_loop_takes() {
    let slow = timed_loop(0x00, 0x00);
    let fast = timed_loop(0x03, 0x17);
    assert_eq!(slow, 261, "WAITCNT = 0");
    assert_eq!(fast, 181, "WAITCNT = 0x0317");
    // 10 N-fetches save 2 cycles each and 30 S-fetches save 2 each.
    assert_eq!(slow - fast, 80);
}

#[test]
fn the_prefetch_buffer_serves_the_fetch_after_an_io_write() {
    assert_eq!(
        timed_loop(0x43, 0x17),
        179,
        "WAITCNT = 0x4317 (prefetch on)"
    );
}
