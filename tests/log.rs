//! End-to-end checks of the `LogSink` handoff against a real `tracing` subscriber.
//!
//! `tracing` is a dev-dependency only. These tests exist to prove that the library needs no
//! dependency on it: a plain `std::io::Write` handle is enough to receive a subscriber's
//! output, because `tracing_subscriber` implements `MakeWriter` for any `Fn() -> impl Write`.

use std::io::{self, Write};
use std::sync::{Arc, Mutex};

use rhai_console::prelude::*;
use rhai_console::{reg, LogSink};
use tracing::{debug, info, warn};
use tracing_subscriber::fmt::MakeWriter;

/// Collects rendered lines so a test can assert on what reached the console.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Capture {
    fn lines(&self) -> Vec<String> {
        String::from_utf8(self.0.lock().unwrap().clone())
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A sink feeding a capture buffer, plus the buffer itself.
fn sink() -> (LogSink, Capture) {
    let cap = Capture::default();
    (LogSink::to_writer(cap.clone()), cap)
}

/// The wiring a consumer writes: hand the sink to the subscriber as a writer.
///
/// A local subscriber is used rather than `.init()` so tests stay independent of each other.
fn subscriber(sink: LogSink) -> impl tracing::Subscriber + Send + Sync {
    tracing_subscriber::fmt()
        .with_writer(move || sink.clone())
        .with_ansi(false)
        .without_time()
        .finish()
}

#[test]
fn a_log_sink_is_accepted_as_a_make_writer() {
    fn assert_make_writer<M>(_: M)
    where
        M: for<'a> MakeWriter<'a> + Send + Sync + 'static,
    {
    }

    let (sink, _cap) = sink();
    assert_make_writer(move || sink.clone());
}

#[test]
fn events_from_the_subscriber_reach_the_console() {
    let (sink, cap) = sink();

    tracing::subscriber::with_default(subscriber(sink), || {
        info!("console is up");
        warn!(retries = 3, "retrying");
    });

    let lines = cap.lines();
    assert_eq!(lines.len(), 2, "got: {lines:?}");
    assert!(lines[0].contains("INFO"), "got: {lines:?}");
    assert!(lines[0].contains("console is up"), "got: {lines:?}");
    assert!(lines[1].contains("WARN"), "got: {lines:?}");
    assert!(lines[1].contains("retries=3"), "got: {lines:?}");
}

#[test]
fn the_providers_formatting_is_preserved_untouched() {
    let (sink, cap) = sink();

    let subscriber = tracing_subscriber::fmt()
        .with_writer({
            let sink = sink.clone();
            move || sink.clone()
        })
        .with_ansi(false)
        .without_time()
        .with_target(false)
        .with_level(false)
        .finish();

    tracing::subscriber::with_default(subscriber, || info!("bare message"));

    assert_eq!(cap.lines(), vec!["bare message"]);
}

#[test]
fn span_context_survives_when_the_provider_emits_it() {
    let (sink, cap) = sink();

    let subscriber = tracing_subscriber::fmt()
        .with_writer({
            let sink = sink.clone();
            move || sink.clone()
        })
        .with_ansi(false)
        .without_time()
        .with_span_events(tracing_subscriber::fmt::format::FmtSpan::NONE)
        .finish();

    tracing::subscriber::with_default(subscriber, || {
        let span = tracing::info_span!("place_order", id = 7);
        let _guard = span.enter();
        info!("reserved stock");
    });

    let lines = cap.lines();
    assert_eq!(lines.len(), 1, "got: {lines:?}");
    assert!(lines[0].contains("place_order"), "got: {lines:?}");
    assert!(lines[0].contains("id=7"), "got: {lines:?}");
}

#[test]
fn muting_stops_rendering_without_disturbing_the_subscriber() {
    let (sink, cap) = sink();
    let subscriber = subscriber(sink.clone());

    tracing::subscriber::with_default(subscriber, || {
        info!("before");
        sink.set_muted(true);
        info!("while muted");
        sink.set_muted(false);
        info!("after");
    });

    let lines = cap.lines();
    assert_eq!(lines.len(), 2, "muted line should be dropped: {lines:?}");
    assert!(lines[0].contains("before"), "got: {lines:?}");
    assert!(lines[1].contains("after"), "got: {lines:?}");
}

#[test]
fn a_reload_handle_can_be_driven_by_the_level_hook() {
    use tracing_subscriber::prelude::*;
    use tracing_subscriber::{filter::LevelFilter, reload};

    let cap = Capture::default();
    let (filter, handle) = reload::Layer::new(LevelFilter::INFO);

    let sink = {
        let cap = cap.clone();
        LogSink::to_writer(cap).on_level(move |level| {
            let parsed: LevelFilter = level
                .parse()
                .map_err(|_| format!("unknown level: {level}"))?;
            handle
                .reload(parsed)
                .map_err(|e| format!("could not apply level: {e}"))
        })
    };

    let layer = tracing_subscriber::fmt::layer()
        .with_writer({
            let sink = sink.clone();
            move || sink.clone()
        })
        .with_ansi(false)
        .without_time();

    let subscriber = tracing_subscriber::registry().with(layer).with(filter);

    tracing::subscriber::with_default(subscriber, || {
        debug!("hidden at INFO");
        sink.set_level("debug").expect("level should be accepted");
        debug!("visible at DEBUG");
    });

    let lines = cap.lines();
    assert_eq!(lines.len(), 1, "got: {lines:?}");
    assert!(lines[0].contains("visible at DEBUG"), "got: {lines:?}");
    assert_eq!(sink.level().as_deref(), Some("debug"));

    let err = sink.set_level("shout").unwrap_err();
    assert!(err.contains("unknown level: shout"), "got: {err}");
}

#[test]
fn logs_emitted_by_a_module_during_a_script_run_are_rendered() {
    let (sink, cap) = sink();
    let mut file = tempfile::Builder::new().suffix(".rhai").tempfile().unwrap();
    writeln!(file, "orders::place(\"ANV-001\")").unwrap();
    let path = file.path().to_string_lossy().into_owned();

    let subscriber = subscriber(sink.clone());
    let result = tracing::subscriber::with_default(subscriber, || {
        Console::new(())
            .color(ColorChoice::Never)
            .logs(sink.clone())
            .module("orders", |m: &mut Module, s: ()| {
                reg!(m, s, "place", |_s, sku: String| {
                    info!(%sku, "order placed");
                    Ok::<_, String>(sku)
                });
            })
            .run_with_args(vec![path])
    });

    assert!(result.is_ok(), "script failed: {result:?}");
    let lines = cap.lines();
    assert_eq!(lines.len(), 1, "got: {lines:?}");
    assert!(lines[0].contains("order placed"), "got: {lines:?}");
    assert!(lines[0].contains("sku=ANV-001"), "got: {lines:?}");
}
