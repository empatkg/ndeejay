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
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

#[derive(Clone)]
pub struct TrackData {
    pub title: String,
    pub samples: Vec<[f32; 2]>,
    pub sample_rate: u32,
    pub waveform_peaks: Vec<f32>,
    pub fine_peaks: Vec<f32>, // 200 titik per detik untuk zoomed beatgrid waveform
    pub base_bpm: f32,
    pub first_beat_sample: f64,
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

/// Sound Color FX Filter (LPF di kiri -1.0..0.0, HPF di kanan 0.0..+1.0)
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
            // 18000 Hz turun ke 80 Hz secara eksponensial
            18000.0 * (80.0_f32 / 18000.0).powf(amount)
        } else {
            // 30 Hz naik ke 6500 Hz secara eksponensial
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

    // Loop State
    pub loop_active: bool,
    pub loop_start: f64,
    pub loop_end: f64,
    pub loop_beats: f32,

    // BPM & Tempo
    pub manual_bpm: f32,
    pub beat_offset_samples: f64,
    pub speed: f32,
    pub tempo_range: f32, // 0.06, 0.10, 0.16, 0.50

    // Mixer Strip
    pub volume: f32,
    pub eq_low: f32,
    pub eq_mid: f32,
    pub eq_high: f32,
    pub color_fx: f32, // -1.0 (LPF) .. +1.0 (HPF)

    pub scratch_delta: f64,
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
            manual_bpm: 120.0,
            beat_offset_samples: 0.0,
            speed: 1.0,
            tempo_range: 0.16,
            volume: 0.85,
            eq_low: 1.0,
            eq_mid: 1.0,
            eq_high: 1.0,
            color_fx: 0.0,
            scratch_delta: 0.0,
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

        if self.scratch_delta.abs() > 0.01 {
            self.position = (self.position + self.scratch_delta)
                .clamp(0.0, (track.samples.len().saturating_sub(1)) as f64);
            self.scratch_delta *= 0.5;
        }

        if !self.is_playing && self.scratch_delta.abs() <= 0.01 {
            return [0.0, 0.0];
        }

        // Loop wrapping presisi sampel
        if self.loop_active && self.loop_end > self.loop_start + 100.0 && self.position >= self.loop_end
        {
            let loop_len = self.loop_end - self.loop_start;
            self.position = self.loop_start + ((self.position - self.loop_end) % loop_len);
        }

        let idx = self.position as usize;
        if idx >= track.samples.len() {
            self.is_playing = false;
            self.position = 0.0;
            return [0.0, 0.0];
        }

        let frac = (self.position - idx as f64) as f32;
        let s0 = track.samples[idx];
        let s1 = track.samples.get(idx + 1).copied().unwrap_or(s0);
        let raw = [
            s0[0] + (s1[0] - s0[0]) * frac,
            s0[1] + (s1[1] - s0[1]) * frac,
        ];

        if self.is_playing {
            let step = (track.sample_rate as f64 / output_sr as f64) * self.speed as f64;
            self.position += step.max(0.0);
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
    pub crossfader: f32,
    pub master_volume: f32,
    pub local_monitor: bool,
    pub master_peak_l: f32,
    pub master_peak_r: f32,

    // B2B Live Audio Stream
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
    let sample_rate = config.sample_rate.0 as f32;
    let half_sr = (config.sample_rate.0 / 2).max(16000);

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
                let local_active = mixer.deck_a.is_playing || mixer.deck_b.is_playing;

                let mut peak_l = 0.0_f32;
                let mut peak_r = 0.0_f32;
                let mut p_peak = 0.0_f32;

                for frame in data.chunks_mut(channels) {
                    let a = mixer.deck_a.next_sample(sample_rate);
                    let b = mixer.deck_b.next_sample(sample_rate);

                    let local_l = ((a[0] * gain_a + b[0] * gain_b) * master).clamp(-1.0, 1.0);
                    let local_r = ((a[1] * gain_a + b[1] * gain_b) * master).clamp(-1.0, 1.0);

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

                mixer.master_peak_l = mixer.master_peak_l * 0.65 + peak_l * 0.35;
                mixer.master_peak_r = mixer.master_peak_r * 0.65 + peak_r * 0.35;
                mixer.partner_peak = mixer.partner_peak * 0.7 + p_peak * 0.3;
            },
            |err| eprintln!("Audio stream error: {err}"),
            None,
        )
        .map_err(|e| format!("Gagal membangun stream: {e}"))
}

pub fn decode_audio_file(path: &Path) -> Result<TrackData, String> {
    let file = File::open(path).map_err(|e| format!("Gagal membuka file: {e}"))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("Format audio tidak dikenali: {e}"))?;

    let mut format = probed.format;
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

    // 1. Overview Waveform (280 bar)
    let bins = 280;
    let chunk_size = (samples.len() / bins).max(1);
    let waveform_peaks: Vec<f32> = samples
        .chunks(chunk_size)
        .take(bins)
        .map(|chunk| {
            chunk
                .iter()
                .map(|s| s[0].abs().max(s[1].abs()))
                .fold(0.0_f32, f32::max)
        })
        .collect();

    // 2. High-Resolution Zoom Waveform (200 titik per detik = 5ms per titik)
    let fine_hop = (sample_rate as usize / 200).max(1);
    let fine_peaks: Vec<f32> = samples
        .chunks(fine_hop)
        .map(|chunk| {
            chunk
                .iter()
                .step_by(2)
                .map(|s| s[0].abs().max(s[1].abs()))
                .fold(0.0_f32, f32::max)
        })
        .collect();

    let (base_bpm, first_beat_sample) = detect_bpm_and_grid(&samples, sample_rate);
    let title = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Unknown Track")
        .to_string();

    Ok(TrackData {
        title,
        samples,
        sample_rate,
        waveform_peaks,
        fine_peaks,
        base_bpm,
        first_beat_sample,
    })
}

/// Deteksi BPM & Downbeat Grid khusus musik club/dance (88 - 205 BPM):
/// - Low-pass 150Hz mengisolasi kick drum dari hi-hat & synth off-beat
/// - Memilih segmen lagu dengan energi kick tertinggi (drop/chorus)
/// - Comb-filter multi-beat + pengecekan rasio ketukan ganjil/genap
fn detect_bpm_and_grid(samples: &[[f32; 2]], sample_rate: u32) -> (f32, f64) {
    let sr = sample_rate as f32;
    if samples.len() < sample_rate as usize * 5 {
        return (128.0, 0.0);
    }

    // 1. Isolasi sub-bass / kick drum dengan 2-stage 150Hz Low-Pass Filter
    let alpha = (2.0 * std::f32::consts::PI * 150.0 / sr).clamp(0.001, 0.95);
    let mut lp1 = 0.0_f32;
    let mut lp2 = 0.0_f32;

    let hop = (sample_rate as usize / 200).max(1); // 200 Hz frame rate (5 ms/frame)
    let frame_rate = sr / hop as f32;

    let mut kick_env = Vec::with_capacity(samples.len() / hop + 1);
    for chunk in samples.chunks(hop) {
        let mut sq_sum = 0.0_f32;
        for s in chunk {
            let mono = (s[0] + s[1]) * 0.5;
            lp1 += alpha * (mono - lp1);
            lp2 += alpha * (lp1 - lp2);
            sq_sum += lp2 * lp2;
        }
        kick_env.push((sq_sum / chunk.len() as f32).sqrt());
    }

    if kick_env.len() < 800 {
        return (128.0, 0.0);
    }

    // 2. Hitung spectral/energy flux (transien attack kick)
    let mut onset = vec![0.0_f32; kick_env.len()];
    for i in 1..kick_env.len() {
        onset[i] = (kick_env[i] - kick_env[i - 1]).max(0.0);
    }

    // Adaptive local threshold (kurangi rata-rata 15 frame sekitar agar puncak kick tajam)
    let mut sharp_onset = vec![0.0_f32; onset.len()];
    for i in 0..onset.len() {
        let start = i.saturating_sub(8);
        let end = (i + 8).min(onset.len());
        let mean: f32 = onset[start..end].iter().sum::<f32>() / (end - start) as f32;
        sharp_onset[i] = (onset[i] - mean * 1.1).max(0.0);
    }

    // 3. Cari 2 segmen berdurasi 16 detik dengan energi kick paling kuat (drop/chorus)
    let win_frames = (frame_rate * 16.0) as usize;
    let step_frames = (frame_rate * 4.0) as usize;
    let mut windows: Vec<(f32, usize)> = Vec::new();
    let mut pos = 0;
    while pos + win_frames <= sharp_onset.len() {
        let energy: f32 = sharp_onset[pos..pos + win_frames]
            .iter()
            .map(|x| x * x)
            .sum();
        windows.push((energy, pos));
        pos += step_frames;
    }
    windows.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    if windows.is_empty() {
        windows.push((1.0, 0));
    }

    // 4. Evaluasi kandidat BPM 88.0 ..= 205.0 dengan resolusi 0.25 BPM
    let mut best_bpm = 130.0_f32;
    let mut best_score = 0.0_f32;

    let mut bpm = 88.0_f32;
    while bpm <= 205.0 {
        let lag = (frame_rate * 60.0) / bpm;
        let mut total_score = 0.0_f32;

        for &(_, w_start) in windows.iter().take(2) {
            let slice = &sharp_onset[w_start..(w_start + win_frames).min(sharp_onset.len())];
            let max_i = slice.len().saturating_sub((lag * 2.0) as usize + 2);
            if max_i == 0 {
                continue;
            }

            let mut w_score = 0.0_f32;
            for i in 0..max_i {
                let v0 = slice[i];
                if v0 <= 0.0 {
                    continue;
                }
                let v1 = sample_linear(slice, i as f32 + lag);
                let v2 = sample_linear(slice, i as f32 + lag * 2.0);
                // Pembobotan koherensi 1-beat dan 2-beat
                w_score += v0 * (v1 * 0.65 + v2 * 0.35);
            }
            total_score += w_score;
        }

        if total_score > best_score {
            best_score = total_score;
            best_bpm = bpm;
        }
        bpm += 0.25;
    }

    // 5. Koreksi double-time (jika half-BPM punya ketukan kick jauh lebih dominan pada beat ganjil)
    if best_bpm > 152.0 {
        let half_bpm = best_bpm * 0.5;
        if half_bpm >= 88.0 {
            let half_lag = (frame_rate * 60.0) / half_bpm;
            let quarter_lag = half_lag * 0.5;
            let (_, w_start) = windows[0];
            let slice = &sharp_onset[w_start..(w_start + win_frames).min(sharp_onset.len())];

            let mut main_beat_energy = 0.0_f32;
            let mut off_beat_energy = 0.0_f32;
            let mut idx = 0.0_f32;
            while (idx + quarter_lag) < slice.len() as f32 {
                main_beat_energy += sample_linear(slice, idx);
                off_beat_energy += sample_linear(slice, idx + quarter_lag);
                idx += half_lag;
            }
            // Jika ketukan di antara kick (off-beat) lemah (< 45% kick utama), berarti tempo asli adalah half_bpm
            if off_beat_energy < main_beat_energy * 0.45 {
                best_bpm = half_bpm;
            }
        }
    }

    // 6. Temukan fase ketukan pertama (first beat phase) untuk Beatgrid
    let beat_frames = (frame_rate * 60.0) / best_bpm;
    let (_, best_win_start) = windows[0];
    let slice = &sharp_onset[best_win_start..(best_win_start + win_frames).min(sharp_onset.len())];
    let mut best_phase = 0.0_f32;
    let mut best_phase_score = 0.0_f32;
    let steps = beat_frames.ceil() as usize;

    for p in 0..steps.max(1) {
        let mut s = 0.0_f32;
        let mut cur = p as f32;
        while cur < slice.len() as f32 {
            s += sample_linear(slice, cur);
            cur += beat_frames;
        }
        if s > best_phase_score {
            best_phase_score = s;
            best_phase = p as f32;
        }
    }

    let global_beat_frame = best_win_start as f32 + best_phase;
    let first_beat_frame = global_beat_frame % beat_frames;
    let first_beat_sample = (first_beat_frame * hop as f32) as f64;

    ((best_bpm * 10.0).round() / 10.0, first_beat_sample)
}

#[inline]
fn sample_linear(buf: &[f32], pos: f32) -> f32 {
    let idx = pos as usize;
    if idx + 1 >= buf.len() {
        return buf.get(idx).copied().unwrap_or(0.0);
    }
    let frac = pos - idx as f32;
    buf[idx] + (buf[idx + 1] - buf[idx]) * frac
}