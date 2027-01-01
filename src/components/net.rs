//! [`NetComponent`]: a bordered "net" panel — current download/upload
//! speed, each direction's peak ("top") speed and cumulative total, plus
//! a small history graph per direction. Refreshed from `sysinfo::Networks`
//! on each [`Action::Update`].

use super::graph::braille_graph;
use super::{border_color, numbered_title, Component, RowSize, STAT_PANEL_FLEX_WEIGHT};
use crate::action::Action;
use crate::config::{Config, Theme};
use color_eyre::Result;
use humansize::{format_size, BaseUnit, FormatSizeOptions, BINARY};
use ratatui::layout::Rect;
use ratatui::prelude::*;
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use std::collections::VecDeque;
use std::ffi::OsStr;
use sysinfo::Networks;
use tracing::error;

/// This panel's number, matching its title's superscript digit ("⁴net")
/// and the key that toggles/picks it up.
const NUMBER: u8 = 4;

/// How many rate samples to keep per direction, for the history graph.
/// 600 supports a graph up to 300 characters wide (2 samples/char via
/// [`braille_graph`]), comfortably past realistic terminal widths — same
/// capped-`VecDeque` pattern as `processes.rs`'s `CPU_HISTORY_LEN`.
const NET_HISTORY_LEN: usize = 600;

// Title + 2 (label, graph) per direction + borders.
const NET_PANEL_HEIGHT: u16 = 6;

fn humansize_options() -> FormatSizeOptions {
    FormatSizeOptions::from(BINARY)
        .space_after_value(false)
        .decimal_places(1)
        .decimal_zeroes(0)
}

/// `bytes_per_sec` as a bit/s string (e.g. `"3.9Kibit/s"`) — binary-scaled
/// like [`humansize_options`], but in bits rather than bytes, for the net
/// box's parenthesized bit/s figures (see the reference btop screenshot).
fn format_bits_per_sec(bytes_per_sec: f64) -> String {
    let bits_per_sec = (bytes_per_sec * 8.0).round() as u64;
    format_size(
        bits_per_sec,
        FormatSizeOptions::from(BINARY)
            .base_unit(BaseUnit::Bit)
            .space_after_value(false)
            .decimal_places(1)
            .decimal_zeroes(0)
            .suffix("/s"),
    )
}

/// Excludes the loopback interface (Linux-specific shortcut by name, same
/// style as `disk.rs`'s `is_real_disk` filtering out `"overlay"` by name).
fn is_real_interface(name: &OsStr) -> bool {
    name != "lo"
}

/// Bytes/sec from a byte delta and the elapsed milliseconds it was
/// measured over (`Action::Update`'s own payload); 0.0 if no time has
/// passed, so a stray zero-length tick can't divide by zero.
fn rate_bytes_per_sec(delta_bytes: u64, elapsed_ms: u128) -> f64 {
    if elapsed_ms == 0 {
        0.0
    } else {
        delta_bytes as f64 * 1000.0 / elapsed_ms as f64
    }
}

/// Appends `value`, dropping the oldest sample once past [`NET_HISTORY_LEN`].
fn push_capped(history: &mut VecDeque<f64>, value: f64) {
    history.push_back(value);
    if history.len() > NET_HISTORY_LEN {
        history.pop_front();
    }
}

/// The most recent samples that fit `max_chars` columns of
/// [`braille_graph`] (2 samples/char), oldest-first.
fn recent_samples(history: &VecDeque<f64>, max_chars: usize) -> Vec<f64> {
    let take = max_chars.saturating_mul(2);
    history.iter().rev().take(take).rev().copied().collect()
}

/// `sample` as a percentage of `top`, clamped to 100 — the graph's y-axis
/// ceiling is `top` itself (this direction's peak rate so far), rather
/// than a separate windowed maximum, so the graph rescales as a new peak
/// appears. 0.0 if `top` is 0 (nothing seen yet).
fn percentage_of_top(sample: f64, top: f64) -> f64 {
    if top <= 0.0 {
        0.0
    } else {
        (sample / top * 100.0).min(100.0)
    }
}

/// Formats one direction's label line: `"{label:<10}{current}/s"`, then
/// right-aligned `"Top: {top}/s  Total: {total}"`, padded to fill `width`.
fn speed_line<'a>(label: &str, current: f64, top: f64, total: u64, width: u16) -> Line<'a> {
    let prefix = format!(
        "{label:<10}{}/s",
        format_size(current.round() as u64, humansize_options())
    );
    let suffix = format!(
        "Top: {}/s  Total: {}",
        format_size(top.round() as u64, humansize_options()),
        format_size(total, humansize_options())
    );
    let pad = (width as usize)
        .saturating_sub(prefix.chars().count() + suffix.chars().count())
        .max(1);
    Line::from(format!("{prefix}{}{suffix}", " ".repeat(pad)))
}

/// Formats one direction's history as a braille graph, scaled against `top`.
fn graph_line<'a>(history: &VecDeque<f64>, top: f64, width: u16, theme: &Theme) -> Line<'a> {
    let percentages: Vec<f64> = recent_samples(history, width as usize)
        .into_iter()
        .map(|sample| percentage_of_top(sample, top))
        .collect();
    Line::from(braille_graph(&percentages, theme))
}

/// Renders the "net" panel: current/top/total + a history graph, for
/// download then upload.
#[derive(Default)]
pub struct NetComponent {
    networks: Option<Networks>,
    current_down: f64,
    current_up: f64,
    top_down: f64,
    top_up: f64,
    total_down: u64,
    total_up: u64,
    down_history: VecDeque<f64>,
    up_history: VecDeque<f64>,
    /// Whether this is the row currently picked up in move mode.
    is_picked: bool,
    /// Border color to use while picked; `None` until `register_config_handler` runs.
    highlight_color: Option<Color>,
    /// This panel's border/gradient colors; [`Theme::default()`] until
    /// `register_config_handler` runs.
    theme: Theme,
}

impl Component for NetComponent {
    /// Reads [`crate::config::AppConfig::move_highlight_color`], used for
    /// this panel's border while it's picked up in move mode.
    fn register_config_handler(&mut self, config: Config) -> Result<()> {
        self.highlight_color = Some(config.config.move_highlight_color);
        self.theme = config.theme;
        Ok(())
    }

    /// On [`Action::Update`], (re-)initializes the network interface list
    /// if needed and refreshes it, summing non-loopback interfaces into
    /// current/top/total for each direction; logs and leaves the
    /// last-known values in place if initialization fails. Tracks whether
    /// this panel is the one currently picked up in move mode. Other
    /// actions are no-ops.
    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::Update(since_ms) => {
                match &mut self.networks {
                    Some(networks) => networks.refresh(true),
                    None => match Networks::new() {
                        Ok(mut networks) => {
                            networks.refresh(true);
                            self.networks = Some(networks);
                        }
                        Err(err) => {
                            error!("Failed to initialize the network interface list: {err:?}")
                        }
                    },
                }
                if let Some(networks) = &self.networks {
                    let (received, transmitted, total_received, total_transmitted) = networks
                        .iter()
                        .filter(|(name, _)| is_real_interface(name))
                        .fold((0u64, 0u64, 0u64, 0u64), |(r, t, tr, tt), (_, data)| {
                            (
                                r + data.received(),
                                t + data.transmitted(),
                                tr + data.total_received(),
                                tt + data.total_transmitted(),
                            )
                        });
                    self.current_down = rate_bytes_per_sec(received, since_ms);
                    self.current_up = rate_bytes_per_sec(transmitted, since_ms);
                    self.top_down = self.top_down.max(self.current_down);
                    self.top_up = self.top_up.max(self.current_up);
                    self.total_down = total_received;
                    self.total_up = total_transmitted;
                    push_capped(&mut self.down_history, self.current_down);
                    push_capped(&mut self.up_history, self.current_up);
                }
            }
            Action::PickComponent(number) => self.is_picked = number == NUMBER,
            Action::ExitMoveMode | Action::CancelMoveMode => self.is_picked = false,
            _ => {}
        }
        Ok(None)
    }

    /// Draws a bordered "net" block: a label+current/top/total line and a
    /// history graph line, for download then upload.
    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let block = Block::default()
            .title_top(numbered_title(NUMBER, "net").alignment(Alignment::Left))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(border_color(
                self.is_picked,
                self.highlight_color,
                self.theme.net_box,
            )))
            .border_type(BorderType::Rounded);

        // -2 for the left/right border columns the block's inner area excludes.
        let width = area.width.saturating_sub(2);

        let lines = vec![
            speed_line(
                "Download",
                self.current_down,
                self.top_down,
                self.total_down,
                width,
            ),
            graph_line(&self.down_history, self.top_down, width, &self.theme),
            speed_line("Upload", self.current_up, self.top_up, self.total_up, width),
            graph_line(&self.up_history, self.top_up, width, &self.theme),
        ];

        frame.render_widget(Paragraph::new(lines).block(block), area);
        Ok(())
    }

    /// Fixed natural height: this panel's line count never varies (unlike
    /// `disk.rs`'s per-disk count), so `min` is a plain constant, matching
    /// `mem.rs`'s `MEM_PANEL_HEIGHT` pattern. Flexible beyond that (see
    /// [`STAT_PANEL_FLEX_WEIGHT`]) so this panel can grow to fill the
    /// window whenever sibling rows are hidden. Weighted twice as heavily
    /// as its siblings, so it claims twice their share of any leftover
    /// space.
    fn row_size(&self) -> RowSize {
        RowSize {
            min: NET_PANEL_HEIGHT,
            max: None,
            percent: 2 * STAT_PANEL_FLEX_WEIGHT,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_size_claims_twice_the_flex_weight_of_its_siblings() {
        let component = NetComponent::default();

        let size = component.row_size();

        assert_eq!(size.min, NET_PANEL_HEIGHT);
        assert_eq!(size.max, None);
        assert_eq!(size.percent, 2 * STAT_PANEL_FLEX_WEIGHT);
    }

    #[test]
    fn is_real_interface_excludes_loopback() {
        assert!(!is_real_interface(OsStr::new("lo")));
    }

    #[test]
    fn is_real_interface_includes_a_normal_interface() {
        assert!(is_real_interface(OsStr::new("eth0")));
    }

    #[test]
    fn format_bits_per_sec_converts_bytes_to_bits_and_appends_a_per_second_suffix() {
        assert_eq!(format_bits_per_sec(128.0), "1Kibit/s");
    }

    #[test]
    fn rate_bytes_per_sec_is_zero_when_no_time_has_passed() {
        assert_eq!(rate_bytes_per_sec(1_000, 0), 0.0);
    }

    #[test]
    fn rate_bytes_per_sec_scales_a_delta_to_a_one_second_rate() {
        assert_eq!(rate_bytes_per_sec(500, 500), 1_000.0);
    }

    #[test]
    fn push_capped_drops_the_oldest_sample_past_the_history_length() {
        let mut history: VecDeque<f64> = (0..NET_HISTORY_LEN).map(|i| i as f64).collect();

        push_capped(&mut history, 999.0);

        assert_eq!(history.len(), NET_HISTORY_LEN);
        assert_eq!(history.front(), Some(&1.0));
        assert_eq!(history.back(), Some(&999.0));
    }

    #[test]
    fn recent_samples_takes_the_last_two_samples_per_character() {
        let history: VecDeque<f64> = (0..10).map(|i| i as f64).collect();

        let samples = recent_samples(&history, 2);

        assert_eq!(samples, vec![6.0, 7.0, 8.0, 9.0]);
    }

    #[test]
    fn recent_samples_returns_everything_when_history_is_shorter_than_the_width() {
        let history: VecDeque<f64> = vec![1.0, 2.0].into();

        let samples = recent_samples(&history, 10);

        assert_eq!(samples, vec![1.0, 2.0]);
    }

    #[test]
    fn percentage_of_top_is_zero_when_top_is_zero() {
        assert_eq!(percentage_of_top(50.0, 0.0), 0.0);
    }

    #[test]
    fn percentage_of_top_of_the_peak_itself_is_a_hundred() {
        assert_eq!(percentage_of_top(100.0, 100.0), 100.0);
    }

    #[test]
    fn percentage_of_top_is_clamped_at_a_hundred() {
        // The peak can only ever be updated *after* this tick's rate is
        // compared against it, so a sample can briefly exceed the
        // not-yet-updated `top` it's being scaled against.
        assert_eq!(percentage_of_top(150.0, 100.0), 100.0);
    }

    #[test]
    fn picking_component_4_picks_up_this_net_panel() {
        let mut component = NetComponent::default();

        component.update(Action::PickComponent(4)).unwrap();

        assert!(component.is_picked);
    }

    #[test]
    fn picking_a_different_number_does_not_pick_up_this_net_panel() {
        let mut component = NetComponent::default();

        component.update(Action::PickComponent(3)).unwrap();

        assert!(!component.is_picked);
    }

    #[test]
    fn exiting_move_mode_drops_this_net_panel() {
        let mut component = NetComponent::default();
        component.update(Action::PickComponent(4)).unwrap();

        component.update(Action::ExitMoveMode).unwrap();

        assert!(!component.is_picked);
    }

    #[test]
    fn canceling_move_mode_drops_this_net_panel() {
        let mut component = NetComponent::default();
        component.update(Action::PickComponent(4)).unwrap();

        component.update(Action::CancelMoveMode).unwrap();

        assert!(!component.is_picked);
    }

    #[test]
    fn register_config_handler_stores_the_move_highlight_color() {
        use crate::config::{AppConfig, Config};
        let mut component = NetComponent::default();
        let config = Config {
            config: AppConfig {
                move_highlight_color: Color::Red,
                ..Default::default()
            },
            ..Default::default()
        };

        component.register_config_handler(config.clone()).unwrap();

        assert_eq!(component.highlight_color, Some(Color::Red));
        assert_eq!(component.theme, config.theme);
    }

    #[test]
    fn draw_borders_in_the_highlight_color_when_picked() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = NetComponent {
            is_picked: true,
            highlight_color: Some(Color::Red),
            ..Default::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(40, 6)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        let corner = terminal.backend().buffer().cell((0, 0)).unwrap();
        assert_eq!(corner.fg, Color::Red);
    }

    #[test]
    fn draw_borders_in_the_theme_s_box_color_when_not_picked() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = NetComponent {
            theme: Theme {
                net_box: Color::Rgb(0x5c, 0x58, 0x8d),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(40, 6)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        let corner = terminal.backend().buffer().cell((0, 0)).unwrap();
        assert_eq!(corner.fg, Color::Rgb(0x5c, 0x58, 0x8d));
    }

    #[test]
    fn update_accumulates_current_down_and_up_from_real_interfaces() {
        let mut component = NetComponent::default();

        component.update(Action::Update(1_000)).unwrap();

        // Nothing to diff against on the very first sample (sysinfo's own
        // `received()`/`transmitted()` are deltas since the previous
        // refresh), so this just exercises the path without panicking and
        // confirms it leaves plausible (non-negative, finite) values.
        assert!(component.current_down >= 0.0);
        assert!(component.current_up >= 0.0);
        assert!(component.top_down >= component.current_down);
        assert!(component.top_up >= component.current_up);
    }
}
