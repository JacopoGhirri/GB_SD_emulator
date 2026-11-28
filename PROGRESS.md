# PROGRESS — Game Boy Advance support

**Current phase:** G13 Polish, robustness, packaging, documentation, release (in progress; G12 done, tag `gba-phase-12-done`).
**Last updated:** 2026-11-28.

This file is the *current status page*: keep it under about 150 lines. Real command output and long evidence go in
`docs/log/gba-NN.md` (one file per phase, you create it); this file only summarises and points there. The finished
Game Boy project's full log (678 lines) is archived at `docs/archive/gb_markdowns/PROGRESS_gb.md`.

## Where things stand (read this first)
- **The Game Boy / Game Boy Color emulator is finished and released** (git tag `game_boy_emulator_released`, commit
  `5bc29e2`). Baseline the GBA work must never lower: `scripts/run_all_tests.sh` -> 337 passed, 0 failed, 1
  deliberate skip (WSL, 2026-11-17). Re-measured in G0: unchanged, plus 29 new GBA tests (366 passed, 0 failed, 2 deliberate skips).
- **GBA work: CPU (G2), system (G3), DMA and BIOS (G4), saves (G5), PPU backgrounds (G6), sprites/effects (G7).**
  `gba-core` has the ARM7TDMI (ARM + Thumb) on a cycle-accounted bus with the real memory map, a named I/O register
  table, open bus, interrupts, timers and the PPU on an event horizon, keypad, HALT, four DMA channels, a high-level
  BIOS (SWI 00h-19h, 1Fh in Rust), SRAM/Flash/EEPROM backup chips, LCD timing and a scanline renderer for BG modes
  0-5, sprites (regular + affine), windows, blending and mosaic, sound (4 PSG channels, 2 DMA-fed FIFOs), the GPIO
  port with the cartridge real-time clock (G10), whole-machine save states (G11); jsmolka `arm`/`thumb`/`memory`/`bios`/`save/*`/
  `ppu/*` and all five FuzzARM ROMs pass. **G8-G11:** `gb-sdl` plays `.gba` files (sound, battery saves, cartridge
  clock kept in `<game>.rtc`, save states F5/F6/F8);
  Owner GBA ROMs 1 and 2 boot, play, save and reload headlessly with no core change and no warnings.
  **G12:** Game Pak prefetch buffer; alyosha-tas timing suite recorded (28 of 102 pass, rest triaged in
  `docs/ACCURACY.md`); 3.3x real time headless in owner GBA ROM 1 gameplay, `gb-sdl` 36 % of one core.
  `gba-cli run <rom> --frames N` with traces, verdict registers, saves, screenshots/`--compare`/hashes and debug
  dumps (`--dump-layers/-tiles/-bgmap/-palette/-oam/-io/-mem`) runs ROMs headlessly. Instructions: `CLAUDE.md`, then the current phase file in
  `docs/phases/`. Phase index is in `CLAUDE.md` section 11.
- **Checks:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `scripts/run_all_tests.sh` (G12: 748 passed, 0 failed, 2 deliberate skips, 12 min 09 s, Game Boy `doctor_trace` noisy 85-158 s: G13 item; Game Boy rows unchanged), `scripts/check_docs.sh`. Build and test in WSL:
  `wsl bash -lc "cd /mnt/c/Users/jacop/Desktop/projects/GB_SD_emulator && CARGO_TARGET_DIR=~/gb-target scripts/run_all_tests.sh"`.
- **Git:** `master` tracks `origin/master`. The remote tag `game_boy_emulator_released` exists. Commits and phase
  tags are local until the owner says to push (CLAUDE.md section 7, rule 9).

## Status by phase
- [x] G0 Bootstrap (evidence: `docs/log/gba-00.md`; first remote CI run pending, owner): scope switch, `gba-core`/`gba-cli` skeleton, pinned test ROMs, harness, CI
- [x] G1 Frontend (evidence: `docs/log/gba-01.md`; owner desktop check owner-reported 2026-11-27): `Console` abstraction, Game Boy only, zero behaviour change
- [x] G2 CPU (evidence: `docs/log/gba-02.md`): ARM7TDMI, ARM + Thumb, cycle-accounted; jsmolka arm/thumb and FuzzARM pass
- [x] G3 Memory map, I/O, interrupts, timers, wait states (evidence: `docs/log/gba-03.md`): jsmolka memory passes
- [x] G4 DMA and the HLE BIOS (evidence: `docs/log/gba-04.md`): DMA, SWI services, IntrWait; jsmolka bios recorded at t003 (waiver)
- [x] G5 Backup memory (evidence: `docs/log/gba-05.md`): SRAM, Flash 64/128 K, EEPROM 512 B/8 K; jsmolka save/* pass; `gba-cli --save`
- [x] G6 PPU I (evidence: `docs/log/gba-06.md`; screenshots owner-approved 2026-11-27): LCD timing, BG modes 0-5, debug dumps; jsmolka bios + ppu pass
- [x] G7 PPU II (evidence: `docs/log/gba-07.md`; screenshot review delegated by the owner to the agent 2026-11-28): sprites, windows, blending, mosaic
- [x] G8 First playable (evidence: `docs/log/gba-08.md`; owner-reported on the Deck 2026-11-28, session log waived, replay screenshots delegated): GBA in `gb-sdl`, owner GBA ROMs 1 + 2
- [x] G9 Audio (evidence: `docs/log/gba-09.md`; owner-reported fine 2026-11-28, Deck test waived by the owner): PSG, FIFOs, sound DMA, `--wav`, audio-paced frontend
- [x] G10 Cartridge RTC (evidence: `docs/log/gba-10.md`; owner gate waived 2026-11-28, agent's checks accepted): GPIO + S-3511, `.rtc` sidecar; owner GBA ROM 2's clock set and relaunch checked by the agent
- [x] G11 Save states (evidence: `docs/log/gba-11.md`; owner gate waived 2026-11-28, agent tested F5/F6/F8 on Xvfb): `GBAS` container, 22 stress/error tests, 67/68 fields caught, owner GBA ROM 1 state check
- [x] G12 Accuracy triage and performance (evidence: `docs/log/gba-12.md`; Deck performance report deferred to G13 by the owner 2026-11-28; no toolchain): prefetch buffer, alyosha sweep 28/102, triage table, >= 3.3x real time
- [ ] G13 Polish, robustness, packaging, documentation, release (session 1 done, evidence: `docs/log/gba-13.md`; see "Next" for what is left)

## Decisions already made (plan authors; the owner asked for minimal steering, so these are defaults)
Change one only with a dated note here saying why.
- **One workspace, new crates** `gba-core` (std only) and `gba-cli`; the Game Boy crates are not modified except
  `gb-sdl`, which becomes console-agnostic in G1. **The `gb-sdl` name stays** (the Steam Deck `run.sh` launches it).
- **BIOS: high-level emulation by default**, with our own hand-written vector/IRQ stub; optional user BIOS image via
  config; nothing from a real BIOS is ever committed or bundled.
- **Timing: cycle-accounted bus with an event horizon** (CLAUDE.md 4.2); scanline PPU that draws each line at the
  start of HBlank; no prefetch buffer or memory contention until G12 decides.
- **Test oracles:** jsmolka `gba-tests` (MIT, pinned to commit `a7113b67...`), FuzzARM (GPL-3.0, local use only,
  pinned `a675329c...`), optional mGBA suite, hand-assembled mini ROMs. Pins confirmed with `git ls-remote` in G0 (2026-11-22); per-file SHA-256 in `scripts/fetch_gba_test_roms.sh`.
- **RTC (G10):** only if an owner game needs it; sidecar `.rtc` offset file; the core never reads a clock.
- **Non-goals:** link cable, rewind, fast-forward, solar/gyro/tilt/rumble, debugger GUI, shaders, per-game hacks.
- **G0 findings (2026-11-22, from the ROM sources; details in `docs/REFERENCES.md`):**
  - **G2 verdict = a register, no `TEST-ONLY` renderer.** jsmolka `arm`/`memory`/`bios`/`save` keep the failed test
    number in **r12** (0 = all passed), `thumb` in **r7**; the value survives in the final `idle: b idle` loop.
    The loop is reached only after `m_vsync` (needs `DISPSTAT` VBlank toggling) and the on-screen text; G2 stops at
    the idle loop, not at an instruction count, because 0 also means "not failed yet".
  - **G4:** `bios.gba` reads BIOS memory at address 0 and expects the last-fetched BIOS opcode (open bus);
    the HLE BIOS must model it.
  - **G5:** the save ROMs fake their ID strings without version digits (`SRAM_V  `, `FLASH_V `, `FLASH1M_V   `), so
    `detect_backup` requires no digits (4-byte alignment is the false-positive guard; alignment is unverified).
- **G4 decisions (2026-11-27, details in `docs/log/gba-04.md`):**
  - DMA runs at instruction boundaries from `Gba::step`, before HALT and IRQs; each unit is a timed bus read + write
    (1N then S, 2I/4I at the start), highest active channel per unit (pre-emption). VBlank/HBlank hooks wait for G6.
  - HLE SWIs run in Rust after the CPU enters Supervisor mode and return through our `movs pc, lr` at 0x188;
    IntrWait/VBlankIntrWait are hand-assembled ARM code in our image so IRQs nest inside the SWI.
  - **Owner-approved 2026-11-27:** the four documented BIOS-latch opcode values are data words in our image (GBATEK
    addresses, values from jsmolka's MIT `bios.asm`; no other word comes from a real BIOS).
  - **Waiver, owner-approved 2026-11-27, closed in G6:** jsmolka `bios.gba` test 3 needed the PPU's VBlank IRQ; it
    was recorded at r12 = 3 and passes since G6.
  - Div by zero (coordinator): r0 = +-1, r1 = numerator, r3 = 1, warning (hardware loops forever; unverified).
  - Unverified choices (DMA start delay placement, immediate+repeat one-shot, DMA latch, ArcTan algorithm, affine
    rounding, MidiKey2Freq formula, ...) are listed in the log. `Bios::Image` tested with a synthetic image only.
- **G5 decisions (2026-11-27, details in `docs/log/gba-05.md`):**
  - Backup routed before address alignment: 8-bit bus reads replicate the exact byte, 16/32-bit writes store one
    byte rotated by the lane (jsmolka sram/flash tests 4-9; GBATEK is silent). ID strings word aligned (GBATEK, now
    verified).
  - Flash: Panasonic 1B32h (64 K), Sanyo 1362h (128 K); erase/program and EEPROM writes complete instantly
    (unverified vs games that wait for busy). EEPROM size from the first DMA3 length to the chip (9/73 = 512 B,
    17/81 = 8 KiB) or the save-file size; unknown + CPU access = 8 KiB with a warning. EEPROM file = MSB-first blocks.
  - `save_data()` is `None` without a chip or before the EEPROM size is known; wrong-size loads are `SaveError`.
- **Serialisation per component** in the phase that creates it; G11 hardens and tests it.
- **G8 decisions (2026-11-28, details in `docs/log/gba-08.md`):**
  - The console decides acceptable save sizes (`Console::check_save_size`): GB keeps +-48 bytes for the RTC footer,
    GBA needs the exact chip size (EEPROM of unknown size: 512 or 8192). Saving is enabled from the cartridge's
    backup type (`has_battery`), not from `save_data()`, which is `None` for an EEPROM until first use.
  - `bios = path` is relative to the config file; unreadable or not 16384 bytes stops the program before SDL starts.
  - Unimplemented sound-driver/MultiBoot/HardReset/CustomHalt SWIs stay logged-and-ignored (no owner game calls them).
  - Local replays: one `tests/expected/local/` folder for both consoles; the ROM extension found decides which test
    runs an entry. GBA replays run in parallel threads (about 36 s for both).
- **G11 decisions (2026-11-28, details in `docs/log/gba-11.md`):**
  - Header: `GBAS`, version 1, BIOS mode + image hash, cartridge id (FNV of header 0xA0..0xC0 + ROM size), length,
    FNV-1a checksum; transactional load. State 835 KB for owner GBA ROM 1 (both frame buffers kept: 300 KB).
  - The RTC host-time `base` is a session setting, not state (changed G10's component layout before version 1).
  - Loads are refused if scheduled events lie before the cycle count or more than one period after it (a damaged
    state could otherwise hang catch-up loops). RTC write index validated (could panic). `Gba::dma_pending()` added.
  - DMA never stops half-way between steps, so `dma.last_channel` is always `None` at a save point: the one field
    the sensitivity check cannot catch.
  - Full scoreboard now about 11 min (target ~10): the owner GBA ROM 1 state check (~34 s) and `save_state` (~60 s). G12.
- **G12 decisions (2026-11-28, details in `docs/log/gba-12.md`):**
  - Oracle: alyosha-tas `gba-tests` (MIT, prebuilt, pinned; `unsafe/`, `Serial/`, jsmolka duplicates and the
    mid-line `stripes_x_offset` left out), recorded per ROM with its failure value. mGBA suite / `hw-test` not built.
  - Prefetch buffer (`prefetch.rs`): 8 halfwords; fills while the Game Pak bus is free; hit = 1 cycle; branch flushes
    unless the target is the next buffered halfword; full or 128 KiB boundary pauses, restart N; a Game Pak data
    access loses the halfword in flight and restarts sequential; an unstarted halfword is a direct read. The last
    three are experiment results (log). 22 -> 28 alyosha ROMs; time box reached.
  - `TIMER_START_DELAY` stays 0: delays 0-3 each made a different set pass (no evidence). `psr` confirms MRS SPSR
    in System = CPSR; psr test 4 (mode bit 4 forced) left.
  - Speed: text BGs drawn per tile, WAITCNT decoded once, `gba-cli` snapshots only for traces/checks. Owner GBA ROM 1
    3.40-3.45x (intro), 3.30x (gameplay replay); owner GBA ROM 2 6.2-7.2x; `gb-sdl` 36 % / 25 % of one core.
  - State version 2. Approved replay hashes re-recorded after review (owner GBA ROM 1: name entry gets one more scripted A).
  - Accepted simplifications (former STAND-INs): MEMCNT bits 0/5, Thumb open-bus variants, HLE SWI cycle costs.
- **G10 decisions (2026-11-28, details in `docs/log/gba-10.md`):**
  - Chip time = `base + offset + cycles / 16777216` (2000-2099); writes change only `offset`. The frontend stamps
    `base` (host UTC) at load and keeps `offset` in `<save>.rtc` (`gba-rtc 1` / `offset_seconds=N`), written only
    when it changes; `--record` and headless runs use the fixed base 2000-01-01 00:00:00.
  - Power-on chip = good battery: 24-hour mode, no power-off flag. Weekday derived (0 = Sunday, unverified).
    Control register not persisted. GPIO present on every cartridge, all ROM mirrors, 8-bit writes ignored.
  - Owner GBA ROM 2 resets the chip in its new-game sequence; with a working clock its text timing shifts, so three approved
    `owner_gba_2` hashes were re-recorded (2500, 9000; 6000 moved to 6100), same scenes, screenshots reviewed.
- **G9 decisions (2026-11-28, details in `docs/log/gba-09.md`):**
  - `apu/` owns I/O 0x060-0x0A7; PSG code adapted from `gb-core` (periods x4, two wave banks). The 512 Hz frame
    sequencer is a bus event; the mixer runs on a fixed 64-cycle grid (262144 Hz) caught up lazily (before sound
    register accesses, FIFO pops, drains), box-filtered to the output rate. Output scale: FIFO at 100 % = full scale.
  - Timers report each overflow with its cycle; DMA1/2 special timing = FIFO mode (4 words, fixed destination, FIFO
    chosen by DAD), started at the next instruction boundary.
  - No high-pass filter, no PWM-resolution emulation, PSG centred; unverified FIFO edge cases listed in the log.
  - Owner GBA ROM 1 headless with sound: 223 frames/s (3.7x real time; G8 silent: 276). G12 measures.
- **G6 decisions (2026-11-27, details in `docs/log/gba-06.md`):**
  - The PPU owns palette/VRAM/OAM and LCD registers 0x000-0x057; the bus keeps mirrors, widths and masks. Two
    events per line on the horizon: line start (VCOUNT, VBlank at 160, flag off at 227, VCount match) and HBlank
    start at cycle 1006 (flag, IRQ on all 228 lines, and on lines 0-159: draw the line, step affine refs, HBlank DMA).
  - Lines are drawn whole at HBlank start into a back buffer swapped at VBlank; `run_frame` ends at VBlank start.
  - Unverified: HBlank IRQ in VBlank lines (GBATEK contradicts itself; mGBA fires it), the VCount IRQ on an LYC
    write that creates a match, power-on BGxPA/PD = 0x100 (mGBA; RegisterRamReset writes it too), BG tiles past
    0x10000 drawn transparent, post-boot VCOUNT = 0.
  - CPU verdicts stay register-based (G2); the screen is an extra check against owner-approved references.
- **G7 decisions (2026-11-28, details in `docs/log/gba-07.md`):**
  - `ppu/compose.rs::compose_pixel` owns every priority/effect rule; `obj.rs` decodes OAM per line (no cache);
    `window.rs` gives per-pixel enable bits. Mosaic is applied at the sampled position; affine BGs latch the
    reference point per vertical mosaic block (new PPU state field).
  - **Window X1 > X2 / Y1 > Y2 = "X2 = 240" as GBATEK says**, not the wrap of mGBA/NBA (unverified; first thing to
    check if a game's window misbehaves at the edge). Unverified: prohibited OBJ mode/shape hidden, OBJ mosaic
    screen-aligned, blend fractions dropped, a window without the effect bit also stops semi-transparent blending.
  - mGBA `video` / `nba-emu/hw-test` need devkitARM: G12 candidates.
- **G2 decisions (2026-11-27, details in `docs/log/gba-02.md`):**
  - Verdict = register at the first unconditional branch-to-self (checked: the only one in `arm.gba`/`thumb.gba`
    is `idle`); no TEST-ONLY renderer. FuzzARM: pass = self-branch, fail = EWRAM report + key wait (hang).
  - Pipeline modelled literally; R15 = next fetch address. The CPU drives S/N (as the ARM7's SEQ pin does);
    `Bus::access_cost` maps (region, width, S/N, WAITCNT) to cycles. Access then tick. Code fetch after a data
    access is N (mGBA/NBA behaviour; same totals as GBATEK's table).
  - Unverified choices: post-boot R0-R12 = 0 and CPSR = System with I=F=0; multiply leaves C unchanged; MRS SPSR in
    User/System returns CPSR; exception return without SPSR leaves CPSR; condition 0xF never executes.
  - The CPU landed in one commit, not one per instruction group: both ROMs passed on the first run.
- **G3 decisions (2026-11-27, details in `docs/log/gba-03.md`):**
  - `bus::decode` is the single region/mirror decision; I/O goes through the `io.rs` table at halfword granularity.
    Unreadable I/O halves read 0 if the other half of the word reads, else open bus (upper-readable case unverified).
  - Open bus = last fetched opcode; BIOS latch = last BIOS fetch. The BIOS IRQ handler has no flag side effects
    (GBATEK listing); our stub was already that shape. Post-BIOS I/O: POSTFLG = 1, SOUNDBIAS = 0x200 only.
  - Unverified constants, G12 decides with timing ROMs: `IRQ_LATENCY_CYCLES` = 0, `TIMER_START_DELAY` = 0, prescaler
    phase relative to timer start, KEYCNT evaluated on change. Stop mode = halt + warning.
  - Event horizon: `tick` processes events only at `next_event`; guarded by a per-cycle reference equivalence test.
  - Deviation: the memory map, interrupts/keypad/HALT and timers landed in one code commit (shared I/O dispatch);
    jsmolka `t052` actually runs in bitmap mode 4 (its `bic` leaves bit 2), noted in the log.

## Owner inputs
- [x] G12 (2026-11-28): toolchain: the owner tried, devkitPro's server refused (403); "implement the first
      workaround" (prebuilt alyosha-tas ROMs). Accuracy depth: "Prefetch, time-boxed". Deck performance report:
      "Defer to G13" (check CPU use and frame drops when testing the G13 package).
- [x] G11 owner gate (2026-11-28): "If you can test the F5/F6/F8 functionalities yourself, do it and close the gate
      yourself": agent's Xvfb checks replace the owner-reported test; Deck check waived.
- [x] G10 owner gate (2026-11-28): "I accept your checks": the agent's owner GBA ROM 2 clock-set/relaunch check and frontend
      `.rtc` checks replace the owner-reported test (waiver).
- [x] G9 owner gate (2026-11-28): "the audio seem fine". Deck test waived after a clean first desktop run; the agent
      runs desktop checks itself (real audio through WSLg PulseAudio).
- [x] GBA games (2026-11-28): the ROMs in `roms/`. `owner_gba_1.gba` = OWNER GBA 1, ABDE, Flash 128 K, no RTC;
      `owner_gba_2.gba` = OWNER GBA 2, ABCE, Flash 128 K, cartridge RTC (G10). No game-code table exists.
- [x] G8 owner gate (2026-11-28): Deck play test passed (owner-reported, GBC games unchanged); Deck session log
      waived; replay screenshots delegated to the agent. The owner prefers that the agent tests everything it can
      itself (Xvfb + xdotool in WSL, installed by the owner) and asks only for Deck/physical checks.
- [ ] G13: Deck performance report (deferred from G12): CPU use and any frame drops during play.
- [ ] Whether to push commits and tags (always ask).

## Open issues carried over from the Game Boy project (none block this work)
- Owner's last Deck launch of the final Game Boy package and the first GitHub Actions run were still pending when
  the Game Boy project closed. Check CI status with the owner once.
- Known Game Boy accuracy failures are listed in `docs/ACCURACY.md`; they are not GBA work.

## Stand-ins after G12 (`grep -rn "STAND-IN\|TEST-ONLY" crates/`: no STAND-IN left)
- Logged and ignored by decision (G8, not a stand-in): SWIs 1Ah-1Eh, 20h-2Ah (sound driver, MultiBoot, HardReset,
  CustomHalt) warn once and return.
- Accepted simplifications (G12, listed in `docs/ACCURACY.md`): open-bus per-region Thumb variants, MEMCNT bits 0/5,
  HLE SWI cycle costs.
- TEST-ONLY (permanent, `cfg(test)`): `timer::ReferenceTimers`, the bus reference mode (horizon check), the RTC's dead
  battery; `gb-sdl` tiny GBA ROMs for its unit tests.

## TODO carried to later phases
- Test time (G12: 12 min 09 s, target ~10): the Game Boy `doctor_trace` suite varies 85-158 s with unchanged code
  (logs read from the Windows drive). G13: keep test data on the Linux file system in WSL.
- If a game hangs while saving, revisit the instant-completion and Flash-ID decisions (G5 log, decisions 1-2);
  Owner GBA ROMs 1 and 2 save fine.

## Next (resume here)
G13 session 1 (2026-11-28) was stopped early by the owner; done and committed: robustness suite (2 HLE BIOS bugs
fixed: affine overflow panic, 373 s hang from a garbage count), audit, dead-code pass, doctor-log cache + seconds
column in the scoreboard, package `--self-test`, README / ARCHITECTURE (GBA section 10) / STEAMDECK (section 14) /
package README rewritten. Checked before the commit: fmt, clippy `-D warnings`, `gba-core` unit + robustness + PPU
+ bios tests, `gba-cli` and `gb-sdl` tests. **The full `run_all_tests.sh` was NOT re-run after these changes.**

Left to close G13 (in this order):
1. Run the full `scripts/run_all_tests.sh` in WSL: must be 0 failed, 748 + 11 new (9 robustness, 2 swi unit) =
   759 passed expected; record the wall time (target ~10 min, check the doctor-log cache worked).
2. Robustness deep sweep: `GBA_ROBUSTNESS_SCALE=3 cargo test -p gba-core --test robustness <name> -- --nocapture`
   per test, read the `slow step:` lines; a 20x run spent >40 CPU-min in one test without failing. Fix the root
   cause if it is a near-hang (likely another HLE BIOS service with a huge count/length), add a regression test.
3. Task A.2: run `gba-cli` and `gb-sdl` (Xvfb) on generated corrupt `.gba`/`.sav`/`.rtc`/state files (not
   committed): one-line error + exit 1, bad `.sav` moved to `.sav.bad`. Log the output.
4. Build the package (`scripts/package_deck.sh`), smoke-test it on Xvfb (.gb/.gbc/.gba in the list, a GBA game
   boots, saves, state slots).
5. Docs still to do: `docs/ACCURACY.md` (paste the new table with the seconds column, add a GBA robustness line),
   `docs/REFERENCES.md` check, CLAUDE.md (phase index ticked, layout, "GBA lessons" list in section 12), this
   file's top summary as the finished-project page, tick/annotate every phase gate checklist G0-G13,
   `scripts/check_docs.sh`.
6. Owner: Deck test of the package (`docs/STEAMDECK.md` section 14, incl. the deferred G12 CPU-use / frame-drop
   check), first remote CI run, decide on the shared-crate proposal (`docs/log/gba-13.md`, ~200 duplicated lines
   between `gb-cli` and `gba-cli`), whether to push.
7. Gate commit, local tag `gba-phase-13-done` after the owner's report; propose (do not run)
   `git tag -a gba_emulator_released -m "Game Boy Advance support released"`.
