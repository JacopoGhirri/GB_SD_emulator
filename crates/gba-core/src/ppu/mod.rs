//! The picture processing unit: LCD registers, display timing and video memory (GBATEK "GBA LCD
//! Video Controller"). The scanline renderer is in [`render`] (backgrounds), [`obj`] (objects),
//! [`window`] and [`compose`] (priorities and colour effects); the debug views are in [`debug`].
//!
//! # Timing (GBATEK "LCD Dimensions and Timings", "LCD I/O Interrupts and Status")
//! A line is 1232 cycles (240 dots x 4 = 960 drawing cycles + 272 HBlank), a frame 228 lines
//! (160 visible + 68 VBlank) = 280,896 cycles. The PPU is a two-event state machine on the bus's
//! event horizon (CLAUDE.md 4.2), one event per line each:
//! - **line start** (dot 0): VCOUNT advances; line 160 sets the VBlank flag, requests the VBlank
//!   IRQ and VBlank DMA, publishes the finished frame and reloads the affine reference points;
//!   line 227 clears the VBlank flag ("set in line 160..226; not 227"); the VCount match is
//!   re-evaluated.
//! - **HBlank start** (cycle 1006 of the line): GBATEK: "the H-Blank flag is "0" for a total of
//!   1006 cycles". The HBlank IRQ is requested here on every line, VBlank lines included. GBATEK
//!   says both "no H-Blank interrupts are generated within V-Blank period" (Timings) and "the
//!   H-Blank conditions are generated once per scanline, including for the 'hidden' scanlines"
//!   (DISPSTAT); we follow the second, which is also what mGBA does (unverified on hardware).
//!   On visible lines only, the line is drawn (see below), the affine reference points step by
//!   PB/PD, and HBlank DMA starts.
//!
//! # Drawing at the start of HBlank
//! Each visible line is drawn in one go when its HBlank starts, from the registers and memory as
//! they are then, into a back buffer that becomes the visible framebuffer at VBlank (a half-drawn
//! frame is never shown). Changes made by HBlank DMA or an HBlank IRQ therefore apply to the next
//! line, which is what per-line effects rely on. Changes in the middle of a line's drawing time are
//! not seen (a documented simplification, see docs/ACCURACY.md). The HBlank event at 1006 rather
//! than 960 does not change what is drawn: nothing is drawn between the two.
//!
//! # Video memory
//! Palette RAM, VRAM and OAM live here because the renderer reads them; the bus still decides
//! mirrors and the byte-write rules (`bus.rs`). CPU stalls from simultaneous PPU access are not
//! modelled (phase G12).

pub mod compose;
pub mod debug;
pub mod obj;
pub mod render;
pub mod window;

use crate::dma::{Dma, Timing};
use crate::interrupts::{Interrupts, Irq};
use crate::io;
use crate::state::{StateError, StateReader, StateWriter};
use crate::{SCREEN_HEIGHT, SCREEN_WIDTH};

pub const PALETTE_SIZE: usize = 1024;
pub const VRAM_SIZE: usize = 96 * 1024;
pub const OAM_SIZE: usize = 1024;

/// Display timing (GBATEK "LCD Dimensions and Timings").
pub const CYCLES_PER_LINE: u64 = 1232;
pub const LINES_PER_FRAME: u16 = 228;
pub const CYCLES_PER_FRAME: u64 = CYCLES_PER_LINE * LINES_PER_FRAME as u64;
pub const VISIBLE_LINES: u16 = 160;
/// The last line has the VBlank flag clear again (DISPSTAT: "set in line 160..226; not 227").
const VBLANK_FLAG_END_LINE: u16 = 227;
/// GBATEK DISPSTAT: "the H-Blank flag is "0" for a total of 1006 cycles".
pub const HBLANK_START_CYCLE: u64 = 1006;

/// The LCD register block owned by the PPU: DISPCNT (0x000) up to BLDY (0x054).
pub const LCD_REGS_END: u32 = 0x058;

// Register offsets (from 0x04000000).
const REG_DISPCNT: u32 = io::DISPCNT.addr;
const REG_DISPSTAT: u32 = io::DISPSTAT.addr;
const REG_VCOUNT: u32 = io::VCOUNT.addr;
const REG_BG2X: u32 = io::BG2X.addr;
const REG_BG3X: u32 = io::BG3X.addr;
/// Within an affine block: X at +0, Y at +4 (each a 32-bit register written as two halves).
const AFFINE_Y_OFFSET: u32 = 4;

// DISPSTAT bits (GBATEK "LCD I/O Interrupts and Status").
pub const DISPSTAT_VBLANK: u16 = 1 << 0;
pub const DISPSTAT_HBLANK: u16 = 1 << 1;
pub const DISPSTAT_VCOUNT_MATCH: u16 = 1 << 2;
const DISPSTAT_VBLANK_IRQ: u16 = 1 << 3;
const DISPSTAT_HBLANK_IRQ: u16 = 1 << 4;
const DISPSTAT_VCOUNT_IRQ: u16 = 1 << 5;
const DISPSTAT_LYC_SHIFT: u16 = 8;

/// The two events of a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Drawing time: the next event is the HBlank start.
    Draw,
    /// HBlank: the next event is the next line's start.
    HBlank,
}

pub struct Ppu {
    /// LCD registers 0x000-0x057 as last written (masked by the bus); DISPSTAT's flag bits and
    /// VCOUNT are not stored here but computed from the state below.
    regs: [u8; LCD_REGS_END as usize],
    pub(crate) palette: Vec<u8>,
    pub(crate) vram: Vec<u8>,
    pub(crate) oam: Vec<u8>,
    /// VCOUNT (0..227).
    line: u16,
    phase: Phase,
    vblank: bool,
    hblank: bool,
    vcount_match: bool,
    /// Cycle of the next event.
    next_event: u64,
    /// Internal affine reference points of BG2 and BG3 (signed 20.8 fixed point, sign-extended
    /// from 28 bits). GBATEK: copied from BGxX/BGxY at each VBlank and on every write, then
    /// incremented by PB (x) and PD (y) after each drawn line; *not* reset per line.
    affine_x: [i32; 2],
    affine_y: [i32; 2],
    /// The internal reference points as latched on the first line of the current vertical BG
    /// mosaic block; affine layers with mosaic on draw from these instead.
    mosaic_reference: [(i32, i32); 2],
    /// The frame being drawn and the last complete frame (0x00RRGGBB).
    back: Vec<u32>,
    front: Vec<u32>,
    /// A frame was completed (VBlank started) since the last `take_frame_ready`.
    frame_ready: bool,
    /// Frames completed since power-on.
    frames: u64,
}

impl Default for Ppu {
    fn default() -> Self {
        Self::new()
    }
}

impl Ppu {
    pub fn new() -> Ppu {
        let mut ppu = Ppu {
            regs: [0; LCD_REGS_END as usize],
            palette: vec![0; PALETTE_SIZE],
            vram: vec![0; VRAM_SIZE],
            oam: vec![0; OAM_SIZE],
            // Power-on (and post-BIOS, unverified) state: line 0, start of drawing.
            line: 0,
            phase: Phase::Draw,
            vblank: false,
            hblank: false,
            vcount_match: false,
            next_event: HBLANK_START_CYCLE,
            affine_x: [0; 2],
            affine_y: [0; 2],
            mosaic_reference: [(0, 0); 2],
            back: vec![0; SCREEN_WIDTH * SCREEN_HEIGHT],
            front: vec![0; SCREEN_WIDTH * SCREEN_HEIGHT],
            frame_ready: false,
            frames: 0,
        };
        // Power-on register values from the I/O table (BGxPA/PD = 1.0, see `io::identity_scale`).
        for reg in io::IO_REGISTERS {
            for i in 0..reg.size.min(4) {
                if let Some(b) = ppu.regs.get_mut((reg.addr + i) as usize) {
                    *b = (reg.reset >> (i * 8)) as u8;
                }
            }
        }
        // LYC = 0 matches line 0, without an interrupt at power-on.
        ppu.vcount_match = ppu.lyc() == ppu.line;
        ppu
    }

    // ---- Registers ----

    /// The stored halfword at register offset `off` (even, below [`LCD_REGS_END`]).
    pub fn reg(&self, off: u32) -> u16 {
        let o = off as usize;
        u16::from_le_bytes([self.regs[o], self.regs[o + 1]])
    }

    fn set_reg(&mut self, off: u32, value: u16) {
        let o = off as usize;
        self.regs[o..o + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn reg32(&self, off: u32) -> u32 {
        u32::from(self.reg(off)) | u32::from(self.reg(off + 2)) << 16
    }

    pub fn dispcnt(&self) -> u16 {
        self.reg(REG_DISPCNT)
    }

    fn dispstat_stored(&self) -> u16 {
        self.reg(REG_DISPSTAT)
    }

    fn lyc(&self) -> u16 {
        self.dispstat_stored() >> DISPSTAT_LYC_SHIFT
    }

    /// The value a CPU read sees (before the bus applies the register's read mask).
    pub fn read_reg(&self, off: u32) -> u16 {
        match off {
            REG_DISPSTAT => {
                let mut v = self.dispstat_stored() & !(DISPSTAT_VBLANK | DISPSTAT_HBLANK);
                v &= !DISPSTAT_VCOUNT_MATCH;
                if self.vblank {
                    v |= DISPSTAT_VBLANK;
                }
                if self.hblank {
                    v |= DISPSTAT_HBLANK;
                }
                if self.vcount_match {
                    v |= DISPSTAT_VCOUNT_MATCH;
                }
                v
            }
            REG_VCOUNT => self.line,
            _ => self.reg(off),
        }
    }

    /// Store a halfword the bus has already merged and masked. Side effects: a write to a
    /// reference point reloads the internal copy at once (GBATEK "LCD I/O BG Rotation/Scaling"),
    /// and a write to DISPSTAT re-evaluates the VCount match against the new LYC.
    pub fn write_reg(&mut self, off: u32, value: u16, now: u64, irq: &mut Interrupts) {
        self.set_reg(off, value);
        match off {
            REG_DISPSTAT => self.update_vcount_match(now, irq),
            o if (REG_BG2X..REG_BG2X + 8).contains(&o) || (REG_BG3X..REG_BG3X + 8).contains(&o) => {
                let bg = usize::from(o >= REG_BG3X);
                self.reload_affine(bg);
            }
            _ => {}
        }
    }

    /// Copy BGxX/BGxY of affine layer `bg` (0 = BG2, 1 = BG3) into the internal registers.
    fn reload_affine(&mut self, bg: usize) {
        let base = if bg == 0 { REG_BG2X } else { REG_BG3X };
        self.affine_x[bg] = sign_extend_28(self.reg32(base));
        self.affine_y[bg] = sign_extend_28(self.reg32(base + AFFINE_Y_OFFSET));
    }

    /// The VCount match flag follows `VCOUNT == LYC`; the IRQ fires when it becomes true, whether
    /// because the line changed or because LYC was rewritten (the phase file's rule; GBATEK says
    /// nothing about LYC writes: unverified).
    fn update_vcount_match(&mut self, now: u64, irq: &mut Interrupts) {
        let matched = self.lyc() == self.line;
        if matched && !self.vcount_match && self.dispstat_stored() & DISPSTAT_VCOUNT_IRQ != 0 {
            irq.request(Irq::VCount, now);
        }
        self.vcount_match = matched;
    }

    // ---- Timing ----

    /// Cycle of the next event.
    /// True if the next line event is one `run_until(now)` could have left: after `now`, and
    /// at most one line away.
    pub fn schedule_ok(&self, now: u64) -> bool {
        self.next_event > now && self.next_event <= now + CYCLES_PER_LINE
    }

    pub fn next_event(&self) -> u64 {
        self.next_event
    }

    /// Process every event up to and including cycle `now`.
    pub fn run_until(&mut self, now: u64, irq: &mut Interrupts, dma: &mut Dma) {
        while self.next_event <= now {
            let at = self.next_event;
            match self.phase {
                Phase::Draw => {
                    self.start_hblank(at, irq, dma);
                    self.phase = Phase::HBlank;
                    self.next_event = at + (CYCLES_PER_LINE - HBLANK_START_CYCLE);
                }
                Phase::HBlank => {
                    self.start_line(at, irq, dma);
                    self.phase = Phase::Draw;
                    self.next_event = at + HBLANK_START_CYCLE;
                }
            }
        }
    }

    fn start_hblank(&mut self, at: u64, irq: &mut Interrupts, dma: &mut Dma) {
        self.hblank = true;
        if self.dispstat_stored() & DISPSTAT_HBLANK_IRQ != 0 {
            irq.request(Irq::HBlank, at);
        }
        if self.line < VISIBLE_LINES {
            self.render_line(usize::from(self.line));
            // After each drawn line the internal reference points move by (PB, PD).
            for bg in 0..2 {
                let (pb, pd) = self.affine_line_step(bg);
                self.affine_x[bg] = self.affine_x[bg].wrapping_add(pb);
                self.affine_y[bg] = self.affine_y[bg].wrapping_add(pd);
            }
            dma.trigger(Timing::HBlank);
        }
    }

    fn start_line(&mut self, at: u64, irq: &mut Interrupts, dma: &mut Dma) {
        self.hblank = false;
        self.line = (self.line + 1) % LINES_PER_FRAME;
        if self.line == VISIBLE_LINES {
            self.vblank = true;
            if self.dispstat_stored() & DISPSTAT_VBLANK_IRQ != 0 {
                irq.request(Irq::VBlank, at);
            }
            dma.trigger(Timing::VBlank);
            std::mem::swap(&mut self.front, &mut self.back);
            self.frame_ready = true;
            self.frames += 1;
            self.reload_affine(0);
            self.reload_affine(1);
        } else if self.line == VBLANK_FLAG_END_LINE {
            self.vblank = false;
        }
        self.update_vcount_match(at, irq);
    }

    /// True once per completed frame (VBlank start); clears the flag.
    pub fn take_frame_ready(&mut self) -> bool {
        std::mem::take(&mut self.frame_ready)
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// The last complete frame, 240x160 0x00RRGGBB.
    pub fn framebuffer(&self) -> &[u32] {
        &self.front
    }

    pub fn line(&self) -> u16 {
        self.line
    }

    // ---- Save state ----

    pub fn save_state(&self, w: &mut StateWriter) {
        w.bytes(&self.regs);
        w.bytes(&self.palette);
        w.bytes(&self.vram);
        w.bytes(&self.oam);
        w.u16(self.line);
        w.bool(self.phase == Phase::HBlank);
        w.bool(self.vblank);
        w.bool(self.hblank);
        w.bool(self.vcount_match);
        w.u64(self.next_event);
        for v in self.affine_x.iter().chain(&self.affine_y) {
            w.u32(*v as u32);
        }
        for (x, y) in self.mosaic_reference {
            w.u32(x as u32);
            w.u32(y as u32);
        }
        w.u32s(&self.back);
        w.u32s(&self.front);
        w.bool(self.frame_ready);
        w.u64(self.frames);
    }

    pub fn load_state(&mut self, r: &mut StateReader) -> Result<(), StateError> {
        r.bytes(&mut self.regs)?;
        r.bytes(&mut self.palette)?;
        r.bytes(&mut self.vram)?;
        r.bytes(&mut self.oam)?;
        let line = r.u16()?;
        if line >= LINES_PER_FRAME {
            return Err(StateError::Corrupt("PPU line out of range"));
        }
        self.line = line;
        self.phase = if r.bool()? {
            Phase::HBlank
        } else {
            Phase::Draw
        };
        self.vblank = r.bool()?;
        self.hblank = r.bool()?;
        self.vcount_match = r.bool()?;
        self.next_event = r.u64()?;
        for v in self.affine_x.iter_mut().chain(self.affine_y.iter_mut()) {
            *v = r.u32()? as i32;
        }
        for (x, y) in self.mosaic_reference.iter_mut() {
            *x = r.u32()? as i32;
            *y = r.u32()? as i32;
        }
        r.u32s(&mut self.back)?;
        r.u32s(&mut self.front)?;
        self.frame_ready = r.bool()?;
        self.frames = r.u64()?;
        Ok(())
    }
}

/// BGxX/BGxY: 28-bit two's complement (bit 27 = sign, GBATEK), sign-extended to 32 bits.
pub fn sign_extend_28(v: u32) -> i32 {
    ((v << 4) as i32) >> 4
}

#[cfg(test)]
mod tests;
