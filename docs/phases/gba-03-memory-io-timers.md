# Phase G3 — Memory map, I/O registers, interrupts, timers, wait states

## Goal
The real GBA address space with correct mirroring, access-width behaviour and wait states, a named table of every
I/O register, the interrupt controller, the four timers, the keypad, HALT, and our own tiny BIOS stub image
(vector table and IRQ dispatcher) so interrupts can be exercised before the HLE services exist.

## Prerequisites
Phase G2 gate met. Read GBATEK: "GBA Memory Map", "Memory Control" (WAITCNT), "Unpredictable Things", "GBA System
Control", "GBA Interrupt Control", "GBA Timers", "GBA Keypad Input", "BIOS RAM Usage" and "BIOS Interrupt handler"
(the IRQ dispatcher behaviour you must reproduce in the stub).

## Orientation (from memory; **verify**)
- Regions: BIOS 0x00000000 (16 KiB, read-protected); EWRAM 0x02000000 (256 KiB, mirrored through 0x02FFFFFF);
  IWRAM 0x03000000 (32 KiB, mirrored through 0x03FFFFFF); I/O 0x04000000; palette 0x05000000 (1 KiB, mirrored);
  VRAM 0x06000000 (96 KiB, mirrored in 128 KiB blocks, the upper 32 KiB repeats the OBJ area); OAM 0x07000000
  (1 KiB, mirrored); ROM 0x08000000 (wait-state 0), 0x0A000000 (WS1), 0x0C000000 (WS2), all the same ROM up to 32
  MiB; backup 0x0E000000 (64 KiB window). Anything else is unmapped (open bus).
- Width rules: palette/VRAM/OAM/EWRAM have 16-bit buses (a 32-bit access is two cycles' worth); an 8-bit write to
  palette or BG VRAM writes the byte duplicated into both halves of the halfword; an 8-bit write to OBJ VRAM or OAM
  is ignored; the OBJ/BG boundary in VRAM depends on the video mode. Unaligned 16/32-bit accesses ignore the low
  address bits (the CPU applies its rotation, task of G2).
- ROM reads past the end of the image return the address-derived pattern `(addr / 2) & 0xFFFF` (verify), not zero.
- BIOS reads from outside the BIOS return the last BIOS opcode fetched (the value after boot is documented).
- WAITCNT (0x04000204): SRAM wait, WS0 N/S, WS1 N/S, WS2 N/S, prefetch enable, with the documented encodings;
  default after the BIOS is not all zeros (verify). The prefetch buffer itself is phase G12; model it as disabled
  and keep the S/N bookkeeping in `access_cost` so G12 is local.
- Interrupts: IE 0x04000200, IF 0x04000202 (write 1 clears), IME 0x04000208; 14 sources (VBlank, HBlank, VCount,
  Timer0-3, Serial, DMA0-3, Keypad, GamePak). The CPU takes the IRQ when IME, `IE & IF != 0`, and CPSR.I is clear;
  the latency between the flag rising and the CPU acting is a few cycles (verify; the mGBA timing suite probes it).
  HALTCNT (0x04000301): halt resumes on any `IE & IF` regardless of IME; stop is a different bit.
- Timers: four 16-bit counters, TMxCNT_L reload/counter, TMxCNT_H prescaler (1, 64, 256, 1024), count-up
  (cascade, not on timer 0), IRQ enable, enable. Reload on overflow; a start delay after enabling (verify).
- Keypad: KEYINPUT 0x04000130 is active low (bit = 0 pressed); KEYCNT 0x04000132 selects keys, AND/OR condition,
  IRQ enable.

## Tasks
1. **Replace the G2 flat regions** with the real map. One place decides region, mirror mask, bus width and wait
   states: `Bus::decode(addr)`. Reads and writes at each width follow the rules above. Open-bus values are
   `STAND-IN(phase 12)` where the exact prefetch-dependent value is not modelled; say so.
2. **`io.rs`**: one named constant per register (address, width, readable mask, writable mask, reset value). Write-
   only registers read 0 or open bus as GBATEK says; reserved bits stay zero. Registers whose function arrives later
   (PPU, DMA, sound) are plain storage with correct masks and a `STAND-IN(phase N)` tag. 8-bit and 16-bit access to
   32-bit registers must compose correctly (a byte write changes only that byte).
3. **Interrupt controller** (`interrupts.rs`): components call `request(Irq::X)`, never touch IF. IF write-1-to-clear,
   IME, IE. The CPU polls once per instruction boundary at the documented point; keep the latency constant in one
   place.
4. **BIOS stub image** (`bios.rs`): a 16 KiB region that is zero except for our own hand-written ARM words:
   the vector table (branches), the IRQ dispatcher equivalent to the documented BIOS handler (push r0-r3, r12, lr;
   load and call the user handler pointer at 0x03007FFC; pop; `SUBS PC, LR, #4`) **including its documented side
   effects on BIOS flag memory** (read the page; do not guess), and post-BIOS machine state (modes, stack pointers
   SP_svc/SP_irq/SP_sys, PC = 0x08000000, documented IO defaults). These words are ours: write them as an
   assembled-by-hand `[u32]` with a comment per instruction. Never include bytes from a real BIOS. BIOS read
   protection per the orientation above. SWI services arrive in phase G4.
5. **Timers** (`timer.rs`): lazy counter value computed from the cycle count (so reads are exact without ticking
   every cycle), overflow events on the **event horizon** (CLAUDE.md 4.2), cascade, reload, IRQ, prescaler start
   alignment. Unit tests for each prescaler, a cascade chain, reload, enable/disable mid-count, and counter reads
   at the cycle before and after an overflow.
6. **Keypad** (`keypad.rs`): `Gba::set_keys`, KEYINPUT inversion, KEYCNT interrupt conditions.
7. **Event horizon**: `Bus::tick(cycles)` adds to the cycle counter and runs component work only when the cycle
   reaches `next_event`. Document the invariants in a comment (who may schedule, how `next_event` is recomputed).
   Add a unit test that the same program yields identical state with the horizon replaced by "tick everything
   every cycle" (a slow reference mode behind `cfg(test)`); this is the guard against horizon bugs.
8. **HALT**: `Cpu` idles with `bus.idle(1)` steps (or jumps to the next event) while halted; wake-up per above.
9. **Test ROMs**: jsmolka `memory.gba` (and read `memory/mirrors.asm` and `memory/video_strb.asm`, which it
   covers: mirroring and the 8-bit VRAM write rule). Hand-assembled ROMs: a timer overflow raising an IRQ that runs
   the user handler and returns; IME off with IE/IF set wakes HALT without running the handler; WAITCNT changes the
   cycles a ROM loop takes (measure with a timer, compare with the documented N/S values).
10. **State**: IO, interrupts, timers, keypad, BIOS-flag memory, RAM regions implement `save_state`/`load_state`
    and join the round-trip test.
11. Docs line, `docs/log/gba-03.md` with real output, checklist, `PROGRESS.md`.

## Known pitfalls
- The mirror rules for VRAM (64 KiB + 32 KiB + 32 KiB repeating) and the I/O mirror at 0x04000800 are the classic
  places where "obviously right" is wrong. Take them from `memory.gba`, not from memory.
- A timer overflow that reloads and cascades in the same cycle as another timer's overflow: order matters. Test it.
- Reading `TMxCNT_L` must give the live counter, writing it sets the reload only.
- `IF` bits set by components while the CPU has IME off still latch; clearing is by software only.
- Keep `STAND-IN` tags honest: the PPU, DMA and sound registers are still storage here.

## Gate (definition of done)
- [x] jsmolka `memory.gba` passes (automated); `arm` and `thumb` still pass. (`docs/log/gba-03.md`, "jsmolka memory.gba")
- [x] Timer, interrupt, mirroring, width-rule unit tests pass; the horizon-vs-slow-reference equivalence test passes.
  (log: "Unit tests", "Event horizon vs per-cycle reference")
- [x] Hand-assembled IRQ, HALT and WAITCNT tests pass. (`tests/irq_timers.rs`; log: "Hand-assembled ROM tests")
- [x] Every I/O register in GBATEK's I/O map has a row in `io.rs` (or a listed exclusion with a reason). (100 rows;
  exclusions IR 0x136 and 3DS 0x4700000 in the module comment)
- [x] `STAND-IN(phase 3)` grep is empty; remaining tags are for later phases and listed in PROGRESS.md. (log: "Stand-ins after G3")
- [x] fmt, clippy, full scoreboard green, Game Boy totals unchanged; docs, log, checklist, tag `gba-phase-3-done`.
  (log: "Scoreboard"; `docs/ACCURACY.md`)

## Out of scope
DMA, SWI services, PPU timing (the TEST-ONLY VCOUNT stub from G2 stays until G6), save memory, sound.
