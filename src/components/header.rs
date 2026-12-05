use super::Component;
use crate::action::Action;
use crate::components::battery::BatteryComponent;
use chrono::{DateTime, Local};
use color_eyre::Result;
use ratatui::text::ToSpan;
use ratatui::{prelude::*, widgets::*};

#[derive(Default)]
pub struct Header<'a> {
    time: DateTime<Local>,
    battery: BatteryComponent<'a>,
    _interval: u32,
    update_interval_ms: u64,
}

// Appends the "- {ms}ms +" update-interval block after the battery
// block, so both render as one right-aligned group.
fn right_block<'a>(battery_line: &Line<'a>, update_interval_ms: u64) -> Line<'a> {
    let mut spans = battery_line.spans.clone();
    spans.push(Span::raw(format!("  - {update_interval_ms}ms + ")));
    Line::from(spans)
}

impl Component for Header<'_> {
    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::Update(since) => {
                let _ = self.battery.update(Action::Update(since));
            }
            Action::UpdateIntervalChanged(ms) => {
                self.update_interval_ms = ms;
            }
            Action::Render => {
                self.time = Local::now();
            }
            _ => {}
        }
        Ok(None)
    }
    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let [left, center, right] = Layout::horizontal(vec![
            Constraint::Percentage(40),
            Constraint::Percentage(20),
            Constraint::Percentage(40),
        ])
        .areas(area);

        let binding = format!("brt {}", env!("CARGO_PKG_VERSION"));
        let paragraph = Paragraph::new(binding.to_span()).left_aligned();
        frame.render_widget(paragraph, left);

        let binding = self.time.format("%H:%M:%S%.3f");
        let paragraph = Paragraph::new(binding.to_span()).centered();
        frame.render_widget(paragraph, center);

        let line = right_block(&self.battery.line, self.update_interval_ms);
        let paragraph = Paragraph::new(line).right_aligned();
        frame.render_widget(paragraph, right);

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_interval_changed_is_stored_for_display() {
        let mut header = Header::default();

        header.update(Action::UpdateIntervalChanged(300)).unwrap();

        assert_eq!(header.update_interval_ms, 300);
    }

    #[test]
    fn right_block_appends_the_update_interval_after_the_battery_text() {
        let battery_line = Line::from("BAT● 100% 0.00W");

        let line = right_block(&battery_line, 1000);

        assert_eq!(
            line.spans
                .iter()
                .map(|s| s.content.as_ref())
                .collect::<String>(),
            "BAT● 100% 0.00W  - 1000ms + "
        );
    }
}
