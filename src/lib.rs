pub mod audio;
pub mod net;

use audio::{
    decode_audio_file, AudioEngine, BeatFxType, ColorFxType, CrossfaderCurve, DeckState, FxTarget,
    JogTouchZone,
};
use eframe::egui::{self, Color32, Key, PointerButton, Pos2, Rect, Sense, Stroke, Vec2};
use net::{NetEvent, OnlineB2bClient, RoomSignal};
use std::f32::consts::{PI, TAU};
use std::path::{Path, PathBuf};
use std::time::Instant;

const HOT_CUE_COLORS: [Color32; 8] = [
    Color32::from_rgb(244, 67, 54),   // A
    Color32::from_rgb(255, 152, 0),   // B
    Color32::from_rgb(255, 235, 59),  // C
    Color32::from_rgb(0, 230, 118),   // D
    Color32::from_rgb(0, 229, 255),   // E
    Color32::from_rgb(41, 121, 255),  // F
    Color32::from_rgb(179, 136, 255), // G
    Color32::from_rgb(255, 64, 129),  // H
];

const BPM_RANGES: [(&str, (f32, f32)); 3] = [
    ("78-155 (Rekordbox)", (78.0, 155.0)),
    ("95-190 (Funkot 180)", (95.0, 190.0)),
    ("85-205 (Wide)", (85.0, 205.0)),
];

pub fn run_app(options: eframe::NativeOptions) -> eframe::Result {
    eframe::run_native(
        "ndeejay — CDJ-3000 × DJM-A10 Pro DJ Link",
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

    bpm_range_idx: usize,
    tap_times_a: Vec<Instant>,
    tap_times_b: Vec<Instant>,
    tap_times_fx: Vec<Instant>,
    del_cue_a: bool,
    del_cue_b: bool,

    last_jog_angle_a: Option<f32>,
    last_jog_angle_b: Option<f32>,

    browser_dir: String,
    browser_files: Vec<PathBuf>,
    browser_search: String,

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
                .map(|p| format!("{p}\\Music"))
                .or_else(|_| std::env::var("HOME").map(|p| format!("{p}/Music")))
                .unwrap_or_else(|_| ".".to_string())
        };

        let mut app = match AudioEngine::new() {
            Ok(engine) => Self {
                engine: Some(engine),
                status_msg:
                    "PRO DJ LINK READY — Top Platter = Vinyl Scratch & Backspin | Outer Ring = Pitch Bend | Double-click knob = Reset"
                        .to_string(),
                bpm_range_idx: 0,
                tap_times_a: Vec::new(),
                tap_times_b: Vec::new(),
                tap_times_fx: Vec::new(),
                del_cue_a: false,
                del_cue_b: false,
                last_jog_angle_a: None,
                last_jog_angle_b: None,
                browser_dir: default_dir,
                browser_files: Vec::new(),
                browser_search: String::new(),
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
                bpm_range_idx: 0,
                tap_times_a: Vec::new(),
                tap_times_b: Vec::new(),
                tap_times_fx: Vec::new(),
                del_cue_a: false,
                del_cue_b: false,
                last_jog_angle_a: None,
                last_jog_angle_b: None,
                browser_dir: default_dir,
                browser_files: Vec::new(),
                browser_search: String::new(),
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
        };
        app.scan_audio_directory();
        app
    }

    fn selected_bpm_range(&self) -> (f32, f32) {
        BPM_RANGES
            .get(self.bpm_range_idx)
            .map(|r| r.1)
            .unwrap_or((78.0, 155.0))
    }

    fn scan_audio_directory(&mut self) {
        let mut found = Vec::new();
        let search_dirs = if cfg!(target_os = "android")
            && self.browser_dir == "/storage/emulated/0/Music"
        {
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
        let range = self.selected_bpm_range();
        match decode_audio_file(path, range) {
            Ok(track) => {
                let title = track.title.clone();
                let bpm = track.base_bpm;
                let key = track.camelot_key.clone();
                if let Some(engine) = &self.engine {
                    if let Ok(mut mixer) = engine.state.lock() {
                        if is_deck_a {
                            mixer.deck_a.load_track(track);
                            self.status_msg =
                                format!("CDJ-3000 [1]: {title} — {bpm:.1} BPM • KEY {key}");
                        } else {
                            mixer.deck_b.load_track(track);
                            self.status_msg =
                                format!("CDJ-3000 [2]: {title} — {bpm:.1} BPM • KEY {key}");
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

    fn trigger_native_file_dialog(&mut self, is_deck_a: bool) {
        #[cfg(not(target_os = "android"))]
        {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("Audio Files", &["mp3", "wav", "flac", "ogg", "m4a"])
                .pick_file()
            {
                if let Some(parent) = path.parent() {
                    self.browser_dir = parent.to_string_lossy().to_string();
                    self.scan_audio_directory();
                }
                self.load_path_to_deck(&path, is_deck_a);
            }
        }

        #[cfg(target_os = "android")]
        {
            let _ = is_deck_a;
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

fn draw_hardware_box(ui: &egui::Ui, rect: Rect, border_col: Color32) {
    let p = ui.painter();
    p.rect_filled(rect, 5.0, Color32::from_rgb(18, 21, 27));
    p.rect_stroke(rect, 5.0, Stroke::new(1.2, border_col));
}

fn render_rotary_knob(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default_val: f32,
    accent: Color32,
    size: f32,
) -> bool {
    let mut changed = false;
    let min_v = *range.start();
    let max_v = *range.end();

    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click_and_drag());

        if resp.dragged() {
            let delta = -resp.drag_delta().y + resp.drag_delta().x * 0.4;
            let span = max_v - min_v;
            *value = (*value + (delta / 90.0) * span).clamp(min_v, max_v);
            changed = true;
        }
        let dbl = resp.double_clicked()
            || (resp.hovered()
                && ui.input(|i| i.pointer.button_double_clicked(PointerButton::Primary)));
        if dbl {
            *value = default_val;
            changed = true;
        }

        let norm = ((*value - min_v) / (max_v - min_v).max(0.0001)).clamp(0.0, 1.0);
        let start_ang = -PI * 0.75 - PI * 0.5;
        let end_ang = PI * 0.75 - PI * 0.5;
        let cur_ang = start_ang + norm * (end_ang - start_ang);

        let center = rect.center();
        let r = size * 0.44;
        let p = ui.painter();

        p.circle_filled(center, r, Color32::from_rgb(25, 29, 37));
        p.circle_stroke(center, r, Stroke::new(1.4, Color32::from_rgb(68, 76, 92)));

        let steps = 14;
        let def_norm = ((default_val - min_v) / (max_v - min_v).max(0.0001)).clamp(0.0, 1.0);
        let a_from = start_ang + def_norm.min(norm) * (end_ang - start_ang);
        let a_to = start_ang + def_norm.max(norm) * (end_ang - start_ang);
        if (a_to - a_from).abs() > 0.02 {
            for s in 0..steps {
                let t0 = a_from + (s as f32 / steps as f32) * (a_to - a_from);
                let t1 = a_from + ((s + 1) as f32 / steps as f32) * (a_to - a_from);
                p.line_segment(
                    [
                        Pos2::new(center.x + t0.cos() * (r + 1.5), center.y + t0.sin() * (r + 1.5)),
                        Pos2::new(center.x + t1.cos() * (r + 1.5), center.y + t1.sin() * (r + 1.5)),
                    ],
                    Stroke::new(2.0, accent),
                );
            }
        }

        let notch_col = if (*value - default_val).abs() < 0.015 {
            Color32::WHITE
        } else {
            accent
        };
        p.line_segment(
            [
                Pos2::new(
                    center.x + cur_ang.cos() * (r * 0.25),
                    center.y + cur_ang.sin() * (r * 0.25),
                ),
                Pos2::new(
                    center.x + cur_ang.cos() * (r * 0.90),
                    center.y + cur_ang.sin() * (r * 0.90),
                ),
            ],
            Stroke::new(2.1, notch_col),
        );

        if !label.is_empty() {
            ui.label(
                egui::RichText::new(label)
                    .size(8.0)
                    .color(Color32::LIGHT_GRAY),
            );
        }
    });

    changed
}

fn resettable_slider(
    ui: &mut egui::Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default_val: f32,
    vertical: bool,
    show_value: bool,
    text: Option<&str>,
) -> (egui::Response, bool) {
    let mut slider = egui::Slider::new(value, range).show_value(show_value);
    if vertical {
        slider = slider.vertical();
    }
    if let Some(t) = text {
        slider = slider.text(t);
    }
    let resp = ui.add(slider);
    let mut changed = resp.changed();
    let dbl = resp.double_clicked()
        || (resp.hovered() && ui.input(|i| i.pointer.button_double_clicked(PointerButton::Primary)));
    if dbl {
        *value = default_val;
        changed = true;
    }
    (resp, changed)
}

impl eframe::App for NdeejayApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_network();

        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = Color32::from_rgb(13, 15, 19);
        visuals.window_fill = Color32::from_rgb(18, 21, 26);
        ctx.set_visuals(visuals);

        let mut load_dialog_a = false;
        let mut load_dialog_b = false;
        let mut load_file_to_a: Option<PathBuf> = None;
        let mut load_file_to_b: Option<PathBuf> = None;
        let mut rescan_browser = false;
        let mut any_playing = false;
        let mut status_dirty = false;
        let dt = ctx.input(|i| i.stable_dt).clamp(0.004, 0.05);

        // === TOP PRO DJ LINK HEADER ===
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("ndeejay")
                        .size(15.0)
                        .color(Color32::WHITE)
                        .strong(),
                );
                ui.label(
                    egui::RichText::new("CDJ-3000 × DJM-A10")
                        .size(11.0)
                        .strong()
                        .color(Color32::from_rgb(0, 229, 255)),
                );

                let range_label = format!("BPM: {}", BPM_RANGES[self.bpm_range_idx].0);
                if ui.small_button(range_label).clicked() {
                    self.bpm_range_idx = (self.bpm_range_idx + 1) % BPM_RANGES.len();
                }

                ui.separator();

                ui.label("DJ:");
                ui.add(egui::TextEdit::singleline(&mut self.dj_name).desired_width(60.0));
                ui.label("Relay:");
                ui.add(egui::TextEdit::singleline(&mut self.relay_url).desired_width(135.0));
                ui.label("Room:");
                ui.add(egui::TextEdit::singleline(&mut self.room_code).desired_width(68.0));

                if self.client.is_none() {
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new("🌐 GO LIVE")
                                    .strong()
                                    .size(10.0)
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
                        "● B2B LIVE"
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
                            resettable_slider(
                                ui,
                                &mut mixer.master_volume,
                                0.0..=1.2,
                                0.9,
                                false,
                                true,
                                Some("MASTER"),
                            );
                            ui.checkbox(&mut mixer.local_monitor, "Monitor");
                        }
                    }
                });
            });
            ui.label(
                egui::RichText::new(&self.status_msg)
                    .size(10.0)
                    .color(Color32::from_rgb(145, 160, 180)),
            );
        });

        // === CENTRAL WORKSPACE ===
        egui::CentralPanel::default().show(ctx, |ui| {
            {
                let Some(engine) = &self.engine else {
                    ui.centered_and_justified(|ui| {
                        ui.label("Audio engine tidak tersedia pada sistem ini.");
                    });
                    return;
                };

                let Ok(mut mixer_guard) = engine.state.lock() else {
                    return;
                };
                let mixer: &mut audio::MixerState = &mut mixer_guard;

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
                    || mixer.deck_a.is_scratching
                    || mixer.deck_b.is_scratching
                    || mixer.deck_a.platter_velocity.abs() > 0.01
                    || mixer.deck_b.platter_velocity.abs() > 0.01
                    || mixer.partner_peak > 0.005;

                // 1. CDJ-3000 PRO DJ LINK PHASE METER + STACKED RGB WAVEFORMS
                ui.group(|ui| {
                    render_cdj3000_link_display(ui, &mut mixer.deck_a, &mut mixer.deck_b, dt);
                });

                ui.add_space(4.0);

                // 2. EXPLICIT PIXEL-LOCKED 3-PANEL HARDWARE DECKS & MIXER
                let avail_w = ui.available_width();
                let browser_reserve = 128.0;
                let deck_area_h = (ui.available_height() - browser_reserve).max(340.0);
                let (deck_area_rect, _) =
                    ui.allocate_exact_size(Vec2::new(avail_w, deck_area_h), Sense::hover());

                let gap = 6.0;
                let mixer_w = (avail_w * 0.27).clamp(320.0, 440.0);
                let deck_w = ((avail_w - mixer_w - gap * 2.0) * 0.5).max(300.0);

                let rect_p1 = Rect::from_min_size(
                    deck_area_rect.min,
                    Vec2::new(deck_w, deck_area_h),
                );
                let rect_mix = Rect::from_min_size(
                    Pos2::new(rect_p1.right() + gap, deck_area_rect.top()),
                    Vec2::new(mixer_w, deck_area_h),
                );
                let rect_p2 = Rect::from_min_size(
                    Pos2::new(rect_mix.right() + gap, deck_area_rect.top()),
                    Vec2::new(deck_w, deck_area_h),
                );

                let bpm_a = mixer.deck_a.effective_bpm();
                let bpm_b = mixer.deck_b.effective_bpm();
                let key_pc_a = mixer
                    .deck_a
                    .track
                    .as_ref()
                    .map(|t| (t.pitch_class as i32 + mixer.deck_a.key_shift).rem_euclid(12) as u8);
                let key_pc_b = mixer
                    .deck_b
                    .track
                    .as_ref()
                    .map(|t| (t.pitch_class as i32 + mixer.deck_b.key_shift).rem_euclid(12) as u8);

                // PLAYER 1 (CDJ-3000)
                draw_hardware_box(ui, rect_p1, Color32::from_rgb(0, 140, 180));
                let inner_p1 = rect_p1.shrink(6.0);
                ui.allocate_ui_at_rect(inner_p1, |ui| {
                    ui.set_clip_rect(inner_p1);
                    let mut is_master = !mixer.master_deck_is_b;
                    let res = render_cdj3000_player(
                        ui,
                        true,
                        "PLAYER 1",
                        Color32::from_rgb(0, 212, 255),
                        &mut mixer.deck_a,
                        &mut is_master,
                        bpm_b,
                        key_pc_b,
                        &mut self.tap_times_a,
                        &mut self.del_cue_a,
                        &mut self.last_jog_angle_a,
                        dt,
                    );
                    if is_master {
                        mixer.master_deck_is_b = false;
                    }
                    if res.load_dialog {
                        load_dialog_a = true;
                    }
                    if res.changed {
                        status_dirty = true;
                    }
                });

                // DJM-A10 FLAGSHIP MIXER
                draw_hardware_box(ui, rect_mix, Color32::from_rgb(170, 130, 25));
                let inner_mix = rect_mix.shrink(6.0);
                ui.allocate_ui_at_rect(inner_mix, |ui| {
                    ui.set_clip_rect(inner_mix);
                    render_djm_a10_mixer(
                        ui,
                        mixer,
                        &self.dj_name,
                        &self.partner,
                        &mut self.chat_input,
                        &mut self.chat_log,
                        &self.client,
                        &mut self.tap_times_fx,
                        &mut status_dirty,
                    );
                });

                // PLAYER 2 (CDJ-3000)
                draw_hardware_box(ui, rect_p2, Color32::from_rgb(180, 50, 50));
                let inner_p2 = rect_p2.shrink(6.0);
                ui.allocate_ui_at_rect(inner_p2, |ui| {
                    ui.set_clip_rect(inner_p2);
                    let mut is_master = mixer.master_deck_is_b;
                    let res = render_cdj3000_player(
                        ui,
                        false,
                        "PLAYER 2",
                        Color32::from_rgb(255, 82, 82),
                        &mut mixer.deck_b,
                        &mut is_master,
                        bpm_a,
                        key_pc_a,
                        &mut self.tap_times_b,
                        &mut self.del_cue_b,
                        &mut self.last_jog_angle_b,
                        dt,
                    );
                    if is_master {
                        mixer.master_deck_is_b = true;
                    }
                    if res.load_dialog {
                        load_dialog_b = true;
                    }
                    if res.changed {
                        status_dirty = true;
                    }
                });
            }

            ui.add_space(4.0);

            // 3. BOTTOM REKORDBOX / USB COLLECTION BROWSER
            ui.group(|ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("USB / COLLECTION")
                            .strong()
                            .size(11.0)
                            .color(Color32::from_rgb(0, 212, 255)),
                    );
                    ui.separator();

                    if ui.small_button("Music").clicked() {
                        self.browser_dir = if cfg!(target_os = "android") {
                            "/storage/emulated/0/Music".to_string()
                        } else {
                            std::env::var("USERPROFILE")
                                .map(|p| format!("{p}\\Music"))
                                .or_else(|_| std::env::var("HOME").map(|p| format!("{p}/Music")))
                                .unwrap_or_else(|_| ".".to_string())
                        };
                        rescan_browser = true;
                    }
                    if ui.small_button("Downloads").clicked() {
                        self.browser_dir = if cfg!(target_os = "android") {
                            "/storage/emulated/0/Download".to_string()
                        } else {
                            std::env::var("USERPROFILE")
                                .map(|p| format!("{p}\\Downloads"))
                                .or_else(|_| std::env::var("HOME").map(|p| format!("{p}/Downloads")))
                                .unwrap_or_else(|_| ".".to_string())
                        };
                        rescan_browser = true;
                    }

                    ui.add(
                        egui::TextEdit::singleline(&mut self.browser_dir)
                            .desired_width(210.0)
                            .hint_text("Folder lagu..."),
                    );
                    if ui.small_button("SCAN").clicked() {
                        rescan_browser = true;
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.browser_search)
                                .desired_width(165.0)
                                .hint_text("🔍 Cari track..."),
                        );
                    });
                });

                ui.separator();

                let query = self.browser_search.to_lowercase();
                egui::ScrollArea::vertical()
                    .max_height(88.0)
                    .show(ui, |ui| {
                        if self.browser_files.is_empty() {
                            ui.label(
                                egui::RichText::new(
                                    "Tidak ada lagu di folder ini. Klik '📂 LOAD' pada Player 1/2 atau pilih folder lalu SCAN.",
                                )
                                .size(11.0)
                                .color(Color32::GRAY),
                            );
                        }

                        for (idx, path) in self.browser_files.iter().enumerate() {
                            let title = path
                                .file_stem()
                                .and_then(|n| n.to_str())
                                .unwrap_or("Unknown");
                            if !query.is_empty() && !title.to_lowercase().contains(&query) {
                                continue;
                            }

                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(format!("{:02}", idx + 1))
                                        .monospace()
                                        .size(10.5)
                                        .color(Color32::GRAY),
                                );
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new("LOAD 1")
                                                .size(9.5)
                                                .strong()
                                                .color(Color32::BLACK),
                                        )
                                        .fill(Color32::from_rgb(0, 212, 255)),
                                    )
                                    .clicked()
                                {
                                    load_file_to_a = Some(path.clone());
                                }
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new("LOAD 2")
                                                .size(9.5)
                                                .strong()
                                                .color(Color32::WHITE),
                                        )
                                        .fill(Color32::from_rgb(255, 82, 82)),
                                    )
                                    .clicked()
                                {
                                    load_file_to_b = Some(path.clone());
                                }
                                ui.label(
                                    egui::RichText::new(title)
                                        .size(11.5)
                                        .color(Color32::WHITE),
                                );
                            });
                        }
                    });
            });
        });

        if rescan_browser {
            self.scan_audio_directory();
        }
        if let Some(p) = load_file_to_a {
            self.load_path_to_deck(&p, true);
        }
        if let Some(p) = load_file_to_b {
            self.load_path_to_deck(&p, false);
        }
        if load_dialog_a {
            self.trigger_native_file_dialog(true);
        }
        if load_dialog_b {
            self.trigger_native_file_dialog(false);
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

#[inline]
fn rekordbox_rgb_color(band: [f32; 3]) -> Color32 {
    let l = band[0];
    let m = band[1];
    let h = band[2];
    let max_v = l.max(m).max(h).max(0.0001);
    let nl = l / max_v;
    let nm = m / max_v;
    let nh = h / max_v;

    let r = (nl * 255.0 + nm * 95.0).clamp(25.0, 255.0) as u8;
    let g = (nm * 225.0 + nh * 145.0 + nl * 45.0).clamp(30.0, 255.0) as u8;
    let b = (nh * 255.0 + nm * 60.0).clamp(35.0, 255.0) as u8;
    Color32::from_rgb(r, g, b)
}

fn render_cdj3000_link_display(
    ui: &mut egui::Ui,
    deck_a: &mut DeckState,
    deck_b: &mut DeckState,
    dt: f32,
) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("PRO DJ LINK • PHASE METER")
                .size(9.5)
                .strong()
                .color(Color32::GRAY),
        );
        draw_4beat_phase_blocks(ui, deck_a, Color32::from_rgb(0, 212, 255));
        ui.separator();
        draw_4beat_phase_blocks(ui, deck_b, Color32::from_rgb(255, 82, 82));
    });

    let total_h = 64.0;
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), total_h), Sense::click_and_drag());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 3.0, Color32::from_rgb(9, 11, 15));

    let half_h = total_h * 0.5;
    let rect_a = Rect::from_min_size(rect.min, Vec2::new(rect.width(), half_h));
    let rect_b = Rect::from_min_size(
        Pos2::new(rect.left(), rect.top() + half_h),
        Vec2::new(rect.width(), half_h),
    );

    draw_zoomed_rgb_lane(&p, rect_a, deck_a);
    draw_zoomed_rgb_lane(&p, rect_b, deck_b);

    p.line_segment(
        [
            Pos2::new(rect.left(), rect.top() + half_h),
            Pos2::new(rect.right(), rect.top() + half_h),
        ],
        Stroke::new(1.0_f32, Color32::from_rgb(45, 50, 60)),
    );

    let cx = rect.center().x;
    p.line_segment(
        [Pos2::new(cx, rect.top()), Pos2::new(cx, rect.bottom())],
        Stroke::new(2.0_f32, Color32::from_rgb(255, 45, 45)),
    );

    if resp.dragged() {
        let dx = resp.drag_delta().x;
        let vel = (-dx / (rect.width() / 8.0)) / dt;
        if let Some(pos) = resp.interact_pointer_pos() {
            if pos.y < rect.top() + half_h {
                deck_a.jog_touch_zone = JogTouchZone::TopPlatter;
                deck_a.is_scratching = true;
                deck_a.scratch_velocity = vel.clamp(-6.0, 6.0);
            } else {
                deck_b.jog_touch_zone = JogTouchZone::TopPlatter;
                deck_b.is_scratching = true;
                deck_b.scratch_velocity = vel.clamp(-6.0, 6.0);
            }
        }
    } else if resp.drag_stopped() {
        if deck_a.is_scratching {
            deck_a.jog_touch_zone = JogTouchZone::None;
            deck_a.is_scratching = false;
            deck_a.scratch_velocity = 0.0;
            if deck_a.slip_mode {
                deck_a.position = deck_a.slip_position;
            }
        }
        if deck_b.is_scratching {
            deck_b.jog_touch_zone = JogTouchZone::None;
            deck_b.is_scratching = false;
            deck_b.scratch_velocity = 0.0;
            if deck_b.slip_mode {
                deck_b.position = deck_b.slip_position;
            }
        }
    }
}

fn draw_4beat_phase_blocks(ui: &mut egui::Ui, deck: &DeckState, accent: Color32) {
    let active_beat = if let Some(track) = &deck.track {
        let bpm = deck.manual_bpm.max(40.0) as f64;
        let beat_sec = 60.0 / bpm;
        let cur_sec = deck.position / track.sample_rate as f64;
        let off_sec = deck.beat_offset_samples / track.sample_rate as f64;
        let beat_idx = ((cur_sec - off_sec) / beat_sec).floor() as i64;
        Some(beat_idx.rem_euclid(4) as usize)
    } else {
        None
    };

    for b in 0..4 {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(22.0, 9.0), Sense::hover());
        let is_on = active_beat == Some(b);
        let fill = if is_on {
            if b == 0 {
                Color32::from_rgb(255, 65, 65)
            } else {
                accent
            }
        } else {
            Color32::from_rgb(28, 32, 40)
        };
        ui.painter().rect_filled(rect, 2.0, fill);
    }
}

fn draw_zoomed_rgb_lane(p: &egui::Painter, rect: Rect, deck: &DeckState) {
    let Some(track) = &deck.track else {
        return;
    };
    if track.fine_rgb.is_empty() {
        return;
    }

    let window_secs = 8.0_f64;
    let pts_per_sec = 200.0_f64;
    let current_sec = deck.position / track.sample_rate as f64;
    let start_sec = current_sec - window_secs * 0.5;
    let total_bins = (window_secs * pts_per_sec) as usize;
    let bar_w = rect.width() / total_bins as f32;
    let mid_y = rect.center().y;

    for i in 0..total_bins {
        let t = start_sec + (i as f64 / pts_per_sec);
        if t < 0.0 {
            continue;
        }
        let bin_idx = (t * pts_per_sec) as usize;
        if bin_idx >= track.fine_rgb.len() {
            break;
        }
        let band = track.fine_rgb[bin_idx];
        let peak = band[0].max(band[1]).max(band[2]);
        let h = (peak * rect.height() * 0.45).max(1.0);
        let x = rect.left() + i as f32 * bar_w;
        p.line_segment(
            [Pos2::new(x, mid_y - h), Pos2::new(x, mid_y + h)],
            Stroke::new(bar_w.max(1.0), rekordbox_rgb_color(band)),
        );
    }

    if deck.slip_mode && (deck.is_scratching || deck.loop_active) {
        let slip_sec = deck.slip_position / track.sample_rate as f64;
        let ratio = ((slip_sec - start_sec) / window_secs) as f32;
        if (0.0..=1.0).contains(&ratio) {
            let sx = rect.left() + ratio * rect.width();
            p.line_segment(
                [Pos2::new(sx, rect.top()), Pos2::new(sx, rect.bottom())],
                Stroke::new(1.5, Color32::from_rgb(255, 215, 0)),
            );
        }
    }

    let bpm = deck.manual_bpm.max(40.0) as f64;
    let beat_sec = 60.0 / bpm;
    let offset_sec = deck.beat_offset_samples / track.sample_rate as f64;
    let first_b = ((start_sec - offset_sec) / beat_sec).floor() as i64;
    let last_b = ((start_sec + window_secs - offset_sec) / beat_sec).ceil() as i64;

    for b in first_b..=last_b {
        let bt = offset_sec + b as f64 * beat_sec;
        if bt < 0.0 {
            continue;
        }
        let ratio = ((bt - start_sec) / window_secs) as f32;
        if (0.0..=1.0).contains(&ratio) {
            let bx = rect.left() + ratio * rect.width();
            let is_downbeat = b.rem_euclid(4) == 0;
            let col = if is_downbeat {
                Color32::from_rgb(255, 75, 75)
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 115)
            };
            p.line_segment(
                [Pos2::new(bx, rect.top()), Pos2::new(bx, rect.bottom())],
                Stroke::new(if is_downbeat { 1.6_f32 } else { 1.0_f32 }, col),
            );
        }
    }
}

struct DeckActionResult {
    load_dialog: bool,
    changed: bool,
}

#[allow(clippy::too_many_arguments)]
fn render_cdj3000_player(
    ui: &mut egui::Ui,
    is_left_deck: bool,
    player_label: &str,
    accent: Color32,
    deck: &mut DeckState,
    is_master_deck: &mut bool,
    other_deck_bpm: f32,
    other_deck_key_pc: Option<u8>,
    tap_times: &mut Vec<Instant>,
    del_cue_mode: &mut bool,
    last_jog_angle: &mut Option<f32>,
    dt: f32,
) -> DeckActionResult {
    let mut res = DeckActionResult {
        load_dialog: false,
        changed: false,
    };

    ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);

    // === ROW 1: PLAYER BADGE + TRACK TITLE + MASTER + LOAD ===
    ui.horizontal(|ui| {
        ui.add(
            egui::Button::new(
                egui::RichText::new(player_label)
                    .strong()
                    .size(10.5)
                    .color(Color32::BLACK),
            )
            .fill(accent),
        );

        let mst_btn = egui::Button::new(
            egui::RichText::new("MASTER")
                .strong()
                .size(9.0)
                .color(if *is_master_deck {
                    Color32::BLACK
                } else {
                    Color32::GRAY
                }),
        )
        .fill(if *is_master_deck {
            Color32::from_rgb(255, 145, 0)
        } else {
            Color32::from_rgb(28, 32, 40)
        });
        if ui.add(mst_btn).clicked() {
            *is_master_deck = true;
        }

        if ui.small_button("📂 LOAD").clicked() {
            res.load_dialog = true;
        }

        let title = deck
            .track
            .as_ref()
            .map(|t| t.title.as_str())
            .unwrap_or("NO USB / DISC");
        ui.add(
            egui::Label::new(
                egui::RichText::new(title)
                    .strong()
                    .size(11.0)
                    .color(Color32::WHITE),
            )
            .truncate(),
        );
    });

    // === ROW 2: TIME + KEY + KEY SYNC + Q / SLIP / MT / SYNC ===
    let (progress, elapsed_sec, rem_sec, eff_bpm) = if let Some(track) = &deck.track {
        let total_samples = track.samples.len().max(1) as f64;
        let prog = (deck.position / total_samples).clamp(0.0, 1.0) as f32;
        let elapsed = deck.position / track.sample_rate as f64;
        let total = total_samples / track.sample_rate as f64;
        (
            prog,
            elapsed,
            (total - elapsed).max(0.0),
            deck.effective_bpm(),
        )
    } else {
        (0.0, 0.0, 0.0, 0.0)
    };

    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format!(
                "-{:02}:{:02}|{:02}:{:02}",
                (rem_sec as u64) / 60,
                (rem_sec as u64) % 60,
                (elapsed_sec as u64) / 60,
                (elapsed_sec as u64) % 60,
            ))
            .monospace()
            .size(10.0)
            .color(Color32::LIGHT_GRAY),
        );

        ui.label(
            egui::RichText::new(format!("KEY:{}", deck.displayed_key()))
                .monospace()
                .strong()
                .size(10.0)
                .color(Color32::from_rgb(0, 230, 118)),
        );
        if ui.small_button("-").clicked() && deck.track.is_some() {
            deck.key_shift = (deck.key_shift - 1).max(-6);
        }
        if ui.small_button("+").clicked() && deck.track.is_some() {
            deck.key_shift = (deck.key_shift + 1).min(6);
        }
        if ui.small_button("KSYNC").clicked() {
            if let (Some(t), Some(other_pc)) = (&deck.track, other_deck_key_pc) {
                let mut diff = (other_pc as i32 - t.pitch_class as i32).rem_euclid(12);
                if diff > 6 {
                    diff -= 12;
                }
                deck.key_shift = diff;
            }
        }

        // Quantize (Q)
        let q_btn = egui::Button::new(
            egui::RichText::new("Q")
                .strong()
                .size(9.5)
                .color(if deck.quantize {
                    Color32::BLACK
                } else {
                    Color32::GRAY
                }),
        )
        .fill(if deck.quantize {
            Color32::from_rgb(255, 65, 65)
        } else {
            Color32::from_rgb(28, 32, 40)
        });
        if ui.add(q_btn).clicked() {
            deck.quantize = !deck.quantize;
        }

        // SLIP
        let slip_btn = egui::Button::new(
            egui::RichText::new("SLIP")
                .strong()
                .size(9.5)
                .color(if deck.slip_mode {
                    Color32::BLACK
                } else {
                    Color32::GRAY
                }),
        )
        .fill(if deck.slip_mode {
            Color32::from_rgb(255, 193, 7)
        } else {
            Color32::from_rgb(28, 32, 40)
        });
        if ui.add(slip_btn).clicked() {
            deck.slip_mode = !deck.slip_mode;
            deck.slip_position = deck.position;
        }

        // MASTER TEMPO (MT)
        let mt_btn = egui::Button::new(
            egui::RichText::new("MT")
                .strong()
                .size(9.5)
                .color(if deck.master_tempo {
                    Color32::BLACK
                } else {
                    Color32::GRAY
                }),
        )
        .fill(if deck.master_tempo {
            Color32::from_rgb(255, 82, 82)
        } else {
            Color32::from_rgb(28, 32, 40)
        });
        if ui.add(mt_btn).clicked() {
            deck.master_tempo = !deck.master_tempo;
        }

        // BEAT SYNC
        if ui
            .add(
                egui::Button::new(
                    egui::RichText::new("SYNC")
                        .strong()
                        .size(9.5)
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

    // === ROW 3: NEEDLE SEARCH / TOUCH PREVIEW RGB WAVEFORM ===
    let (wf_rect, wf_resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::click_and_drag());
    let painter = ui.painter_at(wf_rect);
    painter.rect_filled(wf_rect, 3.0, Color32::from_rgb(10, 12, 16));

    if let Some(track) = &deck.track {
        let total_len = track.samples.len().max(1) as f64;
        let bands = &track.waveform_rgb;
        if !bands.is_empty() {
            let bar_w = wf_rect.width() / bands.len() as f32;
            let mid_y = wf_rect.center().y;
            for (i, &band) in bands.iter().enumerate() {
                let peak = band[0].max(band[1]).max(band[2]);
                let h = (peak * wf_rect.height() * 0.45).max(1.2);
                let x = wf_rect.left() + i as f32 * bar_w;
                painter.line_segment(
                    [Pos2::new(x, mid_y - h), Pos2::new(x, mid_y + h)],
                    Stroke::new((bar_w * 0.85).max(1.0), rekordbox_rgb_color(band)),
                );
            }
        }

        if deck.loop_active && deck.loop_end > deck.loop_start {
            let lx0 = wf_rect.left() + (deck.loop_start / total_len) as f32 * wf_rect.width();
            let lx1 = wf_rect.left() + (deck.loop_end / total_len) as f32 * wf_rect.width();
            painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(lx0, wf_rect.top()),
                    Pos2::new(lx1.max(lx0 + 2.0), wf_rect.bottom()),
                ),
                0.0,
                Color32::from_rgba_unmultiplied(255, 193, 7, 80),
            );
        }

        for &mc in &deck.memory_cues {
            let mx = wf_rect.left() + (mc / total_len) as f32 * wf_rect.width();
            painter.line_segment(
                [Pos2::new(mx, wf_rect.top()), Pos2::new(mx, wf_rect.top() + 6.0)],
                Stroke::new(2.0, Color32::from_rgb(255, 60, 60)),
            );
        }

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
                deck.slip_position = deck.position;
            }
        }
    }

    // === ROW 4: 8 HORIZONTAL HOT CUE PADS (A-H) + DEL + MEMORY CUE ===
    ui.horizontal(|ui| {
        let pad_labels = ["A", "B", "C", "D", "E", "F", "G", "H"];
        let pad_w = ((ui.available_width() - 125.0) / 8.0).clamp(22.0, 44.0);
        for idx in 0..8 {
            let is_set = deck.hot_cues[idx].is_some();
            let fill = if is_set {
                HOT_CUE_COLORS[idx]
            } else {
                Color32::from_rgb(26, 30, 38)
            };
            let fg = if is_set {
                Color32::BLACK
            } else {
                HOT_CUE_COLORS[idx]
            };
            let btn = egui::Button::new(
                egui::RichText::new(pad_labels[idx])
                    .strong()
                    .size(9.5)
                    .color(fg),
            )
            .fill(fill)
            .min_size(Vec2::new(pad_w, 19.0));
            if ui.add(btn).clicked() {
                deck.trigger_hot_cue(idx, *del_cue_mode);
                if *del_cue_mode {
                    *del_cue_mode = false;
                }
            }
        }
        let del_btn = egui::Button::new(
            egui::RichText::new("DEL")
                .size(8.5)
                .color(if *del_cue_mode {
                    Color32::WHITE
                } else {
                    Color32::GRAY
                }),
        )
        .fill(if *del_cue_mode {
            Color32::from_rgb(220, 38, 38)
        } else {
            Color32::from_rgb(30, 34, 42)
        });
        if ui.add(del_btn).clicked() {
            *del_cue_mode = !*del_cue_mode;
        }
        if ui.small_button("MEM").clicked() {
            deck.store_memory_cue();
        }
        if ui.small_button("<M").clicked() {
            deck.jump_memory_cue(false);
        }
        if ui.small_button("M>").clicked() {
            deck.jump_memory_cue(true);
        }
    });

    // === ROW 5: AUTO LOOP + BEAT JUMP + BEATGRID ===
    ui.horizontal(|ui| {
        for &(lbl, beats) in &[
            ("1/2", 0.5_f32),
            ("1", 1.0),
            ("2", 2.0),
            ("4", 4.0),
            ("8", 8.0),
            ("16", 16.0),
        ] {
            let active = deck.loop_active && (deck.loop_beats - beats).abs() < 0.01;
            let btn = egui::Button::new(
                egui::RichText::new(lbl)
                    .size(9.0)
                    .color(if active { Color32::BLACK } else { Color32::WHITE }),
            )
            .fill(if active {
                Color32::from_rgb(255, 160, 0)
            } else {
                Color32::from_rgb(30, 34, 42)
            });
            if ui.add(btn).clicked() {
                if active {
                    deck.exit_loop();
                } else {
                    deck.set_auto_loop(beats);
                }
            }
        }
        if ui.small_button("IN").clicked() {
            deck.loop_start = deck.snap_to_grid(deck.position);
        }
        if ui.small_button("OUT").clicked() && deck.position > deck.loop_start + 100.0 {
            deck.loop_end = deck.snap_to_grid(deck.position);
            deck.loop_active = true;
        }
        if ui.small_button("EXIT").clicked() && deck.loop_active {
            deck.exit_loop();
        }
        if ui.small_button("1/2X").clicked() {
            deck.halve_loop();
        }
        if ui.small_button("2X").clicked() {
            deck.double_loop();
        }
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
    });

    // === ROW 6: REALISTIC DUAL-ZONE JOG WHEEL + JOG FEEL / BRAKE + PITCH FADER ===
    let jog_area_h = (ui.available_height() - 36.0).clamp(145.0, 225.0);
    let (jog_row_rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), jog_area_h), Sense::hover());

    let pitch_w = 52.0;
    let side_ctrl_w = 82.0;
    let jog_size = (jog_row_rect.height() - 4.0)
        .min(jog_row_rect.width() - pitch_w - side_ctrl_w - 16.0)
        .clamp(135.0, 220.0);

    let (pitch_rect, side_rect, wheel_rect) = if is_left_deck {
        let side = Rect::from_min_size(
            jog_row_rect.min,
            Vec2::new(side_ctrl_w, jog_row_rect.height()),
        );
        let pitch = Rect::from_min_size(
            Pos2::new(jog_row_rect.right() - pitch_w, jog_row_rect.top()),
            Vec2::new(pitch_w, jog_row_rect.height()),
        );
        let mid_cx = (side.right() + pitch.left()) * 0.5;
        let wheel = Rect::from_center_size(
            Pos2::new(mid_cx, jog_row_rect.center().y),
            Vec2::splat(jog_size),
        );
        (pitch, side, wheel)
    } else {
        let pitch = Rect::from_min_size(
            jog_row_rect.min,
            Vec2::new(pitch_w, jog_row_rect.height()),
        );
        let side = Rect::from_min_size(
            Pos2::new(jog_row_rect.right() - side_ctrl_w, jog_row_rect.top()),
            Vec2::new(side_ctrl_w, jog_row_rect.height()),
        );
        let mid_cx = (pitch.right() + side.left()) * 0.5;
        let wheel = Rect::from_center_size(
            Pos2::new(mid_cx, jog_row_rect.center().y),
            Vec2::splat(jog_size),
        );
        (pitch, side, wheel)
    };

    // Side Controls (VINYL/CDJ, JOG FEEL, BRAKE/REL, BPM ÷2 / ×2 / TAP)
    ui.allocate_ui_at_rect(side_rect, |ui| {
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let v_btn = egui::Button::new(
                egui::RichText::new(if deck.vinyl_mode { "VINYL" } else { "CDJ" })
                    .size(9.5)
                    .strong()
                    .color(if deck.vinyl_mode {
                        Color32::from_rgb(0, 229, 255)
                    } else {
                        Color32::LIGHT_GRAY
                    }),
            )
            .fill(Color32::from_rgb(28, 32, 40));
            if ui.add(v_btn).clicked() {
                deck.vinyl_mode = !deck.vinyl_mode;
            }

            ui.horizontal(|ui| {
                render_rotary_knob(
                    ui,
                    "FEEL",
                    &mut deck.jog_feel,
                    0.0..=1.0,
                    0.25,
                    accent,
                    24.0,
                );
                render_rotary_knob(
                    ui,
                    "BRAKE",
                    &mut deck.vinyl_release_sec,
                    0.01..=1.4,
                    0.25,
                    Color32::from_rgb(255, 193, 7),
                    24.0,
                );
            });

            ui.horizontal(|ui| {
                if ui.small_button("÷2").clicked() && deck.track.is_some() {
                    deck.manual_bpm = (deck.manual_bpm * 0.5).max(65.0);
                    res.changed = true;
                }
                if ui.small_button("×2").clicked() && deck.track.is_some() {
                    deck.manual_bpm = (deck.manual_bpm * 2.0).min(240.0);
                    res.changed = true;
                }
            });
            if ui.small_button("TAP BPM").clicked() && deck.track.is_some() {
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
                        let tapped = (60.0 / avg_interval).clamp(60.0, 230.0);
                        deck.manual_bpm = (tapped * 10.0).round() / 10.0;
                        res.changed = true;
                    }
                }
            }
        });
    });

    // Pitch Fader Column
    ui.allocate_ui_at_rect(pitch_rect, |ui| {
        render_pitch_fader(ui, deck, &mut res.changed);
    });

    // === REALISTIC DUAL-ZONE CDJ-3000 JOG WHEEL ===
    let jog_resp = ui.interact(
        wheel_rect,
        ui.id().with(player_label).with("jog_wheel"),
        Sense::click_and_drag(),
    );
    let center = wheel_rect.center();
    let outer_r = jog_size * 0.49;
    let top_platter_r = outer_r * 0.74;
    let lcd_r = outer_r * 0.45;

    if jog_resp.is_pointer_button_down_on() && deck.track.is_some() {
        if let Some(pos) = jog_resp.interact_pointer_pos() {
            let v = pos - center;
            let dist = v.length();
            let cur_angle = v.y.atan2(v.x);

            // Kunci zona sentuh saat awal menyentuh jog wheel
            if deck.jog_touch_zone == JogTouchZone::None {
                deck.jog_touch_zone = if dist <= top_platter_r {
                    JogTouchZone::TopPlatter
                } else {
                    JogTouchZone::OuterRing
                };
            }

            if let Some(prev_angle) = *last_jog_angle {
                let mut d_angle = cur_angle - prev_angle;
                while d_angle > PI {
                    d_angle -= TAU;
                }
                while d_angle < -PI {
                    d_angle += TAU;
                }

                match deck.jog_touch_zone {
                    JogTouchZone::TopPlatter if deck.vinyl_mode => {
                        // Top Platter Capacitive Vinyl Scratch (1 putaran = 1.8 detik audio)
                        deck.is_scratching = true;
                        deck.pitch_bend = 0.0;
                        let angular_vel = (d_angle / TAU) * 1.8 / dt;
                        let drag_x_vel = (jog_resp.drag_delta().x / (outer_r * 1.4)) / dt;
                        let combined = if d_angle.abs() > 0.0005 {
                            angular_vel
                        } else {
                            drag_x_vel
                        };
                        deck.scratch_velocity = combined.clamp(-10.0, 10.0);
                    }
                    _ => {
                        // Outer Pitch-Bend Ring atau CDJ Mode
                        deck.is_scratching = false;
                        let bend_input = (d_angle / dt) * 0.035 + jog_resp.drag_delta().x * 0.004;
                        deck.pitch_bend = bend_input.clamp(-0.14, 0.14);
                    }
                }
            } else {
                // Baru disentuh: jika TopPlatter & VINYL mode, tangan langsung menahan piringan (0.0)
                if deck.jog_touch_zone == JogTouchZone::TopPlatter && deck.vinyl_mode {
                    deck.is_scratching = true;
                    deck.scratch_velocity = 0.0;
                }
            }
            *last_jog_angle = Some(cur_angle);
        }
    } else {
        if deck.jog_touch_zone != JogTouchZone::None {
            if deck.is_scratching && deck.slip_mode {
                deck.position = deck.slip_position;
            }
            deck.jog_touch_zone = JogTouchZone::None;
            deck.is_scratching = false;
            deck.scratch_velocity = 0.0;
            deck.pitch_bend = 0.0;
        }
        *last_jog_angle = None;
    }

    // Gambar Fisik Jog Wheel CDJ-3000
    let p = ui.painter();
    let angle = deck.platter_visual_angle;

    // 1. Outer Pitch-Bend Ring + 24 Physical Grip Notches
    p.circle_filled(center, outer_r, Color32::from_rgb(14, 16, 21));
    let outer_ring_col = if deck.jog_touch_zone == JogTouchZone::OuterRing {
        Color32::from_rgb(255, 193, 7)
    } else {
        Color32::from_rgb(58, 65, 78)
    };
    p.circle_stroke(center, outer_r, Stroke::new(2.5, outer_ring_col));

    for i in 0..24 {
        let a = angle + (i as f32 / 24.0) * TAU;
        let p0 = Pos2::new(
            center.x + a.cos() * (outer_r * 0.78),
            center.y + a.sin() * (outer_r * 0.78),
        );
        let p1 = Pos2::new(
            center.x + a.cos() * (outer_r * 0.96),
            center.y + a.sin() * (outer_r * 0.96),
        );
        p.line_segment([p0, p1], Stroke::new(2.0, Color32::from_rgb(38, 43, 52)));
    }

    // 2. Capacitive Top Platter + Strobe Dots
    p.circle_filled(center, top_platter_r, Color32::from_rgb(22, 25, 32));
    let platter_ring_col = if deck.jog_touch_zone == JogTouchZone::TopPlatter {
        Color32::WHITE
    } else {
        accent
    };
    p.circle_stroke(center, top_platter_r, Stroke::new(2.4, platter_ring_col));

    // 36 Strobe Dots berputar di pinggir Top Platter
    for i in 0..36 {
        let a = angle * 1.5 + (i as f32 / 36.0) * TAU;
        let dot_pos = Pos2::new(
            center.x + a.cos() * (top_platter_r * 0.91),
            center.y + a.sin() * (top_platter_r * 0.91),
        );
        p.circle_filled(dot_pos, 1.3, Color32::from_rgb(130, 145, 165));
    }

    // Penanda Rotasi Putih & Penanda Posisi Cue Oranye
    let marker_start = Pos2::new(
        center.x + angle.cos() * (lcd_r + 2.0),
        center.y + angle.sin() * (lcd_r + 2.0),
    );
    let marker_end = Pos2::new(
        center.x + angle.cos() * (top_platter_r * 0.86),
        center.y + angle.sin() * (top_platter_r * 0.86),
    );
    p.line_segment([marker_start, marker_end], Stroke::new(3.0, Color32::WHITE));

    if let Some(track) = &deck.track {
        let cue_secs = deck.cue_position / track.sample_rate as f64;
        let cue_ang = (cue_secs as f32 * 0.5555 * TAU).rem_euclid(TAU);
        let c0 = Pos2::new(
            center.x + cue_ang.cos() * (lcd_r + 2.0),
            center.y + cue_ang.sin() * (lcd_r + 2.0),
        );
        let c1 = Pos2::new(
            center.x + cue_ang.cos() * (top_platter_r * 0.72),
            center.y + cue_ang.sin() * (top_platter_r * 0.72),
        );
        p.line_segment(
            [c0, c1],
            Stroke::new(2.2, Color32::from_rgb(255, 167, 38)),
        );
    }

    // 3. On-Jog HD LCD Center Screen
    p.circle_filled(center, lcd_r, Color32::from_rgb(8, 10, 14));
    p.circle_stroke(center, lcd_r, Stroke::new(1.5, Color32::from_rgb(55, 62, 76)));

    p.text(
        Pos2::new(center.x, center.y - 12.0),
        egui::Align2::CENTER_CENTER,
        format!("{:.2}", eff_bpm),
        egui::FontId::monospace(14.0),
        Color32::WHITE,
    );
    p.text(
        Pos2::new(center.x, center.y + 3.0),
        egui::Align2::CENTER_CENTER,
        format!("{:+.2}%", (deck.speed + deck.pitch_bend - 1.0) * 100.0),
        egui::FontId::monospace(10.0),
        accent,
    );
    p.text(
        Pos2::new(center.x, center.y + 16.0),
        egui::Align2::CENTER_CENTER,
        format!(
            "±{} {}",
            (deck.tempo_range * 100.0).round() as u32,
            if deck.master_tempo { "MT" } else { "" }
        ),
        egui::FontId::monospace(8.5),
        Color32::from_rgb(255, 105, 105),
    );

    // === ROW 7: TRANSPORT (CUE, PLAY/PAUSE, TRACK & SEARCH, BEATGRID) ===
    ui.horizontal(|ui| {
        let cue_btn = egui::Button::new(
            egui::RichText::new("CUE")
                .strong()
                .size(12.5)
                .color(Color32::BLACK),
        )
        .fill(Color32::from_rgb(255, 167, 38))
        .min_size(Vec2::new(66.0, 26.0));

        if ui.add(cue_btn).clicked() {
            deck.trigger_cue();
            res.changed = true;
        }

        let (play_text, play_bg) = if deck.is_playing {
            ("PAUSE", Color32::from_rgb(244, 67, 54))
        } else {
            ("PLAY", Color32::from_rgb(0, 230, 118))
        };

        let play_btn = egui::Button::new(
            egui::RichText::new(play_text)
                .strong()
                .size(12.5)
                .color(Color32::BLACK),
        )
        .fill(play_bg)
        .min_size(Vec2::new(82.0, 26.0));

        if ui.add(play_btn).clicked() && deck.track.is_some() {
            deck.is_playing = !deck.is_playing;
            res.changed = true;
        }

        if ui.button("⏮").clicked() {
            deck.position = 0.0;
            deck.slip_position = 0.0;
        }
        if ui.button("⏪").clicked() {
            deck.beat_jump(-8.0);
        }
        if ui.button("⏩").clicked() {
            deck.beat_jump(8.0);
        }
        if ui.small_button("<G").clicked() {
            deck.beat_offset_samples -= 400.0;
        }
        if ui.small_button("G>").clicked() {
            deck.beat_offset_samples += 400.0;
        }
    });

    res
}

fn render_pitch_fader(ui: &mut egui::Ui, deck: &mut DeckState, changed: &mut bool) {
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        let range_label = format!("±{}", (deck.tempo_range * 100.0).round() as u32);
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
            *changed = true;
        }
        let min_s = 1.0 - deck.tempo_range;
        let max_s = 1.0 + deck.tempo_range;
        let slider_h = (ui.available_height() - 24.0).max(65.0);
        ui.spacing_mut().slider_width = slider_h;
        let (_, ch) = resettable_slider(ui, &mut deck.speed, min_s..=max_s, 1.0, true, false, None);
        if ch {
            *changed = true;
        }
        if ui.small_button("0%").clicked() {
            deck.speed = 1.0;
            *changed = true;
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn render_djm_a10_mixer(
    ui: &mut egui::Ui,
    mixer: &mut audio::MixerState,
    dj_name: &str,
    partner: &PartnerInfo,
    chat_input: &mut String,
    chat_log: &mut Vec<String>,
    client: &Option<OnlineB2bClient>,
    tap_times_fx: &mut Vec<Instant>,
    status_dirty: &mut bool,
) {
    ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);

    // Mixer Top Bar
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("DJM-A10")
                .strong()
                .size(11.0)
                .color(Color32::from_rgb(255, 193, 7)),
        );
        if ui
            .small_button(if mixer.four_band_mode { "4-BAND" } else { "3-BAND" })
            .clicked()
        {
            mixer.four_band_mode = !mixer.four_band_mode;
        }
        if ui
            .small_button(if mixer.isolator_mode { "ISO" } else { "EQ" })
            .clicked()
        {
            mixer.isolator_mode = !mixer.isolator_mode;
        }
        if ui
            .small_button(format!("XF:{}", mixer.xf_curve.label()))
            .clicked()
        {
            mixer.xf_curve = match mixer.xf_curve {
                CrossfaderCurve::Thru => CrossfaderCurve::Smooth,
                CrossfaderCurve::Smooth => CrossfaderCurve::Cut,
                CrossfaderCurve::Cut => CrossfaderCurve::Thru,
            };
        }
    });

    // Explicit 3-Column Strip Rects inside Mixer: [CH 1] | [FX & MST ISO] | [CH 2]
    let strips_h = (ui.available_height() - 122.0).max(230.0);
    let (strips_rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), strips_h), Sense::hover());

    let col_gap = 3.0;
    let ch_w = ((strips_rect.width() - col_gap * 2.0) * 0.33).max(88.0);
    let mid_w = (strips_rect.width() - ch_w * 2.0 - col_gap * 2.0).max(94.0);

    let r_ch1 = Rect::from_min_size(strips_rect.min, Vec2::new(ch_w, strips_h));
    let r_mid = Rect::from_min_size(
        Pos2::new(r_ch1.right() + col_gap, strips_rect.top()),
        Vec2::new(mid_w, strips_h),
    );
    let r_ch2 = Rect::from_min_size(
        Pos2::new(r_mid.right() + col_gap, strips_rect.top()),
        Vec2::new(ch_w, strips_h),
    );

    let p = ui.painter();
    p.rect_filled(r_ch1, 3.0, Color32::from_rgb(22, 26, 33));
    p.rect_filled(r_mid, 3.0, Color32::from_rgb(20, 23, 30));
    p.rect_filled(r_ch2, 3.0, Color32::from_rgb(22, 26, 33));

    ui.allocate_ui_at_rect(r_ch1.shrink(3.0), |ui| {
        ui.set_clip_rect(r_ch1);
        render_djm_a10_channel(
            ui,
            "CH 1",
            Color32::from_rgb(0, 212, 255),
            &mut mixer.deck_a,
            &mut mixer.cue_a,
            mixer.four_band_mode,
        );
    });

    ui.allocate_ui_at_rect(r_mid.shrink(3.0), |ui| {
        ui.set_clip_rect(r_mid);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(
                egui::RichText::new("COLOR FX")
                    .size(8.5)
                    .strong()
                    .color(Color32::from_rgb(0, 229, 255)),
            );
            for fx in ColorFxType::ALL {
                let active = mixer.color_fx_type == fx;
                let btn = egui::Button::new(
                    egui::RichText::new(fx.label())
                        .size(8.0)
                        .strong()
                        .color(if active { Color32::BLACK } else { Color32::LIGHT_GRAY }),
                )
                .fill(if active {
                    Color32::from_rgb(0, 229, 255)
                } else {
                    Color32::from_rgb(28, 32, 40)
                })
                .min_size(Vec2::new(mid_w - 10.0, 14.0));
                if ui.add(btn).clicked() {
                    mixer.color_fx_type = fx;
                }
            }

            render_rotary_knob(
                ui,
                "PARAM",
                &mut mixer.color_fx_param,
                0.0..=1.0,
                0.5,
                Color32::from_rgb(0, 229, 255),
                20.0,
            );

            ui.horizontal(|ui| {
                let iso_btn = egui::Button::new(
                    egui::RichText::new("MST ISO")
                        .size(8.0)
                        .strong()
                        .color(if mixer.master_iso_on {
                            Color32::BLACK
                        } else {
                            Color32::GRAY
                        }),
                )
                .fill(if mixer.master_iso_on {
                    Color32::from_rgb(255, 193, 7)
                } else {
                    Color32::from_rgb(28, 32, 40)
                });
                if ui.add(iso_btn).clicked() {
                    mixer.master_iso_on = !mixer.master_iso_on;
                }
            });

            ui.horizontal(|ui| {
                render_rotary_knob(
                    ui,
                    "L",
                    &mut mixer.master_iso_low,
                    0.0..=1.6,
                    1.0,
                    Color32::from_rgb(255, 193, 7),
                    19.0,
                );
                render_rotary_knob(
                    ui,
                    "M",
                    &mut mixer.master_iso_mid,
                    0.0..=1.6,
                    1.0,
                    Color32::from_rgb(255, 193, 7),
                    19.0,
                );
                render_rotary_knob(
                    ui,
                    "H",
                    &mut mixer.master_iso_hi,
                    0.0..=1.6,
                    1.0,
                    Color32::from_rgb(255, 193, 7),
                    19.0,
                );
            });

            // Stereo Master LED Level Meter (L / R)
            let meter_h = (ui.available_height() - 4.0).clamp(24.0, 62.0);
            ui.horizontal(|ui| {
                draw_led_meter(ui, mixer.master_peak_l, 7.0, meter_h);
                draw_led_meter(ui, mixer.master_peak_r, 7.0, meter_h);
            });
        });
    });

    ui.allocate_ui_at_rect(r_ch2.shrink(3.0), |ui| {
        ui.set_clip_rect(r_ch2);
        render_djm_a10_channel(
            ui,
            "CH 2",
            Color32::from_rgb(255, 82, 82),
            &mut mixer.deck_b,
            &mut mixer.cue_b,
            mixer.four_band_mode,
        );
    });

    // Crossfader
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("1")
                .color(Color32::from_rgb(0, 212, 255))
                .strong()
                .size(10.0),
        );
        ui.spacing_mut().slider_width = (ui.available_width() - 56.0).max(80.0);
        resettable_slider(ui, &mut mixer.crossfader, -1.0..=1.0, 0.0, false, false, None);
        ui.label(
            egui::RichText::new("2")
                .color(Color32::from_rgb(255, 82, 82))
                .strong()
                .size(10.0),
        );
        if ui.small_button("CTR").clicked() {
            mixer.crossfader = 0.0;
        }
    });

    // DJM-A10 Beat FX + Frequency Isolator (LOW/MID/HI) + X-PAD
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("BEAT FX")
                .strong()
                .size(9.5)
                .color(Color32::from_rgb(255, 193, 7)),
        );
        if ui
            .add(
                egui::Button::new(
                    egui::RichText::new(mixer.beat_fx.fx_type.label())
                        .strong()
                        .size(9.0)
                        .color(Color32::WHITE),
                )
                .fill(Color32::from_rgb(34, 38, 48)),
            )
            .clicked()
        {
            let idx = BeatFxType::ALL
                .iter()
                .position(|&t| t == mixer.beat_fx.fx_type)
                .unwrap_or(0);
            mixer.beat_fx.fx_type = BeatFxType::ALL[(idx + 1) % BeatFxType::ALL.len()];
        }

        for target in [FxTarget::Ch1, FxTarget::Ch2, FxTarget::Ch12, FxTarget::Master] {
            let active = mixer.beat_fx.target == target;
            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new(target.label())
                            .size(8.5)
                            .color(if active { Color32::BLACK } else { Color32::GRAY }),
                    )
                    .fill(if active {
                        Color32::from_rgb(255, 167, 38)
                    } else {
                        Color32::from_rgb(28, 32, 40)
                    }),
                )
                .clicked()
            {
                mixer.beat_fx.target = target;
            }
        }

        for (lbl, flag) in [
            ("L", &mut mixer.beat_fx.freq_low),
            ("M", &mut mixer.beat_fx.freq_mid),
            ("H", &mut mixer.beat_fx.freq_hi),
        ] {
            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new(lbl)
                            .size(8.5)
                            .strong()
                            .color(if *flag { Color32::BLACK } else { Color32::GRAY }),
                    )
                    .fill(if *flag {
                        Color32::from_rgb(0, 229, 255)
                    } else {
                        Color32::from_rgb(26, 30, 38)
                    }),
                )
                .clicked()
            {
                *flag = !*flag;
            }
        }
    });

    // Interactive X-PAD Touch Strip + Depth + ON/OFF
    ui.horizontal(|ui| {
        for &(label, div) in &[
            ("1/8", 0.125),
            ("1/4", 0.25),
            ("1/2", 0.5),
            ("1", 1.0),
            ("2", 2.0),
            ("4", 4.0),
        ] {
            let active = (mixer.beat_fx.beat_div - div).abs() < 0.01;
            let btn = egui::Button::new(
                egui::RichText::new(label)
                    .size(8.5)
                    .color(if active { Color32::BLACK } else { Color32::LIGHT_GRAY }),
            )
            .fill(if active {
                Color32::from_rgb(0, 212, 255)
            } else {
                Color32::from_rgb(28, 32, 40)
            });
            let resp = ui.add(btn);
            if resp.clicked() || (resp.hovered() && ui.input(|i| i.pointer.primary_down())) {
                mixer.beat_fx.beat_div = div;
            }
        }

        if ui.small_button("TAP").clicked() {
            let now = Instant::now();
            if let Some(&last) = tap_times_fx.last() {
                if now.duration_since(last).as_secs_f32() > 2.0 {
                    tap_times_fx.clear();
                }
            }
            tap_times_fx.push(now);
        }

        ui.spacing_mut().slider_width = 48.0;
        resettable_slider(ui, &mut mixer.beat_fx.depth, 0.0..=1.0, 0.0, false, false, None);

        let on_btn = egui::Button::new(
            egui::RichText::new(if mixer.beat_fx.enabled { "ON" } else { "OFF" })
                .strong()
                .size(9.0)
                .color(if mixer.beat_fx.enabled {
                    Color32::BLACK
                } else {
                    Color32::LIGHT_GRAY
                }),
        )
        .fill(if mixer.beat_fx.enabled {
            Color32::from_rgb(255, 215, 0)
        } else {
            Color32::from_rgb(38, 42, 52)
        });
        if ui.add(on_btn).clicked() {
            mixer.beat_fx.enabled = !mixer.beat_fx.enabled;
        }
    });

    // Online B2B Booth
    ui.horizontal(|ui| {
        let (dot, col) = if partner.is_playing {
            ("● LIVE", Color32::from_rgb(0, 230, 118))
        } else {
            ("○ B2B", Color32::GRAY)
        };
        ui.label(egui::RichText::new(dot).color(col).strong().size(9.0));
        ui.label(
            egui::RichText::new(format!("{} ({:.1})", partner.name, partner.bpm))
                .size(9.0)
                .color(Color32::LIGHT_GRAY),
        );
        if ui.small_button("SYNC B2B").clicked() && partner.bpm > 0.0 {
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

    ui.horizontal(|ui| {
        let resp = ui.add(
            egui::TextEdit::singleline(chat_input)
                .desired_width((ui.available_width() - 44.0).max(60.0))
                .hint_text("Booth chat..."),
        );
        let send_clicked = ui.small_button("Kirim").clicked();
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

fn draw_led_meter(ui: &mut egui::Ui, peak: f32, w: f32, h: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 2.0, Color32::from_rgb(10, 12, 16));
    let segs = 12;
    let seg_h = (h / segs as f32) - 1.0;
    let active_segs = (peak.clamp(0.0, 1.0) * segs as f32).round() as usize;
    for s in 0..segs {
        let y = rect.bottom() - (s + 1) as f32 * (seg_h + 1.0);
        let col = if s >= active_segs {
            Color32::from_rgb(26, 30, 38)
        } else if s >= 10 {
            Color32::from_rgb(255, 50, 50)
        } else if s >= 7 {
            Color32::from_rgb(255, 193, 7)
        } else {
            Color32::from_rgb(0, 230, 118)
        };
        p.rect_filled(
            Rect::from_min_size(Pos2::new(rect.left() + 1.0, y), Vec2::new(w - 2.0, seg_h)),
            1.0,
            col,
        );
    }
}

fn render_djm_a10_channel(
    ui: &mut egui::Ui,
    name: &str,
    accent: Color32,
    deck: &mut DeckState,
    cue_active: &mut bool,
    four_band_mode: bool,
) {
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.label(egui::RichText::new(name).strong().size(10.0).color(accent));

        render_rotary_knob(ui, "TRIM", &mut deck.trim, 0.2..=1.8, 1.0, accent, 20.0);

        ui.horizontal(|ui| {
            render_rotary_knob(ui, "HI", &mut deck.eq_high, 0.0..=2.0, 1.0, accent, 20.0);
            if four_band_mode {
                render_rotary_knob(ui, "HI-M", &mut deck.eq_hi_mid, 0.0..=2.0, 1.0, accent, 20.0);
            }
        });

        ui.horizontal(|ui| {
            let mid_lbl = if four_band_mode { "LO-M" } else { "MID" };
            render_rotary_knob(ui, mid_lbl, &mut deck.eq_low_mid, 0.0..=2.0, 1.0, accent, 20.0);
            render_rotary_knob(ui, "LOW", &mut deck.eq_low, 0.0..=2.0, 1.0, accent, 20.0);
        });

        // EQ Kill Micro-Buttons (HI / MID / LOW)
        ui.horizontal(|ui| {
            for (lbl, flag) in [
                ("KH", &mut deck.kill_hi),
                ("KM", &mut deck.kill_mid),
                ("KL", &mut deck.kill_low),
            ] {
                let btn = egui::Button::new(
                    egui::RichText::new(lbl)
                        .size(7.5)
                        .color(if *flag { Color32::WHITE } else { Color32::GRAY }),
                )
                .fill(if *flag {
                    Color32::from_rgb(220, 38, 38)
                } else {
                    Color32::from_rgb(28, 32, 40)
                });
                if ui.add(btn).clicked() {
                    *flag = !*flag;
                }
            }
        });

        ui.horizontal(|ui| {
            render_rotary_knob(
                ui,
                "COMP",
                &mut deck.compressor,
                0.0..=1.0,
                0.0,
                Color32::from_rgb(255, 193, 7),
                19.0,
            );
            render_rotary_knob(
                ui,
                "COLOR",
                &mut deck.color_fx,
                -1.0..=1.0,
                0.0,
                Color32::from_rgb(0, 229, 255),
                19.0,
            );
        });

        // Headphone CUE Button
        let cue_btn = egui::Button::new(
            egui::RichText::new("CUE")
                .strong()
                .size(8.5)
                .color(if *cue_active {
                    Color32::BLACK
                } else {
                    Color32::LIGHT_GRAY
                }),
        )
        .fill(if *cue_active {
            Color32::from_rgb(255, 167, 38)
        } else {
            Color32::from_rgb(30, 34, 42)
        });
        if ui.add(cue_btn).clicked() {
            *cue_active = !*cue_active;
        }

        // Channel Fader + 12-Segment LED Peak Meter
        let fader_h = (ui.available_height() - 4.0).clamp(36.0, 68.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().slider_width = fader_h;
            resettable_slider(ui, &mut deck.volume, 0.0..=1.0, 0.85, true, false, None);
            draw_led_meter(ui, deck.channel_peak, 7.0, fader_h);
        });
    });
}