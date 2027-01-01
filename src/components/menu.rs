use super::battery::BatteryComponent;
use super::{highlighted_key, Component};
use crate::action::Action;
use crate::app::{fewer_than_two_rows_visible, resolve_hidden, Mode};
use crate::config::Config;
use chrono::{DateTime, Local};
use color_eyre::Result;
use ratatui::prelude::*;
use ratatui::widgets::{Block, Paragraph};
use std::collections::HashSet;

/// What the menu bar shows instead of (in place of) the usual menu items
/// while move mode is active, mirroring [`crate::app::App`]'s own
/// `mode`/`moving` state via the same broadcast [`Action`]s.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum MoveHint {
    #[default]
    Hidden,
    Picking,
    Moving(u8),
}

/// The bottom menu bar: `Options | Help | Move | Quit` (with each item's
/// key letter in red) on the left, the clock centered and the
/// battery/update-interval readout on the right — all replaced by the
/// move-mode hint while moving.
#[derive(Default)]
pub struct MenuBar<'a> {
    /// Mirrors [`crate::app::App`]'s own `mode`, via the same broadcast
    /// [`Action`]s `move_hint` already reacts to plus
    /// `Action::EnterFilterMode`/`ConfirmFilter`/`CancelFilter`; shown as a
    /// MENU/MOVE/FILTER label alongside the existing menu items/move hint.
    mode: Mode,
    /// What to show in place of the usual menu items while move mode is active.
    move_hint: MoveHint,
    /// Mirrors [`crate::app::App`]'s own `hidden_components`, tracked here
    /// too so the menu can gray out "Move" once [`fewer_than_two_rows_visible`]
    /// (there's nothing, or only one row, left to pick up and move).
    hidden_components: HashSet<u8>,
    /// Refreshed on [`Action::Render`], not every tick, so it only
    /// recomputes as often as it's drawn (moved here from `CpuComponent`).
    time: DateTime<Local>,
    /// Nested rather than duplicated: delegates battery formatting to [`BatteryComponent`].
    battery: BatteryComponent<'a>,
    /// The current data-refresh interval, for display; set from [`Action::UpdateIntervalChanged`].
    update_interval_ms: u64,
}

impl Component for MenuBar<'_> {
    /// Seeds `hidden_components` from the starting `component_order`
    /// (`App` derives its own hidden set the same way, in
    /// `RowArrangement::from_component_order`, but never broadcasts it as
    /// `Action::ToggleComponent`s) — otherwise "Move" stays enabled in the
    /// very first frame even when every row starts hidden, until some
    /// later toggle happens to catch this up. Also forwards to the nested
    /// battery component, since `App` only calls `register_config_handler`
    /// on its own top-level components, never on `battery` directly.
    fn register_config_handler(&mut self, config: Config) -> Result<()> {
        self.hidden_components = resolve_hidden(
            &config.config.component_order,
            &config.config.hidden_components,
        );
        self.battery.register_config_handler(config)?;
        Ok(())
    }

    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::EnterMoveMode => {
                self.move_hint = MoveHint::Picking;
                self.mode = Mode::Move;
            }
            Action::PickComponent(number) => {
                if !self.hidden_components.contains(&number) {
                    self.move_hint = MoveHint::Moving(number);
                }
            }
            Action::ExitMoveMode | Action::CancelMoveMode => {
                self.move_hint = MoveHint::Hidden;
                self.mode = Mode::Home;
            }
            Action::EnterFilterMode => self.mode = Mode::Filter,
            Action::ConfirmFilter | Action::CancelFilter => self.mode = Mode::Home,
            Action::ToggleComponent(number) if !self.hidden_components.remove(&number) => {
                self.hidden_components.insert(number);
            }
            Action::Render => self.time = Local::now(),
            Action::Update(since) => {
                let _ = self.battery.update(Action::Update(since));
            }
            Action::UpdateIntervalChanged(ms) => self.update_interval_ms = ms,
            _ => {}
        }
        Ok(None)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        // No border, so `title_top` just places left/center/right text on
        // the row itself (titles don't require borders); same technique
        // `cpu.rs` used for its own top border.
        let hint = move_hint_text(self.move_hint, &self.hidden_components);
        let left_line = match &hint {
            Some(hint) => Line::raw(format!("{} | {hint}", mode_label(self.mode))),
            None => {
                let mut spans = vec![Span::raw(format!("{} | ", mode_label(self.mode)))];
                spans.extend(menu_line(fewer_than_two_rows_visible(&self.hidden_components)).spans);
                Line::from(spans)
            }
        };
        let block = if hint.is_some() {
            Block::default().title_top(left_line.alignment(Alignment::Left))
        } else {
            let time_text = self.time.format("%H:%M:%S%.3f").to_string();
            Block::default()
                .title_top(left_line.alignment(Alignment::Left))
                .title_top(Line::raw(time_text).alignment(Alignment::Center))
                .title_top(
                    right_title(&self.battery.line, self.update_interval_ms)
                        .alignment(Alignment::Right),
                )
        };
        frame.render_widget(Paragraph::new("").block(block), area);

        Ok(())
    }
}

/// The MENU/MOVE/FILTER label shown at the start of the menu bar's left
/// slot, alongside (not instead of) the existing menu items/move hint.
fn mode_label(mode: Mode) -> &'static str {
    match mode {
        Mode::Home => "MENU",
        Mode::Move => "MOVE",
        Mode::Filter => "FILTER",
    }
}

/// Combines battery and the update-interval control into one right-aligned
/// title line. `battery_line` is empty when there's no battery to report
/// (see `battery.rs`'s `Line::default()` cases) — in which case this skips
/// the leading " | " separator, which would otherwise dangle with nothing
/// on its left.
fn right_title<'a>(battery_line: &Line<'a>, update_interval_ms: u64) -> Line<'a> {
    let mut spans = battery_line.spans.clone();
    let separator = if spans.is_empty() { "" } else { " | " };
    spans.push(Span::raw(format!("{separator}- {update_interval_ms}ms + ")));
    Line::from(spans)
}

/// The default menu bar line, shown whenever no move hint pre-empts it:
/// each item's key letter in red, items separated by " | ". "Move" renders
/// dark gray instead (no red key letter) while `move_disabled` — there's no
/// table row left to pick up and move.
fn menu_line(move_disabled: bool) -> Line<'static> {
    let items = ["Options", "Help", "Move", "Quit"];
    let mut spans = Vec::new();
    for (i, item) in items.iter().enumerate() {
        if i > 0 {
            spans.push(Span::raw(" | "));
        }
        if *item == "Move" && move_disabled {
            spans.push(Span::styled(*item, Style::default().fg(Color::DarkGray)));
        } else {
            spans.extend(highlighted_key(item));
        }
    }
    Line::from(spans)
}

/// The hint text for the current `MoveHint`, or `None` when hidden.
/// `Picking` only lists rows not in `hidden` — there's nothing to pick
/// up and move for a row that isn't shown.
fn move_hint_text(hint: MoveHint, hidden: &HashSet<u8>) -> Option<String> {
    match hint {
        MoveHint::Hidden => None,
        MoveHint::Picking => {
            let visible: Vec<String> = (1..=5)
                .filter(|n| !hidden.contains(n))
                .map(|n| n.to_string())
                .collect();
            Some(format!(
                "move: [{}] pick a row · m/esc cancel",
                visible.join(", ")
            ))
        }
        MoveHint::Moving(number) => Some(format!("move {number}: ↑↓ reorder · m/esc done")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn register_config_handler_forwards_to_the_nested_battery_component() {
        use crate::config::Theme;

        let mut menu = MenuBar::default();
        let config = Config {
            theme: Theme {
                gradient_low: Color::Rgb(0x77, 0xca, 0x9b),
                ..Default::default()
            },
            ..Default::default()
        };

        menu.register_config_handler(config.clone()).unwrap();

        assert_eq!(
            menu.battery.theme, config.theme,
            "MenuBar::register_config_handler should forward to the nested \
             battery component, so its bar meter picks up the theme"
        );
    }

    #[test]
    fn update_forwards_to_the_nested_battery_component() {
        let mut menu = MenuBar::default();
        menu.battery.line = Line::from("stale");

        menu.update(Action::Update(0)).unwrap();

        assert_ne!(
            menu.battery.line,
            Line::from("stale"),
            "MenuBar::update(Action::Update(_)) should forward to the nested \
             battery component, refreshing its line away from this sentinel"
        );
    }

    #[test]
    fn right_title_separates_battery_and_the_update_interval_with_a_pipe() {
        let battery_line = Line::from("BAT? 96%");

        let title = right_title(&battery_line, 1000);

        let rendered: String = title.spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(rendered, "BAT? 96% | - 1000ms + ");
    }

    #[test]
    fn right_title_omits_the_leading_pipe_when_there_is_no_battery() {
        let title = right_title(&Line::default(), 1000);

        let rendered: String = title.spans.iter().map(|s| s.content.as_ref()).collect();
        assert_eq!(
            rendered, "- 1000ms + ",
            "no battery line should mean no dangling leading \"|\""
        );
    }

    #[test]
    fn move_hint_defaults_to_hidden() {
        let menu = MenuBar::default();

        assert_eq!(menu.move_hint, MoveHint::Hidden);
    }

    #[test]
    fn mode_defaults_to_home() {
        let menu = MenuBar::default();

        assert_eq!(menu.mode, Mode::Home);
    }

    #[test]
    fn entering_move_mode_sets_mode_to_move() {
        let mut menu = MenuBar::default();

        menu.update(Action::EnterMoveMode).unwrap();

        assert_eq!(menu.mode, Mode::Move);
    }

    #[test]
    fn exiting_move_mode_sets_mode_back_to_home() {
        let mut menu = MenuBar::default();
        menu.update(Action::EnterMoveMode).unwrap();

        menu.update(Action::ExitMoveMode).unwrap();

        assert_eq!(menu.mode, Mode::Home);
    }

    #[test]
    fn canceling_move_mode_sets_mode_back_to_home() {
        let mut menu = MenuBar::default();
        menu.update(Action::EnterMoveMode).unwrap();

        menu.update(Action::CancelMoveMode).unwrap();

        assert_eq!(menu.mode, Mode::Home);
    }

    #[test]
    fn entering_filter_mode_sets_mode_to_filter() {
        let mut menu = MenuBar::default();

        menu.update(Action::EnterFilterMode).unwrap();

        assert_eq!(menu.mode, Mode::Filter);
    }

    #[test]
    fn confirming_filter_sets_mode_back_to_home() {
        let mut menu = MenuBar::default();
        menu.update(Action::EnterFilterMode).unwrap();

        menu.update(Action::ConfirmFilter).unwrap();

        assert_eq!(menu.mode, Mode::Home);
    }

    #[test]
    fn canceling_filter_sets_mode_back_to_home() {
        let mut menu = MenuBar::default();
        menu.update(Action::EnterFilterMode).unwrap();

        menu.update(Action::CancelFilter).unwrap();

        assert_eq!(menu.mode, Mode::Home);
    }

    #[test]
    fn entering_move_mode_shows_the_picking_hint() {
        let mut menu = MenuBar::default();

        menu.update(Action::EnterMoveMode).unwrap();

        assert_eq!(menu.move_hint, MoveHint::Picking);
    }

    #[test]
    fn picking_a_component_shows_which_one_is_being_moved() {
        let mut menu = MenuBar::default();
        menu.update(Action::EnterMoveMode).unwrap();

        menu.update(Action::PickComponent(2)).unwrap();

        assert_eq!(menu.move_hint, MoveHint::Moving(2));
    }

    #[test]
    fn picking_a_hidden_component_is_ignored() {
        let mut menu = MenuBar::default();
        menu.update(Action::ToggleComponent(3)).unwrap();
        menu.update(Action::EnterMoveMode).unwrap();

        menu.update(Action::PickComponent(3)).unwrap();

        assert_eq!(menu.move_hint, MoveHint::Picking);
    }

    #[test]
    fn exiting_move_mode_hides_the_hint_again() {
        let mut menu = MenuBar::default();
        menu.update(Action::EnterMoveMode).unwrap();
        menu.update(Action::PickComponent(2)).unwrap();

        menu.update(Action::ExitMoveMode).unwrap();

        assert_eq!(menu.move_hint, MoveHint::Hidden);
    }

    #[test]
    fn canceling_move_mode_hides_the_hint_again() {
        let mut menu = MenuBar::default();
        menu.update(Action::EnterMoveMode).unwrap();
        menu.update(Action::PickComponent(2)).unwrap();

        menu.update(Action::CancelMoveMode).unwrap();

        assert_eq!(menu.move_hint, MoveHint::Hidden);
    }

    #[test]
    fn draw_renders_the_menu_label_in_the_normal_menu_state() {
        let mut menu = MenuBar::default();
        // Wide enough that the centered clock doesn't overlap the
        // mode-label-prefixed menu items.
        let mut terminal = Terminal::new(TestBackend::new(100, 1)).unwrap();

        terminal
            .draw(|frame| menu.draw(frame, frame.area()).unwrap())
            .unwrap();

        let rendered: String = (0..100)
            .map(|x| terminal.backend().buffer().cell((x, 0)).unwrap().symbol())
            .collect();
        assert!(
            rendered.starts_with("MENU | Options | Help | Move | Quit"),
            "expected the MENU label before the menu items, got {rendered:?}"
        );
    }

    #[test]
    fn draw_renders_the_move_label_during_move_mode() {
        let mut menu = MenuBar::default();
        menu.update(Action::EnterMoveMode).unwrap();
        menu.update(Action::PickComponent(2)).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(60, 1)).unwrap();

        terminal
            .draw(|frame| menu.draw(frame, frame.area()).unwrap())
            .unwrap();

        let rendered: String = (0..60)
            .map(|x| terminal.backend().buffer().cell((x, 0)).unwrap().symbol())
            .collect();
        assert!(
            rendered.starts_with("MOVE | move 2: ↑↓ reorder · m/esc done"),
            "expected the MOVE label before the move hint, got {rendered:?}"
        );
    }

    #[test]
    fn draw_renders_the_filter_label_during_filter_mode() {
        let mut menu = MenuBar::default();
        menu.update(Action::EnterFilterMode).unwrap();
        // Wide enough that the centered clock doesn't overlap the
        // mode-label-prefixed menu items.
        let mut terminal = Terminal::new(TestBackend::new(100, 1)).unwrap();

        terminal
            .draw(|frame| menu.draw(frame, frame.area()).unwrap())
            .unwrap();

        let rendered: String = (0..100)
            .map(|x| terminal.backend().buffer().cell((x, 0)).unwrap().symbol())
            .collect();
        assert!(
            rendered.starts_with("FILTER | Options | Help | Move | Quit"),
            "expected the FILTER label before the menu items, got {rendered:?}"
        );
    }

    #[test]
    fn draw_renders_the_moving_hint_text_in_the_menu_row() {
        let mut menu = MenuBar::default();
        menu.update(Action::EnterMoveMode).unwrap();
        menu.update(Action::PickComponent(2)).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(60, 1)).unwrap();

        terminal
            .draw(|frame| menu.draw(frame, frame.area()).unwrap())
            .unwrap();

        let rendered: String = (0..60)
            .map(|x| terminal.backend().buffer().cell((x, 0)).unwrap().symbol())
            .collect();
        assert!(
            rendered.starts_with("MOVE | move 2: ↑↓ reorder · m/esc done"),
            "expected the mode label and move hint at the start of the row, got {rendered:?}"
        );
    }

    #[test]
    fn draw_renders_the_picking_hint_listing_only_visible_components() {
        let mut menu = MenuBar::default();
        menu.update(Action::ToggleComponent(3)).unwrap();
        menu.update(Action::EnterMoveMode).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(60, 1)).unwrap();

        terminal
            .draw(|frame| menu.draw(frame, frame.area()).unwrap())
            .unwrap();

        let rendered: String = (0..60)
            .map(|x| terminal.backend().buffer().cell((x, 0)).unwrap().symbol())
            .collect();
        assert!(
            rendered.starts_with("MOVE | move: [1, 2, 4, 5] pick a row · m/esc cancel"),
            "expected only the visible rows listed, got {rendered:?}"
        );
    }

    #[test]
    fn draw_renders_the_move_item_grayed_out_once_every_row_is_hidden() {
        let mut menu = MenuBar::default();
        for number in 1..=5 {
            menu.update(Action::ToggleComponent(number)).unwrap();
        }
        // Wide enough that the centered clock doesn't overlap the
        // mode-label-prefixed menu items.
        let mut terminal = Terminal::new(TestBackend::new(100, 1)).unwrap();

        terminal
            .draw(|frame| menu.draw(frame, frame.area()).unwrap())
            .unwrap();

        let buffer = terminal.backend().buffer();
        for x in [24u16, 25, 26, 27] {
            assert_eq!(
                buffer.cell((x, 0)).unwrap().fg,
                Color::DarkGray,
                "expected \"Move\" grayed out at column {x}"
            );
        }
    }

    #[test]
    fn draw_renders_the_move_item_grayed_out_when_only_one_row_is_visible() {
        let mut menu = MenuBar::default();
        for number in 1..=4 {
            menu.update(Action::ToggleComponent(number)).unwrap();
        }
        // Wide enough that the centered clock doesn't overlap the
        // mode-label-prefixed menu items.
        let mut terminal = Terminal::new(TestBackend::new(100, 1)).unwrap();

        terminal
            .draw(|frame| menu.draw(frame, frame.area()).unwrap())
            .unwrap();

        let buffer = terminal.backend().buffer();
        for x in [24u16, 25, 26, 27] {
            assert_eq!(
                buffer.cell((x, 0)).unwrap().fg,
                Color::DarkGray,
                "expected \"Move\" grayed out at column {x}"
            );
        }
    }

    #[test]
    fn register_config_handler_grays_out_move_from_the_first_frame_when_component_order_hides_everything(
    ) {
        // Reproduces a real bug: at startup, `App` derives its own hidden
        // set straight from `component_order` (never a broadcast
        // `Action::ToggleComponent`, which is the only other way this
        // menu bar learns about hidden rows), so without this handler
        // "Move" stayed red/enabled even with `component_order = []`.
        let mut menu = MenuBar::default();
        let config = Config {
            config: crate::config::AppConfig {
                component_order: vec![],
                ..crate::config::AppConfig::default()
            },
            ..Config::default()
        };

        menu.register_config_handler(config).unwrap();

        let mut terminal = Terminal::new(TestBackend::new(100, 1)).unwrap();
        terminal
            .draw(|frame| menu.draw(frame, frame.area()).unwrap())
            .unwrap();
        let buffer = terminal.backend().buffer();
        for x in [24u16, 25, 26, 27] {
            assert_eq!(
                buffer.cell((x, 0)).unwrap().fg,
                Color::DarkGray,
                "expected \"Move\" grayed out at column {x} from the first frame"
            );
        }
    }

    #[test]
    fn register_config_handler_seeds_hidden_components_from_an_explicit_hidden_components_list() {
        // With `hidden_components` present, `component_order` is the full
        // stacking order (nothing implicitly hidden by omission) — only
        // the numbers `hidden_components` names should end up hidden.
        let mut menu = MenuBar::default();
        let config = Config {
            config: crate::config::AppConfig {
                component_order: vec![1, 2, 3, 4, 5],
                hidden_components: Some(vec![2]),
                ..crate::config::AppConfig::default()
            },
            ..Config::default()
        };

        menu.register_config_handler(config).unwrap();

        assert!(menu.hidden_components.contains(&2));
        assert!(!menu.hidden_components.contains(&1));
        assert!(!menu.hidden_components.contains(&3));
    }

    #[test]
    fn draw_renders_the_clock_centered_in_the_normal_menu_state() {
        let mut menu = MenuBar::default();
        menu.update(Action::Render).unwrap();
        let width = 80u16;
        let mut terminal = Terminal::new(TestBackend::new(width, 1)).unwrap();

        terminal
            .draw(|frame| menu.draw(frame, frame.area()).unwrap())
            .unwrap();

        let chars: Vec<char> = (0..width)
            .map(|x| {
                terminal
                    .backend()
                    .buffer()
                    .cell((x, 0))
                    .unwrap()
                    .symbol()
                    .chars()
                    .next()
                    .unwrap()
            })
            .collect();
        // "HH:MM:SS.mmm": colons at offsets 2 and 5, a dot at offset 8,
        // digits everywhere else.
        let clock_start = chars.windows(12).position(|w| {
            w[2] == ':'
                && w[5] == ':'
                && w[8] == '.'
                && [0, 1, 3, 4, 6, 7, 9, 10, 11]
                    .iter()
                    .all(|&i| w[i].is_ascii_digit())
        });
        let rendered: String = chars.into_iter().collect();
        assert_eq!(
            clock_start,
            Some(((width - 12) / 2) as usize),
            "expected the clock centered in the row, got {rendered:?}"
        );
    }

    #[test]
    fn draw_renders_the_update_interval_on_the_right_in_the_normal_menu_state() {
        let mut menu = MenuBar::default();
        menu.update(Action::UpdateIntervalChanged(1000)).unwrap();
        let width = 80u16;
        let mut terminal = Terminal::new(TestBackend::new(width, 1)).unwrap();

        terminal
            .draw(|frame| menu.draw(frame, frame.area()).unwrap())
            .unwrap();

        let rendered: String = (0..width)
            .map(|x| terminal.backend().buffer().cell((x, 0)).unwrap().symbol())
            .collect();
        let found_at = rendered.find("1000ms");
        assert!(
            found_at.is_some_and(|i| i > (width / 2) as usize),
            "expected \"1000ms\" on the right half of the row, got {rendered:?}"
        );
    }

    #[test]
    fn draw_renders_the_menu_items_with_their_key_letters_in_red() {
        let mut menu = MenuBar::default();
        // Wide enough that the centered clock (added alongside the
        // mode-label-prefixed menu items) doesn't overlap "Move | Quit".
        let mut terminal = Terminal::new(TestBackend::new(100, 1)).unwrap();

        terminal
            .draw(|frame| menu.draw(frame, frame.area()).unwrap())
            .unwrap();

        let buffer = terminal.backend().buffer();
        let rendered: String = (0..100)
            .map(|x| buffer.cell((x, 0)).unwrap().symbol())
            .collect();
        assert!(
            rendered.starts_with("MENU | Options | Help | Move | Quit"),
            "expected the mode label and menu items, got {rendered:?}"
        );
        for x in [7u16, 17, 24, 31] {
            assert_eq!(
                buffer.cell((x, 0)).unwrap().fg,
                Color::Red,
                "expected a red key letter at column {x}"
            );
        }
    }
}
