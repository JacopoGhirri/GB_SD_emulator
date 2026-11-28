# Phase G7 — PPU II: sprites, windows, blending, mosaic

## Goal
Everything else the display does: objects (regular and affine, all shapes and sizes, 1D/2D mapping), priorities,
the three window kinds, alpha blending and brightness effects, mosaic, and the final per-pixel composition rules.

## Prerequisites
Phase G6 gate met (layer buffers, debug dumps, hand-assembled scene tests). Read GBATEK: "LCD OBJ - OAM Attributes",
"OBJ - Rotation/Scaling Parameters", "LCD Color Effects", "LCD Window Feature", "LCD Mosaic Function", "Drawing
priority" notes, and the DISPCNT bits for OBJ.

## Orientation (from memory; **verify**)
- OAM: 128 entries of three attribute halfwords plus a fourth that belongs to the **affine parameter groups**
  (every four entries share their fourth halfwords to form PA, PB, PC, PD of a group). Attr0: Y, rotation/scaling
  flag, double-size or disable, object mode (normal / semi-transparent / OBJ-window / prohibited), mosaic, 4/8 bpp,
  shape. Attr1: X (9 bits), affine group or flips, size. Attr2: tile, priority, palette bank.
- Shape x size gives 8x8 ... 64x64 squares, and 16x8 ... 64x32 / 8x16 ... 32x64 rectangles. 1D mapping stores a
  sprite's tiles contiguously; 2D mapping uses a 32-tile-wide grid. OBJ tile data starts at 0x06010000 in modes 0-2
  and 0x06014000 in bitmap modes (tiles below 512 are not usable there).
- Priority: lower priority number is in front; at equal priority an OBJ is in front of a BG; between OBJs the lower
  OAM index wins at equal priority; between BGs the lower BG number wins. Colour 0 of any palette is transparent.
- Windows: WIN0 and WIN1 rectangles (X1..X2, Y1..Y2, with wrap when the end is less than the start: verify),
  WININ (per-window layer and effect enables), WINOUT (outside and the OBJ window). Order: WIN0, WIN1, OBJ window,
  outside. OBJ-window sprites are never drawn themselves; their opaque pixels define a window region.
- Effects (BLDCNT, BLDALPHA, BLDY): none / alpha blend / brighten / darken. First-target and second-target layer
  sets. Alpha: `min(31, (a*EVA + b*EVB) / 16)` per channel with EVA/EVB clamped at 16. Brightness: `c + (31-c) *
  EVY / 16` or `c - c * EVY / 16`. Semi-transparent OBJs force alpha against the second target regardless of mode.
  Effects are suppressed where a window disables them.
- Mosaic (MOSAIC register): separate BG and OBJ horizontal/vertical sizes, applied to layers/objects that enable it.
- Per-line OBJ cost limit: the hardware draws only as many sprite pixels as fit in about 1210 cycles per line
  (about 954 with HBlank-free); beyond that sprites are cut. Not modelled until G12 decides.

## Tasks
1. **OAM decode**: per-line sprite list building (visible Y range with the 8-bit wrap, X with the 9-bit range,
   double-size bounds, disabled bit). Unit tests for every shape/size dimension and the Y/X wrap rules.
2. **Regular sprites**: 4 bpp and 8 bpp, both mappings, flips, priorities.
3. **Affine sprites**: parameter group lookup from OAM, centre-relative transform, double-size, clipping to the
   box. Compare against a slow reference implementation inside the test (inverse transform of every pixel).
4. **Layer buffers and composition**: for each pixel keep the top two opaque layers (colour, layer id, priority),
   apply window masks, then effects. One function (`ppu/compose.rs`) owns the rules; unit-test it with synthetic
   layer inputs covering: priority ties, backdrop as second target, semi-transparent OBJ, brighten/darken, a
   window turning off effects, OBJ window selecting a region.
5. **Windows** (all three) with wraparound rules, per-line evaluation, interaction with forced blank.
6. **Mosaic** for BGs and OBJs (horizontal and vertical, line-start alignment).
7. **`--dump-oam`**, per-layer OBJ PNG (G6 task 6) extended with priority information.
8. **Hand-assembled scene ROMs** with computable pixels: each sprite size and shape; hflip/vflip; 8 bpp; 2D vs
   1D; affine rotate by 90 degrees and scale by 2; two overlapping sprites at equal priority; sprite behind a BG
   of higher priority; WIN0 rectangle hiding a BG; OBJ window; alpha blend of two flat colours with known result;
   brightness; mosaic with size 4. Assert pixels, not images.
9. **Optional extra suites**: the mGBA `video` test and `nba-emu/hw-test` if the owner has a build; otherwise note
   as G12 candidates.
10. **State**: OAM-derived caches (if any), mosaic and window internal counters join the state and its tests.
11. Docs line (README: "sprites, windows, blending, mosaic"), `docs/log/gba-07.md`, checklist, `PROGRESS.md`.

## Known pitfalls
- Affine sprite parameters live in OAM gaps: never overwrite them by treating OAM as 128 plain entries.
- An object with the "disable" bit set and the affine flag clear is hidden; with the affine flag set that bit means
  double-size. Mixing these up is the classic "sprites vanish" bug.
- Alpha blending with a first target that is the top layer but a second target that is not the layer immediately
  below: the effect uses the next opaque layer below, not necessarily the next in numeric order.
- The window must not clip the backdrop colour fill incorrectly: backdrop obeys WINOUT/WININ "backdrop" handling
  (verify the bit that controls effects, not the backdrop itself).
- Mosaic applies to the sampled source position, not to the output pixels after composition.

## Gate (definition of done)
- [x] All hand-assembled scene tests and compose unit tests pass; regression: G6 gate items still pass.
      (Evidence: `docs/log/gba-07.md`, "Evidence"; 2026-11-28.)
- [x] Owner reviews screenshots from jsmolka ROMs and from any freely available homebrew or test ROM the owner
      names (**owner-reported**). Real games are G8's job. (2026-11-28: the owner delegated this review to the agent,
      which approved the 20 scene screenshots; jsmolka screens still equal the approved references. Not
      owner-reported; see `docs/log/gba-07.md`, "Screenshots and owner review".)
- [x] `STAND-IN(phase 7)` grep is empty; fmt, clippy, scoreboard green, Game Boy totals unchanged.
      (Evidence: `docs/log/gba-07.md`, "Gate": 623 passed, 0 failed, 2 deliberate skips.)
- [x] Docs, log, checklist, `PROGRESS.md`, tag `gba-phase-7-done`.

## Out of scope
The sprite pixel budget per line, CPU/PPU memory contention, green-swap and other obscure display registers, colour
correction.
