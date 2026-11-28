# Phase G7 log: PPU II (sprites, windows, blending, mosaic)

Sources: GBATEK (problemkaputt.de, read 2026-11-28): "LCD OBJ - OAM Attributes", "LCD OBJ - OAM Rotation/Scaling
Parameters", "LCD OBJ - VRAM Character (Tile) Mapping", "LCD I/O Color Special Effects", "LCD I/O Window Feature",
"LCD I/O Mosaic Function", "LCD I/O Display Control".

## What was built
- `ppu/obj.rs`: OAM decode (`ObjAttrs`), affine parameter groups from the OAM gaps, the OBJ line renderer (regular
  and affine objects, double-size, flips, 4/8 bpp, 1D/2D mapping, the bitmap-mode tile limit, semi-transparent and
  OBJ-window objects, OBJ mosaic).
- `ppu/window.rs`: WIN0, WIN1, OBJ window, outside; per-pixel enable bits.
- `ppu/compose.rs`: one pure function (`compose_pixel`) for priorities, alpha blending, brighten/darken,
  semi-transparent objects and the window effect bit. `render.rs::compose_line` now builds the BG lines, the OBJ
  line and the window mask and calls it per pixel.
- BG mosaic at the sampled position (text: `x - x%H`, `y - y%V`; affine/bitmap: hold the sample for H pixels and
  draw from the reference point latched on the first line of the vertical block). The latch is a new PPU state
  field, saved and restored (state round-trip test extended).
- Debug: `gba-cli --dump-oam` (128 decoded entries + 32 affine groups), `--dump-layers` now also writes `obj.png`,
  `obj_prio0-3.png`, `objwin.png`. Core API: `Gba::debug_obj_layer/debug_obj_window/debug_oam/debug_affine_groups`.

## Verified against GBATEK (the phase file's "from memory" items)
| Item | Finding |
|---|---|
| OAM layout, affine groups in the gaps (PA of group g at 0x07000006 + 32g, PB/PC/PD every 8 bytes) | as remembered |
| Attr0 bit 9: double-size with affine, "OBJ Disable" without | as remembered |
| Shape x size table | as remembered |
| 2D mapping: 32-tile matrix; at 8 bpp the tile-number bit 0 "is completely ignored" in 2D, kept in 1D | **detail added** |
| Bitmap modes: only OBJ tiles 512-1023 shown | as remembered |
| OBJ in front of a BG of equal priority; lower OAM index in front among objects | as remembered |
| Tall objects with Y > 128 reaching past 255 "treated as Y > -128": top part shown, bottom not | **detail added** (we compute `y - 256` when `y + height > 256`) |
| Windows: X2/Y2 exclusive; **"Garbage values of X2>240 or X1>X2 are interpreted as X2=240"** (same for Y with 160) | **differs from the phase file's "wrap"**; we follow GBATEK (see decisions) |
| Window precedence WIN0 > WIN1 > OBJ window > outside; OBJ window needs DISPCNT bits 12 and 15 | as remembered |
| Blending: coefficients 17-31 act as 16; second target must be the next layer down | as remembered |
| Semi-transparent OBJ: always a first target for alpha regardless of BLDCNT; brightness still applies to it when it does not blend; when it blends "neither side gets the brightness effect" | **detail added** |
| Mosaic: block takes its upper-left pixel; MOSAIC holds size - 1 | as remembered |
| Window effect bit: bit 5 / 13 of WININ / WINOUT | as remembered; GBATEK says nothing about the backdrop beyond this bit |

## Decisions and unverified choices (CLAUDE.md section 7, rule 8)
1. **Window X1 > X2 / Y1 > Y2 follows GBATEK ("X2 = 240")**, not the wrap-around that mGBA and NanoBoyAdvance
   implement. Rule 5: the docs win unless a test ROM decides; none available decides. **Unverified; first G12 /
   G8 candidate** if a game shows a window misbehaving at the screen edge.
2. Prohibited OBJ mode 3 and prohibited shape 3 are not drawn (GBATEK only says "prohibited"; unverified).
3. OBJ mosaic blocks are aligned to the screen origin; a block corner left of / above the object samples the
   object's first column / row (GBATEK silent; unverified).
4. Affine BG vertical mosaic latches the internal reference point on lines where `y % V == 0` (blocks counted from
   line 0); the latch is taken every such line whether or not a layer uses mosaic (unverified).
5. Alpha and brightness drop the fraction (`>> 4`); GBATEK gives no rounding (unverified).
6. A window region without the effect bit also stops semi-transparent objects from blending (GBATEK: the bit
   enables "color special effects"; unverified for semi-transparent objects).
7. The per-line OBJ render-cycle budget (1210 / 954 cycles) is not modelled (phase file: out of scope; G12).
8. Objects are decoded from OAM every line, no cache, so there is nothing else to save in a state.
9. Task 9 (optional suites): the mGBA `video` test and `nba-emu/hw-test` need devkitARM builds; not installed
   (owner default "no", PROGRESS.md). Recorded as G12 candidates.
10. Deviation from the plan's commit list: objects, windows, effects and mosaic landed in one code commit
    (`dd3757f`), because `compose_line` changed once for all of them.

## Evidence

### Unit tests (19 new: gba-core 168 -> 186, gba-cli 15 -> 16)
`ppu::obj` (9: every shape/size, bit 9 hidden vs double, X/Y wrap incl. the Y>128 caution, affine groups in the
gaps, 1D/2D/8 bpp tile numbers, bitmap tile limit, flips + priority ties + OBJ window, **affine objects against a
slow per-pixel reference** for five matrices with and without double size, OBJ mosaic), `ppu::window` (3),
`ppu::compose` (6: priority ties, alpha with the next layer down and the backdrop, semi-transparent OBJ in every
mode, brighten/darken, windows hiding layers and effects, saturation), state round trip extended with the mosaic
latch; `gba-cli` `oam_table_layout`.
```
$ cargo test -q -p gba-core --lib -- ppu::obj ppu::window ppu::compose ppu::tests::state
test result: ok. 19 passed; 0 failed; 0 ignored; 0 measured; 167 filtered out
```

### Scene ROMs (hand-assembled, pixel assertions)
```
$ cargo test -p gba-core --test ppu_objects --test ppu_effects
test mosaic_size_4_on_a_bg_and_an_object ... ok
test win0_rectangle_hides_a_bg ... ok
test alpha_blend_of_two_flat_colours ... ok
test obj_window_selects_a_region ... ok
test semi_transparent_object_over_a_second_target_bg ... ok
test brighten_darken_and_a_window_without_effects ... ok
test result: ok. 6 passed; 0 failed
test affine_rotation_by_90_degrees ... ok
test bitmap_modes_show_only_obj_tiles_from_512 ... ok
test flips_and_8bpp ... ok
test affine_scale_by_two_in_a_double_size_box ... ok
test semi_transparent_object_blends_and_obj_window_object_is_invisible ... ok
test object_priorities ... ok
test one_and_two_dimensional_mapping ... ok
test every_shape_and_size ... ok
test result: ok. 8 passed; 0 failed
```
The G6 scenes (`ppu_render`, 8) moved their helpers to `tests/common/scene.rs` and still pass unchanged.

### Mutation check (the scene tests can fail)
Three deliberate bugs, each run against `ppu_objects` + `ppu_effects` with `--no-fail-fast`, then reverted:
- BG text mosaic sampling removed: `mosaic_size_4_on_a_bg_and_an_object ... FAILED`.
- OBJ sorted behind BGs of equal priority: `object_priorities ... FAILED`.
- Affine texture centre offset removed: `affine_rotation_by_90_degrees ... FAILED`,
  `affine_scale_by_two_in_a_double_size_box ... FAILED`.

### Debug dump example
```
$ gba-cli run g7_affine_zoom2.gba --frames 10 --dump-oam --dump-layers layers/
OBJ   X    Y   SIZE   MODE  AFFINE    BPP TILE PRI PAL MOS
  0  100   40 8x8    norm  g0  dbl     4    1   0   0   -
  1    0    0 8x8    norm  --          4    0   0   0   -
...
GROUP    PA     PB     PC     PD
    0   0080   0000   0000   0080
layers/: bg0-3.png composite.png obj.png obj_prio0-3.png objwin.png
```

## Screenshots and owner review
`GBA_SCENE_ROM_DIR=<dir> cargo test -p gba-core --test ppu_objects --test ppu_effects` wrote the 20 G7 scene ROMs;
release `gba-cli run <rom> --frames 10 --screenshot` made one PNG each (outside the repository). The jsmolka
`ppu/*` and "All tests passed" screens still equal the owner-approved references (`jsmolka_screens`).
Checked by eye before asking (`g7_shape1`: four horizontal sizes in distinct colours; `g7_mosaic`: 4x4 blocks on
the BG and the object). **Review delegated by the owner (2026-11-28):** "I do not know what they should look like, look yourself and
judge, you have my authorization to decide". This is therefore an agent review, *not* owner-reported. No extra
homebrew ROM named. Reviewed against each scene's design:
- `g7_shape0/1/2`: four squares 8-64, four wide 16x8-64x32, four tall 8x16-32x64, each in its own colour, with gaps.
- `g7_affine_zoom2`: a 16x16 box whose top two lines show the dark ramp row and the rest the row-1 colour (8x8
  texture at 2x).
- `g7_win0`: red BG everywhere except a grey 10x10 hole at (10, 5).
- `g7_obj_window`: red BG0 with a green 8x8 square (BG1 through the OBJ window) at (50, 50); the blue sprite colour
  never shows.
- `g7_alpha`: a flat brown (15, 10, 7) screen; `g7_brighten`: lighter grey with the original grey 8x8 at the
  origin (WIN0 without effects).
- `g7_semi_obj`: blue BG (0, 10, 30) with a red-purple 8x8 blend at (100, 100).
- `g7_priority_obj1` / `obj2`: the sprite (green) covers BG0 at equal priority, BG0 (blue) wins against sprite
  priority 2; the red/green pair at x 100 overlaps with red in front.
- `g7_flips_8bpp`, `g7_mosaic`: the expected small ramps and 4x4 blocks.
Verdict: **approved**. The screens agree with the pixel assertions, which remain the regression check; no PNGs
committed (the scene tests already pin the pixels).

## Gate
```
$ grep -rn "STAND-IN(phase 7)" crates/        # no output
$ cargo fmt --all -- --check                  # clean
$ cargo clippy --workspace --all-targets -- -D warnings   # clean
$ bash scripts/check_docs.sh
all relative markdown links resolve (43 files checked)
$ CARGO_TARGET_DIR=~/gb-target scripts/run_all_tests.sh   (exit 0, about 9 minutes)
...
unit: gba_cli                           16       0       0        0
jsmolka_screens                          2       0       0        0
unit: gba_core                         186       0       0        0
...
ppu_effects                              6       0       0        0
ppu_objects                              8       0       0        0
ppu_render                               8       0       0        0
...
TOTAL                                  623       0       0        2
```
Full table in [../ACCURACY.md](../ACCURACY.md); every Game Boy row is identical to the G6 gate (590 -> 623 is
exactly the 33 new GBA tests).
