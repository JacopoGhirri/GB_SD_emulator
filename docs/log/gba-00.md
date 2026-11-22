# Phase G0 evidence log

All commands run in WSL on 2026-11-22 (CARGO_TARGET_DIR=~/gb-target). Real output, trimmed.

## Pins confirmed (git ls-remote HEAD)
```
a7113b67e63f83a9b321696ddd7042ccfad6c881  jsmolka/gba-tests
a675329cd57da48e3e406216ba2d79dd7e09ee20  DenSinH/FuzzARM
```

## Game Boy baseline BEFORE any G0 change (scripts/run_all_tests.sh)
```
suite                               passed  failed ignored  SKIPPED
unit: gb_cli                             9       0       0        0
acid2                                    7       0       0        0
sdl_png_writer                           7       0       0        0
wav                                      1       0       0        0
unit: gb_core                          164       0       0        0
audio_determinism                        1       0       0        0
blargg_timing                            3       0       0        0
cgb_sound                                1       0       0        0
cpu_instrs                              12       0       0        0
determinism                              2       0       0        0
dmg_sound                                1       0       0        0
doctor_trace                            11       0       0        0
harness_smoke                            2       0       0        1
mooneye                                  9       0       0        0
gb_local                            2       0       0        0
robustness                               7       0       0        0
save_roundtrip                           5       0       0        0
save_state                              18       0       0        0
unit: gb_sdl                            75       0       0        0
doc-tests gb_core                        0       0       0        0
TOTAL                                  337       0       0        1
```

## After G0 (same script)
```
suite                               passed  failed ignored  SKIPPED
unit: gb_cli                             9       0       0        0
acid2                                    7       0       0        0
sdl_png_writer                           7       0       0        0
wav                                      1       0       0        0
unit: gb_core                          164       0       0        0
audio_determinism                        1       0       0        0
blargg_timing                            3       0       0        0
cgb_sound                                1       0       0        0
cpu_instrs                              12       0       0        0
determinism                              2       0       0        0
dmg_sound                                1       0       0        0
doctor_trace                            11       0       0        0
harness_smoke                            2       0       0        1
mooneye                                  9       0       0        0
gb_local                            2       0       0        0
robustness                               7       0       0        0
save_roundtrip                           5       0       0        0
save_state                              18       0       0        0
unit: gb_sdl                            75       0       0        0
unit: gba_cli                            8       0       0        0
unit: gba_core                          15       0       0        0
gba_harness                              6       0       0        1
doc-tests gb_core                        0       0       0        0
doc-tests gba_core                       0       0       0        0
TOTAL                                  366       0       0        2
```
Game Boy rows are identical (337 passed, 0 failed); the 29 extra passes are gba-cli (8), gba-core unit (15) and gba_harness (6). The extra SKIPPED is the deliberate gba_missing_rom_smoke_skips.

## fetch_gba_test_roms.sh
```
$ bash scripts/fetch_gba_test_roms.sh      # first run: 37 files "verified"
GBA test ROMs present and verified: .../tests/roms/gba
$ bash scripts/fetch_gba_test_roms.sh      # second run: no downloads, exit 0
GBA test ROMs present and verified: .../tests/roms/gba
$ GBA_FETCH_BASE_FUZZARM=http://127.0.0.1:9 bash scripts/fetch_gba_test_roms.sh   # unreachable
curl: (7) Failed to connect to 127.0.0.1:9 ...
could not download the GBA test ROMs (offline?). The GBA ROM tests will be skipped.   (exit 0)
$ (copy of the script with a wrong hash for FuzzARM.gba)                           # mismatch
error: SHA-256 mismatch for FuzzARM.gba
  expected 0000000001dc231a...
  got      266e3d4f1dc231aa...                                                       (exit 1, download deleted)
```

## gba-cli
```
$ gba-cli run tests/roms/gba/jsmolka/arm/arm.gba
ROM:          tests/roms/gba/jsmolka/arm/arm.gba
Title:        GBA Tests
Game code:    1337
Maker code:   JS
Version:      0
ROM size:     8824 bytes
Header check: OK (stored 0x69)
Backup:       none
warning: no backup ID string found in the ROM: saving is disabled
exit=0
$ gba-cli run tests/roms/gba/jsmolka/arm/arm.gba --frames 3
--frames is not implemented until phase G2
exit=2
```

Also: cargo fmt --check, cargo clippy --workspace --all-targets -D warnings clean; scripts/check_docs.sh: all relative markdown links resolve (35 files).
Not verifiable here: the first remote CI run (owner observes).
