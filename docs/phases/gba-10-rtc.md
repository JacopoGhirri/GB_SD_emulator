# Phase G10 — Cartridge real-time clock (conditional)

## Goal
Support the cartridge RTC chip (Seiko S-3511) used by some games, only **if a game the owner plays needs it**.
Decide at the start: ask the owner (or read PROGRESS.md from G8) whether any named game uses an RTC. Games with a
clock include owner GBA ROM 2 and its sister releases (verify by game code from the headers, `ABCE`, `ABFE`, `ABGE`
for the English releases); owner GBA ROM 1 and its sister release do not have one. Without an RTC, such games still boot but report
a dry battery and disable time-based features.
**If no named game needs it: mark this phase "skipped by decision" with the date, tick nothing else, tag
`gba-phase-10-skipped`, and move on.**

## Prerequisites
Phase G9 gate met. Read GBATEK "GBA Cartridge GPIO Port" and "GBA Cartridge Real-Time Clock (RTC)", and the Game
Boy RTC design notes: `docs/archive/gb_markdowns/PROGRESS_gb.md` ("RTC save format", "RTC time base", phase 4
"RTC wall-clock mode"). The design principle carries over unchanged: **the core never reads a clock**.

## Orientation (from memory; **verify**)
- GPIO port in the ROM address space: data at 0x080000C4, direction at 0x080000C6, control at 0x080000C8
  (bit 0 = readable). Pins: bit 0 SCK, bit 1 SIO, bit 2 CS. While the control register's read-enable bit is clear,
  reads from those addresses return ordinary ROM bytes (so a game that never enables GPIO sees normal ROM).
- The RTC is a 3-wire serial device: a command byte (fixed pattern, register select, read/write bit) then data
  bytes, LSB first. Registers: reset, status 1 (24-hour flag, power-fail flags), status 2, date-time (year, month,
  day, weekday, hour with an AM/PM bit, minute, second, all BCD), time, alarm, free register.

## Tasks
1. **GPIO and the RTC state machine** (`cartridge/gpio.rs`, `cartridge/rtc.rs`): pins, direction, the serial
   protocol, BCD registers, 24-hour mode, status flags (clear the power-fail flag after the game resets it).
   Unit-test every register read/write, BCD carries across midnight, month lengths and leap years, weekday.
2. **Always present, quiet by default**: the GPIO window exists for every cartridge but is inert until a game
   writes the control register; no per-game detection (CLAUDE.md rule 6).
3. **Time source**: `Gba::set_rtc_base(unix_seconds)` called by the frontend at load; the core derives
   "guest time = base + emulated seconds". Games set the clock at first boot: the offset between what the game
   sets and the host time must persist. Persist it in a **sidecar file** `<game>.rtc` beside the save (plain
   text: a version line and `offset_seconds=<i64>`), written atomically; real hardware's clock keeps running while
   the console is off, which matches `guest = host + offset`. Verify the rule with a test that sets the time, saves
   the offset, "relaunches" with a later host time, and reads the advanced time.
4. **Frontend**: stamp the base at load, write the sidecar when the game changes the clock, never during
   `--record` (recordings must replay deterministically: use a fixed base inside recordings and replays).
5. **Tests**: hand-assembled ROM that drives the protocol and reads back the date-time; a determinism test with a
   fixed base; the offset-persistence test above. If the owner's game is available: a session showing the clock set
   screen once and the right time afterwards (**owner-reported**).
6. **State**: GPIO, RTC registers and the base join the state and its tests.
7. Docs line (README features), `docs/log/gba-10.md`, checklist, `PROGRESS.md`.

## Known pitfalls
- Games read the RTC with the port in several direction configurations; follow the docs' bit-by-bit sequence.
- Do not use the wall clock inside `gba-core`, not even for the seconds counter: base plus emulated cycles only.
- Solar sensor, gyro, tilt and rumble share the GPIO window; they are out of scope: do not stub them silently,
  ignore writes and log one warning if a game enables them.

## Gate (definition of done)
- [x] Protocol, BCD, offset-persistence and determinism tests pass (evidence: `docs/log/gba-10.md`, "Tests").
- [x] If an owner game uses the RTC: clock set and survives a relaunch (**owner-reported**). Owner GBA ROM 2 uses it;
      the agent checked it headlessly (wall clock set to 10:00, relaunch 3.5 h later reads about 1:30 PM) and the
      `.rtc` file path in the real frontend; **waived by the owner 2026-11-28** ("I accept your checks"; evidence:
      `docs/log/gba-10.md`, "Owner gate").
- [x] Earlier gates, Game Boy totals unchanged; fmt, clippy, scoreboard green (evidence: `docs/log/gba-10.md`, "Scoreboard").
- [x] Docs, log, checklist, `PROGRESS.md`, tag `gba-phase-10-done`.

## Out of scope
Alarm interrupts beyond what the docs require for a game, other GPIO peripherals.
