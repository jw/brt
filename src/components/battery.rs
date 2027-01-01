//! [`BatteryComponent`]: a one-line "BAT▲ 87% [███████···] 01:23 12.34W"
//! status widget, refreshed from OS battery info on each [`Action::Update`].

use super::graph::block_bar;
use super::Component;
use crate::action::Action;
use crate::config::{Config, Theme};
use battery::units::power::watt;
use battery::units::ratio::percent;
use battery::units::time::second;
use battery::State;
use color_eyre::Result;
use ratatui::layout::Rect;
use ratatui::prelude::*;
use ratatui::widgets::Paragraph;
use tracing::{debug, error};

/// Abstracts opening and reading the OS battery subsystem, so
/// [`BatteryComponent::update`]'s failure paths (and the happy path's call
/// cadence) are exercisable with a fake in tests, without touching real
/// battery hardware — `battery`'s own `Manager`/`Batteries` have no public
/// test constructors, so nothing further down can be faked instead.
trait BatterySource {
    /// The first battery's current reading, decomposed into the plain
    /// values [`line()`] needs (rather than `battery::Battery` itself,
    /// which — like `Manager`/`Batteries` — has no public test
    /// constructor either). `Ok(None)` means the OS reports no batteries
    /// at all; `Err` collapses every other failure (opening the
    /// subsystem, enumerating it, or reading the first entry) into one
    /// message, since `update` handles all of them identically.
    fn first_battery(&mut self) -> Result<Option<BatteryReading>, String>;
}

/// The plain values [`line()`] formats, read off one `battery::Battery`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct BatteryReading {
    percentage: f32,
    state: State,
    seconds_to_empty: Option<i64>,
    seconds_to_full: Option<i64>,
    watts: f32,
}

/// Reads through the real OS battery subsystem via `battery::Manager`,
/// opened lazily on first use and cached afterwards (opening it is real
/// OS enumeration work, not something to redo every tick).
#[derive(Default)]
struct RealBatterySource {
    manager: Option<battery::Manager>,
}

impl BatterySource for RealBatterySource {
    fn first_battery(&mut self) -> Result<Option<BatteryReading>, String> {
        if self.manager.is_none() {
            self.manager = Some(
                battery::Manager::new()
                    .map_err(|err| format!("Failed to open the battery manager: {err:?}"))?,
            );
        }
        let manager = self.manager.as_ref().unwrap();
        let mut batteries = manager
            .batteries()
            .map_err(|err| format!("Failed to list batteries: {err:?}"))?;
        match batteries.next() {
            Some(Ok(battery)) => Ok(Some(BatteryReading {
                percentage: battery.state_of_charge().get::<percent>(),
                state: battery.state(),
                seconds_to_empty: battery.time_to_empty().map(|t| t.get::<second>() as i64),
                seconds_to_full: battery.time_to_full().map(|t| t.get::<second>() as i64),
                watts: battery.energy_rate().get::<watt>(),
            })),
            Some(Err(_)) => Err("Unable to access battery information".to_string()),
            None => Ok(None),
        }
    }
}

/// Renders the first battery the OS reports as a single status line.
pub struct BatteryComponent<'a> {
    /// The pre-rendered status line; rebuilt on [`Action::Update`], drawn as-is on [`Action::Render`].
    pub line: Line<'a>,
    /// Counts calls to `update`; only read by tests, to check refreshing happens on `Update`, not `Render`.
    refresh_attempts: u32,
    source: Box<dyn BatterySource>,
    /// The bar meter's gradient/empty colors; [`Theme::default()`] until
    /// `register_config_handler` runs. `pub` so `menu.rs`'s test can
    /// check `register_config_handler` forwards to this nested component,
    /// the same way `line` above is `pub` for `right_title`/its own test.
    pub theme: Theme,
}

impl Default for BatteryComponent<'_> {
    fn default() -> Self {
        Self {
            line: Line::default(),
            refresh_attempts: 0,
            source: Box::new(RealBatterySource::default()),
            theme: Theme::default(),
        }
    }
}

static BATTERY_STATE_SYMBOL_UNKNOWN: &str = "?";
static BATTERY_STATE_SYMBOL: &[(State, &str)] = &[
    (State::Charging, "▲"),
    (State::Discharging, "▼"),
    (State::Full, "●"),
    (State::Empty, "○"),
    (State::Unknown, BATTERY_STATE_SYMBOL_UNKNOWN),
];

/// Maps a battery charge state to its display symbol (`?` if unrecognized).
fn get_state_symbol(s: State) -> String {
    if let Some((_, symbol)) = BATTERY_STATE_SYMBOL.iter().find(|(state, _)| s == *state) {
        return symbol.to_string();
    };
    BATTERY_STATE_SYMBOL_UNKNOWN.to_string()
}

/// Formats a [`BatteryReading`] as: state symbol + percentage, a 10-block
/// bar, optional `HH:MM` time-to-empty/time-to-full, then the power draw
/// in watts.
fn line<'a>(reading: BatteryReading, theme: &Theme) -> Line<'a> {
    let bat = Span::raw(format!(
        "BAT{} {}% ",
        get_state_symbol(reading.state),
        reading.percentage
    ));
    let mut parts = vec![bat];

    let mut bar = block_bar(reading.percentage as f64, 10, false, theme);
    parts.append(&mut bar);

    if let Some(seconds_to_empty) = reading.seconds_to_empty {
        let (hours, minutes) = seconds_to_hours_minutes(seconds_to_empty);
        parts.push(Span::raw(format!(" {hours:02}:{minutes:02}")));
    }

    if let Some(seconds_to_full) = reading.seconds_to_full {
        let (hours, minutes) = seconds_to_hours_minutes(seconds_to_full);
        parts.push(Span::raw(format!(" {hours:02}:{minutes:02}")));
    }

    parts.push(Span::raw(format!(" {:.2}W", reading.watts)));
    Line::from(parts)
}

/// Converts a duration in seconds to whole (hours, minutes), truncating leftover seconds.
fn seconds_to_hours_minutes(seconds: i64) -> (i64, i64) {
    let hours = seconds / 3600;
    let remaining_seconds = seconds % 3600;
    let minutes = remaining_seconds / 60;
    (hours, minutes)
}

impl Component for BatteryComponent<'_> {
    /// Reads the theme's gradient/empty colors for this panel's bar meter.
    fn register_config_handler(&mut self, config: Config) -> Result<()> {
        self.theme = config.theme;
        Ok(())
    }
    /// On [`Action::Update`], re-reads the first OS-reported battery and
    /// rebuilds `self.line`; logs and clears the line if no battery is
    /// readable. Other actions, including `Render`, are no-ops since the
    /// line was already built.
    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::Update(_) => {
                self.refresh_attempts += 1;
                match self.source.first_battery() {
                    Ok(Some(reading)) => self.line = line(reading, &self.theme),
                    Ok(None) => {
                        debug!("Unable to find any batteries");
                        self.line = Line::default();
                    }
                    Err(message) => {
                        error!("{message}");
                        self.line = Line::default();
                    }
                }
            }
            Action::Render => {
                // add any logic here that should run on every render
            }
            _ => {}
        }
        Ok(None)
    }
    /// Paints the cached `self.line`; no computation happens here.
    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        frame.render_widget(Paragraph::new(self.line.clone()), area);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    /// A fake [`BatterySource`] that only ever reports "no battery" or an
    /// error — the two outcomes testable without a real `battery::Battery`
    /// (which, like `Manager`/`Batteries`, has no public test
    /// constructor). The happy path is covered separately: [`line`] takes
    /// plain values, not a `Battery`, so it's tested directly.
    enum FakeBatterySource {
        NoBattery,
        Error(&'static str),
    }

    impl BatterySource for FakeBatterySource {
        fn first_battery(&mut self) -> Result<Option<BatteryReading>, String> {
            match self {
                FakeBatterySource::NoBattery => Ok(None),
                FakeBatterySource::Error(message) => Err(message.to_string()),
            }
        }
    }

    fn with_source(source: FakeBatterySource) -> BatteryComponent<'static> {
        BatteryComponent {
            source: Box::new(source),
            ..Default::default()
        }
    }

    fn reading(state: State) -> BatteryReading {
        BatteryReading {
            percentage: 42.0,
            state,
            seconds_to_empty: None,
            seconds_to_full: None,
            watts: 1.5,
        }
    }

    #[test]
    fn get_state_symbol_maps_each_known_state() {
        assert_eq!(get_state_symbol(State::Charging), "▲");
        assert_eq!(get_state_symbol(State::Discharging), "▼");
        assert_eq!(get_state_symbol(State::Full), "●");
        assert_eq!(get_state_symbol(State::Empty), "○");
    }

    #[test]
    fn get_state_symbol_falls_back_to_a_question_mark_for_unknown_state() {
        assert_eq!(get_state_symbol(State::Unknown), "?");
    }

    #[test]
    fn seconds_to_hours_minutes_splits_a_duration() {
        assert_eq!(seconds_to_hours_minutes(3 * 3600 + 25 * 60 + 59), (3, 25));
    }

    #[test]
    fn seconds_to_hours_minutes_of_zero_is_zero_and_zero() {
        assert_eq!(seconds_to_hours_minutes(0), (0, 0));
    }

    #[test]
    fn line_starts_with_the_state_symbol_and_percentage() {
        let rendered = line(reading(State::Discharging), &Theme::default());

        let text: String = rendered.spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text.starts_with("BAT▼ 42%"),
            "expected the discharging symbol and percentage up front, got {text:?}"
        );
    }

    #[test]
    fn line_includes_the_watts_at_the_end() {
        let rendered = line(reading(State::Charging), &Theme::default());

        let text: String = rendered.spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text.ends_with(" 1.50W"),
            "expected the watts reading at the end, got {text:?}"
        );
    }

    #[test]
    fn line_includes_time_to_empty_when_present() {
        let rendered = line(
            BatteryReading {
                seconds_to_empty: Some(3 * 3600 + 5 * 60),
                ..reading(State::Discharging)
            },
            &Theme::default(),
        );

        let text: String = rendered.spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text.contains(" 03:05"),
            "expected the HH:MM time-to-empty, got {text:?}"
        );
    }

    #[test]
    fn line_includes_time_to_full_when_present() {
        let rendered = line(
            BatteryReading {
                seconds_to_full: Some(2 * 3600 + 10 * 60),
                ..reading(State::Charging)
            },
            &Theme::default(),
        );

        let text: String = rendered.spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text.contains(" 02:10"),
            "expected the HH:MM time-to-full, got {text:?}"
        );
    }

    #[test]
    fn line_omits_time_fields_when_absent() {
        let rendered = line(reading(State::Full), &Theme::default());

        let text: String = rendered.spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            !text.contains(':'),
            "expected no HH:MM field without a time-to-empty/full, got {text:?}"
        );
    }

    #[test]
    fn refreshes_on_update_rather_than_on_render() {
        let mut battery = with_source(FakeBatterySource::NoBattery);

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
    fn update_queries_the_source_exactly_once_per_update_tick() {
        let mut battery = with_source(FakeBatterySource::NoBattery);

        battery.update(Action::Update(0)).unwrap();
        battery.update(Action::Update(0)).unwrap();

        assert_eq!(battery.refresh_attempts, 2);
    }

    #[test]
    fn no_battery_found_clears_the_line_instead_of_leaving_stale_content() {
        let mut battery = with_source(FakeBatterySource::NoBattery);
        battery.line = Line::from("stale");

        battery.update(Action::Update(0)).unwrap();

        assert_eq!(battery.line, Line::default());
    }

    #[test]
    fn no_battery_found_does_not_log_at_the_default_info_level() {
        let mut battery = with_source(FakeBatterySource::NoBattery);
        let log = crate::logging::LogBuffer::new(50);
        let subscriber = tracing_subscriber::fmt()
            .with_writer(log.clone())
            .with_max_level(tracing::Level::INFO)
            .with_ansi(false)
            .finish();

        tracing::subscriber::with_default(subscriber, || {
            battery.update(Action::Update(0)).unwrap();
        });

        assert!(
            log.lines().is_empty(),
            "a battery-less machine shouldn't log at the default INFO level every tick, got {:?}",
            log.lines()
        );
    }

    #[test]
    fn a_source_error_clears_the_line_instead_of_stopping_the_app() {
        let mut battery = with_source(FakeBatterySource::Error("boom"));
        battery.line = Line::from("stale");

        let result = battery.update(Action::Update(0)).unwrap();

        assert_eq!(result, None, "the error is logged, not propagated");
        assert_eq!(battery.line, Line::default());
    }

    fn row_text(terminal: &Terminal<TestBackend>, width: u16) -> String {
        (0..width)
            .map(|x| terminal.backend().buffer().cell((x, 0)).unwrap().symbol())
            .collect()
    }

    #[test]
    fn draw_paints_the_cached_line_without_recomputing_it() {
        let mut battery = with_source(FakeBatterySource::NoBattery);
        battery.line = Line::from("BAT▲ 87% hello");
        let mut terminal = Terminal::new(TestBackend::new(20, 1)).unwrap();

        terminal
            .draw(|frame| battery.draw(frame, frame.area()).unwrap())
            .unwrap();

        let rendered = row_text(&terminal, 20);
        assert!(
            rendered.starts_with("BAT▲ 87% hello"),
            "expected the cached line painted as-is, got {rendered:?}"
        );
    }
}
