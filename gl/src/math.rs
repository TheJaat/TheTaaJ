//! The arithmetic a renderer needs, with no library under it: `core` has
//! no square root, sine or cosine (they are the C library's, or LLVM's
//! intrinsics, which a kernel-less target may not have). Accurate to a
//! few units in the last place of an f32 over the ranges drawing uses -
//! the host tests check them against the host's.

use core::ops::Mul;

/// The square root, by Newton's method from the exponent halved.
pub fn sqrt(x: f32) -> f32 {
    if !(x > 0.0) || x == f32::INFINITY {
        return if x == 0.0 || x == f32::INFINITY { x } else { f32::NAN };
    }
    // A first guess: the exponent halved, in the bits.
    let mut y = f32::from_bits((x.to_bits() >> 1) + 0x1FC0_0000);
    for _ in 0..4 {
        y = 0.5 * (y + x / y);
    }
    y
}

/// 1 / sqrt(x), for making a vector one long once a pixel (gl-2): a
/// first guess from the bits, then three Newton steps - no division,
/// where `sqrt` has four. Within 1e-6 of 1/sqrt for the lengths a
/// shader has (the host tests check it); 0 for 0 and below.
pub fn inverse_sqrt(x: f32) -> f32 {
    if !(x > 0.0) || x == f32::INFINITY {
        return 0.0;
    }
    let mut y = f32::from_bits(0x5F37_59DF - (x.to_bits() >> 1));
    for _ in 0..3 {
        y *= 1.5 - 0.5 * x * y * y;
    }
    y
}

const PI: f32 = core::f32::consts::PI;

/// The sine, the angle brought into [-pi/4, pi/4] and a polynomial.
pub fn sin(x: f32) -> f32 {
    sin_cos(x).0
}

pub fn cos(x: f32) -> f32 {
    sin_cos(x).1
}

/// Sine and cosine at once: the quarter turn found, and the two short
/// polynomials (Taylor's, to x^9 and x^8: within 4e-7 on [-pi/4, pi/4]).
pub fn sin_cos(x: f32) -> (f32, f32) {
    if !x.is_finite() {
        return (f32::NAN, f32::NAN);
    }
    // In f64, so that large angles keep their fraction.
    let turns = f64::from(x) / f64::from(PI / 2.0);
    let quarter = round(turns);
    let r = ((turns - quarter) * f64::from(PI / 2.0)) as f32;
    let r2 = r * r;
    let s = r * (1.0 - r2 / 6.0 * (1.0 - r2 / 20.0 * (1.0 - r2 / 42.0 * (1.0 - r2 / 72.0))));
    let c = 1.0 - r2 / 2.0 * (1.0 - r2 / 12.0 * (1.0 - r2 / 30.0 * (1.0 - r2 / 56.0)));
    match (quarter as i64).rem_euclid(4) {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

fn round(x: f64) -> f64 {
    let t = x as i64 as f64;
    if x - t >= 0.5 {
        t + 1.0
    } else if t - x > 0.5 {
        t - 1.0
    } else {
        t
    }
}

/// Rounds towards minus infinity, as an i32 (pixel coordinates).
// Saturating (gl-2): `x as i32` is i32::MAX for anything larger, and
// one more overflowed - a debug build panicked on a vertex at 1e30
// (render.rs's far_off_and_broken_coordinates_do_not_panic).
pub fn floor(x: f32) -> i32 {
    let t = x as i32;
    if (t as f32) > x {
        t.saturating_sub(1)
    } else {
        t
    }
}

pub fn ceil(x: f32) -> i32 {
    let t = x as i32;
    if (t as f32) < x {
        t.saturating_add(1)
    } else {
        t
    }
}

/// A 4x4 matrix, columns first - as OpenGL's are, so that a matrix from
/// a GL program's `glUniformMatrix4fv(..., GL_FALSE, m)` is the same 16
/// numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4(pub [f32; 16]);

impl Mat4 {
    pub const IDENTITY: Mat4 = Mat4([1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);

    fn at(&self, row: usize, column: usize) -> f32 {
        self.0[column * 4 + row]
    }

    pub fn translate(x: f32, y: f32, z: f32) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        m.0[12] = x;
        m.0[13] = y;
        m.0[14] = z;
        m
    }

    pub fn scale(x: f32, y: f32, z: f32) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        m.0[0] = x;
        m.0[5] = y;
        m.0[10] = z;
        m
    }

    /// A turn of `angle` radians about the x axis.
    pub fn rotate_x(angle: f32) -> Mat4 {
        let (s, c) = sin_cos(angle);
        Mat4([1.0, 0.0, 0.0, 0.0, 0.0, c, s, 0.0, 0.0, -s, c, 0.0, 0.0, 0.0, 0.0, 1.0])
    }

    pub fn rotate_y(angle: f32) -> Mat4 {
        let (s, c) = sin_cos(angle);
        Mat4([c, 0.0, -s, 0.0, 0.0, 1.0, 0.0, 0.0, s, 0.0, c, 0.0, 0.0, 0.0, 0.0, 1.0])
    }

    pub fn rotate_z(angle: f32) -> Mat4 {
        let (s, c) = sin_cos(angle);
        Mat4([c, s, 0.0, 0.0, -s, c, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0])
    }

    /// gluPerspective's: `fovy` radians top to bottom, looking down -z,
    /// depth from `near` to `far` mapped to -1..1.
    pub fn perspective(fovy: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
        let (s, c) = sin_cos(fovy / 2.0);
        let f = c / s;
        let mut m = Mat4([0.0; 16]);
        m.0[0] = f / aspect;
        m.0[5] = f;
        m.0[10] = (far + near) / (near - far);
        m.0[11] = -1.0;
        m.0[14] = 2.0 * far * near / (near - far);
        m
    }

    /// glOrtho's.
    pub fn ortho(left: f32, right: f32, bottom: f32, top: f32, near: f32, far: f32) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        m.0[0] = 2.0 / (right - left);
        m.0[5] = 2.0 / (top - bottom);
        m.0[10] = -2.0 / (far - near);
        m.0[12] = -(right + left) / (right - left);
        m.0[13] = -(top + bottom) / (top - bottom);
        m.0[14] = -(far + near) / (far - near);
        m
    }

    pub fn transform(&self, v: [f32; 4]) -> [f32; 4] {
        let mut out = [0.0; 4];
        for (row, o) in out.iter_mut().enumerate() {
            *o = self.at(row, 0) * v[0] + self.at(row, 1) * v[1] + self.at(row, 2) * v[2] + self.at(row, 3) * v[3];
        }
        out
    }

    /// A direction turned by the matrix's upper 3x3 (a normal, for a
    /// matrix with no scale in it), and made one long.
    pub fn turn(&self, v: [f32; 3]) -> [f32; 3] {
        let t = self.transform([v[0], v[1], v[2], 0.0]);
        normalise([t[0], t[1], t[2]])
    }
}

impl Mul for Mat4 {
    type Output = Mat4;
    fn mul(self, other: Mat4) -> Mat4 {
        let mut m = [0.0; 16];
        for column in 0..4 {
            for row in 0..4 {
                m[column * 4 + row] = (0..4).map(|k| self.at(row, k) * other.at(k, column)).sum();
            }
        }
        Mat4(m)
    }
}

pub fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn normalise(v: [f32; 3]) -> [f32; 3] {
    let length = sqrt(dot(v, v));
    if length > 0.0 {
        [v[0] / length, v[1] / length, v[2] / length]
    } else {
        v
    }
}
