//! `tracing` setup: logs to a file always, and additionally into an
//! in-memory [`LogBuffer`] when running with `--debug`, for the debug
//! panel to display.
//!
//! See `CLAUDE.md`'s "Logging Conventions" section (and `DEVELOPMENT.md`'s
//! "Logging" section for the fuller rationale) for the level/message-style
//! rules every `tracing` call site in this crate should follow.

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex, OnceLock};

use color_eyre::Result;
use tracing_error::ErrorLayer;
use tracing_subscriber::{fmt, prelude::*, EnvFilter};

use crate::config;

const LOG_BUFFER_CAPACITY_LINES: usize = 200;

/// Name of the env var that overrides the log level (e.g. `BRT_LOG_LEVEL`).
fn log_env() -> &'static str {
    static LOG_ENV: OnceLock<String> = OnceLock::new();
    LOG_ENV.get_or_init(|| format!("{}_LOG_LEVEL", config::project_name()))
}

/// Log file name within the data dir (e.g. `brt.log`).
fn log_file() -> &'static str {
    static LOG_FILE: OnceLock<String> = OnceLock::new();
    LOG_FILE.get_or_init(|| format!("{}.log", env!("CARGO_PKG_NAME")))
}

/// The process-wide [`LogBuffer`] every `fmt::layer()` falls back to.
fn log_buffer() -> &'static LogBuffer {
    static LOG_BUFFER: OnceLock<LogBuffer> = OnceLock::new();
    LOG_BUFFER.get_or_init(|| LogBuffer::new(LOG_BUFFER_CAPACITY_LINES))
}

/// Sets up global `tracing` logging: always to a file in the data
/// directory, and additionally into the shared [`LogBuffer`] when `debug`
/// is true. Must be called once, before any `tracing` macros are used.
pub fn init(debug: bool) -> Result<()> {
    let directory = config::get_data_dir();
    std::fs::create_dir_all(directory.clone())?;
    let log_path = directory.join(log_file());
    let log_file = std::fs::File::create(log_path)?;
    let default_level = if debug {
        tracing::Level::DEBUG
    } else {
        tracing::Level::INFO
    };
    let env_filter = EnvFilter::builder().with_default_directive(default_level.into());
    // If the `RUST_LOG` environment variable is set, use that as the default, otherwise use the
    // value of the `log_env()` environment variable. If that environment variable contains
    // errors, then this will return an error.
    let env_filter = env_filter
        .try_from_env()
        .or_else(|_| env_filter.with_env_var(log_env()).from_env())?;
    let file_subscriber = fmt::layer()
        .with_file(true)
        .with_line_number(true)
        .with_writer(log_file)
        .with_target(false)
        .with_ansi(false)
        .with_filter(env_filter.clone());
    // The debug panel that reads this buffer can only ever be shown when
    // `debug` is true, so there's no point paying for it otherwise.
    let buffer_subscriber = debug.then(|| {
        fmt::layer()
            .with_writer(log_buffer().clone())
            .with_target(false)
            .with_ansi(false)
            .with_filter(env_filter)
    });
    tracing_subscriber::registry()
        .with(file_subscriber)
        .with(buffer_subscriber)
        .with(ErrorLayer::default())
        .try_init()?;
    Ok(())
}

/// An in-memory ring buffer of recent log lines, for the debug panel
/// (`components::debug::DebugPanel`) to display. Reading the log file
/// instead would mean re-opening and re-reading it every frame.
#[derive(Clone)]
pub struct LogBuffer {
    lines: Arc<Mutex<VecDeque<String>>>,
    capacity: usize,
}

impl LogBuffer {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            lines: Arc::new(Mutex::new(VecDeque::with_capacity(capacity))),
            capacity,
        }
    }

    pub fn lines(&self) -> Vec<String> {
        self.lines.lock().unwrap().iter().cloned().collect()
    }
}

impl Default for LogBuffer {
    fn default() -> Self {
        log_buffer().clone()
    }
}

impl io::Write for LogBuffer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let line = String::from_utf8_lossy(buf).trim_end().to_string();
        let mut lines = self.lines.lock().unwrap();
        lines.push_back(line);
        while lines.len() > self.capacity {
            lines.pop_front();
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> fmt::MakeWriter<'a> for LogBuffer {
    type Writer = LogBuffer;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tracing_subscriber::fmt::MakeWriter;

    // `init()` resolves its data directory from the `BRT_DATA` env var via
    // `config::get_data_dir()`, cached for the rest of the process by a
    // `OnceLock`. Point it at an empty temp dir before the one test below
    // that calls `init()`, so it doesn't depend on, or write into, whatever
    // real data directory happens to exist on the machine running `cargo
    // test` (mirrors config.rs's `use_isolated_config_dir`).
    fn use_isolated_data_dir() -> std::path::PathBuf {
        static INIT: std::sync::Once = std::sync::Once::new();
        let dir = std::env::temp_dir().join("brt-test-logging-data");
        INIT.call_once(|| {
            std::fs::create_dir_all(&dir).unwrap();
            std::env::set_var("BRT_DATA", &dir);
        });
        dir
    }

    #[test]
    fn flush_is_a_noop_that_succeeds() {
        let mut buffer = LogBuffer::new(LOG_BUFFER_CAPACITY_LINES);

        buffer.flush().unwrap();
    }

    #[test]
    fn make_writer_shares_the_same_backing_buffer() {
        let buffer = LogBuffer::new(LOG_BUFFER_CAPACITY_LINES);

        buffer
            .make_writer()
            .write_all(b"from the writer\n")
            .unwrap();

        assert_eq!(buffer.lines(), vec!["from the writer".to_string()]);
    }

    #[test]
    fn default_returns_the_shared_global_log_buffer() {
        // `LogBuffer::default()` must hand back a handle to the one global
        // `log_buffer()` (so every `fmt::layer()` that falls back to it
        // shares the debug panel's buffer), not a fresh, independent one.
        LogBuffer::default()
            .write_all(b"default-returns-the-shared-global-log-buffer marker\n")
            .unwrap();

        assert!(log_buffer()
            .lines()
            .iter()
            .any(|line| line.contains("default-returns-the-shared-global-log-buffer")));
    }

    #[test]
    fn init_writes_to_both_the_log_file_and_the_debug_buffer() {
        let data_dir = use_isolated_data_dir();

        // `try_init()` installs the global `tracing` subscriber, which can
        // only succeed once per process; this is the only test allowed to
        // call `init()`.
        init(true).unwrap();

        tracing::info!("init-writes-to-both-the-log-file-and-the-debug-buffer marker");

        let contents = std::fs::read_to_string(data_dir.join(log_file())).unwrap();
        assert!(contents.contains("init-writes-to-both-the-log-file-and-the-debug-buffer"));
        assert!(log_buffer().lines().iter().any(|line| {
            line.contains("init-writes-to-both-the-log-file-and-the-debug-buffer")
        }));
    }

    #[test]
    fn write_trims_to_capacity_dropping_the_oldest_lines() {
        let mut buffer = LogBuffer::new(LOG_BUFFER_CAPACITY_LINES);

        // One write_all call per line, matching how tracing_subscriber's
        // fmt layer actually calls this Writer: the whole formatted line
        // at once, not piece-by-piece like `writeln!` would.
        for i in 0..(LOG_BUFFER_CAPACITY_LINES + 5) {
            buffer.write_all(format!("line {i}\n").as_bytes()).unwrap();
        }

        let lines = buffer.lines();
        assert_eq!(lines.len(), LOG_BUFFER_CAPACITY_LINES);
        assert_eq!(
            lines.first(),
            Some(&"line 5".to_string()),
            "the oldest 5 lines should have been dropped"
        );
        assert_eq!(
            lines.last(),
            Some(&format!("line {}", LOG_BUFFER_CAPACITY_LINES + 4))
        );
    }

    #[test]
    fn write_trims_to_the_instance_s_own_capacity_not_the_global_constant() {
        let mut buffer = LogBuffer::new(5);

        for i in 0..10 {
            buffer.write_all(format!("line {i}\n").as_bytes()).unwrap();
        }

        let lines = buffer.lines();
        assert_eq!(
            lines.len(),
            5,
            "a LogBuffer::new(5) should trim at 5 lines, not LOG_BUFFER_CAPACITY_LINES"
        );
        assert_eq!(lines.first(), Some(&"line 5".to_string()));
        assert_eq!(lines.last(), Some(&"line 9".to_string()));
    }
}
