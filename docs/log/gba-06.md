# Phase G6 evidence log: PPU I (display timing, backgrounds modes 0-5, debug dumps)

Commands run in WSL on 2026-11-27 (`CARGO_TARGET_DIR=~/gb-target`, rustc 1.100.0). Real output, trimmed.
Plan: `C:\Users\jacop\.claude\plans\read-claude-md-progress-md-and-lively-hummingbird-of-c5da2c65-7e07-4d1f-bf49-7afb183373a5.md`
(outside the repository), approved by the owner before coding.

## Sources checked
GBATEK (problemkaputt.de, read 2026-11-27): "LCD I/O Display Control", "LCD I/O Interrupts and Status", "LCD
Dimensions and Timings", "LCD I/O BG Control / Scrolling / Rotation/Scaling", "LCD VRAM Character Data", "LCD VRAM
BG Screen Data Format", "LCD VRAM Bitmap BG Modes", "LCD Color Palettes", "DMA Transfers". Confirmed:
- 4 cycles per dot; 960 drawing + 272 HBlank = 1232 cycles per line; 228 lines; 280,896 cycles per frame.
- "Although the drawing time is only 960 cycles (240*4), the H-Blank flag is "0" for a total of 1006 cycles."
- VBlank flag "set in line 160..226; not 227". VCount flag/IRQ when VCOUNT equals LYC.
- Forced blank "causes the video controller to display white lines".
- BGxX/Y: 28-bit signed 20.8; "automatically copied to internal registers during each vblank", "then incremented by
  dmx and dmy after each scanline"; a write "does immediately copy the new value to the corresponding internal register".
- Text map layout for 512-wide/tall maps (SC0 SC1 / SC2 SC3, each +2 KiB); "When the screen is scrolled it'll always
  wraparound". Affine maps: 1 byte per tile, always 256 colours, no flips; overflow bit: transparent or wraparound.
- Bitmap modes: mode 4/5 frame 1 at 0x0600A000; "the outside of the Bitmaps is always transparent".
- "Color 0 of all BG and OBJ palettes is transparent"; "Color 0 of BG Palette 0 is used as backdrop color."
- **Contradiction:** "no H-Blank interrupts are generated within V-Blank period" (Timings) versus "The H-Blank
  conditions are generated once per scanline, including for the 'hidden' scanlines during V-Blank" (DISPSTAT).
- Not found: power-on BGxPA/PD, post-boot VCOUNT, what BG tiles in OBJ VRAM show, LYC-write behaviour, the exact
  HBlank DMA start point.

## What was built
- `crates/gba-core/src/ppu/mod.rs`: `Ppu` owns the LCD registers 0x000-0x057, palette, VRAM, OAM, the line/phase
  state, the internal affine reference points, a back and a front framebuffer, the frame counter. Two events per
  line on the bus's event horizon (line start, HBlank start at 1006). `write_reg` side effects: BGxX/Y reload the
  internal copy; DISPSTAT re-evaluates the VCount match. Save state for all of it.
- `ppu/render.rs`: `render_line(y)` composes BG0-3 (text, affine or bitmap by mode) by priority then BG number over
  the backdrop; forced blank is white; `rgb()` converts BGR555 by bit replication.
- `ppu/debug.rs`: layer, BG map, tile atlas, palette views (no side effects).
- `bus.rs`: video memory and LCD registers routed to the PPU (masks still from the `io.rs` table); `run_events` runs
  timers then the PPU; `reschedule` = earliest of both; a halted CPU skips to the next event (the scanline cap is
  gone, the PPU is always an event). The phase-6 stand-ins (derived VCOUNT/DISPSTAT, `dma_on_vblank/hblank`) are
  deleted; the reference (per-cycle) mode of the horizon-equivalence test also runs the PPU every cycle.
- `io.rs`: BG2PA/PD and BG3PA/PD have power-on value 0x100; `RegisterRamReset` writes each register's power-on
  value instead of a flat zero.
- `lib.rs`: `run_frame` returns after the instruction during which VBlank starts; `frames()`, `framebuffer_hash()`
  (FNV-1a as in `gb-core`), `debug_layer/bg_map/tiles/palette/io`.
- `gba-cli`: `--frames` counts frames; `--screenshot`, `--compare`, `--hash-at`, `--screenshot-at`; new
  `dump.rs` (`--dump-layers`, `--dump-tiles --palette --bpp`, `--dump-bgmap N=FILE`, `--dump-palette`, `--dump-io`,
  `--dump-mem`); `--dump-oam` exits 2 until G7. `--bios FILE` now loads an image (G4 built `Bios::Image` in the
  core but the CLI still said "not implemented until G4": a stale leftover, fixed here).

## Decisions (no owner input needed; CLAUDE.md section 7, rule 8)
1. **HBlank IRQ on all 228 lines** (GBATEK's DISPSTAT text and mGBA's behaviour) despite the contradicting timing
   note. HBlank DMA and line drawing only on lines 0-159. Unverified on hardware.
2. **One HBlank event at cycle 1006** for flag, IRQ, HBlank DMA and drawing. Drawing at 1006 instead of 960 draws the
   same picture (nothing happens in between). Whether the IRQ/DMA fire at 960 or 1006 is unverified; G12 may revisit
   with a timing ROM.
3. **VCount match** re-evaluated at every line start and on every DISPSTAT write; the IRQ fires when the flag rises
   (also on an LYC write that matches the current line: the phase file's rule, unverified).
4. **Power-on BGxPA/PD = 0x100** (identity). GBATEK is silent; mGBA does this, and jsmolka's mode-4 text library never
   writes BG2PA/PD, so without it `hello.gba` would show pixel 0 across each line. Unverified on hardware.
5. **BG tiles whose data lie at 0x10000 or above** (char base 3 + high tile numbers) are drawn transparent. Unverified.
6. **Post-boot PPU state:** line 0, start of drawing (the BIOS intro's real end state is unknown). Unverified.
7. **CPU-ROM verdicts stay register-based** (G2 decision); the screenshot comparison is an additional check.
8. **Deviation from the plan:** the colour conversion lives in `render.rs` (no separate `color.rs`: one function);
   the timing machine and renderer landed in one commit (the renderer is what the timing events call).

## Tests
- Unit (`gba-core`, 159 -> 168): DISPSTAT/VCOUNT/IRQ over every cycle of a frame (1 VBlank, 228 HBlank, 1 VCount IRQ;
  flags exactly per GBATEK), IRQs need their enables, LYC writes, HBlank DMA lines 0-159, affine latch/step/reload,
  sign extension and colour conversion, 512-wide text map, forced blank and backdrop, PPU state round trip mid-frame
  (and both copies continue identically); bus: PPU drives DISPSTAT/VCOUNT/IRQ/DMA; bus state round trip now includes
  palette and DISPSTAT mid-frame.
- `tests/ppu_render.rs` (8, hand-assembled ROMs, pixel assertions): mode 3 fill, mode 4 gradient + frame select,
  text BG 4 bpp with flips/palette bank/scroll, 8 bpp with a 512-wide map, affine identity/2x/wrap, mode 5 frames and
  backdrop outside 160x128, priority and ties, forced blank and disabled layer. Mutation check: removing the
  horizontal flip failed 2 tests; making the affine step ignore PA failed 1.
- `tests/ppu_timing.rs` (3): VBlank/HBlank/VCount IRQs through the BIOS handler with LYC moved from 20 to 100 at line
  50 (IRQs at lines 20 and 100 in the same frame, then 1/228/1 per frame); HBlank DMA writes exactly 160 halfwords
  per frame; ten `run_frame` deltas each within one `b .` (11 cycles) of 280,896, no drift. First run: the frame
  test's tolerance guess (8) was smaller than the measured `b .` cost (11); now measured by the test itself.
- `tests/jsmolka_bios.rs`: the recorded test (r12 = 3) **failed** first, as intended, once VBlank IRQs existed
  (`r12 = 0`); then changed to the plain pass check:

```
jsmolka/bios/bios.gba: idle loop at 080003C0 after 45939 instructions, 525653 cycles, r12 = 0
test gba_jsmolka_bios ... ok
```
- Earlier gates unchanged (same instruction counts): arm 22,886 / thumb 22,946 / memory 22,538 / save none 22,509 /
  sram 22,529 / flash64 1,760,343 / flash128 1,760,347, all verdict 0; FuzzARM 5/5.
- `gba-cli` unit (10 -> 15): option parsing for the dumps, hex dump layout, I/O table; `tests/jsmolka_screens.rs`
  (2): 11 ROMs `--compare` against the approved references; must-fail controls (stripes vs `shades.png`; `hello`
  after 200 instructions vs `hello.png`) both rejected.

```
ppu/hello.gba: compare passed: final frame matches .../tests/expected/gba/jsmolka/hello.png
ppu/stripes.gba: compare passed: final frame matches .../stripes.png
ppu/shades.gba: compare passed: final frame matches .../shades.png
arm/arm.gba: compare passed: final frame matches .../all-tests-passed.png
(thumb, memory, bios, save/none, save/sram, save/flash64, save/flash128: same)
test result: ok. 2 passed; 0 failed
```

## Screenshots and owner review
Release `gba-cli run <rom> --frames 120 --screenshot ...` on every jsmolka ROM (0.11-0.30 s each, including `nes.gba`,
which also shows "All tests passed"). Checked against the `.asm` sources before asking: `stripes` alternates palette
0 (0x560B, backdrop) and 1 (0x6290) every 8 pixels; `shades` shows 15 of its 16 blue steps of 16 pixels (240 of 256
pixels visible), black at the left; `hello` draws "Hello world!" with the mode-4 text library; the CPU/memory/BIOS/save
ROMs all draw the same "All tests passed" screen (frame hash `fd0507d8c68090a5`). Debug dumps also inspected
(`--dump-layers`, `--dump-bgmap 0=`, `--dump-tiles`, `--dump-palette`, `--dump-io`, `--dump-mem`).
**Owner-reported 2026-11-27:** all four reference images approved ("Approve all"); committed to
`tests/expected/gba/jsmolka/`.

## Gate
```
$ grep -rn "STAND-IN(phase 6)" crates/        # no output
$ cargo fmt --all -- --check                  # clean
$ cargo clippy --workspace --all-targets -- -D warnings   # clean
$ bash scripts/check_docs.sh
all relative markdown links resolve (42 files checked)
$ CARGO_TARGET_DIR=~/gb-target scripts/run_all_tests.sh   (exit 0, about 9 minutes)
suite                               passed  failed ignored  SKIPPED
unit: gb_cli                             9       0       0        0
acid2                                    7       0       0        0
sdl_png_writer                           7       0       0        0
wav                                      1       0       0        0
unit: gb_core                          164       0       0        0
audio_determinism                        1       0       0        0
blargg_timing                            3       0       0        0
cgb_sound                                1       0       0        0
cpu_instrs                              12       0       0        0
determinism                              2       0       0        0
dmg_sound                                1       0       0        0
doctor_trace                            11       0       0        0
harness_smoke                            2       0       0        1
mooneye                                  9       0       0        0
gb_local                            2       0       0        0
robustness                               7       0       0        0
save_roundtrip                           5       0       0        0
save_state                              18       0       0        0
unit: gb_sdl                            84       0       0        0
unit: gba_cli                           15       0       0        0
jsmolka_screens                          2       0       0        0
unit: gba_core                         168       0       0        0
bios_swi                                 9       0       0        0
cpu_behaviour                            9       0       0        0
dma                                      2       0       0        0
fuzzarm                                  5       0       0        0
gba_harness                              6       0       0        1
irq_timers                               3       0       0        0
jsmolka_bios                             1       0       0        0
jsmolka_cpu                              2       0       0        0
jsmolka_memory                           1       0       0        0
jsmolka_save                             4       0       0        0
ppu_render                               8       0       0        0
ppu_timing                               3       0       0        0
saves                                    6       0       0        0
doc-tests gb_core                        0       0       0        0
doc-tests gba_core                       0       0       0        0
TOTAL                                  590       0       0        2
```
Game Boy rows identical to the G5 gate. GBA: +27 tests (gba_cli 10 -> 15, jsmolka_screens 2, gba_core 159 -> 168,
ppu_render 8, ppu_timing 3; jsmolka_bios now a plain pass). The two skips are the deliberate missing-ROM tests.
