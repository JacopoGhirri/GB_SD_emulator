//! The Direct Sound FIFOs A and B (GBATEK "GBA Sound Channel A and B - DMA Sound").
//!
//! GBATEK facts used here:
//! - Each FIFO holds 8 x 32 bits = 32 signed 8-bit samples; the oldest is played first, and in a
//!   32-bit write "data 0" is the least significant byte, played first.
//! - When the timer selected in SOUNDCNT_H overflows, one sample moves from the FIFO to the
//!   output; when the FIFO then holds 4 words (16 bytes) or less, it asks its DMA for more.
//! - SOUNDCNT_H bits 11 / 15 reset (empty) the FIFO.
//!
//! Not in GBATEK, our choices (unverified, listed in docs/log/gba-09.md):
//! - Underrun: a pop from an empty FIFO keeps playing the last sample.
//! - A write to a full FIFO is dropped.
//! - A reset also clears the sample being played (silence instead of a stuck level).
//! - Halfword and byte writes push 2 or 1 samples, in address order.

/// Capacity in samples.
pub const FIFO_BYTES: usize = 32;
/// At or below this many queued samples the FIFO requests a DMA refill.
pub const REFILL_LEVEL: usize = 16;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fifo {
    buf: [i8; FIFO_BYTES],
    /// Index of the oldest sample.
    head: usize,
    len: usize,
    /// The sample on the output now.
    pub current: i8,
}

impl Fifo {
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn push(&mut self, sample: u8) {
        if self.len == FIFO_BYTES {
            return;
        }
        self.buf[(self.head + self.len) % FIFO_BYTES] = sample as i8;
        self.len += 1;
    }

    /// Timer overflow: the next sample goes to the output. Returns true if the FIFO now wants
    /// a DMA refill.
    pub fn pop(&mut self) -> bool {
        if self.len > 0 {
            self.current = self.buf[self.head];
            self.head = (self.head + 1) % FIFO_BYTES;
            self.len -= 1;
        }
        self.len <= REFILL_LEVEL
    }

    pub fn reset(&mut self) {
        *self = Fifo::default();
    }

    pub fn save_state(&self, w: &mut crate::state::StateWriter) {
        let bytes: Vec<u8> = self.buf.iter().map(|&s| s as u8).collect();
        w.bytes(&bytes);
        w.u8(self.head as u8);
        w.u8(self.len as u8);
        w.u8(self.current as u8);
    }

    pub fn load_state(
        &mut self,
        r: &mut crate::state::StateReader,
    ) -> Result<(), crate::state::StateError> {
        let mut bytes = [0u8; FIFO_BYTES];
        r.bytes(&mut bytes)?;
        self.buf = bytes.map(|b| b as i8);
        self.head = usize::from(r.u8()?) % FIFO_BYTES;
        self.len = usize::from(r.u8()?);
        if self.len > FIFO_BYTES {
            return Err(crate::state::StateError::Corrupt("sound FIFO length"));
        }
        self.current = r.u8()? as i8;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plays_in_write_order() {
        let mut f = Fifo::default();
        for b in [1u8, 2, 0xFF] {
            f.push(b);
        }
        f.pop();
        assert_eq!(f.current, 1);
        f.pop();
        assert_eq!(f.current, 2);
        f.pop();
        assert_eq!(f.current, -1, "samples are signed");
    }

    #[test]
    fn refill_is_requested_at_16_samples_or_less() {
        let mut f = Fifo::default();
        for b in 0..18u8 {
            f.push(b);
        }
        assert!(!f.pop(), "17 left");
        assert!(f.pop(), "16 left");
        assert_eq!(f.len(), 16);
    }

    #[test]
    fn underrun_repeats_the_last_sample() {
        let mut f = Fifo::default();
        f.push(7);
        f.pop();
        assert!(f.pop(), "empty: still asks for data");
        assert_eq!(f.current, 7);
    }

    #[test]
    fn full_fifo_drops_writes_and_reset_empties_it() {
        let mut f = Fifo::default();
        for b in 0..40u8 {
            f.push(b);
        }
        assert_eq!(f.len(), FIFO_BYTES);
        for _ in 0..FIFO_BYTES {
            f.pop();
        }
        assert_eq!(f.current, 31, "samples 32..39 were dropped");
        f.push(9);
        f.reset();
        assert_eq!((f.len(), f.current), (0, 0));
    }

    #[test]
    fn state_round_trip() {
        let mut f = Fifo::default();
        for b in 0..5u8 {
            f.push(b * 3);
        }
        f.pop();
        let mut w = crate::state::StateWriter::new();
        f.save_state(&mut w);
        let bytes = w.into_bytes();
        let mut back = Fifo::default();
        back.load_state(&mut crate::state::StateReader::new(&bytes))
            .unwrap();
        assert_eq!(back, f);
    }
}
