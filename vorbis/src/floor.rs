//! Floors: the spectral envelope of a channel in a packet, which the
//! residue is multiplied by (specification sections 6 and 7).
//!
//! Each floor is read from the packet first (`decode`), before any
//! residue, because whether a channel's floor is used decides whether its
//! residue is read; the curve itself is made and applied after the
//! residue is decoded and uncoupled (`apply`).
//!
//! Running out of packet while a floor is read makes that channel's
//! floor unused - its output silent - which is what the specification
//! asks (7.2.4) and what libvorbis does; the next channel then finds the
//! packet ended too.

use alloc::vec::Vec;

use crate::bits::{ilog, Bits};
use crate::codebook::Codebook;
use crate::maths;
use crate::setup::{Floor, Floor0, Floor1};

/// A channel's floor as read from a packet.
pub struct FloorData {
    pub used: bool,
    /// Floor 1: the points' values (as read, then as synthesised).
    pub y: [i32; 65],
    pub step2: [bool; 65],
    /// Floor 0: the amplitude and the coefficients.
    pub amplitude: u32,
    pub coefficients: Vec<f32>,
}

impl FloorData {
    pub fn new() -> FloorData {
        FloorData { used: false, y: [0; 65], step2: [false; 65], amplitude: 0, coefficients: Vec::new() }
    }
}

/// Reads a channel's floor from the packet.
pub fn decode(floor: &Floor, books: &[Codebook], b: &mut Bits, data: &mut FloorData, scratch: &mut [f32]) {
    data.used = match floor {
        Floor::Zero(f) => decode0(f, books, b, data, scratch).is_some(),
        Floor::One(f) => decode1(f, books, b, data).is_some(),
    };
}

/// Floor 0's packet part (section 6.2.2).
fn decode0(f: &Floor0, books: &[Codebook], b: &mut Bits, data: &mut FloorData, scratch: &mut [f32]) -> Option<()> {
    let amplitude = b.read(f.amplitude_bits)?;
    if amplitude == 0 {
        return None;
    }
    let number = b.read(ilog(f.books.len() as u32))? as usize;
    // A book number past the list: libvorbis takes the floor as unused.
    let book = &books[*f.books.get(number)?];
    data.amplitude = amplitude;
    data.coefficients.clear();
    if book.is_empty() {
        // libvorbis reads an empty book's vectors as zeros.
        data.coefficients.resize(f.order, 0.0);
        return Some(());
    }
    let mut last = 0f32;
    while data.coefficients.len() < f.order {
        let v = book.decode_vector(b, scratch)?;
        let start = data.coefficients.len();
        for &x in v.iter().take(f.order - start) {
            data.coefficients.push(x + last);
        }
        // The last value of the vector, cut or not, carries on.
        last = v.last().copied().unwrap_or(0.0) + last;
    }
    Some(())
}

/// Floor 1's packet part (section 7.2.3) and the amplitude value
/// synthesis of 7.2.4, step 1.
fn decode1(f: &Floor1, books: &[Codebook], b: &mut Bits, data: &mut FloorData) -> Option<()> {
    if !b.flag()? {
        return None;
    }
    let range = [256, 128, 86, 64][(f.multiplier - 1) as usize & 3];
    let bits = ilog(range as u32 - 1);
    let y = &mut data.y;
    y[0] = b.read(bits)? as i32;
    y[1] = b.read(bits)? as i32;
    let mut offset = 2;
    for &class in &f.partition_class {
        let cdim = f.class_dimensions[class];
        let cbits = f.class_subclasses[class];
        let csub = (1u32 << cbits) - 1;
        let mut cval = 0u32;
        if cbits > 0 {
            cval = books[f.class_masterbook[class]].decode(b)?;
        }
        for j in 0..cdim {
            let book = f.subclass_books[class][(cval & csub) as usize];
            cval >>= cbits;
            y[offset + j] = match book {
                // Entries are below 2^24: they fit.
                Some(k) => books[k].decode(b)? as i32,
                None => 0,
            };
        }
        offset += cdim;
    }
    // Step 1: each point's value from the prediction of its neighbours.
    // Values are kept to 15 bits as libvorbis keeps them, so a hostile
    // stream cannot make them grow; for a valid one they are below 256.
    let n = f.x.len();
    let step2 = &mut data.step2;
    step2[0] = true;
    step2[1] = true;
    for i in 2..n {
        let (lo, hi) = (f.low[i], f.high[i]);
        let predicted = render_point(f.x[lo], y[lo], f.x[hi], y[hi], f.x[i]);
        let val = y[i];
        let highroom = range - predicted;
        let lowroom = predicted;
        let room = 2 * highroom.min(lowroom);
        if val != 0 {
            step2[lo] = true;
            step2[hi] = true;
            step2[i] = true;
            let v = if val >= room {
                if highroom > lowroom {
                    val - lowroom
                } else {
                    -1 - (val - highroom)
                }
            } else if val & 1 != 0 {
                -((val + 1) >> 1)
            } else {
                val >> 1
            };
            y[i] = (v + predicted) & 0x7fff;
        } else {
            step2[i] = false;
            y[i] = predicted & 0x7fff;
        }
    }
    Some(())
}

/// The point at `x` on the line from (x0, y0) to (x1, y1), in integers
/// (section 9.2.6).
fn render_point(x0: i32, y0: i32, x1: i32, y1: i32, x: i32) -> i32 {
    let dy = y1 - y0;
    let adx = x1 - x0;
    let err = dy.abs() * (x - x0);
    // Positions are distinct and in order (setup checks): adx > 0.
    let off = err / adx.max(1);
    if dy < 0 {
        y0 - off
    } else {
        y0 + off
    }
}

/// Multiplies `out` (`n` values, half a block) by the floor's curve.
pub fn apply(floor: &Floor, data: &FloorData, out: &mut [f32], scratch: &mut Vec<f32>) {
    match floor {
        Floor::Zero(f) => apply0(f, data, out, scratch),
        Floor::One(f) => apply1(f, data, out),
    }
}

/// Floor 1's curve (section 7.2.4, step 2): straight lines in the dB
/// domain between the points that were coded, then the table of dB to
/// amplitude.
fn apply1(f: &Floor1, data: &FloorData, out: &mut [f32]) {
    let n = out.len() as i32;
    let m = f.multiplier;
    // libvorbis keeps the values it looks up within the table; a valid
    // stream never needs it.
    let clamp = |v: i32| v.clamp(0, 255);
    let mut lx = 0i32;
    let mut ly = clamp(data.y[f.sorted[0]] * m);
    for &i in &f.sorted[1..] {
        if data.step2[i] {
            let hy = clamp(data.y[i] * m);
            let hx = f.x[i];
            render_line(lx, ly, hx, hy, out);
            lx = hx;
            ly = hy;
        }
    }
    if lx < n {
        render_line(lx, ly, n, ly, out);
    }
}

/// Draws the line from (x0, y0) to (x1, y1), x1 not included, by
/// multiplying `out` with the amplitudes its points stand for (section
/// 9.2.7, with the multiplication of 7.2.4's last step folded in).
fn render_line(x0: i32, y0: i32, x1: i32, y1: i32, out: &mut [f32]) {
    let dy = y1 - y0;
    let adx = x1 - x0;
    if adx <= 0 {
        return;
    }
    let base = dy / adx;
    let sy = if dy < 0 { base - 1 } else { base + 1 };
    let ady = dy.abs() - base.abs() * adx;
    let mut y = y0;
    let mut err = 0;
    let end = (x1 as usize).min(out.len());
    let start = x0 as usize;
    if start >= end {
        return;
    }
    out[start] *= INVERSE_DB[y.clamp(0, 255) as usize];
    for v in &mut out[start + 1..end] {
        err += ady;
        if err >= adx {
            err -= adx;
            y += sy;
        } else {
            y += base;
        }
        *v *= INVERSE_DB[y.clamp(0, 255) as usize];
    }
}

/// Floor 0's curve (section 6.2.3): the line spectral pairs evaluated at
/// each frequency of the bark scale map.
fn apply0(f: &Floor0, data: &FloorData, out: &mut [f32], scratch: &mut Vec<f32>) {
    let n = out.len();
    let bark = |x: f64| 13.1 * maths::atan(0.00074 * x) + 2.24 * maths::atan(0.000_000_018_5 * x * x) + 0.0001 * x;
    let size = f64::from(f.bark_map_size);
    let top = bark(0.5 * f64::from(f.rate));
    // cos of each coefficient, once.
    scratch.clear();
    scratch.extend(data.coefficients.iter().map(|&c| maths::cos(f64::from(c)) as f32));
    let map = |i: usize| -> i64 {
        let v = maths::floor(bark(f64::from(f.rate) * i as f64 / (2.0 * n as f64)) * size / top);
        // NaN and anything out of range land in the map's range.
        if v >= 0.0 {
            (v.min(size - 1.0)) as i64
        } else {
            0
        }
    };
    let amplitude = f64::from(data.amplitude);
    let offset = f64::from(f.amplitude_offset);
    // amplitude_bits is below 64 (six bits), and above 32 the floor is
    // never used (the amplitude cannot be read).
    let denominator = (1u64 << f.amplitude_bits.min(63)) as f64 - 1.0;
    let order = f.order;
    let mut i = 0;
    while i < n {
        let condition = map(i);
        let omega = maths::PI64 * condition as f64 / size;
        let w = maths::cos(omega);
        let (mut p, mut q);
        if order % 2 == 1 {
            p = 1.0 - w * w;
            q = 0.25;
            for j in 0..(order - 1) / 2 {
                let c = f64::from(scratch.get(2 * j + 1).copied().unwrap_or(0.0));
                p *= 4.0 * (c - w) * (c - w);
            }
            for j in 0..(order + 1) / 2 {
                let c = f64::from(scratch.get(2 * j).copied().unwrap_or(0.0));
                q *= 4.0 * (c - w) * (c - w);
            }
        } else {
            p = (1.0 - w) / 2.0;
            q = (1.0 + w) / 2.0;
            for j in 0..order / 2 {
                let c1 = f64::from(scratch.get(2 * j + 1).copied().unwrap_or(0.0));
                let c0 = f64::from(scratch.get(2 * j).copied().unwrap_or(0.0));
                p *= 4.0 * (c1 - w) * (c1 - w);
                q *= 4.0 * (c0 - w) * (c0 - w);
            }
        }
        let value = maths::exp(0.115_129_25 * (amplitude * offset / (denominator * maths::sqrt(p + q)) - offset)) as f32;
        loop {
            out[i] *= value;
            i += 1;
            if i >= n || map(i) != condition {
                break;
            }
        }
    }
}

/// Section 10.1's table: floor 1's values (0 to 255, steps of about
/// 0.55 dB) as amplitudes. The values are the specification's, and they
/// are those libvorbis 1.3's floor1.c compiles in (checked against the
/// library's binary).
static INVERSE_DB: [f32; 256] = [
    1.0649863e-07, 1.1341951e-07, 1.2079015e-07, 1.2863978e-07, 1.3699950e-07, 1.4590250e-07,
    1.5538409e-07, 1.6548181e-07, 1.7623574e-07, 1.8768856e-07, 1.9988560e-07, 2.1287531e-07,
    2.2670913e-07, 2.4144197e-07, 2.5713223e-07, 2.7384212e-07, 2.9163792e-07, 3.1059022e-07,
    3.3077410e-07, 3.5226967e-07, 3.7516213e-07, 3.9954230e-07, 4.2550681e-07, 4.5315863e-07,
    4.8260745e-07, 5.1397001e-07, 5.4737063e-07, 5.8294188e-07, 6.2082472e-07, 6.6116939e-07,
    7.0413591e-07, 7.4989464e-07, 7.9862701e-07, 8.5052631e-07, 9.0579829e-07, 9.6466215e-07,
    1.0273513e-06, 1.0941144e-06, 1.1652161e-06, 1.2409384e-06, 1.3215816e-06, 1.4074654e-06,
    1.4989305e-06, 1.5963394e-06, 1.7000785e-06, 1.8105592e-06, 1.9282195e-06, 2.0535260e-06,
    2.1869757e-06, 2.3290977e-06, 2.4804558e-06, 2.6416496e-06, 2.8133190e-06, 2.9961443e-06,
    3.1908505e-06, 3.3982101e-06, 3.6190449e-06, 3.8542307e-06, 4.1047006e-06, 4.3714472e-06,
    4.6555283e-06, 4.9580708e-06, 5.2802739e-06, 5.6234162e-06, 5.9888571e-06, 6.3780467e-06,
    6.7925284e-06, 7.2339453e-06, 7.7040477e-06, 8.2047000e-06, 8.7378876e-06, 9.3057251e-06,
    9.9104636e-06, 1.0554501e-05, 1.1240392e-05, 1.1970856e-05, 1.2748789e-05, 1.3577278e-05,
    1.4459606e-05, 1.5399271e-05, 1.6400005e-05, 1.7465769e-05, 1.8600793e-05, 1.9809577e-05,
    2.1096914e-05, 2.2467912e-05, 2.3928002e-05, 2.5482977e-05, 2.7139005e-05, 2.8902650e-05,
    3.0780910e-05, 3.2781227e-05, 3.4911533e-05, 3.7180282e-05, 3.9596467e-05, 4.2169668e-05,
    4.4910092e-05, 4.7828602e-05, 5.0936775e-05, 5.4246932e-05, 5.7772202e-05, 6.1526567e-05,
    6.5524910e-05, 6.9783084e-05, 7.4317984e-05, 7.9147583e-05, 8.4291038e-05, 8.9768750e-05,
    9.5602423e-05, 1.0181521e-04, 1.0843174e-04, 1.1547824e-04, 1.2298267e-04, 1.3097477e-04,
    1.3948625e-04, 1.4855085e-04, 1.5820454e-04, 1.6848555e-04, 1.7943469e-04, 1.9109536e-04,
    2.0351382e-04, 2.1673930e-04, 2.3082423e-04, 2.4582449e-04, 2.6179955e-04, 2.7881275e-04,
    2.9693157e-04, 3.1622787e-04, 3.3677815e-04, 3.5866388e-04, 3.8197188e-04, 4.0679457e-04,
    4.3323037e-04, 4.6138410e-04, 4.9136748e-04, 5.2329927e-04, 5.5730622e-04, 5.9352309e-04,
    6.3209358e-04, 6.7317061e-04, 7.1691698e-04, 7.6350628e-04, 8.1312325e-04, 8.6596457e-04,
    9.2223985e-04, 9.8217221e-04, 1.0459992e-03, 1.1139743e-03, 1.1863665e-03, 1.2634633e-03,
    1.3455702e-03, 1.4330129e-03, 1.5261382e-03, 1.6253153e-03, 1.7309374e-03, 1.8434235e-03,
    1.9632196e-03, 2.0908006e-03, 2.2266726e-03, 2.3713743e-03, 2.5254795e-03, 2.6895993e-03,
    2.8643848e-03, 3.0505287e-03, 3.2487691e-03, 3.4598925e-03, 3.6847359e-03, 3.9241905e-03,
    4.1792067e-03, 4.4507948e-03, 4.7400328e-03, 5.0480668e-03, 5.3761187e-03, 5.7254890e-03,
    6.0975635e-03, 6.4938175e-03, 6.9158226e-03, 7.3652514e-03, 7.8438874e-03, 8.3536273e-03,
    8.8964924e-03, 9.4746370e-03, 1.0090352e-02, 1.0746080e-02, 1.1444421e-02, 1.2188144e-02,
    1.2980198e-02, 1.3823725e-02, 1.4722068e-02, 1.5678791e-02, 1.6697686e-02, 1.7782796e-02,
    1.8938422e-02, 2.0169148e-02, 2.1479854e-02, 2.2875736e-02, 2.4362329e-02, 2.5945531e-02,
    2.7631618e-02, 2.9427277e-02, 3.1339627e-02, 3.3376250e-02, 3.5545226e-02, 3.7855156e-02,
    4.0315200e-02, 4.2935107e-02, 4.5725275e-02, 4.8696756e-02, 5.1861349e-02, 5.5231590e-02,
    5.8820851e-02, 6.2643364e-02, 6.6714279e-02, 7.1049750e-02, 7.5666964e-02, 8.0584228e-02,
    8.5821047e-02, 9.1398180e-02, 9.7337745e-02, 1.0366330e-01, 1.1039993e-01, 1.1757434e-01,
    1.2521498e-01, 1.3335215e-01, 1.4201812e-01, 1.5124726e-01, 1.6107617e-01, 1.7154381e-01,
    1.8269168e-01, 1.9456401e-01, 2.0720787e-01, 2.2067343e-01, 2.3501402e-01, 2.5028655e-01,
    2.6655158e-01, 2.8387362e-01, 3.0232131e-01, 3.2196787e-01, 3.4289113e-01, 3.6517414e-01,
    3.8890520e-01, 4.1417846e-01, 4.4109413e-01, 4.6975890e-01, 5.0028646e-01, 5.3279793e-01,
    5.6742209e-01, 6.0429639e-01, 6.4356697e-01, 6.8538958e-01, 7.2993004e-01, 7.7736503e-01,
    8.2788259e-01, 8.8168305e-01, 9.3897980e-01, 1.0000000e+00,
];
