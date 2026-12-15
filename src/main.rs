#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod net;

use audio::{decode_audio_file, AudioEngine, DeckState};
use eframe::egui::{self, Color32, Key, Pos2, Rect, Sense, Stroke, Vec2};
use net::{NetEvent, OnlineB2bClient, RoomSignal};
use std::f32::consts::TAU;
use std::time::Instant;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1240.0, 740.0])
            .with_min_inner_size([1024.0, 620.0])
            .with_title("ndeejay — Native Online B2B Studio"),
        ..Default::default()
    };

    eframe::run_native(
        "ndeejay",
        options,
        Box::new(|_cc| Ok(Box::new(NdeejayApp::new()))),
    )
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
        match AudioEngine::new() {
            Ok(engine) => Self {
                engine: Some(engine),
                status_msg: "ndeejay Native Ready — Muat lagu atau hubungkan ke Online B2B Room"
                    .to_string(),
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

    fn load_file_to_deck(&mut self, is_deck_a: bool) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Audio Files", &["mp3", "wav", "flac", "ogg", "m4a"])
            .pick_file()
        else {
            return;
        };

        match decode_audio_file(&path) {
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
        visuals.panel_fill = Color32::from_rgb(13, 16, 23);
        ctx.set_visuals(visuals);

        let mut load_a = false;
        let mut load_b = false;
        let mut any_playing = false;
        let mut status_dirty = false;

        // === TOP BAR: ONLINE B2B ROOM CONNECTION ===
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.heading(
                    egui::RichText::new("ndeejay // NATIVE B2B")
                        .color(Color32::from_rgb(0, 229, 255))
                        .strong(),
                );
                ui.separator();

                ui.label("Nama:");
                ui.add(egui::TextEdit::singleline(&mut self.dj_name).desired_width(85.0));

                ui.label("Relay:");
                ui.add(egui::TextEdit::singleline(&mut self.relay_url).desired_width(185.0));

                ui.label("Room:");
                ui.add(egui::TextEdit::singleline(&mut self.room_code).desired_width(90.0));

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
                        "● LIVE ONLINE"
                    } else {
                        "● CONNECTING..."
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
                        self.status_msg = "Keluar dari B2B Online Room.".to_string();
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

            ui.add_space(3.0);
            ui.label(
                egui::RichText::new(&self.status_msg)
                    .size(12.0)
                    .color(Color32::from_rgb(165, 178, 200)),
            );
            ui.add_space(4.0);
        });

        // === CENTRAL PANEL ===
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

            let bpm_a = mixer.deck_a.effective_bpm();
            let bpm_b = mixer.deck_b.effective_bpm();

            ui.columns(3, |cols| {
                // === DECK A ===
                cols[0].group(|ui| {
                    let (req_load, changed) = render_deck_ui(
                        ui,
                        "DECK A",
                        Color32::from_rgb(0, 229, 255),
                        &mut mixer.deck_a,
                        bpm_b,
                    );
                    if req_load {
                        load_a = true;
                    }
                    if changed {
                        status_dirty = true;
                    }
                });

                // === CENTER MIXER + PARTNER STREAM + CHAT ===
                cols[1].group(|ui| {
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

                    ui.add_space(6.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            egui::RichText::new("CROSSFADER")
                                .strong()
                                .size(11.5)
                                .color(Color32::LIGHT_GRAY),
                        );
                        ui.spacing_mut().slider_width = 230.0;
                        ui.add(
                            egui::Slider::new(&mut mixer.crossfader, -1.0..=1.0)
                                .show_value(false),
                        );
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("A")
                                    .color(Color32::from_rgb(0, 229, 255))
                                    .strong(),
                            );
                            ui.add_space(88.0);
                            if ui.small_button("CENTER").clicked() {
                                mixer.crossfader = 0.0;
                            }
                            ui.add_space(80.0);
                            ui.label(
                                egui::RichText::new("B")
                                    .color(Color32::from_rgb(255, 64, 129))
                                    .strong(),
                            );
                        });
                    });

                    ui.add_space(6.0);
                    ui.separator();

                    // === B2B PARTNER LIVE AUDIO MONITOR ===
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("B2B PARTNER STREAM")
                                .strong()
                                .size(12.0)
                                .color(Color32::from_rgb(0, 229, 255)),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new("SYNC PARTNER")
                                            .size(11.0)
                                            .strong()
                                            .color(Color32::WHITE),
                                    )
                                    .fill(Color32::from_rgb(255, 64, 129)),
                                )
                                .clicked()
                                && self.partner.bpm > 0.0
                            {
                                let target = if !mixer.deck_a.is_playing
                                    && mixer.deck_a.track.is_some()
                                {
                                    &mut mixer.deck_a
                                } else {
                                    &mut mixer.deck_b
                                };
                                if let Some(t) = &target.track {
                                    if t.base_bpm > 0.0 {
                                        target.speed =
                                            (self.partner.bpm / t.base_bpm).clamp(0.84, 1.16);
                                        status_dirty = true;
                                    }
                                }
                            }
                        });
                    });

                    ui.horizontal(|ui| {
                        let status_dot = if self.partner.is_playing {
                            ("● LIVE", Color32::from_rgb(0, 230, 118))
                        } else {
                            ("○ IDLE", Color32::GRAY)
                        };
                        ui.label(
                            egui::RichText::new(status_dot.0)
                                .color(status_dot.1)
                                .strong()
                                .size(11.5),
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "{} • {} ({:.1} BPM)",
                                self.partner.name, self.partner.track_title, self.partner.bpm
                            ))
                            .size(11.5)
                            .color(Color32::LIGHT_GRAY),
                        );
                    });

                    // Partner VU Meter & Volume
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("IN:").size(11.0));
                        let bar_w = 130.0;
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::new(bar_w, 8.0), Sense::hover());
                        let p = ui.painter();
                        p.rect_filled(rect, 3.0, Color32::from_rgb(22, 27, 38));
                        let fill_w = (mixer.partner_peak * 2.2).clamp(0.0, 1.0) * bar_w;
                        p.rect_filled(
                            Rect::from_min_size(rect.min, Vec2::new(fill_w, 8.0)),
                            3.0,
                            Color32::from_rgb(0, 230, 118),
                        );
                        ui.add(
                            egui::Slider::new(&mut mixer.partner_volume, 0.0..=1.5)
                                .show_value(false),
                        );
                    });

                    ui.add_space(4.0);
                    ui.separator();

                    // === BOOTH CHAT ===
                    egui::ScrollArea::vertical()
                        .max_height(78.0)
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            for line in &self.chat_log {
                                ui.label(
                                    egui::RichText::new(line)
                                        .size(11.5)
                                        .color(Color32::LIGHT_GRAY),
                                );
                            }
                        });

                    ui.horizontal(|ui| {
                        let resp = ui.add(
                            egui::TextEdit::singleline(&mut self.chat_input)
                                .desired_width(ui.available_width() - 55.0)
                                .hint_text("Chat booth..."),
                        );
                        let send_clicked = ui.button("Kirim").clicked();
                        let enter_pressed =
                            resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if (send_clicked || enter_pressed) && !self.chat_input.trim().is_empty() {
                            let text = self.chat_input.trim().to_string();
                            self.chat_log.push(format!("{}: {text}", self.dj_name));
                            if let Some(client) = &self.client {
                                client.send_signal(RoomSignal::Chat {
                                    sender: self.dj_name.clone(),
                                    text,
                                });
                            }
                            self.chat_input.clear();
                        }
                    });
                });

                // === DECK B ===
                cols[2].group(|ui| {
                    let (req_load, changed) = render_deck_ui(
                        ui,
                        "DECK B",
                        Color32::from_rgb(255, 64, 129),
                        &mut mixer.deck_b,
                        bpm_a,
                    );
                    if req_load {
                        load_b = true;
                    }
                    if changed {
                        status_dirty = true;
                    }
                });
            });
        });

        if load_a {
            self.load_file_to_deck(true);
        }
        if load_b {
            self.load_file_to_deck(false);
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

fn render_deck_ui(
    ui: &mut egui::Ui,
    label: &str,
    accent: Color32,
    deck: &mut DeckState,
    other_deck_bpm: f32,
) -> (bool, bool) {
    let mut request_load = false;
    let mut changed = false;

    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).strong().size(17.0).color(accent));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("📂 LOAD").clicked() {
                request_load = true;
            }
        });
    });

    ui.add_space(4.0);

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
            track.base_bpm * deck.speed,
        )
    } else {
        ("No Track Loaded".to_string(), 0.0, 0.0, 0.0, 0.0)
    };

    ui.label(
        egui::RichText::new(title)
            .strong()
            .size(14.0)
            .color(Color32::WHITE),
    );
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format!(
                "{:02}:{:02} / {:02}:{:02}  |  {:.1} BPM ({:+.1}%)",
                (elapsed_sec as u64) / 60,
                (elapsed_sec as u64) % 60,
                (total_sec as u64) / 60,
                (total_sec as u64) % 60,
                eff_bpm,
                (deck.speed - 1.0) * 100.0
            ))
            .monospace()
            .size(12.0)
            .color(Color32::LIGHT_GRAY),
        );

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new("SYNC")
                            .strong()
                            .size(11.5)
                            .color(Color32::BLACK),
                    )
                    .fill(accent),
                )
                .clicked()
            {
                if let Some(t) = &deck.track {
                    if other_deck_bpm > 0.0 && t.base_bpm > 0.0 {
                        deck.speed = (other_deck_bpm / t.base_bpm).clamp(0.84, 1.16);
                        changed = true;
                    }
                }
            }
        });
    });

    ui.add_space(6.0);

    let (wf_rect, wf_resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 60.0), Sense::click_and_drag());
    let painter = ui.painter_at(wf_rect);
    painter.rect_filled(wf_rect, 6.0, Color32::from_rgb(22, 27, 38));

    if let Some(track) = &deck.track {
        let peaks = &track.waveform_peaks;
        if !peaks.is_empty() {
            let bar_w = wf_rect.width() / peaks.len() as f32;
            let mid_y = wf_rect.center().y;
            for (i, &peak) in peaks.iter().enumerate() {
                let norm_x = i as f32 / peaks.len() as f32;
                let color = if norm_x <= progress {
                    accent
                } else {
                    Color32::from_rgb(75, 85, 105)
                };
                let h = (peak * wf_rect.height() * 0.45).max(2.0);
                let x = wf_rect.left() + i as f32 * bar_w;
                painter.line_segment(
                    [Pos2::new(x, mid_y - h), Pos2::new(x, mid_y + h)],
                    Stroke::new((bar_w * 0.8).max(1.0), color),
                );
            }
        }

        let play_x = wf_rect.left() + progress * wf_rect.width();
        painter.line_segment(
            [Pos2::new(play_x, wf_rect.top()), Pos2::new(play_x, wf_rect.bottom())],
            Stroke::new(2.0_f32, Color32::WHITE),
        );

        let cue_prog = (deck.cue_position / track.samples.len().max(1) as f64) as f32;
        let cue_x = wf_rect.left() + cue_prog * wf_rect.width();
        painter.line_segment(
            [Pos2::new(cue_x, wf_rect.top()), Pos2::new(cue_x, wf_rect.bottom())],
            Stroke::new(1.5_f32, Color32::YELLOW),
        );

        if wf_resp.clicked() || wf_resp.dragged() {
            if let Some(pos) = wf_resp.interact_pointer_pos() {
                let ratio = ((pos.x - wf_rect.left()) / wf_rect.width()).clamp(0.0, 1.0) as f64;
                deck.position = ratio * track.samples.len() as f64;
            }
        }
    }

    ui.add_space(10.0);

    ui.vertical_centered(|ui| {
        let jog_size = 205.0;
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
        p.circle_filled(center, radius, Color32::from_rgb(25, 30, 42));
        p.circle_stroke(center, radius, Stroke::new(4.0_f32, accent));

        for r_factor in [0.85, 0.72, 0.58, 0.44] {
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
        p.line_segment([marker_start, marker_end], Stroke::new(4.0_f32, accent));

        p.circle_filled(center, radius * 0.28, Color32::from_rgb(15, 18, 25));
        p.circle_stroke(center, radius * 0.28, Stroke::new(2.0_f32, Color32::WHITE));
    });

    ui.add_space(10.0);

    ui.horizontal(|ui| {
        ui.label("TEMPO:");
        if ui
            .add(egui::Slider::new(&mut deck.speed, 0.84..=1.16).show_value(false))
            .changed()
        {
            changed = true;
        }
        if ui.small_button("RESET").clicked() {
            deck.speed = 1.0;
            changed = true;
        }
    });

    ui.add_space(8.0);

    ui.horizontal(|ui| {
        let cue_btn = egui::Button::new(
            egui::RichText::new("CUE")
                .strong()
                .size(15.0)
                .color(Color32::BLACK),
        )
        .fill(Color32::from_rgb(255, 193, 7))
        .min_size(Vec2::new(105.0, 42.0));

        if ui.add(cue_btn).clicked() {
            deck.trigger_cue();
            changed = true;
        }

        ui.add_space(10.0);

        let (play_text, play_bg) = if deck.is_playing {
            ("PAUSE", Color32::from_rgb(244, 67, 54))
        } else {
            ("PLAY", Color32::from_rgb(0, 230, 118))
        };

        let play_btn = egui::Button::new(
            egui::RichText::new(play_text)
                .strong()
                .size(15.0)
                .color(Color32::BLACK),
        )
        .fill(play_bg)
        .min_size(Vec2::new(135.0, 42.0));

        if ui.add(play_btn).clicked() && deck.track.is_some() {
            deck.is_playing = !deck.is_playing;
            changed = true;
        }
    });

    (request_load, changed)
}

fn render_channel_strip(ui: &mut egui::Ui, name: &str, accent: Color32, deck: &mut DeckState) {
    ui.vertical_centered(|ui| {
        ui.label(egui::RichText::new(name).strong().color(accent));
        ui.add_space(4.0);

        ui.label("HIGH");
        ui.add(egui::Slider::new(&mut deck.eq_high, 0.0..=2.0).show_value(false));
        ui.label("MID");
        ui.add(egui::Slider::new(&mut deck.eq_mid, 0.0..=2.0).show_value(false));
        ui.label("LOW");
        ui.add(egui::Slider::new(&mut deck.eq_low, 0.0..=2.0).show_value(false));

        if ui.small_button("FLAT").clicked() {
            deck.eq_high = 1.0;
            deck.eq_mid = 1.0;
            deck.eq_low = 1.0;
        }

        ui.add_space(8.0);
        ui.label("VOL");
        ui.add(
            egui::Slider::new(&mut deck.volume, 0.0..=1.0)
                .vertical()
                .show_value(false),
        );
    });
}