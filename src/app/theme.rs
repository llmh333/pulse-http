use eframe::egui::{self, Color32, CornerRadius, Margin, Shadow, Stroke, Visuals};
use pulse_http::http::Verb;

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub(crate) dark: bool,
    pub(crate) bg_base: Color32,
    pub(crate) bg_panel: Color32,
    pub(crate) bg_surface: Color32,
    pub(crate) bg_surface_hover: Color32,
    pub(crate) bg_input: Color32,
    pub(crate) border_subtle: Color32,
    pub(crate) border_strong: Color32,
    pub(crate) text_primary: Color32,
    pub(crate) text_secondary: Color32,
    pub(crate) text_muted: Color32,
    pub(crate) accent: Color32,
    pub(crate) accent_hover: Color32,
    pub(crate) accent_fg: Color32,
    pub(crate) accent_soft: Color32,
    pub(crate) success: Color32,
    pub(crate) success_soft: Color32,
    pub(crate) warning: Color32,
    pub(crate) warning_soft: Color32,
    pub(crate) danger: Color32,
    pub(crate) danger_soft: Color32,
    pub(crate) info: Color32,
    pub(crate) info_soft: Color32,
    pub(crate) purple: Color32,
    pub(crate) purple_soft: Color32,
    pub(crate) cyan: Color32,
    pub(crate) cyan_soft: Color32,
}

impl Palette {
    pub(super) const fn dark() -> Self {
        Self {
            dark: true,
            bg_base: Color32::from_rgb(15, 20, 25),
            bg_panel: Color32::from_rgb(20, 27, 34),
            bg_surface: Color32::from_rgb(27, 36, 45),
            bg_surface_hover: Color32::from_rgb(35, 46, 58),
            bg_input: Color32::from_rgb(12, 17, 22),
            border_subtle: Color32::from_rgb(40, 51, 63),
            border_strong: Color32::from_rgb(63, 81, 99),
            text_primary: Color32::from_rgb(232, 238, 244),
            text_secondary: Color32::from_rgb(160, 174, 188),
            text_muted: Color32::from_rgb(112, 126, 140),
            accent: Color32::from_rgb(56, 211, 175),
            accent_hover: Color32::from_rgb(80, 224, 190),
            accent_fg: Color32::from_rgb(8, 28, 23),
            accent_soft: Color32::from_rgb(24, 62, 58),
            success: Color32::from_rgb(74, 222, 128),
            success_soft: Color32::from_rgb(22, 56, 38),
            warning: Color32::from_rgb(251, 191, 36),
            warning_soft: Color32::from_rgb(64, 48, 20),
            danger: Color32::from_rgb(248, 113, 113),
            danger_soft: Color32::from_rgb(68, 28, 34),
            info: Color32::from_rgb(96, 165, 250),
            info_soft: Color32::from_rgb(25, 46, 77),
            purple: Color32::from_rgb(192, 132, 252),
            purple_soft: Color32::from_rgb(52, 34, 74),
            cyan: Color32::from_rgb(34, 211, 238),
            cyan_soft: Color32::from_rgb(20, 55, 66),
        }
    }

    pub(super) const fn light() -> Self {
        Self {
            dark: false,
            bg_base: Color32::from_rgb(244, 247, 246),
            bg_panel: Color32::from_rgb(252, 253, 253),
            bg_surface: Color32::from_rgb(236, 241, 239),
            bg_surface_hover: Color32::from_rgb(225, 233, 230),
            bg_input: Color32::from_rgb(255, 255, 255),
            border_subtle: Color32::from_rgb(214, 223, 219),
            border_strong: Color32::from_rgb(174, 189, 183),
            text_primary: Color32::from_rgb(20, 29, 27),
            text_secondary: Color32::from_rgb(78, 94, 89),
            text_muted: Color32::from_rgb(122, 138, 133),
            accent: Color32::from_rgb(13, 136, 107),
            accent_hover: Color32::from_rgb(10, 115, 90),
            accent_fg: Color32::from_rgb(255, 255, 255),
            accent_soft: Color32::from_rgb(209, 240, 231),
            success: Color32::from_rgb(21, 128, 61),
            success_soft: Color32::from_rgb(220, 245, 228),
            warning: Color32::from_rgb(180, 105, 14),
            warning_soft: Color32::from_rgb(254, 240, 215),
            danger: Color32::from_rgb(198, 40, 40),
            danger_soft: Color32::from_rgb(253, 226, 226),
            info: Color32::from_rgb(29, 99, 206),
            info_soft: Color32::from_rgb(222, 235, 253),
            purple: Color32::from_rgb(126, 58, 214),
            purple_soft: Color32::from_rgb(239, 228, 253),
            cyan: Color32::from_rgb(14, 116, 144),
            cyan_soft: Color32::from_rgb(217, 242, 249),
        }
    }

    pub(super) fn resolve(ctx: &egui::Context, dark: bool) -> (Self, bool) {
        let t = ctx.animate_bool_with_time_and_easing(
            egui::Id::unique("pulse-theme-crossfade"),
            dark,
            0.22,
            egui::emath::easing::cubic_out,
        );
        let animating = t > 0.0 && t < 1.0;
        let palette = if t >= 1.0 {
            Self::dark()
        } else if t <= 0.0 {
            Self::light()
        } else {
            Self::lerp(Self::light(), Self::dark(), t)
        };
        (palette, animating)
    }

    fn lerp(a: Self, b: Self, t: f32) -> Self {
        Self {
            dark: t >= 0.5,
            bg_base: a.bg_base.lerp_to_gamma(b.bg_base, t),
            bg_panel: a.bg_panel.lerp_to_gamma(b.bg_panel, t),
            bg_surface: a.bg_surface.lerp_to_gamma(b.bg_surface, t),
            bg_surface_hover: a.bg_surface_hover.lerp_to_gamma(b.bg_surface_hover, t),
            bg_input: a.bg_input.lerp_to_gamma(b.bg_input, t),
            border_subtle: a.border_subtle.lerp_to_gamma(b.border_subtle, t),
            border_strong: a.border_strong.lerp_to_gamma(b.border_strong, t),
            text_primary: a.text_primary.lerp_to_gamma(b.text_primary, t),
            text_secondary: a.text_secondary.lerp_to_gamma(b.text_secondary, t),
            text_muted: a.text_muted.lerp_to_gamma(b.text_muted, t),
            accent: a.accent.lerp_to_gamma(b.accent, t),
            accent_hover: a.accent_hover.lerp_to_gamma(b.accent_hover, t),
            accent_fg: a.accent_fg.lerp_to_gamma(b.accent_fg, t),
            accent_soft: a.accent_soft.lerp_to_gamma(b.accent_soft, t),
            success: a.success.lerp_to_gamma(b.success, t),
            success_soft: a.success_soft.lerp_to_gamma(b.success_soft, t),
            warning: a.warning.lerp_to_gamma(b.warning, t),
            warning_soft: a.warning_soft.lerp_to_gamma(b.warning_soft, t),
            danger: a.danger.lerp_to_gamma(b.danger, t),
            danger_soft: a.danger_soft.lerp_to_gamma(b.danger_soft, t),
            info: a.info.lerp_to_gamma(b.info, t),
            info_soft: a.info_soft.lerp_to_gamma(b.info_soft, t),
            purple: a.purple.lerp_to_gamma(b.purple, t),
            purple_soft: a.purple_soft.lerp_to_gamma(b.purple_soft, t),
            cyan: a.cyan.lerp_to_gamma(b.cyan, t),
            cyan_soft: a.cyan_soft.lerp_to_gamma(b.cyan_soft, t),
        }
    }

    pub(super) fn verb_colors(self, verb: Verb) -> (Color32, Color32) {
        match verb {
            Verb::Get => (self.success_soft, self.success),
            Verb::Post => (self.warning_soft, self.warning),
            Verb::Put => (self.info_soft, self.info),
            Verb::Patch => (self.purple_soft, self.purple),
            Verb::Delete => (self.danger_soft, self.danger),
            Verb::Head => (self.cyan_soft, self.cyan),
            Verb::Options => (self.bg_surface, self.text_secondary),
        }
    }

    pub(super) fn status_colors(self, status: u16) -> (Color32, Color32) {
        match status {
            200..=299 => (self.success_soft, self.success),
            300..=399 => (self.info_soft, self.info),
            400..=499 => (self.warning_soft, self.warning),
            500..=599 => (self.danger_soft, self.danger),
            _ => (self.bg_surface, self.text_secondary),
        }
    }
}

pub(super) fn apply_visuals(ctx: &egui::Context, palette: &Palette) {
    let mut visuals = if palette.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.panel_fill = palette.bg_base;
    visuals.window_fill = palette.bg_panel;
    visuals.extreme_bg_color = palette.bg_input;
    visuals.faint_bg_color = palette.bg_surface;
    visuals.code_bg_color = palette.bg_input;

    visuals.override_text_color = Some(palette.text_primary);
    visuals.weak_text_color = Some(palette.text_secondary);
    visuals.hyperlink_color = palette.accent;
    visuals.warn_fg_color = palette.warning;
    visuals.error_fg_color = palette.danger;

    visuals.selection.bg_fill = palette.accent_soft;
    visuals.selection.stroke = Stroke::new(1.0, palette.accent);

    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.menu_corner_radius = CornerRadius::same(8);
    visuals.window_stroke = Stroke::new(1.0, palette.border_subtle);
    visuals.window_shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(if palette.dark { 110 } else { 32 }),
    };
    visuals.popup_shadow = Shadow {
        offset: [0, 4],
        blur: 14,
        spread: 0,
        color: Color32::from_black_alpha(if palette.dark { 90 } else { 24 }),
    };

    let rounding = CornerRadius::same(6);

    visuals.widgets.noninteractive.bg_fill = palette.bg_panel;
    visuals.widgets.noninteractive.weak_bg_fill = palette.bg_surface;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, palette.border_subtle);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, palette.text_secondary);
    visuals.widgets.noninteractive.corner_radius = rounding;

    visuals.widgets.inactive.bg_fill = palette.bg_surface;
    visuals.widgets.inactive.weak_bg_fill = palette.bg_surface;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, palette.border_subtle);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, palette.text_primary);
    visuals.widgets.inactive.corner_radius = rounding;

    visuals.widgets.hovered.bg_fill = palette.bg_surface_hover;
    visuals.widgets.hovered.weak_bg_fill = palette.bg_surface_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, palette.border_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, palette.text_primary);
    visuals.widgets.hovered.corner_radius = rounding;
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = palette.accent_soft;
    visuals.widgets.active.weak_bg_fill = palette.accent_soft;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, palette.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, palette.text_primary);
    visuals.widgets.active.corner_radius = rounding;
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = palette.bg_surface_hover;
    visuals.widgets.open.weak_bg_fill = palette.bg_surface_hover;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, palette.accent);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, palette.text_primary);
    visuals.widgets.open.corner_radius = rounding;

    visuals.text_cursor.blink = false;

    ctx.set_visuals(visuals);
    ctx.global_style_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.window_margin = Margin::same(14);
        style.spacing.interact_size.y = 28.0;
        style.animation_time = 0.14;
    });
}

#[cfg(test)]
mod tests {
    use super::Palette;
    use pulse_http::http::Verb;

    #[test]
    fn palettes_provide_distinct_verb_and_status_styles() {
        for palette in [Palette::dark(), Palette::light()] {
            let get = palette.verb_colors(Verb::Get);
            let delete = palette.verb_colors(Verb::Delete);
            assert_ne!(get, delete);
            assert_ne!(palette.status_colors(200), palette.status_colors(500));
            assert_ne!(palette.status_colors(302), palette.status_colors(404));
        }
    }
}
