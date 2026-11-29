> **ARCHIVED (Game Boy project, finished 2026-11-17; git tag `game_boy_emulator_released`).** Kept for history and for the lessons it holds. The live instructions are `CLAUDE.md` and `PROGRESS.md` at the repository root. Do not follow this file for new work.

# PROGRESS

**Current phase:** 9 Cleanup (dead code and documentation). Phase 8 is complete except for one owner check (see "Phase 8 gate" at the end). **Last updated:** 2026-11-17.

## Where things stand (read this first)
- **The Game Boy / Game Boy Color emulator is functionally finished.** Passes Blargg `cpu_instrs`/timing, the gated Mooneye suites, `dmg-acid2` and `cgb-acid2`; plays owner GB ROMs 1 and 2 and owner GBC ROM 1 with saves and RTC on desktop and the Steam Deck. What still fails, and why it does not matter for the games played, is in `docs/ACCURACY.md`.
- **Frontend:** `gb-sdl` shows a game list (`games/` folder), keeps saves in `saves/`, supports pause, reset, slow motion, screenshots, nine save-state slots, DMG colour schemes and a config file. Rewind and fast-forward were built, did not work on the Deck, and were removed (owner decision).
- **Out of scope (decided):** Game Boy Advance (removed 2026-11-17: a different console, so a different project), link cable, netplay, rewind, fast-forward, pixel-FIFO PPU, a debugger.
- **Checks:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `scripts/run_all_tests.sh` (scoreboard), `scripts/check_docs.sh` (markdown links). Build and test in WSL (Windows Smart App Control blocks test executables): `wsl bash -lc "cd /mnt/c/... && CARGO_TARGET_DIR=~/gb-target scripts/run_all_tests.sh"`.
- **Package for the Deck:** `scripts/package_deck.sh` makes `release/gb-sdl-deck.tar.gz`; setup steps in `docs/STEAMDECK.md`.

## Status by phase
- [x] 0 Bootstrap
- [x] 1 CPU  (gate met 2026-11-13, see "Phase 1 — CPU: gate status")
- [x] 2 Bus, timer, cartridge  (gate met 2026-11-14, see "Phase 2" below)
- [x] 3 PPU  (gate met 2026-11-14, owner visual review done, see "Phase 3" below)
- [x] 4 Frontend, input, saves  (gate met; minor untested items: left stick, View/Select, see "Phase 4" below)
- [x] 5 owner GB ROMs 1/2  (gate met with owner waivers: first gym not reached, owner GB ROM 2 not separately tested; owner GB ROM 3 dropped by owner decision 2026-11-15: owner has no owner GB ROM 3 and won't use it)
- [~] 6 APU  (gate met except the Steam Deck audio check, consciously deferred by the owner 2026-11-15; dmg_sound 10 is a documented known failure, see "Phase 6")
- [x] 7 CGB  (gate met 2026-11-16, see "Phase 7 gate"; human gate game is **owner GBC ROM 1**; owner GBC ROM 2 and owner GB ROM 3 dropped: owner has no ROMs for them, decided 2026-11-15)
- [x] 8 Polish / accuracy  (done 2026-11-17 except one owner check on the final package, see "Phase 8 gate")
- [~] 9 Cleanup: dead code and documentation  (replaced the Game Boy Advance phase on 2026-11-17: a GBA emulator is a different project; see `docs/phases/09-cleanup.md`)

## Phase 0 gate
- [x] `cargo build --workspace` — passes (see scoreboard).
- [x] `cargo fmt --all -- --check` — passes.
- [x] `cargo clippy --workspace --all-targets -- -D warnings` — passes.
- [x] `cargo test --workspace` — passes; ROM smoke test ran for real (ROM present).
- [x] `scripts/fetch_test_roms.sh` run, twice (second run is a no-op). `tests/roms/game-boy-test-roms-v7.0/` exists.
- [x] `gb-cli run <rom>` prints the parsed header and exits 0.
- [x] CI configuration committed (`.github/workflows/ci.yml`). **Not yet executed on GitHub**; see Known issues.
- [x] `PROGRESS.md` updated; phase 1 is current.

## Test scoreboard
(Paste real command output lines here. Never write "passes" without running it.)

Commands run on 2026-11-13 (Windows 11, rustc 1.100.0):

```
$ cargo fmt --all -- --check
fmt exit 0

$ cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.19s
clippy exit 0

$ cargo test --workspace
test result: ok. 6 passed; 0 failed   (gb-cli)
test result: ok. 8 passed; 0 failed   (gb-core cartridge::header)
test result: ok. 2 passed; 0 failed   (gb-core tests/harness_smoke.rs)
test exit 0

$ bash scripts/fetch_test_roms.sh          (first run)
checksum OK (b9a9d7a1075aa35a3d07c07c34974048672d8520dca9e07a50178f5860c3832c)
extracted 4510 ROM files into .../tests/roms/game-boy-test-roms-v7.0
exit 0
$ bash scripts/fetch_test_roms.sh          (second run)
test ROMs already present and verified: .../tests/roms/game-boy-test-roms-v7.0
exit 0

$ cargo run -p gb-cli -- run tests/roms/.../blargg/cpu_instrs/cpu_instrs.gb
title:        CPU_INSTRS
cgb flag:     0x80 (CGB enhanced, also runs on DMG)
cart type:    0x01 MBC1
rom size:     65536 bytes
ram size:     0 bytes
header sum:   0x3B stored, 0x3B computed -> OK
exit 0

Expected failures, checked on purpose:
$ scripts/fetch_test_roms.sh with a wrong SHA-256 (scratch copy)  -> "error: SHA-256 mismatch", download deleted, exit 1
$ scripts/fetch_test_roms.sh with an unreachable URL (scratch copy) -> instructions printed, exit 0
$ gb-cli run cpu_instrs.gb --max-instructions 1000 --expect-serial Passed
serial check FAILED: "Passed" not found. stopped after 1000 instructions, PC=0x0100   (exit 1, expected: no CPU yet)
$ gb-cli run cpu_instrs.gb --frames 1 --compare cpu_instrs-dmg-cgb.png
compare FAILED: 21465 pixels differ from ...                                          (exit 1, expected: no PPU yet)
```

| Suite | ROM | Result | Date |
|---|---|---|---|
| Harness + unit | (none) | 16 tests pass (6 cli, 8 header, 2 harness) | 2026-11-13 |
| Blargg cpu_instrs | `blargg/cpu_instrs/cpu_instrs.gb` | not run for correctness: CPU not implemented (phase 1) | 2026-11-13 |

## Decisions log
- **Branch:** `master` is the only branch and the target for PRs, per the owner's decision (2026-11-13). Phase 0 is committed on `master`, tracking `origin/master`.
- **Line endings:** `.gitattributes` forces LF (`* text=auto eol=lf`) and marks ROM/image files as binary. Added first so shell scripts stay LF on Windows checkouts and on the Linux CI runner.
- **Cargo.lock is committed** (not ignored): the workspace ships binaries.
- **Dependencies added** (CLAUDE.md §2 requires a one-line justification each):
  - `clap` 4 (derive): argument parsing for `gb-cli`.
  - `png` 0.17: writing screenshots and reading reference images for `--compare`.
- **gb-sdl** is an empty placeholder with no dependencies, per user choice. It will depend on `sdl2` in phase 4.
- **Test ROMs are pinned:** `c-sp/game-boy-test-roms` v7.0, verified by SHA-256 `B9A9D7A1…C3832C`. GitHub publishes no digest for this asset, so I computed the hash from the first download. This is trust-on-first-use: it protects against later changes to the release, not against a compromised first download. Source and hash are in `docs/REFERENCES.md`.
- **`--mooneye` and `--trace` fail with exit 2** until the CPU exists. I chose not to emit fake register values, which would look like real output.
- **Placeholder `GameBoy::pc()` returns 0x0100** (the post-boot value from Pan Docs), so failure messages show a plausible PC. Phase 1 replaces it.
- **Commit trailers:** commits in this repo carry no `Co-Authored-By` lines, per the user's instruction.
- **Commit granularity:** the workspace, the `gb-core` header parser and the `gb-cli` runner were committed together (`45d8004`), because each crate needs the others to compile.

## Known issues
- **CI:** the owner confirmed on 2026-11-14 that CI runs OK on GitHub (includes the Doctor-log fetch step).
- **`cargo test` output hides SKIP lines** unless run with `-- --nocapture`. The harness prints them to stdout, which the test runner captures for passing tests.
- The "stopped after N instructions" line also appears for frame-only runs, where it reads 0 instructions. Cosmetic only.
- The SKIP path shows a mixed `\` and `/` path on Windows. Cosmetic only.

## Open questions for the human
- None outstanding. Resolved 2026-11-13: commit `cb635f9` ("remove co authoring", three lines in `CLAUDE.md`) is intended and is left as is; PRs target `master`.

## Phase 1 — CPU: gate status (2026-11-13)
Environment: Windows Smart App Control blocks freshly built test executables, so all builds and tests below were run in **WSL Ubuntu** (rustc/cargo 1.100.0, build output in `~/gb-target`, sources read from the Windows tree). No workaround for the block was attempted.

- [x] Unit tests for ALU/flag logic: `alu.rs` checks ADD/ADC/SUB/SBC against a slow reference for all 256x256x2 operands.
- [x] Each Blargg `cpu_instrs/individual/01..11` prints `Passed`.
- [x] Combined `cpu_instrs.gb` passes, using the minimal MBC1 (ROM banking only).
- [x] Doctor trace diff clean for 01..11 (`crates/gb-core/tests/doctor_trace.rs`; line counts below).
- [x] Automated `cargo test` runs the individual ROMs and the combined ROM (`tests/cpu_instrs.rs`), skipping if absent.
- [x] Scoreboard has real result lines (below).

### Phase 1 scoreboard (real output)
```
$ cargo test --workspace            (WSL)
test result: ok. 6 passed; 0 failed    (gb-cli)
test result: ok. 42 passed; 0 failed   (gb-core unit: registers, alu, bus, timer, mbc1, cpu, header)
test result: ok. 12 passed; 0 failed   (gb-core tests/cpu_instrs.rs)
test result: ok. 11 passed; 0 failed   (gb-core tests/doctor_trace.rs, 49 s)
test result: ok. 2 passed; 0 failed    (gb-core tests/harness_smoke.rs)
$ cargo clippy --workspace --all-targets -- -D warnings     -> no output (clean)
$ cargo fmt --all -- --check                                 -> fmt-ok

$ cargo test -p gb-core --test cpu_instrs -- --nocapture
01-special.gb: Passed after 1300335 instructions
02-interrupts.gb: Passed after 203515 instructions
03-op sp,hl.gb: Passed after 1109862 instructions
04-op r,imm.gb: Passed after 1304206 instructions
05-op rp.gb: Passed after 1804828 instructions
06-ld r,r.gb: Passed after 284713 instructions
07-jr,jp,call,ret,rst.gb: Passed after 337852 instructions
08-misc instrs.gb: Passed after 265332 instructions
09-op r,r.gb: Passed after 4461822 instructions
10-bit ops.gb: Passed after 6756163 instructions
11-op a,(hl).gb: Passed after 7471202 instructions
cpu_instrs.gb (combined): Passed after 24914321 instructions

$ gb-cli run cpu_instrs.gb --max-instructions 80000000 --serial --expect-serial Passed
cpu_instrs
01:ok  02:ok  03:ok  04:ok  05:ok  06:ok  07:ok  08:ok  09:ok  10:ok  11:ok
Passed all tests
serial check passed: found "Passed"

$ cargo test -p gb-core --test doctor_trace -- --nocapture    (matching lines per ROM)
01: 1256633   02: 161057   03: 1066160   04: 1260504   05: 1761126   06: 241011
07: 587415    08: 221630   09: 4418120   10: 6712461   11: 7427500    (all: 11 passed; 0 failed)

$ gb-cli run "06-ld r,r.gb" --max-instructions 241011 --trace /tmp/t6.log ; cmp /tmp/t6.log 6.log
241011 /tmp/t6.log
TRACE IDENTICAL to Doctor log 6
```
Note: each Blargg ROM was first run through `gb-cli` and passed on the first attempt; the Doctor test then found three *convention* differences (below), not CPU bugs.

### Phase 1 decisions
- **Timing:** every bus access ticks 4 T-cycles, no cycle tables. A `read`/`write` ticks *before* the access happens. Revisit in phase 2 with `mem_timing` if a ROM disagrees.
- **Minimal timer (`timer.rs`) is a stand-in. Phase 2 MUST REPLACE it with the accurate falling-edge implementation** (DIV/TIMA/TMA/TAC; delayed TMA reload; TAC-write glitches). Added at the owner's request because 02-interrupts needs a timer interrupt; this slightly extends the phase file's "timer out of scope".
- **Minimal MBC1 (`cartridge/mbc1.rs`)** has ROM banking only (5-bit register); phase 2 replaces it with the full MBC1 plus MBC3/5, RAM, RTC.
- **Mapper trait** has `read_rom/write_rom/read_ram/write_ram/save_data/load_save`; `Cartridge` holds a `Box<dyn Mapper>` and no longer derives `Clone`.
- **STOP** is treated as a 2-byte NOP (low-power mode is not needed yet).
- **Interrupt dispatch** picks the vector after the high-byte push (jumps to 0x0000 if IE was cleared by it).
- **Gameboy Doctor conventions** (in `--trace` and `doctor_trace.rs` only; normal emulation follows hardware):
  1. LY reads a constant 0x90 in "doctor mode" (there is no PPU yet).
  2. IF reads **without** its unused upper bits in doctor mode. Real hardware (and normal mode here) reads them as 1; Doctor's reference emulator does not.
  3. Doctor logs have one line per *instruction*: no line for the state right after an interrupt dispatch, none for idle HALT cycles, but one line for the state after HALT itself. `Cpu::is_trace_point` encodes that.
- **Doctor logs** are fetched by a separate `scripts/fetch_doctor_logs.sh` (not by extending `fetch_test_roms.sh`), pinned to `robert/gameboy-doctor` commit `cc742777…` with per-file SHA-256 (trust on first use, computed 2026-11-13). Output in gitignored `tests/roms/gameboy-doctor/`. CI runs it before the tests.
- **`[profile.test] opt-level = 3`** in the workspace `Cargo.toml`: the ROM tests run ~25M instructions and the Doctor diffs ~25M lines.
- **LY stand-in was not needed**: Blargg cpu_instrs does not wait on LY, so no fake LY exists outside doctor mode.

### Phase 1 known issues
- `unzip` is now installed in WSL (owner, 2026-11-14), so the fetch scripts run there too. Earlier fetches were run from Git Bash.
- `--mooneye` is still unimplemented (exit 2); it belongs to phase 2's gate.
- `halt_bug` ROM and the other Blargg suites (`instr_timing`, `mem_timing`, `halt_bug`) have not been run; they are phase 2 gates. Only the HALT-bug unit test exists.

## Phase 2 — Bus, timer, DMA, cartridge: gate status (2026-11-14)
Environment as phase 1 (WSL Ubuntu, rustc 1.100.0).

- [x] All phase 1 tests still pass (cpu_instrs individual + combined, Doctor diffs 01..11).
- [x] Blargg `instr_timing`, `mem_timing`, `mem_timing-2` pass.
- [x] Mooneye `acceptance/timer`, `oam_dma`, `interrupts`, `bits`, `emulator-only/mbc1`, `mbc5`: all DMG-compatible ROMs pass.
- [x] MBC3 unit-tested (bank math, RAM banks, RTC latch, carries, day overflow/halt, save footer).
- [x] Timer unit tests: falling edges (DIV write, TAC enable/clock-select), TIMA overflow window.

```
$ cargo test --workspace   (WSL)
test result: ok. 6 passed   (gb-cli)
test result: ok. 87 passed  (gb-core unit)
test result: ok. 3 passed   (tests/blargg_timing.rs)
test result: ok. 12 passed  (tests/cpu_instrs.rs)
test result: ok. 11 passed  (tests/doctor_trace.rs, 37 s)
test result: ok. 2 passed   (tests/harness_smoke.rs)
test result: ok. 6 passed   (tests/mooneye.rs)
$ cargo clippy --workspace --all-targets -- -D warnings   -> clean;  cargo fmt --all -- --check -> fmt-ok

$ cargo test -p gb-core --test mooneye -- --nocapture --test-threads=1
acceptance/bits: 3 passed, 0 failed          acceptance/interrupts: 1 passed, 0 failed
acceptance/oam_dma: 3 passed, 0 failed       acceptance/timer: 13 passed, 0 failed
emulator-only/mbc1: 13 passed, 0 failed      emulator-only/mbc5: 8 passed, 0 failed
$ cargo test -p gb-core --test blargg_timing -- --nocapture
instr_timing: Passed   mem_timing: "01:ok 02:ok 03:ok Passed"   mem_timing-2: status 0x00 after 1224704 instructions, "Passed"
```
Extra, not gated (cli loop, DMG-compatible Mooneye ROMs in `acceptance/` root, `instr`, `interrupts`, `serial`): 18 pass, 13 fail. Failing: add_sp_e_timing, call_cc_timing, call_timing, di_timing-GS, halt_ime0_ei, halt_ime0_nointr_timing, halt_ime1_timing2-GS, jp_cc_timing, jp_timing, ld_hl_sp_e_timing, ret_cc_timing, ret_timing, reti_timing. Not investigated (out of the gate); the pattern (jp/call/ret/add sp timing) suggests the *order* of internal-delay M-cycles versus bus accesses inside those instructions. Worth a look in phase 8 (accuracy). `oam_dma_start/restart/timing` pass.

### Phase 2 decisions
- **Mooneye runner** (`gb_core::mooneye`, used by `gb-cli --mooneye --max-instructions N` and `tests/mooneye.rs`): pass = `LD B,B` executed with B,C,D,E,H,L = 3,5,8,13,21,34; 0x42 x6 = fail; no `LD B,B` in budget = timeout.
- **DMG filter rule** (README "Test naming", `mooneye::dmg_compatible`): no suffix = run; suffix made of group letters G/S/C/A runs iff it contains `G` (dmg+mgb); `dmg`/`dmgABC`/`dmgABCmgb` run; `dmg0` (first silicon, other power-up values), `mgb`, `sgb*`, `cgb*`, `agb*`, S-only, C-only, A-only are "skipped: other hardware", never counted as failures. Unit-tested.
- **Test-only LY stand-in (owner decision 2026-11-14):** Mooneye's startup code busy-waits for LY = 0x8F then 0x90 (twice), so a constant LY hangs. `Bus::set_ly_stub` makes LY free-run as `(cycles / 456) % 154`; no modes/STAT/interrupts. Enabled only by `run_mooneye`. **Done in phase 3: the real PPU replaced it and `ly_stub` is deleted.**
- **Bus tick ordering decided by tests (2026-11-14):** the CPU access now happens *before* the M-cycle tick (read: peek then tick; write: poke then tick). Experiment over the four read/write orderings: tick-first for both (phase-1 design) passed 12/13 timer ROMs (rapid_toggle failed); access-first for reads only or writes only failed 5-6 timer ROMs and all of Blargg instr/mem timing; access-first for both passed 13/13 timer ROMs and Blargg. Recorded in a comment on `Bus::read`.
- **Timer:** 16-bit counter stepped 4 per M-cycle, post-boot counter 0xABCC (DIV = 0xAB); TIMA falling edge, one-cycle overflow window, reload next cycle. 0xABCC worked with all 13 Mooneye timer ROMs.
- **OAM DMA:** first byte copied 2 M-cycles after the write cycle; a restart lets the old transfer run through the start-up delay; while active the CPU reads 0xFF / ignores writes for everything below 0xFF00 (HRAM, I/O and IE stay accessible); source pages 0xE0-0xFF mirror 0xC0-0xDF.
- **Interrupt dispatch:** the vector is chosen after the high-byte push and before the low-byte push (needed for `ie_push`); a cancelled dispatch jumps to 0x0000 without clearing IF.
- **Joypad:** `Buttons` bit set = pressed: RIGHT 0, LEFT 1, UP 2, DOWN 3, A 4, B 5, SELECT 6, START 7.
- **Serial:** every internal-clock transfer start captures SB (test output); the transfer completes after 4096 T-cycles with SB = 0xFF, SC bit 7 cleared and the serial interrupt. External clock never completes.
- **I/O registers:** every register has a named constant, DMG post-boot value and read mask (`io.rs`). OBP0/OBP1 power up as 0xFF (undefined in Pan Docs). Unmapped registers read 0xFF.
- **Cartridge:** ROM only, MBC1 (+ multicart detection: 1 MiB with the Nintendo logo at banks 0x10/0x20/0x30), MBC3 (+RTC), MBC5. Other types fail with `CartridgeError::UnsupportedType` (MBC2, HuC1/3, MBC6/7, ROM+RAM types 0x08/0x09 are not supported). RAM wraps inside its real size (2 KiB RAM is mirrored).
- **RTC save format (verified first, per owner):** BGB's documented footer (https://bgb.bircd.org/rtcsave.html) is also used by VBA-M and others: RAM, then 48 bytes = live seconds/minutes/hours/days-low/days-high as five little-endian u32 (value in the low byte), the same five latched, then a u64 Unix timestamp. Old VBA writes 44 bytes (u32 timestamp); we load both and write 48. I could confirm the 44/48 sizes, the little-endian dwords and the offsets of the latched days (32/36) and timestamp (40/44); the exact order of the first ten registers is from memory and matches those offsets. **Not verified against a real file from another emulator**: if you have a save from BGB/VBA-M/mGBA, try loading it. The timestamp is written as 0 and ignored on load (the core has no wall clock; a wall-clock mode comes in phase 4/8).
- **RTC time base:** emulated cycles (1 s = 1,048,576 M-cycles); halt bit stops it; day counter wraps at 512 with the carry flag set.
- **Blargg newer ROMs** (mem_timing-2) report through cartridge RAM (signature DE B0 61 at 0xA001, status at 0xA000, text at 0xA004) rather than serial; `run_blargg_ram` in `tests/common` reads it.

### Phase 2 known issues
- `mbc3-tester` and `rtc3test` ROMs not run: their pass criterion is a screenshot (needs the PPU). Not gated.
- `unused_hwio` and the other register tests only check the registers that exist; APU/PPU registers are plain storage until their phases.
- Writes to ROM/RAM during OAM DMA are dropped for the whole range below 0xFF00, which is simpler than the real per-bus conflict behaviour.
- The 13 non-gated Mooneye ROMs listed above fail.

## Phase 3 — PPU (DMG graphics): gate status (2026-11-14)
Environment as before (WSL Ubuntu, rustc 1.100.0).

- [x] `dmg-acid2` matches the reference exactly via `gb-cli --compare` (first attempt after sprites landed).
- [x] Mooneye `acceptance/ppu`: recorded below, 6 of 12 pass; no regression elsewhere.
- [x] Blargg `instr_timing`, `mem_timing`, `mem_timing-2`, cpu_instrs, Doctor diffs and all phase-2 Mooneye groups still pass.
- [x] **Owner review of screenshots** (human gate item, confirmed by owner 2026-11-14): see "Screenshots to review".
- [x] `cargo test` includes acid2 as an automated screenshot test (`crates/gb-cli/tests/acid2.rs`, drives the real `gb-cli` binary).

```
$ cargo test --workspace   (WSL)
test result: ok. 7 passed    (gb-cli unit)
test result: ok. 3 passed    (gb-cli tests/acid2.rs: dmg-acid2, wrong-frame-must-fail, 4 scribbltests)
test result: ok. 123 passed  (gb-core unit: ppu, ppu::render, ppu::debug, bus, ...)
test result: ok. 3 passed    (tests/blargg_timing.rs)
test result: ok. 12 passed   (tests/cpu_instrs.rs)
test result: ok. 11 passed   (tests/doctor_trace.rs, 37 s)
test result: ok. 2 passed    (tests/harness_smoke.rs)
test result: ok. 7 passed    (tests/mooneye.rs: 6 phase-2 groups + ppu recorded)
$ cargo clippy --workspace --all-targets -- -D warnings   -> clean;  cargo fmt --all -- --check -> fmt-ok

$ gb-cli run dmg-acid2.gb --frames 10 --compare dmg-acid2-dmg.png
compare passed: final frame matches .../dmg-acid2/dmg-acid2-dmg.png
$ gb-cli run dmg-acid2.gb --frames 1 --compare dmg-acid2-dmg.png     (control: must fail)
compare FAILED: 10191 pixels differ from .../dmg-acid2-dmg.png

$ scribbltests (120 frames, --compare against shipped DMG-valid references)
lycscx, lycscy, scxly, palettely: compare passed (all four)
```

### Mooneye `acceptance/ppu` scoreboard (recorded, not gated; 6 pinned as regression guards in `tests/mooneye.rs`)
| ROM | Result |
|---|---|
| intr_1_2_timing-GS | PASS |
| intr_2_0_timing | PASS |
| intr_2_mode0_timing | PASS |
| intr_2_mode3_timing | PASS |
| intr_2_oam_ok_timing | PASS |
| stat_irq_blocking | PASS |
| hblank_ly_scx_timing-GS | FAIL (needs SCX-dependent mode 3 length) |
| intr_2_mode0_timing_sprites | FAIL (needs sprite-dependent mode 3 length) |
| lcdon_timing-GS | FAIL (LCD-on first-line timing is approximate) |
| lcdon_write_timing-GS | FAIL (same) |
| stat_lyc_onoff | FAIL (LYC/LCD-off edge cases not modelled) |
| vblank_stat_intr-GS | FAIL (VBlank/mode-2 STAT quirk at line 144 not modelled) |
The failures are exactly the cycle-exact items the phase file puts out of scope; causes above are my reading of the ROM names, not yet investigated.

### Screenshots to review (owner)
Generated with `gb-cli run <rom> --frames 120 --screenshot out.png`. I viewed these and they look right: dmg-acid2 (the face, matches reference), Blargg cpu_instrs text, scribbltests `winpos` (WX/WY labels and tiled window), `fairylake` (parallax-scrolled sunrise). Please run `winpos`, `fairylake` and any ROM you like yourself; there are no reference images for those two.

### Phase 3 decisions
- **Layout:** `ppu/mod.rs` (registers, state machine, STAT), `ppu/render.rs` (`render_line`, the seam for a future pixel FIFO), `ppu/debug.rs` (tile atlas, BG maps). The Bus owns the `Ppu`, which owns VRAM and OAM. `peek` and DMA bypass access blocking; CPU `read`/`write` do not.
- **Palette:** plain greyscale `FF, AA, 55, 00` (dmg-acid2 README requires these values).
- **Timing:** mode 2 = 80 dots, mode 3 fixed at 172, then mode 0. The line is drawn at the end of mode 3, so register writes in mode 3 are not seen on that line.
- **STAT:** one shared line (OR of enabled sources), interrupt on rising edge. DMG write quirk implemented: writing STAT while in HBlank/VBlank or with LY==LYC, with the line low, requests an interrupt. OAM-scan is not part of the quirk. Not yet verified against a ROM (`stat_lyc_onoff` fails for other reasons).
- **LCD on:** restarts at line 0; line 0 has no OAM scan (mode 0 for its first 80 dots). **LCD off:** LY=0, mode 0, screen cleared, a frame boundary every 70224 dots so pacing continues.
- **Frame handling:** `Ppu::back` is drawn into and copied to the visible framebuffer when line 144 starts, so a half-drawn frame is never exposed. `GameBoy::run_frame` steps until that frame-ready flag.
- **Window:** internal line counter advances only on lines where the window was drawn, reset each frame. Drawn when LCDC.5, LY >= WY and WX <= 166.
- **Post-boot position:** the PPU starts at line 0, dot 0 (the real post-boot dot is not documented in Pan Docs). Mooneye ppu tests that pass suggest it is close enough.
- **Test placement:** the acid2 test lives in `gb-cli` (it already depends on `png`), not `gb-core`, which must stay dependency-free.
- **Debug dumps (`gb-cli`):** `--dump-tiles`, `--dump-bgmap-9800`, `--dump-bgmap-9c00`; `--compare` now also reads greyscale PNGs.

### Phase 3 known issues
- Line 153 LY quirk (LY reads 0 early on the last line), OAM bug, and sprite-dependent mode 3 length are not modelled.
- The 13 non-gated Mooneye `acceptance/` root ROMs from phase 2 were not re-run after the PPU change (their CPU-timing causes are unrelated).
- A commit (`867eae9`) was made with one failing PPU unit test; it was fixed in the next commit (`926aeda`). The intermediate commit does not pass `cargo test`.

## Phase 4 — Frontend, input, saves: status (2026-11-14)
Environment as before (WSL Ubuntu, rustc 1.100.0, system libsdl2 2.32.10). **Automated work is done; the gate's human items are open.**

- [x] `gb-sdl <rom> [--scale N] [--fullscreen] [--swap-ab] [--frames N]`: SDL window, 160x144 streaming texture, integer scale + letterbox, F11 fullscreen.
- [x] Pacing (`pacing.rs`, one function): monotonic 16.742 ms deadline, Tab = uncapped.
- [x] Keyboard and gamepad (GameController API, hot-plug, left stick, `--swap-ab`), mapping tables at the top of `input.rs`.
- [x] Saves: `<rom>.sav` beside the ROM, atomic temp+rename, flushed on quit/SIGINT/SIGTERM (SDL_QUIT), focus loss and every 30 s if changed; wrong-size save moved to `.sav.bad`.
- [x] RTC wall-clock mode (frontend only): save footer timestamp, `advance_rtc_seconds` on load. Core default stays deterministic.
- [x] Errors: missing/garbage ROM, unsupported mapper, bad save give a message and exit 1 (2 for bad arguments), no panics.

Human gate items (owner-reported 2026-11-15; I did not verify these myself):
- [x] WSL (WSLg window), owner GB ROM 1: runs smoothly, speed correct, keyboard works, no glitches. **Owner-confirmed.**
- [x] Manual battery save round trip in the frontend (WSL): saved in game, quit, relaunched, Continue restored it. **Owner-confirmed.**
- [x] Steam Deck, Desktop Mode (Konsole): binary built in WSL and copied, runs. **Owner-confirmed.**
- [x] Steam Deck, Game Mode with the `run.sh` setup: owner reports it "works perfectly". **Owner-confirmed, no detail.**
- [x] `docs/STEAMDECK.md` written from the working setup (steps marked confirmed/unconfirmed inside).
- [ ] Gamepad in WSL: not testable (no USB passthrough). Gamepad on the Deck is covered only by the "works perfectly" report.
- [x] Save/Continue round trip on the Deck in Game Mode: opens, saves, reopens fine. **Owner-confirmed 2026-11-15.**
- [x] Deck A = GB A, Deck B = GB B (label matching) in Game Mode. **Owner-confirmed 2026-11-15.**
- [x] Deck Menu (three-line button) = GB Start: opened the in-game menu, used to save. **Owner-confirmed 2026-11-15.**
- [x] Deck D-pad moves around the game and menus. **Owner-confirmed 2026-11-15.**
- [ ] **Open (minor):** left stick (not tested) and View/Select (not reported).
- [x] Game Mode shows the game full screen without `--fullscreen`. **Owner-confirmed 2026-11-15.** (`--fullscreen` itself is still untested in Game Mode and is not needed.)
Gate line "human confirmation it runs on the Deck in Game Mode with built-in controls": met. Remaining open items are minor: left stick and View/Select.

```
$ cargo test --workspace   (WSL)
test result: ok. 7 passed    (gb-cli unit)       test result: ok. 3 passed    (gb-cli tests/acid2.rs)
test result: ok. 124 passed  (gb-core unit)      test result: ok. 3 passed    (blargg_timing)
test result: ok. 12 passed   (cpu_instrs)        test result: ok. 2 passed    (determinism: dmg-acid2, fairylake, 600 frames x2)
test result: ok. 11 passed   (doctor_trace)      test result: ok. 2 passed    (harness_smoke)
test result: ok. 7 passed    (mooneye)           test result: ok. 5 passed    (save_roundtrip: MBC1/3/5 RAM, RTC footer+timestamp)
test result: ok. 14 passed   (gb-sdl: input, pacing, save, video)
$ cargo clippy --workspace --all-targets -- -D warnings -> clean;  cargo fmt --all -- --check -> fmt-ok

$ SDL_VIDEODRIVER=dummy gb-sdl savetest.gb --frames 300     (synthetic MBC1+RAM+battery ROM that writes 0x42 to RAM)
real 0m5.012s            (300 frames at 59.7275 Hz = 5.023 s)
$ xxd savetest.gb.sav | head -1  ->  00000000: 4200 0000 ...   (8192-byte save written on exit)
$ gb-sdl /nonexistent.gb -> "error: cannot read ROM ...", exit 1;  100-byte ROM -> "too small to contain a header", exit 1
$ gb-sdl odd.gb (123-byte .sav, expected ~8192) -> warning, moved to odd.gb.sav.bad, exit 0
```
Headless checks used SDL's dummy video driver, so they prove the loop, pacing and save flush, **not** that a window, keyboard or gamepad work; the owner's real-window results are in the checklist above.

Re-run 2026-11-15 after a clean rebuild of the workspace crates (WSL, ROMs present, only the deliberate missing-ROM smoke test prints SKIP):
```
test result: ok. 7 passed (gb-cli unit)   3 passed (acid2, 0.29s)   124 passed (gb-core unit)   3 passed (blargg_timing)
test result: ok. 12 passed (cpu_instrs, 2.38s)   2 passed (determinism)   11 passed (doctor_trace, 55.13s)
test result: ok. 2 passed (harness_smoke)   7 passed (mooneye)   5 passed (save_roundtrip)   14 passed (gb-sdl)
clippy --all-targets -D warnings: clean;  cargo fmt --all -- --check: fmt-ok
```

### Phase 4 decisions
- **Gamepad face buttons match by label** (2026-11-15): Deck A = GB A, Deck B = GB B. This is *not* the Nintendo physical layout; `--swap-ab` gives that. Earlier plan text claiming it matched the physical layout was wrong and is fixed (phase file, `input.rs` comment).
- **Game Mode launch uses a `run.sh` wrapper** (`cd` to the folder, run `./gb-sdl <rom>` with output to `~/gb_log.txt`); Steam Target = `run.sh`, Start In = the folder, Launch Options empty. Controller layout "Gamepad With Joystick Trackpad"; avoid the TF2 (keyboard/mouse) layout. Details in `docs/STEAMDECK.md`.
- **Build env:** WSL with system `libsdl2-dev` (owner choice); CI installs `libsdl2-dev`. No `bundled` feature.
- **Dependency:** `sdl2` 0.37 for `gb-sdl` (window, texture, keyboard, GameController). No clap in `gb-sdl`: hand-rolled argument parsing.
- **Save location:** `<rom>.sav` beside the ROM (not an XDG dir).
- **Opposite D-pad directions:** both held = neither reported.
- **Pacing:** timer deadline, no vsync, so it works the same on any refresh rate; phase 6 replaces `Pacer` with audio-driven pacing.
- **RTC:** the core never reads the clock; the frontend stamps the footer (`set_save_timestamp`) and advances on load. A halted RTC does not advance; a backwards clock adds 0.
- **Window events:** `--frames N` is still paced (that is how the 5.012 s figure was measured).

### Phase 4 known issues
- **Game Mode instant close, cause UNCONFIRMED.** Launching the binary directly from Steam closed immediately; the wrapper fixed it. Suspects: working directory, relative ROM path, or `--fullscreen` under Game Mode. Nobody isolated which one.
- **WSL test cache gotcha (2026-11-15):** the cached test binaries in `~/gb-target` had a stale baked-in `CARGO_MANIFEST_DIR` (`.../Desktop/Desktop/Desktop/...`), so ROM tests printed SKIP and passed in 0.00 s. `cargo clean -p gb-core -p gb-cli -p gb-sdl` fixed it. If a ROM suite finishes instantly, check for SKIP with `-- --nocapture`.
- Focus-loss flush and hot-plug code paths are untested without real devices.
- A crash (panic) does not flush the save; only quit, signals and the 30 s timer do.
- Save write failures print an error and are retried at the next flush; they do not stop the game.

## Phase 5 — owner GB ROMs 1/2: status (2026-11-15)
Owner GB ROM 3 dropped from scope by owner decision (no ROM, won't use it). `roms/` holds owner GB ROMs 1 and 2.

- [x] `gb_core::input_script`: text format `<frame> <buttons>` (`120 A+START`, `130 -`, `# end N`), parser + `Recorder`, unit-tested (round trip of every button mask). Frame n = n-th `run_frame` since boot; buttons are set before it runs.
- [x] `gb-cli run --input script [--hash-at N,N] [--screenshot-at N,N --screenshot-dir DIR]`; without `--frames` it runs to the script's `# end`.
- [x] `gb-sdl --record FILE`: logs your button changes by frame. **Recording ignores the .sav file (neither read nor written)** so it starts from a fresh boot and the headless replay is identical; your real save is never touched (checked: .sav mtime unchanged).
- [x] `tests/gb_local.rs`: for each `tests/expected/local/<name>.hashes` + `<name>.input` + `roms/<name>.gb`, replays and checks hashes; SKIPs if anything is absent. No hash files exist yet (they need owner-approved screenshots).
- [x] Boot: owner GB ROMs 1 and 2 headless, 900 frames: reach the intro cutscene (two creatures battling), which is correct boot behaviour. Screenshots viewed by me only.
- Determinism check: same script replayed twice on owner GB ROM 1 gave identical hashes (`frame 200: 6b70ab86acc6fafa`, `frame 400: 4d2cb65c748170f7`).

Next (needs the owner): record a new-game playthrough with `gb-sdl --record`.

### Phase 5 — owner GB ROM 1 recording #1 (2026-11-15)
- Owner played ~13.6 min from a fresh boot with `gb-sdl --record` (48,789 frames): new game, professor intro, name entry, rival fight (won), wild fight (won), fled from two wild creatures. Owner reports no glitches; sprites appear a moment after entering a map (very likely normal Gen 1 behaviour, not confirmed against another emulator).
- Replay is deterministic (twice: final hash `54ccc208a5b8d74f`). I viewed screenshots at frames 3000 (professor: "So your name is <player>!"), 10000 (first town), 25000 (rival fight, starter 4/22, "<player> defeat…"), 48789 (grass area with sign and ledge). Owner confirmed these match the session.
- Approved hashes (frames 3000/10000/25000/48789) are in `tests/expected/local/owner_gb_1.hashes`, script in `owner_gb_1.input`.
```
$ cargo test -p gb-core --test gb_local -- --nocapture
owner_gb_1: 4 hashes match after 48789 frames
test result: ok. 2 passed; 0 failed   (24.17 s)
```
- **Soak (partial):** that 13.6-minute replay ran to the end with no panic or hang, so the "10+ minutes" requirement is met for owner GB ROM 1. Not yet done for owner GB ROM 2.
- **Per-game hack grep:** searched `crates/` for owner game names and for `title ==`/`.title` uses. Only hits: header parsing, one unit-test fixture titled "OWNER GB 1", and printing the title in the CLI/frontend. No per-game code.
- **Bugs found so far:** none.

### Phase 5 — owner GB ROM 1 recording #2 and gate (2026-11-15)
- Owner played ~22.4 min (80,740 frames) from a fresh boot: rival in the professor's lab, starter, levelling, a wild creature fight, walking on routes. Owner reports no glitches. Replay deterministic twice (final hash `c28d93c11a5d06d5`). I viewed frames 15000, 30000, 45000, 60000, 75000, 80740; owner approved. Hashes in `tests/expected/local/owner_gb_1.run2.hashes` (harness now accepts `<rom>.<label>.hashes`).
```
$ cargo test --workspace   (WSL, ROMs present)
gb-cli 7 + 3 passed; gb-core unit 128; blargg_timing 3; cpu_instrs 12; determinism 2; doctor_trace 11 (51 s);
harness_smoke 2; mooneye 7; gb_local 2 (65 s); save_roundtrip 5; gb-sdl 16 -> all "test result: ok", 0 failed
$ cargo clippy --workspace --all-targets -- -D warnings -> clean;  cargo fmt -> applied
owner_gb_1: 4 hashes match after 48789 frames
owner_gb_1.run2: 6 hashes match after 80740 frames
```
Total recorded play replayed in tests: ~36 min emulated, no panic or hang.

### Phase 5 gate
- [~] Owner GB ROM 1 plays from new game with no visible glitches: owner played ~36 min over two recordings (intro, name entry, rival fights, wild battles, menus, routes), no glitches. **Owner waived reaching the first gym (2026-11-15, "no need to reach the gym")**: the gate wording asked for it; this is an owner scope decision, not a test I ran.
- [x] Owner GB ROM 2: owner states it runs on the Deck and that if owner GB ROM 1 does both do; **not separately recorded or tested by me** (owner decision: no owner GB ROM 2 run needed).
- [x] Save → quit → relaunch → Continue on desktop and Deck: **owner-reported** working on both (owner GB ROM 1 confirmed in phase 4; owner says the same holds for owner GB ROM 2). Not verifiable by replay since recordings ignore saves.
- [x] No panics/hangs over a long scripted soak (replays of 48,789 and 80,740 frames).
- [x] Bugs fixed: none were found, so nothing to log.
- [x] No per-game special cases (grep, see above).

## Phase 6 — APU: status (2026-11-15)
Environment as before (WSL Ubuntu, rustc 1.100.0). **Automated gate items are done; the human items are open.**

- [~] Blargg `dmg_sound` individual ROMs: **11 of 12 pass**. `10-wave trigger while on` fails (documented below, listed in `KNOWN_FAILING` in `tests/dmg_sound.rs`, which fails if it ever starts passing).
- [ ] WAV dumps look/sound right: peak/RMS and pitch are checked by tests; **owner must listen** to `gb_title_2400frames.wav` on their desktop (not committed; 40 s of owner GB ROM 1 from boot: intro and title music; made with `gb-cli run roms/owner_gb_1.gb --frames 2400 --wav ...`).
- [~] Owner confirms owner-game audio on desktop and Steam Deck. **Desktop (WSLg), owner-reported 2026-11-15: music sounds right; one audible hiccup on the "OWNER GB 1" title screen, otherwise fine.** Printed stats of that ~69 s session: `audio: 4119 frames paced, queue fill min/avg/max 751/2139/2400 stereo frames (target 2400), 1 underruns, 0 overflows` (the one underrun matches the one hiccup; cause unknown, possibly a WSLg audio-bridge or scheduling stall, not investigated). **Steam Deck: not tested, owner cannot test now; deferred (not waived).**
- [~] Pacing is audio-driven; the headless soak below shows a stable queue over 10 minutes. Real-device drift not verified.

```
$ cargo test -p gb-core --test dmg_sound -- --nocapture
01-registers: PASS   02-len ctr: PASS   03-trigger: PASS   04-sweep: PASS   05-sweep details: PASS
06-overflow on trigger: PASS   07-len sweep period sync: PASS   08-len ctr during power: PASS
09-wave read while on: PASS   10-wave trigger while on: FAIL (known)   11-regs after power: PASS
12-wave write while on: PASS          test result: ok. 1 passed; 0 failed

$ cargo test --workspace   (WSL, ROMs present)  -> every "test result" line ok, 0 failed:
gb-cli 9 + 3 (acid2) + 1 (wav); gb-core unit 135; audio_determinism 1 ("290122 samples identical");
blargg_timing 3; cpu_instrs 12; determinism 2; dmg_sound 1; doctor_trace 11; harness_smoke 2; mooneye 7;
gb_local 2 ("owner_gb_1: 4 hashes match after 48789 frames", "owner_gb_1.run2: 6 hashes match after 80740 frames");
save_roundtrip 5; gb-sdl 20.   clippy --all-targets -D warnings: clean;  cargo fmt --check: fmt-ok

$ SDL_VIDEODRIVER=dummy SDL_AUDIODRIVER=dummy gb-sdl roms/owner_gb_2.gb --frames 35836 --record /tmp/x   (10 min of emulated time)
audio: 35835 frames paced, queue fill min/avg/max 1889/2144/2400 stereo frames (target 2400), 0 underruns, 0 overflows
real 9m31.247s
(60 s run: min/avg/max 1889/2144/2400, 0 underruns, real 57.5 s for 60.27 s nominal)
```
Wall time is 4.8 % *shorter* than nominal in both runs, with identical queue statistics: a constant offset, not drift. My explanation (not verified) is that SDL's dummy audio driver ticks slightly fast; a real device is the owner's check.

### Phase 6 decisions
- **Layout:** `apu/mod.rs` (registers, power, frame sequencer, mixer, sampling), `common.rs` (length counter, envelope), `square.rs` (with sweep), `wave.rs`, `noise.rs`. The bus ticks the APU once per M-cycle and passes the timer's 16-bit counter (`Timer::counter()`); the frame sequencer steps on the falling edge of counter bit 12, also right after a DIV write.
- **Stepping:** channels advance per T-cycle (4 steps per M-cycle).
- **Mixing:** DAC-on channels map digital 0..15 to -1..1 (DAC off = 0), summed with NR51 panning and NR50 volume, divided by 8 (6 dB headroom: a first version with /4 peaked at 1.2 and would clip), then a high-pass filter (0.999958 per T-cycle). Each output sample is the average of the mix over its T-cycles (box filter). 48 kHz default via `set_sample_rate`; the internal buffer is capped at 1 s if never drained.
- **DMG only:** length counters survive power-off and are writable while off; wave RAM access while the channel plays follows the DMG rule (only at the fetch cycle).
- **Frontend pacing:** SDL audio queue (f32, 48 kHz stereo, 50 ms target). After each frame the loop sleeps until the queue drains to the target, so the sound card's clock sets the speed; there is no separate rate-adjust factor, the game simply follows the card. A queue over 250 ms is dropped; waits are capped at 100 ms. Tab (fast-forward) discards audio. No device or `--no-audio` falls back to the timer `Pacer`.
- **Keys:** 1-4 mute channels, +/- volume (default 100 %). **No new dependencies** (the WAV header is written by hand).
- **Process note:** commit `a0d9fa9` went in with a clippy error in a new test (fixed in the next commit); the later commit `189c5a1` has a misleading message: it only contains the Steam Deck doc note, PROGRESS.md follows in the next commit.

### Phase 6 known issues
- **dmg_sound 10 (wave retrigger corruption) fails.** Tunables: `TRIGGER_DELAY_T` and `ACCESS_WINDOW_T` in `wave.rs`. A first-sample delay of 5 or 6 passes 09 and 12 but not 10; a delay of 4 passes 10 but breaks 09 and 12. Varying the corruption window and a separate retrigger delay never fixed it. I stopped after a focused grid search; hypothesis: real hardware timing is finer than my 4-T bus granularity, so one delay cannot satisfy both groups. Games should not depend on this.
- Not implemented (obscure): envelope "zombie mode", exact first-sample delays for squares/noise, CGB sound differences (phase 7/8).
- `gb-cli --wav` assumes 48 kHz (the core default).
- Test suite time grew: `gb_local` now takes ~175-195 s (was ~65 s) because the APU runs every T-cycle.

### Phase 6: what I need from the owner
1. Listen to `gb_title_2400frames.wav` on your desktop (I put it there; delete it when done). Does the title theme sound right (pitch, tempo, no harshness)?
2. Run `gb-sdl roms/owner_gb_1.gb` on desktop (WSLg): is the music right in the intro/title and in a battle, any crackle? Try keys 1-4 and +/-. Quit normally and send me the printed `audio:` line.
3. Same on the Steam Deck (Game Mode: the line lands in `~/gb_log.txt`).
4. Decide whether you want more effort on dmg_sound 10 (I recommend not).

## Scope decisions (owner, 2026-11-15)
- Phase 7 human gate uses **owner GBC ROM 1** (owner has no owner GBC ROM 2); owner GB ROM 3 in colour dropped. Phase 7 and CLAUDE.md updated.
- Steam Deck audio check from phase 6 is deferred, to be done in the same Deck session as phase 7 (see "Phase 6").
- (2026-11-15) A phase 9 for Game Boy Advance was planned here. **Removed 2026-11-17** (owner decision: a GBA emulator is a different project). Phase 9 is now the cleanup phase.
- The repo-wide rule "do not start the next phase before the gate passes" still holds.

## Phase 7 — CGB: status (in progress, started 2026-11-15)
Environment as before (WSL Ubuntu, rustc 1.100.0). Plan: tasks 1-10 in the approved plan; one commit per task.

- [x] Task 1: CGB mode = CGB hardware + CGB-capable header; `gb-cli`/`gb-sdl` pick the model from the header (`GameBoy::default_model_for`); `--model` overrides. Commit `067c0df`.
- [x] Task 2: CGB and DMG-compat post-boot CPU registers. Commit `af85bc5`.
- [x] Task 3: VRAM bank (VBK FF4F, `Ppu::vram1`) and 8 x 4 KiB WRAM banks (SVBK FF70); DMG ignores both. 3 new unit tests. Full `cargo test --workspace` re-run (WSL): every suite ok, 0 failed (gb-core unit 140, doctor_trace 11, gb_local 2, mooneye 7, cpu_instrs 12, ... gb-sdl 20); clippy `--all-targets -D warnings` clean.
- [x] Task 4: CGB palettes (BCPS/BCPD/OCPS/OCPD, auto-increment, blocked in mode 3), BG attributes, CGB sprites (OAM-index priority, bank, palette), LCDC.0 master priority; DMG renderer untouched. **cgb-acid2 matches** (WSL):
```
$ gb-cli run cgb-acid2.gbc --frames 30 --compare cgb-acid2.png
compare passed: final frame matches tests/roms/.../cgb-acid2/cgb-acid2.png
$ ... --frames 1 (control, must fail)
compare FAILED: 10187 pixels differ from .../cgb-acid2.png
$ cargo test --workspace -> every "test result" ok, 0 failed (gb-cli acid2 5 passed incl. 2 new cgb-acid2; gb-core unit 146; doctor_trace 11; gb_local 2; mooneye 7)
```
  Finding: the first attempt with truncating `x*255/31` differed in 368 pixels (only 13 -> 106 vs 107 and 21 -> 172 vs 173); the reference needs **rounded** scaling `(x*255+15)/31`, now used (the phase file said "simple x*255/31"; the test decided). **Superseded in task 5:** the AGE suite documents `(c << 3) | (c >> 2)` (bit replication) for its reference screenshots; it equals the rounded formula on 13 and 21, so cgb-acid2 accepts both, but they differ at 3, 7, 24, 28. Bit replication is now used (re-checked: cgb-acid2 still matches). 6 new renderer unit tests.
- [x] Task 5: double speed. KEY1 (FF4D) arm bit; STOP with the arm bit set toggles speed and pauses the CPU 2050 M-cycles; in double speed the PPU, APU and MBC3 RTC advance every second M-cycle (CPU, timer, serial, OAM DMA stay per M-cycle); APU frame sequencer watches counter bit 13 instead of 12; KEY1 does not exist on DMG / DMG-compat. `Bus::cycles()` counts CPU T-cycles, so a frame is 140448 in double speed. 2 new unit tests (frame length 140448 +- 48 after the switch; STOP unarmed / on DMG does nothing).
- [x] Task 6: VRAM DMA (`hdma.rs`, `Bus::hdma_copy_block`): GDMA copies immediately and stalls the CPU 8 M-cycles per block (16 in double speed); HBlank DMA moves one block when the PPU reaches mode 0 on lines 0-143 (new `PpuIrq::hblank`), starts immediately if already in HBlank, cancellable, FF55 reads back per Pan Docs. 8 new unit tests (hdma.rs 4, bus 4+).
- [x] Task 7: FF56/FF6C/FF72-FF77 with documented defaults and masks (see the hardware-vs-mode note above); CGB post-boot P1, DIV counter, BCPS/OCPS. New test `misc_cgb_boot_state` in `tests/mooneye.rs`.
```
$ cargo test --workspace   (WSL, after task 7)  -> every "test result" ok, 0 failed:
gb-cli 9 + acid2 5; gb-core unit 159; audio_determinism 1; blargg_timing 3; cpu_instrs 12; determinism 2; dmg_sound 1;
doctor_trace 11 (56.9 s); harness_smoke 2; mooneye 8; gb_local 2 (196 s, all hashes unchanged); save_roundtrip 5; gb-sdl 20
clippy --all-targets -D warnings: clean;  cargo fmt: applied
```
- [x] Task 8: MBC3 / RTC review against the screenshot tests that need the PPU (previously unrun, see phase 2 known issues). Two real bugs found and fixed:
  1. `mbc3-tester` (4 MiB cart) showed F for banks 0x80-0xFF: carts over 2 MiB are "MBC30" with an 8-bit ROM bank register (RAM bank 0-7). Owner GBC ROM 1 (2 MiB) is unaffected.
  2. `rtc3test` range tests failed: the RTC normalised invalid values; hardware only carries at 59/59/23 and wraps 6/6/5-bit fields without carry (28:63:60 -> 28:63:61).
```
$ cargo test -p gb-cli --test acid2 -- --nocapture
mbc3-tester (dmg): compare passed
rtc3test basic-tests (dmg): compare passed
rtc3test range-tests (dmg): compare passed
rtc3test sub-second-writes (dmg): compare passed
test result: ok. 7 passed; 0 failed
$ cargo test --workspace -> every "test result" ok, 0 failed (gb-core unit 161, gb-cli acid2 7, doctor_trace 11, gb_local 2, mooneye 8, ...); fmt-ok; clippy clean
```
  Button scripts for rtc3test are in `tests/expected/rtc3test/`. The CGB reference screenshots of both tests (`*-cgb.png`) are NOT run: they need the DMG-compat palettes from the phase 8 note below (mbc3-tester cgb currently differs by 3825 pixels, colours only). Day-overflow/halt flags were already unit-tested in phase 2. Headless sanity check (not the human gate): `roms/owner_gbc_1.gbc` boots in colour to the intro (creatures) after 1500 frames.
- [x] Task 9 (test records). `mooneye::cgb_compatible` (unit-tested, counterpart of `dmg_compatible`) and `tests/mooneye.rs::cgb_recorded` sweep every CGB-applicable Mooneye ROM on `Model::Cgb`; 66 passing ROMs are pinned as regression guards. `tests/cgb_sound.rs` records Blargg `cgb_sound`; 7 pinned.
```
$ cargo test -p gb-core --test mooneye cgb_recorded -- --nocapture
CGB-SUMMARY: 66 passed, 13 failed
  FAIL (timeouts, same CPU-timing ROMs that fail on DMG, see phase 2): add_sp_e_timing, call_cc_timing, call_timing, jp_cc_timing, jp_timing,
       ld_hl_sp_e_timing, ret_cc_timing, ret_timing, reti_timing
  FAIL: acceptance/ppu/intr_2_mode0_timing_sprites, acceptance/ppu/stat_lyc_onoff (same as DMG: sprite-dependent mode 3 / LYC-LCD-off, phase 3 scope)
  FAIL: misc/ppu/vblank_stat_intr-C (VBlank/mode-2 STAT quirk, as on DMG)
  FAIL: misc/bits/unused_hwio-C  (first failing register was FF55 and is fixed by gating HDMA to CGB mode; now fails at FF68 (BCPS) in DMG-compat mode; not investigated)
  PASS includes: acceptance/timer (13), oam_dma (5), bits, interrupts, emulator-only/mbc1 (13) and mbc5 (8), boot_regs-cgb, boot_div-cgbABCDE, boot_hwio-C
  not run: emulator-only/mbc2 (MBC2 unsupported, out of scope since phase 2)
$ cargo test -p gb-core --test cgb_sound -- --nocapture
01-registers .. 07-len sweep period sync: PASS (7 of 12)
08-len ctr during power: FAIL   09-wave read while on: FAIL   10-wave trigger while on: FAIL
11-regs after power: FAIL ("Powering off should clear NR41", Failed #4)   12-wave: FAIL ("Timer period or phase resetting is wrong", Failed #2)
```
  The five cgb_sound failures are the CGB audio differences listed in phase 6 as not implemented (CGB length counters/NR41 cleared on power-off, CGB wave-RAM access rules, wave timing). Audio stays the DMG model; the owner's listening check on owner GBC ROM 1 will show whether this matters. Phase 8 follow-up.
- DMG gates in DMG mode: re-run with every commit via `cargo test --workspace` (cpu_instrs, Doctor, instr/mem_timing, Mooneye groups, dmg-acid2, dmg_sound, gb_local hashes all unchanged).
- [x] Task 10: per-game-hack grep over `crates/` for owner game names, `title ==`/`.title`: only header parsing, the CLI/frontend printing the title and test fixtures; no per-game code.

### Phase 7 gate
- [x] `cgb-acid2` matches its reference (`gb-cli --compare`, automated in `crates/gb-cli/tests/acid2.rs` with a must-fail control).
- [x] All DMG gates still pass in DMG mode (full `cargo test --workspace` above: cpu_instrs, Doctor diffs, instr/mem_timing, Mooneye groups, dmg-acid2, dmg_sound, owner GB ROM 1 hashes unchanged).
- [x] Mooneye CGB-relevant ROMs recorded (66 pass / 13 fail, all failures explained above); Blargg `cgb_sound` recorded (7 of 12).
- [x] **Human (owner-reported 2026-11-16, not verified by me):** owner GBC ROM 1 plays on desktop (WSL) and on the Steam Deck (new game -> first town -> first battle -> save/reload, RTC day/night), plus the Steam Deck audio check deferred from phase 6.
- [x] No per-game hacks (grep above).

### Phase 7: what I need from the owner
1. Desktop (WSL): `cargo run -p gb-sdl --release -- roms/owner_gbc_1.gbc` (the frontend now picks CGB mode from the header; saves go to `roms/owner_gbc_1.gbc.sav`). Play: new game, first town, first battle, save, quit, relaunch, Continue. Does the day/night colour palette look right? Any wrong colours, glitched maps, missing text, crashes, sound problems? Send me the printed `audio:` line.
2. Steam Deck (Game Mode, same `run.sh` setup as before, see `docs/STEAMDECK.md`): the same session, plus listen for audio (this is the deferred phase 6 check) and report `~/gb_log.txt`'s `audio:` line.
3. Optional: record a session with `gb-sdl --record` so it can become a replay test with approved hashes (like owner GB ROM 1).
4. Decide whether the five `cgb_sound` failures and the AGE speed-switch failures should be fixed now or left for phase 8 (I recommend phase 8 unless owner GBC ROM 1 sounds wrong).

### Phase 7: Steam Deck report (owner, 2026-11-16)
Built in WSL (release, commit `f525a3e`), copied by USB stick, owner GBC ROM 1, Game Mode. Owner-reported: audio and video fine; Select (View) button works; left stick works for movement. Log (`~/gb_log.txt`):
```
loaded OWNER GBC 1
RTC advanced by 69 s of real time since the last session
gamepad connected: Steam Deck Controller
audio: 34261 frames paced, queue fill min/avg/max 751/2135/2400 stereo frames (target 2400), 16 underruns, 0 overflows
```
(The `ld.so ... gameoverlayrenderer.so ... ELFCLASS32` line is Steam's 32-bit overlay failing to preload into a 64-bit process; harmless.) 34261 frames is ~9.6 min; 16 underruns is about one per 36 s, which the owner did not find audible. The "RTC advanced by 69 s" line shows a save was reloaded and the wall-clock RTC path ran. Closes the phase 6 Deck audio check (owner: audio fine) and the phase 4 left stick / View-Select items.
Desktop (WSL), owner-reported 2026-11-16: owner GBC ROM 1 works, random battles fine, day/night palette works as expected. The first-gym milestone was not asked for; the gate's "new game -> first town -> first battle -> save/reload" is covered by the owner's reports (save reload on the Deck, battles on desktop).

### Phase 7 open follow-ups (record and revisit)
- ~~Mooneye CGB boot ROMs fail~~ **Resolved after task 7 (re-run as requested).** My earlier note was wrong about the cause: these ROMs are DMG-flagged, so `gb-cli` without `--model cgb` ran them as a DMG (the header-based default picks DMG for them) and the "FAIL" was just the DMG register values on screen. With `--model cgb`:
```
$ cargo test -p gb-core --test mooneye misc_cgb -- --nocapture
mooneye-test-suite/misc/boot_regs-cgb.gb: Pass after 94232 instructions
mooneye-test-suite/misc/boot_div-cgbABCDE.gb: Pass after 94380 instructions
mooneye-test-suite/misc/boot_hwio-C.gb: Pass after 92961 instructions
test result: ok. 1 passed
```
  `boot_div-cgb0` (first CGB silicon, different power-up timing) fails and is deliberately not run, like `dmg0`: **still failing, other hardware**. What had to change: CGB post-boot DIV counter 0x2678 (found by sweeping 0x2500..0x27FC step 4 against `boot_div-cgbABCDE`; only that value passes), P1 reads 0xFF on CGB hardware, BCPS/OCPS read 0xC8/0xD0. **Hardware vs mode:** in DMG compatibility mode on CGB hardware (what these ROMs are), VBK (FE), BCPS/OCPS, FF72/FF73 exist, but KEY1, SVBK, RP, FF74-FF77 read 0xFF and OPRI reads 0xFF (the boot ROM sets bit 0). The bus gates registers accordingly (`cgb_hw` vs `cgb_mode`), taken from what `boot_hwio-C` expects.
- **DMG-compat register values come from one ROM's expected table** (`boot_regs-cgb`: AF=1180 BC=0000 DE=0008 HL=007C, `Registers::post_boot_cgb_compat`). The real CGB boot ROM derives B/DE/HL from a hash of the title, so other DMG-only titles may expect different values. Not modelled.
- **AGE `speed-switch/spsw-*` ROMs fail** (6 ROMs; Fibonacci pass signature, `gb-cli --model cgb --mooneye`): all end with B..L = 00 6B 14 06 98 10, e.g. `spsw-div-cgbBCE.gb` ("TEST FAILED!" table of values on screen) after 55374 instructions. Not investigated: they check exact DIV/TIMA/mode-0/STOP-prefetch timing across the switch. Tried resetting DIV on the switch: no ROM changed, reverted. Unknown details: whether DIV is reset, the exact length of the pause, what the switch does to the PPU phase. Phase-8 accuracy follow-up.
- Phase 8 note: AGE documents non-CGB-mode (DMG-compat on CGB) palette colours: BG `#000000 #0063C6 #7BFF31 #FFFFFF`, OBJ `#000000 #943939 #FF8484 #FFFFFF` (task 1 currently uses plain grey for DMG-compat cartridges, the DMG renderer).

## Phase 8 — Polish, accuracy, packaging: status (started 2026-11-16)
Owner decisions (2026-11-16): accuracy = scoreboard + triage only (no deep rewrites); config = hand-written `key=value` file (no new dependency); rewind included, **off by default, buffer size configurable**, keyboard R / Deck L2; fast-forward moves from Tab to keyboard F / Deck R2; no "undo rewind"; no frame blending; a hand-written uncompressed PNG writer is fine for F12 screenshots (CRC32 + Adler32, unit-test against gb-cli's `png` decoder). Save-state tests must save at awkward moments (done) and must not store audio output in the state (done).
Plan file: `~/.claude/plans/read-claude-md-progress-md-and-radiant-chipmunk.md` (tasks 1-14).

- [x] Task 1: `scripts/run_all_tests.sh` + first `docs/ACCURACY.md` (commit `df9a4cf`). Real run: 248 tests passed, 0 failed, 1 deliberate SKIP (harness_smoke).
- [x] Task 2: triage in `docs/ACCURACY.md`; no code change justified by real games (commit `57e1779`).
- [x] Task 3: save states (core, std only), commit `57a7935`. `GameBoy::save_state() -> Vec<u8>` / `load_state(&[u8]) -> Result<(), StateError>`, new `gb_core::state` module.
  - Format: magic `GBST`, version 1, model, CGB-mode flag, cartridge id (hash of header bytes 0x134..0x150), payload length, FNV-1a payload checksum, payload. Contains CPU, bus, PPU (incl. both frame buffers), APU hardware state, timer, OAM DMA, VRAM DMA, serial, joypad, interrupts, mapper registers + cart RAM + RTC. Does **not** contain the ROM, the audio output queue (cleared on load), the serial log, or frontend audio settings.
  - A failed load leaves the machine unchanged (a backup is restored). Wrong model/cartridge/version, truncation, trailing bytes and checksum errors are `Err`, never a panic.
  - `Bus::oam_dma_active()` and `vram_dma_active()` added (used by the tests).
  - `bus.hdma_stall` is always 0 between CPU accesses, so no test can catch a mistake in it; it is serialized anyway (comment in `bus.rs`).
  - Tests (`crates/gb-core/tests/save_state.rs`, 17): two hand-assembled ROMs (DMG + MBC3/RTC/RAM/battery; CGB with double speed, HBlank + general VRAM DMA, bank switching) that run all four interrupt sources, HALT/EI, STAT sources, serial, sweep, window, fast timer overflow, OAM DMA and LCD off/on. Each scenario saves, loads into a console that had run elsewhere, checks the re-saved bytes are identical, then compares picture, audio, PC, cycle count and final state bytes for 150 frames. Save points: frame boundary, mid-frame at 4 instruction counts, mid OAM DMA, just after the DMA-start write, mid HBlank DMA (3 block positions), just after LCD on, KEY1 armed, double speed, RTC after 2 s. Plus a dense scan (1500 consecutive save points per program), error/truncation/bit-flip tests, a mutate-and-reseal fuzz (800 states, no panic, failed loads leave the machine unchanged) and the real-game check on owner GB ROM 1 `run2`.
  - Sensitivity check (mutation testing of the tests): I removed 17 fields from the loaders one at a time (dma.start_in, hdma.remaining, ppu.window_line/stat_line/first_line_after_on, apu fs_step/acc_count/cap_left, timer.reload_pending, rtc.latch_armed, bus.slow_phase/key1_armed, cpu ime_pending/halt_bug/halted, square.negate_used, serial.remaining, joypad.select, interrupts.flag, wave.since_fetch); the final test set fails for every one. The first version of the tests missed 3 (DMA start delay, window line, timer reload) and 5 more once interrupts were added, which is why the programs and scenarios grew.
```
$ cargo test -p gb-core --test save_state -- --skip owner_gb --nocapture   (WSL, before the last test was added)
test result: ok. 16 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out; finished in 5.27s
$ cargo test -p gb-core --test save_state -- --nocapture                   (WSL, earlier version, 12 tests)
Owner GB ROM 1 state at frame 45000+5000 steps: 267060 bytes
owner_gb_1.run2 via state: 3 approved hashes match after frame 45000
test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 115.32s
```
  **Verified 2026-11-17** (WSL, `CARGO_TARGET_DIR=~/gb-target scripts/run_all_tests.sh`, committed tree): `TOTAL 268 passed, 0 failed, 0 ignored, 1 skipped` (the deliberate harness_smoke skip); `save_state 18 passed` (17 tests + the owner-ROM real-game test), `unit: gb_core 164`, `cpu_instrs 12`, `mooneye 9`, `gb_local 2`. Table in `docs/ACCURACY.md`.

- [x] Task 4: config file (`crates/gb-sdl/src/config.rs`, no new dependency). `key = value` lines, `#`/`;` comments; defaults when no file; `--config FILE` or `config.ini` beside the program, then `$XDG_CONFIG_HOME|~/.config/gb-sdl/config.ini`. Keys now: `scale fullscreen swap_ab volume fast_forward_speed` plus `key.NAME` / `pad.NAME` (replace that control's defaults; comma lists; SDL key/pad names). Precedence CLI > config > defaults (`apply_cli`). Bad key/value, duplicate key, unknown control: one error line each with its line number, program refuses to start. Later tasks add their own keys (palette, slow-mo, rewind) when the feature exists, to avoid dead fields.
  - Fast-forward is now keyboard **F** (Tab unmapped) and Deck **R2** (`righttrigger`; SDL triggers are axes, handled with a threshold and edge events in `input.rs`). Unplugging a pad releases a held trigger action. `Pacer::wait_for_next_frame(speed)` takes a multiple (0 = uncapped).
  - Note: SDL's axis names are `lefttrigger`/`righttrigger` (my first guess `triggerright` failed the unit test).
```
$ cargo test --workspace   (WSL)   -> every suite ok, 0 failed; gb-sdl: test result: ok. 32 passed; 0 failed
$ cargo clippy --workspace --all-targets -- -D warnings   -> clean;  cargo fmt --all -- --check -> clean
```

- [x] Task 5: controls in gb-sdl. New actions (all rebindable with `key.NAME`/`pad.NAME`): pause **P**, reset **F10**, screenshot **F12**, slow-motion **S** (held, `slow_mo_speed`, default 0.25, range 0.1-1), quick save **F5** / quick load **F8** / next slot **F6** (slots 1-9, files `<rom>.stateN`, gitignored as `*.state[1-9]`), fast-forward F / R2 (task 4). Status messages go to stderr and the window title for 3 s (no text rendering). Pad defaults are deliberately only R2 fast-forward; the rest are unbound on the pad so nothing destructive sits on a face button (bind them in config or via Steam Input, see STEAMDECK.md in task 8).
  - Reset rebuilds the console from the ROM bytes and re-reads the `.sav` (flushed first), like real SRAM surviving a reset. Reset / save state / load state are refused while `--record` is active (they would make the input script unreproducible).
  - Pause stops `run_frame` and audio, keeps redrawing, uses the timer pacer.
  - Screenshots: `crates/gb-sdl/src/png.rs`, hand-written uncompressed PNG (stored deflate, CRC32, Adler32), file `<rom>-shot-NNN.png`. Checked against the real decoder by `crates/gb-cli/tests/sdl_png_writer.rs` (includes the 65535/65536-byte block boundaries and a 160x144 image).
  - **Not verified by a test:** the action glue in `main.rs` (reset, F5/F8, screenshot, pause) is only compile-checked and smoke-run headless (`SDL_VIDEODRIVER=dummy ... --frames 120`: 0 underruns). SDL cannot be driven with key presses here; the owner needs to press the keys once (Deck/desktop check at the task-8 stop).
```
$ cargo test --workspace   (WSL)   -> every suite ok, 0 failed; gb-sdl 39 passed; gb-cli sdl_png_writer 3 passed
$ cargo clippy --workspace --all-targets -- -D warnings -> clean;  cargo fmt --all -- --check -> clean
```

- [x] Task 6: DMG colour schemes (`crates/gb-sdl/src/palette.rs`). `palette = grey|green|pocket|mint` in the config, **F9** cycles in game (`next_palette`, rebindable). Applied in the frontend only, by swapping the core's four greys (`gb_core::ppu::SHADES`) for the scheme's colours, and only when `!gb.cgb_mode()`, so a CGB game that legitimately uses white/grey is never recoloured and the core output (acid2 references) is untouched. Screenshots (F12) use the recoloured picture. Unit tests: recolouring, pass-through of non-grey pixels, unique names, config parsing. The AGE DMG-compat-on-CGB colours noted in the phase-7 section are not part of this task (triage in ACCURACY.md found no game impact).
```
$ cargo test --workspace --exclude gb-core   (WSL; gb-core untouched by this commit, last full run at task 5) -> ok, 0 failed; gb-sdl 44 passed
$ cargo clippy --workspace --all-targets -- -D warnings -> clean;  cargo fmt --all -- --check -> clean
```

- [x] Task 7: rewind (`crates/gb-sdl/src/rewind.rs`). **Off by default** (`rewind = true` to enable). `rewind_seconds` (1-600, default 10) and `rewind_interval_frames` (1-60, default 4) set a ring of save states (default 150 states, about 40 MB). Hold **R** / Deck **L2** (`lefttrigger`): one stored state is loaded per displayed frame (4x speed backwards with the default interval), audio is discarded. The oldest state is kept, so holding at the start of history stays there; no undo (newer states are dropped). Memory cap: more than 1000 states (about 270 MB) is a config error with an explanatory message (checked only when rewind is on). Reset and quick load clear the history. Rewind is refused while `--record` is active.
  - Heads-up: loading a state also restores cart RAM, so rewinding (or quick-loading) across an in-game save reverts the `.sav` at the next flush. That is the normal time-travel behaviour of state-based rewind; STEAMDECK.md will say so.
  - Tests: 8 ring-buffer unit tests (order, oldest kept, eviction, replace-the-future, clear, hard cap, capacity maths) + 2 config tests. Smoke run on owner GB ROM 1, headless, state captured every frame for 600 frames: 1.6 s user CPU for 10 s of play (worst case; the default is every 4th frame). The rewind keypress path itself is not exercised by a test (same limitation as task 5); owner check on the desktop/Deck.
```
$ cargo test --workspace --exclude gb-core (WSL) -> ok, 0 failed; gb-sdl 54 passed
$ cargo clippy --workspace --all-targets -- -D warnings -> clean;  cargo fmt --all -- --check -> clean
```

- [~] Task 8: Steam Deck package + docs. **Built and checked in WSL; waiting for the owner's Deck test (gate item).**
  - `scripts/package_deck.sh` (run in WSL with `CARGO_TARGET_DIR=~/gb-target`) -> `release/gb-sdl-deck/` + `release/gb-sdl-deck.tar.gz` (296 KB): `gb-sdl` (stripped), `run.sh`, `config.ini` (from `crates/gb-sdl/config.example.ini`, all defaults commented), `README.txt`, `LICENSE`. The script fails if any `.gb/.gbc/.gba/.sav/.state*/.bin` file ends up in the package, and prints the `ldd` list. `run.sh`/`README.txt` live in `scripts/package/`.
  - Checked here: the packaged binary finds `config.ini` beside itself from any working directory; runs headless with 0 underruns. A unit test (`example_config_lists_the_defaults`) uncomments every setting in the template and asserts it parses and equals the built-in defaults (keys, pad, numbers), so the shipped file cannot drift from the code.
  - `docs/STEAMDECK.md`: package steps, corrected controls (Tab is no longer fast-forward), new section 10 (control table, config, Steam Input back-button recipe, state/rewind caveats incl. that loading a state reverts the `.sav`).
  - **Owner to test on the Deck** (not done, I cannot): unpack the tar.gz, put a ROM name in `run.sh`, add as a Non-Steam game, then from Game Mode check (a) it launches and shows the game, (b) pad controls incl. R2 fast-forward, (c) sound, (d) a save survives quit and relaunch, (e) exit via Steam button / Exit game, (f) the same with a keyboard attached (F5/F8/P/F12), (g) optionally set `rewind = true` in `config.ini` and try L2, (h) optionally Steam Input back buttons mapped to F5/F8 as in section 10. Please report what works or fails (paste `gb_log.txt` if it does not start).
```
$ scripts/package_deck.sh (WSL) -> package: release/gb-sdl-deck/ ; archive: release/gb-sdl-deck.tar.gz (296K)
$ cargo test --workspace --exclude gb-core -> ok, 0 failed; gb-sdl 55 passed;  clippy -D warnings clean; fmt clean
```

- [~] Task 8b (added at the owner's request 2026-11-17): **game list + tidy folder**, one Steam shortcut for all games. Built and checked in WSL; the owner's Deck test of tasks 8 + 8b is still pending.
  - `gb-sdl` with no ROM (or `gb-sdl <folder>`) shows a list of `.gb`/`.gbc` under `games/` (3 levels deep, hidden skipped, sorted, `library.rs`); pick with D-pad/stick + A/Start (keyboard arrows + Enter), B/View/Esc quits, hold to scroll, L1/R1 or left/right to page. Drawn in the 160x144 game picture with a hand-written 5x7 font (`font.rs`, no dependency, tested glyph table), so same window, scaling and pacing (`menu.rs`). `gb-sdl game.gb` (direct mode) is unchanged: files beside the ROM.
  - Leaving a game returns to the list (owner's choice): Esc, or hold Start+Select 1.5 s (for the Deck without a keyboard). Window close / Steam Exit game quits everything. Cursor stays on the last game; the folder is re-scanned on return. A ROM that fails to load shows its error in the list footer, not a crash. `--record` needs a ROM path (refused in folder mode).
  - Clutter: folder mode puts files in `saves/` (`<game>.sav`, `.state1..9`) and `screenshots/`, created only when first written (`write_atomic` and the screenshot code create parents). A `.sav` still beside the ROM is moved into `saves/` once and never overwrites an existing one (`layout.rs`). The package `run.sh` sends output to a temp file and keeps `last_error.txt` only on failure (removed after a clean run); the package ships an empty `games/`.
  - Refactor: `main.rs` split into `frontend.rs` (window/audio/pads, shared), `game.rs` (the per-game loop; cleanup now always runs, even after an error), `menu.rs`, `layout.rs`, `library.rs`, `font.rs`. `SaveFile::open/disabled` take the save path; `Audio::prime()` added.
  - Tests: 84 gb-sdl tests (menu navigation/wrap/paging/scroll/refresh/render, key repeat timing, font, scan, layout incl. legacy-save move, argument modes). `GB_SDL_DUMP_MENU=x.png cargo test -p gb-sdl dump_menu` writes a picture of the list (candidate README screenshot, uses made-up game names).
  - Checked headless (`SDL_VIDEODRIVER=dummy`): folder mode starts and idles 3 s without creating any file; a missing `games/` shows the help screen; direct mode still plays; packaged `run.sh` leaves `last_error.txt` only on failure.
  - **Not verified by a test:** pressing a key/button in the list to launch a game, and coming back from it (the glue between `menu::run` and `game::play`), plus the Start+Select exit. Same SDL-input limitation as task 5; the owner's Deck/desktop check covers it.
```
$ cargo test --workspace (WSL) -> all suites ok, 0 failed; gb-sdl 84 passed; clippy -D warnings clean; fmt clean
$ scripts/package_deck.sh -> release/gb-sdl-deck.tar.gz (328K) with gb-sdl, run.sh, config.ini, README.txt, LICENSE, empty games/
```

- [x] Task 7 REVERTED (2026-11-17, owner decision): rewind removed. On the Deck, with `rewind = true`, L2 did nothing (R2 fast-forward worked), so the owner asked to drop the feature. Removed: `rewind.rs`, the `rewind*` config keys, `Action::Rewind` and its R / L2 bindings, the game-loop code, docs, package README, and the rewind tests. Old config files that still contain the rewind settings load fine: those keys are ignored with a warning (`REMOVED_SETTINGS` in `config.rs`, covered by a test) so Game Mode never fails to start because of a leftover line. Save states (task 3/5) are unaffected. Cause of the L2 failure was never found (not investigated, by decision); the trigger-axis code is shared with R2, which works.
- [x] Fast-forward REMOVED too (2026-11-17, owner decision, after rewind): on the Deck R2 only muted the sound (no visible speed-up) and L2 rewind did nothing. Removed `Action::FastForward`, `fast_forward_speed`, the F / R2 bindings and the whole analogue-trigger path (`PadInput`, trigger edge tracking, `TRIGGER_THRESHOLD`); the pad now only maps buttons and the left stick. `fast_forward_speed`, `key.fast_forward`, `pad.fast_forward` join the ignored-with-a-message list (`REMOVED_SETTINGS`) so an old config.ini still loads. Slow motion (S) kept. Causes of the R2 / L2 failures were not investigated (owner chose removal). Docs, template and package README updated.
  - Housekeeping: the working tree had been put back to the pre-removal versions of `config.rs`, `game.rs`, `main.rs`, `config.example.ini` and `rewind.rs` after commit `8407f3d` (rewind removal) had been made. They were byte-identical to `87dae8a`, so I restored them to HEAD (`git checkout HEAD -- ...`, nothing lost) before removing fast-forward.
```
$ cargo fmt --all -- --check -> clean;  cargo clippy --workspace --all-targets -- -D warnings -> clean
$ cargo test --workspace (WSL) -> every suite ok, 0 failed (gb-core 164, save_state 18, gb_local 2, gb-sdl 75)
$ scripts/package_deck.sh -> release/gb-sdl-deck.tar.gz (320K)
```

- [x] Task 9, performance (2026-11-17, WSL, AMD Ryzen 5 7520U, release build, headless with SDL dummy video/audio drivers): `gb-sdl` at 1x speed, 3000 frames (about 48 s of game time): owner GB ROM 1 **6.0 s CPU / 48.0 s wall = about 13% of one core**, owner GBC ROM 1 (CGB) 6.9 s / 47.9 s = about 15%; 0 audio underruns. Emulation alone (`gb-cli`, no window or audio): 12000 frames in 16.7 s (owner GB ROM 1) and 19.3 s (owner GBC ROM 1) = about 12x real time. The dummy driver uses a software renderer, so a real GPU window does less. One change justified by the numbers: `lto = "fat"` in the release profile (owner GB ROM 1, 6000 frames, 8.4 s -> 6.8 s, about 20% faster, measured twice). Nothing else was worth fixing. Not measured: the Deck itself (the owner can run `top` while playing; expect a bit more than here, since the Deck's cores are slower than this laptop's).
- [x] Task 11, CI: `.github/workflows/ci.yml` now caches the build, fails if the downloaded ROM bundle or Doctor logs are missing (so ROM tests cannot all skip and look green), runs `scripts/run_all_tests.sh` (scoreboard shown in the job summary), runs `scripts/check_docs.sh`, builds the Deck package and uploads it with the full test log. **Not observed:** I cannot see GitHub from here, so the first remote run still has to be checked by the owner. The same commands pass locally in WSL.
- [x] Task 13, robustness (`crates/gb-core/tests/robustness.rs`, 7 tests, about 6 s, fixed seeds, every loop bounded by a step count): files shorter than a header (every length 0..0x150); all 256 cartridge-type bytes (exactly the 15 supported ones are played, the rest refused); 400 random-noise ROMs; 600 damaged valid ROMs with headers that lie about ROM and RAM size, random code, random bytes flipped, random mapper register traffic; corrupt battery saves of every boundary length for every battery type; RTC footers filled with 0x00/0xFF/0x7F/0x80 and absurd elapsed times; 300 random, many truncated and 300 bit-flipped save states. **It found one real bug:** `Rtc::advance_seconds` in `mbc3.rs` added elapsed seconds with a plain `+`, which overflows (panic in a debug build, silent wrap in release) for absurd values; fixed with `saturating_add`. The frontend cannot reach it with realistic input (elapsed time is now minus a stored timestamp), but a bad save file should not be able to reach an unchecked addition. Also run on the real binaries with generated corrupt files in `/tmp` (not committed): empty, 1000-byte and 200000-byte truncated, 40 KB of noise, cartridge type 0xFF, ROM size code 0xFF, 5000 noise bytes in the middle of owner GB ROM 1, a header claiming 8 MB / 128 KB RAM in a 32 KB file, a 100-byte and a 1 MB garbage `.sav`: `gb-cli` and `gb-sdl` print a one-line error and exit 1 for empty, noise, type 0xFF and size 0xFF; play the others without crashing; and move a bad `.sav` aside as `.sav.bad`. No panic, no hang.
- [x] Task 12 (audit part): `unsafe` appears nowhere in the workspace; the core uses no `std::fs/thread/time/env/net`; in non-test code the only `expect`s are two on constant 64-byte arrays (`ppu/mod.rs`), one in `font.rs` (the table has `?`) and one in `layout.rs` (an infinite iterator); every other failure path returns an error.
- [x] Task 10, docs: `README.md` rewritten (it still said phase 0), `docs/ARCHITECTURE.md` written (timing model, components, frontend modules, how to add a mapper, save-state rules, how to add a test suite, known simplifications), screenshots in `docs/images/` (game list with made-up names, dmg-acid2 and cgb-acid2 output from this emulator; no commercial game anywhere). I chose the screenshots myself (my earlier proposal was not answered; easy to swap).
- [x] Phase 9 changed (owner decision 2026-11-17): the Game Boy Advance phase was removed (`docs/phases/09-gba.md` deleted, CLAUDE.md goal/non-goals/stack/index/BIOS lines, REFERENCES.md section, phase 8 notes, `.gitignore` wording) and replaced by `docs/phases/09-cleanup.md`.

### Phase 8 gate
- [x] `docs/ACCURACY.md` current and script-produced (337 passed, 0 failed, 1 deliberate skip on 2026-11-17).
- [x] Save states: round-trip determinism test (framebuffer, audio, bytes) at awkward moments, 18 tests (task 3).
- [~] Steam Deck package: owner confirmed on 2026-11-17 that the list, controls, audio, saves and exit work (rewind and fast-forward did not and were removed). The package was rebuilt afterwards (without them, with LTO, with the cleanup below); **owner: one last launch of the newest `release/gb-sdl-deck.tar.gz` on the Deck would close this item.**
- [x] README, ARCHITECTURE, STEAMDECK docs complete; links checked by `scripts/check_docs.sh`.
- [~] CI: configuration updated and passing locally; first remote run not observed (see task 11). Robustness test passes.

## Phase 9 — Cleanup: log (started 2026-11-17)
- **Dead-code search.** (1) `gb-cli` and `gb-sdl` are binary crates, so rustc's dead-code lint already covers every item (clippy runs with `-D warnings`): nothing found. (2) `gb-core` is a library, where `pub` items are never reported as dead. I made every component module private (`apu bus cpu dma hdma interrupts io joypad serial timer`; kept public: `cartridge`, `ppu`, `state`, `input_script`, `mooneye`, which the frontends or tests import) and dropped the unused `Bus`/`Cpu` re-exports, then let the compiler look inside: it found exactly two dead things, **removed/narrowed**: the `INTERRUPT_MASK` re-export in `bus.rs`, and `REG_NR50`, which only the unit tests name (now `#[cfg(test)]`). (3) My first scripted search (names appearing once in the workspace) found nothing the compiler did not; names reused elsewhere hide dead items, so the compiler result is the one to trust. (4) No unused dependencies (`png`, `clap`, `sdl2` are all imported), no unused scripts, no stray files, the only `#[allow]`s are two `dead_code` on test-helper modules compiled into several test binaries (needed).
- **Kept on purpose:** `GameBoy::cpu()` / `bus()` (used by tracing, the Mooneye check and the tests), `Header::cgb_only` and the other small accessors used only by unit tests (they document header semantics), the `REMOVED_SETTINGS` list in `config.rs` (old `config.ini` files still load).
- **Stale documentation fixed:** `lib.rs` ("Placeholder: nothing is executed yet"), `ppu/mod.rs` ("the DMG PPU"), `pacing.rs` (still planned audio pacing), `io.rs` ("phase 6 gives them behaviour"), `registers.rs`, `render.rs` (two "out of scope for phase N" remarks), `harness_smoke.rs`, `wave.rs`, a `gb-cli` comment, the CI comment, the whole README (was phase 0), CLAUDE.md layout/API/commands. Phase files 00-07 got a status note pointing to PROGRESS.md (their checklists were never ticked box by box; the evidence is in the per-phase sections above).
- New `scripts/check_docs.sh`: every relative markdown link must resolve (it fails on a deliberately broken link, passes on the tree); run by CI.
- No behaviour change: the scoreboard is identical except for the new suites.
```
$ scripts/run_all_tests.sh (WSL, final tree) -> TOTAL 337 passed, 0 failed, 0 ignored, 1 skipped
  (gb_core 164, cpu_instrs 12, doctor_trace 11, mooneye 9, gb_local 2 [approved hashes match], robustness 7, save_state 18, gb_sdl 75)
$ cargo fmt --all -- --check -> clean;  cargo clippy --workspace --all-targets -- -D warnings -> clean
$ scripts/check_docs.sh -> all relative markdown links resolve (18 files checked)
$ scripts/package_deck.sh -> release/gb-sdl-deck.tar.gz (304K)
```

### Next (resume here)
1. Owner: launch the newest `release/gb-sdl-deck.tar.gz` once on the Deck (item in "Phase 8 gate"), and check the first GitHub Actions run of `ci.yml` goes green.
2. Phase 9 is done once those two are confirmed; then the project is complete. Optional later ideas: remember the last-played game across launches (one extra file), deeper accuracy work listed in `docs/ACCURACY.md`.
3. Windows Smart App Control blocks test executables: build and test in WSL with a login shell (`wsl bash -lc ...`) so cargo is on PATH.
