//! The audio thread's synthesizer and mixer. Every source is synthesized from its physical drivers:
//! the foot's loading of the ground, the wind at the ear and at each crown, the saltation flux, the
//! bubbles in moving water. Signals are carried in pascals and turned into output samples only at
//! the end, by the calibration `full_scale_pa` (the sound counterpart of S10). Nothing allocates in
//! `render` after construction.

use std::f32::consts::TAU;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use super::acoustics::{Acoustics, TAPS};
use super::dsp::{Biquad, Delay, Fdn, OnePole, Rng, Smooth, ears};
use super::materials::ACOUSTIC;

pub const MAX_SHRUBS: usize = 8;
const MAX_STEPS: usize = 6;
const MAX_BUBBLES: usize = 48;
const MAX_WATER: usize = 4;
const P_REF: f32 = 20e-6;

pub fn db_to_pa(db: f32) -> f32 {
    P_REF * 10f32.powf(db / 20.0)
}
pub fn pa_to_db(pa: f32) -> f32 {
    20.0 * (pa.max(1e-12) / P_REF).log10()
}

/// A plant near the listener as a sound source.
#[derive(Clone, Copy, Default, Debug)]
pub struct ShrubSrc {
    /// Position relative to the head: x right, y up, z ahead (m).
    pub rel: [f32; 3],
    /// Wind speed at the crown (m/s).
    pub crown_ms: f32,
    pub size: f32,
    /// Air absorption over the path as a one-pole cutoff (Hz).
    pub air_fc: f32,
}

/// Moving water: a source of bubbles.
#[derive(Clone, Copy, Default, Debug)]
pub struct WaterSrc {
    pub rel: [f32; 3],
    /// Bubbles formed per second.
    pub bubbles_per_s: f32,
}

/// The listener's surroundings for one simulation tick.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    /// Wind speed at ear height (m/s), gusts included.
    pub ear_wind_ms: f32,
    /// Azimuth the wind comes from, relative to the head (rad, positive to the right).
    pub wind_from_az: f32,
    /// Saltation flux at the listener (kg/m/s).
    pub sand_flux: f32,
    pub shrubs: [ShrubSrc; MAX_SHRUBS],
    pub n_shrubs: usize,
    pub water: [WaterSrc; MAX_WATER],
    pub n_water: usize,
    /// Listener yaw (rad), to turn world-space reflections into head-space.
    pub yaw: f32,
    pub full_scale_pa: f32,
    /// Trim per group in dB: steps, wind, plants, sand, water, reverb. Tuning only (T5).
    pub trim_db: [f32; 6],
}

impl Default for Frame {
    fn default() -> Frame {
        Frame {
            ear_wind_ms: 0.0,
            wind_from_az: 0.0,
            sand_flux: 0.0,
            shrubs: [ShrubSrc::default(); MAX_SHRUBS],
            n_shrubs: 0,
            water: [WaterSrc::default(); MAX_WATER],
            n_water: 0,
            yaw: 0.0,
            full_scale_pa: 2.0,
            trim_db: [0.0; 6],
        }
    }
}

/// One footfall.
#[derive(Clone, Copy, Debug)]
pub struct Step {
    /// Index into materials::ACOUSTIC.
    pub material: usize,
    /// Walking speed (m/s): faster steps load the ground harder and sooner.
    pub speed: f32,
    /// -1 for the left foot, 1 for the right.
    pub side: f32,
    pub seed: u32,
}

pub enum Cmd {
    Frame(Box<Frame>),
    Step(Step),
    Acoustics(Box<Acoustics>),
    /// Fill this buffer (interleaved stereo output samples) and send it back.
    Record(Vec<f32>),
}

/// Meter readings (RMS pascals) shared with the engine: steps, wind, plants, sand, water, reverb, total.
pub struct Levels(pub [AtomicU32; 7]);

impl Levels {
    pub fn new() -> Levels {
        Levels(std::array::from_fn(|_| AtomicU32::new(0)))
    }
    pub fn get(&self) -> [f32; 7] {
        std::array::from_fn(|i| f32::from_bits(self.0[i].load(Ordering::Relaxed)))
    }
}

pub const LEVEL_NAMES: [&str; 7] = ["steps", "wind", "plants", "sand", "water", "reverb", "total"];

/// Footstep timing for walking speed v: heel strike at 0, toe-off near 60 % of the stance.
fn stance_s(speed: f32) -> f32 {
    (0.62 * (1.4 / speed.max(0.3)).powf(0.7)).clamp(0.35, 1.0)
}

/// The rate of change of the ground reaction force, which is what makes grains move: a sharp heel
/// transient, a gentler roll, a push-off, then grains settling.
fn loading(t: f32, stance: f32, settle: f32) -> f32 {
    let heel = (-t / 0.035).exp();
    let tp = t - 0.6 * stance;
    let push = 0.55 * (-(tp * tp) / (2.0 * 0.045 * 0.045)).exp();
    let tl = t - 0.75 * stance;
    let tail = if tl > 0.0 { settle * (-tl / 0.12).exp() } else { 0.0 };
    heel + push + tail
}

struct StepVoice {
    on: bool,
    t: f32,
    step: Step,
    rng: Rng,
    bp1: Biquad,
    bp2: Biquad,
    thud_hz: f32,
    thud_tau: f32,
    slap: Biquad,
    gain_grain: f32,
    gain_thud: f32,
}

impl StepVoice {
    fn new() -> StepVoice {
        StepVoice {
            on: false,
            t: 0.0,
            step: Step { material: 0, speed: 1.4, side: 1.0, seed: 1 },
            rng: Rng::new(1),
            bp1: Biquad::default(),
            bp2: Biquad::default(),
            thud_hz: 80.0,
            thud_tau: 0.02,
            slap: Biquad::default(),
            gain_grain: 0.0,
            gain_thud: 0.0,
        }
    }

    fn start(&mut self, s: Step, rate: f32, cal: &[[f32; 2]]) {
        let m = &ACOUSTIC[s.material.min(ACOUSTIC.len() - 1)];
        self.on = true;
        self.t = 0.0;
        self.step = s;
        self.rng = Rng::new(s.seed);
        let jitter = 1.0 + 0.06 * self.rng.bi();
        self.bp1 = Biquad::bandpass(m.grain_hz * jitter, m.grain_q, rate);
        self.bp2 = Biquad::bandpass(m.grain_hz * 1.9 * jitter, m.grain_q, rate);
        self.thud_hz = 45.0 + 160.0 * m.stiffness;
        self.thud_tau = 0.007 + 0.035 * (1.0 - m.stiffness);
        self.slap = Biquad::highpass(1200.0, 0.7, rate);
        // Calibrated so the step's RMS over its stance meets the material's level at 1 m; a brisk
        // step is louder (force rate grows with speed).
        let p = db_to_pa(m.step_db_1m) * (s.speed / 1.4).clamp(0.3, 2.5);
        let [cg, ct] = cal[s.material.min(cal.len() - 1)];
        let mix = m.grain_mix;
        self.gain_grain = p * mix.sqrt() / cg.max(1e-9);
        self.gain_thud = p * (1.0 - mix).sqrt() / ct.max(1e-9);
    }

    /// Next sample in pascals at 1 m, split into grain and thud parts.
    fn run(&mut self, rate: f32) -> (f32, f32) {
        let m = &ACOUSTIC[self.step.material.min(ACOUSTIC.len() - 1)];
        let stance = stance_s(self.step.speed);
        let t = self.t;
        self.t += 1.0 / rate;
        if self.t > stance + 0.6 {
            self.on = false;
        }
        let settle = if m.grain_m > 1e-3 { 0.25 } else { 0.05 };
        let load = loading(t, stance, settle);
        // Grain contacts: a Poisson stream; amplitude per event scaled so power follows the loading
        // whatever the event rate.
        let lambda = m.events_per_s * load / rate;
        let mut x = 0.0;
        if lambda > 0.0 {
            if lambda >= 1.0 {
                x = self.rng.gauss() * lambda.sqrt();
            } else if self.rng.unit() < lambda {
                x = self.rng.exp() * if self.rng.unit() < 0.5 { 1.0 } else { -1.0 };
            }
        }
        let x = x / m.events_per_s.max(1.0).sqrt();
        let grain = self.bp1.run(x) + 0.5 * self.bp2.run(x) + 0.15 * m.stiffness * x;
        // Heel thud: the ground's compliance sets pitch and length; a stiff ground also slaps.
        let mut thud = (-t / self.thud_tau).exp() * (TAU * self.thud_hz * t).sin();
        let tt = t - 0.6 * stance;
        if tt > 0.0 && m.stiffness > 0.5 {
            thud += 0.4 * (-tt / self.thud_tau).exp() * (TAU * self.thud_hz * 1.3 * tt).sin();
        }
        let slap_env = if t < 0.004 { 1.0 } else { (-(t - 0.004) / 0.002).exp() };
        thud += self.slap.run(self.rng.bi() * slap_env * m.stiffness * m.stiffness * 0.6);
        (grain * self.gain_grain, thud * self.gain_thud)
    }
}

struct ShrubVoice {
    rng: Rng,
    rustle: Biquad,
    whistle: Biquad,
    flutter: OnePole,
    air: OnePole,
    level: Smooth,
    whistle_hz: Smooth,
    delay: Delay,
    gl: Smooth,
    gr: Smooth,
    target: (f32, f32),
    itd: f32,
}

struct Bubble {
    on: bool,
    phase: f32,
    f: f32,
    decay: f32,
    amp: f32,
    t: f32,
    src: usize,
}

pub struct Mixer {
    pub rate: f32,
    frame: Frame,
    acoustics: Acoustics,
    rng: Rng,
    steps: Vec<StepVoice>,
    step_cal: Vec<[f32; 2]>,
    wind_l: Biquad,
    wind_r: Biquad,
    wind_l2: Biquad,
    wind_r2: Biquad,
    wind_hp_l: Biquad,
    wind_hp_r: Biquad,
    wind_level: Smooth,
    wind_fc: Smooth,
    wind_side: Smooth,
    shrubs: Vec<ShrubVoice>,
    sand_l: Biquad,
    sand_r: Biquad,
    sand_level: Smooth,
    bubbles: Vec<Bubble>,
    early: Delay,
    split: OnePole,
    fdn: Fdn,
    fdn_cal: f32,
    late_gain: Smooth,
    trim: [Smooth; 6],
    meter: [f32; 7],
    meter_n: usize,
    levels: Arc<Levels>,
    record: Option<(Vec<f32>, usize)>,
    pub recorded: Option<Vec<f32>>,
}

/// Noise-equivalent RMS of unit white noise through a low-pass (Butterworth) at fc.
fn lp_rms(fc: f32, rate: f32) -> f32 {
    (1.11 * fc / (rate / 2.0)).sqrt().min(1.0)
}
/// The same for a unit-peak band-pass at f with quality q.
fn bp_rms(f: f32, q: f32, rate: f32) -> f32 {
    ((std::f32::consts::FRAC_PI_2 * f / q) / (rate / 2.0)).sqrt().min(1.0)
}

impl Mixer {
    pub fn new(rate: f32, levels: Arc<Levels>) -> Mixer {
        let mut m = Mixer {
            rate,
            frame: Frame::default(),
            acoustics: Acoustics::default(),
            rng: Rng::new(0x51_7e),
            steps: (0..MAX_STEPS).map(|_| StepVoice::new()).collect(),
            step_cal: Vec::new(),
            wind_l: Biquad::lowpass(100.0, 0.7, rate),
            wind_r: Biquad::lowpass(100.0, 0.7, rate),
            wind_l2: Biquad::lowpass(100.0, 0.7, rate),
            wind_r2: Biquad::lowpass(100.0, 0.7, rate),
            wind_hp_l: Biquad::highpass(18.0, 0.7, rate),
            wind_hp_r: Biquad::highpass(18.0, 0.7, rate),
            wind_level: Smooth::new(0.05, rate),
            wind_fc: Smooth::new(0.1, rate),
            wind_side: Smooth::new(0.2, rate),
            shrubs: (0..MAX_SHRUBS)
                .map(|i| ShrubVoice {
                    rng: Rng::new(0x9e37 + i as u32 * 7919),
                    rustle: Biquad::bandpass(3000.0, 0.6, rate),
                    whistle: Biquad::bandpass(400.0, 8.0, rate),
                    flutter: OnePole::new(6.0, rate),
                    air: OnePole::new(15000.0, rate),
                    level: Smooth::new(0.08, rate),
                    whistle_hz: Smooth::new(0.2, rate),
                    delay: Delay::new(64),
                    gl: Smooth::new(0.05, rate),
                    gr: Smooth::new(0.05, rate),
                    target: (0.7, 0.7),
                    itd: 0.0,
                })
                .collect(),
            sand_l: Biquad::highpass(2500.0, 0.7, rate),
            sand_r: Biquad::highpass(2500.0, 0.7, rate),
            sand_level: Smooth::new(0.1, rate),
            bubbles: (0..MAX_BUBBLES)
                .map(|_| Bubble { on: false, phase: 0.0, f: 0.0, decay: 0.0, amp: 0.0, t: 0.0, src: 0 })
                .collect(),
            early: Delay::new((super::acoustics::EARLY_S as f32 * rate) as usize + 16),
            split: OnePole::new(1400.0, rate),
            fdn: Fdn::new(rate),
            fdn_cal: 1.0,
            late_gain: Smooth::new(0.3, rate),
            trim: [Smooth::new(0.02, rate); 6],
            meter: [0.0; 7],
            meter_n: 0,
            levels,
            record: None,
            recorded: None,
        };
        for t in &mut m.trim {
            t.v = 1.0;
        }
        m.step_cal = (0..ACOUSTIC.len()).map(|i| m.calibrate_step(i)).collect();
        m.fdn_cal = m.calibrate_fdn();
        m
    }

    /// RMS of the grain and thud parts of a unit-gain step on a material, over its stance.
    fn calibrate_step(&self, material: usize) -> [f32; 2] {
        let mut v = StepVoice::new();
        let unit = vec![[1.0f32, 1.0]; ACOUSTIC.len()];
        v.start(Step { material, speed: 1.4, side: 1.0, seed: 12345 }, self.rate, &unit);
        // start() scales to the material level; undo it so the calibration sees raw signal.
        v.gain_grain = 1.0;
        v.gain_thud = 1.0;
        let n = (stance_s(1.4) * self.rate) as usize;
        let (mut g, mut t) = (0.0f64, 0.0f64);
        for _ in 0..n {
            let (a, b) = v.run(self.rate);
            g += (a * a) as f64;
            t += (b * b) as f64;
        }
        [(g / n as f64).sqrt() as f32, (t / n as f64).sqrt() as f32]
    }

    /// Energy (sum of squares, mean of both ears) of the FDN's response to a unit impulse at RT60 = 1 s.
    fn calibrate_fdn(&mut self) -> f32 {
        self.fdn.set(0.03, 1.0, 1.0);
        self.fdn.clear();
        let mut e = 0.0f64;
        for i in 0..(3.0 * self.rate) as usize {
            let (l, r) = self.fdn.run(if i == 0 { 1.0 } else { 0.0 });
            e += 0.5 * (l * l + r * r) as f64;
        }
        self.fdn.clear();
        (e / self.rate as f64) as f32
    }

    pub fn command(&mut self, c: Cmd) {
        match c {
            Cmd::Frame(f) => self.frame = *f,
            Cmd::Step(s) => {
                let i = self.steps.iter().position(|v| !v.on).unwrap_or_else(|| {
                    // Steal the oldest.
                    self.steps.iter().enumerate().max_by(|a, b| a.1.t.total_cmp(&b.1.t)).map_or(0, |(i, _)| i)
                });
                let rate = self.rate;
                let cal = std::mem::take(&mut self.step_cal);
                self.steps[i].start(s, rate, &cal);
                self.step_cal = cal;
            }
            Cmd::Acoustics(a) => self.set_acoustics(*a),
            Cmd::Record(buf) => self.record = Some((buf, 0)),
        }
    }

    fn set_acoustics(&mut self, a: Acoustics) {
        self.acoustics = a;
        self.fdn.set(a.mean_free_path / 343.0, a.rt60[0].max(0.05), a.rt60[1].max(0.04));
    }

    /// Late gain so the FDN's energy matches the traced late energy (relative to 1 m direct).
    fn late_target(&self) -> f32 {
        let rt = self.acoustics.rt60[0].max(0.05);
        let fdn_e = self.fdn_cal * rt * self.rate;
        (self.acoustics.late[0] / fdn_e.max(1e-12)).sqrt()
    }

    /// Render interleaved stereo output samples.
    pub fn render(&mut self, out: &mut [f32], channels: usize) {
        let rate = self.rate;
        let f = self.frame;
        let trims = f.trim_db.map(|d| 10f32.powf(d / 20.0));
        // Wind at the ear: unweighted level rises about 32 dB per decade of speed (40 dB at 1 m/s,
        // 72 dB at 10 m/s), mostly below a few hundred hertz; the ear facing the wind hears more.
        let u = f.ear_wind_ms.max(0.0);
        let wind_pa = if u > 0.05 { db_to_pa(40.0 + 32.0 * u.log10()) } else { 0.0 };
        let wind_fc_target = 20.0 + 22.0 * u;
        let side = f.wind_from_az.sin();
        // Saltation: grains striking the surface hiss at a level that follows the flux.
        let sand_pa = if f.sand_flux > 1e-5 { db_to_pa(52.0 + 10.0 * (f.sand_flux / 0.05).log10()) } else { 0.0 };
        // Shrubs: rustle at 1 m rises 60 dB per decade of crown wind, scaled by crown size.
        let mut shrub_pa = [0.0f32; MAX_SHRUBS];
        for (i, s) in f.shrubs.iter().enumerate().take(f.n_shrubs) {
            let r = (s.rel[0] * s.rel[0] + s.rel[1] * s.rel[1] + s.rel[2] * s.rel[2]).sqrt().max(0.3);
            let l1 = 8.0 + 60.0 * s.crown_ms.max(0.1).log10() + 20.0 * s.size.max(0.1).log10();
            shrub_pa[i] = db_to_pa(l1) / r;
            let v = &mut self.shrubs[i];
            let az = s.rel[0].atan2(s.rel[2]);
            let (gl, gr, itd) = ears(az);
            v.target = (gl, gr);
            v.itd = itd;
            v.air.set(s.air_fc, rate);
        }
        for (i, v) in self.shrubs.iter_mut().enumerate().skip(f.n_shrubs) {
            shrub_pa[i] = 0.0;
            v.level.v = 0.0;
        }
        let late_target = self.late_target();
        let ntap = self.acoustics.n_taps.min(TAPS);
        let mut taps = [(0usize, 0.0f32, 0.0f32, 0.0f32, 0.0f32); TAPS];
        for (k, t) in self.acoustics.taps.iter().take(ntap).enumerate() {
            let az = t.2 - f.yaw;
            let (gl, gr, _) = ears(az);
            taps[k] = (((t.0 * rate) as usize).max(1), t.1[0], t.1[1], gl, gr);
        }
        let mut acc = [0.0f32; 7];
        for frame in out.chunks_mut(channels) {
            let tr: [f32; 6] = std::array::from_fn(|i| self.trim[i].to(trims[i]));
            // Steps: at the feet, 1.6 m below the ears.
            let mut steps_lr = (0.0f32, 0.0f32);
            for v in self.steps.iter_mut().filter(|v| v.on) {
                let (g, t) = v.run(rate);
                let s = (g + t) / 1.6;
                let (gl, gr, _) = ears(0.12 * v.step.side);
                steps_lr.0 += s * gl;
                steps_lr.1 += s * gr;
            }
            let send_steps = (steps_lr.0 + steps_lr.1) * 0.5;
            // Wind at the ears.
            let lvl = self.wind_level.to(wind_pa);
            let fc = self.wind_fc.to(wind_fc_target);
            if self.meter_n.is_multiple_of(64) {
                self.wind_l.retune(Biquad::lowpass(fc, 0.7, rate));
                self.wind_r.retune(Biquad::lowpass(fc, 0.7, rate));
                self.wind_l2.retune(Biquad::lowpass(fc * 1.5, 0.6, rate));
                self.wind_r2.retune(Biquad::lowpass(fc * 1.5, 0.6, rate));
            }
            let norm = lvl / lp_rms(fc, rate);
            let sd = self.wind_side.to(side);
            let (wl, wr) = (10f32.powf(-0.2 * sd), 10f32.powf(0.2 * sd));
            let nl = self.wind_hp_l.run(self.wind_l2.run(self.wind_l.run(self.rng.gauss())));
            let nr = self.wind_hp_r.run(self.wind_r2.run(self.wind_r.run(self.rng.gauss())));
            let wind = (nl * norm * wl * tr[1], nr * norm * wr * tr[1]);
            // Plants.
            let mut plants = (0.0f32, 0.0f32);
            let mut send_plants = 0.0;
            for (i, v) in self.shrubs.iter_mut().enumerate().take(f.n_shrubs) {
                let s = &f.shrubs[i];
                let lv = v.level.to(shrub_pa[i]);
                if lv <= 0.0 {
                    continue;
                }
                let fl = 1.0 + 0.8 * v.flutter.run(v.rng.gauss() * 6.0).clamp(-1.0, 3.0);
                let n = v.rng.gauss();
                let rus = v.rustle.run(n) / bp_rms(3000.0, 0.6, rate);
                // Aeolian tones from twigs about 3 mm across: Strouhal 0.2 gives f = 0.2 U / d.
                let wh_hz = v.whistle_hz.to((0.2 * s.crown_ms / 0.003).clamp(60.0, 4000.0));
                if self.meter_n % 128 == i {
                    v.whistle.retune(Biquad::bandpass(wh_hz, 8.0, rate));
                }
                let whi = v.whistle.run(v.rng.gauss()) / bp_rms(wh_hz, 8.0, rate);
                let x = v.air.run((rus * fl.max(0.0) + 0.3 * whi) * lv) * tr[2];
                v.delay.push(x);
                let d = (v.itd.abs() * rate) as usize;
                let (dl, dr) = if v.itd > 0.0 { (d, 0) } else { (0, d) };
                plants.0 += v.delay.tap(dl) * v.gl.to(v.target.0);
                plants.1 += v.delay.tap(dr) * v.gr.to(v.target.1);
                send_plants += x;
            }
            // Blowing sand.
            let sl = self.sand_level.to(sand_pa);
            let crackle = |r: &mut Rng| if r.unit() < 0.02 { r.bi() * 4.0 } else { 0.0 };
            let (a, b) = (self.rng.gauss() + crackle(&mut self.rng), self.rng.gauss() + crackle(&mut self.rng));
            let hp = (1.0 - 2500.0 / (rate / 2.0)).sqrt();
            let sand = (self.sand_l.run(a) * sl / hp * tr[3], self.sand_r.run(b) * sl / hp * tr[3]);
            // Water: Minnaert bubbles (van den Doel 2005).
            let mut water = (0.0f32, 0.0f32);
            for (k, w) in f.water.iter().enumerate().take(f.n_water) {
                if self.rng.unit() < w.bubbles_per_s / rate
                    && let Some(b) = self.bubbles.iter_mut().find(|b| !b.on)
                {
                    {
                        // Radii from 1 to 8 mm, more small than large.
                        let r = 0.001 * 8f32.powf(self.rng.unit().powi(2));
                        let f0 = 3.26 / r;
                        *b = Bubble {
                            on: true,
                            phase: 0.0,
                            f: f0,
                            decay: 0.13 * f0 + 0.0072 * f0.powf(1.5),
                            amp: db_to_pa(42.0) * (r / 0.003).powf(1.5),
                            t: 0.0,
                            src: k,
                        };
                    }
                }
            }
            for b in self.bubbles.iter_mut().filter(|b| b.on) {
                let e = (-b.decay * b.t).exp();
                let w = &f.water[b.src.min(MAX_WATER - 1)];
                let r = (w.rel[0] * w.rel[0] + w.rel[1] * w.rel[1] + w.rel[2] * w.rel[2]).sqrt().max(0.3);
                // The pitch rises as the bubble nears the surface (sigma 0.1).
                b.phase += TAU * b.f * (1.0 + 0.1 * b.decay * b.t) / rate;
                let s = b.amp * e * b.phase.sin() / r;
                let (gl, gr, _) = ears(w.rel[0].atan2(w.rel[2]));
                water.0 += s * gl;
                water.1 += s * gr;
                b.t += 1.0 / rate;
                if e < 1e-3 {
                    b.on = false;
                }
            }
            let water = (water.0 * tr[4], water.1 * tr[4]);
            // Reflections of the steps and plants (wind at the ear and the diffuse sand field are local).
            let send = send_steps * tr[0] + send_plants;
            let lo = self.split.run(send);
            let hi = send - lo;
            self.early.push(send);
            let mut er = (0.0f32, 0.0f32);
            if ntap > 0 {
                for &(d, g0, g1, gl, gr) in taps.iter().take(ntap) {
                    // The band split of a delayed sample: approximate with the broadband tap weighted by
                    // the mean of the band gains (the split is too costly per tap).
                    let x = self.early.tap(d) * 0.5 * (g0 + g1);
                    er.0 += x * gl;
                    er.1 += x * gr;
                }
            }
            let lg = self.late_gain.to(late_target);
            let (rl, rr) = self.fdn.run((lo + hi * 0.8) * lg);
            let rev = ((er.0 + rl) * tr[5], (er.1 + rr) * tr[5]);
            let l = steps_lr.0 * tr[0] + wind.0 + plants.0 + sand.0 + water.0 + rev.0;
            let r = steps_lr.1 * tr[0] + wind.1 + plants.1 + sand.1 + water.1 + rev.1;
            let parts = [
                0.5 * (steps_lr.0 * steps_lr.0 + steps_lr.1 * steps_lr.1) * tr[0] * tr[0],
                0.5 * (wind.0 * wind.0 + wind.1 * wind.1),
                0.5 * (plants.0 * plants.0 + plants.1 * plants.1),
                0.5 * (sand.0 * sand.0 + sand.1 * sand.1),
                0.5 * (water.0 * water.0 + water.1 * water.1),
                0.5 * (rev.0 * rev.0 + rev.1 * rev.1),
                0.5 * (l * l + r * r),
            ];
            for i in 0..7 {
                acc[i] += parts[i];
            }
            // Pascals to output: the calibration, then a soft limit so a loud gust can't clip.
            let fs = f.full_scale_pa.max(1e-6);
            let lim = |x: f32| {
                let y = x / fs;
                if y.abs() < 0.8 { y } else { y.signum() * (0.8 + 0.2 * ((y.abs() - 0.8) / 0.2).tanh()) }
            };
            let (ol, or) = (lim(l), lim(r));
            if channels >= 2 {
                frame[0] = ol;
                frame[1] = or;
                for s in frame.iter_mut().skip(2) {
                    *s = 0.0;
                }
            } else {
                frame[0] = 0.5 * (ol + or);
            }
            if let Some((buf, at)) = &mut self.record
                && *at + 1 < buf.len()
            {
                buf[*at] = ol;
                buf[*at + 1] = or;
                *at += 2;
            }
            self.meter_n = self.meter_n.wrapping_add(1);
        }
        if self.record.as_ref().is_some_and(|(buf, at)| *at + 1 >= buf.len()) {
            self.recorded = self.record.take().map(|r| r.0);
        }
        // Meters: RMS over the block, smoothed.
        let n = (out.len() / channels.max(1)).max(1) as f32;
        for i in 0..7 {
            self.meter[i] = 0.8 * self.meter[i] + 0.2 * (acc[i] / n);
            self.levels.0[i].store(self.meter[i].sqrt().to_bits(), Ordering::Relaxed);
        }
    }

    /// The reverberation alone for a unit impulse, for checks: returns interleaved stereo in pascals
    /// relative to the direct sound at 1 m.
    pub fn impulse_response(rate: f32, a: Acoustics, seconds: f32) -> Vec<f32> {
        let mut m = Mixer::new(rate, Arc::new(Levels::new()));
        m.set_acoustics(a);
        m.late_gain.v = m.late_target();
        let n = (seconds * rate) as usize;
        let mut out = Vec::with_capacity(n * 2);
        let ntap = a.n_taps.min(TAPS);
        for i in 0..n {
            let x = if i == 0 { 1.0 } else { 0.0 };
            let lo = m.split.run(x);
            let hi = x - lo;
            m.early.push(x);
            let mut er = (0.0, 0.0);
            for t in a.taps.iter().take(ntap) {
                let d = ((t.0 * rate) as usize).max(1);
                let (gl, gr, _) = ears(t.2);
                let v = m.early.tap(d) * 0.5 * (t.1[0] + t.1[1]);
                er.0 += v * gl;
                er.1 += v * gr;
            }
            let (rl, rr) = m.fdn.run((lo + hi * 0.8) * m.late_gain.v);
            out.push(er.0 + rl);
            out.push(er.1 + rr);
        }
        out
    }
}
