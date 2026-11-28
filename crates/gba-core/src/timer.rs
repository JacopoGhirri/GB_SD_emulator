//! The four 16-bit timers (GBATEK "GBA Timers").
//!
//! Each timer counts up at the system clock divided by its prescaler (1, 64, 256 or 1024), or,
//! in count-up (cascade) mode, once per overflow of the timer below it (not timer 0). On
//! overflow it reloads from its reload register, may request an interrupt, and clocks the next
//! timer if that one cascades. Overflows of timers 0/1 also clock the sound FIFOs:
//! [`Timers::run_until`] reports each overflow, with its cycle, to a callback.
//!
//! # Lazy counting
//! A running prescaled timer is not incremented cycle by cycle. It stores the counter value at a
//! base cycle; a read computes `counter + (now - base) / prescaler`, and the cycle of the next
//! overflow is known in advance, so the bus only has to wake the timers at that cycle (the event
//! horizon, CLAUDE.md 4.2). Cascaded timers change only when the timer below overflows, so they
//! store their counter directly.
//!
//! # Register semantics (GBATEK)
//! - Writing TMxCNT_L sets the reload value only; reading it returns the live counter.
//! - The reload is copied into the counter when the start bit goes 0 -> 1 and on overflow. A
//!   32-bit write of reload + start uses the new reload (the bus writes the low half first).
//!
//! # Unverified choices (GBATEK is silent; G12 tried start delays 0-3 against the alyosha-tas
//! timer ROMs and found no evidence for any, docs/log/gba-12.md)
//! - [`TIMER_START_DELAY`] = 0: the timer starts counting at the cycle of the write.
//! - The prescaler phase is relative to the start (or to the last control change that alters
//!   the timing), not to a free-running system divider.
//! - Changing the prescaler or cascade bit of a running timer keeps the current counter value
//!   and restarts the prescaler phase.

use crate::interrupts::{Interrupts, Irq};
use crate::state::{StateError, StateReader, StateWriter};

pub const TIMER_COUNT: usize = 4;
/// Cycles between the start bit being written and the first prescaler phase (unverified, see above).
pub const TIMER_START_DELAY: u64 = 0;
/// TMxCNT_H bits.
pub const CNT_PRESCALER: u16 = 0x0003;
pub const CNT_CASCADE: u16 = 1 << 2;
pub const CNT_IRQ: u16 = 1 << 6;
pub const CNT_START: u16 = 1 << 7;
pub const CNT_MASK: u16 = 0x00C7;
/// Prescaler selection 0-3 -> divider (GBATEK: F/1, F/64, F/256, F/1024).
const PRESCALERS: [u64; 4] = [1, 64, 256, 1024];
/// A 16-bit counter overflows after 0x10000 - counter increments.
const COUNTER_RANGE: u64 = 0x1_0000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Timer {
    reload: u16,
    control: u16,
    /// Counter value at `base` (prescaled running timers), or the counter itself otherwise.
    counter: u16,
    base: u64,
}

impl Timer {
    fn started(&self) -> bool {
        self.control & CNT_START != 0
    }

    /// Timer 0 ignores the count-up bit ("Not used in TM0CNT_H").
    fn cascades(&self, index: usize) -> bool {
        index != 0 && self.control & CNT_CASCADE != 0
    }

    fn prescaler(&self) -> u64 {
        PRESCALERS[(self.control & CNT_PRESCALER) as usize]
    }

    /// Counting on the clock (started and not cascaded).
    fn clocked(&self, index: usize) -> bool {
        self.started() && !self.cascades(index)
    }

    fn value_at(&self, index: usize, now: u64) -> u16 {
        if !self.clocked(index) || now < self.base {
            return self.counter;
        }
        let ticks = (now - self.base) / self.prescaler();
        // Overflows are processed at their cycle, so `ticks` never reaches the overflow here.
        (u64::from(self.counter) + ticks) as u16
    }

    fn overflow_cycle(&self, index: usize) -> Option<u64> {
        if !self.clocked(index) {
            return None;
        }
        let ticks = COUNTER_RANGE - u64::from(self.counter);
        Some(self.base + ticks * self.prescaler())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Timers {
    timers: [Timer; TIMER_COUNT],
}

impl Timers {
    pub fn new() -> Timers {
        Timers::default()
    }

    /// TMxCNT_L read: the live counter.
    pub fn counter(&self, index: usize, now: u64) -> u16 {
        self.timers[index].value_at(index, now)
    }

    pub fn control(&self, index: usize) -> u16 {
        self.timers[index].control
    }

    /// TMxCNT_L write: the reload value only.
    pub fn write_reload(&mut self, index: usize, value: u16) {
        self.timers[index].reload = value;
    }

    /// TMxCNT_H write at cycle `now`.
    pub fn write_control(&mut self, index: usize, value: u16, now: u64) {
        let t = &mut self.timers[index];
        let old = *t;
        let current = old.value_at(index, now);
        t.control = value & CNT_MASK;
        let timing_bits = CNT_PRESCALER | CNT_CASCADE | CNT_START;
        if !old.started() && t.started() {
            t.counter = t.reload;
            t.base = now + TIMER_START_DELAY;
        } else if (old.control ^ t.control) & timing_bits != 0 {
            // Stopped (freeze the counter), or the prescaler / cascade changed while running.
            t.counter = current;
            t.base = now;
        }
    }

    /// True if the timers are in a state `run_until(now)` could have left: every running timer
    /// started at or before `now` and its next overflow is still to come. A loaded state that
    /// breaks this would make the catch-up loop crawl through billions of overflows.
    pub fn schedule_ok(&self, now: u64) -> bool {
        (0..TIMER_COUNT).all(|i| {
            let t = &self.timers[i];
            match t.overflow_cycle(i) {
                Some(at) => t.base <= now + TIMER_START_DELAY && at > now,
                None => true,
            }
        })
    }

    /// Cycle of the earliest pending overflow, `u64::MAX` if none.
    pub fn next_event(&self) -> u64 {
        (0..TIMER_COUNT)
            .filter_map(|i| self.timers[i].overflow_cycle(i))
            .min()
            .unwrap_or(u64::MAX)
    }

    /// Process every overflow up to and including cycle `now`, in time order; overflows at the
    /// same cycle are processed timer 0 first, so a cascade chain sees its lower timer's overflow
    /// before its own (prescaled) one at that cycle. `on_overflow(timer, cycle)` is called once
    /// per overflow, in that order (the sound FIFOs pop one sample per overflow, and one long
    /// tick may cover several). Returns the bit set of timers that overflowed.
    pub fn run_until(
        &mut self,
        now: u64,
        irq: &mut Interrupts,
        mut on_overflow: impl FnMut(usize, u64),
    ) -> u8 {
        let mut overflowed = 0u8;
        loop {
            let at = self.next_event();
            if at > now {
                return overflowed;
            }
            let mut at_this_cycle = 0u8;
            for i in 0..TIMER_COUNT {
                if self.timers[i].overflow_cycle(i) == Some(at) {
                    let t = &mut self.timers[i];
                    t.counter = t.reload;
                    t.base = at;
                    at_this_cycle |= self.overflow(i, at, irq);
                }
            }
            for i in 0..TIMER_COUNT {
                if at_this_cycle & (1 << i) != 0 {
                    on_overflow(i, at);
                }
            }
            overflowed |= at_this_cycle;
        }
    }

    /// Side effects of timer `index` overflowing at `at`: IRQ, and the cascade into the next.
    fn overflow(&mut self, index: usize, at: u64, irq: &mut Interrupts) -> u8 {
        let mut overflowed = 1u8 << index;
        if self.timers[index].control & CNT_IRQ != 0 {
            irq.request(Irq::timer(index), at);
        }
        let next = index + 1;
        if next < TIMER_COUNT && self.timers[next].started() && self.timers[next].cascades(next) {
            let t = &mut self.timers[next];
            let (value, wrapped) = t.counter.overflowing_add(1);
            t.counter = value;
            if wrapped {
                t.counter = t.reload;
                overflowed |= self.overflow(next, at, irq);
            }
        }
        overflowed
    }

    pub fn save_state(&self, w: &mut StateWriter) {
        for t in &self.timers {
            w.u16(t.reload);
            w.u16(t.control);
            w.u16(t.counter);
            w.u64(t.base);
        }
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        for t in &mut self.timers {
            t.reload = r.u16()?;
            t.control = r.u16()? & CNT_MASK;
            t.counter = r.u16()?;
            t.base = r.u64()?;
        }
        Ok(())
    }
}

/// TEST-ONLY: the slow reference for the event-horizon equivalence test. It knows nothing about
/// horizons or lazy arithmetic: each timer has an explicit prescaler counter that is stepped once
/// per cycle, exactly as the hardware description reads.
#[cfg(test)]
#[derive(Clone, Debug, Default)]
pub struct ReferenceTimers {
    reload: [u16; TIMER_COUNT],
    control: [u16; TIMER_COUNT],
    counter: [u16; TIMER_COUNT],
    /// Cycles since the last prescaler tick.
    phase: [u64; TIMER_COUNT],
}

#[cfg(test)]
impl ReferenceTimers {
    pub fn counter(&self, index: usize) -> u16 {
        self.counter[index]
    }

    pub fn control(&self, index: usize) -> u16 {
        self.control[index]
    }

    pub fn write_reload(&mut self, index: usize, value: u16) {
        self.reload[index] = value;
    }

    pub fn write_control(&mut self, index: usize, value: u16) {
        let old = self.control[index];
        let new = value & CNT_MASK;
        self.control[index] = new;
        let timing_bits = CNT_PRESCALER | CNT_CASCADE | CNT_START;
        if old & CNT_START == 0 && new & CNT_START != 0 {
            self.counter[index] = self.reload[index];
            self.phase[index] = 0;
        } else if (old ^ new) & timing_bits != 0 {
            self.phase[index] = 0;
        }
    }

    /// One system clock cycle; `now` is the cycle that just completed. Returns the bit set of
    /// timers that overflowed in it.
    pub fn step_cycle(&mut self, now: u64, irq: &mut Interrupts) -> u8 {
        let mut overflowed = 0;
        for i in 0..TIMER_COUNT {
            let c = self.control[i];
            let cascade = i != 0 && c & CNT_CASCADE != 0;
            if c & CNT_START == 0 || cascade {
                continue;
            }
            self.phase[i] += 1;
            if self.phase[i] == PRESCALERS[(c & CNT_PRESCALER) as usize] {
                self.phase[i] = 0;
                overflowed |= self.increment(i, now, irq);
            }
        }
        overflowed
    }

    fn increment(&mut self, i: usize, now: u64, irq: &mut Interrupts) -> u8 {
        let (value, wrapped) = self.counter[i].overflowing_add(1);
        self.counter[i] = value;
        if !wrapped {
            return 0;
        }
        self.counter[i] = self.reload[i];
        if self.control[i] & CNT_IRQ != 0 {
            irq.request(Irq::timer(i), now);
        }
        let next = i + 1;
        if next < TIMER_COUNT
            && self.control[next] & CNT_START != 0
            && self.control[next] & CNT_CASCADE != 0
        {
            return (1 << i) | self.increment(next, now, irq);
        }
        1 << i
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start(t: &mut Timers, i: usize, reload: u16, control: u16, now: u64) {
        t.write_reload(i, reload);
        t.write_control(i, control | CNT_START, now);
    }

    #[test]
    fn each_prescaler_divides_the_clock() {
        for (sel, div) in PRESCALERS.iter().enumerate() {
            let mut t = Timers::new();
            start(&mut t, 0, 0, sel as u16, 100);
            assert_eq!(t.counter(0, 100), 0);
            assert_eq!(t.counter(0, 100 + div - 1), 0, "prescaler {div}");
            assert_eq!(t.counter(0, 100 + div), 1, "prescaler {div}");
            assert_eq!(t.counter(0, 100 + 10 * div), 10, "prescaler {div}");
        }
    }

    /// The sound FIFOs pop one sample per overflow, so a long tick covering several overflows
    /// must report each one with its own cycle (cascades at the same cycle, lower timer first).
    #[test]
    fn every_overflow_is_reported_with_its_cycle() {
        let mut t = Timers::new();
        let mut irq = Interrupts::new();
        start(&mut t, 0, 0xFFF0, 0, 0); // overflows at 16, 32, 48, ...
        start(&mut t, 1, 0xFFFE, CNT_CASCADE, 0); // overflows on every second timer-0 overflow
        let mut seen = Vec::new();
        t.run_until(64, &mut irq, |timer, at| seen.push((timer, at)));
        assert_eq!(seen, [(0, 16), (0, 32), (1, 32), (0, 48), (0, 64), (1, 64)]);
    }

    #[test]
    fn counter_reads_around_an_overflow_and_reload() {
        let mut t = Timers::new();
        let mut irq = Interrupts::new();
        start(&mut t, 0, 0xFFF0, CNT_IRQ, 0);
        // 16 ticks to overflow at cycle 16.
        assert_eq!(t.next_event(), 16);
        t.run_until(15, &mut irq, |_, _| {});
        assert_eq!(t.counter(0, 15), 0xFFFF, "cycle before the overflow");
        assert_eq!(irq.if_, 0);
        t.run_until(16, &mut irq, |_, _| {});
        assert_eq!(t.counter(0, 16), 0xFFF0, "reloaded at the overflow cycle");
        assert_eq!(irq.if_, Irq::Timer0.bit());
        assert_eq!(t.next_event(), 32);
    }

    #[test]
    fn reload_write_does_not_touch_the_counter() {
        let mut t = Timers::new();
        start(&mut t, 1, 0x1000, 0, 0);
        t.write_reload(1, 0x2000);
        assert_eq!(t.counter(1, 5), 0x1005);
        // Restarting (0 -> 1) loads the new reload.
        t.write_control(1, 0, 5);
        t.write_control(1, CNT_START, 6);
        assert_eq!(t.counter(1, 6), 0x2000);
    }

    #[test]
    fn stop_freezes_and_restart_reloads() {
        let mut t = Timers::new();
        start(&mut t, 2, 0x0100, 1, 0); // F/64
        t.write_control(2, 1, 64 * 3 + 10); // stop
        assert_eq!(t.counter(2, 10_000), 0x0103, "frozen");
        assert_eq!(t.next_event(), u64::MAX);
        t.write_control(2, 1 | CNT_START, 20_000);
        assert_eq!(t.counter(2, 20_000), 0x0100);
    }

    #[test]
    fn prescaler_change_mid_count_keeps_the_value() {
        let mut t = Timers::new();
        start(&mut t, 0, 0, 0, 0);
        t.write_control(0, 2 | CNT_START, 300); // switch to F/256 at counter 300
        assert_eq!(t.counter(0, 300 + 255), 300);
        assert_eq!(t.counter(0, 300 + 256), 301);
    }

    #[test]
    fn cascade_chain_counts_overflows() {
        let mut t = Timers::new();
        let mut irq = Interrupts::new();
        // Timer 0 overflows every 2 cycles; timer 1 counts them and overflows every 3;
        // timer 2 counts timer 1's overflows.
        start(&mut t, 0, 0xFFFE, 0, 0);
        start(&mut t, 1, 0xFFFD, CNT_CASCADE | CNT_IRQ, 0);
        start(&mut t, 2, 0, CNT_CASCADE, 0);
        assert_eq!(t.next_event(), 2, "cascaded timers schedule nothing");
        let flags = t.run_until(6, &mut irq, |_, _| {});
        assert_eq!(flags, 0b011);
        assert_eq!(t.counter(1, 6), 0xFFFD);
        assert_eq!(t.counter(2, 6), 1);
        assert_eq!(irq.if_, Irq::Timer1.bit());
        assert_eq!(t.counter(0, 0), 0xFFFE);
    }

    #[test]
    fn same_cycle_overflows_are_processed_in_timer_order() {
        // Timer 1 is clocked (not cascaded) and overflows at the same cycle as timer 0; timer 2
        // cascades from timer 1. Processing 0 before 1 makes both IRQs latch and timer 2 count
        // exactly once.
        let mut t = Timers::new();
        let mut irq = Interrupts::new();
        start(&mut t, 0, 0xFFFC, CNT_IRQ, 0);
        start(&mut t, 1, 0xFFFC, CNT_IRQ, 0);
        start(&mut t, 2, 0xFFFF, CNT_CASCADE | CNT_IRQ, 0);
        t.run_until(4, &mut irq, |_, _| {});
        assert_eq!(
            irq.if_,
            Irq::Timer0.bit() | Irq::Timer1.bit() | Irq::Timer2.bit()
        );
        assert_eq!(t.counter(2, 4), 0xFFFF, "wrapped once and reloaded");
    }

    #[test]
    fn timer0_ignores_the_cascade_bit() {
        let mut t = Timers::new();
        start(&mut t, 0, 0, CNT_CASCADE, 0);
        assert_eq!(t.counter(0, 7), 7);
    }

    #[test]
    fn lazy_and_reference_agree_on_random_programs() {
        // A deterministic pseudo-random sequence of register writes at random times; after each
        // step both models must report the same counters and the same IF.
        let mut seed = 0x1234_5678u32;
        let mut rand = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let mut lazy = Timers::new();
        let mut reference = ReferenceTimers::default();
        let (mut irq_a, mut irq_b) = (Interrupts::new(), Interrupts::new());
        irq_a.write_ie(0x3FFF, 0);
        irq_b.write_ie(0x3FFF, 0);
        let mut now = 0u64;
        for _ in 0..3000 {
            let gap = u64::from(rand() % 300);
            for _ in 0..gap {
                now += 1;
                reference.step_cycle(now, &mut irq_b);
            }
            lazy.run_until(now, &mut irq_a, |_, _| {});
            for i in 0..TIMER_COUNT {
                assert_eq!(
                    lazy.counter(i, now),
                    reference.counter(i),
                    "timer {i} at {now}"
                );
            }
            assert_eq!(irq_a.if_, irq_b.if_, "IF at {now}");
            let i = (rand() % 4) as usize;
            let v = rand();
            if v & 1 == 0 {
                let reload = 0xFF00 | (v >> 8) as u16;
                lazy.write_reload(i, reload);
                reference.write_reload(i, reload);
            } else {
                let control = (v >> 8) as u16 & CNT_MASK;
                lazy.write_control(i, control, now);
                reference.write_control(i, control);
            }
            if v & 0x10_0000 != 0 {
                irq_a.acknowledge(0x3FFF);
                irq_b.acknowledge(0x3FFF);
            }
        }
    }

    #[test]
    fn state_round_trip_mid_count() {
        let mut t = Timers::new();
        start(&mut t, 0, 0x8000, 1, 10);
        start(&mut t, 3, 0x0042, CNT_CASCADE | CNT_IRQ, 10);
        let mut w = StateWriter::new();
        t.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut back = Timers::new();
        back.load_state(&mut StateReader::new(&bytes)).unwrap();
        assert_eq!(back, t);
        assert_eq!(back.counter(0, 10 + 64 * 5), 0x8005);
        assert_eq!(back.next_event(), t.next_event());
    }
}
