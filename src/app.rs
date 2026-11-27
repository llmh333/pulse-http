use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use eframe::egui::{self, Color32};
use pulse_http::body::{Body, PartValue};
use pulse_http::download::{DownloadTarget, save_body};
use pulse_http::http::{Error as HttpError, MAX_RESPONSE_RAM, Options, Request, Response, Verb};
use pulse_http::preferences::Preferences;
use pulse_http::template::Protection;
use tokio::sync::oneshot;

use crate::editor::{self, UploadField};
use crate::runner::{Completed, Runner, SendRequest};
use crate::viewer::{Viewer, ViewerLimits};

mod curl_ui;
mod environment_ui;
mod history_ui;
mod library;
mod secret_worker;
use environment_ui::EnvironmentUi;
use library::{Library, TabLink};

const MIB: usize = 1024 * 1024;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum LibraryPane {
    #[default]
    Collections,
    History,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum EditorPane {
    #[default]
    Params,
    Headers,
    Body,
    Auth,
}

#[derive(Default)]
struct Tab {
    id: u64,
    request: Request,
    pane: EditorPane,
    response: Option<Result<Completed, HttpError>>,
    notice: Option<String>,
    response_headers: bool,
    pretty: Option<bool>,
    find: Option<String>,
    search_summary: Option<String>,
    search_jump: Option<usize>,
    saved: Option<TabLink>,
    protection: Protection,
    reveal_body: bool,
    reveal_url: bool,
    inferred_sensitive_url: bool,
}

impl Tab {
    fn is_dirty(&self) -> bool {
        self.saved.as_ref().map_or_else(
            || self.request != Request::default() || self.protection != Protection::default(),
            |saved| self.request != saved.request || self.protection != saved.protection,
        )
    }
}

struct Workspace {
    tabs: Vec<Tab>,
    current: usize,
    next_tab_id: u64,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            tabs: vec![Tab::default()],
            current: 0,
            next_tab_id: 1,
        }
    }
}

impl Workspace {
    fn select_saved_request(&mut self, request_id: i64) -> bool {
        let Some(index) = self.tabs.iter().position(|tab| {
            tab.saved
                .as_ref()
                .is_some_and(|link| link.entry.id == request_id)
        }) else {
            return false;
        };
        self.current = index;
        true
    }

    fn new_tab(&mut self) {
        self.tabs.push(Tab {
            id: self.next_tab_id,
            ..Tab::default()
        });
        self.next_tab_id += 1;
        self.current = self.tabs.len() - 1;
    }

    fn close(&mut self, id: u64) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        self.tabs.remove(index);
        if self.tabs.is_empty() {
            self.new_tab();
        } else if self.current > index || self.current == self.tabs.len() {
            self.current -= 1;
        }
    }

    fn advance(&mut self) {
        self.current = (self.current + 1) % self.tabs.len();
    }

    fn duplicate(&mut self, id: u64) {
        let Some(source) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        let request = source.request.clone();
        let protection = source.protection;
        let inferred_sensitive_url = source.inferred_sensitive_url;
        self.new_tab();
        let tab = &mut self.tabs[self.current];
        tab.request = request;
        tab.protection = protection;
        tab.inferred_sensitive_url = inferred_sensitive_url;
    }
}

pub struct App {
    workspace: Workspace,
    library: LibraryPane,
    collections: Library,
    environment: EnvironmentUi,
    preferences: Preferences,
    filter: String,
    focus_search: bool,
    focus_url: bool,
    confirm_close: Option<u64>,
    confirm_quit: bool,
    quit_approved: bool,
    runner: Option<Runner>,
    active: Option<ActiveRun>,
    pending: Option<SendRequest>,
    next_run_id: u64,
    picker: Option<Receiver<FileEvent>>,
    search: Option<Receiver<SearchEvent>>,
    focus_find: bool,
    curl: Option<curl_ui::Dialog>,
}

struct ActiveRun {
    run_id: u64,
    tab_id: u64,
    cancel: Option<oneshot::Sender<()>>,
    history: history_ui::InFlight,
}

enum FilePurpose {
    Upload(UploadField),
    SendDownload,
    SaveResponse(Arc<Response>),
}

enum FileSelection {
    Upload(UploadField, PathBuf),
    SendDownload(PathBuf),
    Saved(Result<PathBuf, HttpError>),
}

struct FileEvent {
    tab_id: u64,
    selection: Option<FileSelection>,
}

struct SearchEvent {
    tab_id: u64,
    response: Arc<Response>,
    needle: String,
    pretty: bool,
    matches: usize,
    row: Option<usize>,
}

impl App {
    pub fn new(ctx: &egui::Context) -> Self {
        let app = Self {
            workspace: Workspace::default(),
            library: LibraryPane::default(),
            collections: Library::new(ctx),
            environment: EnvironmentUi::default(),
            preferences: Preferences::default(),
            filter: String::new(),
            focus_search: false,
            focus_url: true,
            confirm_close: None,
            confirm_quit: false,
            quit_approved: false,
            runner: Runner::new(ctx.clone()).ok(),
            active: None,
            pending: None,
            next_run_id: 1,
            picker: None,
            search: None,
            focus_find: false,
            curl: None,
        };
        app.apply_theme(ctx);
        app
    }

    fn apply_theme(&self, ctx: &egui::Context) {
        let (mut visuals, panel, input, accent, selection) = if self.preferences.dark {
            (
                egui::Visuals::dark(),
                Color32::from_rgb(20, 27, 32),
                Color32::from_rgb(15, 21, 26),
                Color32::from_rgb(97, 218, 189),
                Color32::from_rgb(34, 75, 73),
            )
        } else {
            (
                egui::Visuals::light(),
                Color32::from_rgb(249, 251, 250),
                Color32::from_rgb(255, 255, 255),
                Color32::from_rgb(15, 111, 90),
                Color32::from_rgb(201, 237, 225),
            )
        };
        visuals.panel_fill = panel;
        visuals.window_fill = panel;
        visuals.extreme_bg_color = input;
        visuals.hyperlink_color = accent;
        visuals.selection.bg_fill = selection;
        visuals.selection.stroke.color = accent;
        visuals.text_cursor.blink = false;
        ctx.set_visuals(visuals);
        ctx.global_style_mut(|style| {
            style.spacing.item_spacing = egui::vec2(8.0, 7.0);
            style.spacing.button_padding = egui::vec2(9.0, 5.0);
            style.spacing.interact_size.y = 26.0;
        });
    }

    fn request_close(&mut self, id: u64) {
        if self
            .workspace
            .tabs
            .iter()
            .any(|tab| tab.id == id && tab.is_dirty())
            || self.active.as_ref().is_some_and(|run| run.tab_id == id)
            || self.environment.is_preparing_for(id)
        {
            self.confirm_close = Some(id);
        } else {
            self.close_tab(id);
        }
    }

    fn close_tab(&mut self, id: u64) {
        self.cancel_tab(id);
        if self.pending.as_ref().is_some_and(|job| job.tab_id == id) {
            self.pending = None;
        }
        self.workspace.close(id);
    }

    fn cancel_tab(&mut self, id: u64) {
        self.environment.cancel(id);
        if let Some(run) = self.active.as_mut().filter(|run| run.tab_id == id)
            && let Some(cancel) = run.cancel.take()
        {
            let _ = cancel.send(());
        }
    }

    fn start(&mut self, mut job: SendRequest) {
        let (tab_id, run_id) = (job.tab_id, job.run_id);
        let history = history_ui::InFlight::new(&mut job);
        let sent = self
            .runner
            .as_ref()
            .ok_or(HttpError::Client)
            .and_then(|runner| runner.send(job));
        match sent {
            Ok(cancel) => {
                self.active = Some(ActiveRun {
                    run_id,
                    tab_id,
                    cancel: Some(cancel),
                    history,
                })
            }
            Err(error) => {
                if let Some(tab) = self.workspace.tabs.iter_mut().find(|tab| tab.id == tab_id) {
                    tab.response = Some(Err(error));
                }
            }
        }
    }

    fn send_current(&mut self) {
        self.send_tab(self.workspace.tabs[self.workspace.current].id, None);
    }

    fn send_tab(&mut self, tab_id: u64, download: Option<DownloadTarget>) {
        if self.picker.is_some()
            || self.search.is_some()
            || self.environment.is_preparing()
            || self.pending.is_some()
            || self.active.as_ref().is_some_and(|run| run.cancel.is_some())
        {
            return;
        }
        let Some(tab) = self.workspace.tabs.iter_mut().find(|tab| tab.id == tab_id) else {
            return;
        };
        if tab.protection.missing(&tab.request) {
            tab.notice = Some("Enter the missing sensitive values before sending.".into());
            return;
        }
        if tab.request.url.trim().is_empty() {
            return;
        }
        tab.response = None;
        tab.notice = None;
        tab.search_summary = None;
        tab.search_jump = None;
        tab.pretty = None;
        let request = tab.request.clone();
        let protection = tab.protection;
        let saved_request_id = if tab.is_dirty() {
            None
        } else {
            tab.saved.as_ref().map(|link| link.entry.id)
        };
        let available = self.available_response_memory();
        let viewer_budget = (available / 2).min(3 * MIB);
        let job = SendRequest {
            tab_id,
            run_id: self.next_run_id,
            request,
            options: Options {
                timeout: Duration::from_secs(self.preferences.timeout_seconds),
                same_origin_redirects: self.preferences.same_origin_redirects,
                retained_bytes: available - viewer_budget,
            },
            connect_timeout: Duration::from_secs(self.preferences.connect_seconds),
            download,
            public_origin: None,
            saved_request_id,
            viewer_limits: ViewerLimits {
                budget: viewer_budget,
                preview: self.preferences.preview_kib * 1024,
                pretty: self.preferences.pretty_kib * 1024,
            },
        };
        self.next_run_id += 1;
        self.prepare_request(job, protection);
    }

    fn available_response_memory(&mut self) -> usize {
        let mut retained = self
            .workspace
            .tabs
            .iter()
            .filter_map(|tab| {
                let result = tab.response.as_ref()?.as_ref().ok()?;
                Some((
                    tab.id,
                    result.response.body.capacity() + result.viewer.bytes(),
                ))
            })
            .collect::<Vec<_>>();
        let limit = (self.preferences.response_ram_mib * MIB).min(MAX_RESPONSE_RAM);
        let mut used = retained.iter().map(|(_, bytes)| bytes).sum::<usize>();
        retained.sort_unstable_by_key(|(_, bytes)| std::cmp::Reverse(*bytes));
        for (id, bytes) in retained {
            if limit.saturating_sub(used) >= (limit / 2).min(MIB) {
                break;
            }
            if let Some(tab) = self.workspace.tabs.iter_mut().find(|tab| tab.id == id)
                && let Some(Ok(result)) = &mut tab.response
                && let Some(response) = Arc::get_mut(&mut result.response)
            {
                response.body = Vec::new();
                result.viewer = Arc::new(Viewer::default());
                tab.notice =
                    Some("The response body was released to make room for a new one.".into());
                used = used.saturating_sub(bytes);
            }
        }
        limit.saturating_sub(used).saturating_sub(16 * 1024)
    }

    fn pick_file(&mut self, ctx: &egui::Context, tab_id: u64, purpose: FilePurpose) {
        if self.picker.is_some() {
            return;
        }
        let (send, receive) = channel();
        let ctx = ctx.clone();
        let max_bytes = self.preferences.download_mib * MIB as u64;
        let spawn = std::thread::Builder::new()
            .name("pulse-http-file-picker".into())
            .spawn(move || {
                let dialog = rfd::FileDialog::new().set_title(match &purpose {
                    FilePurpose::Upload(_) => "Choose an upload file",
                    FilePurpose::SendDownload => "Download response",
                    FilePurpose::SaveResponse(_) => "Save response",
                });
                let selection = match purpose {
                    FilePurpose::Upload(field) => dialog
                        .pick_file()
                        .map(|path| FileSelection::Upload(field, path)),
                    FilePurpose::SendDownload => dialog
                        .set_file_name("response.bin")
                        .save_file()
                        .map(FileSelection::SendDownload),
                    FilePurpose::SaveResponse(response) => dialog
                        .set_file_name("response.bin")
                        .save_file()
                        .map(|path| {
                            let result = tokio::runtime::Builder::new_current_thread()
                                .enable_all()
                                .build()
                                .map_err(|_| HttpError::DownloadWrite)
                                .and_then(|runtime| {
                                    runtime.block_on(save_body(
                                        DownloadTarget { path, max_bytes },
                                        &response.body,
                                    ))
                                });
                            FileSelection::Saved(result)
                        }),
                };
                let _ = send.send(FileEvent { tab_id, selection });
                ctx.request_repaint();
            });
        if spawn.is_ok() {
            self.picker = Some(receive);
        }
    }

    fn receive_file(&mut self) {
        let Some(result) = self.picker.as_ref().map(Receiver::try_recv) else {
            return;
        };
        let event = match result {
            Ok(event) => event,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.picker = None;
                return;
            }
        };
        self.picker = None;
        if let Some(FileSelection::SendDownload(path)) = event.selection {
            self.send_tab(
                event.tab_id,
                Some(DownloadTarget {
                    path,
                    max_bytes: self.preferences.download_mib * MIB as u64,
                }),
            );
            return;
        }
        let Some(tab) = self
            .workspace
            .tabs
            .iter_mut()
            .find(|tab| tab.id == event.tab_id)
        else {
            return;
        };
        match event.selection {
            Some(FileSelection::Upload(field, path)) => match (field, &mut tab.request.body) {
                (UploadField::Binary, Body::Binary(selected)) => *selected = path,
                (UploadField::Multipart(index), Body::Multipart(fields)) => {
                    if let Some(PartValue::File(selected)) =
                        fields.get_mut(index).map(|field| &mut field.value)
                    {
                        *selected = path;
                    }
                }
                _ => {}
            },
            Some(FileSelection::Saved(Ok(path))) => {
                tab.notice = Some(format!("Saved to {}", path.display()))
            }
            Some(FileSelection::Saved(Err(error))) => tab.notice = Some(error.to_string()),
            _ => {}
        }
    }

    fn start_search(
        &mut self,
        ctx: &egui::Context,
        tab_id: u64,
        response: Arc<Response>,
        viewer: Arc<Viewer>,
        pretty: bool,
        needle: String,
    ) {
        if self.search.is_some() || needle.is_empty() {
            return;
        }
        let ctx = ctx.clone();
        let (send, receive) = channel();
        let start = std::thread::Builder::new()
            .name("pulse-http-response-search".into())
            .spawn(move || {
                let text = if pretty {
                    viewer.pretty.as_ref().unwrap_or(&viewer.raw)
                } else {
                    &viewer.raw
                };
                let searched = if pretty || viewer.is_binary {
                    text.content.as_str()
                } else {
                    std::str::from_utf8(&response.body).unwrap_or(&text.content)
                };
                let matches = searched.match_indices(&needle).count();
                let row = text
                    .content
                    .find(&needle)
                    .and_then(|byte| text.row_at(byte));
                let _ = send.send(SearchEvent {
                    tab_id,
                    response,
                    needle,
                    pretty,
                    matches,
                    row,
                });
                ctx.request_repaint();
            });
        if start.is_ok() {
            self.search = Some(receive);
        }
    }

    fn receive_search(&mut self) {
        let Some(result) = self.search.as_ref().map(Receiver::try_recv) else {
            return;
        };
        let event = match result {
            Ok(event) => event,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                self.search = None;
                return;
            }
        };
        self.search = None;
        if let Some(tab) = self
            .workspace
            .tabs
            .iter_mut()
            .find(|tab| tab.id == event.tab_id)
            && tab.find.as_deref() == Some(event.needle.as_str())
            && let Some(Ok(result)) = &tab.response
            && Arc::ptr_eq(&result.response, &event.response)
            && tab.pretty.unwrap_or(result.viewer.pretty.is_some()) == event.pretty
        {
            let suffix = if event.matches > 0 && event.row.is_none() {
                " outside the visible preview"
            } else {
                ""
            };
            tab.search_summary = Some(format!("{} matches{suffix}", event.matches));
            tab.search_jump = event.row;
        }
    }

    fn receive_result(&mut self) {
        let Some(runner) = &self.runner else {
            return;
        };
        match runner.events.try_recv() {
            Ok(event) => {
                if self
                    .active
                    .as_ref()
                    .is_none_or(|run| run.run_id != event.run_id)
                {
                    return;
                }
                if let Some(active) = self.active.take()
                    && let Some(record) = active.history.finish(&event.result)
                {
                    self.record_history(record);
                }
                let replaced = self
                    .pending
                    .as_ref()
                    .is_some_and(|job| job.tab_id == event.tab_id);
                if !replaced
                    && let Some(tab) = self
                        .workspace
                        .tabs
                        .iter_mut()
                        .find(|tab| tab.id == event.tab_id)
                {
                    tab.response = Some(event.result);
                }
                if let Some(next) = self.pending.take() {
                    self.start(next);
                }
            }
            Err(TryRecvError::Disconnected) => {
                self.runner = None;
                self.pending = None;
                if let Some(old) = self.active.take()
                    && let Some(tab) = self
                        .workspace
                        .tabs
                        .iter_mut()
                        .find(|tab| tab.id == old.tab_id)
                {
                    tab.response = Some(Err(HttpError::Client));
                }
            }
            Err(TryRecvError::Empty) => {}
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let pressed = |key| {
            ctx.input_mut(|input| {
                input.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::CTRL, key))
            })
        };
        if self.confirm_close.is_some()
            || self.confirm_quit
            || self.collection_dialog_open()
            || self.environment.modal_open()
            || self.curl.is_some()
        {
            return;
        }
        if pressed(egui::Key::T) {
            self.workspace.new_tab();
            self.focus_url = true;
        }
        if pressed(egui::Key::S) {
            self.begin_save();
        }
        if pressed(egui::Key::W) {
            self.request_close(self.workspace.tabs[self.workspace.current].id);
        }
        if pressed(egui::Key::F) {
            let tab = &mut self.workspace.tabs[self.workspace.current];
            if matches!(tab.response, Some(Ok(_))) {
                tab.response_headers = false;
                tab.find.get_or_insert_with(String::new);
                self.focus_find = true;
            } else {
                self.preferences.sidebar_open = true;
                self.focus_search = true;
            }
        }
        if pressed(egui::Key::Tab) {
            self.workspace.advance();
            self.focus_url = true;
        }
        if pressed(egui::Key::Enter) {
            self.send_current();
        }
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        self.receive_library(ui.ctx());
        self.receive_result();
        self.receive_file();
        self.receive_search();
        self.receive_prepared();
        if !self.quit_approved
            && ui.input(|input| input.viewport().close_requested())
            && (self.workspace.tabs.iter().any(Tab::is_dirty)
                || self.active.is_some()
                || self.environment.is_preparing())
        {
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_quit = true;
        }
        self.handle_shortcuts(ui.ctx());
        egui::Panel::top("workspace-toolbar")
            .exact_size(43.0)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    let toggle_label = if self.preferences.sidebar_open {
                        "Hide sidebar"
                    } else {
                        "Show sidebar"
                    };
                    if ui.button(toggle_label).clicked() {
                        self.preferences.sidebar_open = !self.preferences.sidebar_open;
                    }
                    ui.separator();
                    ui.label(egui::RichText::new("Pulse HTTP").strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let theme_label = if self.preferences.dark {
                            "Light theme"
                        } else {
                            "Dark theme"
                        };
                        if ui.button(theme_label).clicked() {
                            self.preferences.dark = !self.preferences.dark;
                            self.apply_theme(ui.ctx());
                        }
                        if ui.button("Save request").on_hover_text("Ctrl+S").clicked() {
                            self.begin_save();
                        }
                        self.environment_selector(ui);
                        ui.menu_button("Network", |ui| {
                            ui.horizontal(|ui| {
                                ui.label("Connect timeout");
                                ui.add(
                                    egui::DragValue::new(&mut self.preferences.connect_seconds)
                                        .range(1..=120)
                                        .suffix(" s"),
                                );
                            });
                            ui.horizontal(|ui| {
                                ui.label("Request timeout");
                                ui.add(
                                    egui::DragValue::new(&mut self.preferences.timeout_seconds)
                                        .range(1..=3600)
                                        .suffix(" s"),
                                );
                            });
                            ui.checkbox(
                                &mut self.preferences.same_origin_redirects,
                                "Follow same-origin redirects for GET and HEAD",
                            );
                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.label("Preview limit");
                                ui.add(
                                    egui::DragValue::new(&mut self.preferences.preview_kib)
                                        .range(64..=1024)
                                        .suffix(" KiB"),
                                );
                            });
                            ui.horizontal(|ui| {
                                ui.label("JSON pretty limit");
                                ui.add(
                                    egui::DragValue::new(&mut self.preferences.pretty_kib)
                                        .range(64..=1024)
                                        .suffix(" KiB"),
                                );
                            });
                            ui.horizontal(|ui| {
                                ui.label("Response memory");
                                ui.add(
                                    egui::DragValue::new(&mut self.preferences.response_ram_mib)
                                        .range(1..=10)
                                        .suffix(" MiB"),
                                );
                            });
                            ui.horizontal(|ui| {
                                ui.label("Download limit");
                                ui.add(
                                    egui::DragValue::new(&mut self.preferences.download_mib)
                                        .range(1..=16_384)
                                        .suffix(" MiB"),
                                );
                            });
                        });
                    });
                });
            });
        if self.preferences.sidebar_open {
            self.show_library(ui);
        }
        self.show_tabs(ui);
        egui::CentralPanel::default().show(ui, |ui| {
            let response_panel_height = (ui.available_height() * 0.46).max(138.0);
            egui::Panel::bottom("response-split")
                .default_size(response_panel_height)
                .size_range(132.0..=(ui.available_height() - 150.0).max(132.0))
                .resizable(true)
                .show(ui, |ui| {
                    self.show_response(ui);
                    ui.take_available_space();
                });
            egui::CentralPanel::default().show(ui, |ui| self.show_editor(ui));
        });
        if let Some(id) = self.confirm_close {
            let response =
                egui::Modal::new(egui::Id::unique("close-dirty-tab")).show(ui.ctx(), |ui| {
                    ui.heading("Discard unsaved changes?");
                    ui.label(
                        "Closing the tab discards its draft and stops any request in progress.",
                    );
                    ui.horizontal(|ui| {
                        if ui.button("Keep editing").clicked() {
                            self.confirm_close = None;
                            self.focus_url = true;
                        }
                        if ui.button("Discard and close").clicked() {
                            self.close_tab(id);
                            self.confirm_close = None;
                            self.focus_url = true;
                        }
                    });
                });
            if response.should_close() {
                self.confirm_close = None;
                self.focus_url = true;
            }
        }
        self.show_collection_dialog(ui.ctx());
        self.show_environment_dialog(ui.ctx());
        self.show_curl_dialog(ui.ctx());
        if self.confirm_quit {
            let mut discard = false;
            let mut cancel = false;
            let modal = egui::Modal::new(egui::Id::unique("confirm-exit")).show(ui.ctx(), |ui| {
                ui.heading("Quit Pulse HTTP?");
                ui.label("Unsaved drafts and requests in progress will be discarded.");
                ui.horizontal(|ui| {
                    cancel = ui.button("Keep open").clicked();
                    discard = ui.button("Discard and quit").clicked();
                });
            });
            if cancel || modal.should_close() {
                self.confirm_quit = false;
            }
            if discard {
                self.quit_approved = true;
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        self.sync_preferences(ui.ctx());
        self.flush_history();
    }

    fn show_library(&mut self, ui: &mut egui::Ui) {
        egui::Panel::left("library")
            .size_range(174.0..=340.0)
            .default_size(224.0)
            .resizable(true)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.library, LibraryPane::Collections, "Collections");
                    ui.selectable_value(&mut self.library, LibraryPane::History, "History");
                });
                ui.add_space(7.0);
                let search = ui.add(
                    egui::TextEdit::singleline(&mut self.filter)
                        .desired_width(f32::INFINITY)
                        .hint_text("Find a request"),
                );
                if std::mem::take(&mut self.focus_search) {
                    search.request_focus();
                }
                ui.add_space(14.0);
                self.show_collection_library(ui);
            });
    }

    fn show_tabs(&mut self, ui: &mut egui::Ui) {
        let mut close = None;
        let mut duplicate = None;
        egui::Panel::top("request-tabs")
            .exact_size(39.0)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    if ui.button("+").on_hover_text("New tab (Ctrl+T)").clicked() {
                        self.workspace.new_tab();
                        self.focus_url = true;
                    }
                    self.curl_menu(ui);
                    egui::ScrollArea::horizontal().show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (index, tab) in self.workspace.tabs.iter().enumerate() {
                                ui.push_id(tab.id, |ui| {
                                    let name = tab
                                        .saved
                                        .as_ref()
                                        .map_or("Untitled", |saved| saved.entry.name.as_str());
                                    let label = if tab.is_dirty() {
                                        format!("{name} •")
                                    } else {
                                        name.into()
                                    };
                                    let tab_label =
                                        ui.selectable_label(index == self.workspace.current, label);
                                    if tab_label.clicked() {
                                        self.workspace.current = index;
                                    }
                                    tab_label.context_menu(|ui| {
                                        if ui.button("Duplicate tab").clicked() {
                                            duplicate = Some(tab.id);
                                            ui.close();
                                        }
                                    });
                                    if ui.small_button("×").on_hover_text("Close tab").clicked() {
                                        close = Some(tab.id);
                                    }
                                });
                            }
                        });
                    });
                });
            });
        if let Some(id) = close {
            self.request_close(id);
        }
        if let Some(id) = duplicate {
            self.workspace.duplicate(id);
            self.focus_url = true;
        }
    }

    fn show_editor(&mut self, ui: &mut egui::Ui) {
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
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("request-method")
                    .width(64.0)
                    .selected_text(tab.request.verb.label())
                    .show_ui(ui, |ui| {
                        for method in Verb::ALL {
                            ui.selectable_value(&mut tab.request.verb, method, method.label());
                        }
                    });
                let url_sensitive = tab.protection.url || tab.inferred_sensitive_url;
                let right_space = if url_sensitive { 145.0 } else { 86.0 };
                let url = ui.add(
                    egui::TextEdit::singleline(&mut tab.request.url)
                        .desired_width((ui.available_width() - right_space).max(100.0))
                        .font(egui::TextStyle::Monospace)
                        .password(url_sensitive && !tab.reveal_url)
                        .hint_text("https://api.example.com"),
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
                        .small_button(if tab.reveal_url { "Hide" } else { "Reveal" })
                        .on_hover_text("Toggle visibility of the sensitive URL")
                        .clicked()
                {
                    tab.reveal_url = !tab.reveal_url;
                }
                if can_cancel {
                    cancel = ui.button("Cancel").clicked();
                } else {
                    send = ui
                        .add_enabled(
                            can_send && !tab.request.url.trim().is_empty(),
                            egui::Button::new("Send"),
                        )
                        .on_hover_text("Send request (Ctrl+Enter)")
                        .clicked();
                }
            });
            ui.add_space(9.0);
            ui.horizontal_wrapped(|ui| {
                for (pane, label) in [
                    (EditorPane::Params, "Params"),
                    (EditorPane::Headers, "Headers"),
                    (EditorPane::Body, "Body"),
                    (EditorPane::Auth, "Auth"),
                ] {
                    ui.selectable_value(&mut tab.pane, pane, label);
                }
                send_download = ui
                    .add_enabled(
                        can_send && !tab.request.url.trim().is_empty(),
                        egui::Button::new("Send & Download…"),
                    )
                    .clicked();
            });
            ui.separator();
            ui.add_space(5.0);
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_enabled_ui(self.picker.is_none(), |ui| match tab.pane {
                    EditorPane::Params => {
                        editor::rows(ui, &mut tab.request.params, "Add query parameter");
                    }
                    EditorPane::Headers => {
                        editor::rows(ui, &mut tab.request.headers, "Add header");
                    }
                    EditorPane::Body => {
                        if tab.protection.body {
                            ui.checkbox(&mut tab.reveal_body, "Reveal sensitive body for editing");
                        }
                        if !tab.protection.body || tab.reveal_body {
                            upload = editor::body(ui, &mut tab.request.body);
                        }
                    }
                    EditorPane::Auth => editor::auth(ui, &mut tab.request.auth),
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

    fn show_response(&mut self, ui: &mut egui::Ui) {
        let tab = &mut self.workspace.tabs[self.workspace.current];
        let mut save_response = None;
        let mut search_request = None;
        let active = self.active.as_ref().filter(|run| run.tab_id == tab.id);
        ui.heading("Response");
        if let Some(notice) = &tab.notice {
            ui.label(notice);
        }
        if self.environment.is_preparing_for(tab.id) {
            ui.label("Preparing request…");
        } else if self
            .pending
            .as_ref()
            .is_some_and(|job| job.tab_id == tab.id)
        {
            ui.label("Waiting for the previous request to stop…");
        } else if let Some(run) = active {
            ui.label(if run.cancel.is_some() {
                "Sending…"
            } else {
                "Cancelling…"
            });
        } else {
            match &tab.response {
                None => {
                    ui.label("The response will appear here after a request.");
                }
                Some(Err(error)) => {
                    ui.label(error.to_string());
                }
                Some(Ok(completed)) => {
                    let response = &completed.response;
                    let viewer = &completed.viewer;
                    ui.label(format!(
                        "{}    {} ms    {} bytes",
                        response.status,
                        response.elapsed.as_millis(),
                        response.received_bytes,
                    ));
                    if let Some(error) = response.interruption {
                        ui.label(error.to_string());
                    }
                    if let Some(reason) = response.redirect_stopped {
                        ui.label(reason);
                    }
                    if let Some(path) = &response.downloaded {
                        ui.label(format!("Saved to {}", path.display()));
                    }
                    let mut pretty = tab.pretty.unwrap_or(viewer.pretty.is_some());
                    ui.horizontal_wrapped(|ui| {
                        ui.selectable_value(&mut tab.response_headers, false, "Body");
                        ui.selectable_value(&mut tab.response_headers, true, "Headers");
                        if !tab.response_headers {
                            let before = pretty;
                            if viewer.pretty.is_some() {
                                ui.selectable_value(&mut pretty, true, "Pretty");
                                ui.selectable_value(&mut pretty, false, "Raw");
                            }
                            if before != pretty {
                                tab.search_summary = None;
                                tab.search_jump = None;
                            }
                            tab.pretty = Some(pretty);
                            let text = if pretty {
                                viewer.pretty.as_ref().unwrap_or(&viewer.raw)
                            } else {
                                &viewer.raw
                            };
                            if ui
                                .add_enabled(!text.content.is_empty(), egui::Button::new("Copy"))
                                .clicked()
                            {
                                ui.ctx().copy_text(text.content.clone());
                            }
                            if ui
                                .button("Find")
                                .on_hover_text("Find in response (Ctrl+F)")
                                .clicked()
                            {
                                tab.find.get_or_insert_with(String::new);
                                self.focus_find = true;
                            }
                        }
                        if ui
                            .add_enabled(
                                self.picker.is_none()
                                    && response.interruption.is_none()
                                    && !response.truncated(),
                                egui::Button::new("Save response…"),
                            )
                            .clicked()
                        {
                            save_response = Some((tab.id, Arc::clone(response)));
                        }
                    });
                    if tab.response_headers {
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            for (key, value) in &response.headers {
                                ui.monospace(format!("{key}: {value}"));
                            }
                        });
                    } else {
                        let text = if pretty {
                            viewer.pretty.as_ref().unwrap_or(&viewer.raw)
                        } else {
                            &viewer.raw
                        };
                        if viewer.is_encoded {
                            ui.weak("Body is still compressed · hex preview");
                        } else if viewer.is_binary {
                            ui.weak("Binary response · hex preview");
                        }
                        if viewer.clipped || text.has_hidden_rows() {
                            ui.weak("The displayed body is truncated.");
                        }
                        if tab.find.is_some() {
                            let mut close = false;
                            ui.horizontal_wrapped(|ui| {
                                if let Some(needle) = &mut tab.find {
                                    let field = ui.add(
                                        egui::TextEdit::singleline(needle)
                                            .desired_width(180.0)
                                            .hint_text("Find text"),
                                    );
                                    if std::mem::take(&mut self.focus_find) {
                                        field.request_focus();
                                    }
                                    if field.changed() {
                                        tab.search_summary = None;
                                    }
                                    let button = ui.add_enabled(
                                        self.search.is_none() && !needle.is_empty(),
                                        egui::Button::new("Search"),
                                    );
                                    if button.clicked()
                                        || (field.lost_focus()
                                            && ui
                                                .input(|input| input.key_pressed(egui::Key::Enter)))
                                    {
                                        search_request = Some((
                                            tab.id,
                                            Arc::clone(response),
                                            Arc::clone(viewer),
                                            pretty,
                                            needle.clone(),
                                        ));
                                    }
                                    close = ui
                                        .small_button("×")
                                        .on_hover_text("Close search")
                                        .clicked();
                                    if let Some(summary) = &tab.search_summary {
                                        ui.weak(summary);
                                    }
                                }
                            });
                            if close {
                                tab.find = None;
                                tab.search_summary = None;
                                tab.search_jump = None;
                            }
                        }
                        if text.content.is_empty() {
                            ui.weak("Empty response body");
                        } else {
                            text.show(ui, self.preferences.dark, tab.search_jump.take());
                        }
                    }
                }
            }
        }
        if let Some((tab_id, response)) = save_response {
            self.pick_file(ui.ctx(), tab_id, FilePurpose::SaveResponse(response));
        }
        if let Some((tab_id, response, viewer, pretty, needle)) = search_request {
            self.start_search(ui.ctx(), tab_id, response, viewer, pretty, needle);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{HttpError, TabLink, Workspace};
    use pulse_http::storage::Entry;

    #[test]
    fn closing_tabs_keeps_the_remaining_draft_and_a_unique_selection() {
        let mut workspace = Workspace::default();
        workspace.tabs[0].request.url = "http://localhost/first".into();
        workspace.new_tab();
        workspace.tabs[1].request.url = "http://localhost/second".into();
        workspace.new_tab();
        workspace.advance();
        assert!(workspace.tabs[workspace.current].is_dirty());

        workspace.close(0);
        assert_eq!(
            workspace.tabs[workspace.current].request.url,
            "http://localhost/second"
        );
        workspace.close(1);
        workspace.close(2);
        assert_eq!(workspace.tabs[workspace.current].id, 3);
        assert!(!workspace.tabs[workspace.current].is_dirty());
    }

    #[test]
    fn selecting_a_saved_request_reuses_its_tab_and_keeps_unsaved_edits() {
        let mut workspace = Workspace::default();
        for id in [7, 8] {
            workspace.new_tab();
            let tab = &mut workspace.tabs[workspace.current];
            tab.request.url = "http://localhost/saved".into();
            tab.saved = Some(TabLink {
                entry: Entry {
                    id,
                    collection: 1,
                    folder: None,
                    name: "Same name".into(),
                    revision: 1,
                },
                request: tab.request.clone(),
                protection: tab.protection,
            });
        }
        workspace.tabs[1].request.url = "http://localhost/unsaved".into();
        workspace.tabs[1].response = Some(Err(HttpError::Cancelled));

        assert!(workspace.select_saved_request(7));
        assert!(workspace.select_saved_request(7));
        assert_eq!(workspace.tabs.len(), 3);
        let tab = &workspace.tabs[workspace.current];
        assert_eq!(tab.id, 1);
        assert_eq!(tab.request.url, "http://localhost/unsaved");
        assert!(tab.is_dirty());
        assert!(matches!(tab.response, Some(Err(HttpError::Cancelled))));

        workspace.close(1);
        assert!(!workspace.select_saved_request(7));
        assert!(workspace.select_saved_request(8));
        assert_eq!(workspace.tabs[workspace.current].id, 2);
    }

    #[test]
    fn duplicate_keeps_the_request_but_has_a_new_identity_and_no_response() {
        let mut workspace = Workspace::default();
        workspace.tabs[0].request.url = "http://localhost/first".into();
        workspace.tabs[0].response = Some(Err(super::HttpError::Cancelled));
        workspace.duplicate(0);
        let tab = &workspace.tabs[workspace.current];
        assert_ne!(tab.id, 0);
        assert_eq!(tab.request.url, "http://localhost/first");
        assert!(tab.response.is_none() && tab.saved.is_none() && tab.is_dirty());
        workspace.close(0);
        assert_eq!(workspace.tabs[workspace.current].id, 1);
    }
}
