//! [`DebugPanel`]: an optional bottom panel showing recent log lines,
//! shown only when `--debug` is on and the user toggles it visible.

use super::{numbered_title, Component, RowSize};
use crate::action::Action;
use crate::components::fps::FpsCounter;
use crate::config::Config;
use crate::logging::LogBuffer;
use color_eyre::Result;
use ratatui::layout::Rect;
use ratatui::prelude::*;
use ratatui::widgets::{Block, Paragraph};

// Enough rows for the fps/tick line plus a handful of recent log lines,
// without eating too much of the screen from the flexible Processes row
// above it.
const DEBUG_PANEL_HEIGHT: u16 = 9;

/// Shows the fps/tick readout and the in-memory log buffer in a bordered
/// panel, toggled by [`Action::ToggleDebug`].
#[derive(Default)]
pub struct DebugPanel<'a> {
    /// Set once from `Config.config.debug`; while false, `ToggleDebug` is a no-op.
    debug_enabled: bool,
    /// Whether the panel is currently shown.
    visible: bool,
    /// Handle into the shared global log buffer; read fresh on every `draw`.
    log: LogBuffer,
    /// Kept updated regardless of `visible`, so the readout is accurate the
    /// moment the panel is shown.
    fps: FpsCounter<'a>,
}

impl Component for DebugPanel<'_> {
    /// Reads `debug_enabled` from the app config, once at startup.
    fn register_config_handler(&mut self, config: Config) -> Result<()> {
        self.debug_enabled = config.config.debug;
        Ok(())
    }

    /// Flips `visible` on [`Action::ToggleDebug`] (only when `debug_enabled`),
    /// and always forwards `Tick`/`Render` to the fps counter.
    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::ToggleDebug if self.debug_enabled => self.visible = !self.visible,
            Action::Tick => {
                let _ = self.fps.update(Action::Tick);
            }
            Action::Render => {
                let _ = self.fps.update(Action::Render);
            }
            _ => {}
        }
        Ok(None)
    }

    /// Draws nothing when hidden; otherwise a bordered "Debug" block with
    /// the fps/tick readout on its first line and the buffered log lines below.
    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        if !self.visible {
            return Ok(());
        }
        let block = Block::bordered().title(numbered_title(5, "debug"));
        let inner = block.inner(area);
        frame.render_widget(block, area);

        let [fps_area, log_area] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(inner);
        frame.render_widget(self.fps.widget.clone(), fps_area);
        let lines = self.log.lines();
        // `lines()` is oldest-first; show only the tail that fits
        // `log_area`, otherwise a `Paragraph` with no scroll offset always
        // renders starting from the *oldest* line, clipping the rest.
        let visible_lines = lines.len().saturating_sub(log_area.height as usize)..lines.len();
        frame.render_widget(Paragraph::new(lines[visible_lines].join("\n")), log_area);
        Ok(())
    }

    /// Zero rows when hidden, a fixed [`DEBUG_PANEL_HEIGHT`] when shown, so
    /// the `Processes` row above can grow/shrink to fill the difference.
    fn row_size(&self) -> RowSize {
        if self.visible {
            RowSize {
                min: DEBUG_PANEL_HEIGHT,
                max: Some(DEBUG_PANEL_HEIGHT),
                percent: 0,
            }
        } else {
            RowSize {
                min: 0,
                max: Some(0),
                percent: 0,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    #[test]
    fn draw_shows_the_fps_tick_line_above_the_log_lines() {
        let mut panel = DebugPanel {
            visible: true,
            ..Default::default()
        };
        panel.update(Action::Tick).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(40, DEBUG_PANEL_HEIGHT)).unwrap();

        terminal
            .draw(|frame| panel.draw(frame, frame.area()).unwrap())
            .unwrap();

        let buffer = terminal.backend().buffer();
        let row1: String = (0..40)
            .map(|x| buffer.cell((x, 1)).unwrap().symbol())
            .collect();
        assert!(
            row1.contains("0.00 ticks/sec, 0.00 FPS"),
            "expected the fps/tick line just under the top border, got {row1:?}"
        );
    }

    #[test]
    fn draw_shows_the_most_recent_log_lines_once_the_buffer_overflows_the_area() {
        use std::io::Write;
        let mut log = LogBuffer::new(100);
        // Write more lines than `log_area` can show, numbered so the most
        // recent ones are easy to tell apart from the oldest. One
        // `write_all` call per line: `writeln!` would call `write()` once
        // per formatted piece (the custom `Write` impl treats each call as
        // its own line), splitting "line N" across several buffer entries.
        for n in 1..=12 {
            log.write_all(format!("line {n}\n").as_bytes()).unwrap();
        }
        let mut panel = DebugPanel {
            visible: true,
            log,
            ..Default::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(40, DEBUG_PANEL_HEIGHT)).unwrap();

        terminal
            .draw(|frame| panel.draw(frame, frame.area()).unwrap())
            .unwrap();

        let buffer = terminal.backend().buffer();
        // `log_area` sits inside the bordered block: global rows 2..8
        // (row 0 is the top border, row 1 is the fps/tick line, row 8 is
        // the bottom border), and columns 1..39 (0 and 39 are the side
        // borders).
        let rendered: Vec<String> = (2..DEBUG_PANEL_HEIGHT - 1)
            .map(|y| {
                (1..39)
                    .map(|x| buffer.cell((x, y)).unwrap().symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect();
        let expected: Vec<String> = (7..=12).map(|n| format!("line {n}")).collect();
        assert_eq!(
            rendered, expected,
            "expected the 6 most recent lines (7..=12), oldest first, not the oldest 6"
        );
    }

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

    #[test]
    fn row_size_collapses_to_zero_when_hidden_and_reserves_space_when_shown() {
        let hidden = DebugPanel::default();
        assert_eq!(hidden.row_size().max, Some(0));

        let shown = DebugPanel {
            visible: true,
            ..Default::default()
        };
        assert_eq!(shown.row_size().min, DEBUG_PANEL_HEIGHT);
        assert_eq!(shown.row_size().max, Some(DEBUG_PANEL_HEIGHT));
    }
}
