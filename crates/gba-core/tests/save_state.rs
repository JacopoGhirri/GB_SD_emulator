//! Whole-machine save states (phase G11). The design follows `gb-core/tests/save_state.rs`.
//!
//! Three hand-assembled stress programs loop forever and keep hidden state busy:
//! - **system**: four timers (one cascaded, one with its IRQ masked but pending), HBlank, VBlank
//!   and VCount IRQs through the BIOS handler into a user handler, HALT and VBlankIntrWait,
//!   an immediate DMA3 copy with an IRQ, an HBlank DMA0 scrolling BG0 line by line, a VBlank
//!   DMA2 rewriting OAM, DMA1 feeding FIFO A from timer 0, PSG channel 1 with sweep and
//!   envelope, channels 2-4, mode 1 with an affine BG2 whose reference point moves mid-frame,
//!   random sprites, a moving window, alpha blending and mosaic, BIOS and open-bus reads, and
//!   SWI Div while A is held (the "other" machine of a round trip holds it);
//! - **flash**: a Flash 128 K command loop (program byte, bank switch, ID mode, sector erase)
//!   interleaved with real-time-clock transfers over the GPIO port (date/time read, time write);
//! - **eeprom**: an EEPROM write / poll / read loop; the read request and the answer go bit by
//!   bit through the CPU.
//!
//! Each is saved at awkward moments, loaded into a console that was doing something else, and
//! must (a) re-save to identical bytes and (b) run on exactly like the uninterrupted machine:
//! picture, audio, PC and cycle count each frame for 150 frames, and the final state bytes.
//! Dense scans save at 1,500 consecutive instruction boundaries; error tests check damaged,
//! foreign and fuzzed states never panic and never change the machine.

mod common;

use common::asm::{Asm, RomBuilder, COND_NE};
use gba_core::{state, Bios, Cartridge, Gba, GbaConfig, Keys, StateError};
use std::thread;

// ---- I/O addresses and values (GBATEK "GBA I/O Map") ----
const IO: u32 = 0x0400_0000;
const PALETTE: u32 = 0x0500_0000;
const VRAM: u32 = 0x0600_0000;
const OAM: u32 = 0x0700_0000;
const EWRAM: u32 = 0x0200_0000;
const IWRAM: u32 = 0x0300_0000;
const SRAM: u32 = 0x0E00_0000;
const EEPROM: u32 = 0x0D00_0000;
const GPIO_DATA: u32 = 0x0800_00C4;
const DISPSTAT: u32 = 0x0400_0004;
const TM2CNT_L: u32 = 0x0400_0108;
const DMA3SAD: u32 = 0x0400_00D4;
/// IWRAM words the system program's IRQ handler maintains.
const IRQ_COUNT: u32 = IWRAM;
const IRQ_SOURCES: u32 = IWRAM + 4;
/// Loop counter mirror written by every program each iteration.
const LOOP_COUNT: u32 = IWRAM + 8;
/// Timer 2 reload (prescaler 64): 256 ticks per overflow.
const TM2_RELOAD: u16 = 0xFF00;

/// Instructions of interest, by ROM address.
#[derive(Default, Clone, Copy)]
struct Labels {
    /// The instruction right after the write that starts the immediate DMA3.
    after_dma_start: u32,
    /// Inside a flash command sequence (after the first unlock write).
    mid_flash: u32,
    /// Between the flash's "enter ID mode" and "exit ID mode" commands.
    in_flash_id_mode: u32,
    /// Inside an RTC read, after a few data bits.
    mid_rtc: u32,
    /// Inside the CPU's bit-by-bit EEPROM answer read.
    mid_eeprom: u32,
    /// Inside the CPU's bit-by-bit EEPROM read request.
    mid_eeprom_request: u32,
}

/// Deterministic noise (xorshift32) for tiles, maps, palettes, OAM and sound samples.
fn noise(len: usize, mut seed: u32) -> Vec<u8> {
    (0..len)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u8
        })
        .collect()
}

/// `mov r4, #0x04000000`.
const MOV_R4_IO: u32 = 0xE3A0_4301;

/// Program start: `b setup` around a user IRQ handler that acknowledges IF, ORs the bits into
/// the BIOS flags (0x03007FF8, through the mirror 0x03FFFFF8, as IntrWait needs), and counts
/// calls and sources in IWRAM. Returns the index of the forward branch to patch.
fn prologue_with_handler(a: &mut Asm) -> usize {
    let skip = a.branch_forward(0xE);
    a.raw(0xE3A0_3301) // mov r3, #0x04000000
        .raw(0xE283_2C02) // add r2, r3, #0x200
        .ldrh_off(1, 2, 2) // IF
        .strh(1, 2, 2) // acknowledge
        .raw(0xE153_C0B8) // ldrh r12, [r3, #-8]  ; BIOS flags
        .orr_reg(12, 12, 1)
        .raw(0xE143_C0B8) // strh r12, [r3, #-8]
        .raw(0xE3A0_3403) // mov r3, #0x03000000
        .ldr(12, 3, 0)
        .add(12, 12, 1)
        .str(12, 3, 0)
        .ldr(12, 3, 4)
        .orr_reg(12, 12, 1)
        .str(12, 3, 4)
        .bx_lr();
    skip
}

fn copy_words(a: &mut Asm, data_off: u32, dst: u32, words: u32) {
    a.dma3_copy(data_off, dst, words, false);
}

/// The system program (see the module comment).
fn system_program() -> (Vec<u8>, Labels) {
    let mut a = Asm::new();
    let mut labels = Labels::default();
    let blob = a.data(&noise(4096, 0x1234_5678));
    let samples = a.data(&noise(16384, 0x0BAD_F00D));
    let skip = prologue_with_handler(&mut a);
    a.patch_here(skip);
    // Install the handler: [0x03007FFC] via the mirror 0x03FFFFFC.
    a.ldr_const(0, Asm::addr_of(1))
        .raw(MOV_R4_IO)
        .raw(0xE244_1004) // sub r1, r4, #4
        .str(0, 1, 0);
    // WAITCNT as commercial games set it, prefetch buffer on (phase G12): every save point then
    // also carries the buffer's state.
    a.store16(IO + 0x204, 0x4317);
    // Video memory: noise everywhere, then registers.
    for dst in [
        VRAM,
        VRAM + 0x4000,
        VRAM + 0x8000,
        VRAM + 0xC000,
        VRAM + 0x1_0000,
        EWRAM,
    ] {
        copy_words(&mut a, blob, dst, 1024);
    }
    copy_words(&mut a, blob, PALETTE, 256);
    copy_words(&mut a, blob, OAM, 256);
    // Mode 1, BG0 + BG2 + OBJ (1D) + window 0.
    a.store16(IO, 0x0001 | 0x0040 | 0x0100 | 0x0400 | 0x1000 | 0x2000);
    a.store16(IO + 0x08, 8 << 8 | 1); // BG0CNT: screen block 8, priority 1
    a.store16(IO + 0x0C, 0x2000 | 24 << 8 | 0x0040 | 2 << 2); // BG2CNT: wrap, mosaic
    a.store16(IO + 0x20, 0x0100); // BG2PA
    a.store16(IO + 0x22, 0x0020); // BG2PB
    a.store16(IO + 0x24, 0xFFE0); // BG2PC
    a.store16(IO + 0x26, 0x0100); // BG2PD
    a.store16(IO + 0x44, 30 << 8 | 130); // WIN0V
    a.store16(IO + 0x48, 0x003F); // WININ
    a.store16(IO + 0x4A, 0x001F); // WINOUT: no effects outside
    a.store16(IO + 0x4C, 0x1111); // MOSAIC
    a.store16(IO + 0x50, 0x2441); // BLDCNT: alpha, BG0 over BG2/backdrop

    // Sound: master on, all four PSG channels both sides at volume 7, PSG 100 %, FIFO A 100 %
    // both sides, FIFO reset.
    a.store16(IO + 0x84, 0x0080);
    a.store16(IO + 0x80, 0xFF77);
    a.store16(IO + 0x82, 0x0B06);
    a.store16(IO + 0x60, 0x002A); // SOUND1CNT_L: sweep time 2, decrease, shift 2
    a.store16(IO + 0x62, 0xF380); // envelope 15, decreasing, duty 50 %
    a.store16(IO + 0x64, 0x8600); // trigger
    a.store16(IO + 0x68, 0xF040); // channel 2: volume 15, duty 25 %
    a.store16(IO + 0x6C, 0x8700);
    // Channel 3: two banks of digits (64-digit mode), full volume. The CPU reaches the bank
    // that is *not* selected for playback (GBATEK "SOUND3CNT_L"), so select bank 1 to fill
    // bank 0 and the other way round. Channel 4: noise, decaying envelope.
    for (select, seed) in [(0x0040, 0x9E3D_7B21_u32), (0x0000, 0x5A17_C3E9)] {
        a.store16(IO + 0x70, select);
        for i in 0..4 {
            a.store32(IO + 0x90 + 4 * i, seed.rotate_left(8 * i));
        }
    }
    a.store16(IO + 0x70, 0x00A0); // DAC on, 64 digits, playback from bank 0
    a.store16(IO + 0x72, 0x2000);
    a.store16(IO + 0x74, 0x8400);
    a.store16(IO + 0x78, 0xF200); // SOUND4CNT_L: volume 15, decreasing, step 2
    a.store16(IO + 0x7C, 0x8023); // SOUND4CNT_H: trigger, shift 2, ratio 3
                                  // DMA1: FIFO A from the sample noise (special timing, repeat, 32-bit).
    a.ldr_const(11, IO + 0xBC);
    a.ldr_data(12, samples).str(12, 11, 0);
    a.ldr_const(12, IO + 0xA0).str(12, 11, 4);
    a.ldr_const(12, 0xB600_0004).str(12, 11, 8);
    // DMA0: HBlank, repeat, 16-bit, EWRAM -> BG0HOFS (fixed destination), one unit per line.
    a.store32(IO + 0xB0, EWRAM);
    a.store32(IO + 0xB4, IO + 0x10);
    a.store32(IO + 0xB8, 0xA240_0001);
    // DMA2: VBlank, repeat, 32-bit, EWRAM -> OAM (destination reloads), 8 words.
    a.store32(IO + 0xC8, EWRAM + 0x800);
    a.store32(IO + 0xCC, OAM);
    a.store32(IO + 0xD0, 0x9660_0008);
    // Timers: 1 cascades from 0, 2 at F/64, 3 at F/256, 0 at F/1 (FIFO A clock, IRQ masked).
    a.store32(IO + 0x104, 0x00C4_FFF0);
    a.store32(IO + 0x108, 0x00C1_0000 | u32::from(TM2_RELOAD));
    a.store32(IO + 0x10C, 0x00C2_FFF0);
    a.store32(IO + 0x100, 0x00C0_FE00);
    // Interrupts: VBlank, HBlank, VCount (line 100), timers 1-3, DMA3. Timer 0 stays masked.
    a.store16(DISPSTAT, 100 << 8 | 0x38);
    a.store16(IO + 0x200, 0x0877);
    a.store16(IO + 0x208, 1);
    // Loop registers: r5 = IO + 0x100, r6 = DMA3SAD, r7 = source, r8 = destination.
    a.raw(MOV_R4_IO).raw(0xE284_5C01); // add r5, r4, #0x100
    a.ldr_const(6, DMA3SAD);
    a.ldr_const(7, EWRAM + 0x1000);
    a.ldr_const(8, EWRAM + 0x1_0000);
    a.ldr_const(10, LOOP_COUNT);
    let top = a.here();
    a.add(9, 9, 1).str(9, 10, 0);
    a.lsl(0, 9, 6).str(0, 4, 0x28); // BG2X moves: the affine reference point changes mid-frame
    a.strh(9, 4, 0x40); // WIN0H
    a.strh(9, 4, 0x52); // BLDALPHA
    a.str(7, 6, 0).str(8, 6, 4);
    a.ldr_const(0, 0xC400_0200).str(0, 6, 8); // immediate, IRQ, 32-bit, 512 words
    labels.after_dma_start = Asm::addr_of(a.here());
    a.nop();
    a.raw(0xE319_003F); // tst r9, #63
    let no_retrigger = a.branch_forward(COND_NE);
    a.ldr_const(0, 0x8600).strh(0, 4, 0x64); // retrigger channel 1 (sweep restarts)
    a.patch_here(no_retrigger);
    a.raw(0xE319_0007); // tst r9, #7
    let no_halt = a.branch_forward(COND_NE);
    a.mov(0, 0).raw(0xE5C4_0301); // strb r0, [r4, #0x301] ; HALTCNT
    a.patch_here(no_halt);
    a.raw(0xE319_001F); // tst r9, #31
    let no_wait = a.branch_forward(COND_NE);
    a.swi(0x05); // VBlankIntrWait
    a.raw(MOV_R4_IO); // the SWI may change r0-r3 only, but be explicit about r4
    a.patch_here(no_wait);
    a.strh(9, 5, 0x0C); // TM3CNT_L: a new reload value while it runs
    a.raw(0xE319_000F); // tst r9, #15 : channel 4 restarts (LFSR reset, envelope)
    let no_noise = a.branch_forward(COND_NE);
    a.ldr_const(0, 0x8023).strh(0, 4, 0x7C);
    a.patch_here(no_noise);
    // Reads whose values come from hidden latches: BIOS memory from outside the BIOS (the last
    // BIOS opcode fetched) and an unmapped address (open bus).
    a.mov(0, 0).ldr(1, 0, 0).str(1, 10, 4);
    a.raw(0xE3A0_0201).ldr(1, 0, 0).str(1, 10, 8); // mov r0, #0x10000000
                                                   // With A held (only the "other" machine in the round-trip tests holds it), call SWI Div:
                                                   // a different path through the BIOS, so that machine's history really differs.
                                                   // It also writes IE (no DMA3 IRQ) and KEYCNT (B selected) differently, and the normal path
                                                   // writes them back, so the two machines differ in those registers at the moment of a load.
    a.ldrh_off(0, 5, 0x30).tst(0, 1); // KEYINPUT bit 0 = A, 0 when pressed
    let a_released = a.branch_forward(COND_NE);
    a.mov(0, 100).mov(1, 7).swi(0x06);
    a.raw(0xE284_2C02); // add r2, r4, #0x200
    a.ldr_const(0, 0x0077).strh(0, 2, 0); // IE without DMA3
    a.mov(0, 2).strh(0, 5, 0x32); // KEYCNT = B (no IRQ)
    let to_end = a.branch_forward(0xE);
    a.patch_here(a_released);
    a.raw(0xE284_2C02); // add r2, r4, #0x200
    a.ldr_const(0, 0x0877).strh(0, 2, 0); // IE as set up
    a.mov(0, 0).strh(0, 5, 0x32); // KEYCNT = 0
    a.patch_here(to_end);
    a.b(top);
    (RomBuilder::new().title("SYSTEM").program(a).build(), labels)
}

/// GPIO pins: SCK = bit 0, SIO = bit 1, CS = bit 2.
const SCK: u32 = 1;
const SIO: u32 = 2;
const CS: u32 = 4;

/// Bit-banging helpers for the RTC (as `tests/rtc.rs`); r7 = GPIO data address, r8 = EWRAM
/// sample pointer.
fn rtc_pins(a: &mut Asm, value: u32) {
    a.mov(0, value).strh(0, 7, 0);
}

fn rtc_bit_out(a: &mut Asm, bit: bool) {
    let sio = if bit { SIO } else { 0 };
    rtc_pins(a, CS | sio);
    rtc_pins(a, CS | SCK | sio);
}

fn rtc_begin(a: &mut Asm, command: u8) {
    rtc_pins(a, SCK);
    rtc_pins(a, SCK | CS);
    for i in (0..8).rev() {
        rtc_bit_out(a, command >> i & 1 != 0);
    }
}

/// The flash + RTC program.
fn flash_program() -> (Vec<u8>, Labels) {
    let mut a = Asm::new();
    let mut labels = Labels::default();
    a.data(b"FLASH1M_V103\0");
    a.raw(MOV_R4_IO);
    // Sound: channel 2 square, so the audio is not silent.
    a.store16(IO + 0x84, 0x0080);
    a.store16(IO + 0x80, 0x2277);
    a.store16(IO + 0x82, 0x0002);
    a.store16(IO + 0x68, 0xF080);
    a.store16(IO + 0x6C, 0x8600);
    // GPIO readable, all three pins output.
    a.store16(GPIO_DATA + 4, 1);
    a.store16(GPIO_DATA + 2, (SCK | SIO | CS) as u16);
    a.raw(0xE3A0_7408).raw(0xE387_70C4); // mov r7, #0x08000000; orr r7, r7, #0xC4
    a.ldr_const(4, SRAM);
    a.ldr_const(5, SRAM + 0x5555);
    a.ldr_const(6, SRAM + 0x2AAA);
    a.ldr_const(10, PALETTE);
    let top = a.here();
    a.add(9, 9, 1).strh(9, 10, 0); // backdrop colour = counter
    a.ldr_const(0, LOOP_COUNT).str(9, 0, 0);
    // Program one byte: AA -> 5555, 55 -> 2AAA, A0 -> 5555, data -> address.
    let unlock = |a: &mut Asm, command: u32| {
        a.mov(0, 0xAA).strb(0, 5, 0);
        a.mov(0, 0x55).strb(0, 6, 0);
        a.mov(0, command).strb(0, 5, 0);
    };
    a.mov(0, 0xAA).strb(0, 5, 0);
    labels.mid_flash = Asm::addr_of(a.here());
    a.mov(0, 0x55).strb(0, 6, 0);
    a.mov(0, 0xA0).strb(0, 5, 0);
    a.and(1, 9, 0xFF).strb_reg(9, 4, 1);
    a.ldrb_reg(2, 4, 1); // read back
    a.raw(0xE319_000F); // tst r9, #15 : bank switch
    let no_bank = a.branch_forward(COND_NE);
    unlock(&mut a, 0xB0);
    a.lsr(0, 9, 4).and(0, 0, 1).strb(0, 4, 0);
    a.patch_here(no_bank);
    a.raw(0xE319_001F); // tst r9, #31 : ID mode in and out
    let no_id = a.branch_forward(COND_NE);
    unlock(&mut a, 0x90);
    labels.in_flash_id_mode = Asm::addr_of(a.here());
    a.ldrb(2, 4, 0).ldrb(3, 4, 1);
    unlock(&mut a, 0xF0);
    a.patch_here(no_id);
    a.raw(0xE319_003F); // tst r9, #63 : erase sector 1
    let no_erase = a.branch_forward(COND_NE);
    unlock(&mut a, 0x80);
    a.mov(0, 0xAA).strb(0, 5, 0);
    a.mov(0, 0x55).strb(0, 6, 0);
    a.raw(0xE284_1A01); // add r1, r4, #0x1000 (sector 1)
    a.mov(0, 0x30).strb(0, 1, 0);
    a.patch_here(no_erase);
    // RTC: read the date and time (7 bytes), storing every SIO sample to EWRAM.
    a.ldr_const(8, EWRAM);
    rtc_begin(&mut a, 0x60 | 2 << 1 | 1);
    rtc_pins(&mut a, SCK | CS); // keep CS high
    a.mov(0, SCK | CS).strh(0, 7, 2); // direction: SIO in
    for bit in 0..56 {
        if bit == 20 {
            labels.mid_rtc = Asm::addr_of(a.here());
        }
        rtc_pins(&mut a, CS);
        rtc_pins(&mut a, CS | SCK);
        a.ldrh(0, 7).strh_post2(0, 8);
    }
    a.mov(0, SCK | SIO | CS).strh(0, 7, 2);
    rtc_pins(&mut a, SCK);
    // Every 64 iterations: write the time (3 bytes: hours, minutes, seconds = counter bits).
    a.raw(0xE319_003F);
    let no_time = a.branch_forward(COND_NE);
    rtc_begin(&mut a, 0x60 | 3 << 1);
    for byte in [0x12u8, 0x34, 0x00] {
        for i in 0..8 {
            rtc_bit_out(&mut a, byte >> i & 1 != 0);
        }
    }
    rtc_pins(&mut a, SCK);
    a.patch_here(no_time);
    a.b(top);
    (RomBuilder::new().title("FLASH").program(a).build(), labels)
}

/// The EEPROM program: write block 0 or 1 by DMA, poll, then request a read of block 1 and read
/// the 68 answer bits with the CPU.
fn eeprom_program() -> (Vec<u8>, Labels) {
    fn bits(value: u64, n: u32) -> Vec<u16> {
        (0..n).rev().map(|i| ((value >> i) & 1) as u16).collect()
    }
    fn as_bytes(h: &[u16]) -> Vec<u8> {
        h.iter().flat_map(|x| x.to_le_bytes()).collect()
    }
    let mut a = Asm::new();
    let mut labels = Labels::default();
    a.data(b"EEPROM_V124\0");
    let mut tables = Vec::new();
    for block in 0..2u64 {
        let mut w = vec![1, 0];
        w.extend(bits(block, 6));
        w.extend(bits(0x0123_4567_89AB_CDEF ^ block, 64));
        w.push(0);
        tables.push(a.data(&as_bytes(&w)));
    }
    let mut r = vec![1, 1];
    r.extend(bits(1, 6));
    r.push(0);
    a.raw(MOV_R4_IO);
    a.store16(IO + 0x84, 0x0080);
    a.store16(IO + 0x80, 0x2277);
    a.store16(IO + 0x82, 0x0002);
    a.store16(IO + 0x68, 0xF0C0);
    a.store16(IO + 0x6C, 0x8500);
    a.ldr_const(6, DMA3SAD);
    a.ldr_const(3, EEPROM);
    a.ldr_const(10, PALETTE);
    let top = a.here();
    a.add(9, 9, 1).strh(9, 10, 0);
    a.ldr_const(0, LOOP_COUNT).str(9, 0, 0);
    // Write request: table 0 or 1 by the counter's low bit.
    a.raw(0xE319_0001); // tst r9, #1
    a.ldr_data(1, tables[0]);
    a.ldr_data(1, tables[1]).cond_last(COND_NE);
    a.str(1, 6, 0).str(3, 6, 4);
    a.ldr_const(1, 0x8000_0000 | 73).str(1, 6, 8);
    a.nop();
    let poll = a.here();
    a.ldrh(2, 3).tst(2, 1).beq(poll);
    // Read request for block 1 written bit by bit by the CPU (so a save can land mid-request),
    // then the answer read bit by bit.
    for (i, bit) in r.iter().enumerate() {
        if i == 5 {
            labels.mid_eeprom_request = Asm::addr_of(a.here());
        }
        a.mov(0, u32::from(*bit)).strh(0, 3, 0);
    }
    a.ldr_const(8, EWRAM).mov(1, 68);
    let bit_loop = a.here();
    labels.mid_eeprom = Asm::addr_of(a.here());
    a.ldrh(0, 3).strh_post2(0, 8);
    a.subs(1, 1, 1).bne(bit_loop);
    a.b(top);
    (RomBuilder::new().title("EEPROM").program(a).build(), labels)
}

fn make(rom: &[u8]) -> Gba {
    Gba::new(
        Cartridge::from_bytes(rom.to_vec()).unwrap(),
        GbaConfig::default(),
    )
}

/// A machine that has run a few frames, so every subsystem is up.
fn warmed_up(rom: &[u8]) -> Gba {
    let mut gba = make(rom);
    for _ in 0..4 {
        gba.run_frame();
    }
    gba
}

/// What one frame produced.
#[derive(Debug, PartialEq, Eq)]
struct FrameTrace {
    picture: u64,
    audio: u64,
    pc: u32,
    cycles: u64,
}

fn run_frames(gba: &mut Gba, frames: usize) -> Vec<FrameTrace> {
    let mut out = Vec::with_capacity(frames);
    let mut audio = Vec::new();
    for _ in 0..frames {
        gba.run_frame();
        audio.clear();
        gba.drain_audio(&mut audio);
        let bytes: Vec<u8> = audio.iter().flat_map(|s| s.to_le_bytes()).collect();
        out.push(FrameTrace {
            picture: gba.framebuffer_hash(),
            audio: state::checksum(&bytes),
            pc: gba.cpu_snapshot().regs[15],
            cycles: gba.cycles(),
        });
    }
    out
}

const FRAMES: usize = 150;

/// Save `a`, load into a fresh machine that ran differently, and compare the futures.
fn assert_round_trip(rom: &[u8], a: &mut Gba, what: &str) {
    // The mixer catches up lazily: a drain right after the save also mixes the samples between
    // the last mix tick and the save point, which are state. Queued samples from before are
    // output, not state, so drain those first.
    a.drain_audio(&mut Vec::new());
    let saved = a.save_state();
    let mut a_tail = Vec::new();
    a.drain_audio(&mut a_tail);

    let mut b = make(rom);
    b.set_keys(Keys(Keys::A | Keys::START));
    for _ in 0..7 {
        b.run_frame();
    }
    b.set_keys(Keys::default());
    b.load_state(&saved)
        .unwrap_or_else(|e| panic!("{what}: load failed: {e}"));
    assert!(b.save_state() == saved, "{what}: re-saved bytes differ");
    // Nothing from b's earlier life (seven frames, never drained) is left in the queue: what
    // comes out is exactly what the original machine had pending at the save point.
    let mut b_tail = Vec::new();
    b.drain_audio(&mut b_tail);
    assert!(
        b_tail == a_tail,
        "{what}: audio right after the load differs"
    );

    let ta = run_frames(a, FRAMES);
    let tb = run_frames(&mut b, FRAMES);
    if let Some(i) = (0..FRAMES).find(|&i| ta[i] != tb[i]) {
        panic!(
            "{what}: frame {i} differs after loading: {:?} vs {:?}",
            ta[i], tb[i]
        );
    }
    assert!(
        a.save_state() == b.save_state(),
        "{what}: final states differ"
    );
    let pictures: std::collections::HashSet<u64> = ta.iter().map(|t| t.picture).collect();
    let sounds: std::collections::HashSet<u64> = ta.iter().map(|t| t.audio).collect();
    assert!(pictures.len() > 3, "{what}: the picture barely changes");
    assert!(sounds.len() > 3, "{what}: the audio barely changes");
}

/// Step until `cond` holds (at most 3 million instructions).
fn step_until(gba: &mut Gba, what: &str, cond: impl Fn(&Gba) -> bool) {
    for _ in 0..3_000_000 {
        if cond(gba) {
            return;
        }
        gba.step();
    }
    panic!("{what}: condition never reached");
}

fn pc(gba: &Gba) -> u32 {
    gba.cpu_snapshot().regs[15]
}

// ---- Scenarios: the system program ----

#[test]
fn system_at_a_frame_boundary() {
    let (rom, _) = system_program();
    let mut gba = warmed_up(&rom);
    assert_round_trip(&rom, &mut gba, "frame boundary");
}

#[test]
fn system_mid_frame_at_arbitrary_instruction_counts() {
    let (rom, _) = system_program();
    for n in [1, 17, 1234, 9999] {
        let mut gba = warmed_up(&rom);
        for _ in 0..n {
            gba.step();
        }
        assert_round_trip(&rom, &mut gba, &format!("+{n} instructions"));
    }
}

#[test]
fn system_right_after_the_dma_start_write() {
    let (rom, l) = system_program();
    let mut gba = warmed_up(&rom);
    step_until(&mut gba, "DMA3 enabled", |g| {
        pc(g) == l.after_dma_start && g.dma_pending()
    });
    assert_round_trip(&rom, &mut gba, "DMA3 enabled, not yet run");
}

#[test]
fn system_with_an_hblank_dma_triggered() {
    let (rom, l) = system_program();
    let mut gba = warmed_up(&rom);
    for skip in [0, 3] {
        for _ in 0..=skip {
            gba.step();
            step_until(&mut gba, "HBlank DMA", |g| {
                g.dma_pending() && pc(g) != l.after_dma_start && g.peek32(DISPSTAT) & 2 != 0
            });
        }
        assert_round_trip(&rom, &mut gba, &format!("HBlank DMA pending ({skip})"));
    }
}

#[test]
fn system_right_after_a_timer_reload() {
    let (rom, _) = system_program();
    let mut gba = warmed_up(&rom);
    step_until(&mut gba, "timer 2 running", |g| {
        g.peek32(TM2CNT_L) as u16 != TM2_RELOAD
    });
    step_until(&mut gba, "timer 2 reloaded", |g| {
        g.peek32(TM2CNT_L) as u16 == TM2_RELOAD
    });
    assert_round_trip(&rom, &mut gba, "timer reload");
}

#[test]
fn system_while_halted() {
    let (rom, _) = system_program();
    let mut gba = warmed_up(&rom);
    step_until(&mut gba, "halted", |g| g.halted());
    assert_round_trip(&rom, &mut gba, "halted");
}

// ---- Scenarios: flash, RTC, EEPROM ----

#[test]
fn flash_mid_command_sequence() {
    let (rom, l) = flash_program();
    let mut gba = warmed_up(&rom);
    step_until(&mut gba, "flash unlock", |g| pc(g) == l.mid_flash);
    assert_round_trip(&rom, &mut gba, "flash mid-sequence");
}

#[test]
fn flash_in_id_mode() {
    let (rom, l) = flash_program();
    let mut gba = warmed_up(&rom);
    step_until(&mut gba, "flash ID mode", |g| pc(g) == l.in_flash_id_mode);
    assert_round_trip(&rom, &mut gba, "flash ID mode");
}

#[test]
fn flash_at_a_frame_boundary_and_mid_frame() {
    let (rom, _) = flash_program();
    let mut gba = warmed_up(&rom);
    assert_round_trip(&rom, &mut gba, "flash frame boundary");
    for _ in 0..4321 {
        gba.step();
    }
    assert_round_trip(&rom, &mut gba, "flash mid-frame");
}

#[test]
fn rtc_mid_transfer() {
    let (rom, l) = flash_program();
    let mut gba = warmed_up(&rom);
    step_until(&mut gba, "RTC read", |g| pc(g) == l.mid_rtc);
    assert_round_trip(&rom, &mut gba, "RTC mid-transfer");
}

#[test]
fn eeprom_mid_answer() {
    let (rom, l) = eeprom_program();
    let mut gba = warmed_up(&rom);
    step_until(&mut gba, "EEPROM answer", |g| pc(g) == l.mid_eeprom);
    for _ in 0..37 {
        gba.step();
    }
    assert_round_trip(&rom, &mut gba, "EEPROM mid-answer");
}

#[test]
fn eeprom_mid_request() {
    let (rom, l) = eeprom_program();
    let mut gba = warmed_up(&rom);
    step_until(&mut gba, "EEPROM request", |g| {
        pc(g) == l.mid_eeprom_request
    });
    assert_round_trip(&rom, &mut gba, "EEPROM mid-request");
}

#[test]
fn eeprom_at_a_frame_boundary() {
    let (rom, _) = eeprom_program();
    let mut gba = warmed_up(&rom);
    assert_round_trip(&rom, &mut gba, "EEPROM frame boundary");
}

#[test]
fn the_test_programs_really_exercise_what_they_claim() {
    let (rom, _) = system_program();
    let mut gba = warmed_up(&rom);
    for _ in 0..30 {
        gba.run_frame();
    }
    assert!(gba.peek32(IRQ_COUNT) > 1000, "IRQs handled");
    // VBlank, HBlank, VCount, timers 1-3, DMA3 handled; timer 0 pending but masked shows too
    // (the handler acknowledges every IF bit it sees).
    assert_eq!(gba.peek32(IRQ_SOURCES) & 0x087F, 0x087F, "IRQ sources");
    assert!(gba.peek32(LOOP_COUNT) > 64, "main loop runs");

    let (rom, _) = flash_program();
    let mut gba = warmed_up(&rom);
    for _ in 0..30 {
        gba.run_frame();
    }
    let save = gba.save_data().expect("flash present");
    assert!(save.iter().any(|&b| b != 0xFF), "flash programmed");
    assert!(gba.peek32(LOOP_COUNT) > 64, "flash loop runs");
    // RTC samples: the date-time read returned some zero and some one bits.
    let samples: Vec<u32> = (0..56)
        .map(|i| (gba.peek32(EWRAM + (i & !1) * 2) >> (16 * (i & 1))) & SIO)
        .collect();
    assert!(
        samples.contains(&0) && samples.contains(&SIO),
        "RTC data read"
    );

    let (rom, _) = eeprom_program();
    let mut gba = warmed_up(&rom);
    for _ in 0..10 {
        gba.run_frame();
    }
    assert_eq!(gba.save_data().map(|d| d.len()), Some(512), "EEPROM sized");
    let value = (4..68).fold(0u64, |acc, i| {
        acc << 1 | u64::from((gba.peek32(EWRAM + (i & !1) * 2) >> (16 * (i & 1))) & 1)
    });
    assert_eq!(value, 0x0123_4567_89AB_CDEF ^ 1, "EEPROM block 1 read back");
}

// ---- Dense scans ----

/// Save at `saves` consecutive save points, load each into a reused machine and into a fresh
/// one, and compare the state bytes after a further 120 instructions on both.
///
/// Making the save points is sequential; checking them is independent, so (phase G12, test
/// time) they are made in batches and each batch is checked on several threads. Each thread
/// keeps its own reused machine for the whole scan, which still sees many different states
/// loaded one after another. A failed check panics its thread and the scope re-raises it.
fn dense_scan(rom: &[u8], saves: usize, what: &str) {
    let workers = thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(8);
    let mut reused: Vec<Gba> = (0..workers).map(|_| make(rom)).collect();
    let mut a = warmed_up(rom);
    let mut i = 0;
    while i < saves {
        // One batch: a few save points per worker (bounded memory, about 1 MB per state).
        let mut batch = Vec::new();
        while i < saves && batch.len() < 4 * workers {
            for _ in 0..1 + i % 5 {
                a.step();
            }
            batch.push((i, a.save_state()));
            i += 1;
        }
        thread::scope(|scope| {
            for (w, c) in reused.iter_mut().enumerate() {
                let batch = &batch;
                scope.spawn(move || {
                    for (i, saved) in batch.iter().skip(w).step_by(workers) {
                        c.load_state(saved)
                            .unwrap_or_else(|e| panic!("{what}: save point {i}: {e}"));
                        let mut a2 = make(rom);
                        a2.load_state(saved).unwrap();
                        for _ in 0..120 {
                            a2.step();
                            c.step();
                        }
                        assert!(
                            a2.save_state() == c.save_state(),
                            "{what}: save point {i} diverged"
                        );
                    }
                });
            }
        });
    }
}

#[test]
fn dense_scan_system() {
    let (rom, _) = system_program();
    dense_scan(&rom, 1500, "system");
}

#[test]
fn dense_scan_flash() {
    let (rom, _) = flash_program();
    dense_scan(&rom, 1500, "flash");
}

#[test]
fn dense_scan_eeprom() {
    let (rom, _) = eeprom_program();
    dense_scan(&rom, 1500, "eeprom");
}

// ---- Error handling ----

const HEADER: usize = 4 + 4 + 1 + 8 + 8 + 4 + 8;

fn sample() -> (Vec<u8>, Gba, Vec<u8>) {
    let (rom, _) = system_program();
    let mut gba = warmed_up(&rom);
    for _ in 0..333 {
        gba.step();
    }
    let s = gba.save_state();
    (rom, gba, s)
}

#[test]
fn saving_twice_gives_identical_bytes_of_the_expected_size() {
    let (_, gba, s) = sample();
    assert!(gba.save_state() == s);
    println!("state size: {} bytes", s.len());
    assert!(s.len() > 600_000 && s.len() < 900_000, "{} bytes", s.len());
}

#[test]
fn rejects_wrong_magic_version_bios_and_cartridge() {
    let (rom, mut gba, s) = sample();
    let before = gba.save_state();
    let mut bad = s.clone();
    bad[0] ^= 0xFF;
    assert_eq!(gba.load_state(&bad), Err(StateError::BadMagic));
    let mut bad = s.clone();
    bad[4] = 1; // version 1: phase G11's layout, before the prefetch buffer (G12)
    assert_eq!(gba.load_state(&bad), Err(StateError::UnsupportedVersion(1)));
    let mut bad = s.clone();
    bad[4] = 3; // a future layout
    assert_eq!(gba.load_state(&bad), Err(StateError::UnsupportedVersion(3)));

    // Another BIOS: the same cartridge with a (synthetic) BIOS image.
    let mut other_bios = Gba::new(
        Cartridge::from_bytes(rom.clone()).unwrap(),
        GbaConfig {
            bios: Bios::Image(vec![0; 16384]),
        },
    );
    assert_eq!(
        other_bios.load_state(&s),
        Err(StateError::WrongMachine("BIOS"))
    );
    // Another cartridge.
    let (flash, _) = flash_program();
    let mut other = make(&flash);
    assert_eq!(
        other.load_state(&s),
        Err(StateError::WrongMachine("cartridge"))
    );
    assert!(gba.save_state() == before, "the machine is unchanged");
}

#[test]
fn truncated_and_damaged_states_are_errors_and_leave_the_machine_alone() {
    let (_, mut gba, s) = sample();
    let before = gba.save_state();
    let lengths = (0..HEADER + 64).chain((HEADER + 64..s.len()).step_by(997));
    for len in lengths {
        assert!(gba.load_state(&s[..len]).is_err(), "prefix {len} accepted");
    }
    assert!(gba.load_state(&[]).is_err());
    let mut longer = s.clone();
    longer.push(0);
    assert!(gba.load_state(&longer).is_err(), "trailing byte accepted");
    for at in (0..s.len()).step_by(1013) {
        let mut bad = s.clone();
        bad[at] ^= 0x5A;
        assert!(gba.load_state(&bad).is_err(), "flip at {at} accepted");
    }
    assert!(gba.save_state() == before, "the machine is unchanged");
}

/// Recompute the payload checksum after editing the payload.
fn reseal(state: &mut [u8]) {
    let sum = state::checksum(&state[HEADER..]);
    state[HEADER - 8..HEADER].copy_from_slice(&sum.to_le_bytes());
}

#[test]
fn a_resealed_payload_cut_short_is_refused_too() {
    // Truncation behind a valid header: the length field and checksum agree with the shorter
    // payload, so the component loaders themselves must notice the missing fields.
    let (_, mut gba, s) = sample();
    let before = gba.save_state();
    let payload = s.len() - HEADER;
    for cut in (1..payload).step_by(4999).chain([1, 2, 3, 4, 8]) {
        let mut bad = s[..s.len() - cut].to_vec();
        let len = (bad.len() - HEADER) as u32;
        bad[HEADER - 12..HEADER - 8].copy_from_slice(&len.to_le_bytes());
        reseal(&mut bad);
        assert!(gba.load_state(&bad).is_err(), "cut {cut} accepted");
    }
    assert!(gba.save_state() == before);
}

#[test]
fn mutated_but_resealed_states_never_panic() {
    let mut accepted = 0;
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for (rom, _) in [system_program(), flash_program(), eeprom_program()] {
        let mut gba = warmed_up(&rom);
        for _ in 0..777 {
            gba.step();
        }
        let s = gba.save_state();
        for _ in 0..267 {
            let mut bad = s.clone();
            for _ in 0..1 + next() % 4 {
                let at = HEADER + (next() as usize) % (s.len() - HEADER);
                bad[at] = next() as u8;
            }
            reseal(&mut bad);
            let mut target = make(&rom);
            target.run_frame();
            let before = target.save_state();
            match target.load_state(&bad) {
                Ok(()) => {
                    accepted += 1;
                    target.run_frame();
                }
                Err(_) => assert!(target.save_state() == before, "failed load changed it"),
            }
        }
    }
    println!("mutated states accepted: {accepted} of 801");
}
