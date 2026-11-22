# PROGRESS — Game Boy Advance support

**Current phase:** G1 Frontend, gate nearly met (owner desktop check pending; G0 done, tag `gba-phase-0-done`). **Last updated:** 2026-11-22.

This file is the *current status page*: keep it under about 150 lines. Real command output and long evidence go in
`docs/log/gba-NN.md` (one file per phase, you create it); this file only summarises and points there. The finished
Game Boy project's full log (678 lines) is archived at `docs/archive/gb_markdowns/PROGRESS_gb.md`.

## Where things stand (read this first)
- **The Game Boy / Game Boy Color emulator is finished and released** (git tag `game_boy_emulator_released`, commit
  `5bc29e2`). Baseline the GBA work must never lower: `scripts/run_all_tests.sh` -> 337 passed, 0 failed, 1
  deliberate skip (WSL, 2026-11-17). Re-measured in G0: unchanged, plus 29 new GBA tests (366 passed, 0 failed, 2 deliberate skips).
- **GBA work: skeleton only (G0).** `gba-core` has the cartridge header/backup parser and placeholder API;
  `gba-cli run <rom>` prints the header; nothing is emulated. Instructions: `CLAUDE.md`, then the current phase file in
  `docs/phases/`. Phase index is in `CLAUDE.md` section 11.
- **Checks:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  `scripts/run_all_tests.sh`, `scripts/check_docs.sh`. Build and test in WSL:
  `wsl bash -lc "cd /mnt/c/Users/jacop/Desktop/projects/GB_SD_emulator && CARGO_TARGET_DIR=~/gb-target scripts/run_all_tests.sh"`.
- **Git:** `master` tracks `origin/master`. The remote tag `game_boy_emulator_released` exists. Commits and phase
  tags are local until the owner says to push (CLAUDE.md section 7, rule 9).

## Status by phase
- [x] G0 Bootstrap (evidence: `docs/log/gba-00.md`; first remote CI run pending, owner): scope switch, `gba-core`/`gba-cli` skeleton, pinned test ROMs, harness, CI
- [ ] G1 Frontend (evidence: `docs/log/gba-01.md`; owner desktop check pending): `Console` abstraction, Game Boy only, zero behaviour change
- [ ] G2 CPU: ARM7TDMI, ARM + Thumb, cycle-accounted
- [ ] G3 Memory map, I/O, interrupts, timers, wait states
- [ ] G4 DMA and the HLE BIOS
- [ ] G5 Backup memory (SRAM, Flash, EEPROM) and save files
- [ ] G6 PPU I: timing, backgrounds, debug dumps
- [ ] G7 PPU II: sprites, windows, blending, mosaic
- [ ] G8 First playable: GBA in the frontend, real games
- [ ] G9 Audio
- [ ] G10 Cartridge RTC (conditional: skipped if no owner game needs it)
- [ ] G11 Save states
- [ ] G12 Accuracy triage and performance
- [ ] G13 Polish, robustness, packaging, documentation, release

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
- **Serialisation per component** in the phase that creates it; G11 hardens and tests it.

## Owner inputs
- [ ] GBA game titles and ROM location: **ask at the start of G8, not earlier** (record titles, game codes, detected
      backup types here).
- [ ] Whether the owner wants the mGBA test-suite toolchain installed (G12; default: no).
- [ ] Whether to push commits and tags (always ask).

## Open issues carried over from the Game Boy project (none block this work)
- Owner's last Deck launch of the final Game Boy package and the first GitHub Actions run were still pending when
  the Game Boy project closed. Check CI status with the owner once.
- Known Game Boy accuracy failures are listed in `docs/ACCURACY.md`; they are not GBA work.

## Next (resume here)
1. Owner: 5-minute desktop check of a Game Boy game (list, play, save, back to list); then tick the G1 gate, tag `gba-phase-1-done`.
2. Then read `docs/phases/gba-02-cpu.md`.
