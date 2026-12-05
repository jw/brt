#![allow(dead_code)] // Remove this once you start using the code

use color_eyre::Result;
use crossterm::{
    cursor,
    event::{
        DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event as CrosstermEvent, EventStream, KeyEvent, KeyEventKind, MouseEvent,
    },
    terminal::{EnterAlternateScreen, LeaveAlternateScreen},
};
use futures::{FutureExt, StreamExt};
use ratatui::backend::CrosstermBackend as Backend;
use serde::{Deserialize, Serialize};
use std::{
    io::{stdout, Stdout},
    ops::{Deref, DerefMut},
    time::Duration,
};
use tokio::time::Instant;
use tokio::{
    sync::{
        mpsc::{self, UnboundedReceiver, UnboundedSender},
        watch,
    },
    task::JoinHandle,
    time::interval,
};
use tokio_util::sync::CancellationToken;
use tracing::error;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Event {
    Init,
    Quit,
    Error,
    Closed,
    Tick,
    Render,
    FocusGained,
    FocusLost,
    Paste(String),
    Key(KeyEvent),
    Mouse(MouseEvent),
    Resize(u16, u16),
    Update(Duration),
}

pub struct Tui {
    pub terminal: ratatui::Terminal<Backend<Stdout>>,
    pub task: JoinHandle<()>,
    pub cancellation_token: CancellationToken,
    pub event_rx: UnboundedReceiver<Event>,
    pub event_tx: UnboundedSender<Event>,
    pub frame_rate: f64,
    pub tick_rate: f64,
    pub update_rate: f64,
    // Lets the update rate be retargeted while the event loop is already
    // running (see `set_update_rate`), unlike `tick_rate`/`frame_rate`
    // which are only ever read once, at `start()`.
    update_rate_tx: watch::Sender<f64>,
    pub mouse: bool,
    pub paste: bool,
}

impl Tui {
    pub fn new() -> Result<Self> {
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let (update_rate_tx, _) = watch::channel(5.0);
        Ok(Self {
            terminal: ratatui::Terminal::new(Backend::new(stdout()))?,
            task: tokio::spawn(async {}),
            cancellation_token: CancellationToken::new(),
            event_rx,
            event_tx,
            frame_rate: 60.0,
            tick_rate: 4.0,
            update_rate: 5.0,
            update_rate_tx,
            mouse: false,
            paste: false,
        })
    }

    pub fn tick_rate(mut self, tick_rate: f64) -> Self {
        self.tick_rate = tick_rate;
        self
    }

    pub fn frame_rate(mut self, frame_rate: f64) -> Self {
        self.frame_rate = frame_rate;
        self
    }

    pub fn update_rate(mut self, update_rate: f64) -> Self {
        self.update_rate = update_rate;
        let _ = self.update_rate_tx.send(update_rate);
        self
    }

    /// Retargets the running event loop's update interval without
    /// restarting it.
    pub fn set_update_rate(&self, update_rate: f64) {
        let _ = self.update_rate_tx.send(update_rate);
    }

    pub fn mouse(mut self, mouse: bool) -> Self {
        self.mouse = mouse;
        self
    }

    pub fn paste(mut self, paste: bool) -> Self {
        self.paste = paste;
        self
    }

    pub fn start(&mut self) {
        self.cancel(); // Cancel any existing task
        self.cancellation_token = CancellationToken::new();
        let event_loop = Self::event_loop(
            self.event_tx.clone(),
            self.cancellation_token.clone(),
            self.tick_rate,
            self.frame_rate,
            self.update_rate_tx.subscribe(),
        );
        self.task = tokio::spawn(async {
            event_loop.await;
        });
    }

    async fn event_loop(
        event_tx: UnboundedSender<Event>,
        cancellation_token: CancellationToken,
        tick_rate: f64,
        frame_rate: f64,
        mut update_rate_rx: watch::Receiver<f64>,
    ) {
        let mut event_stream = EventStream::new();
        let mut tick_interval = interval(Duration::from_secs_f64(1.0 / tick_rate));
        let mut render_interval = interval(Duration::from_secs_f64(1.0 / frame_rate));
        let mut component_interval =
            interval(Duration::from_secs_f64(1.0 / *update_rate_rx.borrow()));

        let mut last = Instant::now();

        // if this fails, then it's likely a bug in the calling code
        event_tx
            .send(Event::Init)
            .expect("failed to send init event");

        loop {
            let event = tokio::select! {
                _ = cancellation_token.cancelled() => {
                    break;
                }
                _ = tick_interval.tick() => Event::Tick,
                _ = render_interval.tick() => Event::Render,
                instant = component_interval.tick() => {
                    // info!("component instant: {:?}", instant);
                    let event = Event::Update(instant.duration_since(last));
                    last = Instant::now();
                    event
                },
                Ok(()) = update_rate_rx.changed() => {
                    component_interval = interval(Duration::from_secs_f64(1.0 / *update_rate_rx.borrow()));
                    continue;
                }
                crossterm_event = event_stream.next().fuse() => match crossterm_event {
                    Some(Ok(event)) => match event {
                        CrosstermEvent::Key(key) if key.kind == KeyEventKind::Press => Event::Key(key),
                        CrosstermEvent::Mouse(mouse) => Event::Mouse(mouse),
                        CrosstermEvent::Resize(x, y) => Event::Resize(x, y),
                        CrosstermEvent::FocusLost => Event::FocusLost,
                        CrosstermEvent::FocusGained => Event::FocusGained,
                        CrosstermEvent::Paste(s) => Event::Paste(s),
                        _ => continue, // ignore other events
                    }
                    Some(Err(e)) => {
                        error!("crossterm event stream error: {e:?}");
                        Event::Error
                    }
                    None => break, // the event stream has stopped and will not produce any more events
                },
            };
            if event_tx.send(event).is_err() {
                // the receiver has been dropped, so there's no point in continuing the loop
                break;
            }
        }
        cancellation_token.cancel();
    }

    pub async fn stop(&mut self) -> Result<()> {
        self.cancel();
        wait_for_task(&mut self.task).await;
        Ok(())
    }

    pub fn enter(&mut self) -> Result<()> {
        crossterm::terminal::enable_raw_mode()?;
        crossterm::execute!(stdout(), EnterAlternateScreen, cursor::Hide)?;
        if self.mouse {
            crossterm::execute!(stdout(), EnableMouseCapture)?;
        }
        if self.paste {
            crossterm::execute!(stdout(), EnableBracketedPaste)?;
        }
        self.start();
        Ok(())
    }

    pub async fn exit(&mut self) -> Result<()> {
        self.stop().await?;
        self.restore_terminal()
    }

    /// Restores the terminal to its normal mode, without waiting for the
    /// background event task to finish. Used by [`exit`](Self::exit) on the
    /// normal shutdown path, and directly by callers (panic hook, `Drop`)
    /// that can't await the graceful [`stop`](Self::stop).
    pub fn restore_terminal(&mut self) -> Result<()> {
        if crossterm::terminal::is_raw_mode_enabled()? {
            self.flush()?;
            if self.paste {
                crossterm::execute!(stdout(), DisableBracketedPaste)?;
            }
            if self.mouse {
                crossterm::execute!(stdout(), DisableMouseCapture)?;
            }
            crossterm::execute!(stdout(), LeaveAlternateScreen, cursor::Show)?;
            crossterm::terminal::disable_raw_mode()?;
        }
        Ok(())
    }

    pub fn cancel(&self) {
        self.cancellation_token.cancel();
    }

    pub async fn suspend(&mut self) -> Result<()> {
        self.exit().await?;
        #[cfg(not(windows))]
        signal_hook::low_level::raise(signal_hook::consts::signal::SIGTSTP)?;
        Ok(())
    }

    pub fn resume(&mut self) -> Result<()> {
        self.enter()?;
        Ok(())
    }

    pub async fn next_event(&mut self) -> Option<Event> {
        self.event_rx.recv().await
    }
}

async fn wait_for_task(task: &mut JoinHandle<()>) {
    if task.is_finished() {
        return;
    }
    if tokio::time::timeout(Duration::from_millis(100), &mut *task)
        .await
        .is_err()
    {
        task.abort();
        error!("Failed to abort task in 100 milliseconds for unknown reason");
    }
}

impl Deref for Tui {
    type Target = ratatui::Terminal<Backend<Stdout>>;

    fn deref(&self) -> &Self::Target {
        &self.terminal
    }
}

impl DerefMut for Tui {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.terminal
    }
}

/// Leaves raw mode, the alternate screen, mouse capture, and bracketed
/// paste, without needing a live [`Tui`] instance. Disabling a mode that
/// was never enabled is a no-op, so this is safe to call from a panic hook
/// that doesn't know what state the terminal was left in — and unlike
/// [`Tui::new`], it doesn't spawn a task, which would itself panic if
/// called from outside a Tokio runtime.
pub fn restore_terminal() -> Result<()> {
    if crossterm::terminal::is_raw_mode_enabled()? {
        crossterm::execute!(
            stdout(),
            DisableBracketedPaste,
            DisableMouseCapture,
            LeaveAlternateScreen,
            cursor::Show
        )?;
        crossterm::terminal::disable_raw_mode()?;
    }
    Ok(())
}

impl Drop for Tui {
    fn drop(&mut self) {
        self.cancel();
        if let Err(err) = self.restore_terminal() {
            error!("Unable to exit Terminal: {:?}", err);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn wait_for_task_does_not_busy_wait_the_executor() {
        let mut task = tokio::spawn(async {});

        let started = std::time::Instant::now();
        wait_for_task(&mut task).await;
        let elapsed = started.elapsed();

        assert!(
            elapsed < Duration::from_millis(50),
            "wait_for_task took {elapsed:?}, which suggests it busy-waits on a real-time \
             sleep instead of awaiting the task"
        );
    }

    #[tokio::test]
    async fn wait_for_task_is_safe_to_call_again_on_an_already_finished_task() {
        let mut task = tokio::spawn(async {});

        wait_for_task(&mut task).await;
        // Mirrors Tui::stop being called explicitly and then again via Tui::exit.
        wait_for_task(&mut task).await;
    }
}
