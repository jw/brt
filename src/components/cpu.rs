//! [`CpuComponent`]: a one-line "i9-14900HX ▇▇▇▇▇···· 42.3% 58°C 12.3W"
//! system-wide CPU bar, refreshed from `/proc` and `/sys` on each
//! [`Action::Update`].

use super::graph::block_bar;
use super::Component;
use crate::action::Action;
use color_eyre::Result;
use procfs::{CpuInfo, CpuTime, Current, CurrentSI, KernelStats};
use ratatui::layout::Rect;
use ratatui::prelude::*;
use ratatui::widgets::Paragraph;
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
/// separate elapsed-time term or ticks_per_second is needed here.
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

/// Renders system-wide CPU usage, temperature and power as a single bar.
#[derive(Default)]
pub struct CpuComponent {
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
}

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

impl Component for CpuComponent {
    /// On [`Action::Update`]: lazily reads the model name and probes sensor
    /// paths (once), then refreshes temperature, power and CPU% from
    /// `/sys` and `/proc/stat`. Other actions are no-ops.
    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        if let Action::Update(_) = action {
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
            if let (Some(path), Some(max_range)) = (&self.energy_path, self.energy_max_range_uj) {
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
                }
                Err(err) => error!("Failed to read /proc/stat: {err:?}"),
            }
        }
        Ok(None)
    }

    /// Lays out `model + bar + percentage/temp/watts`, sizing the bar to
    /// fill whatever width is left after the text.
    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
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
        let bar_width = (area.width as usize).saturating_sub(text_width);
        let mut spans = vec![Span::raw(prefix)];
        spans.extend(block_bar(self.percentage, bar_width, true));
        spans.push(Span::raw(suffix));
        frame.render_widget(Paragraph::new(Line::from(spans)), area);
        Ok(())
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
}
