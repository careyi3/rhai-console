//! Minimal playground for poking at the REPL locally.
//!
//! Run it with:
//!
//! ```sh
//! cargo run --example demo
//! ```
//!
//! Then try tab completion: type `ma<Tab>` to get `math::`, `math::<Tab>` to
//! list its functions, `let x = 41` then `x<Tab>`, or `:<Tab>` for directives.
//!
//! It also wires up logging the way a real application would: `tracing` is
//! initialised here, by the consumer, and rhai-console only renders what comes
//! out. Try `app::ping()`, then `:log off`, `:log on`, and `:log debug`.

use rhai_console::prelude::*;
use rhai_console::{reg, LogSink};
use tracing::{debug, info, warn};
use tracing_subscriber::prelude::*;
use tracing_subscriber::{filter, filter::LevelFilter, reload};

/// Trivial application state, just to show how it threads into a module.
#[derive(Clone)]
struct App {
    name: String,
}

fn main() -> rhai_console::Result<()> {
    let app = App {
        name: "demo".to_string(),
    };

    let (filter, handle) = reload::Layer::new(LevelFilter::INFO);
    let sink = LogSink::new().on_level(move |level| {
        let parsed: LevelFilter = level
            .parse()
            .map_err(|_| format!("unknown level: {level}"))?;
        handle
            .reload(parsed)
            .map_err(|e| format!("could not apply level: {e}"))
    });

    tracing_subscriber::registry()
        .with(filter)
        .with(filter::filter_fn(|meta| {
            !meta.target().starts_with("rustyline")
        }))
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer({
                    let sink = sink.clone();
                    move || sink.clone()
                })
                .with_target(false),
        )
        .init();

    Console::new(app)
        .intro("rhai-console demo \u{2014} a tiny playground")
        .logs(sink)
        .module("math", |m: &mut Module, s: App| {
            reg!(m, s, "add", |_s, a: i64, b: i64| Ok::<_, String>(a + b));
            reg!(m, s, "add", |_s, a: f64, b: f64| Ok::<_, String>(a + b));
            reg!(m, s, "abs", |_s, n: i64| Ok::<_, String>(n.abs()));
            reg!(m, s, "double", |_s, n: i64| Ok::<_, String>(n * 2));
        })
        .module("text", |m: &mut Module, s: App| {
            reg!(m, s, "shout", |_s, t: String| Ok::<_, String>(
                t.to_uppercase()
            ));
            reg!(m, s, "length", |_s, t: String| Ok::<_, String>(
                t.len() as i64
            ));
        })
        .module("app", |m: &mut Module, s: App| {
            reg!(m, s, "name", |s| Ok::<_, String>(s.name.clone()));
            reg!(m, s, "ping", |s| {
                debug!(app = %s.name, "checking connectivity");
                info!(app = %s.name, "pong");
                warn!(app = %s.name, latency_ms = 512, "that took a while");
                Ok::<_, String>("pong".to_string())
            });
        })
        .run()
}
