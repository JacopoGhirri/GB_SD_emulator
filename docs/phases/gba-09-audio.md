# Phase G9 — Audio: four PSG channels and two DirectSound FIFO channels

## Goal
Sound that is right for real games: the Game Boy-style channels 1-4, the two 8-bit PCM FIFO channels fed by DMA and
timers, mixing, and audio-driven pacing in the frontend. The Game Boy APU already exists in `gb-core`; reuse its
*ideas and tests* by copying and adapting the owner's own code (it is the same project), not by sharing a crate.

## Prerequisites
Phase G8 gate met (a real game to listen to). Read GBATEK: "GBA Sound Controller" (sound channels 1-4, SOUNDCNT_L/
H/X, SOUNDBIAS, FIFO A/B and "Direct Sound"), the "Audio Advance" docs at belogic.com/gba (listed in
REFERENCES.md), and `crates/gb-core/src/apu/` plus `docs/archive/gb_markdowns/PROGRESS_gb.md` "Phase 6".

## Orientation (from memory; **verify**)
- Channels 1 (square + sweep), 2 (square), 3 (wave; two 16-byte banks, selectable, with a 64-sample mode), 4
  (noise) behave like the Game Boy's, registers at 0x04000060-0x0400007E; length counters, envelopes and the 512 Hz
  frame sequencer apply. SOUNDCNT_L: master volume and left/right enables per channel; SOUNDCNT_H: PSG volume
  (25/50/100 %), FIFO A/B volume (50/100 %), enables per side, timer select (0 or 1), FIFO reset; SOUNDCNT_X:
  master enable (and channel status bits). SOUNDBIAS: bias level and amplitude resolution (9-bit at 32,768 Hz down
  to 6-bit at 262,144 Hz).
- FIFO A (0x040000A0) and B (0x040000A4): 32-byte queues of signed 8-bit samples, written in words by CPU or DMA.
  The selected timer's overflow pops one sample per channel; when the queue falls to its refill level a **special
  DMA (channel 1 for A, 2 for B)** transfers four words. The DMA's destination is fixed on the FIFO register.
- Timing base: PSG frequency timers derive from the 16.777 MHz clock; remember the Game Boy figures are in 4.19 MHz
  units, so periods scale by 4 (verify in the docs).

## Tasks
1. **PSG channels** (`apu/psg/*.rs`): copy-adapt from `gb-core/src/apu/` (`common.rs`, `square.rs`, `wave.rs`,
   `noise.rs`) with the GBA differences from the docs (wave RAM banks and dimension, no DMG-specific wave-RAM
   access quirks unless the docs say so, register layout and masks). Keep the Game Boy's unit tests as a starting
   point; each ported test must still make sense for the GBA register map.
2. **FIFOs and special DMA**: FIFO queues, timer-overflow pops (hook from the G3 timers), refill requests to DMA1/
   DMA2 special mode (G4), FIFO reset, underrun behaviour (repeat the last sample, per docs).
3. **Mixer**: PSG sum with its volume, plus the FIFOs with theirs, left/right masks, bias, clipping to the
   documented range, converted to float. Resample to the output device rate by averaging over the cycles of each
   output sample (the Game Boy box filter). Decisions to make and record: no high-pass filter (check by listening
   whether DC offset is audible; add one only if it is), no emulation of PWM quantisation by default (document).
4. **API**: `set_sample_rate`, `drain_audio`; the internal buffer is capped at one second if never drained (as in
   the Game Boy core). Determinism test: same ROM and inputs give identical samples (copy `audio_determinism.rs`).
5. **Frontend**: `produces_audio() == true` for the GBA adapter; the SDL queue pacing (50 ms target) and the
   printed `audio:` statistics line work as for the Game Boy. Mute keys 1-4 mute PSG channels; add `5` / `6` for the
   FIFO channels if cheap (rebindable; update the template test); volume keys unchanged.
6. **Tests**: unit tests per PSG channel (length, envelope, sweep, wave bank switching, noise LFSR width);
   FIFO tests with hand-assembled ROMs (DMA-fed ramp, timer-rate pop timing, refill threshold, reset);
   mixer tests (silence is zero, bias handling, clipping); WAV dump via `gba-cli --wav` at 48 kHz and checks on
   peak/RMS and pitch of a known channel configuration, as `crates/gb-cli/tests/wav.rs` does.
7. **Owner listening**: dump 40 s of each named game to WAV into the scratchpad (and tell the owner the path, then
   delete it when asked), and a desktop session; then the Deck. Record the printed `audio:` line from each.
8. **State**: PSG, FIFOs, mixer phase, resampler accumulator: serialised, in the round-trip test.
9. Docs line (README features: sound), `docs/log/gba-09.md`, checklist, `PROGRESS.md`.

## Known pitfalls
- The FIFO refill must be driven by the *timer selected in SOUNDCNT_H*, and games reconfigure that timer at runtime.
- Sample timing: the DMA transfer of four words happens right after the pop that dropped the queue below the
  threshold; late refills cause audible crackle that no unit test of the mixer will catch: test the sequence.
- Do not let audio stall emulation when no device exists: `--no-audio` falls back to the timer pacer (existing).
- Underruns on the Deck: the Game Boy numbers (16 per 9.6 minutes) were inaudible; report yours, do not chase them.
- Headless runs with SDL's dummy audio driver run ~5 % fast: a constant offset, not drift.

## Gate (definition of done)
- [x] PSG/FIFO/mixer unit tests and hand-assembled FIFO ROM tests pass; audio determinism test passes.
      (2026-11-28, evidence: `docs/log/gba-09.md`, "Test evidence".)
- [x] WAV checks pass; **owner listens** on desktop and on the Deck (**owner-reported**): music pitch and tempo
      right, no harshness, no persistent crackle; the `audio:` lines are in the log.
      (2026-11-28: owner-reported "the audio seem fine"; real desktop `audio:` line logged; Deck test waived by the
      owner after a clean first desktop run. Evidence: `docs/log/gba-09.md`, "Owner gate".)
- [x] Earlier gates, Game Boy totals unchanged; `STAND-IN(phase 9)` grep empty; fmt, clippy, scoreboard green.
      (2026-11-28, scoreboard in `docs/ACCURACY.md`.)
- [x] Docs, log, checklist, `PROGRESS.md`, tag `gba-phase-9-done`. (2026-11-28.)

## Out of scope
Analogue-accurate filtering, PWM resolution emulation, sound-driver SWIs beyond what games call.
