//! APU tests: register map, master enable, FIFO timing, mixer levels, resampler and state.

use super::*;

const ALL: u16 = 0xFFFF;
const SOUND1CNT_H: u32 = io::SOUND1CNT_H.addr;
const SOUND1CNT_X: u32 = io::SOUND1CNT_X.addr;
const SOUND2CNT_L: u32 = io::SOUND2CNT_L.addr;
const SOUND2CNT_H: u32 = io::SOUND2CNT_H.addr;

fn enabled() -> Apu {
    let mut apu = Apu::new();
    apu.write_reg(SOUNDCNT_X, X_MASTER_ENABLE, ALL);
    apu.write_reg(SOUNDBIAS, 0x200, ALL);
    apu
}

/// Channel 2 at volume 15, 50 % duty, frequency `freq`, both sides, master volume 7, PSG 100 %.
fn square_on_channel_2(apu: &mut Apu, freq: u16) {
    apu.write_reg(SOUNDCNT_L, 0x2277, ALL);
    apu.write_reg(SOUNDCNT_H, 0x0002, ALL);
    apu.write_reg(SOUND2CNT_L, 0xF080, ALL);
    apu.write_reg(SOUND2CNT_H, 0x8000 | freq, ALL);
}

fn samples(apu: &mut Apu, cycles: u64) -> Vec<f32> {
    let start = apu.next_mix - MIX_TICK_CYCLES;
    apu.run_until(start + cycles);
    let mut out = Vec::new();
    apu.drain_audio(&mut out);
    out
}

#[test]
fn ownership_covers_0x060_to_0x0a7() {
    assert!(owns(0x060) && owns(0x0A6) && owns(0x088) && owns(0x090));
    assert!(!owns(0x05E) && !owns(0x0A8) && !owns(0x0B0));
}

#[test]
fn silence_is_zero_whatever_the_bias() {
    for bias in [0x000, 0x200, 0x3FE] {
        let mut apu = enabled();
        apu.write_reg(SOUNDBIAS, bias, ALL);
        let out = samples(&mut apu, CPU_HZ / 100);
        assert!(!out.is_empty());
        assert!(out.iter().all(|&s| s == 0.0), "bias {bias:#x}");
    }
}

#[test]
fn one_second_gives_48000_frames_and_the_buffer_is_capped() {
    let mut apu = enabled();
    let out = samples(&mut apu, CPU_HZ);
    assert_eq!(out.len() / 2, 48_000);
    apu.run_until(apu.next_mix + 3 * CPU_HZ);
    assert_eq!(
        apu.out.len(),
        2 * 48_000,
        "never drained: capped at one second"
    );
}

#[test]
fn square_pitch_matches_the_gbatek_formula() {
    // 131072 / (2048 - 0x700) = 512 Hz.
    let mut apu = enabled();
    square_on_channel_2(&mut apu, 0x700);
    let out = samples(&mut apu, CPU_HZ);
    let left: Vec<f32> = out.chunks(2).map(|f| f[0]).collect();
    let rising = left
        .windows(2)
        .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
        .count();
    assert!((511..=513).contains(&rising), "{rising} rising edges");
}

#[test]
fn psg_full_volume_level_and_ratios() {
    // One channel at volume 15, master 7, PSG 100 %: 15 * 4 * 8 / 4 = 120 (about GBATEK's
    // +-80h per channel).
    let mut apu = enabled();
    square_on_channel_2(&mut apu, 0x700);
    let peak = |apu: &mut Apu| {
        // Skip the first frames: they average the levels before and after the change.
        samples(apu, CPU_HZ / 50)
            .iter()
            .skip(4)
            .fold(0.0f32, |m, s| m.max(s.abs()))
    };
    let full = peak(&mut apu);
    assert!((full - 120.0 / 512.0).abs() < 1e-6, "{full}");
    apu.write_reg(SOUNDCNT_H, 0x0001, ALL); // 50 %
    assert!((peak(&mut apu) - 60.0 / 512.0).abs() < 1e-6);
    apu.write_reg(SOUNDCNT_H, 0x0000, ALL); // 25 %
    assert!((peak(&mut apu) - 30.0 / 512.0).abs() < 1e-6);
    apu.write_reg(SOUNDCNT_H, 0x0002, ALL);
    apu.write_reg(SOUNDCNT_L, 0x2200, ALL); // master volume 0 = 1/8
    assert!((peak(&mut apu) - 15.0 / 512.0).abs() < 1e-6);
}

#[test]
fn left_and_right_enables_are_separate() {
    let mut apu = enabled();
    square_on_channel_2(&mut apu, 0x700);
    apu.write_reg(SOUNDCNT_L, 0x2077, ALL); // channel 2 left only
    let out = samples(&mut apu, CPU_HZ / 50);
    assert!(out.chunks(2).any(|f| f[0] != 0.0));
    assert!(out.chunks(2).all(|f| f[1] == 0.0));
}

#[test]
fn fifo_levels_volumes_and_clipping() {
    let mut apu = enabled();
    // FIFO A at 100 % on both sides, timer 0.
    apu.write_reg(SOUNDCNT_H, H_A_FULL_VOLUME | H_A_LEFT | H_A_RIGHT, ALL);
    apu.write_reg(FIFO_A, 0x8040, ALL); // samples 0x40 then 0x80 (-128)
    apu.timer_overflow(0);
    assert_eq!(apu.mix(), (0x100, 0x100), "64 * 4");
    apu.timer_overflow(0);
    assert_eq!(apu.mix(), (-0x200, -0x200), "-128 * 4 spans the full range");
    // FIFO B too at -128: the sum (-0x400) is clipped at DAC 0, i.e. -bias.
    apu.write_reg(
        SOUNDCNT_H,
        H_A_FULL_VOLUME | H_A_LEFT | H_B_FULL_VOLUME | H_B_LEFT,
        ALL,
    );
    apu.write_reg(FIFO_B, 0x0080, 0x00FF);
    apu.timer_overflow(0);
    assert_eq!(apu.mix().0, -0x200);
    // 50 %.
    apu.write_reg(SOUNDCNT_H, H_A_LEFT, ALL);
    assert_eq!(apu.mix().0, -0x100);
}

#[test]
fn fifo_follows_its_selected_timer() {
    let mut apu = enabled();
    apu.write_reg(SOUNDCNT_H, H_A_LEFT | H_B_LEFT | H_B_TIMER, ALL);
    apu.write_reg(FIFO_A, 0x0201, ALL);
    apu.write_reg(FIFO_B, 0x0403, ALL);
    apu.timer_overflow(1);
    assert_eq!((apu.fifo_a.current, apu.fifo_b.current), (0, 3));
    apu.timer_overflow(0);
    assert_eq!((apu.fifo_a.current, apu.fifo_b.current), (1, 3));
    assert_eq!(
        apu.timer_overflow(2),
        0,
        "timers 2 and 3 cannot drive a FIFO"
    );
}

#[test]
fn refill_requests_and_reset_bits() {
    let mut apu = enabled();
    apu.write_reg(SOUNDCNT_H, H_A_LEFT, ALL);
    for _ in 0..9 {
        apu.write_reg(FIFO_A, 0x1111, ALL); // 18 samples
    }
    // FIFO B (empty, also on timer 0) asks too; only A's bit matters here.
    assert_eq!(apu.timer_overflow(0) & REFILL_A, 0);
    assert_eq!(apu.timer_overflow(0) & REFILL_A, REFILL_A, "16 left");
    apu.write_reg(SOUNDCNT_H, H_A_LEFT | H_A_RESET, ALL);
    assert_eq!(apu.fifo_a.len(), 0);
    assert_eq!(
        apu.read_reg(SOUNDCNT_H) & H_A_RESET,
        0,
        "the reset bit is an action, not stored"
    );
}

#[test]
fn master_disable_clears_psg_registers_and_blocks_writes() {
    let mut apu = enabled();
    square_on_channel_2(&mut apu, 0x700);
    apu.write_reg(WAVE_RAM, 0xABCD, ALL);
    apu.write_reg(FIFO_A, 0x0505, ALL);
    assert_eq!(apu.read_reg(SOUNDCNT_X), 0x0082, "master + channel 2 on");
    apu.write_reg(SOUNDCNT_X, 0, ALL);
    assert_eq!(apu.read_reg(SOUNDCNT_X), 0);
    assert_eq!(apu.read_reg(SOUNDCNT_L), 0);
    assert_eq!(apu.read_reg(SOUND2CNT_L), 0);
    apu.write_reg(SOUND1CNT_H, 0xF000, ALL);
    assert_eq!(apu.read_reg(SOUND1CNT_H), 0, "read-only while off");
    apu.write_reg(SOUNDBIAS, 0x0100, ALL);
    assert_eq!(apu.read_reg(SOUNDBIAS), 0x0100, "SOUNDBIAS stays writable");
    assert_eq!(
        apu.read_reg(SOUNDCNT_H),
        0x0002,
        "SOUNDCNT_H stays writable"
    );
    assert_eq!(apu.read_reg(WAVE_RAM), 0xABCD, "wave RAM is kept");
    assert_eq!(apu.timer_overflow(0), 0, "no FIFO clock while off");
}

#[test]
fn length_expiry_clears_the_status_bit_at_a_frame_sequencer_step() {
    let mut apu = enabled();
    apu.write_reg(SOUND1CNT_H, 0xF000 | 63, ALL); // length 1
    apu.write_reg(SOUND1CNT_X, 0xC700, ALL); // trigger, length enabled
    assert_eq!(apu.read_reg(SOUNDCNT_X) & 1, 1);
    apu.run_until(apu.next_event());
    assert_eq!(apu.read_reg(SOUNDCNT_X) & 1, 0);
}

#[test]
fn halfword_and_byte_writes_compose_on_psg_registers() {
    let mut apu = enabled();
    apu.write_reg(SOUND1CNT_H, 0x0080, 0x00FF);
    apu.write_reg(SOUND1CNT_H, 0xF000, 0xFF00);
    assert_eq!(apu.read_reg(SOUND1CNT_H), 0xF080);
}

#[test]
fn catch_up_points_do_not_change_the_samples() {
    let run = |chunk: u64| {
        let mut apu = enabled();
        square_on_channel_2(&mut apu, 0x6A0);
        apu.write_reg(SOUNDCNT_H, 0x0302 | H_A_FULL_VOLUME, ALL);
        let mut out = Vec::new();
        let mut now = 0;
        while now < 400 * 4096 {
            now += chunk;
            apu.run_until(now);
            if now % 4096 < chunk {
                apu.write_reg(FIFO_A, (now as u16) & 0x7F7F, ALL);
                apu.timer_overflow(0);
            }
        }
        apu.drain_audio(&mut out);
        out
    };
    // Catching up every cycle, every 32 or every 64 cycles; the writes happen at the same
    // cycles (multiples of 4096) in all three runs.
    let a = run(64);
    assert_eq!(a, run(32));
    assert_eq!(a, run(1));
}

#[test]
fn state_round_trip_continues_identically() {
    let mut apu = enabled();
    square_on_channel_2(&mut apu, 0x700);
    apu.write_reg(SOUNDCNT_H, 0x0302 | H_A_FULL_VOLUME, ALL);
    apu.write_reg(FIFO_A, 0x7F10, ALL);
    apu.timer_overflow(0);
    apu.run_until(100_003);
    let mut w = StateWriter::new();
    apu.save_state(&mut w);
    let bytes = w.into_bytes();
    let mut back = Apu::new();
    back.load_state(&mut StateReader::new(&bytes)).unwrap();
    apu.out.clear();
    for a in [&mut apu, &mut back] {
        a.run_until(400_000);
        a.timer_overflow(0);
        a.run_until(800_000);
    }
    let (mut x, mut y) = (Vec::new(), Vec::new());
    apu.drain_audio(&mut x);
    back.drain_audio(&mut y);
    assert!(!x.is_empty());
    assert_eq!(x, y);
}

#[test]
fn muted_channels_are_silent() {
    let mut apu = enabled();
    square_on_channel_2(&mut apu, 0x700);
    apu.set_muted_channels(0b10);
    assert!(samples(&mut apu, CPU_HZ / 50).iter().all(|&s| s == 0.0));
}
