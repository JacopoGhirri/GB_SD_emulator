# Phase G9 log: audio (four PSG channels, two Direct Sound FIFOs)

Sources: GBATEK (problemkaputt.de, per-section pages read 2026-11-28): "GBA Sound Controller", "GBA Sound Channel 1 -
Tone & Sweep", "... 2 - Tone", "... 3 - Wave Output", "... 4 - Noise", "GBA Sound Channel A and B - DMA Sound",
"GBA Sound Control Registers", "GBA Comparison of CGB and GBA Sound", "GBA DMA Transfers". The Game Boy APU
(`gb-core/src/apu/`) was the starting point for the PSG channels (copied and adapted, as the phase file says).

## What was built
- `gba-core/src/apu/`: `common.rs` (length counter, envelope; copied), `square.rs`, `wave.rs`, `noise.rs` (adapted),
  `fifo.rs` (new), `mod.rs` (registers, frame sequencer, mixer, resampler, state), `tests.rs`.
- The APU owns the I/O offsets 0x060-0x0A7. The PSG halfwords are split into the Game Boy NRxy bytes the channel code
  expects (GBATEK: two CGB byte registers packed per GBA halfword).
- Timing: the 512 Hz frame sequencer (every 32768 cycles) is a bus event, because it changes SOUNDCNT_X's readable
  channel-on bits. The mixer runs on a fixed grid of *mix ticks* every 64 cycles (262144 Hz, the finest SOUNDBIAS
  rate and GBATEK's internal PSG rate); mix ticks change nothing the CPU sees, so they catch up lazily before every
  sound register access, every FIFO pop and every `drain_audio`. A test checks that catching up every cycle, every
  32 or every 64 cycles gives identical samples.
- Timers: `Timers::run_until` reports every overflow with its cycle to a callback (a long DMA tick can cover several
  overflows, and each pops one sample). The TEST-ONLY per-cycle reference mode feeds the APU the same way.
- DMA: DMA1/2 with special timing are in sound FIFO mode: 4 words per request, word size and count ignored, the
  destination fixed, the FIFO chosen by the destination address (0x040000A0 / 0x040000A4). A request starts only an
  armed FIFO-mode channel aimed at that FIFO; the transfer runs at the next instruction boundary like every DMA.
- RegisterRamReset's sound flag now resets the APU as a whole (writing zeros through the normal path would push
  samples into the FIFOs and reach only the non-playing wave bank).
- API: `Gba::set_sample_rate`, `Gba::set_muted_channels` (bits 0-3 PSG, 4-5 FIFO A/B), `Gba::drain_audio`
  (at most one second kept if never drained).
- `gba-cli run --wav FILE` (48 kHz 16-bit stereo, prints length, peak and RMS).
- `gb-sdl`: the GBA adapter is audio-paced; keys 5/6 mute FIFO A/B (only where the console has them,
  `Console::sound_channel_names`); messages name the channel ("FIFO A muted").

## Verified against GBATEK (the phase file's "from memory" items)
| Item | Finding |
|---|---|
| Channels 1-4 as on the CGB, registers 0x060-0x07E | as remembered; bytes packed two per halfword, gaps at 0x066, 0x06A, 0x06E, 0x076, 0x07A, 0x07E |
| Periods x4 in cycles | confirmed by the formulas: tone 131072/(2048-n) Hz with 8 duty steps = 16 cycles per unit; wave 2097152/(2048-n) digits/s = 8 cycles; noise 524288/r/2^(s+1) Hz = 32 r 2^(s+1) cycles (r = 0 as 0.5) |
| Wave: two 32-digit banks, bank select, 64-digit mode | confirmed; **detail**: the CPU reads/writes the bank *not* selected for playback; bit 7 of SOUND3CNT_L is the DAC on; SOUND3CNT_H bit 15 forces 75 % |
| SOUNDCNT_L/H/X, SOUNDBIAS fields | as remembered; master disable resets 0x060-0x081 to zero, SOUNDCNT_H and SOUNDBIAS stay writable |
| FIFO 32 bytes, byte 0 of a word played first, signed | confirmed |
| Refill when the FIFO holds 4 words (16 bytes) or less, 4 words per DMA, destination fixed, repeat required | confirmed |
| Output: each PSG +-80h, each FIFO at 100 % +-200h, sum + bias clipped to 0..3FFh | confirmed (new to the plan: these give the mixer's scale) |

## Decisions (unverified items marked)
1. **PSG output centred** (+-volume) instead of the hardware's unsigned 0..15, so a channel starting or stopping is no
   DC step. The hardware removes DC in its analogue stage; we have **no high-pass filter** (the phase file's
   default). Measured DC on the WAVs: left mean -0.047 (owner GBA ROM 1) and -0.035 (owner GBA ROM 2) of full scale, small.
2. **No PWM-resolution emulation**: SOUNDBIAS bits 14-15 are stored, the output keeps full resolution.
3. The output is measured from the *current* bias (`(clip(sum + bias) - bias) / 512`), so SWI SoundBias's instant
   jump (the BIOS ramps it) is not a click. Full scale 1.0 = a FIFO at 100 % (+-200h).
4. Unverified, GBATEK silent: FIFO underrun repeats the last sample; a write to a full FIFO is dropped; a FIFO reset
   also clears the sample being played; halfword/byte FIFO writes push 2/1 samples; FIFOs pop (and request DMA)
   whatever their left/right enables, but not while the master enable is off; master off keeps wave RAM and FIFO
   contents; PSG writes are ignored while the master enable is off (as on the Game Boy); the frame sequencer restarts
   at step 0 on master enable and its phase is 32768 cycles from power-on; the Game Boy length/sweep quirks are kept;
   noise shift 14-15 stops the LFSR; PSG volume code 3 ("prohibited") = 100 %; the 64-digit wave mode plays the
   selected bank first; RegisterRamReset keeps SOUNDBIAS; the first wave digit after a trigger is digit 1 (DMG
   behaviour).
5. The FIFO DMA runs at the next instruction boundary after the pop that asked for it (as all DMA here); the test
   below shows no sample is lost at the rates games use.

## Test evidence
New tests: 35 APU unit tests (`apu/tests.rs` 15, `square.rs` 7, `wave.rs` 5, `fifo.rs` 5, `noise.rs` 3), 2 DMA FIFO
mode tests, 1 timer callback test, `tests/audio_fifo.rs` (4 hand-assembled ROMs), `tests/audio_determinism.rs` (2),
`gba-cli/tests/wav.rs` (2), 1 `gb-sdl` unit test, 1 updated `gb-sdl` test (the GBA adapter is now audio-paced).

- `audio_fifo`: DMA1 feeds a 12288-byte ramp into FIFO A at timer 0 / 1024 cycles; at an 8192 Hz output rate every
  output sample is exactly 2048 cycles, so consecutive samples must differ by exactly 2 ramp steps: they do for all
  of 30 frames (8200 pops, i.e. 512 DMA refills, no underrun or missed pop). FIFO on timer 1 (2048 cycles) with timer 0
  running 4x faster: steps of exactly 1. FIFO reset: CPU-written samples play (control), and play nothing after a
  reset. PSG square 0x783 through the whole machine: 1048.6 Hz within 1 %.
- `audio_determinism`: `fifo ramp: 192396 samples identical`, `psg square: 192396 samples identical`,
  `owner_gba_1: 963900 samples identical` (600 frames), and draining every 50 frames gives the same bits as every
  frame.
- `wav`: tone ROM, 120 frames: length within 2 samples of (119 x 280896 + 160 x 1232) cycles at 48 kHz (the first
  frame ends at the first VBlank), peak = 120/512 of full scale, RMS within 10 %, pitch within 1 %; owner GBA ROM 1 not silent.
- My test mistakes on the way (not emulator bugs): the ramp check first treated the signed wrap as one jump (it
  straddles two output samples); the length check forgot the short first frame.
- Existing suites: the local owner GBA ROMs 1/2 replays still match all 8 approved hashes each, so the FIFO DMA and the APU
  did not change what the games do on screen.

`scripts/run_all_tests.sh` (WSL), first run after the code commits: all suites pass except one `gb-sdl` unit test
that asserted the old "GBA is timer-paced" behaviour; updated to the new contract. Re-run on the committed tree:
`TOTAL 684 passed, 0 failed, 0 ignored, 2 skipped` (the two deliberate missing-ROM tests), 8 min 49 s; every Game Boy
row identical to G8; `gba_local` owner GBA ROM 1 38.0 s, owner GBA ROM 2 36.1 s. Table in [../ACCURACY.md](../ACCURACY.md).
`grep -rn "STAND-IN(phase 9)" crates/` prints nothing. fmt and clippy `-D warnings` clean.

## WAV dumps for the owner (step 7)
`gba-cli run roms/owner_gba_<n>.gba --frames 2400 --wav <scratchpad>/<game>.wav` (release build, no input: the
games' own intros and title screens):

```
wav written to .../owner_gba_1.wav: 40.18 s, peak 0.938, rms 0.1396     (10.76 s to run)
wav written to .../owner_gba_2.wav: 40.18 s, peak 0.702, rms 0.0942        (7.64 s to run)
```
Analysis (Python, stdlib): no clipped sample in either. Owner GBA ROM 1 has 24 sample-to-sample jumps over half of full
scale, 22 of them between 22.3 and 23.1 s (the intro's battle scene): each value is held for 3-4 output samples,
i.e. 8-bit samples at about 13.4 kHz, a noisy percussion sound rather than a dropout. Whether it sounds right is the
owner's judgement.

## Desktop session driven by the agent (Xvfb :99, `SDL_AUDIODRIVER=dummy`, release `gb-sdl`, xdotool keys)
```
loaded OWNER GBA 1
FIFO A muted / FIFO A on / FIFO B muted / channel 1 muted / channel 1 on / FIFO B on
audio: 4705 frames paced, queue fill min/avg/max 1427/2144/2400 stereo frames (target 2400), 0 underruns, 0 overflows

loaded OWNER GB 1            (Game Boy: key 5 is not a mute key there, no message)
channel 1 muted / channel 1 on
audio: 1190 frames paced, queue fill min/avg/max 1889/2145/2400 stereo frames (target 2400), 0 underruns, 0 overflows
```
The GBA game is audio-paced (the `audio:` line exists only on the audio path). The dummy driver runs about 5 % fast
(known, CLAUDE.md 12).

## Speed
Owner GBA ROM 1 headless (release, WSL): 2400 frames with `--wav` in 10.76 s = 223 frames/s, 3.7x real time (G8 without
sound: 276 frames/s). Above the G12 gate (3x); G12 will measure without the WAV writer.

## Real desktop run (agent, 2026-11-28, at the owner's request)
Release `gb-sdl` on owner GBA ROM 1 through WSLg's PulseAudio server (`SDL_AUDIODRIVER=pulseaudio`, real output to the
Windows speakers, not the dummy driver), 90 s, ended with SIGTERM:
```
loaded OWNER GBA 1
audio: 5312 frames paced, queue fill min/avg/max 563/2139/2400 stereo frames (target 2400), 2 underruns, 0 overflows
```
59.7 frames/s of wall time; 2 underruns in 90 s (the Game Boy's 16 per 9.6 min were inaudible). Exit status 0.

## Owner gate (2026-11-28)
- **Owner-reported:** "The audio seem fine".
- **Deck test waived by the owner:** "If it is fine on desktop on the first run no need to test it on deck." The
  desktop run above was fine on the first run.
