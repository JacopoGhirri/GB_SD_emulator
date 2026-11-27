# Phase G1 — Frontend: make `gb-sdl` console-agnostic (Game Boy only)

## Goal
Prepare the frontend to host a second console **without changing anything a Game Boy player can observe**.
The abstraction is built and proven on the console that already works, so any later breakage is a GBA bug, not a
refactor bug. This is the same idea as the Game Boy project's split of `main.rs` into modules: a pure refactor
with a strict "scoreboard identical" gate.

## Prerequisites
Phase G0 gate met. Read `crates/gb-sdl/src/` (3,835 lines; `game.rs`, `frontend.rs`, `audio.rs`, `save.rs`,
`files.rs`, `video.rs`, `menu.rs`, `config.rs`, `input.rs`, `palette.rs`, `library.rs`) and `docs/ARCHITECTURE.md`
section 4 before designing.

## Where the frontend is coupled to `GameBoy` today (found by grep, 2026-11-22)
Window and texture size use `SCREEN_WIDTH/HEIGHT` from `gb_core` (`main.rs`, `frontend.rs`, `video.rs`, `menu.rs`,
`game.rs` for the screenshot); `game.rs` builds `GameBoy::new(cart, model)`, calls `run_frame`, `framebuffer`,
`set_buttons`, `cgb_mode`, and rebuilds the machine on reset; `audio.rs` calls `drain_audio`; `save.rs` calls the
save-RAM functions; `files.rs` calls `save_state` / `load_state`; `config.rs` and `input.rs` produce
`gb_core::Buttons`; `palette.rs` recolours the four DMG greys; `library.rs` lists `.gb` / `.gbc`.

## Tasks
1. **`console.rs`** in `gb-sdl`: a `Console` trait implemented by an adapter around `GameBoy` (and, in phase G8, one
   around `Gba`). Suggested shape, adjust as the code demands, but keep it small:
   ```rust
   pub trait Console {
       fn size(&self) -> (usize, usize);                 // (160,144) now, (240,160) for GBA
       fn run_frame(&mut self);
       fn framebuffer(&self) -> &[u32];                  // size().0 * size().1, 0x00RRGGBB
       fn set_pad(&mut self, pad: Pad);
       fn produces_audio(&self) -> bool;                 // false -> timer pacing (GBA until phase G9)
       fn set_sample_rate(&mut self, hz: u32);
       fn drain_audio(&mut self, out: &mut Vec<f32>);
       fn save_data(&self) -> Option<Vec<u8>>;           // battery backup bytes, None if the cart has none
       fn load_save_data(&mut self, data: &[u8]) -> Result<(), String>;
       fn take_save_dirty(&mut self) -> bool;            // Game Boy: bytes differ from the last flush
       fn save_state(&self) -> Vec<u8>;
       fn load_state(&mut self, bytes: &[u8]) -> Result<(), String>;
       fn dmg_palette_applies(&self) -> bool;            // today: !gb.cgb_mode()
       fn title(&self) -> String;
   }
   pub fn open_console(path: &Path, rom: Vec<u8>) -> Result<Box<dyn Console>, String>; // picks the core by extension
   ```
   `Pad` is a frontend struct with all ten buttons (A, B, Select, Start, D-pad, L, R); the Game Boy adapter maps
   it onto `gb_core::Buttons` and ignores L and R. Dynamic dispatch once per frame is fine.
2. **Input and config**: add `L` and `R` to the action/button tables. Defaults: keyboard `Q` / `W`, pad
   `leftshoulder` / `rightshoulder`; rebindable as `key.l`, `key.r`, `pad.l`, `pad.r`. Update the shipped
   `config.example.ini` **and** the unit test that uncomments every setting and asserts it equals the built-in
   defaults, so the template cannot drift. The game list keeps L1/R1 for paging (the list and a game are never
   active together; note it in a comment).
3. **Dynamic picture size**: replace the compile-time `SCREEN_*` use in `frontend.rs`, `video.rs`, `game.rs` and
   screenshots with the console's `size()`. The texture is re-created when the size changes. The game list stays
   a 160x144 picture. Integer scaling with letterbox is unchanged. Windowed desktop mode resizes to
   `scale * native size` when a game starts and back when the list returns; fullscreen and Game Mode never resize.
4. **Library**: `scan` takes the list of extensions; G1 passes `["gb","gbc"]` so behaviour is identical.
5. **Reset, saves, states** go through the trait. Reset still rebuilds the console from the ROM bytes and re-reads
   the `.sav` (flush first). Recording (`--record`) stays a Game Boy script format; refuse it for consoles that do
   not support it, with a clear message (GBA gets its own in G8).
6. **Do not rename anything user-visible**: binary `gb-sdl`, `run.sh`, package layout, config file name and keys.
7. **Tests**: keep every existing test passing unmodified (changing a test to make it pass is a gate failure unless
   it asserted a now-moved internal name; log each such change). Add: `Pad` mapping tests (all ten buttons round-trip
   through the Game Boy adapter, L/R ignored), `open_console` extension dispatch (`.gba` -> clear "not supported
   yet" error until G8), size-change texture test where testable, config template test updated.
8. **Docs**: `docs/ARCHITECTURE.md` section 4 gets the `console.rs` row; README controls table gets L / R rows
   marked "GBA games"; `docs/log/gba-01.md`; `PROGRESS.md`.

## Known pitfalls
- A texture size change while paused or in a menu must not leave a stale frame or a one-frame flash.
- `--frames N` mode and the dummy video driver must keep working (they are how headless checks run).
- Do not touch emulation code in `gb-core`. If you think you must, stop and write it up.
- A Game Boy game reached through the new path must pace identically (audio-driven when audio exists).

## Gate (definition of done)
- [x] `scripts/run_all_tests.sh`: **identical totals to G0's recorded baseline** apart from the new `gb-sdl` unit
      tests (list them), 0 failed, same single skip. `gb_local` hashes still match (run where the ROMs are).
- [x] Headless smoke: `SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy gb-sdl <gb rom> --frames 600` runs with 0
      underruns, same as before (log both runs).
- [x] `scripts/package_deck.sh` still produces a package with the same file list; `check_docs.sh` passes.
- [x] Owner (desktop is enough, 5 minutes): launch a Game Boy game from the list, play, save, return to the list.
      **Owner-reported**, logged as such. (The Deck check happens with the GBA package in G8.)
- [x] Docs updated, checklist ticked, local tag `gba-phase-1-done`.

Gate met 2026-11-27; evidence in `docs/log/gba-01.md` (owner check is owner-reported).

## Out of scope
Anything GBA-specific beyond the trait and `Pad`. Audio pacing changes. New features.
