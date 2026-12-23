use super::battery::BatteryComponent;
use super::{highlighted_key, Component};
use crate::action::Action;
use crate::app::no_table_visible;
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
/// battery/update-interval readout on the right (moved here from
/// `CpuComponent`'s top border) — all replaced by the move-mode hint while
/// moving.
#[derive(Default)]
pub struct MenuBar<'a> {
    move_hint: MoveHint,
    /// Mirrors [`crate::app::App`]'s own `hidden_components`, tracked here
    /// too so the menu can gray out "Move" once [`no_table_visible`] (there's
    /// nothing left to pick up and move).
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
    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::EnterMoveMode => self.move_hint = MoveHint::Picking,
            Action::PickComponent(number) => {
                if !self.hidden_components.contains(&number) {
                    self.move_hint = MoveHint::Moving(number);
                }
            }
            Action::ExitMoveMode => self.move_hint = MoveHint::Hidden,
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
        let block = match move_hint_text(self.move_hint, &self.hidden_components) {
            Some(hint) => Block::default().title_top(Line::raw(hint).alignment(Alignment::Left)),
            None => {
                let time_text = self.time.format("%H:%M:%S%.3f").to_string();
                Block::default()
                    .title_top(
                        menu_line(no_table_visible(&self.hidden_components))
                            .alignment(Alignment::Left),
                    )
                    .title_top(Line::raw(time_text).alignment(Alignment::Center))
                    .title_top(
                        right_title(&self.battery.line, self.update_interval_ms)
                            .alignment(Alignment::Right),
                    )
            }
        };
        frame.render_widget(Paragraph::new("").block(block), area);

        Ok(())
    }
}

/// Combines battery and the update-interval control into one
/// right-aligned title line (moved here from `cpu.rs`, which adapted it
/// from the now-removed `Header`'s `right_block`).
fn right_title<'a>(battery_line: &Line<'a>, update_interval_ms: u64) -> Line<'a> {
    let mut spans = battery_line.spans.clone();
    spans.push(Span::raw(format!("  - {update_interval_ms}ms + ")));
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
            let visible: Vec<String> = (1..=4)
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
    fn move_hint_defaults_to_hidden() {
        let menu = MenuBar::default();

        assert_eq!(menu.move_hint, MoveHint::Hidden);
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
            rendered.starts_with("move 2: ↑↓ reorder · m/esc done"),
            "expected the move hint at the start of the row, got {rendered:?}"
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
            rendered.starts_with("move: [1, 2, 4] pick a row · m/esc cancel"),
            "expected only the visible rows listed, got {rendered:?}"
        );
    }

    #[test]
    fn draw_renders_the_move_item_grayed_out_once_every_row_is_hidden() {
        let mut menu = MenuBar::default();
        for number in 1..=4 {
            menu.update(Action::ToggleComponent(number)).unwrap();
        }
        let mut terminal = Terminal::new(TestBackend::new(60, 1)).unwrap();

        terminal
            .draw(|frame| menu.draw(frame, frame.area()).unwrap())
            .unwrap();

        let buffer = terminal.backend().buffer();
        for x in [17u16, 18, 19, 20] {
            assert_eq!(
                buffer.cell((x, 0)).unwrap().fg,
                Color::DarkGray,
                "expected \"Move\" grayed out at column {x}"
            );
        }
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
        // left-aligned menu items) doesn't overlap "Move | Quit".
        let mut terminal = Terminal::new(TestBackend::new(80, 1)).unwrap();

        terminal
            .draw(|frame| menu.draw(frame, frame.area()).unwrap())
            .unwrap();

        let buffer = terminal.backend().buffer();
        let rendered: String = (0..80)
            .map(|x| buffer.cell((x, 0)).unwrap().symbol())
            .collect();
        assert!(
            rendered.starts_with("Options | Help | Move | Quit"),
            "expected the menu items, got {rendered:?}"
        );
        for x in [0u16, 10, 17, 24] {
            assert_eq!(
                buffer.cell((x, 0)).unwrap().fg,
                Color::Red,
                "expected a red key letter at column {x}"
            );
        }
    }
}
