use clap::Parser;
use cli::Cli;
use color_eyre::Result;

use crate::app::App;

mod action;
mod app;
mod cli;
mod components;
mod config;
mod errors;
mod logging;
mod tui;

#[tokio::main]
async fn main() -> Result<()> {
    errors::init()?;

    // `Cli::parse()` handles `--help`/`--version` by printing and exiting
    // on the spot; it must run before `Config::new()`/`logging::init()`,
    // which both have real filesystem side effects (creating the config
    // dir, truncating `brt.log`) that a purely informational flag
    // shouldn't trigger (issue #89).
    let args = Cli::parse();

    let config = crate::config::Config::new()?;
    logging::init(config.config.debug)?;

    // `--update-rate` wins over `update_ms` from the config when given.
    let update_rate = args
        .update_rate
        .unwrap_or(1000.0 / config.config.update_ms as f64);
    let mut app = App::new(args.tick_rate, args.frame_rate, update_rate, config)?;
    app.run().await?;
    Ok(())
}
