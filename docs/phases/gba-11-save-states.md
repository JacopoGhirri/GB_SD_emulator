# Phase G11 — Save states: core completeness, awkward-moment tests, frontend slots

## Goal
Whole-machine snapshots that are exact, safe against bad files, and usable from the frontend (nine slots, quick
save and load), with a test suite that **provably** catches a forgotten field. Component serialisation already
exists (every earlier phase added its own); this phase assembles, hardens and tests it, then exposes it.

## Prerequisites
Phase G10 gate met (or skipped). Read `docs/ARCHITECTURE.md` section 6 (the Game Boy design: magic, version, model
flag, cartridge id hash, payload length, FNV-1a checksum, transactional load) and
`crates/gb-core/tests/save_state.rs` (the test design to copy), and `PROGRESS_gb.md` "Phase 8, Task 3" for the
sensitivity check that found eight missing fields the first test set missed.

## Format (decided)
Magic `GBAS`, version 1, BIOS mode (HLE or image), cartridge id (hash of header bytes), payload length, FNV-1a
checksum of the payload, payload. The payload holds CPU, bus RAM regions, IO, interrupts, timers, DMA (in-flight
position and latch), PPU (including internal affine counters, both framebuffers), APU (PSG, FIFOs, resampler
accumulator), backup chip (contents and command state), GPIO/RTC. It does **not** hold the ROM, the audio output
queue (cleared on load), the warnings list, or frontend settings. A failed load leaves the machine unchanged
(restore a backup copy). Wrong cartridge, mode, version, truncation, trailing bytes, checksum errors are `Err`,
never a panic. State size is roughly 600 KB (EWRAM 256 KiB, IWRAM 32 KiB, VRAM 96 KiB, backup up to 128 KiB).

## Tasks
1. **Assemble** `Gba::save_state() -> Vec<u8>` / `load_state(&[u8]) -> Result<(), StateError>` from the component
   functions. Audit: list every struct field of every component in the log with "saved" / "derived, rebuilt on
   load" / "not state (reason)". A field in none of the three is a bug.
2. **Hand-assembled stress programs** (several `RomBuilder` ROMs that together exercise: all timers incl. cascade
   and about-to-overflow; IRQs pending and masked; HALT; immediate, VBlank and HBlank DMA mid-transfer; DMA1/2
   FIFO refill; sound with FIFO and PSG sweep; affine BG with changing reference points; sprites, windows, blend;
   Flash command sequence half-done; EEPROM transfer half-done; RTC mid-transfer if G10 ran).
3. **Scenarios**: each program is saved at awkward moments (frame boundary; mid-frame at several instruction
   counts; mid DMA; just after a DMA-start write; mid HBlank DMA; just after a timer reload; mid flash sequence),
   loaded into a console that ran something else, then (a) the re-saved bytes equal the original bytes and (b) for
   150 frames picture, audio, PC, cycle count and final state bytes equal the uninterrupted run. Add a **dense scan**
   (1,500 consecutive save points per program) and error tests (truncation at every field boundary, bit flips,
   mutate-and-reseal fuzz of 800 states: no panic, failed loads leave the machine unchanged).
4. **Sensitivity check ("test the tests")**: remove, one at a time, at least 25 distinct fields from the loaders
   (spread over CPU pipeline state, timers, DMA, PPU internal counters, APU, flash/EEPROM state, interrupt
   latches), confirm the suite fails for each, and log the table. Any field the suite misses means a missing
   scenario: add it and repeat. The Game Boy suite missed 3 fields at first, then 5 more once interrupts were added.
5. **Real-game check**: one approved replay from G8: save a state at frame N + a few thousand steps, load into a
   fresh console, and the later approved hashes still match.
6. **Frontend**: slots 1-9 as `saves/<game>.stateN` (direct mode: beside the ROM), quick save F5, next slot F6,
   quick load F8 (existing keys, same behaviour, now also for GBA); implemented through the `Console` trait from G1,
   so the Game Boy path is untouched. Refused during `--record`. State files are never committed (`*.state[1-9]`
   already ignored). Status messages as for the Game Boy.
7. **Heads-up to document** (STEAMDECK.md): loading a state also restores backup memory, so loading a state
   made before an in-game save reverts the `.sav` at the next flush.
8. Docs line, `docs/log/gba-11.md`, checklist, `PROGRESS.md`.

## Known pitfalls
- Derived caches (decoded sprite lists, line buffers) must be rebuilt, not saved, or saved and verified: pick one
  per field and write it in the audit.
- The event horizon's `next_event` must be saved or recomputed deterministically; the horizon-vs-slow-reference
  test from G3 is the check.
- A forgotten `STATE_VERSION` bump after a layout change silently loads garbage: bump on any layout change and add
  an old-version rejection test.
- Test time: the dense scans multiply runtime. Keep programs tiny and measure; budget under about 2 minutes.

## Gate (definition of done)
- [x] All scenario, dense-scan and error tests pass; sensitivity table shows every removed field caught.
      (22 tests; 67 of 68 removed fields caught, the 68th, `dma.last_channel`, is `None` at every instruction
      boundary and cannot differ: [log/gba-11.md](../log/gba-11.md).)
- [x] Real-game state check passes where the ROM exists (skips otherwise, visibly). (owner GBA ROM 1: 5 approved hashes
      after a state saved at frame 3800 + 5000 steps.)
- [x] Owner (desktop and Deck): F5 / F6 / F8 behave, and a game resumes correctly (**owner-reported**).
      **Waiver 2026-11-28:** the owner asked the agent to test F5/F6/F8 itself and close the gate; desktop checks
      done by the agent on Xvfb with real key events (byte-identical screenshots and states, relaunch, refusals);
      Deck check waived. Evidence in [log/gba-11.md](../log/gba-11.md).
- [x] Earlier gates, Game Boy totals unchanged; fmt, clippy, scoreboard green; `ACCURACY.md` row added.
- [x] Docs, log, checklist, `PROGRESS.md`, tag `gba-phase-11-done`.

## Out of scope
Rewind, state compression, cross-version migration.
