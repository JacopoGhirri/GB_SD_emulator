# Phase G2 — CPU: ARM7TDMI (ARM and Thumb), cycle-accounted

## Goal
A complete ARM7TDMI interpreter whose timing **emerges from the bus accesses it makes** (CLAUDE.md 4.2), correct
enough that jsmolka's `arm` and `thumb` ROMs report success and FuzzARM's random tests agree.

## Prerequisites
Phase G1 gate met. Read GBATEK: "ARM CPU Overview", "ARM CPU Register Set", "ARM CPU Flags & Condition Field",
"ARM CPU Instruction Set" (every sub-page), "THUMB Instruction Set", "ARM CPU Instruction Cycle Times", "ARM
CPU Exceptions". Also the verdict convention recorded in G0 task 1 and the G0 note on how G2 gets its verdict.

## Orientation (from memory; **verify each in GBATEK before relying on it**)
- ARMv4T. 16 registers visible; modes User, FIQ, IRQ, Supervisor, Abort, Undefined, System. Banked: R8-R12 (FIQ),
  R13/R14 (every privileged mode; User and System share), SPSR (every mode except User/System). CPSR: N Z C V in
  bits 31-28, I bit 7, F bit 6, T bit 5, mode in bits 4-0. Illegal mode bits are a hazard: reject or document.
- Pipeline visible to software: a read of R15 gives the instruction address + 8 in ARM state and + 4 in Thumb; with
  a register-specified shift in a data-processing op it is + 12.
- ARM instruction groups: branch / BL / BX; data processing (16 ops, immediate-rotate or shifted-register
  operand, S bit; logical ops take the carry from the shifter; `Rd = R15` with S copies SPSR to CPSR); MRS / MSR
  (User mode may only write the flags); MUL / MLA; UMULL / UMLAL / SMULL / SMLAL; single transfer LDR/STR/LDRB/STRB
  (pre/post index, writeback, immediate or shifted-register offset; a misaligned LDR rotates the word); halfword
  and signed transfers LDRH/STRH/LDRSB/LDRSH (misaligned halfword and signed-halfword quirks); block transfer
  LDM/STM (4 addressing modes, S bit, writeback, empty list, base register in the list); SWP / SWPB; SWI; undefined.
  Coprocessor instructions are undefined on the GBA. Condition code 0b1111 is reserved.
- Shifter special cases: LSL by 0 keeps the carry; LSL/LSR by 32 and above; immediate LSR #0 means 32, ASR #0 means
  32, ROR #0 means RRX; register shifts use only the low byte of Rs.
- Thumb: 19 formats (shifts, add/sub, imm ALU, register ALU, hi-register ops and BX, PC-relative load,
  register-offset and sign-extended transfers, immediate-offset transfers, halfword, SP-relative, load address,
  add to SP, PUSH/POP with LR/PC, multiple transfer, conditional branch, SWI, branch, and the two-halfword long
  BL). Thumb ALU always sets flags.
- Exceptions: vectors 0x00 reset, 0x04 undefined, 0x08 SWI, 0x0C prefetch abort, 0x10 data abort, 0x18 IRQ, 0x1C
  FIQ. Entry: SPSR_mode = CPSR, LR_mode = return address (differs per exception and per state), switch mode,
  set I (and F for reset/FIQ), clear T, jump to the vector.
- Cycle classes: S (sequential), N (non-sequential), I (internal), C (coprocessor, unused). Typical costs from the
  GBATEK table (verify, then unit-test a sample): data processing 1S (+1I for a register-specified shift; +1S+1N
  when R15 is the destination); LDR 1S+1N+1I (+1S+1N when it loads R15); STR 2N; LDM nS+1N+1I; STM (n-1)S+2N;
  MUL 1S+mI where m = 1..4 depends on the magnitude of the multiplier operand (MLA +1I); long multiplies 1S+(m+1)I
  (+1I when accumulating); SWP 1S+2N+1I; branch 2S+1N; SWI 2S+1N.

## Tasks
1. **Registers, modes, CPSR/SPSR banking**: `cpu/registers.rs`. Unit-test mode switches, banking (write in one
   mode, read in another), and the T bit.
2. **Bus skeleton for the CPU** (`bus.rs`): flat regions (BIOS stub, EWRAM, IWRAM, ROM, minimal IO as plain
   storage) with `read8/16/32` / `write8/16/32` that return the **cost in cycles** from
   `Bus::access_cost(addr, width, kind)` using the power-on `WAITCNT` values, and call `tick(cost)`. Memory-map
   details, mirrors and open bus come in phase G3: mark the shortcuts `STAND-IN(phase 3)`. Costs to start from
   (verify): BIOS, IWRAM, IO, palette 1 cycle for any width; EWRAM 3 wait states on a 16-bit bus (3 cycles for 8/16
   bit, 6 for 32); VRAM 16-bit bus (1 cycle for 8/16, 2 for 32); ROM WS0 non-sequential 4 cycles, sequential 2 (a
   32-bit access is N+S or S+S as two halfword accesses); SRAM 8-bit bus (about 5).
3. **Barrel shifter and ALU** (`cpu/alu.rs`): flags for all 16 ops including carry-from-shifter rules. Test
   exhaustively against a slow, obviously-correct reference for every operation over a dense operand set (the Game
   Boy ALU test covered 256x256x2 and found nothing wrong because it existed).
4. **ARM decode and execute**, group by group, one commit per group (branches; data processing; PSR transfer;
   multiply; long multiply; single transfer; halfword transfer; block transfer; swap; SWI/undefined). Decode with a
   `match` on bit fields and helpers (CLAUDE.md 4.3). Every internal cycle is an explicit `bus.idle(n)`.
5. **Thumb decode and execute**, format by format, reusing the ARM ALU and transfer helpers.
6. **Exceptions**: SWI, undefined, IRQ entry (`Cpu::irq()` callable by phase G3), and the return paths (`SUBS PC,
   LR,#4`, `MOVS PC,LR`, `LDM ... ^`). In this phase SWI and undefined jump to the vector in the BIOS stub
   (`STAND-IN(phase 4)`); the real service comes later.
7. **Trace tool**: `gba-cli --trace out.log` writes one line per executed instruction:
   `R00..R15 CPSR  [ARM|THUMB]  opcode`. There is no trusted external log for the GBA (CLAUDE.md 8.2), so the
   trace is for your own debugging and for diffing two builds of this emulator (e.g. before/after a refactor).
8. **Verdict for the test ROMs**, per the G0 decision: `--expect-reg rN=VALUE` if the source leaves the result in
   a register; otherwise build a **`TEST-ONLY` mode-4 renderer** in `gba-cli` (reads DISPCNT mode and frame bit,
   VRAM bytes, palette RAM; about 30 lines) so `--compare` against an approved "all tests passed" PNG works. If
   the ROMs poll `VCOUNT`/`DISPSTAT`, add a `TEST-ONLY` free-running `VCOUNT = (cycles / 1232) % 228` stub that
   phase G6 deletes (the Game Boy project did exactly this with LY and it worked). Log what you built and why.
9. **Test ROM tests**: `tests/jsmolka_cpu.rs` runs `arm.gba` and `thumb.gba` (skip when absent) with a frame or
   instruction budget generous enough that a hang is distinguishable from a fail (print PC and instruction count at
   timeout). First attempt each ROM as soon as its group exists: the ROM reports the first failing test number,
   and the `.asm` shows exactly what that test checks.
10. **FuzzARM**: run the five ROMs; the report is on screen (mode 4) and, per its README, in an eWRAM block whose
    address the README does not give: find it in the generator source or the ROM, or use the TEST-ONLY renderer to
    detect "End of testing". Record per-ROM results. They are **recorded, not gated**, unless all pass.
11. **Hand-assembled tests** using `RomBuilder`: one tiny program per awkward behaviour you implemented (LDM with
    base in list, empty-list LDM/STM, unaligned LDR/LDRH/LDRSH, `Rd = PC` forms, BX state switch, SWI return,
    register-shift reading PC), with expected register values written down independently in the test.
12. **State**: `cpu` and `bus` RAM implement `save_state` / `load_state` (copy `gb-core/src/state.rs` as
    `gba-core/src/state.rs`, adapt the magic to `GBAS`). A round-trip unit test per component.
13. Docs line and log (`docs/log/gba-02.md`): real output of both ROM runs, FuzzARM table, unit-test totals.

## Known pitfalls
- R15 reads in the middle of block transfers and stores (`STR PC`, `STM` with PC) store address + 12 (verify).
- `LDR PC` and `LDM {..PC}` reload the pipeline (extra S+N cycles); Thumb `POP {PC}` ignores bit 0 of the loaded
  value (stays Thumb) while `BX` and ARM `LDR PC` / `MOV PC` interworking rules differ on ARMv4T: check each.
- `MSR` with the mode field changing registers' banks mid-instruction; `SUBS PC` copying SPSR in User/System mode
  is unpredictable: pick the documented behaviour or "no SPSR, do nothing" and comment which.
- The multiply cycle count depends on the multiplier operand, not the multiplicand.
- Do not add a cycle table: cycles come from `bus` accesses and `idle`. A table is allowed only inside a **test**
  that cross-checks the emerged count.

## Gate (definition of done)
Met 2026-11-27; evidence in [docs/log/gba-02.md](../log/gba-02.md).
- [x] jsmolka `arm.gba` and `thumb.gba` report success under the verdict method decided in G0, in an automated test.
      (`jsmolka_cpu`: r12 = 0 / r7 = 0 at the idle loop; mutation check makes both fail.)
- [x] ALU/shifter reference tests, banking tests, hand-assembled behaviour tests all pass.
- [x] FuzzARM results recorded in the log and `docs/ACCURACY.md`; any failing ROM has a one-paragraph hypothesis.
      (All five pass; none fail.)
- [x] Instruction cycle costs for a documented sample of each class match the GBATEK table (unit tests).
      (`cpu/tests.rs`.)
- [x] `grep -rn "STAND-IN(phase 2)\|TEST-ONLY" crates/` shows only items scheduled for later phases, each listed in
      PROGRESS.md. (No phase-2 stand-in, no TEST-ONLY.)
- [x] `fmt`, `clippy -D warnings`, full `run_all_tests.sh` green, Game Boy totals unchanged. (426 passed, 0 failed.)
- [x] Docs, log, checklist, `PROGRESS.md`, local tag `gba-phase-2-done`.

## Out of scope
Full memory map, open bus, IO registers, interrupts sources, timers, DMA, BIOS services, PPU, audio.
