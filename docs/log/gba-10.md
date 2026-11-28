# Phase G10 log: cartridge real-time clock (GPIO port + Seiko S-3511)

Needed: owner GBA ROM 2 (ABCE, an owner game) has a cartridge RTC (G8 log). Sources: GBATEK (problemkaputt.de, pages
read 2026-11-28): "GBA Cart I/O Port (GPIO)", "GBA Cart Real-Time Clock (RTC)", and "DS Real-Time Clock (RTC)", which
the GBA page names as the reference for the serial protocol and register layouts ("almost the same" chip).

## What was built
- `gba-core/src/cartridge/rtc.rs`: the chip. Serial state machine (CS rising = start; SCK rising edge = sample the
  GBA's SIO bit, or output the next read bit), command byte `0110 ccc r` MSB first on the wire, data bytes LSB first.
  Registers: 0 force reset (0 bytes), 1 control (1), 2 date-time (7), 3 time (3), 6 force IRQ (0 bytes, no-op);
  4, 5, 7 (alarms, free) read FFh and ignore writes (GBATEK: "always FFh" on the GBA). BCD; hour bit 7 = PM
  (GBATEK: moved from bit 6 on the DS); 12/24-hour mode = control bit 6; power-off flag = control bit 7, cleared on
  read; force reset = 2000-01-01 00:00:00 and control 00h. Calendar maths: days-from-civil and its inverse.
- `gba-core/src/cartridge/gpio.rs`: data / direction / control at ROM offsets 0xC4 / 0xC6 / 0xC8. Reads return ROM
  bytes until control bit 0 is set. Present on every cartridge (no detection), inert until written. Pin 3 (solar,
  rumble, gyro on other cartridges) gives one warning.
- Bus: ROM reads check the port first (all three ROM wait-state mirrors); 16/32-bit ROM writes in the window go to the
  port; GPIO + RTC are in the bus state (`save_state`/`load_state`), warnings are drained with the others.
- API: `Gba::set_rtc_base(unix_seconds)`, `Gba::rtc_offset()`, `Gba::set_rtc_offset()`, `DEFAULT_RTC_BASE`.
  Time rule: `chip time = base + offset + cycles / 16777216`, wrapped to 2000-2099. Writes to the clock change
  only `offset`. The core reads no clock.
- `gba-cli run --rtc-base UNIX_SECONDS --rtc-offset SECONDS`; prints `RTC offset: N s` when the game changed it.
- `gb-sdl`: `Console::start_clock` / `clock_offset` (GBA only; the Game Boy keeps its save footer). `SaveFile` opens
  `<save>.rtc` (new `rtc_file.rs`, text `gba-rtc 1` + `offset_seconds=N`), starts the clock at the host time with
  that offset, and writes the file atomically at each save flush (30 s, focus loss, quit, reset) **only if the
  offset changed**. A damaged file is moved to `.rtc.bad`. `--record` sessions (`SaveFile::disabled`) never read or
  write it, so recordings run on the fixed default time and replay exactly.

## Decisions (2026-11-28)
1. Power-on chip = a cartridge with a good battery: control 40h (24-hour mode), no power-off flag, time = host time.
   The reset / power-off path exists and is unit-tested but no default state reaches it.
2. Default base 2000-01-01 00:00:00 UTC when the frontend never stamps one: headless runs, replays and recordings
   stay deterministic.
3. Host time is UTC (std has no time zone). Owner GBA ROM 2 shows only its own player-set clock (stored as its own offset in the
   save), so only relative time matters; a game that displays the raw RTC would show UTC.
4. Weekday is derived from the date (0 = Sunday), never stored; a game writing an inconsistent weekday reads back the
   true one.
5. The sidecar holds only the offset (the phase file's format). The control register is not persisted: games
   rewrite it after checking it (owner GBA ROM 2 does), and the default is the 24-hour mode they select.
6. GPIO window = decoded ROM offset 0xC4-0xC9 in every ROM mirror (the cartridge sees address lines, not the
   region); 8-bit writes are ignored (GBATEK: no STRB on the ROM bus).

Unverified (no test ROM covers them): weekday numbering; 8-bit writes to the port; whether SCK/CS read back low
when set to input; mirrors reaching the port; IRQ-related control bits 1, 3, 5 (stored, no cartridge IRQ); the
exact edge on which the chip changes SIO (we output on the rising edge, which is what owner game's driver reads).

## Tests (all new, all pass)
- `rtc.rs` unit tests (13): every day of 2000-2099 round-trips and steps like a hand-written calendar (month lengths,
  leap years incl. 2000), known weekdays, carries at midnight / month / year / 2099 -> 2000, BCD round trip, garbage
  BCD clamped, reads from base + elapsed cycles, 12-hour encoding (00:30, 13:05, 11 PM written), date-time write sets
  the offset and the clock keeps running, time-only write keeps the date (and carries into March 1st), reset and the
  read-cleared power-off flag, unused registers FFh, a bad command code ignored, state round trip mid-transfer.
- `gpio.rs` unit tests (3): ROM until readable, direction masking (output pins read back, SIO from the chip), pin-3
  warning once.
- `tests/rtc.rs` (5 whole-machine tests, hand-assembled ROM bit-banging like the SDK's `siirtc.c`): default base reads
  2000-01-01 Sat 00:00:00; a stamped base reads `24 02 29 4 93 05 09`; determinism (same bytes, cycles, framebuffer
  hash, EWRAM); **offset persistence**: the program sets 2024-06-15 12:34:56, the offset is taken, a new machine with
  base + 1 h and that offset reads 13:34:56 (without the offset: the host date); port reads as ROM until enabled,
  and through all three ROM mirrors.
- `gb-sdl` (`rtc_file.rs` 3, `save.rs` 3): format round trip and tolerance, damaged files rejected; offset loaded into
  the console, written only when changed, damaged file moved aside and never overwritten, disabled (recording)
  never touches it.

## Owner GBA ROM 2 (headless, release `gba-cli`)
- Replay `tests/expected/local/owner_gba_2.input` (new game to the truck save): `RTC offset: -96 s` — owner GBA ROM 2 **resets
  the chip** during the new-game sequence (clock = 2000-01-01 00:00:00, about 96 s after power-on).
- Reload of that save with `--rtc-offset -96`: frame 1400 shows the CONTINUE menu, frame 1600 the truck. The G8
  message "The internal battery has run dry" is gone.
- **Clock set and relaunch** (input scripts in the session scratchpad): Continue, leave the truck, Mom, upstairs, the
  wall clock ("Better set it and start it!"), clock screen at 10:00 AM, YES, save (overwrite YES). Relaunch with
  `--rtc-base` 3.5 h (12600 s) later and the same offset, Continue, read the wall clock: **about 1:30 PM** (hour
  hand between 1 and 2, minute hand at 6, PM). Expected 10:00 + 12600 s + ~40 s - ~1 s = 13:29: the game's clock
  ran on while "switched off".

### Approved replay hashes changed (expected; screenshots reviewed by the agent on the owner's G7/G8 delegation)
With a working clock owner GBA ROM 2's text timing shifts slightly. `gba_local` failed at frame 2500 before the update:
```
owner_gba_2: frame 2500 no longer matches the approved hash
  left: 16161657911723266291
 right: 18123064510453670413
```
New `--hash-at` run: 700 and 1250 unchanged; 2500 `e049be3e19a590f3` (the professor with a creature, "This world is"; the
pre-G10 build was a few lines behind in the same dialogue), 6000 is now an all-black fade (the pre-G10 build at
6000 showed the player sprite; the new one has already passed it, with the truck from 6040), so that checkpoint moved
to 6100 `cb47dd38757e5cdd` (player in the truck); 9000 `83bd35d940dcd57a` (truck, "The box is printed with a POK");
10900, 11050, 11600 unchanged. The comparison used a scratch worktree of the pre-G10 commit (`5a03c8d`, removed).

## Real frontend (agent, Xvfb :99, `SDL_AUDIODRIVER=dummy`, release `gb-sdl`, 2026-11-28)
A generated 600-byte ROM (`RTCSET`, a Python copy of the test program: sets 2024-06-15 12:34:56, then `b .`) run with
`--frames 120`, ROM path given explicitly (so files sit beside the ROM):
```
== run 1 (no sidecar) at 1795874366
loaded RTCSET
warning: header: Nintendo logo is wrong (a real BIOS would refuse this ROM)
warning: no backup ID string found in the ROM: saving is disabled
exit=0
expected offset about -77419472
== run 2 (offset kept; the ROM writes the same time again)
cartridge clock: the game's offset is -77419470 s (from games/rtcset.gba.rtc)
rtcset sidecar after run 2:
gba-rtc 1
offset_seconds=-77419474
```
(The clock file is written even without a battery-backed chip; run 2's ROM sets the clock again 4 s later, hence the
new value.) owner GBA ROM 2 with the clock-set save and `offset_seconds=-96`, 600 frames:
```
loaded OWNER GBA 2
cartridge clock: the game's offset is -96 s (from games/owner_gba_2.gba.rtc)
rtc mtime 1795874392 -> 1795874392
save unchanged
```
No core warnings. Damaged sidecar (`oops`): `warning: games/owner_gba_2.gba.rtc first line is 'oops', expected 'gba-rtc 1'.
Not using it; moved to games/owner_gba_2.gba.rtc.bad.`

## Scoreboard
`scripts/run_all_tests.sh` (WSL, committed code, nothing else running): `TOTAL 711 passed, 0 failed, 0 ignored, 2
skipped` (the two deliberate missing-ROM tests), cargo exit 0, **9 min 02 s** (G9: 684, 8 min 49 s). Changes: `unit:
gb_sdl` 93 -> 99, `unit: gba_core` 229 -> 245, new `rtc` 5; every Game Boy row identical to G9 (checked by script);
`gba_local` owner GBA ROM 2 8/8 with the updated hashes, owner GBA ROM 1 8/8 unchanged. An earlier full run during development (711, 0
failed) took 11 min because owner GBA ROM 2 runs were going on in parallel. Table in [../ACCURACY.md](../ACCURACY.md).
`grep -rn "STAND-IN\|TEST-ONLY" crates/` shows nothing for phase 10 (only the permanent `cfg(test)` helpers, now
including `Rtc::power_fail`). fmt and clippy `-D warnings` clean.

## Owner gate (2026-11-28)
- **Waived by the owner, who accepted the agent's checks:** "I accept your checks" (in place of an owner-reported
  clock set and relaunch). The agent's evidence: the owner GBA ROM 2 wall-clock set and 3.5 h relaunch above (headless), and
  the `.rtc` file written, reloaded, left unchanged and moved aside when damaged in the real frontend.
- No Deck test was asked for this phase (the clock has no Deck-specific path; the files sit beside the save).
