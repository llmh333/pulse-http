use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, CornerRadius, Frame, Margin, RichText, Stroke};

use super::theme::Palette;
use super::widgets::{self, BannerKind, SegmentOption};
use super::{App, FilePurpose};

impl App {
    pub(super) fn show_response(&mut self, ui: &mut egui::Ui, palette: &Palette) {
        let tab = &mut self.workspace.tabs[self.workspace.current];
        let mut save_response = None;
        let mut search_request = None;
        let active = self.active.as_ref().filter(|run| run.tab_id == tab.id);

        ui.push_id(("response-pane", tab.id), |ui| {
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("Response")
                        .size(14.0)
                        .color(palette.text_primary)
                        .strong(),
                );
                if active.is_none()
                    && !self.environment.is_preparing_for(tab.id)
                    && self.pending.as_ref().is_none_or(|job| job.tab_id != tab.id)
                    && let Some(Ok(completed)) = &tab.response
                {
                    let response = &completed.response;
                    widgets::status_badge(ui, response.status, palette);
                    widgets::metric_chip(
                        ui,
                        &format!("{} ms", response.elapsed.as_millis()),
                        palette,
                    );
                    widgets::metric_chip(
                        ui,
                        &widgets::format_bytes(response.received_bytes),
                        palette,
                    )
                    .on_hover_text(format!("{} bytes", response.received_bytes));

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                self.picker.is_none()
                                    && response.interruption.is_none()
                                    && !response.truncated(),
                                egui::Button::new(
                                    RichText::new("Save response…")
                                        .size(12.0)
                                        .color(palette.text_primary),
                                )
                                .fill(palette.bg_surface)
                                .corner_radius(CornerRadius::same(6)),
                            )
                            .clicked()
                        {
                            save_response = Some((tab.id, Arc::clone(response)));
                        }
                    });
                }
            });

            if let Some(notice) = &tab.notice {
                ui.add_space(4.0);
                widgets::banner(
                    ui,
                    ui.make_persistent_id(("tab-notice", tab.id, notice.as_str())),
                    BannerKind::Info,
                    notice,
                    palette,
                );
            }

            if self.environment.is_preparing_for(tab.id) {
                ui.add_space(6.0);
                widgets::pulse_loader(
                    ui,
                    ui.make_persistent_id(("pulse-loader", tab.id)),
                    "Preparing request…",
                    palette,
                );
            } else if self
                .pending
                .as_ref()
                .is_some_and(|job| job.tab_id == tab.id)
            {
                ui.add_space(6.0);
                widgets::pulse_loader(
                    ui,
                    ui.make_persistent_id(("pulse-loader", tab.id)),
                    "Waiting for the previous request to stop…",
                    palette,
                );
            } else if let Some(run) = active {
                ui.add_space(6.0);
                widgets::pulse_loader(
                    ui,
                    ui.make_persistent_id(("pulse-loader", tab.id)),
                    if run.cancel.is_some() {
                        "Sending request…"
                    } else {
                        "Cancelling request…"
                    },
                    palette,
                );
            } else {
                match &tab.response {
                    None => {
                        widgets::empty_state(
                            ui,
                            "No response yet",
                            "Send a request with Ctrl+Enter to inspect status, headers, and body.",
                            palette,
                        );
                    }
                    Some(Err(error)) => {
                        ui.add_space(6.0);
                        widgets::banner(
                            ui,
                            ui.make_persistent_id(("resp-err", tab.id, tab.response_seq)),
                            BannerKind::Danger,
                            &error.to_string(),
                            palette,
                        );
                    }
                    Some(Ok(completed)) => {
                        let response = &completed.response;
                        let viewer = &completed.viewer;
                        let reveal_id =
                            ui.make_persistent_id(("resp-reveal", tab.id, tab.response_seq));
                        let reveal_alpha = widgets::animate_appear(ui.ctx(), reveal_id, 0.18);

                        ui.scope(|ui| {
                            if reveal_alpha < 1.0 {
                                ui.multiply_opacity(reveal_alpha);
                            }
                            if let Some(error) = response.interruption {
                                ui.add_space(4.0);
                                widgets::banner(
                                    ui,
                                    ui.make_persistent_id(("resp-int", tab.id, tab.response_seq)),
                                    BannerKind::Warning,
                                    &error.to_string(),
                                    palette,
                                );
                            }
                            if let Some(reason) = response.redirect_stopped {
                                ui.add_space(4.0);
                                widgets::banner(
                                    ui,
                                    ui.make_persistent_id(("resp-redir", tab.id, tab.response_seq)),
                                    BannerKind::Warning,
                                    reason,
                                    palette,
                                );
                            }
                            if let Some(path) = &response.downloaded {
                                ui.add_space(4.0);
                                widgets::banner(
                                    ui,
                                    ui.make_persistent_id(("resp-dl", tab.id, tab.response_seq)),
                                    BannerKind::Success,
                                    &format!("Saved to {}", path.display()),
                                    palette,
                                );
                            }

                            ui.add_space(6.0);
                            let mut pretty = tab.pretty.unwrap_or(viewer.pretty.is_some());
                            let mut view_idx = usize::from(tab.response_headers);
                            let view_options = [
                                SegmentOption::new(0usize, "Body"),
                                SegmentOption::new(1usize, "Headers")
                                    .with_count(response.headers.len()),
                            ];

                            ui.horizontal_wrapped(|ui| {
                                widgets::segmented_tabs(
                                    ui,
                                    ui.make_persistent_id(("resp-view-tabs", tab.id)),
                                    &view_options,
                                    &mut view_idx,
                                    palette,
                                );
                                tab.response_headers = view_idx == 1;

                                if !tab.response_headers {
                                    if viewer.pretty.is_some() {
                                        let before = pretty;
                                        let mut fmt_idx = usize::from(!pretty);
                                        let fmt_options = [
                                            SegmentOption::new(0usize, "Pretty"),
                                            SegmentOption::new(1usize, "Raw"),
                                        ];
                                        widgets::segmented_tabs(
                                            ui,
                                            ui.make_persistent_id(("resp-fmt-tabs", tab.id)),
                                            &fmt_options,
                                            &mut fmt_idx,
                                            palette,
                                        );
                                        pretty = fmt_idx == 0;
                                        if before != pretty {
                                            tab.search_summary = None;
                                            tab.search_jump = None;
                                        }
                                    }
                                    tab.pretty = Some(pretty);
                                    let text = if pretty {
                                        viewer.pretty.as_ref().unwrap_or(&viewer.raw)
                                    } else {
                                        &viewer.raw
                                    };

                                    let just_copied = tab.copied_until.is_some_and(|until| {
                                        let now = Instant::now();
                                        if now < until {
                                            ui.ctx().request_repaint_after(
                                                until.saturating_duration_since(now),
                                            );
                                            true
                                        } else {
                                            false
                                        }
                                    });
                                    if !just_copied {
                                        tab.copied_until = None;
                                    }
                                    let copy_label = if just_copied { "Copied" } else { "Copy" };
                                    if ui
                                        .add_enabled(
                                            !text.content.is_empty(),
                                            egui::Button::new(
                                                RichText::new(copy_label).size(12.0).color(
                                                    if just_copied {
                                                        palette.success
                                                    } else {
                                                        palette.text_primary
                                                    },
                                                ),
                                            )
                                            .fill(if just_copied {
                                                palette.success_soft
                                            } else {
                                                palette.bg_surface
                                            })
                                            .corner_radius(CornerRadius::same(6)),
                                        )
                                        .clicked()
                                    {
                                        ui.ctx().copy_text(text.content.clone());
                                        tab.copied_until =
                                            Some(Instant::now() + Duration::from_millis(1400));
                                    }

                                    let find_open = tab.find.is_some();
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                RichText::new("Find").size(12.0).color(
                                                    if find_open {
                                                        palette.accent
                                                    } else {
                                                        palette.text_primary
                                                    },
                                                ),
                                            )
                                            .fill(if find_open {
                                                palette.accent_soft
                                            } else {
                                                palette.bg_surface
                                            })
                                            .corner_radius(CornerRadius::same(6)),
                                        )
                                        .on_hover_text("Find in response (Ctrl+F)")
                                        .clicked()
                                    {
                                        if find_open {
                                            tab.find = None;
                                            tab.search_summary = None;
                                            tab.search_jump = None;
                                        } else {
                                            tab.find = Some(String::new());
                                            self.focus_find = true;
                                        }
                                    }
                                }
                            });

                            ui.add_space(6.0);

                            if tab.response_headers {
                                Frame::new()
                                    .fill(palette.bg_input)
                                    .stroke(Stroke::new(1.0, palette.border_subtle))
                                    .corner_radius(CornerRadius::same(7))
                                    .inner_margin(Margin::same(6))
                                    .show(ui, |ui| {
                                        if response.headers.is_empty() {
                                            widgets::empty_state(
                                                ui,
                                                "No response headers",
                                                "",
                                                palette,
                                            );
                                        } else {
                                            egui::ScrollArea::vertical().show(ui, |ui| {
                                                ui.spacing_mut().item_spacing.y = 2.0;
                                                for (idx, (key, value)) in
                                                    response.headers.iter().enumerate()
                                                {
                                                    let row_bg = if idx % 2 == 0 {
                                                        palette.bg_surface.gamma_multiply(0.5)
                                                    } else {
                                                        egui::Color32::TRANSPARENT
                                                    };
                                                    Frame::new()
                                                        .fill(row_bg)
                                                        .corner_radius(CornerRadius::same(4))
                                                        .inner_margin(Margin::symmetric(8, 4))
                                                        .show(ui, |ui| {
                                                            ui.horizontal_wrapped(|ui| {
                                                                ui.label(
                                                                    RichText::new(format!(
                                                                        "{key}:"
                                                                    ))
                                                                    .monospace()
                                                                    .size(12.0)
                                                                    .color(palette.accent)
                                                                    .strong(),
                                                                );
                                                                ui.label(
                                                                    RichText::new(value)
                                                                        .monospace()
                                                                        .size(12.0)
                                                                        .color(
                                                                            palette.text_primary,
                                                                        ),
                                                                );
                                                            });
                                                        });
                                                }
                                            });
                                        }
                                    });
                            } else {
                                let text = if pretty {
                                    viewer.pretty.as_ref().unwrap_or(&viewer.raw)
                                } else {
                                    &viewer.raw
                                };
                                if viewer.is_encoded {
                                    widgets::banner(
                                        ui,
                                        ui.make_persistent_id(("enc-warn", tab.id)),
                                        BannerKind::Info,
                                        "Body is still compressed · hex preview",
                                        palette,
                                    );
                                    ui.add_space(4.0);
                                } else if viewer.is_binary {
                                    widgets::banner(
                                        ui,
                                        ui.make_persistent_id(("bin-warn", tab.id)),
                                        BannerKind::Info,
                                        "Binary response · hex preview",
                                        palette,
                                    );
                                    ui.add_space(4.0);
                                }
                                if viewer.clipped || text.has_hidden_rows() {
                                    widgets::banner(
                                        ui,
                                        ui.make_persistent_id(("clip-warn", tab.id)),
                                        BannerKind::Warning,
                                        "The displayed body is truncated.",
                                        palette,
                                    );
                                    ui.add_space(4.0);
                                }

                                let find_visible = tab.find.is_some();
                                let find_anim_id = ui.make_persistent_id(("find-bar-anim", tab.id));
                                widgets::fade_reveal(ui, find_anim_id, find_visible, |ui| {
                                    let mut close = false;
                                    Frame::new()
                                        .fill(palette.bg_surface)
                                        .stroke(Stroke::new(1.0, palette.border_subtle))
                                        .corner_radius(CornerRadius::same(6))
                                        .inner_margin(Margin::symmetric(8, 5))
                                        .show(ui, |ui| {
                                            ui.horizontal_wrapped(|ui| {
                                                if let Some(needle) = &mut tab.find {
                                                    let field = ui.add(
                                                        egui::TextEdit::singleline(needle)
                                                            .desired_width(200.0)
                                                            .hint_text("Find in response"),
                                                    );
                                                    if std::mem::take(&mut self.focus_find) {
                                                        field.request_focus();
                                                    }
                                                    if field.changed() {
                                                        tab.search_summary = None;
                                                    }
                                                    let button = ui.add_enabled(
                                                        self.search.is_none() && !needle.is_empty(),
                                                        egui::Button::new("Search")
                                                            .corner_radius(CornerRadius::same(5)),
                                                    );
                                                    if button.clicked()
                                                        || (field.lost_focus()
                                                            && ui.input(|input| {
                                                                input.key_pressed(egui::Key::Enter)
                                                            }))
                                                    {
                                                        search_request = Some((
                                                            tab.id,
                                                            Arc::clone(response),
                                                            Arc::clone(viewer),
                                                            pretty,
                                                            needle.clone(),
                                                        ));
                                                    }
                                                    if let Some(summary) = &tab.search_summary {
                                                        widgets::metric_chip(ui, summary, palette);
                                                    }
                                                    close = ui
                                                        .small_button("×")
                                                        .on_hover_text("Close search")
                                                        .clicked();
                                                }
                                            });
                                        });
                                    ui.add_space(4.0);
                                    if close {
                                        tab.find = None;
                                        tab.search_summary = None;
                                        tab.search_jump = None;
                                    }
                                });

                                if text.content.is_empty() {
                                    widgets::empty_state(
                                        ui,
                                        "Empty response body",
                                        "The server returned 0 bytes for this body.",
                                        palette,
                                    );
                                } else {
                                    Frame::new()
                                        .fill(palette.bg_input)
                                        .stroke(Stroke::new(1.0, palette.border_subtle))
                                        .corner_radius(CornerRadius::same(7))
                                        .inner_margin(Margin::same(8))
                                        .show(ui, |ui| {
                                            text.show(
                                                ui,
                                                self.preferences.dark,
                                                tab.search_jump.take(),
                                            );
                                        });
                                }
                            }
                        });
                    }
                }
            }
        });

        if let Some((tab_id, response)) = save_response {
            self.pick_file(ui.ctx(), tab_id, FilePurpose::SaveResponse(response));
        }
        if let Some((tab_id, response, viewer, pretty, needle)) = search_request {
            self.start_search(ui.ctx(), tab_id, response, viewer, pretty, needle);
        }
    }
}
