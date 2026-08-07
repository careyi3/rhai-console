//! Rendering of application logs inside the console.
//!
//! rhai-console does not set up logging and does not format log lines; that stays with the
//! embedding application. It renders them: a [`LogSink`] is a plain [`std::io::Write`] handle
//! you point your own subscriber at, and the console takes care of getting those lines onto
//! the screen without trampling the REPL prompt.
//!
//! ```no_run
//! use rhai_console::prelude::*;
//! use rhai_console::LogSink;
//!
//! let sink = LogSink::new();
//!
//! // Your logging setup, your format, your filtering:
//! // tracing_subscriber::fmt()
//! //     .with_env_filter(EnvFilter::from_default_env())
//! //     .with_writer({
//! //         let sink = sink.clone();
//! //         move || sink.clone()
//! //     })
//! //     .init();
//!
//! Console::new(()).logs(sink).run()
//! # ;
//! ```
//!
//! Because `tracing_subscriber` implements `MakeWriter` for any `Fn() -> impl Write`, no
//! dependency on `tracing` is needed on either side of this handoff.

use std::io::{self, Write};
use std::sync::{Arc, Mutex, MutexGuard};

use rustyline::ExternalPrinter;

/// Callback invoked by the `:log <level>` directive, supplied via [`LogSink::on_level`].
type LevelHook = Arc<dyn Fn(&str) -> Result<(), String> + Send + Sync>;

/// Where fully assembled log lines are written.
enum Target {
    /// Before the REPL starts, and for script runs.
    Stderr,
    /// A caller-supplied writer, from [`LogSink::to_writer`].
    Writer(Box<dyn Write + Send>),
    /// The live REPL, printing above the prompt.
    Printer(Box<dyn ExternalPrinter + Send>),
}

struct Inner {
    target: Target,
    /// Bytes received since the last newline. Log records arrive as whole lines from most
    /// subscribers, but nothing guarantees it, so lines are assembled before being emitted.
    partial: Vec<u8>,
    /// Whether the target is fixed by the caller and must not be swapped for the REPL printer.
    pinned: bool,
    muted: bool,
    level: Option<String>,
    level_hook: Option<LevelHook>,
}

/// A writable handle that renders your application's log output in the console.
///
/// Clone it freely; every clone feeds the same console. Give one to your logging setup as a
/// writer and one to [`Console::logs`](crate::Console::logs).
///
/// Writes never fail and never panic: if the terminal cannot be reached the line is dropped
/// rather than propagated back into your logging path.
#[derive(Clone)]
pub struct LogSink {
    inner: Arc<Mutex<Inner>>,
}

impl Default for LogSink {
    fn default() -> Self {
        Self::new()
    }
}

impl LogSink {
    /// A sink that renders to the console: above the prompt while the REPL is running,
    /// and to stderr otherwise (script runs, and before the REPL starts).
    pub fn new() -> Self {
        Self::with_target(Target::Stderr, false)
    }

    /// A sink that renders to `writer` instead of the terminal, for tests or for teeing
    /// console output somewhere else. The REPL leaves this target alone.
    pub fn to_writer<W>(writer: W) -> Self
    where
        W: Write + Send + 'static,
    {
        Self::with_target(Target::Writer(Box::new(writer)), true)
    }

    fn with_target(target: Target, pinned: bool) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                target,
                partial: Vec::new(),
                pinned,
                muted: false,
                level: None,
                level_hook: None,
            })),
        }
    }

    /// Wire up `:log <level>`.
    ///
    /// rhai-console has no view into your filtering, so it hands the requested level to this
    /// callback. Typically it drives a `tracing_subscriber::reload::Handle`. Return `Err` with
    /// a message to reject a level; it is shown to the user.
    ///
    /// Without a hook, `:log <level>` reports that no level control is configured. `:log on`
    /// and `:log off` work either way.
    pub fn on_level<F>(self, hook: F) -> Self
    where
        F: Fn(&str) -> Result<(), String> + Send + Sync + 'static,
    {
        self.lock().level_hook = Some(Arc::new(hook));
        self
    }

    /// Whether log lines are currently being discarded rather than rendered.
    pub fn is_muted(&self) -> bool {
        self.lock().muted
    }

    /// Discard (`true`) or render (`false`) incoming log lines. Muting affects only this
    /// console; other layers in your subscriber keep receiving events.
    pub fn set_muted(&self, muted: bool) {
        self.lock().muted = muted;
    }

    /// The level last set through [`set_level`](Self::set_level), if any.
    pub fn level(&self) -> Option<String> {
        self.lock().level.clone()
    }

    /// Ask the host application to switch to `level`, as `:log <level>` does.
    ///
    /// Delegates to the [`on_level`](Self::on_level) hook, since only the host knows how its
    /// filtering works. Returns `Err` if no hook is configured or the host rejects the level.
    pub fn set_level(&self, level: &str) -> Result<(), String> {
        let hook = self.lock().level_hook.clone();
        let hook = hook.ok_or_else(|| {
            format!(
                "no log level control is configured, so `{level}` cannot be applied \
                 (wire one up with LogSink::on_level)"
            )
        })?;
        hook(level)?;
        let mut inner = self.lock();
        inner.level = Some(level.to_string());
        inner.muted = false;
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Render through the REPL's external printer, so lines land above the prompt.
    pub(crate) fn attach(&self, printer: Box<dyn ExternalPrinter + Send>) {
        let mut inner = self.lock();
        if inner.pinned {
            return;
        }
        inner.flush_partial();
        inner.target = Target::Printer(printer);
    }

    /// Drop the printer and fall back to stderr, for when the REPL exits.
    pub(crate) fn detach(&self) {
        let mut inner = self.lock();
        inner.flush_partial();
        if !inner.pinned {
            inner.target = Target::Stderr;
        }
    }

    /// Apply a `:log` argument. Returns the message to show the user.
    pub(crate) fn directive(&self, arg: &str) -> Result<String, String> {
        let arg = arg.trim();
        match arg {
            "" => Ok(self.lock().status()),
            "on" | "unmute" => {
                self.set_muted(false);
                Ok("logs: on".to_string())
            }
            "off" | "mute" => {
                self.set_muted(true);
                Ok("logs: off".to_string())
            }
            level => self
                .set_level(level)
                .map(|()| format!("log level: {level}")),
        }
    }
}

impl Inner {
    /// Buffer `buf`, emitting each line as it completes.
    fn push(&mut self, buf: &[u8]) {
        self.partial.extend_from_slice(buf);
        while let Some(i) = self.partial.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.partial.drain(..=i).collect();
            self.emit(&line[..line.len() - 1]);
        }
    }

    /// Emit whatever is buffered, even without a trailing newline.
    fn flush_partial(&mut self) {
        if self.partial.is_empty() {
            return;
        }
        let line = std::mem::take(&mut self.partial);
        self.emit(&line);
    }

    fn emit(&mut self, line: &[u8]) {
        if self.muted {
            return;
        }
        let text = String::from_utf8_lossy(line);
        let text = text.strip_suffix('\r').unwrap_or(&text);
        match &mut self.target {
            Target::Stderr => {
                let _ = writeln!(io::stderr(), "{text}");
            }
            Target::Writer(w) => {
                let _ = writeln!(w, "{text}");
                let _ = w.flush();
            }
            Target::Printer(p) => {
                let _ = p.print(format!("{text}\n"));
            }
        }
    }

    fn status(&self) -> String {
        let state = if self.muted { "off" } else { "on" };
        let mut out = format!("logs: {state}");
        if let Some(level) = &self.level {
            out.push_str(&format!(", level: {level}"));
        } else if self.level_hook.is_none() {
            out.push_str(" (level is controlled by the host application)");
        }
        out
    }
}

impl Write for LogSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.lock().push(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.lock().flush_partial();
        Ok(())
    }
}

/// Lets an `Arc<LogSink>` be used directly as a `MakeWriter`.
impl Write for &LogSink {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.lock().push(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.lock().flush_partial();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A writer that records what reached it, shared with the test.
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

    fn sink() -> (LogSink, Capture) {
        let cap = Capture::default();
        (LogSink::to_writer(cap.clone()), cap)
    }

    #[test]
    fn renders_whole_lines_as_they_arrive() {
        let (mut s, cap) = sink();
        s.write_all(b"INFO first\nWARN second\n").unwrap();
        assert_eq!(cap.lines(), vec!["INFO first", "WARN second"]);
    }

    #[test]
    fn assembles_a_line_split_across_writes() {
        let (mut s, cap) = sink();
        s.write_all(b"INFO ").unwrap();
        s.write_all(b"partial").unwrap();
        assert!(cap.lines().is_empty(), "nothing until the line completes");
        s.write_all(b" line\n").unwrap();
        assert_eq!(cap.lines(), vec!["INFO partial line"]);
    }

    #[test]
    fn flush_emits_a_line_without_a_trailing_newline() {
        let (mut s, cap) = sink();
        s.write_all(b"no newline").unwrap();
        s.flush().unwrap();
        assert_eq!(cap.lines(), vec!["no newline"]);
    }

    #[test]
    fn strips_carriage_returns_from_crlf_output() {
        let (mut s, cap) = sink();
        s.write_all(b"INFO windows\r\n").unwrap();
        assert_eq!(cap.lines(), vec!["INFO windows"]);
    }

    #[test]
    fn preserves_the_provider_formatting_verbatim() {
        let (mut s, cap) = sink();
        s.write_all(b"\x1b[32m INFO\x1b[0m app: hi field=1\n")
            .unwrap();
        assert_eq!(cap.lines(), vec!["\x1b[32m INFO\x1b[0m app: hi field=1"]);
    }

    #[test]
    fn muted_sink_discards_lines_but_still_accepts_writes() {
        let (mut s, cap) = sink();
        s.set_muted(true);
        assert_eq!(s.write(b"dropped\n").unwrap(), 8);
        assert!(cap.lines().is_empty());
        s.set_muted(false);
        s.write_all(b"kept\n").unwrap();
        assert_eq!(cap.lines(), vec!["kept"]);
    }

    #[test]
    fn clones_share_one_destination() {
        let (mut s, cap) = sink();
        let mut other = s.clone();
        s.write_all(b"from one\n").unwrap();
        other.write_all(b"from the other\n").unwrap();
        assert_eq!(cap.lines(), vec!["from one", "from the other"]);
    }

    #[test]
    fn mute_directive_toggles_rendering() {
        let (s, _) = sink();
        assert_eq!(s.directive("off").unwrap(), "logs: off");
        assert!(s.is_muted());
        assert_eq!(s.directive("on").unwrap(), "logs: on");
        assert!(!s.is_muted());
        assert_eq!(s.directive("mute").unwrap(), "logs: off");
        assert_eq!(s.directive("unmute").unwrap(), "logs: on");
    }

    #[test]
    fn bare_directive_reports_status() {
        let (s, _) = sink();
        assert!(s.directive("").unwrap().starts_with("logs: on"));
        s.set_muted(true);
        assert!(s.directive("").unwrap().starts_with("logs: off"));
    }

    #[test]
    fn level_directive_calls_the_hook_and_records_the_level() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorder = seen.clone();
        let s = LogSink::new().on_level(move |level| {
            recorder.lock().unwrap().push(level.to_string());
            Ok(())
        });

        assert_eq!(s.directive("debug").unwrap(), "log level: debug");
        assert_eq!(*seen.lock().unwrap(), vec!["debug"]);
        assert_eq!(s.level().as_deref(), Some("debug"));
        assert!(s.directive("").unwrap().contains("level: debug"));
    }

    #[test]
    fn setting_a_level_unmutes() {
        let s = LogSink::new().on_level(|_| Ok(()));
        s.set_muted(true);
        s.directive("info").unwrap();
        assert!(!s.is_muted(), "asking for a level implies wanting output");
    }

    #[test]
    fn a_rejected_level_surfaces_the_hook_error_and_is_not_recorded() {
        let s = LogSink::new().on_level(|level| Err(format!("unknown level: {level}")));
        assert_eq!(
            s.directive("shout"),
            Err("unknown level: shout".to_string())
        );
        assert_eq!(s.level(), None);
    }

    #[test]
    fn level_directive_without_a_hook_explains_itself() {
        let (s, _) = sink();
        let err = s.directive("debug").unwrap_err();
        assert!(err.contains("no log level control"), "got: {err}");
        assert!(err.contains("on_level"), "got: {err}");
    }

    #[test]
    fn a_pinned_writer_survives_repl_attach_and_detach() {
        let (mut s, cap) = sink();
        s.detach();
        s.write_all(b"still captured\n").unwrap();
        assert_eq!(cap.lines(), vec!["still captured"]);
    }

    #[test]
    fn detach_flushes_a_dangling_partial_line() {
        let (mut s, cap) = sink();
        s.write_all(b"mid-line").unwrap();
        s.detach();
        assert_eq!(cap.lines(), vec!["mid-line"]);
    }

    #[test]
    fn sink_is_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<LogSink>();
    }
}
