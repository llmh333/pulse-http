use eframe::egui::{self, CornerRadius, Frame, Margin, RichText, Stroke};
use pulse_http::body::Body;
use pulse_http::http::{Auth, Verb};

use super::theme::Palette;
use super::widgets::{self, SegmentOption};
use super::{App, EditorPane, FilePurpose};
use crate::editor;

impl App {
    pub(super) fn show_editor(&mut self, ui: &mut egui::Ui, palette: &Palette) {
        let can_send = self.picker.is_none()
            && self.search.is_none()
            && !self.environment.is_preparing()
            && self.pending.is_none()
            && self.active.as_ref().is_none_or(|run| run.cancel.is_none());
        let mut send = false;
        let mut cancel = false;
        let mut send_download = false;
        let mut upload = None;
        let tab = &mut self.workspace.tabs[self.workspace.current];
        let tab_id = tab.id;
        let can_cancel = self.environment.is_preparing_for(tab_id)
            || self
                .active
                .as_ref()
                .is_some_and(|run| run.tab_id == tab.id && run.cancel.is_some());

        ui.push_id(tab.id, |ui| {
            let url_id = ui.make_persistent_id(("url-input", tab.id));
            let url_focused = ui.ctx().memory(|mem| mem.has_focus(url_id));
            let focus_t = ui.ctx().animate_bool_with_time_and_easing(
                url_id.with("focus"),
                url_focused,
                0.14,
                egui::emath::easing::cubic_out,
            );
            let bar_stroke = palette.border_subtle.lerp_to_gamma(palette.accent, focus_t);

            ui.horizontal(|ui| {
                let button_width = 76.0;
                let bar_width = ui.available_width() - button_width - ui.spacing().item_spacing.x;

                Frame::new()
                    .fill(palette.bg_input)
                    .stroke(Stroke::new(1.0 + focus_t * 0.4, bar_stroke))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.set_width((bar_width - 19.0).max(0.0));
                        ui.allocate_ui_with_layout(
                            egui::vec2(ui.available_width(), 28.0),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let (_, verb_fg) = palette.verb_colors(tab.request.verb);
                                egui::ComboBox::from_id_salt("request-method")
                                    .width(78.0)
                                    .selected_text(
                                        RichText::new(tab.request.verb.label())
                                            .color(verb_fg)
                                            .monospace()
                                            .strong(),
                                    )
                                    .show_ui(ui, |ui| {
                                        for method in Verb::ALL {
                                            let (_, fg) = palette.verb_colors(method);
                                            ui.selectable_value(
                                                &mut tab.request.verb,
                                                method,
                                                RichText::new(method.label())
                                                    .color(fg)
                                                    .monospace()
                                                    .strong(),
                                            );
                                        }
                                    });

                                ui.separator();

                                let url_sensitive =
                                    tab.protection.url || tab.inferred_sensitive_url;
                                let reveal_reserve = if url_sensitive { 62.0 } else { 0.0 };
                                let url = ui.add(
                                    egui::TextEdit::singleline(&mut tab.request.url)
                                        .id(url_id)
                                        .frame(Frame::NONE)
                                        .desired_width(
                                            (ui.available_width() - reveal_reserve).max(24.0),
                                        )
                                        .font(egui::TextStyle::Monospace)
                                        .password(url_sensitive && !tab.reveal_url)
                                        .hint_text("https://api.example.com/v1/resource"),
                                );
                                if url.changed() {
                                    tab.inferred_sensitive_url =
                                        pulse_http::template::sensitive_url(&tab.request.url);
                                    if !tab.inferred_sensitive_url && !tab.protection.url {
                                        tab.reveal_url = false;
                                    }
                                }
                                if std::mem::take(&mut self.focus_url) {
                                    url.request_focus();
                                }

                                if url_sensitive
                                    && ui
                                        .small_button(if tab.reveal_url {
                                            "Hide"
                                        } else {
                                            "Reveal"
                                        })
                                        .on_hover_text("Toggle visibility of the sensitive URL")
                                        .clicked()
                                {
                                    tab.reveal_url = !tab.reveal_url;
                                }
                            },
                        );
                    });

                if can_cancel {
                    cancel = widgets::danger_button_sized(
                        ui,
                        true,
                        "Cancel",
                        egui::vec2(button_width, 36.0),
                        palette,
                    )
                    .on_hover_text("Cancel active request")
                    .clicked();
                } else {
                    send = widgets::accent_button_sized(
                        ui,
                        can_send && !tab.request.url.trim().is_empty(),
                        "Send",
                        egui::vec2(button_width, 36.0),
                        palette,
                    )
                    .on_hover_text("Send request (Ctrl+Enter)")
                    .on_disabled_hover_text(if tab.request.url.trim().is_empty() {
                        "Enter a request URL to send."
                    } else {
                        "Wait for the current operation to finish."
                    })
                    .clicked();
                }
            });

            ui.add_space(8.0);

            let params_count = tab.request.params.iter().filter(|r| r.enabled).count();
            let headers_count = tab.request.headers.iter().filter(|r| r.enabled).count();
            let body_active = !matches!(tab.request.body, Body::None);
            let auth_active = !matches!(tab.request.auth, Auth::None);

            let options = [
                SegmentOption::new(EditorPane::Params, "Params").with_count(params_count),
                SegmentOption::new(EditorPane::Headers, "Headers").with_count(headers_count),
                SegmentOption::new(EditorPane::Body, "Body").with_dot(body_active),
                SegmentOption::new(EditorPane::Auth, "Auth").with_dot(auth_active),
            ];

            ui.horizontal_wrapped(|ui| {
                widgets::segmented_tabs(
                    ui,
                    ui.make_persistent_id(("editor-pane-tabs", tab.id)),
                    &options,
                    &mut tab.pane,
                    palette,
                );
                send_download = ui
                    .add_enabled(
                        can_send && !tab.request.url.trim().is_empty(),
                        egui::Button::new("Send & Download…").frame(false),
                    )
                    .on_hover_text("Stream the response directly to a file")
                    .clicked();
            });

            ui.add_space(6.0);
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_enabled_ui(self.picker.is_none(), |ui| match tab.pane {
                    EditorPane::Params => {
                        editor::rows(ui, &mut tab.request.params, "Add query parameter", palette);
                    }
                    EditorPane::Headers => {
                        editor::rows(ui, &mut tab.request.headers, "Add header", palette);
                    }
                    EditorPane::Body => {
                        if tab.protection.body {
                            ui.checkbox(&mut tab.reveal_body, "Reveal sensitive body for editing");
                            ui.add_space(4.0);
                        }
                        if !tab.protection.body || tab.reveal_body {
                            upload = editor::body(ui, &mut tab.request.body, palette);
                        }
                    }
                    EditorPane::Auth => editor::auth(ui, &mut tab.request.auth, palette),
                });
            });
        });

        if send {
            self.send_current();
        } else if cancel {
            self.cancel_tab(tab_id);
        } else if send_download {
            self.pick_file(ui.ctx(), tab_id, FilePurpose::SendDownload);
        } else if let Some(field) = upload {
            self.pick_file(ui.ctx(), tab_id, FilePurpose::Upload(field));
        }
    }
}
