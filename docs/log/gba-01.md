# Phase G1 evidence log

Commands run in WSL on 2026-11-22 (CARGO_TARGET_DIR=~/gb-target). Real output, trimmed.

## What changed (gb-sdl only; gb-core untouched)
- New `console.rs`: `Console` trait, `Pad` (ten buttons, low 8 bits = `gb_core::Buttons` layout),
  `open_console` (by extension; `.gba` -> "not supported yet"; unknown extensions still go to the Game Boy
  core, as before), `GbConsole` adapter, `MENU_SIZE`, `GAME_EXTENSIONS`.
- `game.rs`, `save.rs`, `files.rs`, `audio.rs` talk to `dyn Console`. The RTC stamp / catch-up moved into the
  adapter (`has_rtc`, `rtc_catch_up`, `rtc_stamp`), same order of calls as before.
- `frontend.rs`: texture is (re)created per picture size (`set_picture_size`); `video.rs` takes the size.
  The game list always sets 160x144; a game sets its console's size. Windowed resize only when the size changes.
- `config.rs` / `input.rs`: L and R (keys Q / W, pads leftshoulder / rightshoulder); `Target::Button` is u16.
  `config.example.ini` updated. User bindings now come **before** defaults in `Bindings`, so an older
  `key.slow_mo = Q` still beats the new default L (test added).
- `library::scan` takes the extension list (G1 passes `gb`, `gbc`).

## Decisions / deviations from the suggested trait
- `take_save_dirty` is **not** in the trait yet: `SaveFile` already compares bytes with the last write, which works
  for any console, and an unused trait method fails clippy `dead_code`. Revisit in G8 when the GBA adapter exists.
- `supports_recording`, `set_muted_channels`, `has_rtc`/`rtc_*` were added (needed to keep behaviour identical).
- `--record` on a console without recording support is refused in `game::play` with a clear message.

## Existing tests edited (all because a name or signature moved, no assertion weakened)
- `input.rs`: `Buttons::X` -> `Pad::X` in 6 tests (type is now `Pad`/u16).
- `video.rs`: `integer_scale` / `dest_rect` take `(window, picture)` tuples; same expected numbers for 160x144.
- `library.rs`: `scan(&d)` -> `scan(&d, GB)` with `GB = GAME_EXTENSIONS`.
- `config.rs`: `Buttons::X` -> `Pad::X`.

## New tests (+9 vs the G0 baseline of 366)
console.rs: 6 (Pad round trip of all eight GB buttons, L/R ignored, ten distinct bits, `.gba` error, GB dispatch,
minimal ROM through the trait). config.rs: 2 (L/R defaults and rebinding, user binding beats another control's
default). video.rs: 1 (Deck screen fits 240x160 exactly at 5x = 1200x800).

## Scoreboard (scripts/run_all_tests.sh)
```
unit: gb_sdl                            84       0       0        0
unit: gba_cli                            8       0       0        0
unit: gba_core                          15       0       0        0
TOTAL                                  375       0       0        2
owner_gb_1: 4 hashes match after 48789 frames
owner_gb_1.run2: 6 hashes match after 80740 frames
```
`gb_local` 2 passed (hashes match). Same two deliberate skips as G0. 375 = 366 + 9.

## Headless smoke: `SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy gb-sdl owner_gb_1.gb --frames 600`
(copy of the ROM and save in a scratch folder; old binary built from HEAD in a worktree)
```
before: audio: 599 frames paced, queue fill min/avg/max 1891/2145/2400 stereo frames (target 2400), 0 underruns, 0 overflows
after:  audio: 599 frames paced, queue fill min/avg/max 1891/2145/2400 stereo frames (target 2400), 0 underruns, 0 overflows
```
Also: `gb-sdl owner_gba_2.gba --frames 5` -> `error: cannot load ...: Game Boy Advance games are not supported yet`;
`--record` on a Game Boy ROM still works (30 frames recorded).

## Package and docs
`scripts/package_deck.sh`: LICENSE, README.txt, config.ini, games/, gb-sdl, run.sh (same list). `check_docs.sh`: 36 files OK.

## Not verified by me
- Windowed resize (`set_picture_size` with a changed size) cannot happen until G8 (only 160x144 exists); untested by
  construction. Test in G8 on desktop.
- Owner desktop check (list -> play -> save -> list): pending, to be recorded here as owner-reported.

## Owner desktop check (WSLg, owner-reported 2026-11-27)
Package from `scripts/package_deck.sh`, owner GB ROM 1 copied into `release/gb-sdl-deck/games/`, launched from the list.
- Game list: opened the game with Enter. X / Z do nothing in the list; that is unchanged since the Game Boy release
  (`menu.rs` only takes Enter/Space, Esc, arrows; pad A/Start, B/Back). Not a regression; possible future tweak.
- In-game controls work. Save, quit, relaunch, Continue works.
- Audio: owner first reported distortion, hiccups and overlapping music in the professor intro. Investigated: gb-core is
  untouched (audio determinism test passes) and an A/B in WSL with real WSLg audio (old `b998c7c` vs new, 2 x 30 s
  each, muted) gave identical pacing (old 1381/2131/2400, new 1389/2130/2400 min/avg/max, 0 underruns, 0 overflows
  in all four runs). Most likely a second instance still running. **Owner withdrew the issue ("probably my bad,
  strike that").** Not counted as a G1 failure.
