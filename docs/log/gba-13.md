# Phase G13 log: polish, robustness, packaging, documentation

## Session 1 (2026-11-28), stopped early at the owner's request

### Baseline (session start)
`git status` clean at `27b01df`; fmt and clippy clean; `scripts/run_all_tests.sh` in WSL:
`TOTAL 748 passed, 0 failed, 0 ignored, 2 SKIPPED` (same as G12).

### Robustness suite: `crates/gba-core/tests/robustness.rs` (9 tests, ~10 s)
Too-short files (0..0xC0), absurd/odd sizes (32 MiB + 1 refused, 32 MiB and odd lengths played), 400 noise ROMs,
600 damaged ROMs (random I/O and memory stores, header lies, fake backup IDs, truncation/padding), every backup ID
with save files at every boundary length, RTC base/offset extremes with GPIO traffic, 300 noise / prefix / flipped
state files, 250 ARM and 250 Thumb random-instruction programs run from IWRAM in random CPU modes (all 32 mode
values). A step longer than 2 s fails; one longer than 100 ms is printed. `GBA_ROBUSTNESS_SCALE=N` multiplies the
random-program counts for a deeper sweep by hand.

Bugs found and fixed (regression unit tests in `bios/swi.rs`):
1. **Overflow panic** in HLE `BgAffineSet`/`ObjAffineSet`: `src + 16` / `dst + 12` near 0xFFFFFFFF (`attempt to add
   with overflow`, ARM fuzz). Fixed with wrapping address arithmetic, as the bus wraps.
   Test: `affine_sets_wrap_at_the_top_of_the_address_space`.
2. **Hang**: an affine SWI with a garbage 32-bit count ran **373 s inside one `step()`** (ARM fuzz #6, step 29,
   PC 0x188). Real hardware would also stall for hours (IRQs masked), but our HLE froze the frontend instead of
   the emulated game. Fixed: counts are capped at 0x10000 items with a one-time warning (real games use a few
   hundred at most). Test: `affine_sets_with_a_garbage_count_are_capped_and_warned`.

Result at scale 1: `test result: ok. 9 passed; 0 failed; ... finished in 9.53s`.
**Open at the end of session 1** (closed in session 2, bug 3 below): a 20x sweep (`GBA_ROBUSTNESS_SCALE=20`) ran for
over 40 CPU-minutes in one test without failing; it was stopped. The slow-step report (100 ms) was added to find it.

### Audit
- `unsafe`: none in `crates/`. `gba-core`: no `std::fs/thread/time/env/net` (a `std::time` use in a unit test
  was removed again).
- Non-test `unwrap`/`expect` in `gba-core`, `gba-cli`, `gb-sdl`: two, both in `gb-sdl` and on constants:
  `font.rs` (`?` glyph exists in the built-in table), `layout.rs` (an infinite `1..` iterator always finds a free
  screenshot number).

### Dead code
- `gba-core` modules `bus`, `cpu`, `dma`, `interrupts`, `io`, `keypad`, `ppu`, `timer` made private (`cartridge`,
  `input_script`, `state` stay public: tests and tools use their items). `rgb` re-exported at the crate root; the
  `gba-cli` test that used `io::IO_REGISTERS` now uses `Gba::debug_io()`.
- Compiler-reported, deleted: `Region::bus_bits` (only its own test used it), `Ppu::line` (a lib test now reads
  VCOUNT). Moved into the bus test module: `REG_DISPSTAT`, `REG_VCOUNT`.
- Kept: `Irq::Serial`, `Irq::GamePak` (never raised, but document the IE/IF layout; `#[allow(dead_code)]` with the
  reason); both `#[allow(clippy::too_many_arguments)]` (removing them fails clippy).
- Dependencies: `gba-cli` uses `clap` and `png`; `gba-core` has none. Every script in `scripts/` is referenced.
  Config keys: `bios`, `key.l/r`, `pad.l/r` are in the template; the template-equals-defaults test exists.
- **Duplication `gb-cli` vs `gba-cli`:** `image.rs` (145 lines, 7 differ), `wav.rs` (59, identical),
  `write_atomic` (~12, also in `gb-sdl`): about 200 lines, above the ~150 threshold. **Proposal for the owner**
  (not done): a small shared crate (e.g. `emu-tools`) for PNG I/O, PNG compare, WAV writing and atomic writes.

### Test time
`doctor_trace` reads 1.8 GB of Gameboy Doctor logs; from `/mnt/c` that varied 85-158 s. `doctor_trace.rs` accepts
`GB_DOCTOR_LOGS` (test code only), and `run_all_tests.sh` copies the logs to `~/.cache/gb-sd-emulator/` (refreshed
with `cp -u`) when the checkout is under `/mnt/`. The scoreboard gained a `seconds` column per suite and a wall-time
line. **Not yet measured** with a full run.

### Packaging
`scripts/package_deck.sh --self-test` (new): a clean package is accepted; planted `games/game.gba`,
`games/Game.GBC`, `saves/game.sav`, `saves/game.state1`, `gba_bios.bin`, `BIOS.ROM`, `saves/game.rtc` are each
refused ("self-test passed"). The pattern list gained `*.rtc` and `*bios*`. Package README: stale "GBA has no sound
and no save states" line fixed, `.rtc` and mute keys 5/6 added. **The package itself was not built yet.**

### Stale statements fixed
README (status, features for both consoles, `.gba` quick start, fetch script, legal note with the BIOS policy,
"work in progress" labels); ARCHITECTURE (big picture for both cores, new section 10 on the GBA core, "GBA adapter
arrives in G8", link cable for both consoles); `gba-core` comments that said "phase G12 decides" (bus tick order,
DMA start delay, IRQ latency, VRAM stalls, timer start delay) now state what G12 concluded; crate doc of `lib.rs`;
`gb-sdl/src/layout.rs` (`.gba`, `.rtc`); STEAMDECK (package contents, refusal list, `.rtc`, `last_error.txt` for GBA,
new section 14 = the owner's Deck checklist incl. the deferred performance check, unconfirmed).

## Session 2 (2026-11-29)

Owner decisions at the start: the shared crate is **not** built (keep the ~200 duplicated lines between `gb-cli` and
`gba-cli`, as CLAUDE.md section 2 says); finish everything except the gate commit and tag, which wait for the
owner's Deck report and their look at the first remote CI run.

### Full scoreboard with session 1's changes
`scripts/run_all_tests.sh` in WSL, tree at `03bc882`:
```
robustness                               9       0       0        0     19.7
TOTAL                                  759       0       0        2
wall time: 10 min 32 s (build included)
full log: target/run_all_tests.log (cargo exit 0)
```
759 = 748 + 9 robustness + 2 `swi` unit tests, as expected. Game Boy rows unchanged. `doctor_trace` took **18.2 s**
(85-158 s before the `~/.cache` copy), so the wall time went from 12 min 09 s to 10 min 32 s.

### Deep robustness sweep, bug 3
`GBA_ROBUSTNESS_SCALE=3 cargo test -p gba-core --test robustness -- --nocapture`: `9 passed; 0 failed ... finished in
20.26s`, but it printed 34 `slow step:` lines; the worst was 1.23 s for **one instruction**. To find them, `run()` was
changed temporarily (not committed) to print the trace line and the warnings of each slow step at a 20 ms threshold,
single-threaded. Every slow step was an ARM `swi` numbered 11h-18h, for example `9F139F12` (SWI 13h HuffUnComp,
0.88 s), `9F119F10` (LZ77UnCompWram), `AF15AA85` (RLUnCompVram), `8F18CD07` (Diff16bitUnFilter).

3. **Near-hang**: the decompression SWIs take their output size from a 24-bit header field, so a garbage header asks
   for up to 16 MiB of writes inside one `step()` (up to ~1 s of host time, frozen frontend). Fixed in
   `bios/decompress.rs`: the size is capped at 256 KiB (EWRAM, the largest RAM a game can decompress into; more
   only wraps over itself through mirrors) with a one-time warning. Regression test
   `garbage_sizes_are_capped_at_ewram_size_and_warned_once` (LZ77, RL, Diff8, Diff16 with a 16 MiB header).
   **Mutation check:** with the cap raised back to 16 MiB the test fails (`kind 1: 69206247 cycles`).
   Commit `bd197c0`.

After the fix, the same instrumented scale-3 sweep at 20 ms: 3 slow steps, all `noise ROM #2` SWI 13h at the cap,
**21.7 ms** each (was 0.88 s); `9 passed; 0 failed ... finished in 128.33s` (formatting a trace line on every step
makes it slow). CpuSet/CpuFastSet (21-bit counts, bounded by the hardware field) never showed up as slow.

### Real binaries on corrupt files (task A.2)
Generated in the scratchpad, never in the repository: an empty, a 128-byte, a 64 KiB noise and a 200-bit-flipped
`.gba` (from jsmolka `flash128.gba`), a 1000-byte and a 0-byte `.sav`, a binary garbage `.rtc`, a 5000-byte garbage
state, and real states cut in half or with one bit flipped.

`gba-cli` (release):
```
$ gba-cli run empty.gba --frames 120
empty.gba: the ROM file is empty
exit 1
$ gba-cli run truncated.gba --frames 120
truncated.gba: the ROM is 128 bytes, shorter than the 192-byte header
exit 1
$ gba-cli run noise.gba --frames 120
warning: header: complement check byte 0x63 is wrong (a real BIOS would refuse this ROM)
warning: no backup ID string found in the ROM: saving is disabled
Ran:          23103172 instructions, 120 frames, 33623744 cycles, stopped at PC 067A89C0
exit 0
$ gba-cli run flipped.gba --frames 120
Ran:          25200218 instructions, 120 frames, 33623744 cycles, stopped at PC 0682309C
exit 0
$ gba-cli run missing.gba --frames 120
cannot read missing.gba: No such file or directory (os error 2)
exit 1
$ gba-cli run wrongsize.gba --save ws_copy.sav --frames 60
ws_copy.sav: save file is 1000 bytes, expected 131072 bytes
exit 1                                   (file left untouched: still 1000 bytes)
$ gba-cli run emptysav.gba --save es_copy.sav --frames 60
es_copy.sav: save file is 0 bytes, expected 131072 bytes
exit 1
$ gba-cli run flipped.gba --rtc-offset notanumber
error: invalid value 'notanumber' for '--rtc-offset <SECONDS>': invalid digit found in string
exit 2                                   (clap's usage-error code, as for every bad option)
$ gba-cli run flipped.gba --bios noise.gba --frames 5
warning: BIOS image is 65536 bytes, expected 16384: using the built-in BIOS
exit 0
```
`gb-sdl` (release, Xvfb, `SDL_AUDIODRIVER=dummy`, single-ROM mode):
```
$ gb-sdl empty.gba --frames 120 --no-audio
error: cannot load empty.gba: the ROM file is empty                                       exit 1
$ gb-sdl truncated.gba --frames 120 --no-audio
error: cannot load truncated.gba: the ROM is 128 bytes, shorter than the 192-byte header  exit 1
$ gb-sdl missing.gba --frames 120 --no-audio
error: cannot read ROM missing.gba: No such file or directory (os error 2)                 exit 1
$ gb-sdl noise.gba / flipped.gba --frames 120 --no-audio                                  exit 0 (played)
$ gb-sdl wrongsize.gba --frames 60 --no-audio
warning: wrongsize.gba.sav has 1000 bytes, expected 131072. Not loading it; moved to wrongsize.gba.sav.bad.
exit 0     -> wrongsize.gba.sav (131072, new) + wrongsize.gba.sav.bad (1000, the original)
$ gb-sdl emptysav.gba --frames 60 --no-audio
warning: emptysav.gba.sav has 0 bytes, expected 131072. Not loading it; moved to emptysav.gba.sav.bad.
exit 0
$ gb-sdl goodrom_badrtc.gba --frames 60 --no-audio
warning: cannot read goodrom_badrtc.gba.rtc: stream did not contain valid UTF-8
exit 0     (game plays; the .rtc file is left as it was)
state slot 1, keys via xdotool (F5 save, F8 load):
  garbage file, F8:        slot 1 cannot be loaded: not a save state                  (game keeps running)
  F5, cut in half, F8:     slot 1 cannot be loaded: save state is truncated           (game keeps running)
  F5, one bit flipped, F8: slot 1 cannot be loaded: save state is damaged (checksum mismatch)
  F5 then F8 (control):    saved state 1 (835407 bytes) / loaded state 1
```
No panic anywhere; nothing to fix.

### Package
`scripts/package_deck.sh` (WSL): `release/gb-sdl-deck/` = `LICENSE`, `README.txt`, `config.ini`, `games/` (empty),
`gb-sdl` (801056 bytes), `run.sh`; `release/gb-sdl-deck.tar.gz` (388K). `--self-test`: each of the seven planted
files (`games/game.gba`, `games/Game.GBC`, `saves/game.sav`, `saves/game.state1`, `gba_bios.bin`, `BIOS.ROM`,
`saves/game.rtc`) "refused as expected"; "self-test passed".

Smoke test of the unpacked tarball on the Linux file system, Xvfb + xdotool, test ROMs only (`cpu_instrs.gb`,
`cgb-acid2.gbc`, jsmolka `flash128.gba` in `games/`; none of the owner's games were copied):
```
config: /home/jacop/g13_pkg/gb-sdl-deck/config.ini
loaded CPU_INSTRS
saved .../screenshots/a_cpu_instrs.gb-shot-001.png
loaded CGB-ACID2
saved .../screenshots/b_cgb-acid2.gbc-shot-001.png
loaded GBA Tests
moved .../games/c_flash128.gba.sav to .../saves/c_flash128.gba.sav
saved .../screenshots/c_flash128.gba-shot-001.png
saved state 1 (835407 bytes)
loaded state 1
gb-sdl exit after SIGTERM: 0
saves/: c_flash128.gba.sav (131072), c_flash128.gba.state1 (835407)
```
Each console's entry opens from the list (Enter, Down, Esc back to the list) and the screenshots show the expected
screens. `run.sh games/c_flash128.gba --frames 120` exits 0 and leaves no `last_error.txt`;
`run.sh games/nonexistent.gba` exits 1 and leaves `last_error.txt` with the one-line error.

Harness notes, none a program bug:
- The list reads arrow keys as *held* once per frame (for auto-repeat), so `xdotool key Down` (press and release in
  the same frame) is sometimes lost; holding the key for 0.2 s (`keydown`/`keyup`) always works. A real key or
  D-pad press lasts far longer than one frame.
- `xdotool windowclose` destroys the window from outside and gives an X `BadWindow` error (exit 1); SIGTERM, the
  path Steam uses, exits 0.
- The `flash128.gba` screenshot showed "Failed test 009" because the list run loaded the `.sav` written by the
  earlier `run.sh` launch. Test 9 programs a byte without erasing and expects the bytes next to it to read 0xFF,
  so it assumes an erased chip. `gba-cli` gives `PASS: r12 = 0x0` on a fresh chip and `FAIL: r12 = 0x9` with that
  used save (13 programmed bytes): the ROM's own assumption, not an emulator fault.

### Final scoreboard (after the decompression cap)
`scripts/run_all_tests.sh` in WSL:
```
doctor_trace                            11       0       0        0     19.3
unit: gba_core                         259       0       0        0      0.9
robustness                               9       0       0        0     11.6
TOTAL                                  760       0       0        2
wall time: 9 min 54 s (build included)
full log: target/run_all_tests.log (cargo exit 0)
```
760 = 759 + the decompression regression test. Game Boy rows identical to the G12 table (same counts, 0 failed);
the owner GBA ROMs 1/2 replay hashes (`gba_local`) still match, so the cap changed nothing a real game does. Wall time is
under the ~10 min target.

### Docs (session 2)
- `docs/ACCURACY.md`: new table with the `seconds` column, the G13 rows explained, a GBA robustness row.
- `docs/REFERENCES.md`: checked; the jsmolka, FuzzARM, alyosha and Doctor-log pins equal the fetch scripts.
- `CLAUDE.md`: layout (section 3: `bios/`, `prefetch.rs`, `input_script.rs`, `tests/`), status column in the phase
  index, "GBA lessons" in section 12.
- `PROGRESS.md`: top summary rewritten as the finished-project page; "Next" lists only the owner's items.
- Phase files G0-G12 were already ticked; G13's automated items are ticked, the owner items left open.
- `scripts/check_docs.sh`: "all relative markdown links resolve (49 files checked)".

### Final-tree checks
- `grep -rn "STAND-IN\|TEST-ONLY" crates/`: 5 hits, all TEST-ONLY and listed in PROGRESS.md; no STAND-IN.
- `git ls-files | grep -iE '\.(gba|gb|gbc|sav|state[1-9])$|bios'`: no ROM, save or state file. The pattern's `bios`
  part lists our own HLE source and docs (`crates/gba-core/src/bios.rs`, `bios/*.rs`, `tests/bios_swi.rs`,
  `tests/jsmolka_bios.rs`, `docs/phases/gba-04-dma-bios.md`); `... | grep -vE '\.(rs|md)$'` is empty, so no BIOS
  image is tracked.

## Owner Deck test and CI (2026-11-29, gate)
Owner-reported, verbatim: "I did the final testing on the steamdeck, both on mine and a new one for a fresh
installation. ALl is good close all gates. Also in STEAMDECK.md there was an "Unverified" game menu thing, this is
verified. The project is done and shipped."
- Covers `docs/STEAMDECK.md` section 14 (list, Game Boy game, GBA game with L/R, sound, in-game save, state slots,
  exit paths, performance); no CPU percentage was reported. The game list (section 11), the packaged layout,
  `run.sh`, `saves/`, controls and back-button bindings are now marked confirmed in `docs/STEAMDECK.md`.
- CI: `gh run list` shows the pushes for G10, G11, G12 and G13 session 1 completed with `success`; the run for
  `658cf2a` (G13 session 2, the last code change) also completed with `success` (run 46257261569, 4 min 36 s).
  Every GitHub Actions run on `master` is green.
- Gate commit and local tag `gba-phase-13-done`.
