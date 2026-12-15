pub mod audio;
pub mod net;

use audio::{decode_audio_file, AudioEngine, DeckState};
use eframe::egui::{self, Color32, Key, Pos2, Rect, Sense, Stroke, Vec2};
use net::{NetEvent, OnlineB2bClient, RoomSignal};
use std::f32::consts::TAU;
use std::path::{Path, PathBuf};
use std::time::Instant;

const HOT_CUE_COLORS: [Color32; 8] = [
    Color32::from_rgb(244, 67, 54),   // 1: Red
    Color32::from_rgb(255, 152, 0),   // 2: Orange
    Color32::from_rgb(255, 235, 59),  // 3: Yellow
    Color32::from_rgb(0, 230, 118),   // 4: Green
    Color32::from_rgb(0, 229, 255),   // 5: Cyan
    Color32::from_rgb(41, 121, 255),  // 6: Blue
    Color32::from_rgb(179, 136, 255), // 7: Purple
    Color32::from_rgb(255, 64, 129),  // 8: Magenta
];

pub fn run_app(options: eframe::NativeOptions) -> eframe::Result {
    eframe::run_native(
        "ndeejay",
        options,
        Box::new(|_cc| Ok(Box::new(NdeejayApp::new()))),
    )
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "C" fn android_main(
    app: eframe::egui_winit::winit::platform::android::activity::AndroidApp,
) {
    use eframe::egui_winit::winit::platform::android::EventLoopBuilderExtAndroid;
    let mut options = eframe::NativeOptions::default();
    options.event_loop_builder = Some(Box::new(move |builder| {
        builder.with_android_app(app);
    }));
    let _ = run_app(options);
}

struct PartnerInfo {
    name: String,
    is_playing: bool,
    track_title: String,
    bpm: f32,
}

struct NdeejayApp {
    engine: Option<AudioEngine>,
    status_msg: String,

    // Tap BPM history
    tap_times_a: Vec<Instant>,
    tap_times_b: Vec<Instant>,
    del_cue_a: bool,
    del_cue_b: bool,

    // Built-in File Browser (Android & Desktop)
    browser_open_for_a: Option<bool>,
    browser_dir: String,
    browser_files: Vec<PathBuf>,

    // B2B Online Room
    dj_name: String,
    relay_url: String,
    room_code: String,
    client: Option<OnlineB2bClient>,
    is_online: bool,
    partner: PartnerInfo,
    chat_input: String,
    chat_log: Vec<String>,
    last_status_ping: Instant,
}

impl NdeejayApp {
    fn new() -> Self {
        let default_dir = if cfg!(target_os = "android") {
            "/storage/emulated/0/Music".to_string()
        } else {
            std::env::var("USERPROFILE")
                .or_else(|_| std::env::var("HOME"))
                .unwrap_or_else(|_| ".".to_string())
        };

        match AudioEngine::new() {
            Ok(engine) => Self {
                engine: Some(engine),
                status_msg: "ndeejay Rekordbox Mode Ready — Load track atau klik GO LIVE untuk B2B"
                    .to_string(),
                tap_times_a: Vec::new(),
                tap_times_b: Vec::new(),
                del_cue_a: false,
                del_cue_b: false,
                browser_open_for_a: None,
                browser_dir: default_dir,
                browser_files: Vec::new(),
                dj_name: "DJ 1".to_string(),
                relay_url: "ws://127.0.0.1:3000".to_string(),
                room_code: "FUNKOT-01".to_string(),
                client: None,
                is_online: false,
                partner: PartnerInfo {
                    name: "Menunggu Partner...".to_string(),
                    is_playing: false,
                    track_title: "Standby".to_string(),
                    bpm: 0.0,
                },
                chat_input: String::new(),
                chat_log: Vec::new(),
                last_status_ping: Instant::now(),
            },
            Err(err) => Self {
                engine: None,
                status_msg: format!("Audio Error: {err}"),
                tap_times_a: Vec::new(),
                tap_times_b: Vec::new(),
                del_cue_a: false,
                del_cue_b: false,
                browser_open_for_a: None,
                browser_dir: default_dir,
                browser_files: Vec::new(),
                dj_name: "DJ 1".to_string(),
                relay_url: "ws://127.0.0.1:3000".to_string(),
                room_code: "FUNKOT-01".to_string(),
                client: None,
                is_online: false,
                partner: PartnerInfo {
                    name: "Offline".to_string(),
                    is_playing: false,
                    track_title: "-".to_string(),
                    bpm: 0.0,
                },
                chat_input: String::new(),
                chat_log: Vec::new(),
                last_status_ping: Instant::now(),
            },
        }
    }

    fn scan_audio_directory(&mut self) {
        let mut found = Vec::new();
        let search_dirs = if cfg!(target_os = "android") && self.browser_dir == "/storage/emulated/0/Music" {
            vec![
                PathBuf::from("/storage/emulated/0/Music"),
                PathBuf::from("/storage/emulated/0/Download"),
                PathBuf::from("/sdcard/Music"),
                PathBuf::from("/sdcard/Download"),
            ]
        } else {
            vec![PathBuf::from(&self.browser_dir)]
        };

        for dir in search_dirs {
            if let Ok(entries) = std::fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let path = entry.path();
                    if path.is_file() {
                        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                            let ext_low = ext.to_lowercase();
                            if matches!(ext_low.as_str(), "mp3" | "wav" | "flac" | "ogg" | "m4a") {
                                found.push(path);
                            }
                        }
                    }
                }
            }
        }
        found.sort();
        found.dedup();
        self.browser_files = found;
    }

    fn load_path_to_deck(&mut self, path: &Path, is_deck_a: bool) {
        match decode_audio_file(path) {
            Ok(track) => {
                let title = track.title.clone();
                let bpm = track.base_bpm;
                if let Some(engine) = &self.engine {
                    if let Ok(mut mixer) = engine.state.lock() {
                        if is_deck_a {
                            mixer.deck_a.load_track(track);
                            self.status_msg = format!("Deck A: {title} ({bpm:.1} BPM)");
                        } else {
                            mixer.deck_b.load_track(track);
                            self.status_msg = format!("Deck B: {title} ({bpm:.1} BPM)");
                        }
                    }
                }
                self.push_status_to_room();
            }
            Err(err) => {
                self.status_msg = format!("Gagal memuat file: {err}");
            }
        }
    }

    fn trigger_load_dialog(&mut self, is_deck_a: bool) {
        #[cfg(not(target_os = "android"))]
        {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Audio Files", &["mp3", "wav", "flac", "ogg", "m4a"])
                .pick_file()
            {
                self.load_path_to_deck(&path, is_deck_a);
            }
        }

        #[cfg(target_os = "android")]
        {
            self.browser_open_for_a = Some(is_deck_a);
            self.scan_audio_directory();
        }
    }

    fn push_status_to_room(&self) {
        let Some(client) = &self.client else {
            return;
        };
        let Some(engine) = &self.engine else {
            return;
        };
        if let Ok(mixer) = engine.state.lock() {
            let (is_playing, track_title, bpm) = if mixer.deck_b.is_playing {
                (
                    true,
                    mixer
                        .deck_b
                        .track
                        .as_ref()
                        .map(|t| t.title.clone())
                        .unwrap_or_default(),
                    mixer.deck_b.effective_bpm(),
                )
            } else if mixer.deck_a.is_playing {
                (
                    true,
                    mixer
                        .deck_a
                        .track
                        .as_ref()
                        .map(|t| t.title.clone())
                        .unwrap_or_default(),
                    mixer.deck_a.effective_bpm(),
                )
            } else {
                (false, "Standby".to_string(), 0.0)
            };

            client.send_signal(RoomSignal::Status {
                name: self.dj_name.clone(),
                is_playing,
                track_title,
                bpm,
            });
        }
    }

    fn poll_network(&mut self) {
        let Some(client) = &self.client else {
            return;
        };
        let events = client.poll();
        let mut should_drop = false;

        for ev in events {
            match ev {
                NetEvent::Connected => {
                    self.is_online = true;
                    self.status_msg =
                        format!("B2B LIVE! Terhubung ke Room {}", self.room_code.to_uppercase());
                    self.push_status_to_room();
                }
                NetEvent::Disconnected(reason) => {
                    self.is_online = false;
                    self.status_msg = reason;
                    should_drop = true;
                }
                NetEvent::AudioFrame(pkt) => {
                    if let Some(engine) = &self.engine {
                        if let Ok(mut mixer) = engine.state.lock() {
                            mixer.push_remote_audio_packet(&pkt);
                        }
                    }
                }
                NetEvent::Signal(sig) => match sig {
                    RoomSignal::Status {
                        name,
                        is_playing,
                        track_title,
                        bpm,
                    } => {
                        self.partner = PartnerInfo {
                            name,
                            is_playing,
                            track_title,
                            bpm,
                        };
                    }
                    RoomSignal::Chat { sender, text } => {
                        self.chat_log.push(format!("{sender}: {text}"));
                    }
                    RoomSignal::System { text } => {
                        self.chat_log.push(format!("[SYSTEM] {text}"));
                    }
                    RoomSignal::Join { .. } => {}
                },
            }
        }

        if should_drop {
            self.client = None;
            if let Some(engine) = &self.engine {
                if let Ok(mut mixer) = engine.state.lock() {
                    mixer.tx_live_audio = None;
                }
            }
        }
    }
}

impl eframe::App for NdeejayApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_network();

        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = Color32::from_rgb(11, 14, 20);
        ctx.set_visuals(visuals);

        let mut load_a = false;
        let mut load_b = false;
        let mut any_playing = false;
        let mut status_dirty = false;

        // === TOP BAR: REKORDBOX HEADER + ONLINE B2B ===
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.heading(
                    egui::RichText::new("ndeejay // PRO DJ")
                        .color(Color32::from_rgb(0, 229, 255))
                        .strong(),
                );
                ui.separator();

                ui.label("DJ:");
                ui.add(egui::TextEdit::singleline(&mut self.dj_name).desired_width(75.0));
                ui.label("Relay:");
                ui.add(egui::TextEdit::singleline(&mut self.relay_url).desired_width(165.0));
                ui.label("Room:");
                ui.add(egui::TextEdit::singleline(&mut self.room_code).desired_width(80.0));

                if self.client.is_none() {
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new("🌐 GO LIVE")
                                    .strong()
                                    .color(Color32::BLACK),
                            )
                            .fill(Color32::from_rgb(0, 229, 255)),
                        )
                        .clicked()
                    {
                        let net_client = OnlineB2bClient::connect(
                            self.relay_url.clone(),
                            self.room_code.clone(),
                            self.dj_name.clone(),
                        );
                        if let Some(engine) = &self.engine {
                            if let Ok(mut mixer) = engine.state.lock() {
                                mixer.tx_live_audio = Some(net_client.tx_audio.clone());
                            }
                        }
                        self.client = Some(net_client);
                    }
                } else {
                    let badge = if self.is_online {
                        "● LIVE"
                    } else {
                        "● CONNECTING"
                    };
                    ui.label(
                        egui::RichText::new(badge)
                            .color(Color32::from_rgb(0, 230, 118))
                            .strong(),
                    );
                    if ui.button("✖ LEAVE").clicked() {
                        self.client = None;
                        self.is_online = false;
                        if let Some(engine) = &self.engine {
                            if let Ok(mut mixer) = engine.state.lock() {
                                mixer.tx_live_audio = None;
                            }
                        }
                    }
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Some(engine) = &self.engine {
                        if let Ok(mut mixer) = engine.state.lock() {
                            ui.add(
                                egui::Slider::new(&mut mixer.master_volume, 0.0..=1.2)
                                    .text("MASTER"),
                            );
                            ui.checkbox(&mut mixer.local_monitor, "Monitor");
                        }
                    }
                });
            });
            ui.label(
                egui::RichText::new(&self.status_msg)
                    .size(11.5)
                    .color(Color32::from_rgb(155, 168, 190)),
            );
            ui.add_space(2.0);
        });

        // === BUILT-IN TRACK BROWSER MODAL (ANDROID & DESKTOP) ===
        if let Some(target_is_a) = self.browser_open_for_a {
            let mut close_modal = false;
            let mut picked_path: Option<PathBuf> = None;

            egui::Window::new(if target_is_a {
                "Browser Lagu — Load ke DECK A"
            } else {
                "Browser Lagu — Load ke DECK B"
            })
            .collapsible(false)
            .resizable(true)
            .default_size([520.0, 380.0])
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Folder:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.browser_dir)
                            .desired_width(ui.available_width() - 125.0),
                    );
                    if ui.button("Scan").clicked() {
                        self.scan_audio_directory();
                    }
                    if ui.button("Tutup").clicked() {
                        close_modal = true;
                    }
                });
                ui.separator();

                egui::ScrollArea::vertical().show(ui, |ui| {
                    if self.browser_files.is_empty() {
                        ui.label("Tidak ada file MP3/WAV/FLAC/OGG/M4A ditemukan di folder ini.");
                    }
                    for path in &self.browser_files {
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("Unknown");
                        if ui.selectable_label(false, format!("🎵 {name}")).clicked() {
                            picked_path = Some(path.clone());
                            close_modal = true;
                        }
                    }
                });
            });

            if let Some(p) = picked_path {
                self.load_path_to_deck(&p, target_is_a);
            }
            if close_modal {
                self.browser_open_for_a = None;
            }
        }

        // === CENTRAL PANEL: REKORDBOX PERFORMANCE LAYOUT ===
        egui::CentralPanel::default().show(ctx, |ui| {
            let Some(engine) = &self.engine else {
                ui.centered_and_justified(|ui| {
                    ui.label("Audio engine tidak tersedia pada sistem ini.");
                });
                return;
            };

            let Ok(mut mixer) = engine.state.lock() else {
                return;
            };

            // Keyboard Shortcuts
            if !ctx.wants_keyboard_input() {
                ctx.input(|i| {
                    if i.key_pressed(Key::Q) && mixer.deck_a.track.is_some() {
                        mixer.deck_a.is_playing = !mixer.deck_a.is_playing;
                        status_dirty = true;
                    }
                    if i.key_pressed(Key::W) {
                        mixer.deck_a.trigger_cue();
                        status_dirty = true;
                    }
                    if i.key_pressed(Key::I) && mixer.deck_b.track.is_some() {
                        mixer.deck_b.is_playing = !mixer.deck_b.is_playing;
                        status_dirty = true;
                    }
                    if i.key_pressed(Key::O) {
                        mixer.deck_b.trigger_cue();
                        status_dirty = true;
                    }
                });
            }

            any_playing = mixer.deck_a.is_playing
                || mixer.deck_b.is_playing
                || mixer.partner_peak > 0.005;

            // === 1. REKORDBOX PARALLEL STACKED BEATGRID WAVEFORMS ===
            ui.group(|ui| {
                render_parallel_waveforms(ui, &mut mixer.deck_a, &mut mixer.deck_b);
            });

            ui.add_space(4.0);

            let bpm_a = mixer.deck_a.effective_bpm();
            let bpm_b = mixer.deck_b.effective_bpm();
            let mut open_browser_a = false;
            let mut open_browser_b = false;

            egui::ScrollArea::vertical().show(ctx_or_ui(ui), |ui| {
                ui.columns(3, |cols| {
                    // === DECK A ===
                    cols[0].group(|ui| {
                        let res = render_rekordbox_deck(
                            ui,
                            "DECK A",
                            Color32::from_rgb(0, 229, 255),
                            &mut mixer.deck_a,
                            bpm_b,
                            &mut self.tap_times_a,
                            &mut self.del_cue_a,
                        );
                        if res.load_dialog {
                            load_a = true;
                        }
                        if res.open_browser {
                            open_browser_a = true;
                        }
                        if res.changed {
                            status_dirty = true;
                        }
                    });

                    // === CENTER MIXER + MASTER VU + B2B PARTNER ===
                    cols[1].group(|ui| {
                        render_center_mixer(
                            ui,
                            &mut mixer,
                            &self.dj_name,
                            &self.partner,
                            &mut self.chat_input,
                            &mut self.chat_log,
                            &self.client,
                            &mut status_dirty,
                        );
                    });

                    // === DECK B ===
                    cols[2].group(|ui| {
                        let res = render_rekordbox_deck(
                            ui,
                            "DECK B",
                            Color32::from_rgb(255, 64, 129),
                            &mut mixer.deck_b,
                            bpm_a,
                            &mut self.tap_times_b,
                            &mut self.del_cue_b,
                        );
                        if res.load_dialog {
                            load_b = true;
                        }
                        if res.open_browser {
                            open_browser_b = true;
                        }
                        if res.changed {
                            status_dirty = true;
                        }
                    });
                });
            });

            if open_browser_a {
                self.browser_open_for_a = Some(true);
                self.scan_audio_directory();
            }
            if open_browser_b {
                self.browser_open_for_a = Some(false);
                self.scan_audio_directory();
            }
        });

        if load_a {
            self.trigger_load_dialog(true);
        }
        if load_b {
            self.trigger_load_dialog(false);
        }
        if status_dirty || (self.is_online && self.last_status_ping.elapsed().as_secs() >= 3) {
            self.push_status_to_room();
            self.last_status_ping = Instant::now();
        }
        if any_playing || self.client.is_some() {
            ctx.request_repaint();
        }
    }
}

fn ctx_or_ui(ui: &mut egui::Ui) -> &mut egui::Ui {
    ui
}

/// Stacked Parallel Zoomed Beatgrid Waveforms (Deck A atas, Deck B bawah)
fn render_parallel_waveforms(ui: &mut egui::Ui, deck_a: &mut DeckState, deck_b: &mut DeckState) {
    let total_h = 88.0;
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), total_h), Sense::click_and_drag());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, Color32::from_rgb(15, 19, 28));

    let half_h = total_h * 0.5;
    let rect_a = Rect::from_min_size(rect.min, Vec2::new(rect.width(), half_h));
    let rect_b = Rect::from_min_size(
        Pos2::new(rect.left(), rect.top() + half_h),
        Vec2::new(rect.width(), half_h),
    );

    draw_zoomed_beatgrid_lane(&p, rect_a, deck_a, Color32::from_rgb(0, 229, 255));
    draw_zoomed_beatgrid_lane(&p, rect_b, deck_b, Color32::from_rgb(255, 64, 129));

    // Garis pemisah tengah & Playhead merah Rekordbox di tengah layar
    p.line_segment(
        [
            Pos2::new(rect.left(), rect.top() + half_h),
            Pos2::new(rect.right(), rect.top() + half_h),
        ],
        Stroke::new(1.0_f32, Color32::from_rgb(40, 48, 65)),
    );
    let center_x = rect.center().x;
    p.line_segment(
        [Pos2::new(center_x, rect.top()), Pos2::new(center_x, rect.bottom())],
        Stroke::new(2.0_f32, Color32::from_rgb(255, 50, 50)),
    );

    // Drag waveform zoomed untuk beatmatch nudge halus
    if resp.dragged() {
        let dx = resp.drag_delta().x as f64;
        if let Some(pos) = resp.interact_pointer_pos() {
            if pos.y < rect.top() + half_h {
                deck_a.scratch_delta -= dx * 220.0;
            } else {
                deck_b.scratch_delta -= dx * 220.0;
            }
        }
    }
}

fn draw_zoomed_beatgrid_lane(p: &egui::Painter, rect: Rect, deck: &DeckState, accent: Color32) {
    let Some(track) = &deck.track else {
        return;
    };
    if track.fine_peaks.is_empty() {
        return;
    }

    // Window ±4 detik di sekitar playhead (total 8 detik = 1600 titik pada 200Hz)
    let window_secs = 8.0_f64;
    let pts_per_sec = 200.0_f64;
    let current_sec = deck.position / track.sample_rate as f64;
    let start_sec = current_sec - window_secs * 0.5;
    let bar_w = rect.width() / (window_secs * pts_per_sec) as f32;
    let mid_y = rect.center().y;

    let total_bins = (window_secs * pts_per_sec) as usize;
    for i in 0..total_bins {
        let t = start_sec + (i as f64 / pts_per_sec);
        if t < 0.0 {
            continue;
        }
        let bin_idx = (t * pts_per_sec) as usize;
        if bin_idx >= track.fine_peaks.len() {
            break;
        }
        let peak = track.fine_peaks[bin_idx];
        let h = (peak * rect.height() * 0.44).max(1.0);
        let x = rect.left() + i as f32 * bar_w;
        p.line_segment(
            [Pos2::new(x, mid_y - h), Pos2::new(x, mid_y + h)],
            Stroke::new(bar_w.max(1.0), accent),
        );
    }

    // Gambar garis Beatgrid Rekordbox
    let bpm = deck.manual_bpm.max(40.0) as f64;
    let beat_sec = 60.0 / bpm;
    let offset_sec = deck.beat_offset_samples / track.sample_rate as f64;
    let first_beat_idx = ((start_sec - offset_sec) / beat_sec).floor() as i64;
    let last_beat_idx = ((start_sec + window_secs - offset_sec) / beat_sec).ceil() as i64;

    for b in first_beat_idx..=last_beat_idx {
        let bt = offset_sec + b as f64 * beat_sec;
        if bt < 0.0 {
            continue;
        }
        let ratio = ((bt - start_sec) / window_secs) as f32;
        if (0.0..=1.0).contains(&ratio) {
            let bx = rect.left() + ratio * rect.width();
            let is_downbeat = b.rem_euclid(4) == 0;
            let color = if is_downbeat {
                Color32::from_rgb(255, 82, 82)
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 110)
            };
            p.line_segment(
                [Pos2::new(bx, rect.top()), Pos2::new(bx, rect.bottom())],
                Stroke::new(if is_downbeat { 1.6_f32 } else { 1.0_f32 }, color),
            );
        }
    }
}

struct DeckActionResult {
    load_dialog: bool,
    open_browser: bool,
    changed: bool,
}

fn render_rekordbox_deck(
    ui: &mut egui::Ui,
    label: &str,
    accent: Color32,
    deck: &mut DeckState,
    other_deck_bpm: f32,
    tap_times: &mut Vec<Instant>,
    del_cue_mode: &mut bool,
) -> DeckActionResult {
    let mut res = DeckActionResult {
        load_dialog: false,
        open_browser: false,
        changed: false,
    };

    // Header + Tombol Load & Folder
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).strong().size(16.0).color(accent));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("📂 LOAD").clicked() {
                res.load_dialog = true;
            }
            if ui.button("📁 LIST").clicked() {
                res.open_browser = true;
            }
        });
    });

    // Judul Lagu & Info BPM + Kontrol Beatgrid
    let (title, progress, elapsed_sec, total_sec, eff_bpm) = if let Some(track) = &deck.track {
        let total_samples = track.samples.len().max(1) as f64;
        let prog = (deck.position / total_samples).clamp(0.0, 1.0) as f32;
        let elapsed = deck.position / track.sample_rate as f64;
        let total = total_samples / track.sample_rate as f64;
        (
            track.title.clone(),
            prog,
            elapsed,
            total,
            deck.manual_bpm * deck.speed,
        )
    } else {
        ("No Track Loaded".to_string(), 0.0, 0.0, 0.0, 0.0)
    };

    ui.label(
        egui::RichText::new(title)
            .strong()
            .size(13.5)
            .color(Color32::WHITE),
    );

    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format!(
                "{:02}:{:02}/{:02}:{:02} | {:.1} BPM ({:+.1}%)",
                (elapsed_sec as u64) / 60,
                (elapsed_sec as u64) % 60,
                (total_sec as u64) / 60,
                (total_sec as u64) % 60,
                eff_bpm,
                (deck.speed - 1.0) * 100.0
            ))
            .monospace()
            .size(11.5)
            .color(Color32::LIGHT_GRAY),
        );

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new("SYNC")
                            .strong()
                            .size(11.0)
                            .color(Color32::BLACK),
                    )
                    .fill(accent),
                )
                .clicked()
            {
                if deck.track.is_some() && other_deck_bpm > 0.0 && deck.manual_bpm > 0.0 {
                    let min_s = 1.0 - deck.tempo_range;
                    let max_s = 1.0 + deck.tempo_range;
                    deck.speed = (other_deck_bpm / deck.manual_bpm).clamp(min_s, max_s);
                    res.changed = true;
                }
            }
        });
    });

    // Koreksi BPM Rekordbox: ÷2, ×2, TAP, Grid Shift
    ui.horizontal(|ui| {
        if ui.small_button("÷2").clicked() && deck.track.is_some() {
            deck.manual_bpm = (deck.manual_bpm * 0.5).max(60.0);
            res.changed = true;
        }
        if ui.small_button("×2").clicked() && deck.track.is_some() {
            deck.manual_bpm = (deck.manual_bpm * 2.0).min(240.0);
            res.changed = true;
        }
        if ui.small_button("TAP").clicked() && deck.track.is_some() {
            let now = Instant::now();
            if let Some(&last) = tap_times.last() {
                if now.duration_since(last).as_secs_f32() > 2.0 {
                    tap_times.clear();
                }
            }
            tap_times.push(now);
            if tap_times.len() > 6 {
                tap_times.remove(0);
            }
            if tap_times.len() >= 2 {
                let span = tap_times
                    .last()
                    .unwrap()
                    .duration_since(*tap_times.first().unwrap())
                    .as_secs_f32();
                if span > 0.2 {
                    let avg_interval = span / (tap_times.len() - 1) as f32;
                    let tapped = (60.0 / avg_interval).clamp(60.0, 220.0);
                    deck.manual_bpm = (tapped * 10.0).round() / 10.0;
                    res.changed = true;
                }
            }
        }
        ui.separator();
        ui.label(egui::RichText::new("GRID:").size(10.5));
        if ui.small_button("<").clicked() {
            deck.beat_offset_samples -= 600.0;
        }
        if ui.small_button(">").clicked() {
            deck.beat_offset_samples += 600.0;
        }
    });

    // Full Track Overview Waveform + Loop Overlay + Hot Cue Markers
    let (wf_rect, wf_resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 46.0), Sense::click_and_drag());
    let painter = ui.painter_at(wf_rect);
    painter.rect_filled(wf_rect, 4.0, Color32::from_rgb(20, 25, 36));

    if let Some(track) = &deck.track {
        let total_len = track.samples.len().max(1) as f64;
        let peaks = &track.waveform_peaks;
        if !peaks.is_empty() {
            let bar_w = wf_rect.width() / peaks.len() as f32;
            let mid_y = wf_rect.center().y;
            for (i, &peak) in peaks.iter().enumerate() {
                let norm_x = i as f32 / peaks.len() as f32;
                let color = if norm_x <= progress {
                    accent
                } else {
                    Color32::from_rgb(70, 80, 100)
                };
                let h = (peak * wf_rect.height() * 0.44).max(1.5);
                let x = wf_rect.left() + i as f32 * bar_w;
                painter.line_segment(
                    [Pos2::new(x, mid_y - h), Pos2::new(x, mid_y + h)],
                    Stroke::new((bar_w * 0.8).max(1.0), color),
                );
            }
        }

        // Active Loop Highlight
        if deck.loop_active && deck.loop_end > deck.loop_start {
            let lx0 = wf_rect.left() + (deck.loop_start / total_len) as f32 * wf_rect.width();
            let lx1 = wf_rect.left() + (deck.loop_end / total_len) as f32 * wf_rect.width();
            painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(lx0, wf_rect.top()),
                    Pos2::new(lx1.max(lx0 + 2.0), wf_rect.bottom()),
                ),
                0.0,
                Color32::from_rgba_unmultiplied(0, 230, 118, 65),
            );
        }

        // Hot Cue Markers on Overview
        for (idx, hc) in deck.hot_cues.iter().enumerate() {
            if let Some(pos) = hc {
                let hx = wf_rect.left() + (*pos / total_len) as f32 * wf_rect.width();
                painter.line_segment(
                    [Pos2::new(hx, wf_rect.top()), Pos2::new(hx, wf_rect.bottom())],
                    Stroke::new(1.5_f32, HOT_CUE_COLORS[idx]),
                );
            }
        }

        let play_x = wf_rect.left() + progress * wf_rect.width();
        painter.line_segment(
            [Pos2::new(play_x, wf_rect.top()), Pos2::new(play_x, wf_rect.bottom())],
            Stroke::new(2.0_f32, Color32::WHITE),
        );

        if wf_resp.clicked() || wf_resp.dragged() {
            if let Some(pos) = wf_resp.interact_pointer_pos() {
                let ratio = ((pos.x - wf_rect.left()) / wf_rect.width()).clamp(0.0, 1.0) as f64;
                deck.position = ratio * track.samples.len() as f64;
            }
        }
    }

    // === AUTO BEAT LOOP & BEAT JUMP BAR ===
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("LOOP:").size(10.5).strong());
        for beats in [1.0_f32, 2.0, 4.0, 8.0] {
            let active = deck.loop_active && (deck.loop_beats - beats).abs() < 0.01;
            let btn = egui::Button::new(
                egui::RichText::new(format!("{}", beats as u32))
                    .size(10.5)
                    .color(if active { Color32::BLACK } else { Color32::WHITE }),
            )
            .fill(if active {
                Color32::from_rgb(0, 230, 118)
            } else {
                Color32::from_rgb(32, 38, 52)
            });
            if ui.add(btn).clicked() {
                if active {
                    deck.loop_active = false;
                } else {
                    deck.set_auto_loop(beats);
                }
            }
        }
        if ui.small_button("1/2").clicked() {
            deck.halve_loop();
        }
        if ui.small_button("2X").clicked() {
            deck.double_loop();
        }
        if ui.small_button("IN").clicked() {
            deck.loop_start = deck.position;
        }
        if ui.small_button("OUT").clicked() {
            if deck.position > deck.loop_start + 100.0 {
                deck.loop_end = deck.position;
                deck.loop_active = true;
            }
        }
        if ui
            .add(
                egui::Button::new(egui::RichText::new("EXIT").size(10.5).color(if deck.loop_active {
                    Color32::BLACK
                } else {
                    Color32::GRAY
                }))
                .fill(if deck.loop_active {
                    Color32::from_rgb(255, 193, 7)
                } else {
                    Color32::from_rgb(26, 31, 44)
                }),
            )
            .clicked()
        {
            deck.loop_active = !deck.loop_active;
        }
    });

    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("JUMP:").size(10.5).strong());
        if ui.small_button("<4").clicked() {
            deck.beat_jump(-4.0);
        }
        if ui.small_button("<1").clicked() {
            deck.beat_jump(-1.0);
        }
        if ui.small_button("1>").clicked() {
            deck.beat_jump(1.0);
        }
        if ui.small_button("4>").clicked() {
            deck.beat_jump(4.0);
        }
        ui.separator();
        let del_btn = egui::Button::new(
            egui::RichText::new("DEL CUE")
                .size(10.0)
                .color(if *del_cue_mode {
                    Color32::WHITE
                } else {
                    Color32::LIGHT_GRAY
                }),
        )
        .fill(if *del_cue_mode {
            Color32::from_rgb(220, 38, 38)
        } else {
            Color32::from_rgb(32, 38, 52)
        });
        if ui.add(del_btn).clicked() {
            *del_cue_mode = !*del_cue_mode;
        }
    });

    // === 8 REKORDBOX HOT CUE PADS (2x4) ===
    ui.columns(4, |pad_cols| {
        for i in 0..8 {
            let col = &mut pad_cols[i % 4];
            let is_set = deck.hot_cues[i].is_some();
            let pad_color = if is_set {
                HOT_CUE_COLORS[i]
            } else {
                Color32::from_rgb(30, 36, 48)
            };
            let text_color = if is_set {
                Color32::BLACK
            } else {
                HOT_CUE_COLORS[i]
            };
            let btn = egui::Button::new(
                egui::RichText::new(format!("PAD {}", i + 1))
                    .strong()
                    .size(11.0)
                    .color(text_color),
            )
            .fill(pad_color)
            .min_size(Vec2::new(col.available_width(), 24.0));

            if col.add(btn).clicked() {
                deck.trigger_hot_cue(i, *del_cue_mode);
                if *del_cue_mode {
                    *del_cue_mode = false;
                }
            }
        }
    });

    ui.add_space(4.0);

    // === SPINNING JOG WHEEL + TEMPO SLIDER ===
    ui.horizontal(|ui| {
        let jog_size = 155.0;
        let (jog_rect, jog_resp) =
            ui.allocate_exact_size(Vec2::splat(jog_size), Sense::click_and_drag());
        let center = jog_rect.center();
        let radius = jog_size * 0.48;

        if jog_resp.dragged() {
            let delta = jog_resp.drag_delta();
            deck.scratch_delta += (delta.x + delta.y) as f64 * 180.0;
        }

        let angle = if let Some(track) = &deck.track {
            let secs = deck.position / track.sample_rate as f64;
            (secs as f32 * 0.555 * TAU) % TAU
        } else {
            0.0
        };

        let p = ui.painter();
        p.circle_filled(center, radius, Color32::from_rgb(22, 27, 38));
        p.circle_stroke(center, radius, Stroke::new(3.5_f32, accent));
        for r_factor in [0.84, 0.70, 0.56] {
            p.circle_stroke(
                center,
                radius * r_factor,
                Stroke::new(1.0_f32, Color32::from_rgb(45, 52, 68)),
            );
        }
        let marker_end = Pos2::new(
            center.x + angle.cos() * (radius * 0.88),
            center.y + angle.sin() * (radius * 0.88),
        );
        let marker_start = Pos2::new(
            center.x + angle.cos() * (radius * 0.30),
            center.y + angle.sin() * (radius * 0.30),
        );
        p.line_segment([marker_start, marker_end], Stroke::new(3.5_f32, accent));
        p.circle_filled(center, radius * 0.28, Color32::from_rgb(13, 16, 23));
        p.circle_stroke(center, radius * 0.28, Stroke::new(2.0_f32, Color32::WHITE));

        // Tempo Range & Pitch Fader di samping Jog Wheel
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                let range_label = format!("±{}%", (deck.tempo_range * 100.0).round() as u32);
                if ui.small_button(range_label).clicked() {
                    deck.tempo_range = match (deck.tempo_range * 100.0).round() as u32 {
                        6 => 0.10,
                        10 => 0.16,
                        16 => 0.50,
                        _ => 0.06,
                    };
                    deck.speed = deck
                        .speed
                        .clamp(1.0 - deck.tempo_range, 1.0 + deck.tempo_range);
                    res.changed = true;
                }
                if ui.small_button("0%").clicked() {
                    deck.speed = 1.0;
                    res.changed = true;
                }
            });

            let min_s = 1.0 - deck.tempo_range;
            let max_s = 1.0 + deck.tempo_range;
            if ui
                .add(
                    egui::Slider::new(&mut deck.speed, min_s..=max_s)
                        .vertical()
                        .show_value(false),
                )
                .changed()
            {
                res.changed = true;
            }
        });
    });

    ui.add_space(4.0);

    // === CUE & PLAY/PAUSE ===
    ui.horizontal(|ui| {
        let cue_btn = egui::Button::new(
            egui::RichText::new("CUE")
                .strong()
                .size(14.5)
                .color(Color32::BLACK),
        )
        .fill(Color32::from_rgb(255, 193, 7))
        .min_size(Vec2::new(95.0, 38.0));

        if ui.add(cue_btn).clicked() {
            deck.trigger_cue();
            res.changed = true;
        }

        ui.add_space(8.0);

        let (play_text, play_bg) = if deck.is_playing {
            ("PAUSE", Color32::from_rgb(244, 67, 54))
        } else {
            ("PLAY", Color32::from_rgb(0, 230, 118))
        };

        let play_btn = egui::Button::new(
            egui::RichText::new(play_text)
                .strong()
                .size(14.5)
                .color(Color32::BLACK),
        )
        .fill(play_bg)
        .min_size(Vec2::new(125.0, 38.0));

        if ui.add(play_btn).clicked() && deck.track.is_some() {
            deck.is_playing = !deck.is_playing;
            res.changed = true;
        }
    });

    res
}

#[allow(clippy::too_many_arguments)]
fn render_center_mixer(
    ui: &mut egui::Ui,
    mixer: &mut audio::MixerState,
    dj_name: &str,
    partner: &PartnerInfo,
    chat_input: &mut String,
    chat_log: &mut Vec<String>,
    client: &Option<OnlineB2bClient>,
    status_dirty: &mut bool,
) {
    ui.columns(2, |mix_cols| {
        render_channel_strip(
            &mut mix_cols[0],
            "CH A",
            Color32::from_rgb(0, 229, 255),
            &mut mixer.deck_a,
        );
        render_channel_strip(
            &mut mix_cols[1],
            "CH B",
            Color32::from_rgb(255, 64, 129),
            &mut mixer.deck_b,
        );
    });

    ui.add_space(4.0);
    // Master Stereo VU Meter
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("MST:").size(10.5).strong());
        let w = (ui.available_width() - 10.0) * 0.5;
        for peak in [mixer.master_peak_l, mixer.master_peak_r] {
            let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 6.0), Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, 2.0, Color32::from_rgb(22, 27, 38));
            let fill_w = peak.clamp(0.0, 1.0) * w;
            let bar_color = if peak > 0.9 {
                Color32::RED
            } else {
                Color32::from_rgb(0, 230, 118)
            };
            p.rect_filled(
                Rect::from_min_size(rect.min, Vec2::new(fill_w, 6.0)),
                2.0,
                bar_color,
            );
        }
    });

    ui.add_space(4.0);
    ui.vertical_centered(|ui| {
        ui.spacing_mut().slider_width = 220.0;
        ui.add(egui::Slider::new(&mut mixer.crossfader, -1.0..=1.0).show_value(false));
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("A")
                    .color(Color32::from_rgb(0, 229, 255))
                    .strong(),
            );
            ui.add_space(82.0);
            if ui.small_button("CENTER").clicked() {
                mixer.crossfader = 0.0;
            }
            ui.add_space(74.0);
            ui.label(
                egui::RichText::new("B")
                    .color(Color32::from_rgb(255, 64, 129))
                    .strong(),
            );
        });
    });

    ui.add_space(4.0);
    ui.separator();

    // B2B Partner Stream
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("B2B STREAM")
                .strong()
                .size(11.5)
                .color(Color32::from_rgb(0, 229, 255)),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new("SYNC PARTNER")
                            .size(10.5)
                            .strong()
                            .color(Color32::WHITE),
                    )
                    .fill(Color32::from_rgb(255, 64, 129)),
                )
                .clicked()
                && partner.bpm > 0.0
            {
                let target = if !mixer.deck_a.is_playing && mixer.deck_a.track.is_some() {
                    &mut mixer.deck_a
                } else {
                    &mut mixer.deck_b
                };
                if target.track.is_some() && target.manual_bpm > 0.0 {
                    let min_s = 1.0 - target.tempo_range;
                    let max_s = 1.0 + target.tempo_range;
                    target.speed = (partner.bpm / target.manual_bpm).clamp(min_s, max_s);
                    *status_dirty = true;
                }
            }
        });
    });

    ui.horizontal(|ui| {
        let (dot, col) = if partner.is_playing {
            ("● LIVE", Color32::from_rgb(0, 230, 118))
        } else {
            ("○ IDLE", Color32::GRAY)
        };
        ui.label(egui::RichText::new(dot).color(col).strong().size(11.0));
        ui.label(
            egui::RichText::new(format!(
                "{} • {} ({:.1} BPM)",
                partner.name, partner.track_title, partner.bpm
            ))
            .size(11.0)
            .color(Color32::LIGHT_GRAY),
        );
    });

    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("IN:").size(10.5));
        let bar_w = 115.0;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(bar_w, 7.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, 3.0, Color32::from_rgb(22, 27, 38));
        let fill_w = (mixer.partner_peak * 2.2).clamp(0.0, 1.0) * bar_w;
        p.rect_filled(
            Rect::from_min_size(rect.min, Vec2::new(fill_w, 7.0)),
            3.0,
            Color32::from_rgb(0, 230, 118),
        );
        ui.add(egui::Slider::new(&mut mixer.partner_volume, 0.0..=1.5).show_value(false));
    });

    ui.separator();

    egui::ScrollArea::vertical()
        .max_height(64.0)
        .stick_to_bottom(true)
        .show(ui, |ui| {
            for line in chat_log.iter() {
                ui.label(
                    egui::RichText::new(line)
                        .size(11.0)
                        .color(Color32::LIGHT_GRAY),
                );
            }
        });

    ui.horizontal(|ui| {
        let resp = ui.add(
            egui::TextEdit::singleline(chat_input)
                .desired_width(ui.available_width() - 52.0)
                .hint_text("Chat booth..."),
        );
        let send_clicked = ui.button("Kirim").clicked();
        let enter_pressed = resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if (send_clicked || enter_pressed) && !chat_input.trim().is_empty() {
            let text = chat_input.trim().to_string();
            chat_log.push(format!("{dj_name}: {text}"));
            if let Some(c) = client {
                c.send_signal(RoomSignal::Chat {
                    sender: dj_name.to_string(),
                    text,
                });
            }
            chat_input.clear();
        }
    });
}

fn render_channel_strip(ui: &mut egui::Ui, name: &str, accent: Color32, deck: &mut DeckState) {
    ui.vertical_centered(|ui| {
        ui.label(egui::RichText::new(name).strong().color(accent));

        ui.label(egui::RichText::new("HIGH").size(10.0));
        ui.add(egui::Slider::new(&mut deck.eq_high, 0.0..=2.0).show_value(false));
        ui.label(egui::RichText::new("MID").size(10.0));
        ui.add(egui::Slider::new(&mut deck.eq_mid, 0.0..=2.0).show_value(false));
        ui.label(egui::RichText::new("LOW").size(10.0));
        ui.add(egui::Slider::new(&mut deck.eq_low, 0.0..=2.0).show_value(false));

        ui.label(
            egui::RichText::new("COLOR FX (LPF/HPF)")
                .size(9.5)
                .color(Color32::from_rgb(0, 229, 255)),
        );
        ui.add(egui::Slider::new(&mut deck.color_fx, -1.0..=1.0).show_value(false));

        if ui.small_button("RESET EQ/FX").clicked() {
            deck.eq_high = 1.0;
            deck.eq_mid = 1.0;
            deck.eq_low = 1.0;
            deck.color_fx = 0.0;
        }

        ui.label(egui::RichText::new("CH VOL").size(10.0));
        ui.add(
            egui::Slider::new(&mut deck.volume, 0.0..=1.0)
                .vertical()
                .show_value(false),
        );
    });
}