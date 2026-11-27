//! Hand-assembled mini ROMs for the high-level BIOS (phase G4): SWI numbering in both states,
//! the Halt/IntrWait interplay with the interrupt dispatcher and the BIOS flag word, SoftReset,
//! the BIOS read-protection latch values, warnings. Expected values come from GBATEK ("BIOS
//! Functions", "BIOS RAM Usage", "Reading from BIOS Memory") and jsmolka's `bios.asm`, as noted
//! per test.

mod common;

use common::asm::RomBuilder;
use common::{run_gba_until_idle, Outcome};
use gba_core::{Cartridge, CpuSnapshot, Gba, GbaConfig};

const MODE_MASK: u32 = 0x1F;
const MODE_SYSTEM: u32 = 0x1F;
const FLAG_I: u32 = 1 << 7;
const SP_USER: u32 = 0x0300_7F00;
const NOP: u32 = 0xE1A0_0000; // mov r0, r0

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

/// Like `run_to_idle`, also counting the steps spent halted.
fn run_counting_halts(gba: &mut Gba) -> (CpuSnapshot, u32) {
    let mut halted = 0;
    for _ in 0..1_000_000 {
        let s = gba.cpu_snapshot();
        if s.in_idle_loop() {
            return (s, halted);
        }
        if gba.halted() {
            halted += 1;
        }
        gba.step();
    }
    panic!("no idle loop: {}", gba.cpu_snapshot().trace_line());
}

/// `ldr rd, [pc, #..]` at word index `at` loading the literal at index `lit`.
fn ldr_literal(rd: u32, at: u32, lit: u32) -> u32 {
    0xE59F_0000 | rd << 12 | ((lit - at - 2) * 4)
}

/// `add rd, pc, #..` giving the address of index `to`.
fn adr(rd: u32, at: u32, to: u32) -> u32 {
    0xE28F_0000 | rd << 12 | ((to - at - 2) * 4)
}

#[test]
fn div_from_arm_and_thumb_uses_the_right_comment_bits() {
    // ARM: the function number is bits 16-23 of the comment (GBATEK "How BIOS Processes SWIs").
    let mut gba = machine(&[
        ldr_literal(0, 0, 5), // 0 ldr r0, =-1234
        0xE3A0_100A,          // 1 mov r1, #10
        0xE3A0_2055,          // 2 mov r2, #0x55
        0xEF06_0000,          // 3 swi 0x060000 (Div)
        0xEAFF_FFFE,          // 4 b .
        -1234i32 as u32,      // 5
    ]);
    let s = run_to_idle(&mut gba);
    // GBATEK's example: -1234 / 10 -> r0 = -123, r1 = -4, r3 = 123.
    assert_eq!(s.regs[0] as i32, -123);
    assert_eq!(s.regs[1] as i32, -4);
    assert_eq!(s.regs[3], 123);
    assert_eq!(s.regs[2], 0x55, "r2 untouched");
    assert_eq!(s.cpsr & MODE_MASK, MODE_SYSTEM);

    // Thumb: the function number is the comment byte.
    let rom = RomBuilder::new()
        .arm(&[0xE28F_0001, 0xE12F_FF10]) // add r0, pc, #1; bx r0 -> Thumb
        .thumb(&[
            0x2064, // mov r0, #100
            0x2107, // mov r1, #7
            0x2255, // mov r2, #0x55
            0xDF06, // swi 6
            0xE7FE, // b .
        ])
        .build();
    let mut gba = Gba::new(Cartridge::from_bytes(rom).unwrap(), GbaConfig::default());
    let s = run_to_idle(&mut gba);
    assert!(s.thumb, "returned in Thumb state");
    assert_eq!((s.regs[0], s.regs[1], s.regs[3]), (14, 2, 14));
    assert_eq!(s.regs[2], 0x55);
}

#[test]
fn cpu_set_copies_from_the_cartridge() {
    let mut gba = machine(&[
        0xE3A0_0302,          // 0 mov r0, #0x08000000
        0xE3A0_1403,          // 1 mov r1, #0x03000000
        ldr_literal(2, 2, 5), // 2 ldr r2, =0x04000004   ; 4 words, 32-bit
        0xEF0B_0000,          // 3 swi 0x0B0000 (CpuSet)
        0xEAFF_FFFE,          // 4 b .
        0x0400_0004,          // 5
    ]);
    run_to_idle(&mut gba);
    for i in 0..4 {
        assert_eq!(
            gba.peek32(0x0300_0000 + i * 4),
            gba.peek32(0x0800_0000 + i * 4)
        );
    }
    assert_eq!(gba.peek32(0x0300_0010), 0, "exactly four words");
}

/// The common start of the interrupt programs: install the user handler at word `handler`,
/// enable the timer 0 interrupt and start timer 0 (reload 0xFF00: overflow every 256 cycles)
/// with the literal at word `lit`. Indices 0-8.
fn timer_irq_prologue(handler: u32, lit: u32) -> Vec<u32> {
    vec![
        0xE3A0_4301,            // 0 mov r4, #0x04000000
        0xE244_1004,            // 1 sub r1, r4, #4          ; 0x03FFFFFC
        adr(0, 2, handler),     // 2 adr r0, handler
        0xE581_0000,            // 3 str r0, [r1]
        0xE284_2C02,            // 4 add r2, r4, #0x200
        0xE3A0_0008,            // 5 mov r0, #8
        0xE1C2_00B0,            // 6 strh r0, [r2]           ; IE = timer 0
        ldr_literal(0, 7, lit), // 7 ldr r0, =0x00C0FF00
        0xE584_0100,            // 8 str r0, [r4, #0x100]    ; TM0: reload, start, IRQ
    ]
}

const TIMER0_START_IRQ: u32 = 0x00C0_FF00;

/// A user IRQ handler as GBATEK asks for IntrWait: acknowledge IF and OR the same bits into
/// the BIOS flags at 0x03007FF8 (through the mirror 0x03FFFFF8); count calls in r11; stop
/// timer 0, so that a second overflow cannot set the flag again after the SWI returned.
/// Optionally it calls a SWI itself (Div), which reuses the Supervisor LR and SPSR.
fn flag_setting_handler(nested_swi: bool) -> Vec<u32> {
    let (a, b, c) = if nested_swi {
        (0xE3A0_0064, 0xE3A0_100A, 0xEF06_0000) // mov r0,#100; mov r1,#10; swi 0x060000
    } else {
        (NOP, NOP, NOP)
    };
    vec![
        0xE3A0_3301, // mov r3, #0x04000000
        0xE283_2C02, // add r2, r3, #0x200
        0xE3A0_1008, // mov r1, #8
        0xE1C2_10B2, // strh r1, [r2, #2]     ; acknowledge IF
        0xE153_20B8, // ldrh r2, [r3, #-8]    ; BIOS flags
        0xE182_2001, // orr r2, r2, r1
        0xE143_20B8, // strh r2, [r3, #-8]
        0xE28B_B001, // add r11, r11, #1
        0xE3A0_2000, // mov r2, #0
        0xE583_2100, // str r2, [r3, #0x100]  ; stop timer 0
        a,
        b,
        c,
        0xE12F_FF1E, // bx lr
    ]
}

/// IntrWait(discard = 1, timer 0): the SWI halts, the timer IRQ runs the user handler inside
/// the SWI, the flag ends the wait and is cleared again on return (GBATEK "IntrWait"); IME is
/// forced to 1; registers, mode and the user stack come back intact.
fn intr_wait_program(nested_swi: bool) -> Vec<u32> {
    const HANDLER: u32 = 22;
    const LIT: u32 = 36;
    let mut code = timer_irq_prologue(HANDLER, LIT);
    code.extend_from_slice(&[
        0xE3A0_0001, // 9  mov r0, #1           ; discard old flags
        0xE3A0_1008, // 10 mov r1, #8           ; wait for timer 0
        0xE3A0_2022, // 11 mov r2, #0x22
        0xE3A0_3033, // 12 mov r3, #0x33
        0xE3A0_C012, // 13 mov r12, #0x12
        0xEF04_0000, // 14 swi 0x040000 (IntrWait)
        0xE10F_6000, // 15 mrs r6, cpsr
        0xE154_70B8, // 16 ldrh r7, [r4, #-8]   ; BIOS flags after the call
        0xE284_5C02, // 17 add r5, r4, #0x200
        0xE1D5_80B8, // 18 ldrh r8, [r5, #8]    ; IME
        0xE3A0_0000, // 19 mov r0, #0
        0xE584_0100, // 20 str r0, [r4, #0x100] ; stop timer 0
        0xEAFF_FFFE, // 21 b .
    ]);
    code.extend(flag_setting_handler(nested_swi)); // 22..=35
    code.push(TIMER0_START_IRQ); // 36
    code
}

fn check_intr_wait(nested_swi: bool) {
    let mut gba = machine(&intr_wait_program(nested_swi));
    let (s, halted) = run_counting_halts(&mut gba);
    assert!(halted > 0, "IntrWait halted the CPU");
    assert!(s.regs[11] >= 1, "the handler ran inside the SWI");
    assert_eq!(s.regs[7] & 8, 0, "the awaited flag is cleared on return");
    assert_eq!(s.regs[8], 1, "IME forced to 1");
    assert_eq!(
        s.regs[6] & MODE_MASK,
        MODE_SYSTEM,
        "back in the caller's mode"
    );
    assert_eq!(s.regs[6] & FLAG_I, 0, "with IRQs enabled again");
    assert_eq!(
        (s.regs[0], s.regs[1], s.regs[2], s.regs[3], s.regs[12]),
        (0, 8, 0x22, 0x33, 0x12),
        "r1-r3, r12 preserved (r0 is the program's own mov)"
    );
    assert_eq!(s.regs[13], SP_USER, "user stack balanced");
}

#[test]
fn intr_wait_halts_until_the_handler_sets_the_flag() {
    check_intr_wait(false);
}

#[test]
fn intr_wait_survives_a_swi_called_from_the_irq_handler() {
    check_intr_wait(true);
}

/// IntrWait(discard = 0) with the flag already set returns at once, without halting, and
/// clears the flag (GBATEK: "0=Return immediately if an old flag was already set").
#[test]
fn intr_wait_without_discard_returns_at_once_if_the_flag_is_set() {
    let mut gba = machine(&[
        0xE3A0_4301, // 0 mov r4, #0x04000000
        0xE3A0_0008, // 1 mov r0, #8
        0xE144_00B8, // 2 strh r0, [r4, #-8]   ; BIOS flags = timer 0
        0xE3A0_0000, // 3 mov r0, #0
        0xE3A0_1008, // 4 mov r1, #8
        0xEF04_0000, // 5 swi 0x040000
        0xE154_70B8, // 6 ldrh r7, [r4, #-8]
        0xEAFF_FFFE, // 7 b .
    ]);
    let (s, halted) = run_counting_halts(&mut gba);
    assert_eq!(halted, 0);
    assert_eq!(s.regs[7], 0);
}

/// Halt (SWI 02h) waits for IE & IF; the IRQ is taken as soon as the SWI has returned and
/// restored CPSR.I, so the instruction after the SWI already sees the handler's count.
#[test]
fn halt_waits_for_the_timer_interrupt() {
    const HANDLER: u32 = 18;
    const LIT: u32 = 32;
    let mut code = timer_irq_prologue(HANDLER, LIT);
    code.extend_from_slice(&[
        0xE3A0_0001, // 9  mov r0, #1
        0xE1C2_00B8, // 10 strh r0, [r2, #8]   ; IME = 1
        0xEF02_0000, // 11 swi 0x020000 (Halt)
        0xE1A0_600B, // 12 mov r6, r11
        0xE3A0_0000, // 13 mov r0, #0
        0xE584_0100, // 14 str r0, [r4, #0x100] ; stop timer 0
        0xE1C2_00B8, // 15 strh r0, [r2, #8]    ; IME = 0
        0xEAFF_FFFE, // 16 b .
        NOP,         // 17
    ]);
    code.extend(flag_setting_handler(false)); // 18..=31
    code.push(TIMER0_START_IRQ); // 32
    let mut gba = machine(&code);
    let (s, halted) = run_counting_halts(&mut gba);
    assert!(halted > 0);
    assert_eq!(s.regs[6], 1, "the handler ran right after the SWI returned");
}

/// jsmolka `bios.asm` tests 1-4, with a timer interrupt instead of the VBlank interrupt that
/// test 3 needs (the PPU arrives in phase G6). The values are those `bios.asm` expects at the
/// latch addresses GBATEK names: [DC+8] after boot, [188+8] after a SWI, [134+8] during an
/// IRQ and [13C+8] after it.
#[test]
fn bios_latch_values_after_boot_swi_and_during_and_after_an_irq() {
    const HANDLER: u32 = 24;
    const LIT: u32 = 34;
    let mut gba = machine(&[
        0xE3A0_0000,             // 0  mov r0, #0
        0xE590_9000,             // 1  ldr r9, [r0]          ; after boot
        0xEF08_0000,             // 2  swi 0x080000 (Sqrt(0) = 0)
        0xE590_A000,             // 3  ldr r10, [r0]         ; after SWI
        0xE3A0_4301,             // 4  mov r4, #0x04000000
        0xE244_1004,             // 5  sub r1, r4, #4
        adr(0, 6, HANDLER),      // 6  adr r0, handler
        0xE581_0000,             // 7  str r0, [r1]
        0xE284_2C02,             // 8  add r2, r4, #0x200
        0xE3A0_0008,             // 9  mov r0, #8
        0xE1C2_00B0,             // 10 strh r0, [r2]         ; IE = timer 0
        0xE3A0_0001,             // 11 mov r0, #1
        0xE1C2_00B8,             // 12 strh r0, [r2, #8]     ; IME = 1
        ldr_literal(0, 13, LIT), // 13 ldr r0, =0x00C0FF00
        0xE584_0100,             // 14 str r0, [r4, #0x100]
        0xE35B_0000,             // 15 wait: cmp r11, #0
        0x0AFF_FFFD,             // 16 beq wait
        0xE3A0_0000,             // 17 mov r0, #0
        0xE1C2_00B8,             // 18 strh r0, [r2, #8]     ; IME = 0
        0xE584_0100,             // 19 str r0, [r4, #0x100]  ; stop timer 0
        0xE590_8000,             // 20 ldr r8, [r0]          ; after the IRQ
        0xE3A0_1403,             // 21 mov r1, #0x03000000
        0xE591_7000,             // 22 ldr r7, [r1]          ; read inside the IRQ
        0xEAFF_FFFE,             // 23 b .
        0xE3A0_0000,             // 24 handler: mov r0, #0
        0xE590_1000,             // 25 ldr r1, [r0]
        0xE3A0_0403,             // 26 mov r0, #0x03000000
        0xE580_1000,             // 27 str r1, [r0]
        0xE3A0_0301,             // 28 mov r0, #0x04000000
        0xE280_2C02,             // 29 add r2, r0, #0x200
        0xE3A0_1008,             // 30 mov r1, #8
        0xE1C2_10B2,             // 31 strh r1, [r2, #2]     ; acknowledge
        0xE28B_B001,             // 32 add r11, r11, #1
        0xE12F_FF1E,             // 33 bx lr
        TIMER0_START_IRQ,        // 34
    ]);
    let s = run_to_idle(&mut gba);
    assert_eq!(s.regs[9], 0xE129_F000, "after boot (bios.asm t001)");
    assert_eq!(s.regs[10], 0xE3A0_2004, "after SWI (t002)");
    assert_eq!(s.regs[7], 0xE25E_F004, "during IRQ (t003)");
    assert_eq!(s.regs[8], 0xE55E_C002, "after IRQ (t004)");
}

/// SoftReset (GBATEK): reads the flag at 0x3007FFA (non-zero: restart at 0x02000000), clears
/// 0x3007E00-0x3007FFF, zeroes r0-r12, resets the stacks and enters System mode.
#[test]
fn soft_reset_restarts_in_ewram_with_cleared_state() {
    let mut gba = machine(&[
        ldr_literal(0, 0, 14), // 0  ldr r0, =mov r5,#0x77
        0xE3A0_1402,           // 1  mov r1, #0x02000000
        0xE581_0000,           // 2  str r0, [r1]
        ldr_literal(0, 3, 15), // 3  ldr r0, =b .
        0xE581_0004,           // 4  str r0, [r1, #4]
        ldr_literal(1, 5, 16), // 5  ldr r1, =0x03007E10
        0xE3A0_00AB,           // 6  mov r0, #0xAB
        0xE581_0000,           // 7  str r0, [r1]
        ldr_literal(1, 8, 17), // 8  ldr r1, =0x03007FFA
        0xE3A0_0001,           // 9  mov r0, #1
        0xE5C1_0000,           // 10 strb r0, [r1]        ; re-entry flag: EWRAM
        0xE3A0_6005,           // 11 mov r6, #5
        0xEF00_0000,           // 12 swi 0 (SoftReset)
        0xEAFF_FFFE,           // 13 b . (not reached)
        0xE3A0_5077,           // 14
        0xEAFF_FFFE,           // 15
        0x0300_7E10,           // 16
        0x0300_7FFA,           // 17
    ]);
    let s = run_to_idle(&mut gba);
    assert_eq!(s.regs[15], 0x0200_0004, "restarted in EWRAM");
    assert_eq!(s.regs[5], 0x77);
    assert_eq!(s.regs[6], 0, "registers zeroed");
    assert_eq!(s.regs[13], SP_USER);
    assert_eq!(s.cpsr & MODE_MASK, MODE_SYSTEM);
    assert_eq!(gba.peek32(0x0300_7E10), 0, "BIOS RAM area cleared");
    assert_eq!(gba.peek32(0x0300_7FF8), 0, "including the flag");
    assert_eq!(gba.peek32(0), 0xE129_F000, "latch as after boot");
}

#[test]
fn unimplemented_swis_warn_once_and_return() {
    let mut gba = machine(&[
        0xEF1A_0000, // swi 0x1A0000 (SoundDriverInit)
        0xEF1A_0000, // again
        0xEF40_0000, // swi 0x400000 (invalid)
        0xE3A0_7007, // mov r7, #7
        0xEAFF_FFFE, // b .
    ]);
    let s = run_to_idle(&mut gba);
    assert_eq!(s.regs[7], 7, "execution continued");
    let w = gba.take_warnings();
    assert_eq!(w.iter().filter(|m| m.contains("SWI 0x1A")).count(), 1);
    assert_eq!(w.iter().filter(|m| m.contains("SWI 0x40")).count(), 1);
}
