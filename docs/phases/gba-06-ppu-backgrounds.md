# Phase G6 — PPU I: display timing, backgrounds (modes 0-5), debug dumps

## Goal
Correct LCD timing and interrupts, a per-scanline renderer for all six background modes (text, affine, bitmap),
palettes, forced blank, and the debug tooling that makes every later graphics bug cheap to find. Replaces the
`TEST-ONLY` VCOUNT stub and mode-4 renderer from G2.

## Prerequisites
Phase G5 gate met. Read GBATEK: "GBA LCD Video Controller" (LCD I/O registers, DISPCNT, DISPSTAT, VCOUNT, BG
control, scrolling, affine parameters and reference points, LCD VRAM bitmap modes, VRAM character data, BG screen
data, palettes, "Unpredictable"/quirk notes). Reread the Game Boy `ppu/` layout in `docs/ARCHITECTURE.md` section 3:
the same seam is reused (`render_line`).

## Orientation (from memory; **verify**)
- 240x160 visible; each line is 1232 cycles (240 pixels x 4 = 960 draw cycles + 272 HBlank); 228 lines (160 visible
  + 68 VBlank); a frame is 280,896 cycles. The HBlank flag becomes visible a few dozen cycles after the 960th (about
  1006: verify and constant-ise); the VBlank flag is set from line 160 and cleared at line 227 (verify).
- DISPSTAT: VBlank / HBlank / VCount-match flags (read-only), their IRQ enables, LYC in the top byte. VCOUNT is
  read-only. The VCount match flag and interrupt are re-evaluated whenever VCOUNT or LYC changes.
- DISPCNT: mode (bits 0-2), frame select, HBlank-free OAM access, OBJ 1D/2D mapping, forced blank, BG0-3, OBJ,
  window enables. Forced blank shows white.
- Modes: 0: BG0-3 text. 1: BG0-1 text, BG2 affine. 2: BG2-3 affine. 3: 240x160, 15-bit colour. 4: 240x160,
  8-bit palette, two frames (the second at 0x0600A000). 5: 160x128, 15-bit colour, two frames.
- Text BG: sizes 256x256 / 512x256 / 256x512 / 512x512 (4 screen blocks of 2 KiB), char base in 16 KiB units,
  tile entries with tile number, flips and palette bank, 4-bit or 8-bit colour, 9-bit scroll registers, mosaic
  flag (effect itself in G7). Affine BG: 8-bit tile numbers, 128..1024 square sizes, wraparound flag, 2x2 matrix
  (8.8 fixed) and 28-bit reference points (20.8 fixed) with **internal copies** that reload at VBlank and
  accumulate by PB/PD each line; writing the register reloads the internal copy.
- Colour: 15-bit BGR (`0bbbbbgggggrrrrr`) to `0x00RRGGBB`. Use bit replication `(c << 3) | (c >> 2)` (the Game Boy
  project's references used it; the rounded formula differed in a few values). No colour correction in this phase.
- Palette RAM: 256 BG colours then 256 OBJ colours; colour index 0 of a palette is transparent (backdrop for BG).

## Tasks
1. **Timing state machine** (`ppu/mod.rs`): advanced from the event horizon: line start, end of draw, HBlank start,
   line end, VBlank start, frame end. Sets/clears DISPSTAT flags, raises VBlank/HBlank/VCount IRQs, calls
   `Dma::on_hblank` (visible lines only) and `on_vblank`. `Gba::run_frame` returns when a frame is ready (VBlank
   start). A forced blank / LCD off style display still produces frame boundaries (do not stall pacing).
2. **Renderer seam**: `ppu/render.rs::render_line(y)` draws the line at the **start of HBlank** from the registers,
   VRAM, palette and OAM as they are then, into a back buffer that becomes the visible framebuffer at VBlank
   (never expose a half-drawn frame). Writes by HBlank DMA therefore apply to the next line, which is what
   per-line effect games need. Document this simplification (mid-line register changes are not seen) in
   `docs/ACCURACY.md` when G12 triages.
3. **Backgrounds**: text modes (all sizes, 4/8 bpp, flips, scroll wrap), affine (both wrap modes, reference-point
   latching and per-line accumulation, bitmap modes 3/4/5 through the affine path as the hardware does for BG2),
   backdrop colour, forced blank. Layer priority bookkeeping per pixel is prepared here and completed in G7.
4. **Palette and VRAM access rules**: the mirror and byte-write behaviour came from G3; here add what the PPU
   needs (OBJ/BG VRAM split by mode). CPU stalls from simultaneous PPU access are **not** modelled (`G12`).
5. **Remove the G2 stand-ins** (VCOUNT stub, TEST-ONLY mode-4 renderer): grep must be clean. Re-run the G2-G5 ROM
   gates through the real PPU; the verdict method for jsmolka CPU ROMs becomes screenshot-based if it was not.
6. **Debug tooling in `gba-cli`**, built now: `--screenshot`; `--dump-layers DIR` (each BG layer and the OBJ layer
   as separate PNGs, plus the final composite); `--dump-tiles [--palette N --bpp 4|8]` (character data atlas);
   `--dump-bgmap N`; `--dump-palette`; `--dump-oam` (text table, G7); `--dump-io` (every register by name);
   `--dump-mem START:LEN`. (On the Game Boy these tools paid for themselves within one phase.)
7. **Test ROMs and approvals**: jsmolka `ppu/hello.gba`, `stripes.gba`, `shades.gba` render; `arm`/`thumb`/`memory`/
   `bios`/`save` screenshots show their "all passed" state. No reference PNGs exist for these: screenshots are
   viewed by you, then **shown to the owner for approval** and, once approved, committed to `tests/expected/` with
   a `--compare` test and a must-fail control. Hand-assembled ROMs with scenes whose pixels are computable by hand
   (a solid mode-3 colour, a mode-4 gradient through the palette, a text BG with known tiles and a scroll offset, an
   affine BG with identity and with 2x scaling, a mode-5 frame flip): assert specific pixels, not images.
8. **Timing tests**: VCOUNT/DISPSTAT sequence over a frame, VBlank and HBlank IRQ delivery, VCount match with LYC
   changes mid-frame (hand-assembled ROM), HBlank DMA firing on lines 0-159 only, frame length 280,896 cycles
   within a documented tolerance.
9. **State**: PPU registers, internal affine counters, line/dot state, VRAM, palette, OAM, both framebuffers, DMA
   trigger flags: serialised and in the round-trip test.
10. Docs line (README features: "backgrounds"), `docs/log/gba-06.md`, checklist, `PROGRESS.md`.

## Known pitfalls
- Affine reference-point internal registers: they are *not* reset each line, only each frame (and on write). Most
  "stretched or sheared background" bugs are here.
- Mode 5 is 160x128 and the rest of the screen shows the backdrop; mode 4 frame select toggles the 0xA000 offset.
- Text BG 512-wide maps are four 32x32 blocks laid out in a specific order.
- BG tile numbers in 8-bit mode index 64-byte tiles; in 4-bit mode palette bank is from the tile entry.
- VRAM byte writes: BG area duplicates, OBJ area ignores; boundary 0x06010000 vs 0x06014000 by mode.
- Do not draw the line at line end with end-of-line register values: use start of HBlank (task 2).

## Gate (definition of done)
Evidence for every line: [docs/log/gba-06.md](../log/gba-06.md) (2026-11-27).
- [x] All six modes verified by pixel assertions (task 7, `tests/ppu_render.rs`); jsmolka PPU ROMs approved by the
      owner and recorded (`tests/expected/gba/jsmolka/`, `gba-cli/tests/jsmolka_screens.rs`).
- [x] Timing tests pass (`tests/ppu_timing.rs`, `ppu/tests.rs`); the phase-6 VCOUNT/DISPSTAT stand-ins are gone
      (there never was a G2 mode-4 renderer: G2 chose register verdicts); earlier ROM gates still pass (bios now passes).
- [x] Debug dumps work and are described in `gba-cli --help` and README ("Headless runner").
- [x] `STAND-IN(phase 6)` grep is empty; fmt, clippy, scoreboard green, Game Boy totals unchanged.
- [x] Owner reviewed screenshots (**owner-reported** 2026-11-27); docs, log, checklist, tag `gba-phase-6-done`.

## Out of scope
Sprites, windows, blending, mosaic (G7), CPU/VRAM contention, mid-line effects, colour correction.
