# Phase G12 log: accuracy triage and performance

Evidence for `docs/phases/gba-12-accuracy-performance.md`. Real command output; summaries in `PROGRESS.md`.

## Owner decisions (2026-11-28)
- **Toolchain:** the owner tried to install devkitARM for the mGBA suite. Both routes failed on their machine
  (`apt.devkitpro.org` answered `403 Forbidden` to wget, and the curl and GitHub-.deb variants did not work either).
  Owner: "implement the first workaround you proposed": the prebuilt alyosha-tas ROMs instead. mGBA `suite` and
  `nba-emu/hw-test` (no prebuilt ROMs, both need devkitARM) are **not built**.
- **Accuracy depth:** "Prefetch, time-boxed": triage everything, implement only the Game Pak prefetch buffer, keep it
  only if more ROMs pass and the replays still look right; everything else recorded and left.
- **Deck performance report:** deferred to G13 (the owner checks CPU use and frame drops on the Deck when testing the
  G13 package). The laptop numbers below are the agent's.

## Test ROMs added (task 1)
- **alyosha-tas `gba-tests`** (MIT, a fork of jsmolka's suite; pin `66f5f1d60cd7030b600606886c76f5c821ecaf9d`,
  per-file SHA-256 computed on first download, in `scripts/fetch_gba_test_roms.sh`). 102 ROMs + sources in 12 groups.
  Left out: `unsafe/` (its README: they crash real hardware), `Serial/` (link cable is a non-goal), the four ROMs
  byte-identical to jsmolka's (`memory`, `ppu/hello`, `shades`, `stripes`: same SHA-256), `ppu/stripes_x_offset`
  (screen only; changes BG0HOFS in the middle of line 90 and loops forever, a pixel-FIFO effect out of scope).
- Verdict, read from `lib/macros.inc` and the sources: r12 at `idle: b idle`, 0 = pass. Timing ROMs put the
  measured value (often a timer count) in r12 when it differs, so failure values are counts, not test numbers.
- **jsmolka `nes.gba`** gated (`jsmolka_cpu::gba_jsmolka_nes`): `nes/nes.asm` fetched at the same pin; r12 verdict.
  `nes.gba: idle loop at 06014248 after 51812 instructions, 213015 cycles, r12 = 0`.
- **Recorded sweep** `crates/gba-core/tests/alyosha_sweep.rs`: every ROM's exact outcome (Pass / Fail(r12) / Hang
  within 300 frames), run on all cores (about 1-2 s). Must-fail control: recording `LDM/LDM_ALU.gba` as `Fail(1)`
  made the test fail with `LDM/LDM_ALU.gba: recorded Fail(1), now Pass`.
- Fresh-fetch check: `scripts/fetch_gba_test_roms.sh` into an empty copy of the tree verified all files.

Baseline (before any G12 core change), 22 of 102 pass:
```
alyosha/Bus: 2 passed, 4 failed          alyosha/irq: 1 passed, 15 failed
alyosha/DMA: 1 passed, 8 failed          alyosha/memory: 2 passed, 0 failed
alyosha/Interactions: 0 passed, 16 failed  alyosha/ppu: 3 passed, 5 failed
alyosha/LDM: 8 passed, 0 failed          alyosha/prefetcher: 1 passed, 17 failed
alyosha/root: 1 passed, 0 failed         alyosha/psr: 0 passed, 1 failed
alyosha/fifo_dma: 2 passed, 7 failed     alyosha/timer: 0 passed, 3 failed
                                         alyosha/timing: 1 passed, 4 failed
ALYOSHA-SUMMARY: 22 passed, 80 failed
```

## Experiment tool
`cmps.py` (scratch, not committed): patch a copy of a ROM so each `cmp r0, rM` + `bne fail` keeps going (the `bne`
becomes a no-op), run it with `--trace`, and print got (r0) / expected (rM) for every sub-test. Diffs between
sub-tests of one ROM cancel any constant offset. (It breaks ROMs that use `cmp r0, r1; bne` for loop control, e.g.
`prefetcher_branch_thumb_6`; those values were ignored.)

## Timer start delay matrix (G3's unverified `TIMER_START_DELAY` = 0)
| delay | ROMs passing | ROMs that flip versus 0 |
|---|---|---|
| 0 | 22 | - |
| 1 | 23 | loses `DMA_pause_timing_ROM_to_IWRAM`; gains `IRQ_sub_slow`, `Sprite_Last_VRAM_Access_Free` |
| 2 | 25 | loses `DMA_pause_timing_ROM_to_IWRAM`; gains `DMA_Mode_Change`, `IE`, `bounday_test_1`, `prefetch_enable_2` |
| 3 | 26 | loses `DMA_pause_timing_ROM_to_IWRAM`; gains `Internal_Cycle_DMA_Mul`, `IRQ_sub`, `boundary_1`, `branch_thumb_arm_4`, `prefetch_enable` |

A different set passes at each value: the constant compensates unrelated errors instead of converging. **Kept at 0**
(no evidence for any value); the delay stays unverified.

## Prefetch buffer (task 3), time-boxed experiment
Model in `crates/gba-core/src/prefetch.rs` (README rules plus experiments), wired in `Bus` (`code_fetch_cost`,
`data_access`, `idle`, `branch`). Diffs (ours - hardware) per sub-test; columns are the ROMs `full_thumb` and
`branch_thumb`, then ROMs passing overall:

| Variant | `prefetcher_full_thumb` | `prefetcher_branch_thumb` | pass |
|---|---|---|---|
| no prefetch (G11) | 63 vs 48 on test 1 | 52 vs 41 | 22 |
| v1: README rules, branch flushes, Game Pak data access restarts non-sequential | +3 +3 +8 +2 -1 +2 +2 | +2 +2 +8 +3 +3 +8 +3 +3 +10 | 22 |
| v2: v1 + a branch to the next buffered halfword keeps the buffer | +3 +3 +2 +2 -1 +2 +2 | +2 +2 +2 +3 +3 +2 +3 +3 +2 | 22 |
| v3: v2 + restart after a data access is sequential | +1 +1 +0 +0 -1 +0 +0 | +0 +0 +0 +1 +1 +0 +1 +1 +0 | 28 |
| v4: v3 + a halfword the CPU waited for costs only the wait | -1 x7 | -2 -2 -1 ... -1 | 22 (reverted) |
| v5: v3 + an unstarted halfword is read by the CPU itself (CPU's N/S) | +0 +0 +0 +0 -1 +0 +0 | -1 -1 +0 x7 | 28 |
| **v6 (kept): v5 with the unit's timing for that read (N after a pause)** | +0 +0 +0 +0 -1 +0 +0 | -1 -1 +0 x7 | **28** |

v3 to v6 trade `bounday_test_1`, `boundary_2`, `boundary_4` (now 1-2 cycles fast) for `boundary_1`,
`branch_thumb_2` (21 of 21 sub-tests exact), `branch_thumb_6`; v6 makes the most sub-tests exact and matches the
README's non-sequential restart. Nothing that passed before prefetch was lost. Time box reached: stopped here.
Remaining prefetcher diffs at v6 (unpatched values): `full_arm` +5/+3 on the cases that branch into a full ARM
buffer, `branch_thumb_4` +2, the 128 KiB boundary ROMs -1/-2, `prefetcher_dma` (DMA while the unit runs).

Final sweep (v6, sequential restart, wait-state cache): **28 of 102** (+6: `irq/IE`, `prefetcher_boundary_1`,
`branch_thumb_2`, `branch_thumb_5`, `branch_thumb_6`, `branch_thumb_arm`); 39 outcomes changed in total (6 new
passes, 33 different failure values), all re-recorded in `alyosha_sweep.rs`.

Hand-assembled test (`irq_timers.rs`): the G3 WAITCNT loop now runs at 0x0317 (no prefetch) = 181, as GBATEK derives,
and a new test runs it at 0x4317 = **179**: during the STR's 1-cycle I/O write the bus is free, so the MOV's word
fetch waits 1 + 2 cycles and reads the buffer in 1 (4 instead of 6); every later fetch follows a branch. Before the
prefetch buffer both settings gave 181, so the new test failed before and passes after.

Found while reading `psr/psr.asm` (no code change): tests 1-3 pass, so hardware agrees that MRS SPSR in System mode
returns the CPSR (a G2 "unverified" choice). Test 4 fails: an MSR to a mode with bit 4 clear keeps bit 4 set on
hardware; we store the mode as written. Cheap, but no game does it: left (triage).

## Replays with the prefetch buffer (approved hashes re-recorded after review)
```
frame        old hash          new hash          screen (old | new reviewed side by side)
GBA1  400      ec05f8a6c40aa56b  d5812129149c78be  publisher logo, sparkle at another step
GBA1 1000      99bfe871aa116f41  e6ea1789819604f7  name entry: "AAAA" | "AAAAA" (one more scripted A lands)
GBA1 2200      ffc275e6979a4d7b  unchanged
GBA1 4000      d6cf4c9a3b7a1ff2  e4d174498eadfa0a  bedroom, start menu (name AAAAA)
GBA1 6600      3d9bc1cff7c58734  unchanged
GBA1 6800      92dc970ef5581430  65268a16f67ae8b0  save summary box, "SAVING..."
GBA1 7250      d1388af6f6e4bc55  57b364cc22e0350d  same
GBA1 7600      5207fbde48fc6d0a  425b3855169b4530  "AAAA saved the game." | box already closed
GBA2 2500    e049be3e19a590f3  59cb795023cbef0e  professor "This world is": visually identical
```
The new owner GBA ROM 1 run shows "AAAAA saved the game." at frame 7450 and writes the save (`--save`: 56,686 non-0xFF bytes,
old run 56,684; the name is one letter longer). The game runs faster with prefetch (owner GBA ROM 1 executes 16 % more
instructions in the same 3000 frames: 286,985,283 vs 247,909,408), so fixed-frame inputs land at other moments.
Same scenes; re-hashed at the same frames.

## Performance (task 4): laptop, WSL, release, AMD Ryzen 5 7520U
`gba-cli run <rom> --frames 3000` (intro and title, no input), three runs each:
```
stage                                   owner GBA ROM 1           owner GBA ROM 2
before G12                              12.9-13.0 s = 3.85-3.88x  8.8-9.0 s = 5.60-5.70x
+ prefetch buffer                       17.4 s = 2.87-2.89x  FAIL 10.0 s = 5.01-5.04x
+ text BG drawn per tile                16.4 s = 3.07x            8.7 s = 5.80x
+ WAITCNT decoded once (cache)          15.8 s = 3.18x            8.4-8.5 s = 5.92-5.96x
+ gba-cli snapshot only when needed     14.6-14.8 s = 3.40-3.45x  7.9-8.1 s = 6.21-6.33x
```
Profiling without `perf` (not installed in WSL; would need the owner): a linear fit over both games gave about
37 ns per instruction plus 1.65 ms per frame. Disabling parts in a throw-away build (owner GBA ROM 1, 3000 frames, prefetch
on): full 17.52 s, no line drawing 13.11 s, no drawing and no mixing 12.69 s. So drawing was 25 %, the mixer 2 %,
the CPU and bus the rest. Changes, in the phase file's order:
1. `render_line`: text backgrounds looked up the map entry, BGxCNT and the map size for every pixel; `Ppu::text_line`
   does it once per 8-pixel tile (`text_pixel` stays as the reference and for mosaic). New unit test
   `text_line_matches_text_pixel` compares both over random VRAM, every map size and depth, two char bases and five
   scroll positions.
2. Bus: `GamePakTiming` caches WAITCNT's decoded costs (rebuilt on a WAITCNT write and after a state load; not saved).
3. `gba-cli`: the per-instruction CPU snapshot is taken only for `--trace` / `--expect-reg` (the frontend's
   `run_frame` never took one). Output and hashes unchanged.
Decode tables were not needed. All three are behaviour-neutral: the replay hashes before and after them are the same.

Gameplay (the approved replays, with input) and the frontend:
```
owner_gba_1 replay (gameplay): 7600 frames in 38.59 s = 197 fps = 3.30x real time
owner_gba_2 replay (gameplay): 11600 frames in 26.90 s = 431 fps = 7.22x real time
owner_gba_1 gb-sdl 1200 frames paced: real 20.16 s, user 7.20 s, sys 0.09 s   -> 36 % of one core
owner_gba_2 gb-sdl 1200 frames paced: real 20.10 s, user 4.99 s, sys 0.08 s      -> 25 % of one core
```
(`SDL_VIDEODRIVER=dummy`, `--no-audio`, copies of the ROMs in a scratch folder.) **Gate met: at least 3x real time
headless with the PPU and the APU on**, 3.30x in owner GBA ROM 1 gameplay at the slowest. Deck check: deferred to G13.

## Save states
- `STATE_VERSION` 2 (the bus saves the prefetch buffer): a G11 state is refused as "unsupported save-state version 1".
- The system stress program now sets WAITCNT = 0x4317 like games, so its save points carry prefetch state.
- **Sensitivity check, redone honestly.** A first run reported all six prefetch fields caught, but the one failing
  test was the version test broken by the version bump, not the mutation. After fixing that test: unmutated 22 of
  22 pass; leaving `head`, `count`, `valid`, `active` or `elapsed` at its default fails 2-3 `system_*` tests each;
  **`restart_n` is not caught**: it is true only between the CPU emptying a paused buffer and the unit's next read,
  which practically never spans an instruction boundary where a state is saved (like G11's `dma.last_channel`).
- Test time: the dense scans now make save points in batches and check each batch on all cores (each worker keeps its
  own reused machine): 40 s -> 17 s; the whole GBA `save_state` binary 62 s -> about 30 s. Control: with EWRAM/IWRAM
  not loaded, `eeprom: save point 12 diverged`. (A first version with a channel hung when every worker had failed,
  because the producer blocked on a full channel; replaced by the batch version before anything was committed.)

## STAND-IN tags
`grep -rn "STAND-IN" crates/` now finds only the convention line in `lib.rs`. Prefetch: replaced. MEMCNT bits 0/5,
the per-region Thumb open-bus variants and HLE SWI cycle costs: re-tagged as accepted simplifications, listed in
`docs/ACCURACY.md`.

## Scoreboard (gate run, 2026-11-28)
`cargo fmt --all -- --check`: clean. `cargo clippy --workspace --all-targets -- -D warnings`: clean.
`scripts/run_all_tests.sh`: **748 passed, 0 failed, 2 deliberate skips** (G11: 734; +1 `alyosha_sweep`, +1
`jsmolka_nes`, +1 prefetch test, +11 `gba_core` unit tests). Game Boy rows unchanged. Full table in
`docs/ACCURACY.md`. GBA lines from the run:
```
ALYOSHA-SUMMARY: 28 passed, 74 failed
owner_gba_1.state: 5 hashes match after loading a state saved at frame 3800 + 5000 steps (835407 bytes, 40.2 s)
owner_gba_2: 8 hashes match after 11600 frames (31.4 s)
owner_gba_1: 8 hashes match after 7600 frames (43.1 s)
```
**Test time: 12 min 09 s, target ~10 min not met.** The GBA suites got faster (GBA `save_state` 62.2 s -> 32.6 s,
`gba_local` 81 -> 84 s, the sweep about 1 s), but the Game Boy suites dominate and fluctuate: `doctor_trace` took
85 s in the G12 baseline run, 158 s in the gate run and 117 s alone right after, with no Game Boy change (it reads
large logs from the Windows drive). Carried to G13: keep the Doctor logs (and ROMs) on the Linux file system in WSL,
or measure the scoreboard there; not done here because it changes Game Boy test plumbing.
