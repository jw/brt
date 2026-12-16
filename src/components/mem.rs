//! [`MemComponent`]: a bordered "mem" panel showing Total/Used/Available/
//! Cached/Free, each (besides Total) as a bar + humansize value + percentage.

use super::graph::block_bar;
use super::{numbered_title, Component, RowSize};
use crate::action::Action;
use color_eyre::Result;
use humansize::{format_size, FormatSizeOptions, BINARY};
use procfs::{Current, Meminfo};
use ratatui::layout::Rect;
use ratatui::prelude::*;
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use tracing::error;

// Title line + 4 stat lines + top/bottom borders.
const MEM_PANEL_HEIGHT: u16 = 7;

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
) -> Line<'a> {
    let pct = percentage(value, total);
    let prefix = format!("{label:<11}");
    let suffix = format!(" {} {pct:>3.0}%", format_size(value, humansize_options()));
    let text_width = prefix.chars().count() + suffix.chars().count();
    let bar_width = (width as usize).saturating_sub(text_width);
    let mut spans = vec![Span::raw(prefix)];
    spans.extend(block_bar(pct, bar_width, reverse_gradient));
    spans.push(Span::raw(suffix));
    Line::from(spans)
}

/// Renders the "mem" panel: Total, then Used/Available/Cached/Free as bars.
#[derive(Default)]
pub struct MemComponent {
    stats: MemStats,
}

impl Component for MemComponent {
    /// On [`Action::Update`], re-reads `/proc/meminfo` and recomputes
    /// `self.stats`; logs and leaves the last-known values in place on a
    /// read failure, rather than flashing to zero. Other actions are no-ops.
    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        if let Action::Update(_) = action {
            match Meminfo::current() {
                Ok(meminfo) => {
                    self.stats = compute_stats(
                        meminfo.mem_total,
                        meminfo.mem_free,
                        meminfo.mem_available,
                        meminfo.cached,
                    );
                }
                Err(err) => error!("Failed to read /proc/meminfo: {err:?}"),
            }
        }
        Ok(None)
    }

    /// Draws a bordered "mem" block: a right-aligned Total line, then one
    /// bar line each for Used/Available/Cached/Free.
    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let block = Block::default()
            .title_top(numbered_title(2, "mem").alignment(Alignment::Left))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::White))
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
            stat_line("Used:", self.stats.used, total, width, true),
            stat_line("Available:", self.stats.available, total, width, false),
            stat_line("Cached:", self.stats.cached, total, width, false),
            stat_line("Free:", self.stats.free, total, width, false),
        ];

        frame.render_widget(Paragraph::new(lines).block(block), area);
        Ok(())
    }

    /// Fixed height: title + 4 stat lines + borders, never flexible.
    fn row_size(&self) -> RowSize {
        RowSize {
            min: MEM_PANEL_HEIGHT,
            max: Some(MEM_PANEL_HEIGHT),
            percent: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
