use std::io::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::Duration;

use eframe::egui;

mod app;
mod diagnostics;
mod editor;
mod runner;
mod scroll_probe;
mod viewer;

const APP_ID: &str = "io.pulsehttp.PulseHttp";

fn main() -> eframe::Result {
    let mut probe = false;
    let mut scroll_probe = false;
    let mut idle_duration = None;
    for argument in std::env::args_os().skip(1) {
        if argument == "--version" {
            println!("Pulse HTTP {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        } else if argument == "--startup-probe" {
            probe = true;
        } else if argument == "--diagnostics" {
            diagnostics::enable();
        } else if argument == "--scroll-probe" {
            scroll_probe = true;
        } else if let Some(seconds) = argument
            .to_str()
            .and_then(|value| value.strip_prefix("--probe-idle-seconds="))
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| (0.01..=300.0).contains(value))
        {
            idle_duration = Some(Duration::from_secs_f64(seconds));
        }
    }
    let monitor = probe.then(|| {
        let (send, receive) = sync_channel::<()>(1);
        let frames = Arc::new(AtomicUsize::new(0));
        let observer = Arc::clone(&frames);
        std::thread::spawn(move || {
            if receive.recv().is_ok() {
                report_probe(format_args!("PULSE_HTTP_READY"));
                if let Some(duration) = idle_duration {
                    std::thread::sleep(Duration::from_secs(2));
                    let before = observer.load(Ordering::Relaxed);
                    std::thread::sleep(duration);
                    let idle_frames = observer.load(Ordering::Relaxed).saturating_sub(before);
                    report_probe(format_args!("PULSE_HTTP_IDLE_FRAMES {idle_frames}"));
                }
            }
        });
        StartupProbe {
            ready: Some(send),
            frames,
        }
    });
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui::ViewportBuilder::default()
            .with_title("Pulse HTTP")
            .with_inner_size([1120.0, 760.0])
            .with_min_inner_size([620.0, 460.0])
            .with_active(!probe && !scroll_probe),
        ..Default::default()
    };
    if scroll_probe {
        return scroll_probe::run(APP_ID, options);
    }
    let _ = std::thread::Builder::new()
        .name("pulse-http-download-recovery".into())
        .spawn(|| diagnostics::recovery(pulse_http::download::recover_downloads()));
    eframe::run_native(
        APP_ID,
        options,
        Box::new(|cc| {
            Ok(Box::new(Desktop {
                app: app::App::new(&cc.egui_ctx),
                monitor,
            }))
        }),
    )
}

fn report_probe(message: std::fmt::Arguments<'_>) {
    let mut stdout = std::io::stdout().lock();
    let _ = writeln!(stdout, "{message}");
    let _ = stdout.flush();
}

struct StartupProbe {
    ready: Option<SyncSender<()>>,
    frames: Arc<AtomicUsize>,
}

struct Desktop {
    app: app::App,
    monitor: Option<StartupProbe>,
}

impl eframe::App for Desktop {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.app.show(ui);
        if let Some(monitor) = &mut self.monitor {
            monitor.frames.fetch_add(1, Ordering::Relaxed);
            if let Some(ready) = monitor.ready.take() {
                let _ = ready.try_send(());
            }
        }
    }
}
