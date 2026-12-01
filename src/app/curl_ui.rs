use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui::{self, CornerRadius, Frame, Id, Margin, RichText, Stroke, emath::easing};
use pulse_http::curl::{self, Imported};

use super::modals::styled_modal;
use super::theme::Palette;
use super::widgets::{self, BannerKind};
use super::{App, EditorPane};

pub(super) enum Dialog {
    Import {
        input: String,
        pending: Option<Receiver<Result<Imported, curl::Error>>>,
        error: Option<String>,
    },
    Export {
        pending: Option<Receiver<Result<String, curl::Error>>>,
        command: Result<String, String>,
        private: bool,
        confirm: bool,
    },
}

impl App {
    pub(super) fn curl_menu(&mut self, ui: &mut egui::Ui, palette: &Palette) {
        ui.menu_button(
            RichText::new("cURL").size(12.5).color(palette.text_primary),
            |ui| {
                if ui.button("Import cURL…").clicked() {
                    self.curl = Some(Dialog::Import {
                        input: String::new(),
                        pending: None,
                        error: None,
                    });
                    ui.close();
                }
                let tab = &self.workspace.tabs[self.workspace.current];
                if ui
                    .add_enabled(
                        !tab.request.url.trim().is_empty(),
                        egui::Button::new("Export cURL…"),
                    )
                    .clicked()
                {
                    self.prepare_curl_export(ui.ctx(), false);
                    ui.close();
                }
            },
        );
    }

    fn prepare_curl_export(&mut self, ctx: &egui::Context, private: bool) {
        let tab = &self.workspace.tabs[self.workspace.current];
        let request = tab.request.clone();
        let protection = tab.protection;
        let pending = compute(ctx, move || curl::export(&request, protection, private));
        let command = match &pending {
            Ok(_) => Ok(String::new()),
            Err(error) => Err((*error).into()),
        };
        self.curl = Some(Dialog::Export {
            pending: pending.ok(),
            command,
            private,
            confirm: false,
        });
    }

    pub(super) fn show_curl_dialog(&mut self, ctx: &egui::Context, palette: &Palette) {
        let fade = ctx.animate_bool_with_time_and_easing(
            Id::unique("curl-dialog-fade"),
            self.curl.is_some(),
            0.16,
            easing::cubic_out,
        );
        let Some(dialog) = self.curl.as_mut() else {
            return;
        };
        let mut close = false;
        let mut reveal = false;
        let mut imported = None;
        let modal = styled_modal(
            ctx,
            Id::unique("curl-dialog"),
            palette,
            fade,
            |ui| match dialog {
                Dialog::Import {
                    input,
                    pending,
                    error,
                } => {
                    ui.label(
                        RichText::new("Import cURL")
                            .size(16.0)
                            .color(palette.text_primary)
                            .strong(),
                    );
                    ui.add_space(2.0);
                    ui.label(
                        RichText::new("Paste a single cURL command to open it as a new draft.")
                            .color(palette.text_secondary),
                    );
                    ui.add_space(8.0);
                    if let Some(received) = poll(pending) {
                        match received {
                            Ok(draft) => imported = Some(draft),
                            Err(message) => *error = Some(message),
                        }
                    }
                    Frame::new()
                        .fill(palette.bg_input)
                        .stroke(Stroke::new(1.0, palette.border_subtle))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::same(6))
                        .show(ui, |ui| {
                            ui.add_enabled(
                                pending.is_none(),
                                egui::TextEdit::multiline(input)
                                    .frame(Frame::NONE)
                                    .code_editor()
                                    .desired_width(430.0)
                                    .desired_rows(6)
                                    .char_limit(curl::MAX_COMMAND_BYTES),
                            );
                        });
                    if pending.is_some() {
                        ui.add_space(6.0);
                        widgets::pulse_loader(
                            ui,
                            Id::unique("curl-import-loader"),
                            "Parsing cURL command…",
                            palette,
                        );
                    }
                    if let Some(error) = error {
                        ui.add_space(6.0);
                        widgets::banner(
                            ui,
                            Id::unique(("curl-import-err", error.as_str())),
                            BannerKind::Danger,
                            error,
                            palette,
                        );
                    }
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        if widgets::accent_button(
                            ui,
                            pending.is_none() && !input.trim().is_empty(),
                            "Import",
                            palette,
                        )
                        .clicked()
                        {
                            *error = None;
                            let input = input.clone();
                            match compute(ctx, move || curl::import(&input)) {
                                Ok(task) => *pending = Some(task),
                                Err(message) => *error = Some(message.into()),
                            }
                        }
                        close = ui.button("Close").clicked();
                    });
                }
                Dialog::Export {
                    pending,
                    command,
                    private,
                    confirm,
                } => {
                    ui.label(
                        RichText::new("Export cURL")
                            .size(16.0)
                            .color(palette.text_primary)
                            .strong(),
                    );
                    ui.add_space(2.0);
                    ui.label(
                    RichText::new(
                        "Uses the current draft. Resolve any environment placeholders before running.",
                    )
                    .color(palette.text_secondary),
                );
                    ui.add_space(8.0);
                    if let Some(received) = poll(pending) {
                        *command = received;
                    }
                    if pending.is_some() {
                        widgets::pulse_loader(
                            ui,
                            Id::unique("curl-export-loader"),
                            "Preparing command…",
                            palette,
                        );
                    } else {
                        match command {
                            Ok(command) => {
                                if *private {
                                    widgets::banner(
                                        ui,
                                        Id::unique("curl-exp-priv"),
                                        BannerKind::Warning,
                                        "This command can contain credentials and local file paths.",
                                        palette,
                                    );
                                } else {
                                    widgets::banner(
                                        ui,
                                        Id::unique("curl-exp-masked"),
                                        BannerKind::Info,
                                        "Recognized private values and local file paths are masked.",
                                        palette,
                                    );
                                }
                                ui.add_space(6.0);
                                Frame::new()
                                    .fill(palette.bg_input)
                                    .stroke(Stroke::new(1.0, palette.border_subtle))
                                    .corner_radius(CornerRadius::same(7))
                                    .inner_margin(Margin::same(6))
                                    .show(ui, |ui| {
                                        egui::ScrollArea::vertical().max_height(180.0).show(
                                            ui,
                                            |ui| {
                                                ui.add(
                                                    egui::TextEdit::multiline(
                                                        &mut command.as_str(),
                                                    )
                                                    .frame(Frame::NONE)
                                                    .code_editor()
                                                    .desired_width(430.0)
                                                    .desired_rows(4),
                                                );
                                            },
                                        );
                                    });
                            }
                            Err(message) => {
                                widgets::banner(
                                    ui,
                                    Id::unique(("curl-exp-err", message.as_str())),
                                    BannerKind::Danger,
                                    message,
                                    palette,
                                );
                            }
                        }
                    }
                    ui.add_space(10.0);
                    if *confirm {
                        ui.label(
                        RichText::new(
                            "Show credentials, protected values, and file paths in the command?",
                        )
                        .color(palette.warning),
                    );
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            reveal =
                                widgets::danger_button(ui, true, "Show private values", palette)
                                    .clicked();
                            if ui.button("Keep masked").clicked() {
                                *confirm = false;
                            }
                        });
                    } else {
                        ui.horizontal(|ui| {
                            if let (None, Ok(command)) = (pending, &*command) {
                                if widgets::accent_button(ui, true, "Copy command", palette)
                                    .clicked()
                                {
                                    ctx.copy_text(command.clone());
                                    close = true;
                                }
                                if !*private && ui.button("Include private values…").clicked() {
                                    *confirm = true;
                                }
                            }
                            close |= ui.button("Close").clicked();
                        });
                    }
                }
            },
        );
        if close || modal.should_close() {
            self.curl = None;
        } else if reveal {
            self.prepare_curl_export(ctx, true);
        } else if let Some(imported) = imported {
            self.curl = None;
            self.workspace.new_tab();
            let tab = &mut self.workspace.tabs[self.workspace.current];
            tab.request = imported.request;
            tab.protection = imported.protection;
            self.focus_url = true;
            if imported.select_files {
                tab.pane = EditorPane::Body;
                tab.reveal_body = tab.protection.body;
                tab.notice = Some("Select the upload files again before sending.".into());
            }
        }
    }
}

fn compute<T: Send + 'static>(
    ctx: &egui::Context,
    task: impl FnOnce() -> Result<T, curl::Error> + Send + 'static,
) -> Result<Receiver<Result<T, curl::Error>>, &'static str> {
    let (send, receive) = channel();
    let ctx = ctx.clone();
    std::thread::Builder::new()
        .name("pulse-http-curl".into())
        .spawn(move || {
            let _ = send.send(task());
            ctx.request_repaint();
        })
        .map_err(|_| "Could not start cURL conversion.")?;
    Ok(receive)
}

fn poll<T>(pending: &mut Option<Receiver<Result<T, curl::Error>>>) -> Option<Result<T, String>> {
    let result = match pending.as_ref()?.try_recv() {
        Ok(result) => result.map_err(|error| error.to_string()),
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err("cURL conversion stopped.".into()),
    };
    *pending = None;
    Some(result)
}
