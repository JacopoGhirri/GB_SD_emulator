# Phase G11 log: save states

Evidence for `docs/phases/gba-11-save-states.md`. Real command output; summaries in `PROGRESS.md`.

## Format and decisions (2026-11-28)
- Container in `crates/gba-core/src/lib.rs`, copied from the Game Boy design (`gb-core/src/lib.rs`):
  magic `GBAS`, `STATE_VERSION` 1, BIOS mode (0 = HLE, 1 = image) + FNV-1a hash of the image (0 for HLE),
  cartridge id = FNV-1a of header bytes 0xA0..0xC0 plus the ROM size, payload length, FNV-1a checksum of the
  payload, payload (`Cpu::save_state` then `Bus::save_state`; the component order is unchanged from G2-G10).
  Header 37 bytes. Load order: magic, version, BIOS, cartridge, length (`Truncated`), checksum, then a field-by-field
  parse with a backup taken first; any error reloads the backup, so a failed load changes nothing.
- **State size 835,392 bytes** for owner GBA ROM 1 (Flash 128 K). The two 240x160 frame buffers are 300 KB of it; they are
  kept because the frontend shows the front buffer right after a load (a paused game shows the loaded picture).
- **RTC base is not state** (layout change before version 1 shipped): the host-time stamp the frontend sets at power-on
  is a session setting, like the audio sample rate. Same-session loads put the clock back to the save moment (the
  saved offset and cycle count); a state from an earlier session leaves the clock near the real date instead of
  dragging it back to that day. Documented in `docs/STEAMDECK.md` section 13.
- **Loaded event times must match the cycle count** (new `schedule_ok` checks in PPU, APU, timers; `cycles` at most
  2^56): every event at or before `cycles` was processed when the state was saved, so a state that breaks this is
  damaged. Without the check a mutated-but-resealed state could make a catch-up loop crawl through billions of
  lines / overflows (a hang, not a panic). Rejected as `Corrupt("event times do not match the cycle count")`.
- **Bug fixed:** `Rtc::load_state` did not check the transfer index; a damaged state in the write phase with
  `index >= len` would index past `buf` and panic. Now `Corrupt("RTC transfer position")`.
- `StateError::Unsupported` and the three `STAND-IN(phase 11)` tags (core and `GbaConsole`) are gone.
- `Gba::dma_pending()` (new, public): a DMA is active and runs at the start of the next `step`. `Gba::step` runs an
  active DMA to completion, so **a transfer is never half-done between steps**; the awkward DMA moments are "enabled
  but not yet run" (immediate after the start write, HBlank/VBlank/FIFO just triggered) and armed repeat channels
  whose addresses have moved.
- After a load the mixer catches up lazily: a `drain_audio` right after a load returns the samples between the last
  mix tick and the save point. The round-trip test asserts these equal what the original machine drained right after
  saving (nothing from the loading machine's earlier queue survives).

## Field audit (task 1)
Every struct field of every component: **saved**, **derived** (rebuilt on load) or **not state** (reason).

| Component | Saved | Derived on load | Not state |
|---|---|---|---|
| `Cpu` | `pipeline[2]`, `next_fetch` | | |
| `Registers` | `r[16]`, `cpsr`, `r8_12_user`, `r8_12_fiq`, `r13_14[6][2]`, `spsr[6]` | | |
| `Bus` | `ewram`, `iwram`, `io`, `memcnt`, `power`, `open_bus`, `bios_latch`, `pc_in_bios`, `cycles`, `stop_warned` | `next_event` (`reschedule`) | `cart` (ROM, backup type from it), `bios` (image is configuration; its hash is in the header), `io_table` (static), `hle_bios` (configuration, in the header), `warnings`/`warned` (diagnostics), `reference` (`cfg(test)`) |
| `Ppu` | `regs`, `palette`, `vram`, `oam`, `line`, `phase`, `vblank`, `hblank`, `vcount_match`, `next_event`, `affine_x/y`, `mosaic_reference`, `back`, `front`, `frame_ready`, `frames` | | sprite/window/line buffers are locals of the renderer (no cache fields) |
| `Apu` | `regs`, `ch1`-`ch4`, `fifo_a/b`, `fs_step`, `next_fs`, `next_mix`, `sample_phase`, `acc_left/right`, `acc_count` | | `sample_rate`, `muted` (frontend settings), `out` (output queue, cleared on load) |
| `Square` | all fields | | `has_sweep` (structural: channel 1 vs 2) |
| `Wave` | all fields incl. both RAM banks | | |
| `Noise`, `LengthCounter`, `Envelope` | all fields | | |
| `Fifo` | `buf`, `head`, `len`, `current` | | |
| `Dma` / `Channel` | per channel `control`, `src`, `dst`, `remaining`, `state`, `fresh`; `latch`, `last_channel`, `capture_warned` | `Channel.fifo` (`fifo_mode(n, control)`) | |
| `Timers` | per timer `reload`, `control`, `counter`, `base` | next overflow (computed) | `ReferenceTimers` (`cfg(test)`) |
| `Interrupts` | `ie`, `if_`, `ime`, `pending_since` | | |
| `Keypad` | `held`, `keycnt` | | |
| `BackupMemory` | chip tag + chip | | |
| `Sram` | `data` | `dirty` = true (the frontend flushes the restored contents) | |
| `Flash` | `data`, `state`, `id_mode`, `bank` | `dirty` = true | `id` (structural: chip type) |
| `Eeprom` | `size`, `data`, `incoming`, `incoming_len`, `answer_block`, `answer_pos` | `dirty` = true | `warnings`, `warned_mismatch` (diagnostics) |
| `Gpio` | `data`, `direction`, `control` + `Rtc` | | `warnings`, `pin3_warned` (diagnostics) |
| `Rtc` | `offset`, `control`, `cs`, `sck`, `phase`, `shift`, `bits`, `command`, `buf`, `len`, `index`, `sio_out` | | `base` (session setting, see above) |
| `Gba` | (CPU + bus) | `keys` (= keypad `held`) | `warnings` (diagnostics) |

`stop_warned` and `capture_warned` are warning de-duplication flags that happen to be saved (G3/G4 layout);
harmless and deterministic, kept.

## Tests (tasks 2, 3, 5)
`crates/gba-core/tests/save_state.rs`, structure of `gb-core/tests/save_state.rs`. Three looping programs built
with `common/asm.rs` (new helpers: forward branches, ALU immediates, register forms, `swi`, condition rewrite):
- **system**: timers 0-3 (1 cascaded, 2 at F/64, 3 at F/256 with its reload rewritten every loop, 0 at F/1 with
  its IRQ masked but pending); HBlank, VBlank, VCount(100), timer and DMA3 IRQs through the BIOS into a user handler
  that sets the BIOS flags; HALT every 8 loops; VBlankIntrWait every 32; immediate DMA3 of 512 words with an IRQ every
  loop; HBlank DMA0 scrolling BG0 per line; VBlank DMA2 rewriting OAM; DMA1 feeding FIFO A from timer 0; PSG 1 with
  sweep + envelope retriggered, PSG 2, PSG 3 in 64-digit mode, PSG 4 retriggered; mode 1 with noise tiles, affine BG2
  whose reference point is rewritten every loop, 128 random sprites, moving WIN0, alpha blending, mosaic; BIOS and
  open-bus reads; with A held: SWI Div, other IE and KEYCNT values.
- **flash** (Flash 128 K): program byte, read back, bank switch, ID mode, sector erase; an RTC date-time read (56 bits)
  every loop and a time write every 64; backdrop colour = loop counter; PSG 2 tone.
- **eeprom** (512 B): DMA write of block 0 or 1, ready poll, a read request written bit by bit by the CPU, the
  68-bit answer read bit by bit by the CPU.

Round trip (`assert_round_trip`): save; a fresh machine of the same ROM runs 7 frames with A + Start held (other code
path), loads; re-saved bytes equal; audio drained right after equals the original's; 150 frames of picture hash,
audio hash, PC and cycle count equal; final state bytes equal; more than 3 distinct pictures and audio hashes.

Scenarios: system at a frame boundary, at +1/+17/+1234/+9999 instructions, right after the DMA3 start write, with an
HBlank DMA triggered (twice), right after a timer-2 reload, halted; flash mid command sequence, in ID mode, at a
frame boundary and mid-frame; RTC mid-transfer; EEPROM mid-request, mid-answer, frame boundary; a check that the
programs really do what they claim (IRQ count and sources, flash programmed, RTC bits, EEPROM value read back).
Dense scans: 1,500 consecutive save points per program (1-5 instructions apart), each loaded into one reused machine
and compared with a fresh copy after 120 more instructions. Errors: wrong magic, versions 0 and 2, another BIOS,
another cartridge; every prefix up to header + 64 bytes and every 997th beyond; empty; one trailing byte; a byte flip
every 1013 bytes; resealed payloads cut short; 801 mutated-and-resealed states (1-4 random bytes) loaded into fresh
machines: no panic, a failed load leaves the machine's bytes unchanged, an accepted one runs a frame.

```
$ cargo test -p gba-core --test save_state -- --test-threads=1     (WSL, 2026-11-28)
test result: ok. 22 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 58.99s
```

Real-game check (`gba_local.rs`, task 5): owner GBA ROM 1's approved replay to frame 3800, 5000 more instructions, save,
load into a fresh console:
```
owner_gba_1.state: 5 hashes match after loading a state saved at frame 3800 + 5000 steps (835392 bytes, 34.2 s)
```

## Sensitivity check (task 4)
Method: a scratch script (not committed) replaced one field assignment in a `load_state` at a time with a read that
discards the value (the machine keeps the field it had before the load), ran `cargo test -p gba-core --test
save_state`, restored the file, and recorded the result. 68 fields across CPU, registers, timers, DMA, interrupts,
keypad, PPU internal counters, APU (frame sequencer, mixer, FIFO, all four PSG channels), bus latches, Flash,
EEPROM, GPIO and RTC.

**First pass: 63 of 68 caught.** The misses showed four missing scenarios, fixed in the programs:
- `wave.sample`: channel 3 played an all-zero bank (the CPU writes the bank that is *not* playing, GBATEK
  SOUND3CNT_L), so every sample was 0. Both banks are now filled and the channel plays in 64-digit mode.
- `flash.id_mode`: no save point fell between "enter ID mode" and "exit ID mode": new `flash_in_id_mode` scenario.
- `interrupts.ie`, `keypad.keycnt`: the "other" machine ended with the same values. With A held the system program
  now writes different IE and KEYCNT values (and the normal path writes them back).

**Second pass (final programs, 2026-11-28): 67 of 68 caught.** The one survivor is `dma.last_channel`: it only
decides whether the next DMA unit is sequential, and `Bus::run_dma` resets it to `None` at the end of every
transfer. Since `Gba::step` always runs a DMA to completion, it is `None` at every instruction boundary, so no state
can carry another value and no test can tell. It stays in the format (cheap, and correct if DMA ever becomes
interruptible between steps). The GB project's equivalent was `hdma_stall`.

| Field removed from the loader | Result |
|---|---|
| cpu.pipeline | caught (14 tests fail: eeprom_at_a_frame_boundary, dense_scan_eeprom, dense_scan_system, ...) |
| cpu.next_fetch | caught (10 tests fail: eeprom_at_a_frame_boundary, dense_scan_flash, dense_scan_eeprom, ...) |
| regs.r13_14 (banked SP/LR) | caught (5 tests fail: dense_scan_system, system_right_after_a_timer_reload, system_right_after_the_dma_start_write, ...) |
| regs.spsr | caught (4 tests fail: dense_scan_system, system_right_after_a_timer_reload, system_with_an_hblank_dma_triggered, ...) |
| timer.reload | caught (7 tests fail: system_at_a_frame_boundary, system_mid_frame_at_arbitrary_instruction_counts, system_right_after_a_timer_reload, ...) |
| timer.counter | caught (6 tests fail: system_at_a_frame_boundary, system_mid_frame_at_arbitrary_instruction_counts, system_right_after_a_timer_reload, ...) |
| timer.base | caught (7 tests fail: dense_scan_system, system_at_a_frame_boundary, system_mid_frame_at_arbitrary_instruction_counts, ...) |
| dma.src | caught (10 tests fail: eeprom_at_a_frame_boundary, eeprom_mid_answer, dense_scan_system, ...) |
| dma.dst | caught (3 tests fail: dense_scan_system, dense_scan_eeprom, system_right_after_the_dma_start_write) |
| dma.remaining | caught (3 tests fail: dense_scan_system, dense_scan_eeprom, system_right_after_the_dma_start_write) |
| dma.state | caught (6 tests fail: dense_scan_system, dense_scan_eeprom, system_mid_frame_at_arbitrary_instruction_counts, ...) |
| dma.fresh | caught (4 tests fail: system_mid_frame_at_arbitrary_instruction_counts, system_right_after_a_timer_reload, system_right_after_the_dma_start_write, ...) |
| dma.latch | caught (6 tests fail: system_at_a_frame_boundary, system_mid_frame_at_arbitrary_instruction_counts, system_right_after_a_timer_reload, ...) |
| dma.last_channel | MISSED |
| interrupts.ie | caught (7 tests fail: dense_scan_system, system_at_a_frame_boundary, system_mid_frame_at_arbitrary_instruction_counts, ...) |
| interrupts.if_ | caught (5 tests fail: dense_scan_system, system_right_after_a_timer_reload, system_right_after_the_dma_start_write, ...) |
| interrupts.ime | caught (1 tests fail: dense_scan_system) |
| interrupts.pending_since | caught (7 tests fail: dense_scan_system, system_at_a_frame_boundary, system_mid_frame_at_arbitrary_instruction_counts, ...) |
| keypad.keycnt | caught (6 tests fail: system_at_a_frame_boundary, system_mid_frame_at_arbitrary_instruction_counts, system_right_after_a_timer_reload, ...) |
| ppu.line | caught (10 tests fail: dense_scan_eeprom, dense_scan_flash, dense_scan_system, ...) |
| ppu.phase | caught (4 tests fail: dense_scan_system, dense_scan_eeprom, dense_scan_flash, ...) |
| ppu.vblank | caught (3 tests fail: system_mid_frame_at_arbitrary_instruction_counts, system_with_an_hblank_dma_triggered, dense_scan_system) |
| ppu.hblank | caught (1 tests fail: system_with_an_hblank_dma_triggered) |
| ppu.vcount_match | caught (1 tests fail: dense_scan_flash) |
| ppu.next_event | caught (16 tests fail: dense_scan_system, dense_scan_eeprom, dense_scan_flash, ...) |
| ppu.affine_x/y (internal ref counters) | caught (7 tests fail: system_at_a_frame_boundary, system_mid_frame_at_arbitrary_instruction_counts, system_right_after_a_timer_reload, ...) |
| ppu.mosaic_reference | caught (7 tests fail: system_at_a_frame_boundary, system_mid_frame_at_arbitrary_instruction_counts, system_right_after_a_timer_reload, ...) |
| ppu.front (shown frame) | caught (14 tests fail: eeprom_mid_answer, eeprom_at_a_frame_boundary, flash_at_a_frame_boundary_and_mid_frame, ...) |
| ppu.frame_ready | caught (2 tests fail: system_mid_frame_at_arbitrary_instruction_counts, dense_scan_system) |
| ppu.frames | caught (14 tests fail: eeprom_at_a_frame_boundary, eeprom_mid_answer, eeprom_mid_request, ...) |
| apu.fs_step | caught (14 tests fail: eeprom_at_a_frame_boundary, eeprom_mid_answer, eeprom_mid_request, ...) |
| apu.next_fs | caught (16 tests fail: dense_scan_flash, dense_scan_eeprom, dense_scan_system, ...) |
| apu.next_mix | caught (16 tests fail: dense_scan_eeprom, dense_scan_system, dense_scan_flash, ...) |
| apu.sample_phase | caught (16 tests fail: eeprom_at_a_frame_boundary, eeprom_mid_answer, dense_scan_system, ...) |
| apu.acc_left | caught (13 tests fail: eeprom_mid_answer, eeprom_mid_request, flash_in_id_mode, ...) |
| apu.acc_count | caught (11 tests fail: eeprom_mid_answer, eeprom_mid_request, flash_in_id_mode, ...) |
| fifo.head | caught (7 tests fail: dense_scan_system, system_at_a_frame_boundary, system_mid_frame_at_arbitrary_instruction_counts, ...) |
| fifo.current | caught (6 tests fail: system_at_a_frame_boundary, system_mid_frame_at_arbitrary_instruction_counts, system_right_after_a_timer_reload, ...) |
| square.pos (duty step) | caught (16 tests fail: eeprom_mid_answer, eeprom_at_a_frame_boundary, dense_scan_system, ...) |
| square.timer | caught (16 tests fail: dense_scan_eeprom, eeprom_mid_answer, dense_scan_flash, ...) |
| square.sweep_timer | caught (6 tests fail: system_at_a_frame_boundary, system_mid_frame_at_arbitrary_instruction_counts, system_right_after_the_dma_start_write, ...) |
| square.shadow (sweep) | caught (7 tests fail: system_at_a_frame_boundary, system_mid_frame_at_arbitrary_instruction_counts, system_right_after_a_timer_reload, ...) |
| envelope.volume | caught (1 tests fail: dense_scan_system) |
| envelope.timer | caught (7 tests fail: dense_scan_system, system_at_a_frame_boundary, system_mid_frame_at_arbitrary_instruction_counts, ...) |
| wave.pos | caught (16 tests fail: eeprom_mid_answer, eeprom_at_a_frame_boundary, dense_scan_system, ...) |
| wave.sample | caught (6 tests fail: dense_scan_system, system_at_a_frame_boundary, system_mid_frame_at_arbitrary_instruction_counts, ...) |
| noise.lfsr | caught (16 tests fail: dense_scan_eeprom, eeprom_at_a_frame_boundary, eeprom_mid_answer, ...) |
| noise.timer | caught (7 tests fail: dense_scan_system, system_at_a_frame_boundary, system_mid_frame_at_arbitrary_instruction_counts, ...) |
| bus.power (halted) | caught (5 tests fail: dense_scan_system, system_right_after_a_timer_reload, system_right_after_the_dma_start_write, ...) |
| bus.open_bus | caught (11 tests fail: eeprom_at_a_frame_boundary, eeprom_mid_answer, eeprom_mid_request, ...) |
| bus.bios_latch | caught (5 tests fail: dense_scan_system, system_right_after_a_timer_reload, system_right_after_the_dma_start_write, ...) |
| bus.pc_in_bios | caught (4 tests fail: system_right_after_a_timer_reload, system_right_after_the_dma_start_write, system_mid_frame_at_arbitrary_instruction_counts, ...) |
| bus.cycles | caught (16 tests fail: dense_scan_eeprom, dense_scan_flash, dense_scan_system, ...) |
| flash.state (command sequence) | caught (2 tests fail: flash_mid_command_sequence, dense_scan_flash) |
| flash.id_mode | caught (1 tests fail: flash_in_id_mode) |
| flash.bank | caught (2 tests fail: flash_in_id_mode, flash_at_a_frame_boundary_and_mid_frame) |
| flash.data | caught (4 tests fail: dense_scan_flash, flash_at_a_frame_boundary_and_mid_frame, flash_mid_command_sequence, ...) |
| eeprom.incoming | caught (2 tests fail: eeprom_mid_request, dense_scan_eeprom) |
| eeprom.incoming_len | caught (2 tests fail: eeprom_mid_request, dense_scan_eeprom) |
| eeprom.answer_block | caught (1 tests fail: dense_scan_eeprom) |
| eeprom.answer_pos | caught (4 tests fail: eeprom_at_a_frame_boundary, eeprom_mid_answer, eeprom_mid_request, ...) |
| gpio.data | caught (4 tests fail: dense_scan_flash, flash_at_a_frame_boundary_and_mid_frame, flash_in_id_mode, ...) |
| rtc.offset | caught (1 tests fail: flash_at_a_frame_boundary_and_mid_frame) |
| rtc.phase | caught (4 tests fail: dense_scan_flash, flash_at_a_frame_boundary_and_mid_frame, flash_in_id_mode, ...) |
| rtc.shift | caught (1 tests fail: dense_scan_flash) |
| rtc.bits | caught (5 tests fail: dense_scan_flash, flash_at_a_frame_boundary_and_mid_frame, flash_in_id_mode, ...) |
| rtc.buf | caught (1 tests fail: dense_scan_flash) |
| rtc.index | caught (4 tests fail: dense_scan_flash, flash_at_a_frame_boundary_and_mid_frame, flash_in_id_mode, ...) |

## Frontend (task 6), tested by the agent (owner instruction 2026-11-28: test F5/F6/F8 yourself and close the gate)
Release `gb-sdl` built from commit `f3e864a` (a clean worktree), run on `Xvfb :99` with `SDL_AUDIODRIVER=dummy`,
Owner GBA ROM 1 and owner GB ROM 1 copied into a scratch folder, real key events with `xdotool` (XTEST, the same path as a physical
keyboard). The check pauses with P so that a save, a screenshot and a later load can be compared byte for byte.
```
== 1. Owner GBA ROM 1 direct mode: empty slot, save while paused, load later
loaded OWNER GBA 1
slot 1 is empty
paused
saved state 1 (835392 bytes)
saved games/owner_gba_1.gba-shot-001.png
running
saved games/owner_gba_1.gba-shot-002.png
paused
loaded state 1
saved games/owner_gba_1.gba-shot-003.png
state slot 2
saved state 2 (835392 bytes)
state slot 3
...
state slot 9
state slot 1
running
IDENTICAL: games/owner_gba_1.gba-shot-001.png games/owner_gba_1.gba-shot-003.png
DIFFERENT: games/owner_gba_1.gba-shot-001.png games/owner_gba_1.gba-shot-002.png
IDENTICAL: games/owner_gba_1.gba.state1 games/owner_gba_1.gba.state2
== 2. relaunch: F8 resumes from slot 1
loaded OWNER GBA 1
paused
loaded state 1
saved games/owner_gba_1.gba-shot-004.png
running
IDENTICAL: games/owner_gba_1.gba-shot-001.png games/owner_gba_1.gba-shot-004.png
== 3. damaged state file: refused, game keeps running
slot 1 cannot be loaded: save state is damaged (checksum mismatch)
saved games/owner_gba_1.gba-shot-005.png
== 4. an owner GBA ROM 1 state renamed for owner GB ROM 1 (Game Boy) is refused
loaded OWNER GB 1
slot 1 cannot be loaded: not a save state
== 5. --record refuses F5 / F8
recording: save file ignored for this session
disabled while recording
disabled while recording
recording saved to rec.txt (294 frames)
== 6. folder mode: states go to saves/
moved /home/jacop/g11fe/games/owner_gba_1.gba.sav to /home/jacop/g11fe/saves/owner_gba_1.gba.sav
saved state 1 (835392 bytes)
saves/: owner_gba_1.gba.sav 131072, owner_gba_1.gba.state1 835392
```
Every run exited with status 0. Session 1 wrote `owner_gba_1.gba.sav` at quit although the game never saved: loading a
state marks the battery chip dirty (its contents may have changed), so the frontend flushes it. That is the
documented heads-up (STEAMDECK.md: loading a state reverts the `.sav` at the next flush), seen working.
After the load the game continued (unpaused, it ran on until Esc; the relaunch run loaded and ran on too).
Not testable here: the Deck itself (Game Mode, back-grip bindings to F5/F8). The owner asked the agent to close the
gate on its own checks; the Deck check is waived (2026-11-28).

## Scoreboard
`scripts/run_all_tests.sh` (WSL, 2026-11-28, final code): **734 passed, 0 failed, 0 ignored, 2 deliberate skips**,
cargo exit 0, **10 min 58 s** (G10: 711 and 9 min 02 s). Changed rows: new GBA `save_state` 22 (57.95 s), `gba_local`
2 -> 3 (70.44 s with the owner GBA ROM 1 state check, 33.7 s of it), `unit: gb_sdl` stays 99 (the GBA console test now
round-trips a state instead of expecting a refusal; `layout.rs` gained a `.gba.stateN` assertion in an existing test).
Every Game Boy row is identical (Game Boy `save_state` 18, `gb_local` 2). The run is about a minute over the
~10 minute target (CLAUDE.md section 12); G12's performance work is where it goes back down (the GBA core speed
dominates both new costs). An earlier run on the first version of the programs: 732 passed, 11 min 12 s.
fmt and clippy `-D warnings` clean. `scripts/check_docs.sh`: all relative markdown links resolve (47 files).
```
  test a_state_saved_mid_replay_and_loaded_into_a_fresh_console_matches_approved_hashes ... owner_gba_1.state: 5 hashes match after loading a state saved at frame 3800 + 5000 steps (835392 bytes, 33.7 s)
  test approved_replays_match ... owner_gba_2: 8 hashes match after 11600 frames (35.7 s)
  owner_gba_1: 8 hashes match after 7600 frames (36.4 s)
```
`grep -rn "STAND-IN(phase 11" crates/`: no output.
