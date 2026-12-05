use serde::{Deserialize, Serialize};
use strum::Display;

#[derive(Debug, Clone, PartialEq, Eq, Display, Serialize, Deserialize)]
pub enum Action {
    Tick,
    Render,
    Resize(u16, u16),
    Suspend,
    Resume,
    Update(u128),
    Quit,
    Up,
    Down,
    PageUp,
    PageDown,
    ClearScreen,
    Error(String),
    ToggleDebug,
    IncreaseUpdateInterval,
    DecreaseUpdateInterval,
    // Broadcasts the current update interval, in ms, after it changes (or
    // once at startup): the single source of truth components display
    // from, rather than each re-deriving it from Increase/DecreaseUpdateInterval.
    UpdateIntervalChanged(u64),
}
