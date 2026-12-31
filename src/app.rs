use color_eyre::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::prelude::{Constraint, Layout, Rect};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use tokio::sync::mpsc;
use tracing::{debug, error, warn};

use crate::components::about::AboutComponent;
use crate::components::cpu::CpuComponent;
use crate::components::debug::DebugPanel;
use crate::components::disk::DiskComponent;
use crate::components::mem::MemComponent;
use crate::components::menu::MenuBar;
use crate::components::net::NetComponent;
use crate::components::processes::ProcessesComponent;
use crate::{
    action::Action,
    components::{Component, RowSize},
    config::{get_config_dir, save_component_order, Config},
    tui::{Event, Tui},
};

// The step `+`/`-` adjusts the update interval by, and its floor: below
// this, an ever-higher update rate stops being a meaningful knob and
// risks a near-zero `Duration` (see cli.rs's `positive_finite`, which
// guards the same thing for the initial --update-rate flag).
const UPDATE_INTERVAL_STEP_MS: i64 = 100;
const MIN_UPDATE_INTERVAL_MS: u64 = 100;

fn adjust_update_interval_ms(current_ms: u64, delta_ms: i64) -> u64 {
    current_ms
        .saturating_add_signed(delta_ms)
        .max(MIN_UPDATE_INTERVAL_MS)
}

pub struct App {
    config: Config,
    /// The app's clock rates, set once at construction from the CLI/config
    /// and mostly just threaded through to [`Tui`]'s own
    /// `tick_rate()`/`frame_rate()`/`update_rate()` (issue #106).
    rates: Rates,
    /// The 7 top-level components, indexed by their number (matching each
    /// one's title, e.g. `2` for "²mem"): `0`=menu, `1`=cpu, `2`=mem,
    /// `3`=disk, `4`=net, `5`=processes, `6`=debug. One container for both
    /// iterating all of them (action dispatch, event broadcast) and
    /// looking one up by number (`render`'s layout/draw passes), so the
    /// two no longer have to be kept in sync by hand (issue #109).
    components: [Box<dyn Component>; 7],
    /// Shown in place of the table once every movable row is hidden; see
    /// `no_table_visible`.
    about: AboutComponent,
    /// Where the 5 movable rows currently stand: which are hidden, their
    /// top-to-bottom order, and which (if any) is picked up in
    /// [`Mode::Move`] — grouped together since `handle_actions`' move-mode
    /// handling and `render`'s layout pass read/write all three in lockstep
    /// (issue #106).
    rows: RowArrangement,
    should_quit: bool,
    should_suspend: bool,
    mode: Mode,
    last_tick_key_events: Vec<KeyEvent>,
    action_tx: mpsc::UnboundedSender<Action>,
    action_rx: mpsc::UnboundedReceiver<Action>,
}

#[derive(Default, Debug, Copy, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Home,
    /// Reordering the numbered rows with their number keys and `↑`/`↓`.
    Move,
    /// Editing the process list's filter text (see `handle_key_event`'s
    /// raw-character bypass).
    Filter,
}

/// Which of the 5 movable rows (numbers 1..=5) are hidden, their
/// top-to-bottom stacking order, and which one (if any) is currently
/// picked up for reordering in [`Mode::Move`].
#[derive(Debug, Clone, Default)]
struct RowArrangement {
    /// Numbers (from each component's title, e.g. `2` for "²mem") currently
    /// toggled off by [`Action::ToggleComponent`]; checked in `App::render`.
    hidden: HashSet<u8>,
    /// Top-to-bottom stacking order of the 5 movable rows; starts from
    /// [`crate::config::AppConfig::component_order`], changed by
    /// [`Self::move_up`]/[`Self::move_down`] while [`Mode::Move`] is active.
    order: Vec<u8>,
    /// The row number currently picked up in [`Mode::Move`], if any.
    moving: Option<u8>,
    /// `order` as it stood when [`Self::begin_move`] was last called, so
    /// [`Self::cancel_move`] (`Esc`) can restore it — any reordering done
    /// since is discarded, not saved.
    snapshot: Option<Vec<u8>>,
}

impl RowArrangement {
    /// Order only, nothing hidden — exercises just the move-mode
    /// mechanics in isolation; real construction goes through
    /// [`Self::from_component_order`].
    #[cfg(test)]
    fn new(order: Vec<u8>) -> Self {
        Self {
            hidden: HashSet::new(),
            order,
            moving: None,
            snapshot: None,
        }
    }

    /// Builds from [`crate::config::AppConfig::component_order`] and
    /// [`crate::config::AppConfig::hidden_components`] — see the latter's
    /// doc comment for how the two combine via [`resolve_hidden`]. Either
    /// way, `order` ends up a full 5-permutation (`App::render`
    /// hard-indexes `order()[0..=4]`): any number neither `explicit` nor
    /// `hidden_components` names yet is appended afterward, in ascending
    /// order. Appending them only matters for where they'll land if later
    /// un-hidden; a hidden row never affects the stacking order of the
    /// rows that are visible.
    fn from_component_order(explicit: Vec<u8>, hidden_components: Option<Vec<u8>>) -> Self {
        let hidden = resolve_hidden(&explicit, &hidden_components);
        let mut order = explicit;
        let missing: Vec<u8> = (1..=5).filter(|n| !order.contains(n)).collect();
        order.extend(missing);
        Self {
            hidden,
            order,
            moving: None,
            snapshot: None,
        }
    }

    fn hidden(&self) -> &HashSet<u8> {
        &self.hidden
    }

    fn is_hidden(&self, number: u8) -> bool {
        self.hidden.contains(&number)
    }

    /// Toggles `number` hidden/shown.
    fn toggle_hidden(&mut self, number: u8) {
        if !self.hidden.remove(&number) {
            self.hidden.insert(number);
        }
    }

    fn order(&self) -> &[u8] {
        &self.order
    }

    /// `hidden`, sorted ascending — paired with `order()` (unfiltered, so
    /// a hidden row's position survives too), this is what
    /// [`crate::config::save_component_order`] should persist.
    fn hidden_sorted(&self) -> Vec<u8> {
        let mut hidden: Vec<u8> = self.hidden.iter().copied().collect();
        hidden.sort_unstable();
        hidden
    }

    #[cfg(test)]
    fn moving(&self) -> Option<u8> {
        self.moving
    }

    /// Picks `number` up for [`Mode::Move`]'s reordering, unless it's
    /// hidden — there's nothing to pick up and move for a row that isn't
    /// shown.
    fn pick_up(&mut self, number: u8) {
        if !self.is_hidden(number) {
            self.moving = Some(number);
        }
    }

    /// Puts down whatever's currently picked up, if anything.
    fn put_down(&mut self) {
        self.moving = None;
    }

    /// Starts a [`Mode::Move`] session: snapshots `order` so
    /// [`Self::cancel_move`] can restore it later, and drops anything
    /// already picked up.
    fn begin_move(&mut self) {
        self.snapshot = Some(self.order.clone());
        self.put_down();
    }

    /// Ends a [`Mode::Move`] session by backing out of it (`Esc`):
    /// restores `order` to what it was when [`Self::begin_move`] was last
    /// called, discarding any reordering done since, and drops anything
    /// picked up. A no-op on `order` if `begin_move` was never called.
    fn cancel_move(&mut self) {
        if let Some(order) = self.snapshot.take() {
            self.order = order;
        }
        self.put_down();
    }

    /// Moves the currently picked-up row one slot up (a no-op when nothing
    /// is picked up).
    fn move_up(&mut self) {
        if let Some(number) = self.moving {
            shift_component(&mut self.order, number, -1);
        }
    }

    /// Moves the currently picked-up row one slot down (a no-op when
    /// nothing is picked up).
    fn move_down(&mut self) {
        if let Some(number) = self.moving {
            shift_component(&mut self.order, number, 1);
        }
    }

    /// True once every one of the 5 movable rows is hidden — i.e. there's
    /// no table left on screen, and the about screen should take over
    /// instead.
    fn no_table_visible(&self) -> bool {
        no_table_visible(&self.hidden)
    }

    /// True with fewer than 2 of the 5 movable rows visible — i.e.
    /// there's nothing (or only one row) to reorder, so move mode
    /// shouldn't activate.
    fn move_disabled(&self) -> bool {
        fewer_than_two_rows_visible(&self.hidden)
    }
}

/// The app's clock rates: ticks (internal bookkeeping), frames (screen
/// redraws), and updates (data refreshes) per second, plus the refresh
/// interval in milliseconds `Action::IncreaseUpdateInterval`/
/// `DecreaseUpdateInterval` adjust. Grouped together since all 4 are set
/// once at construction from the CLI/config and threaded straight
/// through to [`Tui`]'s own setters, rather than being independently
/// manipulated.
#[derive(Debug, Clone, Copy)]
struct Rates {
    tick_rate: f64,
    frame_rate: f64,
    update_rate: f64,
    update_interval_ms: u64,
}

impl Rates {
    fn new(tick_rate: f64, frame_rate: f64, update_rate: f64) -> Self {
        Self {
            tick_rate,
            frame_rate,
            update_rate,
            update_interval_ms: ((1000.0 / update_rate).round() as u64).max(MIN_UPDATE_INTERVAL_MS),
        }
    }
}

impl App {
    pub fn new(tick_rate: f64, frame_rate: f64, update_rate: f64, config: Config) -> Result<Self> {
        let (action_tx, action_rx) = mpsc::unbounded_channel();
        Ok(Self {
            rates: Rates::new(tick_rate, frame_rate, update_rate),
            components: [
                Box::new(MenuBar::default()),
                Box::new(CpuComponent::default()),
                Box::new(MemComponent::default()),
                Box::new(DiskComponent::default()),
                Box::new(NetComponent::default()),
                Box::new(ProcessesComponent::default()),
                Box::new(DebugPanel::default()),
            ],
            about: AboutComponent,
            rows: RowArrangement::from_component_order(
                config.config.component_order.clone(),
                config.config.hidden_components.clone(),
            ),
            should_quit: false,
            should_suspend: false,
            config,
            mode: Mode::Home,
            last_tick_key_events: Vec::new(),
            action_tx,
            action_rx,
        })
    }

    pub async fn run(&mut self) -> Result<()> {
        let mut tui = Tui::new()?
            // .mouse(true) // uncomment this line to enable mouse support
            .tick_rate(self.rates.tick_rate)
            .frame_rate(self.rates.frame_rate)
            .update_rate(self.rates.update_rate);
        tui.enter()?;
        self.action_tx
            .send(Action::UpdateIntervalChanged(self.rates.update_interval_ms))?;

        let action_tx = self.action_tx.clone();
        for component in self.components_mut() {
            component.register_action_handler(action_tx.clone())?;
        }
        let config = self.config.clone();
        for component in self.components_mut() {
            component.register_config_handler(config.clone())?;
        }
        for component in self.components_mut() {
            component.init(tui.size()?)?;
        }

        let action_tx = self.action_tx.clone();
        loop {
            self.handle_events(&mut tui).await?;
            self.handle_actions(&mut tui)?;
            if self.should_suspend {
                tui.suspend().await?;
                action_tx.send(Action::Resume)?;
                action_tx.send(Action::ClearScreen)?;
                // tui.mouse(true);
                tui.resume()?;
            } else if self.should_quit {
                tui.stop().await?;
                break;
            }
        }
        tui.exit().await?;
        Ok(())
    }

    async fn handle_events(&mut self, tui: &mut Tui) -> Result<()> {
        let Some(event) = tui.next_event().await else {
            return Ok(());
        };
        let action_tx = self.action_tx.clone();
        match event {
            Event::Quit => action_tx.send(Action::Quit)?,
            Event::Tick => action_tx.send(Action::Tick)?,
            Event::Render => action_tx.send(Action::Render)?,
            Event::Update(since) => action_tx.send(Action::Update(since.as_millis()))?,
            Event::Resize(x, y) => action_tx.send(Action::Resize(x, y))?,
            Event::Key(key) => self.handle_key_event(key)?,
            _ => {}
        }
        for component in self.components_mut() {
            if let Some(action) = component.handle_events(Some(event.clone()))? {
                action_tx.send(action)?;
            }
        }
        Ok(())
    }

    fn handle_key_event(&mut self, key: KeyEvent) -> Result<()> {
        debug!("key event: {:?}", key);
        let action_tx = self.action_tx.clone();
        // While editing the filter, a plain character types itself into
        // the filter text instead of triggering its usual Home-mode
        // shortcut; this bypasses the keymap entirely (so it doesn't
        // depend on `[keybindings.filter]` leaving the key unbound). A
        // Ctrl/Alt-modified key still falls through to the normal keymap
        // lookup below, same as every other mode.
        if self.mode == Mode::Filter {
            if let KeyCode::Char(c) = key.code {
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                {
                    debug!("Got filter input: {c:?}");
                    action_tx.send(Action::FilterInput(c))?;
                    return Ok(());
                }
            }
        }
        let Some(keymap) = self.config.keybindings.get(&self.mode) else {
            debug!("No keybindings found");
            return Ok(());
        };
        if let Some(action) = keymap.get(&vec![key]) {
            debug!("Got action: {action:?}");
            action_tx.send(action.clone())?;
            return Ok(());
        }
        // A Ctrl/Alt-modified key with no binding in the current mode
        // falls back to [keybindings.home], so process-control shortcuts
        // (Quit, Suspend) stay reachable from every mode without each one
        // having to duplicate them (issue #111).
        if self.mode != Mode::Home
            && key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            if let Some(action) = self
                .config
                .keybindings
                .get(&Mode::Home)
                .and_then(|home| home.get(&vec![key]))
            {
                debug!("Got action from home fallback: {action:?}");
                action_tx.send(action.clone())?;
                return Ok(());
            }
        }
        // If the key was not handled as a single key action,
        // then consider it for multi-key combinations.
        self.last_tick_key_events.push(key);

        // Check for multi-key combinations
        if let Some(action) = keymap.get(&self.last_tick_key_events) {
            debug!("Got multikey action: {action:?}");
            action_tx.send(action.clone())?;
        }
        Ok(())
    }

    /// Persists `self.rows`' current order and hidden set to `brt.toml`
    /// (see [`save_component_order`]), so it survives a restart. Called
    /// whenever that arrangement changes outside of active dragging:
    /// [`Action::ToggleComponent`] and [`Action::ExitMoveMode`].
    fn save_rows(&self) {
        if let Err(err) = save_component_order(
            self.rows.order(),
            &self.rows.hidden_sorted(),
            &get_config_dir(),
        ) {
            warn!("Failed to save component_order to brt.toml: {err:?}");
        }
    }

    fn handle_actions(&mut self, tui: &mut Tui) -> Result<()> {
        while let Ok(action) = self.action_rx.try_recv() {
            // There's nothing to reorder with fewer than 2 rows visible —
            // either none (the about screen is showing instead, see
            // `RowArrangement::no_table_visible`) or just one, with no
            // other row to swap it against — so drop the action instead
            // of letting it reach the `match` below or the broadcast to
            // every component afterward, which would otherwise still flip
            // e.g. `MenuBar`'s own independent move-mode state.
            if action == Action::EnterMoveMode && self.rows.move_disabled() {
                continue;
            }
            if action != Action::Tick && action != Action::Render {
                debug!("Action: {action:?}");
            }
            match action {
                Action::Tick => {
                    self.last_tick_key_events.drain(..);
                }
                Action::Quit => self.should_quit = true,
                Action::Suspend => self.should_suspend = true,
                Action::Resume => self.should_suspend = false,
                Action::ClearScreen => tui.clear()?,
                Action::Resize(w, h) => self.handle_resize(tui, w, h)?,
                Action::Render => self.render(tui)?,
                Action::ToggleComponent(number) => {
                    self.rows.toggle_hidden(number);
                    self.save_rows();
                }
                Action::EnterMoveMode => {
                    self.mode = Mode::Move;
                    self.rows.begin_move();
                }
                Action::EnterFilterMode => self.mode = Mode::Filter,
                Action::ConfirmFilter | Action::CancelFilter => self.mode = Mode::Home,
                Action::ExitMoveMode => {
                    self.mode = Mode::Home;
                    self.rows.put_down();
                    self.save_rows();
                }
                Action::CancelMoveMode => {
                    self.mode = Mode::Home;
                    self.rows.cancel_move();
                }
                Action::PickComponent(number) => self.rows.pick_up(number),
                Action::MoveComponentUp => self.rows.move_up(),
                Action::MoveComponentDown => self.rows.move_down(),
                Action::IncreaseUpdateInterval | Action::DecreaseUpdateInterval => {
                    let delta = if action == Action::IncreaseUpdateInterval {
                        UPDATE_INTERVAL_STEP_MS
                    } else {
                        -UPDATE_INTERVAL_STEP_MS
                    };
                    self.rates.update_interval_ms =
                        adjust_update_interval_ms(self.rates.update_interval_ms, delta);
                    tui.set_update_rate(1000.0 / self.rates.update_interval_ms as f64);
                    self.action_tx
                        .send(Action::UpdateIntervalChanged(self.rates.update_interval_ms))?;
                }
                Action::Error(ref err) => error!("{err}"),
                _ => {}
            }
            let action_tx = self.action_tx.clone();
            for component in self.components_mut() {
                if let Some(action) = component.update(action.clone())? {
                    action_tx.send(action)?
                };
            }
        }
        Ok(())
    }

    fn components_mut(&mut self) -> impl Iterator<Item = &mut Box<dyn Component>> {
        self.components.iter_mut()
    }

    fn handle_resize(&mut self, tui: &mut Tui, w: u16, h: u16) -> Result<()> {
        tui.resize(Rect::new(0, 0, w, h))?;
        self.render(tui)?;
        Ok(())
    }

    fn render(&mut self, tui: &mut Tui) -> Result<()> {
        let action_tx = self.action_tx.clone();
        tui.draw(|frame| {
            // The 5 movable rows in `component_order`'s sequence, then
            // debug(6) and the menu bar(0), which are never reordered.
            let order: [u8; 7] = [
                self.rows.order()[0],
                self.rows.order()[1],
                self.rows.order()[2],
                self.rows.order()[3],
                self.rows.order()[4],
                6,
                0,
            ];
            // With no table row left to show, hand its slot's whole space to
            // the about screen instead of leaving it collapsed to zero (see
            // `no_table_visible`'s doc comment for why that would otherwise
            // strand the menu bar near the top of the screen).
            let no_table = self.rows.no_table_visible();
            let sizes: [RowSize; 7] = order.map(|number| {
                if no_table && number == order[0] {
                    return RowSize {
                        min: 0,
                        max: None,
                        percent: 1,
                    };
                }
                let natural = self.components[number as usize].row_size();
                effective_row_size(self.rows.hidden(), number, natural)
            });
            let areas = layout_rows(frame.area(), sizes);
            for (slot, area) in areas.into_iter().enumerate() {
                let number = order[slot];
                if no_table && number == order[0] {
                    if let Err(err) = self.about.draw(frame, area) {
                        let _ = action_tx.send(Action::Error(format!("Failed to draw: {err:?}")));
                    }
                    continue;
                }
                if self.rows.is_hidden(number) {
                    continue;
                }
                if let Err(err) = self.components[number as usize].draw(frame, area) {
                    let _ = action_tx.send(Action::Error(format!("Failed to draw: {err:?}")));
                }
            }
        })?;
        Ok(())
    }
}

/// Overrides a numbered component's own `RowSize` to collapse to zero when
/// its number is in `hidden` (toggled via [`Action::ToggleComponent`]), the
/// same way `DebugPanel` collapses itself when not `visible`.
fn effective_row_size(hidden: &HashSet<u8>, number: u8, natural: RowSize) -> RowSize {
    if hidden.contains(&number) {
        RowSize {
            min: 0,
            max: Some(0),
            percent: 0,
        }
    } else {
        natural
    }
}

/// True once every one of the 5 movable rows is hidden — i.e. there's no
/// table left on screen, and the about screen should take over instead.
/// Also used by [`crate::components::menu::MenuBar`] to gray out "Move",
/// since there's nothing left to pick up and move.
pub(crate) fn no_table_visible(hidden: &HashSet<u8>) -> bool {
    (1..=5).all(|n| hidden.contains(&n))
}

/// True with fewer than 2 of the 5 movable rows visible: either none (see
/// [`no_table_visible`]) or just one, which is also too few to reorder.
/// Also used by [`crate::components::menu::MenuBar`] to gray out "Move".
pub(crate) fn fewer_than_two_rows_visible(hidden: &HashSet<u8>) -> bool {
    (1..=5).filter(|n| !hidden.contains(n)).count() < 2
}

/// Resolves which rows start hidden, from a starting
/// [`crate::config::AppConfig::component_order`] and
/// [`crate::config::AppConfig::hidden_components`]: `hidden_components`
/// given (`Some`, even `Some(vec![])`) is used verbatim; `None` falls back
/// to `(1..=5)` minus whatever's in `order` (a short hand-authored
/// `component_order` with no `hidden_components` at all). Shared by
/// [`RowArrangement::from_component_order`] and
/// [`crate::components::menu::MenuBar`]'s own `register_config_handler`,
/// so the menu bar's "Move" grays out correctly from the very first frame
/// (not just once a later [`Action::ToggleComponent`] catches it up).
pub(crate) fn resolve_hidden(order: &[u8], hidden_components: &Option<Vec<u8>>) -> HashSet<u8> {
    match hidden_components {
        Some(explicit) => explicit.iter().copied().collect(),
        None => (1..=5).filter(|n| !order.contains(n)).collect(),
    }
}

/// Moves `number` to the slot `delta` away (+1 down, -1 up) from its
/// current position, wrapping past either end like a loop: moving the top
/// row up sends it to the bottom (shifting every other row up one slot to
/// close the gap), not swapping it with whatever happens to be at the
/// bottom.
fn shift_component(order: &mut Vec<u8>, number: u8, delta: i32) {
    let Some(index) = order.iter().position(|&n| n == number) else {
        return;
    };
    let len = order.len() as i32;
    let new_index = (index as i32 + delta).rem_euclid(len) as usize;
    let item = order.remove(index);
    order.insert(new_index, item);
}

/// Resolves each row's `RowSize` into a `Rect`, splitting `area` top to
/// bottom. Fixed rows (`percent == 0`) get exactly `min`; flexible rows
/// share the rest by weight (`percent`), then get clamped to their own
/// `min`/`max` and the layout is re-run once so the still-flexible rows
/// absorb the difference. One clamp-and-reflow pass, not a full iterative
/// solver — enough for a handful of rows each hitting at most one bound.
fn layout_rows<const N: usize>(area: Rect, sizes: [RowSize; N]) -> [Rect; N] {
    let constraints = |overrides: &[Option<u16>; N]| -> Vec<Constraint> {
        sizes
            .iter()
            .zip(overrides)
            .map(|(size, &clamped)| match clamped {
                Some(height) => Constraint::Length(height),
                None if size.percent == 0 => Constraint::Length(size.min),
                None => Constraint::Fill(size.percent),
            })
            .collect()
    };

    let no_overrides = [None; N];
    let areas: [Rect; N] = Layout::vertical(constraints(&no_overrides)).areas(area);

    let mut overrides = no_overrides;
    let mut needs_reflow = false;
    for (i, size) in sizes.iter().enumerate() {
        if size.percent == 0 {
            continue;
        }
        let height = areas[i].height;
        let clamped = height.max(size.min).min(size.max.unwrap_or(u16::MAX));
        if clamped != height {
            overrides[i] = Some(clamped);
            needs_reflow = true;
        }
    }

    if needs_reflow {
        Layout::vertical(constraints(&overrides)).areas(area)
    } else {
        areas
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, time::Duration};

    use crate::config::{AppConfig, KeyBindings};

    use super::*;

    fn app_with_keybinding(sequence: Vec<KeyEvent>, action: Action) -> App {
        let mut bindings = HashMap::new();
        bindings.insert(sequence, action);
        let mut keybindings = KeyBindings::default();
        keybindings.insert(Mode::Home, bindings);
        let config = Config {
            keybindings,
            ..Config::default()
        };
        App::new(4.0, 60.0, 5.0, config).unwrap()
    }

    fn drain_actions(app: &mut App) -> Vec<Action> {
        std::iter::from_fn(|| app.action_rx.try_recv().ok()).collect()
    }

    /// Builds an app already in `mode`, with `mode`'s own keymap set to
    /// `mode_bindings` and `[keybindings.home]` set to `home_bindings` —
    /// for exercising `handle_key_event`'s Ctrl/Alt-modified fallback to
    /// home (issue #111).
    fn app_in_mode_with_keybindings(
        mode: Mode,
        mode_bindings: HashMap<Vec<KeyEvent>, Action>,
        home_bindings: HashMap<Vec<KeyEvent>, Action>,
    ) -> App {
        let mut keybindings = KeyBindings::default();
        keybindings.insert(Mode::Home, home_bindings);
        keybindings.insert(mode, mode_bindings);
        let config = Config {
            keybindings,
            ..Config::default()
        };
        let mut app = App::new(4.0, 60.0, 5.0, config).unwrap();
        app.mode = mode;
        app
    }

    // `Action::ExitMoveMode` calls `save_component_order(_, &get_config_dir())`
    // for real. `get_config_dir()` resolves `BRT_CONFIG` through a
    // process-wide `OnceLock`, captured on first use — if nothing has
    // pointed it at a safe temp dir yet by the time that happens, it falls
    // back to the *real* OS config directory (e.g. `~/.config/brt`), and a
    // test sending `ExitMoveMode` would actually write there. Mirrors
    // `config.rs`'s own `use_isolated_config_dir` (same target directory,
    // so either module's tests can win the race setting it) — any test
    // here that reaches `ExitMoveMode` through `handle_actions` must call
    // this first.
    fn use_isolated_config_dir() {
        static INIT: std::sync::Once = std::sync::Once::new();
        INIT.call_once(|| {
            let dir = std::env::temp_dir().join("brt-test-config");
            std::fs::create_dir_all(&dir).unwrap();
            std::env::set_var("BRT_CONFIG", dir);
        });
    }

    #[tokio::test]
    async fn new_computes_update_interval_ms_from_the_update_rate() {
        let evenly = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        assert_eq!(evenly.rates.update_interval_ms, 200);

        let rounded = App::new(4.0, 60.0, 3.0, Config::default()).unwrap();
        assert_eq!(rounded.rates.update_interval_ms, 333);
    }

    #[tokio::test]
    async fn new_starts_in_the_default_running_state() {
        let app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();

        assert!(!app.should_quit);
        assert!(!app.should_suspend);
        assert_eq!(app.mode, Mode::Home);
        assert!(app.last_tick_key_events.is_empty());
    }

    #[test]
    fn handle_key_event_sends_the_bound_action_for_a_single_key() {
        let key = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::empty());
        let mut app = app_with_keybinding(vec![key], Action::Quit);

        app.handle_key_event(key).unwrap();

        assert_eq!(drain_actions(&mut app), vec![Action::Quit]);
        assert!(app.last_tick_key_events.is_empty());
    }

    #[test]
    fn handle_key_event_logs_at_debug_level_not_info() {
        use crate::logging::LogBuffer;

        let key = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::empty());
        let mut app = app_with_keybinding(vec![key], Action::Quit);
        let log = LogBuffer::new(50);
        let subscriber = tracing_subscriber::fmt()
            .with_writer(log.clone())
            .with_max_level(tracing::Level::INFO)
            .with_ansi(false)
            .finish();

        tracing::subscriber::with_default(subscriber, || {
            app.handle_key_event(key).unwrap();
        });

        assert!(
            log.lines().is_empty(),
            "expected a key press to log nothing at the default INFO level, got {:?}",
            log.lines()
        );
    }

    #[test]
    fn handle_key_event_does_nothing_when_the_mode_has_no_keybindings() {
        let key = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::empty());
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();

        app.handle_key_event(key).unwrap();

        assert!(drain_actions(&mut app).is_empty());
        assert!(app.last_tick_key_events.is_empty());
    }

    #[test]
    fn handle_key_event_accumulates_unmatched_keys_until_a_multikey_sequence_matches() {
        let g = KeyEvent::new(KeyCode::Char('g'), KeyModifiers::empty());
        let mut app = app_with_keybinding(vec![g, g], Action::ToggleDebug);

        app.handle_key_event(g).unwrap();
        assert!(
            drain_actions(&mut app).is_empty(),
            "a single 'g' isn't bound on its own"
        );
        assert_eq!(app.last_tick_key_events, vec![g]);

        app.handle_key_event(g).unwrap();
        assert_eq!(drain_actions(&mut app), vec![Action::ToggleDebug]);
        assert_eq!(app.last_tick_key_events, vec![g, g]);
    }

    #[tokio::test]
    async fn handle_events_tick_enqueues_a_tick_action() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        tui.event_tx.send(Event::Tick).unwrap();

        app.handle_events(&mut tui).await.unwrap();

        assert_eq!(drain_actions(&mut app), vec![Action::Tick]);
    }

    #[tokio::test]
    async fn handle_events_update_enqueues_an_update_action_with_the_elapsed_millis() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        tui.event_tx
            .send(Event::Update(Duration::from_millis(42)))
            .unwrap();

        app.handle_events(&mut tui).await.unwrap();

        assert_eq!(drain_actions(&mut app), vec![Action::Update(42)]);
    }

    #[tokio::test]
    async fn handle_events_resize_enqueues_a_resize_action() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        tui.event_tx.send(Event::Resize(100, 40)).unwrap();

        app.handle_events(&mut tui).await.unwrap();

        assert_eq!(drain_actions(&mut app), vec![Action::Resize(100, 40)]);
    }

    #[tokio::test]
    async fn handle_events_key_dispatches_through_the_keymap() {
        let key = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::empty());
        let mut app = app_with_keybinding(vec![key], Action::Quit);
        let mut tui = Tui::new_for_test().unwrap();
        tui.event_tx.send(Event::Key(key)).unwrap();

        app.handle_events(&mut tui).await.unwrap();

        assert_eq!(drain_actions(&mut app), vec![Action::Quit]);
    }

    #[tokio::test]
    async fn handle_actions_tick_drains_the_pending_multikey_sequence() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        app.last_tick_key_events
            .push(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::empty()));
        app.action_tx.send(Action::Tick).unwrap();

        app.handle_actions(&mut tui).unwrap();

        assert!(app.last_tick_key_events.is_empty());
    }

    #[tokio::test]
    async fn handle_actions_quit_sets_should_quit() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        app.action_tx.send(Action::Quit).unwrap();

        app.handle_actions(&mut tui).unwrap();

        assert!(app.should_quit);
    }

    #[tokio::test]
    async fn handle_actions_suspend_then_resume_toggles_should_suspend() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();

        app.action_tx.send(Action::Suspend).unwrap();
        app.handle_actions(&mut tui).unwrap();
        assert!(app.should_suspend);

        app.action_tx.send(Action::Resume).unwrap();
        app.handle_actions(&mut tui).unwrap();
        assert!(!app.should_suspend);
    }

    #[tokio::test]
    async fn handle_actions_toggle_component_hides_it_on_the_first_press() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        app.action_tx.send(Action::ToggleComponent(2)).unwrap();

        app.handle_actions(&mut tui).unwrap();

        assert!(app.rows.is_hidden(2));
    }

    #[tokio::test]
    async fn handle_actions_toggle_component_shows_it_again_on_the_second_press() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        app.action_tx.send(Action::ToggleComponent(2)).unwrap();
        app.handle_actions(&mut tui).unwrap();
        assert!(app.rows.is_hidden(2));

        app.action_tx.send(Action::ToggleComponent(2)).unwrap();
        app.handle_actions(&mut tui).unwrap();

        assert!(!app.rows.is_hidden(2));
    }

    #[tokio::test]
    async fn handle_actions_toggle_component_does_not_affect_a_different_number() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        app.action_tx.send(Action::ToggleComponent(2)).unwrap();

        app.handle_actions(&mut tui).unwrap();

        assert!(!app.rows.is_hidden(1));
    }

    #[tokio::test]
    async fn toggling_off_all_5_rows_one_at_a_time_only_flips_no_table_visible_on_the_last_one() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();

        for number in [1, 2, 3, 4] {
            app.action_tx.send(Action::ToggleComponent(number)).unwrap();
            app.handle_actions(&mut tui).unwrap();
            assert!(!app.rows.no_table_visible());
        }

        app.action_tx.send(Action::ToggleComponent(5)).unwrap();
        app.handle_actions(&mut tui).unwrap();
        assert!(app.rows.no_table_visible());

        app.action_tx.send(Action::ToggleComponent(2)).unwrap();
        app.handle_actions(&mut tui).unwrap();
        assert!(!app.rows.no_table_visible());
    }

    #[tokio::test]
    async fn handle_actions_enter_move_mode_switches_to_move_mode() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        app.action_tx.send(Action::EnterMoveMode).unwrap();

        app.handle_actions(&mut tui).unwrap();

        assert_eq!(app.mode, Mode::Move);
    }

    #[tokio::test]
    async fn handle_actions_enter_move_mode_is_a_no_op_when_no_table_is_visible() {
        // With every row hidden (e.g. `component_order = []`), there's
        // nothing to pick up and move — the about screen takes over
        // instead (`no_table_visible`), and move mode's hint/keys
        // shouldn't activate over it.
        let config = Config {
            config: AppConfig {
                component_order: vec![],
                ..AppConfig::default()
            },
            ..Config::default()
        };
        let mut app = App::new(4.0, 60.0, 5.0, config).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        app.action_tx.send(Action::EnterMoveMode).unwrap();

        app.handle_actions(&mut tui).unwrap();

        assert_eq!(app.mode, Mode::Home);
    }

    #[tokio::test]
    async fn handle_actions_enter_move_mode_is_a_no_op_when_only_one_row_is_visible() {
        // With just one row left to show, there's nothing to reorder it
        // relative to — move mode shouldn't activate.
        let config = Config {
            config: AppConfig {
                component_order: vec![1],
                ..AppConfig::default()
            },
            ..Config::default()
        };
        let mut app = App::new(4.0, 60.0, 5.0, config).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        app.action_tx.send(Action::EnterMoveMode).unwrap();

        app.handle_actions(&mut tui).unwrap();

        assert_eq!(app.mode, Mode::Home);
    }

    #[tokio::test]
    async fn handle_actions_exit_move_mode_switches_back_to_home_and_drops_the_pick() {
        use_isolated_config_dir();
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        app.action_tx.send(Action::EnterMoveMode).unwrap();
        app.action_tx.send(Action::PickComponent(2)).unwrap();
        app.handle_actions(&mut tui).unwrap();
        assert_eq!(app.rows.moving(), Some(2));

        app.action_tx.send(Action::ExitMoveMode).unwrap();
        app.handle_actions(&mut tui).unwrap();

        assert_eq!(app.mode, Mode::Home);
        assert_eq!(app.rows.moving(), None);
    }

    #[tokio::test]
    async fn handle_actions_cancel_move_mode_restores_the_order_and_drops_the_pick() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        let original_order = app.rows.order().to_vec();
        app.action_tx.send(Action::EnterMoveMode).unwrap();
        app.action_tx.send(Action::PickComponent(2)).unwrap();
        app.action_tx.send(Action::MoveComponentUp).unwrap();
        app.handle_actions(&mut tui).unwrap();
        assert_ne!(app.rows.order(), original_order.as_slice());

        app.action_tx.send(Action::CancelMoveMode).unwrap();
        app.handle_actions(&mut tui).unwrap();

        assert_eq!(app.mode, Mode::Home);
        assert_eq!(app.rows.moving(), None);
        assert_eq!(app.rows.order(), original_order.as_slice());
    }

    #[tokio::test]
    async fn handle_actions_enter_filter_mode_switches_to_filter_mode() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        app.action_tx.send(Action::EnterFilterMode).unwrap();

        app.handle_actions(&mut tui).unwrap();

        assert_eq!(app.mode, Mode::Filter);
    }

    #[tokio::test]
    async fn handle_actions_confirm_filter_switches_back_to_home() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        app.action_tx.send(Action::EnterFilterMode).unwrap();
        app.handle_actions(&mut tui).unwrap();

        app.action_tx.send(Action::ConfirmFilter).unwrap();
        app.handle_actions(&mut tui).unwrap();

        assert_eq!(app.mode, Mode::Home);
    }

    #[tokio::test]
    async fn handle_actions_cancel_filter_switches_back_to_home() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        app.action_tx.send(Action::EnterFilterMode).unwrap();
        app.handle_actions(&mut tui).unwrap();

        app.action_tx.send(Action::CancelFilter).unwrap();
        app.handle_actions(&mut tui).unwrap();

        assert_eq!(app.mode, Mode::Home);
    }

    #[test]
    fn handle_key_event_sends_filter_input_for_a_plain_char_key_in_filter_mode() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        app.mode = Mode::Filter;
        let key = KeyEvent::new(KeyCode::Char('x'), KeyModifiers::empty());

        app.handle_key_event(key).unwrap();

        assert_eq!(drain_actions(&mut app), vec![Action::FilterInput('x')]);
        assert!(
            app.last_tick_key_events.is_empty(),
            "a plain char in filter mode should bypass multi-key accumulation entirely"
        );
    }

    #[test]
    fn handle_key_event_does_not_bypass_a_ctrl_modified_key_in_filter_mode() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        app.mode = Mode::Filter;
        let key = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);

        app.handle_key_event(key).unwrap();

        assert!(
            drain_actions(&mut app).is_empty(),
            "a Ctrl-modified key should fall through to filter mode's (empty) keymap, not become filter text"
        );
    }

    #[test]
    fn handle_key_event_falls_back_to_home_for_a_ctrl_modified_key_unbound_in_filter_mode() {
        let key = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        let mut home_bindings = HashMap::new();
        home_bindings.insert(vec![key], Action::Quit);
        let mut app = app_in_mode_with_keybindings(Mode::Filter, HashMap::new(), home_bindings);

        app.handle_key_event(key).unwrap();

        assert_eq!(drain_actions(&mut app), vec![Action::Quit]);
    }

    #[test]
    fn handle_key_event_falls_back_to_home_for_a_ctrl_modified_key_unbound_in_move_mode() {
        let key = KeyEvent::new(KeyCode::Char('z'), KeyModifiers::CONTROL);
        let mut home_bindings = HashMap::new();
        home_bindings.insert(vec![key], Action::Suspend);
        let mut app = app_in_mode_with_keybindings(Mode::Move, HashMap::new(), home_bindings);

        app.handle_key_event(key).unwrap();

        assert_eq!(drain_actions(&mut app), vec![Action::Suspend]);
    }

    #[test]
    fn handle_key_event_prefers_the_current_modes_own_binding_over_the_home_fallback() {
        let key = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
        let mut home_bindings = HashMap::new();
        home_bindings.insert(vec![key], Action::Quit);
        let mut filter_bindings = HashMap::new();
        filter_bindings.insert(vec![key], Action::CancelFilter);
        let mut app = app_in_mode_with_keybindings(Mode::Filter, filter_bindings, home_bindings);

        app.handle_key_event(key).unwrap();

        assert_eq!(drain_actions(&mut app), vec![Action::CancelFilter]);
    }

    #[test]
    fn handle_key_event_does_not_fall_back_to_home_for_an_unmodified_key() {
        let key = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::empty());
        let mut home_bindings = HashMap::new();
        home_bindings.insert(vec![key], Action::Quit);
        let mut app = app_in_mode_with_keybindings(Mode::Move, HashMap::new(), home_bindings);

        app.handle_key_event(key).unwrap();

        assert!(
            drain_actions(&mut app).is_empty(),
            "an unmodified key unbound in the current mode should not fall back to home"
        );
    }

    #[tokio::test]
    async fn handle_actions_pick_component_ignores_a_hidden_row() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        app.action_tx.send(Action::ToggleComponent(3)).unwrap();
        app.action_tx.send(Action::PickComponent(3)).unwrap();

        app.handle_actions(&mut tui).unwrap();

        assert_eq!(app.rows.moving(), None);
    }

    #[tokio::test]
    async fn handle_actions_pick_component_remembers_which_number_is_picked() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        app.action_tx.send(Action::PickComponent(3)).unwrap();

        app.handle_actions(&mut tui).unwrap();

        assert_eq!(app.rows.moving(), Some(3));
    }

    #[tokio::test]
    async fn handle_actions_move_component_up_is_a_no_op_when_nothing_is_picked() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        let before = app.rows.order().to_vec();
        app.action_tx.send(Action::MoveComponentUp).unwrap();

        app.handle_actions(&mut tui).unwrap();

        assert_eq!(app.rows.order(), before);
    }

    #[tokio::test]
    async fn handle_actions_move_component_up_and_down_shift_the_picked_component() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        assert_eq!(app.rows.order(), vec![1, 2, 3, 4, 5]);
        app.action_tx.send(Action::PickComponent(2)).unwrap();
        app.handle_actions(&mut tui).unwrap();

        app.action_tx.send(Action::MoveComponentUp).unwrap();
        app.handle_actions(&mut tui).unwrap();
        assert_eq!(app.rows.order(), vec![2, 1, 3, 4, 5]);

        app.action_tx.send(Action::MoveComponentDown).unwrap();
        app.handle_actions(&mut tui).unwrap();
        assert_eq!(app.rows.order(), vec![1, 2, 3, 4, 5]);
    }

    #[tokio::test]
    async fn handle_actions_increase_update_interval_steps_up_the_interval() {
        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        let before = app.rates.update_interval_ms;
        app.action_tx.send(Action::IncreaseUpdateInterval).unwrap();

        app.handle_actions(&mut tui).unwrap();

        assert_eq!(
            app.rates.update_interval_ms,
            before + UPDATE_INTERVAL_STEP_MS as u64
        );
    }

    #[tokio::test]
    async fn handle_actions_decrease_update_interval_does_not_go_below_the_floor() {
        let update_rate = 1000.0 / MIN_UPDATE_INTERVAL_MS as f64;
        let mut app = App::new(4.0, 60.0, update_rate, Config::default()).unwrap();
        assert_eq!(app.rates.update_interval_ms, MIN_UPDATE_INTERVAL_MS);
        let mut tui = Tui::new_for_test().unwrap();
        app.action_tx.send(Action::DecreaseUpdateInterval).unwrap();

        app.handle_actions(&mut tui).unwrap();

        assert_eq!(app.rates.update_interval_ms, MIN_UPDATE_INTERVAL_MS);
    }

    #[tokio::test]
    async fn handle_actions_error_is_logged_instead_of_silently_dropped() {
        use crate::logging::LogBuffer;

        let mut app = App::new(4.0, 60.0, 5.0, Config::default()).unwrap();
        let mut tui = Tui::new_for_test().unwrap();
        let marker = format!(
            "boom-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        app.action_tx.send(Action::Error(marker.clone())).unwrap();

        // `LogBuffer::default()` always hands back the one process-wide
        // buffer (see its doc comment), so a thread-local subscriber
        // writing into it here is enough to observe what `handle_actions`
        // logs, without needing `logging::init()`'s full file+env-filter
        // setup.
        let subscriber = tracing_subscriber::fmt()
            .with_writer(LogBuffer::default())
            .with_ansi(false)
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            app.handle_actions(&mut tui).unwrap();
        });

        assert!(
            LogBuffer::default()
                .lines()
                .iter()
                .any(|line| line.contains(&marker)),
            "expected Action::Error's message to be logged"
        );
    }

    // `Action::ClearScreen`, `Action::Render`, and `Action::Resize` aren't
    // covered here. `Terminal::clear` queries the backend's actual cursor
    // position (a DSR round-trip through the real terminal device) to
    // restore it afterwards, which errors without a tty — the same
    // headless constraint as `Tui::enter`/`suspend` (see tui.rs's test
    // comments). `render`/`handle_resize` would run without erroring, but
    // `Terminal::draw` writes real ANSI output straight through `Stdout`'s
    // `Write` impl, which bypasses `cargo test`'s capture (that only
    // intercepts the `print!`/`println!` macros), so exercising them here
    // would spew escape codes into every `cargo test` run instead of
    // staying silent on success.

    #[test]
    fn effective_row_size_collapses_a_hidden_numbers_row_to_zero() {
        let hidden = HashSet::from([2]);
        let natural = RowSize {
            min: 4,
            max: Some(6),
            percent: 0,
        };

        let size = effective_row_size(&hidden, 2, natural);

        assert_eq!(
            size,
            RowSize {
                min: 0,
                max: Some(0),
                percent: 0,
            }
        );
    }

    #[test]
    fn effective_row_size_leaves_a_visible_numbers_row_untouched() {
        let hidden = HashSet::from([1]);
        let natural = RowSize {
            min: 4,
            max: Some(6),
            percent: 0,
        };

        let size = effective_row_size(&hidden, 2, natural);

        assert_eq!(size, natural);
    }

    #[test]
    fn no_table_visible_is_false_while_any_of_the_5_rows_is_still_shown() {
        let hidden = HashSet::from([1, 2, 3, 4]);

        assert!(!no_table_visible(&hidden));
    }

    #[test]
    fn no_table_visible_is_true_once_all_5_rows_are_hidden() {
        let hidden = HashSet::from([1, 2, 3, 4, 5]);

        assert!(no_table_visible(&hidden));
    }

    #[test]
    fn fewer_than_two_rows_visible_is_false_with_two_rows_shown() {
        let hidden = HashSet::from([1, 2, 3]);

        assert!(!fewer_than_two_rows_visible(&hidden));
    }

    #[test]
    fn fewer_than_two_rows_visible_is_true_with_only_one_row_shown() {
        let hidden = HashSet::from([1, 2, 3, 4]);

        assert!(fewer_than_two_rows_visible(&hidden));
    }

    #[test]
    fn fewer_than_two_rows_visible_is_true_with_no_rows_shown() {
        let hidden = HashSet::from([1, 2, 3, 4, 5]);

        assert!(fewer_than_two_rows_visible(&hidden));
    }

    #[test]
    fn shift_component_swaps_with_its_neighbor_below() {
        let mut order = vec![1, 2, 3, 4];

        shift_component(&mut order, 2, 1);

        assert_eq!(order, [1, 3, 2, 4]);
    }

    #[test]
    fn shift_component_swaps_with_its_neighbor_above() {
        let mut order = vec![1, 2, 3, 4];

        shift_component(&mut order, 3, -1);

        assert_eq!(order, [1, 3, 2, 4]);
    }

    #[test]
    fn shift_component_moving_the_top_element_up_wraps_it_to_the_bottom() {
        let mut order = vec![1, 2, 3, 4];

        shift_component(&mut order, 1, -1);

        assert_eq!(order, [2, 3, 4, 1]);
    }

    #[test]
    fn shift_component_moving_the_bottom_element_down_wraps_it_to_the_top() {
        let mut order = vec![1, 2, 3, 4];

        shift_component(&mut order, 4, 1);

        assert_eq!(order, [4, 1, 2, 3]);
    }

    #[test]
    fn shift_component_does_nothing_when_the_number_is_not_present() {
        let mut order = vec![1, 2, 3, 4];

        shift_component(&mut order, 9, 1);

        assert_eq!(order, [1, 2, 3, 4]);
    }

    #[test]
    fn row_arrangement_new_starts_with_nothing_hidden_or_picked_up() {
        let rows = RowArrangement::new(vec![1, 2, 3, 4]);

        assert_eq!(rows.order(), [1, 2, 3, 4]);
        assert_eq!(rows.moving(), None);
        assert!(!rows.is_hidden(1));
    }

    #[test]
    fn from_component_order_hides_numbers_missing_from_a_short_list() {
        let rows = RowArrangement::from_component_order(vec![1, 2, 5], None);

        assert_eq!(rows.order(), [1, 2, 5, 3, 4]);
        assert!(!rows.is_hidden(1));
        assert!(!rows.is_hidden(2));
        assert!(rows.is_hidden(3));
        assert!(rows.is_hidden(4));
        assert!(!rows.is_hidden(5));
    }

    #[test]
    fn from_component_order_preserves_the_given_relative_order_of_visible_rows() {
        let rows = RowArrangement::from_component_order(vec![5, 1], None);

        assert_eq!(rows.order(), [5, 1, 2, 3, 4]);
        assert!(rows.is_hidden(2));
        assert!(rows.is_hidden(3));
        assert!(rows.is_hidden(4));
    }

    #[test]
    fn from_component_order_with_the_full_permutation_hides_nothing() {
        let rows = RowArrangement::from_component_order(vec![2, 1, 4, 3, 5], None);

        assert_eq!(rows.order(), [2, 1, 4, 3, 5]);
        for number in 1..=5 {
            assert!(!rows.is_hidden(number));
        }
    }

    #[test]
    fn from_component_order_with_an_empty_list_hides_everything() {
        let rows = RowArrangement::from_component_order(vec![], None);

        assert_eq!(rows.order(), [1, 2, 3, 4, 5]);
        assert!(rows.no_table_visible());
    }

    #[test]
    fn from_component_order_with_explicit_hidden_components_uses_it_verbatim() {
        // `hidden_components` present (even as `Some(vec![])`) means
        // `component_order` is the full stacking order already, hidden
        // rows included at their own position — unlike the `None` case
        // above, nothing here is derived from what's missing from it.
        let rows = RowArrangement::from_component_order(vec![2, 1, 3, 4, 5], Some(vec![2]));

        assert_eq!(rows.order(), [2, 1, 3, 4, 5]);
        assert!(rows.is_hidden(2));
        assert!(!rows.is_hidden(1));
        assert!(!rows.is_hidden(3));
    }

    #[test]
    fn from_component_order_with_explicit_hidden_components_ignores_what_order_leaves_out() {
        // Without `hidden_components`, a short `component_order` list
        // implies "the rest are hidden" (see the `_hides_numbers_missing`
        // test above). With an explicit `hidden_components`, that
        // implication doesn't apply: only the named numbers are hidden.
        let rows = RowArrangement::from_component_order(vec![1, 2, 5], Some(vec![]));

        assert!(!rows.is_hidden(3));
        assert!(!rows.is_hidden(4));
    }

    #[test]
    fn hidden_sorted_returns_the_hidden_numbers_in_ascending_order() {
        let mut rows = RowArrangement::from_component_order(vec![1, 2, 3, 4, 5], None);
        rows.toggle_hidden(4);
        rows.toggle_hidden(2);

        assert_eq!(rows.hidden_sorted(), vec![2, 4]);
    }

    #[test]
    fn row_arrangement_toggle_hidden_flips_back_and_forth() {
        let mut rows = RowArrangement::new(vec![1, 2, 3, 4]);

        rows.toggle_hidden(2);
        assert!(rows.is_hidden(2));

        rows.toggle_hidden(2);
        assert!(!rows.is_hidden(2));
    }

    #[test]
    fn row_arrangement_pick_up_ignores_a_hidden_row() {
        let mut rows = RowArrangement::new(vec![1, 2, 3, 4]);
        rows.toggle_hidden(3);

        rows.pick_up(3);

        assert_eq!(rows.moving(), None);
    }

    #[test]
    fn row_arrangement_pick_up_then_put_down() {
        let mut rows = RowArrangement::new(vec![1, 2, 3, 4]);

        rows.pick_up(2);
        assert_eq!(rows.moving(), Some(2));

        rows.put_down();
        assert_eq!(rows.moving(), None);
    }

    #[test]
    fn row_arrangement_move_up_and_down_shift_the_picked_row() {
        let mut rows = RowArrangement::new(vec![1, 2, 3, 4]);
        rows.pick_up(2);

        rows.move_up();
        assert_eq!(rows.order(), [2, 1, 3, 4]);

        rows.move_down();
        assert_eq!(rows.order(), [1, 2, 3, 4]);
    }

    #[test]
    fn cancel_move_restores_the_order_from_when_begin_move_was_called() {
        let mut rows = RowArrangement::new(vec![1, 2, 3, 4]);
        rows.begin_move();
        rows.pick_up(2);
        rows.move_up();
        assert_eq!(rows.order(), [2, 1, 3, 4]);

        rows.cancel_move();

        assert_eq!(rows.order(), [1, 2, 3, 4]);
        assert_eq!(rows.moving(), None);
    }

    #[test]
    fn begin_move_drops_whatever_was_already_picked_up() {
        let mut rows = RowArrangement::new(vec![1, 2, 3, 4]);
        rows.pick_up(2);

        rows.begin_move();

        assert_eq!(rows.moving(), None);
    }

    #[test]
    fn cancel_move_without_a_prior_begin_move_leaves_the_order_unchanged() {
        let mut rows = RowArrangement::new(vec![1, 2, 3, 4]);
        rows.pick_up(2);
        rows.move_up();

        rows.cancel_move();

        assert_eq!(rows.order(), [2, 1, 3, 4]);
        assert_eq!(rows.moving(), None);
    }

    #[test]
    fn row_arrangement_move_up_is_a_no_op_when_nothing_is_picked_up() {
        let mut rows = RowArrangement::new(vec![1, 2, 3, 4]);

        rows.move_up();

        assert_eq!(rows.order(), [1, 2, 3, 4]);
    }

    #[test]
    fn row_arrangement_no_table_visible_once_all_5_rows_are_hidden() {
        let mut rows = RowArrangement::new(vec![1, 2, 3, 4, 5]);
        assert!(!rows.no_table_visible());

        for number in 1..=5 {
            rows.toggle_hidden(number);
        }

        assert!(rows.no_table_visible());
    }

    #[test]
    fn row_arrangement_move_disabled_once_only_one_row_remains_visible() {
        let mut rows = RowArrangement::new(vec![1, 2, 3, 4, 5]);
        assert!(!rows.move_disabled());

        for number in [1, 2, 3, 4] {
            rows.toggle_hidden(number);
        }

        assert!(rows.move_disabled());
    }

    #[test]
    fn rates_new_computes_update_interval_ms_from_the_update_rate() {
        let evenly = Rates::new(4.0, 60.0, 5.0);
        assert_eq!(evenly.update_interval_ms, 200);

        let rounded = Rates::new(4.0, 60.0, 3.0);
        assert_eq!(rounded.update_interval_ms, 333);
    }

    #[test]
    fn rates_new_clamps_update_interval_ms_to_the_floor_for_an_update_rate_above_2000() {
        let rates = Rates::new(4.0, 60.0, 3000.0);

        assert_eq!(rates.update_interval_ms, MIN_UPDATE_INTERVAL_MS);
    }

    #[test]
    fn rates_new_keeps_tick_and_frame_rate_as_given() {
        let rates = Rates::new(4.0, 60.0, 5.0);

        assert_eq!(rates.tick_rate, 4.0);
        assert_eq!(rates.frame_rate, 60.0);
        assert_eq!(rates.update_rate, 5.0);
    }

    #[test]
    fn adjust_update_interval_ms_steps_up_and_down() {
        assert_eq!(adjust_update_interval_ms(500, UPDATE_INTERVAL_STEP_MS), 600);
        assert_eq!(
            adjust_update_interval_ms(500, -UPDATE_INTERVAL_STEP_MS),
            400
        );
    }

    #[test]
    fn adjust_update_interval_ms_does_not_go_below_the_floor() {
        assert_eq!(
            adjust_update_interval_ms(MIN_UPDATE_INTERVAL_MS, -UPDATE_INTERVAL_STEP_MS),
            MIN_UPDATE_INTERVAL_MS
        );
    }

    #[test]
    fn hidden_debug_row_collapses_to_zero_height() {
        let area = Rect::new(0, 0, 80, 24);
        let sizes = [
            RowSize {
                min: 1,
                max: Some(1),
                percent: 0,
            }, // header
            RowSize {
                min: 3,
                max: None,
                percent: 100,
            }, // processes
            RowSize {
                min: 0,
                max: Some(0),
                percent: 0,
            }, // debug, hidden
            RowSize {
                min: 1,
                max: Some(1),
                percent: 0,
            }, // footer
        ];

        let areas = layout_rows(area, sizes);

        assert_eq!(areas[2].height, 0);
    }

    #[test]
    fn shown_debug_row_gets_its_fixed_height() {
        let area = Rect::new(0, 0, 80, 24);
        let sizes = [
            RowSize {
                min: 1,
                max: Some(1),
                percent: 0,
            },
            RowSize {
                min: 3,
                max: None,
                percent: 100,
            },
            RowSize {
                min: 8,
                max: Some(8),
                percent: 0,
            }, // debug, shown
            RowSize {
                min: 1,
                max: Some(1),
                percent: 0,
            },
        ];

        let areas = layout_rows(area, sizes);

        assert_eq!(areas[2].height, 8);
    }

    #[test]
    fn a_flexible_row_capped_by_max_gives_its_leftover_to_the_other_flexible_row() {
        let area = Rect::new(0, 0, 80, 20);
        let sizes = [
            RowSize {
                min: 0,
                max: Some(5),
                percent: 50,
            },
            RowSize {
                min: 0,
                max: None,
                percent: 50,
            },
        ];

        let areas = layout_rows(area, sizes);

        assert_eq!(areas[0].height, 5, "capped at its max");
        assert_eq!(
            areas[1].height, 15,
            "the uncapped row should absorb what the capped one gave up"
        );
    }

    #[test]
    fn a_lone_visible_stat_panel_fills_the_rest_of_the_window() {
        use crate::components::STAT_PANEL_FLEX_WEIGHT;

        let area = Rect::new(0, 0, 80, 20);
        let hidden = RowSize {
            min: 0,
            max: Some(0),
            percent: 0,
        };
        let sizes = [
            RowSize {
                min: 5,
                max: None,
                percent: STAT_PANEL_FLEX_WEIGHT,
            }, // cpu, the only visible row
            hidden, // mem
            hidden, // disk
            hidden, // processes
            RowSize {
                min: 1,
                max: Some(1),
                percent: 0,
            }, // menu bar
        ];

        let areas = layout_rows(area, sizes);

        assert_eq!(
            areas[0].height, 19,
            "cpu should fill everything but the menu bar"
        );
        assert_eq!(areas[4].height, 1, "the menu bar stays its fixed 1 line");
    }

    #[test]
    fn two_visible_stat_panels_split_the_rest_of_the_window_evenly() {
        use crate::components::STAT_PANEL_FLEX_WEIGHT;

        let area = Rect::new(0, 0, 80, 21);
        let hidden = RowSize {
            min: 0,
            max: Some(0),
            percent: 0,
        };
        let stat_panel = RowSize {
            min: 5,
            max: None,
            percent: STAT_PANEL_FLEX_WEIGHT,
        };
        let sizes = [
            stat_panel, // cpu
            stat_panel, // mem
            hidden,     // disk
            hidden,     // processes
            RowSize {
                min: 1,
                max: Some(1),
                percent: 0,
            }, // menu bar
        ];

        let areas = layout_rows(area, sizes);

        assert_eq!(
            areas[0].height, 10,
            "cpu's even half of the leftover 20 rows"
        );
        assert_eq!(
            areas[1].height, 10,
            "mem's even half of the leftover 20 rows"
        );
        assert_eq!(areas[4].height, 1, "the menu bar stays its fixed 1 line");
    }
}
