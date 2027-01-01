//! [`MemComponent`]: a bordered "mem" panel showing Total/Used/Available/
//! Cached/Free, each (besides Total) as a bar + humansize value + percentage.

use super::graph::block_bar;
use super::{border_color, numbered_title, Component, RowSize, STAT_PANEL_FLEX_WEIGHT};
use crate::action::Action;
use crate::config::{Config, Theme};
use color_eyre::Result;
use humansize::{format_size, FormatSizeOptions, BINARY};
use procfs::{Current, Meminfo};
use ratatui::layout::Rect;
use ratatui::prelude::*;
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use tracing::error;

// Title line + 4 stat lines + top/bottom borders.
const MEM_PANEL_HEIGHT: u16 = 7;

/// This panel's number, matching its title's superscript digit ("²mem")
/// and the key that toggles/picks it up.
const NUMBER: u8 = 2;

/// One snapshot of the five values this panel displays, all in bytes.
#[derive(Default, Clone, Copy)]
struct MemStats {
    total: u64,
    used: u64,
    available: u64,
    cached: u64,
    free: u64,
}

/// Derives [`MemStats`] from `/proc/meminfo`'s raw fields.
///
/// `mem_available` is `None` only on kernels older than Linux 3.14;
/// shortcut: falls back to `mem_free` there, which undercounts reclaimable
/// cache as unavailable, but such kernels are no longer in practical use.
fn compute_stats(
    mem_total: u64,
    mem_free: u64,
    mem_available: Option<u64>,
    cached: u64,
) -> MemStats {
    let available = mem_available.unwrap_or(mem_free);
    MemStats {
        total: mem_total,
        used: mem_total.saturating_sub(available),
        available,
        cached,
        free: mem_free,
    }
}

/// `value` as a percentage of `total`; 0.0 if `total` is 0.
fn percentage(value: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        value as f64 / total as f64 * 100.0
    }
}

fn humansize_options() -> FormatSizeOptions {
    FormatSizeOptions::from(BINARY)
        .space_after_value(false)
        .decimal_places(1)
        .decimal_zeroes(0)
}

/// Formats one stat as `"{label:<11}" + bar + " {value} {percent}%"`,
/// sizing the bar to fill whatever width is left after the text.
fn stat_line<'a>(
    label: &'static str,
    value: u64,
    total: u64,
    width: u16,
    reverse_gradient: bool,
    theme: &Theme,
) -> Line<'a> {
    let pct = percentage(value, total);
    let prefix = format!("{label:<11}");
    let suffix = format!(" {} {pct:>3.0}%", format_size(value, humansize_options()));
    let text_width = prefix.chars().count() + suffix.chars().count();
    let bar_width = (width as usize).saturating_sub(text_width);
    let mut spans = vec![Span::raw(prefix)];
    spans.extend(block_bar(pct, bar_width, reverse_gradient, theme));
    spans.push(Span::raw(suffix));
    Line::from(spans)
}

/// Renders the "mem" panel: Total, then Used/Available/Cached/Free as bars.
#[derive(Default)]
pub struct MemComponent {
    stats: MemStats,
    /// Whether this is the row currently picked up in move mode.
    is_picked: bool,
    /// Border color to use while picked; `None` until `register_config_handler` runs.
    highlight_color: Option<Color>,
    /// This panel's border/gradient colors; [`Theme::default()`] until
    /// `register_config_handler` runs.
    theme: Theme,
}

impl Component for MemComponent {
    /// Reads [`crate::config::AppConfig::move_highlight_color`], used for
    /// this panel's border while it's picked up in move mode.
    fn register_config_handler(&mut self, config: Config) -> Result<()> {
        self.highlight_color = Some(config.config.move_highlight_color);
        self.theme = config.theme;
        Ok(())
    }

    /// On [`Action::Update`], re-reads `/proc/meminfo` and recomputes
    /// `self.stats`; logs and leaves the last-known values in place on a
    /// read failure, rather than flashing to zero. Tracks whether this
    /// panel is the one currently picked up in move mode. Other actions
    /// are no-ops.
    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::Update(_) => match Meminfo::current() {
                Ok(meminfo) => {
                    self.stats = compute_stats(
                        meminfo.mem_total,
                        meminfo.mem_free,
                        meminfo.mem_available,
                        meminfo.cached,
                    );
                }
                Err(err) => error!("Failed to read /proc/meminfo: {err:?}"),
            },
            Action::PickComponent(number) => self.is_picked = number == NUMBER,
            Action::ExitMoveMode | Action::CancelMoveMode => self.is_picked = false,
            _ => {}
        }
        Ok(None)
    }

    /// Draws a bordered "mem" block: a right-aligned Total line, then one
    /// bar line each for Used/Available/Cached/Free.
    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let block = Block::default()
            .title_top(numbered_title(NUMBER, "mem").alignment(Alignment::Left))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(border_color(
                self.is_picked,
                self.highlight_color,
                self.theme.mem_box,
            )))
            .border_type(BorderType::Rounded);

        // -2 for the left/right border columns the block's inner area excludes.
        let width = area.width.saturating_sub(2);
        let total = self.stats.total;

        let total_line = Line::from(vec![
            Span::raw("Total:"),
            Span::raw(format!(
                "{:>width$}",
                format_size(total, humansize_options()),
                width = (width as usize).saturating_sub(6)
            )),
        ]);

        let lines = vec![
            total_line,
            stat_line("Used:", self.stats.used, total, width, true, &self.theme),
            stat_line(
                "Available:",
                self.stats.available,
                total,
                width,
                true,
                &self.theme,
            ),
            stat_line(
                "Cached:",
                self.stats.cached,
                total,
                width,
                true,
                &self.theme,
            ),
            stat_line("Free:", self.stats.free, total, width, true, &self.theme),
        ];

        frame.render_widget(Paragraph::new(lines).block(block), area);
        Ok(())
    }

    /// Natural minimum height: title + 4 stat lines + borders. Flexible
    /// beyond that (see [`STAT_PANEL_FLEX_WEIGHT`]) so this panel can
    /// grow to fill the window whenever sibling rows are hidden.
    fn row_size(&self) -> RowSize {
        RowSize {
            min: MEM_PANEL_HEIGHT,
            max: None,
            percent: STAT_PANEL_FLEX_WEIGHT,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppConfig, Config};

    #[test]
    fn row_size_is_flexible_beyond_its_natural_minimum() {
        let component = MemComponent::default();

        let size = component.row_size();

        assert_eq!(size.min, MEM_PANEL_HEIGHT);
        assert_eq!(size.max, None);
        assert_eq!(size.percent, STAT_PANEL_FLEX_WEIGHT);
    }

    #[test]
    fn compute_stats_derives_used_as_total_minus_available() {
        let stats = compute_stats(100, 10, Some(40), 20);

        assert_eq!(stats.total, 100);
        assert_eq!(stats.available, 40);
        assert_eq!(stats.used, 60);
        assert_eq!(stats.cached, 20);
        assert_eq!(stats.free, 10);
    }

    #[test]
    fn compute_stats_falls_back_to_mem_free_when_mem_available_is_absent() {
        let stats = compute_stats(100, 30, None, 20);

        assert_eq!(
            stats.available, 30,
            "pre-3.14 kernels have no MemAvailable; mem_free is the shortcut fallback"
        );
        assert_eq!(stats.used, 70);
    }

    #[test]
    fn percentage_is_zero_when_total_is_zero() {
        assert_eq!(percentage(5, 0), 0.0);
    }

    #[test]
    fn percentage_of_half_is_fifty() {
        assert_eq!(percentage(50, 100), 50.0);
    }

    #[test]
    fn picking_component_2_picks_up_this_mem_panel() {
        let mut component = MemComponent::default();

        component.update(Action::PickComponent(2)).unwrap();

        assert!(component.is_picked);
    }

    #[test]
    fn picking_a_different_number_does_not_pick_up_this_mem_panel() {
        let mut component = MemComponent::default();

        component.update(Action::PickComponent(3)).unwrap();

        assert!(!component.is_picked);
    }

    #[test]
    fn exiting_move_mode_drops_this_mem_panel() {
        let mut component = MemComponent::default();
        component.update(Action::PickComponent(2)).unwrap();

        component.update(Action::ExitMoveMode).unwrap();

        assert!(!component.is_picked);
    }

    #[test]
    fn canceling_move_mode_drops_this_mem_panel() {
        let mut component = MemComponent::default();
        component.update(Action::PickComponent(2)).unwrap();

        component.update(Action::CancelMoveMode).unwrap();

        assert!(!component.is_picked);
    }

    #[test]
    fn register_config_handler_stores_the_move_highlight_color() {
        let mut component = MemComponent::default();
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

        let mut component = MemComponent {
            is_picked: true,
            highlight_color: Some(Color::Red),
            ..Default::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(20, 7)).unwrap();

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

        let mut component = MemComponent {
            theme: Theme {
                mem_box: Color::Rgb(0x6c, 0x6c, 0x4b),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(20, 7)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        let corner = terminal.backend().buffer().cell((0, 0)).unwrap();
        assert_eq!(corner.fg, Color::Rgb(0x6c, 0x6c, 0x4b));
    }
}
