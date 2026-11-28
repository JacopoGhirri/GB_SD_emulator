//! alyosha-tas `gba-tests` (MIT, a fork of jsmolka's suite; pinned in docs/REFERENCES.md):
//! about 100 small ROMs probing cycle timing, the Game Pak prefetch buffer, DMA, IRQ and HALT
//! interactions, timers, open bus, PSR edge cases and sprite VRAM access (phase G12).
//!
//! Verdict (read from `lib/macros.inc` and the `.asm` of each group): the ROM keeps its result in
//! r12, `m_test_eval r12` draws it, and the ROM parks in `idle: b idle`. 0 = all passed. Otherwise
//! r12 is the number of the first failed test or, in the timing ROMs, the measured value that
//! differed from hardware (for example a timer count after a DMA); the `.asm` holds the expected
//! value. As with jsmolka, only a value read at the idle loop counts: 0 also means "not failed yet".
//!
//! **Recorded, not gated:** most of these ROMs check cycle-exact behaviour that phase G12's triage
//! (docs/ACCURACY.md) leaves unmodelled on purpose. The table below is the exact outcome of every
//! ROM today, including the failure value, so any timing change shows up here in either
//! direction. When a change is intended, update the table in the same commit and say why.

mod common;

use common::{rom_bytes, run_until_idle, Outcome};
use std::sync::Mutex;
use std::thread;

/// What one ROM does today.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Expect {
    /// r12 = 0 at the idle loop.
    Pass,
    /// r12 = this value at the idle loop.
    Fail(u32),
    /// No idle loop within the frame budget.
    Hang,
}
use Expect::{Fail, Hang, Pass};

/// The passing ROMs finish within a few dozen frames; 300 separates a hang from a slow pass.
const FRAME_BUDGET: u64 = 300;

/// Outcome per ROM at commit 66f5f1d (relative to `tests/roms/gba/alyosha/`), re-recorded in
/// phase G12 after the prefetch buffer (22 -> 28 passing; docs/log/gba-12.md).
const RECORDED: &[(&str, Expect)] = &[
    ("Bus/DMA_CPU_Bus_Interaction.gba", Fail(1)),
    ("Bus/DMA_IWRAM_Bus.gba", Fail(1)),
    ("Bus/DMA_OAM_Bus.gba", Fail(1)),
    ("Bus/DMA_Outside_Bios_Bus.gba", Pass),
    ("Bus/LDRSH_misaligned.gba", Fail(1)),
    ("Bus/Unused_location_update_bus.gba", Pass),
    ("DMA/DMA_Mode_Change.gba", Fail(44)),
    ("DMA/DMA_ROM_Fixed.gba", Fail(242)),
    ("DMA/DMA_pause_timing_ROM_to_IWRAM.gba", Pass),
    ("DMA/DMA_pause_timing_end_1.gba", Fail(117)),
    ("DMA/DMA_pause_timing_end_2.gba", Fail(1)),
    ("DMA/DMA_pause_timing_end_3.gba", Fail(117)),
    ("DMA/DMA_pause_timing_end_4.gba", Fail(1)),
    ("DMA/DMA_pause_timing_mid_1.gba", Fail(117)),
    ("DMA/DMA_pause_timing_mid_2.gba", Fail(1)),
    ("Interactions/Halt_DMA_IRQ.gba", Fail(240)),
    ("Interactions/Halt_DMA_IRQ_Read_OAM.gba", Fail(40)),
    ("Interactions/Halt_IRQ.gba", Fail(224)),
    ("Interactions/Internal_Cycle_DMA_IRQ.gba", Fail(250)),
    ("Interactions/Internal_Cycle_DMA_IRQ_7.gba", Fail(246)),
    ("Interactions/Internal_Cycle_DMA_IRQ_Br_pre.gba", Fail(26)),
    (
        "Interactions/Internal_Cycle_DMA_IRQ_Br_pre_tim.gba",
        Fail(25),
    ),
    ("Interactions/Internal_Cycle_DMA_IRQ_ST.gba", Fail(250)),
    ("Interactions/Internal_Cycle_DMA_IRQ_ST_p3.gba", Fail(6)),
    ("Interactions/Internal_Cycle_DMA_IRQ_br.gba", Fail(20)),
    (
        "Interactions/Internal_Cycle_DMA_IRQ_br1_IWRAM.gba",
        Fail(44),
    ),
    (
        "Interactions/Internal_Cycle_DMA_IRQ_ldr_IWRAM.gba",
        Fail(26),
    ),
    (
        "Interactions/Internal_Cycle_DMA_IRQ_nop_IWRAM.gba",
        Fail(46),
    ),
    ("Interactions/Internal_Cycle_DMA_MUL_IRQ.gba", Fail(10)),
    ("Interactions/Internal_Cycle_DMA_Mul.gba", Fail(41)),
    ("Interactions/Internal_Cycle_DMA_TIM_Br_pre.gba", Fail(25)),
    ("LDM/LDM_ALU.gba", Pass),
    ("LDM/LDM_ALU_IMM.gba", Pass),
    ("LDM/LDM_ALU_Store.gba", Pass),
    ("LDM/LDM_Bx.gba", Pass),
    ("LDM/LDM_LD.gba", Pass),
    ("LDM/LDM_MUL_UL_32.gba", Pass),
    ("LDM/LDM_MUL_UL_SL.gba", Pass),
    ("LDM/LDM_Swap.gba", Pass),
    ("STM_ALU_IMM.gba", Pass),
    ("fifo_dma/fifo.gba", Fail(2)),
    ("fifo_dma/fifo_2.gba", Fail(78)),
    ("fifo_dma/fifo_3.gba", Fail(172)),
    ("fifo_dma/fifo_4.gba", Fail(111)),
    ("fifo_dma/fifo_5.gba", Fail(59)),
    ("fifo_dma/fifo_6.gba", Fail(144)),
    ("fifo_dma/fifo_dma_disable_3.gba", Pass),
    ("fifo_dma/fifo_dma_disable_4.gba", Fail(109)),
    ("fifo_dma/fifo_dma_disable_5.gba", Pass),
    ("irq/BL_1.gba", Pass),
    ("irq/BL_IRQ.gba", Fail(240)),
    ("irq/BL_IRQ_2.gba", Fail(2)),
    ("irq/BL_IRQ_3.gba", Fail(1)),
    ("irq/BL_IRQ_R14.gba", Fail(1)),
    ("irq/IE.gba", Pass),
    ("irq/IF.gba", Fail(4)),
    ("irq/IF_Timer.gba", Fail(2)),
    ("irq/IRQ_sub.gba", Fail(247)),
    ("irq/IRQ_sub_2.gba", Hang),
    ("irq/IRQ_sub_2_slow.gba", Hang),
    ("irq/IRQ_sub_slow.gba", Fail(238)),
    ("irq/halt_pc.gba", Fail(2)),
    ("irq/halt_pc_2.gba", Fail(241)),
    ("irq/halt_pc_3.gba", Fail(239)),
    ("irq/halt_pc_4.gba", Fail(198)),
    ("memory/PAL_8_bit_writes.gba", Pass),
    ("memory/VRAM_8_bit_writes.gba", Pass),
    ("ppu/Sprite_Disable_Midline.gba", Hang),
    ("ppu/Sprite_Disable_on_VRAM_Access.gba", Hang),
    ("ppu/Sprite_Last_VRAM_Access.gba", Fail(175)),
    ("ppu/Sprite_Last_VRAM_Access_Free.gba", Fail(121)),
    ("ppu/start_up.gba", Pass),
    ("ppu/start_up_vbl.gba", Fail(235)),
    ("ppu/start_up_vbl_irq.gba", Pass),
    ("ppu/start_up_vbl_irq_halt.gba", Pass),
    ("prefetcher/bounday_test_1.gba", Fail(40)),
    ("prefetcher/prefetcher_boundary_1.gba", Pass),
    ("prefetcher/prefetcher_boundary_2.gba", Fail(8)),
    ("prefetcher/prefetcher_boundary_3.gba", Pass),
    ("prefetcher/prefetcher_boundary_4.gba", Fail(83)),
    ("prefetcher/prefetcher_branch_thumb.gba", Fail(40)),
    ("prefetcher/prefetcher_branch_thumb_2.gba", Pass),
    ("prefetcher/prefetcher_branch_thumb_3.gba", Fail(39)),
    ("prefetcher/prefetcher_branch_thumb_4.gba", Fail(27)),
    ("prefetcher/prefetcher_branch_thumb_5.gba", Pass),
    ("prefetcher/prefetcher_branch_thumb_6.gba", Pass),
    ("prefetcher/prefetcher_branch_thumb_arm.gba", Pass),
    ("prefetcher/prefetcher_branch_thumb_arm_3.gba", Fail(80)),
    ("prefetcher/prefetcher_branch_thumb_arm_4.gba", Fail(42)),
    ("prefetcher/prefetcher_dma.gba", Fail(43)),
    ("prefetcher/prefetcher_full_arm.gba", Fail(1)),
    ("prefetcher/prefetcher_full_arm_2.gba", Fail(98)),
    ("prefetcher/prefetcher_full_thumb.gba", Fail(37)),
    ("psr/psr.gba", Fail(4)),
    ("timer/timer.gba", Fail(3)),
    ("timer/timer_disable.gba", Fail(235)),
    ("timer/timer_reset.gba", Fail(1)),
    ("timing/cpy_data_bios.gba", Fail(237)),
    ("timing/dma_from_bios.gba", Fail(15)),
    ("timing/dma_long.gba", Pass),
    ("timing/prefetch_enable.gba", Fail(191)),
    ("timing/prefetch_enable_2.gba", Fail(191)),
];

fn run_one(rel: &str) -> Option<Expect> {
    let rom = rom_bytes(&format!("alyosha/{rel}"))?;
    Some(match run_until_idle(rom, FRAME_BUDGET) {
        Outcome::Idle { snapshot, .. } if snapshot.regs[12] == 0 => Pass,
        Outcome::Idle { snapshot, .. } => Fail(snapshot.regs[12]),
        Outcome::Hang { .. } => Hang,
    })
}

#[test]
fn gba_alyosha_sweep_matches_recorded_outcomes() {
    // The ROMs are independent, so run them on every core (the sweep is ~100 ROMs).
    let threads = thread::available_parallelism().map_or(4, |n| n.get());
    let next = Mutex::new(0usize);
    let results: Mutex<Vec<(usize, Option<Expect>)>> = Mutex::new(Vec::new());
    thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let i = {
                    let mut n = next.lock().unwrap();
                    let i = *n;
                    *n += 1;
                    i
                };
                let Some(&(rel, _)) = RECORDED.get(i) else {
                    break;
                };
                let got = run_one(rel);
                results.lock().unwrap().push((i, got));
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by_key(|&(i, _)| i);

    // Per-group counts (the scoreboard script picks up "N passed, M failed" lines).
    let mut groups: Vec<(String, u32, u32)> = Vec::new();
    let mut changed = Vec::new();
    let mut ran = 0;
    for &(i, got) in &results {
        let (rel, want) = RECORDED[i];
        let Some(got) = got else { continue };
        ran += 1;
        let group = rel.split_once('/').map_or("root", |(g, _)| g).to_string();
        match groups.iter_mut().find(|(g, _, _)| *g == group) {
            Some(entry) => {
                if got == Pass {
                    entry.1 += 1
                } else {
                    entry.2 += 1
                }
            }
            None => groups.push((group, u32::from(got == Pass), u32::from(got != Pass))),
        }
        if got != want {
            changed.push(format!("{rel}: recorded {want:?}, now {got:?}"));
        }
    }
    if ran == 0 {
        return; // every ROM skipped (printed above)
    }
    for (group, passed, failed) in &groups {
        println!("alyosha/{group}: {passed} passed, {failed} failed");
    }
    let passed: u32 = groups.iter().map(|g| g.1).sum();
    println!("ALYOSHA-SUMMARY: {passed} passed, {} failed", ran - passed);
    assert!(
        changed.is_empty(),
        "outcomes changed (update RECORDED only for an intended change):\n{}",
        changed.join("\n")
    );
}
