//! `tracing` setup: logs to a file always, and additionally into an
//! in-memory [`LogBuffer`] when running with `--debug`, for the debug
//! panel to display.

use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Mutex};

use color_eyre::Result;
use tracing_error::ErrorLayer;
use tracing_subscriber::{fmt, prelude::*, EnvFilter};

use crate::config;

const LOG_BUFFER_CAPACITY: usize = 200;

lazy_static::lazy_static! {
    pub static ref LOG_ENV: String = format!("{}_LOG_LEVEL", config::PROJECT_NAME.clone());
    pub static ref LOG_FILE: String = format!("{}.log", env!("CARGO_PKG_NAME"));
    pub static ref LOG_BUFFER: LogBuffer = LogBuffer::new(LOG_BUFFER_CAPACITY);
}

/// Sets up global `tracing` logging: always to a file in the data
/// directory, and additionally into [`LOG_BUFFER`] when `debug` is true.
/// Must be called once, before any `tracing` macros are used.
pub fn init(debug: bool) -> Result<()> {
    let directory = config::get_data_dir();
    std::fs::create_dir_all(directory.clone())?;
    let log_path = directory.join(LOG_FILE.clone());
    let log_file = std::fs::File::create(log_path)?;
    let default_level = if debug {
        tracing::Level::DEBUG
    } else {
        tracing::Level::INFO
    };
    let env_filter = EnvFilter::builder().with_default_directive(default_level.into());
    // If the `RUST_LOG` environment variable is set, use that as the default, otherwise use the
    // value of the `LOG_ENV` environment variable. If the `LOG_ENV` environment variable contains
    // errors, then this will return an error.
    let env_filter = env_filter
        .try_from_env()
        .or_else(|_| env_filter.with_env_var(LOG_ENV.clone()).from_env())?;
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
            .with_writer(LOG_BUFFER.clone())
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
pub struct LogBuffer(Arc<Mutex<VecDeque<String>>>);

impl LogBuffer {
    fn new(capacity: usize) -> Self {
        Self(Arc::new(Mutex::new(VecDeque::with_capacity(capacity))))
    }

    pub fn lines(&self) -> Vec<String> {
        self.0.lock().unwrap().iter().cloned().collect()
    }
}

impl Default for LogBuffer {
    fn default() -> Self {
        LOG_BUFFER.clone()
    }
}

impl io::Write for LogBuffer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let line = String::from_utf8_lossy(buf).trim_end().to_string();
        let mut lines = self.0.lock().unwrap();
        lines.push_back(line);
        while lines.len() > LOG_BUFFER_CAPACITY {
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

    #[test]
    fn write_trims_to_capacity_dropping_the_oldest_lines() {
        let mut buffer = LogBuffer::new(LOG_BUFFER_CAPACITY);

        // One write_all call per line, matching how tracing_subscriber's
        // fmt layer actually calls this Writer: the whole formatted line
        // at once, not piece-by-piece like `writeln!` would.
        for i in 0..(LOG_BUFFER_CAPACITY + 5) {
            buffer.write_all(format!("line {i}\n").as_bytes()).unwrap();
        }

        let lines = buffer.lines();
        assert_eq!(lines.len(), LOG_BUFFER_CAPACITY);
        assert_eq!(
            lines.first(),
            Some(&"line 5".to_string()),
            "the oldest 5 lines should have been dropped"
        );
        assert_eq!(
            lines.last(),
            Some(&format!("line {}", LOG_BUFFER_CAPACITY + 4))
        );
    }
}
