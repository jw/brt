//! [`AboutComponent`]: a bordered panel showing the brt logo and version,
//! shown in place of the table when every movable row is hidden (see
//! [`crate::app`]'s `no_table_visible`), so hiding everything doesn't just
//! leave a dead gap on screen.

use super::Component;
use color_eyre::Result;
use ratatui::layout::Rect;
use ratatui::prelude::*;
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};

/// The braille-art brt logo, baked into the binary the same way
/// `config.rs`'s `CONFIG` is, so it's there even when installed from the
/// crates.io tarball (no `.git`, but this file ships as a tracked asset).
const LOGO: &str = include_str!("../../docs/logo/brt-8.txt");

/// Bordered panel showing the brt logo and version in place of the table
/// once every movable row is hidden.
#[derive(Default)]
pub struct AboutComponent;

impl Component for AboutComponent {
    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let block = Block::default()
            .title_top(Line::raw("about"))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::White))
            .border_type(BorderType::Rounded);
        let inner = block.inner(area);
        frame.render_widget(block, area);

        let lines: Vec<Line> = LOGO
            .lines()
            .chain(["", &format!("brt {}", env!("CARGO_PKG_VERSION"))])
            .map(|line| Line::raw(line.to_string()).alignment(Alignment::Center))
            .collect();
        let content_height = lines.len() as u16;

        let [_, content_area, _] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length(content_height),
            Constraint::Fill(1),
        ])
        .areas(inner);
        frame.render_widget(Paragraph::new(lines), content_area);

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn row_text(terminal: &Terminal<TestBackend>, y: u16, width: u16) -> String {
        (0..width)
            .map(|x| terminal.backend().buffer().cell((x, y)).unwrap().symbol())
            .collect()
    }

    #[test]
    fn draw_renders_a_rounded_box_titled_about() {
        let mut about = AboutComponent;
        let mut terminal = Terminal::new(TestBackend::new(21, 12)).unwrap();

        terminal
            .draw(|frame| about.draw(frame, frame.area()).unwrap())
            .unwrap();

        let top_row = row_text(&terminal, 0, 21);
        assert!(
            top_row.starts_with("╭about"),
            "expected a rounded top-left corner followed by the \"about\" title, got {top_row:?}"
        );
    }

    #[test]
    fn draw_centers_the_logos_first_line_horizontally() {
        let mut about = AboutComponent;
        let mut terminal = Terminal::new(TestBackend::new(21, 12)).unwrap();

        terminal
            .draw(|frame| about.draw(frame, frame.area()).unwrap())
            .unwrap();

        let logo_first_line = LOGO.lines().next().unwrap();
        let row = row_text(&terminal, 1, 21);
        assert!(
            row.contains(logo_first_line),
            "expected the logo's first line centered on row 1, got {row:?}"
        );
    }

    #[test]
    fn draw_centers_the_version_line_below_the_logo() {
        let mut about = AboutComponent;
        let mut terminal = Terminal::new(TestBackend::new(21, 12)).unwrap();

        terminal
            .draw(|frame| about.draw(frame, frame.area()).unwrap())
            .unwrap();

        let expected = format!("brt {}", env!("CARGO_PKG_VERSION"));
        let version_row = LOGO.lines().count() as u16 + 1 + 1;
        let row = row_text(&terminal, version_row, 21);
        assert!(
            row.contains(&expected),
            "expected {expected:?} centered on row {version_row}, got {row:?}"
        );
    }

    #[test]
    fn draw_does_not_panic_in_a_tiny_buffer() {
        let mut about = AboutComponent;
        let mut terminal = Terminal::new(TestBackend::new(3, 3)).unwrap();

        terminal
            .draw(|frame| about.draw(frame, frame.area()).unwrap())
            .unwrap();
    }
}
