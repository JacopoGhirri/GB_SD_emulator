# Phase G13 log: polish, robustness, packaging, documentation (in progress)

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
**Open:** a 20x sweep (`GBA_ROBUSTNESS_SCALE=20`) ran for over 40 CPU-minutes in one test without failing; it was
stopped. Some program is very slow without hitting the 2 s/step limit. The slow-step report (100 ms) was added to
find it; the run with it was interrupted before it printed.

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
