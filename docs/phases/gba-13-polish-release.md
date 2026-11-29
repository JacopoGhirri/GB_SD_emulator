# Phase G13 — Polish, robustness, packaging, documentation, release

## Goal
Finish the GBA work the way the Game Boy work was finished: a robustness test that tries to break the loaders, a
Steam Deck package the owner has launched on the Deck, dead code removed, documentation that is true, and a clean
state to tag. No behaviour change beyond bug fixes the robustness test finds.

## Prerequisites
Phases G0-G12 gates met (G10 may be "skipped by decision"). Read `docs/archive/gb_markdowns/phases/08-polish-
accuracy.md` and `09-cleanup.md` for the checklists that worked.

## Tasks

### A. Robustness (`crates/gba-core/tests/robustness.rs`)
1. Fixed seeds, every loop bounded by a step count, about 10 s total, copying the Game Boy test's structure:
   files shorter than a header (every length 0..0xC0); ROMs of absurd size claims; random noise ROMs (400) and
   damaged valid ROMs (600: header lies, random bytes flipped, random IO register traffic by hand-assembled code)
   executing until a step budget, which must never panic, hang or overflow; every backup type with corrupt or
   truncated save files at every boundary length; corrupt RTC sidecar files (G10); 300 random/truncated/bit-flipped
   save states. ARM and Thumb **random-instruction fuzz**: random 32-bit and 16-bit words executed from RAM must
   not panic (undefined instructions take the undefined vector; unusual modes stay legal). The Game Boy version
   found one real overflow bug: expect something here, and fix the root cause with a regression test.
2. Run the real binaries on generated corrupt files (not committed): `gba-cli` and `gb-sdl` print a one-line error
   and exit 1 for unusable input, play the rest without crashing, and move a bad `.sav` aside as `.sav.bad`.
3. Audit as in the Game Boy phase: `unsafe` appears nowhere; `gba-core` uses no `std::fs/thread/time/env/net`;
   non-test `expect`/`unwrap` only on constants, each justified; every failure path returns an error.

### B. Packaging for the Steam Deck
4. `scripts/package_deck.sh` builds the package with the GBA-capable `gb-sdl` (the **binary stays `gb-sdl`**).
   Package contents unchanged (`gb-sdl`, `run.sh`, `config.ini`, `README.txt`, `LICENSE`, empty `games/`); the
   script's check that refuses `.gb/.gbc/.gba/.sav/.state*/.bin` files must still be true (add a test or log line
   that proves it fails on a planted `.gba`). `config.ini` template lists `bios`, `key.l/r`, `pad.l/r`; the
   template test proves it equals the defaults.
5. `docs/STEAMDECK.md`: GBA specifics (L/R, 240x160 at 5x, save and state locations, `bios` option and that none is
   required, how to read the warnings (`./gb-sdl 2>&1 | tee session.txt` in Desktop Mode, or `last_error.txt`), what Steam Input back buttons can do). Keep every instruction that
   was confirmed on hardware; mark new ones unconfirmed until the owner confirms.
6. **Owner Deck test** (the closing human gate): unpack the newest `release/gb-sdl-deck.tar.gz`, add games, launch
   from Game Mode, check (a) the list shows `.gb`, `.gbc` and `.gba` games, (b) a Game Boy game still works exactly
   as before, (c) a GBA game plays with correct controls incl. L/R, (d) sound, (e) in-game save survives quit and
   relaunch, (f) state slots, (g) exit via Steam / Start+Select to list. Log what the owner reports, verbatim.

### C. Cleanup and documentation
7. **Dead code**: repeat the Game Boy method: make component modules private, drop unused re-exports, let the
   compiler report dead items; list what was deleted and what was kept and why in the log. Check unused
   dependencies, scripts nothing calls, stale `#[allow]`s, config keys nothing reads. Duplicated helpers between
   `gb-cli` and `gba-cli` are measured: if more than about 150 lines are duplicated, propose (do not silently do) a
   shared crate to the owner.
8. **Docs agree with the code and with each other**: README (features, controls, quick start for `.gba`, legal note
   mentions the BIOS policy), `docs/ARCHITECTURE.md` gains a GBA section (timing model with the event horizon,
   components table, BIOS stub, backup chips, how to add a backup type, how to add a test suite) and fixes the
   statement "No link cable..." to cover both consoles, `docs/ACCURACY.md`, `docs/REFERENCES.md`, `docs/STEAMDECK.md`.
   Every command, path, key and number checked against reality; `scripts/check_docs.sh` passes.
9. **CLAUDE.md and PROGRESS.md reflect the finished project**: phase index ticked, non-goals current, layout
   current, lessons section extended with anything this project taught (add a short "GBA lessons" list, carrying the
   same bar as section 12). `PROGRESS.md` top summary explains status and how to run the checks.
10. **Phase files**: every gate checklist ticked or annotated (waivers with date and reason).

## Gate (definition of done)
- [x] Robustness suite passes; bugs it found are fixed with regression tests and listed in the log. (3 HLE BIOS
      bugs: affine overflow, affine count hang, decompression size near-hang; `docs/log/gba-13.md`, 2026-11-29.)
- [x] `scripts/run_all_tests.sh`: 0 failed; totals recorded in `docs/ACCURACY.md`; Game Boy rows unchanged.
      (2026-11-29, after the last code change: 760 passed, 0 failed, 2 deliberate skips, 9 min 54 s.)
- [x] fmt, clippy `-D warnings` clean; `check_docs.sh` passes; the dead-code record and the stale-statement list are
      in the log. (Log: "Dead code", "Stale statements fixed"; check_docs: 49 files, 2026-11-29.)
- [x] Deck package built; owner's Deck report (task 6) logged; CI's first remote run observed by the owner.
      (Package built, self-test and Xvfb smoke test passed 2026-11-29, log "Package". Owner-reported 2026-11-29:
      all checks good on the owner's Deck and on a fresh installation on a second Deck. CI: every GitHub Actions run
      on `master` succeeds, up to `658cf2a` (G13 session 2); log "Owner Deck test and CI".)
- [x] Final tree: `git status` clean, no `STAND-IN`/`TEST-ONLY` tags left unexplained, no ROMs/BIOS/saves tracked
      (`git ls-files | grep -iE '\.(gba|gb|gbc|sav|state[1-9])$|bios'` is empty). (2026-11-29: no STAND-IN; the five
      TEST-ONLY tags are listed in PROGRESS.md; the grep lists only our HLE source/doc files named `bios*` (`.rs`,
      `.md`), no image: `... | grep -vE '\.(rs|md)$'` is empty.)
- [x] Docs, log, checklist, `PROGRESS.md`; local tag `gba-phase-13-done`. (2026-11-29.)

## Release
After the owner confirms the gate: propose, do not execute, the release steps: `git tag -a
gba_emulator_released -m "Game Boy Advance support released"` on the final commit, then the owner decides when
to push commits and the tag (CLAUDE.md section 7 rule 9).

## What's next (for the human, not the agent)
The core is deterministic and headless-friendly, so the same ideas apply as for the Game Boy: an agent playing
through the headless API for ML experiments, recording tools around the input-script format. Possible later
features, each needing an owner decision: fast-forward via a keyboard key mapped from a Steam Input back button
(root-cause the trigger problem first), colour correction for the GBA LCD, the optional mGBA suite toolchain, a
pixel-FIFO PPU, renaming `gb-sdl` (breaks the Deck shortcut: coordinate it).
