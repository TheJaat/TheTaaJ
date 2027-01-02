//! The little of floating point's library `no_std` lacks, and the
//! affine matrices PDF draws with.

/// The largest whole number at or below `x` (finite, in i32's range;
/// anything else is clamped).
pub fn floor(x: f32) -> f32 {
    if !x.is_finite() {
        return if x.is_nan() { 0.0 } else if x > 0.0 { 2.0e9 } else { -2.0e9 };
    }
    let x = x.clamp(-2.0e9, 2.0e9);
    let t = x as i64 as f32;
    if t > x {
        t - 1.0
    } else {
        t
    }
}

pub fn ceil(x: f32) -> f32 {
    -floor(-x)
}

pub fn abs(x: f32) -> f32 {
    if x < 0.0 {
        -x
    } else {
        x
    }
}

/// The square root, by Newton's method from a bit-level first guess.
pub fn sqrt(x: f32) -> f32 {
    if x.is_nan() || x <= 0.0 {
        return 0.0;
    }
    if !x.is_finite() {
        return x;
    }
    let mut y = f32::from_bits((x.to_bits() >> 1) + 0x1fc0_0000);
    for _ in 0..4 {
        y = 0.5 * (y + x / y);
    }
    y
}

/// `x` as an i32 rounded down, clamped to `lo..=hi`.
pub fn clamp_i(x: f32, lo: i32, hi: i32) -> i32 {
    let f = floor(x);
    if f < lo as f32 {
        lo
    } else if f > hi as f32 {
        hi
    } else {
        f as i32
    }
}

/// An affine matrix [a b c d e f]: x' = a x + c y + e, y' = b x + d y + f.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix(pub [f32; 6]);

impl Matrix {
    pub const IDENTITY: Matrix = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    /// `self` then `then`: a point goes through `self` first.
    pub fn then(&self, then: &Matrix) -> Matrix {
        let [a, b, c, d, e, f] = self.0;
        let [a2, b2, c2, d2, e2, f2] = then.0;
        Matrix([a * a2 + b * c2, a * b2 + b * d2, c * a2 + d * c2, c * b2 + d * d2, e * a2 + f * c2 + e2, e * b2 + f * d2 + f2])
    }

    pub fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }

    /// A vector moved by the matrix without its translation.
    pub fn apply_vector(&self, x: f32, y: f32) -> (f32, f32) {
        let [a, b, c, d, _, _] = self.0;
        (a * x + c * y, b * x + d * y)
    }

    pub fn determinant(&self) -> f32 {
        self.0[0] * self.0[3] - self.0[1] * self.0[2]
    }

    /// None for a matrix that flattens the plane (or is not finite).
    pub fn inverse(&self) -> Option<Matrix> {
        let det = self.determinant();
        if !det.is_finite() || abs(det) < 1e-12 {
            return None;
        }
        let [a, b, c, d, e, f] = self.0;
        let m = Matrix([d / det, -b / det, -c / det, a / det, (c * f - d * e) / det, (b * e - a * f) / det]);
        m.is_finite().then_some(m)
    }

    pub fn is_finite(&self) -> bool {
        self.0.iter().all(|v| v.is_finite())
    }

    /// How much the matrix enlarges, on average: the square root of the
    /// area's scale.
    pub fn scale(&self) -> f32 {
        sqrt(abs(self.determinant()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floor_ceil_sqrt() {
        assert_eq!(floor(1.5), 1.0);
        assert_eq!(floor(-1.5), -2.0);
        assert_eq!(floor(-2.0), -2.0);
        assert_eq!(ceil(1.2), 2.0);
        assert_eq!(floor(f32::NAN), 0.0);
        assert_eq!(floor(1e30), 2.0e9);
        for x in [0.25f32, 2.0, 9.0, 1e-6, 12345.0, 3.0e30] {
            assert!((sqrt(x) - x.sqrt()).abs() <= x.sqrt() * 1e-5, "{x}");
        }
        assert_eq!(clamp_i(1e20, 0, 10), 10);
    }

    #[test]
    fn matrices() {
        let m = Matrix([2.0, 0.0, 0.0, 3.0, 5.0, 7.0]);
        let inv = m.inverse().unwrap();
        let (x, y) = inv.apply(m.apply(1.0, 1.0).0, m.apply(1.0, 1.0).1);
        assert!((x - 1.0).abs() < 1e-6 && (y - 1.0).abs() < 1e-6);
        let t = Matrix([1.0, 0.0, 0.0, 1.0, 10.0, 0.0]);
        assert_eq!(m.then(&t).apply(0.0, 0.0), (15.0, 7.0));
        assert!(Matrix([0.0; 6]).inverse().is_none());
    }
}
