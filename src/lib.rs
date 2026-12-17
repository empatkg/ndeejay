pub mod audio;
pub mod net;

use audio::{
    decode_audio_file, AudioEngine, BeatFxType, ColorFxType, CrossfaderCurve, DeckState, FxTarget,
    JogTouchZone,
};
use eframe::egui::{self, Color32, Id, Key, PointerButton, Pos2, Rect, Sense, Stroke, Vec2};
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

const MONITOR_ZOOMS: [f64; 4] = [4.0, 6.0, 8.0, 12.0];

#[derive(Clone)]
struct BrowserEntry {
    path: PathBuf,
    title: String,
    title_lower: String,
    ext: String,
    size_label: String,
}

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

    show_monitor_wave: bool,
    monitor_zoom_idx: usize,

    show_browser: bool,
    browser_dir: String,
    browser_entries: Vec<BrowserEntry>,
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
                    "PRO DJ LINK READY — Top Platter: Scratch | Outer Ring: Pitch Bend | Monitor Wave: Drag untuk Beatalign / Shift+Drag untuk Geser Grid"
                        .to_string(),
                bpm_range_idx: 0,
                tap_times_a: Vec::new(),
                tap_times_b: Vec::new(),
                tap_times_fx: Vec::new(),
                del_cue_a: false,
                del_cue_b: false,
                last_jog_angle_a: None,
                last_jog_angle_b: None,
                show_monitor_wave: true,
                monitor_zoom_idx: 2, // 8s default window
                show_browser: true,
                browser_dir: default_dir,
                browser_entries: Vec::new(),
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
                show_monitor_wave: true,
                monitor_zoom_idx: 2,
                show_browser: true,
                browser_dir: default_dir,
                browser_entries: Vec::new(),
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
        let mut found: Vec<PathBuf> = Vec::new();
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

        self.browser_entries = found
            .into_iter()
            .map(|path| {
                let title = path
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .unwrap_or("Unknown")
                    .to_string();
                let title_lower = title.to_lowercase();
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("AUD")
                    .to_uppercase();
                let size_label = std::fs::metadata(&path)
                    .map(|m| {
                        let mb = m.len() as f64 / (1024.0 * 1024.0);
                        format!("{mb:.1} MB")
                    })
                    .unwrap_or_else(|_| "-".to_string());
                BrowserEntry {
                    path,
                    title,
                    title_lower,
                    ext,
                    size_label,
                }
            })
            .collect();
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
                    self.status_msg = format!(
                        "B2B LIVE! Terhubung ke Room {}",
                        self.room_code.to_uppercase()
                    );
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

// =========================================================================
// PRECISION EXACT-RECT HARDWARE WIDGETS (ZERO LAYOUT OVERFLOW / CLIPPING)
// =========================================================================

fn brighten(col: Color32, delta: i16) -> Color32 {
    Color32::from_rgba_unmultiplied(
        (col.r() as i16 + delta).clamp(0, 255) as u8,
        (col.g() as i16 + delta).clamp(0, 255) as u8,
        (col.b() as i16 + delta).clamp(0, 255) as u8,
        col.a(),
    )
}

fn draw_chassis_panel(ui: &egui::Ui, rect: Rect, trim_col: Color32) {
    let p = ui.painter();
    p.rect_filled(rect, 6.0, Color32::from_rgb(24, 22, 21));
    let rail_w = 5.0;
    p.rect_filled(
        Rect::from_min_size(rect.min, Vec2::new(rail_w, rect.height())),
        3.0,
        Color32::from_rgb(76, 51, 33),
    );
    p.rect_filled(
        Rect::from_min_size(
            Pos2::new(rect.right() - rail_w, rect.top()),
            Vec2::new(rail_w, rect.height()),
        ),
        3.0,
        Color32::from_rgb(76, 51, 33),
    );
    p.rect_stroke(rect, 6.0, Stroke::new(1.3_f32, trim_col));
}

#[allow(clippy::too_many_arguments)]
fn draw_hw_button_at(
    ui: &mut egui::Ui,
    rect: Rect,
    id: Id,
    label: &str,
    bg: Color32,
    fg: Color32,
    border: Color32,
    font_size: f32,
) -> egui::Response {
    let resp = ui.interact(rect, id, Sense::click());
    let fill = if resp.is_pointer_button_down_on() {
        brighten(bg, -18)
    } else if resp.hovered() {
        brighten(bg, 18)
    } else {
        bg
    };
    let p = ui.painter();
    p.rect_filled(rect, 3.0, fill);
    p.rect_stroke(rect, 3.0, Stroke::new(1.0_f32, border));
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(font_size),
        fg,
    );
    resp
}

#[allow(clippy::too_many_arguments)]
fn render_rotary_knob_at(
    ui: &mut egui::Ui,
    rect: Rect,
    id: Id,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default_val: f32,
    accent: Color32,
) -> bool {
    let mut changed = false;
    let min_v = *range.start();
    let max_v = *range.end();

    let resp = ui.interact(rect, id, Sense::click_and_drag());
    if resp.dragged() {
        let delta = -resp.drag_delta().y + resp.drag_delta().x * 0.4;
        let span = max_v - min_v;
        *value = (*value + (delta / 95.0) * span).clamp(min_v, max_v);
        changed = true;
    }
    let dbl = resp.double_clicked()
        || (resp.hovered() && ui.input(|i| i.pointer.button_double_clicked(PointerButton::Primary)));
    if dbl {
        *value = default_val;
        changed = true;
    }

    let label_h = if label.is_empty() { 0.0 } else { 11.0 };
    let dial_h = (rect.height() - label_h).max(12.0);
    let diameter = rect.width().min(dial_h).max(12.0);
    let r = diameter * 0.40;
    let center = Pos2::new(rect.center().x, rect.top() + dial_h * 0.52);

    let norm = ((*value - min_v) / (max_v - min_v).max(0.0001)).clamp(0.0, 1.0);
    let start_ang = -PI * 0.75 - PI * 0.5;
    let end_ang = PI * 0.75 - PI * 0.5;
    let cur_ang = start_ang + norm * (end_ang - start_ang);

    let p = ui.painter();

    for t in 0..=10 {
        let ta = start_ang + (t as f32 / 10.0) * (end_ang - start_ang);
        let t_r = r + 3.0;
        let is_major = t == 0 || t == 5 || t == 10;
        let dot_col = if t == 5 && (default_val - (min_v + max_v) * 0.5).abs() < 0.05 {
            accent
        } else if is_major {
            Color32::from_rgb(165, 160, 152)
        } else {
            Color32::from_rgb(76, 74, 72)
        };
        p.circle_filled(
            Pos2::new(center.x + ta.cos() * t_r, center.y + ta.sin() * t_r),
            if is_major { 1.15 } else { 0.85 },
            dot_col,
        );
    }

    let def_norm = ((default_val - min_v) / (max_v - min_v).max(0.0001)).clamp(0.0, 1.0);
    let a_from = start_ang + def_norm.min(norm) * (end_ang - start_ang);
    let a_to = start_ang + def_norm.max(norm) * (end_ang - start_ang);
    if (a_to - a_from).abs() > 0.02 {
        let steps = 16;
        for s in 0..steps {
            let t0 = a_from + (s as f32 / steps as f32) * (a_to - a_from);
            let t1 = a_from + ((s + 1) as f32 / steps as f32) * (a_to - a_from);
            p.line_segment(
                [
                    Pos2::new(center.x + t0.cos() * (r + 1.4), center.y + t0.sin() * (r + 1.4)),
                    Pos2::new(center.x + t1.cos() * (r + 1.4), center.y + t1.sin() * (r + 1.4)),
                ],
                Stroke::new(2.0_f32, accent),
            );
        }
    }

    p.circle_filled(center, r, Color32::from_rgb(12, 13, 16));
    let cap_col = if resp.hovered() || resp.dragged() {
        Color32::from_rgb(48, 50, 58)
    } else {
        Color32::from_rgb(35, 37, 43)
    };
    p.circle_filled(center, r * 0.84, cap_col);
    p.circle_stroke(
        center,
        r * 0.84,
        Stroke::new(1.1_f32, Color32::from_rgb(92, 95, 106)),
    );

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
                center.x + cur_ang.cos() * (r * 0.82),
                center.y + cur_ang.sin() * (r * 0.82),
            ),
        ],
        Stroke::new(2.0_f32, notch_col),
    );

    if !label.is_empty() {
        let font_sz = (rect.height() * 0.20).clamp(7.2, 8.8);
        p.text(
            Pos2::new(rect.center().x, rect.bottom() - 5.0),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(font_sz),
            Color32::from_rgb(208, 201, 190),
        );
    }

    changed
}

#[allow(clippy::too_many_arguments)]
fn render_hardware_v_fader_at(
    ui: &mut egui::Ui,
    rect: Rect,
    id: Id,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    default_val: f32,
    accent: Color32,
    center_detent: bool,
    show_db_ticks: bool,
) -> bool {
    let mut changed = false;
    let min_v = *range.start();
    let max_v = *range.end();
    let resp = ui.interact(rect, id, Sense::click_and_drag());

    let pad_y = 12.0;
    let track_top = rect.top() + pad_y;
    let track_bot = rect.bottom() - pad_y;
    let track_h = (track_bot - track_top).max(16.0);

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

    for t in 0..=10 {
        let ty = track_top + (t as f32 / 10.0) * track_h;
        let is_mid = t == 5;
        let tick_w = if is_mid {
            rect.width() * 0.42
        } else {
            rect.width() * 0.28
        };
        let col = if is_mid && center_detent {
            accent
        } else {
            Color32::from_rgb(92, 90, 86)
        };
        p.line_segment(
            [Pos2::new(cx - tick_w, ty), Pos2::new(cx + tick_w, ty)],
            Stroke::new(if is_mid { 1.3_f32 } else { 0.8_f32 }, col),
        );
    }

    if show_db_ticks {
        for (idx, txt) in [(0, "10"), (2, "7"), (5, "5"), (8, "2"), (10, "0")] {
            let ty = track_top + (idx as f32 / 10.0) * track_h;
            p.text(
                Pos2::new(rect.left() + 2.0, ty),
                egui::Align2::LEFT_CENTER,
                txt,
                egui::FontId::monospace(6.5),
                Color32::from_rgb(130, 126, 120),
            );
        }
    }

    p.rect_filled(
        Rect::from_center_size(Pos2::new(cx, rect.center().y), Vec2::new(4.0, track_h + 6.0)),
        2.0,
        Color32::from_rgb(7, 8, 10),
    );

    let norm = ((*value - min_v) / (max_v - min_v).max(0.0001)).clamp(0.0, 1.0);
    let cap_y = track_bot - norm * track_h;
    let cap_w = (rect.width() * 0.68).clamp(22.0, 38.0);
    let cap_rect = Rect::from_center_size(Pos2::new(cx, cap_y), Vec2::new(cap_w, 16.0));
    p.rect_filled(cap_rect, 2.5, Color32::from_rgb(46, 48, 54));
    p.rect_stroke(
        cap_rect,
        2.5,
        Stroke::new(1.1_f32, Color32::from_rgb(130, 134, 144)),
    );
    p.line_segment(
        [
            Pos2::new(cap_rect.left() + 2.0, cap_y),
            Pos2::new(cap_rect.right() - 2.0, cap_y),
        ],
        Stroke::new(
            2.0_f32,
            if center_detent && (norm - 0.5).abs() < 0.02 {
                accent
            } else {
                Color32::WHITE
            },
        ),
    );

    changed
}

fn render_hardware_h_crossfader_at(
    ui: &mut egui::Ui,
    rect: Rect,
    id: Id,
    value: &mut f32,
) -> bool {
    let mut changed = false;
    let resp = ui.interact(rect, id, Sense::click_and_drag());
    let pad_x = 12.0;
    let left_x = rect.left() + pad_x;
    let right_x = rect.right() - pad_x;
    let span_w = (right_x - left_x).max(12.0);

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
        let th = if t == 4 {
            rect.height() * 0.42
        } else {
            rect.height() * 0.25
        };
        p.line_segment(
            [Pos2::new(tx, cy - th), Pos2::new(tx, cy + th)],
            Stroke::new(1.0_f32, Color32::from_rgb(102, 98, 92)),
        );
    }

    p.rect_filled(
        Rect::from_center_size(Pos2::new(rect.center().x, cy), Vec2::new(span_w + 4.0, 4.0)),
        2.0,
        Color32::from_rgb(7, 8, 10),
    );

    let norm = ((*value + 1.0) * 0.5).clamp(0.0, 1.0);
    let cap_x = left_x + norm * span_w;
    let cap_rect =
        Rect::from_center_size(Pos2::new(cap_x, cy), Vec2::new(16.0, rect.height() * 0.86));
    p.rect_filled(cap_rect, 2.5, Color32::from_rgb(48, 50, 56));
    p.rect_stroke(
        cap_rect,
        2.5,
        Stroke::new(1.1_f32, Color32::from_rgb(138, 142, 152)),
    );
    p.line_segment(
        [
            Pos2::new(cap_x, cap_rect.top() + 2.0),
            Pos2::new(cap_x, cap_rect.bottom() - 2.0),
        ],
        Stroke::new(2.0_f32, Color32::WHITE),
    );

    changed
}

fn draw_led_meter_at(ui: &egui::Ui, rect: Rect, peak: f32, segs: usize) {
    let p = ui.painter();
    p.rect_filled(rect, 2.0, Color32::from_rgb(8, 9, 12));
    p.rect_stroke(rect, 2.0, Stroke::new(0.6_f32, Color32::from_rgb(40, 42, 48)));
    let pad = 1.5;
    let inner_h = (rect.height() - pad * 2.0).max(4.0);
    let inner_w = (rect.width() - pad * 2.0).max(2.0);
    let step = inner_h / segs as f32;
    let seg_h = (step - 1.2).max(1.5);
    let active_segs = (peak.clamp(0.0, 1.0) * segs as f32).round() as usize;
    for s in 0..segs {
        let y = rect.bottom() - pad - (s + 1) as f32 * step;
        let col = if s >= active_segs {
            Color32::from_rgb(26, 28, 34)
        } else if s >= (segs * 4) / 5 {
            Color32::from_rgb(255, 55, 55)
        } else if s >= (segs * 3) / 5 {
            Color32::from_rgb(255, 193, 7)
        } else {
            Color32::from_rgb(0, 230, 118)
        };
        p.rect_filled(
            Rect::from_min_size(Pos2::new(rect.left() + pad, y), Vec2::new(inner_w, seg_h)),
            0.8,
            col,
        );
    }
}

fn draw_round_transport_btn_at(
    ui: &mut egui::Ui,
    rect: Rect,
    id: Id,
    label: &str,
    ring_col: Color32,
    lit: bool,
) -> bool {
    let resp = ui.interact(rect, id, Sense::click());
    let p = ui.painter();
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.48;

    p.circle_filled(c, r, Color32::from_rgb(12, 13, 16));
    let alpha = if lit || resp.hovered() { 255 } else { 155 };
    let glow = Color32::from_rgba_unmultiplied(ring_col.r(), ring_col.g(), ring_col.b(), alpha);
    p.circle_stroke(
        c,
        r - 2.0,
        Stroke::new(if lit { 3.4_f32 } else { 2.3_f32 }, glow),
    );
    let cap_bg = if resp.is_pointer_button_down_on() {
        Color32::from_rgb(56, 58, 66)
    } else if lit {
        Color32::from_rgb(44, 46, 52)
    } else if resp.hovered() {
        Color32::from_rgb(35, 37, 43)
    } else {
        Color32::from_rgb(26, 28, 33)
    };
    p.circle_filled(c, r - 5.2, cap_bg);
    p.text(
        c,
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional((r * 0.45).clamp(10.0, 14.0)),
        if lit { Color32::WHITE } else { ring_col },
    );
    resp.clicked()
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

/// Fast pixel-aligned RGB waveform renderer (cuts draw calls vs raw per-bin lines
/// so the audio mutex is held for far less time per frame).
fn draw_rgb_waveform_lane(
    wp: &egui::Painter,
    rect: Rect,
    deck: &DeckState,
    window_secs: f64,
    accent: Color32,
    draw_hot_cues: bool,
) {
    wp.rect_filled(rect, 2.0, Color32::from_rgb(6, 8, 12));
    wp.line_segment(
        [
            Pos2::new(rect.left(), rect.center().y),
            Pos2::new(rect.right(), rect.center().y),
        ],
        Stroke::new(0.7_f32, Color32::from_rgb(24, 28, 36)),
    );

    let Some(track) = &deck.track else {
        for g in 1..12 {
            let gx = rect.left() + (g as f32 / 12.0) * rect.width();
            wp.line_segment(
                [Pos2::new(gx, rect.top() + 4.0), Pos2::new(gx, rect.bottom() - 4.0)],
                Stroke::new(0.7_f32, Color32::from_rgb(20, 24, 30)),
            );
        }
        return;
    };

    let pts_per_sec = 200.0_f64;
    let current_sec = deck.position / track.sample_rate as f64;
    let start_sec = current_sec - window_secs * 0.5;
    let mid_y = rect.center().y;
    let max_half_h = rect.height() * 0.45;

    if !track.fine_rgb.is_empty() {
        let col_px = 1.6_f32;
        let num_cols = ((rect.width() / col_px).ceil() as usize).clamp(40, 1100);
        let step_w = rect.width() / num_cols as f32;
        let bins_per_col = (window_secs * pts_per_sec) / num_cols as f64;
        let fine_len = track.fine_rgb.len();

        for c in 0..num_cols {
            let t0 = start_sec + (c as f64 / num_cols as f64) * window_secs;
            if t0 + (bins_per_col / pts_per_sec) < 0.0 {
                continue;
            }
            let b_start = (t0.max(0.0) * pts_per_sec) as usize;
            let b_end = ((t0 * pts_per_sec) + bins_per_col).ceil() as usize;
            if b_start >= fine_len {
                break;
            }
            let b_end = b_end.min(fine_len).max(b_start + 1);

            let mut max_l = 0.0_f32;
            let mut max_m = 0.0_f32;
            let mut max_h = 0.0_f32;
            for b in &track.fine_rgb[b_start..b_end] {
                if b[0] > max_l {
                    max_l = b[0];
                }
                if b[1] > max_m {
                    max_m = b[1];
                }
                if b[2] > max_h {
                    max_h = b[2];
                }
            }
            let peak = max_l.max(max_m).max(max_h);
            let h = (peak * max_half_h).max(0.8);
            let x = rect.left() + (c as f32 + 0.5) * step_w;
            wp.line_segment(
                [Pos2::new(x, mid_y - h), Pos2::new(x, mid_y + h)],
                Stroke::new(step_w.max(1.0_f32), rekordbox_rgb_color([max_l, max_m, max_h])),
            );
        }
    }

    // Active loop shading
    if deck.loop_active && deck.loop_end > deck.loop_start {
        let ls = deck.loop_start / track.sample_rate as f64;
        let le = deck.loop_end / track.sample_rate as f64;
        let x0 = rect.left() + ((ls - start_sec) / window_secs) as f32 * rect.width();
        let x1 = rect.left() + ((le - start_sec) / window_secs) as f32 * rect.width();
        if x1 >= rect.left() && x0 <= rect.right() {
            wp.rect_filled(
                Rect::from_min_max(
                    Pos2::new(x0.max(rect.left()), rect.top()),
                    Pos2::new(x1.min(rect.right()), rect.bottom()),
                ),
                0.0,
                Color32::from_rgba_unmultiplied(255, 193, 7, 50),
            );
        }
    }

    // Beatgrid overlay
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
                Color32::from_rgb(255, 70, 70)
            } else {
                Color32::from_rgba_unmultiplied(255, 255, 255, 115)
            };
            wp.line_segment(
                [Pos2::new(bx, rect.top()), Pos2::new(bx, rect.bottom())],
                Stroke::new(if is_downbeat { 1.6_f32 } else { 0.9_f32 }, col),
            );
            if is_downbeat {
                let bar_num = b.div_euclid(4) + 1;
                wp.text(
                    Pos2::new(bx + 3.0, rect.top() + 7.0),
                    egui::Align2::LEFT_CENTER,
                    format!("{bar_num}"),
                    egui::FontId::monospace(7.5),
                    Color32::from_rgba_unmultiplied(255, 180, 180, 200),
                );
            }
        }
    }

    // Hot cues pinned in view
    if draw_hot_cues {
        for (idx, hc) in deck.hot_cues.iter().enumerate() {
            if let Some(pos) = hc {
                let hs = *pos / track.sample_rate as f64;
                let ratio = ((hs - start_sec) / window_secs) as f32;
                if (0.0..=1.0).contains(&ratio) {
                    let hx = rect.left() + ratio * rect.width();
                    wp.line_segment(
                        [Pos2::new(hx, rect.top()), Pos2::new(hx, rect.bottom())],
                        Stroke::new(1.5_f32, HOT_CUE_COLORS[idx]),
                    );
                }
            }
        }
    }

    // Left accent edge strip
    wp.rect_filled(
        Rect::from_min_size(rect.min, Vec2::new(3.0, rect.height())),
        0.0,
        accent,
    );
}

fn beat_phase_norm(deck: &DeckState) -> Option<f32> {
    let track = deck.track.as_ref()?;
    let bpm = deck.manual_bpm.max(40.0) as f64;
    let beat_sec = 60.0 / bpm;
    let cur_sec = deck.position / track.sample_rate as f64;
    let off_sec = deck.beat_offset_samples / track.sample_rate as f64;
    let phase = ((cur_sec - off_sec) / beat_sec).rem_euclid(1.0);
    Some(phase as f32)
}

#[allow(clippy::too_many_arguments)]
fn render_dual_monitor_waveform(
    ui: &mut egui::Ui,
    rect: Rect,
    deck_a: &mut DeckState,
    deck_b: &mut DeckState,
    zoom_idx: &mut usize,
    dt: f32,
) {
    let window_secs = MONITOR_ZOOMS[*zoom_idx % MONITOR_ZOOMS.len()];
    let p = ui.painter();
    p.rect_filled(rect, 5.0, Color32::from_rgb(13, 15, 19));
    p.rect_stroke(
        rect,
        5.0,
        Stroke::new(1.1_f32, Color32::from_rgb(56, 62, 74)),
    );

    let inner = rect.shrink2(Vec2::new(6.0, 4.0));
    let hdr_h = 18.0;

    // Header row inside Monitor Waveform
    let bpm_a = deck_a.effective_bpm();
    let bpm_b = deck_b.effective_bpm();
    let delta_bpm = bpm_a - bpm_b;
    let phase_err = match (beat_phase_norm(deck_a), beat_phase_norm(deck_b)) {
        (Some(pa), Some(pb)) => {
            let mut d = pa - pb;
            if d > 0.5 {
                d -= 1.0;
            } else if d < -0.5 {
                d += 1.0;
            }
            Some(d)
        }
        _ => None,
    };

    ui.painter().text(
        Pos2::new(inner.left() + 2.0, inner.top() + hdr_h * 0.5),
        egui::Align2::LEFT_CENTER,
        "DUAL MONITOR",
        egui::FontId::monospace(9.0),
        Color32::from_rgb(235, 180, 75),
    );

    let info_txt = format!(
        "D1 {:.1} ({})  |  D2 {:.1} ({})  |  Δ {:+.1} BPM",
        bpm_a,
        deck_a.displayed_key(),
        bpm_b,
        deck_b.displayed_key(),
        delta_bpm
    );
    let info_col = if bpm_a > 0.0 && bpm_b > 0.0 && delta_bpm.abs() < 0.25 {
        Color32::from_rgb(0, 230, 118)
    } else {
        Color32::from_rgb(200, 205, 215)
    };
    ui.painter().text(
        Pos2::new(inner.left() + 94.0, inner.top() + hdr_h * 0.5),
        egui::Align2::LEFT_CENTER,
        info_txt,
        egui::FontId::monospace(8.5),
        info_col,
    );

    // Center Phase Alignment Meter (visual nudge guide)
    let pm_w = (inner.width() * 0.22).clamp(110.0, 220.0);
    let pm_rect = Rect::from_center_size(
        Pos2::new(inner.center().x, inner.top() + hdr_h * 0.5),
        Vec2::new(pm_w, 10.0),
    );
    {
        let pp = ui.painter();
        pp.rect_filled(pm_rect, 3.0, Color32::from_rgb(22, 25, 32));
        pp.rect_stroke(
            pm_rect,
            3.0,
            Stroke::new(0.8_f32, Color32::from_rgb(56, 60, 70)),
        );
        pp.line_segment(
            [
                Pos2::new(pm_rect.center().x, pm_rect.top()),
                Pos2::new(pm_rect.center().x, pm_rect.bottom()),
            ],
            Stroke::new(1.2_f32, Color32::WHITE),
        );
        if let Some(err) = phase_err {
            let norm_x = (pm_rect.center().x + err * pm_rect.width() * 0.9)
                .clamp(pm_rect.left() + 4.0, pm_rect.right() - 4.0);
            let aligned = err.abs() < 0.04;
            let dot_col = if aligned {
                Color32::from_rgb(0, 230, 118)
            } else if err.abs() < 0.14 {
                Color32::from_rgb(255, 193, 7)
            } else {
                Color32::from_rgb(255, 82, 82)
            };
            pp.circle_filled(Pos2::new(norm_x, pm_rect.center().y), 3.6, dot_col);
        }
    }

    // Right-side Quick Beatmap & Zoom controls
    let mut rx = inner.right();
    let zoom_lbl = format!("ZOOM {}s", window_secs as u32);
    rx -= 58.0;
    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(rx, inner.top() + 1.0), Vec2::new(58.0, 15.0)),
        Id::new("mon_zoom"),
        &zoom_lbl,
        Color32::from_rgb(30, 34, 42),
        Color32::from_rgb(235, 180, 75),
        Color32::from_rgb(66, 62, 52),
        7.5,
    )
    .clicked()
    {
        *zoom_idx = (*zoom_idx + 1) % MONITOR_ZOOMS.len();
    }
    rx -= 28.0;
    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(rx, inner.top() + 1.0), Vec2::new(24.0, 15.0)),
        Id::new("mon_g2r"),
        "G2>",
        Color32::from_rgb(36, 28, 30),
        Color32::from_rgb(255, 110, 110),
        Color32::from_rgb(95, 50, 50),
        7.0,
    )
    .clicked()
    {
        deck_b.beat_offset_samples += 300.0;
    }
    rx -= 26.0;
    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(rx, inner.top() + 1.0), Vec2::new(24.0, 15.0)),
        Id::new("mon_g2l"),
        "<G2",
        Color32::from_rgb(36, 28, 30),
        Color32::from_rgb(255, 110, 110),
        Color32::from_rgb(95, 50, 50),
        7.0,
    )
    .clicked()
    {
        deck_b.beat_offset_samples -= 300.0;
    }
    rx -= 30.0;
    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(rx, inner.top() + 1.0), Vec2::new(24.0, 15.0)),
        Id::new("mon_g1r"),
        "G1>",
        Color32::from_rgb(26, 36, 42),
        Color32::from_rgb(0, 220, 255),
        Color32::from_rgb(42, 82, 95),
        7.0,
    )
    .clicked()
    {
        deck_a.beat_offset_samples += 300.0;
    }
    rx -= 26.0;
    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(rx, inner.top() + 1.0), Vec2::new(24.0, 15.0)),
        Id::new("mon_g1l"),
        "<G1",
        Color32::from_rgb(26, 36, 42),
        Color32::from_rgb(0, 220, 255),
        Color32::from_rgb(42, 82, 95),
        7.0,
    )
    .clicked()
    {
        deck_a.beat_offset_samples -= 300.0;
    }

    // Stacked Dual RGB Waveform Lanes
    let lane_top = inner.top() + hdr_h + 2.0;
    let total_lane_h = (inner.bottom() - lane_top).max(40.0);
    let lane_gap = 3.0;
    let lane_h = (total_lane_h - lane_gap) * 0.5;

    let lane_a = Rect::from_min_size(Pos2::new(inner.left(), lane_top), Vec2::new(inner.width(), lane_h));
    let lane_b = Rect::from_min_size(
        Pos2::new(inner.left(), lane_a.bottom() + lane_gap),
        Vec2::new(inner.width(), lane_h),
    );

    let shift_held = ui.input(|i| i.modifiers.shift);

    let resp_a = ui.interact(lane_a, Id::new("mon_lane_a"), Sense::click_and_drag());
    let resp_b = ui.interact(lane_b, Id::new("mon_lane_b"), Sense::click_and_drag());

    {
        let wp_a = ui.painter_at(lane_a);
        draw_rgb_waveform_lane(
            &wp_a,
            lane_a,
            deck_a,
            window_secs,
            Color32::from_rgb(0, 212, 255),
            true,
        );
        wp_a.text(
            Pos2::new(lane_a.left() + 8.0, lane_a.center().y),
            egui::Align2::LEFT_CENTER,
            "D1",
            egui::FontId::monospace(8.5),
            Color32::from_rgb(0, 229, 255),
        );
    }

    {
        let wp_b = ui.painter_at(lane_b);
        draw_rgb_waveform_lane(
            &wp_b,
            lane_b,
            deck_b,
            window_secs,
            Color32::from_rgb(255, 82, 82),
            true,
        );
        wp_b.text(
            Pos2::new(lane_b.left() + 8.0, lane_b.center().y),
            egui::Align2::LEFT_CENTER,
            "D2",
            egui::FontId::monospace(8.5),
            Color32::from_rgb(255, 100, 100),
        );
    }

    // Shared vertical center playhead cutting right across BOTH lanes
    let cx = inner.center().x;
    ui.painter().line_segment(
        [Pos2::new(cx, lane_a.top()), Pos2::new(cx, lane_b.bottom())],
        Stroke::new(2.0_f32, Color32::WHITE),
    );
    ui.painter().line_segment(
        [Pos2::new(cx, lane_a.top()), Pos2::new(cx, lane_b.bottom())],
        Stroke::new(1.0_f32, Color32::from_rgb(255, 50, 50)),
    );

    // Handle drag-to-align or Shift+drag-to-shift-beatgrid on either lane
    for (resp, deck) in [(resp_a, deck_a), (resp_b, deck_b)] {
        if resp.dragged() && deck.track.is_some() {
            let dx = resp.drag_delta().x;
            if let Some(track) = &deck.track {
                let secs_per_px = window_secs / inner.width().max(1.0) as f64;
                if shift_held {
                    // Shift + Drag: move beatgrid directly for manual beatmapping
                    deck.beat_offset_samples += (dx as f64) * secs_per_px * track.sample_rate as f64;
                } else {
                    // Normal Drag: nudge/scratch track to visually align beats
                    let vel = (-(dx as f64) * secs_per_px / dt.max(0.004) as f64) as f32;
                    deck.jog_touch_zone = JogTouchZone::TopPlatter;
                    deck.is_scratching = true;
                    deck.scratch_velocity = vel.clamp(-6.0, 6.0);
                }
            }
        } else if resp.drag_stopped() && deck.is_scratching {
            deck.jog_touch_zone = JogTouchZone::None;
            deck.is_scratching = false;
            deck.scratch_velocity = 0.0;
            if deck.slip_mode {
                deck.position = deck.slip_position;
            }
        }
    }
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
        let mut loaded_title_a: Option<String> = None;
        let mut loaded_title_b: Option<String> = None;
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
                ui.add(egui::TextEdit::singleline(&mut self.dj_name).desired_width(60.0));
                ui.label("Relay:");
                ui.add(egui::TextEdit::singleline(&mut self.relay_url).desired_width(130.0));
                ui.label("Room:");
                ui.add(egui::TextEdit::singleline(&mut self.room_code).desired_width(68.0));

                if self.client.is_none() {
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new("GO LIVE")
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
                    if ui.button("LEAVE").clicked() {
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

                    let wave_btn = egui::Button::new(
                        egui::RichText::new(if self.show_monitor_wave {
                            "▼ MONITOR"
                        } else {
                            "▲ MONITOR"
                        })
                        .size(9.5)
                        .strong()
                        .color(if self.show_monitor_wave {
                            Color32::BLACK
                        } else {
                            Color32::WHITE
                        }),
                    )
                    .fill(if self.show_monitor_wave {
                        Color32::from_rgb(0, 212, 255)
                    } else {
                        Color32::from_rgb(42, 46, 56)
                    });
                    if ui.add(wave_btn).clicked() {
                        self.show_monitor_wave = !self.show_monitor_wave;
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

        // === DEDICATED STATUS FOOTER BAR ===
        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(20.0)
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    let dot_col = if self.is_online {
                        Color32::from_rgb(0, 230, 118)
                    } else if self.engine.is_some() {
                        Color32::from_rgb(0, 212, 255)
                    } else {
                        Color32::from_rgb(255, 82, 82)
                    };
                    ui.colored_label(dot_col, "●");
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(&self.status_msg)
                                .size(9.5)
                                .color(Color32::from_rgb(175, 180, 192)),
                        )
                        .truncate(),
                    );
                });
            });

        // === CENTRAL WORKSPACE ===
        egui::CentralPanel::default().show(ctx, |ui| {
            let monitor_h = if self.show_monitor_wave { 90.0 } else { 0.0 };
            let monitor_gap = if self.show_monitor_wave { 5.0 } else { 0.0 };
            let browser_h = if self.show_browser { 154.0 } else { 0.0 };
            let browser_gap = if self.show_browser { 5.0 } else { 0.0 };
            let avail_w = ui.available_width();
            let main_h = (ui.available_height() - monitor_h - monitor_gap - browser_h - browser_gap)
                .max(380.0);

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

                loaded_title_a = mixer.deck_a.track.as_ref().map(|t| t.title.clone());
                loaded_title_b = mixer.deck_b.track.as_ref().map(|t| t.title.clone());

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

                // === DUAL STACKED TRANSITION / BEATMATCH MONITOR WAVEFORM ===
                if self.show_monitor_wave {
                    let (mon_rect, _) =
                        ui.allocate_exact_size(Vec2::new(avail_w, monitor_h), Sense::hover());
                    render_dual_monitor_waveform(
                        ui,
                        mon_rect,
                        &mut mixer.deck_a,
                        &mut mixer.deck_b,
                        &mut self.monitor_zoom_idx,
                        dt,
                    );
                    ui.add_space(monitor_gap);
                }

                let (studio_rect, _) =
                    ui.allocate_exact_size(Vec2::new(avail_w, main_h), Sense::hover());

                let gap = 6.0;
                let mixer_w = (avail_w * 0.30).clamp(465.0, 585.0);
                let deck_w = ((avail_w - mixer_w - gap * 2.0) * 0.5).max(320.0);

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
                let inner_p1 = rect_p1.shrink2(Vec2::new(9.0, 6.0));
                let mut is_master_a = !mixer.master_deck_is_b;
                let res_a = render_cdj3000_unit(
                    ui,
                    inner_p1,
                    "p1",
                    &format!("{}  •  DECK 1", self.dj_name.to_uppercase()),
                    "CDJ-3000X",
                    Color32::from_rgb(0, 212, 255),
                    &mut mixer.deck_a,
                    &mut is_master_a,
                    bpm_b,
                    key_pc_b,
                    &mut self.tap_times_a,
                    &mut self.del_cue_a,
                    &mut self.last_jog_angle_a,
                    &mut self.show_browser,
                    dt,
                );
                if is_master_a {
                    mixer.master_deck_is_b = false;
                }
                if res_a.load_dialog {
                    load_dialog_a = true;
                }
                if res_a.changed {
                    status_dirty = true;
                }

                // === UNIT 2: DJM-A10 FLAGSHIP MIXER ===
                draw_chassis_panel(ui, rect_mix, Color32::from_rgb(175, 130, 55));
                let inner_mix = rect_mix.shrink2(Vec2::new(9.0, 6.0));
                render_djm_a10_unit(
                    ui,
                    inner_mix,
                    mixer,
                    &self.dj_name,
                    &self.partner,
                    &mut self.chat_input,
                    &mut self.chat_log,
                    &self.client,
                    &mut self.tap_times_fx,
                    &mut status_dirty,
                );

                // === UNIT 3: CDJ-3000 PLAYER 2 ===
                draw_chassis_panel(ui, rect_p2, Color32::from_rgb(195, 65, 65));
                let inner_p2 = rect_p2.shrink2(Vec2::new(9.0, 6.0));
                let mut is_master_b = mixer.master_deck_is_b;
                let res_b = render_cdj3000_unit(
                    ui,
                    inner_p2,
                    "p2",
                    &format!("{}  •  DECK 2", self.dj_name.to_uppercase()),
                    "CDJ-3000X",
                    Color32::from_rgb(255, 82, 82),
                    &mut mixer.deck_b,
                    &mut is_master_b,
                    bpm_a,
                    key_pc_a,
                    &mut self.tap_times_b,
                    &mut self.del_cue_b,
                    &mut self.last_jog_angle_b,
                    &mut self.show_browser,
                    dt,
                );
                if is_master_b {
                    mixer.master_deck_is_b = true;
                }
                if res_b.load_dialog {
                    load_dialog_b = true;
                }
                if res_b.changed {
                    status_dirty = true;
                }
            }

            // === CLEAN TABULAR USB / REKORDBOX COLLECTION DRAWER ===
            if self.show_browser {
                ui.add_space(browser_gap);
                let (browser_rect, _) =
                    ui.allocate_exact_size(Vec2::new(avail_w, browser_h), Sense::hover());
                ui.painter()
                    .rect_filled(browser_rect, 5.0, Color32::from_rgb(17, 18, 22));
                ui.painter().rect_stroke(
                    browser_rect,
                    5.0,
                    Stroke::new(1.0_f32, Color32::from_rgb(54, 58, 68)),
                );
                let browser_inner = browser_rect.shrink2(Vec2::new(8.0, 6.0));
                ui.scope_builder(egui::UiBuilder::new().max_rect(browser_inner), |ui| {
                        // Browser toolbar (uncluttered, status text moved to bottom bar)
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("USB / COLLECTION")
                                    .strong()
                                    .size(10.5)
                                    .color(Color32::from_rgb(235, 180, 75)),
                            );
                            ui.label(
                                egui::RichText::new(format!("({} track)", self.browser_entries.len()))
                                    .size(9.5)
                                    .color(Color32::from_rgb(135, 142, 156)),
                            );
                            ui.separator();

                            if ui.small_button("Music").clicked() {
                                self.browser_dir = if cfg!(target_os = "android") {
                                    "/storage/emulated/0/Music".to_string()
                                } else {
                                    std::env::var("USERPROFILE")
                                        .map(|p| format!("{p}\\Music"))
                                        .or_else(|_| {
                                            std::env::var("HOME").map(|p| format!("{p}/Music"))
                                        })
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
                                        .or_else(|_| {
                                            std::env::var("HOME").map(|p| format!("{p}/Downloads"))
                                        })
                                        .unwrap_or_else(|_| ".".to_string())
                                };
                                rescan_browser = true;
                            }

                            let path_resp = ui.add(
                                egui::TextEdit::singleline(&mut self.browser_dir)
                                    .desired_width(250.0)
                                    .hint_text("Path folder lagu..."),
                            );
                            if (path_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
                                || ui.small_button("SCAN").clicked()
                            {
                                rescan_browser = true;
                            }

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if !self.browser_search.is_empty() && ui.small_button("✕").clicked() {
                                    self.browser_search.clear();
                                }
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.browser_search)
                                        .desired_width(200.0)
                                        .hint_text("Cari judul / format..."),
                                );
                            });
                        });

                        ui.add_space(4.0);
                        ui.separator();
                        ui.add_space(2.0);

                        let query = self.browser_search.trim().to_lowercase();
                        let table_w = ui.available_width();
                        let title_col_w = (table_w - 280.0).max(200.0);

                        // Fixed aligned column header row
                        ui.horizontal(|ui| {
                            ui.add_sized(
                                [28.0, 16.0],
                                egui::Label::new(
                                    egui::RichText::new("#")
                                        .monospace()
                                        .size(9.0)
                                        .color(Color32::from_rgb(130, 136, 150)),
                                ),
                            );
                            ui.add_sized(
                                [112.0, 16.0],
                                egui::Label::new(
                                    egui::RichText::new("LOAD DECK")
                                        .monospace()
                                        .size(9.0)
                                        .color(Color32::from_rgb(130, 136, 150)),
                                ),
                            );
                            ui.add_sized(
                                [title_col_w, 16.0],
                                egui::Label::new(
                                    egui::RichText::new("TRACK TITLE")
                                        .monospace()
                                        .size(9.0)
                                        .color(Color32::from_rgb(130, 136, 150)),
                                ),
                            );
                            ui.add_sized(
                                [48.0, 16.0],
                                egui::Label::new(
                                    egui::RichText::new("FMT")
                                        .monospace()
                                        .size(9.0)
                                        .color(Color32::from_rgb(130, 136, 150)),
                                ),
                            );
                            ui.add_sized(
                                [64.0, 16.0],
                                egui::Label::new(
                                    egui::RichText::new("SIZE")
                                        .monospace()
                                        .size(9.0)
                                        .color(Color32::from_rgb(130, 136, 150)),
                                ),
                            );
                        });

                        egui::ScrollArea::vertical()
                            .id_salt("usb_track_scroll")
                            .auto_shrink([false, false])
                            .max_height(92.0)
                            .show(ui, |ui| {
                                if self.browser_entries.is_empty() {
                                    ui.add_space(6.0);
                                    ui.label(
                                        egui::RichText::new(
                                            "Tidak ada file audio ditemukan. Klik 'LOAD TRACK' pada deck atau pilih folder lalu SCAN.",
                                        )
                                        .size(10.5)
                                        .color(Color32::from_rgb(145, 150, 165)),
                                    );
                                    return;
                                }

                                egui::Grid::new("usb_track_grid")
                                    .striped(true)
                                    .num_columns(5)
                                    .spacing(Vec2::new(8.0, 3.0))
                                    .min_col_width(20.0)
                                    .show(ui, |ui| {
                                        let mut shown = 0usize;
                                        for entry in &self.browser_entries {
                                            if !query.is_empty()
                                                && !entry.title_lower.contains(&query)
                                                && !entry.ext.to_lowercase().contains(&query)
                                            {
                                                continue;
                                            }
                                            shown += 1;

                                            let on_deck_a = loaded_title_a
                                                .as_deref()
                                                .map(|t| t == entry.title)
                                                .unwrap_or(false);
                                            let on_deck_b = loaded_title_b
                                                .as_deref()
                                                .map(|t| t == entry.title)
                                                .unwrap_or(false);

                                            ui.add_sized(
                                                [28.0, 20.0],
                                                egui::Label::new(
                                                    egui::RichText::new(format!("{shown:02}"))
                                                        .monospace()
                                                        .size(9.5)
                                                        .color(Color32::from_rgb(135, 140, 152)),
                                                ),
                                            );

                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                if ui
                                                    .add_sized(
                                                        [52.0, 18.0],
                                                        egui::Button::new(
                                                            egui::RichText::new(if on_deck_a {
                                                                "● D1"
                                                            } else {
                                                                "LOAD 1"
                                                            })
                                                            .size(8.8)
                                                            .strong()
                                                            .color(Color32::BLACK),
                                                        )
                                                        .fill(Color32::from_rgb(0, 212, 255)),
                                                    )
                                                    .clicked()
                                                {
                                                    load_file_to_a = Some(entry.path.clone());
                                                }
                                                if ui
                                                    .add_sized(
                                                        [52.0, 18.0],
                                                        egui::Button::new(
                                                            egui::RichText::new(if on_deck_b {
                                                                "● D2"
                                                            } else {
                                                                "LOAD 2"
                                                            })
                                                            .size(8.8)
                                                            .strong()
                                                            .color(Color32::WHITE),
                                                        )
                                                        .fill(Color32::from_rgb(235, 72, 72)),
                                                    )
                                                    .clicked()
                                                {
                                                    load_file_to_b = Some(entry.path.clone());
                                                }
                                            });

                                            let title_col = if on_deck_a {
                                                Color32::from_rgb(110, 232, 255)
                                            } else if on_deck_b {
                                                Color32::from_rgb(255, 140, 140)
                                            } else {
                                                Color32::from_rgb(235, 238, 244)
                                            };
                                            ui.add_sized(
                                                [title_col_w, 20.0],
                                                egui::Label::new(
                                                    egui::RichText::new(&entry.title)
                                                        .size(10.8)
                                                        .color(title_col),
                                                )
                                                .truncate(),
                                            );

                                            ui.add_sized(
                                                [48.0, 20.0],
                                                egui::Label::new(
                                                    egui::RichText::new(&entry.ext)
                                                        .monospace()
                                                        .size(8.8)
                                                        .color(Color32::from_rgb(235, 180, 75)),
                                                ),
                                            );

                                            ui.add_sized(
                                                [64.0, 20.0],
                                                egui::Label::new(
                                                    egui::RichText::new(&entry.size_label)
                                                        .monospace()
                                                        .size(9.0)
                                                        .color(Color32::from_rgb(155, 162, 174)),
                                                ),
                                            );

                                            ui.end_row();
                                        }

                                        if shown == 0 {
                                            ui.label("-");
                                            ui.label("-");
                                            ui.label(
                                                egui::RichText::new("Tidak ada hasil pencarian cocok.")
                                                    .size(10.0)
                                                    .color(Color32::GRAY),
                                            );
                                            ui.label("-");
                                            ui.label("-");
                                            ui.end_row();
                                        }
                                    });
                            });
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

struct DeckActionResult {
    load_dialog: bool,
    changed: bool,
}

#[allow(clippy::too_many_arguments)]
fn render_cdj3000_unit(
    ui: &mut egui::Ui,
    area: Rect,
    deck_key: &str,
    deck_header: &str,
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

    let total_w = area.width();
    let total_h = area.height();

    // 0. TOP DJ NAMEPLATE HEADER
    let plate_h = 20.0;
    let plate_rect = Rect::from_min_size(area.min, Vec2::new(total_w, plate_h));
    let pill_w = (total_w * 0.44).clamp(140.0, 250.0);
    let pill_rect = Rect::from_center_size(plate_rect.center(), Vec2::new(pill_w, 16.0));
    ui.painter()
        .rect_filled(pill_rect, 3.0, Color32::from_rgb(12, 13, 16));
    ui.painter()
        .rect_stroke(pill_rect, 3.0, Stroke::new(1.0_f32, accent));
    ui.painter().text(
        pill_rect.center(),
        egui::Align2::CENTER_CENTER,
        deck_header,
        egui::FontId::monospace(9.0),
        Color32::WHITE,
    );

    // 1. TOP CDJ-3000 LCD SCREEN + ROTARY BROWSE COLUMN
    let screen_top = plate_rect.bottom() + 4.0;
    let screen_h = (total_h * 0.30).clamp(145.0, 220.0);
    let browse_w = (total_w * 0.165).clamp(92.0, 114.0);
    let lcd_w = (total_w - browse_w - 6.0).max(180.0);

    let lcd_rect = Rect::from_min_size(Pos2::new(area.left(), screen_top), Vec2::new(lcd_w, screen_h));
    let browse_rect = Rect::from_min_size(
        Pos2::new(lcd_rect.right() + 6.0, screen_top),
        Vec2::new(browse_w, screen_h),
    );

    render_cdj3000_lcd_screen(
        ui,
        lcd_rect,
        deck_key,
        accent,
        deck,
        is_master_deck,
        other_deck_bpm,
        other_deck_key_pc,
        show_browser,
        &mut res.changed,
        dt,
    );

    // Right Browse Column
    ui.painter()
        .rect_filled(browse_rect, 4.0, Color32::from_rgb(18, 17, 17));
    ui.painter().rect_stroke(
        browse_rect,
        4.0,
        Stroke::new(0.8_f32, Color32::from_rgb(48, 45, 42)),
    );

    let bi = browse_rect.shrink(5.0);
    let mut by = bi.top();
    ui.painter().text(
        Pos2::new(bi.center().x, by + 6.0),
        egui::Align2::CENTER_CENTER,
        "BROWSE",
        egui::FontId::proportional(8.0),
        Color32::from_rgb(195, 188, 176),
    );
    by += 13.0;

    let enc_h = (bi.height() * 0.33).clamp(36.0, 58.0);
    let enc_rect = Rect::from_min_size(Pos2::new(bi.left(), by), Vec2::new(bi.width(), enc_h));
    let enc_resp = ui.interact(enc_rect, Id::new((deck_key, "browse_enc")), Sense::drag());
    if enc_resp.dragged() && deck.track.is_some() {
        let delta = (-enc_resp.drag_delta().y + enc_resp.drag_delta().x) * 0.08;
        deck.beat_jump(delta);
    }
    let ec = enc_rect.center();
    let er = enc_rect.width().min(enc_rect.height()) * 0.42;
    ui.painter()
        .circle_filled(ec, er, Color32::from_rgb(10, 11, 14));
    ui.painter().circle_filled(
        ec,
        er * 0.84,
        if enc_resp.hovered() || enc_resp.dragged() {
            Color32::from_rgb(56, 58, 66)
        } else {
            Color32::from_rgb(38, 40, 46)
        },
    );
    ui.painter().circle_stroke(
        ec,
        er * 0.84,
        Stroke::new(1.4_f32, Color32::from_rgb(145, 148, 158)),
    );
    ui.painter()
        .circle_filled(ec, er * 0.25, Color32::from_rgb(20, 22, 26));
    by += enc_h + 4.0;

    let load_rect = Rect::from_min_size(Pos2::new(bi.left(), by), Vec2::new(bi.width(), 22.0));
    if draw_hw_button_at(
        ui,
        load_rect,
        Id::new((deck_key, "btn_load")),
        "LOAD TRACK",
        accent,
        Color32::BLACK,
        brighten(accent, -25),
        8.8,
    )
    .clicked()
    {
        res.load_dialog = true;
    }
    by += 26.0;

    let mem_rect = Rect::from_min_size(Pos2::new(bi.left(), by), Vec2::new(bi.width(), 19.0));
    if draw_hw_button_at(
        ui,
        mem_rect,
        Id::new((deck_key, "btn_mem")),
        "MEMORY",
        Color32::from_rgb(34, 33, 37),
        Color32::from_rgb(255, 193, 7),
        Color32::from_rgb(80, 68, 36),
        8.0,
    )
    .clicked()
    {
        deck.store_memory_cue();
    }
    by += 22.0;

    let half_w = (bi.width() - 3.0) * 0.5;
    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(bi.left(), by), Vec2::new(half_w, 19.0)),
        Id::new((deck_key, "btn_mem_prev")),
        "<M",
        Color32::from_rgb(32, 31, 35),
        Color32::LIGHT_GRAY,
        Color32::from_rgb(62, 60, 64),
        8.5,
    )
    .clicked()
    {
        deck.jump_memory_cue(false);
    }
    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(bi.left() + half_w + 3.0, by), Vec2::new(half_w, 19.0)),
        Id::new((deck_key, "btn_mem_next")),
        "M>",
        Color32::from_rgb(32, 31, 35),
        Color32::LIGHT_GRAY,
        Color32::from_rgb(62, 60, 64),
        8.5,
    )
    .clicked()
    {
        deck.jump_memory_cue(true);
    }
    by += 22.0;

    if by + 18.0 <= bi.bottom() {
        if draw_hw_button_at(
            ui,
            Rect::from_min_size(Pos2::new(bi.left(), by), Vec2::new(half_w, 19.0)),
            Id::new((deck_key, "btn_grid_l")),
            "<GRID",
            Color32::from_rgb(32, 31, 35),
            Color32::from_rgb(175, 190, 210),
            Color32::from_rgb(56, 62, 72),
            7.5,
        )
        .clicked()
        {
            deck.beat_offset_samples -= 400.0;
        }
        if draw_hw_button_at(
            ui,
            Rect::from_min_size(Pos2::new(bi.left() + half_w + 3.0, by), Vec2::new(half_w, 19.0)),
            Id::new((deck_key, "btn_grid_r")),
            "GRID>",
            Color32::from_rgb(32, 31, 35),
            Color32::from_rgb(175, 190, 210),
            Color32::from_rgb(56, 62, 72),
            7.5,
        )
        .clicked()
        {
            deck.beat_offset_samples += 400.0;
        }
    }

    // 2. HOT CUE A-H FULL-WIDTH HARDWARE PADS
    let pads_top = lcd_rect.bottom() + 6.0;
    let pads_h = 28.0;
    let pads_rect = Rect::from_min_size(Pos2::new(area.left(), pads_top), Vec2::new(total_w, pads_h));
    let lbl_w = 50.0;
    let del_w = 38.0;
    let pad_gap = 4.0;
    let pads_inner_w = (total_w - lbl_w - del_w - pad_gap * 9.0).max(160.0);
    let pad_w = pads_inner_w / 8.0;

    ui.painter().text(
        Pos2::new(pads_rect.left() + lbl_w * 0.5, pads_rect.center().y),
        egui::Align2::CENTER_CENTER,
        "HOT CUE",
        egui::FontId::proportional(8.2),
        Color32::from_rgb(200, 192, 180),
    );
    let pad_labels = ["A", "B", "C", "D", "E", "F", "G", "H"];
    for idx in 0..8 {
        let px = pads_rect.left() + lbl_w + pad_gap + idx as f32 * (pad_w + pad_gap);
        let prect = Rect::from_min_size(
            Pos2::new(px, pads_rect.top() + 2.0),
            Vec2::new(pad_w, pads_h - 4.0),
        );
        let is_set = deck.hot_cues[idx].is_some();
        let fill = if is_set {
            HOT_CUE_COLORS[idx]
        } else {
            Color32::from_rgb(30, 30, 34)
        };
        let fg = if is_set {
            Color32::BLACK
        } else {
            HOT_CUE_COLORS[idx]
        };
        let border = if is_set {
            brighten(HOT_CUE_COLORS[idx], 20)
        } else {
            Color32::from_rgb(56, 56, 62)
        };
        if draw_hw_button_at(
            ui,
            prect,
            Id::new((deck_key, "hc", idx)),
            pad_labels[idx],
            fill,
            fg,
            border,
            10.0,
        )
        .clicked()
        {
            deck.trigger_hot_cue(idx, *del_cue_mode);
            if *del_cue_mode {
                *del_cue_mode = false;
            }
        }
    }
    let del_rect = Rect::from_min_size(
        Pos2::new(pads_rect.right() - del_w, pads_rect.top() + 2.0),
        Vec2::new(del_w, pads_h - 4.0),
    );
    if draw_hw_button_at(
        ui,
        del_rect,
        Id::new((deck_key, "hc_del")),
        "DEL",
        if *del_cue_mode {
            Color32::from_rgb(220, 38, 38)
        } else {
            Color32::from_rgb(32, 31, 35)
        },
        if *del_cue_mode {
            Color32::WHITE
        } else {
            Color32::GRAY
        },
        Color32::from_rgb(70, 55, 55),
        8.5,
    )
    .clicked()
    {
        *del_cue_mode = !*del_cue_mode;
    }

    // 3. LOWER HARDWARE SURFACE: [LOOP + TRANSPORT] | [LARGE JOG WHEEL] | [JOG FEEL/BRAKE + PITCH]
    let lower_top = pads_rect.bottom() + 6.0;
    let lower_h = (area.bottom() - lower_top).max(180.0);
    let lower_rect = Rect::from_min_size(Pos2::new(area.left(), lower_top), Vec2::new(total_w, lower_h));

    let left_col_w = (total_w * 0.255).clamp(124.0, 174.0);
    let right_col_w = (total_w * 0.18).clamp(90.0, 118.0);
    let wheel_area_w = (total_w - left_col_w - right_col_w - 12.0).max(140.0);

    let left_rect = Rect::from_min_size(lower_rect.min, Vec2::new(left_col_w, lower_h));
    let wheel_area_rect = Rect::from_min_size(
        Pos2::new(left_rect.right() + 6.0, lower_rect.top()),
        Vec2::new(wheel_area_w, lower_h),
    );
    let right_rect = Rect::from_min_size(
        Pos2::new(wheel_area_rect.right() + 6.0, lower_rect.top()),
        Vec2::new(right_col_w, lower_h),
    );

    // === LEFT COLUMN: BEAT LOOP + JUMP + SEARCH + BIG ROUND CUE & PLAY ===
    ui.painter()
        .rect_filled(left_rect, 4.0, Color32::from_rgb(18, 17, 17));
    ui.painter().rect_stroke(
        left_rect,
        4.0,
        Stroke::new(0.8_f32, Color32::from_rgb(44, 42, 40)),
    );
    let li = left_rect.shrink(6.0);
    let mut ly = li.top();

    ui.painter().text(
        Pos2::new(li.center().x, ly + 6.0),
        egui::Align2::CENTER_CENTER,
        "BEAT LOOP",
        egui::FontId::proportional(8.0),
        Color32::from_rgb(200, 192, 180),
    );
    ly += 14.0;

    let l_gap = 3.0;
    let lw3 = (li.width() - l_gap * 2.0) / 3.0;
    let loop_defs = [
        ("1/2", 0.5_f32),
        ("1", 1.0),
        ("2", 2.0),
        ("4", 4.0),
        ("8", 8.0),
        ("16", 16.0),
    ];
    for (i, &(lbl, beats)) in loop_defs.iter().enumerate() {
        let col = i % 3;
        let row = i / 3;
        let brect = Rect::from_min_size(
            Pos2::new(li.left() + col as f32 * (lw3 + l_gap), ly + row as f32 * 22.0),
            Vec2::new(lw3, 19.0),
        );
        let active = deck.loop_active && (deck.loop_beats - beats).abs() < 0.01;
        if draw_hw_button_at(
            ui,
            brect,
            Id::new((deck_key, "loop", i)),
            lbl,
            if active {
                Color32::from_rgb(255, 167, 38)
            } else {
                Color32::from_rgb(33, 32, 36)
            },
            if active { Color32::BLACK } else { Color32::WHITE },
            Color32::from_rgb(65, 62, 58),
            8.8,
        )
        .clicked()
        {
            if active {
                deck.exit_loop();
            } else {
                deck.set_auto_loop(beats);
            }
        }
    }
    ly += 47.0;

    for (i, lbl) in ["IN", "OUT", "EXIT"].iter().enumerate() {
        let brect = Rect::from_min_size(
            Pos2::new(li.left() + i as f32 * (lw3 + l_gap), ly),
            Vec2::new(lw3, 18.0),
        );
        if draw_hw_button_at(
            ui,
            brect,
            Id::new((deck_key, "mloop", i)),
            lbl,
            Color32::from_rgb(31, 30, 34),
            Color32::from_rgb(255, 193, 7),
            Color32::from_rgb(76, 66, 40),
            8.0,
        )
        .clicked()
        {
            match i {
                0 => deck.loop_start = deck.snap_to_grid(deck.position),
                1 if deck.position > deck.loop_start + 100.0 => {
                    deck.loop_end = deck.snap_to_grid(deck.position);
                    deck.loop_active = true;
                }
                2 if deck.loop_active => deck.exit_loop(),
                _ => {}
            }
        }
    }
    ly += 21.0;

    let lw2 = (li.width() - l_gap) * 0.5;
    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(li.left(), ly), Vec2::new(lw2, 18.0)),
        Id::new((deck_key, "lh")),
        "½X",
        Color32::from_rgb(31, 30, 34),
        Color32::LIGHT_GRAY,
        Color32::from_rgb(58, 58, 62),
        8.5,
    )
    .clicked()
    {
        deck.halve_loop();
    }
    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(li.left() + lw2 + l_gap, ly), Vec2::new(lw2, 18.0)),
        Id::new((deck_key, "ld")),
        "2X",
        Color32::from_rgb(31, 30, 34),
        Color32::LIGHT_GRAY,
        Color32::from_rgb(58, 58, 62),
        8.5,
    )
    .clicked()
    {
        deck.double_loop();
    }
    ly += 24.0;

    ui.painter().text(
        Pos2::new(li.center().x, ly + 5.0),
        egui::Align2::CENTER_CENTER,
        "BEAT JUMP",
        egui::FontId::proportional(8.0),
        Color32::from_rgb(200, 192, 180),
    );
    ly += 12.0;
    let jump_defs = [("<< 4", -4.0), ("4 >>", 4.0), ("< 1", -1.0), ("1 >", 1.0)];
    for (i, &(lbl, jb)) in jump_defs.iter().enumerate() {
        let col = i % 2;
        let row = i / 2;
        let jrect = Rect::from_min_size(
            Pos2::new(li.left() + col as f32 * (lw2 + l_gap), ly + row as f32 * 21.0),
            Vec2::new(lw2, 18.0),
        );
        if draw_hw_button_at(
            ui,
            jrect,
            Id::new((deck_key, "bjump", i)),
            lbl,
            Color32::from_rgb(30, 31, 36),
            Color32::from_rgb(0, 212, 255),
            Color32::from_rgb(48, 65, 76),
            8.2,
        )
        .clicked()
        {
            deck.beat_jump(jb);
        }
    }
    ly += 47.0;

    ui.painter().text(
        Pos2::new(li.center().x, ly + 5.0),
        egui::Align2::CENTER_CENTER,
        "TRACK / SEARCH",
        egui::FontId::proportional(7.8),
        Color32::from_rgb(200, 192, 180),
    );
    ly += 12.0;
    let lw4 = (li.width() - l_gap * 3.0) / 4.0;
    for (i, lbl) in ["⏮", "⏪", "⏩", "TAP"].iter().enumerate() {
        let trect = Rect::from_min_size(
            Pos2::new(li.left() + i as f32 * (lw4 + l_gap), ly),
            Vec2::new(lw4, 21.0),
        );
        if draw_hw_button_at(
            ui,
            trect,
            Id::new((deck_key, "trk", i)),
            lbl,
            Color32::from_rgb(34, 34, 38),
            Color32::WHITE,
            Color32::from_rgb(66, 66, 72),
            if i == 3 { 8.0 } else { 10.5 },
        )
        .clicked()
        {
            match i {
                0 => {
                    deck.position = 0.0;
                    deck.slip_position = 0.0;
                }
                1 => deck.beat_jump(-8.0),
                2 => deck.beat_jump(8.0),
                3 if deck.track.is_some() => {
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
                            let avg = span / (tap_times.len() - 1) as f32;
                            let tapped = (60.0 / avg).clamp(60.0, 230.0);
                            deck.manual_bpm = (tapped * 10.0).round() / 10.0;
                            res.changed = true;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let btn_sz = ((li.width() - 10.0) * 0.5).clamp(44.0, 64.0);
    let btn_y = (li.bottom() - btn_sz - 2.0).max(ly + 25.0);
    let cue_rect = Rect::from_min_size(Pos2::new(li.left() + 2.0, btn_y), Vec2::splat(btn_sz));
    let play_rect = Rect::from_min_size(
        Pos2::new(li.right() - btn_sz - 2.0, btn_y),
        Vec2::splat(btn_sz),
    );
    if draw_round_transport_btn_at(
        ui,
        cue_rect,
        Id::new((deck_key, "btn_cue")),
        "CUE",
        Color32::from_rgb(255, 167, 38),
        !deck.is_playing && deck.track.is_some(),
    ) {
        deck.trigger_cue();
        res.changed = true;
    }
    if draw_round_transport_btn_at(
        ui,
        play_rect,
        Id::new((deck_key, "btn_play")),
        if deck.is_playing { "❚❚" } else { "▶" },
        Color32::from_rgb(0, 230, 118),
        deck.is_playing,
    ) && deck.track.is_some()
    {
        deck.is_playing = !deck.is_playing;
        res.changed = true;
    }

    // === CENTER: LARGE REALISTIC CDJ-3000 JOG WHEEL ===
    let jog_size = (wheel_area_rect.width() - 10.0)
        .min(wheel_area_rect.height() - 28.0)
        .clamp(130.0, 320.0);
    let wheel_rect = Rect::from_center_size(
        Pos2::new(wheel_area_rect.center().x, wheel_area_rect.center().y - 9.0),
        Vec2::splat(jog_size),
    );
    render_cdj3000_jog_wheel(
        ui,
        wheel_rect,
        deck_key,
        accent,
        deck,
        last_jog_angle,
        dt,
    );

    ui.painter().text(
        Pos2::new(wheel_area_rect.center().x, wheel_area_rect.bottom() - 16.0),
        egui::Align2::CENTER_CENTER,
        "TOP: SCRATCH • RING: PITCH BEND",
        egui::FontId::monospace(7.5),
        Color32::from_rgb(130, 128, 122),
    );
    ui.painter().text(
        Pos2::new(wheel_area_rect.center().x, wheel_area_rect.bottom() - 5.0),
        egui::Align2::CENTER_CENTER,
        model_badge,
        egui::FontId::monospace(8.5),
        Color32::from_rgb(190, 180, 165),
    );

    // === RIGHT COLUMN: VINYL/CDJ + FEEL & BRAKE + PITCH FADER ===
    ui.painter()
        .rect_filled(right_rect, 4.0, Color32::from_rgb(18, 17, 17));
    ui.painter().rect_stroke(
        right_rect,
        4.0,
        Stroke::new(0.8_f32, Color32::from_rgb(44, 42, 40)),
    );
    let ri = right_rect.shrink(5.0);
    let mut ry = ri.top();

    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(ri.left(), ry), Vec2::new(ri.width(), 20.0)),
        Id::new((deck_key, "vinyl_tgl")),
        if deck.vinyl_mode { "VINYL MODE" } else { "CDJ MODE" },
        if deck.vinyl_mode {
            Color32::from_rgb(0, 212, 255)
        } else {
            Color32::from_rgb(38, 37, 42)
        },
        if deck.vinyl_mode {
            Color32::BLACK
        } else {
            Color32::LIGHT_GRAY
        },
        Color32::from_rgb(56, 70, 80),
        8.2,
    )
    .clicked()
    {
        deck.vinyl_mode = !deck.vinyl_mode;
    }
    ry += 25.0;

    let knob_w = (ri.width() - 4.0) * 0.5;
    let knob_h = 46.0;
    render_rotary_knob_at(
        ui,
        Rect::from_min_size(Pos2::new(ri.left(), ry), Vec2::new(knob_w, knob_h)),
        Id::new((deck_key, "jog_feel")),
        "FEEL",
        &mut deck.jog_feel,
        0.0..=1.0,
        0.25,
        accent,
    );
    render_rotary_knob_at(
        ui,
        Rect::from_min_size(
            Pos2::new(ri.left() + knob_w + 4.0, ry),
            Vec2::new(knob_w, knob_h),
        ),
        Id::new((deck_key, "jog_brake")),
        "BRAKE",
        &mut deck.vinyl_release_sec,
        0.01..=1.4,
        0.25,
        Color32::from_rgb(255, 193, 7),
    );
    ry += knob_h + 6.0;

    let rw2 = (ri.width() - 3.0) * 0.5;
    let range_lbl = format!("±{}%", (deck.tempo_range * 100.0).round() as u32);
    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(ri.left(), ry), Vec2::new(rw2, 18.0)),
        Id::new((deck_key, "tempo_rng")),
        &range_lbl,
        Color32::from_rgb(33, 32, 36),
        Color32::WHITE,
        Color32::from_rgb(65, 65, 70),
        8.2,
    )
    .clicked()
    {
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
    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(ri.left() + rw2 + 3.0, ry), Vec2::new(rw2, 18.0)),
        Id::new((deck_key, "tempo_rst")),
        "0%",
        if (deck.speed - 1.0).abs() < 0.002 {
            Color32::from_rgb(0, 230, 118)
        } else {
            Color32::from_rgb(33, 32, 36)
        },
        if (deck.speed - 1.0).abs() < 0.002 {
            Color32::BLACK
        } else {
            Color32::LIGHT_GRAY
        },
        Color32::from_rgb(56, 70, 56),
        8.2,
    )
    .clicked()
    {
        deck.speed = 1.0;
        res.changed = true;
    }
    ry += 22.0;

    let bpm_btns_h = 24.0;
    let fader_h = (ri.bottom() - ry - bpm_btns_h - 4.0).clamp(70.0, 240.0);
    let fader_y = ry + ((ri.bottom() - ry - bpm_btns_h - fader_h) * 0.5).max(0.0);
    let min_s = 1.0 - deck.tempo_range;
    let max_s = 1.0 + deck.tempo_range;
    let fader_rect = Rect::from_center_size(
        Pos2::new(ri.center().x, fader_y + fader_h * 0.5),
        Vec2::new((ri.width() - 8.0).clamp(44.0, 68.0), fader_h),
    );
    if render_hardware_v_fader_at(
        ui,
        fader_rect,
        Id::new((deck_key, "pitch_fader")),
        &mut deck.speed,
        min_s..=max_s,
        1.0,
        Color32::from_rgb(0, 230, 118),
        true,
        false,
    ) {
        res.changed = true;
    }

    let bot_by = ri.bottom() - 20.0;
    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(ri.left(), bot_by), Vec2::new(rw2, 19.0)),
        Id::new((deck_key, "bpm_half")),
        "÷2",
        Color32::from_rgb(31, 30, 34),
        Color32::LIGHT_GRAY,
        Color32::from_rgb(58, 58, 62),
        8.8,
    )
    .clicked()
        && deck.track.is_some()
    {
        deck.manual_bpm = (deck.manual_bpm * 0.5).max(65.0);
        res.changed = true;
    }
    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(ri.left() + rw2 + 3.0, bot_by), Vec2::new(rw2, 19.0)),
        Id::new((deck_key, "bpm_dbl")),
        "×2",
        Color32::from_rgb(31, 30, 34),
        Color32::LIGHT_GRAY,
        Color32::from_rgb(58, 58, 62),
        8.8,
    )
    .clicked()
        && deck.track.is_some()
    {
        deck.manual_bpm = (deck.manual_bpm * 2.0).min(240.0);
        res.changed = true;
    }

    res
}

#[allow(clippy::too_many_arguments)]
fn render_cdj3000_lcd_screen(
    ui: &mut egui::Ui,
    rect: Rect,
    deck_key: &str,
    accent: Color32,
    deck: &mut DeckState,
    is_master_deck: &mut bool,
    other_deck_bpm: f32,
    other_deck_key_pc: Option<u8>,
    show_browser: &mut bool,
    changed: &mut bool,
    dt: f32,
) {
    ui.painter()
        .rect_filled(rect, 5.0, Color32::from_rgb(8, 10, 14));
    ui.painter().rect_stroke(
        rect,
        5.0,
        Stroke::new(1.6_f32, Color32::from_rgb(60, 64, 72)),
    );

    let inner = rect.shrink(6.0);
    let mut y = inner.top();

    // Row 1: BROWSE toggle | Title | 4-Beat Phase Meter
    let top_h = 18.0;
    let browse_rect = Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(50.0, top_h));
    if draw_hw_button_at(
        ui,
        browse_rect,
        Id::new((deck_key, "lcd_browse")),
        "BROWSE",
        if *show_browser {
            Color32::from_rgb(0, 212, 255)
        } else {
            Color32::from_rgb(28, 31, 38)
        },
        if *show_browser {
            Color32::BLACK
        } else {
            Color32::LIGHT_GRAY
        },
        Color32::from_rgb(56, 66, 76),
        8.0,
    )
    .clicked()
    {
        *show_browser = !*show_browser;
    }

    let phase_w = 78.0;
    let active_beat = deck.track.as_ref().map(|track| {
        let bpm = deck.manual_bpm.max(40.0) as f64;
        let beat_sec = 60.0 / bpm;
        let cur_sec = deck.position / track.sample_rate as f64;
        let off_sec = deck.beat_offset_samples / track.sample_rate as f64;
        ((cur_sec - off_sec) / beat_sec).floor() as i64
    });
    for b in 0..4 {
        let bx = inner.right() - phase_w + b as f32 * 20.0;
        let brect = Rect::from_min_size(Pos2::new(bx, y + 4.0), Vec2::new(17.0, 9.0));
        let is_on = active_beat.map(|idx| idx.rem_euclid(4) == b).unwrap_or(false);
        let fill = if is_on {
            if b == 0 {
                Color32::from_rgb(255, 65, 65)
            } else {
                accent
            }
        } else {
            Color32::from_rgb(26, 30, 38)
        };
        ui.painter().rect_filled(brect, 2.0, fill);
    }

    let title_rect = Rect::from_min_max(
        Pos2::new(browse_rect.right() + 6.0, y),
        Pos2::new(inner.right() - phase_w - 6.0, y + top_h),
    );
    let title_txt = deck
        .track
        .as_ref()
        .map(|t| t.title.as_str())
        .unwrap_or("NO TRACK LOADED — CLICK LOAD");
    ui.painter_at(title_rect).text(
        Pos2::new(title_rect.left(), title_rect.center().y),
        egui::Align2::LEFT_CENTER,
        title_txt,
        egui::FontId::proportional(10.5),
        if deck.track.is_some() {
            Color32::WHITE
        } else {
            Color32::from_rgb(130, 140, 155)
        },
    );
    y += top_h + 4.0;

    // Row 2: Main Zoomed RGB Waveform (downsampled to pixel width)
    let bottom_block_h = 44.0;
    let wf_h = (inner.bottom() - y - bottom_block_h - 4.0).max(46.0);
    let wf_rect = Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), wf_h));
    let wf_resp = ui.interact(wf_rect, Id::new((deck_key, "lcd_wf")), Sense::click_and_drag());

    {
        let wp = ui.painter_at(wf_rect);
        draw_rgb_waveform_lane(&wp, wf_rect, deck, 7.0, accent, false);
        wp.rect_stroke(
            wf_rect,
            2.0,
            Stroke::new(0.7_f32, Color32::from_rgb(28, 32, 40)),
        );
        let cx = wf_rect.center().x;
        wp.line_segment(
            [Pos2::new(cx, wf_rect.top()), Pos2::new(cx, wf_rect.bottom())],
            Stroke::new(2.0_f32, Color32::from_rgb(255, 45, 45)),
        );
    }

    if wf_resp.dragged() && deck.track.is_some() {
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

    y = wf_rect.bottom() + 4.0;

    // Row 3: Numeric LCD Readout + Strict-Rect Mode Badges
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

    let row_h = 21.0;
    ui.painter().text(
        Pos2::new(inner.left() + 2.0, y + row_h * 0.5),
        egui::Align2::LEFT_CENTER,
        format!(
            "-{:02}:{:02}.{:02}",
            (rem_sec as u64) / 60,
            (rem_sec as u64) % 60,
            (rem_sec.fract() * 100.0) as u64
        ),
        egui::FontId::monospace(12.5),
        Color32::WHITE,
    );
    ui.painter().text(
        Pos2::new(inner.left() + 74.0, y + row_h * 0.5),
        egui::Align2::LEFT_CENTER,
        format!(
            "/{:02}:{:02}",
            (elapsed_sec as u64) / 60,
            (elapsed_sec as u64) % 60
        ),
        egui::FontId::monospace(8.8),
        Color32::GRAY,
    );

    let bpm_x = inner.left() + 122.0;
    ui.painter().text(
        Pos2::new(bpm_x, y + row_h * 0.5),
        egui::Align2::LEFT_CENTER,
        format!("{:.1}", deck.effective_bpm()),
        egui::FontId::monospace(12.5),
        accent,
    );
    ui.painter().text(
        Pos2::new(bpm_x + 48.0, y + row_h * 0.5),
        egui::Align2::LEFT_CENTER,
        deck.displayed_key(),
        egui::FontId::monospace(10.5),
        Color32::from_rgb(0, 230, 118),
    );

    let mut rx = inner.right();
    let mut place_right =
        |ui: &mut egui::Ui, w: f32, tag: &str, lbl: &str, bg: Color32, fg: Color32| -> bool {
            rx -= w;
            let brect = Rect::from_min_size(Pos2::new(rx, y + 2.0), Vec2::new(w, row_h - 4.0));
            rx -= 2.5;
            draw_hw_button_at(
                ui,
                brect,
                Id::new((deck_key, tag)),
                lbl,
                bg,
                fg,
                Color32::from_rgb(50, 54, 62),
                7.8,
            )
            .clicked()
        };

    if place_right(ui, 36.0, "sync", "SYNC", accent, Color32::BLACK) {
        if deck.track.is_some() && other_deck_bpm > 0.0 && deck.manual_bpm > 0.0 {
            let min_s = 1.0 - deck.tempo_range;
            let max_s = 1.0 + deck.tempo_range;
            deck.speed = (other_deck_bpm / deck.manual_bpm).clamp(min_s, max_s);
            *changed = true;
        }
    }
    if place_right(
        ui,
        24.0,
        "mt",
        "MT",
        if deck.master_tempo {
            Color32::from_rgb(255, 82, 82)
        } else {
            Color32::from_rgb(26, 30, 38)
        },
        if deck.master_tempo {
            Color32::BLACK
        } else {
            Color32::GRAY
        },
    ) {
        deck.master_tempo = !deck.master_tempo;
    }
    if place_right(
        ui,
        30.0,
        "slip",
        "SLIP",
        if deck.slip_mode {
            Color32::from_rgb(255, 193, 7)
        } else {
            Color32::from_rgb(26, 30, 38)
        },
        if deck.slip_mode {
            Color32::BLACK
        } else {
            Color32::GRAY
        },
    ) {
        deck.slip_mode = !deck.slip_mode;
        deck.slip_position = deck.position;
    }
    if place_right(
        ui,
        18.0,
        "qtz",
        "Q",
        if deck.quantize {
            Color32::from_rgb(255, 65, 65)
        } else {
            Color32::from_rgb(26, 30, 38)
        },
        if deck.quantize {
            Color32::BLACK
        } else {
            Color32::GRAY
        },
    ) {
        deck.quantize = !deck.quantize;
    }
    if place_right(
        ui,
        30.0,
        "mst",
        "MST",
        if *is_master_deck {
            Color32::from_rgb(255, 145, 0)
        } else {
            Color32::from_rgb(26, 30, 38)
        },
        if *is_master_deck {
            Color32::BLACK
        } else {
            Color32::GRAY
        },
    ) {
        *is_master_deck = true;
    }
    if inner.width() > 360.0 {
        if place_right(
            ui,
            38.0,
            "ksync",
            "KSYNC",
            Color32::from_rgb(28, 32, 40),
            Color32::from_rgb(0, 230, 118),
        ) {
            if let (Some(t), Some(other_pc)) = (&deck.track, other_deck_key_pc) {
                let mut diff = (other_pc as i32 - t.pitch_class as i32).rem_euclid(12);
                if diff > 6 {
                    diff -= 12;
                }
                deck.key_shift = diff;
            }
        }
        if place_right(ui, 16.0, "kp", "+", Color32::from_rgb(28, 32, 40), Color32::WHITE)
            && deck.track.is_some()
        {
            deck.key_shift = (deck.key_shift + 1).min(6);
        }
        if place_right(ui, 16.0, "km", "-", Color32::from_rgb(28, 32, 40), Color32::WHITE)
            && deck.track.is_some()
        {
            deck.key_shift = (deck.key_shift - 1).max(-6);
        }
    }

    y += row_h + 3.0;

    // Row 4: Overview Stripe Waveform (Needle Search)
    let ov_rect = Rect::from_min_size(Pos2::new(inner.left(), y), Vec2::new(inner.width(), 18.0));
    let ov_resp = ui.interact(ov_rect, Id::new((deck_key, "lcd_ov")), Sense::click_and_drag());
    let ovp = ui.painter_at(ov_rect);
    ovp.rect_filled(ov_rect, 2.0, Color32::from_rgb(13, 16, 21));
    ovp.rect_stroke(
        ov_rect,
        2.0,
        Stroke::new(0.6_f32, Color32::from_rgb(35, 39, 48)),
    );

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
                    Stroke::new((bar_w * 0.85).max(1.0_f32), rekordbox_rgb_color(band)),
                );
            }
        }
        if deck.loop_active && deck.loop_end > deck.loop_start {
            let lx0 = ov_rect.left() + (deck.loop_start / total_len) as f32 * ov_rect.width();
            let lx1 = ov_rect.left() + (deck.loop_end / total_len) as f32 * ov_rect.width();
            ovp.rect_filled(
                Rect::from_min_max(
                    Pos2::new(lx0, ov_rect.top()),
                    Pos2::new(lx1.max(lx0 + 2.0), ov_rect.bottom()),
                ),
                0.0,
                Color32::from_rgba_unmultiplied(255, 193, 7, 90),
            );
        }
        for (idx, hc) in deck.hot_cues.iter().enumerate() {
            if let Some(pos) = hc {
                let hx = ov_rect.left() + (*pos / total_len) as f32 * ov_rect.width();
                ovp.line_segment(
                    [Pos2::new(hx, ov_rect.top()), Pos2::new(hx, ov_rect.bottom())],
                    Stroke::new(1.5_f32, HOT_CUE_COLORS[idx]),
                );
            }
        }
        let px = ov_rect.left() + progress * ov_rect.width();
        ovp.line_segment(
            [Pos2::new(px, ov_rect.top()), Pos2::new(px, ov_rect.bottom())],
            Stroke::new(2.0_f32, Color32::WHITE),
        );
        if ov_resp.clicked() || ov_resp.dragged() {
            if let Some(pos) = ov_resp.interact_pointer_pos() {
                let ratio = ((pos.x - ov_rect.left()) / ov_rect.width()).clamp(0.0, 1.0) as f64;
                deck.position = ratio * track.samples.len() as f64;
                deck.slip_position = deck.position;
            }
        }
    }
}

fn render_cdj3000_jog_wheel(
    ui: &mut egui::Ui,
    wheel_rect: Rect,
    deck_key: &str,
    accent: Color32,
    deck: &mut DeckState,
    last_jog_angle: &mut Option<f32>,
    dt: f32,
) {
    let jog_size = wheel_rect.width();
    let jog_resp = ui.interact(
        wheel_rect,
        Id::new((deck_key, "jog_wheel_v3")),
        Sense::click_and_drag(),
    );
    let center = wheel_rect.center();
    let outer_r = jog_size * 0.49;
    let top_platter_r = outer_r * 0.78;
    let lcd_r = outer_r * 0.42;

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

    p.circle_filled(center, outer_r, Color32::from_rgb(12, 13, 16));
    let outer_col = if deck.jog_touch_zone == JogTouchZone::OuterRing {
        Color32::from_rgb(255, 193, 7)
    } else {
        Color32::from_rgb(70, 74, 82)
    };
    p.circle_stroke(center, outer_r, Stroke::new(2.2_f32, outer_col));

    for i in 0..48 {
        let a = angle + (i as f32 / 48.0) * TAU;
        let p0 = Pos2::new(
            center.x + a.cos() * (outer_r * 0.81),
            center.y + a.sin() * (outer_r * 0.81),
        );
        let p1 = Pos2::new(
            center.x + a.cos() * (outer_r * 0.96),
            center.y + a.sin() * (outer_r * 0.96),
        );
        p.line_segment([p0, p1], Stroke::new(1.5_f32, Color32::from_rgb(44, 47, 54)));
    }

    p.circle_filled(center, top_platter_r, Color32::from_rgb(20, 22, 27));
    for g in [0.90, 0.82, 0.74, 0.66] {
        p.circle_stroke(
            center,
            top_platter_r * g,
            Stroke::new(0.8_f32, Color32::from_rgb(31, 34, 41)),
        );
    }

    let halo_col = if deck.jog_touch_zone == JogTouchZone::TopPlatter {
        Color32::from_rgba_unmultiplied(255, 255, 255, 140)
    } else {
        Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 70)
    };
    p.circle_stroke(center, top_platter_r + 1.5, Stroke::new(4.5_f32, halo_col));
    p.circle_stroke(
        center,
        top_platter_r,
        Stroke::new(
            2.4_f32,
            if deck.jog_touch_zone == JogTouchZone::TopPlatter {
                Color32::WHITE
            } else {
                accent
            },
        ),
    );

    for i in 0..36 {
        let a = angle * 1.5 + (i as f32 / 36.0) * TAU;
        p.circle_filled(
            Pos2::new(
                center.x + a.cos() * (top_platter_r * 0.94),
                center.y + a.sin() * (top_platter_r * 0.94),
            ),
            1.1,
            Color32::from_rgb(135, 145, 160),
        );
    }

    let m0 = Pos2::new(
        center.x + angle.cos() * (lcd_r + 3.0),
        center.y + angle.sin() * (lcd_r + 3.0),
    );
    let m1 = Pos2::new(
        center.x + angle.cos() * (top_platter_r * 0.89),
        center.y + angle.sin() * (top_platter_r * 0.89),
    );
    p.line_segment([m0, m1], Stroke::new(3.2_f32, Color32::WHITE));

    if let Some(track) = &deck.track {
        let cue_secs = deck.cue_position / track.sample_rate as f64;
        let cue_ang = (cue_secs as f32 * 0.5555 * TAU).rem_euclid(TAU);
        let c0 = Pos2::new(
            center.x + cue_ang.cos() * (lcd_r + 3.0),
            center.y + cue_ang.sin() * (lcd_r + 3.0),
        );
        let c1 = Pos2::new(
            center.x + cue_ang.cos() * (top_platter_r * 0.72),
            center.y + cue_ang.sin() * (top_platter_r * 0.72),
        );
        p.line_segment(
            [c0, c1],
            Stroke::new(2.2_f32, Color32::from_rgb(255, 167, 38)),
        );
    }

    p.circle_filled(center, lcd_r, Color32::from_rgb(7, 9, 12));
    p.circle_stroke(
        center,
        lcd_r,
        Stroke::new(1.5_f32, Color32::from_rgb(65, 72, 84)),
    );

    for s in 0..12 {
        let a0 = angle + (s as f32 / 12.0) * (PI * 0.8);
        let a1 = angle + ((s + 1) as f32 / 12.0) * (PI * 0.8);
        p.line_segment(
            [
                Pos2::new(
                    center.x + a0.cos() * (lcd_r * 0.86),
                    center.y + a0.sin() * (lcd_r * 0.86),
                ),
                Pos2::new(
                    center.x + a1.cos() * (lcd_r * 0.86),
                    center.y + a1.sin() * (lcd_r * 0.86),
                ),
            ],
            Stroke::new(2.8_f32, accent),
        );
    }

    p.text(
        Pos2::new(center.x, center.y - lcd_r * 0.22),
        egui::Align2::CENTER_CENTER,
        format!("{:.2}", deck.effective_bpm()),
        egui::FontId::monospace((lcd_r * 0.30).clamp(11.0, 17.5)),
        Color32::WHITE,
    );
    p.text(
        Pos2::new(center.x, center.y + lcd_r * 0.12),
        egui::Align2::CENTER_CENTER,
        format!("{:+.2}%", (deck.speed + deck.pitch_bend - 1.0) * 100.0),
        egui::FontId::monospace((lcd_r * 0.20).clamp(8.5, 11.5)),
        accent,
    );
    p.text(
        Pos2::new(center.x, center.y + lcd_r * 0.40),
        egui::Align2::CENTER_CENTER,
        format!(
            "{} {}",
            if deck.vinyl_mode { "VINYL" } else { "CDJ" },
            if deck.master_tempo { "MT" } else { "" }
        ),
        egui::FontId::monospace((lcd_r * 0.16).clamp(7.5, 9.5)),
        Color32::from_rgb(255, 110, 110),
    );
}

#[allow(clippy::too_many_arguments)]
fn render_djm_a10_unit(
    ui: &mut egui::Ui,
    area: Rect,
    mixer: &mut audio::MixerState,
    dj_name: &str,
    partner: &PartnerInfo,
    chat_input: &mut String,
    chat_log: &mut Vec<String>,
    client: &Option<OnlineB2bClient>,
    tap_times_fx: &mut Vec<Instant>,
    status_dirty: &mut bool,
) {
    let total_w = area.width();

    // === HEADER BAR (24px) ===
    let hdr_h = 24.0;
    let hdr_rect = Rect::from_min_size(area.min, Vec2::new(total_w, hdr_h));
    ui.painter().text(
        Pos2::new(hdr_rect.left() + 4.0, hdr_rect.center().y),
        egui::Align2::LEFT_CENTER,
        "DJM-A10",
        egui::FontId::monospace(11.5),
        Color32::from_rgb(235, 180, 75),
    );
    let mut hx = hdr_rect.left() + 68.0;
    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(hx, hdr_rect.top() + 3.0), Vec2::new(50.0, 18.0)),
        Id::new("mix_band"),
        if mixer.four_band_mode { "4-BAND" } else { "3-BAND" },
        Color32::from_rgb(36, 35, 40),
        Color32::WHITE,
        Color32::from_rgb(76, 68, 52),
        8.2,
    )
    .clicked()
    {
        mixer.four_band_mode = !mixer.four_band_mode;
    }
    hx += 54.0;
    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(hx, hdr_rect.top() + 3.0), Vec2::new(34.0, 18.0)),
        Id::new("mix_iso"),
        if mixer.isolator_mode { "ISO" } else { "EQ" },
        if mixer.isolator_mode {
            Color32::from_rgb(235, 180, 75)
        } else {
            Color32::from_rgb(36, 35, 40)
        },
        if mixer.isolator_mode {
            Color32::BLACK
        } else {
            Color32::WHITE
        },
        Color32::from_rgb(76, 68, 52),
        8.2,
    )
    .clicked()
    {
        mixer.isolator_mode = !mixer.isolator_mode;
    }
    hx += 38.0;
    let xf_lbl = format!("XF:{}", mixer.xf_curve.label());
    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(hx, hdr_rect.top() + 3.0), Vec2::new(66.0, 18.0)),
        Id::new("mix_xfc"),
        &xf_lbl,
        Color32::from_rgb(36, 35, 40),
        Color32::from_rgb(0, 212, 255),
        Color32::from_rgb(50, 70, 82),
        8.2,
    )
    .clicked()
    {
        mixer.xf_curve = match mixer.xf_curve {
            CrossfaderCurve::Thru => CrossfaderCurve::Smooth,
            CrossfaderCurve::Smooth => CrossfaderCurve::Cut,
            CrossfaderCurve::Cut => CrossfaderCurve::Thru,
        };
    }

    // === BOTTOM CROSSFADER & B2B BOOTH BAY (76px) ===
    let bot_h = 76.0;
    let bot_rect = Rect::from_min_size(
        Pos2::new(area.left(), area.bottom() - bot_h),
        Vec2::new(total_w, bot_h),
    );

    // === MAIN 4-COLUMN STRIPS ===
    let strips_top = hdr_rect.bottom() + 4.0;
    let strips_h = (bot_rect.top() - strips_top - 5.0).max(240.0);

    let gap = 4.0;
    let usable_w = total_w - gap * 3.0;
    let c1_w = (usable_w * 0.215).clamp(96.0, 126.0);
    let ch_w = (usable_w * 0.18).clamp(80.0, 102.0);
    let c4_w = (usable_w - c1_w - ch_w * 2.0).max(175.0);

    let r_cfx = Rect::from_min_size(Pos2::new(area.left(), strips_top), Vec2::new(c1_w, strips_h));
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

    for r in [r_cfx, r_ch1, r_ch2, r_mst] {
        ui.painter()
            .rect_filled(r, 4.0, Color32::from_rgb(18, 19, 22));
        ui.painter()
            .rect_stroke(r, 4.0, Stroke::new(0.9_f32, Color32::from_rgb(48, 46, 50)));
    }

    // === COL 1: SOUND COLOR FX + PARTNER B2B + HEADPHONES ===
    {
        let ci = r_cfx.shrink(5.0);
        let mut cy = ci.top();

        ui.painter().text(
            Pos2::new(ci.center().x, cy + 7.0),
            egui::Align2::CENTER_CENTER,
            "COLOR FX",
            egui::FontId::proportional(8.5),
            Color32::from_rgb(0, 229, 255),
        );
        cy += 15.0;

        let cg = 3.0;
        let cbw = (ci.width() - cg) * 0.5;
        let cbh = ((ci.height() * 0.24) / 3.0).clamp(20.0, 32.0);
        for (i, fx) in ColorFxType::ALL.iter().enumerate() {
            let col = i % 2;
            let row = i / 2;
            let brect = Rect::from_min_size(
                Pos2::new(ci.left() + col as f32 * (cbw + cg), cy + row as f32 * (cbh + cg)),
                Vec2::new(cbw, cbh),
            );
            let active = mixer.color_fx_type == *fx;
            let short = match fx {
                ColorFxType::DubEcho => "ECHO",
                _ => fx.label(),
            };
            if draw_hw_button_at(
                ui,
                brect,
                Id::new(("cfx", i)),
                short,
                if active {
                    Color32::from_rgb(0, 229, 255)
                } else {
                    Color32::from_rgb(30, 32, 38)
                },
                if active {
                    Color32::BLACK
                } else {
                    Color32::LIGHT_GRAY
                },
                if active {
                    Color32::from_rgb(130, 245, 255)
                } else {
                    Color32::from_rgb(56, 58, 66)
                },
                7.6,
            )
            .clicked()
            {
                mixer.color_fx_type = *fx;
            }
        }
        cy += (cbh + cg) * 3.0 + 8.0;

        let pk_h = (ci.height() * 0.16).clamp(46.0, 72.0);
        render_rotary_knob_at(
            ui,
            Rect::from_min_size(Pos2::new(ci.left(), cy), Vec2::new(ci.width(), pk_h)),
            Id::new("cfx_param"),
            "PARAMETER",
            &mut mixer.color_fx_param,
            0.0..=1.0,
            0.5,
            Color32::from_rgb(0, 229, 255),
        );
        cy += pk_h + 6.0;

        ui.painter().line_segment(
            [Pos2::new(ci.left() + 4.0, cy), Pos2::new(ci.right() - 4.0, cy)],
            Stroke::new(0.8_f32, Color32::from_rgb(48, 46, 50)),
        );
        cy += 6.0;
        ui.painter().text(
            Pos2::new(ci.center().x, cy + 5.0),
            egui::Align2::CENTER_CENTER,
            "B2B RETURN",
            egui::FontId::proportional(7.8),
            Color32::from_rgb(200, 192, 180),
        );
        cy += 12.0;

        let p_knob_h = (ci.height() * 0.15).clamp(42.0, 64.0);
        render_rotary_knob_at(
            ui,
            Rect::from_min_size(
                Pos2::new(ci.left(), cy),
                Vec2::new(ci.width() - 16.0, p_knob_h),
            ),
            Id::new("b2b_vol"),
            "LEVEL",
            &mut mixer.partner_volume,
            0.0..=1.5,
            1.0,
            Color32::from_rgb(0, 230, 118),
        );
        draw_led_meter_at(
            ui,
            Rect::from_min_size(
                Pos2::new(ci.right() - 10.0, cy + 4.0),
                Vec2::new(8.0, p_knob_h - 14.0),
            ),
            mixer.partner_peak,
            10,
        );
        cy += p_knob_h + 6.0;

        let hp_block_h = 84.0;
        let hp_top = (ci.bottom() - hp_block_h).max(cy + 4.0);
        ui.painter().line_segment(
            [
                Pos2::new(ci.left() + 4.0, hp_top),
                Pos2::new(ci.right() - 4.0, hp_top),
            ],
            Stroke::new(0.8_f32, Color32::from_rgb(48, 46, 50)),
        );
        ui.painter().text(
            Pos2::new(ci.center().x, hp_top + 10.0),
            egui::Align2::CENTER_CENTER,
            "HEADPHONES",
            egui::FontId::proportional(7.8),
            Color32::from_rgb(235, 180, 75),
        );
        let hpw = (ci.width() - 3.0) * 0.5;
        let hp_kh = (ci.bottom() - (hp_top + 20.0)).clamp(38.0, 56.0);
        render_rotary_knob_at(
            ui,
            Rect::from_min_size(Pos2::new(ci.left(), hp_top + 20.0), Vec2::new(hpw, hp_kh)),
            Id::new("hp_mix"),
            "MIX",
            &mut mixer.headphone_mix,
            0.0..=1.0,
            0.5,
            Color32::from_rgb(255, 193, 7),
        );
        render_rotary_knob_at(
            ui,
            Rect::from_min_size(
                Pos2::new(ci.left() + hpw + 3.0, hp_top + 20.0),
                Vec2::new(hpw, hp_kh),
            ),
            Id::new("hp_lvl"),
            "LEVEL",
            &mut mixer.headphone_level,
            0.0..=1.5,
            1.0,
            Color32::from_rgb(255, 193, 7),
        );
    }

    // === COL 2 & 3: CH 1 & CH 2 ===
    render_djm_a10_channel_at(
        ui,
        r_ch1,
        "1",
        "A",
        Color32::from_rgb(0, 212, 255),
        &mut mixer.deck_a,
        &mut mixer.cue_a,
        mixer.four_band_mode,
    );
    render_djm_a10_channel_at(
        ui,
        r_ch2,
        "2",
        "B",
        Color32::from_rgb(255, 82, 82),
        &mut mixer.deck_b,
        &mut mixer.cue_b,
        mixer.four_band_mode,
    );

    // === COL 4: MASTER / 3-BAND ISOLATOR / BEAT FX OLED / X-PAD / 3x3 FX MATRIX ===
    {
        let mi = r_mst.shrink(6.0);
        let mut my = mi.top();

        ui.painter().text(
            Pos2::new(mi.left() + 2.0, my + 8.0),
            egui::Align2::LEFT_CENTER,
            "MASTER ISOLATOR",
            egui::FontId::proportional(8.2),
            Color32::from_rgb(235, 180, 75),
        );
        if draw_hw_button_at(
            ui,
            Rect::from_min_size(Pos2::new(mi.right() - 42.0, my), Vec2::new(42.0, 16.0)),
            Id::new("mst_iso_btn"),
            if mixer.master_iso_on { "ISO ON" } else { "ISO OFF" },
            if mixer.master_iso_on {
                Color32::from_rgb(235, 180, 75)
            } else {
                Color32::from_rgb(32, 32, 36)
            },
            if mixer.master_iso_on {
                Color32::BLACK
            } else {
                Color32::GRAY
            },
            Color32::from_rgb(80, 68, 42),
            7.2,
        )
        .clicked()
        {
            mixer.master_iso_on = !mixer.master_iso_on;
        }
        my += 20.0;

        let meter_block_w = 24.0;
        let iso_area_w = (mi.width() - meter_block_w - 6.0).max(120.0);
        let ik_w = iso_area_w / 3.0;
        let ik_h = (mi.height() * 0.14).clamp(42.0, 60.0);
        render_rotary_knob_at(
            ui,
            Rect::from_min_size(Pos2::new(mi.left(), my), Vec2::new(ik_w, ik_h)),
            Id::new("iso_low"),
            "LOW",
            &mut mixer.master_iso_low,
            0.0..=1.6,
            1.0,
            Color32::from_rgb(255, 193, 7),
        );
        render_rotary_knob_at(
            ui,
            Rect::from_min_size(Pos2::new(mi.left() + ik_w, my), Vec2::new(ik_w, ik_h)),
            Id::new("iso_mid"),
            "MID",
            &mut mixer.master_iso_mid,
            0.0..=1.6,
            1.0,
            Color32::from_rgb(255, 193, 7),
        );
        render_rotary_knob_at(
            ui,
            Rect::from_min_size(Pos2::new(mi.left() + ik_w * 2.0, my), Vec2::new(ik_w, ik_h)),
            Id::new("iso_hi"),
            "HIGH",
            &mut mixer.master_iso_hi,
            0.0..=1.6,
            1.0,
            Color32::from_rgb(255, 193, 7),
        );
        let m_left_x = mi.right() - meter_block_w;
        draw_led_meter_at(
            ui,
            Rect::from_min_size(Pos2::new(m_left_x, my + 2.0), Vec2::new(9.5, ik_h - 10.0)),
            mixer.master_peak_l,
            12,
        );
        draw_led_meter_at(
            ui,
            Rect::from_min_size(Pos2::new(m_left_x + 12.0, my + 2.0), Vec2::new(9.5, ik_h - 10.0)),
            mixer.master_peak_r,
            12,
        );
        ui.painter().text(
            Pos2::new(m_left_x + 11.0, my + ik_h - 2.0),
            egui::Align2::CENTER_CENTER,
            "L  R",
            egui::FontId::monospace(6.8),
            Color32::GRAY,
        );
        my += ik_h + 7.0;

        let bpm_a = mixer.deck_a.effective_bpm();
        let bpm_b = mixer.deck_b.effective_bpm();
        let oled_bpm = match mixer.beat_fx.target {
            FxTarget::Ch1 if bpm_a > 0.0 => bpm_a,
            FxTarget::Ch2 if bpm_b > 0.0 => bpm_b,
            _ if mixer.master_deck_is_b && bpm_b > 0.0 => bpm_b,
            _ if bpm_a > 0.0 => bpm_a,
            _ if bpm_b > 0.0 => bpm_b,
            _ => 128.0,
        };
        let oled_h = 46.0;
        let oled_rect = Rect::from_min_size(Pos2::new(mi.left(), my), Vec2::new(mi.width(), oled_h));
        {
            let op = ui.painter();
            op.rect_filled(oled_rect, 4.0, Color32::from_rgb(5, 7, 10));
            op.rect_stroke(
                oled_rect,
                4.0,
                Stroke::new(
                    1.2_f32,
                    if mixer.beat_fx.enabled {
                        Color32::from_rgb(255, 193, 7)
                    } else {
                        Color32::from_rgb(65, 70, 82)
                    },
                ),
            );
            op.text(
                Pos2::new(oled_rect.left() + 8.0, oled_rect.top() + 13.0),
                egui::Align2::LEFT_CENTER,
                mixer.beat_fx.fx_type.label(),
                egui::FontId::monospace(12.5),
                Color32::from_rgb(255, 193, 7),
            );
            op.text(
                Pos2::new(oled_rect.right() - 8.0, oled_rect.top() + 13.0),
                egui::Align2::RIGHT_CENTER,
                format!("{:.1} BPM", oled_bpm),
                egui::FontId::monospace(9.5),
                Color32::from_rgb(0, 229, 255),
            );
            op.text(
                Pos2::new(oled_rect.left() + 8.0, oled_rect.top() + 29.0),
                egui::Align2::LEFT_CENTER,
                format!(
                    "BEAT {:.3}  •  CH {}",
                    mixer.beat_fx.beat_div,
                    mixer.beat_fx.target.label()
                ),
                egui::FontId::monospace(8.5),
                Color32::WHITE,
            );
            let bar_rect = Rect::from_min_max(
                Pos2::new(oled_rect.left() + 8.0, oled_rect.bottom() - 8.0),
                Pos2::new(oled_rect.right() - 8.0, oled_rect.bottom() - 4.0),
            );
            op.rect_filled(bar_rect, 2.0, Color32::from_rgb(24, 28, 36));
            op.rect_filled(
                Rect::from_min_size(
                    bar_rect.min,
                    Vec2::new(
                        bar_rect.width() * mixer.beat_fx.depth.clamp(0.0, 1.0),
                        bar_rect.height(),
                    ),
                ),
                2.0,
                Color32::from_rgb(255, 193, 7),
            );
        }
        my += oled_h + 7.0;

        ui.painter().text(
            Pos2::new(mi.center().x, my + 4.0),
            egui::Align2::CENTER_CENTER,
            "X-PAD BEAT",
            egui::FontId::proportional(7.5),
            Color32::GRAY,
        );
        my += 10.0;
        let xpad_divs: [(&str, f32); 6] = [
            ("1/8", 0.125),
            ("1/4", 0.25),
            ("1/2", 0.5),
            ("1", 1.0),
            ("2", 2.0),
            ("4", 4.0),
        ];
        let xgw = (mi.width() - 10.0) / 6.0;
        for (i, &(label, div)) in xpad_divs.iter().enumerate() {
            let xrect = Rect::from_min_size(
                Pos2::new(mi.left() + i as f32 * (xgw + 2.0), my),
                Vec2::new(xgw, 21.0),
            );
            let active = (mixer.beat_fx.beat_div - div).abs() < 0.01;
            let resp = draw_hw_button_at(
                ui,
                xrect,
                Id::new(("xpad", i)),
                label,
                if active {
                    Color32::from_rgb(0, 212, 255)
                } else {
                    Color32::from_rgb(26, 28, 34)
                },
                if active {
                    Color32::BLACK
                } else {
                    Color32::LIGHT_GRAY
                },
                Color32::from_rgb(52, 62, 72),
                8.0,
            );
            if resp.clicked() || (resp.hovered() && ui.input(|i| i.pointer.primary_down())) {
                mixer.beat_fx.beat_div = div;
            }
        }
        my += 26.0;

        let fw3 = (mi.width() - 6.0) / 3.0;
        for (i, (lbl, flag)) in [
            ("FX LOW", &mut mixer.beat_fx.freq_low),
            ("FX MID", &mut mixer.beat_fx.freq_mid),
            ("FX HI", &mut mixer.beat_fx.freq_hi),
        ]
        .into_iter()
        .enumerate()
        {
            let frect = Rect::from_min_size(
                Pos2::new(mi.left() + i as f32 * (fw3 + 3.0), my),
                Vec2::new(fw3, 18.0),
            );
            if draw_hw_button_at(
                ui,
                frect,
                Id::new(("fxfreq", i)),
                lbl,
                if *flag {
                    Color32::from_rgb(0, 229, 255)
                } else {
                    Color32::from_rgb(26, 28, 34)
                },
                if *flag { Color32::BLACK } else { Color32::GRAY },
                Color32::from_rgb(48, 66, 74),
                7.6,
            )
            .clicked()
            {
                *flag = !*flag;
            }
        }
        my += 24.0;

        ui.painter().text(
            Pos2::new(mi.center().x, my + 4.0),
            egui::Align2::CENTER_CENTER,
            "BEAT FX SELECT",
            egui::FontId::proportional(7.5),
            Color32::GRAY,
        );
        my += 10.0;
        let fx_bh = ((mi.bottom() - my - 104.0) / 3.0).clamp(18.0, 30.0);
        for (i, fx) in BeatFxType::ALL.iter().enumerate() {
            let col = i % 3;
            let row = i / 3;
            let brect = Rect::from_min_size(
                Pos2::new(mi.left() + col as f32 * (fw3 + 3.0), my + row as f32 * (fx_bh + 3.0)),
                Vec2::new(fw3, fx_bh),
            );
            let active = mixer.beat_fx.fx_type == *fx;
            if draw_hw_button_at(
                ui,
                brect,
                Id::new(("bfx_sel", i)),
                fx.label(),
                if active {
                    Color32::from_rgb(255, 167, 38)
                } else {
                    Color32::from_rgb(28, 29, 34)
                },
                if active {
                    Color32::BLACK
                } else {
                    Color32::LIGHT_GRAY
                },
                if active {
                    Color32::from_rgb(255, 220, 120)
                } else {
                    Color32::from_rgb(52, 52, 58)
                },
                7.5,
            )
            .clicked()
            {
                mixer.beat_fx.fx_type = *fx;
            }
        }
        my += (fx_bh + 3.0) * 3.0 + 6.0;

        let cw4 = (mi.width() - 9.0) / 4.0;
        for (i, target) in [FxTarget::Ch1, FxTarget::Ch2, FxTarget::Ch12, FxTarget::Master]
            .iter()
            .enumerate()
        {
            let crect = Rect::from_min_size(
                Pos2::new(mi.left() + i as f32 * (cw4 + 3.0), my),
                Vec2::new(cw4, 19.0),
            );
            let active = mixer.beat_fx.target == *target;
            if draw_hw_button_at(
                ui,
                crect,
                Id::new(("fx_tgt", i)),
                target.label(),
                if active {
                    Color32::from_rgb(255, 167, 38)
                } else {
                    Color32::from_rgb(28, 29, 34)
                },
                if active { Color32::BLACK } else { Color32::GRAY },
                Color32::from_rgb(64, 58, 46),
                8.0,
            )
            .clicked()
            {
                mixer.beat_fx.target = *target;
            }
        }

        let foot_h = (mi.bottom() - (my + 24.0)).clamp(48.0, 72.0);
        let foot_y = mi.bottom() - foot_h;
        let depth_w = mi.width() * 0.34;
        let tap_w = mi.width() * 0.28;
        let on_w = mi.width() - depth_w - tap_w - 8.0;

        render_rotary_knob_at(
            ui,
            Rect::from_min_size(Pos2::new(mi.left(), foot_y), Vec2::new(depth_w, foot_h)),
            Id::new("fx_depth"),
            "LEVEL/DEPTH",
            &mut mixer.beat_fx.depth,
            0.0..=1.0,
            0.5,
            Color32::from_rgb(255, 193, 7),
        );

        let tap_rect = Rect::from_center_size(
            Pos2::new(mi.left() + depth_w + 4.0 + tap_w * 0.5, foot_y + foot_h * 0.5),
            Vec2::splat(foot_h.min(tap_w) * 0.88),
        );
        if draw_round_transport_btn_at(
            ui,
            tap_rect,
            Id::new("fx_tap_btn"),
            "TAP",
            Color32::from_rgb(255, 193, 7),
            false,
        ) {
            let now = Instant::now();
            if let Some(&last) = tap_times_fx.last() {
                if now.duration_since(last).as_secs_f32() > 2.0 {
                    tap_times_fx.clear();
                }
            }
            tap_times_fx.push(now);
        }

        let on_rect = Rect::from_min_size(
            Pos2::new(mi.right() - on_w, foot_y + foot_h * 0.14),
            Vec2::new(on_w, foot_h * 0.72),
        );
        if draw_hw_button_at(
            ui,
            on_rect,
            Id::new("fx_on_btn"),
            if mixer.beat_fx.enabled { "ON" } else { "OFF" },
            if mixer.beat_fx.enabled {
                Color32::from_rgb(255, 215, 0)
            } else {
                Color32::from_rgb(38, 40, 48)
            },
            if mixer.beat_fx.enabled {
                Color32::BLACK
            } else {
                Color32::WHITE
            },
            if mixer.beat_fx.enabled {
                Color32::from_rgb(255, 240, 140)
            } else {
                Color32::from_rgb(76, 72, 60)
            },
            11.0,
        )
        .clicked()
        {
            mixer.beat_fx.enabled = !mixer.beat_fx.enabled;
        }
    }

    // === BOTTOM BAY: HARDWARE CROSSFADER + B2B BOOTH SYNC + CHAT ===
    ui.painter()
        .rect_filled(bot_rect, 4.0, Color32::from_rgb(17, 18, 21));
    ui.painter().rect_stroke(
        bot_rect,
        4.0,
        Stroke::new(0.8_f32, Color32::from_rgb(44, 44, 48)),
    );

    let bi = bot_rect.shrink2(Vec2::new(8.0, 4.0));
    let xf_row_h = 24.0;
    ui.painter().text(
        Pos2::new(bi.left() + 6.0, bi.top() + xf_row_h * 0.5),
        egui::Align2::CENTER_CENTER,
        "A",
        egui::FontId::monospace(11.0),
        Color32::from_rgb(0, 212, 255),
    );
    let xf_rect = Rect::from_min_size(
        Pos2::new(bi.left() + 18.0, bi.top()),
        Vec2::new((bi.width() - 78.0).max(80.0), xf_row_h),
    );
    render_hardware_h_crossfader_at(ui, xf_rect, Id::new("mix_xf"), &mut mixer.crossfader);
    ui.painter().text(
        Pos2::new(xf_rect.right() + 10.0, bi.top() + xf_row_h * 0.5),
        egui::Align2::CENTER_CENTER,
        "B",
        egui::FontId::monospace(11.0),
        Color32::from_rgb(255, 82, 82),
    );
    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(bi.right() - 36.0, bi.top() + 3.0), Vec2::new(36.0, 18.0)),
        Id::new("mix_xf_ctr"),
        "CTR",
        Color32::from_rgb(34, 35, 40),
        Color32::LIGHT_GRAY,
        Color32::from_rgb(64, 66, 72),
        8.0,
    )
    .clicked()
    {
        mixer.crossfader = 0.0;
    }

    let s_y = bi.top() + 27.0;
    let status_txt = if let Some(last) = chat_log.last() {
        format!("● {last}")
    } else if partner.is_playing {
        format!("● {} ({:.1} BPM) — {}", partner.name, partner.bpm, partner.track_title)
    } else {
        format!("○ {} ({:.1} BPM)", partner.name, partner.bpm)
    };
    let status_col = if partner.is_playing {
        Color32::from_rgb(0, 230, 118)
    } else {
        Color32::from_rgb(160, 165, 175)
    };
    let status_clip =
        Rect::from_min_size(Pos2::new(bi.left(), s_y), Vec2::new(bi.width() - 68.0, 16.0));
    ui.painter_at(status_clip).text(
        Pos2::new(status_clip.left() + 2.0, status_clip.center().y),
        egui::Align2::LEFT_CENTER,
        status_txt,
        egui::FontId::proportional(8.8),
        status_col,
    );
    if draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(bi.right() - 62.0, s_y), Vec2::new(62.0, 16.0)),
        Id::new("sync_b2b"),
        "SYNC B2B",
        Color32::from_rgb(32, 46, 54),
        Color32::from_rgb(0, 229, 255),
        Color32::from_rgb(0, 150, 180),
        7.8,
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

    let chat_y = bi.bottom() - 21.0;
    let send_w = 50.0;
    let edit_rect = Rect::from_min_size(
        Pos2::new(bi.left(), chat_y),
        Vec2::new((bi.width() - send_w - 5.0).max(80.0), 20.0),
    );
    let edit_resp = ui.put(
        edit_rect,
        egui::TextEdit::singleline(chat_input)
            .desired_width(edit_rect.width())
            .hint_text("Booth chat..."),
    );
    let enter_pressed = edit_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    let send_clicked = draw_hw_button_at(
        ui,
        Rect::from_min_size(Pos2::new(bi.right() - send_w, chat_y), Vec2::new(send_w, 20.0)),
        Id::new("chat_send"),
        "Kirim",
        Color32::from_rgb(44, 46, 54),
        Color32::WHITE,
        Color32::from_rgb(80, 84, 96),
        8.5,
    )
    .clicked();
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
}

#[allow(clippy::too_many_arguments)]
fn render_djm_a10_channel_at(
    ui: &mut egui::Ui,
    rect: Rect,
    ch_num: &str,
    assign_lbl: &str,
    accent: Color32,
    deck: &mut DeckState,
    cue_active: &mut bool,
    four_band_mode: bool,
) {
    let ci = rect.shrink(4.0);
    let mut y = ci.top();

    ui.painter().text(
        Pos2::new(ci.center().x, y + 8.0),
        egui::Align2::CENTER_CENTER,
        format!("CH {ch_num}"),
        egui::FontId::monospace(10.5),
        accent,
    );
    y += 18.0;

    let knob_count = if four_band_mode { 7 } else { 6 };
    let fixed_bottom_h = 20.0 + 24.0 + 18.0;
    let avail_after_fixed = (ci.bottom() - y - fixed_bottom_h).max(160.0);
    let knob_h = ((avail_after_fixed * 0.62) / knob_count as f32).clamp(30.0, 54.0);

    let mut draw_ch_knob = |tag: &str,
                            label: &str,
                            val: &mut f32,
                            range: std::ops::RangeInclusive<f32>,
                            def: f32,
                            col: Color32| {
        render_rotary_knob_at(
            ui,
            Rect::from_min_size(Pos2::new(ci.left(), y), Vec2::new(ci.width(), knob_h)),
            Id::new(("ch", ch_num, tag)),
            label,
            val,
            range,
            def,
            col,
        );
        y += knob_h + 1.0;
    };

    draw_ch_knob("trim", "TRIM", &mut deck.trim, 0.2..=1.8, 1.0, accent);
    draw_ch_knob("hi", "HI", &mut deck.eq_high, 0.0..=2.0, 1.0, accent);
    if four_band_mode {
        draw_ch_knob("hm", "HI-MID", &mut deck.eq_hi_mid, 0.0..=2.0, 1.0, accent);
    }
    draw_ch_knob(
        "lm",
        if four_band_mode { "LO-MID" } else { "MID" },
        &mut deck.eq_low_mid,
        0.0..=2.0,
        1.0,
        accent,
    );
    draw_ch_knob("lo", "LOW", &mut deck.eq_low, 0.0..=2.0, 1.0, accent);
    draw_ch_knob(
        "cmp",
        "COMP",
        &mut deck.compressor,
        0.0..=1.0,
        0.0,
        Color32::from_rgb(255, 193, 7),
    );
    draw_ch_knob(
        "clr",
        "COLOR",
        &mut deck.color_fx,
        -1.0..=1.0,
        0.0,
        Color32::from_rgb(0, 229, 255),
    );

    y += 2.0;

    let kw3 = (ci.width() - 4.0) / 3.0;
    for (i, (lbl, flag)) in [
        ("KH", &mut deck.kill_hi),
        ("KM", &mut deck.kill_mid),
        ("KL", &mut deck.kill_low),
    ]
    .into_iter()
    .enumerate()
    {
        let krect = Rect::from_min_size(
            Pos2::new(ci.left() + i as f32 * (kw3 + 2.0), y),
            Vec2::new(kw3, 15.0),
        );
        if draw_hw_button_at(
            ui,
            krect,
            Id::new(("ch_kill", ch_num, i)),
            lbl,
            if *flag {
                Color32::from_rgb(220, 38, 38)
            } else {
                Color32::from_rgb(28, 30, 36)
            },
            if *flag { Color32::WHITE } else { Color32::GRAY },
            Color32::from_rgb(56, 54, 58),
            7.0,
        )
        .clicked()
        {
            *flag = !*flag;
        }
    }
    y += 19.0;

    let cue_rect = Rect::from_min_size(
        Pos2::new(ci.left() + 4.0, y),
        Vec2::new(ci.width() - 8.0, 20.0),
    );
    if draw_hw_button_at(
        ui,
        cue_rect,
        Id::new(("ch_cue", ch_num)),
        "CUE",
        if *cue_active {
            Color32::from_rgb(255, 167, 38)
        } else {
            Color32::from_rgb(30, 32, 38)
        },
        if *cue_active {
            Color32::BLACK
        } else {
            Color32::LIGHT_GRAY
        },
        if *cue_active {
            Color32::from_rgb(255, 220, 120)
        } else {
            Color32::from_rgb(66, 64, 62)
        },
        8.5,
    )
    .clicked()
    {
        *cue_active = !*cue_active;
    }
    y += 24.0;

    let assign_h = 16.0;
    let rem_h = (ci.bottom() - y - assign_h - 4.0).max(56.0);
    let fader_h = rem_h.clamp(68.0, 205.0);
    let fader_y = y + (rem_h - fader_h) * 0.5;
    let meter_w = 9.0;
    let fader_w = (ci.width() - meter_w - 6.0).clamp(38.0, 68.0);

    let fader_rect = Rect::from_min_size(
        Pos2::new(ci.left() + 1.0, fader_y),
        Vec2::new(fader_w, fader_h),
    );
    render_hardware_v_fader_at(
        ui,
        fader_rect,
        Id::new(("ch_fader", ch_num)),
        &mut deck.volume,
        0.0..=1.0,
        0.85,
        accent,
        false,
        true,
    );
    let meter_rect = Rect::from_min_size(
        Pos2::new(fader_rect.right() + 4.0, fader_y + 6.0),
        Vec2::new(meter_w, fader_h - 12.0),
    );
    draw_led_meter_at(ui, meter_rect, deck.channel_peak, 14);

    ui.painter().text(
        Pos2::new(ci.center().x, ci.bottom() - 7.0),
        egui::Align2::CENTER_CENTER,
        format!("◀ {assign_lbl} ▶"),
        egui::FontId::monospace(7.5),
        accent,
    );
}
