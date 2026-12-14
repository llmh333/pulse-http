use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use eframe::egui;
use pulse_http::body::{Body, PartValue};
use pulse_http::download::{DownloadTarget, save_body};
use pulse_http::http::{Error as HttpError, MAX_RESPONSE_RAM, Options, Request, Response};
use pulse_http::preferences::Preferences;
use pulse_http::template::Protection;
use tokio::sync::oneshot;

use crate::editor::UploadField;
use crate::runner::{Completed, Runner, SendRequest};
use crate::viewer::{Viewer, ViewerLimits};

mod curl_ui;
mod environment_ui;
mod history_ui;
mod library;
mod modals;
mod request_pane;
mod response_pane;
mod secret_worker;
mod tabs;
pub(crate) mod theme;
mod toolbar;
mod widgets;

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
    response_seq: u64,
    notice: Option<String>,
    response_headers: bool,
    pretty: Option<bool>,
    find: Option<String>,
    search_summary: Option<String>,
    search_jump: Option<usize>,
    copied_until: Option<Instant>,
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

    fn set_response(&mut self, response: Result<Completed, HttpError>) {
        self.response = Some(response);
        self.response_seq = self.response_seq.wrapping_add(1);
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
    applied_dark: bool,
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
    compact_response: bool,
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
        let preferences = Preferences::default();
        let applied_dark = preferences.dark;
        let palette = if applied_dark {
            theme::Palette::dark()
        } else {
            theme::Palette::light()
        };
        theme::apply_visuals(ctx, &palette);
        Self {
            workspace: Workspace::default(),
            library: LibraryPane::default(),
            collections: Library::new(ctx),
            environment: EnvironmentUi::default(),
            preferences,
            applied_dark,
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
            compact_response: false,
            curl: None,
        }
    }

    fn apply_theme(&mut self, ctx: &egui::Context) {
        let palette = if self.preferences.dark {
            theme::Palette::dark()
        } else {
            theme::Palette::light()
        };
        theme::apply_visuals(ctx, &palette);
        self.applied_dark = self.preferences.dark;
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
                    tab.set_response(Err(error));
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
        tab.copied_until = None;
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
                if !replaced && self.workspace.tabs[self.workspace.current].id == event.tab_id {
                    self.compact_response = true;
                }
                if !replaced
                    && let Some(tab) = self
                        .workspace
                        .tabs
                        .iter_mut()
                        .find(|tab| tab.id == event.tab_id)
                {
                    tab.set_response(event.result);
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
                    tab.set_response(Err(HttpError::Client));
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
        if pressed(egui::Key::L) {
            self.focus_url = true;
        }
        if self.workspace.tabs[self.workspace.current].find.is_some()
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            let tab = &mut self.workspace.tabs[self.workspace.current];
            if tab.find.take().is_some() {
                tab.search_summary = None;
                tab.search_jump = None;
            }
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

        let (palette, theme_animating) = theme::Palette::resolve(ui.ctx(), self.preferences.dark);
        if theme_animating || self.applied_dark != self.preferences.dark {
            theme::apply_visuals(ui.ctx(), &palette);
            if !theme_animating {
                self.applied_dark = self.preferences.dark;
            }
        }

        self.show_toolbar(ui, &palette);
        self.show_library(ui, &palette);
        self.show_tabs(ui, &palette);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(palette.bg_base)
                    .inner_margin(egui::Margin::symmetric(12, 8)),
            )
            .show(ui, |ui| {
                if self.focus_url {
                    self.compact_response = false;
                } else if self.focus_find {
                    self.compact_response = true;
                }
                if ui.available_height() < 410.0 || ui.available_width() < 430.0 {
                    let tab = &self.workspace.tabs[self.workspace.current];
                    let response_label = match &tab.response {
                        Some(Ok(result)) => format!("Response · {}", result.response.status),
                        Some(Err(_)) => String::from("Response · error"),
                        None => String::from("Response"),
                    };
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.compact_response, false, "Request");
                        ui.selectable_value(&mut self.compact_response, true, response_label);
                    });
                    ui.separator();
                    if self.compact_response {
                        self.show_response(ui, &palette);
                    } else {
                        self.show_editor(ui, &palette);
                    }
                    return;
                }
                let response_panel_height = (ui.available_height() * 0.46).max(132.0);
                egui::Panel::bottom("response-split")
                    .default_size(response_panel_height)
                    .size_range(132.0..=(ui.available_height() - 185.0).max(132.0))
                    .resizable(true)
                    .show_separator_line(true)
                    .frame(
                        egui::Frame::new()
                            .fill(palette.bg_base)
                            .inner_margin(egui::Margin {
                                left: 0,
                                right: 0,
                                top: 10,
                                bottom: 2,
                            }),
                    )
                    .show(ui, |ui| {
                        self.show_response(ui, &palette);
                        ui.take_available_space();
                    });
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::new()
                            .fill(palette.bg_base)
                            .inner_margin(egui::Margin {
                                left: 0,
                                right: 0,
                                top: 2,
                                bottom: 8,
                            }),
                    )
                    .show(ui, |ui| self.show_editor(ui, &palette));
            });

        self.show_confirm_modals(ui.ctx(), &palette);
        self.show_collection_dialog(ui.ctx(), &palette);
        self.show_environment_dialog(ui.ctx(), &palette);
        self.show_curl_dialog(ui.ctx(), &palette);
        self.sync_preferences(ui.ctx());
        self.flush_history();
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
