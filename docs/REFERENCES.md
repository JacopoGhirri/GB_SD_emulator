# REFERENCES

Verify each URL on first use; repositories move. Prefer sources higher in the list.

## Hardware documentation
1. **Pan Docs** (the canonical reference): https://gbdev.io/pandocs/
   Memory map, registers, timer, PPU modes, interrupts, MBCs, power-up state, CGB features, audio.
2. **Opcode table** with flags and cycle info: https://gbdev.io/gb-opcodes/optables/
   Also: https://gbdev.io/pandocs/CPU_Instruction_Set.html
3. **GB Programming Manual / Game Boy CPU manual** for instruction semantics (cross-check against Pan Docs).
4. **Gekkio's "Game Boy: Complete Technical Reference"** — deep detail on timing and CPU internals.
5. **The Cycle-Accurate Game Boy Docs** (AntonioND) — PPU/timing details when you reach accuracy work.

## Test ROMs (all freely redistributable test suites)
| Suite | What it checks | Pass criterion |
|---|---|---|
| Blargg `cpu_instrs` (01–11 + combined) | Every CPU instruction | Serial output ends with `Passed` |
| Blargg `instr_timing` | Instruction cycle counts | Serial `Passed` |
| Blargg `mem_timing`, `mem_timing-2` | Cycle timing of memory accesses | Serial `Passed` |
| Blargg `halt_bug`, `interrupt_time` | HALT bug, interrupt timing | Serial `Passed` / screenshot |
| Blargg `dmg_sound`, `cgb_sound` | APU | Serial `Passed` |
| Mooneye test suite (`acceptance/`) | Timing, DMA, timer, MBCs, PPU | Registers B,C,D,E,H,L = 3,5,8,13,21,34 after `ld b,b` (0x40) |
| `dmg-acid2` | DMG PPU rendering | Screenshot equals reference image |
| `cgb-acid2` | CGB PPU rendering | Screenshot equals reference image |

### Pinned bundle (used by `scripts/fetch_test_roms.sh`)
- Source: https://github.com/c-sp/game-boy-test-roms, release **v7.0** (published 2024-02-25), licence MIT.
  Each suite inside keeps its own licence; see the README files in the bundle.
- Archive `game-boy-test-roms-v7.0.zip`, 3,756,786 bytes,
  SHA-256 `B9A9D7A1075AA35A3D07C07C34974048672D8520DCA9E07A50178F5860C3832C`
  (computed by hand on 2026-11-13, since GitHub reports no digest for this asset; the script verifies it).
- Extracted to `tests/roms/game-boy-test-roms-v7.0/`. Key paths:
  - Blargg `cpu_instrs`: `blargg/cpu_instrs/cpu_instrs.gb` and `blargg/cpu_instrs/individual/*.gb`
  - Mooneye acceptance: `mooneye-test-suite/`
  - `dmg-acid2/`, `cgb-acid2/`

Other sources (not used yet): `retrio/gb-test-roms`, `Gekkio/mooneye-test-suite`,
`mattcurrie/dmg-acid2`, `mattcurrie/cgb-acid2`.

## Debug tooling
- **Gameboy Doctor** (`robert/gameboy-doctor`): known-good execution logs for Blargg cpu_instrs ROMs
  and a script that diffs your log against them. Needs LY (0xFF44) to read constant 0x90 in its "doctor mode".
  Used in phase 1 via `scripts/fetch_doctor_logs.sh` (pinned commit `cc742777af7d71de3061c65733ecfa250237012b`).

## Reference emulators (study behaviour, do not copy code)
- SameBoy (very accurate), Gambatte (accurate), mGBA (also emulates the Game Boy),
  Mooneye GB (Rust, readable).

## Cartridge header quick facts
- 0x0100–0x014F header. Title 0x134–0x143, CGB flag 0x143, cart type 0x147, ROM size 0x148,
  RAM size 0x149, header checksum 0x14D.
- Cart types of the owner's games: GB games 1 and 2 = MBC3+RAM+BATTERY (0x13); GB game 3 = MBC5+RAM+BATTERY (0x1B);
  the GBC games = MBC3+TIMER+RAM+BATTERY (0x10). Confirm from the header, do not hardcode.

---

# Game Boy Advance

Added in phase G0. Everything above this line is about the Game Boy; the GBA sources are below. Reachability of every
URL was checked on 2026-11-22.

## Hardware documentation (read in this order when you reach each phase)
1. **GBATEK** (the canonical reference): https://problemkaputt.de/gbatek.htm . The `gbadev.net/gbatek.html` URL is a
   404, do not use it. Reading order: ARM CPU, memory map, LCD, sound, DMA, timers, interrupts, BIOS functions,
   cartridge (header, backup media, GPIO/RTC).
2. **gbadev.net resources**: https://gbadev.net/resources : CowBite spec, "The Audio Advance"
   (belogic.com/gba, audio hardware docs and basic test ROMs), TONC.

## Reference emulators (study behaviour, never copy code)
mGBA (MPL-2.0), NanoBoyAdvance, no$gba. Last resort after GBATEK and the test ROMs (CLAUDE.md section 7, rule 5).

## Test suites (fetched by `scripts/fetch_gba_test_roms.sh`, per-file SHA-256 in the script)
| Suite | Licence | Pin | Local path |
|---|---|---|---|
| `jsmolka/gba-tests` | MIT | `a7113b67e63f83a9b321696ddd7042ccfad6c881` | `tests/roms/gba/jsmolka/` |
| `DenSinH/FuzzARM` | GPL-3.0, **local use only, never commit or redistribute** | `a675329cd57da48e3e406216ba2d79dd7e09ee20` | `tests/roms/gba/fuzzarm/` |
| `alyosha-tas/gba-tests` | MIT (fork of jsmolka's suite, same licence file) | `66f5f1d60cd7030b600606886c76f5c821ecaf9d` | `tests/roms/gba/alyosha/` |
| mGBA `suite` | MIT | **not built**: no prebuilt ROMs and devkitARM could not be installed (devkitPro's server returned 403 to both install routes, 2026-11-28; owner chose the alyosha ROMs instead) | n/a |
| `nba-emu/hw-test` | BSD-3-Clause (moved to Codeberg) | **not built**: no prebuilt ROMs, needs devkitARM (same reason) | n/a |

Both pins were confirmed with `git ls-remote` on 2026-11-22 (they matched the plan). Hashes are trust-on-first-use,
computed on 2026-11-22. Phase G2 (2026-11-27) added, at the same pins: the section sources of `arm.gba` and
`thumb.gba` (`arm/conditions.asm` ... `arm/block_transfer.asm`, `thumb/logical.asm` ... `thumb/memory.asm`), so a
failing test number can be looked up, and FuzzARM's `README.md` and `asm/run_tests.asm`, `asm/run_test_ARM.asm`,
`asm/run_test_THUMB.asm` (read only, GPL-3.0, never copied into this repository).
Phase G12 (2026-11-28) added `nes/nes.asm` (jsmolka, same pin) and the alyosha-tas set: each group's `.gba` and
`.asm`, `lib/`, `LICENSE`, `README.md` and the group READMEs, hashed on first download. Left out: `unsafe/` (its
README says those ROMs crash real hardware), `Serial/` (link cable is a non-goal), the four ROMs byte-identical to
jsmolka's (`memory.gba`, `ppu/hello`, `shades`, `stripes`), and `ppu/stripes_x_offset` (screen only; it changes the
scroll in the middle of a line, which the line renderer cannot show by design).

### How the alyosha-tas ROMs report (read from `lib/macros.inc` and the group sources, 2026-11-28)
Same frame as jsmolka: `mov r12, 0`, the result in **r12**, `eval` (`m_vsync`, `m_test_eval r12`), `idle: b idle`;
0 = passed. Many timing ROMs put the **measured value** (a timer count, a read-back) in r12 when it differs from the
hardware value written in the `.asm`, so a failure value is often a count, not a test index. Group READMEs, in
short: `Bus/` open-bus updates by DMA; `DMA/` ROM N/S decisions near 128 KiB boundaries and DMA pause timing;
`Interactions/` the IRQ pipeline stalls while a DMA stalls the CPU; `LDM/` the LDM^ user-bank glitch ("hardware
dependent", tested on a GBP); `irq/` IE/IF access around an interrupt, a timer disabled as it overflows; `prefetcher/`
the Game Pak prefetch buffer (full buffer, branches, 128 KiB boundaries); `psr/` mode bit 4, SPSR in modes without
one, IRQ-disable timing; `timer/` prescaler state at power on ("likely won't work with flash carts") and enabling at
0xFFFF; `timing/` BIOS copies, DMA from BIOS, prefetch enable.

### How FuzzARM reports (read from the pinned `README.md` and `asm/run_tests.asm`, 2026-11-27)
Each ROM runs 10,000 generated tests. All passed: it draws "End of testing" and parks in `mainloop: b mainloop`.
First failure: it writes a report to EWRAM at `0x02000000` (word 0 = `'AAAA'` or `'TTTT'` for ARM/Thumb state, then
the opcode text, the inputs r0-r2 and CPSR, the got r3/r4/CPSR and the expected r3/r4/CPSR; layout in the README),
draws it in mode 4, and waits for a key press (`KEYINPUT`) before continuing. So a run with no keys held either
reaches the self-branch (pass) or hangs with the report in EWRAM (first failure). No mode-4 renderer is needed.
It touches only `DISPCNT` and `KEYINPUT` (README).

## How each jsmolka suite reports (read from the `.asm` sources, 2026-11-22)
All jsmolka ROMs share `lib/macros.inc`. A test ROM keeps the **number of the first failed test in one register**
and jumps to `eval`; zero means every test passed. `eval` then calls `m_vsync`, then `m_test_eval reg`, which
**draws text** in mode 4 (needs a PPU and `DISPSTAT` VBlank flag) and, on failure, uses `swi 0x60000` (Div) to split
the number into digits. After drawing it falls into `idle: b idle`. The macro saves and restores r0-r12 around itself
(`stmfd sp!, {r0-r12}` ... `ldmfd sp!, {r0-r12}`), so **the verdict register still holds the test number in the idle
loop**. Quoted from `lib/macros.inc`: `movs r12, reg` / `beq .passed` / `bne .failed`, strings "All tests passed" and
"Failed test NNN".

| Suite | Verdict register | Tests | Hardware touched before the verdict | BIOS needed? |
|---|---|---|---|---|
| `arm/arm.gba` | **r12** (`mov r12, 0` at start, `m_half r12, test` on failure) | 1-5xx in sections conditions 1, branches 50, flags 100, shifts 150, data processing 200, PSR transfer 250, multiply 300, single transfer 350, halfword 400, swap 450, block transfer 500 | `eval` only: VBlank polling on `DISPSTAT`, text drawing (VRAM/palette/DMA-free), `swi 0x60000` on failure | no (only the failure path calls SWI 6) |
| `thumb/thumb.gba` | **r7** (`mov r7, test` on failure; Thumb entered with `bx` from ARM) | logical, shifts, arithmetic, branches, memory | same as arm | no |
| `memory/memory.gba` | **r12** | `mirrors.asm`, `video_strb.asm` (mirroring of EWRAM/IWRAM/palette/VRAM/OAM, byte writes to VRAM) | same | no |
| `bios/bios.gba` | **r12**, tests 1-4 | 1: `ldr [0]` must equal `0xE129F000`; 2: after `swi 0x80000` (sqrt) `[0]` must equal `0xE3A02004`; 3: VBlank IRQ with ISR vector at `0x03007FFC`, the ISR reads `[0]` and expects `0xE25EF004` in IWRAM; 4: `[0]` must equal `0xE55EC002` after the IRQ ("BIOS read returns 0x13C+8 after IRQ") | VBlank IRQ (`DISPSTAT`, `IE`, `IME`, `IF`), IRQ vector through `0x03007FFC`, SWI | **Behaviour of reads from BIOS memory**: the value returned depends on the last BIOS opcode fetched. An HLE BIOS has to model that open-bus value. Decision for G4 |
| `save/none.gba` | **r12** | 1-2: reading SRAM space with no backup returns `0xFF` | same | no |
| `save/sram.gba`, `flash64.gba`, `flash128.gba` | **r12** | uninitialised read `0xFF`, mirrors, half/word loads, flash command sequences (`0xAA`/`0x55` at `0x0E005555`/`0x0E002AAA`, `0xA0` write, etc.) | backup detected from the **fake ID string embedded in the ROM**: `SRAM_V  `, `FLASH_V `, `FLASH1M_V   ` (**no version digits, space padded**) | no |
| `ppu/hello.gba` | none (screen only) | draws "Hello world!" with the text library in mode 4 | VBlank wait, VRAM/palette writes | no |
| `ppu/stripes.gba`, `shades.gba` | none (screen only) | mode 0, BG0, two colours / 16 shades | DISPCNT, BG0CNT, palette, VRAM | no |
| `nes/nes.gba` | **r12** (read in G12 from `nes/nes.asm`) | behaviours NES emulators on the GBA rely on: code run from VRAM, the two-stage pipeline seen by self-modifying code, STMDA order into the DMA registers | DMA0 registers, VRAM | no |

### Decisions taken in G0 from the above
- **G2 gets its verdict from the register, no `TEST-ONLY` mode-4 renderer is needed** (settled in G2: the harness
  stops at the first unconditional branch-to-self, which in `arm.gba` and `thumb.gba` is only the `idle` loop, and
  `m_vsync` runs against a `STAND-IN(phase 6)` cycle-derived `DISPSTAT`/`VCOUNT`). `gba-cli --expect-reg r12=0`
  (r7 for `thumb`) after enough instructions or frames (the idle loop is reached only after `m_vsync`, so G2 either
  needs a minimal `DISPSTAT` VBlank toggle, or stops when PC reaches `idle`: decide in G2; a run that stops *before*
  `eval` has the number of the failed test already in the register, `0` also means "not failed yet", so the harness
  must stop at the idle loop, not at an instruction count).
- **`bios.gba` needs BIOS open-bus emulation** (the last-fetched-BIOS-opcode value): G4 must provide it in HLE mode.
  Done in G4 (documented latch words in our image); test 3 also needs the VBlank IRQ, so it passes only from G6
  (see [log/gba-04.md](log/gba-04.md)).
- **Backup detection must not require version digits** (the task text suggested a "followed by digits" guard; the
  ROMs themselves fake the string as `SRAM_V  `). The false-positive guard is word alignment of the ID string
  (GBATEK "GBA Cart Backup IDs": "the ID string must be located at a word-aligned memory location", checked in G5) plus
  the exact prefix list. Recorded here because it deviates from the phase file.
