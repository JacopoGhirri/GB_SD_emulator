# Accuracy scoreboard

Produced by `scripts/run_all_tests.sh` (run in WSL Ubuntu, rustc 1.100.0, Game Boy test ROMs v7.0 and the pinned GBA test ROMs present) on 2026-11-28 (GBA phase G11: save states; 10 min 58 s).
A "passed" test in a *recorded* sweep (Mooneye CGB, `cgb_sound`, `dmg_sound`, `acceptance/ppu`) means the recorded
results did not change; the per-ROM detail is under the table. SKIPPED counts tests that skipped for a missing ROM:
the two skips are the deliberate missing-ROM tests in `harness_smoke` (Game Boy) and `gba_harness` (GBA).
The Game Boy rows are unchanged since phase G1 (which added 9 `gb_sdl` unit tests); the rows from `unit: gba_cli` down to `saves` are the GBA work (G7 added `ppu_objects`, `ppu_effects` and 19 unit tests; G8 added `gba_local`, the owner's local GBA replays, 5 `gba_core` and 8 `gb_sdl` unit tests; G9 added `audio_fifo`, `audio_determinism`, the GBA `wav` test, 38 `gba_core` and 1 `gb_sdl` unit tests, and dropped 1 `gba_cli` test with the "not implemented until phase" refusal; G10 added `rtc`, 16 `gba_core` and 6 `gb_sdl` unit tests; G11 added the GBA `save_state` row (22 tests, 58 s) and a
third `gba_local` test, the owner GBA ROM 1 save-state check (34 s); the two rows named `save_state` are the Game Boy one
(18) and the GBA one (22)).

```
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
unit: gb_sdl                            99       0       0        0
unit: gba_cli                           15       0       0        0
jsmolka_screens                          2       0       0        0
wav                                      2       0       0        0
unit: gba_core                         245       0       0        0
audio_determinism                        2       0       0        0
audio_fifo                               4       0       0        0
bios_swi                                 9       0       0        0
cpu_behaviour                            9       0       0        0
dma                                      2       0       0        0
fuzzarm                                  5       0       0        0
gba_harness                              6       0       0        1
gba_local                                3       0       0        0
irq_timers                               3       0       0        0
jsmolka_bios                             1       0       0        0
jsmolka_cpu                              2       0       0        0
jsmolka_memory                           1       0       0        0
jsmolka_save                             4       0       0        0
ppu_effects                              6       0       0        0
ppu_objects                              8       0       0        0
ppu_render                               8       0       0        0
ppu_timing                               3       0       0        0
rtc                                      5       0       0        0
save_state                              22       0       0        0
saves                                    6       0       0        0
doc-tests gb_core                        0       0       0        0
doc-tests gba_core                       0       0       0        0
TOTAL                                  734       0       0        2

per-ROM summaries printed by the sweeps:
  mem_timing
  mem_timing
  02-len ctr: PASS (status 0x00, 3944448 instructions)
  03-trigger: PASS (status 0x00, 7016448 instructions)
  04-sweep: PASS (status 0x00, 536576 instructions)
  05-sweep details: PASS (status 0x00, 524288 instructions)
  06-overflow on trigger: PASS (status 0x00, 401408 instructions)
  07-len sweep period sync: PASS (status 0x00, 270336 instructions)
  08-len ctr during power: PASS (status 0x00, 593920 instructions)
  09-wave read while on: PASS (status 0x00, 290816 instructions)
  10-wave trigger while on: FAIL (status 0x01, 1970176 instructions)  [known: DMG wave-RAM corruption on retrigger: needs a different first-sample delay than 09/12 allow]
  11-regs after power: PASS (status 0x00, 323584 instructions)
  12-wave write while on: PASS (status 0x00, 1961984 instructions)
  mooneye-test-suite/acceptance/bits: 3 passed, 0 failed
  mooneye-test-suite/acceptance/interrupts: 1 passed, 0 failed
  mooneye-test-suite/acceptance/oam_dma: 3 passed, 0 failed
  mooneye-test-suite/acceptance/timer: 13 passed, 0 failed
  CGB-SUMMARY: 66 passed, 13 failed
  mooneye-test-suite/emulator-only/mbc1: 13 passed, 0 failed
  mooneye-test-suite/emulator-only/mbc5: 8 passed, 0 failed
  test approved_replays_match ... owner_gb_1: 4 hashes match after 48789 frames
  owner_gb_1.run2: 6 hashes match after 80740 frames
  test a_state_saved_mid_replay_and_loaded_into_a_fresh_console_matches_approved_hashes ... owner_gba_1.state: 5 hashes match after loading a state saved at frame 3800 + 5000 steps (835392 bytes, 33.7 s)
  test approved_replays_match ... owner_gba_2: 8 hashes match after 11600 frames (35.7 s)
  owner_gba_1: 8 hashes match after 7600 frames (36.4 s)

```

## Game Boy Advance (phases G2-G7: CPU, memory map, I/O, interrupts, timers, DMA, BIOS, backup memory, PPU)
| Suite | Result | Notes |
|---|---|---|
| jsmolka `arm.gba` | **pass** (r12 = 0 at the idle loop, 22,886 instructions) | gated, `jsmolka_cpu` |
| jsmolka `thumb.gba` | **pass** (r7 = 0 at the idle loop, 22,946 instructions) | gated, `jsmolka_cpu` |
| jsmolka `memory.gba` | **pass** (r12 = 0 at the idle loop, 22,538 instructions; mirrors, 8-bit video writes) | gated, `jsmolka_memory` |
| jsmolka `bios.gba` | **pass** (r12 = 0, 45,939 instructions). Was recorded at test 3 until the PPU raised VBlank IRQs (G6) | gated, `jsmolka_bios` |
| jsmolka `ppu/hello`, `stripes`, `shades` | **pass**: screen equals the owner-approved reference (2026-11-27) | gated, `jsmolka_screens` (gba-cli `--compare`, with must-fail controls) |
| jsmolka CPU/memory/BIOS/save ROMs, screen | **pass**: all show the approved "All tests passed" screen | gated, `jsmolka_screens` |
| Hand-assembled BG scenes (mode 3 fill, mode 4 gradient + frame select, text BG 4/8 bpp with flips, palette bank, scroll and a 512-wide map, affine identity / 2x / wrap, mode 5 frames and backdrop, priority, forced blank) | **pass** (pixel assertions) | gated, `ppu_render` |
| Hand-assembled sprite scenes (every shape and size, flips, 8 bpp, 1D vs 2D mapping, affine rotate 90 and zoom 2 with and without double size, priority ties and OBJ vs BG, bitmap-mode tile limit, semi-transparent and OBJ-window objects) | **pass** (pixel assertions) | gated, `ppu_objects` |
| Hand-assembled effect scenes (WIN0, OBJ window, alpha blend of two flat colours, semi-transparent OBJ, brighten/darken with a window disabling effects, mosaic 4 on a BG and an object) | **pass** (pixel assertions) | gated, `ppu_effects` |
| Hand-assembled LCD timing (VBlank / HBlank / VCount IRQs per frame, LYC changed mid-frame, HBlank DMA on 160 lines, frame length) | **pass** | gated, `ppu_timing` |
| Hand-assembled BIOS latch (tests 1-4 of `bios.asm` with a timer IRQ) | **pass** (0xE129F000, 0xE3A02004, 0xE25EF004, 0xE55EC002) | gated, `bios_swi` |
| Hand-assembled SWIs (Div ARM/Thumb, CpuSet, IntrWait incl. nested SWI, Halt, SoftReset, warnings) | **pass** | gated, `bios_swi` |
| Hand-assembled DMA (immediate DMA3 = 32 cycles before the next instruction; end IRQ) | **pass** | gated, `dma` |
| Hand-assembled IRQ / HALT / WAITCNT | **pass** (WAITCNT loop 261 / 181 cycles as derived from GBATEK) | gated, `irq_timers` |
| jsmolka `save/none.gba` | **pass** (r12 = 0, 22,509 instructions; no chip reads 0xFF) | gated, `jsmolka_save` |
| jsmolka `save/sram.gba` | **pass** (r12 = 0, 22,529 instructions; mirrors, 8-bit bus width rules) | gated, `jsmolka_save` |
| jsmolka `save/flash64.gba` | **pass** (r12 = 0, 1,760,343 instructions; program, chip and sector erase) | gated, `jsmolka_save` |
| jsmolka `save/flash128.gba` | **pass** (r12 = 0, 1,760,347 instructions; plus bank switching) | gated, `jsmolka_save` |
| Hand-assembled EEPROM 512 B / 8 KiB (DMA3 write, ready poll, read back) and save round trips for every chip | **pass** (no EEPROM ROM exists in the jsmolka suite) | gated, `saves` |
| FuzzARM `ARM_DataProcessing.gba` | **pass** ("End of testing", 10,000 tests) | recorded, `fuzzarm` |
| FuzzARM `ARM_Any.gba` | **pass** | recorded |
| FuzzARM `THUMB_DataProcessing.gba` | **pass** | recorded |
| FuzzARM `THUMB_Any.gba` | **pass** | recorded |
| FuzzARM `FuzzARM.gba` (mixed) | **pass** | recorded |
| Hand-assembled sound ROMs (FIFO ramp via DMA1, timer select, FIFO reset, PSG pitch) | **pass** (every pop on time over 8200 pops; 1048.6 Hz within 1 %) | gated, `audio_fifo` |
| Audio determinism (two programs, owner GBA ROM 1 when present) | **pass** (bit-identical; drain points do not matter) | gated, `audio_determinism` |
| Save states: three hand-assembled stress programs at awkward moments, dense scans, damaged/foreign/fuzzed states; owner GBA ROM 1 state mid-replay | **pass** (22 tests; 67 of 68 loader fields caught by the sensitivity check, the 68th cannot differ; owner GBA ROM 1: 5 approved hashes after the load) | gated, `save_state`, `gba_local` |

Not yet run (later phases): jsmolka `nes` (G8; it already shows "All tests passed" headlessly, unrecorded); mGBA
`video` and `nba-emu/hw-test` (need a devkitARM build; G12 candidates).
**Sprite / window choices (G7, for G12 triage):** a window with X1 > X2 (or Y1 > Y2) ends at the screen edge as
GBATEK says, where mGBA and NanoBoyAdvance wrap around; OBJ mosaic blocks are aligned to the screen; the per-line
sprite render-cycle budget is not modelled; blending drops fractions. Details: [log/gba-07.md](log/gba-07.md).
**PPU simplification (G6, for G12 triage):** each visible line is drawn in one go at the start of its HBlank (cycle
1006) from the registers and memory as they are then. Changes made in the middle of a line's drawing time are not
seen; changes made by HBlank DMA or an HBlank IRQ apply from the next line (what per-line effects need). The HBlank
IRQ fires on all 228 lines (GBATEK contradicts itself here). CPU stalls from PPU memory access are not modelled.
Power-on BGxPA/PD = 0x100 (mGBA behaviour, GBATEK silent). Details: [log/gba-06.md](log/gba-06.md).
Known CPU simplifications, none caught by any suite so far: the C flag after multiplies is left unchanged
(GBATEK: "destroyed" on ARMv4, value undocumented); reading the SPSR in User/System returns the CPSR;
condition code 0xF never executes. Details: [log/gba-02.md](log/gba-02.md).
G3 timing constants not yet checked by any timing ROM (G12): IRQ latency 0, timer start delay 0, prescaler phase
relative to the timer start; the prefetch buffer is not modelled. Details: [log/gba-03.md](log/gba-03.md).
G4 choices not yet checked by any ROM (G12): DMA start delay (2I charged before the first unit), DMA latch for sources
below EWRAM, immediate + repeat treated as one-shot; HLE SWI cycle costs are rough constants; ArcTan/ArcTan2 use our
own integer routine (within 2 units of atan, not bit-exact with the BIOS). Details: [log/gba-04.md](log/gba-04.md).
G5 choices not checked against hardware: Flash erase/program and EEPROM writes complete instantly (software polls and
sees "done" at once); reported Flash IDs are Panasonic 1B32h (64 KiB) and Sanyo 1362h (128 KiB); EEPROM save-file bit
order is the common MSB-first layout; an EEPROM with no DMA and no save file assumes 8 KiB. Details:
[log/gba-05.md](log/gba-05.md).
G9 sound choices (GBATEK silent, not checked against hardware): FIFO underrun repeats the last sample, a full FIFO
drops writes, PSG writes are ignored while the master enable is off, PSG output is centred and there is no high-pass
filter or PWM-resolution emulation; the mixer runs on a 64-cycle grid. Details: [log/gba-09.md](log/gba-09.md).

## Known failures
- Not in the table because the recorded tests treat them as expected (counts copied from PROGRESS.md except CGB-SUMMARY and dmg_sound 10, which the run above printed; the 13 DMG root ROMs and the AGE ROMs are not run by the script yet): 13 Mooneye ROMs on CGB (`CGB-SUMMARY: 66 passed, 13 failed`),
  6 of 12 Mooneye `acceptance/ppu` on DMG, 13 non-gated DMG `acceptance/` root ROMs, `dmg_sound` 10, `cgb_sound` 5 of 12, AGE `spsw-*` (6 ROMs).

## Triage (by impact on real games)
Impact is my judgement from what each ROM tests, not measured against a game list. Owner-played so far: owner GB ROM 1, owner GB ROM 2 (DMG) and owner GBC ROM 1 (CGB): no visible problems.

| Failure | Impact | Decision |
|---|---|---|
| Mooneye `jp/call/ret/add_sp/ld_hl_sp_e/reti` timing (9 ROMs, DMG and CGB) | Low for games, but one root cause: the order of internal-delay M-cycles versus bus accesses inside these instructions. Matters only when a game reads a timer or PPU register in the middle of such an instruction. | Left. Candidate for a later accuracy phase: one fix likely clears all 9. |
| Mooneye `halt_ime0_*`, `di_timing-GS`, `halt_ime1_timing2-GS` (DMG) | Low: HALT/EI edge timing. | Left. |
| Mooneye `ppu` `intr_2_mode0_timing_sprites`, `hblank_ly_scx_timing`, `lcdon_*`, `stat_lyc_onoff`, `vblank_stat_intr` | Medium in theory (mode-3 length depends on SCX and sprites; games with mid-line raster effects), none seen in the games played. Needs a pixel-FIFO PPU. | Left: deep work, owner declined (2026-11-16). |
| `dmg_sound` 10 (wave retrigger corruption) | Very low: games do not rely on it. | Left. |
| `cgb_sound` 08, 09, 10, 11, 12 | Low: CGB length-counter/NR41 power-off and wave-RAM access rules; owner GBC ROM 1's audio was judged fine on desktop and Deck. | Left. |
| AGE `speed-switch/spsw-*` (6 ROMs) | Low: exact DIV/TIMA/PPU phase across a speed switch; owner GBC ROM 1 switches speed without visible effect. | Left. |
| Mooneye `unused_hwio-C` (fails at FF68 in DMG-compat mode) | Very low. | Left. |
| DMG-compat palettes on CGB (`mbc3-tester-cgb`, `rtc3test-*-cgb` references not run) | Only for a DMG-only ROM forced onto `--model cgb`: the frontend and CLI choose the model from the header, so a DMG game runs in DMG mode with the normal DMG renderer. No real game is affected. | Not fixed. Real DMG palettes arrive with task B7 (selectable palettes), which is the user-visible version of this. |
| CGB DMG-compat register values (`boot_regs-cgb` table for all titles) | Very low. | Left. |

Net: no accuracy fix is justified by a game the owner plays, so task A2 makes no code change.
