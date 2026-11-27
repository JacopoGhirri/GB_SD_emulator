//! The I/O register map at 0x04000000 (GBATEK "GBA I/O Map"): one named row per register with
//! its width, which bits read back, which bits a write changes, and its power-on value.
//!
//! The bus turns this table into a per-halfword lookup ([`half_table`]); every I/O access goes
//! through it, so reserved bits stay zero and write-only registers read as GBATEK says
//! ("Unpredictable Things", "Reading from Unused or Write-Only I/O Ports"):
//! - a 32-bit fragment that is entirely unused and/or write-only reads as **open bus**;
//! - otherwise an unreadable halfword in it reads **zero**. GBATEK states this for the case where
//!   the *lower* half is readable; we apply it whichever half is readable (unverified for an
//!   upper-readable, lower-write-only word such as DMAxCNT_L/H).
//!
//! Registers whose hardware arrives in a later phase are plain storage with these masks: the
//! sound registers (phase G9). Their masks come from the GBATEK bit tables but are only exercised
//! once that component exists, hence the `STAND-IN` tag on that group. The LCD registers belong
//! to the PPU (phase G6): the bus applies these masks and forwards them.
//! The serial registers are plain storage for good: link cable is a non-goal (CLAUDE.md 1).
//!
//! Exclusions (no row): 0x4000136 IR register ("Ancient - Prototypes only"), 0x4700000 (3DS
//! only), and the "Not used" gaps, which read as open bus / zero by the rule above.

/// Register widths in bytes (WAVE_RAM is a 16-byte block).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IoReg {
    /// Offset from 0x04000000.
    pub addr: u32,
    pub name: &'static str,
    /// Size in bytes: 1, 2, 4 or 16.
    pub size: u32,
    /// False for write-only registers (GBATEK access column "W").
    pub readable: bool,
    /// Bits that read back (only meaningful when `readable`).
    pub read_mask: u32,
    /// Bits a CPU write changes (0 for read-only registers).
    pub write_mask: u32,
    /// Value at power-on. The post-BIOS values are applied by `bios::post_boot_io`.
    pub reset: u32,
}

const fn rw(addr: u32, name: &'static str, size: u32, mask: u32) -> IoReg {
    IoReg {
        addr,
        name,
        size,
        readable: true,
        read_mask: mask,
        write_mask: mask,
        reset: 0,
    }
}

const fn w(addr: u32, name: &'static str, size: u32, mask: u32) -> IoReg {
    IoReg {
        addr,
        name,
        size,
        readable: false,
        read_mask: 0,
        write_mask: mask,
        reset: 0,
    }
}

const fn r(addr: u32, name: &'static str, size: u32, mask: u32) -> IoReg {
    IoReg {
        addr,
        name,
        size,
        readable: true,
        read_mask: mask,
        write_mask: 0,
        reset: 0,
    }
}

/// The rotation/scaling parameters PA and PD power on as 1.0 (0x100, 8.8 fixed point), so an
/// untouched affine or bitmap BG shows unscaled. GBATEK gives no power-on value; this is mGBA's
/// behaviour, and bitmap-mode programs that never write BG2PA/PD (jsmolka's text library) need it
/// (unverified on hardware).
const fn identity_scale(reg: IoReg) -> IoReg {
    IoReg {
        reset: 0x100,
        ..reg
    }
}

/// Readable and writable with different masks.
const fn rw2(addr: u32, name: &'static str, size: u32, read: u32, write: u32) -> IoReg {
    IoReg {
        addr,
        name,
        size,
        readable: true,
        read_mask: read,
        write_mask: write,
        reset: 0,
    }
}

// ---- LCD (GBATEK "LCD I/O ..."): owned by `ppu/` (the PPU stores 0x000-0x057). ----
pub const DISPCNT: IoReg = rw2(0x000, "DISPCNT", 2, 0xFFFF, 0xFFF7); // bit 3: BIOS-only CGB flag
pub const GREENSWAP: IoReg = rw(0x002, "GREENSWAP", 2, 0x0001);
/// Bits 0-2 are status flags computed by the bus; bits 3-5 and 8-15 are stored.
pub const DISPSTAT: IoReg = rw2(0x004, "DISPSTAT", 2, 0xFF3F, 0xFF38);
pub const VCOUNT: IoReg = r(0x006, "VCOUNT", 2, 0x00FF);
/// Bit 13 (display-area overflow) exists only for the rotation/scaling layers BG2/BG3.
pub const BG0CNT: IoReg = rw(0x008, "BG0CNT", 2, 0xDFFF);
pub const BG1CNT: IoReg = rw(0x00A, "BG1CNT", 2, 0xDFFF);
pub const BG2CNT: IoReg = rw(0x00C, "BG2CNT", 2, 0xFFFF);
pub const BG3CNT: IoReg = rw(0x00E, "BG3CNT", 2, 0xFFFF);
pub const BG0HOFS: IoReg = w(0x010, "BG0HOFS", 2, 0x01FF);
pub const BG0VOFS: IoReg = w(0x012, "BG0VOFS", 2, 0x01FF);
pub const BG1HOFS: IoReg = w(0x014, "BG1HOFS", 2, 0x01FF);
pub const BG1VOFS: IoReg = w(0x016, "BG1VOFS", 2, 0x01FF);
pub const BG2HOFS: IoReg = w(0x018, "BG2HOFS", 2, 0x01FF);
pub const BG2VOFS: IoReg = w(0x01A, "BG2VOFS", 2, 0x01FF);
pub const BG3HOFS: IoReg = w(0x01C, "BG3HOFS", 2, 0x01FF);
pub const BG3VOFS: IoReg = w(0x01E, "BG3VOFS", 2, 0x01FF);
pub const BG2PA: IoReg = identity_scale(w(0x020, "BG2PA", 2, 0xFFFF));
pub const BG2PB: IoReg = w(0x022, "BG2PB", 2, 0xFFFF);
pub const BG2PC: IoReg = w(0x024, "BG2PC", 2, 0xFFFF);
pub const BG2PD: IoReg = identity_scale(w(0x026, "BG2PD", 2, 0xFFFF));
/// 28-bit signed fixed-point reference points.
pub const BG2X: IoReg = w(0x028, "BG2X", 4, 0x0FFF_FFFF);
pub const BG2Y: IoReg = w(0x02C, "BG2Y", 4, 0x0FFF_FFFF);
pub const BG3PA: IoReg = identity_scale(w(0x030, "BG3PA", 2, 0xFFFF));
pub const BG3PB: IoReg = w(0x032, "BG3PB", 2, 0xFFFF);
pub const BG3PC: IoReg = w(0x034, "BG3PC", 2, 0xFFFF);
pub const BG3PD: IoReg = identity_scale(w(0x036, "BG3PD", 2, 0xFFFF));
pub const BG3X: IoReg = w(0x038, "BG3X", 4, 0x0FFF_FFFF);
pub const BG3Y: IoReg = w(0x03C, "BG3Y", 4, 0x0FFF_FFFF);
pub const WIN0H: IoReg = w(0x040, "WIN0H", 2, 0xFFFF);
pub const WIN1H: IoReg = w(0x042, "WIN1H", 2, 0xFFFF);
pub const WIN0V: IoReg = w(0x044, "WIN0V", 2, 0xFFFF);
pub const WIN1V: IoReg = w(0x046, "WIN1V", 2, 0xFFFF);
pub const WININ: IoReg = rw(0x048, "WININ", 2, 0x3F3F);
pub const WINOUT: IoReg = rw(0x04A, "WINOUT", 2, 0x3F3F);
pub const MOSAIC: IoReg = w(0x04C, "MOSAIC", 2, 0xFFFF);
pub const BLDCNT: IoReg = rw(0x050, "BLDCNT", 2, 0x3FFF);
pub const BLDALPHA: IoReg = rw(0x052, "BLDALPHA", 2, 0x1F1F);
pub const BLDY: IoReg = w(0x054, "BLDY", 2, 0x001F);

// ---- Sound (GBATEK "GBA Sound Channel 1-4", "GBA Sound Control Registers").
// STAND-IN(phase 9): plain storage until the APU exists. Length and frequency fields are
// write-only, so the read masks are narrower than the write masks. ----
pub const SOUND1CNT_L: IoReg = rw(0x060, "SOUND1CNT_L", 2, 0x007F);
pub const SOUND1CNT_H: IoReg = rw2(0x062, "SOUND1CNT_H", 2, 0xFFC0, 0xFFFF);
pub const SOUND1CNT_X: IoReg = rw2(0x064, "SOUND1CNT_X", 2, 0x4000, 0xC7FF);
pub const SOUND2CNT_L: IoReg = rw2(0x068, "SOUND2CNT_L", 2, 0xFFC0, 0xFFFF);
pub const SOUND2CNT_H: IoReg = rw2(0x06C, "SOUND2CNT_H", 2, 0x4000, 0xC7FF);
pub const SOUND3CNT_L: IoReg = rw(0x070, "SOUND3CNT_L", 2, 0x00E0);
pub const SOUND3CNT_H: IoReg = rw2(0x072, "SOUND3CNT_H", 2, 0xE000, 0xE0FF);
pub const SOUND3CNT_X: IoReg = rw2(0x074, "SOUND3CNT_X", 2, 0x4000, 0xC7FF);
pub const SOUND4CNT_L: IoReg = rw2(0x078, "SOUND4CNT_L", 2, 0xFF00, 0xFF3F);
pub const SOUND4CNT_H: IoReg = rw2(0x07C, "SOUND4CNT_H", 2, 0x40FF, 0xC0FF);
pub const SOUNDCNT_L: IoReg = rw(0x080, "SOUNDCNT_L", 2, 0xFF77);
/// Bits 11 and 15 reset the FIFOs and are write-only ("W?" in GBATEK).
pub const SOUNDCNT_H: IoReg = rw2(0x082, "SOUNDCNT_H", 2, 0x770F, 0xFF0F);
/// Bits 0-3 are channel-on flags set by the APU (read-only); bit 7 is the master enable.
pub const SOUNDCNT_X: IoReg = rw2(0x084, "SOUNDCNT_X", 2, 0x008F, 0x0080);
pub const SOUNDBIAS: IoReg = rw(0x088, "SOUNDBIAS", 2, 0xC3FE);
/// Channel 3 wave pattern RAM (two banks; the bank switch is phase G9).
pub const WAVE_RAM: IoReg = rw(0x090, "WAVE_RAM", 16, 0xFFFF_FFFF);
pub const FIFO_A: IoReg = w(0x0A0, "FIFO_A", 4, 0xFFFF_FFFF);
pub const FIFO_B: IoReg = w(0x0A4, "FIFO_B", 4, 0xFFFF_FFFF);

// ---- DMA (GBATEK "GBA DMA Transfers"). SAD/DAD/CNT_L are write-only storage the channels copy
// on enable; CNT_H writes go to `dma.rs` through the bus. Source/destination are 27/28-bit
// depending on the channel (DMA0 cannot reach the GamePak); word counts 14/16-bit. ----
pub const DMA0SAD: IoReg = w(0x0B0, "DMA0SAD", 4, 0x07FF_FFFF);
pub const DMA0DAD: IoReg = w(0x0B4, "DMA0DAD", 4, 0x07FF_FFFF);
pub const DMA0CNT_L: IoReg = w(0x0B8, "DMA0CNT_L", 2, 0x3FFF);
pub const DMA0CNT_H: IoReg = rw(0x0BA, "DMA0CNT_H", 2, 0xF7E0);
pub const DMA1SAD: IoReg = w(0x0BC, "DMA1SAD", 4, 0x0FFF_FFFF);
pub const DMA1DAD: IoReg = w(0x0C0, "DMA1DAD", 4, 0x07FF_FFFF);
pub const DMA1CNT_L: IoReg = w(0x0C4, "DMA1CNT_L", 2, 0x3FFF);
pub const DMA1CNT_H: IoReg = rw(0x0C6, "DMA1CNT_H", 2, 0xF7E0);
pub const DMA2SAD: IoReg = w(0x0C8, "DMA2SAD", 4, 0x0FFF_FFFF);
pub const DMA2DAD: IoReg = w(0x0CC, "DMA2DAD", 4, 0x07FF_FFFF);
pub const DMA2CNT_L: IoReg = w(0x0D0, "DMA2CNT_L", 2, 0x3FFF);
pub const DMA2CNT_H: IoReg = rw(0x0D2, "DMA2CNT_H", 2, 0xF7E0);
pub const DMA3SAD: IoReg = w(0x0D4, "DMA3SAD", 4, 0x0FFF_FFFF);
pub const DMA3DAD: IoReg = w(0x0D8, "DMA3DAD", 4, 0x0FFF_FFFF);
pub const DMA3CNT_L: IoReg = w(0x0DC, "DMA3CNT_L", 2, 0xFFFF);
/// Bit 11 (Game Pak DRQ) exists on DMA3 only.
pub const DMA3CNT_H: IoReg = rw(0x0DE, "DMA3CNT_H", 2, 0xFFE0);

// ---- Timers (GBATEK "GBA Timers"): owned by `timer.rs`. Reading CNT_L gives the live counter,
// writing it sets the reload value. ----
pub const TM0CNT_L: IoReg = rw(0x100, "TM0CNT_L", 2, 0xFFFF);
pub const TM0CNT_H: IoReg = rw(0x102, "TM0CNT_H", 2, 0x00C7);
pub const TM1CNT_L: IoReg = rw(0x104, "TM1CNT_L", 2, 0xFFFF);
pub const TM1CNT_H: IoReg = rw(0x106, "TM1CNT_H", 2, 0x00C7);
pub const TM2CNT_L: IoReg = rw(0x108, "TM2CNT_L", 2, 0xFFFF);
pub const TM2CNT_H: IoReg = rw(0x10A, "TM2CNT_H", 2, 0x00C7);
pub const TM3CNT_L: IoReg = rw(0x10C, "TM3CNT_L", 2, 0xFFFF);
pub const TM3CNT_H: IoReg = rw(0x10E, "TM3CNT_H", 2, 0x00C7);

// ---- Serial (GBATEK "GBA Communication Ports"): plain storage, link cable is a non-goal.
// Full masks: the per-mode bit meanings do not matter without a partner. ----
pub const SIOMULTI0: IoReg = rw(0x120, "SIOMULTI0", 2, 0xFFFF); // also SIODATA32 low
pub const SIOMULTI1: IoReg = rw(0x122, "SIOMULTI1", 2, 0xFFFF); // also SIODATA32 high
pub const SIOMULTI2: IoReg = rw(0x124, "SIOMULTI2", 2, 0xFFFF);
pub const SIOMULTI3: IoReg = rw(0x126, "SIOMULTI3", 2, 0xFFFF);
pub const SIOCNT: IoReg = rw(0x128, "SIOCNT", 2, 0xFFFF);
pub const SIOMLT_SEND: IoReg = rw(0x12A, "SIOMLT_SEND", 2, 0xFFFF); // also SIODATA8
pub const RCNT: IoReg = rw(0x134, "RCNT", 2, 0xFFFF);
pub const JOYCNT: IoReg = rw(0x140, "JOYCNT", 2, 0xFFFF);
pub const JOY_RECV: IoReg = rw(0x150, "JOY_RECV", 4, 0xFFFF_FFFF);
pub const JOY_TRANS: IoReg = rw(0x154, "JOY_TRANS", 4, 0xFFFF_FFFF);
pub const JOYSTAT: IoReg = rw(0x158, "JOYSTAT", 2, 0xFFFF);

// ---- Keypad (GBATEK "GBA Keypad Input"): owned by `keypad.rs`. ----
pub const KEYINPUT: IoReg = r(0x130, "KEYINPUT", 2, 0x03FF);
pub const KEYCNT: IoReg = rw(0x132, "KEYCNT", 2, 0xC3FF);

// ---- Interrupts, wait states, power-down (GBATEK "GBA Interrupt Control", "GBA System
// Control"). IE/IF/IME are owned by `interrupts.rs`. ----
pub const IE: IoReg = rw(0x200, "IE", 2, 0x3FFF);
/// Write 1 to acknowledge (clear) a request bit.
pub const IF: IoReg = rw(0x202, "IF", 2, 0x3FFF);
/// Bit 15 is the read-only Game Pak type flag (0 = GBA cartridge); bit 13 is unused.
pub const WAITCNT: IoReg = rw(0x204, "WAITCNT", 2, 0x5FFF);
pub const IME: IoReg = rw(0x208, "IME", 2, 0x0001);
/// Bit 0: "first boot done" flag, set to 1 by the BIOS.
pub const POSTFLG: IoReg = rw(0x300, "POSTFLG", 1, 0x01);
/// Write-only. Any write halts the CPU; bit 7 selects stop instead of halt.
pub const HALTCNT: IoReg = w(0x301, "HALTCNT", 1, 0x80);
/// "Purpose unknown": the BIOS writes 0xFF here. Writes are accepted and have no effect.
pub const UNKNOWN_410: IoReg = w(0x410, "UNKNOWN_410", 1, 0x00);
/// Internal Memory Control, mirrored every 64 KiB across the I/O region (handled by the bus,
/// not stored in the 0x400-byte array). Bits 0-3, 5, 24-31 are read/writable.
pub const MEMCNT: IoReg = IoReg {
    addr: 0x800,
    name: "MEMCNT",
    size: 4,
    readable: true,
    read_mask: 0xFF00_002F,
    write_mask: 0xFF00_002F,
    reset: 0x0D00_0020,
};

/// Every register of GBATEK's GBA I/O map (see the module comment for the exclusions).
pub const IO_REGISTERS: &[IoReg] = &[
    DISPCNT,
    GREENSWAP,
    DISPSTAT,
    VCOUNT,
    BG0CNT,
    BG1CNT,
    BG2CNT,
    BG3CNT,
    BG0HOFS,
    BG0VOFS,
    BG1HOFS,
    BG1VOFS,
    BG2HOFS,
    BG2VOFS,
    BG3HOFS,
    BG3VOFS,
    BG2PA,
    BG2PB,
    BG2PC,
    BG2PD,
    BG2X,
    BG2Y,
    BG3PA,
    BG3PB,
    BG3PC,
    BG3PD,
    BG3X,
    BG3Y,
    WIN0H,
    WIN1H,
    WIN0V,
    WIN1V,
    WININ,
    WINOUT,
    MOSAIC,
    BLDCNT,
    BLDALPHA,
    BLDY,
    SOUND1CNT_L,
    SOUND1CNT_H,
    SOUND1CNT_X,
    SOUND2CNT_L,
    SOUND2CNT_H,
    SOUND3CNT_L,
    SOUND3CNT_H,
    SOUND3CNT_X,
    SOUND4CNT_L,
    SOUND4CNT_H,
    SOUNDCNT_L,
    SOUNDCNT_H,
    SOUNDCNT_X,
    SOUNDBIAS,
    WAVE_RAM,
    FIFO_A,
    FIFO_B,
    DMA0SAD,
    DMA0DAD,
    DMA0CNT_L,
    DMA0CNT_H,
    DMA1SAD,
    DMA1DAD,
    DMA1CNT_L,
    DMA1CNT_H,
    DMA2SAD,
    DMA2DAD,
    DMA2CNT_L,
    DMA2CNT_H,
    DMA3SAD,
    DMA3DAD,
    DMA3CNT_L,
    DMA3CNT_H,
    TM0CNT_L,
    TM0CNT_H,
    TM1CNT_L,
    TM1CNT_H,
    TM2CNT_L,
    TM2CNT_H,
    TM3CNT_L,
    TM3CNT_H,
    SIOMULTI0,
    SIOMULTI1,
    SIOMULTI2,
    SIOMULTI3,
    SIOCNT,
    SIOMLT_SEND,
    KEYINPUT,
    KEYCNT,
    RCNT,
    JOYCNT,
    JOY_RECV,
    JOY_TRANS,
    JOYSTAT,
    IE,
    IF,
    WAITCNT,
    IME,
    POSTFLG,
    HALTCNT,
    UNKNOWN_410,
    MEMCNT,
];

/// Size of the plain register storage (0x04000000-0x040003FF).
pub const IO_SIZE: usize = 0x400;
/// The internal memory control register repeats every 64 KiB of the I/O region.
pub const MEMCNT_MIRROR_MASK: u32 = 0xFFFF;

/// One halfword of the register file as the bus sees it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HalfInfo {
    pub readable: bool,
    pub read_mask: u16,
    pub write_mask: u16,
}

/// Per-halfword view of [`IO_REGISTERS`] for offsets 0..[`IO_SIZE`] (`None` = not mapped).
/// Byte-sized registers sharing a halfword (POSTFLG/HALTCNT) are merged.
pub fn half_table() -> Vec<Option<HalfInfo>> {
    let mut table: Vec<Option<HalfInfo>> = vec![None; IO_SIZE / 2];
    for reg in IO_REGISTERS {
        if reg.addr as usize >= IO_SIZE {
            continue; // MEMCNT lives outside the array
        }
        for byte in 0..reg.size {
            let off = reg.addr + byte;
            let shift = (byte % 4) * 8;
            let read = ((reg.read_mask >> shift) & 0xFF) as u16;
            let write = ((reg.write_mask >> shift) & 0xFF) as u16;
            let lane = (off & 1) * 8;
            let entry = table[(off / 2) as usize].get_or_insert(HalfInfo::default());
            entry.readable |= reg.readable;
            if reg.readable {
                entry.read_mask |= read << lane;
            }
            entry.write_mask |= write << lane;
        }
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_are_sorted_aligned_and_do_not_overlap() {
        let mut end = 0;
        for reg in IO_REGISTERS {
            assert!(
                reg.addr >= end,
                "{} overlaps the previous register",
                reg.name
            );
            assert_eq!(reg.addr % reg.size.min(4), 0, "{} misaligned", reg.name);
            end = reg.addr + reg.size;
        }
    }

    #[test]
    fn half_table_merges_widths() {
        let t = half_table();
        let get = |off: usize| t[off / 2].unwrap();
        // 32-bit write-only register: two unreadable halves.
        assert!(!get(0x28).readable && !get(0x2A).readable);
        assert_eq!(get(0x2A).write_mask, 0x0FFF);
        // POSTFLG (R/W bit 0) and HALTCNT (W) share a halfword.
        assert!(get(0x300).readable);
        assert_eq!(get(0x300).read_mask, 0x0001);
        assert_eq!(get(0x300).write_mask, 0x8001);
        assert_eq!(t[0x4E / 2], None, "0x4E is not used");
        assert!(get(0x90).readable && get(0x9E).readable, "WAVE_RAM block");
    }
}
