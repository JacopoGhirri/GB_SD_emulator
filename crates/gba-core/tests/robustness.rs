//! Bad input must give an error (or be played harmlessly), never a panic and never a hang
//! (phase G13, modelled on `gb-core/tests/robustness.rs`).
//!
//! Everything is deterministic: a fixed-seed pseudo-random generator, and every emulation loop
//! has a hard cap on the number of CPU steps. A single `step()` that takes longer than
//! [`STEP_TIME_LIMIT`] fails the test with the offending program, so a near-endless loop inside
//! one instruction (an HLE BIOS call with a huge count, say) shows up as a failure, not as a
//! test that never ends. Covered: ROM files of every short length and absurd sizes, noise ROMs,
//! damaged valid ROMs with random I/O and memory traffic, every backup type with corrupt save
//! files, absurd real-time-clock values, corrupt save states, and random ARM and Thumb
//! instructions executed from RAM in every CPU mode. No ROM files are needed.

mod common;

use common::asm::{Asm, RomBuilder};
use gba_core::cartridge::{MAX_ROM_SIZE, SRAM_SIZE};
use gba_core::{Cartridge, CartridgeError, Gba, GbaConfig, Keys};
use std::time::{Duration, Instant};

/// Generous: a normal step takes well under a microsecond; this only trips on a real hang.
const STEP_TIME_LIMIT: Duration = Duration::from_secs(2);

const IWRAM: u32 = 0x0300_0000;
const IO_BASE: u32 = 0x0400_0000;
/// `bx rm` (ARM), condition AL.
const ARM_BX: u32 = 0xE12F_FF10;
/// `msr cpsr_c, #imm8` (ARM), condition AL: writes the control byte (mode, T, F, I).
const ARM_MSR_CPSR_C_IMM: u32 = 0xE321_F000;

/// xorshift64*: tiny, fixed-seed, good enough to scatter bytes.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn byte(&mut self) -> u8 {
        (self.next() >> 32) as u8
    }
    fn word(&mut self) -> u32 {
        (self.next() >> 16) as u32
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.byte()).collect()
    }
}

/// Multiplier for the random-program counts: `GBA_ROBUSTNESS_SCALE=20 cargo test --test
/// robustness` runs a deeper sweep by hand (new seeds come from the same generators).
fn scale() -> usize {
    std::env::var("GBA_ROBUSTNESS_SCALE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1)
}

/// Run `steps` instructions with occasional random buttons; fail if any single step hangs.
fn run(gba: &mut Gba, steps: usize, rng: &mut Rng, what: &str) {
    for i in 0..steps {
        if i % 4_000 == 0 {
            gba.set_keys(Keys(rng.word() as u16 & 0x03FF));
        }
        let pc = gba.cpu_snapshot().regs[15];
        let start = Instant::now();
        gba.step();
        let took = start.elapsed();
        assert!(
            took < STEP_TIME_LIMIT,
            "{what}: step {i} at {pc:#010x} took {took:?}"
        );
        if took > SLOW_STEP {
            // Not a failure, but worth seeing with --nocapture: a step this slow is close to a
            // hang (a BIOS call doing a lot of work, for example).
            println!("slow step: {what}: step {i} at {pc:#010x} took {took:?}");
        }
    }
}

/// Reported (not failed) when one step takes longer than this.
const SLOW_STEP: Duration = Duration::from_millis(100);

/// Load `bytes` and, if accepted, play it for a bounded number of steps, then check that the
/// backup and the whole machine can be saved and loaded back in whatever state the run left.
/// Returns whether the cartridge was accepted.
fn exercise(bytes: Vec<u8>, steps: usize, rng: &mut Rng, what: &str) -> bool {
    let Ok(cart) = Cartridge::from_bytes(bytes) else {
        return false;
    };
    let mut gba = Gba::new(cart, GbaConfig::default());
    run(&mut gba, steps, rng, what);
    let mut audio = Vec::new();
    gba.drain_audio(&mut audio);
    let _ = gba.take_warnings();
    let _ = gba.take_save_dirty();
    if let Some(save) = gba.save_data() {
        gba.load_save_data(&save)
            .unwrap_or_else(|e| panic!("{what}: our own save data was refused: {e}"));
    }
    let state = gba.save_state();
    gba.load_state(&state)
        .unwrap_or_else(|e| panic!("{what}: our own state was refused: {e:?}"));
    true
}

/// Addresses worth poking: every I/O register, plus the start of every other region (BIOS,
/// RAMs, palette, VRAM, OAM, ROM with its GPIO port, backup), and unmapped space.
fn random_address(rng: &mut Rng) -> u32 {
    match rng.below(4) {
        0 | 1 => IO_BASE + (rng.below(0x400) as u32 & !1),
        2 => {
            let regions = [
                0x0000_0000,
                0x0200_0000,
                IWRAM,
                0x0500_0000,
                0x0600_0000,
                0x0700_0000,
                0x0800_00C4,
                0x0D00_0000,
                0x0E00_0000,
                0x0F00_0000,
                0x1000_0000,
            ];
            regions[rng.below(regions.len())] + rng.below(0x100) as u32 * 2
        }
        _ => rng.word() & !1,
    }
}

/// A valid ROM whose program does `stores` random 16/32-bit stores (I/O registers, DMA, timers,
/// WAITCNT, IE/IME, HALTCNT, memory) and then loops back to do them again.
fn io_traffic_rom(rng: &mut Rng, stores: usize, backup_id: Option<&[u8]>) -> Vec<u8> {
    let mut a = Asm::new();
    let top = a.here();
    for _ in 0..stores {
        let addr = random_address(rng);
        if rng.below(2) == 0 {
            a.store16(addr, rng.word() as u16);
        } else {
            a.store32(addr & !3, rng.word());
        }
    }
    a.b(top);
    if let Some(id) = backup_id {
        a.data(id);
    }
    RomBuilder::new().title("ROBUST").program(a).build()
}

/// Backup ID strings as games carry them (GBATEK "GBA Cart Backup IDs").
const BACKUP_IDS: [&[u8]; 6] = [
    b"SRAM_V113",
    b"FLASH_V126",
    b"FLASH512_V131",
    b"FLASH1M_V103",
    b"EEPROM_V124",
    b"SRAM_F_V100",
];

#[test]
fn rom_files_too_short_for_a_header_are_rejected() {
    assert_eq!(
        Cartridge::from_bytes(Vec::new()).err(),
        Some(CartridgeError::Empty)
    );
    for len in 1..0xC0 {
        match Cartridge::from_bytes(vec![0u8; len]) {
            Err(CartridgeError::TooShort(n)) if n == len => {}
            other => panic!("{len} bytes: expected TooShort, got {other:?}"),
        }
    }
    // Exactly a header: accepted, and it runs (into open bus past the end of the ROM).
    let mut rng = Rng(7);
    assert!(exercise(vec![0u8; 0xC0], 20_000, &mut rng, "bare header"));
}

#[test]
fn absurd_and_odd_rom_sizes_are_refused_or_played() {
    let mut rng = Rng(11);
    assert_eq!(
        Cartridge::from_bytes(vec![0u8; MAX_ROM_SIZE + 1]).err(),
        Some(CartridgeError::TooLarge(MAX_ROM_SIZE + 1))
    );
    // The largest legal ROM and lengths that are not a multiple of 2 or 4 still play.
    for len in [MAX_ROM_SIZE, 0xC1, 0xC2, 0xC3, 0x1001, 0x1_0003] {
        let mut bytes = rng.bytes(len.min(0x2000));
        bytes.resize(len, 0xFF);
        assert!(exercise(
            bytes,
            20_000,
            &mut rng,
            &format!("{len}-byte ROM")
        ));
    }
}

#[test]
fn random_bytes_as_a_rom_never_panic() {
    let mut rng = Rng(0xDEAD_BEEF);
    let mut accepted = 0;
    for i in 0..400 * scale() {
        let len = rng.below(70_000);
        let bytes = rng.bytes(len);
        if exercise(bytes, 20_000, &mut rng, &format!("noise ROM #{i}")) {
            accepted += 1;
        }
    }
    // The GBA has no header field that refuses a ROM, so almost all noise is played.
    assert!(
        accepted > 380 * scale(),
        "only {accepted} noise ROMs were played"
    );
}

#[test]
fn damaged_and_lying_roms_never_panic() {
    let mut rng = Rng(0x00C0_FFEE);
    for i in 0..600 * scale() {
        let id = if rng.below(2) == 0 {
            Some(BACKUP_IDS[rng.below(BACKUP_IDS.len())])
        } else {
            None
        };
        let mut bytes = io_traffic_rom(&mut rng, 30, id);
        // Header lies: random title, game code, fixed byte, complement, entry branch.
        if rng.below(2) == 0 {
            for at in [0xA0, 0xAC, 0xB2, 0xBD, rng.below(0xC0)] {
                bytes[at] = rng.byte();
            }
        }
        // Random single-byte damage anywhere, and sometimes a truncated or padded file.
        for _ in 0..rng.below(8) {
            let at = rng.below(bytes.len());
            bytes[at] = rng.byte();
        }
        match rng.below(4) {
            0 => bytes.truncate(0xC0 + rng.below(bytes.len() - 0xC0)),
            1 => bytes.resize(bytes.len() + rng.below(70_000), rng.byte()),
            _ => {}
        }
        assert!(
            exercise(bytes, 30_000, &mut rng, &format!("damaged ROM #{i}")),
            "damaged ROM #{i} refused"
        );
    }
}

#[test]
fn corrupt_backup_files_never_panic_and_come_back_usable() {
    let mut rng = Rng(0x5A5A);
    let boundaries = [512usize, 8 * 1024, SRAM_SIZE, 64 * 1024, 128 * 1024];
    let mut lens = vec![0usize, 1, 7, 100, 1 << 20];
    for b in boundaries {
        lens.extend([b - 1, b, b + 1]);
    }
    for id in BACKUP_IDS.iter().copied().map(Some).chain([None]) {
        let rom = io_traffic_rom(&mut rng, 20, id);
        for &len in &lens {
            let what = format!(
                "{:?} with a {len}-byte save",
                id.map(String::from_utf8_lossy)
            );
            let cart = Cartridge::from_bytes(rom.clone()).expect("a built ROM is valid");
            let mut gba = Gba::new(cart, GbaConfig::default());
            // Either accepted or a clean error; a refused file leaves an empty chip.
            let _ = gba.load_save_data(&rng.bytes(len));
            run(&mut gba, 20_000, &mut rng, &what);
            if let Some(again) = gba.save_data() {
                gba.load_save_data(&again)
                    .unwrap_or_else(|e| panic!("{what}: own save refused: {e}"));
                assert_eq!(
                    gba.save_data().map(|d| d.len()),
                    Some(again.len()),
                    "{what}"
                );
            }
        }
    }
}

#[test]
fn clock_values_at_the_extremes_do_not_panic() {
    // The cartridge clock shows base + offset + emulated seconds: try every extreme pair while a
    // program hammers the GPIO port (0x080000C4-C9) with random values.
    let mut rng = Rng(0x000C_10C4);
    let extremes = [i64::MIN, i64::MIN + 1, -1, 0, 1, 4_102_444_800, i64::MAX];
    for &base in &extremes {
        for &offset in &extremes {
            let mut a = Asm::new();
            let top = a.here();
            a.store16(0x0800_00C8, 1); // GPIO readable
            for _ in 0..24 {
                let reg = [0x0800_00C4, 0x0800_00C6, 0x0800_00C8][rng.below(3)];
                a.store16(reg, rng.word() as u16 & 0x0F);
            }
            a.b(top);
            let rom = RomBuilder::new().program(a).build();
            let cart = Cartridge::from_bytes(rom).expect("a built ROM is valid");
            let mut gba = Gba::new(cart, GbaConfig::default());
            gba.set_rtc_base(base);
            gba.set_rtc_offset(offset);
            run(&mut gba, 20_000, &mut rng, &format!("rtc {base}/{offset}"));
            let _ = gba.rtc_offset();
            let state = gba.save_state();
            gba.load_state(&state).expect("own state loads");
        }
    }
}

#[test]
fn random_and_truncated_state_files_are_errors_not_panics() {
    let mut rng = Rng(0x57A7E);
    let rom = io_traffic_rom(&mut rng, 20, Some(b"FLASH1M_V103"));
    let mut gba = Gba::new(
        Cartridge::from_bytes(rom).expect("a built ROM is valid"),
        GbaConfig::default(),
    );
    run(&mut gba, 30_000, &mut rng, "state source");
    let good = gba.save_state();

    // Pure noise, with and without the right 4-byte magic at the front.
    for i in 0..300 {
        let len = rng.below(1_000);
        let mut data = rng.bytes(len);
        if i % 2 == 0 && data.len() >= 4 {
            data[..4].copy_from_slice(b"GBAS");
        }
        assert!(gba.load_state(&data).is_err(), "noise #{i} was accepted");
    }
    // Prefixes of a real state are refused.
    let step = (good.len() / 300).max(1);
    for cut in (0..good.len()).step_by(step) {
        assert!(
            gba.load_state(&good[..cut]).is_err(),
            "prefix of {cut} bytes accepted"
        );
    }
    // A few flipped bytes: refused (checksum) or, at worst, loaded; never a panic.
    // `tests/save_state.rs` also re-seals mutated payloads to reach the field loaders.
    for _ in 0..300 {
        let mut data = good.clone();
        for _ in 0..1 + rng.below(4) {
            let at = rng.below(data.len());
            data[at] = rng.byte();
        }
        let _ = gba.load_state(&data);
        run(&mut gba, 200, &mut rng, "after a damaged state");
    }
    gba.load_state(&good).expect("the original state loads");
}

/// A ROM that sets r0-r10 to random values, copies `code` to IWRAM with DMA3, switches to a
/// random CPU mode (all 32 mode-field values, including the reserved ones, and random I/F
/// bits), and jumps there in ARM or Thumb state.
fn fuzz_rom(rng: &mut Rng, code: &[u8], thumb: bool) -> Vec<u8> {
    let mut a = Asm::new();
    let blob = a.data(code);
    a.dma3_copy(blob, IWRAM, code.len() as u32 / 4, false);
    for r in 0..=10 {
        a.ldr_const(r, rng.word());
    }
    a.ldr_const(11, IWRAM | u32::from(thumb));
    // T stays clear here: `bx` decides the state; the control byte sets mode, I and F.
    a.raw(ARM_MSR_CPSR_C_IMM | (rng.word() & 0xDF));
    a.raw(ARM_BX | 11);
    RomBuilder::new().program(a).build()
}

#[test]
fn random_arm_instructions_from_ram_never_panic() {
    let mut rng = Rng(0xA2_3F);
    for i in 0..250 * scale() {
        let code: Vec<u8> = (0..256).flat_map(|_| rng.word().to_le_bytes()).collect();
        let rom = fuzz_rom(&mut rng, &code, false);
        assert!(exercise(rom, 20_000, &mut rng, &format!("ARM fuzz #{i}")));
    }
}

#[test]
fn random_thumb_instructions_from_ram_never_panic() {
    let mut rng = Rng(0x7_4B);
    for i in 0..250 * scale() {
        let code: Vec<u8> = (0..256).flat_map(|_| rng.word().to_le_bytes()).collect();
        let rom = fuzz_rom(&mut rng, &code, true);
        assert!(exercise(rom, 20_000, &mut rng, &format!("Thumb fuzz #{i}")));
    }
}
