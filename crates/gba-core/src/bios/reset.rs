//! SWI 01h RegisterRamReset (GBATEK "BIOS Reset Functions").

use crate::bus::{Bus, REG_DISPCNT, REG_IF, REG_POSTFLG};
use crate::io::{self, IO_SIZE};

// ResetFlags bits (GBATEK).
const CLEAR_EWRAM: u32 = 1 << 0;
const CLEAR_IWRAM: u32 = 1 << 1;
const CLEAR_PALETTE: u32 = 1 << 2;
const CLEAR_VRAM: u32 = 1 << 3;
const CLEAR_OAM: u32 = 1 << 4;
const RESET_SIO: u32 = 1 << 5;
const RESET_SOUND: u32 = 1 << 6;
const RESET_OTHER: u32 = 1 << 7;

const EWRAM: (u32, u32) = (0x0200_0000, 256 * 1024);
/// IWRAM "excluding last 200h bytes" (the BIOS RAM area at 0x3007E00).
const IWRAM: (u32, u32) = (0x0300_0000, 0x7E00);
const PALETTE: (u32, u32) = (0x0500_0000, 1024);
const VRAM: (u32, u32) = (0x0600_0000, 96 * 1024);
const OAM: (u32, u32) = (0x0700_0000, 1024);

/// GBATEK: "The function always switches the screen into forced blank by setting
/// DISPCNT=0080h".
const DISPCNT_FORCED_BLANK: u16 = 0x0080;
/// RCNT: "Reset SIO registers ... switches to general purpose mode" (RCNT bits 14-15 = 2).
const RCNT_GENERAL_PURPOSE: u16 = 0x8000;
const REG_RCNT: u32 = io::RCNT.addr;

/// Which reset group an I/O register belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Sio,
    Sound,
    Other,
}

fn group(addr: u32) -> Group {
    match addr {
        0x060..=0x0AF => Group::Sound,
        0x120..=0x12F | 0x134..=0x15F => Group::Sio,
        _ => Group::Other,
    }
}

pub fn register_ram_reset(bus: &mut Bus, flags: u32) {
    for (bit, (start, len)) in [
        (CLEAR_EWRAM, EWRAM),
        (CLEAR_IWRAM, IWRAM),
        (CLEAR_PALETTE, PALETTE),
        (CLEAR_VRAM, VRAM),
        (CLEAR_OAM, OAM),
    ] {
        if flags & bit != 0 {
            bus.clear_memory(start, len);
        }
    }
    // Registers: every writable register of the selected groups is written with its power-on
    // value (`IoReg::reset`: zero, or 0x100 for BGxPA/PD), through
    // the normal write path so that components react (timers stop, DMA channels disable).
    // Which registers "all other registers" covers exactly is unverified; we take every
    // writable row of the I/O table except POSTFLG/HALTCNT (a write to HALTCNT would halt).
    let wanted = |g: Group| match g {
        Group::Sio => flags & RESET_SIO != 0,
        Group::Sound => flags & RESET_SOUND != 0,
        Group::Other => flags & RESET_OTHER != 0,
    };
    for reg in io::IO_REGISTERS {
        if reg.write_mask == 0 || reg.addr as usize >= IO_SIZE || reg.addr == REG_POSTFLG {
            continue;
        }
        // Sound is reset as a whole below: writing zeros through the normal path would push
        // samples into the FIFOs and touch only the wave RAM bank that is not playing.
        if group(reg.addr) == Group::Sound || !wanted(group(reg.addr)) {
            continue;
        }
        for off in (reg.addr..reg.addr + reg.size.max(2)).step_by(2) {
            // IF acknowledges with ones: "reset" means clearing every pending request. Other
            // registers get their power-on value (zero except BGxPA/PD = 0x100; unverified).
            let shift = (off - reg.addr) % 4 * 8;
            let value = if off == REG_IF {
                0xFFFF
            } else {
                (reg.reset >> shift) as u16
            };
            bus.io_reset_write(off, value);
        }
    }
    if flags & RESET_SIO != 0 {
        bus.io_reset_write(REG_RCNT, RCNT_GENERAL_PURPOSE);
    }
    if flags & RESET_SOUND != 0 {
        bus.reset_sound();
    }
    bus.io_reset_write(REG_DISPCNT, DISPCNT_FORCED_BLANK);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::{Access, REG_TM0CNT_L};
    use crate::cartridge::Cartridge;

    const IO: u32 = 0x0400_0000;
    const REG_SOUND1CNT_L: u32 = 0x060;
    const REG_SOUNDCNT_X: u32 = 0x084;

    fn dirty_bus() -> Bus {
        let mut b = Bus::new(Cartridge::from_bytes(vec![0; 0x400]).unwrap(), Vec::new());
        for addr in [
            0x0200_0000,
            0x0203_FFFC,
            0x0300_0000,
            0x0300_7DFC,
            0x0300_7E00,
            0x0300_7FFC,
            0x0500_0000,
            0x0601_7FFC,
            0x0700_03FC,
        ] {
            b.write32(addr, 0xFFFF_FFFF, Access::N);
        }
        b.write16(IO + REG_SOUNDCNT_X, 0x80, Access::N); // PSG registers need the master enable
        b.write16(IO + REG_SOUND1CNT_L, 0x7F, Access::N);
        b.write16(IO + REG_RCNT, 0x0001, Access::N);
        b.write32(IO + REG_TM0CNT_L, 0x0080_1234, Access::N); // timer 0 running
        b.write16(IO + REG_DISPCNT, 0x0403, Access::N);
        b
    }

    #[test]
    fn flags_zero_only_forces_blank() {
        let mut b = dirty_bus();
        register_ram_reset(&mut b, 0);
        assert_eq!(b.peek16(IO + REG_DISPCNT), DISPCNT_FORCED_BLANK);
        assert_eq!(b.peek32(0x0200_0000), 0xFFFF_FFFF);
        assert_eq!(b.peek16(IO + REG_SOUND1CNT_L), 0x7F);
        assert_eq!(b.peek16(IO + REG_TM0CNT_L + 2), 0x0080);
    }

    #[test]
    fn every_flag_clears_its_area() {
        let mut b = dirty_bus();
        register_ram_reset(&mut b, 0xFF);
        for addr in [
            0x0200_0000,
            0x0203_FFFC,
            0x0300_0000,
            0x0300_7DFC,
            0x0500_0000,
            0x0601_7FFC,
            0x0700_03FC,
        ] {
            assert_eq!(b.peek32(addr), 0, "{addr:#x}");
        }
        // "excluding last 200h bytes" of IWRAM.
        assert_eq!(b.peek32(0x0300_7E00), 0xFFFF_FFFF);
        assert_eq!(b.peek32(0x0300_7FFC), 0xFFFF_FFFF);
        assert_eq!(b.peek16(IO + REG_SOUND1CNT_L), 0);
        assert_eq!(b.peek16(IO + REG_RCNT), RCNT_GENERAL_PURPOSE);
        assert_eq!(b.peek16(IO + REG_TM0CNT_L + 2), 0, "timer stopped");
        assert_eq!(b.peek16(IO + REG_DISPCNT), DISPCNT_FORCED_BLANK);
    }
}
