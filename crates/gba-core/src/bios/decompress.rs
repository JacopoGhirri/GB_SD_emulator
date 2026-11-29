//! BIOS decompression and unfilter functions (GBATEK "BIOS Decompression Functions"): LZ77,
//! Huffman, run-length and the difference filters, each in its "Wram" (8-bit writes) or "Vram"
//! (16-bit writes) variant.
//!
//! All data moves through timed bus accesses, so a corrupt header can only make a long loop
//! (the size field has 24 bits; we cap it, see `HLE_MAX_OUTPUT`), never index host memory or panic. The type nibble of the
//! header is not checked: GBATEK does not say what the BIOS does with a wrong one (unverified),
//! so we decode as the function number says.

use crate::bus::{Access, Bus};

/// Header bits 8-31: decompressed size in bytes. Bits 0-3: data size (Huffman, filters).
const SIZE_SHIFT: u32 = 8;
const DATA_BITS_MASK: u32 = 0xF;

/// A streaming source: the first read is non-sequential, the rest sequential.
struct Source {
    addr: u32,
    started: bool,
}

impl Source {
    fn new(addr: u32) -> Source {
        Source {
            addr,
            started: false,
        }
    }

    fn kind(&mut self) -> Access {
        let k = if self.started { Access::S } else { Access::N };
        self.started = true;
        k
    }

    fn byte(&mut self, bus: &mut Bus) -> u8 {
        let k = self.kind();
        let v = bus.read8(self.addr, k) as u8;
        self.addr = self.addr.wrapping_add(1);
        v
    }

    fn half(&mut self, bus: &mut Bus) -> u16 {
        let k = self.kind();
        let v = bus.read16(self.addr, k) as u16;
        self.addr = self.addr.wrapping_add(2);
        v
    }

    fn word(&mut self, bus: &mut Bus) -> u32 {
        let k = self.kind();
        let v = bus.read32(self.addr, k);
        self.addr = self.addr.wrapping_add(4);
        v
    }
}

/// Where decompressed bytes go. `wide` (the "Vram" variants) collects two bytes and writes
/// them as one halfword, because VRAM does not take 8-bit writes (GBATEK). The low byte waits
/// in `pending` until its partner arrives, which is why LZ77-Vram with disp = 0 reads a stale
/// byte from memory: GBATEK documents that it "won't work".
struct Sink {
    addr: u32,
    wide: bool,
    pending: Option<u8>,
    written: u32,
    started: bool,
}

impl Sink {
    fn new(addr: u32, wide: bool) -> Sink {
        Sink {
            addr,
            wide,
            pending: None,
            written: 0,
            started: false,
        }
    }

    fn kind(&mut self) -> Access {
        let k = if self.started { Access::S } else { Access::N };
        self.started = true;
        k
    }

    fn put(&mut self, bus: &mut Bus, byte: u8) {
        let at = self.addr.wrapping_add(self.written);
        self.written += 1;
        if !self.wide {
            let k = self.kind();
            bus.write8(at, byte, k);
            return;
        }
        match self.pending.take() {
            None => self.pending = Some(byte),
            Some(low) => {
                let k = self.kind();
                bus.write16(at & !1, u16::from(low) | u16::from(byte) << 8, k);
            }
        }
    }

    fn put_half(&mut self, bus: &mut Bus, half: u16) {
        let k = self.kind();
        bus.write16(self.addr.wrapping_add(self.written) & !1, half, k);
        self.written += 2;
    }

    fn put_word(&mut self, bus: &mut Bus, word: u32) {
        let k = self.kind();
        bus.write32(self.addr.wrapping_add(self.written) & !3, word, k);
        self.written += 4;
    }

    /// Read back an already-produced byte `back` bytes behind the write position.
    fn peek_back(&self, bus: &mut Bus, back: u32) -> u8 {
        let at = self.addr.wrapping_add(self.written).wrapping_sub(back);
        bus.read8(at, Access::N) as u8
    }
}

/// Largest decompressed size we produce: 256 KiB, the size of EWRAM, the biggest RAM a game can
/// decompress into. The header allows 16 MiB; beyond 256 KiB the output only wraps through
/// memory mirrors over itself, so no working game asks for more. The cap exists because our HLE
/// runs the whole service inside one `step()`: a garbage 16 MiB header took about 0.9 s there
/// (found by the G13 robustness sweep), freezing the frontend where hardware would stall the
/// emulated game instead.
const HLE_MAX_OUTPUT: u32 = 0x4_0000;

/// Read the header word: (decompressed size, capped as above; data size bits).
fn header(bus: &mut Bus, src: &mut Source) -> (u32, u32) {
    let h = src.word(bus);
    let size = h >> SIZE_SHIFT;
    if size > HLE_MAX_OUTPUT {
        bus.warn_once(
            "swi-decompress-size",
            format!(
                "BIOS decompression of {size} bytes: only the first {HLE_MAX_OUTPUT} produced \
                 (larger than any RAM)"
            ),
        );
    }
    (size.min(HLE_MAX_OUTPUT), h & DATA_BITS_MASK)
}

/// SWI 11h (wide = false) / 12h (wide = true): LZ77UnComp. Flag bytes MSB first: 0 = copy one
/// byte, 1 = copy N+3 bytes from `dest - disp - 1` (N = bits 4-7, disp = 12 bits).
pub fn lz77(bus: &mut Bus, src: u32, dst: u32, wide: bool) {
    let mut s = Source::new(src);
    let (size, _) = header(bus, &mut s);
    let mut out = Sink::new(dst, wide);
    while out.written < size {
        let flags = s.byte(bus);
        for bit in (0..8).rev() {
            if out.written >= size {
                break;
            }
            if flags >> bit & 1 == 0 {
                let b = s.byte(bus);
                out.put(bus, b);
            } else {
                let hi = s.byte(bus);
                let lo = s.byte(bus);
                let count = u32::from(hi >> 4) + 3;
                let disp = (u32::from(hi & 0xF) << 8 | u32::from(lo)) + 1;
                for _ in 0..count {
                    if out.written >= size {
                        break;
                    }
                    let b = out.peek_back(bus, disp);
                    out.put(bus, b);
                }
            }
        }
    }
}

/// SWI 14h (wide = false) / 15h (wide = true): RLUnComp. Flag bit 7: 1 = one byte repeated
/// (bits 0-6) + 3 times, 0 = (bits 0-6) + 1 literal bytes.
pub fn run_length(bus: &mut Bus, src: u32, dst: u32, wide: bool) {
    let mut s = Source::new(src);
    let (size, _) = header(bus, &mut s);
    let mut out = Sink::new(dst, wide);
    while out.written < size {
        let flag = s.byte(bus);
        let len = u32::from(flag & 0x7F);
        if flag & 0x80 != 0 {
            let b = s.byte(bus);
            for _ in 0..len + 3 {
                if out.written >= size {
                    break;
                }
                out.put(bus, b);
            }
        } else {
            for _ in 0..len + 1 {
                if out.written >= size {
                    break;
                }
                let b = s.byte(bus);
                out.put(bus, b);
            }
        }
    }
}

/// SWI 13h HuffUnComp. After the header: the tree size byte (offset to the bitstream / 2 - 1)
/// and the tree; then the bitstream in 32-bit words, bit 31 first. Decoded symbols of
/// `data size` bits are packed into 32-bit output words from bit 0 up (unverified order; it is
/// the order in which a 4-bit decoder fills a little-endian word of nibbles). Returns an error
/// message for a data size the decoder cannot pack.
pub fn huffman(bus: &mut Bus, src: u32, dst: u32) -> Result<(), String> {
    let mut s = Source::new(src);
    let (size, bits) = header(bus, &mut s);
    if bits == 0 || bits > 8 {
        return Err(format!("HuffUnComp with data size {bits}: ignored"));
    }
    let tree_size = u32::from(s.byte(bus));
    let root = src.wrapping_add(5);
    // The bitstream starts after the tree table: [src+4] + (tree_size + 1) * 2.
    let mut stream = Source::new(src.wrapping_add(4).wrapping_add((tree_size + 1) * 2));
    let mut out = Sink::new(dst, false);
    let mut acc: u64 = 0;
    let mut acc_bits = 0;
    let mut node_addr = root;
    while out.written < size {
        let word = stream.word(bus);
        for bit in (0..32).rev() {
            if out.written >= size {
                break;
            }
            let dir = word >> bit & 1;
            let node = bus.read8(node_addr, Access::N);
            let offset = node & 0x3F;
            let next = (node_addr & !1)
                .wrapping_add(offset * 2 + 2)
                .wrapping_add(dir);
            let is_data = if dir == 0 {
                node & 0x80 != 0
            } else {
                node & 0x40 != 0
            };
            if !is_data {
                node_addr = next;
                continue;
            }
            let symbol = bus.read8(next, Access::N) & ((1 << bits) - 1);
            acc |= u64::from(symbol) << acc_bits;
            acc_bits += bits;
            if acc_bits >= 32 {
                out.put_word(bus, acc as u32);
                acc >>= 32;
                acc_bits -= 32;
            }
            node_addr = root;
        }
    }
    Ok(())
}

/// SWI 16h (wide = false) / 17h (wide = true): Diff8bitUnFilter. Each output byte is the
/// previous output plus the next input byte.
pub fn diff8(bus: &mut Bus, src: u32, dst: u32, wide: bool) {
    let mut s = Source::new(src);
    let (size, _) = header(bus, &mut s);
    let mut out = Sink::new(dst, wide);
    let mut value = 0u8;
    while out.written < size {
        value = value.wrapping_add(s.byte(bus));
        out.put(bus, value);
    }
}

/// SWI 18h Diff16bitUnFilter: the same with halfwords.
pub fn diff16(bus: &mut Bus, src: u32, dst: u32) {
    let mut s = Source::new(src);
    let (size, _) = header(bus, &mut s);
    let mut out = Sink::new(dst, true);
    let mut value = 0u16;
    while out.written < size {
        value = value.wrapping_add(s.half(bus));
        out.put_half(bus, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge::Cartridge;

    const EW: u32 = 0x0200_0000;
    const IW: u32 = 0x0300_0000;
    const VRAM: u32 = 0x0600_0000;

    fn bus_with(data: &[u8]) -> Bus {
        let mut b = Bus::new(Cartridge::from_bytes(vec![0; 0x400]).unwrap(), Vec::new());
        for (i, v) in data.iter().enumerate() {
            b.write8(EW + i as u32, *v, Access::N);
        }
        b
    }

    fn read_out(b: &Bus, at: u32, len: usize) -> Vec<u8> {
        (0..len).map(|i| b.peek8(at + i as u32)).collect()
    }

    fn with_header(kind: u8, bits: u8, size: usize, body: &[u8]) -> Vec<u8> {
        let h = (size as u32) << 8 | u32::from(kind) << 4 | u32::from(bits);
        let mut v = h.to_le_bytes().to_vec();
        v.extend_from_slice(body);
        v
    }

    /// Test-only LZ77 encoder: greedy longest match, minimum disp of `min_disp + 1`.
    fn lz77_encode(data: &[u8], min_disp: usize) -> Vec<u8> {
        let mut body = Vec::new();
        let mut i = 0;
        while i < data.len() {
            let flag_at = body.len();
            body.push(0u8);
            for bit in (0..8).rev() {
                if i >= data.len() {
                    break;
                }
                let mut best = (0, 0);
                for disp in min_disp..i.min(0x1000) {
                    let start = i - disp - 1;
                    let mut len = 0;
                    while len < 18 && i + len < data.len() && data[start + len] == data[i + len] {
                        len += 1;
                    }
                    if len > best.0 {
                        best = (len, disp);
                    }
                }
                if best.0 >= 3 {
                    let (len, disp) = best;
                    body[flag_at] |= 1 << bit;
                    body.push(((len - 3) as u8) << 4 | (disp >> 8) as u8);
                    body.push(disp as u8);
                    i += len;
                } else {
                    body.push(data[i]);
                    i += 1;
                }
            }
        }
        with_header(1, 0, data.len(), &body)
    }

    fn sample() -> Vec<u8> {
        let mut v = b"abcabcabcabcXYZXYZ-hello-hello-hello".to_vec();
        v.extend((0..40).map(|i| (i * 7 % 5) as u8));
        v.resize(80, 0x42);
        v
    }

    #[test]
    fn lz77_round_trips_in_both_variants() {
        let data = sample();
        let enc = lz77_encode(&data, 1); // disp >= 1 works for the Vram variant too
        let mut b = bus_with(&enc);
        lz77(&mut b, EW, IW, false);
        assert_eq!(read_out(&b, IW, data.len()), data);
        lz77(&mut b, EW, VRAM, true);
        assert_eq!(read_out(&b, VRAM, data.len()), data);
    }

    #[test]
    fn lz77_disp_zero_works_in_wram_but_not_vram() {
        // "aaaaaa": literal 'a' then copy 5 from disp 0 (dest-1).
        let enc = with_header(1, 0, 6, &[0b0100_0000, b'a', 0x20, 0x00]);
        let mut b = bus_with(&enc);
        lz77(&mut b, EW, IW, false);
        assert_eq!(read_out(&b, IW, 6), b"aaaaaa");
        lz77(&mut b, EW, VRAM, true);
        // GBATEK: the Vram variant reads [dest-1] before the pending byte is written.
        assert_ne!(read_out(&b, VRAM, 6), b"aaaaaa");
    }

    fn rl_encode(data: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        let mut i = 0;
        while i < data.len() {
            let mut run = 1;
            while run < 130 && i + run < data.len() && data[i + run] == data[i] {
                run += 1;
            }
            if run >= 3 {
                body.push(0x80 | (run - 3) as u8);
                body.push(data[i]);
                i += run;
            } else {
                let n = (data.len() - i).min(128).min(2);
                body.push((n - 1) as u8);
                body.extend_from_slice(&data[i..i + n]);
                i += n;
            }
        }
        with_header(3, 0, data.len(), &body)
    }

    #[test]
    fn run_length_round_trips_in_both_variants() {
        let mut data = sample();
        data.extend(std::iter::repeat_n(9u8, 200));
        data.push(1);
        let enc = rl_encode(&data);
        let mut b = bus_with(&enc);
        run_length(&mut b, EW, IW, false);
        assert_eq!(read_out(&b, IW, data.len()), data);
        run_length(&mut b, EW, VRAM, true);
        assert_eq!(read_out(&b, VRAM, data.len() & !1), data[..data.len() & !1]);
    }

    #[test]
    fn huffman_decodes_gbatek_huff_example() {
        // GBATEK: "Huff" in 6 bits 10-11-0-0 with root.0 = data 'f', root.1 = a node whose
        // children are 'H' and 'u'. 8-bit symbols, 4 bytes.
        // Tree (at src+5): [root, 'f', node, 'H', 'u'] laid out as offsets require:
        // root at 5: offset 0 -> children at (5 & !1) + 2 = 6 (node0) and 7 (node1);
        // node0 is data ('f'): flag bit 7; node1 is a node at 7: offset 0 -> children at
        // (7 & !1) + 2 = 8 and 9, both data: flags bits 7 and 6.
        let tree = [0x80u8, b'f', 0xC0, b'H', b'u'];
        // Tree size byte: (tree length + 1) / 2 - 1 so that the stream is word aligned:
        // stream at src + 4 + (tsize + 1) * 2 = src + 12 -> tsize = 3; pad the tree to 7 bytes.
        let mut body = vec![3u8];
        body.extend_from_slice(&tree);
        body.resize(8, 0);
        // Bits 10 11 0 0 from bit 31 down.
        body.extend_from_slice(&0b1011_0000_0000_0000_0000_0000_0000_0000u32.to_le_bytes());
        let enc = with_header(2, 8, 4, &body);
        let mut b = bus_with(&enc);
        huffman(&mut b, EW, IW).unwrap();
        assert_eq!(read_out(&b, IW, 4), b"Huff");
        assert!(huffman(&mut bus_with(&with_header(2, 9, 4, &body)), EW, IW).is_err());
    }

    #[test]
    fn huffman_4bit_symbols_fill_words_from_bit_0() {
        // Two-leaf tree: 0 -> 0x1, 1 -> 0x2. Stream 0,1,1,0,0,0,1,1 -> nibbles 1,2,2,1,1,1,2,2.
        let mut body = vec![1u8, 0xC0, 0x1, 0x2];
        body.extend_from_slice(&0b0110_0011u32.rotate_right(8).to_le_bytes());
        let enc = with_header(2, 4, 4, &body);
        let mut b = bus_with(&enc);
        huffman(&mut b, EW, IW).unwrap();
        assert_eq!(b.peek32(IW), 0x2211_1221);
    }

    #[test]
    fn diff_filters_accumulate() {
        let enc = with_header(8, 1, 5, &[10, 1, 1, 0xFF, 5]);
        let mut b = bus_with(&enc);
        diff8(&mut b, EW, IW, false);
        assert_eq!(read_out(&b, IW, 5), [10, 11, 12, 11, 16]);
        diff8(&mut b, EW, VRAM, true);
        assert_eq!(read_out(&b, VRAM, 4), [10, 11, 12, 11]);
        let mut body = Vec::new();
        for v in [1000u16, 24, 0xFFFF] {
            body.extend_from_slice(&v.to_le_bytes());
        }
        let enc = with_header(8, 2, 6, &body);
        let mut b = bus_with(&enc);
        diff16(&mut b, EW, VRAM);
        assert_eq!(b.peek16(VRAM), 1000);
        assert_eq!(b.peek16(VRAM + 2), 1024);
        assert_eq!(b.peek16(VRAM + 4), 1023);
    }

    /// Regression (G13 robustness sweep): a garbage header claiming 16 MiB took about 0.9 s
    /// inside one step. Every service stops at 256 KiB of output and warns once.
    #[test]
    fn garbage_sizes_are_capped_at_ewram_size_and_warned_once() {
        const HUGE: usize = 0xFF_FFFF;
        /// (header type nibble, data-size bits, the service run on EWRAM -> IWRAM)
        type Case = (u8, u8, fn(&mut Bus));
        let services: [Case; 4] = [
            (1, 0, |b| lz77(b, EW, IW, false)),
            (3, 0, |b| run_length(b, EW, IW, false)),
            (8, 1, |b| diff8(b, EW, IW, false)),
            (8, 2, |b| diff16(b, EW, IW)),
        ];
        let mut b = bus_with(&[]);
        for (kind, bits, service) in services {
            for (i, v) in with_header(kind, bits, HUGE, &[]).iter().enumerate() {
                b.write8(EW + i as u32, *v, Access::N);
            }
            let start = b.cycles();
            service(&mut b);
            // Capped, the slowest service here costs about 7 cycles per output byte (RL); a
            // full 16 MiB would cost at least 2 cycles per byte (a read and a write per
            // halfword), so this bound tells the two apart.
            let spent = b.cycles() - start;
            assert!(
                spent < 16 * u64::from(HLE_MAX_OUTPUT),
                "kind {kind}: {spent} cycles"
            );
        }
        assert_eq!(b.take_warnings().len(), 1);
    }
}
