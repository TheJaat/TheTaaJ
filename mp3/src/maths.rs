//! The little floating-point arithmetic the decoder needs that `core`
//! does not have without the standard library: sine and cosine (for the
//! transforms' tables, made once per decoder) and the cube root (for
//! |x|^(4/3), likewise a table). All in f64, so that the tables are
//! exact to f32 whatever the rounding here.

pub const PI: f64 = 3.141_592_653_589_793;

/// sin and cos of r for |r| <= pi/4, by their Taylor series (the terms
/// past x^17 are below 1e-18 there).
fn kernel(r: f64) -> (f64, f64) {
    let r2 = r * r;
    let mut s = 0.0;
    let mut c = 0.0;
    let mut term_s = r;
    let mut term_c = 1.0;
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

/// (sin x, cos x). Meant for the modest arguments of the tables (a few
/// hundred radians at most): the reduction by pi/2 is done in f64.
pub fn sincos(x: f64) -> (f64, f64) {
    const PIO2_HI: f64 = 1.570_796_326_794_896_558;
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

pub fn cos(x: f64) -> f64 {
    sincos(x).1
}

fn round(x: f64) -> f64 {
    // Exact for |x| < 2^52, which is all the tables use.
    let t = x as i64 as f64;
    if x - t >= 0.5 {
        t + 1.0
    } else if t - x >= 0.5 {
        t - 1.0
    } else {
        t
    }
}

/// The cube root of x >= 0: a first guess from the exponent bits (a
/// third of the exponent), then Newton's steps, each doubling the
/// correct digits.
pub fn cbrt(x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut y = f64::from_bits(x.to_bits() / 3 + (682u64 << 52));
    for _ in 0..6 {
        y = (2.0 * y + x / (y * y)) / 3.0;
    }
    y
}

pub fn sqrt(x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let mut y = f64::from_bits((x.to_bits() >> 1) + (511u64 << 52));
    for _ in 0..6 {
        y = 0.5 * (y + x / y);
    }
    y
}

/// 2^(n/4) for a whole number n of quarter steps, in f32: the scale of
/// requantization. Below f32's normal range it is 0 (such a value is
/// inaudible), above it is capped (only broken streams ask).
pub fn pow2_quarter(n: i32) -> f32 {
    const FRAC: [f32; 4] = [1.0, 1.189_207_1, 1.414_213_5, 1.681_792_8];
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_functions_agree_with_std() {
        for i in -2000..2000 {
            let x = i as f64 * 0.0137;
            assert!((sin(x) - x.sin()).abs() < 1e-14, "sin {x}");
            assert!((cos(x) - x.cos()).abs() < 1e-14, "cos {x}");
        }
        for i in 0..9000 {
            let x = i as f64 * 1.37;
            assert!((cbrt(x) - x.cbrt()).abs() <= 1e-13 * x.cbrt().max(1.0), "cbrt {x}");
            assert!((sqrt(x) - x.sqrt()).abs() <= 1e-13 * x.sqrt().max(1.0), "sqrt {x}");
        }
        for n in -500..200 {
            let want = 2f64.powf(n as f64 / 4.0);
            let got = pow2_quarter(n) as f64;
            if want > 1e-38 && n < 400 {
                assert!((got - want).abs() <= want * 1e-7, "2^({n}/4)");
            }
        }
    }
}
