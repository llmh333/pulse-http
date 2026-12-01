use eframe::egui::{self, CornerRadius, Frame, Margin, RichText, Stroke};

use super::App;
use super::theme::Palette;
use super::widgets;

impl App {
    pub(super) fn show_toolbar(&mut self, ui: &mut egui::Ui, palette: &Palette) {
        let in_flight = self.active.is_some() || self.environment.is_preparing();
        let current_dirty = self.workspace.tabs[self.workspace.current].is_dirty();

        egui::Panel::top("workspace-toolbar")
            .exact_size(46.0)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(palette.bg_panel)
                    .inner_margin(Margin::symmetric(12, 7))
                    .stroke(Stroke::new(1.0, palette.border_subtle)),
            )
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    let sidebar_active = self.preferences.sidebar_open;
                    let sidebar_btn = egui::Button::new(
                        RichText::new(if sidebar_active {
                            "Sidebar"
                        } else {
                            "Show sidebar"
                        })
                        .size(12.5)
                        .color(if sidebar_active {
                            palette.accent
                        } else {
                            palette.text_secondary
                        }),
                    )
                    .fill(if sidebar_active {
                        palette.accent_soft
                    } else {
                        palette.bg_surface
                    })
                    .stroke(Stroke::new(
                        1.0,
                        if sidebar_active {
                            palette.accent.gamma_multiply(0.45)
                        } else {
                            palette.border_subtle
                        },
                    ))
                    .corner_radius(CornerRadius::same(6));

                    if ui
                        .add(sidebar_btn)
                        .on_hover_text(if sidebar_active {
                            "Collapse sidebar"
                        } else {
                            "Expand sidebar"
                        })
                        .clicked()
                    {
                        self.preferences.sidebar_open = !self.preferences.sidebar_open;
                    }

                    ui.add_space(4.0);
                    widgets::pulse_dot(ui, in_flight, palette);
                    ui.label(
                        RichText::new("Pulse")
                            .size(14.5)
                            .color(palette.text_primary)
                            .strong(),
                    );
                    Frame::new()
                        .fill(palette.bg_surface)
                        .stroke(Stroke::new(1.0, palette.border_subtle))
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(Margin::symmetric(5, 1))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new("HTTP")
                                    .size(10.0)
                                    .color(palette.text_secondary)
                                    .monospace()
                                    .strong(),
                            );
                        });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let theme_label = if self.preferences.dark {
                            "Light theme"
                        } else {
                            "Dark theme"
                        };
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(theme_label)
                                        .size(12.5)
                                        .color(palette.text_secondary),
                                )
                                .fill(palette.bg_surface)
                                .corner_radius(CornerRadius::same(6)),
                            )
                            .clicked()
                        {
                            self.preferences.dark = !self.preferences.dark;
                        }

                        let save_btn = if current_dirty {
                            egui::Button::new(
                                RichText::new("Save •")
                                    .size(12.5)
                                    .color(palette.accent)
                                    .strong(),
                            )
                            .fill(palette.accent_soft)
                            .stroke(Stroke::new(1.0, palette.accent.gamma_multiply(0.5)))
                            .corner_radius(CornerRadius::same(6))
                        } else {
                            egui::Button::new(
                                RichText::new("Save request")
                                    .size(12.5)
                                    .color(palette.text_primary),
                            )
                            .fill(palette.bg_surface)
                            .corner_radius(CornerRadius::same(6))
                        };
                        if ui
                            .add(save_btn)
                            .on_hover_text("Save request (Ctrl+S)")
                            .clicked()
                        {
                            self.begin_save();
                        }

                        self.environment_selector(ui, palette);

                        ui.menu_button(
                            RichText::new("Network")
                                .size(12.5)
                                .color(palette.text_primary),
                            |ui| {
                                ui.set_min_width(275.0);
                                ui.label(
                                    RichText::new("Timeouts & Redirects")
                                        .size(11.5)
                                        .color(palette.text_secondary)
                                        .strong(),
                                );
                                ui.add_space(2.0);
                                network_row(ui, "Connect timeout", |ui| {
                                    ui.add(
                                        egui::DragValue::new(&mut self.preferences.connect_seconds)
                                            .range(1..=120)
                                            .suffix(" s"),
                                    );
                                });
                                network_row(ui, "Request timeout", |ui| {
                                    ui.add(
                                        egui::DragValue::new(&mut self.preferences.timeout_seconds)
                                            .range(1..=3600)
                                            .suffix(" s"),
                                    );
                                });
                                ui.checkbox(
                                    &mut self.preferences.same_origin_redirects,
                                    "Follow same-origin redirects (GET/HEAD)",
                                );
                                ui.separator();
                                ui.label(
                                    RichText::new("Viewer & Memory Limits")
                                        .size(11.5)
                                        .color(palette.text_secondary)
                                        .strong(),
                                );
                                ui.add_space(2.0);
                                network_row(ui, "Preview limit", |ui| {
                                    ui.add(
                                        egui::DragValue::new(&mut self.preferences.preview_kib)
                                            .range(64..=1024)
                                            .suffix(" KiB"),
                                    );
                                });
                                network_row(ui, "JSON pretty limit", |ui| {
                                    ui.add(
                                        egui::DragValue::new(&mut self.preferences.pretty_kib)
                                            .range(64..=1024)
                                            .suffix(" KiB"),
                                    );
                                });
                                network_row(ui, "Response memory", |ui| {
                                    ui.add(
                                        egui::DragValue::new(
                                            &mut self.preferences.response_ram_mib,
                                        )
                                        .range(1..=10)
                                        .suffix(" MiB"),
                                    );
                                });
                                network_row(ui, "Download limit", |ui| {
                                    ui.add(
                                        egui::DragValue::new(&mut self.preferences.download_mib)
                                            .range(1..=16_384)
                                            .suffix(" MiB"),
                                    );
                                });
                            },
                        );
                    });
                });
            });
    }
}

fn network_row(ui: &mut egui::Ui, label: &str, control: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
}
