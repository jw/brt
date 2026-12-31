use serde::{Deserialize, Serialize};
use strum::Display;

/// What [`crate::app::App`] and the components react to, each turn of the
/// event loop. Translated 1:1 from [`crate::tui::Event`] in `App::handle_event`,
/// except for the keybinding-driven variants (`Up`, `Quit`, `ToggleDebug`, ...),
/// which come from looking up a key press in [`crate::config::KeyBindings`].
#[derive(Debug, Clone, PartialEq, Eq, Display, Serialize, Deserialize)]
pub enum Action {
    /// A fixed-rate clock tick, independent of rendering; drives per-tick
    /// bookkeeping like FPS/uptime counters.
    Tick,
    /// Redraw the current frame.
    Render,
    /// The terminal was resized to this (width, height).
    Resize(u16, u16),
    /// Leave the TUI (e.g. on Ctrl-Z) so the shell can take over the terminal.
    Suspend,
    /// Re-enter the TUI after a [`Suspend`](Action::Suspend).
    Resume,
    /// A data-refresh tick, carrying the number of milliseconds since the
    /// previous one; components use this to decide how much of their data
    /// to roll forward.
    Update(u128),
    /// Exit the application.
    Quit,
    /// Move the selection up one row in the process list.
    Up,
    /// Move the selection down one row in the process list.
    Down,
    /// Move the selection up one page in the process list.
    PageUp,
    /// Move the selection down one page in the process list.
    PageDown,
    /// Clear the terminal screen (e.g. after resuming from suspend).
    ClearScreen,
    /// A recoverable error to surface, carrying a human-readable message.
    Error(String),
    /// Show or hide the debug panel.
    ToggleDebug,
    /// Show or hide the numbered component (its title's superscript digit,
    /// e.g. `2` for "²mem") this action names.
    ToggleComponent(u8),
    /// Switch to [`crate::app::Mode::Move`], to reorder the numbered rows.
    EnterMoveMode,
    /// Stop moving, keeping (and saving) the current row order.
    ExitMoveMode,
    /// Stop moving, discarding any reordering done since
    /// [`EnterMoveMode`](Action::EnterMoveMode) — the row order reverts to
    /// what it was before.
    CancelMoveMode,
    /// While in move mode, picks up the numbered row this action names, so
    /// `MoveComponentUp`/`MoveComponentDown` know which one to shift.
    PickComponent(u8),
    /// Shifts the picked-up row one slot up, wrapping past the top to the bottom.
    MoveComponentUp,
    /// Shifts the picked-up row one slot down, wrapping past the bottom to the top.
    MoveComponentDown,
    /// Reverses the process list's sort order (ascending instead of descending).
    ToggleProcessSortOrder,
    /// Cycles the process list's sort column forward (btop's Right).
    NextProcessSortColumn,
    /// Cycles the process list's sort column backward (btop's Left).
    PreviousProcessSortColumn,
    /// Make the data-refresh clock tick less often.
    IncreaseUpdateInterval,
    /// Make the data-refresh clock tick more often.
    DecreaseUpdateInterval,
    /// Broadcasts the current update interval, in ms, after it changes (or
    /// once at startup): the single source of truth components display
    /// from, rather than each re-deriving it from Increase/DecreaseUpdateInterval.
    UpdateIntervalChanged(u64),
    /// Switch to [`crate::app::Mode::Filter`] and start (or resume) editing
    /// the process list's filter text.
    EnterFilterMode,
    /// Stop editing the filter, keeping its text and the narrowed list.
    ConfirmFilter,
    /// Stop editing the filter, discarding its text (the list shows every process again).
    CancelFilter,
    /// Appends one character to the filter text while editing.
    FilterInput(char),
    /// Removes the last character of the filter text while editing.
    FilterBackspace,
}
