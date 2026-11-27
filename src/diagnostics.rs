use std::fmt::{self, Write as _};
use std::io::{self, Write as _};

use pulse_http::http::{Error, Response};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

pub fn enable() {
    let _ = tracing::subscriber::set_global_default(Local);
}

pub fn request(result: Result<&Response, Error>) {
    match result {
        Ok(response) => {
            let outcome = response.interruption.map_or("complete", code);
            let elapsed_ms = response.elapsed.as_millis().min(u64::MAX as u128) as u64;
            tracing::event!(
                Level::INFO,
                outcome,
                status = u64::from(response.status),
                received_bytes = response.received_bytes,
                elapsed_ms
            );
        }
        Err(error) => tracing::event!(Level::INFO, outcome = code(error)),
    }
}

pub fn recovery(result: io::Result<usize>) {
    match result {
        Ok(count) if count > 0 => tracing::event!(Level::INFO, recovered = count as u64),
        Ok(_) => {}
        Err(_) => tracing::event!(Level::WARN, outcome = "recovery_unavailable"),
    }
}

fn code(error: Error) -> &'static str {
    match error {
        Error::Cancelled => "cancelled",
        Error::Timeout => "timeout",
        Error::Tls => "tls",
        Error::Connect | Error::Transport => "transport",
        Error::ResponseRead => "interrupted",
        Error::DownloadExists
        | Error::DownloadLimit
        | Error::DownloadWrite
        | Error::DownloadSync => "download",
        Error::Client => "client",
        _ => "input",
    }
}

struct Local;

impl Subscriber for Local {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.is_event() && metadata.target() == module_path!()
    }

    fn event(&self, event: &Event<'_>) {
        if self.enabled(event.metadata()) {
            let mut fields = Fields(String::from("pulse-http"));
            event.record(&mut fields);
            let _ = writeln!(io::stderr().lock(), "{}", fields.0);
        }
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

struct Fields(String);

impl Visit for Fields {
    fn record_debug(&mut self, _: &Field, _: &dyn fmt::Debug) {}

    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "outcome"
            && matches!(
                value,
                "complete"
                    | "cancelled"
                    | "timeout"
                    | "tls"
                    | "transport"
                    | "interrupted"
                    | "download"
                    | "client"
                    | "input"
                    | "recovery_unavailable"
            )
        {
            let _ = write!(self.0, " outcome={value}");
        }
    }

    fn record_u64(&mut self, field: &Field, value: u64) {
        if matches!(
            field.name(),
            "status" | "received_bytes" | "elapsed_ms" | "recovered"
        ) {
            let _ = write!(self.0, " {}={value}", field.name());
        }
    }
}
