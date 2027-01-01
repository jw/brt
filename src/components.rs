use color_eyre::Result;
use crossterm::event::{KeyEvent, MouseEvent};
use ratatui::{
    layout::{Rect, Size},
    style::{Color, Style},
    text::{Line, Span},
    Frame,
};
use tokio::sync::mpsc::UnboundedSender;

use crate::{action::Action, config::Config, tui::Event};

pub mod about;
pub mod battery;
pub mod cpu;
pub mod debug;
pub mod disk;
pub mod fps;
pub mod graph;
pub mod mem;
pub mod menu;
pub mod net;
pub mod processes;

/// Digits as Unicode superscript characters, index == digit (`SUPERSCRIPT_DIGITS[1] == '¹'`).
const SUPERSCRIPT_DIGITS: [char; 10] = ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'];

/// Weight a movable stat panel (cpu/mem/disk) claims any leftover
/// vertical space with, once every currently-hidden row has dropped out
/// of the flexible pool (`effective_row_size` in `app.rs` forces a
/// hidden row to `percent: 0`). Equal across all three, so two or three
/// visible stat panels split whatever's left evenly.
/// [`crate::components::processes::ProcessesComponent`]'s own much
/// larger weight means the process list still claims nearly all of it
/// whenever it's visible too, same as today. A movable row's
/// `row_size()` must pair this with `max: None` — pinning `max` to the
/// same fixed value as `min` silently breaks "always fill the window,
/// menu bar last" whenever sibling rows are hidden.
pub const STAT_PANEL_FLEX_WEIGHT: u16 = 1;

/// A bordered component's border color: its configured move-mode
/// highlight (falling back to yellow if unconfigured, e.g. a component
/// never registered with `Config`) when it's the row currently picked up
/// in move mode, `base_color` (the panel's own themed, unhighlighted
/// border color, e.g. `Theme::cpu_box`) otherwise.
pub fn border_color(is_picked: bool, highlight_color: Option<Color>, base_color: Color) -> Color {
    if is_picked {
        highlight_color.unwrap_or(Color::Yellow)
    } else {
        base_color
    }
}

/// Splits `label` into its first character (styled red, the key that
/// triggers it) and the rest (default style) — e.g. for a menu item like
/// "Options", bound to the `o` key.
pub fn highlighted_key(label: &str) -> Vec<Span<'static>> {
    let mut chars = label.chars();
    let Some(first) = chars.next() else {
        return vec![];
    };
    vec![
        Span::styled(first.to_string(), Style::default().fg(Color::Red)),
        Span::raw(chars.as_str().to_string()),
    ]
}

/// Builds a bordered component's left-aligned title: a red superscript
/// number — btop-style, naming the key that toggles this box — followed by
/// the component's own name. `number` must be a single digit (0-9).
pub fn numbered_title(number: u8, name: &str) -> Line<'static> {
    let superscript = SUPERSCRIPT_DIGITS[number as usize];
    Line::from(vec![
        Span::styled(superscript.to_string(), Style::default().fg(Color::Red)),
        Span::raw(name.to_string()),
    ])
}

/// `Component` is a trait that represents a visual and interactive element of the user interface.
///
/// Implementors of this trait can be registered with the main application loop and will be able to
/// receive events, update state, and be rendered on the screen.
pub trait Component {
    /// Register an action handler that can send actions for processing if necessary.
    ///
    /// # Arguments
    ///
    /// * `tx` - An unbounded sender that can send actions.
    ///
    /// # Returns
    ///
    /// * `Result<()>` - An Ok result or an error.
    fn register_action_handler(&mut self, tx: UnboundedSender<Action>) -> Result<()> {
        let _ = tx; // to appease clippy
        Ok(())
    }
    /// Register a configuration handler that provides configuration settings if necessary.
    ///
    /// # Arguments
    ///
    /// * `config` - Configuration settings.
    ///
    /// # Returns
    ///
    /// * `Result<()>` - An Ok result or an error.
    fn register_config_handler(&mut self, config: Config) -> Result<()> {
        let _ = config; // to appease clippy
        Ok(())
    }
    /// Initialize the component with a specified area if necessary.
    ///
    /// # Arguments
    ///
    /// * `area` - Rectangular area to initialize the component within.
    ///
    /// # Returns
    ///
    /// * `Result<()>` - An Ok result or an error.
    fn init(&mut self, area: Size) -> Result<()> {
        let _ = area; // to appease clippy
        Ok(())
    }
    /// Handle incoming events and produce actions if necessary.
    ///
    /// # Arguments
    ///
    /// * `event` - An optional event to be processed.
    ///
    /// # Returns
    ///
    /// * `Result<Option<Action>>` - An action to be processed or none.
    fn handle_events(&mut self, event: Option<Event>) -> Result<Option<Action>> {
        let action = match event {
            Some(Event::Key(key_event)) => self.handle_key_event(key_event)?,
            Some(Event::Mouse(mouse_event)) => self.handle_mouse_event(mouse_event)?,
            _ => None,
        };
        Ok(action)
    }
    /// Handle key events and produce actions if necessary.
    ///
    /// # Arguments
    ///
    /// * `key` - A key event to be processed.
    ///
    /// # Returns
    ///
    /// * `Result<Option<Action>>` - An action to be processed or none.
    fn handle_key_event(&mut self, key: KeyEvent) -> Result<Option<Action>> {
        let _ = key; // to appease clippy
        Ok(None)
    }
    /// Handle mouse events and produce actions if necessary.
    ///
    /// # Arguments
    ///
    /// * `mouse` - A mouse event to be processed.
    ///
    /// # Returns
    ///
    /// * `Result<Option<Action>>` - An action to be processed or none.
    fn handle_mouse_event(&mut self, mouse: MouseEvent) -> Result<Option<Action>> {
        let _ = mouse; // to appease clippy
        Ok(None)
    }
    /// Update the state of the component based on a received action. (REQUIRED)
    ///
    /// # Arguments
    ///
    /// * `action` - An action that may modify the state of the component.
    ///
    /// # Returns
    ///
    /// * `Result<Option<Action>>` - An action to be processed or none.
    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        let _ = action; // to appease clippy
        Ok(None)
    }
    /// Render the component on the screen. (REQUIRED)
    ///
    /// # Arguments
    ///
    /// * `f` - A frame used for rendering.
    /// * `area` - The area in which the component should be drawn.
    ///
    /// # Returns
    ///
    /// * `Result<()>` - An Ok result or an error.
    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()>;

    /// How this component wants to be sized as a row in `App`'s vertical
    /// layout. `percent == 0` means a fixed row that always wants exactly
    /// `min`; `percent > 0` means a flexible row wanting that share of
    /// whatever space is left, optionally clamped by `min`/`max`. The
    /// default suits any fixed single-line row (`Footer`, ...).
    fn row_size(&self) -> RowSize {
        RowSize {
            min: 1,
            max: Some(1),
            percent: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowSize {
    pub min: u16,
    pub max: Option<u16>,
    pub percent: u16,
}

#[cfg(test)]
mod tests {
    use crossterm::event::{KeyCode, KeyModifiers, MouseEventKind};

    use super::*;

    #[test]
    fn highlighted_key_styles_the_first_character_red_and_the_rest_default() {
        let spans = highlighted_key("Options");

        assert_eq!(spans.len(), 2);
        assert_eq!(spans[0].content, "O");
        assert_eq!(spans[0].style, Style::default().fg(Color::Red));
        assert_eq!(spans[1].content, "ptions");
        assert_eq!(spans[1].style, Style::default());
    }

    #[test]
    fn numbered_title_is_a_red_superscript_digit_directly_against_the_name() {
        let title = numbered_title(2, "mem");

        assert_eq!(title.spans.len(), 2);
        assert_eq!(title.spans[0].content, "²");
        assert_eq!(title.spans[0].style, Style::default().fg(Color::Red));
        assert_eq!(title.spans[1].content, "mem");
        assert_eq!(title.spans[1].style, Style::default());
    }

    #[test]
    fn border_color_is_the_base_color_when_not_picked() {
        assert_eq!(
            border_color(false, Some(Color::Red), Color::Green),
            Color::Green
        );
    }

    #[test]
    fn border_color_is_the_configured_highlight_when_picked() {
        assert_eq!(
            border_color(true, Some(Color::Red), Color::Green),
            Color::Red
        );
    }

    #[test]
    fn border_color_falls_back_to_yellow_when_picked_but_unconfigured() {
        assert_eq!(border_color(true, None, Color::Green), Color::Yellow);
    }

    /// Implements only `draw` (the trait's one method with no default),
    /// so every other method below exercises the trait's own default.
    struct Minimal;

    impl Component for Minimal {
        fn draw(&mut self, _frame: &mut Frame, _area: Rect) -> Result<()> {
            Ok(())
        }
    }

    fn key_event() -> KeyEvent {
        KeyEvent::new(KeyCode::Char('q'), KeyModifiers::empty())
    }

    fn mouse_event() -> MouseEvent {
        MouseEvent {
            kind: MouseEventKind::Moved,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::empty(),
        }
    }

    #[test]
    fn register_action_handler_default_succeeds_without_sending_anything() {
        let mut component = Minimal;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();

        component.register_action_handler(tx).unwrap();

        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn register_config_handler_default_succeeds() {
        let mut component = Minimal;

        component
            .register_config_handler(Config::default())
            .unwrap();
    }

    #[test]
    fn init_default_succeeds() {
        let mut component = Minimal;

        component.init(Size::new(80, 24)).unwrap();
    }

    #[test]
    fn handle_key_event_default_returns_no_action() {
        let mut component = Minimal;

        assert_eq!(component.handle_key_event(key_event()).unwrap(), None);
    }

    #[test]
    fn handle_mouse_event_default_returns_no_action() {
        let mut component = Minimal;

        assert_eq!(component.handle_mouse_event(mouse_event()).unwrap(), None);
    }

    #[test]
    fn update_default_returns_no_action() {
        let mut component = Minimal;

        assert_eq!(component.update(Action::Tick).unwrap(), None);
    }

    #[test]
    fn row_size_default_is_a_single_fixed_line() {
        let component = Minimal;

        assert_eq!(
            component.row_size(),
            RowSize {
                min: 1,
                max: Some(1),
                percent: 0,
            }
        );
    }

    #[test]
    fn handle_events_default_delegates_key_events_to_handle_key_event() {
        let mut component = Minimal;

        // `Minimal` doesn't override `handle_key_event`, so this exercises
        // `handle_events`'s dispatch, not just its own default body.
        assert_eq!(
            component
                .handle_events(Some(Event::Key(key_event())))
                .unwrap(),
            None
        );
    }

    #[test]
    fn handle_events_default_delegates_mouse_events_to_handle_mouse_event() {
        let mut component = Minimal;

        assert_eq!(
            component
                .handle_events(Some(Event::Mouse(mouse_event())))
                .unwrap(),
            None
        );
    }

    #[test]
    fn handle_events_default_ignores_non_key_mouse_events() {
        let mut component = Minimal;

        assert_eq!(component.handle_events(Some(Event::Tick)).unwrap(), None);
    }

    #[test]
    fn handle_events_default_ignores_a_missing_event() {
        let mut component = Minimal;

        assert_eq!(component.handle_events(None).unwrap(), None);
    }
}
