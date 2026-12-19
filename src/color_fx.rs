use std::f32::consts::{PI, SQRT_2};

/// Linear sampai 0.75, lalu melengkung halus ke ±1.0 tanpa clipping keras / spike.
#[inline]
pub fn soft_limit(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let a = x.abs();
    if a <= 0.75 {
        x
    } else {
        let limited = 0.75 + 0.25 * ((a - 0.75) / 0.25).tanh();
        limited.copysign(x)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorFxMode {
    DubEcho,
    Sweep,
    Noise,
    Filter,
}

#[derive(Clone, Copy, Debug, Default)]
struct SvfState {
    ic1: f32,
    ic2: f32,
}

impl SvfState {
    #[inline]
    fn reset(&mut self) {
        self.ic1 = 0.0;
        self.ic2 = 0.0;
    }

    /// mode: 0 = Lowpass, 1 = Highpass, 2 = Bandpass
    #[inline]
    fn tick(&mut self, input: f32, a1: f32, a2: f32, a3: f32, k: f32, mode: u8) -> f32 {
        let x = if input.is_finite() { input } else { 0.0 };
        let v3 = x - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;

        if !self.ic1.is_finite() || !self.ic2.is_finite() {
            self.ic1 = 0.0;
            self.ic2 = 0.0;
        } else {
            if self.ic1.abs() < 1e-18 {
                self.ic1 = 0.0;
            }
            if self.ic2.abs() < 1e-18 {
                self.ic2 = 0.0;
            }
        }

        match mode {
            0 => v2,
            1 => x - k * v1 - v2,
            _ => v1,
        }
    }
}

#[inline]
fn svf_coeffs(sample_rate: f32, cutoff_hz: f32, q: f32) -> (f32, f32, f32, f32) {
    let fc = cutoff_hz.clamp(20.0, sample_rate * 0.44);
    let g = (PI * fc / sample_rate).tan();
    let k = 1.0 / q.max(0.5);
    let a1 = 1.0 / (1.0 + g * (g + k));
    let a2 = g * a1;
    let a3 = g * a2;
    (a1, a2, a3, k)
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-6)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// =========================================================================
// 1. Cytomic SVF Color Filter (Anti zipper noise, anti pop, anti gain blowup)
// =========================================================================

#[derive(Clone, Debug)]
pub struct ColorFxFilter {
    sample_rate: f32,
    state_l: SvfState,
    state_r: SvfState,
    smooth_knob: f32,
    smooth_param: f32,
    smooth_coeff: f32,
    target_knob: f32,
    target_param: f32,
}

impl ColorFxFilter {
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(8_000.0);
        // Smoothing ~5.3 ms (30 Hz one-pole)
        let smooth_coeff = 1.0 - (-2.0 * PI * 30.0 / sr).exp();
        Self {
            sample_rate: sr,
            state_l: SvfState::default(),
            state_r: SvfState::default(),
            smooth_knob: 0.0,
            smooth_param: 0.25,
            smooth_coeff,
            target_knob: 0.0,
            target_param: 0.25,
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        let sr = sample_rate.max(8_000.0);
        self.sample_rate = sr;
        self.smooth_coeff = 1.0 - (-2.0 * PI * 30.0 / sr).exp();
        self.reset();
    }

    pub fn reset(&mut self) {
        self.state_l.reset();
        self.state_r.reset();
    }

    /// `knob`: -1.0 (LPF penuh) .. 0.0 (bypass) .. +1.0 (HPF penuh).
    /// Kalau knob lamamu masih 0.0..=1.0, kirim `(val - 0.5) * 2.0`.
    /// `param`: 0.0 (MIN) .. 1.0 (MAX) resonansi.
    #[inline]
    pub fn set_params(&mut self, knob: f32, param: f32) {
        self.target_knob = knob.clamp(-1.0, 1.0);
        self.target_param = param.clamp(0.0, 1.0);
    }

    #[inline]
    pub fn process_stereo(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        self.smooth_knob += self.smooth_coeff * (self.target_knob - self.smooth_knob);
        self.smooth_param += self.smooth_coeff * (self.target_param - self.smooth_param);

        const DEADZONE: f32 = 0.025;
        const FADE_END: f32 = 0.14;
        let mag = self.smooth_knob.abs();

        // Bypass + reset state ketika tepat di deadzone tengah -> pindah LP<->HP tanpa pop
        if mag <= DEADZONE {
            self.reset();
            return (in_l, in_r);
        }

        let mix = smoothstep(DEADZONE, FADE_END, mag);
        let t_freq = ((mag - DEADZONE) / (1.0 - DEADZONE)).clamp(0.0, 1.0);

        let (fc_raw, mode) = if self.smooth_knob < 0.0 {
            // LPF logaritmik: 18 kHz -> 120 Hz
            (18_000.0 * (120.0_f32 / 18_000.0).powf(t_freq.powf(0.85)), 0)
        } else {
            // HPF logaritmik: 25 Hz -> 10 kHz
            (25.0 * (10_000.0_f32 / 25.0).powf(t_freq), 1)
        };
        let fc = fc_raw.clamp(20.0, self.sample_rate * 0.44);

        // Redam Q di area sub-bass (<200 Hz) agar kick drum nggak meledak
        let sub_damp = ((fc - 40.0) / 160.0).clamp(0.20, 1.0);
        let q = 0.707_106_77 + self.smooth_param * 2.8 * mix * sub_damp;
        let (a1, a2, a3, k) = svf_coeffs(self.sample_rate, fc, q);

        // Kompensasi ringan agar passband tetap utuh tapi puncak resonansi terkendali (~+2 dB max)
        let comp = 1.0 / (1.0 + 0.08 * (q - 0.707_106_77));

        let wet_l = self.state_l.tick(in_l, a1, a2, a3, k, mode) * comp;
        let wet_r = self.state_r.tick(in_r, a1, a2, a3, k, mode) * comp;

        let out_l = soft_limit(in_l + (wet_l - in_l) * mix);
        let out_r = soft_limit(in_r + (wet_r - in_r) * mix);
        (out_l, out_r)
    }

    #[inline]
    pub fn process_mono(&mut self, input: f32) -> f32 {
        self.smooth_knob += self.smooth_coeff * (self.target_knob - self.smooth_knob);
        self.smooth_param += self.smooth_coeff * (self.target_param - self.smooth_param);

        const DEADZONE: f32 = 0.025;
        const FADE_END: f32 = 0.14;
        let mag = self.smooth_knob.abs();

        if mag <= DEADZONE {
            self.state_l.reset();
            return input;
        }

        let mix = smoothstep(DEADZONE, FADE_END, mag);
        let t_freq = ((mag - DEADZONE) / (1.0 - DEADZONE)).clamp(0.0, 1.0);
        let (fc_raw, mode) = if self.smooth_knob < 0.0 {
            (18_000.0 * (120.0_f32 / 18_000.0).powf(t_freq.powf(0.85)), 0)
        } else {
            (25.0 * (10_000.0_f32 / 25.0).powf(t_freq), 1)
        };
        let fc = fc_raw.clamp(20.0, self.sample_rate * 0.44);
        let sub_damp = ((fc - 40.0) / 160.0).clamp(0.20, 1.0);
        let q = 0.707_106_77 + self.smooth_param * 2.8 * mix * sub_damp;
        let (a1, a2, a3, k) = svf_coeffs(self.sample_rate, fc, q);
        let comp = 1.0 / (1.0 + 0.08 * (q - 0.707_106_77));
        let wet = self.state_l.tick(input, a1, a2, a3, k, mode) * comp;
        soft_limit(input + (wet - input) * mix)
    }
}

// =========================================================================
// 2. Modul Sound Color FX Penuh (DUB ECHO, SWEEP, NOISE, FILTER)
// =========================================================================

#[derive(Clone, Debug)]
pub struct SoundColorFx {
    sample_rate: f32,
    mode: ColorFxMode,
    filter: ColorFxFilter,

    // Sweep state (notch kiri / bandpass kanan)
    sweep_l: SvfState,
    sweep_r: SvfState,

    // Noise state (PRNG xorshift32 tanpa dependency crate tambahan)
    noise_l: SvfState,
    noise_r: SvfState,
    rng_state: u32,

    // Dub Echo circular buffer
    delay_l: Vec<f32>,
    delay_r: Vec<f32>,
    delay_pos: usize,
    echo_damp_l: f32,
    echo_damp_r: f32,
    bpm: f32,

    smooth_knob: f32,
    smooth_param: f32,
    smooth_coeff: f32,
    target_knob: f32,
    target_param: f32,
}

impl SoundColorFx {
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(8_000.0);
        let max_delay = ((sr * 0.8) as usize).max(1024);
        let smooth_coeff = 1.0 - (-2.0 * PI * 30.0 / sr).exp();
        Self {
            sample_rate: sr,
            mode: ColorFxMode::Filter,
            filter: ColorFxFilter::new(sr),
            sweep_l: SvfState::default(),
            sweep_r: SvfState::default(),
            noise_l: SvfState::default(),
            noise_r: SvfState::default(),
            rng_state: 0x6D2B_79F5,
            delay_l: vec![0.0; max_delay],
            delay_r: vec![0.0; max_delay],
            delay_pos: 0,
            echo_damp_l: 0.0,
            echo_damp_r: 0.0,
            bpm: 120.0,
            smooth_knob: 0.0,
            smooth_param: 0.25,
            smooth_coeff,
            target_knob: 0.0,
            target_param: 0.25,
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        let sr = sample_rate.max(8_000.0);
        self.sample_rate = sr;
        self.smooth_coeff = 1.0 - (-2.0 * PI * 30.0 / sr).exp();
        self.filter.set_sample_rate(sr);
        let max_delay = ((sr * 0.8) as usize).max(1024);
        self.delay_l = vec![0.0; max_delay];
        self.delay_r = vec![0.0; max_delay];
        self.delay_pos = 0;
        self.reset();
    }

    pub fn reset(&mut self) {
        self.filter.reset();
        self.sweep_l.reset();
        self.sweep_r.reset();
        self.noise_l.reset();
        self.noise_r.reset();
        self.delay_l.fill(0.0);
        self.delay_r.fill(0.0);
        self.echo_damp_l = 0.0;
        self.echo_damp_r = 0.0;
    }

    pub fn set_mode(&mut self, mode: ColorFxMode) {
        if self.mode != mode {
            self.mode = mode;
            self.filter.reset();
            self.sweep_l.reset();
            self.sweep_r.reset();
            self.noise_l.reset();
            self.noise_r.reset();
        }
    }

    pub fn set_bpm(&mut self, bpm: f32) {
        self.bpm = bpm.clamp(60.0, 220.0);
    }

    #[inline]
    pub fn set_params(&mut self, knob: f32, param: f32) {
        let k = knob.clamp(-1.0, 1.0);
        let p = param.clamp(0.0, 1.0);
        self.target_knob = k;
        self.target_param = p;
        self.filter.set_params(k, p);
    }

    #[inline]
    fn next_noise(&mut self) -> f32 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng_state = if x == 0 { 0x6D2B_79F5 } else { x };
        (self.rng_state as f32 / u32::MAX as f32) * 2.0 - 1.0
    }

    #[inline]
    fn read_delay(&self, buf: &[f32], delay_samples: f32) -> f32 {
        let len = buf.len();
        let d = delay_samples.clamp(1.0, (len - 2) as f32);
        let d_int = d.floor() as usize;
        let frac = d - d_int as f32;
        let idx0 = (self.delay_pos + len - d_int) % len;
        let idx1 = (idx0 + len - 1) % len;
        buf[idx0] * (1.0 - frac) + buf[idx1] * frac
    }

    #[inline]
    pub fn process_stereo(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        self.smooth_knob += self.smooth_coeff * (self.target_knob - self.smooth_knob);
        self.smooth_param += self.smooth_coeff * (self.target_param - self.smooth_param);

        match self.mode {
            ColorFxMode::Filter => self.filter.process_stereo(in_l, in_r),
            ColorFxMode::Noise => {
                let mag = self.smooth_knob.abs();
                if mag <= 0.03 {
                    self.noise_l.reset();
                    self.noise_r.reset();
                    return (in_l, in_r);
                }
                let mix = smoothstep(0.03, 0.18, mag);
                let norm = (self.smooth_knob + 1.0) * 0.5;
                let fc = 220.0 * (9_500.0_f32 / 220.0).powf(norm);
                let q = 0.8 + self.smooth_param * 2.6;
                let (a1, a2, a3, k) = svf_coeffs(self.sample_rate, fc, q);
                let nl = self.next_noise();
                let nr = self.next_noise();
                let fl = self.noise_l.tick(nl, a1, a2, a3, k, 2);
                let fr = self.noise_r.tick(nr, a1, a2, a3, k, 2);
                let gain = mix * (0.12 + 0.22 * self.smooth_param);
                (soft_limit(in_l + fl * gain), soft_limit(in_r + fr * gain))
            }
            ColorFxMode::Sweep => {
                let mag = self.smooth_knob.abs();
                if mag <= 0.025 {
                    self.sweep_l.reset();
                    self.sweep_r.reset();
                    return (in_l, in_r);
                }
                let mix = smoothstep(0.025, 0.15, mag);
                let t = ((mag - 0.025) / 0.975).clamp(0.0, 1.0);
                if self.smooth_knob < 0.0 {
                    // Kiri: Notch/band-reject halus + penurunan level tipis (gaya DJM Sweep kiri)
                    let fc = 2_600.0 * (180.0_f32 / 2_600.0).powf(t);
                    let q = 0.9 + self.smooth_param * 1.8;
                    let (a1, a2, a3, k) = svf_coeffs(self.sample_rate, fc, q);
                    let bp_l = self.sweep_l.tick(in_l, a1, a2, a3, k, 2);
                    let bp_r = self.sweep_r.tick(in_r, a1, a2, a3, k, 2);
                    let notch_l = (in_l - k * bp_l) * (1.0 - 0.28 * t);
                    let notch_r = (in_r - k * bp_r) * (1.0 - 0.28 * t);
                    (
                        soft_limit(in_l + (notch_l - in_l) * mix),
                        soft_limit(in_r + (notch_r - in_r) * mix),
                    )
                } else {
                    // Kanan: Bandpass sweep resonan halus
                    let fc = 260.0 * (6_800.0_f32 / 260.0).powf(t);
                    let q = 1.0 + self.smooth_param * 2.5;
                    let (a1, a2, a3, k) = svf_coeffs(self.sample_rate, fc, q);
                    let bp_l = self.sweep_l.tick(in_l, a1, a2, a3, k, 2) * (1.05 / q.sqrt());
                    let bp_r = self.sweep_r.tick(in_r, a1, a2, a3, k, 2) * (1.05 / q.sqrt());
                    (
                        soft_limit(in_l + (bp_l - in_l) * mix),
                        soft_limit(in_r + (bp_r - in_r) * mix),
                    )
                }
            }
            ColorFxMode::DubEcho => {
                let mag = self.smooth_knob.abs();
                let beat_sec = 60.0 / self.bpm;
                let mult = if self.smooth_knob < 0.0 { 0.75 } else { 0.50 };
                let delay_samples = (beat_sec * mult * self.sample_rate)
                    .clamp(64.0, (self.delay_l.len() - 2) as f32);

                let dl = self.read_delay(&self.delay_l, delay_samples);
                let dr = self.read_delay(&self.delay_r, delay_samples);

                // Lowpass damping di jalur feedback biar ekor gema lembut dan nggak self-oscillate
                let damp_fc = if self.smooth_knob < 0.0 { 1_400.0 } else { 4_200.0 };
                let damp_c = 1.0 - (-2.0 * PI * damp_fc / self.sample_rate).exp();
                self.echo_damp_l += damp_c * (dl - self.echo_damp_l);
                self.echo_damp_r += damp_c * (dr - self.echo_damp_r);

                let send = if mag <= 0.03 { 0.0 } else { smoothstep(0.03, 0.25, mag) * 0.65 };
                let feedback = (0.35 + self.smooth_param * 0.37).clamp(0.0, 0.72);
                let wet_gain = 0.55 + self.smooth_param * 0.35;

                let write_l = soft_limit(in_l * send + self.echo_damp_l * feedback);
                let write_r = soft_limit(in_r * send + self.echo_damp_r * feedback);
                let pos = self.delay_pos;
                self.delay_l[pos] = write_l;
                self.delay_r[pos] = write_r;
                self.delay_pos = (pos + 1) % self.delay_l.len();

                (
                    soft_limit(in_l + self.echo_damp_l * wet_gain),
                    soft_limit(in_r + self.echo_damp_r * wet_gain),
                )
            }
        }
    }
}

// =========================================================================
// 3. 3-Band EQ / Isolator Linkwitz-Riley 4th-Order (250 Hz & 3200 Hz)
// =========================================================================

#[derive(Clone, Copy, Debug, Default)]
struct Lr4Splitter {
    lp1: SvfState,
    lp2: SvfState,
    hp1: SvfState,
    hp2: SvfState,
}

impl Lr4Splitter {
    #[inline]
    fn reset(&mut self) {
        self.lp1.reset();
        self.lp2.reset();
        self.hp1.reset();
        self.hp2.reset();
    }

    #[inline]
    fn split(&mut self, x: f32, a1: f32, a2: f32, a3: f32, k: f32) -> (f32, f32) {
        let l1 = self.lp1.tick(x, a1, a2, a3, k, 0);
        let lp = self.lp2.tick(l1, a1, a2, a3, k, 0);
        let h1 = self.hp1.tick(x, a1, a2, a3, k, 1);
        let hp = self.hp2.tick(h1, a1, a2, a3, k, 1);
        (lp, hp)
    }
}

#[derive(Clone, Debug)]
pub struct ChannelEq3 {
    sample_rate: f32,
    lo_a1: f32,
    lo_a2: f32,
    lo_a3: f32,
    hi_a1: f32,
    hi_a2: f32,
    hi_a3: f32,
    k: f32,

    split_lo_l: Lr4Splitter,
    split_lo_r: Lr4Splitter,
    split_hi_l: Lr4Splitter,
    split_hi_r: Lr4Splitter,
    align_lo_l: Lr4Splitter,
    align_lo_r: Lr4Splitter,

    target_hi: f32,
    target_mid: f32,
    target_low: f32,
    smooth_hi: f32,
    smooth_mid: f32,
    smooth_low: f32,
    smooth_coeff: f32,
}

impl ChannelEq3 {
    pub fn new(sample_rate: f32) -> Self {
        let mut eq = Self {
            sample_rate: sample_rate.max(8_000.0),
            lo_a1: 0.0,
            lo_a2: 0.0,
            lo_a3: 0.0,
            hi_a1: 0.0,
            hi_a2: 0.0,
            hi_a3: 0.0,
            k: SQRT_2,
            split_lo_l: Lr4Splitter::default(),
            split_lo_r: Lr4Splitter::default(),
            split_hi_l: Lr4Splitter::default(),
            split_hi_r: Lr4Splitter::default(),
            align_lo_l: Lr4Splitter::default(),
            align_lo_r: Lr4Splitter::default(),
            target_hi: 1.0,
            target_mid: 1.0,
            target_low: 1.0,
            smooth_hi: 1.0,
            smooth_mid: 1.0,
            smooth_low: 1.0,
            smooth_coeff: 0.0,
        };
        eq.set_sample_rate(sample_rate);
        eq
    }

    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        let sr = sample_rate.max(8_000.0);
        self.sample_rate = sr;
        let q = 1.0 / SQRT_2;
        let (a1, a2, a3, k) = svf_coeffs(sr, 250.0, q);
        self.lo_a1 = a1;
        self.lo_a2 = a2;
        self.lo_a3 = a3;
        self.k = k;
        let (ha1, ha2, ha3, _) = svf_coeffs(sr, 3_200.0, q);
        self.hi_a1 = ha1;
        self.hi_a2 = ha2;
        self.hi_a3 = ha3;
        self.smooth_coeff = 1.0 - (-2.0 * PI * 35.0 / sr).exp();
        self.reset();
    }

    pub fn reset(&mut self) {
        self.split_lo_l.reset();
        self.split_lo_r.reset();
        self.split_hi_l.reset();
        self.split_hi_r.reset();
        self.align_lo_l.reset();
        self.align_lo_r.reset();
    }

    #[inline]
    fn knob_to_gain(knob: f32, isolator: bool) -> f32 {
        let v = knob.clamp(-1.0, 1.0);
        if v >= 0.0 {
            // 0.0 -> 0 dB (1.0), +1.0 -> +6 dB (~1.995)
            10.0_f32.powf((v * 6.0) / 20.0)
        } else if isolator {
            // Isolator: -1.0 -> total kill (-inf)
            (1.0 + v).powf(2.0)
        } else {
            // EQ curve: -1.0 -> -26 dB (~0.050)
            10.0_f32.powf((v * 26.0) / 20.0)
        }
    }

    #[inline]
    pub fn set_params(&mut self, hi: f32, mid: f32, low: f32, isolator: bool) {
        self.target_hi = Self::knob_to_gain(hi, isolator);
        self.target_mid = Self::knob_to_gain(mid, isolator);
        self.target_low = Self::knob_to_gain(low, isolator);
    }

    #[inline]
    pub fn process_stereo(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        self.smooth_hi += self.smooth_coeff * (self.target_hi - self.smooth_hi);
        self.smooth_mid += self.smooth_coeff * (self.target_mid - self.smooth_mid);
        self.smooth_low += self.smooth_coeff * (self.target_low - self.smooth_low);

        let (lo_raw_l, rest_l) = self.split_lo_l.split(in_l, self.lo_a1, self.lo_a2, self.lo_a3, self.k);
        let (mid_l, hi_l) = self.split_hi_l.split(rest_l, self.hi_a1, self.hi_a2, self.hi_a3, self.k);
        let (ap_l1, ap_l2) = self.align_lo_l.split(lo_raw_l, self.hi_a1, self.hi_a2, self.hi_a3, self.k);
        let lo_l = ap_l1 + ap_l2;

        let (lo_raw_r, rest_r) = self.split_lo_r.split(in_r, self.lo_a1, self.lo_a2, self.lo_a3, self.k);
        let (mid_r, hi_r) = self.split_hi_r.split(rest_r, self.hi_a1, self.hi_a2, self.hi_a3, self.k);
        let (ap_r1, ap_r2) = self.align_lo_r.split(lo_raw_r, self.hi_a1, self.hi_a2, self.hi_a3, self.k);
        let lo_r = ap_r1 + ap_r2;

        let out_l = soft_limit(lo_l * self.smooth_low + mid_l * self.smooth_mid + hi_l * self.smooth_hi);
        let out_r = soft_limit(lo_r * self.smooth_low + mid_r * self.smooth_mid + hi_r * self.smooth_hi);
        (out_l, out_r)
    }
}