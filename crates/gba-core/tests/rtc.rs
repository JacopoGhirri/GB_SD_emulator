//! The cartridge real-time clock through whole machines (phase G10), with hand-assembled ROMs
//! that drive the GPIO port the way the SDK's `siirtc.c` driver does: command byte MSB first,
//! data bytes LSB first, one SCK low-to-high pulse per bit. Read bits are stored raw to EWRAM
//! (one halfword per bit) and decoded here, so the ROM needs no loops or branches.
//!
//! - default base and a stamped base read back as the right BCD date;
//! - determinism with a fixed base;
//! - offset persistence: the game sets the clock, the offset is kept, a "relaunch" an hour later
//!   (later base, same offset) reads the clock an hour on;
//! - the port reads as ROM until the game makes it readable.

mod common;

use common::asm::{Asm, RomBuilder};
use common::{run_gba_until_idle, Outcome};
use gba_core::{Cartridge, Gba, GbaConfig, DEFAULT_RTC_BASE};

const GPIO_DATA: u32 = 0x0800_00C4;
const EWRAM: u32 = 0x0200_0000;
/// Offsets from GPIO_DATA.
const DIRECTION: u32 = 2;
const CONTROL: u32 = 4;
/// Pins: SCK = bit 0, SIO = bit 1, CS = bit 2.
const SCK: u32 = 1;
const SIO: u32 = 2;
const CS: u32 = 4;

const CMD_DATE_TIME: u8 = 2;
const READ: u8 = 1;
/// 2024-02-29 13:05:09 UTC (a Thursday).
const LEAP_DAY_AFTERNOON: i64 = 1_709_164_800 + 13 * 3600 + 5 * 60 + 9;

const MOV_R4_0X08000000: u32 = 0xE3A0_4408; // 0x08 rotated right by 8
const ORR_R4_0XC4: u32 = 0xE384_40C4;
const MOV_R5_0X02000000: u32 = 0xE3A0_5402; // 0x02 rotated right by 8
/// `strh r0, [r5], #2`: store the sample and step the EWRAM pointer.
const STRH_R0_R5_POST2: u32 = 0xE0C5_00B2;

/// A program built from RTC transfers.
struct Program {
    asm: Asm,
    /// Halfwords stored to EWRAM so far (one per bit read).
    samples: usize,
}

impl Program {
    fn new() -> Program {
        let mut asm = Asm::new();
        // Addresses built with mov/orr: the programs are too long for `ldr =` (its literal pool
        // goes after the code, beyond the 4 KiB reach of the first instructions).
        asm.raw(MOV_R4_0X08000000)
            .raw(ORR_R4_0XC4)
            .raw(MOV_R5_0X02000000);
        let mut p = Program { asm, samples: 0 };
        p.reg(CONTROL, 1); // readable
        p.reg(DIRECTION, SCK | SIO | CS);
        p
    }

    /// Write `value` to the port register at `GPIO_DATA + off`.
    fn reg(&mut self, off: u32, value: u32) {
        self.asm.mov(0, value).strh(0, 4, off);
    }

    fn pins(&mut self, value: u32) {
        self.reg(0, value);
    }

    fn bit_out(&mut self, bit: bool) {
        let sio = if bit { SIO } else { 0 };
        self.pins(CS | sio);
        self.pins(CS | SCK | sio);
    }

    fn begin(&mut self, command: u8) {
        self.pins(SCK);
        self.pins(SCK | CS);
        for i in (0..8).rev() {
            self.bit_out(command >> i & 1 != 0);
        }
    }

    fn end(&mut self) {
        self.pins(SCK);
    }

    fn write(&mut self, command: u8, data: &[u8]) {
        self.begin(0x60 | command << 1);
        for byte in data {
            for i in 0..8 {
                self.bit_out(byte >> i & 1 != 0);
            }
        }
        self.end();
    }

    /// Read `n` bytes; returns the index of the first sample.
    fn read(&mut self, command: u8, n: usize) -> usize {
        self.begin(0x60 | command << 1 | READ);
        self.reg(DIRECTION, SCK | CS); // SIO in: the chip drives it
        let first = self.samples;
        for _ in 0..n * 8 {
            self.pins(CS);
            self.pins(CS | SCK);
            self.asm.ldrh(0, 4).raw(STRH_R0_R5_POST2);
            self.samples += 1;
        }
        self.reg(DIRECTION, SCK | SIO | CS);
        self.end();
        first
    }

    fn machine(mut self, base: Option<i64>, offset: i64) -> Gba {
        self.asm.idle();
        let rom = RomBuilder::new().program(self.asm).build();
        let mut gba = Gba::new(Cartridge::from_bytes(rom).unwrap(), GbaConfig::default());
        if let Some(base) = base {
            gba.set_rtc_base(base);
        }
        gba.set_rtc_offset(offset);
        gba
    }
}

fn run(gba: &mut Gba) {
    match run_gba_until_idle(gba, 10) {
        Outcome::Idle { .. } => {}
        Outcome::Hang { snapshot, .. } => panic!("no idle loop: {}", snapshot.trace_line()),
    }
}

/// Decode `n` bytes of SIO samples (bit 1 of each stored halfword), LSB first.
fn bytes_read(gba: &Gba, first: usize, n: usize) -> Vec<u8> {
    (0..n)
        .map(|byte| {
            (0..8).fold(0u8, |acc, bit| {
                let addr = EWRAM + 2 * (first + byte * 8 + bit) as u32;
                let half = gba.peek32(addr & !3) >> ((addr & 2) * 8);
                acc | (((half >> 1) & 1) as u8) << bit
            })
        })
        .collect()
}

fn read_date_time(base: Option<i64>, offset: i64) -> (Vec<u8>, Gba) {
    let mut p = Program::new();
    let at = p.read(CMD_DATE_TIME, 7);
    let mut gba = p.machine(base, offset);
    run(&mut gba);
    (bytes_read(&gba, at, 7), gba)
}

#[test]
fn the_default_base_reads_2000_01_01() {
    let (d, gba) = read_date_time(None, 0);
    // Saturday = 6 (0 = Sunday); the hour carries the 24-hour PM bit (clear before noon).
    assert_eq!(d, [0x00, 0x01, 0x01, 6, 0x00, 0x00, 0x00]);
    assert_eq!(DEFAULT_RTC_BASE, 946_684_800);
    assert!(
        gba.cycles() < 16_777_216,
        "the program runs in under a second"
    );
}

#[test]
fn a_stamped_base_reads_as_that_date() {
    let (d, _) = read_date_time(Some(LEAP_DAY_AFTERNOON), 0);
    assert_eq!(d, [0x24, 0x02, 0x29, 4, 0x13 | 0x80, 0x05, 0x09]);
}

#[test]
fn a_fixed_base_is_deterministic() {
    let (a, ga) = read_date_time(Some(LEAP_DAY_AFTERNOON), 0);
    let (b, gb) = read_date_time(Some(LEAP_DAY_AFTERNOON), 0);
    assert_eq!(a, b);
    assert_eq!(ga.cycles(), gb.cycles());
    assert_eq!(ga.framebuffer_hash(), gb.framebuffer_hash());
    let ram = |g: &Gba| {
        (0..256)
            .map(|i| g.peek32(EWRAM + 4 * i))
            .collect::<Vec<_>>()
    };
    assert_eq!(ram(&ga), ram(&gb));
}

#[test]
fn the_offset_the_game_sets_survives_a_relaunch() {
    const HOUR: i64 = 3600;
    let first_launch = 1_700_000_000;
    // The game sets 2024-06-15 12:34:56 (a Saturday; it writes weekday 0) and reads it back.
    let mut p = Program::new();
    p.write(CMD_DATE_TIME, &[0x24, 0x06, 0x15, 0, 0x12, 0x34, 0x56]);
    let at = p.read(CMD_DATE_TIME, 7);
    let mut gba = p.machine(Some(first_launch), 0);
    run(&mut gba);
    assert_eq!(
        bytes_read(&gba, at, 7),
        [0x24, 0x06, 0x15, 6, 0x12 | 0x80, 0x34, 0x56]
    );
    let offset = gba.rtc_offset();
    assert_ne!(offset, 0);

    // The frontend keeps `offset`; the next session starts an hour later.
    let (d, _) = read_date_time(Some(first_launch + HOUR), offset);
    assert_eq!(d, [0x24, 0x06, 0x15, 6, 0x13 | 0x80, 0x34, 0x56]);
    // Without the offset the clock would show the host time again.
    let (d, _) = read_date_time(Some(first_launch + HOUR), 0);
    assert_eq!(&d[..3], [0x23, 0x11, 0x14], "2023-11-14 (Unix 1.7e9 + 1 h)");
}

#[test]
fn the_port_reads_as_rom_until_made_readable() {
    let p = Program::new();
    let mut gba = p.machine(None, 0);
    let rom_word = gba.peek32(GPIO_DATA);
    let ram = gba.cartridge().rom()[0xC4..0xC8].to_vec();
    assert_eq!(rom_word.to_le_bytes().to_vec(), ram, "ROM bytes before");
    run(&mut gba);
    // Readable now: data (all pins out, last written 0) and direction 7 in the high half.
    assert_eq!(gba.peek32(GPIO_DATA), 0x0007_0000);
    assert_eq!(gba.peek32(GPIO_DATA + CONTROL) & 0xFFFF, 1);
    // The same port through the other ROM wait-state mirrors.
    assert_eq!(gba.peek32(0x0A00_00C4), 0x0007_0000);
    assert_eq!(gba.peek32(0x0C00_00C4), 0x0007_0000);
    assert!(gba.take_warnings().iter().all(|w| !w.contains("GPIO")));
}
