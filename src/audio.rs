use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample, Stream};
use std::collections::VecDeque;
use std::f32::consts::{PI, TAU};
use std::fs::File;
use std::path::Path;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::{MetadataOptions, StandardTagKey};
use symphonia::core::probe::Hint;

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn sanitize(x: f32) -> f32 {
    if x.is_finite() && x.abs() > 1.0e-15 {
        x
    } else {
        0.0
    }
}

#[inline]
fn soft_limit(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let a = x.abs();
    if a <= 0.82 {
        x
    } else {
        (0.82 + 0.18 * ((a - 0.82) / 0.18).tanh()).copysign(x)
    }
}

#[inline]
fn svf_step(x: f32, a1: f32, a2: f32, a3: f32, ic1: &mut f32, ic2: &mut f32) -> (f32, f32) {
    let v3 = x - *ic2;
    let v1 = a1 * *ic1 + a2 * v3;
    let v2 = *ic2 + a2 * *ic1 + a3 * v3;
    *ic1 = sanitize(2.0 * v1 - *ic1);
    *ic2 = sanitize(2.0 * v2 - *ic2);
    (v1, v2)
}

#[derive(Clone)]
pub struct TrackData {
    pub title: String,
    pub samples: Vec<[f32; 2]>,
    pub sample_rate: u32,
    pub waveform_rgb: Vec<[f32; 3]>,
    pub fine_rgb: Vec<[f32; 3]>,
    pub base_bpm: f32,
    pub first_beat_sample: f64,
    pub camelot_key: String,
    pub pitch_class: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum JogTouchZone {
    None,
    TopPlatter,
    OuterRing,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ColorFxType {
    Filter,
    Space,
    DubEcho,
    Sweep,
    Noise,
    Crush,
}

impl ColorFxType {
    pub const ALL: [ColorFxType; 6] = [
        ColorFxType::Filter,
        ColorFxType::Space,
        ColorFxType::DubEcho,
        ColorFxType::Sweep,
        ColorFxType::Noise,
        ColorFxType::Crush,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ColorFxType::Filter => "FILTER",
            ColorFxType::Space => "SPACE",
            ColorFxType::DubEcho => "DUB ECHO",
            ColorFxType::Sweep => "SWEEP",
            ColorFxType::Noise => "NOISE",
            ColorFxType::Crush => "CRUSH",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BeatFxType {
    Echo,
    Delay,
    Spiral,
    Reverb,
    Trans,
    Flanger,
    Phaser,
    Roll,
    VinylBrake,
}

impl BeatFxType {
    pub const ALL: [BeatFxType; 9] = [
        BeatFxType::Echo,
        BeatFxType::Delay,
        BeatFxType::Spiral,
        BeatFxType::Reverb,
        BeatFxType::Trans,
        BeatFxType::Flanger,
        BeatFxType::Phaser,
        BeatFxType::Roll,
        BeatFxType::VinylBrake,
    ];

    pub fn label(self) -> &'static str {
        match self {
            BeatFxType::Echo => "ECHO",
            BeatFxType::Delay => "DELAY",
            BeatFxType::Spiral => "SPIRAL",
            BeatFxType::Reverb => "REVERB",
            BeatFxType::Trans => "TRANS",
            BeatFxType::Flanger => "FLANGER",
            BeatFxType::Phaser => "PHASER",
            BeatFxType::Roll => "ROLL",
            BeatFxType::VinylBrake => "V.BRAKE",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FxTarget {
    Ch1,
    Ch2,
    Ch12,
    Master,
}

impl FxTarget {
    pub fn label(self) -> &'static str {
        match self {
            FxTarget::Ch1 => "1",
            FxTarget::Ch2 => "2",
            FxTarget::Ch12 => "1+2",
            FxTarget::Master => "MST",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CrossfaderCurve {
    Thru,
    Smooth,
    Cut,
}

impl CrossfaderCurve {
    pub fn label(self) -> &'static str {
        match self {
            CrossfaderCurve::Thru => "THRU",
            CrossfaderCurve::Smooth => "SMOOTH",
            CrossfaderCurve::Cut => "CUT",
        }
    }
}

#[derive(Clone, Copy)]
pub struct BeatFxUnit {
    pub enabled: bool,
    pub fx_type: BeatFxType,
    pub target: FxTarget,
    pub beat_div: f32,
    pub depth: f32,
    pub freq_low: bool,
    pub freq_mid: bool,
    pub freq_hi: bool,
}

impl BeatFxUnit {
    pub fn new() -> Self {
        Self {
            enabled: false,
            fx_type: BeatFxType::Echo,
            target: FxTarget::Master,
            beat_div: 0.5,
            depth: 0.5,
            freq_low: false,
            freq_mid: true,
            freq_hi: true,
        }
    }
}

struct BeatFxProcessor {
    delay_buf: Vec<[f32; 2]>,
    write_pos: usize,
    roll_captured: usize,
    was_rolling: bool,
    lfo_phase: f32,
    brake_pos: f32,
    comb_bufs: [Vec<[f32; 2]>; 4],
    comb_idx: [usize; 4],
    ap_bufs: [Vec<[f32; 2]>; 2],
    ap_idx: [usize; 2],
    lp_l: f32,
    lp_r: f32,
    hp_l: f32,
    hp_r: f32,
}

impl BeatFxProcessor {
    fn new(sample_rate: usize) -> Self {
        let max_delay = (sample_rate * 4).max(192_000);
        let comb_lens = [
            (sample_rate as f32 * 0.0297) as usize,
            (sample_rate as f32 * 0.0371) as usize,
            (sample_rate as f32 * 0.0411) as usize,
            (sample_rate as f32 * 0.0437) as usize,
        ];
        let ap_lens = [
            (sample_rate as f32 * 0.0050) as usize,
            (sample_rate as f32 * 0.0017) as usize,
        ];
        Self {
            delay_buf: vec![[0.0, 0.0]; max_delay],
            write_pos: 0,
            roll_captured: 0,
            was_rolling: false,
            lfo_phase: 0.0,
            brake_pos: 0.0,
            comb_bufs: [
                vec![[0.0, 0.0]; comb_lens[0].max(64)],
                vec![[0.0, 0.0]; comb_lens[1].max(64)],
                vec![[0.0, 0.0]; comb_lens[2].max(64)],
                vec![[0.0, 0.0]; comb_lens[3].max(64)],
            ],
            comb_idx: [0; 4],
            ap_bufs: [
                vec![[0.0, 0.0]; ap_lens[0].max(32)],
                vec![[0.0, 0.0]; ap_lens[1].max(32)],
            ],
            ap_idx: [0; 2],
            lp_l: 0.0,
            lp_r: 0.0,
            hp_l: 0.0,
            hp_r: 0.0,
        }
    }

    fn process(&mut self, input: [f32; 2], unit: &BeatFxUnit, bpm: f32, sr: f32) -> [f32; 2] {
        let alpha_low = (TAU * 250.0 / sr).clamp(0.001, 0.99);
        let alpha_high = (TAU * 2500.0 / sr).clamp(0.001, 0.99);

        self.lp_l = sanitize(self.lp_l + alpha_low * (input[0] - self.lp_l));
        self.hp_l = sanitize(self.hp_l + alpha_high * (input[0] - self.hp_l));
        let hi_l = input[0] - self.hp_l;
        let mid_l = input[0] - self.lp_l - hi_l;
        let low_l = self.lp_l;

        self.lp_r = sanitize(self.lp_r + alpha_low * (input[1] - self.lp_r));
        self.hp_r = sanitize(self.hp_r + alpha_high * (input[1] - self.hp_r));
        let hi_r = input[1] - self.hp_r;
        let mid_r = input[1] - self.lp_r - hi_r;
        let low_r = self.lp_r;

        let mut send = [0.0_f32, 0.0_f32];
        let mut dry_bypass = [0.0_f32, 0.0_f32];

        if unit.freq_low {
            send[0] += low_l;
            send[1] += low_r;
        } else {
            dry_bypass[0] += low_l;
            dry_bypass[1] += low_r;
        }
        if unit.freq_mid {
            send[0] += mid_l;
            send[1] += mid_r;
        } else {
            dry_bypass[0] += mid_l;
            dry_bypass[1] += mid_r;
        }
        if unit.freq_hi {
            send[0] += hi_l;
            send[1] += hi_r;
        } else {
            dry_bypass[0] += hi_l;
            dry_bypass[1] += hi_r;
        }

        let buf_len = self.delay_buf.len();
        let safe_bpm = bpm.clamp(60.0, 220.0);
        let beat_samples = ((60.0 / safe_bpm) * unit.beat_div * sr)
            .round()
            .clamp(64.0, (buf_len - 4) as f32) as usize;

        if !unit.enabled || unit.depth <= 0.005 {
            self.was_rolling = false;
            self.roll_captured = 0;
            self.brake_pos = 0.0;
            self.delay_buf[self.write_pos] = [send[0] * 0.2, send[1] * 0.2];
            self.write_pos = (self.write_pos + 1) % buf_len;
            return input;
        }

        let wet = unit.depth.clamp(0.0, 1.0);
        let processed_send = match unit.fx_type {
            BeatFxType::Echo | BeatFxType::Delay | BeatFxType::Spiral => {
                self.was_rolling = false;
                let fb = match unit.fx_type {
                    BeatFxType::Delay => 0.28,
                    BeatFxType::Echo => 0.50,
                    _ => 0.68,
                };
                let delay_l = beat_samples;
                let delay_r = if unit.fx_type == BeatFxType::Spiral {
                    ((beat_samples as f32 * 0.75) as usize).max(64)
                } else {
                    beat_samples
                };
                let read_l = (self.write_pos + buf_len - delay_l) % buf_len;
                let read_r = (self.write_pos + buf_len - delay_r) % buf_len;
                let d_l = self.delay_buf[read_l][0];
                let d_r = self.delay_buf[read_r][1];
                self.delay_buf[self.write_pos] = [
                    soft_limit(send[0] + d_l * fb),
                    soft_limit(send[1] + d_r * fb),
                ];
                self.write_pos = (self.write_pos + 1) % buf_len;
                [send[0] + d_l * wet, send[1] + d_r * wet]
            }
            BeatFxType::Roll => {
                if !self.was_rolling {
                    self.was_rolling = true;
                    self.roll_captured = 0;
                }
                if self.roll_captured < beat_samples {
                    self.delay_buf[self.roll_captured] = send;
                    self.roll_captured += 1;
                    send
                } else {
                    let idx = self.roll_captured % beat_samples;
                    let looped = self.delay_buf[idx];
                    self.roll_captured += 1;
                    [
                        send[0] * (1.0 - wet) + looped[0] * wet,
                        send[1] * (1.0 - wet) + looped[1] * wet,
                    ]
                }
            }
            BeatFxType::VinylBrake => {
                self.delay_buf[self.write_pos] = send;
                let brake_len = (beat_samples as f32 * 2.0).max(2048.0);
                let progress = (self.brake_pos / brake_len).clamp(0.0, 1.0);
                let speed_curve = (1.0 - progress).max(0.0);
                self.brake_pos += speed_curve * wet;
                let back_offset = (self.brake_pos as usize).min(buf_len - 2);
                let read_pos = (self.write_pos + buf_len - back_offset) % buf_len;
                self.write_pos = (self.write_pos + 1) % buf_len;
                let brk = self.delay_buf[read_pos];
                [
                    send[0] * (1.0 - wet) + brk[0] * wet * speed_curve,
                    send[1] * (1.0 - wet) + brk[1] * wet * speed_curve,
                ]
            }
            BeatFxType::Flanger | BeatFxType::Phaser => {
                self.was_rolling = false;
                self.delay_buf[self.write_pos] = send;
                let lfo_hz = (safe_bpm / 60.0) / unit.beat_div.max(0.25);
                self.lfo_phase = (self.lfo_phase + lfo_hz / sr) % 1.0;
                let mod_val = 0.5 + 0.5 * (self.lfo_phase * TAU).sin();
                let base_ms = if unit.fx_type == BeatFxType::Flanger {
                    0.0008 + mod_val * 0.0065
                } else {
                    0.002 + mod_val * 0.012
                };
                let mod_delay = (sr * base_ms) as usize;
                let read_pos = (self.write_pos + buf_len - mod_delay.max(2)) % buf_len;
                let delayed = self.delay_buf[read_pos];
                let fb = if unit.fx_type == BeatFxType::Flanger {
                    0.52
                } else {
                    -0.45
                };
                self.delay_buf[self.write_pos] = [
                    soft_limit(send[0] + delayed[0] * fb),
                    soft_limit(send[1] + delayed[1] * fb),
                ];
                self.write_pos = (self.write_pos + 1) % buf_len;
                [
                    send[0] * (1.0 - wet * 0.4) + delayed[0] * wet * 0.85,
                    send[1] * (1.0 - wet * 0.4) + delayed[1] * wet * 0.85,
                ]
            }
            BeatFxType::Trans => {
                self.was_rolling = false;
                self.write_pos = (self.write_pos + 1) % buf_len;
                let gate_hz = (safe_bpm / 60.0) / unit.beat_div.max(0.125);
                self.lfo_phase = (self.lfo_phase + gate_hz / sr) % 1.0;
                let gate = if self.lfo_phase < 0.52 {
                    1.0
                } else {
                    (1.0 - wet).max(0.0)
                };
                [send[0] * gate, send[1] * gate]
            }
            BeatFxType::Reverb => {
                self.was_rolling = false;
                self.write_pos = (self.write_pos + 1) % buf_len;
                let mut acc_l = 0.0_f32;
                let mut acc_r = 0.0_f32;
                let fb = 0.82_f32;
                for c in 0..4 {
                    let clen = self.comb_bufs[c].len();
                    let ci = self.comb_idx[c];
                    let y = self.comb_bufs[c][ci];
                    self.comb_bufs[c][ci] = [
                        soft_limit(send[0] + y[0] * fb),
                        soft_limit(send[1] + y[1] * fb),
                    ];
                    self.comb_idx[c] = (ci + 1) % clen;
                    acc_l += y[0];
                    acc_r += y[1];
                }
                let mut rev = [acc_l * 0.25, acc_r * 0.25];
                for a in 0..2 {
                    let alen = self.ap_bufs[a].len();
                    let ai = self.ap_idx[a];
                    let buf_out = self.ap_bufs[a][ai];
                    let next_in = [rev[0] + buf_out[0] * 0.5, rev[1] + buf_out[1] * 0.5];
                    self.ap_bufs[a][ai] = next_in;
                    self.ap_idx[a] = (ai + 1) % alen;
                    rev = [buf_out[0] - next_in[0] * 0.5, buf_out[1] - next_in[1] * 0.5];
                }
                [send[0] + rev[0] * wet * 0.9, send[1] + rev[1] * wet * 0.9]
            }
        };

        [
            soft_limit(dry_bypass[0] + processed_send[0]),
            soft_limit(dry_bypass[1] + processed_send[1]),
        ]
    }
}

pub struct FourBandEq {
    lp_low_l: f32,
    lp_low_r: f32,
    lp_mid1_l: f32,
    lp_mid1_r: f32,
    hp_hi_l: f32,
    hp_hi_r: f32,
    smooth_low: f32,
    smooth_lmid: f32,
    smooth_hmid: f32,
    smooth_hi: f32,
}

impl FourBandEq {
    pub fn new() -> Self {
        Self {
            lp_low_l: 0.0,
            lp_low_r: 0.0,
            lp_mid1_l: 0.0,
            lp_mid1_r: 0.0,
            hp_hi_l: 0.0,
            hp_hi_r: 0.0,
            smooth_low: 1.0,
            smooth_lmid: 1.0,
            smooth_hmid: 1.0,
            smooth_hi: 1.0,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn process(
        &mut self,
        input: [f32; 2],
        low: f32,
        low_mid: f32,
        hi_mid: f32,
        hi: f32,
        isolator_mode: bool,
        sr: f32,
    ) -> [f32; 2] {
        let safe_sr = sr.max(8_000.0);
        let a_low = (TAU * 220.0 / safe_sr).clamp(0.001, 0.99);
        let a_mid = (TAU * 1100.0 / safe_sr).clamp(0.001, 0.99);
        let a_hi = (TAU * 3600.0 / safe_sr).clamp(0.001, 0.99);

        let shape = |g: f32| -> f32 {
            let clamped = g.max(0.0);
            if isolator_mode {
                clamped.powf(1.35)
            } else {
                clamped
            }
        };

        let g_smooth = (1.0 - (-TAU * 35.0 / safe_sr).exp()).clamp(0.0005, 0.25);
        self.smooth_low += g_smooth * (shape(low) - self.smooth_low);
        self.smooth_lmid += g_smooth * (shape(low_mid) - self.smooth_lmid);
        self.smooth_hmid += g_smooth * (shape(hi_mid) - self.smooth_hmid);
        self.smooth_hi += g_smooth * (shape(hi) - self.smooth_hi);

        let gl = self.smooth_low;
        let glm = self.smooth_lmid;
        let ghm = self.smooth_hmid;
        let gh = self.smooth_hi;

        self.lp_low_l = sanitize(self.lp_low_l + a_low * (input[0] - self.lp_low_l));
        self.lp_mid1_l = sanitize(self.lp_mid1_l + a_mid * (input[0] - self.lp_mid1_l));
        self.hp_hi_l = sanitize(self.hp_hi_l + a_hi * (input[0] - self.hp_hi_l));
        let b_low_l = self.lp_low_l;
        let b_lmid_l = self.lp_mid1_l - self.lp_low_l;
        let b_hi_l = input[0] - self.hp_hi_l;
        let b_hmid_l = input[0] - b_low_l - b_lmid_l - b_hi_l;
        let out_l = b_low_l * gl + b_lmid_l * glm + b_hmid_l * ghm + b_hi_l * gh;

        self.lp_low_r = sanitize(self.lp_low_r + a_low * (input[1] - self.lp_low_r));
        self.lp_mid1_r = sanitize(self.lp_mid1_r + a_mid * (input[1] - self.lp_mid1_r));
        self.hp_hi_r = sanitize(self.hp_hi_r + a_hi * (input[1] - self.hp_hi_r));
        let b_low_r = self.lp_low_r;
        let b_lmid_r = self.lp_mid1_r - self.lp_low_r;
        let b_hi_r = input[1] - self.hp_hi_r;
        let b_hmid_r = input[1] - b_low_r - b_lmid_r - b_hi_r;
        let out_r = b_low_r * gl + b_lmid_r * glm + b_hmid_r * ghm + b_hi_r * gh;

        [out_l, out_r]
    }
}

pub struct ColorFxProcessor {
    // State Cytomic SVF (ZDF/TPT) — stabil saat cutoff disapu cepat
    svf_ic1_l: f32,
    svf_ic2_l: f32,
    svf_ic1_r: f32,
    svf_ic2_r: f32,
    last_fx_type: ColorFxType,
    last_is_neg: bool,
    // Per-sample smoothing untuk knob & parameter
    smooth_knob: f32,
    smooth_param: f32,
    // Buffer Echo / Space terpisah + feedback damping
    echo_buf: Vec<[f32; 2]>,
    echo_pos: usize,
    echo_lp_l: f32,
    echo_lp_r: f32,
    // State Noise stereo terpisah
    noise_lp_l: f32,
    noise_lp_r: f32,
    noise_seed: u32,
    // State Crush
    crush_hold: [f32; 2],
    crush_cnt: usize,
}

impl ColorFxProcessor {
    pub fn new() -> Self {
        Self {
            svf_ic1_l: 0.0,
            svf_ic2_l: 0.0,
            svf_ic1_r: 0.0,
            svf_ic2_r: 0.0,
            last_fx_type: ColorFxType::Filter,
            last_is_neg: false,
            smooth_knob: 0.0,
            smooth_param: 0.5,
            echo_buf: vec![[0.0, 0.0]; 65536],
            echo_pos: 0,
            echo_lp_l: 0.0,
            echo_lp_r: 0.0,
            noise_lp_l: 0.0,
            noise_lp_r: 0.0,
            noise_seed: 0x1234_5678,
            crush_hold: [0.0, 0.0],
            crush_cnt: 0,
        }
    }

    #[inline]
    fn reset_svf(&mut self) {
        self.svf_ic1_l = 0.0;
        self.svf_ic2_l = 0.0;
        self.svf_ic1_r = 0.0;
        self.svf_ic2_r = 0.0;
    }

    pub fn process(
        &mut self,
        input: [f32; 2],
        fx_type: ColorFxType,
        knob: f32,
        param: f32,
        bpm: f32,
        sr: f32,
    ) -> [f32; 2] {
        let safe_sr = sr.max(8_000.0);
        let target_knob = if knob.is_finite() {
            knob.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let target_param = if param.is_finite() {
            param.clamp(0.0, 1.0)
        } else {
            0.5
        };

        // Reset seluruh state saat user mengganti jenis Sound Color FX
        if fx_type != self.last_fx_type {
            self.reset_svf();
            self.echo_buf.fill([0.0, 0.0]);
            self.echo_pos = 0;
            self.echo_lp_l = 0.0;
            self.echo_lp_r = 0.0;
            self.noise_lp_l = 0.0;
            self.noise_lp_r = 0.0;
            self.crush_hold = input;
            self.crush_cnt = 0;
            self.smooth_knob = 0.0;
            self.smooth_param = target_param;
            self.last_fx_type = fx_type;
            self.last_is_neg = target_knob < 0.0;
        }

        // One-pole parameter smoothing (~7.2 ms) untuk menghilangkan zipper noise & pop
        let c_smooth = (1.0 - (-TAU * 22.0 / safe_sr).exp()).clamp(0.0005, 0.25);
        self.smooth_knob += c_smooth * (target_knob - self.smooth_knob);
        self.smooth_param += c_smooth * (target_param - self.smooth_param);

        let mag = self.smooth_knob.abs();
        let p = self.smooth_param;

        match fx_type {
            ColorFxType::Filter => {
                if mag <= 0.015 {
                    self.reset_svf();
                    return input;
                }

                let is_lpf = self.smooth_knob < 0.0;
                if is_lpf != self.last_is_neg {
                    self.reset_svf();
                    self.last_is_neg = is_lpf;
                }

                // Fade wet mulus dari titik tengah (0.015..0.16) agar tidak ada lonjakan awal
                let mix = smoothstep(0.015, 0.16, mag);
                let t_freq = ((mag - 0.015) / (1.0 - 0.015)).clamp(0.0, 1.0);
                let cutoff = if is_lpf {
                    18_500.0 * (100.0_f32 / 18_500.0).powf(t_freq.powf(0.90))
                } else {
                    25.0 * (8_500.0_f32 / 25.0).powf(t_freq.powf(1.05))
                }
                .clamp(22.0, (safe_sr * 0.44).min(18_500.0));

                // Redam resonansi di sub-bass (<220 Hz) dan treble ekstrem (>10 kHz)
                let low_damp = ((cutoff - 35.0) / 185.0).clamp(0.15, 1.0);
                let hi_damp = ((16_000.0 - cutoff) / 6_000.0).clamp(0.25, 1.0);
                // Q naik bertahap bersama mix — tidak pernah langsung melonjak dari tengah
                let q = 0.707_106_77 + p * 2.5 * mix * low_damp * hi_damp;

                let g = (PI * cutoff / safe_sr).tan();
                let k = 1.0 / q;
                let a1 = 1.0 / (1.0 + g * (g + k));
                let a2 = g * a1;
                let a3 = g * a2;
                let comp = 1.0 / (1.0 + 0.14 * (q - 0.707_106_77));

                let (v1_l, v2_l) =
                    svf_step(input[0], a1, a2, a3, &mut self.svf_ic1_l, &mut self.svf_ic2_l);
                let (v1_r, v2_r) =
                    svf_step(input[1], a1, a2, a3, &mut self.svf_ic1_r, &mut self.svf_ic2_r);

                let wet_l = if is_lpf {
                    v2_l
                } else {
                    input[0] - k * v1_l - v2_l
                };
                let wet_r = if is_lpf {
                    v2_r
                } else {
                    input[1] - k * v1_r - v2_r
                };

                [
                    soft_limit(input[0] + (wet_l * comp - input[0]) * mix),
                    soft_limit(input[1] + (wet_r * comp - input[1]) * mix),
                ]
            }
            ColorFxType::Sweep => {
                if mag <= 0.015 {
                    self.reset_svf();
                    return input;
                }

                let is_notch = self.smooth_knob < 0.0;
                if is_notch != self.last_is_neg {
                    self.reset_svf();
                    self.last_is_neg = is_notch;
                }

                let mix = smoothstep(0.015, 0.16, mag);
                let t = ((mag - 0.015) / (1.0 - 0.015)).clamp(0.0, 1.0);

                let (cutoff, q) = if is_notch {
                    (
                        (2_800.0 * (180.0_f32 / 2_800.0).powf(t)).clamp(60.0, safe_sr * 0.42),
                        0.9 + p * 1.6 * mix,
                    )
                } else {
                    (
                        (220.0 * (6_500.0_f32 / 220.0).powf(t)).clamp(60.0, safe_sr * 0.42),
                        1.0 + p * 2.2 * mix,
                    )
                };

                let g = (PI * cutoff / safe_sr).tan();
                let k = 1.0 / q;
                let a1 = 1.0 / (1.0 + g * (g + k));
                let a2 = g * a1;
                let a3 = g * a2;

                let (v1_l, _) =
                    svf_step(input[0], a1, a2, a3, &mut self.svf_ic1_l, &mut self.svf_ic2_l);
                let (v1_r, _) =
                    svf_step(input[1], a1, a2, a3, &mut self.svf_ic1_r, &mut self.svf_ic2_r);

                // Bandpass ternormalisasi (k * v1) agar puncak resonansi tetap unity gain
                let (wet_l, wet_r) = if is_notch {
                    (
                        (input[0] - k * v1_l) * (1.0 - 0.15 * t),
                        (input[1] - k * v1_r) * (1.0 - 0.15 * t),
                    )
                } else {
                    (k * v1_l * 1.15, k * v1_r * 1.15)
                };

                [
                    soft_limit(input[0] + (wet_l - input[0]) * mix),
                    soft_limit(input[1] + (wet_r - input[1]) * mix),
                ]
            }
            ColorFxType::DubEcho | ColorFxType::Space => {
                let len = self.echo_buf.len();
                let d_samples = if fx_type == ColorFxType::DubEcho {
                    ((60.0 / bpm.clamp(60.0, 220.0)) * 0.5 * safe_sr) as usize
                } else {
                    (safe_sr * (0.045 + p * 0.08)) as usize
                }
                .clamp(64, len - 2);

                let r_pos = (self.echo_pos + len - d_samples) % len;
                let d = self.echo_buf[r_pos];

                if mag <= 0.015 {
                    self.echo_lp_l = sanitize(self.echo_lp_l * 0.5);
                    self.echo_lp_r = sanitize(self.echo_lp_r * 0.5);
                    self.echo_buf[self.echo_pos] = [d[0] * 0.5, d[1] * 0.5];
                    self.echo_pos = (self.echo_pos + 1) % len;
                    return input;
                }

                // Lowpass damping di jalur feedback agar echo hangat & tidak pernah pecah
                self.echo_lp_l = sanitize(self.echo_lp_l + 0.35 * (d[0] - self.echo_lp_l));
                self.echo_lp_r = sanitize(self.echo_lp_r + 0.35 * (d[1] - self.echo_lp_r));

                let mix = smoothstep(0.015, 0.16, mag) * mag;
                let fb = 0.32 + p * 0.42;
                self.echo_buf[self.echo_pos] = [
                    soft_limit(input[0] * mix + self.echo_lp_l * fb),
                    soft_limit(input[1] * mix + self.echo_lp_r * fb),
                ];
                self.echo_pos = (self.echo_pos + 1) % len;

                [
                    soft_limit(input[0] + self.echo_lp_l * mix * 0.78),
                    soft_limit(input[1] + self.echo_lp_r * mix * 0.78),
                ]
            }
            ColorFxType::Noise => {
                if mag <= 0.015 {
                    self.noise_lp_l = 0.0;
                    self.noise_lp_r = 0.0;
                    return input;
                }

                self.noise_seed = self
                    .noise_seed
                    .wrapping_mul(1_664_525)
                    .wrapping_add(1_013_904_223);
                let white_l = ((self.noise_seed >> 9) as f32 / (1u32 << 23) as f32) * 2.0 - 1.0;

                self.noise_seed = self
                    .noise_seed
                    .wrapping_mul(1_664_525)
                    .wrapping_add(1_013_904_223);
                let white_r = ((self.noise_seed >> 9) as f32 / (1u32 << 23) as f32) * 2.0 - 1.0;

                let alpha = (0.02 + mag * 0.65).clamp(0.01, 0.9);
                self.noise_lp_l = sanitize(self.noise_lp_l + alpha * (white_l - self.noise_lp_l));
                self.noise_lp_r = sanitize(self.noise_lp_r + alpha * (white_r - self.noise_lp_r));

                let mix = smoothstep(0.015, 0.18, mag);
                let n_gain = mix * mag * (0.12 + p * 0.32);
                [
                    soft_limit(input[0] + self.noise_lp_l * n_gain),
                    soft_limit(input[1] + self.noise_lp_r * n_gain),
                ]
            }
            ColorFxType::Crush => {
                if mag <= 0.015 {
                    self.crush_cnt = 0;
                    self.crush_hold = input;
                    return input;
                }

                let mix = smoothstep(0.015, 0.18, mag);
                let hold_step = (1.0 + mag * (6.0 + p * 22.0)).round() as usize;
                if self.crush_cnt == 0 {
                    let levels = (32.0 - mag * 26.0).max(3.0);
                    self.crush_hold = [
                        (input[0] * levels).round() / levels,
                        (input[1] * levels).round() / levels,
                    ];
                }
                self.crush_cnt = (self.crush_cnt + 1) % hold_step.max(1);
                [
                    soft_limit(input[0] + (self.crush_hold[0] - input[0]) * mix),
                    soft_limit(input[1] + (self.crush_hold[1] - input[1]) * mix),
                ]
            }
        }
    }
}

pub struct DeckState {
    pub track: Option<Arc<TrackData>>,
    pub is_playing: bool,
    pub position: f64,
    pub slip_position: f64,
    pub cue_position: f64,
    pub hot_cues: [Option<f64>; 8],
    pub memory_cues: Vec<f64>,

    // CDJ-3000 Modes & Quantize
    pub quantize: bool,
    pub master_tempo: bool,
    pub slip_mode: bool,
    pub vinyl_mode: bool,
    pub jog_feel: f32,          // 0.0 = Light (long backspin), 1.0 = Heavy
    pub vinyl_release_sec: f32, // 0.01..1.5s Brake/Release time
    pub key_shift: i32,

    // Loop State
    pub loop_active: bool,
    pub loop_start: f64,
    pub loop_end: f64,
    pub loop_beats: f32,

    // BPM & Tempo
    pub manual_bpm: f32,
    pub beat_offset_samples: f64,
    pub speed: f32,
    pub tempo_range: f32,

    // DJM-A10 Channel Strip
    pub trim: f32,
    pub volume: f32,
    pub eq_low: f32,
    pub eq_low_mid: f32,
    pub eq_hi_mid: f32,
    pub eq_high: f32,
    pub kill_low: bool,
    pub kill_mid: bool,
    pub kill_hi: bool,
    pub compressor: f32,
    pub color_fx: f32,
    pub channel_peak: f32,

    // Dual-Zone Jog Wheel Physics
    pub jog_touch_zone: JogTouchZone,
    pub is_scratching: bool,
    pub scratch_velocity: f32,
    pub pitch_bend: f32,
    pub platter_velocity: f32,
    pub platter_visual_angle: f32,
    grain_phase: f32,
    comp_env: f32,

    eq_4band: FourBandEq,
    color_proc: ColorFxProcessor,
}

impl DeckState {
    pub fn new() -> Self {
        Self {
            track: None,
            is_playing: false,
            position: 0.0,
            slip_position: 0.0,
            cue_position: 0.0,
            hot_cues: [None; 8],
            memory_cues: Vec::new(),
            quantize: true,
            master_tempo: true,
            slip_mode: false,
            vinyl_mode: true,
            jog_feel: 0.25,
            vinyl_release_sec: 0.25,
            key_shift: 0,
            loop_active: false,
            loop_start: 0.0,
            loop_end: 0.0,
            loop_beats: 4.0,
            manual_bpm: 128.0,
            beat_offset_samples: 0.0,
            speed: 1.0,
            tempo_range: 0.16,
            trim: 1.0,
            volume: 0.85,
            eq_low: 1.0,
            eq_low_mid: 1.0,
            eq_hi_mid: 1.0,
            eq_high: 1.0,
            kill_low: false,
            kill_mid: false,
            kill_hi: false,
            compressor: 0.0,
            color_fx: 0.0,
            channel_peak: 0.0,
            jog_touch_zone: JogTouchZone::None,
            is_scratching: false,
            scratch_velocity: 0.0,
            pitch_bend: 0.0,
            platter_velocity: 0.0,
            platter_visual_angle: 0.0,
            grain_phase: 0.0,
            comp_env: 0.0,
            eq_4band: FourBandEq::new(),
            color_proc: ColorFxProcessor::new(),
        }
    }

    pub fn load_track(&mut self, track: TrackData) {
        self.manual_bpm = track.base_bpm;
        self.beat_offset_samples = track.first_beat_sample;
        self.track = Some(Arc::new(track));
        self.is_playing = false;
        self.position = 0.0;
        self.slip_position = 0.0;
        self.cue_position = 0.0;
        self.hot_cues = [None; 8];
        self.memory_cues.clear();
        self.key_shift = 0;
        self.loop_active = false;
        self.loop_start = 0.0;
        self.loop_end = 0.0;
        self.channel_peak = 0.0;
        self.jog_touch_zone = JogTouchZone::None;
        self.is_scratching = false;
        self.scratch_velocity = 0.0;
        self.pitch_bend = 0.0;
        self.platter_velocity = 0.0;
        self.platter_visual_angle = 0.0;
        self.grain_phase = 0.0;
        self.comp_env = 0.0;
        self.eq_4band = FourBandEq::new();
        self.color_proc = ColorFxProcessor::new();
    }

    pub fn effective_bpm(&self) -> f32 {
        if self.track.is_some() {
            self.manual_bpm * (self.speed + self.pitch_bend)
        } else {
            0.0
        }
    }

    pub fn displayed_key(&self) -> String {
        let Some(track) = &self.track else {
            return "--".to_string();
        };
        if self.key_shift == 0 {
            return track.camelot_key.clone();
        }
        let is_major = track.camelot_key.ends_with('B');
        let new_pc = ((track.pitch_class as i32 + self.key_shift).rem_euclid(12)) as u8;
        pitch_class_to_camelot(new_pc, is_major)
    }

    pub fn samples_per_beat(&self) -> f64 {
        let Some(track) = &self.track else {
            return 22050.0;
        };
        let bpm = self.manual_bpm.max(40.0) as f64;
        (60.0 / bpm) * track.sample_rate as f64
    }

    pub fn snap_to_grid(&self, pos: f64) -> f64 {
        if !self.quantize {
            return pos;
        }
        let spb = self.samples_per_beat();
        let grid_step = spb * 0.25; // 1/4 beat quantize resolution
        let rel = pos - self.beat_offset_samples;
        let snapped = (rel / grid_step).round() * grid_step + self.beat_offset_samples;
        snapped.max(0.0)
    }

    pub fn trigger_cue(&mut self) {
        if self.is_playing {
            self.is_playing = false;
            self.platter_velocity = 0.0;
            self.position = self.cue_position;
            self.slip_position = self.cue_position;
        } else {
            let snapped = self.snap_to_grid(self.position);
            self.position = snapped;
            self.cue_position = snapped;
        }
    }

    pub fn store_memory_cue(&mut self) {
        let Some(track) = &self.track else {
            return;
        };
        let max_len = (track.samples.len().saturating_sub(1)) as f64;
        let pos = self.snap_to_grid(self.position).clamp(0.0, max_len);
        if !self.memory_cues.iter().any(|&c| (c - pos).abs() < 400.0) {
            self.memory_cues.push(pos);
            self.memory_cues
                .sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        }
    }

    pub fn jump_memory_cue(&mut self, forward: bool) {
        if self.memory_cues.is_empty() {
            return;
        }
        let target = if forward {
            self.memory_cues
                .iter()
                .copied()
                .find(|&c| c > self.position + 1500.0)
                .unwrap_or(self.memory_cues[0])
        } else {
            self.memory_cues
                .iter()
                .rev()
                .copied()
                .find(|&c| c < self.position - 1500.0)
                .unwrap_or(*self.memory_cues.last().unwrap())
        };
        self.position = target;
        if !self.slip_mode {
            self.slip_position = target;
        }
    }

    pub fn trigger_hot_cue(&mut self, idx: usize, delete_mode: bool) {
        let Some(track) = &self.track else {
            return;
        };
        if idx >= 8 {
            return;
        }
        if delete_mode {
            self.hot_cues[idx] = None;
            return;
        }
        if let Some(pos) = self.hot_cues[idx] {
            let clamped = pos.clamp(0.0, (track.samples.len().saturating_sub(1)) as f64);
            self.position = clamped;
            if !self.slip_mode {
                self.slip_position = clamped;
            }
        } else {
            let max_len = (track.samples.len().saturating_sub(1)) as f64;
            let snapped = self.snap_to_grid(self.position).clamp(0.0, max_len);
            self.hot_cues[idx] = Some(snapped);
        }
    }

    pub fn set_auto_loop(&mut self, beats: f32) {
        let Some(track) = &self.track else {
            return;
        };
        let spb = self.samples_per_beat();
        let len = spb * beats as f64;
        let max_len = (track.samples.len().saturating_sub(1)) as f64;
        let start = self.snap_to_grid(self.position).clamp(0.0, max_len);
        self.loop_beats = beats;
        self.loop_start = start;
        self.loop_end = (start + len).min(max_len);
        self.loop_active = self.loop_end > self.loop_start + 100.0;
    }

    pub fn exit_loop(&mut self) {
        self.loop_active = false;
        if self.slip_mode {
            self.position = self.slip_position;
        }
    }

    pub fn halve_loop(&mut self) {
        if self.loop_active {
            let half = (self.loop_end - self.loop_start) * 0.5;
            if half > 200.0 {
                self.loop_end = self.loop_start + half;
                self.loop_beats *= 0.5;
            }
        } else {
            self.set_auto_loop((self.loop_beats * 0.5).max(0.25));
        }
    }

    pub fn double_loop(&mut self) {
        let Some(track) = &self.track else {
            return;
        };
        let max_len = (track.samples.len().saturating_sub(1)) as f64;
        if self.loop_active {
            let len = (self.loop_end - self.loop_start) * 2.0;
            self.loop_end = (self.loop_start + len).min(max_len);
            self.loop_beats *= 2.0;
        } else {
            self.set_auto_loop((self.loop_beats * 2.0).min(16.0));
        }
    }

    pub fn beat_jump(&mut self, beats: f32) {
        let Some(track) = &self.track else {
            return;
        };
        let delta = self.samples_per_beat() * beats as f64;
        let max_len = (track.samples.len().saturating_sub(1)) as f64;
        self.position = (self.position + delta).clamp(0.0, max_len);
        if !self.slip_mode {
            self.slip_position = self.position;
        }
        if self.loop_active {
            let loop_len = self.loop_end - self.loop_start;
            self.loop_start = (self.loop_start + delta).clamp(0.0, (max_len - loop_len).max(0.0));
            self.loop_end = (self.loop_start + loop_len).min(max_len);
        }
    }

    #[inline]
    fn sample_interp(samples: &[[f32; 2]], pos: f64) -> [f32; 2] {
        let max_idx = samples.len().saturating_sub(1);
        let clamped = pos.clamp(0.0, max_idx as f64);
        let idx = clamped as usize;
        let frac = (clamped - idx as f64) as f32;
        let s0 = samples[idx];
        let s1 = samples.get(idx + 1).copied().unwrap_or(s0);
        [
            s0[0] + (s1[0] - s0[0]) * frac,
            s0[1] + (s1[1] - s0[1]) * frac,
        ]
    }

    #[allow(clippy::too_many_arguments)]
    fn next_sample(
        &mut self,
        output_sr: f32,
        four_band_mode: bool,
        isolator_mode: bool,
        color_type: ColorFxType,
        color_param: f32,
    ) -> [f32; 2] {
        let Some(track) = &self.track else {
            return [0.0, 0.0];
        };
        if track.samples.is_empty() {
            return [0.0, 0.0];
        }

        let max_idx = track.samples.len().saturating_sub(1);

        // Slip Mode: ghost playhead terus berjalan di latar belakang
        if self.is_playing {
            let normal_step = (track.sample_rate as f64 / output_sr as f64) * self.speed as f64;
            self.slip_position += normal_step.max(0.0);
            if self.slip_position >= max_idx as f64 {
                self.slip_position = 0.0;
            }
        } else {
            self.slip_position = self.position;
        }

        // === REALISTIC CDJ-3000 PLATTER INERTIA, BACKSPIN & VINYL BRAKE ===
        let holding_vinyl = self.is_scratching && self.vinyl_mode;
        if holding_vinyl {
            // Tangan menyentuh top platter: respons scratch langsung & presisi
            self.platter_velocity += 0.25 * (self.scratch_velocity - self.platter_velocity);
        } else {
            let target_vel = if self.is_playing {
                self.speed + self.pitch_bend
            } else {
                0.0
            };

            // Jog Feel (0.0=Light -> koefisien inersia panjang, 1.0=Heavy -> cepat kembali)
            let feel_mult = 1.65 - 0.95 * self.jog_feel.clamp(0.0, 1.0);
            let time_const = if self.is_playing {
                (self.vinyl_release_sec.max(0.02) * feel_mult).clamp(0.02, 2.2)
            } else {
                self.vinyl_release_sec.clamp(0.008, 1.8)
            };
            let coeff = (1.0 / (time_const * output_sr)).clamp(0.00008, 0.08);
            self.platter_velocity += coeff * (target_vel - self.platter_velocity);
        }

        let active_rate = self.platter_velocity;

        // Perbarui sudut visual platter (33 1/3 RPM = 0.5555 rot/sec)
        self.platter_visual_angle =
            (self.platter_visual_angle + (active_rate * 0.5555 * TAU) / output_sr).rem_euclid(TAU);

        if active_rate.abs() < 0.003 && !self.is_playing && !holding_vinyl {
            self.platter_velocity = 0.0;
            return [0.0, 0.0];
        }
        if active_rate.abs() < 0.003 {
            return [0.0, 0.0];
        }

        if !holding_vinyl
            && self.loop_active
            && self.loop_end > self.loop_start + 100.0
            && self.position >= self.loop_end
        {
            let loop_len = self.loop_end - self.loop_start;
            self.position = self.loop_start + ((self.position - self.loop_end) % loop_len);
        }

        let semitone_ratio = 2.0_f32.powf(self.key_shift as f32 / 12.0);
        let pitch_ratio = if holding_vinyl || (active_rate - (self.speed + self.pitch_bend)).abs() > 0.25 {
            active_rate
        } else if self.master_tempo {
            semitone_ratio
        } else {
            active_rate * semitone_ratio
        };

        let use_grain = !holding_vinyl && (pitch_ratio - active_rate).abs() > 0.003;
        let raw_stereo = if !use_grain {
            Self::sample_interp(&track.samples, self.position)
        } else {
            let grain_len = 2048.0_f32;
            let delta_rate = pitch_ratio - active_rate;
            self.grain_phase = (self.grain_phase + delta_rate.abs() / grain_len).fract();
            let p0 = self.grain_phase;
            let p1 = (p0 + 0.5).fract();
            let (off0, off1) = if delta_rate >= 0.0 {
                (-grain_len + p0 * grain_len, -grain_len + p1 * grain_len)
            } else {
                (-p0 * grain_len, -p1 * grain_len)
            };
            let w0 = 0.5 * (1.0 - (TAU * p0).cos());
            let w1 = 1.0 - w0;
            let g0 = Self::sample_interp(&track.samples, self.position + off0 as f64);
            let g1 = Self::sample_interp(&track.samples, self.position + off1 as f64);
            [g0[0] * w0 + g1[0] * w1, g0[1] * w0 + g1[1] * w1]
        };

        let step = (track.sample_rate as f64 / output_sr as f64) * active_rate as f64;
        self.position += step;

        if self.position < 0.0 {
            self.position = 0.0;
            if !holding_vinyl && self.platter_velocity < 0.0 {
                self.platter_velocity = 0.0;
            }
        } else if self.position >= max_idx as f64 {
            if holding_vinyl {
                self.position = max_idx as f64;
            } else {
                self.is_playing = false;
                self.position = 0.0;
                self.slip_position = 0.0;
                self.platter_velocity = 0.0;
            }
        }

        let mut sig = [raw_stereo[0] * self.trim, raw_stereo[1] * self.trim];

        if self.compressor > 0.01 {
            let level = sig[0].abs().max(sig[1].abs());
            self.comp_env = self.comp_env * 0.992 + level * 0.008;
            let boost = 1.0 + self.compressor * (0.65 / (self.comp_env + 0.25)).min(1.65);
            sig[0] = (sig[0] * boost).tanh();
            sig[1] = (sig[1] * boost).tanh();
        }

        let g_low = if self.kill_low { 0.0 } else { self.eq_low };
        let g_lmid = if self.kill_mid { 0.0 } else { self.eq_low_mid };
        let g_hmid = if self.kill_mid {
            0.0
        } else if four_band_mode {
            self.eq_hi_mid
        } else {
            self.eq_low_mid
        };
        let g_hi = if self.kill_hi { 0.0 } else { self.eq_high };

        let eq_out = self
            .eq_4band
            .process(sig, g_low, g_lmid, g_hmid, g_hi, isolator_mode, output_sr);

        let bpm = self.effective_bpm().max(70.0);
        let fx_out =
            self.color_proc
                .process(eq_out, color_type, self.color_fx, color_param, bpm, output_sr);

        [fx_out[0] * self.volume, fx_out[1] * self.volume]
    }
}

pub struct MixerState {
    pub deck_a: DeckState,
    pub deck_b: DeckState,
    pub master_deck_is_b: bool,

    // DJM-A10 EQ & Sound Color FX
    pub four_band_mode: bool,
    pub isolator_mode: bool,
    pub color_fx_type: ColorFxType,
    pub color_fx_param: f32,

    // DJM-A10 Beat FX + Frequency Isolator
    pub beat_fx: BeatFxUnit,

    // DJM-V10 3-Band Master Isolator
    pub master_iso_on: bool,
    pub master_iso_low: f32,
    pub master_iso_mid: f32,
    pub master_iso_hi: f32,

    // Crossfader & Headphone Cue
    pub crossfader: f32,
    pub xf_curve: CrossfaderCurve,
    pub master_volume: f32,
    pub local_monitor: bool,
    pub cue_a: bool,
    pub cue_b: bool,
    pub headphone_mix: f32,   // 0.0 = Cue Only, 1.0 = Master Only
    pub headphone_level: f32, // 0.0..1.5
    pub master_peak_l: f32,
    pub master_peak_r: f32,

    // B2B Partner Stream
    pub partner_volume: f32,
    pub partner_peak: f32,
    pub partner_rx_buffer: VecDeque<[f32; 2]>,
    pub tx_live_audio: Option<Sender<Vec<u8>>>,
    tx_accum: Vec<i16>,
    tx_skip_toggle: bool,
}

impl MixerState {
    pub fn new() -> Self {
        Self {
            deck_a: DeckState::new(),
            deck_b: DeckState::new(),
            master_deck_is_b: false,
            four_band_mode: true,
            isolator_mode: false,
            color_fx_type: ColorFxType::Filter,
            color_fx_param: 0.5,
            beat_fx: BeatFxUnit::new(),
            master_iso_on: true,
            master_iso_low: 1.0,
            master_iso_mid: 1.0,
            master_iso_hi: 1.0,
            crossfader: 0.0,
            xf_curve: CrossfaderCurve::Smooth,
            master_volume: 0.9,
            local_monitor: true,
            cue_a: false,
            cue_b: false,
            headphone_mix: 0.5,
            headphone_level: 1.0,
            master_peak_l: 0.0,
            master_peak_r: 0.0,
            partner_volume: 1.0,
            partner_peak: 0.0,
            partner_rx_buffer: VecDeque::with_capacity(24000),
            tx_live_audio: None,
            tx_accum: Vec::with_capacity(1024),
            tx_skip_toggle: false,
        }
    }

    pub fn push_remote_audio_packet(&mut self, packet: &[u8]) {
        if packet.len() < 8 {
            return;
        }
        let pcm_bytes = &packet[4..];
        for chunk in pcm_bytes.chunks_exact(4) {
            let l = i16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 32768.0;
            let r = i16::from_le_bytes([chunk[2], chunk[3]]) as f32 / 32768.0;
            self.partner_rx_buffer.push_back([l, r]);
            self.partner_rx_buffer.push_back([l, r]);
        }
        while self.partner_rx_buffer.len() > 20000 {
            self.partner_rx_buffer.pop_front();
        }
    }
}

pub struct AudioEngine {
    pub state: Arc<Mutex<MixerState>>,
    _stream: Stream,
}

impl AudioEngine {
    pub fn new() -> Result<Self, String> {
        let state = Arc::new(Mutex::new(MixerState::new()));
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| "Perangkat output audio tidak ditemukan".to_string())?;
        let config = device
            .default_output_config()
            .map_err(|e| format!("Gagal membaca konfigurasi audio: {e}"))?;

        let sample_format = config.sample_format();
        let stream_config: cpal::StreamConfig = config.into();
        let state_clone = Arc::clone(&state);

        let stream = match sample_format {
            cpal::SampleFormat::F32 => build_stream::<f32>(&device, &stream_config, state_clone)?,
            cpal::SampleFormat::I16 => build_stream::<i16>(&device, &stream_config, state_clone)?,
            cpal::SampleFormat::U16 => build_stream::<u16>(&device, &stream_config, state_clone)?,
            _ => return Err("Format sampel audio tidak didukung".to_string()),
        };

        stream
            .play()
            .map_err(|e| format!("Gagal memulai stream audio: {e}"))?;

        Ok(Self {
            state,
            _stream: stream,
        })
    }
}

fn build_stream<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    state: Arc<Mutex<MixerState>>,
) -> Result<Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    let sr_u32 = config.sample_rate.0;
    let sample_rate = sr_u32 as f32;
    let half_sr = (sr_u32 / 2).max(16000);
    let mut beat_fx_proc = BeatFxProcessor::new(sr_u32 as usize);
    let mut master_iso = FourBandEq::new();

    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                let Ok(mut mixer) = state.lock() else {
                    for sample in data.iter_mut() {
                        *sample = T::from_sample(0.0);
                    }
                    return;
                };

                let norm_xf = (mixer.crossfader + 1.0) * 0.5;
                let (gain_a, gain_b) = match mixer.xf_curve {
                    CrossfaderCurve::Thru => (1.0, 1.0),
                    CrossfaderCurve::Smooth => (
                        ((1.0 - norm_xf) * std::f32::consts::FRAC_PI_2).sin(),
                        (norm_xf * std::f32::consts::FRAC_PI_2).sin(),
                    ),
                    CrossfaderCurve::Cut => (
                        if norm_xf > 0.94 { 0.0 } else { 1.0 },
                        if norm_xf < 0.06 { 0.0 } else { 1.0 },
                    ),
                };

                let master = mixer.master_volume;
                let mon_gain = if mixer.local_monitor { 1.0 } else { 0.0 };
                let partner_vol = mixer.partner_volume;
                let has_tx = mixer.tx_live_audio.is_some();
                let local_active = mixer.deck_a.is_playing
                    || mixer.deck_b.is_playing
                    || mixer.deck_a.is_scratching
                    || mixer.deck_b.is_scratching
                    || mixer.deck_a.platter_velocity.abs() > 0.01
                    || mixer.deck_b.platter_velocity.abs() > 0.01;

                let four_band = mixer.four_band_mode;
                let iso_mode = mixer.isolator_mode;
                let color_type = mixer.color_fx_type;
                let color_param = mixer.color_fx_param;
                let beat_fx = mixer.beat_fx;
                let m_iso_on = mixer.master_iso_on;
                let m_iso_l = mixer.master_iso_low;
                let m_iso_m = mixer.master_iso_mid;
                let m_iso_h = mixer.master_iso_hi;
                let cue_a = mixer.cue_a;
                let cue_b = mixer.cue_b;
                let hp_mix = mixer.headphone_mix;
                let hp_lvl = mixer.headphone_level;

                let bpm_a = mixer.deck_a.effective_bpm();
                let bpm_b = mixer.deck_b.effective_bpm();
                let master_bpm = if mixer.master_deck_is_b && bpm_b > 0.0 {
                    bpm_b
                } else if bpm_a > 0.0 {
                    bpm_a
                } else if bpm_b > 0.0 {
                    bpm_b
                } else {
                    128.0
                };
                let fx_bpm = match beat_fx.target {
                    FxTarget::Ch1 if bpm_a > 0.0 => bpm_a,
                    FxTarget::Ch2 if bpm_b > 0.0 => bpm_b,
                    _ => master_bpm,
                };

                let mut ch_a_peak = 0.0_f32;
                let mut ch_b_peak = 0.0_f32;
                let mut peak_l = 0.0_f32;
                let mut peak_r = 0.0_f32;
                let mut p_peak = 0.0_f32;

                for frame in data.chunks_mut(channels) {
                    let mut a = mixer.deck_a.next_sample(
                        sample_rate,
                        four_band,
                        iso_mode,
                        color_type,
                        color_param,
                    );
                    let mut b = mixer.deck_b.next_sample(
                        sample_rate,
                        four_band,
                        iso_mode,
                        color_type,
                        color_param,
                    );

                    match beat_fx.target {
                        FxTarget::Ch1 => {
                            a = beat_fx_proc.process(a, &beat_fx, fx_bpm, sample_rate);
                        }
                        FxTarget::Ch2 => {
                            b = beat_fx_proc.process(b, &beat_fx, fx_bpm, sample_rate);
                        }
                        FxTarget::Ch12 => {
                            let sum = beat_fx_proc.process(
                                [a[0] + b[0], a[1] + b[1]],
                                &beat_fx,
                                fx_bpm,
                                sample_rate,
                            );
                            a = [sum[0] * 0.5, sum[1] * 0.5];
                            b = [sum[0] * 0.5, sum[1] * 0.5];
                        }
                        FxTarget::Master => {}
                    }

                    ch_a_peak = ch_a_peak.max(a[0].abs().max(a[1].abs()));
                    ch_b_peak = ch_b_peak.max(b[0].abs().max(b[1].abs()));

                    let mut mix = [
                        (a[0] * gain_a + b[0] * gain_b) * master,
                        (a[1] * gain_a + b[1] * gain_b) * master,
                    ];

                    if beat_fx.target == FxTarget::Master {
                        mix = beat_fx_proc.process(mix, &beat_fx, fx_bpm, sample_rate);
                    }

                    if m_iso_on {
                        mix = master_iso.process(
                            mix,
                            m_iso_l,
                            m_iso_m,
                            m_iso_m,
                            m_iso_h,
                            true,
                            sample_rate,
                        );
                    }

                    let local_l = soft_limit(mix[0]);
                    let local_r = soft_limit(mix[1]);

                    if has_tx && local_active {
                        mixer.tx_skip_toggle = !mixer.tx_skip_toggle;
                        if mixer.tx_skip_toggle {
                            mixer.tx_accum.push((local_l * 32767.0) as i16);
                            mixer.tx_accum.push((local_r * 32767.0) as i16);
                            if mixer.tx_accum.len() >= 960 {
                                let mut pkt = Vec::with_capacity(4 + mixer.tx_accum.len() * 2);
                                pkt.extend_from_slice(&half_sr.to_le_bytes());
                                for s in mixer.tx_accum.drain(..) {
                                    pkt.extend_from_slice(&s.to_le_bytes());
                                }
                                if let Some(tx) = &mixer.tx_live_audio {
                                    let _ = tx.send(pkt);
                                }
                            }
                        }
                    }

                    let partner = mixer.partner_rx_buffer.pop_front().unwrap_or([0.0, 0.0]);
                    let p_l = partner[0] * partner_vol;
                    let p_r = partner[1] * partner_vol;
                    p_peak = p_peak.max(p_l.abs().max(p_r.abs()));

                    // Headphone Cue Blend jika CUE 1 atau CUE 2 aktif
                    let mut out_l = soft_limit(local_l * mon_gain + p_l);
                    let mut out_r = soft_limit(local_r * mon_gain + p_r);
                    if cue_a || cue_b {
                        let mut cue_sig = [0.0_f32, 0.0_f32];
                        if cue_a {
                            cue_sig[0] += a[0];
                            cue_sig[1] += a[1];
                        }
                        if cue_b {
                            cue_sig[0] += b[0];
                            cue_sig[1] += b[1];
                        }
                        out_l = soft_limit((cue_sig[0] * (1.0 - hp_mix) + out_l * hp_mix) * hp_lvl);
                        out_r = soft_limit((cue_sig[1] * (1.0 - hp_mix) + out_r * hp_mix) * hp_lvl);
                    }

                    peak_l = peak_l.max(local_l.abs());
                    peak_r = peak_r.max(local_r.abs());

                    if channels >= 2 {
                        frame[0] = T::from_sample(out_l);
                        frame[1] = T::from_sample(out_r);
                        for ch in frame.iter_mut().skip(2) {
                            *ch = T::from_sample(0.0);
                        }
                    } else if channels == 1 {
                        frame[0] = T::from_sample((out_l + out_r) * 0.5);
                    }
                }

                mixer.deck_a.channel_peak = mixer.deck_a.channel_peak * 0.65 + ch_a_peak * 0.35;
                mixer.deck_b.channel_peak = mixer.deck_b.channel_peak * 0.65 + ch_b_peak * 0.35;
                mixer.master_peak_l = mixer.master_peak_l * 0.65 + peak_l * 0.35;
                mixer.master_peak_r = mixer.master_peak_r * 0.65 + peak_r * 0.35;
                mixer.partner_peak = mixer.partner_peak * 0.7 + p_peak * 0.3;
            },
            |err| eprintln!("Audio stream error: {err}"),
            None,
        )
        .map_err(|e| format!("Gagal membangun stream: {e}"))
}

pub fn decode_audio_file(path: &Path, bpm_range: (f32, f32)) -> Result<TrackData, String> {
    let file = File::open(path).map_err(|e| format!("Gagal membuka file: {e}"))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let mut probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("Format audio tidak dikenali: {e}"))?;

    let mut tagged_bpm: Option<f32> = None;
    if let Some(meta_rev) = probed.metadata.get().and_then(|m| m.current().cloned()) {
        for tag in meta_rev.tags() {
            if tag.std_key == Some(StandardTagKey::Bpm)
                || tag.key.eq_ignore_ascii_case("TBPM")
                || tag.key.eq_ignore_ascii_case("BPM")
            {
                if let Ok(val) = tag.value.to_string().trim().parse::<f32>() {
                    if (72.0..=198.0).contains(&val) {
                        tagged_bpm = Some(fold_bpm_into_range(val, bpm_range));
                    }
                }
            }
        }
    }

    let mut format = probed.format;
    if tagged_bpm.is_none() {
        if let Some(meta_rev) = format.metadata().current() {
            for tag in meta_rev.tags() {
                if tag.std_key == Some(StandardTagKey::Bpm)
                    || tag.key.eq_ignore_ascii_case("TBPM")
                    || tag.key.eq_ignore_ascii_case("BPM")
                {
                    if let Ok(val) = tag.value.to_string().trim().parse::<f32>() {
                        if (72.0..=198.0).contains(&val) {
                            tagged_bpm = Some(fold_bpm_into_range(val, bpm_range));
                        }
                    }
                }
            }
        }
    }

    let track = format
        .default_track()
        .ok_or_else(|| "Tidak ada track audio di file".to_string())?;

    let sample_rate = track.codec_params.sample_rate.unwrap_or(44100);
    let track_id = track.id;

    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| format!("Decoder tidak didukung: {e}"))?;

    let mut samples: Vec<[f32; 2]> = Vec::new();
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(Error::IoError(err)) if err.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(Error::ResetRequired) => continue,
            Err(err) => return Err(format!("Error membaca paket audio: {err}")),
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(d) => d,
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(format!("Gagal decode audio: {e}")),
        };

        let spec = *decoded.spec();
        let channels = spec.channels.count();
        if sample_buf.is_none() {
            sample_buf = Some(SampleBuffer::<f32>::new(decoded.capacity() as u64, spec));
        }

        if let Some(buf) = &mut sample_buf {
            buf.copy_interleaved_ref(decoded);
            let raw = buf.samples();
            if channels >= 2 {
                for ch in raw.chunks_exact(channels) {
                    samples.push([ch[0], ch[1]]);
                }
            } else if channels == 1 {
                for &s in raw {
                    samples.push([s, s]);
                }
            }
        }
    }

    let sr = sample_rate as f32;
    let alpha_low = (TAU * 220.0 / sr).clamp(0.001, 0.95);
    let alpha_high = (TAU * 2400.0 / sr).clamp(0.001, 0.95);
    let mut lp = 0.0_f32;
    let mut hp = 0.0_f32;

    let w0_k = TAU * 80.0 / sr;
    let alpha_k = w0_k.sin() / (2.0 * 1.2);
    let a0_k = 1.0 + alpha_k;
    let kb0 = alpha_k / a0_k;
    let kb2 = -alpha_k / a0_k;
    let ka1 = (-2.0 * w0_k.cos()) / a0_k;
    let ka2 = (1.0 - alpha_k) / a0_k;
    let (mut kx1, mut kx2, mut ky1, mut ky2) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);

    let fine_rate = 200.0_f64;
    let total_secs = samples.len() as f64 / sample_rate as f64;
    let fine_len = (total_secs * fine_rate).ceil() as usize;
    let mut fine_rgb = Vec::with_capacity(fine_len);
    let mut kick_env = Vec::with_capacity(fine_len);

    for bin in 0..fine_len {
        let s_start = ((bin as f64 / fine_rate) * sample_rate as f64) as usize;
        let s_end = (((bin + 1) as f64 / fine_rate) * sample_rate as f64)
            .ceil()
            .min(samples.len() as f64) as usize;

        let mut max_l = 0.0_f32;
        let mut max_m = 0.0_f32;
        let mut max_h = 0.0_f32;
        let mut kick_sq = 0.0_f32;
        let mut count = 0.0_f32;

        for s in &samples[s_start..s_end.max(s_start)] {
            let mono = (s[0] + s[1]) * 0.5;
            lp += alpha_low * (mono - lp);
            hp += alpha_high * (mono - hp);
            let h_sig = mono - hp;
            let m_sig = mono - lp - h_sig;
            max_l = max_l.max(lp.abs());
            max_m = max_m.max(m_sig.abs());
            max_h = max_h.max(h_sig.abs());

            let ky = kb0 * mono + kb2 * kx2 - ka1 * ky1 - ka2 * ky2;
            kx2 = kx1;
            kx1 = mono;
            ky2 = ky1;
            ky1 = ky;
            kick_sq += ky * ky;
            count += 1.0;
        }
        fine_rgb.push([max_l, max_m, max_h]);
        kick_env.push(if count > 0.0 {
            (kick_sq / count).sqrt()
        } else {
            0.0
        });
    }

    let overview_bins = 320;
    let chunk_size = (fine_rgb.len() / overview_bins).max(1);
    let waveform_rgb: Vec<[f32; 3]> = fine_rgb
        .chunks(chunk_size)
        .take(overview_bins)
        .map(|chunk| {
            let mut l = 0.0_f32;
            let mut m = 0.0_f32;
            let mut h = 0.0_f32;
            for c in chunk {
                l = l.max(c[0]);
                m = m.max(c[1]);
                h = h.max(c[2]);
            }
            [l, m, h]
        })
        .collect();

    let (base_bpm, first_beat_sample) = detect_bpm_and_grid(
        &kick_env,
        &fine_rgb,
        fine_rate as f32,
        sample_rate,
        tagged_bpm,
        bpm_range,
    );

    let (camelot_key, pitch_class) = detect_musical_key(&samples, sample_rate);

    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown Track")
        .to_string();

    Ok(TrackData {
        title,
        samples,
        sample_rate,
        waveform_rgb,
        fine_rgb,
        base_bpm,
        first_beat_sample,
        camelot_key,
        pitch_class,
    })
}

fn pitch_class_to_camelot(pc: u8, is_major: bool) -> String {
    const MINOR_CAMELOT: [&str; 12] = [
        "5A", "12A", "7A", "2A", "9A", "4A", "11A", "6A", "1A", "8A", "3A", "10A",
    ];
    const MAJOR_CAMELOT: [&str; 12] = [
        "8B", "3B", "10B", "5B", "12B", "7B", "2B", "9B", "4B", "11B", "6B", "1B",
    ];
    let idx = (pc % 12) as usize;
    if is_major {
        MAJOR_CAMELOT[idx].to_string()
    } else {
        MINOR_CAMELOT[idx].to_string()
    }
}

fn detect_musical_key(samples: &[[f32; 2]], sample_rate: u32) -> (String, u8) {
    if samples.len() < sample_rate as usize * 4 {
        return ("8A".to_string(), 9);
    }

    let step = 4usize;
    let ds_sr = sample_rate as f32 / step as f32;
    let start = samples.len() / 4;
    let end = (start + sample_rate as usize * 30).min(samples.len());
    let mono: Vec<f32> = samples[start..end]
        .iter()
        .step_by(step)
        .map(|s| (s[0] + s[1]) * 0.5)
        .collect();

    if mono.len() < 2048 {
        return ("8A".to_string(), 9);
    }

    let mut chroma = [0.0_f32; 12];
    for midi in 48..=83 {
        let freq = 440.0 * 2.0_f32.powf((midi as f32 - 69.0) / 12.0);
        let w = TAU * freq / ds_sr;
        let coeff = 2.0 * w.cos();
        let mut s1 = 0.0_f32;
        let mut s2 = 0.0_f32;
        for &x in mono.iter().take(16384) {
            let s0 = x + coeff * s1 - s2;
            s2 = s1;
            s1 = s0;
        }
        let power = (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0);
        chroma[(midi % 12) as usize] += power.sqrt();
    }

    const MAJOR_PROF: [f32; 12] = [
        6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88,
    ];
    const MINOR_PROF: [f32; 12] = [
        6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17,
    ];

    let mut best_score = f32::NEG_INFINITY;
    let mut best_pc = 9u8;
    let mut best_major = false;

    for tonic in 0..12 {
        let mut maj_s = 0.0_f32;
        let mut min_s = 0.0_f32;
        for i in 0..12 {
            let c = chroma[(tonic + i) % 12];
            maj_s += c * MAJOR_PROF[i];
            min_s += c * MINOR_PROF[i];
        }
        if maj_s > best_score {
            best_score = maj_s;
            best_pc = tonic as u8;
            best_major = true;
        }
        if min_s > best_score {
            best_score = min_s;
            best_pc = tonic as u8;
            best_major = false;
        }
    }

    (pitch_class_to_camelot(best_pc, best_major), best_pc)
}

fn fold_bpm_into_range(mut bpm: f32, (min_bpm, max_bpm): (f32, f32)) -> f32 {
    while bpm > max_bpm && bpm * 0.5 >= min_bpm {
        bpm *= 0.5;
    }
    while bpm < min_bpm && bpm * 2.0 <= max_bpm {
        bpm *= 2.0;
    }
    (bpm * 10.0).round() / 10.0
}

fn detect_bpm_and_grid(
    kick_env: &[f32],
    fine_rgb: &[[f32; 3]],
    fine_rate: f32,
    sample_rate: u32,
    tagged_bpm: Option<f32>,
    bpm_range: (f32, f32),
) -> (f32, f64) {
    if kick_env.len() < 1200 {
        return (tagged_bpm.unwrap_or(128.0), 0.0);
    }

    let mut onset = vec![0.0_f32; kick_env.len()];
    for i in 1..kick_env.len() {
        let dk = (kick_env[i] - kick_env[i - 1]).max(0.0);
        let dh = (fine_rgb[i][2] - fine_rgb[i - 1][2]).max(0.0);
        onset[i] = dk * 0.88 + dh * 0.12;
    }

    let mut sharp = vec![0.0_f32; onset.len()];
    for i in 0..onset.len() {
        let a = i.saturating_sub(12);
        let b = (i + 12).min(onset.len());
        let mean = onset[a..b].iter().sum::<f32>() / (b - a) as f32;
        sharp[i] = (onset[i] - mean * 1.2).max(0.0);
    }

    let win_len = (fine_rate * 12.0) as usize;
    let step = (fine_rate * 4.0) as usize;
    let margin = if sharp.len() > (fine_rate * 40.0) as usize {
        (fine_rate * 5.0) as usize
    } else {
        0
    };

    let mut windows: Vec<(f32, usize)> = Vec::new();
    let mut pos = margin;
    while pos + win_len + margin <= sharp.len() {
        let slice = &sharp[pos..pos + win_len];
        let e: f32 = slice.iter().map(|v| v * v).sum();
        if e > 0.0001 {
            let mut best_acf = 0.0_f32;
            for lag in 62..=135 {
                let mut dot = 0.0_f32;
                let n = slice.len() - lag;
                for j in 0..n {
                    dot += slice[j] * slice[j + lag];
                }
                best_acf = best_acf.max(dot / e);
            }
            windows.push((best_acf * e.sqrt(), pos));
        }
        pos += step;
    }
    windows.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    if windows.is_empty() {
        windows.push((1.0, 0));
    }

    let mut full_scores: Vec<(f32, f32)> = Vec::new();
    let mut bpm = 75.0_f32;
    while bpm <= 198.0 {
        let period = (fine_rate * 60.0) / bpm;
        let mut total_score = 0.0_f32;

        for &(_, w_start) in windows.iter().take(3) {
            let slice = &sharp[w_start..(w_start + win_len).min(sharp.len())];
            let num_phases = 24;
            let mut max_phase_energy = 0.0_f32;

            for ph in 0..num_phases {
                let offset = (ph as f32 / num_phases as f32) * period;
                let mut sum = 0.0_f32;
                let mut count = 0.0_f32;
                let mut t = offset;
                while (t + 2.0) < slice.len() as f32 {
                    sum += sample_gaussian_3pt(slice, t);
                    count += 1.0;
                    t += period;
                }
                if count > 4.0 {
                    max_phase_energy = max_phase_energy.max(sum / count);
                }
            }
            total_score += max_phase_energy;
        }

        full_scores.push((bpm, total_score));
        bpm += 0.2;
    }

    let (mut chosen_bpm, max_score) = full_scores
        .iter()
        .copied()
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        .unwrap_or((128.0, 0.0));

    let (_, main_win_start) = windows[0];
    let main_slice = &sharp[main_win_start..(main_win_start + win_len).min(sharp.len())];

    if chosen_bpm * 2.0 <= 198.0 {
        let p_slow = (fine_rate * 60.0) / chosen_bpm;
        let (main_e, half_e) = measure_subbeat_ratio(main_slice, p_slow);
        if half_e >= main_e * 0.56 {
            chosen_bpm *= 2.0;
        }
    }

    let mut refined_bpm = chosen_bpm;
    let mut refined_best = 0.0_f32;
    let mut test_b = (chosen_bpm - 0.5).max(74.0);
    while test_b <= (chosen_bpm + 0.5).min(198.0) {
        let period = (fine_rate * 60.0) / test_b;
        let mut max_p = 0.0_f32;
        for ph in 0..32 {
            let offset = (ph as f32 / 32.0) * period;
            let mut sum = 0.0_f32;
            let mut count = 0.0_f32;
            let mut t = offset;
            while (t + 2.0) < main_slice.len() as f32 {
                sum += sample_gaussian_3pt(main_slice, t);
                count += 1.0;
                t += period;
            }
            if count > 4.0 {
                max_p = max_p.max(sum / count);
            }
        }
        if max_p > refined_best {
            refined_best = max_p;
            refined_bpm = test_b;
        }
        test_b += 0.05;
    }

    let mut final_bpm = fold_bpm_into_range(refined_bpm, bpm_range);

    if let Some(tbpm) = tagged_bpm {
        if let Some(&(_, tag_score)) = full_scores
            .iter()
            .min_by(|a, b| (a.0 - tbpm).abs().partial_cmp(&(b.0 - tbpm).abs()).unwrap())
        {
            if tag_score >= max_score * 0.85 {
                final_bpm = tbpm;
            }
        }
    }

    let period = (fine_rate * 60.0) / final_bpm;
    let mut best_offset = 0.0_f32;
    let mut best_score = 0.0_f32;

    for ph in 0..48 {
        let offset = (ph as f32 / 48.0) * period;
        let mut sum = 0.0_f32;
        let mut t = offset;
        while (t + 2.0) < main_slice.len() as f32 {
            sum += sample_gaussian_3pt(main_slice, t);
            t += period;
        }
        if sum > best_score {
            best_score = sum;
            best_offset = offset;
        }
    }

    let global_beat = main_win_start as f32 + best_offset;
    let first_beat_bin = global_beat % period;
    let first_beat_sample = ((first_beat_bin / fine_rate) as f64) * sample_rate as f64;

    (final_bpm, first_beat_sample)
}

fn measure_subbeat_ratio(slice: &[f32], slow_period: f32) -> (f32, f32) {
    let mut best_main = 0.0_f32;
    let mut best_half = 0.0_f32;
    let half_p = slow_period * 0.5;

    for ph in 0..24 {
        let offset = (ph as f32 / 24.0) * slow_period;
        let mut main_sum = 0.0_f32;
        let mut half_sum = 0.0_f32;
        let mut t = offset;
        while (t + half_p + 2.0) < slice.len() as f32 {
            main_sum += sample_gaussian_3pt(slice, t);
            half_sum += sample_gaussian_3pt(slice, t + half_p);
            t += slow_period;
        }
        if main_sum > best_main {
            best_main = main_sum;
            best_half = half_sum;
        }
    }
    (best_main, best_half)
}

#[inline]
fn sample_gaussian_3pt(buf: &[f32], pos: f32) -> f32 {
    let idx = pos.round() as isize;
    let mut acc = 0.0_f32;
    for (k, w) in [(-1_isize, 0.25_f32), (0, 0.50), (1, 0.25)] {
        let i = idx + k;
        if i >= 0 && (i as usize) < buf.len() {
            acc += buf[i as usize] * w;
        }
    }
    acc
}