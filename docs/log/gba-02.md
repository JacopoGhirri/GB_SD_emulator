# Phase G2 evidence log: ARM7TDMI CPU

Commands run in WSL on 2026-11-27 (`CARGO_TARGET_DIR=~/gb-target`, rustc 1.100.0). Real output, trimmed.

## What was built
- `crates/gba-core/src/cpu/`: `registers.rs` (modes, banking, CPSR/SPSR), `alu.rs` (barrel shifter, 16 ALU ops,
  multiply cycle count), `arm.rs`, `thumb.rs` (all 19 formats), `mod.rs` (pipeline, fetch timing, exceptions,
  shared load/store and block-transfer helpers), `tests.rs` (cycle counts).
- `bus.rs` (regions, mirrors, `access_cost`, `tick`, `idle`), `bios.rs` (HLE vector stub, post-boot state),
  `state.rs` (copied from `gb-core`, magic `GBAS`). `Gba::step`/`run_frame`/`cpu_snapshot` are real.
- `gba-cli run`: `--frames`, `--max-instructions`, `--trace FILE`, `--expect-reg rN=VALUE`.
- Tests: `cpu_behaviour.rs` (hand-assembled ROMs), `jsmolka_cpu.rs`, `fuzzarm.rs`; harness `run_until_idle`.
- Fetch script: the jsmolka section sources (`arm/*.asm`, `thumb/*.asm`) and FuzzARM's README and runner `.asm`
  (read only), same pins, new SHA-256 values computed on first download today.

## Hardware facts checked in GBATEK (local copy of problemkaputt.de/gbatek.htm, 2026-11-27)
Verified by reading the text: access-time table (BIOS/IWRAM/IO/OAM 1/1/1, EWRAM 3/3/6, palette/VRAM 1/1/2, ROM
5/5/8, SRAM 5), WAITCNT layout and power-on value 0, 32-bit ROM access = N+S, SP_svc/SP_irq/SP_usr, BIOS IRQ handler
shape, DISPSTAT VBlank lines 160-226, H-Blank flag after 1006 cycles, exception vectors and entry actions, return
addresses (SWI PC+4 / Thumb PC+2), the instruction cycle table, the multiply `m` rule (signed vs unsigned), the
LDM/STM empty-list and base-in-list rules for ARMv4, LDR/SWP rotation, LDRH/LDRSH misalignment on ARMv4,
`LDR PC`/`LDM PC`/`POP {PC}` leave T unchanged, MSR cannot change T and User mode writes only flags, R15 = PC+12
for register shifts and stored Rd, undefined instruction timing 2S+1I+1N, Thumb BX R15 alignment.

**Unverified (our choices, commented in the code):** the post-boot values of R0-R12 (zero) and of CPSR (System, I=F=0);
the C flag after MUL/MLA/long multiplies (GBATEK: "destroyed"; we leave it unchanged); MRS of SPSR in User/System
(returns CPSR); `MOVS PC`/`LDM ^` without an SPSR (CPSR unchanged); condition 0xF (never); illegal mode bits (User
bank, no SPSR); the stored PC of a Thumb empty-list STMIA. "Code fetch after a data access is non-sequential" is the
mGBA/NanoBoyAdvance behaviour; GBATEK's table gives the same total but books the N on the load's row.
Access order: perform the access, then tick (no timing ROM yet to run an experiment matrix against).

## Verdict mechanism (G0 left it open)
Register + idle loop, no `TEST-ONLY` renderer. `m_vsync` needs DISPSTAT bit 0 to toggle: a `STAND-IN(phase 6)`
cycle-derived VCOUNT/DISPSTAT in `bus.rs`. The harness stops at the first unconditional branch-to-self. Check that
this is the `idle:` label and nothing earlier (python over the ROM bytes):
```
arm/arm.gba 8824 ['0xeb000024', '0xe8bd1fff', '0xeafffffe', '0xe92d4003']
 self-branches at ['0x1ec4']
thumb/thumb.gba 3680 ['0xeb000024', '0xe8bd1fff', '0xeafffffe', '0xe92d4003']
 self-branches at ['0xaac']
```
The only self-branch in each ROM, preceded by `ldmfd sp!, {r0-r12}` (the end of `m_test_eval`).

## jsmolka arm / thumb
```
$ cargo test -p gba-core --test jsmolka_cpu -- --nocapture
jsmolka/arm/arm.gba: idle loop at 08001EC4 after 22886 instructions, 244778 cycles, r12 = 0
test gba_jsmolka_arm ... ok
jsmolka/thumb/thumb.gba: idle loop at 08000AAC after 22946 instructions, 244785 cycles, r7 = 0
test gba_jsmolka_thumb ... ok
```
Both passed on the first complete run. **Mutation check** (LSR #32 carry forced to 0 in `alu.rs`, then restored):
```
jsmolka/thumb/thumb.gba: idle loop at 08000AAC after 22224 instructions, 241932 cycles, r7 = 58
jsmolka/arm/arm.gba: idle loop at 08001EC4 after 22189 instructions, 241918 cycles, r12 = 156
```
(156 is in `arm/shifts.asm`, 58 in `thumb/shifts.asm`), so the verdict can fail.

## gba-cli
```
$ gba-cli run arm.gba --frames 300 --expect-reg r12=0
...
Ran:          22886 instructions, 244778 cycles, stopped at PC 08001EC4
PASS: r12 = 0x0 at the idle loop
exit=0
$ gba-cli run thumb.gba --frames 300 --expect-reg r7=0
Ran:          22946 instructions, 244785 cycles, stopped at PC 08000AAC
PASS: r7 = 0x0 at the idle loop
exit=0
$ must-fail: arm.gba --expect-reg r12=1
FAIL: r12 = 0x0 (0) at the idle loop, wanted 0x1
exit=1
$ must-fail: stopped before the idle loop (--max-instructions 1000)
Ran:          1000 instructions, 8512 cycles, stopped at PC 08001678
FAIL: never reached the idle loop (r12 = 0x0, wanted 0x0)
exit=1
$ trace of the first 5 instructions (R00..R15 CPSR state opcode; R15 = executing address)
00000000 ... 00000000 03007F00 00000000 08000000 0000001F ARM EA00002E
00000000 ... 00000000 03007F00 00000000 080000C0 0000001F ARM EB000780
00000000 ... 00000000 03007F00 080000C4 08001EC8 0000001F ARM E92D4003
00000000 ... 00000000 03007EF4 080000C4 08001ECC 0000001F ARM E3A00004
00000004 ... 00000000 03007EF4 080000C4 08001ED0 0000001F ARM E3800B01
$ --expect-reg without a limit
--trace and --expect-reg need a limit: --frames N or --max-instructions N
exit=1
$ --bios (phase G4)
--bios is not implemented until phase G4
exit=2
```

## FuzzARM (recorded, not gated)
Verdict from the pinned `asm/run_tests.asm`: pass = "End of testing" then `b mainloop`; first failure = a report at
EWRAM `0x02000000` (word 0 `'AAAA'`/`'TTTT'`) and an endless wait for a key. No renderer needed.
```
$ cargo test -p gba-core --test fuzzarm -- --nocapture
fuzzarm/FuzzARM.gba: End of testing after 29582294 instructions
fuzzarm/ARM_Any.gba: End of testing after 29539096 instructions
fuzzarm/ARM_DataProcessing.gba: End of testing after 29565745 instructions
fuzzarm/THUMB_Any.gba: End of testing after 29623933 instructions
fuzzarm/THUMB_DataProcessing.gba: End of testing after 29656531 instructions
test result: ok. 5 passed; 0 failed; ... finished in 1.71s
```
| ROM | Result |
|---|---|
| ARM_DataProcessing | pass |
| ARM_Any | pass |
| THUMB_DataProcessing | pass |
| THUMB_Any | pass |
| FuzzARM (mixed) | pass |

All pass, so no failure hypotheses are needed. **Mutation check** (ADC ignores its carry-in, then restored): all five
ROMs report a failure, decoded from EWRAM, e.g.
```
fuzzarm/ARM_Any.gba: FAIL ARM 'adc asr' in r0=00006D43 r1=58AB19A5 r2=0000000D cpsr=60000000 | got r3=0002C558 r4=0003329B cpsr=00000000 | expected r3=0002C558 r4=0003329C cpsr=00000000
fuzzarm/THUMB_DataProcessing.gba: FAIL THUMB 'adc lsl' in r0=000E2113 r1=C95759E9 r2=0000001F cpsr=70000000 | got r3=80000000 r4=800E2113 cpsr=80000000 | expected r3=80000000 r4=800E2114 cpsr=80000000
```

## Unit and behaviour tests
- `unit: gba_core` 49: registers/banking 9, shifter and ALU reference 5 (every op x 64 dense operands x 64 x 4 flag
  sets x 2 shifter carries; register shifts 0-40, 63-65, 96, 128, 255 against a bit-by-bit reference), bus 7
  (costs, WAITCNT, mirrors, VBlank stand-in, KEYINPUT, state), BIOS 2, `cpu::tests` 9 (7 cycle-count tests, IRQ entry,
  CPU state round trip), state 2, lib 2, and the 13 G0 cartridge tests.
- Cycle counts that emerge (IWRAM code, N = S = 1) match GBATEK's table for: DP, DP shift-by-register, DP Rd=PC, LDR,
  LDR PC, STR, LDM/STM n=3, MUL/MLA/MULL/MLAL for m = 1..4, SWP, B, SWI, undefined, condition false, Thumb BL, Thumb
  register shift, Thumb LDR, PUSH/POP, Thumb MUL, Thumb B; plus one ROM-code test of S/N fetch costs.
  (One expected value in the first draft was wrong, PUSH n=3 = (n-1)S+2N = 4 not 3; the test was fixed, not the code.)
- `cpu_behaviour` 9: LDM base in list, STM base first/not first, empty list (PC stored, base +0x40), misaligned
  LDR/LDRH/LDRSH, R15 as +8/+12, BX to Thumb, SWI return in ARM and Thumb, Thumb POP {PC} stays Thumb, and a
  must-fail control (a loop that never idles is reported as a hang).
- `unit: gba_cli` 9 (+1: `--expect-reg` parsing; the G2 options are no longer "unsupported").

## Scoreboard (scripts/run_all_tests.sh, full table in docs/ACCURACY.md)
```
unit: gb_sdl                            84       0       0        0
unit: gba_cli                            9       0       0        0
unit: gba_core                          49       0       0        0
cpu_behaviour                            9       0       0        0
fuzzarm                                  5       0       0        0
gba_harness                              6       0       0        1
jsmolka_cpu                              2       0       0        0
doc-tests gb_core                        0       0       0        0
doc-tests gba_core                       0       0       0        0
TOTAL                                  426       0       0        2

full log: target/run_all_tests.log (cargo exit 0)
```
Game Boy rows identical to the G1 run (gb_core 164, gb_sdl 84, all ROM suites unchanged); the 2 skips are the
deliberate missing-ROM tests. `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings`
clean; `scripts/check_docs.sh`: "all relative markdown links resolve (37 files checked)".

## Stand-ins after G2
`grep -rn "STAND-IN\|TEST-ONLY" crates/` shows no `STAND-IN(phase 2)` and no `TEST-ONLY`. Remaining, by phase:
- phase 3: `bus.rs` open bus / I/O behaviour / byte writes to video memory; `Bus::tick` has no event horizon yet;
  KEYINPUT read in the bus.
- phase 4: BIOS SWI/undefined vectors just return; BIOS open-bus reads; `Bios::Image` warns and uses HLE.
- phase 5: SRAM region reads 0xFF; save data API.
- phase 6: cycle-derived VCOUNT/DISPSTAT; `run_frame` frame boundary; framebuffer.
- phase 9: audio. phase 11: whole-machine save states (`StateError::Unsupported`).

## Process notes
- The CPU was written as a whole and committed once (`531d77f`) rather than one commit per instruction group as the
  phase file suggested: both ROMs passed on the first run, so there were no per-group failures to record.
- Bash heredocs containing `'` broke when run through the Windows shell wrapper; edit scripts were written to files.
