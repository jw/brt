use clap::Parser;
use std::time::Duration;

// A zero, negative, infinite or NaN rate turns into a non-finite
// `Duration` in tui.rs's `interval()` calls, which panics (issue: "brt
// --tick-rate 0 crashes brt"). An extremely small positive rate has the
// same effect from the other direction: `1.0 / rate` overflows `Duration`
// (whose max is ~1.8e19 seconds; see issue #90). Reject both here instead,
// with a normal clap error, before the app starts.
fn positive_finite(raw: &str) -> Result<f64, String> {
    let value: f64 = raw.parse().map_err(|_| format!("`{raw}` isn't a number"))?;
    if value > 0.0 && value.is_finite() && Duration::try_from_secs_f64(1.0 / value).is_ok() {
        Ok(value)
    } else {
        Err(format!(
            "must be a positive, finite number not too close to 0, got `{raw}`"
        ))
    }
}

#[derive(Parser, Debug)]
#[command(author, version = version(), about)]
pub struct Cli {
    /// Tick rate, i.e. number of ticks per second
    #[arg(short, long, value_name = "FLOAT", default_value_t = 1.0, value_parser = positive_finite)]
    pub tick_rate: f64,

    /// Frame rate, i.e. number of frames per second
    #[arg(short, long, value_name = "FLOAT", default_value_t = 30.0, value_parser = positive_finite)]
    pub frame_rate: f64,

    /// Update rate, i.e. number of data refreshes per second
    /// [default: from `update_ms` in the config]
    #[arg(short, long, value_name = "FLOAT", value_parser = positive_finite)]
    pub update_rate: Option<f64>,
}

// `cargo install` builds from the crates.io tarball, which never contains a
// `.git` directory, so vergen can't populate VERGEN_GIT_DESCRIBE there — it
// emits the env var as an empty string rather than leaving it unset (see
// issue #60). Treat both "unset" and "empty" as "not available" and just
// omit the suffix instead of showing a placeholder (see issue #62).
pub fn version() -> String {
    match option_env!("VERGEN_GIT_DESCRIBE") {
        Some(git_describe) if !git_describe.is_empty() => {
            format!("{} ({git_describe})", env!("CARGO_PKG_VERSION"))
        }
        _ => env!("CARGO_PKG_VERSION").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_tick_rate_lets_the_key_combo_buffer_time_out_within_a_second() {
        let cli = Cli::parse_from(["brt"]);
        assert!(
            cli.tick_rate >= 1.0,
            "tick_rate defaulted to {}, which clears the multi-key combo buffer only once every {:.0} seconds",
            cli.tick_rate,
            1.0 / cli.tick_rate
        );
    }

    #[test]
    fn tick_rate_of_zero_is_rejected_instead_of_crashing_later() {
        assert!(Cli::try_parse_from(["brt", "--tick-rate", "0"]).is_err());
    }

    // Regression test for https://github.com/jw/brt/issues/90: a tiny
    // positive tick rate is accepted by the old `value > 0.0 &&
    // value.is_finite()` check, but `1.0 / tick_rate` overflows `Duration`
    // (whose max is ~1.8e19 seconds), panicking later in tui.rs instead of
    // being rejected here.
    #[test]
    fn an_extremely_small_tick_rate_is_rejected_instead_of_crashing_later() {
        assert!(Cli::try_parse_from(["brt", "--tick-rate", "1e-300"]).is_err());
    }

    #[test]
    fn update_rate_is_unset_by_default_so_the_config_applies() {
        assert_eq!(Cli::parse_from(["brt"]).update_rate, None);
    }

    #[test]
    fn update_rate_of_zero_is_rejected_instead_of_crashing_later() {
        assert!(Cli::try_parse_from(["brt", "--update-rate", "0"]).is_err());
    }
}
