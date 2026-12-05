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
    crate::errors::init()?;

    let config = crate::config::Config::new()?;
    crate::logging::init(config.config.debug)?;

    let args = Cli::parse();
    let mut app = App::new(args.tick_rate, args.frame_rate, args.update_rate, config)?;
    app.run().await?;
    Ok(())
}
