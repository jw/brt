use super::graph::braille_graph;
use super::Component;
use crate::action::Action;
use color_eyre::Result;
use procfs::{CpuTime, CurrentSI, KernelStats};
use ratatui::layout::Rect;
use ratatui::prelude::*;
use ratatui::widgets::Paragraph;
use std::collections::VecDeque;
use tracing::error;

// Same history length/encoding as the per-process graph (issue #66): 10
// samples, rendered as 5 Braille characters (two samples per character,
// see braille_graph).
const HISTORY_LEN: usize = 10;

fn busy_ticks(cpu: &CpuTime) -> u64 {
    cpu.user
        + cpu.nice
        + cpu.system
        + cpu.irq.unwrap_or(0)
        + cpu.softirq.unwrap_or(0)
        + cpu.steal.unwrap_or(0)
}

fn total_ticks(cpu: &CpuTime) -> u64 {
    busy_ticks(cpu) + cpu.idle + cpu.iowait.unwrap_or(0)
}

// Unlike the per-process Cpu% (cpu_percentage() in processes.rs), which
// has to divide a tick delta by a wall-clock duration because it only
// ever samples one process's ticks, this compares two /proc/stat
// snapshots' busy and total tick deltas directly: total ticks already
// advance in step with wall-clock time (scaled by core count), so no
// separate elapsed-time term or ticks_per_second is needed here.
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

#[derive(Default)]
pub struct CpuComponent {
    // (busy ticks, total ticks) from the previous /proc/stat snapshot.
    previous: Option<(u64, u64)>,
    percentage: f64,
    history: VecDeque<f64>,
}

impl Component for CpuComponent {
    fn update(&mut self, action: Action) -> Result<Option<Action>> {
        if let Action::Update(_) = action {
            match KernelStats::current() {
                Ok(stats) => {
                    let busy = busy_ticks(&stats.total);
                    let total = total_ticks(&stats.total);
                    if let Some((previous_busy, previous_total)) = self.previous {
                        self.percentage =
                            cpu_percentage(previous_busy, previous_total, busy, total);
                        self.history.push_back(self.percentage);
                        if self.history.len() > HISTORY_LEN {
                            self.history.pop_front();
                        }
                    }
                    self.previous = Some((busy, total));
                }
                Err(err) => error!("Failed to read /proc/stat: {err:?}"),
            }
        }
        Ok(None)
    }

    fn draw(&mut self, frame: &mut Frame, area: Rect) -> Result<()> {
        let line = Line::from(vec![
            Span::raw(braille_graph(&self.history)),
            Span::raw(format!(" {:>4.1}%", self.percentage)),
        ]);
        frame.render_widget(Paragraph::new(line).centered(), area);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_percentage_is_zero_for_the_first_sample() {
        let mut component = CpuComponent::default();

        component.update(Action::Update(0)).unwrap();

        assert_eq!(
            component.percentage, 0.0,
            "there's nothing to diff against yet"
        );
        assert!(
            component.history.is_empty(),
            "no history sample should be recorded until there's a previous snapshot to diff"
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
}
