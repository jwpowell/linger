//! Deterministic building blocks: integer hashing, noise and a hashing digest for pinning
//! generated content (P4).

/// Mix a 64-bit value (splitmix64 finaliser).
#[inline]
pub fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Hash of a seed, a purpose tag and up to four integer coordinates.
#[inline]
pub fn hash(seed: u64, tag: u64, a: i64, b: i64, c: i64, d: i64) -> u64 {
    let mut h = mix(seed ^ tag.wrapping_mul(0xD6E8_FEB8_6659_FD93));
    for v in [a, b, c, d] {
        h = mix(h ^ (v as u64));
    }
    h
}

/// Uniform in [0, 1) with 53 random bits.
#[inline]
pub fn unit(h: u64) -> f64 {
    (h >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
}

/// Approximately standard normal: Irwin-Hall sum of four uniforms, rescaled to unit variance.
#[inline]
pub fn gauss(h: u64) -> f64 {
    let s = unit(mix(h)) + unit(mix(h ^ 1)) + unit(mix(h ^ 2)) + unit(mix(h ^ 3));
    (s - 2.0) * 1.732_050_807_568_877_2 // sqrt(3): variance of the sum is 4/12
}

#[inline]
fn smooth(t: f64) -> f64 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// cos(2π·t): reduce to a quarter turn, then a Taylor polynomial to x^14 (error under 1e-9 on
/// [0, π/2]).
pub fn cos_turn(t: f64) -> f64 {
    let r = (t - (t + 0.5).floor()).abs(); // [0, 0.5]
    let (r, sign) = if r > 0.25 { (0.5 - r, -1.0) } else { (r, 1.0) };
    let x = r * core::f64::consts::TAU;
    let x2 = x * x;
    // Horner form of 1 - x²/2! + x⁴/4! - ... - x¹⁴/14!.
    let mut c = -1.0 / 87_178_291_200.0;
    for k in [1.0 / 479_001_600.0, -1.0 / 3_628_800.0, 1.0 / 40_320.0, -1.0 / 720.0, 1.0 / 24.0, -0.5, 1.0] {
        c = c * x2 + k;
    }
    sign * c
}

/// sin(2π·t), as cos_turn a quarter turn back.
pub fn sin_turn(t: f64) -> f64 {
    cos_turn(t - 0.25)
}

/// Value noise in 3D on the integer lattice, in [-1, 1].
pub fn value3(seed: u64, tag: u64, p: [f64; 3]) -> f64 {
    let f = [p[0].floor(), p[1].floor(), p[2].floor()];
    let i = [f[0] as i64, f[1] as i64, f[2] as i64];
    let t = [smooth(p[0] - f[0]), smooth(p[1] - f[1]), smooth(p[2] - f[2])];
    let v = |dx: i64, dy: i64, dz: i64| unit(hash(seed, tag, i[0] + dx, i[1] + dy, i[2] + dz, 0)) * 2.0 - 1.0;
    let x00 = lerp(v(0, 0, 0), v(1, 0, 0), t[0]);
    let x10 = lerp(v(0, 1, 0), v(1, 1, 0), t[0]);
    let x01 = lerp(v(0, 0, 1), v(1, 0, 1), t[0]);
    let x11 = lerp(v(0, 1, 1), v(1, 1, 1), t[0]);
    lerp(lerp(x00, x10, t[1]), lerp(x01, x11, t[1]), t[2])
}

/// Gradient (Perlin) noise in 3D on the integer lattice, the twelve cube-edge gradients chosen by
/// hash; about [-1, 1], standard deviation about 0.27. Band-limited: almost all its energy lies at
/// wavelengths of one to four lattice steps, unlike value noise's blocky low end.
pub fn grad3(seed: u64, tag: u64, p: [f64; 3]) -> f64 {
    const G: [[f64; 3]; 12] = [
        [1.0, 1.0, 0.0],
        [-1.0, 1.0, 0.0],
        [1.0, -1.0, 0.0],
        [-1.0, -1.0, 0.0],
        [1.0, 0.0, 1.0],
        [-1.0, 0.0, 1.0],
        [1.0, 0.0, -1.0],
        [-1.0, 0.0, -1.0],
        [0.0, 1.0, 1.0],
        [0.0, -1.0, 1.0],
        [0.0, 1.0, -1.0],
        [0.0, -1.0, -1.0],
    ];
    // floor without a library call (the baseline x86-64 target has no rounding instruction).
    let fl = |x: f64| {
        let t = x as i64;
        if (t as f64) > x { t - 1 } else { t }
    };
    let i = [fl(p[0]), fl(p[1]), fl(p[2])];
    let r = [p[0] - i[0] as f64, p[1] - i[1] as f64, p[2] - i[2] as f64];
    let t = [smooth(r[0]), smooth(r[1]), smooth(r[2])];
    // One mix per corner: the lattice coordinates folded in with odd multipliers first. The
    // gradient index by multiply-shift, uniform over the twelve without a division.
    let h0 = mix(seed ^ tag.wrapping_mul(0xD6E8_FEB8_6659_FD93));
    let k = |a: i64, m: u64| (a as u64).wrapping_mul(m);
    let v = |dx: i64, dy: i64, dz: i64| {
        let h = mix(h0
            ^ k(i[0] + dx, 0x9E37_79B9_7F4A_7C15)
            ^ k(i[1] + dy, 0xC2B2_AE3D_27D4_EB4F)
            ^ k(i[2] + dz, 0x1656_67B1_9E37_79F9));
        let g = G[(((h >> 32) * 12) >> 32) as usize];
        g[0] * (r[0] - dx as f64) + g[1] * (r[1] - dy as f64) + g[2] * (r[2] - dz as f64)
    };
    let x00 = lerp(v(0, 0, 0), v(1, 0, 0), t[0]);
    let x10 = lerp(v(0, 1, 0), v(1, 1, 0), t[0]);
    let x01 = lerp(v(0, 0, 1), v(1, 0, 1), t[0]);
    let x11 = lerp(v(0, 1, 1), v(1, 1, 1), t[0]);
    lerp(lerp(x00, x10, t[1]), lerp(x01, x11, t[1]), t[2])
}

/// Fractal sum of value noise: `octaves` octaves from frequency `freq`, gain 0.5, lacunarity 2.
pub fn fbm3(seed: u64, tag: u64, p: [f64; 3], freq: f64, octaves: u32) -> f64 {
    let (mut sum, mut amp, mut f, mut norm) = (0.0, 1.0, freq, 0.0);
    for o in 0..octaves {
        sum += amp * value3(seed, tag.wrapping_add(o as u64 * 7919), [p[0] * f, p[1] * f, p[2] * f]);
        norm += amp;
        amp *= 0.5;
        f *= 2.0;
    }
    sum / norm
}

pub fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub fn norm(a: [f64; 3]) -> [f64; 3] {
    let l = dot(a, a).sqrt();
    if l > 0.0 { scale(a, 1.0 / l) } else { a }
}

/// A random unit vector (rejection sampling in the cube, so no trigonometry).
pub fn random_dir(seed: u64, tag: u64, i: i64) -> [f64; 3] {
    let mut k = 0;
    loop {
        let h = |c| unit(hash(seed, tag, i, k, c, 0)) * 2.0 - 1.0;
        let v = [h(0), h(1), h(2)];
        let l2 = dot(v, v);
        if l2 > 1e-4 && l2 <= 1.0 {
            return scale(v, 1.0 / l2.sqrt());
        }
        k += 1;
    }
}

/// Fractal gradient noise on the sphere, for fields over directions: `octaves` octaves of
/// `grad3` from frequency `freq` (cycles per unit of direction), gain 0.5, lacunarity 2, each
/// octave's lattice turned by its own rotation so none lines up with the axes or another octave.
/// Scaled to the spread of `fbm3` with the same octaves (standard deviation about 0.3).
/// Value noise's lattice is axis-aligned, and at planet scale its cells read as straight valleys
/// and rectangles in the relief (M2.5 rung 1).
pub fn fbm_sphere(seed: u64, tag: u64, d: [f64; 3], freq: f64, octaves: u32) -> f64 {
    FbmSphere::new(seed, tag, freq, octaves).at(d)
}

/// `fbm_sphere` with its octaves' rotations worked out once, for a field sampled many times.
pub struct FbmSphere {
    seed: u64,
    octaves: Vec<(u64, [[f64; 3]; 3], f64, f64)>,
    nrm: f64,
}

impl FbmSphere {
    pub fn new(seed: u64, tag: u64, freq: f64, octaves: u32) -> Self {
        let (mut amp, mut f, mut nrm) = (1.0, freq, 0.0);
        let mut out = Vec::with_capacity(octaves as usize);
        for o in 0..octaves {
            let t = tag.wrapping_add(o as u64 * 7919);
            let a = random_dir(seed, t, 0);
            let b = norm(cross(a, random_dir(seed, t, 1)));
            let c = cross(a, b);
            out.push((t, [a, b, c], f, amp));
            nrm += amp;
            amp *= 0.5;
            f *= 2.0;
        }
        Self { seed, octaves: out, nrm }
    }

    pub fn at(&self, d: [f64; 3]) -> f64 {
        let mut sum = 0.0;
        for &(t, [a, b, c], f, amp) in &self.octaves {
            sum += amp * grad3(self.seed, t, [dot(d, a) * f, dot(d, b) * f, dot(d, c) * f]);
        }
        sum / self.nrm * FBM_SPHERE_GAIN
    }
}

/// `fbm_sphere`'s gain: fbm3's spread over grad3's (tests below).
const FBM_SPHERE_GAIN: f64 = 1.5;

/// Bit-exact hasher for verification (same algorithm as the engine's StableHasher).
#[derive(Clone)]
pub struct Hasher(u64);

impl Default for Hasher {
    fn default() -> Self {
        Self(0x243F_6A88_85A3_08D3)
    }
}

impl Hasher {
    pub fn u64(&mut self, w: u64) {
        self.0 = (self.0 ^ w).rotate_left(23).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }
    pub fn f64(&mut self, v: f64) {
        self.u64(v.to_bits());
    }
    pub fn f64s(&mut self, v: &[f64]) {
        for x in v {
            self.f64(*x);
        }
    }
    pub fn finish(&self) -> u64 {
        let mut x = self.0;
        x ^= x >> 33;
        x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
        x ^= x >> 33;
        x = x.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
        x ^ (x >> 33)
    }
    pub fn hex(&self) -> String {
        format!("{:016x}", self.finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fbm_sphere_has_the_spread_of_fbm3() {
        for oct in [4u32, 6] {
            let (mut a, mut b, n) = (0.0, 0.0, 100_000);
            for i in 0..n {
                let d = random_dir(5, 77, i);
                a += fbm3(9, 3, d, 3.0, oct).powi(2);
                b += fbm_sphere(9, 3, d, 3.0, oct).powi(2);
            }
            let r = (b / a).sqrt();
            assert!((0.95..1.05).contains(&r), "{oct} octaves: fbm_sphere / fbm3 spread {r}");
        }
    }

    #[test]
    fn grad3_has_its_stated_spread() {
        let (mut s, mut s2, n) = (0.0, 0.0, 1_000_000);
        for k in 0..n {
            let h = |c| unit(hash(9, 1, k, c, 0, 0)) * 1000.0;
            let v = grad3(3, 7, [h(0), h(1), h(2)]);
            s += v;
            s2 += v * v;
        }
        let sd = (s2 / n as f64 - (s / n as f64).powi(2)).sqrt();
        assert!((sd - 0.27).abs() < 0.01, "grad3 standard deviation {sd}");
    }

    #[test]
    fn gauss_has_unit_variance() {
        let n = 200_000;
        let (mut s, mut s2) = (0.0, 0.0);
        for i in 0..n {
            let g = gauss(hash(1, 2, i, 0, 0, 0));
            s += g;
            s2 += g * g;
        }
        let mean = s / n as f64;
        let var = s2 / n as f64 - mean * mean;
        assert!(mean.abs() < 0.01, "{mean}");
        assert!((var - 1.0).abs() < 0.02, "{var}");
    }

    #[test]
    fn noise_is_bounded_and_continuous() {
        for i in 0..1000 {
            let p = [i as f64 * 0.137, i as f64 * -0.071, i as f64 * 0.013];
            let a = value3(5, 1, p);
            let b = value3(5, 1, [p[0] + 1e-7, p[1], p[2]]);
            assert!((-1.0..=1.0).contains(&a));
            assert!((a - b).abs() < 1e-5);
        }
    }

    #[test]
    fn cos_turn_matches_cos() {
        for i in -2000..2000 {
            let t = i as f64 * 0.00137 + 0.3;
            assert!((cos_turn(t) - (t * core::f64::consts::TAU).cos()).abs() < 1e-9, "{t}");
            assert!((sin_turn(t) - (t * core::f64::consts::TAU).sin()).abs() < 1e-9, "{t}");
        }
    }
}
