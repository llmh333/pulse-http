use std::path::PathBuf;

use eframe::egui::{self, TextEdit, TextStyle, Ui};
use pulse_http::body::{Body, MultipartField, PartValue};
use pulse_http::http::{Auth, Row};
use pulse_http::template::sensitive_name;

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

pub fn rows(ui: &mut Ui, rows: &mut Vec<Row>, add: &str) {
    let mut remove = None;
    for (index, row) in rows.iter_mut().enumerate() {
        ui.push_id(index, |ui| {
            ui.horizontal(|ui| {
                ui.checkbox(&mut row.enabled, "")
                    .on_hover_text("Include this row");
                let width = ((ui.available_width() - 76.0) * 0.5).max(52.0);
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
                if ui
                    .add_enabled(!recognized, egui::Button::selectable(sensitive, "S"))
                    .on_hover_text("Mark this value as sensitive")
                    .clicked()
                {
                    row.sensitive = !row.sensitive;
                }
                if ui.small_button("×").on_hover_text("Remove row").clicked() {
                    remove = Some(index);
                }
            });
        });
    }
    if let Some(index) = remove {
        rows.remove(index);
    }
    if ui.button(add).clicked() {
        rows.push(Row {
            enabled: true,
            ..Row::default()
        });
    }
}

pub fn body(ui: &mut Ui, body: &mut Body) -> Option<UploadField> {
    let current = BodyMode::of(body);
    let mut mode = current;
    egui::ComboBox::from_id_salt("body-mode")
        .selected_text(mode.label())
        .show_ui(ui, |ui| {
            for choice in [
                BodyMode::None,
                BodyMode::Json,
                BodyMode::Text,
                BodyMode::Form,
                BodyMode::Multipart,
                BodyMode::Binary,
            ] {
                ui.selectable_value(&mut mode, choice, choice.label());
            }
        });
    if mode != current {
        mode.change(body);
    }
    let mut pick = None;
    match body {
        Body::None => {}
        Body::Json(text) | Body::Text(text) => {
            ui.add(
                TextEdit::multiline(text)
                    .font(TextStyle::Monospace)
                    .desired_width(f32::INFINITY)
                    .desired_rows(5),
            );
        }
        Body::Form(fields) => rows(ui, fields, "Add form field"),
        Body::Binary(path) => {
            if upload_file(ui, path) {
                pick = Some(UploadField::Binary);
            }
        }
        Body::Multipart(fields) => {
            let mut remove = None;
            for (index, field) in fields.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut field.enabled, "")
                            .on_hover_text("Include this part");
                        ui.add(
                            TextEdit::singleline(&mut field.name)
                                .font(TextStyle::Monospace)
                                .hint_text("Part name")
                                .desired_width(88.0),
                        );
                        let mut file = matches!(field.value, PartValue::File(_));
                        if ui.checkbox(&mut file, "File").changed() {
                            field.value = if file {
                                PartValue::File(PathBuf::new())
                            } else {
                                PartValue::Text(String::new())
                            };
                        }
                        if ui.small_button("×").on_hover_text("Remove part").clicked() {
                            remove = Some(index);
                        }
                    });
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
                            if upload_file(ui, path) {
                                pick = Some(UploadField::Multipart(index));
                            }
                        }
                    }
                });
            }
            if let Some(index) = remove {
                fields.remove(index);
            }
            if ui.button("Add multipart field").clicked() {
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

fn upload_file(ui: &mut Ui, path: &std::path::Path) -> bool {
    ui.horizontal_wrapped(|ui| {
        let selected = ui.button("Choose file…").clicked();
        ui.weak(
            path.file_name()
                .map_or_else(|| "No file selected".into(), |name| name.to_string_lossy()),
        );
        selected
    })
    .inner
}

pub fn auth(ui: &mut Ui, auth: &mut Auth) {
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
    egui::ComboBox::from_id_salt("auth-mode")
        .selected_text(labels[current])
        .show_ui(ui, |ui| {
            for (index, label) in labels.into_iter().enumerate() {
                ui.selectable_value(&mut choice, index, label);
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
    match auth {
        Auth::None => {}
        Auth::Bearer(token) => auth_field(ui, "Token", token, true),
        Auth::Basic { username, password } => {
            auth_field(ui, "Username", username, true);
            auth_field(ui, "Password", password, true);
        }
        Auth::ApiHeader { name, value } | Auth::ApiQuery { name, value } => {
            auth_field(ui, "Name", name, false);
            auth_field(ui, "Value", value, true);
        }
    }
}

fn auth_field(ui: &mut Ui, label: &str, value: &mut String, sensitive: bool) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(
            TextEdit::singleline(value)
                .font(TextStyle::Monospace)
                .password(sensitive)
                .hint_text(label)
                .desired_width(f32::INFINITY),
        );
    });
}
