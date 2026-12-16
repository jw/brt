use super::Component;
use crate::action::Action;
use crate::components::fps::FpsCounter;
use color_eyre::Result;
use ratatui::prelude::*;
use ratatui::widgets::Paragraph;

/// What the footer shows instead of (to the left of) the FPS counter while
/// move mode is active, mirroring [`crate::app::App`]'s own `mode`/`moving`
/// state via the same broadcast [`Action`]s.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum MoveHint {
    #[default]
    Hidden,
    Picking,
    Moving(u8),
}

#[derive(Default)]
pub struct Footer<'a> {
    fps: FpsCounter<'a>,
    move_hint: MoveHint,
}

impl Component for Footer<'_> {
    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::Tick => {
                let _ = self.fps.update(Action::Tick);
            }
            Action::Render => {
                let _ = self.fps.update(Action::Render);
            }
            Action::EnterMoveMode => self.move_hint = MoveHint::Picking,
            Action::PickComponent(number) => self.move_hint = MoveHint::Moving(number),
            Action::ExitMoveMode => self.move_hint = MoveHint::Hidden,
            _ => {}
        }
        Ok(None)
    }
    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        if let Some(hint) = move_hint_text(self.move_hint) {
            frame.render_widget(Paragraph::new(hint), area);
        }
        let paragraph = self.fps.widget.clone().right_aligned();
        frame.render_widget(paragraph, area);

        Ok(())
    }
}

/// The left-aligned hint text for the current `MoveHint`, or `None` when hidden.
fn move_hint_text(hint: MoveHint) -> Option<String> {
    match hint {
        MoveHint::Hidden => None,
        MoveHint::Picking => Some("move: [1-4] pick a row · m/esc cancel".to_string()),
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
        let footer = Footer::default();

        assert_eq!(footer.move_hint, MoveHint::Hidden);
    }

    #[test]
    fn entering_move_mode_shows_the_picking_hint() {
        let mut footer = Footer::default();

        footer.update(Action::EnterMoveMode).unwrap();

        assert_eq!(footer.move_hint, MoveHint::Picking);
    }

    #[test]
    fn picking_a_component_shows_which_one_is_being_moved() {
        let mut footer = Footer::default();
        footer.update(Action::EnterMoveMode).unwrap();

        footer.update(Action::PickComponent(2)).unwrap();

        assert_eq!(footer.move_hint, MoveHint::Moving(2));
    }

    #[test]
    fn exiting_move_mode_hides_the_hint_again() {
        let mut footer = Footer::default();
        footer.update(Action::EnterMoveMode).unwrap();
        footer.update(Action::PickComponent(2)).unwrap();

        footer.update(Action::ExitMoveMode).unwrap();

        assert_eq!(footer.move_hint, MoveHint::Hidden);
    }

    #[test]
    fn draw_renders_the_moving_hint_text_in_the_footer_row() {
        let mut footer = Footer::default();
        footer.update(Action::EnterMoveMode).unwrap();
        footer.update(Action::PickComponent(2)).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(60, 1)).unwrap();

        terminal
            .draw(|frame| footer.draw(frame, frame.area()).unwrap())
            .unwrap();

        let rendered: String = (0..60)
            .map(|x| terminal.backend().buffer().cell((x, 0)).unwrap().symbol())
            .collect();
        assert!(
            rendered.starts_with("move 2: ↑↓ reorder · m/esc done"),
            "expected the move hint at the start of the row, got {rendered:?}"
        );
    }
}
