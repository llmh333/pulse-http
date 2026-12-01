use std::f32::consts::FRAC_PI_2;

use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Frame, Id, Margin, Pos2, Rect, Response, RichText,
    Sense, Shape, Stroke, StrokeKind, TextEdit, Ui, Vec2, emath::easing, epaint::RectShape,
};
use pulse_http::http::Verb;

use super::theme::Palette;

#[derive(Clone, Copy)]
pub(super) enum BannerKind {
    Info,
    Warning,
    Danger,
    Success,
}

pub(super) struct SegmentOption<'a, T> {
    pub(super) value: T,
    pub(super) label: &'a str,
    pub(super) count: Option<usize>,
    pub(super) active_dot: bool,
}

impl<'a, T> SegmentOption<'a, T> {
    pub(super) const fn new(value: T, label: &'a str) -> Self {
        Self {
            value,
            label,
            count: None,
            active_dot: false,
        }
    }

    pub(super) const fn with_count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    pub(super) const fn with_dot(mut self, active: bool) -> Self {
        self.active_dot = active;
        self
    }
}

pub(super) fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if (bytes as f64) < MIB {
        format!("{:.2} KiB", bytes as f64 / KIB)
    } else {
        format!("{:.2} MiB", bytes as f64 / MIB)
    }
}

pub(super) const fn status_reason(status: u16) -> &'static str {
    match status {
        100 => "Continue",
        101 => "Switching Protocols",
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        206 => "Partial Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        307 => "Temporary Redirect",
        308 => "Permanent Redirect",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        408 => "Request Timeout",
        409 => "Conflict",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Content",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    }
}

pub(super) fn verb_badge(ui: &mut Ui, verb: Verb, palette: &Palette, compact: bool) {
    let (bg, fg) = palette.verb_colors(verb);
    let label = if compact && verb == Verb::Options {
        "OPT"
    } else if compact && verb == Verb::Delete {
        "DEL"
    } else {
        verb.label()
    };
    let font_size = if compact { 9.5 } else { 10.5 };
    let pad = if compact {
        Margin::symmetric(5, 1)
    } else {
        Margin::symmetric(7, 2)
    };
    Frame::new()
        .fill(bg)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(pad)
        .show(ui, |ui| {
            ui.label(
                RichText::new(label)
                    .font(FontId::monospace(font_size))
                    .color(fg)
                    .strong(),
            );
        });
}

pub(super) fn status_badge(ui: &mut Ui, status: u16, palette: &Palette) {
    let (bg, fg) = palette.status_colors(status);
    let reason = status_reason(status);
    let text = if reason.is_empty() {
        status.to_string()
    } else {
        format!("{status} {reason}")
    };
    Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0, fg.gamma_multiply(0.28)))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(text).size(12.0).color(fg).strong());
        });
}

pub(super) fn metric_chip(ui: &mut Ui, text: &str, palette: &Palette) -> Response {
    Frame::new()
        .fill(palette.bg_surface)
        .stroke(Stroke::new(1.0, palette.border_subtle))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(8, 3))
        .show(ui, |ui| {
            ui.label(
                RichText::new(text)
                    .size(11.5)
                    .color(palette.text_secondary)
                    .monospace(),
            );
        })
        .response
}

#[derive(Clone, Copy)]
enum ButtonTone {
    Accent,
    Danger,
}

fn styled_button(
    ui: &mut Ui,
    enabled: bool,
    text: &str,
    min_size: Vec2,
    tone: ButtonTone,
    palette: &Palette,
) -> Response {
    let (fill, fg, stroke) = match tone {
        ButtonTone::Accent => (palette.accent, palette.accent_fg, palette.accent),
        ButtonTone::Danger => (
            palette.danger_soft,
            palette.danger,
            palette.danger.gamma_multiply(0.5),
        ),
    };
    let button = egui::Button::new(
        RichText::new(text)
            .color(if enabled { fg } else { palette.text_muted })
            .strong(),
    )
    .fill(if enabled { fill } else { palette.bg_surface })
    .stroke(Stroke::new(
        1.0,
        if enabled {
            stroke
        } else {
            palette.border_subtle
        },
    ))
    .min_size(min_size)
    .corner_radius(CornerRadius::same(6));
    ui.add_enabled(enabled, button)
}

pub(super) fn accent_button_sized(
    ui: &mut Ui,
    enabled: bool,
    text: &str,
    min_size: Vec2,
    palette: &Palette,
) -> Response {
    styled_button(ui, enabled, text, min_size, ButtonTone::Accent, palette)
}

pub(super) fn accent_button(ui: &mut Ui, enabled: bool, text: &str, palette: &Palette) -> Response {
    accent_button_sized(ui, enabled, text, Vec2::ZERO, palette)
}

pub(super) fn danger_button_sized(
    ui: &mut Ui,
    enabled: bool,
    text: &str,
    min_size: Vec2,
    palette: &Palette,
) -> Response {
    styled_button(ui, enabled, text, min_size, ButtonTone::Danger, palette)
}

pub(super) fn danger_button(ui: &mut Ui, enabled: bool, text: &str, palette: &Palette) -> Response {
    danger_button_sized(ui, enabled, text, Vec2::ZERO, palette)
}

pub(super) fn segmented_tabs<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: Id,
    options: &[SegmentOption<'_, T>],
    selected: &mut T,
    palette: &Palette,
) -> bool {
    let mut changed = false;
    Frame::new()
        .fill(palette.bg_surface)
        .stroke(Stroke::new(1.0, palette.border_subtle))
        .corner_radius(CornerRadius::same(7))
        .inner_margin(Margin::same(3))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let container_left = ui.cursor().min.x;
            let pill_shape = ui.painter().add(Shape::Noop);
            let mut active_rect: Option<Rect> = None;

            ui.horizontal(|ui| {
                for (idx, option) in options.iter().enumerate() {
                    let is_selected = *selected == option.value;
                    let text_color = if is_selected {
                        palette.text_primary
                    } else {
                        palette.text_secondary
                    };
                    let item_id = id.with(("seg", idx));
                    let hover_t = ui.ctx().animate_bool_with_time(
                        item_id.with("hover"),
                        ui.rect_contains_pointer(
                            ui.ctx()
                                .memory(|mem| mem.data.get_temp::<Rect>(item_id))
                                .unwrap_or(Rect::NOTHING),
                        ),
                        0.12,
                    );

                    let response = ui
                        .scope(|ui| {
                            let mut frame = Frame::new()
                                .corner_radius(CornerRadius::same(5))
                                .inner_margin(Margin::symmetric(9, 4));
                            if !is_selected && hover_t > 0.0 {
                                frame = frame
                                    .fill(palette.bg_surface_hover.gamma_multiply(hover_t * 0.7));
                            }
                            frame.show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    let label = if is_selected {
                                        RichText::new(option.label)
                                            .size(12.5)
                                            .color(text_color)
                                            .strong()
                                    } else {
                                        RichText::new(option.label).size(12.5).color(text_color)
                                    };
                                    ui.label(label);
                                    if let Some(count) = option.count.filter(|c| *c > 0) {
                                        Frame::new()
                                            .fill(if is_selected {
                                                palette.accent_soft
                                            } else {
                                                palette.bg_panel
                                            })
                                            .corner_radius(CornerRadius::same(8))
                                            .inner_margin(Margin::symmetric(5, 0))
                                            .show(ui, |ui| {
                                                ui.label(
                                                    RichText::new(count.to_string())
                                                        .size(10.5)
                                                        .color(if is_selected {
                                                            palette.accent
                                                        } else {
                                                            palette.text_secondary
                                                        })
                                                        .strong(),
                                                );
                                            });
                                    } else if option.active_dot {
                                        let (dot_rect, _) = ui
                                            .allocate_exact_size(Vec2::splat(6.0), Sense::hover());
                                        ui.painter().circle_filled(
                                            dot_rect.center(),
                                            3.0,
                                            palette.accent,
                                        );
                                    }
                                });
                            })
                        })
                        .response;

                    let interact = ui.interact(response.rect, item_id, Sense::click());
                    ui.ctx()
                        .memory_mut(|mem| mem.data.insert_temp(item_id, response.rect));

                    if interact.clicked() && *selected != option.value {
                        *selected = option.value;
                        changed = true;
                    }
                    if *selected == option.value {
                        active_rect = Some(response.rect);
                    }
                }
            });

            if let Some(rect) = active_rect {
                let target_rel_x = rect.min.x - container_left;
                let target_w = rect.width();
                let anim_rel_x =
                    ui.ctx()
                        .animate_value_with_time(id.with("pill-x"), target_rel_x, 0.16);
                let anim_w = ui
                    .ctx()
                    .animate_value_with_time(id.with("pill-w"), target_w, 0.16);
                let pill_rect = Rect::from_min_size(
                    Pos2::new(container_left + anim_rel_x, rect.min.y),
                    Vec2::new(anim_w, rect.height()),
                );
                ui.painter().set(
                    pill_shape,
                    RectShape::new(
                        pill_rect,
                        CornerRadius::same(5),
                        palette.bg_panel,
                        Stroke::new(1.0, palette.border_subtle),
                        StrokeKind::Inside,
                    ),
                );
            }
        });
    changed
}

pub(super) fn pulse_loader(ui: &mut Ui, id: Id, label: &str, palette: &Palette) {
    let time = ui.input(|i| i.time) as f32;
    ui.ctx().request_repaint();

    Frame::new()
        .fill(palette.bg_surface)
        .stroke(Stroke::new(1.0, palette.border_subtle))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(12, 10))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                let center = dot_rect.center();
                let pulse = (time * 3.8).sin() * 0.5 + 0.5;
                ui.painter().circle_filled(
                    center,
                    3.0 + pulse * 3.5,
                    palette.accent.gamma_multiply(0.18 + (1.0 - pulse) * 0.22),
                );
                ui.painter().circle_filled(center, 3.2, palette.accent);

                ui.label(RichText::new(label).color(palette.text_primary).strong());
            });
            ui.add_space(6.0);
            let desired_width = ui.available_width().max(60.0);
            let (bar_rect, _) =
                ui.allocate_exact_size(Vec2::new(desired_width, 4.0), Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(bar_rect, CornerRadius::same(2), palette.bg_base);

            let phase = (time * 0.85).fract();
            let seg_width = (bar_rect.width() * 0.32).max(24.0);
            let travel = bar_rect.width() + seg_width;
            let start_x = bar_rect.min.x - seg_width + travel * easing::sin_in_out(phase);
            let clamped = Rect::from_min_max(
                Pos2::new(start_x.max(bar_rect.min.x), bar_rect.min.y),
                Pos2::new((start_x + seg_width).min(bar_rect.max.x), bar_rect.max.y),
            );
            if clamped.width() > 0.0 {
                painter.rect_filled(clamped, CornerRadius::same(2), palette.accent);
            }
        });
    let _ = id;
}

pub(super) fn pulse_dot(ui: &mut Ui, active: bool, palette: &Palette) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
    let center = rect.center();
    if active {
        let time = ui.input(|i| i.time) as f32;
        ui.ctx().request_repaint();
        let wave = (time * 4.2).sin() * 0.5 + 0.5;
        ui.painter().circle_filled(
            center,
            2.5 + wave * 2.5,
            palette.accent.gamma_multiply(0.25 + (1.0 - wave) * 0.25),
        );
        ui.painter().circle_filled(center, 2.8, palette.accent);
    } else {
        ui.painter()
            .circle_filled(center, 2.5, palette.accent.gamma_multiply(0.55));
    }
}

pub(super) fn animate_appear(ctx: &egui::Context, id: Id, duration: f32) -> f32 {
    let now = ctx.input(|i| i.time);
    let start = ctx.memory_mut(|mem| *mem.data.get_temp_mut_or_insert_with(id, || now));
    let raw = ((now - start) as f32 / duration.max(0.01)).clamp(0.0, 1.0);
    if raw < 1.0 {
        ctx.request_repaint();
    }
    easing::cubic_out(raw)
}

pub(super) fn banner(ui: &mut Ui, id: Id, kind: BannerKind, text: &str, palette: &Palette) {
    let (bg, fg) = match kind {
        BannerKind::Info => (palette.info_soft, palette.info),
        BannerKind::Warning => (palette.warning_soft, palette.warning),
        BannerKind::Danger => (palette.danger_soft, palette.danger),
        BannerKind::Success => (palette.success_soft, palette.success),
    };
    let fade = animate_appear(ui.ctx(), id, 0.16);
    ui.scope(|ui| {
        ui.multiply_opacity(fade);
        let resp = Frame::new()
            .fill(bg)
            .stroke(Stroke::new(1.0, fg.gamma_multiply(0.3)))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(10, 6))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(4.0);
                    ui.label(RichText::new(text).size(12.5).color(palette.text_primary));
                });
            })
            .response;
        let stripe = Rect::from_min_max(
            resp.rect.min + Vec2::new(1.0, 4.0),
            Pos2::new(resp.rect.min.x + 4.0, resp.rect.max.y - 4.0),
        );
        ui.painter().rect_filled(stripe, CornerRadius::same(2), fg);
    });
}

pub(super) fn chevron_icon(ui: &mut Ui, id: Id, expanded: bool, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
    let t = ui
        .ctx()
        .animate_bool_with_time_and_easing(id, expanded, 0.16, easing::cubic_out);
    let angle = t * FRAC_PI_2;
    let rot = egui::emath::Rot2::from_angle(angle);
    let center = rect.center();
    let pts = [
        center + rot * Vec2::new(-2.0, -3.5),
        center + rot * Vec2::new(2.5, 0.0),
        center + rot * Vec2::new(-2.0, 3.5),
    ];
    ui.painter()
        .line_segment([pts[0], pts[1]], Stroke::new(1.6, color));
    ui.painter()
        .line_segment([pts[1], pts[2]], Stroke::new(1.6, color));
}

pub(super) fn search_field(
    ui: &mut Ui,
    id: Id,
    text: &mut String,
    hint: &str,
    focus: bool,
    palette: &Palette,
) -> Response {
    let mut output_resp = None;
    Frame::new()
        .fill(palette.bg_input)
        .stroke(Stroke::new(1.0, palette.border_subtle))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(7, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 5.0;
                let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(13.0), Sense::hover());
                let c = icon_rect.center() - Vec2::splat(1.0);
                let stroke = Stroke::new(1.3, palette.text_muted);
                ui.painter().circle_stroke(c, 3.6, stroke);
                ui.painter()
                    .line_segment([c + Vec2::splat(2.6), c + Vec2::splat(5.5)], stroke);

                let clear_space = if text.is_empty() { 0.0 } else { 20.0 };
                let field = ui.add(
                    TextEdit::singleline(text)
                        .id(id)
                        .frame(Frame::NONE)
                        .desired_width((ui.available_width() - clear_space).max(40.0))
                        .hint_text(hint),
                );
                if focus {
                    field.request_focus();
                }
                if !text.is_empty()
                    && ui
                        .add(
                            egui::Button::new(
                                RichText::new("×").size(13.0).color(palette.text_secondary),
                            )
                            .frame(false),
                        )
                        .on_hover_text("Clear search")
                        .clicked()
                {
                    text.clear();
                }
                output_resp = Some(field);
            });
        });
    output_resp.expect("search field response")
}

pub(super) fn empty_state(ui: &mut Ui, title: &str, subtitle: &str, palette: &Palette) {
    ui.add_space(16.0);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new(title)
                .size(13.5)
                .color(palette.text_secondary)
                .strong(),
        );
        if !subtitle.is_empty() {
            ui.add_space(2.0);
            ui.label(RichText::new(subtitle).size(12.0).color(palette.text_muted));
        }
    });
    ui.add_space(8.0);
}

#[allow(dead_code)]
pub(super) fn row_hover_fill(
    ui: &mut Ui,
    id: Id,
    hovered: bool,
    selected: bool,
    palette: &Palette,
) -> Color32 {
    let t = ui
        .ctx()
        .animate_bool_with_time(id, hovered || selected, 0.10);
    if selected {
        palette.accent_soft
    } else if t > 0.0 {
        Color32::TRANSPARENT.lerp_to_gamma(palette.bg_surface_hover, t)
    } else {
        Color32::TRANSPARENT
    }
}

pub(super) fn fade_reveal(ui: &mut Ui, id: Id, visible: bool, add: impl FnOnce(&mut Ui)) {
    let alpha = ui
        .ctx()
        .animate_bool_with_time_and_easing(id, visible, 0.18, easing::cubic_out);
    if alpha <= 0.01 {
        return;
    }
    ui.scope(|ui| {
        if alpha < 1.0 {
            ui.multiply_opacity(alpha);
        }
        add(ui);
    });
}

#[allow(dead_code)]
pub(super) fn align_center_y(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.with_layout(egui::Layout::left_to_right(Align::Center), add);
}

#[cfg(test)]
mod tests {
    use super::{format_bytes, status_reason};

    #[test]
    fn formats_bytes_into_human_readable_units() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(1024), "1.00 KiB");
        assert_eq!(format_bytes(1_572_864), "1.50 MiB");
    }

    #[test]
    fn maps_common_http_status_reasons() {
        assert_eq!(status_reason(200), "OK");
        assert_eq!(status_reason(404), "Not Found");
        assert_eq!(status_reason(503), "Service Unavailable");
        assert_eq!(status_reason(599), "");
    }
}
