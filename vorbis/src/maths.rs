//! The few functions of floating point the decoder needs, written here
//! because `core` has none of them without `std`: sine and cosine (the
//! window and the transform's twiddle factors, and floor 0), arctangent,
//! the exponential and the square root (floor 0 only), and `floor`.
//!
//! All are computed in `f64` by argument reduction and a series, good to
//! within a few units in the last place of an `f64` - far closer than
//! the samples need, which are `f32`. None of them decides anything read
//! from a packet: they only shape samples. They must not hang or panic
//! on any input (floor 0 feeds them values from the stream): NaN gives
//! NaN, and absurdly large arguments give some finite value or NaN.

use core::f64::consts::{FRAC_PI_2, FRAC_PI_4, LN_2, PI};

/// The largest integer not above `x` (for |x| < 2^52; others as they
/// are, being integers already, and NaN as NaN).
pub fn floor(x: f64) -> f64 {
    if !(x.abs() < 4_503_599_627_370_496.0) {
        return x;
    }
    let t = x as i64 as f64;
    if t > x {
        t - 1.0
    } else {
        t
    }
}

/// sin(x) and cos(x).
pub fn sin_cos(x: f64) -> (f64, f64) {
    if !x.is_finite() {
        return (f64::NAN, f64::NAN);
    }
    // Reduce to r in [-pi/4, pi/4] and a quadrant. Past 2^40 the
    // reduction has lost all precision anyway; such arguments come only
    // from hostile streams and any answer will do.
    let q = floor(x / FRAC_PI_2 + 0.5);
    let r = if q.abs() < 1.0e12 {
        // pi/2 in two parts, so x - q * pi/2 keeps its precision.
        const P1: f64 = 1.570_796_326_794_896_558;
        const P2: f64 = 6.123_233_995_736_766e-17;
        (x - q * P1) - q * P2
    } else {
        0.0
    };
    let quadrant = if q.abs() < 1.0e12 { (q as i64).rem_euclid(4) } else { 0 };
    let (s, c) = (sin_series(r), cos_series(r));
    match quadrant {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

pub fn sin(x: f64) -> f64 {
    sin_cos(x).0
}

pub fn cos(x: f64) -> f64 {
    sin_cos(x).1
}

/// The Taylor series of sine for |r| <= pi/4: the 11th term is below
/// (pi/4)^23 / 23!, about 2e-25.
fn sin_series(r: f64) -> f64 {
    let r2 = r * r;
    let mut term = r;
    let mut sum = r;
    let mut k = 1.0;
    for _ in 0..11 {
        term *= -r2 / ((k + 1.0) * (k + 2.0));
        sum += term;
        k += 2.0;
    }
    sum
}

fn cos_series(r: f64) -> f64 {
    let r2 = r * r;
    let mut term = 1.0;
    let mut sum = 1.0;
    let mut k = 0.0;
    for _ in 0..11 {
        term *= -r2 / ((k + 1.0) * (k + 2.0));
        sum += term;
        k += 2.0;
    }
    sum
}

/// The arctangent of `x`, in (-pi/2, pi/2).
pub fn atan(x: f64) -> f64 {
    if x != x {
        return x;
    }
    if x < 0.0 {
        return -atan(-x);
    }
    if x > 1.0 {
        // atan(x) = pi/2 - atan(1/x) (infinity gives pi/2).
        return FRAC_PI_2 - atan(1.0 / x);
    }
    // Now 0 <= x <= 1. Above tan(pi/8), atan(x) = pi/4 + atan((x-1)/(x+1))
    // brings the argument within 0.4143 of 0.
    const TAN_PI_8: f64 = 0.414_213_562_373_095_1;
    let (base, y) = if x > TAN_PI_8 { (FRAC_PI_4, (x - 1.0) / (x + 1.0)) } else { (0.0, x) };
    // The series y - y^3/3 + y^5/5 - ...: each term at most 0.1716 times
    // the one before; 40 terms leave less than 1e-30.
    let y2 = y * y;
    let mut power = y;
    let mut sum = 0.0;
    for k in 0..40 {
        let term = power / (2 * k + 1) as f64;
        sum += if k % 2 == 0 { term } else { -term };
        power *= y2;
    }
    base + sum
}

/// e to the power `x`.
pub fn exp(x: f64) -> f64 {
    if x != x {
        return x;
    }
    if x > 709.0 {
        return f64::INFINITY;
    }
    if x < -745.0 {
        return 0.0;
    }
    // x = k ln 2 + r with |r| <= ln2 / 2: e^x = 2^k e^r.
    let k = floor(x / LN_2 + 0.5);
    let r = x - k * LN_2;
    // e^r by its series: |r| < 0.35, 20 terms leave 0.35^21 / 21!.
    let mut term = 1.0;
    let mut sum = 1.0;
    for n in 1..21 {
        term *= r / n as f64;
        sum += term;
    }
    scale2(sum, k as i32)
}

/// `x` times 2^`k`, in steps that never leave the range of `f64` early.
fn scale2(mut x: f64, mut k: i32) -> f64 {
    while k > 1000 {
        x *= f64::from_bits(((1000 + 1023) as u64) << 52);
        k -= 1000;
    }
    while k < -1000 {
        x *= f64::from_bits(((-1000i64 + 1023) as u64) << 52);
        k += 1000;
    }
    x * f64::from_bits(((k + 1023) as u64) << 52)
}

/// The square root of `x` (NaN for negative `x` or NaN).
pub fn sqrt(x: f64) -> f64 {
    if x != x || x < 0.0 {
        return f64::NAN;
    }
    if x == 0.0 || x == f64::INFINITY {
        return x;
    }
    let bits = x.to_bits();
    let exponent = ((bits >> 52) & 0x7ff) as i64;
    if exponent == 0 {
        // Subnormal: scale up by 2^52, take the root, scale down by 2^26.
        return sqrt(x * 4_503_599_627_370_496.0) / 67_108_864.0;
    }
    // A first guess from the exponent halved, then Newton's method, which
    // doubles the correct bits each step: seven steps from one bit.
    let mut y = f64::from_bits((((exponent - 1023) / 2 + 1023) as u64) << 52);
    for _ in 0..7 {
        y = 0.5 * (y + x / y);
    }
    y
}

/// pi, for the modules that use these.
pub const PI64: f64 = PI;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn they_agree_with_the_standard_library() {
        let mut worst = 0.0f64;
        for i in -20000..20000 {
            let x = i as f64 * 0.00731;
            worst = worst.max((sin(x) - x.sin()).abs());
            worst = worst.max((cos(x) - x.cos()).abs());
            worst = worst.max((atan(x) - x.atan()).abs());
            worst = worst.max((exp(x / 100.0) - (x / 100.0).exp()).abs() / (x / 100.0).exp());
            let y = x.abs() * 37.0;
            worst = worst.max((sqrt(y) - y.sqrt()).abs() / y.sqrt().max(1e-300));
            worst = worst.max((floor(x) - x.floor()).abs());
        }
        assert!(worst < 1e-13, "worst error {worst}");
        assert!(sin(f64::NAN).is_nan() && exp(1000.0).is_infinite() && exp(-1000.0) == 0.0);
        let _ = (sin(1e300), cos(-1e300), atan(f64::INFINITY), sqrt(-1.0), exp(-744.0), sqrt(1e-310));
    }
}
