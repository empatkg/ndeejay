use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample, Stream};
use std::collections::VecDeque;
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

#[derive(Clone)]
pub struct TrackData {
    pub title: String,
    pub samples: Vec<[f32; 2]>,
    pub sample_rate: u32,
    pub waveform_rgb: Vec<[f32; 3]>,
    pub fine_rgb: Vec<[f32; 3]>,
    pub base_bpm: f32,
    pub first_beat_sample: f64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FxType {
    Echo,
    Reverb,
    Flanger,
    Trans,
    Roll,
}

impl FxType {
    pub const ALL: [FxType; 5] = [
        FxType::Echo,
        FxType::Reverb,
        FxType::Flanger,
        FxType::Trans,
        FxType::Roll,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FxType::Echo => "ECHO",
            FxType::Reverb => "REVERB",
            FxType::Flanger => "FLANGER",
            FxType::Trans => "TRANS",
            FxType::Roll => "ROLL",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FxTarget {
    Ch1,
    Ch2,
    Master,
}

impl FxTarget {
    pub fn label(self) -> &'static str {
        match self {
            FxTarget::Ch1 => "1",
            FxTarget::Ch2 => "2",
            FxTarget::Master => "MST",
        }
    }
}

#[derive(Clone, Copy)]
pub struct FxUnit {
    pub enabled: bool,
    pub fx_type: FxType,
    pub target: FxTarget,
    pub beat_div: f32,
    pub depth: f32,
}

impl FxUnit {
    pub fn new(fx_type: FxType, target: FxTarget) -> Self {
        Self {
            enabled: false,
            fx_type,
            target,
            beat_div: 0.5,
            depth: 0.5,
        }
    }
}

struct FxProcessor {
    delay_buf: Vec<[f32; 2]>,
    write_pos: usize,
    roll_captured: usize,
    was_rolling: bool,
    lfo_phase: f32,
    // Reverb comb & allpass states
    comb_bufs: [Vec<[f32; 2]>; 4],
    comb_idx: [usize; 4],
    ap_bufs: [Vec<[f32; 2]>; 2],
    ap_idx: [usize; 2],
}

impl FxProcessor {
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
        }
    }

    fn process(&mut self, input: [f32; 2], unit: &FxUnit, bpm: f32, sr: f32) -> [f32; 2] {
        let buf_len = self.delay_buf.len();
        let safe_bpm = bpm.clamp(60.0, 220.0);
        let beat_samples = ((60.0 / safe_bpm) * unit.beat_div * sr)
            .round()
            .clamp(64.0, (buf_len - 2) as f32) as usize;

        if !unit.enabled || unit.depth <= 0.005 {
            self.was_rolling = false;
            self.roll_captured = 0;
            // Tetap isi delay buffer agar transisi saat ON mulus
            self.delay_buf[self.write_pos] = [input[0] * 0.25, input[1] * 0.25];
            self.write_pos = (self.write_pos + 1) % buf_len;
            return input;
        }

        let wet = unit.depth.clamp(0.0, 1.0);

        match unit.fx_type {
            FxType::Echo => {
                self.was_rolling = false;
                let read_pos = (self.write_pos + buf_len - beat_samples) % buf_len;
                let delayed = self.delay_buf[read_pos];
                let fb = 0.48;
                self.delay_buf[self.write_pos] = [
                    (input[0] + delayed[0] * fb).clamp(-1.5, 1.5),
                    (input[1] + delayed[1] * fb).clamp(-1.5, 1.5),
                ];
                self.write_pos = (self.write_pos + 1) % buf_len;
                [
                    (input[0] + delayed[0] * wet).clamp(-1.5, 1.5),
                    (input[1] + delayed[1] * wet).clamp(-1.5, 1.5),
                ]
            }
            FxType::Roll => {
                if !self.was_rolling {
                    self.was_rolling = true;
                    self.roll_captured = 0;
                }
                if self.roll_captured < beat_samples {
                    self.delay_buf[self.roll_captured] = input;
                    self.roll_captured += 1;
                    input
                } else {
                    let idx = self.roll_captured % beat_samples;
                    let looped = self.delay_buf[idx];
                    self.roll_captured += 1;
                    [
                        input[0] * (1.0 - wet) + looped[0] * wet,
                        input[1] * (1.0 - wet) + looped[1] * wet,
                    ]
                }
            }
            FxType::Flanger => {
                self.was_rolling = false;
                self.delay_buf[self.write_pos] = input;
                let lfo_hz = (safe_bpm / 60.0) / unit.beat_div.max(0.25);
                self.lfo_phase = (self.lfo_phase + lfo_hz / sr) % 1.0;
                let mod_val = 0.5 + 0.5 * (self.lfo_phase * std::f32::consts::TAU).sin();
                let mod_delay = (sr * (0.0008 + mod_val * 0.0065)) as usize;
                let read_pos = (self.write_pos + buf_len - mod_delay.max(2)) % buf_len;
                let delayed = self.delay_buf[read_pos];
                // Feedback flanger
                self.delay_buf[self.write_pos] = [
                    (input[0] + delayed[0] * 0.52).clamp(-1.5, 1.5),
                    (input[1] + delayed[1] * 0.52).clamp(-1.5, 1.5),
                ];
                self.write_pos = (self.write_pos + 1) % buf_len;
                [
                    (input[0] * (1.0 - wet * 0.45) + delayed[0] * wet * 0.85).clamp(-1.5, 1.5),
                    (input[1] * (1.0 - wet * 0.45) + delayed[1] * wet * 0.85).clamp(-1.5, 1.5),
                ]
            }
            FxType::Trans => {
                self.was_rolling = false;
                self.write_pos = (self.write_pos + 1) % buf_len;
                let gate_hz = (safe_bpm / 60.0) / unit.beat_div.max(0.125);
                self.lfo_phase = (self.lfo_phase + gate_hz / sr) % 1.0;
                // Gate terbuka di paruh pertama siklus, terpotong di paruh kedua
                let gate = if self.lfo_phase < 0.52 {
                    1.0
                } else {
                    (1.0 - wet).max(0.0)
                };
                [input[0] * gate, input[1] * gate]
            }
            FxType::Reverb => {
                self.was_rolling = false;
                self.write_pos = (self.write_pos + 1) % buf_len;
                let mut acc_l = 0.0_f32;
                let mut acc_r = 0.0_f32;
                let fb = 0.80_f32;

                for c in 0..4 {
                    let clen = self.comb_bufs[c].len();
                    let ci = self.comb_idx[c];
                    let y = self.comb_bufs[c][ci];
                    self.comb_bufs[c][ci] = [
                        (input[0] + y[0] * fb).clamp(-1.5, 1.5),
                        (input[1] + y[1] * fb).clamp(-1.5, 1.5),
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
                [
                    (input[0] + rev[0] * wet * 0.85).clamp(-1.5, 1.5),
                    (input[1] + rev[1] * wet * 0.85).clamp(-1.5, 1.5),
                ]
            }
        }
    }
}

pub struct EqFilter {
    lp_l: f32,
    lp_r: f32,
    hp_l: f32,
    hp_r: f32,
}

impl EqFilter {
    pub fn new() -> Self {
        Self {
            lp_l: 0.0,
            lp_r: 0.0,
            hp_l: 0.0,
            hp_r: 0.0,
        }
    }

    pub fn process(&mut self, input: [f32; 2], low: f32, mid: f32, high: f32, sr: f32) -> [f32; 2] {
        let alpha_low = (2.0 * std::f32::consts::PI * 250.0 / sr).clamp(0.001, 0.99);
        let alpha_high = (2.0 * std::f32::consts::PI * 2500.0 / sr).clamp(0.001, 0.99);

        self.lp_l += alpha_low * (input[0] - self.lp_l);
        self.hp_l += alpha_high * (input[0] - self.hp_l);
        let high_sig_l = input[0] - self.hp_l;
        let mid_sig_l = input[0] - self.lp_l - high_sig_l;
        let out_l = self.lp_l * low + mid_sig_l * mid + high_sig_l * high;

        self.lp_r += alpha_low * (input[1] - self.lp_r);
        self.hp_r += alpha_high * (input[1] - self.hp_r);
        let high_sig_r = input[1] - self.hp_r;
        let mid_sig_r = input[1] - self.lp_r - high_sig_r;
        let out_r = self.lp_r * low + mid_sig_r * mid + high_sig_r * high;

        [out_l, out_r]
    }
}

pub struct ColorFxFilter {
    z1_l: f32,
    z2_l: f32,
    z1_r: f32,
    z2_r: f32,
}

impl ColorFxFilter {
    pub fn new() -> Self {
        Self {
            z1_l: 0.0,
            z2_l: 0.0,
            z1_r: 0.0,
            z2_r: 0.0,
        }
    }

    pub fn process(&mut self, input: [f32; 2], fx: f32, sr: f32) -> [f32; 2] {
        if fx.abs() <= 0.02 {
            return input;
        }

        let is_lpf = fx < 0.0;
        let amount = fx.abs().clamp(0.02, 1.0);
        let cutoff = if is_lpf {
            18000.0 * (80.0_f32 / 18000.0).powf(amount)
        } else {
            30.0 * (6500.0_f32 / 30.0).powf(amount)
        }
        .clamp(30.0, (sr * 0.45).min(18000.0));

        let w0 = 2.0 * std::f32::consts::PI * cutoff / sr;
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let q = 1.45_f32;
        let alpha = sin_w0 / (2.0 * q);
        let a0 = 1.0 + alpha;

        let (b0, b1, b2) = if is_lpf {
            let b1 = (1.0 - cos_w0) / a0;
            (b1 * 0.5, b1, b1 * 0.5)
        } else {
            let b1 = -(1.0 + cos_w0) / a0;
            (-b1 * 0.5, b1, -b1 * 0.5)
        };
        let a1 = (-2.0 * cos_w0) / a0;
        let a2 = (1.0 - alpha) / a0;

        let out_l = b0 * input[0] + self.z1_l;
        self.z1_l = b1 * input[0] - a1 * out_l + self.z2_l;
        self.z2_l = b2 * input[0] - a2 * out_l;

        let out_r = b0 * input[1] + self.z1_r;
        self.z1_r = b1 * input[1] - a1 * out_r + self.z2_r;
        self.z2_r = b2 * input[1] - a2 * out_r;

        [out_l.clamp(-1.5, 1.5), out_r.clamp(-1.5, 1.5)]
    }
}

pub struct DeckState {
    pub track: Option<Arc<TrackData>>,
    pub is_playing: bool,
    pub position: f64,
    pub cue_position: f64,
    pub hot_cues: [Option<f64>; 8],

    pub loop_active: bool,
    pub loop_start: f64,
    pub loop_end: f64,
    pub loop_beats: f32,

    pub manual_bpm: f32,
    pub beat_offset_samples: f64,
    pub speed: f32,
    pub tempo_range: f32,

    pub trim: f32,
    pub volume: f32,
    pub eq_low: f32,
    pub eq_mid: f32,
    pub eq_high: f32,
    pub color_fx: f32,
    pub channel_peak: f32,

    // Scratching Physics (Vinyl Touch + Velocity)
    pub is_scratching: bool,
    pub scratch_velocity: f32,
    smoothed_scratch_vel: f32,

    eq_filter: EqFilter,
    color_filter: ColorFxFilter,
}

impl DeckState {
    pub fn new() -> Self {
        Self {
            track: None,
            is_playing: false,
            position: 0.0,
            cue_position: 0.0,
            hot_cues: [None; 8],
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
            eq_mid: 1.0,
            eq_high: 1.0,
            color_fx: 0.0,
            channel_peak: 0.0,
            is_scratching: false,
            scratch_velocity: 0.0,
            smoothed_scratch_vel: 0.0,
            eq_filter: EqFilter::new(),
            color_filter: ColorFxFilter::new(),
        }
    }

    pub fn load_track(&mut self, track: TrackData) {
        self.manual_bpm = track.base_bpm;
        self.beat_offset_samples = track.first_beat_sample;
        self.track = Some(Arc::new(track));
        self.is_playing = false;
        self.position = 0.0;
        self.cue_position = 0.0;
        self.hot_cues = [None; 8];
        self.loop_active = false;
        self.loop_start = 0.0;
        self.loop_end = 0.0;
        self.channel_peak = 0.0;
        self.is_scratching = false;
        self.scratch_velocity = 0.0;
        self.smoothed_scratch_vel = 0.0;
        self.eq_filter = EqFilter::new();
        self.color_filter = ColorFxFilter::new();
    }

    pub fn effective_bpm(&self) -> f32 {
        if self.track.is_some() {
            self.manual_bpm * self.speed
        } else {
            0.0
        }
    }

    pub fn samples_per_beat(&self) -> f64 {
        let Some(track) = &self.track else {
            return 22050.0;
        };
        let bpm = self.manual_bpm.max(40.0) as f64;
        (60.0 / bpm) * track.sample_rate as f64
    }

    pub fn trigger_cue(&mut self) {
        if self.is_playing {
            self.is_playing = false;
            self.position = self.cue_position;
        } else {
            self.cue_position = self.position;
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
            self.position = pos.clamp(0.0, (track.samples.len().saturating_sub(1)) as f64);
        } else {
            self.hot_cues[idx] = Some(self.position);
        }
    }

    pub fn set_auto_loop(&mut self, beats: f32) {
        let Some(track) = &self.track else {
            return;
        };
        let spb = self.samples_per_beat();
        let len = spb * beats as f64;
        let max_len = (track.samples.len().saturating_sub(1)) as f64;
        self.loop_beats = beats;
        self.loop_start = self.position;
        self.loop_end = (self.position + len).min(max_len);
        self.loop_active = self.loop_end > self.loop_start + 100.0;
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
        if self.loop_active {
            let loop_len = self.loop_end - self.loop_start;
            self.loop_start = (self.loop_start + delta).clamp(0.0, (max_len - loop_len).max(0.0));
            self.loop_end = (self.loop_start + loop_len).min(max_len);
        }
    }

    fn next_sample(&mut self, output_sr: f32) -> [f32; 2] {
        let Some(track) = &self.track else {
            return [0.0, 0.0];
        };
        if track.samples.is_empty() {
            return [0.0, 0.0];
        }

        // Smooth vinyl inertia / scratch velocity (zero click, authentic pitch sweep)
        let target_vel = if self.is_scratching {
            self.scratch_velocity
        } else if self.is_playing {
            self.speed
        } else {
            0.0
        };
        let smooth_coeff = if self.is_scratching { 0.015 } else { 0.004 };
        self.smoothed_scratch_vel += smooth_coeff * (target_vel - self.smoothed_scratch_vel);

        let active_rate = if self.is_scratching {
            self.smoothed_scratch_vel
        } else if self.is_playing {
            self.smoothed_scratch_vel
        } else if self.smoothed_scratch_vel.abs() > 0.015 {
            self.smoothed_scratch_vel
        } else {
            return [0.0, 0.0];
        };

        // Jika piringan ditahan diam (velocity ~ 0), keluarkan senyap seperti vinyl ditahan tangan
        if active_rate.abs() < 0.005 {
            return [0.0, 0.0];
        }

        if !self.is_scratching
            && self.loop_active
            && self.loop_end > self.loop_start + 100.0
            && self.position >= self.loop_end
        {
            let loop_len = self.loop_end - self.loop_start;
            self.position = self.loop_start + ((self.position - self.loop_end) % loop_len);
        }

        let max_idx = track.samples.len().saturating_sub(1);
        let idx = (self.position as usize).min(max_idx);
        let frac = (self.position - idx as f64).clamp(0.0, 1.0) as f32;
        let s0 = track.samples[idx];
        let s1 = track.samples.get(idx + 1).copied().unwrap_or(s0);
        let raw = [
            (s0[0] + (s1[0] - s0[0]) * frac) * self.trim,
            (s0[1] + (s1[1] - s0[1]) * frac) * self.trim,
        ];

        let step = (track.sample_rate as f64 / output_sr as f64) * active_rate as f64;
        self.position += step;

        if self.position < 0.0 {
            self.position = 0.0;
        } else if self.position >= max_idx as f64 {
            if self.is_scratching {
                self.position = max_idx as f64;
            } else {
                self.is_playing = false;
                self.position = 0.0;
                self.smoothed_scratch_vel = 0.0;
            }
        }

        let eq_out = self
            .eq_filter
            .process(raw, self.eq_low, self.eq_mid, self.eq_high, output_sr);
        let fx_out = self.color_filter.process(eq_out, self.color_fx, output_sr);

        [fx_out[0] * self.volume, fx_out[1] * self.volume]
    }
}

pub struct MixerState {
    pub deck_a: DeckState,
    pub deck_b: DeckState,
    pub fx1: FxUnit,
    pub fx2: FxUnit,
    pub crossfader: f32,
    pub master_volume: f32,
    pub local_monitor: bool,
    pub master_peak_l: f32,
    pub master_peak_r: f32,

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
            fx1: FxUnit::new(FxType::Echo, FxTarget::Ch1),
            fx2: FxUnit::new(FxType::Reverb, FxTarget::Ch2),
            crossfader: 0.0,
            master_volume: 0.9,
            local_monitor: true,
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
    let mut fx1_proc = FxProcessor::new(sr_u32 as usize);
    let mut fx2_proc = FxProcessor::new(sr_u32 as usize);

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
                let gain_a = ((1.0 - norm_xf) * std::f32::consts::FRAC_PI_2).sin();
                let gain_b = (norm_xf * std::f32::consts::FRAC_PI_2).sin();
                let master = mixer.master_volume;
                let mon_gain = if mixer.local_monitor { 1.0 } else { 0.0 };
                let partner_vol = mixer.partner_volume;
                let has_tx = mixer.tx_live_audio.is_some();
                let local_active = mixer.deck_a.is_playing
                    || mixer.deck_b.is_playing
                    || mixer.deck_a.is_scratching
                    || mixer.deck_b.is_scratching;

                let fx1 = mixer.fx1;
                let fx2 = mixer.fx2;
                let bpm_a = mixer.deck_a.effective_bpm();
                let bpm_b = mixer.deck_b.effective_bpm();
                let master_bpm = if mixer.deck_b.is_playing && bpm_b > 0.0 {
                    bpm_b
                } else if bpm_a > 0.0 {
                    bpm_a
                } else if bpm_b > 0.0 {
                    bpm_b
                } else {
                    128.0
                };

                let fx1_bpm = match fx1.target {
                    FxTarget::Ch1 if bpm_a > 0.0 => bpm_a,
                    FxTarget::Ch2 if bpm_b > 0.0 => bpm_b,
                    _ => master_bpm,
                };
                let fx2_bpm = match fx2.target {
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
                    let mut a = mixer.deck_a.next_sample(sample_rate);
                    let mut b = mixer.deck_b.next_sample(sample_rate);

                    // Channel-routed FX1 & FX2
                    if fx1.target == FxTarget::Ch1 {
                        a = fx1_proc.process(a, &fx1, fx1_bpm, sample_rate);
                    } else if fx1.target == FxTarget::Ch2 {
                        b = fx1_proc.process(b, &fx1, fx1_bpm, sample_rate);
                    }
                    if fx2.target == FxTarget::Ch1 {
                        a = fx2_proc.process(a, &fx2, fx2_bpm, sample_rate);
                    } else if fx2.target == FxTarget::Ch2 {
                        b = fx2_proc.process(b, &fx2, fx2_bpm, sample_rate);
                    }

                    ch_a_peak = ch_a_peak.max(a[0].abs().max(a[1].abs()));
                    ch_b_peak = ch_b_peak.max(b[0].abs().max(b[1].abs()));

                    let mut mix = [
                        (a[0] * gain_a + b[0] * gain_b) * master,
                        (a[1] * gain_a + b[1] * gain_b) * master,
                    ];

                    // Master-routed FX1 & FX2
                    if fx1.target == FxTarget::Master {
                        mix = fx1_proc.process(mix, &fx1, fx1_bpm, sample_rate);
                    }
                    if fx2.target == FxTarget::Master {
                        mix = fx2_proc.process(mix, &fx2, fx2_bpm, sample_rate);
                    }

                    let local_l = mix[0].clamp(-1.0, 1.0);
                    let local_r = mix[1].clamp(-1.0, 1.0);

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

                    let out_l = (local_l * mon_gain + p_l).clamp(-1.0, 1.0);
                    let out_r = (local_r * mon_gain + p_r).clamp(-1.0, 1.0);

                    peak_l = peak_l.max(out_l.abs());
                    peak_r = peak_r.max(out_r.abs());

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

    // Ekstraksi 3-Band RGB (Low < 220Hz, Mid 220..2400Hz, High > 2400Hz) + Sub-Kick Bandpass (48..125Hz)
    let sr = sample_rate as f32;
    let alpha_low = (2.0 * std::f32::consts::PI * 220.0 / sr).clamp(0.001, 0.95);
    let alpha_high = (2.0 * std::f32::consts::PI * 2400.0 / sr).clamp(0.001, 0.95);
    let mut lp = 0.0_f32;
    let mut hp = 0.0_f32;

    // Biquad Bandpass khusus fundamental Kick (80 Hz, Q = 1.2) agar terpisah dari off-beat bass
    let w0_k = 2.0 * std::f32::consts::PI * 80.0 / sr;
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
    })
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

    // 1. Onset dominan dari fundamental Kick (48..130 Hz) + sedikit transien hi-hat/clap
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

    // 2. Pilih jendela berdurasi 12 detik yang memiliki periodisitas kick paling kuat (drop)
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
            // Cek periodisitas kick (lag 62..135 = ~89..193 BPM)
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

    // 3. Evaluasi Comb-Filter pada rentang penuh (75..198 BPM) untuk menemukan tempo fundamental asli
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

    // 4. Cek apakah 2x tempo (misal 180 BPM Funkot) memiliki pulse di setiap setengah periode
    let (_, main_win_start) = windows[0];
    let main_slice = &sharp[main_win_start..(main_win_start + win_len).min(sharp.len())];

    if chosen_bpm * 2.0 <= 198.0 {
        let p_slow = (fine_rate * 60.0) / chosen_bpm;
        let (main_e, half_e) = measure_subbeat_ratio(main_slice, p_slow);
        if half_e >= main_e * 0.56 {
            chosen_bpm *= 2.0;
        }
    }

    // Fine refinement ±0.5 BPM langkah 0.05 BPM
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

    // Lipat tempo asli ke dalam BPM Range pilihan user (misal 180 -> 90 pada 78-155 Rekordbox)
    let mut final_bpm = fold_bpm_into_range(refined_bpm, bpm_range);

    // Gunakan tagged_bpm hanya jika cocok dengan energi ritmis audio (menghindari tag ngawur)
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

    // 5. Temukan fase beat pertama untuk garis Beatgrid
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