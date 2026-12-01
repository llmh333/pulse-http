use eframe::egui::{
    self, Color32, CornerRadius, Frame, Margin, Pos2, Rect, RichText, Sense, Stroke, Vec2,
};

use super::App;
use super::theme::Palette;
use super::widgets;

impl App {
    pub(super) fn show_tabs(&mut self, ui: &mut egui::Ui, palette: &Palette) {
        let mut close = None;
        let mut duplicate = None;
        let mut select = None;
        let active_tab_run = self.active.as_ref().map(|run| run.tab_id);

        egui::Panel::top("request-tabs")
            .exact_size(42.0)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(palette.bg_base)
                    .inner_margin(Margin::symmetric(12, 5))
                    .stroke(Stroke::new(1.0, palette.border_subtle)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("+")
                                    .size(14.0)
                                    .color(palette.text_primary)
                                    .strong(),
                            )
                            .fill(palette.bg_surface)
                            .corner_radius(CornerRadius::same(6)),
                        )
                        .on_hover_text("New tab (Ctrl+T)")
                        .clicked()
                    {
                        self.workspace.new_tab();
                        self.focus_url = true;
                    }
                    self.curl_menu(ui, palette);
                    ui.separator();

                    egui::ScrollArea::horizontal()
                        .scroll_bar_visibility(
                            egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                        )
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                for (index, tab) in self.workspace.tabs.iter().enumerate() {
                                    let is_active = index == self.workspace.current;
                                    let is_running = active_tab_run == Some(tab.id);
                                    let dirty = tab.is_dirty();
                                    let name = tab
                                        .saved
                                        .as_ref()
                                        .map_or("Untitled", |saved| saved.entry.name.as_str());
                                    let tab_id = ui.make_persistent_id(("tab-card", tab.id));
                                    let prev_rect = ui
                                        .ctx()
                                        .memory(|mem| mem.data.get_temp::<Rect>(tab_id))
                                        .unwrap_or(Rect::NOTHING);
                                    let hovered = ui.rect_contains_pointer(prev_rect);
                                    let hover_t = ui.ctx().animate_bool_with_time(
                                        tab_id.with("hover"),
                                        hovered || is_active,
                                        0.12,
                                    );
                                    let active_t = ui.ctx().animate_bool_with_time_and_easing(
                                        tab_id.with("active"),
                                        is_active,
                                        0.15,
                                        egui::emath::easing::cubic_out,
                                    );

                                    let bg = if is_active {
                                        palette.bg_panel
                                    } else {
                                        Color32::TRANSPARENT
                                            .lerp_to_gamma(palette.bg_surface, hover_t * 0.85)
                                    };
                                    let border = if is_active {
                                        palette.border_strong
                                    } else {
                                        Color32::TRANSPARENT
                                            .lerp_to_gamma(palette.border_subtle, hover_t)
                                    };

                                    let mut close_rect = Rect::NOTHING;
                                    let card = Frame::new()
                                        .fill(bg)
                                        .stroke(Stroke::new(1.0, border))
                                        .corner_radius(CornerRadius::same(6))
                                        .inner_margin(Margin::symmetric(8, 4))
                                        .show(ui, |ui| {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = 6.0;
                                                widgets::verb_badge(
                                                    ui,
                                                    tab.request.verb,
                                                    palette,
                                                    true,
                                                );
                                                let title_color = if is_active {
                                                    palette.text_primary
                                                } else {
                                                    palette.text_secondary
                                                };
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(name)
                                                            .size(12.5)
                                                            .color(title_color)
                                                            .strong(),
                                                    )
                                                    .selectable(false),
                                                );
                                                if is_running {
                                                    widgets::pulse_dot(ui, true, palette);
                                                } else if dirty {
                                                    let (dot_rect, _) = ui.allocate_exact_size(
                                                        Vec2::splat(7.0),
                                                        Sense::hover(),
                                                    );
                                                    ui.painter().circle_filled(
                                                        dot_rect.center(),
                                                        3.0,
                                                        palette.accent,
                                                    );
                                                }

                                                let close_color = if hovered || is_active {
                                                    palette.text_secondary
                                                } else {
                                                    palette.text_muted.gamma_multiply(0.65)
                                                };
                                                let close_resp = ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new("×")
                                                                .size(13.0)
                                                                .color(close_color),
                                                        )
                                                        .frame(false)
                                                        .min_size(Vec2::splat(16.0)),
                                                    )
                                                    .on_hover_text("Close tab (Ctrl+W)");
                                                close_rect = close_resp.rect;
                                                if close_resp.clicked() {
                                                    close = Some(tab.id);
                                                }
                                            });
                                        });

                                    let card_rect = card.response.rect;
                                    ui.ctx()
                                        .memory_mut(|mem| mem.data.insert_temp(tab_id, card_rect));

                                    if active_t > 0.01 {
                                        let inset = (1.0 - active_t) * (card_rect.width() * 0.25);
                                        let bar = Rect::from_min_max(
                                            Pos2::new(
                                                card_rect.min.x + 8.0 + inset,
                                                card_rect.max.y - 2.0,
                                            ),
                                            Pos2::new(
                                                card_rect.max.x - 8.0 - inset,
                                                card_rect.max.y,
                                            ),
                                        );
                                        ui.painter().rect_filled(
                                            bar,
                                            CornerRadius::same(1),
                                            palette.accent.gamma_multiply(active_t),
                                        );
                                    }

                                    let interact_rect = card_rect
                                        .with_max_x((close_rect.min.x - 2.0).max(card_rect.min.x));
                                    let interact = ui.interact(
                                        interact_rect,
                                        tab_id.with("click"),
                                        Sense::click(),
                                    );
                                    if interact.clicked() {
                                        select = Some(index);
                                    }
                                    if interact.middle_clicked() {
                                        close = Some(tab.id);
                                    }
                                    interact.context_menu(|ui| {
                                        if ui.button("Duplicate tab").clicked() {
                                            duplicate = Some(tab.id);
                                            ui.close();
                                        }
                                        if ui.button("Close tab").clicked() {
                                            close = Some(tab.id);
                                            ui.close();
                                        }
                                    });
                                }
                            });
                        });
                });
            });

        if let Some(index) = select {
            self.workspace.current = index;
        }
        if let Some(id) = close {
            self.request_close(id);
        }
        if let Some(id) = duplicate {
            self.workspace.duplicate(id);
            self.focus_url = true;
        }
    }
}
