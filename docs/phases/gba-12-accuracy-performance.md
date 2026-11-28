# Phase G12 — Accuracy triage and performance

## Goal
Know exactly what the emulator gets wrong and decide, by impact on the games the owner plays, what to fix; and make
sure it runs fast enough on the Steam Deck. **Scoreboard plus triage, not a rewrite**: this is the same bargain
the Game Boy project made (owner decision there: no deep accuracy rewrites; 13 CPU-timing ROMs, 6 PPU-timing ROMs,
one APU ROM and six speed-switch ROMs were left failing on purpose and nobody noticed in the games).

## Prerequisites
Phase G11 gate met. Read `docs/ACCURACY.md` (the Game Boy scoreboard and triage table are the format to follow).

## Tasks
1. **Scoreboard**: run every GBA suite available and record per-ROM results in `docs/ACCURACY.md`: jsmolka (all),
   FuzzARM (all five ROMs; record the failing instruction classes), hand-assembled suites, and, if the owner agrees
   to install the toolchain, build the **mGBA test suite** (MIT; needs devkitARM; it ships a `docker-build.sh`)
   and record its groups: memory, I/O reads, timing, timer count-up and IRQ, DMA, shifter, carry, multiply long,
   misc edge cases, BIOS maths, video. Also look at `nba-emu/hw-test` (contents not yet checked) and the Audio
   Advance test ROMs. Results of a suite with failures become **recorded tests** (assert the exact passing set).
   Pass criteria for the mGBA suite are on screen; if it exposes results in RAM, use that, otherwise screenshot
   comparison with owner-approved references. Do not build a toolchain without the owner's say-so.
2. **Triage table** as in the Game Boy `ACCURACY.md`: each failure, its impact on real games (a judgement from what
   the test checks, stated as such, not measured), and a decision (fix now / left / left and why).
3. **Candidates to evaluate (do not assume they are needed)**, each only if a named game or a recorded failure
   justifies it, one commit each with the test that motivated it:
   - **Game Pak prefetch buffer** (WAITCNT bit 14): affects ROM access cost when code runs from ROM; the cost
     function is already isolated in `Bus::access_cost` (CLAUDE.md 4.2).
   - **PPU/CPU memory contention** (VRAM, palette, OAM stalls during draw) and OAM access during HBlank.
   - **Sprite pixel budget per line** (the ~1210-cycle limit).
   - **IRQ and DMA latency details**, timer start delay, HBlank flag offset within the line.
   - **Open-bus values** that depend on the prefetch state (`STAND-IN(phase 12)` tags from G3/G4).
   - **Real BIOS timing for SWIs** (HLE charges an approximation).
   - **Mid-scanline register effects**: the renderer samples registers at HBlank start; a pixel-FIFO-style
     renderer is the deep fix and is **out of scope unless the owner asks**.
4. **Performance gate**: build `--release` (fat LTO is already configured). Measure, on the dev laptop in WSL,
   headless: `time gba-cli run <game> --frames 3000` for each owner game (and a worst-case scene if found), and the
   `gb-sdl` CPU share with SDL dummy drivers (the Game Boy numbers were ~13-15 % of one core at 1x, ~12x real time
   headless, on an AMD Ryzen 5 7520U; the Deck's APU is of the same class, so treat the laptop as a good proxy). **Gate: at least
   3x real time headless, with the PPU and (after G9) the APU on.** If it fails, profile first (`perf` under WSL, or
   timing counters in a test build), then in this order: avoid per-pixel allocations and bounds checks in
   `render_line`; make the event-horizon fast path a single compare; add inlined fast paths in `Bus::read/write`
   for IWRAM/EWRAM/ROM; only then consider 4096/1024-entry decode tables for ARM/Thumb. Record before/after numbers
   for every change; revert changes that do not help.
5. **Real-device check**: the owner runs `top` (or Steam's performance overlay) on the Deck during play, and
   reports CPU use and any frame drops (**owner-reported**).
6. Update `docs/ACCURACY.md` (GBA section, same table format), `docs/log/gba-12.md`, checklist, `PROGRESS.md`.

## Known pitfalls
- A "fix" that makes one ROM pass and breaks a recorded replay is a regression: run `gba_local` after every change.
- Do not accept a timing change you cannot test: every change needs a test ROM result or a hand-assembled ROM
  whose expected count is written down from the docs.
- Triage by games the owner plays; resist fixing the whole suite because it is there (the Game Boy log: "no
  accuracy fix is justified by a game the owner plays, so no code change").
- Time-box each accuracy item (one experiment matrix, one trace diff, one afternoon equivalent); record the
  hypothesis and stop.

## Gate (definition of done)
- [x] `docs/ACCURACY.md` has the current GBA scoreboard (script-produced rows plus recorded sweeps) and triage table.
      (2026-11-28: 748 passed; `alyosha_sweep` recorded 28/102; GBA triage table.)
- [x] Every fix made has a test that failed before and passes after; Game Boy totals unchanged.
      (Prefetch: `irq_timers` 0x4317 = 179 cycles, was 181; 6 alyosha ROMs newly pass. GB rows unchanged.)
- [x] Performance gate met, with numbers in the log (or the owner explicitly accepts the measured speed).
      (owner GBA ROM 1 3.30x gameplay / 3.40-3.45x intro, owner GBA ROM 2 6.2-7.2x; `docs/log/gba-12.md`.)
- [x] Owner's Deck performance report logged. **Deferred to G13 by the owner (2026-11-28)**: checked with the G13
      Deck package; laptop numbers stand in until then.
- [x] `STAND-IN` grep for the whole tree is empty or each remaining tag is listed in `ACCURACY.md` as an accepted
      simplification. (Empty except the convention line in `lib.rs`; three re-tagged as accepted, listed.)
- [x] fmt, clippy, scoreboard green; docs, log, checklist, `PROGRESS.md`, tag `gba-phase-12-done`.
      (Evidence: `docs/log/gba-12.md`. Test time 12 min 09 s, over the ~10 min target: G13 item.)

## Out of scope
Pixel-FIFO PPU, cycle-exact bus contention beyond what a named game needs, link cable, e-Reader.
