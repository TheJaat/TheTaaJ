//! The few functions of floating point the decoder needs, written here
//! because `core` has none of them without `std`: a square root, 2 to a
//! power, a cosine, and rounding. libopus's float build calls the C
//! library's `sqrt`, `exp`, `cos` and `lrintf` (celt/mathops.h); these
//! are computed in `f64` and are good to well under a part in 10^9, far
//! closer than the comparison with the reference output needs (RFC 6716
//! appendix A.2 measures the error in decibels).
//!
//! None of them affects what is read from a packet - every decision the
//! bitstream depends on is integer arithmetic - only the samples.

/// The square root of `x` (0 for anything not above 0, NaN included).
pub fn sqrt(x: f32) -> f32 {
    sqrt64(f64::from(x)) as f32
}

pub fn sqrt64(x: f64) -> f64 {
    if !(x > 0.0) {
        return 0.0;
    }
    if x == f64::INFINITY {
        return x;
    }
    // A first guess from the exponent: halve it.
    let bits = x.to_bits();
    let exponent = ((bits >> 52) & 0x7ff) as i64;
    let mut y = if exponent == 0 {
        // Subnormal: scale up first.
        return sqrt64(x * 4503599627370496.0) / 67108864.0; // 2^52, 2^26
    } else {
        f64::from_bits((((exponent - 1023) / 2 + 1023) as u64) << 52)
    };
    // Newton's method doubles the correct bits each time: from one bit,
    // six steps are more than enough for 53.
    for _ in 0..7 {
        y = 0.5 * (y + x / y);
    }
    y
}

/// 2 to the power `x`.
pub fn exp2(x: f32) -> f32 {
    exp2_64(f64::from(x)) as f32
}

pub fn exp2_64(x: f64) -> f64 {
    if x != x {
        return x;
    }
    if x > 1023.0 {
        return f64::INFINITY;
    }
    if x < -1074.0 {
        return 0.0;
    }
    let n = floor(x);
    let f = x - n; // in [0, 1)
    // e^(f ln 2) by its series: f ln 2 < 0.7, so 20 terms leave an error
    // below 0.7^21 / 21!, nothing.
    let t = f * core::f64::consts::LN_2;
    let mut term = 1.0;
    let mut sum = 1.0;
    for k in 1..21 {
        term *= t / f64::from(k);
        sum += term;
    }
    scale2(sum, n as i32)
}

/// `x` times 2^`n`, by building the power of two in steps that stay
/// within the exponent's range.
fn scale2(mut x: f64, mut n: i32) -> f64 {
    while n > 1000 {
        x *= f64::from_bits(2023u64 << 52); // 2^1000
        n -= 1000;
    }
    while n < -1000 {
        x *= f64::from_bits(23u64 << 52); // 2^-1000
        n += 1000;
    }
    x * f64::from_bits(((n + 1023) as u64) << 52)
}

/// The cosine of `x` (radians).
pub fn cos64(x: f64) -> f64 {
    if !(x == x) || x.abs() > 1.0e9 {
        return 0.0;
    }
    // Reduce to [-pi, pi], then use cos(x) = -cos(x - pi) to stay within
    // [-pi/2, pi/2].
    let two_pi = 2.0 * core::f64::consts::PI;
    let mut r = x - two_pi * floor(x / two_pi + 0.5);
    let mut sign = 1.0;
    if r > core::f64::consts::FRAC_PI_2 {
        r -= core::f64::consts::PI;
        sign = -1.0;
    } else if r < -core::f64::consts::FRAC_PI_2 {
        r += core::f64::consts::PI;
        sign = -1.0;
    }
    let r2 = r * r;
    let mut term = 1.0;
    let mut sum = 1.0;
    let mut k = 0.0;
    for _ in 0..14 {
        term *= -r2 / ((k + 1.0) * (k + 2.0));
        sum += term;
        k += 2.0;
    }
    sign * sum
}

/// cos(pi x / 2), the form CELT uses (celt_cos_norm).
pub fn cos_norm(x: f32) -> f32 {
    cos64(0.5 * core::f64::consts::PI * f64::from(x)) as f32
}

/// The largest whole number not above `x` (for finite `x` of any size).
pub fn floor(x: f64) -> f64 {
    if !(x.abs() < 4503599627370496.0) {
        return x; // already whole, or not a number
    }
    let t = x as i64 as f64;
    if t > x {
        t - 1.0
    } else {
        t
    }
}

/// `x` rounded to the nearest whole number, halves to even (as `lrintf`
/// does in the default rounding mode), for |x| up to 2^22.
pub fn round_even(x: f32) -> f32 {
    const BIG: f32 = 12582912.0; // 1.5 * 2^23
    if !(x.abs() < 4194304.0) {
        return x;
    }
    (x + BIG) - BIG
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn against_std() {
        let mut x = 1.0e-6f64;
        while x < 1.0e6 {
            assert!((sqrt64(x) - x.sqrt()).abs() <= 1e-15 * x.sqrt(), "sqrt {x}");
            x *= 1.37;
        }
        let mut x = -60.0f64;
        while x < 60.0 {
            let want = x.exp2();
            assert!((exp2_64(x) - want).abs() <= 1e-14 * want, "exp2 {x}");
            assert!((cos64(x) - x.cos()).abs() <= 1e-13, "cos {x}");
            x += 0.0731;
        }
        for v in [-2.5f32, -1.5, -0.5, 0.5, 1.5, 2.5, 3.7, -3.7, 32767.5] {
            assert_eq!(round_even(v), (v as f64).round_ties_even() as f32, "{v}");
        }
        assert_eq!(floor(-0.5), -1.0);
        assert_eq!(floor(2.0), 2.0);
        assert_eq!(sqrt(0.0), 0.0);
        assert_eq!(sqrt(-1.0), 0.0);
    }
}
