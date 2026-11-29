# Game Boy / Game Boy Color / Game Boy Advance emulator (Rust)

A Game Boy (DMG), Game Boy Color (CGB) and Game Boy Advance (GBA) emulator written in Rust, built
as a learning project: readable code, hardware behaviour explained in comments, and every claim
backed by a test. It plays owner GB ROMs 1 and 2 and owner GBC ROM 1 (Game Boy / Color) and owner GBA ROM 1 and
Owner GBA ROM 2 (Game Boy Advance) with battery saves, the cartridge real-time clock, save states and sound,
runs on a **Steam Deck** (gamepad and sound) through one frontend, and passes the community test
ROMs it was built against (Blargg, Mooneye, acid2; jsmolka `gba-tests`, FuzzARM). The exact
scoreboard, including what still fails and why, is in [docs/ACCURACY.md](docs/ACCURACY.md).

> **Status: finished.** Game Boy and Game Boy Color were released first (git tag
> `game_boy_emulator_released`); Game Boy Advance support was added in phases G0-G13 (plan in
> [docs/phases/](docs/phases/), rules in [CLAUDE.md](CLAUDE.md), status in [PROGRESS.md](PROGRESS.md)).

| Game list | dmg-acid2 | cgb-acid2 |
|---|---|---|
| ![The game list: pick a game with the D-pad](docs/images/game-list.png) | ![dmg-acid2 test ROM output](docs/images/dmg-acid2.png) | ![cgb-acid2 test ROM output](docs/images/cgb-acid2.png) |

*The list uses made-up game names. The other two are our own output for Matt Currie's
[dmg-acid2](https://github.com/mattcurrie/dmg-acid2) and
[cgb-acid2](https://github.com/mattcurrie/cgb-acid2) test ROMs, which draw this face only when
the PPU is right. No commercial game is shown anywhere in this repository.*

## AI disclaimer

I have no Rust experience, and emulation was a new topic for me. This repository is an
experiment: could I ship a working product on an unfamiliar subject, in a language I know nothing
about, purely by carefully directing and orchestrating AI coding agents while holding them to my
own engineering principles?

The code was written by AI agents. My part was the engineering around them: splitting the work into
phases with explicit gates ([docs/phases/](docs/phases/)), writing the rules the agents follow
([CLAUDE.md](CLAUDE.md)), insisting that tests decide what is correct rather than anyone's memory
of the hardware, reviewing the evidence logs ([docs/log/](docs/log/)), and testing the result on
real hardware myself. Treat the code accordingly: it is well tested, but it has not been reviewed
by an experienced Rust programmer.

## Features

Game Boy and Game Boy Color (`gb-core`):
- **CPU, timing**: the full SM83 instruction set, with the whole system advancing one M-cycle on
  every bus access (instruction timing is not a table, it falls out of the accesses).
- **Hardware**: timer and divider, OAM DMA, CGB VRAM DMA (general and HBlank), serial port,
  interrupts, double-speed mode, joypad.
- **Graphics**: DMG and CGB PPU (scanline renderer), with selectable DMG colour schemes.
- **Sound**: four channels, stereo mixing at the output device's rate (DMG sound model).
- **Cartridges**: ROM only, MBC1 (including multicarts), MBC3 with the real-time clock, MBC5.

Game Boy Advance (`gba-core`):
- **CPU, timing**: the ARM7TDMI (ARM and Thumb) on a cycle-accounted bus: every access costs its
  region's wait states and advances timers, display, DMA and sound; an event horizon keeps that
  fast. The Game Pak prefetch buffer is modelled.
- **Hardware**: the real memory map with open bus, I/O registers, interrupts, four timers, four
  DMA channels, keypad, HALT.
- **BIOS**: high-level emulation (the system calls are written in Rust), so no BIOS file is
  needed; your own BIOS dump can be used instead (`bios =` in the config, `--bios` headless).
- **Graphics**: all six video modes (text, rotation/scaling, bitmap), regular and affine sprites,
  windows, blending and mosaic (scanline renderer).
- **Sound**: the four Game Boy-style channels plus the two DMA-fed sample channels (FIFO A and B).
- **Cartridges**: SRAM, Flash 64/128 KiB and EEPROM saves (detected from the ROM's ID string), and
  the cartridge real-time clock (owner GBA ROM 2 and its sister releases).

Both:
- **Saves**: battery saves written atomically; nine save-state slots per game, versioned and
  checksummed; a damaged or foreign state is refused without touching the running game.
- **Frontend (`gb-sdl`)**: one game list for `.gb`, `.gbc` and `.gba`, gamepad and keyboard input
  with a config file, pause, reset, slow motion, screenshots, quick save and load. A GBA game's
  clock setting is kept in `saves/<game>.rtc` and keeps running while the emulator is closed.
- **Deterministic**: the same ROM and the same button presses always give the same pictures and
  audio, so a recorded playthrough replays identically (`gb-sdl --record`, `gb-cli`/`gba-cli --input`).
- **Safe by construction**: the cores have no dependencies, no `unsafe`, no threads and no I/O.
  Corrupt ROMs, saves and state files return errors, and random instructions cannot crash the
  GBA CPU (see [crates/gb-core/tests/robustness.rs](crates/gb-core/tests/robustness.rs) and
  [crates/gba-core/tests/robustness.rs](crates/gba-core/tests/robustness.rs)).

Not supported, on purpose: link cable (both consoles), netplay, rewind, fast-forward, shaders, a
debugger GUI, Game Boy cartridge types beyond MBC1/3/5 (MBC2, MBC6, MBC7, HuC), GBA cartridge
extras other than the clock (solar sensor, tilt, gyro, rumble), and cycle-exact mid-scanline
display effects. See [docs/ACCURACY.md](docs/ACCURACY.md) for the details.

## Quick start

Requirements: Rust stable ([rustup](https://rustup.rs/)) and the SDL2 development files for the
desktop frontend (`sudo apt install libsdl2-dev` on Debian/Ubuntu). The cores and the headless
runners need nothing else. On Windows, build and run inside WSL.

```sh
cargo build --release -p gb-sdl

# Put your own dumped ROMs (.gb / .gbc / .gba) in games/ next to the program, then:
mkdir -p games && cp ~/my-roms/*.gb* games/
cargo run --release -p gb-sdl -- .          # opens the game list for this folder

# Or play one game directly (its save goes beside the ROM):
cargo run --release -p gb-sdl -- path/to/game.gba
```

With no argument, `gb-sdl` lists the games under the `games/` folder of the folder the program
lives in. Saves, save states and screenshots go to `saves/` and `screenshots/` there, created only
when first needed. Game Boy Advance games need no BIOS file. See [docs/STEAMDECK.md](docs/STEAMDECK.md)
for running it on a Steam Deck, and `scripts/package_deck.sh` to build a ready-to-copy package.

### Controls

| | Keyboard | Gamepad |
|---|---|---|
| D-pad, A, B, Start, Select | arrows, X, Z, Enter, Backspace or Right Shift | D-pad or left stick, A, B, Menu, View |
| L, R (Game Boy Advance games only) | Q, W | shoulder buttons |
| Pause / reset | P / F10 | |
| Slow motion (hold) | S | |
| Quick save / quick load / next slot | F5 / F8 / F6 | |
| DMG colour scheme | F9 | |
| Screenshot | F12 | |
| Fullscreen | F11 | |
| Back to the game list / quit | Esc | hold Start+Select for 1.5 s |
| Mute a sound channel / volume | 1-4 / + - | 5, 6: the GBA's sample channels (FIFO A, B) |

Everything can be rebound in `config.ini`; the commented template is
[crates/gb-sdl/config.example.ini](crates/gb-sdl/config.example.ini).

## Build and test

```sh
cargo build --workspace
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
bash scripts/fetch_test_roms.sh        # pinned, checksum-verified test-ROM bundle into tests/roms/
bash scripts/fetch_doctor_logs.sh      # Gameboy Doctor reference traces
bash scripts/fetch_gba_test_roms.sh    # GBA test ROMs (jsmolka, FuzzARM, alyosha-tas), pinned
cargo test --workspace                 # ROM tests skip, with a message, if their ROM is absent
bash scripts/run_all_tests.sh          # same, and prints the scoreboard table (about 10 min)
```

On Windows with Smart App Control, test executables may be blocked: run the tests in WSL.

### Headless runner

```sh
cargo run -p gb-cli -- run game.gb                           # print the header
cargo run -p gb-cli -- run game.gb --frames 600 --screenshot out.png
cargo run -p gb-cli -- run game.gb --frames 600 --compare expected.png
cargo run -p gb-cli -- run --help                            # serial output, traces, WAV, input scripts, ...
```

The Game Boy Advance runner (`gba-cli`) works the same way (including `--input`
scripts recorded with `gb-sdl --record`) and adds debug dumps, written after the run:

```sh
cargo run -p gba-cli -- run game.gba                         # print the header and backup type
cargo run -p gba-cli -- run game.gba --frames 600 --screenshot out.png   # also --compare, --hash-at
cargo run -p gba-cli -- run test.gba --frames 120 --expect-reg r12=0     # test-ROM verdict register
cargo run -p gba-cli -- run game.gba --frames 600 --dump-layers dir/     # each BG layer, OBJ layer + composite
cargo run -p gba-cli -- run game.gba --frames 600 --dump-oam                # decoded sprite table
cargo run -p gba-cli -- run game.gba --frames 600 --dump-tiles t.png --palette 0 --bpp 4
cargo run -p gba-cli -- run game.gba --frames 600 --dump-bgmap 0=map.png --dump-palette pal.png
cargo run -p gba-cli -- run game.gba --frames 600 --dump-io --dump-mem 0x03000000:0x100
cargo run -p gba-cli -- run game.gba --frames 2400 --wav out.wav     # the run's sound, 48 kHz stereo
cargo run -p gba-cli -- run game.gba --frames 600 --rtc-base 1700000000 # cartridge clock start (Unix s)
cargo run -p gba-cli -- run --help                           # traces, save files, BIOS image, ...
```

## Repository layout

| Path | What is in it |
|---|---|
| `crates/gb-core` | The emulator. Standard library only, no I/O. |
| `crates/gb-cli` | Headless runner for tests, traces and screenshots. |
| `crates/gb-sdl` | Desktop and Steam Deck frontend for both consoles (the name stays `gb-sdl`). |
| `crates/gba-core`, `crates/gba-cli` | The Game Boy Advance core (standard library only, no I/O) and its headless runner. |
| `docs/ARCHITECTURE.md` | How it fits together; how to add a mapper, a GBA backup type or a test suite. |
| `docs/ACCURACY.md` | Test scoreboard and what fails. |
| `docs/STEAMDECK.md` | Setting it up on a Steam Deck. |
| `docs/REFERENCES.md` | Hardware documentation and test-ROM sources. |
| `CLAUDE.md` | Rules and lessons for the (agent) builder of the GBA work. |
| `PROGRESS.md` | Status of the GBA work (short); evidence is in `docs/log/`. |
| `docs/phases/` | The GBA build plan, one file per phase (`gba-00` ... `gba-13`). |
| `docs/archive/gb_markdowns/` | The finished Game Boy project's instructions, phase files and full log. |
| `scripts/` | Test-ROM download, scoreboard, Steam Deck package. |

## Legal note

This repository contains **no commercial game ROMs and no BIOS**. The Game Boy core starts in the
post-boot state directly; the Game Boy Advance core does the same and answers the BIOS system
calls itself (high-level emulation), so no Nintendo BIOS is needed. If you own a dump of your
console's BIOS you may point the config at it (`bios = path`); it is never bundled, downloaded or
committed. Place your own dumped ROMs in `games/` (or `roms/`), which are git-ignored, and never
commit or share them, nor BIOS dumps or save files. Writing an emulator is legal; commercial ROMs
and the BIOS are copyrighted. Third-party test ROMs are downloaded by script and keep their own
licences (FuzzARM, GPL-3.0, is downloaded for local testing only, never copied into this
repository).

The code is MIT licensed (see [LICENSE](LICENSE)).
