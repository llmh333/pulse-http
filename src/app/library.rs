use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError, channel, sync_channel};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, CornerRadius, Frame, Id, Margin, Pos2, Rect, RichText, Stroke, Ui, emath::easing,
};
use pulse_http::http::Request;
use pulse_http::http::Verb;
use pulse_http::preferences::Preferences;
use pulse_http::secrets::Stored;
use pulse_http::storage::{
    Database, Entry, Environment, Error, Folder, HistoryItem, Listing, NewHistory, PortableBackup,
    SecretRef, VariableValue, xdg_dir,
};
use pulse_http::template::{Protection, Template, hydrate, secret_bundle, sensitive_url};

use super::modals::styled_modal;
use super::theme::Palette;
use super::widgets::{self, BannerKind, SegmentOption};
use super::{App, LibraryPane, history_ui, secret_worker::SecretWorker};

#[derive(Default)]
pub(super) struct Library {
    worker: Option<Worker>,
    listing: Listing,
    pub(super) environments: Vec<Environment>,
    history: Vec<HistoryItem>,
    queued_history: Vec<NewHistory>,
    pub(super) vault: Option<SecretWorker>,
    secret_result: Option<Receiver<SecretEvent>>,
    uncommitted_secret: Option<String>,
    pending: Option<Option<SavedDraft>>,
    dialog: Option<Dialog>,
    focus_name: bool,
    files: Option<Receiver<Option<Command>>>,
    pub(super) notice: Option<String>,
    ready: bool,
    visible: Vec<Visible>,
    depths: Vec<usize>,
    collapsed_collections: HashSet<i64>,
    collapsed_folders: HashSet<i64>,
    old_filter: String,
    list_changed: bool,
    last_preferences: Option<Preferences>,
    pending_preferences: Option<(Instant, Preferences)>,
}

struct Worker {
    input: SyncSender<Command>,
    events: Receiver<Result<Event, Error>>,
}

pub(super) enum Command {
    Add(String),
    Rename(i64, String),
    DeleteCollection(i64),
    AddFolder(i64, Option<i64>, String),
    RenameFolder(i64, String),
    DeleteFolder(i64),
    Open(i64),
    Save(
        Option<Entry>,
        i64,
        Option<i64>,
        String,
        Box<Template>,
        Option<SecretRef>,
    ),
    MoveRequest(Entry, Option<i64>),
    Duplicate(i64),
    DeleteRequest(i64),
    Export(i64, PathBuf),
    ReadBackup(PathBuf),
    Restore(PortableBackup, String),
    SavePreferences(Preferences),
    RecordHistory(Vec<NewHistory>, usize),
    Environment(Option<i64>, String),
    DeleteEnvironment(i64),
    Variable(i64, String, VariableValue, bool),
    DeleteVariable(i64, String),
}

enum Event {
    Updated(
        Result<(Listing, Vec<Environment>), Error>,
        Option<Entry>,
        Vec<String>,
    ),
    Opened(Entry, Template, Option<String>),
    Exported,
    Backup(PortableBackup),
    PreferencesLoaded(Preferences),
    PreferencesSaved(Vec<HistoryItem>),
    History(Vec<HistoryItem>),
}

enum SecretEvent {
    Write(Box<Command>, Option<SavedDraft>, Option<Stored>),
    Open(Entry, Template, Option<String>),
    Failed,
}

pub(super) struct SavedDraft {
    id: u64,
    request: Request,
    protection: Protection,
}

pub(super) struct TabLink {
    pub(super) entry: Entry,
    pub(super) request: Request,
    pub(super) protection: Protection,
}

enum Dialog {
    Collection(Option<i64>, String),
    Folder(i64, Option<i64>, Option<i64>, String),
    Save {
        id: u64,
        name: String,
        collection: i64,
        folder: Option<i64>,
        protection: Protection,
        locked_url: bool,
    },
    DeleteCollection(i64, String),
    DeleteFolder(i64, String),
    DeleteRequest(i64, String),
    MoveRequest(Entry, Option<i64>),
    Restore(PortableBackup, String),
}

#[derive(Debug, PartialEq, Eq)]
enum Visible {
    Collection(usize),
    Folder(usize),
    Request(usize),
}

impl Worker {
    fn start(ctx: egui::Context) -> std::io::Result<Self> {
        let (input, commands) = sync_channel(4);
        let (events, output) = channel();
        std::thread::Builder::new()
            .name("pulse-http-sqlite".into())
            .spawn(move || {
                let preferences = Preferences::load();
                let history_limit = preferences
                    .as_ref()
                    .map_or(100, |prefs| prefs.history_limit);
                if events
                    .send(preferences.map(Event::PreferencesLoaded))
                    .is_err()
                {
                    return;
                }
                ctx.request_repaint();
                let connected = xdg_dir("XDG_DATA_HOME", ".local/share")
                    .and_then(|dir| Database::open(&dir.join("pulse.sqlite3")));
                let mut db = match connected {
                    Ok(db) => db,
                    Err(error) => {
                        let _ = events.send(Err(error));
                        ctx.request_repaint();
                        return;
                    }
                };
                if events.send(Ok(snapshot(&db, None))).is_err() {
                    return;
                }
                if events
                    .send(db.history(history_limit).map(Event::History))
                    .is_err()
                {
                    return;
                }
                ctx.request_repaint();
                while let Ok(command) = commands.recv() {
                    if events.send(execute(&mut db, command)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })?;
        Ok(Self {
            input,
            events: output,
        })
    }
}

fn execute(db: &mut Database, command: Command) -> Result<Event, Error> {
    let saved = match command {
        Command::Add(name) => {
            db.add_collection(&name)?;
            None
        }
        Command::Rename(id, name) => {
            db.rename_collection(id, &name)?;
            None
        }
        Command::DeleteCollection(id) => {
            db.delete_collection(id)?;
            None
        }
        Command::AddFolder(collection, parent, name) => {
            db.add_folder(collection, parent, &name)?;
            None
        }
        Command::RenameFolder(id, name) => {
            db.rename_folder(id, &name)?;
            None
        }
        Command::DeleteFolder(id) => {
            db.delete_folder(id)?;
            None
        }
        Command::DeleteRequest(id) => {
            db.delete_request(id)?;
            None
        }
        Command::Duplicate(id) => {
            db.duplicate_request(id)?;
            None
        }
        Command::Open(id) => {
            let (entry, template) = db.request(id)?;
            return Ok(Event::Opened(
                entry,
                template,
                db.request_secret(id)?.map(|reference| reference.id),
            ));
        }
        Command::Save(original, collection, folder, name, template, secret) => {
            Some(db.save_with_secret(
                original.as_ref(),
                collection,
                folder,
                &name,
                *template,
                secret,
            )?)
        }
        Command::MoveRequest(entry, folder) => {
            db.move_request(&entry, folder)?;
            None
        }
        Command::Export(id, path) => {
            db.export(id, &path)?;
            return Ok(Event::Exported);
        }
        Command::ReadBackup(path) => return PortableBackup::read(&path).map(Event::Backup),
        Command::Restore(backup, collection) => {
            db.restore(backup, &collection)?;
            None
        }
        Command::SavePreferences(settings) => {
            settings.save()?;
            db.add_history(Vec::new(), settings.history_limit)?;
            return db
                .history(settings.history_limit)
                .map(Event::PreferencesSaved);
        }
        Command::RecordHistory(records, limit) => {
            db.add_history(records, limit)?;
            return db.history(limit).map(Event::History);
        }
        Command::Environment(id, name) => {
            db.save_environment(id, &name)?;
            None
        }
        Command::DeleteEnvironment(id) => {
            db.delete_environment(id)?;
            None
        }
        Command::Variable(id, key, value, persistent) => {
            db.save_variable(id, &key, value, persistent)?;
            None
        }
        Command::DeleteVariable(id, key) => {
            db.delete_variable(id, &key)?;
            None
        }
    };
    Ok(snapshot(db, saved))
}

fn snapshot(db: &Database, saved: Option<Entry>) -> Event {
    let state = db.list().and_then(|listing| {
        db.environments()
            .map(|environments| (listing, environments))
    });
    let orphans = db.prune_secrets().unwrap_or_default();
    Event::Updated(state, saved, orphans)
}

impl Library {
    pub(super) fn new(ctx: &egui::Context) -> Self {
        let worker = Worker::start(ctx.clone()).ok();
        let notice = worker
            .is_none()
            .then(|| "Could not start the collections worker.".into());
        Self {
            worker,
            vault: SecretWorker::start(ctx),
            notice,
            ..Self::default()
        }
    }

    pub(super) fn dispatch(&mut self, command: Command, save: Option<SavedDraft>) {
        if !self.ready || self.pending.is_some() || self.secret_result.is_some() {
            return;
        }
        if let Some(worker) = &self.worker
            && worker.input.try_send(command).is_ok()
        {
            self.notice = None;
            self.pending = Some(save);
        } else {
            self.notice = Some("Local storage is not available.".into());
        }
    }

    pub(super) fn available(&self) -> bool {
        self.ready && self.pending.is_none() && self.secret_result.is_none()
    }

    pub(super) fn store_variable(&mut self, environment: i64, key: String, value: String) {
        if !self.available() {
            return;
        }
        self.secret_result = self.vault.as_ref().and_then(|vault| {
            vault.call(move |vault| match vault.put(value) {
                Ok(stored) => SecretEvent::Write(
                    Box::new(Command::Variable(
                        environment,
                        key,
                        VariableValue::Secret(stored.id.clone()),
                        stored.persistent,
                    )),
                    None,
                    Some(stored),
                ),
                Err(_) => SecretEvent::Failed,
            })
        });
        if self.secret_result.is_none() {
            self.notice = Some("The credential worker is not available.".into());
        }
    }

    fn save_draft(
        &mut self,
        original: Option<Entry>,
        collection: i64,
        folder: Option<i64>,
        name: String,
        draft: SavedDraft,
    ) {
        if !self.available() {
            return;
        }
        self.secret_result = self.vault.as_ref().and_then(|vault| {
            vault.call(move |vault| {
                let template = Template::review(&draft.request, draft.protection);
                let stored = match secret_bundle(&draft.request, draft.protection) {
                    Ok(Some(value)) => match vault.put(value) {
                        Ok(value) => Some(value),
                        Err(_) => return SecretEvent::Failed,
                    },
                    Ok(None) => None,
                    Err(_) => return SecretEvent::Failed,
                };
                let command = Command::Save(
                    original,
                    collection,
                    folder,
                    name,
                    Box::new(template),
                    stored.as_ref().map(|value| SecretRef {
                        id: value.id.clone(),
                        persistent: value.persistent,
                    }),
                );
                SecretEvent::Write(Box::new(command), Some(draft), stored)
            })
        });
        if self.secret_result.is_none() {
            self.notice = Some("The credential worker is not available.".into());
        }
    }

    fn pick(&mut self, ctx: &egui::Context, collection: Option<i64>) {
        if self.files.is_some() || self.pending.is_some() {
            return;
        }
        let (send, receive) = channel();
        let ctx = ctx.clone();
        let started = std::thread::Builder::new()
            .name("pulse-http-collection-file".into())
            .spawn(move || {
                let command = if let Some(id) = collection {
                    rfd::FileDialog::new()
                        .set_title("Back up collection")
                        .set_file_name("collection.json")
                        .add_filter("Pulse HTTP collection", &["json"])
                        .save_file()
                        .map(|path| Command::Export(id, path))
                } else {
                    rfd::FileDialog::new()
                        .set_title("Restore collection")
                        .add_filter("Pulse HTTP collection", &["json"])
                        .pick_file()
                        .map(Command::ReadBackup)
                };
                let _ = send.send(command);
                ctx.request_repaint();
            });
        if started.is_ok() {
            self.files = Some(receive);
        }
    }

    fn filter(&mut self, input: &str) {
        if !self.list_changed && self.old_filter == input {
            return;
        }
        self.old_filter = input.to_owned();
        self.list_changed = false;
        let needle = input.trim().to_lowercase();
        self.visible.clear();
        self.depths.clear();
        for (index, collection) in self.listing.collections.iter().enumerate() {
            let collection_match =
                needle.is_empty() || collection.name.to_lowercase().contains(&needle);
            let requests = &self.listing.requests;
            let start = requests.partition_point(|entry| entry.collection < collection.id);
            let end = requests.partition_point(|entry| entry.collection <= collection.id);
            let requests = &requests[start..end];
            let folders = &self.listing.folders;
            let folder_start = folders.partition_point(|folder| folder.collection < collection.id);
            let collection_row = self.visible.len();
            self.visible.push(Visible::Collection(index));
            self.depths.push(0);
            if needle.is_empty() && self.collapsed_collections.contains(&collection.id) {
                continue;
            }
            for (position, _) in folders
                .iter()
                .enumerate()
                .skip(folder_start)
                .take_while(|(_, folder)| folder.collection == collection.id)
                .filter(|(_, folder)| folder.parent.is_none())
            {
                Self::append_folder(
                    folders,
                    &self.collapsed_folders,
                    &mut self.visible,
                    &mut self.depths,
                    position,
                    1,
                    &needle,
                    collection_match,
                    requests,
                    start,
                );
            }
            for (position, entry) in requests
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.folder.is_none())
            {
                if collection_match || entry.name.to_lowercase().contains(&needle) {
                    self.visible.push(Visible::Request(start + position));
                    self.depths.push(1);
                }
            }
            if !collection_match && self.visible.len() == collection_row + 1 {
                self.visible.pop();
                self.depths.pop();
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn append_folder(
        folders: &[Folder],
        collapsed: &HashSet<i64>,
        visible: &mut Vec<Visible>,
        depths: &mut Vec<usize>,
        position: usize,
        depth: usize,
        needle: &str,
        ancestor_match: bool,
        requests: &[Entry],
        start: usize,
    ) {
        let folder = &folders[position];
        let id = folder.id;
        let collection = folder.collection;
        let matched = ancestor_match || folder.name.to_lowercase().contains(needle);
        let row = visible.len();
        visible.push(Visible::Folder(position));
        depths.push(depth);
        if !needle.is_empty() || !collapsed.contains(&id) {
            let children: Vec<_> = folders
                .iter()
                .enumerate()
                .filter(|(_, item)| item.collection == collection && item.parent == Some(id))
                .map(|(index, _)| index)
                .collect();
            for child in children {
                Self::append_folder(
                    folders,
                    collapsed,
                    visible,
                    depths,
                    child,
                    depth + 1,
                    needle,
                    matched,
                    requests,
                    start,
                );
            }
            for (index, entry) in requests
                .iter()
                .enumerate()
                .filter(|(_, entry)| entry.folder == Some(id))
            {
                if matched || entry.name.to_lowercase().contains(needle) {
                    visible.push(Visible::Request(start + index));
                    depths.push(depth + 1);
                }
            }
        }
        if !matched && visible.len() == row + 1 {
            visible.pop();
            depths.pop();
        }
    }
}

impl App {
    pub(super) fn sync_preferences(&mut self, ctx: &egui::Context) {
        let library = &mut self.collections;
        let Some(last) = library.last_preferences.as_ref() else {
            return;
        };
        if *last == self.preferences {
            library.pending_preferences = None;
            return;
        }
        if library
            .pending_preferences
            .as_ref()
            .is_none_or(|(_, current)| *current != self.preferences)
        {
            library.pending_preferences = Some((
                Instant::now() + Duration::from_millis(350),
                self.preferences.clone(),
            ));
        }
        if let Some((due, _)) = &library.pending_preferences {
            let remaining = due.saturating_duration_since(Instant::now());
            if !remaining.is_zero() {
                ctx.request_repaint_after(remaining);
                return;
            }
        }
        if library.available()
            && let Some((_, settings)) = library.pending_preferences.take()
        {
            library.last_preferences = Some(settings.clone());
            library.dispatch(Command::SavePreferences(settings), None);
        }
    }

    pub(super) fn collection_dialog_open(&self) -> bool {
        self.collections.dialog.is_some()
    }

    pub(super) fn begin_save(&mut self) {
        if !self.collections.available() {
            return;
        }
        let tab = &self.workspace.tabs[self.workspace.current];
        let saved = tab.saved.as_ref().map(|value| &value.entry);
        let locked_url = sensitive_url(&tab.request.url);
        self.collections.focus_name = true;
        self.collections.dialog = Some(match self.collections.listing.collections.first() {
            Some(first) => Dialog::Save {
                id: tab.id,
                name: saved.map_or_else(String::new, |entry| entry.name.clone()),
                collection: saved.map_or(first.id, |entry| entry.collection),
                folder: saved.and_then(|entry| entry.folder),
                protection: Protection {
                    url: tab.protection.url || locked_url,
                    body: tab.protection.body,
                },
                locked_url,
            },
            None => Dialog::Collection(None, String::new()),
        });
    }

    fn open_request(&mut self, id: i64) {
        if self.workspace.select_saved_request(id) {
            self.focus_url = true;
        } else {
            self.collections.dispatch(Command::Open(id), None);
        }
    }

    fn open_saved(
        &mut self,
        entry: Entry,
        template: Template,
        packed: Option<String>,
        expected: bool,
    ) {
        self.focus_url = true;
        if self.workspace.select_saved_request(entry.id) {
            return;
        }
        let (mut request, protection) = template.restore();
        let missing = match packed {
            Some(value) => hydrate(&mut request, protection, &value).is_err(),
            None => expected,
        };
        self.workspace.new_tab();
        let tab = &mut self.workspace.tabs[self.workspace.current];
        tab.request = request.clone();
        tab.protection = protection;
        tab.inferred_sensitive_url = sensitive_url(&tab.request.url);
        tab.saved = Some(TabLink {
            entry,
            request,
            protection,
        });
        if missing {
            tab.notice =
                Some("The saved credential is unavailable. Enter it again to continue.".into());
        }
    }

    fn receive_secrets(&mut self) {
        let Some(result) = self
            .collections
            .secret_result
            .as_ref()
            .map(Receiver::try_recv)
        else {
            return;
        };
        let result = match result {
            Ok(event) => event,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => SecretEvent::Failed,
        };
        self.collections.secret_result = None;
        match result {
            SecretEvent::Write(command, draft, stored) => {
                self.collections.dispatch(*command, draft);
                if let Some(stored) = stored {
                    if self.collections.pending.is_some() {
                        self.collections.uncommitted_secret = Some(stored.id);
                        if !stored.persistent {
                            self.collections.notice = Some("Secret Service is unavailable. Credentials are kept for this session only.".into());
                        }
                    } else if let Some(vault) = &self.collections.vault {
                        vault.discard(vec![stored.id]);
                    }
                }
            }
            SecretEvent::Open(entry, template, packed) => {
                self.open_saved(entry, template, packed, true)
            }
            SecretEvent::Failed => {
                self.collections.notice = Some("The protected values could not be prepared.".into())
            }
        }
    }

    pub(super) fn receive_library(&mut self, ctx: &egui::Context) {
        self.receive_secrets();
        if self.collections.available()
            && let Some(receiver) = self.collections.files.as_ref()
        {
            match receiver.try_recv() {
                Ok(command) => {
                    self.collections.files = None;
                    if let Some(command) = command {
                        self.collections.dispatch(command, None);
                    }
                }
                Err(TryRecvError::Disconnected) => self.collections.files = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        while let Some(result) = self
            .collections
            .worker
            .as_ref()
            .map(|worker| worker.events.try_recv())
        {
            match result {
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.collections.worker = None;
                    self.collections.ready = false;
                    self.collections.pending = None;
                    if self.collections.notice.is_none() {
                        self.collections.notice = Some("Local storage is not available.".into());
                    }
                }
                Ok(result) => {
                    let save = self.collections.pending.take().flatten();
                    match result {
                        Err(error) => {
                            if let Some(id) = self.collections.uncommitted_secret.take()
                                && let Some(vault) = &self.collections.vault
                            {
                                vault.discard(vec![id]);
                            }
                            self.collections.notice = Some(error.to_string());
                        }
                        Ok(Event::Updated(state, entry, orphans)) => {
                            self.collections.uncommitted_secret = None;
                            if let Some(vault) = &self.collections.vault {
                                vault.discard(orphans);
                            }
                            if let (Some(save), Some(entry)) = (save, entry)
                                && let Some(tab) =
                                    self.workspace.tabs.iter_mut().find(|tab| tab.id == save.id)
                            {
                                tab.saved = Some(TabLink {
                                    entry,
                                    request: save.request,
                                    protection: save.protection,
                                });
                            }
                            let (listing, environments) = match state {
                                Ok(listing) => listing,
                                Err(error) => {
                                    self.collections.notice = Some(error.to_string());
                                    continue;
                                }
                            };
                            self.collections.ready = true;
                            self.collections.listing = listing;
                            self.collections.environments = environments;
                            self.collections.list_changed = true;
                            if self.preferences.active_environment.is_some_and(|id| {
                                !self
                                    .collections
                                    .environments
                                    .iter()
                                    .any(|environment| environment.id == id)
                            }) {
                                self.preferences.active_environment = None;
                            }
                            for tab in &mut self.workspace.tabs {
                                if let Some(link) = &mut tab.saved {
                                    match self
                                        .collections
                                        .listing
                                        .requests
                                        .iter()
                                        .find(|entry| entry.id == link.entry.id)
                                    {
                                        Some(entry) if entry.revision == link.entry.revision => {
                                            link.entry.folder = entry.folder;
                                        }
                                        Some(_) => {}
                                        None => tab.saved = None,
                                    }
                                }
                            }
                        }
                        Ok(Event::Opened(entry, template, secret)) => {
                            if let Some(id) = secret {
                                if let Some(vault) = &self.collections.vault {
                                    let fallback = (entry.clone(), template.clone());
                                    self.collections.secret_result = vault.call(move |vault| {
                                        SecretEvent::Open(entry, template, vault.get(&id))
                                    });
                                    if self.collections.secret_result.is_none() {
                                        self.open_saved(fallback.0, fallback.1, None, true);
                                    }
                                } else {
                                    self.open_saved(entry, template, None, true);
                                }
                            } else {
                                self.open_saved(entry, template, None, false);
                            }
                        }
                        Ok(Event::Exported) => {
                            self.collections.notice = Some("Collection backup saved.".into())
                        }
                        Ok(Event::PreferencesLoaded(settings)) => {
                            self.collections.last_preferences = Some(settings.clone());
                            if self.preferences == Preferences::default() {
                                self.preferences = settings;
                                self.apply_theme(ctx);
                            }
                        }
                        Ok(Event::PreferencesSaved(history) | Event::History(history)) => {
                            self.collections.history = history;
                        }
                        Ok(Event::Backup(backup)) => {
                            let name = backup.collection.clone();
                            self.collections.dialog = Some(Dialog::Restore(backup, name));
                            self.collections.focus_name = true;
                        }
                    }
                }
            }
        }
    }

    pub(super) fn record_history(&mut self, record: NewHistory) {
        let keep = self.preferences.history_limit;
        if keep == 0 {
            return;
        }
        self.collections.queued_history.push(record);
        let records = &mut self.collections.queued_history;
        if records.len() > keep {
            records.drain(..records.len() - keep);
        }
    }

    pub(super) fn flush_history(&mut self) {
        let limit = self.preferences.history_limit;
        let library = &mut self.collections;
        if limit == 0 {
            library.queued_history.clear();
        } else if library.available() && !library.queued_history.is_empty() {
            let records = std::mem::take(&mut library.queued_history);
            library.dispatch(Command::RecordHistory(records, limit), None);
        }
    }

    pub(super) fn show_library(&mut self, ui: &mut egui::Ui, palette: &Palette) {
        let mut expanded = self.preferences.sidebar_open;
        let max_width = (ui.available_width() * 0.36).clamp(190.0, 360.0);
        egui::Panel::left("library")
            .size_range(190.0..=max_width)
            .default_size(300.0)
            .resizable(true)
            .drag_to_open(true)
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(palette.bg_panel)
                    .inner_margin(Margin::symmetric(10, 10))
                    .stroke(Stroke::new(1.0, palette.border_subtle)),
            )
            .show_collapsible(ui, &mut expanded, |ui| {
                let pane_options = [
                    SegmentOption::new(LibraryPane::Collections, "Collections"),
                    SegmentOption::new(LibraryPane::History, "History"),
                ];
                widgets::segmented_tabs(
                    ui,
                    Id::unique("library-pane-tabs"),
                    &pane_options,
                    &mut self.library,
                    palette,
                );
                ui.add_space(8.0);
                let focus = std::mem::take(&mut self.focus_search);
                widgets::search_field(
                    ui,
                    Id::unique("library-search-field"),
                    &mut self.filter,
                    "Find a request",
                    focus,
                    palette,
                );
                ui.add_space(10.0);
                self.show_collection_library(ui, palette);
            });
        self.preferences.sidebar_open = expanded;
    }

    fn show_history(&mut self, ui: &mut Ui, palette: &Palette) {
        Frame::new()
            .fill(palette.bg_surface)
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Keep")
                            .size(12.0)
                            .color(palette.text_secondary),
                    );
                    ui.add(
                        egui::DragValue::new(&mut self.preferences.history_limit).range(0..=1000),
                    );
                    ui.label(
                        RichText::new("requests")
                            .size(12.0)
                            .color(palette.text_secondary),
                    )
                    .on_hover_text("Set to zero to turn off and clear history.");
                });
            });
        ui.add_space(6.0);
        if self.preferences.history_limit == 0 {
            widgets::empty_state(
                ui,
                "History is off",
                "Increase the limit above to record sent requests.",
                palette,
            );
            return;
        }
        let selected = history_ui::show(ui, &self.collections.history, &self.filter, palette);
        if let Some(item) = selected.and_then(|index| self.collections.history.get(index)) {
            if let Some(id) = item.request_id
                && self
                    .collections
                    .listing
                    .requests
                    .iter()
                    .any(|entry| entry.id == id)
            {
                self.open_request(id);
            } else {
                history_ui::open_origin(&mut self.workspace, item);
                self.focus_url = true;
            }
        }
    }

    pub(super) fn show_collection_library(&mut self, ui: &mut Ui, palette: &Palette) {
        if self.library == LibraryPane::History {
            self.show_history(ui, palette);
            return;
        }
        let active_saved_id = self.workspace.tabs[self.workspace.current]
            .saved
            .as_ref()
            .map(|link| link.entry.id);
        let library = &mut self.collections;
        let available = library.available() && library.files.is_none();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    available,
                    egui::Button::new(
                        RichText::new("+ Collection")
                            .size(12.0)
                            .color(palette.accent),
                    )
                    .fill(palette.accent_soft.gamma_multiply(0.65))
                    .stroke(Stroke::new(1.0, palette.accent.gamma_multiply(0.35)))
                    .corner_radius(CornerRadius::same(6)),
                )
                .clicked()
            {
                library.dialog = Some(Dialog::Collection(None, String::new()));
                library.focus_name = true;
            }
            if ui
                .add_enabled(
                    available,
                    egui::Button::new(
                        RichText::new("Restore…")
                            .size(12.0)
                            .color(palette.text_secondary),
                    )
                    .fill(palette.bg_surface)
                    .corner_radius(CornerRadius::same(6)),
                )
                .clicked()
            {
                library.pick(ui.ctx(), None);
            }
        });
        if let Some(notice) = &library.notice {
            ui.add_space(4.0);
            widgets::banner(
                ui,
                Id::unique(("lib-notice", notice.as_str())),
                BannerKind::Info,
                notice,
                palette,
            );
        } else if library.pending.is_some() || library.secret_result.is_some() {
            ui.add_space(4.0);
            widgets::pulse_loader(ui, "Working…", palette);
        }
        ui.add_space(4.0);
        library.filter(&self.filter);
        if library.ready && library.visible.is_empty() {
            widgets::empty_state(
                ui,
                if self.filter.is_empty() {
                    "No saved requests"
                } else {
                    "No matching requests"
                },
                if self.filter.is_empty() {
                    "Create a collection or save a request with Ctrl+S."
                } else {
                    "Try a different search term."
                },
                palette,
            );
        }
        let mut command = None;
        let mut open = None;
        let mut dialog = None;
        let mut export = None;
        let mut toggle_collection = None;
        let mut toggle_folder = None;
        let height = ui.spacing().interact_size.y;
        let previous_spacing = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 2.0;
        egui::ScrollArea::vertical().show_rows(ui, height, library.visible.len(), |ui, range| {
            for index in range {
                match library.visible[index] {
                    Visible::Collection(position) => {
                        let item = &library.listing.collections[position];
                        let hovered = ui.rect_contains_pointer(Rect::from_min_size(
                            ui.next_widget_position(),
                            egui::vec2(ui.available_width(), height),
                        ));
                        let expanded = !library.collapsed_collections.contains(&item.id)
                            || !self.filter.trim().is_empty();
                        ui.push_id(("collection", item.id), |ui| {
                            Frame::new()
                                .inner_margin(Margin::symmetric(6, 0))
                                .show(ui, |ui| {
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(ui.available_width(), height),
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.scope(|ui| {
                                                if !hovered && !egui::Popup::is_any_open(ui.ctx()) {
                                                    ui.set_invisible();
                                                }
                                                ui.add_enabled_ui(available, |ui| {
                                                    ui.menu_button("⋯", |ui| {
                                                        if ui.button("New folder…").clicked() {
                                                            dialog = Some(Dialog::Folder(
                                                                item.id,
                                                                None,
                                                                None,
                                                                String::new(),
                                                            ));
                                                            ui.close();
                                                        }
                                                        if ui.button("Rename").clicked() {
                                                            dialog = Some(Dialog::Collection(
                                                                Some(item.id),
                                                                item.name.clone(),
                                                            ));
                                                            ui.close();
                                                        }
                                                        if ui.button("Back up…").clicked() {
                                                            export = Some(item.id);
                                                            ui.close();
                                                        }
                                                        if ui.button("Delete…").clicked() {
                                                            dialog =
                                                                Some(Dialog::DeleteCollection(
                                                                    item.id,
                                                                    item.name.clone(),
                                                                ));
                                                            ui.close();
                                                        }
                                                    })
                                                    .response
                                                    .on_hover_text("Collection actions");
                                                });
                                            });
                                            ui.with_layout(
                                                egui::Layout::left_to_right(egui::Align::Center),
                                                |ui| {
                                                    ui.spacing_mut().item_spacing.x = 4.0;
                                                    if ui
                                                        .add_enabled_ui(
                                                            self.filter.trim().is_empty(),
                                                            |ui| {
                                                                widgets::chevron_icon(
                                                                    ui,
                                                                    Id::unique((
                                                                        "collection-chev",
                                                                        item.id,
                                                                    )),
                                                                    expanded,
                                                                    palette.text_secondary,
                                                                )
                                                            },
                                                        )
                                                        .inner
                                                        .on_hover_text(if expanded {
                                                            "Collapse collection"
                                                        } else {
                                                            "Expand collection"
                                                        })
                                                        .clicked()
                                                    {
                                                        toggle_collection = Some(item.id);
                                                    }
                                                    if ui
                                                        .add_enabled(
                                                            self.filter.trim().is_empty(),
                                                            egui::Button::new(
                                                                RichText::new(&item.name)
                                                                    .size(12.5)
                                                                    .color(palette.text_primary)
                                                                    .strong(),
                                                            )
                                                            .frame(false)
                                                            .truncate(),
                                                        )
                                                        .on_hover_text(&item.name)
                                                        .clicked()
                                                    {
                                                        toggle_collection = Some(item.id);
                                                    }
                                                },
                                            );
                                        },
                                    );
                                });
                        });
                    }
                    Visible::Folder(position) => {
                        let item = &library.listing.folders[position];
                        let hovered = ui.rect_contains_pointer(Rect::from_min_size(
                            ui.next_widget_position(),
                            egui::vec2(ui.available_width(), height),
                        ));
                        let collapsed = library.collapsed_folders.contains(&item.id);
                        let expanded = !collapsed || !self.filter.trim().is_empty();
                        ui.push_id(("folder", item.id), |ui| {
                            let row = ui.horizontal(|ui| {
                                ui.add_space(22.0 + (library.depths[index] - 1) as f32 * 16.0);
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.scope(|ui| {
                                            if !hovered && !egui::Popup::is_any_open(ui.ctx()) {
                                                ui.set_invisible();
                                            }
                                            ui.add_enabled_ui(available, |ui| {
                                                ui.menu_button("⋯", |ui| {
                                                    if ui.button("New subfolder…").clicked() {
                                                        dialog = Some(Dialog::Folder(
                                                            item.collection,
                                                            Some(item.id),
                                                            None,
                                                            String::new(),
                                                        ));
                                                        ui.close();
                                                    }
                                                    if ui.button("Rename folder…").clicked() {
                                                        dialog = Some(Dialog::Folder(
                                                            item.collection,
                                                            item.parent,
                                                            Some(item.id),
                                                            item.name.clone(),
                                                        ));
                                                        ui.close();
                                                    }
                                                    if ui.button("Delete folder…").clicked() {
                                                        dialog = Some(Dialog::DeleteFolder(
                                                            item.id,
                                                            item.name.clone(),
                                                        ));
                                                        ui.close();
                                                    }
                                                })
                                                .response
                                                .on_hover_text("Folder actions");
                                            });
                                        });
                                        ui.with_layout(
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                if ui
                                                    .add_enabled_ui(
                                                        self.filter.trim().is_empty(),
                                                        |ui| {
                                                            widgets::chevron_icon(
                                                                ui,
                                                                Id::unique((
                                                                    "folder-chev",
                                                                    item.id,
                                                                )),
                                                                expanded,
                                                                palette.text_secondary,
                                                            )
                                                        },
                                                    )
                                                    .inner
                                                    .on_hover_text(if expanded {
                                                        "Collapse folder"
                                                    } else {
                                                        "Expand folder"
                                                    })
                                                    .clicked()
                                                {
                                                    toggle_folder = Some(item.id);
                                                }
                                                widgets::folder_icon(ui, palette.text_secondary);
                                                let label = egui::Button::new(
                                                    RichText::new(&item.name)
                                                        .size(12.5)
                                                        .color(palette.text_secondary)
                                                        .strong(),
                                                )
                                                .frame(false)
                                                .truncate();
                                                if ui
                                                    .add_enabled(
                                                        self.filter.trim().is_empty(),
                                                        label,
                                                    )
                                                    .on_hover_text(&item.name)
                                                    .clicked()
                                                {
                                                    toggle_folder = Some(item.id);
                                                }
                                            },
                                        );
                                    },
                                );
                            });
                            tree_guides(
                                ui,
                                row.response.rect,
                                library.depths[index],
                                palette.border_subtle,
                            );
                        });
                    }
                    Visible::Request(position) => {
                        let item = &library.listing.requests[position];
                        let is_selected = active_saved_id == Some(item.id);
                        let row_id = ui.make_persistent_id(("req-row", item.id));
                        let prev_rect = ui
                            .ctx()
                            .memory(|mem| mem.data.get_temp::<Rect>(row_id))
                            .unwrap_or(Rect::NOTHING);
                        let hovered = ui.rect_contains_pointer(prev_rect);
                        let fill = widgets::row_hover_fill(
                            ui,
                            row_id.with("bg"),
                            hovered,
                            is_selected,
                            palette,
                        );
                        ui.push_id(("request", item.id), |ui| {
                            let row_frame = Frame::new()
                                .fill(fill)
                                .corner_radius(CornerRadius::same(5))
                                .inner_margin(Margin::symmetric(4, 0))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.add_space(
                                            34.0 + (library.depths[index] - 1) as f32 * 16.0,
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.scope(|ui| {
                                                    if !hovered
                                                        && !egui::Popup::is_any_open(ui.ctx())
                                                    {
                                                        ui.set_invisible();
                                                    }
                                                    ui.add_enabled_ui(available, |ui| {
                                                        ui.menu_button("⋯", |ui| {
                                                            request_actions(
                                                                ui,
                                                                item,
                                                                &library.listing.folders,
                                                                &mut command,
                                                                &mut dialog,
                                                            );
                                                        })
                                                        .response
                                                        .on_hover_text("Request actions");
                                                    });
                                                });
                                                ui.with_layout(
                                                    egui::Layout::left_to_right(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
                                                        if let Some(method) =
                                                            library.listing.methods.get(&item.id)
                                                        {
                                                            let color = Verb::ALL
                                                                .into_iter()
                                                                .find(|verb| verb.label() == method)
                                                                .map_or(
                                                                    palette.text_secondary,
                                                                    |verb| {
                                                                        palette.verb_colors(verb).1
                                                                    },
                                                                );
                                                            ui.label(
                                                                RichText::new(method)
                                                                    .size(10.5)
                                                                    .strong()
                                                                    .color(color),
                                                            );
                                                        }
                                                        let label = egui::Button::new(
                                                            RichText::new(&item.name)
                                                                .size(12.5)
                                                                .color(if is_selected {
                                                                    palette.accent
                                                                } else {
                                                                    palette.text_primary
                                                                }),
                                                        )
                                                        .frame(false)
                                                        .truncate();
                                                        let row = ui
                                                            .add_enabled(available, label)
                                                            .on_hover_text(&item.name);
                                                        if row.clicked() {
                                                            open = Some(item.id);
                                                        }
                                                        row.context_menu(|ui| {
                                                            request_actions(
                                                                ui,
                                                                item,
                                                                &library.listing.folders,
                                                                &mut command,
                                                                &mut dialog,
                                                            );
                                                        });
                                                    },
                                                );
                                            },
                                        );
                                    });
                                });
                            let rect = row_frame.response.rect;
                            ui.ctx()
                                .memory_mut(|mem| mem.data.insert_temp(row_id, rect));
                            tree_guides(ui, rect, library.depths[index], palette.border_subtle);
                            if is_selected {
                                let bar = Rect::from_min_max(
                                    Pos2::new(rect.min.x + 1.0, rect.min.y + 3.0),
                                    Pos2::new(rect.min.x + 3.5, rect.max.y - 3.0),
                                );
                                ui.painter().rect_filled(
                                    bar,
                                    CornerRadius::same(1),
                                    palette.accent,
                                );
                            }
                        });
                    }
                }
            }
        });
        ui.spacing_mut().item_spacing.y = previous_spacing;
        if let Some(id) = toggle_collection {
            if !library.collapsed_collections.remove(&id) {
                library.collapsed_collections.insert(id);
            }
            library.list_changed = true;
            ui.ctx().request_repaint();
        }
        if let Some(id) = toggle_folder {
            if !library.collapsed_folders.remove(&id) {
                library.collapsed_folders.insert(id);
            }
            library.list_changed = true;
            ui.ctx().request_repaint();
        }
        if let Some(command) = command {
            library.dispatch(command, None);
        }
        if let Some(dialog) = dialog {
            library.dialog = Some(dialog);
            library.focus_name = true;
        }
        if let Some(id) = export {
            library.pick(ui.ctx(), Some(id));
        }
        if let Some(id) = open {
            self.open_request(id);
        }
    }

    pub(super) fn show_collection_dialog(&mut self, ctx: &egui::Context, palette: &Palette) {
        let fade = ctx.animate_bool_with_time_and_easing(
            Id::unique("collections-dialog-fade"),
            self.collections.dialog.is_some(),
            0.16,
            easing::cubic_out,
        );
        let Some(mut dialog) = self.collections.dialog.take() else {
            return;
        };
        let focus = std::mem::take(&mut self.collections.focus_name);
        let mut submit = false;
        let mut cancel = false;
        let modal = styled_modal(ctx, Id::unique("collections-dialog"), palette, fade, |ui| {
            ui.set_min_width(350.0);
            let (label, is_danger) = match &mut dialog {
                Dialog::Collection(existing, name) => {
                    ui.label(
                        RichText::new(if existing.is_some() {
                            "Rename collection"
                        } else {
                            "New collection"
                        })
                        .size(16.0)
                        .color(palette.text_primary)
                        .strong(),
                    );
                    ui.add_space(6.0);
                    edit_name(ui, name, focus);
                    ("Save", false)
                }
                Dialog::Folder(_, _, existing, name) => {
                    ui.label(
                        RichText::new(if existing.is_some() {
                            "Rename folder"
                        } else {
                            "New folder"
                        })
                        .size(16.0)
                        .color(palette.text_primary)
                        .strong(),
                    );
                    ui.add_space(6.0);
                    edit_name(ui, name, focus);
                    ("Save", false)
                }
                Dialog::Save {
                    id,
                    name,
                    collection,
                    folder,
                    protection,
                    locked_url,
                } => {
                    ui.label(
                        RichText::new("Save request")
                            .size(16.0)
                            .color(palette.text_primary)
                            .strong(),
                    );
                    ui.add_space(6.0);
                    edit_name(ui, name, focus);
                    ui.add_space(4.0);
                    let selected = self
                        .collections
                        .listing
                        .collections
                        .iter()
                        .find(|item| item.id == *collection)
                        .map_or("Select collection", |item| item.name.as_str());
                    let previous_collection = *collection;
                    egui::ComboBox::from_id_salt("save-to-collection")
                        .selected_text(selected)
                        .show_ui(ui, |ui| {
                            for item in &self.collections.listing.collections {
                                ui.selectable_value(collection, item.id, &item.name);
                            }
                        });
                    if previous_collection != *collection {
                        *folder = None;
                    }
                    if self
                        .collections
                        .listing
                        .folders
                        .iter()
                        .any(|item| item.collection == *collection)
                    {
                        choose_folder(ui, &self.collections.listing.folders, *collection, folder);
                    }
                    ui.add_space(4.0);
                    if let Some(tab) = self.workspace.tabs.iter().find(|tab| tab.id == *id) {
                        ui.add_enabled_ui(!*locked_url, |ui| {
                            ui.checkbox(&mut protection.url, "Mark entire URL as sensitive");
                        });
                        if !protection.url {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(tab.request.url.as_str())
                                        .monospace()
                                        .size(11.5)
                                        .color(palette.text_secondary),
                                )
                                .truncate(),
                            );
                        }
                    }
                    ui.checkbox(&mut protection.body, "Mark entire body as sensitive");
                    ui.add_space(4.0);
                    ui.label(
                            RichText::new(
                                "SQLite keeps the unmarked fields. Auth and sensitive values are excluded.",
                            )
                            .size(12.0)
                            .color(palette.text_secondary),
                        );
                    ui.label(
                            RichText::new(
                                "Use the sensitive toggle in a parameter, header, or form row to protect its value.",
                            )
                            .size(11.5)
                            .color(palette.text_muted),
                        );
                    ("Save", false)
                }
                Dialog::DeleteCollection(_, name) => {
                    ui.label(
                        RichText::new("Delete collection?")
                            .size(16.0)
                            .color(palette.text_primary)
                            .strong(),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("“{name}” and its saved requests will be deleted."))
                            .color(palette.text_secondary),
                    );
                    ("Delete", true)
                }
                Dialog::DeleteFolder(_, name) => {
                    ui.label(
                        RichText::new("Delete folder?")
                            .size(16.0)
                            .color(palette.text_primary)
                            .strong(),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "Requests in “{name}” will move to the collection root."
                        ))
                        .color(palette.text_secondary),
                    );
                    ("Delete", true)
                }
                Dialog::DeleteRequest(_, name) => {
                    ui.label(
                        RichText::new("Delete request?")
                            .size(16.0)
                            .color(palette.text_primary)
                            .strong(),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!("The saved request “{name}” will be deleted."))
                            .color(palette.text_secondary),
                    );
                    ("Delete", true)
                }
                Dialog::MoveRequest(entry, folder) => {
                    ui.label(
                        RichText::new("Move request")
                            .size(16.0)
                            .color(palette.text_primary)
                            .strong(),
                    );
                    ui.add_space(4.0);
                    ui.label(RichText::new(&entry.name).color(palette.text_secondary));
                    choose_folder(
                        ui,
                        &self.collections.listing.folders,
                        entry.collection,
                        folder,
                    );
                    ("Move", false)
                }
                Dialog::Restore(backup, name) => {
                    ui.label(
                        RichText::new("Restore as a new collection")
                            .size(16.0)
                            .color(palette.text_primary)
                            .strong(),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(format!(
                            "{} saved requests and {} folders will be imported.",
                            backup.count(),
                            backup.folder_count()
                        ))
                        .color(palette.text_secondary),
                    );
                    ui.add_space(4.0);
                    edit_name(ui, name, focus);
                    ("Restore", false)
                }
            };
            let can_submit = self.collections.available()
                && match &dialog {
                    Dialog::Folder(_, _, _, name) => !name.trim().is_empty(),
                    Dialog::MoveRequest(entry, folder) => entry.folder != *folder,
                    _ => true,
                };
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                cancel = ui.button("Cancel").clicked();
                let action = if is_danger {
                    widgets::danger_button(ui, can_submit, label, palette)
                } else {
                    widgets::accent_button(ui, can_submit, label, palette)
                };
                submit = action.clicked()
                    || (can_submit
                        && !egui::Popup::is_any_open(ctx)
                        && ui.input(|input| input.key_pressed(egui::Key::Enter)));
            });
        });
        if cancel || modal.should_close() {
            return;
        }
        if !submit {
            self.collections.dialog = Some(dialog);
            return;
        }
        let (command, save) = match dialog {
            Dialog::Collection(Some(id), name) => (Command::Rename(id, name), None),
            Dialog::Collection(None, name) => (Command::Add(name), None),
            Dialog::Folder(_, _, Some(id), name) => (Command::RenameFolder(id, name), None),
            Dialog::Folder(collection, parent, None, name) => {
                (Command::AddFolder(collection, parent, name), None)
            }
            Dialog::DeleteCollection(id, _) => (Command::DeleteCollection(id), None),
            Dialog::DeleteFolder(id, _) => (Command::DeleteFolder(id), None),
            Dialog::DeleteRequest(id, _) => (Command::DeleteRequest(id), None),
            Dialog::MoveRequest(entry, folder) => (Command::MoveRequest(entry, folder), None),
            Dialog::Restore(backup, collection) => (Command::Restore(backup, collection), None),
            Dialog::Save {
                id,
                name,
                collection,
                folder,
                protection,
                ..
            } => {
                let Some(tab) = self.workspace.tabs.iter_mut().find(|tab| tab.id == id) else {
                    return;
                };
                tab.protection = protection;
                let original = tab.saved.as_ref().map(|saved| saved.entry.clone());
                let draft = SavedDraft {
                    id,
                    request: tab.request.clone(),
                    protection,
                };
                self.collections
                    .save_draft(original, collection, folder, name, draft);
                return;
            }
        };
        self.collections.dispatch(command, save);
    }
}

fn tree_guides(ui: &Ui, rect: Rect, depth: usize, color: egui::Color32) {
    for level in 0..depth {
        let x = rect.min.x + 14.0 + level as f32 * 16.0;
        ui.painter().line_segment(
            [Pos2::new(x, rect.min.y), Pos2::new(x, rect.max.y)],
            Stroke::new(1.0, color.gamma_multiply(0.55)),
        );
    }
}

fn request_actions(
    ui: &mut Ui,
    item: &Entry,
    folders: &[Folder],
    command: &mut Option<Command>,
    dialog: &mut Option<Dialog>,
) {
    if folders
        .iter()
        .any(|folder| folder.collection == item.collection)
        && ui.button("Move to folder…").clicked()
    {
        *dialog = Some(Dialog::MoveRequest(item.clone(), item.folder));
        ui.close();
    }
    if ui.button("Duplicate").clicked() {
        *command = Some(Command::Duplicate(item.id));
        ui.close();
    }
    if ui.button("Delete…").clicked() {
        *dialog = Some(Dialog::DeleteRequest(item.id, item.name.clone()));
        ui.close();
    }
}

fn choose_folder(ui: &mut Ui, folders: &[Folder], collection: i64, folder: &mut Option<i64>) {
    let selected = folders
        .iter()
        .find(|item| Some(item.id) == *folder)
        .map_or("Collection root", |item| item.name.as_str());
    ui.horizontal(|ui| {
        ui.label("Folder");
        egui::ComboBox::from_id_salt("request-folder")
            .truncate()
            .selected_text(selected)
            .show_ui(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                ui.selectable_value(folder, None, "Collection root");
                for item in folders.iter().filter(|item| item.collection == collection) {
                    ui.selectable_value(folder, Some(item.id), &item.name);
                }
            });
    });
}

fn edit_name(ui: &mut Ui, name: &mut String, focus: bool) {
    let field = ui.add(
        egui::TextEdit::singleline(name)
            .char_limit(120)
            .desired_width(310.0)
            .hint_text("Name"),
    );
    if focus {
        field.request_focus();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pulse_http::storage::Collection;

    #[test]
    fn collapsed_collection_hides_children_but_search_shows_matches() {
        let mut library = Library {
            listing: Listing {
                collections: vec![Collection {
                    id: 1,
                    name: "API examples".into(),
                }],
                folders: vec![Folder {
                    id: 10,
                    collection: 1,
                    parent: None,
                    name: "Users".into(),
                }],
                requests: vec![Entry {
                    id: 20,
                    collection: 1,
                    folder: Some(10),
                    name: "Get profile".into(),
                    revision: 1,
                }],
                methods: Default::default(),
            },
            collapsed_collections: HashSet::from([1]),
            list_changed: true,
            ..Library::default()
        };
        library.filter("");
        assert_eq!(library.visible, [Visible::Collection(0)]);
        library.filter("profile");
        assert_eq!(
            library.visible,
            [
                Visible::Collection(0),
                Visible::Folder(0),
                Visible::Request(0)
            ]
        );
        library.filter("");
        assert_eq!(library.visible, [Visible::Collection(0)]);
        library.collapsed_collections.remove(&1);
        library.list_changed = true;
        library.filter("");
        assert_eq!(
            library.visible,
            [
                Visible::Collection(0),
                Visible::Folder(0),
                Visible::Request(0)
            ]
        );
    }

    #[test]
    fn nested_folder_rows_keep_their_depth_and_search_path() {
        let mut library = Library {
            listing: Listing {
                collections: vec![Collection {
                    id: 1,
                    name: "API".into(),
                }],
                folders: vec![
                    Folder {
                        id: 1,
                        collection: 1,
                        parent: None,
                        name: "v1".into(),
                    },
                    Folder {
                        id: 2,
                        collection: 1,
                        parent: Some(1),
                        name: "Users".into(),
                    },
                    Folder {
                        id: 3,
                        collection: 1,
                        parent: Some(2),
                        name: "Details".into(),
                    },
                ],
                requests: vec![Entry {
                    id: 1,
                    collection: 1,
                    folder: Some(3),
                    name: "Update".into(),
                    revision: 1,
                }],
                methods: Default::default(),
            },
            list_changed: true,
            ..Library::default()
        };
        library.filter("");
        assert_eq!(library.depths, [0, 1, 2, 3, 4]);
        library.collapsed_folders.insert(2);
        library.list_changed = true;
        library.filter("");
        assert_eq!(library.depths, [0, 1, 2]);
        library.filter("update");
        assert_eq!(library.depths, [0, 1, 2, 3, 4]);
    }

    #[test]
    fn folder_search_shows_matching_requests_even_when_the_folder_is_collapsed() {
        let listing = Listing {
            collections: vec![Collection {
                id: 1,
                name: "API examples".into(),
            }],
            folders: vec![
                Folder {
                    id: 10,
                    collection: 1,
                    parent: None,
                    name: "Empty".into(),
                },
                Folder {
                    id: 20,
                    collection: 1,
                    parent: None,
                    name: "Launch checks".into(),
                },
            ],
            requests: [
                (None, "Root"),
                (Some(20), "Membership"),
                (Some(20), "Users"),
            ]
            .into_iter()
            .enumerate()
            .map(|(index, (folder, name))| Entry {
                id: index as i64,
                collection: 1,
                folder,
                name: name.into(),
                revision: 1,
            })
            .collect(),
            methods: Default::default(),
        };
        let mut library = Library {
            listing,
            list_changed: true,
            collapsed_folders: HashSet::from([20]),
            ..Library::default()
        };
        library.filter("");
        assert_eq!(
            library.visible,
            [
                Visible::Collection(0),
                Visible::Folder(0),
                Visible::Folder(1),
                Visible::Request(0)
            ]
        );
        library.filter("member");
        assert_eq!(
            library.visible,
            [
                Visible::Collection(0),
                Visible::Folder(1),
                Visible::Request(1)
            ]
        );
        library.filter("launch");
        assert_eq!(
            library.visible,
            [
                Visible::Collection(0),
                Visible::Folder(1),
                Visible::Request(1),
                Visible::Request(2)
            ]
        );
        library.filter("empty");
        assert_eq!(
            library.visible,
            [Visible::Collection(0), Visible::Folder(0)]
        );
        library.filter("");
        assert_eq!(library.visible.last(), Some(&Visible::Request(0)));
    }

    #[test]
    fn matches_request_names_without_showing_unrelated_requests() {
        let requests = (0..1_000)
            .map(|index| Entry {
                id: index,
                collection: 1,
                folder: None,
                name: format!("Fixture request {index:04}"),
                revision: 1,
            })
            .collect();
        let mut library = Library {
            listing: Listing {
                collections: vec![Collection {
                    id: 1,
                    name: "Fixture group".into(),
                }],
                folders: vec![],
                requests,
                methods: Default::default(),
            },
            list_changed: true,
            ..Library::default()
        };
        let start = Instant::now();
        library.filter("REQUEST 079");
        let elapsed = start.elapsed();
        assert_eq!(library.visible.len(), 11);
        assert!(matches!(
            library.visible.first(),
            Some(Visible::Collection(0))
        ));
        assert!(matches!(
            library.visible.get(1),
            Some(Visible::Request(790))
        ));
        assert!(matches!(
            library.visible.get(10),
            Some(Visible::Request(799))
        ));
        println!("1,000-request filter: {} µs", elapsed.as_micros());
    }
}
