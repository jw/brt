//! [`Header`]: the top status bar — app name+version (left), clock
//! (center), battery and update-interval controls (right).

use super::Component;
use crate::action::Action;
use crate::components::battery::BatteryComponent;
use chrono::{DateTime, Local};
use color_eyre::Result;
use ratatui::text::ToSpan;
use ratatui::{prelude::*, widgets::*};

/// Renders the top status bar.
#[derive(Default)]
pub struct Header<'a> {
    /// Refreshed on [`Action::Render`], not every tick, so it only recomputes as often as it's drawn.
    time: DateTime<Local>,
    /// Nested rather than duplicated: delegates battery formatting to [`BatteryComponent`].
    battery: BatteryComponent<'a>,
    /// The current data-refresh interval, for display; set from [`Action::UpdateIntervalChanged`].
    update_interval_ms: u64,
}

/// Appends the "- {ms}ms +" update-interval block after the battery
/// block, so both render as one right-aligned group.
fn right_block<'a>(battery_line: &Line<'a>, update_interval_ms: u64) -> Line<'a> {
    let mut spans = battery_line.spans.clone();
    spans.push(Span::raw(format!("  - {update_interval_ms}ms + ")));
    Line::from(spans)
}

impl Component for Header<'_> {
    /// Forwards `Update` to the nested battery, stores the latest
    /// `UpdateIntervalChanged`, and refreshes `time` on `Render`.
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
    /// Splits the bar into 40%/20%/40% columns: version, clock, battery+interval.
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
