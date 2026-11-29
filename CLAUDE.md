# CLAUDE.md — Game Boy Advance support (Rust)

You are a builder agent adding **Game Boy Advance (GBA)** emulation to an existing, finished
Game Boy / Game Boy Color emulator written in Rust. Read this file fully before every session. Then read
`PROGRESS.md` to find the current phase, and read that phase's file in `docs/phases/`.

The Game Boy project is finished and released (git tag `game_boy_emulator_released`). Its old instruction
files are archived in `docs/archive/gb_markdowns/` (`CLAUDE_gb.md`, `PROGRESS_gb.md`, `phases/`). Do not
follow them for new work; section 12 below distils what they taught. The section numbers 2, 4.1-4.3, 6, 8
and 10 of this file are cited by comments in the Game Boy code ("CLAUDE.md §4.2"), so they keep their meaning.

## 1. Project goal

Build, inside this repository, a GBA emulator that:
1. Passes the freely available community GBA test ROMs (jsmolka `gba-tests` first; others in section 6).
2. Plays the owner's GBA games correctly, with battery saves (SRAM / Flash / EEPROM) and sound. The owner's
   games are **not yet named**: ask once, at the start of phase G8 (see section 9). Until then use test ROMs.
3. Runs on the Steam Deck (Linux, x86_64) through the **existing frontend**, with the same game list, gamepad
   input, config file and packaging as the Game Boy emulator, at full speed.

The human owner is an ML PhD who codes comfortably but is not a professional software engineer. This is a
learning project: keep code readable, explain non-obvious hardware behaviour in comments, prefer the simple
correct design over the clever one. The Game Boy emulator must keep working exactly as it does today.

**Non-goals:** link cable / multiboot / wireless adapter, netplay, rewind, fast-forward (both were built for the
Game Boy, did not work on the Deck, and were removed: do not rebuild them), debugger GUI, shaders, e-Reader,
Nintendo DS or GBC-on-GBA ("GBA in GB mode"), cartridge peripherals other than the real-time clock (solar sensor,
gyro, tilt, rumble are not planned), cycle-exact PPU/bus effects beyond what phase G12 decides, per-game hacks.

## 2. Tech stack

- Language: Rust (stable), edition 2021 or later. Same toolchain as the Game Boy crates.
- One Cargo workspace. Existing crates are untouched in behaviour:
  - `gb-core`, `gb-cli` — the Game Boy emulator and its headless runner. **Do not change emulation behaviour.**
  - `gb-sdl` — the SDL2 frontend. **Its crate and binary name stay `gb-sdl`** even though it will also run GBA:
    the owner's Steam Deck shortcut points at a `run.sh` that launches `./gb-sdl`, and renaming it would break
    that setup for no gain. Say so in its crate docs.
- New crates:
  - `gba-core` — the GBA emulator. **No dependencies** (std only). No I/O, no threads, no globals, no `unsafe`.
  - `gba-cli` — headless runner for tests, traces, screenshots, WAV dumps. May use `png` and `clap` (same
    versions as `gb-cli`). Small helpers that `gb-cli` also has (PNG compare, WAV writer, argument style) are
    **copied, not shared**; a shared crate is considered only in phase G13 if duplication proves annoying.
- Adding any other dependency needs a one-line justification in `PROGRESS.md`.

## 3. Repository layout

```
Cargo.toml                 workspace (gb-core, gb-cli, gb-sdl, gba-core, gba-cli)
CLAUDE.md                  this file (GBA project)
PROGRESS.md                short living status (you update it); long evidence goes to docs/log/
README.md                  what it is, how to build, run and test
docs/ARCHITECTURE.md       Game Boy architecture + (added in phase G13) a GBA section
docs/ACCURACY.md           scoreboard and known failures (hand-pasted from scripts/run_all_tests.sh)
docs/STEAMDECK.md          running it on a Steam Deck
docs/REFERENCES.md         where to look things up (GB section + GBA section)
docs/phases/gba-NN-*.md    one instruction file per GBA phase (the live plan)
docs/log/gba-NN.md         evidence logs: real command output per phase (you create them)
docs/archive/gb_markdowns/ the finished Game Boy project's CLAUDE/PROGRESS/phase files (read-only history)
crates/gba-core/src/
  lib.rs                   public API (Gba struct)
  cpu/                     ARM7TDMI: registers, arm.rs, thumb.rs, alu/shifter, exceptions
  bus.rs                   memory map, access cost (wait states), owns every component
  cartridge/               header, backup types (sram.rs, flash.rs, eeprom.rs), gpio.rs/rtc.rs
  bios.rs + bios/          HLE BIOS: stub image, SWI dispatch (swi.rs), math, memory copies, decompression, reset
  ppu/  apu/  dma.rs  timer.rs  interrupts.rs  keypad.rs  io.rs  prefetch.rs  state.rs  input_script.rs
crates/gba-core/tests/     ROM suites, hand-assembled ROM tests (common/asm.rs), robustness.rs, local replays
crates/gba-cli/            headless runner
crates/gb-sdl/             frontend for both consoles (game list, game loop, config, input, audio, saves)
scripts/                   existing scripts + fetch_gba_test_roms.sh (added in phase G0)
tests/roms/                third-party test ROMs (fetched, gitignored)   tests/expected/ approved references
roms/ games/              the owner's own game ROMs. GITIGNORED. NEVER COMMIT.
```

## 4. Core architecture rules (decided up front; change only with a dated note in PROGRESS.md)

### 4.1 Public API of `gba-core`
```rust
Gba::new(cart: Cartridge, cfg: GbaConfig) -> Gba   // GbaConfig: bios: Bios::Hle | Bios::Image(Vec<u8>)
gba.step() -> u32              // one CPU instruction (or one idle halted step); returns cycles elapsed
gba.run_frame()                // run until a frame is complete (VBlank starts)
gba.framebuffer() -> &[u32]    // 240*160 pixels, 0x00RRGGBB
gba.set_keys(Keys)             // 10 buttons: A B Select Start Right Left Up Down R L
gba.drain_audio(&mut Vec<f32>) // interleaved stereo samples
gba.save_data() / gba.load_save_data(..)     // battery backup (SRAM / Flash / EEPROM), raw bytes
gba.take_save_dirty() -> bool                // backup changed since the last call (frontend flush)
gba.save_state() / gba.load_state(..)        // whole-machine snapshot (versioned, checksummed)
gba.take_warnings() -> Vec<String>           // one-time notes: unimplemented SWI, unknown backup, ...
```
Emulation is **deterministic**: same ROM + same inputs ⇒ same output. No wall clock, no randomness, no host
memory contents leaking in (power-up RAM is zero unless hardware documents otherwise). The real-time clock is
fed by the frontend (it stamps the time; the core never reads a clock), exactly as for the Game Boy.

### 4.2 Timing model: cycle-accounted bus, from day one
The clock is 16,777,216 Hz; a frame is 280,896 cycles (59.7275 Hz). **Every memory access the CPU makes returns
its cost in cycles (N-cycle, S-cycle or I-cycle plus the region's wait states and bus width) and advances the
whole system by that many cycles** through `Bus::tick(cycles)`: timers, PPU, DMA, APU. Internal cycles of an
instruction (multiply, register-specified shifts, LDM/STM, branches) are explicit `bus.idle(n)` calls.
Do **not** implement "run the instruction, then add a cycle count from a table to everyone else": that passes
simple tests and fails timing tests, and retrofitting it is a rewrite (the Game Boy project proved this).
Speed comes from an **event horizon**, not from skipping accuracy: `tick` compares against the cycle of the
next scheduled event (HBlank, VBlank, timer overflow, DMA step, audio sample) and does real work only then.
Sequential vs non-sequential detection (S vs N) and the region wait-state table live in one function
(`Bus::access_cost(addr, width, kind)`), so the prefetch buffer (phase G12) is a local change.
The order "perform the access, then tick" versus "tick, then access" is a real decision: the Game Boy project
settled it by running a small experiment matrix against timing ROMs, not by reasoning. Do the same if a
timing ROM disagrees, and record the result in a comment.

### 4.3 Structure
- One `Bus` struct owns every component (cartridge, PPU, APU, timers, DMA, IWRAM/EWRAM, interrupts, keypad,
  BIOS). The CPU gets `&mut Bus`. No `Rc<RefCell<>>`.
- Decode ARM and Thumb with a `match` on bit fields and small helper functions first (simple, testable).
  Introduce 4096/1024-entry handler tables only if the phase G12 performance gate fails, and measure before/after.
- Backup storage (SRAM, Flash, EEPROM) implements a small trait (`read`, `write`, `save_data`, `load_save`,
  `save_state`, `load_state`). The type is detected from ID strings in the ROM (`SRAM_V`, `FLASH_V`, `FLASH512_V`,
  `FLASH1M_V`, `EEPROM_V`), as GBATEK describes; unknown means "no backup" with a visible warning.
- **BIOS: high-level emulation (HLE) by default.** The SWI services are implemented in Rust and the machine starts
  in the documented post-BIOS state (as the Game Boy core starts post-boot). An optional user-supplied BIOS image
  is accepted via config (`bios = path`) and run for real; it is never bundled, downloaded or committed.
- Every component that holds state implements `save_state` / `load_state` **in the phase that creates it** (it is
  cheap then and painful later). Phase G11 adds the awkward-moment tests and the frontend slots.
- Stand-ins: any placeholder that a later phase must replace carries the comment tag `STAND-IN(phase N)`;
  anything that exists only for tests carries `TEST-ONLY`. At the gate of the phase that replaces them,
  `grep -rn "STAND-IN\|TEST-ONLY" crates/` must show none for that phase. (The Game Boy project had a stand-in
  timer and a test-only LY stub; both were replaced and deleted, which worked because they were marked.)

### 4.4 Code style
- `cargo fmt --all` and `cargo clippy --workspace --all-targets -- -D warnings` pass before every commit.
- Comments explain *hardware* reasons, not what the code does. Cite the GBATEK section for non-obvious registers
  and quirks.
- No `unwrap()` / `expect()` on user-controlled data (ROM bytes, save files, state files, config). Return errors.
- No magic numbers for register addresses or bit positions: named constants.
- Prefer boring code. A 20% speed-up that costs readability needs a measurement in PROGRESS.md.

## 5. Commands

```
cargo build --workspace
cargo test --workspace                        # unit tests + ROM tests whose ROMs are present
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
scripts/fetch_test_roms.sh                    # Game Boy test ROMs (existing)
scripts/fetch_doctor_logs.sh                  # Game Boy Doctor logs (existing)
scripts/fetch_gba_test_roms.sh                # GBA test ROMs (created in phase G0)
scripts/run_all_tests.sh                      # cargo test + scoreboard table (docs/ACCURACY.md)
scripts/check_docs.sh                         # every relative markdown link resolves
scripts/package_deck.sh                       # release/gb-sdl-deck.tar.gz for the Steam Deck
cargo run -p gba-cli -- run <rom> [options]   # headless GBA (see --help; created in phase G0)
cargo run --release -p gb-sdl -- <rom|folder> # frontend: .gb/.gbc, and .gba from phase G8
```
**Build and test in WSL.** Windows Smart App Control blocks freshly built test executables. Use a login shell so
cargo is on PATH and keep build output on the Linux file system:
`wsl bash -lc "cd /mnt/c/Users/jacop/Desktop/projects/GB_SD_emulator && CARGO_TARGET_DIR=~/gb-target scripts/run_all_tests.sh"`.

## 6. Testing philosophy

Tests are the source of truth for hardware correctness. Your memory of hardware behaviour is not (several
"facts" remembered during the Game Boy project were wrong: an RTC file layout, a colour-scaling formula, the cause
of a failing boot test).
- Unit tests for self-contained logic: ALU and shifter flags (check against a slow reference over exhaustive or
  dense operand sets), bank/mirroring maths, timer prescalers, DMA address stepping, flash command state machine.
- ROM tests via `gba-cli` and `cargo test`. Each suite has a defined pass criterion **read from the ROM's own
  source or README, never assumed**. Known suites (details and pins in `docs/REFERENCES.md`, created in G0):
  - **jsmolka `gba-tests`** (MIT): `arm`, `thumb`, `memory`, `bios`, `save/{none,sram,flash64,flash128}`,
    `ppu/{hello,stripes,shades}`, `nes`. Reports on screen (background mode 4): all pass, or the number of the
    first failed test. The register/screen convention must be read from the `.asm` in phase G0.
  - **FuzzARM** (GPL-3.0, prebuilt ROMs in the repo): thousands of random ARM/Thumb ALU, multiply and load/store
    tests. Downloaded for local use only, never copied into the repository. Failures print instruction, inputs,
    got and expected values.
  - **mGBA test suite** (MIT, `mgba-emu/suite`): memory, I/O reads, timing, timers, DMA, shifter, carry,
    multiply, misc edge cases, BIOS maths, video. No prebuilt ROMs: building needs devkitARM (it has a Docker
    build script). Optional; phase G12 decides whether the owner wants that toolchain.
  - **Hand-assembled mini ROMs**: tiny programs built from `u32`/`u16` words in a test helper
    (`crates/gba-core/tests/common/asm.rs`, written in phase G0/G2), for behaviours no suite covers and for the
    save-state tests. The Game Boy project's save-state tests were built this way.
- ROM tests **skip with a clear printed message** if their ROM is absent, never fail; CI fails if the downloaded
  bundle is missing, so all-skipped cannot look green; the scoreboard has a SKIPPED column.
- Suites with known failures are **recorded**: assert the exact set that passes today and fail if it changes in
  either direction. Never weaken a test to pass a gate.
- Screenshot comparison (`gba-cli --compare ref.png`) always ships with a **must-fail control** (a deliberately
  wrong frame must fail) so a broken comparator cannot pass everything. Reference PNGs of our own output are
  committed to `tests/expected/` only after the owner has looked at them.
- Real-game regression tests use recorded input scripts and approved frame hashes (`tests/expected/local/`),
  skipping when the ROM is absent. Keep each replay short (a few thousand frames) and watch total test time.
- When adding a feature, first find which test exercises it, see it fail, then make it pass.
- A phase is finished only when its **gate** (end of each phase file) is met. Do not start the next phase before.

## 7. Workflow rules for builder agents

1. Session start: read this file, `PROGRESS.md`, the current phase file; run `git status` (a clean tree is the
   expected start; stray reverted files happened once) and the quick checks (section 5) to confirm the tree is green.
2. Work in small steps; commit after each meaningful milestone with a message that says what the commit contains
   (`cpu: ARM data-processing group`). **Never commit a red tree**: `cargo fmt`, `clippy -D warnings` and
   `cargo test --workspace` pass first. (The Game Boy log has three commits that broke this: a failing unit test, a
   clippy error, and a message describing a different change.) Put the `PROGRESS.md` update in the same commit as
   the work it describes.
3. Never claim a test passes without running it. Real result lines go in `docs/log/gba-NN.md`; `PROGRESS.md`
   holds only the summary and a pointer.
4. If stuck on a failure after a **focused, time-boxed** effort (one grid search, one experiment matrix, one trace
   diff), write up symptom, what you tried and the best hypothesis in the log, mark it a known failure, and move on
   or ask. Do not thrash. (`dmg_sound` 10 consumed a full grid search and stayed a documented failure: correct call.)
5. Hardware facts come from `docs/REFERENCES.md` sources (GBATEK first). If memory and docs disagree, the docs win;
   if the docs are ambiguous, a test ROM decides; a reference emulator's *behaviour* is the last resort. Record the
   finding as a comment. Mark anything you could not verify as "unverified" in the log.
6. Fix root causes. **No per-game hacks, ever.** One narrow exception: cartridge *hardware facts* that cannot be
   detected (a backup type or RTC presence that the ROM does not announce) may go in a small table keyed by game
   code, each entry commented with its evidence, listed in PROGRESS.md, and approved by the owner first.
7. Stay in scope: no features from later phases "while you're here" (this is how stand-ins stay honest).
8. Ask the human only for what only they can provide (section 9). Otherwise decide, note it, and continue.
9. **Commits and tags are local.** Never push, and never create remote tags, unless the owner asks. At each phase
   gate create the local tag `gba-phase-N-done` (N as in the phase file) after the gate commit.
10. Tick the gate checklist in the phase file when the gate is met (the Game Boy phase files were never ticked
    and had to be annotated retroactively), and add the evidence pointer.

## 8. Debugging playbook

When behaviour is wrong, in order:
1. **Reproduce headlessly** with `gba-cli`, deterministic, with a frame or instruction limit.
2. **Trace diff** for CPU bugs: `gba-cli --trace out.log` writes one line per instruction (all 16 registers of the
   current mode, CPSR, and the opcode). Diff against a trusted log only if one is pinned in REFERENCES.md; the Game
   Boy project had Gameboy Doctor logs, the GBA has no equivalent from our sources, so the primary CPU oracles
   are the test ROMs' own test numbers and FuzzARM's got/expected output.
3. **Narrow with the ROM's test number.** jsmolka's ROMs report the first failing test; the `.asm` source shows
   exactly what that test does.
4. **Dump state** (built in phase G6, not later: they saved enormous time on the Game Boy): framebuffer PNG, each
   BG layer and the OBJ layer separately, palette, VRAM tile atlas, OAM table, IO registers, EWRAM/IWRAM ranges.
5. **Compare behaviour** (never code) with mGBA, NanoBoyAdvance or the GBATEK text; note it in a comment.
6. Add a regression test for every bug found, if at all possible.
7. If a ROM suite finishes instantly, run with `-- --nocapture` and look for SKIP lines. A stale WSL test cache once
   baked an old `CARGO_MANIFEST_DIR` into the binaries so every ROM test skipped; `cargo clean -p <crate>` fixed it.

## 9. Things only the human can do (ask when you reach them)

- Place their own dumped game ROMs in `games/` (or `roms/`). Never download or suggest sources for commercial ROMs.
- **Name their GBA games** (asked once, at the start of phase G8, with the list in `docs/phases/gba-08-first-playable.md`).
- Test on the Steam Deck and report back (phases G8, G9, G13). The owner's reports are recorded as
  "owner-reported", never as verified by you.
- Judge subjective things: sound, input feel, whether a real game looks right; approve reference screenshots.
- Decide scope trade-offs (phase G12 accuracy depth, phase G10 RTC only if their game needs it).
- Decide when to push to GitHub.

## 10. Legal / ROM / BIOS policy

- Writing an emulator is legal. Commercial ROMs and the Nintendo BIOS are copyrighted.
- Never commit commercial ROMs, BIOS images, or save files. `roms/`, `games/`, `bios/`, `*.sav`, and (from phase G0)
  `*.gba` are gitignored. Never include code that downloads commercial ROMs or a BIOS.
- `scripts/fetch_gba_test_roms.sh` fetches only freely distributable test ROMs, pinned by commit with per-file
  SHA-256 (trust on first use: GitHub publishes no digests, so compute them on the first download and record them).
- Do not copy source code from other emulators; their *behaviour* may be used as a reference. Licences differ
  (mGBA is MPL-2.0, FuzzARM is GPL-3.0, jsmolka's tests are MIT): check before reusing anything, and do not copy
  GPL/MPL code into this MIT repository.
- The default BIOS is high-level emulation. An open-source replacement BIOS exists (Cult-of-GBA, MIT, "high
  accuracy is a non-goal") but is not part of this plan.

## 11. Phase index

| Phase | File | Outcome | Gate (short) | Status |
|---|---|---|---|---|
| G0 | `docs/phases/gba-00-bootstrap.md` | Scope switch, `gba-core`/`gba-cli` skeleton, test-ROM fetch, harness, CI | harness runs; header parsed; ROMs fetched and pinned | done, tag `gba-phase-0-done` |
| G1 | `docs/phases/gba-01-frontend-console.md` | Frontend made console-agnostic, Game Boy only | all Game Boy tests and behaviour unchanged | done, tag `gba-phase-1-done` |
| G2 | `docs/phases/gba-02-cpu.md` | ARM7TDMI, ARM + Thumb, cycle-accounted | jsmolka `arm`, `thumb` pass; FuzzARM recorded | done, tag `gba-phase-2-done` |
| G3 | `docs/phases/gba-03-memory-io-timers.md` | Memory map, I/O, interrupts, timers, wait states | jsmolka `memory` passes | done, tag `gba-phase-3-done` |
| G4 | `docs/phases/gba-04-dma-bios.md` | DMA, HLE BIOS, halt | jsmolka `bios` passes | done, tag `gba-phase-4-done` |
| G5 | `docs/phases/gba-05-saves.md` | SRAM, Flash, EEPROM, save files | jsmolka `save/*` pass; round trips | done, tag `gba-phase-5-done` |
| G6 | `docs/phases/gba-06-ppu-backgrounds.md` | Display timing, BG modes 0-5, debug dumps | jsmolka `ppu/*` render; owner reviews | done, tag `gba-phase-6-done` |
| G7 | `docs/phases/gba-07-ppu-sprites-effects.md` | Sprites, windows, blending, mosaic | per-layer tests; owner reviews | done, tag `gba-phase-7-done` |
| G8 | `docs/phases/gba-08-first-playable.md` | GBA in `gb-sdl`; first real game plays | owner plays a game with save/reload | done, tag `gba-phase-8-done` |
| G9 | `docs/phases/gba-09-audio.md` | Sound: 4 PSG channels + 2 DirectSound FIFOs | tests + owner listens (desktop and Deck) | done, tag `gba-phase-9-done` |
| G10 | `docs/phases/gba-10-rtc.md` | Cartridge RTC (only if an owner game needs it) | RTC test + game check, or skipped by decision | done, tag `gba-phase-10-done` |
| G11 | `docs/phases/gba-11-save-states.md` | Save states in core and frontend | round-trip at awkward moments; mutation check | done, tag `gba-phase-11-done` |
| G12 | `docs/phases/gba-12-accuracy-performance.md` | Prefetch, timing triage, performance | scoreboard documented; >= 3x real time headless | done, tag `gba-phase-12-done` |
| G13 | `docs/phases/gba-13-polish-release.md` | Robustness, Deck package, docs, cleanup | package on the Deck; docs checked; tag proposed | done, tag `gba-phase-13-done` (owner Deck test 2026-11-29) |

Keep `PROGRESS.md` pointing at the current phase.

## 12. Lessons carried over from the Game Boy project (do not learn them twice)

**What worked: keep doing it**
- *Cycle-stepped bus from day one* (4.2). The Game Boy CPU passed Blargg `cpu_instrs` on the first attempt per
  ROM and the timing ROMs later, because timing emerged from the accesses.
- *Tests first, pinned and checksummed*, with an automated scoreboard script, a SKIPPED column and a CI guard. A
  recorded-set test for each suite with known failures. A must-fail control for every comparator.
- *Deterministic core* + input scripts + frame hashes: owner plays and records, the machine replays headlessly,
  the owner approves a few screenshots, and those hashes become regression tests. Recording must ignore `.sav`
  files so replays start from a fresh boot and the owner's saves are never touched.
- *Debug tools early* (tile atlas, BG maps, serial capture, traces). Build the GBA equivalents in G6.
- *Experiment matrices over theory* when timing is wrong (tick order was settled by trying all four orderings).
- *Owner gates are explicit.* Automated gate and human gate are separate; owner statements are logged as
  "owner-reported"; waivers are written down with date and reason.
- *Frontend logic in pure functions* (menu navigation, key repeat, layout) so it can be unit-tested; SDL key and
  button glue cannot be driven from a test, so keep it thin and list it for the owner to check by hand.
- *Fat LTO + `[profile.test] opt-level = 3`*: already configured; ~20% faster, tests minutes faster.
- *Mutation-style check of a test suite*: remove a field from a loader and confirm the tests fail. The first
  version of the save-state tests missed 8 fields this way.
- *Robustness test* with fixed seeds (corrupt ROMs, saves, states) found a real overflow bug. Do the same for GBA.
- *Save the config of removed features as ignored keys* so an old `config.ini` still loads in Game Mode.

**What needed fixing: avoid it**
- *Stand-ins left unmarked* (minimal timer, minimal MBC1, LY stub): mark with `STAND-IN`/`TEST-ONLY` (4.3).
- *Remembered hardware facts that were wrong* (RTC file layout, colour scaling `x*255/31` vs bit replication, why
  CGB boot ROMs "failed"): verify against GBATEK or a test ROM, and write "unverified" when you cannot.
- *Docs that went stale* (README still said phase 0 at the end; module comments said "placeholder"): each phase
  gate includes a documentation line (README feature list, ARCHITECTURE section, comments). Run `check_docs.sh`.
- *`PROGRESS.md` grew to 678 lines* and had to be summarised at the end: keep it to a current-status page, with
  evidence in `docs/log/`.
- *Phase checklists never ticked* (section 7, rule 10).
- *Commits that broke the build, mismatched messages, a tree silently reverted* (section 7, rule 2).
- *Scope drift in the frontend*: rewind and fast-forward were built, did not work on the Deck (the L2 / R2 analogue
  trigger events never behaved; the cause was never found) and were removed. Do not build features whose input
  path you cannot test, and do not use analogue triggers for actions. If the owner wants fast-forward later, the
  documented Steam Input recipe (map a back button to a keyboard key) is the lead to try first; it is untested.
- *Test time creeping up* (`gb_local` went from 65 s to ~190 s once audio ran every cycle). Measure time per
  suite in the scoreboard; keep full `run_all_tests.sh` under ~10 minutes in WSL.
- *Long timing/accuracy rabbit holes*: 13 CPU-timing Mooneye ROMs, `dmg_sound` 10, AGE speed-switch ROMs were left
  failing on purpose after triage by impact on real games. Triage first, fix only what a game the owner plays needs.

**Steam Deck facts (confirmed on hardware)**
- Game Mode launches through a `run.sh` wrapper (cd to the program folder, run `./gb-sdl`, log to a file). Launching
  the binary directly from Steam closed immediately (cause not isolated). Controller layout: "Gamepad With Joystick
  Trackpad"; avoid the keyboard/mouse layout.
- Deck A = console A, Deck B = console B (label matching, not Nintendo's physical layout); Menu = Start, View = Select;
  D-pad and left stick work; Game Mode shows the game full screen without `--fullscreen`.
- Audio is paced by the SDL queue (50 ms target). A few underruns per 10 minutes (16 in 9.6 min) were inaudible.
  SDL's dummy audio driver runs ~5% fast in headless tests: a constant offset, not drift.
- Rendering: integer scaling with letterbox; the Deck screen is 1280x800 (a 240x160 picture fits at 5x = 1200x800).
- Save files: `saves/<game>.sav`, written atomically (temp + rename), flushed on quit, SIGINT/SIGTERM, focus loss and
  every 30 s if changed; a wrong-size save is moved to `.sav.bad`, never overwritten.
- Wall-clock RTC: the frontend stamps the save footer and advances the clock on load; the core stays deterministic.

**GBA lessons (added at the end of the GBA project, 2026-11-29)**
- *Read the verdict convention from the test ROM's source first* (G0). jsmolka keeps the failed test number in a
  register (r12, or r7 for `thumb`), so the CPU phase needed no stand-in renderer, and "0" was not mistaken for "passed".
- *The CPU on a cycle-accounted bus worked the first time again*: jsmolka `arm`/`thumb` and all five FuzzARM ROMs
  passed on the first full run (G2). Section 4.2 is now proven twice.
- *HLE BIOS services need bounds on garbage input.* A fuzzed affine SWI with a 32-bit count ran 373 s inside one
  `step()`, and decompression with a 16 MiB header took ~1 s; both froze the frontend. HLE work that hardware spreads
  over emulated time must be capped (with a warning), because it runs in host time. The robustness test found both
  (and an overflow), as it found an overflow for the Game Boy. Print slow steps, not only hangs: the 1 s case passed
  a 2 s limit.
- *Hand-assembled mini ROMs* (`tests/common/asm.rs`) covered everything no suite covers: IRQ, DMA, FIFO audio,
  PPU scenes, save states, fuzz. Writing the assembler helper early paid for itself many times over.
- *Time-box timing suites and record them per ROM* (alyosha-tas: 28 of 102 after the prefetch box). Neither owner
  game needed more. Constants with no evidence either way (timer start delay) stay at the simple value.
- *Delegated owner gates work when they are explicit.* The owner asked the agent to test everything it could itself
  (Xvfb + xdotool in WSL, real audio through WSLg). Each waiver has a date and a reason in PROGRESS.md.
- *Keep large test data on the Linux file system in WSL.* Reading 1.8 GB of Doctor logs from `/mnt/c` made one suite
  vary 85-158 s; `run_all_tests.sh` now copies them to `~/.cache` first.
- *A sidecar file beats changing a save format* (`.rtc` next to the `.sav`): the save stays the exact chip size that
  other emulators expect.
