//! SWI dispatch for the high-level BIOS (GBATEK "BIOS Function Summary").
//!
//! [`call`] runs after the CPU has entered Supervisor mode for the SWI (SPSR = caller's CPSR,
//! LR = return address, IRQs masked), without fetching the vector. The service works on the
//! CPU registers in Rust and then continues the CPU at [`super::SWI_RETURN`], whose
//! `movs pc, lr` returns to the caller exactly as the real BIOS's exit does. A service never
//! touches r13/r14: they are the Supervisor-mode copies here.
//!
//! Timing: memory-moving services make real, timed bus accesses; on top of that each call
//! charges a fixed overhead and the maths functions a fixed cost. Accepted simplification (G12
//! triage, docs/ACCURACY.md): the real BIOS's cycle counts are not reproduced; no game the owner
//! plays depends on them, and only a real BIOS image (optional, `Bios::Image`) would be exact.

use super::{decompress, math, memory};
use crate::bus::{Access, Bus, REG_IME, REG_POSTFLG, REG_SOUNDBIAS};
use crate::cpu::registers::*;
use crate::cpu::Cpu;

/// Rough cycle costs, not measured on hardware (accepted simplification, see the module comment).
const HLE_SWI_OVERHEAD_CYCLES: u32 = 20;
const HLE_MATH_CYCLES: u32 = 50;
const HLE_AFFINE_CYCLES_PER_ITEM: u32 = 30;

const IO_BASE: u32 = 0x0400_0000;
/// GBATEK "BIOS RAM Usage": the SoftReset re-entry flag.
const SOFT_RESET_FLAG: u32 = 0x0300_7FFA;
/// SoftReset clears 0x3007E00-0x3007FFF (GBATEK "SoftReset").
const SOFT_RESET_CLEAR_START: u32 = 0x0300_7E00;
const SOFT_RESET_CLEAR_LEN: u32 = 0x200;
/// GBATEK "GetBiosChecksum": the GBA BIOS sums to this value.
pub const BIOS_CHECKSUM: u32 = 0xBAAE_187F;
/// SOUNDBIAS bits 0-9: the bias level; SoundBias moves it to 0 or 0x200 (GBATEK).
const SOUNDBIAS_LEVEL_MASK: u16 = 0x3FF;
const SOUNDBIAS_DEFAULT_LEVEL: u16 = 0x200;
/// HALTCNT values (GBATEK "GBA System Control"): 0 = halt, 0x80 = stop.
const HALTCNT_HALT: u8 = 0x00;
const HALTCNT_STOP: u8 = 0x80;
/// Where SoftReset goes: flag 0 = ROM, otherwise EWRAM (GBATEK).
const ENTRY_ROM: u32 = 0x0800_0000;
const ENTRY_EWRAM: u32 = 0x0200_0000;

// SWI numbers (GBATEK "BIOS Function Summary", GBA column).
const SOFT_RESET: u8 = 0x00;
const REGISTER_RAM_RESET: u8 = 0x01;
const HALT: u8 = 0x02;
const STOP: u8 = 0x03;
const INTR_WAIT: u8 = 0x04;
const VBLANK_INTR_WAIT: u8 = 0x05;
const DIV: u8 = 0x06;
const DIV_ARM: u8 = 0x07;
const SQRT: u8 = 0x08;
const ARC_TAN: u8 = 0x09;
const ARC_TAN2: u8 = 0x0A;
const CPU_SET: u8 = 0x0B;
const CPU_FAST_SET: u8 = 0x0C;
const GET_BIOS_CHECKSUM: u8 = 0x0D;
const BG_AFFINE_SET: u8 = 0x0E;
const OBJ_AFFINE_SET: u8 = 0x0F;
const BIT_UNPACK: u8 = 0x10;
const LZ77_WRAM: u8 = 0x11;
const LZ77_VRAM: u8 = 0x12;
const HUFF: u8 = 0x13;
const RL_WRAM: u8 = 0x14;
const RL_VRAM: u8 = 0x15;
const DIFF8_WRAM: u8 = 0x16;
const DIFF8_VRAM: u8 = 0x17;
const DIFF16: u8 = 0x18;
const SOUND_BIAS: u8 = 0x19;
const MIDI_KEY_2_FREQ: u8 = 0x1F;
/// Last function in the GBA table (SoundGetJumpList); higher numbers crash on hardware.
const LAST_SWI: u8 = 0x2A;

/// Perform SWI `number`. See the module comment for the calling convention.
pub fn call(cpu: &mut Cpu, bus: &mut Bus, number: u8) {
    bus.idle(HLE_SWI_OVERHEAD_CYCLES);
    let r = cpu.regs.r;
    match number {
        SOFT_RESET => return soft_reset(cpu, bus),
        REGISTER_RAM_RESET => super::reset::register_ram_reset(bus, r[0]),
        HALT => bus.write8(IO_BASE + REG_POSTFLG + 1, HALTCNT_HALT, Access::N),
        STOP => bus.write8(IO_BASE + REG_POSTFLG + 1, HALTCNT_STOP, Access::N),
        INTR_WAIT | VBLANK_INTR_WAIT => {
            if number == VBLANK_INTR_WAIT {
                // GBATEK: "sets r0=1 and r1=1 ... and does then execute IntrWait".
                cpu.regs.r[0] = 1;
                cpu.regs.r[1] = 1;
            }
            // IntrWait "forcefully sets IME=1"; the waiting loop is ARM code in our image so
            // that interrupts can run inside the SWI, as on hardware.
            bus.write16(IO_BASE + REG_IME, 1, Access::N);
            cpu.jump(bus, super::INTR_WAIT_ROUTINE);
            return;
        }
        DIV | DIV_ARM => {
            let (num, den) = if number == DIV {
                (r[0], r[1])
            } else {
                (r[1], r[0])
            };
            let d = math::div(num as i32, den as i32);
            if d.by_zero {
                bus.warn_once(
                    "swi-div-zero",
                    "BIOS Div by zero (hardware hangs; returned +-1)".into(),
                );
            }
            cpu.regs.r[0] = d.quotient;
            cpu.regs.r[1] = d.remainder;
            cpu.regs.r[3] = d.abs_quotient;
            bus.idle(HLE_MATH_CYCLES);
        }
        SQRT => {
            cpu.regs.r[0] = math::sqrt(r[0]);
            bus.idle(HLE_MATH_CYCLES);
        }
        ARC_TAN => {
            cpu.regs.r[0] = math::arctan(r[0]);
            bus.idle(HLE_MATH_CYCLES);
        }
        ARC_TAN2 => {
            cpu.regs.r[0] = math::arctan2(r[0], r[1]);
            bus.idle(HLE_MATH_CYCLES);
        }
        CPU_SET => memory::cpu_set(bus, r[0], r[1], r[2]),
        CPU_FAST_SET => memory::cpu_fast_set(bus, r[0], r[1], r[2]),
        GET_BIOS_CHECKSUM => cpu.regs.r[0] = BIOS_CHECKSUM,
        BG_AFFINE_SET => bg_affine_set(bus, r[0], r[1], r[2]),
        OBJ_AFFINE_SET => obj_affine_set(bus, r[0], r[1], r[2], r[3]),
        BIT_UNPACK => {
            if let Err(e) = memory::bit_unpack(bus, r[0], r[1], r[2]) {
                bus.warn_once("swi-bitunpack", e);
            }
        }
        LZ77_WRAM | LZ77_VRAM => decompress::lz77(bus, r[0], r[1], number == LZ77_VRAM),
        HUFF => {
            if let Err(e) = decompress::huffman(bus, r[0], r[1]) {
                bus.warn_once("swi-huff", e);
            }
        }
        RL_WRAM | RL_VRAM => decompress::run_length(bus, r[0], r[1], number == RL_VRAM),
        DIFF8_WRAM | DIFF8_VRAM => decompress::diff8(bus, r[0], r[1], number == DIFF8_VRAM),
        DIFF16 => decompress::diff16(bus, r[0], r[1]),
        SOUND_BIAS => sound_bias(bus, r[0]),
        MIDI_KEY_2_FREQ => {
            let freq = bus.read32(r[0].wrapping_add(4), Access::N);
            cpu.regs.r[0] = math::midi_key_to_freq(freq, r[1] as u8, r[2] as u8);
            bus.idle(HLE_MATH_CYCLES);
        }
        n if n <= LAST_SWI => {
            // Sound driver (1Ah-1Eh, 20h-24h, 28h-2Ah), MultiBoot (25h), HardReset (26h),
            // CustomHalt (27h). Logged and ignored by decision (phase G8): neither owner game
            // (owner GBA ROMs 1, 2) calls any of them, as their own sound engine runs from the ROM. A
            // game that does shows this warning, which is the cue to implement that one.
            bus.warn_once(
                &format!("swi-{n:02x}"),
                format!("unimplemented SWI 0x{n:02X}: ignored"),
            );
        }
        n => {
            // GBATEK: SWI 2Bh and up jump to garbage on hardware. We return instead.
            bus.warn_once(
                &format!("swi-{n:02x}"),
                format!("invalid SWI 0x{n:02X} (crashes on hardware): ignored"),
            );
        }
    }
    cpu.jump(bus, super::SWI_RETURN);
}

/// SWI 00h SoftReset (GBATEK): clear 0x3007E00-0x3007FFF, set the three stack pointers, zero
/// R0-R12, LR_svc, SPSR_svc, LR_irq, SPSR_irq, enter System mode (ARM) and jump to the ROM or
/// EWRAM entry chosen by the flag byte at 0x3007FFA, read before the clear.
fn soft_reset(cpu: &mut Cpu, bus: &mut Bus) {
    let flag = bus.read8(SOFT_RESET_FLAG, Access::N);
    for off in (0..SOFT_RESET_CLEAR_LEN).step_by(4) {
        bus.write32(SOFT_RESET_CLEAR_START + off, 0, Access::S);
    }
    let regs = &mut cpu.regs;
    for (mode, sp) in [
        (MODE_SUPERVISOR, super::SP_SUPERVISOR),
        (MODE_IRQ, super::SP_IRQ),
    ] {
        regs.set_cpsr(mode | FLAG_I);
        regs.r[SP] = sp;
        regs.r[LR] = 0;
        regs.set_spsr(0);
    }
    regs.set_cpsr(MODE_SYSTEM);
    regs.r[SP] = super::SP_USER;
    for r in &mut regs.r[0..=12] {
        *r = 0;
    }
    let entry = if flag == 0 { ENTRY_ROM } else { ENTRY_EWRAM };
    regs.r[LR] = entry;
    cpu.jump(bus, entry);
    super::set_boot_latch(bus);
}

/// The affine services take a full 32-bit item count. With a garbage count the real BIOS would
/// loop for hours with IRQs masked (the game is stuck either way), but our HLE runs the whole
/// service inside one `step()`, which would freeze the frontend instead of the emulated game
/// (found by the G13 robustness fuzz: 373 s in one step). A real game uses a few hundred items
/// at most (128 OAM groups, or one BG per scanline), so the work is capped far above that.
const HLE_AFFINE_MAX_ITEMS: u32 = 0x1_0000;

fn affine_count(bus: &mut Bus, count: u32) -> u32 {
    if count > HLE_AFFINE_MAX_ITEMS {
        bus.warn_once(
            "swi-affine-count",
            format!(
                "BIOS affine set with {count} items: only the first {HLE_AFFINE_MAX_ITEMS} done \
                 (hardware would stall for a very long time)"
            ),
        );
    }
    count.min(HLE_AFFINE_MAX_ITEMS)
}

/// SWI 0Eh BgAffineSet: per item, read the 20-byte source (s32 cx, s32 cy, s16 dx, s16 dy,
/// s16 sx, s16 sy, u16 angle, 2 bytes padding) and write PA, PB, PC, PD, X, Y (16 bytes).
/// The 20-byte source stride (4-byte alignment of the structure) is unverified.
fn bg_affine_set(bus: &mut Bus, mut src: u32, mut dst: u32, count: u32) {
    for _ in 0..affine_count(bus, count) {
        let cx = bus.read32(src, Access::N) as i32;
        let cy = bus.read32(src.wrapping_add(4), Access::S) as i32;
        let dx = bus.read16(src.wrapping_add(8), Access::S) as i16;
        let dy = bus.read16(src.wrapping_add(10), Access::S) as i16;
        let sx = bus.read16(src.wrapping_add(12), Access::S) as i16;
        let sy = bus.read16(src.wrapping_add(14), Access::S) as i16;
        let angle = bus.read16(src.wrapping_add(16), Access::S) as u16;
        let m = math::affine_matrix(sx, sy, angle);
        let (x, y) = math::affine_start(m, cx, cy, dx, dy);
        for (i, v) in m.iter().enumerate() {
            bus.write16(dst.wrapping_add(i as u32 * 2), *v as u16, Access::S);
        }
        bus.write32(dst.wrapping_add(8), x as u32, Access::S);
        bus.write32(dst.wrapping_add(12), y as u32, Access::S);
        bus.idle(HLE_AFFINE_CYCLES_PER_ITEM);
        src = src.wrapping_add(20);
        dst = dst.wrapping_add(16);
    }
}

/// SWI 0Fh ObjAffineSet: per item, read s16 sx, s16 sy, u16 angle (8-byte stride, the
/// structure padded to 4-byte alignment: unverified) and write PA, PB, PC, PD every `stride`
/// bytes (2 = packed, 8 = into OAM, GBATEK).
fn obj_affine_set(bus: &mut Bus, mut src: u32, mut dst: u32, count: u32, stride: u32) {
    for _ in 0..affine_count(bus, count) {
        let sx = bus.read16(src, Access::N) as i16;
        let sy = bus.read16(src.wrapping_add(2), Access::S) as i16;
        let angle = bus.read16(src.wrapping_add(4), Access::S) as u16;
        for v in math::affine_matrix(sx, sy, angle) {
            bus.write16(dst, v as u16, Access::N);
            dst = dst.wrapping_add(stride);
        }
        bus.idle(HLE_AFFINE_CYCLES_PER_ITEM);
        src = src.wrapping_add(8);
    }
}

/// SWI 19h SoundBias: level 0 if r0 = 0, else 0x200; the upper bits stay (GBATEK). The real
/// BIOS steps the level with short delays; we set it at once. The APU measures its output from
/// the current bias, so the jump is not an audible click (the ramp's only purpose on hardware).
fn sound_bias(bus: &mut Bus, r0: u32) {
    let level = if r0 == 0 { 0 } else { SOUNDBIAS_DEFAULT_LEVEL };
    let old = bus.read16(IO_BASE + REG_SOUNDBIAS, Access::N) as u16;
    bus.write16(
        IO_BASE + REG_SOUNDBIAS,
        (old & !SOUNDBIAS_LEVEL_MASK) | level,
        Access::N,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::Power;
    use crate::cartridge::Cartridge;

    const EW: u32 = 0x0200_0000;

    fn rig() -> (Cpu, Bus) {
        let mut bus = Bus::new(
            Cartridge::from_bytes(vec![0; 0x400]).unwrap(),
            super::super::hle_image(),
        );
        let mut cpu = Cpu::new();
        super::super::post_boot_state(&mut cpu);
        cpu.jump(&mut bus, ENTRY_ROM);
        (cpu, bus)
    }

    /// The service ran and the CPU continues at the BIOS's SWI return.
    fn returns_normally(cpu: &Cpu) {
        assert_eq!(cpu.executing_address(), super::super::SWI_RETURN);
    }

    #[test]
    fn get_bios_checksum_returns_the_documented_value() {
        let (mut cpu, mut bus) = rig();
        call(&mut cpu, &mut bus, GET_BIOS_CHECKSUM);
        assert_eq!(cpu.regs.r[0], 0xBAAE_187F);
        returns_normally(&cpu);
    }

    #[test]
    fn div_arm_swaps_and_div_by_zero_warns_once() {
        let (mut cpu, mut bus) = rig();
        cpu.regs.r[0] = 7;
        cpu.regs.r[1] = 100;
        call(&mut cpu, &mut bus, DIV_ARM);
        assert_eq!((cpu.regs.r[0], cpu.regs.r[1], cpu.regs.r[3]), (14, 2, 14));
        for _ in 0..2 {
            cpu.regs.r[0] = 5;
            cpu.regs.r[1] = 0;
            call(&mut cpu, &mut bus, DIV);
        }
        assert_eq!((cpu.regs.r[0], cpu.regs.r[1], cpu.regs.r[3]), (1, 5, 1));
        assert_eq!(bus.take_warnings().len(), 1);
    }

    #[test]
    fn bg_affine_set_writes_matrix_and_start_point() {
        let (mut cpu, mut bus) = rig();
        for (i, angle) in [0u16, 0x4000].into_iter().enumerate() {
            let src = EW + i as u32 * 20;
            bus.write32(src, 64 << 8, Access::N);
            bus.write32(src + 4, 32 << 8, Access::N);
            bus.write16(src + 8, 120, Access::N);
            bus.write16(src + 10, 80, Access::N);
            bus.write16(src + 12, 0x100, Access::N);
            bus.write16(src + 14, 0x100, Access::N);
            bus.write16(src + 16, angle, Access::N);
        }
        cpu.regs.r[0] = EW;
        cpu.regs.r[1] = EW + 0x100;
        cpu.regs.r[2] = 2;
        call(&mut cpu, &mut bus, BG_AFFINE_SET);
        let d = EW + 0x100;
        assert_eq!(
            [0, 2, 4, 6].map(|o| bus.peek16(d + o)),
            [0x100, 0, 0, 0x100]
        );
        assert_eq!(bus.peek32(d + 8) as i32, (64 - 120) << 8);
        assert_eq!(bus.peek32(d + 12) as i32, (32 - 80) << 8);
        // 90 degrees: PA = 0, PB = -1, PC = 1, PD = 0; X = cx - (PB * dy) = 64 + 80.
        let d = d + 16;
        assert_eq!(
            [0, 2, 4, 6].map(|o| bus.peek16(d + o)),
            [0, 0xFF00, 0x100, 0]
        );
        assert_eq!(bus.peek32(d + 8) as i32, (64 + 80) << 8);
        assert_eq!(bus.peek32(d + 12) as i32, (32 - 120) << 8);
        returns_normally(&cpu);
    }

    #[test]
    fn obj_affine_set_uses_the_stride() {
        let (mut cpu, mut bus) = rig();
        bus.write16(EW, 0x200, Access::N);
        bus.write16(EW + 2, 0x100, Access::N);
        bus.write16(EW + 4, 0, Access::N);
        cpu.regs.r[0] = EW;
        cpu.regs.r[1] = 0x0700_0006; // OAM: PA of the first parameter group
        cpu.regs.r[2] = 1;
        cpu.regs.r[3] = 8;
        call(&mut cpu, &mut bus, OBJ_AFFINE_SET);
        assert_eq!(bus.peek16(0x0700_0006), 0x200);
        assert_eq!(bus.peek16(0x0700_000E), 0);
        assert_eq!(bus.peek16(0x0700_0016), 0);
        assert_eq!(bus.peek16(0x0700_001E), 0x100);
    }

    /// Regression (G13 robustness fuzz): addresses at the top of the 32-bit space used to
    /// overflow `src + 16` / `dst + 12` and panic. The bus wraps, so the BIOS calls must too.
    #[test]
    fn affine_sets_wrap_at_the_top_of_the_address_space() {
        let (mut cpu, mut bus) = rig();
        for (number, count) in [(BG_AFFINE_SET, 3), (OBJ_AFFINE_SET, 3)] {
            cpu.regs.r[0] = 0xFFFF_FFF0;
            cpu.regs.r[1] = 0xFFFF_FFF8;
            cpu.regs.r[2] = count;
            cpu.regs.r[3] = 8;
            call(&mut cpu, &mut bus, number);
            returns_normally(&cpu);
        }
    }

    /// Regression (G13 robustness fuzz): a garbage count of ~4 billion took minutes inside one
    /// step. The work is capped and the cap is reported once.
    #[test]
    fn affine_sets_with_a_garbage_count_are_capped_and_warned() {
        let (mut cpu, mut bus) = rig();
        for number in [BG_AFFINE_SET, OBJ_AFFINE_SET] {
            cpu.regs.r[0] = EW;
            cpu.regs.r[1] = EW + 0x1000;
            cpu.regs.r[2] = u32::MAX;
            cpu.regs.r[3] = 2;
            call(&mut cpu, &mut bus, number);
            returns_normally(&cpu);
        }
        assert_eq!(bus.take_warnings().len(), 1);
    }

    #[test]
    fn sound_bias_keeps_the_upper_bits() {
        let (mut cpu, mut bus) = rig();
        bus.write16(IO_BASE + REG_SOUNDBIAS, 0xC200, Access::N);
        cpu.regs.r[0] = 0;
        call(&mut cpu, &mut bus, SOUND_BIAS);
        assert_eq!(bus.peek16(IO_BASE + REG_SOUNDBIAS), 0xC000);
        cpu.regs.r[0] = 7;
        call(&mut cpu, &mut bus, SOUND_BIAS);
        assert_eq!(bus.peek16(IO_BASE + REG_SOUNDBIAS), 0xC200);
    }

    #[test]
    fn midi_key_2_freq_reads_the_wave_frequency() {
        let (mut cpu, mut bus) = rig();
        bus.write32(EW + 4, 0x1000_0000, Access::N);
        cpu.regs.r[0] = EW;
        cpu.regs.r[1] = 168;
        cpu.regs.r[2] = 0;
        call(&mut cpu, &mut bus, MIDI_KEY_2_FREQ);
        assert_eq!(cpu.regs.r[0], 0x0800_0000);
    }

    #[test]
    fn halt_and_stop_write_haltcnt() {
        let (mut cpu, mut bus) = rig();
        call(&mut cpu, &mut bus, HALT);
        assert_eq!(bus.power(), Power::Halted);
        assert!(bus.take_warnings().is_empty());
        bus.wake();
        call(&mut cpu, &mut bus, STOP);
        assert_eq!(bus.power(), Power::Halted);
        assert_eq!(bus.take_warnings().len(), 1, "stop is modelled as halt");
    }
}
