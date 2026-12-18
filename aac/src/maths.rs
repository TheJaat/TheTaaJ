//! The little floating-point arithmetic step 2 needs that `core` lacks
//! without the standard library: sine and cosine (the transform's and
//! the windows' tables, made once; TNS's few coefficients a frame), the
//! square root (KBD's window, made once; a noise band's energy), the
//! zeroth Bessel function (KBD's window), and 2^(n/4) (the noise and
//! intensity scales). The same methods as `mp3`'s maths, in f64, so the
//! tables are exact to f32 whatever the rounding here.

pub const PI: f64 = core::f64::consts::PI;

/// sin and cos of r for |r| <= pi/4, by their Taylor series (the terms
/// past x^19 are below 1e-18 there).
fn kernel(r: f64) -> (f64, f64) {
    let r2 = r * r;
    let (mut s, mut c) = (0.0, 0.0);
    let (mut term_s, mut term_c) = (r, 1.0);
    let mut n = 0.0;
    for _ in 0..10 {
        s += term_s;
        c += term_c;
        term_s *= -r2 / ((n + 2.0) * (n + 3.0));
        term_c *= -r2 / ((n + 1.0) * (n + 2.0));
        n += 2.0;
    }
    (s, c)
}

/// (sin x, cos x), for the modest arguments of the tables and of TNS
/// (|x| of a few thousand at most): reduced by pi/2 in f64.
pub fn sincos(x: f64) -> (f64, f64) {
    // pi/2 as the f64 nearest it, then the part it misses.
    const PIO2_HI: f64 = core::f64::consts::FRAC_PI_2;
    const PIO2_LO: f64 = 6.123_233_995_736_766e-17;
    let q = round(x / PIO2_HI);
    let r = (x - q * PIO2_HI) - q * PIO2_LO;
    let (s, c) = kernel(r);
    match (q as i64).rem_euclid(4) {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

pub fn sin(x: f64) -> f64 {
    sincos(x).0
}


fn round(x: f64) -> f64 {
    // Exact for |x| < 2^52, all the arguments here.
    let t = x as i64 as f64;
    if x - t >= 0.5 {
        t + 1.0
    } else if t - x >= 0.5 {
        t - 1.0
    } else {
        t
    }
}

/// The square root of x >= 0 (0 for anything else, NaN included): a
/// first guess from the exponent bits, then Newton's steps.
pub fn sqrt(x: f64) -> f64 {
    if x.is_nan() || x <= 0.0 {
        return 0.0;
    }
    if x == f64::INFINITY {
        return x;
    }
    let mut y = f64::from_bits((x.to_bits() >> 1) + (511u64 << 52));
    for _ in 0..7 {
        y = 0.5 * (y + x / y);
    }
    y
}

/// The modified Bessel function of the first kind, order zero, by its
/// series sum ((x/2)^k / k!)^2 - for KBD's window, x <= 6 pi, where 60
/// terms leave the rest far below f64's precision.
pub fn bessel_i0(x: f64) -> f64 {
    let half = x / 2.0;
    let (mut sum, mut term) = (1.0, 1.0);
    for k in 1..60 {
        term *= half / f64::from(k);
        let add = term * term;
        sum += add;
        if add < sum * 1e-20 {
            break;
        }
    }
    sum
}

/// 2^(n/4) for a whole number n of quarter steps, in f32: the noise
/// bands' energies and the intensity bands' scales. Below f32's normal
/// range it is 0 (inaudible), above 2^100 it is capped - only a broken
/// stream asks for either, and neither may become an infinity that the
/// filterbank would spread over a whole frame.
pub fn pow2_quarter(n: i32) -> f32 {
    const FRAC: [f32; 4] = [1.0, 1.189_207_1, core::f32::consts::SQRT_2, 1.681_792_8];
    let whole = n.div_euclid(4);
    let frac = FRAC[n.rem_euclid(4) as usize];
    if whole < -126 {
        0.0
    } else if whole > 100 {
        f32::from_bits(((100 + 127) as u32) << 23) * frac
    } else {
        f32::from_bits(((whole + 127) as u32) << 23) * frac
    }
}
