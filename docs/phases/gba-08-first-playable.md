# Phase G8 — First playable: GBA in the frontend, real games, triage

## Goal
A GBA game runs from the game list on the desktop and on the Steam Deck, silent for now, with input, battery
saves and recorded-replay regression tests. This is a **compatibility and debugging** phase: most code exists; the
work is finding what real games need beyond test ROMs (the Game Boy equivalent was owner GB ROMs 1/2, and it found
no bugs because the test ROMs had been thorough: do not assume that here, GBA games are far harder on an emulator).

## Prerequisites
Phases G0-G7 gates met. **Human action required, ask once, now:**
1. Which GBA games do you want to play? (At least one is needed for the gate; ideally one per backup type you care
   about. If the answer is a known series, say which titles: owner GBA ROM 1 and its sister release use Flash and no RTC; owner GBA ROM 2 and its sister releases
   use Flash and an RTC, which is phase G10. Nothing in this plan assumes a title.)
2. Put your own dumped ROMs in `games/` (or `roms/`). Do not search for, download, or suggest sources for ROMs.
3. Confirm you can test on the Deck for this phase (a USB stick or SSH copy of the package, as before).
Record the answers and each game's header facts (code, size, detected backup type) in `PROGRESS.md`. If no ROM is
present, do tasks 1-4 and 8 only, then ask.

## Tasks
1. **`GbaConsole` adapter** in `gb-sdl/src/console.rs` implementing the G1 trait: size 240x160, `Pad` -> `Keys`
   (L/R included), `produces_audio() == false` until G9 (frontend uses the timer pacer), `save_data` /
   `load_save_data`, `take_save_dirty` through the existing 30 s / quit / focus / signal flush path, state functions
   stubbed with a clear "not yet" error (G11), `dmg_palette_applies() == false`. `open_console` routes `.gba` to it.
2. **Library**: scan `["gb","gbc","gba"]`; the list shows all three kinds (a plain extension tag is enough). Folder
   mode saves go to `saves/<game>.sav` exactly as for Game Boy games; direct mode beside the ROM. A save of the
   wrong size is moved to `.sav.bad`, never loaded, never overwritten.
3. **BIOS option**: config key `bios = path` (optional). If set and readable it is used as `Bios::Image`; if set and
   unreadable it is a clear config error; if absent HLE is used. Add it to `config.example.ini` and its template
   test. The package never contains a BIOS.
4. **Input scripts for GBA**: `crates/gba-core/src/input_script.rs` (copy the Game Boy format and parser, add `L`,
   `R`), `gb-sdl --record` and `gba-cli --input` for GBA ROMs; recording ignores the `.sav` (neither read nor
   written), as on the Game Boy, so replays start from a fresh boot and the owner's saves are never touched.
5. **`tests/gba_local.rs`**: for each `tests/expected/local/<name>.hashes` + `<name>.input` + `games|roms/<name>.gba`,
   replay and check frame hashes; skip with a message when anything is absent (copy the Game Boy
   `gb_local.rs` pattern). Keep replays short; time them.
6. **Warnings channel**: print `Gba::take_warnings()` at exit and in the window title area for 3 s when new ones
   appear (unimplemented SWI, unknown backup, unsupported feature). This is the primary triage signal.
7. **Triage loop**, per game: boot -> intro/title -> new game or continue -> first interactive scene -> save in game
   -> quit -> relaunch -> continue. For every failure: reproduce headlessly (record a script), identify the root
   cause with the debugging playbook (CLAUDE.md section 8), fix in the core, add a regression test (hand-assembled if
   possible), log it. Likely first suspects, in order: (a) a black or white screen: post-BIOS state, stack pointers,
   IRQ dispatcher stub, forced blank; (b) a freeze waiting for VBlank: `VBlankIntrWait`/`IntrWait` flag handling, IRQ
   latency; (c) garbled graphics: VRAM mirror/byte-write rules, 8 bpp tiles, affine reference points, OBJ mapping;
   (d) missing sound driver SWIs: implement the ones the game calls (G4 task 6 logs them); (e) "save failed" or a
   game that never finds its save: backup type detection, flash IDs, EEPROM size; (f) crashes after a save: flash
   command timing.
8. **Deck package**: `scripts/package_deck.sh` already refuses `.gba` files; confirm the package still builds with the
   GBA-capable binary, same `run.sh`, same file list. The owner copies the new package and plays.
9. **Docs**: README (GBA games supported, controls table: L/R), `docs/STEAMDECK.md` (L1/R1 are L/R in games and
   page keys in the list; the GBA picture is 240x160 and scales 5x on the Deck's 1280x800 screen), `docs/log/gba-08.md`,
   `PROGRESS.md`.

## Known pitfalls
- No per-game hacks. A game-specific fix is a symptom: find the hardware behaviour. The single allowed exception is
  the cartridge-hardware table in CLAUDE.md section 7 rule 6, with owner approval.
- Do not add audio, fast-forward, or save states here ("while you're here" is how scope slips).
- The first long recording is the best regression asset: keep it short enough for `run_all_tests.sh` (a few
  thousand frames), and record a second one that covers a save and a reload through a state-free path (recordings
  ignore `.sav`, so a save/reload check is by owner report, as on the Game Boy).
- Windows Smart App Control, WSL: use the documented build environment.

## Gate (definition of done)
- [x] Owner named at least one game; each named game boots, reaches interactive play, and can **save and reload**
      (**owner-reported**, with the Deck session's messages logged: `./gb-sdl 2>&1 | tee session.txt` from Konsole,
      contents into `docs/log/gba-08.md`. *2026-11-28: `gb_log.txt` came from an older launcher; the packaged
      `run.sh` keeps no log of a normal session, only `last_error.txt` after a failure.* **Met 2026-11-28:**
      Owner GBA ROMs 1 + 2, owner-reported on the Deck; the session log was waived by the owner in favour of the agent's
      Linux desktop runs; `docs/log/gba-08.md`, "Owner gate".)
- [x] At least one recorded replay with owner-approved hashes passes in `gba_local.rs`; replay twice gives identical
      hashes (determinism). *(2026-11-28: owner GBA ROMs 1 and 2 agent-scripted replays; screenshot approval delegated
      to the agent by the owner; run twice with identical hashes; must-fail control fails.)*
- [x] No panic or hang over each game's longest replay; `Gba::take_warnings()` output for each game is recorded
      and every item either fixed or explained. *(2026-11-28: none for either game; `docs/log/gba-08.md`.)*
- [x] Per-game-hack grep over `crates/` (game titles, game codes, `title ==`) shows only header printing, fixtures,
      and the approved table if one exists. *(2026-11-28: fixtures and doc examples only; log.)*
- [x] `STAND-IN(phase 8)` items (sound-driver SWIs from G4 task 6): each one a game calls is implemented; the rest
      are listed in PROGRESS.md as logged-and-ignored. *(2026-11-28: no game calls one; all logged-and-ignored.)*
- [x] All earlier ROM gates, Game Boy totals unchanged; fmt, clippy, scoreboard green. *(2026-11-28: 638 passed, 0 failed,
      2 deliberate skips; Game Boy core rows unchanged; `docs/ACCURACY.md`.)*
- [x] Docs, log, checklist, `PROGRESS.md`, tag `gba-phase-8-done`. *(2026-11-28.)*

## Out of scope
Sound, RTC, save states, accuracy beyond what a named game needs, performance work (measured in G12).
