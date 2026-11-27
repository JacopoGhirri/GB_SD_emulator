# Phase G4 evidence log: DMA and the high-level BIOS

Commands run in WSL on 2026-11-27 (`CARGO_TARGET_DIR=~/gb-target`, rustc 1.100.0). Real output, trimmed.
Plan: `C:\Users\jacop\.claude\plans\gba-g4-plan.md` (outside the repository), reviewed by the coordinator; the owner
answered its open questions on 2026-11-27 (recorded below).

## What was built
- `dma.rs`: the four channels. SAD/DAD/CNT_L stay write-only storage in the bus; a CNT_H write goes to
  `Dma::write_control`, which copies them into the internal registers on the 0 -> 1 enable edge (count 0 = 0x4000,
  or 0x10000 on DMA3; addresses aligned to the unit). Address control (inc / dec / fixed / inc+reload), repeat with
  count (and destination) reload, IRQ at the end, enable bit cleared without repeat. Timings: immediate starts at
  once; VBlank/HBlank wait for `Bus::dma_on_vblank`/`dma_on_hblank` (public hooks for the PPU, `STAND-IN(phase 6)`);
  special: DMA0 never, DMA1/2 FIFO `STAND-IN(phase 9)`, DMA3 video capture warns once and never starts.
- `Bus::run_dma`: `Gba::step` runs active channels before HALT handling and the IRQ check, so the CPU and interrupts
  wait (also when halted). Each unit is a real timed bus read and write (N for the first unit of a burst, S after),
  plus 2I (4I if both ends are in the GamePak) at the start of a transfer; each unit picks the highest-priority
  active channel, which gives pre-emption. Sources below 0x02000000 read the DMA latch. State saved.
- `bios.rs` + `bios/{swi,math,memory,decompress,reset}.rs`: the CPU's SWI path (ARM: comment bits 16-23, Thumb: the
  comment byte) enters Supervisor mode as the exception does but, with the HLE BIOS, calls `bios::hle_swi` instead
  of fetching the vector; the service ends by jumping to our `movs pc, lr` at 0x188. IntrWait/VBlankIntrWait are a
  23-word hand-assembled ARM loop at 0x200 in our image (saves SPSR/regs on the svc stack, System mode, check flags
  and halt with IRQs masked, one-instruction IRQ window, clear the awaited flags, return through 0x188), so the user
  handler runs inside the SWI as on hardware and no Rust state survives between steps.
- The four latch words are data in our image: 0xE129F000 at 0xE4, 0xE55EC002 at 0x144, 0xE3A02004 at 0x190; the
  fourth, 0xE25EF004 at 0x13C, is our IRQ handler's own `subs pc, lr, #4` (a `const` assert checks they are equal).
  `bios::set_boot_latch` sets the latch from the image word at 0xE4 after the boot jump and after SoftReset.
- Undefined instructions: the vector still returns (`movs pc, lr`); the CPU warns once with the address.
- `Bios::Image`: a 16 KiB image is mapped and run for real (SWI/IRQ/undefined through its vectors); the machine still
  starts in the post-BIOS state. Any other size warns and falls back to the HLE BIOS.
- `.gitignore`: the `bios/` rule (for BIOS dumps) also matched our source directory `crates/gba-core/src/bios/`;
  a negation line re-includes it (it holds our Rust code only).

## Owner decisions (2026-11-27, relayed by the coordinator)
1. **jsmolka `bios.gba` test 3 waived until G6 (owner-approved).** Test 3 needs a VBlank interrupt, which only the
   PPU's timing state machine (phase G6) raises. Recorded verdict r12 = 3, asserted exactly by `jsmolka_bios.rs`
   (fails if it changes either way); the timer-interrupt copy of tests 1-4 proves all four latch values now. G6 must
   flip the expectation to 0 (TODO in PROGRESS.md; the constant carries `STAND-IN(phase 6)`).
2. **Latch words approved (owner).** Named constants cite GBATEK "Unpredictable Things" / "Reading from BIOS Memory"
   and jsmolka's MIT `bios.asm`; the `bios.rs` module doc states that no other word comes from a real BIOS.
3. **Div by zero (coordinator):** r0 = -1 if the numerator is negative else 1, r1 = numerator, r3 = 1, one warning;
   commented "hardware loops forever; unverified".
4. **No BIOS dump:** `Bios::Image` is tested with a synthetic image only.

## Hardware facts checked in GBATEK (local copy)
Verified by reading the text: "GBA DMA Transfers" (register layout, 27/28-bit address masks per channel, count 0 =
max, address-control and timing encodings, repeat/reload rules, internal registers copied on enable, enable
auto-clear, priority DMA0 > 3 with lower channels paused, CPU paused, cost 2N+2(n-1)S+xI with x = 2 or 4, "wait 2
clock cycles after enable", FIFO 4 words, video capture lines 2-162); "BIOS Function Summary" (numbers 00h-2Ah,
2Bh+ crash; ARM uses the upper 8 bits of the comment; SVC stack holds SPSR, R11, R12, R14, then System mode);
Div/DivArm/Sqrt/ArcTan/ArcTan2 register contracts and the -1234/10 example; Bg/ObjAffineSet layouts (upper 8 bits
of the angle); BitUnPack, Diff8/16, Huffman (tree format, "Huff" example), LZ77 (disp=0 caution for the Vram
variant), RL; CpuSet/CpuFastSet (bits, rounding up to 8 words, rejection of BIOS sources); Halt, Stop, IntrWait
(IME forced, r0 discard semantics, flags at 3007FF8 cleared on return), VBlankIntrWait (r0 = r1 = 1);
SoftReset (cleared area, registers, flag at 3007FFA, ROM/EWRAM entry); RegisterRamReset (bits, last 200h bytes of
IWRAM kept, DISPCNT = 0080h); GetBiosChecksum = BAAE187Fh; SoundBias (0 or 200h, upper bits kept); "BIOS RAM
Usage"; BIOS read-protection latch addresses; undefined/FIQ handler locked unless the header unlocks debugging.

**Unverified (our choices, commented "unverified" in the code):** DMA 2I/4I charged once before the first unit (also
standing for the start delay); immediate DMA starts at the next instruction boundary; a resumed (pre-empted)
transfer restarts with an N access and no extra I; immediate + repeat is one-shot; source control 3 = increment;
internal addresses aligned to the unit on load and wrapping as u32; DMA reads below 0x02000000 return the DMA latch,
one latch for the DMA unit; DMA does not change the CPU open bus. Div by zero values; `i32::MIN / -1` wraps;
registers not documented as results are left unchanged; ArcTan/ArcTan2 by our own integer CORDIC (within 2 units
of atan over all inputs, not bit-exact with the BIOS polynomial); ArcTan returns the 16-bit value zero-extended;
sine table round(sin(2pi k/256) * 16384); affine rounding (arithmetic shift) and the 20/8-byte source strides;
MidiKey2Freq formula (reference behaviour) in fixed point; Huffman symbols packed from bit 0; the decompression
type nibble is not checked; CpuSet rejection boundary (start or last byte below 0x4000); RegisterRamReset bit 7 =
every writable non-SIO, non-sound register except POSTFLG/HALTCNT, SIO reset sets RCNT = 0x8000; SoundBias set at
once (no ramp); the locked undefined handler returns to the next instruction; BIOS SWI cycle costs
(`STAND-IN(phase 12)`: 20 cycles overhead, 50 per maths call, 30 per affine item).

## jsmolka bios.gba
Before G4 (G3 code): `FAIL: r12 = 0x1 (1)` at 22145 instructions (latch started at 0). After G4:
```
$ gba-cli run bios/bios.gba --frames 300 --expect-reg r12=3
Ran:          45564 instructions, 522945 cycles, stopped at PC 080003C0
PASS: r12 = 0x3 at the idle loop
exit=0
$ gba-cli run bios/bios.gba --frames 300 --expect-reg r12=0
Ran:          45564 instructions, 522945 cycles, stopped at PC 080003C0
FAIL: r12 = 0x3 (3) at the idle loop, wanted 0x0
exit=1
$ cargo test -p gba-core --test jsmolka_bios -- --nocapture
jsmolka/bios/bios.gba: idle loop at 080003C0 after 45564 instructions, 522945 cycles, r12 = 3
test result: ok. 1 passed; 0 failed; ...
```
Tests 1 and 2 pass; test 3 fails because no VBlank interrupt exists before G6 (its handler never runs); test 4 does
not run. Instructions and cycles roughly doubled (241,922 -> 522,945 cycles) because test 3 first waits for a whole
VBlank period (`m_vsync`) before it can fail. The same four checks with a timer interrupt
(`bios_swi::bios_latch_values_after_boot_swi_and_during_and_after_an_irq`) pass: 0xE129F000 after boot, 0xE3A02004
after the SWI, 0xE25EF004 inside the IRQ, 0xE55EC002 after it.

Earlier ROM gates, unchanged to the instruction and cycle:
```
$ gba-cli run arm/arm.gba --frames 300 --expect-reg r12=0
Ran:          22886 instructions, 244778 cycles, stopped at PC 08001EC4
PASS: r12 = 0x0 at the idle loop
$ gba-cli run thumb/thumb.gba --frames 300 --expect-reg r7=0
Ran:          22946 instructions, 244785 cycles, stopped at PC 08000AAC
PASS: r7 = 0x0 at the idle loop
$ gba-cli run memory/memory.gba --frames 300 --expect-reg r12=0
Ran:          22538 instructions, 244765 cycles, stopped at PC 080004C8
PASS: r12 = 0x0 at the idle loop
```
FuzzARM: the five ROMs pass (`fuzzarm` row, 5 passed).

## Tests added
- `unit: gba_core` 82 -> 128: `dma` 9 (count 0, register lookup, every address-control pair at both widths,
  triggers, repeat with and without reload, immediate+repeat one-shot, enable cancel / no reload while enabled,
  special timings, state incl. corrupt values); `bus` +6 (DMA3 ROM -> IWRAM cost 2 + 9 + 3x7 = 32 cycles from
  GBATEK's formula, 16-bit copy with IRQ and alignment, DMA0 masked source reads the DMA latch, DMA into the timer
  registers, HBlank repeat + pre-emption of DMA3 by DMA0, state round trip mid-transfer); `bios::math` 8 (Div edges,
  Sqrt exhaustive to 200,000 + random + edges, CORDIC and sine tables against their definitions, ArcTan within 2
  units over every 7th input, ArcTan2 quadrants and 256 angles, affine matrices and start point, MidiKey2Freq);
  `bios::memory` 4; `bios::decompress` 6 (LZ77 round trip both variants via a test-only encoder, LZ77 disp=0 works
  in Wram and fails in Vram as GBATEK says, RL round trip, GBATEK's "Huff" example, 4-bit Huffman packing, Diff8/16);
  `bios::reset` 2; `bios::swi` 7 (checksum, DivArm + one div-by-zero warning, BgAffineSet 0 and 90 degrees,
  ObjAffineSet OAM stride, SoundBias upper bits, MidiKey2Freq, Halt/Stop); `bios` 2 (image words, IntrWait branch
  targets); `lib` +2 (VBlankIntrWait with a hand-raised VBlank IRQ, `Bios::Image` synthetic vector + wrong-size
  fallback).
- `dma` 2 hand-assembled ROMs: the step after the `str` that enables an immediate DMA3 is the DMA (32 cycles), the
  CPU waits, and the next load sees the copy; the end-of-transfer IRQ goes through the BIOS handler.
- `bios_swi` 9 hand-assembled ROMs: Div from ARM (`swi 0x060000`) and Thumb (`swi 6`); CpuSet from ROM; IntrWait with
  a timer IRQ (halts, handler runs inside, flag cleared, IME = 1, mode/registers/stack restored); the same with a SWI
  called from the IRQ handler; IntrWait(0) with the flag set returns without halting; Halt; the four latch values;
  SoftReset into EWRAM; unimplemented/invalid SWIs warn once each.
- `jsmolka_bios` 1 (recorded verdict). Changed: `cpu_behaviour` SWI test uses SWI 0Dh (SWI 0 is now SoftReset) and
  the CPU timing test checks the SWI exception with the real-BIOS path.

First-run failures, fixed: the IntrWait `bne` offset was computed from the wrong index (caught by the branch-target
unit test before any ROM ran); the MidiKey2Freq test had the octave direction backwards (the formula divides by
2^((180 - key)/12), so lower keys give lower values; the test was wrong); the nested-SWI IntrWait test saw the timer
fire again after the SWI returned (a test artefact; the handler now stops the timer).

## Mutation checks (each change applied, the test run, then `git checkout`)
```
=== mutation: latch word at 0x190 removed
jsmolka/bios/bios.gba: idle loop at 080003C0 after 22141 instructions, 242047 cycles, r12 = 2
  left: 2   right: 3          (gba_jsmolka_bios_recorded FAILED)
=== mutation: Dma::load_state drops remaining
thread 'bus::tests::dma_state_round_trip_mid_transfer' panicked at crates/gba-core/src/bus.rs:1460:56
=== mutation: Div returns r1 and r3 swapped
  left: 123   right: -4       (div_from_arm_and_thumb_uses_the_right_comment_bits FAILED)
=== mutation: IntrWait does not restore SPSR_svc
  left: 18   right: 31        (intr_wait_survives_a_swi_called_from_the_irq_handler FAILED: returned in IRQ mode)
=== mutation: repeat ignored (one-shot always)
  left: Idle   right: Armed   (hblank_dma_repeats_and_higher_priority_preempts FAILED)
```
The recorded bios.gba test also proves it is not an "anything goes" assertion: with the latch word gone the verdict
moves to 2 and the test fails.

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
unit: gba_core                         128       0       0        0
bios_swi                                 9       0       0        0
cpu_behaviour                            9       0       0        0
dma                                      2       0       0        0
fuzzarm                                  5       0       0        0
gba_harness                              6       0       0        1
irq_timers                               3       0       0        0
jsmolka_bios                             1       0       0        0
jsmolka_cpu                              2       0       0        0
jsmolka_memory                           1       0       0        0
doc-tests gb_core                        0       0       0        0
doc-tests gba_core                       0       0       0        0
TOTAL                                  521       0       0        2

full log: target/run_all_tests.log (cargo exit 0)
```
Game Boy rows identical to the G3 gate (gb_core 164, gb_sdl 84, every ROM suite and its per-ROM summary unchanged:
`CGB-SUMMARY: 66 passed, 13 failed`, `dmg_sound` 10 the known failure, owner GB replays 4 + 6 hashes). GBA +58
(`unit: gba_core` 82 -> 128, `bios_swi` 9, `dma` 2, `jsmolka_bios` 1). The 2 skips are the deliberate missing-ROM
tests. `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings` clean;
`scripts/check_docs.sh`: "all relative markdown links resolve (40 files checked)".

## Stand-ins after G4
`grep -rn "STAND-IN(phase 4)" crates/` is empty. New tags: phase 6 (`Bus::dma_on_vblank`/`dma_on_hblank` callers;
`jsmolka_bios.rs` recorded verdict), phase 8 (unimplemented SWIs 1Ah-2Ah), phase 9 (FIFO DMA trigger), phase 12
(SWI cycle costs). Earlier tags unchanged (phase 5, 6, 9, 11, 12; `TEST-ONLY` reference timers).

## Process notes
- The plan listed five commits. The SWI dispatch, the maths/memory/decompression services and `Bios::Image` landed in
  one code commit (`f4588a3`): `swi.rs` dispatches to every service, so a dispatch-only commit would have needed a
  throwaway table, and the `Bios::Image` wiring shares the `Gba::new` change that sets the boot latch. DMA is its own
  commit (`2a71495`).
- One clippy run used a second WSL target directory by mistake; it was deleted afterwards.
