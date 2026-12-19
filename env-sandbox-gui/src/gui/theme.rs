//! Colours, global egui style, and a few reusable widgets.

use crate::models::Theme;
use eframe::egui::{self, Align, Align2, Color32, CornerRadius, FontId, Margin, RichText, Sense, Stroke, Ui, Vec2};

#[derive(Clone, Copy)]
pub struct Palette {
    pub sidebar: Color32,
    pub sidebar_text: Color32,
    pub sidebar_muted: Color32,
    pub sidebar_selected: Color32,
    pub sidebar_hover: Color32,
    pub accent: Color32,
    pub bg: Color32,
    pub card: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub input_bg: Color32,
    pub button: Color32,
    pub button_hover: Color32,
    pub primary: Color32,
    pub success: Color32,
    pub danger: Color32,
    pub warning: Color32,
    pub soft_success: Color32,
    pub soft_danger: Color32,
    pub soft_warning: Color32,
    pub soft_primary: Color32,
    pub term_bg: Color32,
    pub term_text: Color32,
    pub term_err: Color32,
    pub term_info: Color32,
    pub term_ok: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

impl Palette {
    pub fn new(theme: Theme) -> Palette {
        let common = Palette {
            sidebar: rgb(15, 27, 51),
            sidebar_text: rgb(226, 232, 244),
            sidebar_muted: rgb(139, 154, 184),
            sidebar_selected: rgb(30, 58, 107),
            sidebar_hover: rgb(24, 41, 76),
            accent: rgb(59, 130, 246),
            primary: rgb(37, 99, 235),
            success: rgb(22, 163, 74),
            danger: rgb(220, 38, 38),
            warning: rgb(217, 119, 6),
            term_bg: rgb(10, 15, 28),
            term_text: rgb(209, 213, 219),
            term_err: rgb(248, 113, 113),
            term_info: rgb(125, 211, 252),
            term_ok: rgb(74, 222, 128),
            // overwritten below
            bg: Color32::WHITE,
            card: Color32::WHITE,
            border: Color32::GRAY,
            text: Color32::BLACK,
            muted: Color32::GRAY,
            input_bg: Color32::WHITE,
            button: Color32::WHITE,
            button_hover: Color32::WHITE,
            soft_success: Color32::WHITE,
            soft_danger: Color32::WHITE,
            soft_warning: Color32::WHITE,
            soft_primary: Color32::WHITE,
        };
        match theme {
            Theme::Light => Palette {
                bg: rgb(243, 246, 251),
                card: rgb(255, 255, 255),
                border: rgb(221, 227, 238),
                text: rgb(31, 41, 55),
                muted: rgb(107, 114, 128),
                input_bg: rgb(249, 250, 252),
                button: rgb(233, 238, 247),
                button_hover: rgb(220, 229, 245),
                soft_success: rgb(220, 252, 231),
                soft_danger: rgb(254, 226, 226),
                soft_warning: rgb(254, 243, 199),
                soft_primary: rgb(219, 234, 254),
                ..common
            },
            Theme::Dark => Palette {
                bg: rgb(17, 24, 39),
                card: rgb(30, 41, 59),
                border: rgb(51, 65, 85),
                text: rgb(229, 231, 235),
                muted: rgb(148, 163, 184),
                input_bg: rgb(15, 23, 42),
                button: rgb(51, 65, 85),
                button_hover: rgb(71, 85, 105),
                soft_success: rgb(20, 60, 40),
                soft_danger: rgb(80, 30, 30),
                soft_warning: rgb(80, 60, 20),
                soft_primary: rgb(30, 58, 110),
                ..common
            },
        }
    }
}

pub fn apply(ctx: &egui::Context, pal: &Palette, theme: Theme) {
    let mut v = if theme == Theme::Dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = pal.bg;
    v.window_fill = pal.card;
    v.extreme_bg_color = pal.input_bg;
    v.faint_bg_color = pal.bg;
    v.window_stroke = Stroke::new(1.0, pal.border);
    v.window_corner_radius = CornerRadius::same(10);
    v.selection.bg_fill = pal.primary.linear_multiply(0.45);
    v.selection.stroke = Stroke::new(1.0, pal.primary);
    v.hyperlink_color = pal.primary;
    let r = CornerRadius::same(6);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = r;
        w.fg_stroke.color = pal.text;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, pal.border);
    v.widgets.inactive.bg_fill = pal.button;
    v.widgets.inactive.weak_bg_fill = pal.button;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, pal.border);
    v.widgets.hovered.bg_fill = pal.button_hover;
    v.widgets.hovered.weak_bg_fill = pal.button_hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, pal.primary);
    v.widgets.active.bg_fill = pal.button_hover;
    v.widgets.active.weak_bg_fill = pal.button_hover;
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 8.0);
        s.spacing.button_padding = Vec2::new(12.0, 6.0);
        s.spacing.interact_size.y = 30.0;
    });
}

// ---------------------------------------------------------------------------
// Reusable widgets
// ---------------------------------------------------------------------------

/// A rounded, bordered card with an optional icon + title.
pub fn card<R>(ui: &mut Ui, pal: &Palette, title: Option<(&str, &str)>, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .fill(pal.card)
        .stroke(Stroke::new(1.0, pal.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some((icon, text)) = title {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon).size(16.0).color(pal.primary));
                    ui.label(RichText::new(text).size(16.0).strong().color(pal.text));
                });
                ui.add_space(2.0);
            }
            add(ui)
        })
        .inner
}

pub fn primary_button(pal: &Palette, text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(Color32::WHITE).strong())
        .fill(pal.primary)
        .corner_radius(CornerRadius::same(6))
        .min_size(Vec2::new(0.0, 32.0))
}

pub fn danger_button(pal: &Palette, text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).color(Color32::WHITE).strong())
        .fill(pal.danger)
        .corner_radius(CornerRadius::same(6))
        .min_size(Vec2::new(0.0, 32.0))
}

pub fn small_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_string()).size(13.0)).min_size(Vec2::new(0.0, 26.0))
}

/// Small rounded label, used for status and severity.
pub fn badge(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) {
    egui::Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(9, 2))
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(text.to_string()).size(12.0).strong().color(fg)).wrap_mode(egui::TextWrapMode::Extend));
        });
}

/// A tinted row container used by the variable/directory lists.
pub fn row_frame(fill: Color32, border: Color32) -> egui::Frame {
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, border))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 6))
}

pub fn page_header(ui: &mut Ui, pal: &Palette, title: &str, subtitle: &str) {
    ui.label(RichText::new(title.to_string()).size(24.0).strong().color(pal.text));
    ui.label(RichText::new(subtitle.to_string()).size(13.0).color(pal.muted));
    ui.add_space(10.0);
}

pub fn field_label(ui: &mut Ui, pal: &Palette, text: &str) {
    ui.label(RichText::new(text.to_string()).size(13.0).strong().color(pal.muted));
}

/// Sidebar navigation row. Returns true when clicked.
pub fn nav_item(ui: &mut Ui, pal: &Palette, icon: &str, label: &str, selected: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 42.0), Sense::click());
    let painter = ui.painter().clone();
    if selected {
        painter.rect_filled(rect, CornerRadius::same(8), pal.sidebar_selected);
        painter.rect_filled(
            egui::Rect::from_min_size(rect.min + Vec2::new(0.0, 9.0), Vec2::new(4.0, rect.height() - 18.0)),
            CornerRadius::same(2),
            pal.accent,
        );
    } else if resp.hovered() {
        painter.rect_filled(rect, CornerRadius::same(8), pal.sidebar_hover);
    }
    let color = if selected { Color32::WHITE } else { pal.sidebar_text };
    painter.text(rect.left_center() + Vec2::new(20.0, 0.0), Align2::LEFT_CENTER, icon, FontId::proportional(17.0), color);
    painter.text(rect.left_center() + Vec2::new(48.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(15.0), color);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

/// Shield logo painted as a rounded blue square with a glyph.
pub fn logo(ui: &mut Ui, pal: &Palette, size: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same((size / 4.0) as u8), pal.primary);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, "🛡", FontId::proportional(size * 0.55), Color32::WHITE);
}

pub fn right_aligned<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.with_layout(egui::Layout::right_to_left(Align::Center), add).inner
}

/// One-line input row: widgets are added right-to-left, so put the buttons
/// first and the text field last; the field then takes exactly the space left.
pub fn input_row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal(|ui| ui.with_layout(egui::Layout::right_to_left(Align::Center), add).inner).inner
}
