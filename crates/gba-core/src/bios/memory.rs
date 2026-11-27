//! BIOS memory copy and bit unpacking (GBATEK "BIOS Memory Copy", "BitUnPack"). Every access
//! is a real, timed bus access, so wait states apply and nothing can index host memory out of
//! range whatever the registers hold.

use crate::bus::{Access, Bus, BIOS_SIZE};

/// CpuSet/CpuFastSet r2 fields.
const COUNT_MASK: u32 = 0x1F_FFFF;
const FIXED_SOURCE: u32 = 1 << 24;
const WORD_UNITS: u32 = 1 << 26;
/// CpuFastSet moves 8 words per LDMIA/STMIA pair.
const FAST_BLOCK_WORDS: u32 = 8;

/// GBATEK: CpuSet and CpuFastSet "silently reject to do anything if the source start or end
/// addresses are reaching into the BIOS area". The exact end address checked is unverified: we
/// use the last byte the copy would read.
fn source_in_bios(src: u32, bytes: u32) -> bool {
    let end = src.wrapping_add(bytes.saturating_sub(1));
    (src as usize) < BIOS_SIZE || (end as usize) < BIOS_SIZE
}

/// SWI 0Bh CpuSet: copy or fill `count` halfwords or words. The BIOS uses single-register
/// LDMIA/STMIA or LDRH/STRH, so every access is non-sequential.
pub fn cpu_set(bus: &mut Bus, src: u32, dst: u32, control: u32) {
    let count = control & COUNT_MASK;
    let fill = control & FIXED_SOURCE != 0;
    let word = control & WORD_UNITS != 0;
    let unit = if word { 4 } else { 2 };
    let read_bytes = if fill { unit } else { count * unit };
    if count == 0 || source_in_bios(src, read_bytes) {
        return;
    }
    let align = !(unit - 1);
    let (mut src, mut dst) = (src & align, dst & align);
    let mut fill_value = None;
    for _ in 0..count {
        let v = match fill_value {
            Some(v) => v,
            None if word => bus.read32(src, Access::N),
            None => bus.read16(src, Access::N),
        };
        if fill {
            fill_value = Some(v);
        } else {
            src = src.wrapping_add(unit);
        }
        if word {
            bus.write32(dst, v, Access::N);
        } else {
            bus.write16(dst, v as u16, Access::N);
        }
        dst = dst.wrapping_add(unit);
    }
}

/// SWI 0Ch CpuFastSet: words in blocks of 8 (the count is rounded up to a multiple of 8,
/// GBATEK), each block one LDMIA (1N + 7S) and one STMIA (1N + 7S); a fill reads one word.
pub fn cpu_fast_set(bus: &mut Bus, src: u32, dst: u32, control: u32) {
    let count = (control & COUNT_MASK).next_multiple_of(FAST_BLOCK_WORDS);
    let fill = control & FIXED_SOURCE != 0;
    let read_bytes = if fill { 4 } else { count * 4 };
    if count == 0 || source_in_bios(src, read_bytes) {
        return;
    }
    let (mut src, mut dst) = (src & !3, dst & !3);
    let fill_value = fill.then(|| bus.read32(src, Access::N));
    let mut block = [0u32; FAST_BLOCK_WORDS as usize];
    for _ in 0..count / FAST_BLOCK_WORDS {
        for (i, slot) in block.iter_mut().enumerate() {
            *slot = match fill_value {
                Some(v) => v,
                None => {
                    let kind = if i == 0 { Access::N } else { Access::S };
                    let v = bus.read32(src, kind);
                    src = src.wrapping_add(4);
                    v
                }
            };
        }
        for (i, v) in block.iter().enumerate() {
            let kind = if i == 0 { Access::N } else { Access::S };
            bus.write32(dst, *v, kind);
            dst = dst.wrapping_add(4);
        }
    }
}

/// SWI 10h BitUnPack. `info` points to: u16 source length in bytes, u8 source unit width
/// (1, 2, 4, 8), u8 destination unit width (1, 2, 4, 8, 16, 32), u32 offset (bits 0-30) plus
/// the zero-data flag (bit 31). The offset is added to non-zero units, and to zero units too
/// when the flag is set. Output is written in 32-bit words (GBATEK). Units are taken from each
/// source byte starting at bit 0 and packed into the output from bit 0 (unverified order: the
/// usual little-endian convention, which 1bpp-to-4bpp font expansion relies on).
/// Returns an error message for unsupported widths (nothing is written then).
pub fn bit_unpack(bus: &mut Bus, src: u32, dst: u32, info: u32) -> Result<(), String> {
    let len = bus.read16(info, Access::N);
    let src_bits = bus.read8(info.wrapping_add(2), Access::S);
    let dst_bits = bus.read8(info.wrapping_add(3), Access::S);
    let data = bus.read32(info.wrapping_add(4), Access::S);
    if !matches!(src_bits, 1 | 2 | 4 | 8) || !matches!(dst_bits, 1 | 2 | 4 | 8 | 16 | 32) {
        return Err(format!(
            "BitUnPack with unsupported unit widths {src_bits} -> {dst_bits}: ignored"
        ));
    }
    let offset = data & 0x7FFF_FFFF;
    let zero_flag = data & 0x8000_0000 != 0;
    let src_mask = (1u32 << src_bits) - 1;
    let dst_mask = if dst_bits == 32 {
        u32::MAX
    } else {
        (1u32 << dst_bits) - 1
    };
    let mut dst = dst & !3;
    let mut out = 0u32;
    let mut out_bits = 0;
    for i in 0..len {
        let kind = if i == 0 { Access::N } else { Access::S };
        let byte = bus.read8(src.wrapping_add(i), kind);
        for shift in (0..8).step_by(src_bits as usize) {
            let mut v = (byte >> shift) & src_mask;
            if v != 0 || zero_flag {
                v = v.wrapping_add(offset);
            }
            out |= (v & dst_mask) << out_bits;
            out_bits += dst_bits;
            if out_bits == 32 {
                bus.write32(dst, out, Access::N);
                dst = dst.wrapping_add(4);
                out = 0;
                out_bits = 0;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge::Cartridge;

    pub(crate) fn bus() -> Bus {
        Bus::new(Cartridge::from_bytes(vec![0; 0x400]).unwrap(), Vec::new())
    }

    const EW: u32 = 0x0200_0000;
    const IW: u32 = 0x0300_0000;

    #[test]
    fn cpu_set_copy_and_fill_16_and_32() {
        let mut b = bus();
        for i in 0..8u32 {
            b.write32(EW + i * 4, 0x1111_0000 + i, Access::N);
        }
        cpu_set(&mut b, EW, IW, WORD_UNITS | 3);
        assert_eq!(b.peek32(IW + 8), 0x1111_0002);
        assert_eq!(b.peek32(IW + 12), 0, "exactly 3 words");
        cpu_set(&mut b, EW + 4, IW + 0x100, 5); // 5 halfwords
        assert_eq!(b.peek16(IW + 0x100), 0x0001);
        assert_eq!(b.peek16(IW + 0x102), 0x1111);
        assert_eq!(b.peek16(IW + 0x108), 0x0003);
        assert_eq!(b.peek16(IW + 0x10A), 0, "exactly 5 halfwords");
        cpu_set(&mut b, EW + 8, IW + 0x200, FIXED_SOURCE | WORD_UNITS | 4);
        assert_eq!(b.peek32(IW + 0x20C), 0x1111_0002, "fill");
        cpu_set(&mut b, EW + 2, IW + 0x300, FIXED_SOURCE | 2);
        assert_eq!(b.peek32(IW + 0x300), 0x1111_1111, "16-bit fill");
        // Bits above the 21-bit count are ignored (bit 23 here).
        cpu_set(&mut b, EW, IW + 0x400, WORD_UNITS | 1 << 23 | 1);
        assert_eq!(b.peek32(IW + 0x400), 0x1111_0000);
        assert_eq!(b.peek32(IW + 0x404), 0);
    }

    #[test]
    fn cpu_set_rejects_sources_in_the_bios() {
        let mut b = bus();
        b.write32(IW, 0xDEAD, Access::N);
        cpu_set(&mut b, 0x0000_0100, IW, WORD_UNITS | 1);
        assert_eq!(b.peek32(IW), 0xDEAD, "rejected: nothing written");
        cpu_fast_set(&mut b, 0x0000_0000, IW, 8);
        assert_eq!(b.peek32(IW), 0xDEAD);
    }

    #[test]
    fn cpu_fast_set_rounds_up_to_blocks_of_eight() {
        let mut b = bus();
        for i in 0..32u32 {
            b.write32(EW + i * 4, i + 1, Access::N);
        }
        cpu_fast_set(&mut b, EW, IW, 9);
        assert_eq!(b.peek32(IW + 15 * 4), 16, "9 words became 16");
        assert_eq!(b.peek32(IW + 16 * 4), 0);
        cpu_fast_set(&mut b, EW + 4, IW + 0x100, FIXED_SOURCE | 8);
        assert_eq!(b.peek32(IW + 0x100 + 7 * 4), 2, "fill");
        let before = b.cycles();
        cpu_fast_set(&mut b, IW, IW + 0x200, 8);
        // IWRAM: 8 reads + 8 writes, one cycle each.
        assert_eq!(b.cycles() - before, 16);
    }

    #[test]
    fn bit_unpack_1bpp_to_4bpp_with_offset() {
        let mut b = bus();
        b.write8(EW, 0b1000_0101, Access::N);
        b.write8(EW + 1, 0xFF, Access::N);
        // info: len 2, 1 -> 4 bits, offset 2 (non-zero units only).
        b.write16(EW + 0x10, 2, Access::N);
        b.write8(EW + 0x12, 1, Access::N);
        b.write8(EW + 0x13, 4, Access::N);
        b.write32(EW + 0x14, 2, Access::N);
        bit_unpack(&mut b, EW, IW, EW + 0x10).unwrap();
        // Bits LSB first: 1,0,1,0,0,0,0,1 -> 3,0,3,0,0,0,0,3 as nibbles from bit 0.
        assert_eq!(b.peek32(IW), 0x3000_0303);
        assert_eq!(b.peek32(IW + 4), 0x3333_3333);
        // Zero-data flag: zero units get the offset too.
        b.write32(EW + 0x14, 0x8000_0001, Access::N);
        bit_unpack(&mut b, EW, IW + 0x20, EW + 0x10).unwrap();
        assert_eq!(b.peek32(IW + 0x20), 0x2111_1212);
        // 8 -> 32 bits.
        b.write8(EW + 0x12, 8, Access::N);
        b.write8(EW + 0x13, 32, Access::N);
        b.write32(EW + 0x14, 0, Access::N);
        bit_unpack(&mut b, EW, IW + 0x40, EW + 0x10).unwrap();
        assert_eq!(b.peek32(IW + 0x40), 0x85);
        assert_eq!(b.peek32(IW + 0x44), 0xFF);
        b.write8(EW + 0x12, 3, Access::N);
        assert!(bit_unpack(&mut b, EW, IW, EW + 0x10).is_err());
    }
}
