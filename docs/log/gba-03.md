# Phase G3 evidence log: memory map, I/O, interrupts, timers, wait states

Commands run in WSL on 2026-11-27 (`CARGO_TARGET_DIR=~/gb-target`, rustc 1.100.0). Real output, trimmed.

## What was built
- `bus.rs`: `decode(addr)` is the one place that maps an address to region + mirrored offset (bus width via
  `Region::bus_bits`); every read goes through `peek16`, every write through `poke8`/`store16`. Open bus = last
  fetched opcode (Thumb: halfword in both halves), fed by the new `Bus::fetch16/fetch32` that `Cpu::prefetch`/`jump`
  call. BIOS read protection with a fetch latch. ROM past its end = `(addr / 2) & 0xFFFF`. 8-bit writes: palette and
  BG VRAM duplicate the byte, OBJ VRAM and OAM ignore it; BG/OBJ boundary 0x10000 or 0x14000 (DISPCNT mode 3-5).
  `access_cost`: EWRAM waits from MEMCNT (0x4000800, mirrored every 64 KiB), ROM forced N at each 128 KiB block.
  Event horizon in `tick` with the invariants documented in the module comment.
- `io.rs`: 100 named rows (address, name, size, readable, read mask, write mask, power-on value), one per register
  of GBATEK's GBA I/O map; `half_table()` gives the bus a per-halfword view. Byte, halfword and word accesses compose
  at halfword granularity (word = two halves, low first).
- `interrupts.rs` (IE, IF write-1-to-clear, IME; `pending` for HALT wake, `irq_line` for the CPU;
  `IRQ_LATENCY_CYCLES` in one place), `keypad.rs` (KEYINPUT active low, KEYCNT OR/AND IRQ), HALTCNT halt/stop.
- `timer.rs`: lazy timers (counter computed from the cycle count, overflow scheduled on the horizon), cascade,
  reload, IRQ; a per-cycle `ReferenceTimers` model (`cfg(test)`, `TEST-ONLY`).
- `Gba::step`: halted CPU wakes on `IE & IF` or skips to the next event / scanline boundary; IRQ taken when
  `irq_line` and CPSR.I = 0. `bios::post_boot_io`: POSTFLG = 1, SOUNDBIAS = 0x200.
- State (`save_state`/`load_state`) for I/O storage, MEMCNT, interrupts, keypad, timers, power state, open bus, BIOS
  latch; `next_event` is recomputed on load.
- Tests: `jsmolka_memory.rs`, `irq_timers.rs` (hand-assembled), unit tests in every new module; `check()` moved
  from `jsmolka_cpu.rs` into `tests/common/mod.rs` as `check_jsmolka`.

## Hardware facts checked in GBATEK (local copy, 2026-11-27)
Verified by reading the text: the I/O map (every row, incl. 0x4000800 mirrored every 64 KiB and "no other I/O
mirrors"); open-bus rules ("Reading from Unused Memory", "Reading from Unused or Write-Only I/O Ports"); BIOS read
protection and the documented latch addresses ([0xDC+8] after boot, [0x134+8] during IRQ, [0x13C+8] after); ROM past
the end (`Address/2 AND FFFFh`); mirrors of EWRAM/IWRAM/palette/VRAM (64K+32K+32K)/OAM; 8-bit video writes (and the
bitmap-mode boundary 0x14000); WAITCNT layout, power-on 0, bit 15 read-only; 128 KiB forced-N rule; MEMCNT layout,
reset 0x0D000020, EWRAM waits = 15 - field (0x0D -> 3/3/6, 0x0E -> 2/2/4); POSTFLG set to 1 by the BIOS; HALTCNT bit 7
stop; halt resumes on `IE AND IF` (IME not mentioned); IE/IF/IME bit layouts and IF write-1-to-clear; KEYINPUT/KEYCNT
layouts and OR/AND conditions; timer register semantics (reload only on write, live counter on read, reload on
0->1 start and overflow, 32-bit write uses the new reload); SOUNDBIAS default 0x200; DMA/LCD/sound bit tables for
the masks. **BIOS IRQ handler:** GBATEK's listing (0x18 `b 128h`; 0x128 `stmfd`, `mov r0,#4000000h`, `add lr,pc,0`,
`ldr pc,[r0,-4]`, `ldmfd`, `subs pc,lr,4`) has no other side effects; the BIOS flags at 0x03007FF8 are written by the
*user* handler for IntrWait. Our stub already had exactly this shape at the same addresses; unchanged.

**Unverified (our choices, commented in the code):** `IRQ_LATENCY_CYCLES = 0`; `TIMER_START_DELAY = 0`; prescaler
phase relative to the timer start (not a free-running divider); a running timer whose prescaler/cascade changes keeps
its value and restarts its phase; KEYCNT evaluated on change (edge vs level not documented) and AND with no keys
selected never fires; unreadable I/O half reads 0 when the *upper* half is readable (GBATEK states the lower-half
case); MEMCNT wait field 15 (hardware lockup) treated as 14; serial register masks (full, link cable is a non-goal);
the sound/LCD/DMA masks are from the GBATEK bit tables but untested until their phases; post-BIOS I/O values other
than POSTFLG/SOUNDBIAS (zero). Stop mode = halt plus a one-time warning.

## jsmolka memory.gba
Before G3 (G2 code, `f8ec40d`, built in a temporary worktree):
```
$ gba-cli run memory/memory.gba --frames 300 --expect-reg r12=0
Ran:          22159 instructions, 241913 cycles, stopped at PC 080004C8
FAIL: r12 = 0x32 (50) at the idle loop, wanted 0x0
```
(50 = `t050` in `video_strb.asm`: a byte store to OAM must be ignored; G2 stored it. Tests 1-8, the mirrors,
already passed.) After G3:
```
$ cargo test -p gba-core --test jsmolka_memory -- --nocapture
jsmolka/memory/memory.gba: idle loop at 080004C8 after 22538 instructions, 244765 cycles, r12 = 0
test result: ok. 1 passed; 0 failed; ...
$ gba-cli run memory/memory.gba --frames 300 --expect-reg r12=0
Ran:          22538 instructions, 244765 cycles, stopped at PC 080004C8
PASS: r12 = 0x0 at the idle loop
exit=0
$ gba-cli run arm/arm.gba --frames 300 --expect-reg r12=0
Ran:          22886 instructions, 244778 cycles, stopped at PC 08001EC4
PASS: r12 = 0x0 at the idle loop
exit=0
$ gba-cli run thumb/thumb.gba --frames 300 --expect-reg r7=0
Ran:          22946 instructions, 244785 cycles, stopped at PC 08000AAC
PASS: r7 = 0x0 at the idle loop
$ must-fail: memory.gba --expect-reg r12=1
FAIL: r12 = 0x0 (0) at the idle loop, wanted 0x1
exit=1
```
`arm`/`thumb` instruction and cycle counts are identical to G2.

**Mutation check 1** (BG VRAM byte write stores the byte without duplication, then restored with `git checkout`):
```
jsmolka/memory/memory.gba: idle loop at 080004C8 after 22167 instructions, 241902 cycles, r12 = 52
assertion `left == right` failed: jsmolka/memory/memory.gba: failed test 52 (see the section .asm files)
```
The plan predicted 53; the ROM explains 52. jsmolka's `text_init` sets DISPCNT to mode 4, and `t052` ("ignore VRAM
byte stores in non-bitmap modes") switches mode with `bic r2, r1, 3`, which leaves mode 4. So its store to 0x6010010
is a *bitmap-mode BG* store, and only the duplication makes the read-back differ from 2. t050 (OAM) and t051 (OBJ
VRAM at 0x14000) do not involve duplication, so t052 is the first test to notice (t053 would too). Correct hardware
behaviour passes t052 either way; recorded so nobody is surprised by its number.

## Event horizon vs per-cycle reference
`lib.rs::event_horizon_matches_the_per_cycle_reference` runs one hand-assembled program twice: normal (lazy timers,
`tick` jumps to `next_event`, HALT skips to the next event) and reference (`tick` steps one cycle at a time with
`ReferenceTimers`, which keeps explicit prescaler counters; HALT idles 1 cycle per step). The program sets up timer 0
(F/1, IRQ), timer 1 (cascade, IRQ), timer 2 (F/64, IRQ, re-prescaled F/64 <-> F/256 while running every 16
iterations), installs a user IRQ handler that ORs IF into r10 and acknowledges, stores live TM0/TM2 counter reads to
EWRAM 200 times, and HALTs every 16 iterations. Asserts: identical CPU snapshot, 800 bytes of EWRAM, total cycles;
handler ran, timer 1 and 2 IRQs seen, HALT skipped time in the fast mode. Plus
`timer::tests::lazy_and_reference_agree_on_random_programs` (3000 random register writes at random times, counters and
IF compared after every step).

**Mutation check 2** (the `reschedule()` after a TMxCNT_H write removed, then restored):
```
thread 'tests::event_horizon_matches_the_per_cycle_reference' panicked at crates/gba-core/src/lib.rs:359:9:
test result: FAILED. 0 passed; 1 failed; ...
```
(the timers never fire, so the program never finishes: the first assertion, "program finished", fails).

## Hand-assembled ROM tests (`tests/irq_timers.rs`)
```
test timer_overflow_irq_runs_the_user_handler_and_returns ... ok
test halt_wakes_on_ie_and_if_with_ime_off_without_running_a_handler ... ok
test waitcnt_changes_the_cycles_a_rom_loop_takes ... ok
```
- IRQ: handler ran once, in IRQ mode with I set; back in System mode with CPSR.I clear, SP_usr 0x03007F00, IF acked.
- HALT with IME = 0: wakes when timer 0 overflows (counter = 0xFF00 + the cycles of the instruction run in the waking
  step: woken at the overflow cycle exactly), at most 2 halted steps (the skip goes straight to the event), IF still
  set, no handler. A first draft asserted the counter was exactly 0xFF00 and failed with 0xFF08: the waking `step()`
  also executes the next instruction (8 cycles); the test was wrong, not the code.
- WAITCNT: the loop measured **261** cycles at WAITCNT 0 and **181** at 0x4317, exactly the values derived in the
  test comment from GBATEK's N/S wait states (1 + 10N + 30S word fetches), on the first run.

## Unit tests
`unit: gba_core` 49 -> 82: io 2 (table sorted/aligned/non-overlapping, half-table merges), interrupts 4, keypad 5,
timer 10 (each prescaler, counter at overflow-1 / overflow / reload, reload write, stop/restart, prescaler change
mid-count, cascade chain, same-cycle overflows in timer order, timer 0 ignores cascade, lazy-vs-reference random
programs, state mid-count), bus 18 (decode/mirrors, costs incl. 128 KiB forced N, WAITCNT incl. read-only bit 15,
MEMCNT + 64 KiB mirror, video byte writes in both DISPCNT modes, ROM past end, open bus ARM/Thumb, BIOS protection,
I/O read rules (write-only word = open bus, write-only half next to readable = 0, reserved bits), byte/word
composition, IE/IF/IME incl. byte-wide IF ack, HALTCNT/POSTFLG, keypad IRQ, timer registers on the horizon, state
round trip incl. a running timer and halt), lib +1 (horizon equivalence).

## Scoreboard (scripts/run_all_tests.sh, full table in docs/ACCURACY.md)
```
$ CARGO_TARGET_DIR=~/gb-target scripts/run_all_tests.sh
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
unit: gba_cli                            9       0       0        0
unit: gba_core                          82       0       0        0
cpu_behaviour                            9       0       0        0
fuzzarm                                  5       0       0        0
gba_harness                              6       0       0        1
irq_timers                               3       0       0        0
jsmolka_cpu                              2       0       0        0
jsmolka_memory                           1       0       0        0
doc-tests gb_core                        0       0       0        0
doc-tests gba_core                       0       0       0        0
TOTAL                                  463       0       0        2

full log: target/run_all_tests.log (cargo exit 0)
```
Game Boy rows identical to the G2 gate (gb_core 164, gb_sdl 84, every ROM suite and its per-ROM summary unchanged);
GBA +37 (`unit: gba_core` 49 -> 82, `irq_timers` 3, `jsmolka_memory` 1). The 2 skips are the deliberate
missing-ROM tests. `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings` clean;
`scripts/check_docs.sh`: "all relative markdown links resolve (39 files checked)".

## Stand-ins after G3
`grep -rn "STAND-IN(phase 3)" crates/` is empty. Remaining, by phase (`grep -rn "STAND-IN\|TEST-ONLY" crates/`):
- phase 4: SWI/undefined vectors just return; initial BIOS latch value (HLE never runs BIOS code); `Bios::Image`
  falls back to HLE; DMA registers are plain storage.
- phase 5: SRAM region reads 0xFF; save data API.
- phase 6: cycle-derived VCOUNT/DISPSTAT; `run_frame` boundary; framebuffer; LCD registers plain storage.
- phase 9: audio; sound registers plain storage (masks in `io.rs`).
- phase 11: whole-machine save states.
- phase 12: open-bus per-region Thumb variants; prefetch buffer (WAITCNT bit 14 stored, no effect); MEMCNT bits 0/5.
- `TEST-ONLY` (permanent, `cfg(test)`): `timer::ReferenceTimers` and the bus reference mode; they exist to check the
  horizon and are not stand-ins for later work.

## Process notes
- The plan listed separate commits for the memory map, for interrupts/keypad/HALT and for timers. They landed as one
  code commit (`7a71564`) because the I/O dispatch in `bus.rs` ties all of them together (IE/IF/IME, KEYCNT and TMxCNT
  writes are routed in the same function) and splitting would have needed throwaway intermediate versions; the
  hand-assembled ROM tests are a separate commit (`4b39692`).
- One bug found while writing unit tests: a BIOS fetch checked read protection with the *previous* fetch's PC, so
  the first fetch into the BIOS saw the latch. Fixed by setting "PC in BIOS" before the fetch reads (covered by
  `bus::tests::bios_is_read_protected_outside_the_bios`).
