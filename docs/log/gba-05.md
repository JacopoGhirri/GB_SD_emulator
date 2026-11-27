# Phase G5 evidence log: backup memory (SRAM, Flash, EEPROM) and save files

Commands run in WSL on 2026-11-27 (`CARGO_TARGET_DIR=~/gb-target`, rustc 1.100.0). Real output, trimmed.
Plan: `C:\Users\jacop\.claude\plans\read-claude-md-progress-md-and-shimmering-patterson-of-6809f05e-5119-4956-b079-7be564a10784.md`
(outside the repository), approved by the owner before coding.

## Sources checked
- GBATEK pages "GBA Cart Backup IDs", "... SRAM/FRAM", "... EEPROM", "... Flash ROM" (problemkaputt.de, read
  2026-11-27). Confirmed: IDs must be word aligned (the G0 detection guard is now verified, REFERENCES.md updated);
  Flash commands and addresses, bank register at E000000h, chip ID table; EEPROM request formats (9/17-bit read,
  73/81-bit write, 4 ignored + 64 data bits in the answer, MSB first), the window rule for ROMs over 16 MiB, "keep
  reading until bit 0 becomes 1", and "there seems to be no autodetection mechanism" for the size.
- GBATEK does **not** state the SRAM width rules or the 64 KiB mirroring; the jsmolka `save/sram.asm` and
  `save/flash.asm` sources do (tests 2-9), and they decide.

## What was built
- `cartridge/backup.rs`: `BackupChip` trait (`read`, `peek`, `write`, `save_data`, `load_save`, `take_dirty`,
  `save_state`, `load_state`), `SaveError` (`NoBackup`, `WrongSize`), the five file sizes.
- `cartridge/sram.rs`: 32 KiB, 0xFF when fresh, mirrored in the 64 KiB window.
- `cartridge/flash.rs`: explicit decoder enum `Ready, Cmd1, Cmd2, EraseReady, EraseCmd1, EraseCmd2, Program,
  BankSelect` plus `id_mode` and `bank`. Any write that does not continue a sequence returns to `Ready`.
- `cartridge/eeprom.rs`: bit-serial protocol in a u128 shift register; answers 4 zero bits + 64 data bits, else 1.
  Malformed requests (first bit 0, stop bit 1) are dropped.
- `cartridge/mod.rs`: `BackupMemory { None, Sram, Flash, Eeprom }` built from the detected type; its state starts
  with a chip tag so a state from another chip is refused.
- `bus.rs`: `backup_port` routes the 0x0E/0x0F window and the EEPROM window *before* the bus aligns the address.
  Reads on the 8-bit bus return the exact byte replicated to the access width; 16/32-bit writes store one byte,
  `value.rotate_right(8 * lane)`. EEPROM: bit 0 of each halfword; a 32-bit access is two bits. DMA3 enable with the
  destination in the EEPROM window passes the unit count to the EEPROM. Backup state appended to the bus state.
  Timing unchanged (`access_cost` already charges SRAM waits and WS2 for the EEPROM).
- `lib.rs`: `save_data() -> Option<Vec<u8>>`, `load_save_data(&[u8]) -> Result<(), SaveError>`, `take_save_dirty()`;
  `peek8` for tests. The three `STAND-IN(phase 5)` spots are gone.
- `gba-cli --save FILE`: loads before the run (missing file = new save; wrong size = exit 1, file untouched), writes
  after with `write_atomic` (copied from `gb-sdl/src/save.rs`, CLAUDE.md section 2).
- Test helper `tests/common/asm.rs::Asm`: a tiny assembler with a literal pool and a data blob, for the EEPROM ROMs.

## Decisions (no owner input needed; defaults per CLAUDE.md section 7, rule 8)
1. **Instant completion** of Flash erase/program and EEPROM writes. GBATEK documents only timeouts ("average
   timings are unknown") and software polls until done, which instant completion satisfies; jsmolka's flash tests
   poll the same way and pass. Unverified against a game that might wait for a busy state first: revisit in G8 if a
   game hangs saving.
2. **Flash IDs:** Panasonic 1B32h for 64 KiB, Sanyo 1362h for 128 KiB (both in GBATEK's table, both single-byte
   program). Atmel (128-byte page writes) and Macronix are not emulated. A lone `F0h` at 5555h (GBATEK's Macronix
   "terminate command") also leaves ID mode: harmless, unverified on the parts we report.
3. **Sector erase** takes the 4 KiB sector containing the address the `30h` is written to, in the selected bank.
   **Chip erase** clears both banks of a 128 KiB chip.
4. **EEPROM size:** the first DMA3 transfer *to* the chip with 9/73 units means 512 B, 17/81 means 8 KiB; later
   transfers of the other size warn once; other lengths warn. A 512- or 8192-byte save file also decides it. A bit
   arriving with the size still unknown (CPU-driven protocol) assumes 8 KiB with a warning (unverified).
   `save_data()` is `None` until the size is known: nothing to save yet.
5. **EEPROM file layout:** block k = bytes 8k..8k+8, first wire bit = bit 7 of the first byte (the layout other
   emulators' `.sav` files use; unverified against a hardware dump). The 8 KiB chip ignores the upper 4 of 14
   address bits (GBATEK).
6. **Two ID strings in one ROM:** the first word-aligned match in ROM order wins (GBATEK is silent).
7. **Dirty flag** only when stored bytes change; loading a save clears it; loading a *state* sets it (the battery
   contents changed under the frontend). G11 may revisit.
8. **Deviation from the plan's commit list:** chips and bus wiring landed in one commit (the chips are only
   reachable through the bus, and its tests need both).

## Tests
- Unit (`gba-core`, 128 -> 159): Flash every transition, wrong-sequence resets from each state, ID mode, programming
  only clears bits, chip erase (both banks), sector erase boundaries and bank, bank switching 128 K only and only at
  0000h, save sizes, state round trip mid-command and corrupt states; EEPROM write/read both sizes, MSB order, upper
  address bits ignored, size from DMA length (first wins, mismatch warns once), default 8 KiB, malformed streams and
  200 garbage streams without panic, load_save sizes, state round trips mid-answer and mid-request; SRAM mirrors,
  dirty, sizes, state; bus width rules, no backup reads 0xFF, EEPROM window by ROM size, DMA3 size hook, bus state
  includes the backup and refuses another chip's state; detection: two strings, string across a 4 KiB boundary.
- `tests/jsmolka_save.rs`: the four jsmolka save ROMs, verdict r12 = 0 at the idle loop.
- `tests/saves.rs` (hand-assembled ROMs): EEPROM 512 B and 8 KiB write -> ready poll -> read back through DMA3 into
  EWRAM; round trips for SRAM, Flash 64 K, Flash 128 K (both banks) and both EEPROM sizes; wrong sizes refused with
  the data unchanged; `take_save_dirty` once; no backup -> `None` / `NoBackup`. The first EEPROM run failed (the
  harness stopped at `b .` before the last DMA ran; fixed with a `nop`), which also shows the test is not vacuous.
- `gba-cli`: `--save` no longer reported as unsupported; `write_atomic` leaves no `.tmp`.

```
$ cargo test -p gba-core --test jsmolka_save -- --nocapture   (lines from target/run_all_tests.log)
jsmolka/save/flash128.gba: idle loop at 08000C4C after 1760347 instructions, 20750174 cycles, r12 = 0
jsmolka/save/flash64.gba: idle loop at 08000AC8 after 1760343 instructions, 20750170 cycles, r12 = 0
jsmolka/save/none.gba: idle loop at 080002A8 after 22509 instructions, 244784 cycles, r12 = 0
jsmolka/save/sram.gba: idle loop at 08000470 after 22529 instructions, 244752 cycles, r12 = 0
```

```
$ gba-cli run tests/roms/gba/jsmolka/save/flash128.gba --frames 120 --expect-reg r12=0 --save /tmp/f128.sav
Backup:       Flash (128 KiB)
Save:         /tmp/f128.sav (new)
PASS: r12 = 0x0 at the idle loop
Save:         wrote 131072 bytes to /tmp/f128.sav
$ (same command again)
Save:         loaded 131072 bytes from /tmp/f128.sav
FAIL: r12 = 0x9 (9) at the idle loop, wanted 0x0
```
The second run is expected to fail: the ROM assumes a fresh chip, and the loaded save still holds test 12's byte at
offset 0x100 of bank 0, so test 9's program command can only clear bits of it. It shows the file was loaded.
```
$ gba-cli run .../flash128.gba --frames 1 --save /tmp/bad.sav     (a 100-byte file)
/tmp/bad.sav: save file is 100 bytes, expected 131072 bytes
exit=1          (file left at 100 bytes)
$ gba-cli run .../sram.gba --frames 120 --expect-reg r12=0 --save /tmp/s.sav
PASS: r12 = 0x0 at the idle loop
Save:         wrote 32768 bytes to /tmp/s.sav
$ gba-cli run .../none.gba --frames 120 --expect-reg r12=0 --save /tmp/n.sav
PASS: r12 = 0x0 at the idle loop
Save:         nothing to save (no backup chip, or EEPROM never accessed)
```
(Shell note: `wsl bash -lc '...'` swallows an unescaped `$?`; write `\$?` to see real exit codes.)

## Gate run
```
$ cargo fmt --all -- --check                                   -> clean
$ cargo clippy --workspace --all-targets -- -D warnings        -> Finished, no warnings
$ grep -rn "STAND-IN(phase 5)" crates/                         -> no output
$ time scripts/run_all_tests.sh
unit: gba_cli                           10       0       0        0
unit: gba_core                         159       0       0        0
...
jsmolka_save                             4       0       0        0
saves                                    6       0       0        0
TOTAL                                  563       0       0        2
real    8m30.298s
```
Game Boy rows identical to the G4 table (521 -> 563 = gba_cli +1, gba_core +31, jsmolka_save +4, saves +6). The two
skips are the deliberate missing-ROM tests. Full table in [ACCURACY.md](../ACCURACY.md).

## Left for later phases
- Frontend save handling (`.sav` beside the game, `.sav.bad` for wrong sizes, 30 s / focus / signal flushes): G8.
- Whole-machine save states and awkward-moment tests: G11 (the backup is already in the bus state).
- If an owner game hangs while saving: revisit decision 1 (busy timing) or the Flash part ID (decision 2).
