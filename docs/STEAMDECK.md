# Running gb-sdl on the Steam Deck

Status legend: **[confirmed]** = the owner did it and reported it worked. **[unconfirmed]** = not
checked by anyone yet. This file records the setup that worked for the owner (2026-11-15); it is
not a general guide to every Deck configuration.

## 1. Build the package in WSL and copy it  [confirmed: packaged layout on two Decks, one a fresh install, 2026-11-29]
Nothing is built on the Deck, so SteamOS needs no changes (no unlocking the root filesystem, no Rust).

1. In WSL Ubuntu (needs `libsdl2-dev`): `scripts/package_deck.sh`
   (set `CARGO_TARGET_DIR=~/gb-target` as usual). It builds the release binary and produces
   `release/gb-sdl-deck/` and `release/gb-sdl-deck.tar.gz` containing: `gb-sdl`, `run.sh`, `config.ini`
   (every setting commented out, showing the default), `README.txt`, `LICENSE` and an empty `games/`. It refuses to package
   anything that looks like a ROM, a save, a save state, a clock file or a BIOS dump (`scripts/package_deck.sh
   --self-test` proves that check on planted files), and prints the shared libraries the binary needs.
2. Copy the `.tar.gz` to the Deck and unpack it (`tar xzf gb-sdl-deck.tar.gz`). SteamOS already ships
   `libSDL2` at runtime. Copying only the `gb-sdl` binary (the way it was first done) still works too.

## 2. Folder layout on the Deck  [confirmed: games/ layout 2026-11-29; old single-ROM layout earlier]
```
/home/deck/Desktop/gb_emu/
    gb-sdl            the binary (chmod +x gb-sdl)
    run.sh            wrapper script, see section 4 (chmod +x run.sh)
    config.ini        optional settings (section 10); found automatically beside the binary
    games/            your own dumped ROMs (.gb / .gbc / .gba), sub-folders allowed
    saves/            created on first save: <game>.sav, <game>.state1..9 (GBA clock: <game>.rtc)
    screenshots/      created on first F12
```
`saves/` and `screenshots/` do not exist until something is written to them, and a normal session
creates no log file (see section 7). The older layout (binary, one ROM and its `.sav` side by side,
started as `./gb-sdl owner_gb_1.gb`) still works exactly as before; it is "direct mode" below.
Copy the ROMs into `games/`. (An early failure with `cannot read ROM: No such file` was only a ROM
that had not been copied yet.)

## 3. Try it in Desktop Mode first  [confirmed]
From Konsole, in that folder: `./gb-sdl` opens the game list (section 11), or `./gb-sdl games/owner_gb_1.gb`
plays one game directly (its save then goes beside the ROM instead of into `saves/`).

- Keyboard: arrows, Z = B, X = A, Enter = Start, Backspace/RShift = Select,
  F11 = fullscreen, Esc = quit. Full list in section 10.
- Gamepad: D-pad and left stick = D-pad, Menu = Start, View = Select. The Steam button is left to Steam.
- **A/B mapping is by label (default):** Deck **A** = Game Boy **A**, Deck **B** = Game Boy **B**.
  That is not the Nintendo *physical* layout: on a Game Boy, A is the right-hand button and B the
  left-hand one, whereas on the Deck A is the lower button and B the right-hand one. Pass `--swap-ab`
  to get the Nintendo physical layout (Deck B/east = GB A, Deck A/south = GB B).

## 4. Game Mode: use a wrapper script  [confirmed: the packaged run.sh, 2026-11-29]
Launching `gb-sdl` directly as the Steam target closed instantly in Game Mode. A wrapper script fixed it.
The packaged `run.sh`:
```bash
cd "$(dirname "$(readlink -f "$0")")" || exit 1
LOG="$(mktemp "${TMPDIR:-/tmp}/gb-sdl.XXXXXX")"
./gb-sdl "$@" > "$LOG" 2>&1
status=$?
if [ "$status" -ne 0 ]; then cp "$LOG" last_error.txt; else rm -f last_error.txt; fi
rm -f "$LOG"
exit "$status"
```
Why it helps: **the exact cause of the instant close is unconfirmed.** Suspects are the working
directory (Steam may not start the program in its own folder), a relative ROM path, or `--fullscreen`
under Game Mode. The script fixes the first by changing directory first. Messages go to a temporary
file, and only a failed run leaves `last_error.txt` in the folder. The working setup does **not** use
`--fullscreen`.

## 5. Steam settings (Desktop Mode, then switch to Game Mode)
1. Games, Add a Non-Steam Game to My Library, Browse, pick `run.sh` (choose "All Files" in the picker).  [confirmed]
2. Properties:  [confirmed]
   - **Target:** `run.sh` (full path `/home/deck/Desktop/gb_emu/run.sh`)
   - **Start In:** `/home/deck/Desktop/gb_emu/`
   - **Launch Options:** empty
3. Controller layout: choose **"Gamepad With Joystick Trackpad"** (Steam Input on, default settings).  [confirmed]
   **Avoid the "Team Fortress 2" layout** that the picker may offer: it maps to keyboard and mouse,
   not to a gamepad.
4. Launch from the library in Game Mode.  [confirmed: owner reports it "works perfectly"]

One shortcut is enough: it opens the game list and you choose the game there (section 11). To launch one
fixed game from its own shortcut instead, put the path in the shortcut's Launch Options, e.g. `games/Tetris.gb`.

## 6. Saves  [confirmed on the Deck: direct mode and the saves/ folder (2026-11-29)]
- **Game list (folder mode):** `saves/<game file name>.sav`, e.g. `saves/owner_gb_1.gb.sav`. A save that
  still sits beside the ROM (from the old layout, or copied there by hand) is moved into `saves/`
  the first time that game is started; an existing `saves/` file is never overwritten.
- **Direct mode (`./gb-sdl game.gb`):** `<rom>.sav` beside the ROM, as before.
- Saves are flushed on quit, window close, focus loss, when going back to the list, and every 30 s if
  changed. Quit from Game Mode with Steam button, Exit game (or Esc with a keyboard).
- Back up the `saves/` folder to keep your progress.

- Save, quit, relaunch, Continue works in WSL (WSLg window).  [confirmed]
- The same round trip on the Deck in Game Mode (direct mode): opens, saves, reopens fine.  [confirmed]

## 7. When something goes wrong
If the emulator fails to start or crashes, the launcher leaves `last_error.txt` in the program folder
with the messages (for example `cannot read ROM ...`). A normal session leaves no log. To see the
messages of a working session, run `./gb-sdl` from Konsole in Desktop Mode.

## 8. Still unconfirmed on the Deck
- Nothing important. Confirmed: D-pad, left stick (2026-11-16), View = Select (2026-11-16), Deck A = GB A, Deck B = GB B, Menu (three lines) = Start.
- `--fullscreen` itself in Game Mode (not needed: the game already opens full screen in Game Mode without it).
- Cause of the original instant close (section 4).

## 9. Sound (phase 6; owner-confirmed fine on the Deck 2026-11-16 with owner GBC ROM 1, 16 underruns in ~9.6 min, not audible)
- `gb-sdl` opens the default SDL audio device (48 kHz stereo) and paces the game by the audio clock. If the Deck has no usable audio device it prints a warning and falls back to timer pacing.
- Keys (Desktop Mode): `1`-`4` mute channels 1-4 (GBA games also `5`/`6`: sample channels FIFO A/B), `+`/`-` volume. `--no-audio` turns sound off. On exit it prints one line of queue statistics (underruns should be 0).
- Crackle or lag in Game Mode: none reported. If it appears, run `./gb-sdl 2>&1 | tee session.txt` from Konsole in Desktop Mode
  and send the "audio:" line printed at exit (section 7: a normal Game Mode session keeps no log).

## 10. Controls, config file, save states (phase 8)  [confirmed on the Deck 2026-11-29]
Everything here can be changed in `config.ini` (`key.NAME = ...` for the keyboard, `pad.NAME = ...` for
the gamepad; a line replaces that control's defaults). Command-line flags override the file. The file is
looked up beside the binary, then in `~/.config/gb-sdl/config.ini`; `--config FILE` names one explicitly.
A mistake in it stops the program with a message naming the line (in `last_error.txt`, section 7).

| Action | Keyboard | Gamepad (default) |
|---|---|---|
| D-pad / A / B / Start / Select | arrows / X / Z / Enter / Backspace or RShift | D-pad or left stick / Deck A / Deck B / Menu / View |
| Slow motion (hold) | S | none |
| Pause | P | none |
| Reset (battery save is kept) | F10 | none |
| Quick save / quick load / next slot (1-9) | F5 / F8 / F6 | none |
| Next DMG colour scheme | F9 | none |
| Screenshot (PNG beside the ROM) | F12 | none |
| Fullscreen / leave the game | F11 / Esc (list in folder mode, quit in direct mode) | Start+Select held 1.5 s = back to the list (folder mode) |

Deliberately nothing but the Game Boy buttons is on the pad by default: nothing destructive (load state,
reset) sits on a button you can hit by accident. `pad.save_state = x` and so on in `config.ini` add more.

### Reaching the rest without a keyboard: Steam Input back buttons  [confirmed 2026-11-29]
In Game Mode, open the shortcut's controller settings and bind the back grips to **keyboard keys**, e.g.
L4 = `F5` (quick save), R4 = `F8` (quick load), L5 = `P` (pause), R5 = `F6` (next slot). To quit, use
Steam button, Exit game, or bind a grip to `Esc`. The emulator only sees keys, so it does not care how
they got there. (SDL sees Steam's virtual gamepad, which has no back-grip buttons unless Steam Input maps
them.) The analogue triggers (L2/R2) are not used by the emulator.

### Save states: what to know
- State files are `<rom>.state1` ... `.state9` beside the ROM (about 270 KB each for the Game Boy, 0.7-0.85 MB
  for the GBA) and are tied to that exact ROM and console model (GBA: and BIOS setting): loading one into
  another game is refused with a message, not a crash.
- A state includes the cartridge RAM, so **loading a state across an in-game save puts the
  save file back to what it was then** at the next flush. State files are not a substitute for the game's
  own save; keep playing normally and treat quick save as a convenience.
- Reset, save state and load state are disabled while `--record` is active. (`--record` needs a ROM path, not the game list.)
- Messages ("saved state 1", "paused", ...) show in the window title for 3 seconds and on the terminal
  (section 7); there is no on-screen text, so in Game Mode you will mostly notice them by the effect.

## 11. The game list (folder mode)  [confirmed on the Deck 2026-11-29]
Started without a ROM (`./gb-sdl`, or the packaged `run.sh`), the program lists every `.gb` / `.gbc` / `.gba`
file under `games/` (up to 3 folder levels down; hidden files skipped), sorted by name, and you pick one.
Each row ends with the kind of game (`GB`, `GBC`, `GBA`).
`./gb-sdl <folder>` does the same for another folder that has a `games/` inside. The list is drawn
in the game window with a built-in font, so there is nothing to install.

| | Keyboard | Gamepad |
|---|---|---|
| Move | Up / Down (hold to scroll) | D-pad or left stick |
| Page | Left / Right, PgUp / PgDn | D-pad left/right, L1 / R1 |
| Play | Enter, Space | A or Start |
| Quit | Esc | B or View |

- A game that cannot be loaded (damaged file, unsupported cartridge) is reported in the bottom line of the
  list and the list stays open. Files added while you play appear when you come back to the list.
- **Back to the list from a game:** Esc on a keyboard, or hold **Start + Select for 1.5 seconds** on the
  gamepad (a message appears after half a second). The game's save is written first. Closing the window,
  or Steam button, Exit game, quits the whole program. In direct mode Esc quits, as before.
- Two games with the same file name in different sub-folders would share a save name; keep names unique.
- Not done: remembering the last game between launches (the cursor does stay on the same game while the
  program runs); doing so would need one more file.

## 12. Rewind and fast-forward were tried and removed (2026-11-17)
- **Rewind** (hold L2 / R to step back through recent play) was built and unit-tested, but on the Deck pressing
  L2 did nothing, so it was removed at the owner's request.
- **Fast-forward** (hold R2 / F) only muted the sound on the Deck without visibly speeding the game up, so it was
  removed too (same request). Slow motion (S) is unchanged.
- The cause of either failure was never found (by decision, not investigated). The analogue-trigger code
  (R2/L2 as buttons) was removed with them.
- An old `config.ini` that still contains `rewind`, `rewind_seconds`, `rewind_interval_frames`, `key.rewind`,
  `pad.rewind`, `fast_forward_speed`, `key.fast_forward` or `pad.fast_forward` still loads: those lines are
  ignored (a message is printed). Quick save / quick load (section 10) remain.

## 13. Game Boy Advance games  [owner-confirmed on the Deck 2026-11-28: owner GBA ROMs 1 and 2, saves, L1/R1, Start+Select]
The same binary, `run.sh`, folder layout and shortcut play `.gba` files: put them in `games/` next to the
Game Boy ones. Updating an existing Deck folder: copy the new `gb-sdl`, `run.sh` and the games over it (keep your
`config.ini` and `saves/`), run `chmod +x gb-sdl run.sh` once, and keep the same Steam shortcut. Differences from the Game Boy:
- **L1 / R1 are the GBA's L and R buttons** in a game (Q / W on a keyboard). In the game list they still
  page up and down.
- The picture is 240x160, so on the Deck's 1280x800 screen it is scaled 5x (1200x800) with thin bars left
  and right; the window starts at `scale` times 240x160 on a desktop.
- Sound works as for the Game Boy (phase G9): the game is paced by the audio device.
- **Save states work as for the Game Boy** (phase G11): F5 quick save, F6 next slot (1-9), F8 quick load,
  files `saves/<game>.gba.state1` ... `.state9`. A GBA state is about 0.7-0.85 MB (it holds both screen
  buffers and the battery chip). It is tied to that ROM and to the BIOS setting (built-in or your `bios =`
  file): changing either makes old states refuse to load, with a message. Loading a state also restores the
  battery chip, so the section 10 warning applies: **loading a state made before an in-game save reverts the
  `.sav` at the next flush.** The cartridge clock is restored to the moment of the save when the state is
  from the same session; with a state from an earlier session the clock stays near the real date (off by at
  most the length of the session the state came from), instead of jumping back to the day it was made.
- Battery saves: `saves/<game>.gba.sav` holds the raw chip (32 KiB SRAM, 64 / 128 KiB Flash, 512 B / 8 KiB
  EEPROM). A save of the wrong size is moved to `.sav.bad` and never loaded or overwritten.
- No BIOS file is needed (a built-in replacement is used). If you have your own BIOS dump you can point
  `bios = path` in `config.ini` at it; a wrong path or size stops the program with a message.
- Emulator warnings (for example a BIOS call that is not implemented) show in the window title and are
  listed again at exit. A Game Mode session keeps no log (section 7), so when a game misbehaves run
  `./gb-sdl 2>&1 | tee session.txt` from Konsole in Desktop Mode and send `session.txt`.
- Owner GBA ROM 2 and its sister releases have a clock on the cartridge, emulated since phase G10: it follows the
  Deck's clock, and the difference to what the game set it to is kept in `saves/<game>.gba.rtc`.
- If a GBA game does not start at all, the reason is in `last_error.txt` in the program folder (section 7),
  for example a damaged ROM file or an unreadable `bios =` file.

## 14. Checking a new package on the Deck (phase G13)  [confirmed 2026-11-29: all items, on the owner's Deck and on a fresh installation on a second Deck]
After unpacking the newest `release/gb-sdl-deck.tar.gz` over the old folder (keep `config.ini` and `saves/`),
in Game Mode:
1. The list shows the `.gb`, `.gbc` and `.gba` games.
2. A Game Boy game still plays exactly as before.
3. A GBA game plays with the right controls, including L1 / R1 as L / R.
4. Sound plays without crackle.
5. An in-game save survives quitting and relaunching.
6. Quick save, next slot and quick load (bound to back grips through Steam Input, section 10) work.
7. Steam button, Exit game, and Start+Select back to the list both work.
8. Performance: open the Quick Access menu (`...` button), Performance, and set the overlay level to show
   CPU use and frame rate. A GBA game should hold about 60 fps; on a desktop PC `gb-sdl` used about 36 % of
   one core for owner GBA ROM 1 (phase G12), so the Deck should have headroom. Note the CPU percentage and any
   stutter you see.
