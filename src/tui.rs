//! Terminal lifecycle and event loop: wraps ratatui + crossterm in [`Tui`],
//! which drives a background task that turns ticks, renders, data-update
//! intervals, and crossterm input into a single [`Event`] stream.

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

/// Sent by [`Tui`]'s background event loop and consumed via
/// [`Tui::next_event`]. `Tick`/`Render`/`Update` are the three independent
/// clocks (app-logic, draw, data-refresh); the rest wrap crossterm input.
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

/// Owns the ratatui terminal and the background task that feeds it
/// [`Event`]s. Derefs to the inner `Terminal`, so it can be used anywhere
/// one is expected.
pub struct Tui {
    /// The underlying ratatui terminal; `Tui` derefs to this.
    pub terminal: ratatui::Terminal<Backend<Stdout>>,
    /// Handle to the spawned [`event_loop`](Self::event_loop) task.
    pub task: JoinHandle<()>,
    /// Signals the running `event_loop` to stop.
    pub cancellation_token: CancellationToken,
    /// Receives the [`Event`]s `event_loop` sends; drained by [`next_event`](Self::next_event).
    pub event_rx: UnboundedReceiver<Event>,
    /// Cloned into `event_loop` so it can send [`Event`]s back here.
    pub event_tx: UnboundedSender<Event>,
    /// Draw rate in Hz; read once, at [`start`](Self::start).
    pub frame_rate: f64,
    /// App-logic tick rate in Hz; read once, at [`start`](Self::start).
    pub tick_rate: f64,
    /// Data-refresh rate in Hz, as set at construction time.
    pub update_rate: f64,
    // Lets the update rate be retargeted while the event loop is already
    // running (see `set_update_rate`), unlike `tick_rate`/`frame_rate`
    // which are only ever read once, at `start()`.
    update_rate_tx: watch::Sender<f64>,
    /// Whether to enable crossterm mouse capture on [`enter`](Self::enter).
    pub mouse: bool,
    /// Whether to enable crossterm bracketed paste on [`enter`](Self::enter).
    pub paste: bool,
}

impl Tui {
    /// Builds a `Tui` with default rates (tick 4Hz, render 60Hz, update
    /// 5Hz) and mouse/paste capture off; chain the builder methods below
    /// to customize before calling [`enter`](Self::enter).
    pub fn new() -> Result<Self> {
        Self::with_terminal(ratatui::Terminal::new(Backend::new(stdout()))?)
    }

    /// Builds a `Tui` like [`new`](Self::new), but with a fixed-size
    /// viewport instead of querying the real terminal size. There's no
    /// real tty in a headless test run, and crossterm's fallback for that
    /// (spawning `tput`) fails there too, since `$TERM` is unset, so
    /// `Terminal::new` can't succeed at all; `Viewport::Fixed` sidesteps
    /// the query (and the same query `Terminal::draw`'s autoresize would
    /// otherwise repeat) entirely, by not needing to know the real size.
    #[cfg(test)]
    pub(crate) fn new_for_test() -> Result<Self> {
        Self::with_terminal(ratatui::Terminal::with_options(
            Backend::new(stdout()),
            ratatui::TerminalOptions {
                viewport: ratatui::Viewport::Fixed(ratatui::layout::Rect::new(0, 0, 80, 24)),
            },
        )?)
    }

    fn with_terminal(terminal: ratatui::Terminal<Backend<Stdout>>) -> Result<Self> {
        let (event_tx, event_rx) = mpsc::unbounded_channel();
        let (update_rate_tx, _) = watch::channel(5.0);
        Ok(Self {
            terminal,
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
        // `send` is a no-op on a closed channel, and the channel has no
        // receiver until `start()` subscribes; builder calls like this one
        // happen before that, so this must use `send_replace`, which sets
        // the value unconditionally.
        self.update_rate_tx.send_replace(update_rate);
        self
    }

    /// Retargets the running event loop's update interval without
    /// restarting it.
    pub fn set_update_rate(&self, update_rate: f64) {
        self.update_rate_tx.send_replace(update_rate);
    }

    #[allow(dead_code)] // uncomment ".mouse(true)" in app.rs to enable mouse support
    pub fn mouse(mut self, mouse: bool) -> Self {
        self.mouse = mouse;
        self
    }

    #[allow(dead_code)] // enable bracketed paste support once something calls this
    pub fn paste(mut self, paste: bool) -> Self {
        self.paste = paste;
        self
    }

    /// Spawns (or respawns) the background [`event_loop`](Self::event_loop) task.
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

    /// Drives the tick/render/update intervals and the crossterm input
    /// stream in a `select!` loop, sending each as an [`Event`] until
    /// cancelled or the input stream ends.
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
                // `Ok(())`, not `_`: an `Err` (channel closed) resolves instantly on every poll,
                // so matching it would busy-loop this branch forever instead of yielding to the others.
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

    /// Cancels the event loop and waits (up to 100ms) for it to finish.
    pub async fn stop(&mut self) -> Result<()> {
        self.cancel();
        wait_for_task(&mut self.task).await;
        Ok(())
    }

    /// Enables raw mode, the alternate screen, and optional mouse/paste
    /// capture, then starts the event loop.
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

    /// Stops the event loop and restores the terminal to its normal mode.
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

    /// Signals the event loop to stop, without waiting for it.
    pub fn cancel(&self) {
        self.cancellation_token.cancel();
    }

    /// Exits the TUI and raises `SIGTSTP`, suspending the process as if the
    /// user had pressed Ctrl-Z (no-op signal on Windows).
    pub async fn suspend(&mut self) -> Result<()> {
        self.exit().await?;
        #[cfg(not(windows))]
        signal_hook::low_level::raise(signal_hook::consts::signal::SIGTSTP)?;
        Ok(())
    }

    /// Re-enters the TUI after a [`suspend`](Self::suspend), e.g. on `SIGCONT`.
    pub fn resume(&mut self) -> Result<()> {
        self.enter()?;
        Ok(())
    }

    /// Awaits the next [`Event`] from the background loop, or `None` once
    /// the loop has stopped and the channel is drained.
    pub async fn next_event(&mut self) -> Option<Event> {
        self.event_rx.recv().await
    }
}

/// Awaits `task`'s graceful exit for up to 100ms, then aborts it; the loop
/// should react to cancellation almost instantly, so a timeout means it's
/// actually stuck rather than just slow.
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

/// Best-effort cleanup if a `Tui` is dropped without an explicit
/// [`exit`](Tui::exit): cancels the event loop and restores the terminal,
/// but can't await the loop finishing or propagate a restore failure.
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

    // `Tui::new` spawns a background task, so these all need a runtime, and
    // none of them call `enter`/`start`: that would spin up the crossterm
    // `EventStream`, which needs a real terminal and isn't available in a
    // headless test run.

    #[tokio::test]
    async fn new_uses_documented_default_rates_and_capture_flags() {
        let tui = Tui::new_for_test().unwrap();

        assert_eq!(tui.tick_rate, 4.0);
        assert_eq!(tui.frame_rate, 60.0);
        assert_eq!(tui.update_rate, 5.0);
        assert!(!tui.mouse);
        assert!(!tui.paste);
    }

    #[tokio::test]
    async fn builder_methods_set_rates_and_capture_flags() {
        let tui = Tui::new_for_test()
            .unwrap()
            .tick_rate(8.0)
            .frame_rate(30.0)
            .update_rate(2.0)
            .mouse(true)
            .paste(true);

        assert_eq!(tui.tick_rate, 8.0);
        assert_eq!(tui.frame_rate, 30.0);
        assert_eq!(tui.update_rate, 2.0);
        assert!(tui.mouse);
        assert!(tui.paste);
    }

    #[tokio::test]
    async fn update_rate_builder_also_retargets_the_watch_channel() {
        let tui = Tui::new_for_test().unwrap().update_rate(10.0);

        // `event_loop` reads the interval back out of this channel, so the
        // builder has to update it, not just the `update_rate` field.
        assert_eq!(*tui.update_rate_tx.subscribe().borrow(), 10.0);
    }

    #[tokio::test]
    async fn set_update_rate_signals_an_existing_watcher() {
        let tui = Tui::new_for_test().unwrap();
        let mut rx = tui.update_rate_tx.subscribe();

        tui.set_update_rate(12.5);

        rx.changed().await.unwrap();
        assert_eq!(*rx.borrow(), 12.5);
    }

    #[tokio::test]
    async fn next_event_returns_the_most_recently_queued_event() {
        let mut tui = Tui::new_for_test().unwrap();

        tui.event_tx.send(Event::Tick).unwrap();

        assert!(matches!(tui.next_event().await, Some(Event::Tick)));
    }

    #[tokio::test]
    async fn stop_without_a_running_event_loop_finishes_promptly() {
        // `Tui::new` leaves `task` as an already-finished no-op spawn, so
        // `stop` should return without needing to abort anything.
        let mut tui = Tui::new_for_test().unwrap();

        tui.stop().await.unwrap();
    }

    #[tokio::test]
    async fn exit_without_a_running_event_loop_finishes_promptly() {
        let mut tui = Tui::new_for_test().unwrap();

        tui.exit().await.unwrap();
    }

    #[test]
    fn restore_terminal_is_a_noop_when_raw_mode_is_not_enabled() {
        assert!(!crossterm::terminal::is_raw_mode_enabled().unwrap());

        restore_terminal().unwrap();
    }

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
