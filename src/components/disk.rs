//! [`DiskComponent`]: a bordered "disks" panel, one bar line per mounted
//! disk showing used/total space and percentage.

use super::graph::block_bar;
use super::{border_color, numbered_title, Component, RowSize, STAT_PANEL_FLEX_WEIGHT};
use crate::action::Action;
use crate::config::{Config, Theme};
use color_eyre::Result;
use humansize::{format_size, FormatSizeOptions, BINARY};
use ratatui::layout::Rect;
use ratatui::prelude::*;
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use std::path::Path;
use sysinfo::{Disk, Disks};
use tracing::error;

/// This panel's number, matching its title's superscript digit ("³disks")
/// and the key that toggles/picks it up.
const NUMBER: u8 = 3;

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

/// Formats one disk's `" {used}/{total} {percent}%"` text (everything
/// after the bar). Humansize picks whatever unit keeps the number small,
/// so this is naturally a different length for, say, a disk a few
/// gigabytes in size versus one a few terabytes — see [`max_suffix_width`].
fn disk_suffix(total: u64, available: u64) -> String {
    let used = total.saturating_sub(available);
    let pct = disk_percentage(total, available);
    format!(
        " {}/{} {pct:>3.0}%",
        format_size(used, humansize_options()),
        format_size(total, humansize_options())
    )
}

/// The widest [`disk_suffix`] among `disks` (each a `(total, available)`
/// pair); 0 for an empty slice.
fn max_suffix_width(disks: &[(u64, u64)]) -> usize {
    disks
        .iter()
        .map(|&(total, available)| disk_suffix(total, available).chars().count())
        .max()
        .unwrap_or(0)
}

/// Formats one disk as `"{mount_point:<14.14}" + bar + " {used}/{total} {percent}%"`,
/// sizing the bar to fill whatever width is left after the text.
/// `suffix_width` pads the right-hand text out to a common width across
/// every disk in the panel (see [`max_suffix_width`]), so a disk with a
/// shorter used/total string doesn't get a longer, mismatched bar than
/// its neighbors.
fn disk_line<'a>(
    mount_point: &str,
    total: u64,
    available: u64,
    width: u16,
    suffix_width: usize,
    theme: &Theme,
) -> Line<'a> {
    let pct = disk_percentage(total, available);
    let prefix = format!("{mount_point:<14.14}");
    let suffix_text = disk_suffix(total, available);
    let suffix = format!("{suffix_text:>suffix_width$}");
    let text_width = prefix.chars().count() + suffix.chars().count();
    let bar_width = (width as usize).saturating_sub(text_width);
    let mut spans = vec![Span::raw(prefix)];
    spans.extend(block_bar(pct, bar_width, true, theme));
    spans.push(Span::raw(suffix));
    Line::from(spans)
}

/// An AppImage mounts its own contents read-only via FUSE while it runs,
/// at a path the AppImage runtime itself names following this exact
/// `/tmp/.mount_<name><random>` convention (its own `mkdtemp`-style
/// scheme, confirmed against a real AppImage in issue #128) — not a real
/// disk, so excluded the same way `overlay` is below.
fn is_appimage_self_mount(mount_point: &Path) -> bool {
    mount_point.to_string_lossy().starts_with("/tmp/.mount_")
}

// `overlay` (Docker/container union mounts) isn't in sysinfo's own
// pseudo-filesystem exclusion list; each running container adds one,
// cluttering the panel with entries that just duplicate their backing
// disk (and sometimes report 0 total space, e.g. under nested
// containers). A 0-byte disk is never informative either way.
fn is_real_disk(disk: &Disk) -> bool {
    disk.total_space() > 0
        && disk.file_system() != "overlay"
        && !is_appimage_self_mount(disk.mount_point())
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
    /// Whether this is the row currently picked up in move mode.
    is_picked: bool,
    /// Border color to use while picked; `None` until `register_config_handler` runs.
    highlight_color: Option<Color>,
    /// This panel's border/gradient colors; [`Theme::default()`] until
    /// `register_config_handler` runs.
    theme: Theme,
}

impl Component for DiskComponent {
    /// Reads [`crate::config::AppConfig::move_highlight_color`], used for
    /// this panel's border while it's picked up in move mode.
    fn register_config_handler(&mut self, config: Config) -> Result<()> {
        self.highlight_color = Some(config.config.move_highlight_color);
        self.theme = config.theme;
        Ok(())
    }

    /// On [`Action::Update`], (re-)initializes the disk list if needed and
    /// refreshes it (dropping any disk no longer mounted); logs and leaves
    /// the last-known list in place if initialization fails. Tracks
    /// whether this panel is the one currently picked up in move mode.
    /// Other actions are no-ops.
    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::Update(_) => match &mut self.disks {
                Some(disks) => disks.refresh(true),
                None => match Disks::new() {
                    Ok(mut disks) => {
                        disks.refresh(true);
                        self.disks = Some(disks);
                    }
                    Err(err) => error!("Failed to initialize the disk list: {err:?}"),
                },
            },
            Action::PickComponent(number) => self.is_picked = number == NUMBER,
            Action::ExitMoveMode | Action::CancelMoveMode => self.is_picked = false,
            _ => {}
        }
        Ok(None)
    }

    /// Draws a bordered "disks" block with one bar line per disk, sorted by mount point.
    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let block = Block::default()
            .title_top(numbered_title(NUMBER, "disks").alignment(Alignment::Left))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(border_color(
                self.is_picked,
                self.highlight_color,
                self.theme.disk_box,
            )))
            .border_type(BorderType::Rounded);

        // -2 for the left/right border columns the block's inner area excludes.
        let width = area.width.saturating_sub(2);

        let disks = self.disks.as_ref().map(visible_disks).unwrap_or_default();
        let suffix_width = max_suffix_width(
            &disks
                .iter()
                .map(|disk| (disk.total_space(), disk.available_space()))
                .collect::<Vec<_>>(),
        );
        let lines: Vec<Line> = disks
            .into_iter()
            .map(|disk| {
                disk_line(
                    &disk.mount_point().to_string_lossy(),
                    disk.total_space(),
                    disk.available_space(),
                    width,
                    suffix_width,
                    &self.theme,
                )
            })
            .collect();

        frame.render_widget(Paragraph::new(lines).block(block), area);
        Ok(())
    }

    /// Natural minimum height: one content line per visible disk (at
    /// least 1) plus borders. Flexible beyond that (see
    /// [`STAT_PANEL_FLEX_WEIGHT`]) so this panel can grow to fill the
    /// window whenever sibling rows are hidden.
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
            max: None,
            percent: STAT_PANEL_FLEX_WEIGHT,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_size_is_flexible_beyond_its_natural_minimum() {
        let component = DiskComponent::default();

        let size = component.row_size();

        assert_eq!(size.min, 3); // at least 1 disk row + 2 borders
        assert_eq!(size.max, None);
        assert_eq!(size.percent, STAT_PANEL_FLEX_WEIGHT);
    }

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
            assert!(!is_appimage_self_mount(disk.mount_point()));
        }
    }

    #[test]
    fn is_appimage_self_mount_matches_the_appimage_runtime_s_own_mount_point_convention() {
        // Real example from issue #128: PrismLauncher's AppImage mounts
        // its own contents read-only via FUSE at a path the AppImage
        // runtime itself names, following this exact prefix convention.
        assert!(is_appimage_self_mount(Path::new(
            "/tmp/.mount_Prism_OJPAgH"
        )));
    }

    #[test]
    fn is_appimage_self_mount_does_not_match_an_unrelated_tmp_path() {
        assert!(!is_appimage_self_mount(Path::new("/tmp/something_else")));
        assert!(!is_appimage_self_mount(Path::new("/")));
        assert!(!is_appimage_self_mount(Path::new("/home/jw")));
    }

    #[test]
    fn disk_line_truncates_a_long_mount_point_to_keep_the_bar_aligned() {
        let line = disk_line(
            "/very/long/mount/point/path",
            100,
            50,
            80,
            0,
            &Theme::default(),
        );

        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(
            text.starts_with("/very/long/mo"),
            "mount point should be truncated to 14 chars, got: {text:?}"
        );
    }

    fn bar_length(line: &Line) -> usize {
        line.spans.iter().filter(|s| s.content == "■").count()
    }

    #[test]
    fn disk_line_pads_the_suffix_to_the_given_width() {
        // A tiny disk's used/total text ("250B/500B") is much shorter
        // than a huge one's ("3.6TiB/4.5TiB") — without padding to a
        // common width, the bar would eat that difference and come out a
        // different length for each disk.
        let small = disk_line("/a", 500, 250, 80, 19, &Theme::default());
        let large = disk_line(
            "/b",
            5_000_000_000_000,
            1_000_000_000_000,
            80,
            19,
            &Theme::default(),
        );

        assert_eq!(bar_length(&small), bar_length(&large));
    }

    #[test]
    fn max_suffix_width_is_the_widest_suffix_among_the_given_disks() {
        let small = disk_suffix(500, 250).chars().count();
        let large = disk_suffix(5_000_000_000_000, 1_000_000_000_000)
            .chars()
            .count();
        assert_ne!(
            small, large,
            "test setup should pick disks with differing suffix widths"
        );

        assert_eq!(
            max_suffix_width(&[(500, 250), (5_000_000_000_000, 1_000_000_000_000)]),
            small.max(large)
        );
    }

    #[test]
    fn max_suffix_width_is_zero_for_no_disks() {
        assert_eq!(max_suffix_width(&[]), 0);
    }

    #[test]
    fn picking_component_3_picks_up_this_disk_panel() {
        let mut component = DiskComponent::default();

        component.update(Action::PickComponent(3)).unwrap();

        assert!(component.is_picked);
    }

    #[test]
    fn picking_a_different_number_does_not_pick_up_this_disk_panel() {
        let mut component = DiskComponent::default();

        component.update(Action::PickComponent(4)).unwrap();

        assert!(!component.is_picked);
    }

    #[test]
    fn exiting_move_mode_drops_this_disk_panel() {
        let mut component = DiskComponent::default();
        component.update(Action::PickComponent(3)).unwrap();

        component.update(Action::ExitMoveMode).unwrap();

        assert!(!component.is_picked);
    }

    #[test]
    fn canceling_move_mode_drops_this_disk_panel() {
        let mut component = DiskComponent::default();
        component.update(Action::PickComponent(3)).unwrap();

        component.update(Action::CancelMoveMode).unwrap();

        assert!(!component.is_picked);
    }

    #[test]
    fn register_config_handler_stores_the_move_highlight_color() {
        use crate::config::{AppConfig, Config};
        let mut component = DiskComponent::default();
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

        let mut component = DiskComponent {
            is_picked: true,
            highlight_color: Some(Color::Red),
            ..Default::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(20, 3)).unwrap();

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

        let mut component = DiskComponent {
            theme: Theme {
                disk_box: Color::Rgb(0x6c, 0x5d, 0x4b),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(20, 3)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        let corner = terminal.backend().buffer().cell((0, 0)).unwrap();
        assert_eq!(corner.fg, Color::Rgb(0x6c, 0x5d, 0x4b));
    }
}
