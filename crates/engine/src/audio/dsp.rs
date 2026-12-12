//! Small signal-processing parts for the audio thread. Nothing here allocates after construction.

use std::f32::consts::{PI, TAU};

/// xorshift32: cheap noise that never touches the planet's deterministic streams (audio is output only).
#[derive(Clone, Copy)]
pub struct Rng(u32);

impl Rng {
    pub fn new(seed: u32) -> Rng {
        Rng(seed.max(1))
    }
    pub fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
    /// Uniform in [0, 1).
    pub fn unit(&mut self) -> f32 {
        (self.next() >> 8) as f32 / (1u32 << 24) as f32
    }
    /// Uniform in [-1, 1).
    pub fn bi(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }
    /// Unit-variance, near-Gaussian noise (sum of four uniforms).
    pub fn gauss(&mut self) -> f32 {
        (self.unit() + self.unit() + self.unit() + self.unit() - 2.0) * 1.732
    }
    /// Exponentially distributed with mean 1.
    pub fn exp(&mut self) -> f32 {
        -(1.0 - self.unit()).ln()
    }
}

/// RBJ biquad, direct form I.
#[derive(Clone, Copy, Default)]
pub struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    x: [f32; 2],
    y: [f32; 2],
}

impl Biquad {
    fn from(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Biquad {
        Biquad { b: [b0 / a0, b1 / a0, b2 / a0], a: [a1 / a0, a2 / a0], x: [0.0; 2], y: [0.0; 2] }
    }
    fn wc(f: f32, rate: f32, q: f32) -> (f32, f32) {
        let w = TAU * (f / rate).clamp(1e-5, 0.49);
        (w.cos(), w.sin() / (2.0 * q))
    }
    /// Band-pass with unit peak gain.
    pub fn bandpass(f: f32, q: f32, rate: f32) -> Biquad {
        let (c, a) = Self::wc(f, rate, q);
        Self::from(a, 0.0, -a, 1.0 + a, -2.0 * c, 1.0 - a)
    }
    pub fn lowpass(f: f32, q: f32, rate: f32) -> Biquad {
        let (c, a) = Self::wc(f, rate, q);
        Self::from((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0, 1.0 + a, -2.0 * c, 1.0 - a)
    }
    pub fn highpass(f: f32, q: f32, rate: f32) -> Biquad {
        let (c, a) = Self::wc(f, rate, q);
        Self::from((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0, 1.0 + a, -2.0 * c, 1.0 - a)
    }
    /// Change coefficients and keep the state (for slow sweeps).
    pub fn retune(&mut self, other: Biquad) {
        self.b = other.b;
        self.a = other.a;
    }
    #[inline]
    pub fn run(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [x, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

/// One-pole low-pass.
#[derive(Clone, Copy, Default)]
pub struct OnePole {
    pub k: f32,
    pub y: f32,
}

impl OnePole {
    pub fn new(f: f32, rate: f32) -> OnePole {
        OnePole { k: Self::coef(f, rate), y: 0.0 }
    }
    pub fn coef(f: f32, rate: f32) -> f32 {
        1.0 - (-TAU * f / rate).exp()
    }
    pub fn set(&mut self, f: f32, rate: f32) {
        self.k = Self::coef(f, rate);
    }
    #[inline]
    pub fn run(&mut self, x: f32) -> f32 {
        self.y += self.k * (x - self.y);
        self.y
    }
}

/// Parameter smoother with a time constant in seconds.
#[derive(Clone, Copy, Default)]
pub struct Smooth {
    pub v: f32,
    k: f32,
}

impl Smooth {
    pub fn new(tau_s: f32, rate: f32) -> Smooth {
        Smooth { v: 0.0, k: 1.0 - (-1.0 / (tau_s * rate)).exp() }
    }
    #[inline]
    pub fn to(&mut self, target: f32) -> f32 {
        self.v += self.k * (target - self.v);
        self.v
    }
}

/// A fixed delay line, power-of-two sized.
pub struct Delay {
    buf: Vec<f32>,
    mask: usize,
    w: usize,
}

impl Delay {
    pub fn new(max: usize) -> Delay {
        let n = max.next_power_of_two().max(2);
        Delay { buf: vec![0.0; n], mask: n - 1, w: 0 }
    }
    #[inline]
    pub fn push(&mut self, x: f32) {
        self.w = (self.w + 1) & self.mask;
        self.buf[self.w] = x;
    }
    /// The sample written `d` pushes ago (0 is the newest).
    #[inline]
    pub fn tap(&self, d: usize) -> f32 {
        self.buf[(self.w.wrapping_sub(d.min(self.mask))) & self.mask]
    }
    pub fn clear(&mut self) {
        self.buf.fill(0.0);
    }
}

/// Feedback delay network for the late reverberation: eight lines, a Householder mixing matrix
/// and a two-band decay per line so high frequencies die faster (Jot and Chaigne 1991).
pub struct Fdn {
    lines: Vec<Delay>,
    len: [usize; 8],
    g_low: [f32; 8],
    g_high: [f32; 8],
    lp: [OnePole; 8],
    pub rate: f32,
}

pub const FDN_MAX_S: f32 = 0.12;

impl Fdn {
    pub fn new(rate: f32) -> Fdn {
        let max = (FDN_MAX_S * rate) as usize + 4;
        let mut f = Fdn {
            lines: (0..8).map(|_| Delay::new(max)).collect(),
            len: [0; 8],
            g_low: [0.0; 8],
            g_high: [0.0; 8],
            lp: [OnePole::new(2000.0, rate); 8],
            rate,
        };
        f.set(0.03, 0.5, 0.3);
        f
    }

    /// Set the mean line delay (s) and the decay times (RT60, s) at low and high frequencies.
    pub fn set(&mut self, mean_delay_s: f32, rt_low: f32, rt_high: f32) {
        // Mutually prime-ish spreads around the mean.
        const SPREAD: [f32; 8] = [0.63, 0.71, 0.83, 0.91, 1.03, 1.17, 1.29, 1.41];
        let base = mean_delay_s.clamp(0.004, FDN_MAX_S / 1.45);
        for i in 0..8 {
            let d = ((base * SPREAD[i] * self.rate) as usize | 1).max(3);
            self.len[i] = d;
            let t = d as f32 / self.rate;
            self.g_low[i] = 10f32.powf(-3.0 * t / rt_low.max(0.01));
            self.g_high[i] = 10f32.powf(-3.0 * t / rt_high.max(0.01));
        }
    }

    pub fn clear(&mut self) {
        for l in &mut self.lines {
            l.clear();
        }
        for p in &mut self.lp {
            p.y = 0.0;
        }
    }

    /// One sample in, a stereo pair out.
    #[inline]
    pub fn run(&mut self, x: f32) -> (f32, f32) {
        let mut o = [0.0f32; 8];
        let mut sum = 0.0;
        for i in 0..8 {
            let v = self.lines[i].tap(self.len[i] - 1);
            // Split into bands with the line's own low-pass and give each band its decay.
            let lo = self.lp[i].run(v);
            o[i] = lo * self.g_low[i] + (v - lo) * self.g_high[i];
            sum += o[i];
        }
        let h = sum * (2.0 / 8.0);
        for i in 0..8 {
            self.lines[i].push(o[i] - h + x);
        }
        let l = o[0] - o[2] + o[4] - o[6] + 0.5 * (o[1] + o[5]);
        let r = o[1] - o[3] + o[5] - o[7] + 0.5 * (o[2] + o[6]);
        (l * 0.35, r * 0.35)
    }
}

/// Interaural cues for a source at azimuth `az` (radians, 0 ahead, positive to the right):
/// left and right gains (head shadow) and the interaural time difference in seconds (Woodworth).
pub fn ears(az: f32) -> (f32, f32, f32) {
    let s = az.sin();
    let gl = (0.5 * (1.0 - 0.7 * s)).sqrt();
    let gr = (0.5 * (1.0 + 0.7 * s)).sqrt();
    let a = az.rem_euclid(TAU);
    let lat = if a > PI { a - TAU } else { a };
    let lat = lat.clamp(-PI / 2.0, PI / 2.0);
    let itd = 0.0875 / 343.0 * (lat + lat.sin());
    (gl, gr, itd)
}
