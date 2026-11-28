//! The Game Pak prefetch buffer (WAITCNT bit 14; GBATEK "GBA GamePak Prefetch"), phase G12.
//!
//! While the CPU runs code from cartridge ROM and is *not* using the Game Pak bus (internal
//! cycles, accesses to other memory, opcodes served from this buffer), the cartridge interface
//! keeps reading the following halfwords into a buffer of eight. An opcode fetch that finds its
//! halfwords here costs one cycle instead of the ROM wait states. GBATEK gives the outline; the
//! finer rules come from the READMEs of the alyosha-tas `prefetcher/` test ROMs (measured on
//! hardware) or, where marked, from experiments against those ROMs (docs/log/gba-12.md):
//! - a branch empties the buffer, and with an empty buffer the branch target is a normal
//!   non-sequential access even if the unit was about to read that address (README); a branch
//!   to the next *buffered* halfword keeps the buffer (experiment);
//! - when the buffer is full the unit pauses until the buffer is empty again and then restarts
//!   with non-sequential timing (README);
//! - at a 128 KiB boundary the unit stops as if the buffer were full (README);
//! - a CPU or DMA data access to the Game Pak takes the bus: the halfword being read is lost,
//!   the buffer is kept, and the unit restarts with sequential timing (experiment: a
//!   non-sequential restart put most measurements 2 cycles high).
//!
//! What the model does not get right yet is listed in docs/ACCURACY.md (G12 triage). It counts
//! halfwords; the ROM costs of one halfword (sequential and non-sequential) come from `Bus`,
//! which owns WAITCNT, and this module only keeps the buffer state.

use crate::state::{StateError, StateReader, StateWriter};

/// Eight 16-bit entries (GBATEK).
pub const CAPACITY: u32 = 8;
/// The Game Pak forces a non-sequential access at each 128 KiB block (GBATEK "GBA System Control").
const BLOCK_MASK: u32 = 0x1_FFFF;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prefetch {
    /// Address of the oldest buffered halfword: the only opcode address the buffer can serve.
    head: u32,
    /// Halfwords in the buffer, 0..=CAPACITY. Meaningful only while `valid`.
    count: u32,
    /// The buffer describes real data behind `head` (false after a flush).
    valid: bool,
    /// The unit is reading the halfword at `head + 2 * count`.
    active: bool,
    /// Cycles already spent on that halfword.
    elapsed: u32,
    /// The halfword in flight uses non-sequential timing (restart after a pause).
    restart_n: bool,
}

/// Costs of one ROM halfword access at the prefetcher's address, from WAITCNT.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HalfCost {
    pub seq: u32,
    pub nonseq: u32,
}

impl Prefetch {
    pub fn new() -> Prefetch {
        Prefetch::default()
    }

    /// Forget everything (prefetch disabled, opcode fetched elsewhere).
    pub fn flush(&mut self) {
        *self = Prefetch::default();
    }

    /// The CPU refills its pipeline at `target`. A target that is the next buffered halfword
    /// keeps the buffer (alyosha-tas `prefetch_full_thumb` 1c and `prefetcher_branch_thumb` 1c
    /// measure the saving); with an empty buffer even that target is fetched normally, as
    /// non-sequential (`prefetcher/readme.txt`). Any other target empties the buffer.
    pub fn branch(&mut self, target: u32) {
        if !(self.valid && self.count > 0 && target == self.head) {
            self.flush();
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    /// The address the unit reads next (its wait states are the ones that apply).
    pub fn read_addr(&self) -> u32 {
        self.next_addr()
    }

    fn next_addr(&self) -> u32 {
        self.head.wrapping_add(2 * self.count)
    }

    fn duty(&self, cost: HalfCost) -> u32 {
        if self.restart_n {
            cost.nonseq
        } else {
            cost.seq
        }
    }

    /// `cycles` pass in which the Game Pak bus is free: the unit keeps reading.
    pub fn run(&mut self, mut cycles: u32, cost: HalfCost) {
        while self.active && cycles > 0 {
            let duty = self.duty(cost);
            let step = (duty - self.elapsed).min(cycles);
            self.elapsed += step;
            cycles -= step;
            if self.elapsed == duty {
                self.elapsed = 0;
                self.restart_n = false;
                self.count += 1;
                if self.count == CAPACITY || self.next_addr() & BLOCK_MASK == 0 {
                    self.active = false;
                }
            }
        }
    }

    /// An opcode fetch of `halves` halfwords (1 = Thumb, 2 = ARM) at `addr` in ROM. Returns the
    /// cycles it costs if the buffer serves it, or `None` on a miss: the caller then charges a
    /// normal ROM access and calls [`Prefetch::start_after`].
    pub fn fetch(&mut self, addr: u32, halves: u32, cost: HalfCost) -> Option<u32> {
        if !self.valid || addr != self.head {
            return None;
        }
        let mut wait = 0;
        if self.count < halves {
            if !self.active {
                return None;
            }
            // Nothing buffered and the unit has not started on this halfword: the CPU reads it
            // directly, with the unit's timing (non-sequential after a pause), and the unit
            // carries on behind it (experiment: going through the buffer here charged one cycle
            // too many on the refill after every branch).
            if self.count == 0 && self.elapsed == 0 {
                let first = self.duty(cost);
                let cycles = first + (halves - 1) * cost.seq;
                self.start_after(addr.wrapping_add(2 * halves));
                return Some(cycles);
            }
            // The opcode is (partly) still on its way: wait for the unit to bring it in.
            while self.count < halves && self.active {
                let left = self.duty(cost) - self.elapsed;
                wait += left;
                self.run(left, cost);
            }
            if self.count < halves {
                return None;
            }
        }
        self.count -= halves;
        self.head = self.head.wrapping_add(2 * halves);
        // Reading from the buffer takes one cycle, during which the Game Pak bus stays free. This
        // holds after a wait too: handing the halfword over in its arrival cycle instead put
        // every alyosha prefetcher measurement one cycle low (experiment, docs/log/gba-12.md).
        let read = 1;
        self.run(read, cost);
        if self.count == 0 && !self.active {
            self.resume_after_pause();
        }
        Some(wait + read)
    }

    /// After a miss fetched the opcode ending just before `next`: start reading from there.
    pub fn start_after(&mut self, next: u32) {
        *self = Prefetch {
            head: next,
            count: 0,
            valid: true,
            active: next & BLOCK_MASK != 0,
            elapsed: 0,
            restart_n: false,
        };
    }

    /// A pause (full buffer or block boundary) ends when the CPU has emptied the buffer; the
    /// first read after it is non-sequential (prefetcher README).
    fn resume_after_pause(&mut self) {
        self.active = true;
        self.elapsed = 0;
        self.restart_n = true;
    }

    /// A data access (CPU or DMA) used the Game Pak bus: the halfword in flight is lost. The
    /// restart is sequential (experiment, see the module comment), so `restart_n` is cleared.
    pub fn bus_taken(&mut self) {
        if self.valid {
            self.elapsed = 0;
            self.restart_n = false;
            if !self.active && self.count < CAPACITY && self.next_addr() & BLOCK_MASK != 0 {
                self.active = true;
            }
        }
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        w.u32(self.head);
        w.u32(self.count);
        w.bool(self.valid);
        w.bool(self.active);
        w.u32(self.elapsed);
        w.bool(self.restart_n);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        let p = Prefetch {
            head: r.u32()?,
            count: r.u32()?,
            valid: r.bool()?,
            active: r.bool()?,
            elapsed: r.u32()?,
            restart_n: r.bool()?,
        };
        // A damaged count or progress value could make `run` misbehave; refuse it.
        if p.count > CAPACITY || p.elapsed > MAX_HALF_COST {
            return Err(StateError::Corrupt("prefetch buffer out of range"));
        }
        *self = p;
        Ok(())
    }
}

/// The slowest ROM halfword: 1 cycle + 8 wait states.
const MAX_HALF_COST: u32 = 9;

#[cfg(test)]
mod tests {
    use super::*;

    /// WAITCNT 0x4014's WS0 timing: N = 4 cycles, S = 2.
    const COST: HalfCost = HalfCost { seq: 2, nonseq: 4 };

    #[test]
    fn idle_cycles_fill_the_buffer_and_hits_cost_one_cycle() {
        let mut p = Prefetch::new();
        p.start_after(0x0800_0002);
        p.run(6, COST); // three halfwords
        assert_eq!(p.fetch(0x0800_0002, 1, COST), Some(1));
        assert_eq!(p.fetch(0x0800_0004, 1, COST), Some(1));
        // The third is there; the fourth was half-read during the two hit cycles.
        assert_eq!(p.fetch(0x0800_0006, 1, COST), Some(1));
        assert_eq!(p.fetch(0x0800_0008, 1, COST), Some(1));
    }

    #[test]
    fn a_wrong_address_misses() {
        let mut p = Prefetch::new();
        p.start_after(0x0800_0002);
        p.run(10, COST);
        assert_eq!(p.fetch(0x0800_0010, 1, COST), None);
    }

    #[test]
    fn a_fetch_waits_for_the_halfword_in_flight() {
        let mut p = Prefetch::new();
        p.start_after(0x0800_0002);
        p.run(1, COST);
        // One cycle left on the first halfword, then the one-cycle read.
        assert_eq!(p.fetch(0x0800_0002, 1, COST), Some(2));
    }

    #[test]
    fn arm_fetches_take_two_halfwords() {
        let mut p = Prefetch::new();
        p.start_after(0x0800_0004);
        p.run(2, COST);
        // One halfword buffered: wait 2 more cycles for the second, then read.
        assert_eq!(p.fetch(0x0800_0004, 2, COST), Some(3));
    }

    #[test]
    fn a_full_buffer_pauses_and_restarts_non_sequential() {
        let mut p = Prefetch::new();
        p.start_after(0x0800_0002);
        p.run(100, COST);
        assert_eq!(p.count, CAPACITY);
        assert!(!p.active);
        for i in 0..CAPACITY {
            assert_eq!(p.fetch(0x0800_0002 + 2 * i, 1, COST), Some(1));
        }
        // Empty again: the CPU reads the next halfword directly, non-sequential (4 cycles), and
        // the unit carries on behind it with sequential timing.
        assert_eq!(p.fetch(0x0800_0012, 1, COST), Some(4));
        p.run(2, COST);
        assert_eq!(p.fetch(0x0800_0014, 1, COST), Some(1));
    }

    #[test]
    fn right_after_a_miss_the_next_fetch_is_a_plain_sequential_read() {
        let mut p = Prefetch::new();
        p.start_after(0x0800_0002);
        assert_eq!(p.fetch(0x0800_0002, 1, COST), Some(2));
        assert_eq!(
            p.fetch(0x0800_0004, 2, COST),
            Some(4),
            "ARM: two sequential halves"
        );
    }

    #[test]
    fn a_branch_to_the_next_buffered_halfword_keeps_the_buffer() {
        let mut p = Prefetch::new();
        p.start_after(0x0800_0010);
        p.run(4, COST);
        p.branch(0x0800_0010);
        assert_eq!(p.fetch(0x0800_0010, 1, COST), Some(1));
        // Any other target, or an empty buffer, flushes.
        p.branch(0x0800_0100);
        assert_eq!(p.fetch(0x0800_0100, 1, COST), None);
        p.start_after(0x0800_0020);
        p.branch(0x0800_0020);
        assert_eq!(p.fetch(0x0800_0020, 1, COST), None);
    }

    #[test]
    fn a_game_pak_data_access_loses_the_halfword_in_flight_only() {
        let mut p = Prefetch::new();
        p.start_after(0x0800_0002);
        p.run(3, COST); // one halfword in, the second half-read
        p.bus_taken();
        assert_eq!(p.count, 1);
        assert_eq!(p.elapsed, 0);
        assert!(p.active && !p.restart_n);
        assert_eq!(p.fetch(0x0800_0002, 1, COST), Some(1));
    }

    #[test]
    fn the_unit_stops_at_a_128k_boundary() {
        let mut p = Prefetch::new();
        p.start_after(0x0801_FFFC);
        p.run(100, COST);
        assert_eq!(p.count, 2);
        assert!(!p.active);
    }

    #[test]
    fn state_round_trip_and_damage() {
        let mut p = Prefetch::new();
        p.start_after(0x0800_0100);
        p.run(5, COST);
        let mut w = StateWriter::new();
        p.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut q = Prefetch::new();
        q.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(p, q);
        let mut bad = bytes.clone();
        bad[4] = 9; // count
        assert!(Prefetch::new()
            .load_state(&mut StateReader::new(&bad))
            .is_err());
    }
}
