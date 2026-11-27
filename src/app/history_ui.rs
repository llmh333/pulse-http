use std::time::Instant;

use eframe::egui::{self, Ui};
use pulse_http::http::Error as HttpError;
use pulse_http::storage::{HistoryItem, NewHistory, Outcome, timestamp};

use super::Workspace;
use crate::runner::{Completed, SendRequest};

pub(super) struct InFlight {
    input: NewHistory,
    at: Instant,
}

impl InFlight {
    pub(super) fn new(job: &mut SendRequest) -> Self {
        Self {
            input: NewHistory {
                started_at: timestamp(),
                method: job.request.verb,
                origin: job.public_origin.take(),
                request_id: job.saved_request_id,
                status: None,
                outcome: Outcome::Failed,
                elapsed_ms: 0,
            },
            at: Instant::now(),
        }
    }

    pub(super) fn finish(mut self, result: &Result<Completed, HttpError>) -> Option<NewHistory> {
        match result {
            Ok(result) => {
                let response = &result.response;
                self.input.status = Some(response.status);
                self.input.elapsed_ms = response.elapsed.as_millis().min(u64::MAX as u128) as u64;
                self.input.outcome = match response.interruption {
                    None => Outcome::Response,
                    Some(HttpError::Cancelled) => Outcome::Cancelled,
                    Some(HttpError::Timeout) => Outcome::Timeout,
                    Some(_) => Outcome::Partial,
                };
            }
            Err(error) => {
                self.input.elapsed_ms = self.at.elapsed().as_millis().min(u64::MAX as u128) as u64;
                self.input.outcome = match error {
                    HttpError::Cancelled => Outcome::Cancelled,
                    HttpError::Timeout => Outcome::Timeout,
                    HttpError::Connect | HttpError::Tls | HttpError::Transport => Outcome::Failed,
                    _ => return None,
                }
            }
        }
        Some(self.input)
    }
}

pub(super) fn show(ui: &mut Ui, items: &[HistoryItem], filter: &str) -> Option<usize> {
    if items.is_empty() {
        ui.weak("No recent requests");
        return None;
    }
    let filter = filter.to_lowercase();
    let visible = items
        .iter()
        .enumerate()
        .filter(|(_, item)| {
            filter.is_empty()
                || item.method.label().to_ascii_lowercase().contains(&filter)
                || item
                    .origin
                    .as_ref()
                    .is_some_and(|origin| origin.contains(&filter))
                || item.outcome.label().to_ascii_lowercase().contains(&filter)
        })
        .collect::<Vec<_>>();
    let mut selected = None;
    let now = timestamp();
    egui::ScrollArea::vertical().show_rows(ui, 40.0, visible.len(), |ui, range| {
        for row in range {
            let (index, item) = visible[row];
            let name = item.origin.as_deref().unwrap_or("Protected destination");
            ui.push_id(item.id, |ui| {
                ui.vertical(|ui| {
                    let caption = format!("{} {name}", item.method.label());
                    let response = ui.add(egui::Button::new(caption).frame(false).truncate());
                    if response.clicked() {
                        selected = Some(index);
                    }
                    let state = item.status.map_or_else(
                        || item.outcome.label().into(),
                        |status| match item.outcome {
                            Outcome::Response => status.to_string(),
                            other => format!("{} {status}", other.label()),
                        },
                    );
                    ui.weak(format!(
                        "{state} · {} ms · {}",
                        item.elapsed_ms,
                        relative_time(now, item.started_at)
                    ))
                    .on_hover_text(format!("UTC Unix timestamp: {} ms", item.started_at));
                });
            });
        }
    });
    selected
}

pub(super) fn open_origin(workspace: &mut Workspace, item: &HistoryItem) {
    workspace.new_tab();
    let tab = &mut workspace.tabs[workspace.current];
    tab.request.verb = item.method;
    if let Some(origin) = &item.origin {
        tab.request.url.clone_from(origin);
    } else {
        tab.notice =
            Some("Enter the request URL. The history item did not store a destination.".into());
    }
}

fn relative_time(now: i64, started: i64) -> String {
    match now.saturating_sub(started).max(0) / 1000 {
        0..=4 => "just now".into(),
        elapsed @ 5..=59 => format!("{elapsed}s ago"),
        elapsed @ 60..=3_599 => format!("{}m ago", elapsed / 60),
        elapsed @ 3_600..=86_399 => format!("{}h ago", elapsed / 3_600),
        elapsed => format!("{}d ago", elapsed / 86_400),
    }
}
