use super::graph::block_bar;
use super::Component;
use crate::action::Action;
use battery::units::power::watt;
use battery::units::ratio::percent;
use battery::units::time::second;
use battery::{Battery, State};
use color_eyre::Result;
use ratatui::layout::Rect;
use ratatui::prelude::*;
use ratatui::widgets::Paragraph;
use tracing::{error, warn};

#[derive(Debug, Default)]
pub struct BatteryComponent<'a> {
    pub line: Line<'a>,
    refresh_attempts: u32,
    // Cached across updates: battery::Manager::new() opens OS battery
    // enumeration (sysfs/udev); recreating it every update was needless
    // overhead.
    manager: Option<battery::Manager>,
}

static BATTERY_STATE_SYMBOL_UNKNOWN: &str = "?";
static BATTERY_STATE_SYMBOL: &[(State, &str)] = &[
    (State::Charging, "▲"),
    (State::Discharging, "▼"),
    (State::Full, "●"),
    (State::Empty, "○"),
    (State::Unknown, BATTERY_STATE_SYMBOL_UNKNOWN),
];

fn get_state_symbol(s: State) -> String {
    if let Some((_, symbol)) = BATTERY_STATE_SYMBOL.iter().find(|(state, _)| s == *state) {
        return symbol.to_string();
    };
    BATTERY_STATE_SYMBOL_UNKNOWN.to_string()
}

fn line<'a>(battery: Battery) -> Line<'a> {
    let percentage = battery.state_of_charge().get::<percent>();
    let bat = Span::raw(format!(
        "BAT{} {}% ",
        get_state_symbol(battery.state()),
        percentage
    ));
    let mut parts = vec![bat];

    let mut bar = block_bar(percentage as f64, 10, false);
    parts.append(&mut bar);

    if let Some(time_to_empty) = battery.time_to_empty() {
        let seconds_to_empty = time_to_empty.get::<second>() as i64;
        let (hours, minutes) = seconds_to_hours_minutes(seconds_to_empty);
        let time_to_empty = Span::raw(format!(" {hours:02}:{minutes:02}"));
        parts.push(time_to_empty);
    }

    if let Some(time_to_full) = battery.time_to_full() {
        let seconds_to_full = time_to_full.get::<second>() as i64;
        let (hours, minutes) = seconds_to_hours_minutes(seconds_to_full);
        let time_to_full = Span::raw(format!(" {hours:02}:{minutes:02}"));
        parts.push(time_to_full);
    }

    let energy_rate = Span::raw(format!(" {:.2}W", battery.energy_rate().get::<watt>()));
    parts.push(energy_rate);
    Line::from(parts)
}

fn seconds_to_hours_minutes(seconds: i64) -> (i64, i64) {
    let hours = seconds / 3600;
    let remaining_seconds = seconds % 3600;
    let minutes = remaining_seconds / 60;
    (hours, minutes)
}

impl Component for BatteryComponent<'_> {
    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::Update(_) => {
                self.refresh_attempts += 1;
                if self.manager.is_none() {
                    self.manager = Some(battery::Manager::new()?);
                }
                let manager = self.manager.as_ref().unwrap();
                let battery = match manager.batteries()?.next() {
                    Some(Ok(battery)) => battery,
                    Some(Err(_)) => {
                        error!("Unable to access battery information");
                        self.line = Line::default();
                        return Ok(None);
                    }
                    None => {
                        warn!("Unable to find any batteries");
                        self.line = Line::default();
                        return Ok(None);
                    }
                };
                self.line = line(battery);
            }
            Action::Render => {
                // add any logic here that should run on every render
            }
            _ => {}
        }
        Ok(None)
    }
    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        frame.render_widget(Paragraph::new(self.line.clone()), area);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refreshes_on_update_rather_than_on_render() {
        let mut battery = BatteryComponent::default();

        battery.update(Action::Render).unwrap();
        assert_eq!(
            battery.refresh_attempts, 0,
            "Render should not query battery hardware"
        );

        battery.update(Action::Update(0)).unwrap();
        assert_eq!(
            battery.refresh_attempts, 1,
            "Update should query battery hardware"
        );
    }

    #[test]
    fn battery_manager_is_reused_across_updates_instead_of_recreated() {
        let mut battery = BatteryComponent::default();

        battery.update(Action::Update(0)).unwrap();
        assert!(
            battery.manager.is_some(),
            "first update should create a manager"
        );

        battery.update(Action::Update(0)).unwrap();
        assert_eq!(
            battery.refresh_attempts, 2,
            "later updates should keep refreshing using the cached manager"
        );
    }
}
