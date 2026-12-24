use clap::Parser;

// Ticks/frames/updates per second. Below `MIN_RATE`, `1.0 / rate` overflows
// `Duration` (whose max is ~1.8e19 seconds; see issue #90); above
// `MAX_RATE`, it rounds to a zero `Duration`, which `tokio::time::interval`
// then panics on with "`period` must be non-zero". Both bounds have
// enormous headroom versus any rate a real terminal UI would ever use, so
// this also doubles as a sanity check rather than just a panic guard.
const MIN_RATE: f64 = 0.001;
const MAX_RATE: f64 = 10_000.0;

/// `clap` value parser for the rate flags: parses `raw` as an `f64` and
/// rejects it unless it falls within `[MIN_RATE, MAX_RATE]` (see the
/// comment on those constants for why).
fn positive_range(raw: &str) -> Result<f64, String> {
    let value: f64 = raw.parse().map_err(|_| format!("`{raw}` isn't a number"))?;
    if (MIN_RATE..=MAX_RATE).contains(&value) {
        Ok(value)
    } else {
        Err(format!(
            "must be between {MIN_RATE} and {MAX_RATE}, got `{raw}`"
        ))
    }
}

#[derive(Parser, Debug)]
#[command(author, version = version(), about)]
pub struct Cli {
    /// Tick rate, i.e. number of ticks per second (0.001 to 10000)
    #[arg(short, long, value_name = "FLOAT", default_value_t = 1.0, value_parser = positive_range)]
    pub tick_rate: f64,

    /// Frame rate, i.e. number of frames per second (0.001 to 10000)
    #[arg(short, long, value_name = "FLOAT", default_value_t = 30.0, value_parser = positive_range)]
    pub frame_rate: f64,

    /// Update rate, i.e. number of data refreshes per second (0.001 to
    /// 10000) [default: from `update_ms` in the config]
    #[arg(short, long, value_name = "FLOAT", value_parser = positive_range)]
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
    use clap::CommandFactory;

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

    // A rate this large makes `1.0 / rate` round to a zero `Duration`,
    // which `Duration::try_from_secs_f64` accepts (it's a valid, if
    // useless, duration) but `tokio::time::interval` then panics on with
    // "`period` must be non-zero".
    #[test]
    fn an_extremely_large_tick_rate_is_rejected_instead_of_crashing_later() {
        assert!(Cli::try_parse_from(["brt", "--tick-rate", "2000000000"]).is_err());
    }

    #[test]
    fn a_tick_rate_right_at_the_minimum_is_accepted() {
        assert!(Cli::try_parse_from(["brt", "--tick-rate", "0.001"]).is_ok());
    }

    #[test]
    fn a_tick_rate_just_below_the_minimum_is_rejected() {
        assert!(Cli::try_parse_from(["brt", "--tick-rate", "0.0009"]).is_err());
    }

    #[test]
    fn a_tick_rate_right_at_the_maximum_is_accepted() {
        assert!(Cli::try_parse_from(["brt", "--tick-rate", "10000"]).is_ok());
    }

    #[test]
    fn a_tick_rate_just_above_the_maximum_is_rejected() {
        assert!(Cli::try_parse_from(["brt", "--tick-rate", "10000.1"]).is_err());
    }

    #[test]
    fn update_rate_is_unset_by_default_so_the_config_applies() {
        assert_eq!(Cli::parse_from(["brt"]).update_rate, None);
    }

    #[test]
    fn update_rate_of_zero_is_rejected_instead_of_crashing_later() {
        assert!(Cli::try_parse_from(["brt", "--update-rate", "0"]).is_err());
    }

    #[test]
    fn help_text_documents_the_accepted_rate_range_for_every_rate_flag() {
        let help = Cli::command().render_long_help().to_string();
        let blocks: Vec<&str> = help.split("\n\n").collect();

        for flag in ["--tick-rate", "--frame-rate", "--update-rate"] {
            let block = blocks
                .iter()
                .find(|block| block.contains(flag))
                .unwrap_or_else(|| panic!("no help block found for {flag}"));
            assert!(
                block.contains(&MIN_RATE.to_string()) && block.contains(&MAX_RATE.to_string()),
                "expected {flag}'s help to document the accepted range ({MIN_RATE} to {MAX_RATE}), got {block:?}"
            );
        }
    }
}
