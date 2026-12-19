use crate::color_fx::ColorFxMode;
use egui::{
    Align2, Color32, FontId, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2, pos2, vec2,
};

// ---- Palet warna chassis DJM-750MK2 ----
const BG_CHASSIS: Color32 = Color32::from_rgb(16, 17, 19);
const BG_PANEL: Color32 = Color32::from_rgb(24, 26, 30);
const BG_WELL: Color32 = Color32::from_rgb(10, 11, 13);
const LINE_DIV: Color32 = Color32::from_rgb(70, 74, 82);
const LINE_DIM: Color32 = Color32::from_rgb(44, 47, 53);
const TXT_WHITE: Color32 = Color32::from_rgb(236, 238, 242);
const TXT_DIM: Color32 = Color32::from_rgb(154, 159, 168);
const MIC_STRIP: Color32 = Color32::from_rgb(76, 94, 114);

const CUE_ORANGE_ON: Color32 = Color32::from_rgb(255, 162, 48);
const CUE_ORANGE_OFF: Color32 = Color32::from_rgb(118, 72, 26);
const BLUE_FX_ON: Color32 = Color32::from_rgb(52, 148, 255);
const BLUE_FX_CORE: Color32 = Color32::from_rgb(142, 212, 255);
const BLUE_FX_OFF: Color32 = Color32::from_rgb(22, 48, 86);
const LED_GREEN: Color32 = Color32::from_rgb(58, 224, 96);
const LED_AMBER: Color32 = Color32::from_rgb(248, 196, 42);
const LED_RED: Color32 = Color32::from_rgb(244, 58, 48);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KnobStyle {
    Standard,
    GreyTop,
    SilverColor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum XfaderAssign {
    A,
    Thru,
    B,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BeatFxType {
    Delay,
    Echo,
    PingPong,
    Spiral,
    Reverb,
    Trans,
    Flanger,
    Pitch,
    Roll,
    VinylBrake,
    Helix,
}

impl BeatFxType {
    pub const ALL: [BeatFxType; 11] = [
        Self::Delay,
        Self::Echo,
        Self::PingPong,
        Self::Spiral,
        Self::Reverb,
        Self::Trans,
        Self::Flanger,
        Self::Pitch,
        Self::Roll,
        Self::VinylBrake,
        Self::Helix,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Delay => "DELAY",
            Self::Echo => "ECHO",
            Self::PingPong => "PING PONG",
            Self::Spiral => "SPIRAL",
            Self::Reverb => "REVERB",
            Self::Trans => "TRANS",
            Self::Flanger => "FLANGER",
            Self::Pitch => "PITCH",
            Self::Roll => "ROLL",
            Self::VinylBrake => "VINYL BRAKE",
            Self::Helix => "HELIX",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ChannelUi {
    pub input_src: u8, // 0=LINE, 1=PHONO, 2=RETURN AUX
    pub trim: f32,     // 0.0..=1.0 (0.65 ~ 0 dB)
    pub eq_hi: f32,    // -1.0..=1.0
    pub eq_mid: f32,   // -1.0..=1.0
    pub eq_low: f32,   // -1.0..=1.0
    pub color: f32,    // -1.0 (LOW) .. 0.0 .. +1.0 (HI)
    pub cue: bool,
    pub fader: f32, // 0.0..=1.0
    pub xfader_assign: XfaderAssign,
    pub level_meter: f32, // 0.0..=1.0 (update dari audio engine)
}

impl Default for ChannelUi {
    fn default() -> Self {
        Self {
            input_src: 0,
            trim: 0.65,
            eq_hi: 0.0,
            eq_mid: 0.0,
            eq_low: 0.0,
            color: 0.0,
            cue: false,
            fader: 0.0,
            xfader_assign: XfaderAssign::Thru,
            level_meter: 0.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Djm750UiState {
    pub mic_level: f32,
    pub mic_hi: f32,
    pub mic_low: f32,
    pub mic_mode: u8, // 0=OFF, 1=ON, 2=TALK OVER
    pub color_fx: ColorFxMode,
    pub color_fx_param: f32, // 0.0..=1.0
    pub hp_mono_split: bool,
    pub hp_mix: f32, // 0.0 (CUE) .. 1.0 (MASTER)
    pub hp_level: f32,

    pub channels: [ChannelUi; 4],
    pub master_level: f32,
    pub master_clip: bool,
    pub master_meter_l: f32,
    pub master_meter_r: f32,
    pub master_cue: bool,
    pub booth_level: f32,
    pub eq_isolator: bool,
    pub ch_fader_curve: u8,   // 0..=2
    pub crossfader_curve: u8, // 0..=2
    pub crossfader: f32,      // -1.0 (A) .. +1.0 (B)

    pub send_usb: bool,
    pub return_insert: bool,
    pub send_level: f32,
    pub send_on: bool,

    pub beat_fx_bpm: f32,
    pub beat_fx_frac_idx: usize, // 0..=4 -> ["1/4", "1/2", "1", "2", "4"]
    pub beat_fx_type: usize,     // 0..=10
    pub beat_fx_ch: u8,          // 0=MIC, 1=1, 2=2, 3=3, 4=4, 5=MASTER, 6=CF A, 7=CF B
    pub beat_fx_low: bool,
    pub beat_fx_mid: bool,
    pub beat_fx_hi: bool,
    pub beat_fx_time: f32,
    pub beat_fx_depth: f32,
    pub beat_fx_on: bool,

    last_tap_sec: f64,
}

impl Default for Djm750UiState {
    fn default() -> Self {
        Self {
            mic_level: 0.0,
            mic_hi: 0.0,
            mic_low: 0.0,
            mic_mode: 0,
            color_fx: ColorFxMode::Filter,
            color_fx_param: 0.25,
            hp_mono_split: false,
            hp_mix: 0.5,
            hp_level: 0.72,
            channels: Default::default(),
            master_level: 0.72,
            master_clip: false,
            master_meter_l: 0.0,
            master_meter_r: 0.0,
            master_cue: false,
            booth_level: 0.0,
            eq_isolator: true,
            ch_fader_curve: 1,
            crossfader_curve: 0,
            crossfader: 0.0,
            send_usb: false,
            return_insert: false,
            send_level: 0.0,
            send_on: false,
            beat_fx_bpm: 120.0,
            beat_fx_frac_idx: 1,
            beat_fx_type: 1, // ECHO
            beat_fx_ch: 5,   // MASTER
            beat_fx_low: true,
            beat_fx_mid: true,
            beat_fx_hi: true,
            beat_fx_time: 0.5,
            beat_fx_depth: 0.30,
            beat_fx_on: false,
            last_tap_sec: -10.0,
        }
    }
}

impl Djm750UiState {
    pub fn tap_tempo(&mut self, now_sec: f64) {
        let dt = now_sec - self.last_tap_sec;
        if (0.27..=1.5).contains(&dt) {
            let bpm = (60.0 / dt) as f32;
            self.beat_fx_bpm = self.beat_fx_bpm * 0.4 + bpm.clamp(60.0, 220.0) * 0.6;
        }
        self.last_tap_sec = now_sec;
    }
}

// =========================================================================
// Helper Gambar (Kompatibel egui 0.29)
// =========================================================================

#[inline]
fn dim_color(c: Color32, factor: f32) -> Color32 {
    let f = factor.clamp(0.0, 1.0);
    Color32::from_rgb(
        (c.r() as f32 * f) as u8,
        (c.g() as f32 * f) as u8,
        (c.b() as f32 * f) as u8,
    )
}

fn panel_divider_v(ui: &mut Ui, height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(6.0, height), Sense::hover());
    let x = rect.center().x;
    ui.painter()
        .line_segment([pos2(x, rect.top() + 2.0), pos2(x, rect.bottom() - 2.0)], Stroke::new(1.0, LINE_DIM));
}

fn panel_divider_h(ui: &mut Ui, width: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, 6.0), Sense::hover());
    let y = rect.center().y;
    ui.painter()
        .line_segment([pos2(rect.left() + 2.0, y), pos2(rect.right() - 2.0, y)], Stroke::new(1.0, LINE_DIM));
}

fn knob_rotary(
    ui: &mut Ui,
    id_salt: impl std::hash::Hash,
    value: &mut f32,
    min: f32,
    max: f32,
    default: f32,
    radius: f32,
    style: KnobStyle,
    label_top: &str,
    left_lbl: &str,
    right_lbl: &str,
) -> Response {
    ui.push_id(id_salt, |ui| {
        let total_w = radius * 2.0 + 28.0;
        let top_pad = if label_top.is_empty() { 4.0 } else { 15.0 };
        let bot_pad = if left_lbl.is_empty() && right_lbl.is_empty() { 6.0 } else { 14.0 };
        let total_h = radius * 2.0 + top_pad + bot_pad;

        let (rect, mut resp) = ui.allocate_exact_size(vec2(total_w, total_h), Sense::click_and_drag());
        if resp.dragged() {
            let delta = -resp.drag_delta().y * 0.0055 * (max - min);
            *value = (*value + delta).clamp(min, max);
            resp.mark_changed();
        }
        if resp.double_clicked() {
            *value = default;
            resp.mark_changed();
        }

        let p = ui.painter();
        let center = pos2(rect.center().x, rect.top() + top_pad + radius);

        if !label_top.is_empty() {
            p.text(
                pos2(center.x, rect.top() + top_pad * 0.45),
                Align2::CENTER_CENTER,
                label_top,
                FontId::proportional(9.0),
                TXT_WHITE,
            );
        }

        // Skala tick (-225 deg .. +45 deg, tengah di atas -90 deg)
        let ticks = 11;
        for i in 0..ticks {
            let t = i as f32 / (ticks - 1) as f32;
            let ang = (-225.0_f32 + 270.0 * t).to_radians();
            let r0 = radius + 2.5;
            let is_major = i == 0 || i == ticks - 1 || i == ticks / 2;
            let r1 = if is_major { radius + 6.5 } else { radius + 4.5 };
            p.line_segment(
                [
                    pos2(center.x + ang.cos() * r0, center.y + ang.sin() * r0),
                    pos2(center.x + ang.cos() * r1, center.y + ang.sin() * r1),
                ],
                Stroke::new(if i == ticks / 2 { 1.5 } else { 0.9 }, if is_major { TXT_WHITE } else { TXT_DIM }),
            );
        }

        // Bayangan
        p.circle_filled(center + vec2(0.0, 2.5), radius + 1.0, Color32::from_black_alpha(150));

        // Bodi knob sesuai gaya DJM-750MK2
        match style {
            KnobStyle::SilverColor => {
                // Efek metallic brushed chrome khas knob COLOR DJM-750MK2
                p.circle_filled(center, radius, Color32::from_rgb(92, 96, 102));
                p.circle_filled(center, radius * 0.92, Color32::from_rgb(166, 170, 176));
                p.circle_filled(center, radius * 0.78, Color32::from_rgb(206, 210, 216));
                p.circle_filled(center, radius * 0.62, Color32::from_rgb(176, 180, 186));
                p.circle_filled(center, radius * 0.42, Color32::from_rgb(216, 220, 225));
                p.circle_stroke(center, radius * 0.92, Stroke::new(1.0, Color32::from_rgb(230, 232, 236)));
                p.circle_stroke(center, radius, Stroke::new(1.0, Color32::from_rgb(45, 47, 52)));
            }
            KnobStyle::GreyTop => {
                p.circle_filled(center, radius, Color32::from_rgb(46, 48, 54));
                p.circle_filled(center, radius * 0.78, Color32::from_rgb(122, 126, 132));
                p.circle_stroke(center, radius * 0.78, Stroke::new(0.8, Color32::from_rgb(160, 164, 170)));
                p.circle_stroke(center, radius, Stroke::new(1.0, Color32::from_rgb(22, 24, 28)));
            }
            KnobStyle::Standard => {
                p.circle_filled(center, radius, Color32::from_rgb(38, 40, 45));
                p.circle_filled(center, radius * 0.80, Color32::from_rgb(22, 24, 28));
                p.circle_stroke(center, radius, Stroke::new(1.0, Color32::from_rgb(80, 84, 92)));
            }
        }

        // Garis penunjuk posisi sudut
        let norm = ((*value - min) / (max - min).max(1e-6)).clamp(0.0, 1.0);
        let ang = (-225.0_f32 + 270.0 * norm).to_radians();
        let ptr_col = if style == KnobStyle::SilverColor {
            Color32::from_rgb(20, 22, 25)
        } else {
            Color32::WHITE
        };
        let ptr_w = if style == KnobStyle::SilverColor { 2.4 } else { 2.2 };
        p.line_segment(
            [
                pos2(center.x + ang.cos() * radius * 0.16, center.y + ang.sin() * radius * 0.16),
                pos2(center.x + ang.cos() * radius * 0.94, center.y + ang.sin() * radius * 0.94),
            ],
            Stroke::new(ptr_w, ptr_col),
        );

        if !left_lbl.is_empty() {
            p.text(
                pos2(rect.left() + 1.0, rect.bottom() - 5.0),
                Align2::LEFT_CENTER,
                left_lbl,
                FontId::proportional(7.0),
                TXT_DIM,
            );
        }
        if !right_lbl.is_empty() {
            p.text(
                pos2(rect.right() - 1.0, rect.bottom() - 5.0),
                Align2::RIGHT_CENTER,
                right_lbl,
                FontId::proportional(7.0),
                TXT_DIM,
            );
        }

        resp
    })
    .inner
}

fn led_meter(p: &egui::Painter, rect: Rect, level: f32, segments: usize, labels: Option<&[&str]>) {
    let gap = 2.0;
    let seg_h = (rect.height() - gap * (segments as f32 - 1.0)) / segments as f32;
    p.rect_filled(rect.expand(1.5), 1.5, BG_WELL);
    for i in 0..segments {
        let frac = (i + 1) as f32 / segments as f32;
        let y_bot = rect.bottom() - i as f32 * (seg_h + gap);
        let seg_rect = Rect::from_min_max(pos2(rect.left(), y_bot - seg_h), pos2(rect.right(), y_bot));
        let lit = level >= frac - (0.45 / segments as f32);
        let base = if frac > 0.86 {
            LED_RED
        } else if frac > 0.65 {
            LED_AMBER
        } else {
            LED_GREEN
        };
        let col = if lit { base } else { dim_color(base, 0.16) };
        p.rect_filled(seg_rect, 0.8, col);

        if let Some(lbls) = labels {
            if let Some(txt) = lbls.get(i) {
                if !txt.is_empty() {
                    p.text(
                        pos2(rect.left() - 3.0, seg_rect.center().y),
                        Align2::RIGHT_CENTER,
                        *txt,
                        FontId::proportional(6.5),
                        if frac > 0.86 { LED_RED } else { TXT_DIM },
                    );
                }
            }
        }
    }
}

fn rect_lit_button(
    ui: &mut Ui,
    size: Vec2,
    label: &str,
    active: bool,
    on_fill: Color32,
    off_fill: Color32,
    border_on: Color32,
    font_size: f32,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let p = ui.painter();
    if active {
        p.rect_filled(rect.expand(1.5), 3.0, Color32::from_rgba_unmultiplied(border_on.r(), border_on.g(), border_on.b(), 55));
    }
    let fill = if active { on_fill } else { off_fill };
    let border = if active { border_on } else { LINE_DIV };
    p.rect_filled(rect, 2.5, fill);
    p.rect_stroke(rect, 2.5, Stroke::new(if active { 1.6 } else { 1.0 }, border));
    p.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(font_size),
        if active { Color32::WHITE } else { TXT_WHITE },
    );
    resp
}

fn blue_round_on_off(ui: &mut Ui, radius: f32, active: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(radius * 2.0 + 16.0, radius * 2.0 + 18.0), Sense::click());
    let p = ui.painter();
    let c = pos2(rect.center().x, rect.bottom() - radius - 3.0);
    p.text(
        pos2(c.x, rect.top() + 6.0),
        Align2::CENTER_CENTER,
        "ON/OFF",
        FontId::proportional(8.5),
        TXT_WHITE,
    );
    if active {
        p.circle_filled(c, radius + 4.5, Color32::from_rgba_unmultiplied(64, 170, 255, 85));
        p.circle_filled(c, radius, BLUE_FX_ON);
        p.circle_filled(c, radius * 0.68, BLUE_FX_CORE);
        p.circle_stroke(c, radius, Stroke::new(1.2, Color32::WHITE));
    } else {
        p.circle_filled(c, radius + 1.5, Color32::from_rgb(44, 48, 56));
        p.circle_filled(c, radius, BLUE_FX_OFF);
        p.circle_filled(c, radius * 0.56, Color32::from_rgb(36, 72, 126));
        p.circle_stroke(c, radius, Stroke::new(1.0, LINE_DIV));
    }
    resp
}

fn vertical_fader(ui: &mut Ui, id_salt: impl std::hash::Hash, value: &mut f32, height: f32) -> Response {
    ui.push_id(id_salt, |ui| {
        let (rect, mut resp) = ui.allocate_exact_size(vec2(64.0, height), Sense::click_and_drag());
        let track_x = rect.center().x + 6.0;
        let top_y = rect.top() + 10.0;
        let bot_y = rect.bottom() - 10.0;
        let travel = (bot_y - top_y).max(1.0);

        if resp.dragged() || resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                *value = ((bot_y - pos.y) / travel).clamp(0.0, 1.0);
                resp.mark_changed();
            }
        }

        let p = ui.painter();
        for i in 0..=10 {
            let y = bot_y - (i as f32 / 10.0) * travel;
            let len = if i == 0 || i == 10 || i == 5 { 16.0 } else { 11.0 };
            p.line_segment([pos2(track_x - len, y), pos2(track_x + len, y)], Stroke::new(0.9, TXT_DIM));
            p.text(
                pos2(rect.left() + 8.0, y),
                Align2::CENTER_CENTER,
                i.to_string(),
                FontId::proportional(7.5),
                TXT_DIM,
            );
        }

        let slot = Rect::from_min_max(pos2(track_x - 2.5, top_y), pos2(track_x + 2.5, bot_y));
        p.rect_filled(slot, 1.0, Color32::BLACK);

        let cy = bot_y - *value * travel;
        let cap = Rect::from_center_size(pos2(track_x, cy), vec2(28.0, 14.0));
        p.rect_filled(cap, 2.0, Color32::from_rgb(36, 39, 44));
        p.rect_stroke(cap, 2.0, Stroke::new(1.0, Color32::from_rgb(136, 140, 148)));
        p.line_segment([pos2(cap.left() + 2.0, cy), pos2(cap.right() - 2.0, cy)], Stroke::new(2.0, Color32::WHITE));
        resp
    })
    .inner
}

fn horizontal_magvel_fader(ui: &mut Ui, value: &mut f32, width: f32) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(width, 50.0), Sense::click_and_drag());
    let left_x = rect.left() + 42.0;
    let right_x = rect.right() - 42.0;
    let travel = (right_x - left_x).max(1.0);
    let cy = rect.center().y + 7.0;

    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            *value = (((pos.x - left_x) / travel) * 2.0 - 1.0).clamp(-1.0, 1.0);
            resp.mark_changed();
        }
    }
    if resp.double_clicked() {
        *value = 0.0;
        resp.mark_changed();
    }

    let p = ui.painter();
    p.text(
        pos2(rect.center().x, rect.top() + 5.0),
        Align2::CENTER_CENTER,
        "MAGVEL FADER",
        FontId::proportional(9.0),
        TXT_WHITE,
    );
    p.text(pos2(left_x - 20.0, cy), Align2::CENTER_CENTER, "<A", FontId::proportional(11.0), TXT_WHITE);
    p.text(pos2(right_x + 20.0, cy), Align2::CENTER_CENTER, "B>", FontId::proportional(11.0), TXT_WHITE);

    for i in 0..=10 {
        let x = left_x + (i as f32 / 10.0) * travel;
        let h = if i == 5 { 14.0 } else { 10.0 };
        p.line_segment(
            [pos2(x, cy - h), pos2(x, cy + h)],
            Stroke::new(if i == 5 { 1.5 } else { 0.9 }, TXT_DIM),
        );
    }
    p.rect_filled(Rect::from_min_max(pos2(left_x, cy - 2.5), pos2(right_x, cy + 2.5)), 1.0, Color32::BLACK);

    let cx = left_x + ((*value + 1.0) * 0.5) * travel;
    let cap = Rect::from_center_size(pos2(cx, cy), vec2(15.0, 30.0));
    p.rect_filled(cap, 2.0, Color32::from_rgb(36, 39, 44));
    p.rect_stroke(cap, 2.0, Stroke::new(1.0, Color32::from_rgb(138, 142, 150)));
    p.line_segment([pos2(cx, cap.top() + 2.0), pos2(cx, cap.bottom() - 2.0)], Stroke::new(2.0, Color32::WHITE));
    resp
}

fn draw_curve_selector(ui: &mut Ui, title: &str, active_idx: &mut u8, is_crossfader: bool) {
    ui.label(egui::RichText::new(title).size(7.5).color(TXT_DIM));
    let (rect, resp) = ui.allocate_exact_size(vec2(72.0, 16.0), Sense::click());
    let p = ui.painter();
    let slot_w = rect.width() / 3.0;
    for i in 0..3 {
        let sr = Rect::from_min_size(pos2(rect.left() + i as f32 * slot_w, rect.top()), vec2(slot_w - 2.0, rect.height()));
        let active = *active_idx == i as u8;
        if active {
            p.rect_filled(sr, 2.0, Color32::from_rgb(48, 52, 60));
            p.rect_stroke(sr, 2.0, Stroke::new(1.0, TXT_WHITE));
        }
        let col = if active { Color32::WHITE } else { TXT_DIM };
        let b = sr.shrink(3.5);
        if is_crossfader {
            let pts_l: Vec<Pos2> = match i {
                0 => vec![pos2(b.left(), b.bottom()), pos2(b.left() + 2.0, b.top()), pos2(b.right() - 2.0, b.top()), pos2(b.right(), b.bottom())],
                1 => vec![pos2(b.left(), b.bottom()), pos2(b.center().x, b.top()), pos2(b.right(), b.bottom())],
                _ => vec![pos2(b.left(), b.bottom()), pos2(b.center().x - 2.0, b.top() + 1.0), pos2(b.center().x + 2.0, b.top() + 1.0), pos2(b.right(), b.bottom())],
            };
            p.add(egui::Shape::line(pts_l, Stroke::new(1.1, col)));
        } else {
            let pts: Vec<Pos2> = match i {
                0 => vec![pos2(b.left(), b.bottom()), pos2(b.left() + 3.0, b.bottom() - 2.0), pos2(b.right() - 2.0, b.top() + 2.0), pos2(b.right(), b.top())],
                1 => vec![pos2(b.left(), b.bottom()), pos2(b.right(), b.top())],
                _ => vec![pos2(b.left(), b.bottom()), pos2(b.left() + 2.0, b.top() + 2.0), pos2(b.right() - 3.0, b.top()), pos2(b.right(), b.top())],
            };
            p.add(egui::Shape::line(pts, Stroke::new(1.1, col)));
        }
    }
    if resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let rel = ((pos.x - rect.left()) / rect.width()).clamp(0.0, 0.999);
            *active_idx = (rel * 3.0) as u8;
        }
    }
}

fn draw_beat_fx_selector(ui: &mut Ui, selected_idx: &mut usize) {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(174.0, 88.0), Sense::click_and_drag());
    let center = pos2(rect.center().x, rect.center().y + 2.0);
    let knob_r = 16.0;
    let p = ui.painter();

    // Kiri 6 label (DELAY -> TRANS), Kanan 5 label (FLANGER -> HELIX) seperti DJM-750MK2
    let left_fx = [5usize, 4, 3, 2, 1, 0]; // atas ke bawah: TRANS..DELAY
    let right_fx = [6usize, 7, 8, 9, 10]; // atas ke bawah: FLANGER..HELIX

    for (row, &fx_idx) in left_fx.iter().enumerate() {
        let y = rect.top() + 10.0 + row as f32 * 13.5;
        let lbl_rect = Rect::from_min_max(pos2(rect.left(), y - 6.0), pos2(center.x - knob_r - 8.0, y + 6.0));
        let active = *selected_idx == fx_idx;
        p.text(
            pos2(lbl_rect.right(), y),
            Align2::RIGHT_CENTER,
            BeatFxType::ALL[fx_idx].label(),
            FontId::proportional(7.5),
            if active { BLUE_FX_CORE } else { TXT_DIM },
        );
        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                if lbl_rect.contains(pos) {
                    *selected_idx = fx_idx;
                    resp.mark_changed();
                }
            }
        }
    }

    for (row, &fx_idx) in right_fx.iter().enumerate() {
        let y = rect.top() + 16.0 + row as f32 * 13.5;
        let lbl_rect = Rect::from_min_max(pos2(center.x + knob_r + 8.0, y - 6.0), pos2(rect.right(), y + 6.0));
        let active = *selected_idx == fx_idx;
        p.text(
            pos2(lbl_rect.left(), y),
            Align2::LEFT_CENTER,
            BeatFxType::ALL[fx_idx].label(),
            FontId::proportional(7.5),
            if active { BLUE_FX_CORE } else { TXT_DIM },
        );
        if resp.clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                if lbl_rect.contains(pos) {
                    *selected_idx = fx_idx;
                    resp.mark_changed();
                }
            }
        }
    }

    // Drag vertikal di tengah knob untuk putar efek
    if resp.dragged() {
        let step = -resp.drag_delta().y * 0.08;
        let next = (*selected_idx as f32 + step).round().clamp(0.0, 10.0) as usize;
        if next != *selected_idx {
            *selected_idx = next;
            resp.mark_changed();
        }
    }

    // Bodi knob selector
    p.circle_filled(center + vec2(0.0, 2.0), knob_r + 1.0, Color32::from_black_alpha(150));
    p.circle_filled(center, knob_r, Color32::from_rgb(42, 44, 50));
    p.circle_filled(center, knob_r * 0.78, Color32::from_rgb(22, 24, 28));
    p.circle_stroke(center, knob_r, Stroke::new(1.0, LINE_DIV));

    let ang = (-225.0_f32 + 270.0 * (*selected_idx as f32 / 10.0)).to_radians();
    p.line_segment(
        [
            pos2(center.x + ang.cos() * knob_r * 0.18, center.y + ang.sin() * knob_r * 0.18),
            pos2(center.x + ang.cos() * knob_r * 0.92, center.y + ang.sin() * knob_r * 0.92),
        ],
        Stroke::new(2.2, Color32::WHITE),
    );
}

fn draw_channel_assign_knob(ui: &mut Ui, selected_ch: &mut u8) {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(158.0, 62.0), Sense::click_and_drag());
    let center = pos2(rect.center().x, rect.center().y + 5.0);
    let knob_r = 13.5;
    let p = ui.painter();

    let items: [(u8, &str, Pos2, Align2); 8] = [
        (0, "MIC", pos2(center.x - 32.0, center.y - 4.0), Align2::RIGHT_CENTER),
        (6, "CF A", pos2(center.x - 30.0, center.y + 11.0), Align2::RIGHT_CENTER),
        (7, "CF B", pos2(center.x - 24.0, center.y + 24.0), Align2::RIGHT_CENTER),
        (1, "1", pos2(center.x - 18.0, center.y - 22.0), Align2::CENTER_CENTER),
        (2, "2", pos2(center.x - 5.0, center.y - 27.0), Align2::CENTER_CENTER),
        (3, "3", pos2(center.x + 8.0, center.y - 27.0), Align2::CENTER_CENTER),
        (4, "4", pos2(center.x + 21.0, center.y - 21.0), Align2::CENTER_CENTER),
        (5, "MASTER", pos2(center.x + 26.0, center.y + 2.0), Align2::LEFT_CENTER),
    ];

    for (val, lbl, pos, align) in items {
        let active = *selected_ch == val;
        let text_rect = p.text(pos, align, lbl, FontId::proportional(7.5), if active { BLUE_FX_CORE } else { TXT_DIM });
        if resp.clicked() {
            if let Some(mp) = resp.interact_pointer_pos() {
                if text_rect.expand(4.0).contains(mp) {
                    *selected_ch = val;
                    resp.mark_changed();
                }
            }
        }
    }

    if resp.dragged() {
        let step = -resp.drag_delta().y * 0.08;
        let next = (*selected_ch as f32 + step).round().clamp(0.0, 7.0) as u8;
        if next != *selected_ch {
            *selected_ch = next;
            resp.mark_changed();
        }
    }

    p.circle_filled(center + vec2(0.0, 2.0), knob_r + 1.0, Color32::from_black_alpha(150));
    p.circle_filled(center, knob_r, Color32::from_rgb(42, 44, 50));
    p.circle_filled(center, knob_r * 0.78, Color32::from_rgb(22, 24, 28));
    p.circle_stroke(center, knob_r, Stroke::new(1.0, LINE_DIV));

    let ang = (-200.0_f32 + 240.0 * (*selected_ch as f32 / 7.0)).to_radians();
    p.line_segment(
        [
            pos2(center.x + ang.cos() * knob_r * 0.18, center.y + ang.sin() * knob_r * 0.18),
            pos2(center.x + ang.cos() * knob_r * 0.90, center.y + ang.sin() * knob_r * 0.90),
        ],
        Stroke::new(2.0, Color32::WHITE),
    );
}

// =========================================================================
// Render Utama: DJM-750MK2 Full Layout
// =========================================================================

pub fn draw_djm750mk2_mixer(ui: &mut Ui, st: &mut Djm750UiState) {
    let ch_db_labels = ["-24", "-18", "-12", "-9", "-6", "-3", "0", "3", "6", "9", "", ""];
    let master_db_labels = ["-24", "-15", "-9", "-6", "-3", "0", "3", "6", "9", "12", "15", "", ""];

    egui::ScrollArea::horizontal()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::none()
                .fill(BG_CHASSIS)
                .stroke(Stroke::new(1.0, LINE_DIV))
                .inner_margin(10.0)
                .show(ui, |ui| {
                    // Header atas: USB | Pioneer DJ | Power
                    ui.horizontal(|ui| {
                        let (usb_rect, _) = ui.allocate_exact_size(vec2(50.0, 18.0), Sense::hover());
                        ui.painter().rect_filled(usb_rect, 2.0, BG_PANEL);
                        ui.painter().rect_stroke(usb_rect, 2.0, Stroke::new(1.0, LINE_DIV));
                        ui.painter().text(usb_rect.center(), Align2::CENTER_CENTER, "USB", FontId::proportional(9.0), TXT_DIM);

                        ui.add_space(285.0);
                        ui.label(egui::RichText::new("Pioneer DJ").italics().strong().size(18.0).color(TXT_WHITE));

                        ui.add_space(260.0);
                        ui.label(egui::RichText::new("⏻").size(15.0).color(TXT_DIM));
                    });
                    panel_divider_h(ui, 822.0);

                    let body_h = 626.0;
                    ui.horizontal_top(|ui| {
                        // ---------------- KOLOM 1: MIC + SOUND COLOR FX + HEADPHONES ----------------
                        ui.vertical(|ui| {
                            ui.set_width(126.0);

                            // MIC
                            let (hdr, _) = ui.allocate_exact_size(vec2(124.0, 17.0), Sense::hover());
                            ui.painter().rect_filled(hdr, 2.0, MIC_STRIP);
                            ui.painter().text(hdr.center(), Align2::CENTER_CENTER, "MIC", FontId::proportional(10.0), TXT_WHITE);
                            ui.vertical_centered(|ui| {
                                knob_rotary(ui, "mic_lvl", &mut st.mic_level, 0.0, 1.0, 0.0, 13.0, KnobStyle::GreyTop, "LEVEL", "-∞", "0");
                                knob_rotary(ui, "mic_hi", &mut st.mic_hi, -1.0, 1.0, 0.0, 12.0, KnobStyle::GreyTop, "HI", "-12", "+12");
                                knob_rotary(ui, "mic_lo", &mut st.mic_low, -1.0, 1.0, 0.0, 12.0, KnobStyle::GreyTop, "LOW", "-12", "+12");
                            });
                            ui.horizontal(|ui| {
                                for (idx, lbl) in ["OFF", "ON", "TALK"].iter().enumerate() {
                                    if ui.selectable_label(st.mic_mode == idx as u8, egui::RichText::new(*lbl).size(8.0)).clicked() {
                                        st.mic_mode = idx as u8;
                                    }
                                }
                            });

                            ui.add_space(10.0);
                            panel_divider_h(ui, 124.0);

                            // SOUND COLOR FX 2x2
                            ui.vertical_centered(|ui| {
                                ui.horizontal(|ui| {
                                    let on = st.color_fx == ColorFxMode::DubEcho;
                                    if rect_lit_button(ui, vec2(58.0, 28.0), "DUB\nECHO", on, Color32::from_rgb(76, 80, 90), BG_PANEL, TXT_WHITE, 8.0).clicked() {
                                        st.color_fx = ColorFxMode::DubEcho;
                                    }
                                    let on = st.color_fx == ColorFxMode::Sweep;
                                    if rect_lit_button(ui, vec2(58.0, 28.0), "SWEEP", on, Color32::from_rgb(76, 80, 90), BG_PANEL, TXT_WHITE, 8.0).clicked() {
                                        st.color_fx = ColorFxMode::Sweep;
                                    }
                                });
                                ui.horizontal(|ui| {
                                    let on = st.color_fx == ColorFxMode::Noise;
                                    if rect_lit_button(ui, vec2(58.0, 28.0), "NOISE", on, Color32::from_rgb(76, 80, 90), BG_PANEL, TXT_WHITE, 8.0).clicked() {
                                        st.color_fx = ColorFxMode::Noise;
                                    }
                                    let on = st.color_fx == ColorFxMode::Filter;
                                    if rect_lit_button(ui, vec2(58.0, 28.0), "FILTER", on, Color32::from_rgb(76, 80, 90), BG_PANEL, TXT_WHITE, 8.0).clicked() {
                                        st.color_fx = ColorFxMode::Filter;
                                    }
                                });
                                ui.add_space(2.0);
                                ui.label(egui::RichText::new("SOUND COLOR FX").size(8.5).strong().color(TXT_WHITE));
                                knob_rotary(ui, "scfx_param", &mut st.color_fx_param, 0.0, 1.0, 0.25, 16.5, KnobStyle::GreyTop, "PARAMETER", "MIN", "MAX");
                            });

                            ui.add_space(8.0);
                            panel_divider_h(ui, 124.0);

                            // HEADPHONES
                            ui.vertical_centered(|ui| {
                                ui.label(egui::RichText::new("HEADPHONES").size(9.0).strong().color(TXT_WHITE));
                                ui.horizontal(|ui| {
                                    if ui.selectable_label(st.hp_mono_split, egui::RichText::new("MONO SPLIT").size(7.0)).clicked() {
                                        st.hp_mono_split = true;
                                    }
                                    if ui.selectable_label(!st.hp_mono_split, egui::RichText::new("STEREO").size(7.0)).clicked() {
                                        st.hp_mono_split = false;
                                    }
                                });
                                knob_rotary(ui, "hp_mix", &mut st.hp_mix, 0.0, 1.0, 0.5, 13.0, KnobStyle::GreyTop, "MIXING", "CUE", "MASTER");
                                knob_rotary(ui, "hp_lvl", &mut st.hp_level, 0.0, 1.0, 0.72, 13.0, KnobStyle::GreyTop, "LEVEL", "-∞", "0");
                                ui.label(egui::RichText::new("PHONES").size(8.0).color(TXT_DIM));

                                // Port jack headphone 6.3mm
                                let (jr, _) = ui.allocate_exact_size(vec2(30.0, 28.0), Sense::hover());
                                let jc = jr.center();
                                ui.painter().circle_filled(jc, 11.0, Color32::from_rgb(186, 152, 68));
                                ui.painter().circle_filled(jc, 7.2, Color32::BLACK);
                                ui.painter().circle_stroke(jc, 11.0, Stroke::new(1.0, Color32::from_rgb(110, 88, 38)));
                            });
                        });

                        panel_divider_v(ui, body_h);

                        // ---------------- KOLOM 2: 4 CHANNEL + MAGVEL CROSSFADER ----------------
                        ui.vertical(|ui| {
                            ui.horizontal_top(|ui| {
                                let route_tags = ["3/C", "1/A", "2/B", "4/D"];
                                for ch_idx in 0..4 {
                                    let ch = &mut st.channels[ch_idx];
                                    ui.vertical(|ui| {
                                        ui.set_width(96.0);

                                        // Routing atas
                                        ui.horizontal(|ui| {
                                            ui.label(egui::RichText::new(route_tags[ch_idx]).size(7.5).color(TXT_DIM));
                                            let src_txt = match ch.input_src {
                                                0 => "LINE",
                                                1 => "PHONO",
                                                _ => "AUX",
                                            };
                                            if ui.small_button(egui::RichText::new(src_txt).size(7.5)).clicked() {
                                                ch.input_src = (ch.input_src + 1) % 3;
                                            }
                                        });

                                        // LED meter kiri + Trim + 3-Band EQ/ISO
                                        ui.horizontal_top(|ui| {
                                            ui.add_space(8.0);
                                            let (m_rect, _) = ui.allocate_exact_size(vec2(9.0, 200.0), Sense::hover());
                                            led_meter(ui.painter(), m_rect, ch.level_meter, 12, Some(&ch_db_labels));

                                            ui.vertical_centered(|ui| {
                                                knob_rotary(ui, ("trim", ch_idx), &mut ch.trim, 0.0, 1.0, 0.65, 11.5, KnobStyle::GreyTop, "TRIM", "-∞", "+9");
                                                knob_rotary(ui, ("hi", ch_idx), &mut ch.eq_hi, -1.0, 1.0, 0.0, 12.5, KnobStyle::Standard, "HI", "-26/∞", "+6");
                                                knob_rotary(ui, ("mid", ch_idx), &mut ch.eq_mid, -1.0, 1.0, 0.0, 12.5, KnobStyle::Standard, "MID", "-26/∞", "+6");
                                                knob_rotary(ui, ("low", ch_idx), &mut ch.eq_low, -1.0, 1.0, 0.0, 12.5, KnobStyle::Standard, "LOW", "-26/∞", "+6");
                                            });
                                        });

                                        // Knob COLOR perak besar (ikonik DJM-750MK2)
                                        ui.vertical_centered(|ui| {
                                            knob_rotary(ui, ("color", ch_idx), &mut ch.color, -1.0, 1.0, 0.0, 19.0, KnobStyle::SilverColor, "COLOR", "LOW", "HI");
                                            ui.add_space(2.0);
                                            if rect_lit_button(
                                                ui,
                                                vec2(66.0, 24.0),
                                                "CUE",
                                                ch.cue,
                                                CUE_ORANGE_ON,
                                                CUE_ORANGE_OFF,
                                                Color32::from_rgb(255, 214, 128),
                                                9.5,
                                            )
                                            .clicked()
                                            {
                                                ch.cue = !ch.cue;
                                            }
                                            ui.label(egui::RichText::new((ch_idx + 1).to_string()).strong().size(22.0).color(TXT_WHITE));
                                            vertical_fader(ui, ("fader", ch_idx), &mut ch.fader, 130.0);

                                            ui.horizontal(|ui| {
                                                for (assign, lbl) in [
                                                    (XfaderAssign::A, "A"),
                                                    (XfaderAssign::Thru, "THRU"),
                                                    (XfaderAssign::B, "B"),
                                                ] {
                                                    if ui.selectable_label(ch.xfader_assign == assign, egui::RichText::new(lbl).size(7.0)).clicked() {
                                                        ch.xfader_assign = assign;
                                                    }
                                                }
                                            });
                                        });
                                    });
                                    if ch_idx < 3 {
                                        panel_divider_v(ui, 540.0);
                                    }
                                }
                            });

                            ui.add_space(8.0);
                            ui.vertical_centered(|ui| {
                                ui.label(egui::RichText::new("CROSS FADER ASSIGN").size(8.0).color(TXT_DIM));
                                horizontal_magvel_fader(ui, &mut st.crossfader, 368.0);
                            });
                        });

                        panel_divider_v(ui, body_h);

                        // ---------------- KOLOM 3: MASTER + METER L/R + CURVE ----------------
                        ui.vertical_centered(|ui| {
                            ui.set_width(82.0);
                            knob_rotary(ui, "master_lvl", &mut st.master_level, 0.0, 1.0, 0.72, 17.5, KnobStyle::Standard, "MASTER\nLEVEL", "-∞", "0");
                            let clip_col = if st.master_clip { LED_RED } else { Color32::from_rgb(72, 24, 24) };
                            ui.label(egui::RichText::new("CLIP").size(8.0).strong().color(clip_col));
                            ui.add_space(4.0);

                            ui.horizontal(|ui| {
                                ui.add_space(16.0);
                                let (ml, _) = ui.allocate_exact_size(vec2(9.5, 176.0), Sense::hover());
                                led_meter(ui.painter(), ml, st.master_meter_l, 13, Some(&master_db_labels));
                                ui.add_space(8.0);
                                let (mr, _) = ui.allocate_exact_size(vec2(9.5, 176.0), Sense::hover());
                                led_meter(ui.painter(), mr, st.master_meter_r, 13, None);
                            });
                            ui.label(egui::RichText::new("L   dB   R").size(8.0).color(TXT_DIM));

                            ui.add_space(12.0);
                            ui.label(egui::RichText::new("MASTER").size(8.5).color(TXT_WHITE));
                            if rect_lit_button(
                                ui,
                                vec2(62.0, 24.0),
                                "CUE",
                                st.master_cue,
                                CUE_ORANGE_ON,
                                CUE_ORANGE_OFF,
                                Color32::from_rgb(255, 214, 128),
                                9.5,
                            )
                            .clicked()
                            {
                                st.master_cue = !st.master_cue;
                            }

                            ui.add_space(6.0);
                            knob_rotary(ui, "booth", &mut st.booth_level, 0.0, 1.0, 0.0, 13.0, KnobStyle::Standard, "BOOTH\nMONITOR", "-∞", "0");

                            ui.add_space(4.0);
                            ui.label(egui::RichText::new("EQ CURVE").size(7.5).color(TXT_DIM));
                            ui.horizontal(|ui| {
                                if ui.selectable_label(st.eq_isolator, egui::RichText::new("ISO").size(8.0)).clicked() {
                                    st.eq_isolator = true;
                                }
                                if ui.selectable_label(!st.eq_isolator, egui::RichText::new("EQ").size(8.0)).clicked() {
                                    st.eq_isolator = false;
                                }
                            });

                            ui.add_space(6.0);
                            draw_curve_selector(ui, "CH FADER", &mut st.ch_fader_curve, false);
                            ui.add_space(6.0);
                            draw_curve_selector(ui, "CROSS FADER", &mut st.crossfader_curve, true);
                        });

                        panel_divider_v(ui, body_h);

                        // ---------------- KOLOM 4: SEND/RETURN + BEAT FX ----------------
                        ui.vertical_centered(|ui| {
                            ui.set_width(180.0);

                            // SEND / RETURN
                            ui.label(egui::RichText::new("SEND / RETURN").size(9.5).strong().color(TXT_WHITE));
                            ui.horizontal(|ui| {
                                if ui.selectable_label(!st.send_usb, egui::RichText::new("1/4\" JACK").size(7.5)).clicked() {
                                    st.send_usb = false;
                                }
                                if ui.selectable_label(st.send_usb, egui::RichText::new("USB").size(7.5)).clicked() {
                                    st.send_usb = true;
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new("RETURN:").size(7.5).color(TXT_DIM));
                                if ui.selectable_label(!st.return_insert, egui::RichText::new("AUX").size(7.5)).clicked() {
                                    st.return_insert = false;
                                }
                                if ui.selectable_label(st.return_insert, egui::RichText::new("INSERT").size(7.5)).clicked() {
                                    st.return_insert = true;
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.add_space(16.0);
                                knob_rotary(ui, "send_lvl", &mut st.send_level, 0.0, 1.0, 0.0, 14.0, KnobStyle::GreyTop, "LEVEL", "MIN", "MAX");
                                ui.add_space(12.0);
                                if blue_round_on_off(ui, 18.0, st.send_on).clicked() {
                                    st.send_on = !st.send_on;
                                }
                            });

                            ui.add_space(6.0);
                            panel_divider_h(ui, 174.0);

                            // BEAT FX
                            ui.label(egui::RichText::new("BEAT FX").size(9.5).strong().color(TXT_WHITE));

                            // Layar OLED hitam
                            let fracs = ["1/4", "1/2", "1", "2", "4"];
                            let (oled, _) = ui.allocate_exact_size(vec2(158.0, 50.0), Sense::hover());
                            let p = ui.painter();
                            p.rect_filled(oled, 3.0, BG_WELL);
                            p.rect_stroke(oled, 3.0, Stroke::new(1.2, LINE_DIV));
                            p.text(oled.left_top() + vec2(8.0, 12.0), Align2::LEFT_CENTER, "AUTO", FontId::monospace(8.5), Color32::WHITE);
                            p.text(
                                oled.center_top() + vec2(10.0, 15.0),
                                Align2::CENTER_CENTER,
                                format!("{:.0}", st.beat_fx_bpm),
                                FontId::monospace(18.0),
                                Color32::WHITE,
                            );
                            p.text(oled.right_top() + vec2(-8.0, 17.0), Align2::RIGHT_CENTER, "BPM", FontId::monospace(8.0), TXT_DIM);

                            let ch_lbl = match st.beat_fx_ch {
                                0 => "MIC",
                                1 => "1",
                                2 => "2",
                                3 => "3",
                                4 => "4",
                                5 => "MSTR",
                                6 => "CF A",
                                _ => "CF B",
                            };
                            p.text(
                                oled.left_bottom() + vec2(8.0, -11.0),
                                Align2::LEFT_CENTER,
                                format!("{}   {}   {}", fracs[st.beat_fx_frac_idx], BeatFxType::ALL[st.beat_fx_type].label(), ch_lbl),
                                FontId::monospace(8.0),
                                CUE_ORANGE_ON,
                            );

                            // < BEAT > dan tombol TAP
                            ui.horizontal(|ui| {
                                ui.add_space(16.0);
                                if rect_lit_button(ui, vec2(28.0, 20.0), "◀", false, BG_PANEL, Color32::from_rgb(34, 37, 42), TXT_WHITE, 9.0).clicked()
                                    && st.beat_fx_frac_idx > 0
                                {
                                    st.beat_fx_frac_idx -= 1;
                                }
                                ui.label(egui::RichText::new("BEAT").size(8.5).color(TXT_WHITE));
                                if rect_lit_button(ui, vec2(28.0, 20.0), "▶", false, BG_PANEL, Color32::from_rgb(34, 37, 42), TXT_WHITE, 9.0).clicked()
                                    && st.beat_fx_frac_idx + 1 < fracs.len()
                                {
                                    st.beat_fx_frac_idx += 1;
                                }
                                ui.add_space(8.0);
                                if rect_lit_button(ui, vec2(38.0, 20.0), "TAP", false, CUE_ORANGE_OFF, Color32::from_rgb(34, 37, 42), TXT_WHITE, 8.5).clicked() {
                                    let now = ui.input(|i| i.time);
                                    st.tap_tempo(now);
                                }
                            });

                            ui.add_space(4.0);
                            // FX FREQUENCY (3 tombol biru)
                            ui.label(egui::RichText::new("FX FREQUENCY").size(8.0).color(TXT_DIM));
                            ui.horizontal(|ui| {
                                ui.add_space(18.0);
                                if rect_lit_button(ui, vec2(44.0, 20.0), "LOW", st.beat_fx_low, BLUE_FX_OFF, BG_PANEL, BLUE_FX_ON, 8.5).clicked() {
                                    st.beat_fx_low = !st.beat_fx_low;
                                }
                                if rect_lit_button(ui, vec2(44.0, 20.0), "MID", st.beat_fx_mid, BLUE_FX_OFF, BG_PANEL, BLUE_FX_ON, 8.5).clicked() {
                                    st.beat_fx_mid = !st.beat_fx_mid;
                                }
                                if rect_lit_button(ui, vec2(44.0, 20.0), "HI", st.beat_fx_hi, BLUE_FX_OFF, BG_PANEL, BLUE_FX_ON, 8.5).clicked() {
                                    st.beat_fx_hi = !st.beat_fx_hi;
                                }
                            });

                            ui.add_space(4.0);
                            // Knob pilih 11 Beat FX + teks melingkar
                            draw_beat_fx_selector(ui, &mut st.beat_fx_type);
                            // Knob pilih channel + teks melingkar
                            draw_channel_assign_knob(ui, &mut st.beat_fx_ch);

                            ui.horizontal(|ui| {
                                ui.add_space(12.0);
                                knob_rotary(ui, "bfx_time", &mut st.beat_fx_time, 0.0, 1.0, 0.5, 11.5, KnobStyle::Standard, "TIME", "", "");
                                ui.add_space(10.0);
                                knob_rotary(ui, "bfx_depth", &mut st.beat_fx_depth, 0.0, 1.0, 0.3, 14.5, KnobStyle::Standard, "LEVEL/DEPTH", "MIN", "MAX");
                            });

                            if blue_round_on_off(ui, 22.0, st.beat_fx_on).clicked() {
                                st.beat_fx_on = !st.beat_fx_on;
                            }

                            ui.add_space(4.0);
                            ui.label(egui::RichText::new("4 CHANNEL DJ MIXER   DJM-750MK2").size(7.0).strong().color(TXT_DIM));
                        });
                    });
                });
        });
}