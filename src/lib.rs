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

    show_browser: bool,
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
                    "PRO DJ LINK READY — Top Platter = Vinyl Scratch & Backspin | Outer Ring = Pitch Bend | Double-click knob/fader = Reset"
                        .to_string(),
                bpm_range_idx: 0,
                tap_times_a: Vec::new(),
                tap_times_b: Vec::new(),
                tap_times_fx: Vec::new(),
                del_cue_a: false,
                del_cue_b: false,
                last_jog_angle_a: None,
                last_jog_angle_b: None,
                show_browser: true,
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
                show_browser: true,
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
            self.show_browser = true;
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

fn draw_chassis_panel(ui: &egui::Ui, rect: Rect, trim_col: Color32) {
    let p = ui.painter();
    // Brushed dark bronze-charcoal chassis inspired by B2B Studio / Pioneer Pro DJ hardware
    p.rect_filled(rect, 6.0, Color32::from_rgb(24, 22, 21));
    // Warm walnut/bronze side accent rails
    let rail_w = 5.0;
    p.rect_filled(
        Rect::from_min_size(rect.min, Vec2::new(rail_w, rect.height())),
        3.0,
        Color32::from_rgb(68, 46, 30),
    );
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(rect.right() - rail_w, rect.top()),
            Vec2::new(rail_w, rect.height()),
        ),
        3.0,
        Color32::from_rgb(68, 46, 30),
    );
    p.rect_stroke(rect, 6.0, Stroke::new(1.3, trim_col));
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
        let r = size * 0.43;
        let p = ui.painter();

        // Outer metallic skirt + knurled cap
        p.circle_filled(center, r + 1.5, Color32::from_rgb(12, 13, 16));
        p.circle_filled(center, r * 0.86, Color32::from_rgb(34, 36, 42));
        p.circle_stroke(center, r * 0.86, Stroke::new(1.2, Color32::from_rgb(82, 86, 96)));

        // Center 12-o'clock dot
        p.circle_filled(
            Pos2::new(center.x, center.y - r - 2.2),
            1.2,
            Color32::from_rgb(180, 180, 180),
        );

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
                        Pos2::new(center.x + t0.cos() * (r + 1.2), center.y + t0.sin() * (r + 1.2)),
                        Pos2::new(center.x + t1.cos() * (r + 1.2), center.y + t1.sin() * (r + 1.2)),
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
                    center.x + cur_ang.cos() * (r * 0.22),
                    center.y + cur_ang.sin() * (r * 0.22),
                ),
                Pos2::new(
                    center.x + cur_ang.cos() * (r * 0.84),
                    center.y + cur_ang.sin() * (r * 0.84),
                ),
            ],
            Stroke::new(2.0, notch_col),
        );

        if !label.is_empty() {
            ui.label(
                egui::RichText::new(label)
                    .size(7.8)
                    .strong()
                    .color(Color32::from_rgb(205, 198, 188)),
            );
        }
    });

    changed
}

fn render_hardware_v_fader(
    ui: &mut egui::Ui,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default_val: f32,
    width: f32,
    height: f32,
    accent: Color32,
    center_detent: bool,
) -> bool {
    let mut changed = false;
    let min_v = *range.start();
    let max_v = *range.end();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());

    let pad_y = 11.0;
    let track_top = rect.top() + pad_y;
    let track_bot = rect.bottom() - pad_y;
    let track_h = (track_bot - track_top).max(10.0);

    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let norm = (1.0 - (pos.y - track_top) / track_h).clamp(0.0, 1.0);
            *value = min_v + norm * (max_v - min_v);
            changed = true;
        }
    }
    let dbl = resp.double_clicked()
        || (resp.hovered() && ui.input(|i| i.pointer.button_double_clicked(PointerButton::Primary)));
    if dbl {
        *value = default_val;
        changed = true;
    }

    let p = ui.painter();
    let cx = rect.center().x;

    // Scale tick marks
    for t in 0..=10 {
        let ty = track_top + (t as f32 / 10.0) * track_h;
        let is_mid = t == 5;
        let tick_w = if is_mid { width * 0.44 } else { width * 0.28 };
        let col = if is_mid && center_detent {
            accent
        } else {
            Color32::from_rgb(95, 92, 88)
        };
        p.line_segment(
            [Pos2::new(cx - tick_w, ty), Pos2::new(cx + tick_w, ty)],
            Stroke::new(if is_mid { 1.3 } else { 0.8 }, col),
        );
    }

    // Recessed fader track slot
    p.rect_filled(
        Rect::from_center_size(Pos2::new(cx, rect.center().y), Vec2::new(4.0, track_h + 4.0)),
        2.0,
        Color32::from_rgb(8, 9, 11),
    );

    // Hardware fader cap
    let norm = ((*value - min_v) / (max_v - min_v).max(0.0001)).clamp(0.0, 1.0);
    let cap_y = track_bot - norm * track_h;
    let cap_rect = Rect::from_center_size(Pos2::new(cx, cap_y), Vec2::new(width * 0.84, 17.0));
    p.rect_filled(cap_rect, 2.5, Color32::from_rgb(44, 46, 52));
    p.rect_stroke(cap_rect, 2.5, Stroke::new(1.1, Color32::from_rgb(120, 124, 134)));
    p.line_segment(
        [
            Pos2::new(cap_rect.left() + 2.0, cap_y),
            Pos2::new(cap_rect.right() - 2.0, cap_y),
        ],
        Stroke::new(2.0, Color32::WHITE),
    );

    changed
}

fn render_hardware_h_crossfader(
    ui: &mut egui::Ui,
    value: &mut f32,
    width: f32,
    height: f32,
) -> bool {
    let mut changed = false;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
    let pad_x = 12.0;
    let left_x = rect.left() + pad_x;
    let right_x = rect.right() - pad_x;
    let span_w = (right_x - left_x).max(10.0);

    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let norm = ((pos.x - left_x) / span_w).clamp(0.0, 1.0);
            *value = -1.0 + norm * 2.0;
            changed = true;
        }
    }
    let dbl = resp.double_clicked()
        || (resp.hovered() && ui.input(|i| i.pointer.button_double_clicked(PointerButton::Primary)));
    if dbl {
        *value = 0.0;
        changed = true;
    }

    let p = ui.painter();
    let cy = rect.center().y;
    for t in 0..=8 {
        let tx = left_x + (t as f32 / 8.0) * span_w;
        let th = if t == 4 { height * 0.42 } else { height * 0.26 };
        p.line_segment(
            [Pos2::new(tx, cy - th), Pos2::new(tx, cy + th)],
            Stroke::new(1.0, Color32::from_rgb(100, 96, 90)),
        );
    }

    p.rect_filled(
        Rect::from_center_size(Pos2::new(rect.center().x, cy), Vec2::new(span_w + 4.0, 4.0)),
        2.0,
        Color32::from_rgb(8, 9, 11),
    );

    let norm = ((*value + 1.0) * 0.5).clamp(0.0, 1.0);
    let cap_x = left_x + norm * span_w;
    let cap_rect = Rect::from_center_size(Pos2::new(cap_x, cy), Vec2::new(16.0, height * 0.84));
    p.rect_filled(cap_rect, 2.5, Color32::from_rgb(46, 48, 54));
    p.rect_stroke(cap_rect, 2.5, Stroke::new(1.1, Color32::from_rgb(130, 134, 144)));
    p.line_segment(
        [
            Pos2::new(cap_x, cap_rect.top() + 2.0),
            Pos2::new(cap_x, cap_rect.bottom() - 2.0),
        ],
        Stroke::new(2.0, Color32::WHITE),
    );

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
        visuals.panel_fill = Color32::from_rgb(14, 14, 16);
        visuals.window_fill = Color32::from_rgb(20, 20, 23);
        ctx.set_visuals(visuals);

        let mut load_dialog_a = false;
        let mut load_dialog_b = false;
        let mut load_file_to_a: Option<PathBuf> = None;
        let mut load_file_to_b: Option<PathBuf> = None;
        let mut rescan_browser = false;
        let mut any_playing = false;
        let mut status_dirty = false;
        let dt = ctx.input(|i| i.stable_dt).clamp(0.004, 0.05);

        // === TOP PRO DJ LINK BAR ===
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("ndeejay")
                        .size(14.5)
                        .color(Color32::WHITE)
                        .strong(),
                );
                ui.label(
                    egui::RichText::new("CDJ-3000 × DJM-A10")
                        .size(10.5)
                        .strong()
                        .color(Color32::from_rgb(230, 175, 75)),
                );

                let range_label = format!("BPM: {}", BPM_RANGES[self.bpm_range_idx].0);
                if ui.small_button(range_label).clicked() {
                    self.bpm_range_idx = (self.bpm_range_idx + 1) % BPM_RANGES.len();
                }

                ui.separator();

                ui.label("DJ:");
                ui.add(egui::TextEdit::singleline(&mut self.dj_name).desired_width(58.0));
                ui.label("Relay:");
                ui.add(egui::TextEdit::singleline(&mut self.relay_url).desired_width(130.0));
                ui.label("Room:");
                ui.add(egui::TextEdit::singleline(&mut self.room_code).desired_width(66.0));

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
                    let usb_btn = egui::Button::new(
                        egui::RichText::new(if self.show_browser {
                            "▼ USB LIST"
                        } else {
                            "▲ USB LIST"
                        })
                        .size(9.5)
                        .strong()
                        .color(Color32::BLACK),
                    )
                    .fill(Color32::from_rgb(230, 175, 75));
                    if ui.add(usb_btn).clicked() {
                        self.show_browser = !self.show_browser;
                    }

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
        });

        // === CENTRAL WORKSPACE ===
        egui::CentralPanel::default().show(ctx, |ui| {
            let browser_h = if self.show_browser { 112.0 } else { 22.0 };
            let avail_w = ui.available_width();
            let main_h = (ui.available_height() - browser_h - 6.0).max(420.0);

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

                // Allocate full main hardware area (CDJ-3000 [1] | DJM-A10 | CDJ-3000 [2])
                let (studio_rect, _) =
                    ui.allocate_exact_size(Vec2::new(avail_w, main_h), Sense::hover());

                let gap = 5.0;
                let mixer_w = (avail_w * 0.255).clamp(420.0, 500.0);
                let deck_w = ((avail_w - mixer_w - gap * 2.0) * 0.5).max(340.0);

                let rect_p1 = Rect::from_min_size(studio_rect.min, Vec2::new(deck_w, main_h));
                let rect_mix = Rect::from_min_size(
                    Pos2::new(rect_p1.right() + gap, studio_rect.top()),
                    Vec2::new(mixer_w, main_h),
                );
                let rect_p2 = Rect::from_min_size(
                    Pos2::new(rect_mix.right() + gap, studio_rect.top()),
                    Vec2::new(deck_w, main_h),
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

                // === UNIT 1: CDJ-3000 PLAYER 1 ===
                draw_chassis_panel(ui, rect_p1, Color32::from_rgb(0, 150, 195));
                let inner_p1 = rect_p1.shrink2(Vec2::new(8.0, 6.0));
                ui.allocate_ui_at_rect(inner_p1, |ui| {
                    ui.set_clip_rect(inner_p1);
                    let mut is_master = !mixer.master_deck_is_b;
                    let res = render_cdj3000_unit(
                        ui,
                        "DECK 1 (CH 1)",
                        "P2P-3000X",
                        Color32::from_rgb(0, 212, 255),
                        &mut mixer.deck_a,
                        &mut is_master,
                        bpm_b,
                        key_pc_b,
                        &mut self.tap_times_a,
                        &mut self.del_cue_a,
                        &mut self.last_jog_angle_a,
                        &mut self.show_browser,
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

                // === UNIT 2: DJM-A10 FLAGSHIP MIXER ===
                draw_chassis_panel(ui, rect_mix, Color32::from_rgb(175, 130, 55));
                let inner_mix = rect_mix.shrink2(Vec2::new(8.0, 6.0));
                ui.allocate_ui_at_rect(inner_mix, |ui| {
                    ui.set_clip_rect(inner_mix);
                    render_djm_a10_unit(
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

                // === UNIT 3: CDJ-3000 PLAYER 2 ===
                draw_chassis_panel(ui, rect_p2, Color32::from_rgb(195, 65, 65));
                let inner_p2 = rect_p2.shrink2(Vec2::new(8.0, 6.0));
                ui.allocate_ui_at_rect(inner_p2, |ui| {
                    ui.set_clip_rect(inner_p2);
                    let mut is_master = mixer.master_deck_is_b;
                    let res = render_cdj3000_unit(
                        ui,
                        "DECK 2 (CH 2)",
                        "P2P-3000X",
                        Color32::from_rgb(255, 82, 82),
                        &mut mixer.deck_b,
                        &mut is_master,
                        bpm_a,
                        key_pc_a,
                        &mut self.tap_times_b,
                        &mut self.del_cue_b,
                        &mut self.last_jog_angle_b,
                        &mut self.show_browser,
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

            // === BOTTOM USB / REKORDBOX COLLECTION DRAWER ===
            if self.show_browser {
                ui.group(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("USB / COLLECTION")
                                .strong()
                                .size(10.5)
                                .color(Color32::from_rgb(230, 175, 75)),
                        );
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
                        ui.label(
                            egui::RichText::new(&self.status_msg)
                                .size(9.5)
                                .color(Color32::GRAY),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.browser_search)
                                    .desired_width(160.0)
                                    .hint_text("🔍 Cari track..."),
                            );
                        });
                    });

                    let query = self.browser_search.to_lowercase();
                    egui::ScrollArea::vertical()
                        .max_height(72.0)
                        .show(ui, |ui| {
                            if self.browser_files.is_empty() {
                                ui.label(
                                    egui::RichText::new(
                                        "Tidak ada file audio. Klik 'LOAD' pada deck atau pilih folder lalu SCAN.",
                                    )
                                    .size(10.5)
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
                                            .size(10.0)
                                            .color(Color32::GRAY),
                                    );
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new("LOAD 1")
                                                    .size(9.0)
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
                                                    .size(9.0)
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
                                            .size(11.0)
                                            .color(Color32::WHITE),
                                    );
                                });
                            }
                        });
                });
            } else {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(&self.status_msg)
                            .size(10.0)
                            .color(Color32::from_rgb(160, 165, 175)),
                    );
                });
            }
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

struct DeckActionResult {
    load_dialog: bool,
    changed: bool,
}

#[allow(clippy::too_many_arguments)]
fn render_cdj3000_unit(
    ui: &mut egui::Ui,
    deck_badge: &str,
    model_badge: &str,
    accent: Color32,
    deck: &mut DeckState,
    is_master_deck: &mut bool,
    other_deck_bpm: f32,
    other_deck_key_pc: Option<u8>,
    tap_times: &mut Vec<Instant>,
    del_cue_mode: &mut bool,
    last_jog_angle: &mut Option<f32>,
    show_browser: &mut bool,
    dt: f32,
) -> DeckActionResult {
    let mut res = DeckActionResult {
        load_dialog: false,
        changed: false,
    };

    let full_rect = ui.available_rect_before_wrap();
    let total_w = full_rect.width();
    let total_h = full_rect.height();

    // 1. TOP CDJ-3000 BEVELED LCD SCREEN + ROTARY BROWSE ENCODER (33% of deck height)
    let screen_sec_h = (total_h * 0.33).clamp(170.0, 245.0);
    let screen_sec_rect = Rect::from_min_size(full_rect.min, Vec2::new(total_w, screen_sec_h));

    let browse_col_w = 88.0;
    let lcd_rect = Rect::from_min_size(
        screen_sec_rect.min,
        Vec2::new((total_w - browse_col_w - 6.0).max(200.0), screen_sec_h),
    );
    let browse_rect = Rect::from_min_size(
        Pos2::new(lcd_rect.right() + 6.0, screen_sec_rect.top()),
        Vec2::new(browse_col_w, screen_sec_h),
    );

    // Draw Glossy Black CDJ-3000 LCD Display
    render_cdj3000_lcd_screen(
        ui,
        lcd_rect,
        deck_badge,
        accent,
        deck,
        is_master_deck,
        other_deck_bpm,
        other_deck_key_pc,
        show_browser,
        &mut res.changed,
        dt,
    );

    // Draw Right-of-Screen Rotary Browse Selector & Load/Back Buttons
    ui.allocate_ui_at_rect(browse_rect, |ui| {
        ui.set_clip_rect(browse_rect);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            ui.label(
                egui::RichText::new("BROWSE")
                    .size(8.0)
                    .strong()
                    .color(Color32::from_rgb(190, 185, 175)),
            );
            // Rotary Browse Encoder (scrolls track position finely)
            let mut browse_val = 0.5_f32;
            if render_rotary_knob(
                ui,
                "",
                &mut browse_val,
                0.0..=1.0,
                0.5,
                Color32::WHITE,
                36.0,
            ) {
                let delta_beats = (browse_val - 0.5) * 8.0;
                deck.beat_jump(delta_beats);
            }

            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new("📂 LOAD")
                            .strong()
                            .size(9.5)
                            .color(Color32::BLACK),
                    )
                    .fill(accent)
                    .min_size(Vec2::new(76.0, 20.0)),
                )
                .clicked()
            {
                res.load_dialog = true;
            }

            ui.horizontal(|ui| {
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

            ui.horizontal(|ui| {
                if ui.small_button("<G").clicked() {
                    deck.beat_offset_samples -= 400.0;
                }
                if ui.small_button("G>").clicked() {
                    deck.beat_offset_samples += 400.0;
                }
            });
        });
    });

    // 2. HOT CUE PADS & PERFORMANCE STRIP (32px height)
    let pads_top = screen_sec_rect.bottom() + 5.0;
    let pads_h = 30.0;
    let pads_rect = Rect::from_min_size(Pos2::new(full_rect.left(), pads_top), Vec2::new(total_w, pads_h));
    ui.allocate_ui_at_rect(pads_rect, |ui| {
        ui.set_clip_rect(pads_rect);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.label(
                egui::RichText::new("HOT CUE")
                    .size(8.5)
                    .strong()
                    .color(Color32::from_rgb(190, 185, 175)),
            );
            let pad_labels = ["A", "B", "C", "D", "E", "F", "G", "H"];
            let pad_w = ((total_w - 110.0) / 8.0).clamp(24.0, 56.0);
            for idx in 0..8 {
                let is_set = deck.hot_cues[idx].is_some();
                let fill = if is_set {
                    HOT_CUE_COLORS[idx]
                } else {
                    Color32::from_rgb(32, 31, 34)
                };
                let fg = if is_set {
                    Color32::BLACK
                } else {
                    HOT_CUE_COLORS[idx]
                };
                let btn = egui::Button::new(
                    egui::RichText::new(pad_labels[idx])
                        .strong()
                        .size(10.0)
                        .color(fg),
                )
                .fill(fill)
                .min_size(Vec2::new(pad_w, 22.0));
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
                    .strong()
                    .color(if *del_cue_mode {
                        Color32::WHITE
                    } else {
                        Color32::GRAY
                    }),
            )
            .fill(if *del_cue_mode {
                Color32::from_rgb(220, 38, 38)
            } else {
                Color32::from_rgb(34, 33, 36)
            })
            .min_size(Vec2::new(36.0, 22.0));
            if ui.add(del_btn).clicked() {
                *del_cue_mode = !*del_cue_mode;
            }
        });
    });

    // 3. LOWER HARDWARE SURFACE: [LOOP + TRANSPORT] | [LARGE JOG WHEEL] | [JOG FEEL + PITCH FADER]
    let lower_top = pads_rect.bottom() + 4.0;
    let lower_h = (full_rect.bottom() - lower_top).max(200.0);
    let lower_rect = Rect::from_min_size(Pos2::new(full_rect.left(), lower_top), Vec2::new(total_w, lower_h));

    let left_col_w = 152.0;
    let right_col_w = 104.0;
    let wheel_area_w = (total_w - left_col_w - right_col_w - 8.0).max(160.0);

    let left_rect = Rect::from_min_size(lower_rect.min, Vec2::new(left_col_w, lower_h));
    let wheel_area_rect = Rect::from_min_size(
        Pos2::new(left_rect.right() + 4.0, lower_rect.top()),
        Vec2::new(wheel_area_w, lower_h),
    );
    let right_rect = Rect::from_min_size(
        Pos2::new(wheel_area_rect.right() + 4.0, lower_rect.top()),
        Vec2::new(right_col_w, lower_h),
    );

    // === LEFT COLUMN: BEAT JUMP + LOOP + TRACK SEARCH + CIRCULAR CUE & PLAY/PAUSE ===
    ui.allocate_ui_at_rect(left_rect, |ui| {
        ui.set_clip_rect(left_rect);
        ui.spacing_mut().item_spacing = Vec2::new(2.5, 3.0);

        ui.label(
            egui::RichText::new("BEAT LOOP / JUMP")
                .size(8.0)
                .strong()
                .color(Color32::from_rgb(200, 192, 180)),
        );

        ui.horizontal(|ui| {
            for &(lbl, beats) in &[("1/2", 0.5_f32), ("1", 1.0), ("2", 2.0), ("4", 4.0), ("8", 8.0)] {
                let active = deck.loop_active && (deck.loop_beats - beats).abs() < 0.01;
                let btn = egui::Button::new(
                    egui::RichText::new(lbl)
                        .size(8.5)
                        .strong()
                        .color(if active { Color32::BLACK } else { Color32::WHITE }),
                )
                .fill(if active {
                    Color32::from_rgb(255, 167, 38)
                } else {
                    Color32::from_rgb(36, 35, 38)
                })
                .min_size(Vec2::new(25.0, 18.0));
                if ui.add(btn).clicked() {
                    if active {
                        deck.exit_loop();
                    } else {
                        deck.set_auto_loop(beats);
                    }
                }
            }
        });

        ui.horizontal(|ui| {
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
            if ui.small_button("½X").clicked() {
                deck.halve_loop();
            }
            if ui.small_button("2X").clicked() {
                deck.double_loop();
            }
        });

        ui.horizontal(|ui| {
            if ui.small_button("<<4").clicked() {
                deck.beat_jump(-4.0);
            }
            if ui.small_button("<1").clicked() {
                deck.beat_jump(-1.0);
            }
            if ui.small_button("1>").clicked() {
                deck.beat_jump(1.0);
            }
            if ui.small_button("4>>").clicked() {
                deck.beat_jump(4.0);
            }
        });

        ui.add_space(2.0);
        ui.label(
            egui::RichText::new("TRACK / SEARCH")
                .size(8.0)
                .strong()
                .color(Color32::from_rgb(200, 192, 180)),
        );
        ui.horizontal(|ui| {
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
                        let tapped = (60.0 / avg_interval).clamp(60.0, 230.0);
                        deck.manual_bpm = (tapped * 10.0).round() / 10.0;
                        res.changed = true;
                    }
                }
            }
        });

        // Bottom-Left: Authentic Circular Pioneer CUE & PLAY/PAUSE Buttons
        let rem_h = ui.available_height();
        if rem_h > 44.0 {
            ui.add_space((rem_h - 56.0).max(2.0));
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            if draw_round_transport_btn(
                ui,
                "CUE",
                Color32::from_rgb(255, 167, 38),
                !deck.is_playing && deck.track.is_some(),
                50.0,
            ) {
                deck.trigger_cue();
                res.changed = true;
            }
            if draw_round_transport_btn(
                ui,
                if deck.is_playing { "❚❚" } else { "▶" },
                Color32::from_rgb(0, 230, 118),
                deck.is_playing,
                50.0,
            ) && deck.track.is_some()
            {
                deck.is_playing = !deck.is_playing;
                res.changed = true;
            }
        });
    });

    // === CENTER: LARGE REALISTIC CDJ-3000 JOG WHEEL ===
    let jog_size = (wheel_area_rect.width() - 8.0)
        .min(wheel_area_rect.height() - 18.0)
        .clamp(165.0, 320.0);
    let wheel_rect = Rect::from_center_size(
        Pos2::new(wheel_area_rect.center().x, wheel_area_rect.center().y - 6.0),
        Vec2::splat(jog_size),
    );
    render_cdj3000_jog_wheel(
        ui,
        wheel_rect,
        deck_badge,
        accent,
        deck,
        last_jog_angle,
        dt,
    );

    // Bottom hardware label strip under Jog Wheel
    ui.painter().text(
        Pos2::new(wheel_area_rect.center().x, wheel_area_rect.bottom() - 7.0),
        egui::Align2::CENTER_CENTER,
        format!("{deck_badge}  •  {model_badge}"),
        egui::FontId::monospace(9.0),
        Color32::from_rgb(175, 168, 158),
    );

    // === RIGHT COLUMN: JOG MODE + FEEL/BRAKE + TEMPO RANGE + HARDWARE PITCH FADER ===
    ui.allocate_ui_at_rect(right_rect, |ui| {
        ui.set_clip_rect(right_rect);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;

            let v_btn = egui::Button::new(
                egui::RichText::new(if deck.vinyl_mode { "VINYL" } else { "CDJ" })
                    .size(8.5)
                    .strong()
                    .color(if deck.vinyl_mode {
                        Color32::BLACK
                    } else {
                        Color32::LIGHT_GRAY
                    }),
            )
            .fill(if deck.vinyl_mode {
                Color32::from_rgb(0, 212, 255)
            } else {
                Color32::from_rgb(36, 35, 38)
            })
            .min_size(Vec2::new(86.0, 17.0));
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
                    22.0,
                );
                render_rotary_knob(
                    ui,
                    "BRAKE",
                    &mut deck.vinyl_release_sec,
                    0.01..=1.4,
                    0.25,
                    Color32::from_rgb(255, 193, 7),
                    22.0,
                );
            });

            ui.horizontal(|ui| {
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
                    res.changed = true;
                }
                if ui.small_button("0%").clicked() {
                    deck.speed = 1.0;
                    res.changed = true;
                }
            });

            // Long Hardware Pitch Fader
            let min_s = 1.0 - deck.tempo_range;
            let max_s = 1.0 + deck.tempo_range;
            let fader_h = (ui.available_height() - 22.0).clamp(70.0, 195.0);
            if render_hardware_v_fader(
                ui,
                &mut deck.speed,
                min_s..=max_s,
                1.0,
                40.0,
                fader_h,
                Color32::from_rgb(0, 230, 118),
                true,
            ) {
                res.changed = true;
            }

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
        });
    });

    res
}

fn draw_round_transport_btn(
    ui: &mut egui::Ui,
    label: &str,
    ring_col: Color32,
    lit: bool,
    size: f32,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let p = ui.painter();
    let c = rect.center();
    let r = size * 0.47;

    // Outer metallic bezel
    p.circle_filled(c, r, Color32::from_rgb(14, 15, 18));
    // Illuminated LED ring
    let glow = if lit {
        ring_col
    } else {
        Color32::from_rgba_unmultiplied(ring_col.r(), ring_col.g(), ring_col.b(), 150)
    };
    p.circle_stroke(c, r - 2.0, Stroke::new(if lit { 3.2 } else { 2.2 }, glow));
    // Inner brushed button cap
    p.circle_filled(
        c,
        r - 5.0,
        if lit {
            Color32::from_rgb(44, 46, 52)
        } else {
            Color32::from_rgb(28, 30, 35)
        },
    );
    p.text(
        c,
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(11.5),
        if lit { Color32::WHITE } else { ring_col },
    );
    resp.clicked()
}

#[allow(clippy::too_many_arguments)]
fn render_cdj3000_lcd_screen(
    ui: &mut egui::Ui,
    rect: Rect,
    deck_badge: &str,
    accent: Color32,
    deck: &mut DeckState,
    is_master_deck: &mut bool,
    other_deck_bpm: f32,
    other_deck_key_pc: Option<u8>,
    show_browser: &mut bool,
    changed: &mut bool,
    dt: f32,
) {
    let p = ui.painter();
    //Glossy black CDJ-3000 bezel
    p.rect_filled(rect, 5.0, Color32::from_rgb(8, 10, 14));
    p.rect_stroke(rect, 5.0, Stroke::new(1.5, Color32::from_rgb(56, 60, 68)));

    let inner = rect.shrink(5.0);
    ui.allocate_ui_at_rect(inner, |ui| {
        ui.set_clip_rect(inner);
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 2.0);

        // Top CDJ-3000 Screen Tabs + Title
        ui.horizontal(|ui| {
            let browse_btn = egui::Button::new(
                egui::RichText::new("BROWSE")
                    .size(8.5)
                    .strong()
                    .color(if *show_browser {
                        Color32::BLACK
                    } else {
                        Color32::LIGHT_GRAY
                    }),
            )
            .fill(if *show_browser {
                Color32::from_rgb(0, 212, 255)
            } else {
                Color32::from_rgb(26, 30, 38)
            });
            if ui.add(browse_btn).clicked() {
                *show_browser = !*show_browser;
            }

            let title = deck
                .track
                .as_ref()
                .map(|t| t.title.as_str())
                .unwrap_or("NO TRACK LOADED — PRESS BROWSE OR LOAD");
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

        // Main Zoomed RGB Waveform with Beatgrid inside CDJ-3000 LCD
        let wf_h = (inner.height() - 62.0).clamp(52.0, 118.0);
        let (wf_rect, wf_resp) =
            ui.allocate_exact_size(Vec2::new(inner.width(), wf_h), Sense::click_and_drag());
        let wp = ui.painter_at(wf_rect);
        wp.rect_filled(wf_rect, 2.0, Color32::from_rgb(5, 7, 10));

        if let Some(track) = &deck.track {
            if !track.fine_rgb.is_empty() {
                let window_secs = 7.0_f64;
                let pts_per_sec = 200.0_f64;
                let current_sec = deck.position / track.sample_rate as f64;
                let start_sec = current_sec - window_secs * 0.5;
                let total_bins = (window_secs * pts_per_sec) as usize;
                let bar_w = wf_rect.width() / total_bins as f32;
                let mid_y = wf_rect.center().y;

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
                    let h = (peak * wf_rect.height() * 0.46).max(1.0);
                    let x = wf_rect.left() + i as f32 * bar_w;
                    wp.line_segment(
                        [Pos2::new(x, mid_y - h), Pos2::new(x, mid_y + h)],
                        Stroke::new(bar_w.max(1.0), rekordbox_rgb_color(band)),
                    );
                }

                // Beatgrid lines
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
                        let bx = wf_rect.left() + ratio * wf_rect.width();
                        let is_downbeat = b.rem_euclid(4) == 0;
                        let col = if is_downbeat {
                            Color32::from_rgb(255, 70, 70)
                        } else {
                            Color32::from_rgba_unmultiplied(255, 255, 255, 110)
                        };
                        wp.line_segment(
                            [Pos2::new(bx, wf_rect.top()), Pos2::new(bx, wf_rect.bottom())],
                            Stroke::new(if is_downbeat { 1.6 } else { 1.0 }, col),
                        );
                    }
                }
            }
        }

        // Red center playhead
        let cx = wf_rect.center().x;
        wp.line_segment(
            [Pos2::new(cx, wf_rect.top()), Pos2::new(cx, wf_rect.bottom())],
            Stroke::new(2.0, Color32::from_rgb(255, 45, 45)),
        );

        // Touch waveform directly to scratch
        if wf_resp.dragged() {
            let dx = wf_resp.drag_delta().x;
            let vel = (-dx / (wf_rect.width() / 7.0)) / dt;
            deck.jog_touch_zone = JogTouchZone::TopPlatter;
            deck.is_scratching = true;
            deck.scratch_velocity = vel.clamp(-6.0, 6.0);
        } else if wf_resp.drag_stopped() && deck.is_scratching {
            deck.jog_touch_zone = JogTouchZone::None;
            deck.is_scratching = false;
            deck.scratch_velocity = 0.0;
            if deck.slip_mode {
                deck.position = deck.slip_position;
            }
        }

        // Bottom Numeric LCD Readout Row (REMAIN TIME | BPM | KEY | MASTER / SYNC / Q / SLIP / MT)
        let (elapsed_sec, rem_sec, progress) = if let Some(track) = &deck.track {
            let total_samples = track.samples.len().max(1) as f64;
            let elapsed = deck.position / track.sample_rate as f64;
            let total = total_samples / track.sample_rate as f64;
            (
                elapsed,
                (total - elapsed).max(0.0),
                (deck.position / total_samples).clamp(0.0, 1.0) as f32,
            )
        } else {
            (0.0, 0.0, 0.0)
        };

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "-{:02}:{:02}.{:02}",
                    (rem_sec as u64) / 60,
                    (rem_sec as u64) % 60,
                    ((rem_sec.fract()) * 100.0) as u64
                ))
                .monospace()
                .strong()
                .size(13.0)
                .color(Color32::WHITE),
            );
            ui.label(
                egui::RichText::new(format!(
                    "/{:02}:{:02}",
                    (elapsed_sec as u64) / 60,
                    (elapsed_sec as u64) % 60
                ))
                .monospace()
                .size(9.5)
                .color(Color32::GRAY),
            );

            ui.separator();

            ui.label(
                egui::RichText::new(format!("{:.1}", deck.effective_bpm()))
                    .monospace()
                    .strong()
                    .size(13.5)
                    .color(accent),
            );

            ui.label(
                egui::RichText::new(deck.displayed_key())
                    .monospace()
                    .strong()
                    .size(11.0)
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

            let mst_btn = egui::Button::new(
                egui::RichText::new("MST")
                    .strong()
                    .size(8.5)
                    .color(if *is_master_deck {
                        Color32::BLACK
                    } else {
                        Color32::GRAY
                    }),
            )
            .fill(if *is_master_deck {
                Color32::from_rgb(255, 145, 0)
            } else {
                Color32::from_rgb(26, 30, 38)
            });
            if ui.add(mst_btn).clicked() {
                *is_master_deck = true;
            }

            let q_btn = egui::Button::new(
                egui::RichText::new("Q")
                    .strong()
                    .size(8.5)
                    .color(if deck.quantize {
                        Color32::BLACK
                    } else {
                        Color32::GRAY
                    }),
            )
            .fill(if deck.quantize {
                Color32::from_rgb(255, 65, 65)
            } else {
                Color32::from_rgb(26, 30, 38)
            });
            if ui.add(q_btn).clicked() {
                deck.quantize = !deck.quantize;
            }

            let slip_btn = egui::Button::new(
                egui::RichText::new("SLIP")
                    .strong()
                    .size(8.5)
                    .color(if deck.slip_mode {
                        Color32::BLACK
                    } else {
                        Color32::GRAY
                    }),
            )
            .fill(if deck.slip_mode {
                Color32::from_rgb(255, 193, 7)
            } else {
                Color32::from_rgb(26, 30, 38)
            });
            if ui.add(slip_btn).clicked() {
                deck.slip_mode = !deck.slip_mode;
                deck.slip_position = deck.position;
            }

            let mt_btn = egui::Button::new(
                egui::RichText::new("MT")
                    .strong()
                    .size(8.5)
                    .color(if deck.master_tempo {
                        Color32::BLACK
                    } else {
                        Color32::GRAY
                    }),
            )
            .fill(if deck.master_tempo {
                Color32::from_rgb(255, 82, 82)
            } else {
                Color32::from_rgb(26, 30, 38)
            });
            if ui.add(mt_btn).clicked() {
                deck.master_tempo = !deck.master_tempo;
            }

            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new("SYNC")
                            .strong()
                            .size(8.5)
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
                    *changed = true;
                }
            }
        });

        // Overview Stripe Waveform (Needle Search Bar at bottom of LCD)
        let (ov_rect, ov_resp) =
            ui.allocate_exact_size(Vec2::new(inner.width(), 16.0), Sense::click_and_drag());
        let ovp = ui.painter_at(ov_rect);
        ovp.rect_filled(ov_rect, 2.0, Color32::from_rgb(14, 17, 22));
        if let Some(track) = &deck.track {
            let total_len = track.samples.len().max(1) as f64;
            let bands = &track.waveform_rgb;
            if !bands.is_empty() {
                let bar_w = ov_rect.width() / bands.len() as f32;
                for (i, &band) in bands.iter().enumerate() {
                    let peak = band[0].max(band[1]).max(band[2]);
                    let h = (peak * ov_rect.height() * 0.9).max(1.0);
                    let x = ov_rect.left() + i as f32 * bar_w;
                    ovp.line_segment(
                        [Pos2::new(x, ov_rect.bottom()), Pos2::new(x, ov_rect.bottom() - h)],
                        Stroke::new((bar_w * 0.85).max(1.0), rekordbox_rgb_color(band)),
                    );
                }
            }
            for (idx, hc) in deck.hot_cues.iter().enumerate() {
                if let Some(pos) = hc {
                    let hx = ov_rect.left() + (*pos / total_len) as f32 * ov_rect.width();
                    ovp.line_segment(
                        [Pos2::new(hx, ov_rect.top()), Pos2::new(hx, ov_rect.bottom())],
                        Stroke::new(1.5, HOT_CUE_COLORS[idx]),
                    );
                }
            }
            let px = ov_rect.left() + progress * ov_rect.width();
            ovp.line_segment(
                [Pos2::new(px, ov_rect.top()), Pos2::new(px, ov_rect.bottom())],
                Stroke::new(2.0, Color32::WHITE),
            );
            if ov_resp.clicked() || ov_resp.dragged() {
                if let Some(pos) = ov_resp.interact_pointer_pos() {
                    let ratio = ((pos.x - ov_rect.left()) / ov_rect.width()).clamp(0.0, 1.0) as f64;
                    deck.position = ratio * track.samples.len() as f64;
                    deck.slip_position = deck.position;
                }
            }
        }
        let _ = deck_badge;
    });
}

fn render_cdj3000_jog_wheel(
    ui: &mut egui::Ui,
    wheel_rect: Rect,
    player_label: &str,
    accent: Color32,
    deck: &mut DeckState,
    last_jog_angle: &mut Option<f32>,
    dt: f32,
) {
    let jog_size = wheel_rect.width();
    let jog_resp = ui.interact(
        wheel_rect,
        ui.id().with(player_label).with("jog_wheel_v2"),
        Sense::click_and_drag(),
    );
    let center = wheel_rect.center();
    let outer_r = jog_size * 0.49;
    let top_platter_r = outer_r * 0.77;
    let lcd_r = outer_r * 0.43;

    if jog_resp.is_pointer_button_down_on() && deck.track.is_some() {
        if let Some(pos) = jog_resp.interact_pointer_pos() {
            let v = pos - center;
            let dist = v.length();
            let cur_angle = v.y.atan2(v.x);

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
                        deck.is_scratching = false;
                        let bend_input = (d_angle / dt) * 0.035 + jog_resp.drag_delta().x * 0.004;
                        deck.pitch_bend = bend_input.clamp(-0.14, 0.14);
                    }
                }
            } else if deck.jog_touch_zone == JogTouchZone::TopPlatter && deck.vinyl_mode {
                deck.is_scratching = true;
                deck.scratch_velocity = 0.0;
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

    let p = ui.painter();
    let angle = deck.platter_visual_angle;

    // 1. Heavy Brushed Outer Ring + 32 Knurled Grip Notches
    p.circle_filled(center, outer_r, Color32::from_rgb(13, 14, 17));
    let outer_col = if deck.jog_touch_zone == JogTouchZone::OuterRing {
        Color32::from_rgb(255, 193, 7)
    } else {
        Color32::from_rgb(66, 70, 78)
    };
    p.circle_stroke(center, outer_r, Stroke::new(2.5, outer_col));

    for i in 0..32 {
        let a = angle + (i as f32 / 32.0) * TAU;
        let p0 = Pos2::new(
            center.x + a.cos() * (outer_r * 0.80),
            center.y + a.sin() * (outer_r * 0.80),
        );
        let p1 = Pos2::new(
            center.x + a.cos() * (outer_r * 0.96),
            center.y + a.sin() * (outer_r * 0.96),
        );
        p.line_segment([p0, p1], Stroke::new(2.0, Color32::from_rgb(42, 45, 52)));
    }

    // 2. Capacitive Top Vinyl Platter + Grooves + Illuminated LED Ring
    p.circle_filled(center, top_platter_r, Color32::from_rgb(21, 23, 28));
    for g in [0.88, 0.78, 0.68] {
        p.circle_stroke(
            center,
            top_platter_r * g,
            Stroke::new(0.8, Color32::from_rgb(32, 35, 42)),
        );
    }

    let led_ring_col = if deck.jog_touch_zone == JogTouchZone::TopPlatter {
        Color32::WHITE
    } else {
        accent
    };
    p.circle_stroke(center, top_platter_r, Stroke::new(2.6, led_ring_col));

    // Rotating white platter index line
    let m0 = Pos2::new(
        center.x + angle.cos() * (lcd_r + 3.0),
        center.y + angle.sin() * (lcd_r + 3.0),
    );
    let m1 = Pos2::new(
        center.x + angle.cos() * (top_platter_r * 0.90),
        center.y + angle.sin() * (top_platter_r * 0.90),
    );
    p.line_segment([m0, m1], Stroke::new(3.2, Color32::WHITE));

    // Orange Cue position marker
    if let Some(track) = &deck.track {
        let cue_secs = deck.cue_position / track.sample_rate as f64;
        let cue_ang = (cue_secs as f32 * 0.5555 * TAU).rem_euclid(TAU);
        let c0 = Pos2::new(
            center.x + cue_ang.cos() * (lcd_r + 3.0),
            center.y + cue_ang.sin() * (lcd_r + 3.0),
        );
        let c1 = Pos2::new(
            center.x + cue_ang.cos() * (top_platter_r * 0.75),
            center.y + cue_ang.sin() * (top_platter_r * 0.75),
        );
        p.line_segment(
            [c0, c1],
            Stroke::new(2.2, Color32::from_rgb(255, 167, 38)),
        );
    }

    // 3. Circular On-Jog HD LCD Center Display
    p.circle_filled(center, lcd_r, Color32::from_rgb(7, 9, 12));
    p.circle_stroke(center, lcd_r, Stroke::new(1.6, Color32::from_rgb(62, 68, 80)));

    // Rotating virtual slipmat arc inside LCD
    for s in 0..10 {
        let a0 = angle + (s as f32 / 10.0) * (PI * 0.75);
        let a1 = angle + ((s + 1) as f32 / 10.0) * (PI * 0.75);
        p.line_segment(
            [
                Pos2::new(
                    center.x + a0.cos() * (lcd_r * 0.85),
                    center.y + a0.sin() * (lcd_r * 0.85),
                ),
                Pos2::new(
                    center.x + a1.cos() * (lcd_r * 0.85),
                    center.y + a1.sin() * (lcd_r * 0.85),
                ),
            ],
            Stroke::new(2.4, accent),
        );
    }

    p.text(
        Pos2::new(center.x, center.y - 11.0),
        egui::Align2::CENTER_CENTER,
        format!("{:.2}", deck.effective_bpm()),
        egui::FontId::monospace(14.5),
        Color32::WHITE,
    );
    p.text(
        Pos2::new(center.x, center.y + 4.0),
        egui::Align2::CENTER_CENTER,
        format!("{:+.2}%", (deck.speed + deck.pitch_bend - 1.0) * 100.0),
        egui::FontId::monospace(10.0),
        accent,
    );
    p.text(
        Pos2::new(center.x, center.y + 17.0),
        egui::Align2::CENTER_CENTER,
        format!(
            "{} {}",
            if deck.vinyl_mode { "VINYL" } else { "CDJ" },
            if deck.master_tempo { "MT" } else { "" }
        ),
        egui::FontId::monospace(8.5),
        Color32::from_rgb(255, 110, 110),
    );
}

#[allow(clippy::too_many_arguments)]
fn render_djm_a10_unit(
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
    let full_rect = ui.available_rect_before_wrap();
    let total_w = full_rect.width();
    let total_h = full_rect.height();

    // Header strip (18px)
    let hdr_h = 18.0;
    let hdr_rect = Rect::from_min_size(full_rect.min, Vec2::new(total_w, hdr_h));
    ui.allocate_ui_at_rect(hdr_rect, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("DJM-A10")
                    .strong()
                    .size(11.0)
                    .color(Color32::from_rgb(235, 180, 75)),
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
    });

    // Bottom Crossfader + B2B Booth Chat Bay (68px)
    let bot_h = 68.0;
    let bot_rect = Rect::from_min_size(
        Pos2::new(full_rect.left(), full_rect.bottom() - bot_h),
        Vec2::new(total_w, bot_h),
    );

    // Main 4-Column Mixer Strip Area:
    // [Col 1: Sound Color FX & Phones] | [Col 2: CH 1] | [Col 3: CH 2] | [Col 4: Master & Beat FX]
    let strips_top = hdr_rect.bottom() + 3.0;
    let strips_h = (bot_rect.top() - strips_top - 4.0).max(240.0);
    let strips_rect = Rect::from_min_size(Pos2::new(full_rect.left(), strips_top), Vec2::new(total_w, strips_h));

    let gap = 3.0;
    let c1_w = (total_w * 0.21).clamp(84.0, 102.0);
    let ch_w = (total_w * 0.195).clamp(78.0, 94.0);
    let c4_w = (total_w - c1_w - ch_w * 2.0 - gap * 3.0).max(145.0);

    let r_cfx = Rect::from_min_size(strips_rect.min, Vec2::new(c1_w, strips_h));
    let r_ch1 = Rect::from_min_size(
        Pos2::new(r_cfx.right() + gap, strips_top),
        Vec2::new(ch_w, strips_h),
    );
    let r_ch2 = Rect::from_min_size(
        Pos2::new(r_ch1.right() + gap, strips_top),
        Vec2::new(ch_w, strips_h),
    );
    let r_mst = Rect::from_min_size(
        Pos2::new(r_ch2.right() + gap, strips_top),
        Vec2::new(c4_w, strips_h),
    );

    let p = ui.painter();
    for r in [r_cfx, r_ch1, r_ch2, r_mst] {
        p.rect_filled(r, 3.0, Color32::from_rgb(18, 19, 22));
        p.rect_stroke(r, 3.0, Stroke::new(0.8, Color32::from_rgb(45, 44, 48)));
    }

    // === COL 1: SOUND COLOR FX & HEADPHONES ===
    ui.allocate_ui_at_rect(r_cfx.shrink(3.0), |ui| {
        ui.set_clip_rect(r_cfx);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(
                egui::RichText::new("COLOR FX")
                    .size(8.0)
                    .strong()
                    .color(Color32::from_rgb(0, 229, 255)),
            );
            for fx in ColorFxType::ALL {
                let active = mixer.color_fx_type == fx;
                let btn = egui::Button::new(
                    egui::RichText::new(fx.label())
                        .size(7.8)
                        .strong()
                        .color(if active { Color32::BLACK } else { Color32::LIGHT_GRAY }),
                )
                .fill(if active {
                    Color32::from_rgb(0, 229, 255)
                } else {
                    Color32::from_rgb(30, 32, 38)
                })
                .min_size(Vec2::new(c1_w - 10.0, 15.0));
                if ui.add(btn).clicked() {
                    mixer.color_fx_type = fx;
                }
            }

            ui.add_space(2.0);
            render_rotary_knob(
                ui,
                "PARAM",
                &mut mixer.color_fx_param,
                0.0..=1.0,
                0.5,
                Color32::from_rgb(0, 229, 255),
                23.0,
            );

            ui.separator();
            ui.label(
                egui::RichText::new("PHONES")
                    .size(8.0)
                    .strong()
                    .color(Color32::from_rgb(200, 192, 180)),
            );
            render_rotary_knob(
                ui,
                "MIX",
                &mut mixer.headphone_mix,
                0.0..=1.0,
                0.5,
                Color32::from_rgb(255, 193, 7),
                22.0,
            );
            render_rotary_knob(
                ui,
                "LEVEL",
                &mut mixer.headphone_level,
                0.0..=1.5,
                1.0,
                Color32::from_rgb(255, 193, 7),
                22.0,
            );
        });
    });

    // === COL 2: CHANNEL 1 (SINGLE-COLUMN VERTICAL STACK) ===
    ui.allocate_ui_at_rect(r_ch1.shrink(3.0), |ui| {
        ui.set_clip_rect(r_ch1);
        render_djm_a10_single_column_channel(
            ui,
            "1",
            Color32::from_rgb(0, 212, 255),
            &mut mixer.deck_a,
            &mut mixer.cue_a,
            mixer.four_band_mode,
        );
    });

    // === COL 3: CHANNEL 2 (SINGLE-COLUMN VERTICAL STACK) ===
    ui.allocate_ui_at_rect(r_ch2.shrink(3.0), |ui| {
        ui.set_clip_rect(r_ch2);
        render_djm_a10_single_column_channel(
            ui,
            "2",
            Color32::from_rgb(255, 82, 82),
            &mut mixer.deck_b,
            &mut mixer.cue_b,
            mixer.four_band_mode,
        );
    });

    // === COL 4: MASTER LEVEL + 3-BAND ISOLATOR + BEAT FX OLED + X-PAD ===
    ui.allocate_ui_at_rect(r_mst.shrink(4.0), |ui| {
        ui.set_clip_rect(r_mst);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;

            ui.label(
                egui::RichText::new("MASTER / ISOLATOR")
                    .size(8.0)
                    .strong()
                    .color(Color32::from_rgb(235, 180, 75)),
            );

            ui.horizontal(|ui| {
                render_rotary_knob(
                    ui,
                    "LOW",
                    &mut mixer.master_iso_low,
                    0.0..=1.6,
                    1.0,
                    Color32::from_rgb(255, 193, 7),
                    20.0,
                );
                render_rotary_knob(
                    ui,
                    "MID",
                    &mut mixer.master_iso_mid,
                    0.0..=1.6,
                    1.0,
                    Color32::from_rgb(255, 193, 7),
                    20.0,
                );
                render_rotary_knob(
                    ui,
                    "HIGH",
                    &mut mixer.master_iso_hi,
                    0.0..=1.6,
                    1.0,
                    Color32::from_rgb(255, 193, 7),
                    20.0,
                );
                draw_led_meter(ui, mixer.master_peak_l, 6.5, 34.0);
                draw_led_meter(ui, mixer.master_peak_r, 6.5, 34.0);
            });

            // Beat FX OLED Screen (like BJM-A10 / DJM-V10)
            let oled_w = (c4_w - 10.0).max(110.0);
            let (oled_rect, _) = ui.allocate_exact_size(Vec2::new(oled_w, 34.0), Sense::hover());
            let op = ui.painter();
            op.rect_filled(oled_rect, 3.0, Color32::from_rgb(6, 8, 12));
            op.rect_stroke(oled_rect, 3.0, Stroke::new(1.0, Color32::from_rgb(65, 70, 82)));
            op.text(
                Pos2::new(oled_rect.left() + 6.0, oled_rect.top() + 9.0),
                egui::Align2::LEFT_CENTER,
                mixer.beat_fx.fx_type.label(),
                egui::FontId::monospace(10.5),
                Color32::from_rgb(255, 193, 7),
            );
            op.text(
                Pos2::new(oled_rect.right() - 6.0, oled_rect.top() + 9.0),
                egui::Align2::RIGHT_CENTER,
                format!("CH:{}", mixer.beat_fx.target.label()),
                egui::FontId::monospace(9.0),
                Color32::from_rgb(0, 229, 255),
            );
            op.text(
                Pos2::new(oled_rect.left() + 6.0, oled_rect.bottom() - 9.0),
                egui::Align2::LEFT_CENTER,
                format!("BEAT: {:.3}", mixer.beat_fx.beat_div),
                egui::FontId::monospace(9.0),
                Color32::WHITE,
            );
            op.text(
                Pos2::new(oled_rect.right() - 6.0, oled_rect.bottom() - 9.0),
                egui::Align2::RIGHT_CENTER,
                format!("LVL:{}%", (mixer.beat_fx.depth * 100.0).round() as u32),
                egui::FontId::monospace(9.0),
                Color32::LIGHT_GRAY,
            );

            // Interactive X-PAD Touch Strip
            ui.label(
                egui::RichText::new("X-PAD")
                    .size(7.5)
                    .strong()
                    .color(Color32::GRAY),
            );
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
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
                            .size(7.8)
                            .color(if active { Color32::BLACK } else { Color32::LIGHT_GRAY }),
                    )
                    .fill(if active {
                        Color32::from_rgb(0, 212, 255)
                    } else {
                        Color32::from_rgb(28, 30, 36)
                    });
                    let resp = ui.add(btn);
                    if resp.clicked() || (resp.hovered() && ui.input(|i| i.pointer.primary_down())) {
                        mixer.beat_fx.beat_div = div;
                    }
                }
            });

            // FX Frequency Isolator (LOW / MID / HI)
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for (lbl, flag) in [
                    ("LOW", &mut mixer.beat_fx.freq_low),
                    ("MID", &mut mixer.beat_fx.freq_mid),
                    ("HI", &mut mixer.beat_fx.freq_hi),
                ] {
                    let btn = egui::Button::new(
                        egui::RichText::new(lbl)
                            .size(7.8)
                            .strong()
                            .color(if *flag { Color32::BLACK } else { Color32::GRAY }),
                    )
                    .fill(if *flag {
                        Color32::from_rgb(0, 229, 255)
                    } else {
                        Color32::from_rgb(26, 28, 34)
                    });
                    if ui.add(btn).clicked() {
                        *flag = !*flag;
                    }
                }
            });

            // Beat FX Selector + Channel Assign
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if ui.small_button("FX ▸").clicked() {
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
                                    .size(7.8)
                                    .color(if active { Color32::BLACK } else { Color32::GRAY }),
                            )
                            .fill(if active {
                                Color32::from_rgb(255, 167, 38)
                            } else {
                                Color32::from_rgb(28, 30, 36)
                            }),
                        )
                        .clicked()
                    {
                        mixer.beat_fx.target = target;
                    }
                }
            });

            // Level/Depth Knob + TAP + Big Flashing BEAT FX ON/OFF Button
            ui.horizontal(|ui| {
                render_rotary_knob(
                    ui,
                    "DEPTH",
                    &mut mixer.beat_fx.depth,
                    0.0..=1.0,
                    0.5,
                    Color32::from_rgb(255, 193, 7),
                    24.0,
                );
                if ui.small_button("TAP").clicked() {
                    let now = Instant::now();
                    if let Some(&last) = tap_times_fx.last() {
                        if now.duration_since(last).as_secs_f32() > 2.0 {
                            tap_times_fx.clear();
                        }
                    }
                    tap_times_fx.push(now);
                }
                let on_btn = egui::Button::new(
                    egui::RichText::new(if mixer.beat_fx.enabled { "FX ON" } else { "FX OFF" })
                        .strong()
                        .size(9.5)
                        .color(if mixer.beat_fx.enabled {
                            Color32::BLACK
                        } else {
                            Color32::WHITE
                        }),
                )
                .fill(if mixer.beat_fx.enabled {
                    Color32::from_rgb(255, 215, 0)
                } else {
                    Color32::from_rgb(42, 44, 52)
                })
                .min_size(Vec2::new(54.0, 26.0));
                if ui.add(on_btn).clicked() {
                    mixer.beat_fx.enabled = !mixer.beat_fx.enabled;
                }
            });
        });
    });

    // === BOTTOM BAY: HARDWARE CROSSFADER + B2B BOOTH SYNC/CHAT ===
    ui.allocate_ui_at_rect(bot_rect, |ui| {
        ui.set_clip_rect(bot_rect);
        ui.vertical_centered(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("1")
                        .color(Color32::from_rgb(0, 212, 255))
                        .strong()
                        .size(10.5),
                );
                let xf_w = (total_w - 68.0).max(120.0);
                render_hardware_h_crossfader(ui, &mut mixer.crossfader, xf_w, 22.0);
                ui.label(
                    egui::RichText::new("2")
                        .color(Color32::from_rgb(255, 82, 82))
                        .strong()
                        .size(10.5),
                );
                if ui.small_button("CTR").clicked() {
                    mixer.crossfader = 0.0;
                }
            });

            ui.horizontal(|ui| {
                let (dot, col) = if partner.is_playing {
                    ("● LIVE", Color32::from_rgb(0, 230, 118))
                } else {
                    ("○ B2B", Color32::GRAY)
                };
                ui.label(egui::RichText::new(dot).color(col).strong().size(8.5));
                ui.label(
                    egui::RichText::new(format!("{} ({:.1})", partner.name, partner.bpm))
                        .size(8.5)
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
                        .desired_width((total_w - 46.0).max(80.0))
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
        });
    });
}

fn draw_led_meter(ui: &mut egui::Ui, peak: f32, w: f32, h: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 2.0, Color32::from_rgb(8, 9, 12));
    let segs = 14;
    let seg_h = (h / segs as f32) - 1.0;
    let active_segs = (peak.clamp(0.0, 1.0) * segs as f32).round() as usize;
    for s in 0..segs {
        let y = rect.bottom() - (s + 1) as f32 * (seg_h + 1.0);
        let col = if s >= active_segs {
            Color32::from_rgb(24, 26, 32)
        } else if s >= 11 {
            Color32::from_rgb(255, 50, 50)
        } else if s >= 8 {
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

fn render_djm_a10_single_column_channel(
    ui: &mut egui::Ui,
    ch_num: &str,
    accent: Color32,
    deck: &mut DeckState,
    cue_active: &mut bool,
    four_band_mode: bool,
) {
    ui.vertical_centered(|ui| {
        ui.spacing_mut().item_spacing.y = 1.5;
        ui.label(
            egui::RichText::new(format!("CH {ch_num}"))
                .strong()
                .size(10.5)
                .color(accent),
        );

        let k_sz = 20.0;
        render_rotary_knob(ui, "TRIM", &mut deck.trim, 0.2..=1.8, 1.0, accent, k_sz);
        render_rotary_knob(ui, "HI", &mut deck.eq_high, 0.0..=2.0, 1.0, accent, k_sz);
        if four_band_mode {
            render_rotary_knob(ui, "HI-MID", &mut deck.eq_hi_mid, 0.0..=2.0, 1.0, accent, k_sz);
        }
        let mid_lbl = if four_band_mode { "LO-MID" } else { "MID" };
        render_rotary_knob(ui, mid_lbl, &mut deck.eq_low_mid, 0.0..=2.0, 1.0, accent, k_sz);
        render_rotary_knob(ui, "LOW", &mut deck.eq_low, 0.0..=2.0, 1.0, accent, k_sz);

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
            21.0,
        );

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
            Color32::from_rgb(30, 32, 38)
        })
        .min_size(Vec2::new(48.0, 16.0));
        if ui.add(cue_btn).clicked() {
            *cue_active = !*cue_active;
        }

        // Hardware Channel Fader + 14-Segment Peak LED Meter
        let fader_h = (ui.available_height() - 4.0).clamp(48.0, 115.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            render_hardware_v_fader(
                ui,
                &mut deck.volume,
                0.0..=1.0,
                0.85,
                32.0,
                fader_h,
                accent,
                false,
            );
            draw_led_meter(ui, deck.channel_peak, 7.0, fader_h);
        });
    });
}