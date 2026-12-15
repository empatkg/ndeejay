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
    pub base_bpm: f32,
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

pub struct DeckState {
    pub track: Option<Arc<TrackData>>,
    pub is_playing: bool,
    pub position: f64,
    pub cue_position: f64,
    pub speed: f32,
    pub volume: f32,
    pub eq_low: f32,
    pub eq_mid: f32,
    pub eq_high: f32,
    pub scratch_delta: f64,
    eq_filter: EqFilter,
}

impl DeckState {
    pub fn new() -> Self {
        Self {
            track: None,
            is_playing: false,
            position: 0.0,
            cue_position: 0.0,
            speed: 1.0,
            volume: 0.85,
            eq_low: 1.0,
            eq_mid: 1.0,
            eq_high: 1.0,
            scratch_delta: 0.0,
            eq_filter: EqFilter::new(),
        }
    }

    pub fn load_track(&mut self, track: TrackData) {
        self.track = Some(Arc::new(track));
        self.is_playing = false;
        self.position = 0.0;
        self.cue_position = 0.0;
        self.eq_filter = EqFilter::new();
    }

    pub fn effective_bpm(&self) -> f32 {
        self.track
            .as_ref()
            .map(|t| t.base_bpm * self.speed)
            .unwrap_or(0.0)
    }

    pub fn trigger_cue(&mut self) {
        if self.is_playing {
            self.is_playing = false;
            self.position = self.cue_position;
        } else {
            self.cue_position = self.position;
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

        [eq_out[0] * self.volume, eq_out[1] * self.volume]
    }
}

pub struct MixerState {
    pub deck_a: DeckState,
    pub deck_b: DeckState,
    pub crossfader: f32,
    pub master_volume: f32,
    pub local_monitor: bool,

    // B2B Live Audio Stream (dari & ke partner online)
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
            partner_volume: 1.0,
            partner_peak: 0.0,
            partner_rx_buffer: VecDeque::with_capacity(24000),
            tx_live_audio: None,
            tx_accum: Vec::with_capacity(1024),
            tx_skip_toggle: false,
        }
    }

    /// Terima paket audio B2B dari network dan masukkan ke jitter buffer lokal
    pub fn push_remote_audio_packet(&mut self, packet: &[u8]) {
        if packet.len() < 8 {
            return;
        }
        let pcm_bytes = &packet[4..];
        for chunk in pcm_bytes.chunks_exact(4) {
            let l = i16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 32768.0;
            let r = i16::from_le_bytes([chunk[2], chunk[3]]) as f32 / 32768.0;
            // Duplikasi 2x untuk mengembalikan sample rate setengah (48kHz/44.1kHz)
            self.partner_rx_buffer.push_back([l, r]);
            self.partner_rx_buffer.push_back([l, r]);
        }
        // Jaga latensi maksimal ~0.4 detik agar tetap real-time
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

                let mut peak_acc = 0.0_f32;

                for frame in data.chunks_mut(channels) {
                    let a = mixer.deck_a.next_sample(sample_rate);
                    let b = mixer.deck_b.next_sample(sample_rate);

                    let local_l = ((a[0] * gain_a + b[0] * gain_b) * master).clamp(-1.0, 1.0);
                    let local_r = ((a[1] * gain_a + b[1] * gain_b) * master).clamp(-1.0, 1.0);

                    // Kirim master mix lokal ke partner B2B (tanpa feedback audio partner)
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

                    // Ambil sampel audio live dari partner B2B
                    let partner = mixer.partner_rx_buffer.pop_front().unwrap_or([0.0, 0.0]);
                    let p_l = partner[0] * partner_vol;
                    let p_r = partner[1] * partner_vol;
                    peak_acc = peak_acc.max(p_l.abs().max(p_r.abs()));

                    let out_l = (local_l * mon_gain + p_l).clamp(-1.0, 1.0);
                    let out_r = (local_r * mon_gain + p_r).clamp(-1.0, 1.0);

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

                mixer.partner_peak = mixer.partner_peak * 0.7 + peak_acc * 0.3;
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

    let bins = 240;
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

    let base_bpm = estimate_bpm(&samples, sample_rate);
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
        base_bpm,
    })
}

fn estimate_bpm(samples: &[[f32; 2]], sample_rate: u32) -> f32 {
    if samples.len() < sample_rate as usize * 4 {
        return 120.0;
    }
    let hop = (sample_rate as usize / 100).max(1);
    let max_window = (sample_rate as usize * 20).min(samples.len());
    let start = (samples.len() - max_window) / 2;
    let slice = &samples[start..start + max_window];

    let energies: Vec<f32> = slice
        .chunks(hop)
        .map(|c| {
            let sum: f32 = c.iter().map(|s| s[0] * s[0] + s[1] * s[1]).sum();
            (sum / c.len() as f32).sqrt()
        })
        .collect();

    if energies.len() < 100 {
        return 120.0;
    }

    let mut onset = vec![0.0_f32; energies.len()];
    for i in 1..energies.len() {
        onset[i] = (energies[i] - energies[i - 1]).max(0.0);
    }

    let frame_rate = sample_rate as f32 / hop as f32;
    let min_lag = (frame_rate * 60.0 / 165.0).round() as usize;
    let max_lag = (frame_rate * 60.0 / 75.0).round() as usize;
    let mut best_lag = (frame_rate * 60.0 / 120.0).round() as usize;
    let mut best_score = 0.0_f32;

    for lag in min_lag..=max_lag.min(onset.len() / 2) {
        let mut score = 0.0_f32;
        for i in 0..(onset.len() - lag) {
            score += onset[i] * onset[i + lag];
        }
        if score > best_score {
            best_score = score;
            best_lag = lag;
        }
    }

    let bpm = (frame_rate * 60.0) / best_lag as f32;
    (bpm * 10.0).round() / 10.0
}