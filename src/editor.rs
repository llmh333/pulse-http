use std::path::PathBuf;

use eframe::egui::{self, CornerRadius, Frame, Margin, RichText, Stroke, TextEdit, TextStyle, Ui};
use pulse_http::body::{Body, MultipartField, PartValue};
use pulse_http::http::{Auth, Row};
use pulse_http::template::sensitive_name;

use crate::app::theme::Palette;

#[derive(Clone, Copy)]
pub enum UploadField {
    Binary,
    Multipart(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BodyMode {
    None,
    Json,
    Text,
    Form,
    Multipart,
    Binary,
}

impl BodyMode {
    const ALL: [Self; 6] = [
        Self::None,
        Self::Json,
        Self::Text,
        Self::Form,
        Self::Multipart,
        Self::Binary,
    ];

    fn of(body: &Body) -> Self {
        match body {
            Body::None => Self::None,
            Body::Json(_) => Self::Json,
            Body::Text(_) => Self::Text,
            Body::Form(_) => Self::Form,
            Body::Multipart(_) => Self::Multipart,
            Body::Binary(_) => Self::Binary,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Json => "JSON",
            Self::Text => "Raw text",
            Self::Form => "URL encoded",
            Self::Multipart => "Multipart",
            Self::Binary => "Binary file",
        }
    }

    fn change(self, old: &mut Body) {
        let previous_text = match std::mem::take(old) {
            Body::Json(text) | Body::Text(text) => text,
            _ => String::new(),
        };
        *old = match self {
            Self::None => Body::None,
            Self::Json => Body::Json(previous_text),
            Self::Text => Body::Text(previous_text),
            Self::Form => Body::Form(Vec::new()),
            Self::Multipart => Body::Multipart(Vec::new()),
            Self::Binary => Body::Binary(PathBuf::new()),
        };
    }
}

fn mode_pill(ui: &mut Ui, label: &str, selected: bool, palette: &Palette) -> bool {
    let btn = egui::Button::new(
        RichText::new(label)
            .size(12.0)
            .color(if selected {
                palette.accent
            } else {
                palette.text_secondary
            })
            .strong(),
    )
    .fill(if selected {
        palette.accent_soft
    } else {
        palette.bg_surface
    })
    .stroke(Stroke::new(
        1.0,
        if selected {
            palette.accent.gamma_multiply(0.5)
        } else {
            palette.border_subtle
        },
    ))
    .corner_radius(CornerRadius::same(6));
    ui.add(btn).clicked()
}

fn add_item_button(ui: &mut Ui, label: &str, palette: &Palette) -> bool {
    ui.add(
        egui::Button::new(
            RichText::new(format!("+ {label}"))
                .size(12.0)
                .color(palette.accent),
        )
        .fill(palette.accent_soft.gamma_multiply(0.65))
        .stroke(Stroke::new(1.0, palette.accent.gamma_multiply(0.35)))
        .corner_radius(CornerRadius::same(6)),
    )
    .clicked()
}

pub fn rows(ui: &mut Ui, rows: &mut Vec<Row>, add: &str, palette: &Palette) {
    let mut remove = None;
    if !rows.is_empty() {
        ui.spacing_mut().item_spacing.y = 5.0;
        for (index, row) in rows.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                let card_bg = if row.enabled {
                    palette.bg_panel
                } else {
                    palette.bg_base
                };
                Frame::new()
                    .fill(card_bg)
                    .stroke(Stroke::new(1.0, palette.border_subtle))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(&mut row.enabled, "")
                                .on_hover_text("Include this row");
                            let width = ((ui.available_width() - 88.0) * 0.5).max(52.0);
                            ui.add(
                                TextEdit::singleline(&mut row.name)
                                    .font(TextStyle::Monospace)
                                    .hint_text("Name")
                                    .desired_width(width),
                            );
                            let recognized = sensitive_name(&row.name);
                            let sensitive = recognized || row.sensitive;
                            ui.add(
                                TextEdit::singleline(&mut row.value)
                                    .font(TextStyle::Monospace)
                                    .hint_text("Value")
                                    .password(sensitive)
                                    .desired_width(width),
                            );
                            let sens_btn = egui::Button::new(
                                RichText::new("S")
                                    .size(11.5)
                                    .color(if sensitive {
                                        palette.warning
                                    } else {
                                        palette.text_muted
                                    })
                                    .strong(),
                            )
                            .fill(if sensitive {
                                palette.warning_soft
                            } else {
                                palette.bg_surface
                            })
                            .stroke(Stroke::new(
                                1.0,
                                if sensitive {
                                    palette.warning.gamma_multiply(0.45)
                                } else {
                                    palette.border_subtle
                                },
                            ))
                            .corner_radius(CornerRadius::same(5));
                            if ui
                                .add_enabled(!recognized, sens_btn)
                                .on_hover_text("Mark this value as sensitive")
                                .clicked()
                            {
                                row.sensitive = !row.sensitive;
                            }
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("×").size(13.0).color(palette.text_secondary),
                                    )
                                    .frame(false),
                                )
                                .on_hover_text("Remove row")
                                .clicked()
                            {
                                remove = Some(index);
                            }
                        });
                    });
            });
        }
        ui.add_space(4.0);
    }
    if let Some(index) = remove {
        rows.remove(index);
    }
    if add_item_button(ui, add, palette) {
        rows.push(Row {
            enabled: true,
            ..Row::default()
        });
    }
}

pub fn body(ui: &mut Ui, body: &mut Body, palette: &Palette) -> Option<UploadField> {
    let current = BodyMode::of(body);
    let mut mode = current;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        for choice in BodyMode::ALL {
            if mode_pill(ui, choice.label(), mode == choice, palette) {
                mode = choice;
            }
        }
    });
    if mode != current {
        mode.change(body);
    }
    ui.add_space(6.0);

    let mut pick = None;
    match body {
        Body::None => {
            ui.label(
                RichText::new("This request does not have a body.")
                    .size(12.5)
                    .color(palette.text_muted),
            );
        }
        Body::Json(text) | Body::Text(text) => {
            Frame::new()
                .fill(palette.bg_input)
                .stroke(Stroke::new(1.0, palette.border_subtle))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::same(6))
                .show(ui, |ui| {
                    ui.add(
                        TextEdit::multiline(text)
                            .frame(Frame::NONE)
                            .font(TextStyle::Monospace)
                            .desired_width(f32::INFINITY)
                            .desired_rows(6)
                            .hint_text(if matches!(mode, BodyMode::Json) {
                                "{\n  \"key\": \"value\"\n}"
                            } else {
                                "Enter raw text body…"
                            }),
                    );
                });
        }
        Body::Form(fields) => rows(ui, fields, "Add form field", palette),
        Body::Binary(path) => {
            if upload_file(ui, path, palette) {
                pick = Some(UploadField::Binary);
            }
        }
        Body::Multipart(fields) => {
            let mut remove = None;
            ui.spacing_mut().item_spacing.y = 6.0;
            for (index, field) in fields.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    Frame::new()
                        .fill(palette.bg_panel)
                        .stroke(Stroke::new(1.0, palette.border_subtle))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::symmetric(8, 6))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut field.enabled, "")
                                    .on_hover_text("Include this part");
                                ui.add(
                                    TextEdit::singleline(&mut field.name)
                                        .font(TextStyle::Monospace)
                                        .hint_text("Part name")
                                        .desired_width(120.0),
                                );
                                let mut file = matches!(field.value, PartValue::File(_));
                                if ui.checkbox(&mut file, "File").changed() {
                                    field.value = if file {
                                        PartValue::File(PathBuf::new())
                                    } else {
                                        PartValue::Text(String::new())
                                    };
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("×")
                                                        .size(13.0)
                                                        .color(palette.text_secondary),
                                                )
                                                .frame(false),
                                            )
                                            .on_hover_text("Remove part")
                                            .clicked()
                                        {
                                            remove = Some(index);
                                        }
                                    },
                                );
                            });
                            ui.add_space(4.0);
                            match &mut field.value {
                                PartValue::Text(text) => {
                                    ui.add(
                                        TextEdit::singleline(text)
                                            .font(TextStyle::Monospace)
                                            .hint_text("Part value")
                                            .desired_width(f32::INFINITY),
                                    );
                                }
                                PartValue::File(path) => {
                                    if upload_file(ui, path, palette) {
                                        pick = Some(UploadField::Multipart(index));
                                    }
                                }
                            }
                        });
                });
            }
            if let Some(index) = remove {
                fields.remove(index);
            }
            if add_item_button(ui, "Add multipart field", palette) {
                fields.push(MultipartField {
                    enabled: true,
                    name: String::new(),
                    value: PartValue::Text(String::new()),
                });
            }
        }
    }
    pick
}

fn upload_file(ui: &mut Ui, path: &std::path::Path, palette: &Palette) -> bool {
    Frame::new()
        .fill(palette.bg_panel)
        .stroke(Stroke::new(1.0, palette.border_subtle))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let selected = ui.button("Choose file…").clicked();
                let name = path
                    .file_name()
                    .map_or_else(|| "No file selected".into(), |name| name.to_string_lossy());
                ui.label(RichText::new(name).monospace().size(12.0).color(
                    if path.as_os_str().is_empty() {
                        palette.text_muted
                    } else {
                        palette.text_primary
                    },
                ));
                selected
            })
            .inner
        })
        .inner
}

pub fn auth(ui: &mut Ui, auth: &mut Auth, palette: &Palette) {
    let current = match auth {
        Auth::None => 0,
        Auth::Bearer(_) => 1,
        Auth::Basic { .. } => 2,
        Auth::ApiHeader { .. } => 3,
        Auth::ApiQuery { .. } => 4,
    };
    let labels = [
        "None",
        "Bearer token",
        "Basic auth",
        "API key in header",
        "API key in query",
    ];
    let mut choice = current;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        for (index, label) in labels.into_iter().enumerate() {
            if mode_pill(ui, label, choice == index, palette) {
                choice = index;
            }
        }
    });
    if choice != current {
        *auth = match choice {
            1 => Auth::Bearer(String::new()),
            2 => Auth::Basic {
                username: String::new(),
                password: String::new(),
            },
            3 => Auth::ApiHeader {
                name: String::new(),
                value: String::new(),
            },
            4 => Auth::ApiQuery {
                name: String::new(),
                value: String::new(),
            },
            _ => Auth::None,
        };
    }
    ui.add_space(6.0);

    match auth {
        Auth::None => {
            ui.label(
                RichText::new("No authentication header or query parameter will be added.")
                    .size(12.5)
                    .color(palette.text_muted),
            );
        }
        _ => {
            Frame::new()
                .fill(palette.bg_panel)
                .stroke(Stroke::new(1.0, palette.border_subtle))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::same(10))
                .show(ui, |ui| match auth {
                    Auth::None => {}
                    Auth::Bearer(token) => auth_field(ui, "Token", token, true, palette),
                    Auth::Basic { username, password } => {
                        auth_field(ui, "Username", username, true, palette);
                        ui.add_space(4.0);
                        auth_field(ui, "Password", password, true, palette);
                    }
                    Auth::ApiHeader { name, value } | Auth::ApiQuery { name, value } => {
                        auth_field(ui, "Name", name, false, palette);
                        ui.add_space(4.0);
                        auth_field(ui, "Value", value, true, palette);
                    }
                });
        }
    }
}

fn auth_field(ui: &mut Ui, label: &str, value: &mut String, sensitive: bool, palette: &Palette) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            egui::vec2(76.0, 22.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(
                    RichText::new(label)
                        .size(12.5)
                        .color(palette.text_secondary),
                );
            },
        );
        ui.add(
            TextEdit::singleline(value)
                .font(TextStyle::Monospace)
                .password(sensitive)
                .hint_text(label)
                .desired_width(f32::INFINITY),
        );
    });
}
