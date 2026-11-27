//! Pure arithmetic behind the BIOS maths and rotation/scaling services (GBATEK "BIOS
//! Arithmetic Functions", "BIOS Rotation/Scaling Functions"). No floating point at run time, so
//! the results are identical on every host.

/// Results of SWI 06h Div (GBATEK): r0 = quotient, r1 = remainder, r3 = |quotient|.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DivResult {
    pub quotient: u32,
    pub remainder: u32,
    pub abs_quotient: u32,
    /// The denominator was zero (hardware: "usually gets caught in an endless loop").
    pub by_zero: bool,
}

/// Signed division as the BIOS returns it. The quotient truncates toward zero and the remainder
/// takes the sign of the numerator (GBATEK's example: -1234 / 10 = -123, -4, +123).
/// `i32::MIN / -1` wraps (the BIOS divides in software; the wrapped values are unverified).
/// Division by zero loops forever on hardware; we return r0 = -1 if the numerator is negative,
/// else 1, r1 = numerator, r3 = 1, and the caller warns once (unverified: a choice that keeps
/// the game running instead of hanging).
pub fn div(num: i32, den: i32) -> DivResult {
    if den == 0 {
        let q: i32 = if num < 0 { -1 } else { 1 };
        return DivResult {
            quotient: q as u32,
            remainder: num as u32,
            abs_quotient: 1,
            by_zero: true,
        };
    }
    let q = num.wrapping_div(den);
    DivResult {
        quotient: q as u32,
        remainder: num.wrapping_rem(den) as u32,
        abs_quotient: q.unsigned_abs(),
        by_zero: false,
    }
}

/// SWI 08h Sqrt: the integer square root, rounded down (GBATEK: Sqrt(2) = 1).
pub fn sqrt(n: u32) -> u32 {
    // Bit-by-bit method: exact, no floating point.
    let mut rem = n;
    let mut root = 0u32;
    let mut bit = 1u32 << 30;
    while bit > rem {
        bit >>= 2;
    }
    while bit != 0 {
        if rem >= root + bit {
            rem -= root + bit;
            root = (root >> 1) + bit;
        } else {
            root >>= 1;
        }
        bit >>= 2;
    }
    root
}

/// atan(2^-i) in 1/256 units of the BIOS angle (0x10000 = a full turn), for the CORDIC below.
/// Computed as round(atan(2^-i) / 2pi * 65536 * 256); a unit test checks them.
const CORDIC_ANGLES: [i64; 24] = [
    2097152, 1238021, 654136, 332050, 166669, 83416, 41718, 20860, 10430, 5215, 2608, 1304, 652,
    326, 163, 81, 41, 20, 10, 5, 3, 1, 1, 0,
];
/// Fraction bits of `CORDIC_ANGLES`.
const CORDIC_ANGLE_FRACTION: u32 = 8;
/// Half a turn in BIOS angle units.
const HALF_TURN: i64 = 0x8000;

/// atan2(y, x) in BIOS angle units (0x10000 = 2pi), in (-0x8000, 0x8000], by CORDIC vectoring
/// with integers only. Our own routine: the real BIOS uses an undocumented approximation, so
/// results may differ from hardware in the last bits (unverified; GBATEK itself notes the
/// BIOS's poor accuracy outside +-pi/4).
fn atan2_units(y: i32, x: i32) -> i64 {
    if x == 0 && y == 0 {
        return 0;
    }
    let (mut x, mut y) = (i64::from(x) << 16, i64::from(y) << 16);
    let mut z: i64 = 0;
    // Rotate into the right half-plane first: CORDIC converges for |angle| < ~99 degrees.
    if x < 0 {
        z = if y >= 0 {
            HALF_TURN << CORDIC_ANGLE_FRACTION
        } else {
            -HALF_TURN << CORDIC_ANGLE_FRACTION
        };
        x = -x;
        y = -y;
    }
    for (i, angle) in CORDIC_ANGLES.iter().enumerate() {
        let (dx, dy) = (y >> i, x >> i);
        if y > 0 {
            x += dx;
            y -= dy;
            z += angle;
        } else {
            x -= dx;
            y += dy;
            z -= angle;
        }
    }
    // Round to whole units.
    (z + (1 << (CORDIC_ANGLE_FRACTION - 1))) >> CORDIC_ANGLE_FRACTION
}

/// SWI 09h ArcTan: r0 = tan as 1.1.14 fixed point; returns the angle in -pi/2..pi/2 as the
/// 16-bit range C000h-4000h (GBATEK). We return the 16-bit value zero-extended (unverified).
pub fn arctan(tan: u32) -> u32 {
    let t = i32::from(tan as u16 as i16);
    (atan2_units(t, 1 << 14) as u32) & 0xFFFF
}

/// SWI 0Ah ArcTan2: r0 = X, r1 = Y (1.1.14 each); returns 0000h-FFFFh for 0 <= theta < 2pi.
pub fn arctan2(x: u32, y: u32) -> u32 {
    let (x, y) = (i32::from(x as u16 as i16), i32::from(y as u16 as i16));
    (atan2_units(y, x) as u32) & 0xFFFF
}

/// A quarter of a sine wave, Q14 (16384 = 1.0), 64 steps per quarter turn:
/// round(sin(2pi k / 256) * 16384), k = 0..=64. Our own table (a unit test recomputes it);
/// the affine functions use 256 steps per turn because the BIOS uses only the upper 8 bits of
/// the angle (GBATEK).
const QUARTER_SINE: [i32; 65] = [
    0, 402, 804, 1205, 1606, 2006, 2404, 2801, 3196, 3590, 3981, 4370, 4756, 5139, 5520, 5897,
    6270, 6639, 7005, 7366, 7723, 8076, 8423, 8765, 9102, 9434, 9760, 10080, 10394, 10702, 11003,
    11297, 11585, 11866, 12140, 12406, 12665, 12916, 13160, 13395, 13623, 13842, 14053, 14256,
    14449, 14635, 14811, 14978, 15137, 15286, 15426, 15557, 15679, 15791, 15893, 15986, 16069,
    16143, 16207, 16261, 16305, 16340, 16364, 16379, 16384,
];

/// sin(2pi k / 256) in Q14.
pub fn sin256(k: u32) -> i32 {
    let i = (k & 63) as usize;
    match (k >> 6) & 3 {
        0 => QUARTER_SINE[i],
        1 => QUARTER_SINE[64 - i],
        2 => -QUARTER_SINE[i],
        _ => -QUARTER_SINE[64 - i],
    }
}

pub fn cos256(k: u32) -> i32 {
    sin256(k.wrapping_add(64))
}

/// The 2x2 matrix PA, PB, PC, PD (8.8 fixed point) for scale (8.8) and angle (0-FFFFh, only
/// the upper 8 bits used). Formulas follow the hardware's affine definition (GBATEK "LCD I/O
/// BG Rotation/Scaling"): PA = sx cos, PB = -sx sin, PC = sy sin, PD = sy cos. The exact BIOS
/// rounding is unverified (arithmetic shift, i.e. rounding down, here).
pub fn affine_matrix(sx: i16, sy: i16, angle: u16) -> [i16; 4] {
    let a = u32::from(angle >> 8);
    let (s, c) = (sin256(a), cos256(a));
    let (sx, sy) = (i32::from(sx), i32::from(sy));
    [
        ((sx * c) >> 14) as i16,
        (-((sx * s) >> 14)) as i16,
        ((sy * s) >> 14) as i16,
        ((sy * c) >> 14) as i16,
    ]
}

/// BgAffineSet's start point: texture centre (cx, cy, 8-bit fraction) minus the matrix applied
/// to the display centre (dx, dy, integers): the reference point BG2X/BG2Y.
pub fn affine_start(m: [i16; 4], cx: i32, cy: i32, dx: i16, dy: i16) -> (i32, i32) {
    let (pa, pb, pc, pd) = (
        i32::from(m[0]),
        i32::from(m[1]),
        i32::from(m[2]),
        i32::from(m[3]),
    );
    let (dx, dy) = (i32::from(dx), i32::from(dy));
    (
        cx.wrapping_sub(pa * dx + pb * dy),
        cy.wrapping_sub(pc * dx + pd * dy),
    )
}

/// 2^(-2^-i) in Q32 for i = 1..=16: multiplying the ones selected by the bits of a fraction
/// gives 2^-fraction without floating point. Computed as round(2^(-2^-i) * 2^32).
const POW2_NEG_FRACTION: [u64; 16] = [
    0xb504f334, 0xd744fccb, 0xeac0c6e8, 0xf5257d15, 0xfa83b2db, 0xfd3e0c0d, 0xfe9e115c, 0xff4ecb59,
    0xffa75652, 0xffd3a752, 0xffe9d2b3, 0xfff4e91c, 0xfffa747f, 0xfffd3a3b, 0xfffe9d1d, 0xffff4e8e,
];

/// SWI 1Fh MidiKey2Freq: `freq / 2^((180 - key - fine/256) / 12)`, where `freq` is the
/// WaveData's frequency word. GBATEK does not give the formula; this is the reference
/// emulators' behaviour (unverified), computed in fixed point.
pub fn midi_key_to_freq(freq: u32, key: u8, fine: u8) -> u32 {
    // Exponent in 1/256 semitones; 12 * 256 of them make an octave.
    const OCTAVE: i64 = 12 * 256;
    let e = 180 * 256 - i64::from(key) * 256 - i64::from(fine);
    let octaves = e.div_euclid(OCTAVE);
    let frac = e.rem_euclid(OCTAVE); // 0..OCTAVE: the fractional octave is frac / OCTAVE
                                     // frac / OCTAVE as a 16-bit binary fraction.
    let frac16 = ((frac << 16) / OCTAVE) as u32;
    let mut factor: u64 = 1 << 32;
    for (i, step) in POW2_NEG_FRACTION.iter().enumerate() {
        if frac16 & (0x8000 >> i) != 0 {
            factor = (factor * step) >> 32;
        }
    }
    let scaled = (u64::from(freq) * factor) >> 32;
    let value = if octaves >= 0 {
        scaled >> octaves.min(63)
    } else {
        scaled << (-octaves).min(31)
    };
    value.min(u64::from(u32::MAX)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    #[test]
    fn div_follows_gbatek_example_and_edges() {
        let r = div(-1234, 10);
        assert_eq!(r.quotient as i32, -123);
        assert_eq!(r.remainder as i32, -4);
        assert_eq!(r.abs_quotient, 123);
        let r = div(1234, -10);
        assert_eq!((r.quotient as i32, r.remainder as i32), (-123, 4));
        assert_eq!(div(0, 7).quotient, 0);
        let r = div(i32::MIN, -1);
        assert_eq!(
            (r.quotient, r.remainder, r.abs_quotient),
            (0x8000_0000, 0, 0x8000_0000)
        );
        let r = div(-5, 0);
        assert!(r.by_zero);
        assert_eq!(
            (r.quotient as i32, r.remainder as i32, r.abs_quotient),
            (-1, -5, 1)
        );
        assert_eq!(div(5, 0).quotient, 1);
    }

    #[test]
    fn sqrt_rounds_down_everywhere_we_look() {
        for n in (0..200_000u32).chain([u32::MAX, u32::MAX - 1, 1 << 30, (1 << 30) - 1]) {
            let r = u64::from(sqrt(n));
            assert!(
                r * r <= u64::from(n) && (r + 1) * (r + 1) > u64::from(n),
                "{n}"
            );
        }
        assert_eq!(sqrt(2), 1);
        assert_eq!(sqrt(u32::MAX), 65535);
        // GBATEK: Sqrt(2 shl 30) = 1.41421 shl 15.
        assert_eq!(sqrt(2 << 30), 46340);
        let mut n: u32 = 1;
        for _ in 0..1000 {
            n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let r = u64::from(sqrt(n));
            assert!(
                r * r <= u64::from(n) && (r + 1) * (r + 1) > u64::from(n),
                "{n}"
            );
        }
    }

    fn units(radians: f64) -> f64 {
        radians / (2.0 * PI) * 65536.0
    }

    #[test]
    fn cordic_angle_table_matches_its_definition() {
        for (i, a) in CORDIC_ANGLES.iter().enumerate() {
            let want = (units((2f64).powi(-(i as i32)).atan()) * 256.0).round() as i64;
            assert_eq!(*a, want, "entry {i}");
        }
    }

    #[test]
    fn arctan_is_close_to_atan_over_the_whole_input_range() {
        for t in (-0x8000i32..0x8000).step_by(7) {
            let got = arctan(t as u32) as u16 as i16 as f64;
            let want = units((f64::from(t) / 16384.0).atan());
            assert!((got - want).abs() <= 2.0, "tan {t:#x}: {got} vs {want}");
        }
        assert_eq!(arctan(0), 0);
        assert_eq!(arctan(0x4000), 0x2000, "atan(1) = pi/4");
        assert_eq!(arctan(0xC000), 0xE000, "atan(-1) = -pi/4 (16-bit)");
    }

    #[test]
    fn arctan2_covers_all_quadrants() {
        let one = 0x4000u32;
        let minus = 0xC000u32;
        assert_eq!(arctan2(one, 0), 0);
        assert_eq!(arctan2(0, one), 0x4000);
        assert_eq!(arctan2(minus, 0), 0x8000);
        assert_eq!(arctan2(0, minus), 0xC000);
        assert_eq!(arctan2(one, one), 0x2000);
        assert_eq!(arctan2(minus, minus), 0xA000);
        assert_eq!(arctan2(0, 0), 0);
        for k in 0..256 {
            let th = 2.0 * PI * f64::from(k) / 256.0;
            let (x, y) = ((th.cos() * 8000.0) as i32, (th.sin() * 8000.0) as i32);
            let got = f64::from(arctan2(x as u32 & 0xFFFF, y as u32 & 0xFFFF));
            let want = units(f64::from(y).atan2(f64::from(x))).rem_euclid(65536.0);
            let diff = (got - want).abs().min(65536.0 - (got - want).abs());
            assert!(diff <= 2.0, "angle step {k}: {got} vs {want}");
        }
    }

    #[test]
    fn sine_table_matches_its_definition() {
        for k in 0..256u32 {
            let want = ((2.0 * PI * f64::from(k) / 256.0).sin() * 16384.0).round() as i32;
            assert_eq!(sin256(k), want, "entry {k}");
        }
        assert_eq!(cos256(0), 16384);
        assert_eq!(cos256(128), -16384);
    }

    #[test]
    fn affine_identity_rotation_and_start_point() {
        assert_eq!(affine_matrix(0x100, 0x100, 0), [0x100, 0, 0, 0x100]);
        // 90 degrees (angle 0x4000): PA = 0, PB = -1, PC = 1, PD = 0.
        assert_eq!(affine_matrix(0x100, 0x100, 0x4000), [0, -0x100, 0x100, 0]);
        // Half size (scale 2.0 in texture space), lower angle byte ignored.
        assert_eq!(affine_matrix(0x200, 0x200, 0x00FF), [0x200, 0, 0, 0x200]);
        // Identity: start = centre - display centre.
        let m = affine_matrix(0x100, 0x100, 0);
        assert_eq!(
            affine_start(m, 64 << 8, 32 << 8, 120, 80),
            ((64 - 120) << 8, (32 - 80) << 8)
        );
    }

    #[test]
    fn midi_key_to_freq_octaves_and_fraction() {
        let f = 0x1000_0000u32;
        // key 180: factor 1. Each 12 keys below halve the value, each 12 above double it.
        assert_eq!(midi_key_to_freq(f, 180, 0), f);
        assert_eq!(midi_key_to_freq(f, 168, 0), f >> 1);
        assert_eq!(midi_key_to_freq(f >> 1, 192, 0), f);
        for (key, fine) in [(60u8, 0u8), (69, 128), (100, 255), (0, 0), (255, 255)] {
            let want =
                f64::from(f) / 2f64.powf((180.0 - f64::from(key) - f64::from(fine) / 256.0) / 12.0);
            let got = f64::from(midi_key_to_freq(f, key, fine));
            assert!(
                (got - want.min(f64::from(u32::MAX))).abs() <= want * 1e-4 + 2.0,
                "{key} {fine}: {got} vs {want}"
            );
        }
    }
}
