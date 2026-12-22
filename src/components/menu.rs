use super::{highlighted_key, Component};
use crate::action::Action;
use crate::app::no_table_visible;
use color_eyre::Result;
use ratatui::prelude::*;
use ratatui::widgets::Paragraph;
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
/// key letter in red), replaced by the move-mode hint while moving.
#[derive(Default)]
pub struct MenuBar {
    move_hint: MoveHint,
    /// Mirrors [`crate::app::App`]'s own `hidden_components`, tracked here
    /// too so the menu can gray out "Move" once [`no_table_visible`] (there's
    /// nothing left to pick up and move).
    hidden_components: HashSet<u8>,
}

impl Component for MenuBar {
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
            _ => {}
        }
        Ok(None)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let line = match move_hint_text(self.move_hint, &self.hidden_components) {
            Some(hint) => Line::raw(hint),
            None => menu_line(no_table_visible(&self.hidden_components)),
        };
        frame.render_widget(Paragraph::new(line), area);

        Ok(())
    }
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
    fn draw_renders_the_menu_items_with_their_key_letters_in_red() {
        let mut menu = MenuBar::default();
        let mut terminal = Terminal::new(TestBackend::new(60, 1)).unwrap();

        terminal
            .draw(|frame| menu.draw(frame, frame.area()).unwrap())
            .unwrap();

        let buffer = terminal.backend().buffer();
        let rendered: String = (0..60)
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
