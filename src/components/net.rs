//! [`NetComponent`]: a bordered "net" panel — current download/upload
//! speed, each direction's peak ("top") speed and cumulative total, plus
//! a small history graph per direction. Refreshed from `sysinfo::Networks`
//! on each [`Action::Update`].

use super::graph::braille_graph_rows;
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
/// [`braille_graph_rows`]), comfortably past realistic terminal widths — same
/// capped-`VecDeque` pattern as `processes.rs`'s `CPU_HISTORY_LEN`.
const NET_HISTORY_LEN: usize = 600;

/// Inner width of the floating download/upload stats box (excluding its
/// own left/right border columns).
const NET_BOX_INNER_WIDTH: u16 = 28;
/// Outer width of the floating stats box, border columns included.
const NET_BOX_WIDTH: u16 = NET_BOX_INNER_WIDTH + 2;
/// Outer height of the floating stats box: 3 stat rows per direction
/// plus a blank separator row, plus its own top/bottom border (which
/// itself carries the `download`/`upload` titles — see `NetComponent::draw`).
const NET_BOX_HEIGHT: u16 = 7 + 2;

// The stats box must fit inside the panel alongside its own title/border
// row, so the panel's min height is driven by the box, not by the (much
// shorter) 2-line graph body behind it.
const NET_PANEL_HEIGHT: u16 = NET_BOX_HEIGHT + 2;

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
/// [`braille_graph_rows`] (2 samples/char), oldest-first.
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

/// `prefix` left-aligned and `suffix` right-aligned, space-padded to fill
/// `width` (at least one space between them even if that overflows
/// `width`) — the net box's `Top:`/`Total:` rows each need this.
fn padded_row<'a>(prefix: &str, suffix: &str, width: u16) -> Line<'a> {
    let pad = (width as usize)
        .saturating_sub(prefix.chars().count() + suffix.chars().count())
        .max(1);
    Line::from(format!("{prefix}{}{suffix}", " ".repeat(pad)))
}

/// One direction's 3 stat rows inside the net box: current speed (byte/s
/// and, parenthesized, bit/s), `Top:` (bit/s only), `Total:` (byte/s
/// only) — `arrow` is `"▼"` for download or `"▲"` for upload.
fn direction_rows<'a>(arrow: &str, current: f64, top: f64, total: u64) -> Vec<Line<'a>> {
    vec![
        Line::from(format!(
            "{arrow} {}/s ({})",
            format_size(current.round() as u64, humansize_options()),
            format_bits_per_sec(current)
        )),
        padded_row(
            &format!("{arrow} Top:"),
            &format!("({})", format_bits_per_sec(top)),
            NET_BOX_INNER_WIDTH,
        ),
        padded_row(
            &format!("{arrow} Total:"),
            &format_size(total, humansize_options()),
            NET_BOX_INNER_WIDTH,
        ),
    ]
}

/// The net box's 7 content lines: download's 3 stat rows, a blank
/// separator, then upload's 3 stat rows — the `download`/`upload` labels
/// themselves live on the box's own top/bottom border (see
/// `NetComponent::draw`), matching real btop's net panel layout.
fn net_box_lines<'a>(
    current_down: f64,
    top_down: f64,
    total_down: u64,
    current_up: f64,
    top_up: f64,
    total_up: u64,
) -> Vec<Line<'a>> {
    let mut lines = direction_rows("▼", current_down, top_down, total_down);
    lines.push(Line::from(""));
    lines.extend(direction_rows("▲", current_up, top_up, total_up));
    lines
}

/// How far down from the panel's inner top edge the fixed-height stats
/// box should start, to sit vertically centered within `panel_inner_height`
/// (the panel's height minus its own top/bottom border rows) rather than
/// always hugging the top — so a panel taller than the box's minimum
/// doesn't leave the box stranded with dead space below it.
fn box_y_offset(panel_inner_height: u16, box_height: u16) -> u16 {
    panel_inner_height.saturating_sub(box_height) / 2
}

/// Formats one direction's history as a multi-row braille graph scaled
/// against `top`, `rows` tall. `invert` picks which edge of `rows` is the
/// baseline (see [`braille_graph_rows`]): `false` for download (baseline
/// at the bottom of its region, i.e. the shared centerline, growing up
/// toward the panel's top border) and `true` for upload (baseline at the
/// top of its region, also the centerline, growing down toward the
/// panel's bottom border).
fn direction_graph_lines(
    history: &VecDeque<f64>,
    top: f64,
    width: u16,
    rows: u16,
    invert: bool,
    theme: &Theme,
) -> Vec<Line<'static>> {
    let percentages: Vec<f64> = recent_samples(history, width as usize)
        .into_iter()
        .map(|sample| percentage_of_top(sample, top))
        .collect();
    braille_graph_rows(&percentages, rows, invert, theme)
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

    /// Draws a bordered "net" block: its body split evenly into a
    /// download half (top) and upload half (bottom), each a multi-row
    /// braille graph anchored at the shared centerline and growing
    /// outward toward the panel's own border (see
    /// [`direction_graph_lines`]), right-aligned so the newest sample
    /// stays flush against the right edge even before history fills up
    /// (matching `processes.rs`'s CPU sparkline convention) — plus a
    /// floating download/upload stats box (current, top and total, each
    /// direction) overlaid near the panel's right edge, matching real
    /// btop's net panel. The graph itself is narrowed to stop one column
    /// short of the box (not just visually covered by it), so it never
    /// renders underneath the box, for the graph's full height — not just
    /// the rows the box happens to occupy. `download`/`upload` are the
    /// box's own top/bottom border titles (its content is just the 3
    /// stat rows per direction), echoing how the panel's own border
    /// carries its `numbered_title`. The box keeps its own fixed height
    /// but is vertically centered in the panel (see [`box_y_offset`]), so
    /// a panel taller than the box's minimum doesn't strand it against
    /// the top border. The box (and so the graph's narrowing) is skipped
    /// on a panel too narrow to fit it.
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

        let body_area = block.inner(area);
        frame.render_widget(block, area);

        let box_fits = area.width > NET_BOX_WIDTH && area.height > NET_BOX_HEIGHT;
        let graph_width = if box_fits {
            // NET_BOX_WIDTH for the box itself, +1 for the gap column
            // already used to inset the box from the panel's right
            // border — so the graph stops flush against that gap,
            // rather than running underneath the box.
            body_area.width.saturating_sub(NET_BOX_WIDTH + 1)
        } else {
            body_area.width
        };
        let graph_area = Rect {
            width: graph_width,
            ..body_area
        };

        let [download_area, upload_area] =
            Layout::vertical([Constraint::Fill(1), Constraint::Fill(1)]).areas(graph_area);

        let down_lines = direction_graph_lines(
            &self.down_history,
            self.top_down,
            download_area.width,
            download_area.height,
            false,
            &self.theme,
        );
        frame.render_widget(
            Paragraph::new(down_lines).alignment(Alignment::Right),
            download_area,
        );

        let up_lines = direction_graph_lines(
            &self.up_history,
            self.top_up,
            upload_area.width,
            upload_area.height,
            true,
            &self.theme,
        );
        frame.render_widget(
            Paragraph::new(up_lines).alignment(Alignment::Right),
            upload_area,
        );

        if box_fits {
            let inner_height = area.height.saturating_sub(2);
            let box_area = Rect {
                x: area.x + area.width - NET_BOX_WIDTH - 1,
                y: area.y + 1 + box_y_offset(inner_height, NET_BOX_HEIGHT),
                width: NET_BOX_WIDTH,
                height: NET_BOX_HEIGHT,
            };
            let box_title_style = Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD);
            let box_block = Block::default()
                .title_top(Line::styled("download", box_title_style).alignment(Alignment::Left))
                .title_bottom(Line::styled("upload", box_title_style).alignment(Alignment::Left))
                .borders(Borders::ALL)
                .border_style(Style::default().fg(self.theme.net_box));
            let box_lines = net_box_lines(
                self.current_down,
                self.top_down,
                self.total_down,
                self.current_up,
                self.top_up,
                self.total_up,
            );
            frame.render_widget(Paragraph::new(box_lines).block(box_block), box_area);
        }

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
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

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
    fn padded_row_fills_the_gap_between_prefix_and_suffix_to_reach_width() {
        assert_eq!(
            padded_row("▼ Top:", "(3.9Kibit/s)", 20).to_string(),
            "▼ Top:  (3.9Kibit/s)"
        );
    }

    #[test]
    fn padded_row_leaves_at_least_one_space_when_content_exceeds_width() {
        assert_eq!(
            padded_row("▼ Top:", "(3.9Kibit/s)", 5).to_string(),
            "▼ Top: (3.9Kibit/s)"
        );
    }

    #[test]
    fn box_y_offset_is_zero_when_the_panel_is_exactly_box_height() {
        assert_eq!(box_y_offset(NET_BOX_HEIGHT, NET_BOX_HEIGHT), 0);
    }

    #[test]
    fn box_y_offset_centers_the_box_in_a_taller_panel() {
        assert_eq!(box_y_offset(NET_BOX_HEIGHT + 4, NET_BOX_HEIGHT), 2);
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

    /// Reads `width` cells of row `y` inside the net box (whose top-left
    /// inner corner is `(box_x, box_y)`), trimmed of trailing padding —
    /// mirrors `about.rs`'s `row_text` helper.
    fn box_row_text(terminal: &Terminal<TestBackend>, box_x: u16, box_y: u16, row: u16) -> String {
        (box_x..box_x + NET_BOX_INNER_WIDTH)
            .map(|x| {
                terminal
                    .backend()
                    .buffer()
                    .cell((x, box_y + row))
                    .unwrap()
                    .symbol()
                    .to_string()
            })
            .collect::<String>()
            .trim_end()
            .to_string()
    }

    #[test]
    fn draw_anchors_each_direction_s_graph_at_the_centerline_right_aligned() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        // A single sample, 12.5% of top: `sample_levels(12.5, 4)` == 2,
        // which only fills the baseline row's dot partway (RIGHT_DOTS[2]);
        // every other row of that direction's 4-row half stays a blank
        // braille cell (U+2800). With only 1 sample, recent_samples/the
        // lone-sample path puts it alone at the graph's rightmost column
        // (proving right-alignment, not left-alignment, during fill-up).
        let mut component = NetComponent {
            down_history: VecDeque::from([1.0]),
            top_down: 8.0,
            up_history: VecDeque::from([1.0]),
            top_up: 8.0,
            ..Default::default()
        };
        // Narrow enough that the floating stats box (which needs
        // `NET_BOX_WIDTH + 1` = 31 columns) is skipped, so it can't
        // overlap the graph this test is reading.
        let mut terminal = Terminal::new(TestBackend::new(10, 10)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        let buffer = terminal.backend().buffer();
        let rightmost_x = 8; // body_area: x 1..=8 inside the panel's border.
        let blank = char::from_u32(0x2800).unwrap().to_string();
        // Download (invert: false) fills a partial/transition row
        // bottom-up, connecting with the fully-filled row below it.
        let partial_bottom_up = char::from_u32(0x28A0).unwrap().to_string();
        // Upload (invert: true) fills a partial/transition row top-down
        // instead, connecting with the fully-filled row above it.
        let partial_top_down = char::from_u32(0x2818).unwrap().to_string();

        // Download's region is rows y=1..=4 (top half): baseline at the
        // *bottom* (y=4, touching the shared centerline), growing upward.
        for y in 1..=3 {
            assert_eq!(buffer.cell((rightmost_x, y)).unwrap().symbol(), blank);
        }
        assert_eq!(
            buffer.cell((rightmost_x, 4)).unwrap().symbol(),
            partial_bottom_up
        );

        // Upload's region is rows y=5..=8 (bottom half): baseline at the
        // *top* (y=5, touching the shared centerline), growing downward.
        assert_eq!(
            buffer.cell((rightmost_x, 5)).unwrap().symbol(),
            partial_top_down
        );
        for y in 6..=8 {
            assert_eq!(buffer.cell((rightmost_x, y)).unwrap().symbol(), blank);
        }
    }

    #[test]
    fn draw_stops_the_graph_one_column_left_of_the_stats_box() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = NetComponent {
            down_history: VecDeque::from([1.0]),
            top_down: 8.0,
            up_history: VecDeque::from([1.0]),
            top_up: 8.0,
            ..Default::default()
        };
        let area_width = 40;
        // Tall enough that the box (vertically centered, see
        // `box_y_offset`) leaves rows above and below it uncovered, so
        // this also proves the graph stays narrowed for its *entire*
        // height, not just the rows the box happens to overlap.
        let area_height = NET_PANEL_HEIGHT + 8;
        let mut terminal = Terminal::new(TestBackend::new(area_width, area_height)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        let buffer = terminal.backend().buffer();
        let box_x = area_width - NET_BOX_WIDTH - 1; // the box's own left border column.
        let graph_right_x = box_x - 2; // 1-column gap sits at box_x - 1.
        let y = 2; // near the top of the download half, above the centered box.

        assert_ne!(buffer.cell((graph_right_x, y)).unwrap().symbol(), " ");
        assert_eq!(buffer.cell((graph_right_x + 1, y)).unwrap().symbol(), " ");
    }

    #[test]
    fn draw_renders_download_upload_titles_on_the_box_border_and_stats_inside() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = NetComponent {
            current_down: 1024.0,
            top_down: 2048.0,
            total_down: 3 * 1024 * 1024,
            current_up: 512.0,
            top_up: 1024.0 * 1024.0,
            total_up: 500 * 1024,
            ..Default::default()
        };
        let area_width = 40;
        let mut terminal = Terminal::new(TestBackend::new(area_width, NET_PANEL_HEIGHT)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        // Box inner content starts 1 column/row inside its own border, which
        // itself starts 1 column/row inside the panel's own right/top border.
        let box_x = area_width - NET_BOX_WIDTH;
        let box_border_y = 1;
        let box_y = box_border_y + 1;

        assert!(box_row_text(&terminal, box_x, box_border_y, 0).starts_with("download"));
        assert_eq!(
            box_row_text(&terminal, box_x, box_y, 0),
            "▼ 1KiB/s (8Kibit/s)"
        );
        assert_eq!(
            box_row_text(&terminal, box_x, box_y, 1),
            format!(
                "▼ Top:{}(16Kibit/s)",
                " ".repeat(
                    (NET_BOX_INNER_WIDTH as usize)
                        - "▼ Top:".chars().count()
                        - "(16Kibit/s)".chars().count()
                )
            )
        );
        assert_eq!(
            box_row_text(&terminal, box_x, box_y, 2),
            format!(
                "▼ Total:{}3MiB",
                " ".repeat(
                    (NET_BOX_INNER_WIDTH as usize) - "▼ Total:".chars().count() - "3MiB".len()
                )
            )
        );
        assert_eq!(box_row_text(&terminal, box_x, box_y, 3), "");
        assert_eq!(
            box_row_text(&terminal, box_x, box_y, 4),
            "▲ 512B/s (4Kibit/s)"
        );
        assert!(
            box_row_text(&terminal, box_x, box_border_y, NET_BOX_HEIGHT - 1).starts_with("upload")
        );
    }

    #[test]
    fn draw_renders_the_box_s_download_and_upload_titles_white_and_bold() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = NetComponent::default();
        let area_width = 40;
        let mut terminal = Terminal::new(TestBackend::new(area_width, NET_PANEL_HEIGHT)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        let box_x = area_width - NET_BOX_WIDTH;
        let download_cell = terminal.backend().buffer().cell((box_x, 1)).unwrap();
        let upload_cell = terminal
            .backend()
            .buffer()
            .cell((box_x, 1 + NET_BOX_HEIGHT - 1))
            .unwrap();

        assert_eq!(download_cell.fg, Color::White);
        assert!(download_cell.modifier.contains(Modifier::BOLD));
        assert_eq!(upload_cell.fg, Color::White);
        assert!(upload_cell.modifier.contains(Modifier::BOLD));
    }

    #[test]
    fn draw_centers_the_box_vertically_in_a_panel_taller_than_its_minimum() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = NetComponent::default();
        let area_width = 40;
        let extra_height = 4;
        let mut terminal = Terminal::new(TestBackend::new(
            area_width,
            NET_PANEL_HEIGHT + extra_height,
        ))
        .unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        let box_x = area_width - NET_BOX_WIDTH;
        let box_border_y = 1 + extra_height / 2;

        assert!(box_row_text(&terminal, box_x, box_border_y, 0).starts_with("download"));
        assert!(
            box_row_text(&terminal, box_x, box_border_y, NET_BOX_HEIGHT - 1).starts_with("upload")
        );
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
