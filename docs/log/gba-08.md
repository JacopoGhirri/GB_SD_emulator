# Phase G8 log: first playable (GBA in the frontend, real games)

## Owner inputs (2026-11-28)
The owner's answer to "which GBA games": the GBA ROMs already in `roms/` ("fetch the games from roms/"). Both are
gitignored (`roms/` and `*.gba`). Header facts as printed by `gba-cli run <rom>`:

| File | Title | Code | Version | Size | Backup (ID string in the ROM) | Cartridge RTC |
|---|---|---|---|---|---|---|
| `roms/owner_gba_1.gba` | OWNER GBA 1 | ABDE (maker 01) | 1 | 16 MiB | Flash 128 KiB (`FLASH1M_V103`) | no |
| `roms/owner_gba_2.gba` | OWNER GBA 2 | ABCE (maker 01) | 2 | 16 MiB | Flash 128 KiB (`FLASH1M_V103`) | **yes** (phase G10) |

Owner GBA ROM 2's RTC is not announced in the ROM header; it is the documented hardware of owner GBA ROM 2 and its sister releases. Without it owner GBA ROM 2 says
"The internal battery has run dry" on Continue and is otherwise playable, so **phase G10 is needed** (it is no
longer "skipped by decision"). Deck test for this phase: still to be confirmed by the owner.

## Triage: what the games needed beyond the test ROMs
**Nothing so far.** Both games booted, ran their intros, reached interactive play, saved in game, and continued from
that save after a fresh boot on the first attempt, headless, with the built-in BIOS. No core change was made in this
phase; the G0-G7 test ROMs had been thorough. `take_warnings()` printed **nothing** for either game over the whole
replay (owner GBA ROM 1 7600 frames, owner GBA ROM 2 11600 frames, and the 600-frame frontend smoke run). In particular no sound-driver
SWI (1Ah-1Eh, 20h-24h, 28h-2Ah) was called: both games run their own sound engine from the ROM.

Scripted runs (`gba-cli run <rom> --frames N --input script --screenshot-at ...`; screenshots reviewed by the agent):

| Game | Frame | Screen |
|---|---|---|
| Owner GBA ROM 1 | 400 | publisher logo with sparkles |
| Owner GBA ROM 1 | 1000 | title screen (mascot, "PRESS START") |
| Owner GBA ROM 1 | 1250 | controls help pages |
| Owner GBA ROM 1 | 2200 | the professor's introduction |
| Owner GBA ROM 1 | 4000 | player name entry keyboard |
| Owner GBA ROM 1 | 5200 | rival naming ("...Er, was it AAAAAAA?") |
| Owner GBA ROM 1 | 6600 | the player's bedroom, first interactive scene |
| Owner GBA ROM 1 | 6800 | start menu (BAG / name / SAVE / OPTION / EXIT) |
| Owner GBA ROM 1 | 7250 | "SAVING... DON'T TURN OFF THE POWER." |
| Owner GBA ROM 1 | 7600 | "AAAA saved the game." |
| Owner GBA ROM 1 (reload) | 1600 | fresh boot with that `.sav`, Continue: back in the bedroom, "AAAA played with the NES." |
| Owner GBA ROM 2 | 700 | forest intro |
| Owner GBA ROM 2 | 1250 | title screen (mascot, "PRESS START") |
| Owner GBA ROM 2 | 2500 | the professor |
| Owner GBA ROM 2 | 7000-9000 | moving truck, "The box is printed with a game logo." |
| Owner GBA ROM 2 | 10900 | start menu |
| Owner GBA ROM 2 | 11050 | "SAVING... DON'T T..." |
| Owner GBA ROM 2 (reload) | 1400 | fresh boot with that `.sav`, Continue: "The internal battery has run dry..." (no RTC, expected) |
| Owner GBA ROM 2 (reload) | 2400 | back in the truck |

Speed (release build, WSL): owner GBA ROM 1 1200 frames in 4.35 s (about 276 frames/s, 4.6x real time); in the test
profile the replays ran at 248 frames/s (owner GBA ROM 1) and 407 frames/s (owner GBA ROM 2). Performance is phase G12's subject.

## What was built
- `gba-core/src/input_script.rs`: the Game Boy script format plus `L` and `R` (masks are `Keys` bits); a Game Boy
  script parses unchanged. `gba-cli run --input FILE` replays one (needs `--frames`); keys for frame n are set
  before frame n runs, the same as `run_frame` callers do, so `--hash-at` values equal `gba_local.rs` hashes.
- `gb-sdl`: `GbaConsole` adapter (240x160, `Pad` to `Keys` by name, no audio = timer pacing, battery saves through
  `take_save_dirty`, save states refuse with "not available yet"), `.gba` routed to it, the game list shows `.gba`
  with a `GB` / `GBC` / `GBA` tag per row, `bios = path` config key (relative to the config file; unreadable or not
  16384 bytes = error before the window opens; absent = built-in BIOS), core warnings printed and shown in the
  title for 3 s, listed again at exit, `--record` works for GBA (writes `L`/`R`).
- Saves: the console decides the acceptable sizes (`check_save_size`). Game Boy: unchanged (+-48 bytes for the RTC
  footer). GBA: exact chip size; an EEPROM of not-yet-known size accepts 512 or 8192 bytes. A wrong-size save, or
  one the core refuses, is moved to `.sav.bad`. **Bug avoided:** the old rule "saving is enabled if `save_data()` is
  `Some`" would have switched saving off for every EEPROM game (its size is unknown until the first access);
  `has_battery()` now asks the cartridge's backup type. A failed write is retried at the next flush even if the
  core reports no new change.
- `gba-core/tests/gba_local.rs`: local replays (copy of `gb_local.rs`), one thread per replay; GBA entries are
  skipped silently by the Game Boy test and vice versa.

## Evidence
Frontend smoke run (`SDL_VIDEODRIVER=dummy`, copies of the ROM and save in a scratch folder):
```
$ gb-sdl owner_gba_1.gba --frames 600 --no-audio        # with the owner GBA ROM 1 save made above beside it
config: none found, using defaults
loaded OWNER GBA 1
real    0m10.152s                              # 600 frames timer-paced = 59.1 frames/s
$ cmp owner_gba_1.gba.sav <saved copy> && echo save-unchanged
save-unchanged
$ gb-sdl bad.gba --frames 60 --no-audio        # bad.gba.sav is 1000 bytes
warning: bad.gba.sav has 1000 bytes, expected 131072. Not loading it; moved to bad.gba.sav.bad.
```

Replays (`cargo test -p gba-core --test gba_local -- --nocapture`), run twice with identical results (determinism):
```
owner_gba_2: 8 hashes match after 11600 frames (34.1 s)
owner_gba_1: 8 hashes match after 7600 frames (36.2 s)
test result: ok. 2 passed; 0 failed; ... finished in 36.45s
```
Must-fail control: changing the owner GBA ROM 1 hash at frame 6600 by one bit:
```
assertion `left == right` failed: owner_gba_1: frame 6600 no longer matches the approved hash
test result: FAILED. 1 passed; 1 failed; ...
```
The Game Boy replays still pass and no longer print a SKIP line for the GBA entries:
```
owner_gb_1: 4 hashes match after 48789 frames
owner_gb_1.run2: 6 hashes match after 80740 frames
```
The two replays (`tests/expected/local/owner_gba_{1,2}.{input,hashes}`) are **agent-scripted**, not owner
recordings: they cover boot, new game, names, the first scene, the start menu and an in-game save. Their
screenshots were reviewed by the agent; **owner approval is pending** (phase gate).

Deck package (`scripts/package_deck.sh`): same file list as before (`gb-sdl`, `run.sh`, `README.txt`,
`config.ini`, `games/`, `LICENSE`), 360 KiB archive, no ROM/save/BIOS.

Per-game-hack grep (`grep -rniE "<owner game names>|<game codes>|title ==|game_code ==" crates/`): a library unit-test
file name (`owner_gba_1.GBA`), the SWI comment naming the games that were checked, the `gba_local.rs` doc example, the
header field's doc example (`"ABCE"`, from G6). No behaviour depends on a game.

`STAND-IN(phase 8)`: the only one (unimplemented sound-driver/MultiBoot/HardReset/CustomHalt SWIs) is now a
documented decision: logged and ignored (warn once), because no owner game calls them.

Scoreboard (`scripts/run_all_tests.sh`, WSL, 2026-11-28): **638 passed, 0 failed, 0 ignored, 2 deliberate skips**,
cargo exit 0, 10 min 24 s (G7: 623 and about 9 min). Changed rows: `unit: gb_sdl` 84 -> 92, `unit: gba_core`
186 -> 191, new `gba_local` 2; every Game Boy core row identical. The full run is now slightly above the ~10 minute
target (CLAUDE.md section 12); the GBA replays add about 36 s. G12's performance work is the place to win it back.
`scripts/check_docs.sh`: all relative links resolve (44 files). fmt and clippy `-D warnings` clean.

## Unverified / decisions
- Recording semantics of `gb-sdl --record` for GBA are the Game Boy ones (buttons before the frame); unit-tested via
  the formatter, not yet by an owner recording.
- Owner GBA ROM 2's RTC absence is expected behaviour until G10, not a bug.
- Instant Flash erase/program (G5 decision 1) did not trouble either game's save.

## Owner gate (open)
- [ ] Owner plays owner GBA ROM 1 (and owner GBA ROM 2) in `gb-sdl` on the desktop and on the Deck: boot, play, save in game, quit,
      relaunch, continue; paste `gb_log.txt` here (owner-reported).
- [ ] Owner approves the replay screenshots (or records own replays with `gb-sdl --record`).
