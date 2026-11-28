//! The cartridge real-time clock: a Seiko S-3511 on the GPIO port (GBATEK "GBA Cart Real-Time
//! Clock (RTC)"; the serial protocol is on the "DS Real-Time Clock (RTC)" page, which GBATEK says
//! is almost the same chip).
//!
//! **The core never reads a clock** (CLAUDE.md section 4.1). The chip's time is
//! `base + offset + emulated seconds`: the frontend stamps `base` with the host time when the game
//! starts, `offset` is what the game changed by setting the clock (the frontend keeps it in a
//! sidecar file), and the emulated seconds come from the cycle counter. Real hardware's clock keeps
//! running while the console is off, which is exactly `guest = host + offset`.
//!
//! Serial protocol (3 wires: SCK, SIO, CS): CS low to high starts a transfer. Each bit is one SCK
//! low-to-high pulse: the GBA puts its bit on SIO while SCK is low and the chip samples it on the
//! rising edge; when reading, the chip's bit is valid on SIO after the rising edge. The first
//! byte is the command, `0110 ccc r` with its most significant bit first on the wire (GBATEK's
//! "Fwd" table lists the same wire order LSB-first); `ccc` selects the register and `r` = 1
//! reads. Parameter bytes follow, least significant bit first. CS low ends the transfer.

use crate::state::{StateError, StateReader, StateWriter};

/// Unix time of 2000-01-01 00:00:00 UTC, the chip's year 00.
pub const UNIX_2000: i64 = 946_684_800;
/// The base used until the frontend calls `set_base`: 2000-01-01 00:00:00. Fixed, so headless
/// runs, replays and recordings are deterministic.
pub const DEFAULT_RTC_BASE: i64 = UNIX_2000;
/// CPU cycles per second (the GBA's 16.78 MHz system clock).
const CLOCK_HZ: u64 = 16_777_216;

const SECONDS_PER_DAY: i64 = 86_400;
/// Days from 1970-01-01 to 2000-01-01.
const DAYS_1970_TO_2000: i64 = 10_957;
/// 2000-2099 holds 25 leap years (2000 is one), so the chip's century is 36525 days long.
const CENTURY_DAYS: i64 = 36_525;
const CENTURY_SECONDS: i64 = CENTURY_DAYS * SECONDS_PER_DAY;
/// 2000-01-01 was a Saturday. Weekday numbering is "custom" (GBATEK); we use 0 = Sunday
/// (unverified: owner game reads the weekday but its clock code does not depend on it).
const WEEKDAY_OF_2000_01_01: i64 = 6;

/// The fixed upper nibble of every command byte (GBATEK: code bits 0110).
const COMMAND_CODE: u8 = 0x6;
/// Command numbers (the `ccc` field, MSB-first notation; GBATEK "Rev" column).
pub const CMD_RESET: u8 = 0;
pub const CMD_CONTROL: u8 = 1;
pub const CMD_DATE_TIME: u8 = 2;
pub const CMD_TIME: u8 = 3;
/// 4 and 5 are the alarms, 7 the free register: unused on the GBA, they read FFh (GBATEK).
pub const CMD_FORCE_IRQ: u8 = 6;

/// Control register (GBATEK "GBA RTC control register").
/// Bit 6: 24-hour mode ("usually 1").
pub const CONTROL_24H: u8 = 0x40;
/// Bit 7: power-off flag (time lost), cleared when read.
pub const CONTROL_POWER_OFF: u8 = 0x80;
/// Bits the game may write: 1 and 5 (IRQ-related, unknown), 3 (per-minute IRQ), 6 (24 h). The
/// IRQ bits are stored only: the cartridge IRQ is out of scope (no owner game uses it).
const CONTROL_WRITABLE: u8 = 0x6A;
/// The chip as a game finds it in a cartridge whose battery is fine: 24-hour mode, no power-off
/// flag (decision G10; mGBA starts the same way).
const CONTROL_POWER_ON: u8 = CONTROL_24H;

/// Hour register bit 7: PM (GBATEK: "AM/PM flag moved from hour.bit6 (NDS) to hour.bit7 (GBA)").
/// Read-only in 24-hour mode, set for 12:00-23:59.
const HOUR_PM: u8 = 0x80;
const HOUR_MASK: u8 = 0x3F;

const DATE_TIME_LEN: usize = 7;
const TIME_LEN: usize = 3;

/// A calendar date and time inside the chip's century (all fields binary, not BCD).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTime {
    /// 0-99 = 2000-2099.
    pub year: u8,
    pub month: u8,
    pub day: u8,
    /// 0 = Sunday.
    pub weekday: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn days_in_month(year: i64, month: u8) -> u8 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's "days_from_civil"
/// algorithm: shift the year to start in March so February's leap day is the last day).
pub fn days_from_civil(year: i64, month: u8, day: u8) -> i64 {
    let (m, d) = (i64::from(month), i64::from(day));
    let y = if m <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12; // March = 0
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The inverse of [`days_from_civil`]: (year, month, day).
pub fn civil_from_days(days: i64) -> (i64, u8, u8) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

impl DateTime {
    /// The date and time `seconds` after 2000-01-01 00:00:00, wrapped into 2000-2099 (the chip
    /// has two year digits).
    pub fn from_seconds(seconds: i64) -> DateTime {
        let s = seconds.rem_euclid(CENTURY_SECONDS);
        let days = s / SECONDS_PER_DAY;
        let in_day = s % SECONDS_PER_DAY;
        let (year, month, day) = civil_from_days(days + DAYS_1970_TO_2000);
        DateTime {
            year: (year - 2000) as u8,
            month,
            day,
            weekday: ((days + WEEKDAY_OF_2000_01_01) % 7) as u8,
            hour: (in_day / 3600) as u8,
            minute: (in_day / 60 % 60) as u8,
            second: (in_day % 60) as u8,
        }
    }

    /// Seconds since 2000-01-01 00:00:00. Out-of-range fields (a game writing garbage BCD) are
    /// clamped to the nearest legal value; the weekday is ignored (it follows from the date).
    pub fn to_seconds(self) -> i64 {
        let year = 2000 + i64::from(self.year.min(99));
        let month = self.month.clamp(1, 12);
        let day = self.day.clamp(1, days_in_month(year, month));
        let days = days_from_civil(year, month, day) - DAYS_1970_TO_2000;
        days * SECONDS_PER_DAY
            + i64::from(self.hour.min(23)) * 3600
            + i64::from(self.minute.min(59)) * 60
            + i64::from(self.second.min(59))
    }
}

pub fn to_bcd(v: u8) -> u8 {
    (v / 10) << 4 | (v % 10)
}

/// Lenient: digits above 9 are taken at face value (garbage in, a clamped date out).
pub fn from_bcd(b: u8) -> u8 {
    (b >> 4) * 10 + (b & 0xF)
}

/// Where the serial transfer is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// CS low, or a transfer that has nothing more to say: ignore SCK until CS goes low.
    Idle,
    /// Shifting in the command byte.
    Command,
    /// Shifting in parameter bytes for a write.
    Write,
    /// Shifting out parameter bytes for a read.
    Read,
}

impl Phase {
    fn tag(self) -> u8 {
        match self {
            Phase::Idle => 0,
            Phase::Command => 1,
            Phase::Write => 2,
            Phase::Read => 3,
        }
    }

    fn from_tag(tag: u8) -> Result<Phase, StateError> {
        Ok(match tag {
            0 => Phase::Idle,
            1 => Phase::Command,
            2 => Phase::Write,
            3 => Phase::Read,
            _ => return Err(StateError::Corrupt("RTC phase")),
        })
    }
}

/// The S-3511 chip.
#[derive(Clone, Debug)]
pub struct Rtc {
    /// Host Unix time when the machine was switched on (set by the frontend).
    base: i64,
    /// Seconds the game moved the clock away from `base + elapsed`.
    offset: i64,
    control: u8,
    // ---- serial state ----
    cs: bool,
    sck: bool,
    phase: Phase,
    /// Command byte being shifted in, MSB first.
    shift: u8,
    /// Bits of the current byte done.
    bits: u8,
    command: u8,
    buf: [u8; DATE_TIME_LEN],
    len: u8,
    index: u8,
    /// What the chip drives on SIO (1 when idle: the line floats high).
    sio_out: bool,
}

impl Default for Rtc {
    fn default() -> Self {
        Rtc::new()
    }
}

impl Rtc {
    pub fn new() -> Rtc {
        Rtc {
            base: DEFAULT_RTC_BASE,
            offset: 0,
            control: CONTROL_POWER_ON,
            cs: false,
            sck: false,
            phase: Phase::Idle,
            shift: 0,
            bits: 0,
            command: 0,
            buf: [0; DATE_TIME_LEN],
            len: 0,
            index: 0,
            sio_out: true,
        }
    }

    pub fn set_base(&mut self, unix_seconds: i64) {
        self.base = unix_seconds;
    }

    pub fn offset(&self) -> i64 {
        self.offset
    }

    pub fn set_offset(&mut self, offset: i64) {
        self.offset = offset;
    }

    pub fn control(&self) -> u8 {
        self.control
    }

    /// Seconds since 2000-01-01 the chip shows at `cycles` (not yet wrapped to the century).
    fn now(&self, cycles: u64) -> i64 {
        let elapsed = (cycles / CLOCK_HZ) as i64;
        self.base
            .wrapping_sub(UNIX_2000)
            .wrapping_add(self.offset)
            .wrapping_add(elapsed)
    }

    /// The chip's date and time at `cycles`.
    pub fn date_time(&self, cycles: u64) -> DateTime {
        DateTime::from_seconds(self.now(cycles))
    }

    /// Make the chip show `seconds` (since 2000) at `cycles`.
    fn set_time(&mut self, seconds: i64, cycles: u64) {
        let shown = self.now(cycles).rem_euclid(CENTURY_SECONDS);
        self.offset = self.offset.wrapping_add(seconds - shown);
    }

    fn is_24h(&self) -> bool {
        self.control & CONTROL_24H != 0
    }

    fn encode_hour(&self, hour: u8) -> u8 {
        let pm = if hour >= 12 { HOUR_PM } else { 0 };
        if self.is_24h() {
            to_bcd(hour) | pm
        } else {
            to_bcd(hour % 12) | pm
        }
    }

    fn decode_hour(&self, byte: u8) -> u8 {
        let h = from_bcd(byte & HOUR_MASK);
        if self.is_24h() {
            h
        } else {
            h % 12 + if byte & HOUR_PM != 0 { 12 } else { 0 }
        }
    }

    /// The pins the GBA drives changed. `sio` is the GBA's SIO output (ignored while reading).
    pub fn set_pins(&mut self, sck: bool, sio: bool, cs: bool, cycles: u64) {
        if !cs {
            self.phase = Phase::Idle;
            self.sio_out = true;
        } else if !self.cs {
            self.phase = Phase::Command;
            self.shift = 0;
            self.bits = 0;
        } else if sck && !self.sck {
            self.clock_edge(sio, cycles);
        }
        self.cs = cs;
        self.sck = sck;
    }

    /// What the chip drives on SIO.
    pub fn sio_out(&self) -> bool {
        self.sio_out
    }

    /// One SCK rising edge inside a transfer.
    fn clock_edge(&mut self, sio: bool, cycles: u64) {
        match self.phase {
            Phase::Idle => {}
            Phase::Command => {
                self.shift = self.shift << 1 | u8::from(sio);
                self.bits += 1;
                if self.bits == 8 {
                    self.start_command(cycles);
                }
            }
            Phase::Write => {
                let i = usize::from(self.index);
                self.buf[i] |= u8::from(sio) << self.bits;
                self.bits += 1;
                if self.bits == 8 {
                    self.bits = 0;
                    self.index += 1;
                    if self.index == self.len {
                        self.finish_write(cycles);
                        self.phase = Phase::Idle;
                    }
                }
            }
            Phase::Read => {
                self.sio_out = match self.buf.get(usize::from(self.index)) {
                    Some(b) if self.index < self.len => (b >> self.bits) & 1 != 0,
                    // Past the register (or the unused alarm/free registers): FFh.
                    _ => true,
                };
                self.bits += 1;
                if self.bits == 8 {
                    self.bits = 0;
                    self.index = self.index.saturating_add(1);
                }
            }
        }
    }

    fn start_command(&mut self, cycles: u64) {
        let byte = self.shift;
        self.bits = 0;
        self.index = 0;
        self.buf = [0; DATE_TIME_LEN];
        self.phase = Phase::Idle;
        if byte >> 4 != COMMAND_CODE {
            return; // not a command: the chip ignores the rest of this transfer
        }
        self.command = (byte >> 1) & 7;
        let read = byte & 1 != 0;
        match self.command {
            // GBATEK: any access, read or write, strobes these two.
            CMD_RESET => self.reset(cycles),
            CMD_FORCE_IRQ => {} // the cartridge IRQ is out of scope
            _ if read => {
                self.fill_read_buffer(cycles);
                self.phase = Phase::Read;
            }
            CMD_CONTROL => self.expect_write(1),
            CMD_DATE_TIME => self.expect_write(DATE_TIME_LEN),
            CMD_TIME => self.expect_write(TIME_LEN),
            _ => {} // alarm and free registers: writes ignored on the GBA
        }
    }

    fn expect_write(&mut self, len: usize) {
        self.len = len as u8;
        self.phase = Phase::Write;
    }

    /// Latch the register at the start of a read (the time cannot tick mid-transfer).
    fn fill_read_buffer(&mut self, cycles: u64) {
        let t = self.date_time(cycles);
        let time = [self.encode_hour(t.hour), to_bcd(t.minute), to_bcd(t.second)];
        self.len = match self.command {
            CMD_CONTROL => {
                self.buf[0] = self.control;
                // The power-off flag clears once read (GBATEK).
                self.control &= !CONTROL_POWER_OFF;
                1
            }
            CMD_DATE_TIME => {
                self.buf = [
                    to_bcd(t.year),
                    to_bcd(t.month),
                    to_bcd(t.day),
                    t.weekday,
                    time[0],
                    time[1],
                    time[2],
                ];
                DATE_TIME_LEN as u8
            }
            CMD_TIME => {
                self.buf[..TIME_LEN].copy_from_slice(&time);
                TIME_LEN as u8
            }
            _ => 0,
        };
    }

    fn finish_write(&mut self, cycles: u64) {
        let b = self.buf;
        match self.command {
            CMD_CONTROL => self.control = b[0] & CONTROL_WRITABLE,
            CMD_DATE_TIME => {
                let t = DateTime {
                    year: from_bcd(b[0]),
                    month: from_bcd(b[1]),
                    day: from_bcd(b[2]),
                    weekday: b[3] & 7,
                    hour: self.decode_hour(b[4]),
                    minute: from_bcd(b[5]),
                    second: from_bcd(b[6]),
                };
                self.set_time(t.to_seconds(), cycles);
            }
            CMD_TIME => {
                let mut t = self.date_time(cycles);
                t.hour = self.decode_hour(b[0]);
                t.minute = from_bcd(b[1]);
                t.second = from_bcd(b[2]);
                self.set_time(t.to_seconds(), cycles);
            }
            _ => {}
        }
    }

    /// Force reset (GBATEK): every register 00h except day and month, which become 01h, so the
    /// clock shows 2000-01-01 00:00:00; the control register (with the power-off flag) is 00h.
    fn reset(&mut self, cycles: u64) {
        self.set_time(0, cycles);
        self.control = 0;
    }

    /// TEST-ONLY (permanent, `cfg(test)`): a dead battery, for the power-off path's unit test.
    #[cfg(test)]
    fn power_fail(&mut self) {
        self.control = CONTROL_POWER_OFF;
    }

    /// `base` is not saved: it is the host time the frontend stamped when this session started,
    /// a setting like the audio sample rate. Loading a state made in this session therefore puts
    /// the clock back to the moment of the save (the saved cycle count and offset), and loading
    /// one from an older session does not drag the clock back to that day.
    pub fn save_state(&self, w: &mut StateWriter) {
        w.u64(self.offset as u64);
        w.u8(self.control);
        w.bool(self.cs);
        w.bool(self.sck);
        w.u8(self.phase.tag());
        w.u8(self.shift);
        w.u8(self.bits);
        w.u8(self.command);
        w.bytes(&self.buf);
        w.u8(self.len);
        w.u8(self.index);
        w.bool(self.sio_out);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        self.offset = r.u64()? as i64;
        self.control = r.u8()?;
        self.cs = r.bool()?;
        self.sck = r.bool()?;
        self.phase = Phase::from_tag(r.u8()?)?;
        self.shift = r.u8()?;
        self.bits = r.u8()? & 7;
        self.command = r.u8()? & 7;
        r.bytes(&mut self.buf)?;
        self.len = r.u8()?.min(DATE_TIME_LEN as u8);
        self.index = r.u8()?;
        // `clock_edge` indexes `buf` with `index` while writing (reads use `get` and may run
        // past the end): a damaged state must not point a write past the buffer.
        if self.phase == Phase::Write && self.index >= self.len {
            return Err(StateError::Corrupt("RTC transfer position"));
        }
        self.sio_out = r.bool()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One second of emulated time.
    const SEC: u64 = CLOCK_HZ;

    /// Bit-bang like the SDK's `siirtc.c`: command MSB first, data LSB first, SCK low then high.
    struct Driver<'a> {
        rtc: &'a mut Rtc,
        cycles: u64,
    }

    impl Driver<'_> {
        fn bit(&mut self, b: bool) -> bool {
            self.rtc.set_pins(false, b, true, self.cycles);
            self.rtc.set_pins(true, b, true, self.cycles);
            self.rtc.sio_out()
        }

        fn begin(&mut self, command: u8) {
            self.rtc.set_pins(true, false, false, self.cycles);
            self.rtc.set_pins(true, false, true, self.cycles);
            for i in (0..8).rev() {
                self.bit(command >> i & 1 != 0);
            }
        }

        fn end(&mut self) {
            self.rtc.set_pins(true, false, false, self.cycles);
        }

        fn read(&mut self, command: u8, n: usize) -> Vec<u8> {
            self.begin(0x60 | command << 1 | 1);
            let out = (0..n)
                .map(|_| (0..8).fold(0u8, |acc, i| acc | u8::from(self.bit(true)) << i))
                .collect();
            self.end();
            out
        }

        fn write(&mut self, command: u8, data: &[u8]) {
            self.begin(0x60 | command << 1);
            for byte in data {
                for i in 0..8 {
                    self.bit(byte >> i & 1 != 0);
                }
            }
            self.end();
        }
    }

    fn drive(rtc: &mut Rtc, cycles: u64) -> Driver<'_> {
        Driver { rtc, cycles }
    }

    fn dt(y: u8, mo: u8, d: u8, h: u8, mi: u8, s: u8) -> DateTime {
        let mut t = DateTime {
            year: y,
            month: mo,
            day: d,
            weekday: 0,
            hour: h,
            minute: mi,
            second: s,
        };
        t.weekday = DateTime::from_seconds(t.to_seconds()).weekday;
        t
    }

    #[test]
    fn every_day_of_the_century_round_trips() {
        let mut expected = (2000i64, 1u8, 1u8);
        for day in 0..CENTURY_DAYS {
            let t = DateTime::from_seconds(day * SECONDS_PER_DAY);
            assert_eq!(
                (2000 + i64::from(t.year), t.month, t.day),
                expected,
                "day {day}"
            );
            assert_eq!(t.to_seconds(), day * SECONDS_PER_DAY);
            assert_eq!(i64::from(t.weekday), (day + 6) % 7);
            // Step the expected date by hand: the reference for month lengths and leap years.
            let (y, m, d) = expected;
            expected = if d < days_in_month(y, m) {
                (y, m, d + 1)
            } else if m < 12 {
                (y, m + 1, 1)
            } else {
                (y + 1, 1, 1)
            };
        }
        assert_eq!(expected, (2100, 1, 1));
    }

    #[test]
    fn known_dates_and_weekdays() {
        let sat = DateTime::from_seconds(0);
        assert_eq!((sat.year, sat.month, sat.day, sat.weekday), (0, 1, 1, 6));
        // 2024-02-29 was a Thursday (4 with 0 = Sunday); 1709164800 is its Unix time.
        let t = DateTime::from_seconds(1_709_164_800 - UNIX_2000);
        assert_eq!((t.year, t.month, t.day, t.weekday), (24, 2, 29, 4));
        assert_eq!(days_in_month(2000, 2), 29, "2000 is a leap year");
        assert_eq!(days_in_month(2100, 2), 28);
        assert_eq!(days_in_month(2023, 2), 28);
    }

    #[test]
    fn carries_at_midnight_month_year_and_century_ends() {
        let cases = [
            (dt(23, 12, 31, 23, 59, 59), dt(24, 1, 1, 0, 0, 0)),
            (dt(23, 2, 28, 23, 59, 59), dt(23, 3, 1, 0, 0, 0)),
            (dt(24, 2, 28, 23, 59, 59), dt(24, 2, 29, 0, 0, 0)),
            (dt(0, 2, 29, 23, 59, 59), dt(0, 3, 1, 0, 0, 0)),
            (dt(5, 4, 30, 23, 59, 59), dt(5, 5, 1, 0, 0, 0)),
            (dt(99, 12, 31, 23, 59, 59), dt(0, 1, 1, 0, 0, 0)),
        ];
        for (before, after) in cases {
            assert_eq!(
                DateTime::from_seconds(before.to_seconds() + 1),
                after,
                "{before:?}"
            );
        }
    }

    #[test]
    fn bcd_round_trips() {
        for v in 0..100 {
            assert_eq!(from_bcd(to_bcd(v)), v);
        }
        assert_eq!(to_bcd(59), 0x59);
        assert_eq!(from_bcd(0xFF), 165, "garbage stays defined");
    }

    #[test]
    fn garbage_date_is_clamped_not_a_panic() {
        let t = DateTime {
            year: 165,
            month: 0,
            day: 99,
            weekday: 9,
            hour: 99,
            minute: 99,
            second: 99,
        };
        assert_eq!(
            DateTime::from_seconds(t.to_seconds()),
            dt(99, 1, 31, 23, 59, 59)
        );
    }

    #[test]
    fn reads_the_date_and_time_from_base_and_elapsed_cycles() {
        let mut rtc = Rtc::new();
        let d = drive(&mut rtc, 0).read(CMD_DATE_TIME, 7);
        assert_eq!(d, [0x00, 0x01, 0x01, 6, 0x00, 0x00, 0x00], "default base");
        // 2024-02-29 13:05:09 UTC, a Thursday; 90 emulated seconds later.
        rtc.set_base(1_709_164_800 + 13 * 3600 + 5 * 60 + 9);
        let d = drive(&mut rtc, 90 * SEC).read(CMD_DATE_TIME, 7);
        assert_eq!(d, [0x24, 0x02, 0x29, 4, 0x13 | HOUR_PM, 0x06, 0x39]);
        let t = drive(&mut rtc, 90 * SEC).read(CMD_TIME, 3);
        assert_eq!(t, [0x13 | HOUR_PM, 0x06, 0x39]);
    }

    #[test]
    fn twelve_hour_mode_encodes_and_decodes_pm() {
        let mut rtc = Rtc::new();
        drive(&mut rtc, 0).write(CMD_CONTROL, &[0]);
        assert_eq!(rtc.control(), 0, "12-hour mode");
        rtc.set_base(UNIX_2000 + 30 * 60); // 00:30
        assert_eq!(drive(&mut rtc, 0).read(CMD_TIME, 1), [0x00]);
        rtc.set_base(UNIX_2000 + 13 * 3600 + 5 * 60); // 13:05
        assert_eq!(drive(&mut rtc, 0).read(CMD_TIME, 1), [0x01 | HOUR_PM]);
        // Writing 11 PM in 12-hour mode is 23:00.
        drive(&mut rtc, 0).write(CMD_TIME, &[0x11 | HOUR_PM, 0, 0]);
        assert_eq!(rtc.date_time(0).hour, 23);
    }

    #[test]
    fn writing_the_date_and_time_sets_the_offset() {
        let mut rtc = Rtc::new();
        rtc.set_base(1_700_000_000);
        // 2024-06-15 (a Saturday) 12:34:56; the weekday byte written is wrong on purpose.
        drive(&mut rtc, 5 * SEC).write(CMD_DATE_TIME, &[0x24, 0x06, 0x15, 0, 0x12, 0x34, 0x56]);
        let d = drive(&mut rtc, 5 * SEC).read(CMD_DATE_TIME, 7);
        assert_eq!(d, [0x24, 0x06, 0x15, 6, 0x12 | HOUR_PM, 0x34, 0x56]);
        let d = drive(&mut rtc, 70 * SEC).read(CMD_DATE_TIME, 7);
        assert_eq!(
            &d[4..],
            [0x12 | HOUR_PM, 0x36, 0x01],
            "65 s later, and running"
        );
    }

    #[test]
    fn writing_the_time_keeps_the_date() {
        let mut rtc = Rtc::new();
        rtc.set_base(1_709_164_800); // 2024-02-29 00:00:00
        drive(&mut rtc, 0).write(CMD_TIME, &[0x23, 0x59, 0x58]);
        let d = drive(&mut rtc, 3 * SEC).read(CMD_DATE_TIME, 7);
        assert_eq!(
            d,
            [0x24, 0x03, 0x01, 5, 0x00, 0x00, 0x01],
            "carried into March 1st"
        );
    }

    #[test]
    fn reset_clears_the_clock_and_the_control_register() {
        let mut rtc = Rtc::new();
        rtc.set_base(1_709_164_800);
        rtc.power_fail();
        let mut d = drive(&mut rtc, 2 * SEC);
        assert_eq!(d.read(CMD_CONTROL, 1), [CONTROL_POWER_OFF]);
        assert_eq!(
            d.read(CMD_CONTROL, 1),
            [0],
            "the power-off flag clears once read"
        );
        d.begin(0x60 | CMD_RESET << 1);
        d.end();
        assert_eq!(d.read(CMD_DATE_TIME, 7), [0, 1, 1, 6, 0, 0, 0]);
        assert_eq!(d.read(CMD_CONTROL, 1), [0]);
        // The game then selects 24-hour mode; the power-off flag cannot be written.
        d.write(CMD_CONTROL, &[0xFF]);
        assert_eq!(rtc.control(), CONTROL_WRITABLE);
    }

    #[test]
    fn unused_registers_read_ff_and_ignore_writes() {
        let mut rtc = Rtc::new();
        let mut d = drive(&mut rtc, 0);
        for cmd in [4, 5, 7] {
            assert_eq!(d.read(cmd, 3), [0xFF; 3], "command {cmd}");
            d.write(cmd, &[0, 0, 0]);
        }
        assert_eq!(rtc.offset(), 0);
        assert_eq!(rtc.control(), CONTROL_POWER_ON);
    }

    #[test]
    fn a_bad_command_code_is_ignored() {
        let mut rtc = Rtc::new();
        let mut d = drive(&mut rtc, 0);
        d.begin(0x05); // `0000 010 1` would be a date-time read without the 0110 code
        assert!((0..16).all(|_| d.bit(false)), "SIO stays high");
        d.end();
    }

    #[test]
    fn state_round_trips_mid_transfer() {
        let mut rtc = Rtc::new();
        rtc.set_base(1_234_567_890);
        rtc.set_offset(-42);
        let mut d = drive(&mut rtc, 0);
        d.begin(0x60 | CMD_DATE_TIME << 1 | 1);
        d.bit(true);
        let mut w = StateWriter::new();
        rtc.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut copy = Rtc::new();
        copy.set_base(1_234_567_890); // a session setting, not state
        copy.load_state(&mut StateReader::new(&bytes)).unwrap();
        let rest = |r: &mut Rtc| -> Vec<bool> {
            let mut d = drive(r, 0);
            (0..55).map(|_| d.bit(true)).collect()
        };
        assert_eq!(rest(&mut rtc), rest(&mut copy));
        assert_eq!(copy.offset(), -42);
    }
}
