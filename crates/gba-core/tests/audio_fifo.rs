//! Direct Sound FIFO tests with hand-assembled ROMs (phase G9): DMA-fed playback order, refill
//! timing, timer selection, FIFO reset, and a PSG pitch check through the whole machine.
//!
//! Measuring trick: at an output rate of 8192 Hz every output sample is the average of exactly
//! 2048 cycles (32 mix ticks of 64 cycles). A ramp that steps by one every 1024 cycles therefore
//! gives consecutive output samples that differ by exactly 2 steps, whatever the phase; one
//! late refill (an underrun repeats a sample) or a missed pop shows up as a different step.
//! One ramp step at 100 % volume is 4 / 512 of full scale (GBATEK: a FIFO spans +-200h).

mod common;

use common::sound::*;

const STEP: f32 = 4.0 / 512.0;
const EPS: f32 = 1e-6;

/// Differences between consecutive left samples, in ramp steps, skipping the start-up.
fn steps(samples: &[f32]) -> Vec<f32> {
    let l = left(samples);
    l.windows(2)
        .skip(16)
        .map(|w| (w[1] - w[0]) / STEP)
        .collect()
}

/// Every difference is `expected` steps except at the signed wrap (127 -> -128): the output
/// sample that straddles it and the one after both step down by a lot.
fn assert_steady(steps: &[f32], expected: f32) {
    let mut wraps = 0;
    for (i, &d) in steps.iter().enumerate() {
        if d < -10.0 {
            wraps += 1;
            continue;
        }
        assert!(
            (d - expected).abs() < EPS,
            "sample {i}: step {d}, expected {expected} (underrun or missed pop)"
        );
    }
    assert!(wraps > 0, "the ramp wrapped at least once");
}

#[test]
fn dma_fed_ramp_plays_in_order_with_timely_refills() {
    let mut gba = machine(ramp_program(0, 1024, None));
    let out = render(&mut gba, 8192, 30);
    // 30 frames = 8.4 M cycles = 8200 pops: more than the 16-byte DMA bursts could hide.
    assert_steady(&steps(&out), 2.0);
}

#[test]
fn fifo_follows_the_timer_selected_in_soundcnt_h() {
    // FIFO A on timer 1 (2048 cycles); timer 0 also runs, 4 times faster, and must be ignored.
    let mut gba = machine(ramp_program(1, 2048, Some(512)));
    let out = render(&mut gba, 8192, 30);
    assert_steady(&steps(&out), 1.0);
}

#[test]
fn fifo_reset_discards_queued_samples() {
    let played = render(&mut machine(cpu_fill_program(false)), 48_000, 5);
    assert!(
        played.iter().any(|&s| (s - 0x40 as f32 * STEP).abs() < EPS),
        "control: CPU-written samples play"
    );
    let reset = render(&mut machine(cpu_fill_program(true)), 48_000, 5);
    assert!(
        reset.iter().all(|&s| s == 0.0),
        "after a reset nothing plays"
    );
}

#[test]
fn psg_square_pitch_through_the_whole_machine() {
    // freq 0x783: 131072 / (2048 - 1923) = 1048.6 Hz.
    let mut gba = machine(square_program(0x783));
    let l = left(&render(&mut gba, 48_000, 60));
    let rising = l.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count() as f64;
    // The first frame ends at the first VBlank (line 160), the others are 280896 cycles.
    let seconds = (59.0 * 280_896.0 + 160.0 * 1232.0) / 16_777_216.0;
    let hz = rising / seconds;
    let expected = 131_072.0 / (2048.0 - 1923.0);
    assert!(
        (hz - expected).abs() / expected < 0.01,
        "{hz:.1} Hz, expected {expected:.1}"
    );
}
