# Phase G4 — DMA and the high-level BIOS

## Goal
The four DMA channels with their timing modes, and the BIOS system calls (SWI) implemented in Rust, so that real
programs can start, decompress data, wait for interrupts and do maths. jsmolka's `bios.gba` passes.

## Prerequisites
Phase G3 gate met. Read GBATEK: "GBA DMA Transfers", "BIOS Functions" (every sub-page: Reset, Halt, Div, Sqrt,
ArcTan, CpuSet, CpuFastSet, BgAffineSet, ObjAffineSet, BitUnPack, LZ77, Huffman, RL, filters, sound functions),
"BIOS RAM Usage". Read `bios/bios.asm` to see exactly which calls and edge cases the ROM checks.

## Orientation (from memory; **verify**)
- DMA registers per channel: SAD, DAD, CNT_L (count; 0 means the maximum: 0x4000 for channels 0-2, 0x10000 for
  channel 3), CNT_H: destination control (increment / decrement / fixed / increment+reload), source control
  (increment / decrement / fixed), repeat, 16 or 32-bit unit, start timing (immediate / VBlank / HBlank / special),
  IRQ on completion, enable. Address widths differ per channel (channel 0 cannot read from or write to the
  cartridge; masks of 27 vs 28 bits). Channel 0 has the highest priority; a higher-priority channel that triggers
  during a lower one's transfer takes over. The CPU is stalled while a DMA runs. First transfer unit is a
  non-sequential access, the rest sequential; there is a start-up delay of a couple of cycles.
- Special timing: DMA1/DMA2 refill the sound FIFOs (phase G9); DMA3 video capture is out of scope. HBlank DMA
  triggers only on the visible lines. Repeat mode re-arms for the next trigger and reloads the destination if
  "increment+reload". A DMA that reads from an invalid or protected source returns the last value on the bus.
- BIOS: SWI numbers 0x00 SoftReset, 01 RegisterRamReset, 02 Halt, 03 Stop, 04 IntrWait, 05 VBlankIntrWait,
  06 Div, 07 DivArm, 08 Sqrt, 09 ArcTan, 0A ArcTan2, 0B CpuSet, 0C CpuFastSet, 0D GetBiosChecksum, 0E BgAffineSet,
  0F ObjAffineSet, 10 BitUnPack, 11/12 LZ77UnComp (WRAM / VRAM variants), 13 HuffUnComp, 14/15 RLUnComp,
  16/17/18 diff unfilter, 19 SoundBias, 1A-1E sound driver, 1F MidiKey2Freq, 25 MultiBoot (verify the full table).
  The Thumb SWI carries its number in the low byte of the instruction, the ARM SWI in the low 24 bits (the BIOS
  uses the top byte of that); get the extraction right for both.

## Tasks
1. **DMA** (`dma.rs`): registers with masks, enable/trigger logic, per-unit stepping that makes real bus accesses
   (so wait states and ROM sequentiality apply), priorities and pre-emption, repeat, reload, IRQ, the latch of the
   last transferred value, address control rules (including the "prohibited" source control). Triggers `on_vblank()`
   and `on_hblank()` are called by the PPU in G6; until then a `TEST-ONLY` call from tests.
   Unit tests: every address-control combination, count 0, 16/32-bit alignment, channel-0 address limits, repeat,
   channel pre-emption, DMA into IO registers.
2. **SWI dispatch**: the CPU's SWI path, when running with `Bios::Hle`, calls `bios::swi(cpu, bus, number)` which
   performs the service in Rust and returns (charging a plausible cycle cost: SWI entry/exit plus per-item cost;
   record in a comment that real BIOS timing is not reproduced, `STAND-IN(phase 12)`). With `Bios::Image` the SWI
   runs the real vector instead.
3. **Implement SWI 0x00-0x19, 0x1F fully**, each with unit tests that include the documented edge cases: Div by
   zero and `i32::MIN / -1`, results in R0/R1/R3, Sqrt rounding, ArcTan/ArcTan2 tables, CpuSet fill vs copy and
   16/32-bit, CpuFastSet length rounding, LZ77 header checks, the WRAM-versus-VRAM 16-bit write variants, Huffman,
   RL, BitUnPack, filters, BgAffineSet/ObjAffineSet fixed-point output. Registers that the real BIOS leaves
   modified (R0-R3 and some others) are part of the contract: follow the docs.
4. **IntrWait / VBlankIntrWait / Halt / Stop** using the BIOS flag word and the interrupt dispatcher stub from G3
   (the documented interplay between the dispatcher's flag update, IME and `IntrWait`'s discard-old-flags
   argument). Test with hand-assembled ROMs and a timer interrupt.
5. **SoftReset / RegisterRamReset**: implement per docs (clearing IWRAM bytes preserved by the BIOS, return flag).
6. **Sound driver calls 0x1A-0x1E, 0x20-0x2A, MultiBoot 0x25**: do **not** implement now. They log a one-time
   warning `unimplemented SWI 0xNN` through `Gba::take_warnings()` (a small list the CLI and frontend print at exit;
   built now because it is the most useful triage tool in G8) and return. `STAND-IN(phase 8)`: G8 implements the
   ones the owner's games call.
7. **Test ROMs**: jsmolka `bios.gba` passes; `arm`, `thumb`, `memory` still pass. If the ROM checks values that only
   a real BIOS produces (read protection, last-fetched-opcode values), implement the documented behaviour in the
   stub; if impossible under HLE, record the exact failing test number, the reason, and mark that test group a
   known failure (do not fake it).
8. **State**: DMA channels (including in-flight transfer position and latch) and BIOS runtime flags are saved and
   loaded and join the round-trip test.
9. Docs line, `docs/log/gba-04.md`, checklist, `PROGRESS.md`.

## Known pitfalls
- DMA must not run "instantly": it consumes bus cycles and delays the CPU; an immediate DMA started by a CPU write
  begins after the documented delay.
- Source/dest increment with 16-bit vs 32-bit units and the "decrement" rules differ per direction.
- `Div` clobbers registers in a documented way that games (and jsmolka) rely on.
- LZ77 writing to VRAM must use 16-bit stores (an 8-bit store to VRAM does not work the way it does for WRAM).
- Do not special-case a game's call pattern. If a call is missing, implement the service.

## Gate (definition of done)
- [x] jsmolka `bios.gba` passes (or its failing groups are listed, each with reason, and approved by the owner).
  Tests 1-2 pass; test 3 needs the VBlank IRQ of phase G6 (test 4 then does not run): recorded r12 = 3,
  owner-approved 2026-11-27; all four latch values proven with a timer IRQ. (`docs/log/gba-04.md`, "jsmolka bios.gba")
- [x] DMA and SWI unit tests, hand-assembled interrupt/IntrWait tests pass; earlier ROM gates still pass.
  (`tests/dma.rs`, `tests/bios_swi.rs`, unit tests; log: "Tests added", mutation checks)
- [x] `STAND-IN(phase 4)` grep is empty; later-phase tags are listed in PROGRESS.md. (log: "Stand-ins after G4")
- [x] fmt, clippy, scoreboard green, Game Boy totals unchanged; docs, log, checklist, tag `gba-phase-4-done`.

## Out of scope
Sound-driver SWIs, multiboot, sound FIFO DMA, video-capture DMA, any PPU behaviour.
