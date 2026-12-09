use std::env;

use color_eyre::Result;
use tracing::error;

/// Installs a panic hook that restores the terminal, logs the panic via `tracing`,
/// then shows a full backtrace in debug builds or a friendly crash report in release builds.
pub fn init() -> Result<()> {
    let (panic_hook, eyre_hook) = color_eyre::config::HookBuilder::default()
        .panic_section(format!(
            "This is a bug. Consider reporting it at {}",
            env!("CARGO_PKG_REPOSITORY")
        ))
        .capture_span_trace_by_default(false)
        .display_location_section(false)
        .display_env_section(false)
        .into_hooks();
    eyre_hook.install()?;
    std::panic::set_hook(Box::new(move |panic_info| {
        if let Err(r) = crate::tui::restore_terminal() {
            error!("Unable to exit Terminal: {:?}", r);
        }

        let msg = format!("{}", panic_hook.panic_report(panic_info));
        error!("Error: {}", strip_ansi_escapes::strip_str(msg));

        #[cfg(not(debug_assertions))]
        {
            // Release builds show a short, friendly message instead of a
            // raw stack trace; the trace itself still went to brt.log above.
            use human_panic::{handle_dump, metadata, print_msg};
            let metadata = metadata!();
            let file_path = handle_dump(&metadata, panic_info);
            print_msg(file_path, &metadata)
                .expect("human-panic: printing error message to console failed");
        }

        #[cfg(debug_assertions)]
        {
            // Debug builds get the full stacktrace on screen instead.
            better_panic::Settings::auto()
                .most_recent_first(false)
                .lineno_suffix(true)
                .verbosity(better_panic::Verbosity::Full)
                .create_panic_handler()(panic_info);
        }

        std::process::exit(libc::EXIT_FAILURE);
    }));
    Ok(())
}

/// Similar to the `std::dbg!` macro, but generates `tracing` events rather
/// than printing to stdout.
///
/// By default, the verbosity level for the generated events is `DEBUG`, but
/// this can be customized.
#[macro_export]
macro_rules! trace_dbg {
        (target: $target:expr, level: $level:expr, $ex:expr) => {
            {
                match $ex {
                        value => {
                                tracing::event!(target: $target, $level, ?value, stringify!($ex));
                                value
                        }
                }
            }
        };
        (level: $level:expr, $ex:expr) => {
                trace_dbg!(target: module_path!(), level: $level, $ex)
        };
        (target: $target:expr, $ex:expr) => {
                trace_dbg!(target: $target, level: tracing::Level::DEBUG, $ex)
        };
        ($ex:expr) => {
                trace_dbg!(level: tracing::Level::DEBUG, $ex)
        };
}

// `init()` itself isn't covered by a test: it installs the process-wide
// panic hook and `color_eyre`'s error hook, each only installable once per
// process, and the hook it installs ends with `std::process::exit`. Calling
// it from a test would hijack every later panic in the same test binary —
// including an unrelated test's assertion failure — into that hook's
// `process::exit`, killing the whole `cargo test`/`cargo llvm-cov` run
// instead of reporting a clean failure.
#[cfg(test)]
mod tests {
    #[test]
    fn trace_dbg_returns_the_value_of_the_expression_unchanged() {
        assert_eq!(trace_dbg!(2 + 2), 4);
    }

    #[test]
    fn trace_dbg_with_an_explicit_level_returns_the_value_unchanged() {
        assert_eq!(trace_dbg!(level: tracing::Level::INFO, "hello"), "hello");
    }

    #[test]
    fn trace_dbg_with_an_explicit_target_and_level_returns_the_value_unchanged() {
        assert_eq!(
            trace_dbg!(target: "custom-target", level: tracing::Level::WARN, 7),
            7
        );
    }

    #[test]
    fn trace_dbg_evaluates_the_expression_exactly_once() {
        let calls = std::cell::Cell::new(0);
        let next = || {
            calls.set(calls.get() + 1);
            calls.get()
        };

        // The macro binds `$ex` once via `match $ex { value => ... }` and
        // then both logs and returns `value`; if a future edit made it
        // substitute `$ex` textually in two places instead, this would
        // return 1 but leave `calls` at 2.
        let result = trace_dbg!(next());

        assert_eq!(result, 1);
        assert_eq!(calls.get(), 1);
    }
}
