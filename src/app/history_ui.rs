use std::time::Instant;

use eframe::egui::{self, CornerRadius, Frame, Margin, Rect, RichText, Sense, Stroke, Ui};
use pulse_http::http::Error as HttpError;
use pulse_http::storage::{HistoryItem, NewHistory, Outcome, timestamp};

use super::Workspace;
use super::theme::Palette;
use super::widgets;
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

pub(super) fn show(
    ui: &mut Ui,
    items: &[HistoryItem],
    filter: &str,
    palette: &Palette,
) -> Option<usize> {
    if items.is_empty() {
        widgets::empty_state(
            ui,
            "No recent requests",
            "Sent requests appear here automatically.",
            palette,
        );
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
    if visible.is_empty() {
        widgets::empty_state(
            ui,
            "No matching history",
            "Try another method, origin, or outcome.",
            palette,
        );
        return None;
    }
    let mut selected = None;
    let now = timestamp();
    egui::ScrollArea::vertical().show_rows(ui, 50.0, visible.len(), |ui, range| {
        ui.spacing_mut().item_spacing.y = 4.0;
        for row in range {
            let (index, item) = visible[row];
            let name = item.origin.as_deref().unwrap_or("Protected destination");
            ui.push_id(item.id, |ui| {
                let row_id = ui.make_persistent_id(("history-row", item.id));
                let prev_rect = ui
                    .ctx()
                    .memory(|mem| mem.data.get_temp::<Rect>(row_id))
                    .unwrap_or(Rect::NOTHING);
                let hovered = ui.rect_contains_pointer(prev_rect);
                let fill = widgets::row_hover_fill(ui, row_id.with("bg"), hovered, false, palette);

                let frame_resp = Frame::new()
                    .fill(fill)
                    .stroke(Stroke::new(
                        1.0,
                        if hovered {
                            palette.border_subtle
                        } else {
                            egui::Color32::TRANSPARENT
                        },
                    ))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 3.0;
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                widgets::verb_badge(ui, item.method, palette, true);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(name).size(12.5).color(palette.text_primary),
                                    )
                                    .truncate()
                                    .selectable(false),
                                );
                            });
                            let state = item.status.map_or_else(
                                || item.outcome.label().into(),
                                |status| match item.outcome {
                                    Outcome::Response => status.to_string(),
                                    other => format!("{} {status}", other.label()),
                                },
                            );
                            let state_color = item
                                .status
                                .map_or(palette.danger, |status| palette.status_colors(status).1);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                ui.label(
                                    RichText::new(state)
                                        .size(11.0)
                                        .color(state_color)
                                        .monospace()
                                        .strong(),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "· {} ms · {}",
                                        item.elapsed_ms,
                                        relative_time(now, item.started_at)
                                    ))
                                    .size(11.0)
                                    .color(palette.text_muted),
                                );
                            });
                        });
                    });

                let rect = frame_resp.response.rect;
                ui.ctx()
                    .memory_mut(|mem| mem.data.insert_temp(row_id, rect));
                let click = ui
                    .interact(rect, row_id.with("click"), Sense::click())
                    .on_hover_text(format!(
                        "{name}\nUTC Unix timestamp: {} ms",
                        item.started_at
                    ));
                if click.clicked() {
                    selected = Some(index);
                }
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
