use super::Component;
use crate::action::Action;
use crate::config::Config;
use crate::logging::LogBuffer;
use color_eyre::Result;
use ratatui::layout::Rect;
use ratatui::prelude::*;
use ratatui::widgets::{Block, Paragraph};

/// A centered sub-rect covering `percent_x`/`percent_y` of `area`, the
/// standard ratatui popup recipe.
fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let [_, vertical, _] = Layout::vertical([
        Constraint::Percentage((100 - percent_y) / 2),
        Constraint::Percentage(percent_y),
        Constraint::Percentage((100 - percent_y) / 2),
    ])
    .areas(area);
    let [_, horizontal, _] = Layout::horizontal([
        Constraint::Percentage((100 - percent_x) / 2),
        Constraint::Percentage(percent_x),
        Constraint::Percentage((100 - percent_x) / 2),
    ])
    .areas(vertical);
    horizontal
}

#[derive(Default)]
pub struct DebugPanel {
    debug_enabled: bool,
    visible: bool,
    log: LogBuffer,
}

impl Component for DebugPanel {
    fn register_config_handler(&mut self, config: Config) -> Result<()> {
        self.debug_enabled = config.config.debug;
        Ok(())
    }

    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        if action == Action::ToggleDebug && self.debug_enabled {
            self.visible = !self.visible;
        }
        Ok(None)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        if !self.visible {
            return Ok(());
        }
        let area = centered_rect(70, 60, area);
        let block = Block::bordered().title("Debug");
        let paragraph = Paragraph::new(self.log.lines().join("\n")).block(block);
        frame.render_widget(paragraph, area);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toggle_does_nothing_when_debug_is_disabled() {
        let mut panel = DebugPanel::default();

        panel.update(Action::ToggleDebug).unwrap();

        assert!(
            !panel.visible,
            "the panel must stay hidden when config.debug is false"
        );
    }

    #[test]
    fn toggle_shows_and_hides_the_panel_when_debug_is_enabled() {
        let mut panel = DebugPanel {
            debug_enabled: true,
            ..Default::default()
        };

        panel.update(Action::ToggleDebug).unwrap();
        assert!(panel.visible, "first toggle should show the panel");

        panel.update(Action::ToggleDebug).unwrap();
        assert!(!panel.visible, "second toggle should hide it again");
    }

    #[test]
    fn other_actions_do_not_toggle_the_panel() {
        let mut panel = DebugPanel {
            debug_enabled: true,
            ..Default::default()
        };

        panel.update(Action::Tick).unwrap();

        assert!(!panel.visible);
    }
}
