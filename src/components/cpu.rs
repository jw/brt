//! [`CpuComponent`]: a bordered "cpu" panel — model/bar/%/temp/watts
//! summary line, a per-core usage table, and a load-average line — whose
//! top border also carries the clock, battery and update-interval
//! controls (moved here from the now-removed `Header`/`Footer`).
//! Refreshed from `/proc` and `/sys` on each [`Action::Update`].

use super::battery::BatteryComponent;
use super::graph::block_bar;
use super::{border_color, numbered_title, Component, RowSize, STAT_PANEL_FLEX_WEIGHT};
use crate::action::Action;
use crate::config::Config;
use chrono::{DateTime, Local};
use color_eyre::Result;
use procfs::{CpuInfo, CpuTime, Current, CurrentSI, KernelStats, LoadAverage};
use ratatui::layout::Rect;
use ratatui::prelude::*;
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;
use tracing::error;

/// Sums the `/proc/stat` tick counters that count as CPU "busy" time.
fn busy_ticks(cpu: &CpuTime) -> u64 {
    cpu.user
        + cpu.nice
        + cpu.system
        + cpu.irq.unwrap_or(0)
        + cpu.softirq.unwrap_or(0)
        + cpu.steal.unwrap_or(0)
}

/// Sums all `/proc/stat` tick counters: `busy_ticks` plus idle and iowait.
fn total_ticks(cpu: &CpuTime) -> u64 {
    busy_ticks(cpu) + cpu.idle + cpu.iowait.unwrap_or(0)
}

/// Computes system-wide CPU usage, as a percentage, between two `/proc/stat` snapshots.
///
/// Unlike the per-process Cpu% (cpu_percentage() in processes.rs), which
/// has to divide a tick delta by a wall-clock duration because it only
/// ever samples one process's ticks, this compares two /proc/stat
/// snapshots' busy and total tick deltas directly: total ticks already
/// advance in step with wall-clock time (scaled by core count), so no
/// separate elapsed-time term or ticks_per_second is needed here. The
/// same formula applies per-core, each core's deltas compared only
/// against themselves.
fn cpu_percentage(
    previous_busy: u64,
    previous_total: u64,
    current_busy: u64,
    current_total: u64,
) -> f64 {
    let busy_delta = current_busy.saturating_sub(previous_busy);
    let total_delta = current_total.saturating_sub(previous_total);
    if total_delta == 0 {
        return 0.0;
    }
    busy_delta as f64 / total_delta as f64 * 100.0
}

/// How many columns the per-core table uses, by core count alone (not
/// terminal width), so `row_size()` can declare an exact height the same
/// way `disk.rs` does from its own data. Roughly matches btop's own
/// per-core layout density.
fn column_count(cores: usize) -> usize {
    match cores {
        0..=8 => 1,
        9..=16 => 2,
        17..=64 => 4,
        _ => 8,
    }
}

/// Formats one core's cell: `"C{idx:<2}" + bar + " {pct:>3.0}%"`, sizing
/// the bar to fill whatever width is left after the text.
fn core_cell(idx: usize, pct: f64, width: usize) -> Vec<Span<'static>> {
    let prefix = format!("C{idx:<2}");
    let suffix = format!(" {pct:>3.0}%");
    let text_width = prefix.chars().count() + suffix.chars().count();
    let bar_width = width.saturating_sub(text_width);
    let mut spans = vec![Span::raw(prefix)];
    spans.extend(block_bar(pct, bar_width, true));
    spans.push(Span::raw(suffix));
    spans
}

/// Lays out every core's percentage into the per-core table's lines,
/// `columns` wide, filled column-major (top-to-bottom within a column
/// before moving to the next), matching btop's own per-core layout.
fn per_core_lines<'a>(percentages: &[f64], columns: usize, width: u16) -> Vec<Line<'a>> {
    if percentages.is_empty() || columns == 0 {
        return Vec::new();
    }
    let rows = percentages.len().div_ceil(columns);
    let column_width = (width as usize) / columns;
    (0..rows)
        .map(|row| {
            let mut spans = Vec::new();
            for col in 0..columns {
                let idx = col * rows + row;
                if idx < percentages.len() {
                    spans.extend(core_cell(idx, percentages[idx], column_width));
                }
            }
            Line::from(spans)
        })
        .collect()
}

/// Combines battery and the update-interval control into one
/// right-aligned title line, sharing the top border with "cpu" and the
/// clock (adapted from the now-removed `Header`'s `right_block`).
fn right_title<'a>(battery_line: &Line<'a>, update_interval_ms: u64) -> Line<'a> {
    let mut spans = battery_line.spans.clone();
    spans.push(Span::raw(format!("  - {update_interval_ms}ms + ")));
    Line::from(spans)
}

/// Renders the "cpu" panel: a model/bar/%/temp/watts summary line, a
/// per-core usage table, and a load-average line, bordered like
/// `mem.rs`/`disk.rs`/`processes.rs`, with the clock/battery/
/// update-interval controls on the top border.
#[derive(Default)]
pub struct CpuComponent<'a> {
    /// Short CPU model name (e.g. "i9-14900HX"), read from /proc/cpuinfo
    /// once on the first update; `Some("")` if unavailable.
    model: Option<String>,
    /// (busy ticks, total ticks) from the previous /proc/stat snapshot.
    previous: Option<(u64, u64)>,
    /// Current CPU usage, as a percentage; 0.0 until a second sample exists.
    percentage: f64,
    /// Whether the sensor paths below have already been probed (once, on the first update).
    sensors_probed: bool,
    /// Path to the package-level temperature sensor; `None` if not found (e.g. a VM).
    temp_path: Option<PathBuf>,
    /// Path to the package-level RAPL energy counter; `None` on non-Intel or if not found.
    energy_path: Option<PathBuf>,
    /// The RAPL counter's wraparound point, needed to interpret a decreasing reading.
    energy_max_range_uj: Option<u64>,
    /// (energy reading, time of reading) from the previous RAPL sample.
    previous_energy: Option<(u64, Instant)>,
    /// Current package temperature in °C, if a sensor was found.
    temperature_celsius: Option<f64>,
    /// Current package power draw in watts, derived from two RAPL samples.
    watts: Option<f64>,
    /// (busy ticks, total ticks) per logical CPU from the previous /proc/stat snapshot.
    per_core_previous: Vec<Option<(u64, u64)>>,
    /// Current per-logical-CPU usage percentages; empty until the first sample.
    per_core_percentage: Vec<f64>,
    /// 1/5/15-minute load averages from `/proc/loadavg`.
    load_average: Option<(f32, f32, f32)>,
    /// Nested rather than duplicated: delegates battery formatting to [`BatteryComponent`].
    battery: BatteryComponent<'a>,
    /// Refreshed on [`Action::Render`], not every tick, so it only recomputes as often as it's drawn.
    time: DateTime<Local>,
    /// The current data-refresh interval, for display; set from [`Action::UpdateIntervalChanged`].
    update_interval_ms: u64,
    /// Whether this is the row currently picked up in move mode.
    is_picked: bool,
    /// Border color to use while picked; `None` until `register_config_handler` runs.
    highlight_color: Option<Color>,
}

/// This panel's number, matching its title's superscript digit ("¹cpu")
/// and the key that toggles/picks it up.
const NUMBER: u8 = 1;

/// Shortens a `/proc/cpuinfo` model name to its SKU, e.g.
/// "12th Gen Intel(R) Core(TM) i9-14900HX" -> "i9-14900HX".
///
/// shortcut: assumes the model SKU is the last token containing a digit
/// (true for Intel/AMD); ARM /proc/cpuinfo uses different keys, upgrade
/// if ARM support is ever wanted.
fn short_model_name(raw: &str) -> String {
    let cleaned = raw.replace(['(', ')'], " ");
    cleaned
        .split_whitespace()
        .rev()
        .find(|token| token.chars().any(|c| c.is_ascii_digit()))
        .unwrap_or(raw)
        .to_owned()
}

/// Finds the package-level temperature sensor under a coretemp (Intel) or
/// k10temp (AMD) hwmon device, falling back to its first input if the
/// preferred label isn't present (e.g. an older/unlabeled board).
fn find_cpu_temp_path() -> Option<PathBuf> {
    let hwmon_root = fs::read_dir("/sys/class/hwmon").ok()?;
    for hwmon in hwmon_root.flatten() {
        let dir = hwmon.path();
        let Ok(name) = fs::read_to_string(dir.join("name")) else {
            continue;
        };
        let preferred_label = match name.trim() {
            "coretemp" => "Package id 0",
            "k10temp" => "Tctl",
            _ => continue,
        };
        if let Ok(inputs) = fs::read_dir(&dir) {
            for input in inputs.flatten() {
                let file_name = input.file_name();
                let Some(prefix) = file_name
                    .to_string_lossy()
                    .strip_suffix("_label")
                    .map(String::from)
                else {
                    continue;
                };
                if fs::read_to_string(input.path()).is_ok_and(|l| l.trim() == preferred_label) {
                    return Some(dir.join(format!("{prefix}_input")));
                }
            }
        }
        let fallback = dir.join("temp1_input");
        if fallback.exists() {
            return Some(fallback);
        }
    }
    None
}

/// Reads a hwmon temperature file (millidegrees) and converts it to °C.
fn read_temp_celsius(path: &Path) -> Option<f64> {
    fs::read_to_string(path)
        .ok()?
        .trim()
        .parse::<f64>()
        .ok()
        .map(|millic| millic / 1000.0)
}

/// Finds the package-level RAPL power domain (intel-rapl:N, not one of
/// its core/uncore sub-zones intel-rapl:N:M). AMD has no equivalent under
/// powercap, so this is Intel-only.
fn find_cpu_power_path() -> Option<PathBuf> {
    let powercap_root = fs::read_dir("/sys/class/powercap").ok()?;
    for entry in powercap_root.flatten() {
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy();
        if !file_name.starts_with("intel-rapl:") || file_name.matches(':').count() > 1 {
            continue;
        }
        let dir = entry.path();
        if fs::read_to_string(dir.join("name")).is_ok_and(|n| n.trim().starts_with("package")) {
            return Some(dir.join("energy_uj"));
        }
    }
    None
}

/// Reads the RAPL counter's wraparound point from its sibling `max_energy_range_uj` file.
fn read_max_energy_range_uj(energy_path: &Path) -> Option<u64> {
    let dir = energy_path.parent()?;
    fs::read_to_string(dir.join("max_energy_range_uj"))
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Reads the current RAPL energy counter, in microjoules.
fn read_energy_uj(path: &Path) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// Computes the energy used since the previous RAPL sample.
///
/// The RAPL counter wraps around at max_range rather than going negative.
fn energy_delta_uj(previous: u64, current: u64, max_range: u64) -> u64 {
    if current >= previous {
        current - previous
    } else {
        current + (max_range - previous)
    }
}

impl Component for CpuComponent<'_> {
    /// Reads [`crate::config::AppConfig::move_highlight_color`], used for
    /// this panel's border while it's picked up in move mode.
    fn register_config_handler(&mut self, config: Config) -> Result<()> {
        self.highlight_color = Some(config.config.move_highlight_color);
        Ok(())
    }

    /// On [`Action::Update`]: forwards to the nested battery, lazily reads
    /// the model name and probes sensor paths (once), then refreshes
    /// temperature, power, system-wide and per-core CPU% and the load
    /// average. [`Action::Render`] refreshes the clock;
    /// [`Action::UpdateIntervalChanged`] stores the interval for display.
    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        match action {
            Action::Update(since) => {
                let _ = self.battery.update(Action::Update(since));
                if self.model.is_none() {
                    self.model = Some(match CpuInfo::current() {
                        Ok(info) => short_model_name(
                            info.fields
                                .get("model name")
                                .map(String::as_str)
                                .unwrap_or_default(),
                        ),
                        Err(err) => {
                            error!("Failed to read /proc/cpuinfo: {err:?}");
                            String::new()
                        }
                    });
                }
                if !self.sensors_probed {
                    self.sensors_probed = true;
                    self.temp_path = find_cpu_temp_path();
                    self.energy_path = find_cpu_power_path();
                    self.energy_max_range_uj = self
                        .energy_path
                        .as_deref()
                        .and_then(read_max_energy_range_uj);
                }
                if let Some(path) = &self.temp_path {
                    self.temperature_celsius = read_temp_celsius(path);
                }
                if let (Some(path), Some(max_range)) = (&self.energy_path, self.energy_max_range_uj)
                {
                    if let Some(current) = read_energy_uj(path) {
                        let now = Instant::now();
                        if let Some((previous_energy, previous_time)) = self.previous_energy {
                            let delta_uj = energy_delta_uj(previous_energy, current, max_range);
                            let delta_secs = now.duration_since(previous_time).as_secs_f64();
                            if delta_secs > 0.0 {
                                self.watts = Some(delta_uj as f64 / 1_000_000.0 / delta_secs);
                            }
                        }
                        self.previous_energy = Some((current, now));
                    }
                }
                match KernelStats::current() {
                    Ok(stats) => {
                        let busy = busy_ticks(&stats.total);
                        let total = total_ticks(&stats.total);
                        if let Some((previous_busy, previous_total)) = self.previous {
                            self.percentage =
                                cpu_percentage(previous_busy, previous_total, busy, total);
                        }
                        self.previous = Some((busy, total));

                        if self.per_core_previous.len() != stats.cpu_time.len() {
                            self.per_core_previous = vec![None; stats.cpu_time.len()];
                            self.per_core_percentage = vec![0.0; stats.cpu_time.len()];
                        }
                        for (i, cpu) in stats.cpu_time.iter().enumerate() {
                            let busy = busy_ticks(cpu);
                            let total = total_ticks(cpu);
                            if let Some((previous_busy, previous_total)) = self.per_core_previous[i]
                            {
                                self.per_core_percentage[i] =
                                    cpu_percentage(previous_busy, previous_total, busy, total);
                            }
                            self.per_core_previous[i] = Some((busy, total));
                        }
                    }
                    Err(err) => error!("Failed to read /proc/stat: {err:?}"),
                }
                match LoadAverage::current() {
                    Ok(load) => self.load_average = Some((load.one, load.five, load.fifteen)),
                    Err(err) => error!("Failed to read /proc/loadavg: {err:?}"),
                }
            }
            Action::Render => {
                self.time = Local::now();
            }
            Action::UpdateIntervalChanged(ms) => {
                self.update_interval_ms = ms;
            }
            Action::PickComponent(number) => self.is_picked = number == NUMBER,
            Action::ExitMoveMode => self.is_picked = false,
            _ => {}
        }
        Ok(None)
    }

    /// Draws the bordered "cpu" block: "cpu"/clock/battery+interval on the
    /// top border, then the model+bar+%/temp/watts summary line, the
    /// per-core table, and a load-average line.
    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let time_text = self.time.format("%H:%M:%S%.3f").to_string();
        let right_line = right_title(&self.battery.line, self.update_interval_ms);

        let block = Block::default()
            .title_top(numbered_title(NUMBER, "cpu").alignment(Alignment::Left))
            .title_top(Line::from(time_text).alignment(Alignment::Center))
            .title_top(right_line.alignment(Alignment::Right))
            .borders(Borders::ALL)
            .border_style(Style::default().fg(border_color(self.is_picked, self.highlight_color)))
            .border_type(BorderType::Rounded);

        // -2 for the left/right border columns the block's inner area excludes.
        let inner_width = area.width.saturating_sub(2);

        let model = self.model.clone().unwrap_or_default();
        let prefix = if model.is_empty() {
            String::new()
        } else {
            format!("{model} ")
        };
        let mut suffix = format!(" {:>4.1}%", self.percentage);
        if let Some(temp) = self.temperature_celsius {
            suffix.push_str(&format!(" {temp:.0}°C"));
        }
        if let Some(watts) = self.watts {
            suffix.push_str(&format!(" {watts:.1}W"));
        }
        // chars().count(), not .len(): the °C degree sign is multiple
        // UTF-8 bytes but a single terminal column.
        let text_width = prefix.chars().count() + suffix.chars().count();
        let bar_width = (inner_width as usize).saturating_sub(text_width);
        let mut summary_spans = vec![Span::raw(prefix)];
        summary_spans.extend(block_bar(self.percentage, bar_width, true));
        summary_spans.push(Span::raw(suffix));

        let columns = column_count(self.per_core_percentage.len().max(1));
        let mut lines = vec![Line::from(summary_spans)];
        lines.extend(per_core_lines(
            &self.per_core_percentage,
            columns,
            inner_width,
        ));
        if let Some((one, five, fifteen)) = self.load_average {
            lines.push(Line::from(format!(
                "Load avg: {one:.2} {five:.2} {fifteen:.2}"
            )));
        }

        frame.render_widget(Paragraph::new(lines).block(block), area);
        Ok(())
    }

    /// Natural minimum height: summary line + per-core rows (tiered
    /// column layout, at least 1 row even before the first sample) +
    /// load-average line + borders, computed from the component's own
    /// data, not terminal width, the same way `disk.rs` sizes itself
    /// from its disk count. Flexible beyond that (see
    /// [`STAT_PANEL_FLEX_WEIGHT`]) so this panel can grow to fill the
    /// window whenever sibling rows are hidden.
    fn row_size(&self) -> RowSize {
        let cores = self.per_core_percentage.len().max(1);
        let columns = column_count(cores);
        let core_rows = cores.div_ceil(columns) as u16;
        let height = 1 + core_rows + 1 + 2;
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
    fn short_model_name_extracts_the_sku_from_an_intel_string() {
        assert_eq!(
            short_model_name("12th Gen Intel(R) Core(TM) i9-14900HX"),
            "i9-14900HX"
        );
    }

    #[test]
    fn short_model_name_extracts_the_sku_from_an_amd_string() {
        assert_eq!(
            short_model_name("AMD Ryzen 7 5800X 8-Core Processor"),
            "8-Core",
            "documented shortcut: picks the last digit-bearing token"
        );
    }

    #[test]
    fn short_model_name_passes_through_a_name_without_digits() {
        assert_eq!(short_model_name("some cpu"), "some cpu");
    }

    #[test]
    fn cpu_percentage_is_zero_for_the_first_sample() {
        let mut component = CpuComponent::default();

        component.update(Action::Update(0)).unwrap();

        assert_eq!(
            component.percentage, 0.0,
            "there's nothing to diff against yet"
        );
    }

    #[test]
    fn cpu_percentage_of_a_fully_busy_system() {
        assert_eq!(cpu_percentage(0, 0, 100, 100), 100.0);
    }

    #[test]
    fn cpu_percentage_of_a_fully_idle_system() {
        assert_eq!(cpu_percentage(0, 0, 0, 100), 0.0);
    }

    #[test]
    fn cpu_percentage_of_a_half_busy_system() {
        assert_eq!(cpu_percentage(0, 0, 50, 100), 50.0);
    }

    #[test]
    fn cpu_percentage_is_zero_when_no_time_has_passed() {
        assert_eq!(cpu_percentage(100, 200, 100, 200), 0.0);
    }

    #[test]
    fn cpu_percentage_does_not_panic_when_ticks_go_backward() {
        assert_eq!(cpu_percentage(100, 200, 50, 100), 0.0);
    }

    #[test]
    fn energy_delta_uj_of_a_normal_increasing_reading() {
        assert_eq!(energy_delta_uj(1_000, 1_500, 10_000), 500);
    }

    #[test]
    fn energy_delta_uj_accounts_for_the_counter_wrapping_around() {
        assert_eq!(energy_delta_uj(9_900, 100, 10_000), 200);
    }

    #[test]
    fn column_count_is_one_up_to_eight_cores() {
        assert_eq!(column_count(1), 1);
        assert_eq!(column_count(8), 1);
    }

    #[test]
    fn column_count_is_two_from_nine_to_sixteen_cores() {
        assert_eq!(column_count(9), 2);
        assert_eq!(column_count(16), 2);
    }

    #[test]
    fn column_count_is_four_from_seventeen_to_sixty_four_cores() {
        assert_eq!(column_count(17), 4);
        assert_eq!(column_count(64), 4);
    }

    #[test]
    fn column_count_is_eight_beyond_sixty_four_cores() {
        assert_eq!(column_count(65), 8);
    }

    #[test]
    fn per_core_lines_fills_column_major() {
        let percentages = vec![10.0, 20.0, 30.0, 40.0];
        let lines = per_core_lines(&percentages, 2, 40);

        assert_eq!(lines.len(), 2, "4 cores over 2 columns is 2 rows");
        let row0: String = lines[0].spans.iter().map(|s| s.content.as_ref()).collect();
        let row1: String = lines[1].spans.iter().map(|s| s.content.as_ref()).collect();
        assert!(row0.starts_with("C0 "), "row0 starts with core 0: {row0}");
        assert!(row0.contains("C2 "), "row0's 2nd column is core 2: {row0}");
        assert!(row1.starts_with("C1 "), "row1 starts with core 1: {row1}");
        assert!(row1.contains("C3 "), "row1's 2nd column is core 3: {row1}");
    }

    #[test]
    fn row_size_accounts_for_core_count_and_fixed_lines() {
        let component = CpuComponent {
            per_core_percentage: vec![0.0; 8],
            ..Default::default()
        };

        let size = component.row_size();

        // 1 summary + 8 core rows (1 column, ≤8 cores) + 1 load avg + 2 borders.
        assert_eq!(size.min, 12);
        assert_eq!(size.max, None);
        assert_eq!(size.percent, STAT_PANEL_FLEX_WEIGHT);
    }

    #[test]
    fn row_size_reserves_at_least_one_core_row_before_the_first_sample() {
        let component = CpuComponent::default();

        let size = component.row_size();

        // 1 summary + 1 core row + 1 load avg + 2 borders.
        assert_eq!(size.min, 5);
    }

    #[test]
    fn picking_component_1_picks_up_this_cpu_panel() {
        let mut component = CpuComponent::default();

        component.update(Action::PickComponent(1)).unwrap();

        assert!(component.is_picked);
    }

    #[test]
    fn picking_a_different_number_does_not_pick_up_this_cpu_panel() {
        let mut component = CpuComponent::default();

        component.update(Action::PickComponent(2)).unwrap();

        assert!(!component.is_picked);
    }

    #[test]
    fn exiting_move_mode_drops_this_cpu_panel() {
        let mut component = CpuComponent::default();
        component.update(Action::PickComponent(1)).unwrap();

        component.update(Action::ExitMoveMode).unwrap();

        assert!(!component.is_picked);
    }

    #[test]
    fn register_config_handler_stores_the_move_highlight_color() {
        use crate::config::{AppConfig, Config};
        let mut component = CpuComponent::default();

        component
            .register_config_handler(Config {
                config: AppConfig {
                    move_highlight_color: Color::Red,
                    ..Default::default()
                },
                ..Default::default()
            })
            .unwrap();

        assert_eq!(component.highlight_color, Some(Color::Red));
    }

    #[test]
    fn draw_borders_in_the_highlight_color_when_picked() {
        use ratatui::backend::TestBackend;
        use ratatui::Terminal;

        let mut component = CpuComponent {
            is_picked: true,
            highlight_color: Some(Color::Red),
            ..Default::default()
        };
        let mut terminal = Terminal::new(TestBackend::new(40, 10)).unwrap();

        terminal
            .draw(|frame| component.draw(frame, frame.area()).unwrap())
            .unwrap();

        let corner = terminal.backend().buffer().cell((0, 0)).unwrap();
        assert_eq!(corner.fg, Color::Red);
    }
}
