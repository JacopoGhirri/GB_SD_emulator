# Architecture

How the emulator is put together, why, and how to extend it. Hardware facts come from
[Pan Docs](https://gbdev.io/pandocs/) (Game Boy), GBATEK (Game Boy Advance) and the test ROMs (see
[REFERENCES.md](REFERENCES.md)); `CLAUDE.md` holds the project rules these choices follow.
Sections 1-9 describe the Game Boy core and the shared frontend; section 10 the Game Boy Advance
core, which follows the same design.

## 1. The big picture

```
                 gb-sdl (window, audio, gamepad; one Console trait for both)
                  /                                              \
gb-cli (headless) /                                                \ gba-cli (headless)
        \        /                                                  \       /
         gb-core                                                     gba-core
   GameBoy { Cpu, Bus }                                         Gba { Cpu, Bus }
   Bus owns: Cartridge, Ppu, Apu, Timer, Joypad,                Bus owns: Cartridge (+ backup
   Serial, Dma (OAM), Hdma (CGB), Interrupts, WRAM, HRAM        chip, GPIO/RTC), Ppu, Apu, Timers,
                                                                Dma, Interrupts, Keypad, BIOS, RAM
   both cores: std only, no I/O, no threads, no unsafe
```

`gb-core` is a library with one handle, `GameBoy`:

```rust
GameBoy::new(cartridge, Model::Dmg | Model::Cgb)
gb.step() -> u32            // one CPU instruction; returns T-cycles
gb.run_frame()              // until the PPU finishes a frame
gb.framebuffer() -> &[u32]  // 160x144, 0x00RRGGBB
gb.set_buttons(Buttons)     // joypad state
gb.drain_audio(&mut Vec<f32>)   // interleaved stereo
gb.save_ram() / load_save_ram(..)      // battery data
gb.save_state() / load_state(..)       // whole-machine snapshot
```

The core never reads a clock, a file or a random source, so **the same ROM and the same inputs give
the same pictures and audio**. That is what makes recorded playthroughs, hash-based regression tests
and save states reliable. The frontends do the I/O: files, the window, the sound device, wall-clock
time for the real-time clock.

## 2. The timing model (the most important design decision)

Emulated time advances in exactly one place: `Bus::tick`, which steps the timer, PPU, APU, DMA and
serial port by one **M-cycle** (4 T-cycles). Every CPU memory access (`Bus::read`, `Bus::write`)
calls it once; instructions with internal delays call `Bus::idle` for each delay cycle.

```rust
// a CPU instruction is a sequence of bus accesses, e.g. LD A,(HL):
let v = bus.read(hl);   // costs one M-cycle: every component moves forward by 4 T-cycles
```

So an instruction's length is not looked up in a table, it *emerges* from the accesses it makes, and
a component that is polled in the middle of an instruction sees the machine in the right state. The
alternative ("run the instruction, then add its cycle count to everyone") passes simple tests but
cannot pass the timing test ROMs (`instr_timing`, `mem_timing`, Mooneye), and retrofitting it is a
rewrite. Pan Docs' cycle tables are used only to *check* the counts, in unit tests.

In CGB double-speed mode the CPU, timer, serial port and OAM DMA run every M-cycle, while the PPU,
APU and the cartridge clock advance only every second one, so they keep their real-time rate (see
`Bus::tick_one` in `bus.rs`). A VRAM-DMA block additionally stalls the CPU: time passes but its
next access waits (`hdma_stall`).

## 3. Components

| File | Role | Notes |
|---|---|---|
| `lib.rs` | `GameBoy`: wires CPU and bus, public API, save-state container | |
| `cpu/` | SM83: `registers.rs`, `alu.rs`, decode and instructions in `mod.rs` | Opcodes decoded by bit layout `xx yyy zzz`; registers indexed B,C,D,E,H,L,(HL),A |
| `bus.rs` | Memory map, ownership of all components, `tick` | The only place time moves; also OAM-DMA bus conflicts and HDMA stalls |
| `interrupts.rs` | IE / IF | Components call `request()`; they never touch IF directly |
| `timer.rs` | DIV / TIMA / TMA / TAC | DIV is the top byte of a 16-bit counter; TIMA ticks on a falling edge, with the one-cycle reload quirk |
| `dma.rs`, `hdma.rs` | OAM DMA; CGB general and HBlank DMA | These count; the bus performs the copies |
| `ppu/` | LCD registers, mode state machine, `render.rs` scanline renderer, `debug.rs` VRAM views | See below |
| `apu/` | Two square channels, wave, noise, frame sequencer, mixer | Clocked from the timer's system counter; output rate is configurable |
| `joypad.rs`, `serial.rs` | Buttons and the select lines; serial transfer (test ROMs print here) | |
| `cartridge/` | Header parsing, `Mapper` trait, `mbc1.rs`, `mbc3.rs` (with RTC), `mbc5.rs` | See section 5 |
| `io.rs` | Register addresses, power-up values, read masks | Named constants, never magic numbers |
| `state.rs` | Little-endian writer / reader and `StateError` | See section 6 |
| `input_script.rs` | Text format for recorded button presses | Shared by `gb-sdl --record`, `gb-cli --input`, tests |
| `mooneye.rs` | The Mooneye pass/fail register signature | Shared by `gb-cli --mooneye` and the ROM tests |

**Power-up state.** No boot ROM is emulated or shipped. `Cpu::post_boot` and the component
constructors set the register values Pan Docs documents for the end of the boot sequence.

### The PPU

The PPU is a state machine advanced four dots per M-cycle (a frame is 154 lines of 456 dots). At
the end of mode 3, `render::render_line` draws the *whole* visible line from the registers, VRAM and
OAM at that moment. This is the one seam a pixel-FIFO renderer would replace: it would only need to
produce the same finished line. The known cost is that register changes *during* a line, and the
exact length of mode 3 (which depends on SCX and sprites), are not modelled. That accounts for the
failing Mooneye PPU timing ROMs, none of which affect the games tested
([ACCURACY.md](ACCURACY.md)). CGB colour palettes, VRAM banks and tile attributes are in the same
renderer.

## 4. The frontend (`gb-sdl`)

One thread. Each frame: poll SDL events, set the buttons, `run_frame()`, draw, flush the battery
save if due, then wait. Pacing is **audio-driven** when a sound device is open (the queue is kept at
about 50 ms; the wait that keeps it there is what holds 59.73 fps), and timer-driven otherwise,
during pause or slow motion.

| Module | Role |
|---|---|
| `console.rs` | The `Console` trait (what the frontend needs from a core), `Pad` (ten buttons), `open_console` (picks the core by extension), the Game Boy and Game Boy Advance adapters (section 10.5) |
| `main.rs` | Arguments, choosing direct or folder mode, SDL set-up, the list-then-play loop |
| `frontend.rs` | Window, audio device and gamepads shared by the list and the game; status messages |
| `menu.rs` / `library.rs` / `font.rs` | The game list: scanning `games/`, drawing in the 160x144 picture, a built-in 5x7 font |
| `game.rs` | One game session: the per-frame loop, battery save, state slots, recording |
| `layout.rs` | Where files go (beside the ROM, or `saves/` and `screenshots/`) |
| `config.rs` / `input.rs` | `key = value` settings file; key and gamepad bindings; the left stick |
| `save.rs` / `files.rs` | Atomic battery-save writes, state slots |
| `audio.rs` / `pacing.rs` / `video.rs` / `palette.rs` / `png.rs` | Audio queue, timer pacer, integer scaling, DMG colour schemes, a small PNG writer for screenshots |

The game list is drawn into a 160x144 picture (the Game Boy's size), so it shares the window, scaling and
pacing. The picture size comes from the console (`Console::size`); `Frontend::set_picture_size` re-creates the texture when it changes (a windowed window resizes to `scale * size`, fullscreen never does). Leaving a game returns to the list; `Exit::Menu` versus `Exit::Quit` in `game.rs` decides.

## 5. Adding a cartridge mapper

Cartridges implement the small `Mapper` trait in `cartridge/mod.rs`. The ROM bytes stay in
`Cartridge`; the mapper decides which byte an address means, and owns the cartridge RAM and any clock.

1. **Read the hardware description first** (Pan Docs "MBC..." section) and note the register ranges.
2. **Write `cartridge/mbcN.rs`** implementing `Mapper`: `read_rom`, `write_rom` (programs registers),
   `read_ram`, `write_ram`, `save_data` / `load_save` (battery data; a short or long file must never
   panic: `Ram::load` copies what fits), and `save_state` / `load_state` (registers, RAM, any clock).
   Wrap bank numbers to the real ROM size.
3. **Register it** in `Cartridge::from_bytes` (the `match` on the type byte), in `has_battery` /
   `has_rtc` if relevant, and in `CartridgeType::name` (`cartridge/header.rs`). Until a type is
   listed, loading it is refused with `UnsupportedType`, never run with wrong banking.
4. **Test it**: unit tests for the bank arithmetic next to the code (see `mbc1.rs`); a Mooneye
   `emulator-only` ROM if one exists for it; add its type byte to `SUPPORTED` in
   `tests/robustness.rs` and to the save-state tests (`tests/save_state.rs`) so a forgotten field is
   caught. Mapper tests live beside the existing ones; copy their pattern.
5. Update the supported list in the `UnsupportedType` message and in the README.

## 6. Save states

`GameBoy::save_state() -> Vec<u8>` / `load_state(&[u8]) -> Result<(), StateError>`. The format is a
header (magic `GBST`, version, model, CGB-mode flag, a hash of the cartridge header, payload length,
a checksum) followed by every component's fields, written by hand in a fixed order by `save_state`
and read back by `load_state` (`state.rs`). There is no serde: the core has no dependencies, and an
explicit field list makes a forgotten field visible in review.

- A state holds everything that changes the machine's future, including both framebuffers. It does
  **not** hold the ROM, the audio output queue (loading must not replay stale samples), or
  frontend settings.
- A failed load leaves the machine unchanged (a backup is restored). A state for another ROM or
  model, a truncated or corrupt file, or a different format version is an `Err`, never a panic.
- **When you add a field to any component**, add it to both its `save_state` and `load_state`, and
  bump `STATE_VERSION` in `lib.rs` if the layout changed. `tests/save_state.rs` saves at awkward moments
  (mid-frame, mid-DMA, mid-HDMA, with timers about to fire) and compares what happens afterwards, so
  a forgotten field shows up as a difference.
- **GBA (phase G11):** `Gba::save_state` / `load_state` in `crates/gba-core/src/lib.rs` use the same design: magic
  `GBAS`, version, BIOS mode and image hash, a hash of the cartridge header plus the ROM size, payload length,
  FNV-1a checksum, then `Cpu` and `Bus` (which writes every component in a fixed order). A loaded state must also
  have its scheduled events after its cycle count (`schedule_ok` in the PPU, APU and timers). The RTC's host-time
  base is a session setting and is not saved. Tests: `crates/gba-core/tests/save_state.rs`; the field audit and the
  sensitivity table are in [log/gba-11.md](log/gba-11.md).

## 7. Tests: how a claim becomes true

Tests are the source of truth for hardware behaviour (CLAUDE.md section 6).

| Kind | Where | Pass criterion |
|---|---|---|
| Unit tests | next to the code | ALU flags, timer edge cases, mapper bank maths, ... |
| Blargg | `tests/cpu_instrs.rs`, `blargg_timing.rs`, `dmg_sound.rs`, `cgb_sound.rs` | Text on the serial port or in cartridge RAM ("Passed") |
| Gameboy Doctor | `tests/doctor_trace.rs` | One line per instruction diffed against a known-good log |
| Mooneye | `tests/mooneye.rs` | Registers B,C,D,E,H,L = 3,5,8,13,21,34 at `LD B,B` |
| acid2 and screenshots | `gb-cli/tests/acid2.rs` | Final frame equals a reference PNG |
| Determinism and save states | `tests/determinism.rs`, `save_state.rs`, `save_roundtrip.rs` | Identical hashes and bytes after a round trip |
| Robustness | `tests/robustness.rs` | Corrupt ROMs, saves and states: error or harmless play, never a panic |
| Local game checks | `tests/gb_local.rs` | Recorded playthroughs reach the owner-approved picture hashes (skips without the ROM) |

Third-party ROMs are never committed: `scripts/fetch_test_roms.sh` downloads a pinned release and
verifies its SHA-256. **A ROM test must skip with a message, not fail, when its ROM is absent**;
`scripts/run_all_tests.sh` shows the skips in a SKIPPED column so a missing ROM cannot pass as green.

**Adding a test suite**

1. Find the ROMs in the pinned bundle (or bump the pin in `fetch_test_roms.sh` and
   [REFERENCES.md](REFERENCES.md) together).
2. Write `crates/gb-core/tests/<name>.rs` using the helpers in `tests/common/mod.rs`:
   `run_rom`, `run_blargg_ram`, `run_mooneye_rom`, `mooneye_sweep`. They return `None` (and print
   `SKIP`) when the ROM is missing.
3. Choose the criterion above. For a suite with known failures, **record** the exact set that passes
   today and assert it does not change, rather than weakening the test (see `tests/mooneye.rs`).
4. Run `scripts/run_all_tests.sh`, paste the new row into [ACCURACY.md](ACCURACY.md).

## 8. Debugging a wrong picture or a failing test

In order (CLAUDE.md section 8): reproduce headlessly with `gb-cli` and a frame or instruction limit;
for CPU bugs diff a Gameboy Doctor trace (`gb-cli --trace`), where the first differing line is the
bug; narrow with Blargg's individual ROMs; dump state (`--screenshot`, `--dump-tiles`,
`--dump-bgmap-*`); compare behaviour (never code) with a reference emulator; add a regression test.

## 9. Where it is deliberately simple

- Scanline PPU, not pixel-FIFO (section 3).
- The APU is the DMG model for both consoles; a few CGB-only audio details are not modelled.
- Mappers: ROM only, MBC1, MBC3, MBC5. Anything else is refused.
- No link cable (on either console), no rewind, no fast-forward, no shaders.

The Game Boy Advance core's simplifications are in section 10.7. The full, measured list of what fails and why is [ACCURACY.md](ACCURACY.md).

## 10. The Game Boy Advance core (`gba-core`)

`gba-core` follows the same rules as `gb-core` (CLAUDE.md section 4): standard library only, no
I/O, no threads, no `unsafe`, deterministic. Hardware facts come from GBATEK and the test ROMs
([REFERENCES.md](REFERENCES.md)). The public API (`lib.rs`) mirrors the Game Boy one:

```rust
Gba::new(cartridge, GbaConfig { bios: Bios::Hle | Bios::Image(bytes) })
gba.step() -> u32               // one CPU instruction (or one halted step); returns cycles
gba.run_frame()                 // until VBlank starts
gba.framebuffer() -> &[u32]     // 240x160, 0x00RRGGBB
gba.set_keys(Keys)              // ten buttons, including L and R
gba.drain_audio(&mut Vec<f32>)  // interleaved stereo
gba.save_data() / load_save_data(..) / take_save_dirty()   // SRAM, Flash or EEPROM contents
gba.save_state() / load_state(..)                          // whole-machine snapshot
gba.set_rtc_base(..) / rtc_offset() / set_rtc_offset(..)   // the frontend feeds the clock
gba.take_warnings() -> Vec<String>                         // one-time notes for the user
```

Every component is a private module; tools reach the machine only through this API (plus the
`debug_*` views that `gba-cli`'s dumps use).

### 10.1 Timing: a cycle-accounted bus with an event horizon

The clock is 16,777,216 Hz and a frame is 280,896 cycles. As on the Game Boy, time moves only in
`Bus::tick`: every CPU access asks `Bus::access_cost` for its cost from the address, the width and
whether it is sequential (the region's wait states from `WAITCNT`, a 16-bit bus charging two
accesses for a word, the prefetch buffer for code from the cartridge), performs the access and
then ticks; internal cycles (multiplies, register-specified shifts, LDM/STM, branches) are
`bus.idle(n)`. No instruction timing is tabulated: `cpu/tests.rs` checks that the counts that
emerge match GBATEK's table.

Ticking every component on every cycle would be slow, so `tick` only adds the cycles and compares
them with `next_event`, the cycle of the earliest scheduled event (the PPU's line start and
HBlank start, timer overflows, the APU's frame sequencer). Real work happens only there, at the
exact cycle. The invariants are in the module comment of `bus.rs`; a test-only reference mode
steps everything cycle by cycle and must give identical results. DMA has no event of its own:
triggers mark channels active and `Gba::step` runs them at the next instruction boundary.

### 10.2 Components

| File | Role | Notes |
|---|---|---|
| `lib.rs` | `Gba`: wires CPU and bus, public API, save-state container | |
| `cpu/` | ARM7TDMI: `registers.rs` (banked modes), `arm.rs`, `thumb.rs`, `alu.rs` (shifter, flags) | The three-stage pipeline is modelled literally (`pipeline[0]` executes, `r[15]` is the next fetch), so R15 reads give +8 / +4 without special cases. Decoded with `match` on bit fields |
| `bus.rs` | Memory map, open bus, access costs, ownership of every component, `tick` | `decode` is the one region/mirror decision |
| `prefetch.rs` | Game Pak prefetch buffer | Rules from the alyosha-tas READMEs and G12 experiments |
| `io.rs` | Named table of every I/O register: address, width, read/write masks | |
| `interrupts.rs`, `keypad.rs`, `timer.rs` | IE/IF/IME, KEYINPUT/KEYCNT, four timers with cascade | Timers report each overflow's cycle to the sound FIFOs |
| `dma.rs` | Four channels: immediate, VBlank, HBlank and sound-FIFO timing | Each unit is a timed read and write |
| `ppu/` | LCD timing, `render.rs` (BG modes 0-5), `obj.rs` (sprites), `window.rs`, `compose.rs` (priority, blending), `debug.rs` (layer, tile, map and palette views) | Scanline renderer: a whole line is drawn at HBlank start |
| `apu/` | Square, wave and noise channels (adapted from `gb-core`), `fifo.rs` (DirectSound A and B), mixer | A fixed 262,144 Hz mixing grid, caught up lazily, filtered to the output rate |
| `bios.rs`, `bios/` | High-level BIOS: image, post-boot state, `swi.rs` dispatch, `math.rs`, `memory.rs` (CpuSet, BitUnPack), `decompress.rs` (LZ77, Huffman, RL, Diff), `reset.rs` | See 10.3 |
| `cartridge/` | Header, backup detection and chips (`sram.rs`, `flash.rs`, `eeprom.rs`), `gpio.rs` and `rtc.rs` | See 10.4 |
| `state.rs` | Little-endian writer and reader, FNV-1a checksum, `StateError` | Same design as section 6 |
| `input_script.rs` | The recorded-input text format | Shared by `gb-sdl --record`, `gba-cli --input`, tests |

**Power-up state.** No BIOS boot is run: `bios::post_boot_state` and `post_boot_io` set the state
the real BIOS leaves behind (CPU in System mode, stack pointers, POSTFLG, SOUNDBIAS), and the CPU
starts at the cartridge entry 0x08000000.

### 10.3 The high-level BIOS

The 16 KiB BIOS region holds our own small, hand-assembled ARM image (`bios.rs`): the exception
vectors, an IRQ handler shaped like GBATEK's listing (it saves registers, calls the game's handler
whose address is at 0x03007FFC, and returns), the SWI return `movs pc, lr` and the IntrWait loop.
When the CPU takes an SWI, `bios/swi.rs` runs the service in Rust on the CPU registers and
continues at that return, so the mode switches and the return are real. IntrWait and
VBlankIntrWait are ARM code in the image, so interrupts nest inside them as on hardware. The four
"BIOS latch" values that games can read back are data words in the image (documented by GBATEK);
nothing else comes from a real BIOS. A user's own dump (`Bios::Image`) replaces the image and runs
for real. Unimplemented services (sound driver, MultiBoot, HardReset) warn once and return.

### 10.4 Cartridges, backup chips and the clock

`Cartridge::from_bytes` accepts any image from 192 bytes (the header) to 32 MiB; a bad logo or
check byte is only a warning. The backup type comes from the ID string a game's save library
leaves in the ROM (`SRAM_V`, `FLASH_V`, `FLASH512_V`, `FLASH1M_V`, `EEPROM_V`, word aligned;
`detect_backup` in `cartridge/backup.rs`). Unknown means no backup and a visible warning. There is
no per-game table.

Each chip implements the `BackupChip` trait (`read`, `peek`, `write`, `save_data`, `load_save`,
`take_dirty`, `save_state`, `load_state`); `BackupMemory` is the enum the bus holds. SRAM is plain
memory on an 8-bit bus; Flash is a command state machine (unlock sequence, ID mode, erase,
program, bank switch for 128 KiB); EEPROM is a serial protocol driven by DMA3, whose size (512 B or
8 KiB) is learned from the first transfer's length or from the save file.

**Adding a backup type:**
1. Read GBATEK's description and note the command sequences and sizes.
2. Write `cartridge/<chip>.rs` implementing `BackupChip`; a wrong-size save file is a `SaveError`
   that changes nothing, never a panic.
3. Add its ID string to `IDS` and a variant to `BackupType` (`backup.rs`) and `BackupMemory`
   (`cartridge/mod.rs`), and its save sizes to the frontend's `Console::check_save_size`.
4. Test it: unit tests of the state machine next to the code, a save round trip in
   `tests/saves.rs`, an awkward-moment case in `tests/save_state.rs`, and its ID string in
   `BACKUP_IDS` in `tests/robustness.rs`.

The GPIO port at 0x080000C4-0x080000C9 is present on every cartridge (harmless when unused);
behind it sits the S-3511 real-time clock (`rtc.rs`). The chip shows `base + offset + emulated
seconds`: the frontend stamps `base` with the host time when a game starts, a game setting the
clock changes only `offset`, and `gb-sdl` keeps the offset in `saves/<game>.rtc`. Headless runs
use a fixed base, so they stay deterministic.

### 10.5 How the frontend runs it

`gb-sdl` holds a `Box<dyn Console>` (`console.rs`); `open_console` picks `GbaConsole` for `.gba`
files. The adapter maps the ten pad buttons to `Keys` and reports the 240x160 picture size, the
six mutable sound channels, the accepted save sizes and the clock offset. Everything else (game
list, pacing, saves, states, screenshots) is shared with the Game Boy.

### 10.6 Adding a GBA test suite

1. Pin the source in `scripts/fetch_gba_test_roms.sh` (a commit plus a SHA-256 per file; trust on
   first use) and describe it, with its licence and pass criterion, in [REFERENCES.md](REFERENCES.md).
   Read the pass criterion from the ROM's own source or README.
2. Write `crates/gba-core/tests/<name>.rs` with the helpers in `tests/common/mod.rs`: `rom_bytes`
   (prints `SKIP` and returns `None` when the ROM is absent), `run_until_idle` (stops at the
   final branch-to-self loop) and `check_jsmolka` (a verdict register). Hand-assembled programs
   use `tests/common/asm.rs` (`RomBuilder`, `Asm`).
3. For a suite with known failures, record the exact outcome per ROM and assert it does not
   change (see `tests/alyosha_sweep.rs`).
4. Run `scripts/run_all_tests.sh` and paste the new row into [ACCURACY.md](ACCURACY.md).

### 10.7 Where the GBA core is deliberately simple

- Scanline renderer: register changes in the middle of a line, and CPU stalls when the CPU and
  the PPU use video memory at the same moment, are not modelled.
- The BIOS services take a fixed, approximate number of cycles; the affine services cap absurd
  item counts (a garbage count would otherwise freeze the frontend inside one step).
- IRQ latency and the timer start delay are 0 (unverified; the timing ROMs that probe them are
  triaged as low impact in [ACCURACY.md](ACCURACY.md)).
- No link cable, no cartridge sensors (solar, tilt, gyro, rumble).
