use std::sync::mpsc::{Receiver, TryRecvError};

use eframe::egui::{self, Ui};
use pulse_http::environment::{Variable, plain_http_outside_loopback, resolve_with};
use pulse_http::storage::{VariableValue, safe_origin};
use pulse_http::template::Protection;

use super::App;
use super::library::Command;
use crate::runner::SendRequest;

#[derive(Default)]
pub(super) struct EnvironmentUi {
    editor: Option<Editor>,
    preparing: Option<Preparation>,
    insecure: Option<SendRequest>,
}

struct Preparation {
    tab: u64,
    receive: Receiver<Result<(SendRequest, bool), String>>,
}

#[derive(Default)]
struct Editor {
    selection: Option<i64>,
    name: String,
    new_name: String,
    key: String,
    value: String,
    secret: bool,
    delete: Option<Delete>,
}

enum Delete {
    Environment(i64, String),
    Variable(i64, String),
}

impl EnvironmentUi {
    pub(super) fn modal_open(&self) -> bool {
        self.editor.is_some() || self.insecure.is_some()
    }

    pub(super) fn is_preparing(&self) -> bool {
        self.preparing.is_some() || self.insecure.is_some()
    }

    pub(super) fn is_preparing_for(&self, tab: u64) -> bool {
        self.preparing.as_ref().is_some_and(|job| job.tab == tab)
            || self.insecure.as_ref().is_some_and(|job| job.tab_id == tab)
    }

    pub(super) fn cancel(&mut self, tab: u64) {
        if self.preparing.as_ref().is_some_and(|job| job.tab == tab) {
            self.preparing = None;
        }
        if self.insecure.as_ref().is_some_and(|job| job.tab_id == tab) {
            self.insecure = None;
        }
    }
}

impl App {
    pub(super) fn prepare_request(&mut self, mut job: SendRequest, protection: Protection) {
        let tab = job.tab_id;
        let environment = self
            .collections
            .environments
            .iter()
            .find(|env| Some(env.id) == self.preferences.active_environment)
            .cloned();
        let result = self.collections.vault.as_ref().and_then(|worker| {
            worker.call(move |vault| {
                let request = std::mem::take(&mut job.request);
                let prepared = resolve_with(request, protection, |key| {
                    let variable = environment
                        .as_ref()?
                        .variables
                        .iter()
                        .find(|var| var.key == key)?;
                    match &variable.value {
                        VariableValue::Plain(value) => Some(Variable {
                            value: value.clone(),
                            sensitive: false,
                        }),
                        VariableValue::Secret(id) => vault.get(id).map(|value| Variable {
                            value,
                            sensitive: true,
                        }),
                    }
                })
                .map_err(|error| error.to_string())?;
                let warn =
                    prepared.sensitive && plain_http_outside_loopback(prepared.request.url.trim());
                job.public_origin = (!prepared.origin_sensitive)
                    .then(|| safe_origin(&prepared.request.url))
                    .flatten();
                job.request = prepared.request;
                Ok((job, warn))
            })
        });
        if let Some(receive) = result {
            self.environment.preparing = Some(Preparation { tab, receive });
        } else {
            self.prepare_notice(
                tab,
                "Request preparation is temporarily unavailable.".into(),
            );
        }
    }

    fn prepare_notice(&mut self, tab: u64, message: String) {
        if let Some(tab) = self.workspace.tabs.iter_mut().find(|item| item.id == tab) {
            tab.notice = Some(message);
        }
    }

    pub(super) fn receive_prepared(&mut self) {
        let Some(waiting) = self.environment.preparing.as_ref() else {
            return;
        };
        let id = waiting.tab;
        let result = match waiting.receive.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("Could not prepare the request.".into()),
        };
        self.environment.preparing = None;
        match result {
            Err(error) => self.prepare_notice(id, error),
            Ok((job, true)) => self.environment.insecure = Some(job),
            Ok((job, false)) => self.start_prepared(job),
        }
    }

    fn start_prepared(&mut self, job: SendRequest) {
        if !self.workspace.tabs.iter().any(|tab| tab.id == job.tab_id) {
            return;
        }
        if self.active.is_some() {
            self.pending = Some(job);
        } else {
            self.start(job);
        }
    }

    pub(super) fn environment_selector(&mut self, ui: &mut Ui) {
        let active = self
            .collections
            .environments
            .iter()
            .find(|environment| Some(environment.id) == self.preferences.active_environment);
        let label = active.map_or("No environment", |environment| environment.name.as_str());
        ui.menu_button(label, |ui| {
            ui.selectable_value(
                &mut self.preferences.active_environment,
                None,
                "No environment",
            );
            for environment in &self.collections.environments {
                if ui
                    .selectable_value(
                        &mut self.preferences.active_environment,
                        Some(environment.id),
                        &environment.name,
                    )
                    .clicked()
                {
                    ui.close();
                }
            }
            ui.separator();
            if ui.button("Manage environments…").clicked() {
                self.environment.editor = Some(Editor {
                    selection: self.preferences.active_environment,
                    name: active.map_or_else(String::new, |environment| environment.name.clone()),
                    ..Editor::default()
                });
                ui.close();
            }
        });
    }

    pub(super) fn show_environment_dialog(&mut self, ctx: &egui::Context) {
        if let Some(job) = self.environment.insecure.take() {
            let mut approve = false;
            let mut cancel = false;
            let modal = egui::Modal::new(egui::Id::unique("confirm-plaintext-http")).show(ctx, |ui| {
                ui.heading("Send sensitive values over HTTP?");
                ui.label("The destination is outside loopback. Plain HTTP does not encrypt the request.");
                ui.horizontal(|ui| {
                    cancel = ui.button("Cancel").clicked();
                    approve = ui.button("Send anyway").clicked();
                });
            });
            if approve {
                self.start_prepared(job);
            } else if cancel || modal.should_close() {
                self.prepare_notice(job.tab_id, "Request cancelled before sending.".into());
            } else {
                self.environment.insecure = Some(job);
            }
            return;
        }

        let Some(mut editor) = self.environment.editor.take() else {
            return;
        };
        let mut close = false;
        let available = self.collections.available();
        let modal = egui::Modal::new(egui::Id::unique("environment-manager")).show(ctx, |ui| {
            ui.set_min_width(385.0);
            ui.heading("Environments");
            if let Some(notice) = &self.collections.notice {
                ui.label(notice);
            }
            if let Some(delete) = &editor.delete {
                let (name, is_environment) = match delete {
                    Delete::Environment(_, name) => (name, true),
                    Delete::Variable(_, key) => (key, false),
                };
                ui.label(format!(
                    "Delete {} “{name}”?",
                    if is_environment {
                        "environment"
                    } else {
                        "variable"
                    }
                ));
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        editor.delete = None;
                    } else if ui
                        .add_enabled(available, egui::Button::new("Delete"))
                        .clicked()
                        && let Some(delete) = editor.delete.take()
                    {
                        let command = match delete {
                            Delete::Environment(id, _) => Command::DeleteEnvironment(id),
                            Delete::Variable(id, key) => Command::DeleteVariable(id, key),
                        };
                        self.collections.dispatch(command, None);
                    }
                });
                return;
            }
            let original = editor.selection;
            let selected = self
                .collections
                .environments
                .iter()
                .find(|env| Some(env.id) == editor.selection);
            egui::ComboBox::from_id_salt("manage-environment")
                .selected_text(selected.map_or("Select environment", |env| env.name.as_str()))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut editor.selection, None, "Select environment");
                    for env in &self.collections.environments {
                        ui.selectable_value(&mut editor.selection, Some(env.id), &env.name);
                    }
                });
            if editor.selection != original {
                let selection = self
                    .collections
                    .environments
                    .iter()
                    .find(|env| Some(env.id) == editor.selection);
                editor.name = selection.map_or_else(String::new, |env| env.name.clone());
                editor.key.clear();
                editor.value.clear();
                editor.secret = false;
            }

            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut editor.new_name)
                        .hint_text("New environment name")
                        .char_limit(120),
                );
                if ui
                    .add_enabled(
                        available && !editor.new_name.trim().is_empty(),
                        egui::Button::new("Add"),
                    )
                    .clicked()
                {
                    self.collections.dispatch(
                        Command::Environment(None, std::mem::take(&mut editor.new_name)),
                        None,
                    );
                }
            });

            if let Some(env) = self
                .collections
                .environments
                .iter()
                .find(|env| Some(env.id) == editor.selection)
                .cloned()
            {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut editor.name)
                            .hint_text("Environment name")
                            .char_limit(120),
                    );
                    if ui
                        .add_enabled(
                            available && !editor.name.trim().is_empty(),
                            egui::Button::new("Rename"),
                        )
                        .clicked()
                    {
                        self.collections.dispatch(
                            Command::Environment(Some(env.id), editor.name.clone()),
                            None,
                        );
                    }
                    if ui
                        .add_enabled(available, egui::Button::new("Delete…"))
                        .clicked()
                    {
                        editor.delete = Some(Delete::Environment(env.id, env.name.clone()));
                    }
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(170.0)
                    .show(ui, |ui| {
                        for variable in &env.variables {
                            ui.push_id(&variable.key, |ui| {
                                ui.horizontal(|ui| {
                                    ui.monospace(&variable.key);
                                    ui.weak(
                                        if matches!(variable.value, VariableValue::Secret(_)) {
                                            "Secret"
                                        } else {
                                            "Plain"
                                        },
                                    );
                                    if ui.button("Edit").clicked() {
                                        editor.key = variable.key.clone();
                                        (editor.value, editor.secret) = match &variable.value {
                                            VariableValue::Plain(value) => (value.clone(), false),
                                            VariableValue::Secret(_) => (String::new(), true),
                                        };
                                    }
                                    if ui
                                        .add_enabled(available, egui::Button::new("Remove…"))
                                        .clicked()
                                    {
                                        editor.delete =
                                            Some(Delete::Variable(env.id, variable.key.clone()));
                                    }
                                });
                            });
                        }
                    });
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut editor.key)
                            .desired_width(120.0)
                            .char_limit(80)
                            .hint_text("Variable"),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut editor.value)
                            .desired_width(150.0)
                            .password(editor.secret)
                            .hint_text("Value"),
                    );
                    ui.checkbox(&mut editor.secret, "Secret");
                });
                if ui
                    .add_enabled(
                        available
                            && !editor.key.is_empty()
                            && (!editor.secret || !editor.value.is_empty()),
                        egui::Button::new("Save variable"),
                    )
                    .clicked()
                {
                    let key = editor.key.clone();
                    let value = editor.value.clone();
                    if editor.secret {
                        self.collections.store_variable(env.id, key, value);
                    } else {
                        self.collections.dispatch(
                            Command::Variable(env.id, key, VariableValue::Plain(value), true),
                            None,
                        );
                    }
                }
            }
            close = ui.button("Done").clicked();
        });
        if !close && !modal.should_close() {
            self.environment.editor = Some(editor);
        }
    }
}
