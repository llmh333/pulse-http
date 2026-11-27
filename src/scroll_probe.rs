use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui;
use pulse_http::http::Response;

use crate::viewer::{Viewer, ViewerLimits};

const ROWS: usize = 8_000;
const WARMUP_FRAMES: usize = 12;
const SAMPLES: usize = 120;

pub fn run(app_id: &str, options: eframe::NativeOptions) -> eframe::Result {
    eframe::run_native(
        app_id,
        options,
        Box::new(|creation| {
            let context = creation.egui_ctx.clone();
            let (fixture, incoming) = channel();
            let (report, results) = channel::<(usize, Vec<Duration>)>();
            std::thread::Builder::new().name("pulse-http-scroll-probe".into()).spawn(move || {
                let payload = format!(
                    "[\n{}\n]",
                    vec!["  \"Pulse HTTP fixture · a representative API response row with text, Unicode and cached JSON highlighting.\""; ROWS].join(",\n"),
                ).into_bytes();
                let size = payload.len();
                let viewer = Viewer::new(
                    &Response {
                        status: 200,
                        headers: vec![("content-type".into(), "application/json".into())],
                        body: payload,
                        received_bytes: size as u64,
                        elapsed: Duration::ZERO,
                        interruption: None,
                        redirect_stopped: None,
                        downloaded: None,
                    },
                    ViewerLimits { budget: 3 * 1024 * 1024, preview: 1024 * 1024, pretty: 1024 * 1024 },
                );
                let _ = fixture.send((size, viewer));
                context.request_repaint();
                if let Ok((size, mut frames)) = results.recv() {
                    frames.sort_unstable();
                    let index = (95 * frames.len()).div_ceil(100) - 1;
                    let p95_ms = frames[index].as_secs_f64() * 1000.0;
                    crate::report_probe(format_args!("PULSE_HTTP_SCROLL {} {size} {p95_ms:.3}", frames.len()));
                    context.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            })?;
            Ok(Box::new(ScrollProbe {
                incoming,
                report: Some(report),
                viewer: None,
                started: None,
                frames: Vec::with_capacity(SAMPLES),
                passes: 0,
            }))
        }),
    )
}

struct ScrollProbe {
    incoming: Receiver<(usize, Viewer)>,
    report: Option<Sender<(usize, Vec<Duration>)>>,
    viewer: Option<(usize, Viewer)>,
    started: Option<Instant>,
    frames: Vec<Duration>,
    passes: usize,
}

impl eframe::App for ScrollProbe {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.viewer.is_none() {
            self.viewer = self.incoming.try_recv().ok();
        }
        let Some((size, viewer)) = &self.viewer else {
            return;
        };
        let start = Instant::now();
        if self.passes >= WARMUP_FRAMES
            && self.frames.len() < SAMPLES
            && let Some(previous) = self.started
        {
            self.frames.push(start.duration_since(previous));
        }
        self.started = Some(start);
        self.passes += 1;
        let row = (self.passes * 17) % (ROWS - 150);
        egui::CentralPanel::default().show(ui, |ui| {
            ui.heading("Response scroll benchmark");
            viewer
                .pretty
                .as_ref()
                .unwrap_or(&viewer.raw)
                .show(ui, true, Some(row));
        });
        if self.frames.len() == SAMPLES {
            if let Some(report) = self.report.take() {
                let _ = report.send((*size, std::mem::take(&mut self.frames)));
            }
        } else if self.report.is_some() {
            ui.ctx().request_repaint();
        }
    }
}
