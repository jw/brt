//! [`DiskComponent`]: a bordered "disks" panel, one bar line per mounted
//! disk showing used/total space and percentage.

use super::graph::block_bar;
use super::{numbered_title, Component, RowSize};
use crate::action::Action;
use color_eyre::Result;
use humansize::{format_size, FormatSizeOptions, BINARY};
use ratatui::layout::Rect;
use ratatui::prelude::*;
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use sysinfo::{Disk, Disks};
use tracing::error;

fn humansize_options() -> FormatSizeOptions {
    FormatSizeOptions::from(BINARY)
        .space_after_value(false)
        .decimal_places(1)
        .decimal_zeroes(0)
}

/// `total - available` as a percentage of `total`; 0.0 if `total` is 0.
fn disk_percentage(total: u64, available: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        total.saturating_sub(available) as f64 / total as f64 * 100.0
    }
}

/// Formats one disk as `"{mount_point:<14.14}" + bar + " {used}/{total} {percent}%"`,
/// sizing the bar to fill whatever width is left after the text.
fn disk_line<'a>(mount_point: &str, total: u64, available: u64, width: u16) -> Line<'a> {
    let used = total.saturating_sub(available);
    let pct = disk_percentage(total, available);
    let prefix = format!("{mount_point:<14.14}");
    let suffix = format!(
        " {}/{} {pct:>3.0}%",
        format_size(used, humansize_options()),
        format_size(total, humansize_options())
    );
    let text_width = prefix.chars().count() + suffix.chars().count();
    let bar_width = (width as usize).saturating_sub(text_width);
    let mut spans = vec![Span::raw(prefix)];
    spans.extend(block_bar(pct, bar_width, true));
    spans.push(Span::raw(suffix));
    Line::from(spans)
}

// `overlay` (Docker/container union mounts) isn't in sysinfo's own
// pseudo-filesystem exclusion list; each running container adds one,
// cluttering the panel with entries that just duplicate their backing
// disk (and sometimes report 0 total space, e.g. under nested
// containers). A 0-byte disk is never informative either way.
fn is_real_disk(disk: &Disk) -> bool {
    disk.total_space() > 0 && disk.file_system() != "overlay"
}

/// Disks worth displaying, sorted by mount point for stable ordering
/// (`sysinfo`'s own list order isn't guaranteed stable across refreshes).
fn visible_disks(disks: &Disks) -> Vec<&Disk> {
    let mut disks: Vec<&Disk> = disks.iter().filter(|d| is_real_disk(d)).collect();
    disks.sort_by_key(|disk| disk.mount_point().to_path_buf());
    disks
}

/// Renders the "disks" panel: one bar line per mounted disk.
#[derive(Default)]
pub struct DiskComponent {
    disks: Option<Disks>,
}

impl Component for DiskComponent {
    /// On [`Action::Update`], (re-)initializes the disk list if needed and
    /// refreshes it (dropping any disk no longer mounted); logs and leaves
    /// the last-known list in place if initialization fails. Other actions
    /// are no-ops.
    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        if let Action::Update(_) = action {
            match &mut self.disks {
                Some(disks) => disks.refresh(true),
                None => match Disks::new() {
                    Ok(mut disks) => {
                        disks.refresh(true);
                        self.disks = Some(disks);
                    }
                    Err(err) => error!("Failed to initialize the disk list: {err:?}"),
                },
            }
        }
        Ok(None)
    }

    /// Draws a bordered "disks" block with one bar line per disk, sorted by mount point.
    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let block = Block::default()
            .title_top(numbered_title(3, "disks").alignment(Alignment::Left))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(Color::White))
            .border_type(BorderType::Rounded);

        // -2 for the left/right border columns the block's inner area excludes.
        let width = area.width.saturating_sub(2);

        let lines: Vec<Line> = self
            .disks
            .as_ref()
            .map(visible_disks)
            .unwrap_or_default()
            .into_iter()
            .map(|disk| {
                disk_line(
                    &disk.mount_point().to_string_lossy(),
                    disk.total_space(),
                    disk.available_space(),
                    width,
                )
            })
            .collect();

        frame.render_widget(Paragraph::new(lines).block(block), area);
        Ok(())
    }

    /// Fixed height: one content line per visible disk (at least 1) plus borders, never flexible.
    fn row_size(&self) -> RowSize {
        let height = self
            .disks
            .as_ref()
            .map(|disks| visible_disks(disks).len())
            .unwrap_or(0)
            .max(1) as u16
            + 2;
        RowSize {
            min: height,
            max: Some(height),
            percent: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_percentage_is_zero_when_total_is_zero() {
        assert_eq!(disk_percentage(0, 0), 0.0);
    }

    #[test]
    fn disk_percentage_of_a_half_full_disk() {
        assert_eq!(disk_percentage(100, 50), 50.0);
    }

    #[test]
    fn disk_percentage_of_a_full_disk() {
        assert_eq!(disk_percentage(100, 0), 100.0);
    }

    #[test]
    fn visible_disks_excludes_overlay_mounts_and_zero_sized_disks() {
        let mut disks = Disks::new().expect("failed to initialize the disk list");
        disks.refresh(true);

        for disk in visible_disks(&disks) {
            assert_ne!(disk.file_system(), "overlay");
            assert!(disk.total_space() > 0);
        }
    }

    #[test]
    fn disk_line_truncates_a_long_mount_point_to_keep_the_bar_aligned() {
        let line = disk_line("/very/long/mount/point/path", 100, 50, 80);

        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text.starts_with("/very/long/mo"),
            "mount point should be truncated to 14 chars, got: {text:?}"
        );
    }
}
