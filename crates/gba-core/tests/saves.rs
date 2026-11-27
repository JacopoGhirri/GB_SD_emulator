//! Backup memory through whole machines, with hand-assembled ROMs (no downloads needed):
//! - EEPROM 512 B and 8 KiB: a block written and read back through DMA3, as games do it (the
//!   jsmolka suite has no EEPROM ROM);
//! - save round trips for SRAM, Flash 64 K, Flash 128 K and both EEPROM sizes: run, take
//!   `save_data`, load it into a fresh machine, read the same bytes back;
//! - wrong-size save files are refused without changing anything;
//! - `take_save_dirty` reports a change once.

mod common;

use common::asm::{Asm, RomBuilder};
use common::{run_gba_until_idle, Outcome};
use gba_core::{Cartridge, Gba, GbaConfig, SaveError};

const DMA3SAD: u32 = 0x0400_00D4;
/// DMA3CNT as one word: CNT_L = count in the low half, CNT_H = enable (16-bit units, both
/// addresses incrementing, immediate start) in the high half (GBATEK "GBA Cart Backup EEPROM").
const DMA_ENABLE: u32 = 0x8000_0000;
const EEPROM: u32 = 0x0D00_0000;
const EWRAM: u32 = 0x0200_0000;
const SRAM: u32 = 0x0E00_0000;
/// Bits in an EEPROM read answer: 4 ignored, then 64 data bits.
const ANSWER_BITS: u32 = 68;

fn machine(asm: Asm) -> Gba {
    let rom = RomBuilder::new().program(asm).build();
    Gba::new(Cartridge::from_bytes(rom).unwrap(), GbaConfig::default())
}

fn run(gba: &mut Gba) {
    match run_gba_until_idle(gba, 10) {
        Outcome::Idle { .. } => {}
        Outcome::Hang { snapshot, .. } => panic!("no idle loop: {}", snapshot.trace_line()),
    }
}

// ---- EEPROM ----

#[derive(Clone, Copy, Debug)]
struct EepromKind {
    address_bits: u32,
    bytes: usize,
}

const EEPROM_512: EepromKind = EepromKind {
    address_bits: 6,
    bytes: 512,
};
const EEPROM_8K: EepromKind = EepromKind {
    address_bits: 14,
    bytes: 8192,
};

fn bits(value: u64, n: u32) -> Vec<u16> {
    (0..n).rev().map(|i| ((value >> i) & 1) as u16).collect()
}

fn as_bytes(halfwords: &[u16]) -> Vec<u8> {
    halfwords.iter().flat_map(|h| h.to_le_bytes()).collect()
}

/// A program that (optionally) writes `value` to `block`, waits for ready, then reads the block
/// back into EWRAM: 68 halfwords, one bit each.
fn eeprom_program(kind: EepromKind, block: u32, value: u64, write: bool) -> Asm {
    let mut write_req = vec![1, 0];
    write_req.extend(bits(u64::from(block), kind.address_bits));
    write_req.extend(bits(value, 64));
    write_req.push(0);
    let mut read_req = vec![1, 1];
    read_req.extend(bits(u64::from(block), kind.address_bits));
    read_req.push(0);

    let mut a = Asm::new();
    a.data(b"EEPROM_V124\0");
    let wr = a.data(&as_bytes(&write_req));
    let rd = a.data(&as_bytes(&read_req));
    a.ldr_const(0, DMA3SAD).ldr_const(3, EEPROM);
    if write {
        a.ldr_data(1, wr).str(1, 0, 0).str(3, 0, 4);
        a.ldr_const(1, DMA_ENABLE | write_req.len() as u32)
            .str(1, 0, 8);
        // GBATEK: read until bit 0 is 1 (ready).
        let poll = a.here();
        a.ldrh(2, 3).tst(2, 1).beq(poll);
    }
    a.ldr_data(1, rd).str(1, 0, 0).str(3, 0, 4);
    a.ldr_const(1, DMA_ENABLE | read_req.len() as u32)
        .str(1, 0, 8);
    a.str(3, 0, 0).ldr_const(1, EWRAM).str(1, 0, 4);
    a.ldr_const(1, DMA_ENABLE | ANSWER_BITS).str(1, 0, 8);
    a.nop().idle();
    a
}

/// The 68 halfwords the read DMA stored in EWRAM: (the 4 ignored bits, the 64-bit value).
fn eeprom_answer(gba: &Gba) -> (Vec<u32>, u64) {
    let half = |i: u32| (gba.peek32((EWRAM + i * 2) & !3) >> (16 * (i & 1))) & 0xFFFF;
    let junk = (0..4).map(half).collect();
    let value = (4..ANSWER_BITS).fold(0u64, |acc, i| acc << 1 | u64::from(half(i)));
    (junk, value)
}

#[test]
fn eeprom_write_and_read_back_with_both_address_widths() {
    for (kind, block) in [(EEPROM_512, 0x2A), (EEPROM_8K, 0x3FF)] {
        let value = 0xFEDC_BA98_7654_3210;
        let mut gba = machine(eeprom_program(kind, block, value, true));
        assert_eq!(
            gba.save_data(),
            None,
            "{kind:?}: size unknown before the first DMA"
        );
        run(&mut gba);
        let (junk, got) = eeprom_answer(&gba);
        assert_eq!(junk, [0, 0, 0, 0], "{kind:?}");
        assert_eq!(got, value, "{kind:?}");
        let save = gba.save_data().unwrap();
        assert_eq!(save.len(), kind.bytes, "size from the DMA length");
        let at = block as usize * 8;
        assert_eq!(&save[at..at + 8], &value.to_be_bytes(), "MSB-first layout");
        assert!(gba.take_save_dirty());
        assert!(!gba.take_save_dirty(), "reported once");
    }
}

#[test]
fn eeprom_save_round_trip_both_sizes() {
    for kind in [EEPROM_512, EEPROM_8K] {
        let value = 0x0102_0304_0506_0708;
        let mut first = machine(eeprom_program(kind, 5, value, true));
        run(&mut first);
        let save = first.save_data().unwrap();

        // A new machine that only reads: the value must come from the loaded file.
        let mut second = machine(eeprom_program(kind, 5, 0, false));
        second.load_save_data(&save).unwrap();
        assert!(!second.take_save_dirty(), "loading is not a change");
        run(&mut second);
        assert_eq!(eeprom_answer(&second).1, value, "{kind:?}");
        assert_eq!(second.save_data().unwrap(), save);

        // The other size is refused once the size is known.
        let other = if kind.bytes == 512 { 8192 } else { 512 };
        assert!(second.load_save_data(&vec![0; other]).is_err());
    }
}

// ---- SRAM and Flash ----

/// Bytes the round-trip programs store: (address, value).
const PATTERN: [(u32, u8); 3] = [
    (SRAM + 0x10, 0x5A),
    (SRAM + 0x1234, 0x00),
    (SRAM + 0x7FFF, 0xA5),
];

fn sram_program() -> Asm {
    let mut a = Asm::new();
    a.data(b"SRAM_V113\0");
    for (addr, v) in PATTERN {
        a.ldr_const(7, addr).mov(6, u32::from(v)).strb(6, 7, 0);
    }
    a.idle();
    a
}

/// `[5555h] = AAh, [2AAAh] = 55h, [5555h] = cmd` (GBATEK "GBA Cart Backup Flash ROM").
fn flash_cmd(a: &mut Asm, cmd: u32) {
    a.ldr_const(4, SRAM + 0x5555).ldr_const(5, SRAM + 0x2AAA);
    a.mov(6, 0xAA).strb(6, 4, 0).mov(6, 0x55).strb(6, 5, 0);
    a.mov(6, cmd).strb(6, 4, 0);
}

fn flash_program(id: &[u8], banks: u32) -> Asm {
    let mut a = Asm::new();
    a.data(id);
    for bank in 0..banks {
        if banks > 1 {
            flash_cmd(&mut a, 0xB0);
            a.ldr_const(7, SRAM).mov(6, bank).strb(6, 7, 0);
        }
        for (addr, v) in PATTERN {
            flash_cmd(&mut a, 0xA0);
            // A different value per bank, so a bank mix-up shows.
            a.ldr_const(7, addr)
                .mov(6, u32::from(v) ^ bank)
                .strb(6, 7, 0);
        }
    }
    a.idle();
    a
}

fn round_trip(asm: impl Fn() -> Asm, size: usize) {
    let mut first = machine(asm());
    assert!(!first.take_save_dirty());
    run(&mut first);
    assert!(first.take_save_dirty());
    let save = first.save_data().unwrap();
    assert_eq!(save.len(), size);

    // Load into a machine that has not run: the bytes are visible on the bus at once.
    let mut second = machine(asm());
    second.load_save_data(&save).unwrap();
    for (addr, v) in PATTERN {
        assert_eq!(second.peek8(addr), v, "{addr:#x}");
    }
    assert_eq!(second.save_data().unwrap(), save);

    // Wrong sizes: an error, and the loaded data stays.
    for n in [0, 1, size - 1, size + 1, 2 * size] {
        assert!(
            matches!(
                second.load_save_data(&vec![0; n]),
                Err(SaveError::WrongSize { got, .. }) if got == n
            ),
            "{n} bytes"
        );
    }
    assert_eq!(second.save_data().unwrap(), save);
}

#[test]
fn sram_save_round_trip() {
    round_trip(sram_program, 32 * 1024);
}

#[test]
fn flash64_save_round_trip() {
    round_trip(|| flash_program(b"FLASH512_V131\0", 1), 64 * 1024);
}

#[test]
fn flash128_save_round_trip_keeps_both_banks() {
    round_trip(|| flash_program(b"FLASH1M_V103\0", 2), 128 * 1024);
    let mut gba = machine(flash_program(b"FLASH1M_V103\0", 2));
    run(&mut gba);
    let save = gba.save_data().unwrap();
    for (addr, v) in PATTERN {
        let off = (addr - SRAM) as usize;
        assert_eq!(save[off], v, "bank 0");
        assert_eq!(save[0x1_0000 + off], v ^ 1, "bank 1");
    }
}

#[test]
fn no_backup_has_no_save() {
    let mut a = Asm::new();
    a.idle();
    let mut gba = machine(a);
    assert_eq!(gba.save_data(), None);
    assert_eq!(gba.load_save_data(&[0; 512]), Err(SaveError::NoBackup));
    assert!(!gba.take_save_dirty());
}
