# Phase G0 — Bootstrap: scope switch, skeleton, test-ROM fetch, harness

## Goal
Everything a later phase needs to plug into, with **no emulation yet**: the two new crates, pinned and checksummed
test ROMs, a header parser, a headless runner skeleton, a ROM-test harness that skips cleanly, a tiny ROM builder
for hand-assembled test programs, and CI. Also settle, from the ROMs' own source, how each test suite reports
pass/fail, because phases G2-G5 depend on it.

## Prerequisites
`CLAUDE.md` read. Git tag `game_boy_emulator_released` exists (the owner created it). WSL build works
(CLAUDE.md section 5). `cargo test --workspace` is green on the unchanged Game Boy code: run it first and record
the totals in `docs/log/gba-00.md`; these are the numbers no later phase may lower (337 passed, 0 failed,
1 deliberate skip at the end of the Game Boy project).

## Tasks
1. **Read the ROM sources before designing anything.** Fetch (read only) `jsmolka/gba-tests` `arm/arm.asm`,
   `thumb/thumb.asm`, `memory/memory.asm`, `bios/bios.asm`, `save/*.asm`, `ppu/*.asm` and the `lib/` folder. Write
   down, in `docs/REFERENCES.md`, for each suite: (a) how pass vs fail is encoded (the README says "all pass or the
   number of the first failed test is displayed on screen, background mode 4"; whether the number is also left in a
   register such as `r12`, and where a passing ROM ends up, is **not stated** and must be read from the source);
   (b) every hardware feature the ROM touches before it reports (VCOUNT/DISPSTAT polling, DMA, timers, IRQs, BIOS
   calls, save memory); (c) whether it needs a BIOS. This decides what phases G2-G5 must provide to get a verdict.
2. **Workspace**: add `crates/gba-core` (lib, no dependencies) and `crates/gba-cli` (bin; `png` and `clap` as in
   `gb-cli`, same versions) to the root `Cargo.toml`. Existing crates untouched.
3. **`.gitignore`**: add `*.gba` (never commit a ROM; test ROMs live in the already ignored `tests/roms/`), keep
   `bios/`. Check `git status` shows nothing new that should be ignored.
4. **`scripts/fetch_gba_test_roms.sh`**, modelled on `fetch_doctor_logs.sh` (read it first):
   - Pins: `jsmolka/gba-tests` at commit `a7113b67e63f83a9b321696ddd7042ccfad6c881` and `DenSinH/FuzzARM` at commit
     `a675329cd57da48e3e406216ba2d79dd7e09ee20` (both reported by a web lookup on 2026-11-22; **confirm with
     `git ls-remote` before pinning**; if a hash is wrong, pin the latest and record why).
   - Files from jsmolka: `arm/arm.gba thumb/thumb.gba memory/memory.gba bios/bios.gba save/none.gba save/sram.gba
     save/flash64.gba save/flash128.gba ppu/hello.gba ppu/stripes.gba ppu/shades.gba nes/nes.gba` (their `.asm`
     sources too, for reading). From FuzzARM: the five prebuilt ROMs (`ARM_DataProcessing.gba`, `ARM_Any.gba`,
     `THUMB_DataProcessing.gba`, `THUMB_Any.gba`, `FuzzARM.gba`). FuzzARM is GPL-3.0: download for local use, never
     commit or redistribute (CLAUDE.md section 10).
   - Per-file SHA-256, trust on first use (compute on the first download, paste into the script and
     `docs/REFERENCES.md`). Idempotent; verifies checksums; offline -> prints instructions, exits 0 (tests skip);
     a mismatch deletes the download and exits 1. Output in `tests/roms/gba/jsmolka/` and `tests/roms/gba/fuzzarm/`.
   - Test the failure paths on purpose (wrong hash, unreachable URL) and log them, as the Game Boy script's were.
5. **`gba-core` skeleton**:
   - `Cartridge::from_bytes(Vec<u8>) -> Result<Cartridge, CartridgeError>`: header at the start of the ROM (entry
     branch, 156-byte logo at 0x04, title 0xA0 (12 bytes), game code 0xAC (4), maker 0xB0 (2), fixed byte 0x96 at
     0xB2, version 0xBC, complement check at 0xBD over 0xA0..0xBC). Verify the layout and the complement formula in
     GBATEK "Cartridge Header" and unit-test it. A wrong logo or check byte is a **warning, not an error** (the real
     BIOS would refuse; ours is HLE). Reject empty ROMs, ROMs shorter than a header, and ROMs above 32 MiB.
   - `detect_backup(rom: &[u8]) -> BackupType` scanning for the ID strings (`EEPROM_V`, `SRAM_V`, `SRAM_F_V`,
     `FLASH_V`, `FLASH512_V`, `FLASH1M_V`; verify the list in GBATEK "Backup Media"), with unit tests including
     strings at the end of a 16 MiB buffer and a false-positive guard (the string must be followed by digits).
   - `Gba` with the API of CLAUDE.md 4.1 as non-panicking placeholders (zero framebuffer 240x160, empty audio),
     `Keys` (10 buttons, bit values in the order of the hardware KEYINPUT register: A, B, Select, Start, Right,
     Left, Up, Down, R, L), `GbaConfig { bios: Bios }`. Mark every placeholder `STAND-IN(phase N)`.
6. **`gba-cli run <rom>`** with these options. Implement what the core allows; the rest exit with code 2 and a
   clear "not implemented until phase G? " message. **Never print fake values** (a Game Boy lesson).
   `--frames N`, `--max-instructions N`, `--screenshot out.png`, `--compare ref.png` (exit non-zero and report the
   pixel diff count), `--trace out.log`, `--expect-reg rN=VALUE`, `--input script`, `--hash-at N,N`,
   `--screenshot-at N,N --screenshot-dir DIR`, `--wav out.wav`, `--bios path`, `--save file.sav` (load the
   backup before running and write it after; used by the save tests of phase G5). Without options it prints the parsed
   header (title, game code, maker, version, ROM size, header check OK/bad, detected backup type) and exits 0.
7. **Test harness** `crates/gba-core/tests/common/mod.rs` (and what `gba-cli` tests need): helper that locates a
   ROM under `tests/roms/gba/`, **skips with a printed `SKIP:` message if absent**, and later runs a ROM headlessly
   and returns registers / framebuffer. Add a deliberate missing-ROM smoke test so the scoreboard always shows one
   known skip. Add `tests/common/asm.rs`: a ROM builder (`RomBuilder::new().arm(&[u32]).thumb(&[u16]).build()`)
   that emits a valid header (correct complement), a branch over the header to the code, and pads to a legal size.
   Unit-test the builder against the header parser from task 5.
8. **CI** (`.github/workflows/ci.yml`): run `fetch_gba_test_roms.sh`, extend the "ROMs really there" guard to
   `tests/roms/gba/jsmolka`, so an empty bundle fails the job instead of skipping everything.
9. **`docs/REFERENCES.md`**: add the GBA section. Sources, all verified reachable on 2026-11-22:
   - **GBATEK** (the canonical reference): https://problemkaputt.de/gbatek.htm (the `gbadev.net/gbatek.html` URL is
     a 404; do not use it). Also the Pan Docs-equivalent reading order: ARM CPU, memory map, LCD, sound, DMA, timers,
     interrupts, BIOS functions, cartridge (header, backup, GPIO/RTC).
   - gbadev.net resources (https://gbadev.net/resources): CowBite spec, "The Audio Advance" (belogic.com/gba,
     audio hardware docs and basic test ROMs), TONC.
   - Test suites with licences and pins (section 6 of CLAUDE.md), including `nba-emu/hw-test` (hardware tests;
     contents **not yet checked**: look when you reach phase G12).
   - Reference emulators for behaviour only: mGBA (MPL-2.0), NanoBoyAdvance, no$gba.
10. **Docs**: README gets one honest line ("GBA support is in progress, see PROGRESS.md"). Create `docs/log/gba-00.md`
    with real command output. Update `PROGRESS.md`. Run `scripts/check_docs.sh`.

## Known pitfalls
- jsmolka ROMs report on screen in mode 4. Until the PPU exists the verdict must come from a register or memory
  value if the source provides one; if it does not, phase G2 builds a `TEST-ONLY` mode-4 renderer in `gba-cli`.
  Decide which now (task 1) and write the decision into the G2 section of `PROGRESS.md`.
- Do not confuse the ROM's 32-bit ARM entry with a Thumb entry: the first instruction at 0x08000000 is an ARM branch.
- Game Boy test ROMs and these live side by side: scripts and test names must not collide (`gba-` prefixes).

## Gate (definition of done)
- [x] `cargo build/fmt/clippy/test --workspace` clean; **Game Boy totals unchanged** (record before and after).
- [x] `scripts/fetch_gba_test_roms.sh` run twice (second run a no-op); failure paths exercised; hashes recorded.
- [x] `gba-cli run tests/roms/gba/jsmolka/arm/arm.gba` prints the header and exits 0; unsupported options exit 2.
- [x] REFERENCES.md has, per suite, the pass/fail convention **quoted from the source**, and the decision on how G2
      gets its verdict.
- [x] CI configuration updated (the owner observes the first remote run; you cannot: still pending).
- [x] README line, `docs/log/gba-00.md`, `PROGRESS.md` updated; this checklist ticked; local tag `gba-phase-0-done`.

## Out of scope
Any CPU, memory map, PPU or audio behaviour. No frontend changes (phase G1).

Evidence: `docs/log/gba-00.md`.
